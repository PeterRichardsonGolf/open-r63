//! Host memory and stall counters in the session: Training > Basics, headless. Game-gated.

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
fn live_json_and_mem_csv_carry_the_host_counters() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/host_mem");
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
    let mem = &live["mem"];
    eprintln!("live.json mem: {mem}\nhost: {}", live["host"]);
    assert!(mem["rss_mb"].as_f64().unwrap_or(0.0) > 10.0, "the process's resident set: {mem}");
    assert!(mem["guest_heap_mb"].as_f64().unwrap_or(0.0) > 1.0, "the guest's heap: {mem}");
    assert!(live["host"]["psi"].is_object() && live["host"]["throttle"].is_object());
    let csv = std::fs::read_to_string(dir.join("mem.csv")).expect("mem.csv");
    assert!(mem["guest_heap_zeroed_mb"].as_f64().unwrap_or(0.0) > 0.0, "heap bytes zeroed: {mem}");
    let mut rows = csv.lines();
    let header = rows.next().unwrap();
    assert!(header.starts_with("t,frame,rss_mb,swap_mb,guest_heap_mb"));
    assert!(header.ends_with(",guest_heap_zeroed_mb"), "{header}");
    let last = rows.last().expect("a row per second");
    assert_eq!(last.split(',').count(), header.split(',').count(), "{last}");
}
