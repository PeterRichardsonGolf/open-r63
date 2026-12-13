//! SSE (Pentium III): XMM registers, MXCSR, and the instructions the game DLLs use.
//!
//! The reference semantics are [`sse`] (the legacy lowering, `RS3_SSE_LEGACY=1`, calls it for
//! every instruction, staging memory operands through `Cpu::sse_tmp`):
//! - Moves, logic, shuffles and unpacks are bit operations in Rust.
//! - Floating-point operations run as the same instruction on the host (x86-64), under the
//!   guest's MXCSR with every exception masked, so results (NaN propagation, denormals, rounding,
//!   the hardware-specific `rcp`/`rsqrt` approximations) match hardware exactly. The sticky
//!   exception flags they raise are merged into the guest MXCSR.
//!
//! The default lowering ([`lift_values`]) gives the same results without passing `Cpu`, so the
//! block's guest registers stay in host registers: moves, logic and shuffles are inline IR;
//! the arithmetic, min/max, compares and some conversions are inline when MXCSR and the
//! operands rule out every flag but an already-set inexact (see [`lift_fp`]), and otherwise,
//! like the approximations and the other conversions, a call to a pure-value helper
//! ([`pure`]) that runs the reference on values.
//!
//! Operand encoding for [`sse`]: 0..=7 an XMM register, [`TMP`] the staged memory operand,
//! [`GPR`]+n a general register, [`MM`]+n an MMX register.

use crate::cpu::Cpu;

pub(crate) const TMP: u32 = 8;
pub(crate) const GPR: u32 = 16;
pub(crate) const MM: u32 = 24;

/// Operations (`op` argument of [`sse`]).
pub(crate) mod op {
    // Moves.
    pub const MOV128: u32 = 1; // dst = src (all 128 bits)
    pub const MOVSS_LOAD: u32 = 2; // xmm = [m32], upper lanes zero
    pub const MOVSS_REG: u32 = 3; // low lane only
    pub const MOVSS_STORE: u32 = 4; // tmp[0] = xmm low lane
    pub const MOVLPS: u32 = 5; // xmm[0..2] = tmp
    pub const MOVHPS: u32 = 6; // xmm[2..4] = tmp
    pub const MOVLPS_STORE: u32 = 7; // tmp = xmm[0..2]
    pub const MOVHPS_STORE: u32 = 8; // tmp = xmm[2..4]
    pub const MOVHLPS: u32 = 9;
    pub const MOVLHPS: u32 = 10;
    pub const MOVMSKPS: u32 = 11; // gpr = sign bits
    pub const LDMXCSR: u32 = 12;
    pub const STMXCSR: u32 = 13;
    pub const MOVSD_LOAD: u32 = 14; // SSE2 movsd xmm, m64: xmm[0..2] = [m64], upper half zero
    // Logic and shuffles.
    pub const ANDPS: u32 = 20;
    pub const ANDNPS: u32 = 21;
    pub const ORPS: u32 = 22;
    pub const XORPS: u32 = 23;
    pub const SHUFPS: u32 = 24;
    pub const UNPCKLPS: u32 = 25;
    pub const UNPCKHPS: u32 = 26;
    // Arithmetic (packed, then scalar = packed + 1).
    pub const ADDPS: u32 = 40;
    pub const SUBPS: u32 = 42;
    pub const MULPS: u32 = 44;
    pub const DIVPS: u32 = 46;
    pub const MINPS: u32 = 48;
    pub const MAXPS: u32 = 50;
    pub const SQRTPS: u32 = 52;
    pub const RCPPS: u32 = 54;
    pub const RSQRTPS: u32 = 56;
    pub const CMPPS: u32 = 58; // imm = predicate
    pub const COMISS: u32 = 60;
    pub const UCOMISS: u32 = 61;
    // Conversions.
    pub const CVTSI2SS: u32 = 70; // xmm low = (f32) int src
    pub const CVTSS2SI: u32 = 71; // gpr = int(xmm/m32 low), MXCSR rounding
    pub const CVTTSS2SI: u32 = 72; // truncating
    pub const CVTPI2PS: u32 = 73; // xmm[0..2] = (f32) two ints (mm or m64)
    pub const CVTPS2PI: u32 = 74; // mm = two ints
    pub const CVTTPS2PI: u32 = 75;
}

/// How the arithmetic lowering guards its inline forms (`RS3_SSE_FAST`).
///
/// - `Off` (`RS3_SSE_FAST=0`, the opt-out): an inline form runs only when its flags are provably those of the
///   helper too (see [`lift_fp`]): no denormal, infinity or NaN operand, no overflowing or tiny
///   result, MXCSR at the running state with the inexact flag already set.
/// - `On` (the default of [`Fast::from_env`]): the guards are the control bits of MXCSR (round to nearest, no FTZ/DAZ, every
///   exception masked) and, for the ops whose NaN rules depend on operand order, a NaN
///   operand. The result bits are the hardware's in every other case; what differs is the
///   sticky exception flags (MXCSR bits 0 to 5) of the inline forms, which are not kept. No
///   code of the 1.60 build's game DLLs reads them (`stmxcsr` appears in the CRT and in two audio/video DLLs that do not use the value for game logic; see `docs/re/sse-fast-mxcsr-users.md`). The host thread's MXCSR must be at [`HOST_MXCSR_CONTROL`]: [`pin_host_mxcsr`] makes it so on every guest entry.
/// - `Check`: as `On`, and every inline form's result is compared with the helper's (which
///   also keeps the flags); a difference is counted ([`fast_mismatches`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fast {
    #[default]
    Off,
    On,
    Check,
}

impl Fast {
    /// `RS3_SSE_FAST`: unset or `1` is `On`, `check` is `Check`, `0` (or anything else) `Off`.
    pub fn from_env() -> Fast {
        match std::env::var("RS3_SSE_FAST").as_deref() {
            Err(_) | Ok("1") => Fast::On,
            Ok("check") => Fast::Check,
            _ => Fast::Off,
        }
    }
}

/// The host MXCSR bits the inline SSE forms rely on: round to nearest (13-14), no flush to zero
/// (15), no denormals-are-zero (6) and every exception masked (7-12). The sticky flags (0-5) are
/// free. This is what a fresh Linux thread has (0x1F80).
pub const HOST_MXCSR_CONTROL: u32 = 0x1F80;
const HOST_MXCSR_CONTROL_MASK: u32 = 0xFFC0;

/// The calling thread's MXCSR.
#[cfg(target_arch = "x86_64")]
pub fn host_mxcsr() -> u32 {
    let mut c = 0u32;
    // SAFETY: stores the 32-bit control register to a local.
    unsafe { std::arch::asm!("stmxcsr [{0}]", in(reg) &mut c, options(nostack)) };
    c
}

/// Puts the calling thread's MXCSR control bits at [`HOST_MXCSR_CONTROL`] (the sticky flags stay)
/// and says whether it had to. The inline arithmetic forms run on the host's MXCSR, so their
/// result bits are the guest's only at this state; a driver or library that leaves a thread in
/// round-toward-zero, FTZ or DAZ would otherwise change the guest's floating-point results.
#[cfg(target_arch = "x86_64")]
pub fn pin_host_mxcsr() -> bool {
    let c = host_mxcsr();
    if c & HOST_MXCSR_CONTROL_MASK == HOST_MXCSR_CONTROL {
        return false;
    }
    let fixed = (c & !HOST_MXCSR_CONTROL_MASK) | HOST_MXCSR_CONTROL;
    // SAFETY: loads a valid MXCSR value (reserved bits are clear in `HOST_MXCSR_CONTROL`).
    unsafe { std::arch::asm!("ldmxcsr [{0}]", in(reg) &fixed, options(nostack, readonly)) };
    MXCSR_REPAIRS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    true
}

