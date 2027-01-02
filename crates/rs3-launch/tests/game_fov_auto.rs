//! `fov = auto` in a real mission: vanilla Training > Room Clearing 1 at 1920x1080 shows from top to bottom what the
//! game shows at 4:3 (1440x1080), and more to the sides. GPU- and game-gated.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use d3d8::Image;
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, fov, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> PathBuf {
    std::env::var_os("RS3_GAME_DIR").map_or_else(|| root().join("game"), PathBuf::from)
}

/// What this test cannot run without. It needs no layer of ours, so `common::skip_reason` asks too much.
fn missing() -> Option<String> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return Some("RS3_SKIP_GAME_TESTS=1".into());
    }
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available() {
        return Some("no GPU".into());
    }
    let ini = game().join("system/RavenShield.ini");
    (!ini.is_file()).then(|| format!("no game: {} is not there", ini.display()))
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

fn seed_overlay(game: &Path, overlay: &Path, (w, h): (u32, u32)) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("R6ScreenSizeX", &w.to_string()), ("R6ScreenSizeY", &h.to_string())]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

/// The scene at `size` with the setting, and what the setting did.
fn run(size: (u32, u32), setting: u32) -> (Image, Option<fov::Stats>) {
    let game = game();
    let overlay = root().join(format!(".run/tests/fov-auto-{}-{setting}", size.0));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay, size);
    let script = Script::parse(include_str!("scripts/msaa_mission.txt")).unwrap();
    let frame = script.shots.iter().find(|(_, n)| n == "scene").unwrap().0;
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.fov = setting;
    cfg.max_frames = Some(frame + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(None));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| *s.lock().unwrap() = fov::stats(m)));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let img = out.screenshots.into_iter().find(|(f, _)| *f == frame).expect("the shot").1;
    assert_eq!((img.w, img.h), size);
    rs3_launch::save_png(&overlay.join("scene.png"), &img).unwrap();
    let stats = *seen.lock().unwrap();
    (img, stats)
}

/// How far the middle of the wide picture is from the 4:3 one, a mean of 255: the upper two thirds, without the HUD.
fn apart(wide: &Image, narrow: &Image) -> f64 {
    let off = (wide.w - narrow.w) / 2;
    let (mut sum, mut n) = (0u64, 0u64);
    for y in narrow.h / 5..narrow.h * 2 / 3 {
        for x in narrow.w / 6..narrow.w * 5 / 6 {
            let (a, b) = (((y * wide.w + x + off) * 4) as usize, ((y * narrow.w + x) * 4) as usize);
            for c in 0..3 {
                sum += u64::from(wide.rgba[a + c].abs_diff(narrow.rgba[b + c]));
                n += 1;
            }
        }
    }
    sum as f64 / n as f64
}

#[test]
fn auto_shows_the_height_of_4_3_and_more_to_the_sides() {
    if let Some(why) = missing() {
        return common::skipped("auto_shows_the_height_of_4_3_and_more_to_the_sides", &why);
    }
    common::fixed_fps(60);
    let (narrow, _) = run((1440, 1080), 0);
    let (stock, none) = run((1920, 1080), 0);
    let (auto, st) = run((1920, 1080), fov::AUTO);
    assert!(none.is_none());
    let st = st.expect("on");
    eprintln!("{st:?}");
    assert!(st.auto && (st.view - 106.26).abs() < 0.01 && st.vanilla == Some(90.0), "{st:?}");
    let (a, s) = (apart(&auto, &narrow), apart(&stock, &narrow));
    eprintln!("from the 4:3 picture: auto {a:.2}, the game's own {s:.2}");
    assert!(a < 4.0 && a < s / 2.0, "auto {a:.2}, the game's own {s:.2}");
}
