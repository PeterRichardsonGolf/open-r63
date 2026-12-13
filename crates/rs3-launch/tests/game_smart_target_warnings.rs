//! The smart-target roses must not make the game's own rose code warn.
//!
//! Our sessions of the 27th (before the `SmartTargetRoseBase.KeyEvent` guard of
//! 3d6cd9b was installed) logged `R6InteractionRoseDesVents.KeyEvent:0013 Accessed None` four
//! times per key event (Go, Gun, Gear, Door): the game's `m_Player.GetKey(m_ActionKey)` with
//! `m_Player` None, 5,964 of the 9,347 script warnings. The ten sessions after the guard have
//! none.
//!
//! Two runs with keys and mouse moves in planning: Training then a console `open` of a mission
//! (`scripts/smart_target_level_change.txt`), and a mission started without menus then opened
//! again (`scripts/smart_target_map_start.txt`). The log must hold no such warning. Neither run
//! reproduced the warning on a build of the pre-guard source (checked), so these guard the two
//! flows against a return and do not prove the old cause.
//!
//! Needs the game and a smart-target layer (`RS3_SMART_TARGET_LAYER`); skipped without either.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Lines of `log` that are the game's own rose code warning about a None.
fn rose_key_warnings(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains("ScriptWarning") && l.contains("R6InteractionRoseDesVents") && l.contains("Accessed None"))
        .collect()
}

#[test]
fn the_filter_matches_the_owners_warning_only() {
    let log = "ScriptWarning: SmartTargetGoRose Transient.InteractionMaster0.SmartTargetGoRose1 \
               (Function R6Engine.R6InteractionRoseDesVents.KeyEvent:0013) Accessed None\n\
               ScriptWarning: ECTMediumPawn X (Function R6Engine.R6Pawn.Landed:0112) Accessed None\n\
               Log: R6InteractionRoseDesVents opened\n";
    assert_eq!(rose_key_warnings(log).len(), 1);
}

/// Runs `script` with the smart-target layer and returns the game's log, or `None` when the
/// run is skipped.
fn run(name: &str, script: &str) -> Option<String> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let Some(layer) = std::env::var_os("RS3_SMART_TARGET_LAYER").map(PathBuf::from) else {
        eprintln!("skipping: RS3_SMART_TARGET_LAYER is not set");
        return None;
    };
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(script).unwrap();
    let overlay = base.join("overlay");
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.layers = vec![layer];
    cfg.start_mod = Some("RavenShield".into());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    Some(String::from_utf8_lossy(&std::fs::read(overlay.join("system/RavenShield.log")).unwrap()).into_owned())
}

fn assert_quiet(log: &str) {
    let warnings = rose_key_warnings(log);
    assert!(warnings.is_empty(), "{} rose warnings, first: {:?}", warnings.len(), warnings.first());
}

#[test]
fn planning_keys_after_a_level_change_do_not_warn_from_the_roses() {
    let Some(log) = run("smart-target-warnings", include_str!("scripts/smart_target_level_change.txt")) else { return };
    assert!(log.contains("R6PlanningCtrl"), "the run reached planning");
    assert_quiet(&log);
}

#[test]
fn keys_in_a_mission_started_without_menus_do_not_warn_from_the_roses() {
    let Some(log) = run("smart-target-warnings-map", include_str!("scripts/smart_target_map_start.txt")) else { return };
    assert!(log.contains("Possessed PlayerPawn: R6PlanningCtrl"), "the run reached planning");
    assert_quiet(&log);
}
