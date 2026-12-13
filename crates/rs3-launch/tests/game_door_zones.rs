//! Door zones: hidden,
//! non-blocking touch parts on every door (two on the latch, one on each hinge) that a shotgun pellet touches
//! from either face. Every part event is one `[Zone] ...` line; the test aids log `[ZoneTest] ...`. Banking House at a fixed
//! 12 fps, headless. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`).

mod common;

use std::sync::OnceLock;

/// Keys bound for every zone run (`user.ini` [Engine.Input] names, see the scripts for the VK codes).
const BINDS: &[(&str, &str)] = &[
    ("F2", "CmdZoneDoor_EX"),
    ("F3", "CmdZoneSpawn_EX"),
    ("F4", "CmdZoneNext_EX"),
    ("F5", "CmdZoneFace_EX"),
    ("F6", "CmdZoneFaceBack_EX"),
    ("F7", "CmdZoneSwing_EX"),
    ("F8", "CmdZoneProbe_EX"),
    ("F9", "CmdZoneAim_EX"),
    ("NumPad7", "CmdZoneBullets_EX"),
    ("NumPad5", "PrimaryFire"),
    ("NumPad6", "Hold_EX"),
    ("Y", "CmdZoneSafe_EX"),
    ("O", "CmdLockDoor_EX"),
    ("Insert", "CmdZoneFaceAway_EX"),
    ("Delete", "CmdZoneFaceToward_EX"),
    ("Home", "CmdZoneFaceFar_EX"),
    ("End", "CmdZoneDoorProbe_EX"),
    ("PageUp", "CmdZoneFrag_EX"),
    ("PageDown", "CmdZoneBreakLoud_EX"),
    ("NumPad0", "CmdZoneRemoveParts_EX"),
    ("NumPad1", "CmdZoneMarkLatch_EX"),
    ("NumPad2", "CmdZoneHitBoth_EX"),
    ("NumPad3", "CmdZoneTerro_EX"),
    ("NumPad8", "CmdZoneScene_EX"),
    ("NumPad9", "CmdZoneSceneB_EX"),
    ("C", "CmdZoneCensus_EX"),
    ("V", "CmdZoneSceneC_EX"),
    ("G", "CmdZoneDropNow_EX"),
    ("L", "SearchRestart_EX"),
    ("Q", "CmdZoneIslandHole_EX"),
    ("E", "CmdTestGodAmmo_EX"),
    ("R", "CmdKitBreachGunSelf_EX"),
    ("T", "CmdTestNoTerro_EX"),
    ("N", "NextMember_EX"),
    ("I", "CmdZoneSceneIsland_EX"),
    ("K", "CmdKitBreachGun_EX"),
    ("P", "CmdBreachGunProbe_EX"),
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

fn dump(r: &common::Run) -> String {
    let mut v = r.lines("[Zone");
    v.extend(r.lines("[SmartTarget] command Cmd"));
    v.join("\n")
}

/// The probe run: two door models, each zone shot once from each face by the player with a stock pump
/// shotgun (his primary, from the plan: a weapon given in the mission has no first-person parts and never
/// leaves its raise), then the second door swung 60 degrees, its parts probed and its latch shot. Script profiler on.
fn probe() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        // A GPU run: the player's first-person weapon only animates (raise, pump) when it is drawn.
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_door_zones probe", &why);
            return None;
        }
        common::fixed_fps(12);
        let plan = common::plan_with("zones-probe", common::player_m1);
        let script = include_str!("scripts/zones_probe.txt").replace("{PLAN}", &plan.display().to_string());
        Some(common::run_prof("zones-probe", &script, true, BINDS))
    })
    .as_ref()
}

/// Each `[ZoneTest] face ...` line with the `[Zone] touch` lines that follow it, up to the next face line.
fn shots(r: &common::Run) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for l in r.log.lines() {
        if l.contains("[ZoneTest] face ") {
            out.push((l, Vec::new()));
        } else if l.contains("[Zone] touch ")
            && let Some(last) = out.last_mut()
        {
            last.1.push(l);
        }
    }
    out
}

#[test]
fn a_shell_touches_each_zone_from_each_face() {
    let Some(r) = probe() else { return };
    let doors = r.lines("[ZoneTest] door ");
    let meshes: Vec<&str> = doors.iter().filter_map(|l| field(l, "mesh")).collect();
    assert!(meshes.len() >= 2 && meshes[0] != meshes[1], "two door models:\n{}", dump(r));
    let mut seen = Vec::new();
    for (face, touches) in shots(r) {
        let (door, zone, side) = (field(face, "door").unwrap(), field(face, "zone").unwrap(), field(face, "face").unwrap());
        if field(face, "ok") != Some("True") {
            continue;
        }
        let hit = touches.iter().any(|t| {
            field(t, "door") == Some(door)
                && field(t, "zone") == Some(zone)
                && field(t, "weapon_type") == Some("3")
                && num(t, "dist") < 220.0
                && field(t, "face") == Some(side)
        });
        assert!(hit, "no touch of {door} {zone} from the {side} face after `{face}`:\n{}", dump(r));
        seen.push(format!("{door}:{zone}:{side}"));
    }
    seen.sort();
    seen.dedup();
    // 2 models x 3 zones x 2 faces, plus the swung latch (counted once more on its door).
    assert!(seen.len() >= 12, "12 zone/face pairs shot, got {}: {seen:?}\n{}", seen.len(), dump(r));
}

