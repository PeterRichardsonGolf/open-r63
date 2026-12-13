//! Guest heaps (`HeapCreate`/`HeapAlloc`/…): best-fit free lists with coalescing, kept on the
//! host side; block memory lives in guest segments reserved with `GuestMemory::find_free`.
//!
//! A heap handle is the guest address of its first segment, as on Windows. Blocks are 16-byte
//! aligned. `HeapSize` reports the requested size.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use guest_mem::Prot;
use x86_jit::Machine;

use crate::{Win32Error, WinState};

const ALIGN: u32 = 16;
/// Heap segments are placed from here up, below the game DLLs' preferred bases.
const HEAP_FLOOR: u32 = 0x0400_0000;
const MIN_SEGMENT: u32 = 0x10_0000;
const GROW_SEGMENT: u32 = 0x100_0000;
/// Blocks up to this capacity are recycled through per-size lists (no coalescing), as the
/// Windows low-fragmentation heap does: malloc/free churn then costs a push and a pop.
const QUICK_MAX: u32 = 1024;

/// Hashes the heap's block addresses (u32 keys, 16-byte aligned: the multiply's high bits are
/// folded down so the table's low-bit bucket index sees them); SipHash was a measurable share
/// of HeapAlloc/HeapFree.
#[derive(Default)]
struct AddrHash(u64);

