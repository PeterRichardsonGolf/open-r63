//! SSE2 double-precision arithmetic, compares and conversions (and `movlpd`/`movhpd`).
//!
//! Like the single-precision ops in [`crate::sse`], each runs as the same instruction on the
//! host (x86-64) under the guest's MXCSR with every exception masked, so result bits (NaN
//! propagation, denormals, rounding, integer-indefinite results) match hardware exactly; the
//! sticky flags it raises are merged into the guest MXCSR, and an exception the guest left
//! unmasked stops the run as in the single-precision helpers. There is no inline form: every
//! op is a call to [`helper`], which gets values, not `Cpu`.
//!
//! On a host that is not x86-64 these instructions are left unsupported (`lift` returns
//! `Ok(false)`).

use cranelift_codegen::ir::InstBuilder;
use cranelift_codegen::ir::types::{I32, I64};
use iced_x86::{Instruction, Mnemonic, OpKind};

use crate::ExecError;
use crate::cpu::off;
use crate::lift::{EXIT_HELPER, Lifter};
use crate::sse::{check_aligned, gld, ld, set_compare_flags, st, xo};
use crate::sse2::xmm_index;

/// Ops run by [`helper`]; the op is the index in this list.
const OPS: &[Mnemonic] = {
    use Mnemonic as M;
    &[
        M::Addpd,
        M::Addsd,
        M::Subpd,
        M::Subsd,
        M::Mulpd,
        M::Mulsd,
        M::Divpd,
        M::Divsd,
        M::Minpd,
        M::Minsd,
        M::Maxpd,
        M::Maxsd,
        M::Sqrtpd,
        M::Sqrtsd,
        M::Cmppd,
        M::Cmpsd,
        M::Comisd,
        M::Ucomisd,
        M::Cvtdq2pd,
        M::Cvtpd2dq,
        M::Cvttpd2dq,
        M::Cvtdq2ps,
        M::Cvtps2dq,
        M::Cvttps2dq,
        M::Cvtps2pd,
        M::Cvtpd2ps,
        M::Cvtss2sd,
        M::Cvtsd2ss,
        M::Cvtsi2sd,
        M::Cvtsd2si,
        M::Cvttsd2si,
    ]
};

/// The SSE2 double-precision instructions this module lifts (for tests).
pub fn mnemonics() -> Vec<Mnemonic> {
    let mut v = OPS.to_vec();
    v.extend([Mnemonic::Movlpd, Mnemonic::Movhpd]);
    v
}

type V = [u32; 4];

#[cfg(target_arch = "x86_64")]
mod host {
    use super::V;
    use iced_x86::Mnemonic as M;
    use std::arch::asm;
    use std::arch::x86_64::__m128;

    fn m(v: V) -> __m128 {
        // SAFETY: both are 16 plain bytes.
        unsafe { std::mem::transmute(v) }
    }

    fn v(x: __m128) -> V {
        // SAFETY: both are 16 plain bytes.
        unsafe { std::mem::transmute(x) }
    }

    macro_rules! two {
        ($ins:literal, $d:expr, $s:expr) => {{
            let mut x = m($d);
            let y = m($s);
            // SAFETY: a register-only SSE2 instruction.
            unsafe { asm!(concat!($ins, " {0}, {1}"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)) };
            v(x)
        }};
    }

