//! The script profiler on the real game: Training > Basics with `RS3_SCRIPT_PROF` on. Game-gated.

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
fn script_prof_counts_functions_in_training() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/script_prof");
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(1320);
    cfg.add_script(&script);
    cfg.data_dir = Some(base.join("data"));
    cfg.script_prof = true;
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");

    let events = std::fs::read_to_string(dir.join("events.jsonl")).unwrap();
    assert!(!events.lines().any(|l| l.contains(r#""what":"script_prof""#)), "no warning:\n{events}");
    assert!(events.contains(r#""kind":"script_prof""#), "on and off are logged:\n{events}");
    let report = std::fs::read_to_string(dir.join("script-prof.txt")).expect("script-prof.txt");
    eprintln!("{report}");
    // The mission's level (the last section) lists engine and R6 script functions with calls.
    let last = report.rsplit("\n== level ").next().unwrap();
    let functions = last.split("\nclasses").next().unwrap();
    let counted: Vec<(u64, &str)> = functions
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() == 5).then(|| Some((f[0].parse().ok()?, f[4])))?
        })
        .collect();
    assert!(
        counted.iter().any(|&(n, f)| n > 0 && (f.starts_with("Engine.Actor.") || f.starts_with("R6"))),
        "Engine.Actor or R6 functions with calls:\n{functions}"
    );
    assert!(last.contains("\nmods"), "a mod table");
    assert!(last.lines().any(|l| l.ends_with("  game")), "stock packages are the game's:\n{last}");
    // Every followed frame returned: no shadow frame was dropped without its return.
    assert!(report.contains("unwound frames 0,"), "{}", report.lines().nth(4).unwrap_or_default());

    let live: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    let s = &live["script"];
    assert!(s["calls"].as_u64().unwrap_or(0) > 0, "live.json script: {s}");
}
