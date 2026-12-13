//! The LB pick (fix 2 of the review): what the crosshair is on is what gets selected, and with the pad
//! the aim of the tap, not of the command a double-tap window later.
//!
//! Banking House at 800x600, the player's view turned with mouse deltas calibrated on the Red team's
//! tags (see the script). F5 is `SmartCommand` (what the mouse button or an LB tap sends), F4
//! `SmartAim` (what the pad presses at the tap). Game-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("F5", "SmartCommand"), ("F4", "SmartAim")];

#[test]
fn the_pick_is_what_the_crosshair_is_on_and_the_tap_sample_wins_over_a_later_aim() {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("the_pick_is_what_the_crosshair_is_on", &why);
        return;
    }
    let r = common::run_with("smart-cmds-pick", include_str!("scripts/smart_cmds_pick.txt"), false, (640, 480), BINDS);
    let toggles = r.lines("group toggle: ray from");
    assert!(!toggles.is_empty(), "no pick at all:\n{}", r.lines("[SmartTarget]").join("\n"));
    // The first command: Red 1 (Heavy6).
    assert!(toggles[0].contains("picked Bank.R6RainbowHeavy6"), "aimed at Red 1: {}", toggles[0]);
    // The ray of the pick is logged: eye, direction, the actor hit.
    assert!(toggles[0].contains("hit Bank.R6RainbowHeavy6"), "the ray hit the operative: {}", toggles[0]);
    // The second: the sample taken at the tap (Red 2, Heavy8), though the view had turned away.
    assert_eq!(toggles.len(), 2, "{toggles:?}");
    assert!(toggles[1].contains("picked Bank.R6RainbowHeavy8"), "the tap's sample, not the later aim: {}", toggles[1]);
    assert!(!r.lines("aim snapshot: ray from").is_empty(), "the sample was taken");
    let sel = r.lines("group: selected");
    assert_eq!(sel.len(), 2, "{sel:?}");
}
