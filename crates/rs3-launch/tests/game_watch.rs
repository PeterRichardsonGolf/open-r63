//! The script watcher on the real game: Training > Basics, watching a property every player
//! controller has. Game-gated.

use std::path::PathBuf;

use rs3_launch::script::Script;
use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

#[test]
fn watch_reads_a_live_property() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/watch");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    // Stop before the script's quit: the run's last `live.json` then still has the player.
    cfg.max_frames = Some(1320);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    cfg.watch = Some("PlayerController.bBehindView;R6PlayerController.NoSuchProperty".into());
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let log = String::from_utf8_lossy(&std::fs::read(base.join("overlay/system/RavenShield.log")).unwrap()).into_owned();
    assert!(log.contains("Bringing Level Training_basics.MyLevel up for play"), "the training map loaded");

    let dir = out.session.expect("a session");
    let events: Vec<serde_json::Value> = std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let kind = |e: &serde_json::Value, k: &str| e["kind"].as_str() == Some(k);
    assert!(
        !events.iter().any(|e| kind(e, "warn")),
        "no layout mismatch: {:?}",
        events.iter().filter(|e| kind(e, "warn")).collect::<Vec<_>>()
    );
    let watched: Vec<&serde_json::Value> = events.iter().filter(|e| kind(e, "watch")).collect();
    for e in &watched {
        eprintln!("{e}");
    }
    let read = watched.iter().find(|e| {
        e["prop"] == "bBehindView" && matches!(e["value"].as_str(), Some("True" | "False"))
    });
    let read = read.expect("bBehindView was read");
    assert!(
        read["class"].as_str().unwrap().ends_with("PlayerController"),
        "the object's own class: {read}"
    );
    // The level change to Training: the menu's controller goes, the mission's is found.
    let gone = watched.iter().position(|e| e["value"].is_null()).expect("the menu's controller went away");
    assert!(
        watched[gone + 1..].iter().any(|e| e["class"] == "R6PlayerController" && e["value"].is_string()),
        "the mission's controller was found after the level change"
    );
    assert!(
        events.iter().any(|e| kind(e, "watch_missing") && e["prop"] == "NoSuchProperty"),
        "an unknown property is reported"
    );
    let live: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    let values = live["watch"]["values"].as_object().expect("live.json has watch.values");
    assert!(live["watch"]["scan_ms"].as_f64().is_some(), "{}", live["watch"]);
    assert!(values.keys().any(|k| k.ends_with(".bBehindView")), "{values:?}");
}
