//! Twi's Tango AI must reach the terrorists: with the overhaul profile's layers, a terrorist-hunt
//! mission (Embassy) gives every terrorist `UpgradeTangoAI`, not `R6TerroristAI`.
//!
//! `TangoAIMod` writes `R6Terrorist.default.ControllerClass`, but the terrorist pawn classes had
//! loaded at boot with their own copy; see `class_default_fix` and `docs/re/tango-load.md`.
//! Needs the game and a data folder with the Community Edition layers, the launch profile
//! (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`) and the overlay's saved
//! plan `(Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln`; skipped without them.

use std::path::PathBuf;

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn terrorists_get_tangos_controller_under_the_overhaul_layers() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let Ok(profile) = ModProfile::load(&data, &name) else {
        eprintln!("skipping: no launch profile {name}");
        return;
    };
    let Ok(layers) = profile.resolve_layers(&data) else {
        eprintln!("skipping: the profile's layers are missing");
        return;
    };
    let plan = profile.overlay_dir(&data).join("Save/Plan/(Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln");
    if !layers.iter().any(|l| l.join("system/TangoAI.ini").is_file() || l.join("System/TangoAI.ini").is_file()) || !plan.is_file() {
        eprintln!("skipping: no TangoAI layer or no saved Embassy plan");
        return;
    }
    let base = root().join(".run/tests/tango");
    let _ = std::fs::remove_dir_all(&base);
    // The profile's own overlay (with the saved plan) is copied, so the test never writes to it.
    let overlay = base.join("overlay");
    copy_dir(&profile.overlay_dir(&data), &overlay);
    let script = Script::parse("0 map Embassy plan (Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln\n").unwrap();
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.layers = layers;
    cfg.start_mod = Some(profile.mod_keyword.clone());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(900);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    cfg.watch = Some("R6TerroristAI.Pawn;R6Terrorist.ControllerClass".into());
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let events: Vec<serde_json::Value> = std::fs::read_to_string(out.session.expect("a session").join("events.jsonl"))
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let watched = |class: &str, prop: &str| {
        events.iter().filter(|e| e["kind"] == "watch" && e["class"] == class && e["prop"] == prop).count()
    };
    let pawn_controllers = |value: &str| {
        events
            .iter()
            .filter(|e| e["kind"] == "watch" && e["prop"] == "ControllerClass" && e["value"] == value)
            .count()
    };
    assert!(watched("UpgradeTangoAI", "Pawn") > 0, "no terrorist has an UpgradeTangoAI controller");
    assert_eq!(watched("R6TerroristAI", "Pawn"), 0, "a terrorist got the vanilla controller");
    assert!(pawn_controllers("UpgradeTangoAI") > 0);
    assert_eq!(pawn_controllers("R6TerroristAI"), 0, "a terrorist pawn still defaults to R6TerroristAI");
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else if !src.extension().is_some_and(|x| x.eq_ignore_ascii_case("bmp") || x.eq_ignore_ascii_case("log")) {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}
