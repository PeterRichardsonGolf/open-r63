//! A game that cannot open a graphics device: what the terminal, the session, the crash report
//! and the launcher get. The game folder is made up: the run ends before any of its code runs.

use std::path::Path;
use std::process::Command;

use rs3_launch::launcher::LastRun;
use rs3_launch::{Backend, PlayConfig, RendererKind, play};

const CHILD: &str = "RS3_TEST_GPU_CHILD";

/// Not a test by itself: the run of the tests below, on the folder in `CHILD`.
#[test]
fn child() {
    let Some(d) = std::env::var_os(CHILD) else {
        return;
    };
    let d = Path::new(&d);
    let mut cfg = PlayConfig::new(d.join("game"), d.join("overlay"));
    cfg.backend = Backend::Headless(64, 64);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.data_dir = Some(d.join("data"));
    let mut last = LastRun::begin(Some("vanilla"));
    last.game_started();
    let mut out = play(cfg);
    last.record(&out);
    last.write(d).unwrap();
    // The same words for a card lost in play belong elsewhere.
    if let Some(t) = &mut out.gpu_trouble {
        t.lost = true;
        let mut lost = LastRun::default();
        lost.record(&out);
        assert_eq!((lost.error, lost.graphics_lost), (None, last.error));
    }
    std::fs::write(d.join("error"), out.exit.unwrap_err().to_string()).unwrap();
}

struct Ran {
    /// What `rs3 play` prints last.
    error: String,
    last: LastRun,
    crash: String,
    events: String,
}

fn run(vars: &[(&str, &str)]) -> Ran {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("game/system")).unwrap();
    for file in ["UCC.exe", "RavenShield.ini", "User.ini"] {
        std::fs::write(d.path().join("game/system").join(file), "nothing\r\n").unwrap();
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture"])
        .env_remove("WGPU_BACKEND")
        .env_remove("RS3_GPU_TEST")
        .env(CHILD, d.path())
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let last = LastRun::read(d.path()).unwrap();
    let crash = last.report.clone().expect("a crash report");
    let text = |p: &Path| std::fs::read_to_string(p).unwrap();
    Ran {
        error: text(&d.path().join("error")),
        crash: text(&crash),
        events: text(&crash.with_file_name("events.jsonl")),
        last,
    }
}

#[test]
fn no_driver_reaches_the_launcher_the_session_and_the_crash_report() {
    let r = run(&[("RS3_GPU_TEST", "none")]);
    let said = r
        .last
        .error
        .as_deref()
        .expect("a failed start, not a crash");
    assert!(
        said.starts_with("The game cannot start: no working ") && !said.contains('\n'),
        "{said}"
    );
    assert_eq!(r.last.graphics_lost, None);
    assert_eq!(r.error, format!("{said}\n(no GPU adapter)"));
    assert!(
        r.crash.contains(&format!("== error ==\n{said}")),
        "{}",
        r.crash
    );
    assert!(r.events.contains(said), "{}", r.events);
}

/// The loader itself, where OpenGL may well work.
#[cfg(target_os = "linux")]
#[test]
fn vulkan_drivers_that_are_not_there_are_a_failed_start() {
    let gone = "/nowhere/driver.json";
    let r = run(&[("VK_DRIVER_FILES", gone), ("VK_ICD_FILENAMES", gone)]);
    let said = r.last.error.unwrap();
    assert!(
        said.contains("no working Vulkan driver was found"),
        "{said}"
    );
}

/// The run gets past the graphics card and ends at the program that is none.
#[test]
fn the_crash_report_names_the_card() {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available() {
        eprintln!("skipping: no GPU");
        return;
    }
    let card = d3d8::gpu_in_use().unwrap().card;
    let r = run(&[]);
    assert_eq!(
        (r.last.error, r.last.graphics_lost),
        (None, None),
        "that is no graphics trouble"
    );
    assert!(r.crash.contains(&card), "{}", r.crash);
    let r = run(&[("RS3_GPU_TEST", "software")]);
    assert!(r.crash.contains("\"software\":true"), "{}", r.crash);
}
