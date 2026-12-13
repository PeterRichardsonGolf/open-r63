//! The widescreen HUD: at 16:9 the
//! native HUD keeps the proportions it has at 640x480 and its blocks stay at their edges. One
//! mission frame at 640x480 and at 1920x1080, with the feature on and off, GPU-rendered. The HUD's
//! text and icons are the only pure white in their corners of this scene, so their extents are
//! measured from the pixels. Game-gated; needs a GPU.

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

struct Frames {
    /// `live.json`'s `hud.wide` at the end of the runs with the feature on.
    wide_480: serde_json::Value,
    wide_1080: serde_json::Value,
    wide_ultrawide: serde_json::Value,
    on_ultrawide: d3d8::Image,
    on_480: d3d8::Image,
    on_1080: d3d8::Image,
    off_480: d3d8::Image,
    off_1080: d3d8::Image,
}

/// One Banking House mission frame at `screen` with the widescreen HUD `on` or off (the vanilla
/// game, no mod layer), and what the hooks counted (`live.json`'s `hud.wide`).
fn one(screen: (u32, u32), on: bool) -> (d3d8::Image, serde_json::Value) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = format!("hud-wide-{}-{}", if on { "on" } else { "off" }, screen.1);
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
    // For a look at the cost: the run's main-loop time and frames, beside the frame.
    let _ = std::fs::write(overlay.join("time.txt"), format!("{:.2} s for {} frames\n", out.loop_time.as_secs_f64(), out.frames));
    let live = std::fs::read(out.session.expect("a session").join("live.json")).unwrap();
    let live: serde_json::Value = serde_json::from_slice(&live).unwrap();
    (img, live["hud"]["wide"].clone())
}

fn frames() -> Option<&'static Frames> {
    static RUN: OnceLock<Option<Frames>> = OnceLock::new();
    RUN.get_or_init(|| {
        if skip() {
            eprintln!("game_hud_wide: skipped (no game tests or no GPU)");
            return None;
        }
        // SAFETY: inside the `OnceLock` initialiser, before any run of this process starts.
        unsafe { std::env::set_var("RS3_FIXED_FPS", "12") };
        let (on_1080, wide_1080) = one((1920, 1080), true);
        let (on_ultrawide, wide_ultrawide) = one((3440, 1440), true);
        let (on_480, wide_480) = one((640, 480), true);
        Some(Frames {
            wide_480,
            wide_1080,
            wide_ultrawide,
            on_1080,
            on_ultrawide,
            on_480,
            off_1080: one((1920, 1080), false).0,
            off_480: one((640, 480), false).0,
        })
    })
    .as_ref()
}

/// The box (x0, y0, x1, y1; the far edges exclusive) of the pure white pixels of `img` inside the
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

/// The operative block (name and role, top left), the team state block (top right), the weapon
/// panel (bottom left).
const NAME: ((f32, f32), (f32, f32)) = ((0.0, 0.40), (0.005, 0.062));
const STATE: ((f32, f32), (f32, f32)) = ((0.60, 1.0), (0.005, 0.062));
const WEAPON: ((f32, f32), (f32, f32)) = ((0.0, 0.40), (0.86, 1.0));

const K: f32 = 1080.0 / 480.0;

fn close(got: f32, want: f32, tol: f32, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: {got} against {want} (tolerance {tol})");
}

#[test]
fn the_operatives_name_keeps_its_proportion() {
    let Some(f) = frames() else { return };
    let (small, big) = (white(&f.on_480, NAME.0, NAME.1), white(&f.on_1080, NAME.0, NAME.1));
    // Width and height both grow by the height's ratio, and the block starts the same distance
    // from the left edge in its own units.
    close((big.2 - big.0) as f32, (small.2 - small.0) as f32 * K, 8.0, "name block width");
    close((big.3 - big.1) as f32, (small.3 - small.1) as f32 * K, 6.0, "name block height");
    close(big.0 as f32, small.0 as f32 * K, 4.0, "name block left edge");
    // Without the feature the same block is stretched to the width's ratio (3.0): this is what
    // the test is for.
    let stock = white(&f.off_1080, NAME.0, NAME.1);
    close((stock.2 - stock.0) as f32, (small.2 - small.0) as f32 * 3.0, 10.0, "stock name block width");
}