#[test]
fn the_parts_follow_the_leaf() {
    let Some(r) = probe() else { return };
    let swung = r.lines("[ZoneTest] swing ");
    let door = swung.first().and_then(|l| field(l, "door")).unwrap_or_else(|| panic!("no swing:\n{}", dump(r)));
    // The scene: only the player's pellets reach the test door. A stock round on an unlocked door stops it mid-swing
    // or pushes it (R6IORotatingDoor.OpenDoorWhenHit), so a terrorist firing at the player would undo the swing aid.
    let stray: Vec<&str> = r
        .lines("[Zone] touch ")
        .into_iter()
        .filter(|l| field(l, "door") == Some(door) && !field(l, "by").is_some_and(|b| b.starts_with("R6Rainbow")))
        .collect();
    assert!(stray.is_empty(), "rounds not the player's hit the test door:\n{}", stray.join("\n"));
    let parts: Vec<&str> = r.lines("[ZoneTest] part ").into_iter().filter(|l| field(l, "door") == Some(door)).collect();
    assert_eq!(parts.len(), 4, "four parts probed on the swung door (two on the latch):\n{}", dump(r));
    for p in &parts {
        assert!(num(p, "deg") >= 30.0 && num(p, "off") <= 2.0, "a part is off its swung leaf: `{p}`");
    }
    // The last face line is the swung latch; it must be touched.
    let all = shots(r);
    let (face, touches) = all.last().expect("a face line");
    assert!(num(face, "deg") >= 30.0 && field(face, "zone") == Some("latch"), "the last shot is the swung latch: `{face}`");
    assert!(
        touches.iter().any(|t| field(t, "zone") == Some("latch") && field(t, "door") == field(face, "door")),
        "the swung latch was not touched:\n{}",
        dump(r)
    );
}

#[test]
fn the_part_never_ticks() {
    let src = std::fs::read_to_string(common::root().join("mods-src/smart-target/Classes/SmartTargetDoorZone.uc")).expect("SmartTargetDoorZone.uc");
    let code: String = src.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    assert!(!code.contains("Tick("), "SmartTargetDoorZone has a Tick");
    assert!(code.contains("bAlwaysTick=false") || !code.contains("bAlwaysTick=true"), "SmartTargetDoorZone asks to tick");
    let Some(r) = probe() else { return };
    let report = std::fs::read_to_string(r.session.join("script-prof.txt")).expect("script-prof.txt");
    assert!(report.contains("SmartTarget."), "the profile sees our package:\n{report}");
    assert!(!report.contains("SmartTargetDoorZone.Tick"), "a zone part ticks:\n{report}");
}

// ---------------------------------------------------------------------------------------------------------------
// The manager and the zone rule.

/// A GPU run of `script` (the player's M1 from the plan, `{PLAN}` in the script) at a fixed 12 fps.
fn gpu_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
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

fn rule() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gpu_run(&RUN, "zones-rule", include_str!("scripts/zones_rule.txt"))
}

fn swing() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gpu_run(&RUN, "zones-swing", include_str!("scripts/zones_swing.txt"))
}

fn island() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("zones-island", &why);
            return None;
        }
        common::fixed_fps(12);
        let plan = common::plan_of("zones-island", "Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln", common::player_m1);
        let script = include_str!("scripts/zones_island.txt").replace("{PLAN}", &plan.display().to_string());
        Some(common::run_full("zones-island", &script, true, (640, 480), BINDS, None))
    })
    .as_ref()
}

/// The same Island_Dawn run on the play profile (ECT, SupplyDrop, Iron Wrath, Athena Sword and our layer).
fn island_play() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("zones-island-play", &why);
            return None;
        }
        let Some((layers, keyword)) = common::overhaul_layers() else {
            common::skipped("zones-island-play", "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        let plan = common::plan_of("zones-island-play", "Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln", common::player_m1);
        // A modded load is slower: the mission's frames move 300 later.
        let script = common::shifted(&include_str!("scripts/zones_island.txt").replace("{PLAN}", &plan.display().to_string()), 300);
        Some(common::run_mod_gpu("zones-island-play", &script, true, BINDS, layers, &keyword))
    })
    .as_ref()
}

fn pair() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gpu_run(&RUN, "zones-pair", include_str!("scripts/zones_pair.txt"))
}

fn selftest() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_door_zones selftest", &why);
            return None;
        }
        Some(common::run_full("zones-selftest", include_str!("scripts/smart_cmd_selftest.txt"), false, (640, 480), &[], None))
    })
    .as_ref()
}

/// The log lines from the first line containing `from` up to (not including) the next line containing `to`.
fn between<'a>(r: &'a common::Run, from: &str, to: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut on = false;
    for l in r.log.lines() {
        if !on && l.contains(from) {
            on = true;
            out.push(l);
            continue;
        }
        if on && l.contains(to) {
            break;
        }
        if on {
            out.push(l);
        }
    }
    out
}

/// The scene's lines: from its `[ZoneTest] scene <name>` marker (an aid logs it) to the next scene marker.
fn scene<'a>(r: &'a common::Run, name: &str) -> Vec<&'a str> {
    let v = between(r, &format!("[ZoneTest] scene {name} "), "[ZoneTest] scene ");
    assert!(!v.is_empty(), "no scene {name}:\n{}", dump(r));
    v
}

fn has(v: &[&str], needle: &str) -> bool {
    v.iter().any(|l| l.contains(needle))
}

