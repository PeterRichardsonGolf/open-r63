//! `RS3_SSE_FAST` on, against this host's own SSE hardware. The inline forms run on the host's
//! MXCSR, so their result bits are the hardware's only while the host thread is at the running
//! state (0x1F80: round to nearest, no FTZ/DAZ, every exception masked). Two checks:
//! - the add/sub/mul/div/sqrt/min/max/cmp edge set (signed zeros, denormals, infinities, NaNs
//!   with payloads, extremes) gives the same result bits translated (fast on) as natively, for
//!   every guest MXCSR a game could set (the sticky flags of inline forms are not kept, so they
//!   are not compared);
//! - a host thread whose MXCSR was left in another mode (round toward zero, FTZ, DAZ) is put back
//!   at the running state when the guest runs, so the result bits are still the hardware's.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;
use std::arch::x86_64::__m128;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{Machine, SseFast};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA;
const B: u32 = DATA + 16;
const OUT: u32 = DATA + 32;
const CSR_IN: u32 = DATA + 48;

type V = [u32; 4];

const VALUES: [u32; 16] = [
    0x0000_0000, // +0
    0x8000_0000, // -0
    0x3FC0_0000, // 1.5
    0xC010_0000, // -2.25
    0x0040_0000, // denormal
    0x8040_0000, // -denormal
    0x7F80_0000, // +inf
    0xFF80_0000, // -inf
    0x7FC0_1234, // QNaN with payload
    0xFFC0_0001, // negative QNaN
    0x7F80_0001, // SNaN
    0x7F7F_FFFF, // f32::MAX
    0x0080_0000, // smallest normal
    0x0000_0001, // smallest denormal
    0x40E0_0000, // 7.0
    0x3F80_0000, // 1.0
];

fn quads() -> Vec<(V, V)> {
    let n = VALUES.len();
    let mut out = Vec::new();
    for i in 0..n {
        for k in 0..n / 4 {
            let a: V = std::array::from_fn(|l| VALUES[(i + 3 * l) % n]);
            let b: V = std::array::from_fn(|l| VALUES[(i + 4 * k + l + 1) % n]);
            out.push((a, b));
        }
    }
    out
}

// RN, RD, RU, RZ, FTZ+DAZ, RN with flags set, as in `sse.rs`.
const CSRS: [u32; 7] = [0x1F80, 0x3F80, 0x5F80, 0x7F80, 0x9FC0, 0x1FA0, 0x1FBF];

fn machine(fast: SseFast) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_sse_fast(fast);
    m
}

fn guest(a: V, b: V, csr: u32, op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) -> V {
    let mut m = machine(SseFast::On);
    for k in 0..4 {
        m.mem_mut().write_u32(A + 4 * k, a[k as usize]).unwrap();
        m.mem_mut().write_u32(B + 4 * k, b[k as usize]).unwrap();
    }
    m.mem_mut().write_u32(CSR_IN, csr).unwrap();
    let mut asm = CodeAssembler::new(32).unwrap();
    asm.ldmxcsr(dword_ptr(CSR_IN)).unwrap();
    asm.movups(xmm0, xmmword_ptr(A)).unwrap();
    asm.movups(xmm1, xmmword_ptr(B)).unwrap();
    op(&mut asm).unwrap();
    asm.movups(xmmword_ptr(OUT), xmm0).unwrap();
    asm.ret().unwrap();
    let bytes = asm.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap();
    std::array::from_fn(|k| m.mem().read_u32(OUT + 4 * k as u32).unwrap())
}

macro_rules! native {
    ($ins:literal, $a:expr, $b:expr, $csr:expr) => {{
        let mut x: __m128 = unsafe { std::mem::transmute::<V, __m128>($a) };
        let y: __m128 = unsafe { std::mem::transmute::<V, __m128>($b) };
        let mut saved = 0u32;
        let csr: u32 = $csr;
        unsafe {
            asm!("stmxcsr [{0}]", in(reg) &mut saved);
            asm!("ldmxcsr [{0}]", in(reg) &csr);
            asm!(concat!($ins, " {0}, {1}"), inout(xmm_reg) x, in(xmm_reg) y);
            asm!("ldmxcsr [{0}]", in(reg) &saved);
        }
        unsafe { std::mem::transmute::<__m128, V>(x) }
    }};
}

macro_rules! compare_fast {
    ($name:ident, $ins:literal, $method:ident) => {
        #[test]
        fn $name() {
            for csr in CSRS {
                for (a, b) in quads() {
                    let want = native!($ins, a, b, csr);
                    let got = guest(a, b, csr, |asm| asm.$method(xmm0, xmm1));
                    assert_eq!(got, want, "{} {a:08x?} {b:08x?} csr {csr:#x}", $ins);
                }
            }
        }
    };
}