impl std::hash::Hasher for AddrHash {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = (self.0 ^ u64::from(v)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type AddrMap<V> = HashMap<u32, V, std::hash::BuildHasherDefault<AddrHash>>;

#[derive(Debug, Default)]
pub struct GuestHeap {
    /// `(base, len)` of every reserved segment, in reservation order.
    segments: Vec<(u32, u32)>,
    /// Bump pointer and end of the newest segment.
    top: u32,
    end: u32,
    free_by_addr: BTreeMap<u32, u32>,
    free_by_size: BTreeSet<(u32, u32)>,
    /// Live blocks: address -> (capacity, requested size).
    used: AddrMap<(u32, u32)>,
    /// Freed blocks of capacity `16 * (i + 1)` (up to [`QUICK_MAX`]), most recent last.
    quick: Vec<Vec<u32>>,
    /// Maximum total reservation; 0 means growable.
    max: u32,
}

#[derive(Debug, Default)]
pub struct Heaps {
    heaps: BTreeMap<u32, GuestHeap>,
    /// `GetProcessHeap()`.
    pub process: u32,
    pub bytes_in_use: u64,
    /// Telemetry: the most bytes ever live across all heaps.
    pub high_water: u64,
    /// Hand out recycled memory as it was left (`RS3_HEAP_ZERO=0`); by default every block and
    /// every grown tail reads as zero.
    keep_old_bytes: bool,
    /// Telemetry: bytes zeroed for the guest (by this rule or `HEAP_ZERO_MEMORY`).
    pub zeroed: u64,
}

fn cap_for(size: u32) -> Option<u32> {
    size.max(1).checked_add(ALIGN - 1).map(|n| n & !(ALIGN - 1))
}

impl GuestHeap {
    fn reserved(&self) -> u64 {
        self.segments.iter().map(|&(_, l)| u64::from(l)).sum()
    }

    fn add_free(&mut self, mut at: u32, mut len: u32) {
        // Merge with the following free block.
        if let Some(next) = self.free_by_addr.remove(&(at + len)) {
            self.free_by_size.remove(&(next, at + len));
            len += next;
        }
        // Merge with the preceding free block.
        if let Some((&pa, &pl)) = self.free_by_addr.range(..at).next_back()
            && pa + pl == at
        {
            self.free_by_addr.remove(&pa);
            self.free_by_size.remove(&(pl, pa));
            at = pa;
            len += pl;
        }
        // A free block ending at the bump pointer returns to the bump region.
        if at + len == self.top {
            self.top = at;
            return;
        }
        self.free_by_addr.insert(at, len);
        self.free_by_size.insert((len, at));
    }

    fn take_free(&mut self, at: u32, len: u32) {
        self.free_by_addr.remove(&at);
        self.free_by_size.remove(&(len, at));
    }

    /// Frees a block: small ones to their size list, others to the coalescing lists.
    fn release(&mut self, at: u32, cap: u32) {
        if cap <= QUICK_MAX {
            let i = (cap / ALIGN - 1) as usize;
            if self.quick.len() <= i {
                self.quick.resize_with((QUICK_MAX / ALIGN) as usize, Vec::new);
            }
            self.quick[i].push(at);
        } else {
            self.add_free(at, cap);
        }
    }

    /// Carves `cap` bytes; reserves a new segment when nothing fits.
    fn carve(&mut self, m: &mut Machine, cap: u32) -> Result<u32, Win32Error> {
        if cap <= QUICK_MAX
            && let Some(at) = self
                .quick
                .get_mut((cap / ALIGN - 1) as usize)
                .and_then(Vec::pop)
        {
            return Ok(at);
        }
        if let Some(&(len, at)) = self.free_by_size.range((cap, 0)..).next() {
            self.take_free(at, len);
            if len > cap {
                self.add_free(at + cap, len - cap);
            }
            return Ok(at);
        }
        if self.end - self.top < cap {
            let seg_len = cap
                .checked_add(ALIGN)
                .ok_or(Win32Error::NOT_ENOUGH_MEMORY)?
                .max(GROW_SEGMENT)
                .next_multiple_of(0x1_0000);
            if self.max != 0 && self.reserved() + u64::from(seg_len) > u64::from(self.max) {
                return Err(Win32Error::NOT_ENOUGH_MEMORY);
            }
            let base = reserve(m, seg_len)?;
            if base == self.end
                && let Some(last) = self.segments.last_mut()
            {
                // Contiguous with the newest segment: grow it, keeping the bump region.
                last.1 += seg_len;
                self.end += seg_len;
                let at = self.top;
                self.top += cap;
                return Ok(at);
            }
            if self.end > self.top {
                let (top, end) = (self.top, self.end);
                self.top = 0; // the retired tail must go to the free lists, not the bump region
                self.add_free(top, end - top);
            }
            self.segments.push((base, seg_len));
            self.top = base;
            self.end = base + seg_len;
        }
        let at = self.top;
        self.top += cap;
        Ok(at)
    }
}

fn reserve(m: &mut Machine, len: u32) -> Result<u32, Win32Error> {
    let base = m
        .mem()
        .find_free(len, 0x1_0000, HEAP_FLOOR)
        .ok_or(Win32Error::NOT_ENOUGH_MEMORY)?;
    m.mem_mut()
        .map(base, len, Prot::RW)
        .map_err(|_| Win32Error::NOT_ENOUGH_MEMORY)?;
    Ok(base)
}

fn with_heaps<R>(m: &mut Machine, f: impl FnOnce(&mut Machine, &mut Heaps) -> R) -> R {
    m.with_ext::<WinState, _>(|m, st| f(m, &mut st.heaps))
}

/// `HeapCreate`: a new heap with `initial` bytes reserved (at least 1 MiB) and a total
/// reservation limit of `max` bytes (0: growable). Returns its handle.
pub fn create(m: &mut Machine, initial: u32, max: u32) -> Result<u32, Win32Error> {
    let first = initial
        .max(MIN_SEGMENT)
        .checked_next_multiple_of(0x1_0000)
        .ok_or(Win32Error::NOT_ENOUGH_MEMORY)?;
    let first = if max != 0 {
        first.min(max.next_multiple_of(0x1_0000))
    } else {
        first
    };
    let base = reserve(m, first)?;
    let heap = GuestHeap {
        segments: vec![(base, first)],
        top: base,
        end: base + first,
        max,
        ..GuestHeap::default()
    };
    with_heaps(m, |_, hs| hs.heaps.insert(base, heap));
    Ok(base)
}

/// `HeapDestroy`: releases every segment of the heap.
pub fn destroy(m: &mut Machine, h: u32) -> Result<(), Win32Error> {
    let heap = with_heaps(m, |_, hs| {
        if h == hs.process {
            return None;
        }
        let heap = hs.heaps.remove(&h)?;
        let live: u64 = heap.used.values().map(|&(c, _)| u64::from(c)).sum();
        hs.bytes_in_use -= live;
        Some(heap)
    })
    .ok_or(Win32Error::INVALID_HANDLE)?;
    for (base, len) in heap.segments {
        let _ = m.mem_mut().unmap(base, len);
    }
    Ok(())
}

/// `HeapAlloc`.
pub fn alloc(m: &mut Machine, h: u32, size: u32, zero: bool) -> Result<u32, Win32Error> {
    let (p, keep) = alloc_raw(m, h, size)?;
    if zero || !keep {
        zero_fill(m, p, size);
    }
    Ok(p)
}

/// A block with whatever bytes it holds, and whether the heaps keep old bytes.
fn alloc_raw(m: &mut Machine, h: u32, size: u32) -> Result<(u32, bool), Win32Error> {
    let cap = cap_for(size).ok_or(Win32Error::NOT_ENOUGH_MEMORY)?;
    let (p, keep) = with_heaps(m, |m, hs| {
        let heap = hs.heaps.get_mut(&h).ok_or(Win32Error::INVALID_HANDLE)?;
        let p = heap.carve(m, cap)?;
        heap.used.insert(p, (cap, size));
        hs.bytes_in_use += u64::from(cap);
        hs.high_water = hs.high_water.max(hs.bytes_in_use);
        Ok::<_, Win32Error>((p, hs.keep_old_bytes))
    })?;
    Ok((p, keep))
}

fn zero_fill(m: &mut Machine, at: u32, len: u32) {
    const ZEROS: [u8; 4096] = [0; 4096];
    if let Some(s) = m.ext_mut::<WinState>() {
        s.heaps.zeroed += u64::from(len);
    }
    let mut done = 0;
    while done < len {
        let n = (len - done).min(ZEROS.len() as u32);
        m.mem_mut()
            .write_bytes(at + done, &ZEROS[..n as usize])
            .expect("heap memory is mapped");
        done += n;
    }
}

/// `HeapFree`.
pub fn free(m: &mut Machine, h: u32, p: u32) -> Result<(), Win32Error> {
    with_heaps(m, |_, hs| {
        let heap = hs.heaps.get_mut(&h).ok_or(Win32Error::INVALID_HANDLE)?;
        let (cap, _) = heap.used.remove(&p).ok_or(Win32Error::INVALID_PARAMETER)?;
        heap.release(p, cap);
        hs.bytes_in_use -= u64::from(cap);
        Ok(())
    })
}

/// `HeapSize`: the size the block was requested with.
pub fn size(m: &Machine, h: u32, p: u32) -> Result<u32, Win32Error> {
    let hs = &m.ext::<WinState>().expect("win-api installed").heaps;
    let heap = hs.heaps.get(&h).ok_or(Win32Error::INVALID_HANDLE)?;
    heap.used
        .get(&p)
        .map(|&(_, req)| req)
        .ok_or(Win32Error::INVALID_PARAMETER)
}

/// `HeapReAlloc`: resizes in place when it can (shrink, or grow into a following free block);
/// otherwise moves the block unless `in_place_only`. With `zero`, a grown tail reads zero.
pub fn realloc_ex(
    m: &mut Machine,
    h: u32,
    p: u32,
    size: u32,
    zero: bool,
    in_place_only: bool,
) -> Result<u32, Win32Error> {
    let new_cap = cap_for(size).ok_or(Win32Error::NOT_ENOUGH_MEMORY)?;
    let in_place = with_heaps(m, |_, hs| {
        let heap = hs.heaps.get_mut(&h).ok_or(Win32Error::INVALID_HANDLE)?;
        let (cap, req) = *heap.used.get(&p).ok_or(Win32Error::INVALID_PARAMETER)?;
        let grown = if new_cap <= cap {
            if cap > new_cap {
                heap.add_free(p + new_cap, cap - new_cap);
            }
            true
        } else if let Some(&next) = heap.free_by_addr.get(&(p + cap))
            && cap + next >= new_cap
        {
            heap.take_free(p + cap, next);
            if cap + next > new_cap {
                heap.add_free(p + new_cap, cap + next - new_cap);
            }
            true
        } else if p + cap == heap.top && heap.end - p >= new_cap {
            heap.top = p + new_cap;
            true
        } else {
            false
        };
        if grown {
            heap.used.insert(p, (new_cap, size));
            hs.bytes_in_use = hs.bytes_in_use + u64::from(new_cap) - u64::from(cap);
            hs.high_water = hs.high_water.max(hs.bytes_in_use);
        }
        Ok::<_, Win32Error>((grown, req, hs.keep_old_bytes))
    })?;
    let (done, old_req, keep) = in_place;
    if done {
        if (zero || !keep) && size > old_req {
            zero_fill(m, p + old_req, size - old_req);
        }
        return Ok(p);
    }
    if in_place_only {
        return Err(Win32Error::NOT_ENOUGH_MEMORY);
    }
    let (q, _) = alloc_raw(m, h, size)?;
    let mut buf = vec![0u8; old_req.min(size) as usize];
    m.mem()
        .read_bytes(p, &mut buf)
        .expect("heap memory is mapped");
    m.mem_mut()
        .write_bytes(q, &buf)
        .expect("heap memory is mapped");
    if (zero || !keep) && size > old_req {
        zero_fill(m, q + old_req, size - old_req);
    }
    free(m, h, p)?;
    Ok(q)
}

/// The heap block an address falls in (for crash reports): a live block with its capacity and
/// requested size, or freed memory (a recycled small block, a coalesced free range, or the
/// untouched rest of the newest segment; `req` 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockAt {
    pub heap: u32,
    pub base: u32,
    pub cap: u32,
    pub req: u32,
    pub live: bool,
}

pub fn block_at(m: &Machine, at: u32) -> Option<BlockAt> {
    let hs = &m.ext::<WinState>()?.heaps;
    let inside = |base: u32, len: u32| at >= base && u64::from(at) < u64::from(base) + u64::from(len);
    for (&h, heap) in &hs.heaps {
        if !heap.segments.iter().any(|&(b, l)| inside(b, l)) {
            continue;
        }
        if let Some((&base, &(cap, req))) = heap.used.iter().find(|(b, (c, _))| inside(**b, *c)) {
            return Some(BlockAt { heap: h, base, cap, req, live: true });
        }
        if let Some((&base, &cap)) = heap.free_by_addr.range(..=at).next_back()
            && inside(base, cap)
        {
            return Some(BlockAt { heap: h, base, cap, req: 0, live: false });
        }
        for (i, list) in heap.quick.iter().enumerate() {
            let cap = ALIGN * (i as u32 + 1);
            if let Some(&base) = list.iter().find(|&&b| inside(b, cap)) {
                return Some(BlockAt { heap: h, base, cap, req: 0, live: false });
            }
        }
        if inside(heap.top, heap.end - heap.top) {
            return Some(BlockAt { heap: h, base: heap.top, cap: heap.end - heap.top, req: 0, live: false });
        }
    }
    None
}

/// Whether new heap memory reads as zero (the default; see [`Heaps`]).
pub fn set_zero_new(m: &mut Machine, on: bool) {
    let _ = with_heaps(m, |_, hs| {
        hs.keep_old_bytes = !on;
        Ok::<_, Win32Error>(())
    });
}

/// [`realloc_ex`] that may move the block.
pub fn realloc(m: &mut Machine, h: u32, p: u32, size: u32, zero: bool) -> Result<u32, Win32Error> {
    realloc_ex(m, h, p, size, zero, false)
}

/// `(base, len)` of the memory ranges reserved by heap `h`, sorted, with address-contiguous
/// segments merged (blocks may span them). For tests and telemetry.
pub fn segments(m: &Machine, h: u32) -> Vec<(u32, u32)> {
    let mut segs = m
        .ext::<WinState>()
        .and_then(|st| st.heaps.heaps.get(&h))
        .map(|heap| heap.segments.clone())
        .unwrap_or_default();
    segs.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(segs.len());
    for (b, l) in segs {
        match out.last_mut() {
            Some(last) if last.0 + last.1 == b => last.1 += l,
            _ => out.push((b, l)),
        }
    }
    out
}
