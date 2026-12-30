//! Which engine runs the game's code: the translator (JIT) or native execution, chosen by
//! `exec` in `settings.toml` (`auto` or `safe`) and, over it, `RS3_EXEC` (`jit`; `native`; `auto`,
//! the default on Linux and Windows x86-64; elsewhere `jit` is). A native choice the machine cannot honour
//! falls back to the JIT with the reason, which the session log and telemetry carry.

use x86_jit::ExecMode;
use x86_jit::native::NativeUnavailable;

/// What the player (or a test) asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Jit,
    Native,
    Auto,
}

/// `RS3_EXEC` from the environment, else the player's setting; see [`choice`].
pub fn choice_from_env(setting: ExecSetting) -> Choice {
    choice(std::env::var("RS3_EXEC").ok().as_deref(), setting)
}

/// What `RS3_EXEC` (`env`) asks for, or else `setting`. An empty or unknown value (which is logged)
/// asks for nothing.
pub fn choice(env: Option<&str>, setting: ExecSetting) -> Choice {
    match (asked(env), setting) {
        (Some(c), _) => c,
        (None, ExecSetting::Safe) => Choice::Jit,
        (None, ExecSetting::Auto) => DEFAULT_CHOICE,
    }
}

/// The backend when neither `RS3_EXEC` nor the setting says otherwise: native where the machine allows
/// it on Linux (since 2026-12-09) and Windows (since 2026-12-28) x86-64, elsewhere the JIT.
pub const DEFAULT_CHOICE: Choice = if cfg!(all(target_arch = "x86_64", any(target_os = "linux", windows))) {
    Choice::Auto
} else {
    Choice::Jit
};

/// The value of `RS3_EXEC`, in capitals or not. `None`: it asks for nothing, and the setting counts.
pub fn asked(env: Option<&str>) -> Option<Choice> {
    match env?.to_ascii_lowercase().as_str() {
        "jit" => Some(Choice::Jit),
        "native" => Some(Choice::Native),
        "auto" => Some(Choice::Auto),
        "" => None,
        other => {
            eprintln!("[backend] RS3_EXEC={other:?} is not jit, native or auto: ignored");
            None
        }
    }
}

/// The backend to run and, when native was wanted but refused, why.
pub fn pick(choice: Choice, probe: Result<(), NativeUnavailable>) -> (ExecMode, Option<String>) {
    match (choice, probe) {
        (Choice::Jit, _) => (ExecMode::Jit, None),
        (Choice::Native | Choice::Auto, Ok(())) => (ExecMode::Native, None),
        (Choice::Native | Choice::Auto, Err(e)) => (ExecMode::Jit, Some(e.to_string())),
    }
}

/// `RS3_EXEC_REQUIRE=1`: the run wants the backend it asked for (the both-mode test runner,
/// `tools/test-native.sh`). A native choice the machine refused is then an error, not a silent
/// JIT run that would pass a native test. `auto` counts as a native choice, so on Linux and Windows
/// x86-64 `RS3_EXEC_REQUIRE=1` without `RS3_EXEC` fails on a machine that refuses native.
pub fn check_required(choice: Choice, why: Option<&str>, require: bool) -> Result<(), String> {
    match (choice, why) {
        (Choice::Native | Choice::Auto, Some(w)) if require => Err(format!(
            "RS3_EXEC_REQUIRE=1: native execution was asked for but refused ({w})"
        )),
        _ => Ok(()),
    }
}

use std::path::Path;
use std::sync::Mutex;

use crate::devenv::native_marker::{self, Marker};
use crate::settings::ExecSetting;

use guest_mem::GuestMemory;
use x86_jit::Machine;
use x86_jit::native::{CpuidMode, NativeOptions};

/// Whether the guest's `rdtsc` reads the guest clock natively: `RS3_NATIVE_TSC=virtual` or `real`
/// decide; unset (or `auto`), a run with a virtual clock (`RS3_FIXED_FPS`) gets it. A timing run
/// that fixes the frame rate only for repeatability (a bench) sets `real`: every trapped read
/// costs a signal.
pub fn virtual_tsc(env: Option<&str>, virtual_clock: bool) -> bool {
    match env.map(str::to_ascii_lowercase).as_deref() {
        Some("virtual") => true,
        Some("real") => false,
        None | Some("auto") => virtual_clock,
        Some(other) => {
            eprintln!("[backend] RS3_NATIVE_TSC={other:?} is not auto, virtual or real: auto");
            virtual_clock
        }
    }
}

