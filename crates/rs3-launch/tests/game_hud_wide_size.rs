//! The HUD size setting and the ultrawide rule, in the scene of `game_hud_wide.rs` (Banking House, the in-mission HUD):
//! `hud_scale` grows and shrinks the HUD's blocks and text by one factor, the left and right blocks
//! stay at the edges of the area `hud_max_aspect` allows (16:9 by default, the whole screen with
//! 0), nothing leaves a 5:4 screen, and below 480 lines the HUD is never smaller than the game's
//! own. The HUD's text and icons are the only pure white in their corners of this scene, so their
//! extents are measured from the pixels. Game-gated; needs a GPU.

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

/// One mission frame at `screen` with the widescreen HUD `on`, `hud_scale` in percent and
/// `hud_max_aspect` in thousandths (0: the whole screen).
fn one(screen: (u32, u32), on: bool, scale_pct: u32, aspect_milli: u32) -> d3d8::Image {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = format!("hud-wide-size-{}-{}x{}-{scale_pct}-{aspect_milli}", if on { "on" } else { "off" }, screen.0, screen.1);
    let overlay = root().join(".run/tests").join(&name);
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(&game, "RavenShield.ini", &[])).unwrap();
    let (w, h) = (screen.0.to_string(), screen.1.to_string());
    let user = edited(&game, "DefUser.ini", &[("R6ScreenSizeX", &w), ("R6ScreenSizeY", &h)]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
    let script = Script::parse(include_str!("scripts/hud_wide.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.widescreen_hud = on;
    cfg.settings.hud_scale_pct = scale_pct;
    cfg.settings.hud_max_aspect_milli = aspect_milli;
    // A mode above 1920x1080 needs a desktop that large (a headless run has no monitor).
    if screen.0 > 1920 || screen.1 > 1080 {
        cfg.desktop = Some(screen);
    }
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    cfg.data_dir = Some(overlay.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{name}: {:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let frame = script.shots.iter().find(|(_, n)| n == "hud").unwrap().0;
    let img = out.screenshots.iter().find(|(f, _)| *f == frame).unwrap_or_else(|| panic!("{name}: no shot")).1.clone();
    rs3_launch::save_png(&overlay.join("hud.png"), &img).unwrap();
    assert_eq!((img.w, img.h), screen, "{name}: the mission's frame size");
    img
}

struct Frames {
    half: d3d8::Image,
    whole: d3d8::Image,
    big: d3d8::Image,
    wide_2560: d3d8::Image,
    wide_3840: d3d8::Image,
    wide_3840_all: d3d8::Image,
    five_four: d3d8::Image,
    short_on: d3d8::Image,
    short_off: d3d8::Image,
}

fn frames() -> Option<&'static Frames> {
    static RUN: OnceLock<Option<Frames>> = OnceLock::new();
    RUN.get_or_init(|| {
        if skip() {
            eprintln!("game_hud_wide_size: skipped (no game tests or no GPU)");
            return None;
        }
        // SAFETY: inside the `OnceLock` initialiser, before any run of this process starts.
        unsafe { std::env::set_var("RS3_FIXED_FPS", "12") };
        Some(Frames {
            half: one((1920, 1080), true, 50, 1778),
            whole: one((1920, 1080), true, 100, 1778),
            big: one((1920, 1080), true, 150, 1778),
            wide_2560: one((2560, 1080), true, 100, 1778),
            wide_3840: one((3840, 1080), true, 100, 1778),
            wide_3840_all: one((3840, 1080), true, 100, 0),
            five_four: one((1280, 1024), true, 100, 1778),
            short_on: one((640, 400), true, 100, 1778),
            short_off: one((640, 400), false, 100, 1778),
        })
    })
    .as_ref()
}

/// The box (x0, y0, x1, y1; far edges exclusive) of the pure white pixels of `img` inside the
/// region given in fractions of its width and height.
fn white(img: &d3d8::Image, fx: (f32, f32), fy: (f32, f32)) -> (u32, u32, u32, u32) {
    let (x_from, x_to) = ((fx.0 * img.w as f32) as u32, (fx.1 * img.w as f32) as u32);
    let (y_from, y_to) = ((fy.0 * img.h as f32) as u32, (fy.1 * img.h as f32) as u32);
    let mut b = (u32::MAX, u32::MAX, 0u32, 0u32);
    for y in y_from..y_to {
        for x in x_from..x_to {
            let i = ((y * img.w + x) * 4) as usize;
            if img.rgba[i].min(img.rgba[i + 1]).min(img.rgba[i + 2]) >= 200 {
                b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
            }
        }
    }
    assert!(b.2 > b.0, "no white pixels in x {fx:?} y {fy:?} of a {}x{} frame", img.w, img.h);
    b
}

/// The operative block (top left) and the team state block (top right), as boxes.
fn name(img: &d3d8::Image) -> (u32, u32, u32, u32) {
    white(img, (0.0, 0.45), (0.0, 0.14))
}
fn state(img: &d3d8::Image) -> (u32, u32, u32, u32) {
    white(img, (0.55, 1.0), (0.0, 0.14))
}

fn close(got: f32, want: f32, tol: f32, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: {got} against {want} (tolerance {tol})");
}

#[test]
fn hud_scale_half_and_one_and_a_half() {
    let Some(f) = frames() else { return };
    let base = name(&f.whole);
    let base_h = (base.3 - base.1) as f32;
    // S = 1 + (H / 480 - 1) * hud_scale against the default's 2.25.
    for (img, s, what) in [(&f.half, 1.625f32, "half"), (&f.big, 2.875, "one and a half")] {
        let b = name(img);
        close((b.3 - b.1) as f32, base_h * s / 2.25, 2.0, &format!("{what}: the operative block's height"));
        close((b.2 - b.0) as f32, (base.2 - base.0) as f32 * s / 2.25, 3.0, &format!("{what}: its width"));
        // Still at the screen's edges: the margins grow with the HUD (the text is inset in its
        // panel).
        close(b.0 as f32, base.0 as f32 * s / 2.25, 3.0, &format!("{what}: left margin"));
        let right = (1920 - state(img).2) as f32;
        close(right, (1920 - state(&f.whole).2) as f32 * s / 2.25, 3.0, &format!("{what}: right margin"));
    }
}

#[test]
fn anchors_at_each_aspect() {
    let Some(f) = frames() else { return };
    // The margins the blocks keep from their area's edges at 1920x1080 (the area is the screen).
    let (left_margin, right_margin) = (name(&f.whole).0 as i64, 1920 - state(&f.whole).2 as i64);
    // 16:9 area: 1920 wide, centred; hud_max_aspect = 0: the whole screen.
    for (img, area_left, area_right) in
        [(&f.wide_2560, 320i64, 2240i64), (&f.wide_3840, 960, 2880), (&f.wide_3840_all, 0, 3840)]
    {
        let what = format!("{}x{} area {area_left}..{area_right}", img.w, img.h);
        // Only the ink near the area's edges: a wide view also shows lit windows beside the area.
        let w = img.w as f32;
        let left = white(img, ((area_left as f32 - 2.0).max(0.0) / w, (area_left as f32 + 700.0) / w), (0.0, 0.14));
        let right = white(img, ((area_right as f32 - 700.0) / w, ((area_right as f32 + 2.0) / w).min(1.0)), (0.0, 0.14));
        close((left.0 as i64 - area_left) as f32, left_margin as f32, 3.0, &format!("{what}: left margin"));
        if area_right < img.w as i64 {
            close((area_right - right.2 as i64) as f32, right_margin as f32, 3.0, &format!("{what}: right margin"));
        } else {
            // At the screen's own edge the scene's lit windows reach the edge too: the block's ink
            // must reach its place; scene white can only push the measure further right.
            assert!(area_right - right.2 as i64 <= right_margin + 3, "{what}: right block ends at {}", right.2);
        }
    }
    // 5:4: everything inside the screen, with its margins.
    let (n, s) = (name(&f.five_four), state(&f.five_four));
    assert!(n.0 >= 1 && s.2 <= 1279, "1280x1024: {n:?} {s:?}");
}

#[test]
fn a_height_below_480_never_shrinks_the_hud() {
    let Some(f) = frames() else { return };
    let (on, off) = (name(&f.short_on), name(&f.short_off));
    close((on.3 - on.1) as f32, (off.3 - off.1) as f32, 1.0, "640x400: the operative block's height against the game's");
}

/// The rows of pure white ink in the bottom-left corner (x below 30 %, y below 60 %), as bands of
/// rows with gaps of at most three, bottom first; bands under three rows are left out.
fn bottom_left_bands(img: &d3d8::Image) -> Vec<(u32, u32)> {
    let mut bands: Vec<(u32, u32)> = Vec::new();
    for y in (img.h as f32 * 0.6) as u32..img.h {
        let ink = (0..(img.w as f32 * 0.3) as u32).any(|x| {
            let i = ((y * img.w + x) * 4) as usize;
            img.rgba[i].min(img.rgba[i + 1]).min(img.rgba[i + 2]) >= 200
        });
        if !ink {
            continue;
        }
        match bands.last_mut() {
            Some(b) if y - b.1 <= 3 => b.1 = y,
            _ => bands.push((y, y)),
        }
    }
    bands.retain(|b| b.1 - b.0 >= 2);
    bands.reverse();
    bands
}

/// The weapon panel keeps its order when the HUD does not fill the height:
/// from the bottom, the magazine count, the weapon's name (the thinnest of the three), then the
/// weapon's icon. A wrapped label that stays at its 640x480 height would float above the icon
/// (5:4, half size) or leave the screen (one and a half).
#[test]
fn the_weapon_name_stays_in_its_panel() {
    let Some(f) = frames() else { return };
    for (img, what) in [(&f.whole, "1920x1080"), (&f.half, "half"), (&f.big, "one and a half"), (&f.five_four, "1280x1024")] {
        let b = bottom_left_bands(img);
        assert!(b.len() >= 3, "{what}: the count, the name and the icon in the weapon panel: {b:?}");
        let (count, name) = (b[0].1 - b[0].0, b[1].1 - b[1].0);
        assert!((name as f32) < count as f32 * 0.7, "{what}: the band above the count is not the name: {b:?}");
    }
}
