//! MMX: UE2's `appMemcpy` fast path (`movq`, `movntq`, `emms`, `prefetchnta`, `sfence`),
//! `movd`, and the integer instructions (with the Pentium III's SSE additions on MMX
//! registers: `pshufw`, `pinsrw`, `pextrw`, `pmovmskb`, `pavg*`, `pmin*`/`pmax*`, `psadbw`,
//! `pmulhuw`) that the sound engine's mixer, Bink and D3DDrv use. 3DNow! is absent, as the
//! CPUID we report (an Intel Pentium III) has none. MMX registers have their own 64-bit storage
//! (`X87State::mm`) instead of aliasing the f64 x87 stack; as on hardware, an MMX instruction
//! sets TOP to 0 and marks every register valid, and `emms` marks them empty.

use cranelift_codegen::ir::condcodes::IntCC;
use std::sync::atomic::{AtomicU64, Ordering};

use cranelift_codegen::ir::types::{I8, I8X16, I16X8, I32, I32X4, I64, I64X2};
use cranelift_codegen::ir::{Endianness, InstBuilder, MemFlagsData, Type, Value};
use cranelift_frontend::FuncInstBuilder;
use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use crate::ExecError;
use crate::cpu::{Cpu, off};
use crate::lift::Lifter;

fn mm_index(r: Register) -> Option<i32> {
    let (lo, hi, x) = (Register::MM0 as u32, Register::MM7 as u32, r as u32);
    (lo..=hi).contains(&x).then(|| (x - lo) as i32)
}

fn mm_offset(n: i32) -> i32 {
    off::MM + 8 * n
}

/// TOP = 0 and all tags valid, as any MMX instruction leaves them.
pub(crate) fn touch(l: &mut Lifter) {
    let zero = l.b.ins().iconst(I8, 0);
    l.store_cpu(zero, off::FPU_TOP);
    l.store_cpu(zero, off::FPU_TAG);
    l.x87 = crate::x87::Cache::default();
}

/// Lifts `i` if it is in the supported MMX subset; `Ok(false)` otherwise.
pub(crate) fn lift(l: &mut Lifter, i: &Instruction) -> Result<bool, ExecError> {
    use Mnemonic as M;
    let eip = i.ip32();
    match i.mnemonic() {
        M::Prefetchnta
        | M::Prefetcht0
        | M::Prefetcht1
        | M::Prefetcht2
        | M::Sfence
        | M::Lfence
        | M::Mfence => {}
        M::Emms => {
            let empty = l.b.ins().iconst(I8, 0xFF_i64);
            l.store_cpu(empty, off::FPU_TAG);
            l.x87 = crate::x87::Cache::default();
        }
        M::Movq | M::Movntq => {
            let dst = mm_index(i.op0_register());
            let src = mm_index(i.op1_register());
            match (i.op0_kind(), i.op1_kind(), dst, src) {
                (OpKind::Register, OpKind::Memory, Some(d), _) => {
                    let a = l.ea(i, true)?;
                    let v = l.load_mem64(a, eip);
                    l.store_cpu(v, mm_offset(d));
                }
                (OpKind::Memory, OpKind::Register, _, Some(s)) => {
                    let a = l.ea(i, true)?;
                    let v = l.load_cpu(I64, mm_offset(s));
                    l.store_mem64(a, v, eip);
                }
                (OpKind::Register, OpKind::Register, Some(d), Some(s)) => {
                    let v = l.load_cpu(I64, mm_offset(s));
                    l.store_cpu(v, mm_offset(d));
                }
                _ => return Ok(false), // SSE2 forms (xmm) are not part of the Pentium III
            }
            touch(l);
        }
        M::Movd => {
            match (mm_index(i.op0_register()), mm_index(i.op1_register())) {
                (Some(d), None) => {
                    let v = if i.op1_kind() == OpKind::Memory {
                        let a = l.ea(i, true)?;
                        l.load_mem(a, 32, eip)
                    } else {
                        l.read_reg(i.op1_register(), i)?
                    };
                    let v = l.b.ins().uextend(I64, v);
                    l.store_cpu(v, mm_offset(d));
                }
                (None, Some(s)) => {
                    let v = l.load_cpu(I32, mm_offset(s));
                    if i.op0_kind() == OpKind::Memory {
                        let a = l.ea(i, true)?;
                        l.store_mem(a, v, 32, eip);
                    } else {
                        l.write_reg(i.op0_register(), v, i)?;
                    }
                }
                _ => return Ok(false),
            }
            touch(l);
        }
        m if INT_OPS.contains(&m) => return lift_int(l, i),
        _ => return Ok(false),
    }
    Ok(true)
}

