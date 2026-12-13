//! `Engine.dll`'s CPU skinning (+0x138ce0), the top function of an in-mission frame: its vertex
//! stream loop (+0x139058 to +0x139cb9) on the host. Translated, every x87 instruction of the
//! loop is a load, an op and a store through `Cpu`, and the weights (28-bit integers, not f32
//! values) send each multiply under 24-bit precision out to the exact `x87` helper.
//!
//! The function first builds one 0x30-byte transform per bone (origin, then three axes) with
//! Core's `FVector` operators and `TArray`s, then runs the loop over the LOD's influence
//! stream, then copies the result into the mesh's cache. Only the loop is replaced: it calls
//! nothing but `FVector`'s empty constructor, while the parts around it allocate.
//!
//! The stream is a run of 32-bit words ending in `0xFFFFFFFF`. A vertex starts with a word
//! whose top nibble says what it is; its low 12 bits are a bone's offset in the transforms in
//! units of 8 bytes, and its low 28 bits (bone bits included) times 2^-28 are the weight:
//! - `0`, `8`: one bone, no weight. 1 word.
//! - `1`, `9`: two bones, each weighted; the second bone and weight are the next word. 2 words.
//! - `2`-`7`, `A`-`E`: 3-8 bones (`(nibble & 7) + 1`), one word each. The first is weighted and
//!   stored to f32 like the others; the rest stay on the x87 stack and are added into f32 sums.
//! - `F`: a copy of the position and normal cached earlier, at float index `low 28 bits`.
//!
//! Two words of texture coordinates follow each vertex. Vertices with the top bit set (8, 9,
//! A-E) also append their position and normal to the cache. Each vertex takes the next
//! 16-byte point (position and a 10:10:10 normal, each part minus 511) unless it is a copy,
//! and writes 32 bytes of output: position, normal, texture coordinates.
//!
//! Each transformed component is `((a.z*v.z + a.y*v.y) + a.x*v.x)` (plus the origin for a
//! position) as the x87 code sums it. The host keeps that order and the translator's
//! precision: under 24-bit precision every result is an f32 (and f32 arithmetic gives the same
//! correctly rounded values as the translator's f64 operation rounded to f32), otherwise f64,
//! with every store to memory rounded to f32. Directed rounding runs the original.
//!
//! The host also leaves what the loop leaves: the registers, the frame's locals, the x87
//! stack slots it used (their values and empty tags) and the flags of its last `cmp`.

use x86_jit::{ExecError, HostRet, Machine};

use super::x87::{P24, P53, Prec};
use super::identity::{self, State};
use super::{Entry, exact_flags, jump_to_host};

/// The loop's first instruction and the one after its exit, as RVAs.
const LOOP: u32 = 0x13_9058;
const END: u32 = 0x13_9cb9;
const LEN: usize = (END - LOOP) as usize;
/// The bytes the gate covers: the loop, then the 0x23 bytes it exits to (the cycle stat and
/// the reload of the second argument, up to +0x139cdc), which run on the state the host leaves.
const GUARDED: usize = LEN + 0x23;
/// The `FVector::FVector()` import slot, the weight scale, and the cycle stat's two globals.
const IMP_VECTOR_CTOR: u32 = 0x22_90ec;
const SCALE: u32 = 0x25_d640;
const STAT: [u32; 2] = [0x49_96f8, 0x49_9554];
/// Offsets of the weight scale's address (six `fmul m32`).
const SCALE_AT: [usize; 6] = [574, 610, 1647, 1661, 2326, 2706];
/// Offsets of the `FVector::FVector()` import cell's address (eleven `call [m32]`).
const CTOR_AT: [usize; 11] = [120, 620, 716, 729, 1210, 1671, 1764, 1774, 2343, 2436, 2446];
/// The weight scale, just over 2^-28.
const SCALE_BITS: u32 = 0x3180_0080;
/// Returns `this`. Allowed as bytes (byte-run grep): a 3-byte shape check of what a called
/// constructor does (return `this`), compiler-generic code, not a locator of game code.
const TRIVIAL_CTOR: [u8; 3] = [0x8B, 0xC1, 0xC3];
/// Arithmetic flags, and those `cmp` of two equal words leaves (ZF, PF).
const ARITH_FLAGS: u32 = 0x8D5;
const EQUAL_FLAGS: u32 = 0x44;
/// The host code version (see `identity::Verified::host`).
const HOST_VERSION: u32 = 1;
/// The frame bytes the loop reads (up to the output pointer at +0x120) and writes.
const FRAME: usize = 0x124;
const WRITES: std::ops::Range<usize> = 0x10..0xd8;

