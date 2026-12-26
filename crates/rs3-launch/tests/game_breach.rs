//! Breach slice A: the team door orders
//! Breach & Clear, Breach, Flash & Clear, Breach, Gas & Clear, Breach, Shotgun & Clear, Shotgun,
//! Flash & Clear, Peek & Clear, Ease Open, Peek and On My Grenade, each fired by its console name
//! (`Cmd<Method>_EX`) on Banking House, headless. Every order logs `[Breach] <step> ...` lines ending
//! in `[Breach] outcome ... outcome=<word>`; the tests check the step order and the outcome.
//! The pure parts (method table, gear gate, work spots) log `breach-test` rows at install.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`).

mod common;

use std::sync::OnceLock;

/// Keys bound for every breach run (`user.ini` [Engine.Input] names, see the scripts for the VK codes).
const BINDS: &[(&str, &str)] = &[
    ("F2", "CmdBreachSetup_EX"),
    ("F3", "CmdBreachClear_EX"),
    ("F4", "CmdShotgunClear_EX"),
    ("F5", "CmdBreach_EX"),
    ("F6", "CmdEaseOpen_EX"),
    ("F7", "CmdPeek_EX"),
    ("F8", "CmdPeekClear_EX"),
    ("F9", "CmdOnMyGrenade_EX"),
    ("I", "CmdBreachFlash_EX"),
    ("P", "CmdShotgunFlash_EX"),
    ("M", "CmdBreachGas_EX"),
    ("J", "CmdKitCharge_EX"),
    ("K", "CmdKitFlash_EX"),
    ("H", "CmdKitGas_EX"),
    ("L", "CmdKitShotgun_EX"),
    ("N", "CmdPlayerThrow_EX"),
    ("O", "CmdLockDoor_EX"),
    ("U", "CmdBreachZulu_EX"),
    ("Y", "GoCodeZulu"),
    ("B", "CmdKitStrip_EX"),
    ("G", "CmdBreachSetupToward_EX"),
    ("Q", "CmdBreachKillWorker_EX"),
    ("C", "CmdBreachOpenDoor_EX"),
    ("E", "CmdBreachCloseDoor_EX"),
    ("X", "CmdPlayerOnNode_EX"),
    ("Z", "CmdPlayerAside_EX"),
    ("V", "CmdBreachProbe_EX"),
    ("T", "NextTeam_EX"),
    ("R", "CmdBreachZuluOnPlace_EX"),
    ("Insert", "CmdBreachGoWatch_EX"),
    ("Delete", "CmdBreachSetterStay_EX"),
    ("NumPad0", "CmdBreachOpenWide_EX"),
    ("NumPad1", "CmdLockDoorHard_EX"),
    ("NumPad2", "CmdBreachFreeze_EX"),
    ("NumPad4", "CmdKitAA12_EX"),
    ("NumPad5", "CmdPeekClearOpen_EX"),
    ("NumPad9", "CmdOpenDoorStock_EX"),
    ("NumPad3", "CmdKitBreachGun_EX"),
    ("NumPad6", "CmdKitBreachGun2_EX"),
    ("NumPad7", "CmdGunOneShell_EX"),
    ("NumPad8", "CmdGunOneShellSpare_EX"),
    ("Home", "Hold_EX"),
    ("Period", "CmdPossessOnDraw_EX"),
    ("F11", "CmdPossessOnShot_EX"),
    ("PageUp", "CmdPossessOnBack_EX"),
    ("PageDown", "CmdBreachGunProbe_EX"),
    ("Backslash", "CmdOverlapSwitch_EX"),
    ("ScrollLock", "CmdPossessFirstAi_EX"),
    ("CapsLock", "CmdZoneSafe_EX"),
    ("Backspace", "CmdPossessOnChain_EX"),
    ("Equals", "CmdEmptyHands_EX"),
    ("Comma", "CmdTestNoTerro_EX"),
];

/// The Bank's terrorists are alive in these runs and the team's walk to the door crosses their rooms: any change to the
/// simulation (the EnhancedRS3 spark reset was one) decides a firefight and the carrier's life, and the run varies with
/// the test threads. Every script through [`stock`], and every gun script under ECT (`gun_run`), therefore presses CapsLock (CmdZoneSafe_EX: the player
/// cannot be hurt, the mission cannot end; skipped when the script does it) and Comma (CmdTestNoTerro_EX: the terrorists
/// removed) at frames 1490 and 1496, before its first key at 1500. No test here needs a live terrorist (the `contacts`
/// field is only checked for being present).
fn calm(script: &str) -> String {
    let mut out = String::new();
    let mut put = false;
    let safe = script.contains(" key 0x14 down");
    for l in script.lines() {
        let frame = l.split_once(' ').and_then(|(f, _)| f.parse::<u32>().ok());
        if !put && frame.is_some_and(|f| f >= if safe { 1494 } else { 1490 }) {
            put = true;
            if !safe {
                out.push_str("1490 key 0x14 down\n1493 key 0x14 up\n");
            }
            out.push_str("1496 key 0xBC down\n1498 key 0xBC up\n");
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Runs that keep the live Bank: breach_open.txt swings the door 12 frames after the order and the order's choice
/// depends on it; with the terrorists removed the door's swing lands on the other side of the order's check (i6 fails
/// in JIT and native, alone, with calm and passes without).
const UNCALMED: &[&str] = &["breach-open"];

/// A Banking House run of `script` (stock AI) at a fixed 12 fps.
fn stock(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with(name, &if UNCALMED.contains(&name) { script.to_string() } else { calm(script) }, false, (640, 480), BINDS))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn num(line: &str, key: &str) -> i64 {
    field(line, key).and_then(|v| v.split('.').next()).and_then(|v| v.parse().ok()).unwrap_or(i64::MIN)
}

/// The `[Breach] <step>` lines of the run's order(s), in log order.
fn breach(r: &common::Run) -> Vec<&str> {
    r.lines("[Breach] ")
}

fn dump(r: &common::Run) -> String {
    let mut v: Vec<&str> = breach(r);
    v.extend(r.lines("[BreachTest]"));
    v.join("\n")
}

/// Index and line of the first `[Breach] <name> ` step at or after `from`.
fn step<'a>(lines: &[&'a str], name: &str, from: usize) -> Option<(usize, &'a str)> {
    let pat = format!("[Breach] {name} ");
    lines.iter().enumerate().skip(from).find(|(_, l)| l.contains(&pat)).map(|(i, l)| (i, *l))
}

/// The `[Breach]` lines of one method's order.
fn of<'a>(r: &'a common::Run, method: &str) -> Vec<&'a str> {
    let pat = format!(" method={method} ");
    breach(r).into_iter().filter(|l| l.contains(&pat)).collect()
}

/// Asserts the method's steps appear in this order and returns their lines.
fn in_order<'a>(r: &'a common::Run, what: &str, names: &[&str]) -> Vec<&'a str> {
    let l = of(r, what);
    let mut at = 0;
    let mut out = Vec::new();
    for n in names {
        let (i, line) = step(&l, n, at).unwrap_or_else(|| panic!("{what}: no `{n}` after step {at}:\n{}", dump(r)));
        out.push(line);
        at = i + 1;
    }
    out
}


fn selftest() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_breach selftest", &why);
            return None;
        }
        Some(common::run_full("breach-selftest", include_str!("scripts/smart_cmd_selftest.txt"), false, (640, 480), &[], None))
    })
    .as_ref()
}

fn assert_rows(r: &common::Run, rows: &[&str]) {
    let mut got = r.lines("breach-test");
    got.extend(r.lines("ack-test"));
    for want in rows {
        assert!(got.iter().any(|l| l.contains(want)), "missing `{want}`:\n{}", got.join("\n"));
    }
}

#[test]
fn selftest_the_breach_table_gate_and_geometry() {
    let Some(r) = selftest() else { return };
    assert_rows(
        r,
        &[
            "breach-test methods: 0=BreachClear:Breach Charge & Clear 1=BreachFlashClear:Breach Charge, Flash & Clear 2=BreachGasClear:Breach Charge, Gas & Clear 3=Breach:Breach Charge 4=ShotgunClear:Shotgun & Clear 5=ShotgunFlashClear:Shotgun, Flash & Clear 6=PeekClear:Peek & Clear 7=EaseOpen:Ease Open 8=Peek:Peek 9=OnMyGrenade:On My Grenade",
            "breach-test gate gear=0 closed: 0=no breach charge 1=no breach charge 2=no breach charge 3=no breach charge 4=no shotgun 5=no shotgun 6=ok 7=ok 8=ok 9=no grenade",
            "breach-test gate gear=16 closed: 0=ok 1=no flash 2=no gas 3=ok",
            "breach-test gate gear=36 closed: 4=ok 5=ok",
            "breach-test gate gear=511 open: 0=door open 4=door open 6=door open 7=door open 8=door open 9=ok",
            "breach-test gate window: 0=window 9=window",
            "breach-test spot opener: 168 -50",
            "breach-test spot shooter: 200 -110",
            "breach-test spot thrower away: -40 -40",
            "breach-test spot thrower toward: 220 -90",
            "breach-test spot hold: 64 -170",
            "breach-test key BreachGasClear=2 Nope=-1",
            // the open-door Peek & Clear: an open door only, no gear
            "breach-test methods: 0=BreachClear",
            "10=PeekClearOpen:Peek & Clear",
            // the second door tap: a shut door only, no gear
            "11=EaseClear:Ease Open & Clear",
            "breach-test gate ease-clear: closed= open=door open window=window",
            "breach-test gate peek-open: closed=door closed open= window=window",
            // audit R1: the order wording keeps its pulse kind and hand signal (3 = COM_Go)
            "ack-test Open & Clear: breach 3",
            "ack-test Breach Charge & Clear: breach 3",
            "ack-test Clear: breach 3",
            "ack-test Stack Up: sent 3",
            "ack-test Stack & Check: sent 3",
            "ack-test Stack & Check for Traps: sent 3",
            "ack-test Ease Open & Clear: breach 3",
            "ack-test Not Breach Charge & Clear: refused 0",
            "ack-test Clear selection: refused 0",
            "ack-test Civilian: refused 0",
        ],
    );
}

