//! The `rainbow_hit` event: a Rainbow pawn whose health gets worse is reported with its state.
//! Game-gated.
//!
//! Training's Room Clearing 1, the player's operative made Wounded and then Incapacitated with
//! the console's `set` (it writes every live instance). Each step must be an event naming the
//! pawn, the health before and after, its stance and position, its controller and the
//! controller's state, which also checks the state-frame layout against the real game.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn a_rainbow_made_worse_is_a_rainbow_hit_event() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    if !game.join("system").is_dir() {
        return;
    }
    let base = root().join(".run/tests/rainbow-hit");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/rainbow_hit.txt")).unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.start_mod = Some("RavenShield".into());
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");
    let events: Vec<serde_json::Value> = std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let hits: Vec<&serde_json::Value> = events.iter().filter(|e| e["kind"] == "rainbow_hit").collect();
    eprintln!("rainbow_hit events:\n{}", hits.iter().map(|h| h.to_string()).collect::<Vec<_>>().join("\n"));
    assert!(!hits.is_empty(), "no rainbow_hit; pawns events: {:?}", events.iter().filter(|e| e["kind"] == "pawns").count());
    let h = hits[0];
    assert_eq!(h["health_before"], "Healthy", "{h}");
    assert_eq!(h["health_after"], "Wounded", "{h}");
    assert!(h["pawn"].is_string() && h["class"].is_string(), "{h}");
    assert!(h["pos"].as_array().is_some_and(|p| p.len() == 3), "a position: {h}");
    assert!(h["controller"].is_string(), "a controller: {h}");
    assert!(h["state"].as_str().is_some_and(|s| !s.is_empty()), "a state name: {h}");
    assert!(h["stance"].is_string(), "{h}");
    assert!(h["team_state"].is_object(), "the team: {h}");
    assert!(hits.iter().any(|h| h["health_after"] == "Incapacitated"), "the second step: {hits:?}");
}
