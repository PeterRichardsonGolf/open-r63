//! Round optic overlays: with the
//! widescreen HUD on, the scope overlay and the night-vision cone are confined to the screen's
//! 4:3 middle, so they stay round, and the columns beside them are black. The scene is
//! `game_center_optics.rs`'s (vanilla Training > Room Clearing 1, the AUG's scope overlay on the
//! MP5A4, then night vision), at 1920x1080 with the feature on, and at 640x480 on and off, where
//! the frames must be the game's. GPU- and game-gated.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

/// The game's `name` with each `key=` line's value replaced.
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

struct Run {
    shots: HashMap<String, d3d8::Image>,
    /// `live.json`'s `hud` at the end.
    hud: serde_json::Value,
}

/// The scene at `screen` with the widescreen HUD `on` or off, and CenterOptics `center`.
fn run(screen: (u32, u32), on: bool, center: bool) -> Run {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(
        ".run/tests/hud-wide-optics-{}{}-{}",
        if on { "on" } else { "off" },
        if center { "-centred" } else { "" },
        screen.1
    ));
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(&game, "RavenShield.ini", &[])).unwrap();
    let (w, h) = (screen.0.to_string(), screen.1.to_string());
    let user = edited(&game, "DefUser.ini", &[("R6ScreenSizeX", &w), ("R6ScreenSizeY", &h)]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
    let script = Script::parse(include_str!("scripts/center_optics_mission.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.center_optics = center;
    cfg.settings.widescreen_hud = on;
    // The scaled reticle runs only with the HUD on, two pixels up and left of the stock one: off in every run, so that
    // whole frames can be compared.
    cfg.settings.widescreen_reticle = false;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    cfg.data_dir = Some(overlay.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let mut shots = HashMap::new();
    for (frame, name) in &script.shots {
        let (_, img) = out.screenshots.iter().find(|(f, _)| f == frame).expect("the shot");
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
        assert_eq!((img.w, img.h), screen, "the mission's frame size");
        shots.insert(name.clone(), img.clone());
    }
    let live = std::fs::read(out.session.expect("a session").join("live.json")).unwrap();
    let live: serde_json::Value = serde_json::from_slice(&live).unwrap();
    Run { shots, hud: live["hud"].clone() }
}

struct Runs {
    on_1080: Run,
    /// With CenterOptics on too.
    both_1080: Run,
    on_480: Run,
    off_480: Run,
}

fn runs() -> Option<&'static Runs> {
    static RUN: OnceLock<Option<Runs>> = OnceLock::new();
    RUN.get_or_init(|| {
        if skip() {
            eprintln!("game_hud_wide_optics: skipped (no game tests or no GPU)");
            return None;
        }
        // SAFETY: inside the `OnceLock` initialiser, before any run of this process starts.
        unsafe { std::env::set_var("RS3_FIXED_FPS", "12") };
        Some(Runs {
            on_1080: run((1920, 1080), true, false),
            both_1080: run((1920, 1080), true, true),
            on_480: run((640, 480), true, false),
            off_480: run((640, 480), false, false),
        })
    })
    .as_ref()
}

fn luma(img: &d3d8::Image, x: u32, y: u32) -> f32 {
    let p = &img.rgba[((y * img.w + x) * 4) as usize..][..4];
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

/// The overlay's open area, from the shot with it (`with`) against the same view without it
/// (`without`): along the screen's middle row and middle column, from the centre outwards, the
/// first pixel where `with` is under half of `without` (the scene cancels). Its width and height.
fn open_area(with: &d3d8::Image, without: &d3d8::Image) -> (f32, f32) {
    let (cx, cy) = (with.w / 2, with.h / 2);
    let shut = |x: u32, y: u32| {
        let base = luma(without, x, y).max(1.0);
        luma(with, x, y) < 0.5 * base
    };
    let reach = |steps: &mut dyn Iterator<Item = (u32, u32)>| -> u32 {
        // Past the ring and cross-hair lines near the centre: the run of shut pixels must last.
        let mut run = 0;
        let mut n = 0;
        for (x, y) in steps {
            n += 1;
            run = if shut(x, y) { run + 1 } else { 0 };
            if run >= 12 {
                return n - 12;
            }
        }
        n
    };
    let right = reach(&mut (cx + 60..with.w).map(|x| (x, cy))) + 60;
    let left = reach(&mut (0..cx - 60).rev().map(|x| (x, cy))) + 60;
    let down = reach(&mut (cy + 60..with.h).map(|y| (cx, y))) + 60;
    let up = reach(&mut (0..cy - 60).rev().map(|y| (cx, y))) + 60;
    ((left + right) as f32, (up + down) as f32)
}

/// The mean luma of the columns `x0..x1` over the middle three fifths of the rows.
fn columns(img: &d3d8::Image, x0: u32, x1: u32) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0);
    for y in img.h / 5..img.h * 4 / 5 {
        for x in x0..x1 {
            sum += luma(img, x, y);
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn a_scoped_view_is_round_with_black_strips() {
    let Some(r) = runs() else { return };
    let (scope, noscope) = (&r.on_1080.shots["scope"], &r.on_1080.shots["noscope"]);
    let (w, h) = open_area(scope, noscope);
    assert!((w - h).abs() <= 0.03 * h + 4.0, "the scope's open area: {w} wide, {h} high");
    for (x0, x1) in [(10, 230), (1690, 1910)] {
        let l = columns(scope, x0, x1);
        assert!(l < 3.0, "columns {x0}..{x1} beside the 4:3 middle: luma {l}");
    }
}

#[test]
fn night_vision_is_round_with_black_strips() {
    let Some(r) = runs() else { return };
    let (nv, nonv) = (&r.on_1080.shots["nv"], &r.on_1080.shots["nonv"]);
    let (w, h) = open_area(nv, nonv);
    assert!((w - h).abs() <= 0.03 * h + 4.0, "the cone: {w} wide, {h} high");
    for (x0, x1) in [(10, 230), (1690, 1910)] {
        let l = columns(nv, x0, x1);
        assert!(l < 3.0, "columns {x0}..{x1} beside the 4:3 middle: luma {l}");
    }
}

#[test]
fn at_4_3_the_optics_are_todays() {
    let Some(r) = runs() else { return };
    for name in ["scope", "noscope", "nv", "nonv"] {
        let (on, off) = (&r.on_480.shots[name], &r.off_480.shots[name]);
        let differ = on.rgba.chunks(4).zip(off.rgba.chunks(4)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}: pixels that differ at 640x480");
    }
}

#[test]
fn the_overlay_and_cone_hooks_count_their_work() {
    let Some(r) = runs() else { return };
    let hud = &r.on_1080.hud;
    assert!(hud["wide"]["overlays"].as_u64().unwrap_or(0) > 0, "{hud}");
    assert!(hud["center_optics"]["strips"].as_u64().unwrap_or(0) > 0, "{hud}");
    assert_eq!(hud["center_optics"]["tiles"].as_u64(), Some(0), "CenterOptics is off: {hud}");
}

#[test]
fn with_center_optics_too_the_optics_are_round_and_centred() {
    let Some(r) = runs() else { return };
    let b = &r.both_1080;
    for (with, without) in [("scope", "noscope"), ("nv", "nonv")] {
        let (w, h) = open_area(&b.shots[with], &b.shots[without]);
        assert!((w - h).abs() <= 0.03 * h + 4.0, "{with}: {w} wide, {h} high");
        let l = columns(&b.shots[with], 10, 230);
        assert!(l < 3.0, "{with}: the left strip, luma {l}");
    }
    let c = &b.hud["center_optics"];
    assert!(c["tiles"].as_u64().unwrap_or(0) >= 2, "the scope's tiles were centred: {c}");
    assert!(c["strips"].as_u64().unwrap_or(0) >= 1, "{c}");
    assert!(b.hud["wide"]["overlays"].as_u64().unwrap_or(0) >= 2, "{}", b.hud);
}