#[test]
fn the_result_table() {
    let Some(r) = selftest() else { return };
    let got = r.lines("zone-test result");
    for want in [
        "gone=1 zone=1 shut=1 toward=0 fallen=0: latch_open",
        "gone=1 zone=1 shut=1 toward=1 fallen=0: latch_unlocked",
        // A latch hit destroys the lock on a door standing open too.
        "gone=1 zone=1 shut=0 toward=0 fallen=0: latch_unlocked",
        "gone=2 zone=2 shut=1 toward=0 fallen=0: none",
        "gone=6 zone=4 shut=1 toward=0 fallen=0: none",
        "gone=3 zone=1 shut=1 toward=0 fallen=0: latch_open",
        "gone=5 zone=1 shut=1 toward=1 fallen=0: latch_unlocked",
        // L-T-B, T-B-L, B-L-T: the door falls on the third hit only.
        "gone=3 zone=2 shut=0 toward=0 fallen=0: none",
        "gone=7 zone=4 shut=0 toward=0 fallen=0: fall",
        "gone=6 zone=4 shut=1 toward=1 fallen=0: none",
        "gone=7 zone=1 shut=1 toward=1 fallen=0: fall",
        "gone=5 zone=1 shut=1 toward=0 fallen=0: latch_open",
        "gone=7 zone=2 shut=0 toward=0 fallen=0: fall",
        "gone=7 zone=1 shut=0 toward=0 fallen=1: none",
    ] {
        assert!(got.iter().any(|l| l.contains(want)), "missing `{want}`:\n{}", got.join("\n"));
    }
}

#[test]
fn the_latch_opens_a_door_that_swings_away_and_unlocks_one_that_swings_toward() {
    let Some(r) = rule() else { return };
    let away = scene(r, "latch_away");
    assert!(has(&away, "[Zone] hit ") && has(&away, "zone=latch"), "no latch hit (away):\n{}", away.join("\n"));
    assert!(has(&away, "[Zone] result ") && has(&away, "what=latch_open"), "away: not latch_open:\n{}", away.join("\n"));
    let st = away.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("away door state");
    assert!(num(st, "lock_hp") == 0.0 && field(st, "locked") == Some("False") && num(st, "deg") > 30.0, "away: `{st}`");
    let toward = scene(r, "latch_toward");
    assert!(has(&toward, "what=latch_unlocked"), "toward: not latch_unlocked:\n{}", toward.join("\n"));
    let st = toward.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("toward door state");
    assert!(num(st, "lock_hp") == 0.0 && field(st, "locked") == Some("False") && num(st, "deg") < 5.0, "toward: `{st}`");
}

/// The shell that destroys the latch leaves a hole decal on
/// both faces of the leaf (SmartTargetDoorHole, a projector attached to the leaf so it swings with it), on a door of
/// either swing.
#[test]
fn the_latch_shell_leaves_a_hole_on_both_faces() {
    let Some(r) = rule() else { return };
    for name in ["latch_away", "latch_toward"] {
        let v = scene(r, name);
        // The scene's door states: the decals are removed after them for the base frame of the pixel test.
        let st = v.iter().rev().find(|l| l.contains("[ZoneTest] door_state ") && num(l, "holes") > 0.0).unwrap_or_else(|| panic!("{name}: no door state with holes\n{}", v.join("\n")));
        assert_eq!(num(st, "holes"), 2.0, "{name}: not two hole decals at the latch: `{st}`\n{}", v.join("\n"));
        // Fix pass 6: the decals no longer ride the leaf through the engine's relative projection (it draws them half a
        // texture span off once the leaf moves); each puts itself back at the latch and attaches afresh as the leaf moves.
        assert!(has(&v, "[Zone] hole ") && v.iter().any(|l| l.contains("[Zone] hole ") && l.contains("faces=2") && l.contains("relative=False")), "{name}: no hole line:\n{}", v.join("\n"));
    }
}

/// The `hole_*` frames of the run as PPMs in RS3_TEST_SHOT_DIR, for a look (when it is set).
fn dump_hole_shots(r: &common::Run) {
    let Ok(dir) = std::env::var("RS3_TEST_SHOT_DIR") else { return };
    for (name, img) in r.shots.iter().filter(|(n, _)| n.starts_with("hole_")) {
        let mut ppm = format!("P6\n{} {}\n255\n", img.w, img.h).into_bytes();
        ppm.extend(img.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), ppm);
    }
}

/// Fix pass 4: the leaf swings right after the shell that made the holes, so the decals must be where the
/// latch's faces are at the door's new yaw (the door state's `hole_err` is the worst distance of a hole from them).
#[test]
fn the_hole_decals_follow_the_leaf_after_the_swing() {
    let Some(r) = rule() else { return };
    let v = scene(r, "latch_away");
    let st = v.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("away door state");
    assert!(num(st, "deg") > 30.0 && num(st, "holes") + num(st, "hole_err") >= 0.0, "the door did not swing: `{st}`");
    dump_hole_shots(r);
    assert!(num(st, "hole_err") <= 6.0, "the holes stayed behind the swinging leaf: `{st}`\n{}", v.join("\n"));
}

/// How much of a window of `shot` is darker than the same view in `base` (the decals removed): the share of the window's
/// pixels (a camera that sways a pixel between the two frames leaves thin edge lines, a few per cent), the centroid and
/// the bounding box of those pixels in the window.
struct Dark {
    share: f64,
    cx: f64,
    cy: f64,
    fill: f64,
}

fn darkened(shot: &d3d8::Image, base: &d3d8::Image, win: (u32, u32, u32, u32)) -> Dark {
    assert_eq!((shot.w, shot.h), (base.w, base.h), "frame sizes differ");
    let (wx, wy, ww, wh) = win;
    let (mut n, mut sx, mut sy) = (0usize, 0f64, 0f64);
    let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0u32, u32::MAX, 0u32);
    for y in wy..wy + wh {
        for x in wx..wx + ww {
            let i = ((y * shot.w + x) * 4) as usize;
            let lum = |im: &d3d8::Image| im.rgba[i] as i32 + im.rgba[i + 1] as i32 + im.rgba[i + 2] as i32;
            if lum(base) - lum(shot) > 60 {
                n += 1;
                sx += x as f64;
                sy += y as f64;
                (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            }
        }
    }
    let share = n as f64 / (ww * wh) as f64;
    if n == 0 {
        return Dark { share, cx: 0.0, cy: 0.0, fill: 0.0 };
    }
    Dark { share, cx: sx / n as f64, cy: sy / n as f64, fill: n as f64 / ((x1 - x0 + 1) as f64 * (y1 - y0 + 1) as f64) }
}