/// Times [`pin_host_mxcsr`] found the host MXCSR in another mode and put it back.
static MXCSR_REPAIRS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Times the host MXCSR had to be put back so far (0 is the expected value).
pub fn mxcsr_repairs() -> u64 {
    MXCSR_REPAIRS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Inline results that differed from the helper's in [`Fast::Check`] mode.
static FAST_MISMATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Inline results that differed from the helper's in [`Fast::Check`] mode, so far.
pub fn fast_mismatches() -> u64 {
    FAST_MISMATCHES.load(std::sync::atomic::Ordering::Relaxed)
}

type V = [u32; 4];

/// The highest `op` value plus one.
const OPS: usize = 76;

/// With `RS3_EXIT_STATS=1`: how many times each op ran, at `3 * op + form` (form 1: an operand
/// in memory; form 2: an inline form's guard sent it to the pure-value helper). Translated code
/// bumps these directly (not atomically: a diagnosis count).
static COUNTS: [std::sync::atomic::AtomicU64; 3 * OPS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3 * OPS];

/// The ops' names, for [`counts`].
const NAMES: &[(u32, &str)] = {
    use op::*;
    &[
        (MOV128, "movaps"), (MOVSS_LOAD, "movss_load"), (MOVSS_REG, "movss"),
        (MOVSS_STORE, "movss_store"), (MOVLPS, "movlps"), (MOVHPS, "movhps"),
        (MOVLPS_STORE, "movlps_store"), (MOVHPS_STORE, "movhps_store"), (MOVHLPS, "movhlps"),
        (MOVLHPS, "movlhps"), (MOVSD_LOAD, "movsd_load"), (MOVMSKPS, "movmskps"), (LDMXCSR, "ldmxcsr"), (STMXCSR, "stmxcsr"),
        (ANDPS, "andps"), (ANDNPS, "andnps"), (ORPS, "orps"), (XORPS, "xorps"),
        (SHUFPS, "shufps"), (UNPCKLPS, "unpcklps"), (UNPCKHPS, "unpckhps"),
        (ADDPS, "addps"), (ADDPS + 1, "addss"), (SUBPS, "subps"), (SUBPS + 1, "subss"),
        (MULPS, "mulps"), (MULPS + 1, "mulss"), (DIVPS, "divps"), (DIVPS + 1, "divss"),
        (MINPS, "minps"), (MINPS + 1, "minss"), (MAXPS, "maxps"), (MAXPS + 1, "maxss"),
        (SQRTPS, "sqrtps"), (SQRTPS + 1, "sqrtss"), (RCPPS, "rcpps"), (RCPPS + 1, "rcpss"),
        (RSQRTPS, "rsqrtps"), (RSQRTPS + 1, "rsqrtss"), (CMPPS, "cmpps"), (CMPPS + 1, "cmpss"),
        (COMISS, "comiss"), (UCOMISS, "ucomiss"), (CVTSI2SS, "cvtsi2ss"),
        (CVTSS2SI, "cvtss2si"), (CVTTSS2SI, "cvttss2si"), (CVTPI2PS, "cvtpi2ps"),
        (CVTPS2PI, "cvtps2pi"), (CVTTPS2PI, "cvttps2pi"),
    ]
};

/// With `RS3_EXIT_STATS=1`: how many SSE instructions ran, by op (`movaps` stands for every
/// full 128-bit move) and form (`_m`: an operand in memory), and how many of them an inline
/// form's guard sent to the pure-value helper (`_slow`), largest first; zeros left out.
pub fn counts() -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = NAMES
        .iter()
        .flat_map(|&(o, name)| {
            (0..3).map(move |form| {
                let n = COUNTS[3 * o as usize + form].load(std::sync::atomic::Ordering::Relaxed);
                (format!("{name}{}", ["", "_m", "_slow"][form]), n)
            })
        })
        .filter(|e| e.1 != 0)
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    v
}

/// Counts one run of op `o` in `form` (with exit stats on).
fn count(l: &mut Lifter, o: u32, form: usize) {
    if l.exit_stats {
        let at = COUNTS[3 * o as usize + form].as_ptr();
        let p = l.b.ins().iconst(l.ptr, at as i64);
        let n = l.b.ins().load(I64, MemFlagsData::trusted(), p, 0);
        let n = l.b.ins().iadd_imm_s(n, 1);
        l.b.ins().store(MemFlagsData::trusted(), n, p, 0);
    }
}

fn get(c: &Cpu, n: u32) -> V {
    match n {
        0..=7 => c.xmm[n as usize],
        TMP => c.sse_tmp,
        GPR..=31 if n < MM => [c.gpr[(n - GPR) as usize], 0, 0, 0],
        _ => {
            let v = c.fpu.mm[(n - MM) as usize & 7];
            [v as u32, (v >> 32) as u32, 0, 0]
        }
    }
}

fn set(c: &mut Cpu, n: u32, v: V) {
    match n {
        0..=7 => c.xmm[n as usize] = v,
        TMP => c.sse_tmp = v,
        GPR..=31 if n < MM => c.gpr[(n - GPR) as usize] = v[0],
        _ => {
            c.fpu.mm[(n - MM) as usize & 7] = u64::from(v[0]) | (u64::from(v[1]) << 32);
            // As any MMX instruction: TOP = 0, every register valid.
            c.fpu.top = 0;
            c.fpu.tag = 0;
        }
    }
}

/// Runs one SSE operation. Returns 0, or 1 when the guest unmasked an exception that
/// occurred (not supported: the run stops with a named error).
///
/// # Safety
/// `cpu` must point to the running machine's `Cpu`.
pub unsafe extern "C" fn sse(cpu: *mut Cpu, op: u32, dst: u32, src: u32, imm: u32) -> u32 {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let (d, s) = (get(c, dst), get(c, src));
    use op::*;
    let r: V = match op {
        MOV128 => s,
        MOVSS_LOAD => [s[0], 0, 0, 0],
        MOVSD_LOAD => [s[0], s[1], 0, 0],
        MOVSS_REG => [s[0], d[1], d[2], d[3]],
        MOVSS_STORE => [s[0], d[1], d[2], d[3]],
        MOVLPS => [s[0], s[1], d[2], d[3]],
        MOVHPS => [d[0], d[1], s[0], s[1]],
        MOVLPS_STORE => [s[0], s[1], d[2], d[3]],
        MOVHPS_STORE => [s[2], s[3], d[2], d[3]],
        MOVHLPS => [s[2], s[3], d[2], d[3]],
        MOVLHPS => [d[0], d[1], s[0], s[1]],
        MOVMSKPS => [
            s.iter()
                .enumerate()
                .fold(0, |m, (i, x)| m | ((x >> 31) << i)),
            0,
            0,
            0,
        ],
        LDMXCSR => {
            c.mxcsr = s[0] & 0xFFFF;
            return 0;
        }
        STMXCSR => [c.mxcsr, 0, 0, 0],
        ANDPS => std::array::from_fn(|i| d[i] & s[i]),
        ANDNPS => std::array::from_fn(|i| !d[i] & s[i]),
        ORPS => std::array::from_fn(|i| d[i] | s[i]),
        XORPS => std::array::from_fn(|i| d[i] ^ s[i]),
        SHUFPS => {
            let k = |sh: u32| (imm >> sh) as usize & 3;
            [d[k(0)], d[k(2)], s[k(4)], s[k(6)]]
        }
        UNPCKLPS => [d[0], s[0], d[1], s[1]],
        UNPCKHPS => [d[2], s[2], d[3], s[3]],
        _ => match fp(c, op, d, s, imm) {
            Some(r) => r,
            None => return 1,
        },
    };
    set(c, dst, r);
    0
}

/// The floating-point operations, run under the guest's MXCSR. `None`: an unmasked exception
/// was raised.
fn fp(c: &mut Cpu, op: u32, d: V, s: V, imm: u32) -> Option<V> {
    let (r, after, eflags) = fp_values(op, d, s, imm, c.mxcsr);
    // COMISS/UCOMISS also produce EFLAGS (ZF, PF, CF; OF, SF, AF cleared).
    if op == op::COMISS || op == op::UCOMISS {
        use crate::cpu::flag;
        c.flags &= !(flag::ZF | flag::PF | flag::CF | flag::OF | flag::SF | flag::AF);
        c.flags |= eflags;
    }
    c.mxcsr = after;
    r
}

