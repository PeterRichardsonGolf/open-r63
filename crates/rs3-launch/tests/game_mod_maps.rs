//! Feature-matrix rows that load a mod's content (native execution step 2 runs each in both
//! modes): Oil Refinery in SupplyDrop, and an Iron Wrath map, with the launch profile's layers.
//! Needs the game and the data folder with the Community Edition layers (`RS3_MOD_DATA_DIR`,
//! profile `RS3_MOD_PROFILE`, default `overhaul`); skipped without them.

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::script::Script;
use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The game and the profile's layers and mod keyword, or `None` (skipped, said why).
fn setup() -> Option<(PathBuf, Vec<PathBuf>, String)> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    if !game.join("system").is_dir() {
        return None;
    }
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        eprintln!("SKIPPED: RS3_MOD_DATA_DIR is not set");
        return None;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    Some((game, layers, profile.mod_keyword))
}

/// Runs `script` in the profile's mod and returns the game log.
fn run(game: &Path, tag: &str, layers: Vec<PathBuf>, start_mod: String, script: &str) -> String {
    let base = root().join(".run/tests").join(tag);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(script).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = Some(start_mod);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    String::from_utf8_lossy(&std::fs::read(base.join("overlay/system/RavenShield.log")).unwrap()).into_owned()
}

#[test]
fn oil_refinery_loads_in_the_profile_mod() {
    let Some((game, layers, keyword)) = setup() else { return };
    let log = run(
        &game,
        "mod-maps-oil",
        layers,
        keyword.clone(),
        "10 map Oil_Refinery plan Oil Refinery/Terrorist Hunt/OIL_TERRORIST_ACTION.pln\n1500 quit\n",
    );
    assert_eq!(keyword, "SupplyDrop", "the overhaul profile runs SupplyDrop");
    let level = log.find("Level is Level Oil_Refinery.MyLevel").expect("Oil Refinery loaded");
    let started = log[level..].find("R6Console CreateInGameMenus").expect("and the mission started");
    assert!(!log[level + started..].contains("CreateTeamMember"), "every operative spawned");
}

#[test]
fn an_iron_wrath_map_loads() {
    let Some((game, layers, keyword)) = setup() else { return };
    assert!(
        layers.iter().any(|l| l.file_name().is_some_and(|n| n == "ironwrath")),
        "the profile has the Iron Wrath layer: {layers:?}"
    );
    let log = run(&game, "mod-maps-iw", layers, keyword, "10 map ColdThunder game hunt\n1500 quit\n");
    let level = log.find("Level is Level ColdThunder.MyLevel").expect("Cold Thunder (Iron Wrath) loaded");
    assert!(log[level..].contains("R6Console CreateInGameMenus"), "and the mission started");
}
