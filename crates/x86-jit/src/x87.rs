//! x87 floating point, plus `cpuid`, `rdtsc`, `sahf` and `lahf`.
//!
//! Values are kept as f64 in `X87State::st`. After every arithmetic result the precision-control
//! field of the control word is honoured: PC=00 (24-bit) rounds through f32, which is how the
//! game runs after Direct3D 8 sets single precision. `fist`/`fistp` honour the rounding-control
//! field. Memory operands are loaded/stored by the generated code (with page checks); the
//! arithmetic itself runs in [`x87`], a Rust helper.

use cranelift_codegen::ir::InstBuilder;
use cranelift_codegen::ir::types::{I16, I32, I64};
use iced_x86::{Instruction, Mnemonic as M, OpKind, Register};

use crate::ExecError;
use crate::cpu::{Cpu, EAX, flag, off};
use crate::lift::Lifter;

// Operation codes passed to `x87`.
const LD: u32 = 0; // push arg (f64 bits)
const LD_ST: u32 = 1; // push ST(idx)
const LD_CONST: u32 = 2; // push idx: 0 = +0.0, 1 = 1.0
const ST: u32 = 3; // return ST0 as f64 bits; pop if idx & POP
const ST_ST: u32 = 4; // ST(idx & 7) = ST0; pop if idx & POP
const FIST: u32 = 5; // return ST0 rounded per RC as i64; pop if idx & POP
const ARITH: u32 = 6; // idx = kind | form << 4 | POP; arg = f64 bits (memory/int forms)
const XCH: u32 = 7;
const CHS: u32 = 8;
const ABS: u32 = 9;
const SQRT: u32 = 10;
const RNDINT: u32 = 11;
const COM: u32 = 12; // idx = form | pops << 4 | unordered-ok; arg = f64 bits for memory form
const STSW: u32 = 13; // return status word (with TOP)
const LDCW: u32 = 14; // arg = control word
const STCW: u32 = 15;
const INIT: u32 = 16;
const FREE: u32 = 17;
const COMI: u32 = 18; // ST0 vs ST(idx & 7), sets EFLAGS; pop if idx & POP
const POP_ONLY: u32 = 19;
const TRANS: u32 = 20; // idx = transcendental kind
const LD_K: u32 = 21; // push constant idx
const LD80: u32 = 22; // push the f80 with mantissa arg and sign/exponent idx
const ST80_SE: u32 = 23; // return ST0's f80 sign/exponent
const ST80_MANT: u32 = 24; // return ST0's f80 mantissa; pop if idx & POP
const SAVE: u32 = 25; // arg = host pointer; idx 0: fnsave (108 bytes, then init), 1: fnstenv
const RESTORE: u32 = 26; // arg = host pointer; idx 0: frstor, 1: fldenv
const XAM: u32 = 27; // classify ST0 into C3/C2/C1/C0

// TRANS kinds
const T_SIN: u32 = 0;
const T_COS: u32 = 1;
const T_SINCOS: u32 = 2;
const T_PTAN: u32 = 3;
const T_PATAN: u32 = 4;
const T_YL2X: u32 = 5;
const T_2XM1: u32 = 6;
const T_SCALE: u32 = 7;
const T_PREM: u32 = 8;
const T_PREM1: u32 = 9;
const T_YL2XP1: u32 = 10;

const POP: u32 = 0x100;
/// With ST: return ST0 rounded to f32 under RC (for `fst m32`).
const ST_F32: u32 = 0x400;
const POP2: u32 = 0x200;

// ARITH kinds
const ADD: u32 = 0;
const SUB: u32 = 1;
const SUBR: u32 = 2;
const MUL: u32 = 3;
const DIV: u32 = 4;
const DIVR: u32 = 5;
// ARITH forms
const F_ST0_ARG: u32 = 0; // ST0 = ST0 op arg (memory or int memory)
const F_ST0_STI: u32 = 1; // ST0 = ST0 op ST(i)
const F_STI_ST0: u32 = 2; // ST(i) = ST(i) op ST0
// COM forms
const C_ARG: u32 = 0;

fn st_idx(f: &crate::cpu::X87State, i: u32) -> usize {
    usize::from((f.top.wrapping_add(i as u8)) & 7)
}

/// `cw` rounding-control field: 0 nearest, 1 down, 2 up, 3 toward zero.
fn rc(f: &crate::cpu::X87State) -> u16 {
    (f.cw >> 10) & 3
}

/// Correctly rounds the exact value `r + err` to f64 under `rc`, where `r` is the
/// round-to-nearest result and `err` the exact remainder (only its sign is used).
fn dir_f64(r: f64, err: f64, rc: u16) -> f64 {
    if rc == 0 || err == 0.0 || !r.is_finite() {
        return r;
    }
    match rc {
        1 if err < 0.0 => r.next_down(),
        2 if err > 0.0 => r.next_up(),
        3 if r > 0.0 && err < 0.0 => r.next_down(),
        3 if r < 0.0 && err > 0.0 => r.next_up(),
        _ => r,
    }
}

/// Overflow under directed rounding gives the largest finite value where IEEE says so.
fn overflow(r: f64, rc: u16) -> f64 {
    match (rc, r > 0.0) {
        (1, true) | (3, true) => f64::MAX,
        (2, false) | (3, false) => -f64::MAX,
        _ => r,
    }
}

/// Correctly rounds `r + err` to f32 under `rc` (PC=24 results and `fst m32`).
fn to_f32_rc(r: f64, err: f64, rc: u16) -> f32 {
    let f = r as f32;
    if f.is_infinite() && r.is_finite() {
        return match (rc, r > 0.0) {
            (1, true) | (3, true) => f32::MAX,
            (2, false) | (3, false) => -f32::MAX,
            _ => f,
        };
    }
    if !f.is_finite() {
        return f;
    }
    // exact - f = (r - f) + err, and r - f is exact in f64; its sign decides unless it is zero.
    let d = r - f64::from(f);
    let below = if d != 0.0 { d < 0.0 } else { err < 0.0 };
    let above = if d != 0.0 { d > 0.0 } else { err > 0.0 };
    match rc {
        0 => {
            // `r as f32` broke a tie on `r`; if `r` sits exactly on an f32 midpoint but the exact
            // value lies beyond it, round away from `f` instead.
            let ulp = if d > 0.0 {
                f64::from(f.next_up()) - f64::from(f)
            } else {
                f64::from(f) - f64::from(f.next_down())
            };
            if d != 0.0 && d.abs() * 2.0 == ulp && err != 0.0 && (d > 0.0) == (err > 0.0) {
                if d > 0.0 { f.next_up() } else { f.next_down() }
            } else {
                f
            }
        }
        1 if below => f.next_down(),
        2 if above => f.next_up(),
        3 if f > 0.0 && below => f.next_down(),
        3 if f < 0.0 && above => f.next_up(),
        _ => f,
    }
}

/// Applies precision control and rounding control to result `r` with exact remainder `err`.
fn finish(f: &crate::cpu::X87State, r: f64, err: f64, finite_inputs: bool) -> f64 {
    // A NaN result is a NaN operand (or the default NaN) unchanged: precision control does
    // not round it (under 24-bit precision an f64 payload's low bits stay, as on the hardware).
    if r.is_nan() {
        return r;
    }
    let rc = rc(f);
    let pc24 = (f.cw >> 8) & 3 == 0;
    if r.is_infinite() && finite_inputs {
        let o = overflow(r, rc);
        return if pc24 {
            f64::from(to_f32_rc(o, 0.0, rc))
        } else {
            o
        };
    }
    if pc24 {
        f64::from(to_f32_rc(r, err, rc))
    } else {
        dir_f64(r, err, rc)
    }
}

/// Round-to-nearest result of `a op b` and its exact remainder (sign-carrying).
fn arith_exact(kind: u32, a: f64, b: f64) -> (f64, f64) {
    let (x, y, k) = match kind {
        SUBR => (b, a, SUB),
        DIVR => (b, a, DIV),
        k => (a, b, k),
    };
    match k {
        ADD | SUB => {
            // `x - y` itself, not `x + -y`: a NaN subtrahend must come out unchanged (a QNaN
            // operand is the result; Intel SDM vol. 1, table 4-7), as the inline form's host
            // subtraction gives it. Negating first flips its sign. Otherwise the two are equal.
            let s = if k == SUB { x - y } else { x + y };
            let y = if k == SUB { -y } else { y };
            if !s.is_finite() {
                return (s, 0.0);
            }
            let bv = s - x;
            (s, (x - (s - bv)) + (y - bv))
        }
        MUL => {
            let p = x * y;
            (p, if p.is_finite() { x.mul_add(y, -p) } else { 0.0 })
        }
        _ => {
            let q = x / y;
            if !q.is_finite() || y == 0.0 {
                return (q, 0.0);
            }
            let rem = (-q).mul_add(y, x);
            (q, if y > 0.0 { rem } else { -rem })
        }
    }
}

fn push(f: &mut crate::cpu::X87State, v: f64) {
    f.top = f.top.wrapping_sub(1) & 7;
    f.st[usize::from(f.top)] = v;
    f.tag &= !(1 << f.top);
}

fn pop(f: &mut crate::cpu::X87State) {
    f.tag |= 1 << f.top;
    f.top = (f.top + 1) & 7;
}

fn arith(f: &crate::cpu::X87State, kind: u32, a: f64, b: f64) -> f64 {
    let (r, err) = arith_exact(kind, a, b);
    // Dividing by zero gives an exact infinity in every rounding mode (a divide-by-zero, not
    // an overflow, which directed rounding would turn into the largest finite value).
    let divisor = match kind {
        DIV => b,
        DIVR => a,
        _ => 1.0,
    };
    let r = finish(f, r, err, a.is_finite() && b.is_finite() && divisor != 0.0);
    // An exact zero sum of opposite-signed operands is -0 when rounding toward -infinity
    // (IEEE 754), +0 otherwise; host arithmetic always rounds to nearest.
    if r == 0.0 && rc(f) == 1 {
        let (x, y) = match kind {
            ADD => (a, b),
            SUB => (a, -b),
            SUBR => (b, -a),
            _ => return r,
        };
        if x.is_sign_negative() != y.is_sign_negative() {
            return -0.0;
        }
    }
    r
}