/// Item 12 (12-03): the installer's Wire Defusal bit (8192) by the panel's class name and its Record.
#[test]
fn selftest_the_defusal_panel_bit_by_class_name() {
    let Some(r) = selftest() else { return };
    let got = r.lines("defuse-test");
    for want in [
        "defuse-test panel with record: 8192",
        "defuse-test panel without record: 0",
        "defuse-test panel empty record: 0",
        "defuse-test other interaction: 0",
        "defuse-test legend: Pad: D-pad up 1 / right 2 / down 3 / left 4 / Y 5 cut a wire, B withdraw",
    ] {
        assert!(got.iter().any(|l| l.contains(want)), "missing `{want}`:\n{}", got.join("\n"));
    }
}

fn ease() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    stock(&RUN, "breach-ease", include_str!("scripts/breach_ease.txt"))
}

#[test]
fn an_order_without_its_gear_is_refused() {
    let Some(r) = ease() else { return };
    let refused = r.lines("[Breach] refused");
    assert!(refused.iter().any(|l| l.contains("method=BreachClear") && l.contains("reason=no_breach_charge")), "{}", dump(r));
    assert!(refused.iter().any(|l| l.contains("method=ShotgunClear") && l.contains("reason=no_shotgun")), "{}", dump(r));
    assert!(r.lines("[Cmd] refused: no breach charge").len() == 1, "no [Cmd] refusal line");
}

#[test]
fn ease_open_moves_the_team_sends_the_opener_aside_and_eases_the_door_open() {
    let Some(r) = ease() else { return };
    let s = in_order(r, "EaseOpen", &["order", "move", "approach", "in_position", "ease", "outcome"]);
    assert_eq!(field(s[0], "method"), Some("EaseOpen"));
    // The opener stands beside the latch jamb, on the team's side.
    assert!(num(s[3], "lat") > 100 && num(s[3], "depth") < 0, "opener not beside the frame: {}", s[3]);
    assert!(num(s[4], "deg") >= 60, "door not eased open: {}", s[4]);
    assert_eq!(field(s[5], "outcome"), Some("opened"), "{}", s[5]);
    assert!(r.lines("[Breach] status").iter().any(|l| l.contains("text=OPENING_DOOR")), "no status line:\n{}", dump(r));
    assert!(r.lines("[Cmd] order").iter().any(|l| l.contains("order=Ease Open") && l.contains("breach=EaseOpen")));
}

#[test]
fn peek_cracks_looks_reports_and_closes_the_door_again() {
    let Some(r) = ease() else { return };
    let s = in_order(r, "Peek", &["order", "approach", "in_position", "crack", "peek", "close", "outcome"]);
    let deg = num(s[3], "deg");
    assert!((15..=35).contains(&deg), "the crack is {deg} deg: {}", s[3]);
    assert!(field(s[4], "contacts").is_some() && field(s[4], "traps").is_some(), "{}", s[4]);
    assert!(num(s[5], "deg") <= 3, "door not closed again: {}", s[5]);
    assert_eq!(field(s[6], "outcome"), Some("peeked"), "{}", s[6]);
    assert!(r.lines("[Breach] status").iter().any(|l| l.contains("text=PEEKING")), "no PEEKING status:\n{}", dump(r));
    assert!(r.lines("[SmartTarget] hud:").iter().any(|l| l.contains("door clear") || l.contains("contacts behind the door") || l.contains("trap")), "no caption");
}

fn run_of(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    stock(cell, name, script)
}

/// The steps every "& Clear" order ends with, and an entry.
fn assert_entered(r: &common::Run, method: &str) {
    let s = in_order(r, method, &["flood", "outcome"]);
    assert_eq!(field(s[1], "outcome"), Some("entered"), "{method}:\n{}", dump(r));
}

fn bclear() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-clear", include_str!("scripts/breach_clear.txt"))
}

fn bonly() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-only", include_str!("scripts/breach_only.txt"))
}

fn bflash() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-flash", include_str!("scripts/breach_flash.txt"))
}

fn bzulu() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-zulu-gas", include_str!("scripts/breach_zulu_gas.txt"))
}

fn shotgun() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-shotgun", include_str!("scripts/breach_shotgun.txt"))
}

fn shotgun_flash() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-shotgun-flash", include_str!("scripts/breach_shotgun_flash.txt"))
}

fn peek_clear() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-peek-clear", include_str!("scripts/breach_peek_clear.txt"))
}

fn grenade() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-grenade", include_str!("scripts/breach_grenade.txt"))
}

#[test]
fn breach_and_clear_places_the_charge_detonates_then_floods() {
    let Some(r) = bclear() else { return };
    let s = in_order(r, "BreachClear", &["order", "move", "approach", "in_position", "place", "detonate", "breached", "flood", "outcome"]);
    assert_ne!(field(s[0], "carrier"), Some("none"), "{}", s[0]);
    assert_eq!(field(s[8], "outcome"), Some("entered"), "{}", dump(r));
    assert!(!of(r, "BreachClear").iter().any(|l| l.contains("Patrol")), "a member went to Patrol:\n{}", dump(r));
    assert!(r.lines("[Breach] status").iter().any(|l| l.contains("text=SETTING_BREACH")), "no SETTING BREACH status");
}

#[test]
fn breach_alone_breaks_the_door_and_the_team_holds() {
    let Some(r) = bonly() else { return };
    let s = in_order(r, "Breach", &["order", "place", "detonate", "breached", "outcome"]);
    assert_eq!(field(s[4], "outcome"), Some("breached"), "{}", dump(r));
    assert!(step(&of(r, "Breach"), "flood", 0).is_none(), "Breach (no entry) flooded:\n{}", dump(r));
}

