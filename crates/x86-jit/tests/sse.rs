//! SSE against this host's own SSE hardware: every instruction runs translated and natively
//! (inline asm) on the same inputs and MXCSR, and all result bits and raised flags must agree.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;
use std::arch::x86_64::__m128;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine, flag};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA; // first operand
const B: u32 = DATA + 16; // second operand
const OUT: u32 = DATA + 32; // xmm0 after
const CSR_IN: u32 = DATA + 48;
const CSR_OUT: u32 = DATA + 52;
const GPR_OUT: u32 = DATA + 56;

type V = [u32; 4];

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_sse_fast(x86_jit::SseFast::Off); // these tests check the exact flags
    m
}

fn write_v(m: &mut Machine, at: u32, v: V) {
    for (k, x) in v.iter().enumerate() {
        m.mem_mut().write_u32(at + 4 * k as u32, *x).unwrap();
    }
}

fn read_v(m: &Machine, at: u32) -> V {
    std::array::from_fn(|k| m.mem().read_u32(at + 4 * k as u32).unwrap())
}

/// Runs `op` translated: xmm0 = A, xmm1 = B, MXCSR = csr; returns xmm0, MXCSR and EAX after.
fn guest(
    a: V,
    b: V,
    csr: u32,
    op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> Result<(V, u32, u32), ExecError> {
    let mut m = machine();
    write_v(&mut m, A, a);
    write_v(&mut m, B, b);
    m.mem_mut().write_u32(CSR_IN, csr).unwrap();
    let mut asm = CodeAssembler::new(32).unwrap();
    asm.ldmxcsr(dword_ptr(CSR_IN)).unwrap();
    asm.movups(xmm0, xmmword_ptr(A)).unwrap();
    asm.movups(xmm1, xmmword_ptr(B)).unwrap();
    asm.xor(eax, eax).unwrap();
    op(&mut asm).unwrap();
    asm.movups(xmmword_ptr(OUT), xmm0).unwrap();
    asm.stmxcsr(dword_ptr(CSR_OUT)).unwrap();
    asm.mov(dword_ptr(GPR_OUT), eax).unwrap();
    asm.ret().unwrap();
    let bytes = asm.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[])?;
    Ok((
        read_v(&m, OUT),
        m.mem().read_u32(CSR_OUT).unwrap(),
        m.mem().read_u32(GPR_OUT).unwrap(),
    ))
}

/// Native: `$ins xmm(a), xmm(b)` under `csr`; returns the result and MXCSR after.
macro_rules! native {
    ($ins:literal, $a:expr, $b:expr, $csr:expr) => {{
        let mut x: __m128 = unsafe { std::mem::transmute::<V, __m128>($a) };
        let y: __m128 = unsafe { std::mem::transmute::<V, __m128>($b) };
        let (mut saved, mut after) = (0u32, 0u32);
        let csr: u32 = $csr;
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut saved);
            asm!("ldmxcsr [{0}]", in(reg) &csr);
            asm!(concat!($ins, " {0}, {1}"), inout(xmm_reg) x, in(xmm_reg) y);
            asm!("stmxcsr [{0}]", in(reg) &mut after);
            asm!("ldmxcsr [{0}]", in(reg) &saved);
        }
        (unsafe { std::mem::transmute::<__m128, V>(x) }, after)
    }};
}

/// Inputs covering the awkward cases: signed zeros, denormals, infinities, quiet and
/// signalling NaNs with payloads, extremes.
const VALUES: [u32; 12] = [
    0x0000_0000, // +0
    0x8000_0000, // -0
    0x3FC0_0000, // 1.5
    0xC010_0000, // -2.25
    0x0040_0000, // denormal
    0x7F80_0000, // +inf
    0xFF80_0000, // -inf
    0x7FC0_1234, // QNaN with payload
    0x7F80_0001, // SNaN
    0x7F7F_FFFF, // f32::MAX
    0x0080_0000, // smallest normal
    0x40E0_0000, // 7.0
];

/// Pairs of (a, b) quads that combine every value with every other.
fn quads() -> Vec<(V, V)> {
    let mut out = Vec::new();
    for (i, &x) in VALUES.iter().enumerate() {
        for k in 0..VALUES.len() / 4 + 1 {
            let b: V = std::array::from_fn(|l| VALUES[(i + 4 * k + l) % VALUES.len()]);
            out.push(([x, VALUES[(i + 1) % 12], VALUES[(i + 5) % 12], x], b));
        }
    }
    out
}

