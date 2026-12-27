//! The dev environment: player folder, sessions, telemetry, marks, crash bundles.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rs3_launch::devenv;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rs3-devenv-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The captured panic is the process's, and `play` empties it: one test at a time.
fn panic_slot() -> std::sync::MutexGuard<'static, ()> {
    static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SLOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let m: HashMap<String, OsString> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(v)))
        .collect();
    move |k| m.get(k).cloned()
}

#[test]
fn data_dir_prefers_rs3_data_dir_then_xdg_then_home() {
    let all = [("RS3_DATA_DIR", "/d"), ("XDG_DATA_HOME", "/x"), ("HOME", "/h")];
    assert_eq!(devenv::data_dir_from(env(&all)), PathBuf::from("/d"));
    assert_eq!(
        devenv::data_dir_from(env(&all[1..])),
        PathBuf::from("/x/rs3")
    );
    assert_eq!(
        devenv::data_dir_from(env(&all[2..])),
        PathBuf::from("/h/.local/share/rs3")
    );
    // Windows: %APPDATA%\rs3 (APPDATA is never set on Linux).
    assert_eq!(
        devenv::data_dir_from(env(&[("APPDATA", "/a"), ("HOME", "/h")])),
        PathBuf::from("/a/rs3")
    );
}

fn write(p: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

#[test]
fn migration_copies_saves_once() {
    let root = tmp("migrate");
    let legacy = root.join("legacy");
    let overlay = root.join("data/overlay");
    write(&legacy.join("Save/Plan/a/b.pln"), b"plan");
    write(&legacy.join("ScreenShots/rs3-0001.png"), b"png");
    write(&legacy.join("system/RavenShield.log"), b"log");
    let done = devenv::migrate_legacy(&legacy, &overlay).unwrap();
    assert_eq!((done.moved.len(), done.kept.len()), (2, 0));
    assert_eq!(
        std::fs::read(overlay.join("Save/Plan/a/b.pln")).unwrap(),
        b"plan"
    );
    assert_eq!(
        std::fs::read(overlay.join("ScreenShots/rs3-0001.png")).unwrap(),
        b"png"
    );
    assert!(!overlay.join("system").exists(), "only saves and shots move");
    assert_eq!(devenv::migrate_legacy(&legacy, &overlay).unwrap(), devenv::OldSaves::default());
    assert!(legacy.join("Save/Plan/a/b.pln").exists(), "legacy left in place");
}

#[test]
fn migration_skips_without_legacy_save() {
    let root = tmp("nolegacy");
    let overlay = root.join("data/overlay");
    assert_eq!(devenv::migrate_legacy(&root.join("legacy"), &overlay).unwrap(), devenv::OldSaves::default());
    assert!(!overlay.exists());
}

fn events(dir: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn session_creates_dir_current_link_and_events() {
    let data = tmp("session");
    let s = devenv::Session::create(&data, 20);
    assert!(s.dir.is_dir());
    assert!(s.dir.starts_with(data.join("sessions")));
    s.event("start", serde_json::json!({"frame": 0}));
    let ev = events(&s.dir);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["kind"], "start");
    assert_eq!(ev[0]["frame"], 0);
    assert!(ev[0]["t"].as_f64().unwrap() >= 0.0);
    #[cfg(unix)]
    assert_eq!(
        std::fs::canonicalize(data.join("current")).unwrap(),
        std::fs::canonicalize(&s.dir).unwrap()
    );
    s.write_atomic("live.json", b"{}");
    assert_eq!(std::fs::read(s.path("live.json")).unwrap(), b"{}");
}

#[test]
fn prune_keeps_newest_and_live() {
    let data = tmp("prune");
    let sessions = data.join("sessions");
    for i in 1..=25 {
        std::fs::create_dir_all(sessions.join(format!("20000101-0000{i:02}-{}", 99_999_900 + i)))
            .unwrap();
    }
    let live = sessions.join(format!("19990101-000000-{}", std::process::id()));
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(data.join("overlay/Save")).unwrap();
    let s = devenv::Session::create(&data, 20);
    let left: Vec<String> = std::fs::read_dir(&sessions)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(s.dir.is_dir());
    assert!(live.is_dir(), "a running session is never pruned");
    assert!(data.join("overlay/Save").is_dir());
    // 20 kept in all: the new one, the live one, and the 18 newest dead ones.
    assert_eq!(left.len(), 20, "{left:?}");
    assert!(!sessions.join(format!("20000101-000001-{}", 99_999_901)).exists());
    assert!(sessions.join(format!("20000101-000025-{}", 99_999_925)).exists());
}

#[test]
fn unwritable_data_dir_is_harmless() {
    let root = tmp("unwritable");
    let file = root.join("not-a-dir");
    std::fs::write(&file, b"x").unwrap();
    let s = devenv::Session::create(&file, 20);
    s.event("start", serde_json::json!({}));
    s.write_atomic("live.json", b"{}");
}

#[test]
fn stamp_is_utc_civil_time() {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_795_000_000);
    assert_eq!(devenv::stamp(t), "20261118-110640");
    assert_eq!(devenv::stamp(std::time::UNIX_EPOCH), "19700101-000000");
}

