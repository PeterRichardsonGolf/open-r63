//! ROE in the team rose (rose UX standard, "Team rose: ROE"), opened on the floor in Banking House
//! with F7 bound to `SmartCmdWheel` (the old team-key behaviour: the game's team rose off doors; the
//! team key itself opens the command list since 2026-12-03). The rose logs its labels
//! when it opens (`[SmartTarget] team rose labels: ...`) and a pick of ROE logs the live mode before
//! and after the game's `RulesOfEngagement()` (`[SmartTarget] ROE pick: A -> B`). Game-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("F7", "SmartCmdWheel")];

#[test]
fn the_floor_rose_has_roe_on_the_left_and_picking_it_cycles_the_teams_mode() {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("the_floor_rose_has_roe_on_the_left", &why);
        return;
    }
    let r = common::run_with("smart-roe", include_str!("scripts/smart_roe.txt"), false, (640, 480), BINDS);
    let dump = r.lines("[SmartTarget]").join("\n");
    let labels = r.lines("[SmartTarget] team rose labels:");
    assert_eq!(labels.len(), 2, "the rose opened twice:\n{dump}");
    let left = |l: &str| l.split_once("labels:").expect("labels").1.split('|').nth(3).expect("four entries").trim().to_string();
    assert_eq!(left(labels[0]), "ROE: Assault", "{}", labels[0]);
    assert_eq!(left(labels[1]), "ROE: Infiltrate", "{}", labels[1]);
    assert!(!labels[0].contains("Hold / Follow"), "ROE replaced Hold / Follow on the floor: {}", labels[0]);
    assert!(labels[0].contains("Cover Here"), "Cover Here keeps the bottom: {}", labels[0]);
    // The team's mode really changed (read from the game's variable, not our label).
    let picks = r.lines("[SmartTarget] ROE pick:");
    assert_eq!(picks.len(), 1, "one pick:\n{dump}");
    assert!(picks[0].contains("Assault -> Infiltrate"), "{}", picks[0]);
}

/// The mod's ROE key (`SmartRoe`, the pad's D-pad up tap away from a door; any
/// key a keyboard player binds): the game's own ROE cycle with the same log as the rose's pick and a
/// caption naming the team and the new mode.
#[test]
fn the_roe_key_cycles_roe_and_captions_it() {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("the_roe_key_cycles_roe_and_captions_it", &why);
        return;
    }
    let r = common::run_with("smart-roe-key", include_str!("scripts/smart_roe_key.txt"), false, (640, 480), &[("NumPad4", "SmartRoe")]);
    let dump = r.lines("[SmartTarget]").join("\n");
    let picks = r.lines("[SmartTarget] ROE pick:");
    assert_eq!(picks.len(), 2, "two presses, two cycles:\n{dump}");
    assert!(picks[0].contains("Assault -> Infiltrate"), "{}", picks[0]);
    assert!(picks[1].contains("Infiltrate -> Recon"), "{}", picks[1]);
    let hud = r.lines("[SmartTarget] hud:");
    assert!(hud.iter().any(|l| l.ends_with(": ROE Infiltrate")), "no caption: {hud:?}");
    assert!(hud.iter().any(|l| l.ends_with(": ROE Recon")), "no caption: {hud:?}");
}
