// Shared by x87_fault.rs (MMU checks) and x87_fault_soft.rs (page-bitmap checks): an x87 state
// that a fault must see exactly, whatever the translator defers. `HW` is "1" or "0".
//
// Initial state: TOP 0, all tags empty (0xFF). Each push clears its tag bit (valid) and
// lowers TOP; each pop sets it and raises TOP.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// Not mapped.
const HOLE: u32 = 0x0060_0000;

fn machine() -> Machine {
    // SAFETY: every test in this binary sets the same value.
    unsafe { std::env::set_var("RS3_HWCHECK", HW) };
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    // Registers exact at a fault: fast registers (stale non-stack registers there) off.
    m.set_fast_regs(false);
    m.mem_mut().write_u32(DATA, 1.5f32.to_bits()).unwrap();
    m.mem_mut().write_u32(DATA + 4, 2.0f32.to_bits()).unwrap();
    m.mem_mut().write_u32(DATA + 8, 4.0f32.to_bits()).unwrap();
    m.mem_mut().write_u16(DATA + 0x20, 0x0F7F).unwrap(); // RC = truncate, 53-bit
    m
}

fn load(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler, &mut CodeLabel) -> Result<(), IcedError>) -> u32 {
    let mut a = CodeAssembler::new(32).unwrap();
    let mut bad = a.create_label();
    build(&mut a, &mut bad).unwrap();
    let r = a
        .assemble_options(u64::from(CODE), iced_x86::BlockEncoderOptions::RETURN_NEW_INSTRUCTION_OFFSETS)
        .unwrap();
    m.mem_mut().write_bytes(CODE, r.inner.code_buffer.as_slice()).unwrap();
    r.label_ip(&bad).unwrap_or(0) as u32
}

/// Runs to the fault; returns the faulting instruction and whether it wrote.
fn fault(m: &mut Machine) -> (u32, bool) {
    match m.call(CODE, &[]) {
        Err(ExecError::PageFault { eip, addr, write }) => {
            assert!(addr == HOLE || addr == HOLE + 8, "fault at {addr:#x}");
            (eip, write)
        }
        r => panic!("expected a page fault, got {r:?}"),
    }
}

/// (TOP, tag, ST(0..) as f64) after the fault.
fn fpu(m: &Machine, n: usize) -> (u8, u8, Vec<f64>) {
    let f = &m.cpu().fpu;
    let st = (0..n).map(|i| f.st[(f.top as usize + i) & 7]).collect();
    (f.top, f.tag, st)
}

#[test]
fn deferred_pushes_are_visible_at_a_fault() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.fld1()?;
        a.mov(ebx, 7)?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 3), (5, 0x1F, vec![1.0, 2.0, 1.5]));
    assert_eq!(m.cpu().gpr[3], 7);
}

#[test]
fn pushes_and_pops_net_out_at_a_fault() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?; // 1.5
        a.fld(dword_ptr(DATA + 4))?; // 2.0, 1.5
        a.fmulp(st1, st0)?; // 3.0
        a.fld(dword_ptr(DATA + 8))?; // 4.0, 3.0
        a.faddp(st1, st0)?; // 7.0
        a.fld1()?; // 1.0, 7.0
        a.fld1()?; // 1.0, 1.0, 7.0
        a.fstp(st0)?; // 1.0, 7.0
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![1.0, 7.0]));
}

#[test]
fn a_stack_wrapping_past_zero_is_exact_at_a_fault() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        for _ in 0..3 {
            a.fld1()?;
        }
        a.fstp(st0)?;
        a.fstp(st0)?;
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    // 3 pushes (top 5), 2 pops (top 7), 2 pushes (top 5); valid: 5,6,7.
    assert_eq!(fpu(&m, 3), (5, 0x1F, vec![2.0, 1.5, 1.0]));
}

#[test]
fn a_faulting_load_after_deferred_pushes_leaves_them_and_no_extra_push() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.set_label(bad)?;
        a.fld(dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![2.0, 1.5]));
}

#[test]
fn a_faulting_store_of_a_popping_instruction_has_not_popped() {
    for kind in 0..4 {
        let mut m = machine();
        let bad = load(&mut m, |a, bad| {
            a.fld(dword_ptr(DATA))?;
            a.fld(dword_ptr(DATA + 4))?;
            a.set_label(bad)?;
            match kind {
                0 => a.fstp(dword_ptr(HOLE))?,
                1 => a.fstp(qword_ptr(HOLE))?,
                2 => a.fistp(dword_ptr(HOLE))?,
                _ => a.fstp(tbyte_ptr(HOLE))?,
            }
            a.ret()
        });
        assert_eq!(fault(&mut m), (bad, true), "kind {kind}");
        assert_eq!(fpu(&m, 2), (6, 0x3F, vec![2.0, 1.5]), "kind {kind}");
    }
}

