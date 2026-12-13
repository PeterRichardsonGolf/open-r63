//! Native visibility and robustness: the hang watchdog, the fault context for crash bundles, and
//! the perf map of guest exports.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;
use x86_jit::native;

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
    assert_eq!(ctx.signal, libc::SIGXCPU);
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
    assert_eq!(ctx.signal, libc::SIGSEGV);
    assert_eq!(ctx.gpr[5], 0x1234_5678, "EBP");
    assert_eq!(ctx.eip, CODE + 5, "the faulting load");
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
