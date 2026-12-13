//! `Core.dll`'s hot math natives on the host: `FMatrix::operator*`, `FMatrix::TransformFPlane`,
//! `FMatrix::Determinant`, the two vector-by-coords transforms behind
//! `FVector::TransformVectorBy` and `TransformPointBy`, and both `FBox::operator+=`. Each is a
//! short straight run of x87 code (the boxes add six compares), called hundreds of thousands
//! of times a frame in a fight; translated, every x87 instruction is a load, an operation and a
//! store through `Cpu`.
//!
//! Each host function does what the original does, in its order: the same products and sums
//! (no reassociation, no fused multiply-add) at the translator's precision (see `x87.rs`), the
//! same values left in the x87 slots it used below TOP and their tags, the same registers and
//! the flags of its last flag-setting instruction. Memory below ESP after the return (the
//! original's locals and its scratch store into the argument slot) is dead and not written.
//!
//! The host reads all its inputs before it writes anything. A read or write that would fault,
//! a box whose argument overlaps it (the original reads and writes it in turns), and directed
//! rounding for the arithmetic ones all run a copy of the original instead, from the entry
//! state. `RS3_HLE_CHECK=1` also runs that copy on every call and compares.
//!
//! Notes on the code, in our words:
//! - `operator*(FMatrix Other)`, thiscall, `ret 0x44` (a hidden result pointer, then the
//!   matrix by value): `R[i][j]` is a sum of `Other[k][j] * this[i][k]` over k in the order
//!   1, 0, 3, 2 for the first row and 3, 2, 0, 1 for the others, each sum stored to f32; the
//!   rows go to a local and then to the result with a string copy. It leaves ECX 0, EAX the
//!   result, and the flags of its stack pointer adjustment.
//! - `TransformFPlane(const FPlane&)`: `R.j = ((x*M0j + y*M1j) + z*M2j) + w*M3j`, the four
//!   columns kept on the stack together; EDX and ECX are left holding `R.z` and `R.w`.
//! - `Determinant()`: the cofactor expansion along the first row, its 2x2 minors from the
//!   bottom rows; one minor goes through a stack local as f32 (which the epilogue then leaves
//!   in ECX). The result stays in ST0 unrounded.
//! - `Core!sub_52c0(coords, v, out)` and `sub_5240` (cdecl): `out.j = (v.x*X.j + v.y*Y.j) +
//!   v.z*Z.j` with the coords' axes X, Y, Z; `sub_5240` first subtracts the origin.
//! - `FBox::operator+=(const FVector&)` and `(const FBox&)`: a valid box takes the smaller
//!   minimum and the larger maximum per axis (an unordered pair takes the argument); an
//!   invalid box becomes the point (its corners copied as words) or the other box (seven words
//!   copied, so a valid box plus an invalid one becomes the invalid one, as in 1.60).

use x86_jit::{ExecError, HostFn, HostRet, Machine};

use super::x87::{P24, P53, Prec};
use super::identity::{self, State};
use super::{Entry, cc_of, exact_flags, jump_to_host, logic_flags};

/// A replaced function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MathFn {
    /// `FMatrix FMatrix::operator*(FMatrix)`.
    MatMul,
    /// `FPlane FMatrix::TransformFPlane(const FPlane&)`.
    TransformPlane,
    /// `float FMatrix::Determinant() const`.
    Determinant,
    /// `Core!sub_52c0`: a vector by coords' axes.
    TransformVector,
    /// `Core!sub_5240`: a point by coords (origin subtracted first).
    TransformPoint,
    /// `FBox& FBox::operator+=(const FVector&)`.
    BoxAddPoint,
    /// `FBox& FBox::operator+=(const FBox&)`.
    BoxAddBox,
}

const N: usize = 7;

impl MathFn {
    pub const ALL: [MathFn; N] = [
        MathFn::MatMul,
        MathFn::TransformPlane,
        MathFn::Determinant,
        MathFn::TransformVector,
        MathFn::TransformPoint,
        MathFn::BoxAddPoint,
        MathFn::BoxAddBox,
    ];

