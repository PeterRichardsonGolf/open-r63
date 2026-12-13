//! Music through a load. A map load is one long main-thread call that never returns to the frame
//! loop, so the game's other threads (the sound engine's stream reader and mixer) used to get no
//! turn in it and the music stopped. With stall slicing (`win_api::enable_stall_slicing`) they get
//! one every ~30 ms of a stall, and the audio is mixed up to now first.
//!
//! Real time (no fixed fps: slicing needs the clock to pass inside a frame). Training > Basics
//! loads in the translator and, where the machine can run native code, natively; each run must
//! have slices in its load, `RS3_STALL_SLICE=0` none, and every run must still load the map.
//! Game-gated.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Plays Training > Basics headless; returns (slices, the map came up).
fn run(tag: &str, exec: &str, slicing: bool) -> (u64, bool) {
    // SAFETY: the one test in this binary; set before the game starts.
    unsafe {
        std::env::set_var("RS3_EXEC", exec);
        std::env::set_var("RS3_STALL_SLICE", if slicing { "1" } else { "0" });
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let base = root().join(".run/tests").join(format!("load-slices-{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(include_str!("scripts/training.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{tag}: {:?}", out.exit);
    let dir = out.session.expect("a session");
    let live: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    let log = String::from_utf8_lossy(&std::fs::read(base.join("overlay/system/RavenShield.log")).unwrap_or_default()).into_owned();
    (live["jit"]["stall_slices"].as_u64().unwrap_or(0), log.contains("Bringing Level Training_basics.MyLevel up for play"))
}

#[test]
fn a_load_gives_the_other_threads_turns_in_both_execution_modes() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    if !game.join("system").is_dir() {
        return;
    }
    let (off, loaded) = run("jit-off", "jit", false);
    assert!(loaded, "the map loads with slicing off");
    assert_eq!(off, 0, "RS3_STALL_SLICE=0 gives no slices");
    let (jit, loaded) = run("jit", "jit", true);
    assert!(loaded, "the map loads with slicing on (translator)");
    assert!(jit > 0, "the translator's load gave the other threads no turn ({jit} slices)");
    if x86_jit::native::probe().is_ok() {
        let (native, loaded) = run("native", "native", true);
        assert!(loaded, "the map loads with slicing on (native)");
        assert!(native > 0, "the native load gave the other threads no turn ({native} slices)");
        eprintln!("slices: translator {jit}, native {native}");
    } else {
        eprintln!("native execution unavailable here: only the translator was checked ({jit} slices)");
    }
}
