//! Hit-test batching. D3DDrv's `PushHit` saves the hit box and writes a marker into it, the
//! engine draws a proxy, and `PopHit` locks again: any changed pixel is a hit. Stock, each
//! `PopHit` lock reads the box back from the GPU (hundreds per planning click). Batched, each
//! `PopHit` lock copies the box into an atlas tile on the GPU, its save and restore run on the
//! GPU too, and one read-back at the end of the pass answers every proxy. These tests run the
//! same D3DDrv-like sequences both ways and compare the answers, the read-backs and what is left
//! in the back buffer. See `docs/re/planning-click-notes.md`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{DEV, call, device};
use d3d8::{DrawCall, HitLock, Image, Rect, Renderer, TexDesc};
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";
/// D3DDrv's hit-test marker, an X8R8G8B8 pixel.
const MARK: u32 = 0x0000_FE0D;
/// Where [`Painter`] puts every draw.
const DRAWN: Rect = Rect { x: 100, y: 50, w: 4, h: 4 };
/// The click's hit box: 4x4 of its 8x8 pixels are under [`DRAWN`].
const NEAR: Rect = Rect { x: 98, y: 48, w: 8, h: 8 };
/// A hit box far from every draw.
const FAR: Rect = Rect { x: 300, y: 200, w: 8, h: 8 };

/// Keeps the back buffer as RGBA8 like a GPU (clears fill it, back buffer writes land in it,
/// every draw paints [`DRAWN`] red), with the hit save slot and atlas tiles a GPU would keep.
/// Counts read-backs.
struct Painter {
    img: Rc<RefCell<Image>>,
    reads: Rc<Cell<u32>>,
    /// The save slot: the saved box's pixels, rows of its width.
    slot: Vec<u8>,
    tiles: Vec<Vec<u8>>,
}

impl Painter {
    fn put(&self, x: u32, y: u32, rgba: [u8; 4]) {
        let mut img = self.img.borrow_mut();
        let at = ((y * img.w + x) * 4) as usize;
        img.rgba[at..at + 4].copy_from_slice(&rgba);
    }
    fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let img = self.img.borrow();
        let at = ((y * img.w + x) * 4) as usize;
        img.rgba[at..at + 4].try_into().unwrap()
    }
    fn pixels(&self, r: Rect) -> Vec<u8> {
        (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).flat_map(move |x| self.get(x, y))).collect()
    }
}

impl Renderer for Painter {
    fn resize(&mut self, w: u32, h: u32) {
        *self.img.borrow_mut() = Image { w, h, rgba: vec![0; (4 * w * h) as usize] };
    }
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn write_back_buffer(&mut self, format: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        assert_eq!(format, 22, "X8R8G8B8 back buffer");
        for y in 0..rect.h {
            for x in 0..rect.w {
                let p = &bytes[(y * pitch + 4 * x) as usize..][..4];
                self.put(rect.x + x, rect.y + y, [p[2], p[1], p[0], 0xFF]);
            }
        }
    }
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, color: u32, _: f32, _: u32) {
        let [b, g, r, a] = color.to_le_bytes();
        for p in self.img.borrow_mut().rgba.chunks_mut(4) {
            p.copy_from_slice(&[r, g, b, a]);
        }
    }
    fn draw(&mut self, _: DrawCall) {
        for y in DRAWN.y..DRAWN.y + DRAWN.h {
            for x in DRAWN.x..DRAWN.x + DRAWN.w {
                self.put(x, y, [0xFF, 0, 0, 0xFF]);
            }
        }
    }
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        self.reads.set(self.reads.get() + 1);
        Some(self.img.borrow().clone())
    }
    fn hit_batching(&self) -> bool {
        true
    }
    fn hit_save(&mut self, rect: Rect) {
        self.slot = self.pixels(rect);
    }
    fn hit_restore(&mut self, rect: Rect) {
        let slot = std::mem::take(&mut self.slot);
        for (i, px) in slot.chunks(4).enumerate() {
            let (x, y) = (i as u32 % rect.w, i as u32 / rect.w);
            self.put(rect.x + x, rect.y + y, px.try_into().unwrap());
        }
        self.slot = slot;
    }
    fn hit_tile(&mut self, tile: u32, rect: Rect) {
        // An 8x8 tile, the box in its top-left corner.
        let mut t = vec![0u8; 8 * 8 * 4];
        for y in 0..rect.h {
            for x in 0..rect.w {
                let at = ((y * 8 + x) * 4) as usize;
                t[at..at + 4].copy_from_slice(&self.get(rect.x + x, rect.y + y));
            }
        }
        let tile = tile as usize;
        if self.tiles.len() <= tile {
            self.tiles.resize(tile + 1, Vec::new());
        }
        self.tiles[tile] = t;
    }
    fn hit_tiles(&mut self, n: u32) -> Option<Vec<u8>> {
        self.reads.set(self.reads.get() + 1);
        Some(self.tiles[..n as usize].concat())
    }
}