/// The integer instructions, run by [`int_helper`]; the op is the index in this list.
const INT_OPS: &[Mnemonic] = {
    use Mnemonic as M;
    &[
        M::Paddb,
        M::Paddw,
        M::Paddd,
        M::Paddq,
        M::Paddsb,
        M::Paddsw,
        M::Paddusb,
        M::Paddusw,
        M::Psubb,
        M::Psubw,
        M::Psubd,
        M::Psubq,
        M::Psubsb,
        M::Psubsw,
        M::Psubusb,
        M::Psubusw,
        M::Pmullw,
        M::Pmulhw,
        M::Pmulhuw,
        M::Pmaddwd,
        M::Pmuludq,
        M::Pand,
        M::Pandn,
        M::Por,
        M::Pxor,
        M::Pcmpeqb,
        M::Pcmpeqw,
        M::Pcmpeqd,
        M::Pcmpgtb,
        M::Pcmpgtw,
        M::Pcmpgtd,
        M::Packsswb,
        M::Packssdw,
        M::Packuswb,
        M::Punpcklbw,
        M::Punpcklwd,
        M::Punpckldq,
        M::Punpckhbw,
        M::Punpckhwd,
        M::Punpckhdq,
        M::Psllw,
        M::Pslld,
        M::Psllq,
        M::Psrlw,
        M::Psrld,
        M::Psrlq,
        M::Psraw,
        M::Psrad,
        M::Pshufw,
        M::Pinsrw,
        M::Pextrw,
        M::Pmovmskb,
        M::Pavgb,
        M::Pavgw,
        M::Pminsw,
        M::Pmaxsw,
        M::Pminub,
        M::Pmaxub,
        M::Psadbw,
    ]
};

/// Operand encoding for [`int_helper`]: 0..=7 an MMX register, [`MEM`] the staged memory
/// operand (`Cpu::sse_tmp`), [`GPR`]+n a general register, [`IMM`] the immediate.
const MEM: u32 = 8;
const GPR: u32 = 16;
const IMM: u32 = 32;

fn lift_int(l: &mut Lifter, i: &Instruction) -> Result<bool, ExecError> {
    use Mnemonic as M;
    let op = INT_OPS
        .iter()
        .position(|&m| m == i.mnemonic())
        .expect("listed") as u32;
    let gpr = |r: Register| {
        let x = r as u32;
        (Register::EAX as u32..=Register::EDI as u32)
            .contains(&x)
            .then(|| GPR + x - Register::EAX as u32)
    };
    let operand = |n: u32| -> Option<u32> {
        match i.op_kind(n) {
            OpKind::Register => mm_index(i.op_register(n))
                .map(|r| r as u32)
                .or_else(|| gpr(i.op_register(n))),
            OpKind::Memory => Some(MEM),
            OpKind::Immediate8 => Some(IMM),
            _ => None,
        }
    };
    let (Some(dst), Some(src)) = (operand(0), operand(1)) else {
        return Ok(false);
    };
    // The MMX forms only: an XMM operand is SSE2, which the Pentium III lacks.
    let dst_ok = dst < MEM || (matches!(i.mnemonic(), M::Pextrw | M::Pmovmskb) && dst >= GPR);
    if !dst_ok || ((GPR..IMM).contains(&src) && i.mnemonic() != M::Pinsrw) {
        return Ok(false);
    }
    let imm = match i.mnemonic() {
        M::Pshufw | M::Pinsrw | M::Pextrw => u32::from(i.immediate8()),
        _ if src == IMM => u32::from(i.immediate8()),
        _ => 0,
    };
    if l.mmx_legacy {
        lift_int_legacy(l, i, op, dst, src, imm)?;
    } else {
        lift_int_values(l, i, op, dst, src, imm)?;
    }
    touch(l);
    Ok(true)
}

/// The old lowering (`RS3_MMX_LEGACY=1`): [`int_helper`] reads and writes the operands in `Cpu`,
/// so the block's registers are stored before the call and reloaded after.
fn lift_int_legacy(
    l: &mut Lifter,
    i: &Instruction,
    op: u32,
    dst: u32,
    src: u32,
    imm: u32,
) -> Result<(), ExecError> {
    if src == MEM {
        let a = l.ea(i, true)?;
        let v = if i.mnemonic() == Mnemonic::Pinsrw {
            let v = l.load_mem(a, 16, i.ip32());
            l.b.ins().uextend(I64, v)
        } else {
            l.load_mem64(a, i.ip32())
        };
        l.store_cpu(v, off::SSE_TMP);
    }
    let cpu = l.cpu;
    let ptr = l.ptr;
    let (ov, dv, sv, iv) = (l.iconst(op), l.iconst(dst), l.iconst(src), l.iconst(imm));
    l.call_helper(
        int_helper as *const () as usize,
        &[ptr, I32, I32, I32, I32],
        &[],
        &[cpu, ov, dv, sv, iv],
    );
    Ok(())
}

