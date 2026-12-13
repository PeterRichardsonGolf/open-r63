//! The shadow blur op (`shadow_resolution`): a separable
//! Gaussian on a render-target texture through a temporary one, with the border left white.
//! Offscreen, its own binary. Skipped under `RS3_SKIP_GPU_TESTS=1` or without a GPU adapter.

use d3d8::WgpuRenderer;
use d3d8::renderer::{Rect, Renderer, TexDesc};

const D3DFMT_A8R8G8B8: u32 = 21;

/// The SMAA and MSAA switches are process-wide, and tests run in parallel: this lock keeps them apart (and
/// keeps two devices from working at once, which some drivers do not survive).
static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A renderer with the lock held and SMAA off; SMAA is turned off again when it drops.
struct Gpu {
    r: WgpuRenderer,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        d3d8::tuning::set_smaa(false);
        d3d8::tuning::set_msaa(0);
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

/// Pretransformed, diffuse-coloured triangles over the 64x64 target.
#[test]
fn a_line_spreads_to_a_gaussian_with_a_white_border() {
    let Some(mut g) = gpu() else { return };
    let n = 64u32;
    for id in [1, 2] {
        g.r.create_texture(id, TexDesc { width: n, height: n, levels: 1, format: D3DFMT_A8R8G8B8 });
    }
    // White, with a black column at x = 32 (BGRA in memory).
    let mut px = Vec::new();
    for _y in 0..n {
        for x in 0..n {
            px.extend(if x == 32 { [0u8, 0, 0, 255] } else { [255, 255, 255, 255] });
        }
    }
    g.r.upload(1, 0, Rect { x: 0, y: 0, w: n, h: n }, n * 4, &px);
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
