//! The command wheel's final-review fixes (2026-12-03), headless in Banking House:
//! - I3: an armed Stack & Check is cancelled by a later order;
//! - I2: a door that changes state while the wheel is up relabels the wheel to its live state;
//! - I1: death closes the wheel, and a release afterwards sends nothing.
//!
//! Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F4", "SmartAim"), ("F5", "SmartCommand"), ("F6", "CmdFaceDoor_EX"), ("F7", "SmartCmdWheel"), ("F9", "CmdOpenWheelDoor_EX")];

fn run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cmd_fixes", &why);
            return None;
        }
        // A fixed 1/60 s a frame: on the host's clock a busy test machine ran ~30 ms frames, and the first scene's
        // Open & Clear had the team open the next scene's door before its wheel (the wheel then fell back to the
        // team rose).
        common::fixed_fps(60);
        Some(common::run_full("smart-cmd-fixes", include_str!("scripts/smart_cmd_fixes.txt"), false, (640, 480), BINDS, None))
    })
    .as_ref()
}

/// The death scene in a run of its own.
fn death_run() -> Option<common::Run> {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("game_smart_cmd_fixes", &why);
        return None;
    }
    common::fixed_fps(60);
    Some(common::run_full("smart-cmd-death", include_str!("scripts/smart_cmd_death.txt"), false, (640, 480), BINDS, None))
}

fn cmd(r: &common::Run) -> Vec<&str> {
    r.lines("[Cmd]")
}

#[test]
fn a_later_order_cancels_an_armed_stack_and_check() {
    let Some(r) = run() else { return };
    let lines = cmd(r);
    let log = lines.join("\n");
    assert!(log.contains("check cancelled"), "the wheel's order did not cancel the armed check:\n{log}");
    let first_order = lines.iter().position(|l| l.contains("order=Open & Clear")).expect("the Open & Clear order");
    let second_open = lines.iter().skip(first_order).position(|l| l.contains("test face door=")).map(|p| p + first_order).unwrap_or(usize::MAX);
    let between: Vec<&&str> = lines.iter().take(second_open).skip(first_order).filter(|l| l.contains("stack_check")).collect();
    assert!(between.is_empty(), "the cancelled check still ran: {between:?}");
}

#[test]
fn a_door_that_opens_while_the_wheel_is_up_relabels_it() {
    let Some(r) = run() else { return };
    let log = cmd(r).join("\n");
    assert!(log.contains("wheel relabel") && log.contains("closed=False"), "no relabel on the door's swing:\n{log}");
    assert!(log.contains("order=Clear action=6"), "the open-door order was not sent after the swing:\n{log}");
}

#[test]
fn death_closes_the_wheel_and_a_later_release_sends_nothing() {
    let Some(r) = death_run() else { return };
    let lines = cmd(&r);
    let last_open = lines.iter().rposition(|l| l.contains("wheel open")).expect("a wheel open");
    let after = &lines[last_open..];
    assert!(after.iter().any(|l| l.contains("wheel closed: dead")), "death did not close the wheel:\n{}", after.join("\n"));
    assert!(!after.iter().any(|l| l.contains("order=")), "an order after death:\n{}", after.join("\n"));
}
