//! The breaching test list's aids on our play profile (fix pass 6, `test-runs/breaching-fix5.toml` rev 3): the
//! terrorists' removal (`CmdTestNoTerro_EX`) next to the CE pack's camera mod, the self-kit (`CmdKitBreachGunSelf_EX`) run
//! again in a kept mission, and the latch shell's hole decals on our Island_Dawn door. Game-gated: needs
//! `RS3_SMART_TARGET_LAYER` and `RS3_OVERHAUL_DATA` (see `common/mod.rs`).

mod common;

use std::sync::OnceLock;

/// Keys bound for every run (`user.ini` [Engine.Input] names; the scripts use their VK codes).
const BINDS: &[(&str, &str)] = &[
    ("E", "CmdTestGodAmmo_EX"),
    ("T", "CmdTestNoTerro_EX"),
    ("U", "CmdTestTrackProbe_EX"),
    ("R", "CmdKitBreachGunSelf_EX"),
    ("P", "CmdBreachGunProbe_EX"),
    ("Y", "CmdZoneSafe_EX"),
    ("Q", "CmdZoneIslandHole_EX"),
    ("F4", "CmdZoneNext_EX"),
    ("Insert", "CmdZoneFaceAway_EX"),
    ("Delete", "CmdZoneFaceToward_EX"),
    ("F6", "CmdZoneFaceBack_EX"),
    ("F7", "CmdZoneSwing_EX"),
    ("F9", "CmdZoneAim_EX"),
    ("NumPad5", "PrimaryFire"),
    ("NumPad6", "Hold_EX"),
    ("NumPad0", "CmdZoneRemoveParts_EX"),
    ("End", "CmdZoneDoorProbe_EX"),
    ("J", "CmdZoneDecalProbe_EX"),
    ("K", "CmdZoneDecalClear_EX"),
    ("O", "CmdZoneHoleReattach_EX"),
    ("F2", "CmdZoneDoor_EX"),
    ("L", "CmdLockDoor_EX"),
    ("F5", "CmdZoneFace_EX"),
    ("F3", "CmdZoneSwing90_EX"),
    ("H", "CmdZoneHoleToggle_EX"),
    ("B", "CmdTestKillBloodOn_EX"),
];

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim_end_matches(']').trim())
}

fn num(line: &str, key: &str) -> f64 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or(f64::NAN)
}

fn dump(r: &common::Run) -> String {
    let mut v = r.lines("[ZoneTest]");
    v.extend(r.lines("[GunTest]"));
    v.extend(r.lines("[Zone] "));
    v.extend(r.lines("[SmartTarget] command Cmd"));
    v.join("\n")
}

/// A run of `script` (`{PLAN}` in it) on the overhaul profile, drawn on the GPU (the player's first-person weapon only
/// animates when drawn), at a fixed 12 fps.
fn overhaul_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, plan: fn(&str) -> std::path::PathBuf, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, keyword)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        let script = script.replace("{PLAN}", &plan(name).display().to_string());
        Some(common::run_mod_gpu(name, &script, true, BINDS, layers, &keyword))
    })
    .as_ref()
}

fn bank_plan(name: &str) -> std::path::PathBuf {
    common::plan_with(name, |_| {})
}

fn island_plan(name: &str) -> std::path::PathBuf {
    common::plan_of(name, "Island Estate 2/Terrorist Hunt/IL2_TERRORIST_ACTION.pln", common::player_m1)
}

/// Our bank-hole start on Banking House: god and ammo, the terrorists removed (the tracker probe in the very same
/// frame), the self-kit, then the self-kit again as the next test of a kept mission runs it, with the player's weapon
/// probed after each.
fn bank() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-bank", bank_plan, include_str!("scripts/aids_bank.txt"))
}

