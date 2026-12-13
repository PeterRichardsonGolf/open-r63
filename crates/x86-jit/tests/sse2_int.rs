//! SSE2 integer instructions against this host's own hardware: every instruction runs
//! translated and natively (inline asm) on the same inputs and all result bits must agree. The
//! register and the memory form of each is checked; `movdqa` on an unaligned address must fault.
//! The last tests run the crash sequence from the arcade audio mod DLL through the full lifter.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;
use std::arch::x86_64::__m128i;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA; // xmm0 before
const B: u32 = DATA + 16; // xmm1 before; also the memory operand
const OUT0: u32 = DATA + 32; // xmm0 after
const OUT1: u32 = DATA + 48; // xmm1 after
const GPR_OUT: u32 = DATA + 64;
const STORE: u32 = DATA + 80; // a memory destination, prefilled with `FILL`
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
    x1: V,
    eax: u32,
    store: V,
}

/// Translated: xmm0 = a, xmm1 = b, eax = b[0], `STORE` = FILL; runs `op`; reads everything back.
fn guest(
    a: V,
    b: V,
    op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> Result<Out, ExecError> {
    let mut m = machine();
    write_v(&mut m, A, a);
    write_v(&mut m, B, b);
    write_v(&mut m, STORE, [FILL; 4]);
    let mut c = CodeAssembler::new(32).unwrap();
    c.movdqu(xmm0, xmmword_ptr(A)).unwrap();
    c.movdqu(xmm1, xmmword_ptr(B)).unwrap();
    c.mov(eax, dword_ptr(B)).unwrap();
    op(&mut c).unwrap();
    c.movdqu(xmmword_ptr(OUT0), xmm0).unwrap();
    c.movdqu(xmmword_ptr(OUT1), xmm1).unwrap();
    c.mov(dword_ptr(GPR_OUT), eax).unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[])?;
    Ok(Out {
        x0: read_v(&m, OUT0),
        x1: read_v(&m, OUT1),
        eax: m.mem().read_u32(GPR_OUT).unwrap(),
        store: read_v(&m, STORE),
    })
}

fn to_x(v: V) -> __m128i {
    // SAFETY: both are 16 plain bytes.
    unsafe { std::mem::transmute::<V, __m128i>(v) }
}

fn from_x(x: __m128i) -> V {
    // SAFETY: both are 16 plain bytes.
    unsafe { std::mem::transmute::<__m128i, V>(x) }
}

/// Native register form: `$ins xmm0, xmm1`.
macro_rules! native_rr {
    ($ins:literal, $a:expr, $b:expr) => {{
        let (mut x, mut y) = (to_x($a), to_x($b));
        // SAFETY: SSE2 is the x86-64 baseline; the asm only touches its operands.
        unsafe {
            asm!(concat!($ins, " xmm0, xmm1"), inout("xmm0") x, inout("xmm1") y,
                options(nostack, nomem));
        }
        (from_x(x), from_x(y))
    }};
}

/// Native memory form: `$ins xmm0, [b]` with `b` 16-byte aligned.
macro_rules! native_rm {
    ($ins:literal, $a:expr, $b:expr) => {{
        let mut x = to_x($a);
        let m = Al($b);
        // SAFETY: as above; `m` is aligned and outlives the asm.
        unsafe {
            asm!(concat!($ins, " xmm0, xmmword ptr [{p}]"), inout("xmm0") x, p = in(reg) &m,
                options(nostack, readonly));
        }
        from_x(x)
    }};
}

/// Native with an immediate: `$ins xmm0, xmm1, $imm`.
macro_rules! native_rri {
    ($ins:literal, $imm:literal, $a:expr, $b:expr) => {{
        let (mut x, y) = (to_x($a), to_x($b));
        // SAFETY: as above.
        unsafe {
            asm!(concat!($ins, " xmm0, xmm1, ", $imm), inout("xmm0") x, in("xmm1") y,
                options(nostack, nomem));
        }
        from_x(x)
    }};
}

/// Native shift by immediate: `$ins xmm0, $imm`.
macro_rules! native_ri {
    ($ins:literal, $imm:literal, $a:expr) => {{
        let mut x = to_x($a);
        // SAFETY: as above.
        unsafe {
            asm!(concat!($ins, " xmm0, ", $imm), inout("xmm0") x, options(nostack, nomem));
        }
        from_x(x)
    }};
}

