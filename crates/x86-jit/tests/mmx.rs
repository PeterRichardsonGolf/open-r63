//! MMX integer instructions (and the Pentium III's SSE integer extensions on MMX registers)
//! against this host's own hardware: each runs translated and natively on the same inputs and
//! every result bit must agree.
#![cfg(target_arch = "x86_64")]

use std::arch::asm;

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::Machine;

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA;
const B: u32 = DATA + 8;
const OUT: u32 = DATA + 16;
const GPR_OUT: u32 = DATA + 24;

fn machine() -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    Machine::new(mem).unwrap()
}

/// Translated: mm0 = a, mm1 = b, eax = low 32 bits of b; runs `op`; returns mm0 and eax.
fn guest(
    a: u64,
    b: u64,
    op: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>,
) -> (u64, u32) {
    let mut m = machine();
    m.mem_mut().write_bytes(A, &a.to_le_bytes()).unwrap();
    m.mem_mut().write_bytes(B, &b.to_le_bytes()).unwrap();
    let mut c = CodeAssembler::new(32).unwrap();
    c.movq(mm0, qword_ptr(A)).unwrap();
    c.movq(mm1, qword_ptr(B)).unwrap();
    c.mov(eax, dword_ptr(B)).unwrap();
    op(&mut c).unwrap();
    c.movq(qword_ptr(OUT), mm0).unwrap();
    c.mov(dword_ptr(GPR_OUT), eax).unwrap();
    c.emms().unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    let mut out = [0u8; 8];
    m.mem().read_bytes(OUT, &mut out).unwrap();
    (u64::from_le_bytes(out), m.mem().read_u32(GPR_OUT).unwrap())
}

/// Native: the same sequence on this CPU.
macro_rules! native {
    ($ins:literal, $a:expr, $b:expr) => {{
        let (a, b): (u64, u64) = ($a, $b);
        let mut out = 0u64;
        let mut ax32: u32 = b as u32;
        unsafe {
            asm!(
                "movq mm0, [{a}]",
                "movq mm1, [{b}]",
                $ins,
                "movq [{o}], mm0",
                "emms",
                a = in(reg) &a,
                b = in(reg) &b,
                o = in(reg) &mut out,
                inout("eax") ax32,
                out("mm0") _,
                out("mm1") _,
            );
        }
        (out, ax32)
    }};
}

fn inputs() -> Vec<u64> {
    vec![
        0,
        u64::MAX,
        1,
        0x7FFF_7FFF_7FFF_7FFF,
        0x8000_8000_8000_8000,
        0x7F7F_8080_00FF_FF00,
        0x0123_4567_89AB_CDEF,
        0xFEDC_BA98_7654_3210,
        0x7FFF_FFFF_8000_0000,
        0x0000_FFFF_0001_8001,
        0x00FF_0080_FF7F_0101,
        0x8000_0000_0000_0001,
    ]
}

/// Shift counts in a register or memory: in range, at the limits, and past them.
fn counts() -> Vec<u64> {
    vec![0, 1, 7, 8, 15, 16, 31, 32, 63, 64, 255, 1 << 32, u64::MAX]
}

macro_rules! binary {
    ($($ins:literal => $f:expr;)*) => {{
        let mut n = 0;
        for a in inputs() {
            for b in inputs() {
                $(
                    let want = native!($ins, a, b).0;
                    let got = guest(a, b, $f).0;
                    assert_eq!(got, want, "{} a={a:#018x} b={b:#018x}", $ins);
                    n += 1;
                )*
            }
        }
        n
    }};
}

#[test]
fn arithmetic_matches_hardware() {
    let n = binary! {
        "paddb mm0, mm1" => |c| c.paddb(mm0, mm1);
        "paddw mm0, mm1" => |c| c.paddw(mm0, mm1);
        "paddd mm0, mm1" => |c| c.paddd(mm0, mm1);
        "paddsb mm0, mm1" => |c| c.paddsb(mm0, mm1);
        "paddsw mm0, mm1" => |c| c.paddsw(mm0, mm1);
        "paddusb mm0, mm1" => |c| c.paddusb(mm0, mm1);
        "paddusw mm0, mm1" => |c| c.paddusw(mm0, mm1);
        "psubb mm0, mm1" => |c| c.psubb(mm0, mm1);
        "psubw mm0, mm1" => |c| c.psubw(mm0, mm1);
        "psubd mm0, mm1" => |c| c.psubd(mm0, mm1);
        "psubsb mm0, mm1" => |c| c.psubsb(mm0, mm1);
        "psubsw mm0, mm1" => |c| c.psubsw(mm0, mm1);
        "psubusb mm0, mm1" => |c| c.psubusb(mm0, mm1);
        "psubusw mm0, mm1" => |c| c.psubusw(mm0, mm1);
        "pmullw mm0, mm1" => |c| c.pmullw(mm0, mm1);
        "pmulhw mm0, mm1" => |c| c.pmulhw(mm0, mm1);
        "pmulhuw mm0, mm1" => |c| c.pmulhuw(mm0, mm1);
        "pmaddwd mm0, mm1" => |c| c.pmaddwd(mm0, mm1);
        "pavgb mm0, mm1" => |c| c.pavgb(mm0, mm1);
        "pavgw mm0, mm1" => |c| c.pavgw(mm0, mm1);
        "pminsw mm0, mm1" => |c| c.pminsw(mm0, mm1);
        "pmaxsw mm0, mm1" => |c| c.pmaxsw(mm0, mm1);
        "pminub mm0, mm1" => |c| c.pminub(mm0, mm1);
        "pmaxub mm0, mm1" => |c| c.pmaxub(mm0, mm1);
        "psadbw mm0, mm1" => |c| c.psadbw(mm0, mm1);
    };
    assert!(n > 0);
}

