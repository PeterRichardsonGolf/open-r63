//! What the file layer asks the disk, and what the guest asks the file layer, counted and timed by
//! kind. A question costs a microsecond on Linux and a file opened and closed on Windows, past
//! whatever watches the disk there: thousands of them were most of a start.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Ask {
    // Questions to the disk.
    Exists,
    Facts,
    List,
    // Calls of the guest, with the questions they led to.
    Lookup,
    Search,
    Open,
    Close,
    Attributes,
    Ini,
    ModuleName,
}

const NAMES: [&str; 10] =
    ["exists", "facts", "list", "lookup", "search", "open", "close", "attributes", "ini", "module_name"];

static COUNTS: [(AtomicU64, AtomicU64); NAMES.len()] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; NAMES.len()];

/// `f`, counted as one `kind`.
pub(crate) fn timed<T>(kind: Ask, f: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let r = f();
    let (n, ns) = &COUNTS[kind as usize];
    n.fetch_add(1, Relaxed);
    ns.fetch_add(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX), Relaxed);
    r
}

/// Every kind so far: its name, how often, and the nanoseconds. `exists` (is it there), `facts`
/// (size, time, file or folder) and `list` (a folder) are questions to the disk; the others are
/// the guest's calls, with those questions in them.
pub fn snapshot() -> [(&'static str, u64, u64); NAMES.len()] {
    std::array::from_fn(|i| (NAMES[i], COUNTS[i].0.load(Relaxed), COUNTS[i].1.load(Relaxed)))
}

#[cfg(test)]
thread_local! {
    /// The paths this thread asked the disk for.
    pub(super) static ASKED: std::cell::RefCell<Vec<std::path::PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn disk<T>(kind: Ask, p: &Path, f: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    ASKED.with_borrow_mut(|a| a.push(p.to_owned()));
    let _ = p;
    timed(kind, f)
}

pub(super) fn exists(p: &Path) -> bool {
    disk(Ask::Exists, p, || p.exists())
}

pub(super) fn is_dir(p: &Path) -> bool {
    disk(Ask::Facts, p, || p.is_dir())
}

pub(super) fn facts(p: &Path) -> Option<std::fs::Metadata> {
    disk(Ask::Facts, p, || std::fs::metadata(p).ok())
}

pub(super) fn list(p: &Path) -> std::io::Result<Vec<std::fs::DirEntry>> {
    disk(Ask::List, p, || Ok(std::fs::read_dir(p)?.flatten().collect()))
}

/// What one question tells of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum There {
    /// It is there, and whether it is a folder.
    Is(bool),
    /// In no spelling: only Windows looks for a name in any case.
    #[cfg_attr(not(windows), allow(dead_code))]
    No,
    /// Not so spelled, or the disk could not say: a link that leads nowhere, no rights.
    Unsure,
}

/// Whether `p` is there, and then whether it is a folder: one question, through a link.
pub(super) fn kind(p: &Path) -> There {
    disk(Ask::Exists, p, || {
        #[cfg(windows)]
        if let Some(answer) = quick(p) {
            return answer;
        }
        std::fs::metadata(p).map_or(There::Unsure, |m| There::Is(m.is_dir()))
    })
}

/// [`kind`] from the attributes alone, for which Windows need not open the file. `None` when they
/// do not settle it: a link, a long path, an error of another kind.
#[cfg(windows)]
#[allow(unsafe_code)]
fn quick(p: &Path) -> Option<There> {
    use std::os::windows::ffi::OsStrExt;
    const MAX_PATH: usize = 260;
    const INVALID: u32 = u32::MAX;
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    const FILE_NOT_FOUND: i32 = 2;
    const PATH_NOT_FOUND: i32 = 3;
    unsafe extern "system" {
        fn GetFileAttributesW(name: *const u16) -> u32;
    }
    // Its length counts in full, and a headless run's folder is given from the current one.
    let full = if p.is_absolute() { None } else { Some(std::path::absolute(p).ok()?) };
    let p = full.as_deref().unwrap_or(p);
    let name: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    if name.len() > MAX_PATH || name[..name.len() - 1].contains(&0) {
        return None;
    }
    // SAFETY: `name` ends in a zero and lives through the call, which only reads it.
    let attributes = unsafe { GetFileAttributesW(name.as_ptr()) };
    if attributes == INVALID {
        let gone = [FILE_NOT_FOUND, PATH_NOT_FOUND].map(Some).contains(&std::io::Error::last_os_error().raw_os_error());
        return gone.then_some(There::No);
    }
    (attributes & REPARSE_POINT == 0).then_some(There::Is(attributes & DIRECTORY != 0))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_the_current_folder_is_settled_by_the_quick_question() {
        // Tests run in the crate's folder.
        assert_eq!(quick(Path::new("src")), Some(There::Is(true)));
        assert_eq!(quick(Path::new("Cargo.toml")), Some(There::Is(false)));
        assert_eq!(quick(Path::new("src/no such file")), Some(There::No));
        assert_eq!(quick(Path::new("no such folder/file")), Some(There::No));
        assert_eq!(quick(Path::new(&"a".repeat(250))), None);
    }
}