/// `RS3_NATIVE_CPUID` (`patch`, `faulting`, `real`; unset or `auto`: faulting where offered, else
/// patched sites) and whether the guest's `rdtsc` reads the guest clock ([`virtual_tsc`]).
pub fn native_options(cpuid: Option<&str>, virtual_tsc: bool) -> NativeOptions {
    let cpuid = match cpuid.map(str::to_ascii_lowercase).as_deref() {
        Some("patch" | "patched") => Some(CpuidMode::Patched),
        Some("faulting") => Some(CpuidMode::Faulting),
        Some("real") => Some(CpuidMode::Real),
        None | Some("auto") => None,
        Some(other) => {
            eprintln!("[backend] RS3_NATIVE_CPUID={other:?} is not auto, faulting, patch or real: auto");
            None
        }
    };
    NativeOptions { cpuid, virtual_tsc }
}

/// Why the running game's native start was refused (`None`: not refused, or not asked for).
static FALLBACK: Mutex<Option<String>> = Mutex::new(None);
/// Crossings and frame count at the last [`exec_json`], for the per-frame rate.
static LAST: Mutex<(u64, u64)> = Mutex::new((0, 0));

/// Whether `rs3 <command>` with this `RS3_EXEC` should take the guest's low 4 GiB before anything
/// else runs in the process: a game run that may be native.
pub fn wants_memory_first(command: Option<&std::ffi::OsStr>, exec: Option<&str>) -> bool {
    let native = match exec.map(str::to_ascii_lowercase).as_deref() {
        Some("native" | "auto") => true,
        Some("jit") => false,
        _ => DEFAULT_CHOICE != Choice::Jit,
    };
    native && command.is_some_and(|c| c == "play")
}

/// Why [`hold_guest_memory`] could not take the memory.
static NOT_HELD: Mutex<Option<String>> = Mutex::new(None);

/// The first thing `rs3` does. Windows puts drivers, libraries and heaps anywhere below 4 GiB, so
/// a run that may be native takes that memory before they come; [`new_machine`] uses it or gives
/// it back. A failure is no error here: the translator then runs the game and says why. Linux
/// needs none of this.
pub fn hold_guest_memory() {
    #[cfg(windows)]
    if wants_memory_first(std::env::args_os().nth(1).as_deref(), std::env::var("RS3_EXEC").ok().as_deref())
        && let Err(e) = guest_mem::hold_identity()
    {
        *NOT_HELD.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
    }
}

/// What [`pick`] chose, unless native was chosen and its memory could not be held.
pub fn with_memory(picked: (ExecMode, Option<String>), not_held: Option<String>) -> (ExecMode, Option<String>) {
    match (picked, not_held) {
        ((ExecMode::Native, _), Some(why)) => (ExecMode::Jit, Some(why)),
        (picked, _) => picked,
    }
}

/// Address ranges the stock game cannot do without: `(start, length, what for)`. The libraries at
/// their preferred places (those that all want `0x10000000` settle around it), the main program, the
/// first thread's stack and thread block, and native mode's own pages.
pub const NEEDED: &[(u32, u32, &str)] = &[
    (0x000F_0000, 0x11_0000, "the main stack"), // with its spare, see `stack_guard.rs`
    (0x0040_0000, 0x1_1000, "the main program"),
    (0x1000_0000, 0x10_0000, "the game's small libraries"),
    (0x1010_0000, 0x17_9000, "Core.dll"),
    (0x1030_0000, 0x4E_C000, "Engine.dll"),
    (0x1100_0000, 0x5_B000, "Window.dll"),
    (0x1110_0000, 0x2_6000, "WinDrv.dll"),
    (0x3000_0000, 0x7_2000, "binkw32.dll"),
    (0x7800_0000, 0x4_4000, "MSVCRT.dll"),
    (0x7C34_0000, 0x5_6000, "msvcr71.dll"),
    (0x7C3A_0000, 0x7_B000, "msvcp71.dll"),
    (0x7FFD_E000, 0x1000, "the thread block"),
    (0xFFFF_0000, 0x1_0000, "native mode's own pages"),
];