#[test]
fn the_team_blocks_keep_their_distance_from_the_right_edge() {
    let Some(f) = frames() else { return };
    let (small, big) = (white(&f.on_480, STATE.0, STATE.1), white(&f.on_1080, STATE.0, STATE.1));
    close((1920 - big.2) as f32, (640 - small.2) as f32 * K, 4.0, "state block's gap to the right edge");
    close((big.2 - big.0) as f32, (small.2 - small.0) as f32 * K, 4.0, "state block width");
    // Stretched to the width's ratio without the feature.
    let stock = white(&f.off_1080, STATE.0, STATE.1);
    close((stock.2 - stock.0) as f32, (small.2 - small.0) as f32 * 3.0, 6.0, "stock state block width");
}

#[test]
fn the_weapon_panel_stays_left() {
    let Some(f) = frames() else { return };
    let (small, big) = (white(&f.on_480, WEAPON.0, WEAPON.1), white(&f.on_1080, WEAPON.0, WEAPON.1));
    close(big.0 as f32, small.0 as f32 * K, 4.0, "weapon panel left edge");
    close((big.2 - big.0) as f32, (small.2 - small.0) as f32 * K, 5.0, "weapon panel width");
    close((1080 - big.3) as f32, (480 - small.3) as f32 * K, 4.0, "weapon panel's gap to the bottom");
    let stock = white(&f.off_1080, WEAPON.0, WEAPON.1);
    close((stock.2 - stock.0) as f32, (small.2 - small.0) as f32 * 3.0, 6.0, "stock weapon panel width");
}

#[test]
fn at_640x480_the_hud_is_todays() {
    let Some(f) = frames() else { return };
    for (what, r) in [("name", NAME), ("state", STATE), ("weapon", WEAPON)] {
        assert_eq!(white(&f.on_480, r.0, r.1), white(&f.off_480, r.0, r.1), "{what} block at 4:3");
    }
    // And pixel for pixel over each block's corner of the screen.
    let (w, h) = (f.on_480.w, f.on_480.h);
    for (what, (fx, fy)) in [("top left", ((0.0, 0.40), (0.0, 0.16))), ("top right", ((0.60, 1.0), (0.0, 0.16))), ("bottom left", ((0.0, 0.40), (0.86, 1.0)))] {
        let mut differ = 0;
        for y in (fy.0 * h as f32) as u32..(fy.1 * h as f32) as u32 {
            for x in (fx.0 * w as f32) as u32..(fx.1 * w as f32) as u32 {
                let i = ((y * w + x) * 4) as usize;
                if f.on_480.rgba[i..i + 3] != f.off_480.rgba[i..i + 3] {
                    differ += 1;
                }
            }
        }
        assert_eq!(differ, 0, "{what} corner differs at 640x480 with the feature on");
    }
}

/// Real display modes: a 3440x1440 mission frame (the desktop is that large), with the HUD's
/// blocks inside the centred 16:9 area (2560 wide, 440 from each side) and at the height's scale.
#[test]
fn an_ultrawide_mode_keeps_the_hud_inside_16_9() {
    let Some(f) = frames() else { return };
    let k = 1440.0 / 480.0;
    let (ax, aw) = (440.0, 2560.0);
    let small_name = white(&f.on_480, NAME.0, NAME.1);
    let small_state = white(&f.on_480, STATE.0, STATE.1);
    // The blocks are searched in the halves of the screen: their place is what is being tested.
    let name = white(&f.on_ultrawide, (0.0, 0.5), NAME.1);
    let state = white(&f.on_ultrawide, (0.5, 1.0), STATE.1);
    close(name.0 as f32, ax + small_name.0 as f32 * k, 6.0, "name block's left edge inside the 16:9 area");
    close((name.2 - name.0) as f32, (small_name.2 - small_name.0) as f32 * k, 10.0, "name block width");
    close(ax + aw - state.2 as f32, (640 - small_state.2) as f32 * k, 6.0, "state block's gap to the 16:9 area's right edge");
}