    /// Those installed by default: the ones whose host call costs less than the translated
    /// original. The two transforms cost about as much translated as the host function's
    /// entry alone (`tests/hle_math_cost.rs`), so they stay translated unless asked for.
    pub const DEFAULT: [MathFn; 5] = [
        MathFn::MatMul,
        MathFn::TransformPlane,
        MathFn::Determinant,
        MathFn::BoxAddPoint,
        MathFn::BoxAddBox,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// RVA in build 412's `Core.dll`.
    pub fn rva(self) -> u32 {
        self.build_412().0
    }

    /// RVA and length in build 412. Each calls nothing, reads nothing absolute and branches
    /// only inside itself (its facts are [`identity::Facts::NONE`]), so a copy runs anywhere.
    fn build_412(self) -> (u32, usize) {
        match self {
            MathFn::MatMul => (0x69d0, 0x2aa),
            MathFn::TransformPlane => (0x6f90, 0xc6),
            MathFn::Determinant => (0x7190, 0xb7),
            MathFn::TransformVector => (0x52c0, 0x68),
            MathFn::TransformPoint => (0x5240, 0x74),
            MathFn::BoxAddPoint => (0xa1f0, 0xec),
            MathFn::BoxAddBox => (0xa320, 0xd9),
        }
    }

    /// Its host code version (see `identity::Verified::host`): bump one when its host
    /// function changes.
    fn host_version(self) -> u32 {
        match self {
            MathFn::MatMul => 1,
            MathFn::TransformPlane => 1,
            MathFn::Determinant => 1,
            MathFn::TransformVector => 1,
            MathFn::TransformPoint => 1,
            MathFn::BoxAddPoint => 1,
            MathFn::BoxAddBox => 1,
        }
    }

    /// The first-use verification's name.
    fn port(self) -> String {
        format!("math.{}", self.key())
    }

    /// The `live.json` key.
    pub fn key(self) -> &'static str {
        match self {
            MathFn::MatMul => "mat_mul",
            MathFn::TransformPlane => "transform_plane",
            MathFn::Determinant => "determinant",
            MathFn::TransformVector => "transform_vector",
            MathFn::TransformPoint => "transform_point",
            MathFn::BoxAddPoint => "box_add_point",
            MathFn::BoxAddBox => "box_add_box",
        }
    }

    fn name(self) -> &'static str {
        match self {
            MathFn::MatMul => "FMatrix::operator*",
            MathFn::TransformPlane => "FMatrix::TransformFPlane",
            MathFn::Determinant => "FMatrix::Determinant",
            MathFn::TransformVector => "Core sub_52c0 (vector by coords)",
            MathFn::TransformPoint => "Core sub_5240 (point by coords)",
            MathFn::BoxAddPoint => "FBox::operator+=(FVector)",
            MathFn::BoxAddBox => "FBox::operator+=(FBox)",
        }
    }

    /// Stack argument words, and how the function returns.
    fn args(self) -> (u32, HostRet) {
        match self {
            MathFn::MatMul => (17, HostRet::RetN(0x44)),
            MathFn::TransformPlane => (2, HostRet::RetN(8)),
            MathFn::Determinant => (0, HostRet::Ret),
            MathFn::TransformVector | MathFn::TransformPoint => (3, HostRet::Ret),
            MathFn::BoxAddPoint | MathFn::BoxAddBox => (1, HostRet::RetN(4)),
        }
    }

    /// Whether its result depends on the rounding mode (the boxes only move f32 values).
    fn rounds(self) -> bool {
        !matches!(self, MathFn::BoxAddPoint | MathFn::BoxAddBox)
    }

    /// Whether the flags it leaves come from adjusting ESP: in check mode the original runs
    /// lower on the stack, so those are not compared there.
    fn esp_flags(self) -> bool {
        matches!(self, MathFn::MatMul | MathFn::TransformPlane)
    }

    fn host(self) -> HostFn {
        match self {
            MathFn::MatMul => entry::<0>,
            MathFn::TransformPlane => entry::<1>,
            MathFn::Determinant => entry::<2>,
            MathFn::TransformVector => entry::<3>,
            MathFn::TransformPoint => entry::<4>,
            MathFn::BoxAddPoint => entry::<5>,
            MathFn::BoxAddBox => entry::<6>,
        }
    }

    /// The memory it writes above ESP: (address, length).
    fn writes(self, m: &Machine) -> Option<(u32, usize)> {
        let c = m.cpu();
        let arg = |k: u32| m.mem().read_u32(c.gpr[4].wrapping_add(4 + 4 * k)).ok();
        match self {
            MathFn::MatMul => Some((arg(0)?, 64)),
            MathFn::TransformPlane => Some((arg(0)?, 16)),
            MathFn::Determinant => None,
            MathFn::TransformVector | MathFn::TransformPoint => Some((arg(2)?, 12)),
            MathFn::BoxAddPoint => Some((c.gpr[1], 0x19)),
            MathFn::BoxAddBox => Some((c.gpr[1], 0x1c)),
        }
    }
}

