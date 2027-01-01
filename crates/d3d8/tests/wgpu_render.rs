//! The wgpu renderer, offscreen at 64x64 with read-back. Skipped under `RS3_SKIP_GPU_TESTS=1`
//! or when the machine has no GPU adapter.

use d3d8::renderer::{
    Cached, DrawCall, Light, Lighting, Material, Rect, Renderer, TexDesc, Transforms, Viewport,
    face_level,
};
use d3d8::state::{StateKey, default_render_states, default_stage_states};
use d3d8::{WgpuRenderer, generate_wgsl};

const XYZRHW: u32 = 0x004;
const DIFFUSE: u32 = 0x040;
const TEX1: u32 = 0x100;
const D3DFMT_A8R8G8B8: u32 = 21;
const D3DFMT_DXT1: u32 = 0x3154_5844;

/// A renderer with this binary's GPU lock held: tests run in parallel, and some drivers
/// (a test machine's, in a container) deadlock when several devices in one process work at once.
struct Gpu {
    r: WgpuRenderer,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for Gpu {
    type Target = WgpuRenderer;
    fn deref(&self) -> &WgpuRenderer {
        &self.r
    }
}

impl std::ops::DerefMut for Gpu {
    fn deref_mut(&mut self) -> &mut WgpuRenderer {
        &mut self.r
    }
}

static GPU_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu() -> Option<Gpu> {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return None;
    }
    let lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    match WgpuRenderer::new_offscreen(64, 64) {
        Ok(r) => Some(Gpu { r, _lock: lock }),
        Err(e) if e.contains("no GPU adapter") => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// Default D3D8 state with `rs`/`tss` overrides.
fn key(fvf: u32, bound: u8, rs: &[(usize, u32)], tss: &[(usize, usize, u32)]) -> StateKey {
    let mut r = default_render_states();
    let mut t = default_stage_states();
    for &(s, v) in rs {
        r[s] = v;
    }
    for &(st, s, v) in tss {
        t[st][s] = v;
    }
    StateKey::from_state(&r, &t, fvf, bound)
}

/// A screen-space quad over the whole 64x64 target as a 6-vertex triangle list; with `tex`,
/// texture coordinates 0..1.
fn quad(color: u32, tex: bool) -> (Vec<u8>, u32) {
    let corners: [(f32, f32, f32, f32); 6] = [
        (0.0, 0.0, 0.0, 0.0),
        (64.0, 0.0, 1.0, 0.0),
        (0.0, 64.0, 0.0, 1.0),
        (64.0, 0.0, 1.0, 0.0),
        (64.0, 64.0, 1.0, 1.0),
        (0.0, 64.0, 0.0, 1.0),
    ];
    let mut v = Vec::new();
    for (x, y, u, w) in corners {
        for f in [x, y, 0.5f32, 1.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend(color.to_le_bytes());
        if tex {
            v.extend(u.to_le_bytes());
            v.extend(w.to_le_bytes());
        }
    }
    (v, if tex { 28 } else { 20 })
}

fn draw(state: StateKey, color: u32, tex: Option<u32>, alpha_ref: u32) -> DrawCall {
    let (vertices, stride) = quad(color, tex.is_some());
    let mut textures = [None; 8];
    textures[0] = tex;
    DrawCall {
        fvf: state.fvf,
        state,
        prim: 4,
        stride,
        vertices,
        indices: None,
        cached: None,
        textures,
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
        alpha_ref,
    }
}

fn pixel(r: &mut WgpuRenderer, x: u32, y: u32) -> [u8; 4] {
    let img = r.read_back().expect("read back");
    let i = ((y * img.w + x) * 4) as usize;
    [
        img.rgba[i],
        img.rgba[i + 1],
        img.rgba[i + 2],
        img.rgba[i + 3],
    ]
}

fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// 2x2 A8R8G8B8 texture: white, red / green, blue (BGRA bytes in memory).
fn four_colour_texture(r: &mut WgpuRenderer, id: u32) {
    r.create_texture(
        id,
        TexDesc {
            width: 2,
            height: 2,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    let px: [u32; 4] = [0xFFFF_FFFF, 0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF];
    let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
    r.upload(
        id,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 2,
        },
        8,
        &bytes,
    );
}

#[test]
fn pretransformed_quad_fills_viewport() {
    let Some(mut r) = gpu() else { return };
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(draw(
        key(XYZRHW | DIFFUSE, 0, &[], &[]),
        0xFF33_6699,
        None,
        0,
    ));
    r.present(true);
    for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63), (32, 32)] {
        assert_eq!(pixel(&mut r, x, y), [0x33, 0x66, 0x99, 0xFF], "({x},{y})");
    }
}

#[test]
fn texture_modulate_diffuse() {
    let Some(mut r) = gpu() else { return };
    four_colour_texture(&mut r, 1);
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 4)]); // COLOROP = MODULATE
    r.draw(draw(k, 0xFF80_8080, Some(1), 0));
    r.present(true);
    for ((x, y), want) in [
        ((16, 16), [0x80, 0x80, 0x80]),
        ((48, 16), [0x80, 0x00, 0x00]),
        ((16, 48), [0x00, 0x80, 0x00]),
        ((48, 48), [0x00, 0x00, 0x80]),
    ] {
        let p = pixel(&mut r, x, y);
        assert!(
            near(p, [want[0], want[1], want[2], 0xFF], 2),
            "({x},{y}): {p:x?}"
        );
    }
}

#[test]
fn alpha_blend_srcalpha_invsrcalpha() {
    let Some(mut r) = gpu() else { return };
    r.clear(1, 0xFF00_00FF, 1.0, 0);
    // ALPHABLENDENABLE, SRCBLEND = SRCALPHA, DESTBLEND = INVSRCALPHA.
    let k = key(XYZRHW | DIFFUSE, 0, &[(27, 1), (19, 5), (20, 6)], &[]);
    r.draw(draw(k, 0x80FF_0000, None, 0));
    r.present(true);
    let p = pixel(&mut r, 32, 32);
    assert!(near(p, [0x80, 0x00, 0x7F, 0xFF], 2), "{p:x?}");
}

#[test]
fn alpha_test_greater_discards() {
    let Some(mut r) = gpu() else { return };
    r.create_texture(
        2,
        TexDesc {
            width: 1,
            height: 1,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    r.upload(
        2,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        },
        4,
        &0x40FF_FFFFu32.to_le_bytes(),
    );
    r.clear(1, 0xFF00_FF00, 1.0, 0);
    // ALPHATESTENABLE, ALPHAFUNC = GREATER; reference 0x80.
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[(15, 1), (25, 5)], &[]);
    r.draw(draw(k, 0xFFFF_FFFF, Some(2), 0x80));
    r.present(true);
    assert_eq!(pixel(&mut r, 32, 32), [0x00, 0xFF, 0x00, 0xFF]);
}