/// Sets C3/C2/C0 for `a` compared with `b`.
fn compare_sw(f: &mut crate::cpu::X87State, a: f64, b: f64) {
    const C0: u16 = 1 << 8;
    const C2: u16 = 1 << 10;
    const C3: u16 = 1 << 14;
    f.sw &= !(C0 | C2 | C3);
    if a.is_nan() || b.is_nan() {
        f.sw |= C0 | C2 | C3;
    } else if a < b {
        f.sw |= C0;
    } else if a == b {
        f.sw |= C3;
    }
}

fn fist(f: &crate::cpu::X87State, v: f64, bits: u32) -> i64 {
    let r = match (f.cw >> 10) & 3 {
        0 => v.round_ties_even(),
        1 => v.floor(),
        2 => v.ceil(),
        _ => v.trunc(),
    };
    let two63 = 2f64.powi(63);
    let in_range = match bits {
        16 => (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&r),
        32 => (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&r),
        _ => r >= -two63 && r < two63,
    };
    if !in_range {
        match bits {
            16 => i64::from(i16::MIN),
            32 => i64::from(i32::MIN),
            _ => i64::MIN,
        }
    } else {
        r as i64
    }
}

/// The x87 helper. `arg` carries f64 bits or an integer; `idx` carries register index/flags.
/// For FIST, `idx >> 12` holds the destination width in bits.
///
/// # Safety
/// `cpu` must point to a live `Cpu`.
fn save_len(idx: u32) -> usize {
    if idx == 0 { 108 } else { 28 }
}

/// The 2-bit tag of a non-empty register: valid, zero or special.
fn full_tag(v: f64) -> u16 {
    if v == 0.0 {
        0b01
    } else if v.is_finite() && v.is_normal() {
        0b00
    } else {
        0b10
    }
}

/// Writes the protected-mode `fnstenv` image (28 bytes) and, for `fnsave`, ST0..ST7 as 80-bit
/// values after it.
fn save_state(f: &crate::cpu::X87State, out: &mut [u8]) {
    out.fill(0);
    let sw = (f.sw & !0x3800) | (u16::from(f.top & 7) << 11);
    let tw = (0..8).fold(0u16, |tw, p| {
        let t = if f.tag & (1 << p) != 0 {
            0b11
        } else {
            full_tag(f.st[p])
        };
        tw | (t << (2 * p))
    });
    out[0..2].copy_from_slice(&f.cw.to_le_bytes());
    out[4..6].copy_from_slice(&sw.to_le_bytes());
    out[8..10].copy_from_slice(&tw.to_le_bytes());
    if out.len() == 108 {
        for i in 0..8 {
            let (mant, se) = f64_to_f80(f.st[st_idx(f, i)]);
            let at = 28 + 10 * i as usize;
            out[at..at + 8].copy_from_slice(&mant.to_le_bytes());
            out[at + 8..at + 10].copy_from_slice(&se.to_le_bytes());
        }
    }
}

/// Loads an `fldenv`/`frstor` image written by [`save_state`] (or by guest code).
fn restore_state(f: &mut crate::cpu::X87State, src: &[u8]) {
    let word = |at: usize| u16::from_le_bytes([src[at], src[at + 1]]);
    f.cw = word(0);
    let sw = word(4);
    f.top = ((sw >> 11) & 7) as u8;
    f.sw = sw & !0x3800;
    let tw = word(8);
    f.tag = (0..8).fold(0u8, |tag, p| {
        if (tw >> (2 * p)) & 0b11 == 0b11 {
            tag | (1 << p)
        } else {
            tag
        }
    });
    if src.len() == 108 {
        for i in 0..8 {
            let at = 28 + 10 * i as usize;
            let mant = u64::from_le_bytes(src[at..at + 8].try_into().expect("8 bytes"));
            let d = st_idx(f, i);
            f.st[d] = f80_to_f64(mant, word(at + 8));
        }
    }
}

/// 80-bit extended (mantissa with explicit integer bit, sign/exponent word) to f64, rounding
/// the mantissa to nearest. Values outside f64's range become infinities or zeros: the x87
/// model holds f64.
fn f80_to_f64(mant: u64, se: u16) -> f64 {
    let sign = if se & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from(se & 0x7FFF);
    if exp == 0x7FFF {
        return if mant << 1 == 0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        };
    }
    if mant == 0 {
        return sign * 0.0;
    }
    // value = mant * 2^(exp - 16383 - 63); scale in steps so no step overflows.
    let mut v = mant as f64;
    let mut e = exp - 16383 - 63;
    while e > 0 {
        let k = e.min(1000);
        v *= 2f64.powi(k);
        e -= k;
    }
    while e < 0 {
        let k = e.max(-1000);
        v *= 2f64.powi(k);
        e -= k;
    }
    sign * v
}

/// f64 to 80-bit extended (exact): (mantissa, sign/exponent word).
fn f64_to_f80(v: f64) -> (u64, u16) {
    let bits = v.to_bits();
    let sign = ((bits >> 63) as u16) << 15;
    let exp = ((bits >> 52) & 0x7FF) as i32;
    let frac = bits & ((1 << 52) - 1);
    match exp {
        0 if frac == 0 => (0, sign),
        0x7FF if frac == 0 => (1 << 63, sign | 0x7FFF),
        0x7FF => (0xC000_0000_0000_0000 | (frac << 11), sign | 0x7FFF),
        0 => {
            // Subnormal: normalise.
            let shift = frac.leading_zeros() as i32;
            let mant = frac << shift;
            let e = -1022 - (shift - 11) + 16383;
            (mant, sign | e as u16)
        }
        _ => ((1 << 63) | (frac << 11), sign | (exp - 1023 + 16383) as u16),
    }
}