/// Telemetry for one function.
#[derive(Clone, Copy, Debug, Default)]
pub struct MathStats {
    pub calls: u64,
    /// Calls handed to the original (directed rounding, a fault, overlapping boxes).
    pub original: u64,
    pub checked: u64,
    pub mismatches: u64,
    /// Calls under 24-bit precision.
    pub pc24: u64,
}

#[derive(Clone, Copy)]
struct Swap {
    /// A copy of the original (every branch in it is relative and internal).
    original: u32,
    /// First-use verification: Verifying compares every call; Off runs the original (unless
    /// in check mode, which keeps comparing).
    gate: State,
    stats: MathStats,
}

struct Math {
    check: bool,
    swaps: [Option<Swap>; N],
}

/// Telemetry for each installed function.
pub fn math_stats(m: &Machine) -> Vec<(MathFn, MathStats)> {
    let Some(s) = m.ext::<Math>() else {
        return Vec::new();
    };
    MathFn::ALL
        .into_iter()
        .filter_map(|f| s.swaps[f.index()].map(|w| (f, w.stats)))
        .collect()
}

/// Where the copy of `f`'s original runs, if `f` is installed.
pub fn math_original(m: &Machine, f: MathFn) -> Option<u32> {
    m.ext::<Math>()?.swaps[f.index()].map(|w| w.original)
}

/// Replaces each function of `which` in `Core.dll` (module at `base`) when the module is build
/// 412's and the function has its facts. Returns those replaced. `check`: every call also runs
/// the original and compares.
pub fn replace_math(
    m: &mut Machine,
    base: u32,
    which: &[MathFn],
    check: bool,
) -> Result<Vec<MathFn>, ExecError> {
    let mut swaps = [None; N];
    let mut done = Vec::new();
    if !identity::image_is_412(m, base, "Core.dll") {
        m.set_ext(Math { check, swaps });
        return Ok(done);
    }
    for &f in which {
        let (rva, len) = f.build_412();
        if !identity::facts(m, base, rva, len, &identity::Facts::NONE)? {
            continue;
        }
        let code = identity::code_at(m, base + rva, len)?;
        let original = win_api::alloc_guest(m, &code)?;
        let gate = identity::begin(m, &f.port(), f.host_version(), "Core.dll", rva, &code);
        swaps[f.index()] = Some(Swap {
            original,
            gate,
            stats: MathStats::default(),
        });
        done.push(f);
    }
    m.set_ext(Math { check, swaps });
    for &f in &done {
        jump_to_host(m, base + f.rva(), f.name(), f.host())?;
    }
    Ok(done)
}

