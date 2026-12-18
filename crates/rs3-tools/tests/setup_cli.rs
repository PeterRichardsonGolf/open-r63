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