pub unsafe extern "C" fn x87(cpu: *mut Cpu, op: u32, arg: u64, idx: u32) -> u64 {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let f = &mut c.fpu;
    let i = idx & 7;
    match op {
        LD => push(f, f64::from_bits(arg)),
        LD80 => push(f, f80_to_f64(arg, idx as u16)),
        SAVE => {
            // SAFETY: the lifter checked the guest range and passes its host address.
            let out = unsafe { std::slice::from_raw_parts_mut(arg as *mut u8, save_len(idx)) };
            save_state(f, out);
            if idx == 0 {
                *f = crate::cpu::X87State {
                    cw: 0x037F,
                    mm: f.mm,
                    ..crate::cpu::X87State::default()
                };
            } else {
                f.cw |= 0x3F;
            }
        }
        RESTORE => {
            // SAFETY: as for SAVE.
            let src = unsafe { std::slice::from_raw_parts(arg as *const u8, save_len(idx)) };
            restore_state(f, src);
        }
        ST80_SE | ST80_MANT => {
            let (mant, se) = f64_to_f80(f.st[st_idx(f, 0)]);
            if op == ST80_SE {
                return u64::from(se);
            }
            if idx & POP != 0 {
                pop(f);
            }
            return mant;
        }
        LD_ST => {
            let v = f.st[st_idx(f, i)];
            push(f, v);
        }
        LD_CONST => push(f, if i == 1 { 1.0 } else { 0.0 }),
        ST | ST_ST | FIST => {
            let v = f.st[st_idx(f, 0)];
            let out = match op {
                ST if idx & ST_F32 != 0 => u64::from(to_f32_rc(v, 0.0, rc(f)).to_bits()),
                ST => v.to_bits(),
                ST_ST => {
                    let d = st_idx(f, i);
                    f.st[d] = v;
                    0
                }
                _ => fist(f, v, idx >> 12) as u64,
            };
            if idx & POP != 0 {
                pop(f);
            }
            return out;
        }
        ARITH => {
            let kind = idx & 0xF;
            let form = (idx >> 4) & 0xF;
            let reg = (idx >> 8) & 7;
            match form {
                F_ST0_ARG => {
                    let d = st_idx(f, 0);
                    f.st[d] = arith(f, kind, f.st[d], f64::from_bits(arg));
                }
                F_ST0_STI => {
                    let (d, s) = (st_idx(f, 0), st_idx(f, reg));
                    f.st[d] = arith(f, kind, f.st[d], f.st[s]);
                }
                _ => {
                    let (d, s) = (st_idx(f, reg), st_idx(f, 0));
                    f.st[d] = arith(f, kind, f.st[d], f.st[s]);
                    if idx & (1 << 12) != 0 {
                        pop(f);
                    }
                }
            }
        }
        XCH => {
            let (a, b) = (st_idx(f, 0), st_idx(f, i));
            f.st.swap(a, b);
        }
        CHS | ABS | SQRT | RNDINT => {
            let d = st_idx(f, 0);
            let v = f.st[d];
            f.st[d] = match op {
                CHS => -v,
                ABS => v.abs(),
                SQRT => {
                    let r = v.sqrt();
                    let err = if r.is_finite() && r > 0.0 {
                        (-r).mul_add(r, v)
                    } else {
                        0.0
                    };
                    finish(f, r, err, true)
                }
                _ => match (f.cw >> 10) & 3 {
                    0 => v.round_ties_even(),
                    1 => v.floor(),
                    2 => v.ceil(),
                    _ => v.trunc(),
                },
            };
        }
        COM => {
            let a = f.st[st_idx(f, 0)];
            let b = if idx & 0xF0 == C_ARG << 4 {
                f64::from_bits(arg)
            } else {
                f.st[st_idx(f, i)]
            };
            compare_sw(f, a, b);
            if idx & POP2 != 0 {
                pop(f);
                pop(f);
            } else if idx & POP != 0 {
                pop(f);
            }
        }
        COMI => {
            let (a, b) = (f.st[st_idx(f, 0)], f.st[st_idx(f, i)]);
            c.flags &= !(flag::ZF | flag::PF | flag::CF | flag::OF | flag::SF | flag::AF);
            if a.is_nan() || b.is_nan() {
                c.flags |= flag::ZF | flag::PF | flag::CF;
            } else if a < b {
                c.flags |= flag::CF;
            } else if a == b {
                c.flags |= flag::ZF;
            }
            if idx & POP != 0 {
                pop(&mut c.fpu);
            }
        }
        STSW => return u64::from((f.sw & !0x3800) | (u16::from(f.top) << 11)),
        LDCW => f.cw = arg as u16,
        STCW => return u64::from(f.cw),
        INIT => {
            *f = crate::cpu::X87State {
                cw: 0x037F,
                ..crate::cpu::X87State::default()
            }
        }
        FREE => f.tag |= 1 << st_idx(f, i),
        POP_ONLY => pop(f),
        XAM => {
            // C3/C2/C0 class; C1 = sign. f64 subnormals are normal once widened to 80 bits.
            let (c0, c1, c2, c3) = (1u16 << 8, 1u16 << 9, 1u16 << 10, 1u16 << 14);
            let s0 = st_idx(f, 0);
            let v = f.st[s0];
            let class = if f.tag & (1 << s0) != 0 {
                c3 | c0
            } else if v.is_nan() {
                c0
            } else if v.is_infinite() {
                c2 | c0
            } else if v == 0.0 {
                c3
            } else {
                c2
            };
            let sign = if v.is_sign_negative() { c1 } else { 0 };
            f.sw = (f.sw & !(c0 | c1 | c2 | c3)) | class | sign;
        }
        LD_K => {
            let k = match i {
                0 => std::f64::consts::PI,
                1 => std::f64::consts::LOG2_E,
                2 => std::f64::consts::LOG2_10,
                3 => std::f64::consts::LN_2,
                _ => std::f64::consts::LOG10_2,
            };
            push(f, k);
        }
        TRANS => {
            let (s0, s1) = (st_idx(f, 0), st_idx(f, 1));
            let x = f.st[s0];
            match idx {
                T_SIN => f.st[s0] = x.sin(),
                T_COS => f.st[s0] = x.cos(),
                T_SINCOS => {
                    f.st[s0] = x.sin();
                    push(f, x.cos());
                }
                T_PTAN => {
                    f.st[s0] = x.tan();
                    push(f, 1.0);
                }
                T_PATAN => {
                    f.st[s1] = f.st[s1].atan2(x);
                    pop(f);
                }
                T_YL2X => {
                    f.st[s1] *= x.log2();
                    pop(f);
                }
                T_YL2XP1 => {
                    f.st[s1] *= x.ln_1p() / std::f64::consts::LN_2;
                    pop(f);
                }
                T_2XM1 => f.st[s0] = x.exp2() - 1.0,
                T_SCALE => f.st[s0] = x * f.st[s1].trunc().exp2(),
                T_PREM | T_PREM1 => {
                    let y = f.st[s1];
                    // Rust's f64 `%` is the exact fmod, which is what FPREM computes (looping until C2=0).
                    let mut r = x % y;
                    let mut q = ((x - r) / y).round();
                    if idx == T_PREM1 {
                        // IEEE remainder: quotient rounded to nearest, ties to even.
                        let ay = y.abs();
                        let twice = 2.0 * r.abs();
                        if twice > ay || (twice == ay && q.rem_euclid(2.0) == 1.0) {
                            let adj = ay.copysign(r);
                            r -= adj;
                            q += if (adj > 0.0) == (y > 0.0) { 1.0 } else { -1.0 };
                        }
                    }
                    f.st[s0] = r;
                    // C2 = 0: reduction complete; C0/C3/C1 = low quotient bits.
                    let q = q.abs() as u64;
                    f.sw &= !((1 << 8) | (1 << 9) | (1 << 10) | (1 << 14));
                    f.sw |= (((q >> 2) & 1) as u16) << 8
                        | ((q & 1) as u16) << 9
                        | (((q >> 1) & 1) as u16) << 14;
                }
                _ => {}
            }
        }
        _ => {}
    }
    0
}

/// CPUID for a Pentium III: MMX + SSE, no SSE2, no extended leaves (so no 3DNow!): EAX, EBX, ECX
/// and EDX for `leaf`. Native execution answers the guest's `cpuid` from the same table.
pub fn cpuid_table(leaf: u32) -> [u32; 4] {
    match leaf {
        0 => [
            1,
            u32::from_le_bytes(*b"Genu"),
            u32::from_le_bytes(*b"ntel"),
            u32::from_le_bytes(*b"ineI"),
        ],
        // family 6, model 8, stepping 3; FPU, TSC, CMOV, MMX, FXSR, SSE
        1 => [
            0x683,
            0,
            0,
            1 | (1 << 4) | (1 << 15) | (1 << 23) | (1 << 24) | (1 << 25),
        ],
        _ => [0, 0, 0, 0],
    }
}

/// CPUID for a Pentium III ([`cpuid_table`]).
///
/// # Safety
/// `cpu` must point to a live `Cpu`.
pub unsafe extern "C" fn cpuid(cpu: *mut Cpu) {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let [a, b, cx, d] = cpuid_table(c.gpr[EAX]);
    c.gpr[EAX] = a;
    c.gpr[3] = b; // EBX
    c.gpr[1] = cx; // ECX
    c.gpr[2] = d; // EDX
}

/// The virtual guest clock's cells. They live in this static, except while a native machine runs:
/// native mode moves them into guest memory ([`relocate_virtual_clock`]) so its guest-code clock
/// stub reads and advances the same clock natively, with no crossing.
#[repr(C)]
#[derive(Debug)]
pub struct VirtualClockCells {
    /// The clock's base (`u64::MAX`: off, the host's clock).
    pub ns: std::sync::atomic::AtomicU64,
    /// Reads made since the base was last set.
    pub reads: std::sync::atomic::AtomicU64,
    /// How far past its base the clock moves within a frame by reads before they are counted
    /// (`u64::MAX`: no limit): the frame's length less a nanosecond. Counted, not clamped: a read
    /// past it still advances the clock (a guest that spins must not hang) and is counted in
    /// [`virtual_clock_overruns`].
    pub cap: std::sync::atomic::AtomicU64,
    pub behind: std::sync::atomic::AtomicU64,
    pub overruns: std::sync::atomic::AtomicU64,
}

static HOME_CLOCK: VirtualClockCells = VirtualClockCells {
    ns: std::sync::atomic::AtomicU64::new(u64::MAX),
    reads: std::sync::atomic::AtomicU64::new(0),
    cap: std::sync::atomic::AtomicU64::new(u64::MAX),
    behind: std::sync::atomic::AtomicU64::new(0),
    overruns: std::sync::atomic::AtomicU64::new(0),
};
static CLOCK: std::sync::atomic::AtomicPtr<VirtualClockCells> =
    std::sync::atomic::AtomicPtr::new((&raw const HOME_CLOCK).cast_mut());

#[inline]
fn clock() -> &'static VirtualClockCells {
    // SAFETY: CLOCK names HOME_CLOCK or cells a native machine keeps mapped until it moves them
    // home again ([`relocate_virtual_clock`]).
    unsafe { &*CLOCK.load(std::sync::atomic::Ordering::Acquire) }
}

/// Moves the virtual clock's cells to `to` (their values copied), or home with `None`.
///
/// # Safety
/// `to` stays mapped, readable and writable until the cells are moved home again; nothing reads
/// the clock on another thread meanwhile.
pub(crate) unsafe fn relocate_virtual_clock(to: Option<*mut VirtualClockCells>) {
    use std::sync::atomic::Ordering::Relaxed;
    let from = clock();
    let dst = to.unwrap_or((&raw const HOME_CLOCK).cast_mut());
    // SAFETY: caller contract (or HOME_CLOCK, always valid).
    let d = unsafe { &*dst };
    for (a, b) in [
        (&d.ns, &from.ns),
        (&d.reads, &from.reads),
        (&d.cap, &from.cap),
        (&d.behind, &from.behind),
        (&d.overruns, &from.overruns),
    ] {
        a.store(b.load(Relaxed), Relaxed);
    }
    CLOCK.store(dst, std::sync::atomic::Ordering::Release);
}

/// Each guest read of a virtual clock advances it by this much, so a guest loop that spins on
/// the clock sees time pass; the same reads in the same order give the same times. One
/// nanosecond is one tick of the counter `rdtsc` reports (it reports nanoseconds, so 1 GHz), so
/// consecutive reads are strictly increasing; a load frame's million reads cost a millisecond.
const VIRTUAL_READ_NS: u64 = 1;

/// Sets the read allowance of the current virtual frame (`Some(span)`, normally the frame's
/// length less a read's step), or none.
pub fn set_virtual_clock_cap(span_ns: Option<u64>) {
    clock().cap.store(span_ns.unwrap_or(u64::MAX), std::sync::atomic::Ordering::Relaxed);
}

/// Guest reads of the virtual clock that went past the frame's allowance since the process
/// started.
pub fn virtual_clock_overruns() -> u64 {
    clock().overruns.load(std::sync::atomic::Ordering::Relaxed)
}

/// Frame starts the clock had already passed (a frame's reads or a sleep jump took it beyond the
/// next base) since the process started.
pub fn virtual_clock_behind() -> u64 {
    clock().behind.load(std::sync::atomic::Ordering::Relaxed)
}

