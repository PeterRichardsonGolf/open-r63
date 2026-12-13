//! `Engine.dll`'s triangle sort on the host: the CRT `qsort` instance (+0x111570) that
//! `FSortedIndexBuffer::GetContents` runs over one 16-byte record per triangle (the float
//! distance key, then the three vertex indices). With shadows on, the engine draws each
//! receiving static mesh again for every projector that touches it, and each draw sorts that
//! mesh's triangles: this sort was 2.6% of an Embassy frame (0.5 ms) against 0.5% without
//! shadows. Translated, every compare is an x87 subtraction and a call to the CRT's `_ftol`.
//!
//! The order is far to near, by `ftol(a.key - b.key)`: the difference at the x87 precision
//! (rounded to f32 under 24-bit precision, as the translator does), truncated toward zero, its
//! low 32 bits taken as a signed number (NaN or beyond 2^63 gives 0). So keys closer than 1
//! compare equal, and the result depends on the exact partition steps, not only on the keys:
//! the host repeats them. The middle record is swapped with the first, two scans run against
//! it, the first is swapped into place, the larger side is kept and the smaller stacked, and
//! runs of 8 or fewer are selection-sorted from the high end.
//!
//! cdecl `(records, count)`, `count < 2` returns at once. It returns nothing the caller reads
//! (`GetContents` reloads EAX, ECX and EDX, and the flags are dead there), so the host leaves
//! those as they are, and the x87 tags too: the original's `_ftol` leaves the tag of a popped
//! slot set (the translator's bookkeeping, not an x87 state a program can see), the host does
//! not, and the stack depth is the same. Directed rounding runs a copy of the original. `RS3_HLE_CHECK=1` also
//! runs the original on every call and compares the records, ESP, the callee-saved registers
//! and the x87 stack depth.

use x86_jit::{ExecError, HostRet, Machine};

use super::x87::{P24, P53, Prec};
use super::identity::{self, State};
use super::{Entry, jump_to_host};

/// The sort's RVA and length in build 412's Engine.dll, and `_ftol`'s RVA (its only callee).
const SORT: u32 = 0x11_1570;
const LEN: usize = 0x291;
const FTOL: u32 = 0x20_557c;
/// `_ftol`'s length: the host does it itself, so its code is part of what is verified.
const FTOL_LEN: usize = 0x75;
/// The host code version (see `identity::Verified::host`).
const HOST_VERSION: u32 = 1;
/// Offsets of the three `call _ftol` instructions (the copy's displacements are fixed up).
const CALL_AT: [usize; 3] = [0xbb, 0xcf, 0x214];

/// Sort telemetry.
#[derive(Clone, Copy, Debug, Default)]
pub struct TriSortStats {
    pub calls: u64,
    /// Calls handed to the original (directed rounding, or records that fault).
    pub original: u64,
    /// Records sorted on the host.
    pub records: u64,
    pub checked: u64,
    pub mismatches: u64,
}

struct TriSort {
    /// A copy of the original, relocated, that runs where the host cannot.
    original: u32,
    check: bool,
    /// First-use verification: Verifying compares every call; Off runs the original (unless
    /// `check`, which keeps comparing).
    gate: State,
    /// Off: every call runs the original (`RS3_HLE_SORT_FLIP`, for same-run comparisons).
    enabled: bool,
    stats: TriSortStats,
}

/// Switches the host sort on or off at run time (off: every call runs the original).
pub fn set_tri_sort(m: &mut Machine, on: bool) {
    if let Some(t) = m.ext_mut::<TriSort>() {
        t.enabled = on;
    }
}

pub fn tri_sort_stats(m: &Machine) -> Option<TriSortStats> {
    m.ext::<TriSort>().map(|t| t.stats)
}

