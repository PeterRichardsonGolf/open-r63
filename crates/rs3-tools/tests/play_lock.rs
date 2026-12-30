//! `rs3 play` and the one-game lock, on runs that end before a window opens.

use std::path::Path;

use assert_cmd::Command;
use rs3_launch::launcher::GameLock;

fn play(data: &Path) -> Command {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data)
        .env("RS3_RUN_ID", "this-run")
        .current_dir(data);
    c.args(["play", "--profile", "nope"])
        .timeout(std::time::Duration::from_secs(120));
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
    assert_eq!(
        std::fs::read_to_string(d.path().join("last-run.json")).unwrap(),
        "the first one's"
    );
}

/// The reason in `last-run.json` is the one on the terminal, and a launcher gets it as
/// "could not start".
fn fails_to_start(mut cmd: Command, data: &Path, needle: &str) {
    let out = cmd.assert().code(1).get_output().clone();
    let err = String::from_utf8(out.stderr).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(data.join("last-run.json")).unwrap()).unwrap();
    let reason = json["error"].as_str().expect("a reason");
    assert!(reason.contains(needle), "{reason}");
    assert_eq!(err.lines().last(), Some(format!("rs3: {reason}").as_str()));
    let want = serde_json::json!({
        "run": "this-run", "profile": json["profile"], "ok": false, "restart": false,
        "reached_menu": false, "report": null, "error": reason,
        "exec": null, "exec_reason": null,
    });
    assert_eq!(json, want);
    assert!(
        GameLock::take(data).unwrap().is_some(),
        "the lock went with the process"
    );
}

#[test]
fn a_missing_profile_says_so_in_last_run() {
    let d = tempfile::tempdir().unwrap();
    fails_to_start(play(d.path()), d.path(), "nope");
}

/// Setup was killed while it put refreshed mod files in their places.
#[test]
fn a_refresh_that_was_cut_short_is_finished_before_a_profile_plays() {
    let d = tempfile::tempdir().unwrap();
    let at = |rel: &str| d.path().join(rel);
    std::fs::create_dir_all(at("mods/x")).unwrap();
    std::fs::create_dir_all(at("mods/.refreshing/new")).unwrap();
    std::fs::write(at("mods/x/a.u"), "old").unwrap();
    std::fs::write(at("mods/.refreshing/new/a.u"), "new").unwrap();
    std::fs::write(at("kept"), "a file in the way").unwrap();
    let swaps = r#"[{"new":"mods/.refreshing/new/a.u","to":"mods/x/a.u","old":"kept/x/a.u"}]"#;
    std::fs::write(at(".refreshing.json"), swaps).unwrap();
    fails_to_start(play(d.path()), d.path(), "cut short");
    std::fs::remove_file(at("kept")).unwrap();
    // The profile itself is not there, but now that is all.
    fails_to_start(play(d.path()), d.path(), "nope");
    assert_eq!(std::fs::read(at("mods/x/a.u")).unwrap(), b"new");
    assert_eq!(std::fs::read(at("kept/x/a.u")).unwrap(), b"old");
}

/// A run that is killed leaves no word of the run before it, which may have been one that ended
/// before the menu.
#[cfg(unix)]
#[test]
fn a_killed_run_leaves_no_older_last_run() {
    let d = tempfile::tempdir().unwrap();
    let old = d.path().join("last-run.json");
    std::fs::write(&old, "an older run's").unwrap();
    // A pipe that nobody writes in holds the run where it reads what a refresh left.
    let pipe = d.path().join(".refreshing.json");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let mut run = std::process::Command::new(assert_cmd::cargo::cargo_bin("rs3"))
        .env("RS3_DATA_DIR", d.path())
        .current_dir(d.path())
        .args(["play", "--profile", "nope"])
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if !old.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let ended = run.try_wait().unwrap();
    run.kill().unwrap();
    run.wait().unwrap();
    assert_eq!(ended, None, "it was killed in the middle");
    assert!(!old.exists());
}

/// Setup's memory of a game folder.
fn remember(data: &Path, game: &Path, vanilla_ready: bool) {
    let state = serde_json::json!({ "game_dir": game, "vanilla_ready": vanilla_ready });
    std::fs::write(data.join("setup.json"), state.to_string()).unwrap();
}

fn play_vanilla(data: &Path) -> Command {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data)
        .env("RS3_RUN_ID", "this-run")
        .current_dir(data)
        .args(["play", "--profile", "vanilla"])
        .timeout(std::time::Duration::from_secs(120));
    c
}

#[test]
fn a_game_folder_that_is_gone_says_so_in_last_run() {
    let d = tempfile::tempdir().unwrap();
    remember(d.path(), &d.path().join("gone"), true);
    fails_to_start(play_vanilla(d.path()), d.path(), "is gone");
}

/// As a launcher starts it: with the folder on the command line.
#[test]
fn a_game_folder_given_by_name_that_is_gone_says_so_in_last_run() {
    let d = tempfile::tempdir().unwrap();
    let mut cmd = play_vanilla(d.path());
    cmd.arg("--game").arg(d.path().join("gone"));
    fails_to_start(cmd, d.path(), "is gone");
}

#[test]
fn a_game_that_setup_did_not_verify_says_so_in_last_run() {
    let d = tempfile::tempdir().unwrap();
    let game = d.path().join("game");
    std::fs::create_dir(&game).unwrap();
    remember(d.path(), &game, false);
    fails_to_start(play_vanilla(d.path()), d.path(), "Verify integrity");
}

