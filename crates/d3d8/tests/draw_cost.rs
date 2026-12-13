//! Per-draw costs of the cached `DrawIndexedPrimitive` path: the vertex range a draw's indices
//! reach is found once per index buffer write, not by scanning the indices on every draw.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{DEV, call, device, env_with};
use d3d8::renderer::Cached;
use d3d8::{DrawCall, Image, NullLog, Rect, Renderer, TexDesc};
use win_api::testing::scratch;

const IB: &str = "com:IDirect3DIndexBuffer8";
const VB: &str = "com:IDirect3DVertexBuffer8";

/// A renderer with GPU-resident geometry that keeps each draw's cached ranges.
struct Caching(Rc<RefCell<Vec<Option<Cached>>>>);

impl Renderer for Caching {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, call: DrawCall) {
        self.0.borrow_mut().push(call.cached);
    }
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        None
    }
    fn caches_geometry(&self) -> bool {
        true
    }
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn u16s(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

struct Scene {
    e: common::Env,
    dev: u32,
    ib: u32,
    draws: Rc<RefCell<Vec<Option<Cached>>>>,
}

/// Writes `bytes` at `offset` of buffer `b` through `Lock`/`Unlock`.
fn write(e: &mut common::Env, iface: &str, b: u32, offset: u32, bytes: &[u8]) {
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, iface, "Lock", &[b, offset, bytes.len() as u32, p, 0]), 0);
    let ptr = e.m.mem().read_u32(p).unwrap();
    e.m.mem_mut().write_bytes(ptr, bytes).unwrap();
    call(&mut e.m, iface, "Unlock", &[b]);
}

fn create(e: &mut common::Env, dev: u32, method: &str, iface: &str, fmt: u32, bytes: &[u8]) -> u32 {
    let out = scratch(&mut e.m, &[0u8; 4]);
    let len = bytes.len() as u32;
    assert_eq!(call(&mut e.m, DEV, method, &[dev, len, 0, fmt, 0, out]), 0);
    let b = e.m.mem().read_u32(out).unwrap();
    write(e, iface, b, 0, bytes);
    b
}

/// 100 vertices (position + colour, 16 bytes, through a declaration) and a 16-bit index
/// buffer holding `indices`, all bound.
fn scene(indices: &[u16]) -> Scene {
    let draws = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::new(RefCell::new(NullLog::default()));
    let mut e = env_with(Box::new(Caching(draws.clone())), log, None);
    let (_, dev) = device(&mut e.m);
    let mut v = Vec::new();
    for i in 0..100u32 {
        for f in [i as f32, 0.0, 0.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend((0xFF00_0000 | i).to_le_bytes());
    }
    let vb = create(&mut e, dev, "CreateVertexBuffer", VB, 0, &v);
    let ib = create(&mut e, dev, "CreateIndexBuffer", IB, 101, &u16s(indices));
    let decl = words(&[
        0x2000_0000,             // STREAM(0)
        0x4000_0000 | (2 << 16), // REG(0, FLOAT3)
        0x4000_0005 | (4 << 16), // REG(5, D3DCOLOR)
        0xFFFF_FFFF,             // END
    ]);
    let decl = scratch(&mut e.m, &decl);
    let h = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, DEV, "CreateVertexShader", &[dev, decl, 0, h, 0]), 0);
    let shader = e.m.mem().read_u32(h).unwrap();
    call(&mut e.m, DEV, "SetVertexShader", &[dev, shader]);
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, vb, 16]);
    call(&mut e.m, DEV, "SetIndices", &[dev, ib, 0]);
    Scene { e, dev, ib, draws }
}

impl Scene {
    /// A cached triangle-list draw; the vertices it reads, as a range of vertex indices.
    fn draw(&mut self, min: u32, num: u32, start: u32, count: u32) -> std::ops::Range<u64> {
        let n = self.draws.borrow().len();
        assert_eq!(
            call(&mut self.e.m, DEV, "DrawIndexedPrimitive", &[self.dev, 4, min, num, start, count]),
            0
        );
        let draws = self.draws.borrow();
        assert_eq!(draws.len(), n + 1, "one draw");
        let c = draws[n].clone().expect("drawn from the cached buffers");
        c.vertex_bytes.start / 16..c.vertex_bytes.end / 16
    }

