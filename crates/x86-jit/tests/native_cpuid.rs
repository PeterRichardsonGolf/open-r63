//! Native CPUID parity: the guest's `cpuid` answers from the translator's Pentium III table, by
//! CPUID faulting or by patched sites, while host code on the same thread still sees the real
//! CPU. Guest code is assembled here (no game bytes).
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use std::sync::Mutex;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::native::{self, CpuidMode, NativeOptions};
use x86_jit::{Machine, cpuid_table};
#[cfg(target_os = "linux")]
use x86_jit::{ExecError, HostRet};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

static LOCK: Mutex<()> = Mutex::new(());

fn machine(cpuid: Option<CpuidMode>) -> Machine {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new_native_with(mem, NativeOptions { cpuid, ..Default::default() }).unwrap()
}

/// The mode the engine should pick here: faulting where the kernel lists the CPU flag, patched
/// sites elsewhere (most virtual machines hide the flag, and Windows offers no faulting).
fn expected_mode() -> CpuidMode {
    if cfg!(windows) {
        return CpuidMode::Patched;
    }
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap();
    if info.split_whitespace().any(|flag| flag == "cpuid_fault") { CpuidMode::Faulting } else { CpuidMode::Patched }
}

/// Writes `code` at CODE and, like the loader, patches its `cpuid` sites where the machine needs it.
fn load(m: &mut Machine, code: &[u8], sites: usize) {
    m.mem_mut().write_bytes(CODE, code).unwrap();
    if m.native_cpuid_mode() == Some(CpuidMode::Patched) {
        assert_eq!(native::patch_cpuid_range(m, CODE, code.len() as u32).unwrap(), sites);
    }
}

/// Guest code: `cpuid` for leaves 0, 1 and 0x80000000, each result's four registers stored at
/// DATA + 16 * n.
fn leaves_code() -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebx).unwrap();
    for (n, leaf) in [0u32, 1, 0x8000_0000].into_iter().enumerate() {
        let at = DATA + 16 * n as u32;
        a.mov(eax, leaf).unwrap();
        a.xor(ecx, ecx).unwrap();
        a.cpuid().unwrap();
        a.mov(dword_ptr(at), eax).unwrap();
        a.mov(dword_ptr(at + 4), ebx).unwrap();
        a.mov(dword_ptr(at + 8), ecx).unwrap();
        a.mov(dword_ptr(at + 12), edx).unwrap();
    }
    a.pop(ebx).unwrap();
    a.ret().unwrap();
    a.assemble(u64::from(CODE)).unwrap()
}

fn check_leaves(m: &Machine) {
    for (n, leaf) in [0u32, 1, 0x8000_0000].into_iter().enumerate() {
        let at = DATA + 16 * n as u32;
        let got: Vec<u32> = (0..4).map(|i| m.mem().read_u32(at + 4 * i).unwrap()).collect();
        assert_eq!(got, cpuid_table(leaf), "leaf {leaf:#x}");
    }
    assert_eq!(m.mem().read_u32(DATA + 16).unwrap(), 0x683, "family 6 model 8 stepping 3");
    assert_eq!(m.mem().read_u32(DATA + 28).unwrap() & (1 << 26), 0, "no SSE2");
}

#[test]
fn guest_cpuid_reports_the_jit_table() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(None);
    assert_eq!(m.native_cpuid_mode(), Some(expected_mode()), "faulting where the CPU offers it");
    load(&mut m, &leaves_code(), 3);
    m.call(CODE, &[]).unwrap();
    check_leaves(&m);
}

#[test]
fn patched_site_reports_the_jit_table() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = machine(Some(CpuidMode::Patched));
    assert_eq!(m.native_cpuid_mode(), Some(CpuidMode::Patched));
    load(&mut m, &leaves_code(), 3);
    m.call(CODE, &[]).unwrap();
    check_leaves(&m);
}

#[cfg(target_os = "linux")]
fn host_cpuid(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = std::arch::x86_64::__cpuid(0);
    m.set_eax(r.ebx);
    Ok(HostRet::Ret)
}

/// Only Linux can make the instruction itself fault, for host code too.
#[cfg(target_os = "linux")]
#[test]
fn host_cpuid_is_real_while_guest_faults() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let real = std::arch::x86_64::__cpuid(0).ebx;
    let mut m = machine(None);
    let host = m.register_host("test.dll", "host_cpuid", host_cpuid);
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, host).unwrap();
    a.call(eax).unwrap();
    a.ret().unwrap();
    m.mem_mut().write_bytes(CODE, &a.assemble(u64::from(CODE)).unwrap()).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), real, "a host fn sees the real vendor");
    // Where the CPU offers it, this thread has faulting on while the machine lives.
    assert_eq!(std::arch::x86_64::__cpuid(0).ebx, real, "and so does the test thread");
}

#[test]
fn scan_skips_cpuid_bytes_inside_an_instruction() {
    let mut a = CodeAssembler::new(32).unwrap();
    for _ in 0..40 {
        a.nop().unwrap();
    }
    a.mov(eax, 0x00A2_0F00u32).unwrap(); // B8 00 0F A2 00: the pair inside an immediate
    a.cpuid().unwrap();
    a.ret().unwrap();
    let code = a.assemble(0x1000_0000).unwrap();
    let real = code.windows(2).rposition(|w| w == [0x0F, 0xA2]).unwrap() as u32;
    assert_eq!(native::cpuid_sites(&code, 0x1000_0000), [0x1000_0000 + real]);
}

#[test]
fn machine_moved_to_another_thread_runs() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // `Machine` is not `Send` (host-side raw pointers); a launcher that moved it anyway (the
    // guest state does not care which host thread runs it) must still find its data segments and
    // per-thread CPUID trapping set up there. The worker starts before the machine exists, so it
    // inherits neither from the thread that installs it.
    struct Moved(Machine);
    // SAFETY: the machine is used by one thread at a time: moved in, used, dropped there.
    unsafe impl Send for Moved {}
    let (tx, rx) = std::sync::mpsc::channel::<Moved>();
    let worker = std::thread::spawn(move || {
        let mut moved = rx.recv().unwrap();
        moved.0.call(CODE, &[]).map_err(|e| e.to_string())
    });
    let mut m = machine(None);
    // Reads guest data (DS) and answers CPUID from the table.
    m.mem_mut().write_u32(DATA + 0x100, 5).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebx).unwrap();
    a.xor(eax, eax).unwrap();
    a.cpuid().unwrap();
    a.mov(eax, ebx).unwrap();
    a.add(eax, dword_ptr(DATA + 0x100)).unwrap();
    a.pop(ebx).unwrap();
    a.ret().unwrap();
    load(&mut m, &a.assemble(u64::from(CODE)).unwrap(), 1);
    tx.send(Moved(m)).unwrap();
    assert_eq!(worker.join().unwrap(), Ok(u32::from_le_bytes(*b"Genu") + 5));
}
