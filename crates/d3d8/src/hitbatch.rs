//! Hit-test batching. Build 412's D3DDrv finds what a planning click is on by hit-proxy
//! rendering: per proxy, `PushHit` locks the back buffer, saves the hit box (one 8x8 block, not a
//! stack) and writes a marker over it; the engine draws the proxy; `PopHit` locks again, and any
//! pixel that is no longer the marker makes the proxy a hit; it then puts the saved block back.
//! Stock, every `PopHit` lock waits for a GPU read-back of the box.
//!
//! Batched, the host names each of those locks before it happens ([`hit_batch_next`]), and:
//! - a `PushHit` lock copies the box into the renderer's save slot (GPU) and reads nothing; its
//!   unlock sends the marker the game wrote, every pixel of the box;
//! - a `PopHit` lock copies the box into the next atlas tile (GPU) and shows the game the marker
//!   its `PushHit` wrote, so `PopHit` sees no hit and only pops its stack; its unlock copies the
//!   save slot back over the box (GPU) instead of sending what the game restored;
//! - [`hit_batch_finish`], at the end of the pass, reads every tile back at once and returns each
//!   box as the stock lock would have shown it, for the host to replay the hits.
//!
//! The one save slot keeps D3DDrv's own nesting behaviour: a nested `PushHit` overwrites it, so
//! the outer `PopHit` restores what the inner one saved, as stock.
use x86_jit::{ExecError, Machine};

use crate::objects::{Resource, from_rgba, layout, rect_bytes, union};
use crate::renderer::HIT_TILES;
use crate::{D3dState, Rect, st};

/// Which of D3DDrv's hit-test functions makes the next back buffer lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitLock {
    Push,
    Pop,
}

/// One `PopHit` box of a batched pass: its pixels as the stock lock would have shown them
/// (rows of `rect.w` pixels in the back buffer's format).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitBox {
    pub rect: Rect,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct HitBatch {
    /// The kind of the next writable whole back buffer lock, set by the host.
    pub(crate) next: Option<HitLock>,
    /// The batched lock in progress and its box.
    pub(crate) locked: Option<(HitLock, Rect)>,
    /// What the last batched `PushHit` wrote into its box (the marker).
    pushed: Option<(Rect, Vec<u8>)>,
    /// Each `PopHit` since the last finish: its box and the box's bytes as its lock showed them.
    pops: Vec<(Rect, Vec<u8>)>,
    /// Tiles read back early because the atlas was full (RGBA8, 8x8 per tile).
    spilled: Vec<u8>,
    /// Tiles copied into the atlas since its last read-back.
    tiles: u32,
    /// An early read-back failed: this pass has no answers.
    failed: bool,
    /// The back buffer's format at the pass's locks.
    format: u32,
}

/// Bytes per pixel of the back buffer when hit-test batching can run: a renderer with GPU
/// copies ([`crate::Renderer::hit_batching`]), a lock hint naming the hit box, and a back buffer
/// format read-backs convert into. None otherwise.
pub fn hit_batch_ready(m: &Machine) -> Option<u32> {
    let s = m.ext::<D3dState>()?;
    if !s.renderer.hit_batching() || s.back_lock_hint.is_none() {
        return None;
    }
    let Some(&Resource::Surface { format, .. }) = s.resources.get(&s.back_surface) else {
        return None;
    };
    from_rgba(format, [0; 4], &mut [0u8; 4])?;
    Some(layout(format).0)
}

/// Names the next writable whole back buffer lock as `PushHit`'s or `PopHit`'s (call at their
/// entry). False, with nothing set, when batching cannot run ([`hit_batch_ready`]).
pub fn hit_batch_next(m: &mut Machine, kind: HitLock) -> bool {
    if hit_batch_ready(m).is_none() {
        return false;
    }
    st(m).hit.next = Some(kind);
    true
}

