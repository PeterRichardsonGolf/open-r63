//! x87 code specialised for the control word 0x027F (`RS3_X87_SPEC`): 53-bit precision, round to
//! nearest, exceptions masked, the word the game runs under. A translation checks the control
//! word once where it is entered and leaves for a generic translation of that address when it is
//! another one; inside, arithmetic is the plain f64 operation. Every result, store, TOP and tag
//! must equal the generic path's, which is itself checked against the host's FPU.

use guest_mem::{GuestMemory, Prot};
use iced_x86::code_asm::*;
use x86_jit::{ExecError, Machine, X87Spec, X87State};

const CODE: u32 = 0x0040_0000;
/// Each random sequence gets its own code at `CODE + k * SEQ_CODE`.
const SEQ_CODE: u32 = 0x800;
const SEQS: u32 = 400;
const DATA: u32 = 0x0080_0000;
const DATA_LEN: u32 = 0x1000;
// Inputs: 32 f32, 32 f64, 16 i16, 16 i32, 16 i64; control words; outputs (8 bytes per store).
const F32S: u32 = 0x000;
const F64S: u32 = 0x080;
const I16S: u32 = 0x180;
const I32S: u32 = 0x1A0;
const I64S: u32 = 0x1E0;
const CWS: u32 = 0x260;
/// An `fldenv`/`frstor` image (108 bytes; the first 28 are the environment) and an `fnsave` area.
const IMAGE: u32 = 0x2A0;
const SAVE: u32 = 0x320;
const OUT: u32 = 0x400;
const OUT_LEN: u32 = DATA_LEN - OUT;

// ---------------------------------------------------------------- random sequences

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u32) -> u32 {
        (self.next() >> 33) as u32 % n
    }
}

#[derive(Clone, Copy, Debug)]
enum Ar {
    Add,
    Sub,
    Subr,
    Mul,
    Div,
    Divr,
}

const ARS: [Ar; 6] = [Ar::Add, Ar::Sub, Ar::Subr, Ar::Mul, Ar::Div, Ar::Divr];

#[derive(Clone, Copy, Debug)]
enum Op {
    FldM32(u32),
    FldM64(u32),
    FildM16(u32),
    FildM32(u32),
    FildM64(u32),
    FldSt(u32),
    Fld1,
    Fldz,
    ArM32(Ar, u32),
    ArM64(Ar, u32),
    ArI16(Ar, u32),
    ArI32(Ar, u32),
    /// ST0 = ST0 op ST(i)
    ArSt0Sti(Ar, u32),
    /// ST(i) = ST(i) op ST0
    ArStiSt0(Ar, u32),
    /// ST(i) = ST(i) op ST0, pop
    ArP(Ar, u32),
    Fxch(u32),
    Fchs,
    Fabs,
    Fsqrt,
    Frndint,
    FstM32,
    FstpM32,
    FstM64,
    FstpM64,
    FistM32,
    FistpM16,
    FistpM32,
    FistpM64,
    FstSt(u32),
    FstpSt(u32),
}

/// A sequence that keeps the stack between 1 and 7 deep (no stack faults), then stores what is
/// left with `fstp m64`. `hw`: only what the host's FPU is known to agree on (see
/// [`spec_matches_hardware_at_027f`]).
fn sequence(r: &mut Rng, hw: bool) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut depth = 0u32;
    let n = 4 + r.below(20);
    while ops.len() < n as usize {
        let ar = ARS[r.below(6) as usize];
        let slot = r.below(16);
        let i = |r: &mut Rng, lo: u32| lo + r.below(depth - lo);
        let op = match r.below(30) {
            0..=2 => Op::FldM32(slot),
            3 if !hw => Op::FldM64(slot + 16),
            3..=4 => Op::FldM64(slot),
            5 => Op::FildM16(slot),
            6 => Op::FildM32(slot),
            7 => Op::FildM64(slot),
            8 if depth >= 1 => Op::FldSt(i(r, 0)),
            9 => {
                if r.below(2) == 0 {
                    Op::Fld1
                } else {
                    Op::Fldz
                }
            }
            10..=11 if depth >= 1 => Op::ArM32(ar, slot),
            12..=14 if depth >= 1 => Op::ArM64(ar, if hw { slot } else { r.below(32) }),
            15 if depth >= 1 => Op::ArI16(ar, slot),
            16 if depth >= 1 => Op::ArI32(ar, slot),
            17..=18 if depth >= 1 => Op::ArSt0Sti(ar, i(r, 0)),
            19 if depth >= 1 => Op::ArStiSt0(ar, i(r, 0)),
            20..=21 if depth >= 2 => Op::ArP(ar, i(r, 1)),
            22 if depth >= 1 => Op::Fxch(i(r, 0)),
            23 if depth >= 1 => match r.below(4) {
                0 => Op::Fchs,
                1 => Op::Fabs,
                2 => Op::Fsqrt,
                _ => Op::Frndint,
            },
            24..=25 if depth >= 1 => match r.below(4) {
                0 => Op::FstM32,
                1 => Op::FstpM32,
                2 => Op::FstM64,
                _ => Op::FstpM64,
            },
            26 if depth >= 1 => match r.below(5) {
                0 => Op::FistM32,
                1 => Op::FistpM16,
                2 => Op::FistpM32,
                _ => Op::FistpM64,
            },
            27 if depth >= 1 => Op::FstSt(i(r, 0)),
            28 if depth >= 2 => Op::FstpSt(i(r, 1)),
            _ => continue,
        };
        let d = match op {
            Op::FldM32(_)
            | Op::FldM64(_)
            | Op::FildM16(_)
            | Op::FildM32(_)
            | Op::FildM64(_)
            | Op::FldSt(_)
            | Op::Fld1
            | Op::Fldz => 1,
            Op::ArP(..)
            | Op::FstpM32
            | Op::FstpM64
            | Op::FistpM16
            | Op::FistpM32
            | Op::FistpM64
            | Op::FstpSt(_) => -1,
            _ => 0,
        };
        if d == 1 && depth >= 7 {
            continue;
        }
        depth = depth.wrapping_add_signed(d);
        ops.push(op);
    }
    for _ in 0..depth {
        ops.push(Op::FstpM64);
    }
    ops
}

