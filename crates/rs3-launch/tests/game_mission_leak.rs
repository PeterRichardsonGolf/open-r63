//! A mission leaves nothing of its map behind: several missions back to back in one process,
//! each left through the menus' own path, and after every level change the guest's object
//! table holds the running map and the menus' `Entry` and nothing else. Needs the game; the
//! run with the Community Edition's mods also needs a data folder with its layers and a launch
//! profile (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`) and is skipped
//! without it. See `crates/rs3-launch/src/interactions.rs` for what the mods leave behind.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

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

/// The run's `objects` events: (frame, reason, levels, objects).
fn census(session: &Path) -> Vec<(u64, String, Vec<String>, u64)> {
    std::fs::read_to_string(session.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["kind"] == "objects")
        .map(|v| {
            (
                v["frame"].as_u64().unwrap_or(0),
                v["reason"].as_str().unwrap_or("").to_owned(),
                v["levels"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                v["objects"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

fn run(game: &Path, tag: &str, chain: &str, layers: Vec<PathBuf>, start_mod: Option<String>) -> PathBuf {
    let base = root().join(".run/tests").join(tag);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(chain).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = start_mod;
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 100);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}\nrecent: {:x?}", out.exit, out.recent_blocks);
    out.session.expect("a session folder")
}

/// After each level change settles, the table holds `Entry` and the running map only.
fn assert_no_map_left_behind(session: &Path) {
    let events = census(session);
    let settled: Vec<_> = events.iter().filter(|e| e.1 == "level_change").collect();
    assert!(settled.len() >= 3, "a census after the level changes: {events:?}");
    for (frame, _, levels, _) in &settled {
        assert!(levels.len() <= 2, "frame {frame}: maps left in memory: {levels:?}");
    }
    // The same maps again, a mission later: no more objects than the first time round.
    let (first, last) = (settled[1].3, settled[settled.len() - 1].3);
    assert!(last * 100 <= first * 115, "objects grew from {first} to {last} over the missions");
}

#[test]
fn vanilla_missions_leave_no_map_behind() {
    let Some(game) = game_dir() else { return };
    let session = run(&game, "mission-chain-vanilla", include_str!("scripts/mission_chain.txt"), Vec::new(), Some("RavenShield".into()));
    assert_no_map_left_behind(&session);
}

#[test]
fn the_overhaul_profile_leaves_no_map_behind() {
    let Some(game) = game_dir() else { return };
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("skipping: RS3_MOD_DATA_DIR is not set");
        return;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let session = run(&game, "mission-chain-mods", include_str!("scripts/mission_chain.txt"), layers, Some(profile.mod_keyword.clone()));
    assert_no_map_left_behind(&session);
}