/// The default lowering: the operands as I64 values, the op inline ([`inline_op`]) or as a call
/// to its pure-value helper ([`PURE`]), which gets no `Cpu` pointer, so the block's registers
/// stay in host registers across it.
fn lift_int_values(
    l: &mut Lifter,
    i: &Instruction,
    op: u32,
    dst: u32,
    src: u32,
    imm: u32,
) -> Result<(), ExecError> {
    let m = i.mnemonic();
    let s = match src {
        0..=7 => l.load_cpu(I64, mm_offset(src as i32)),
        MEM => {
            let a = l.ea(i, true)?;
            if m == Mnemonic::Pinsrw {
                let v = l.load_mem(a, 16, i.ip32());
                l.b.ins().uextend(I64, v)
            } else {
                l.load_mem64(a, i.ip32())
            }
        }
        IMM => l.b.ins().iconst(I64, i64::from(imm)),
        _ => {
            let v = l.read_reg(i.op1_register(), i)?;
            l.b.ins().uextend(I64, v)
        }
    };
    // A GPR destination (`pextrw`, `pmovmskb`) is not an input.
    let d = if dst < MEM {
        l.load_cpu(I64, mm_offset(dst as i32))
    } else {
        l.b.ins().iconst(I64, 0)
    };
    let count = (src == IMM).then_some(imm as u8);
    let r = match inline_op(l, m, d, s, count, imm as u8) {
        Some(r) => r,
        None => {
            HELPER_LOWERED[op as usize].fetch_add(1, Ordering::Relaxed);
            let iv = l.iconst(imm);
            l.call_helper(
                PURE[op as usize] as *const () as usize,
                &[I64, I64, I32],
                &[I64],
                &[d, s, iv],
            )
            .expect("one result")
        }
    };
    if dst < MEM {
        l.store_cpu(r, mm_offset(dst as i32));
    } else {
        let v = l.b.ins().ireduce(I32, r);
        l.write_reg(i.op0_register(), v, i)?;
    }
    Ok(())
}

fn little() -> MemFlagsData {
    MemFlagsData::new().with_endianness(Endianness::Little)
}

/// The 64-bit value `v` as the low half of a vector of `t` lanes.
fn vec_of(l: &mut Lifter, t: Type, v: Value) -> Value {
    let w = l.b.ins().scalar_to_vector(I64X2, v);
    l.b.ins().bitcast(t, little(), w)
}

/// The low 64 bits of vector `v`.
fn scalar_of(l: &mut Lifter, v: Value) -> Value {
    let w = l.b.ins().bitcast(I64X2, little(), v);
    l.b.ins().extractlane(w, 0)
}

/// A lane-wise op `f` on `d` and `s` as vectors of `t` lanes; the lanes above the 64 bits
/// hold garbage the result drops. A compare gives all-ones or zero lanes, as `pcmp*` does.
fn lane_op(
    l: &mut Lifter,
    t: Type,
    d: Value,
    s: Value,
    f: impl FnOnce(FuncInstBuilder<'_, '_>, Value, Value) -> Value,
) -> Value {
    let (x, y) = (vec_of(l, t, d), vec_of(l, t, s));
    let r = f(l.b.ins(), x, y);
    scalar_of(l, r)
}

/// `packsswb`/`packuswb` (`wide` = `I16X8`) and `packssdw` (`I32X4`): `d`'s lanes then `s`'s,
/// narrowed with saturation (`signed` or to unsigned from signed).
fn pack_op(l: &mut Lifter, wide: Type, d: Value, s: Value, signed: bool) -> Value {
    let dv = l.b.ins().scalar_to_vector(I64X2, d);
    let both = l.b.ins().insertlane(dv, s, 1);
    let both = l.b.ins().bitcast(wide, little(), both);
    let r = if signed {
        l.b.ins().snarrow(both, both)
    } else {
        l.b.ins().unarrow(both, both)
    };
    scalar_of(l, r)
}

/// `punpcklwd` (`shift` 0) / `punpckhwd` (32): `d`'s and `s`'s words from that half
/// interleaved, `d`'s first.
fn unpack_words(l: &mut Lifter, d: Value, s: Value, shift: i64) -> Value {
    let spread = |l: &mut Lifter, v: Value| {
        let v = l.b.ins().ushr_imm_u(v, shift);
        let lo = l.b.ins().band_imm_s(v, 0xFFFF);
        let hi = l.b.ins().band_imm_s(v, 0xFFFF_0000);
        let hi = l.b.ins().ishl_imm_u(hi, 16);
        l.b.ins().bor(lo, hi)
    };
    let (x, y) = (spread(l, d), spread(l, s));
    let y = l.b.ins().ishl_imm_u(y, 16);
    l.b.ins().bor(x, y)
}

/// `punpcklbw` (`shift` 0) / `punpckhbw` (32), likewise for bytes.
fn unpack_bytes(l: &mut Lifter, d: Value, s: Value, shift: i64) -> Value {
    let spread = |l: &mut Lifter, v: Value| {
        let v = l.b.ins().ushr_imm_u(v, shift);
        let v = l.b.ins().band_imm_s(v, 0xFFFF_FFFF);
        let t = l.b.ins().ishl_imm_u(v, 16);
        let v = l.b.ins().bor(v, t);
        let v = l.b.ins().band_imm_s(v, 0x0000_FFFF_0000_FFFF);
        let t = l.b.ins().ishl_imm_u(v, 8);
        let v = l.b.ins().bor(v, t);
        l.b.ins().band_imm_s(v, 0x00FF_00FF_00FF_00FF)
    };
    let (x, y) = (spread(l, d), spread(l, s));
    let y = l.b.ins().ishl_imm_u(y, 8);
    l.b.ins().bor(x, y)
}

