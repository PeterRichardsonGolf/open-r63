//! The player's own shadow in a real mission: vanilla Training > Room Clearing 1, settled,
//! paused with the in-game Escape menu, then playing again. The own-shadow call-out counts, each
//! level render, whether the local pawn was in the level's shadow list.
//!
//! Step 1 (reproduce, `own_shadow = false`): the counts per phase are printed and kept as the
//! record of what the stock engine does. Step 2 (`own_shadow = true`): the pawn is queued in
//! every render after the pause. GPU- and game-gated.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, ownshadow, play};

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

/// Per-frame own-shadow stats.
fn run(fix: bool) -> Vec<(u64, ownshadow::Stats)> {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/own-shadow-{fix}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/own_shadow.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.own_shadow = fix;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |f, m| {
        if let Some(st) = ownshadow::stats(m) {
            s.lock().unwrap().push((f, st));
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    Arc::try_unwrap(seen).unwrap().into_inner().unwrap()
}

/// Over frames `from..to`: (renders with the own pawn, of those already queued, added by the fix).
fn phase(samples: &[(u64, ownshadow::Stats)], from: u64, to: u64) -> (u64, u64, u64) {
    let at = |f: u64| samples.iter().rev().find(|s| s.0 <= f).map(|s| s.1).unwrap_or_default();
    let (a, b) = (at(from), at(to));
    (b.own_frames - a.own_frames, b.own_queued_frames - a.own_queued_frames, b.own_added - a.own_added)
}

#[test]
fn the_own_shadow_is_queued_after_a_pause() {
    if skip() {
        return;
    }
    let stock = run(false);
    let before = phase(&stock, 1300, 1500);
    let paused = phase(&stock, 1510, 1620);
    let after = phase(&stock, 1640, 1900);
    eprintln!("stock: before {before:?}, paused {paused:?}, after {after:?} (renders with the pawn, queued, added)");
    assert!(before.0 > 0, "the pawn has a shadow in the mission");
    // What the reproduce step found (2026-12-05): the renderer never queues the player's own
    // pawn, before or after a pause, so the "lost after a pause" mechanism of the RE notes'
    // hypothesis is not what happens here. Kept as the record of the stock engine.
    assert_eq!((before.1, after.1), (0, 0), "stock never queues the own pawn");

    let fixed = run(true);
    let after_fix = phase(&fixed, 1640, 1900);
    eprintln!("own_shadow: after {after_fix:?}");
    assert!(after_fix.0 > 0);
    assert_eq!(after_fix.1 + after_fix.2, after_fix.0, "queued in every render after the pause");
}

/// Our A/B (2026-12-05): the floor under the player before and after a pause, with
/// `own_shadow` off and on, saved as PNGs beside the overlays (`.run/tests/own-shadow-floor-*`).
/// Ignored by default: it only makes frames to look at.
#[test]
#[ignore]
fn own_shadow_floor_frames() {
    if skip() {
        return;
    }
    for fix in [false, true] {
        let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
        let overlay = root().join(format!(".run/tests/own-shadow-floor-{fix}"));
        let _ = std::fs::remove_dir_all(&overlay);
        seed_overlay(&game, &overlay);
        let script = Script::parse(include_str!("scripts/own_shadow_floor.txt")).unwrap();
        let mut cfg = PlayConfig::new(game, &overlay);
        cfg.backend = Backend::Headless(640, 480);
        cfg.renderer = RendererKind::Wgpu;
        cfg.audio = false;
        cfg.settings.own_shadow = fix;
        cfg.max_frames = Some(script.last_frame() + 5);
        cfg.add_script(&script);
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{:?}", out.exit);
        for (frame, name) in &script.shots {
            if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
                rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
            }
        }
    }
}
