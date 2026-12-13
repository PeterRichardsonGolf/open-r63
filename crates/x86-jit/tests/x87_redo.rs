//! x87 instructions whose inline form does not apply (an operand that is not exact in f32 under
//! 24-bit precision, or a rounding mode the inline code does not do) leave their block for the
//! dispatcher, which translates that instruction with the exact helper. Results must equal the
//! host FPU's, whether the instruction is a loop head, mid-block, or reached from other blocks.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

fn run(m: &mut Machine, build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap();
}

/// What the host FPU leaves after `n` passes of `fmul qword [x]` on 1.0 at control word `cw`.
fn host_fmul_loop(cw: u16, x: f64, n: u32) -> u32 {
    let mut out = 0u32;
    let mut saved = 0u16;
    // SAFETY: x87 instructions on locals; the control word is restored.
    unsafe {
        asm!(
            "fnstcw [{s}]", "fldcw [{c}]", "fld1",
            "2:", "fmul qword ptr [{x}]", "dec {n:e}", "jnz 2b",
            "fstp dword ptr [{o}]", "fldcw [{s}]",
            s = in(reg) &mut saved, c = in(reg) &cw, x = in(reg) &x, o = in(reg) &mut out,
            n = inout(reg) n => _,
        );
    }
    out
}

fn guest_fmul_loop(m: &mut Machine, cw: u16, x: f64, n: u32, loop_head_is_fmul: bool) -> u32 {
    m.mem_mut().write_u16(DATA, cw).unwrap();
    m.mem_mut().write_bytes(DATA + 8, &x.to_le_bytes()).unwrap();
    run(m, |a| {
        let mut top = a.create_label();
        a.fldcw(word_ptr(DATA))?;
        a.fld1()?;
        a.mov(ecx, n)?;
        if !loop_head_is_fmul {
            a.nop()?;
        }
        a.set_label(&mut top)?;
        a.fmul(qword_ptr(DATA + 8))?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.fstp(dword_ptr(DATA + 0x20))?;
        a.ret()
    });
    m.mem().read_u32(DATA + 0x20).unwrap()
}

#[test]
fn an_inexact_operand_under_24_bit_precision_matches_the_host() {
    for (cw, x) in [(0x007F, 0.1f64), (0x007F, 1.0 / 3.0), (0x0C7F, 0.7), (0x0A7F, 1.0 / 7.0), (0x007F, 1.5)] {
        for head in [true, false] {
            let mut m = machine();
            let got = guest_fmul_loop(&mut m, cw, x, 5, head);
            assert_eq!(got, host_fmul_loop(cw, x, 5), "cw {cw:#x} x {x} head {head}");
        }
    }
}

#[test]
fn a_slow_instruction_leaves_once_per_entry_not_once_per_pass() {
    let mut m = machine();
    // The redo exits themselves (with `RS3_X87_SPEC` the loop head's control-word guard
    // leaves first; see below).
    m.set_x87_spec(x86_jit::X87Spec::Off);
    guest_fmul_loop(&mut m, 0x007F, 0.1, 5, true);
    assert_eq!(m.x87_redos, 1, "one exit for the one slow site");
    // Entering the old block again leaves once more (into the helper's block), and the
    // fifty passes after that stay translated.
    guest_fmul_loop(&mut m, 0x007F, 0.1, 50, true);
    assert_eq!(m.x87_redos, 2);
    // Specialised for 0x027F: the loop head's guard leaves (its block is generic from then on,
    // and the region holding it is translated again), then the generic `fmul` leaves for the
    // helper. The next call enters with the control word still 0x007F, so the new region's
    // entry guard leaves once. Still per entry, not per pass.
    let mut m = machine();
    m.set_x87_spec(x86_jit::X87Spec::Cw);
    guest_fmul_loop(&mut m, 0x007F, 0.1, 5, true);
    assert_eq!((m.x87_redos, m.x87_spec_guard_exits), (1, 1));
    guest_fmul_loop(&mut m, 0x007F, 0.1, 50, true);
    assert_eq!((m.x87_redos, m.x87_spec_guard_exits), (1, 2));
}

#[test]
fn exact_operands_never_leave_the_block() {
    let mut m = machine();
    let got = guest_fmul_loop(&mut m, 0x007F, 1.5, 4, true);
    assert_eq!(got, host_fmul_loop(0x007F, 1.5, 4));
    assert_eq!(m.x87_redos, 0);
}