/// A lane of `w` bits all ones.
const fn lane_mask(w: u32) -> u64 {
    if w == 64 { u64::MAX } else { (1 << w) - 1 }
}

/// `v`'s low `w` bits repeated in every `w`-bit lane.
const fn rep(v: u64, w: u32) -> u64 {
    let mut r = 0;
    let mut k = 0;
    while k < 64 {
        r |= (v & lane_mask(w)) << k;
        k += w;
    }
    r
}

fn k64(l: &mut Lifter, v: u64) -> Value {
    l.b.ins().iconst(I64, v as i64)
}

/// Wrapping `w`-bit lane add on whole I64 values: the lanes' low bits add without carrying
/// across (top bits masked off), and each top bit is the xor of the operands' and the carry.
fn add_lanes(l: &mut Lifter, a: Value, b: Value, w: u32) -> Value {
    let h = rep(1 << (w - 1), w);
    let ins = l.b.ins();
    let x = ins.band_imm_s(a, !h as i64);
    let y = l.b.ins().band_imm_s(b, !h as i64);
    let sum = l.b.ins().iadd(x, y);
    let t = l.b.ins().bxor(a, b);
    let t = l.b.ins().band_imm_s(t, h as i64);
    l.b.ins().bxor(sum, t)
}

/// Wrapping `w`-bit lane subtract: each lane's top bit is set in the minuend and cleared in the
/// subtrahend, so no lane borrows from the next; the true top bit is fixed up after.
fn sub_lanes(l: &mut Lifter, a: Value, b: Value, w: u32) -> Value {
    let h = rep(1 << (w - 1), w);
    let x = l.b.ins().bor_imm_s(a, h as i64);
    let y = l.b.ins().band_imm_s(b, !h as i64);
    let diff = l.b.ins().isub(x, y);
    let nb = l.b.ins().bnot(b);
    let t = l.b.ins().bxor(a, nb);
    let t = l.b.ins().band_imm_s(t, h as i64);
    l.b.ins().bxor(diff, t)
}

/// `psll`/`psrl`/`psra` (`kind` 0/1/2) on `w`-bit lanes, by the immediate `count` or by the
/// 64-bit value `s`. Counts past `w - 1` give 0, or every lane's sign for `psra`.
fn shift_lanes(l: &mut Lifter, a: Value, s: Value, count: Option<u8>, w: u32, kind: u8) -> Value {
    let lane = lane_mask(w);
    let ones = rep(1, w);
    if let Some(c) = count {
        let c = u32::from(c);
        if kind != 2 && c >= w {
            return k64(l, 0);
        }
        let c = c.min(w - 1);
        let ci = i64::from(c);
        return match (w, kind) {
            (64, 0) => l.b.ins().ishl_imm_u(a, ci),
            (64, _) => l.b.ins().ushr_imm_u(a, ci),
            (_, 0) => {
                let v = l.b.ins().ishl_imm_u(a, ci);
                l.b.ins().band_imm_s(v, rep((lane << c) & lane, w) as i64)
            }
            (_, 1) => {
                let v = l.b.ins().ushr_imm_u(a, ci);
                l.b.ins().band_imm_s(v, rep(lane >> c, w) as i64)
            }
            _ => {
                let keep = rep(lane >> c, w);
                let v = l.b.ins().ushr_imm_u(a, ci);
                let lo = l.b.ins().band_imm_s(v, keep as i64);
                let sign = l.b.ins().ushr_imm_u(a, i64::from(w - 1));
                let sign = l.b.ins().band_imm_s(sign, ones as i64);
                let fill = l.b.ins().imul_imm_s(sign, lane as i64);
                let hi = l.b.ins().band_imm_s(fill, !keep as i64);
                l.b.ins().bor(lo, hi)
            }
        };
    }
    let big = l
        .b
        .ins()
        .icmp_imm_u(IntCC::UnsignedGreaterThan, s, i64::from(w - 1));
    // The count clamped (`psra`) or cut (the others, whose result is 0 when `big`) to w - 1.
    let c = if kind == 2 {
        let top = k64(l, u64::from(w - 1));
        l.b.ins().select(big, top, s)
    } else {
        l.b.ins().band_imm_s(s, i64::from(w - 1))
    };
    let r = match (w, kind) {
        (64, 0) => l.b.ins().ishl(a, c),
        (64, _) => l.b.ins().ushr(a, c),
        (_, 0) => {
            let lv = k64(l, lane);
            let m = l.b.ins().ishl(lv, c);
            let m = l.b.ins().band_imm_s(m, lane as i64);
            let m = l.b.ins().imul_imm_s(m, ones as i64);
            let v = l.b.ins().ishl(a, c);
            l.b.ins().band(v, m)
        }
        (_, 1) => {
            let lv = k64(l, lane);
            let m = l.b.ins().ushr(lv, c);
            let m = l.b.ins().imul_imm_s(m, ones as i64);
            let v = l.b.ins().ushr(a, c);
            l.b.ins().band(v, m)
        }
        _ => {
            let lv = k64(l, lane);
            let keep = l.b.ins().ushr(lv, c);
            let keep = l.b.ins().imul_imm_s(keep, ones as i64);
            let v = l.b.ins().ushr(a, c);
            let lo = l.b.ins().band(v, keep);
            let sign = l.b.ins().ushr_imm_u(a, i64::from(w - 1));
            let sign = l.b.ins().band_imm_s(sign, ones as i64);
            let fill = l.b.ins().imul_imm_s(sign, lane as i64);
            let hi = l.b.ins().band_not(fill, keep);
            l.b.ins().bor(lo, hi)
        }
    };
    if kind == 2 {
        r
    } else {
        let zero = k64(l, 0);
        l.b.ins().select(big, zero, r)
    }
}

