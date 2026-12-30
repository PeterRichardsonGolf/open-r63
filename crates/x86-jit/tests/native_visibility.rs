//! Native visibility and robustness: the hang watchdog, the fault context for crash bundles, and
//! the perf map of guest exports.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::native::{self, CpuidMode, NativeOptions, fault};
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

static LOCK: Mutex<()> = Mutex::new(());

fn machine(code: impl FnOnce(&mut CodeAssembler)) -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    code(&mut a);
    mem.write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    Machine::new_native(mem).unwrap()
}

#[test]
fn watchdog_stops_a_spinning_guest() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(|a| {
        let mut top = a.create_label();
        a.set_label(&mut top).unwrap();
        a.inc(dword_ptr(DATA)).unwrap();
        a.jmp(top).unwrap();
    });
    m.set_native_watchdog(Some(Duration::from_millis(200))).unwrap();
    let t = Instant::now();
    let err = m.call(CODE, &[]).unwrap_err().to_string();
    assert!(err.contains("native watchdog"), "{err}");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let ctx = m.native_last_context().expect("the context where it stopped");
    assert_eq!(ctx.signal, fault::WATCHDOG);
    assert!((CODE..CODE + 0x20).contains(&ctx.eip), "{:#x}", ctx.eip);
    // The machine still works, and a call within the limit is not stopped.
    m.set_native_watchdog(Some(Duration::from_secs(5))).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, 7).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE + 0x100, &a.assemble(u64::from(CODE + 0x100)).unwrap()).unwrap();
    assert_eq!(m.call(CODE + 0x100, &[]).unwrap(), 7);
}

#[test]
fn fault_context_keeps_the_guest_registers() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(|a| {
        a.mov(ebp, 0x1234_5678).unwrap();
        a.mov(eax, dword_ptr(0)).unwrap();
        a.ret().unwrap();
    });
    assert!(m.call(CODE, &[]).is_err());
    let ctx = m.native_last_context().unwrap();
    assert_eq!(ctx.signal, fault::ACCESS);
    assert_eq!(ctx.gpr[5], 0x1234_5678, "EBP");
    assert_eq!(ctx.eip, CODE + 5, "the faulting load");
}

/// An address nothing is mapped at (what a call through a freed object's vtable jumped to).
const UNMAPPED: u32 = 0x0069_0074;

fn jumps_to_unmapped(opts: NativeOptions) {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(ecx, 0x1234_5678).unwrap();
    a.mov(eax, UNMAPPED).unwrap();
    a.call(eax).unwrap();
    a.ret().unwrap();
    mem.write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    let mut m = Machine::new_native_with(mem, opts).unwrap();
    let err = m.call(CODE, &[]).unwrap_err();
    assert!(
        matches!(err, ExecError::PageFault { eip: UNMAPPED, addr: UNMAPPED, write: false }),
        "{err:?}"
    );
    let ctx = m.native_last_context().expect("the context for the crash bundle");
    assert_eq!((ctx.signal, ctx.eip, ctx.gpr[1]), (fault::ACCESS, UNMAPPED, 0x1234_5678));
    let ret = m.mem().read_u32(ctx.gpr[4]).unwrap();
    assert_eq!(ret, CODE + 12, "the return address on the stack names the caller");
}

#[test]
fn a_jump_to_an_unmapped_address_is_a_guest_fault() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for cpuid in [None, Some(CpuidMode::Patched), Some(CpuidMode::Real)] {
        jumps_to_unmapped(NativeOptions { cpuid, ..Default::default() });
    }
}

/// Windows has no virtual counter yet.
#[cfg(target_os = "linux")]
#[test]
fn a_jump_to_an_unmapped_address_is_a_guest_fault_with_a_virtual_tsc() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    jumps_to_unmapped(NativeOptions { virtual_tsc: true, ..Default::default() });
}

#[test]
fn a_one_byte_trap_at_the_end_of_the_mapped_code_is_a_guest_fault() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    // `hlt` raises general protection, as a trapped `cpuid` does; the page after it is unmapped.
    let last = CODE + 0xFFFF;
    mem.write_bytes(last, &[0xF4]).unwrap();
    let mut m = Machine::new_native(mem).unwrap();
    assert!(m.call(last, &[]).is_err());
    let ctx = m.native_last_context().unwrap();
    // Windows tells a privileged instruction from a protection fault; Linux does not.
    let kind = if cfg!(windows) { fault::ILLEGAL } else { fault::ACCESS };
    assert_eq!((ctx.signal, ctx.eip), (kind, last));
}

