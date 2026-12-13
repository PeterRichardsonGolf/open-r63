//! Fast registers (`RS3_FAST_REGS`, on by default with MMU checks): guest registers stay in
//! host registers through a translation and are stored to `Cpu` at its exits and helper calls,
//! as without MMU checks, instead of on every write. The stack and frame pointers are the
//! exception: they are still written through, so a fault always sees them exact and the
//! exception record lands below the live stack. Other registers may be stale at a fault (the
//! value of the translation's last store point). Own test binary: it sets `RS3_HWCHECK`.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const STACK: u32 = 0x0050_0000;
/// Not mapped.
const HOLE: u32 = 0x0060_0000;
const EBX: usize = 3;
const ESP: usize = 4;
const EBP: usize = 5;

fn machine() -> Machine {
    // SAFETY: every test in this binary sets the same value.
    unsafe { std::env::set_var("RS3_HWCHECK", "1") };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(STACK, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.cpu_mut().gpr[ESP] = STACK + 0x8000;
    m
}

fn load(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
}

/// push ebp; mov ebp, esp; sub esp, 0x40; push 1; push 2; mov ebx, 9; fault.
fn prologue_then_fault(a: &mut CodeAssembler) -> Result<(), IcedError> {
    a.push(ebp)?;
    a.mov(ebp, esp)?;
    a.sub(esp, 0x40)?;
    a.push(1)?;
    a.push(2)?;
    a.mov(ebx, 9)?;
    a.mov(eax, dword_ptr(HOLE))?;
    a.leave()?;
    a.ret()
}

#[test]
fn fast_registers_are_on_by_default_with_mmu_checks() {
    let m = machine();
    assert!(m.hw_checks());
    assert!(m.fast_regs());
}

#[test]
fn the_stack_and_frame_pointers_are_exact_at_a_fault() {
    let mut m = machine();
    load(&mut m, prologue_then_fault);
    let entry_esp = m.cpu().gpr[ESP];
    assert!(matches!(m.call(CODE, &[]), Err(ExecError::PageFault { addr: HOLE, .. })));
    // call pushed the return address; then push ebp, sub 0x40, two pushes.
    let ebp_at = entry_esp - 4 - 4;
    let f = m.last_fault().unwrap();
    assert_eq!(f.gpr[EBP], ebp_at);
    assert_eq!(f.gpr[ESP], ebp_at - 0x40 - 8);
}

#[test]
fn other_registers_reach_cpu_at_the_exit() {
    let mut m = machine();
    load(&mut m, |a| {
        a.mov(ebx, 9)?;
        a.mov(eax, ebx)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]), Ok(9));
    assert_eq!(m.cpu().gpr[EBX], 9);
}

#[test]
fn turned_off_every_register_is_exact_at_a_fault() {
    let mut m = machine();
    m.set_fast_regs(false);
    assert!(!m.fast_regs());
    load(&mut m, prologue_then_fault);
    assert!(m.call(CODE, &[]).is_err());
    assert_eq!(m.last_fault().unwrap().gpr[EBX], 9);
}
