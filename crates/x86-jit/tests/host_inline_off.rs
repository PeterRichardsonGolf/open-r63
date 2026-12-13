//! `RS3_HOST_INLINE=0`: hosted calls go back through `Machine::run` (own process, since the
//! variable is read when the machine is built).

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

fn double(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.arg(0)?;
    m.set_eax(x * 2);
    Ok(HostRet::RetN(4))
}

#[test]
fn host_inline_off_gives_the_same_results_through_the_loop() {
    // SAFETY: set before any machine exists; this file's only test.
    unsafe { std::env::set_var("RS3_HOST_INLINE", "0") };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(0x40_0000, 0x1000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let thunk = m.register_host("host.dll", "double", double);
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.xor(esi, esi).unwrap();
    a.mov(edi, 100u32).unwrap();
    a.set_label(&mut top).unwrap();
    a.push(edi).unwrap();
    a.mov(eax, thunk).unwrap();
    a.call(eax).unwrap();
    a.add(esi, eax).unwrap();
    a.dec(edi).unwrap();
    a.jnz(top).unwrap();
    a.mov(eax, esi).unwrap();
    a.ret().unwrap();
    let code = a.assemble(0x40_0000).unwrap();
    m.mem_mut().write_bytes(0x40_0000, &code).unwrap();
    let before = m.enters;
    assert_eq!(m.call(0x40_0000, &[]).unwrap(), 100 * 101);
    assert!(m.enters - before >= 100, "each host call re-enters");
}
