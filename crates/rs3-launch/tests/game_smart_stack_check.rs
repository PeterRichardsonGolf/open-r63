//! The door tap and the list's checks. First tap: the team stacks, its front man steps to the side of the door and
//! scans it for traps; the door stays shut. Second tap while it stands there: Ease Open & Clear (`method=EaseClear`),
//! also for a tap that came during the check. The list's Stack & Check scans and then looks (heartbeat sensor, or a
//! crack done as the breach Peek does it), also when the team is stacked already; its Check for Traps only scans.
//! Logged as `[Cmd] ...` and `[Breach] ...` (docs/devenv.md). Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F2", "CmdBreachSetup_EX"),
    ("F4", "SmartAim"),
    ("F5", "SmartCommand"),
    ("F7", "SmartTeamRose"),
    ("F8", "CmdTrapPlace_EX"),
    ("CapsLock", "CmdZoneSafe_EX"),
    ("Comma", "CmdTestNoTerro_EX"),
    ("G", "CmdBreachSetupToward_EX"),
    ("U", "CmdBreachTeamUp_EX"),
    ("E", "CmdBreachCloseDoor_EX"),
    ("K", "CmdCheckCrack_EX"),
    ("L", "CmdLockDoor_EX"),
    ("V", "CmdBreachProbe_EX"),
    ("R", "RegroupOnMe"),
    ("H", "Hold_EX"),
    ("N", "CmdPlayerOnNode_EX"),
    ("B", "CmdPlayerAside_EX"),
    ("O", "CmdBreachOpenDoor_EX"),
    ("Y", "CmdFaceDoorLeaf_EX"),
    ("T", "NextTeam_EX"),
    ("J", "CmdBreachKillFront_EX"),
    ("I", "CmdTrapDefuse_EX"),
    ("M", "CmdPeekClear_EX"),
    ("P", "CmdPossessFirstAi_EX"),
    ("Z", "CmdDeviceRaised_EX"),
    ("F6", "SelectNext_EX"),
];

const BANK: &str = "Banking House/Mission/BNK_MISSION.pln";

/// The key codes of the scripts below.
fn code(key: &str) -> u32 {
    match key {
        "F2" => 0x71,
        "F4" => 0x73,
        "F5" => 0x74,
        "F6" => 0x75,
        "F7" => 0x76,
        "F8" => 0x77,
        "CapsLock" => 0x14,
        "Comma" => 0xBC,
        k => u32::from(k.as_bytes()[0]),
    }
}

/// A Bank script of key presses at frames of the fixed 12 fps. The player cannot be hurt and the terrorists are gone,
/// so no firefight on the team's way decides a run.
fn script(plan: &str, keys: &[(u32, &str)], quit: u32) -> String {
    let mut s = format!("10 map Bank plan {plan}\n");
    for (at, k) in [(1490, "CapsLock"), (1496, "Comma")].iter().chain(keys) {
        s.push_str(&format!("{at} key {:#04x} down\n{} key {:#04x} up\n", code(k), at + 3, code(k)));
    }
    s + &format!("{quit} quit\n")
}

/// One run of `text`; `ect` runs it on the overhaul profile (Elite Counter-Terror's squad AI).
fn play(cell: &'static OnceLock<Option<common::Run>>, name: &str, ect: bool, text: impl FnOnce() -> String) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        if !ect {
            return Some(common::run_full_ini(name, &text(), false, (640, 480), BINDS, None, Some(TRAP_INI)));
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        Some(common::run_mod(name, &common::shifted(&text(), 1500), BINDS, layers, &kw))
    })
    .as_ref()
}

fn num(line: &str, key: &str) -> i64 {
    let pat = format!("{key}=");
    line.split(' ').find_map(|w| w.strip_prefix(&pat)).and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no {key} in {line}"))
}

fn dump(r: &common::Run) -> String {
    r.log.lines().filter(|l| ["[Cmd]", "[Breach]", "[BreachTest]", "hud:", "[Fast]", "[TrapTest]"].iter().any(|t| l.contains(t))).collect::<Vec<_>>().join("\n")
}

/// Where in the log `needle` first is, from `from` on.
fn at(r: &common::Run, needle: &str, from: usize) -> usize {
    r.log[from..].find(needle).map(|i| i + from).unwrap_or_else(|| panic!("no `{needle}` in time:\n{}", dump(r)))
}

/// The lines of `method`'s step `step`.
fn steps<'a>(r: &'a common::Run, step: &str, method: &str) -> Vec<&'a str> {
    r.lines(&format!("[Breach] {step} ")).into_iter().filter(|l| l.contains(&format!(" method={method} "))).collect()
}

/// The front man of `method` stood beside the latch jamb (lateral 128), on the team's side, as the breach Peek's does.
fn beside_the_door(r: &common::Run, method: &str) {
    let l = steps(r, "in_position", method);
    assert!(!l.is_empty(), "{method}: nobody at the door:\n{}", dump(r));
    for x in l {
        assert!((100..230).contains(&num(x, "lat")) && (-110..0).contains(&num(x, "depth")), "not beside the door: {x}");
    }
}

/// The door was shut in every probe before log offset `end`.
fn shut_until(r: &common::Run, end: usize) {
    let probes: Vec<&str> = r.log[..end].lines().filter(|l| l.contains("[BreachTest] probe status=")).collect();
    assert!(probes.len() >= 3, "{}", dump(r));
    assert!(probes.iter().all(|l| num(l, "door_deg") == 0), "the door moved: {probes:?}");
    assert!(!r.log[..end].contains("[Breach] crack ") && !r.log[..end].contains("[Cmd] stack_check team="), "a look before the second tap:\n{}", dump(r));
}

