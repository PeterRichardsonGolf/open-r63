//! The Search order survives the in-mission restart. The restart resets the level in place: the
//! player gets a new controller and a new SmartTargetCA, and the old ones are destroyed and freed.
//! The Search manager is a level actor and outlived it still holding the old controller, the old
//! CA and its teams' search state, so its next update read freed memory (crashes in play on Embassy
//! and Garage, 2026-11-29/30). The reset must end the search and drop those references; a new
//! order afterwards searches the reset level. The order after the restart is "Search carefully":
//! the teams search at the game's cautious speed and get their own speed back
//! when it is stopped. Game-gated: needs `RS3_SMART_TARGET_LAYER`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F5", "SearchTest_EX"),
    ("F6", "SearchRestart_EX"),
    ("I", "Search_EX"),
    ("O", "SearchCareful_EX"),
    ("P", "SearchStop_EX"),
];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_restart", &why);
            return None;
        }
        common::fixed_fps(12);
        // The run itself failing (a guest crash) fails every test here.
        Some(common::run_with("search-restart", include_str!("scripts/search_restart.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

/// The log from the scripted restart's level reset on (the mission start resets the level too).
fn after_reset(r: &common::Run) -> Vec<&str> {
    let lines: Vec<&str> = r.log.lines().collect();
    let asked = lines.iter().position(|l| l.contains("[SearchTest] restart")).expect("the script asked for the restart");
    let at = asked + lines[asked..].iter().position(|l| l.contains("Resetting Level")).expect("the restart reset the level");
    lines[at..].to_vec()
}

#[test]
fn the_first_search_ran_before_the_restart() {
    let Some(r) = mission() else { return };
    let before: Vec<&str> = r.log.lines().take_while(|l| !l.contains("[SearchTest] restart")).collect();
    assert!(before.iter().any(|l| l.contains("[Search] search_start ")), "{}", r.lines("[Search]").join("\n"));
}

#[test]
fn the_reset_ends_the_search_and_logs_it() {
    let Some(r) = mission() else { return };
    let after = after_reset(r);
    assert!(after.iter().any(|l| l.contains("[Search] search_reset ")), "{}", after.join("\n"));
}

#[test]
fn no_team_searches_between_the_reset_and_the_next_order() {
    let Some(r) = mission() else { return };
    let after = after_reset(r);
    for l in after.iter().take_while(|l| !l.contains("[Search] search_start ")) {
        assert!(
            !(l.contains("[Search] search_state ") && !l.contains(" teams=0 "))
                && !l.contains("[Search] search_pick ")
                && !l.contains("[Search] search_stall "),
            "the old search still ran after the reset: {l}"
        );
    }
}

#[test]
fn a_search_ordered_after_the_restart_searches_the_reset_level() {
    let Some(r) = mission() else { return };
    let after = after_reset(r);
    let start = after.iter().position(|l| l.contains("[Search] search_start ")).unwrap_or_else(|| {
        panic!("no search after the restart:\n{}", after.iter().filter(|l| l.contains("Search")).copied().collect::<Vec<_>>().join("\n"))
    });
    assert!(after[start..].iter().any(|l| l.contains("[Search] search_pick ")), "{}", after[start..].join("\n"));
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

/// SPEED_Cautious in 1.60's `EMovementSpeed` (Blitz 0, Normal 1, Cautious 2).
const CAUTIOUS: &str = "2";

#[test]
fn search_carefully_moves_the_teams_at_cautious_speed() {
    let Some(r) = mission() else { return };
    let after = after_reset(r);
    let start = after.iter().position(|l| l.contains("[Search] search_start ")).expect("a search after the restart");
    assert!(field(after[start], "careful").is_some_and(|c| !c.is_empty()), "{}", after[start]);
    let picks: Vec<&&str> = after[start..].iter().filter(|l| l.contains("[Search] search_pick ")).collect();
    assert!(!picks.is_empty() && picks.iter().all(|l| field(l, "speed") == Some(CAUTIOUS)), "{picks:#?}");
}

#[test]
fn stopping_a_careful_search_gives_each_team_its_speed_back() {
    let Some(r) = mission() else { return };
    let after = after_reset(r);
    let plans: Vec<&&str> = after.iter().filter(|l| l.contains("[Search] search_plan ")).collect();
    let ends: Vec<&&str> = after.iter().filter(|l| l.contains("[Search] search_end ")).collect();
    assert!(!plans.is_empty() && !ends.is_empty(), "{plans:#?}\n{ends:#?}");
    for p in &plans {
        assert_eq!(field(p, "speed"), Some(CAUTIOUS), "{p}");
        let team = field(p, "team");
        let end = ends.iter().find(|e| field(e, "team") == team).unwrap_or_else(|| panic!("team {team:?} never ended: {ends:#?}"));
        assert_eq!(field(end, "speed_restored"), field(p, "speed_was"), "{p}\n{end}");
    }
}
