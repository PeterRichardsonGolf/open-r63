//! The group's selection tags, rendered: a box with its number over each selected operator.
//! A scene on the GPU at 1920x1080 (our mode), the Red team selected; the shot must show, for
//! every tag the mod logs (`tag <n> <pawn> box x y w h`), a box edge in the team colour and white
//! digit pixels inside the box. Our play marks showed the boxes without their digits, which a
//! test of the source text could not see. Game- and GPU-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("J", "SelectTeam2_EX"), ("X", "NoHUD_EX"), ("B", "Debug_EX")];

/// One logged tag: its number and box (x, y, w, h) in screen pixels.
fn tags(log: &[&str]) -> Vec<(u32, [f32; 4])> {
    let mut out: Vec<(u32, [f32; 4])> = Vec::new();
    for l in log {
        let Some(rest) = l.split("[SmartTarget] debug tag ").nth(1) else { continue };
        let w: Vec<&str> = rest.split_whitespace().collect();
        // "<n> box x y w h"
        let f = |i: usize| w[2 + i].parse::<f32>().unwrap();
        out.push((w[0].parse().unwrap(), [f(0), f(1), f(2), f(3)]));
    }
    out
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
}

/// White pixels (the digit) strictly inside the box, and edge-coloured pixels just outside it.
fn measure(img: &d3d8::Image, b: [f32; 4]) -> (u32, u32) {
    let (x0, y0, w, h) = (b[0] as u32, b[1] as u32, b[2] as u32, b[3] as u32);
    let mut white = 0;
    for y in y0 + 3..(y0 + h).saturating_sub(3).min(img.h) {
        for x in x0 + 3..(x0 + w).saturating_sub(3).min(img.w) {
            let p = px(img, x, y);
            if p.iter().all(|c| *c > 140) {
                white += 1;
            }
        }
    }
    // The edge: a 2*k px ring of the team colour around the box; it is not black and not the scene's
    // dark interior. The box is logged a few frames before the shot and its Y is truncated, so the
    // ring sits a pixel or two either way of `y0`: take the best row of a band across it, counting
    // pixels bright in one channel.
    let mut edge = 0;
    for y in y0.saturating_sub(6)..(y0 + 2).min(img.h) {
        let row = (x0..(x0 + w).min(img.w)).filter(|&x| px(img, x, y).iter().any(|c| *c > 120)).count() as u32;
        edge = edge.max(row);
    }
    (white, edge)
}

/// Pixels strictly inside the box that are white in both `a` and `b`.
fn still_white(a: &d3d8::Image, b: &d3d8::Image, r: [f32; 4]) -> u32 {
    let (x0, y0, w, h) = (r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32);
    let white = |img: &d3d8::Image, x, y| px(img, x, y).iter().all(|c| *c > 140);
    let mut n = 0;
    for y in y0 + 3..(y0 + h).saturating_sub(3).min(a.h) {
        for x in x0 + 3..(x0 + w).saturating_sub(3).min(a.w) {
            if white(a, x, y) && white(b, x, y) {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn every_logged_tag_box_holds_its_digit_in_the_rendered_frame() {
    if let Some(why) = common::skip_reason(true) {
        common::skipped("every_logged_tag_box_holds_its_digit_in_the_rendered_frame", &why);
        return;
    }
    // Fixed game time per frame: the tags logged at the dump and the shot three frames later stay put.
    common::fixed_fps(60);
    let r = common::run_full("smart-cmds-tags", include_str!("scripts/smart_cmds_tags.txt"), true, (640, 480), BINDS, Some((1920, 1080)));
    let dumps = r.lines("[SmartTarget] debug tag ");
    // The dump just before the `tags` shot (the first one; the second is after NoHUD_EX).
    let n = dumps.iter().filter(|l| l.contains(" tag 1 ")).count();
    assert!(n >= 1, "{:?}", r.lines("[SmartTarget]"));
    let first_group = &dumps[..dumps.len() / n.max(1)];
    let logged = tags(first_group);
    assert!(!logged.is_empty(), "no tag drawn:\n{}", r.lines("[SmartTarget]").join("\n"));
    let (_, shot) = r.shots.iter().find(|(n, _)| n == "tags").expect("the `tags` shot");
    assert_eq!((shot.w, shot.h), (1920, 1080), "the mission mode");
    for (n, b) in &logged {
        let (white, edge) = measure(shot, *b);
        assert!(white >= 6, "tag {n} (box {b:?}) has no digit in the frame: {white} white pixels (see .run/tests/smart-cmds-tags/tags.png)");
        assert!(edge >= (b[2] as u32) / 2, "tag {n} has no coloured edge: {edge}");
    }
    // NoHUD_EX: the same scene with the tags off shows no digit where they were. Only the digit's own
    // pixels (white in the `tags` shot, on a test machine's dark backing) are looked at: a tag in the ladder's
    // font for 1080 lines (36pt, SmartTargetText) is large enough to sit over bright scenery.
    let (_, hidden) = r.shots.iter().find(|(n, _)| n == "hidden").expect("the `hidden` shot");
    for (n, b) in &logged {
        let left = still_white(shot, hidden, *b);
        assert!(left < 6, "tag {n} still drawn after NoHUD_EX: {left}");
    }
}