/// Our crash at bank-hole (fix pass 6): right after `noterro removed=29` the game died in the CE pack's
/// R6FluidCamera (`R6CameraFireTrack.Sample` reading a terrorist the removal had destroyed and the engine had freed).
/// The camera mod keeps each terrorist in an Object (`R6CameraFireTrack.shooter`) and drops it only on its own 0.5 s
/// scan; the engine frees destroyed actors at the end of a tick in which 128 or more wait, and clears only ACTORS'
/// references to them (Engine.dll ULevel::CleanupDestroyed, docs/re/destroyed-actor-free.md). In the frame of the
/// removal no track may still hold a removed terrorist, and no terrorist controller may be left without its pawn (the
/// ECT controllers of removed terrorists ticked on, an `Accessed None` per tick: 140,000 log lines in one
/// session, which pushed the shot's lines out of the bounded game log).
#[test]
fn the_terrorists_removal_leaves_no_tracker_on_a_freed_terrorist() {
    let Some(r) = bank() else { return };
    let removed = r.lines("[ZoneTest] noterro removed=");
    assert!(removed.first().is_some_and(|l| num(l, "removed") > 0.0), "no terrorist removed:\n{}", dump(r));
    let t = r.lines("[ZoneTest] tracks ");
    let t = t.first().unwrap_or_else(|| panic!("no tracker probe:\n{}", dump(r)));
    assert!(num(t, "cams") >= 1.0, "the CE camera mod is not in the profile: {t}");
    // The camera's tracker cleared in the frame of the removal (its Clear() empties the tracks with the observed pawn), so
    // no track still holds a terrorist when the engine frees them at the end of this frame.
    assert_eq!(num(t, "cleared"), num(t, "cams"), "the camera mod still tracks the removed terrorists when the engine frees them: {t}\n{}", r.lines("[ZoneTest] tracks_raw").join("\n"));
    assert_eq!(num(t, "orphan_ai"), 0.0, "terrorist controllers left without a pawn: {t}");
    // Fix round 1: R6ModernHandling's kill blood (switched on first: the pack ships it off) holds the terrorists too; the
    // removal switches it off for half a second (its actor then empties it) and it comes back on.
    assert!(r.log.contains("[ZoneTest] kill_blood on actors=1"), "R6ModernHandling is not in the profile:\n{}", dump(r));
    assert!(removed.first().is_some_and(|l| num(l, "kill_blood_paused") == 1.0), "the removal did not pause the kill blood: {removed:?}");
    assert!(r.log.contains("[ZoneTest] kill_blood back=True"), "the kill blood did not come back on:\n{}", dump(r));
    let flood = r.log.lines().filter(|l| l.contains("Accessed None") && l.contains("TangoAI")).count();
    assert!(flood < 20, "{flood} Accessed None lines from orphaned terrorist controllers");
}

/// shotgun not coming out of stowage (isl-hole-far and isl-hole-other-face, the two tests that keep the mission
/// of isl-hole-near): the self-kit ran again with the breaching shotgun from the first test still in his hands, destroyed
/// it there and switched to a new one. A destroyed weapon has no first-person hands, so its DiscardWeapon state never
/// ends (R6Weapons.DiscardWeapon waits for the hands' FirstPersonAnimOver) and the weapon lock stays on: nothing comes
/// out. After the second self-kit the breaching shotgun in slot 4 is in his hands, the change over and unlocked.
#[test]
fn a_second_self_kit_in_a_kept_mission_leaves_the_shotgun_in_hand() {
    let Some(r) = bank() else { return };
    let kits = r.lines("[GunTest] kit self");
    assert!(kits.len() >= 2, "two self-kits:\n{}", dump(r));
    let probes: Vec<&str> = r.lines("[GunTest] probe ").into_iter().filter(|l| l.contains(" player=True ")).collect();
    assert!(probes.len() >= 2, "two probes of the player:\n{}", dump(r));
    let first = probes[0];
    assert!(first.contains("engine_is_slot4=True") && first.contains("SmartTargetBreachGun"), "the first self-kit: the shotgun not in hand: {first}");
    // The probe 15 s after the second self-kit, before the removal of the terrorists: that removal's free pass clears the
    // pawn's reference to a destroyed weapon (and the weapon guard then arms him again), which would hide the stuck change.
    let second = probes[1];
    assert!(second.contains("engine_is_slot4=True"), "after the second self-kit the weapon in hand is not slot 4's: {second}");
    assert!(second.contains("lock=False") && second.contains("changing=False"), "after the second self-kit the weapon change never ended: {second}");
    assert!(!second.contains("state=DiscardWeapon") && !second.contains("state=RaiseWeapon"), "after the second self-kit: {second}");
    assert!(second.contains("fp=True/True"), "the weapon in hand has no first-person parts: {second}");
}

/// Our isl-hole-near on Island_Dawn door 13, frames before and after the latch shell, a census of the actors
/// round the door after it (a diagnosis run: shots under `RS3_TEST_SHOT_DIR` when set).
fn island() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-island", island_plan, &common::shifted(include_str!("scripts/aids_island.txt"), 300))
}

fn dump_shots(r: &common::Run, prefix: &str) {
    let Ok(dir) = std::env::var("RS3_TEST_SHOT_DIR") else { return };
    for (name, img) in &r.shots {
        let mut ppm = format!("P6\n{} {}\n255\n", img.w, img.h).into_bytes();
        ppm.extend(img.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{prefix}-{name}.ppm")), ppm);
    }
}

#[test]
#[ignore = "diagnosis run: frames and the census round the door, read by hand"]
fn diag_island_latch_shell_frames() {
    let Some(r) = island() else { return };
    dump_shots(r, "island");
    eprintln!("{}", dump(r));
}

/// The same door shot from the face it swings toward: the door stays shut, the leaf faces the player.
fn island_toward() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-island-toward", island_plan, &common::shifted(include_str!("scripts/aids_island_toward.txt"), 300))
}

