//! What the launcher asks of the desktop: to open a file or an address, and to show a message when
//! it has no window of its own.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

/// The game's page in the player's Steam library, where Verify is.
pub const STEAM_PAGE: &str = "steam://nav/games/details/19830";

/// Opens a file or an address in the program the desktop has for it.
pub fn open(what: &OsStr) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let child = Command::new(program)
        .arg(what)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        // Waited for, so that no dead process is left while the launcher is open.
        Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
        Err(e) => eprintln!("[launcher] {program} {}: {e}", what.display()),
    }
}

/// Shows a message box and waits until it is closed. The message goes to the terminal as well.
pub fn message(title: &str, text: &str) {
    eprintln!("{title}\n{text}");
    #[cfg(windows)]
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(title)
        .set_description(text)
        .show();
    #[cfg(not(windows))]
    for (program, args) in boxes(title, text) {
        let run = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // Closing the box is an exit code of 1 in some of them; without a screen it is another.
        if run.is_ok_and(|s| matches!(s.code(), Some(0 | 1))) {
            return;
        }
    }
}

/// The programs that can show a message, the usual ones of the desktops first.
#[cfg(not(windows))]
fn boxes(title: &str, text: &str) -> Vec<(&'static str, Vec<String>)> {
    let own = |args: &[&str]| args.iter().map(|a| a.to_string()).collect();
    vec![
        (
            "zenity",
            own(&["--error", "--no-markup", "--title", title, "--text", text]),
        ),
        ("kdialog", own(&["--title", title, "--error", text])),
        ("xmessage", own(&["-center", &format!("{title}\n\n{text}")])),
    ]
}
