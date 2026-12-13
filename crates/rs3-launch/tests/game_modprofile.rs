//! A mod profile starts in its mod and ends on the main menu, not on the Options page where
//! OpenRVS's `ForceStartMod` switches mods. Needs the game, and for the mod run a data folder
//! with the Community Edition layers and a launch profile (`RS3_MOD_DATA_DIR`, profile
//! `RS3_MOD_PROFILE`, default `overhaul`); that part is skipped without it.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    assert!(dir.is_dir(), "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1");
    Some(dir)
}

/// The run's `events.jsonl` lines of one kind.
fn events(session: &Path, kind: &str) -> Vec<serde_json::Value> {
    std::fs::read_to_string(session.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["kind"] == kind)
        .collect()
}

fn run(game: &Path, tag: &str, layers: Vec<PathBuf>, start_mod: Option<String>) -> PathBuf {
    let base = root().join(".run/tests").join(tag);
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = start_mod;
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(120);
    cfg.data_dir = Some(base.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    out.session.expect("a session folder")
}

#[test]
fn vanilla_stays_in_raven_shield_and_is_not_sent_anywhere() {
    let Some(game) = game_dir() else { return };
    let session = run(&game, "modprofile-vanilla", Vec::new(), Some("RavenShield".into()));
    let mods = events(&session, "mod");
    assert_eq!(mods.first().map(|e| e["current"].as_str()), Some(Some("RavenShield")), "{mods:?}");
    assert!(events(&session, "menu_return").is_empty());
}

#[test]
fn a_mod_profile_starts_in_its_mod_and_returns_to_the_main_menu() {
    let Some(game) = game_dir() else { return };
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let session = run(&game, "modprofile-mod", layers, Some(profile.mod_keyword.clone()));
    let mods = events(&session, "mod");
    let last = mods.last().and_then(|e| e["current"].as_str()).map(str::to_string);
    assert_eq!(last.as_deref(), Some(profile.mod_keyword.as_str()), "{mods:?}");
    assert_eq!(events(&session, "menu_return").len(), 1, "the switch ended on Options and was sent back");
}
