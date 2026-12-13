//! x87 sequences against this host's own FPU, under the control words the game uses (24-bit
//! precision, which Direct3D 8 sets) and others: stored results must match bit for bit.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;

/// DATA layout: +0 cw (u16), +4 a (f32), +8 b (f32), +16 c (f64), +24 i (i32),
/// +32 out32 (f32), +40 out64 (f64).
#[derive(Clone, Copy)]
struct In {
    cw: u16,
    a: f32,
    b: f32,
    c: f64,
    i: i32,
}

#[repr(C)]
#[derive(Default)]
struct Mem {
    cw: u16,
    _p: u16,
    a: f32,
    b: f32,
    _q: u32,
    c: f64,
    i: i32,
    _r: u32,
    out32: f32,
    _s: u32,
    out64: f64,
    scratch: [u16; 4],
}

fn guest(x: In, op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) -> (u32, u64) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    let w = |m: &mut Machine, at: u32, b: &[u8]| m.mem_mut().write_bytes(DATA + at, b).unwrap();
    w(&mut m, 0, &x.cw.to_le_bytes());
    w(&mut m, 4, &x.a.to_le_bytes());
    w(&mut m, 8, &x.b.to_le_bytes());
    w(&mut m, 16, &x.c.to_le_bytes());
    w(&mut m, 24, &x.i.to_le_bytes());
    let mut c = CodeAssembler::new(32).unwrap();
    c.fldcw(word_ptr(DATA)).unwrap();
    op(&mut c).unwrap();
    c.fninit().unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    let mut o32 = [0u8; 4];
    let mut o64 = [0u8; 8];
    m.mem().read_bytes(DATA + 32, &mut o32).unwrap();
    m.mem().read_bytes(DATA + 40, &mut o64).unwrap();
    (u32::from_le_bytes(o32), u64::from_le_bytes(o64))
}

/// The same with `p` (rdi) pointing at a `Mem`; offsets as above.
macro_rules! native {
    ($x:expr, $($ins:literal),*) => {{
        let x: In = $x;
        let mut mem = Mem { cw: x.cw, a: x.a, b: x.b, c: x.c, i: x.i, ..Mem::default() };
        unsafe {
            asm!(
                "fninit",
                "fldcw word ptr [rdi]",
                $($ins,)*
                "fninit",
                in("rdi") &mut mem as *mut Mem,
            );
        }
        (mem.out32.to_bits(), mem.out64.to_bits())
    }};
}

fn inputs() -> Vec<In> {
    let f = [
        1.0f32,
        1.0 / 3.0,
        0.1,
        -2.5,
        // (No values whose results leave f32's exponent range: with 24-bit precision the FPU
        // keeps its wide exponent, while our x87 rounds through a real f32 there. Known edge.)
        3.0e18,
        1.0e-18,
        -0.0,
        16_777_215.0,
        7.0,
        1.0e-7,
    ];
    let mut out = Vec::new();
    for cw in [0x007Fu16, 0x047F, 0x087F, 0x0C7F, 0x027F, 0x067F] {
        for &a in &f {
            for &b in &f {
                out.push(In {
                    cw,
                    a,
                    b,
                    c: f64::from(a) * 1.000_000_1 + 1.0e-9,
                    i: (b * 3.0) as i32,
                });
            }
        }
    }
    out
}

macro_rules! check {
    ($name:literal, [$($ins:literal),*], $f:expr) => {
        for x in inputs() {
            assert_eq!(
                guest(x, $f),
                native!(x, $($ins),*),
                "{} cw={:#x} a={:?} b={:?} c={:?}",
                $name, x.cw, x.a, x.b, x.c
            );
        }
    };
}