/// The share of a window of `shot` brighter than the same view in `base` (a wash: our mark in an earlier test build).
fn brightened(shot: &d3d8::Image, base: &d3d8::Image, win: (u32, u32, u32, u32)) -> f64 {
    let (wx, wy, ww, wh) = win;
    let mut n = 0usize;
    for y in wy..wy + wh {
        for x in wx..wx + ww {
            let i = ((y * shot.w + x) * 4) as usize;
            let lum = |im: &d3d8::Image| im.rgba[i] as i32 + im.rgba[i + 1] as i32 + im.rgba[i + 2] as i32;
            if lum(shot) - lum(base) > 60 {
                n += 1;
            }
        }
    }
    n as f64 / (ww * wh) as f64
}

/// Our black box (fix pass 4): the hole decal is a hole on the leaf where the zone was shot, round and a few tens
/// of uu across, not a black rectangle and not repeated. The latch shot from the toward side is compared with the same
/// view without the decals (an aid removes the test door's parts and holes): in a 160 x 120 window round the aim point
/// (the zone's centre, the hole's centre a few px under it) the decal darkens a compact blob there (between 2.5% and
/// 35% of the window: a hole a few tens of uu across, not a box).
#[test]
fn the_hole_decal_is_a_round_hole_not_a_black_box() {
    let Some(r) = rule() else { return };
    dump_hole_shots(r);
    let shot = |n: &str| &r.shots.iter().find(|(m, _)| m == n).unwrap_or_else(|| panic!("no shot {n}")).1;
    let (s, b) = (shot("hole_toward"), shot("hole_toward_base"));
    let (cx, cy) = (s.w / 2, s.h / 2);
    let (hx, hy) = (cx, cy + 12);
    let d = darkened(s, b, (hx - 80, hy - 60, 160, 120));
    let msg = format!("share={:.3} centroid=({:.0},{:.0}) fill={:.2} frame={}x{}", d.share, d.cx, d.cy, d.fill, s.w, s.h);
    assert!(d.share >= 0.025, "no hole where the zone was shot: {msg}");
    assert!(d.share <= 0.35, "a black box, not a hole: {msg}");
    assert!((d.cx - hx as f64).abs() < 25.0 && (d.cy - hy as f64).abs() < 30.0, "hole off the aimed zone: {msg}");
    assert!(d.fill < 0.85, "a filled rectangle: {msg}");
    // No wash: the decal's whole footprint (the leaf round the aim) is not brighter than without it.
    let wash = brightened(s, b, (cx - 150, cy - 130, 300, 160));
    assert!(wash < 0.03, "the leaf is brighter where the decal is: {:.3} brightened ({msg})", wash);
}

/// The frame's draw list of a mark (`marks/NNNN/draws.jsonl`), the draws as JSON values.
fn mark_draws(r: &common::Run, n: u32) -> Vec<serde_json::Value> {
    let p = r.session.join(format!("marks/{n:04}/draws.jsonl"));
    let t = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    t.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|d| d["kind"] == "draw").collect()
}

/// (source factor, destination factor) counts of the projected draws (stage 0 with texture-transform flags 259) of a list.
fn projected_blends(draws: &[serde_json::Value]) -> std::collections::BTreeMap<(i64, i64), usize> {
    let mut m = std::collections::BTreeMap::new();
    for d in draws {
        if d["stages"][0]["TEXTURETRANSFORMFLAGS"] == 259 {
            *m.entry((d["rs"]["SRCBLEND"].as_i64().unwrap_or(-1), d["rs"]["DESTBLEND"].as_i64().unwrap_or(-1))).or_default() += 1;
        }
    }
    m
}

/// Play mark 0001 in an earlier test build (fix pass 4): the latch decal washed the leaf near-white. The frame's draw list
/// showed the decal's draws with NO texture bound in a modulate-2x blend (source DESTCOLOR, destination SRCCOLOR): an
/// unbound texture reads as white, and white doubles the leaf. Our decal's draws (the projected draws a mark with the
/// decals has over a mark without them) must use the 1x modulate blend (source DESTCOLOR, destination ZERO: the list leaves a default
/// factor out, so its destination reads -1), where white leaves the leaf as it is, and so does a missing texture. The wash itself did not reproduce on Bank (the texture was
/// bound there); the cause of the unbound texture on Island_Dawn is open.
#[test]
fn the_hole_decal_blend_leaves_the_leaf_alone_when_its_texture_is_missing() {
    let Some(r) = rule() else { return };
    // The first mark has the decals; the last one (the second or a repeat) is after an aid removed them.
    let last = (2..=3).rev().find(|n| r.session.join(format!("marks/{n:04}/draws.jsonl")).exists()).expect("a second mark");
    let (with, without) = (projected_blends(&mark_draws(r, 1)), projected_blends(&mark_draws(r, last)));
    let more = |k: (i64, i64)| with.get(&k).copied().unwrap_or(0) as i64 - without.get(&k).copied().unwrap_or(0) as i64;
    let msg = format!("projected blends with the decals {with:?}, without {without:?}");
    assert!(more((9, -1)) >= 2, "the decals' draws (two faces) are not modulate 1x (DESTCOLOR, ZERO): {msg}");
    assert_eq!(more((9, 3)), 0, "the decals' draws are modulate 2x (DESTCOLOR, SRCCOLOR): a missing texture doubles the leaf: {msg}");
}

