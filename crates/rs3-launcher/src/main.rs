//! `open-r63`: the launcher.

// No console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

use rs3_launch::launcher::log;
use rs3_launch::modprofile::ModProfile;
use rs3_launch::setup::state::SetupState;
use rs3_launcher::{app, fallback, news, single, system};

fn main() -> ExitCode {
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
    let Some(mut first) = single::claim(&data) else {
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
        Some(why) => Err(why.to_string()),
        None => {
            let ran = app::run(&data, attempt.renderer, &mut first);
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
        drop(first);
        match std::env::current_exe()
            .and_then(|exe| again(Command::new(exe).env(fallback::VARIABLE, next)))
        {
            Ok(code) => return code,
            Err(e) => log::say(format_args!("[launcher] {e}")),
        }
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