#[test]
fn breach_flash_and_clear_throws_the_flash_after_the_breach() {
    let Some(r) = bflash() else { return };
    let s = in_order(r, "BreachFlashClear", &["order", "place", "detonate", "breached", "throw", "bang", "flood", "outcome"]);
    assert_eq!(field(s[4], "grenade"), Some("Flash"), "{}", s[4]);
    assert!(s[4].contains(" arc= "), "the throw's arc was not clear: {}", s[4]);
    assert_eq!(field(s[5], "in_room"), Some("True"), "the flash did not land in the room: {}", s[5]);
    assert_ne!(field(s[0], "thrower"), Some("none"), "{}", s[0]);
    assert_eq!(field(s[7], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn breach_gas_and_clear_on_zulu_waits_for_the_go_code() {
    let Some(r) = bzulu() else { return };
    let s = in_order(r, "BreachGasClear", &["order", "place", "zulu_wait", "zulu_go", "detonate", "breached", "throw", "flood", "outcome"]);
    assert_eq!(field(s[0], "zulu"), Some("True"), "{}", s[0]);
    // Y is pressed 50 s (600 frames at 12 fps) after the order.
    assert!(num(s[3], "t") >= 40, "the go came early: {}", s[3]);
    assert_eq!(field(s[6], "grenade"), Some("Gas"), "{}", s[6]);
    assert!(s[6].contains(" arc= "), "the throw's arc was not clear: {}", s[6]);
    assert_eq!(field(s[8], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn shotgun_and_clear_breaks_the_lock_of_a_locked_door_then_floods() {
    let Some(r) = shotgun() else { return };
    let s = in_order(r, "ShotgunClear", &["order", "approach", "in_position", "shoot", "lock_broken", "door_open", "flood", "outcome"]);
    assert_eq!(field(s[0], "locked"), Some("True"), "the door was not locked: {}", s[0]);
    assert!(num(s[4], "lock_hp_before") > 0 && num(s[4], "lock_hp") <= 0, "the lock was not shot away: {}", s[4]);
    assert_eq!(field(s[7], "locked"), Some("False"), "the lock survived: {}", s[7]);
    // The shooter works from the latch side, back from the frame.
    assert!(num(s[2], "lat") > 100 && num(s[2], "depth") < -40, "shooter not at the latch side: {}", s[2]);
    let how = field(s[5], "how").unwrap();
    let swing = field(s[0], "swing").unwrap();
    if swing == "toward" {
        assert_eq!(how, "pull", "a door swinging toward the shooter is pulled: {}", s[5]);
    }
    assert_eq!(field(s[7], "outcome"), Some("entered"), "{}", dump(r));
    assert!(!of(r, "ShotgunClear").iter().any(|l| l.contains("LockPick")), "went through the lock pick:\n{}", dump(r));
    // play bug 8: every shell goes at this door, never into the wall beside it
    assert!(of(r, "ShotgunClear").iter().filter(|l| l.contains("[Breach] shoot ")).all(|l| field(l, "hit") == Some("R6IORotatingDoor93") || l.contains("hit=R6IORotatingDoor")), "a shell into the wall:\n{}", dump(r));
}

#[test]
fn shotgun_flash_and_clear_throws_after_the_door_opens() {
    let Some(r) = shotgun_flash() else { return };
    let s = in_order(r, "ShotgunFlashClear", &["order", "shoot", "lock_broken", "door_open", "throw", "bang", "flood"]);
    assert!(s[4].contains(" arc= "), "the throw's arc was not clear: {}", s[4]);
    assert_eq!(field(s[5], "in_room"), Some("True"), "the flash did not land in the room: {}", s[5]);
    assert_entered(r, "ShotgunFlashClear");
}

#[test]
fn peek_and_clear_cracks_looks_then_floods() {
    let Some(r) = peek_clear() else { return };
    let s = in_order(r, "PeekClear", &["order", "in_position", "crack", "peek", "flood", "outcome"]);
    let deg = num(s[2], "deg");
    assert!((15..=35).contains(&deg), "the crack is {deg} deg: {}", s[2]);
    assert_eq!(field(s[5], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn on_my_grenade_waits_for_the_players_bang_then_floods() {
    let Some(r) = grenade() else { return };
    let s = in_order(r, "OnMyGrenade", &["order", "in_position", "crack", "armed", "player_grenade", "bang", "flood", "outcome"]);
    assert!(num(s[2], "deg") >= 30, "door not opened for the throw: {}", s[2]);
    assert_eq!(field(s[7], "outcome"), Some("entered"), "{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// Under ECT (the overhaul profile's layers, the smart-target layer replaced by the one under test):
// the key orders with the same step checks. A modded load is slower: every key frame moves 1500 later.
// Needs `RS3_OVERHAUL_DATA` (see `game_cqb_entry.rs` on the cqb-spike branch).
// ---------------------------------------------------------------------------------------------

fn ect(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set (a data folder with an overhaul profile and ect-fix)");
            return None;
        };
        common::fixed_fps(12);
        Some(common::run_mod(name, &common::shifted(script, 1500), BINDS, layers, &kw))
    })
    .as_ref()
}

#[test]
fn ect_breach_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-clear-ect", include_str!("scripts/breach_clear.txt")) else { return };
    in_order(r, "BreachClear", &["order", "in_position", "place", "detonate", "breached", "flood"]);
    assert_entered(r, "BreachClear");
}

#[test]
fn ect_shotgun_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-shotgun-ect", include_str!("scripts/breach_shotgun.txt")) else { return };
    in_order(r, "ShotgunClear", &["order", "in_position", "shoot", "lock_broken", "door_open", "flood"]);
    assert_entered(r, "ShotgunClear");
}

#[test]
fn ect_peek_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-peek-clear-ect", include_str!("scripts/breach_peek_clear.txt")) else { return };
    in_order(r, "PeekClear", &["order", "in_position", "crack", "peek", "flood"]);
    assert_entered(r, "PeekClear");
}

#[test]
fn ect_on_my_grenade() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-grenade-ect", include_str!("scripts/breach_grenade.txt")) else { return };
    in_order(r, "OnMyGrenade", &["order", "armed", "player_grenade", "bang", "flood"]);
    assert_entered(r, "OnMyGrenade");
}

/// The LB cascade fires the breach orders through `SmartTargetCA.BreachOrder` (5 HOT >> 2 Breach Charge & Clear).
#[test]
fn the_command_list_fires_breach_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    // The stock binds stay: 6 is InventoryMenu, whose rose would take the key; the list claims the digits while up.
    const LIST_BINDS: &[(&str, &str)] = &[("F2", "CmdBreachSetup_EX"), ("J", "CmdKitCharge_EX"), ("F7", "SmartTeamRose")];
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("breach-list", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("breach-list", include_str!("scripts/breach_list.txt"), false, (640, 480), LIST_BINDS))
        })
        .as_ref()
    else {
        return;
    };
    let cmd = r.lines("[Cmd]");
    assert!(cmd.iter().any(|l| l.contains("list open ctx=") && l.contains(",5,")), "no HOT >> line:\n{}", cmd.join("\n"));
    assert!(cmd.iter().any(|l| l.contains("list fire line=5.2 label=Breach Charge & Clear")), "{}", cmd.join("\n"));
    assert!(cmd.iter().any(|l| l.contains("order=Breach Charge & Clear") && l.contains("breach=BreachClear")), "{}", cmd.join("\n"));
    in_order(r, "BreachClear", &["order", "place", "detonate", "outcome"]);
}

fn shotgun_toward() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-shotgun-toward", include_str!("scripts/breach_shotgun_toward.txt"))
}

/// A locked door that swings toward the shooter: the lock is blown, then the next man pulls it open
///.
#[test]
fn shotgun_on_a_door_swinging_toward_blows_the_lock_and_the_next_man_pulls() {
    let Some(r) = shotgun_toward() else { return };
    let s = in_order(r, "ShotgunClear", &["order", "shoot", "lock_broken", "pull", "door_open", "flood", "outcome"]);
    assert_eq!(field(s[0], "swing"), Some("toward"), "{}", s[0]);
    assert!(num(s[2], "lock_hp_before") > 0, "{}", s[2]);
    assert_eq!(field(s[4], "how"), Some("pull"), "{}", s[4]);
    assert!(num(s[4], "deg") >= 30, "the door was not pulled open: {}", s[4]);
    assert_eq!(field(s[6], "outcome"), Some("entered"), "{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// The review fixes: one scripted run per scenario.
// ---------------------------------------------------------------------------------------------

fn probes(r: &common::Run) -> Vec<&str> {
    r.lines("[BreachTest] probe")
}

/// The last probe's status line and the member lines of the player's team at that probe.
fn last_probe(r: &common::Run) -> (Option<&str>, Vec<&str>) {
    let p = probes(r);
    let at = p.iter().rposition(|l| l.contains("probe status=")).unwrap_or_else(|| panic!("no probe:\n{}", dump(r)));
    let team = format!(" team={} ", field(p[at], "team").unwrap_or("?"));
    (Some(p[at]), p[at + 1..].iter().filter(|l| l.contains("probe member=") && l.contains(&team)).copied().collect())
}

/// No member is left in a state the runner started, or with a gadget in hand.
fn assert_released(r: &common::Run, what: &str) {
    let (_, members) = last_probe(r);
    for m in members {
        for bad in ["state=PlaceBreachingCharge", "state=DetonateBreachingCharge", "state=LockPickDoor", "state=FindPathToTarget", "state=Patrol"] {
            assert!(!m.contains(bad), "{what}: a member left in {bad}: {m}\n{}", dump(r));
        }
        assert!(m.contains("gadget_group=0"), "{what}: a detonator or gadget still set: {m}");
    }
}

#[test]
fn i1_i3_a_team_order_cancels_the_breach_and_releases_the_members() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    const B: &[(&str, &str)] =
        &[("F2", "CmdBreachSetup_EX"), ("J", "CmdKitCharge_EX"), ("F3", "CmdBreachClear_EX"), ("F7", "SmartTeamRose"), ("V", "CmdBreachProbe_EX")];
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("breach-cancel", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("breach-cancel", include_str!("scripts/breach_cancel.txt"), false, (640, 480), B))
        })
        .as_ref()
    else {
        return;
    };
    let l = of(r, "BreachClear");
    let (i, out) = step(&l, "outcome", 0).unwrap_or_else(|| panic!("the breach never ended:\n{}", dump(r)));
    assert!(out.contains("outcome=cancelled:order"), "{out}");
    assert!(step(&l, "detonate", 0).is_none() && step(&l, "flood", 0).is_none(), "the breach went on:\n{}", dump(r));
    assert!(i + 1 == l.len(), "steps after the cancel:\n{}", dump(r));
    assert!(r.lines("[Cmd] team order").iter().any(|o| o.contains("order=Hold")), "the player's order did not run");
    assert_released(r, "after the cancel");
}

fn zulu_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    run_of(cell, name, script)
}