fn f32_input(r: &mut Rng, hw: bool) -> f32 {
    match r.below(24) {
        0 => 0.0,
        1 => -0.0,
        2 => f32::INFINITY,
        3 => f32::NEG_INFINITY,
        4 => f32::from_bits(0x7FC0_0000),
        5 if !hw => f32::from_bits(0x7FA0_0000 | (r.next() as u32 & 0x1F_FFFF) | 1), // sNaN
        6 if !hw => f32::from_bits(0x8000_0000 | (r.next() as u32 & 0x7F_FFFF) | 1), // denormal
        7 => 1.0 / 3.0,
        8 => 16_777_215.0,
        _ => {
            let e = if hw {
                107 + r.below(40)
            } else {
                1 + r.below(254)
            };
            f32::from_bits((r.next() as u32 & 0x807F_FFFF) | (e << 23))
        }
    }
}

fn f64_input(r: &mut Rng, hw: bool) -> f64 {
    match r.below(24) {
        0 => 0.0,
        1 => -0.0,
        2 => f64::INFINITY,
        3 => f64::NEG_INFINITY,
        4 => f64::from_bits(0x7FF8_0000_0000_0000),
        5 if !hw => f64::from_bits(0x7FF4_0000_0000_0000 | (r.next() & 0xFFFF) | 1), // sNaN
        6 if !hw => f64::from_bits(0xFFF8_0000_0000_0000 | (r.next() & 0xF_FFFF)),   // -qNaN
        7 if !hw => f64::from_bits(r.next() & 0x800F_FFFF_FFFF_FFFF), // denormal (or 0)
        8 => 0.1,
        9 => f64::from(f32_input(r, hw)),
        _ => {
            let e = if hw {
                1003 + r.below(40)
            } else {
                1 + r.below(2046)
            };
            f64::from_bits((r.next() & 0x800F_FFFF_FFFF_FFFF) | (u64::from(e) << 52))
        }
    }
}

/// The data area: inputs at their offsets, outputs zero. f64 slots 16..32 hold denormals
/// (never used with `hw`, see [`sequence`]).
fn data(r: &mut Rng, hw: bool) -> Vec<u8> {
    let mut d = vec![0u8; DATA_LEN as usize];
    let mut put = |at: u32, b: &[u8]| d[at as usize..at as usize + b.len()].copy_from_slice(b);
    for k in 0..32 {
        put(F32S + 4 * k, &f32_input(r, hw).to_le_bytes());
        let v = if k >= 16 {
            f64::from_bits(r.next() & 0x800F_FFFF_FFFF_FFFF)
        } else {
            f64_input(r, hw)
        };
        put(F64S + 8 * k, &v.to_le_bytes());
    }
    for k in 0..16 {
        let w = match r.below(5) {
            0 => 0,
            1 => i64::MIN,
            2 => i64::MAX,
            3 => r.next() as i64 >> r.below(64),
            _ => (r.next() as i64) >> 40,
        };
        put(I16S + 2 * k, &(w as i16).to_le_bytes());
        put(I32S + 4 * k, &(w as i32).to_le_bytes());
        // The host's `fild m64` keeps all 64 bits; values past 2^53 are not compared there.
        let w = if hw { w >> 11 } else { w };
        put(I64S + 8 * k, &w.to_le_bytes());
    }
    put(CWS, &0x027Fu16.to_le_bytes());
    d
}

/// Where memory operands point: the guest's absolute `DATA`, or `rdi` on the host.
#[derive(Clone, Copy)]
enum Base {
    Guest,
    Host,
}

fn mem(b: Base, off: u32, size: u32) -> AsmMemoryOperand {
    match (b, size) {
        (Base::Guest, 2) => word_ptr(DATA + off),
        (Base::Guest, 4) => dword_ptr(DATA + off),
        (Base::Guest, _) => qword_ptr(DATA + off),
        (Base::Host, 2) => word_ptr(rdi + off),
        (Base::Host, 4) => dword_ptr(rdi + off),
        (Base::Host, _) => qword_ptr(rdi + off),
    }
}

const STS: [AsmRegisterSt; 8] = [st0, st1, st2, st3, st4, st5, st6, st7];

