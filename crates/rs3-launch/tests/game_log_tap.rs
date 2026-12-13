//! The game's log, read as it is written: Training > Basics, headless. Game-gated.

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
fn the_games_log_lines_are_counted() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/log_tap");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(1320);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");
    let live: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    let log = &live["log"];
    eprintln!("live.json log: {log}");
    assert!(log["total"].as_u64().unwrap_or(0) > 0, "the game's log lines were counted: {log}");
    assert!(log["top"].is_array() && log["warnings"].is_number());
}
