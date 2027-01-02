//! The stock rose at the real aspect: in the vanilla game (no mod layer) the rose the stock Action key opens keeps its
//! 640x480 proportions at every screen size, tiles and labels by one factor, round, centred.
//! Frames at 640x480, 1280x720 and 1920x1080, GPU-rendered. Game-gated; needs a GPU.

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

/// The rose frames of one run at `screen` (the vanilla game) with the widescreen HUD `on` or
/// off, and `live.json`'s `hud.wide`.
fn one(screen: (u32, u32), on: bool) -> (Shots, serde_json::Value) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let name = format!("hud-wide-rose-{}-{}", if on { "on" } else { "off" }, screen.1);
    let overlay = root().join(".run/tests").join(&name);
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(&game, "RavenShield.ini", &[])).unwrap();
    let (w, h) = (screen.0.to_string(), screen.1.to_string());
    let user = edited(&game, "DefUser.ini", &[("R6ScreenSizeX", &w), ("R6ScreenSizeY", &h)]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
    let script = Script::parse(include_str!("scripts/hud_wide_rose.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.widescreen_hud = on;
    // The scaled reticle runs only with the HUD on, two pixels up and left of the stock one: off in every run, so that
    // whole frames can be compared.
    cfg.settings.widescreen_reticle = false;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    cfg.data_dir = Some(overlay.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{name}: {:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let mut shots = Vec::new();
    for (frame, shot) in &script.shots {
        let img = out.screenshots.iter().find(|(f, _)| f == frame).unwrap_or_else(|| panic!("{name}: no shot {shot}")).1.clone();
        rs3_launch::save_png(&overlay.join(format!("{shot}.png")), &img).unwrap();
        assert_eq!((img.w, img.h), screen, "{name}: the mission's frame size");
        shots.push((shot.clone(), img));
    }
    let live = std::fs::read(out.session.expect("a session").join("live.json")).unwrap();
    let live: serde_json::Value = serde_json::from_slice(&live).unwrap();
    (shots, live["hud"]["wide"].clone())
}

/// A run's named frames.
type Shots = Vec<(String, d3d8::Image)>;

struct Frames {
    /// With the feature on at 640x480, 1280x720, 1920x1080: the screen, the frames, `hud.wide`.
    at: Vec<((u32, u32), Shots, serde_json::Value)>,
    /// With the feature off at 640x480.
    off_480: Shots,
}

fn frames() -> Option<&'static Frames> {
    static RUN: OnceLock<Option<Frames>> = OnceLock::new();
    RUN.get_or_init(|| {
        if skip() {
            eprintln!("game_hud_wide_rose: skipped (no game tests or no GPU)");
            return None;
        }
        // SAFETY: inside the `OnceLock` initialiser, before any run of this process starts.
        unsafe { std::env::set_var("RS3_FIXED_FPS", "12") };
        let at = [(640, 480), (1280, 720), (1920, 1080)]
            .into_iter()
            .map(|s| {
                let (shots, live) = one(s, true);
                (s, shots, live)
            })
            .collect();
        Some(Frames { at, off_480: one((640, 480), false).0 })
    })
    .as_ref()
}

fn shot<'a>(shots: &'a [(String, d3d8::Image)], name: &str) -> &'a d3d8::Image {
    &shots.iter().find(|(n, _)| n == name).unwrap().1
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * img.w + x) * 4) as usize;
    (img.rgba[i], img.rgba[i + 1], img.rgba[i + 2])
}

/// The stock rose's fill (a pale team blue over the scene) in the screen's middle: its left and
/// right edges and its top. The weapon covers its lower half, so its size is read from these.
fn rose(img: &d3d8::Image) -> (u32, u32, u32) {
    let (mut l, mut r, mut t) = (u32::MAX, 0, u32::MAX);
    for y in img.h / 5..img.h * 4 / 5 {
        for x in img.w * 3 / 10..img.w * 7 / 10 {
            let (pr, pg, pb) = px(img, x, y);
            if pb >= 150 && pb as i32 - pr as i32 >= 50 && pg as i32 - pr as i32 >= 25 {
                (l, r, t) = (l.min(x), r.max(x + 1), t.min(y));
            }
        }
    }
    assert!(r > l, "no rose in a {}x{} frame", img.w, img.h);
    (l, r, t)
}

