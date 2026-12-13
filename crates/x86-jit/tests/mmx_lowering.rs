//! The MMX integer lowering (inline IR and the pure-value helpers) against the reference
//! semantics (`x86_jit::mmx_reference`, what the legacy `Cpu` helper runs), on edge values and
//! random operands; and the legacy path (`RS3_MMX_LEGACY=1`) against the same reference.
//! Every result bit must agree, saturation included.

use guest_mem::{GuestMemory, Prot};
use iced_x86::Mnemonic;
use iced_x86::code_asm::*;
use x86_jit::{Machine, mmx_int_ops, mmx_reference};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const A: u32 = DATA;
const B: u32 = DATA + 8;
const OUT: u32 = DATA + 16;
const GPR_OUT: u32 = DATA + 24;
/// What `edx` holds across the instruction: a register the block writes, kept in a host
/// register across a pure helper call and flushed around a `Cpu` one.
const SENTINEL: u32 = 0x1234_5678;

type Body = Box<dyn Fn(&mut CodeAssembler) -> Result<(), IcedError>>;

/// A machine whose code loads `dst` = [A], `src` = [B] (unless the same), `ecx` = low half of
/// [B] and `edx` = [`SENTINEL`], runs `body`, and stores `dst`, `ecx` and `edx`.
fn rig(legacy: bool, dst: AsmRegisterMm, src: AsmRegisterMm, body: &Body) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_mmx_legacy(legacy);
    let mut c = CodeAssembler::new(32).unwrap();
    c.movq(dst, qword_ptr(A)).unwrap();
    if src != dst {
        c.movq(src, qword_ptr(B)).unwrap();
    }
    c.mov(ecx, dword_ptr(B)).unwrap();
    c.mov(edx, SENTINEL).unwrap();
    body(&mut c).unwrap();
    c.movq(qword_ptr(OUT), dst).unwrap();
    c.mov(dword_ptr(GPR_OUT), ecx).unwrap();
    c.mov(dword_ptr(GPR_OUT + 4), edx).unwrap();
    c.emms().unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
    m
}

/// Runs the rig on `a`, `b`: (`dst`, `ecx`, `edx`) after.
fn run(m: &mut Machine, a: u64, b: u64) -> (u64, u32, u32) {
    m.mem_mut().write_bytes(A, &a.to_le_bytes()).unwrap();
    m.mem_mut().write_bytes(B, &b.to_le_bytes()).unwrap();
    m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
    let mut out = [0u8; 8];
    m.mem().read_bytes(OUT, &mut out).unwrap();
    (
        u64::from_le_bytes(out),
        m.mem().read_u32(GPR_OUT).unwrap(),
        m.mem().read_u32(GPR_OUT + 4).unwrap(),
    )
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value whose bytes are mostly lane-edge bytes (0, 1, 0x7F, 0x80, 0xFE, 0xFF), so that
    /// 8-, 16- and 32-bit lanes hit their saturation and sign boundaries.
    fn edgy(&mut self) -> u64 {
        const BYTES: [u8; 8] = [0x00, 0x01, 0x7F, 0x80, 0xFE, 0xFF, 0x00, 0xFF];
        let r = self.next();
        (0..8).fold(0, |v, k| {
            let pick = (r >> (8 * k)) as u8;
            let byte = if pick & 0x80 != 0 {
                pick
            } else {
                BYTES[usize::from(pick & 7)]
            };
            v | (u64::from(byte) << (8 * k))
        })
    }
}

fn edges() -> Vec<u64> {
    vec![
        0,
        u64::MAX,
        1,
        0x7F7F_7F7F_7F7F_7F7F,
        0x8080_8080_8080_8080,
        0x7FFF_7FFF_7FFF_7FFF,
        0x8000_8000_8000_8000,
        0x7FFF_FFFF_7FFF_FFFF,
        0x8000_0000_8000_0000,
        0x7FFF_FFFF_FFFF_FFFF,
        0x8000_0000_0000_0000,
        0xFF00_FF00_FF00_FF00,
        0x00FF_00FF_00FF_00FF,
        0xFFFF_0000_FFFF_0000,
        0x0001_0001_0001_0001,
        0xFFFE_FFFE_FFFE_FFFE,
        0x0123_4567_89AB_CDEF,
    ]
}

