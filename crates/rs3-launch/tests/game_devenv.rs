//! The dev environment around a real run: sessions, telemetry, recordings. Game-gated.

mod common;

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        common::skipped("game_devenv", "RS3_SKIP_GAME_TESTS=1");
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    if !g.join("system").is_dir() {
        common::skipped("game_devenv", "no game folder (RS3_GAME_DIR)");
        return None;
    }
    Some(g)
}

fn events(dir: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn headless_play_writes_live_json_and_events() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/devenv-live");
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(300);
    cfg.data_dir = Some(base.join("data"));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");
    let live: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    assert!(live["frame"].as_u64().unwrap() > 0, "{live}");
    // Also at the end of a session.
    assert_eq!(live["keys"]["window"]["fullscreen"], "F11", "{}", live["keys"]);
    let kinds: Vec<String> = events(&dir)
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds.first().map(String::as_str), Some("start"), "{kinds:?}");
    // Which call/return chaining the run used (`RS3_CHAIN`), for tools and the dev view.
    let modes = ["off", "flat", "nest"];
    let chain = live["jit"]["chain"].as_str().unwrap_or("missing");
    assert!(modes.contains(&chain), "live.json jit.chain: {chain}");
    let start = &events(&dir)[0];
    assert_eq!(start["jit_chain"].as_str(), Some(chain), "{start}");
    assert_eq!(kinds.last().map(String::as_str), Some("exit"), "{kinds:?}");
    let modules = std::fs::read_to_string(dir.join("modules.txt")).unwrap();
    assert!(
        modules.lines().any(|l| l.ends_with(" Core.dll") || l.ends_with(" core.dll")),
        "where each DLL landed: {modules}"
    );
    // Every exit (quit, window close, Alt+F4) keeps the game's own log in the session.
    let log = std::fs::read_to_string(dir.join("game-log.txt")).expect("game-log.txt");
    assert!(log.contains("Init:"), "the game's RavenShield.log: {}", &log[..log.len().min(200)]);
}

#[test]
fn control_file_mark_during_a_run() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/devenv-mark");
    let _ = std::fs::remove_dir_all(&base);
    let data = base.join("data");
    let watcher = {
        let current = data.join("current");
        std::thread::spawn(move || {
            // Once the run is live, ask for a mark the way a script would.
            for _ in 0..6000 {
                // Windows has no link to the newest session: `current.txt` names its folder.
                let newest = match std::fs::read_to_string(current.with_extension("txt")) {
                    Ok(dir) if cfg!(windows) => PathBuf::from(dir),
                    _ => current.clone(),
                };
                if newest.join("live.json").exists() {
                    std::fs::write(newest.join("control"), "mark\n").unwrap();
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        })
    };
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    // The control file is read once a second of wall time: the run must outlast the first
    // live.json by more than that, however fast frames go (600 frames did not, under load).
    cfg.max_frames = Some(4000);
    cfg.data_dir = Some(data);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    assert!(watcher.join().unwrap(), "the run went live");
    let dir = out.session.unwrap();
    let mark = dir.join("marks/0001");
    for f in ["audio.wav", "frames.csv", "live.json", "log.txt"] {
        assert!(mark.join(f).is_file(), "{f}");
    }
    assert!(events(&dir).iter().any(|e| e["kind"] == "mark"));
}

/// Fraction of pixels that differ by more than 30 in some channel.
fn changed(a: &d3d8::Image, b: &d3d8::Image) -> f64 {
    let n = a.rgba.len() / 4;
    let c = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 30))
        .count();
    c as f64 / n as f64
}

#[test]
fn recorded_menu_run_replays() {
    let Some(game) = game() else { return };
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available() {
        return;
    }
    let base = root().join(".run/tests/devenv-replay");
    let _ = std::fs::remove_dir_all(&base);
    let script = rs3_launch::Script::parse(include_str!("scripts/multiplayer.txt")).unwrap();
    let run = |data: &str, script: &rs3_launch::Script| {
        let mut cfg = PlayConfig::new(&game, base.join(format!("{data}-overlay")));
        cfg.backend = Backend::Headless(640, 480);
        cfg.renderer = RendererKind::Wgpu;
        cfg.audio = false;
        cfg.max_frames = Some(440);
        cfg.data_dir = Some(base.join(data));
        cfg.add_script(script);
        cfg.screenshot_frames.extend([90, 400]);
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{data}: {:?}", out.exit);
        out
    };
    let first = run("record", &script);
    let rec = std::fs::read_to_string(first.session.unwrap().join("input.txt")).unwrap();
    assert!(rec.contains("# window 640x480"), "{rec}");
    let replay = rs3_launch::Script::parse(&rec).unwrap();
    assert!(replay.events.is_empty() && !replay.raw.is_empty());
    let second = run("replay", &replay);
    let shot = |o: &rs3_launch::PlayOutcome, f: u64| {
        o.screenshots.iter().find(|(n, _)| *n == f).unwrap().1.clone()
    };
    assert!(
        changed(&shot(&second, 90), &shot(&second, 400)) > 0.3,
        "the replayed click opened the multiplayer page"
    );
    assert!(second.frames <= 412, "the recorded close ended the replay ({})", second.frames);
}