/// The top label's ink (the sector above the centre: "Team Move To"): its box (x0, y0, x1,
/// y1), from the white pixels between an eighth of the radius below the rose's top (the scene's
/// street lamp touches the top at 640x480) and a fifth of it above the centre.
fn top_label(img: &d3d8::Image) -> (u32, u32, u32, u32) {
    let (l, r, t) = rose(img);
    let (cx, cy) = ((l + r) / 2, img.h / 2);
    let rad = cy - t;
    let (mut b, mut any) = ((u32::MAX, u32::MAX, 0, 0), false);
    for y in t + rad / 8..cy - rad / 5 {
        for x in cx - rad * 3 / 5..cx + rad * 3 / 5 {
            let (pr, pg, pb) = px(img, x, y);
            if pr.min(pg).min(pb) >= 200 {
                b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
                any = true;
            }
        }
    }
    assert!(any, "no label in the rose's top sector of a {}x{} frame", img.w, img.h);
    b
}

/// The label's lines: runs of rows with ink, gaps of at least two blank rows between them.
fn lines(img: &d3d8::Image, b: (u32, u32, u32, u32)) -> usize {
    let ink = |y: u32| (b.0..b.2).any(|x| { let (r, g, bl) = px(img, x, y); r.min(g).min(bl) >= 200 });
    let (mut n, mut blank) = (0, 2);
    for y in b.1..b.3 {
        if ink(y) {
            if blank >= 2 {
                n += 1;
            }
            blank = 0;
        } else {
            blank += 1;
        }
    }
    n
}

fn close(got: f32, want: f32, tol: f32, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: {got} against {want} (tolerance {tol})");
}

#[test]
fn the_rose_is_round_and_centred_at_every_size() {
    let Some(f) = frames() else { return };
    for ((w, h), shots, _) in &f.at {
        let (l, r, t) = rose(shot(shots, "rose"));
        let half_w = (r - l) as f32 / 2.0;
        let rad = (*h / 2 - t) as f32;
        close(half_w, rad, rad * 0.03, &format!("{w}x{h}: half width against the top radius"));
        close((l + r) as f32 / 2.0, *w as f32 / 2.0, 2.0 * *h as f32 / 480.0, &format!("{w}x{h}: centre"));
    }
}

#[test]
fn the_rose_and_its_labels_scale_together() {
    let Some(f) = frames() else { return };
    let base = shot(&f.at[0].1, "rose");
    let (bl, br, bt) = rose(base);
    let label = top_label(base);
    for ((w, h), shots, _) in &f.at[1..] {
        let img = shot(shots, "rose");
        let k = *h as f32 / 480.0;
        let (l, r, t) = rose(img);
        close((r - l) as f32, (br - bl) as f32 * k, 2.0 * k, &format!("{w}x{h}: rose width"));
        close((*h / 2 - t) as f32, (240 - bt) as f32 * k, 2.0 * k, &format!("{w}x{h}: rose radius"));
        let got = top_label(img);
        close((got.3 - got.1) as f32, (label.3 - label.1) as f32 * k, 2.0 * k, &format!("{w}x{h}: label height"));
        close((got.2 - got.0) as f32, (label.2 - label.0) as f32 * k, 3.0 * k, &format!("{w}x{h}: label width"));
    }
}

#[test]
fn the_labels_break_as_at_640x480() {
    let Some(f) = frames() else { return };
    let base = shot(&f.at[0].1, "rose");
    let want = lines(base, top_label(base));
    assert_eq!(want, 2, "Team / Move To at 640x480");
    for ((w, h), shots, _) in &f.at[1..] {
        let img = shot(shots, "rose");
        assert_eq!(lines(img, top_label(img)), want, "{w}x{h}");
    }
}

#[test]
fn at_640x480_the_rose_is_todays() {
    let Some(f) = frames() else { return };
    for name in ["before", "rose"] {
        let (on, off) = (shot(&f.at[0].1, name), shot(&f.off_480, name));
        let differ = on.rgba.chunks(4).zip(off.rgba.chunks(4)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}: pixels that differ at 640x480");
    }
}

#[test]
fn the_rose_hooks_count_their_draws() {
    let Some(f) = frames() else { return };
    let wide = &f.at[2].2;
    assert!(wide["rose_tiles"].as_u64().unwrap_or(0) > 0, "1080: {wide}");
    assert!(wide["rose_texts"].as_u64().unwrap_or(0) > 0, "1080: {wide}");
}
