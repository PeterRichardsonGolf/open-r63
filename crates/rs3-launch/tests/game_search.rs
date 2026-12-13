//! The Search order in a real mission: Banking House with Red and Gold led by the AI. One run drives
//! the commands by keys bound in the overlay's `user.ini` (what a player or the pad does) and the
//! tests read the `[Search]` lines of the game log and the `search_*` events the launcher made of them.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F5", "SearchTest_EX"),
    ("I", "Search_EX"),
    ("O", "SearchHold_EX"),
    ("P", "SearchStop_EX"),
    ("J", "SelectTeam2_EX"),
    ("K", "Hold_EX"),
    ("Z", "SelectTeam_EX"),
];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-mission", include_str!("scripts/search_mission.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

/// `[Search] search_<kind> ...` lines of the run, in order.
fn search_lines(r: &common::Run) -> Vec<&str> {
    r.log.lines().filter(|l| l.contains("[Search] search_")).collect()
}

fn of_kind<'a>(r: &'a common::Run, kind: &str) -> Vec<&'a str> {
    search_lines(r).into_iter().filter(|l| l.contains(&format!("[Search] {kind} ")) || l.ends_with(&format!("[Search] {kind}"))).collect()
}

/// The value of `key=` in a log line.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn num(line: &str, key: &str) -> Option<i64> {
    field(line, key)?.parse().ok()
}

#[test]
fn sectors_are_built_from_the_maps_navigation_points() {
    let Some(r) = mission() else { return };
    let s = of_kind(r, "search_sectors");
    assert_eq!(s.len(), 1, "built once:\n{}", search_lines(r).join("\n"));
    let count = num(s[0], "count").expect("count");
    assert!((5..=400).contains(&count), "a sane sector count: {}", s[0]);
    assert!(num(s[0], "build_ms").is_some(), "{}", s[0]);
    assert!(num(s[0], "nodes").unwrap_or(0) >= count, "{}", s[0]);
}

#[test]
fn search_with_nothing_selected_sends_every_ai_team_forced_to_assault() {
    let Some(r) = mission() else { return };
    let starts = of_kind(r, "search_start");
    assert!(!starts.is_empty(), "no search_start:\n{}", search_lines(r).join("\n"));
    assert_eq!(field(starts[0], "scope"), Some("2,3"), "Red and Gold, not the player's Green: {}", starts[0]);
    assert!(field(starts[0], "roe").is_some_and(|v| v.contains("2:") && v.contains("3:")), "{}", starts[0]);
    let picks = of_kind(r, "search_pick");
    for team in [2, 3] {
        assert!(picks.iter().any(|l| num(l, "team") == Some(team)), "team {team} was never given a sector:\n{}", picks.join("\n"));
    }
    for p in &picks {
        assert_eq!(num(p, "mode"), Some(0), "a searching team is on Assault: {p}");
    }
}

#[test]
fn the_cleared_set_grows_with_teams_walking_and_looking() {
    let Some(r) = mission() else { return };
    let cleared = of_kind(r, "search_cleared");
    assert!(cleared.len() >= 3, "{} sectors cleared:\n{}", cleared.len(), search_lines(r).join("\n"));
    assert!(cleared.iter().any(|l| matches!(num(l, "by"), Some(2 | 3))), "an AI team cleared something:\n{}", cleared.join("\n"));
    // The total only falls when a sector was made dirty or the revisit pass reset the set.
    let mut last = 0;
    for l in search_lines(r) {
        if l.contains("search_dirty") || l.contains("search_revisit") {
            last = 0;
        } else if l.contains("search_cleared") {
            let t = num(l, "cleared_total").unwrap();
            assert!(t >= last || last == 0, "cleared_total fell without a dirty sector: {l}");
            last = t;
        }
    }
}