/// The weapon's name: centred by the engine in the weapon panel's 156-unit box (design x 0 to
/// 156 of 800, y 557 of 600), alone in its rows.
const WEAPON_NAME: ((f32, f32), (f32, f32)) = ((0.0, 0.25), (0.920, 0.955));

/// Review Focus 4: a centred label is measured as it is drawn, so its ink sits in the middle of
/// its box at every size (design x 78, within the glyphs' own side bearings).
#[test]
fn a_centred_label_sits_in_the_middle_of_its_box_at_every_size() {
    let Some(f) = frames() else { return };
    let centre = |img: &d3d8::Image| {
        let b = white(img, WEAPON_NAME.0, WEAPON_NAME.1);
        (b.0 + b.2) as f32 / 2.0 / (img.h as f32 / 600.0)
    };
    let (small, big) = (centre(&f.on_480), centre(&f.on_1080));
    close(small, 78.0, 2.5, "weapon name's centre at 640x480, design units");
    close(big, 78.0, 2.5, "weapon name's centre at 1920x1080, design units");
    close(big, small, 1.25, "the two sizes agree");
}

/// The label fit runs on the HUD's wrapped prints at every size, and no label of this scene has
/// a word that had to be forced onto a line of its own (so none is split, either).
#[test]
fn no_hud_label_ends_a_line_inside_a_word() {
    let Some(f) = frames() else { return };
    for (what, wide) in [("640x480", &f.wide_480), ("1920x1080", &f.wide_1080), ("3440x1440", &f.wide_ultrawide)] {
        assert_eq!(wide["on"], true, "{what}: {wide}");
        assert!(wide["wraps"].as_u64().unwrap() > 0, "{what}: the fit measured no label: {wide}");
        assert_eq!(wide["forced"], 0, "{what}: {wide}");
        // The stock names of this scene fit as they are.
        assert_eq!(wide["refits"], 0, "{what}: {wide}");
    }
}

/// Enlarged HUD text is drawn from a larger font size: at 1920x1080 the weapon's name (14pt
/// enlarged 1.8 times) has clean letter edges. Pure-white ink against half-covered edge pixels:
/// a magnified 14pt bitmap has more edge than ink (measured 1.45 before this), the 36pt size
/// drawn smaller about a quarter.
#[test]
fn enlarged_hud_text_is_drawn_from_a_larger_size() {
    let Some(f) = frames() else { return };
    assert!(f.wide_1080["sharp_draws"].as_u64().unwrap() > 0, "{}", f.wide_1080);
    assert_eq!(f.wide_480["sharp_draws"], 0, "nothing is enlarged at 640x480: {}", f.wide_480);
    let img = &f.on_1080;
    let (mut ink, mut edge) = (0u32, 0u32);
    for y in (WEAPON_NAME.1.0 * img.h as f32) as u32..(WEAPON_NAME.1.1 * img.h as f32) as u32 {
        for x in 0..(WEAPON_NAME.0.1 * img.w as f32) as u32 {
            let i = ((y * img.w + x) * 4) as usize;
            match img.rgba[i].min(img.rgba[i + 1]).min(img.rgba[i + 2]) {
                200.. => ink += 1,
                150..200 => edge += 1,
                _ => {}
            }
        }
    }
    assert!(ink > 400, "the weapon's name is there: {ink} white pixels");
    assert!(edge * 10 <= ink * 6, "soft edges: {edge} edge pixels against {ink} of ink");
}

/// Enlarged tiles get clean edges above 640x480 only: there the frame stays the game's own.
#[test]
fn enlarged_tiles_get_clean_edges_above_640x480_only() {
    let Some(f) = frames() else { return };
    assert!(f.wide_1080["splits"].as_u64().unwrap() > 0, "{}", f.wide_1080);
    assert_eq!(f.wide_480["splits"], 0, "{}", f.wide_480);
}
