//! x87 throughput of translated code on fixed guest loops. Prints the best of several runs in ns
//! per iteration: far less noisy than a frame time on a shared host. Build in release mode and
//! pin to one core. `RS3_X87_SPEC` (and the other translator switches) apply as in the game.
//!
//! - `dot loop`: a dot product, a compare and a few stores, as the game's vector code does it,
//!   at 24-bit precision (CW 0x007F, what Direct3D 8 sets).
//! - `matrix multiply`, `inverse-like`, `transform`: the shapes of the hot float functions of
//!   the float cost model (`FMatrix::operator*=`,
//!   `FMatrix::Inverse`, `FCoords::operator*=` / `AActor::LocalToWorld`), at the game's CW
//!   0x027F. Our own code in those shapes, not the game's.
use std::time::Instant;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
/// Two 4x4 f32 matrices, an output matrix and scratch.
const A: u32 = DATA + 0x100;
const B: u32 = DATA + 0x140;
const OUT: u32 = DATA + 0x180;
const TMP: u32 = DATA + 0x1C0;
const ITERS: u32 = 2_000_000;
const MAT_ITERS: u32 = 500_000;

fn main() {
    let only = std::env::args().nth(1);
    let run = |name: &str| only.as_deref().is_none_or(|o| name.contains(o));
    println!(
        "RS3_X87_SPEC={}",
        std::env::var("RS3_X87_SPEC").unwrap_or_else(|_| "(unset)".into())
    );
    if run("dot") {
        bench("dot loop", 0x007F, ITERS, dot_loop);
    }
    if run("matrix") {
        bench("matrix multiply", 0x027F, MAT_ITERS, matrix_multiply);
    }
    if run("inverse") {
        bench("inverse-like", 0x027F, MAT_ITERS, inverse_like);
    }
    if run("transform") {
        bench("transform", 0x027F, MAT_ITERS, transform);
    }
}

