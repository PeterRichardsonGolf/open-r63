//! A team that is picking a lock is working, not stalled: the Search order's stall rule must leave
//! a door action alone (a re-pick every 14 s restarted the pick for ever, and the lock-pick sound with
//! it). Every door is locked, so the teams must pick. Game-gated: needs `RS3_SMART_TARGET_LAYER`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F5", "SearchTest_EX"), ("F7", "SearchLock_EX"), ("I", "Search_EX")];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_lock", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-lock", include_str!("scripts/search_lock.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn search_lines(r: &common::Run) -> Vec<&str> {
    r.log.lines().filter(|l| l.contains("[Search] search_")).collect()
}

const DOOR_ACTIONS: [&str; 4] = ["LockPickDoor", "PlaceBreachingCharge", "DetonateBreachingCharge", "OpenDoor"];

#[test]
fn a_team_picking_a_lock_is_not_re_picked_and_finishes_the_pick() {
    let Some(r) = mission() else { return };
    let locked = r.lines("[SearchTest] locked");
    assert!(locked.iter().any(|l| l.split_whitespace().any(|w| w.parse::<u32>().is_ok_and(|n| n >= 5))), "{locked:?}");
    let log = search_lines(r);
    let picks: Vec<&&str> =
        log.iter().filter(|l| l.contains("search_action ") && field(l, "state") == Some("LockPickDoor")).collect();
    assert!(!picks.is_empty(), "no team ever picked a lock:\n{}", log.join("\n"));
    for l in log.iter().filter(|l| l.contains("search_stall ")) {
        assert!(
            !field(l, "state").is_some_and(|s| DOOR_ACTIONS.contains(&s)) || field(l, "action") == Some("interrupt"),
            "a door action was re-picked as a stall: {l}"
        );
    }
    let done: Vec<&&str> =
        log.iter().filter(|l| l.contains("search_action_end ") && field(l, "state") == Some("LockPickDoor")).collect();
    assert!(
        done.iter().any(|l| field(l, "door_locked").is_some_and(|v| v.eq_ignore_ascii_case("false"))),
        "no pick finished with the door open:\n{}",
        log.join("\n")
    );
}

/// An action that is cut short (the budget ran out) is logged as an interrupt and leaves the team clean:
/// the leader's state has moved on (the pick's own `EndState` stops the sound), checked in the log.
#[test]
fn an_interrupted_door_action_is_logged_and_the_team_moves_on() {
    let Some(r) = mission() else { return };
    let log = search_lines(r);
    for (i, l) in log.iter().enumerate().filter(|(_, l)| l.contains("action=interrupt")) {
        let team = field(l, "team");
        assert!(
            log[i + 1..].iter().any(|n| n.contains("search_pick") && field(n, "team") == team),
            "team {team:?} was left without a sector after an interrupt: {l}"
        );
    }
}