compare_fast!(fast_addps_bits_match_hardware, "addps", addps);
compare_fast!(fast_addss_bits_match_hardware, "addss", addss);
compare_fast!(fast_subps_bits_match_hardware, "subps", subps);
compare_fast!(fast_subss_bits_match_hardware, "subss", subss);
compare_fast!(fast_mulps_bits_match_hardware, "mulps", mulps);
compare_fast!(fast_mulss_bits_match_hardware, "mulss", mulss);
compare_fast!(fast_divps_bits_match_hardware, "divps", divps);
compare_fast!(fast_divss_bits_match_hardware, "divss", divss);
compare_fast!(fast_sqrtps_bits_match_hardware, "sqrtps", sqrtps);
compare_fast!(fast_sqrtss_bits_match_hardware, "sqrtss", sqrtss);
compare_fast!(fast_minps_bits_match_hardware, "minps", minps);
compare_fast!(fast_minss_bits_match_hardware, "minss", minss);
compare_fast!(fast_maxps_bits_match_hardware, "maxps", maxps);
compare_fast!(fast_maxss_bits_match_hardware, "maxss", maxss);

#[test]
fn fast_cmpps_and_cmpss_bits_match_hardware() {
    macro_rules! with_imm {
        ($ins:literal, $method:ident, $($imm:literal),*) => {$(
            for csr in CSRS {
                for (a, b) in quads() {
                    let want = {
                        let mut x: __m128 = unsafe { std::mem::transmute::<V, __m128>(a) };
                        let y: __m128 = unsafe { std::mem::transmute::<V, __m128>(b) };
                        let mut saved = 0u32;
                        unsafe {
                            asm!("stmxcsr [{0}]", in(reg) &mut saved);
                            asm!("ldmxcsr [{0}]", in(reg) &csr);
                            asm!(concat!($ins, " {0}, {1}, ", $imm), inout(xmm_reg) x, in(xmm_reg) y);
                            asm!("ldmxcsr [{0}]", in(reg) &saved);
                        }
                        unsafe { std::mem::transmute::<__m128, V>(x) }
                    };
                    let got = guest(a, b, csr, |asm| asm.$method(xmm0, xmm1, $imm));
                    assert_eq!(got, want, "{} {} {a:08x?} {b:08x?} csr {csr:#x}", $ins, $imm);
                }
            }
        )*};
    }
    with_imm!("cmpps", cmpps, 0, 1, 2, 3, 4, 5, 6, 7);
    with_imm!("cmpss", cmpss, 0, 1, 2, 3, 4, 5, 6, 7);
}

fn host_csr() -> u32 {
    let mut c = 0u32;
    unsafe { asm!("stmxcsr [{0}]", in(reg) &mut c) };
    c
}

fn set_host_csr(c: u32) {
    unsafe { asm!("ldmxcsr [{0}]", in(reg) &c) };
}

/// The game thread's MXCSR is pinned: a host thread left in round-toward-zero with FTZ and DAZ
/// (a driver or a library can do this to a thread) must not change the guest's results.
#[test]
fn a_host_mxcsr_left_in_another_mode_is_pinned_when_the_guest_runs() {
    let saved = host_csr();
    // 0x40 * 1.5 style case: a denormal times 1.5 is a denormal (not zero) at the default state;
    // FTZ/DAZ would make it 0, and round toward zero changes the last bit of 1/3.
    let cases: [(&str, V, V); 2] = [
        ("mulps", [0x0040_0000; 4], [0x3FC0_0000; 4]),
        ("divps", [0x3F80_0000; 4], [0x4040_0000; 4]),
    ];
    for (ins, a, b) in cases {
        set_host_csr(0x1F80);
        let want = match ins {
            "mulps" => native!("mulps", a, b, 0x1F80),
            _ => native!("divps", a, b, 0x1F80),
        };
        for bad in [0x9FC0u32, 0x7F80, 0x5F80, 0x1F80 | (1 << 15)] {
            set_host_csr(bad);
            let got = match ins {
                "mulps" => guest(a, b, 0x1F80, |asm| asm.mulps(xmm0, xmm1)),
                _ => guest(a, b, 0x1F80, |asm| asm.divps(xmm0, xmm1)),
            };
            let after = host_csr();
            set_host_csr(0x1F80);
            assert_eq!(got, want, "{ins} with the host at {bad:#x}");
            assert_eq!(after & 0xFFC0, 0x1F80, "the host control bits are back at the running state, got {after:#x}");
        }
    }
    set_host_csr(saved);
}
