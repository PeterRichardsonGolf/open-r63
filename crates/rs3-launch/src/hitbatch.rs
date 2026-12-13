//! Hit-test batching for build 412's D3DDrv (EnhancedRS3's idea, our layers). A planning click
//! renders the planning view once in hit-test mode: per hit proxy, `PushHit` saves the hit box
//! and writes a marker into it, the engine draws the proxy, and `PopHit` locks the back buffer
//! again: any changed pixel is a hit. Stock, each `PopHit` lock reads the box back from the GPU
//! (about 337 waits per click on Embassy). Batched, d3d8 copies each `PopHit` box into an atlas
//! tile on the GPU, the game's own lock sees its marker unchanged (so `PopHit` only pops), and at
//! the end of the pass one read-back answers every proxy; this module then replays what each
//! hit `PopHit` would have written into the hit data. `RS3_HIT_BATCH=0` keeps the stock path
//! (the detours still time each pass). RE: `docs/re/planning-click-notes.md`.

use std::time::Instant;

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::detour;
use crate::hle::identity;

/// `FD3DRenderInterface::PushHit(const BYTE* Data, INT Count)` and `PopHit(INT Count, UBOOL
/// Force)`, thiscall, `ret 8` (build 412 RVAs; not exported).
const PUSH_HIT: u32 = 0x1_1bd0;
const POP_HIT: u32 = 0x1_1e90;
/// `UD3DRenderDevice::Lock(UViewport*, BYTE* HitData, INT* HitSize)`: a pass starts when
/// `HitData` is set. `UD3DRenderDevice::Unlock(FRenderInterface*)` ends it: it writes
/// `*HitSize = HitCount` (0x1000b405..0x1000b415).
const LOCK: &str = "?Lock@UD3DRenderDevice@@UAEPAVFRenderInterface@@PAVUViewport@@PAEPAH@Z";
const UNLOCK: &str = "?Unlock@UD3DRenderDevice@@UAEXPAVFRenderInterface@@@Z";
/// `FD3DRenderInterface` fields: the hit stack (`TArray<BYTE>`: data, count, max), the caller's
/// hit buffer, its size pointer, and the count `Unlock` hands back.
const HIT_STACK: u32 = 0x2_c038;
const HIT_DATA: u32 = 0x2_c044;
const HIT_SIZE: u32 = 0x2_c048;
const HIT_COUNT: u32 = 0x2_c04c;
/// `UViewport`'s colour depth in bytes, as `PopHit` switches on it (0x10011fa1).
const VIEWPORT_DEPTH: u32 = 0xcc;

/// Instructions whose operands name the fields above (RVA, displacement), checked decoded before
/// install: `PushHit`'s stack, `PopHit`'s stack, count, buffer, size and depth reads, `Unlock`'s
/// size and count reads.
const SITES: [(u32, u32); 8] = [
    (0x1_1cef, HIT_STACK),
    (0x1_1ebb, HIT_STACK),
    (0x1_21e4, HIT_COUNT),
    (0x1_21f6, HIT_DATA),
    (0x1_21ce, HIT_SIZE),
    (0x1_1fa1, VIEWPORT_DEPTH),
    (0xb405, HIT_SIZE),
    (0xb40f, HIT_COUNT),
];

/// D3DDrv's hit-test marker (`0xFE0D`), compared as a dword (32-bit) or a word (16-bit).
pub const MARKER: u32 = 0xFE0D;

/// The viewport's colour depth as `PopHit` reads it (viewport +0xcc): 2 or 4 bytes a pixel. The
/// 24-bit path (3) is not batched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Bits16,
    Bits32,
}

impl Depth {
    pub fn from_bytes(n: u32) -> Option<Depth> {
        match n {
            2 => Some(Depth::Bits16),
            4 => Some(Depth::Bits32),
            _ => None,
        }
    }

    pub fn bytes(self) -> usize {
        match self {
            Depth::Bits16 => 2,
            Depth::Bits32 => 4,
        }
    }
}

/// `PopHit`'s answer for one box (`bytes`: its pixels, rows in order): the first pixel that is
/// not the marker, scanning rows top to bottom and each row left to right, as the `FColor` dword
/// `PopHit` builds from it (A 255; build 412 0x1001200b..0x10012032 for 32-bit, 0x1001212e..
/// 0x10012159 for 16-bit, whose green keeps bits 6..11 shifted up by two). None: not hit.
pub fn hit_color(depth: Depth, bytes: &[u8]) -> Option<u32> {
    let rgb = |r: u8, g: u8, b: u8| 0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
    bytes.chunks_exact(depth.bytes()).find_map(|p| match depth {
        Depth::Bits32 => {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            (v != MARKER).then(|| rgb(p[2], p[1], p[0]))
        }
        Depth::Bits16 => {
            let v = u16::from_le_bytes([p[0], p[1]]);
            (u32::from(v) != MARKER).then(|| rgb(p[1] & 0xF8, ((v >> 6) as u8) << 2, p[0] << 3))
        }
    })
}

