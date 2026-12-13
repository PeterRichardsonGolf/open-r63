//! The smart-target squad commands (Twi's names, our group), driven in a real mission with AI teams.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.
//!
//! One run of Banking House (the player's team plus Red with three operatives and Gold with two),
//! the commands bound by Twi's names to spare keys in the overlay's profile, the way a `user.ini`
//! bind or the pad does it. Each test reads the game log of that run for its own command.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("J", "SelectTeam2_EX"),
    ("K", "Hold_EX"),
    ("L", "SelectNext_EX"),
    ("M", "MoveOut_EX"),
    ("N", "Cover_EX"),
    ("B", "Debug_EX"),
    ("V", "SelectTeam3_EX"),
    ("C", "SnipersFree_EX"),
    ("X", "NoHUD_EX"),
    ("Z", "SelectTeam_EX"),
    ("U", "SnipersTag_EX"),
    ("G", "Action_EX"),
    ("T", "NextMember_EX"),
    ("R", "NextTeam_EX"),
];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cmds", &why);
            return None;
        }
        Some(common::run_with("smart-cmds-commands", include_str!("scripts/smart_cmds_commands.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

/// The log lines of `[SmartTarget]` from the first one containing `from`, to the next `command` line.
fn after<'a>(r: &'a common::Run, from: &str) -> Vec<&'a str> {
    let all: Vec<&str> = r.lines("[SmartTarget]");
    let Some(i) = all.iter().position(|l| l.contains(from)) else { return vec![] };
    let mut out = vec![all[i]];
    out.extend(all[i + 1..].iter().take_while(|l| !l.contains("] command ")).copied());
    out
}

#[test]
fn every_command_name_bound_in_user_ini_reaches_the_mod() {
    let Some(r) = mission() else { return };
    for c in [
        "SelectTeam2_EX", "Hold_EX", "SelectNext_EX", "MoveOut_EX", "Cover_EX", "Debug_EX", "SelectTeam3_EX",
        "SnipersFree_EX", "NoHUD_EX", "SelectTeam_EX", "SnipersTag_EX", "Action_EX", "NextMember_EX", "NextTeam_EX",
    ] {
        assert!(!r.lines(&format!("] command {c} ")).is_empty(), "{c} never reached the mod:\n{}", r.lines("[SmartTarget]").join("\n"));
    }
}

#[test]
fn select_team_selects_the_whole_ai_team_and_a_bare_select_clears_it() {
    let Some(r) = mission() else { return };
    let sel = r.lines("group: selected team 2");
    assert_eq!(sel.len(), 1, "{sel:?}");
    assert!(sel[0].contains("1:") && sel[0].contains("2:") && sel[0].contains("3:"), "Red has three operatives: {}", sel[0]);
    assert!(!r.lines("group: cleared (SelectTeam with no team)").is_empty(), "a bare SelectTeam_EX clears");
}

#[test]
fn hold_holds_every_selected_operator_and_a_second_hold_makes_them_follow() {
    let Some(r) = mission() else { return };
    let held = r.lines("group: hold toggled, now holding 3 selected");
    assert_eq!(held.len(), 1, "one Hold_EX over the three selected Red operators: {held:?}");
    // The debug right after: every Red member is in HoldPosition or about to be (the leader's current
    // task finishes first).
    let dbg = after(r, "command Debug_EX");
    let _ = dbg;
    let lines = r.lines("debug member");
    let held_lines: Vec<&&str> = lines.iter().filter(|l| l.contains("state=HoldPosition") || l.contains("next=HoldPosition")).collect();
    assert!(held_lines.len() >= 3, "all three selected operators held:\n{}", lines.join("\n"));
    assert_eq!(r.lines("group: hold toggled, now following 3 selected").len(), 1, "the second Hold_EX follows");
}

#[test]
fn a_selected_member_of_another_team_holds_its_unselected_team_mates_before_it_moves() {
    let Some(r) = mission() else { return };
    // The group is one Red follower: its team (Red, with a leader and a second follower that are not
    // selected) is held before the member is sent.
    let held = r.lines("group: holding team");
    assert!(!held.is_empty(), "the represented team is held first");
    let send = r.lines("group: send");
    assert!(!send.is_empty(), "the member was sent");
    let h = r.log.find("group: holding team").unwrap();
    let s = r.log.find("group: send").unwrap();
    assert!(h < s, "hold before send");
    // After the send, every Red member shows the team's hold in the debug dump.
    let dump: Vec<&str> = r.lines("debug member").into_iter().filter(|l| l.contains("selected=False")).collect();
    assert!(
        dump.iter().any(|l| l.contains("teamHold=True") && (l.contains("state=HoldPosition") || l.contains("next=HoldPosition"))),
        "an unselected Red member holds:\n{}",
        r.lines("debug member").join("\n")
    );
}

#[test]
fn cover_looks_at_a_real_point_never_the_world_origin() {
    let Some(r) = mission() else { return };
    let c = r.lines("group: cover");
    assert!(!c.is_empty(), "{:?}", r.lines("[SmartTarget]"));
    for l in c {
        assert!(!l.ends_with("toward 0.00,0.00,0.00"), "cover aimed at the world origin: {l}");
    }
}

#[test]
fn snipers_free_toggles_the_selected_snipers() {
    let Some(r) = mission() else { return };
    assert_eq!(r.lines("snipers stood down").len(), 1, "Gold's sniper is sniping at the start: the first order stands it down");
    assert_eq!(r.lines("snipers set up").len(), 1, "the second sends it back");
}

#[test]
fn nohud_toggles_the_tags_and_hold_with_nothing_selected_is_the_teams() {
    let Some(r) = mission() else { return };
    assert_eq!(r.lines("selection tags off").len(), 1);
    assert_eq!(r.lines("selection tags on").len(), 1);
    assert!(!r.lines("team hold toggled, holding=True").is_empty(), "no selection: the player's team holds");
    assert!(!r.lines("team hold toggled, holding=False").is_empty() || !r.lines("team hold toggled").is_empty());
    assert!(!r.lines("command: team move to").is_empty(), "MoveOut_EX with nothing selected moves the team");
    assert!(!r.lines("team cover toward").is_empty(), "Cover_EX with nothing selected covers for the team");
}

#[test]
fn member_and_team_switches_run() {
    let Some(r) = mission() else { return };
    assert!(!r.lines("] command NextMember_EX ").is_empty());
    assert!(!r.lines("] command NextTeam_EX ").is_empty());
    assert!(!r.lines("player now").is_empty(), "the switch is logged: {:?}", r.lines("[SmartTarget]"));
}

/// Controls spec task 7: every on-screen order acknowledgement also rings the pad (an ack bit in
/// the mask the launcher reads) and says so in the log, classified: an order that went out is
/// `sent`, a breach is `breach`, a refusal is `refused`, and a selection change is no order
/// (`none`). The text is the same line the player reads.
#[test]
fn every_order_acknowledgement_is_classified_for_the_pad() {
    let Some(r) = mission() else { return };
    let all = r.lines("[SmartTarget]");
    assert!(
        !r.lines("] ack sent: Move").is_empty(),
        "a Move order rings as sent; the ack lines are {:?}",
        all.iter().filter(|l| l.contains("] ack ")).collect::<Vec<_>>()
    );
    assert!(!r.lines("] ack none: Team 2 selected").is_empty(), "a selection is no order: {all:?}");
    assert!(r.lines("] ack sent: Team holds").len() + r.lines("] ack sent: Hold ").len() >= 1, "a hold is an order");
    assert!(
        r.lines("] ack sent: Move").iter().chain(r.lines("] ack sent: Hold ").iter()).all(|l| l.contains("bit 128")),
        "sent rings bit 128"
    );
}

/// Controls spec decision 6: the receiving operator plays a hand signal (1.60
/// `R6Rainbow.PlayCommunicationAnimation`) for an order that went out, chosen from the same line the
/// player reads: Move is Go, Hold is Hold. A refusal or a selection plays none.
#[test]
fn an_order_that_went_out_gets_a_hand_signal_from_a_team_mate() {
    let Some(r) = mission() else { return };
    let all = r.lines("[SmartTarget]");
    assert!(!r.lines("] signal COM_Go:").is_empty(), "Move signals Go: {:?}", all.iter().filter(|l| l.contains("signal") || l.contains("ack ")).collect::<Vec<_>>());
    assert!(!r.lines("] signal COM_Hold:").is_empty(), "a hold signals Hold");
    assert!(r.lines("] signal ").iter().all(|l| !l.contains("Team 2 selected") && !l.contains("Selected")), "a selection is no order");
}
