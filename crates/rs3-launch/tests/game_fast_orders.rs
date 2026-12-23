//! Fast orders: a Fast order is fast from the moment it is given until it really
//! ends. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and `RS3_OVERHAUL_DATA` (a player data folder
//! whose `overhaul` profile has the Community Edition layers, Supply Drop with Elite Counter-Terror and the ect-fix layer).

mod common;

use std::path::PathBuf;
use std::sync::OnceLock;

/// The overhaul profile's layers with the ect-fix layer replaced by a copy whose ECTFix.ini turns `bSelfTest` on.
fn selftest_layers() -> Option<(Vec<PathBuf>, String)> {
    ini_layers("rs3-fast-selftest-ect-fix", &[("bSelfTest=False", "bSelfTest=True")])
}

/// The overhaul profile's layers with the ect-fix layer replaced by a copy (in the temp folder `name`) whose ECTFix.ini
/// has each `(from, to)` replacement made.
fn ini_layers(name: &str, edits: &[(&str, &str)]) -> Option<(Vec<PathBuf>, String)> {
    let (mut layers, kw) = common::overhaul_layers()?;
    let at = layers.iter().position(|l| l.ends_with("ect-fix"))?;
    let copy = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(copy.join("system")).ok()?;
    for f in std::fs::read_dir(layers[at].join("system")).ok()? {
        let f = f.ok()?;
        std::fs::copy(f.path(), copy.join("system").join(f.file_name())).ok()?;
    }
    std::fs::copy(layers[at].join("rs3-ect-fix.txt"), copy.join("rs3-ect-fix.txt")).ok()?;
    let ini = std::fs::read_to_string(copy.join("system/ECTFix.ini")).ok()?;
    let ini = edits.iter().fold(ini, |t, (a, b)| t.replace(a, b));
    std::fs::write(copy.join("system/ECTFix.ini"), ini).ok()?;
    layers[at] = copy;
    Some((layers, kw))
}

fn selftest() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_fast_orders selftest", &why);
            return None;
        }
        let Some((layers, kw)) = selftest_layers() else {
            common::skipped("game_fast_orders selftest", "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        Some(common::run_mod("fast-selftest", &common::shifted(include_str!("scripts/fast_idle.txt"), 1500), &[], layers, &kw))
    })
    .as_ref()
}

/// The decision table of the movement-setter override (which paces go up, which exemption wins).
#[test]
fn the_pace_decision_table_holds() {
    let Some(r) = selftest() else { return };
    let l = r.lines("[ECTFix] selftest fast-pace-table:");
    assert_eq!(l.len(), 1, "no fast-pace-table self test line:\n{}", r.lines("[ECTFix]").join("\n"));
    assert!(l[0].ends_with("PASS"), "{}", l[0]);
}

const LIST_BINDS: &[(&str, &str)] = &[("F7", "SmartTeamRose"), ("V", "CmdBreachProbe_EX")];

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn fnum(line: &str, key: &str) -> f32 {
    field(line, key).and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no {key} in {line}"))
}

/// An ECT run of `script` (frames from 1000 shifted for the modded load) with the list's binds.
fn ect_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        Some(common::run_mod(name, &common::shifted(script, 1500), LIST_BINDS, layers, &kw))
    })
    .as_ref()
}

/// A Fast Team Move To from the list; a second Fast move while the team is on its way
/// replaces the first token (`why=new_order`, and the old generation is gone); the second token ends because the order
/// is over, after the lead ran at least 90% of his moving samples.
#[test]
fn fast_move_runs_to_the_end_and_a_new_order_replaces_the_token() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect_run(&RUN, "fast-move", include_str!("scripts/fast_move.txt")) else { return };
    let fast = r.lines("[Fast]").join("\n");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 2, "{fast}");
    assert!(tok.iter().all(|l| l.contains("route=move") && l.contains("state=active")), "{fast}");
    let end = r.lines("[Fast] end ");
    assert_eq!(end.len(), 2, "both tokens end:\n{fast}\n{}", r.lines("[Cmd]").join("\n"));
    assert!(end[0].contains("gen=1") && end[0].contains("why=new_order"), "{fast}");
    assert!(end[1].contains("gen=2") && end[1].contains("why=finish"), "{fast}");
    assert!(fnum(end[1], "lead_moving") >= 10.0, "no movement to measure: {}", end[1]);
    assert!(fnum(end[1], "run_share") >= 0.90, "the move was not run: {}", end[1]);
    assert!(fnum(end[1], "promoted") > 0.0, "{}", end[1]);
}

