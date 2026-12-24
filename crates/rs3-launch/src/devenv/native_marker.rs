//! Finds out that a native run ended without a word. Native code can end the process in ways that
//! no handler sees (a stack that is not there, security software). So such a run leaves a file that
//! it takes away at its end; one that is left behind is a death, and the next run uses the
//! translator. After the second death with the same program and the same Windows the translator stays.
//!
//! A run holds a lock on its file, so a game that still runs is not taken for a dead one.

use std::fs::{File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a death is remembered for: something else gets a new chance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// Our version and build.
    pub program: String,
    /// The build number of Windows; empty elsewhere.
    pub windows: String,
}

impl Key {
    pub fn here(program: &str) -> Self {
        Self { program: program.into(), windows: windows_build() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    LastRunDied,
    StayWithTranslator { deaths: u32 },
}

impl Verdict {
    /// Why the translator runs the game.
    pub fn reason(self) -> Option<String> {
        match self {
            Self::Go => None,
            Self::LastRunDied => Some("the last run in direct mode ended without a report".into()),
            Self::StayWithTranslator { deaths } => {
                Some(format!("direct mode ended {deaths} times without a report on this computer"))
            }
        }
    }
}

/// The deaths so far.
#[derive(Serialize, Deserialize)]
struct Deaths {
    #[serde(flatten)]
    key: Key,
    deaths: u32,
}

const DEATHS: &str = "native-deaths.json";
const START: &str = "native-run-";
const END: &str = ".mark";

/// The marker files in `data`.
fn markers(data: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(data) else { return Vec::new() };
    let is_one = |p: &PathBuf| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(START) && n.ends_with(END))
    };
    dir.flatten().map(|e| e.path()).filter(is_one).collect()
}

/// Counts each marker that a dead run left behind, once, and says what the next run may do.
pub fn check(data: &Path, key: &Key) -> Verdict {
    let file = data.join(DEATHS);
    // A damaged file stands for one death: something was written there.
    let (mut deaths, damaged) = match std::fs::read(&file) {
        Ok(b) => match serde_json::from_slice::<Deaths>(&b) {
            Ok(d) => (if d.key == *key { d.deaths } else { 0 }, false),
            Err(_) => (1, true),
        },
        Err(_) => (0, false),
    };
    let mut dead = Vec::new();
    let mut new = u32::from(damaged);
    for path in markers(data) {
        let Ok(mut f) = File::options().read(true).write(true).open(&path) else {
            // It cannot be told whose it is.
            new += 1;
            deaths += 1;
            continue;
        };
        match f.try_lock() {
            Err(TryLockError::WouldBlock) => continue, // that game still runs
            Err(TryLockError::Error(_)) | Ok(()) => {}
        }
        let mut text = Vec::new();
        let _ = f.read_to_end(&mut text);
        // Cut short: the run died as it wrote it.
        if serde_json::from_slice::<Key>(&text).map_or(true, |k| k == *key) {
            new += 1;
            deaths += 1;
        }
        dead.push(path);
    }
    if new > 0 {
        // The count first: when it cannot be kept the marker stays, and says so again.
        if write_whole(&file, &Deaths { key: key.clone(), deaths }).is_err() {
            return Verdict::LastRunDied;
        }
    }
    for path in dead {
        let _ = std::fs::remove_file(path);
    }
    match (deaths, new) {
        (2.., _) => Verdict::StayWithTranslator { deaths },
        (_, 1..) => Verdict::LastRunDied,
        _ => Verdict::Go,
    }
}