/// Replaces the sort in `Engine.dll` (module at `base`) when the module is build 412's and the
/// sort has its facts: nothing absolute, internal branches, and exactly the three calls to
/// `_ftol`.
pub fn replace_tri_sort(m: &mut Machine, base: u32, check: bool) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, base, "Engine.dll") {
        return Ok(false);
    }
    let facts = identity::Facts {
        calls: &[FTOL],
        ..identity::Facts::NONE
    };
    let Some(scan) = identity::scan(m, base, SORT, LEN, &facts)? else {
        return Ok(false);
    };
    if scan.calls.iter().map(|c| c.0).ne(CALL_AT)
        || !identity::facts(m, base, FTOL, FTOL_LEN, &identity::Facts::NONE)?
    {
        return Ok(false);
    }
    let entry = base + SORT;
    let mut code = identity::code_at(m, entry, LEN)?;
    // Verified against the sort and `_ftol`.
    let mut checked = code.clone();
    checked.extend(identity::code_at(m, base + FTOL, FTOL_LEN)?);
    let gate = identity::begin(m, "tri_sort", HOST_VERSION, "Engine.dll", SORT, &checked);
    // The only thing in it that depends on where it sits is the three calls to `_ftol`.
    let copy = win_api::alloc_guest(m, &code)?;
    for at in CALL_AT {
        let rel = (base + FTOL).wrapping_sub(copy + at as u32 + 5);
        code[at + 1..at + 5].copy_from_slice(&rel.to_le_bytes());
    }
    m.mem_mut().write_bytes(copy, &code)?;
    m.set_ext(TriSort { original: copy, check, gate, enabled: true, stats: TriSortStats::default() });
    jump_to_host(m, entry, "Engine triangle sort", tri_sort)?;
    Ok(true)
}

/// 2^63: what `fistp` to 64 bits cannot hold.
const TWO_63: f64 = (1u64 << 63) as f64;

/// `_ftol(x)`'s result in EAX: `x` truncated toward zero, low 32 bits (0 when `x` is NaN or
/// does not fit 64 bits, which `fistp` turns into its "indefinite" value). Every f64 from 2^52
/// up is an integer, so the range test on `x` itself is the test on its rounded value.
#[inline(always)]
fn ftol(x: f64) -> i32 {
    if x.abs() < TWO_63 { x as i64 as i32 } else { 0 }
}

type Rec = [u32; 4];

/// The sort's comparison of two records: the difference of their first floats, cut to an int.
#[inline(always)]
fn cmp<P: Prec>(a: &Rec, b: &Rec) -> i32 {
    cmp_key::<P>(f32::from_bits(a[0]), b)
}

/// The same with the first key in hand (the partition's pivot does not move while it scans).
#[inline(always)]
fn cmp_key<P: Prec>(a: f32, b: &Rec) -> i32 {
    ftol(P::f64(P::sub(P::v(a), P::v(f32::from_bits(b[0])))))
}

/// The CRT `qsort` instance, step for step (`lo` and `hi` are record indexes).
fn sort<P: Prec>(v: &mut [Rec]) {
    if v.len() < 2 {
        return;
    }
    let mut pending: Vec<(usize, usize)> = Vec::new();
    let (mut lo, mut hi) = (0usize, v.len() - 1);
    loop {
        'segment: loop {
            if hi - lo + 1 > 8 {
                let mid = lo + (hi - lo).div_ceil(2);
                v.swap(mid, lo);
                let (mut loguy, mut higuy) = (lo, hi + 1);
                let pivot = f32::from_bits(v[lo][0]);
                loop {
                    loop {
                        loguy += 1;
                        if loguy > hi || cmp_key::<P>(pivot, &v[loguy]) > 0 {
                            break;
                        }
                    }
                    loop {
                        higuy -= 1;
                        if higuy <= lo || cmp_key::<P>(pivot, &v[higuy]) < 0 {
                            break;
                        }
                    }
                    if loguy > higuy {
                        break;
                    }
                    v.swap(loguy, higuy);
                }
                v.swap(lo, higuy);
                // Keep the larger side in hand, stack the smaller.
                if higuy as isize - 1 - lo as isize >= hi as isize - loguy as isize {
                    if lo + 1 < higuy {
                        pending.push((lo, higuy - 1));
                    }
                    if hi > loguy {
                        lo = loguy;
                        continue 'segment;
                    }
                } else {
                    if hi > loguy {
                        pending.push((loguy, hi));
                    }
                    if lo + 1 < higuy {
                        hi = higuy - 1;
                        continue 'segment;
                    }
                }
                break;
            }
            while hi > lo {
                let mut max = lo;
                for k in lo + 1..=hi {
                    if cmp::<P>(&v[max], &v[k]) > 0 {
                        max = k;
                    }
                }
                v.swap(max, hi);
                hi -= 1;
            }
            break;
        }
        match pending.pop() {
            Some((l, h)) => (lo, hi) = (l, h),
            None => return,
        }
    }
}

/// What the call leaves that a caller could see.
#[derive(PartialEq, Eq)]
struct Snap {
    esp: u32,
    callee: [u32; 4],
    top: u8,
    records: Vec<u8>,
}

