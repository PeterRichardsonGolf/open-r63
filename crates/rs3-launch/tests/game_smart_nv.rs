//! Night vision with the smart-target layer installed (play bug in mix16: the pad's D-pad up sent key 5
//! and the game did not toggle night vision). A one-frame tap of key 5, as the pad sends it, must turn night
//! vision on and off in Banking House, also with the pad hint key held, and with
//! NumPad2 held in an older profile that still binds it to `SmartShiftHeld` (gone: it kept the team chips up). GPU- and game-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("F7", "SmartTeamRose"), ("NumPad2", "SmartShiftHeld"), ("NumPad3", "SmartPadHint")];

fn changed(a: &d3d8::Image, b: &d3d8::Image) -> f64 {
    let n = a.rgba.len() / 4;
    let c = a.rgba.chunks(4).zip(b.rgba.chunks(4)).filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 30)).count();
    c as f64 / n as f64
}

fn mean(img: &d3d8::Image) -> [f64; 3] {
    let n = (img.rgba.len() / 4) as f64;
    let mut s = [0f64; 3];
    for p in img.rgba.chunks(4) {
        for k in 0..3 {
            s[k] += f64::from(p[k]);
        }
    }
    [s[0] / n, s[1] / n, s[2] / n]
}

#[test]
fn a_one_frame_tap_of_key_5_toggles_night_vision_with_the_smart_target_layer() {
    if let Some(why) = common::skip_reason(true) {
        common::skipped("a_one_frame_tap_of_key_5_toggles_night_vision", &why);
        return;
    }
    let r = common::run_with("smart-nv", include_str!("scripts/smart_nv.txt"), true, (640, 480), BINDS);
    let shot = |n: &str| r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1.clone();
    let (a, b, c, d, c2, e) = (shot("a"), shot("b"), shot("c"), shot("d"), shot("c2"), shot("e"));
    let nv = |img: &d3d8::Image| {
        let m = mean(img);
        m[1] > m[0] + 15.0 && m[1] > m[2] + 15.0
    };
    assert!(nv(&b) && changed(&a, &b) > 0.3, "key 5 turns night vision on: a->b changed {:.2}, mean {:?}", changed(&a, &b), mean(&b));
    assert!(!nv(&c) && changed(&b, &c) > 0.3, "and off again: b->c changed {:.2}, mean {:?}", changed(&b, &c), mean(&c));
    assert!(nv(&d), "with the pad hint key held (NumPad3): mean {:?}", mean(&d));
    assert!(!nv(&c2), "off again with it held: mean {:?}", mean(&c2));
    assert!(nv(&e), "with an old profile's SmartShiftHeld key held too (NumPad2): mean {:?}", mean(&e));
}