fn goes_in(r: &common::Run) {
    let order = at(r, "[Cmd] order team=0 ", at(r, "breach=EaseClear", 0) - 120);
    assert!(at(r, "[Cmd] trap_check ", 0) < order, "in before the scan:\n{}", dump(r));
    assert!(r.lines("[SmartTarget] hud:").iter().any(|l| l.contains("Ease Open & Clear")), "{}", dump(r));
    beside_the_door(r, "EaseClear");
    assert!(steps(r, "ease", "EaseClear").iter().any(|l| num(l, "deg") >= 60), "not eased open:\n{}", dump(r));
    assert_eq!(steps(r, "flood", "EaseClear").len(), 1, "{}", dump(r));
    assert!(steps(r, "outcome", "EaseClear").iter().any(|l| l.contains(" outcome=entered ")), "{}", dump(r));
}

const TAP_TAP: &[(u32, &str)] = &[
    (1500, "F2"),
    (1510, "U"),
    (1560, "F4"),
    (1566, "F5"),
    (1600, "V"),
    (1640, "V"),
    (1680, "V"),
    (1720, "V"),
    (1800, "F4"),
    (1806, "F5"),
];

fn check_taps(r: &common::Run) {
    let second = at(r, "[Breach] order team=0", at(r, "method=EaseClear", 0) - 60);
    shut_until(r, second);
    beside_the_door(r, "TrapCheck");
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 1, "{}", dump(r));
    assert!(r.lines("[Cmd] trap_check ")[0].contains("traps=0"), "{}", dump(r));
    let done = steps(r, "outcome", "TrapCheck");
    assert!(done.len() == 1 && done[0].contains(" outcome=checked deg=0 "), "{done:?}");
    let hud = r.lines("[SmartTarget] hud:").join("\n");
    assert!(hud.contains("no trap found") && !hud.contains("door clear"), "{hud}");
    assert!(r.log.contains("ack sent: Stack & Check for Traps"), "{}", r.lines("[SmartTarget] ack").join("\n"));
    goes_in(r);
}

fn taps() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    play(&RUN, "tap-tap", false, || script(BANK, TAP_TAP, 2300))
}

#[test]
fn the_first_tap_checks_for_traps_at_a_shut_door_and_the_second_eases_it_open_and_clears() {
    let Some(r) = taps() else { return };
    check_taps(r);
}

#[test]
fn ect_the_first_tap_checks_for_traps_and_the_second_eases_open_and_clears() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = play(&RUN, "tap-tap-ect", true, || script(BANK, TAP_TAP, 2300)) else { return };
    check_taps(r);
}

#[test]
fn a_tap_during_the_check_is_remembered_and_goes_in_after_it() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1560, "F4"), (1566, "F5"), (1572, "F5")];
    let Some(r) = play(&RUN, "tap-early", false, || script(BANK, &keys, 2200)) else { return };
    let next = at(r, "[Cmd] tap next ", 0);
    assert!(next < at(r, "[Cmd] trap_check ", 0), "the second tap came after the check:\n{}", dump(r));
    assert!(steps(r, "outcome", "TrapCheck").iter().all(|l| l.contains(" outcome=checked deg=0 ")), "{}", dump(r));
    goes_in(r);
}

#[test]
fn a_trapped_door_is_never_opened_by_a_tap() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1530, "F8"),
        (1560, "F4"),
        (1566, "F5"),
        (1572, "F5"), // during the check
        (1700, "V"),
        (1800, "F4"), // stacked, the trap known
        (1806, "F5"),
        (1860, "V"),
        (1960, "V"),
    ];
    let Some(r) = play(&RUN, "tap-trap", false, || script(BANK, &keys, 2000)) else { return };
    assert!(r.log.contains("[Cmd] tap next "), "{}", dump(r));
    assert!(r.lines("[Cmd] trap_check ").iter().any(|l| l.contains("traps=1")), "{}", dump(r));
    assert_eq!(r.lines("[Cmd] stack_check_trap ").len(), 2, "said and held at the check and at the later tap:\n{}", dump(r));
    assert_eq!(r.lines("[SmartTarget] hud:").iter().filter(|l| l.contains("trap on the door")).count(), 2, "{}", dump(r));
    assert!(!r.log.contains("method=EaseClear"), "in through a trapped door:\n{}", dump(r));
    shut_until(r, r.log.len());
}

#[test]
fn the_lists_check_looks_from_beside_the_door_also_when_stacked() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1530, "K"), // a crack, although the default kit carries a heartbeat sensor
        (1560, "F7"),
        (1572, "3"),
        (1584, "1"),
        (1780, "K"),
        (1800, "F7"), // stacked: the same line again, now with the sensor
        (1812, "3"),
        (1824, "1"),
        (1920, "F7"), // and Check for Traps
        (1932, "3"),
        (1944, "3"),
        (2040, "F4"), // a tap while stacked and checked
        (2046, "F5"),
    ];
    let Some(r) = play(&RUN, "list-check", false, || script(BANK, &keys, 2500)) else { return };
    let c = r.lines("[Cmd] stack_check team=");
    assert_eq!(c.len(), 2, "{}", dump(r));
    assert!(c[0].contains("method=crack") && c[0].contains("contacts=0"), "{}", c[0]);
    assert!((15..=30).contains(&num(c[0], "crack_deg")), "{}", c[0]);
    assert!(c[1].contains("method=hbs") && num(c[1], "crack_deg") == 0, "{}", c[1]);
    let shut = r.lines("[Cmd] stack_check_close");
    assert!(shut.len() == 1 && num(shut[0], "deg") <= 3, "{shut:?}");
    beside_the_door(r, "StackCheck");
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 1, "{}", dump(r));
    assert_eq!(r.lines("[SmartTarget] smart command: stack up").len(), 1, "stacked again though it stood there:\n{}", dump(r));
    assert!(r.lines("[Cmd] order").iter().any(|l| l.contains("order=Check for Traps ")), "{}", dump(r));
    goes_in(r);
}

