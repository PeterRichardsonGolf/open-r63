//! Dynamic Ops' Compliance from the cascade. DynamicHUD takes no key under a menu, so the Comply order waits until the cascade is
//! down, then presses the key Dynamic Ops' settings bind to Compliance once into it; with no key, or with the
//! Compliance rule off, the row greys. A test interaction stands in for DynamicHUD and for its settings
//! (`ComplyHudClass=SmartTargetComplyProbe`, `ComplySettingsClass=SmartTarget.SmartTargetComplyProbe`). Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F9", "CmdComplyProbe_EX"), ("NumPad6", "CmdComplyNow_EX"), ("F7", "SmartTeamRose"), ("F11", "CmdFaceTerrorist_EX")];
const INI: &str = "[SmartTarget.SmartTargetCA]\r\nComplyHudClass=SmartTargetComplyProbe\r\nComplySettingsClass=SmartTarget.SmartTargetComplyProbe\r\n";

fn run_of(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    run_ini(cell, name, script, INI)
}

fn run_ini(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, ini: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_comply", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_full_ini(name, script, false, (640, 480), BINDS, None, Some(ini)))
    })
    .as_ref()
}

/// The stand-in is also Dynamic Ops' settings (`ComplySettingsClass`): its `ComplianceKey` and `bRuleOn`.
fn settings_ini(key: &str, rule: bool) -> String {
    format!(
        "[SmartTarget.SmartTargetCA]\r\nComplyHudClass=SmartTargetComplyProbe\r\nComplySettingsClass=SmartTarget.SmartTargetComplyProbe\r\n\
         [SmartTarget.SmartTargetComplyProbe]\r\nComplianceKey={key}\r\nbRuleOn={rule}\r\n"
    )
}

fn comply_lines(r: &common::Run) -> String {
    r.log.lines().filter(|l| l.contains("[Cmd]") || l.contains("[ComplyTest]")).collect::<Vec<_>>().join("\n")
}

/// Fix pass 2, M2: the Comply row presses the key the profile binds to Dynamic Ops' Compliance (K here), not a
/// fixed V.
#[test]
fn comply_presses_the_profiles_compliance_key() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    static INI_K: OnceLock<String> = OnceLock::new();
    let Some(r) = run_ini(&RUN, "comply-key", include_str!("scripts/comply.txt"), INI_K.get_or_init(|| settings_ini("IK_K", true))) else { return };
    let all = comply_lines(r);
    assert_eq!(all.matches("[ComplyTest] key=K action=press menu=False").count(), 1, "{all}");
    assert!(!all.contains("[ComplyTest] key=V action=press"), "V was pressed: {all}");
    assert!(all.contains("order=Comply sent=True"), "{all}");
}

fn greyed(r: &common::Run, why: &str) {
    let all = comply_lines(r);
    assert!(all.contains("list open ctx=terrorist") && all.contains(&format!("list grey line=2 reason={why}")), "{all}");
    assert!(!all.contains("action=press") && !all.contains("order=Comply"), "Comply went out: {all}");
}

/// Fix pass 2, M2: with no key bound to Compliance the row is greyed with the reason and never fires.
#[test]
fn comply_with_no_key_bound_is_greyed() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    static INI_NONE: OnceLock<String> = OnceLock::new();
    let Some(r) = run_ini(&RUN, "comply-nokey", include_str!("scripts/comply_grey.txt"), INI_NONE.get_or_init(|| settings_ini("IK_None", true))) else { return };
    greyed(r, "No key bound to Compliance");
}

/// Fix pass 2, M2: with Dynamic Ops' Compliance rule off the row is greyed with the reason and never fires.
#[test]
fn comply_with_the_rule_off_is_greyed() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    static INI_OFF: OnceLock<String> = OnceLock::new();
    let Some(r) = run_ini(&RUN, "comply-off", include_str!("scripts/comply_grey.txt"), INI_OFF.get_or_init(|| settings_ini("IK_V", false))) else { return };
    greyed(r, "Compliance rule off");
}

#[test]
fn comply_waits_for_the_menu_to_close_then_presses_once() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "comply", include_str!("scripts/comply.txt")) else { return };
    let lines: Vec<&str> = r.log.lines().filter(|l| l.contains("[Cmd]") || l.contains("[ComplyTest]")).collect();
    let all = lines.join("\n");
    let close = lines.iter().position(|l| l.contains("list close escape")).unwrap_or_else(|| panic!("{all}"));
    let press: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains("[ComplyTest] key=V action=press")).map(|(i, _)| i).collect();
    assert_eq!(press.len(), 1, "{all}");
    assert!(press[0] > close && lines[press[0]].contains("menu=False"), "{all}");
    assert_eq!(lines.iter().filter(|l| l.contains("[ComplyTest] key=V action=release")).count(), 1, "{all}");
    assert!(all.contains("order=Comply sent=True"), "{all}");
}

#[test]
fn comply_without_a_hud_is_refused() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run_of(&RUN, "comply-none", include_str!("scripts/comply_none.txt")) else { return };
    assert!(r.log.contains("[Cmd] refused: no Dynamic Ops HUD"), "{}", r.lines("[Cmd]").join("\n"));
    assert!(r.lines("[ComplyTest] key=").is_empty());
}