#[test]
fn dxt1_texture_decodes() {
    let Some(mut r) = gpu() else { return };
    r.create_texture(
        3,
        TexDesc {
            width: 4,
            height: 4,
            levels: 1,
            format: D3DFMT_DXT1,
        },
    );
    // color0 = pure red (R5G6B5 0xF800) > color1 = blue; every index 0.
    r.upload(
        3,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        },
        8,
        &[0x00, 0xF8, 0x1F, 0x00, 0, 0, 0, 0],
    );
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 2)]); // COLOROP = SELECTARG1 (texture)
    r.draw(draw(k, 0xFFFF_FFFF, Some(3), 0));
    r.present(true);
    let p = pixel(&mut r, 32, 32);
    assert!(near(p, [0xFF, 0x00, 0x00, 0xFF], 2), "{p:x?}");
}

#[test]
fn generate_wgsl_is_deterministic_and_cached() {
    let a = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[]);
    let b = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 2)]);
    assert_eq!(generate_wgsl(&a), generate_wgsl(&a));
    assert_ne!(
        generate_wgsl(&a),
        generate_wgsl(&b),
        "COLOROP changes the shader"
    );
    let Some(mut r) = gpu() else { return };
    four_colour_texture(&mut r, 1);
    r.draw(draw(a.clone(), 0xFFFF_FFFF, Some(1), 0));
    r.draw(draw(a, 0xFFFF_FFFF, Some(1), 0));
    assert_eq!(r.pipeline_count(), 1, "same key, same pipeline");
    r.draw(draw(b, 0xFFFF_FFFF, Some(1), 0));
    assert_eq!(r.pipeline_count(), 2);
}

#[test]
fn what_one_run_drew_with_is_built_ahead_by_the_next_with_the_same_picture() {
    let dir = std::env::temp_dir().join(format!("rs3-pipelines-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("cache/pipelines.bin");
    let keys = [
        key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[]),
        key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 2)]),
        // Alpha: the vertices' half.
        key(XYZRHW | DIFFUSE | TEX1, 1, &[(27, 1), (19, 5), (20, 6)], &[(0, 4, 4)]),
        // Only the sampler differs from the first.
        key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 16, 2)]),
    ];
    let run = |wait: u64, any_driver: bool| {
        let mut r = gpu()?;
        if any_driver {
            r.build_ahead_on_any_driver();
        }
        r.remember_pipelines(file.clone());
        let before = d3d8::perf::built_ahead().0;
        r.present(false);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while d3d8::perf::built_ahead().0 < before + wait && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let ahead = d3d8::perf::built_ahead().0 - before;
        four_colour_texture(&mut r, 1);
        r.clear(1, 0xFF20_4060, 1.0, 0);
        let at_draws = d3d8::perf::snapshot().pipelines;
        // Each in a quarter of the picture of its own.
        for (i, k) in keys.iter().enumerate() {
            let mut d = draw(k.clone(), 0x80FF_C0FF, Some(1), 0);
            for v in d.vertices.chunks_mut(28) {
                for (axis, side) in [(0, i % 2), (1, i / 2)] {
                    let at = &mut v[4 * axis..4 * axis + 4];
                    let x = f32::from_le_bytes(at.try_into().unwrap()) / 2.0 + 32.0 * side as f32;
                    at.copy_from_slice(&x.to_le_bytes());
                }
            }
            r.draw(d);
        }
        r.present(true);
        let quarters = [
            // The texture's four colours times the vertices' (FF C0 FF), then without them.
            ((8, 8), [0xFF, 0xC0, 0xFF]),
            ((24, 24), [0x00, 0x00, 0xFF]),
            ((40, 8), [0xFF, 0xFF, 0xFF]),
            ((40, 24), [0x00, 0xFF, 0x00]),
            // Half over the background.
            ((8, 40), [0x90, 0x80, 0xB0]),
            ((24, 40), [0x90, 0x20, 0x30]),
            // The four colours mixed in the middle, as only a linear filter does.
            ((48, 48), [0x80, 0x60, 0x80]),
        ];
        for ((x, y), [red, green, blue]) in quarters {
            let p = pixel(&mut r, x, y);
            assert!(near(p, [red, green, blue, 0xFF], 4), "({x},{y}): {p:x?}");
        }
        let picture = r.read_back().expect("a picture").rgba;
        Some((ahead, d3d8::perf::snapshot().pipelines - at_draws, r.pipeline_count(), picture))
    };
    let Some(first) = run(0, true) else { return };
    assert_eq!((first.0, first.1, first.2), (0, 3, 3));
    let saved = std::fs::read(&file).expect("written when the renderer went");
    let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(then).unwrap();
    let second = run(3, true).unwrap();
    assert_eq!((second.0, second.1, second.2), (3, 0, 3), "built ahead, none at a draw");
    assert!(second.3 == first.3, "the picture changed");
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), then, "nothing new: not written again");
    // A broken file neither stops the start nor changes the picture, and is replaced.
    std::fs::write(&file, &saved[..saved.len() / 2]).unwrap();
    let third = run(0, true).unwrap();
    assert_eq!((third.0, third.1), (0, 3));
    assert!(third.3 == first.3);
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    // As the game asks for it, a software driver has no list: none is built ahead, none is kept.
    std::fs::remove_file(&file).unwrap();
    let fourth = run(0, false).unwrap();
    assert_eq!((fourth.0, fourth.1), (0, 3));
    assert!(fourth.3 == first.3);
    assert_eq!(file.exists(), !d3d8::gpu_in_use().expect("one draws").software);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_adapter_is_a_clean_error() {
    // It looks for what the machine has, which must not go on beside another test's device either.
    let _lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let err = WgpuRenderer::new_offscreen_on(64, 64, "none")
        .err()
        .expect("an error");
    assert!(err.contains("no GPU adapter"), "{err}");
}