fn entry<const K: usize>(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = MathFn::ALL[K];
    let cw = m.cpu().fpu.cw;
    let pc24 = (cw >> 8) & 3 == 0;
    let (original, check, gate) = {
        let s = m.ext_mut::<Math>().expect("installed with the hook");
        let w = s.swaps[K].as_mut().expect("installed");
        w.stats.calls += 1;
        w.stats.pc24 += u64::from(pc24);
        (w.original, s.check, w.gate)
    };
    let verify = gate == State::Verifying;
    if (gate == State::Off && !check) || (f.rounds() && (cw >> 10) & 3 != 0) {
        return Ok(to_original(m, K, original));
    }
    let want = if check || verify {
        match run_original(m, f, original) {
            Ok(w) => Some(w),
            Err(e) if check => return Err(e),
        // The original faults (or cannot be read) here: while verifying, the call goes to it
        // from the entry state, as an unchecked call would; check mode reports the error.
            Err(_) => return Ok(to_original(m, K, original)),
        }
    } else {
        None
    };
    // While verifying: the entry state and the bytes the host writes, for a call that differs.
    let entry = if verify {
        let region = f.writes(m).and_then(|(a, n)| {
            let mut b = vec![0u8; n];
            m.mem().read_bytes(a, &mut b).ok().map(|()| (a, b))
        });
        Some((Entry::save(m), region))
    } else {
        None
    };
    let done = match f {
        MathFn::MatMul if pc24 => mat_mul::<P24>(m),
        MathFn::MatMul => mat_mul::<P53>(m),
        MathFn::TransformPlane if pc24 => transform_plane::<P24>(m),
        MathFn::TransformPlane => transform_plane::<P53>(m),
        MathFn::Determinant if pc24 => determinant::<P24>(m),
        MathFn::Determinant => determinant::<P53>(m),
        MathFn::TransformVector if pc24 => transform::<P24, false>(m),
        MathFn::TransformVector => transform::<P53, false>(m),
        MathFn::TransformPoint if pc24 => transform::<P24, true>(m),
        MathFn::TransformPoint => transform::<P53, true>(m),
        MathFn::BoxAddPoint => box_add::<false>(m),
        MathFn::BoxAddBox => box_add::<true>(m),
    };
    if done.is_none() {
        return Ok(to_original(m, K, original));
    }
    if let Some(want) = want {
        let got = Out::take(m, f, want.region.as_ref().map(|r| r.0));
        let s = m.ext_mut::<Math>().expect("installed");
        let w = s.swaps[K].as_mut().expect("installed");
        w.stats.checked += 1;
        let same = |o: &Out| Out {
            flags: if exact_flags() && !f.esp_flags() {
                o.flags
            } else {
                0
            },
            ..o.clone()
        };
        let equal = same(&want) == same(&got);
        if !equal {
            w.stats.mismatches += 1;
            if w.stats.mismatches <= 10 {
                eprintln!(
                    "[hle] {} differs: original {want:x?}, host {got:x?}",
                    f.name()
                );
            }
        }
        if verify {
            let g = identity::record(m, &f.port(), equal, || {
                format!("original {want:x?}, host {got:x?}")
            });
            let s = m.ext_mut::<Math>().expect("installed");
            s.swaps[K].as_mut().expect("installed").gate = g;
            if !equal && let Some((e, region)) = entry {
                // This call too gets the original's result, from the entry state.
                if let Some((a, b)) = region {
                    m.mem_mut().write_bytes(a, &b)?;
                }
                let s = m.ext_mut::<Math>().expect("installed");
                s.swaps[K].as_mut().expect("installed").stats.original += 1;
                return Ok(e.rerun(m, original));
            }
        }
    }
    Ok(f.args().1)
}

/// Goes on in the original's copy from the entry state.
fn to_original(m: &mut Machine, k: usize, original: u32) -> HostRet {
    let s = m.ext_mut::<Math>().expect("installed");
    s.swaps[k].as_mut().expect("installed").stats.original += 1;
    m.cpu_mut().eip = original;
    HostRet::Jump
}

/// What a call leaves that a caller could see (but ESP and EIP).
#[derive(Clone, PartialEq, Eq, Debug)]
struct Out {
    gpr: [u32; 8],
    flags: u32,
    st: [u64; 8],
    top: u8,
    tag: u8,
    sw: u16,
    /// The memory it writes: where, and the bytes.
    region: Option<(u32, Vec<u8>)>,
}

impl Out {
    fn take(m: &Machine, f: MathFn, at: Option<u32>) -> Out {
        let c = m.cpu();
        let region = f.writes(m).map(|(a, n)| {
            let a = at.unwrap_or(a);
            let mut b = vec![0u8; n];
            // Unreadable output only arises when the call faulted, which never gets here.
            let _ = m.mem().read_bytes(a, &mut b);
            (a, b)
        });
        Out {
            gpr: c.gpr,
            flags: c.flags & 0x8D5,
            st: c.fpu.st.map(f64::to_bits),
            top: c.fpu.top,
            tag: c.fpu.tag,
            sw: c.fpu.sw,
            region,
        }
    }
}

/// Runs the original copy on the current arguments (pushed again, below) and returns what it
/// leaves, with the registers, x87 state and the memory it writes put back as they were.
fn run_original(m: &mut Machine, f: MathFn, original: u32) -> Result<Out, ExecError> {
    let c = m.cpu();
    let (gpr, flags, fpu) = (c.gpr, c.flags, c.fpu);
    let sp = gpr[4];
    let mut args = Vec::new();
    for k in 0..f.args().0 {
        args.push(m.mem().read_u32(sp.wrapping_add(4 + 4 * k))?);
    }
    let region = f.writes(m);
    let mut before = Vec::new();
    if let Some((a, n)) = region {
        before.resize(n, 0);
        m.mem().read_bytes(a, &mut before)?;
    }
    // `call`, not `call_this`: the latter puts ECX back, and ECX is part of what is compared.
    if let Err(e) = m.call(original, &args) {
        let c = m.cpu_mut();
        c.gpr = gpr;
        c.flags = flags;
        c.fpu = fpu;
        if let Some((a, _)) = region {
            let _ = m.mem_mut().write_bytes(a, &before);
        }
        return Err(e);
    }
    let mut out = Out::take(m, f, region.map(|r| r.0));
    // ESP is put back by `call`; compare the rest.
    out.gpr[4] = gpr[4];
    let c = m.cpu_mut();
    c.gpr = gpr;
    c.flags = flags;
    c.fpu = fpu;
    if let Some((a, _)) = region {
        m.mem_mut().write_bytes(a, &before)?;
    }
    Ok(out)
}

