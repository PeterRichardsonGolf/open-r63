//! The TEAM page's lines fired per team. The test aid `CmdTeamOrder_EX` fires the next item of `SmartTargetCA.TeamOrderPlan`
//! (`code:mask[:z]`, the mask = the ticked slots) through `SmartTargetTeamOrders.Fire`, exactly as a TEAM
//! line does; `CmdTeamProbe_EX` logs each team's state:
//! `[TeamTest] probe n=<k> player=<slot> pawn=<name> map=<b> mask=<installer mask> queue=<n>
//! 0=<live>,<player>,<roe>,<speed>,<snip_hold>,<zulu_wait>,<holding>,<searching>,<plan_zulu>,<plan_node> 1=... 2=...`.
//! Slot 0 is Red (the player's team in Banking House), 1 Green, 2 Gold. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F9", "CmdTeamOrder_EX"), ("NumPad7", "CmdTeamProbe_EX"), ("F11", "CmdTeamKill_EX")];

fn run_plan(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, plan: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_team_orders", &why);
            return None;
        }
        common::fixed_fps(12);
        let ini = format!("[SmartTarget.SmartTargetCA]\r\nTeamOrderPlan={plan}\r\n");
        Some(common::run_full_ini(name, script, false, (640, 480), BINDS, None, Some(&ini)))
    })
    .as_ref()
}

fn orders1() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_plan(
        &RUN,
        "team-orders-1",
        include_str!("scripts/team_orders_1.txt"),
        "7001:4,7001:6,7003:4,7005:1,7004:1,7001:4,7005:2,7005:2,7005:3,7005:3,7001:6",
    )
}

/// One team's probe fields.
#[derive(Debug, Clone, Copy, Default)]
pub struct Team {
    pub live: i64,
    pub player: i64,
    pub roe: i64,
    pub speed: i64,
    pub snip_hold: i64,
    pub zulu_wait: i64,
    pub holding: i64,
    pub searching: i64,
    pub plan_zulu: i64,
    pub plan_node: i64,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    Some(line[i..].split(' ').next().unwrap_or("").trim())
}

/// Probe `n` (1-based): the line and its three teams.
fn probe(r: &common::Run, n: usize) -> (String, [Team; 3]) {
    let tag = format!("[TeamTest] probe n={n} ");
    let line = r.lines(&tag).first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no `{tag}`:\n{}", dump(r)));
    let mut teams = [Team::default(); 3];
    for (ti, t) in teams.iter_mut().enumerate() {
        let v: Vec<i64> = field(&line, &ti.to_string()).unwrap_or_else(|| panic!("no slot {ti} in {line}")).split(',').map(|x| x.parse().unwrap_or(-1)).collect();
        assert_eq!(v.len(), 10, "ten fields per slot: {line}");
        *t = Team {
            live: v[0],
            player: v[1],
            roe: v[2],
            speed: v[3],
            snip_hold: v[4],
            zulu_wait: v[5],
            holding: v[6],
            searching: v[7],
            plan_zulu: v[8],
            plan_node: v[9],
        };
    }
    (line, teams)
}

fn dump(r: &common::Run) -> String {
    r.log.lines().filter(|l| l.contains("[Cmd]") || l.contains("[TeamTest]") || l.contains("[Search] search_")).collect::<Vec<_>>().join("\n")
}

/// The lines between the `k`-th `team fire` (1-based) and the next one.
fn after_fire(r: &common::Run, k: usize) -> Vec<String> {
    let lines: Vec<&str> = r.log.lines().collect();
    let fires: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains("[Cmd] team fire ")).map(|(i, _)| i).collect();
    let from = *fires.get(k - 1).unwrap_or_else(|| panic!("no team fire #{k}:\n{}", dump(r)));
    let to = fires.get(k).copied().unwrap_or(lines.len());
    lines[from..to].iter().map(|l| l.to_string()).collect()
}