// RN, RD, RU, RZ, FTZ+DAZ; then RN with the inexact flag set and with every flag set, the state
// a running game is in, where the default lowering takes its inline forms.
const CSRS: [u32; 7] = [0x1F80, 0x3F80, 0x5F80, 0x7F80, 0x9FC0, 0x1FA0, 0x1FBF];

macro_rules! compare_binop {
    ($name:ident, $ins:literal, $method:ident) => {
        #[test]
        fn $name() {
            for csr in CSRS {
                for (a, b) in quads() {
                    let (want, want_csr) = native!($ins, a, b, csr);
                    let (got, got_csr, _) =
                        guest(a, b, csr, |asm| asm.$method(xmm0, xmm1)).unwrap();
                    assert_eq!(got, want, "{} {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                    assert_eq!(
                        got_csr, want_csr,
                        "{} flags {a:08x?} {b:08x?} csr {csr:#x}",
                        $ins
                    );
                }
            }
        }
    };
}

compare_binop!(addps_matches_hardware, "addps", addps);
compare_binop!(addss_matches_hardware, "addss", addss);
compare_binop!(subps_matches_hardware, "subps", subps);
compare_binop!(subss_matches_hardware, "subss", subss);
compare_binop!(mulps_matches_hardware, "mulps", mulps);
compare_binop!(mulss_matches_hardware, "mulss", mulss);
compare_binop!(divps_matches_hardware, "divps", divps);
compare_binop!(divss_matches_hardware, "divss", divss);
compare_binop!(minps_matches_hardware, "minps", minps);
compare_binop!(minss_matches_hardware, "minss", minss);
compare_binop!(maxps_matches_hardware, "maxps", maxps);
compare_binop!(maxss_matches_hardware, "maxss", maxss);
compare_binop!(sqrtps_matches_hardware, "sqrtps", sqrtps);
compare_binop!(sqrtss_matches_hardware, "sqrtss", sqrtss);
compare_binop!(rcpps_matches_hardware, "rcpps", rcpps);
compare_binop!(rcpss_matches_hardware, "rcpss", rcpss);
compare_binop!(rsqrtps_matches_hardware, "rsqrtps", rsqrtps);
compare_binop!(rsqrtss_matches_hardware, "rsqrtss", rsqrtss);
compare_binop!(andps_matches_hardware, "andps", andps);
compare_binop!(andnps_matches_hardware, "andnps", andnps);
compare_binop!(orps_matches_hardware, "orps", orps);
compare_binop!(xorps_matches_hardware, "xorps", xorps);
compare_binop!(unpcklps_matches_hardware, "unpcklps", unpcklps);
compare_binop!(unpckhps_matches_hardware, "unpckhps", unpckhps);
compare_binop!(movhlps_matches_hardware, "movhlps", movhlps);
compare_binop!(movlhps_matches_hardware, "movlhps", movlhps);
compare_binop!(movss_reg_matches_hardware, "movss", movss);
compare_binop!(movaps_reg_matches_hardware, "movaps", movaps);

#[test]
fn shufps_and_compares_with_immediates_match_hardware() {
    macro_rules! with_imm {
        ($ins:literal, $method:ident, $($imm:literal),*) => {$(
            for (a, b) in quads() {
                let (want, wcsr) = {
                    let mut x: __m128 = unsafe { std::mem::transmute::<V, __m128>(a) };
                    let y: __m128 = unsafe { std::mem::transmute::<V, __m128>(b) };
                    let mut after = 0u32;
                    unsafe {
                        asm!(concat!($ins, " {0}, {1}, ", $imm), inout(xmm_reg) x, in(xmm_reg) y);
                        asm!("stmxcsr [{0}]", in(reg) &mut after);
                    }
                    (unsafe { std::mem::transmute::<__m128, V>(x) }, after)
                };
                let (got, gcsr, _) = guest(a, b, 0x1F80, |asm| asm.$method(xmm0, xmm1, $imm)).unwrap();
                assert_eq!(got, want, "{} {} {a:08x?} {b:08x?}", $ins, $imm);
                assert_eq!(gcsr & 0x3F, wcsr & 0x3F, "{} {} flags", $ins, $imm);
                // Reset the host's sticky flags for the next case.
                unsafe { asm!("ldmxcsr [{0}]", in(reg) &0x1F80u32) };
            }
        )*};
    }
    with_imm!("shufps", shufps, 0, 0x1B, 0x44, 0xE4, 0xFF);
    with_imm!("cmpps", cmpps, 0, 1, 2, 3, 4, 5, 6, 7);
    with_imm!("cmpss", cmpss, 0, 1, 2, 3, 4, 5, 6, 7);
}