/// Skinning loop telemetry.
#[derive(Clone, Copy, Debug, Default)]
pub struct SkinStats {
    pub calls: u64,
    /// Calls handed to the original (rounding other than to nearest).
    pub original: u64,
    /// Vertices written on the host.
    pub verts: u64,
    /// Calls under 24-bit precision.
    pub pc24: u64,
    pub checked: u64,
    pub mismatches: u64,
    /// Calls whose stream could not be walked in advance, so not compared: in check mode the
    /// host runs them, while verifying the original does.
    pub unchecked: u64,
}

struct Skin {
    /// Where the loop exits to in the function.
    end: u32,
    /// A copy of the loop that jumps back to `end`.
    fallback: u32,
    /// A copy of the loop entered with `call` and returning to its caller (check mode).
    probe: u32,
    scale: f32,
    check: bool,
    /// First-use verification: Verifying compares every call; Off runs the original (unless
    /// `check`, which keeps comparing).
    gate: State,
    stats: SkinStats,
}

pub fn skin_stats(m: &Machine) -> Option<SkinStats> {
    m.ext::<Skin>().map(|s| s.stats)
}

/// Where the copy of the loop runs that goes on in the function (the original's path).
pub fn skin_fallback(m: &Machine) -> Option<u32> {
    m.ext::<Skin>().map(|s| s.fallback)
}

/// Replaces the loop in `Engine.dll` (module at `base`) when the module is build 412's, the
/// loop and its exit have that build's facts, its weight scale is that build's and its
/// `FVector` constructor is the empty one. `check`: every call also runs the original and
/// compares.
pub fn replace_skinning(m: &mut Machine, base: u32, check: bool) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, base, "Engine.dll") {
        return Ok(false);
    }
    // The loop branches only inside itself and to its exit; the code after the exit reads the
    // stat's globals and falls through.
    let looped = identity::Facts {
        imports: &[IMP_VECTOR_CTOR],
        data: &[SCALE],
        exits: &[END],
        ret: false,
        ..identity::Facts::NONE
    };
    let tail = identity::Facts {
        data: &STAT,
        ret: false,
        ..identity::Facts::NONE
    };
    if !identity::facts(m, base, LOOP, LEN, &looped)?
        || !identity::facts(m, base, END, GUARDED - LEN, &tail)?
    {
        return Ok(false);
    }
    let entry = base + LOOP;
    let mut code = identity::code_at(m, entry, GUARDED)?;
    let word = |at: usize| u32::from_le_bytes(code[at..at + 4].try_into().expect("four bytes"));
    let scale_at = word(SCALE_AT[0]);
    let cell = word(CTOR_AT[0]);
    if SCALE_AT.iter().any(|&a| word(a) != scale_at) || CTOR_AT.iter().any(|&a| word(a) != cell) {
        return Ok(false);
    }
    if m.mem().read_u32(scale_at)? != SCALE_BITS {
        return Ok(false);
    }
    let ctor = m.mem().read_u32(cell)?;
    let mut head = [0u8; 3];
    if m.mem().read_bytes(ctor, &mut head).is_err() || head != TRIVIAL_CTOR {
        return Ok(false);
    }
    let gate = identity::begin(m, "skin", HOST_VERSION, "Engine.dll", LOOP, &code);
    // Every branch in the loop is relative and inside it but the exit, so copies run
    // anywhere: one jumps back to the function, one returns to a `call`.
    code.truncate(LEN);
    let end = base + END;
    let fallback = win_api::alloc_guest(m, &vec![0u8; LEN + 5])?;
    let mut f = code.clone();
    f.push(0xE9);
    f.extend(
        end.wrapping_sub(fallback.wrapping_add(LEN as u32 + 5))
            .to_le_bytes(),
    );
    m.mem_mut().write_bytes(fallback, &f)?;
    let ret_cell = win_api::alloc_guest(m, &[0; 4])?;
    let mut p = vec![0x8F, 0x05]; // pop dword [ret_cell]
    p.extend(ret_cell.to_le_bytes());
    p.extend(&code);
    p.extend([0xFF, 0x35]); // push dword [ret_cell]
    p.extend(ret_cell.to_le_bytes());
    p.push(0xC3);
    let probe = win_api::alloc_guest(m, &p)?;
    m.set_ext(Skin {
        end,
        fallback,
        probe,
        scale: f32::from_bits(SCALE_BITS),
        check,
        gate,
        stats: SkinStats::default(),
    });
    jump_to_host(m, entry, "Engine skinning loop", skin_loop)?;
    Ok(true)
}

