//! The 8-way command wheel's pure rules (`SmartTargetWheelRules`), layout (`SmartTargetWheelLayout`) and
//! door entries (`SmartTargetCmdEntries`), logged once at install as `[SmartTarget] wheel-test ...`
//! rows from synthetic cases (docs/devenv.md). Game-gated.
//!
//! Sector angles are clockwise from up, X right and Y down from the hub. "sticky 2 at 24deg" is the
//! point at 24 deg, radius 100 (X = 100 sin 24, Y = -100 cos 24), with sector 2 focused before:
//! sector 2 spans 67.5..112.5 deg, so 24 deg is far outside it; the sticky rows use 66 deg (1.5 deg
//! past the 1/2 border at 67.5, kept) and 63 deg (4.5 deg past, lost).

mod common;

use std::sync::OnceLock;

fn selftest() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cmd_wheel", &why);
            return None;
        }
        Some(common::run_full("smart-cmd-selftest", include_str!("scripts/smart_cmd_selftest.txt"), false, (640, 480), &[], None))
    })
    .as_ref()
}

fn has(r: &common::Run, needle: &str) -> bool {
    r.lines("[SmartTarget]").iter().any(|l| l.contains(needle))
}

fn assert_rows(r: &common::Run, rows: &[&str]) {
    for want in rows {
        assert!(has(r, want), "missing `{want}`:\n{}", r.lines("wheel-test").join("\n"));
    }
}

#[test]
fn the_wheel_rules_pick_sectors_clockwise_from_up_with_sticky_borders() {
    let Some(r) = selftest() else { return };
    assert_rows(
        r,
        &[
            "wheel-test sector 0 -100: 0",
            "wheel-test sector 100 0: 2",
            "wheel-test sector 0 100: 4",
            "wheel-test sector -100 0: 6",
            "wheel-test sector 70 -70: 1",
            "wheel-test sector 20 -20: -1",
            "wheel-test sticky 2 at 66deg: 2",
            "wheel-test sticky 2 at 63deg: 1",
            "wheel-test clamp 300 0: 120 0",
        ],
    );
}

#[test]
fn a_hold_is_0_27_s_and_a_double_tap_is_within_0_4_s() {
    let Some(r) = selftest() else { return };
    assert_rows(
        r,
        &["wheel-test hold 0.26: False", "wheel-test hold 0.27: True", "wheel-test double 0.40: True", "wheel-test double 0.41: False"],
    );
}

/// Layout at the draft visual spec's numbers:
/// labels at radius 236 at 1080 lines, every size scaled by viewH / 1080 (scale logged in thousandths).
#[test]
fn the_layout_scales_by_view_height_and_fits_640x480() {
    let Some(r) = selftest() else { return };
    assert_rows(
        r,
        &[
            "wheel-test layout scale 480: 444",
            "wheel-test layout scale 1080: 1000",
            "wheel-test layout label 0 1920x1080: 960 304",
            "wheel-test layout label 2 1920x1080: 1196 540",
            "wheel-test layout label 0 640x480: 320 135",
            "wheel-test layout label 6 640x480: 215 240",
            "wheel-test layout fits 640x480: True",
        ],
    );
}

/// The door wheel's entries (`SmartTargetCmdEntries`): the stock door orders in the stock rose's
/// directions (up 0, right 2, down 4, left 6), Stack Up up-right, ROE up-left, the grenade submenus
/// listing only carried types, and the stock action / sub-action ids (`eDoorCircumstantialAction`:
/// closed 1..4, open 5..8; grenades Frag 9, Gas 10, Flash 11, Smoke 12). `>` marks a sector whose
/// submenu has two or more entries; a one-entry submenu fires that entry directly under the stock
/// parent label.
#[test]
fn the_door_wheel_keeps_stock_orders_in_stock_directions() {
    let Some(r) = selftest() else { return };
    assert_rows(
        r,
        &[
            "wheel-test door closed all: 0=Open 1=Stack Up 2=Open & Clear 3= 4=Open & Grenade> 5= 6=Open, Grenade & Clear> 7=ROE: Assault",
            "wheel-test door open all: 0=Close 1=Stack Up 2=Clear 3= 4=Grenade> 5= 6=Grenade & Clear> 7=ROE: Assault",
            "wheel-test door closed flash only: 4=Open & Grenade subs=Flash Grenade",
            "wheel-test door closed none: 4= 6=",
            "wheel-test door subs closed all 6: Frag Grenade|Gas Grenade|Flash Grenade|Smoke Grenade",
            "wheel-test door action 2 closed: 2 -1",
            "wheel-test door action 6 closed sub 0 flash only: 4 11",
            "wheel-test door action 4 open sub 1 all: 7 10",
            "wheel-test door action 1 closed: -1 -1",
        ],
    );
}
