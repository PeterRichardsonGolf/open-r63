//! A member left floating by a Search order: the AI leader of a team that is sent on to a new sector while
//! it is in a ladder state is stranded in `PHYS_RootMotion` (the climb's root-motion animation never ends),
//! in `HoldPosition` (or left on the ladder in `FollowLeader`), hanging mid-ladder. When the player then switches control to that team the pawn gets
//! `PHYS_Walking` with nothing under it and falls out of the world (play session, Residential Trauma:
//! `ECTHeavyPawn24 fell out of the world!`).
//!
//! `SearchLadder_EX` (one press cuts a team's sector as a member begins a climb and 3 s later switches control to
//! that team, logging every member of it for 30 s; two presses only log; three cut without the switch). The tests fail on a member that floats
//! (Walking with no base, or Falling) or sits in root motion with no ladder state for more than 2 s.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::collections::HashMap;
use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F8", "SearchLadder_EX"), ("I", "Search_EX")];

fn run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, binds: &[(&str, &str)]) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with(name, script, false, (640, 480), binds))
    })
    .as_ref()
}

fn switched() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "search-ladder-switch", include_str!("scripts/search_ladder_switch.txt"), BINDS)
}

fn cut() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "search-ladder-cut", include_str!("scripts/search_ladder_cut.txt"), BINDS)
}

fn forced() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "search-ladder-strand", include_str!("scripts/search_ladder_strand.txt"), BINDS)
}

fn watched() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "search-ladder-watch", include_str!("scripts/search_ladder_watch.txt"), BINDS)
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

/// States a member may be in while its pawn is legitimately in root motion or on a ladder.
fn ladder_state(state: &str) -> bool {
    [
        "ApproachLadder",
        "WaitToClimbLadder",
        "BeginClimbingLadder",
        "EndClimbingLadder",
        "TeamClimbLadder",
        "TeamClimbStartNoLeader",
        "TeamClimbEndNoLeader",
        "PreBeginClimbingLadder",
        "PlayerClimbing",
    ]
    .contains(&state)
}

/// Every member whose log shows it stranded for more than `limit` s: floating (Walking with no base, or Falling),
/// or in root motion or on a ladder (physics 12, 11) with no ladder state. One line per offender.
fn stranded(r: &common::Run, limit: f32, base_counts: bool) -> Vec<String> {
    let mut since: HashMap<String, (f32, String)> = HashMap::new();
    let mut out = Vec::new();
    for l in r.lines("[SearchTest] lw ") {
        let (Some(gt), Some(pawn), Some(state), Some(phys), Some(base)) =
            (field(l, "gt"), field(l, "pawn"), field(l, "state"), field(l, "phys"), field(l, "base"))
        else {
            continue;
        };
        let gt: f32 = gt.parse().unwrap_or(0.0);
        let bad = match phys {
            "1" => base_counts && base == "None",
            "2" => true,
            "11" | "12" => !ladder_state(state),
            _ => false,
        };
        if !bad {
            since.remove(pawn);
            continue;
        }
        let e = since.entry(pawn.to_string()).or_insert((gt, l.to_string()));
        if gt - e.0 > limit && !out.iter().any(|o: &String| o.contains(pawn)) {
            out.push(format!("{pawn} stranded since gt={} ({:.1} s): {}", e.0, gt - e.0, l));
        }
    }
    out
}

fn assert_no_stranded(r: &common::Run, what: &str) {
    assert_stranded_within(r, what, 2.0, true);
}

fn assert_stranded_within(r: &common::Run, what: &str, limit: f32, base_counts: bool) {
    let seen = r.lines("[SearchTest] ladder seen");
    assert!(!seen.is_empty(), "{what}: no AI member ever got on a ladder, the test saw nothing:\n{}", r.lines("[Search] search_").join("\n"));
    assert!(r.lines("[SearchTest] lw ").len() >= 20, "{what}: the member log is empty");
    let bad = stranded(r, limit, base_counts);
    assert!(bad.is_empty(), "{what}: members left stranded:\n{}", bad.join("\n"));
}

#[test]
fn switching_to_a_team_with_a_member_on_a_ladder_leaves_nobody_floating() {
    let Some(r) = switched() else { return };
    assert!(!r.lines("[SearchTest] ladder cut").is_empty(), "the scaffold never cut a sector during a climb start");
    assert!(!r.lines("[SearchTest] ladder switch").is_empty(), "the scaffold never switched control");
    assert_no_stranded(r, "switch");
}

#[test]
fn a_search_order_leaves_no_member_stranded_on_a_ladder() {
    let Some(r) = watched() else { return };
    assert_no_stranded(r, "watch");
}

#[test]
fn a_pick_while_a_member_begins_a_climb_does_not_strand_him() {
    let Some(r) = cut() else { return };
    assert!(!r.lines("[SearchTest] ladder cut").is_empty(), "the scaffold never cut a sector during a climb start");
    assert_no_stranded(r, "cut");
}

/// Whatever strands a member on a ladder (here a forced state change as he begins his climb: what a new
/// order does to a member), the order puts him back on his feet within a few seconds.
#[test]
fn a_member_stranded_on_a_ladder_is_put_back_on_the_ground() {
    let Some(r) = forced() else { return };
    assert!(!r.lines("[SearchTest] ladder strand").is_empty(), "the scaffold never stranded a member");
    // A pawn put back may stand at the ladder's edge with no base reported (z steady, Walking), so only the
    // ladder and falling physics count here.
    assert_stranded_within(r, "strand", 6.0, false);
    let fix = r.lines("[Search] search_strand_fix");
    assert!(fix.iter().any(|l| !l.contains("failed=")), "the order never put him back:\n{}", fix.join("\n"));
}
