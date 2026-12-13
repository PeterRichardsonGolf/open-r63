//! The spark timer reset on map load (fixes spec B): a large timer value left by "an earlier
//! mission" (written at a menu frame) is reset to -1 by the next LoadMap, so the first wall hit of
//! the mission can spark. Without the reset the value stays and the sparks wait. Game-gated.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play, sparks};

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

/// The timer's value at the end, with or without the reset.
fn run(reset: bool) -> f32 {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/sparks-{reset}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/sparks.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    if !reset {
        unsafe { std::env::set_var("RS3_SPARKS_RESET", "0") };
    }
    let last = Arc::new(Mutex::new(None));
    let l = last.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |f, m| {
        if f == 120 {
            sparks::poke_timer(m, 1.0e6);
        }
        *l.lock().unwrap() = sparks::timer(m);
    }));
    let out = play(cfg);
    unsafe { std::env::remove_var("RS3_SPARKS_RESET") };
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    last.lock().unwrap().expect("the timer was found")
}

#[test]
fn the_spark_timer_is_reset_on_map_load() {
    if skip() {
        return;
    }
    let stuck = run(false);
    assert_eq!(stuck, 1.0e6, "stock: the old time blocks the new mission's sparks");
    let reset = run(true);
    assert!(reset < 1.0e3, "reset by LoadMap (then at most the level's own time): {reset}");
}
