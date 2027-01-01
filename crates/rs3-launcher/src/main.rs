//! `open-r63`: the launcher.

// No console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::Write;
use std::process::{Command, ExitCode};

use rs3_launch::launcher::log;
use rs3_launch::modprofile::ModProfile;
use rs3_launch::setup::state::SetupState;
use rs3_launch::update::programs::AGAIN;
use rs3_launch::update::{self, Settled};
use rs3_launcher::news::Before;
use rs3_launcher::{app, fallback, news, single, system};

fn main() -> ExitCode {
    app::own_program();
    if std::env::args().nth(1).is_some_and(|a| a == "--version") {
        // On Windows there may be nobody who hears it.
        let _ = writeln!(std::io::stdout(), "{}", app::about());
        return ExitCode::SUCCESS;
    }
    // Before anything is written: the log and the lock would make the folder anew.
    if let Some(absent) = rs3_launch::devenv::absent_data_dir() {
        system::message("Open-R63", &absent.to_string());
        return ExitCode::FAILURE;
    }
    let data = rs3_launch::devenv::data_dir();
    if let Err(e) = rs3_launch::setup::run::guard_data_place(&data) {
        system::message("Open-R63", &e);
        return ExitCode::FAILURE;
    }
    log::open(&data);
    log_panics();
    #[cfg(feature = "steam-controller")]
    rs3_pad::sdl::say_with(|line| log::say(line));
    let before = match settle() {
        Ok(before) => before,
        Err(code) => return code,
    };
    let Some(first) = single::claim(&data) else {
        return ExitCode::SUCCESS;
    };
    let variable = std::env::var(fallback::VARIABLE).ok();
    let attempt = fallback::attempt(variable.as_deref());
    log::note(format_args!(
        "[launcher] Open-R63 {}, {} {}, the {} renderer",
        news::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH,
        attempt.renderer.name()
    ));
    let result = match attempt.fail {
        Some(why) => {
            drop(first);
            Err(why.to_string())
        }
        None => {
            let ran = app::run(&data, attempt.renderer, first, before);
            ran.map_err(|e| fallback::reason(&e.to_string()))
        }
    };
    let Err(why) = result else {
        return ExitCode::SUCCESS;
    };
    log::say(format_args!(
        "[launcher] no window with the {} renderer: {why}",
        attempt.renderer.name()
    ));
    if let Some(next) = attempt.next {
        // The next process is the launcher now.
        let exe = app::beside(update::LAUNCHER);
        match again(
            Command::new(exe)
                .env(fallback::VARIABLE, next)
                .env(AGAIN, "1"),
        ) {
            Ok(code) => return code,
            Err(e) => log::say(format_args!("[launcher] {e}")),
        }
    }
    if let Some(code) = give_up() {
        return code;
    }
    let last = SetupState::load(&data).and_then(|s| s.last_profile);
    let shown = last.as_ref().map(|name| {
        let title = ModProfile::load(&data, name).ok().and_then(|p| p.title);
        rs3_launch::names::shown(name, title.as_deref())
    });
    let profile = last.as_deref().zip(shown.as_deref());
    let text = fallback::no_window(&why, &app::beside("rs3"), profile);
    system::message("Open-R63", &text);
    ExitCode::FAILURE
}

/// Finishes or undoes what an update left. `Err`: another process went on, and ended with this.
fn settle() -> Result<Option<Before>, ExitCode> {
    let Some(folder) = app::own_folder() else {
        return Ok(None);
    };
    // The process before has done it.
    if std::env::var_os(AGAIN).is_some() {
        let from = update::awaited(folder, news::VERSION);
        return Ok(from.map(|from| Before::Updated { from }));
    }
    let settled = update::settle(folder, news::VERSION, true);
    if settled != Settled::Nothing {
        log::say(format_args!("[launcher] after an update: {settled:?}"));
    }
    match settled {
        Settled::Nothing => Ok(None),
        Settled::New { from, .. } => Ok(Some(Before::Updated { from })),
        Settled::NotBack(why) => Ok(Some(Before::NotBack(why))),
        Settled::ByHand(why) => Ok(Some(Before::ByHand(why))),
        // The old version's own file is here again.
        Settled::Undone {
            running_new: true, ..
        } => start_old().map_or(Ok(None), Err),
        Settled::Undone { to, .. } => Ok(Some(Before::Undone { to })),
    }
}

/// A new version that opens no window: the old one comes back. `None`: this is no such version.
fn give_up() -> Option<ExitCode> {
    let folder = app::own_folder()?;
    update::awaited(folder, news::VERSION)?;
    if update::give_up(folder, news::VERSION) {
        log::say("[launcher] the version before is back");
        return start_old();
    }
    // The old launcher waits, puts itself back when this one ends, and says so.
    Some(ExitCode::FAILURE)
}

fn start_old() -> Option<ExitCode> {
    let exe = app::beside(update::LAUNCHER);
    let mut old = Command::new(exe);
    old.env_remove(AGAIN).env_remove(fallback::VARIABLE);
    #[cfg(unix)]
    let started = again(&mut old);
    // This process does not wait: Windows deletes its file, which was replaced, only when it has ended.
    #[cfg(not(unix))]
    let started = old.spawn().map(|_| ExitCode::SUCCESS);
    let failed = |e| {
        log::say(format_args!(
            "[launcher] the version before does not start: {e}"
        ))
    };
    started.map_err(failed).ok()
}

/// Has a panic written in the log as well as on the terminal.
fn log_panics() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        log::note(format_args!("[launcher] {info}"));
    }));
}

/// Runs this program anew in the place of this process.
#[cfg(unix)]
fn again(cmd: &mut Command) -> std::io::Result<ExitCode> {
    use std::os::unix::process::CommandExt;
    Err(cmd.exec())
}

#[cfg(not(unix))]
fn again(cmd: &mut Command) -> std::io::Result<ExitCode> {
    let status = cmd.status()?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
