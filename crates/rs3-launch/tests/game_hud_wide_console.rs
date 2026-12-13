//! The widescreen HUD's console: the line the player types into (Engine's `Console`, typing state, drawn from
//! script with `StrLen` and `DrawText`) is as large, against the screen's height, as at 640x480.
//! Banking House, the console opened with its key and fifty letters typed; the typed text is the
//! only pure white in the bottom band's middle. Game-gated; needs a GPU.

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

/// The mission, then the console key (Tilde, the stock binding) and fifty `M`s, then the shot.
fn script() -> String {
    let mut s = String::from("10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n1500 key 0xc0 down\n1501 key 0xc0 up\n");
    for i in 0..50 {
        let f = 1504 + 2 * i;
        s += &format!("{f} key 0x4d down\n{} key 0x4d up\n", f + 1);
    }
    s += "1620 shot console\n1640 quit\n";
    s
}

fn one(screen: (u32, u32), on: bool) -> d3d8::Image {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = format!("hud-wide-console-{}-{}", if on { "on" } else { "off" }, screen.1);
    let overlay = root().join(".run/tests").join(&name);
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(&game, "RavenShield.ini", &[])).unwrap();
    let (w, h) = (screen.0.to_string(), screen.1.to_string());
    let user = edited(&game, "DefUser.ini", &[("R6ScreenSizeX", &w), ("R6ScreenSizeY", &h)]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
    let script = Script::parse(&script()).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.widescreen_hud = on;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    cfg.data_dir = Some(overlay.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{name}: {:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let frame = script.shots.iter().find(|(_, n)| n == "console").unwrap().0;
    let img = out.screenshots.iter().find(|(f, _)| *f == frame).unwrap_or_else(|| panic!("{name}: no shot")).1.clone();
    rs3_launch::save_png(&overlay.join("console.png"), &img).unwrap();
    assert_eq!((img.w, img.h), screen, "{name}: the mission's frame size");
    img
}

struct Frames {
    on_480: d3d8::Image,
    on_1080: d3d8::Image,
    off_1080: d3d8::Image,
}

fn frames() -> Option<&'static Frames> {
    static RUN: OnceLock<Option<Frames>> = OnceLock::new();
    RUN.get_or_init(|| {
        if skip() {
            eprintln!("game_hud_wide_console: skipped (no game tests or no GPU)");
            return None;
        }
        // SAFETY: inside the `OnceLock` initialiser, before any run of this process starts.
        unsafe { std::env::set_var("RS3_FIXED_FPS", "12") };
        Some(Frames { on_1080: one((1920, 1080), true), on_480: one((640, 480), true), off_1080: one((1920, 1080), false) })
    })
    .as_ref()
}

/// The height of the pure white ink in the bottom band (y from 85 % down) between 25 % and 55 %
/// of the width, or `None` when there is none.
fn ink_height(img: &d3d8::Image) -> Option<u32> {
    let (x0, x1) = ((img.w as f32 * 0.25) as u32, (img.w as f32 * 0.55) as u32);
    let mut rows = (u32::MAX, 0u32);
    for y in (img.h as f32 * 0.85) as u32..img.h {
        for x in x0..x1 {
            let i = ((y * img.w + x) * 4) as usize;
            if img.rgba[i].min(img.rgba[i + 1]).min(img.rgba[i + 2]) >= 200 {
                rows = (rows.0.min(y), rows.1.max(y + 1));
            }
        }
    }
    (rows.1 > rows.0).then(|| rows.1 - rows.0)
}

#[test]
fn the_typed_line_keeps_its_640x480_size_against_the_height() {
    let Some(f) = frames() else { return };
    let small = ink_height(&f.on_480).expect("the typed line at 640x480");
    let large = ink_height(&f.on_1080).expect("the typed line at 1920x1080 (it must reach the band's middle)");
    let ratio = large as f32 / small as f32;
    let want = 1080.0 / 480.0;
    assert!((ratio - want).abs() <= want * 0.25, "typed line {large} px at 1080 against {small} px at 480: {ratio:.2}, want about {want:.2}");
}

#[test]
fn without_the_feature_the_typed_line_stays_small() {
    let Some(f) = frames() else { return };
    // Fifty letters at the native size end before the band's middle, or are as small as at 480.
    let small = ink_height(&f.on_480).expect("the typed line at 640x480");
    if let Some(h) = ink_height(&f.off_1080) {
        assert!((h as f32) < small as f32 * 1.6, "off: {h} px against {small} px at 480");
    }
}
