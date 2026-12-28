//! An order menu that is open while the window loses the focus gives no order, with nothing bound to its cancel key:
//! the eight-way wheel with an entry focused, the player's door rose with "Open" chosen, and the order list, which a
//! click would pick from when the focus is back. Banking House. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F7", "SmartCmdWheel"), ("F6", "CmdFaceDoor_EX"), ("F8", "SmartTeamRose"), ("F2", "CmdBreachSetup_EX"), ("V", "CmdBreachProbe_EX")];

fn run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_focus", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("smart-focus", include_str!("scripts/smart_focus.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

fn dump(r: &common::Run) -> String {
    r.log.lines().filter(|l| ["[Cmd]", "[SmartTarget]", "[BreachTest]"].iter().any(|t| l.contains(t))).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_menu_that_loses_the_focus_gives_no_order() {
    let Some(r) = run() else { return };
    let log = dump(r);
    assert!(log.contains("wheel focus 2 "), "the wheel had no entry focused:\n{log}");
    assert!(log.contains("wheel cancel"), "the wheel was not cancelled:\n{log}");
    assert_eq!(log.matches("player door rose opened at").count(), 2, "{log}");
    assert_eq!(log.matches("[Cmd] list open").count(), 1, "{log}");
    assert!(!log.contains("[Cmd] order "), "an order went out:\n{log}");
    let deg: Vec<&str> = r.lines("[BreachTest] probe status=").iter().filter_map(|l| l.split("door_deg=").nth(1)).map(|v| v.split(' ').next().unwrap()).collect();
    assert_eq!(deg.len(), 3, "{log}");
    assert_eq!(deg[..2], ["0", "0"], "the door rose's entry was carried out when the focus went:\n{log}");
    assert_ne!(deg[2], "0", "the same choice does open the door when the key is let go:\n{log}");
}