#[test]
fn two_teams_never_hold_one_sector() {
    let Some(r) = mission() else { return };
    // team -> sector it holds, released by its next pick, a stall on it or its end.
    let mut held: std::collections::BTreeMap<i64, i64> = Default::default();
    for l in search_lines(r) {
        let Some(team) = num(l, "team") else { continue };
        if l.contains("search_pick") && field(l, "reason") == Some("omniscient") {
            // With one terrorist left every team is told where he is: they share his sector.
            held.remove(&team);
        } else if l.contains("search_pick") {
            let sector = num(l, "sector").unwrap();
            for (t, s) in &held {
                assert!(*t == team || *s != sector, "teams {t} and {team} hold sector {sector}: {l}");
            }
            held.insert(team, sector);
        } else if l.contains("search_stall") || l.contains("search_end") {
            held.remove(&team);
        } else if l.contains("search_cleared") {
            let sector = num(l, "sector").unwrap();
            held.retain(|_, s| *s != sector);
        }
    }
}

/// A team standing in the sector it was given has visited it: it is picked once, not every tick.
#[test]
fn a_team_is_not_sent_to_the_same_sector_again_and_again() {
    let Some(r) = mission() else { return };
    let mut count: std::collections::BTreeMap<(i64, i64), u32> = Default::default();
    for l in of_kind(r, "search_pick") {
        *count.entry((num(l, "team").unwrap(), num(l, "sector").unwrap())).or_default() += 1;
    }
    let worst = count.iter().max_by_key(|(_, n)| **n).map(|(k, n)| (*k, *n));
    assert!(worst.is_none_or(|(_, n)| n <= 4), "a (team, sector) was picked {worst:?} times");
    // and the run is not drowned in them: about one pick per team per few seconds at most.
    assert!(of_kind(r, "search_pick").len() < 400, "{} picks", of_kind(r, "search_pick").len());
}

#[test]
fn a_hold_order_ends_that_teams_search_and_puts_its_rules_of_engagement_back() {
    let Some(r) = mission() else { return };
    let ends: Vec<&str> = of_kind(r, "search_end").into_iter().filter(|l| num(l, "team") == Some(2)).collect();
    let hold = ends.iter().find(|l| field(l, "reason") == Some("hold") || field(l, "reason") == Some("order"));
    let hold = hold.unwrap_or_else(|| panic!("Red's search never ended by the hold order:\n{}", search_lines(r).join("\n")));
    let start = of_kind(r, "search_start")[0];
    let saved = field(start, "roe").unwrap().split(',').find_map(|p| p.strip_prefix("2:")).expect("team 2 in roe");
    assert_eq!(field(hold, "roe_restored"), Some(saved), "{hold}");
    assert!(
        of_kind(r, "search_end").iter().all(|l| !(num(l, "team") == Some(3) && field(l, "reason") == Some("hold"))),
        "the other team carried on"
    );
}

#[test]
fn search_stop_ends_the_other_team_too() {
    let Some(r) = mission() else { return };
    let ends = of_kind(r, "search_end");
    assert!(
        ends.iter().any(|l| num(l, "team") == Some(3) && matches!(field(l, "reason"), Some("cancelled" | "swept" | "done"))),
        "Gold's search never ended:\n{}",
        ends.join("\n")
    );
}

#[test]
fn the_last_terrorist_is_known_only_when_one_is_left() {
    let Some(r) = mission() else { return };
    let log_lines: Vec<&str> = r.log.lines().collect();
    let kept_one = log_lines.iter().position(|l| l.contains("[SearchTest] stage kept 1 of"));
    let kept_one = kept_one.unwrap_or_else(|| panic!("stage 3 never ran:\n{}", r.lines("[SearchTest]").join("\n")));
    let omni: Vec<usize> = log_lines.iter().enumerate().filter(|(_, l)| l.contains("search_omniscient")).map(|(i, _)| i).collect();
    assert!(!omni.is_empty(), "no search_omniscient with one left:\n{}", search_lines(r).join("\n"));
    assert!(omni.iter().all(|i| *i > kept_one), "the order knew where a terrorist was with more than one left");
    assert!(omni.iter().all(|i| log_lines[*i].contains("left=1")));
}

#[test]
fn the_launcher_turns_the_log_lines_into_events() {
    let Some(r) = mission() else { return };
    for kind in ["search_sectors", "search_start", "search_pick", "search_cleared", "search_end"] {
        assert!(!r.events_of(kind).is_empty(), "no {kind} event in events.jsonl");
    }
    let start = r.events_of("search_start")[0];
    assert_eq!(start["scope"], "2,3");
    assert!(start["left"].as_i64().unwrap() >= 1);
}