#[test]
fn i2_zulu_during_the_team_move_counts() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = zulu_run(&RUN, "breach-zulu-early", include_str!("scripts/breach_zulu_early.txt")) else { return };
    let s = in_order(r, "BreachGasClear", &["order", "place", "detonate", "flood", "outcome"]);
    assert_eq!(field(s[0], "zulu"), Some("True"), "{}", s[0]);
    assert_eq!(field(s[4], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn i2_zulu_during_the_placement_finishes_it_then_detonates() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = zulu_run(&RUN, "breach-zulu-place", include_str!("scripts/breach_zulu_place.txt")) else { return };
    assert!(!r.lines("[BreachTest] zulu during placement").is_empty(), "the Zulu was never given:\n{}", dump(r));
    let s = in_order(r, "BreachClear", &["order", "place", "detonate", "breached", "flood", "outcome"]);
    assert_eq!(field(s[5], "outcome"), Some("entered"), "{}", dump(r));
    assert!(!of(r, "BreachClear").iter().any(|l| l.contains("left_state") || l.contains("Patrol")), "{}", dump(r));
    assert_released(r, "after the entry");
}

#[test]
fn i4_reissue_detonates_the_charge_already_on_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-reissue", include_str!("scripts/breach_reissue.txt")) else { return };
    let l = of(r, "BreachClear");
    let (c, cancel) = step(&l, "outcome", 0).unwrap_or_else(|| panic!("{}", dump(r)));
    assert!(cancel.contains("outcome=cancelled:new_order"), "{cancel}");
    assert!(r.lines("[Breach] refused").is_empty(), "the second order was refused:\n{}", dump(r));
    let (o, second) = step(&l, "order", c).unwrap_or_else(|| panic!("no second order:\n{}", dump(r)));
    assert!(second.contains("reuse_charge=1"), "{second}");
    assert!(step(&l, "place", o).is_none(), "a second charge was placed:\n{}", dump(r));
    let (d, _) = step(&l, "detonate", o).unwrap_or_else(|| panic!("no detonation:\n{}", dump(r)));
    let (_, end) = step(&l, "outcome", d).unwrap_or_else(|| panic!("{}", dump(r)));
    assert!(end.contains("outcome=entered"), "{end}");
}

#[test]
fn i5_the_setter_dying_after_the_breach_does_not_stop_the_entry() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-kill", include_str!("scripts/breach_kill.txt")) else { return };
    assert!(!r.lines("[BreachTest] killed worker").is_empty(), "the worker was never killed:\n{}", dump(r));
    let s = in_order(r, "BreachFlashClear", &["order", "detonate", "breached", "throw", "flood", "outcome"]);
    let o = field(s[5], "outcome").unwrap();
    assert!(o == "entered" || o == "flood_no_entry", "{}", s[5]);
}

#[test]
fn i6_a_door_already_open_is_not_cracked_shut_or_shot() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-open", include_str!("scripts/breach_open.txt")) else { return };
    let p = in_order(r, "Peek", &["order", "warn", "peek", "outcome"]);
    assert!(p[1].contains("door_moved"), "{}", p[1]);
    assert!(step(&of(r, "Peek"), "crack", 0).is_none() && step(&of(r, "Peek"), "close", 0).is_none(), "the peek moved the open door:\n{}", dump(r));
    assert!(num(p[3], "deg") >= 40, "the door was pushed shut: {}", p[3]);
    let s = in_order(r, "ShotgunClear", &["order", "door_open", "flood", "outcome"]);
    assert!(s[1].contains("how=already"), "{}", s[1]);
    assert!(step(&of(r, "ShotgunClear"), "shoot", 0).is_none(), "shells at an open door:\n{}", dump(r));
    assert_eq!(field(s[3], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn i7_the_charge_waits_until_the_player_is_out_of_the_blast() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-blast", include_str!("scripts/breach_blast.txt")) else { return };
    let s = in_order(r, "BreachClear", &["order", "stall", "place", "hold", "detonate", "flood", "outcome"]);
    assert!(s[1].contains("what=place"), "{}", s[1]);
    assert!(s[2].contains("fallback=1"), "{}", s[2]);
    assert!(s[3].contains("what=clear_blast"), "{}", s[3]);
    // The player stood aside 25 s after the order (frame 1860 at 12 fps).
    assert!(num(s[4], "t") >= 24, "detonated with the player in the blast: {}", s[4]);
    let (st, _) = last_probe(r);
    let st = st.unwrap();
    assert!(st.contains("player_alive=True") && st.contains("player_health=0"), "the player was hurt: {st}");
}

#[test]
fn i10_the_status_line_belongs_to_its_team() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-switch", include_str!("scripts/breach_switch.txt")) else { return };
    assert!(!r.lines("[SmartTarget] player now").is_empty(), "no team switch:\n{}", dump(r));
    let (st, _) = last_probe(r);
    assert!(st.unwrap().contains("status=\"\""), "another team's status is drawn: {}", st.unwrap());
    // audit I3: the outcome caption names the team that did it (slot 0, Green), not the one commanded now.
    assert!(r.lines("[SmartTarget] hud: Red: door breached").len() == 1, "outcome caption:\n{}", r.lines("[SmartTarget] hud:").join("\n"));
    // audit I4: its native team state is not left on SETTING BREACH (20) or WAITING (1).
    let runner = r.lines("[BreachTest] probe runner slot=0").last().copied().unwrap_or_default();
    // The order's own states (Waiting 1, LockPicking 8, Grenading 14, SettingBreach 20) do not outlive it; the team,
    // now AI-led after the switch, may be moving on its plan (Moving 3) or holding (2).
    let ts = num(runner, "team_state");
    assert!(runner.contains("active=False") && ![1, 8, 14, 20].contains(&ts), "team state after the order: {runner}");
}

#[test]
fn ect_zulu_during_the_team_move_counts() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-zulu-early-ect", include_str!("scripts/breach_zulu_early.txt")) else { return };
    in_order(r, "BreachGasClear", &["order", "place", "detonate", "flood"]);
    assert_entered(r, "BreachGasClear");
}

// ---------------------------------------------------------------------------------------------
// Play bugs from play (12-03): A, the go code a non-Zulu breach shows; B, a setter left in his charge's blast;
// the list's Escape on the OpenRVS install path (no SmartTargetRoot: the overhaul profile's way in).
// ---------------------------------------------------------------------------------------------

fn setter_stock() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_of(&RUN, "breach-setter", include_str!("scripts/breach_setter.txt"))
}

fn setter_ect() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    ect(&RUN, "breach-setter-ect", include_str!("scripts/breach_setter.txt"))
}

fn check_go_code(r: &common::Run, what: &str) {
    assert!(!r.lines("[BreachTest] gocode watch on zulu_order=False").is_empty(), "{what}: the placement was never watched:\n{}", dump(r));
    assert!(r.lines("[BreachTest] gocode Zulu during").is_empty(), "{what}: a non-Zulu breach showed the Zulu go code:\n{}", dump(r));
}

fn check_setter_moved(r: &common::Run, what: &str) {
    let kept = r.lines("[BreachTest] setter kept at the charge");
    assert!(kept.first().is_some_and(|l| num(l, "dist") < 100 && l.contains("ok=True")), "{what}: the setter was not put at his charge: {kept:?}\n{}", dump(r));
    let s = in_order(r, "BreachClear", &["order", "place", "detonate", "flood", "outcome"]);
    assert_eq!(field(s[4], "outcome"), Some("entered"), "{what}:\n{}", dump(r));
    assert!(step(&of(r, "BreachClear"), "stall", 0).is_none(), "{what}: a stall:\n{}", dump(r));
    let (st, members) = last_probe(r);
    let st = st.unwrap();
    assert!(st.contains("player_alive=True") && st.contains("player_health=0"), "{what}: the player was hurt: {st}");
    for m in members {
        assert!(m.contains("alive=True"), "{what}: a team mate died: {m}");
    }
}

#[test]
fn bug_a_a_non_zulu_breach_never_shows_zulu() {
    let Some(r) = setter_stock() else { return };
    check_go_code(r, "stock");
}

#[test]
fn bug_b_the_setter_is_moved_out_of_his_blast_then_it_goes() {
    let Some(r) = setter_stock() else { return };
    check_setter_moved(r, "stock");
}

#[test]
fn ect_bug_a_a_non_zulu_breach_never_shows_zulu() {
    let Some(r) = setter_ect() else { return };
    check_go_code(r, "ECT");
}

#[test]
fn ect_bug_b_the_setter_is_moved_out_of_his_blast_then_it_goes() {
    let Some(r) = setter_ect() else { return };
    check_setter_moved(r, "ECT");
}

/// The command list keeps Escape on the OpenRVS install path (the overhaul profile has no SmartTargetRoot): Escape
/// in a submenu goes back, Escape at the top closes, and the game's pause menu never opens.
#[test]
fn ect_list_escape_never_opens_the_pause_menu() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    const B: &[(&str, &str)] = &[("F2", "CmdBreachSetup_EX"), ("F7", "SmartTeamRose"), ("NumPad3", "SmartPadHint")];
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("list-escape-ect", &why);
                return None;
            }
            let Some((layers, kw)) = common::overhaul_layers() else {
                common::skipped("list-escape-ect", "RS3_OVERHAUL_DATA is not set");
                return None;
            };
            common::fixed_fps(12);
            Some(common::run_mod("list-escape-ect", &common::shifted(include_str!("scripts/list_escape.txt"), 1500), B, layers, &kw))
        })
        .as_ref()
    else {
        return;
    };
    assert!(r.lines("root window created").is_empty(), "this run must take the OpenRVS path (no SmartTargetRoot)");
    let l: Vec<&str> = r.lines("[Cmd] list");
    let pos = |pat: &str, from: usize| l.iter().skip(from).position(|x| x.contains(pat)).map(|i| i + from);
    let open = pos("list open", 0).unwrap_or_else(|| panic!("no list:\n{}", l.join("\n")));
    let sub = pos("list sub 3", open).unwrap_or_else(|| panic!("no submenu:\n{}", l.join("\n")));
    let back = pos("list back", sub).unwrap_or_else(|| panic!("Escape did not go back:\n{}", l.join("\n")));
    let close = pos("list close escape", back).unwrap_or_else(|| panic!("Escape did not close:\n{}", l.join("\n")));
    let open2 = pos("list open", close).unwrap_or_else(|| panic!("no second list:\n{}", l.join("\n")));
    pos("list close escape", open2).unwrap_or_else(|| panic!("Escape at the top did not close:\n{}", l.join("\n")));
    assert!(r.lines("list close paused").is_empty(), "the pause menu took the list:\n{}", l.join("\n"));
    let menus: Vec<_> = r.events_of("menu_probe").into_iter().filter(|e| e["uwindow_active"] == true).collect();
    // The first one is the mission's own start (the menus before play); any later one is the pause menu.
    assert!(menus.len() <= 1, "a menu opened in play: {menus:?}");
}