/// The ops with a vector or SWAR form ([`inline_op`]'s other half): saturating add and subtract,
/// the 16-bit multiplies, compares, packs and unpacks, which the sound mixer's resampler runs
/// per sample. `RS3_MMX_VEC=0` leaves them to their pure-value helpers.
fn vector_op(l: &mut Lifter, m: Mnemonic, d: Value, s: Value) -> Option<Value> {
    use Mnemonic as M;
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("RS3_MMX_VEC").as_deref() != Ok("0")) {
        return None;
    }
    let r = match m {
        M::Paddsb => lane_op(l, I8X16, d, s, |b, x, y| b.sadd_sat(x, y)),
        M::Paddsw => lane_op(l, I16X8, d, s, |b, x, y| b.sadd_sat(x, y)),
        M::Paddusb => lane_op(l, I8X16, d, s, |b, x, y| b.uadd_sat(x, y)),
        M::Paddusw => lane_op(l, I16X8, d, s, |b, x, y| b.uadd_sat(x, y)),
        M::Psubsb => lane_op(l, I8X16, d, s, |b, x, y| b.ssub_sat(x, y)),
        M::Psubsw => lane_op(l, I16X8, d, s, |b, x, y| b.ssub_sat(x, y)),
        M::Psubusb => lane_op(l, I8X16, d, s, |b, x, y| b.usub_sat(x, y)),
        M::Psubusw => lane_op(l, I16X8, d, s, |b, x, y| b.usub_sat(x, y)),
        M::Pmullw => lane_op(l, I16X8, d, s, |b, x, y| b.imul(x, y)),
        M::Pmulhw => {
            // The high halves of the signed 32-bit products, which fit 16 bits (no saturation).
            let (x, y) = (vec_of(l, I16X8, d), vec_of(l, I16X8, s));
            let (x, y) = (l.b.ins().swiden_low(x), l.b.ins().swiden_low(y));
            let p = l.b.ins().imul(x, y);
            let p = l.b.ins().sshr_imm_s(p, 16);
            let r = l.b.ins().snarrow(p, p);
            scalar_of(l, r)
        }
        M::Pcmpeqb => lane_op(l, I8X16, d, s, |b, x, y| b.icmp(IntCC::Equal, x, y)),
        M::Pcmpeqw => lane_op(l, I16X8, d, s, |b, x, y| b.icmp(IntCC::Equal, x, y)),
        M::Pcmpeqd => lane_op(l, I32X4, d, s, |b, x, y| b.icmp(IntCC::Equal, x, y)),
        M::Pcmpgtb => lane_op(l, I8X16, d, s, |b, x, y| {
            b.icmp(IntCC::SignedGreaterThan, x, y)
        }),
        M::Pcmpgtw => lane_op(l, I16X8, d, s, |b, x, y| {
            b.icmp(IntCC::SignedGreaterThan, x, y)
        }),
        M::Pcmpgtd => lane_op(l, I32X4, d, s, |b, x, y| {
            b.icmp(IntCC::SignedGreaterThan, x, y)
        }),
        M::Pmaddwd => {
            // The low four words widen to dwords, multiply, and neighbours add (wrapping, as
            // 0x8000 * 0x8000 * 2 does on hardware).
            let (x, y) = (vec_of(l, I16X8, d), vec_of(l, I16X8, s));
            let (x, y) = (l.b.ins().swiden_low(x), l.b.ins().swiden_low(y));
            let p = l.b.ins().imul(x, y);
            let r = l.b.ins().iadd_pairwise(p, p);
            scalar_of(l, r)
        }
        M::Packsswb => pack_op(l, I16X8, d, s, true),
        M::Packuswb => pack_op(l, I16X8, d, s, false),
        M::Packssdw => pack_op(l, I32X4, d, s, true),
        M::Punpcklwd => unpack_words(l, d, s, 0),
        M::Punpckhwd => unpack_words(l, d, s, 32),
        M::Punpcklbw => unpack_bytes(l, d, s, 0),
        M::Punpckhbw => unpack_bytes(l, d, s, 32),
        _ => return None,
    };
    Some(r)
}

