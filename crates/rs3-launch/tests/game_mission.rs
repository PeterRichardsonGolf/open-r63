//! Into a mission: Training > Basics loads translated, renders, and responds to movement.
//! GPU- and game-gated.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

/// Fraction of pixels that differ by more than 30 in some channel.
fn changed(a: &d3d8::Image, b: &d3d8::Image) -> f64 {
    let n = a.rgba.len() / 4;
    let c = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 30))
        .count();
    c as f64 / n as f64
}

#[test]
fn training_loads_renders_and_moves() {
    if skip() {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    let overlay = root().join(".run/tests/training");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(
        out.exit.is_ok(),
        "{:?}\nrecent: {:x?}",
        out.exit,
        out.recent_blocks
    );

    let log = std::fs::read(overlay.join("system/RavenShield.log")).unwrap();
    let log = String::from_utf8_lossy(&log);
    assert!(
        log.contains("Bringing Level Training_basics.MyLevel up for play"),
        "the training map loaded"
    );
    let shot = |name: &str| {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        out.screenshots
            .iter()
            .find(|(f, _)| *f == frame)
            .expect(name)
            .1
            .clone()
    };
    let (spawn, walked, turned) = (shot("spawn"), shot("walked"), shot("turned"));
    assert_eq!((spawn.w, spawn.h), (800, 600), "the mission's 800x600 mode");
    let lit = spawn
        .rgba
        .chunks(4)
        .filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 60)
        .count();
    assert!(
        lit as f64 / (spawn.rgba.len() / 4) as f64 > 0.5,
        "the map is drawn, not black"
    );
    assert!(changed(&spawn, &walked) > 0.05, "walking moved the view");
    assert!(changed(&walked, &turned) > 0.05, "turning moved the view");
}

#[test]
fn multiplayer_menu_opens_offline() {
    if skip() {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    let overlay = root().join(".run/tests/multiplayer");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(include_str!("scripts/multiplayer.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(
        out.exit.is_ok(),
        "{:?}\nrecent: {:x?}",
        out.exit,
        out.recent_blocks
    );
    let shot = |name: &str| {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        out.screenshots
            .iter()
            .find(|(f, _)| *f == frame)
            .expect(name)
            .1
            .clone()
    };
    assert!(
        changed(&shot("main_menu"), &shot("multiplayer")) > 0.3,
        "the multiplayer page replaced the main menu"
    );
}

/// Mean red, green and blue of an image.
fn mean_rgb(img: &d3d8::Image) -> [f64; 3] {
    let n = (img.rgba.len() / 4) as f64;
    let mut s = [0f64; 3];
    for p in img.rgba.chunks(4) {
        for k in 0..3 {
            s[k] += f64::from(p[k]);
        }
    }
    s.map(|v| v / n)
}

#[test]
fn night_vision_shows_the_scene_through_its_render_target() {
    if skip() {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    let overlay = root().join(".run/tests/night-vision");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(include_str!("scripts/night_vision.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let shot = |name: &str| {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        out.screenshots.iter().find(|(f, _)| *f == frame).expect(name).1.clone()
    };
    let on = mean_rgb(&shot("nv_on"));
    // The game renders the scene into a render-target texture and composites it green.
    assert!(on[1] > 30.0, "not black: {on:?}");
    assert!(on[1] > on[0] && on[1] > on[2], "green-dominant: {on:?}");
    assert!(
        changed(&shot("nv_off"), &shot("nv_on")) > 0.3,
        "night vision changed the picture"
    );
}