#[test]
#[ignore = "diagnosis run: frames and the census round the door, read by hand"]
fn diag_island_latch_shell_toward_frames() {
    let Some(r) = island_toward() else { return };
    dump_shots(r, "toward");
    eprintln!("{}", dump(r));
}

/// Diagnosis: the decal's draws at rest and on the moved leaf (two F12 marks).
fn island_marks() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-island-marks", island_plan, &common::shifted(include_str!("scripts/aids_island_marks.txt"), 300))
}

#[test]
#[ignore = "diagnosis run: two marks, read by hand"]
fn diag_island_hole_marks() {
    let Some(r) = island_marks() else { return };
    dump_shots(r, "marks");
    eprintln!("session {}\n{}", r.session.display(), dump(r));
}

/// Our isl-hole-near after the shell: Island_Dawn door 13 shot from the face it swings away from, the leaf then
/// brought to 60 degrees and the player, where he shot from, aimed at the latch where the leaf has it now.
fn island_swung() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-island-swung", island_plan, &common::shifted(include_str!("scripts/aids_island_swung.txt"), 300))
}

/// The pixels of `shot` more than 60 darker (r + g + b) than the same view in `base`, as (x, y).
fn darker(shot: &d3d8::Image, base: &d3d8::Image) -> Vec<(u32, u32)> {
    assert_eq!((shot.w, shot.h), (base.w, base.h), "frame sizes differ");
    let mut out = Vec::new();
    for y in 0..shot.h {
        for x in 0..shot.w {
            let i = ((y * shot.w + x) * 4) as usize;
            let lum = |im: &d3d8::Image| im.rgba[i] as i32 + im.rgba[i + 1] as i32 + im.rgba[i + 2] as i32;
            if lum(base) - lum(shot) > 60 {
                out.push((x, y));
            }
        }
    }
    out
}

/// shot latch and two holes appeared (isl-hole-near, rev 2 and rev 3: the door swings away after the shell).
/// What draws them: our two latch hole decals (SmartTargetDoorHole), not the pellets' stock decals and not a teammate's
/// rounds (the diagnosis frames: removing every other projector round the door left both holes, removing ours removed
/// both). The texture matrix the engine draws the decal with maps its axis half a texture span lower in v once the leaf
/// has turned from the yaw the level placed it at (two marks' draw lists: v 0.05 at rest, v 0.54 turned), whether the
/// decal rode the leaf (m_bRelative) or was attached afresh; the art is made for the rest mapping, so on a turned leaf the
/// hole landed about 54 uu above the latch and, V wrapping, again 74 uu below (docs/re/door-hole-decal-projection.md).
/// After the swing no decal of the door rides the leaf, each is attached afresh for the leaf's pose now (half a span lower
/// on the turned leaf) with its texture clamped in v as well as u (a wrapping v drew a copy one span up the leaf), and the
/// frame shows the hole at the latch and none over it.
#[test]
fn the_hole_decal_stays_on_the_latch_when_the_leaf_swings() {
    let Some(r) = island_swung() else { return };
    dump_shots(r, "swung");
    let shot = |n: &str| &r.shots.iter().find(|(m, _)| m == n).unwrap_or_else(|| panic!("no shot {n}:\n{}", dump(r))).1;
    let (s, b) = (shot("swung"), shot("swung_base"));
    let (hx, hy) = ((s.w / 2) as f64, (s.h / 2 + 12) as f64);
    let d = darker(s, b);
    let dist = |p: &(u32, u32)| ((p.0 as f64 - hx).powi(2) + (p.1 as f64 - hy).powi(2)).sqrt();
    let near = d.iter().filter(|p| dist(p) <= 60.0).count();
    // The column over the latch, from 40 px above the aim to the frame's top (the weapon covers the frame below the aim):
    // where the hole drawn half a span off lands, and where a copy one texture span up lands if the texture wraps in v.
    let above = d.iter().filter(|p| (p.0 as f64 - hx).abs() <= 40.0 && (p.1 as f64) < hy - 40.0).count();
    let msg = format!("{near} darker pixels within 60 px of the aim ({hx:.0},{hy:.0}), {above} in the column over it; frame {}x{}", s.w, s.h);
    let st = r.lines("[ZoneTest] door_state ");
    let st = st.last().unwrap_or_else(|| panic!("no door state ({msg}):\n{}", dump(r)));
    assert!(num(st, "deg") > 30.0 && num(st, "holes") == 2.0, "the leaf did not swing with its two holes: {st} ({msg})");
    assert!(num(st, "hole_err") <= 6.0, "the decals are not at the latch's faces: {st} ({msg})");
    assert_eq!(num(st, "holes_relative"), 0.0, "a decal rides the moving leaf through the engine's relative projection: {st} ({msg})");
    assert_eq!(num(st, "holes_placed_now"), 2.0, "the decals were not attached afresh for the leaf's pose now: {st} ({msg})");
    assert!(near >= 100, "no hole at the latch of the swung leaf: {msg}");
    assert!(above <= 40, "a hole drawn over the latch on the swung leaf: {msg}");
}

