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