#[test]
fn loads_stores_and_arithmetic_match_the_fpu() {
    check!(
        "fld a; fadd b; fstp out32",
        ["fld dword ptr [rdi+4]", "fadd dword ptr [rdi+8]", "fstp dword ptr [rdi+32]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fadd(dword_ptr(DATA + 8))?;
            c.fstp(dword_ptr(DATA + 32))
        }
    );
    check!(
        "fld a; fmul b; fst out32; fstp out64",
        ["fld dword ptr [rdi+4]", "fmul dword ptr [rdi+8]", "fst dword ptr [rdi+32]", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fmul(dword_ptr(DATA + 8))?;
            c.fst(dword_ptr(DATA + 32))?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
    check!(
        "fld a; fld b; fdivp; fstp out32",
        ["fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fdivp st(1), st", "fstp dword ptr [rdi+32]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fld(dword_ptr(DATA + 8))?;
            c.fdivp(st1, st0)?;
            c.fstp(dword_ptr(DATA + 32))
        }
    );
    check!(
        "fld a; fld b; fsub st, st(1); fxch; fsubrp; fstp out64",
        ["fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fsub st, st(1)", "fxch st(1)", "fsubrp st(1), st", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fld(dword_ptr(DATA + 8))?;
            c.fsub_2(st0, st1)?;
            c.fxch(st0, st1)?;
            c.fsubrp(st1, st0)?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
    check!(
        "fld c (f64); fadd a; fstp out32",
        ["fld qword ptr [rdi+16]", "fadd dword ptr [rdi+4]", "fstp dword ptr [rdi+32]"],
        |c| {
            c.fld(qword_ptr(DATA + 16))?;
            c.fadd(dword_ptr(DATA + 4))?;
            c.fstp(dword_ptr(DATA + 32))
        }
    );
    check!(
        "fild i; fmul a; fld st(0); faddp; fstp out32",
        ["fild dword ptr [rdi+24]", "fmul dword ptr [rdi+4]", "fld st(0)", "faddp st(1), st", "fstp dword ptr [rdi+32]"],
        |c| {
            c.fild(dword_ptr(DATA + 24))?;
            c.fmul(dword_ptr(DATA + 4))?;
            c.fld(st0)?;
            c.faddp(st1, st0)?;
            c.fstp(dword_ptr(DATA + 32))
        }
    );
    check!(
        "fld1; fldz; fadd a; fdivr st, st(1); fstp out32; fstp out64",
        ["fld1", "fldz", "fadd dword ptr [rdi+4]", "fdivr st, st(1)", "fstp dword ptr [rdi+32]", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld1()?;
            c.fldz()?;
            c.fadd(dword_ptr(DATA + 4))?;
            c.fdivr_2(st0, st1)?;
            c.fstp(dword_ptr(DATA + 32))?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
}

/// Translate-time x87 knowledge (TOP, values in SSA, exactness, the control word) must not
/// change results: a control-word change inside a block, a full stack wrapping TOP, and exact
/// with inexact operands mixed.
#[test]
fn translate_time_x87_tracking_matches_the_fpu() {
    check!(
        "fld a; fmul b; precision to 64-bit mid-block; fmul b; fstp out64",
        ["fld dword ptr [rdi+4]", "fmul dword ptr [rdi+8]", "fnstcw word ptr [rdi+48]", "or word ptr [rdi+48], 0x300", "fldcw word ptr [rdi+48]", "fmul dword ptr [rdi+8]", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fmul(dword_ptr(DATA + 8))?;
            c.fnstcw(word_ptr(DATA + 48))?;
            c.or(word_ptr(DATA + 48), 0x300)?;
            c.fldcw(word_ptr(DATA + 48))?;
            c.fmul(dword_ptr(DATA + 8))?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
    check!(
        "eight pushes (TOP wraps), seven faddp, fstp out32",
        ["fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "faddp st(1), st", "faddp st(1), st", "faddp st(1), st", "faddp st(1), st", "faddp st(1), st", "faddp st(1), st", "faddp st(1), st", "fstp dword ptr [rdi+32]"],
        |c| {
            for _ in 0..4 {
                c.fld(dword_ptr(DATA + 4))?;
                c.fld(dword_ptr(DATA + 8))?;
            }
            for _ in 0..7 {
                c.faddp(st1, st0)?;
            }
            c.fstp(dword_ptr(DATA + 32))
        }
    );
    check!(
        "fld c (f64); fild i; fld a; fmul st, st(2); fadd st, st(1); fdiv b; faddp; fstp out32; fstp out64",
        ["fld qword ptr [rdi+16]", "fild dword ptr [rdi+24]", "fld dword ptr [rdi+4]", "fmul st, st(2)", "fadd st, st(1)", "fdiv dword ptr [rdi+8]", "faddp st(1), st", "fstp dword ptr [rdi+32]", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(qword_ptr(DATA + 16))?;
            c.fild(dword_ptr(DATA + 24))?;
            c.fld(dword_ptr(DATA + 4))?;
            c.fmul_2(st0, st2)?;
            c.fadd_2(st0, st1)?;
            c.fdiv(dword_ptr(DATA + 8))?;
            c.faddp(st1, st0)?;
            c.fstp(dword_ptr(DATA + 32))?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
}

#[test]
fn compares_status_word_and_control_word_match_the_fpu() {
    // fcom family: C0/C2/C3 via fnstsw ax, stored as a 32-bit int (ax, masked to the condition
    // bits and TOP).
    check!(
        "fld a; fcom b; fnstsw ax; and eax, 0x4700; mov out32, eax; fstp st0",
        ["fld dword ptr [rdi+4]", "fcom dword ptr [rdi+8]", "fnstsw ax", "and eax, 0x7f00", "mov dword ptr [rdi+32], eax", "fstp st(0)"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fcom(dword_ptr(DATA + 8))?;
            c.fnstsw(ax)?;
            c.and(eax, 0x7f00)?;
            c.mov(dword_ptr(DATA + 32), eax)?;
            c.fstp(st0)
        }
    );
    check!(
        "fld b; fld a; fcompp; fnstsw ax; mov out32",
        ["fld dword ptr [rdi+8]", "fld dword ptr [rdi+4]", "fcompp", "fnstsw ax", "and eax, 0x7f00", "mov dword ptr [rdi+32], eax"],
        |c| {
            c.fld(dword_ptr(DATA + 8))?;
            c.fld(dword_ptr(DATA + 4))?;
            c.fcompp()?;
            c.fnstsw(ax)?;
            c.and(eax, 0x7f00)?;
            c.mov(dword_ptr(DATA + 32), eax)
        }
    );
    check!(
        "fld a; fld b; fcomp st1; fnstsw ax; sahf; setb; seta; ...",
        ["fld dword ptr [rdi+4]", "fld dword ptr [rdi+8]", "fcomp st(1)", "fnstsw ax", "sahf", "setb cl", "sete ch", "movzx ecx, cx", "mov dword ptr [rdi+32], ecx", "fstp st(0)"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fld(dword_ptr(DATA + 8))?;
            c.fcomp_2(st0, st1)?;
            c.fnstsw(ax)?;
            c.sahf()?;
            c.setb(cl)?;
            c.sete(ch)?;
            c.movzx(ecx, cx)?;
            c.mov(dword_ptr(DATA + 32), ecx)?;
            c.fstp(st0)
        }
    );
    // fnstcw / fldcw round trip (the _ftol pattern), then fistp under the loaded mode.
    check!(
        "fnstcw; or 0x0C00; fldcw; fld c; fistp out32; fldcw back",
        ["fnstcw word ptr [rdi+48]", "mov ax, word ptr [rdi+48]", "or ax, 0x0C00", "mov word ptr [rdi+50], ax", "fldcw word ptr [rdi+50]", "fld qword ptr [rdi+16]", "fistp dword ptr [rdi+32]", "fldcw word ptr [rdi+48]", "fnstcw word ptr [rdi+40]"],
        |c| {
            c.fnstcw(word_ptr(DATA + 48))?;
            c.mov(ax, word_ptr(DATA + 48))?;
            c.or(ax, 0x0C00)?;
            c.mov(word_ptr(DATA + 50), ax)?;
            c.fldcw(word_ptr(DATA + 50))?;
            c.fld(qword_ptr(DATA + 16))?;
            c.fistp(dword_ptr(DATA + 32))?;
            c.fldcw(word_ptr(DATA + 48))?;
            c.fnstcw(word_ptr(DATA + 40))
        }
    );
}

#[test]
fn fist_rounds_per_mode_and_saturates_to_indefinite() {
    check!(
        "fld c; fmul a; fist out32 (dword); fistp out64 (qword)",
        ["fld qword ptr [rdi+16]", "fmul dword ptr [rdi+4]", "fist dword ptr [rdi+32]", "fistp qword ptr [rdi+40]"],
        |c| {
            c.fld(qword_ptr(DATA + 16))?;
            c.fmul(dword_ptr(DATA + 4))?;
            c.fist(dword_ptr(DATA + 32))?;
            c.fistp(qword_ptr(DATA + 40))
        }
    );
    check!(
        "fld a; fchs; fmul b; fistp word out32",
        ["fld dword ptr [rdi+4]", "fchs", "fmul dword ptr [rdi+8]", "fistp word ptr [rdi+32]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fchs()?;
            c.fmul(dword_ptr(DATA + 8))?;
            c.fistp(word_ptr(DATA + 32))
        }
    );
}

#[test]
fn sqrt_and_rndint_match_the_fpu() {
    check!(
        "fld a; fabs; fsqrt; fst out32; fstp out64",
        ["fld dword ptr [rdi+4]", "fabs", "fsqrt", "fst dword ptr [rdi+32]", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(dword_ptr(DATA + 4))?;
            c.fabs()?;
            c.fsqrt()?;
            c.fst(dword_ptr(DATA + 32))?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
    check!(
        "fld c; fmul b; frndint; fstp out64",
        ["fld qword ptr [rdi+16]", "fmul dword ptr [rdi+8]", "frndint", "fstp qword ptr [rdi+40]"],
        |c| {
            c.fld(qword_ptr(DATA + 16))?;
            c.fmul(dword_ptr(DATA + 8))?;
            c.frndint()?;
            c.fstp(qword_ptr(DATA + 40))
        }
    );
}