#[test]
fn a_crash_keeps_the_log_tail_the_guest_never_flushed() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/devenv-logtail");
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    // The first frame at which the engine's log writer holds unwritten bytes: its 4096-byte
    // buffer is flushed only when full, so the file lags the guest by up to 4 KB.
    let held = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let h = held.clone();
    cfg.frame_probe = Some(rs3_launch::FrameProbe::new(move |_, m| {
        let pending: Vec<u8> = win_api::unflushed_writes(m)
            .into_iter()
            .filter(|(p, _)| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("RavenShield.log")))
            .flat_map(|(_, b)| b)
            .collect();
        if !pending.is_empty() {
            *h.lock().unwrap() = pending;
            panic!("injected crash");
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_err(), "{:?}", out.exit);
    let held = held.lock().unwrap().clone();
    assert!(!held.is_empty(), "the log writer never held bytes");
    let held = String::from_utf8_lossy(&held).into_owned();
    let last = held.lines().rev().find(|l| !l.trim().is_empty()).expect("a held line").to_owned();
    let dir = out.session.expect("a session");
    let log = std::fs::read_to_string(dir.join("game-log.txt")).unwrap();
    assert!(log.trim_end().ends_with(last.trim_end()), "game-log.txt ends: {:?}", &log[log.len().saturating_sub(300)..]);
    let crash = std::fs::read_to_string(dir.join("crash.txt")).unwrap();
    let tail = crash.split("== game log").nth(1).and_then(|s| s.split("== config").next()).unwrap();
    assert!(tail.contains(&last), "crash.txt's log tail lacks {last:?}: {tail}");
    // The overlay's own file is whole too, for anything that reads it directly.
    let file = std::fs::read_to_string(base.join("overlay/system/RavenShield.log")).unwrap();
    assert!(file.trim_end().ends_with(last.trim_end()));
}

/// A guest jump to an address nothing is mapped at (a call through a freed object's vtable) ends
/// the run with a crash bundle, not the process.
#[test]
fn a_jump_to_an_unmapped_address_leaves_a_crash_bundle() {
    const UNMAPPED: u32 = 0x0069_0074;
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/devenv-wildjump");
    let _ = std::fs::remove_dir_all(&base);
    let mut cfg = PlayConfig::new(game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.data_dir = Some(base.join("data"));
    cfg.max_frames = Some(120);
    cfg.frame_probe = Some(rs3_launch::FrameProbe::new(|frame, m| {
        if frame == 60 {
            let engine = m.module_handle(Some("engine.dll")).expect("Engine.dll");
            let tick = m.get_proc_address(engine, "?Tick@UGameEngine@@UAEXM@Z").expect("the engine's tick");
            // push UNMAPPED; ret
            let [a, b, c, d] = UNMAPPED.to_le_bytes();
            m.mem_mut().write_bytes(tick, &[0x68, a, b, c, d, 0xC3]).unwrap();
            m.forget_translations();
        }
    }));
    let out = play(cfg);
    assert!(out.exit.is_err(), "{:?}", out.exit);
    let crash = std::fs::read_to_string(out.session.expect("a session").join("crash.txt")).expect("a crash bundle");
    assert!(crash.contains("00690074"), "{crash}");
}

fn seed_of(out: &rs3_launch::PlayOutcome) -> u32 {
    let dir = out.session.as_ref().expect("a session");
    std::fs::read_to_string(dir.join("seed.txt")).expect("seed.txt").trim().parse().unwrap()
}

#[test]
fn the_engines_random_seed_is_recorded_and_a_replay_can_substitute_it() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/devenv-seed");
    let _ = std::fs::remove_dir_all(&base);
    let run = |name: &str, seed: Option<u32>| {
        let mut cfg = PlayConfig::new(&game, base.join(name).join("overlay"));
        cfg.backend = Backend::Headless(640, 480);
        cfg.renderer = RendererKind::Null;
        cfg.audio = false;
        cfg.max_frames = Some(5);
        cfg.data_dir = Some(base.join(name).join("data"));
        cfg.replay_seed = seed;
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{:?}", out.exit);
        out
    };
    // The first run's seed is its cycle counter at `UEngine::Init`, noted in the session.
    let first = seed_of(&run("a", None));
    // A replay gets that one instead of its own, and says so.
    assert_eq!(seed_of(&run("b", Some(first))), first);
    assert_eq!(seed_of(&run("c", Some(424_242))), 424_242);
}