#[test]
fn a_gold_only_search_searches_only_gold() {
    let Some(r) = orders1() else { return };
    let first = after_fire(r, 1);
    assert!(first[0].contains("code=7001") && first[0].contains("teams=2 "), "{}", first[0]);
    let start = r.lines("[Search] search_start").first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no search_start:\n{}", dump(r)));
    assert_eq!(field(&start, "scope"), Some("3"), "the first search is Gold's only: {start}");
}

#[test]
fn stop_ends_only_the_ticked_search() {
    let Some(r) = orders1() else { return };
    let stop = after_fire(r, 3).join("\n");
    assert!(stop.contains("code=7003") && stop.contains("teams=2 "), "{stop}");
    let end = stop.lines().find(|l| l.contains("[Search] search_end")).unwrap_or_else(|| panic!("no search_end after Stop:\n{stop}"));
    assert_eq!(field(end, "team"), Some("3"), "{end}");
    assert_eq!(field(end, "reason"), Some("cancelled"), "{end}");
    assert!(!stop.contains("search_end gt=") || stop.matches("[Search] search_end").count() == 1, "only Gold's search ends: {stop}");
    let (l, t) = probe(r, 1);
    assert_eq!((t[1].searching, t[2].searching), (1, 0), "Green still searches, Gold stopped: {l}");
}

#[test]
fn regroup_brings_the_players_team_in() {
    let Some(r) = orders1() else { return };
    let (l2, t2) = probe(r, 2);
    assert_eq!(t2[0].holding, 1, "the hold took: {l2}");
    let regroup = after_fire(r, 5).join("\n");
    assert!(regroup.contains("[Cmd] team order team=0 order=Regroup / Fall In result=ok"), "{regroup}");
    let (l3, t3) = probe(r, 3);
    assert_eq!(t3[0].holding, 0, "Red regrouped on the player: {l3}");
}

/// I5: an AI team holds (its search ends with reason hold), then resumes its plan, which moves on. Green:
/// Banking House's Gold is a sniper team waiting on its plan's go code, so its plan never moves by itself.
#[test]
fn hold_then_resume_plan_on_an_ai_team() {
    let Some(r) = orders1() else { return };
    let hold = after_fire(r, 7).join("\n");
    assert!(hold.contains("code=7005") && hold.contains("[Cmd] team order team=1 order=Hold result=ok"), "{hold}");
    let end = hold.lines().find(|l| l.contains("[Search] search_end")).unwrap_or_else(|| panic!("Green's search did not end:\n{hold}"));
    assert_eq!((field(end, "team"), field(end, "reason")), (Some("2"), Some("hold")), "{end}");
    let (l4, t4) = probe(r, 4);
    assert_eq!(t4[1].holding, 1, "{l4}");
    let resume = after_fire(r, 8).join("\n");
    assert!(resume.contains("[Cmd] team order team=1 order=Resume Plan result=ok"), "{resume}");
    let (l5, t5) = probe(r, 5);
    let (l6, t6) = probe(r, 6);
    assert_eq!(t5[1].holding, 0, "{l5}");
    // Back on its plan: the leader patrols it (Banking House's Green then waits at its next go code, so its
    // node does not have to move), or the plan moved on.
    let lead = field(&l6, "leads").unwrap_or("").split(',').nth(1).unwrap_or("").to_string();
    assert!(lead == "Patrol" || t6[1].plan_node > t5[1].plan_node, "Green did not resume its plan:\n{l5}\n{l6}");
}

#[test]
fn a_mixed_set_toggles_hold_and_follow() {
    let Some(r) = orders1() else { return };
    let (l7, t7) = probe(r, 7);
    assert_eq!((t7[0].holding, t7[1].holding), (1, 1), "Red and Green hold: {l7}");
    let rel = after_fire(r, 10).join("\n");
    assert!(rel.contains("team=0 order=Follow result=ok") && rel.contains("team=1 order=Resume Plan result=ok"), "{rel}");
    let (l8, t8) = probe(r, 8);
    assert_eq!((t8[0].holding, t8[1].holding), (0, 0), "both released: {l8}");
}

