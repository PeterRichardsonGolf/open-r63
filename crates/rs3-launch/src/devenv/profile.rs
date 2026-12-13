//! `rs3 play --cpu-profile`: the same run under `samply`, with the JIT's perf map so translated
//! guest code shows up by guest address.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `samply record --save-only -o <out> -- <exe> <args without --cpu-profile>`, with
/// `RS3_PERF_MAP=1`.
pub fn profile_command(exe: &Path, args: &[OsString], out: &Path, samply: &Path) -> Command {
    let mut c = Command::new(samply);
    c.args(["record", "--save-only", "-o"]);
    c.arg(out);
    c.arg("--");
    c.arg(exe);
    c.args(args.iter().filter(|a| *a != "--cpu-profile"));
    c.env("RS3_PERF_MAP", "1");
    c
}

/// `samply` on `PATH`, else in `$CARGO_HOME/bin` (default `$HOME/.cargo/bin`).
pub fn find_samply() -> Option<PathBuf> {
    find_samply_in(|k| std::env::var_os(k))
}

/// [`find_samply`] over any environment.
pub fn find_samply_in(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let on_path = env("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join("samply")).collect::<Vec<_>>())
        .unwrap_or_default();
    let cargo = env("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".cargo")))
        .map(|c| c.join("bin/samply"));
    on_path.into_iter().chain(cargo).find(|p| p.is_file())
}

/// Why the kernel may refuse to profile (for the error message).
pub fn paranoid_note() -> String {
    match std::fs::read_to_string("/proc/sys/kernel/perf_event_paranoid") {
        Ok(v) => format!(
            "kernel.perf_event_paranoid is {} (samply needs 1 or lower: `echo 1 | sudo tee /proc/sys/kernel/perf_event_paranoid`, until reboot)",
            v.trim()
        ),
        Err(_) => "kernel.perf_event_paranoid is unreadable".into(),
    }
}
