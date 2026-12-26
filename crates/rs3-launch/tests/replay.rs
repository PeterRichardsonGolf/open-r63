//! Recording a session so it can be replayed from launch, and the bounded game log.

use std::path::{Path, PathBuf};

use rs3_launch::devenv::replay::{self, Manifest, Recording};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rs3-replay-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn the_start_overlay_keeps_saves_and_inis_and_leaves_logs_and_shots() {
    let o = tmp("snap-o");
    put(&o.join("Save/Players/Pete/Pete.prf"), "profile");
    put(&o.join("Save/Plans/a.pln"), "plan");
    put(&o.join("Mods/IronWrath.mod"), "mod");
    put(&o.join("system/RavenShield.ini"), "[Engine]");
    // Our notes about it decide what the start does to it.
    put(&o.join("system/RavenShield.ini.rs3-console"), "X.Y");
    put(&o.join("system/RavenShield.ini.rs3-seed"), "hash=1");
    put(&o.join("system/RavenShield.ini.bak-1"), "old");
    put(&o.join("system/User.ini"), "[Keys]");
    put(&o.join("system/RavenShield.log"), "log");
    put(&o.join("system/Shot00001.bmp"), "bmp");
    put(&o.join("system/sub/Deep.ini"), "deep");
    put(&o.join("ScreenShots/rs3-0001.png"), "png");
    let d = tmp("snap-d");
    let n = replay::snapshot_overlay(&o, &d).unwrap();
    assert!(n > 0);
    let mut got: Vec<String> = Vec::new();
    let mut stack = vec![d.clone()];
    while let Some(p) = stack.pop() {
        for e in std::fs::read_dir(&p).unwrap().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                got.push(e.path().strip_prefix(&d).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"));
            }
        }
    }
    got.sort();
    assert_eq!(
        got,
        ["Mods/IronWrath.mod", "Save/Plans/a.pln", "Save/Players/Pete/Pete.prf", "system/RavenShield.ini",
            "system/RavenShield.ini.rs3-console", "system/RavenShield.ini.rs3-seed", "system/User.ini"]
    );
    // And back into a fresh overlay.
    let fresh = tmp("snap-f");
    replay::restore_overlay(&d, &fresh).unwrap();
    assert_eq!(std::fs::read_to_string(fresh.join("Save/Plans/a.pln")).unwrap(), "plan");
}

#[test]
fn deltas_round_trip_exactly_and_a_bad_line_is_a_gap() {
    let dts = [0.0166667_f32, 0.25, 0.0001, 1.0 / 3.0];
    let text: String = dts.iter().map(|d| replay::dt_line(*d) + "\n").collect();
    let back = replay::parse_dt(&text);
    assert_eq!(back, dts.iter().map(|d| Some(*d)).collect::<Vec<_>>());
    assert_eq!(replay::parse_dt("0.5\nnope\n-1\n0.25"), [Some(0.5), None, None, Some(0.25)]);
    assert_eq!(replay::parse_wall("132000000000000000\n"), Some(132_000_000_000_000_000));
    assert_eq!(replay::parse_wall("0\n"), None);
}

#[test]
fn a_recording_loads_its_layers_by_name_and_names_the_missing() {
    let s = tmp("rec-s");
    let m = Manifest {
        original_hud: true,
        ..Manifest::new(
            &[PathBuf::from("/data/mods/ce-base"), PathBuf::from("/data/mods/supplydrop")],
            Some("SupplyDrop"),
            &["-x".to_owned()],
            Some((1920, 1080)),
            "0.1 abc",
        )
    };
    assert_eq!(m.layers, ["ce-base", "supplydrop"]);
    put(&s.join("replay.json"), &serde_json::to_string(&m).unwrap());
    put(&s.join("input.txt"), "0 focus 1\n");
    put(&s.join("dt.txt"), "0.016\n0.017\n");
    put(&s.join("wall.txt"), "132000000000000000\n");
    let rec = Recording::load(&s).unwrap();
    assert_eq!(rec.manifest, m);
    assert_eq!(rec.dt, [Some(0.016), Some(0.017)]);
    assert_eq!(rec.wall, Some(132_000_000_000_000_000));
    let layers = tmp("rec-l");
    std::fs::create_dir_all(layers.join("ce-base")).unwrap();
    let err = rec.layers(&layers).unwrap_err();
    assert!(err.contains("supplydrop") && !err.contains("ce-base"), "{err}");
    std::fs::create_dir_all(layers.join("supplydrop")).unwrap();
    assert_eq!(rec.layers(&layers).unwrap(), [layers.join("ce-base"), layers.join("supplydrop")]);
    assert!(!rec.legacy);
    // A session with neither replay.json nor a start event cannot be replayed.
    let none = tmp("rec-none");
    put(&none.join("input.txt"), "");
    assert!(Recording::load(&none).unwrap_err().contains("replay.json"));
}