#[test]
fn an_order_in_between_makes_the_next_tap_a_first_tap() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1560, "F4"),
        (1566, "F5"),
        (1760, "R"), // the game's own regroup key
        (1790, "F4"),
        (1796, "F5"),
        (2000, "H"), // the mod's hold key
        (2020, "F4"),
        (2026, "F5"),
    ];
    let Some(r) = play(&RUN, "tap-between", false, || script(BANK, &keys, 2300)) else { return };
    let gone = r.lines("[Cmd] stack forgotten ");
    assert_eq!(gone.len(), 2, "{}", dump(r));
    assert!(gone[1].contains("by=order"), "{gone:?}");
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 3, "each tap a first tap:\n{}", dump(r));
    assert!(!r.log.contains("method=EaseClear"), "{}", dump(r));
}

#[test]
fn the_taps_at_a_door_that_swings_toward_the_team() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "G"), (1510, "U"), (1530, "E"), (1560, "F4"), (1566, "F5"), (1800, "F4"), (1806, "F5")];
    let Some(r) = play(&RUN, "tap-toward", false, || script(BANK, &keys, 2300)) else { return };
    assert!(steps(r, "order", "EaseClear").iter().all(|l| l.contains("swing=toward")), "{}", dump(r));
    goes_in(r);
}

/// The player and one man.
#[test]
fn the_taps_with_one_man_left() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = play(&RUN, "tap-one-man", false, || {
        let plan = common::plan_with("tap-one-man", |p| p.teams[0].operatives.truncate(2));
        script(&plan.display().to_string(), TAP_TAP, 2300)
    }) else {
        return;
    };
    assert!(steps(r, "order", "EaseClear").iter().all(|l| l.contains("members=2")), "{}", dump(r));
    check_taps(r);
}

#[test]
fn at_a_locked_door_the_second_tap_picks_the_lock_first() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1530, "L"), (1560, "F4"), (1566, "F5"), (1800, "F4"), (1806, "F5"), (1824, "F4"), (1830, "F5")];
    let Some(r) = play(&RUN, "tap-locked", false, || script(BANK, &keys, 2600)) else { return };
    assert!(steps(r, "outcome", "TrapCheck").iter().all(|l| l.contains(" outcome=checked deg=0 ") && l.contains(" locked=True ")), "{}", dump(r));
    assert!(!steps(r, "pick", "EaseClear").is_empty(), "{}", dump(r));
    assert!(r.log.contains("[Cmd] tap ignored "), "a third tap during the pick changes nothing:\n{}", dump(r));
    goes_in(r);
}

/// How often the caption line said `text`.
fn said(r: &common::Run, text: &str) -> usize {
    r.lines("[SmartTarget] hud:").iter().filter(|l| l.contains(text)).count()
}

/// The door's angle in each probe.
fn probed(r: &common::Run) -> Vec<i64> {
    r.lines("[BreachTest] probe status=").iter().map(|l| num(l, "door_deg")).collect()
}

/// Taps at the leaf once the game calls the door open (from 90 degrees on), one after the other into the flood: the
/// stock default order there is Close. The player steps in front of the door to see its leaf, and out of the way again.
#[test]
fn taps_at_the_opening_door_never_cancel_the_entry_or_close_it() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let mut keys = vec![(1500, "F2"), (1510, "U"), (1560, "F4"), (1566, "F5"), (1800, "F4"), (1806, "F5"), (1840, "N"), (1892, "B")];
    for at in [1844, 1856, 1868, 1880] {
        keys.extend([(at, "Y"), (at + 3, "F4"), (at + 6, "F5")]);
    }
    let Some(r) = play(&RUN, "tap-opening", false, || script(BANK, &keys, 2300)) else { return };
    let kept = r.lines("[Cmd] tap ignored ");
    assert!(kept.iter().any(|l| num(l, "deg") >= 90 && l.contains(" step=act ")), "no tap past 90 degrees:\n{}", dump(r));
    assert!(kept.iter().any(|l| l.contains(" step=flood ")), "no tap in the flood:\n{}", dump(r));
    assert_eq!(said(r, "Already going in"), 1, "{}", dump(r));
    goes_in(r);
    assert!(steps(r, "outcome", "EaseClear").iter().all(|l| num(l, "deg") >= 90), "the door was closed again:\n{}", dump(r));
}

