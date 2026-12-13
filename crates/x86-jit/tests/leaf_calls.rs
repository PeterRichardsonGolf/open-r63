//! Calls into small straight-line leaves are spliced into the caller's block (direct, and
//! through a pointer in memory such as an import table, guarded by the pointer's value; the
//! leaf's `ret` guarded by the return address). The cases of `region_calls.rs`, with region
//! calls off, plus faults inside a spliced leaf.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, HostRet, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const N: u32 = 1000;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

/// Assembles at CODE; returns the address of label `leaf` set by the builder.
fn load(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler, &mut CodeLabel) -> Result<(), IcedError>) -> u32 {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut leaf = a.create_label();
    build(&mut a, &mut leaf).unwrap();
    let r = a
        .assemble_options(u64::from(CODE), iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    m.mem_mut().write_bytes(CODE, r.inner.code_buffer.as_slice()).unwrap();
    r.label_ip(&leaf).map(|ip| ip as u32).unwrap_or(0)
}

/// sum = Σ leaf(i) for i in N..1, leaf(x) = x + 1 (cdecl), calling `call_leaf`.
fn summing_loop(
    a: &mut CodeAssembler,
    leaf: &mut CodeLabel,
    call_leaf: impl Fn(&mut CodeAssembler, CodeLabel) -> Result<(), IcedError>,
) -> Result<(), IcedError> {
    let mut top = a.create_label();
    a.push(ebx)?;
    a.push(esi)?;
    a.xor(ebx, ebx)?;
    a.mov(esi, N)?;
    a.set_label(&mut top)?;
    a.push(esi)?;
    call_leaf(a, *leaf)?;
    a.add(esp, 4)?;
    a.add(ebx, eax)?;
    a.dec(esi)?;
    a.jnz(top)?;
    a.mov(eax, ebx)?;
    a.pop(esi)?;
    a.pop(ebx)?;
    a.ret()?;
    a.set_label(leaf)?;
    a.mov(eax, dword_ptr(esp + 4))?;
    a.inc(eax)?;
    a.ret()
}

const SUM: u32 = N * (N + 1) / 2 + N;

#[test]
fn a_loop_calling_a_leaf_function_stays_in_one_region() {
    let mut m = machine();
    load(&mut m, |a, leaf| summing_loop(a, leaf, |a, l| a.call(l)));
    assert_eq!(m.call(CODE, &[]).unwrap(), SUM);
    let blocks = m.blocks_run;
    // Not inlined: the loop body, the leaf and the return site are separate dispatches per
    // iteration. Inlined, only the back-edge and the leaf's return (a backward jump) spend a hop.
    assert!(blocks <= u64::from(2 * N + 10), "{blocks} blocks for {N} iterations");
}

#[test]
fn a_call_through_an_import_pointer_is_followed_and_guarded() {
    let mut m = machine();
    let leaf = load(&mut m, |a, leaf| summing_loop(a, leaf, |a, _| a.call(dword_ptr(DATA))));
    m.mem_mut().write_u32(DATA, leaf).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), SUM);
    assert!(m.blocks_run <= u64::from(2 * N + 10), "{} blocks", m.blocks_run);
}

#[test]
fn a_changed_import_pointer_reaches_the_new_target() {
    let mut m = machine();
    let leaf = load(&mut m, |a, leaf| {
        summing_loop(a, leaf, |a, _| a.call(dword_ptr(DATA)))?;
        // other(x) = 2 (at leaf + 8: after `mov eax,[esp+4]` (4) `inc eax` (1) `ret` (1), padded)
        a.nop()?;
        a.nop()?;
        a.mov(eax, 2)?;
        a.ret()
    });
    m.mem_mut().write_u32(DATA, leaf).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), SUM);
    m.mem_mut().write_u32(DATA, leaf + 8).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), 2 * N);
}

#[test]
fn a_callee_that_changes_its_return_address_lands_where_it_says() {
    // leaf skips the caller's `add ebx, 1000` by moving its return address past it.
    let mut m = machine();
    load(&mut m, |a, leaf| {
        let mut top = a.create_label();
        a.push(ebx)?;
        a.push(esi)?;
        a.xor(ebx, ebx)?;
        a.mov(esi, 10)?;
        a.set_label(&mut top)?;
        a.call(*leaf)?;
        a.add(ebx, 1000)?; // 6 bytes: 81 C3 imm32
        a.add(ebx, 1)?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.mov(eax, ebx)?;
        a.pop(esi)?;
        a.pop(ebx)?;
        a.ret()?;
        a.set_label(leaf)?;
        a.add(dword_ptr(esp), 6)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[]).unwrap(), 10);
}

#[test]
fn a_stdcall_callee_pops_its_arguments() {
    let mut m = machine();
    load(&mut m, |a, leaf| {
        let mut top = a.create_label();
        a.push(ebx)?;
        a.push(esi)?;
        a.xor(ebx, ebx)?;
        a.mov(esi, N)?;
        a.set_label(&mut top)?;
        a.push(esi)?;
        a.push(1)?;
        a.call(*leaf)?;
        a.add(ebx, eax)?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.mov(eax, ebx)?;
        a.pop(esi)?;
        a.pop(ebx)?;
        a.ret()?;
        a.set_label(leaf)?;
        a.mov(eax, dword_ptr(esp + 4))?;
        a.add(eax, dword_ptr(esp + 8))?;
        a.ret_1(8)
    });
    let sp0 = m.cpu().gpr[4];
    assert_eq!(m.call(CODE, &[]).unwrap(), SUM);
    assert_eq!(m.cpu().gpr[4], sp0);
}

