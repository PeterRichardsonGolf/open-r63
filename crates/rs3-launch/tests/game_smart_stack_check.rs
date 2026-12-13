//! The door tap is Stack & Check (a snake cam if the team has
//! one). The team stacks off the door, its front man checks the door (heartbeat sensor if a member
//! carries one, otherwise he eases it a crack and looks), the team holds, and the count of contacts
//! is captioned. Logged as `[Cmd] stack_check ...` (docs/devenv.md). Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F4", "SmartAim"), ("F5", "SmartCommand"), ("F6", "CmdFaceDoor_EX"), ("F7", "CmdCheckCrack_EX")];

fn run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_stack_check", &why);
            return None;
        }
        Some(common::run_full("smart-stack-check", include_str!("scripts/smart_stack_check.txt"), false, (640, 480), BINDS, None))
    })
    .as_ref()
}

/// The check lines (`[Cmd] stack_check team=...`), not the re-close line `[Cmd] stack_check_close`.
fn checks(r: &common::Run) -> Vec<&str> {
    r.lines("[Cmd] stack_check team=")
}

#[test]
fn a_tap_on_a_door_stacks_then_cracks_it_and_counts_contacts() {
    let Some(r) = run() else { return };
    let c = checks(r);
    let first = c.first().unwrap_or_else(|| panic!("no stack_check:\n{}", r.lines("[Cmd]").join("\n")));
    assert!(first.contains("method=crack"), "the forced first check is a crack: {first}");
    assert!(first.contains("contacts="), "no contact count: {first}");
    let deg: f32 = first.split("crack_deg=").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).unwrap_or(-1.0);
    assert!(deg > 0.0 && deg <= 20.5, "the crack is {deg} deg, not a small opening: {first}");
}

#[test]
fn the_team_holds_after_the_check_and_a_second_tap_does_not_send_open_and_clear() {
    let Some(r) = run() else { return };
    assert!(checks(r).len() >= 2, "the second tap did not check again:\n{}", r.lines("[Cmd]").join("\n"));
    let second = checks(r)[1];
    assert!(second.contains("method=hbs"), "Banking House's default kit carries a heartbeat sensor: {second}");
    let open_clear = r.lines("[SmartTarget] smart command: Open and clear");
    assert!(open_clear.is_empty(), "a tap sent Open & Clear: {open_clear:?}");
}

#[test]
fn the_check_method_is_snake_then_heartbeat_then_a_crack_and_never_on_a_locked_door() {
    let Some(r) = run() else { return };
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
    &[("F6", "CmdFaceDoor_EX"), ("F8", "CmdTrapPlace_EX"), ("F9", "CmdTrapCheck_EX"), ("NumPad7", "CmdTeamProbe_EX"), ("F11", "CmdTrapDefuse_EX")];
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