fn emit(a: &mut CodeAssembler, ops: &[Op], b: Base) -> Result<(), IcedError> {
    for (k, &op) in ops.iter().enumerate() {
        let out = OUT + 8 * k as u32;
        assert!(out + 8 <= OUT + OUT_LEN);
        match op {
            Op::FldM32(s) => a.fld(mem(b, F32S + 4 * s, 4))?,
            Op::FldM64(s) => a.fld(mem(b, F64S + 8 * s, 8))?,
            Op::FildM16(s) => a.fild(mem(b, I16S + 2 * s, 2))?,
            Op::FildM32(s) => a.fild(mem(b, I32S + 4 * s, 4))?,
            Op::FildM64(s) => a.fild(mem(b, I64S + 8 * s, 8))?,
            Op::FldSt(i) => a.fld(STS[i as usize])?,
            Op::Fld1 => a.fld1()?,
            Op::Fldz => a.fldz()?,
            Op::ArM32(ar, s) | Op::ArM64(ar, s) => {
                let m = match op {
                    Op::ArM32(..) => mem(b, F32S + 4 * s, 4),
                    _ => mem(b, F64S + 8 * s, 8),
                };
                match ar {
                    Ar::Add => a.fadd(m)?,
                    Ar::Sub => a.fsub(m)?,
                    Ar::Subr => a.fsubr(m)?,
                    Ar::Mul => a.fmul(m)?,
                    Ar::Div => a.fdiv(m)?,
                    Ar::Divr => a.fdivr(m)?,
                }
            }
            Op::ArI16(ar, s) | Op::ArI32(ar, s) => {
                let m = match op {
                    Op::ArI16(..) => mem(b, I16S + 2 * s, 2),
                    _ => mem(b, I32S + 4 * s, 4),
                };
                match ar {
                    Ar::Add => a.fiadd(m)?,
                    Ar::Sub => a.fisub(m)?,
                    Ar::Subr => a.fisubr(m)?,
                    Ar::Mul => a.fimul(m)?,
                    Ar::Div => a.fidiv(m)?,
                    Ar::Divr => a.fidivr(m)?,
                }
            }
            Op::ArSt0Sti(ar, i) | Op::ArStiSt0(ar, i) => {
                let (x, y) = match op {
                    Op::ArSt0Sti(..) => (st0, STS[i as usize]),
                    _ => (STS[i as usize], st0),
                };
                match ar {
                    Ar::Add => a.fadd_2(x, y)?,
                    Ar::Sub => a.fsub_2(x, y)?,
                    Ar::Subr => a.fsubr_2(x, y)?,
                    Ar::Mul => a.fmul_2(x, y)?,
                    Ar::Div => a.fdiv_2(x, y)?,
                    Ar::Divr => a.fdivr_2(x, y)?,
                }
            }
            Op::ArP(ar, i) => {
                let x = STS[i as usize];
                match ar {
                    Ar::Add => a.faddp(x, st0)?,
                    Ar::Sub => a.fsubp(x, st0)?,
                    Ar::Subr => a.fsubrp(x, st0)?,
                    Ar::Mul => a.fmulp(x, st0)?,
                    Ar::Div => a.fdivp(x, st0)?,
                    Ar::Divr => a.fdivrp(x, st0)?,
                }
            }
            Op::Fxch(i) => a.fxch(st0, STS[i as usize])?,
            Op::Fchs => a.fchs()?,
            Op::Fabs => a.fabs()?,
            Op::Fsqrt => a.fsqrt()?,
            Op::Frndint => a.frndint()?,
            Op::FstM32 => a.fst(mem(b, out, 4))?,
            Op::FstpM32 => a.fstp(mem(b, out, 4))?,
            Op::FstM64 => a.fst(mem(b, out, 8))?,
            Op::FstpM64 => a.fstp(mem(b, out, 8))?,
            Op::FistM32 => a.fist(mem(b, out, 4))?,
            Op::FistpM16 => a.fistp(mem(b, out, 2))?,
            Op::FistpM32 => a.fistp(mem(b, out, 4))?,
            Op::FistpM64 => a.fistp(mem(b, out, 8))?,
            Op::FstSt(i) => a.fst(STS[i as usize])?,
            Op::FstpSt(i) => a.fstp(STS[i as usize])?,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- guest runs

fn machine(spec: X87Spec) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x10_0000, Prot::RX).unwrap();
    mem.map(DATA, DATA_LEN, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_x87_spec(spec);
    m
}

/// Assembles a guest function at `at` from `build` (plus `ret`).
fn put(m: &mut Machine, at: u32, build: impl FnOnce(&mut CodeAssembler) -> Result<(), IcedError>) {
    let mut a = CodeAssembler::new(32).unwrap();
    build(&mut a).unwrap();
    a.ret().unwrap();
    let bytes = a.assemble(u64::from(at)).unwrap();
    m.mem_mut().write_bytes(at, &bytes).unwrap();
}

/// The x87 state and the data area after a call of `at` (from the default FPU state, or `cw`).
#[derive(Debug, PartialEq, Eq)]
struct After {
    st: [u64; 8],
    top: u8,
    tag: u8,
    cw: u16,
    sw: u16,
    data: Vec<u8>,
}

fn run(m: &mut Machine, at: u32, d: &[u8], cw: u16) -> Result<After, ExecError> {
    m.mem_mut().write_bytes(DATA, d).unwrap();
    m.cpu_mut().fpu = X87State {
        cw,
        ..X87State::default()
    };
    m.call(at, &[])?;
    let f = m.cpu().fpu;
    let mut data = vec![0u8; DATA_LEN as usize];
    m.mem().read_bytes(DATA, &mut data).unwrap();
    Ok(After {
        st: f.st.map(f64::to_bits),
        top: f.top,
        tag: f.tag,
        cw: f.cw,
        sw: f.sw,
        data,
    })
}

#[test]
fn spec_arith_matches_generic_at_027f() {
    let mut r = Rng(0x0123_4567_89AB_CDEF);
    let mut generic = machine(X87Spec::Off);
    let mut spec = machine(X87Spec::Cw);
    let mut check = machine(X87Spec::Check);
    for k in 0..SEQS {
        let ops = sequence(&mut r, false);
        let d = data(&mut r, false);
        let at = CODE + k * SEQ_CODE;
        for m in [&mut generic, &mut spec, &mut check] {
            put(m, at, |a| emit(a, &ops, Base::Guest));
        }
        let want = run(&mut generic, at, &d, 0x027F).unwrap();
        let got = run(&mut spec, at, &d, 0x027F).unwrap();
        assert!(
            want == got,
            "sequence {k} {ops:?}: generic {want:?} specialised {got:?}"
        );
        let got = run(&mut check, at, &d, 0x027F).unwrap();
        assert!(
            want == got,
            "sequence {k} {ops:?}: generic {want:?} check {got:?}"
        );
    }
    assert_eq!(
        generic.stats().code.x87_spec_sites,
        0,
        "nothing specialised when off"
    );
    assert!(
        spec.stats().code.x87_spec_sites > 0,
        "the specialised path ran"
    );
    assert!(
        spec.stats().code.x87_spec_guards > 0,
        "the translations are guarded"
    );
    let s = spec.x87_spec_stats();
    assert_eq!(s.guard_exits, 0, "CW 0x027F passes every guard");
    assert!(s.generic_eips.is_empty());
}

// ---------------------------------------------------------------- the host's FPU

/// Runs `ops` on this host's x87 from `fninit` with the control word at `CWS` (`rdi` = the data
/// area), as a function assembled at run time.
#[cfg(target_arch = "x86_64")]
fn host_run(ops: &[Op], d: &[u8]) -> Vec<u8> {
    let mut a = CodeAssembler::new(64).unwrap();
    a.fninit().unwrap();
    a.fldcw(word_ptr(rdi + CWS)).unwrap();
    emit(&mut a, ops, Base::Host).unwrap();
    a.fninit().unwrap();
    a.ret().unwrap();
    const LEN: usize = 0x1_0000;
    let p = guest_mem::vm::reserve_exec(LEN).unwrap();
    // SAFETY: `p` is a fresh executable reservation of LEN bytes; the code fits (asserted), uses
    // only x87 instructions on the buffer `rdi` points at, and empties the FPU stack again.
    unsafe {
        guest_mem::vm::commit_exec(p, LEN).unwrap();
        let code = a.assemble(p as u64).unwrap();
        assert!(code.len() <= LEN);
        std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len());
        let mut buf = d.to_vec();
        let f: extern "sysv64" fn(*mut u8) = std::mem::transmute(p);
        f(buf.as_mut_ptr());
        guest_mem::vm::release(p, LEN);
        buf
    }
}

/// The specialised path against the host's FPU at 0x027F and 0x023F: every stored byte equal. Inputs stay
/// where the host keeps no extra range or precision the f64 model lacks (normal magnitudes
/// 2^-20..2^20, `fild m64` within 2^53), as for the generic path in `x87_hw.rs`. **This domain
/// has no denormal inputs, f32 or f64** (`f32_input`/`f64_input` with `hw`, and [`sequence`]
/// never reads the f64 denormal slots): the FPU keeps its wide exponent at 53-bit precision, so
/// a subnormal f64 result is rounded twice there (the generic path's known edge, not this
/// one's). Denormals are covered bit for bit against the generic path by
/// [`spec_arith_matches_generic_at_027f`]. Where both sides store a NaN, a NaN with two NaN operands takes
/// the host SSE rule (first operand) in both paths while the FPU takes the larger significand:
/// such stores are counted, not compared.
#[cfg(target_arch = "x86_64")]
#[test]
fn spec_matches_hardware_at_027f() {
    let mut r = Rng(0xFEDC_BA98_7654_3210);
    let mut spec = machine(X87Spec::Cw);
    let (mut nan_pairs, mut nan_differ, mut compared) = (0, 0, 0);
    for k in 0..SEQS {
        let ops = sequence(&mut r, true);
        let mut d = data(&mut r, true);
        // Every other sequence under 0x023F, the same word as MSVC's `_controlfp` writes it
        // (reserved bit 6 clear), on both sides.
        let cw: u16 = if k % 2 == 0 { 0x027F } else { 0x023F };
        d[CWS as usize..][..2].copy_from_slice(&cw.to_le_bytes());
        let at = CODE + k * SEQ_CODE;
        put(&mut spec, at, |a| emit(a, &ops, Base::Guest));
        let got = run(&mut spec, at, &d, cw).unwrap().data;
        let want = host_run(&ops, &d);
        for (j, &op) in ops.iter().enumerate() {
            let at = (OUT + 8 * j as u32) as usize;
            let (w, g) = (&want[at..at + 8], &got[at..at + 8]);
            let nan = match op {
                Op::FstM32 | Op::FstpM32 => {
                    let f = |b: &[u8]| f32::from_le_bytes(b[..4].try_into().unwrap()).is_nan();
                    f(w) && f(g)
                }
                Op::FstM64 | Op::FstpM64 => {
                    let f = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap()).is_nan();
                    f(w) && f(g)
                }
                _ => false,
            };
            if nan {
                nan_pairs += 1;
                nan_differ += usize::from(w != g);
                continue;
            }
            compared += 1;
            assert_eq!(w, g, "sequence {k} store {j} ({op:?}) of {ops:?}");
        }
    }
    assert!(
        spec.stats().code.x87_spec_sites > 0,
        "the specialised path ran"
    );
    assert_eq!(
        spec.x87_spec_stats().guard_exits,
        0,
        "both words pass the guard"
    );
    eprintln!(
        "{compared} stores compared bit for bit; {nan_pairs} NaN stores counted only, \
         {nan_differ} of them with other NaN bits than the host's"
    );
}