fn bump(m: &mut Machine) -> Result<HostRet, ExecError> {
    let x = m.mem().read_u32(DATA + 0x100)?;
    m.mem_mut().write_u32(DATA + 0x100, x + 1)?;
    m.set_eax(1);
    Ok(HostRet::Ret)
}

#[test]
fn an_import_pointing_at_a_host_function_still_calls_it() {
    let mut m = machine();
    load(&mut m, |a, leaf| summing_loop(a, leaf, |a, _| a.call(dword_ptr(DATA))));
    let host = m.register_host("host.dll", "bump", bump);
    m.mem_mut().write_u32(DATA, host).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), N);
    assert_eq!(m.mem().read_u32(DATA + 0x100).unwrap(), N);
}

#[test]
fn recursion_inside_a_region_is_exact() {
    // fib(n) = n < 2 ? n : fib(n-1) + fib(n-2)
    let mut m = machine();
    load(&mut m, |a, _| {
        let mut fib = a.create_label();
        let mut small = a.create_label();
        a.set_label(&mut fib)?;
        a.mov(eax, dword_ptr(esp + 4))?;
        a.cmp(eax, 2)?;
        a.jb(small)?;
        a.push(ebx)?;
        a.lea(ebx, eax - 1)?;
        a.push(ebx)?;
        a.call(fib)?;
        a.add(esp, 4)?;
        a.dec(ebx)?;
        a.push(eax)?;
        a.push(ebx)?;
        a.call(fib)?;
        a.add(esp, 4)?;
        a.pop(ebx)?;
        a.add(eax, ebx)?;
        a.pop(ebx)?;
        a.set_label(&mut small)?;
        a.ret()
    });
    assert_eq!(m.call(CODE, &[20]).unwrap(), 6765);
}

#[test]
fn patching_an_inlined_callee_far_away_reaches_the_caller() {
    // The leaf lives 0x8000 bytes past the loop, beyond any fixed reach from the region's entry;
    // a mod hooking it (VirtualProtect, then a write) must reach every translation that holds it.
    let mut m = machine();
    load(&mut m, |a, leaf| summing_loop(a, leaf, |a, _| a.call(dword_ptr(DATA))));
    let far = CODE + 0x8000;
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, dword_ptr(esp + 4)).unwrap();
    a.inc(eax).unwrap();
    a.ret().unwrap();
    let leaf = a.assemble(u64::from(far)).unwrap();
    m.mem_mut().write_bytes(far, &leaf).unwrap();
    m.mem_mut().write_u32(DATA, far).unwrap();
    assert_eq!(m.call(CODE, &[]).unwrap(), SUM);
    // The hook: leaf now returns 1.
    let mut a = CodeAssembler::new(32).unwrap();
    a.mov(eax, 1).unwrap();
    a.ret().unwrap();
    let hook = a.assemble(u64::from(far)).unwrap();
    m.mem_mut().write_bytes(far, &hook).unwrap();
    m.forget_translations_in(far, hook.len() as u32);
    assert_eq!(m.call(CODE, &[]).unwrap(), N);
}

#[test]
fn a_fault_inside_a_spliced_leaf_names_the_leaf_instruction_with_the_return_address_pushed() {
    let mut m = machine();
    let mut at_load = 0;
    let leaf = load(&mut m, |a, leaf| {
        a.mov(ecx, 0x0060_0000)?; // unmapped
        a.call(*leaf)?;
        a.ret()?;
        a.set_label(leaf)?;
        a.mov(eax, dword_ptr(ecx + 4))?;
        a.ret()
    });
    at_load += leaf;
    let esp0 = m.cpu().gpr[4];
    match m.call(CODE, &[]) {
        Err(ExecError::PageFault { eip, addr, write }) => {
            assert_eq!((eip, addr, write), (at_load, 0x0060_0004, false));
        }
        r => panic!("{r:?}"),
    }
    // Below the sentinel return address, the call's (`call` is at CODE + 5, 5 bytes long).
    assert_eq!(m.mem().read_u32(esp0 - 8).unwrap(), CODE + 10);
}

#[test]
fn a_loop_calling_a_small_branching_leaf_stays_in_one_region() {
    // leaf(x) = |x - 500| (a test and a branch: not straight-line, so it joins the region).
    let mut m = machine();
    load(&mut m, |a, leaf| {
        let mut top = a.create_label();
        let mut pos = a.create_label();
        a.push(ebx)?;
        a.push(esi)?;
        a.xor(ebx, ebx)?;
        a.mov(esi, N)?;
        a.set_label(&mut top)?;
        a.mov(eax, esi)?;
        a.call(*leaf)?;
        a.add(ebx, eax)?;
        a.dec(esi)?;
        a.jnz(top)?;
        a.mov(eax, ebx)?;
        a.pop(esi)?;
        a.pop(ebx)?;
        a.ret()?;
        a.set_label(leaf)?;
        a.sub(eax, 500)?;
        a.jns(pos)?;
        a.neg(eax)?;
        a.set_label(&mut pos)?;
        a.ret()
    });
    let want: u32 = (1..=N).map(|x| (x as i32 - 500).unsigned_abs()).sum();
    assert_eq!(m.call(CODE, &[]).unwrap(), want);
    let blocks = m.blocks_run;
    assert!(blocks <= u64::from(2 * N + 10), "{blocks} blocks for {N} iterations");
}
