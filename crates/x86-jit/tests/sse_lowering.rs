//! The SSE lowering (inline IR, guarded inline fast paths and the pure-value helpers) against
//! the legacy `Cpu` helper (`RS3_SSE_LEGACY=1`), which `tests/sse.rs` checks against this host's
//! own SSE hardware. Every supported instruction runs on both paths over edge values, random
//! operands and MXCSR states (rounding modes, FTZ/DAZ, sticky flags set and clear, unmasked
//! exceptions), and everything the guest can see must agree bit for bit: the XMM, MMX and
//! general registers, EFLAGS, MXCSR, memory written, and the error a run stops with.

use guest_mem::{GuestMemory, Prot};
use iced_x86::Mnemonic;
use iced_x86::code_asm::*;
use x86_jit::{Machine, sse_mnemonics};

const CODE: u32 = 0x0040_0000;
const DATA: u32 = 0x0041_0000;
const DATA_SIZE: u32 = 0x1_0000;
const A: u32 = DATA; // xmm0, mm0, eax, ebx
const B: u32 = DATA + 16; // xmm1, mm1, ecx; the memory operand
const OUT: u32 = DATA + 32; // xmm0, xmm1 after
const CSR_IN: u32 = DATA + 64;
const CSR_OUT: u32 = DATA + 68;
const FL_IN: u32 = DATA + 72;
const FL_OUT: u32 = DATA + 76;
const GPR_OUT: u32 = DATA + 80; // eax, ecx, edx, ebx
const MM_OUT: u32 = DATA + 96;
const MOUT: u32 = DATA + 0x100; // a memory destination
const U: u32 = DATA + 0x204; // B's bytes again, 4-byte aligned only
const EDGE: u32 = DATA + DATA_SIZE - 8; // 16 bytes from here cross into an unmapped page
/// What `edx` holds across the instruction: written by the block, so kept in a host register
/// across a pure helper call and flushed around a `Cpu` one.
const SENTINEL: u32 = 0x1234_5678;
/// The arithmetic flags, as `popfd` sets them before the instruction (half the runs).
const ARITH: u32 = 0x8D5;

type V = [u32; 4];
type Body = fn(&mut CodeAssembler) -> Result<(), IcedError>;

#[derive(Debug, PartialEq, Eq)]
struct Out {
    run: Result<(), String>,
    xmm: [V; 2],
    mm0: u64,
    gpr: [u32; 4],
    flags: u32,
    mxcsr: u32,
    mout: V,
    /// The machine's own state after (also after a failed run).
    cpu_xmm: [V; 2],
    cpu_mxcsr: u32,
}