    macro_rules! cmp {
        ($ins:literal, $d:expr, $s:expr, $p:expr) => {{
            let mut x = m($d);
            let y = m($s);
            // SAFETY: a register-only SSE2 instruction.
            unsafe {
                match $p & 7 {
                    0 => asm!(concat!($ins, " {0}, {1}, 0"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    1 => asm!(concat!($ins, " {0}, {1}, 1"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    2 => asm!(concat!($ins, " {0}, {1}, 2"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    3 => asm!(concat!($ins, " {0}, {1}, 3"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    4 => asm!(concat!($ins, " {0}, {1}, 4"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    5 => asm!(concat!($ins, " {0}, {1}, 5"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    6 => asm!(concat!($ins, " {0}, {1}, 6"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                    _ => asm!(concat!($ins, " {0}, {1}, 7"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)),
                }
            }
            v(x)
        }};
    }

    /// EFLAGS after `comisd`/`ucomisd` (ZF, PF, CF), in lane 0.
    fn compare_flags(d: V, s: V, ordered: bool) -> V {
        let (x, y) = (m(d), m(s));
        let f: u64;
        // SAFETY: register-only compare, then pushf/pop to read EFLAGS.
        unsafe {
            if ordered {
                asm!("comisd {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
            } else {
                asm!("ucomisd {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
            }
        }
        [f as u32, 0, 0, 0]
    }

    fn to_int(s: V, truncate: bool) -> u32 {
        let x = m(s);
        let r: u32;
        // SAFETY: register-only conversion.
        unsafe {
            if truncate {
                asm!("cvttsd2si {0:e}, {1}", out(reg) r, in(xmm_reg) x, options(nomem, nostack));
            } else {
                asm!("cvtsd2si {0:e}, {1}", out(reg) r, in(xmm_reg) x, options(nomem, nostack));
            }
        }
        r
    }

    fn from_int(d: V, i: u32) -> V {
        let mut x = m(d);
        // SAFETY: register-only conversion.
        unsafe { asm!("cvtsi2sd {0}, {1:e}", inout(xmm_reg) x, in(reg) i, options(nomem, nostack)) };
        v(x)
    }

    /// Runs `op` with MXCSR = `csr` (all exceptions masked); returns the result and the MXCSR
    /// after it.
    pub(super) fn run(op: M, d: V, s: V, imm: u32, csr: u32) -> (V, u32) {
        let (mut saved, mut after) = (0u32, 0u32);
        let cleared = csr & !0x3F;
        // SAFETY: saving and setting the host MXCSR around the operation; restored below.
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut saved, options(nostack));
            asm!("ldmxcsr [{0}]", in(reg) &cleared, options(nostack, readonly));
        }
        let r = match op {
            M::Addpd => two!("addpd", d, s),
            M::Addsd => two!("addsd", d, s),
            M::Subpd => two!("subpd", d, s),
            M::Subsd => two!("subsd", d, s),
            M::Mulpd => two!("mulpd", d, s),
            M::Mulsd => two!("mulsd", d, s),
            M::Divpd => two!("divpd", d, s),
            M::Divsd => two!("divsd", d, s),
            M::Minpd => two!("minpd", d, s),
            M::Minsd => two!("minsd", d, s),
            M::Maxpd => two!("maxpd", d, s),
            M::Maxsd => two!("maxsd", d, s),
            M::Sqrtpd => two!("sqrtpd", d, s),
            M::Sqrtsd => two!("sqrtsd", d, s),
            M::Cmppd => cmp!("cmppd", d, s, imm),
            M::Cmpsd => cmp!("cmpsd", d, s, imm),
            M::Comisd => compare_flags(d, s, true),
            M::Ucomisd => compare_flags(d, s, false),
            M::Cvtdq2pd => two!("cvtdq2pd", d, s),
            M::Cvtpd2dq => two!("cvtpd2dq", d, s),
            M::Cvttpd2dq => two!("cvttpd2dq", d, s),
            M::Cvtdq2ps => two!("cvtdq2ps", d, s),
            M::Cvtps2dq => two!("cvtps2dq", d, s),
            M::Cvttps2dq => two!("cvttps2dq", d, s),
            M::Cvtps2pd => two!("cvtps2pd", d, s),
            M::Cvtpd2ps => two!("cvtpd2ps", d, s),
            M::Cvtss2sd => two!("cvtss2sd", d, s),
            M::Cvtsd2ss => two!("cvtsd2ss", d, s),
            M::Cvtsi2sd => from_int(d, s[0]),
            M::Cvtsd2si => [to_int(s, false), 0, 0, 0],
            M::Cvttsd2si => [to_int(s, true), 0, 0, 0],
            _ => d,
        };
        // SAFETY: as above.
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut after, options(nostack));
            asm!("ldmxcsr [{0}]", in(reg) &saved, options(nostack, readonly));
        }
        (r, after)
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod host {
    use super::V;
    use iced_x86::Mnemonic as M;

    pub(super) fn run(_op: M, d: V, _s: V, _imm: u32, csr: u32) -> (V, u32) {
        (d, csr)
    }
}

/// `OPS[op]` on values under MXCSR `csr`: writes the result to `out` and returns the MXCSR
/// after, the EFLAGS bits (compares) at bit 16, and bit 31 set when an unmasked exception was
/// raised (nothing is written then).
///
/// # Safety
/// `out` must be valid for a 16-byte write.
unsafe extern "C" fn helper(
    d0: u64,
    d1: u64,
    s0: u64,
    s1: u64,
    op: u32,
    csr: u32,
    imm: u32,
    out: *mut V,
) -> u32 {
    use crate::cpu::flag;
    let v = |lo: u64, hi: u64| [lo as u32, (lo >> 32) as u32, hi as u32, (hi >> 32) as u32];
    let m = OPS[op as usize];
    let (r, flags) = host::run(m, v(d0, d1), v(s0, s1), imm, csr | 0x1F80);
    let comi = matches!(m, Mnemonic::Comisd | Mnemonic::Ucomisd);
    let eflags = if comi { r[0] & (flag::ZF | flag::PF | flag::CF) } else { 0 };
    let raised = flags & 0x3F;
    let after = csr | raised;
    if raised & !(csr >> 7) & 0x3F != 0 {
        return after | (eflags << 16) | (1 << 31);
    }
    if !comi {
        // SAFETY: caller contract.
        unsafe { out.write_unaligned(r) };
    }
    after | (eflags << 16)
}

/// Lifts `i` if it is an SSE2 double-precision instruction handled here; `Ok(false)`
/// otherwise.
pub(crate) fn lift(l: &mut Lifter, i: &Instruction) -> Result<bool, ExecError> {
    use Mnemonic as M;
    let m = i.mnemonic();
    let eip = i.ip32();
    let has_xmm = (0..i.op_count())
        .any(|n| i.op_kind(n) == OpKind::Register && xmm_index(i.op_register(n)).is_some());
    // `cvtsd2si r32, m64` has no XMM register operand.
    if !has_xmm && !matches!(m, M::Cvtsd2si | M::Cvttsd2si) {
        return Ok(false);
    }
    // movlpd/movhpd: one 64-bit half moves between an XMM register and memory.
    if matches!(m, M::Movlpd | M::Movhpd) {
        let k = if m == M::Movlpd { 0 } else { 8 };
        match (i.op0_kind(), i.op1_kind()) {
            (OpKind::Register, OpKind::Memory) => {
                let Some(d) = xmm_index(i.op0_register()) else {
                    return Ok(false);
                };
                let a = l.ea(i, true)?;
                let v = l.load_mem64(a, eip);
                st(l, v, xo(d) + k);
            }
            (OpKind::Memory, OpKind::Register) => {
                let Some(s) = xmm_index(i.op1_register()) else {
                    return Ok(false);
                };
                let v = ld(l, I64, xo(s) + k);
                let a = l.ea(i, true)?;
                l.store_mem64(a, v, eip);
            }
            _ => return Ok(false),
        }
        return Ok(true);
    }
    if cfg!(not(target_arch = "x86_64")) {
        return Ok(false);
    }
    let Some(op) = OPS.iter().position(|&o| o == m) else {
        return Ok(false);
    };
    let to_gpr = matches!(m, M::Cvtsd2si | M::Cvttsd2si);
    let comi = matches!(m, M::Comisd | M::Ucomisd);
    let d = if to_gpr {
        None
    } else {
        match xmm_index(i.op0_register()) {
            Some(d) => Some(d),
            None => return Ok(false),
        }
    };
    let zero = |l: &mut Lifter| l.b.ins().iconst(I64, 0);
    let (s0, s1) = match i.op1_kind() {
        OpKind::Register if xmm_index(i.op1_register()).is_some() => {
            let s = xmm_index(i.op1_register()).expect("checked");
            (ld(l, I64, xo(s)), ld(l, I64, xo(s) + 8))
        }
        OpKind::Register if m == M::Cvtsi2sd => {
            let v = l.read_reg(i.op1_register(), i)?;
            let v = l.b.ins().uextend(I64, v);
            (v, zero(l))
        }
        OpKind::Memory => {
            let size = i.memory_size().size() as u32;
            let a = l.ea(i, true)?;
            match size {
                4 => {
                    let v = l.load_mem(a, 32, eip);
                    let v = l.b.ins().uextend(I64, v);
                    (v, zero(l))
                }
                8 => (l.load_mem64(a, eip), zero(l)),
                _ => {
                    check_aligned(l, a, eip);
                    let p = l.host_addr(a, 16, eip, false);
                    (gld(l, I64, p, 0), gld(l, I64, p, 8))
                }
            }
        }
        _ => return Ok(false),
    };
    let (d0, d1) = match d {
        Some(d) => (ld(l, I64, xo(d)), ld(l, I64, xo(d) + 8)),
        None => (zero(l), zero(l)),
    };
    let imm = if i.op_count() > 2 { u32::from(i.immediate8()) } else { 0 };
    let (ov, iv) = (l.iconst(op as u32), l.iconst(imm));
    let csr = ld(l, I32, off::MXCSR);
    let cpu = l.cpu;
    let out = l.b.ins().iadd_imm_s(cpu, i64::from(off::SSE_TMP));
    let ptr = l.ptr;
    let ret = l
        .call_helper(
            helper as *const () as usize,
            &[I64, I64, I64, I64, I32, I32, I32, ptr],
            &[I32],
            &[d0, d1, s0, s1, ov, csr, iv, out],
        )
        .expect("helper returns");
    let after = l.b.ins().band_imm_s(ret, 0xFFFF);
    st(l, after, off::MXCSR);
    if comi {
        let bits = l.b.ins().ushr_imm_u(ret, 16);
        set_compare_flags(l, bits);
    }
    let bad = l.b.ins().ushr_imm_u(ret, 31);
    l.exit_if(bad, eip, EXIT_HELPER);
    match d {
        Some(d) if !comi => {
            let lo = ld(l, I64, off::SSE_TMP);
            let hi = ld(l, I64, off::SSE_TMP + 8);
            st(l, lo, xo(d));
            st(l, hi, xo(d) + 8);
        }
        None => {
            // `cvtsd2si` writes through the helper's result lane: it is in `out` only for
            // non-compares, which this is.
            let v = ld(l, I32, off::SSE_TMP);
            l.write_reg(i.op0_register(), v, i)?;
        }
        _ => {}
    }
    Ok(true)
}