// ---------------------------------------------------------------------------------------------
// Play bug 4 (12-03): the command list's Fast toggle.
// ---------------------------------------------------------------------------------------------

// The menu's key of today. F7, its old one, opens an editor of the 2.6 pack.
const FAST_BINDS: &[(&str, &str)] = &[("SingleQuote", "SmartTeamRose"), ("V", "CmdBreachProbe_EX")];

fn check_fast(r: &common::Run, what: &str, ect: bool) {
    let cmd = r.lines("[Cmd] list");
    assert!(cmd.iter().any(|l| l.contains("list fast on")), "{what}: no fast on:\n{}", cmd.join("\n"));
    assert!(cmd.iter().any(|l| l.contains("list fire line=1") && l.contains("fast=True")), "{what}: the order did not go out fast:\n{}", cmd.join("\n"));
    // Armed, Fast leaves the player's own Run alone
    let on = cmd.iter().find(|l| l.contains("list fast on")).unwrap();
    assert_eq!(field(on, "player_run"), Some("0"), "{what}: Run forced while only armed: {on}");
    let p: Vec<&str> = r.lines("[BreachTest] probe status=");
    assert!(p.len() >= 2, "{what}: probes: {p:?}");
    // Fast v1: the player's Run is never touched; the order carries a token instead.
    assert!(p[0].contains(" run=0 ") && p[1].contains(" run=0 "), "{what}: Fast touched the player's Run: {p:?}");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 1, "{what}: no Fast token:\n{}", r.lines("[Fast]").join("\n"));
    if ect {
        assert!(tok[0].contains("route=move"), "{what}: {}", tok[0]);
    } else {
        assert!(!r.lines("[Fast] unsupported controller=").is_empty(), "{what}: no unsupported line:\n{}", r.lines("[Fast]").join("\n"));
    }
}

#[test]
fn bug4_the_list_fires_a_fast_order_with_shift() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("list-fast", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("list-fast", include_str!("scripts/list_fast.txt"), false, (640, 480), FAST_BINDS))
        })
        .as_ref()
    else {
        return;
    };
    check_fast(r, "stock", false);
}

#[test]
fn ect_bug4_the_list_fires_a_fast_order_with_shift() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("list-fast-ect", &why);
                return None;
            }
            let (layers, kw) = common::overhaul_layers()?;
            common::fixed_fps(12);
            Some(common::run_mod("list-fast-ect", &common::shifted(include_str!("scripts/list_fast.txt"), 1500), FAST_BINDS, layers, &kw))
        })
        .as_ref()
    else {
        return;
    };
    check_fast(r, "ECT", true);
}

// ---------------------------------------------------------------------------------------------
// Play bugs 5 and 6 (12-03): doors bumped open by operators in the leaf's swing; Stack & Check walking the
// door open 20 deg at a time. On a door that swings toward the team.
// ---------------------------------------------------------------------------------------------

const DOOR_BINDS: &[(&str, &str)] = &[
    ("G", "CmdBreachSetupToward_EX"),
    ("SingleQuote", "SmartTeamRose"),
    ("NumPad0", "CmdBreachOpenWide_EX"),
    ("NumPad5", "CmdBreachCloseOrder_EX"),
    ("E", "CmdBreachCloseDoor_EX"),
    ("NumPad7", "CmdBreachStockClear_EX"),
    ("K", "CmdCheckCrack_EX"),
    ("U", "CmdBreachTeamUp_EX"),
    ("V", "CmdBreachProbe_EX"),
];

fn doors_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, ect_run: bool) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        let script = include_str!("scripts/doors_toward.txt");
        if ect_run {
            let (layers, kw) = common::overhaul_layers()?;
            Some(common::run_mod(name, &common::shifted(script, 1500), DOOR_BINDS, layers, &kw))
        } else {
            Some(common::run_with(name, script, false, (640, 480), DOOR_BINDS))
        }
    })
    .as_ref()
}

fn check_doors(r: &common::Run, what: &str) {
    assert!(r.lines("[BreachTest] setup").iter().any(|l| l.contains("swing=toward")), "{what}: not a door that swings toward the team");
    let checks = r.lines("[Cmd] stack_check team=");
    assert_eq!(checks.len(), 1, "{what}: one Stack & Check, one check: {checks:?}");
    assert!(num(checks[0], "crack_deg") <= 25, "{what}: the crack opened too far: {}", checks[0]);
    let shut = r.lines("[Cmd] stack_check_close");
    assert!(shut.first().is_some_and(|l| num(l, "deg") <= 3), "{what}: the crack was not shut again: {shut:?}");
    let p = r.lines("[BreachTest] probe status=");
    assert!(p.first().is_some_and(|l| num(l, "door_deg") <= 3), "{what}: Close left the door open 10 s on: {p:?}");
    let cqb = r.lines("[CQB] crack ");
    assert!(cqb.first().is_some_and(|l| num(l, "deg") <= 30), "{what}: the CQB crack was bumped open: {cqb:?}");
}

#[test]
fn bug5_6_doors_that_swing_toward_the_team_crack_and_close_cleanly() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = doors_run(&RUN, "doors-toward", false) else { return };
    check_doors(r, "stock");
}

#[test]
fn ect_bug5_6_doors_that_swing_toward_the_team_crack_and_close_cleanly() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = doors_run(&RUN, "doors-toward-ect", true) else { return };
    check_doors(r, "ECT");
}

// ---------------------------------------------------------------------------------------------
// Play bugs 8 and 9 (12-03): the AA-12 (SupplyDrop) shoots locks too, every shell at this door's lock, and the
// result logged after it lands; a failed shotgun order leaves its carrier fit for a charge order; no step hangs.
// ---------------------------------------------------------------------------------------------

#[test]
fn ect_bug8_the_aa12_takes_the_lock_with_every_shell_at_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-aa12-ect", include_str!("scripts/breach_aa12.txt")) else { return };
    let l = of(r, "ShotgunClear");
    let shots: Vec<&&str> = l.iter().filter(|x| x.contains("[Breach] shoot ")).collect();
    assert!(!shots.is_empty(), "no shell:\n{}", dump(r));
    assert!(shots.iter().all(|x| x.contains("weapon=aBuckAA12")), "not the AA-12:\n{}", dump(r));
    assert!(shots.iter().all(|x| x.contains("hit=R6IORotatingDoor")), "a shell into the wall:\n{}", dump(r));
    // the shooter's spot has a line to this door's lock; each shell's effect is logged once it lands
    assert!(l.iter().any(|x| x.contains("[Breach] shot_spot ") && x.contains("line=1")), "no spot with a line:\n{}", dump(r));
    assert!(shots.iter().all(|x| x.contains("lock_hp_before=")), "{}", dump(r));
    let res: Vec<&&str> = l.iter().filter(|x| x.contains("[Breach] shot_result ")).collect();
    assert!(res.iter().any(|x| num(x, "lock_dmg") > 0 && x.contains("reached=True")), "no shell on the lock:\n{}", dump(r));
    in_order(r, "ShotgunClear", &["order", "shoot", "lock_broken", "door_open", "flood", "outcome"]);
    assert_entered(r, "ShotgunClear");
}

