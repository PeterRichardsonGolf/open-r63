//! The programs around an update: which run from the folder now, whether the new ones start here, and the
//! start of the new launcher.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::{Failure, GAME, LAUNCHER, Stop, blocked, is_blocked, kept, program, stopped, swap};

/// A process, and the file of its program.
struct Running {
    id: u32,
    file: PathBuf,
}

/// The names of our programs that run from `folder`, but for this process and the one that started it:
/// a launcher that draws with the processor is the child of one that could not use the graphics card.
pub fn others(folder: &Path) -> Vec<String> {
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.into());
    let names = [LAUNCHER, GAME].map(program);
    let (all, parent) = running(&names);
    let own = [Some(std::process::id()), parent];
    let here = all.into_iter().filter(|r| !own.contains(&Some(r.id)));
    let here = here.filter(|r| {
        let dir = r.file.parent();
        dir.is_some_and(|d| d.canonicalize().is_ok_and(|d| d == folder))
    });
    let name = |r: Running| Some(r.file.file_name()?.to_str()?.to_string());
    here.filter_map(name).collect()
}

/// The processes of programs with these file names, and the parent of this process.
#[cfg(target_os = "linux")]
fn running(names: &[String]) -> (Vec<Running>, Option<u32>) {
    let mut all = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(id) = e.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        // Other people's processes cannot be read, and the kernel's have none.
        let Ok(file) = std::fs::read_link(e.path().join("exe")) else {
            continue;
        };
        let text = file.to_string_lossy();
        // The file was replaced while it runs.
        let file = PathBuf::from(text.strip_suffix(" (deleted)").unwrap_or(&text));
        if names.iter().any(|n| file.ends_with(n)) {
            all.push(Running { id, file });
        }
    }
    (all, Some(std::os::unix::process::parent_id()))
}

#[cfg(windows)]
fn running(names: &[String]) -> (Vec<Running>, Option<u32>) {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    /// `PROCESSENTRY32W`.
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        id: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        file: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, id: u32) -> isize;
        fn Process32FirstW(snapshot: isize, entry: *mut Entry) -> i32;
        fn Process32NextW(snapshot: isize, entry: *mut Entry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, id: u32) -> isize;
        fn QueryFullProcessImageNameW(
            process: isize,
            flags: u32,
            name: *mut u16,
            len: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const PROCESSES: u32 = 2;
    const QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    let (mut all, mut parent) = (Vec::new(), None);
    let mut entry = Entry {
        size: size_of::<Entry>() as u32,
        usage: 0,
        id: 0,
        heap: 0,
        module: 0,
        threads: 0,
        parent: 0,
        priority: 0,
        flags: 0,
        file: [0; 260],
    };
    // SAFETY: it takes two numbers and gives a handle, or -1.
    let snapshot = unsafe { CreateToolhelp32Snapshot(PROCESSES, 0) };
    if snapshot == -1 {
        return (all, parent);
    }
    // SAFETY: the handle is open, and `entry` is a PROCESSENTRY32W that says its size.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        if entry.id == std::process::id() {
            parent = Some(entry.parent);
        }
        let end = entry.file.iter().position(|c| *c == 0).unwrap_or(260);
        let name = String::from_utf16_lossy(&entry.file[..end]);
        if names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            let mut path = vec![0u16; 32 * 1024];
            let mut len = path.len() as u32;
            // SAFETY: the handle is closed again; `path` has room for `len` characters, and `len` says then
            // how many there are.
            let known = unsafe {
                let process = OpenProcess(QUERY_LIMITED_INFORMATION, 0, entry.id);
                let known = process != 0
                    && QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
                if process != 0 {
                    CloseHandle(process);
                }
                known
            };
            if known {
                let file = OsString::from_wide(&path[..len as usize]).into();
                all.push(Running { id: entry.id, file });
            }
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the handle is open, and nobody uses it any more.
    unsafe { CloseHandle(snapshot) };
    (all, parent)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn running(_: &[String]) -> (Vec<Running>, Option<u32>) {
    (Vec::new(), None)
}

/// How long a program has to say its version. Security software may look at it first.
const SAYS: Duration = Duration::from_secs(60);