struct Env {
    e: common::Env,
    dev: u32,
    bb: u32,
    reads: Rc<Cell<u32>>,
    img: Rc<RefCell<Image>>,
    /// D3DDrv's one saved block (it is not a stack: a nested PushHit overwrites it).
    saved: Vec<u32>,
    /// Batch the hit locks.
    batch: bool,
}

fn env(batch: bool) -> Env {
    let mut e = common::env(None);
    let img = Rc::new(RefCell::new(Image { w: 0, h: 0, rgba: Vec::new() }));
    let reads = Rc::new(Cell::new(0));
    let painter = Painter { img: img.clone(), reads: reads.clone(), slot: Vec::new(), tiles: Vec::new() };
    d3d8::install(&mut e.m, Box::new(painter), None);
    let (_, dev) = device(&mut e.m);
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    // The launcher sets the hint once, at startup.
    d3d8::set_back_lock_hint(&mut e.m, Some(Box::new(|_| Some(NEAR))));
    let mut t = Env { e, dev, bb, reads, img, saved: Vec::new(), batch };
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    t
}

impl Env {
    /// Locks the whole back buffer (a NULL rect, as D3DDrv does), with the hint naming `rect`.
    fn lock(&mut self, rect: Rect) -> (u32, u32) {
        d3d8::set_back_lock_hint(&mut self.e.m, Some(Box::new(move |_| Some(rect))));
        let lr = scratch(&mut self.e.m, &[0u8; 8]);
        assert_eq!(call(&mut self.e.m, SURF, "LockRect", &[self.bb, lr, 0, 0]), 0);
        let r = |o| self.e.m.mem().read_u32(lr + o).unwrap();
        (r(0), r(4))
    }
    fn unlock(&mut self) {
        assert_eq!(call(&mut self.e.m, SURF, "UnlockRect", &[self.bb]), 0);
    }
    fn box_pixels(&self, (pitch, bits): (u32, u32), r: Rect) -> Vec<u32> {
        (r.y..r.y + r.h)
            .flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)))
            .map(|(x, y)| self.e.m.mem().read_u32(bits + y * pitch + 4 * x).unwrap())
            .collect()
    }
    fn draw(&mut self) {
        let dev = self.dev;
        call(&mut self.e.m, DEV, "SetVertexShader", &[dev, 0x44]);
        let verts = scratch(&mut self.e.m, &[0u8; 60]);
        assert_eq!(call(&mut self.e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 20]), 0);
    }
    /// D3DDrv's PushHit: saves the box, writes the marker over it.
    fn push_hit(&mut self, r: Rect) {
        if self.batch {
            assert!(d3d8::hit_batch_next(&mut self.e.m, HitLock::Push));
        }
        let l = self.lock(r);
        self.saved = self.box_pixels(l, r);
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                self.e.m.mem_mut().write_u32(l.1 + y * l.0 + 4 * x, MARK).unwrap();
            }
        }
        self.unlock();
    }
    /// D3DDrv's PopHit: how many of the box's pixels no longer hold the marker; then the saved
    /// block goes back.
    fn pop_hit(&mut self, r: Rect) -> usize {
        if self.batch {
            assert!(d3d8::hit_batch_next(&mut self.e.m, HitLock::Pop));
        }
        let l = self.lock(r);
        let changed = self.box_pixels(l, r).iter().filter(|&&p| p != MARK).count();
        for (i, &p) in self.saved.clone().iter().enumerate() {
            let (x, y) = (r.x + i as u32 % r.w, r.y + i as u32 / r.w);
            self.e.m.mem_mut().write_u32(l.1 + y * l.0 + 4 * x, p).unwrap();
        }
        self.unlock();
        changed
    }
    /// The renderer's pixels in `r` (RGB only).
    fn drawn(&self, r: Rect) -> Vec<[u8; 3]> {
        let img = self.img.borrow();
        (r.y..r.y + r.h)
            .flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)))
            .map(|(x, y)| img.rgba[((y * img.w + x) * 4) as usize..][..3].try_into().unwrap())
            .collect()
    }
}

/// Changed pixels per batched box (X8R8G8B8: compared as D3DDrv does, the whole dword).
fn changed(boxes: &[d3d8::HitBox]) -> Vec<usize> {
    boxes
        .iter()
        .map(|b| b.bytes.chunks(4).filter(|p| u32::from_le_bytes((*p).try_into().unwrap()) != MARK).count())
        .collect()
}