#[test]
fn a_session_from_before_replay_recording_is_rebuilt_from_its_start_event() {
    let s = tmp("rec-legacy");
    put(
        &s.join("events.jsonl"),
        concat!(
            "{\"kind\":\"mark\",\"t\":0}\n",
            "{\"args\":[\"-x\"],\"kind\":\"start\",\"layers\":[\"/data/mods/ce-base\",",
            "\"/data/mods/smart-target\"],\"start_mod\":\"SupplyDrop\",\"t\":0.0}\n",
        ),
    );
    put(&s.join("input.txt"), "# Recorded input\n# window 1920x1080\n0 focus 1\n");
    let rec = Recording::load(&s).unwrap();
    assert!(rec.legacy);
    assert_eq!(rec.manifest.layers, ["ce-base", "smart-target"]);
    assert_eq!(rec.manifest.start_mod.as_deref(), Some("SupplyDrop"));
    assert!(!rec.manifest.original_hud, "its profile had no such choice");
    assert_eq!(rec.manifest.args, ["-x"]);
    assert_eq!(rec.manifest.window, Some((1920, 1080)));
    assert!(rec.wall.is_none());
    // No dt.txt: the deltas are estimated from the events' times (here there is one anchor).
    assert!(rec.dt.is_empty() || rec.dt.iter().all(Option::is_none), "{:?}", rec.dt);
}

#[test]
fn deltas_are_estimated_from_event_times_with_slow_frames_kept() {
    let s = tmp("legacy-dt");
    put(
        &s.join("events.jsonl"),
        concat!(
            "{\"kind\":\"start\",\"t\":0.0,\"layers\":[]}\n",
            "{\"kind\":\"mod\",\"frame\":0,\"t\":1.0}\n",
            // frame 50 took 0.3 s
            "{\"kind\":\"slow_frame\",\"frame\":50,\"ms\":300.0,\"t\":1.6}\n",
            "{\"kind\":\"pad_gap\",\"frame\":100,\"ms\":5.0,\"t\":2.0}\n",
            "{\"kind\":\"pad_gap\",\"frame\":200,\"ms\":5.0,\"t\":2.5}\n",
        ),
    );
    let dt = rs3_launch::devenv::replay::legacy_dt(&s);
    assert_eq!(dt.len(), 201);
    assert_eq!(dt[0], None);
    // The slow frame's own event is an anchor too: frames 1..=50 span 0.6 s.
    assert!((dt[1].unwrap() - 0.012).abs() < 1e-6, "{:?}", dt[1]);
    // Frame 50 took 0.3 s, so frame 51 is given that (clamped as a live delta is), and the other
    // 49 frames up to the anchor at 100 share what is left of its 0.4 s.
    assert_eq!(dt[51], Some(0.25));
    assert!((dt[52].unwrap() - 0.1 / 49.0).abs() < 1e-6, "{:?}", dt[52]);
    // Frames 101..=200 share 0.5 s.
    assert!((dt[150].unwrap() - 0.005).abs() < 1e-6);
    assert!(rs3_launch::devenv::replay::legacy_dt(&s.join("missing")).is_empty());
}

#[test]
fn a_long_game_log_keeps_its_head_and_its_end() {
    use rs3_launch::bound_log;
    let log: String = (0..1000).map(|i| format!("Log: line {i:04}\n")).collect();
    // Fits: whole.
    assert_eq!(bound_log(&log, log.len(), 100), log);
    // Too long: the head, a note, the end; every cut on a line break; the very last line kept.
    let b = bound_log(&log, 2000, 300).into_owned();
    assert!(b.len() < 2200, "{}", b.len());
    assert!(b.starts_with("Log: line 0000\n"));
    assert!(b.ends_with("Log: line 0999\n"), "{:?}", &b[b.len() - 40..]);
    let note = b.lines().find(|l| l.starts_with("[rs3:")).expect("a note");
    assert!(note.contains("cut here"), "{note}");
    assert!(b.lines().all(|l| l.starts_with("Log: line ") || l.starts_with("[rs3:")), "no half lines");
}