#[test]
fn a_faulting_store_without_pop_is_exact_too() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?;
        a.fld1()?;
        a.fmulp(st1, st0)?;
        a.fld(dword_ptr(DATA + 4))?;
        a.set_label(bad)?;
        a.fst(dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, true));
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![2.0, 1.5]));
}

#[test]
fn the_slow_arithmetic_path_defers_the_same_state() {
    // Truncation (RC = 3) sends arithmetic through the exact helper.
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fldcw(word_ptr(DATA + 0x20))?;
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.fld(dword_ptr(DATA + 8))?;
        a.fmulp(st1, st0)?; // 8.0, 1.5
        a.fadd_2(st0, st1)?; // 9.5, 1.5
        a.fld1()?; // 1.0, 9.5, 1.5
        a.fsubp(st1, st0)?; // 8.5, 1.5
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![8.5, 1.5]));
}

#[test]
fn state_before_a_helper_call_is_committed_for_the_fault_after_it() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.fxam()?; // runs through the x87 helper
        a.fld1()?;
        a.fxch(st0, st1)?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 3), (5, 0x1F, vec![2.0, 1.0, 1.5]));
}

#[test]
fn a_loop_of_x87_work_faults_with_exact_state() {
    // Each pass pushes two and pops two; the fault comes on the third.
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        let mut top = a.create_label();
        a.fld(dword_ptr(DATA))?; // accumulator 1.5
        a.mov(ecx, 3)?;
        a.set_label(&mut top)?;
        a.fld(dword_ptr(DATA + 4))?;
        a.fld1()?;
        a.faddp(st1, st0)?; // 3.0
        a.faddp(st1, st0)?; // acc += 3
        a.dec(ecx)?;
        a.cmp(ecx, 1)?;
        a.jne(top)?;
        a.fld(dword_ptr(DATA + 8))?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    // passes: ecx 3->2 (loop), 2->1 (falls out): acc = 1.5 + 3 + 3 = 7.5; then 4.0 pushed.
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![4.0, 7.5]));
}

#[test]
fn a_fault_in_a_leaf_call_inlined_into_x87_code_is_exact() {
    let mut m = machine();
    let bad = load(&mut m, |a, bad| {
        let mut f = a.create_label();
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.call(f)?;
        a.ret()?;
        a.set_label(&mut f)?;
        a.fld1()?;
        a.set_label(bad)?;
        a.mov(eax, dword_ptr(HOLE))?;
        a.ret()
    });
    assert_eq!(fault(&mut m), (bad, false));
    assert_eq!(fpu(&m, 3), (5, 0x1F, vec![1.0, 2.0, 1.5]));
}

