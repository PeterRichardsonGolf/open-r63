//! The 8-way door wheel in play (modern commands, phase 1;), headless in Banking House
//! at 1920x1080 on the GPU. `CmdFaceDoor_EX` (F6) faces the nearest closed door; the wheel key (F7 bound to
//! `SmartCmdWheel`, the old team-key behaviour since the command list took the team key)
//! opens the wheel there; mouse travel points it; the release fires a stock door order through the
//! game's own team request. Logged as `[Cmd] ...` (docs/devenv.md). Game- and GPU-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F7", "SmartCmdWheel"), ("F6", "CmdFaceDoor_EX")];

fn flow() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_smart_cmd_wheel_flow", &why);
            return None;
        }
        Some(common::run_full("smart-cmd-wheel-flow", include_str!("scripts/smart_cmd_wheel_flow.txt"), true, (640, 480), BINDS, Some((1920, 1080))))
    })
    .as_ref()
}

fn cmd(r: &common::Run) -> Vec<&str> {
    r.lines("[Cmd]")
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

fn diff(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap()
}

#[test]
fn the_team_key_on_a_door_opens_the_eight_way_wheel_with_stock_orders() {
    let Some(r) = flow() else { return };
    let log = cmd(r).join("\n");
    assert!(log.contains("test face door="), "no door faced:\n{log}");
    assert!(log.contains("wheel open door="), "the wheel never opened:\n{log}");
    assert!(log.contains("labels=0=Open 1=Stack Up 2=Open & Clear"), "not the stock door layout:\n{log}");
}

#[test]
fn a_flick_and_release_sends_the_stock_order_to_the_door() {
    let Some(r) = flow() else { return };
    let log = cmd(r).join("\n");
    assert!(log.contains("wheel focus 2 Open & Clear"), "right did not focus Open & Clear:\n{log}");
    assert!(log.contains("order=Open & Clear action=2 sub=-1 zulu=False"), "no Open & Clear order:\n{log}");
    let hud = r.lines("[SmartTarget] hud:");
    assert!(hud.iter().any(|l| l.contains(": Open & Clear")), "no caption for the order (captions are on by default): {hud:?}");
}

/// Banking House's default team carries smoke only: a grenade order with one carried type has a
/// one-entry submenu, which fires that entry directly under the stock parent label (rose standard). The
/// stock sub-positions of a full submenu are the self-test rows in game_smart_cmd_wheel.rs.
#[test]
fn a_grenade_order_with_one_carried_type_fires_it_directly() {
    let Some(r) = flow() else { return };
    let log = cmd(r).join("\n");
    assert!(log.contains("wheel focus 6 Open, Grenade & Clear"), "left did not focus the grenade order:\n{log}");
    assert!(log.contains("order=Open, Grenade & Clear: Smoke Grenade action=4 sub=12"), "no direct smoke order:\n{log}");
}

/// A team with no grenades left has no grenade sectors: they hide, the others keep their places.
#[test]
fn grenade_sectors_hide_when_the_team_has_none() {
    let Some(r) = flow() else { return };
    let empties: Vec<&str> = cmd(r).into_iter().filter(|l| l.contains("wheel open") && l.contains("gear=0 ")).collect();
    if empties.is_empty() {
        eprintln!("SKIPPED: the team still carried a grenade at every open (the self-test row `door closed none` covers the rule)");
        return;
    }
    for l in empties {
        assert!(l.contains(" 4= 5= 6= "), "grenade sectors shown with no grenades: {l}");
    }
}

#[test]
fn a_release_with_nothing_focused_sends_nothing() {
    let Some(r) = flow() else { return };
    let lines = cmd(r);
    let last_open = lines.iter().rposition(|l| l.contains("wheel open")).expect("a wheel open");
    let after = &lines[last_open..];
    assert!(after.iter().any(|l| l.contains("wheel cancel")), "no cancel:\n{}", after.join("\n"));
    assert!(!after.iter().any(|l| l.contains("order=")), "an order after a bare release:\n{}", after.join("\n"));
}

/// Draft look (draft look): the focused segment fills with the team colour, a plain one is
/// tinted lightly, an empty one is barely drawn. Sample points at the ring's mid radius (153 px at 1080
/// lines), in the canvas the wheel logged (`wheel drawn size=WxH`), mapped onto the shot.
#[test]
fn the_wheel_draws_focused_plain_and_empty_sectors_differently() {
    let Some(r) = flow() else { return };
    let shot = |n: &str| r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1.clone();
    let (closed, open) = (shot("closed"), shot("open"));
    let size = cmd(r).iter().find_map(|l| l.split("wheel drawn size=").nth(1)).expect("the wheel never drew").split(' ').next().unwrap().to_string();
    let (w, h) = size.split_once('x').map(|(a, b)| (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap())).unwrap();
    let (sx, sy) = (open.w as f32 / w, open.h as f32 / h);
    let k = h / 1080.0;
    let at = |deg: f32| {
        let a = deg.to_radians();
        let (x, y) = (w / 2.0 + 153.0 * k * a.sin(), h / 2.0 - 153.0 * k * a.cos());
        ((x * sx) as u32, (y * sy) as u32)
    };
    let d = |deg: f32| {
        let (x, y) = at(deg);
        diff(px(&open, x, y), px(&closed, x, y))
    };
    let (focused, plain, empty) = (d(90.0), d(180.0), d(135.0));
    assert!(focused > 80, "the focused sector is not filled: {focused} at {:?} (see .run/tests/smart-cmd-wheel-flow/open.png)", at(90.0));
    assert!(plain > 12 && plain < focused, "the plain sector: {plain} vs focused {focused}");
    assert!(empty < plain, "the empty sector is drawn like a live one: {empty} vs plain {plain}");
}