/// The x87 stack below the entry TOP as the function uses it: values by depth (0 is the
/// first pushed), the depth now, and the deepest it went. Every value the translator
/// computes is stored to its slot, and a pop leaves the value there, so the slots used keep
/// their last values.
struct Stack<P: Prec> {
    s: [P::V; 8],
    depth: usize,
    used: usize,
}

impl<P: Prec> Stack<P> {
    #[inline(always)]
    fn new() -> Self {
        Stack {
            s: [P::v(0.0); 8],
            depth: 0,
            used: 0,
        }
    }
    #[inline(always)]
    fn at(&self, i: usize) -> usize {
        self.depth - 1 - i
    }
    #[inline(always)]
    fn st(&self, i: usize) -> P::V {
        self.s[self.at(i)]
    }
    #[inline(always)]
    fn set(&mut self, i: usize, v: P::V) {
        let k = self.at(i);
        self.s[k] = v;
    }
    #[inline(always)]
    fn push(&mut self, v: P::V) {
        self.s[self.depth] = v;
        self.depth += 1;
        self.used = self.used.max(self.depth);
    }
    /// `fld m32`
    #[inline(always)]
    fn ld(&mut self, x: f32) {
        self.push(P::v(x));
    }
    /// `fld st(i)`
    #[inline(always)]
    fn ld_st(&mut self, i: usize) {
        self.push(self.st(i));
    }
    /// `fmul m32`
    #[inline(always)]
    fn mul(&mut self, x: f32) {
        self.set(0, P::mul(self.st(0), P::v(x)));
    }
    /// `fsub m32`
    #[inline(always)]
    fn sub(&mut self, x: f32) {
        self.set(0, P::sub(self.st(0), P::v(x)));
    }
    /// `fxch st(i)`
    #[inline(always)]
    fn xch(&mut self, i: usize) {
        let (a, b) = (self.st(0), self.st(i));
        self.set(0, b);
        self.set(i, a);
    }
    /// `faddp st(i), st0`
    #[inline(always)]
    fn addp(&mut self, i: usize) {
        self.set(i, P::add(self.st(i), self.st(0)));
        self.depth -= 1;
    }
    /// `fsubp st(i), st0`: `st(i) - st0`.
    #[inline(always)]
    fn subp(&mut self, i: usize) {
        self.set(i, P::sub(self.st(i), self.st(0)));
        self.depth -= 1;
    }
    /// A 2x2 minor on the x87 stack, first product first: `a*b - c*d`.
    #[inline(always)]
    fn minor(&mut self, a: f32, b: f32, c: f32, d: f32) {
        self.ld(a);
        self.mul(b);
        self.ld(c);
        self.mul(d);
        self.subp(1);
    }
    /// `TransformFPlane`: `v` times each of a row's four elements, pushed.
    #[inline(always)]
    fn row(&mut self, v: f32, row: &[f32]) {
        self.ld(v);
        self.mul(row[0]);
        self.ld(v);
        self.mul(row[1]);
        self.ld(v);
        self.mul(row[2]);
        self.ld(v);
        self.mul(row[3]);
    }
    /// `TransformFPlane`: the four products pushed last added into the four sums below them.
    #[inline(always)]
    fn add_row(&mut self) {
        self.xch(3);
        self.addp(7);
        self.addp(4);
        self.addp(4);
        self.addp(1);
    }
    /// `fstp m32`
    #[inline(always)]
    fn stp(&mut self) -> f32 {
        let v = self.st(0);
        self.depth -= 1;
        P::f32(v)
    }
    /// Leaves the slots used (and the values still on the stack) in the machine's x87 state.
    #[inline(always)]
    fn leave(&self, m: &mut Machine) {
        let fpu = &mut m.cpu_mut().fpu;
        let top = fpu.top;
        for r in 0..self.used {
            let slot = usize::from(top.wrapping_sub(1 + r as u8) & 7);
            fpu.st[slot] = P::f64(self.s[r]);
            if r < self.depth {
                fpu.tag &= !(1 << slot);
            } else {
                fpu.tag |= 1 << slot;
            }
        }
        fpu.top = top.wrapping_sub(self.depth as u8) & 7;
    }
}

