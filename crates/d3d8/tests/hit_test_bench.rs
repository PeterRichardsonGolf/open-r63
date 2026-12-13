//! Cost of one planning click's hit testing on the d3d8 side: D3DDrv's `PushHit` and `PopHit`
//! each lock the whole back buffer (a NULL rect, flags 0) around a 5x5 box, once per hit proxy
//! (about 337 on the Embassy planning map). The renderer here does no work, so this is the lock
//! path alone; a real GPU adds one small read-back per `PopHit`. Indicative only (perf claims
//! come from a slower machine):
//!
//!     cargo test --release -p d3d8 --test hit_test_bench -- --ignored --nocapture

mod common;

use common::{DEV, call, device};
use d3d8::{DrawCall, Image, Rect, Renderer, TexDesc};
use std::time::Instant;
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";
const PROXIES: u32 = 337;
const MARK: u32 = 0x0000_FE0D;
const HIT: Rect = Rect {
    x: 318,
    y: 238,
    w: 5,
    h: 5,
};

/// A renderer that does nothing but answer read-backs with a black image of the asked size.
struct Idle;

impl Renderer for Idle {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn write_back_buffer(&mut self, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: DrawCall) {}
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        None
    }
    fn read_back_rect(&mut self, rect: Rect) -> Option<Image> {
        Some(Image {
            w: rect.w,
            h: rect.h,
            rgba: vec![0; (4 * rect.w * rect.h) as usize],
        })
    }
}

/// What a run does at each `LockRect` and `UnlockRect`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    /// Whole-surface locks.
    Whole,
    /// Locks with the hit box as the lock hint.
    Hinted,
    /// No lock at all (an `UnlockRect` of the unlocked surface, which fails at once), for the
    /// test harness's own cost per call: each call runs a newly assembled guest stub.
    Floor,
}

/// Milliseconds for one click's hit testing at `w`x`h`.
fn click_ms(w: u32, h: u32, mode: Mode) -> f64 {
    let mut e = common::env(None);
    d3d8::install(&mut e.m, Box::new(Idle), None);
    let (_, dev) = device(&mut e.m);
    let pp: Vec<u8> = [w, h, 22, 1, 0, 1, 0, 1, 1, 75, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pp = scratch(&mut e.m, &pp);
    assert_eq!(call(&mut e.m, DEV, "Reset", &[dev, pp]), 0);
    if mode == Mode::Hinted {
        d3d8::set_back_lock_hint(&mut e.m, Some(Box::new(|_| Some(HIT))));
    }
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]), 0);
    let bb = e.m.mem().read_u32(p).unwrap();
    let lr = scratch(&mut e.m, &[0u8; 8]);
    // The floor run writes into the locked memory like the others.
    assert_eq!(call(&mut e.m, SURF, "LockRect", &[bb, lr, 0, 0x10]), 0);
    assert_eq!(call(&mut e.m, SURF, "UnlockRect", &[bb]), 0);
    let verts = scratch(&mut e.m, &[0u8; 60]);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x44]);
    call(&mut e.m, DEV, "Clear", &[dev, 0, 0, 1, 0, 0, 0]);
    let px = |pitch: u32, bits: u32, x: u32, y: u32| bits + (HIT.y + y) * pitch + 4 * (HIT.x + x);
    let t = Instant::now();
    for _ in 0..PROXIES {
        // PushHit: save the box, write the marker.
        lock(&mut e.m, bb, lr, mode);
        let (pitch, bits) = (
            e.m.mem().read_u32(lr).unwrap(),
            e.m.mem().read_u32(lr + 4).unwrap(),
        );
        let mut saved = Vec::new();
        for y in 0..HIT.h {
            for x in 0..HIT.w {
                let a = px(pitch, bits, x, y);
                saved.push(e.m.mem().read_u32(a).unwrap());
                e.m.mem_mut().write_u32(a, MARK).unwrap();
            }
        }
        unlock(&mut e.m, bb, mode);
        // The proxy's draw.
        assert_eq!(
            call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, verts, 20]),
            0
        );
        // PopHit: compare the box with the marker, put the saved pixels back.
        lock(&mut e.m, bb, lr, mode);
        let mut hit = false;
        for y in 0..HIT.h {
            for x in 0..HIT.w {
                let a = px(pitch, bits, x, y);
                hit |= e.m.mem().read_u32(a).unwrap() != MARK;
                e.m.mem_mut()
                    .write_u32(a, saved[(y * HIT.w + x) as usize])
                    .unwrap();
            }
        }
        std::hint::black_box(hit);
        unlock(&mut e.m, bb, mode);
    }
    t.elapsed().as_secs_f64() * 1000.0
}

fn lock(m: &mut x86_jit::Machine, bb: u32, lr: u32, mode: Mode) {
    if mode == Mode::Floor {
        assert_ne!(call(m, SURF, "UnlockRect", &[bb]), 0);
    } else {
        assert_eq!(call(m, SURF, "LockRect", &[bb, lr, 0, 0]), 0);
    }
}

fn unlock(m: &mut x86_jit::Machine, bb: u32, mode: Mode) {
    let r = call(m, SURF, "UnlockRect", &[bb]);
    assert_eq!(r == 0, mode != Mode::Floor);
}

#[test]
#[ignore = "microbench: run with --release --ignored --nocapture"]
fn one_click_of_hit_testing() {
    for (w, h) in [(640, 480), (1920, 1080)] {
        let median = |mode| {
            let mut runs: Vec<f64> = (0..5).map(|_| click_ms(w, h, mode)).collect();
            runs.sort_by(f64::total_cmp);
            runs[2]
        };
        let floor = median(Mode::Floor);
        for mode in [Mode::Whole, Mode::Hinted] {
            let t = median(mode);
            println!(
                "hit testing {w}x{h} {mode:?}: {PROXIES} proxies, {:.1} ms per click on the \
                 lock path ({t:.1} ms, less {floor:.1} ms of test harness calls)",
                t - floor
            );
        }
    }
}