/// Starts a virtual frame at `next`: the clock reads exactly `next` from now, unless it is
/// already past it, in which case it stays where it is (never back) and the miss is counted in
/// [`virtual_clock_behind`]. Resets the frame's read count. Does nothing when the clock is the
/// host's.
pub fn set_virtual_clock_monotonic(next: u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(now) = virtual_clock_now() else { return };
    if next < now {
        clock().behind.fetch_add(1, Relaxed);
    }
    set_virtual_clock(Some(next.max(now)));
}

/// The clock's value for host-side readers (the launcher, telemetry, host `QueryPerformanceCounter`):
/// as [`guest_ns`], but a virtual clock is not advanced by the read.
pub fn guest_ns_peek() -> u64 {
    virtual_clock_now().unwrap_or_else(guest_ns)
}

/// Makes the guest's clock (`rdtsc`, so `GetTickCount`, `timeGetTime` and the performance
/// counter) a virtual one that reads `ns` plus a nanosecond per guest read, until set again; `None`
/// goes back to the host's clock. Runs that must repeat (`RS3_FIXED_FPS`) set it once a frame.
pub fn set_virtual_clock(ns: Option<u64>) {
    use std::sync::atomic::Ordering::Relaxed;
    clock().reads.store(0, Relaxed);
    clock().ns.store(ns.unwrap_or(u64::MAX), Relaxed);
}

/// The virtual clock's value now (what [`guest_ns`] would read, without counting a read), or
/// `None` when the clock is the host's.
pub fn virtual_clock_now() -> Option<u64> {
    use std::sync::atomic::Ordering::Relaxed;
    let v = clock().ns.load(Relaxed);
    (v != u64::MAX).then(|| v + clock().reads.load(Relaxed) * VIRTUAL_READ_NS)
}

/// The guest's time-stamp counter: nanoseconds since the first read (or [`calibrate_clock`]). The game
/// reads it thousands of times a frame (stats clocks), so on a CPU with an invariant TSC it is the host
/// TSC scaled by a rate measured once (10 ms at the first read) instead of a clock call.
pub fn guest_ns() -> u64 {
    virtual_ns().unwrap_or_else(host_ns)
}

/// One guest read of the virtual clock, or `None` when the clock is the host's. Whether there is a
/// virtual clock is read once: another thread may change it at any time. Atomics alone, so a
/// signal handler may call it.
#[inline]
pub(crate) fn virtual_ns() -> Option<u64> {
    use std::sync::atomic::Ordering::Relaxed;
    let v = clock().ns.load(Relaxed);
    if v == u64::MAX {
        return None;
    }
    let off = clock().reads.fetch_add(1, Relaxed) * VIRTUAL_READ_NS;
    if off > clock().cap.load(Relaxed) {
        clock().overruns.fetch_add(1, Relaxed);
    }
    Some(v.wrapping_add(off))
}

/// Measures the host's clock now, if no read did yet, so that a later [`guest_ns`] only reads. The
/// measuring runs `cpuid` and waits: not for a signal handler. Only native execution needs it.
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64"))]
pub(crate) fn calibrate_clock() {
    host_ns();
}

/// [`guest_ns`] on the host's clock, also while a virtual one is set.
pub(crate) fn host_ns() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        // (TSC at the start, nanoseconds per tick); None without an invariant TSC.
        static CAL: std::sync::OnceLock<Option<(u64, f64)>> = std::sync::OnceLock::new();
        if let Some((t0, per)) = *CAL.get_or_init(calibrate_tsc) {
            // SAFETY: rdtsc has no preconditions on x86-64.
            let t = unsafe { std::arch::x86_64::_rdtsc() };
            return (t.saturating_sub(t0) as f64 * per) as u64;
        }
    }
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

#[cfg(target_arch = "x86_64")]
fn calibrate_tsc() -> Option<(u64, f64)> {
    use std::arch::x86_64::{__cpuid, _rdtsc};
    // SAFETY: cpuid and rdtsc have no preconditions on x86-64.
    unsafe {
        if __cpuid(0x8000_0000).eax < 0x8000_0007 || __cpuid(0x8000_0007).edx & (1 << 8) == 0 {
            return None;
        }
        let (i0, t0) = (std::time::Instant::now(), _rdtsc());
        while i0.elapsed() < std::time::Duration::from_millis(10) {
            std::hint::spin_loop();
        }
        let (ns, t1) = (i0.elapsed().as_nanos() as f64, _rdtsc());
        (t1 > t0).then(|| (t0, ns / (t1 - t0) as f64))
    }
}

/// RDTSC: nanoseconds since the first call (the lifter puts it in EDX:EAX). It takes no
/// `Cpu`, so the block keeps its registers across the call (the stats clocks read it
/// thousands of times a frame).
pub extern "C" fn rdtsc() -> u64 {
    guest_ns()
}

fn sti(i: &Instruction, n: u32) -> u32 {
    let r = i.op_register(n);
    (r as u32).wrapping_sub(Register::ST0 as u32) & 7
}

fn is_st(i: &Instruction, n: u32) -> bool {
    i.op_kind(n) == OpKind::Register && (Register::ST0..=Register::ST7).contains(&i.op_register(n))
}

/// Memory operand as an f64: m32/m64 float, or m16/m32/m64 integer for `fi*`.
fn mem_as_f64(
    l: &mut Lifter<'_>,
    i: &Instruction,
    int: bool,
) -> Result<Value, ExecError> {
    let addr = l.ea(i, true)?;
    let eip = i.ip32();
    let size = i.memory_size().size();
    let v = match (int, size) {
        (false, 4) => {
            let f = l.load_mem_ty(addr, F32, eip);
            l.b.ins().fpromote(F64, f)
        }
        (false, 8) => l.load_mem_ty(addr, F64, eip),
        (true, 2) => {
            let v = l.load_mem(addr, 16, eip);
            let v16 = l.b.ins().ireduce(I16, v);
            let v = l.b.ins().sextend(I64, v16);
            l.b.ins().fcvt_from_sint(F64, v)
        }
        (true, 4) => {
            let v = l.load_mem(addr, 32, eip);
            let v = l.b.ins().sextend(I64, v);
            l.b.ins().fcvt_from_sint(F64, v)
        }
        (true, 8) => {
            let v = l.load_mem64(addr, eip);
            l.b.ins().fcvt_from_sint(F64, v)
        }
        _ => {
            return Err(ExecError::Unsupported {
                eip,
                mnemonic: format!("{:?} m{}", i.mnemonic(), size * 8),
            });
        }
    };
    Ok(v)
}

/// Runs the `x87` helper `op`. The x87 state the translation holds back is written back
/// first, and nothing is known about the state afterwards.
fn call(
    l: &mut Lifter<'_>,
    op: u32,
    arg: cranelift_codegen::ir::Value,
    idx: u32,
) -> cranelift_codegen::ir::Value {
    let ix = l.iconst(idx);
    call_idx(l, op, arg, ix)
}

/// Like [`call`], with a runtime `idx` (an I32 value).
fn call_idx(
    l: &mut Lifter<'_>,
    op: u32,
    arg: cranelift_codegen::ir::Value,
    idx: cranelift_codegen::ir::Value,
) -> cranelift_codegen::ir::Value {
    commit(l);
    let r = helper(l, op, arg, idx);
    l.x87 = Cache::default();
    r
}

/// The helper call itself (the state is already written back).
fn helper(
    l: &mut Lifter<'_>,
    op: u32,
    arg: cranelift_codegen::ir::Value,
    idx: cranelift_codegen::ir::Value,
) -> cranelift_codegen::ir::Value {
    let cpu = l.cpu;
    let o = l.iconst(op);
    let ptr = l.ptr;
    l.call_helper(
        x87 as *const () as usize,
        &[ptr, I32, I64, I32],
        &[I64],
        &[cpu, o, arg, idx],
    )
    .expect("x87 returns")
}

// ---------------------------------------------------------------- inline fast paths
//
// The common loads, stores and arithmetic run in the generated code. Arithmetic is inline
// only when the result is provably what `x87` computes: 24-bit precision with round to
// nearest (the game's mode after Direct3D 8 sets it) and both operands exact in f32. Then
// computing in f64 and rounding to f32 is the correctly rounded result (f64 has more than
// 2*24+2 bits). Anything else calls `x87`.

use cranelift_codegen::ir::types::{F32, F64, I8};
use cranelift_codegen::ir::{MemFlagsData, Value};

use crate::cpu::X87Fixup;

/// What a translation knows about the x87 state at the current point: TOP as a value loaded
/// once plus a delta fixed at translation time, the stack values already in SSA (by position
/// relative to that base), the addresses of the stack slots, and the control-word conditions.
///
/// Stack values are stored to `Cpu` as they are produced. TOP and the tag bits are not: pushes
/// and pops only move `delta` and the `set`/`clear` masks, and [`commit`] writes them back
/// (once, however many pushes and pops there were) before anything else reads them: block
/// exits, helper calls, and any instruction that is not known to leave them alone
/// ([`keeps_pending`]). A guest access that faults in between leaves `Cpu` as of the last
/// commit; [`fixup`] says what the dispatcher must add to make it exact.
///
/// Valid only along straight-line code: reset at each guest block start (the previous block
/// committed), after any `x87` helper call or MMX instruction, and restored around the
/// fast/slow diamonds below.
#[derive(Clone, Copy, Default)]
pub(crate) struct Cache {
    /// `Cpu`'s TOP (I32) as loaded, and its address offset (`8 * top`, pointer-sized).
    base: Option<Value>,
    base8: Option<Value>,
    /// The current TOP is `base + delta`; `Cpu` holds `base + cd`.
    delta: i32,
    cd: i32,
    /// Tag changes not yet in `Cpu`, by position relative to the TOP `Cpu` holds: bit `j` is
    /// register `(base + cd + j) & 7`, now empty (`set`) or valid (`clear`).
    set: u8,
    clear: u8,
    /// Host address of the register `(base + k) & 7` (by `k`).
    addrs: [Option<Value>; 8],
    /// Stack values by position relative to `base` (`(delta + i) & 7` for ST(i)), each with
    /// whether it is exact in f32 whenever precision control is 24-bit (a NaN may still be).
    slots: [Option<(Value, bool)>; 8],
    /// (round to nearest, 24-bit precision) as I8 conditions.
    cw: Option<(Value, Value)>,
}