#[test]
fn frame_log_window_and_stats() {
    use devenv::frames::{FrameLog, Phases};
    use std::time::Duration;
    let ms = Duration::from_millis;
    let mut log = FrameLog::new(Duration::from_secs(10));
    for i in 1..=100u64 {
        let p = Phases {
            game: ms(i) / 2,
            ..Phases::default()
        };
        log.push(ms(i * 10), ms(i), p);
    }
    let s = log.stats(Duration::from_secs(1));
    assert!((s.p50_ms - 50.0).abs() <= 1.0, "{s:?}");
    assert!((s.p95_ms - 95.0).abs() <= 1.0, "{s:?}");
    assert_eq!(s.max_ms, 100.0);
    assert!((s.fps - 100.0).abs() <= 1.0, "{s:?}");
    assert!(s.mean.game > Duration::ZERO);
    let csv = log.to_csv();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("t_s,total_ms,game_ms,timers_ms,threads_ms,audio_ms,present_ms,jit_ms,limit_ms")
    );
    assert_eq!(lines.count(), 100);

    let mut short = FrameLog::new(ms(500));
    for i in 1..=100u64 {
        short.push(ms(i * 10), ms(1), Phases::default());
    }
    assert_eq!(short.to_csv().lines().count(), 1 + 51, "only the last 0.5 s");
}

/// The game thread's CPU time per frame: a load-independent cost on a shared machine.
#[test]
fn frame_log_takes_the_median_cpu_time() {
    use devenv::frames::{FrameLog, Phases};
    use std::time::Duration;
    let ms = Duration::from_millis;
    let mut log = FrameLog::new(Duration::from_secs(10));
    for i in 1..=99u64 {
        let p = Phases {
            cpu: ms(i),
            ..Phases::default()
        };
        log.push(ms(i * 10), ms(200), p);
    }
    let s = log.stats(Duration::from_secs(10));
    assert!((s.cpu_p50_ms - 50.0).abs() <= 1.0, "{s:?}");
    let v = devenv::live::snapshot(1, &s, &dsound::Stats::default(), 0, &[], "", None);
    assert!((v["cpu_ms"]["p50"].as_f64().unwrap() - 50.0).abs() <= 1.0, "{v}");
}

/// The limiter's wait is its own phase: the frame total includes it, the CPU time and the
/// other phases don't, and it reaches `frames.csv` and `live.json`.
#[test]
fn the_limiter_wait_is_its_own_phase() {
    use devenv::frames::{FrameLog, Phases};
    use std::time::Duration;
    let ms = Duration::from_millis;
    let mut log = FrameLog::new(Duration::from_secs(10));
    for i in 1..=60u64 {
        let p = Phases {
            game: ms(6),
            cpu: ms(5),
            limit: ms(10),
            ..Phases::default()
        };
        log.push(ms(i * 16), ms(16), p);
    }
    let s = log.stats(Duration::from_secs(10));
    assert!((s.p50_ms - 16.0).abs() < 0.01, "{s:?}");
    assert!((s.cpu_p50_ms - 5.0).abs() < 0.01, "{s:?}");
    assert_eq!(s.mean.limit, ms(10));
    assert_eq!(s.mean.game, ms(6));
    let csv = log.to_csv();
    let row: Vec<&str> = csv.lines().nth(1).unwrap().split(',').collect();
    assert_eq!(row.last().copied(), Some("10.000"), "{row:?}");
    let v = devenv::live::snapshot(1, &s, &dsound::Stats::default(), 0, &[], "", None);
    assert_eq!(v["phases_ms"]["limit"], 10.0);
}

