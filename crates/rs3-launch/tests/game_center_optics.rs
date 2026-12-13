//! CenterOptics in a real mission: vanilla Training > Room Clearing 1 with the mission mode at
//! 1920x1080, once with `center_optics` off (the stock picture) and once on. The shots:
//!
//! - `scope`: the MP5A4 with the AUG's scope overlay (`Inventory_t.Scope.ScopeBlurTex_Aug`) up,
//!   and `noscope`, the same zoomed view without the overlay. Their ratio is the overlay alone,
//!   whose central ring is drawn about the centre of its 512x512 texture. Its darkness
//!   centroid, in pixel-index coordinates (the screen centre is 959.5, 539.5), is 1.7 px right
//!   of and 0.9 px below the centre stock (the 511-texel source rect on a 1920x1080 quad: 512 /
//!   511 of the texture across the screen puts texel 256 at 960 + 1.9 and 540 + 1.1), and on the
//!   centre once the source rect is one texel larger.
//! - `nv`: the night-vision cone. Its edge, found as the point where each row and column
//!   reaches a fraction of the lit picture beside it, moves half a pixel left and up (the median
//!   of the paired edge differences between the two runs' shots) with the half-pixel world
//!   translation.
//!
//! GPU- and game-gated.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::center_optics::{self, Stats};
use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};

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

/// The overlay's own ini files: the game's, windowed, with the mission resolution at 1920x1080.
fn seed_overlay(game: &Path, overlay: &Path) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("R6ScreenSizeX", "1920"), ("R6ScreenSizeY", "1080")]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

struct Run {
    shots: HashMap<String, d3d8::Image>,
    stats: Option<Stats>,
}

fn run(on: bool) -> Run {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/center-optics-{}", if on { "on" } else { "off" }));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/center_optics_mission.txt")).unwrap();
    let stats = Arc::new(Mutex::new(None));
    let seen = stats.clone();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.center_optics = on;
    // CenterOptics alone: the widescreen HUD would confine the same overlays and cone
    // (`game_hud_wide_optics.rs` runs the two together).
    cfg.settings.widescreen_hud = false;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| *seen.lock().unwrap() = center_optics::stats(m)));
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    let mut shots = HashMap::new();
    // Every shot is kept beside the overlay, for a look when a measurement fails.
    for (frame, name) in &script.shots {
        let (_, img) = out.screenshots.iter().find(|(f, _)| f == frame).expect("the shot");
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), img).unwrap();
        shots.insert(name.clone(), img.clone());
    }
    let stats = *stats.lock().unwrap();
    Run { shots, stats }
}

