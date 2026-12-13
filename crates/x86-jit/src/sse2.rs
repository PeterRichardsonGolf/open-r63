//! SSE2 integer instructions on XMM registers: `movdqa`/`movdqu`/`movd`/`movq`, the 128-bit
//! forms of the MMX integer set (`padd*`, `psub*`, `pmul*`, `pcmp*`, `pack*`, `punpck*`,
//! shifts, min/max, average, `psadbw`, `pmaddwd`, `pmuludq`), `pshufd`/`pshuflw`/`pshufhw`,
//! the byte shifts `pslldq`/`psrldq`, and `pextrw`/`pinsrw`/`pmovmskb` on XMM.
//!
//! The Pentium III CPUID we report has no SSE2, but the community mod DLLs (the arcade
//! audio one, for a start) are built with it, so the translator runs it anyway.
//!
//! Reference semantics: [`reference`] works on two 64-bit halves. Every lane-wise op is the MMX
//! op ([`crate::mmx::reference`]) run on each half with the same shift count; the others
//! (pack, unpack, shuffles, byte shifts, the scalar results) are written out here. Logic and
//! moves are inline IR; everything else is a call to [`helper`], which gets values, not `Cpu`,
//! so the block's guest registers stay in host registers. No instruction here touches MXCSR or
//! EFLAGS.
//!
//! The double-precision bit operations (`andpd`, `unpcklpd`, `movmskpd`, ...) and moves are here
//! too; the arithmetic, compares and conversions, which depend on MXCSR, are in [`crate::sse2d`].
//! `pause` and `clflush` do nothing; `movnti` is a plain store.

use cranelift_codegen::ir::InstBuilder;
use cranelift_codegen::ir::types::{I32, I64};
use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use crate::ExecError;
use crate::cpu::off;
use crate::lift::Lifter;
use crate::mmx;
use crate::sse::{check_aligned, gld, gst, ld, st, xo};

type H = [u64; 2];

/// The XMM register number (0-7) of `r`.
pub(crate) fn xmm_index(r: Register) -> Option<i32> {
    let (lo, hi, x) = (Register::XMM0 as u32, Register::XMM7 as u32, r as u32);
    (lo..=hi).contains(&x).then(|| (x - lo) as i32)
}

fn is_gpr32(r: Register) -> bool {
    (Register::EAX as u32..=Register::EDI as u32).contains(&(r as u32))
}

/// Ops run by [`helper`]; the op is the index in this list.
const OPS: &[Mnemonic] = {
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
        M::Punpcklqdq,
        M::Punpckhqdq,
        M::Psllw,
        M::Pslld,
        M::Psllq,
        M::Psrlw,
        M::Psrld,
        M::Psrlq,
        M::Psraw,
        M::Psrad,
        M::Pslldq,
        M::Psrldq,
        M::Pshufd,
        M::Pshuflw,
        M::Pshufhw,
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
        // Double-precision shuffles and sign mask: bit operations, no MXCSR.
        M::Unpcklpd,
        M::Unpckhpd,
        M::Shufpd,
        M::Movmskpd,
    ]
};

/// The ops that the lifter emits inline (logic) or specially (moves).
const OTHERS: &[Mnemonic] = {
    use Mnemonic as M;
    &[
        M::Pand,
        M::Pandn,
        M::Por,
        M::Pxor,
        M::Andpd,
        M::Andnpd,
        M::Orpd,
        M::Xorpd,
        M::Movapd,
        M::Movupd,
        M::Movntpd,
        M::Pause,
        M::Clflush,
        M::Movnti,
        M::Movdqa,
        M::Movdqu,
        M::Movntdq,
        M::Movd,
        M::Movq,
        M::Movq2dq,
        M::Movdq2q,
    ]
};

/// The SSE2 integer instructions the lifter supports (for tests).
pub fn mnemonics() -> Vec<Mnemonic> {
    OPS.iter().chain(OTHERS).copied().collect()
}

fn halves_of(v: u128) -> H {
    [v as u64, (v >> 64) as u64]
}

fn join(h: H) -> u128 {
    u128::from(h[0]) | (u128::from(h[1]) << 64)
}