/// One `PopHit` of a batched pass: the hit stack as it stood at its entry, its `Count` (the
/// proxy's bytes at the top of the stack) and its `Force` argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopRecord {
    pub stack: Vec<u8>,
    pub count: u32,
    pub force: bool,
}

/// A write `PopHit` makes into the hit data: the whole stack (`HitCount` = its length), or, when
/// the stack is longer than the caller's buffer (`*HitSize`), `HitCount` = 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitWrite {
    Copy(Vec<u8>),
    Overflow,
}

/// The hit-data writes of a pass, in `PopHit` order: one per hit or forced `PopHit`, with the
/// hit colour (black when forced and not hit) put at +8 of the popped proxy's record (build 412
/// 0x100121ab..0x100121c0), then the copy or the overflow (0x100121c5..0x10012209). `colors`
/// are the per-`PopHit` answers of [`hit_color`]; `max` is `*HitSize`.
pub fn replay(pops: &[PopRecord], colors: &[Option<u32>], max: u32) -> Vec<HitWrite> {
    pops.iter()
        .zip(colors)
        .filter(|(p, c)| c.is_some() || p.force)
        .map(|(p, c)| {
            let mut stack = p.stack.clone();
            let at = stack.len().saturating_sub(p.count as usize) + 8;
            if let Some(slot) = stack.get_mut(at..at + 4) {
                slot.copy_from_slice(&c.unwrap_or(0xFF00_0000).to_le_bytes());
            }
            if stack.len() <= max as usize { HitWrite::Copy(stack) } else { HitWrite::Overflow }
        })
        .collect()
}

/// One timed hit-test pass (a planning click's `GetClickResult` makes one).
#[derive(Debug, Clone, PartialEq)]
pub struct Pass {
    /// From `Lock` to `Unlock`, the batch's read-back and replay included.
    pub ms: f64,
    /// GPU read-backs d3d8 made during the pass.
    pub read_backs: u64,
    pub pops: u32,
    pub batched: bool,
    /// What the caller gets: `HitCount` and the hit data's first `HitCount` bytes.
    pub hit_count: u32,
    pub hit_data: Vec<u8>,
}

struct Open {
    start: Instant,
    read_backs: u64,
    pops: u32,
    /// Some when this pass is batched.
    depth: Option<Depth>,
    records: Vec<PopRecord>,
}

struct Hook {
    push: u32,
    pop: u32,
    lock: u32,
    unlock: u32,
    /// `RS3_HIT_BATCH=0`: stock per-lock read-backs (the detours only time the passes).
    on: bool,
    open: Option<Open>,
    passes: Vec<Pass>,
    total: u64,
}

/// Passes kept for [`passes`].
const KEEP: usize = 64;

/// Detours build 412's `PushHit`, `PopHit`, `Lock` and `Unlock` in D3DDrv at `base`. False, with
/// nothing changed, unless the image and every site in [`SITES`] are build 412's.
pub fn install(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, base, "D3DDrv.dll") {
        return Ok(false);
    }
    for (rva, disp) in SITES {
        let ok = identity::instructions(m, base + rva, 1).is_some_and(|i| {
            i[0].memory_displacement32() == disp && matches!(i[0].mnemonic(), iced_x86::Mnemonic::Lea | iced_x86::Mnemonic::Mov)
        });
        if !ok {
            return Ok(false);
        }
    }
    let (Some(lock), Some(unlock)) = (m.get_proc_address(base, LOCK), m.get_proc_address(base, UNLOCK)) else {
        return Ok(false);
    };
    if unlock != base + 0xb2c0 {
        return Ok(false);
    }
    let push = detour::entry(m, base + PUSH_HIT, "HitBatchPushHit", push_entry)?.original;
    let pop = detour::entry(m, base + POP_HIT, "HitBatchPopHit", pop_entry)?.original;
    let lock = detour::entry(m, lock, "HitBatchLock", lock_entry)?.original;
    let unlock = detour::entry(m, unlock, "HitBatchUnlock", unlock_entry)?.original;
    let on = std::env::var("RS3_HIT_BATCH").as_deref() != Ok("0");
    m.set_ext(Hook { push, pop, lock, unlock, on, open: None, passes: Vec::new(), total: 0 });
    Ok(true)
}

