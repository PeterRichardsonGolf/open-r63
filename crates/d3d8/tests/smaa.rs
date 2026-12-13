//! SMAA at Present, offscreen at 64x64 with read-back. Its own binary, so its devices do not
//! count against `wgpu_render`'s (the driver stops handing out devices after about 27 in one
//! process). Skipped under `RS3_SKIP_GPU_TESTS=1` or when the machine has no GPU adapter.

use d3d8::WgpuRenderer;
use d3d8::renderer::{DrawCall, Rect, Renderer, TexDesc, Transforms, Viewport};
use d3d8::state::{StateKey, default_render_states, default_stage_states};

const XYZRHW: u32 = 0x004;
const DIFFUSE: u32 = 0x040;
const D3DFMT_A8R8G8B8: u32 = 21;

/// The SMAA switch is process-wide, and tests run in parallel: this lock keeps them apart (and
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
    }
}

fn gpu() -> Option<Gpu> {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return None;
    }
    let lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    d3d8::tuning::set_smaa(false);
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

fn red(img: &[u8], x: u32, y: u32) -> u8 {
    img[((y * 64 + x) * 4) as usize]
}

#[test]
fn smaa_blends_an_aliased_edge_and_leaves_flat_areas_alone() {
    let Some(mut g) = gpu() else { return };
    let r = &mut g.r;
    let off = aliased_edge(r);
    // Without SMAA the edge is hard: every pixel is black or white.
    assert!(off.chunks(4).all(|p| p[0] == 0 || p[0] == 255), "the off frame is aliased");
    let frames = d3d8::tuning::smaa_frames();
    d3d8::tuning::set_smaa(true);
    let on = aliased_edge(r);
    assert_eq!(d3d8::tuning::smaa_frames(), frames + 1, "one frame filtered");
    let mut blended = 0;
    for y in 0..64u32 {
        for x in 0..64u32 {
            let i = ((y * 64 + x) * 4) as usize;
            let dist = (y as f32 + 0.5 - edge_y(x as f32 + 0.5)).abs();
            if dist > 3.0 {
                // Flat areas: unchanged, to the bit (alpha too).
                assert_eq!(&on[i..i + 4], &off[i..i + 4], "flat pixel {x},{y} changed");
            } else if on[i] != off[i] {
                // Near the edge: a mix of the two sides, grey (r = g = b), alpha kept.
                let b = on[i];
                assert!(
                    b > 0 && b < 255 && on[i + 1] == b && on[i + 2] == b && on[i + 3] == off[i + 3],
                    "{x},{y}: {:?}",
                    &on[i..i + 4]
                );
                blended += 1;
            }
        }
    }
    // Every 4-pixel step of the staircase gets graded; the steps at the frame border may not.
    assert!(blended >= 40, "only {blended} edge pixels blended");
    // Each interior row crosses one step: its greys fall from white to black, and the ramp is
    // symmetric about the step (pairs from both ends sum to white), as the line's true coverage.
    for y in 22..=34u32 {
        let ramp: Vec<u8> = (0..64).map(|x| red(&on, x, y)).filter(|&v| v > 0 && v < 255).collect();
        assert!(ramp.len() >= 4, "row {y}: ramp {ramp:?}");
        assert!(ramp.windows(2).all(|w| w[0] > w[1]), "row {y}: not falling {ramp:?}");
        for (a, b) in ramp.iter().zip(ramp.iter().rev()) {
            let sum = u32::from(*a) + u32::from(*b);
            assert!(sum.abs_diff(255) <= 2, "row {y}: not symmetric {ramp:?}");
        }
    }
    // A Present with nothing drawn since (a loading screen presenting the same frame) is not
    // filtered again: the image stays as it was.
    r.present(false);
    assert_eq!(r.read_back().expect("read back").rgba, on, "a second pass would soften it more");
    assert_eq!(d3d8::tuning::smaa_frames(), frames + 1);
    // A movie frame (written, not drawn) is left as the movie made it.
    let px: Vec<u8> = (0..64 * 64)
        .flat_map(|i| if (i % 64) < 32 { [0, 0, 0, 255] } else { [255; 4] })
        .collect();
    r.write_back_buffer(D3DFMT_A8R8G8B8, Rect { x: 0, y: 0, w: 64, h: 64 }, 256, &px);
    r.present(false);
    let movie = r.read_back().expect("read back").rgba;
    assert!(movie.chunks(4).all(|p| p[0] == 0 || p[0] == 255), "the movie frame stays hard");
    assert_eq!(d3d8::tuning::smaa_frames(), frames + 1);
}

#[test]
fn a_frame_drawn_only_into_a_render_target_is_not_filtered() {
    let Some(mut g) = gpu() else { return };
    let r = &mut g.r;
    // A hard edge in the back buffer, filtered once.
    d3d8::tuning::set_smaa(true);
    let shown = aliased_edge(r);
    let frames = d3d8::tuning::smaa_frames();
    // The next frame draws only into a render-target texture (a shadow map, say), then presents.
    r.create_texture(
        5,
        TexDesc {
            width: 64,
            height: 64,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    r.set_target(Some((5, 0)));
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(triangles(&[(0.0, 0.0), (64.0, 32.0), (0.0, 64.0)], 0xFFFF_FFFF));
    r.set_target(None);
    r.present(false);
    assert_eq!(d3d8::tuning::smaa_frames(), frames, "no back-buffer draw, no SMAA");
    assert_eq!(r.read_back().expect("read back").rgba, shown, "the back buffer is untouched");
    // Drawing into the back buffer again turns it back on.
    let _ = aliased_edge(r);
    assert_eq!(d3d8::tuning::smaa_frames(), frames + 1);
}
