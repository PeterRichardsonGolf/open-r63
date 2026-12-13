//! The order voices. The stock rose orders play the player's
//! spoken line and the receiving team's reply; the mod's own paths (group orders, team move, cover, snipers,
//! tags) used to play none. Audio cannot be asserted, so every voice played is logged as one line:
//! `[SmartTarget] voice player RPV_x` and `[SmartTarget] voice reply <team> RMV_x`. One Banking House run, the second
//! team (Green: the game colours team 0 red, 1 green, 2 gold) selected as a group. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("J", "SelectTeam2_EX"),
    ("K", "Hold_EX"),
    ("M", "MoveOut_EX"),
    ("N", "Cover_EX"),
    ("Z", "SelectTeam_EX"),
    ("C", "SnipersFree_EX"),
];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_voice", &why);
            return None;
        }
        common::fixed_fps(60);
        Some(common::run_with("smart-voice", include_str!("scripts/smart_voice.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

/// The `[SmartTarget]` lines of each `command <name>` up to the next command, in order.
fn chunks(r: &common::Run) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for l in r.lines("[SmartTarget]") {
        if let Some(rest) = l.split("[SmartTarget] command ").nth(1) {
            out.push((rest.split_whitespace().next().unwrap_or("").to_owned(), Vec::new()));
        } else if let Some(c) = out.last_mut() {
            c.1.push(l.to_owned());
        }
    }
    out
}

fn count(c: &[String], needle: &str) -> usize {
    c.iter().filter(|l| l.contains(needle)).count()
}

fn of<'a>(ch: &'a [(String, Vec<String>)], name: &str) -> Vec<&'a Vec<String>> {
    ch.iter().filter(|(n, _)| n == name).map(|(_, l)| l).collect()
}

#[test]
fn a_group_hold_plays_the_players_line_once_and_the_teams_reply() {
    let Some(r) = mission() else { return };
    let ch = chunks(r);
    let holds = of(&ch, "Hold_EX");
    assert!(holds.len() >= 2, "two Hold presses: {:?}", ch.iter().map(|c| &c.0).collect::<Vec<_>>());
    assert_eq!(count(holds[0], "voice player RPV_TeamHold"), 1, "the player's line, once:\n{}", holds[0].join("\n"));
    assert_eq!(count(holds[0], "voice reply Green RMV_TeamHoldUp"), 1, "Green answers once:\n{}", holds[0].join("\n"));
}

#[test]
fn a_second_press_a_few_frames_later_is_rate_limited() {
    let Some(r) = mission() else { return };
    let ch = chunks(r);
    let holds = of(&ch, "Hold_EX");
    assert!(count(holds[1], "voice player") == 0 && count(holds[1], "voice skipped") >= 1, "the doubled press stays quiet:\n{}", holds[1].join("\n"));
    let moves = of(&ch, "MoveOut_EX");
    assert!(moves.len() >= 2 && count(moves[1], "voice player") == 0, "and so does a doubled move:\n{}", moves.get(1).map(|m| m.join("\n")).unwrap_or_default());
}

#[test]
fn move_and_cover_play_the_stock_voices_and_a_refusal_plays_none() {
    let Some(r) = mission() else { return };
    let ch = chunks(r);
    let moves = of(&ch, "MoveOut_EX");
    let mv = moves[0];
    if count(mv, "ack refused") == 0 {
        assert_eq!(count(mv, "voice player RPV_TeamMove"), 1, "{}", mv.join("\n"));
        assert_eq!(count(mv, "voice reply Green RMV_TeamReceiveOrder"), 1, "{}", mv.join("\n"));
    }
    let covers = of(&ch, "Cover_EX");
    assert_eq!(count(covers[0], "voice player RPV_TeamHold"), 1, "cover is a hold-and-watch: {}", covers[0].join("\n"));
    for (name, lines) in &ch {
        if count(lines, "ack refused") > 0 {
            assert_eq!(count(lines, "voice player") + count(lines, "voice reply"), 0, "{name}: a refused order gets no roger:\n{}", lines.join("\n"));
        }
    }
}

#[test]
fn snipers_free_plays_the_sniper_line() {
    let Some(r) = mission() else { return };
    let ch = chunks(r);
    let c = of(&ch, "SnipersFree_EX");
    assert!(!c.is_empty());
    assert_eq!(count(c[0], "voice player RPV_Sniper"), 1, "{}", c[0].join("\n"));
}
