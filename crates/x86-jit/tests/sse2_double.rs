//! SSE2 double-precision instructions (and `movnti`/`pause`/`clflush`) against this host's
//! own hardware: every instruction runs translated and natively (inline asm) on the same inputs
//! and MXCSR, and all result bits and raised flags must agree.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;
use std::arch::x86_64::__m128;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA;
const B: u32 = DATA + 16;
const OUT: u32 = DATA + 32;
const CSR_IN: u32 = DATA + 48;
const CSR_OUT: u32 = DATA + 52;
const GPR_OUT: u32 = DATA + 56;
const FLAGS_OUT: u32 = DATA + 60;
const STORE: u32 = DATA + 80;
const FILL: u32 = 0xA5A5_A5A5;

type V = [u32; 4];

#[repr(align(16))]
#[allow(dead_code)]
struct Al(V);

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

fn write_v(m: &mut Machine, at: u32, v: V) {
    for (k, x) in v.iter().enumerate() {
        m.mem_mut().write_u32(at + 4 * k as u32, *x).unwrap();
    }
}

fn read_v(m: &Machine, at: u32) -> V {
    std::array::from_fn(|k| m.mem().read_u32(at + 4 * k as u32).unwrap())
}

struct Out {
    x0: V,
    csr: u32,
    eax: u32,
    /// ZF, PF, CF after the op, as bits 0, 1, 2.
    flags: u32,
    store: V,
}

/// Translated: xmm0 = a, xmm1 = b, eax = `e`, MXCSR = csr; runs `op`; reads everything back.
fn guest(
    a: V,
    b: V,
    csr: u32,
    e: u32,
    op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> Out {
    let mut m = machine();
    write_v(&mut m, A, a);
    write_v(&mut m, B, b);
    write_v(&mut m, STORE, [FILL; 4]);
    m.mem_mut().write_u32(CSR_IN, csr).unwrap();
    let mut c = CodeAssembler::new(32).unwrap();
    c.ldmxcsr(dword_ptr(CSR_IN)).unwrap();
    c.movups(xmm0, xmmword_ptr(A)).unwrap();
    c.movups(xmm1, xmmword_ptr(B)).unwrap();
    c.mov(eax, e).unwrap();
    c.xor(ebx, ebx).unwrap();
    op(&mut c).unwrap();
    // Flags first: nothing below changes them but `setcc`.
    c.setz(bl).unwrap();
    c.setp(cl).unwrap();
    c.setb(dl).unwrap();
    c.movzx(ecx, cl).unwrap();
    c.movzx(edx, dl).unwrap();
    c.add(ecx, ecx).unwrap();
    c.shl(edx, 2).unwrap();
    c.or(ebx, ecx).unwrap();
    c.or(ebx, edx).unwrap();
    c.mov(dword_ptr(FLAGS_OUT), ebx).unwrap();
    c.movups(xmmword_ptr(OUT), xmm0).unwrap();
    c.stmxcsr(dword_ptr(CSR_OUT)).unwrap();
    c.mov(dword_ptr(GPR_OUT), eax).unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    Out {
        x0: read_v(&m, OUT),
        csr: m.mem().read_u32(CSR_OUT).unwrap(),
        eax: m.mem().read_u32(GPR_OUT).unwrap(),
        flags: m.mem().read_u32(FLAGS_OUT).unwrap(),
        store: read_v(&m, STORE),
    }
}

fn to_x(v: V) -> __m128 {
    // SAFETY: both are 16 plain bytes.
    unsafe { std::mem::transmute::<V, __m128>(v) }
}

fn from_x(x: __m128) -> V {
    // SAFETY: both are 16 plain bytes.
    unsafe { std::mem::transmute::<__m128, V>(x) }
}

/// Runs `$body` (an asm block over `x`, `y`, `m`) under MXCSR `$csr`, with the host's MXCSR
/// restored afterwards; returns the MXCSR the instruction left.
macro_rules! under_csr {
    ($csr:expr, $body:block) => {{
        let (mut saved, mut after) = (0u32, 0u32);
        let csr: u32 = $csr;
        // SAFETY: MXCSR is saved, set and restored around the instruction.
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut saved);
            asm!("ldmxcsr [{0}]", in(reg) &csr);
            $body
            asm!("stmxcsr [{0}]", in(reg) &mut after);
            asm!("ldmxcsr [{0}]", in(reg) &saved);
        }
        after
    }};
}

