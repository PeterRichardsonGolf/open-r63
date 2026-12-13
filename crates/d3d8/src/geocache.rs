//! GPU-resident geometry: which guest vertex and index buffers have a copy on the GPU, and
//! which parts of each copy are stale.
//!
//! Static geometry used to be read, repacked and uploaded on every draw (about 1 MB per
//! in-mission frame). Now a vertex buffer (with the declaration and strides it is drawn with)
//! and an index buffer each get one GPU copy. `Lock` marks the locked bytes stale; a draw
//! re-uploads only the stale part of the range it uses.

use std::collections::HashMap;
use std::ops::Range;

/// Disjoint, sorted ranges.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Ranges(Vec<Range<u32>>);

impl Ranges {
    pub(crate) fn add(&mut self, r: Range<u32>) {
        if r.is_empty() {
            return;
        }
        let (mut lo, mut hi) = (r.start, r.end);
        self.0.retain(|x| {
            if x.end < lo || x.start > hi {
                true
            } else {
                lo = lo.min(x.start);
                hi = hi.max(x.end);
                false
            }
        });
        let at = self.0.partition_point(|x| x.start < lo);
        self.0.insert(at, lo..hi);
    }

    /// Removes and returns the parts inside `within`.
    pub(crate) fn take(&mut self, within: Range<u32>) -> Vec<Range<u32>> {
        let mut out = Vec::new();
        let mut keep = Vec::with_capacity(self.0.len() + 1);
        for x in self.0.drain(..) {
            let (lo, hi) = (x.start.max(within.start), x.end.min(within.end));
            if lo >= hi {
                keep.push(x);
                continue;
            }
            out.push(lo..hi);
            if x.start < lo {
                keep.push(x.start..lo);
            }
            if hi < x.end {
                keep.push(hi..x.end);
            }
        }
        self.0 = keep;
        out
    }

    #[cfg(test)]
    fn list(&self) -> &[Range<u32>] {
        &self.0
    }
}

/// Most streams one cached declaration may read.
pub(crate) const MAX_STREAMS: usize = 4;

/// A vertex copy: one guest declaration over its streams' buffers and strides. Fixed size, so
/// looking a copy up on every draw allocates nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct VertexKey {
    decl: u32,
    /// (buffer resource, stride) per stream the declaration reads, in stream order.
    streams: [(u32, u32); MAX_STREAMS],
    n: u8,
}

impl VertexKey {
    /// None for more than [`MAX_STREAMS`] streams.
    pub(crate) fn new(decl: u32, streams: &[(u32, u32)]) -> Option<Self> {
        let mut k = Self {
            decl,
            streams: [(0, 0); MAX_STREAMS],
            n: u8::try_from(streams.len()).ok()?,
        };
        k.streams.get_mut(..streams.len())?.copy_from_slice(streams);
        Some(k)
    }

    fn streams(&self) -> &[(u32, u32)] {
        &self.streams[..self.n as usize]
    }
}