fn d_sign(q: u64) -> u64 {
    q >> 63
}

fn word(h: H, k: u32) -> u64 {
    (h[(k / 4) as usize] >> (16 * (k % 4))) & 0xFFFF
}

fn dword(h: H, k: u32) -> u64 {
    (h[(k / 2) as usize] >> (32 * (k % 2))) & 0xFFFF_FFFF
}

/// One SSE2 integer instruction `m` (one of [`mnemonics`] with an op, i.e. not a move) on
/// the destination `d` and source `s` (a shift count: `s[0]`), with the immediate byte `imm`.
/// `pextrw`, `pmovmskb` give their scalar in `[0]`.
pub fn reference(m: Mnemonic, d: H, s: H, imm: u8) -> H {
    use Mnemonic as M;
    let per = |mm: Mnemonic| [mmx::reference(mm, d[0], s[0], 0), mmx::reference(mm, d[1], s[1], 0)];
    match m {
        M::Paddb | M::Paddw | M::Paddd | M::Paddq | M::Paddsb | M::Paddsw | M::Paddusb
        | M::Paddusw | M::Psubb | M::Psubw | M::Psubd | M::Psubq | M::Psubsb | M::Psubsw
        | M::Psubusb | M::Psubusw | M::Pmullw | M::Pmulhw | M::Pmulhuw | M::Pmaddwd
        | M::Pmuludq | M::Pcmpeqb | M::Pcmpeqw | M::Pcmpeqd | M::Pcmpgtb | M::Pcmpgtw
        | M::Pcmpgtd | M::Pand | M::Pandn | M::Por | M::Pxor | M::Pavgb | M::Pavgw
        | M::Pminsw | M::Pmaxsw | M::Pminub | M::Pmaxub | M::Psadbw => per(m),
        // The count is the low 64 bits of the source for every half.
        M::Psllw | M::Pslld | M::Psllq | M::Psrlw | M::Psrld | M::Psrlq | M::Psraw | M::Psrad => [
            mmx::reference(m, d[0], s[0], 0),
            mmx::reference(m, d[1], s[0], 0),
        ],
        M::Packsswb | M::Packssdw | M::Packuswb => [
            mmx::reference(m, d[0], d[1], 0),
            mmx::reference(m, s[0], s[1], 0),
        ],
        M::Punpcklbw | M::Punpcklwd | M::Punpckldq => {
            let hi = match m {
                M::Punpcklbw => M::Punpckhbw,
                M::Punpcklwd => M::Punpckhwd,
                _ => M::Punpckhdq,
            };
            [mmx::reference(m, d[0], s[0], 0), mmx::reference(hi, d[0], s[0], 0)]
        }
        M::Punpckhbw | M::Punpckhwd | M::Punpckhdq => {
            let lo = match m {
                M::Punpckhbw => M::Punpcklbw,
                M::Punpckhwd => M::Punpcklwd,
                _ => M::Punpckldq,
            };
            [mmx::reference(lo, d[1], s[1], 0), mmx::reference(m, d[1], s[1], 0)]
        }
        M::Punpcklqdq => [d[0], s[0]],
        M::Punpckhqdq => [d[1], s[1]],
        M::Pslldq | M::Psrldq => {
            let n = u32::from(imm);
            let v = join(d);
            halves_of(if n > 15 {
                0
            } else if m == M::Pslldq {
                v << (8 * n)
            } else {
                v >> (8 * n)
            })
        }
        M::Pshufd => {
            let pick = |k: u32| dword(s, u32::from(imm >> (2 * k)) & 3);
            [pick(0) | (pick(1) << 32), pick(2) | (pick(3) << 32)]
        }
        M::Pshuflw => {
            let w = (0..4).fold(0u64, |r, k| r | (word(s, u32::from(imm >> (2 * k)) & 3) << (16 * k)));
            [w, s[1]]
        }
        M::Pshufhw => {
            let w = (0..4)
                .fold(0u64, |r, k| r | (word(s, 4 + (u32::from(imm >> (2 * k)) & 3)) << (16 * k)));
            [s[0], w]
        }
        M::Pinsrw => {
            let k = u32::from(imm & 7);
            let mut r = d;
            let sh = 16 * (k % 4);
            let q = (k / 4) as usize;
            r[q] = (r[q] & !(0xFFFF << sh)) | ((s[0] & 0xFFFF) << sh);
            r
        }
        M::Unpcklpd => [d[0], s[0]],
        M::Unpckhpd => [d[1], s[1]],
        M::Shufpd => [d[usize::from(imm & 1)], s[usize::from((imm >> 1) & 1)]],
        M::Movmskpd => [(d_sign(s[0]) | (d_sign(s[1]) << 1)), 0],
        M::Pextrw => [word(s, u32::from(imm & 7)), 0],
        M::Pmovmskb => {
            let mask = |q: u64| (0..8).fold(0u64, |r, k| r | (((q >> (8 * k + 7)) & 1) << k));
            [mask(s[0]) | (mask(s[1]) << 8), 0]
        }
        _ => unreachable!("not an SSE2 integer op: {m:?}"),
    }
}

