//! A JIT machine and a native machine in one process, the JIT's fault handler installed after
//! native's: a native guest fault must still reach guest SEH (the JIT handler must not touch
//! Rust thread-locals while the guest's FS base is loaded). Its own binary, so the install order
//! is fixed.
#![cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{Machine, seh};

const CODE: u32 = 0x0040_0000;
const HANDLER: u32 = 0x0040_1000;
const DATA: u32 = 0x0041_0000;

fn assemble(at: u32, f: impl FnOnce(&mut CodeAssembler)) -> Vec<u8> {
    let mut a = CodeAssembler::new(32).unwrap();
    f(&mut a);
    a.assemble(u64::from(at)).unwrap()
}

#[test]
fn native_fault_reaches_seh_after_the_jit_handler_is_installed() {
    let mut mem = GuestMemory::new_identity().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut native = Machine::new_native(mem).unwrap();
    native.register_host("kernel32.dll", "RaiseException", seh::raise_exception);
    native.register_host("kernel32.dll", "RtlUnwind", seh::rtl_unwind);

    // A JIT machine runs a translated access fault: its handler goes in after native's.
    let mut jit = Machine::new(GuestMemory::new().unwrap()).unwrap();
    jit.mem_mut().map(CODE, 0x1_0000, Prot::RX).unwrap();
    let code = assemble(CODE, |a| {
        a.xor(eax, eax).unwrap();
        a.mov(ecx, dword_ptr(eax)).unwrap();
        a.ret().unwrap();
    });
    jit.mem_mut().write_bytes(CODE, &code).unwrap();
    assert!(jit.call(CODE, &[]).is_err());

    // The native guest faults under its own SEH frame; the handler skips the 2-byte load.
    let handler = assemble(HANDLER, |a| {
        a.mov(edx, dword_ptr(esp + 12)).unwrap();
        a.add(dword_ptr(edx + 0xB8), 2).unwrap();
        a.xor(eax, eax).unwrap();
        a.ret().unwrap();
    });
    native.mem_mut().write_bytes(HANDLER, &handler).unwrap();
    let code = assemble(CODE, |a| {
        a.push(HANDLER).unwrap();
        a.push(dword_ptr(0).fs()).unwrap();
        a.mov(dword_ptr(0).fs(), esp).unwrap();
        a.xor(eax, eax).unwrap();
        a.mov(ecx, dword_ptr(eax)).unwrap();
        a.mov(eax, dword_ptr(esp)).unwrap();
        a.mov(dword_ptr(0).fs(), eax).unwrap();
        a.add(esp, 8).unwrap();
        a.mov(eax, 77).unwrap();
        a.ret().unwrap();
    });
    native.mem_mut().write_bytes(CODE, &code).unwrap();
    assert_eq!(native.call(CODE, &[]), Ok(77));
}
