//! Windows: a native run that dies without a word brings the translator the next time, and a
//! runaway recursion ends in an error that can be told. No game files are needed; the same two deaths
//! in the game are started with `RS3_TEST_NATIVE_DEATH`.
#![cfg(windows)]

use std::path::Path;
use std::process::{Command, ExitStatus};

use rs3_launch::backend::{self, Choice};
use rs3_launch::devenv::native_death::{self, Death};
use rs3_launch::devenv::native_marker::Marker;

const DATA: &str = "RS3_TEST_GATE_DATA";
const HOW: &str = "RS3_TEST_GATE_HOW";

/// Not a test: one run. It says what runs, dies as asked, and says so if it still can.
#[test]
#[ignore = "only as a child of the other tests"]
fn child_run() {
    let Some(data) = std::env::var_os(DATA) else { return };
    let (mut m, why, marker) = backend::marked_machine(Choice::Auto, Default::default(), Some(Path::new(&data)), "1", true);
    println!("runs: {:?} {}", m.exec_mode(), why.unwrap_or_default());
    let dir = Path::new(&data).join("game");
    std::fs::create_dir_all(&dir).unwrap();
    win_api::install(&mut m, win_api::ProcessConfig::new(&dir, dir.join("overlay")));
    let how = match std::env::var(HOW).as_deref() {
        Ok("esp") => Some(Death::Esp),
        Ok("recursion") => Some(Death::Recursion),
        _ => None,
    };
    if let Some(how) = how {
        println!("told: {:?}", native_death::die(&mut m, how).map_err(|e| e.to_string()));
    }
    marker.into_iter().for_each(Marker::finish);
}

fn run(data: &Path, how: &str) -> (String, ExitStatus) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_run", "--ignored", "--nocapture"])
        .env(DATA, data)
        .env(HOW, how)
        .env_remove("RS3_EXEC_REQUIRE")
        .output()
        .unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), out.status)
}

#[test]
fn a_lost_stack_pointer_brings_the_translator_the_next_time() {
    let data = tempfile::tempdir().unwrap();
    let (said, end) = run(data.path(), "esp");
    assert!(said.contains("runs: Native"), "{said}");
    assert!(!said.contains("told:"), "it ends without a word: {said}");
    assert_eq!(end.code(), Some(0xC000_0005_u32 as i32), "an access violation, not a panic: {said}");
    let (said, end) = run(data.path(), "");
    assert!(said.contains("runs: Jit the last run in direct mode ended without a report") && end.success(), "{end} {said}");
}

#[test]
fn a_runaway_recursion_is_told_and_leaves_no_marker() {
    let data = tempfile::tempdir().unwrap();
    let (said, end) = run(data.path(), "recursion");
    assert!(said.contains("runs: Native") && end.success(), "{end} {said}");
    assert!(said.contains("told: Err") && said.contains("stack overflow"), "{said}");
    let (said, _) = run(data.path(), "");
    assert!(said.contains("runs: Native"), "{said}");
}