#[test]
fn bug9_a_failed_shotgun_order_leaves_the_carrier_fit_and_no_step_hangs() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "breach-after-fail", include_str!("scripts/breach_after_fail.txt")) else { return };
    let sh = of(r, "ShotgunClear");
    assert!(step(&sh, "outcome", 0).is_some_and(|(_, x)| x.contains("outcome=failed:")), "the shotgun order did not fail:\n{}", dump(r));
    let s = in_order(r, "BreachFlashClear", &["order", "place", "detonate", "flood", "outcome"]);
    assert_eq!(field(s[4], "outcome"), Some("entered"), "{}", dump(r));
    // The frozen approach: its watchdog ends it (the move step's own stall may come first).
    let p = of(r, "Peek");
    let w = p.iter().find(|x| x.contains("[Breach] stall ") && x.contains("watchdog=1")).unwrap_or_else(|| panic!("no watchdog stall:\n{}", dump(r)));
    assert!(w.contains("what=approach"), "{w}");
    assert!(step(&p, "outcome", 0).is_some_and(|(_, x)| x.contains("outcome=failed:stall_approach")), "{}", dump(r));
    assert!(of(r, "Peek").iter().any(|x| x.contains("[Breach] still ")), "the stuck step was silent:\n{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// Play item 10 (12-03): Stack & Check scans the door for a mod's trap first (as the breach Peek does), in every
// method: with one there, no crack, the caption "trap on the door", and the team holds. Terrorism's trap class
// comes with the overhaul pack only, so this runs on the ECT path.
// ---------------------------------------------------------------------------------------------

#[test]
fn ect_item10_stack_and_check_finds_a_trap_and_holds() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    const B: &[(&str, &str)] = &[("F2", "CmdBreachSetup_EX"), ("F7", "SmartTeamRose"), ("NumPad6", "CmdBreachTrap_EX")];
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("stack-check-trap-ect", &why);
                return None;
            }
            let (layers, kw) = common::overhaul_layers()?;
            common::fixed_fps(12);
            Some(common::run_mod("stack-check-trap-ect", &common::shifted(include_str!("scripts/stack_check_trap.txt"), 1500), B, layers, &kw))
        })
        .as_ref()
    else {
        return;
    };
    assert!(r.lines("[BreachTest] trap ").iter().any(|l| l.contains("TerrorismDoorTrap")), "no trap:\n{}", dump(r));
    let checks = r.lines("[Cmd] stack_check team=");
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert!(num(checks[0], "traps") >= 1, "the trap was not seen: {}", checks[0]);
    assert!(num(checks[0], "crack_deg") <= 3, "a trapped door was cracked: {}", checks[0]);
    assert!(r.lines("[Cmd] stack_check_trap").iter().any(|l| l.contains("hold=1")), "the team did not hold:\n{}", dump(r));
    assert!(r.lines("[SmartTarget] hud:").iter().any(|l| l.contains("trap on the door")), "no caption:\n{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// Final review 2 (12-04): I1 a later order drops a pending Close; I3 Select Team ends the selected team's breach.
// ---------------------------------------------------------------------------------------------

#[test]
fn final_i1_a_later_order_cancels_a_pending_close() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("close-cancel", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("close-cancel", include_str!("scripts/close_cancel.txt"), false, (640, 480), DOOR_BINDS))
        })
        .as_ref()
    else {
        return;
    };
    let cmd = r.lines("[Cmd] ");
    let close = cmd.iter().position(|l| l.contains("[Cmd] close door=")).unwrap_or_else(|| panic!("no Close job:\n{}", cmd.join("\n")));
    let clear = cmd.iter().position(|l| l.contains("[Cmd] order ") && l.contains("order=Clear")).unwrap_or_else(|| panic!("no Clear:\n{}", cmd.join("\n")));
    assert!(close < clear, "{}", cmd.join("\n"));
    assert!(cmd[close..=clear].iter().any(|l| l.contains("[Cmd] close cancelled")), "the Close was not cancelled:\n{}", cmd.join("\n"));
    assert!(!cmd[clear..].iter().any(|l| l.contains("[Cmd] close shut")), "the door was shut after the Clear:\n{}", cmd.join("\n"));
    let p = r.lines("[BreachTest] probe status=");
    assert!(p.first().is_some_and(|l| num(l, "door_deg") >= 30), "the door swung shut on the entry: {p:?}");
}

#[test]
fn final_i3_select_team_ends_that_teams_breach() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    const B: &[(&str, &str)] = &[
        ("F2", "CmdBreachSetup_EX"),
        ("J", "CmdKitCharge_EX"),
        ("F5", "CmdBreach_EX"),
        ("T", "NextTeam_EX"),
        ("O", "SelectTeam1_EX"),
    ];
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("breach-select", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("breach-select", include_str!("scripts/breach_select.txt"), false, (640, 480), B))
        })
        .as_ref()
    else {
        return;
    };
    assert!(!r.lines("[SmartTarget] player now").is_empty(), "no team switch:\n{}", dump(r));
    assert!(!r.lines("[SmartTarget] group: selected team 1").is_empty(), "no Select Team:\n{}", dump(r));
    let l = of(r, "Breach");
    let (i, out) = step(&l, "outcome", 0).unwrap_or_else(|| panic!("the breach never ended:\n{}", dump(r)));
    assert!(out.contains("outcome=cancelled:select"), "{out}\n{}", dump(r));
    assert!(step(&l, "detonate", 0).is_none() && i + 1 == l.len(), "the breach went on:\n{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// The open-door Peek & Clear: the front man beside the latch jamb looks round
// the frame across the room (threats in sight engaged), then the team clears.
// ---------------------------------------------------------------------------------------------

fn peek_open_checks(r: &common::Run) {
    let s = in_order(r, "PeekClearOpen", &["order", "in_position", "peek", "flood", "outcome"]);
    assert_eq!(field(s[2], "side"), Some("latch"), "he looks from the latch side: {}", s[2]);
    assert!(field(s[2], "threats").is_some() && field(s[2], "shot").is_some(), "{}", s[2]);
    assert_eq!(field(s[4], "outcome"), Some("entered"), "{}", dump(r));
}

#[test]
fn open_door_peek_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = stock(&RUN, "breach-peek-open", include_str!("scripts/breach_peek_open.txt")) else { return };
    peek_open_checks(r);
}

#[test]
fn ect_open_door_peek_and_clear() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect(&RUN, "breach-peek-open-ect", include_str!("scripts/breach_peek_open.txt")) else { return };
    peek_open_checks(r);
}

#[test]
fn peek_and_clear_open_at_a_closed_door_is_refused() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = stock(&RUN, "breach-peek-open-closed", include_str!("scripts/breach_peek_open_closed.txt")) else { return };
    let refused = r.lines("[Breach] refused");
    assert!(refused.iter().any(|l| l.contains("method=PeekClearOpen") && l.contains("reason=door_closed")), "{}", dump(r));
    assert!(of(r, "PeekClearOpen").iter().all(|l| l.contains("[Breach] refused")), "no order ran: {}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// The team with the breaching shotgun (an item-slot gun): the carrier
// order, the zones it shoots, the door that falls, and the gun put away on every way out. Stock AI here; the
// play profile with ECT in the `ect_breach_gun_*` tests.
// ---------------------------------------------------------------------------------------------

fn gun_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, under_ect: bool) -> Option<&'static common::Run> {
    if under_ect { ect(cell, name, &calm(script)) } else { stock(cell, name, script) }
}

fn weapon_backs(r: &common::Run) -> Vec<&str> {
    r.lines("[Breach] weapon_back ")
}

fn gun_away(r: &common::Run, tag: &str) {
    let s = in_order(r, "ShotgunClear", &["order", "zones", "zone_shot", "door_open", "flood", "outcome"]);
    assert_eq!(field(s[2], "zone"), Some("latch"), "{tag}: {}", s[2]);
    assert_eq!(field(s[3], "how"), Some("push"), "{tag}: {}", s[3]);
    assert!(weapon_backs(r).iter().any(|l| l.contains("why=flood")), "{tag}: the gun not put away at the flood:\n{}", dump(r));
}

/// On a door that opens toward the team the shooter blows the latch (one zone, the
/// latch, never a hinge), the next man pulls, the team floods; the door does not fall.
fn gun_toward(r: &common::Run, tag: &str) {
    let s = in_order(r, "ShotgunClear", &["order", "zones", "zone_shot", "pull", "door_open", "flood", "outcome"]);
    // The zones in the order shot (a zone shot again after a miss counts once).
    let mut zones: Vec<&str> = of(r, "ShotgunClear").iter().filter(|l| l.contains("[Breach] zone_shot ")).filter_map(|l| field(l, "zone")).collect();
    zones.dedup();
    assert_eq!(zones, ["latch"], "{tag}:\n{}", dump(r));
    assert!(!r.lines("[Zone] result ").iter().any(|l| l.contains("what=fall")), "{tag}: the door fell:\n{}", dump(r));
    assert_eq!(field(s[4], "how"), Some("pull"), "{tag}: {}", s[4]);
    assert_eq!(field(s[6], "outcome"), Some("entered"), "{tag}:\n{}", dump(r));
    assert!(!weapon_backs(r).is_empty(), "{tag}: the gun not put away:\n{}", dump(r));
}

fn gun_away_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gun_run(&RUN, "breach-gun-away", include_str!("scripts/breach_gun_away.txt"), false)
}

fn gun_toward_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gun_run(&RUN, "breach-gun-toward", include_str!("scripts/breach_gun_toward.txt"), false)
}

fn gun_toward_ect_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    gun_run(&RUN, "breach-gun-toward-ect", include_str!("scripts/breach_gun_toward.txt"), true)
}

#[test]
fn shotgun_and_clear_with_the_breaching_gun_on_a_door_that_opens_away() {
    let Some(r) = gun_away_run() else { return };
    gun_away(r, "stock");
}

#[test]
fn the_breaching_gun_blows_the_latch_and_the_next_man_pulls_a_door_that_opens_toward_the_team() {
    let Some(r) = gun_toward_run() else { return };
    gun_toward(r, "stock");
}