fn rig(legacy: bool, body: Body) -> Machine {
    let mut mem = GuestMemory::new().unwrap();
    mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
    mem.map(DATA, DATA_SIZE, Prot::RW).unwrap();
    let mut m = Machine::new(mem).unwrap();
    m.set_sse_fast(x86_jit::SseFast::Off); // the exact-flags lowering is what these test
    m.set_sse_legacy(legacy);
    let mut c = CodeAssembler::new(32).unwrap();
    c.ldmxcsr(dword_ptr(CSR_IN)).unwrap();
    c.movups(xmm0, xmmword_ptr(A)).unwrap();
    c.movups(xmm1, xmmword_ptr(B)).unwrap();
    c.movq(mm0, qword_ptr(A)).unwrap();
    c.movq(mm1, qword_ptr(B)).unwrap();
    c.mov(eax, dword_ptr(A)).unwrap();
    c.mov(ecx, dword_ptr(B)).unwrap();
    c.mov(edx, SENTINEL).unwrap();
    c.mov(ebx, dword_ptr(A + 4)).unwrap();
    c.push(dword_ptr(FL_IN)).unwrap();
    c.popfd().unwrap();
    body(&mut c).unwrap();
    c.pushfd().unwrap();
    c.pop(dword_ptr(FL_OUT)).unwrap();
    c.stmxcsr(dword_ptr(CSR_OUT)).unwrap();
    c.movups(xmmword_ptr(OUT), xmm0).unwrap();
    c.movups(xmmword_ptr(OUT + 16), xmm1).unwrap();
    c.mov(dword_ptr(GPR_OUT), eax).unwrap();
    c.mov(dword_ptr(GPR_OUT + 4), ecx).unwrap();
    c.mov(dword_ptr(GPR_OUT + 8), edx).unwrap();
    c.mov(dword_ptr(GPR_OUT + 12), ebx).unwrap();
    c.movq(qword_ptr(MM_OUT), mm0).unwrap();
    c.emms().unwrap();
    c.ret().unwrap();
    let bytes = c.assemble(u64::from(CODE)).unwrap();
    m.mem_mut().write_bytes(CODE, &bytes).unwrap();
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

fn run(m: &mut Machine, a: V, b: V, csr: u32, flags: u32) -> Out {
    write_v(m, A, a);
    write_v(m, B, b);
    write_v(m, U, b);
    write_v(m, EDGE - 8, b);
    m.mem_mut().write_u32(EDGE, b[0]).unwrap();
    m.mem_mut().write_u32(EDGE + 4, b[1]).unwrap();
    write_v(m, MOUT, [0xA5A5_A5A5; 4]);
    write_v(m, OUT, [0xDEAD_BEEF; 4]);
    write_v(m, OUT + 16, [0xDEAD_BEEF; 4]);
    m.mem_mut().write_u32(CSR_IN, csr).unwrap();
    m.mem_mut().write_u32(CSR_OUT, 0xDEAD_BEEF).unwrap();
    m.mem_mut().write_u32(FL_IN, flags | 0x202).unwrap();
    m.mem_mut().write_u32(FL_OUT, 0xDEAD_BEEF).unwrap();
    for k in 0..4 {
        m.mem_mut().write_u32(GPR_OUT + 4 * k, 0xDEAD_BEEF).unwrap();
    }
    let r = m.call(CODE, &[]).map(|_| ()).map_err(|e| e.to_string());
    let mut mm = [0u8; 8];
    m.mem().read_bytes(MM_OUT, &mut mm).unwrap();
    Out {
        run: r,
        xmm: [read_v(m, OUT), read_v(m, OUT + 16)],
        mm0: u64::from_le_bytes(mm),
        gpr: std::array::from_fn(|k| m.mem().read_u32(GPR_OUT + 4 * k as u32).unwrap()),
        flags: m.mem().read_u32(FL_OUT).unwrap(),
        mxcsr: m.mem().read_u32(CSR_OUT).unwrap(),
        mout: read_v(m, MOUT),
        cpu_xmm: [m.cpu().xmm[0], m.cpu().xmm[1]],
        cpu_mxcsr: m.cpu().mxcsr,
    }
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

    fn u32(&mut self) -> u32 {
        (self.next() >> 32) as u32
    }

    /// A float with exponent field in `lo..=hi` and a random sign and mantissa.
    fn float(&mut self, lo: u32, hi: u32) -> u32 {
        let r = self.u32();
        let e = lo + (self.u32() % (hi - lo + 1));
        (r & 0x807F_FFFF) | (e << 23)
    }
}

/// Floats (and integers, for the conversions) at the awkward places: signed zeros, denormals,
/// the normal boundary, infinities, quiet and signalling NaNs, the integer range limits,
/// rounding ties, extremes.
const VALUES: &[u32] = &[
    0x0000_0000, // +0
    0x8000_0000, // -0, i32::MIN
    0x3F80_0000, // 1
    0xBF80_0000, // -1
    0x3FC0_0000, // 1.5
    0xC010_0000, // -2.25
    0x40E0_0000, // 7
    0x3DCC_CCCD, // 0.1
    0x3EAA_AAAB, // 1/3
    0x3F00_0000, // 0.5
    0xBF00_0000, // -0.5
    0x4020_0000, // 2.5
    0x4060_0000, // 3.5
    0xC020_0000, // -2.5
    0x0000_0001, // smallest denormal
    0x0040_0000, // denormal
    0x807F_FFFF, // largest negative denormal
    0x0080_0000, // smallest normal
    0x8080_0001, // just past it, negative
    0x0100_0000, // 2^-125
    0x1F80_0000, // 2^-64
    0x2000_0001, // 2^-63, odd
    0x5F80_0000, // 2^64
    0x5F7F_FFFF, // just under 2^64
    0x7F00_0000, // 2^127
    0x7F7F_FFFF, // f32::MAX
    0xFF7F_FFFF, // f32::MIN
    0x7F80_0000, // +inf
    0xFF80_0000, // -inf
    0x7FC0_1234, // QNaN with payload
    0xFFC0_0000, // the default NaN
    0x7F80_0001, // SNaN
    0xFF81_2345, // negative SNaN with payload
    0x4F00_0000, // 2^31
    0xCF00_0000, // -2^31
    0x4EFF_FFFF, // the largest float under 2^31
    0xCF00_0001, // just under -2^31
    0x4B00_0001, // 2^23 + 1
    0x4AFF_FFFF, // 2^23 - 0.5
    0x0100_0001, // 16777217 as an integer
    0x7FFF_FFFF, // i32::MAX, a NaN
    0xFFFF_FFFF, // -1, a NaN
    0x0000_0003, // 3 as an integer
    0x4B7F_FFFF, // 2^24 - 1
];

/// Operand quads: every pair of [`VALUES`] in lane 0 (the other lanes rotated through them),
/// then random normal quads (the inline fast paths), quads whose products and quotients land
/// near the underflow and overflow limits, and random bit patterns.
fn quads(seed: u64) -> Vec<(V, V)> {
    let n = VALUES.len();
    let v = |k: usize| VALUES[k % n];
    let mut out = Vec::new();
    for i in 0..n {
        for j in 0..n {
            out.push((
                [v(i), v(i + 1), v(i + 2), v(i + 3)],
                [v(j), v(j + 3), v(j + 5), v(j + 7)],
            ));
        }
    }
    let mut r = Rng(seed | 1);
    for _ in 0..400 {
        let a = std::array::from_fn(|_| r.float(100, 154));
        let b = std::array::from_fn(|_| r.float(100, 154));
        out.push((a, b));
    }
    for _ in 0..300 {
        // Exponent sums (products) or differences (quotients) near the limits.
        let mut a = [0; 4];
        let mut b = [0; 4];
        for k in 0..4 {
            let ea = 1 + r.u32() % 253;
            let target = if r.u32().is_multiple_of(2) { 0 } else { 254 } as i64;
            let d = (r.u32() % 7) as i64 - 3;
            let eb = if r.u32().is_multiple_of(2) {
                target + 127 - i64::from(ea) + d // product
            } else {
                i64::from(ea) - target + 127 + d // quotient
            };
            let eb = eb.clamp(0, 254) as u32;
            a[k] = (r.u32() & 0x807F_FFFF) | (ea << 23);
            b[k] = (r.u32() & 0x807F_FFFF) | (eb << 23);
        }
        out.push((a, b));
    }
    for _ in 0..200 {
        out.push((
            std::array::from_fn(|_| r.u32()),
            std::array::from_fn(|_| r.u32()),
        ));
    }
    out
}

/// MXCSR states: flags clear and set, every rounding mode, FTZ and DAZ, and unmasked
/// exceptions (ZE; PE with PE already set; all).
const CSRS: &[u32] = &[
    0x1F80, 0x1FBF, 0x1FA2, 0x3FA0, 0x5FA0, 0x7FA0, 0x9FE0, 0x1FE0, 0x1DA0, 0x0FA0, 0x0020,
    0x1F81,
];
/// The state a running game is in: default control, the inexact flag already set.
const RUNNING: u32 = 0x1FA0;

/// Runs `body` on both paths over every quad, at [`RUNNING`] and at one of [`CSRS`], with the
/// arithmetic flags clear and set; returns the number of compared runs.
fn check(what: &str, body: Body) -> usize {
    let mut legacy = rig(true, body);
    let mut lowered = rig(false, body);
    let mut n = 0;
    for (k, (a, b)) in quads(what.len() as u64 * 7919).into_iter().enumerate() {
        for csr in [RUNNING, CSRS[k % CSRS.len()]] {
            let flags = if k % 2 == 0 { 0 } else { ARITH };
            let want = run(&mut legacy, a, b, csr, flags);
            let got = run(&mut lowered, a, b, csr, flags);
            assert_eq!(
                got, want,
                "{what}: a={a:08x?} b={b:08x?} csr={csr:#06x} flags={flags:#x}"
            );
            n += 1;
        }
    }
    n
}

macro_rules! cases {
    ($($m:ident $name:expr => |$c:ident| $e:expr;)*) => {
        vec![$((Mnemonic::$m, $name, (|$c: &mut CodeAssembler| $e) as Body)),*]
    };
}

/// Every instruction form the lifter supports: register and memory sources, memory
/// destinations, the same register on both sides, unaligned and page-crossing accesses.
fn all_cases() -> Vec<(Mnemonic, &'static str, Body)> {
    let mut v = cases! {
        Movaps "movaps r" => |c| c.movaps(xmm0, xmm1);
        Movaps "movaps m" => |c| c.movaps(xmm0, xmmword_ptr(B));
        Movaps "movaps st" => |c| c.movaps(xmmword_ptr(MOUT), xmm1);
        Movaps "movaps unaligned" => |c| c.movaps(xmm0, xmmword_ptr(U));
        Movups "movups r" => |c| c.movups(xmm0, xmm1);
        Movups "movups unaligned" => |c| c.movups(xmm0, xmmword_ptr(U));
        Movups "movups st unaligned" => |c| c.movups(xmmword_ptr(MOUT + 4), xmm1);
        Movups "movups crossing" => |c| c.movups(xmm0, xmmword_ptr(EDGE));
        Movups "movups st crossing" => |c| c.movups(xmmword_ptr(EDGE), xmm1);
        Movntps "movntps" => |c| c.movntps(xmmword_ptr(MOUT), xmm1);
        Movss "movss r" => |c| c.movss(xmm0, xmm1);
        Movss "movss m" => |c| c.movss(xmm0, dword_ptr(B));
        Movss "movss st" => |c| c.movss(dword_ptr(MOUT), xmm1);
        Movss "movss m edge" => |c| c.movss(xmm0, dword_ptr(EDGE + 4));
        Movsd "movsd r" => |c| c.movsd_2(xmm0, xmm1);
        Movsd "movsd m" => |c| c.movsd_2(xmm0, qword_ptr(B));
        Movsd "movsd st" => |c| c.movsd_2(qword_ptr(MOUT), xmm1);
        Movsd "movsd m edge" => |c| c.movsd_2(xmm0, qword_ptr(EDGE + 4));
        Movlps "movlps m" => |c| c.movlps(xmm0, qword_ptr(B));
        Movlps "movlps st" => |c| c.movlps(qword_ptr(MOUT), xmm1);
        Movhps "movhps m" => |c| c.movhps(xmm0, qword_ptr(B));
        Movhps "movhps st" => |c| c.movhps(qword_ptr(MOUT), xmm1);
        Movhps "movhps m crossing" => |c| c.movhps(xmm0, qword_ptr(EDGE + 4));
        Movhlps "movhlps" => |c| c.movhlps(xmm0, xmm1);
        Movhlps "movhlps same" => |c| c.movhlps(xmm1, xmm1);
        Movlhps "movlhps" => |c| c.movlhps(xmm0, xmm1);
        Movmskps "movmskps" => |c| c.movmskps(eax, xmm1);
        Movmskps "movmskps edx" => |c| c.movmskps(edx, xmm0);
        Ldmxcsr "ldmxcsr" => |c| { c.ldmxcsr(dword_ptr(B))?; c.addps(xmm0, xmm1) };
        Stmxcsr "stmxcsr" => |c| { c.addss(xmm0, xmm1)?; c.stmxcsr(dword_ptr(MOUT)) };
        Andps "andps r" => |c| c.andps(xmm0, xmm1);
        Andps "andps m" => |c| c.andps(xmm0, xmmword_ptr(B));
        Andnps "andnps r" => |c| c.andnps(xmm0, xmm1);
        Andnps "andnps m" => |c| c.andnps(xmm0, xmmword_ptr(B));
        Orps "orps r" => |c| c.orps(xmm0, xmm1);
        Orps "orps m" => |c| c.orps(xmm0, xmmword_ptr(B));
        Xorps "xorps r" => |c| c.xorps(xmm0, xmm1);
        Xorps "xorps m" => |c| c.xorps(xmm0, xmmword_ptr(B));
        Xorps "xorps same" => |c| c.xorps(xmm1, xmm1);
        Unpcklps "unpcklps r" => |c| c.unpcklps(xmm0, xmm1);
        Unpcklps "unpcklps m" => |c| c.unpcklps(xmm0, xmmword_ptr(B));
        Unpckhps "unpckhps r" => |c| c.unpckhps(xmm0, xmm1);
        Unpckhps "unpckhps m" => |c| c.unpckhps(xmm0, xmmword_ptr(B));
        Unpckhps "unpckhps unaligned" => |c| c.unpckhps(xmm0, xmmword_ptr(U));
        Cvtsi2ss "cvtsi2ss r" => |c| c.cvtsi2ss(xmm0, ecx);
        Cvtsi2ss "cvtsi2ss m" => |c| c.cvtsi2ss(xmm0, dword_ptr(B));
        Cvtss2si "cvtss2si r" => |c| c.cvtss2si(eax, xmm1);
        Cvtss2si "cvtss2si m" => |c| c.cvtss2si(eax, dword_ptr(B));
        Cvttss2si "cvttss2si r" => |c| c.cvttss2si(eax, xmm1);
        Cvttss2si "cvttss2si m" => |c| c.cvttss2si(edx, dword_ptr(B));
        Cvtpi2ps "cvtpi2ps r" => |c| c.cvtpi2ps(xmm0, mm1);
        Cvtpi2ps "cvtpi2ps m" => |c| c.cvtpi2ps(xmm0, qword_ptr(B));
        Cvtps2pi "cvtps2pi r" => |c| c.cvtps2pi(mm0, xmm1);
        Cvtps2pi "cvtps2pi m" => |c| c.cvtps2pi(mm0, qword_ptr(B));
        Cvttps2pi "cvttps2pi r" => |c| c.cvttps2pi(mm0, xmm1);
        Cvttps2pi "cvttps2pi m" => |c| c.cvttps2pi(mm0, qword_ptr(B));
        Comiss "comiss r" => |c| c.comiss(xmm0, xmm1);
        Comiss "comiss m" => |c| c.comiss(xmm0, dword_ptr(B));
        Ucomiss "ucomiss r" => |c| c.ucomiss(xmm0, xmm1);
        Ucomiss "ucomiss m" => |c| c.ucomiss(xmm0, dword_ptr(B));
    };
    // The arithmetic: packed (register, memory, same register) and scalar (register, memory).
    macro_rules! arith {
        ($($p:ident $pn:ident $s:ident $sn:ident),*) => {
            v.extend(cases! {$(
                $p concat!(stringify!($pn), " r") => |c| c.$pn(xmm0, xmm1);
                $p concat!(stringify!($pn), " m") => |c| c.$pn(xmm0, xmmword_ptr(B));
                $p concat!(stringify!($pn), " same") => |c| c.$pn(xmm1, xmm1);
                $s concat!(stringify!($sn), " r") => |c| c.$sn(xmm0, xmm1);
                $s concat!(stringify!($sn), " m") => |c| c.$sn(xmm0, dword_ptr(B));
            )*});
        };
    }
    arith!(
        Addps addps Addss addss,
        Subps subps Subss subss,
        Mulps mulps Mulss mulss,
        Divps divps Divss divss,
        Minps minps Minss minss,
        Maxps maxps Maxss maxss,
        Sqrtps sqrtps Sqrtss sqrtss,
        Rcpps rcpps Rcpss rcpss,
        Rsqrtps rsqrtps Rsqrtss rsqrtss
    );
    // Shuffles and compares, over immediates (compare predicates past 7 alias 0-7).
    macro_rules! imm {
        ($m:ident $f:ident $mem:ident $($k:literal)*) => {
            v.extend(cases! {$(
                $m concat!(stringify!($f), " r ", $k) => |c| c.$f(xmm0, xmm1, $k);
                $m concat!(stringify!($f), " m ", $k) => |c| c.$f(xmm0, $mem(B), $k);
            )*});
        };
    }
    imm!(Shufps shufps xmmword_ptr 0x00 0x1B 0x44 0xE4 0x4E 0xB1 0xFF 0x93);
    imm!(Cmpps cmpps xmmword_ptr 0 1 2 3 4 5 6 7 13);
    imm!(Cmpss cmpss dword_ptr 0 1 2 3 4 5 6 7 9);
    v.extend(cases! {
        Shufps "shufps same" => |c| c.shufps(xmm1, xmm1, 0x1B);
        Cmpps "cmpps same" => |c| c.cmpps(xmm1, xmm1, 1);
    });
    v
}

#[test]
fn every_supported_mnemonic_is_covered() {
    let mut tested: Vec<Mnemonic> = all_cases().iter().map(|c| c.0).collect();
    tested.sort_by_key(|&m| m as u32);
    tested.dedup();
    let mut lifted = sse_mnemonics().to_vec();
    lifted.sort_by_key(|&m| m as u32);
    assert_eq!(tested, lifted);
}

#[test]
fn every_form_matches_the_legacy_helper() {
    let mut n = 0;
    for (_, what, body) in all_cases() {
        n += check(what, body);
    }
    eprintln!("{n} runs compared");
}

/// A vertex-transform-shaped loop (the hot SSE code in the game: broadcast with `shufps`,
/// `mulps`/`addps`/`subps` on four lanes, `movaps` loads and stores, half moves), with GPR work
/// (the loop counter, pointer steps, an accumulator) live across every SSE instruction, and a
/// `comiss`-driven branch. Both paths must produce the same output and registers.
#[test]
fn transform_kernel_matches_the_legacy_helper() {
    const MAT: u32 = DATA + 0x400;
    const SRC: u32 = DATA + 0x800;
    const DST: u32 = DATA + 0xC00;
    const N: u32 = 24;
    let build = |legacy: bool| {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(CODE, 0x1_0000, Prot::RX).unwrap();
        mem.map(DATA, DATA_SIZE, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        m.set_sse_fast(x86_jit::SseFast::Off);
        m.set_sse_legacy(legacy);
        let mut c = CodeAssembler::new(32).unwrap();
        let mut top = c.create_label();
        let mut skip = c.create_label();
        c.ldmxcsr(dword_ptr(CSR_IN)).unwrap();
        c.mov(esi, SRC).unwrap();
        c.mov(edi, DST).unwrap();
        c.mov(ecx, N).unwrap();
        c.xor(ebx, ebx).unwrap();
        c.movaps(xmm4, xmmword_ptr(MAT)).unwrap();
        c.movaps(xmm5, xmmword_ptr(MAT + 16)).unwrap();
        c.movaps(xmm6, xmmword_ptr(MAT + 32)).unwrap();
        c.movaps(xmm7, xmmword_ptr(MAT + 48)).unwrap();
        c.set_label(&mut top).unwrap();
        c.movaps(xmm0, xmmword_ptr(esi)).unwrap();
        c.movaps(xmm1, xmm0).unwrap();
        c.movaps(xmm2, xmm0).unwrap();
        c.movaps(xmm3, xmm0).unwrap();
        c.shufps(xmm0, xmm0, 0x00).unwrap();
        c.add(ebx, ecx).unwrap();
        c.shufps(xmm1, xmm1, 0x55).unwrap();
        c.shufps(xmm2, xmm2, 0xAA).unwrap();
        c.rol(ebx, 3).unwrap();
        c.shufps(xmm3, xmm3, 0xFF).unwrap();
        c.mulps(xmm0, xmm4).unwrap();
        c.mulps(xmm1, xmm5).unwrap();
        c.mulps(xmm2, xmm6).unwrap();
        c.mulps(xmm3, xmm7).unwrap();
        c.addps(xmm0, xmm1).unwrap();
        c.xor(ebx, 0x5A5A).unwrap();
        c.addps(xmm0, xmm2).unwrap();
        c.subps(xmm0, xmm3).unwrap();
        c.movaps(xmmword_ptr(edi), xmm0).unwrap();
        c.movss(xmm1, dword_ptr(esi + 4)).unwrap();
        c.mulss(xmm1, xmm1).unwrap();
        c.addss(xmm1, xmm0).unwrap();
        c.movhlps(xmm2, xmm0).unwrap();
        c.movlhps(xmm2, xmm1).unwrap();
        c.movlps(qword_ptr(edi + 16), xmm2).unwrap();
        c.movhps(qword_ptr(edi + 24), xmm2).unwrap();
        c.comiss(xmm1, xmm4).unwrap();
        c.jb(skip).unwrap();
        c.inc(ebx).unwrap();
        c.set_label(&mut skip).unwrap();
        c.rcpss(xmm3, xmm1).unwrap();
        c.movss(dword_ptr(edi + 32), xmm3).unwrap();
        c.add(esi, 16).unwrap();
        c.add(edi, 48).unwrap();
        c.dec(ecx).unwrap();
        c.jnz(top).unwrap();
        c.stmxcsr(dword_ptr(CSR_OUT)).unwrap();
        c.mov(dword_ptr(GPR_OUT), ebx).unwrap();
        c.mov(dword_ptr(GPR_OUT + 4), esi).unwrap();
        c.mov(dword_ptr(GPR_OUT + 8), edi).unwrap();
        c.ret().unwrap();
        let bytes = c.assemble(u64::from(CODE)).unwrap();
        m.mem_mut().write_bytes(CODE, &bytes).unwrap();
        m
    };
    let mut legacy = build(true);
    let mut lowered = build(false);
    let mut r = Rng(0x5EED);
    for round in 0..40 {
        let csr = if round % 3 == 0 { CSRS[round % CSRS.len()] } else { RUNNING };
        let mat: Vec<u32> = (0..16).map(|_| r.float(110, 140)).collect();
        let src: Vec<u32> = (0..4 * N)
            .map(|k| {
                if round % 5 == 4 && k % 9 == 0 {
                    VALUES[(r.u32() as usize) % VALUES.len()]
                } else {
                    r.float(100, 150)
                }
            })
            .collect();
        let mut outs = Vec::new();
        for m in [&mut legacy, &mut lowered] {
            for (k, x) in mat.iter().enumerate() {
                m.mem_mut().write_u32(MAT + 4 * k as u32, *x).unwrap();
            }
            for (k, x) in src.iter().enumerate() {
                m.mem_mut().write_u32(SRC + 4 * k as u32, *x).unwrap();
            }
            m.mem_mut().write_u32(CSR_IN, csr).unwrap();
            let run = m.call(CODE, &[]).map(|_| ()).map_err(|e| e.to_string());
            let mut dst = vec![0u8; (48 * N) as usize];
            m.mem().read_bytes(DST, &mut dst).unwrap();
            let gpr: Vec<u32> =
                (0..3).map(|k| m.mem().read_u32(GPR_OUT + 4 * k).unwrap()).collect();
            outs.push((run, dst, gpr, m.mem().read_u32(CSR_OUT).unwrap(), m.cpu().xmm));
        }
        assert_eq!(outs[0], outs[1], "round {round} csr {csr:#x}");
    }
}

/// `rig` with the guard-light arithmetic (`RS3_SSE_FAST`) on.
fn rig_fast(fast: x86_jit::SseFast, body: Body) -> Machine {
    let mut m = rig(false, body);
    m.set_sse_fast(fast);
    m
}

/// The sticky exception flags of MXCSR (bits 0 to 5): the one thing the fast lowering does not
/// keep for its inline forms.
fn without_sticky(what: &str, mut o: Out) -> Out {
    o.mxcsr &= !0x3F;
    o.cpu_mxcsr &= !0x3F;
    if what == "stmxcsr" {
        o.mout[0] &= !0x3F; // the case stores MXCSR itself
    }
    o
}

/// Both fast modes give what the legacy helper gives, bit for bit, in everything but the
/// sticky flags: registers, EFLAGS, memory, the control bits of MXCSR and the error a run stops
/// with, over the same edge values, MXCSR states and operands as `every_form_matches_the_legacy_helper`.
#[test]
fn fast_modes_match_the_legacy_helper_except_the_sticky_flags() {
    let mut n = 0;
    for (_, what, body) in all_cases() {
        let mut legacy = rig(true, body);
        let mut on = rig_fast(x86_jit::SseFast::On, body);
        let mut check = rig_fast(x86_jit::SseFast::Check, body);
        for (k, (a, b)) in quads(what.len() as u64 * 7919).into_iter().enumerate() {
            for csr in [RUNNING, CSRS[k % CSRS.len()]] {
                let flags = if k % 2 == 0 { 0 } else { ARITH };
                let want = without_sticky(what, run(&mut legacy, a, b, csr, flags));
                let got = without_sticky(what, run(&mut on, a, b, csr, flags));
                assert_eq!(got, want, "on: {what}: a={a:08x?} b={b:08x?} csr={csr:#06x}");
                let got = without_sticky(what, run(&mut check, a, b, csr, flags));
                assert_eq!(got, want, "check: {what}: a={a:08x?} b={b:08x?} csr={csr:#06x}");
                n += 1;
            }
        }
    }
    assert_eq!(x86_jit::sse_fast_mismatches(), 0, "inline results that differed from the helper's");
    eprintln!("{n} runs compared");
}