/// D3D8 puts pixel centres on integer coordinates: a full-screen transformed quad samples
/// texel x at pixel x (point filtering), not texel x + 1.
#[test]
fn transformed_quad_keeps_d3d8_pixel_centres() {
    let Some(mut r) = gpu() else { return };
    r.create_texture(
        5,
        TexDesc {
            width: 64,
            height: 1,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    let row: Vec<u8> = (0..64u32)
        .flat_map(|x| (0xFF00_0000 | ((x * 4) << 16)).to_le_bytes())
        .collect();
    r.upload(
        5,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 64,
            h: 1,
        },
        256,
        &row,
    );
    let corners: [(f32, f32, f32, f32); 6] = [
        (-1.0, 1.0, 0.0, 0.0),
        (1.0, 1.0, 1.0, 0.0),
        (-1.0, -1.0, 0.0, 1.0),
        (1.0, 1.0, 1.0, 0.0),
        (1.0, -1.0, 1.0, 1.0),
        (-1.0, -1.0, 0.0, 1.0),
    ];
    let mut v = Vec::new();
    for (x, y, u, w) in corners {
        for f in [x, y, 0.5, u, w] {
            v.extend(f.to_le_bytes());
        }
    }
    const XYZ: u32 = 0x002;
    let k = key(XYZ | TEX1, 1, &[(137, 0)], &[(0, 1, 2)]); // LIGHTING off; SELECTARG1 texture
    let mut textures = [None; 8];
    textures[0] = Some(5);
    r.clear(3, 0xFF00_0000, 1.0, 0);
    r.draw(DrawCall {
        fvf: k.fvf,
        state: k,
        prim: 4,
        stride: 20,
        vertices: v,
        indices: None,
        cached: None,
        textures,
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
    });
    r.present(true);
    let got: Vec<u8> = (0..64).map(|x| pixel(&mut r, x, 10)[0]).collect();
    let want: Vec<u8> = (0..64u32).map(|x| (x * 4) as u8).collect();
    assert_eq!(got, want);
}

/// Draws a full-target quad of `fvf` vertices (`v` already packed) with stage 0 sampling the
/// four-colour texture under `tss` overrides and the stage-0 texture matrix `tm`.
#[allow(clippy::too_many_arguments)]
fn texgen_draw_on(
    r: &mut WgpuRenderer,
    cube: u8,
    fvf: u32,
    stride: u32,
    v: Vec<u8>,
    tss: &[(usize, usize, u32)],
    tm: [f32; 16],
) {
    let mut t = vec![(0, 1, 2)]; // COLOROP = SELECTARG1 (texture)
    t.extend_from_slice(tss);
    let k = key(fvf, 1, &[(137, 0)], &t).with_cube(cube); // LIGHTING off
    let mut textures = [None; 8];
    textures[0] = Some(1);
    let mut transforms = Transforms::default();
    transforms.texture[0] = tm;
    r.clear(3, 0xFF00_0000, 1.0, 0);
    r.draw(DrawCall {
        fvf: k.fvf,
        state: k,
        prim: 4,
        stride,
        vertices: v,
        indices: None,
        cached: None,
        textures,
        transforms,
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
    });
    r.present(true);
}

fn texgen_draw(
    r: &mut WgpuRenderer,
    fvf: u32,
    stride: u32,
    v: Vec<u8>,
    tss: &[(usize, usize, u32)],
    tm: [f32; 16],
) {
    texgen_draw_on(r, 0, fvf, stride, v, tss, tm);
}

/// The six face colours, in `D3DCUBEMAP_FACES` order (+X, -X, +Y, -Y, +Z, -Z).
const FACES: [u32; 6] = [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FF00, 0xFFFF_00FF, 0xFF00_FFFF];

/// Cube texture `id`, 4x4 with 3 levels, each face one colour of [`FACES`].
fn face_colour_cube(r: &mut WgpuRenderer, id: u32) {
    r.create_cube_texture(id, TexDesc { width: 4, height: 4, levels: 3, format: D3DFMT_A8R8G8B8 });
    for (f, c) in FACES.iter().enumerate() {
        for l in 0..3u32 {
            let e = 4 >> l;
            let rect = Rect { x: 0, y: 0, w: e, h: e };
            r.upload(id, face_level(f as u32, l), rect, 4 * e, &c.to_le_bytes().repeat((e * e) as usize));
        }
    }
}

fn rgba(argb: u32) -> [u8; 4] {
    let [b, g, r, a] = argb.to_le_bytes();
    [r, g, b, a]
}

/// A full-target quad at z 0.5 with a normal (all identity transforms): its camera-space
/// position doubles as a direction.
fn normal_quad(n: [f32; 3]) -> Vec<u8> {
    let mut v = Vec::new();
    for (x, y) in [(-1.0f32, 1.0f32), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        for f in [x, y, 0.5, n[0], n[1], n[2]] {
            v.extend(f.to_le_bytes());
        }
    }
    v
}

/// A cube texture is sampled by direction: each face shows up on its own axis.
#[test]
fn a_cube_texture_is_sampled_by_direction() {
    let Some(mut r) = gpu() else { return };
    face_colour_cube(&mut r, 1);
    const XYZ_NORMAL: u32 = 0x012;
    let v = normal_quad([0.0, 0.0, -1.0]);
    let tss = [(0, 11, 0x2_0000), (0, 24, 3)]; // camera-space position, COUNT3
    let id = Transforms::default().texture[0];
    texgen_draw_on(&mut r, 1, XYZ_NORMAL, 24, v.clone(), &tss, id);
    for (at, face, what) in [((60, 32), 0, "+X"), ((4, 32), 1, "-X"), ((32, 4), 2, "+Y"), ((32, 60), 3, "-Y"), ((32, 32), 4, "+Z")] {
        assert_eq!(pixel(&mut r, at.0, at.1), rgba(FACES[face]), "{what}");
    }
    // The reflection vector off a surface facing the camera points back at it: -Z.
    texgen_draw_on(&mut r, 1, XYZ_NORMAL, 24, v, &[(0, 11, 0x3_0000), (0, 24, 3)], id);
    assert_eq!(pixel(&mut r, 32, 32), rgba(FACES[5]), "-Z by reflection");
}

/// A 2D and a cube texture in one draw, and a cube that is gone (white, not a crash).
#[test]
fn a_cube_stage_mixes_with_a_2d_stage_and_survives_its_texture() {
    let Some(mut r) = gpu() else { return };
    solid_texture(&mut r, 1, 0xFF80_8080);
    face_colour_cube(&mut r, 2);
    let k = key(
        0x012,
        0b11,
        &[(137, 0)],
        &[(0, 1, 2), (1, 1, 4), (1, 2, 2), (1, 3, 1), (1, 11, 0x2_0000), (1, 24, 3)],
    )
    .with_cube(0b10);
    let shot = |r: &mut WgpuRenderer| {
        let mut call = draw(k.clone(), 0, None, 0);
        (call.vertices, call.stride) = (normal_quad([0.0, 0.0, -1.0]), 24);
        (call.textures[0], call.textures[1]) = (Some(1), Some(2));
        r.clear(3, 0xFF00_0000, 1.0, 0);
        r.draw(call);
        r.present(true);
        pixel(r, 32, 32)
    };
    assert_eq!(shot(&mut r), [128, 0, 128, 255], "grey times the +Z face");
    r.destroy(2);
    assert_eq!(shot(&mut r), [128, 128, 128, 255], "a missing cube is white");
}

/// Terrain-style texturing: coordinates generated from the camera-space position
/// (`D3DTSS_TCI_CAMERASPACEPOSITION`) through the stage's texture matrix (`COUNT2`).
#[test]
fn texture_coordinates_generated_from_camera_space_position() {
    let Some(mut r) = gpu() else { return };
    four_colour_texture(&mut r, 1);
    const XYZ: u32 = 0x002;
    let mut v = Vec::new();
    for (x, y) in [
        (-1.0f32, 1.0f32),
        (1.0, 1.0),
        (-1.0, -1.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
    ] {
        for f in [x, y, 0.5] {
            v.extend(f.to_le_bytes());
        }
    }
    // u = 0.5x + 0.5, v = -0.5y + 0.5 (D3D row vectors: (x, y, z, 1) * M).
    let tm = [
        0.5, 0.0, 0.0, 0.0, //
        0.0, -0.5, 0.0, 0.0, //
        0.0, 0.0, 0.0, 0.0, //
        0.5, 0.5, 0.0, 0.0,
    ];
    texgen_draw(&mut r, XYZ, 12, v, &[(0, 11, 0x2_0000), (0, 24, 2)], tm);
    assert_eq!(pixel(&mut r, 8, 8), [255, 255, 255, 255], "top left: white");
    assert_eq!(pixel(&mut r, 56, 8), [255, 0, 0, 255], "top right: red");
    assert_eq!(pixel(&mut r, 8, 56), [0, 255, 0, 255], "bottom left: green");
    assert_eq!(
        pixel(&mut r, 56, 56),
        [0, 0, 255, 255],
        "bottom right: blue"
    );
}

/// A 2D coordinate set through a `COUNT2` matrix: the input is (u, v, 1, 0), so the
/// translation sits in `_31`/`_32`.
#[test]
fn a_texture_matrix_moves_two_dimensional_coordinates() {
    let Some(mut r) = gpu() else { return };
    four_colour_texture(&mut r, 1);
    let (v, stride) = quad(0xFFFF_FFFF, true);
    let tm = [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.5, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    texgen_draw(
        &mut r,
        XYZRHW | DIFFUSE | TEX1,
        stride,
        v,
        &[(0, 24, 2)],
        tm,
    );
    assert_eq!(
        pixel(&mut r, 8, 8),
        [255, 0, 0, 255],
        "u shifted by half: red at top left"
    );
    assert_eq!(
        pixel(&mut r, 56, 8),
        [255, 255, 255, 255],
        "wrapped: white at top right"
    );
}

#[test]
fn overlay_is_accepted_without_a_window_and_never_read_back() {
    let Some(mut r) = gpu() else { return };
    r.clear(1, 0xFF00_00FF, 1.0, 0);
    let panel = d3d8::Image {
        w: 16,
        h: 8,
        rgba: vec![255; 16 * 8 * 4],
    };
    r.set_overlay(Some(&panel));
    r.present(true);
    assert!(
        near(pixel(&mut r, 1, 1), [0, 0, 255, 255], 2),
        "the game's image only"
    );
    r.set_overlay(Some(&panel));
    r.set_overlay(None);
    r.present(true);
}

/// The host's panels as the window shows them: each at its place, pixel for pixel and blended by
/// its alpha, the counter over the dev panel and neither moving the other.
#[test]
fn the_counter_and_the_dev_panel_are_shown_together_and_never_read_back() {
    let Some(mut r) = gpu() else { return };
    let panel = |w: u32, h: u32, px: [u8; 4]| d3d8::Image {
        w,
        h,
        rgba: px.repeat((w * h) as usize),
    };
    let at = |i: &d3d8::Image, x: u32, y: u32| -> [u8; 4] {
        let o = ((y * i.w + x) * 4) as usize;
        i.rgba[o..o + 4].try_into().unwrap()
    };
    let (blue, white, red) = ([0, 0, 255, 255], [255; 4], [255, 0, 0, 255]);
    r.clear(1, 0xFF00_00FF, 1.0, 0);
    // The dev panel, 32 wide, sits centred in the 64-pixel window: x 16 to 47.
    r.set_overlay(Some(&panel(32, 8, white)));
    r.set_counter(Some(&panel(20, 4, red)), 40, 6);
    let shown = r.shown_image().unwrap();
    for (x, y, want) in [
        (15, 1, blue),
        (16, 1, white),
        (47, 1, white),
        (48, 1, blue), // the dev panel's row
        (39, 6, white),
        (40, 6, red),
        (59, 9, red),
        (60, 9, blue),
        (59, 10, blue),
        (40, 5, white),
    ] {
        assert!(
            near(at(&shown, x, y), want, 2),
            "{x},{y}: {:?}",
            at(&shown, x, y)
        );
    }
    assert!(
        near(pixel(&mut r, 50, 7), blue, 2),
        "the game's image has no counter"
    );
    // A new text of the same size replaces the old one; half its alpha lets the image through.
    r.set_counter(Some(&panel(20, 4, [255, 0, 0, 128])), 40, 20);
    let shown = r.shown_image().unwrap();
    assert!(
        near(at(&shown, 45, 21), [128, 0, 127, 255], 3),
        "{:?}",
        at(&shown, 45, 21)
    );
    assert!(near(at(&shown, 55, 8), blue, 2), "gone from its old place");
    r.set_counter(None, 0, 0);
    let shown = r.shown_image().unwrap();
    assert!(
        near(at(&shown, 45, 21), blue, 2) && near(at(&shown, 20, 1), white, 2),
        "only the counter went"
    );
}

/// A panel past the window's edge loses what is outside; the rest stays pixel for pixel. (Every
/// pixel of these panels has its own colour, so a squashed one shows.)
#[test]
fn a_panel_past_the_edge_is_cut_and_not_squashed() {
    let Some(mut r) = gpu() else { return };
    let color = |x: u32, y: u32| [(x * 2) as u8, (y * 8) as u8, 200, 255];
    let panel = |w: u32, h: u32| d3d8::Image {
        w,
        h,
        rgba: (0..w * h).flat_map(|i| color(i % w, i / w)).collect(),
    };
    r.clear(1, 0xFF00_0000, 1.0, 0);
    // Outside altogether, to the right and below: not drawn.
    for (x, y) in [(64, 0), (0, 64), (500, 500)] {
        r.set_counter(Some(&panel(20, 8)), x, y);
        let shown = r.shown_image().unwrap();
        let black = |p: &[u8]| p[..3].iter().all(|&c| c < 3);
        assert!(
            shown.rgba.as_chunks::<4>().0.iter().all(|p| black(p)),
            "at {x},{y}"
        );
    }
    // Over the right and the lower edge; then the dev panel, wider than the window, from its left.
    let check = |r: &mut d3d8::WgpuRenderer, (x0, y0): (u32, u32), (w, h): (u32, u32)| {
        let shown = r.shown_image().unwrap();
        for (x, y) in (y0..64.min(y0 + h)).flat_map(|y| (x0..64.min(x0 + w)).map(move |x| (x, y))) {
            let o = ((y * 64 + x) * 4) as usize;
            let got: [u8; 4] = shown.rgba[o..o + 4].try_into().unwrap();
            assert!(near(got, color(x - x0, y - y0), 1), "{x},{y}: {got:?}");
        }
    };
    r.set_counter(Some(&panel(20, 8)), 53, 59);
    check(&mut r, (53, 59), (20, 8));
    r.set_counter(None, 0, 0);
    r.set_overlay(Some(&panel(100, 8)));
    check(&mut r, (0, 0), (100, 8));
}

#[test]
fn a_texture_can_be_rendered_into_and_then_sampled() {
    let Some(mut r) = gpu() else { return };
    // A 64x64 render-target texture: cleared red while it is the target.
    r.create_texture(
        9,
        TexDesc {
            width: 64,
            height: 64,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    r.set_target(Some((9, 0)));
    r.clear(1, 0xFFFF_0000, 1.0, 0);
    r.set_target(None);
    // The back buffer: black, then a quad textured with what was rendered.
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 4)]); // COLOROP = MODULATE
    r.draw(draw(k, 0xFFFF_FFFF, Some(9), 0));
    r.present(true);
    let p = pixel(&mut r, 32, 32);
    assert!(
        near(p, [0xFF, 0x00, 0x00, 0xFF], 2),
        "the rendered texture shows: {p:x?}"
    );
}

/// A render-target texture keeps the alpha of the colour it was cleared to (the game clears
/// its shadow silhouette targets to 0x00000000 and reads the alpha as coverage), unlike the
/// X8R8G8B8 back buffer.
#[test]
fn a_render_target_clear_keeps_its_alpha() {
    let Some(mut r) = gpu() else { return };
    r.create_texture(
        9,
        TexDesc {
            width: 64,
            height: 64,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    r.set_target(Some((9, 0)));
    r.clear(1, 0x0000_0000, 1.0, 0);
    r.set_target(None);
    r.clear(1, 0xFF00_0000, 1.0, 0);
    // The texture's alpha, replicated into the colour (COLORARG1 = TEXTURE | ALPHAREPLICATE).
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 2), (0, 2, 0x22)]);
    r.draw(draw(k, 0xFFFF_FFFF, Some(9), 0));
    r.present(true);
    let p = pixel(&mut r, 32, 32);
    assert!(
        near(p, [0, 0, 0, 0xFF], 2),
        "cleared alpha 0 reads as 0: {p:x?}"
    );
}

/// Six XYZRHW|DIFFUSE vertices: a quad over x0..x1 of the 64x64 target.
fn strip(color: u32, x0: f32, x1: f32) -> Vec<u8> {
    let mut v = Vec::new();
    for (x, y) in [
        (x0, 0.0),
        (x1, 0.0),
        (x0, 64.0),
        (x1, 0.0),
        (x1, 64.0),
        (x0, 64.0),
    ] {
        for f in [x, y, 0.5f32, 1.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend(color.to_le_bytes());
    }
    v
}

#[test]
fn cached_geometry_draws_and_a_later_write_does_not_reach_an_earlier_draw() {
    let Some(mut r) = gpu() else { return };
    assert!(r.caches_geometry());
    let state = key(XYZRHW | DIFFUSE, 0, &[], &[]);
    // Vertices 0..6: a red quad; 6..12: a green quad. Indices 0..6.
    r.cache_buffer(1, 12 * 20, false);
    r.cache_write(1, 0, &strip(0xFFFF_0000, 0.0, 64.0));
    r.cache_write(1, 6 * 20, &strip(0xFF00_FF00, 0.0, 64.0));
    let idx: Vec<u8> = (0u16..6).flat_map(|i| i.to_le_bytes()).collect();
    r.cache_buffer(2, 12, true);
    r.cache_write(2, 0, &idx);
    let mut call = draw(state, 0, None, 0);
    call.vertices.clear();
    call.cached = Some(Cached {
        vertices: 1,
        indices: 2,
        first_index: 0,
        index_count: 6,
        base_vertex: 6,
        index32: false,
        vertex_bytes: 6 * 20..12 * 20,
        index_bytes: 0..12,
    });
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(call.clone());
    // Before the frame is submitted, vertices 6..12 become a blue quad over the left half and
    // are drawn again: the first draw must still show green on the right.
    r.cache_write(1, 6 * 20, &strip(0xFF00_00FF, 0.0, 32.0));
    r.draw(call.clone());
    r.present(false);
    assert!(
        near(pixel(&mut r, 10, 32), [0, 0, 255, 255], 2),
        "left half blue"
    );
    assert!(
        near(pixel(&mut r, 54, 32), [0, 255, 0, 255], 2),
        "right half still green"
    );
}

/// Vertices 0..6 green over the whole target, indices 0..6: cached buffers 1 and 2, and a draw
/// of them.
fn cached_quad(r: &mut WgpuRenderer, state: StateKey) -> DrawCall {
    r.cache_buffer(1, 6 * 20, false);
    r.cache_write(1, 0, &strip(0xFF00_FF00, 0.0, 64.0));
    let idx: Vec<u8> = (0u16..6).flat_map(|i| i.to_le_bytes()).collect();
    r.cache_buffer(2, 12, true);
    r.cache_write(2, 0, &idx);
    let mut call = draw(state, 0, None, 0);
    call.vertices.clear();
    call.cached = Some(Cached {
        vertices: 1,
        indices: 2,
        first_index: 0,
        index_count: 6,
        base_vertex: 0,
        index32: false,
        vertex_bytes: 0..6 * 20,
        index_bytes: 0..12,
    });
    call
}

#[test]
fn drawing_into_a_render_target_continues_after_a_mid_frame_flush() {
    let Some(mut r) = gpu() else { return };
    r.create_texture(
        9,
        TexDesc {
            width: 64,
            height: 64,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    let state = key(XYZRHW | DIFFUSE, 0, &[], &[]);
    let call = cached_quad(&mut r, state);
    r.set_target(Some((9, 0)));
    r.clear(3, 0xFF00_0000, 1.0, 0);
    r.draw(call.clone());
    // Overwriting what the pending draw reads flushes it; the target stays the texture.
    r.cache_write(1, 0, &strip(0xFFFF_0000, 0.0, 32.0));
    r.draw(call.clone());
    r.set_target(None);
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let k = key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 1, 4)]);
    r.draw(draw(k, 0xFFFF_FFFF, Some(9), 0));
    r.present(true);
    assert!(
        near(pixel(&mut r, 10, 32), [255, 0, 0, 255], 2),
        "second draw reached the target"
    );
    assert!(
        near(pixel(&mut r, 54, 32), [0, 255, 0, 255], 2),
        "first draw kept"
    );
}

#[test]
fn cached_draws_honour_first_index_and_base_vertex_together() {
    let Some(mut r) = gpu() else { return };
    let state = key(XYZRHW | DIFFUSE, 0, &[], &[]);
    // Vertices 0..6 red (whole target), 6..12 green over the left half. Indices: 0..6 twice.
    r.cache_buffer(1, 12 * 20, false);
    r.cache_write(1, 0, &strip(0xFFFF_0000, 0.0, 64.0));
    r.cache_write(1, 6 * 20, &strip(0xFF00_FF00, 0.0, 32.0));
    let idx: Vec<u8> = (0u16..6)
        .chain(0u16..6)
        .flat_map(|i| i.to_le_bytes())
        .collect();
    r.cache_buffer(2, 24, true);
    r.cache_write(2, 0, &idx);
    let mut call = draw(state, 0, None, 0);
    call.vertices.clear();
    let c = |first_index, base_vertex| Cached {
        vertices: 1,
        indices: 2,
        first_index,
        index_count: 6,
        base_vertex,
        index32: false,
        vertex_bytes: 0..12 * 20,
        index_bytes: 0..24,
    };
    r.clear(1, 0xFF00_0000, 1.0, 0);
    call.cached = Some(c(0, 0));
    r.draw(call.clone());
    call.cached = Some(c(6, 6));
    r.draw(call.clone());
    r.present(false);
    assert!(
        near(pixel(&mut r, 10, 32), [0, 255, 0, 255], 2),
        "second draw: indices 6..12 + 6"
    );
    assert!(
        near(pixel(&mut r, 54, 32), [255, 0, 0, 255], 2),
        "first draw"
    );
}

/// Draws a full-target quad of position+normal vertices (no colours, no texture) with fixed
/// function lighting on, and returns the colour at its centre.
fn lit_centre(lighting: Lighting, rs: &[(usize, u32)]) -> [u8; 4] {
    let Some(mut r) = gpu() else { return [0; 4] };
    const XYZ_NORMAL: u32 = 0x002 | 0x010;
    let mut v = Vec::new();
    for (x, y) in [
        (-1.0f32, 1.0f32),
        (1.0, 1.0),
        (-1.0, -1.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, -1.0),
    ] {
        for f in [x, y, 0.5, 0.0, 0.0, -1.0] {
            v.extend(f.to_le_bytes());
        }
    }
    let mut states = vec![(137, 1), (141, 0)]; // LIGHTING on, material colours
    states.extend_from_slice(rs);
    let k = key(XYZ_NORMAL, 0, &states, &[]).with_lights(lighting.lights.iter().map(|l| l.kind));
    r.clear(3, 0xFF00_0000, 1.0, 0);
    r.draw(DrawCall {
        fvf: k.fvf,
        state: k,
        prim: 4,
        stride: 24,
        vertices: v,
        indices: None,
        cached: None,
        textures: [None; 8],
        transforms: Transforms::default(),
        lighting,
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
    });
    r.present(true);
    pixel(&mut r, 32, 32)
}

fn white_material() -> Material {
    Material {
        diffuse: [1.0; 4],
        ambient: [1.0; 4],
        ..Material::default()
    }
}

/// A light with a grey diffuse colour, no attenuation (`a0 = 1`).
fn grey_light(kind: u32, level: f32) -> Light {
    Light {
        kind,
        diffuse: [level, level, level, 1.0],
        attenuation: [1.0, 0.0, 0.0],
        range: 1000.0,
        ..Light::default()
    }
}

/// With `LIGHTING` on, a vertex without a colour is lit: global ambient plus the lights,
/// scaled by the material (it is not left white).
#[test]
fn directional_light_and_ambient_light_a_vertex_without_colour() {
    let lighting = Lighting {
        ambient: [0.25, 0.0, 0.0, 1.0],
        material: white_material(),
        lights: vec![Light {
            direction: [0.0, 0.0, 1.0], // shines away from the camera, onto the quad's front
            ..grey_light(3, 0.5)
        }],
    };
    let p = lit_centre(lighting, &[]);
    assert!(near(p, [191, 128, 128, 255], 3), "{p:?}");
}

/// A material colour whose source is a vertex colour the vertex does not have falls back to
/// the material (D3D's rule; the game draws position+normal vertices with `COLORVERTEX` on and
/// its emissive source set to COLOR1). It must not become white: that burned lit characters
/// (helmets) out to flat white.
#[test]
fn a_missing_vertex_colour_falls_back_to_the_material() {
    // Emissive from COLOR1, which the vertex lacks: the material's emissive (black) applies.
    let dark = Lighting {
        material: white_material(),
        ..Lighting::default()
    };
    let p = lit_centre(dark, &[(141, 1), (148, 1)]);
    assert!(near(p, [0, 0, 0, 255], 2), "emissive: {p:?}");
    // Diffuse from COLOR1 (the default), also missing: the material's grey 0.5 is lit by a
    // light of 1.0.
    let grey = Lighting {
        material: Material {
            diffuse: [0.5, 0.5, 0.5, 1.0],
            ..Material::default()
        },
        lights: vec![Light {
            direction: [0.0, 0.0, 1.0],
            ..grey_light(3, 1.0)
        }],
        ..Lighting::default()
    };
    let p = lit_centre(grey, &[(141, 1)]);
    assert!(near(p, [128, 128, 128, 255], 3), "diffuse: {p:?}");
}

#[test]
fn a_light_behind_the_surface_adds_nothing() {
    let lighting = Lighting {
        ambient: [0.25, 0.0, 0.0, 1.0],
        material: white_material(),
        lights: vec![Light {
            direction: [0.0, 0.0, -1.0],
            ..grey_light(3, 0.5)
        }],
    };
    let p = lit_centre(lighting, &[]);
    assert!(near(p, [64, 0, 0, 255], 3), "{p:?}");
}

/// A point light in front, 2 units before the quad's plane (z 0.5): lighting is per vertex, so
/// the centre is the corners' value: distance d = sqrt(2 + 2.5^2), N.L = 2.5 / d, and
/// attenuation `1 / (a1 d)`.
#[test]
fn point_light_attenuates_with_distance() {
    let d = (2.0f32 + 2.5 * 2.5).sqrt();
    for a1 in [0.4f32, 0.8] {
        let want = (255.0 * 0.5 * (2.5 / d) / (a1 * d)).round() as u8;
        let lighting = Lighting {
            ambient: [0.0, 0.0, 0.0, 1.0],
            material: white_material(),
            lights: vec![Light {
                position: [0.0, 0.0, -2.0],
                attenuation: [0.0, a1, 0.0],
                ..grey_light(1, 0.5)
            }],
        };
        let p = lit_centre(lighting, &[]);
        assert!(near(p, [want, want, want, 255], 4), "a1 {a1}: {p:?}");
    }
}

/// A spot light only reaches inside its outer cone.
#[test]
fn spot_light_cone() {
    let spot = |dir: [f32; 3]| Lighting {
        ambient: [0.0, 0.0, 0.0, 1.0],
        material: white_material(),
        lights: vec![Light {
            position: [0.0, 0.0, -2.0],
            direction: dir,
            theta: 1.2,
            phi: 1.6,
            falloff: 1.0,
            attenuation: [1.0, 0.0, 0.0],
            ..grey_light(2, 0.5)
        }],
    };
    let on = lit_centre(spot([0.0, 0.0, 1.0]), &[]);
    // Corners are 0.515 rad off the axis, inside the inner cone (0.6): N.L = 2.5 / d, no falloff.
    let want = (255.0 * 0.5 * 2.5 / (2.0f32 + 6.25).sqrt()).round() as u8;
    assert!(near(on, [want, want, want, 255], 3), "inside: {on:?}");
    let off = lit_centre(spot([1.0, 0.0, 0.0]), &[]);
    assert!(near(off, [0, 0, 0, 255], 3), "outside: {off:?}");
}

/// `D3DTSS_COLORARG0` (the LERP factor) defaults to CURRENT, as the game relies on for its
/// shadow composite pass: it never sets the argument. Stage 0 makes CURRENT grey 0.5 from
/// TFACTOR while the vertex diffuse is black; LERP(cur, white, cur) is 0.5 * 2 - 0.25 = 0.75,
/// where a factor taken from the (black) diffuse would leave 0.5.
#[test]
fn lerp_factor_defaults_to_current() {
    let Some(mut r) = gpu() else { return };
    r.clear(1, 0xFF00_0000, 1.0, 0);
    let k = key(
        XYZRHW | DIFFUSE,
        0,
        &[],
        &[(0, 1, 2), (0, 2, 3), (1, 1, 26), (1, 2, 2), (1, 3, 1)],
    );
    let mut call = draw(k, 0xFF00_0000, None, 0);
    call.tfactor = 0xFF80_8080;
    r.draw(call.clone());
    r.present(true);
    let p = pixel(&mut r, 32, 32);
    assert!(near(p, [191, 191, 191, 255], 2), "{p:?}");
}

/// A 1x1 A8R8G8B8 texture of one colour (0xAARRGGBB).
fn solid_texture(r: &mut WgpuRenderer, id: u32, argb: u32) {
    r.create_texture(
        id,
        TexDesc {
            width: 1,
            height: 1,
            levels: 1,
            format: D3DFMT_A8R8G8B8,
        },
    );
    r.upload(
        id,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        },
        4,
        &argb.to_le_bytes(),
    );
}