#[inline(always)]
fn read<const B: usize>(m: &Machine, at: u32) -> Option<[u8; B]> {
    let mut b = [0u8; B];
    m.mem().read_bytes(at, &mut b).ok()?;
    Some(b)
}

#[inline(always)]
fn word(b: &[u8], k: usize) -> u32 {
    u32::from_le_bytes(b[4 * k..4 * k + 4].try_into().expect("four bytes"))
}

#[inline(always)]
fn float(b: &[u8], k: usize) -> f32 {
    f32::from_bits(word(b, k))
}

#[inline(always)]
fn floats_bytes<const B: usize>(v: &[f32]) -> [u8; B] {
    let mut b = [0u8; B];
    for (k, x) in v.iter().enumerate() {
        b[4 * k..4 * k + 4].copy_from_slice(&x.to_bits().to_le_bytes());
    }
    b
}

/// The arithmetic flags `add` leaves for `a + b`.
fn add_flags(a: u32, b: u32) -> u32 {
    let r = a.wrapping_add(b);
    let mut f = logic_flags(r, 32);
    if r < a {
        f |= 0x1;
    }
    if (a ^ b ^ r) & 0x10 != 0 {
        f |= 0x10;
    }
    if (a ^ r) & (b ^ r) & 0x8000_0000 != 0 {
        f |= 0x800;
    }
    f
}

/// Sets the arithmetic flags to `f`.
#[inline(always)]
fn set_flags(m: &mut Machine, f: u32) {
    let c = m.cpu_mut();
    c.flags = (c.flags & !0x8D5) | f;
}

/// The order `operator*` sums each row's four products in.
const MUL_ORDER: [[usize; 4]; 4] = [[1, 0, 3, 2], [3, 2, 0, 1], [3, 2, 0, 1], [3, 2, 0, 1]];