fn hook(m: &mut Machine) -> &mut Hook {
    m.ext_mut::<Hook>().expect("installed with the detours")
}

fn arg(m: &Machine, n: u32) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(m.cpu().gpr[4] + 4 * n)?)
}

/// `Lock(Viewport, HitData, HitSize)`: a pass starts when `HitData` is set.
fn lock_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (viewport, hit_data) = (arg(m, 1)?, arg(m, 2)?);
    if hit_data != 0 {
        let depth = m.mem().read_u32(viewport + VIEWPORT_DEPTH).ok().and_then(Depth::from_bytes);
        let ready = d3d8::hit_batch_ready(m);
        let depth = depth.filter(|d| hook(m).on && ready == Some(d.bytes() as u32));
        let read_backs = d3d8::back_read_backs(m);
        hook(m).open = Some(Open { start: Instant::now(), read_backs, pops: 0, depth, records: Vec::new() });
    }
    let original = hook(m).lock;
    Ok(detour::pass(m, original))
}

fn push_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    if hook(m).open.as_ref().is_some_and(|o| o.depth.is_some()) {
        d3d8::hit_batch_next(m, d3d8::HitLock::Push);
    }
    let original = hook(m).push;
    Ok(detour::pass(m, original))
}

/// `PopHit(Count, Force)`: in a batched pass, the stack as it stands and the arguments, then the
/// lock is named for d3d8.
fn pop_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ri = m.cpu().gpr[1];
    let batched = match hook(m).open.as_mut() {
        Some(o) => {
            o.pops += 1;
            o.depth.is_some()
        }
        None => false,
    };
    if batched {
        let (count, force) = (arg(m, 1)?, arg(m, 2)? != 0);
        let (data, num) = (m.mem().read_u32(ri + HIT_STACK)?, m.mem().read_u32(ri + HIT_STACK + 4)?);
        let mut stack = vec![0u8; num.min(1 << 20) as usize];
        m.mem().read_bytes(data, &mut stack)?;
        if let Some(o) = hook(m).open.as_mut() {
            o.records.push(PopRecord { stack, count, force });
        }
        d3d8::hit_batch_next(m, d3d8::HitLock::Pop);
    }
    let original = hook(m).pop;
    Ok(detour::pass(m, original))
}

/// `Unlock(RI)`: a batched pass reads its boxes back and replays the hits, before the original
/// hands `HitCount` to the caller.
fn unlock_entry(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ri = arg(m, 1)?;
    if let Some(o) = hook(m).open.take() {
        if let Some(depth) = o.depth {
            replay_into(m, ri, depth, &o.records)?;
        }
        let hit_count = m.mem().read_u32(ri + HIT_COUNT)?;
        let data = m.mem().read_u32(ri + HIT_DATA)?;
        let mut hit_data = vec![0u8; hit_count.min(1 << 16) as usize];
        if data != 0 {
            m.mem().read_bytes(data, &mut hit_data)?;
        }
        let pass = Pass {
            ms: o.start.elapsed().as_secs_f64() * 1000.0,
            read_backs: d3d8::back_read_backs(m) - o.read_backs,
            pops: o.pops,
            batched: o.depth.is_some(),
            hit_count,
            hit_data,
        };
        let h = hook(m);
        h.total += 1;
        if h.total <= 200 {
            eprintln!(
                "[hit] pass {}: {:.2} ms, {} PopHits, {} read-backs, {}, HitCount {}",
                h.total,
                pass.ms,
                pass.pops,
                pass.read_backs,
                if pass.batched { "batched" } else { "stock" },
                pass.hit_count
            );
        }
        if h.passes.len() == KEEP {
            h.passes.remove(0);
        }
        h.passes.push(pass);
    }
    let original = hook(m).unlock;
    Ok(detour::pass(m, original))
}

