//! The falling door: a door whose latch and both
//! hinges are gone falls flat as one piece, away from the shooter of the last hit, quietly. `[Fall] ...` lines;
//! the test aids log `[ZoneTest] ...`. Banking House at a fixed 12 fps. Game-gated: needs `RS3_SMART_TARGET_LAYER`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F2", "CmdZoneDoor_EX"),
    ("F4", "CmdZoneNext_EX"),
    ("F7", "CmdZoneSwing_EX"),
    ("F9", "CmdZoneAim_EX"),
    ("NumPad5", "PrimaryFire"),
    ("NumPad6", "Hold_EX"),
    ("Y", "CmdZoneSafe_EX"),
    ("NumPad7", "CmdZoneBullets_EX"),
    ("NumPad9", "CmdZoneSceneFall_EX"),
    ("NumPad8", "CmdZoneSceneAids_EX"),
    ("Insert", "CmdZoneFaceAway_EX"),
    ("Delete", "CmdZoneFaceToward_EX"),
    ("End", "CmdZoneDoorProbe_EX"),
    ("F", "CmdZoneFallProbe_EX"),
    ("G", "CmdZoneDropNow_EX"),
    ("H", "CmdZoneSteps_EX"),
    ("J", "CmdZoneCorridor_EX"),
    ("K", "CmdZoneWalk_EX"),
    ("L", "SearchRestart_EX"),
    ("B", "CmdBreachSetup_EX"),
    ("N", "CmdKitCharge_EX"),
    ("U", "CmdBreachZulu_EX"),
    ("M", "CmdBreach_EX"),
    ("O", "CmdZoneIsland_EX"),
    ("P", "CmdZoneSlabProbe_EX"),
    ("I", "CmdZoneSceneIsland_EX"),
];

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn num(line: &str, key: &str) -> f64 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or(f64::NAN)
}

fn run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        let plan = common::plan_with(name, common::player_m1);
        let script = script.replace("{PLAN}", &plan.display().to_string());
        Some(common::run_full(name, &script, true, (640, 480), BINDS, None))
    })
    .as_ref()
}

fn shells() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "fall-shells", include_str!("scripts/fall_shells.txt"))
}

fn aids() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "fall-aids", include_str!("scripts/fall_aids.txt"))
}

/// Our Island_Dawn doors (play marks 0002, 0003), on the stock Terrorist Hunt plan.
fn island() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("fall-island", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_full("fall-island", include_str!("scripts/fall_island.txt"), true, (640, 480), BINDS, None))
    })
    .as_ref()
}

/// The slab against the world (`CmdZoneSlabProbe_EX`: the leaf's measured extents and the slab's drawn pose only,
/// never the fall's own numbers): no point of the leaf in solid or under a surface, no wall, frame or floor across
/// it, and it rests on what is under it: points it rests on (8 uu or less over what is under them) on both sides
/// of its middle, one grid row (20 uu) of slack each way, so its centre lies within what holds it up (a slab
/// standing in its frame, hanging off a threshold or floating over steps has no rest point past its middle).
fn assert_lies_on_what_is_under_it(v: &[&str], name: &str) {
    let p = one(v, "[ZoneTest] slab_probe ");
    let bad: Vec<&str> = v.iter().filter(|l| l.contains("[ZoneTest] slab_bad ")).copied().collect();
    let ctx = format!("{name}: `{p}`\n{}\n{}", bad.join("\n"), v.iter().filter(|l| l.contains("[Fall]") || l.contains("[ZoneTest] leaf ") || l.contains("[ZoneTest] island ")).copied().collect::<Vec<_>>().join("\n"));
    assert!(num(p, "n") >= 60.0, "no probe grid: {ctx}");
    assert_eq!(num(p, "in_solid"), 0.0, "the slab is inside the world: {ctx}");
    assert_eq!(num(p, "buried"), 0.0, "the slab is under a surface: {ctx}");
    assert_eq!(num(p, "cut"), 0.0, "something crosses the slab: {ctx}");
    let mid = num(p, "len") / 2.0;
    assert!(num(p, "contact_lo") <= mid + 20.0 && num(p, "contact_hi") >= mid - 20.0, "the slab does not rest on what is under it: {ctx}");
}

fn dump(r: &common::Run) -> String {
    let mut v = r.lines("[Zone");
    v.extend(r.lines("[Fall]"));
    v.join("\n")
}

/// The scene's lines, from its marker to the next one.
fn scene<'a>(r: &'a common::Run, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut on = false;
    for l in r.log.lines() {
        if l.contains("[ZoneTest] scene ") {
            if on {
                break;
            }
            on = l.contains(&format!("[ZoneTest] scene {name} "));
        }
        if on {
            out.push(l);
        }
    }
    assert!(!out.is_empty(), "no scene {name}:\n{}", dump(r));
    out
}

fn one<'a>(v: &[&'a str], needle: &str) -> &'a str {
    v.iter().rev().find(|l| l.contains(needle)).copied().unwrap_or_else(|| panic!("no `{needle}`:\n{}", v.join("\n")))
}

/// Seconds since the run began, from the `[Fall] slab settled t=` field (the slab's own clock).
fn settled_t(v: &[&str]) -> f64 {
    num(one(v, "[Fall] slab settled "), "t")
}

