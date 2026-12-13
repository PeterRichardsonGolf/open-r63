//! Native execution, step 1 gate: with `RS3_EXEC=native` the real game boots to the main menu
//! and loads Training > Basics, running its code in 32-bit compatibility mode. Game-gated, and
//! skipped where the machine cannot run native code (the session then says why).

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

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

fn events(dir: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn native_boots_to_menu_and_loads_a_mission() {
    let Some(game) = game() else { return };
    if let Err(why) = x86_jit::native::probe() {
        eprintln!("native execution unavailable here ({why}): skipped");
        return;
    }
    // SAFETY: the only test in this binary; set before the game starts.
    unsafe { std::env::set_var("RS3_EXEC", "native") };
    let base = root().join(".run/tests/native-boot");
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
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");

    let ev = events(&dir);
    assert!(
        ev.iter().any(|e| e["kind"] == "menu_mode" && e["on"] == true),
        "the main menu was reached"
    );
    let log = std::fs::read(base.join("overlay/system/RavenShield.log")).unwrap();
    assert!(
        String::from_utf8_lossy(&log).contains("Bringing Level Training_basics.MyLevel up for play"),
        "the training map loaded"
    );

    let live: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    let exec = &live["exec"];
    assert_eq!(exec["backend"], "native", "{exec}");
    assert!(exec["crossings"].as_u64().unwrap_or(0) > 0, "{exec}");
    assert_eq!(live["jit"]["faults"]["access"], 0, "{}", live["jit"]["faults"]);
    // Ports that read or write the emulated FPU, or failed their first-use check natively, stay
    // off: the original runs natively without a crossing.
    for port in ["box_check", "sphere_check", "skin", "octree", "math"] {
        assert!(live["hle"][port].is_null(), "{port}: {}", live["hle"][port]);
    }
}