/// An order for another door while the team eases this one open: the entry ends, and the tap there is a first tap. A
/// team switch then ends that stack.
#[test]
fn a_tap_at_another_door_ends_the_entry_and_a_team_switch_the_stack() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1560, "F4"),
        (1566, "F5"),
        (1800, "F4"),
        (1806, "F5"),
        (1824, "G"), // at the other door
        (1836, "F4"),
        (1842, "F5"),
        (1850, "U"),
        (2200, "T"),
    ];
    let Some(r) = play(&RUN, "tap-elsewhere", false, || script(BANK, &keys, 2300)) else { return };
    let o = steps(r, "outcome", "EaseClear");
    assert!(o.len() == 1 && o[0].contains(" outcome=cancelled:"), "{}", dump(r));
    let c = steps(r, "order", "TrapCheck");
    let door = |l: &str| l.split(" door=").nth(1).unwrap().split(' ').next().unwrap().to_string();
    assert!(c.len() == 2 && door(c[0]) != door(c[1]), "{}", dump(r));
    let gone = r.lines("[Cmd] stack forgotten ");
    assert!(gone.last().is_some_and(|l| l.contains("by=team_switch") && door(l) == door(c[1])), "{}", dump(r));
}

/// Stacked at one door, a tap at another: a first tap there.
#[test]
fn a_tap_at_another_door_while_stacked_is_a_first_tap() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1560, "F4"), (1566, "F5"), (1800, "G"), (1810, "U"), (1840, "F4"), (1846, "F5")];
    let Some(r) = play(&RUN, "tap-other", false, || script(BANK, &keys, 2200)) else { return };
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 2, "{}", dump(r));
    assert_eq!(r.lines("[Cmd] stack forgotten ").len(), 1, "{}", dump(r));
    assert!(!r.log.contains("method=EaseClear"), "{}", dump(r));
}

#[test]
fn the_next_man_goes_in_when_the_front_man_is_shot_at_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1560, "F4"), (1566, "F5"), (1760, "J"), (1800, "F4"), (1806, "F5")];
    let Some(r) = play(&RUN, "tap-front-down", false, || script(BANK, &keys, 2300)) else { return };
    let dead = r.lines("[BreachTest] killed front ")[0].split(' ').rev().nth(1).unwrap().to_string();
    let o = steps(r, "order", "EaseClear");
    assert!(o.len() == 1 && !o[0].contains(&format!(" carrier={dead} ")), "{}", dump(r));
    goes_in(r);
}

/// The player in front of the door at the second tap: the door stays shut, the team asks him out at once and goes in by
/// itself when he is.
#[test]
fn the_door_stays_shut_until_the_player_is_out_of_the_doorway() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1560, "F4"),
        (1566, "F5"),
        (1760, "N"), // in the doorway, looking at the leaf
        (1770, "Y"),
        (1800, "F4"),
        (1806, "F5"),
        (1830, "V"),
        (1860, "V"),
        (1866, "B"), // out of it after 5 s
    ];
    let Some(r) = play(&RUN, "tap-doorway", false, || script(BANK, &keys, 2300)) else { return };
    let ask = steps(r, "doorway", "EaseClear");
    assert!(ask.len() == 2 && num(ask[0], "deg") == 0 && ask[0].contains(" secs=0.0 "), "asked at once, then every 4 s:\n{}", dump(r));
    assert_eq!(said(r, "Step out of the doorway"), 2, "{}", dump(r));
    assert_eq!(probed(r), [0, 0], "{}", dump(r));
    assert!(at(r, "[Breach] doorway_free ", 0) < at(r, "[Breach] ease ", 0), "{}", dump(r));
    goes_in(r);
}

/// He stays there: after 15 s the team says so and stands stacked as before, so the next tap is a second tap.
#[test]
fn the_team_stays_stacked_when_the_player_never_leaves_the_doorway() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1560, "F4"),
        (1566, "F5"),
        (1760, "N"),
        (1770, "Y"),
        (1800, "F4"),
        (1806, "F5"),
        (1980, "V"),
        (2020, "V"),
        (2030, "F2"), // beside the door again
        (2050, "F4"),
        (2056, "F5"),
    ];
    let Some(r) = play(&RUN, "tap-doorway-stays", false, || script(BANK, &keys, 2550)) else { return };
    let o = steps(r, "outcome", "EaseClear");
    assert!(o.len() == 2 && o[0].contains(" outcome=held:doorway deg=0 "), "{}", dump(r));
    assert_eq!(probed(r), [0, 0], "{}", dump(r));
    assert_eq!(said(r, "Ease Open & Clear stopped"), 1, "{}", dump(r));
    assert_eq!(r.lines("RMV_TeamOrderFromLeadNil").len(), 1, "the end is not spoken:\n{}", dump(r));
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 1, "the tap after it was a first tap:\n{}", dump(r));
    goes_in(r);
}

/// The player walks into the doorway while the door is easing open: the old rule, nobody gets in, and the end is captioned.
#[test]
fn an_entry_the_player_blocks_later_ends_with_a_word() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1560, "F4"), (1566, "F5"), (1800, "F4"), (1806, "F5"), (1836, "N")];
    let Some(r) = play(&RUN, "tap-doorway-late", false, || script(BANK, &keys, 2300)) else { return };
    assert!(steps(r, "outcome", "EaseClear").iter().any(|l| l.contains(" outcome=flood_no_entry ")), "{}", dump(r));
    assert_eq!(said(r, "Ease Open & Clear stopped"), 1, "{}", dump(r));
}

/// A door found 60 degrees open, which the game still calls closed: both taps work there, and the second eases it on.
#[test]
fn both_taps_work_at_a_door_that_stands_ajar() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1510, "U"), (1530, "O"), (1560, "F4"), (1566, "F5"), (1760, "V"), (1800, "F4"), (1806, "F5")];
    let Some(r) = play(&RUN, "tap-ajar", false, || script(BANK, &keys, 2300)) else { return };
    let c = steps(r, "outcome", "TrapCheck");
    assert!(c.len() == 1 && c[0].contains(" outcome=checked "), "{}", dump(r));
    assert!((50..=70).contains(&probed(r)[0]), "{}", dump(r));
    goes_in(r);
    let e = steps(r, "ease", "EaseClear");
    assert!(e.len() == 1 && num(e[0], "deg") >= 160, "{e:?}");
}