/// The batch's answers, replayed into the render interface's hit data and count.
fn replay_into(m: &mut Machine, ri: u32, depth: Depth, records: &[PopRecord]) -> Result<(), ExecError> {
    let Some(boxes) = d3d8::hit_batch_finish(m) else {
        eprintln!("[hit] batched pass: the read-back failed; no hits");
        return Ok(());
    };
    if boxes.len() != records.len() {
        eprintln!("[hit] batched pass: {} boxes for {} PopHits; no hits replayed", boxes.len(), records.len());
        return Ok(());
    }
    let colors: Vec<Option<u32>> = boxes.iter().map(|b| hit_color(depth, &b.bytes)).collect();
    let size = m.mem().read_u32(ri + HIT_SIZE)?;
    let max = if size == 0 { 0 } else { m.mem().read_u32(size)? };
    let data = m.mem().read_u32(ri + HIT_DATA)?;
    for w in replay(records, &colors, max) {
        match w {
            HitWrite::Copy(bytes) => {
                m.mem_mut().write_u32(ri + HIT_COUNT, bytes.len() as u32)?;
                if data != 0 {
                    m.mem_mut().write_bytes(data, &bytes)?;
                }
            }
            HitWrite::Overflow => m.mem_mut().write_u32(ri + HIT_COUNT, 0)?,
        }
    }
    Ok(())
}

/// The last passes (up to 64), oldest first; None before install.
pub fn passes(m: &Machine) -> Option<&[Pass]> {
    m.ext::<Hook>().map(|h| h.passes.as_slice())
}

/// `live.json`'s `hit_test`: whether batching is on, the passes so far, and the last pass's
/// time, read-backs and PopHits.
pub fn json(m: &Machine) -> serde_json::Value {
    let Some(h) = m.ext::<Hook>() else { return serde_json::Value::Null };
    let last = h.passes.last();
    serde_json::json!({
        "batch": h.on,
        "passes": h.total,
        "last_ms": last.map(|p| p.ms),
        "last_read_backs": last.map(|p| p.read_backs),
        "last_pops": last.map(|p| p.pops),
        "last_batched": last.map(|p| p.batched),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box32(px: &[u32]) -> Vec<u8> {
        px.iter().flat_map(|p| p.to_le_bytes()).collect()
    }

    #[test]
    fn a_box_of_markers_is_not_hit() {
        assert_eq!(hit_color(Depth::Bits32, &box32(&[MARKER; 25])), None);
        let words: Vec<u8> = [0xFE0Du16; 25].iter().flat_map(|p| p.to_le_bytes()).collect();
        assert_eq!(hit_color(Depth::Bits16, &words), None);
    }

    #[test]
    fn the_first_changed_pixel_gives_the_colour() {
        let mut px = [MARKER; 25];
        px[7] = 0x0012_3456;
        px[9] = 0x00AB_CDEF;
        assert_eq!(hit_color(Depth::Bits32, &box32(&px)), Some(0xFF12_3456), "R G B from the pixel, A 255");
        // The whole dword is compared: a marker with its X byte set counts as changed.
        px[3] = 0x0100_FE0D;
        assert_eq!(hit_color(Depth::Bits32, &box32(&px)), Some(0xFF00_FE0D));
    }

    #[test]
    fn sixteen_bit_colours_follow_pophit_bit_for_bit() {
        let mut w = [0xFE0Du16; 25];
        w[4] = 0xF81F;
        let bytes: Vec<u8> = w.iter().flat_map(|p| p.to_le_bytes()).collect();
        // R = high byte & 0xF8; G = ((p >> 6) as u8) << 2; B = (p as u8) << 3.
        assert_eq!(hit_color(Depth::Bits16, &bytes), Some(0xFFF8_80F8));
    }

    fn rec(tag: u8, len: usize, count: u32, force: bool) -> PopRecord {
        PopRecord { stack: vec![tag; len], count, force }
    }

    #[test]
    fn hit_and_forced_pops_write_in_pop_order() {
        let pops = [rec(1, 16, 16, false), rec(2, 32, 16, false), rec(3, 16, 16, true), rec(4, 16, 16, false)];
        let colors = [None, Some(0xFF11_2233), None, None];
        let w = replay(&pops, &colors, 1024);
        let mut hit = vec![2u8; 32];
        hit[16 + 8..16 + 12].copy_from_slice(&0xFF11_2233u32.to_le_bytes());
        let mut forced = vec![3u8; 16];
        forced[8..12].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        assert_eq!(w, [HitWrite::Copy(hit), HitWrite::Copy(forced)]);
    }

    #[test]
    fn a_stack_longer_than_the_buffer_clears_the_count() {
        let w = replay(&[rec(5, 40, 16, false)], &[Some(0xFF00_0001)], 32);
        assert_eq!(w, [HitWrite::Overflow]);
        // Exactly the buffer's size still fits.
        assert!(matches!(replay(&[rec(5, 32, 16, false)], &[Some(0xFF00_0001)], 32)[..], [HitWrite::Copy(_)]));
    }
}