const DBL: [u64; 16] = [
    0x0000_0000_0000_0000, // +0
    0x8000_0000_0000_0000, // -0
    0x3FF8_0000_0000_0000, // 1.5
    0xC002_0000_0000_0000, // -2.25
    0x0008_0000_0000_0000, // denormal
    0x7FF0_0000_0000_0000, // +inf
    0xFFF0_0000_0000_0000, // -inf
    0x7FF8_0000_1234_5678, // QNaN with payload
    0x7FF0_0000_0000_0001, // SNaN
    0x7FEF_FFFF_FFFF_FFFF, // f64::MAX
    0x0010_0000_0000_0000, // smallest normal
    0x401C_0000_0000_0000, // 7.0
    0x41E0_0000_0000_0000, // 2^31
    0xC1E0_0000_0020_0000, // -(2^31) - 1
    0x4202_A05F_2000_0000, // 1e10
    0x3FB9_9999_9999_999A, // 0.1
];

fn dbl(lo: u64, hi: u64) -> V {
    [lo as u32, (lo >> 32) as u32, hi as u32, (hi >> 32) as u32]
}

/// Pairs of (a, b) that combine every value with every other (low lane), with varied high lanes.
fn pairs() -> Vec<(V, V)> {
    let mut out = Vec::new();
    for (i, &x) in DBL.iter().enumerate() {
        for (j, &y) in DBL.iter().enumerate() {
            out.push((dbl(x, DBL[(i + j + 3) % 16]), dbl(y, DBL[(i * 3 + j) % 16])));
        }
    }
    out
}

/// Pairs of single-precision quads, for the conversions from `ps` and `dq`.
fn quads() -> Vec<(V, V)> {
    const S: [u32; 12] = [
        0, 0x8000_0000, 0x3FC0_0000, 0xC010_0000, 0x0040_0000, 0x7F80_0000, 0xFF80_0000,
        0x7FC0_1234, 0x7F80_0001, 0x7F7F_FFFF, 0x4F00_0000, 0xCF00_0001,
    ];
    let mut out = Vec::new();
    for i in 0..12 {
        for k in 0..4 {
            out.push((
                [S[i], S[(i + 1) % 12], S[(i + 5) % 12], S[i]],
                std::array::from_fn(|l| S[(i + 3 * k + l) % 12]),
            ));
        }
    }
    out
}

// RN, RD, RU, RZ, FTZ+DAZ; RN with the inexact flag set and with every flag set.
const CSRS: [u32; 7] = [0x1F80, 0x3F80, 0x5F80, 0x7F80, 0x9FC0, 0x1FA0, 0x1FBF];