/// Play mark in an earlier test build (Island_Dawn): the latch decal's draws had NO texture bound (the leaf washed white). The
/// same latch shell on three of our Island_Dawn doors (13, 5, 24), a mark (the frame's draw list) after each, the
/// door swung between: the decal texture is a 256 x 256 DXT5 when the holes are made (`[Zone] hole ... tex fmt=8
/// usize=256`) and every projected modulate draw of the list has a texture bound. ALL GREEN: the unbound texture did
/// not reproduce here (JIT, native, 1080p, the play profile, 24000 frames into the mission, a mark 4 frames after the
/// shell, a swung door, after a restart; a test machine's GPU); these are guards, the cause on our machine is open.
#[test]
fn the_hole_decal_has_its_texture_on_the_owners_island_dawn_doors() {
    island_decal_texture(island());
}

/// The same after an in-mission restart (players restart missions: a decal texture whose data a level change dropped).
#[test]
fn the_hole_decal_has_its_texture_after_a_restart() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    island_decal_texture(
        RUN.get_or_init(|| {
            if let Some(why) = common::skip_reason(true) {
                common::skipped("zones-island-restart", &why);
                return None;
            }
            common::fixed_fps(12);
            let plan = common::plan_of("zones-island-restart", "Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln", common::player_m1);
            let script = include_str!("scripts/zones_island_restart.txt").replace("{PLAN}", &plan.display().to_string());
            Some(common::run_full("zones-island-restart", &script, true, (640, 480), BINDS, None))
        })
        .as_ref(),
    );
}

/// The same on the play profile (our mods), where the wash was seen.
#[test]
fn the_hole_decal_has_its_texture_on_island_dawn_on_the_play_profile() {
    island_decal_texture(island_play());
}

fn island_decal_texture(r: Option<&'static common::Run>) {
    let Some(r) = r else { return };
    let holes = r.lines("[Zone] hole ");
    assert!(holes.len() >= 2, "{} holes on Island_Dawn:\n{}", holes.len(), dump(r));
    for h in &holes {
        assert!(h.contains("tex fmt=8 usize=256 vsize=256"), "the decal texture when the holes were made: {h}");
    }
    for n in 1..=3u32 {
        let draws = mark_draws(r, n);
        let unbound: Vec<String> = draws
            .iter()
            .filter(|d| d["stages"][0]["TEXTURETRANSFORMFLAGS"] == 259 && d["rs"]["SRCBLEND"] == 9 && d["stages"][0]["texture"].is_null())
            .map(|d| format!("draw {} count {}", d["i"], d["count"]))
            .collect();
        assert!(unbound.is_empty(), "mark {n}: projected draws with no texture bound: {unbound:?}\n{}", holes.join("\n"));
    }
}

/// The test list's first step (god mode on, infinite ammo): CmdTestGodAmmo_EX sets (not toggles)
/// the player's and his team's god mode, and CmdKitBreachGunSelf_EX puts the breaching shotgun into the player's item
/// slot 4 and in his hands. The log shows each.
#[test]
fn the_test_lists_first_step_sets_god_mode_and_the_shotgun() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("god-ammo", &why);
                return None;
            }
            common::fixed_fps(12);
            let plan = common::plan_with("god-ammo", |_| {});
            Some(common::run_full("god-ammo", &include_str!("scripts/god_ammo.txt").replace("{PLAN}", &plan.display().to_string()), false, (640, 480), BINDS, None))
        })
        .as_ref()
    else {
        return;
    };
    assert!(r.log.contains("[ZoneTest] god player=True"), "the player's god mode:\n{}", dump(r));
    let team: Vec<&str> = r.log.lines().filter(|l| l.contains("[ZoneTest] godteam ")).collect();
    let team = &team[team.len().saturating_sub(3)..];
    assert!(team.len() >= 3 && team.iter().all(|l| l.contains("god=True")), "the team's god mode: {team:?}");
    let kit = r.log.lines().find(|l| l.contains("[GunTest] kit self") && l.contains("SmartTargetBreachGun")).unwrap_or_else(|| panic!("the shotgun in slot 4:\n{}", dump(r)));
    // breaching shot gun is not pulling out): a weapon given in the mission had no first-person hands and
    // weapon (the log: `Accessed None` in R6Weapons.PawnIsMoving), so nothing was in his hands and it could not fire.
    assert!(kit.contains("fp=True/True"), "no first-person hands and weapon on the self-kit: {kit}");
    assert!(!r.log.lines().any(|l| (l.contains("SmartTargetBreachGun") || l.contains("PawnIsMoving") || l.contains("PawnStoppedMoving")) && l.contains("Accessed None")), "Accessed None on the gun:\n{}", dump(r));
    assert!(r.log.lines().any(|l| l.contains("[ZoneTest] pellet ")), "the breaching shotgun did not fire:\n{}", dump(r));
    // Fix pass 5: the terrorists are removed, and the self-kit follows the player to the next team member (his hands too).
    assert!(r.log.lines().any(|l| l.contains("[ZoneTest] noterro removed=") && !l.contains("removed=0")), "no terrorist removed:\n{}", dump(r));
    let kits: Vec<&str> = r.log.lines().filter(|l| l.contains("[GunTest] kit self") && l.contains("SmartTargetBreachGun")).collect();
    let who = |l: &str| l.split_whitespace().nth(4).unwrap_or("").to_string();
    assert!(kits.len() >= 2 && who(kits[0]) != who(kits[kits.len() - 1]), "the self-kit did not follow the member switch: {kits:?}");
    assert!(kits.iter().all(|l| l.contains("fp=True/True")), "a self-kit without its hands: {kits:?}");
}