fn skin_loop(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (end, fallback, probe, scale, check, gate) = {
        let s = m.ext_mut::<Skin>().expect("installed with the hook");
        s.stats.calls += 1;
        (s.end, s.fallback, s.probe, s.scale, s.check, s.gate)
    };
    let verify = gate == State::Verifying;
    let cw = m.cpu().fpu.cw;
    if (gate == State::Off && !check) || (cw >> 10) & 3 != 0 {
        m.ext_mut::<Skin>().expect("installed").stats.original += 1;
        m.cpu_mut().eip = fallback;
        return Ok(HostRet::Jump);
    }
    let pc24 = (cw >> 8) & 3 == 0;
    let want = if check || verify {
        match run_original(m, probe) {
            Ok(w) => w.map(|(snap, mem)| (snap, mem, Entry::save(m))),
            Err(e) if check => return Err(e),
        // The original faults (or cannot be read) here: while verifying, the call goes to it
        // from the entry state, as an unchecked call would; check mode reports the error.
            Err(_) => {
                m.ext_mut::<Skin>().expect("installed").stats.original += 1;
                m.cpu_mut().eip = fallback;
                return Ok(HostRet::Jump);
            }
        }
    } else {
        None
    };
    if verify && want.is_none() {
        // A call that cannot be checked (its stream cannot be walked in advance) runs the
        // original while the port verifies, never the host unchecked.
        let s = m.ext_mut::<Skin>().expect("installed");
        s.stats.original += 1;
        s.stats.unchecked += 1;
        m.cpu_mut().eip = fallback;
        return Ok(HostRet::Jump);
    }
    let verts = if pc24 {
        skin::<P24>(m, scale)?
    } else {
        skin::<P53>(m, scale)?
    };
    let got = want.as_ref().map(|w| snapshot(m, w.0.out.len(), w.0.aux.len()));
    let s = m.ext_mut::<Skin>().expect("installed");
    s.stats.verts += verts;
    s.stats.pc24 += u64::from(pc24);
    if (check || verify) && want.is_none() {
        s.stats.unchecked += 1;
    }
    if let (Some((want, mem, entry)), Some(got)) = (want, got) {
        let got = got?;
        s.stats.checked += 1;
        let what = want.differs(&got);
        if let Some(what) = &what {
            s.stats.mismatches += 1;
            if s.stats.mismatches <= 10 {
                eprintln!("[hle] skinning loop differs ({verts} vertices): {what}");
            }
        }
        if verify {
            let same = what.is_none();
            let g = identity::record(m, "skin", same, || {
                format!("{verts} vertices: {}", what.unwrap_or_default())
            });
            let s = m.ext_mut::<Skin>().expect("installed");
            s.gate = g;
            if !same {
                // This call too gets the original's result: the memory it uses as it was, then
                // the loop's copy from the entry state.
                s.stats.original += 1;
                mem.put_back(m)?;
                return Ok(entry.rerun(m, fallback));
            }
        }
    }
    m.cpu_mut().eip = end;
    Ok(HostRet::Jump)
}

/// A bone transform: origin (0-2), then the axes the x, y and z of a vector scale (3-5,
/// 6-8, 9-11).
type Bone = [f32; 12];

/// Component `r` of axis-transformed `v`: `(z + y) + x`, as the x87 code sums it.
#[inline(always)]
fn dot<P: Prec>(b: &Bone, r: usize, v: &[P::V; 3]) -> P::V {
    let z = P::mul(P::v(b[5 + 3 * r]), v[2]);
    let y = P::mul(P::v(b[4 + 3 * r]), v[1]);
    let x = P::mul(P::v(b[3 + 3 * r]), v[0]);
    P::add(P::add(z, y), x)
}

