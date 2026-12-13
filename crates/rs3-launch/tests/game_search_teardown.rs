//! What a Search order leaves behind when it ends. Ending a search cleared the order's own bookkeeping only:
//! the team kept its Search move (`m_iTeamAction` 256) and its leader stayed in `TeamMoveTo` after a stop, and
//! a climbing flag left set stayed set on a team the player had taken over (the game's own orders to a team
//! return at once while it is set), because nothing finished the climb once the order stopped watching it.
//! `SearchLadder_EX` (four presses) logs every team's order state every 0.5 s (`[SearchTest] tw`).
//! Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F8", "SearchLadder_EX"), ("F5", "SearchTest_EX"), ("I", "Search_EX"), ("P", "SearchStop_EX"), ("F7", "SearchClimbFlag_EX"), ("N", "NextTeam_EX")];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_teardown", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-teardown", include_str!("scripts/search_teardown.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn gt(line: &str) -> f32 {
    field(line, "gt").and_then(|v| v.parse().ok()).unwrap_or(-1.0)
}

#[test]
fn a_stopped_search_leaves_no_move_order_and_no_team_move_state() {
    let Some(r) = mission() else { return };
    let ends: Vec<&str> = r.lines("[Search] search_end").into_iter().filter(|l| l.contains("reason=cancelled")).collect();
    assert!(!ends.is_empty(), "no search was cancelled:\n{}", r.lines("[Search] search_").join("\n"));
    let probes = r.lines("[SearchTest] tw ");
    assert!(probes.len() > 50, "the team probe never ran ({} lines)", probes.len());
    for e in ends {
        let (g, team) = (gt(e), field(e, "team").unwrap());
        // From 2 s after the stop: the move order is gone and the leader is out of TeamMoveTo (unless the team
        // is mid-climb, which the game finishes by itself).
        let after: Vec<&&str> = probes.iter().filter(|l| field(l, "team") == Some(team) && gt(l) > g + 2.0 && gt(l) < g + 6.0).collect();
        assert!(!after.is_empty(), "no probe line after the stop of team {team} at {g}");
        for l in after {
            let climbing = field(l, "climbing") == Some("1");
            assert!(field(l, "action") != Some("256") || climbing, "team {team} kept its Search move after the stop:\n{e}\n{l}");
            assert!(field(l, "leader") != Some("TeamMoveTo") || climbing, "team {team}'s leader is still in TeamMoveTo after the stop:\n{e}\n{l}");
        }
    }
}

#[test]
fn a_team_the_player_takes_over_is_not_left_flagged_as_climbing() {
    let Some(r) = mission() else { return };
    assert!(!r.lines("[SearchTest] climb flag set on team").is_empty(), "the scaffold never set the flag");
    // The flag went up on every AI team; the player's next-team switch ends the search of one of them (the
    // switch command's own hold order, or the order's retirement of a team the player leads).
    let retired: Vec<&str> =
        r.lines("[Search] search_end").into_iter().filter(|l| l.contains("reason=retired") || l.contains("reason=order")).collect();
    assert!(!retired.is_empty(), "no search was ended by the switch:\n{}", r.lines("[Search] search_end").join("\n"));
    let probes = r.lines("[SearchTest] tw ");
    let mut since: Option<(f32, &str)> = None;
    for e in retired {
        let team = field(e, "team").unwrap();
        for l in probes.iter().filter(|l| field(l, "team") == Some(team) && field(l, "player_led") == Some("1") && gt(l) >= gt(e)) {
            if field(l, "climbing") == Some("1") {
                let s = since.get_or_insert((gt(l), l));
                assert!(gt(l) - s.0 < 2.0, "team {team}, led by the player, stayed flagged as climbing since {}:\n{}\n{}", s.0, e, l);
            } else {
                since = None;
            }
        }
    }
}