/// Operands that matter: signs, saturation edges, carries across lanes, all-ones, and (as the
/// low qword) shift counts in range, at the width edges, and past them or with the high dword set.
fn vals() -> Vec<V> {
    vec![
        [0, 0, 0, 0],
        [u32::MAX; 4],
        [1, 2, 3, 4],
        [0x7FFF_FFFF, 0x8000_0000, 0x7FFF_7FFF, 0x8000_8000],
        [0x8000_0000, 0x7FFF_FFFF, 0x8000_8000, 0x7FFF_7FFF],
        [0x7F7F_8080, 0x00FF_FF00, 0xFF00_00FF, 0x0180_FE7F],
        [0x0123_4567, 0x89AB_CDEF, 0xFEDC_BA98, 0x7654_3210],
        [0xFFFF_0000, 0x0000_FFFF, 0x8000_0001, 0x0001_8001],
        [0x0001_0001, 0xFFFF_FFFF, 0x0000_8000, 0x0000_7FFF],
        [0x8000_8000, 0x8000_8000, 0x7FFF_7FFF, 0x0001_FFFF],
        [0xFFFF_8000, 0x0000_7FFF, 0xFFFF_7FFF, 0x0000_8001],
        // Shift counts in the low qword.
        [1, 0, 0xAAAA_5555, 0x1234_5678],
        [7, 0, 0xFFFF_FFFF, 0x0F0F_0F0F],
        [15, 0, 0x8000_0000, 1],
        [16, 0, 0xF0F0_F0F0, 0x8888_8888],
        [31, 0, 0xC001_D00D, 3],
        [32, 0, 0x8765_4321, 0x0F0F_0F0F],
        [63, 0, 0x0000_0001, 0xFFFF_FFFF],
        [64, 0, 0x7FFF_FFFF, 0x8000_0000],
        [3, 1, 0x1111_1111, 0x2222_2222],
        [0xFFFF_FFFF, 0, 5, 6],
    ]
}

/// A subset for the instructions with an immediate.
fn few() -> Vec<V> {
    let v = vals();
    vec![v[2], v[3], v[5], v[6], v[7], v[9], v[10], v[14]]
}

fn ctx(what: &str, a: V, b: V) -> String {
    format!("{what} a={a:08x?} b={b:08x?}")
}

macro_rules! rr_rm_tests {
    ($($name:ident: $ins:literal, $m:ident;)*) => {$(
        #[test]
        fn $name() {
            for a in vals() {
                for b in vals() {
                    let (want, want1) = native_rr!($ins, a, b);
                    let got = guest(a, b, |c| c.$m(xmm0, xmm1)).unwrap();
                    assert_eq!(got.x0, want, "{}", ctx(concat!($ins, " r"), a, b));
                    assert_eq!(got.x1, want1, "{} source clobbered", $ins);
                    let wantm = native_rm!($ins, a, b);
                    let gotm = guest(a, b, |c| c.$m(xmm0, xmmword_ptr(B))).unwrap();
                    assert_eq!(gotm.x0, wantm, "{}", ctx(concat!($ins, " m"), a, b));
                }
            }
        }
    )*};
}

rr_rm_tests! {
    paddb_matches_hardware: "paddb", paddb;
    paddw_matches_hardware: "paddw", paddw;
    paddd_matches_hardware: "paddd", paddd;
    paddq_matches_hardware: "paddq", paddq;
    paddsb_matches_hardware: "paddsb", paddsb;
    paddsw_matches_hardware: "paddsw", paddsw;
    paddusb_matches_hardware: "paddusb", paddusb;
    paddusw_matches_hardware: "paddusw", paddusw;
    psubb_matches_hardware: "psubb", psubb;
    psubw_matches_hardware: "psubw", psubw;
    psubd_matches_hardware: "psubd", psubd;
    psubq_matches_hardware: "psubq", psubq;
    psubsb_matches_hardware: "psubsb", psubsb;
    psubsw_matches_hardware: "psubsw", psubsw;
    psubusb_matches_hardware: "psubusb", psubusb;
    psubusw_matches_hardware: "psubusw", psubusw;
    pmullw_matches_hardware: "pmullw", pmullw;
    pmulhw_matches_hardware: "pmulhw", pmulhw;
    pmulhuw_matches_hardware: "pmulhuw", pmulhuw;
    pmaddwd_matches_hardware: "pmaddwd", pmaddwd;
    pmuludq_matches_hardware: "pmuludq", pmuludq;
    pcmpeqb_matches_hardware: "pcmpeqb", pcmpeqb;
    pcmpeqw_matches_hardware: "pcmpeqw", pcmpeqw;
    pcmpeqd_matches_hardware: "pcmpeqd", pcmpeqd;
    pcmpgtb_matches_hardware: "pcmpgtb", pcmpgtb;
    pcmpgtw_matches_hardware: "pcmpgtw", pcmpgtw;
    pcmpgtd_matches_hardware: "pcmpgtd", pcmpgtd;
    packsswb_matches_hardware: "packsswb", packsswb;
    packssdw_matches_hardware: "packssdw", packssdw;
    packuswb_matches_hardware: "packuswb", packuswb;
    punpcklbw_matches_hardware: "punpcklbw", punpcklbw;
    punpcklwd_matches_hardware: "punpcklwd", punpcklwd;
    punpckldq_matches_hardware: "punpckldq", punpckldq;
    punpcklqdq_matches_hardware: "punpcklqdq", punpcklqdq;
    punpckhbw_matches_hardware: "punpckhbw", punpckhbw;
    punpckhwd_matches_hardware: "punpckhwd", punpckhwd;
    punpckhdq_matches_hardware: "punpckhdq", punpckhdq;
    punpckhqdq_matches_hardware: "punpckhqdq", punpckhqdq;
    psllw_by_register_matches_hardware: "psllw", psllw;
    pslld_by_register_matches_hardware: "pslld", pslld;
    psllq_by_register_matches_hardware: "psllq", psllq;
    psrlw_by_register_matches_hardware: "psrlw", psrlw;
    psrld_by_register_matches_hardware: "psrld", psrld;
    psrlq_by_register_matches_hardware: "psrlq", psrlq;
    psraw_by_register_matches_hardware: "psraw", psraw;
    psrad_by_register_matches_hardware: "psrad", psrad;
    pavgb_matches_hardware: "pavgb", pavgb;
    pavgw_matches_hardware: "pavgw", pavgw;
    pminsw_matches_hardware: "pminsw", pminsw;
    pmaxsw_matches_hardware: "pmaxsw", pmaxsw;
    pminub_matches_hardware: "pminub", pminub;
    pmaxub_matches_hardware: "pmaxub", pmaxub;
    psadbw_matches_hardware: "psadbw", psadbw;
    pand_matches_hardware: "pand", pand;
    pandn_matches_hardware: "pandn", pandn;
    por_matches_hardware: "por", por;
    pxor_matches_hardware: "pxor", pxor;
    movdqa_load_matches_hardware: "movdqa", movdqa;
    movdqu_load_matches_hardware: "movdqu", movdqu;
}