#[test]
fn three_zones_drop_the_door_away_from_the_last_shooter() {
    let Some(r) = shells() else { return };
    let mut reach = Vec::new();
    for name in ["fall_front", "fall_back"] {
        let v = scene(r, name);
        assert!(v.iter().any(|l| l.contains("[Zone] result ") && l.contains("what=fall")), "{name}: no fall:\n{}", v.join("\n"));
        one(&v, "[Fall] drop ");
        let settled = one(&v, "[Fall] slab settled ");
        assert!(settled_t(&v) <= 1.0, "{name}: settled late: `{settled}`");
        // Flat, or tilted past flat onto a lower floor past the door (its far edge on that floor).
        let drop = one(&v, "[Fall] drop ");
        let deg = num(settled, "deg");
        assert!(deg >= 89.0 && (deg <= 91.0 || num(drop, "floor_at_landing") < num(drop, "floor_at_door")), "{name}: `{drop}` / `{settled}`");
        let p = one(&v, "[ZoneTest] fall_probe ");
        assert_eq!(field(p, "broken"), Some("True"), "{name}: `{p}`");
        assert_eq!(field(p, "slab_side"), Some("far"), "{name}: the slab fell toward the shooter: `{p}`");
        assert_eq!(num(p, "debris"), 0.0, "{name}: plank debris left: `{p}`");
        // The latch's hole decals go with the leaf (the slab is a new actor without them).
        assert_eq!(num(p, "holes"), 0.0, "{name}: hole decals left after the fall: `{p}`");
        reach.push(field(p, "reach_far") == Some("True"));
    }
    // The far node of a pair's leaf can sit by the closed partner leaf (the oval-glass pair from the back): reachable
    // on at least one of the two falls; the other is on our list.
    assert!(reach.iter().any(|b| *b), "the far node is reachable after neither fall:\n{}", dump(r));
}

#[test]
fn an_open_door_falls_from_where_it_stands() {
    let Some(r) = aids() else { return };
    let v = scene(r, "open");
    let now = one(&v, "[ZoneTest] drop now ");
    assert!(num(now, "deg") >= 30.0, "the door was not open: `{now}`");
    let settled = one(&v, "[Fall] slab settled ");
    assert_eq!(field(settled, "yaw"), field(now, "yaw"), "the slab's yaw is not the door's: `{now}` / `{settled}`");
}

#[test]
fn steps_behind_the_door_do_not_bury_the_slab() {
    let Some(r) = aids() else { return };
    let v = scene(r, "steps");
    let pick = one(&v, "[ZoneTest] special ");
    let drop = one(&v, "[Fall] drop ");
    assert!(num(drop, "floor_at_landing") < num(drop, "floor_at_door") - 7.0, "no floor drop at this door: `{pick}` `{drop}`");
    assert_lies_on_what_is_under_it(&v, "steps");
}

/// Play mark 0003 (critical C1): the pair's leaves, 10 degrees off their frame when they fell, stood in the frame at
/// 10 degrees (the arc trace started inside the frame and read that as a wall).
#[test]
fn the_island_pair_falls_clear_of_its_frame() {
    let Some(r) = island() else { return };
    for name in ["island_22", "island_23"] {
        let v = scene(r, name);
        one(&v, "[Fall] slab settled ");
        assert_lies_on_what_is_under_it(&v, name);
    }
}

/// Play mark 0002 (I1): the door over the stairs sank its near end under the level floor past the threshold.
#[test]
fn the_island_stairs_door_lies_on_the_steps() {
    let Some(r) = island() else { return };
    let v = scene(r, "island_24");
    one(&v, "[Fall] slab settled ");
    assert_lies_on_what_is_under_it(&v, "island_24");
}

#[test]
fn a_wall_in_the_arc_stops_the_slab() {
    let Some(r) = aids() else { return };
    let v = scene(r, "corridor");
    let drop = one(&v, "[Fall] drop ");
    let settled = one(&v, "[Fall] slab settled ");
    assert!(num(drop, "stop_deg") < 90.0, "no blocked arc: `{drop}`");
    assert!(num(settled, "deg") <= num(drop, "stop_deg") + 1.0, "the slab went past the wall: `{drop}` / `{settled}`");
}

#[test]
fn a_charge_on_the_door_goes_without_its_blast() {
    let Some(r) = aids() else { return };
    let v = scene(r, "charge");
    let drop = one(&v, "[Fall] drop ");
    assert!(num(drop, "charges") >= 1.0, "no charge was on the door: `{drop}`\n{}", v.join("\n"));
    let p = one(&v, "[ZoneTest] fall_probe ");
    assert_eq!(num(p, "charges"), 0.0, "a charge is left: `{p}`");
    assert!(!v.iter().any(|l| l.contains("[Breach] detonate")), "the charge went off:\n{}", v.join("\n"));
}

#[test]
fn an_objective_sees_the_door_destroyed() {
    let Some(r) = shells() else { return };
    let drops = r.lines("[Fall] drop ");
    assert!(!drops.is_empty() && drops.iter().all(|l| field(l, "objective") == Some("True")), "{}", drops.join("\n"));
}

#[test]
fn nothing_blocks_after_the_fall() {
    let Some(r) = aids() else { return };
    let v = scene(r, "walk");
    let p = one(&v, "[ZoneTest] fall_probe ");
    assert!(num(p, "player_depth") > 20.0, "the player did not walk past the door line: `{p}`");
    assert_eq!(field(p, "floor_trace_slab"), Some("False"), "the slab stops a trace along the floor: `{p}`");
}

#[test]
fn a_restart_restores_the_door() {
    let Some(r) = shells() else { return };
    let v = scene(r, "restart");
    let p = one(&v, "[ZoneTest] fall_probe ");
    assert!(field(p, "broken") == Some("False") && num(p, "slabs") == 0.0 && num(p, "parts") == 4.0, "`{p}`");
    assert!(r.lines("[Zone] built ").len() >= 2, "the zones were not built again:\n{}", dump(r));
}