impl Cache {
    fn slot(&self, i: u32) -> usize {
        (self.delta + i as i32).rem_euclid(8) as usize
    }

    fn pd(&self) -> i32 {
        (self.delta - self.cd).rem_euclid(8)
    }
}

/// Whether TOP or the tags differ from what `Cpu` holds.
pub(crate) fn dirty(l: &Lifter<'_>) -> bool {
    let c = &l.x87;
    c.base.is_some() && (c.pd() != 0 || c.set != 0 || c.clear != 0)
}

/// What the dispatcher must add to `Cpu`'s TOP and tag for them to be exact here.
pub(crate) fn fixup(l: &Lifter<'_>) -> X87Fixup {
    if !dirty(l) {
        return X87Fixup::default();
    }
    X87Fixup {
        pd: l.x87.pd() as u8,
        set: l.x87.set,
        clear: l.x87.clear,
    }
}

/// `(base + d) & 7` (I32).
fn rel(l: &mut Lifter<'_>, base: Value, d: i32) -> Value {
    let d = d.rem_euclid(8);
    if d == 0 {
        return base;
    }
    let t = l.b.ins().iadd_imm_s(base, i64::from(d));
    l.b.ins().band_imm_s(t, 7)
}

/// `Cpu`'s TOP as of the start of this run (I32), loaded once.
fn base(l: &mut Lifter<'_>) -> Value {
    if let Some(b) = l.x87.base {
        return b;
    }
    let t = l.b.ins().load(I8, MemFlagsData::trusted(), l.cpu, off::FPU_TOP);
    let t = l.b.ins().uextend(I32, t);
    let p = if l.ptr == I32 {
        t
    } else {
        l.b.ins().uextend(l.ptr, t)
    };
    let b8 = l.b.ins().ishl_imm_u(p, 3);
    let cw = l.x87.cw;
    l.x87 = Cache {
        base: Some(t),
        base8: Some(b8),
        cw,
        ..Cache::default()
    };
    t
}

/// TOP (0..7) as I32.
fn top(l: &mut Lifter<'_>) -> Value {
    let b = base(l);
    rel(l, b, l.x87.delta)
}

/// Host address of the register `k` places above `base`'s, offset by `off::FPU_ST`.
fn slot_addr(l: &mut Lifter<'_>, k: usize) -> Value {
    base(l);
    if let Some(a) = l.x87.addrs[k] {
        return a;
    }
    let b8 = l.x87.base8.expect("base loaded");
    let at = if k == 0 {
        b8
    } else {
        let t = l.b.ins().iadd_imm_s(b8, 8 * k as i64);
        l.b.ins().band_imm_s(t, 0x38)
    };
    let a = l.b.ins().iadd(l.cpu, at);
    l.x87.addrs[k] = Some(a);
    a
}

/// Host address of ST(i), offset by `off::FPU_ST` when loading or storing.
fn st_addr(l: &mut Lifter<'_>, i: u32) -> Value {
    base(l);
    let k = l.x87.slot(i);
    slot_addr(l, k)
}

/// ST(i), with whether it is f32-exact under 24-bit precision.
fn st_get_x(l: &mut Lifter<'_>, i: u32) -> (Value, bool) {
    base(l);
    let k = l.x87.slot(i);
    if let Some(v) = l.x87.slots[k] {
        return v;
    }
    let a = slot_addr(l, k);
    let v = l.b.ins().load(F64, MemFlagsData::trusted(), a, off::FPU_ST);
    l.x87.slots[k] = Some((v, false));
    (v, false)
}

fn st_get(l: &mut Lifter<'_>, i: u32) -> Value {
    st_get_x(l, i).0
}

/// ST(i) = v (stored, and remembered with its exactness).
fn st_set_x(l: &mut Lifter<'_>, i: u32, v: Value, exact: bool) {
    let a = st_addr(l, i);
    l.b.ins().store(MemFlagsData::trusted(), v, a, off::FPU_ST);
    let k = l.x87.slot(i);
    l.x87.slots[k] = Some((v, exact));
}

/// TOP -= 1, its tag valid (no code).
fn push_state(l: &mut Lifter<'_>) {
    base(l);
    let c = &mut l.x87;
    c.delta -= 1;
    let bit = 1u8 << c.pd();
    c.clear |= bit;
    c.set &= !bit;
    l.refresh_loc();
}

/// ST0's tag empty, TOP += 1 (no code).
fn pop_state(l: &mut Lifter<'_>) {
    base(l);
    let k = l.x87.slot(0);
    let c = &mut l.x87;
    c.slots[k] = None;
    let bit = 1u8 << c.pd();
    c.set |= bit;
    c.clear &= !bit;
    c.delta += 1;
    l.refresh_loc();
}

/// `push(v)`: TOP -= 1, ST0 = v, its tag valid; `exact`: `v` is f32-exact under 24-bit
/// precision.
fn push_x(l: &mut Lifter<'_>, v: Value, exact: bool) {
    push_state(l);
    st_set_x(l, 0, v, exact);
}

/// Writes TOP and the tags back to `Cpu` if they differ from what it holds. The code goes
/// in the current block and the cache then describes `Cpu` as exact: use [`commit_exit`] on
/// a path that leaves.
pub(crate) fn commit(l: &mut Lifter<'_>) {
    if !dirty(l) {
        return;
    }
    let c = l.x87;
    let b = c.base.expect("dirty means loaded");
    let held = rel(l, b, c.cd);
    if c.pd() != 0 {
        let n = rel(l, b, c.delta);
        let n8 = l.b.ins().ireduce(I8, n);
        l.b.ins().store(MemFlagsData::trusted(), n8, l.cpu, off::FPU_TOP);
    }
    if c.set != 0 || c.clear != 0 {
        // Rotate the masks (relative to the TOP `Cpu` holds) into register positions.
        let rot = |l: &mut Lifter<'_>, m: u8| {
            let m = l.iconst(u32::from(m));
            let x = l.b.ins().ishl(m, held);
            let y = l.b.ins().ushr_imm_u(x, 8);
            let r = l.b.ins().bor(x, y);
            l.b.ins().band_imm_s(r, 0xFF)
        };
        let tag = l.b.ins().load(I8, MemFlagsData::trusted(), l.cpu, off::FPU_TAG);
        let mut tag = l.b.ins().uextend(I32, tag);
        if c.clear != 0 {
            let m = rot(l, c.clear);
            let keep = l.b.ins().bnot(m);
            tag = l.b.ins().band(tag, keep);
        }
        if c.set != 0 {
            let m = rot(l, c.set);
            tag = l.b.ins().bor(tag, m);
        }
        let tag = l.b.ins().ireduce(I8, tag);
        l.b.ins().store(MemFlagsData::trusted(), tag, l.cpu, off::FPU_TAG);
    }
    l.x87.cd = c.delta;
    l.x87.set = 0;
    l.x87.clear = 0;
    l.refresh_loc();
}

/// [`commit`] on a path that leaves the block: the code that follows (the other arm of a
/// branch) still has the state pending.
pub(crate) fn commit_exit(l: &mut Lifter<'_>) {
    let saved = l.x87;
    commit(l);
    l.x87 = saved;
    l.refresh_loc();
}

/// Whether the instruction leaves the pending TOP and tag state alone: it neither calls a
/// helper that gets `Cpu` nor reads or writes the tags, and any exit it makes goes through
/// [`Lifter::leave`] / [`Lifter::exit_at`]. Others are preceded by [`commit`].
pub(crate) fn keeps_pending(i: &Instruction) -> bool {
    use iced_x86::FlowControl;
    if arith_kind(i.mnemonic()).is_some() {
        return true;
    }
    if i.flow_control() == FlowControl::ConditionalBranch {
        return true;
    }
    matches!(
        i.mnemonic(),
        M::Fld
            | M::Fild
            | M::Fld1
            | M::Fldz
            | M::Fst
            | M::Fstp
            | M::Fist
            | M::Fistp
            | M::Fisttp
            | M::Fxch
            | M::Fchs
            | M::Fabs
            | M::Frndint
            | M::Fsqrt
            | M::Fcom
            | M::Fcomp
            | M::Fucom
            | M::Fucomp
            | M::Fcompp
            | M::Fucompp
            | M::Ftst
            | M::Fnstsw
            | M::Fstsw
            | M::Fldcw
            | M::Fnstcw
            | M::Fstcw
            | M::Fnclex
            | M::Fclex
            | M::Sahf
            | M::Lahf
            | M::Nop
            | M::Mov
            | M::Movzx
            | M::Movsx
            | M::Lea
            | M::Push
            | M::Pop
            | M::Add
            | M::Sub
            | M::And
            | M::Or
            | M::Xor
            | M::Cmp
            | M::Test
            | M::Inc
            | M::Dec
            | M::Neg
            | M::Not
            | M::Shl
            | M::Shr
            | M::Sar
            | M::Sal
    )
}

/// Whether `i` may change the control word: it ends a run specialised for
/// [`crate::lift::SPEC_CW`] ([`crate::lift::X87Spec`]). `fnsave` re-initialises the FPU and
/// `fnstenv` masks every exception after storing.
pub(crate) fn changes_cw(i: &Instruction) -> bool {
    matches!(
        i.mnemonic(),
        M::Fldcw | M::Fninit | M::Fnsave | M::Fnstenv | M::Frstor | M::Fldenv
    )
}

