//! What a run reports about its end: whether the main menu came up, and whether the game asked to
//! be started again. Headless, no renderer. Game-gated; the mod pack part also needs a data folder
//! with the Community Edition 2.6 layers and its launch profile (`RS3_CE26_DATA_DIR`, profile
//! `RS3_MOD_PROFILE`, default `overhaul`) and is skipped without it.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::settings::RenderSize;
use rs3_launch::{Backend, PlayConfig, PlayOutcome, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    assert!(g.join("system").is_dir(), "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1");
    Some(g)
}

fn config(game: &Path, name: &str, script: &str) -> PlayConfig {
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(script).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 200);
    cfg.add_script(&script);
    cfg
}

fn event_seen(out: &PlayOutcome, kind: &str) -> bool {
    std::fs::read_to_string(out.session.as_ref().expect("a session").join("events.jsonl"))
        .unwrap()
        .lines()
        .any(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"] == kind)
}

#[test]
fn a_mission_run_reached_the_menu() {
    let Some(game) = game() else { return };
    let script = "10 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln\n600 quit\n";
    let out = play(config(&game, "ended-mission", script));
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    assert!(out.reached_menu);
    assert!(event_seen(&out, "reached_menu"), "and the session says so while the game still runs");
    assert!(!out.restart);
}

#[test]
fn a_run_that_fails_while_starting_did_not_reach_the_menu() {
    let Some(game) = game() else { return };
    let mut cfg = config(&game, "ended-early", "10 quit\n");
    cfg.start_mod = Some("NoSuchMod".into());
    let out = play(cfg);
    assert!(out.exit.is_err());
    assert!(!out.reached_menu && !out.restart);
    assert!(!event_seen(&out, "reached_menu"));
}

/// The engine's own command behind every "restart the game" button.
#[test]
fn the_relaunch_command_is_a_restart() {
    let Some(game) = game() else { return };
    let mut cfg = config(&game, "ended-relaunch", "120 console RELAUNCH\n");
    cfg.max_frames = Some(900);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    assert!(out.restart && out.reached_menu);
    assert!(out.frames < 900, "the game closed itself: {} frames", out.frames);
}

/// The pack's Options > Mod Options: pick another hip position, then Save & Restart. The pack's
/// menus are 640x480 in the middle of a 1920x1080 picture.
const SAVE_AND_RESTART: &str = "\
200 click 1192 555
300 click 680 662
380 click 908 535
440 click 1115 526
500 click 1161 690
";

#[test]
fn save_and_restart_in_the_packs_mod_options_is_a_restart() {
    let Some(game) = game() else { return };
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_CE26_DATA_DIR is not set");
        return;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let mut cfg = config(&game, "ended-save-and-restart", SAVE_AND_RESTART);
    cfg.backend = Backend::Headless(1920, 1080);
    cfg.settings.render_size = RenderSize::Native;
    cfg.layers = profile.resolve_layers(&data).expect("its layers");
    cfg.start_mod = Some(profile.mod_keyword);
    cfg.max_frames = Some(1200);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    assert!(out.restart, "the pack asked for a restart");
    assert!(out.reached_menu);
    assert!(out.frames < 1200, "the game closed itself: {} frames", out.frames);
}