/// Our test list on build 4 (fix pass 5): the aids of a scene run in ONE frame, and a Face took any spot SetLocation
/// accepted. Door 5's far back face (400 uu out) was in the jungle outside the building and the Aim in the same frame read a
/// stale eye (aim lines 600 to 2700 uu from the door, the trace into a wall). Each Face now finds a spot with a clear line
/// to the zone, and the Aim in the very frame of the Face hits the door or its parts within 30 uu.
#[test]
fn a_face_and_an_aim_in_one_frame_on_islands_doors_look_at_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(true) {
                common::skipped("zones-island-face", &why);
                return None;
            }
            common::fixed_fps(12);
            let plan = common::plan_of("zones-island-face", "Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln", common::player_m1);
            let script = include_str!("scripts/zones_island_face.txt").replace("{PLAN}", &plan.display().to_string());
            Some(common::run_full("zones-island-face", &script, true, (640, 480), BINDS, None))
        })
        .as_ref()
    else {
        return;
    };
    let faces = r.lines("[ZoneTest] face ");
    let aims = r.lines("[ZoneTest] aim ");
    assert_eq!(faces.len(), 3, "three faces:\n{}", dump(r));
    assert_eq!(aims.len(), 3, "three aims:\n{}", dump(r));
    for (f, a) in faces.iter().zip(aims.iter()) {
        assert!(f.contains(" los=True "), "no clear line from the spot: {f}");
        let door = field(a, "door").unwrap_or("");
        assert!(num(a, "short") < 30.0, "the aim in the face's frame misses the door by {} uu (trace_hit {}): {a}\n{f}", num(a, "short"), field(a, "trace_hit").unwrap_or("?"));
        assert!(door.starts_with("R6IORotatingDoor"), "{a}");
    }
    // Door 5's far face, our out-of-bounds case: found a spot nearer than the 400 uu that was outside.
    let far = faces.iter().find(|l| l.contains("door=R6IORotatingDoor5 ")).expect("door 5");
    assert!(num(far, "out") < 400.0 && num(far, "out") >= 60.0, "door 5 far: {far}");
}

#[test]
fn both_hinges_alone_move_nothing() {
    let Some(r) = rule() else { return };
    let v = scene(r, "hinges");
    let hits: Vec<&&str> = v.iter().filter(|l| l.contains("[Zone] hit ")).collect();
    assert!(hits.iter().any(|l| l.contains("zone=hinge_top")) && hits.iter().any(|l| l.contains("zone=hinge_bottom")), "both hinges hit:\n{}", v.join("\n"));
    assert!(v.iter().filter(|l| l.contains("[Zone] result ")).all(|l| l.contains("what=none")), "a hinge moved something:\n{}", v.join("\n"));
    let st = v.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("door state");
    assert!(num(st, "deg") < 5.0 && field(st, "gone") == Some("6"), "the door moved or the bits are wrong: `{st}`");
}

/// Play mark 0002 (fix pass 4): after the latch shell swung the leaf, the top hinge took a shell and the bottom hinge
/// never did (aimed at many times, not one touch). The order latch, top hinge, bottom hinge on a door that swings away
/// from the shooter and on one that swings toward him: each zone takes its shell from where the leaf stands then, and
/// the third drops the door.
#[test]
fn after_the_latch_both_hinges_still_take_shells() {
    let Some(r) = swing() else { return };
    for name in ["latch_away", "latch_toward"] {
        let v = scene(r, name);
        for z in ["latch", "hinge_top", "hinge_bottom"] {
            assert!(v.iter().any(|l| l.contains("[Zone] hit ") && l.contains(&format!("zone={z} "))), "{name}: no {z} hit:\n{}", v.join("\n"));
        }
        assert!(has(&v, "what=fall"), "{name}: the third zone did not drop the door:\n{}", v.join("\n"));
    }
}

#[test]
fn a_rifle_a_fragment_and_a_far_shot_do_nothing() {
    let Some(r) = rule() else { return };
    for (name, why) in [("rifle", "why=weapon"), ("far", "why=range"), ("frag", "")] {
        let v = scene(r, name);
        assert!(!has(&v, "[Zone] hit "), "{name}: a hit:\n{}", v.join("\n"));
        let refused: Vec<&&str> = v.iter().filter(|l| l.contains("[Zone] refused ")).collect();
        assert!(refused.len() <= 1, "{name}: more than one refused line:\n{}", v.join("\n"));
        if !why.is_empty() {
            assert!(refused.len() == 1 && refused[0].contains(why), "{name}: no `{why}`:\n{}", v.join("\n"));
        }
    }
    let warn: Vec<&str> = r.log.lines().filter(|l| l.contains("SmartTargetDoorZone") && (l.contains("Accessed None") || l.contains("ScriptWarning"))).collect();
    assert!(warn.is_empty(), "script warnings:\n{}", warn.join("\n"));
}

#[test]
fn a_terrorists_shotgun_works_the_latch() {
    let Some(r) = pair() else { return };
    let v = scene(r, "terro");
    let by = v.iter().find_map(|l| l.contains("[ZoneTest] terro ").then(|| field(l, "who")).flatten()).unwrap_or_else(|| panic!("no terrorist:\n{}", v.join("\n")));
    assert!(
        v.iter().any(|l| l.contains("[Zone] hit ") && l.contains("zone=latch") && field(l, "by") == Some(by)),
        "no latch hit by {by}:\n{}",
        v.join("\n")
    );
}