/// Runs `body` `iters` times in a guest loop under control word `cw`; prints the best of 11.
fn bench(name: &str, cw: u16, iters: u32, body: fn(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    for (k, v) in [1.5f32, 2.25, -3.0, 0.5, 4.0, 8.0].iter().enumerate() {
        m.mem_mut().write_u32(DATA + 4 * k as u32, v.to_bits()).unwrap();
    }
    for k in 0..16u32 {
        // Not exact sums or products in f32: the work 24-bit precision would round.
        let a = 1.0 + (k as f32) * 0.1 + if k % 5 == 0 { 2.0 } else { 0.0 };
        let b = 0.7 - (k as f32) * 0.03 + if k % 3 == 0 { 1.0 } else { 0.0 };
        m.mem_mut().write_u32(A + 4 * k, a.to_bits()).unwrap();
        m.mem_mut().write_u32(B + 4 * k, b.to_bits()).unwrap();
    }
    m.mem_mut().write_u16(DATA + 0x40, cw).unwrap();
    let mut a = CodeAssembler::new(32).unwrap();
    let mut top = a.create_label();
    a.fldcw(word_ptr(DATA + 0x40)).unwrap();
    a.mov(ecx, iters).unwrap();
    a.set_label(&mut top).unwrap();
    body(&mut a).unwrap();
    a.dec(ecx).unwrap();
    a.jnz(top).unwrap();
    a.ret().unwrap();
    let bytes = a.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap(); // translate
    let mut best = f64::MAX;
    for _ in 0..11 {
        let t = Instant::now();
        m.call(CODE, &[]).unwrap();
        best = best.min(t.elapsed().as_nanos() as f64 / f64::from(iters));
    }
    let code = m.stats().code;
    println!(
        "{name}: {best:.2} ns/iteration (best of 11; {} sites specialised, {} guards)",
        code.x87_spec_sites, code.x87_spec_guards
    );
}

fn dot_loop(a: &mut CodeAssembler) -> Result<(), IcedError> {
    let mut skip = a.create_label();
    // dot = a0*b0 + a1*b1 + a2*b2
    a.fld(dword_ptr(DATA))?;
    a.fmul(dword_ptr(DATA + 12))?;
    a.fld(dword_ptr(DATA + 4))?;
    a.fmul(dword_ptr(DATA + 16))?;
    a.faddp(st1, st0)?;
    a.fld(dword_ptr(DATA + 8))?;
    a.fmul(dword_ptr(DATA + 20))?;
    a.faddp(st1, st0)?;
    // scale by a constant, compare against a bound, keep the larger
    a.fld1()?;
    a.fmulp(st1, st0)?;
    a.fld(dword_ptr(DATA + 20))?;
    a.fxch(st0, st1)?;
    a.fucompp()?;
    a.fnstsw(ax)?;
    a.test(ah, 0x41)?;
    a.jne(skip)?;
    a.fld(dword_ptr(DATA))?;
    a.fstp(dword_ptr(DATA + 0x80))?;
    a.set_label(&mut skip)?;
    a.fld(dword_ptr(DATA + 4))?;
    a.fadd(dword_ptr(DATA + 8))?;
    a.fstp(dword_ptr(DATA + 0x84))
}

fn at(m: u32, r: u32, c: u32) -> AsmMemoryOperand {
    dword_ptr(m + 16 * r + 4 * c)
}

/// OUT = A * B, row by row: four products summed per element, stored as f32.
fn matrix_multiply(a: &mut CodeAssembler) -> Result<(), IcedError> {
    for i in 0..4 {
        for j in 0..4 {
            a.fld(at(A, i, 0))?;
            a.fmul(at(B, 0, j))?;
            for k in 1..4 {
                a.fld(at(A, i, k))?;
                a.fmul(at(B, k, j))?;
                a.faddp(st1, st0)?;
            }
            a.fstp(at(OUT, i, j))?;
        }
    }
    Ok(())
}

/// 2x2 minors of A's top and bottom row pairs (kept as f32), a determinant from them, its
/// reciprocal, then 16 scaled cofactor-like products stored: the shape of a 4x4 inverse.
fn inverse_like(a: &mut CodeAssembler) -> Result<(), IcedError> {
    let pairs = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    for (n, &(p, q)) in pairs.iter().enumerate() {
        for (h, (r0, r1)) in [(0, 1), (2, 3)].into_iter().enumerate() {
            a.fld(at(A, r0, p))?;
            a.fmul(at(A, r1, q))?;
            a.fld(at(A, r0, q))?;
            a.fmul(at(A, r1, p))?;
            a.fsubp(st1, st0)?;
            a.fstp(dword_ptr(TMP + 4 * (2 * n as u32 + h as u32)))?;
        }
    }
    // det = s0*c5 - s1*c4 + s2*c3 + s3*c2 - s4*c1 + s5*c0
    a.fld(dword_ptr(TMP))?;
    a.fmul(dword_ptr(TMP + 4 * 11))?;
    for (k, sub) in [(1u32, true), (2, false), (3, false), (4, true), (5, false)] {
        a.fld(dword_ptr(TMP + 8 * k))?;
        a.fmul(dword_ptr(TMP + 4 * (11 - 2 * k)))?;
        if sub {
            a.fsubp(st1, st0)?;
        } else {
            a.faddp(st1, st0)?;
        }
    }
    a.fld1()?;
    a.fdivrp(st1, st0)?;
    for i in 0..4 {
        for j in 0..4 {
            a.fld(dword_ptr(TMP + 4 * ((4 * i + j) % 12)))?;
            a.fmul(at(A, j, i))?;
            a.fld(dword_ptr(TMP + 4 * ((4 * i + j + 5) % 12)))?;
            a.fmul(at(A, (j + 1) % 4, i))?;
            a.fsubp(st1, st0)?;
            a.fmul_2(st0, st1)?;
            a.fstp(at(OUT, i, j))?;
        }
    }
    a.fstp(st0)
}

/// Four points (rows of B) moved by an origin (A's row 3) and projected on three axes (A's
/// rows 0..3), stored as f32: the shape of a coordinate-system transform.
fn transform(a: &mut CodeAssembler) -> Result<(), IcedError> {
    for v in 0..4 {
        for c in 0..3 {
            a.fld(at(B, v, c))?;
            a.fsub(at(A, 3, c))?;
        }
        // ST0 = z, ST1 = y, ST2 = x
        for axis in 0..3 {
            a.fld(st2)?;
            a.fmul(at(A, axis, 0))?;
            a.fld(st2)?;
            a.fmul(at(A, axis, 1))?;
            a.faddp(st1, st0)?;
            a.fld(st1)?;
            a.fmul(at(A, axis, 2))?;
            a.faddp(st1, st0)?;
            a.fstp(at(OUT, v, axis))?;
        }
        a.fstp(st0)?;
        a.fstp(st0)?;
        a.fstp(st0)?;
    }
    Ok(())
}