/// The floating-point operation `op` on values, under MXCSR `csr`: the result (`None`: an
/// unmasked exception was raised, and the destination is left alone), the MXCSR after (the
/// raised flags merged in), and for COMISS/UCOMISS the EFLAGS bits they set (ZF, PF, CF).
#[inline(always)]
fn fp_values(op: u32, d: V, s: V, imm: u32, csr: u32) -> (Option<V>, u32, u32) {
    use crate::cpu::flag;
    let (r, flags) = host::run(op, d, s, imm, csr | 0x1F80);
    let comi = op == op::COMISS || op == op::UCOMISS;
    let eflags = if comi {
        r[0] & (flag::ZF | flag::PF | flag::CF)
    } else {
        0
    };
    let raised = flags & 0x3F;
    let after = csr | raised;
    if raised & !(csr >> 7) & 0x3F != 0 {
        return (None, after, eflags);
    }
    (Some(if comi { d } else { r }), after, eflags)
}

/// A pure-value helper ([`pure`]): destination and source as (low, high) halves, MXCSR, the
/// immediate, and where the result goes.
type PureFn = unsafe extern "C" fn(u64, u64, u64, u64, u32, u32, *mut V) -> u32;

/// Floating-point op `OP` on values, exactly as the legacy helper runs it ([`fp_values`]),
/// with no `Cpu`: so the lifter keeps the block's registers in host registers across the call.
/// Writes the result to `out` and returns the MXCSR after, the EFLAGS bits (COMISS/UCOMISS) at
/// bit 16, and bit 31 set when an unmasked exception was raised (nothing is written then).
///
/// # Safety
/// `out` must be valid for a 16-byte write.
unsafe extern "C" fn pure<const OP: u32>(
    d0: u64,
    d1: u64,
    s0: u64,
    s1: u64,
    csr: u32,
    imm: u32,
    out: *mut V,
) -> u32 {
    let v = |lo: u64, hi: u64| [lo as u32, (lo >> 32) as u32, hi as u32, (hi >> 32) as u32];
    let (r, after, eflags) = fp_values(OP, v(d0, d1), v(s0, s1), imm, csr);
    match r {
        Some(r) => {
            // SAFETY: caller contract.
            unsafe { out.write_unaligned(r) };
            after | (eflags << 16)
        }
        None => after | (eflags << 16) | (1 << 31),
    }
}

/// [`pure`] for floating-point op `op`.
fn pure_fn(op: u32) -> PureFn {
    macro_rules! table {
        ($($n:literal)*) => {
            match op {
                $($n => pure::<$n> as PureFn,)*
                _ => unreachable!("op {op} has no pure helper"),
            }
        };
    }
    table!(40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 70 71 72 73 74 75)
}