const BREACH_BINDS: &[(&str, &str)] = &[("F2", "CmdBreachSetup_EX"), ("J", "CmdKitCharge_EX"), ("F7", "SmartTeamRose"), ("Y", "GoCodeZulu")];
// Shift is the Run key, as players do (the stock profile binds Run to the right mouse button).
const TAP_BINDS: &[(&str, &str)] = &[("F4", "SmartAim"), ("F5", "SmartCommand"), ("F6", "CmdFaceDoor_EX"), ("Shift", "Run"), ("F2", "CmdBreachSetup_EX"), ("B", "CmdPlayerAside_EX")];

fn ect_run_binds(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, binds: &'static [(&'static str, &'static str)]) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        Some(common::run_mod(name, &common::shifted(script, 1500), binds, layers, &kw))
    })
    .as_ref()
}

/// [`ect_run_binds`] with the patch's `bFastLog` on: every movement call made under a token is in the game log.
fn ect_run_logged(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, binds: &'static [(&'static str, &'static str)]) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, kw)) = ini_layers("rs3-fast-logged-ect-fix", &[("[ECTFix.ECTFixAI]", "[ECTFix.ECTFixAI]\r\nbFastLog=True")]) else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set");
            return None;
        };
        common::fixed_fps(12);
        Some(common::run_mod(name, &common::shifted(script, 1500), binds, layers, &kw))
    })
    .as_ref()
}

/// A Fast Breach Charge & Clear fired by a left click. The token
/// lives through the approach, the stack, the charge and the entry: it ends when the runner is done (and the stock Clear
/// after it), `why=finish`, with the lead running at least 85% of his moving samples.
#[test]
fn fast_breach_by_left_click_runs_through_the_entry() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect_run_binds(&RUN, "fast-breach-click", include_str!("scripts/fast_breach_click.txt"), BREACH_BINDS) else { return };
    let fast = r.lines("[Fast]").join("\n");
    let cmd = r.lines("[Cmd] list fire").join("\n");
    assert!(cmd.contains("line=5.2 label=Breach Charge & Clear") && cmd.contains("fast=True"), "the click did not fire a Fast line 5.2:\n{cmd}");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 1, "{fast}");
    assert!(tok[0].contains("route=breach"), "{fast}");
    let end = r.lines("[Fast] end ");
    assert_eq!(end.len(), 1, "the token did not end:\n{fast}");
    assert!(end[0].contains("why=finish"), "{}", end[0]);
    assert!(!r.lines("[Breach] outcome").is_empty(), "no breach outcome:\n{}", r.lines("[Breach]").join("\n"));
    assert!(fnum(end[0], "lead_moving") >= 10.0, "{}", end[0]);
    assert!(fnum(end[0], "run_share") >= 0.85, "the order was not fast to its end: {}", end[0]);
    // R11: the carrier walks his placement legs (exempt) but stays the lead: the lead is picked by all moving samples.
    let order = r.lines("[Breach] order ");
    let carrier = order.first().and_then(|l| l.split(" carrier=").nth(1)).and_then(|v| v.split(' ').next()).unwrap_or_else(|| panic!("no breach order line"));
    assert!(end[0].contains(&format!(" lead={carrier} ")), "the carrier {carrier} is not the lead: {}", end[0]);
    // The carrier sets the charge by the stock placement, not by the runner's stall fallback (fallback=1 after 10 s).
    let place = r.lines("[Breach] place ");
    assert!(place.iter().any(|l| l.contains("fallback=0")) && r.lines("[Breach] stall ").iter().all(|l| !l.contains("what=place")), "the placement stalled:\n{}", r.lines("[Breach]").join("\n"));
}

/// Queued on Zulu the Fast token waits in `pending` (no expiry) until the go code, then the order
/// runs Fast.
#[test]
fn a_zulu_queued_fast_breach_waits_pending_then_runs_fast() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect_run_binds(&RUN, "fast-zulu", include_str!("scripts/fast_zulu.txt"), BREACH_BINDS) else { return };
    let all = r.lines("[Fast]").join("\n");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 1, "{all}");
    assert!(tok[0].contains("route=breach") && tok[0].contains("state=pending"), "{all}");
    let at = |needle: &str| r.log.find(needle).unwrap_or_else(|| panic!("no `{needle}`:\n{all}"));
    let go = at("[Fast] go ");
    assert!(at("[Fast] token ") < go && go < at("[Fast] end "), "the token ended before the go code:\n{all}");
    assert!(at("[Breach] zulu_wait") < go, "{all}");
    let end = r.lines("[Fast] end ")[0];
    assert!(end.contains("why=finish"), "{end}");
    assert!(fnum(end, "promoted") > 0.0, "{end}");
}

