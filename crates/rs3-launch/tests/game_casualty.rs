//! The `rainbow_death` event: a Rainbow pawn that goes down is reported with what it was doing.
//! Game-gated.
//!
//! Training's Room Clearing 1, the operative made Wounded and then Dead with the console's `set`.
//! The casualty tracker is on by default in a headless run (`RS3_CASUALTY=0` turns it off) and must
//! write one `rainbow_death` naming the victim, its controller state, the team's rules of engagement
//! and that it had been wounded, which also checks the reads against the real game's layout.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn a_rainbow_that_goes_down_is_a_rainbow_death_event() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") || std::env::var("RS3_CASUALTY").as_deref() == Ok("0") {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    if !game.join("system").is_dir() {
        return;
    }
    let base = root().join(".run/tests/casualty-death");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/casualty_death.txt")).unwrap();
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
    let deaths: Vec<&serde_json::Value> = events.iter().filter(|e| e["kind"] == "rainbow_death").collect();
    eprintln!("rainbow_death events:\n{}", deaths.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"));
    assert!(!deaths.is_empty(), "no rainbow_death; kinds: {:?}", events.iter().filter_map(|e| e["kind"].as_str()).collect::<std::collections::BTreeSet<_>>());
    let d = deaths[0];
    assert_eq!(d["outcome"], "Dead", "{d}");
    assert!(d["victim"].as_str().is_some_and(|v| v.contains("Rainbow")), "{d}");
    assert_eq!(d["wounded_before"], true, "the operative was wounded first: {d}");
    assert!(d["state"].as_str().is_some_and(|s| !s.is_empty()), "the controller's state: {d}");
    assert!(d["roe"]["mode_name"].is_string(), "the team's rules of engagement: {d}");
    assert!(d["level_time"].is_number() && d["pos"].as_array().is_some_and(|p| p.len() == 3), "{d}");
    assert!(d["controller_class"].is_string(), "{d}");
}
