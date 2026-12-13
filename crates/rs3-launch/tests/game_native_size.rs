//! `render_size = native`: with a 2560x1440 host and the game's own
//! 640x480 windowed ini, the game renders at 2560x1440; with `game` it keeps its own size.
//! GPU- and game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::settings::RenderSize;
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

fn shot_size(native: bool) -> (u32, u32) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/native-size-{native}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/native_size.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(2560, 1440);
    cfg.desktop = Some((2560, 1440));
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.render_size = if native { RenderSize::Native } else { RenderSize::Game };
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let img = &out.screenshots.last().expect("the shot").1;
    (img.w, img.h)
}

#[test]
fn native_renders_at_the_host_size() {
    if skip() {
        return;
    }
    assert_eq!(shot_size(true), (2560, 1440));
    assert_ne!(shot_size(false), (2560, 1440), "the game's own size otherwise");
}
