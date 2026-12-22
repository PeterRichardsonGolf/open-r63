//! `open-r63`: the launcher.

// No console window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, ExitCode};

use rs3_launch::setup::state::SetupState;
use rs3_launcher::{app, fallback, single, system};

fn main() -> ExitCode {
    let data = rs3_launch::devenv::data_dir();
    let Some(mut first) = single::claim(&data) else {
        return ExitCode::SUCCESS;
    };
    let variable = std::env::var(fallback::VARIABLE).ok();
    let attempt = fallback::attempt(variable.as_deref());
    let result = match attempt.fail {
        Some(why) => Err(why.to_string()),
        None => app::run(&data, attempt.renderer, &mut first).map_err(|e| e.to_string()),
    };
    let Err(why) = result else {
        return ExitCode::SUCCESS;
    };
    eprintln!(
        "[launcher] no window with the {} renderer: {why}",
        attempt.renderer.name()
    );
    if let Some(next) = attempt.next {
        // The next process is the launcher now.
        drop(first);
        match std::env::current_exe()
            .and_then(|exe| again(Command::new(exe).env(fallback::VARIABLE, next)))
        {
            Ok(code) => return code,
            Err(e) => eprintln!("[launcher] {e}"),
        }
    }
    let last = SetupState::load(&data).and_then(|s| s.last_profile);
    let text = fallback::no_window(&why, &app::beside("rs3"), last.as_deref());
    system::message("Open-R63", &text);
    ExitCode::FAILURE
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