/// The list's Stack & Check cancelled during its look through the crack, with a tap remembered: the leaf goes back to
/// where it was, and the tap is not dropped in silence.
#[test]
fn a_cancelled_look_closes_the_crack_and_says_the_tap_is_dropped() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1530, "K"),
        (1560, "F7"),
        (1572, "3"),
        (1584, "1"),
        (1600, "F4"),
        (1604, "F5"),
        (1612, "H"),
        (1700, "V"),
    ];
    let Some(r) = play(&RUN, "check-cancelled", false, || script(BANK, &keys, 1800)) else { return };
    assert_eq!(steps(r, "crack", "StackCheck").len(), 1, "cancelled before the look:\n{}", dump(r));
    assert!(steps(r, "outcome", "StackCheck").iter().any(|l| l.contains(" outcome=cancelled:")), "{}", dump(r));
    assert_eq!(probed(r), [0], "the crack was left open:\n{}", dump(r));
    assert!(r.log.contains("[Cmd] tap next ") && r.lines("[Cmd] tap dropped ").len() == 1, "{}", dump(r));
    assert_eq!(said(r, "Ease Open & Clear dropped"), 1, "{}", dump(r));
    assert!(!r.log.contains("method=EaseClear"), "{}", dump(r));
}

/// A trap that is there only once the door is cracked: the check ends as a trap, not as a clear door.
#[test]
fn a_trap_first_seen_through_the_crack_ends_the_check_as_a_trap() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1530, "K"),
        (1560, "F7"),
        (1572, "3"),
        (1584, "1"),
        (1608, "F8"),
        (1700, "V"),
        (1800, "F4"),
        (1806, "F5"),
        (1900, "V"),
    ];
    let Some(r) = play(&RUN, "check-late-trap", false, || script(BANK, &keys, 1950)) else { return };
    assert!(r.lines("[Cmd] stack_check team=").iter().any(|l| l.contains("method=crack") && l.contains("traps=1")), "{}", dump(r));
    assert!(steps(r, "outcome", "StackCheck").iter().any(|l| l.contains(" outcome=trap deg=0 ")), "{}", dump(r));
    assert_eq!(r.lines("[Cmd] stack_check_trap ").len(), 2, "at the look and at the tap:\n{}", dump(r));
    assert_eq!(probed(r), [0, 0], "{}", dump(r));
    assert!(!r.log.contains("method=EaseClear"), "{}", dump(r));
}

/// One man picked and stacked at the door with a tap, then line `row` of the list's Investigate page and what follows.
fn picked(cell: &'static OnceLock<Option<common::Run>>, name: &str, row: &'static str, trap: bool, then: &[(u32, &str)]) -> Option<&'static common::Run> {
    let mut keys = vec![(1500, "F2"), (1510, "U"), (1530, "F6"), (1560, "F4"), (1566, "F5"), (1740, "V")];
    if trap {
        keys.push((1520, "F8"));
    }
    keys.extend([(1800, "F7"), (1812, "3"), (1824, row), (1850, "V"), (1900, "V"), (1960, "V")]);
    keys.extend(then);
    let quit = keys.iter().map(|k| k.0).max().unwrap() + 60;
    let r = play(cell, name, false, || script(BANK, &keys, quit))?;
    assert_eq!(r.lines("[SmartTarget] group: stack 1 ").len(), 1, "stacked by the tap alone:\n{}", group_dump(r));
    Some(r)
}

fn group_dump(r: &common::Run) -> String {
    format!("{}\n{}", r.lines("[SmartTarget] group:").join("\n"), dump(r))
}

/// Whether every probe found the door shut: at least one for each of the four `V` presses in [`picked`].
fn stayed_shut(deg: &[i64]) -> bool {
    deg.len() >= 4 && deg.iter().all(|d| *d == 0)
}

/// A log without probes proves nothing about the door.
#[test]
fn no_probe_does_not_count_as_a_shut_door() {
    assert!(stayed_shut(&[0; 4]) && !stayed_shut(&[0, 0, 0, 170]));
    assert!(!stayed_shut(&[]) && !stayed_shut(&[0; 3]));
}

/// The check `order` ran at a shut door, the door was never opened and the man was sent nowhere but to the stack.
fn checked_from_outside(r: &common::Run, order: &str) -> String {
    assert!(r.lines("[Cmd] order").iter().any(|l| l.contains(&format!("order={order}"))), "{}", group_dump(r));
    assert!(stayed_shut(&probed(r)), "the check opened the door, or no probe saw it: {:?}\n{}", probed(r), group_dump(r));
    assert!(!r.log.contains("group: breach") && !r.log.contains("group: enter"), "the check sent him in:\n{}", group_dump(r));
    assert_eq!(r.lines("[SmartTarget] group: send ").len(), 1, "{}", group_dump(r));
    let c = r.lines("[Cmd] group_check door=");
    assert_eq!(c.len(), 2, "the tap's scan and the list's check:\n{}", group_dump(r));
    assert!(c[0].contains(" method=traps "), "{}", c[0]);
    assert!(c.iter().all(|l| num(l, "door_deg") == 0), "{c:?}");
    c[1].to_string()
}