/// Whether `i` has a specialised form under [`crate::lift::SPEC_CW`]: arithmetic, `fsqrt`,
/// `fst(p) m32`, `fist(p)` and `frndint` (their inline forms test the rounding or precision
/// control).
pub(crate) fn specialises(i: &Instruction) -> bool {
    arith_kind(i.mnemonic()).is_some()
        || matches!(i.mnemonic(), M::Fsqrt | M::Frndint | M::Fist | M::Fistp)
        || (matches!(i.mnemonic(), M::Fst | M::Fstp)
            && i.op_count() == 1
            && i.op_kind(0) == OpKind::Memory
            && i.memory_size().size() == 4)
}

/// A specialised instruction: counts it, and in check mode leaves with
/// [`crate::lift::EXIT_SPEC_MISMATCH`] unless the control word really is
/// [`crate::lift::SPEC_CW`] ([`crate::lift::is_spec_cw`]).
fn spec_site(l: &mut Lifter<'_>) {
    l.x87_spec_sites += 1;
    if !l.spec_check {
        return;
    }
    let cw = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_CW);
    let cw = l.b.ins().uextend(I32, cw);
    let cw = l.b.ins().band_imm_s(cw, i64::from(crate::lift::SPEC_CW_MASK));
    let ok = l.b.ins().icmp_imm_s(
        cranelift_codegen::ir::condcodes::IntCC::Equal,
        cw,
        i64::from(crate::lift::SPEC_CW & crate::lift::SPEC_CW_MASK),
    );
    leave_unless_with(l, ok, crate::lift::EXIT_SPEC_MISMATCH);
}

fn as_bits(l: &mut Lifter<'_>, v: Value) -> Value {
    l.b.ins().bitcast(I64, MemFlagsData::new(), v)
}

/// (round to nearest, 24-bit precision) as I8 conditions, computed once per straight run.
fn cw_conds(l: &mut Lifter<'_>) -> (Value, Value) {
    if let Some(c) = l.x87.cw {
        return c;
    }
    let c = (cw_clear(l, 0xC00), cw_clear(l, 0x300));
    l.x87.cw = Some(c);
    c
}

/// `v` is exact in f32 under 24-bit precision and not a NaN (I8): `known` values only need
/// the NaN test.
fn exact_or_known(l: &mut Lifter<'_>, v: Value, known: bool) -> Value {
    if known {
        l.b.ins()
            .fcmp(cranelift_codegen::ir::condcodes::FloatCC::Ordered, v, v)
    } else {
        exact_f32(l, v)
    }
}

/// The control word's bits under `mask` are all zero (I8 condition).
fn cw_clear(l: &mut Lifter<'_>, mask: u32) -> Value {
    let cw = l.b.ins().load(I16, MemFlagsData::trusted(), l.cpu, off::FPU_CW);
    let cw = l.b.ins().uextend(I32, cw);
    let m = l.b.ins().band_imm_s(cw, i64::from(mask));
    l.b.ins().icmp_imm_s(cranelift_codegen::ir::condcodes::IntCC::Equal, m, 0)
}

/// `v` is exactly an f32 (I8 condition; false for NaN).
fn exact_f32(l: &mut Lifter<'_>, v: Value) -> Value {
    let n = l.b.ins().fdemote(F32, v);
    let w = l.b.ins().fpromote(F64, n);
    l.b.ins().fcmp(cranelift_codegen::ir::condcodes::FloatCC::Equal, w, v)
}

/// `fst(p) m32`: round to nearest inline, other rounding modes through `x87`. Returns the
/// f32 bits (I32). The caller stores them, then pops: a fault in the store sees no pop.
fn store_f32(l: &mut Lifter<'_>) -> Value {
    if l.slow_site() {
        let z = zero64(l);
        let r = call(l, ST, z, ST_F32);
        return l.b.ins().ireduce(I32, r);
    }
    let v = st_get(l, 0);
    if l.spec {
        // Round to nearest (the guard): the conversion's own rounding.
        spec_site(l);
    } else {
        let (rn, _) = cw_conds(l);
        leave_unless(l, rn);
    }
    let f = l.b.ins().fdemote(F32, v);
    l.b.ins().bitcast(I32, MemFlagsData::new(), f)
}

/// Carries on in the current block when `ok`, else leaves for this guest instruction, which
/// the dispatcher then translates for the exact `x87` helper ([`crate::lift::EXIT_REDO`]).
/// The conditions are almost never false (the game runs round to nearest on f32 data), so the
/// inline path has no helper call to keep registers live across.
fn leave_unless(l: &mut Lifter<'_>, ok: Value) {
    leave_unless_with(l, ok, crate::lift::EXIT_REDO);
}

/// [`leave_unless`], leaving with exit `code`.
fn leave_unless_with(l: &mut Lifter<'_>, ok: Value, code: u32) {
    let on = l.b.create_block();
    let redo = l.b.create_block();
    l.b.ins().brif(ok, on, &[], redo, &[]);
    l.b.switch_to_block(redo);
    l.b.seal_block(redo);
    let eip = l.eip();
    l.exit_at(eip, code);
    l.b.switch_to_block(on);
    l.b.seal_block(on);
}

/// One arithmetic instruction, `form`/`reg`/`pops` as for `x87`'s ARITH; `arg` the memory
/// operand (ST0_ARG form), `arg_exact` when it is f32-exact (an m32 float or m16 int). Inline
/// when provably exact, else the dispatcher runs it through `x87`.
fn arith_x(
    l: &mut Lifter<'_>,
    kind: u32,
    form: u32,
    reg: u32,
    pops: bool,
    arg: Option<Value>,
    arg_exact: bool,
) {
    if l.slow_site() {
        let bits = match arg {
            Some(v) => as_bits(l, v),
            None => zero64(l),
        };
        let idx = kind | (form << 4) | (reg << 8) | (u32::from(pops) << 12);
        call(l, ARITH, bits, idx);
        return;
    }
    let ((a, ka), (b, kb)) = match form {
        F_ST0_ARG => {
            let a = st_get_x(l, 0);
            (a, (arg.expect("memory form"), arg_exact))
        }
        F_ST0_STI => (st_get_x(l, 0), st_get_x(l, reg)),
        _ => (st_get_x(l, reg), st_get_x(l, 0)),
    };
    let (x, y) = match kind {
        SUBR | DIVR => (b, a),
        _ => (a, b),
    };
    let r = match kind {
        ADD => l.b.ins().fadd(x, y),
        SUB | SUBR => l.b.ins().fsub(x, y),
        MUL => l.b.ins().fmul(x, y),
        _ => l.b.ins().fdiv(x, y),
    };
    let dest = if form == F_STI_ST0 { reg } else { 0 };
    if l.spec {
        // 53-bit precision and round to nearest (the guard): `x87` computes exactly the f64
        // operation, so the conditions below are constant true, the 24-bit select picks `r`,
        // and operand exactness does not matter.
        spec_site(l);
        let dest_at = st_addr(l, dest);
        l.b.ins().store(MemFlagsData::trusted(), r, dest_at, off::FPU_ST);
        let k = l.x87.slot(dest);
        l.x87.slots[k] = Some((r, false));
        if pops {
            pop_state(l);
        }
        return;
    }
    // Round to nearest, and either 53/64-bit precision (then `x87` computes plain f64) or
    // 24-bit precision with both operands exact in f32. No NaN among the operands is the
    // result not being one: operands known to be f32 values need no other test.
    let (rn, pc24) = cw_conds(l);
    let mut exact = l
        .b
        .ins()
        .fcmp(cranelift_codegen::ir::condcodes::FloatCC::Ordered, r, r);
    for (v, known) in [(a, ka), (b, kb)] {
        if !known {
            let e = exact_f32(l, v);
            exact = l.b.ins().band(exact, e);
        }
    }
    let wide = l.b.ins().bxor_imm_s(pc24, 1);
    let precise = l.b.ins().bor(wide, exact);
    let ok = l.b.ins().band(rn, precise);
    let dest_at = st_addr(l, dest);
    leave_unless(l, ok);
    // Round to f32 under 24-bit precision.
    let r32 = l.b.ins().fdemote(F32, r);
    let r32 = l.b.ins().fpromote(F64, r32);
    let r = l.b.ins().select(pc24, r32, r);
    l.b.ins().store(MemFlagsData::trusted(), r, dest_at, off::FPU_ST);
    // The result is rounded to f32 under 24-bit precision, and exact otherwise.
    let k = l.x87.slot(dest);
    l.x87.slots[k] = Some((r, true));
    if pops {
        pop_state(l);
    }
}

/// `fcom`-family: C0/C2/C3 from ST0 vs `b` (as `compare_sw`), then `pops` (0, 1 or 2).
fn compare_inline(l: &mut Lifter<'_>, b: Option<Value>, reg: u32, pops: u32) {
    use cranelift_codegen::ir::condcodes::FloatCC;
    let a = st_get(l, 0);
    let b = match b {
        Some(v) => v,
        None => st_get(l, reg),
    };
    let sw = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_SW);
    let sw = l.b.ins().uextend(I32, sw);
    let sw = l.b.ins().band_imm_s(sw, !0x4500);
    let uno = l.b.ins().fcmp(FloatCC::Unordered, a, b);
    let lt = l.b.ins().fcmp(FloatCC::LessThan, a, b);
    let eq = l.b.ins().fcmp(FloatCC::Equal, a, b);
    let (c0, c3, c023) = (l.iconst(0x100), l.iconst(0x4000), l.iconst(0x4500));
    let zero = l.iconst(0);
    let v = l.b.ins().select(eq, c3, zero);
    let v = l.b.ins().select(lt, c0, v);
    let v = l.b.ins().select(uno, c023, v);
    let sw = l.b.ins().bor(sw, v);
    let sw = l.b.ins().ireduce(I16, sw);
    l.b.ins().store(l_misc(), sw, l.cpu, off::FPU_SW);
    // Fused with `fnstsw ax`, the tail and the jcc (`lift::X87Fuse`): the jcc's condition,
    // straight from the operands. The status word above is still stored.
    if let Some((jcc, mask)) = l.x87_next.take() {
        let c = match crate::lift::x87_outcome_cc(mask) {
            Ok(cc) => l.b.ins().fcmp(cc, a, b),
            Err(k) => l.b.ins().iconst(cranelift_codegen::ir::types::I8, i64::from(k)),
        };
        l.x87_branch = Some((jcc, c));
        l.x87_fused += 1;
    }
    for _ in 0..pops {
        pop_state(l);
    }
}