#[test]
fn comiss_and_ucomiss_set_eflags_like_hardware() {
    for (a, b) in quads() {
        for ordered in [true, false] {
            let x: __m128 = unsafe { std::mem::transmute::<V, __m128>(a) };
            let y: __m128 = unsafe { std::mem::transmute::<V, __m128>(b) };
            let f: u64;
            unsafe {
                if ordered {
                    asm!("comiss {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
                } else {
                    asm!("ucomiss {0}, {1}", "pushfq", "pop {2}", in(xmm_reg) x, in(xmm_reg) y, out(reg) f);
                }
            }
            let mut m = machine();
            write_v(&mut m, A, a);
            write_v(&mut m, B, b);
            let mut asm = CodeAssembler::new(32).unwrap();
            asm.movups(xmm0, xmmword_ptr(A)).unwrap();
            asm.movups(xmm1, xmmword_ptr(B)).unwrap();
            if ordered {
                asm.comiss(xmm0, xmm1).unwrap();
            } else {
                asm.ucomiss(xmm0, xmm1).unwrap();
            }
            asm.ret().unwrap();
            let bytes = asm.assemble(u64::from(CODE)).unwrap();
            m.mem_mut().write_bytes(CODE, &bytes).unwrap();
            m.call(CODE, &[]).unwrap();
            let mask = flag::ZF | flag::PF | flag::CF | flag::OF | flag::SF | flag::AF;
            assert_eq!(
                m.cpu().flags & mask,
                f as u32 & mask,
                "comi {ordered} {a:08x?} {b:08x?}"
            );
        }
    }
}

#[test]
fn conversions_match_hardware_in_every_rounding_mode() {
    let floats = [
        0x3FC0_0000u32,
        0xC010_0000,
        0x4F00_0000,
        0xCF00_0000,
        0x4F80_0000,
        0x7FC0_0000,
        0x3F00_0000,
        0xBF00_0000,
        0x4040_0000,
        0x7F80_0000,
    ];
    for csr in CSRS {
        for &x in &floats {
            for truncate in [false, true] {
                let v: __m128 = unsafe { std::mem::transmute::<V, __m128>([x, 0, 0, 0]) };
                let (mut saved, r) = (0u32, 0u32);
                let mut r = r;
                unsafe {
                    asm!("stmxcsr [{0}]", in(reg) &mut saved);
                    asm!("ldmxcsr [{0}]", in(reg) &csr);
                    if truncate {
                        asm!("cvttss2si {0:e}, {1}", out(reg) r, in(xmm_reg) v);
                    } else {
                        asm!("cvtss2si {0:e}, {1}", out(reg) r, in(xmm_reg) v);
                    }
                    asm!("ldmxcsr [{0}]", in(reg) &saved);
                }
                let (_, _, got) = guest([x, 0, 0, 0], [0; 4], csr, |asm| {
                    if truncate {
                        asm.cvttss2si(eax, xmm0)
                    } else {
                        asm.cvtss2si(eax, xmm0)
                    }
                })
                .unwrap();
                assert_eq!(
                    got,
                    r,
                    "cvt{}ss2si {x:#x} csr {csr:#x}",
                    if truncate { "t" } else { "" }
                );
            }
        }
        for &i in &[
            0u32,
            1,
            0xFFFF_FFFF,
            0x7FFF_FFFF,
            0x8000_0000,
            16_777_217,
            0x1234_5679,
        ] {
            let (want, _) = {
                let mut x: __m128 = unsafe { std::mem::transmute::<V, __m128>([9, 9, 9, 9]) };
                let mut saved = 0u32;
                unsafe {
                    asm!("stmxcsr [{0}]", in(reg) &mut saved);
                    asm!("ldmxcsr [{0}]", in(reg) &csr);
                    asm!("cvtsi2ss {0}, {1:e}", inout(xmm_reg) x, in(reg) i);
                    asm!("ldmxcsr [{0}]", in(reg) &saved);
                }
                (unsafe { std::mem::transmute::<__m128, V>(x) }, 0)
            };
            let (got, _, _) = guest([9, 9, 9, 9], [0; 4], csr, |asm| {
                asm.mov(ecx, i)?;
                asm.cvtsi2ss(xmm0, ecx)
            })
            .unwrap();
            assert_eq!(got, want, "cvtsi2ss {i:#x} csr {csr:#x}");
        }
    }
}

#[test]
fn memory_forms_and_partial_moves() {
    let a: V = [0x3F80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000];
    let b: V = [0x4100_0000, 0x4110_0000, 0x4120_0000, 0x4130_0000];
    // movss load zeroes the upper lanes; movlps/movhps load halves; addps from memory.
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.movss(xmm0, dword_ptr(B))).unwrap();
    assert_eq!(r, [b[0], 0, 0, 0]);
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.movlps(xmm0, qword_ptr(B))).unwrap();
    assert_eq!(r, [b[0], b[1], a[2], a[3]]);
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.movhps(xmm0, qword_ptr(B))).unwrap();
    assert_eq!(r, [a[0], a[1], b[0], b[1]]);
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.addps(xmm0, xmmword_ptr(B))).unwrap();
    let (want, _) = native!("addps", a, b, 0x1F80);
    assert_eq!(r, want);
    // SSE2 scalar double moves: the load zeroes the upper half, the register form keeps it,
    // the store writes 8 bytes. (A string `movsd` has two memory operands and is not this.)
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.movsd_2(xmm0, qword_ptr(B))).unwrap();
    assert_eq!(r, [b[0], b[1], 0, 0]);
    let (r, _, _) = guest(a, b, 0x1F80, |asm| asm.movsd_2(xmm0, xmm1)).unwrap();
    assert_eq!(r, [b[0], b[1], a[2], a[3]]);
    let (r, _, _) = guest(a, b, 0x1F80, |asm| {
        asm.movsd_2(qword_ptr(B), xmm0)?;
        asm.movaps(xmm0, xmmword_ptr(B))
    })
    .unwrap();
    assert_eq!(r, [a[0], a[1], b[2], b[3]]);
    // Stores: movss/movhps/movaps to memory, read back through xmm0.
    let (r, _, _) = guest(a, b, 0x1F80, |asm| {
        asm.movss(dword_ptr(B), xmm0)?;
        asm.movhps(qword_ptr(B + 8), xmm0)?;
        asm.movaps(xmm0, xmmword_ptr(B))
    })
    .unwrap();
    assert_eq!(r, [a[0], b[1], a[2], a[3]]);
    // movmskps: sign bits into a general register.
    let (_, _, mask) = guest(
        [0x8000_0000, 1, 0xBF80_0000, 0x7FC0_0000],
        b,
        0x1F80,
        |asm| asm.movmskps(eax, xmm0),
    )
    .unwrap();
    assert_eq!(mask, 0b0101);
    // cvtpi2ps / cvtps2pi through an MMX register.
    let (r, _, _) = guest([0x4040_0000, 0xC0A0_0000, 7, 7], b, 0x1F80, |asm| {
        asm.cvttps2pi(mm1, xmm0)?;
        asm.cvtpi2ps(xmm0, mm1)?;
        asm.emms()
    })
    .unwrap();
    assert_eq!(r, [0x4040_0000, 0xC0A0_0000, 7, 7], "3.0, -5.0 round trip");
}

#[test]
fn movaps_on_an_unaligned_address_faults() {
    let r = guest([0; 4], [0; 4], 0x1F80, |asm| {
        asm.movaps(xmm0, xmmword_ptr(DATA + 4))
    });
    match r {
        Err(ExecError::PageFault { addr, .. }) => assert_eq!(addr, u32::MAX),
        other => panic!("expected an alignment fault, got {other:?}"),
    }
    // movups does not care.
    assert!(
        guest([0; 4], [0; 4], 0x1F80, |asm| asm
            .movups(xmm0, xmmword_ptr(DATA + 4)))
        .is_ok()
    );
}
