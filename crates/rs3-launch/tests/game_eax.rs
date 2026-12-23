//! EAX 3 in a real mission (`eax`): vanilla Training > Room Clearing 1
//! with the game's EAX box ticked (`EAX=True` in the overlay's user.ini). Offered, the game sets
//! its listener reverb and the voices send to it; with `eax = false` the game sees no EAX and sets
//! nothing. Game-gated (audio mixed without a device).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The game's `name` with each `key=` line's value replaced, windowed.
fn edited(game: &Path, name: &str, set: &[(&str, &str)]) -> String {
    let text = std::fs::read(game.join("system").join(name)).unwrap();
    String::from_utf8_lossy(&text)
        .lines()
        .map(|l| {
            let found = set.iter().find(|(k, _)| l.split_once('=').is_some_and(|(lk, _)| lk == *k));
            match found {
                Some((k, v)) => format!("{k}={v}"),
                None => l.replace("StartupFullscreen=True", "StartupFullscreen=False"),
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn seed_overlay(game: &Path, overlay: &Path) {
    std::fs::create_dir_all(overlay.join("system")).unwrap();
    std::fs::write(overlay.join("system/RavenShield.ini"), edited(game, "RavenShield.ini", &[])).unwrap();
    let user = edited(game, "DefUser.ini", &[("EAX", "True")]);
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();
}

fn run(offered: bool) -> dsound::EaxStatus {
    let (eax, mixed) = run_counting(offered);
    eprintln!(
        "mixed frames: {mixed} ({:.1} s of audio)",
        mixed as f64 / f64::from(dsound::mixer::RATE)
    );
    eax
}

/// The EAX status and the engine's mixed frames at the last frame.
fn run_counting(offered: bool) -> (dsound::EaxStatus, u64) {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let overlay = root().join(format!(".run/tests/eax-{offered}"));
    let _ = std::fs::remove_dir_all(&overlay);
    seed_overlay(&game, &overlay);
    let script = Script::parse(include_str!("scripts/eax_mission.txt")).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = true;
    cfg.settings.eax = offered;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let seen = Arc::new(Mutex::new((dsound::EaxStatus::default(), 0u64)));
    let s = seen.clone();
    cfg.frame_probe = Some(FrameProbe::new(move |_, m| {
        *s.lock().unwrap() = (dsound::eax_status(m), dsound::stats(m).mixed_frames)
    }));
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    *seen.lock().unwrap()
}

#[test]
fn the_game_sets_its_reverb_when_eax_is_offered() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return;
    }
    let on = run(true);
    eprintln!("eax offered: {on:?}");
    assert!(on.enabled && on.listener_sets > 0, "the game set its listener reverb");
    assert!(on.voices_sending > 0, "voices send to it");
    assert!(on.reverb_us > 0, "the reverb ran");
    let off = run(false);
    eprintln!("eax not offered: {off:?}");
    assert!(!off.enabled && off.listener_sets == 0, "no EAX: the game sets nothing");
}