fn l_misc() -> MemFlagsData {
    MemFlagsData::trusted()
}

/// `fist(p)`: under truncation or round to nearest inline (range checked: out of range or NaN
/// stores the integer indefinite), other rounding modes through `x87`. Returns the integer
/// (I64); the caller stores it, then pops.
fn fist_inline(l: &mut Lifter<'_>, bits: u32) -> Value {
    use cranelift_codegen::ir::condcodes::IntCC;
    if l.slow_site() {
        let z64 = zero64(l);
        return call(l, FIST, z64, bits << 12);
    }
    let v = st_get(l, 0);
    if l.spec {
        // Round to nearest (the guard).
        spec_site(l);
        let n = l.b.ins().nearest(v);
        return fist_range(l, n, bits);
    }
    let cw = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_CW);
    let cw = l.b.ins().uextend(I32, cw);
    let rc = l.b.ins().ushr_imm_u(cw, 10);
    let rc = l.b.ins().band_imm_s(rc, 3);
    let is_rn = l.b.ins().icmp_imm_s(IntCC::Equal, rc, 0);
    let is_tr = l.b.ins().icmp_imm_s(IntCC::Equal, rc, 3);
    let ok = l.b.ins().bor(is_rn, is_tr);
    leave_unless(l, ok);
    let n = l.b.ins().nearest(v);
    let z = l.b.ins().trunc(v);
    let r = l.b.ins().select(is_rn, n, z);
    fist_range(l, r, bits)
}

/// `fisttp(p)`: truncation whatever the rounding mode, so no condition on the control word
/// (the range check is `fist`'s). Returns the integer (I64); the caller stores it, then pops.
fn fisttp_inline(l: &mut Lifter<'_>, bits: u32) -> Value {
    let v = st_get(l, 0);
    let r = l.b.ins().trunc(v);
    fist_range(l, r, bits)
}

/// The integer for the already rounded `r`: out of range or NaN gives the integer indefinite.
fn fist_range(l: &mut Lifter<'_>, r: Value, bits: u32) -> Value {
    use cranelift_codegen::ir::condcodes::FloatCC;
    let (lo, hi, min) = match bits {
        16 => (f64::from(i16::MIN), f64::from(i16::MAX), i64::from(i16::MIN)),
        32 => (f64::from(i32::MIN), f64::from(i32::MAX), i64::from(i32::MIN)),
        _ => (-(2f64.powi(63)), 2f64.powi(63), i64::MIN),
    };
    let lo = l.b.ins().f64const(lo);
    let hi = l.b.ins().f64const(hi);
    let ge = l.b.ins().fcmp(FloatCC::GreaterThanOrEqual, r, lo);
    let in_hi = if bits == 64 {
        l.b.ins().fcmp(FloatCC::LessThan, r, hi)
    } else {
        l.b.ins().fcmp(FloatCC::LessThanOrEqual, r, hi)
    };
    let inside = l.b.ins().band(ge, in_hi);
    let i = l.b.ins().fcvt_to_sint_sat(I64, r);
    let indefinite = l.b.ins().iconst(I64, min);
    l.b.ins().select(inside, i, indefinite)
}

fn zero64(l: &mut Lifter<'_>) -> cranelift_codegen::ir::Value {
    l.b.ins().iconst(I64, 0)
}

fn arith_kind(m: M) -> Option<(u32, bool, bool)> {
    // (kind, pops, int)
    Some(match m {
        M::Fadd => (ADD, false, false),
        M::Faddp => (ADD, true, false),
        M::Fiadd => (ADD, false, true),
        M::Fsub => (SUB, false, false),
        M::Fsubp => (SUB, true, false),
        M::Fisub => (SUB, false, true),
        M::Fsubr => (SUBR, false, false),
        M::Fsubrp => (SUBR, true, false),
        M::Fisubr => (SUBR, false, true),
        M::Fmul => (MUL, false, false),
        M::Fmulp => (MUL, true, false),
        M::Fimul => (MUL, false, true),
        M::Fdiv => (DIV, false, false),
        M::Fdivp => (DIV, true, false),
        M::Fidiv => (DIV, false, true),
        M::Fdivr => (DIVR, false, false),
        M::Fdivrp => (DIVR, true, false),
        M::Fidivr => (DIVR, false, true),
        _ => return None,
    })
}