fn mat_mul<P: Prec>(m: &mut Machine) -> Option<()> {
    let (this, sp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let t = read::<64>(m, this)?;
    let a = read::<68>(m, sp.wrapping_add(4))?;
    let ret = word(&a, 0);
    let t: [P::V; 16] = std::array::from_fn(|k| P::v(float(&t, k)));
    let o: [P::V; 16] = std::array::from_fn(|k| P::v(float(&a, 1 + k)));
    // Each element: one product pushed, the next pushed and added into it (`faddp st1`),
    // and so on; then stored. The slots below TOP keep the last sum and the last product.
    let mut r = [0f32; 16];
    let (mut sum, mut last) = (P::v(0.0), P::v(0.0));
    for (i, order) in MUL_ORDER.iter().enumerate() {
        for j in 0..4 {
            let p = |k: usize| P::mul(o[4 * k + j], t[4 * i + k]);
            let [k0, k1, k2, k3] = *order;
            let (p1, p2, p3) = (p(k1), p(k2), p(k3));
            sum = P::add(P::add(P::add(p(k0), p1), p2), p3);
            last = p3;
            r[4 * i + j] = P::f32(sum);
        }
    }
    m.mem_mut().write_bytes(ret, &floats_bytes::<64>(&r)).ok()?;
    leave_stale::<P>(m, &[sum, last]);
    let c = m.cpu_mut();
    c.gpr[0] = ret;
    c.gpr[1] = 0;
    set_flags(m, add_flags(sp.wrapping_sub(0x40), 0x40));
    Some(())
}

/// Leaves `v` in the empty slots just below TOP (the first nearest), as values a function
/// pushed and popped again leave there.
#[inline(always)]
fn leave_stale<P: Prec>(m: &mut Machine, v: &[P::V]) {
    let fpu = &mut m.cpu_mut().fpu;
    let top = fpu.top;
    for (d, &x) in v.iter().enumerate() {
        let slot = usize::from(top.wrapping_sub(1 + d as u8) & 7);
        fpu.st[slot] = P::f64(x);
        fpu.tag |= 1 << slot;
    }
}

fn transform_plane<P: Prec>(m: &mut Machine) -> Option<()> {
    let (this, sp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let a = read::<8>(m, sp.wrapping_add(4))?;
    let (ret, plane) = (word(&a, 0), word(&a, 1));
    let p = read::<16>(m, plane)?;
    let mx = read::<64>(m, this)?;
    let p: [f32; 4] = std::array::from_fn(|k| float(&p, k));
    let mx: [f32; 16] = std::array::from_fn(|k| float(&mx, k));
    let mut st = Stack::<P>::new();
    // x times the first row, kept on the stack; each later row's products added in.
    st.row(p[0], &mx[0..4]);
    st.row(p[1], &mx[4..8]);
    st.add_row();
    st.row(p[2], &mx[8..12]);
    st.add_row();
    st.row(p[3], &mx[12..16]);
    st.add_row();
    st.xch(3);
    let x = st.stp();
    st.xch(1);
    let y = st.stp();
    let z = st.stp();
    let w = st.stp();
    m.mem_mut()
        .write_bytes(ret, &floats_bytes::<16>(&[x, y, z, w]))
        .ok()?;
    st.leave(m);
    let c = m.cpu_mut();
    c.gpr[0] = ret;
    c.gpr[1] = w.to_bits();
    c.gpr[2] = z.to_bits();
    set_flags(m, add_flags(sp.wrapping_sub(0x14), 0x14));
    Some(())
}

fn determinant<P: Prec>(m: &mut Machine) -> Option<()> {
    let mx = read::<64>(m, m.cpu().gpr[1])?;
    let mx: [f32; 16] = std::array::from_fn(|k| float(&mx, k));
    let e = |r: usize, c: usize| mx[4 * r + c];
    let mut st = Stack::<P>::new();
    st.minor(e(2, 2), e(3, 3), e(3, 2), e(2, 3));
    st.minor(e(3, 3), e(1, 2), e(3, 2), e(1, 3));
    st.minor(e(2, 3), e(1, 2), e(2, 2), e(1, 3));
    st.minor(e(3, 3), e(0, 2), e(3, 2), e(0, 3));
    st.minor(e(2, 3), e(0, 2), e(2, 2), e(0, 3));
    st.minor(e(1, 3), e(0, 2), e(1, 2), e(0, 3));
    let local = st.stp();
    st.ld_st(4);
    st.mul(e(1, 1));
    st.ld_st(4);
    st.mul(e(2, 1));
    st.subp(1);
    st.ld_st(3);
    st.mul(e(3, 1));
    st.addp(1);
    st.mul(e(0, 0));
    st.xch(5);
    st.mul(e(0, 1));
    st.ld_st(2);
    st.mul(e(2, 1));
    st.subp(1);
    st.ld_st(1);
    st.mul(e(3, 1));
    st.addp(1);
    st.mul(e(1, 0));
    st.subp(5);
    st.xch(3);
    st.mul(e(0, 1));
    st.xch(1);
    st.mul(e(1, 1));
    st.subp(1);
    st.ld(local);
    st.mul(e(3, 1));
    st.addp(1);
    st.mul(e(2, 0));
    st.addp(3);
    st.mul(e(0, 1));
    st.xch(1);
    st.mul(e(1, 1));
    st.subp(1);
    st.ld(local);
    st.mul(e(2, 1));
    st.addp(1);
    st.mul(e(3, 0));
    st.subp(1);
    st.leave(m);
    // The local's slot is popped into ECX.
    m.cpu_mut().gpr[1] = local.to_bits();
    Some(())
}

/// `sub_52c0` (`POINT` false) and `sub_5240` (true): `out = v` (minus the origin) by the
/// coords' axes.
fn transform<P: Prec, const POINT: bool>(m: &mut Machine) -> Option<()> {
    let sp = m.cpu().gpr[4];
    let a = read::<12>(m, sp.wrapping_add(4))?;
    let (coords, v, out) = (word(&a, 0), word(&a, 1), word(&a, 2));
    let v = read::<12>(m, v)?;
    // The vector form never reads the origin; reading it can only fault where the original
    // does not, and then the original runs.
    let cb = read::<48>(m, coords)?;
    let c = |k: usize| float(&cb, k);
    let mut st = Stack::<P>::new();
    st.ld(float(&v, 0));
    st.ld(float(&v, 1));
    if POINT {
        st.ld(float(&v, 2));
        st.xch(2);
        st.sub(c(0));
        st.xch(1);
        st.sub(c(1));
        st.xch(2);
        st.sub(c(2));
        st.xch(1);
    } else {
        st.xch(1);
        st.ld(float(&v, 2));
        st.xch(1);
    }
    // ST0 x, ST1 z, ST2 y.
    st.ld_st(0);
    st.mul(c(3));
    st.ld_st(1);
    st.mul(c(6));
    st.xch(2);
    st.mul(c(9));
    st.xch(4);
    st.ld_st(0);
    st.mul(c(4));
    st.ld_st(1);
    st.mul(c(7));
    st.xch(2);
    st.mul(c(10));
    st.xch(1);
    st.addp(3);
    st.addp(5);
    st.addp(2);
    st.xch(2);
    st.ld_st(0);
    st.mul(c(5));
    st.ld_st(1);
    st.mul(c(8));
    st.xch(2);
    st.mul(c(11));
    st.xch(1);
    st.addp(4);
    st.addp(4);
    st.addp(1);
    st.xch(1);
    let x = st.stp();
    let y = st.stp();
    let z = st.stp();
    m.mem_mut()
        .write_bytes(out, &floats_bytes::<12>(&[x, y, z]))
        .ok()?;
    st.leave(m);
    m.cpu_mut().gpr[2] = coords;
    Some(())
}

/// Both `FBox::operator+=`: `BOX` false adds the point at the argument, true the box.
fn box_add<const BOX: bool>(m: &mut Machine) -> Option<()> {
    let (this, sp) = (m.cpu().gpr[1], m.cpu().gpr[4]);
    let arg = m.mem().read_u32(sp.wrapping_add(4)).ok()?;
    let b = read::<28>(m, this)?;
    // The original reads and writes in turns: an argument overlapping the box runs it.
    let (blen, alen) = if BOX { (0x1c, 0x1c) } else { (0x19, 12) };
    let overlap = arg < this.wrapping_add(blen) && this < arg.wrapping_add(alen);
    if overlap || arg.checked_add(alen).is_none() || this.checked_add(blen).is_none() {
        return None;
    }
    // Reading more than the original would can only fault where it does not: then the
    // original runs, which is right either way.
    let o = read::<28>(m, arg)?;
    let valid = b[0x18] != 0 && (!BOX || o[0x18] != 0);
    if !valid {
        // An invalid box becomes the other box (seven words, `rep movsd`: ECX ends 0) or the
        // point (copied as words to the maximum, then to the minimum).
        if BOX {
            m.mem_mut().write_bytes(this, &o).ok()?;
            m.cpu_mut().gpr[1] = 0;
        } else {
            let mut w = [0u8; 0x19];
            w[..12].copy_from_slice(&o[..12]);
            w[12..24].copy_from_slice(&o[..12]);
            w[0x18] = 1;
            m.mem_mut().write_bytes(this, &w).ok()?;
        }
        let c = m.cpu_mut();
        c.gpr[0] = this;
        c.gpr[2] = this;
        // A test of the flag byte, which is zero.
        set_flags(m, logic_flags(0, 8));
        return Some(());
    }
    // Per axis: the argument then the box's value pushed, the box's value compared with it
    // and popped, and the one kept stored (the argument from the stack, or the box's value
    // again from the scratch store).
    let mut w = [0u8; 24];
    let mut last = (0.0, 0.0, 0);
    for k in 0..6 {
        let a = if BOX { k } else { k % 3 };
        let (bv, av) = (f64::from(float(&b, k)), f64::from(float(&o, a)));
        let cc = cc_of(bv, av);
        let take_arg = if k < 3 {
            // Greater or unordered.
            cc == 0 || cc == 0x4500
        } else {
            // Less or unordered.
            cc & 0x100 != 0
        };
        let kept = if take_arg { av } else { bv };
        w[4 * k..4 * k + 4].copy_from_slice(&(kept as f32).to_bits().to_le_bytes());
        last = (kept, bv, cc);
    }
    m.mem_mut().write_bytes(this, &w).ok()?;
    let (kept, bv, cc) = last;
    let c = m.cpu_mut();
    let fpu = &mut c.fpu;
    let top = fpu.top;
    for (d, v) in [kept, bv].into_iter().enumerate() {
        let slot = usize::from(top.wrapping_sub(1 + d as u8) & 7);
        fpu.st[slot] = v;
        fpu.tag |= 1 << slot;
    }
    fpu.sw = (fpu.sw & !0x4500) | cc;
    c.gpr[0] = this;
    c.gpr[2] = if BOX { this } else { arg };
    set_flags(m, logic_flags(u32::from(cc & 0x100 != 0), 8));
    Some(())
}
