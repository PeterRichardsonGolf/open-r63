//! A back buffer lock shows the game what was drawn over the pixels it wrote. D3DDrv's hit
//! testing (planning-map clicks go through `UViewport` hit detection) writes a marker colour into
//! the locked back buffer, renders an actor and locks again: the actor is hit if any marker pixel
//! changed. Pixels the game did not write this frame are not read back, so the locks the game
//! makes every frame (`DisplayVideo`, `ReadPixels`) never wait for the GPU.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{DEV, call, device};
use d3d8::{DrawCall, Image, Rect, Renderer, TexDesc};
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";
/// D3DDrv's hit-test marker, an X8R8G8B8 pixel.
const MARK: u32 = 0x0000_FE0D;
/// Where [`Painter`] puts every draw.
const DRAWN: Rect = Rect {
    x: 100,
    y: 50,
    w: 4,
    h: 4,
};

/// Keeps the back buffer as RGBA8 like a GPU: clears fill it, back buffer writes land in it,
/// and every draw paints [`DRAWN`] red. Counts read-backs, and fails them while blind.
struct Painter(Rc<RefCell<Image>>, Rc<Cell<u32>>, Rc<Cell<bool>>);

impl Painter {
    fn put(&self, x: u32, y: u32, rgba: [u8; 4]) {
        let mut img = self.0.borrow_mut();
        let at = ((y * img.w + x) * 4) as usize;
        img.rgba[at..at + 4].copy_from_slice(&rgba);
    }
}

impl Renderer for Painter {
    fn resize(&mut self, w: u32, h: u32) {
        *self.0.borrow_mut() = Image {
            w,
            h,
            rgba: vec![0; (4 * w * h) as usize],
        };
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
        for p in self.0.borrow_mut().rgba.chunks_mut(4) {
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
        self.1.set(self.1.get() + 1);
        (!self.2.get()).then(|| self.0.borrow().clone())
    }
}

struct Env {
    e: common::Env,
    dev: u32,
    bb: u32,
    reads: Rc<Cell<u32>>,
    /// The renderer's pixels.
    img: Rc<RefCell<Image>>,
    /// Read-backs fail while set.
    blind: Rc<Cell<bool>>,
}

fn env() -> Env {
    let mut e = common::env(None);
    let img = Rc::new(RefCell::new(Image {
        w: 0,
        h: 0,
        rgba: Vec::new(),
    }));
    let (reads, blind) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let painter = Painter(img.clone(), reads.clone(), blind.clone());
    d3d8::install(&mut e.m, Box::new(painter), None);
    let (_, dev) = device(&mut e.m);
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    Env {
        e,
        dev,
        bb,
        reads,
        img,
        blind,
    }
}

impl Env {
    /// Locks the whole back buffer (a NULL rect, as D3DDrv's hit testing does): (pitch, bits).
    fn lock(&mut self, flags: u32) -> (u32, u32) {
        let lr = scratch(&mut self.e.m, &[0u8; 8]);
        assert_eq!(call(&mut self.e.m, SURF, "LockRect", &[self.bb, lr, 0, flags]), 0);
        let r = |o| self.e.m.mem().read_u32(lr + o).unwrap();
        (r(0), r(4))
    }
    fn unlock(&mut self) {
        assert_eq!(call(&mut self.e.m, SURF, "UnlockRect", &[self.bb]), 0);
    }
    fn pixel(&self, (pitch, bits): (u32, u32), x: u32, y: u32) -> u32 {
        self.e.m.mem().read_u32(bits + y * pitch + 4 * x).unwrap()
    }
    /// The renderer's pixel at (`x`, `y`) as 0xRRGGBB.
    fn drawn(&self, x: u32, y: u32) -> u32 {
        let img = self.img.borrow();
        let p = &img.rgba[((y * img.w + x) * 4) as usize..][..3];
        u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2])
    }
    /// Names `rect` as what every writable whole-surface back buffer lock touches.
    fn hint(&mut self, rect: Rect) {
        d3d8::set_back_lock_hint(&mut self.e.m, Some(Box::new(move |_| Some(rect))));
    }
    fn present(&mut self) {
        let dev = self.dev;
        assert_eq!(call(&mut self.e.m, DEV, "Present", &[dev, 0, 0, 0, 0]), 0);
    }
    fn draw(&mut self) {
        let dev = self.dev;
        call(&mut self.e.m, DEV, "SetVertexShader", &[dev, 0x44]);
        let verts = scratch(&mut self.e.m, &[0u8; 60]);
        assert_eq!(call(&mut self.e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 20]), 0);
    }
    /// D3DDrv's PushHit: the marker over the 8x8 block at (`x`, `y`).
    fn push_hit(&mut self, x: u32, y: u32) {
        let (pitch, bits) = self.lock(0);
        for row in y..y + 8 {
            for col in x..x + 8 {
                self.e
                    .m
                    .mem_mut()
                    .write_u32(bits + row * pitch + 4 * col, MARK)
                    .unwrap();
            }
        }
        self.unlock();
    }
    /// D3DDrv's PopHit: how many of the block's pixels no longer hold the marker.
    fn pop_hit(&mut self, x: u32, y: u32) -> usize {
        let l = self.lock(0);
        let changed = (y..y + 8)
            .flat_map(|row| (x..x + 8).map(move |col| (col, row)))
            .filter(|&(col, row)| self.pixel(l, col, row) != MARK)
            .count();
        self.unlock();
        changed
    }
}