/// A pass of four proxies: one drawn over the click, one drawn elsewhere, one with no draw, and
/// a parent drawn over the click before its child (no draw) is pushed and popped.
/// Returns the game's own per-PopHit answers in PopHit order.
fn pass(t: &mut Env) -> Vec<usize> {
    let mut seen = Vec::new();
    t.push_hit(NEAR);
    t.draw();
    seen.push(t.pop_hit(NEAR));
    t.push_hit(FAR);
    t.draw();
    seen.push(t.pop_hit(FAR));
    t.push_hit(NEAR);
    seen.push(t.pop_hit(NEAR));
    t.push_hit(NEAR);
    t.draw();
    t.push_hit(NEAR);
    seen.push(t.pop_hit(NEAR));
    seen.push(t.pop_hit(NEAR));
    seen
}

#[test]
fn a_batched_pass_gives_the_stock_answers_with_one_read_back() {
    let mut stock = env(false);
    let want = pass(&mut stock);
    assert_eq!(want, [16, 0, 0, 0, 16], "stock: drawn, elsewhere, none, child, parent");
    assert!(stock.reads.get() >= 3, "stock reads back at the locks: {}", stock.reads.get());

    let mut t = env(true);
    let seen = pass(&mut t);
    assert_eq!(seen, [0, 0, 0, 0, 0], "batched: every PopHit lock shows the marker it wrote");
    assert_eq!(t.reads.get(), 0, "nothing read back during the pass");
    let boxes = d3d8::hit_batch_finish(&mut t.e.m).expect("batched");
    assert_eq!(t.reads.get(), 1, "one read-back for the pass");
    assert_eq!(boxes.len(), 5);
    assert_eq!(boxes.iter().map(|b| b.rect).collect::<Vec<_>>(), [NEAR, FAR, NEAR, NEAR, NEAR]);
    assert_eq!(changed(&boxes), want, "the same answers, in PopHit order");
    // The back buffer is left as the stock path leaves it (the nested restore included).
    assert_eq!(t.drawn(NEAR), stock.drawn(NEAR));
    // A box the game never wrote before this pass: the batched save is the GPU's, so the box
    // gets its own pixels back as on real hardware. (The stock path's PushHit saved the guest
    // copy there, which holds d3d8's unwritten-pixel fill, so its restore leaves the marker.)
    assert!(t.drawn(FAR).iter().all(|p| *p == [0x10; 3]), "the clear colour is back");
    assert!(stock.drawn(FAR).iter().all(|p| *p == [0x00, 0xFE, 0x0D]), "stock leaves the marker");
    // The batch is empty again.
    assert_eq!(d3d8::hit_batch_finish(&mut t.e.m).map(|b| b.len()), Some(0));
    assert_eq!(t.reads.get(), 1, "an empty batch reads nothing");
}

#[test]
fn a_batched_box_keeps_the_bits_the_game_wrote_outside_the_colour() {
    // X8R8G8B8: the read-back gives colour only; the X byte is the one the game's lock showed.
    let mut t = env(true);
    t.push_hit(NEAR);
    t.draw();
    t.pop_hit(NEAR);
    let boxes = d3d8::hit_batch_finish(&mut t.e.m).unwrap();
    let px: Vec<u32> = boxes[0].bytes.chunks(4).map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect();
    // Row 2, column 2 is the first drawn pixel (100, 50).
    assert_eq!(px[2 * 8 + 2], 0x00FF_0000);
    assert_eq!(px[0], MARK);
}

#[test]
fn hit_batching_is_ready_only_with_a_renderer_that_copies() {
    let mut t = env(true);
    assert_eq!(d3d8::hit_batch_ready(&t.e.m), Some(4), "X8R8G8B8: 4 bytes a pixel");
    let mut e = common::env(None);
    let (null, _) = d3d8::NullRenderer::new();
    d3d8::install(&mut e.m, Box::new(null), None);
    device(&mut e.m);
    assert_eq!(d3d8::hit_batch_ready(&e.m), None, "the null renderer keeps no pixels");
    assert!(!d3d8::hit_batch_next(&mut e.m, HitLock::Push));
    // Read-backs are counted for telemetry, stock and batched.
    let before = d3d8::back_read_backs(&t.e.m);
    t.push_hit(NEAR);
    t.pop_hit(NEAR);
    d3d8::hit_batch_finish(&mut t.e.m);
    assert_eq!(d3d8::back_read_backs(&t.e.m), before + 1);
}