// ---------------------------------------------------------------- guards

/// ST0 = a * b + c, stored as f32 and f64, its square root as an integer: results that differ
/// between 24- and 53-bit precision and between rounding modes.
fn kernel(a: &mut CodeAssembler) -> Result<(), IcedError> {
    a.fld(qword_ptr(DATA + F64S))?;
    a.fmul(qword_ptr(DATA + F64S + 8))?;
    a.fadd(dword_ptr(DATA + F32S))?;
    a.fst(dword_ptr(DATA + OUT))?;
    a.fst(qword_ptr(DATA + OUT + 8))?;
    a.fld(st0)?;
    a.fdivr(qword_ptr(DATA + F64S + 16))?;
    a.fstp(qword_ptr(DATA + OUT + 16))?;
    a.fsqrt()?;
    a.fistp(dword_ptr(DATA + OUT + 24))
}

/// Inputs for [`kernel`]: none of them, nor the results, exact in f32.
fn kernel_data() -> Vec<u8> {
    let mut d = vec![0u8; DATA_LEN as usize];
    d[F64S as usize..][..8].copy_from_slice(&(1.0f64 / 3.0).to_le_bytes());
    d[F64S as usize + 8..][..8].copy_from_slice(&(10.0f64 / 7.0).to_le_bytes());
    d[F64S as usize + 16..][..8].copy_from_slice(&(1.0e6f64 / 9.0).to_le_bytes());
    d[F32S as usize..][..4].copy_from_slice(&(1234.567f32).to_le_bytes());
    d[CWS as usize..][..2].copy_from_slice(&0x027Fu16.to_le_bytes());
    d
}

