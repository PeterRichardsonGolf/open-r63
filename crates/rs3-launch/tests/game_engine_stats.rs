//! The engine's own stats on the real game: Training > Basics with `RS3_STATS` on. Game-gated.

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
fn engine_stats_read_in_training() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/engine_stats");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(1320);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    cfg.engine_stats = true;
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");

    let events = std::fs::read_to_string(dir.join("events.jsonl")).unwrap();
    assert!(!events.lines().any(|l| l.contains(r#""kind":"warn""#)), "no layout mismatch:\n{events}");
    let lines: Vec<serde_json::Value> = std::fs::read_to_string(dir.join("stats.jsonl"))
        .expect("stats.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(lines.len() >= 5, "about one line a second: {}", lines.len());
    let last = lines.last().unwrap();
    eprintln!("last second: {last}");
    // Our time-stamp counter counts nanoseconds, and the game measured it so.
    let spc = last["seconds_per_cycle"].as_f64().expect("seconds_per_cycle");
    assert!((spc - 1e-9).abs() < 0.05e-9, "GSecondsPerCycle {spc}");
    let mean = last["mean"].as_object().expect("mean");
    let ms = |k: &str| mean.get(k).and_then(|v| v.as_f64()).unwrap_or_else(|| panic!("{k} in {mean:?}"));
    // In the mission: script and actor ticks cost time, and the frame holds them.
    let (frame, script, actor) = (ms("Frame Frame"), ms("Game Script"), ms("Game Actor"));
    assert!(script > 0.0 && actor > 0.0, "script {script} ms, actor {actor} ms");
    assert!(frame >= script && frame < 2000.0, "frame {frame} ms, script {script} ms");
    let times: Vec<&str> = last["ms"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(times.contains(&"Game Script") && times.contains(&"Frame Frame"), "{times:?}");
    assert!(!times.contains(&"BSP Triangles"), "a count is not a time");
    // The stats are per frame: cleared each frame, never accumulating over the run.
    for l in &lines {
        let actor_max = l["max"]["Game Actor"].as_f64().unwrap_or(0.0);
        assert!(actor_max < 2000.0, "Game Actor max {actor_max} ms: not cleared per frame? {l}");
    }

    let live: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    assert!(live["stats"]["mean"]["Game Script"].as_f64().is_some(), "live.json stats: {}", live["stats"]);
}
