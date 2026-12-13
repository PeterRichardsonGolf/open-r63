//! MSAA on the back-buffer pass (`msaa` in `settings.toml`), offscreen at 64x64 with read-back.
//! Its own binary (devices are limited per process, see `smaa.rs`). Skipped under
//! `RS3_SKIP_GPU_TESTS=1` or when the machine has no GPU adapter.

use d3d8::WgpuRenderer;
use d3d8::renderer::{DrawCall, Rect, Renderer, TexDesc, Transforms, Viewport};
use d3d8::state::{StateKey, default_render_states, default_stage_states};

const XYZRHW: u32 = 0x004;
const DIFFUSE: u32 = 0x040;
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

fn gpu(msaa: u32) -> Option<Gpu> {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return None;
    }
    let lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    d3d8::tuning::set_smaa(false);
    d3d8::tuning::set_msaa(msaa);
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
fn triangles(points: &[(f32, f32)], color: u32) -> DrawCall {
    let state = StateKey::from_state(
        &default_render_states(),
        &default_stage_states(),
        XYZRHW | DIFFUSE,
        0,
    );
    let mut vertices = Vec::new();
    for &(x, y) in points {
        for f in [x, y, 0.5f32, 1.0] {
            vertices.extend(f.to_le_bytes());
        }
        vertices.extend(color.to_le_bytes());
    }
    DrawCall {
        fvf: state.fvf,
        state,
        prim: 4,
        stride: 20,
        vertices,
        indices: None,
        cached: None,
        textures: [None; 8],
        transforms: Transforms::default(),
        lighting: Default::default(),
        viewport: Viewport {
            x: 0,
            y: 0,
            w: 64,
            h: 64,
            min_z: 0.0,
            max_z: 1.0,
        },
        tfactor: 0xFFFF_FFFF,
        alpha_ref: 0,
    }
}

/// The y of the hard edge at column centre `x`: white below `20 + x / 4`, black above.
fn edge_y(x: f32) -> f32 {
    20.0 + x / 4.0
}

/// A black frame with a white region below a shallow line (the aliased staircase SMAA is
/// for), presented and read back.
fn aliased_edge(r: &mut WgpuRenderer) -> Vec<u8> {
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let (y0, y1) = (edge_y(0.0), edge_y(64.0));
    let corners = [(0.0, y0), (64.0, y1), (0.0, 64.0), (64.0, y1), (64.0, 64.0), (0.0, 64.0)];
    r.draw(triangles(&corners, 0xFFFF_FFFF));
    r.present(false);
    r.read_back().expect("read back").rgba
}

/// Pixels of the red channel strictly between black and white along the edge's columns.
fn intermediate(img: &[u8], w: u32) -> usize {
    (0..w).filter(|&x| {
        (0..w).any(|y| {
            let v = img[((y * w + x) * 4) as usize];
            v > 8 && v < 247
        })
    })
    .count()
}

#[test]
fn msaa_off_has_no_intermediate_coverage() {
    let Some(mut g) = gpu(0) else { return };
    assert_eq!(g.r.msaa_samples(), 1);
    let img = aliased_edge(&mut g.r);
    assert_eq!(intermediate(&img, 64), 0, "stock: a hard staircase");
}

#[test]
fn an_msaa_edge_has_intermediate_coverage() {
    let Some(mut g) = gpu(4) else { return };
    assert!(g.r.msaa_samples() >= 2, "the box GPU takes 4x (or at least 2x)");
    assert_eq!(d3d8::tuning::msaa_taken(), g.r.msaa_samples(), "telemetry reports the count taken");
    let img = aliased_edge(&mut g.r);
    assert!(intermediate(&img, 64) > 32, "most edge columns are blended: {}", intermediate(&img, 64));
}

#[test]
fn read_back_sees_resolved_pixels() {
    let Some(mut g) = gpu(4) else { return };
    g.r.clear(1, 0xFF00_0000, 1.0, 0);
    let (y0, y1) = (edge_y(0.0), edge_y(64.0));
    g.r.draw(triangles(&[(0.0, y0), (64.0, y1), (0.0, 64.0), (64.0, y1), (64.0, 64.0), (0.0, 64.0)], 0xFFFF_FFFF));
    // No present: a mid-frame read (a planning hit test) sees the resolved back buffer.
    let img = g.r.read_back_rect(Rect { x: 0, y: 0, w: 64, h: 64 }).expect("read back").rgba;
    assert!(intermediate(&img, 64) > 32);
}