#[inline(always)]
fn place<P: Prec>(b: &Bone, r: usize, p: &[P::V; 3]) -> P::V {
    P::add(dot::<P>(b, r, p), P::v(b[r]))
}

fn read_bone(m: &Machine, at: u32) -> Result<Bone, ExecError> {
    let mut b = [0u8; 48];
    m.mem().read_bytes(at, &mut b)?;
    Ok(std::array::from_fn(|k| {
        f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().expect("four bytes"))
    }))
}

/// The frame's locals, as the loop leaves them.
struct Frame([u8; FRAME]);

impl Frame {
    fn get(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.0[at..at + 4].try_into().expect("four bytes"))
    }
    fn set(&mut self, at: usize, v: u32) {
        self.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn set3(&mut self, at: usize, v: [f32; 3]) {
        for (k, x) in v.into_iter().enumerate() {
            self.set(at + 4 * k, x.to_bits());
        }
    }
    fn add(&mut self, at: usize, n: u32) {
        let v = self.get(at).wrapping_add(n);
        self.set(at, v);
    }
}

/// The point's position and its normal's three signed parts.
fn read_point(m: &Machine, at: u32) -> Result<([f32; 3], [i32; 3]), ExecError> {
    let mut b = [0u8; 16];
    m.mem().read_bytes(at, &mut b)?;
    let f = |k: usize| f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().expect("four bytes"));
    let packed = u32::from_le_bytes(b[12..16].try_into().expect("four bytes"));
    let part = |s: u32| ((packed >> s) & 0x3FF) as i32 - 0x1FF;
    Ok(([f(0), f(1), f(2)], [part(0), part(10), part(20)]))
}

fn vertex_bytes(pos: [f32; 3], nrm: [f32; 3]) -> [u8; 24] {
    let mut b = [0u8; 24];
    for (k, x) in pos.into_iter().chain(nrm).enumerate() {
        b[4 * k..4 * k + 4].copy_from_slice(&x.to_bits().to_le_bytes());
    }
    b
}