/// Runs `xor eax, eax` and the two-byte `instruction` as the last bytes before an unmapped page. The
/// instruction is answered: the fault is the fetch after it. Returns EBX there.
fn ends_the_mapped_code(instruction: [u8; 2], opts: NativeOptions) -> u32 {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let end = CODE + 0x1_0000;
    mem.write_bytes(end - 4, &[0x31, 0xC0, instruction[0], instruction[1]]).unwrap();
    let mut m = Machine::new_native_with(mem, opts).unwrap();
    if m.native_cpuid_mode() == Some(CpuidMode::Patched) {
        native::patch_cpuid_range(&mut m, end - 0x100, 0x100).unwrap();
    }
    let err = m.call(end - 4, &[]).unwrap_err();
    assert!(matches!(err, ExecError::PageFault { eip, .. } if eip == end), "{err:?}");
    m.native_last_context().unwrap().gpr[3]
}

#[test]
fn a_trapped_cpuid_at_the_end_of_the_mapped_code_is_answered() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let vendor = ends_the_mapped_code([0x0F, 0xA2], NativeOptions::default());
    assert_eq!(vendor, x86_jit::cpuid_table(0)[1], "from the table");
}

/// Windows has no virtual counter yet.
#[cfg(target_os = "linux")]
#[test]
fn a_trapped_rdtsc_at_the_end_of_the_mapped_code_is_answered() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ends_the_mapped_code([0x0F, 0x31], NativeOptions { virtual_tsc: true, ..Default::default() });
}

#[test]
fn perf_map_lists_module_exports() {
    let exports = [
        ("b".to_owned(), 0x1000_2000u32),
        ("a".to_owned(), 0x1000_1000),
        ("fwd".to_owned(), 0x7000_0000),
    ];
    assert_eq!(
        native::perf_map_lines("core.dll", 0x1000_0000, 0x3000, &exports),
        "10001000 1000 core.dll!a\n10002000 1000 core.dll!b\n"
    );
}

const KICKS: u32 = DATA + 0x200;

/// A host fn that spins 80 ms of CPU, then restarts the watchdog (a frame boundary).
fn frame(m: &mut Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(80) {
        std::hint::spin_loop();
    }
    m.native_watchdog_kick();
    let n = m.mem().read_u32(KICKS)?;
    m.mem_mut().write_u32(KICKS, n + 1)?;
    Ok(x86_jit::HostRet::Ret)
}

#[test]
fn a_kick_each_frame_keeps_a_long_call_alive() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(|_| {});
    let host = m.register_host("test.dll", "frame", frame);
    // Ten "frames" of 80 ms each in one guest call: 800 ms, with a 200 ms allowance per frame.
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.push(esi).unwrap();
    a.mov(esi, 10).unwrap();
    a.set_label(&mut top).unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.dec(esi).unwrap();
    a.jnz(top).unwrap();
    a.pop(esi).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    m.set_native_watchdog(Some(Duration::from_millis(200))).unwrap();
    m.call(CODE, &[]).unwrap();
    assert_eq!(m.mem().read_u32(KICKS).unwrap(), 10);
}

/// A guest that never ends: in its own code, with a look at its thread block, and through the host.
#[test]
fn a_spinning_guest_is_stopped_twice_in_a_row() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(|_| {});
    let host = m.register_host("test.dll", "nothing", |_| Ok(x86_jit::HostRet::Ret));
    let spin = |f: &dyn Fn(&mut CodeAssembler)| {
        let mut a = CodeAssembler::new(32).unwrap();
        let mut top = a.create_label();
        a.set_label(&mut top).unwrap();
        f(&mut a);
        a.jmp(top).unwrap();
        a.assemble(u64::from(CODE)).unwrap()
    };
    let loops = [
        spin(&|a| a.nop().unwrap()),
        spin(&|a| a.mov(eax, dword_ptr(0x18).fs()).unwrap()),
        spin(&|a| {
            a.mov(eax, host).unwrap();
            a.call(eax).unwrap();
        }),
    ];
    m.set_native_watchdog(Some(Duration::from_millis(100))).unwrap();
    for code in &loops {
        m.mem_mut().write_bytes(CODE, code).unwrap();
        for _ in 0..2 {
            let t = Instant::now();
            let err = m.call(CODE, &[]).unwrap_err().to_string();
            assert!(err.contains("native watchdog"), "{err}");
            assert!((Duration::from_millis(80)..Duration::from_secs(5)).contains(&t.elapsed()), "{:?}", t.elapsed());
        }
    }
    // What was stopped leaves nothing behind.
    m.mem_mut().write_bytes(CODE, &[0xB8, 7, 0, 0, 0, 0xC3]).unwrap();
    for _ in 0..100 {
        assert_eq!(m.call(CODE, &[]), Ok(7));
    }
}