#[test]
fn snapshot_has_all_keys() {
    use devenv::frames::{FrameStats, Phases};
    use std::time::Duration;
    let stats = FrameStats {
        frames: 60,
        fps: 60.0,
        p50_ms: 16.0,
        p95_ms: 20.0,
        max_ms: 33.0,
        cpu_p50_ms: 10.0,
        mean: Phases {
            game: Duration::from_millis(12),
            audio: Duration::from_millis(1),
            ..Phases::default()
        },
    };
    let audio = dsound::Stats {
        underruns: 5,
        dropouts: 2,
        peak: 0.5,
        ..dsound::Stats::default()
    };
    let v = devenv::live::snapshot(
        1234,
        &stats,
        &audio,
        4800,
        &["1 running".to_owned()],
        "off",
        Some(rs3_pad::telemetry::PadTelemetry {
            reports_hz: 250.0,
            max_gap_ms: 12.0,
            stick: 0.5,
            look_per_sec: 400.0,
            gaps: 2,
        }),
    );
    assert_eq!(v["frame"], 1234);
    assert_eq!(v["fps"], 60.0);
    assert_eq!(v["frame_ms"]["p50"], 16.0);
    assert_eq!(v["frame_ms"]["p95"], 20.0);
    assert_eq!(v["frame_ms"]["max"], 33.0);
    assert_eq!(v["phases_ms"]["game"], 12.0);
    assert_eq!(v["phases_ms"]["audio"], 1.0);
    for k in ["timers", "threads", "present", "jit", "limit"] {
        assert_eq!(v["phases_ms"][k], 0.0, "{k}");
    }
    assert_eq!(v["audio"]["underruns"], 5);
    assert_eq!(v["audio"]["gaps"], 2);
    assert_eq!(v["audio"]["latency_ms"], 100.0);
    assert_eq!(v["audio"]["peak"], 0.5);
    assert_eq!(v["threads"][0], "1 running");
    assert_eq!(v["pad"], "off");
    assert_eq!(v["pad_input"]["reports_hz"], 250.0);
    assert_eq!(v["pad_input"]["max_gap_ms"], 12.0);
    assert_eq!(v["pad_input"]["look_counts_per_sec"], 400.0);
    assert_eq!(v["pad_input"]["gaps"], 2);
    // No pad: no input block.
    let none = devenv::live::snapshot(1, &stats, &audio, 4800, &[], "none", None);
    assert!(none["pad_input"].is_null());
}

#[test]
fn report_has_all_sections_and_truncates() {
    let calls: Vec<(String, u64)> = (0..200).map(|i| (format!("fn{i}"), 200 - i)).collect();
    let log: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let r = devenv::crash::report(
        "boom",
        &[0x1000, 0x2000],
        &["1 running".into()],
        &calls,
        &dsound::Stats::default(),
        &log,
        "cfg",
        "0.1.0 abc123",
    );
    for h in [
        "== error ==",
        "== recent blocks ==",
        "== threads ==",
        "== hosted calls (top 40) ==",
        "== audio ==",
        "== game log (last 80 lines) ==",
        "== config ==",
        "== build ==",
    ] {
        assert!(r.contains(h), "{h}");
    }
    assert!(r.contains("boom") && r.contains("00001000") && r.contains("abc123"));
    assert!(r.contains("  fn39\n") && !r.contains("  fn40\n"), "top 40 calls");
    assert!(r.contains("line 499") && r.contains("line 420") && !r.contains("line 419\n"));
}

#[test]
fn boot_failure_writes_crash_bundle() {
    let root = tmp("crash");
    write(
        &root.join("game/system/RavenShield.ini"),
        b"StartupFullscreen=True\n",
    );
    let mut cfg = rs3_launch::PlayConfig::new(root.join("game"), root.join("overlay"));
    cfg.backend = rs3_launch::Backend::Headless(640, 480);
    cfg.audio = false;
    cfg.data_dir = Some(root.join("data"));
    let _slot = panic_slot();
    let out = rs3_launch::play(cfg);
    assert!(out.exit.is_err());
    let crash = out.crash.expect("a crash bundle");
    let text = std::fs::read_to_string(&crash).unwrap();
    assert!(text.contains("UCC.exe not found"), "{text}");
    assert!(crash.starts_with(out.session.unwrap()));
}

