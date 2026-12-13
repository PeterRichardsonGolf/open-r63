//! The stock keys that keep their own key next to the cascade and the TEAM page ("Keys only, no menu row"):
//! with SmartTarget installed and no page up, Teams Status, Next Waypoint, the member switches, the map, the
//! team and all-teams holds and the operative menu still work. Banking House at the fixed 12 fps. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("NumPad7", "CmdTeamProbe_EX")];
const SPY: &str = "[SmartTarget.SmartTargetCA]\r\nbVoiceSpy=True\r\n";

fn run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_keys_kept", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_full_ini("keys-kept", include_str!("scripts/keys_kept.txt"), false, (640, 480), BINDS, None, Some(SPY)))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    Some(line[i..].split(' ').next().unwrap_or("").trim())
}

fn probe(r: &common::Run, n: usize) -> String {
    let tag = format!("[TeamTest] probe n={n} ");
    r.lines(&tag).first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no `{tag}`:\n{}", r.lines("[TeamTest]").join("\n")))
}

/// Slot `ti`'s field `k` (of ten).
fn slot(line: &str, ti: usize, k: usize) -> i64 {
    field(line, &ti.to_string()).unwrap().split(',').nth(k).unwrap().parse().unwrap()
}

fn between<'a>(r: &'a common::Run, from: &str, to: &str) -> Vec<&'a str> {
    let l: Vec<&str> = r.log.lines().collect();
    let a = l.iter().position(|x| x.contains(from)).unwrap_or_else(|| panic!("no `{from}`"));
    let b = l[a..].iter().position(|x| x.contains(to)).map_or(l.len(), |p| a + p);
    l[a..b].to_vec()
}

#[test]
fn teams_status_still_reports() {
    let Some(r) = run() else { return };
    let v: Vec<&str> = between(r, "[TeamTest] probe n=1 ", "[TeamTest] probe n=2 ").into_iter().filter(|l| l.contains("[SmartTarget] voice")).collect();
    assert!(!v.is_empty(), "8 (TeamsStatus) played no status voice");
}

#[test]
fn next_waypoint_still_skips() {
    let Some(r) = run() else { return };
    let (a, b) = (probe(r, 1), probe(r, 2));
    // SkipDestination steps the path index to the next point first, the node only at a path's end (1.60
    // R6PlanningInfo): (node, path index) moves on.
    let path = |l: &str| -> i64 { field(l, "plan_path").unwrap().split(',').next().unwrap().parse().unwrap() };
    assert!((slot(&b, 0, 9), path(&b)) > (slot(&a, 0, 9), path(&a)), "N did not move the player's team's plan on:\n{a}\n{b}");
}

#[test]
fn member_switch_still_switches() {
    let Some(r) = run() else { return };
    let (a, b, c) = (probe(r, 2), probe(r, 3), probe(r, 4));
    assert_ne!(field(&a, "pawn"), field(&b, "pawn"), "End did not switch:\n{a}\n{b}");
    assert_ne!(field(&b, "pawn"), field(&c, "pawn"), "Home did not switch back:\n{b}\n{c}");
}

#[test]
fn team_hold_still_holds() {
    let Some(r) = run() else { return };
    assert_eq!(slot(&probe(r, 5), 0, 6), 1, "R did not hold the player's team");
}

#[test]
fn all_teams_hold_still_holds() {
    let Some(r) = run() else { return };
    let p = probe(r, 6);
    for ti in 0..3 {
        if slot(&p, ti, 0) > 0 {
            assert_eq!(slot(&p, ti, 6), 1, "H did not hold slot {ti}: {p}");
        }
    }
}

#[test]
fn the_map_still_opens() {
    let Some(r) = run() else { return };
    let opened = r.lines("[TeamTest] probe n=7 ").first().is_some_and(|l| field(l, "map") == Some("1"))
        || r.events_of("menu_probe").iter().any(|e| e["planning"] == true);
    assert!(opened, "G did not open the map:\n{}", r.lines("[TeamTest]").join("\n"));
}

#[test]
fn the_operative_menu_still_opens() {
    let Some(r) = run() else { return };
    let menus: Vec<_> = r.events_of("menu_probe").into_iter().filter(|e| e["uwindow_active"] == true).collect();
    // The first one is the mission's own start (the menus before play); a later one is the operative menu.
    assert!(menus.len() >= 2, "7 held opened no menu: {menus:?}");
}