/// The tap. F5 with Shift (bound to Run) held on a door is a Fast Stack & Check for Traps (token `route=tap`);
/// the second tap without Shift is Ease Open & Clear and makes no token.
#[test]
fn the_tap_with_shift_is_fast_and_without_shift_is_not() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect_run_binds(&RUN, "fast-tap", include_str!("scripts/fast_tap.txt"), TAP_BINDS) else { return };
    let all = r.lines("[Fast]").join("\n");
    assert_eq!(r.lines("[Cmd] trap_check ").len(), 1, "the first tap:\n{}", r.lines("[Cmd]").join("\n"));
    assert!(r.lines("[Breach] order ").iter().any(|l| l.contains("method=EaseClear")), "the second tap:\n{}", r.lines("[Breach]").join("\n"));
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 1, "only the tap with Shift makes a token:\n{all}");
    assert!(tok[0].contains("route=tap"), "{all}");
    let end = r.lines("[Fast] end ");
    assert_eq!(end.len(), 1, "{all}");
    assert!(end[0].contains("why=finish"), "{all}");
    assert!(fnum(end[0], "run_share") >= 0.85, "{}", end[0]);
}

/// The tap script with Shift held for the second tap too.
fn both_taps_fast() -> String {
    let script = include_str!("scripts/fast_tap.txt").replace("\r\n", "\n");
    let shifted = script.replace("2306 key 0x74 down\n2309 key 0x74 up\n", "2305 key 0x10 down\n2306 key 0x74 down\n2309 key 0x74 up\n2311 key 0x10 up\n");
    assert_ne!(shifted, script, "the second tap is not where it was");
    shifted
}

/// A checkout with converted line endings plays the same script.
#[test]
fn the_fast_tap_script_holds_shift_with_any_line_endings() {
    assert_eq!(both_taps_fast().matches("key 0x10 down").count(), 2);
}

fn second_tap_is_fast(r: &common::Run) {
    let all = r.lines("[Fast]").join("\n");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 2, "{all}\n{}", r.lines("[Breach]").join("\n"));
    assert!(tok[0].contains("route=tap") && tok[1].contains("route=breach"), "{all}");
    let end = r.lines("[Fast] end ");
    assert!(end.len() == 2 && end[1].contains("why=finish"), "{all}");
    assert!(r.lines("[Breach] outcome ").iter().any(|l| l.contains("method=EaseClear") && l.contains("outcome=entered")), "{}", r.lines("[Breach]").join("\n"));
}

/// Shift held on the second tap: Ease Open & Clear is Fast too, a breach token that lasts until the team is in.
#[test]
fn the_second_tap_with_shift_is_fast_too() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    // The player beside the door, not in front of it.
    let script = both_taps_fast().replace("key 0x75 ", "key 0x71 ");
    let Some(r) = ect_run_binds(&RUN, "fast-tap-twice", &script, TAP_BINDS) else { return };
    second_tap_is_fast(r);
}

/// The same with the player in front of the door, on its path node: the team waits, still Fast, until he steps aside.
#[test]
fn the_second_fast_tap_waits_for_the_player_to_leave_the_doorway() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let script = both_taps_fast().replace("2700 quit", "2366 key 0x42 down   # B: the player steps aside\n2369 key 0x42 up\n2760 quit");
    let Some(r) = ect_run_binds(&RUN, "fast-tap-doorway", &script, TAP_BINDS) else { return };
    assert!(r.lines("[Breach] doorway ").iter().any(|l| l.contains(" deg=0 ")), "{}", r.lines("[Breach]").join("\n"));
    assert_eq!(r.lines("[Breach] doorway_free ").len(), 1, "{}", r.lines("[Breach]").join("\n"));
    second_tap_is_fast(r);
}

/// A Fast Stack Up from the list: the team runs to the stack point; the token ends when it has
/// stacked and holds.
#[test]
fn fast_stack_up_runs_to_the_stack() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = ect_run_logged(&RUN, "fast-stack", include_str!("scripts/fast_stack.txt"), BREACH_BINDS) else { return };
    let all = r.lines("[Fast]").join("\n");
    let tok = r.lines("[Fast] token ");
    assert_eq!(tok.len(), 1, "{all}");
    assert!(tok[0].contains("route=door"), "{all}");
    let end = r.lines("[Fast] end ");
    assert_eq!(end.len(), 1, "the token did not end:\n{all}");
    assert!(end[0].contains("why=finish"), "{all}");
    assert!(fnum(end[0], "lead_moving") >= 10.0 && fnum(end[0], "run_share") >= 0.85, "{}", end[0]);
}