/// Fix round 1 (review): our isl-hole-near door brought to exactly 90 degrees open after the shell, the stock
/// m_iMaxOpeningDeg a swung leaf usually rests at, and so axis-aligned again.
fn island_90() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-island-90", island_plan, &common::shifted(include_str!("scripts/aids_island_90.txt"), 300))
}

/// Fix round 1 (review): our bank-hole / swung-leaf / hinges-away scene on Banking House, the leaf where the
/// shell pushed it.
fn bank_swung() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    overhaul_run(&RUN, "aids-bank-swung", bank_plan, include_str!("scripts/aids_bank_swung.txt"))
}

/// The pixels of a face's frame with our decals (`<face>_with`) darker than the frame two frames later without them,
/// within 60 px of the aim point (the hole at the latch) and in the column over it up to the frame's top (a hole drawn
/// half a span off, or a repeat).
fn face_counts(r: &common::Run, face: &str) -> (usize, usize, String) {
    let shot = |n: &str| &r.shots.iter().find(|(m, _)| m == n).unwrap_or_else(|| panic!("no shot {n}:\n{}", dump(r))).1;
    let (s, b) = (shot(&format!("{face}_with")), shot(&format!("{face}_without")));
    let (hx, hy) = ((s.w / 2) as f64, (s.h / 2 + 12) as f64);
    let d = darker(s, b);
    let near = d.iter().filter(|p| ((p.0 as f64 - hx).powi(2) + (p.1 as f64 - hy).powi(2)).sqrt() <= 60.0).count();
    let above = d.iter().filter(|p| (p.0 as f64 - hx).abs() <= 40.0 && (p.1 as f64) < hy - 40.0).count();
    (near, above, format!("{face}: {near} darker pixels within 60 px of the aim ({hx:.0},{hy:.0}), {above} in the column over it"))
}

/// The swung-leaf scenes' check: the door turned with its two holes; on each face of the leaf the player could see the
/// latch from (the face aid's `los=True`), the hole at the latch and none over it.
fn swung_leaf_hole_is_at_the_latch(r: &common::Run, name: &str) {
    dump_shots(r, name);
    let st = r.lines("[ZoneTest] door_state ");
    let st = st.last().unwrap_or_else(|| panic!("{name}: no door state:\n{}", dump(r)));
    assert!(num(st, "deg") > 30.0 && num(st, "holes") == 2.0, "{name}: the leaf did not swing with its two holes: {st}");
    let faces = r.lines("[ZoneTest] face ");
    let aims = r.lines("[ZoneTest] aim ");
    assert!(faces.len() >= 3 && aims.len() >= 3, "{name}: the two faces of the swung leaf were not taken:\n{}", dump(r));
    let swung = &faces[faces.len() - 2..];
    let aimed = &aims[aims.len() - 2..];
    let mut seen = 0;
    for ((line, aim), face) in swung.iter().zip(aimed).zip(["front", "back"]) {
        let (near, above, msg) = face_counts(r, face);
        eprintln!("{name}: {msg} ({line}) ({aim})");
        // A face counts when the player there sees the latch and the aim at it hits the door within 30 uu.
        let short = num(aim, "short");
        if !line.contains(" los=True ") || short.is_nan() || short >= 30.0 {
            continue;
        }
        seen += 1;
        assert!(near >= 100, "{name}: no hole at the latch of the swung leaf: {msg}\n{st}\n{line}");
        assert!(above <= 40, "{name}: a hole drawn over the latch on the swung leaf: {msg}\n{st}\n{line}");
    }
    assert!(seen >= 1, "{name}: neither face of the swung leaf had a clear line to the latch:\n{}\n{}", swung.join("\n"), aimed.join("\n"));
}

/// Fix round 1 (review): the hole on a leaf at exactly 90 degrees open (Island_Dawn door 13).
#[test]
fn the_hole_decal_stays_on_the_latch_at_ninety_degrees() {
    let Some(r) = island_90() else { return };
    swung_leaf_hole_is_at_the_latch(r, "island-90");
}

/// Fix round 1 (review): the hole on the Bank leaf our bank-hole, swung-leaf and hinges-away cards swing.
#[test]
fn the_hole_decal_stays_on_the_latch_on_the_bank_swung_leaf() {
    let Some(r) = bank_swung() else { return };
    swung_leaf_hole_is_at_the_latch(r, "bank-swung");
}