/// Play report 2026-12-05 (a 5-10 second wait before they open and clear; mark: 8.3 s from lock_broken to the
/// pull while the shooter tried the hinges). The team moves as soon as the lock is gone: the pull (a door that opens
/// toward the team) or the door's own swing (away) within 1 s of lock_broken. Measured on Bank: 0.0 s to the pull and
/// 0.1 s to the door open (toward), 0.0 s to the door open (away), stock and ECT alike; the old hinge list took 1.4 s
/// here with every hinge in line and 8.3 s in our game. 1 s leaves one shell cycle (0.7 s) of slack.
fn assert_moves_at_once(r: &common::Run, tag: &str, toward: bool) {
    let t = |l: &str| field(l, "t").and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN);
    let steps = if toward { ["lock_broken", "pull", "door_open"] } else { ["lock_broken", "door_open", "flood"] };
    let s = in_order(r, "ShotgunClear", &steps);
    let gap = t(s[1]) - t(s[0]);
    assert!(gap <= 1.0, "{tag}: {} s from lock_broken to {}: `{}` / `{}`", gap, steps[1], s[0], s[1]);
    if toward {
        assert!(t(s[2]) - t(s[0]) <= 1.5, "{tag}: the door opened {} s after lock_broken: `{}`", t(s[2]) - t(s[0]), s[2]);
    }
}

#[test]
fn the_team_moves_as_soon_as_the_lock_is_gone() {
    if let Some(r) = gun_toward_run() {
        assert_moves_at_once(r, "toward", true);
    }
    if let Some(r) = gun_away_run() {
        assert_moves_at_once(r, "away", false);
    }
    if let Some(r) = gun_toward_ect_run() {
        assert_moves_at_once(r, "ECT toward", true);
    }
}

#[test]
fn ect_the_breaching_gun_blows_the_latch_and_the_next_man_pulls_a_door_that_opens_toward_the_team() {
    let Some(r) = gun_toward_ect_run() else { return };
    gun_toward(r, "ECT");
}

#[test]
fn the_breaching_gun_blows_the_latch_of_an_unlocked_door_too() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-gun-toward-unlocked", include_str!("scripts/breach_gun_toward_unlocked.txt"), false) else { return };
    let order = in_order(r, "ShotgunClear", &["order"]);
    assert_eq!(field(order[0], "locked"), Some("False"), "the door was locked: {}", order[0]);
    gun_toward(r, "unlocked");
}

#[test]
fn the_breaching_shotgun_carrier_is_picked_before_a_primary_shotgun() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-gun-carrier", include_str!("scripts/breach_gun_carrier.txt"), false) else { return };
    let kit = r.lines("[GunTest] kit ai ");
    let holder = kit.first().and_then(|l| l.split_whitespace().nth(4)).unwrap_or_else(|| panic!("no kit line:\n{}", dump(r)));
    let s = in_order(r, "ShotgunClear", &["order", "zones"]);
    assert_eq!(field(s[1], "carrier"), Some(holder), "the item-slot gun's holder is not the shooter:\n{}", dump(r));
}

#[test]
fn the_gun_goes_away_on_every_way_out() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    // Cancelled (Hold during the shots).
    let Some(r) = gun_run(&RUN, "breach-gun-carrier-hold", include_str!("scripts/breach_gun_carrier.txt"), false) else { return };
    let out = in_order(r, "ShotgunClear", &["order", "outcome"]);
    if field(out[1], "outcome").is_some_and(|o| o.starts_with("cancelled")) {
        assert!(weapon_backs(r).iter().any(|l| l.contains("why=cancelled")), "no weapon_back on cancel:\n{}", dump(r));
    }
    // Flood and the fall's flood: see the away and toward tests; the dry gun: a_dry_gun_falls_back.
}

/// With one shell and none spare on a locked door that opens toward the team: the latch takes the
/// shell and the next man pulls (no hinge shells, so the gun is never dry here); the gun is put away once
/// (a second SwitchWeapon can restart the weapon change).
#[test]
fn one_shell_is_all_the_team_order_needs() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-gun-dry", include_str!("scripts/breach_gun_dry.txt"), false) else { return };
    let s = in_order(r, "ShotgunClear", &["order", "zone_shot", "lock_broken", "pull", "outcome"]);
    assert_eq!(field(s[4], "outcome"), Some("entered"), "{}\n{}", s[4], dump(r));
    assert!(!of(r, "ShotgunClear").iter().any(|l| l.contains("[Breach] dry ")), "the gun ran dry:\n{}", dump(r));
    assert_eq!(weapon_backs(r).len(), 1, "the gun put away other than once:\n{}", weapon_backs(r).join("\n"));
}

/// Review M1: a gun that runs dry before the lock is gone does not open a locked door for free (the pull and the
/// flood's OpenDoor have no lock check): the order fails out of ammo and the door stays shut and locked.
#[test]
fn a_dry_gun_on_a_lock_it_did_not_break_fails() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-gun-dry-hard", include_str!("scripts/breach_gun_dry_hard.txt"), false) else { return };
    let s = in_order(r, "ShotgunClear", &["order", "zone_shot", "dry", "outcome"]);
    assert_eq!(field(s[3], "outcome"), Some("failed:out_of_ammo"), "{}\n{}", s[3], dump(r));
    assert_eq!(field(s[3], "locked"), Some("True"), "the door was unlocked: {}", s[3]);
    assert!(!of(r, "ShotgunClear").iter().any(|l| l.contains("[Breach] pull ")), "a pull on a locked door:\n{}", dump(r));
    // Review M2: put away once (the dry branch and the order's end both put it away today).
    assert_eq!(weapon_backs(r).len(), 1, "the gun put away other than once:\n{}", weapon_backs(r).join("\n"));
}

#[test]
fn a_carrier_with_spare_shells_reloads_and_goes_on() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-gun-reload", include_str!("scripts/breach_gun_reload.txt"), false) else { return };
    let shots = of(r, "ShotgunClear").into_iter().filter(|l| l.contains("[Breach] zone_shot ")).count();
    let out = in_order(r, "ShotgunClear", &["order", "outcome"]);
    assert!(!field(out[1], "outcome").unwrap_or("failed").starts_with("failed"), "the order failed: {}\n{}", out[1], dump(r));
    assert!(shots >= 3 || of(r, "ShotgunClear").iter().any(|l| l.contains("[Breach] pull ")), "neither three zone shells nor the pull:\n{}", dump(r));
}

// ---------------------------------------------------------------------------------------------
// Play bug 2026-12-05 (missing a weapon after switching operators, can't change it at all): the player takes
// over the Shotgun & Clear shooter while he changes to the breaching shotgun, right after his shell, or while he
// puts it away. He must end up with a gun in hand, not stuck changing, and the weapon keys must work.
// ---------------------------------------------------------------------------------------------

fn possess_script(arm_key: &str, what: &str) -> String {
    include_str!("scripts/breach_gun_possess.txt").replace("{ARM}", arm_key).replace("{WHAT}", what)
}

fn assert_armed_after_possession(r: &common::Run, tag: &str) {
    let poss = r.lines("[BreachTest] possess mode=");
    assert_eq!(poss.len(), 1, "{tag}: the possession did not happen:\n{}", dump(r));
    let who = field(poss[0], "who").unwrap_or("");
    let p: Vec<&str> = r.lines("[GunTest] probe ").into_iter().filter(|l| l.contains(" player=True ")).collect();
    assert!(p.len() >= 3, "{tag}: probes missing:\n{}", p.join("\n"));
    assert!(p.iter().all(|l| l.contains(&format!(" {who} "))), "{tag}: the player is not on {who}:\n{}", p.join("\n"));
    // Settled after the possession: a gun in hand, not changing.
    assert!(field(p[0], "changing") == Some("False") && !p[0].contains("engine=[none]"), "{tag}: no usable weapon after the possession: `{}`\n{}", p[0], poss[0]);
    // The weapon keys work: 2 the pistol, then 1 the primary.
    assert!(field(p[1], "cur") == Some("2") && field(p[1], "changing") == Some("False") && !p[1].contains("engine=[none]"), "{tag}: key 2 did not give the pistol: `{}`", p[1]);
    assert!(field(p[2], "cur") == Some("1") && field(p[2], "changing") == Some("False") && !p[2].contains("engine=[none]"), "{tag}: key 1 did not give the primary: `{}`", p[2]);
}

#[test]
fn taking_over_the_shooter_while_he_draws_the_breaching_gun_leaves_a_usable_weapon() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-possess-draw", &possess_script("0xBE", "on draw"), false) else { return };
    assert_armed_after_possession(r, "draw");
}

#[test]
fn taking_over_the_shooter_after_his_shell_leaves_a_usable_weapon() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-possess-shot", &possess_script("0x7A", "on shot"), false) else { return };
    assert_armed_after_possession(r, "shot");
}

#[test]
fn taking_over_the_shooter_while_he_puts_the_gun_away_leaves_a_usable_weapon() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-possess-back", &possess_script("0x21", "on back"), false) else { return };
    assert_armed_after_possession(r, "back");
}

#[test]
fn ect_taking_over_the_shooter_after_his_shell_leaves_a_usable_weapon() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-possess-shot-ect", &possess_script("0x7A", "on shot"), true) else { return };
    assert_armed_after_possession(r, "ECT shot");
}

#[test]
fn ect_taking_over_the_shooter_while_he_puts_the_gun_away_leaves_a_usable_weapon() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-possess-back-ect", &possess_script("0x21", "on back"), true) else { return };
    assert_armed_after_possession(r, "ECT back");
}

