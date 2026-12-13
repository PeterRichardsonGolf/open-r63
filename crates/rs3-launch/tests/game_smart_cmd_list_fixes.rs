//! The command list's final-review fixes (2026-12-03), headless in Banking House: the pad hint key reaches the mod
//! while the list is up; releases pass through the list; a click off the panel fires nothing; an Action hold
//! running when the list opens is dropped. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F7", "SmartTeamRose"), ("NumPad3", "SmartPadHint"), ("F8", "CmdFireState_EX")];

fn run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cmd_list_fixes", &why);
            return None;
        }
        Some(common::run_full("smart-cmd-list-fixes", include_str!("scripts/smart_cmd_list_fixes.txt"), false, (640, 480), BINDS, None))
    })
    .as_ref()
}

/// The `[Cmd]` lines from the n-th `list open` (0-based) up to the next one.
fn scene(r: &common::Run, n: usize) -> Vec<&str> {
    let lines = r.lines("[Cmd]");
    let opens: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains("list open")).map(|(i, _)| i).collect();
    let from = *opens.get(n).unwrap_or_else(|| panic!("no list open #{n}:\n{}", lines.join("\n")));
    let to = opens.get(n + 1).copied().unwrap_or(lines.len());
    lines[from..to].to_vec()
}

#[test]
fn the_pad_hint_pressed_with_the_list_up_makes_escape_go_back() {
    let Some(r) = run() else { return };
    let s = scene(r, 0);
    let j = s.join("\n");
    let back = s.iter().position(|l| l.contains("list back")).unwrap_or_else(|| panic!("Escape with the pad did not go back:\n{j}"));
    let close = s.iter().position(|l| l.contains("list close escape")).unwrap_or_else(|| panic!("no close:\n{j}"));
    assert!(back < close, "{j}");
}

#[test]
fn a_fire_release_with_the_list_up_reaches_the_game() {
    let Some(r) = run() else { return };
    let s = scene(r, 1).join("\n");
    assert!(s.contains("test fire=0"), "the fire button's release never reached the game:\n{s}");
}

#[test]
fn a_click_off_the_panel_fires_nothing() {
    let Some(r) = run() else { return };
    let s = scene(r, 2).join("\n");
    assert!(!s.contains("list fire") && !s.contains("order="), "a click off the panel fired:\n{s}");
    assert!(s.contains("list close escape"), "the list did not stay up:\n{s}");
}

#[test]
fn an_action_hold_running_when_the_list_opens_is_dropped() {
    let Some(r) = run() else { return };
    let s = scene(r, 3).join("\n");
    assert!(s.contains("list: action hold dropped"), "the hold went on under the list:\n{s}");
    assert!(s.contains("list close escape"), "the list did not stay up:\n{s}");
}