macro_rules! imm_tests {
    ($($name:ident: $ins:literal, $m:ident, [$($imm:literal),*];)*) => {$(
        #[test]
        fn $name() {
            $(
                for a in few() {
                    for b in few() {
                        let want = native_rri!($ins, $imm, a, b);
                        let got = guest(a, b, |c| c.$m(xmm0, xmm1, $imm)).unwrap();
                        assert_eq!(got.x0, want, "{}", ctx(concat!($ins, " r ", $imm), a, b));
                        // The memory form reads its 16 bytes at B.
                        let m = Al(b);
                        let mut x = to_x(a);
                        // SAFETY: as in the macros above.
                        unsafe {
                            asm!(concat!($ins, " xmm0, xmmword ptr [{p}], ", $imm),
                                inout("xmm0") x, p = in(reg) &m, options(nostack, readonly));
                        }
                        let gotm = guest(a, b, |c| c.$m(xmm0, xmmword_ptr(B), $imm)).unwrap();
                        assert_eq!(gotm.x0, from_x(x), "{}", ctx(concat!($ins, " m ", $imm), a, b));
                    }
                }
            )*
        }
    )*};
}

imm_tests! {
    pshufd_matches_hardware: "pshufd", pshufd, [0, 0x1B, 0xE4, 0x4E, 0xB1, 0xFF, 0x93, 0x39];
    pshuflw_matches_hardware: "pshuflw", pshuflw, [0, 0x1B, 0xE4, 0x4E, 0xB1, 0xFF, 0x93];
    pshufhw_matches_hardware: "pshufhw", pshufhw, [0, 0x1B, 0xE4, 0x4E, 0xB1, 0xFF, 0x93];
}

macro_rules! shift_imm_tests {
    ($($name:ident: $ins:literal, $m:ident, [$($imm:literal),*];)*) => {$(
        #[test]
        fn $name() {
            $(
                for a in vals() {
                    let want = native_ri!($ins, $imm, a);
                    let got = guest(a, a, |c| c.$m(xmm0, $imm)).unwrap();
                    assert_eq!(got.x0, want, "{} {} a={a:08x?}", $ins, $imm);
                }
            )*
        }
    )*};
}

shift_imm_tests! {
    psllw_by_immediate: "psllw", psllw, [0, 1, 7, 15, 16, 17, 255];
    pslld_by_immediate: "pslld", pslld, [0, 1, 15, 31, 32, 33, 255];
    psllq_by_immediate: "psllq", psllq, [0, 1, 31, 32, 63, 64, 255];
    psrlw_by_immediate: "psrlw", psrlw, [0, 1, 7, 15, 16, 17, 255];
    psrld_by_immediate: "psrld", psrld, [0, 1, 15, 31, 32, 33, 255];
    psrlq_by_immediate: "psrlq", psrlq, [0, 1, 31, 32, 63, 64, 255];
    psraw_by_immediate: "psraw", psraw, [0, 1, 7, 15, 16, 17, 255];
    psrad_by_immediate: "psrad", psrad, [0, 1, 15, 31, 32, 33, 255];
    pslldq_by_immediate: "pslldq", pslldq, [0, 1, 4, 8, 12, 15, 16, 17, 255];
    psrldq_by_immediate: "psrldq", psrldq, [0, 1, 4, 8, 12, 15, 16, 17, 255];
}

#[test]
fn pextrw_matches_hardware() {
    macro_rules! one {
        ($($imm:literal)*) => {$(
            for a in vals() {
                let mut e: u32 = 0xDEAD_BEEF;
                let x = to_x(a);
                // SAFETY: as above.
                unsafe {
                    asm!(concat!("pextrw {e:e}, xmm0, ", $imm), e = inout(reg) e, in("xmm0") x,
                        options(nostack, nomem));
                }
                let got = guest(a, a, |c| c.pextrw(eax, xmm0, $imm)).unwrap();
                assert_eq!(got.eax, e, "pextrw {} a={a:08x?}", $imm);
            }
        )*};
    }
    one!(0 1 2 3 4 5 6 7 8 15);
}