#[test]
fn a_clean_run_leaves_the_state_the_instructions_describe() {
    let mut m = machine();
    load(&mut m, |a, _| {
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.fld1()?;
        a.fstp(st0)?;
        a.fmulp(st1, st0)?;
        a.fld(dword_ptr(DATA + 8))?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    assert_eq!(fpu(&m, 2), (6, 0x3F, vec![4.0, 3.0]));
}

#[test]
fn mmx_after_deferred_x87_state_and_emms_agree_with_the_fpu() {
    let mut m = machine();
    load(&mut m, |a, _| {
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.emms()?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    let (top, tag, _) = fpu(&m, 0);
    assert_eq!((top, tag), (6, 0xFF));
}

#[test]
fn a_branch_out_of_x87_work_with_pending_pushes_leaves_them() {
    let mut m = machine();
    load(&mut m, |a, _| {
        let mut away = a.create_label();
        a.fld(dword_ptr(DATA))?;
        a.fld(dword_ptr(DATA + 4))?;
        a.mov(ecx, 1)?;
        a.cmp(ecx, 1)?;
        a.je(away)?;
        a.fld1()?;
        a.fld1()?;
        a.set_label(&mut away)?;
        a.fld(dword_ptr(DATA + 8))?;
        a.ret()
    });
    m.call(CODE, &[]).unwrap();
    assert_eq!(fpu(&m, 3), (5, 0x1F, vec![4.0, 2.0, 1.5]));
}

#[test]
fn slow_paths_with_pending_state_then_a_fault() {
    // RC = truncate: stores, fist, sqrt and arithmetic leave the fast arm.
    for kind in 0..4 {
        let mut m = machine();
        let bad = load(&mut m, |a, bad| {
            a.fldcw(word_ptr(DATA + 0x20))?;
            a.fld(dword_ptr(DATA))?;
            a.fld(dword_ptr(DATA + 4))?;
            a.fld(dword_ptr(DATA + 8))?;
            match kind {
                0 => {
                    a.fst(dword_ptr(DATA + 0x40))?;
                    a.fstp(dword_ptr(DATA + 0x44))?;
                }
                1 => a.fistp(dword_ptr(DATA + 0x40))?,
                2 => a.fsqrt()?,
                _ => a.fmul(dword_ptr(DATA + 4))?,
            }
            a.set_label(bad)?;
            a.mov(eax, dword_ptr(HOLE))?;
            a.ret()
        });
        assert_eq!(fault(&mut m), (bad, false));
        let (top, tag, st) = fpu(&m, 1);
        match kind {
            0 => assert_eq!((top, tag, st[0]), (6, 0x3F, 2.0)), // fstp popped
            1 => assert_eq!((top, tag, st[0]), (6, 0x3F, 2.0)),
            2 => assert_eq!((top, tag, st[0]), (5, 0x1F, 2.0)),
            _ => assert_eq!((top, tag, st[0]), (5, 0x1F, 8.0)),
        }
    }
}

/// A model of what a sequence of stack operations does to TOP, the tags and the values.
#[derive(Default)]
struct Model {
    st: Vec<f64>,
    top: u8,
    tag: u8,
}

impl Model {
    fn new() -> Self {
        Self { st: vec![], top: 0, tag: 0xFF }
    }
    fn push(&mut self, v: f64) {
        self.st.insert(0, v);
        self.top = (self.top + 7) & 7;
        self.tag &= !(1 << self.top);
    }
    fn pop(&mut self) {
        self.st.remove(0);
        self.tag |= 1 << self.top;
        self.top = (self.top + 1) & 7;
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 33) as u32 % n
    }
}

#[test]
fn random_x87_sequences_leave_the_modelled_state_at_a_fault_or_the_end() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..300 {
        let mut model = Model::new();
        let mut ops: Vec<u32> = Vec::new();
        let n = 1 + rng.next(40);
        for _ in 0..n {
            let depth = model.st.len();
            let op = rng.next(14);
            // Keep the stack within 1..=7 deep where an op needs operands or room.
            let ok = match op {
                0..=3 => depth < 7,
                4..=6 => depth >= 2,
                7..=9 => depth >= 1,
                10 => (1..7).contains(&depth),
                11 => depth >= 2,
                _ => true,
            };
            if !ok {
                continue;
            }
            match op {
                0 => model.push(1.5),
                1 => model.push(1.0),
                2 => model.push(0.0),
                3 => model.push(4.0),
                4 => {
                    let r = model.st[1] + model.st[0];
                    model.pop();
                    model.st[0] = r;
                }
                5 => {
                    let r = model.st[1] * model.st[0];
                    model.pop();
                    model.st[0] = r;
                }
                6 => {
                    let r = model.st[1] - model.st[0];
                    model.pop();
                    model.st[0] = r;
                }
                7 => model.st[0] = -model.st[0],
                8 => model.pop(),
                9 => {} // fst m32 to scratch: no state change (and exact for these values)
                10 => {
                    let v = model.st[0];
                    model.push(v)
                }
                11 => model.st.swap(0, 1),
                _ => {} // a GPR instruction between
            }
            ops.push(op);
        }
        for fault_at_end in [true, false] {
            let mut m = machine();
            let bad = load(&mut m, |a, bad| {
                // Reset the control word to the default (53-bit, nearest).
                a.fninit()?;
                for &op in &ops {
                    match op {
                        0 => a.fld(dword_ptr(DATA))?,
                        1 => a.fld1()?,
                        2 => a.fldz()?,
                        3 => a.fld(dword_ptr(DATA + 8))?,
                        4 => a.faddp(st1, st0)?,
                        5 => a.fmulp(st1, st0)?,
                        6 => a.fsubp(st1, st0)?,
                        7 => a.fchs()?,
                        8 => a.fstp(st0)?,
                        9 => a.fst(dword_ptr(DATA + 0x80))?,
                        10 => a.fld(st0)?,
                        11 => a.fxch(st0, st1)?,
                        _ => {
                            a.add(ebx, 1)?;
                            a.mov(ecx, dword_ptr(DATA))?;
                        }
                    }
                }
                a.set_label(bad)?;
                if fault_at_end {
                    a.mov(eax, dword_ptr(HOLE))?;
                }
                a.ret()
            });
            if fault_at_end {
                assert_eq!(fault(&mut m).0, bad, "round {round}");
            } else {
                m.call(CODE, &[]).unwrap();
            }
            let (top, tag, st) = fpu(&m, model.st.len());
            assert_eq!((top, tag), (model.top, model.tag), "round {round} ops {ops:?}");
            assert_eq!(st, model.st, "round {round} ops {ops:?}");
        }
    }
}

#[test]
fn a_block_cut_by_the_size_limit_hands_on_its_pending_x87_state() {
    // Whatever the instruction count, the cut falls on some x87 instruction for one of these.
    for pad in 120..132 {
        let mut m = machine();
        load(&mut m, |a, _| {
            for _ in 0..pad {
                a.nop()?;
            }
            a.fld(dword_ptr(DATA))?;
            a.fld1()?;
            a.fld(dword_ptr(DATA + 4))?;
            a.fstp(st0)?;
            a.fld1()?;
            a.fld1()?;
            a.ret()
        });
        m.call(CODE, &[]).unwrap();
        assert_eq!(fpu(&m, 4), (4, 0x0F, vec![1.0, 1.0, 1.0, 1.5]), "pad {pad}");
    }
}