/// Edge pairs, then random and lane-edge pairs.
fn pairs(seed: u64) -> Vec<(u64, u64)> {
    let e = edges();
    let mut v: Vec<_> = e
        .iter()
        .flat_map(|&a| e.iter().map(move |&b| (a, b)))
        .collect();
    let mut r = Rng(seed | 1);
    for k in 0..1500 {
        let (a, b) = if k % 2 == 0 {
            (r.next(), r.next())
        } else {
            (r.edgy(), r.edgy())
        };
        v.push((a, b));
    }
    v
}

/// Shift counts: in range, at the limits, past them, and with high bits set.
fn counts(seed: u64) -> Vec<u64> {
    let mut v: Vec<u64> = (0..=17).collect();
    v.extend([
        31,
        32,
        33,
        63,
        64,
        65,
        127,
        255,
        256,
        1 << 32,
        (1 << 32) | 3,
        1 << 63,
        u64::MAX,
    ]);
    let mut r = Rng(seed | 1);
    v.extend((0..40).map(|_| r.next() & 0x7F));
    v.extend((0..8).map(|_| r.next()));
    v
}

fn check(
    what: &str,
    dst: AsmRegisterMm,
    src: AsmRegisterMm,
    body: Body,
    cases: &[(u64, u64)],
    want: impl Fn(u64, u64) -> (u64, u32),
) -> usize {
    for legacy in [false, true] {
        let mut m = rig(legacy, dst, src, &body);
        for &(a, b) in cases {
            let (got, gecx, gedx) = run(&mut m, a, b);
            let (wmm, wecx) = want(a, b);
            let path = if legacy { "legacy" } else { "lowered" };
            assert_eq!(got, wmm, "{what} ({path}) a={a:#018x} b={b:#018x}");
            assert_eq!(gecx, wecx, "{what} ({path}) ecx a={a:#018x} b={b:#018x}");
            assert_eq!(gedx, SENTINEL, "{what} ({path}) edx a={a:#018x} b={b:#018x}");
        }
    }
    cases.len() * 2
}

type RegFn = fn(&mut CodeAssembler, AsmRegisterMm, AsmRegisterMm) -> Result<(), IcedError>;
type MemFn = fn(&mut CodeAssembler, AsmRegisterMm, AsmMemoryOperand) -> Result<(), IcedError>;
type ImmFn = fn(&mut CodeAssembler, AsmRegisterMm, i32) -> Result<(), IcedError>;

macro_rules! two_operand {
    ($($m:ident => $f:ident),* $(,)?) => {
        vec![$((
            Mnemonic::$m,
            (|c: &mut CodeAssembler, d: AsmRegisterMm, s: AsmRegisterMm| c.$f(d, s)) as RegFn,
            (|c: &mut CodeAssembler, d: AsmRegisterMm, s: AsmMemoryOperand| c.$f(d, s)) as MemFn,
        )),*]
    };
}

macro_rules! shifts {
    ($($m:ident => $f:ident),* $(,)?) => {
        vec![$((
            Mnemonic::$m,
            (|c: &mut CodeAssembler, d: AsmRegisterMm, s: AsmRegisterMm| c.$f(d, s)) as RegFn,
            (|c: &mut CodeAssembler, d: AsmRegisterMm, s: AsmMemoryOperand| c.$f(d, s)) as MemFn,
            (|c: &mut CodeAssembler, d: AsmRegisterMm, n: i32| c.$f(d, n)) as ImmFn,
        )),*]
    };
}

fn binary_ops() -> Vec<(Mnemonic, RegFn, MemFn)> {
    two_operand! {
        Paddb => paddb, Paddw => paddw, Paddd => paddd, Paddq => paddq,
        Paddsb => paddsb, Paddsw => paddsw, Paddusb => paddusb, Paddusw => paddusw,
        Psubb => psubb, Psubw => psubw, Psubd => psubd, Psubq => psubq,
        Psubsb => psubsb, Psubsw => psubsw, Psubusb => psubusb, Psubusw => psubusw,
        Pmullw => pmullw, Pmulhw => pmulhw, Pmulhuw => pmulhuw, Pmaddwd => pmaddwd,
        Pmuludq => pmuludq,
        Pand => pand, Pandn => pandn, Por => por, Pxor => pxor,
        Pcmpeqb => pcmpeqb, Pcmpeqw => pcmpeqw, Pcmpeqd => pcmpeqd,
        Pcmpgtb => pcmpgtb, Pcmpgtw => pcmpgtw, Pcmpgtd => pcmpgtd,
        Packsswb => packsswb, Packssdw => packssdw, Packuswb => packuswb,
        Punpcklbw => punpcklbw, Punpcklwd => punpcklwd, Punpckldq => punpckldq,
        Punpckhbw => punpckhbw, Punpckhwd => punpckhwd, Punpckhdq => punpckhdq,
        Pavgb => pavgb, Pavgw => pavgw, Pminsw => pminsw, Pmaxsw => pmaxsw,
        Pminub => pminub, Pmaxub => pmaxub, Psadbw => psadbw,
    }
}