#[test]
fn pinsrw_matches_hardware() {
    macro_rules! one {
        ($($imm:literal)*) => {$(
            for a in vals() {
                for b in few() {
                    let mut x = to_x(a);
                    let e = b[0];
                    // SAFETY: as above.
                    unsafe {
                        asm!(concat!("pinsrw xmm0, {e:e}, ", $imm), e = in(reg) e,
                            inout("xmm0") x, options(nostack, nomem));
                    }
                    let got = guest(a, b, |c| c.pinsrw(xmm0, eax, $imm)).unwrap();
                    assert_eq!(got.x0, from_x(x), "pinsrw r {} a={a:08x?} b={b:08x?}", $imm);
                    let mut y = to_x(a);
                    let m = Al(b);
                    // SAFETY: as above.
                    unsafe {
                        asm!(concat!("pinsrw xmm0, word ptr [{p}], ", $imm), p = in(reg) &m,
                            inout("xmm0") y, options(nostack, readonly));
                    }
                    let gotm = guest(a, b, |c| c.pinsrw(xmm0, word_ptr(B), $imm)).unwrap();
                    assert_eq!(gotm.x0, from_x(y), "pinsrw m {} a={a:08x?} b={b:08x?}", $imm);
                }
            }
        )*};
    }
    one!(0 1 2 3 4 5 6 7 9);
}

#[test]
fn pmovmskb_matches_hardware() {
    for a in vals() {
        let mut e: u32 = 0xDEAD_BEEF;
        let x = to_x(a);
        // SAFETY: as above.
        unsafe {
            asm!("pmovmskb {e:e}, xmm0", e = inout(reg) e, in("xmm0") x, options(nostack, nomem));
        }
        let got = guest(a, a, |c| c.pmovmskb(eax, xmm0)).unwrap();
        assert_eq!(got.eax, e, "pmovmskb a={a:08x?}");
    }
}

#[test]
fn movd_both_ways_matches_hardware() {
    for a in vals() {
        for b in few() {
            // xmm0 <- eax (= b[0]): the upper 96 bits are zeroed.
            let got = guest(a, b, |c| c.movd(xmm0, eax)).unwrap();
            assert_eq!(got.x0, [b[0], 0, 0, 0], "movd xmm, r32");
            let got = guest(a, b, |c| c.movd(xmm0, dword_ptr(B + 4))).unwrap();
            assert_eq!(got.x0, [b[1], 0, 0, 0], "movd xmm, m32");
            // eax <- xmm0 low dword.
            let got = guest(a, b, |c| c.movd(eax, xmm0)).unwrap();
            assert_eq!(got.eax, a[0], "movd r32, xmm");
            let got = guest(a, b, |c| c.movd(dword_ptr(STORE + 4), xmm0)).unwrap();
            assert_eq!(got.store, [FILL, a[0], FILL, FILL], "movd m32, xmm");
        }
    }
}

#[test]
fn movq_forms_match_hardware() {
    for a in vals() {
        for b in few() {
            let got = guest(a, b, |c| c.movq(xmm0, xmm1)).unwrap();
            assert_eq!(got.x0, [b[0], b[1], 0, 0], "movq xmm, xmm");
            let got = guest(a, b, |c| c.movq(xmm0, qword_ptr(B + 8))).unwrap();
            assert_eq!(got.x0, [b[2], b[3], 0, 0], "movq xmm, m64");
            let got = guest(a, b, |c| c.movq(qword_ptr(STORE + 8), xmm0)).unwrap();
            assert_eq!(got.store, [FILL, FILL, a[0], a[1]], "movq m64, xmm");
            // The register-to-register store form of 66 0F D6 zeroes the destination's upper half.
            let got = guest(a, b, |c| c.movq(xmm0, xmm1)).unwrap();
            assert_eq!(got.x1, b);
        }
    }
}

#[test]
fn movdqa_movdqu_movntdq_stores_match_hardware() {
    for a in vals() {
        let got = guest(a, a, |c| c.movdqa(xmmword_ptr(STORE), xmm0)).unwrap();
        assert_eq!(got.store, a, "movdqa m, xmm");
        let got = guest(a, a, |c| c.movdqu(xmmword_ptr(STORE + 4), xmm0)).unwrap();
        assert_eq!(got.store, [FILL, a[0], a[1], a[2]], "movdqu m, xmm (unaligned)");
        let got = guest(a, a, |c| c.movntdq(xmmword_ptr(STORE), xmm0)).unwrap();
        assert_eq!(got.store, a, "movntdq");
        let b = [a[3], a[2], a[1], a[0]];
        let got = guest(a, b, |c| c.movdqa(xmm0, xmm1)).unwrap();
        assert_eq!(got.x0, b, "movdqa xmm, xmm");
        let got = guest(a, b, |c| c.movdqu(xmm0, xmmword_ptr(B))).unwrap();
        assert_eq!(got.x0, b, "movdqu xmm, m");
    }
}