/// A batched hit-test lock of box `r` (the surface's pixels at `ptr`, `pitch` bytes a row).
pub(crate) fn lock(m: &mut Machine, kind: HitLock, r: Rect, format: u32, ptr: u32, pitch: u32) -> Result<(), ExecError> {
    st(m).hit.format = format;
    match kind {
        HitLock::Push => st(m).renderer.hit_save(r),
        HitLock::Pop => {
            let s = st(m);
            if s.hit.tiles == HIT_TILES {
                match s.renderer.hit_tiles(HIT_TILES) {
                    Some(px) => s.hit.spilled.extend(px),
                    None => s.hit.failed = true,
                }
                s.back_read_backs += 1;
                s.hit.tiles = 0;
            }
            let tile = s.hit.tiles;
            s.renderer.hit_tile(tile, r);
            s.hit.tiles += 1;
            // The game compares the box with the marker it wrote: show it that.
            if let Some((pr, bytes)) = s.hit.pushed.clone()
                && pr == r
            {
                let row = (r.w * layout(format).0) as usize;
                for (y, line) in bytes.chunks(row).enumerate() {
                    m.mem_mut().write_bytes(ptr + (r.y + y as u32) * pitch + r.x * layout(format).0, line)?;
                }
            }
            let (_, base) = rect_bytes(m, format, ptr, pitch, r)?;
            st(m).hit.pops.push((r, base));
        }
    }
    st(m).hit.locked = Some((kind, r));
    Ok(())
}

/// The unlock of a batched hit-test lock (see [`lock`]).
pub(crate) fn unlock(m: &mut Machine, kind: HitLock, r: Rect, format: u32, ptr: u32, pitch: u32) -> Result<(), ExecError> {
    match kind {
        HitLock::Push => {
            let (row, bytes) = rect_bytes(m, format, ptr, pitch, r)?;
            let s = st(m);
            s.renderer.write_back_buffer(format, r, row, &bytes);
            s.back_written = Some(s.back_written.map_or(r, |w| union(w, r)));
            s.hit.pushed = Some((r, bytes));
        }
        HitLock::Pop => {
            let s = st(m);
            s.renderer.hit_restore(r);
            // The GPU changed under the guest copy.
            s.back_stale = true;
        }
    }
    Ok(())
}

/// Ends a batched pass: reads every `PopHit` box since the last call back at once and returns
/// them in `PopHit` order. Empty when there were none (nothing is read); None when a read-back
/// failed or d3d8 is not installed. The batch starts over either way.
pub fn hit_batch_finish(m: &mut Machine) -> Option<Vec<HitBox>> {
    let s = m.ext_mut::<D3dState>()?;
    let h = std::mem::take(&mut s.hit);
    if h.pops.is_empty() {
        return (!h.failed).then(Vec::new);
    }
    let mut rgba = h.spilled;
    if h.tiles > 0 {
        s.back_read_backs += 1;
        rgba.extend(s.renderer.hit_tiles(h.tiles)?);
    }
    if h.failed || rgba.len() < h.pops.len() * 256 {
        return None;
    }
    let bpp = layout(h.format).0 as usize;
    let mut out = Vec::with_capacity(h.pops.len());
    for (i, (rect, mut bytes)) in h.pops.into_iter().enumerate() {
        let tile = &rgba[i * 256..(i + 1) * 256];
        for y in 0..rect.h as usize {
            for x in 0..rect.w as usize {
                let t = &tile[(y * 8 + x) * 4..][..4];
                let at = (y * rect.w as usize + x) * bpp;
                from_rgba(h.format, [t[0], t[1], t[2], t[3]], &mut bytes[at..at + bpp])?;
            }
        }
        out.push(HitBox { rect, bytes });
    }
    Some(out)
}

/// GPU read-backs so far for back buffer locks and hit-test passes (telemetry).
pub fn back_read_backs(m: &Machine) -> u64 {
    m.ext::<D3dState>().map_or(0, |s| s.back_read_backs)
}