#[test]
fn hit_testing_sees_the_pixels_a_draw_changed() {
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    // The click is at (98, 48): the drawn block covers 4x4 of its 8x8 pixels.
    t.push_hit(98, 48);
    t.draw();
    assert_eq!(t.pop_hit(98, 48), 16, "the actor drawn over the click is hit");
}

#[test]
fn hit_testing_sees_no_change_where_nothing_was_drawn() {
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    // A proxy drawn elsewhere: the marker block at (300, 200) reads back exactly.
    t.push_hit(300, 200);
    t.draw();
    assert_eq!(t.pop_hit(300, 200), 0, "nothing drawn at the click");
    // And a proxy with no draws at all.
    t.push_hit(98, 48);
    assert_eq!(t.pop_hit(98, 48), 0);
}

#[test]
fn locks_read_nothing_back_unless_the_game_wrote_this_frame() {
    let mut t = env();
    let dev = t.dev;
    // DisplayVideo with no movie and ReadPixels lock every frame without writing.
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    t.draw();
    t.lock(0);
    t.unlock();
    t.lock(0x10);
    t.unlock();
    // A marker written in the last frame is gone with that frame.
    t.push_hit(98, 48);
    t.present();
    t.draw();
    t.lock(0);
    t.unlock();
    // Present's per-frame ReadPixels (read-only) after a movie frame was written and drawn over.
    t.push_hit(98, 48);
    t.draw();
    t.lock(0x10);
    t.unlock();
    assert_eq!(t.reads.get(), 0, "no GPU read-back");
}

#[test]
fn a_lock_with_no_draw_since_reads_nothing_back() {
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    t.draw();
    t.push_hit(98, 48);
    assert_eq!(t.pop_hit(98, 48), 0);
    assert_eq!(t.reads.get(), 0, "the guest copy is current");
    t.draw();
    assert_eq!(t.pop_hit(98, 48), 16);
    assert_eq!(t.reads.get(), 1);
}

#[test]
fn a_hit_test_lock_shows_the_read_back_pixels_not_the_unwritten_fill() {
    // A writable back buffer lock also fills the locked pixels with the unwritten-pixel marker
    // (so unlock can tell what the game wrote). The pixels it just read back from the renderer
    // must keep their values: PopHit compares them with D3DDrv's 0xFE0D marker.
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    t.push_hit(98, 48);
    t.draw();
    let l = t.lock(0);
    for y in 48..56 {
        for x in 98..106 {
            let drawn = (DRAWN.x..DRAWN.x + DRAWN.w).contains(&x)
                && (DRAWN.y..DRAWN.y + DRAWN.h).contains(&y);
            let px = t.pixel(l, x, y);
            if drawn {
                assert_eq!(px & 0x00FF_FFFF, 0x00FF_0000, "drawn ({x},{y})");
            } else {
                assert_eq!(px, MARK, "undrawn ({x},{y})");
            }
        }
    }
    t.unlock();
    // Unlocking without writes leaves the renderer's pixels as drawn.
    assert_eq!(t.drawn(100, 50), 0xFF_0000);
    assert_eq!(t.drawn(98, 48), MARK, "the hit marker the game wrote");
}

#[test]
fn a_failed_read_back_leaves_the_fill_and_the_staleness() {
    // When the renderer cannot read back, the copy is not current where the draws went: the
    // lock marks those pixels like any other, and the next lock tries the read-back again.
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    t.push_hit(98, 48);
    t.draw();
    t.blind.set(true);
    let l = t.lock(0);
    assert_ne!(t.pixel(l, 98, 48), MARK, "not read back, so marked as unwritten");
    t.unlock();
    t.blind.set(false);
    let l = t.lock(0);
    assert_eq!(t.pixel(l, 100, 50) & 0x00FF_FFFF, 0x00FF_0000, "read back now");
    assert_eq!(t.pixel(l, 98, 48), MARK);
    t.unlock();
}

#[test]
fn a_hinted_lock_touches_only_the_hinted_rectangle() {
    let mut t = env();
    let dev = t.dev;
    call(&mut t.e.m, DEV, "Clear", &[dev, 0, 0, 1, 0xFF10_1010, 0, 0]);
    // The game's copy holds its own pixel far from the box.
    let l = t.lock(0);
    t.e.m.mem_mut().write_u32(l.1 + 300 * l.0 + 4 * 400, 0x0012_3456).unwrap();
    t.unlock();
    t.present();
    t.hint(Rect {
        x: 98,
        y: 48,
        w: 8,
        h: 8,
    });
    let l = t.lock(0);
    assert_eq!(
        t.pixel(l, 400, 300),
        0x0012_3456,
        "outside the hint: not marked"
    );
    t.unlock();
    // Hit testing works the same through hinted locks.
    t.push_hit(98, 48);
    t.draw();
    assert_eq!(t.pop_hit(98, 48), 16, "the actor drawn over the click is hit");
    t.push_hit(98, 48);
    assert_eq!(t.pop_hit(98, 48), 0, "no draw, no hit");
}