/// Why the game cannot run natively when something else holds a range it needs: what needs it, where,
/// and who holds it. `taken` is `(start, length, holder)`.
pub fn first_taken<'a>(
    needed: &[(u32, u32, &str)],
    taken: impl IntoIterator<Item = (u32, u32, &'a str)>,
) -> Option<String> {
    let end = |start: u32, len: u32| u64::from(start) + u64::from(len);
    taken.into_iter().filter(|t| t.1 > 0).find_map(|(at, len, holder)| {
        let (start, _, what) =
            needed.iter().find(|&&(s, l, _)| l > 0 && u64::from(s) < end(at, len) && u64::from(at) < end(s, l))?;
        let first = at.max(*start);
        Some(format!("the memory at 0x{first:08x}, which is for {what}, is taken by {holder}"))
    })
}

/// A native machine that has shown that it works here; an error leaves nothing reserved.
fn native_machine(opts: NativeOptions) -> Result<Machine, String> {
    // Reserves on Windows too, if nobody did before; the ranges are known from here on.
    let mem = GuestMemory::new_identity().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let taken = guest_mem::taken_ranges();
        if let Some(why) = first_taken(NEEDED, taken.iter().map(|t| (t.start, t.len, t.holder.as_str()))) {
            return Err(why);
        }
    }
    let mut m = Machine::new_native_with(mem, opts).map_err(|e| e.to_string())?;
    m.native_self_test().map_err(|e| e.to_string())?;
    Ok(m)
}

/// The machine for a game run as `choice` asks, falling back to the JIT (with the reason, also
/// logged) when the native start is refused or fails.
pub fn new_machine(choice: Choice, opts: NativeOptions) -> (Machine, Option<String>) {
    machine_unless(choice, opts, None)
}

/// [`new_machine`], but with the translator when the last native run died without a report (see
/// [`native_marker`]). The marker is for the caller to finish; there is none for the translator, a
/// run without a data folder, or one that asked for `native` by name or refuses anything else. `mark` turns it on.
pub fn marked_machine(
    choice: Choice,
    opts: NativeOptions,
    data: Option<&Path>,
    program: &str,
    mark: bool,
) -> (Machine, Option<String>, Option<Marker>) {
    let Some(data) = data.filter(|_| mark && choice == Choice::Auto && !required()) else {
        let (m, why) = new_machine(choice, opts);
        return (m, why, None);
    };
    let key = native_marker::Key::here(program);
    let (stop, marker) = match native_marker::check(data, &key).reason() {
        Some(why) => (Some(why), None),
        None => match Marker::write(data, &key) {
            Ok(m) => (None, Some(m)),
            // It could die without anybody knowing.
            Err(e) => (Some(format!("no note of the run can be kept in {}: {e}", data.display())), None),
        },
    };
    let (m, why) = machine_unless(choice, opts, stop);
    if m.exec_mode() == ExecMode::Native {
        return (m, why, marker);
    }
    marker.into_iter().for_each(Marker::finish);
    (m, why, None)
}

/// Whether native runs are marked: on Windows, and in the test of it.
pub fn marks_native() -> bool {
    cfg!(windows) || std::env::var("RS3_NATIVE_MARKER").as_deref() == Ok("1")
}

/// A run that gets no native mode is an error (for tests).
fn required() -> bool {
    std::env::var("RS3_EXEC_REQUIRE").as_deref() == Ok("1")
}

/// `stop` is a reason to use the translator whatever the machine can do.
fn machine_unless(choice: Choice, opts: NativeOptions, stop: Option<String>) -> (Machine, Option<String>) {
    let probe = if choice == Choice::Jit { Ok(()) } else { x86_jit::native::probe() };
    let not_held = stop.or_else(|| NOT_HELD.lock().unwrap_or_else(|p| p.into_inner()).clone());
    let (mode, mut why) = with_memory(pick(choice, probe), not_held);
    if mode == ExecMode::Native {
        match native_machine(opts) {
            Ok(m) => {
                eprintln!(
                    "[backend] guest code runs natively (32-bit compatibility mode); cpuid {}, tsc {}",
                    m.native_cpuid_mode().map_or("-", CpuidMode::as_str),
                    m.native_tsc().unwrap_or("-"),
                );
                *FALLBACK.lock().unwrap_or_else(|p| p.into_inner()) = None;
                *LAST.lock().unwrap_or_else(|p| p.into_inner()) = (0, 0);
                return (m, None);
            }
            Err(e) => why = Some(e),
        }
    }
    if let Some(w) = &why {
        eprintln!("[backend] native execution refused, the JIT runs the game: {w}");
    }
    if let Err(e) = check_required(choice, why.as_deref(), required()) {
        panic!("{e}");
    }
    *FALLBACK.lock().unwrap_or_else(|p| p.into_inner()) = why.clone();
    *LAST.lock().unwrap_or_else(|p| p.into_inner()) = (0, 0);
    #[cfg(windows)]
    guest_mem::drop_held_identity();
    let m = Machine::new(GuestMemory::new().expect("guest address space")).expect("machine");
    (m, why)
}