/// Starts the program `name` in `folder`, where it waits for its place, and checks that it is of `version`.
pub(super) fn says_version(
    folder: &Path,
    name: &str,
    version: &str,
    stop: &Stop,
) -> Result<(), Failure> {
    let file = program(name);
    let mut cmd = Command::new(folder.join(&file));
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = spawn(&mut cmd).map_err(|e| Failure::Kept(not_started(&file, version, &e)))?;
    let begun = Instant::now();
    let ended = loop {
        let result = match child.try_wait() {
            Ok(None) if begun.elapsed() >= SAYS => Err(kept(format!(
                "The {file} of {version} did not answer, so it was not put in place."
            ))),
            Ok(None) => stopped(stop).map(|()| None),
            Ok(Some(status)) => Ok(Some(status)),
            Err(e) => Err(Failure::Kept(not_started(&file, version, &e))),
        };
        match result {
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Ok(Some(status)) => break status,
            Err(why) => {
                end(&mut child);
                return Err(why);
            }
        }
    };
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.by_ref().take(1000).read_to_string(&mut said);
    }
    if !ended.success() {
        return Err(Failure::Kept(format!(
            "The {file} of {version} does not run on this system ({ended}), so it was not put in place."
        )));
    }
    if !said.starts_with(&format!("{name} {version} (")) {
        return Err(Failure::Kept(format!(
            "The {file} of {version} says that it is another version, so it was not put in place."
        )));
    }
    Ok(())
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn(cmd: &mut Command) -> io::Result<Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            // The file was written a moment ago, and a process that another thread starts has it open
            // for a moment too.
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

fn not_started(file: &str, version: &str, e: &io::Error) -> String {
    let refused = e.kind() == io::ErrorKind::PermissionDenied && cfg!(windows);
    // It was there: it was unpacked, or moved here, a moment ago.
    let gone = e.kind() == io::ErrorKind::NotFound && cfg!(windows);
    if gone {
        blocked(file, "took away")
    } else if refused || is_blocked(e) {
        blocked(file, "blocked")
    } else {
        format!("The {file} of {version} does not start on this system ({e}).")
    }
}

/// Set for a launcher that goes on in the place of one that could not open its window: that one has called
/// [`super::settle`].
pub const AGAIN: &str = "OPEN_R63_AGAIN";

/// Starts the launcher of `version`, which is in its place, and waits until its window is open. Returns why it is not, and then the process
/// has ended.
pub(super) fn open_new(folder: &Path, version: &str, patience: Duration) -> Option<String> {
    let file = program(LAUNCHER);
    let mut cmd = Command::new(folder.join(&file));
    cmd.env_remove(AGAIN);
    alone(&mut cmd);
    let mut child = match spawn(&mut cmd) {
        Ok(child) => child,
        Err(e) => return Some(not_started(&file, version, &e)),
    };
    let begun = Instant::now();
    let how: Option<ExitStatus> = loop {
        // Asked first: the player may close the new window at once, and it is marked as open before its end.
        let ended = child.try_wait();
        if swap::is_open(folder) {
            return None;
        }
        match ended {
            Ok(Some(status)) => break Some(status),
            _ if begun.elapsed() >= patience => break None,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    end(&mut child);
    Some(match how {
        Some(status) => format!("{version} ended before its window opened ({status})."),
        None => format!("{version} did not open its window."),
    })
}

/// The process gets nothing of this one but the environment and the working folder.
fn alone(cmd: &mut Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(which: u32) -> isize;
            fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
        }
        const INHERIT: u32 = 1;
        // Input, output and errors: whoever started this process may have given it pipes for them, which
        // every process that it starts would hold open. All that Rust opens is not handed on.
        for which in [-10i32, -11, -12] {
            // SAFETY: two calls with numbers. A handle that is none is refused.
            unsafe {
                SetHandleInformation(GetStdHandle(which as u32), INHERIT, 0);
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: one system call, which only marks open files; it allocates nothing and takes no lock.
        unsafe {
            cmd.pre_exec(|| {
                // Libraries may have opened files without the mark. An old kernel does not know the call.
                libc::syscall(
                    libc::SYS_close_range,
                    3,
                    libc::c_uint::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                );
                Ok(())
            });
        }
    }
}