fn is_alignment_fault(r: Result<Out, ExecError>) -> bool {
    matches!(r, Err(ExecError::PageFault { addr, .. }) if addr == u32::MAX)
}

#[test]
fn aligned_forms_fault_on_an_unaligned_address_and_the_unaligned_ones_do_not() {
    let z = [0; 4];
    assert!(is_alignment_fault(guest(z, z, |c| c.movdqa(xmm0, xmmword_ptr(B + 4)))));
    assert!(is_alignment_fault(guest(z, z, |c| c.movdqa(xmmword_ptr(STORE + 8), xmm0))));
    assert!(is_alignment_fault(guest(z, z, |c| c.movntdq(xmmword_ptr(STORE + 4), xmm0))));
    assert!(is_alignment_fault(guest(z, z, |c| c.paddd(xmm0, xmmword_ptr(B + 4)))));
    assert!(is_alignment_fault(guest(z, z, |c| c.pxor(xmm0, xmmword_ptr(B + 12)))));
    assert!(is_alignment_fault(guest(z, z, |c| c.pshufd(xmm0, xmmword_ptr(B + 4), 0))));
    assert!(is_alignment_fault(guest(z, z, |c| c.psllq(xmm0, xmmword_ptr(B + 4)))));
    assert!(guest(z, z, |c| c.movdqu(xmm0, xmmword_ptr(B + 4))).is_ok());
    assert!(guest(z, z, |c| c.movdqu(xmmword_ptr(STORE + 4), xmm0)).is_ok());
    assert!(guest(z, z, |c| c.movq(xmm0, qword_ptr(B + 4))).is_ok());
    assert!(guest(z, z, |c| c.movd(xmm0, dword_ptr(B + 2))).is_ok());
    assert!(guest(z, z, |c| c.pinsrw(xmm0, word_ptr(B + 1), 3)).is_ok());
}

#[test]
fn movq2dq_and_movdq2q_match_hardware() {
    for a in vals() {
        // mm0 <- xmm0's low qword; xmm1 <- mm0 zero-extended.
        let got = guest(a, a, |c| {
            c.movdq2q(mm0, xmm0)?;
            c.movq2dq(xmm1, mm0)?;
            c.emms()?;
            c.movdqa(xmm0, xmm1)
        })
        .unwrap();
        assert_eq!(got.x0, [a[0], a[1], 0, 0], "movdq2q/movq2dq a={a:08x?}");
    }
}

/// Memory operands that cross a page end or touch an unmapped page report the right fault.
#[test]
fn a_memory_operand_past_the_end_of_data_faults() {
    let end = DATA + 0x1_0000;
    let z = [0; 4];
    let r = guest(z, z, |c| c.movdqu(xmm0, xmmword_ptr(end - 8)));
    assert!(matches!(r, Err(ExecError::PageFault { write: false, .. })), "{:?}", r.err());
    let r = guest(z, z, |c| c.movdqa(xmmword_ptr(end), xmm0));
    assert!(matches!(r, Err(ExecError::PageFault { .. })), "{:?}", r.err());
}

/// The sequence from the arcade audio mod DLL that killed the game with #UD (a 0xc000001d
/// guest exception): `movd xmm0, ebp` then `pshufd xmm0, xmm0, 0`.
#[test]
fn the_arcade_audio_sequence_runs_and_broadcasts_ebp() {
    let mut m = machine();
    let mut c = CodeAssembler::new(32).unwrap();
    c.push(ebp).unwrap();
    c.mov(ebp, 0x1234_5678).unwrap();
    c.movd(xmm0, ebp).unwrap();
    c.pshufd(xmm0, xmm0, 0).unwrap();
    c.movdqu(xmmword_ptr(OUT0), xmm0).unwrap();
    c.pop(ebp).unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read_v(&m, OUT0), [0x1234_5678; 4]);
}

