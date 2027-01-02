//! The shadow blur op (`shadow_resolution`): a separable
//! Gaussian on a render-target texture through a temporary one, with the border left white.
//! Offscreen, its own binary. Skipped under `RS3_SKIP_GPU_TESTS=1` or without a GPU adapter.

use d3d8::renderer::{DrawCall, Rect, Renderer, TexDesc, Transforms, Viewport};
use d3d8::state::{StateKey, default_render_states, default_stage_states};
use d3d8::{ThreadedRenderer, WgpuRenderer};

const D3DFMT_A8R8G8B8: u32 = 21;

/// The SMAA and MSAA switches are process-wide, and tests run in parallel: this lock keeps them apart (and
/// keeps two devices from working at once, which some drivers do not survive).
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A renderer with the lock held and SMAA and MSAA off: nothing in this file turns them on.
struct Gpu {
    r: WgpuRenderer,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Gpu {
    /// The renderer, for a thread of its own, and the lock to hold while it lives.
    fn apart(self) -> (WgpuRenderer, std::sync::MutexGuard<'static, ()>) {
        (self.r, self._lock)
    }
}

fn gpu() -> Option<Gpu> {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return None;
    }
    let lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    d3d8::tuning::set_smaa(false);
    d3d8::tuning::set_msaa(0);
    match WgpuRenderer::new_offscreen(64, 64) {
        Ok(r) => Some(Gpu { r, _lock: lock }),
        Err(e) if e.contains("no GPU adapter") => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// `n` x `n` white pixels with a black column at x = 32 (BGRA in memory).
fn line(n: u32) -> Vec<u8> {
    let row = |_| (0..n).flat_map(|x| if x == 32 { [0u8, 0, 0, 255] } else { [255; 4] });
    (0..n).flat_map(row).collect()
}

/// Texture `id` as it is, over a whole picture of `n` x `n`.
fn show(id: u32, n: u32) -> DrawCall {
    const XYZRHW_DIFFUSE_TEX1: u32 = 0x004 | 0x040 | 0x100;
    let state = StateKey::from_state(&default_render_states(), &default_stage_states(), XYZRHW_DIFFUSE_TEX1, 1);
    let mut vertices = Vec::new();
    for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        for f in [u * n as f32 - 0.5, v * n as f32 - 0.5, 0.5, 1.0] {
            vertices.extend(f.to_le_bytes());
        }
        vertices.extend([0xFF; 4]);
        vertices.extend(u.to_le_bytes());
        vertices.extend(v.to_le_bytes());
    }
    DrawCall {
        fvf: state.fvf,
        state,
        prim: 4,
        stride: 28,
        vertices,
        indices: None,
        cached: None,
        textures: [Some(id), None, None, None, None, None, None, None],
        transforms: Transforms::default(),
        lighting: Default::default(),
        viewport: Viewport { x: 0, y: 0, w: n, h: n, min_z: 0.0, max_z: 1.0 },
        tfactor: 0,
        alpha_ref: 0,
    }
}

/// The renderer the game plays with is on its own thread, and the blur has to reach it there, between the draws
/// it was asked for.
#[test]
fn the_blur_reaches_the_renderer_on_its_own_thread_in_draw_order() {
    let Some(g) = gpu() else { return };
    let n = 64u32;
    let (r, _lock) = g.apart();
    let mut r = ThreadedRenderer::new(r);
    for id in [1, 2] {
        r.create_texture(id, TexDesc { width: n, height: n, levels: 1, format: D3DFMT_A8R8G8B8 });
    }
    r.upload(1, 0, Rect { x: 0, y: 0, w: n, h: n }, n * 4, &line(n));
    r.draw(show(1, n));
    let before = r.read_back().expect("read back");
    r.blur_target((1, 0), 2, 3, -std::f32::consts::LOG2_E / 8.0);
    r.draw(show(1, n));
    let after = r.read_back().expect("read back");
    let red = |img: &d3d8::Image, x: u32| img.rgba[((20 * n + x) * 4) as usize];
    assert_eq!((red(&before, 32), red(&before, 33), red(&before, 34)), (0, 255, 255), "the line, sharp");
    let (at, beside, far) = (red(&after, 32), red(&after, 34), red(&after, 10));
    assert!(at > 180 && (200..250).contains(&beside) && far == 255, "blurred: {at}, {beside}, {far}");
}

/// The line itself, and the border.
#[test]
fn a_line_spreads_to_a_gaussian_with_a_white_border() {
    let Some(mut g) = gpu() else { return };
    let n = 64u32;
    for id in [1, 2] {
        g.r.create_texture(id, TexDesc { width: n, height: n, levels: 1, format: D3DFMT_A8R8G8B8 });
    }
    g.r.upload(1, 0, Rect { x: 0, y: 0, w: n, h: n }, n * 4, &line(n));
    // sigma 2: variance 4, three texel pairs (radius 6).
    let variance = 4.0f32;
    g.r.blur_target((1, 0), 2, 3, -std::f32::consts::LOG2_E / (2.0 * variance));
    let img = g.r.texture_image(1).expect("read the target");
    let at = |x: u32, y: u32| img.rgba[((y * n + x) * 4) as usize];
    let w = |k: i32| (-(k * k) as f32 / (2.0 * variance)).exp();
    let sum: f32 = (-6..=6).map(w).sum();
    for k in 0..5 {
        let want = 255.0 * (1.0 - w(k) / sum);
        let got = f32::from(at(32 + k as u32, 20));
        assert!((got - want).abs() <= 3.0, "column 32+{k}: {got}, want {want:.1}");
    }
    assert_eq!(at(10, 20), 255, "far from the line: white");
    for i in 0..n {
        for (x, y) in [(i, 0), (i, n - 1), (0, i), (n - 1, i)] {
            assert_eq!(at(x, y), 255, "the border is white at ({x}, {y})");
        }
    }
}