#[test]
fn spec_guard_leaves_on_other_cw() {
    let d = kernel_data();
    for cw in [0x007Fu16, 0x0C7F, 0x037F] {
        let mut generic = machine(X87Spec::Off);
        let mut spec = machine(X87Spec::Cw);
        for m in [&mut generic, &mut spec] {
            put(m, CODE, kernel);
        }
        // Translated (and run) under 0x027F first.
        let want = run(&mut generic, CODE, &d, 0x027F).unwrap();
        assert_eq!(run(&mut spec, CODE, &d, 0x027F).unwrap(), want);
        assert_eq!(spec.x87_spec_stats().guard_exits, 0);
        assert!(spec.stats().code.x87_spec_sites > 0);
        // Then entered under another control word: the guard leaves, the generic form runs.
        let want = run(&mut generic, CODE, &d, cw).unwrap();
        let got = run(&mut spec, CODE, &d, cw).unwrap();
        assert_eq!(got, want, "cw {cw:#06x}");
        let s = spec.x87_spec_stats();
        // At least the entry's; each instruction the generic form then left for the helper
        // (`EXIT_REDO`) is a new translation entry with its own guard, which leaves too.
        let exits = s.guard_exits;
        assert!(exits >= 1, "cw {cw:#06x}");
        assert!(
            s.generic_eips.contains(&CODE),
            "cw {cw:#06x}: {:x?}",
            s.generic_eips
        );
        // From now on that address runs its generic translation: no more guard exits, under
        // either control word.
        assert_eq!(run(&mut spec, CODE, &d, cw).unwrap(), want);
        assert_eq!(
            run(&mut spec, CODE, &d, 0x027F).unwrap(),
            run(&mut generic, CODE, &d, 0x027F).unwrap()
        );
        assert_eq!(spec.x87_spec_stats().guard_exits, exits, "cw {cw:#06x}");
    }
}

/// Control words that mean what 0x027F means (53-bit precision, round to nearest, every
/// exception masked) and differ only in bits no instruction acts on: reserved bit 6 (MSVC's
/// `_controlfp` leaves it clear: the game runs with 0x023F), the infinity-control bit 12 (ignored
/// since the 387) and reserved bits 13-15. The guard lets them in; one more unmasked exception,
/// 64-bit precision or another rounding mode leaves.
#[test]
fn spec_guard_takes_the_same_control_word_with_other_reserved_bits() {
    let d = kernel_data();
    for cw in [0x023Fu16, 0x127F, 0xE23F] {
        let mut generic = machine(X87Spec::Off);
        let mut spec = machine(X87Spec::Cw);
        for m in [&mut generic, &mut spec] {
            put(m, CODE, kernel);
        }
        let want = run(&mut generic, CODE, &d, cw).unwrap();
        assert_eq!(run(&mut spec, CODE, &d, cw).unwrap(), want, "cw {cw:#06x}");
        assert_eq!(
            run(&mut spec, CODE, &d, 0x027F).unwrap(),
            run(&mut generic, CODE, &d, 0x027F).unwrap()
        );
        let s = spec.x87_spec_stats();
        assert_eq!(s.guard_exits, 0, "cw {cw:#06x}");
        assert!(spec.stats().code.x87_spec_sites > 0);
    }
    for cw in [0x027Eu16, 0x033F, 0x173F, 0x063F] {
        let mut spec = machine(X87Spec::Cw);
        put(&mut spec, CODE, kernel);
        run(&mut spec, CODE, &d, cw).unwrap();
        assert!(spec.x87_spec_stats().guard_exits >= 1, "cw {cw:#06x}");
        assert_eq!(spec.x87_spec_stats().exit_cws[0].0, cw);
    }
}

#[test]
fn spec_fldcw_mid_block_ends_specialised_run() {
    let mut d = kernel_data();
    d[CWS as usize + 2..][..2].copy_from_slice(&0x007Fu16.to_le_bytes());
    // In one block: specialised arithmetic, `fldcw` to 24-bit precision, then more arithmetic.
    let block = |a: &mut CodeAssembler| -> Result<(), IcedError> {
        a.fld(qword_ptr(DATA + F64S))?;
        a.fadd(qword_ptr(DATA + F64S + 8))?;
        a.fstp(qword_ptr(DATA + OUT + 0x40))?;
        a.fldcw(word_ptr(DATA + CWS + 2))?;
        kernel(a)?;
        a.fldcw(word_ptr(DATA + CWS))
    };
    // The same in a loop (a region): the loop's head is reached again under 0x007F.
    let looped = |a: &mut CodeAssembler| -> Result<(), IcedError> {
        let mut top = a.create_label();
        a.mov(ecx, 3u32)?;
        a.set_label(&mut top)?;
        a.fld(qword_ptr(DATA + F64S))?;
        a.fdiv(qword_ptr(DATA + F64S + 8))?;
        a.fadd(qword_ptr(DATA + OUT + 0x48))?;
        a.fstp(qword_ptr(DATA + OUT + 0x48))?;
        a.fldcw(word_ptr(DATA + CWS + 2))?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.fldcw(word_ptr(DATA + CWS))
    };
    for (name, at) in [("block", CODE), ("loop", CODE + 0x1000)] {
        let mut generic = machine(X87Spec::Off);
        let mut spec = machine(X87Spec::Cw);
        let mut check = machine(X87Spec::Check);
        for m in [&mut generic, &mut spec, &mut check] {
            put(m, CODE, block);
            put(m, CODE + 0x1000, looped);
        }
        let want = run(&mut generic, at, &d, 0x027F).unwrap();
        assert_eq!(run(&mut spec, at, &d, 0x027F).unwrap(), want, "{name}");
        assert_eq!(run(&mut check, at, &d, 0x027F).unwrap(), want, "{name}");
        assert!(
            spec.stats().code.x87_spec_sites > 0,
            "{name}: the run began specialised"
        );
        // The results really depend on the precision (else this proves nothing).
        let mut plain = machine(X87Spec::Off);
        put(&mut plain, CODE, kernel);
        let mut d53 = d.clone();
        d53[CWS as usize + 2..][..2].copy_from_slice(&0x027Fu16.to_le_bytes());
        put(&mut plain, CODE, block);
        put(&mut plain, CODE + 0x1000, looped);
        assert_ne!(
            run(&mut plain, at, &d53, 0x027F).unwrap().data,
            want.data,
            "{name}"
        );
    }
}