/// A loop shaped like the mod DLL's mixer: widen, multiply with `pmuludq`, shuffle, shift,
/// saturate and pack, with GPRs live across every SSE2 instruction. Both runs (translated and
/// native) must produce the same samples.
#[test]
fn a_mixer_shaped_kernel_matches_hardware() {
    const SRC: u32 = DATA + 0x400;
    const DST: u32 = DATA + 0x800;
    const N: u32 = 8;
    let src: Vec<u32> = (0..4 * N)
        .map(|k| (k.wrapping_mul(0x9E37_79B1)) ^ 0x8000_0001)
        .collect();
    let mut m = machine();
    for (k, v) in src.iter().enumerate() {
        m.mem_mut().write_u32(SRC + 4 * k as u32, *v).unwrap();
    }
    let mut c = CodeAssembler::new(32).unwrap();
    c.mov(esi, SRC).unwrap();
    c.mov(edi, DST).unwrap();
    c.mov(ecx, N).unwrap();
    c.mov(ebx, 0x0003_0005u32).unwrap();
    let mut top = c.create_label();
    c.set_label(&mut top).unwrap();
    c.movdqu(xmm0, xmmword_ptr(esi)).unwrap();
    c.movd(xmm1, ebx).unwrap();
    c.pshufd(xmm1, xmm1, 0).unwrap();
    c.pmuludq(xmm0, xmm1).unwrap();
    c.pshufd(xmm2, xmm0, 0xE8).unwrap();
    c.psrad(xmm2, 3).unwrap();
    c.packssdw(xmm2, xmm2).unwrap();
    c.punpcklwd(xmm2, xmm2).unwrap();
    c.movdqu(xmmword_ptr(edi), xmm2).unwrap();
    c.add(esi, 16).unwrap();
    c.add(edi, 16).unwrap();
    c.add(ebx, 7).unwrap();
    c.dec(ecx).unwrap();
    c.jnz(top).unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    // Native: the same loop in inline asm over host memory.
    let hs: Vec<u32> = src.clone();
    let mut hd = vec![0u32; 4 * N as usize];
    // SAFETY: `hs`/`hd` hold N 16-byte blocks; the asm stays inside them.
    unsafe {
        asm!(
            "2:",
            "movdqu xmm0, [{s}]",
            "movd xmm1, {b:e}",
            "pshufd xmm1, xmm1, 0",
            "pmuludq xmm0, xmm1",
            "pshufd xmm2, xmm0, 0xE8",
            "psrad xmm2, 3",
            "packssdw xmm2, xmm2",
            "punpcklwd xmm2, xmm2",
            "movdqu [{d}], xmm2",
            "add {s}, 16",
            "add {d}, 16",
            "add {b:e}, 7",
            "dec {c:e}",
            "jnz 2b",
            s = inout(reg) hs.as_ptr() => _,
            d = inout(reg) hd.as_mut_ptr() => _,
            b = inout(reg) 0x0003_0005u32 => _,
            c = inout(reg) N => _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _,
            options(nostack),
        );
    }
    let want = hd;
    for (k, w) in want.iter().enumerate() {
        assert_eq!(m.mem().read_u32(DST + 4 * k as u32).unwrap(), *w, "sample {k}");
    }
}

#[test]
fn every_supported_mnemonic_is_covered_by_a_test_in_this_file() {
    // The names in `tests` above; `include_str!` keeps this honest when one is added.
    let src = include_str!("sse2_int.rs");
    for m in x86_jit::sse2_mnemonics() {
        let name = format!("{m:?}").to_lowercase();
        let integer = name.starts_with('p') && name != "pause"
            || matches!(name.as_str(), "movdqa" | "movdqu" | "movntdq" | "movd" | "movq" | "movq2dq" | "movdq2q");
        if !integer {
            continue; // double-precision and misc ones: tests/sse2_double.rs
        }
        assert!(src.contains(&format!("\"{name}\"")) || src.contains(&format!(".{name}(")),
            "no test mentions {name}");
    }
}