#[test]
fn every_arithmetic_form_is_exact_after_a_redo() {
    // 53-bit precision with a directed rounding mode: no inline form applies.
    for cw in [0x047Fu16, 0x087F, 0x0C7F] {
        let mut m = machine();
        m.mem_mut().write_u16(DATA, cw).unwrap();
        m.mem_mut().write_bytes(DATA + 8, &0.1f64.to_le_bytes()).unwrap();
        m.mem_mut().write_bytes(DATA + 16, &3.0f64.to_le_bytes()).unwrap();
        run(&mut m, |a| {
            a.fldcw(word_ptr(DATA))?;
            a.fld(qword_ptr(DATA + 8))?;
            a.fld(qword_ptr(DATA + 16))?;
            a.fdivp(st1, st0)?; // 0.1 / 3 ... as st1 = st1 / st0
            a.fld(qword_ptr(DATA + 8))?;
            a.faddp(st1, st0)?;
            a.fsqrt()?;
            a.fstp(qword_ptr(DATA + 0x20))?;
            a.ret()
        });
        let got = m.mem().read_u64(DATA + 0x20).unwrap();
        let (mut want, mut saved) = (0u64, 0u16);
        let (p, q) = (0.1f64, 3.0f64);
        // SAFETY: x87 instructions on locals; the control word is restored.
        unsafe {
            asm!(
                "fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{p}]", "fld qword ptr [{q}]",
                "fdivp st(1), st", "fld qword ptr [{p}]", "faddp st(1), st", "fsqrt",
                "fstp qword ptr [{o}]", "fldcw [{s}]",
                s = in(reg) &mut saved, c = in(reg) &cw, p = in(reg) &p, q = in(reg) &q,
                o = in(reg) &mut want,
            );
        }
        assert_eq!(got, want, "cw {cw:#x}");
    }
}

#[test]
fn a_redo_keeps_forgotten_in_step_with_the_cache() {
    // The redo drops the translation only when it is cached under that entry; `forgotten`
    // counts exactly the drops, so blocks - forgotten stays the cache's size.
    for head_is_fmul in [true, false] {
        let mut m = machine();
        guest_fmul_loop(&mut m, 0x007F, 0.1, 5, head_is_fmul);
        guest_fmul_loop(&mut m, 0x007F, 0.1, 50, head_is_fmul);
        assert!(m.x87_redos >= 1);
        let c = m.stats().code;
        assert_eq!((c.blocks - c.forgotten) as usize, m.blocks_translated(), "head_is_fmul={head_is_fmul}");
    }
}

/// A subtraction whose subtrahend is a NaN, in each form: which operand holds the NaN.
#[derive(Clone, Copy, Debug)]
enum NanSub {
    /// `fsubp st1, st0`: st1 = A - B, B the NaN.
    Fsubp,
    /// `fsubrp st1, st0`: st1 = B - A, A the NaN.
    Fsubrp,
    /// `fsub qword [A]`: st0 = B - A, A the NaN.
    FsubM64,
    /// `fsubr qword [A]`: st0 = A - B, B the NaN.
    FsubrM64,
    /// `fsub st0, st1`: st0 = B - A, A the NaN.
    FsubSt,
}

impl NanSub {
    const ALL: [NanSub; 5] = [
        NanSub::Fsubp,
        NanSub::Fsubrp,
        NanSub::FsubM64,
        NanSub::FsubrM64,
        NanSub::FsubSt,
    ];
    /// (A, B): the NaN goes where the form subtracts it.
    fn operands(self, x: f64, nan: f64) -> (f64, f64) {
        match self {
            NanSub::Fsubp | NanSub::FsubrM64 => (x, nan),
            _ => (nan, x),
        }
    }
}

/// `fldcw [DATA]; fld A; fld B; <form>; fstp qword [DATA+0x20]` (then `fstp st0` when the
/// form leaves two values): the bits stored.
fn guest_nan_sub(m: &mut Machine, cw: u16, form: NanSub, a_v: f64, b_v: f64) -> u64 {
    m.mem_mut().write_u16(DATA, cw).unwrap();
    m.mem_mut().write_bytes(DATA + 8, &a_v.to_le_bytes()).unwrap();
    m.mem_mut().write_bytes(DATA + 16, &b_v.to_le_bytes()).unwrap();
    run(m, |a| {
        a.fldcw(word_ptr(DATA))?;
        a.fld(qword_ptr(DATA + 8))?;
        a.fld(qword_ptr(DATA + 16))?;
        match form {
            NanSub::Fsubp => a.fsubp(st1, st0)?,
            NanSub::Fsubrp => a.fsubrp(st1, st0)?,
            NanSub::FsubM64 => a.fsub(qword_ptr(DATA + 8))?,
            NanSub::FsubrM64 => a.fsubr(qword_ptr(DATA + 8))?,
            NanSub::FsubSt => a.fsub_2(st0, st1)?,
        }
        a.fstp(qword_ptr(DATA + 0x20))?;
        if !matches!(form, NanSub::Fsubp | NanSub::Fsubrp) {
            a.fstp(st0)?;
        }
        a.ret()
    });
    m.mem().read_u64(DATA + 0x20).unwrap()
}