fn shift_ops() -> Vec<(Mnemonic, RegFn, MemFn, ImmFn)> {
    shifts! {
        Psllw => psllw, Pslld => pslld, Psllq => psllq,
        Psrlw => psrlw, Psrld => psrld, Psrlq => psrlq,
        Psraw => psraw, Psrad => psrad,
    }
}

/// Shuffles, inserts, extracts and masks, checked in their own tests.
const OTHERS: [Mnemonic; 4] = [
    Mnemonic::Pshufw,
    Mnemonic::Pinsrw,
    Mnemonic::Pextrw,
    Mnemonic::Pmovmskb,
];

#[test]
fn every_supported_mnemonic_is_covered() {
    let mut tested: Vec<Mnemonic> = binary_ops().iter().map(|o| o.0).collect();
    tested.extend(shift_ops().iter().map(|o| o.0));
    tested.extend(OTHERS);
    let mut tested: Vec<_> = tested.into_iter().map(|m| m as u32).collect();
    tested.sort_unstable();
    let mut listed: Vec<_> = mmx_int_ops().iter().map(|&m| m as u32).collect();
    listed.sort_unstable();
    assert_eq!(tested, listed, "the tests and the lifter's list of MMX ops differ");
}

#[test]
fn two_operand_ops_match_the_reference() {
    let mut n = 0;
    for (k, (m, reg, mem)) in binary_ops().into_iter().enumerate() {
        let cases = pairs(0x5EED_0000 + k as u64);
        let r = move |a, b| (mmx_reference(m, a, b, 0), b as u32);
        n += check(
            &format!("{m:?} mm2, mm5"),
            mm2,
            mm5,
            Box::new(move |c| reg(c, mm2, mm5)),
            &cases,
            r,
        );
        n += check(
            &format!("{m:?} mm7, mm0"),
            mm7,
            mm0,
            Box::new(move |c| reg(c, mm7, mm0)),
            &cases[..300],
            r,
        );
        n += check(
            &format!("{m:?} mm2, [b]"),
            mm2,
            mm5,
            Box::new(move |c| mem(c, mm2, qword_ptr(B))),
            &cases,
            r,
        );
        n += check(
            &format!("{m:?} mm3, mm3"),
            mm3,
            mm3,
            Box::new(move |c| reg(c, mm3, mm3)),
            &cases[..300],
            move |a, b| (mmx_reference(m, a, a, 0), b as u32),
        );
    }
    assert!(n > 100_000, "{n} cases");
}

#[test]
fn shifts_match_the_reference() {
    for (k, (m, reg, mem, imm)) in shift_ops().into_iter().enumerate() {
        let mut r = Rng(0xC0DE_0000 + k as u64);
        let cases: Vec<(u64, u64)> = edges()
            .into_iter()
            .chain((0..60).map(|j| if j % 2 == 0 { r.next() } else { r.edgy() }))
            .flat_map(|a| counts(a).into_iter().map(move |b| (a, b)))
            .collect();
        let want = move |a, b| (mmx_reference(m, a, b, 0), b as u32);
        check(
            &format!("{m:?} mm2, mm5"),
            mm2,
            mm5,
            Box::new(move |c| reg(c, mm2, mm5)),
            &cases,
            want,
        );
        check(
            &format!("{m:?} mm2, [b]"),
            mm2,
            mm5,
            Box::new(move |c| mem(c, mm2, qword_ptr(B))),
            &cases,
            want,
        );
        let values: Vec<(u64, u64)> = edges()
            .into_iter()
            .chain((0..200).map(|j| if j % 2 == 0 { r.next() } else { r.edgy() }))
            .map(|a| (a, 0))
            .collect();
        for n in (0..=17).chain([31, 32, 33, 40, 63, 64, 65, 127, 128, 255]) {
            check(
                &format!("{m:?} mm2, {n}"),
                mm2,
                mm5,
                Box::new(move |c| imm(c, mm2, n)),
                &values,
                move |a, b| (mmx_reference(m, a, n as u64, n as u8), b as u32),
            );
        }
    }
}