#[test]
fn stack_and_check_with_a_man_picked_never_opens_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = picked(&RUN, "group-stack-check", "1", false, &[]) else { return };
    let c = checked_from_outside(r, "Stack & Check");
    assert!(c.contains(" traps=0") && (c.contains(" method=hbs ") || c.contains(" method=none ")), "{c}");
    assert_eq!(said(r, "door clear") + said(r, "no trap found, no sensor"), 1, "{}", group_dump(r));
}

/// A tap at a trapped door: the man picked finds the trap by himself, and the second tap does not send him in.
#[test]
fn a_picked_man_checks_for_traps_with_the_first_tap() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1510, "U"),
        (1520, "F8"),
        (1530, "F6"),
        (1560, "F4"),
        (1566, "F5"),
        (1740, "V"),
        (1800, "F4"),
        (1806, "F5"),
        (1860, "V"),
        (1920, "V"),
    ];
    let Some(r) = play(&RUN, "group-tap-trap", false, || script(BANK, &keys, 1980)) else { return };
    let c = r.lines("[Cmd] group_check door=");
    assert!(c.len() == 1 && c[0].contains(" method=traps ") && c[0].contains(" traps=1"), "{}", group_dump(r));
    assert_eq!(said(r, "trap on the door"), 2, "at the scan and at the second tap:\n{}", group_dump(r));
    assert!(!r.log.contains("group: breach"), "{}", group_dump(r));
    assert_eq!(probed(r), [0, 0, 0], "{}", group_dump(r));
}

#[test]
fn check_for_traps_with_a_man_picked_never_opens_the_door() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = picked(&RUN, "group-trap-check", "3", false, &[]) else { return };
    let c = checked_from_outside(r, "Check for Traps");
    assert!(c.contains(" method=traps ") && c.contains(" traps=0"), "{c}");
    assert_eq!(said(r, "no trap found"), 2, "{}", group_dump(r));
}

/// A trap he finds: he says so at the tap and at the list's check, and the tap that would send him in says it again
/// instead. (With a trap known the list has Defuse Trap in place of Check for Traps.)
#[test]
fn a_picked_man_does_not_open_a_door_he_found_a_trap_on() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = picked(&RUN, "group-trap", "1", true, &[(2000, "F4"), (2006, "F5"), (2060, "V"), (2120, "V")]) else { return };
    let c = checked_from_outside(r, "Stack & Check");
    assert!(c.contains(" traps=1"), "{c}");
    assert_eq!(said(r, "trap on the door"), 3, "{}", group_dump(r));
}

/// The check ordered before he stands there: he walks to the door and checks it then. The tap after it sends him in.
#[test]
fn a_picked_man_checks_when_he_gets_to_the_door_and_a_tap_still_sends_him_in() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [
        (1500, "F2"),
        (1530, "F6"),
        (1560, "F7"),
        (1572, "3"),
        (1584, "3"),
        (1900, "V"),
        (1960, "F4"),
        (1966, "F5"),
        (2040, "V"),
    ];
    let Some(r) = play(&RUN, "group-check-walk", false, || script(BANK, &keys, 2150)) else { return };
    let check = at(r, "[Cmd] group_check door=", at(r, "[SmartTarget] group: send ", 0));
    assert!(at(r, "[SmartTarget] group: breach ", 0) > check, "{}", group_dump(r));
    let deg = probed(r);
    assert!(deg[0] == 0 && deg[1] >= 60, "{deg:?}\n{}", group_dump(r));
    assert!(r.log.contains("[SmartTarget] group: enter "), "{}", group_dump(r));
}

/// He is kept away from the door until the check is given up, and gets there late, with no new order for it. The tap
/// then does the scan and leaves the door shut; the next one sends him in.
#[test]
fn a_picked_man_who_comes_late_scans_the_door_before_he_opens_it() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let mut keys = vec![(1500, "F2"), (1530, "F6"), (1556, "U"), (1560, "F4"), (1566, "F5")];
    // Put back from the door again and again, for more than the 30 s of the check.
    keys.extend((1572..1980).step_by(8).map(|at| (at, "U")));
    // Then he falls in on the player, who stands beside the door.
    keys.extend([(1990, "R"), (2060, "V"), (2070, "F4"), (2076, "F5"), (2140, "V"), (2150, "F4"), (2156, "F5"), (2240, "V")]);
    let Some(r) = play(&RUN, "group-late", false, || script(BANK, &keys, 2300)) else { return };
    let dropped = at(r, "[Cmd] group_check dropped ", at(r, "[SmartTarget] group: send ", 0));
    assert!(r.log[dropped..].lines().next().unwrap().contains("why=not_at_door"), "{}", group_dump(r));
    let c = r.lines("[Cmd] group_check door=");
    assert!(c.len() == 1 && c[0].contains(" method=traps ") && c[0].contains(" traps=0"), "{}", group_dump(r));
    let scan = at(r, "[Cmd] group_check door=", dropped);
    assert!(at(r, "[SmartTarget] group: breach ", 0) > scan, "{}", group_dump(r));
    let deg = probed(r);
    assert!(deg[..2] == [0, 0] && deg[2] >= 60, "{deg:?}\n{}", group_dump(r));
}

#[test]
fn the_check_method_is_snake_then_heartbeat_then_a_crack_and_never_on_a_locked_door() {
    let Some(r) = taps() else { return };
    for want in [
        "wheel-test check snake 1 hbs 1 locked 0: snake",
        "wheel-test check snake 0 hbs 1 locked 0: hbs",
        "wheel-test check snake 0 hbs 0 locked 0: crack",
        "wheel-test check snake 0 hbs 0 locked 1: none",
    ] {
        assert!(r.lines("[SmartTarget]").iter().any(|l| l.contains(want)), "missing `{want}`");
    }
}