#[test]
fn a_dead_team_never_receives_the_order() {
    let Some(r) = orders1() else { return };
    assert!(r.lines("[TeamTest] kill slot=2").len() == 1, "the kill aid ran:\n{}", dump(r));
    let last = after_fire(r, 11);
    assert!(last[0].contains("code=7001") && last[0].contains("teams=1 "), "Gold is dead, so only Green: {}", last[0]);
    assert!(!last.iter().any(|l| l.contains("[Cmd] team order team=2")), "{last:?}");
    let (l9, t9) = probe(r, 9);
    assert_eq!(t9[2].live, 0, "{l9}");
}

fn orders2() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_plan(
        &RUN,
        "team-orders-2",
        include_str!("scripts/team_orders_2.txt"),
        "7012:6,7010:4,7011:4,7012:4,7020:4,7021:4,7022:4,7001:4,7011:4,7003:4,7051:7,7050:4,7052:4,7053:4,7030:4,7031:1,7032:2,7042:0",
    )
}

#[test]
fn recon_reaches_the_ticked_teams_only() {
    let Some(r) = orders2() else { return };
    let (l, t) = probe(r, 1);
    assert_eq!((t[0].roe, t[1].roe, t[2].roe), (0, 2, 2), "{l}");
}

/// Review I4: every ROE and speed order writes the named enum value.
#[test]
fn every_roe_and_speed_value_maps() {
    let Some(r) = orders2() else { return };
    let got: Vec<(i64, i64)> = (2..=7).map(|n| probe(r, n).1[2]).map(|t| (t.roe, t.speed)).collect();
    assert_eq!(got[..3].iter().map(|g| g.0).collect::<Vec<_>>(), vec![0, 1, 2], "ROE Assault, Infiltrate, Recon: {got:?}");
    assert_eq!(got[3..].iter().map(|g| g.1).collect::<Vec<_>>(), vec![0, 1, 2], "speed Blitz, Normal, Cautious: {got:?}");
}

/// A search keeps its team on Assault, so Infiltrate is refused with the reason while it runs, and its end
/// puts back what the team had before (Gold was on Recon).
#[test]
fn a_search_refuses_infiltrate_and_puts_the_old_roe_back() {
    let Some(r) = orders2() else { return };
    let refused = r.lines("[Cmd] refused: Searching: Assault");
    assert_eq!(refused.len(), 1, "{refused:?}\n{}", dump(r));
    let end = r.lines("[Search] search_end").into_iter().find(|l| field(l, "team") == Some("3")).unwrap_or_else(|| panic!("no Gold search_end:\n{}", dump(r)));
    assert_eq!(field(end, "roe_restored"), Some("2"), "{end}");
}

#[test]
fn hold_fire_is_per_team() {
    let Some(r) = orders2() else { return };
    let (l, t) = probe(r, 8);
    assert_eq!((t[0].snip_hold, t[1].snip_hold, t[2].snip_hold), (0, 0, 1), "{l}");
}

/// Set Up and Stand Down for the ticked team's snipers (or a refusal when Bank's plan gives Gold none).
#[test]
fn snipers_set_up_and_stand_down_for_the_ticked_teams() {
    let Some(r) = orders2() else { return };
    // The refused order of the search is not among the fires.
    let up = after_fire(r, 12).join("\n");
    if up.contains("refused: No snipers") || !r.lines("[Cmd] refused: No snipers").is_empty() && !up.contains("code=7052") {
        assert!(!r.lines("[Cmd] refused: No snipers").is_empty(), "{up}");
        return;
    }
    assert!(up.contains("code=7052") && up.contains("[SmartTarget] snipers set up"), "{up}");
    let down = after_fire(r, 13).join("\n");
    assert!(down.contains("code=7053") && down.contains("[SmartTarget] snipers stood down"), "{down}");
}

