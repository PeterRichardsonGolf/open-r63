//! Chained calls with software memory checks (`RS3_HWCHECK=0`; own process, since the variable
//! is read when the machine is built): a fault two calls deep reports its instruction, and the
//! machine goes on afterwards, with calls chained flat (the default) and nested.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const HOLE: u32 = 0x0060_0000;

#[test]
fn a_fault_two_calls_deep_reports_its_instruction() {
    // SAFETY: set before any machine exists; this file's only test.
    unsafe { std::env::set_var("RS3_HWCHECK", "0") };
    for nest in [false, true] {
        check(nest);
    }
}

/// The program below, on a machine chaining flat (`nest` false) or nesting calls.
fn check(nest: bool) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    let mut m = Machine::new(mem).unwrap();
    assert!(!m.hw_checks());
    m.set_chain(true);
    m.set_call_nesting(nest);
    m.set_exit_stats(true);
    // f0(x): f1(x) + 1. f1(x): f2(x) + 1. f2(x): x, or a read of HOLE when x is 0.
    let mut a = CodeAssembler::new(32).unwrap();
    let mut f1 = a.create_label();
    let mut f2 = a.create_label();
    let mut bad = a.create_label();
    let mut ok = a.create_label();
    a.push(dword_ptr(esp + 4)).unwrap();
    a.call(f1).unwrap();
    a.add(esp, 4).unwrap();
    a.inc(eax).unwrap();
    a.ret().unwrap();
    for _ in 0..40 {
        a.nop().unwrap();
    }
    a.set_label(&mut f1).unwrap();
    for _ in 0..40 {
        a.nop().unwrap();
    }
    a.push(dword_ptr(esp + 4)).unwrap();
    a.call(f2).unwrap();
    a.add(esp, 4).unwrap();
    a.inc(eax).unwrap();
    a.ret().unwrap();
    a.set_label(&mut f2).unwrap();
    for _ in 0..40 {
        a.nop().unwrap();
    }
    a.mov(eax, dword_ptr(esp + 4)).unwrap();
    a.test(eax, eax).unwrap();
    a.jnz(ok).unwrap();
    a.set_label(&mut bad).unwrap();
    a.mov(eax, dword_ptr(HOLE)).unwrap();
    a.set_label(&mut ok).unwrap();
    a.ret().unwrap();
    let r = a
        .assemble_options(u64::from(CODE), iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    m.mem_mut().write_bytes(CODE, r.inner.code_buffer.as_slice()).unwrap();
    let bad = r.label_ip(&bad).unwrap() as u32;
    for _ in 0..3 {
        assert_eq!(m.call(CODE, &[5]).unwrap(), 7);
        assert_eq!(
            m.call(CODE, &[0]),
            Err(ExecError::PageFault { eip: bad, addr: HOLE, write: false })
        );
        assert_eq!(m.cpu().call_depth, 0);
    }
    let nested = m.exit_counts().into_iter().find(|e| e.0 == "call_nested").unwrap().1;
    if nest {
        assert!(nested >= 8, "{:?}", m.exit_counts());
    } else {
        assert_eq!(nested, 0, "{:?}", m.exit_counts());
    }
}