// ---------------------------------------------------------------------------------------------
// Traps: Check for Traps, Defuse Trap, the trapped-door
// memory and the stall watch, with a test trap (SmartTargetTestTrap) placed at the door.
// ---------------------------------------------------------------------------------------------

const TRAP_BINDS: &[(&str, &str)] =
    &[("F2", "CmdBreachSetup_EX"), ("U", "CmdBreachTeamUp_EX"), ("F6", "CmdFaceDoor_EX"), ("F8", "CmdTrapPlace_EX"), ("F9", "CmdTrapCheck_EX"), ("NumPad7", "CmdTeamProbe_EX"), ("F11", "CmdTrapDefuse_EX"), ("B", "CmdPlayerAside_EX")];
const TRAP_INI: &str = "[SmartTarget.SmartTargetCA]\r\nTrapClasses=TerrorismDoorTrap\r\nTrapClasses=DoorTripwire\r\nTrapClasses=DynamicDoorTrap\r\nTrapClasses=DynamicTripwire\r\nTrapClasses=SmartTargetTestTrap\r\nStallSecs=5\r\n";

fn trap_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, ini: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_stack_check", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_full_ini(name, script, false, (640, 480), TRAP_BINDS, None, Some(ini)))
    })
    .as_ref()
}

fn traps() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    trap_run(&RUN, "trap-check", include_str!("scripts/trap_check.txt"), TRAP_INI)
}

fn probe_trapdoor(r: &common::Run, n: usize) -> String {
    let tag = format!("[TeamTest] probe n={n} ");
    let l = r.lines(&tag).first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no `{tag}`:\n{}", r.lines("[").join("\n")));
    l.split(" trapdoor=").nth(1).unwrap_or_else(|| panic!("no trapdoor in {l}")).split(' ').next().unwrap().to_string()
}

#[test]
fn check_for_traps_finds_the_trap_and_remembers_the_door() {
    let Some(r) = traps() else { return };
    assert!(r.log.contains("[TrapTest] placed="), "{}", r.lines("[TrapTest]").join("\n"));
    assert_eq!(probe_trapdoor(r, 1), "0");
    let check = r.lines("[Cmd] trap_check ");
    assert!(check.iter().any(|l| l.contains("traps=1")), "{}", r.lines("[Cmd]").join("\n"));
    assert!(r.lines("[Cmd] stack_check_trap ").iter().any(|l| l.contains("hold=1")), "{}", r.lines("[Cmd]").join("\n"));
    assert_eq!(probe_trapdoor(r, 2), "1");
}

#[test]
fn defuse_trap_sends_the_team_and_the_row_reverts_when_the_trap_is_gone() {
    let Some(r) = traps() else { return };
    let order = r.lines("[Cmd] order ").into_iter().find(|l| l.contains("order=Defuse Trap")).unwrap_or_else(|| panic!("{}", r.lines("[Cmd]").join("\n")));
    assert!(order.contains("action=3 sub=-1 zulu=False"), "{order}");
    // The front man stood beside the frame for the check: he has stepped back, so the man who works it can pass.
    assert!(r.lines("[Breach] approach ").iter().any(|l| l.contains(" as=step_back ")), "{}", r.lines("[Breach]").join("\n"));
    assert!(r.log.contains("[TrapTest] worked by="), "the team never worked the trap:\n{}", r.lines("[").join("\n"));
    assert_eq!(probe_trapdoor(r, 3), "0", "the door is forgotten once its trap is gone");
}

/// Defuse Trap ordered from the door's own path node, where the man who works the trap has to stand: the team asks the
/// player out at the order and works the trap by itself when he is.
#[test]
fn defuse_trap_asks_the_player_out_of_the_doorway_first() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = trap_run(&RUN, "trap-doorway", include_str!("scripts/trap_doorway.txt"), TRAP_INI) else { return };
    let wait = at(r, "[Cmd] trap wait door=", 0);
    let ask = at(r, "Step out of the doorway", wait);
    let order = at(r, "order=Defuse Trap", 0);
    assert!(ask < order && at(r, "[Cmd] trap wait over ", ask) < order, "{}", dump(r));
    assert!(r.log[ask..order].contains("why=free"), "{}", dump(r));
    assert_eq!(said(r, "Step out of the doorway"), 2, "at once, then every 4 s:\n{}", dump(r));
    assert!(r.log[order..].contains("[TrapTest] worked by="), "the team never worked the trap:\n{}", dump(r));
    assert_eq!(probe_trapdoor(r, 3), "0", "{}", dump(r));
}

/// What the caption line showed in each probe.
fn shown(r: &common::Run) -> Vec<String> {
    r.lines("[BreachTest] probe status=").iter().map(|l| l.split(" hud=\"").nth(1).unwrap_or_default().trim_end_matches('"').to_string()).collect()
}

/// A tap at another door drops the one remembered at this door: the caption on the screen says that too.
#[test]
fn a_remembered_tap_dropped_by_a_tap_elsewhere_is_said_on_the_screen() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1500, "F2"), (1560, "F4"), (1566, "F5"), (1572, "F5"), (1576, "G"), (1582, "F4"), (1588, "F5"), (1592, "V")];
    let Some(r) = play(&RUN, "tap-dropped", false, || script(BANK, &keys, 1700)) else { return };
    assert!(r.log.contains("[Cmd] tap next ") && r.lines("[Cmd] tap dropped ").len() == 1, "{}", dump(r));
    let hud = shown(r);
    assert!(hud.len() == 1 && hud[0].contains("Stack & Check for Traps") && hud[0].contains("dropped"), "{hud:?}\n{}", dump(r));
}