/// FxHash (as in rustc): the keys are small integers, hashed on every draw.
#[derive(Default, Clone, Copy)]
pub(crate) struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        // Integer arrays (the state key's render states) hash as one byte slice: take it eight
        // bytes at a time, the tail zero-padded with its length mixed in.
        let (words, tail) = bytes.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_le_bytes(*w));
        }
        if !tail.is_empty() {
            let mut b = [0u8; 8];
            b[..tail.len()].copy_from_slice(tail);
            self.write_u64(u64::from_le_bytes(b) ^ ((tail.len() as u64) << 56));
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(u64::from(v));
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// A HashMap with the Fx hasher: the renderer's per-draw lookups hash small keys, where
/// SipHash's cost shows in the frame profile.
pub(crate) type FxMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Fx>>;

#[derive(Debug)]
pub(crate) struct Copy {
    /// The renderer's buffer key.
    pub key: u64,
    /// Vertices (vertex copies) or bytes (index copies) the copy holds.
    pub len: u32,
    /// Stale vertices (or bytes).
    pub stale: Ranges,
    /// Locks since the copy was made: a buffer the game keeps rewriting (its dynamic ring) is
    /// drawn by copying per draw instead, which needs no flush when it is overwritten.
    pub relocks: u32,
}

/// Locks after which a copy counts as dynamic.
pub(crate) const DYNAMIC_AFTER: u32 = 4;

impl Copy {
    pub(crate) fn dynamic(&self) -> bool {
        self.relocks >= DYNAMIC_AFTER
    }
}

#[derive(Default)]
pub(crate) struct GeoCache {
    next: u64,
    vertices: FxMap<VertexKey, Copy>,
    indices: FxMap<u32, Copy>,
    /// The vertex copies that read each buffer (a `Lock` touches only those).
    readers: FxMap<u32, Vec<VertexKey>>,
    /// The index spans found per index buffer (see [`GeoCache::span`]).
    spans: FxMap<u32, Spans>,
    /// Index scans made for cached draws (each reads a draw's indices from guest memory).
    pub(crate) span_scans: u64,
}

/// A draw's indices in an index buffer: first index, index count, `D3DFORMAT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SpanKey {
    pub start: u32,
    pub n: u32,
    pub format: u32,
}

/// The smallest and largest index of each draw seen from one index buffer since its last
/// write. `generation` counts the writes (`Lock`s) since the first span was kept.
#[derive(Debug, Default)]
struct Spans {
    generation: u64,
    of: FxMap<SpanKey, Option<(u32, u32)>>,
}

/// Spans kept per buffer before they are all dropped (a buffer drawn from at ever new
/// offsets without a `Lock` would otherwise grow the table without bound).
pub(crate) const MAX_SPANS: usize = 4096;

impl GeoCache {
    /// The vertex copy for `k`, holding `len` vertices; `true` when just made (all stale).
    pub(crate) fn vertices(&mut self, k: VertexKey, len: u32) -> (&mut Copy, bool) {
        let mut made = false;
        let next = &mut self.next;
        let readers = &mut self.readers;
        let c = self.vertices.entry(k).or_insert_with(|| {
            made = true;
            for &(b, _) in k.streams() {
                let list = readers.entry(b).or_default();
                if !list.contains(&k) {
                    list.push(k);
                }
            }
            *next += 1;
            let mut stale = Ranges::default();
            stale.add(0..len);
            Copy {
                key: *next,
                len,
                stale,
                relocks: 0,
            }
        });
        (c, made)
    }

    /// The index copy of buffer `id` (`len` bytes); `true` when just made (all stale).
    pub(crate) fn indices(&mut self, id: u32, len: u32) -> (&mut Copy, bool) {
        let mut made = false;
        let next = &mut self.next;
        let c = self.indices.entry(id).or_insert_with(|| {
            made = true;
            *next += 1;
            let mut stale = Ranges::default();
            stale.add(0..len);
            Copy {
                key: *next,
                len,
                stale,
                relocks: 0,
            }
        });
        (c, made)
    }

    /// The smallest and largest index of the draw `k` from index buffer `id` (`None` inside:
    /// no indices), if it was found since the buffer's last write. A static mesh's indices are
    /// then read once, not on every draw; the answer is the scan's as long as the game writes
    /// the buffer only through `Lock` (as the GPU copies assume too: `RS3_GEOCHECK` checks it).
    pub(crate) fn span(&self, id: u32, k: SpanKey) -> Option<Option<(u32, u32)>> {
        self.spans.get(&id)?.of.get(&k).copied()
    }

    /// Keeps a span just scanned (counted in [`GeoCache::span_scans`]).
    pub(crate) fn put_span(&mut self, id: u32, k: SpanKey, span: Option<(u32, u32)>) {
        self.span_scans += 1;
        let s = self.spans.entry(id).or_default();
        if s.of.len() >= MAX_SPANS {
            s.of.clear();
        }
        s.of.insert(k, span);
    }

    /// Writes (`Lock`s) to buffer `id` since its first span was kept.
    #[cfg(test)]
    pub(crate) fn span_generation(&self, id: u32) -> u64 {
        self.spans.get(&id).map_or(0, |s| s.generation)
    }