/// The `n` most-called imports so far as `(dll!name, calls)`, most first.
pub fn top_thunks(m: &Machine, n: usize) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = m
        .import_calls()
        .into_iter()
        .map(|(dll, name, calls)| (format!("{dll}!{name}"), calls))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

/// The F10 panel's backend line (see [`panel_line`]).
pub fn panel_text(
    backend: &str,
    fallback: Option<&str>,
    per_frame: f64,
    cpuid: Option<&str>,
    tsc: Option<&str>,
    top: &[(String, u64)],
) -> String {
    if backend != "native" {
        return match fallback {
            Some(w) => format!("exec: {backend} (native refused: {w})"),
            None => format!("exec: {backend}"),
        };
    }
    let top: Vec<String> = top.iter().map(|(n, c)| format!("{n} {c}")).collect();
    format!(
        "exec: native, {per_frame:.0} crossings/frame, cpuid {}, tsc {}; top: {}",
        cpuid.unwrap_or("-"),
        tsc.unwrap_or("-"),
        top.join(", ")
    )
}

/// Crossings and frame count at the last [`panel_line`].
static LAST_PANEL: Mutex<(u64, u64)> = Mutex::new((0, 0));

/// The F10 panel's line: the backend (`native`, or `jit` and why native was refused), crossings
/// per frame since the last line, and the 5 most-called imports.
pub fn panel_line(m: &Machine, frame: u64) -> String {
    let crossings = m.crossings();
    let mut last = LAST_PANEL.lock().unwrap_or_else(|p| p.into_inner());
    let frames = frame.saturating_sub(last.1);
    let per_frame = if frames == 0 { 0.0 } else { crossings.saturating_sub(last.0) as f64 / frames as f64 };
    *last = (crossings, frame);
    let native = m.exec_mode() == ExecMode::Native;
    let fallback = FALLBACK.lock().unwrap_or_else(|p| p.into_inner()).clone();
    panel_text(
        name(m.exec_mode()),
        fallback.as_deref(),
        per_frame,
        m.native_cpuid_mode().map(CpuidMode::as_str),
        m.native_tsc(),
        &if native { top_thunks(m, 5) } else { Vec::new() },
    )
}

/// How the logs and the status files call it.
pub fn name(mode: ExecMode) -> &'static str {
    match mode {
        ExecMode::Native => "native",
        ExecMode::Jit => "jit",
    }
}

/// `live.json`'s `exec`: the backend, why native was refused, crossings so far and per frame
/// since the last call.
pub fn exec_json(m: &Machine, frame: u64) -> serde_json::Value {
    let crossings = m.crossings();
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    let frames = frame.saturating_sub(last.1);
    let per_frame = if frames == 0 { 0.0 } else { crossings.saturating_sub(last.0) as f64 / frames as f64 };
    *last = (crossings, frame);
    serde_json::json!({
        "backend": name(m.exec_mode()),
        "fallback_reason": *FALLBACK.lock().unwrap_or_else(|p| p.into_inner()),
        "crossings": crossings,
        "crossings_per_frame": per_frame,
        "top_thunks": top_thunks(m, 20)
            .into_iter()
            .map(|(name, calls)| serde_json::json!({ "name": name, "calls": calls }))
            .collect::<Vec<_>>(),
        "cpuid": m.native_cpuid_mode().map(CpuidMode::as_str),
        "tsc": m.native_tsc(),
        "x87_top_nonzero": m.native_x87_top_nonzero(),
        "tsc_traps": x86_jit::native::virtual_tsc_reads(),
    })
}
