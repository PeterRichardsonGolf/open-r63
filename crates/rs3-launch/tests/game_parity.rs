//! Our oracle session replayed on the translated engine: screens match the Proton
//! screenshots and the setting persists. GPU- and game-gated; the oracle screenshots
//! (`.oracle/launch/shots`, not committed) are needed for the comparisons.

use std::path::{Path, PathBuf};

use d3d8::Rect;
use rs3_launch::{
    Backend, Image, Parity, PlayConfig, RendererKind, Script, parity, parity_excluding, play,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Image {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgba.extend(f(x, y));
        }
    }
    Image { w, h, rgba }
}

#[test]
fn parity_metric_examples() {
    let black = image(200, 200, |_, _| [0, 0, 0, 255]);
    assert_eq!(
        parity(&black, &black),
        Parity {
            mae: 0.0,
            frac_over_48: 0.0
        }
    );
    let one = image(200, 200, |x, y| {
        if (x, y) == (5, 5) {
            [255; 4]
        } else {
            [0, 0, 0, 255]
        }
    });
    assert!(parity(&black, &one).passes());
    let square = |dx: u32| {
        image(200, 200, move |x, y| {
            if (50 + dx..150 + dx).contains(&x) && (50..150).contains(&y) {
                [255; 4]
            } else {
                [0, 0, 0, 255]
            }
        })
    };
    assert!(
        !parity(&square(0), &square(20)).passes(),
        "{:?}",
        parity(&square(0), &square(20))
    );
    let masked = parity_excluding(
        &square(0),
        &square(20),
        &[Rect {
            x: 40,
            y: 40,
            w: 140,
            h: 120,
        }],
    );
    assert_eq!(
        masked.mae, 0.0,
        "differences inside an excluded rectangle do not count"
    );
}

/// The oracle screenshots in session order (Steam names them by time).
fn oracle_shots() -> Option<Vec<PathBuf>> {
    let dir = root().join(".oracle/launch/shots");
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    v.sort();
    Some(v)
}

fn load_jpeg(p: &Path) -> Image {
    let mut d =
        jpeg_decoder::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).unwrap()));
    let px = d.decode().unwrap();
    let info = d.info().unwrap();
    let rgba = px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect();
    Image {
        w: u32::from(info.width),
        h: u32::from(info.height),
        rgba,
    }
}

fn skip() -> bool {
    std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available()
}

fn config(overlay: &Path, script: &Script) -> PlayConfig {
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    let mut cfg = PlayConfig::new(game, overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.add_script(script);
    cfg
}

fn owner_script() -> Script {
    Script::parse(include_str!("scripts/oracle_session.txt")).unwrap()
}

/// Our session: four screens against the oracle, then the setting flushed on quit.
#[test]
fn session_screens_match_oracle_and_quit_flushes_settings() {
    if skip() {
        return;
    }
    let overlay = root().join(".run/tests/oracle_session");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = owner_script();
    let out = play(config(&overlay, &script));
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    assert!(
        out.frames < script.last_frame() + 30,
        "quit ended the run (frames {})",
        out.frames
    );
    let user = std::fs::read_to_string(overlay.join("Save/Profiles/user.ini")).expect("profile");
    assert!(
        user.contains("AnimatedGeometry=True"),
        "the changed setting was saved"
    );

    let Some(oracle) = oracle_shots() else {
        eprintln!("skipping screen parity: .oracle/launch/shots is absent");
        return;
    };
    // Oracle shots #2 main menu, #7 Options/Game, #9 Graphics, #15 Graphics after the change.
    let pairs = [
        ("main_menu", 2),
        ("options_game", 7),
        ("graphics", 9),
        ("graphics_animated", 15),
    ];
    // The main menu shows a photo picked at random each launch inside its crosshair.
    let crosshair = [Rect {
        x: 40,
        y: 20,
        w: 290,
        h: 290,
    }];
    let mut report = Vec::new();
    for (name, idx) in pairs {
        let frame = script.shots.iter().find(|(_, n)| n == name).unwrap().0;
        let ours = &out
            .screenshots
            .iter()
            .find(|(f, _)| *f == frame)
            .expect(name)
            .1;
        let skip: &[Rect] = if name == "main_menu" { &crosshair } else { &[] };
        let p = parity_excluding(ours, &load_jpeg(&oracle[idx]), skip);
        report.push(format!(
            "{name}: mae {:.2}, over 48: {:.4}",
            p.mae, p.frac_over_48
        ));
        assert!(p.passes(), "{}", report.join("\n"));
    }
    eprintln!("{}", report.join("\n"));
}

/// A second run on the same overlay starts with the setting already on.
#[test]
fn setting_persists_across_runs() {
    if skip() {
        return;
    }
    let overlay = root().join(".run/tests/persist");
    let _ = std::fs::remove_dir_all(&overlay);
    let out = play(config(&overlay, &owner_script()));
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let again = Script::parse(
        "100 click 550 323\n160 click 50 128\n220 move 572 322\n300 shot after\n310 quit\n",
    )
    .unwrap();
    let out = play(config(&overlay, &again));
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let user = std::fs::read_to_string(overlay.join("Save/Profiles/user.ini")).unwrap();
    assert!(user.contains("AnimatedGeometry=True"));
    if let Some(oracle) = oracle_shots() {
        let ours = &out.screenshots.first().expect("shot").1;
        let p = parity(ours, &load_jpeg(&oracle[15]));
        assert!(p.passes(), "after restart: {p:?}");
    }
}