    /// Whether index buffer `id`'s copy is dynamic (without making one).
    pub(crate) fn index_dynamic(&self, id: u32) -> bool {
        self.indices.get(&id).is_some_and(Copy::dynamic)
    }

    /// Buffer `id`'s bytes `bytes` may have changed (`Lock`). Whatever the lock's flags: the
    /// game does overwrite, under `D3DLOCK_NOOVERWRITE`, vertices that earlier draws of the same
    /// frame use (harmless on hardware that has drawn them already, not when a frame is
    /// submitted at once), so uploads never assume otherwise.
    pub(crate) fn invalidate(&mut self, id: u32, bytes: Range<u32>) {
        // Any lock may rewrite indices: the next draw scans them again.
        if let Some(s) = self.spans.get_mut(&id) {
            s.generation += 1;
            s.of.clear();
        }
        let mark = |c: &mut Copy, r: Range<u32>| {
            c.relocks = c.relocks.saturating_add(1);
            c.stale.add(r);
        };
        for k in self.readers.get(&id).map(Vec::as_slice).unwrap_or_default() {
            let Some(c) = self.vertices.get_mut(k) else { continue };
            for &(b, stride) in k.streams() {
                if b == id && stride > 0 {
                    let r = bytes.start / stride..bytes.end.div_ceil(stride).min(c.len);
                    mark(c, r);
                }
            }
        }
        if let Some(c) = self.indices.get_mut(&id) {
            let r = bytes.start.min(c.len)..bytes.end.min(c.len);
            mark(c, r);
        }
    }

    /// Drops every copy of buffer `id`; returns their renderer keys.
    pub(crate) fn forget_buffer(&mut self, id: u32) -> Vec<u64> {
        let mut gone: Vec<u64> = Vec::new();
        self.vertices.retain(|k, c| {
            let keep = !k.streams().iter().any(|&(b, _)| b == id);
            if !keep {
                gone.push(c.key);
            }
            keep
        });
        if let Some(c) = self.indices.remove(&id) {
            gone.push(c.key);
        }
        self.spans.remove(&id);
        self.prune_readers();
        gone
    }

    /// Drops reader entries for copies that are gone.
    fn prune_readers(&mut self) {
        let vertices = &self.vertices;
        self.readers.retain(|_, list| {
            list.retain(|k| vertices.contains_key(k));
            !list.is_empty()
        });
    }

