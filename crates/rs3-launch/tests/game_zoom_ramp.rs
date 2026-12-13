//! The zoom ramp in a real mission: vanilla Training > Room Clearing 1, `console Zoom` in and out,
//! `FovAngle` read every frame at a fixed 240 fps and 30 fps, with `zoom_ramp` on and off
//!.
//!
//! Stock, the ramp steps at least 7 degrees a frame, so at 240 fps a zoom is over in a handful of
//! frames; with the ramp it steps at most `zoom_rate / fps` until the final 10-degree snap. At
//! 30 fps both are the same (7 degrees a frame is 210 degrees a second). GPU- and game-gated.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play, zoomramp};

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

/// One run: per-frame (frame, fov_angle, desired_fov, ramp state).
fn run(fps: u32, ramp: bool) -> Vec<(u64, f32, f32, &'static str)> {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/zoom-{fps}-{ramp}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/zoom_ramp.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.zoom_ramp = ramp;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |f, m| {
        if let Some(z) = zoomramp::stats(m) {
            s.lock().unwrap().push((f, z.fov_angle, z.desired_fov, z.state));
        }
    }));
    // One test in this binary: the variable is not raced.
    unsafe { std::env::set_var("RS3_FIXED_FPS", fps.to_string()) };
    let out = play(cfg);
    unsafe { std::env::remove_var("RS3_FIXED_FPS") };
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    Arc::try_unwrap(seen).unwrap().into_inner().unwrap()
}

/// The zoom-in after frame 1400: (frames from the first move to the target, the largest step
/// before the final snap).
fn zoom_in(samples: &[(u64, f32, f32, &str)]) -> (usize, f32) {
    let after: Vec<_> = samples.iter().filter(|s| s.0 >= 1400 && s.0 < 1700).collect();
    let start = after.iter().position(|s| s.1 > 0.0 && (s.1 - s.2).abs() > 0.01).expect("a zoom started");
    let target = after[start].2;
    let end = after[start..].iter().position(|s| (s.1 - target).abs() < 0.01).expect("the zoom ended") + start;
    let steps: Vec<f32> = after[start.saturating_sub(1)..=end].windows(2).map(|w| w[0].1 - w[1].1).collect();
    // The last step is the snap within 10 degrees.
    let largest = steps[..steps.len().saturating_sub(1)].iter().copied().fold(0.0f32, f32::max);
    (end - start + 1, largest)
}

#[test]
fn the_zoom_ramps_at_210_degrees_a_second_at_any_frame_rate() {
    if skip() {
        return;
    }
    let on240 = run(240, true);
    assert!(on240.iter().any(|s| s.3 == "patched"), "the ramp was rewritten");
    let (frames, largest) = zoom_in(&on240);
    assert!(largest <= 210.0 / 240.0 + 0.01, "at 240 fps each step is at most 0.875 degrees: {largest}");
    assert!(frames >= 20, "the zoom spans many frames at 240 fps: {frames}");

    let off240 = run(240, false);
    let (stock_frames, stock_largest) = zoom_in(&off240);
    assert!(stock_frames <= 8, "stock snaps in a few frames at 240 fps (the bug): {stock_frames}");
    assert!(stock_largest >= 7.0 - 0.01, "stock steps 7 degrees a frame: {stock_largest}");

    let on30 = run(30, true);
    let off30 = run(30, false);
    assert_eq!(zoom_in(&on30).0, zoom_in(&off30).0, "at 30 fps the ramp is stock");
}
