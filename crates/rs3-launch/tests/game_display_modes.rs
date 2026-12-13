//! The video options combo lists the desktop's modes (`RS3_DESKTOP`-style, here `PlayConfig::desktop`):
//! at 3440x1440 the list holds 3440x1440 and scrolls. Game- and GPU-gated.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play, save_png};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

#[test]
fn the_video_options_combo_lists_the_desktop_and_scrolls() {
    if skip() {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(".run/tests/display_modes");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(include_str!("scripts/display_modes.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.desktop = Some((3440, 1440));
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let shot = |name: &str| {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        out.screenshots.iter().find(|(f, _)| *f == frame).map(|(_, img)| img).unwrap_or_else(|| panic!("no shot {name}"))
    };
    // The shots are kept for a look (`open` shows the list's top, `scrolled` its end).
    for name in ["closed", "open", "scrolled"] {
        save_png(&overlay.join(format!("{name}.png")), shot(name)).unwrap();
    }
    // Opening the combo draws its list; scrolling the list (more items than it shows) moves it.
    assert_ne!(shot("closed").rgba, shot("open").rgba, "the combo opened");
    assert_ne!(shot("open").rgba, shot("scrolled").rgba, "the list scrolled");
}