/// Runs the loop on the host from the current state and leaves the state it would. Returns
/// the vertices written.
fn skin<P: Prec>(m: &mut Machine, k: f32) -> Result<u64, ExecError> {
    let c = m.cpu();
    let (esp, lod) = (c.gpr[4], c.gpr[3]);
    let mut fr = Frame([0; FRAME]);
    m.mem().read_bytes(esp, &mut fr.0)?;
    let bones = fr.get(0xbc);
    let aux = fr.get(0xb0);
    let mut s = m.mem().read_u32(lod)?;
    let mut esi = m.mem().read_u32(lod.wrapping_add(0xc))?;
    let mut edi = fr.get(0x120);
    let mut word = m.mem().read_u32(s)?;
    fr.set(0x24, bones);
    fr.set(0x28, lod.wrapping_add(0xc));
    fr.set(0x1c, s);
    fr.set(0x30, aux);
    fr.set(0x10, word);
    // The x87 stack slots used below the entry TOP (1-3 deep): their last values.
    let mut st: [Option<f64>; 3] = [None; 3];
    let mut verts = 0u64;
    let (ebx, edx);
    if word == 0xFFFF_FFFF {
        (ebx, edx) = (word, aux);
    } else {
        fr.set(0x20, edi.wrapping_add(0xc));
        fr.set(0x2c, aux.wrapping_add(0xc));
        let mut last_ebx;
        loop {
            let kind = word >> 28;
            let bone_at = |w: u32| bones.wrapping_add((w & 0xFFF) * 8);
            let mut uv_at = s.wrapping_add(4);
            let mut cache = None;
            let out;
            if kind == 0xF {
                let at = word & 0x0FFF_FFFF;
                fr.set(0x10, at);
                let mut v = [0u8; 24];
                m.mem()
                    .read_bytes(aux.wrapping_add(at.wrapping_mul(4)), &mut v)?;
                out = v;
                s = s.wrapping_add(0xc);
                last_ebx = fr.get(0x20).wrapping_add(0x20);
            } else {
                let (p, n) = read_point(m, esi)?;
                let nf = n.map(|x| x as f32);
                let pv = p.map(P::v);
                let nv = nf.map(P::v);
                let (pos, nrm);
                match kind {
                    0 | 8 => {
                        let b = read_bone(m, bone_at(word))?;
                        pos = [0, 1, 2].map(|r| P::f32(place::<P>(&b, r, &pv)));
                        let nz = dot::<P>(&b, 2, &nv);
                        nrm = [
                            P::f32(dot::<P>(&b, 0, &nv)),
                            P::f32(dot::<P>(&b, 1, &nv)),
                            P::f32(nz),
                        ];
                        st[0] = Some(P::f64(nz));
                        st[1] = Some(P::f64(P::mul(P::v(b[9]), nv[0])));
                        if kind == 0 {
                            fr.set(0x10, n[2] as u32);
                            fr.set3(0x94, nf);
                        } else {
                            fr.set(0x14, n[2] as u32);
                            fr.set3(0x88, nf);
                        }
                        last_ebx = word & 0xFFF;
                        s = s.wrapping_add(0xc);
                    }
                    1 | 9 => {
                        let second = m.mem().read_u32(s.wrapping_add(4))?;
                        let w1 = P::f32(P::weight(word & 0x0FFF_FFFF, k));
                        let w2 = P::f32(P::weight(second & 0x0FFF_FFFF, k));
                        let a = read_bone(m, bone_at(word))?;
                        let b = read_bone(m, bone_at(second))?;
                        let pos1 =
                            [0, 1, 2].map(|r| P::f32(P::mul(place::<P>(&a, r, &pv), P::v(w1))));
                        let nrm1 =
                            [0, 1, 2].map(|r| P::f32(P::mul(dot::<P>(&a, r, &nv), P::v(w1))));
                        pos = [0, 1, 2].map(|r| {
                            P::f32(P::add(
                                P::mul(place::<P>(&b, r, &pv), P::v(w2)),
                                P::v(pos1[r]),
                            ))
                        });
                        let sum = |r: usize| {
                            P::add(P::mul(dot::<P>(&b, r, &nv), P::v(w2)), P::v(nrm1[r]))
                        };
                        let nz = sum(2);
                        nrm = [P::f32(sum(0)), P::f32(sum(1)), P::f32(nz)];
                        st[0] = Some(P::f64(nz));
                        st[1] = Some(P::f64(P::mul(P::v(b[9]), nv[0])));
                        fr.set(0x14, n[2] as u32);
                        if kind == 1 {
                            fr.set(0x10, w2.to_bits());
                            fr.set(0x18, w1.to_bits());
                            fr.set3(0x40, nf);
                            fr.set3(0xcc, pos1);
                            fr.set3(0xa0, nrm1);
                        } else {
                            fr.set(0x10, w1.to_bits());
                            fr.set(0x18, w2.to_bits());
                            fr.set3(0x4c, nf);
                            fr.set3(0x58, pos1);
                            fr.set3(0x64, nrm1);
                        }
                        last_ebx = bone_at(second);
                        uv_at = s.wrapping_add(8);
                        s = s.wrapping_add(0x10);
                    }
                    _ => {
                        let count = (kind & 7) + 1;
                        let w0 = P::f32(P::weight(word & 0x0FFF_FFFF, k));
                        let a = read_bone(m, bone_at(word))?;
                        let mut pacc =
                            [0, 1, 2].map(|r| P::f32(P::mul(place::<P>(&a, r, &pv), P::v(w0))));
                        let mut nacc =
                            [0, 1, 2].map(|r| P::f32(P::mul(dot::<P>(&a, r, &nv), P::v(w0))));
                        let mut wi = 0;
                        for j in 1..count {
                            let wj = m.mem().read_u32(s.wrapping_add(4 * j))?;
                            wi = wj & 0x0FFF_FFFF;
                            let w = P::weight(wi, k);
                            let b = read_bone(m, bone_at(wj))?;
                            for (r, acc) in pacc.iter_mut().enumerate() {
                                let t = P::mul(place::<P>(&b, r, &pv), w);
                                *acc = P::f32(P::add(t, P::v(*acc)));
                            }
                            let mut nz = P::v(0.0);
                            for (r, acc) in nacc.iter_mut().enumerate() {
                                let t = P::mul(dot::<P>(&b, r, &nv), w);
                                nz = P::add(t, P::v(*acc));
                                *acc = P::f32(nz);
                            }
                            st = [
                                Some(P::f64(w)),
                                Some(P::f64(nz)),
                                Some(P::f64(P::mul(P::v(b[9]), nv[0]))),
                            ];
                        }
                        fr.set(0x18, count);
                        fr.set(0x10, w0.to_bits());
                        fr.set(0x14, wi);
                        fr.set3(0x34, nf);
                        fr.set3(0x70, nacc);
                        fr.set3(0x7c, pacc);
                        pos = pacc;
                        nrm = nacc;
                        last_ebx = word;
                        uv_at = s.wrapping_add(4 * count);
                        s = s.wrapping_add(4 * count + 8);
                    }
                }
                out = vertex_bytes(pos, nrm);
                if word & 0x8000_0000 != 0 {
                    cache = Some(out);
                }
                esi = esi.wrapping_add(0x10);
            }
            if let Some(v) = cache {
                let at = fr.get(0x30);
                m.mem_mut().write_bytes(at, &v)?;
                fr.add(0x30, 0x18);
                fr.add(0x2c, 0x18);
                if kind >= 0xA {
                    last_ebx = fr.get(0x30);
                }
            }
            let mut uv = [0u8; 8];
            m.mem().read_bytes(uv_at, &mut uv)?;
            let mut o = [0u8; 32];
            o[..24].copy_from_slice(&out);
            o[24..].copy_from_slice(&uv);
            m.mem_mut().write_bytes(edi, &o)?;
            edi = edi.wrapping_add(0x20);
            fr.add(0x20, 0x20);
            fr.set(0x1c, s);
            verts += 1;
            word = m.mem().read_u32(s)?;
            fr.set(0x10, word);
            if word == 0xFFFF_FFFF {
                break;
            }
        }
        (ebx, edx) = (last_ebx, word);
    }
    m.mem_mut()
        .write_bytes(esp.wrapping_add(WRITES.start as u32), &fr.0[WRITES])?;
    let c = m.cpu_mut();
    c.gpr[0] = bones;
    c.gpr[1] = s;
    c.gpr[2] = edx;
    c.gpr[3] = ebx;
    c.gpr[5] = lod.wrapping_add(0xc);
    c.gpr[6] = esi;
    c.gpr[7] = edi;
    c.flags = (c.flags & !ARITH_FLAGS) | EQUAL_FLAGS;
    for (d, v) in st.iter().enumerate() {
        if let Some(v) = *v {
            let slot = usize::from(c.fpu.top.wrapping_sub(1 + d as u8) & 7);
            c.fpu.st[slot] = v;
            c.fpu.tag |= 1 << slot;
        }
    }
    Ok(verts)
}

