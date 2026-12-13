//! The pad's Wire Defusal legend keeps its share of the screen's height, like the mod's other HUD text. It is drawn in the SmartTargetText ladder font for the height, a step
//! down while it does not fit one line of the screen. The legend is shot at 640x480 and 1920x1080 (a test aid draws it
//! without a panel) and its ink height compared; the 14pt-at-480 text becomes 36pt at 1080. Game- and GPU-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F8", "CmdDefuseLegend_EX")];

fn run_at(cell: &'static OnceLock<Option<common::Run>>, name: &str, size: (u32, u32)) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_smart_defuse_scale", &why);
            return None;
        }
        Some(common::run_full(name, include_str!("scripts/defuse_scale.txt"), true, (640, 480), BINDS, Some(size)))
    })
    .as_ref()
}

fn at480() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "defuse-scale-640x480", (640, 480))
}

fn at1080() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, "defuse-scale-1920x1080", (1920, 1080))
}

fn shot<'a>(r: &'a common::Run, n: &str) -> &'a d3d8::Image {
    &r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

/// A pixel the legend drew: warm (red over blue, the legend is 255, 230, 150) and much changed from the shot without it.
fn legend_ink(before: [i32; 3], now: [i32; 3]) -> bool {
    let changed: i32 = (0..3).map(|i| (now[i] - before[i]).abs()).sum();
    changed >= 90 && now[0] - now[2] >= 30
}

/// Rows of the legend's band (446..480 of 480 lines) where the legend's ink is, from the first to the last.
fn ink_height(before: &d3d8::Image, now: &d3d8::Image) -> Option<u32> {
    let y0 = now.h * 446 / 480;
    let x0 = now.w * 3 / 10;
    let mut rows = (u32::MAX, 0u32);
    let mut n = 0;
    for y in y0..now.h {
        for x in x0..now.w {
            if legend_ink(px(before, x, y), px(now, x, y)) {
                rows = (rows.0.min(y), rows.1.max(y + 1));
                n += 1;
            }
        }
    }
    eprintln!("legend ink pixels at {}x{}: {n}, rows {}..{}", now.w, now.h, rows.0, rows.1);
    (rows.1 > rows.0 && n >= 20).then(|| rows.1 - rows.0)
}

#[test]
fn the_defuse_legend_keeps_its_640x480_share_of_the_height_at_1080() {
    let (Some(a), Some(b)) = (at480(), at1080()) else { return };
    assert!(a.lines("[Cmd] defuse legend").iter().any(|l| l.contains("True")), "no legend at 480");
    assert!(b.lines("[Cmd] defuse legend").iter().any(|l| l.contains("True")), "no legend at 1080");
    let small = ink_height(shot(a, "before"), shot(a, "legend")).expect("the legend's ink at 640x480");
    let large = ink_height(shot(b, "before"), shot(b, "legend")).expect("the legend's ink at 1920x1080");
    let ratio = large as f32 / small as f32;
    let want = 36.0 / 14.0;
    eprintln!("legend ink: {small} px at 480, {large} px at 1080, ratio {ratio:.2}");
    assert!((ratio - want).abs() <= want * 0.20, "legend {large} px at 1080 against {small} px at 480: {ratio:.2}, want about {want:.2}");
}