/// `OPS[op]` on its operands, result at `out` (two u64).
///
/// # Safety
/// `out` must be writable for 16 bytes.
unsafe extern "C" fn helper(d0: u64, d1: u64, s0: u64, s1: u64, op: u32, imm: u32, out: *mut u64) {
    let r = reference(OPS[op as usize], [d0, d1], [s0, s1], imm as u8);
    // SAFETY: caller contract.
    unsafe {
        out.write_unaligned(r[0]);
        out.add(1).write_unaligned(r[1]);
    }
}

/// Lifts `i` if it is an SSE2 integer instruction on XMM operands; `Ok(false)` otherwise.
pub(crate) fn lift(l: &mut Lifter, i: &Instruction) -> Result<bool, ExecError> {
    use Mnemonic as M;
    let m = i.mnemonic();
    let eip = i.ip32();
    // Not XMM instructions, but part of SSE2: `pause` and `clflush` do nothing here (one
    // thread's memory is coherent with itself), `movnti` is a plain 32-bit store.
    match m {
        M::Pause => return Ok(true),
        M::Clflush => return Ok(true),
        M::Movnti if i.op0_kind() == OpKind::Memory && is_gpr32(i.op1_register()) => {
            let v = l.read_reg(i.op1_register(), i)?;
            let a = l.ea(i, true)?;
            l.store_mem(a, v, 32, eip);
            return Ok(true);
        }
        _ => {}
    }
    if i.op_count() == 0 {
        return Ok(false);
    }
    let has_xmm = (0..i.op_count()).any(|n| {
        i.op_kind(n) == OpKind::Register && xmm_index(i.op_register(n)).is_some()
    });
    if !has_xmm {
        return Ok(false);
    }
    match m {
        M::Movdqa | M::Movdqu | M::Movntdq | M::Movapd | M::Movupd | M::Movntpd => {
            let aligned = !matches!(m, M::Movdqu | M::Movupd);
            match (i.op0_kind(), i.op1_kind()) {
                (OpKind::Register, OpKind::Register) => {
                    let (Some(d), Some(s)) =
                        (xmm_index(i.op0_register()), xmm_index(i.op1_register()))
                    else {
                        return Ok(false);
                    };
                    let (lo, hi) = (ld(l, I64, xo(s)), ld(l, I64, xo(s) + 8));
                    st(l, lo, xo(d));
                    st(l, hi, xo(d) + 8);
                }
                (OpKind::Register, OpKind::Memory) => {
                    let Some(d) = xmm_index(i.op0_register()) else {
                        return Ok(false);
                    };
                    let a = l.ea(i, true)?;
                    if aligned {
                        check_aligned(l, a, eip);
                    }
                    let p = l.host_addr(a, 16, eip, false);
                    let (lo, hi) = (gld(l, I64, p, 0), gld(l, I64, p, 8));
                    st(l, lo, xo(d));
                    st(l, hi, xo(d) + 8);
                }
                (OpKind::Memory, OpKind::Register) => {
                    let Some(s) = xmm_index(i.op1_register()) else {
                        return Ok(false);
                    };
                    let a = l.ea(i, true)?;
                    if aligned {
                        check_aligned(l, a, eip);
                    }
                    let p = l.host_addr(a, 16, eip, true);
                    let (lo, hi) = (ld(l, I64, xo(s)), ld(l, I64, xo(s) + 8));
                    gst(l, lo, p, 0);
                    gst(l, hi, p, 8);
                }
                _ => return Ok(false),
            }
        }
        M::Movd => match (i.op0_kind(), i.op1_kind()) {
            (OpKind::Register, _) if xmm_index(i.op0_register()).is_some() => {
                let d = xmm_index(i.op0_register()).expect("checked");
                let v = if i.op1_kind() == OpKind::Memory {
                    let a = l.ea(i, true)?;
                    l.load_mem(a, 32, eip)
                } else if is_gpr32(i.op1_register()) {
                    l.read_reg(i.op1_register(), i)?
                } else {
                    return Ok(false);
                };
                let v = l.b.ins().uextend(I64, v);
                let z = l.b.ins().iconst(I64, 0);
                st(l, v, xo(d));
                st(l, z, xo(d) + 8);
            }
            (_, OpKind::Register) if xmm_index(i.op1_register()).is_some() => {
                let s = xmm_index(i.op1_register()).expect("checked");
                let v = ld(l, I32, xo(s));
                if i.op0_kind() == OpKind::Memory {
                    let a = l.ea(i, true)?;
                    l.store_mem(a, v, 32, eip);
                } else if is_gpr32(i.op0_register()) {
                    l.write_reg(i.op0_register(), v, i)?;
                } else {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        },
        M::Movq => match (i.op0_kind(), i.op1_kind()) {
            // movq xmm, xmm/m64: the upper half is zeroed.
            (OpKind::Register, k) if xmm_index(i.op0_register()).is_some() => {
                let d = xmm_index(i.op0_register()).expect("checked");
                let v = if k == OpKind::Memory {
                    let a = l.ea(i, true)?;
                    l.load_mem64(a, eip)
                } else if let Some(s) = xmm_index(i.op1_register()) {
                    ld(l, I64, xo(s))
                } else {
                    return Ok(false);
                };
                let z = l.b.ins().iconst(I64, 0);
                st(l, v, xo(d));
                st(l, z, xo(d) + 8);
            }
            // movq m64, xmm
            (OpKind::Memory, OpKind::Register) if xmm_index(i.op1_register()).is_some() => {
                let s = xmm_index(i.op1_register()).expect("checked");
                let v = ld(l, I64, xo(s));
                let a = l.ea(i, true)?;
                l.store_mem64(a, v, eip);
            }
            _ => return Ok(false),
        },
        M::Movq2dq => {
            let (Some(d), Some(s)) = (
                xmm_index(i.op0_register()),
                (i.op1_register() as u32)
                    .checked_sub(Register::MM0 as u32)
                    .filter(|&n| n < 8),
            ) else {
                return Ok(false);
            };
            let v = l.load_cpu(I64, off::MM + 8 * s as i32);
            let z = l.b.ins().iconst(I64, 0);
            st(l, v, xo(d));
            st(l, z, xo(d) + 8);
            mmx::touch(l);
        }
        M::Movdq2q => {
            let (Some(d), Some(s)) = (
                (i.op0_register() as u32)
                    .checked_sub(Register::MM0 as u32)
                    .filter(|&n| n < 8),
                xmm_index(i.op1_register()),
            ) else {
                return Ok(false);
            };
            let v = ld(l, I64, xo(s));
            l.store_cpu(v, off::MM + 8 * d as i32);
            mmx::touch(l);
        }
        M::Pand | M::Pandn | M::Por | M::Pxor | M::Andpd | M::Andnpd | M::Orpd | M::Xorpd => {
            let (Some(d), true) = (xmm_index(i.op0_register()), i.op_count() == 2) else {
                return Ok(false);
            };
            let sp = match i.op1_kind() {
                OpKind::Register => None,
                OpKind::Memory => {
                    let a = l.ea(i, true)?;
                    check_aligned(l, a, eip);
                    Some(l.host_addr(a, 16, eip, false))
                }
                _ => return Ok(false),
            };
            for k in [0, 8] {
                let x = ld(l, I64, xo(d) + k);
                let y = match sp {
                    Some(p) => gld(l, I64, p, k),
                    None => {
                        let Some(s) = xmm_index(i.op1_register()) else {
                            return Ok(false);
                        };
                        ld(l, I64, xo(s) + k)
                    }
                };
                let r = match m {
                    M::Pand | M::Andpd => l.b.ins().band(x, y),
                    M::Pandn | M::Andnpd => l.b.ins().band_not(y, x),
                    M::Por | M::Orpd => l.b.ins().bor(x, y),
                    _ => l.b.ins().bxor(x, y),
                };
                st(l, r, xo(d) + k);
            }
        }
        _ => {
            let Some(op) = OPS.iter().position(|&o| o == m) else {
                return Ok(false);
            };
            return lift_op(l, i, op as u32);
        }
    }
    Ok(true)
}

/// The lane-wise, shuffle and scalar-result ops, by [`helper`].
fn lift_op(l: &mut Lifter, i: &Instruction, op: u32) -> Result<bool, ExecError> {
    use Mnemonic as M;
    let m = i.mnemonic();
    let eip = i.ip32();
    // The destination: an XMM register, or a GPR for pextrw and pmovmskb.
    let to_gpr = matches!(m, M::Pextrw | M::Pmovmskb | M::Movmskpd);
    let d = if to_gpr {
        if !is_gpr32(i.op0_register()) {
            return Ok(false);
        }
        None
    } else {
        match xmm_index(i.op0_register()) {
            Some(d) => Some(d),
            None => return Ok(false),
        }
    };
    // The source: an XMM register, a memory operand, a GPR (pinsrw) or an immediate (the
    // shifts by an immediate count and the byte shifts).
    let zero = |l: &mut Lifter| l.b.ins().iconst(I64, 0);
    let (s0, s1) = match i.op1_kind() {
        OpKind::Register if xmm_index(i.op1_register()).is_some() => {
            let s = xmm_index(i.op1_register()).expect("checked");
            (ld(l, I64, xo(s)), ld(l, I64, xo(s) + 8))
        }
        OpKind::Register if m == M::Pinsrw && is_gpr32(i.op1_register()) => {
            let v = l.read_reg(i.op1_register(), i)?;
            let v = l.b.ins().uextend(I64, v);
            (v, zero(l))
        }
        OpKind::Memory if m == M::Pinsrw => {
            let a = l.ea(i, true)?;
            let v = l.load_mem(a, 16, eip);
            let v = l.b.ins().uextend(I64, v);
            (v, zero(l))
        }
        OpKind::Memory => {
            let a = l.ea(i, true)?;
            check_aligned(l, a, eip);
            let p = l.host_addr(a, 16, eip, false);
            (gld(l, I64, p, 0), gld(l, I64, p, 8))
        }
        OpKind::Immediate8 => (l.b.ins().iconst(I64, i64::from(i.immediate8())), zero(l)),
        _ => return Ok(false),
    };
    let (d0, d1) = match d {
        Some(d) => (ld(l, I64, xo(d)), ld(l, I64, xo(d) + 8)),
        None => (zero(l), zero(l)),
    };
    // The immediate: an operand of its own (pshufd, pextrw, pinsrw), or the shift's count.
    let imm = if i.op_count() > 2 || matches!(m, M::Pslldq | M::Psrldq) {
        u32::from(i.immediate8())
    } else {
        0
    };
    let (ov, iv) = (l.iconst(op), l.iconst(imm));
    let cpu = l.cpu;
    let out = l.b.ins().iadd_imm_s(cpu, i64::from(off::SSE_TMP));
    let ptr = l.ptr;
    l.call_helper(
        helper as *const () as usize,
        &[I64, I64, I64, I64, I32, I32, ptr],
        &[],
        &[d0, d1, s0, s1, ov, iv, out],
    );
    match d {
        Some(d) => {
            let lo = ld(l, I64, off::SSE_TMP);
            let hi = ld(l, I64, off::SSE_TMP + 8);
            st(l, lo, xo(d));
            st(l, hi, xo(d) + 8);
        }
        None => {
            let v = ld(l, I32, off::SSE_TMP);
            l.write_reg(i.op0_register(), v, i)?;
        }
    }
    Ok(true)
}
