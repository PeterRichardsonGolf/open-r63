//! The mod's HUD text keeps its share of the screen's height. Text that is 14pt at 480 lines is drawn in the R6Font ladder size
//! nearest 14 * height / 480 (ties down), one step smaller while a string does not fit its box. The ROE key's
//! caption is shot at 640x480 and 1920x1080 and its ink compared; the cascade's open logs each CA text site's
//! worst string against its box (`[Cmd] caption fit`, `[Cmd] text fit`). Game- and GPU-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("NumPad4", "SmartRoe"), ("F7", "SmartTeamRose"), ("F6", "CmdFaceDoor_EX")];

fn run_at(cell: &'static OnceLock<Option<common::Run>>, name: &str, size: (u32, u32)) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_smart_text_scale", &why);
            return None;
        }
        Some(common::run_full_ini(name, include_str!("scripts/text_scale.txt"), true, (640, 480), BINDS, Some(size), Some(common::FIT_CHECK)))
    })
    .as_ref()
}

fn at480() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "text-scale-640x480", (640, 480))
}

fn at1080() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "text-scale-1920x1080", (1920, 1080))
}

fn at1440() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "text-scale-2560x1440", (2560, 1440))
}

fn shot<'a>(r: &'a common::Run, n: &str) -> &'a d3d8::Image {
    &r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

/// The caption's ink height in `cap`: rows of its box (DrawHud: 300 x 32 of an 800-wide layout, 118 up from the
/// bottom, centred; a quarter of the box's height of margin above and below) where a pixel is strongly
/// coloured (one channel at least 120 over another) and was not so in `before`.
fn ink_height(before: &d3d8::Image, cap: &d3d8::Image) -> Option<u32> {
    let s = cap.w as f32 / 800.0;
    let (x0, x1) = ((cap.w as f32 / 2.0 - 150.0 * s) as u32, (cap.w as f32 / 2.0 + 150.0 * s) as u32);
    let (y0, y1) = ((cap.h as f32 - 126.0 * s).max(0.0) as u32, ((cap.h as f32 - 78.0 * s) as u32).min(cap.h));
    let coloured = |p: [i32; 3]| p.iter().max().unwrap() - p.iter().min().unwrap() >= 120;
    let mut rows = (u32::MAX, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            if coloured(px(cap, x, y)) && !coloured(px(before, x, y)) {
                rows = (rows.0.min(y), rows.1.max(y + 1));
            }
        }
    }
    (rows.1 > rows.0).then(|| rows.1 - rows.0)
}

#[test]
fn the_caption_keeps_its_640x480_share_of_the_height_at_1080() {
    let (Some(a), Some(b)) = (at480(), at1080()) else { return };
    assert!(b.lines("[SmartTarget] hud:").iter().any(|l| l.contains(": ROE ")), "no ROE caption at 1080");
    let small = ink_height(shot(a, "before"), shot(a, "caption")).expect("the caption's ink at 640x480");
    let large = ink_height(shot(b, "before"), shot(b, "caption")).expect("the caption's ink at 1920x1080");
    let ratio = large as f32 / small as f32;
    let want = 36.0 / 14.0;
    eprintln!("caption ink: {small} px at 480, {large} px at 1080, ratio {ratio:.2}");
    assert!((ratio - want).abs() <= want * 0.15, "caption {large} px at 1080 against {small} px at 480: {ratio:.2}, want about {want:.2}");
}

fn field(line: &str, key: &str) -> i64 {
    let pat = format!(" {key}=");
    let i = line.find(&pat).unwrap_or_else(|| panic!("no {key} in {line}")) + pat.len();
    line[i..].split(' ').next().unwrap().trim().parse().unwrap_or_else(|e| panic!("{key} in {line}: {e}"))
}

/// The longest caption (the doorway caption in the widest team word) fits its box, both ways, in the font
/// it is drawn in, at 480, 1080 and 1440 lines.
#[test]
fn the_longest_caption_fits_its_box_at_each_height() {
    for r in [at480(), at1080(), at1440()] {
        let Some(r) = r else { return };
        let fit = r.lines("[Cmd] caption fit ");
        let l = fit.first().unwrap_or_else(|| panic!("no caption fit:\n{}", r.lines("[Cmd]").join("\n")));
        assert!(l.contains("Step_out_of_the_doorway"), "{l}");
        assert!(field(l, "w") <= field(l, "box") && field(l, "h") <= field(l, "boxh"), "{l}");
        assert!(l.trim_end().ends_with("ok=True"), "{l}");
    }
}

/// Every CA text site's font is the ladder's pick for the height (one step smaller only where its worst
/// string does not fit), and its worst string fits its box.
#[test]
fn every_ca_text_site_follows_the_ladder_and_fits() {
    for (r, lines) in [(at480(), 480), (at1080(), 1080), (at1440(), 1440)] {
        let Some(r) = r else { return };
        let fit = r.lines("[Cmd] text fit ");
        for site in ["caption", "status", "fast_arm", "fast_rose", "tag", "defuse_legend", "rose_label"] {
            let l = fit
                .iter()
                .find(|l| l.contains(&format!(" site={site} ")))
                .unwrap_or_else(|| panic!("{lines}: no text fit for {site}:\n{}", fit.join("\n")));
            assert!(l.trim_end().ends_with("ok=True"), "{lines}: {l}");
            let want = match lines {
                480 => 14,
                _ => 36,
            };
            assert_eq!(field(l, "ladder"), want, "{lines}: {site}'s ladder pick: {l}");
            assert!(field(l, "pt") <= want, "{lines}: {site} drawn above its ladder pick: {l}");
        }
    }
}