fn snapshot(m: &Machine, at: u32, bytes: usize) -> Result<Snap, ExecError> {
    let c = m.cpu();
    let mut records = vec![0u8; bytes];
    m.mem().read_bytes(at, &mut records)?;
    Ok(Snap {
        esp: c.gpr[4],
        callee: [c.gpr[3], c.gpr[5], c.gpr[6], c.gpr[7]],
        top: c.fpu.top,
        records,
    })
}

fn tri_sort(m: &mut Machine) -> Result<HostRet, ExecError> {
    let sp = m.cpu().gpr[4];
    let (at, count) = (m.mem().read_u32(sp + 4)?, m.mem().read_u32(sp + 8)?);
    let (original, check, gate, enabled) = {
        let t = m.ext_mut::<TriSort>().expect("installed with the hook");
        t.stats.calls += 1;
        (t.original, t.check, t.gate, t.enabled)
    };
    let verify = gate == State::Verifying;
    let enabled = enabled && (gate != State::Off || check);
    if (count as i32) < 2 {
        return Ok(HostRet::Ret);
    }
    let cw = m.cpu().fpu.cw;
    let bytes = count as usize * 16;
    let mut raw = vec![0u8; 0];
    let readable = count <= 1 << 22 && {
        raw.resize(bytes, 0);
        m.mem().read_bytes(at, &mut raw).is_ok()
    };
    if !enabled || (cw >> 10) & 3 != 0 || !readable {
        m.ext_mut::<TriSort>().expect("installed").stats.original += 1;
        m.cpu_mut().eip = original;
        return Ok(HostRet::Jump);
    }
    // The original on the same records, then the state put back, for the check.
    let want = if check || verify {
        let c = m.cpu();
        let (gpr, flags, fpu) = (c.gpr, c.flags, c.fpu);
        if let Err(e) = m.call(original, &[at, count]) {
            let c = m.cpu_mut();
            c.gpr = gpr;
            c.flags = flags;
            c.fpu = fpu;
            let _ = m.mem_mut().write_bytes(at, &raw);
            if check {
                return Err(e);
            }
            // The original faults (or cannot be read) here: while verifying, the call goes to it
            // from the entry state, as an unchecked call would; check mode reports the error.
            m.ext_mut::<TriSort>().expect("installed").stats.original += 1;
            m.cpu_mut().eip = original;
            return Ok(HostRet::Jump);
        }
        let w = snapshot(m, at, bytes)?;
        let c = m.cpu_mut();
        c.gpr = gpr;
        c.flags = flags;
        c.fpu = fpu;
        m.mem_mut().write_bytes(at, &raw)?;
        Some(w)
    } else {
        None
    };
    // While verifying: the entry state and the records as they came, for a call that differs.
    let entry = verify.then(|| (Entry::save(m), raw.clone()));
    let mut v: Vec<Rec> = raw
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| std::array::from_fn(|i| u32::from_le_bytes(c[4 * i..4 * i + 4].try_into().expect("four bytes"))))
        .collect();
    if (cw >> 8) & 3 == 0 {
        sort::<P24>(&mut v);
    } else {
        sort::<P53>(&mut v);
    }
    for (c, r) in raw.as_chunks_mut::<16>().0.iter_mut().zip(&v) {
        for (i, w) in r.iter().enumerate() {
            c[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    m.mem_mut().write_bytes(at, &raw)?;
    let got = want.as_ref().map(|_| snapshot(m, at, bytes)).transpose()?;
    let t = m.ext_mut::<TriSort>().expect("installed");
    t.stats.records += u64::from(count);
    if let (Some(want), Some(got)) = (want, got) {
        t.stats.checked += 1;
        let same = want == got;
        if !same {
            t.stats.mismatches += 1;
            if t.stats.mismatches <= 10 {
                eprintln!("[hle] triangle sort differs ({count} records)");
            }
        }
        if verify {
            let g = identity::record(m, "tri_sort", same, || format!("{count} records sorted otherwise"));
            let t = m.ext_mut::<TriSort>().expect("installed");
            t.gate = g;
            if !same && let Some((e, records)) = entry {
                // This call too gets the original's result: the records as they came, then
                // the original from the entry state.
                t.stats.original += 1;
                m.mem_mut().write_bytes(at, &records)?;
                return Ok(e.rerun(m, original));
            }
        }
    }
    Ok(HostRet::Ret)
}