/// The other instructions that load a control word: `fldenv` and `frstor` (from an image with
/// 0x007F, 24-bit precision) and `fninit` and `fnsave` (both leave 0x037F, 64-bit precision, under
/// which the generic forms compute what the specialised ones do, so there check mode is the
/// witness). Each in one block after specialised arithmetic, and in a loop whose head is reached
/// again under the new word (a region: the instruction must also make the region guard its blocks).
/// `fnstenv` is in the same set but only sets exception masks, which a guarded word already has.
#[test]
fn spec_other_cw_loads_end_specialised_run() {
    let mut d = kernel_data();
    // The image: CW 0x007F, SW 0 (TOP 0), every tag empty, zero registers.
    let img = &mut d[IMAGE as usize..][..108];
    img.fill(0);
    img[0..2].copy_from_slice(&0x007Fu16.to_le_bytes());
    img[8..10].copy_from_slice(&0xFFFFu16.to_le_bytes());
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Load {
        Fldenv,
        Frstor,
        Fninit,
        Fnsave,
    }
    fn load(a: &mut CodeAssembler, x: Load) -> Result<(), IcedError> {
        match x {
            Load::Fldenv => a.fldenv(ptr(DATA + IMAGE)),
            Load::Frstor => a.frstor(ptr(DATA + IMAGE)),
            Load::Fninit => a.fninit(),
            Load::Fnsave => a.fnsave(ptr(DATA + SAVE)),
        }
    }
    for x in [Load::Fldenv, Load::Frstor, Load::Fninit, Load::Fnsave] {
        let block = move |a: &mut CodeAssembler| -> Result<(), IcedError> {
            a.fld(qword_ptr(DATA + F64S))?;
            a.fadd(qword_ptr(DATA + F64S + 8))?;
            a.fstp(qword_ptr(DATA + OUT + 0x40))?;
            load(a, x)?;
            kernel(a)?;
            a.fldcw(word_ptr(DATA + CWS))
        };
        let looped = move |a: &mut CodeAssembler| -> Result<(), IcedError> {
            let mut top = a.create_label();
            a.mov(ecx, 3u32)?;
            a.set_label(&mut top)?;
            a.fld(qword_ptr(DATA + F64S))?;
            a.fdiv(qword_ptr(DATA + F64S + 8))?;
            a.fadd(qword_ptr(DATA + OUT + 0x48))?;
            a.fstp(qword_ptr(DATA + OUT + 0x48))?;
            load(a, x)?;
            a.dec(ecx)?;
            // No `fldcw` after the loop: the region's only control-word load is `x`, so only
            // `x` being in `changes_cw` makes the region guard its blocks.
            a.jnz(top)
        };
        for (name, at) in [("block", CODE), ("loop", CODE + 0x1000)] {
            let mut generic = machine(X87Spec::Off);
            let mut spec = machine(X87Spec::Cw);
            let mut check = machine(X87Spec::Check);
            for m in [&mut generic, &mut spec, &mut check] {
                put(m, CODE, block);
                put(m, CODE + 0x1000, looped);
            }
            let want = run(&mut generic, at, &d, 0x027F).unwrap();
            assert_eq!(
                run(&mut spec, at, &d, 0x027F).unwrap(),
                want,
                "{x:?} {name}"
            );
            assert_eq!(
                run(&mut check, at, &d, 0x027F).unwrap_or_else(|e| panic!("{x:?} {name}: {e}")),
                want,
                "{x:?} {name}"
            );
            assert!(spec.stats().code.x87_spec_sites > 0, "{x:?} {name}");
            if matches!(x, Load::Fldenv | Load::Frstor) {
                // The 24-bit precision really changes the results (else this proves nothing).
                let mut d53 = d.clone();
                d53[IMAGE as usize..][..2].copy_from_slice(&0x027Fu16.to_le_bytes());
                assert_ne!(
                    run(&mut generic, at, &d53, 0x027F).unwrap().data,
                    want.data,
                    "{x:?} {name}"
                );
            }
        }
    }
}

/// A guard inside a region that fails makes its block generic, and the region holding it is
/// translated again without that guard: entering the region again does not leave again.
#[test]
fn spec_inner_guard_failure_retranslates_the_region() {
    let mut d = kernel_data();
    d[CWS as usize + 2..][..2].copy_from_slice(&0x007Fu16.to_le_bytes());
    let looped = |a: &mut CodeAssembler| -> Result<(), IcedError> {
        let mut top = a.create_label();
        a.mov(ecx, 3u32)?;
        a.set_label(&mut top)?;
        a.fld(qword_ptr(DATA + F64S))?;
        a.fdiv(qword_ptr(DATA + F64S + 8))?;
        a.fadd(qword_ptr(DATA + OUT + 0x48))?;
        a.fstp(qword_ptr(DATA + OUT + 0x48))?;
        a.fldcw(word_ptr(DATA + CWS + 2))?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.fldcw(word_ptr(DATA + CWS))
    };
    let mut generic = machine(X87Spec::Off);
    let mut spec = machine(X87Spec::Cw);
    for m in [&mut generic, &mut spec] {
        put(m, CODE, looped);
    }
    let want = run(&mut generic, CODE, &d, 0x027F).unwrap();
    assert_eq!(run(&mut spec, CODE, &d, 0x027F).unwrap(), want);
    let first = spec.x87_spec_stats().guard_exits;
    assert!(first >= 1, "the loop head's guard left");
    for k in 0..3 {
        assert_eq!(run(&mut spec, CODE, &d, 0x027F).unwrap(), want, "run {k}");
        assert_eq!(
            spec.x87_spec_stats().guard_exits,
            first,
            "run {k}: the region was translated again without the failed guard"
        );
    }
}

