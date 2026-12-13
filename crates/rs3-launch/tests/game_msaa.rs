//! MSAA in a real mission (`msaa` in `settings.toml`):
//! vanilla Training > Room Clearing 1 at 1920x1080 with `msaa = 0` and `msaa = 4`. With 4 the
//! renderer takes at least 2x on a test machine GPU, the scene is the same picture (mean brightness
//! within 5%), and night vision (render-to-texture with its own depth) is not lost. GPU- and
//! game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

/// The game's `name` with each `key=` line's value replaced, windowed.
fn edited(game: &Path, name: &str, set: &[(&str, &str)]) -> String {
    let text = std::fs::read(game.join("system").join(name)).unwrap();
    String::from_utf8_lossy(&text)
        .lines()
        .map(|l| {
            let found = set.iter().find(|(k, _)| l.split_once('=').is_some_and(|(lk, _)| lk == *k));
            match found {
                Some((k, v)) => format!("{k}={v}"),
                None => l.replace("StartupFullscreen=True", "StartupFullscreen=False"),
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn seed_overlay(game: &Path, overlay: &Path) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("R6ScreenSizeX", "1920"), ("R6ScreenSizeY", "1080")]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

fn mean(img: &d3d8::Image) -> f64 {
    let sum: u64 = img.rgba.chunks(4).map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum();
    sum as f64 / (img.rgba.len() / 4 * 3) as f64
}

/// One run: (taken samples, scene shot mean, night-vision shot mean).
fn run(msaa: u8) -> (u32, f64, f64) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/msaa-{msaa}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/msaa_mission.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.msaa = msaa;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let shot = |name: &str| {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        let img = &out.screenshots.iter().find(|(f, _)| *f == frame).expect("the shot").1;
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
        mean(img)
    };
    (d3d8::tuning::msaa_taken(), shot("scene"), shot("nv"))
}

#[test]
fn msaa_keeps_the_scene_and_night_vision() {
    if skip() {
        return;
    }
    let (off_taken, off_scene, off_nv) = run(0);
    assert_eq!(off_taken, 1);
    let (taken, scene, nv) = run(4);
    eprintln!("msaa 0: scene {off_scene:.1} nv {off_nv:.1}; msaa {taken}x: scene {scene:.1} nv {nv:.1}");
    assert!(taken >= 2, "the box GPU multisamples");
    assert!((scene - off_scene).abs() <= off_scene * 0.05, "the same scene");
    assert!(nv >= off_nv * 0.8, "night vision is not lost");
}