/// `m` on I64 operands inline, for the ops that are a few ALU instructions; `None` for those
/// left to their pure-value helper. `count` is a shift's immediate count.
fn inline_op(
    l: &mut Lifter,
    m: Mnemonic,
    d: Value,
    s: Value,
    count: Option<u8>,
    imm: u8,
) -> Option<Value> {
    use Mnemonic as M;
    let r = match m {
        M::Pand => l.b.ins().band(d, s),
        M::Pandn => l.b.ins().band_not(s, d),
        M::Por => l.b.ins().bor(d, s),
        M::Pxor => l.b.ins().bxor(d, s),
        M::Paddq => l.b.ins().iadd(d, s),
        M::Psubq => l.b.ins().isub(d, s),
        M::Paddb => add_lanes(l, d, s, 8),
        M::Paddw => add_lanes(l, d, s, 16),
        M::Paddd => add_lanes(l, d, s, 32),
        M::Psubb => sub_lanes(l, d, s, 8),
        M::Psubw => sub_lanes(l, d, s, 16),
        M::Psubd => sub_lanes(l, d, s, 32),
        M::Psllw => shift_lanes(l, d, s, count, 16, 0),
        M::Pslld => shift_lanes(l, d, s, count, 32, 0),
        M::Psllq => shift_lanes(l, d, s, count, 64, 0),
        M::Psrlw => shift_lanes(l, d, s, count, 16, 1),
        M::Psrld => shift_lanes(l, d, s, count, 32, 1),
        M::Psrlq => shift_lanes(l, d, s, count, 64, 1),
        M::Psraw => shift_lanes(l, d, s, count, 16, 2),
        M::Psrad => shift_lanes(l, d, s, count, 32, 2),
        M::Punpckldq => {
            let lo = l.b.ins().band_imm_s(d, 0xFFFF_FFFF);
            let hi = l.b.ins().ishl_imm_u(s, 32);
            l.b.ins().bor(lo, hi)
        }
        M::Punpckhdq => {
            let lo = l.b.ins().ushr_imm_u(d, 32);
            let hi = l.b.ins().band_imm_s(s, 0xFFFF_FFFF_0000_0000_u64 as i64);
            l.b.ins().bor(lo, hi)
        }
        M::Pmuludq => {
            let x = l.b.ins().band_imm_s(d, 0xFFFF_FFFF);
            let y = l.b.ins().band_imm_s(s, 0xFFFF_FFFF);
            l.b.ins().imul(x, y)
        }
        M::Pextrw => {
            let v = l.b.ins().ushr_imm_u(s, i64::from(16 * (imm & 3)));
            l.b.ins().band_imm_s(v, 0xFFFF)
        }
        M::Pinsrw => {
            let k = 16 * u32::from(imm & 3);
            let kept = l.b.ins().band_imm_s(d, !(0xFFFF_u64 << k) as i64);
            let w = l.b.ins().band_imm_s(s, 0xFFFF);
            let w = l.b.ins().ishl_imm_u(w, i64::from(k));
            l.b.ins().bor(kept, w)
        }
        M::Pshufw => {
            let mut r = None;
            for k in 0..4u32 {
                let sel = u32::from(imm >> (2 * k)) & 3;
                let v = l.b.ins().ushr_imm_u(s, i64::from(16 * sel));
                let v = l.b.ins().band_imm_s(v, 0xFFFF);
                let v = l.b.ins().ishl_imm_u(v, i64::from(16 * k));
                r = Some(match r {
                    None => v,
                    Some(acc) => l.b.ins().bor(acc, v),
                });
            }
            r.expect("four words")
        }
        _ => return vector_op(l, m, d, s),
    };
    Some(r)
}

/// How many times each of [`INT_OPS`] was lowered to a call of its pure-value helper (not
/// inline IR), counted when a block is translated.
static HELPER_LOWERED: [AtomicU64; INT_OPS.len()] = [const { AtomicU64::new(0) }; INT_OPS.len()];

/// The MMX integer ops lowered to a helper call so far, with how many times each: the ops with
/// no inline form, or whose inline form is off. A translation-time count, not an execution one.
pub fn helper_lowered() -> Vec<(Mnemonic, u64)> {
    INT_OPS
        .iter()
        .zip(&HELPER_LOWERED)
        .map(|(&m, n)| (m, n.load(Ordering::Relaxed)))
        .filter(|&(_, n)| n > 0)
        .collect()
}

/// A pure-value helper: `INT_OPS[op]` on the destination, source and immediate.
type PureFn = extern "C" fn(u64, u64, u32) -> u64;

extern "C" fn pure<const OP: usize>(d: u64, s: u64, imm: u32) -> u64 {
    int_op(INT_OPS[OP], d, s, imm as u8)
}

macro_rules! pure_table {
    ($($n:literal)*) => { [$(pure::<$n> as PureFn),*] };
}

/// [`pure`] for each op in [`INT_OPS`], by index.
const PURE: [PureFn; INT_OPS.len()] = pure_table!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29
    30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58
);

/// The MMX integer ops the lifter supports.
pub fn int_ops() -> &'static [Mnemonic] {
    INT_OPS
}

