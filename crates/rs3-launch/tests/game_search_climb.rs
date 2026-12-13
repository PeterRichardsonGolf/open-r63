//! A team's "climbing a ladder" flag left set with nobody on a ladder (what a cut-short climb leaves; it
//! made the game skip the team's door entries and held its leader in HoldPosition, so every Search
//! re-pick failed) is cleared by the Search order, and the order does not keep re-picking against it.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F5", "SearchTest_EX"), ("F8", "SearchClimbFlag_EX"), ("I", "Search_EX")];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_climb", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-climb", include_str!("scripts/search_climb.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

#[test]
fn a_climbing_flag_with_nobody_on_a_ladder_is_cleared_for_both_teams() {
    let Some(r) = mission() else { return };
    let set = r.lines("[SearchTest] climb flag set on team");
    assert!(set.len() >= 2, "the scaffold set the flag on {} teams", set.len());
    let log: Vec<&str> = r.log.lines().filter(|l| l.contains("[Search] search_")).collect();
    // Each team's flag was cleared by the order, or the team really was on a ladder when the scaffold set it
    // (the game's own end of that climb then cleared it): either way it is not left set.
    for team in ["2", "3"] {
        assert!(
            log.iter().any(|l| (l.contains("search_climb_clear") || (l.contains("search_action ") && field(l, "state") == Some("Ladder")))
                && field(l, "team") == Some(team)),
            "team {team}'s flag was never cleared:\n{}",
            log.join("\n")
        );
    }
    assert!(log.iter().any(|l| l.contains("search_climb_clear")), "the order never cleared a stuck flag:\n{}", log.join("\n"));
}

#[test]
fn no_stall_is_called_while_a_team_is_flagged_climbing_with_nobody_on_a_ladder() {
    let Some(r) = mission() else { return };
    let flagged: Vec<&str> =
        r.log.lines().filter(|l| l.contains("search_stall_detail") && field(l, "climbing") == Some("True")).collect();
    assert!(flagged.len() <= 1, "teams stalled against a stuck flag {} times:\n{}", flagged.len(), flagged.join("\n"));
}