// `BLEND_PS`: our own synthetic ps.1.4 shader, shared with the unit test in `gpu/shader.rs`.
include!("data/blend_ps.rs");

/// With a pixel shader bound and every fixed-function stage disabled, as Direct3D requires, the
/// blended layers must come out of the shader, not the bare vertex colour.
///
/// By hand, with the weights r, g, b = 51, 102, 153 of 255 = 0.2, 0.4, 0.6 and the vertex colour
/// 0x80, 0x60, 0xC0 = 0.502, 0.376, 0.753:
/// - red:   layer A 1.0 * 0.4 + tint 0.25 * 0.2 = 0.45; * 0.502 * 2 = 0.452, which is 115
/// - green: layer B 1.0 * 0.6 + tint 0.5 * 0.2 = 0.70; * 0.376 * 2 = 0.527, which is 134
/// - blue:  tint 1.0 * 0.2 = 0.20; * 0.753 * 2 = 0.301, which is 77
/// - alpha: 0.6 + 0.4 + 0.2 = 1.2; * 1.0 * 2 = 2.4, clamped to 255
#[test]
fn a_pixel_shader_blends_weighted_layers() {
    let Some(mut r) = gpu() else { return };
    solid_texture(&mut r, 1, 0xFFFF_0000); // layer A: red
    solid_texture(&mut r, 2, 0xFF00_FF00); // layer B: green
    solid_texture(&mut r, 3, 0xFF33_6699); // weights: 0.2, 0.4, 0.6
    let tss: Vec<(usize, usize, u32)> = (0..3)
        .flat_map(|s| [(s, 1, 1), (s, 4, 1)]) // COLOROP, ALPHAOP = DISABLE
        .collect();
    let k = key(XYZRHW | DIFFUSE | TEX1, 0b111, &[(137, 0)], &tss)
        .with_ps(Some(BLEND_PS.to_vec().into()));
    let mut call = draw(k, 0xFF80_60C0, Some(1), 0);
    call.textures[..3].copy_from_slice(&[Some(1), Some(2), Some(3)]);
    r.clear(3, 0xFF00_0000, 1.0, 0);
    r.draw(call.clone());
    r.present(true);
    let got = pixel(&mut r, 32, 32);
    assert!(near(got, [115, 134, 77, 255], 3), "{got:?}");
}

