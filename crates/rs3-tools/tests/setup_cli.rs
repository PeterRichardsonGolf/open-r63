//! `rs3 setup` on folders that are not a game install: it says so in plain words, exits non-zero
//! and writes nothing. (The success path needs a real 1.60 install: it is a game test.)

use assert_cmd::Command;

#[allow(dead_code)]
#[path = "../../rs3-launch/src/test_fs.rs"]
mod test_fs;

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

/// A pack that has another copy of a mod: the player's own is replaced only when they say so, and
/// then it is kept with the removed profiles.
#[test]
fn mods_import_replaces_only_when_told_to() {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("game/System/Core.u", "stock");
    put("pack/System/Core.u", "stock");
    put("pack/Mods/Zombies.mod", "m_szKeyword=Zombies\n");
    let data = remembered(dir.path(), &dir.path().join("game"), true);
    let import = |text: &str, more: &[&str]| {
        put("pack/Mods/Zombies/System/Zombies.u", text);
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env("RS3_DATA_DIR", &data)
            .args(["mods", "import"])
            .arg(dir.path().join("pack"))
            .args(more);
        String::from_utf8(c.assert().success().get_output().stdout.clone()).unwrap()
    };
    let file = |layer: &str| {
        std::fs::read_to_string(data.join(format!("mods/{layer}/Mods/Zombies/System/Zombies.u")))
    };
    let out = import("one", &[]);
    assert!(out.contains("new profiles: Zombies\n"), "{out}");
    let out = import("second", &[]);
    assert_eq!(file("zombies").unwrap(), "one", "{out}");
    assert!(out.contains("new profiles: Zombies (pack)\n"), "{out}");
    assert!(out.contains("Your Zombies has other files"), "{out}");
    let out = import("three", &["--replace"]);
    let kept = rs3_launch::launcher::profiles::removed(&data);
    assert_eq!(
        kept.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["zombies"],
        "{out}"
    );
}

/// The default import keeps both and says that `--replace` is the way to get the pack's in the
/// place of the player's. It is, with the same pack.
#[test]
fn mods_import_replaces_after_it_kept_both() {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("game/System/Core.u", "stock");
    put("pack/System/Core.u", "stock");
    put("pack/Mods/Zombies.mod", "m_szKeyword=Zombies\n");
    put("pack/Mods/Zombies/System/Zombies.int", "theirs");
    let data = remembered(dir.path(), &dir.path().join("game"), true);
    let import = |more: &[&str]| {
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env("RS3_DATA_DIR", &data)
            .args(["mods", "import"])
            .arg(dir.path().join("pack"))
            .args(more);
        String::from_utf8(c.assert().success().get_output().stdout.clone()).unwrap()
    };
    let of = |profile: &str| {
        let p = rs3_launch::modprofile::ModProfile::load(&data, profile).unwrap();
        let layer = data.join("mods").join(p.layers.last().unwrap());
        std::fs::read_to_string(layer.join("Mods/Zombies/System/Zombies.int")).unwrap()
    };
    import(&[]);
    put(
        "data/mods/zombies/Mods/Zombies/System/Zombies.int",
        "mine!!",
    );
    let out = import(&[]);
    assert!(out.contains("--replace"), "{out}");
    assert_eq!(
        (of("zombies"), of("zombies (pack)")),
        ("mine!!".into(), "theirs".into())
    );
    let out = import(&["--replace"]);
    assert!(out.contains("Zombies was replaced"), "{out}");
    assert!(out.contains("left as they were: Zombies (pack)"), "{out}");
    assert_eq!(
        (of("zombies"), of("zombies (pack)")),
        ("theirs".into(), "theirs".into())
    );
    let gone = rs3_launch::launcher::profiles::removed(&data);
    let back = rs3_launch::launcher::profiles::restore(&data, &gone[0]).unwrap();
    assert_eq!(of(&back), "mine!!");
}

/// An error does not hide what was done before it.
#[test]
fn an_import_that_fails_says_what_it_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("game/System/Core.u", "stock");
    put("pack/System/Core.u", "stock");
    let data = remembered(dir.path(), &dir.path().join("game"), true);
    let import = |text: &str| {
        for name in ["Merc", "Zombies"] {
            put(
                &format!("pack/Mods/{name}.mod"),
                &format!("m_szKeyword={name}\n"),
            );
            put(&format!("pack/Mods/{name}/System/{name}.int"), text);
        }
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env("RS3_DATA_DIR", &data)
            .args(["mods", "import", "--replace"])
            .arg(dir.path().join("pack"));
        c.assert()
    };
    import("one").success();
    // The plans of the second one cannot be copied: a file is where their folder would be made.
    put("data/overlays/zombies/Save/Plan/a.pln", "plan");
    let plan = data.join("overlays/zombies/Save/Plan/a.pln");
    let mut out = None;
    test_fs::unreadable(&plan, || {
        out = Some(import("two").failure().get_output().clone());
    });
    let Some(out) = out else {
        return; // root reads everything
    };
    let (said, err) = (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    );
    assert!(said.contains("merc was replaced"), "{said}\n{err}");
    assert!(!said.contains("Zombies was replaced"), "{said}");
    assert!(err.contains("a.pln"), "{err}");
}