/// The reference semantics of `m` (one of [`int_ops`]) on 64-bit operands, as the legacy
/// helper runs it: `d` the destination, `s` the source (a shift count, a GPR or `m16` zero
/// extended), `imm` the immediate byte.
pub fn reference(m: Mnemonic, d: u64, s: u64, imm: u8) -> u64 {
    int_op(m, d, s, imm)
}

fn read(c: &Cpu, n: u32, imm: u32) -> u64 {
    match n {
        0..=7 => c.fpu.mm[n as usize],
        MEM => u64::from(c.sse_tmp[0]) | (u64::from(c.sse_tmp[1]) << 32),
        IMM => u64::from(imm),
        _ => u64::from(c.gpr[((n - GPR) & 7) as usize]),
    }
}

/// Runs integer instruction `INT_OPS[op]` on its operands.
///
/// # Safety
/// `cpu` must point to the running machine's `Cpu`.
unsafe extern "C" fn int_helper(cpu: *mut Cpu, op: u32, dst: u32, src: u32, imm: u32) {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let (d, s) = (read(c, dst, imm), read(c, src, imm));
    let r = int_op(INT_OPS[op as usize], d, s, imm as u8);
    match dst {
        0..=7 => c.fpu.mm[dst as usize] = r,
        _ => c.gpr[((dst - GPR) & 7) as usize] = r as u32,
    }
}

fn lanes<const W: u32>(d: u64, s: u64, f: impl Fn(u64, u64) -> u64) -> u64 {
    let mask = if W == 64 { u64::MAX } else { (1u64 << W) - 1 };
    (0..64 / W).fold(0, |r, k| {
        let (x, y) = ((d >> (k * W)) & mask, (s >> (k * W)) & mask);
        r | ((f(x, y) & mask) << (k * W))
    })
}

/// Sign-extends the low `w` bits.
fn sx(v: u64, w: u32) -> i64 {
    ((v << (64 - w)) as i64) >> (64 - w)
}

fn sat_s(v: i64, w: u32) -> u64 {
    let (lo, hi) = (-(1i64 << (w - 1)), (1i64 << (w - 1)) - 1);
    v.clamp(lo, hi) as u64
}

fn sat_u(v: i64, w: u32) -> u64 {
    v.clamp(0, (1i64 << w) - 1) as u64
}

fn field(v: u64, w: u32, k: u32) -> u64 {
    (v >> (k * w)) & ((1u64 << w) - 1)
}

/// Interleaves the low (or high) halves of `d` and `s` in `w`-bit lanes: d0 s0 d1 s1 ...
fn unpack(d: u64, s: u64, w: u32, high: bool) -> u64 {
    let n = 32 / w;
    let base = if high { n } else { 0 };
    (0..n).fold(0, |r, k| {
        r | (field(d, w, base + k) << (2 * k * w)) | (field(s, w, base + k) << ((2 * k + 1) * w))
    })
}

/// Packs `d`'s then `s`'s `w`-bit lanes into `w/2`-bit lanes with saturation.
fn pack(d: u64, s: u64, w: u32, signed_out: bool) -> u64 {
    let n = 64 / w;
    let h = w / 2;
    let one = |v: u64| {
        let x = sx(v, w);
        if signed_out {
            sat_s(x, h) & ((1u64 << h) - 1)
        } else {
            sat_u(x, h)
        }
    };
    (0..n).fold(0, |r, k| {
        r | (one(field(d, w, k)) << (k * h)) | (one(field(s, w, k)) << ((n + k) * h))
    })
}

fn shift(d: u64, count: u64, w: u32, kind: u8) -> u64 {
    let big = count > u64::from(w - 1);
    lanes_w(d, w, |x| match kind {
        0 if big => 0,
        0 => x << count,
        1 if big => 0,
        1 => x >> count,
        _ => (sx(x, w) >> count.min(u64::from(w - 1))) as u64,
    })
}

fn lanes_w(d: u64, w: u32, f: impl Fn(u64) -> u64) -> u64 {
    match w {
        16 => lanes::<16>(d, 0, |x, _| f(x)),
        32 => lanes::<32>(d, 0, |x, _| f(x)),
        _ => lanes::<64>(d, 0, |x, _| f(x)),
    }
}

