//! A machine made on one thread and run on another: what the first thread got when the machine
//! started, `cpuid` answered from the table and `rdtsc` from the guest clock, the other gets too.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

mod deadline;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;
use x86_jit::native::{self, CpuidMode, NativeOptions};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

/// `Machine` is not `Send`; a launcher may move it anyway (see `native_cpuid`'s moved machine).
struct Moved(Machine);
// SAFETY: the machine is used by one thread at a time: moved in, used, dropped there.
unsafe impl Send for Moved {}

#[test]
fn a_moved_machine_keeps_its_cpuid_and_its_clock() {
    let _d = deadline::Deadline::new();
    // Started before the machine exists: a new thread inherits what its parent traps.
    let (tx, rx) = std::sync::mpsc::channel::<Moved>();
    let worker = std::thread::spawn(move || {
        let mut m = rx.recv().unwrap();
        m.0.call(CODE, &[]).unwrap();
        [0, 4].map(|at| m.0.mem().read_u32(DATA + at).unwrap())
    });

    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1000, Prot::RX).unwrap();
    mem.map(DATA, 0x1000, Prot::RW).unwrap();
    let opts = NativeOptions {
        virtual_tsc: true,
        ..Default::default()
    };
    let mut m = Machine::new_native_with(mem, opts).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    a.push(ebx).unwrap();
    // Leaf 1: family, model and stepping. The vendor would be the table's on any Intel CPU.
    a.mov(eax, 1).unwrap();
    a.cpuid().unwrap();
    a.mov(dword_ptr(DATA), eax).unwrap();
    a.rdtsc().unwrap();
    a.mov(dword_ptr(DATA + 4), eax).unwrap();
    a.pop(ebx).unwrap();
    a.ret().unwrap();
    let code = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &code).unwrap();
    if m.native_cpuid_mode() == Some(CpuidMode::Patched) {
        native::patch_cpuid_range(&mut m, CODE, code.len() as u32).unwrap();
    }
    x86_jit::set_virtual_clock(Some(5_000_000));
    tx.send(Moved(m)).unwrap();
    let got = worker.join().unwrap();
    x86_jit::set_virtual_clock(None);
    assert_eq!(got, [x86_jit::cpuid_table(1)[0], 5_000_000]);
}
