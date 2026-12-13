//! Faults with MMU checks see exact state: registers written before the fault, a
//! read-modify-write done once, an x87 push done once, and a loop's stores and counters.
//! (Written for the lazy-register-store experiment, design section 10; kept as guards.)

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// Not mapped.
const HOLE: u32 = 0x0060_0000;
const ECX: usize = 1;
const EBX: usize = 3;

fn machine() -> Machine {
    // SAFETY: every test in this binary sets the same value.
    unsafe { std::env::set_var("RS3_HWCHECK", "1") };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    // Registers exact at a fault: fast registers (stale non-stack registers there) off.
    m.set_fast_regs(false);
    m
}

/// Assembles at CODE; returns the address of label `bad`.
fn load(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler, &mut CodeLabel) -> Result<(), IcedError>) -> u32 {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut bad = a.create_label();
    build(&mut a, &mut bad).unwrap();
    let r = a
        .assemble_options(u64::from(CODE), iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    m.mem_mut().write_bytes(CODE, r.inner.code_buffer.as_slice()).unwrap();
    r.label_ip(&bad).unwrap() as u32
}

fn fault_at(m: &mut Machine) -> (u32, u32, bool) {
    match m.call(CODE, &[]) {
        Err(ExecError::PageFault { eip, addr, write }) => (eip, addr, write),
        r => panic!("expected a page fault, got {r:?}"),
    }
}

#[test]
fn a_fault_after_register_writes_sees_them() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.mov(ebx, 5)?;
        a.add(ebx, 2)?;
        a.lea(ecx, dword_ptr(ebx + 3))?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE + 8))?;
        a.ret()
    });
    assert_eq!(fault_at(&mut m), (bad, HOLE + 8, false));
    assert_eq!((m.cpu().gpr[EBX], m.cpu().gpr[ECX]), (7, 10));
}

#[test]
fn a_read_modify_write_before_the_fault_happens_once() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.inc(dword_ptr(DATA))?;
        a.mov(ebx, dword_ptr(DATA))?;
        a.add(ebx, 1)?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault_at(&mut m).0, bad);
    assert_eq!(m.mem().read_u32(DATA).unwrap(), 1);
    assert_eq!(m.cpu().gpr[EBX], 2);
}

#[test]
fn an_x87_push_before_the_fault_happens_once() {
    let mut m = machine();
    m.mem_mut().write_u32(DATA, 1.5f32.to_bits()).unwrap();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?;
        a.mov(ebx, 3)?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault_at(&mut m).0, bad);
    assert_eq!(m.cpu().fpu.top, 7, "one push");
    assert_eq!(m.cpu().gpr[EBX], 3);
}

#[test]
fn a_loop_with_stores_before_the_fault_is_exact() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        let mut top = a.create_label();
        a.xor(ebx, ebx)?;
        a.mov(ecx, 10)?;
        a.set_label(&mut top)?;
        a.add(dword_ptr(DATA + 0x100), ecx)?;
        a.add(ebx, ecx)?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.add(ebx, 100)?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault_at(&mut m).0, bad);
    assert_eq!(m.cpu().gpr[EBX], 155);
    assert_eq!(m.cpu().gpr[ECX], 0);
    assert_eq!(m.mem().read_u32(DATA + 0x100).unwrap(), 55);
}

#[test]
fn a_fault_in_a_store_reports_a_write_with_earlier_registers() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.mov(ebx, 9)?;
        a.set_label(bad)?;
        a.mov(dword_ptr(HOLE), ebx)?;
        a.ret()
    });
    assert_eq!(fault_at(&mut m), (bad, HOLE, true));
    assert_eq!(m.cpu().gpr[EBX], 9);
}