#[test]
fn mark_writes_bundle() {
    let data = tmp("mark");
    let s = devenv::Session::create(&data, 20);
    let img = rs3_launch::Image {
        w: 2,
        h: 2,
        rgba: vec![255; 16],
    };
    let dir = devenv::mark::write_mark(
        &s,
        1,
        77,
        Some(&img),
        &vec![0.1; 480 * 2],
        "t_s\n",
        &serde_json::json!({"frame": 77}),
        "log line",
        "{\"kind\":\"frame\"}\n",
    );
    assert_eq!(dir, s.dir.join("marks/0001"));
    for f in ["shot.png", "audio.wav", "frames.csv", "live.json", "log.txt", "draws.jsonl"] {
        assert!(dir.join(f).is_file(), "{f}");
    }
    let live: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("live.json")).unwrap()).unwrap();
    assert_eq!(live["frame"], 77);
    let ev = events(&s.dir);
    assert_eq!(ev.last().unwrap()["kind"], "mark");
    assert_eq!(ev.last().unwrap()["n"], 1);
    assert_eq!(ev.last().unwrap()["frame"], 77);

    let none = devenv::mark::write_mark(&s, 2, 78, None, &[], "", &serde_json::json!({}), "", "");
    assert!(!none.join("draws.jsonl").exists(), "no draw list, no file");
    assert!(!none.join("shot.png").exists());
    assert!(none.join("audio.wav").is_file());
}

#[test]
fn debounce_limits_rate() {
    use std::time::{Duration, Instant};
    let mut d = devenv::mark::Debounce::new(Duration::from_millis(500));
    let t = Instant::now();
    assert!(d.allow(t));
    assert!(!d.allow(t + Duration::from_millis(100)));
    assert!(d.allow(t + Duration::from_millis(600)));
}

#[test]
fn control_file_lines_consumed_once() {
    let data = tmp("control");
    let s = devenv::Session::create(&data, 20);
    std::fs::write(s.path("control"), "mark\n\n shot \n").unwrap();
    assert_eq!(devenv::mark::take_control(&s), vec!["mark", "shot"]);
    assert!(devenv::mark::take_control(&s).is_empty());
}

#[test]
fn overlay_render_size_and_pixels() {
    let img = devenv::overlay::render(&["AB".into()], 1);
    assert_eq!((img.w, img.h), (4 * 8, 3 * 8));
    let px = |x: u32, y: u32| {
        let i = ((y * img.w + x) * 4) as usize;
        img.rgba[i..i + 4].to_vec()
    };
    assert_eq!(px(0, 0), vec![0, 0, 0, 160], "padding is the panel");
    let glyph_a_has_white = (8..16).any(|y| (8..16).any(|x| px(x, y) == vec![255; 4]));
    assert!(glyph_a_has_white);
    let big = devenv::overlay::render(&["AB".into(), "é".into()], 2);
    assert_eq!((big.w, big.h), (4 * 16, 4 * 16));
}

#[test]
fn overlay_lines_mention_fps_and_gaps() {
    let l = devenv::overlay::lines(
        &devenv::frames::FrameStats::default(),
        &dsound::Stats::default(),
        100.0,
        "none",
        "hud fit name: off",
        Some(3),
        &rs3_launch::keys::Keys::Standard.of_window(),
    );
    let all = l.join("\n");
    assert!(all.contains("fps") && all.contains("gaps") && all.contains("0003"), "{all}");
    // SMAA's line, then the HUD's, sit before the mark line.
    assert!(l[l.len() - 3].starts_with("smaa: "), "{all}");
    assert_eq!(l[l.len() - 2], "hud fit name: off", "{all}");
}