/// `out[i] = in[i] * vol / 100` on 16-bit samples, eight a pass, in a loop written for this test
/// (the shape an audio mixer's volume scaling takes, not any shipped code): 32-bit products
/// from `pmullw` + `pmulhw` interleaved with `punpck*wd`, the sign taken off with `psrad 31`,
/// a divide by 100 of the magnitude with the unsigned magic 0x51eb851f (`pmuludq` on the even
/// lanes and on the odd lanes shifted down, high halves recombined, `psrld 5`), the sign put
/// back, and `packssdw`. The result must be C's truncating `s * vol / 100` for every sample.
#[test]
fn an_sse2_volume_scaling_loop_divides_like_c() {
    const SRC: u32 = DATA + 0x1000;
    const DST: u32 = DATA + 0x2000;
    const N: u32 = 64;
    let mut src: Vec<i16> = vec![i16::MIN, i16::MAX, -1, 1, 0, -100, 100, -99, 99, -32767, 20187, -20187];
    let mut k: u32 = 0x1234_5678;
    while src.len() < N as usize {
        k = k.wrapping_mul(1_103_515_245).wrapping_add(12345);
        src.push((k >> 8) as i16);
    }
    // x / 100 (truncating) of the four signed 32-bit lanes in `x`; clobbers `t` and `u`.
    fn div100(c: &mut CodeAssembler, x: AsmRegisterXmm, t: AsmRegisterXmm, u: AsmRegisterXmm) {
        c.movdqa(t, x).unwrap();
        c.psrad(t, 31).unwrap(); // sign mask
        c.pxor(x, t).unwrap();
        c.psubd(x, t).unwrap(); // magnitude
        c.movdqa(u, x).unwrap();
        c.psrlq(u, 32).unwrap(); // odd lanes into the even slots
        c.pmuludq(x, xmm2).unwrap(); // even lanes times the magic
        c.pmuludq(u, xmm2).unwrap(); // odd lanes times the magic
        c.psrlq(x, 32).unwrap(); // even high halves into lanes 0 and 2
        c.pand(u, xmm3).unwrap(); // odd high halves stay in lanes 1 and 3
        c.por(x, u).unwrap();
        c.psrld(x, 5).unwrap();
        c.pxor(x, t).unwrap();
        c.psubd(x, t).unwrap(); // sign back
    }
    for vol in [100u32, 50, 37, 99, 1, 0] {
        let mut m = machine();
        for (i, s) in src.iter().enumerate() {
            m.mem_mut().write_bytes(SRC + 2 * i as u32, &s.to_le_bytes()).unwrap();
        }
        let mut c = CodeAssembler::new(32).unwrap();
        c.mov(eax, vol * 0x0001_0001).unwrap();
        c.movd(xmm1, eax).unwrap();
        c.pshufd(xmm1, xmm1, 0x00).unwrap(); // the volume in all eight words
        c.mov(eax, 0x51eb_851fu32).unwrap();
        c.movd(xmm2, eax).unwrap();
        c.pshufd(xmm2, xmm2, 0x00).unwrap(); // the magic in all four lanes
        c.pcmpeqd(xmm3, xmm3).unwrap();
        c.psllq(xmm3, 32).unwrap(); // high dword of each qword
        c.mov(esi, SRC).unwrap();
        c.mov(edi, DST).unwrap();
        c.mov(ecx, N / 8).unwrap();
        let mut top = c.create_label();
        c.set_label(&mut top).unwrap();
        c.movdqu(xmm4, xmmword_ptr(esi)).unwrap();
        c.movdqa(xmm5, xmm4).unwrap();
        c.pmullw(xmm5, xmm1).unwrap(); // low words of the products
        c.pmulhw(xmm4, xmm1).unwrap(); // high words
        c.movdqa(xmm6, xmm5).unwrap();
        c.punpcklwd(xmm5, xmm4).unwrap(); // products 0..4
        c.punpckhwd(xmm6, xmm4).unwrap(); // products 4..8
        div100(&mut c, xmm5, xmm7, xmm0);
        div100(&mut c, xmm6, xmm7, xmm0);
        c.packssdw(xmm5, xmm6).unwrap();
        c.movdqu(xmmword_ptr(edi), xmm5).unwrap();
        c.add(esi, 16).unwrap();
        c.add(edi, 16).unwrap();
        c.dec(ecx).unwrap();
        c.jne(top).unwrap();
        c.ret().unwrap();
        let bytes = c.assemble(u64::from(CODE)).unwrap();
        m.mem_mut().write_bytes(CODE, &bytes).unwrap();
        m.call(CODE, &[]).unwrap_or_else(|e| panic!("vol {vol}: {e}"));
        let mut bad = Vec::new();
        for (i, &s) in src.iter().enumerate() {
            let mut b = [0u8; 2];
            m.mem().read_bytes(DST + 2 * i as u32, &mut b).unwrap();
            let got = i16::from_le_bytes(b);
            let want = (i32::from(s) * vol as i32 / 100) as i16;
            if got != want {
                bad.push(format!("[{i}] {s}*{vol}/100: got {got}, want {want}"));
            }
        }
        assert!(bad.is_empty(), "vol {vol}: {} of {N} wrong: {:?}", bad.len(), &bad[..bad.len().min(8)]);
    }
}

