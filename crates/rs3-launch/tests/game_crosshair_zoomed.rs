//! `hide_crosshair_zoomed` in a real mission: vanilla Training > Room Clearing 1, zoomed with
//! `console Zoom`, in modes 0, 1 and 2.
//! Mode 0 is stock: the hip reticle draws over the optic and nothing is collapsed. Mode 1 drops
//! the centre dot and keeps the ticks; mode 2 drops every reticle tile. GPU- and game-gated.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play, reticle};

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

/// One run in `mode`: the reticle hook's (zoomed tiles, collapsed) at the end.
fn run(mode: u8) -> (u64, u64) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/crosshair-{mode}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/crosshair_zoomed.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.hide_crosshair_zoomed = mode;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(None));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| *s.lock().unwrap() = reticle::stats(m)));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    for (frame, name) in &script.shots {
        if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
            rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
        }
    }
    let st = seen.lock().unwrap().expect("the reticle hook is installed");
    (st.zoomed_tiles, st.collapsed)
}

#[test]
fn the_crosshair_while_zoomed_follows_the_mode() {
    if skip() {
        return;
    }
    let (tiles0, collapsed0) = run(0);
    assert!(tiles0 > 0, "the stock reticle draws while zoomed");
    assert_eq!(collapsed0, 0, "mode 0 is stock");
    let (tiles1, collapsed1) = run(1);
    assert!(collapsed1 > 0 && collapsed1 < tiles1, "mode 1 drops the dot only: {collapsed1} of {tiles1}");
    let (tiles2, collapsed2) = run(2);
    assert!(tiles2 > 0 && collapsed2 == tiles2, "mode 2 drops every tile: {collapsed2} of {tiles2}");
}