#[test]
fn each_leaf_of_a_pair_keeps_its_own_zones() {
    let Some(r) = pair() else { return };
    let v = scene(r, "pair");
    assert!(!has(&v, "what=fall"), "a leaf fell:\n{}", v.join("\n"));
    let gone = |door: &str| {
        v.iter()
            .rev()
            .find(|l| l.contains("[ZoneTest] gone ") && field(l, "door") == Some(door))
            .and_then(|l| field(l, "bits"))
            .unwrap_or_else(|| panic!("no gone line for {door}:\n{}", v.join("\n")))
            .to_string()
    };
    assert_eq!(gone("R6IORotatingDoor93"), "6", "the right leaf: both hinges");
    assert_eq!(gone("R6IORotatingDoor61"), "1", "the left leaf: the latch");
}

#[test]
fn one_shell_that_takes_the_last_two_zones_drops_one_door() {
    let Some(r) = pair() else { return };
    let v = scene(r, "last_two");
    let falls = v.iter().filter(|l| l.contains("[Zone] result ") && l.contains("what=fall")).count();
    assert_eq!(falls, 1, "exactly one fall:\n{}", v.join("\n"));
}

#[test]
fn a_hit_shows_a_burst_and_adds_no_noise() {
    let Some(r) = rule() else { return };
    let hits = r.lines("[Zone] hit ").len();
    let bursts = r.lines("[Zone] burst ");
    assert!(hits > 0 && bursts.len() == hits, "{hits} hits, {} bursts:\n{}", bursts.len(), dump(r));
    let v = scene(r, "latch_away");
    let st = v.iter().find(|l| l.contains("[ZoneTest] door_state ")).expect("a state right after the hit");
    assert!(num(st, "effects") >= 1.0, "no burst effect near the part: `{st}`");
    // Our zone code never makes noise of its own: the shot's own noise is the stock gun's.
    for f in ["SmartTargetDoorZones.uc", "SmartTargetDoorZone.uc"] {
        let src = std::fs::read_to_string(common::root().join("mods-src/smart-target/Classes").join(f)).unwrap();
        assert!(!src.contains("MakeNoise"), "{f} makes noise");
    }
}

#[test]
fn a_door_broken_by_a_charge_loses_its_parts() {
    let Some(r) = rule() else { return };
    let v = scene(r, "broken");
    assert!(!has(&v, "[Zone] hit "), "a hit on a broken door:\n{}", v.join("\n"));
    assert!(v.iter().filter(|l| l.contains("[Zone] refused ")).all(|l| l.contains("why=broken")), "{}", v.join("\n"));
    assert!(v.iter().filter(|l| l.contains("[Zone] refused ")).count() <= 1, "{}", v.join("\n"));
    let st = v.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("door state");
    assert!(field(st, "broken") == Some("True") && num(st, "parts") == 0.0, "parts left on a broken door: `{st}`");
}

#[test]
fn the_stock_lock_band_still_works() {
    let Some(r) = rule() else { return };
    let v = scene(r, "lock_band");
    assert!(!has(&v, "[Zone] "), "zone lines with the parts removed:\n{}", v.join("\n"));
    let st = v.iter().rev().find(|l| l.contains("[ZoneTest] door_state ")).expect("door state");
    assert!(num(st, "parts") == 0.0 && num(st, "lock_hp") < 1000.0, "the lock band took nothing: `{st}`");
}

// ---------------------------------------------------------------------------------------------------------------
// The pack's parts, restarts and cost on the play profile (ECT and SupplyDrop: `common::overhaul_layers`).

fn overhaul(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, gpu: bool, prof: bool) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(gpu) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, keyword)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        let plan = common::plan_with(name, common::player_m1);
        // A modded load is slower: the mission's frames move 300 later.
        let script = common::shifted(&script.replace("{PLAN}", &plan.display().to_string()), 300);
        Some(if prof {
            common::run_mod_prof(name, &script, BINDS, layers, &keyword)
        } else {
            common::run_mod_gpu(name, &script, gpu, BINDS, layers, &keyword)
        })
    })
    .as_ref()
}

fn pack() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul(&RUN, "zones-pack", include_str!("scripts/zones_pack.txt"), true, false)
}

fn pack_prof() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul(&RUN, "zones-pack-prof", "10 map Bank plan {PLAN}\n1470 key 0x59 down\n1473 key 0x59 up\n1580 key 0x59 down\n1583 key 0x59 up\n2100 quit\n", false, true)
}

fn census<'a>(v: &[&'a str]) -> &'a str {
    v.iter().rev().find(|l| l.contains("[ZoneTest] census ")).copied().unwrap_or_else(|| panic!("no census:\n{}", v.join("\n")))
}

#[test]
fn the_play_profile_has_no_pack_parts_after_start() {
    let Some(r) = pack() else { return };
    let removed: f64 = r.lines("[Zone] pack_parts ").iter().map(|l| num(l, "removed")).sum();
    assert!(removed > 0.0, "no pack part removed:\n{}", dump(r));
    let v = scene(r, "pack_start");
    assert_eq!(num(census(&v), "pack"), 0.0, "pack parts left 5 s in: `{}`", census(&v));
    let warn: Vec<&str> = r.log.lines().filter(|l| l.contains("SmartTargetDoorZone") && (l.contains("Accessed None") || l.contains("ScriptWarning"))).collect();
    assert!(warn.is_empty(), "script warnings:\n{}", warn.join("\n"));
}

#[test]
fn two_restarts_leave_three_parts_per_door_and_no_pack_parts() {
    let Some(r) = pack() else { return };
    let v = scene(r, "restarts");
    let c = census(&v);
    assert!(num(c, "doors") > 0.0 && num(c, "parts") == 4.0 * num(c, "doors"), "four parts per door (two on the latch): `{c}`");
    assert!(num(c, "slabs") == 0.0 && num(c, "pack") == 0.0 && num(c, "broken") == 0.0, "`{c}`");
}

