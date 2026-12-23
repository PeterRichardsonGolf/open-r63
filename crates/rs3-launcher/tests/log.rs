//! The program's own log, on a start that ends without a window. Not on Windows: there the message
//! box of such a start would wait for somebody.
#![cfg(not(windows))]

use std::process::{Command, Stdio};

#[test]
fn a_start_without_a_window_is_in_the_log_without_the_home_folder() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("data");
    // A folder in the place of a file: one message has a path.
    std::fs::create_dir_all(data.join("launcher.lock")).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_open-r63"))
        .env("HOME", home.path())
        .env("RS3_DATA_DIR", &data)
        .env("OPEN_R63_RENDERER", "fail-software")
        // No program that shows a message box.
        .env("PATH", "")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!run.status.success());
    let said = String::from_utf8(run.stderr).unwrap();
    assert!(said.contains(&*data.to_string_lossy()), "{said}");
    let log = std::fs::read_to_string(data.join("launcher.log")).expect("a log");
    assert!(
        log.contains("no window with the software renderer"),
        "{log}"
    );
    assert!(log.contains("<home>/data: "), "{log}");
    assert!(!log.contains(&*home.path().to_string_lossy()), "{log}");
}

/// The game folder is never written, not even by the log and the lock.
#[test]
fn a_data_folder_in_the_game_folder_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let game = home.path().join("game");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::write(game.join("System/Core.u"), "stock").unwrap();
    for data in [game.clone(), game.join("Open-R63")] {
        let run = Command::new(env!("CARGO_BIN_EXE_open-r63"))
            .env("HOME", home.path())
            .env("RS3_DATA_DIR", &data)
            .env("OPEN_R63_RENDERER", "fail-software")
            .env("PATH", "")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!run.status.success());
        assert_eq!(std::fs::read_dir(&game).unwrap().count(), 1, "only System");
        let said = String::from_utf8(run.stderr).unwrap();
        assert!(said.contains("inside the game folder"), "{said}");
    }
}

/// The player's folder is on a drive that is not connected. A new empty one in its place would look
/// as if the saves were gone.
#[test]
fn a_data_folder_that_is_not_there_is_not_made_anew() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config/rs3");
    std::fs::create_dir_all(&config).unwrap();
    let drive = home.path().join("drive");
    let data = drive.join("Open-R63");
    std::fs::write(
        config.join("data-folder.txt"),
        data.to_string_lossy().as_bytes(),
    )
    .unwrap();
    // The drive is gone with its folder, or an empty folder is where it was.
    for there in [false, true] {
        if there {
            std::fs::create_dir_all(&data).unwrap();
        }
        let run = Command::new(env!("CARGO_BIN_EXE_open-r63"))
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env_remove("RS3_DATA_DIR")
            .env("OPEN_R63_RENDERER", "fail-software")
            .env("PATH", "")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!run.status.success());
        let said = String::from_utf8(run.stderr).unwrap();
        assert!(said.contains("Your Open-R63 folder is not there"), "{said}");
        assert!(said.contains(&*data.to_string_lossy()), "{said}");
        assert!(said.contains("data-folder.txt"), "{said}");
        assert_eq!(drive.exists(), there, "nothing is made");
        assert!(!there || std::fs::read_dir(&data).unwrap().next().is_none());
    }
}
