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
];

const BANK: &str = "Banking House/Mission/BNK_MISSION.pln";

/// The key codes of the scripts below.
fn code(key: &str) -> u32 {
    match key {
        "F2" => 0x71,
        "F4" => 0x73,
        "F5" => 0x74,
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
    &[("F2", "CmdBreachSetup_EX"), ("U", "CmdBreachTeamUp_EX"), ("F6", "CmdFaceDoor_EX"), ("F8", "CmdTrapPlace_EX"), ("F9", "CmdTrapCheck_EX"), ("NumPad7", "CmdTeamProbe_EX"), ("F11", "CmdTrapDefuse_EX")];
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
