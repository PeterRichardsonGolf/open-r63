//! Source checks for the modern commands The LB order wheel is retired: the 8-way context wheels replace it, so no class or config refers to it.

use std::fs;
use std::path::Path;

#[test]
fn the_order_wheel_is_gone() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes");
    let mut hits = Vec::new();
    for e in fs::read_dir(&dir).expect("the smart-target classes") {
        let p = e.unwrap().path();
        let text = fs::read_to_string(&p).unwrap_or_default();
        for needle in ["SmartTargetOrderWheel", "bOrderWheel"] {
            if text.contains(needle) {
                hits.push(format!("{} mentions {needle}", p.file_name().unwrap().to_string_lossy()));
            }
        }
    }
    assert!(hits.is_empty(), "the retired order wheel is still referenced:\n{}", hits.join("\n"));
}

fn class_text(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes").join(name);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The wheel never sends a team request itself: every door order goes through one CA function
/// (`DoorStockOrder`), so the command list and the CQB entry use the same path. The go rose's
/// entries run from one static function the list calls too.
#[test]
fn the_wheel_fires_door_orders_through_the_shared_ca_path() {
    let wheel = class_text("SmartTargetCmdWheel.uc");
    assert!(!wheel.contains("TeamActionRequest"), "the wheel sends a team request of its own");
    assert!(wheel.contains("DoorOrder("), "the wheel does not use CA.DoorOrder");
    let ca = class_text("SmartTargetCA.uc");
    for f in ["function DoorStockOrder(", "function DoorOrder(", "function string DoorRefusal(", "function TeamPick(", "function R6CircumstantialActionQuery PrepareTeamQuery(", "function OrderLine("] {
        assert!(ca.contains(f), "SmartTargetCA has no `{f}`");
    }
    assert!(class_text("SmartTargetGoRose.uc").contains("static function FireGo("), "no static FireGo in the go rose");
}

/// The CQB entry (tested together with the command list) starts from the one shared
/// door order, `SmartTargetCA.DoorStockOrder`: neither the 8-way wheel nor the command list calls it on
/// its own.
#[test]
fn the_cqb_entry_starts_from_the_shared_door_order_only() {
    let ca = class_text("SmartTargetCA.uc");
    let at = ca.find("function DoorStockOrder(").expect("DoorStockOrder");
    let body = &ca[at..at + ca[at..].find("\n}\n").expect("end of DoorStockOrder")];
    assert!(body.contains("CqbStart("), "DoorStockOrder does not start the CQB entry");
    for c in ["SmartTargetCmdWheel.uc", "SmartTargetCmdList.uc"] {
        assert!(!class_text(c).contains("Cqb"), "{c} reaches the CQB entry on its own");
    }
}

/// A TEST RUN runs a test aid by name with no key binding: the launcher calls
/// `SmartTargetCA.RunAid(Name)`, which runs only a name of the commands' name table (through the
/// one command entry, `SmartTargetCmds.Run`) and answers false for any other name.
#[test]
fn a_test_aid_runs_through_run_aid_and_the_name_table() {
    let ca = class_text("SmartTargetCA.uc");
    let at = ca.find("function bool RunAid(string N)").expect("SmartTargetCA has no `function bool RunAid(string N)`");
    let body = &ca[at..at + ca[at..].find("\n}\n").expect("end of RunAid")];
    assert!(body.contains("class'SmartTargetCmds'.static.NameCount()"), "RunAid does not walk the name table");
    assert!(body.contains("class'SmartTargetCmds'.static.NameAt("), "RunAid does not read the name table");
    assert!(body.contains("class'SmartTargetCmds'.static.Run(self, N)"), "RunAid does not run the command entry");
    assert!(body.contains("return false;"), "RunAid never refuses a name");
}

/// The trap scan's default class names cover Dynamic Ops' door traps as well as Terrorism's and
/// RandomOps'.
#[test]
fn the_trap_scan_knows_dynamic_ops_traps() {
    let ca = class_text("SmartTargetCA.uc");
    let defaults: Vec<&str> = ca.lines().filter(|l| l.trim_start().starts_with("TrapClasses(")).collect();
    for c in ["TerrorismDoorTrap", "DoorTripwire", "DynamicDoorTrap", "DynamicTripwire"] {
        assert!(defaults.iter().any(|l| l.contains(&format!("\"{c}\""))), "the default TrapClasses miss {c}: {defaults:?}");
    }
}

/// Dynamic Ops' Compliance key: the mod presses the key the player's DynamicOps.ini binds (DynamicSettings'
/// ComplianceKey, which the launcher moves to V), never a fixed key. The
/// test stand-in's default is the launcher's key.
#[test]
fn the_comply_key_is_read_from_dynamic_ops_settings() {
    let ca = class_text("SmartTargetCA.uc");
    let at = ca.find("function EInputKey ComplyKey()").expect("SmartTargetCA.ComplyKey");
    let body = &ca[at..at + ca[at..].find("\n}\n").unwrap()];
    assert!(body.contains("GetPropertyText(\"ComplianceKey\")") && body.contains("ComplySettingsClass"), "ComplyKey does not read the settings:\n{body}");
    assert!(!body.contains("return IK_V;"), "ComplyKey still returns a fixed key:\n{body}");
    assert!(ca.contains("ComplySettingsClass=\"R6DynamicOps.DynamicSettings\""), "the default settings class");
    let probe = class_text("SmartTargetComplyProbe.uc");
    let want = format!("ComplianceKey=IK_{}", rs3_launch::smarttarget::COMPLY_KEY.ini_name());
    assert!(probe.contains(&want), "the stand-in's default key is not the launcher's `{want}`");
}

/// The cascade's numbering: the scripts that drive the cascade no
/// longer press the old list's paths after the menu's key (6 then 1 for Breach & Clear, 7 then 1 for Stack & Check).
#[test]
fn no_list_script_keeps_an_old_path() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts");
    for name in [
        "breach_list.txt",
        "breach_cancel.txt",
        "list_escape.txt",
        "list_fast.txt",
        "smart_cmd_list_fixes.txt",
        "smart_cmd_list_flow.txt",
        "doors_toward.txt",
        "stack_check_trap.txt",
    ] {
        let text = fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The keys pressed, in order: the menu's (' 0xDE, or F7 0x76, its old one) and the digits (0x30-0x39).
        let keys: Vec<&str> = text
            .lines()
            .filter_map(|l| l.split('#').next())
            .filter_map(|l| {
                let w: Vec<&str> = l.split_whitespace().collect();
                (w.len() >= 4 && w[1] == "key" && w[3] == "down").then(|| w[2])
            })
            .collect();
        for (i, k) in keys.iter().enumerate() {
            if !["0x76", "0xDE"].iter().any(|menu| k.eq_ignore_ascii_case(menu)) {
                continue;
            }
            let next: Vec<&str> = keys[i + 1..].iter().take(2).copied().collect();
            assert!(next != ["0x36", "0x31"], "{name}: the old 6 then 1 (Breach & Clear) after the menu's key");
            assert!(next != ["0x37", "0x31"], "{name}: the old 7 then 1 (Stack & Check) after the menu's key");
        }
    }
}