/// A trapped door, the team stacked and checked there, the player in its doorway at frame 1700 and looking at the leaf;
/// Defuse Trap at 1720, then `keys`.
fn waiting(cell: &'static OnceLock<Option<common::Run>>, name: &str, keys: &[(u32, &str)], quit: u32) -> Option<&'static common::Run> {
    let scene = [(1500, "F2"), (1510, "U"), (1530, "F8"), (1560, "F4"), (1566, "F5"), (1700, "N"), (1710, "Y"), (1720, "I")];
    let r = play(cell, name, false, || script(BANK, &[&scene, keys].concat(), quit))?;
    assert!(r.log.contains("[Cmd] trap wait door="), "Defuse Trap did not wait:\n{}", dump(r));
    Some(r)
}

/// The wait ended for `why`, and from there on the team neither asks the player out nor goes to the trap.
fn no_defuse_after(r: &common::Run, why: &str) {
    let over = at(r, "[Cmd] trap wait over ", 0);
    assert!(r.log[over..].lines().next().unwrap().contains(&format!(" why={why} ")), "{}", dump(r));
    assert!(!r.log.contains("order=Defuse Trap"), "Defuse Trap went out by itself:\n{}", dump(r));
    assert!(!r.log[over..].contains("Step out of the doorway"), "asked out for an order that is gone:\n{}", dump(r));
}

/// The player in the doorway, Defuse Trap, then Open & Clear from the list, and only then he steps out.
#[test]
fn a_door_order_replaces_a_defuse_trap_that_waits() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let keys = [(1732, "F7"), (1744, "4"), (1756, "1"), (1830, "B"), (2100, "V")];
    let Some(r) = waiting(&RUN, "trap-wait-door-order", &keys, 2150) else { return };
    assert!(at(r, "order=Open & Clear ", 0) > at(r, "[Cmd] trap wait door=", 0), "{}", dump(r));
    no_defuse_after(r, "order");
    assert!(probed(r)[0] >= 60, "the newer order did not go on:\n{}", dump(r));
}

#[test]
fn a_breach_order_replaces_a_defuse_trap_that_waits() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = waiting(&RUN, "trap-wait-breach-order", &[(1744, "M"), (1764, "B")], 2150) else { return };
    no_defuse_after(r, "order");
    let o = steps(r, "outcome", "PeekClear");
    assert!(o.len() == 1 && !o[0].contains(" outcome=cancelled:"), "the newer order did not go on:\n{}", dump(r));
}

/// The game's own regroup key.
#[test]
fn a_regroup_replaces_a_defuse_trap_that_waits() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = waiting(&RUN, "trap-wait-regroup", &[(1744, "R"), (1830, "B")], 1950) else { return };
    let over = r.lines("[Cmd] trap wait over ");
    assert!(over.len() == 1 && (over[0].contains("why=order ") || over[0].contains("why=follow ")), "{}", dump(r));
    assert!(!r.log.contains("order=Defuse Trap"), "{}", dump(r));
}

/// A stock team order that no path of ours sends (here on a device ahead): the team's own state shows it.
#[test]
fn a_stock_order_the_mod_did_not_send_replaces_a_defuse_trap_that_waits() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = waiting(&RUN, "trap-wait-stock-order", &[(1744, "Z"), (1830, "B")], 1950) else { return };
    assert!(r.log.contains("[DeviceTest] order "), "{}", dump(r));
    no_defuse_after(r, "team_action");
}

/// The player goes on as another man, who stands outside the doorway: nobody stepped out of it.
#[test]
fn a_defuse_trap_that_waits_ends_with_the_man_who_gave_it() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = waiting(&RUN, "trap-wait-new-man", &[(1744, "P")], 1950) else { return };
    assert!(r.log.contains("[BreachTest] possess first_ai index=1"), "{}", dump(r));
    no_defuse_after(r, "new_pawn");
}

/// Out of the doorway in the frame the list comes up, and the list stays up for longer than the wait lasts.
#[test]
fn a_defuse_trap_that_waits_for_a_menu_ends_after_the_same_time() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = waiting(&RUN, "trap-wait-menu", &[(1744, "B"), (1744, "F7"), (1960, "F7")], 2050) else { return };
    let over = r.lines("[Cmd] trap wait over ");
    let secs: f32 = over[0].split(" secs=").nth(1).unwrap().trim().parse().unwrap();
    assert!(over.len() == 1 && (15.0..16.0).contains(&secs), "{}", dump(r));
    no_defuse_after(r, "menu");
    assert_eq!(said(r, "Defuse Trap stopped"), 1, "{}", dump(r));
}

#[test]
fn an_inert_trap_logs_a_stall() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let ini = format!("{TRAP_INI}[SmartTarget.SmartTargetTestTrap]\r\nbInert=True\r\n");
    let Some(r) = trap_run(&RUN, "trap-stall", include_str!("scripts/trap_defuse.txt"), &ini) else { return };
    let stall = r.lines("[Cmd] stall ");
    assert_eq!(stall.len(), 1, "{}", r.lines("[Cmd]").join("\n"));
    assert!(stall[0].contains("target=SmartTargetTestTrap order=Defuse Trap"), "{}", stall[0]);
    assert!(!r.log.contains("[TrapTest] worked"));
}