    /// Drops every copy made with declaration `decl`; returns their renderer keys.
    pub(crate) fn forget_decl(&mut self, decl: u32) -> Vec<u64> {
        let mut gone = Vec::new();
        self.vertices.retain(|k, c| {
            let keep = k.decl != decl;
            if !keep {
                gone.push(c.key);
            }
            keep
        });
        self.prune_readers();
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(bytes: &[u8]) -> u64 {
        use std::hash::Hasher;
        let mut h = Fx(0);
        h.write(bytes);
        h.finish()
    }

    #[test]
    fn fx_hashes_every_byte_of_a_slice() {
        let a = [7u8; 13];
        for i in 0..a.len() {
            let mut b = a;
            b[i] ^= 1;
            assert_ne!(fx(&a), fx(&b), "byte {i}");
        }
        assert_ne!(fx(&[0; 9]), fx(&[0; 10]), "the tail's length counts");
        assert_eq!(fx(&a), fx(&a));
    }

    #[test]
    fn ranges_merge_overlapping_and_touching() {
        let mut r = Ranges::default();
        r.add(10..20);
        r.add(30..40);
        r.add(20..25);
        r.add(0..2);
        assert_eq!(r.list(), &[0..2, 10..25, 30..40]);
        r.add(5..35);
        assert_eq!(r.list(), &[0..2, 5..40]);
    }

    #[test]
    fn take_returns_the_overlap_and_keeps_the_rest() {
        let mut r = Ranges::default();
        r.add(0..100);
        assert_eq!(r.take(10..20), vec![10..20]);
        assert_eq!(r.list(), &[0..10, 20..100]);
        assert_eq!(r.take(5..25), vec![5..10, 20..25]);
        assert_eq!(r.list(), &[0..5, 25..100]);
        assert!(r.take(5..25).is_empty());
    }

    #[test]
    fn a_new_copy_is_all_stale_and_a_lock_marks_the_vertices_it_touches() {
        let mut g = GeoCache::default();
        let k = VertexKey::new(7, &[(3, 32)]).unwrap();
        let (c, made) = g.vertices(k, 100);
        assert!(made);
        assert_eq!(c.stale.take(0..100), vec![0..100]);
        // Bytes 40..70 of buffer 3 at stride 32: vertices 1 and 2.
        g.invalidate(3, 40..70);
        let (c, made) = g.vertices(k, 100);
        assert!(!made);
        assert_eq!(c.stale.take(0..100), vec![1..3]);
    }

    #[test]
    fn a_copy_locked_again_and_again_becomes_dynamic() {
        let mut g = GeoCache::default();
        let k = VertexKey::new(2, &[(8, 16)]).unwrap();
        g.vertices(k, 64);
        g.indices(9, 128);
        for n in 0..DYNAMIC_AFTER {
            assert!(!g.vertices(k, 64).0.dynamic(), "after {n} locks");
            assert!(!g.index_dynamic(9));
            g.invalidate(8, 0..16);
            g.invalidate(9, 0..4);
        }
        assert!(g.vertices(k, 64).0.dynamic());
        assert!(g.index_dynamic(9));
        assert!(!g.index_dynamic(10), "no copy, not dynamic");
    }

    #[test]
    fn index_span_cache_keys_on_start_count_and_format() {
        let mut g = GeoCache::default();
        let k = |start, n, format| SpanKey { start, n, format };
        g.put_span(7, k(0, 3, 101), Some((1, 9)));
        assert_eq!(g.span(7, k(0, 3, 101)), Some(Some((1, 9))));
        for other in [k(3, 3, 101), k(0, 6, 101), k(0, 3, 102)] {
            assert_eq!(g.span(7, other), None, "{other:?} is its own span");
        }
        assert_eq!(g.span(8, k(0, 3, 101)), None, "another buffer");
        g.put_span(7, k(0, 3, 102), None);
        assert_eq!(g.span(7, k(0, 3, 102)), Some(None), "no indices is a span too");
        assert_eq!(g.span(7, k(0, 3, 101)), Some(Some((1, 9))));
        assert_eq!(g.span_scans, 2);
    }

    #[test]
    fn a_lock_drops_the_buffers_spans_and_a_release_forgets_them() {
        let mut g = GeoCache::default();
        let k = SpanKey { start: 0, n: 3, format: 101 };
        g.put_span(7, k, Some((1, 9)));
        g.put_span(8, k, Some((2, 4)));
        g.invalidate(7, 0..2);
        assert_eq!(g.span_generation(7), 1);
        assert_eq!(g.span(7, k), None, "written: scanned again");
        assert_eq!(g.span(8, k), Some(Some((2, 4))), "other buffers keep theirs");
        g.forget_buffer(8);
        assert_eq!(g.span(8, k), None);
        for i in 0..MAX_SPANS as u32 + 1 {
            g.put_span(9, SpanKey { start: i, ..k }, None);
        }
        assert!(g.spans[&9].of.len() <= MAX_SPANS, "bounded");
    }

    #[test]
    fn index_copies_track_bytes_and_forget_drops_both_kinds() {
        let mut g = GeoCache::default();
        let (c, _) = g.indices(5, 64);
        let ikey = c.key;
        c.stale.take(0..64);
        g.invalidate(5, 10..20);
        assert_eq!(g.indices(5, 64).0.stale.take(0..64), vec![10..20]);
        let vkey = g
            .vertices(
                VertexKey::new(1, &[(5, 16), (9, 8)]).unwrap(),
                10,
            )
            .0
            .key;
        let mut gone = g.forget_buffer(5);
        gone.sort();
        assert_eq!(gone, vec![ikey, vkey]);
        assert!(g.forget_decl(1).is_empty());
    }
}