#[cfg(target_arch = "x86_64")]
mod host {
    use super::{V, op};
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
            // SAFETY: a register-only SSE instruction.
            unsafe { asm!(concat!($ins, " {0}, {1}"), inout(xmm_reg) x, in(xmm_reg) y, options(nomem, nostack)) };
            v(x)
        }};
    }

    macro_rules! cmp {
        ($ins:literal, $d:expr, $s:expr, $p:expr) => {{
            let mut x = m($d);
            let y = m($s);
            // SAFETY: a register-only SSE instruction.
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

    /// EFLAGS after `comiss`/`ucomiss` (ZF, PF, CF), in lane 0.
    fn compare_flags(d: V, s: V, ordered: bool) -> V {
        let x = m(d);
        let y = m(s);
        let f: u64;
        // SAFETY: register-only compare, then pushf/pop to read EFLAGS.
        unsafe {
            if ordered {
                asm!("comiss {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
            } else {
                asm!("ucomiss {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
            }
        }
        [f as u32, 0, 0, 0]
    }

    fn cvt_to_int(s: V, truncate: bool) -> u32 {
        let x = m(s);
        let r: u32;
        // SAFETY: register-only conversion.
        unsafe {
            if truncate {
                asm!("cvttss2si {0:e}, {1}", out(reg) r, in(xmm_reg) x, options(nomem, nostack));
            } else {
                asm!("cvtss2si {0:e}, {1}", out(reg) r, in(xmm_reg) x, options(nomem, nostack));
            }
        }
        r
    }

    fn cvt_from_int(d: V, i: u32) -> V {
        let mut x = m(d);
        // SAFETY: register-only conversion.
        unsafe {
            asm!("cvtsi2ss {0}, {1:e}", inout(xmm_reg) x, in(reg) i, options(nomem, nostack))
        };
        v(x)
    }

    /// Runs `op` with MXCSR = `csr` (all exceptions masked); returns the result and the flags
    /// raised.
    #[inline(always)]
    pub(super) fn run(op: u32, d: V, s: V, imm: u32, csr: u32) -> (V, u32) {
        let mut saved: u32 = 0;
        let mut after: u32 = 0;
        let cleared = csr & !0x3F;
        // SAFETY: saving and setting the host MXCSR around the operation; restored below.
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut saved, options(nostack));
            asm!("ldmxcsr [{0}]", in(reg) &cleared, options(nostack, readonly));
        }
        use op::*;
        let r = match op {
            ADDPS => two!("addps", d, s),
            SUBPS => two!("subps", d, s),
            MULPS => two!("mulps", d, s),
            DIVPS => two!("divps", d, s),
            MINPS => two!("minps", d, s),
            MAXPS => two!("maxps", d, s),
            SQRTPS => two!("sqrtps", d, s),
            RCPPS => two!("rcpps", d, s),
            RSQRTPS => two!("rsqrtps", d, s),
            x if x == ADDPS + 1 => two!("addss", d, s),
            x if x == SUBPS + 1 => two!("subss", d, s),
            x if x == MULPS + 1 => two!("mulss", d, s),
            x if x == DIVPS + 1 => two!("divss", d, s),
            x if x == MINPS + 1 => two!("minss", d, s),
            x if x == MAXPS + 1 => two!("maxss", d, s),
            x if x == SQRTPS + 1 => two!("sqrtss", d, s),
            x if x == RCPPS + 1 => two!("rcpss", d, s),
            x if x == RSQRTPS + 1 => two!("rsqrtss", d, s),
            CMPPS => cmp!("cmpps", d, s, imm),
            x if x == CMPPS + 1 => cmp!("cmpss", d, s, imm),
            COMISS => compare_flags(d, s, true),
            UCOMISS => compare_flags(d, s, false),
            CVTSI2SS => cvt_from_int(d, s[0]),
            CVTSS2SI => [cvt_to_int(s, false), 0, 0, 0],
            CVTTSS2SI => [cvt_to_int(s, true), 0, 0, 0],
            CVTPI2PS => {
                let lo = cvt_from_int(d, s[0]);
                let hi = cvt_from_int(d, s[1]);
                [lo[0], hi[0], d[2], d[3]]
            }
            CVTPS2PI | CVTTPS2PI => {
                let t = op == CVTTPS2PI;
                [
                    cvt_to_int([s[0], 0, 0, 0], t),
                    cvt_to_int([s[1], 0, 0, 0], t),
                    0,
                    0,
                ]
            }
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
    //! Portable fallback (no host SSE): IEEE single precision with round-to-nearest, NaN
    //! propagation as on x86 (first operand's NaN, quieted), `rcp`/`rsqrt` exact (hardware
    //! approximations differ by up to 1.5 * 2^-12). Flags are not tracked.
    use super::{V, op};

    fn f(x: u32) -> f32 {
        f32::from_bits(x)
    }

    fn nan2(a: u32, b: u32, r: f32) -> u32 {
        if f(a).is_nan() {
            a | 0x0040_0000
        } else if f(b).is_nan() {
            b | 0x0040_0000
        } else if r.is_nan() {
            0xFFC0_0000
        } else {
            r.to_bits()
        }
    }

    fn lanes(d: V, s: V, n: usize, g: impl Fn(u32, u32) -> u32) -> V {
        std::array::from_fn(|i| if i < n { g(d[i], s[i]) } else { d[i] })
    }

    #[inline(always)]
    pub(super) fn run(op: u32, d: V, s: V, imm: u32, _csr: u32) -> (V, u32) {
        use op::*;
        let n = if op >= ADDPS && op <= CMPPS + 1 && op % 2 == 1 {
            1
        } else {
            4
        };
        let base = if n == 1 { op - 1 } else { op };
        let arith = |g: fn(f32, f32) -> f32| lanes(d, s, n, move |a, b| nan2(a, b, g(f(a), f(b))));
        let r = match base {
            ADDPS => arith(|a, b| a + b),
            SUBPS => arith(|a, b| a - b),
            MULPS => arith(|a, b| a * b),
            DIVPS => arith(|a, b| a / b),
            MINPS => lanes(d, s, n, |a, b| if f(a) < f(b) { a } else { b }),
            MAXPS => lanes(d, s, n, |a, b| if f(a) > f(b) { a } else { b }),
            SQRTPS => lanes(d, s, n, |_, b| nan2(b, b, f(b).sqrt())),
            RCPPS => lanes(d, s, n, |_, b| (1.0 / f(b)).to_bits()),
            RSQRTPS => lanes(d, s, n, |_, b| (1.0 / f(b).sqrt()).to_bits()),
            CMPPS => lanes(d, s, n, |a, b| {
                let (x, y) = (f(a), f(b));
                let t = match imm & 7 {
                    0 => x == y,
                    1 => x < y,
                    2 => x <= y,
                    3 => x.is_nan() || y.is_nan(),
                    4 => !(x == y),
                    5 => !(x < y),
                    6 => !(x <= y),
                    _ => !(x.is_nan() || y.is_nan()),
                };
                if t { u32::MAX } else { 0 }
            }),
            COMISS | UCOMISS => {
                let (x, y) = (f(d[0]), f(s[0]));
                let fl = if x.is_nan() || y.is_nan() {
                    0x45
                } else if x < y {
                    0x01
                } else if x == y {
                    0x40
                } else {
                    0
                };
                [fl, 0, 0, 0]
            }
            CVTSI2SS => [(s[0] as i32) as f32, f(d[1]), f(d[2]), f(d[3])].map(f32::to_bits),
            CVTSS2SI => [cvt(f(s[0]), false), 0, 0, 0],
            CVTTSS2SI => [cvt(f(s[0]), true), 0, 0, 0],
            CVTPI2PS => [
                ((s[0] as i32) as f32).to_bits(),
                ((s[1] as i32) as f32).to_bits(),
                d[2],
                d[3],
            ],
            CVTPS2PI => [cvt(f(s[0]), false), cvt(f(s[1]), false), 0, 0],
            CVTTPS2PI => [cvt(f(s[0]), true), cvt(f(s[1]), true), 0, 0],
            _ => d,
        };
        (r, 0)
    }

    fn cvt(x: f32, truncate: bool) -> u32 {
        let r = if truncate {
            x.trunc()
        } else {
            x.round_ties_even()
        };
        if r.is_nan() || r >= 2_147_483_648.0 || r < -2_147_483_648.0 {
            0x8000_0000
        } else {
            (r as i32) as u32
        }
    }
}

// ---------------------------------------------------------------- lifting

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::types::{F32, F32X4, I8, I32, I32X4, I64, I64X2};
use cranelift_codegen::ir::{Endianness, InstBuilder, MemFlagsData, Type, Value};
use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use crate::ExecError;
use crate::cpu::off;
use crate::lift::{EXIT_FAULT, EXIT_HELPER, Lifter};

/// The operand index of a register (XMM, 32-bit GPR or MMX).
pub(crate) fn reg_index(r: Register) -> Option<u32> {
    let x = r as u32;
    let within =
        |lo: Register, hi: Register| (lo as u32..=hi as u32).contains(&x).then(|| x - lo as u32);
    within(Register::XMM0, Register::XMM7)
        .or_else(|| within(Register::EAX, Register::EDI).map(|n| GPR + n))
        .or_else(|| within(Register::MM0, Register::MM7).map(|n| MM + n))
}

/// Branches to an access violation unless `addr` is 16-byte aligned (#GP on hardware; Windows
/// reports it as an access violation at address 0xFFFFFFFF).
pub(crate) fn check_aligned(l: &mut Lifter, addr: Value, eip: u32) {
    let low = l.b.ins().band_imm_u(addr, 15);
    let bad = l.b.create_block();
    let ok = l.b.create_block();
    l.b.ins().brif(low, bad, &[], ok, &[]);
    l.b.switch_to_block(bad);
    l.b.seal_block(bad);
    let all = l.iconst(u32::MAX);
    l.store_cpu(all, off::FAULT_ADDR);
    let zero = l.iconst(0);
    l.store_cpu(zero, off::FAULT_WRITE);
    l.exit_at(eip, EXIT_FAULT);
    l.b.switch_to_block(ok);
    l.b.seal_block(ok);
}

fn load_tmp(l: &mut Lifter, addr: Value, size: u32, eip: u32) {
    let p = l.host_addr(addr, size, eip, false);
    for k in (0..size).step_by(4) {
        let v = l.b.ins().load(I32, MemFlagsData::new(), p, k as i32);
        l.store_cpu(v, off::SSE_TMP + k as i32);
    }
}

fn store_tmp(l: &mut Lifter, addr: Value, size: u32, eip: u32) {
    let p = l.host_addr(addr, size, eip, true);
    for k in (0..size).step_by(4) {
        let v = l.load_cpu(I32, off::SSE_TMP + k as i32);
        l.b.ins().store(MemFlagsData::new(), v, p, k as i32);
    }
}

/// The SSE instructions the lifter supports.
const MNEMONICS: &[Mnemonic] = {
    use Mnemonic as M;
    &[
        M::Movaps, M::Movups, M::Movntps, M::Movss, M::Movlps, M::Movhps, M::Movhlps,
        M::Movlhps, M::Movsd, M::Movmskps, M::Ldmxcsr, M::Stmxcsr, M::Andps, M::Andnps, M::Orps,
        M::Xorps, M::Shufps, M::Unpcklps, M::Unpckhps, M::Addps, M::Addss, M::Subps, M::Subss,
        M::Mulps, M::Mulss, M::Divps, M::Divss, M::Minps, M::Minss, M::Maxps, M::Maxss,
        M::Sqrtps, M::Sqrtss, M::Rcpps, M::Rcpss, M::Rsqrtps, M::Rsqrtss, M::Cmpps, M::Cmpss,
        M::Comiss, M::Ucomiss, M::Cvtsi2ss, M::Cvtss2si, M::Cvttss2si, M::Cvtpi2ps,
        M::Cvtps2pi, M::Cvttps2pi,
    ]
};

/// The SSE instructions the lifter supports.
pub fn mnemonics() -> &'static [Mnemonic] {
    MNEMONICS
}

/// The op for `i`, if it is one of [`MNEMONICS`].
fn op_of(i: &Instruction) -> Option<u32> {
    use Mnemonic as M;
    use op::*;
    let mem0 = i.op_count() > 0 && i.op0_kind() == OpKind::Memory;
    let mem1 = i.op_count() > 1 && i.op1_kind() == OpKind::Memory;
    Some(match i.mnemonic() {
        M::Movaps | M::Movups | M::Movntps => MOV128,
        M::Movss if mem0 => MOVSS_STORE,
        M::Movss if mem1 => MOVSS_LOAD,
        M::Movss => MOVSS_REG,
        M::Movlps if mem0 => MOVLPS_STORE,
        M::Movlps => MOVLPS,
        M::Movhps if mem0 => MOVHPS_STORE,
        M::Movhps => MOVHPS,
        M::Movhlps => MOVHLPS,
        M::Movlhps => MOVLHPS,
        // SSE2 scalar double moves (the string `movsd` is lifted before this is asked). Only
        // the low 64 bits move, so a store is `movlps`'s and a register move is its register
        // form; the load also zeroes the upper half.
        M::Movsd if mem0 => MOVLPS_STORE,
        M::Movsd if mem1 => MOVSD_LOAD,
        M::Movsd => MOVLPS,
        M::Movmskps => MOVMSKPS,
        M::Ldmxcsr => LDMXCSR,
        M::Stmxcsr => STMXCSR,
        M::Andps => ANDPS,
        M::Andnps => ANDNPS,
        M::Orps => ORPS,
        M::Xorps => XORPS,
        M::Shufps => SHUFPS,
        M::Unpcklps => UNPCKLPS,
        M::Unpckhps => UNPCKHPS,
        M::Addps => ADDPS,
        M::Addss => ADDPS + 1,
        M::Subps => SUBPS,
        M::Subss => SUBPS + 1,
        M::Mulps => MULPS,
        M::Mulss => MULPS + 1,
        M::Divps => DIVPS,
        M::Divss => DIVPS + 1,
        M::Minps => MINPS,
        M::Minss => MINPS + 1,
        M::Maxps => MAXPS,
        M::Maxss => MAXPS + 1,
        M::Sqrtps => SQRTPS,
        M::Sqrtss => SQRTPS + 1,
        M::Rcpps => RCPPS,
        M::Rcpss => RCPPS + 1,
        M::Rsqrtps => RSQRTPS,
        M::Rsqrtss => RSQRTPS + 1,
        M::Cmpps => CMPPS,
        M::Cmpss => CMPPS + 1,
        M::Comiss => COMISS,
        M::Ucomiss => UCOMISS,
        M::Cvtsi2ss => CVTSI2SS,
        M::Cvtss2si => CVTSS2SI,
        M::Cvttss2si => CVTTSS2SI,
        M::Cvtpi2ps => CVTPI2PS,
        M::Cvtps2pi => CVTPS2PI,
        M::Cvttps2pi => CVTTPS2PI,
        _ => return None,
    })
}

/// Lifts `i` if it is an SSE instruction the game uses; `Ok(false)` otherwise.
pub(crate) fn lift(l: &mut Lifter, i: &Instruction) -> Result<bool, ExecError> {
    let Some(o) = op_of(i) else {
        return Ok(false);
    };
    let eip = i.ip32();
    let size = if (0..i.op_count()).any(|n| i.op_kind(n) == OpKind::Memory) {
        i.memory_size().size() as u32
    } else {
        0
    };
    count(l, o, usize::from(size > 0));
    let addr = if size > 0 {
        let a = l.ea(i, true)?;
        if size == 16 && i.mnemonic() != Mnemonic::Movups {
            check_aligned(l, a, eip);
        }
        Some(a)
    } else {
        None
    };
    if l.sse_legacy {
        lift_legacy(l, i, o, size, addr)?;
    } else {
        lift_values(l, i, o, size, addr)?;
    }
    Ok(true)
}

/// The old lowering (`RS3_SSE_LEGACY=1`): [`sse`] reads and writes the operands in `Cpu`
/// (memory operands staged through `Cpu::sse_tmp`), so the block's registers are stored before
/// the call and reloaded after.
fn lift_legacy(
    l: &mut Lifter,
    i: &Instruction,
    o: u32,
    size: u32,
    addr: Option<Value>,
) -> Result<(), ExecError> {
    use op::*;
    let eip = i.ip32();
    let operand = |n: u32| -> Result<u32, ExecError> {
        match i.op_kind(n) {
            OpKind::Memory => Ok(TMP),
            OpKind::Register => reg_index(i.op_register(n)).ok_or_else(|| Lifter::unsupported(i)),
            _ => Err(Lifter::unsupported(i)),
        }
    };
    let (dst, src) = match o {
        LDMXCSR => (TMP, TMP),
        STMXCSR => (TMP, TMP),
        _ => (operand(0)?, operand(1)?),
    };
    // A memory source (or LDMXCSR's operand) is staged before the operation.
    if let (Some(a), true) = (addr, src == TMP && o != STMXCSR) {
        load_tmp(l, a, size, eip);
    }
    let imm = if matches!(o, SHUFPS | CMPPS) || o == CMPPS + 1 {
        u32::from(i.immediate8())
    } else {
        0
    };
    let cpu = l.cpu;
    let ptr = l.ptr;
    let (ov, dv, sv, iv) = (l.iconst(o), l.iconst(dst), l.iconst(src), l.iconst(imm));
    let status = l
        .call_helper(
            sse as *const () as usize,
            &[ptr, I32, I32, I32, I32],
            &[I32],
            &[cpu, ov, dv, sv, iv],
        )
        .expect("sse returns");
    l.exit_if(status, eip, EXIT_HELPER);
    // A memory destination is written after.
    if let (Some(a), true) = (addr, dst == TMP && o != LDMXCSR) {
        store_tmp(l, a, size, eip);
    }
    Ok(())
}

/// An operand, for the default lowering.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opnd {
    Xmm(i32),
    Mem,
    /// A 32-bit general register (`i.op_register`).
    Gpr,
    Mm(i32),
}

fn opnd(i: &Instruction, n: u32) -> Result<Opnd, ExecError> {
    match i.op_kind(n) {
        OpKind::Memory => Ok(Opnd::Mem),
        OpKind::Register => match reg_index(i.op_register(n)) {
            Some(x) if x < 8 => Ok(Opnd::Xmm(x as i32)),
            Some(x) if x >= MM => Ok(Opnd::Mm((x - MM) as i32)),
            Some(_) => Ok(Opnd::Gpr),
            None => Err(Lifter::unsupported(i)),
        },
        _ => Err(Lifter::unsupported(i)),
    }
}

/// `Cpu::xmm[n]`.
pub(crate) fn xo(n: i32) -> i32 {
    off::XMM + 16 * n
}

/// Accesses to `Cpu` fields never trap; vector ones claim no alignment (the XMM array is only
/// 4-byte aligned).
fn cpu_flags(t: Type) -> MemFlagsData {
    if t.is_vector() {
        MemFlagsData::new().with_notrap()
    } else {
        MemFlagsData::trusted()
    }
}

pub(crate) fn ld(l: &mut Lifter, t: Type, offset: i32) -> Value {
    let cpu = l.cpu;
    l.b.ins().load(t, cpu_flags(t), cpu, offset)
}

pub(crate) fn st(l: &mut Lifter, v: Value, offset: i32) {
    let t = l.b.func.dfg.value_type(v);
    let cpu = l.cpu;
    l.b.ins().store(cpu_flags(t), v, cpu, offset);
}

/// A guest load at host address `p` + `k`.
pub(crate) fn gld(l: &mut Lifter, t: Type, p: Value, k: i32) -> Value {
    l.b.ins().load(t, MemFlagsData::new(), p, k)
}

/// A guest store at host address `p` + `k`.
pub(crate) fn gst(l: &mut Lifter, v: Value, p: Value, k: i32) {
    l.b.ins().store(MemFlagsData::new(), v, p, k);
}

fn little() -> MemFlagsData {
    MemFlagsData::new().with_endianness(Endianness::Little)
}

/// Lane-wise integer checks on a 32-bit value (`I32`, giving `I8` truths) or four lanes
/// (`I32X4`, giving lane masks).
#[derive(Clone, Copy)]
struct Lanes(bool);

impl Lanes {
    fn k(self, l: &mut Lifter, x: u32) -> Value {
        let c = l.iconst(x);
        if self.0 { l.b.ins().splat(I32X4, c) } else { c }
    }

    fn cmp(self, l: &mut Lifter, cc: IntCC, a: Value, x: u32) -> Value {
        if self.0 {
            let c = self.k(l, x);
            l.b.ins().icmp(cc, a, c)
        } else {
            l.b.ins().icmp_imm_s(cc, a, i64::from(x as i32))
        }
    }

    fn abs(self, l: &mut Lifter, a: Value) -> Value {
        let m = self.k(l, 0x7FFF_FFFF);
        l.b.ins().band(a, m)
    }

    /// `ax` (an absolute value's bits) is a denormal, an infinity or a NaN.
    fn bad(self, l: &mut Lifter, ax: Value) -> Value {
        let pos = self.cmp(l, IntCC::SignedGreaterThan, ax, 0);
        let small = self.cmp(l, IntCC::SignedLessThan, ax, 0x0080_0000);
        let denormal = l.b.ins().band(pos, small);
        let inf_nan = self.cmp(l, IntCC::SignedGreaterThan, ax, 0x7F7F_FFFF);
        l.b.ins().bor(denormal, inf_nan)
    }

    /// Whether any lane is set (an `I8`).
    fn any(self, l: &mut Lifter, m: Value) -> Value {
        if self.0 { l.b.ins().vany_true(m) } else { m }
    }

    fn float(self) -> Type {
        if self.0 { F32X4 } else { F32 }
    }

    fn to_float(self, l: &mut Lifter, v: Value) -> Value {
        let f = if self.0 { little() } else { MemFlagsData::new() };
        l.b.ins().bitcast(self.float(), f, v)
    }

    fn to_int(self, l: &mut Lifter, v: Value) -> Value {
        let (t, f) = if self.0 {
            (I32X4, little())
        } else {
            (I32, MemFlagsData::new())
        };
        l.b.ins().bitcast(t, f, v)
    }
}

/// The value's (low, high) 64-bit halves, for a pure helper: an `I32` or `I64` zero-extended.
fn halves(l: &mut Lifter, v: Value) -> (Value, Value) {
    let t = l.b.func.dfg.value_type(v);
    let zero = l.b.ins().iconst(I64, 0);
    if t == I32 {
        (l.b.ins().uextend(I64, v), zero)
    } else if t == I64 {
        (v, zero)
    } else {
        let w = l.b.ins().bitcast(I64X2, little(), v);
        (l.b.ins().extractlane(w, 0), l.b.ins().extractlane(w, 1))
    }
}

/// Op `o` on `d`, `s` by its pure-value helper ([`pure`]): updates MXCSR (and EFLAGS, for
/// COMISS/UCOMISS), leaves the block on an unmasked exception, and returns the result as `t`
/// (an `I32` lane 0, `I64` lanes 0-1, or `I32X4`; `None` for the compares into EFLAGS).
fn call_pure(
    l: &mut Lifter,
    o: u32,
    d: Value,
    s: Value,
    imm: u32,
    t: Option<Type>,
    eip: u32,
) -> Option<Value> {
    let (d0, d1) = halves(l, d);
    let (s0, s1) = halves(l, s);
    let csr = ld(l, I32, off::MXCSR);
    let iv = l.iconst(imm);
    let cpu = l.cpu;
    let out = l.b.ins().iadd_imm_s(cpu, i64::from(off::SSE_TMP));
    let ptr = l.ptr;
    let ret = l
        .call_helper(
            pure_fn(o) as *const () as usize,
            &[I64, I64, I64, I64, I32, I32, ptr],
            &[I32],
            &[d0, d1, s0, s1, csr, iv, out],
        )
        .expect("pure returns");
    let after = l.b.ins().band_imm_s(ret, 0xFFFF);
    st(l, after, off::MXCSR);
    if o == op::COMISS || o == op::UCOMISS {
        let bits = l.b.ins().ushr_imm_u(ret, 16);
        set_compare_flags(l, bits);
    }
    let bad = l.b.ins().ushr_imm_u(ret, 31);
    l.exit_if(bad, eip, EXIT_HELPER);
    t.map(|t| ld(l, t, off::SSE_TMP))
}

/// EFLAGS after COMISS/UCOMISS: ZF, PF, CF from `bits`, OF, SF, AF cleared.
pub(crate) fn set_compare_flags(l: &mut Lifter, bits: Value) {
    use crate::cpu::flag;
    let old = l.load_cpu(I32, off::FLAGS);
    let all = flag::ZF | flag::PF | flag::CF | flag::OF | flag::SF | flag::AF;
    let kept = l.b.ins().band_imm_s(old, i64::from(!all));
    let new = l.b.ins().band_imm_s(bits, i64::from(flag::ZF | flag::PF | flag::CF));
    let v = l.b.ins().bor(kept, new);
    l.store_cpu(v, off::FLAGS);
}

/// Runs `fast` unless `slow` (an `I8`) is set, then `slow_path` (op `o`'s pure-value helper);
/// both give a value of the same type (or none), which is returned.
fn split(
    l: &mut Lifter,
    o: u32,
    slow: Value,
    fast: impl FnOnce(&mut Lifter) -> Option<Value>,
    slow_path: impl FnOnce(&mut Lifter) -> Option<Value>,
) -> Option<Value> {
    let fb = l.b.create_block();
    let sb = l.b.create_block();
    let join = l.b.create_block();
    l.b.set_cold_block(sb);
    l.b.ins().brif(slow, sb, &[], fb, &[]);
    l.b.switch_to_block(fb);
    l.b.seal_block(fb);
    let a = fast(l);
    let r = a.map(|a| {
        let t = l.b.func.dfg.value_type(a);
        l.b.append_block_param(join, t)
    });
    match a {
        Some(a) => l.b.ins().jump(join, &[a.into()]),
        None => l.b.ins().jump(join, &[]),
    };
    l.b.switch_to_block(sb);
    l.b.seal_block(sb);
    count(l, o, 2);
    let b = slow_path(l);
    match b {
        Some(b) => l.b.ins().jump(join, &[b.into()]),
        None => l.b.ins().jump(join, &[]),
    };
    l.b.switch_to_block(join);
    l.b.seal_block(join);
    r
}

/// Whether MXCSR is not the state the inline arithmetic matches (an `I8`): round to nearest,
/// no FTZ/DAZ, every exception masked, and the inexact flag already set, so an inexact result
/// changes nothing.
fn csr_differs(l: &mut Lifter) -> Value {
    let csr = ld(l, I32, off::MXCSR);
    let ctl = l.b.ins().band_imm_s(csr, 0xFFE0);
    l.b.ins().icmp_imm_s(IntCC::NotEqual, ctl, 0x1FA0)
}

/// The default lowering. Moves, logic, shuffles and unpacks are bit operations inline. The
/// arithmetic, min/max, compares and the conversions from and to integers whose result and
/// flags the host op is certain to match run inline when their operands allow (see
/// [`lift_fp`]), else by their pure-value helper; the hardware approximations (`rcp`,
/// `rsqrt`) and the rarer conversions always do. No path passes `Cpu`, so the block's
/// registers stay in host registers.
fn lift_values(
    l: &mut Lifter,
    i: &Instruction,
    o: u32,
    size: u32,
    addr: Option<Value>,
) -> Result<(), ExecError> {
    use op::*;
    let eip = i.ip32();
    // The host address of a memory operand, checked for this access.
    let mem = |l: &mut Lifter, write: bool| {
        let a = addr.expect("memory operand");
        l.host_addr(a, size, eip, write)
    };
    match o {
        LDMXCSR => {
            let p = mem(l, false);
            let v = gld(l, I32, p, 0);
            let v = l.b.ins().band_imm_s(v, 0xFFFF);
            st(l, v, off::MXCSR);
            return Ok(());
        }
        STMXCSR => {
            let v = ld(l, I32, off::MXCSR);
            let p = mem(l, true);
            gst(l, v, p, 0);
            return Ok(());
        }
        _ => {}
    }
    let (dst, src) = (opnd(i, 0)?, opnd(i, 1)?);
    let xd = match dst {
        Opnd::Xmm(n) => xo(n),
        _ => 0,
    };
    let sp = (src == Opnd::Mem).then(|| mem(l, false));
    // The source lanes `k..k + n` (as one I32, I64 or I32X4 value).
    let lanes = |l: &mut Lifter, k: i32, t: Type| match (src, sp) {
        (Opnd::Xmm(n), _) => ld(l, t, xo(n) + 4 * k),
        (_, Some(p)) => gld(l, t, p, 4 * k),
        _ => unreachable!("source is an XMM register or memory"),
    };
    match o {
        MOV128 => {
            let lo = lanes(l, 0, I64);
            let hi = lanes(l, 2, I64);
            if dst == Opnd::Mem {
                let p = mem(l, true);
                gst(l, lo, p, 0);
                gst(l, hi, p, 8);
            } else {
                st(l, lo, xd);
                st(l, hi, xd + 8);
            }
        }
        MOVSS_LOAD => {
            let v = lanes(l, 0, I32);
            let z32 = l.iconst(0);
            let z64 = l.b.ins().iconst(I64, 0);
            st(l, v, xd);
            st(l, z32, xd + 4);
            st(l, z64, xd + 8);
        }
        MOVSD_LOAD => {
            let v = lanes(l, 0, I64);
            let z64 = l.b.ins().iconst(I64, 0);
            st(l, v, xd);
            st(l, z64, xd + 8);
        }
        MOVSS_REG | MOVLPS | MOVHLPS => {
            let (k, t) = match o {
                MOVSS_REG => (0, I32),
                MOVLPS => (0, I64),
                _ => (2, I64),
            };
            let v = lanes(l, k, t);
            st(l, v, xd);
        }
        MOVHPS | MOVLHPS => {
            let v = lanes(l, 0, I64);
            st(l, v, xd + 8);
        }
        MOVSS_STORE | MOVLPS_STORE | MOVHPS_STORE => {
            let (k, t) = match o {
                MOVSS_STORE => (0, I32),
                MOVLPS_STORE => (0, I64),
                _ => (2, I64),
            };
            let v = lanes(l, k, t);
            let p = mem(l, true);
            gst(l, v, p, 0);
        }
        MOVMSKPS => {
            let v = lanes(l, 0, I32X4);
            let m = l.b.ins().vhigh_bits(I32, v);
            l.write_reg(i.op0_register(), m, i)?;
        }
        ANDPS | ANDNPS | ORPS | XORPS => {
            for k in [0, 8] {
                let d = ld(l, I64, xd + k);
                let s = lanes(l, k / 4, I64);
                let r = match o {
                    ANDPS => l.b.ins().band(d, s),
                    ANDNPS => l.b.ins().band_not(s, d),
                    ORPS => l.b.ins().bor(d, s),
                    _ => l.b.ins().bxor(d, s),
                };
                st(l, r, xd + k);
            }
        }
        SHUFPS | UNPCKLPS | UNPCKHPS => {
            // Each result lane: (from the source?, lane).
            let imm = if o == SHUFPS {
                u32::from(i.immediate8())
            } else {
                0
            };
            let pick: [(bool, i32); 4] = match o {
                SHUFPS => std::array::from_fn(|k| (k >= 2, ((imm >> (2 * k)) & 3) as i32)),
                UNPCKLPS => [(false, 0), (true, 0), (false, 1), (true, 1)],
                _ => [(false, 2), (true, 2), (false, 3), (true, 3)],
            };
            let mut r = [None; 4];
            for (k, &(from_src, lane)) in pick.iter().enumerate() {
                r[k] = Some(if from_src {
                    lanes(l, lane, I32)
                } else {
                    ld(l, I32, xd + 4 * lane)
                });
            }
            for (k, v) in r.into_iter().enumerate() {
                st(l, v.expect("four lanes"), xd + 4 * k as i32);
            }
        }
        _ => lift_fp(l, i, o, dst, src, &lanes, xd)?,
    }
    Ok(())
}

/// The floating-point ops. The inline form runs the same IEEE operation as the host
/// instruction (Cranelift lowers `fadd` on `F32X4` to `addps`, and so on, under the host's
/// round-to-nearest MXCSR), so its result bits are the hardware's. Only its flags could
/// differ, so it is taken only where they provably can't:
/// - add, sub, mul, div, sqrt and the integer conversions need MXCSR at round to nearest, no
///   FTZ/DAZ, all exceptions masked and the inexact flag set ([`csr_differs`]), and no operand
///   that could raise anything but inexact: no denormal, infinity or NaN input, no result that
///   overflowed (an infinity) or may be tiny (at most the smallest normal, unless an input is 0
///   so the result is exact), no zero divisor, no negative square root, and conversions to
///   integer in range;
/// - min, max and the compares raise only invalid (NaN inputs) and denormal, so with neither
///   they need no MXCSR check at all. MINPS/MAXPS give the second operand unless the first is
///   strictly smaller/larger, which is a `select` on an ordered compare.
///
/// Otherwise the pure-value helper runs the host instruction under the guest's MXCSR.
fn lift_fp(
    l: &mut Lifter,
    i: &Instruction,
    o: u32,
    dst: Opnd,
    src: Opnd,
    lanes: &dyn Fn(&mut Lifter, i32, Type) -> Value,
    xd: i32,
) -> Result<(), ExecError> {
    use op::*;
    let eip = i.ip32();
    let imm = if matches!(o, CMPPS) || o == CMPPS + 1 {
        u32::from(i.immediate8())
    } else {
        0
    };
    match o {
        CVTSI2SS => {
            let s = match src {
                Opnd::Gpr => l.read_reg(i.op1_register(), i)?,
                _ => lanes(l, 0, I32),
            };
            let d = ld(l, I32, xd);
            let slow = csr_differs(l);
            let r = split(
                l,
                o,
                slow,
                |l| {
                    let f = l.b.ins().fcvt_from_sint(F32, s);
                    Some(Lanes(false).to_int(l, f))
                },
                |l| call_pure(l, o, d, s, 0, Some(I32), eip),
            );
            st(l, r.expect("a lane"), xd);
        }
        CVTSS2SI | CVTTSS2SI => {
            let s = lanes(l, 0, I32);
            let zero = l.iconst(0);
            let r = if o == CVTTSS2SI {
                // In range: |x| < 2^31, or exactly -2^31.
                let ln = Lanes(false);
                let a = ln.abs(l, s);
                let big = ln.cmp(l, IntCC::SignedGreaterThan, a, 0x4EFF_FFFF);
                let not_min = ln.cmp(l, IntCC::NotEqual, s, 0xCF00_0000);
                let out = l.b.ins().band(big, not_min);
                let c = csr_differs(l);
                let slow = l.b.ins().bor(out, c);
                split(
                    l,
                    o,
                    slow,
                    |l| {
                        let f = Lanes(false).to_float(l, s);
                        Some(l.b.ins().fcvt_to_sint(I32, f))
                    },
                    |l| call_pure(l, o, zero, s, 0, Some(I32), eip),
                )
            } else {
                call_pure(l, o, zero, s, 0, Some(I32), eip)
            };
            l.write_reg(i.op0_register(), r.expect("an integer"), i)?;
        }
        CVTPI2PS => {
            let s = match src {
                Opnd::Mm(n) => ld(l, I64, off::MM + 8 * n),
                _ => lanes(l, 0, I64),
            };
            let d = ld(l, I64, xd);
            let r = call_pure(l, o, d, s, 0, Some(I64), eip).expect("two lanes");
            st(l, r, xd);
        }
        CVTPS2PI | CVTTPS2PI => {
            let Opnd::Mm(n) = dst else {
                return Err(Lifter::unsupported(i));
            };
            let s = lanes(l, 0, I64);
            let d = ld(l, I64, off::MM + 8 * n);
            let r = call_pure(l, o, d, s, 0, Some(I64), eip).expect("two ints");
            st(l, r, off::MM + 8 * n);
            crate::mmx::touch(l);
        }
        _ => {
            let packed = o < COMISS && o.is_multiple_of(2);
            let ln = Lanes(packed);
            let t = if packed { I32X4 } else { I32 };
            let d = ld(l, t, xd);
            let s = lanes(l, 0, t);
            let base = if packed || o >= COMISS { o } else { o - 1 };
            let r = match base {
                ADDPS | SUBPS | MULPS | DIVPS | SQRTPS | MINPS | MAXPS | CMPPS => {
                    let fast = l.sse_fast;
                    let r = if fast == Fast::Off {
                        inline_fp(l, ln, base, d, s, imm)
                    } else {
                        inline_fast(l, ln, base, d, s, imm)
                    };
                    let slow = l.b.ins().bor(r.1, r.2);
                    split(
                        l,
                        o,
                        slow,
                        |l| {
                            if fast == Fast::Check {
                                // The helper's result, with its flags, against the inline one.
                                let h = call_pure(l, o, d, s, imm, Some(t), eip).expect("a result");
                                let ne = l.b.ins().icmp(IntCC::NotEqual, r.0, h);
                                let ne = ln.any(l, ne);
                                let ne = l.b.ins().uextend(I32, ne);
                                l.call_helper(
                                    count_mismatch as *const () as usize,
                                    &[I32],
                                    &[],
                                    &[ne],
                                );
                            }
                            Some(r.0)
                        },
                        |l| call_pure(l, o, d, s, imm, Some(t), eip),
                    )
                }
                COMISS | UCOMISS => {
                    let ad = ln.abs(l, d);
                    let a_s = ln.abs(l, s);
                    let bd = ln.bad(l, ad);
                    let bs = ln.bad(l, a_s);
                    let slow = l.b.ins().bor(bd, bs);
                    split(
                        l,
                        o,
                        slow,
                        |l| {
                            use crate::cpu::flag;
                            let fd = ln.to_float(l, d);
                            let fs = ln.to_float(l, s);
                            let eq = l.b.ins().fcmp(FloatCC::Equal, fd, fs);
                            let lt = l.b.ins().fcmp(FloatCC::LessThan, fd, fs);
                            let zf = l.b.ins().uextend(I32, eq);
                            let zf = l.b.ins().ishl_imm_u(zf, i64::from(flag::ZF.trailing_zeros()));
                            let cf = l.b.ins().uextend(I32, lt);
                            let cf = l.b.ins().ishl_imm_u(cf, i64::from(flag::CF.trailing_zeros()));
                            let bits = l.b.ins().bor(zf, cf);
                            set_compare_flags(l, bits);
                            None
                        },
                        |l| call_pure(l, o, d, s, 0, None, eip),
                    );
                    return Ok(());
                }
                // RCP/RSQRT: the hardware's own approximations.
                _ => call_pure(l, o, d, s, imm, Some(t), eip),
            };
            st(l, r.expect("a result"), xd);
        }
    }
    Ok(())
}

/// [`Fast::Check`]: counts an inline result that differed from the helper's.
extern "C" fn count_mismatch(differs: u32) {
    if differs != 0 {
        FAST_MISMATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether the control bits of MXCSR are not the running state's (an `I8`): round to nearest,
/// no FTZ/DAZ, every exception masked. The sticky flags are not looked at.
fn csr_ctl_differs(l: &mut Lifter) -> Value {
    let csr = ld(l, I32, off::MXCSR);
    let ctl = l.b.ins().band_imm_s(csr, 0xFFC0);
    l.b.ins().icmp_imm_s(IntCC::NotEqual, ctl, 0x1F80)
}

/// [`inline_fp`] under [`Fast::On`]: the host op gives the hardware's result bits for every
/// operand when MXCSR's control bits are the running state's, except where the NaN an op returns
/// depends on operand order (both operands NaN) or where the compare predicates assume no NaN,
/// so a NaN operand is the only operand guard. Min and max take the second operand on a NaN
/// like the host compare does.
fn inline_fast(
    l: &mut Lifter,
    ln: Lanes,
    base: u32,
    d: Value,
    s: Value,
    imm: u32,
) -> (Value, Value, Value) {
    use op::*;
    let fd = ln.to_float(l, d);
    let fs = ln.to_float(l, s);
    let csr = csr_ctl_differs(l);
    let no = l.b.ins().iconst(I8, 0);
    let (r, special) = match base {
        ADDPS | SUBPS | MULPS | DIVPS => {
            let f = match base {
                ADDPS => l.b.ins().fadd(fd, fs),
                SUBPS => l.b.ins().fsub(fd, fs),
                MULPS => l.b.ins().fmul(fd, fs),
                _ => l.b.ins().fdiv(fd, fs),
            };
            let nan = l.b.ins().fcmp(FloatCC::Unordered, fd, fs);
            (ln.to_int(l, f), ln.any(l, nan))
        }
        SQRTPS => {
            let f = l.b.ins().sqrt(fs);
            let nan = l.b.ins().fcmp(FloatCC::Unordered, fs, fs);
            (ln.to_int(l, f), ln.any(l, nan))
        }
        MINPS | MAXPS => {
            let cc = if base == MINPS { FloatCC::LessThan } else { FloatCC::GreaterThan };
            let c = l.b.ins().fcmp(cc, fd, fs);
            let r = if ln.0 { l.b.ins().bitselect(c, d, s) } else { l.b.ins().select(c, d, s) };
            (r, no)
        }
        _ => {
            // CMPPS/CMPSS: with no NaN, unordered is false and the negated predicates are
            // the opposite ordered ones.
            let cc = match imm & 7 {
                0 => Some(FloatCC::Equal),
                1 => Some(FloatCC::LessThan),
                2 => Some(FloatCC::LessThanOrEqual),
                4 => Some(FloatCC::NotEqual),
                5 => Some(FloatCC::GreaterThanOrEqual),
                6 => Some(FloatCC::GreaterThan),
                _ => None,
            };
            let r = match cc {
                Some(cc) => {
                    let c = l.b.ins().fcmp(cc, fd, fs);
                    if ln.0 {
                        c
                    } else {
                        let ones = l.iconst(u32::MAX);
                        let zero = l.iconst(0);
                        l.b.ins().select(c, ones, zero)
                    }
                }
                None => ln.k(l, if imm & 7 == 7 { u32::MAX } else { 0 }),
            };
            let nan = l.b.ins().fcmp(FloatCC::Unordered, fd, fs);
            (r, ln.any(l, nan))
        }
    };
    (r, csr, special)
}

/// Op `base` (the packed op, for the scalar form too) on `d`, `s` inline: the result, whether
/// MXCSR rules the inline form out (an `I8`, constant false where MXCSR doesn't matter), and
/// whether the operands do.
fn inline_fp(
    l: &mut Lifter,
    ln: Lanes,
    base: u32,
    d: Value,
    s: Value,
    imm: u32,
) -> (Value, Value, Value) {
    use op::*;
    let fd = ln.to_float(l, d);
    let fs = ln.to_float(l, s);
    let ad = ln.abs(l, d);
    let a_s = ln.abs(l, s);
    let bd = ln.bad(l, ad);
    let bs = ln.bad(l, a_s);
    let either = l.b.ins().bor(bd, bs);
    let no = l.b.ins().iconst(I8, 0);
    let (r, csr, special) = match base {
        ADDPS | SUBPS | MULPS | DIVPS => {
            let f = match base {
                ADDPS => l.b.ins().fadd(fd, fs),
                SUBPS => l.b.ins().fsub(fd, fs),
                MULPS => l.b.ins().fmul(fd, fs),
                _ => l.b.ins().fdiv(fd, fs),
            };
            let r = ln.to_int(l, f);
            let ar = ln.abs(l, r);
            // Overflowed: an infinity (the inputs are finite).
            let mut special = ln.cmp(l, IntCC::SignedGreaterThan, ar, 0x7F7F_FFFF);
            special = l.b.ins().bor(special, either);
            if base == MULPS || base == DIVPS {
                // Maybe tiny (underflow), unless exact because the dividend or a factor is 0.
                let tiny = ln.cmp(l, IntCC::SignedLessThan, ar, 0x0080_0001);
                let dz = ln.cmp(l, IntCC::NotEqual, ad, 0);
                let mut t = l.b.ins().band(tiny, dz);
                if base == MULPS {
                    let sz = ln.cmp(l, IntCC::NotEqual, a_s, 0);
                    t = l.b.ins().band(t, sz);
                } else {
                    // A zero divisor: divide-by-zero or invalid.
                    let z = ln.cmp(l, IntCC::Equal, a_s, 0);
                    special = l.b.ins().bor(special, z);
                }
                special = l.b.ins().bor(special, t);
            }
            let c = csr_differs(l);
            (r, c, special)
        }
        SQRTPS => {
            let f = l.b.ins().sqrt(fs);
            let r = ln.to_int(l, f);
            // Negative (not -0): invalid.
            let neg = ln.cmp(l, IntCC::SignedLessThan, s, 0);
            let nz = ln.cmp(l, IntCC::NotEqual, a_s, 0);
            let neg = l.b.ins().band(neg, nz);
            let special = l.b.ins().bor(bs, neg);
            // Scalar SQRTSS keeps the destination's other lanes; only lane 0 is stored.
            let c = csr_differs(l);
            (r, c, special)
        }
        MINPS | MAXPS => {
            let cc = if base == MINPS {
                FloatCC::LessThan
            } else {
                FloatCC::GreaterThan
            };
            let c = l.b.ins().fcmp(cc, fd, fs);
            let r = if ln.0 {
                l.b.ins().bitselect(c, d, s)
            } else {
                l.b.ins().select(c, d, s)
            };
            (r, no, either)
        }
        _ => {
            // CMPPS/CMPSS: with no NaN, unordered is false and the negated predicates are
            // the opposite ordered ones.
            let cc = match imm & 7 {
                0 => Some(FloatCC::Equal),
                1 => Some(FloatCC::LessThan),
                2 => Some(FloatCC::LessThanOrEqual),
                4 => Some(FloatCC::NotEqual),
                5 => Some(FloatCC::GreaterThanOrEqual),
                6 => Some(FloatCC::GreaterThan),
                _ => None,
            };
            let r = match cc {
                Some(cc) => {
                    let c = l.b.ins().fcmp(cc, fd, fs);
                    if ln.0 {
                        c
                    } else {
                        let ones = l.iconst(u32::MAX);
                        let zero = l.iconst(0);
                        l.b.ins().select(c, ones, zero)
                    }
                }
                None => ln.k(l, if imm & 7 == 7 { u32::MAX } else { 0 }),
            };
            (r, no, either)
        }
    };
    let special = ln.any(l, special);
    (r, csr, special)
}