/// One MMX integer instruction on 64-bit operands. Inlined into each [`pure`] helper, whose op
/// is a constant, so the `match` folds away there.
#[inline(always)]
fn int_op(m: Mnemonic, d: u64, s: u64, imm: u8) -> u64 {
    use Mnemonic as M;
    match m {
        M::Paddb => lanes::<8>(d, s, |x, y| x + y),
        M::Paddw => lanes::<16>(d, s, |x, y| x + y),
        M::Paddd => lanes::<32>(d, s, |x, y| x + y),
        M::Paddq => d.wrapping_add(s),
        M::Paddsb => lanes::<8>(d, s, |x, y| sat_s(sx(x, 8) + sx(y, 8), 8)),
        M::Paddsw => lanes::<16>(d, s, |x, y| sat_s(sx(x, 16) + sx(y, 16), 16)),
        M::Paddusb => lanes::<8>(d, s, |x, y| sat_u((x + y) as i64, 8)),
        M::Paddusw => lanes::<16>(d, s, |x, y| sat_u((x + y) as i64, 16)),
        M::Psubb => lanes::<8>(d, s, |x, y| x.wrapping_sub(y)),
        M::Psubw => lanes::<16>(d, s, |x, y| x.wrapping_sub(y)),
        M::Psubd => lanes::<32>(d, s, |x, y| x.wrapping_sub(y)),
        M::Psubq => d.wrapping_sub(s),
        M::Psubsb => lanes::<8>(d, s, |x, y| sat_s(sx(x, 8) - sx(y, 8), 8)),
        M::Psubsw => lanes::<16>(d, s, |x, y| sat_s(sx(x, 16) - sx(y, 16), 16)),
        M::Psubusb => lanes::<8>(d, s, |x, y| sat_u(x as i64 - y as i64, 8)),
        M::Psubusw => lanes::<16>(d, s, |x, y| sat_u(x as i64 - y as i64, 16)),
        M::Pmullw => lanes::<16>(d, s, |x, y| (sx(x, 16) * sx(y, 16)) as u64),
        M::Pmulhw => lanes::<16>(d, s, |x, y| ((sx(x, 16) * sx(y, 16)) >> 16) as u64),
        M::Pmulhuw => lanes::<16>(d, s, |x, y| (x * y) >> 16),
        M::Pmaddwd => (0..2).fold(0, |r, k| {
            let p = |j| sx(field(d, 16, j), 16) * sx(field(s, 16, j), 16);
            let v = (p(2 * k) + p(2 * k + 1)) as u64 & 0xFFFF_FFFF;
            r | (v << (32 * k))
        }),
        M::Pmuludq => (d & 0xFFFF_FFFF) * (s & 0xFFFF_FFFF),
        M::Pand => d & s,
        M::Pandn => !d & s,
        M::Por => d | s,
        M::Pxor => d ^ s,
        M::Pcmpeqb => lanes::<8>(d, s, |x, y| if x == y { 0xFF } else { 0 }),
        M::Pcmpeqw => lanes::<16>(d, s, |x, y| if x == y { 0xFFFF } else { 0 }),
        M::Pcmpeqd => lanes::<32>(d, s, |x, y| if x == y { u64::MAX } else { 0 }),
        M::Pcmpgtb => lanes::<8>(d, s, |x, y| if sx(x, 8) > sx(y, 8) { 0xFF } else { 0 }),
        M::Pcmpgtw => lanes::<16>(d, s, |x, y| if sx(x, 16) > sx(y, 16) { 0xFFFF } else { 0 }),
        M::Pcmpgtd => lanes::<32>(
            d,
            s,
            |x, y| {
                if sx(x, 32) > sx(y, 32) { u64::MAX } else { 0 }
            },
        ),
        M::Packsswb => pack(d, s, 16, true),
        M::Packssdw => pack(d, s, 32, true),
        M::Packuswb => pack(d, s, 16, false),
        M::Punpcklbw => unpack(d, s, 8, false),
        M::Punpcklwd => unpack(d, s, 16, false),
        M::Punpckldq => unpack(d, s, 32, false),
        M::Punpckhbw => unpack(d, s, 8, true),
        M::Punpckhwd => unpack(d, s, 16, true),
        M::Punpckhdq => unpack(d, s, 32, true),
        M::Psllw => shift(d, s, 16, 0),
        M::Pslld => shift(d, s, 32, 0),
        M::Psllq => shift(d, s, 64, 0),
        M::Psrlw => shift(d, s, 16, 1),
        M::Psrld => shift(d, s, 32, 1),
        M::Psrlq => shift(d, s, 64, 1),
        M::Psraw => shift(d, s, 16, 2),
        M::Psrad => shift(d, s, 32, 2),
        M::Pshufw => (0..4).fold(0, |r, k| {
            r | (field(s, 16, u32::from(imm >> (2 * k)) & 3) << (16 * k))
        }),
        M::Pinsrw => {
            let k = u32::from(imm & 3) * 16;
            (d & !(0xFFFF << k)) | ((s & 0xFFFF) << k)
        }
        M::Pextrw => field(s, 16, u32::from(imm & 3)),
        M::Pmovmskb => (0..8).fold(0, |r, k| r | (((s >> (8 * k + 7)) & 1) << k)),
        M::Pavgb => lanes::<8>(d, s, |x, y| (x + y + 1) >> 1),
        M::Pavgw => lanes::<16>(d, s, |x, y| (x + y + 1) >> 1),
        M::Pminsw => lanes::<16>(d, s, |x, y| if sx(x, 16) < sx(y, 16) { x } else { y }),
        M::Pmaxsw => lanes::<16>(d, s, |x, y| if sx(x, 16) > sx(y, 16) { x } else { y }),
        M::Pminub => lanes::<8>(d, s, |x, y| x.min(y)),
        M::Pmaxub => lanes::<8>(d, s, |x, y| x.max(y)),
        M::Psadbw => (0..8)
            .map(|k| field(d, 8, k).abs_diff(field(s, 8, k)))
            .sum(),
        _ => unreachable!("not an MMX integer op: {m:?}"),
    }
}