#[test]
fn logic_compares_packs_and_unpacks_match_hardware() {
    binary! {
        "pand mm0, mm1" => |c| c.pand(mm0, mm1);
        "pandn mm0, mm1" => |c| c.pandn(mm0, mm1);
        "por mm0, mm1" => |c| c.por(mm0, mm1);
        "pxor mm0, mm1" => |c| c.pxor(mm0, mm1);
        "pcmpeqb mm0, mm1" => |c| c.pcmpeqb(mm0, mm1);
        "pcmpeqw mm0, mm1" => |c| c.pcmpeqw(mm0, mm1);
        "pcmpeqd mm0, mm1" => |c| c.pcmpeqd(mm0, mm1);
        "pcmpgtb mm0, mm1" => |c| c.pcmpgtb(mm0, mm1);
        "pcmpgtw mm0, mm1" => |c| c.pcmpgtw(mm0, mm1);
        "pcmpgtd mm0, mm1" => |c| c.pcmpgtd(mm0, mm1);
        "packsswb mm0, mm1" => |c| c.packsswb(mm0, mm1);
        "packssdw mm0, mm1" => |c| c.packssdw(mm0, mm1);
        "packuswb mm0, mm1" => |c| c.packuswb(mm0, mm1);
        "punpcklbw mm0, mm1" => |c| c.punpcklbw(mm0, mm1);
        "punpcklwd mm0, mm1" => |c| c.punpcklwd(mm0, mm1);
        "punpckldq mm0, mm1" => |c| c.punpckldq(mm0, mm1);
        "punpckhbw mm0, mm1" => |c| c.punpckhbw(mm0, mm1);
        "punpckhwd mm0, mm1" => |c| c.punpckhwd(mm0, mm1);
        "punpckhdq mm0, mm1" => |c| c.punpckhdq(mm0, mm1);
    };
}

#[test]
fn shifts_by_register_memory_and_immediate_match_hardware() {
    macro_rules! by_count {
        ($($ins:literal, $mem:literal, $imm:literal, $imm40:literal => $f:ident;)*) => {
            for a in inputs() {
                for b in counts() {
                    $(
                        assert_eq!(guest(a, b, |c| c.$f(mm0, mm1)).0, native!($ins, a, b).0,
                            "{} a={a:#x} count={b:#x}", $ins);
                        assert_eq!(guest(a, b, |c| c.$f(mm0, qword_ptr(B))).0, native!($ins, a, b).0,
                            "{} (memory) a={a:#x} count={b:#x}", $mem);
                    )*
                }
                $(
                    assert_eq!(guest(a, 0, |c| c.$f(mm0, 4)).0, native!($imm, a, 0).0, "{}", $imm);
                    assert_eq!(guest(a, 0, |c| c.$f(mm0, 40)).0, native!($imm40, a, 0).0,
                        "{} past the width", $imm);
                )*
            }
        };
    }
    by_count! {
        "psllw mm0, mm1", "psllw mm0, [b]", "psllw mm0, 4", "psllw mm0, 40" => psllw;
        "pslld mm0, mm1", "pslld mm0, [b]", "pslld mm0, 4", "pslld mm0, 40" => pslld;
        "psllq mm0, mm1", "psllq mm0, [b]", "psllq mm0, 4", "psllq mm0, 40" => psllq;
        "psrlw mm0, mm1", "psrlw mm0, [b]", "psrlw mm0, 4", "psrlw mm0, 40" => psrlw;
        "psrld mm0, mm1", "psrld mm0, [b]", "psrld mm0, 4", "psrld mm0, 40" => psrld;
        "psrlq mm0, mm1", "psrlq mm0, [b]", "psrlq mm0, 4", "psrlq mm0, 40" => psrlq;
        "psraw mm0, mm1", "psraw mm0, [b]", "psraw mm0, 4", "psraw mm0, 40" => psraw;
        "psrad mm0, mm1", "psrad mm0, [b]", "psrad mm0, 4", "psrad mm0, 40" => psrad;
    }
}

#[test]
fn word_shuffles_inserts_extracts_and_masks_match_hardware() {
    for a in inputs() {
        for b in inputs() {
            for imm in [0x00u32, 0x1B, 0xE4, 0x4E, 0xFF] {
                let got = guest(a, b, |c| c.pshufw(mm0, mm1, imm)).0;
                let want = match imm {
                    0x00 => native!("pshufw mm0, mm1, 0x00", a, b).0,
                    0x1B => native!("pshufw mm0, mm1, 0x1B", a, b).0,
                    0xE4 => native!("pshufw mm0, mm1, 0xE4", a, b).0,
                    0x4E => native!("pshufw mm0, mm1, 0x4E", a, b).0,
                    _ => native!("pshufw mm0, mm1, 0xFF", a, b).0,
                };
                assert_eq!(got, want, "pshufw {imm:#x} b={b:#x}");
            }
            assert_eq!(
                guest(a, b, |c| c.pinsrw(mm0, eax, 2)).0,
                native!("pinsrw mm0, eax, 2", a, b).0,
                "pinsrw"
            );
            assert_eq!(
                guest(a, b, |c| c.pextrw(eax, mm0, 3)).1,
                native!("pextrw eax, mm0, 3", a, b).1,
                "pextrw"
            );
            assert_eq!(
                guest(a, b, |c| c.pmovmskb(eax, mm0)).1,
                native!("pmovmskb eax, mm0", a, b).1,
                "pmovmskb"
            );
            assert_eq!(
                guest(a, b, |c| c.paddw(mm0, qword_ptr(B))).0,
                native!("paddw mm0, mm1", a, b).0,
                "memory source"
            );
        }
    }
}
