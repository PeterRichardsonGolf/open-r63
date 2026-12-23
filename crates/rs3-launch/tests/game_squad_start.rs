//! A squad of 12 with no waypoints starts on a custom map with about 7,400 live actors. A man who
//! does not fit yet is made and destroyed again, and the scripts walk all actors each time: over
//! 1.60's limit of 1,000,000 script jumps in one tick, which ended the game (`runaway`).
//! Needs the game, the Community Edition layers and the map `DisgruntledCustomers2012`
//! (`RS3_MOD_DATA_DIR`, profile `RS3_MOD_PROFILE`, default `overhaul`); skipped without them.

mod common;

use std::path::{Path, PathBuf};

use rs3_launch::modprofile::ModProfile;
use rs3_launch::{Backend, PlayConfig, PlayOutcome, RendererKind, Script, play, runaway};
use rs3_plan::{Operative, Plan, Team};

const MAP: &str = "DisgruntledCustomers2012";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The game, the profile's layers and its mod keyword, or `None` (skipped, said why).
fn setup() -> Option<(PathBuf, Vec<PathBuf>, String)> {
    let skipped = |why: &str| common::skipped("game_squad_start", why);
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        skipped("RS3_SKIP_GAME_TESTS=1");
        return None;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    if !game.join("system").is_dir() {
        skipped("no game folder (RS3_GAME_DIR)");
        return None;
    }
    let Some(data) = std::env::var_os("RS3_MOD_DATA_DIR").map(PathBuf::from) else {
        skipped("RS3_MOD_DATA_DIR is not set");
        return None;
    };
    let name = std::env::var("RS3_MOD_PROFILE").unwrap_or_else(|_| "overhaul".into());
    let profile = ModProfile::load(&data, &name).expect("the launch profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    if !layers.iter().any(|l| has_map(l)) {
        skipped(&format!("no layer has the map {MAP}"));
        return None;
    }
    Some((game, layers, profile.mod_keyword))
}

fn has_map(layer: &Path) -> bool {
    ["maps", "Maps"]
        .iter()
        .any(|d| layer.join(d).join(format!("{MAP}.rsm")).is_file())
}

/// Three teams of four at the first insertion point, with no waypoints.
fn plan() -> Plan {
    let man = |id: i32| Operative {
        id,
        armor: "R6Characters.R6RainbowMediumBlue".into(),
        weapons: [
            "R63rdWeapons.NormalSubP90".into(),
            "R63rdWeapons.NormalPistolUSP".into(),
        ],
        bullets: [
            "R6Weapons.Ammo57x28mmNormalFMJ".into(),
            "R6Weapons.Ammo40calAutoNormalFMJ".into(),
        ],
        weapon_gadgets: Default::default(),
        gadgets: [
            "R6Weapons.R6FlashBangGadget".into(),
            "R6Weapons.R6FragGrenadeGadget".into(),
        ],
        speciality: "ID_ASSAULT".into(),
    };
    let teams = (0..3)
        .map(|t| Team {
            operatives: (0..4).map(|k| man(4 * t + k)).collect(),
            start_point: 0,
            current_node: -1,
            waypoints: Vec::new(),
        })
        .collect();
    Plan {
        version: 7,
        map: MAP.into(),
        game_type: "Terrorist Hunt".into(),
        current_team: 0,
        teams,
    }
}

/// Plays the start under `.run/tests/<name>` with `RS3_RUNAWAY_LIMIT` as `limit` says.
fn start(
    name: &str,
    limit: Option<&str>,
    (game, layers, keyword): (PathBuf, Vec<PathBuf>, String),
) -> (PathBuf, PlayOutcome) {
    // SAFETY: this file has one test, and it runs one game after the other.
    unsafe {
        match limit {
            Some(v) => std::env::set_var("RS3_RUNAWAY_LIMIT", v),
            None => std::env::remove_var("RS3_RUNAWAY_LIMIT"),
        }
    }
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let file = base.join("twelve.pln");
    std::fs::write(&file, plan().to_bytes().unwrap()).unwrap();
    let file = file.canonicalize().unwrap();
    let script = Script::parse(&format!(
        "10 map {MAP} game hunt plan {}\n400 quit\n",
        file.display()
    ))
    .unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.layers = layers;
    cfg.start_mod = Some(keyword);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let out = play(cfg);
    (base, out)
}

/// With 1.60's limit first: the start must need more jumps than that, or the second run shows nothing.
#[test]
fn twelve_men_without_waypoints_start_on_a_big_map() {
    let Some(what) = setup() else {
        return;
    };
    let (_, stock) = start("squad-start-stock", Some("0"), what.clone());
    let e = stock.exit.expect_err("1.60's limit stops it").to_string();
    assert!(
        e.contains("Runaway loop detected (over 1000000 iterations)"),
        "{e}"
    );
    let (base, out) = start("squad-start", None, what);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let log = std::fs::read(base.join("overlay/system/RavenShield.log")).unwrap();
    let log = String::from_utf8_lossy(&log);
    let level = log
        .find(&format!("Level is Level {MAP}.MyLevel"))
        .expect("the map loaded");
    assert!(
        log[level..].contains("R6Console CreateInGameMenus"),
        "and the mission started"
    );
    let session = out.session.expect("a session");
    let live = std::fs::read(session.join("live.json")).unwrap();
    let live: serde_json::Value = serde_json::from_slice(&live).unwrap();
    assert_eq!(live["runaway_limit"], runaway::LIMIT);
    let events = std::fs::read_to_string(session.join("events.jsonl")).unwrap();
    let men = events
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["kind"] == "pawns")
        .filter_map(|e| e["rainbow"]["total"].as_u64())
        .max();
    assert_eq!(men, Some(12), "every man of the plan is in the level");
}
