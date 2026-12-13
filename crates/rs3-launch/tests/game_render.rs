//! The game on the wgpu renderer (offscreen, headless window). Skipped with
//! `RS3_SKIP_GAME_TESTS=1`, `RS3_SKIP_GPU_TESTS=1`, or when there is no GPU adapter.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, play};
use win_api::window::HostEvent;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn config(name: &str, frames: u64) -> Option<PlayConfig> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    assert!(
        game.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    let overlay = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.max_frames = Some(frames);
    Some(cfg)
}

fn gpu_skipped() -> bool {
    std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available()
}

#[test]
fn play_without_adapter_errors_cleanly() {
    let Some(mut cfg) = config("no_adapter", 5) else {
        return;
    };
    cfg.gpu_backends = Some("none".into());
    let out = play(cfg);
    match out.exit {
        Err(x86_jit::ExecError::Host(msg)) => assert!(msg.contains("no GPU adapter"), "{msg}"),
        other => panic!("expected a no-adapter error, got {other:?}"),
    }
}

#[test]
fn resize_and_minimize_keep_presenting() {
    if gpu_skipped() {
        return;
    }
    let Some(mut cfg) = config("resize_minimize", 60) else {
        return;
    };
    cfg.events = vec![
        (10, HostEvent::Resize { w: 1024, h: 768 }),
        (20, HostEvent::Minimized(true)),
        (30, HostEvent::Minimized(false)),
    ];
    cfg.screenshot_frames = vec![59];
    let out = play(cfg);
    assert!(
        out.exit.is_ok(),
        "{:?}\nrecent: {:x?}",
        out.exit,
        out.recent_blocks
    );
    assert_eq!(out.frames, 60);
    assert!(out.presents >= 60, "presents: {}", out.presents);
    let (frame, img) = out.screenshots.first().expect("a screenshot");
    assert_eq!(*frame, 59);
    assert!(
        img.rgba.chunks(4).any(|p| p[..3] != [0, 0, 0]),
        "the menu drew something"
    );
}