#[test]
fn alpha_bravo_charlie_are_the_global_go_codes() {
    let Some(r) = orders2() else { return };
    let fires: Vec<String> = r.lines("[Cmd] team fire ").into_iter().filter(|l| l.contains("code=703")).map(str::to_string).collect();
    for (c, lbl) in [("7030", "Alpha"), ("7031", "Bravo"), ("7032", "Charlie")] {
        let f = fires.iter().find(|l| l.contains(&format!("code={c}"))).unwrap_or_else(|| panic!("no {lbl}:\n{}", dump(r)));
        assert!(f.contains("teams=0,1,2 "), "{lbl} is global whatever the ticks: {f}");
        assert!(r.log.contains(&format!("[Cmd] team order team=-1 order={lbl} result=ok")), "{lbl}");
    }
}

/// Review Q15: switching to a named team holds the team left and the team taken.
#[test]
fn switch_to_team_takes_control_and_holds_both() {
    let Some(r) = orders2() else { return };
    let (l, t) = probe(r, 9);
    assert_eq!(field(&l, "player"), Some("2"), "{l}");
    assert_eq!((t[0].holding, t[2].holding), (1, 1), "{l}");
}

const BINDS3: &[(&str, &str)] =
    &[("F9", "CmdTeamOrder_EX"), ("NumPad7", "CmdTeamProbe_EX"), ("F11", "CmdTeamKill_EX"), ("F12", "CmdTeamZuluArm_EX"), ("F8", "CmdTeamPlanArm_EX")];

fn orders3() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_team_orders", &why);
            return None;
        }
        common::fixed_fps(12);
        let ini = "[SmartTarget.SmartTargetCA]\r\nTeamOrderPlan=7033:4,7001:6:z,7033:2\r\n";
        Some(common::run_full_ini("team-orders-3", include_str!("scripts/team_orders_3.txt"), false, (640, 480), BINDS3, None, Some(ini)))
    })
    .as_ref()
}

/// The TEAM page's Zulu releases only the ticked teams: their stock Zulu wait and their plan's.
#[test]
fn zulu_releases_only_the_ticked_teams() {
    let Some(r) = orders3() else { return };
    let (l, t) = probe(r, 1);
    assert_eq!((t[0].zulu_wait, t[1].zulu_wait, t[2].zulu_wait), (1, 1, 0), "{l}");
    assert_eq!((t[0].plan_zulu, t[1].plan_zulu, t[2].plan_zulu), (1, 1, 0), "{l}");
    assert!(r.log.contains("[Cmd] team zulu source=menu teams=2 "), "{}", dump(r));
}

/// Review Focus 5 (I2): a queued line fires once per queued live team, at the first Zulu reaching that
/// team; a dead team's share is dropped; a second Zulu fires nothing.
#[test]
fn a_queued_line_fires_once_per_team_across_partial_zulus() {
    let Some(r) = orders3() else { return };
    assert!(r.log.contains("[Cmd] team queued code=7001 teams=1,2"), "{}", dump(r));
    let zulus: Vec<&str> = r.lines("[Cmd] team zulu ");
    let green = zulus.iter().find(|l| l.contains("source=menu teams=1 ")).unwrap_or_else(|| panic!("{zulus:?}"));
    assert!(green.ends_with("fired=1"), "{green}");
    let starts = r.lines("[Search] search_start");
    assert!(starts.iter().any(|l| field(l, "scope") == Some("2")), "Green searched: {starts:?}");
    let stock: Vec<&&str> = zulus.iter().filter(|l| l.contains("source=stock")).collect();
    assert!(stock.len() >= 3, "{zulus:?}");
    for z in &stock[1..] {
        assert!(z.ends_with("fired=0"), "nothing fires after Gold died: {z}");
    }
    assert!(!r.log.contains("[Cmd] team order team=2"), "Gold never received the queued line");
    let (l, _) = probe(r, 2);
    assert_eq!(field(&l, "queue"), Some("0"), "{l}");
}