/// Everything under `dir`.
fn all_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                todo.push(e.path());
            }
            out.push(e.path());
        }
    }
    out.sort();
    out
}

/// The game folder is never written, not even by a lock.
#[test]
fn a_data_folder_in_the_game_folder_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::write(game.join("System/Core.u"), "stock").unwrap();
    let before = all_in(&game);
    for data in [game.clone(), game.join("Open-R63")] {
        for command in [
            &["play", "--game", "GAME"][..],
            &["play", "--profile", "x", "--game", "GAME"],
            &["mods", "import", "nowhere", "--game", "GAME"],
            &[
                "mods",
                "smart-target",
                "vanilla",
                "SmartTarget.u",
                "--as",
                "x",
            ],
            &[
                "overlay",
                "reseed-ini",
                "--profile",
                "vanilla",
                "--apply",
                "--game",
                "GAME",
            ],
            &["setup", "--yes", "--game", "GAME"],
        ] {
            let args = command.iter().map(|a| {
                if *a == "GAME" {
                    game.as_os_str()
                } else {
                    a.as_ref()
                }
            });
            let mut c = Command::cargo_bin("rs3").unwrap();
            c.env("RS3_DATA_DIR", &data).current_dir(dir.path());
            c.timeout(std::time::Duration::from_secs(120));
            let out = c.args(args).assert().failure().get_output().clone();
            let err = String::from_utf8(out.stderr).unwrap();
            assert_eq!(all_in(&game), before, "{command:?}: {err}");
            assert!(err.contains("inside the game folder"), "{command:?}: {err}");
        }
    }
    // Nor an overlay that is named by hand.
    let data = dir.path().join("data");
    let mut c = Command::cargo_bin("rs3").unwrap();
    c.env("RS3_DATA_DIR", &data).current_dir(dir.path());
    c.timeout(std::time::Duration::from_secs(120));
    c.args(["play", "--headless", "--frames", "0", "--game"])
        .arg(&game);
    let out = c.arg("--overlay").arg(game.join("mine")).assert().failure();
    let err = String::from_utf8(out.get_output().stderr.clone()).unwrap();
    assert_eq!(all_in(&game), before, "{err}");
}

#[test]
fn reseed_ini_does_not_write_the_games_own_ini() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::write(game.join("System/Core.u"), "stock").unwrap();
    std::fs::write(
        game.join("System/RavenShield.ini"),
        "[Core.System]\r\nPaths=x\r\n",
    )
    .unwrap();
    let data = remembered(dir.path(), &game, true);
    let ini = "[Core.System]\r\nPaths=mod\r\n";
    std::fs::create_dir_all(data.join("mods/m/System")).unwrap();
    std::fs::write(data.join("mods/m/System/RavenShield.ini"), ini).unwrap();
    let p = rs3_launch::modprofile::ModProfile {
        name: "m".into(),
        layers: vec!["m".into()],
        ..rs3_launch::modprofile::ModProfile::vanilla()
    };
    p.save(&data).unwrap();
    let read = || std::fs::read_to_string(game.join("System/RavenShield.ini")).unwrap();
    let (before, files) = (read(), all_in(&game));
    for overlay in [game.clone(), game.join("System")] {
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env("RS3_DATA_DIR", &data)
            .args([
                "overlay",
                "reseed-ini",
                "--profile",
                "m",
                "--apply",
                "--overlay",
            ])
            .arg(&overlay);
        let out = c.assert().get_output().clone();
        assert_eq!((read(), all_in(&game)), (before.clone(), files.clone()));
        assert!(!out.status.success());
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(err.contains("inside the game folder"), "{err}");
    }
}

/// The player's folder is on a drive that is not connected.
#[test]
fn nothing_is_made_in_the_place_of_a_data_folder_that_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config/rs3");
    std::fs::create_dir_all(&config).unwrap();
    let data = dir.path().join("drive/Open-R63");
    std::fs::write(config.join("data-folder.txt"), data.to_str().unwrap()).unwrap();
    for command in [
        &["play", "--headless", "--frames", "0"][..],
        &["mods", "list"],
        &["setup", "--yes"],
    ] {
        let mut c = Command::cargo_bin("rs3").unwrap();
        c.env_remove("RS3_DATA_DIR")
            .env("XDG_CONFIG_HOME", dir.path().join("config"))
            .current_dir(dir.path());
        let out = c.args(command).assert().failure().get_output().clone();
        let err = String::from_utf8(out.stderr).unwrap();
        assert!(
            err.contains("Your Open-R63 folder is not there"),
            "{command:?}: {err}"
        );
        assert!(!dir.path().join("drive").exists(), "{command:?}");
    }
}