    fn scans(&self) -> u64 {
        d3d8::index_span_scans(&self.e.m)
    }
}

/// The vertices `cover_indices` makes a draw read: the declared range widened to the smallest
/// and largest index (a model of it, from the indices the test wrote).
fn covered(min: u32, num: u32, indices: &[u16]) -> std::ops::Range<u64> {
    let lo = indices.iter().copied().min().map_or(min, u32::from).min(min);
    let hi = indices.iter().copied().max().map_or(0, u32::from).max(min + num.max(1) - 1);
    u64::from(lo)..u64::from(hi) + 1
}

#[test]
fn index_span_is_cached_per_buffer_until_written() {
    let idx = [20u16, 21, 25, 30, 31, 32];
    let mut s = scene(&idx);
    let base = s.scans();
    // Declared 20..23, the indices reach 25.
    assert_eq!(s.draw(20, 3, 0, 1), covered(20, 3, &idx[..3]));
    assert_eq!(s.draw(20, 3, 0, 1), 20..26);
    assert_eq!(s.scans() - base, 1, "a static buffer drawn twice is scanned once");
    // A write through Lock: the next draw scans again and follows the new indices.
    let new = [20u16, 21, 40];
    let (e, ib) = (&mut s.e, s.ib);
    write(e, IB, ib, 0, &u16s(&new));
    assert_eq!(s.draw(20, 3, 0, 1), covered(20, 3, &new));
    assert_eq!(s.draw(20, 3, 0, 1), 20..41);
    assert_eq!(s.scans() - base, 2, "the write made one rescan");
    // A lock that rewrites the same bytes is still a write: scanned again, same range.
    let (e, ib) = (&mut s.e, s.ib);
    write(e, IB, ib, 0, &u16s(&new));
    assert_eq!(s.draw(20, 3, 0, 1), 20..41);
    assert_eq!(s.scans() - base, 3);
}

#[test]
fn index_span_cache_keys_on_start_and_count() {
    let idx = [20u16, 21, 25, 30, 31, 32];
    let mut s = scene(&idx);
    let base = s.scans();
    let want = [covered(20, 3, &idx[..3]), covered(30, 3, &idx[3..]), covered(20, 3, &idx)];
    for round in 0..2 {
        assert_eq!(s.draw(20, 3, 0, 1), want[0], "round {round}");
        assert_eq!(s.draw(30, 3, 3, 1), want[1], "round {round}: its own start");
        assert_eq!(s.draw(20, 3, 0, 2), want[2], "round {round}: its own count");
        assert_eq!(s.scans() - base, 3, "round {round}: one scan per (start, count)");
    }
    assert_eq!(want[1], 30..33, "a range that holds its indices is left alone");
    assert_eq!(want[2], 20..33);
}

/// An index buffer the game keeps rewriting (its dynamic ring) is drawn by the copying path,
/// which finds the range from the indices it copies anyway: the cached path does not scan
/// them first only to hand the draw over.
#[test]
fn a_dynamic_index_buffer_is_not_scanned_by_the_cached_path() {
    let idx = [20u16, 21, 25];
    let mut s = scene(&idx);
    assert_eq!(s.draw(20, 3, 0, 1), 20..26, "static so far: cached");
    for _ in 0..4 {
        let (e, ib) = (&mut s.e, s.ib);
        write(e, IB, ib, 0, &u16s(&idx));
    }
    let scans = s.scans();
    let fixes = d3d8::index_range_fixes();
    assert_eq!(
        call(&mut s.e.m, DEV, "DrawIndexedPrimitive", &[s.dev, 4, 20, 3, 0, 1]),
        0
    );
    assert!(s.draws.borrow().last().unwrap().is_none(), "dynamic: drawn by copying");
    assert_eq!(s.scans(), scans, "no scan on the cached path");
    // Other tests widen ranges at the same time (a process-wide counter): at least this one.
    assert!(d3d8::index_range_fixes() > fixes, "the copying path still widens the range");
}