/// What the loop leaves that a caller could see.
struct Snap {
    gpr: [u32; 8],
    flags: u32,
    st: [u64; 8],
    top: u8,
    tag: u8,
    sw: u16,
    out: Vec<u8>,
    aux: Vec<u8>,
    frame: Vec<u8>,
}

impl Snap {
    fn differs(&self, o: &Snap) -> Option<String> {
        let bytes = |what: &str, a: &[u8], b: &[u8]| {
            let k = a.iter().zip(b).position(|(x, y)| x != y)?;
            Some(format!(
                "{what} +{k:#x}: original {:#04x}, host {:#04x}",
                a[k], b[k]
            ))
        };
        bytes("output", &self.out, &o.out)
            .or_else(|| bytes("cache", &self.aux, &o.aux))
            .or_else(|| bytes("frame", &self.frame, &o.frame))
            .or_else(|| {
                let regs = (self.gpr, self.flags, self.st, self.top, self.tag, self.sw);
                let host = (o.gpr, o.flags, o.st, o.top, o.tag, o.sw);
                (regs != host).then(|| format!("registers: original {regs:x?}, host {host:x?}"))
            })
    }
}

/// The state after the loop: registers, x87, the frame from ESP, and `out`/`aux` bytes of
/// output and cache.
fn snapshot(m: &Machine, out: usize, aux: usize) -> Result<Snap, ExecError> {
    let c = m.cpu();
    let esp = c.gpr[4];
    let mut frame = vec![0u8; FRAME];
    m.mem().read_bytes(esp, &mut frame)?;
    let at = |k: usize| u32::from_le_bytes(frame[k..k + 4].try_into().expect("four bytes"));
    let (out_at, aux_at) = (at(0x120), at(0xb0));
    let mut o = vec![0u8; out];
    m.mem().read_bytes(out_at, &mut o)?;
    let mut a = vec![0u8; aux];
    m.mem().read_bytes(aux_at, &mut a)?;
    let mask = if exact_flags() { ARITH_FLAGS } else { 0 };
    Ok(Snap {
        gpr: c.gpr,
        flags: c.flags & mask,
        st: c.fpu.st.map(f64::to_bits),
        top: c.fpu.top,
        tag: c.fpu.tag,
        sw: c.fpu.sw,
        out: o,
        aux: a,
        frame,
    })
}