#[test]
fn the_zone_rule_works_on_the_play_profile() {
    let Some(r) = pack() else { return };
    let v = scene(r, "pack_rule");
    // Both hinges, then the latch: three hits, the last drops the door (the latch alone is shown on vanilla).
    for z in ["hinge_top", "hinge_bottom", "latch"] {
        assert!(v.iter().any(|l| l.contains("[Zone] hit ") && l.contains(&format!("zone={z} "))), "no {z} hit:\n{}", v.join("\n"));
    }
    assert!(has(&v, "what=fall") && has(&v, "[Fall] slab settled "), "no fall:\n{}", v.join("\n"));
}

#[test]
fn the_zones_cost_no_script_calls() {
    let Some(r) = pack_prof() else { return };
    let report = std::fs::read_to_string(r.session.join("script-prof.txt")).expect("script-prof.txt");
    assert!(report.contains("SmartTarget."), "the profile sees our package");
    assert!(!report.contains("SmartTargetDoorZone.Tick"), "a zone part ticks");
    assert!(!report.contains("SDDoorActor.Tick"), "a pack part still ticks:\n{}", report.lines().filter(|l| l.contains("SDDoorActor")).collect::<Vec<_>>().join("\n"));
}

#[test]
fn without_our_mod_the_pack_parts_are_there() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("zones-no-ours", &why);
                return None;
            }
            let (layers, keyword) = common::overhaul_layers()?;
            common::fixed_fps(12);
            Some(common::run_mod_prof_without_ours("zones-no-ours", "10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n2100 quit\n", layers, &keyword))
        })
        .as_ref()
    else {
        return;
    };
    assert!(r.lines("[Zone] ").is_empty(), "our zones without our mod");
    let report = std::fs::read_to_string(r.session.join("script-prof.txt")).expect("script-prof.txt");
    assert!(report.contains("SDDoorActor"), "the pack's parts are not there without our mod:\n{}", &report[..report.len().min(3000)]);
}

/// Fix pass 4 (Review Focus 4): the next mission in the same process gets its own doors and parts (four per door, two
/// on the latch), no slab and no pack part, and none of the first mission's gone bits.
#[test]
fn the_next_mission_in_the_same_process_gets_its_own_parts() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("zones-next-mission", &why);
                return None;
            }
            common::fixed_fps(12);
            let plan = common::plan_with("zones-next-mission", common::player_m1);
            let script = include_str!("scripts/zones_next_mission.txt").replace("{PLAN}", &plan.display().to_string());
            Some(common::run_full("zones-next-mission", &script, false, (640, 480), BINDS, None))
        })
        .as_ref()
    else {
        return;
    };
    // The scene aid names its markers pack_start, pack_rule, end in turn: the first mission, the second, the end.
    for name in ["pack_start", "pack_rule"] {
        let v = scene(r, name);
        let c = census(&v);
        assert!(num(c, "doors") > 0.0 && num(c, "parts") == 4.0 * num(c, "doors"), "{name}: four parts per door: `{c}`\n{}", dump(r));
        assert!(num(c, "slabs") == 0.0 && num(c, "pack") == 0.0 && num(c, "broken") == 0.0, "{name}: `{c}`");
    }
}

/// Our Bank cards (breach-fix6): every shot of the self-kitted breaching shotgun played the smoke grenade's explosion
/// (its hiss), on Island a frag's. The kit put the gun into item slot 4 but left the pawn's per-slot sound table
/// (R6PawnReplicationInfo, filled per slot by the stock AssignSound at mission start) on the item it replaced: on the Bank
/// plan a grenade, whose single-fire sound is its explosion. After the self-kit and the AI kit the slot's sounds are the
/// breaching shotgun's own.
#[test]
fn a_kitted_breaching_shotgun_fires_with_its_own_sounds() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("kit-sound", &why);
                return None;
            }
            common::fixed_fps(12);
            let plan = common::plan_with("kit-sound", |_| {});
            Some(common::run_full("kit-sound", &include_str!("scripts/kit_sound.txt").replace("{PLAN}", &plan.display().to_string()), false, (640, 480), BINDS, None))
        })
        .as_ref()
    else {
        return;
    };
    // The pawn each kit names (`[GunTest] kit self <pawn> slot4=[...]`, `[GunTest] kit ai <pawn> ...`).
    let kitted = |tag: &str| -> String {
        let l = r.log.lines().find(|l| l.contains(tag) && l.contains("SmartTargetBreachGun")).unwrap_or_else(|| panic!("no `{tag}` line with the shotgun:\n{}", dump(r)));
        l.split(tag).nth(1).and_then(|t| t.split_whitespace().next()).unwrap_or("").to_string()
    };
    let sounds: Vec<&str> = r.log.lines().filter(|l| l.contains("[GunTest] sounds ")).collect();
    for (who, pawn) in [("the player", kitted("[GunTest] kit self ")), ("the AI member", kitted("[GunTest] kit ai "))] {
        let own = format!("[GunTest] sounds {pawn} ");
        assert!(sounds.iter().any(|l| l.contains(&own) && l.contains("all_match=True")), "no matching sound line for {who} ({pawn}): {sounds:?}\n{}", dump(r));
    }
    for l in &sounds {
        assert!(l.contains(" slot4 "), "the kitted slot is item slot 4: {l}");
        assert!(!l.contains("fire=Grenade_"), "slot 4 still fires the replaced grenade's explosion: {l}");
        assert_eq!(field(l, "fire"), field(l, "want"), "slot 4's fire sound is not the breaching shotgun's: {l}");
        assert!(l.contains("all_match=True"), "a per-slot sound of slot 4 is not the breaching shotgun's: {l}");
    }
}
