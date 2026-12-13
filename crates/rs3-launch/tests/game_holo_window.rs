//! Where the pack's Eotech 2018 ring sits against the sight's window, aimed down the sights, at
//! several settings: the `fov` setting and `center_optics` on and off.
//!
//! Our Island_Night plan (the MP5SD5 with the Eotech 2018 in the kit) at 1920x1080 under
//! the overhaul profile, hip then aimed (right mouse). Each variant saves its shots under
//! `.run/tests/holo-window-<variant>-<pid>/` and prints the ring's centre (the saturated red near the
//! screen) in pixels. Needs the game, the layers (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`) and
//! our overlay seed (`RS3_HOLO_SEED`: its `Save` and `system`). Game-gated, GPU.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

fn red(p: &[u8]) -> bool {
    p[0] > 150 && u16::from(p[0]) > 2 * u16::from(p[1]) && u16::from(p[0]) > 2 * u16::from(p[2])
}

/// The bounding box centre of the red pixels in the middle 60% of the frame, if any.
fn ring_centre(img: &d3d8::Image) -> Option<(f32, f32, u32)> {
    let (mut x0, mut x1, mut y0, mut y1, mut n) = (u32::MAX, 0, u32::MAX, 0, 0);
    for y in img.h / 5..img.h * 4 / 5 {
        for x in img.w / 5..img.w * 4 / 5 {
            if red(&img.rgba[((y * img.w + x) * 4) as usize..][..4]) {
                (x0, x1, y0, y1, n) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y), n + 1);
            }
        }
    }
    (n > 20).then(|| ((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0, n))
}

fn run(name: &str, fov: u32, center_optics: bool, nv: bool, game: &Path, data: &Path, seed: &Path) {
    let profile_name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(data, &profile_name).expect("the launch profile");
    let base = root().join(format!(".run/tests/holo-window-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let overlay = base.join("overlay");
    copy_dir(&seed.join("Save"), &overlay.join("Save"));
    copy_dir(&seed.join("system"), &overlay.join("system"));
    // Night vision on (key 5, ToggleNightVision in the stock keys) before the hip shot.
    let text = include_str!("scripts/holo_window.txt").replace(
        "2700 shot hip",
        if nv { "2640 key 0x35 down\n2644 key 0x35 up\n2700 shot hip" } else { "2700 shot hip" },
    );
    let script = Script::parse(&text).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.layers = profile.resolve_layers(data).expect("its layers");
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(1920, 1080);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.settings.widescreen_reticle = true;
    cfg.settings.center_optics = center_optics;
    cfg.settings.fov = fov;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    for (f, n) in &script.shots {
        let Some((_, img)) = out.screenshots.iter().find(|(g, _)| g == f) else { continue };
        rs3_launch::save_png(&base.join(format!("{n}.png")), img).unwrap();
        eprintln!("[{name}] {n}: ring centre {:?} of {}x{}", ring_centre(img), img.w, img.h);
    }
}

#[test]
fn holo_ring_against_the_window_at_several_settings() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
    {
        return;
    }
    let (Some(data), Some(seed)) = (
        std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from),
        std::env::var_os("RS3_HOLO_SEED").map(PathBuf::from),
    ) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR and RS3_HOLO_SEED are not both set");
        return;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let only = std::env::var("RS3_HOLO_VARIANT").ok();
    for (name, fov, co, nv) in [
        ("fov106-co", 106, true, false),
        ("fov0-co", 0, true, false),
        ("fov106-noco", 106, false, false),
        ("fov106-co-nv", 106, true, true),
    ] {
        if only.as_deref().is_none_or(|o| o == name) {
            run(name, fov, co, nv, &game, &data, &seed);
        }
    }
}
