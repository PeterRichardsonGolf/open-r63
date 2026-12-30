//! The cascade at 640x480 and other view sizes: small mode (the root shrinks to a digit rail, short forms), the real font's widths, and the
//! crosshair keep-out. Geometry comes from `[Cmd] cascade drawn ...`, the fit from `[Cmd] cascade fit ...`
//! (the test aid `bFitCheck`, once per open). Game- and GPU-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F7", "SmartTeamRose"), ("F6", "CmdFaceDoor_EX")];

fn run_at(cell: &'static OnceLock<Option<common::Run>>, name: &str, size: (u32, u32)) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_smart_cascade_480", &why);
            return None;
        }
        Some(common::run_full_ini(name, include_str!("scripts/cascade_480.txt"), true, (640, 480), BINDS, Some(size), Some(common::FIT_CHECK)))
    })
    .as_ref()
}

fn at480() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "cascade-480", (640, 480))
}

fn field(line: &str, key: &str) -> i64 {
    let pat = format!(" {key}=");
    let i = line.find(&pat).unwrap_or_else(|| panic!("no {key} in {line}")) + pat.len();
    line[i..].split(' ').next().unwrap().trim().parse().unwrap_or_else(|e| panic!("{key} in {line}: {e}"))
}

fn flag(line: &str, key: &str) -> bool {
    line.split(&format!(" {key}=")).nth(1).and_then(|s| s.split(' ').next()) == Some("True")
}

fn drawn(r: &common::Run) -> String {
    r.lines("[Cmd] cascade drawn ").first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no cascade drawn:\n{}", r.lines("[Cmd]").join("\n")))
}

#[test]
fn the_480_cascade_is_small_with_the_rail() {
    let Some(r) = at480() else { return };
    let d = drawn(r);
    assert!(flag(&d, "small"), "{d}");
    assert_eq!(field(&d, "x2"), 41, "{d}");
    assert!(field(&d, "x3") + field(&d, "w3") <= 300, "{d}");
}

#[test]
fn every_label_fits_in_the_real_font() {
    let Some(r) = at480() else { return };
    let fit = r.lines("[Cmd] cascade fit ");
    assert!(fit.iter().any(|l| l.contains("size=640x480") && l.trim_end().ends_with("ok=True")), "{fit:?}\n{}", r.lines("cascade overlap").join("\n"));
    assert!(r.lines("[Cmd] cascade overlap").is_empty(), "{}", r.lines("cascade overlap").join("\n"));
}

/// the doorway caption ("Step out of the doorway" in the longest team word) fits the caption box
/// at 640x480 in the caption font.
#[test]
fn the_doorway_caption_fits_at_640x480() {
    let Some(r) = at480() else { return };
    let fit = r.lines("[Cmd] caption fit ");
    assert!(
        fit.iter().any(|l| l.contains("size=640x480") && l.contains("Step_out_of_the_doorway") && l.trim_end().ends_with("ok=True")),
        "{fit:?}"
    );
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

/// Three columns open at 480 leave the crosshair (x 304-319, y 236-244) as it was.
#[test]
fn the_crosshair_is_clear_with_three_columns() {
    let Some(r) = at480() else { return };
    let shot = |n: &str| r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1.clone();
    let (a, b) = (shot("hot-480"), shot("closed-480"));
    for y in 236..=244 {
        for x in 304..=319 {
            let (p, q) = (px(&a, x, y), px(&b, x, y));
            assert!((0..3).all(|i| (p[i] - q[i]).abs() <= 8), "the cascade covers the crosshair at ({x},{y}): {p:?} vs {q:?}");
        }
    }
}

/// Review Focus 3: other view sizes; small mode as the layout's rule predicts, every label fits.
#[test]
fn every_label_fits_in_the_real_font_at_each_resolution() {
    static R720: OnceLock<Option<common::Run>> = OnceLock::new();
    static R768: OnceLock<Option<common::Run>> = OnceLock::new();
    static R600: OnceLock<Option<common::Run>> = OnceLock::new();
    static R1440: OnceLock<Option<common::Run>> = OnceLock::new();
    for (cell, name, size) in [
        (&R720, "cascade-1280x720", (1280, 720)),
        (&R768, "cascade-1024x768", (1024, 768)),
        (&R600, "cascade-800x600", (800, 600)),
        (&R1440, "cascade-1440x1080", (1440, 1080)),
    ] {
        let Some(r) = run_at(cell, name, size) else { return };
        let d = drawn(r);
        let (x0, w1, w2, w3, right) = (field(&d, "x0"), field(&d, "w1"), field(&d, "w2"), field(&d, "w3"), field(&d, "right"));
        // The column gap is round(4 * H / 1080).
        let gap = (i64::from(size.1) * 4 + 540) / 1080;
        let want = size.1 < 600 || x0 + w1 + 2 * gap + w2 + w3 > right;
        assert_eq!(flag(&d, "small"), want, "{name}: small mode: {d}");
        assert!(field(&d, "x2") + w2 <= right && field(&d, "x3") + w3 <= right, "{name}: past the crosshair: {d}");
        let fit = r.lines("[Cmd] cascade fit ");
        assert!(fit.iter().any(|l| l.trim_end().ends_with("ok=True")), "{name}: {fit:?}\n{}", r.lines("cascade overlap").join("\n"));
    }
}