/// Returns `Ok(true)` if `i` was handled here.
pub(crate) fn lift(l: &mut Lifter<'_>, i: &Instruction) -> Result<bool, ExecError> {
    let eip = i.ip32();
    let m = i.mnemonic();
    if let Some((kind, pops, int)) = arith_kind(m) {
        if i.op_count() == 1 && i.op_kind(0) == OpKind::Memory {
            let v = mem_as_f64(l, i, int)?;
            let exact = i.memory_size().size() == if int { 2 } else { 4 };
            arith_x(l, kind, F_ST0_ARG, 0, false, Some(v), exact);
        } else if i.op_count() == 2 && is_st(i, 0) && is_st(i, 1) {
            if sti(i, 0) == 0 && !pops {
                arith_x(l, kind, F_ST0_STI, sti(i, 1), false, None, false);
            } else {
                // Intel semantics: `fsub(p) st(i), st0` gives st(i) = st(i) - st0, and `fsubr(p)` gives st0 - st(i).
                arith_x(l, kind, F_STI_ST0, sti(i, 0), pops, None, false);
            }
        } else if i.op_count() == 0 {
            // `faddp` with no operands = faddp st1, st0
            arith_x(l, kind, F_STI_ST0, 1, true, None, false);
        } else {
            return Err(ExecError::Unsupported {
                eip,
                mnemonic: format!("{m:?}"),
            });
        }
        return Ok(true);
    }
    match m {
        M::Fld => {
            if is_st(i, 0) {
                let (v, exact) = st_get_x(l, sti(i, 0));
                push_x(l, v, exact);
            } else {
                let size = i.memory_size().size();
                if size == 10 {
                    let addr = l.ea(i, true)?;
                    let mant = l.load_mem64(addr, eip);
                    let hi = l.b.ins().iadd_imm_s(addr, 8);
                    let se = l.load_mem(hi, 16, eip);
                    call_idx(l, LD80, mant, se);
                } else {
                    let v = mem_as_f64(l, i, false)?;
                    push_x(l, v, size == 4);
                }
            }
        }
        M::Fild => {
            let v = mem_as_f64(l, i, true)?;
            // A 16-bit integer is exact in f32; wider ones may not be.
            push_x(l, v, i.memory_size().size() == 2);
        }
        M::Fnsave | M::Fnstenv | M::Frstor | M::Fldenv => {
            // Each may change the control word: the specialised run ends.
            l.spec = false;
            let env_only = matches!(m, M::Fnstenv | M::Fldenv);
            let write = matches!(m, M::Fnsave | M::Fnstenv);
            let addr = l.ea(i, true)?;
            let len = if env_only { 28 } else { 108 };
            let p = l.host_addr_checked(addr, len, eip, write);
            let p = if l.ptr == I64 {
                p
            } else {
                l.b.ins().uextend(I64, p)
            };
            call(
                l,
                if write { SAVE } else { RESTORE },
                p,
                u32::from(env_only),
            );
        }
        M::Fld1 | M::Fldz => {
            let v = l.b.ins().f64const(if m == M::Fld1 { 1.0 } else { 0.0 });
            push_x(l, v, true);
        }
        M::Fst | M::Fstp => {
            let pop = if m == M::Fstp { POP } else { 0 };
            if is_st(i, 0) {
                let (v, exact) = st_get_x(l, 0);
                st_set_x(l, sti(i, 0), v, exact);
                if pop != 0 {
                    pop_state(l);
                }
            } else {
                let size = i.memory_size().size();
                let addr = l.ea(i, true)?;
                let z = zero64(l);
                match size {
                    // The store first, then the pop: a fault in the store has not popped.
                    4 => {
                        let v = store_f32(l);
                        l.store_mem(addr, v, 32, eip);
                        if pop != 0 {
                            pop_state(l);
                        }
                    }
                    8 => {
                        let v = st_get(l, 0);
                        let bits = as_bits(l, v);
                        l.store_mem64(addr, bits, eip);
                        if pop != 0 {
                            pop_state(l);
                        }
                    }
                    10 => {
                        let se = call(l, ST80_SE, z, 0);
                        let se = l.b.ins().ireduce(I32, se);
                        let mant = call(l, ST80_MANT, z, 0);
                        l.store_mem64(addr, mant, eip);
                        let hi = l.b.ins().iadd_imm_s(addr, 8);
                        l.store_mem(hi, se, 16, eip);
                        if pop != 0 {
                            pop_state(l);
                        }
                    }
                    _ => {
                        return Err(ExecError::Unsupported {
                            eip,
                            mnemonic: format!("{m:?} m{}", size * 8),
                        });
                    }
                }
            }
        }
        M::Fist | M::Fistp | M::Fisttp => {
            let size = i.memory_size().size() as u32;
            let addr = l.ea(i, true)?;
            let v = if m == M::Fisttp {
                fisttp_inline(l, size * 8)
            } else {
                fist_inline(l, size * 8)
            };
            match size {
                2 => {
                    let v = l.b.ins().ireduce(I32, v);
                    l.store_mem(addr, v, 16, eip);
                }
                4 => {
                    let v = l.b.ins().ireduce(I32, v);
                    l.store_mem(addr, v, 32, eip);
                }
                _ => l.store_mem64(addr, v, eip),
            }
            // After the store: a fault in it has not popped.
            if m != M::Fist {
                pop_state(l);
            }
        }
        M::Fxch => {
            let r = if i.op_count() == 0 {
                1
            } else if is_st(i, 1) && sti(i, 0) == 0 {
                sti(i, 1)
            } else {
                sti(i, 0)
            };
            let (a, b) = (st_get_x(l, 0), st_get_x(l, r));
            st_set_x(l, 0, b.0, b.1);
            st_set_x(l, r, a.0, a.1);
        }
        M::Fchs | M::Fabs => {
            let (v, exact) = st_get_x(l, 0);
            let r = if m == M::Fchs {
                l.b.ins().fneg(v)
            } else {
                l.b.ins().fabs(v)
            };
            st_set_x(l, 0, r, exact);
        }
        M::Frndint => {
            // Round to an integer per RC (no precision step, as `x87`).
            use cranelift_codegen::ir::condcodes::IntCC;
            let (v, exact) = st_get_x(l, 0);
            if l.spec {
                // Round to nearest (the guard).
                spec_site(l);
                let r = l.b.ins().nearest(v);
                st_set_x(l, 0, r, exact);
                return Ok(true);
            }
            let cw = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_CW);
            let cw = l.b.ins().uextend(I32, cw);
            let rc = l.b.ins().ushr_imm_u(cw, 10);
            let rc = l.b.ins().band_imm_s(rc, 3);
            let (n, fl, ce, tr) = (
                l.b.ins().nearest(v),
                l.b.ins().floor(v),
                l.b.ins().ceil(v),
                l.b.ins().trunc(v),
            );
            let is0 = l.b.ins().icmp_imm_s(IntCC::Equal, rc, 0);
            let is1 = l.b.ins().icmp_imm_s(IntCC::Equal, rc, 1);
            let is2 = l.b.ins().icmp_imm_s(IntCC::Equal, rc, 2);
            let r = l.b.ins().select(is2, ce, tr);
            let r = l.b.ins().select(is1, fl, r);
            let r = l.b.ins().select(is0, n, r);
            st_set_x(l, 0, r, exact);
        }
        M::Fsqrt => {
            // Inline under the same conditions as arithmetic, else `x87`.
            if l.slow_site() {
                let z = zero64(l);
                call(l, SQRT, z, 0);
            } else if l.spec {
                // 53-bit precision, round to nearest (the guard): the f64 square root.
                spec_site(l);
                let v = st_get(l, 0);
                let r = l.b.ins().sqrt(v);
                st_set_x(l, 0, r, false);
            } else {
                let (v, known) = st_get_x(l, 0);
                let (rn, pc24) = cw_conds(l);
                let exact = exact_or_known(l, v, known);
                let wide = l.b.ins().bxor_imm_s(pc24, 1);
                let precise = l.b.ins().bor(wide, exact);
                let ok = l.b.ins().band(rn, precise);
                leave_unless(l, ok);
                let r = l.b.ins().sqrt(v);
                let r32 = l.b.ins().fdemote(F32, r);
                let r32 = l.b.ins().fpromote(F64, r32);
                let r = l.b.ins().select(pc24, r32, r);
                st_set_x(l, 0, r, true);
            }
        }
        M::Fninit => {
            l.spec = false;
            let z = zero64(l);
            call(l, INIT, z, 0);
        }
        M::Fxam => {
            let z = zero64(l);
            call(l, XAM, z, 0);
        }
        M::Ffree => {
            let z = zero64(l);
            call(l, FREE, z, sti(i, 0));
        }
        M::Fcom | M::Fcomp | M::Fucom | M::Fucomp | M::Fcompp | M::Fucompp | M::Ftst => {
            let pops = match m {
                M::Fcomp | M::Fucomp => POP,
                M::Fcompp | M::Fucompp => POP2,
                _ => 0,
            };
            let npops = match pops {
                POP => 1,
                POP2 => 2,
                _ => 0,
            };
            if m == M::Ftst {
                let z = l.b.ins().f64const(0.0);
                compare_inline(l, Some(z), 0, 0);
            } else if i.op_count() >= 1 && i.op_kind(0) == OpKind::Memory {
                let v = mem_as_f64(l, i, false)?;
                compare_inline(l, Some(v), 0, npops);
            } else {
                let r = if i.op_count() == 0 {
                    1
                } else if i.op_count() == 2 {
                    sti(i, 1)
                } else {
                    sti(i, 0)
                };
                compare_inline(l, None, r, npops);
            }
        }
        M::Fcomi | M::Fucomi | M::Fcomip | M::Fucomip => {
            let z = zero64(l);
            let pop = if matches!(m, M::Fcomip | M::Fucomip) {
                POP
            } else {
                0
            };
            call(l, COMI, z, sti(i, 1) | pop);
        }
        M::Fnstsw | M::Fstsw => {
            // (sw & !0x3800) | TOP << 11
            let sw = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_SW);
            let sw = l.b.ins().uextend(I32, sw);
            let sw = l.b.ins().band_imm_s(sw, !0x3800);
            let t = top(l);
            let t = l.b.ins().ishl_imm_u(t, 11);
            let v = l.b.ins().bor(sw, t);
            if i.op_kind(0) == OpKind::Register {
                l.write_reg(Register::AX, v, i)?;
            } else {
                let addr = l.ea(i, true)?;
                l.store_mem(addr, v, 16, eip);
            }
        }
        M::Fldcw => {
            let addr = l.ea(i, true)?;
            let v = l.load_mem(addr, 16, eip);
            let v = l.b.ins().ireduce(I16, v);
            l.b.ins().store(l_misc(), v, l.cpu, off::FPU_CW);
            l.x87.cw = None;
            // A value's "f32-exact under 24-bit precision" mark was made under the old
            // precision control (an arithmetic result under 53-bit precision is not): drop
            // them.
            for s in l.x87.slots.iter_mut().flatten() {
                s.1 = false;
            }
            if !l.spec_plant {
                l.spec = false;
            }
        }
        M::Fnstcw | M::Fstcw => {
            let addr = l.ea(i, true)?;
            let v = l.b.ins().load(I16, l_misc(), l.cpu, off::FPU_CW);
            let v = l.b.ins().uextend(I32, v);
            l.store_mem(addr, v, 16, eip);
        }
        M::Fnclex | M::Fclex => {}
        M::Fsin
        | M::Fcos
        | M::Fsincos
        | M::Fptan
        | M::Fpatan
        | M::Fyl2x
        | M::Fyl2xp1
        | M::F2xm1
        | M::Fscale
        | M::Fprem
        | M::Fprem1 => {
            let kind = match m {
                M::Fsin => T_SIN,
                M::Fcos => T_COS,
                M::Fsincos => T_SINCOS,
                M::Fptan => T_PTAN,
                M::Fpatan => T_PATAN,
                M::Fyl2x => T_YL2X,
                M::Fyl2xp1 => T_YL2XP1,
                M::F2xm1 => T_2XM1,
                M::Fscale => T_SCALE,
                M::Fprem => T_PREM,
                _ => T_PREM1,
            };
            let z = zero64(l);
            call(l, TRANS, z, kind);
        }
        M::Fldpi | M::Fldl2e | M::Fldl2t | M::Fldln2 | M::Fldlg2 => {
            let k = match m {
                M::Fldpi => 0,
                M::Fldl2e => 1,
                M::Fldl2t => 2,
                M::Fldln2 => 3,
                _ => 4,
            };
            let z = zero64(l);
            call(l, LD_K, z, k);
        }
        M::Cpuid => {
            let cpu = l.cpu;
            let ptr = l.ptr;
            l.call_helper(cpuid as *const () as usize, &[ptr], &[], &[cpu]);
        }
        M::Rdtsc => {
            let ns = l
                .call_helper(rdtsc as *const () as usize, &[], &[I64], &[])
                .expect("rdtsc returns");
            let lo = l.b.ins().ireduce(I32, ns);
            let hi = l.b.ins().ushr_imm_u(ns, 32);
            let hi = l.b.ins().ireduce(I32, hi);
            l.set_gpr(EAX, lo);
            l.set_gpr(2, hi);
        }
        M::Sahf => {
            // SF ZF AF PF CF from AH
            let ah = l.load_cpu(
                cranelift_codegen::ir::types::I8,
                off::GPR + 4 * EAX as i32 + 1,
            );
            let ah = l.b.ins().uextend(I32, ah);
            let mask = flag::SF | flag::ZF | flag::AF | flag::PF | flag::CF;
            let bits = l.b.ins().band_imm_s(ah, i64::from(mask));
            let f = l.load_cpu(I32, off::FLAGS);
            let f = l.b.ins().band_imm_s(f, i64::from(!mask as i32));
            let f = l.b.ins().bor(f, bits);
            l.store_cpu(f, off::FLAGS);
        }
        M::Lahf => {
            let f = l.load_cpu(I32, off::FLAGS);
            let mask = flag::SF | flag::ZF | flag::AF | flag::PF | flag::CF;
            let v = l.b.ins().band_imm_s(f, i64::from(mask));
            let v = l.b.ins().bor_imm_s(v, 2);
            let v = l.b.ins().ireduce(cranelift_codegen::ir::types::I8, v);
            l.store_cpu(v, off::GPR + 4 * EAX as i32 + 1);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod clock_tests {
    #[test]
    fn the_guest_clock_counts_nanoseconds() {
        let a = super::guest_ns();
        let t = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let b = super::guest_ns();
        let host = t.elapsed().as_nanos() as f64;
        let ratio = (b - a) as f64 / host;
        assert!((0.98..1.02).contains(&ratio), "guest clock ran at {ratio} of real time");
    }

    #[test]
    fn the_guest_clock_never_goes_back() {
        let mut last = super::guest_ns();
        for _ in 0..100_000 {
            let n = super::guest_ns();
            assert!(n >= last);
            last = n;
        }
    }
}