fn write_whole(file: &Path, deaths: &Deaths) -> io::Result<()> {
    let part = file.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&part, serde_json::to_vec(deaths)?)
        .and_then(|()| std::fs::rename(&part, file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
}

/// The player chose again: the deaths so far do not count.
pub fn forget(data: &Path) {
    let _ = std::fs::remove_file(data.join(DEATHS));
    for path in markers(data) {
        if File::open(&path).is_ok_and(|f| f.try_lock().is_ok()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The file of this run. It has no `Drop`: a panic must not look like a clean end.
#[must_use = "a run that ends well has to say so"]
pub struct Marker {
    path: PathBuf,
    _locked: File,
}

impl Marker {
    /// It is on the disk when this returns, so not even a power cut looks like a clean end.
    pub fn write(data: &Path, key: &Key) -> io::Result<Self> {
        std::fs::create_dir_all(data)?;
        let path = data.join(format!("{START}{}{END}", std::process::id()));
        let mut f = File::options().read(true).write(true).create(true).truncate(true).open(&path)?;
        // Without a lock a second game would count this one as dead: then no direct mode.
        let written = f
            .try_lock()
            .map_err(io::Error::from)
            .and_then(|()| f.write_all(&serde_json::to_vec(key)?))
            .and_then(|()| f.sync_all());
        if let Err(e) = written {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        Ok(Self { path, _locked: f })
    }

    /// The run ended in a way that the player or a crash bundle can tell.
    pub fn finish(self) {
        let _ = std::fs::remove_file(self.path);
    }
}

#[cfg(windows)]
fn windows_build() -> String {
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        text: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(v: *mut Version) -> i32;
    }
    let mut v = Version { size: size_of::<Version>() as u32, major: 0, minor: 0, build: 0, platform: 0, text: [0; 128] };
    // SAFETY: the struct is the one the call fills, and says its own size.
    unsafe { RtlGetVersion(&mut v) };
    format!("{}.{}.{}", v.major, v.minor, v.build)
}

#[cfg(not(windows))]
fn windows_build() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(program: &str) -> Key {
        Key { program: program.into(), windows: "10.0.1".into() }
    }

    /// A run that dies: its lock goes, its file stays.
    fn die(data: &Path, key: &Key) {
        drop(Marker::write(data, key).unwrap());
    }

    #[test]
    fn a_death_counts_once_and_the_second_stays() {
        let d = tempfile::tempdir().unwrap();
        let (d, k) = (d.path(), key("a"));
        assert_eq!(check(d, &k), Verdict::Go);
        die(d, &k);
        assert_eq!(check(d, &k), Verdict::LastRunDied);
        assert_eq!(check(d, &k), Verdict::Go);
        Marker::write(d, &k).unwrap().finish();
        assert_eq!(check(d, &k), Verdict::Go, "a good run in between");
        die(d, &k);
        for _ in 0..2 {
            assert_eq!(check(d, &k), Verdict::StayWithTranslator { deaths: 2 });
        }
        assert_eq!(check(d, &key("b")), Verdict::Go, "another program");
        assert_eq!(check(d, &Key { windows: "10.0.2".into(), ..k.clone() }), Verdict::Go, "another Windows");
        assert_eq!(check(d, &k), Verdict::StayWithTranslator { deaths: 2 });
        forget(d);
        assert_eq!(check(d, &k), Verdict::Go);
    }

    #[test]
    fn a_death_of_another_program_does_not_count() {
        let d = tempfile::tempdir().unwrap();
        die(d.path(), &key("old"));
        assert_eq!(check(d.path(), &key("new")), Verdict::Go);
        assert!(markers(d.path()).is_empty());
    }

    #[test]
    fn a_game_that_still_runs_is_not_dead() {
        let d = tempfile::tempdir().unwrap();
        let running = Marker::write(d.path(), &key("a")).unwrap();
        assert_eq!(check(d.path(), &key("a")), Verdict::Go);
        forget(d.path());
        assert_eq!(markers(d.path()).len(), 1);
        running.finish();
        assert!(markers(d.path()).is_empty());
    }

    #[test]
    fn damaged_files_count_as_one_death() {
        let (d, k) = (tempfile::tempdir().unwrap(), key("a"));
        std::fs::write(d.path().join(DEATHS), b"{\"prog").unwrap();
        assert_eq!(check(d.path(), &k), Verdict::LastRunDied);
        assert_eq!(check(d.path(), &k), Verdict::Go);
        std::fs::write(d.path().join("native-run-1.mark"), b"").unwrap();
        assert_eq!(check(d.path(), &k), Verdict::StayWithTranslator { deaths: 2 });
    }

    #[test]
    fn a_folder_that_cannot_be_written_gives_no_marker() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a file");
        std::fs::write(&file, b"").unwrap();
        assert!(Marker::write(&file, &key("a")).is_err());
    }

    #[test]
    fn a_count_that_cannot_be_kept_keeps_the_marker() {
        let (d, k) = (tempfile::tempdir().unwrap(), key("a"));
        die(d.path(), &k);
        std::fs::create_dir(d.path().join(DEATHS)).unwrap();
        for _ in 0..2 {
            assert_eq!(check(d.path(), &k), Verdict::LastRunDied);
        }
    }

    #[test]
    fn this_system_has_a_key() {
        let k = Key::here("1");
        assert_eq!(k.windows.is_empty(), !cfg!(windows), "{k:?}");
        assert!(!k.windows.ends_with(".0"), "{k:?}");
    }
}