#[test]
fn shuffles_inserts_extracts_and_masks_match_the_reference() {
    let cases = pairs(0xFACE);
    for imm in [0x00u32, 0x1B, 0xE4, 0x4E, 0xFF, 0x93, 0x39, 0x72] {
        let m = Mnemonic::Pshufw;
        let want = move |a, b| (mmx_reference(m, a, b, imm as u8), b as u32);
        check(
            &format!("pshufw mm2, mm5, {imm:#x}"),
            mm2,
            mm5,
            Box::new(move |c| c.pshufw(mm2, mm5, imm)),
            &cases[..600],
            want,
        );
        check(
            &format!("pshufw mm2, [b], {imm:#x}"),
            mm2,
            mm5,
            Box::new(move |c| c.pshufw(mm2, qword_ptr(B), imm)),
            &cases[..600],
            want,
        );
        check(
            &format!("pshufw mm2, mm2, {imm:#x}"),
            mm2,
            mm2,
            Box::new(move |c| c.pshufw(mm2, mm2, imm)),
            &cases[..300],
            move |a, b| (mmx_reference(m, a, a, imm as u8), b as u32),
        );
    }
    for imm in 0..8u32 {
        let m = Mnemonic::Pinsrw;
        check(
            &format!("pinsrw mm2, ecx, {imm}"),
            mm2,
            mm5,
            Box::new(move |c| c.pinsrw(mm2, ecx, imm)),
            &cases[..600],
            move |a, b| (mmx_reference(m, a, u64::from(b as u32), imm as u8), b as u32),
        );
        check(
            &format!("pinsrw mm2, [b], {imm}"),
            mm2,
            mm5,
            Box::new(move |c| c.pinsrw(mm2, word_ptr(B), imm)),
            &cases[..600],
            move |a, b| (mmx_reference(m, a, b & 0xFFFF, imm as u8), b as u32),
        );
        let m = Mnemonic::Pextrw;
        check(
            &format!("pextrw ecx, mm2, {imm}"),
            mm2,
            mm5,
            Box::new(move |c| c.pextrw(ecx, mm2, imm)),
            &cases[..600],
            move |a, b| (a, mmx_reference(m, u64::from(b as u32), a, imm as u8) as u32),
        );
    }
    let m = Mnemonic::Pmovmskb;
    check(
        "pmovmskb ecx, mm2",
        mm2,
        mm5,
        Box::new(|c| c.pmovmskb(ecx, mm2)),
        &cases,
        move |a, b| (a, mmx_reference(m, u64::from(b as u32), a, 0) as u32),
    );
}

const SAMPLES: u32 = DATA + 0x100;
const COEF: u32 = DATA + 0x80;
const MASK: u32 = DATA + 0x88;
const PCM: u32 = DATA + 0x400;
const ITERS: u32 = 16;

/// A decoder-shaped loop (unpack, `pmaddwd`, arithmetic shifts, packs, saturating adds, logic,
/// `pmulhw`, `pcmpgtw`) interleaved with GPR work that stays live across the MMX ops.
fn kernel(c: &mut CodeAssembler) -> Result<(), IcedError> {
    let mut top = c.create_label();
    c.mov(esi, SAMPLES)?;
    c.mov(edi, PCM)?;
    c.mov(ecx, ITERS)?;
    c.mov(ebx, 0x1357_9BDF)?;
    c.movq(mm6, qword_ptr(COEF))?;
    c.set_label(&mut top)?;
    c.movq(mm0, qword_ptr(esi))?;
    c.movq(mm1, mm0)?;
    c.punpcklwd(mm0, mm0)?;
    c.punpckhwd(mm1, mm1)?;
    c.pmaddwd(mm0, mm6)?;
    c.add(ebx, ecx)?;
    c.pmaddwd(mm1, qword_ptr(COEF))?;
    c.psrad(mm0, 3)?;
    c.psrad(mm1, 2)?;
    c.packssdw(mm0, mm1)?;
    c.paddsw(mm0, qword_ptr(esi + 8))?;
    c.movq(mm2, mm0)?;
    c.psllq(mm2, 3)?;
    c.pxor(mm2, mm0)?;
    c.pand(mm2, qword_ptr(MASK))?;
    c.rol(ebx, 5)?;
    c.por(mm2, mm1)?;
    c.psubw(mm2, mm0)?;
    c.pmulhw(mm2, mm6)?;
    c.paddw(mm2, mm0)?;
    c.movq(mm3, mm2)?;
    c.pcmpgtw(mm3, mm0)?;
    c.psubusw(mm3, mm2)?;
    c.movq(mm4, mm2)?;
    c.packuswb(mm4, mm3)?;
    c.punpckhbw(mm4, mm0)?;
    c.psrlw(mm4, 1)?;
    c.paddd(mm4, mm2)?;
    c.movq(qword_ptr(edi), mm2)?;
    c.movq(qword_ptr(edi + 8), mm4)?;
    c.xor(ebx, edi)?;
    c.add(esi, 8)?;
    c.add(edi, 16)?;
    c.dec(ecx)?;
    c.jnz(top)?;
    c.mov(dword_ptr(GPR_OUT), ebx)?;
    c.emms()?;
    c.ret()?;
    Ok(())
}

