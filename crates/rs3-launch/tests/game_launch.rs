//! The translated engine boots to its main loop headless (null renderer) like the original.

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    assert!(
        dir.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    Some(dir)
}

fn headless(name: &str, frames: u64) -> Option<(PlayConfig, PathBuf)> {
    let game = game_dir()?;
    let overlay = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    let mut cfg = PlayConfig::new(&game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.max_frames = Some(frames);
    Some((cfg, overlay))
}

#[test]
fn game_play_reaches_main_loop() {
    let Some((cfg, _)) = headless("reaches_main_loop", 30) else {
        return;
    };
    let out = play(cfg);
    assert!(
        out.exit.is_ok(),
        "{:?}\nrecent: {:x?}",
        out.exit,
        out.recent_blocks
    );
    assert_eq!(out.frames, 30);
    assert!(out.presents >= 30, "presents: {}", out.presents);
}

/// The game's own log up to "Game engine initialized" matches the Proton oracle's, except for
/// the network probe (audio is on since R4, so DareAudio's lines must match too).
#[test]
fn launch_sequence_matches_oracle() {
    let Some((cfg, overlay)) = headless("launch_sequence", 2) else {
        return;
    };
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let ours = std::fs::read(overlay.join("system/RavenShield.log")).expect("our RavenShield.log");
    let skip = ["WinSock"];
    let ours = rs3_re::gamelog::normalise_log_skipping(&String::from_utf8_lossy(&ours), &skip);
    let wine = std::fs::read_to_string(root().join("docs/re/oracle/ravenshield_log.txt")).unwrap();
    let wine = rs3_re::gamelog::normalise_log_skipping(&wine, &skip);
    let upto = |s: &str| -> Vec<String> {
        s.lines()
            .take_while(|l| !l.starts_with("Init: Game engine initialized"))
            .map(str::to_owned)
            .collect()
    };
    let (ours, wine) = (upto(&ours), upto(&wine));
    for (i, (a, b)) in ours.iter().zip(wine.iter()).enumerate() {
        assert_eq!(
            a,
            b,
            "line {} differs\nours:\n{}\nwine:\n{}",
            i + 1,
            ours.join("\n"),
            wine.join("\n")
        );
    }
    assert_eq!(
        ours.len(),
        wine.len(),
        "ours:\n{}\nwine:\n{}",
        ours.join("\n"),
        wine.join("\n")
    );
}

fn tree_hash(dir: &std::path::Path) -> u64 {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for f in files {
        for b in f
            .to_string_lossy()
            .bytes()
            .chain(std::fs::read(&f).unwrap())
        {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3);
        }
    }
    h
}

#[test]
fn game_dir_unchanged_after_play() {
    let Some((cfg, _)) = headless("unchanged", 5) else {
        return;
    };
    let game = cfg.game_dir.clone();
    let before = (
        tree_hash(&game.join("system")),
        tree_hash(&game.join("Save")),
    );
    let _ = play(cfg);
    assert_eq!(
        (
            tree_hash(&game.join("system")),
            tree_hash(&game.join("Save"))
        ),
        before
    );
}