/// `out[i] = in[i] * vol / 100` on 16-bit samples, eight a pass, as an optimising compiler
/// emits it for SSE2 (and as the arcade audio mod DLL's volume scaling does it): widen with
/// `punpck*wd` + `psrad 16`, multiply the 32-bit lanes with two `pmuludq` and shuffles, divide
/// by 100 with the magic 0x51eb851f (an unsigned high multiply corrected for negatives, then
/// `psrad 5` plus the sign bit), and `packssdw`. All eight XMM registers are live, the vector
/// count sits on the stack, and the multiplier's odd lanes are reloaded from it every pass.
/// The result must be C's truncating `s * vol / 100` for every sample and volume.
#[test]
fn an_sse2_volume_scaling_loop_as_compiled_for_the_arcade_mod_divides_like_c() {
    const SRC: u32 = DATA + 0x1000;
    const DST: u32 = DATA + 0x2000;
    const MAGIC: u32 = DATA + 0x3000; // 16-byte aligned
    const N: u32 = 64;
    let mut src: Vec<i16> = vec![i16::MIN, i16::MAX, -1, 1, 0, -100, 100, -99, 99, -32767, 20187, -20187];
    let mut k: u32 = 0x1234_5678;
    while src.len() < N as usize {
        k = k.wrapping_mul(1_103_515_245).wrapping_add(12345);
        src.push((k >> 8) as i16);
    }
    for vol in [100u32, 50, 37, 99, 1, 0] {
        let mut m = machine();
        for (i, s) in src.iter().enumerate() {
            m.mem_mut().write_bytes(SRC + 2 * i as u32, &s.to_le_bytes()).unwrap();
        }
        write_v(&mut m, MAGIC, [0x51eb_851f; 4]);
        let mut c = CodeAssembler::new(32).unwrap();
        c.push(ebp).unwrap();
        c.push(ebx).unwrap();
        c.push(esi).unwrap();
        c.push(edi).unwrap();
        c.sub(esp, 0x40).unwrap();
        // Stale garbage in the scratch registers (`punpckhwd xmm5, xmm3` reads xmm5).
        for r in [xmm3, xmm4, xmm5, xmm6, xmm7] {
            c.pcmpeqd(r, r).unwrap();
        }
        c.mov(ebp, vol).unwrap();
        c.mov(ecx, SRC).unwrap();
        c.mov(edi, DST - 0x24).unwrap();
        c.mov(esi, N).unwrap();
        c.movd(xmm0, ebp).unwrap();
        c.pshufd(xmm0, xmm0, 0x00).unwrap();
        c.xor(eax, eax).unwrap();
        c.pshufd(xmm1, xmm0, 0xf5).unwrap();
        c.movdqu(xmmword_ptr(esp + 0x10), xmm1).unwrap();
        c.movdqa(xmm2, xmmword_ptr(MAGIC)).unwrap();
        let mut top = c.create_label();
        c.set_label(&mut top).unwrap();
        c.movdqu(xmm3, xmmword_ptr(ecx + eax * 2)).unwrap();
        c.punpckhwd(xmm5, xmm3).unwrap();
        c.psrad(xmm5, 0x10).unwrap();
        c.punpcklwd(xmm3, xmm3).unwrap();
        c.psrad(xmm3, 0x10).unwrap();
        c.movdqa(xmm4, xmm0).unwrap();
        c.pmuludq(xmm4, xmm3).unwrap();
        c.pshufd(xmm4, xmm4, 0xe8).unwrap();
        c.pshufd(xmm3, xmm3, 0xf5).unwrap();
        c.movdqu(xmm1, xmmword_ptr(esp + 0x10)).unwrap();
        c.pmuludq(xmm3, xmm1).unwrap();
        c.pshufd(xmm6, xmm3, 0xe8).unwrap();
        c.punpckldq(xmm4, xmm6).unwrap();
        c.movdqa(xmm6, xmm0).unwrap();
        c.pmuludq(xmm6, xmm5).unwrap();
        c.pshufd(xmm6, xmm6, 0xe8).unwrap();
        c.pshufd(xmm7, xmm5, 0xf5).unwrap();
        c.pmuludq(xmm7, xmm1).unwrap();
        c.pshufd(xmm5, xmm7, 0xe8).unwrap();
        c.punpckldq(xmm6, xmm5).unwrap();
        c.pxor(xmm1, xmm1).unwrap();
        c.pcmpgtd(xmm1, xmm6).unwrap();
        c.pand(xmm1, xmm2).unwrap();
        c.pmuludq(xmm6, xmm2).unwrap();
        c.pshufd(xmm5, xmm6, 0xed).unwrap();
        c.pshufd(xmm6, xmm7, 0xa0).unwrap();
        c.pmuludq(xmm6, xmm2).unwrap();
        c.pshufd(xmm6, xmm6, 0xed).unwrap();
        c.punpckldq(xmm5, xmm6).unwrap();
        c.psubd(xmm5, xmm1).unwrap();
        c.movdqa(xmm1, xmm5).unwrap();
        c.psrld(xmm1, 0x1f).unwrap();
        c.psrad(xmm5, 0x05).unwrap();
        c.paddd(xmm5, xmm1).unwrap();
        c.pxor(xmm1, xmm1).unwrap();
        c.pcmpgtd(xmm1, xmm4).unwrap();
        c.pand(xmm1, xmm2).unwrap();
        c.pmuludq(xmm4, xmm2).unwrap();
        c.pshufd(xmm4, xmm4, 0xed).unwrap();
        c.pshufd(xmm3, xmm3, 0xa0).unwrap();
        c.pmuludq(xmm3, xmm2).unwrap();
        c.pshufd(xmm3, xmm3, 0xed).unwrap();
        c.punpckldq(xmm4, xmm3).unwrap();
        c.psubd(xmm4, xmm1).unwrap();
        c.movdqa(xmm1, xmm4).unwrap();
        c.psrld(xmm1, 0x1f).unwrap();
        c.psrad(xmm4, 0x05).unwrap();
        c.paddd(xmm4, xmm1).unwrap();
        c.packssdw(xmm4, xmm5).unwrap();
        c.movdqu(xmmword_ptr(edi + eax * 2 + 0x24), xmm4).unwrap();
        c.add(eax, 8).unwrap();
        c.cmp(esi, eax).unwrap();
        c.jne(top).unwrap();
        c.add(esp, 0x40).unwrap();
        c.pop(edi).unwrap();
        c.pop(esi).unwrap();
        c.pop(ebx).unwrap();
        c.pop(ebp).unwrap();
        c.ret().unwrap();
        let bytes = c.assemble(u64::from(CODE)).unwrap();
        m.mem_mut().write_bytes(CODE, &bytes).unwrap();
        m.call(CODE, &[]).unwrap_or_else(|e| panic!("vol {vol}: {e}"));
        let mut bad = Vec::new();
        for (i, &s) in src.iter().enumerate() {
            let mut b = [0u8; 2];
            m.mem().read_bytes(DST + 2 * i as u32, &mut b).unwrap();
            let got = i16::from_le_bytes(b);
            let want = (i32::from(s) * vol as i32 / 100) as i16;
            if got != want {
                bad.push(format!("[{i}] {s}*{vol}/100: got {got}, want {want}"));
            }
        }
        assert!(bad.is_empty(), "vol {vol}: {} of {N} wrong: {:?}", bad.len(), &bad[..bad.len().min(8)]);
    }
}