fn luma(img: &d3d8::Image, x: u32, y: u32) -> f32 {
    let p = &img.rgba[((y * img.w + x) * 4) as usize..][..4];
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

/// The darkness centroid of the scope's central ring, in pixel-index coordinates: the weights
/// are `1 - scope / noscope` where that is over 0.35, within 55 x 50 px of the screen centre.
/// `noscope` is the same view without the overlay, so the scene cancels.
fn ring_centre(scope: &d3d8::Image, noscope: &d3d8::Image) -> (f32, f32) {
    let (cx, cy) = (scope.w / 2, scope.h / 2);
    let (mut sw, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32);
    for y in cy - 50..cy + 50 {
        for x in cx - 55..cx + 55 {
            let base = luma(noscope, x, y);
            if base <= 25.0 {
                continue;
            }
            let w = 1.0 - luma(scope, x, y) / base;
            if w > 0.35 {
                (sw, sx, sy) = (sw + w, sx + w * x as f32, sy + w * y as f32);
            }
        }
    }
    assert!(sw > 100.0, "the scope's ring is drawn (weight {sw})");
    (sx / sw, sy / sw)
}

/// Where a profile that runs from dark (outside) inwards reaches `frac` of the lit level beside
/// the edge, by linear interpolation.
fn edge(prof: &[f32], frac: f32) -> Option<f32> {
    let first = prof.iter().position(|&v| v >= 40.0)?;
    if first == 0 || prof.len() < first + 12 + 30 {
        return None;
    }
    let mut inner: Vec<f32> = prof[first + 12..first + 42].to_vec();
    inner.sort_by(f32::total_cmp);
    let t = frac * inner[inner.len() / 2];
    if t < 15.0 {
        return None;
    }
    let smooth = |i: usize| (prof[i - 1] + prof[i] + prof[i + 1]) / 3.0;
    (first.saturating_sub(20).max(1)..first + 30).find_map(|i| {
        let (a, b) = (smooth(i), smooth(i + 1));
        (a < t && t <= b).then(|| i as f32 + (t - a) / (b - a))
    })
}

/// How far the night-vision cone's edge moved between two shots of the same view, from the
/// green channel: along each row (left and right edges) and column (top and bottom edges) the
/// edge is where the profile reaches `frac` of the lit level beside it, and the shift is the
/// median of the paired differences, so the scene cancels. Pixels, right and down positive.
fn cone_shift(off: &d3d8::Image, on: &d3d8::Image, frac: f32) -> (f32, f32) {
    let g = |img: &d3d8::Image, x: u32, y: u32| f32::from(img.rgba[((y * img.w + x) * 4 + 1) as usize]);
    let (w, h) = (off.w, off.h);
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    // One edge in both shots: the profile from the outside in, then the sign that makes
    // "moved toward the screen's origin" negative.
    let pair = |at: &dyn Fn(&d3d8::Image, u32) -> f32, n: u32, from_far: bool| {
        let (a, b): (Vec<f32>, Vec<f32>) =
            ((0..n).map(|i| at(off, i)).collect(), (0..n).map(|i| at(on, i)).collect());
        let d = edge(&b, frac)? - edge(&a, frac)?;
        Some(if from_far { -d } else { d })
    };
    let mut dxs = Vec::new();
    for y in (300..800).step_by(2) {
        dxs.extend(pair(&|i, k| g(i, k, y), w / 2, false));
        dxs.extend(pair(&|i, k| g(i, w - 1 - k, y), w / 2, true));
    }
    let mut dys = Vec::new();
    for x in (700..1250).step_by(2) {
        dys.extend(pair(&|i, k| g(i, x, k), h / 2, false));
        dys.extend(pair(&|i, k| g(i, x, h - 1 - k), h / 2, true));
    }
    assert!(dxs.len() > 100 && dys.len() > 100, "the cone's edges are found ({} rows, {} columns)", dxs.len(), dys.len());
    (median(dxs), median(dys))
}

#[test]
fn the_scope_overlay_and_the_night_vision_cone_land_on_the_screen_centre_at_1080p() {
    if skip() {
        return;
    }
    // The two games run side by side.
    let (off, on) = std::thread::scope(|s| {
        let off = s.spawn(|| run(false));
        let on = s.spawn(|| run(true));
        (off.join().unwrap(), on.join().unwrap())
    });
    for r in [&off, &on] {
        assert_eq!((r.shots["scope"].w, r.shots["scope"].h), (1920, 1080), "the mission's 1920x1080 mode");
    }
    assert!(off.stats.is_none(), "the hooks are not installed with the setting off");
    let stats = on.stats.expect("the hooks are installed");
    assert!(stats.tiles >= 2, "the scope's mask and add tiles were corrected: {stats:?}");
    assert!(stats.cones >= 1, "a night-vision frame was shifted: {stats:?}");

    // The scope ring against the screen centre (959.5, 539.5).
    let (ox, oy) = ring_centre(&off.shots["scope"], &off.shots["noscope"]);
    let (nx, ny) = ring_centre(&on.shots["scope"], &on.shots["noscope"]);
    eprintln!("scope ring centre: stock ({ox:.2}, {oy:.2}), centred ({nx:.2}, {ny:.2}); screen centre (959.5, 539.5)");
    assert!((1.0..=2.4).contains(&(ox - 959.5)), "stock: right of centre by about 1.7 px, not {:.2}", ox - 959.5);
    assert!((0.4..=1.5).contains(&(oy - 539.5)), "stock: below centre by about 0.9 px, not {:.2}", oy - 539.5);
    assert!((nx - 959.5).abs() <= 0.5, "centred: {nx:.2} against 959.5");
    assert!((ny - 539.5).abs() <= 0.5, "centred: {ny:.2} against 539.5");

    // The night-vision cone moves half a pixel left and up (read at two fractions of the lit level).
    let (s3, s5) = (cone_shift(&off.shots["nv"], &on.shots["nv"], 0.3), cone_shift(&off.shots["nv"], &on.shots["nv"], 0.5));
    let (dx, dy) = ((s3.0 + s5.0) / 2.0, (s3.1 + s5.1) / 2.0);
    eprintln!("night-vision cone shift: ({dx:.2}, {dy:.2}) px (fraction 0.3: {s3:?}, 0.5: {s5:?}); half a pixel is -0.5, -0.5");
    assert!((-0.8..=-0.25).contains(&dx), "half a pixel left, not {dx:.2}");
    assert!((-0.8..=-0.2).contains(&dy), "half a pixel up, not {dy:.2}");
}
