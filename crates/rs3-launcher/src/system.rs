//! What the launcher asks of the desktop: to open a file or an address, and to show a message when
//! it has no window of its own.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

use rs3_launch::launcher::log;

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
    start(Command::new(program).arg(what), what);
}

fn start(program: &mut Command, what: &OsStr) {
    let child = program
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        // Waited for, so that no dead process is left while the launcher is open.
        Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
        Err(e) => log::say(format_args!(
            "[launcher] {} {}: {e}",
            program.get_program().display(),
            what.display()
        )),
    }
}

/// Opens an address of the web in the browser.
pub fn open_page(url: &str) {
    // Explorer takes an address with a query for a folder.
    if !cfg!(windows) || !url.contains('?') {
        return open(url.as_ref());
    }
    start(Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(url), url.as_ref());
}

/// Whether the player told the desktop to show less motion. On Windows Slint asks for that itself; on
/// Linux it does not, so this asks the desktop's settings portal with the programs that can.
pub fn less_motion() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    const PORTAL: [&str; 4] = [
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        "ReadAll",
    ];
    let [name, path, interface, method] = PORTAL;
    let full = format!("{interface}.{method}");
    let busctl = [
        "--user",
        "--timeout=5",
        "call",
        name,
        path,
        interface,
        method,
        "as",
        "0",
    ];
    let gdbus = [
        "call",
        "--session",
        "--timeout",
        "5",
        "--dest",
        name,
        "--object-path",
        path,
        "--method",
        &full,
        "[]",
    ];
    let ask = |program: &str, args: &[&str]| {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        out.ok().filter(|o| o.status.success())
    };
    ask("busctl", &busctl)
        .or_else(|| ask("gdbus", &gdbus))
        .is_some_and(|o| says_less_motion(&String::from_utf8_lossy(&o.stdout)))
}

/// Reads the settings as `busctl` or `gdbus` print them: the desktops' common one, GNOME's and KDE's.
fn says_less_motion(settings: &str) -> bool {
    // One key can be there more than once, in the settings of several desktops.
    let any = |key: &str, is: &dyn Fn(&str) -> bool| {
        settings.split(key).skip(1).any(|after| {
            let words = after.split(|c: char| " \"':<>,".contains(c));
            // The value comes after its type.
            let mut words = words.filter(|w| !["", "u", "b", "s", "v", "uint32"].contains(w));
            words.next().is_some_and(is)
        })
    };
    any("reduced-motion", &|v| v == "1" || v == "reduce")
        || any("enable-animations", &|v| v == "false")
        || any("AnimationDurationFactor", &|v| v.parse() == Ok(0.0))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktops_say_less_motion_each_in_its_way() {
        for yes in [
            r#"a{sa{sv}} 1 "org.freedesktop.appearance" 2 "color-scheme" u 1 "reduced-motion" u 1"#,
            r#"a{sa{sv}} 1 "org.gnome.desktop.interface" 2 "enable-animations" b false "x" b true"#,
            r#"a{sa{sv}} 1 "org.kde.kdeglobals.KDE" 1 "AnimationDurationFactor" s "0""#,
            r#""org.gnome.desktop.a11y.interface" 1 "reduced-motion" s "reduce""#,
            r#""reduced-motion" s "no-preference" "org.freedesktop.appearance" 1 "reduced-motion" u 1"#,
            "({'org.freedesktop.appearance': {'reduced-motion': <uint32 1>, 'contrast': <uint32 0>}},)",
            "({'org.gnome.desktop.interface': {'enable-animations': <false>}},)",
            "({'org.kde.kdeglobals.KDE': {'AnimationDurationFactor': <'0'>}},)",
        ] {
            assert!(says_less_motion(yes), "{yes}");
        }
        for no in [
            "",
            r#""reduced-motion" s "no-preference" "reduced-motion" u 0 "AnimationDurationFactor" s "0.25""#,
            r#"a{sa{sv}} 1 "org.freedesktop.appearance" 2 "contrast" u 1 "reduced-motion" u 0"#,
            r#"a{sa{sv}} 1 "org.gnome.desktop.interface" 1 "enable-animations" b true"#,
            "({'org.kde.kdeglobals.KDE': {'AnimationDurationFactor': <'0.5'>}},)",
        ] {
            assert!(!says_less_motion(no), "{no}");
        }
    }
}
