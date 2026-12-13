//! Guest memory checks by the host MMU (`RS3_HWCHECK=1`, Linux x86-64): translated code
//! accesses guest memory unchecked, and a hardware fault on an unmapped page comes back as the
//! same `PageFault` (or guest exception) the software checks report. Own test binary, because
//! it sets the switch for every machine it makes.

#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use guest_mem::{GuestMemory, Prot};
use iced_x86::BlockEncoderOptions;
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// Not mapped.
const HOLE: u32 = 0x0060_0000;
const EBX: usize = 3;

fn machine() -> Machine {
    // SAFETY: every test in this binary sets the same value; nothing reads it concurrently
    // with a different one.
    unsafe { std::env::set_var("RS3_HWCHECK", "1") };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    // Registers exact at a fault: fast registers (stale non-stack registers there) off.
    m.set_fast_regs(false);
    m
}

fn load(m: &mut Machine, at: u32, build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(at)).unwrap();
    m.mem_mut().write_bytes(at, &bytes).unwrap();
}

#[test]
fn the_switch_turns_hardware_checks_on() {
    let mut m = machine();
    load(&mut m, CODE, |a| {
        a.mov(eax, 7)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]).unwrap(), 7);
    assert!(m.hw_checks(), "RS3_HWCHECK=1 should enable MMU memory checks here");
}

#[test]
fn a_load_from_an_unmapped_page_faults_at_its_instruction_with_earlier_writes_kept() {
    let mut m = machine();
    load(&mut m, CODE, |a| {
        a.mov(ebx, 5)?; // 5 bytes
        a.mov(eax, dword_ptr(HOLE + 8))?;
        a.mov(ebx, 6)?;
        a.ret()
    });
    let r = m.call(CODE, &[]);
    assert_eq!(
        r,
        Err(ExecError::PageFault {
            eip: CODE + 5,
            addr: HOLE + 8,
            write: false
        })
    );
    assert_eq!(m.cpu().gpr[EBX], 5);
}

#[test]
fn a_store_to_an_unmapped_page_reports_a_write() {
    let mut m = machine();
    load(&mut m, CODE, |a| {
        a.mov(dword_ptr(HOLE + 0x10), eax)?;
        a.ret()
    });
    assert_eq!(
        m.call(CODE, &[]),
        Err(ExecError::PageFault {
            eip: CODE,
            addr: HOLE + 0x10,
            write: true
        })
    );
}

#[test]
fn an_access_running_off_the_end_of_mapped_memory_faults() {
    let mut m = machine();
    let end = DATA + 0x1_0000;
    load(&mut m, CODE, |a| {
        a.mov(eax, dword_ptr(end - 2))?;
        a.ret()
    });
    match m.call(CODE, &[]) {
        Err(ExecError::PageFault { eip, addr, write }) => {
            assert_eq!((eip, write), (CODE, false));
            assert!((end - 2..end + 2).contains(&addr), "fault address {addr:#x}");
        }
        r => panic!("expected a page fault, got {r:?}"),
    }
}

#[test]
fn faults_in_a_loop_leave_the_host_stack_balanced() {
    let mut m = machine();
    load(&mut m, CODE, |a| {
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    load(&mut m, CODE + 0x100, |a| {
        a.mov(eax, 3)?;
        a.ret()
    });
    for _ in 0..10_000 {
        assert!(matches!(m.call(CODE, &[]), Err(ExecError::PageFault { .. })));
        assert_eq!(m.call(CODE + 0x100, &[]).unwrap(), 3);
    }
}

#[test]
fn fnsave_to_an_unmapped_page_is_a_page_fault_not_a_crash() {
    let mut m = machine();
    load(&mut m, CODE, |a| {
        a.fnsave(dword_ptr(HOLE))?;
        a.ret()
    });
    assert!(matches!(
        m.call(CODE, &[]),
        Err(ExecError::PageFault { write: true, .. })
    ));
}

#[test]
fn a_fault_after_several_chained_blocks_names_the_right_instruction() {
    let mut m = machine();
    let mut a = CodeAssembler::new(32).unwrap();
    let mut l1 = a.create_label();
    let mut l2 = a.create_label();
    let mut bad = a.create_label();
    a.mov(ecx, 3).unwrap();
    a.jmp(l1).unwrap();
    a.set_label(&mut l1).unwrap();
    a.add(ebx, 1).unwrap();
    a.jmp(l2).unwrap();
    a.set_label(&mut l2).unwrap();
    a.mov(edx, dword_ptr(DATA)).unwrap();
    a.set_label(&mut bad).unwrap();
    a.mov(dword_ptr(HOLE + 4), edx).unwrap();
    a.ret().unwrap();
    let out = a
        .assemble_options(u64::from(CODE), BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    let fault_at = out.label_ip(&bad).unwrap() as u32;
    m.mem_mut().write_bytes(CODE, out.inner.code_buffer.as_slice()).unwrap();
    match m.call(CODE, &[]) {
        Err(ExecError::PageFault { eip, addr, write }) => {
            assert_eq!((eip, addr, write), (fault_at, HOLE + 4, true));
            assert_eq!(m.cpu().gpr[EBX], 1);
        }
        r => panic!("expected a page fault, got {r:?}"),
    }
}
