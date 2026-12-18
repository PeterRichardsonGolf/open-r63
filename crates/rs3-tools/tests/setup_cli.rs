//! `rs3 setup` on folders that are not a game install: it says so in plain words, exits non-zero
//! and writes nothing. (The success path needs a real 1.60 install: it is a game test.)

use assert_cmd::Command;

fn setup(data: &std::path::Path) -> Command {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data).arg("setup");
    c
}

#[test]
fn setup_refuses_a_folder_that_is_not_the_game() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("not-a-game");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::write(game.join("System/readme.txt"), "hello").unwrap();
    let data = dir.path().join("data");
    let out = setup(&data).arg("--game").arg(&game).arg("--yes").assert().failure().get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("This folder is not a Rainbow Six 3 install."), "{err}");
    assert!(!data.exists(), "nothing is written to the data folder");
}

#[test]
fn setup_without_yes_or_a_terminal_still_refuses_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let out = setup(&data).arg("--game").arg(dir.path().join("missing")).write_stdin("").assert().failure().get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("This folder is not a Rainbow Six 3 install."), "{err}");
    assert!(!data.exists());
}

/// A data folder whose setup state remembers `game` with `vanilla_ready`, and an empty scan.
fn remembered(dir: &std::path::Path, game: &std::path::Path, vanilla_ready: bool) -> std::path::PathBuf {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let state = serde_json::json!({ "game_dir": game, "vanilla_ready": vanilla_ready });
    std::fs::write(data.join("setup.json"), state.to_string()).unwrap();
    data
}

fn play(data: &std::path::Path, cwd: &std::path::Path) -> Command {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data).current_dir(cwd).args(["play", "--headless", "--frames", "0"]);
    c.timeout(std::time::Duration::from_secs(120));
    c
}

#[test]
fn play_refuses_vanilla_until_verify_and_says_the_folder_changed() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::write(game.join("System/New.u"), "added since setup").unwrap();
    let data = remembered(dir.path(), &game, false);
    let out = play(&data, dir.path()).assert().failure().get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("The game folder changed since setup"), "{err}");
    assert!(err.contains("Run Steam's Verify integrity of game files, then `rs3 setup` again."), "{err}");
}

#[test]
fn play_says_when_the_remembered_folder_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let data = remembered(dir.path(), &dir.path().join("gone"), true);
    let out = play(&data, dir.path()).assert().failure().get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("is gone: run `rs3 setup` again."), "{err}");
}