/// A movie writes a frame into the back buffer on every Present with no draw in between, so
/// nothing else submits work: the pending upload staging memory must still be released.
#[test]
fn back_buffer_writes_without_draws_do_not_grow_gpu_memory() {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
        return;
    }
    let _lock = GPU_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut r = match WgpuRenderer::new_offscreen(640, 480) {
        Ok(r) => r,
        Err(e) if e.contains("no GPU adapter") => return,
        Err(e) => panic!("{e}"),
    };
    let frame = vec![0x7Fu8; 640 * 480 * 4];
    let rect = Rect {
        x: 0,
        y: 0,
        w: 640,
        h: 480,
    };
    r.write_back_buffer(D3DFMT_A8R8G8B8, rect, 640 * 4, &frame);
    r.present(false);
    let Some(before) = r.allocated_bytes() else {
        eprintln!("skipping the check: this backend reports no allocator size");
        return;
    };
    for _ in 0..600 {
        r.write_back_buffer(D3DFMT_A8R8G8B8, rect, 640 * 4, &frame);
        r.present(false);
    }
    let grown = r.allocated_bytes().unwrap().saturating_sub(before);
    assert!(grown < 64 << 20, "GPU memory grew by {} MiB", grown >> 20);
}

#[test]
fn a_partial_back_buffer_write_lands_at_its_position_and_keeps_the_rest() {
    let Some(mut r) = gpu() else { return };
    // The frame so far: solid blue (D3DCLEAR_TARGET).
    r.clear(1, 0xFF00_00FF, 1.0, 0);
    // A 3x2 block at (10, 20): X8R8G8B8 pixels, bytes are B, G, R, X.
    let px: [u8; 4] = [0x10, 0x80, 0xF0, 0xFF]; // R=0xF0 G=0x80 B=0x10
    let bytes: Vec<u8> = (0..6).flat_map(|_| px).collect();
    r.write_back_buffer(
        22,
        Rect {
            x: 10,
            y: 20,
            w: 3,
            h: 2,
        },
        12,
        &bytes,
    );
    let img = r.read_back().unwrap();
    let at = |x: u32, y: u32| {
        let i = ((y * img.w + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    };
    for (x, y) in [(10, 20), (12, 20), (10, 21), (12, 21)] {
        assert_eq!(at(x, y), [0xF0, 0x80, 0x10], "inside at ({x},{y})");
    }
    for (x, y) in [(9, 20), (13, 20), (10, 19), (10, 22), (0, 0), (63, 63)] {
        assert_eq!(at(x, y), [0, 0, 0xFF], "outside at ({x},{y})");
    }
}

/// Sets the picture grade for one test and puts it back (tests share the process, and the GPU
/// lock keeps them one at a time).
struct Grade;
impl Grade {
    fn set(brightness: u32, contrast: u32, saturation: u32) -> Self {
        d3d8::tuning::set_grade(d3d8::tuning::Grade {
            brightness,
            contrast,
            saturation,
        });
        Grade
    }
}
impl Drop for Grade {
    fn drop(&mut self) {
        d3d8::tuning::set_grade(d3d8::tuning::Grade::default());
    }
}

fn shown(r: &mut WgpuRenderer, color: u32) -> [u8; 4] {
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(draw(key(XYZRHW | DIFFUSE, 0, &[], &[]), color, None, 0));
    r.present(true);
    let img = r.shown_image().expect("the shown image");
    let i = ((32 * img.w + 32) * 4) as usize;
    [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
}

// One test, one device: this binary already makes a device per test, and the GPU driver stops
// handing out devices (`Parent device is lost`) after about 27 of them in one process.
#[test]
fn the_present_pass_grades_the_shown_image_and_anisotropy_draws() {
    let Some(mut r) = gpu() else { return };
    // Neutral by default.
    {
        let _g = Grade::set(100, 100, 100);
        assert_eq!(shown(&mut r, 0xFF33_6699), [0x33, 0x66, 0x99, 0xFF]);
    }
    {
        let _g = Grade::set(150, 100, 100);
        assert!(near(shown(&mut r, 0xFF40_4040), [0x60, 0x60, 0x60, 0xFF], 2));
    }
    {
        // Contrast pivots on mid grey: dark gets darker, light lighter.
        let _g = Grade::set(100, 200, 100);
        assert!(near(shown(&mut r, 0xFF40_4040), [0, 0, 0, 0xFF], 2));
        assert!(near(shown(&mut r, 0xFFC0_C0C0), [0xFF, 0xFF, 0xFF, 0xFF], 2));
        assert!(near(shown(&mut r, 0xFF80_8080), [0x7F, 0x7F, 0x7F, 0xFF], 2));
    }
    {
        // Saturation 0 is the luma grey of pure red (0.2126 * 255 = 54).
        let _g = Grade::set(100, 100, 0);
        assert!(near(shown(&mut r, 0xFFFF_0000), [54, 54, 54, 0xFF], 2));
    }
    {
        let _g = Grade::set(100, 100, 200);
        let got = shown(&mut r, 0xFF80_6040);
        assert!(got[0] > 0x80 && got[2] < 0x40, "{got:?}");
    }
    // The reference order is brightness, then contrast, then saturation (reversed order lands
    // far enough away that the tolerance tells them apart).
    {
        let _g = Grade::set(120, 150, 145);
        let px = 0xFFC0_6030u32;
        let rgb = [0xC0 as f32 / 255.0, 0x60 as f32 / 255.0, 0x30 as f32 / 255.0];
        let want = d3d8::tuning::Grade { brightness: 120, contrast: 150, saturation: 145 }
            .apply(rgb)
            .map(|v| (v * 255.0).round() as u8);
        // Worked by hand from the reference formula (brightness, contrast, saturation): the
        // reversed order gives about (255, 83, 0), so this pins the order itself.
        assert!(near([want[0], want[1], want[2], 0xFF], [255, 95, 0, 0xFF], 1), "{want:?}");
        let got = shown(&mut r, px);
        assert!(near(got, [255, 95, 0, 0xFF], 2), "{got:?}");
        assert!(near(got, [want[0], want[1], want[2], 0xFF], 2), "{got:?} vs {want:?}");
    }
    // A mid-tone that clamps nowhere: (144,120,104) at 110/110/120, by hand:
    // brightness .6212 .5176 .4486; contrast .6333 .5194 .4435; luma .5381; saturation
    // .6523 .5157 .4246, which is (166, 131, 108).
    {
        let _g = Grade::set(110, 110, 120);
        let got = shown(&mut r, 0xFF90_7868);
        assert!(near(got, [166, 131, 108, 0xFF], 2), "{got:?}");
    }
    // The game's gamma ramp (inverts every channel) changes the shown image and not the back
    // buffer: screenshots (`read_back`) are the game's own image.
    {
        let _g = Grade::set(100, 100, 100);
        let mut ramp = Box::new([0u16; 768]);
        for (i, v) in ramp.iter_mut().enumerate() {
            *v = 65535 - ((i % 256) as u16) * 257;
        }
        r.set_gamma_ramp(Some(ramp));
        assert!(near(shown(&mut r, 0xFFFF_2040), [0x00, 0xDF, 0xBF, 0xFF], 1));
        assert_eq!(pixel(&mut r, 32, 32), [0xFF, 0x20, 0x40, 0xFF]);
        r.set_gamma_ramp(None);
        assert_eq!(shown(&mut r, 0xFFFF_2040), [0xFF, 0x20, 0x40, 0xFF]);
    }
    // A forced anisotropy level makes real samplers: with all-linear filters wgpu validates
    // `anisotropy_clamp`, and the draw must still land.
    d3d8::tuning::set_anisotropy(16);
    four_colour_texture(&mut r, 1);
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(draw(
        key(XYZRHW | DIFFUSE | TEX1, 1, &[], &[(0, 16, 2), (0, 17, 2), (0, 18, 2)]),
        0xFFFF_FFFF,
        Some(1),
        0,
    ));
    r.present(true);
    let p = pixel(&mut r, 5, 5);
    d3d8::tuning::set_anisotropy(0);
    assert_eq!(p[3], 0xFF);
    assert_ne!(p[..3], [0, 0, 0], "the textured quad drew");
}

#[test]
fn pipelines_and_texture_uploads_are_counted() {
    let Some(mut r) = gpu() else { return };
    let before = d3d8::perf::snapshot();
    four_colour_texture(&mut r, 7);
    r.clear(1, 0xFF00_0000, 1.0, 0);
    r.draw(draw(key(XYZRHW | DIFFUSE, 0, &[], &[]), 0xFF33_6699, None, 0));
    r.present(true);
    let d = d3d8::perf::snapshot().since(&before);
    // Other tests in this binary hold the GPU lock one at a time, but the counters are
    // process-wide: at least what this test did.
    assert!(d.tex_creates >= 1, "{d:?}");
    assert!(d.tex_uploads >= 1 && d.tex_bytes >= 16, "{d:?}");
    assert!(d.pipelines >= 1 && d.pipeline_ns > 0, "{d:?}");
}