#[test]
fn a_cpu_write_survives_a_multisampled_draw() {
    let Some(mut g) = gpu(4) else { return };
    g.r.clear(1, 0xFF00_0000, 1.0, 0);
    g.r.present(false);
    // A movie frame: the whole back buffer red, written by the CPU.
    let red: Vec<u8> = (0..64 * 64).flat_map(|_| [0u8, 0, 255, 255]).collect();
    g.r.write_back_buffer(D3DFMT_A8R8G8B8, Rect { x: 0, y: 0, w: 64, h: 64 }, 64 * 4, &red);
    // Something drawn over it without a clear (a subtitle).
    g.r.draw(triangles(&[(2.0, 2.0), (10.0, 2.0), (2.0, 10.0)], 0xFF00_FF00));
    g.r.present(false);
    let img = g.r.read_back().expect("read back").rgba;
    let at = |x: u32, y: u32| &img[((y * 64 + x) * 4) as usize..][..3];
    assert_eq!(at(40, 40), [255, 0, 0], "the CPU-written frame stays under the draw");
    assert_eq!(at(3, 3), [0, 255, 0], "the draw is on top");
}

#[test]
fn resize_keeps_msaa() {
    let Some(mut g) = gpu(4) else { return };
    g.r.resize(32, 32);
    g.r.clear(1, 0xFF00_0000, 1.0, 0);
    g.r.draw(triangles(&[(0.0, 8.0), (32.0, 16.0), (0.0, 32.0), (32.0, 16.0), (32.0, 32.0), (0.0, 32.0)], 0xFFFF_FFFF));
    g.r.present(false);
    let img = g.r.read_back().expect("read back").rgba;
    assert_eq!(img.len(), 32 * 32 * 4);
    assert!(intermediate(&img, 32) > 16);
}

#[test]
fn smaa_after_msaa_runs() {
    let Some(mut g) = gpu(4) else { return };
    d3d8::tuning::set_smaa(true);
    let img = aliased_edge(&mut g.r);
    assert!(intermediate(&img, 64) > 32);
    assert!(img.chunks(4).any(|p| p[0] == 255) && img.chunks(4).any(|p| p[0] == 0));
}

#[test]
fn a_render_target_texture_is_drawn_single_sample() {
    let Some(mut g) = gpu(4) else { return };
    // A 32x32 render-target texture drawn into in the same frame as the back buffer: no
    // validation error (a single-sample pipeline for it), and the back buffer still resolves.
    g.r.create_texture(7, TexDesc { width: 32, height: 32, levels: 1, format: D3DFMT_A8R8G8B8 });
    g.r.set_target(Some((7, 0)));
    g.r.clear(1, 0xFF00_0000, 1.0, 0);
    g.r.draw(triangles(&[(0.0, 0.0), (32.0, 0.0), (0.0, 32.0)], 0xFFFF_FFFF));
    g.r.set_target(None);
    let img = aliased_edge(&mut g.r);
    assert!(intermediate(&img, 64) > 32);
}

#[test]
fn eight_and_two_samples_render_or_fall_back_cleanly() {
    for asked in [8, 2] {
        let Some(mut g) = gpu(asked) else { return };
        let taken = g.r.msaa_samples();
        assert!(taken <= asked && taken >= 1, "{asked} asked, {taken} taken");
        let img = aliased_edge(&mut g.r);
        assert!(img.chunks(4).any(|p| p[0] == 255), "{asked}x: the frame is drawn (no invalid command buffers)");
        if taken > 1 {
            // Two samples cover a shallow edge's columns only every so often.
            let least = if taken >= 4 { 32 } else { 8 };
            assert!(intermediate(&img, 64) > least, "{asked} asked, {taken}x taken: edges blended in {} columns", intermediate(&img, 64));
        }
    }
}