/// Root cause of missing a weapon after switching operators (the pack's controller logged
/// R6PlayerController.SwitchWeapon accessed None, 11 times). A member's group can say "primary" while the breaching
/// gun is in his hands (the pack AI's re-arm overlapping the order's switch; seen in the ECT shot scene). The order's
/// next switch to the gun's group then sets no pending weapon (R6Rainbow.GetWeapon: the gun is already in hand) and
/// the change's end puts that empty pending weapon in his hands (R6Rainbow.ChangingWeaponEnd); the next change (the
/// re-arm) never ends without a weapon in hand. The aid walks that chain on the first AI member; the player then
/// takes him over. The aid walks that chain on the Shotgun & Clear shooter once his gun is up (the stock AI re-arms a
/// held member before the gun is up, so outside an order the chain does not hold). He must have a gun, not be stuck
/// changing, and the weapon keys must work.
#[test]
fn a_member_whose_weapon_changes_overlapped_is_armed_when_the_player_takes_him_over() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-overlap-switch", &possess_script("0x08", "after the chain that empties his hands (Backspace)"), false) else { return };
    let before = r.lines("[BreachTest] possess first_ai ");
    assert_eq!(before.len(), 1, "no possession:\n{}", dump(r));
    let who = field(before[0], "who").unwrap_or("");
    let after = r.log.split_once(before[0]).map(|(_, a)| a).unwrap_or("");
    let p: Vec<&str> = after.lines().filter(|l| l.contains("[GunTest] probe ") && l.contains(&format!(" {who} player=True "))).collect();
    let steps = r.lines("[BreachTest] chain step=");
    assert!(steps.len() >= 4, "the chain did not run:\n{}", dump(r));
    assert!(p.len() >= 3, "probes missing:\n{}\n{}\n{}", steps.join("\n"), before[0], p.join("\n"));
    assert!(field(p[0], "changing") == Some("False") && !p[0].contains("engine=[none]"), "no usable weapon after the possession: `{}`\n{}\n{}", p[0], steps.join("\n"), before[0]);
    assert!(field(p[1], "cur") == Some("2") && field(p[1], "changing") == Some("False") && !p[1].contains("engine=[none]"), "key 2 did not give the pistol: `{}`", p[1]);
    assert!(field(p[2], "cur") == Some("1") && field(p[2], "changing") == Some("False") && !p[2].contains("engine=[none]"), "key 1 did not give the primary: `{}`", p[2]);
}

/// The same empty hands on the player's own pawn (as after a takeover the guard was too late for), then his own weapon
/// key: the stock R6PlayerController.SwitchWeapon reads the empty hand and the change never ends (can't change it at
/// all). He must get a weapon back and the weapon keys must work.
#[test]
fn the_player_with_empty_hands_gets_a_weapon_back_and_the_keys_work() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = gun_run(&RUN, "breach-empty-hands", include_str!("scripts/breach_empty_hands.txt"), false) else { return };
    let e = r.lines("[BreachTest] empty hands after");
    assert_eq!(e.len(), 1, "the hands were not emptied:\n{}", dump(r));
    let after = r.log.split_once(e[0]).map(|(_, a)| a).unwrap_or("");
    let p: Vec<&str> = after.lines().filter(|l| l.contains("[GunTest] probe ") && l.contains(" player=True ")).collect();
    assert!(p.len() >= 3, "probes missing:\n{}\n{}", e[0], p.join("\n"));
    assert!(field(p[0], "changing") == Some("False") && !p[0].contains("engine=[none]"), "no weapon back: `{}`\n{}", p[0], e[0]);
    assert!(field(p[1], "cur") == Some("1") && field(p[1], "changing") == Some("False") && !p[1].contains("engine=[none]"), "key 1 did not give the primary: `{}`", p[1]);
    assert!(field(p[2], "cur") == Some("2") && field(p[2], "changing") == Some("False") && !p[2].contains("engine=[none]"), "key 2 did not give the pistol: `{}`", p[2]);
}

// ---------------------------------------------------------------------------------------------
// Fast on every order. With Fast armed a door order (Stack Up) and a breach order (Breach Charge &
// Clear) go out fast too: the team runs its approach (ECT's run flag, bRunToTarget, read on every path step).
// Stock has no controller that can run it (ECTFixAI does): the order is a normal one and says why.
// ---------------------------------------------------------------------------------------------

const APPROACH_BINDS: &[(&str, &str)] = &[("F2", "CmdBreachSetup_EX"), ("J", "CmdKitCharge_EX"), ("F7", "SmartTeamRose")];

/// The script with Fast (as written) or without it (the lines marked FAST dropped).
fn fast_variant(script: &str, fast: bool) -> String {
    script.lines().filter(|l| fast || !l.contains("(FAST)")).collect::<Vec<_>>().join("\n")
}

fn approach_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, fast: bool, ect: bool) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let text = fast_variant(script, fast);
        common::fixed_fps(12);
        if !ect {
            return Some(common::run_with(name, &text, false, (640, 480), APPROACH_BINDS));
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        Some(common::run_mod(name, &common::shifted(&text, 1500), APPROACH_BINDS, layers, &kw))
    })
    .as_ref()
}

/// The `[Cmd] approach` line of the order `order` (its spoken label, underscored).
fn approach_line<'a>(r: &'a common::Run, order: &str) -> &'a str {
    let want = format!("order={order} ");
    let cmd = r.lines("[Cmd]");
    r.lines("[Cmd] approach ").into_iter().find(|l| l.contains(&want)).unwrap_or_else(|| panic!("no approach line for {order}:\n{}", cmd.join("\n")))
}

fn run_share(line: &str) -> f32 {
    field(line, "lead_run_share").and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no lead_run_share: {line}"))
}

/// Fast: the lead ran most of his approach; without it he walked it.
fn check_approach(fast: &common::Run, slow: &common::Run, order: &str) {
    let f = approach_line(fast, order);
    let s = approach_line(slow, order);
    assert_eq!(field(f, "fast"), Some("True"), "{f}");
    assert_eq!(field(s, "fast"), Some("False"), "{s}");
    assert!(num(f, "lead_moving") >= 12 && num(s, "lead_moving") >= 12, "no approach to measure:\nfast {f}\nslow {s}");
    assert!(run_share(f) >= 0.6, "Fast did not run the approach:\nfast {f}\nslow {s}\n{}", fast.lines("[Cmd]").join("\n"));
    assert!(run_share(s) <= 0.3, "the order without Fast ran:\nfast {f}\nslow {s}");
    assert!(!fast.lines("[Fast] token ").is_empty(), "no Fast token:\n{}", fast.lines("[Fast]").join("\n"));
    assert!(!fast.lines("[Fast] end ").is_empty(), "the token never ended:\n{}", fast.lines("[Fast]").join("\n"));
    assert!(slow.lines("[Fast] token ").is_empty(), "the order without Fast made a token");
}

#[test]
fn ect_fast_runs_the_approach_of_a_door_order() {
    static FAST: OnceLock<Option<common::Run>> = OnceLock::new();
    static SLOW: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(f) = approach_run(&FAST, "fast-door-ect", include_str!("scripts/fast_door.txt"), true, true) else { return };
    let Some(s) = approach_run(&SLOW, "slow-door-ect", include_str!("scripts/fast_door.txt"), false, true) else { return };
    check_approach(f, s, "Stack_Up");
}

#[test]
fn ect_fast_runs_the_approach_of_a_breach_order() {
    static FAST: OnceLock<Option<common::Run>> = OnceLock::new();
    static SLOW: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(f) = approach_run(&FAST, "fast-breach-ect", include_str!("scripts/fast_breach.txt"), true, true) else { return };
    let Some(s) = approach_run(&SLOW, "slow-breach-ect", include_str!("scripts/fast_breach.txt"), false, true) else { return };
    // A breach token ends at the runner's outcome (ruling R6), so the run must last until the order is over: a run that
    // quits mid-order reads as a token that never ended.
    let out = f.log.find("[Breach] outcome").unwrap_or_else(|| panic!("the run quit before the breach order ended:\n{}", f.lines("[Breach]").join("\n")));
    check_approach(f, s, "Breach_Charge_&_Clear");
    let end = f.log.find("[Fast] end ").unwrap_or(0);
    assert!(out < end, "the token ended before the breach order did:\n{}", f.lines("[Fast]").join("\n"));
}

/// Stock: no run path for a team's approach (R6RainbowAI walks it), so the order keeps its walk and says why.
#[test]
fn fast_on_a_breach_order_without_ect_is_a_normal_order_and_says_why() {
    static FAST: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(f) = approach_run(&FAST, "fast-breach", include_str!("scripts/fast_breach.txt"), true, false) else { return };
    let cmd = f.lines("[Cmd]").join("\n");
    assert!(cmd.contains("list fire line=5.2 label=Breach Charge & Clear") && cmd.contains("fast=True"), "{cmd}");
    assert!(!f.lines("[Fast] unsupported controller=").is_empty(), "{}", f.lines("[Fast]").join("\n"));
    let a = approach_line(f, "Breach_Charge_&_Clear");
    assert!(run_share(a) <= 0.3, "stock ran its approach: {a}");
}
