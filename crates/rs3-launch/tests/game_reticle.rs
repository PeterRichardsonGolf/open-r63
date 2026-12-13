//! The widescreen reticle in a real mission: vanilla Training > Room Clearing 1 with the mission mode at
//! 1920x1080, once with `widescreen_reticle` off and once on. In the spawn shot the stock hip
//! reticle's vertical tick is 8 px long and 1 px wide off; on, it is 8 units at the HUD scale
//! (1080 / 480 = 2.25): 18 px long, 2-3 px wide, centred on the screen's centre column.
//! GPU- and game-gated.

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

/// The overlay's own ini files: the game's, windowed, with the mission resolution (the menus'
/// `R6GameOptions` screen size, which the game sets on entering a mission) at 1920x1080. Files
/// already in the overlay are the player's, so the launcher keeps them.
fn seed_overlay(game: &Path, overlay: &Path) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("R6ScreenSizeX", "1920"), ("R6ScreenSizeY", "1080")]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

/// The reticle's red (the stock `m_Color`, R=255) near the screen centre.
fn red(p: &[u8]) -> bool {
    p[0] > 160 && p[1] < 80 && p[2] < 80
}

/// The longest vertical run of reticle red within 120 px of the centre, as
/// (length, the run's columns' mean x, how many columns have a run that long).
fn vertical_tick(img: &d3d8::Image) -> Option<(u32, f32, u32)> {
    let (w, h) = (img.w, img.h);
    let at = |x: u32, y: u32| &img.rgba[((y * w + x) * 4) as usize..][..4];
    let (cx, cy) = (w / 2, h / 2);
    let mut runs = Vec::new();
    for x in cx - 120..cx + 120 {
        let mut run = 0;
        let mut best = 0;
        for y in cy - 120..cy + 120 {
            run = if red(at(x, y)) { run + 1 } else { 0 };
            best = best.max(run);
        }
        runs.push((x, best));
    }
    let longest = runs.iter().map(|r| r.1).max().filter(|&n| n > 0)?;
    // Columns within 2 px of the longest count as the tick's width (edge columns may be cut).
    let cols: Vec<u32> = runs.iter().filter(|r| r.1 + 2 >= longest).map(|r| r.0).collect();
    let mean = cols.iter().sum::<u32>() as f32 / cols.len() as f32;
    Some((longest, mean, cols.len() as u32))
}

fn run(on: bool) -> d3d8::Image {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/reticle-{}", if on { "on" } else { "off" }));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/reticle_training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.widescreen_reticle = on;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    // Every shot is kept beside the overlay, for a look when the measurement fails.
    for (frame, name) in &script.shots {
        if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
            rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
        }
    }
    let frame = script.shots.iter().find(|(_, n)| n == "last").unwrap().0;
    out.screenshots.iter().find(|(f, _)| *f == frame).expect("the shot").1.clone()
}

#[test]
fn the_hip_reticle_scales_with_the_hud_at_1080p() {
    if skip() {
        return;
    }
    let off = run(false);
    assert_eq!((off.w, off.h), (1920, 1080), "the mission's 1920x1080 mode");
    let (len, x, width) = vertical_tick(&off).expect("the stock reticle is drawn");
    assert_eq!((len, width), (8, 1), "the stock tick: 8 px by 1 px (column {x})");

    let on = run(true);
    let (len, x, width) = vertical_tick(&on).expect("the scaled reticle is drawn");
    assert!((17..=19).contains(&len), "the scaled tick is 8 units at 2.25: {len} px");
    assert!((2..=3).contains(&width), "and 1 unit wide: {width} px");
    assert!((x - 959.5).abs() <= 1.5, "centred on the screen's centre: column {x}");
}
