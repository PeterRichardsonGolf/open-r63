//! Pawn shadow resolution in a real mission (`shadow_resolution`, spec
//! 2026-12-05-msaa-shadow-resolution): vanilla Training > Room Clearing 1 at 1920x1080 with 512 and
//! with the stock 128. At 512 the shadow materials are sized and the extra blur runs; at 128
//! nothing is installed. GPU- and game-gated.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play, shadowres};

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
    // Projected shadow textures exist only at the game's shadow level High (stock DefUser.ini:
    // Rainbows Low, the rest None).
    let user = edited(
        game,
        "DefUser.ini",
        &[
            ("R6ScreenSizeX", "1920"),
            ("R6ScreenSizeY", "1080"),
            ("RainbowsShadowLevel", "eEL_High"),
            ("HostagesShadowLevel", "eEL_High"),
            ("TerrosShadowLevel", "eEL_High"),
        ],
    );
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

fn run(size: u32) -> Option<shadowres::Stats> {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/shadow-res-{size}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/msaa_mission.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.shadow_resolution = size;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new(None));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| *s.lock().unwrap() = shadowres::stats(m)));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let frame = script.shots.iter().find(|(_, n)| n == "scene").unwrap().0;
    let img = &out.screenshots.iter().find(|(f, _)| *f == frame).expect("the shot").1;
    rs3_launch::save_png(&overlay.join("scene.png"), img).unwrap();
    *seen.lock().unwrap()
}

#[test]
fn shadows_are_sized_and_blurred_at_512() {
    if skip() {
        return;
    }
    let st = run(512).expect("installed at 512");
    eprintln!("shadow resolution: {st:?}");
    assert_eq!((st.size, st.pairs), (512, 4));
    assert!(st.materials > 0, "shadow materials were made at 512");
    assert!(st.blurs > 0, "the extra blur ran");
    assert_eq!(run(128), None, "nothing at the stock size");
}

/// EnhancedRS3's largest size. The scene's picture is kept beside the one at 512.
#[test]
fn shadows_are_sized_and_blurred_at_2048() {
    if skip() {
        return;
    }
    let st = run(2048).expect("installed at 2048");
    eprintln!("shadow resolution: {st:?}");
    assert_eq!(st.size, 2048);
    assert!(st.materials > 0 && st.blurs > 0, "{st:?}");
}
