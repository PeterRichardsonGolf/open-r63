//! `render_size = 1280x720`: the game renders at that size in a window and borderless, whatever the
//! host window's size, and the menu's mouse hits what is under it. GPU- and game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::settings::{DisplayMode, RenderSize};
use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

/// The main menu and the page behind its OPTIONS.
fn shots(game: &Path, mode: DisplayMode, host: (u32, u32)) -> Vec<d3d8::Image> {
    let overlay = root().join(format!(".run/tests/chosen-size-{}", mode.name()));
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(include_str!("scripts/chosen_size.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(host.0, host.1);
    cfg.desktop = Some((1920, 1200));
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.display_mode = mode;
    cfg.settings.render_size = RenderSize::Size(1280, 720);
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let shots: Vec<d3d8::Image> = out.screenshots.into_iter().map(|s| s.1).collect();
    for (img, name) in shots.iter().zip(["menu", "options"]) {
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
    }
    shots
}

#[test]
fn a_chosen_size_is_drawn_in_a_window_and_borderless() {
    if skip() {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    for (mode, host) in [(DisplayMode::Windowed, (1280, 720)), (DisplayMode::Borderless, (1920, 1200))] {
        let shots = shots(&game, mode, host);
        assert_eq!(shots.len(), 2);
        for img in &shots {
            assert_eq!((img.w, img.h), (1280, 720), "{mode:?}");
        }
        // The click opened the options: that page is another picture where the emblem was.
        let changed = (370..610).flat_map(|x| (180..400).map(move |y| (x, y)));
        let differs = |&(x, y): &(u32, u32)| {
            let at = ((y * 1280 + x) * 4) as usize;
            (0..3).any(|i| shots[0].rgba[at + i].abs_diff(shots[1].rgba[at + i]) > 24)
        };
        let n = changed.filter(differs).count();
        assert!(n > 240 * 220 / 4, "{mode:?}: the click did nothing, {n} pixels differ");
    }
}