/// Vertices and cached vertices in the stream at `s`, if it ends within 16M words.
fn walk(m: &Machine, mut s: u32) -> Option<(usize, usize)> {
    let (mut verts, mut cached) = (0, 0);
    for _ in 0..1 << 24 {
        let word = m.mem().read_u32(s).ok()?;
        if word == 0xFFFF_FFFF {
            return Some((verts, cached));
        }
        let kind = word >> 28;
        let words = match kind {
            0 | 8 | 0xF => 3,
            1 | 9 => 4,
            _ => (kind & 7) + 3,
        };
        s = s.wrapping_add(4 * words);
        verts += 1;
        if kind >= 8 && kind != 0xF {
            cached += 1;
        }
    }
    None
}

/// Runs the original copy from the current state and returns what it leaves, with the state
/// put back: registers, x87, the frame and the cache as they were, and the output (which the
/// loop only writes) filled with 0xCD so bytes the host fails to write show. `None` when the
/// stream cannot be walked in advance. Also returns the memory it put back.
fn run_original(m: &mut Machine, probe: u32) -> Result<Option<(Snap, Locals)>, ExecError> {
    let c = m.cpu();
    let (gpr, flags, fpu) = (c.gpr, c.flags, c.fpu);
    let esp = gpr[4];
    let Some((verts, cached)) = m.mem().read_u32(gpr[3]).ok().and_then(|s| walk(m, s)) else {
        return Ok(None);
    };
    let mut frame = vec![0u8; FRAME];
    m.mem().read_bytes(esp, &mut frame)?;
    let at = |k: usize| u32::from_le_bytes(frame[k..k + 4].try_into().expect("four bytes"));
    let (out_at, aux_at) = (at(0x120), at(0xb0));
    let mut aux = vec![0u8; 24 * cached];
    m.mem().read_bytes(aux_at, &mut aux)?;
    let mut out = vec![0u8; 32 * verts];
    m.mem().read_bytes(out_at, &mut out)?;
    if let Err(e) = m.call(probe, &[]) {
        let c = m.cpu_mut();
        c.gpr = gpr;
        c.flags = flags;
        c.fpu = fpu;
        let mem = m.mem_mut();
        let _ = mem.write_bytes(esp, &frame);
        let _ = mem.write_bytes(aux_at, &aux);
        return Err(e);
    }
    let want = snapshot(m, 32 * verts, 24 * cached)?;
    let c = m.cpu_mut();
    c.gpr = gpr;
    c.flags = flags;
    c.fpu = fpu;
    let mem = m.mem_mut();
    mem.write_bytes(esp, &frame)?;
    mem.write_bytes(aux_at, &aux)?;
    mem.write_bytes(out_at, &vec![0xCD; 32 * verts])?;
    Ok(Some((
        want,
        Locals {
            esp,
            frame,
            aux_at,
            aux,
            out_at,
            out,
        },
    )))
}

/// The memory the loop reads and writes as it was before it ran: the frame from ESP, the cache
/// and the output (which can lie over what the loop reads).
struct Locals {
    esp: u32,
    frame: Vec<u8>,
    aux_at: u32,
    aux: Vec<u8>,
    out_at: u32,
    out: Vec<u8>,
}

impl Locals {
    fn put_back(&self, m: &mut Machine) -> Result<(), ExecError> {
        let mem = m.mem_mut();
        mem.write_bytes(self.out_at, &self.out)?;
        mem.write_bytes(self.esp, &self.frame)?;
        mem.write_bytes(self.aux_at, &self.aux)?;
        Ok(())
    }
}
