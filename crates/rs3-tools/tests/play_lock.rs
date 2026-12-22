//! `rs3 play` and the one-game lock, on runs that end before a window opens.

use std::path::Path;

use assert_cmd::Command;
use rs3_launch::launcher::GameLock;

fn play(data: &Path) -> Command {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data).env("RS3_RUN_ID", "this-run").current_dir(data);
    c.args(["play", "--profile", "nope"]).timeout(std::time::Duration::from_secs(120));
    c
}

#[test]
fn a_second_game_is_refused_and_leaves_the_first_ones_files_alone() {
    let d = tempfile::tempdir().unwrap();
    let _first = GameLock::take(d.path()).unwrap().unwrap();
    std::fs::write(d.path().join("last-run.json"), "the first one's").unwrap();
    let out = play(d.path()).assert().code(75).get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(err.trim(), "The game is already running.");
    assert_eq!(std::fs::read_to_string(d.path().join("last-run.json")).unwrap(), "the first one's");
}

#[test]
fn a_run_that_fails_before_the_game_starts_says_so_in_last_run() {
    let d = tempfile::tempdir().unwrap();
    let out = play(d.path()).assert().code(1).get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("rs3: ") && err.contains("nope"), "{err}");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(d.path().join("last-run.json")).unwrap()).unwrap();
    let want = serde_json::json!({
        "run": "this-run", "profile": "nope", "ok": false, "restart": false, "reached_menu": false, "report": null,
    });
    assert_eq!(json, want);
    assert!(GameLock::take(d.path()).unwrap().is_some(), "the lock went with the process");
}

#[test]
fn a_headless_run_takes_no_lock_and_writes_no_last_run() {
    let d = tempfile::tempdir().unwrap();
    let _game = GameLock::take(d.path()).unwrap().unwrap();
    let out = play(d.path()).arg("--headless").assert().code(1).get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("nope") && !err.contains("already running"), "{err}");
    assert!(!d.path().join("last-run.json").exists());
}