/// `RS3_X87_SPEC` values ([`X87Spec::parse`]).
#[test]
fn spec_switch_values() {
    for (v, want) in [
        (None, Some(X87Spec::Cw)),
        (Some("cw"), Some(X87Spec::Cw)),
        (Some("1"), Some(X87Spec::Cw)),
        (Some("on"), Some(X87Spec::Cw)),
        (Some("0"), Some(X87Spec::Off)),
        (Some("off"), Some(X87Spec::Off)),
        (Some("false"), Some(X87Spec::Off)),
        (Some("no"), Some(X87Spec::Off)),
        (Some("OFF"), Some(X87Spec::Off)),
        (Some("check"), Some(X87Spec::Check)),
        (Some("cww"), None),
        (Some(""), None),
    ] {
        assert_eq!(X87Spec::parse(v), want, "{v:?}");
    }
}

// ---------------------------------------------------------------- chaining and seeds

/// f0: `ecx` times, call f1 (kernel plus an accumulation; padded so it is not spliced into the
/// loop). With `cw24`, f0 first switches to 24-bit precision in its own block.
fn caller_callee(m: &mut Machine, cw24: bool, n: u32) {
    let f1 = CODE + 0x1000;
    put(m, CODE, |a| {
        let mut top = a.create_label();
        if cw24 {
            a.fldcw(word_ptr(DATA + CWS + 2))?;
        }
        a.mov(ecx, n)?;
        a.set_label(&mut top)?;
        a.call(u64::from(f1))?;
        a.dec(ecx)?;
        a.jnz(top)?;
        a.fldcw(word_ptr(DATA + CWS))
    });
    put(m, f1, |a| {
        for _ in 0..40 {
            a.nop()?;
        }
        kernel(a)?;
        a.fld(qword_ptr(DATA + OUT + 0x50))?;
        a.fadd(qword_ptr(DATA + OUT + 16))?;
        a.fstp(qword_ptr(DATA + OUT + 0x50))
    });
}

fn chained(m: &Machine) -> u64 {
    m.exit_counts()
        .into_iter()
        .find(|e| e.0 == "chained")
        .expect("chained counter")
        .1
}

#[test]
fn spec_works_with_chaining_and_seed() {
    let f1 = CODE + 0x1000;
    let mut d = kernel_data();
    d[CWS as usize + 2..][..2].copy_from_slice(&0x007Fu16.to_le_bytes());
    for cw24 in [false, true] {
        let mut generic = machine(X87Spec::Off);
        let mut spec = machine(X87Spec::Cw);
        spec.set_exit_stats(true);
        for m in [&mut generic, &mut spec] {
            m.set_chain(true);
            caller_callee(m, cw24, 640);
        }
        let want = run(&mut generic, CODE, &d, 0x027F).unwrap();
        assert_eq!(
            run(&mut spec, CODE, &d, 0x027F).unwrap(),
            want,
            "cw24 {cw24}"
        );
        assert!(chained(&spec) > 0, "the calls chained");
        let s = spec.x87_spec_stats();
        if cw24 {
            // f1 was entered through a chained call under 0x007F: its guard left (and those of
            // the redo entries in it, see `spec_guard_leaves_on_other_cw`), once each.
            assert!(s.guard_exits >= 1);
            assert_eq!(s.guard_exits, s.generic_eips.len() as u64);
            assert!(s.generic_eips.contains(&f1), "{:x?}", s.generic_eips);
        } else {
            assert_eq!(s.guard_exits, 0);
            // Sampled TOP at f1's entries (about 1 in 64 of 640): the stack is empty there.
            let tops = s
                .top_at_entry
                .iter()
                .find(|e| e.0 == f1)
                .map(|e| e.1)
                .expect("f1's entries sampled");
            assert!(tops[0] > 0 && tops[1..].iter().all(|&n| n == 0), "{tops:?}");
        }
    }
    // Seeded: translated from a previous run's log before anything runs, then run under both
    // control words.
    let mut first = machine(X87Spec::Cw);
    caller_callee(&mut first, false, 4);
    run(&mut first, CODE, &d, 0x027F).unwrap();
    let log = first.translation_log();
    assert!(log.iter().any(|r| r.entry == f1));
    for cw in [0x027Fu16, 0x007F] {
        let mut generic = machine(X87Spec::Off);
        caller_callee(&mut generic, false, 4);
        let want = run(&mut generic, CODE, &d, cw).unwrap();
        let mut seeded = machine(X87Spec::Cw);
        caller_callee(&mut seeded, false, 4);
        for rec in &log {
            assert_eq!(seeded.pretranslate(rec), x86_jit::Pretranslated::Done);
        }
        let before = seeded.blocks_translated();
        assert_eq!(
            run(&mut seeded, CODE, &d, cw).unwrap(),
            want,
            "cw {cw:#06x}"
        );
        let s = seeded.x87_spec_stats();
        if cw == 0x027F {
            assert_eq!(seeded.blocks_translated(), before, "the seeded blocks ran");
            assert_eq!(s.guard_exits, 0);
        } else {
            assert!(s.guard_exits >= 1);
            assert!(s.generic_eips.contains(&f1), "{:x?}", s.generic_eips);
        }
    }
}