#[test]
fn profile_command_strips_flag_and_sets_env() {
    let args: Vec<OsString> = ["play", "--cpu-profile", "--window", "800x600"]
        .iter()
        .map(OsString::from)
        .collect();
    let c = devenv::profile::profile_command(
        Path::new("/bin/rs3"),
        &args,
        Path::new("/d/p.json.gz"),
        Path::new("/x/samply"),
    );
    assert_eq!(c.get_program(), "/x/samply");
    let got: Vec<&std::ffi::OsStr> = c.get_args().collect();
    assert_eq!(
        got,
        [
            "record",
            "--save-only",
            "-o",
            "/d/p.json.gz",
            "--",
            "/bin/rs3",
            "play",
            "--window",
            "800x600"
        ]
    );
    assert!(
        c.get_envs()
            .any(|(k, v)| k == "RS3_PERF_MAP" && v == Some(std::ffi::OsStr::new("1")))
    );
}

#[test]
fn find_samply_looks_in_path_then_cargo_home() {
    let root = tmp("samply");
    write(&root.join("cargo/bin/samply"), b"");
    let f = devenv::profile::find_samply_in(
        env(&[("PATH", "/nonexistent"), ("CARGO_HOME", root.join("cargo").to_str().unwrap())]),
    );
    assert_eq!(f, Some(root.join("cargo/bin/samply")));
    assert_eq!(devenv::profile::find_samply_in(env(&[("PATH", "/nonexistent")])), None);
}

#[test]
fn input_recorder_flushes_on_drop() {
    let data = tmp("recorder");
    let s = devenv::Session::create(&data, 20);
    {
        let mut r = devenv::InputRecorder::new(Some(&s));
        r.push("1 hmove 2 3");
        // Dropped without a flush: an early return or a panic out of the frame loop.
    }
    assert_eq!(
        std::fs::read_to_string(s.path("input.txt")).unwrap(),
        "1 hmove 2 3\n"
    );
}

#[test]
fn panic_capture_keeps_location_and_backtrace() {
    let _slot = panic_slot();
    devenv::crash::install_panic_capture();
    let r = std::panic::catch_unwind(|| panic!("boom here"));
    assert!(r.is_err());
    let info = devenv::crash::take_panic_info().expect("captured");
    assert!(info.contains("boom here"), "{info}");
    assert!(info.contains("devenv.rs:"), "file:line: {info}");
    assert!(info.contains("backtrace"), "{info}");
    assert!(devenv::crash::take_panic_info().is_none(), "taken once");
}

#[test]
fn a_blocked_current_link_does_not_turn_the_session_off() {
    let data = tmp("blocked-link");
    std::fs::create_dir_all(data.join("current/inside")).unwrap();
    let s = devenv::Session::create(&data, 20);
    s.event("start", serde_json::json!({}));
    assert_eq!(events(&s.dir).len(), 1, "telemetry still on");
}

#[test]
fn overlay_scale_fits_the_window() {
    let lines = vec!["x".repeat(85)];
    // (85 + 2) * 8 * 2 = 1392 px: too wide for 1224 at scale 2.
    assert_eq!(devenv::overlay::scale_for(&lines, (1224, 918)), 1);
    assert_eq!(devenv::overlay::scale_for(&lines, (1812, 1360)), 2);
    assert_eq!(devenv::overlay::scale_for(&["x".into()], (1224, 918)), 2);
    assert_eq!(devenv::overlay::scale_for(&["x".into()], (800, 600)), 1);
}

#[test]
fn a_launch_config_skips_movies_unless_a_test_asks_for_them() {
    // Game tests would otherwise sit through ~3 minutes of startup logos and intro.
    let cfg = rs3_launch::PlayConfig::new("game", "overlay");
    assert!(cfg.skip_movies);
}

#[test]
fn live_json_waveout_section() {
    let s = win_api::WaveStats {
        opens: 3,
        refused: 1,
        open_devices: 2,
        writes: 7,
        bytes: 9000,
        done: 6,
        reset: 1,
        underruns: 4,
        queued: 1,
        last_format: Some(win_api::WaveFormat { channels: 1, bits: 16, rate: 22050 }),
    };
    let v = devenv::live::waveout(&s);
    assert_eq!(v["writes"], 7);
    assert_eq!(v["bytes"], 9000);
    assert_eq!(v["underruns"], 4);
    assert_eq!(v["refused"], 1);
    assert_eq!(v["last_format"]["rate"], 22050);
    assert!(devenv::live::waveout(&win_api::WaveStats::default())["last_format"].is_null());
}