/// The same on the host FPU.
fn host_nan_sub(cw: u16, form: NanSub, a_v: f64, b_v: f64) -> u64 {
    let (mut out, mut saved) = (0u64, 0u16);
    // SAFETY: x87 instructions on locals; the control word is restored and the stack left
    // empty.
    unsafe {
        macro_rules! go {
            ($op:literal, $pops:literal) => {
                asm!(
                    "fnstcw [{s}]", "fldcw [{c}]", "fld qword ptr [{a}]", "fld qword ptr [{b}]",
                    $op, "fstp qword ptr [{o}]", $pops, "fldcw [{s}]",
                    s = in(reg) &mut saved, c = in(reg) &cw, a = in(reg) &a_v, b = in(reg) &b_v,
                    o = in(reg) &mut out,
                )
            };
        }
        match form {
            NanSub::Fsubp => go!("fsubp st(1), st", "nop"),
            NanSub::Fsubrp => go!("fsubrp st(1), st", "nop"),
            NanSub::FsubM64 => go!("fsub qword ptr [{a}]", "fstp st(0)"),
            NanSub::FsubrM64 => go!("fsubr qword ptr [{a}]", "fstp st(0)"),
            NanSub::FsubSt => go!("fsub st, st(1)", "fstp st(0)"),
        }
    }
    out
}

/// Quiet NaNs of both signs, one with a payload.
const NANS: [u64; 3] = [0xFFF8_0000_0000_0000, 0x7FF8_0000_0000_0000, 0x7FFC_0000_0000_0123];

#[test]
fn a_nan_subtrahend_comes_out_unchanged_as_on_the_hardware() {
    // Intel SDM vol. 1, table 4-7: a QNaN and a non-NaN operand give the QNaN source operand,
    // whichever side of the subtraction it is on. Under 24-bit precision the NaN leaves the
    // inline form for the helper.
    for form in NanSub::ALL {
        for nan in NANS {
            for x in [f64::NEG_INFINITY, 1.5] {
                let (a_v, b_v) = form.operands(x, f64::from_bits(nan));
                for cw in [0x007Fu16, 0x027F, 0x0C7F] {
                    let mut m = machine();
                    let got = guest_nan_sub(&mut m, cw, form, a_v, b_v);
                    let want = host_nan_sub(cw, form, a_v, b_v);
                    assert_eq!(want, nan, "{form:?}: the hardware gives the NaN operand");
                    assert_eq!(got, want, "{form:?} cw {cw:#x} nan {nan:#x} x {x}");
                }
            }
        }
    }
}

#[test]
fn a_site_left_under_24_bit_precision_still_matches_the_hardware_at_53_bit() {
    // `FMatrix::Determinant`'s last `fsubp` (-inf - NaN) went slow under 0x007F; with the
    // control-word specialisation the guard exit at the slow site's own block dropped the
    // function's translation, so the next 0x027F call ran the helper there, not the inline
    // form, and the helper (subtracting by adding the negated operand) flipped the NaN's sign.
    let mut wrong = Vec::new();
    for spec in [x86_jit::X87Spec::Cw, x86_jit::X87Spec::Off] {
        for form in NanSub::ALL {
            let mut m = machine();
            m.set_x87_spec(spec);
            let (a_v, b_v) = form.operands(f64::NEG_INFINITY, f64::from_bits(NANS[0]));
            for cw in [0x007Fu16, 0x027F, 0x027F] {
                let got = guest_nan_sub(&mut m, cw, form, a_v, b_v);
                let want = host_nan_sub(cw, form, a_v, b_v);
                if got != want {
                    wrong.push(format!("{spec:?} {form:?} cw {cw:#x}: {got:#x}, want {want:#x}"));
                }
            }
            assert!(m.x87_redos >= 1, "{spec:?} {form:?}: the NaN left for the helper");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