macro_rules! binop_tests {
    ($($name:ident: $ins:literal, $m:ident, $mem:ident, $memtxt:literal, $set:ident;)*) => {$(
        #[test]
        fn $name() {
            for csr in CSRS {
                for (a, b) in $set() {
                    let (mut x, y) = (to_x(a), to_x(b));
                    let after = under_csr!(csr, {
                        asm!(concat!($ins, " xmm0, xmm1"), inout("xmm0") x, in("xmm1") y, options(nostack, nomem));
                    });
                    let g = guest(a, b, csr, 0, |c| c.$m(xmm0, xmm1));
                    assert_eq!(g.x0, from_x(x), "{} r {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(g.csr, after, "{} flags {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    let (mut x, m) = (to_x(a), Al(b));
                    let after = under_csr!(csr, {
                        asm!(concat!($ins, " xmm0, ", $memtxt, " [{p}]"), inout("xmm0") x, p = in(reg) &m, options(nostack, readonly));
                    });
                    let g = guest(a, b, csr, 0, |c| c.$m(xmm0, $mem(B)));
                    assert_eq!(g.x0, from_x(x), "{} m {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(g.csr, after, "{} m flags {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                }
            }
        }
    )*};
}

binop_tests! {
    addpd_matches_hardware: "addpd", addpd, xmmword_ptr, "xmmword ptr", pairs;
    addsd_matches_hardware: "addsd", addsd, qword_ptr, "qword ptr", pairs;
    subpd_matches_hardware: "subpd", subpd, xmmword_ptr, "xmmword ptr", pairs;
    subsd_matches_hardware: "subsd", subsd, qword_ptr, "qword ptr", pairs;
    mulpd_matches_hardware: "mulpd", mulpd, xmmword_ptr, "xmmword ptr", pairs;
    mulsd_matches_hardware: "mulsd", mulsd, qword_ptr, "qword ptr", pairs;
    divpd_matches_hardware: "divpd", divpd, xmmword_ptr, "xmmword ptr", pairs;
    divsd_matches_hardware: "divsd", divsd, qword_ptr, "qword ptr", pairs;
    minpd_matches_hardware: "minpd", minpd, xmmword_ptr, "xmmword ptr", pairs;
    minsd_matches_hardware: "minsd", minsd, qword_ptr, "qword ptr", pairs;
    maxpd_matches_hardware: "maxpd", maxpd, xmmword_ptr, "xmmword ptr", pairs;
    maxsd_matches_hardware: "maxsd", maxsd, qword_ptr, "qword ptr", pairs;
    sqrtpd_matches_hardware: "sqrtpd", sqrtpd, xmmword_ptr, "xmmword ptr", pairs;
    sqrtsd_matches_hardware: "sqrtsd", sqrtsd, qword_ptr, "qword ptr", pairs;
    cvtdq2pd_matches_hardware: "cvtdq2pd", cvtdq2pd, qword_ptr, "qword ptr", quads;
    cvtpd2dq_matches_hardware: "cvtpd2dq", cvtpd2dq, xmmword_ptr, "xmmword ptr", pairs;
    cvttpd2dq_matches_hardware: "cvttpd2dq", cvttpd2dq, xmmword_ptr, "xmmword ptr", pairs;
    cvtdq2ps_matches_hardware: "cvtdq2ps", cvtdq2ps, xmmword_ptr, "xmmword ptr", quads;
    cvtps2dq_matches_hardware: "cvtps2dq", cvtps2dq, xmmword_ptr, "xmmword ptr", quads;
    cvttps2dq_matches_hardware: "cvttps2dq", cvttps2dq, xmmword_ptr, "xmmword ptr", quads;
    cvtps2pd_matches_hardware: "cvtps2pd", cvtps2pd, qword_ptr, "qword ptr", quads;
    cvtpd2ps_matches_hardware: "cvtpd2ps", cvtpd2ps, xmmword_ptr, "xmmword ptr", pairs;
    cvtss2sd_matches_hardware: "cvtss2sd", cvtss2sd, dword_ptr, "dword ptr", quads;
    cvtsd2ss_matches_hardware: "cvtsd2ss", cvtsd2ss, qword_ptr, "qword ptr", pairs;
    // The ones that are bit operations, for the same inputs (MXCSR must not change).
    andpd_matches_hardware: "andpd", andpd, xmmword_ptr, "xmmword ptr", pairs;
    andnpd_matches_hardware: "andnpd", andnpd, xmmword_ptr, "xmmword ptr", pairs;
    orpd_matches_hardware: "orpd", orpd, xmmword_ptr, "xmmword ptr", pairs;
    xorpd_matches_hardware: "xorpd", xorpd, xmmword_ptr, "xmmword ptr", pairs;
    unpcklpd_matches_hardware: "unpcklpd", unpcklpd, xmmword_ptr, "xmmword ptr", pairs;
    unpckhpd_matches_hardware: "unpckhpd", unpckhpd, xmmword_ptr, "xmmword ptr", pairs;
}

macro_rules! imm_tests {
    ($($name:ident: $ins:literal, $m:ident, $mem:ident, $memtxt:literal, [$($imm:literal),*];)*) => {$(
        #[test]
        fn $name() {
            $(
                for csr in [0x1F80u32, 0x1FA0, 0x1FBF] {
                    for (a, b) in pairs() {
                        let (mut x, y) = (to_x(a), to_x(b));
                        let after = under_csr!(csr, {
                            asm!(concat!($ins, " xmm0, xmm1, ", $imm), inout("xmm0") x, in("xmm1") y, options(nostack, nomem));
                        });
                        let g = guest(a, b, csr, 0, |c| c.$m(xmm0, xmm1, $imm));
                        assert_eq!(g.x0, from_x(x), "{} {} r {a:08x?} {b:08x?}", $ins, $imm);
                        assert_eq!(g.csr, after, "{} {} flags {a:08x?} {b:08x?}", $ins, $imm);
                        let (mut x, m) = (to_x(a), Al(b));
                        let after = under_csr!(csr, {
                            asm!(concat!($ins, " xmm0, ", $memtxt, " [{p}], ", $imm), inout("xmm0") x, p = in(reg) &m, options(nostack, readonly));
                        });
                        let g = guest(a, b, csr, 0, |c| c.$m(xmm0, $mem(B), $imm));
                        assert_eq!(g.x0, from_x(x), "{} {} m {a:08x?} {b:08x?}", $ins, $imm);
                        assert_eq!(g.csr, after, "{} {} m flags {a:08x?} {b:08x?}", $ins, $imm);
                    }
                }
            )*
        }
    )*};
}

imm_tests! {
    cmppd_matches_hardware: "cmppd", cmppd, xmmword_ptr, "xmmword ptr", [0, 1, 2, 3, 4, 5, 6, 7];
    cmpsd_matches_hardware: "cmpsd", cmpsd_3, qword_ptr, "qword ptr", [0, 1, 2, 3, 4, 5, 6, 7];
    shufpd_matches_hardware: "shufpd", shufpd, xmmword_ptr, "xmmword ptr", [0, 1, 2, 3];
}

macro_rules! comi_tests {
    ($($name:ident: $ins:literal, $m:ident;)*) => {$(
        #[test]
        fn $name() {
            for csr in CSRS {
                for (a, b) in pairs() {
                    let (x, y) = (to_x(a), to_x(b));
                    let (z, p, cf): (u8, u8, u8);
                    let after = under_csr!(csr, {
                        asm!(concat!($ins, " {x}, {y}"), "setz {z}", "setp {p}", "setb {c}",
                            x = in(xmm_reg) x, y = in(xmm_reg) y,
                            z = out(reg_byte) z, p = out(reg_byte) p, c = out(reg_byte) cf,
                            options(nostack, nomem));
                    });
                    let want = u32::from(z) | (u32::from(p) << 1) | (u32::from(cf) << 2);
                    let g = guest(a, b, csr, 0, |c| c.$m(xmm0, xmm1));
                    assert_eq!(g.flags, want, "{} flags {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(g.csr, after, "{} mxcsr {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(g.x0, a, "{} left xmm0 alone", $ins);
                    let g = guest(a, b, csr, 0, |c| c.$m(xmm0, qword_ptr(B)));
                    assert_eq!(g.flags, want, "{} m flags {a:08x?} {b:08x?}", $ins);
                }
            }
        }
    )*};
}

comi_tests! {
    comisd_matches_hardware: "comisd", comisd;
    ucomisd_matches_hardware: "ucomisd", ucomisd;
}

const INTS: [u32; 9] = [0, 1, 0xFFFF_FFFF, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, 123_456_789, 0xFFFF_FF00, 5];

#[test]
fn cvtsi2sd_matches_hardware() {
    for csr in CSRS {
        for (a, _) in pairs().into_iter().take(40) {
            for e in INTS {
                let mut x = to_x(a);
                let after = under_csr!(csr, {
                    asm!("cvtsi2sd xmm0, {e:e}", e = in(reg) e, inout("xmm0") x, options(nostack, nomem));
                });
                let g = guest(a, a, csr, e, |c| c.cvtsi2sd(xmm0, eax));
                assert_eq!(g.x0, from_x(x), "cvtsi2sd r {a:08x?} {e:#x}");
                assert_eq!(g.csr, after, "cvtsi2sd flags");
                let mut m = machine();
                let _ = &mut m;
                let g = guest(a, [e, 0, 0, 0], csr, 0, |c| c.cvtsi2sd(xmm0, dword_ptr(B)));
                assert_eq!(g.x0, from_x(x), "cvtsi2sd m {a:08x?} {e:#x}");
            }
        }
    }
}

macro_rules! to_int_tests {
    ($($name:ident: $ins:literal, $m:ident;)*) => {$(
        #[test]
        fn $name() {
            for csr in CSRS {
                for (a, b) in pairs() {
                    let y = to_x(b);
                    let mut e: u32 = 0xDEAD_BEEF;
                    let after = under_csr!(csr, {
                        asm!(concat!($ins, " {e:e}, {y}"), e = inout(reg) e, y = in(xmm_reg) y, options(nostack, nomem));
                    });
                    let g = guest(a, b, csr, 0xDEAD_BEEF, |c| c.$m(eax, xmm1));
                    assert_eq!(g.eax, e, "{} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(g.csr, after, "{} flags {b:08x?} csr {csr:#x}", $ins);
                    let g = guest(a, b, csr, 0xDEAD_BEEF, |c| c.$m(eax, qword_ptr(B)));
                    assert_eq!(g.eax, e, "{} m {b:08x?}", $ins);
                }
            }
        }
    )*};
}

to_int_tests! {
    cvtsd2si_matches_hardware: "cvtsd2si", cvtsd2si;
    cvttsd2si_matches_hardware: "cvttsd2si", cvttsd2si;
}

#[test]
fn movmskpd_matches_hardware() {
    for (a, _) in pairs() {
        let mut e: u32 = 0xDEAD_BEEF;
        let x = to_x(a);
        // SAFETY: register-only.
        unsafe { asm!("movmskpd {e:e}, xmm0", e = inout(reg) e, in("xmm0") x, options(nostack, nomem)) };
        let g = guest(a, a, 0x1F80, 0, |c| c.movmskpd(eax, xmm0));
        assert_eq!(g.eax, e, "movmskpd {a:08x?}");
    }
}

#[test]
fn movapd_movupd_movntpd_movlpd_movhpd_move_what_they_say() {
    for (a, b) in pairs().into_iter().take(60) {
        let g = guest(a, b, 0x1F80, 0, |c| c.movapd(xmm0, xmm1));
        assert_eq!(g.x0, b);
        let g = guest(a, b, 0x1F80, 0, |c| c.movapd(xmm0, xmmword_ptr(B)));
        assert_eq!(g.x0, b);
        let g = guest(a, b, 0x1F80, 0, |c| c.movupd(xmm0, xmmword_ptr(B + 4)));
        assert_eq!(g.x0, [b[1], b[2], b[3], 0]);
        let g = guest(a, b, 0x1F80, 0, |c| c.movapd(xmmword_ptr(STORE), xmm0));
        assert_eq!(g.store, a);
        let g = guest(a, b, 0x1F80, 0, |c| c.movupd(xmmword_ptr(STORE + 4), xmm0));
        assert_eq!(g.store, [FILL, a[0], a[1], a[2]]);
        let g = guest(a, b, 0x1F80, 0, |c| c.movntpd(xmmword_ptr(STORE), xmm0));
        assert_eq!(g.store, a);
        let g = guest(a, b, 0x1F80, 0, |c| c.movlpd(xmm0, qword_ptr(B + 8)));
        assert_eq!(g.x0, [b[2], b[3], a[2], a[3]]);
        let g = guest(a, b, 0x1F80, 0, |c| c.movhpd(xmm0, qword_ptr(B)));
        assert_eq!(g.x0, [a[0], a[1], b[0], b[1]]);
        let g = guest(a, b, 0x1F80, 0, |c| c.movlpd(qword_ptr(STORE + 8), xmm0));
        assert_eq!(g.store, [FILL, FILL, a[0], a[1]]);
        let g = guest(a, b, 0x1F80, 0, |c| c.movhpd(qword_ptr(STORE), xmm0));
        assert_eq!(g.store, [a[2], a[3], FILL, FILL]);
    }
}

#[test]
fn movnti_pause_and_clflush_run() {
    let z = [0; 4];
    let g = guest(z, z, 0x1F80, 0xCAFE_F00D, |c| c.movnti(dword_ptr(STORE + 4), eax));
    assert_eq!(g.store, [FILL, 0xCAFE_F00D, FILL, FILL]);
    let g = guest(z, z, 0x1F80, 7, |c| {
        c.pause()?;
        c.clflush(byte_ptr(STORE))?;
        c.pause()
    });
    assert_eq!(g.eax, 7);
    assert_eq!(g.store, [FILL; 4]);
}

#[test]
fn every_supported_double_mnemonic_is_mentioned_in_this_file() {
    let src = include_str!("sse2_double.rs");
    let all = x86_jit::sse2d_mnemonics().into_iter().chain(x86_jit::sse2_mnemonics());
    for m in all {
        let name = format!("{m:?}").to_lowercase();
        if matches!(name.as_str(), "movdqa" | "movdqu" | "movntdq" | "movd" | "movq" | "movq2dq"
            | "movdq2q") || name.starts_with('p') && name != "pause" {
            continue; // integer ones: tests/sse2_int.rs
        }
        assert!(src.contains(&format!("\"{name}\"")) || src.contains(&format!(".{name}(")),
            "no test mentions {name}");
    }
}
