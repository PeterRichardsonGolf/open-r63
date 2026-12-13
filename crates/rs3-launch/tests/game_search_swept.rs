//! The Search order's swept endings in a real mission: with the sectors almost all cleared and two
//! terrorists left, a search ends `swept` and the teams hold (`Search_EX`, and its alias
//! `SearchHold_EX`). Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F5", "SearchTest_EX"),
    ("F6", "SearchArm_EX"),
    ("I", "Search_EX"),
    ("O", "SearchHold_EX"),
    ("P", "SearchStop_EX"),
];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_swept", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-swept", include_str!("scripts/search_swept.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

fn search_lines(r: &common::Run) -> Vec<&str> {
    r.log.lines().filter(|l| l.contains("[Search] search_")).collect()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

/// The log's `[Search]` lines before and after the n-th `[SearchTest] armed` marker (1 or 2).
fn after_arm(r: &common::Run, n: usize) -> Vec<&str> {
    let mut seen = 0;
    let mut out = Vec::new();
    for l in r.log.lines() {
        if l.contains("[SearchTest] armed") {
            seen += 1;
        } else if seen == n && l.contains("[Search] search_") {
            out.push(l);
        } else if seen > n {
            break;
        }
    }
    out
}

/// `Search_EX`: swept, the rules of engagement back, and the teams HOLD where they finished (nothing
/// makes them follow the player any more).
#[test]
fn a_swept_search_restores_the_rules_of_engagement_and_the_teams_hold() {
    let Some(r) = mission() else { return };
    let log = after_arm(r, 1);
    let ends: Vec<&&str> = log.iter().filter(|l| l.contains("search_end") && field(l, "reason") == Some("swept")).collect();
    assert!(ends.len() >= 2, "both teams end swept:\n{}", log.join("\n"));
    for l in ends {
        assert_eq!(field(l, "then"), Some("hold"), "{l}");
        assert!(field(l, "left").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) >= 1, "swept with terrorists left: {l}");
        assert!(field(l, "roe_restored").is_some(), "{l}");
    }
    assert!(r.log.lines().all(|l| !l.contains("search_follow")), "a team was sent to the player");
}

/// `SearchHold_EX` is an alias of `Search_EX`: a bind made for it still works and ends the same way.
#[test]
fn search_hold_ex_still_works_as_an_alias() {
    let Some(r) = mission() else { return };
    let log = after_arm(r, 2);
    let ends: Vec<&&str> = log.iter().filter(|l| l.contains("search_end") && field(l, "reason") == Some("swept")).collect();
    assert!(ends.len() >= 2, "both teams end swept after the aliased order:\n{}", log.join("\n"));
    assert!(ends.iter().all(|l| field(l, "then") == Some("hold")), "{ends:?}");
}

#[test]
fn the_revisit_pass_is_not_needed_when_it_was_already_used() {
    let Some(r) = mission() else { return };
    let log = search_lines(r);
    assert!(r.log.contains("[SearchTest] armed"), "the scaffold never armed");
    assert!(log.iter().all(|l| !l.contains("search_revisit")), "unexpected revisit:\n{}", log.join("\n"));
}