/// The shape of a CRT `ceil`: set a rounding control word through a small leaf (spliced, so the
/// region holds the `fldcw`), branch to a block that calls a leaf with `frndint` (spliced
/// too), restore the caller's word through the first leaf. f0 calls it `n` times (chained).
/// The rounding block's guard is an inner one: the region is entered at the function's top
/// under 0x027F and reaches it under 0x1B3F (64-bit precision, round up).
fn ceil_like(m: &mut Machine, n: u32) -> u32 {
    let ceil = CODE + 0x1000;
    let setcw = CODE + 0x2000;
    let frnd = CODE + 0x2100;
    put(m, CODE, |a| {
        let mut top = a.create_label();
        a.mov(ecx, n)?;
        a.set_label(&mut top)?;
        a.push(ecx)?;
        a.call(u64::from(ceil))?;
        a.pop(ecx)?;
        a.fadd(qword_ptr(DATA + OUT + 0x60))?;
        a.fstp(qword_ptr(DATA + OUT + 0x60))?;
        a.dec(ecx)?;
        a.jnz(top)
    });
    put(m, ceil, |a| {
        let mut round = a.create_label();
        let mut done = a.create_label();
        a.push(ebp)?;
        a.mov(ebp, esp)?;
        a.push(dword_ptr(DATA + CWS + 4))?;
        a.call(u64::from(setcw))?;
        a.pop(eax)?;
        a.fld(qword_ptr(DATA + F64S))?;
        // Not an infinity or NaN: always taken (a separate block, as in the CRT).
        a.mov(eax, dword_ptr(DATA + F64S + 4))?;
        a.and(eax, 0x7FF0_0000u32)?;
        a.cmp(eax, 0x7FF0_0000u32)?;
        a.jnz(round)?;
        a.jmp(done)?;
        a.set_label(&mut round)?;
        a.call(u64::from(frnd))?;
        a.fstp(qword_ptr(DATA + OUT + 0x68))?;
        a.fstp(st0)?;
        a.push(dword_ptr(DATA + CWS))?;
        a.call(u64::from(setcw))?;
        a.pop(eax)?;
        a.fld(qword_ptr(DATA + OUT + 0x68))?;
        a.set_label(&mut done)?;
        a.pop(ebp)
    });
    put(m, setcw, |a| a.fldcw(word_ptr(esp + 4)));
    put(m, frnd, |a| {
        a.fld(st0)?;
        a.frndint()
    });
    // The rounding block: the call of the `frndint` leaf.
    let mut b = [0u8; 0x60];
    m.mem().read_bytes(ceil, &mut b).unwrap();
    iced_x86::Decoder::with_ip(32, &b, u64::from(ceil), iced_x86::DecoderOptions::NONE)
        .into_iter()
        .find(|i| i.is_call_near() && i.near_branch32() == frnd)
        .map(|i| i.ip32())
        .expect("the call of the rounding leaf")
}

/// A guard that fails inside a region entered from many calls (the CRT's `ceil`, under the word
/// it sets itself) leaves once: the region is translated again without it, so later calls run
/// the generic rounding block without leaving. Before, the region kept its inner guard and
/// every call left at it (our 1 h 50 m session: 46k exits at one address).
#[test]
fn spec_crt_rounding_routine_leaves_once() {
    let mut d = kernel_data();
    d[CWS as usize + 4..][..2].copy_from_slice(&0x1B3Fu16.to_le_bytes());
    let mut generic = machine(X87Spec::Off);
    let mut spec = machine(X87Spec::Cw);
    let mut at = 0;
    for m in [&mut generic, &mut spec] {
        m.set_chain(true);
        at = ceil_like(m, 50);
    }
    let want = run(&mut generic, CODE, &d, 0x027F).unwrap();
    // ceil(1/3) = 1, 50 times.
    assert_eq!(
        f64::from_le_bytes(want.data[OUT as usize + 0x60..][..8].try_into().unwrap()),
        50.0
    );
    assert_eq!(run(&mut spec, CODE, &d, 0x027F).unwrap(), want);
    let s = spec.x87_spec_stats();
    assert!(s.generic_eips.contains(&at), "{:x?} (rounding block {at:x})", s.generic_eips);
    assert_eq!(s.exit_cws.iter().map(|e| e.1).sum::<u64>(), s.guard_exits);
    let first = s.guard_exits;
    assert!(
        first <= s.generic_eips.len() as u64,
        "{first} exits for {} generic addresses: a guard left again",
        s.generic_eips.len()
    );
    for k in 0..3 {
        assert_eq!(run(&mut spec, CODE, &d, 0x027F).unwrap(), want, "run {k}");
        assert_eq!(spec.x87_spec_stats().guard_exits, first, "run {k}: left again");
    }
}

// ---------------------------------------------------------------- check mode

#[test]
fn spec_check_mode_traps_on_planted_mismatch() {
    let mut d = kernel_data();
    d[CWS as usize + 2..][..2].copy_from_slice(&0x007Fu16.to_le_bytes());
    let block = |a: &mut CodeAssembler| -> Result<(), IcedError> {
        a.fldcw(word_ptr(DATA + CWS + 2))?;
        kernel(a)?;
        a.fldcw(word_ptr(DATA + CWS))
    };
    let mut generic = machine(X87Spec::Off);
    put(&mut generic, CODE, block);
    let want = run(&mut generic, CODE, &d, 0x027F).unwrap();
    // Without the plant, check mode agrees.
    let mut check = machine(X87Spec::Check);
    put(&mut check, CODE, block);
    assert_eq!(run(&mut check, CODE, &d, 0x027F).unwrap(), want);
    // The plant: `fldcw` no longer ends the specialised run. Specialised, the results differ
    // from the generic path's (the hook is real) ...
    let mut planted = machine(X87Spec::Cw);
    planted.set_x87_spec_plant(true);
    put(&mut planted, CODE, block);
    assert_ne!(run(&mut planted, CODE, &d, 0x027F).unwrap(), want);
    // ... and check mode stops on the first specialised op under the wrong control word.
    let before = x86_jit::x87_spec_mismatches();
    let mut check = machine(X87Spec::Check);
    check.set_x87_spec_plant(true);
    put(&mut check, CODE, block);
    match run(&mut check, CODE, &d, 0x027F) {
        Err(ExecError::Host(e)) => assert!(e.contains("x87 spec mismatch"), "{e}"),
        r => panic!("expected the check to trap, got {r:?}"),
    }
    assert!(x86_jit::x87_spec_mismatches() > before);
}