/// The same loop in Rust on the reference semantics: the PCM bytes and the final `ebx`.
fn kernel_reference(samples: &[u64], coef: u64, mask: u64) -> (Vec<u64>, u32) {
    use Mnemonic as M;
    let f = |m, d, s| mmx_reference(m, d, s, 0);
    let mut out = Vec::new();
    let mut acc: u32 = 0x1357_9BDF;
    let mut dst = PCM;
    for k in 0..ITERS as usize {
        let left = ITERS - k as u32;
        let s = samples[k];
        let v0 = f(M::Punpcklwd, s, s);
        let v1 = f(M::Punpckhwd, s, s);
        let v0 = f(M::Pmaddwd, v0, coef);
        acc = acc.wrapping_add(left);
        let v1 = f(M::Pmaddwd, v1, coef);
        let v0 = f(M::Psrad, v0, 3);
        let v1 = f(M::Psrad, v1, 2);
        let v0 = f(M::Packssdw, v0, v1);
        let v0 = f(M::Paddsw, v0, samples[k + 1]);
        let v2 = f(M::Psllq, v0, 3);
        let v2 = f(M::Pxor, v2, v0);
        let v2 = f(M::Pand, v2, mask);
        acc = acc.rotate_left(5);
        let v2 = f(M::Por, v2, v1);
        let v2 = f(M::Psubw, v2, v0);
        let v2 = f(M::Pmulhw, v2, coef);
        let v2 = f(M::Paddw, v2, v0);
        let v3 = f(M::Pcmpgtw, v2, v0);
        let v3 = f(M::Psubusw, v3, v2);
        let v4 = f(M::Packuswb, v2, v3);
        let v4 = f(M::Punpckhbw, v4, v0);
        let v4 = f(M::Psrlw, v4, 1);
        let v4 = f(M::Paddd, v4, v2);
        out.extend([v2, v4]);
        acc ^= dst;
        dst += 16;
    }
    (out, acc)
}

#[test]
fn decoder_shaped_kernel_matches_the_reference_on_both_paths() {
    let mut r = Rng(0xADC0_0001);
    for round in 0..20 {
        let samples: Vec<u64> = (0..=ITERS)
            .map(|_| if round % 2 == 0 { r.next() } else { r.edgy() })
            .collect();
        let coef = if round == 0 { 0x7FFF_8000_7FFF_8000 } else { r.next() };
        let mask = r.next();
        let want = kernel_reference(&samples, coef, mask);
        for legacy in [false, true] {
            let mut mem = GuestMemory::new().unwrap();
            mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
            mem.map(DATA, 0x1_0000, Prot::RW).unwrap();
            let mut m = Machine::new(mem).unwrap();
            m.set_mmx_legacy(legacy);
            let mut c = CodeAssembler::new(32).unwrap();
            kernel(&mut c).unwrap();
            let bytes = c.assemble(u64::from(CODE)).unwrap();
            m.mem_mut().write_bytes(CODE, &bytes).unwrap();
            for (k, s) in samples.iter().enumerate() {
                m.mem_mut()
                    .write_bytes(SAMPLES + 8 * k as u32, &s.to_le_bytes())
                    .unwrap();
            }
            m.mem_mut().write_bytes(COEF, &coef.to_le_bytes()).unwrap();
            m.mem_mut().write_bytes(MASK, &mask.to_le_bytes()).unwrap();
            m.call(CODE, &[]).unwrap_or_else(|e| panic!("{e}"));
            let mut got = Vec::new();
            for k in 0..2 * ITERS {
                let mut b = [0u8; 8];
                m.mem().read_bytes(PCM + 8 * k, &mut b).unwrap();
                got.push(u64::from_le_bytes(b));
            }
            let path = if legacy { "legacy" } else { "lowered" };
            assert_eq!(got, want.0, "round {round} ({path}) PCM");
            assert_eq!(m.mem().read_u32(GPR_OUT).unwrap(), want.1, "round {round} ({path}) ebx");
        }
    }
}