#[test]
fn a_headless_run_takes_no_lock_and_writes_no_last_run() {
    let d = tempfile::tempdir().unwrap();
    let _game = GameLock::take(d.path()).unwrap().unwrap();
    let out = play(d.path())
        .arg("--headless")
        .assert()
        .code(1)
        .get_output()
        .clone();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("nope") && !err.contains("already running"),
        "{err}"
    );
    assert!(!d.path().join("last-run.json").exists());
}

/// The next start is only another try while there is no new overlay.
#[cfg(unix)]
#[test]
fn saves_that_cannot_be_moved_stop_the_start_and_the_next_one_tries_again() {
    let d = tempfile::tempdir().unwrap();
    let (data, game) = (d.path(), d.path().join("game"));
    std::fs::create_dir(&game).unwrap();
    remember(data, &game, true);
    let old = data.join(".run/overlay/Save");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("a.pln"), "a").unwrap();
    let link = old.join("Plan");
    std::os::unix::fs::symlink(data.join("not connected"), &link).unwrap();
    let play = || {
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env("RS3_DATA_DIR", data)
            .env("RS3_RUN_ID", "this-run")
            .env_remove("RS3_OVERLAY_DIR")
            .current_dir(data)
            .args(["play", "--pad", "off"])
            .timeout(std::time::Duration::from_secs(120));
        c
    };
    for _ in 0..2 {
        fails_to_start(play(), data, ".run/overlay/Save/Plan is a link to ");
        assert!(!data.join("overlay").exists(), "or the next start takes it for done");
    }
    std::fs::remove_file(&link).unwrap();
    // There is no game in the folder, so the start fails still, but the saves are there.
    play().assert().failure();
    assert_eq!(std::fs::read_to_string(data.join("overlay/Save/a.pln")).unwrap(), "a");
}

/// A start with a window in a folder that has no game in it: it fails, but only after the saves.
fn play_with(data: &Path, args: &[&str]) -> String {
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", data)
        .env_remove("RS3_OVERLAY_DIR")
        .current_dir(data)
        .args(["play", "--pad", "off"])
        .args(args)
        .timeout(std::time::Duration::from_secs(120));
    let out = c.assert().failure().get_output().clone();
    String::from_utf8(out.stderr).unwrap()
}

/// Whichever profile the first start is of, Vanilla by its name too.
#[test]
fn old_saves_are_moved_before_any_profile_plays() {
    for args in [&[][..], &["--profile", "vanilla"], &["--profile", "mod"]] {
        let d = tempfile::tempdir().unwrap();
        let (data, game) = (d.path(), d.path().join("game"));
        std::fs::create_dir(&game).unwrap();
        remember(data, &game, true);
        std::fs::create_dir(data.join("mod-profiles")).unwrap();
        let profile = r#"{"name":"mod","layers":[],"mod_keyword":"RavenShield"}"#;
        std::fs::write(data.join("mod-profiles/mod.json"), profile).unwrap();
        let old = data.join(".run/overlay/Save/Profiles");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("user.ini"), "old binds").unwrap();
        play_with(data, args);
        let read = |rel: &str| std::fs::read_to_string(data.join(rel).join("Save/Profiles/user.ini")).ok();
        assert_eq!(read("overlay").as_deref(), Some("old binds"), "{args:?}");
        if args.contains(&"mod") {
            assert_eq!(read("overlays/mod").as_deref(), Some("old binds"), "a new profile gets them");
        }
    }
}

/// The names of the files that stay are said once, so not by a start that ends before there is a window.
#[test]
fn a_start_without_a_game_or_a_profile_moves_no_old_saves() {
    for args in [&["--profile", "none"][..], &["--game", "gone"]] {
        let d = tempfile::tempdir().unwrap();
        let (data, game) = (d.path(), d.path().join("game"));
        std::fs::create_dir(&game).unwrap();
        remember(data, &game, true);
        std::fs::create_dir_all(data.join(".run/overlay/Save")).unwrap();
        std::fs::write(data.join(".run/overlay/Save/a.pln"), "old").unwrap();
        play_with(data, args);
        assert!(!data.join("overlay").exists(), "{args:?}");
        play_with(data, &[]);
        assert!(data.join("overlay/Save/a.pln").is_file(), "{args:?}");
    }
}

/// An overlay that was made in between keeps its own files, and the message comes once.
#[test]
fn old_saves_that_cannot_be_moved_beside_newer_ones_are_named_once() {
    let d = tempfile::tempdir().unwrap();
    let (data, game) = (d.path(), d.path().join("game"));
    std::fs::create_dir(&game).unwrap();
    remember(data, &game, true);
    for (rel, text) in [
        (".run/overlay/Save/a.pln", "old"),
        (".run/overlay/Save/b.pln", "old"),
        ("overlay/Save/a.pln", "new"),
    ] {
        std::fs::create_dir_all(data.join(rel).parent().unwrap()).unwrap();
        std::fs::write(data.join(rel), text).unwrap();
    }
    let read = |rel: &str| std::fs::read_to_string(data.join(rel)).unwrap();
    let said = |err: &str| err.lines().filter(|l| l.contains("a.pln")).count();
    // Runs of other kinds do not touch the player's saves.
    play_with(data, &["--headless"]);
    play_with(data, &["--overlay", "elsewhere"]);
    assert!(!data.join("overlay/Save/b.pln").exists());
    let err = play_with(data, &["--profile", "vanilla"]);
    assert_eq!(said(&err), 1, "{err}");
    assert!(err.contains("still in") && !err.contains("b.pln"), "{err}");
    assert_eq!((read("overlay/Save/a.pln"), read("overlay/Save/b.pln")), ("new".into(), "old".into()));
    assert_eq!(read(".run/overlay/Save/a.pln"), "old");
    let err = play_with(data, &[]);
    assert_eq!(said(&err), 0, "{err}");
}
