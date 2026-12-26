//! Finds out that a native run ended without a word. Native code can end the process in ways that
//! no handler sees (a stack that is not there, security software). So such a run leaves a file that
//! it takes away at its end; one that is left behind is a death, and the next run uses the
//! translator. After the second death with the same program and the same Windows the translator stays.
//!
//! A run holds a lock on its file, so a game that still runs is not taken for a dead one. Two games can
//! share the data folder, so whoever changes these files holds the lock of `native-run.lock`.

use std::collections::BTreeSet;
use std::fs::{File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::setup::copy::write_whole;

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
            Self::LastRunDied => Some(ONE_DEATH.into()),
            Self::StayWithTranslator { deaths } => Some(format!("{MORE_DEATHS}{deaths}{MORE_DEATHS_END}")),
        }
    }
}

const ONE_DEATH: &str = "the last run in direct mode ended without a report";
const MORE_DEATHS: &str = "direct mode ended ";
const MORE_DEATHS_END: &str = " times without a report on this computer";

/// Whether this is a [`Verdict::reason`], and not one of a machine that has no direct mode.
pub fn is_death(reason: &str) -> bool {
    reason == ONE_DEATH || (reason.starts_with(MORE_DEATHS) && reason.ends_with(MORE_DEATHS_END))
}

/// From this many deaths on the translator stays.
const STAYS: u32 = 2;

/// What the files say about one program and Windows. The game goes by it, and the launcher shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Deaths {
    /// The ones that a later run has counted.
    pub counted: u32,
    /// The ones that the next run will find.
    pub new: u32,
    /// The files are damaged or cannot be read. That stands for one death: something was written there.
    pub unsure: bool,
}

impl Deaths {
    pub fn any(self) -> bool {
        self != Self::default()
    }

    /// The next runs use the translator until the player chooses again (or something is updated).
    pub fn stay(self) -> bool {
        self.sum() >= STAYS
    }

    fn sum(self) -> u32 {
        self.counted.saturating_add(self.new).saturating_add(self.unsure.into())
    }

    /// What the next run may do.
    pub fn verdict(self) -> Verdict {
        if self.stay() {
            Verdict::StayWithTranslator { deaths: self.sum() }
        } else if self.new > 0 || self.unsure {
            Verdict::LastRunDied
        } else {
            Verdict::Go
        }
    }
}

/// The deaths as the next run of `key` will find them; nothing is counted or changed.
pub fn deaths(data: &Path, key: &Key) -> Deaths {
    // The lock makes a file, and most players have nothing here. Only a clear no counts as nothing.
    let no_count = data.join(DEATHS).symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    if no_count && markers(data).is_ok_and(|m| m.is_empty()) {
        return Deaths::default();
    }
    let seen = lock(data).and_then(|_lock| look(data, key));
    seen.map_or(Deaths { unsure: true, ..Deaths::default() }, |s| s.deaths)
}

/// The deaths so far.
#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    key: Key,
    deaths: u32,
    /// The files of these deaths: one that could not be taken away does not count again.
    #[serde(default)]
    counted: BTreeSet<String>,
}

const LOCK: &str = "native-run.lock";
const DEATHS: &str = "native-deaths.json";
const START: &str = "native-run-";
const END: &str = ".mark";

/// The marker files in `data`; none where there is no such folder.
fn markers(data: &Path) -> io::Result<Vec<PathBuf>> {
    let dir = match std::fs::read_dir(data) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        dir => dir?,
    };
    let is_one = |p: &PathBuf| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(START) && n.ends_with(END))
    };
    let files = dir.map(|e| Ok(e?.path())).collect::<io::Result<Vec<_>>>()?;
    Ok(files.into_iter().filter(is_one).collect())
}

fn name(marker: &Path) -> String {
    marker.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Nobody else changes the files until this is dropped.
fn lock(data: &Path) -> io::Result<File> {
    std::fs::create_dir_all(data)?;
    let f = File::options().read(true).write(true).create(true).truncate(false).open(data.join(LOCK))?;
    f.lock()?;
    Ok(f)
}

/// Whose marker a dead run left at `path`: `None` when that game still runs or the file is gone.
fn dead(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut f = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        f => f?,
    };
    match f.try_lock() {
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(e),
        Ok(()) => {}
    }
    let mut text = Vec::new();
    f.read_to_end(&mut text)?;
    Ok(Some(text))
}

/// Counts each marker that a dead run left behind, once, and says what the next run may do.
/// What cannot be told is not counted, but it keeps this run in the translator.
pub fn check(data: &Path, key: &Key) -> Verdict {
    checked(data, key).unwrap_or(Verdict::LastRunDied)
}

fn checked(data: &Path, key: &Key) -> io::Result<Verdict> {
    let _lock = lock(data)?;
    let Seen { deaths, counted, gone } = look(data, key)?;
    if deaths.new > 0 || deaths.unsure {
        // The count first: when it cannot be kept the marker stays, and says so again.
        let record = Record { key: key.clone(), deaths: deaths.sum(), counted };
        write_whole(&data.join(DEATHS), &serde_json::to_vec(&record)?)?;
    }
    for path in gone {
        let _ = std::fs::remove_file(path);
    }
    Ok(deaths.verdict())
}

/// What [`look`] found.
struct Seen {
    deaths: Deaths,
    /// The markers that are counted, with the new ones.
    counted: BTreeSet<String>,
    /// The markers of dead runs, of this program or another.
    gone: Vec<PathBuf>,
}

/// Reads the files, for who holds the lock. Only the deaths of `key` count.
fn look(data: &Path, key: &Key) -> io::Result<Seen> {
    let mut deaths = Deaths::default();
    let mut counted = match std::fs::read(data.join(DEATHS)) {
        Ok(b) => match serde_json::from_slice::<Record>(&b) {
            Ok(d) => {
                deaths.counted = if d.key == *key { d.deaths } else { 0 };
                d.counted
            }
            Err(_) => {
                deaths.unsure = true;
                BTreeSet::new()
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(e),
    };
    let there = markers(data)?;
    let names: BTreeSet<String> = there.iter().map(|p| name(p)).collect();
    counted.retain(|n| names.contains(n));
    let mut gone = Vec::new();
    for path in there {
        let Some(text) = dead(&path)? else { continue };
        // Cut short: the run died as it wrote it.
        let ours = serde_json::from_slice::<Key>(&text).map_or(true, |k| k == *key);
        if ours && counted.insert(name(&path)) {
            deaths.new = deaths.new.saturating_add(1);
        }
        gone.push(path);
    }
    Ok(Seen { deaths, counted, gone })
}

/// The player chose again: the deaths so far do not count.
pub fn forget(data: &Path) {
    let Ok(_lock) = lock(data) else { return };
    let _ = std::fs::remove_file(data.join(DEATHS));
    for path in markers(data).unwrap_or_default() {
        if dead(&path).is_ok_and(|d| d.is_some()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The file of this run. It has no `Drop`: a panic must not look like a clean end.
#[must_use = "a run that ends well has to say so"]
pub struct Marker {
    path: PathBuf,
    locked: File,
}

impl Marker {
    /// It is on the disk when this returns, so not even a power cut looks like a clean end.
    pub fn write(data: &Path, key: &Key) -> io::Result<Self> {
        let _lock = lock(data)?;
        // A process number comes again; a time with it does not.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let path = data.join(format!("{START}{}-{}{END}", std::process::id(), now.as_nanos()));
        let mut f = File::options().read(true).write(true).create_new(true).open(&path)?;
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
        Ok(Self { path, locked: f })
    }

    /// The run ended in a way that the player or a crash bundle can tell.
    pub fn finish(self) {
        let _lock = self.path.parent().map(lock);
        drop(self.locked); // Windows keeps the name of an open file
        let _ = std::fs::remove_file(self.path);
    }
}

/// The version and build of Windows; empty elsewhere.
#[cfg(windows)]
pub(crate) fn windows_build() -> String {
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
pub(crate) fn windows_build() -> String {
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
    fn the_deaths_are_shown_as_the_next_run_will_find_them() {
        let d = tempfile::tempdir().unwrap();
        let (d, k) = (d.path(), key("a"));
        let now = || (deaths(d, &k).counted, deaths(d, &k).new, deaths(d, &k).stay());
        assert!(!deaths(d, &k).any());
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 0, "looking makes no file");
        let running = Marker::write(d, &k).unwrap();
        assert!(!deaths(d, &k).any(), "a game that still runs");
        running.finish();
        die(d, &k);
        for _ in 0..2 {
            assert_eq!(now(), (0, 1, false), "looking counts nothing");
        }
        assert_eq!(check(d, &k), Verdict::LastRunDied);
        assert_eq!(now(), (1, 0, false));
        die(d, &k);
        assert_eq!(now(), (1, 1, true));
        assert_eq!(check(d, &k), Verdict::StayWithTranslator { deaths: 2 });
        assert_eq!(now(), (2, 0, true));
        forget(d);
        assert!(!deaths(d, &k).any());
        std::fs::write(d.join(DEATHS), b"{\"prog").unwrap();
        let damaged = Deaths { unsure: true, ..Deaths::default() };
        assert_eq!(deaths(d, &k), damaged, "a damaged file is one, as for the next run");
        assert!(!damaged.stay());
    }

    /// An update, of the program or of Windows, starts with a clean count, here as in the game. What
    /// is shown is always what the next run does.
    #[test]
    fn what_is_shown_is_what_the_next_run_does() {
        let (a, b) = (key("a"), key("b"));
        let newer = Key { windows: "10.0.2".into(), ..a.clone() };
        type Before<'a> = &'a dyn Fn(&Path);
        let twice = |d: &Path| {
            for _ in 0..2 {
                die(d, &a);
                check(d, &a);
            }
        };
        let cases: [(&str, Before<'_>, Verdict, Verdict); 7] = [
            ("nothing", &|_| {}, Verdict::Go, Verdict::Go),
            ("one new", &|d| die(d, &a), Verdict::LastRunDied, Verdict::Go),
            ("two counted", &twice, Verdict::StayWithTranslator { deaths: 2 }, Verdict::Go),
            (
                "two counted, then the new program dies",
                &|d| {
                    twice(d);
                    die(d, &b);
                },
                Verdict::StayWithTranslator { deaths: 2 },
                Verdict::LastRunDied,
            ),
            (
                "a damaged count",
                &|d| std::fs::write(d.join(DEATHS), b"{\"prog").unwrap(),
                Verdict::LastRunDied,
                Verdict::LastRunDied,
            ),
            (
                "a damaged count and a new one",
                &|d| {
                    std::fs::write(d.join(DEATHS), b"").unwrap();
                    die(d, &a);
                },
                Verdict::StayWithTranslator { deaths: 2 },
                Verdict::LastRunDied,
            ),
            (
                "a count that cannot be read",
                &|d| std::fs::create_dir(d.join(DEATHS)).unwrap(),
                Verdict::LastRunDied,
                Verdict::LastRunDied,
            ),
        ];
        for (what, before, same, other) in cases {
            for (k, want) in [(&a, same), (&b, other), (&newer, other)] {
                // The program that died last is `b`, not this one.
                let want = if what.contains("new program") && *k == newer { Verdict::Go } else { want };
                let d = tempfile::tempdir().unwrap();
                before(d.path());
                let shown = deaths(d.path(), k);
                assert_eq!(shown.verdict(), want, "{what}, {k:?}: {shown:?}");
                assert_eq!(check(d.path(), k), want, "{what}, {k:?}");
            }
        }
    }

    #[test]
    fn the_reasons_of_deaths_are_known_as_such() {
        for v in [Verdict::LastRunDied, Verdict::StayWithTranslator { deaths: 12 }] {
            assert!(is_death(&v.reason().unwrap()), "{v:?}");
        }
        assert!(!is_death("the kernel offers no 32-bit code segment (IA32 emulation is off)"));
        assert!(!is_death(""));
    }

    #[test]
    fn a_death_of_another_program_does_not_count() {
        let d = tempfile::tempdir().unwrap();
        die(d.path(), &key("old"));
        assert_eq!(check(d.path(), &key("new")), Verdict::Go);
        assert!(markers(d.path()).unwrap().is_empty());
    }

    #[test]
    fn a_game_that_still_runs_is_not_dead() {
        let d = tempfile::tempdir().unwrap();
        let running = Marker::write(d.path(), &key("a")).unwrap();
        assert_eq!(check(d.path(), &key("a")), Verdict::Go);
        forget(d.path());
        assert_eq!(markers(d.path()).unwrap().len(), 1);
        running.finish();
        assert!(markers(d.path()).unwrap().is_empty());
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
        // Where the count is written before it gets its name.
        let block = d.path().join(format!(".{DEATHS}.writing"));
        std::fs::create_dir(&block).unwrap();
        for _ in 0..2 {
            assert_eq!(check(d.path(), &k), Verdict::LastRunDied);
            assert_eq!(markers(d.path()).unwrap().len(), 1);
            assert!(!d.path().join(DEATHS).exists());
        }
        std::fs::remove_dir(&block).unwrap();
        assert_eq!(check(d.path(), &k), Verdict::LastRunDied, "now it is counted");
        assert!(markers(d.path()).unwrap().is_empty());
        assert_eq!(check(d.path(), &k), Verdict::Go);
    }

    #[test]
    fn a_marker_that_stays_counts_once() {
        let (d, k) = (tempfile::tempdir().unwrap(), key("a"));
        die(d.path(), &k);
        let marker = markers(d.path()).unwrap().remove(0);
        let text = std::fs::read(&marker).unwrap();
        assert_eq!(check(d.path(), &k), Verdict::LastRunDied);
        assert!(!marker.exists());
        // As if it could not have been taken away.
        std::fs::write(&marker, &text).unwrap();
        assert_eq!(check(d.path(), &k), Verdict::Go);
        assert!(!marker.exists(), "tried again");
        die(d.path(), &k);
        assert_eq!(check(d.path(), &k), Verdict::StayWithTranslator { deaths: 2 });
    }

    /// What cannot be told is shown as what the next run makes of it.
    #[test]
    fn a_data_folder_that_cannot_be_read_is_not_shown_as_a_clean_one() {
        let d = tempfile::tempdir().unwrap();
        let k = key("a");
        let file = d.path().join("a file");
        std::fs::write(&file, "").unwrap();
        assert!(deaths(&file, &k).unsure);
        assert_eq!(deaths(&file, &k).verdict(), check(&file, &k));
        assert!(!deaths(&d.path().join("not there"), &k).any());
        assert!(!d.path().join("not there").exists(), "looking makes no folder");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let data = d.path().join("data");
            std::fs::create_dir(&data).unwrap();
            die(&data, &k);
            // It can be written, but nobody can say what is in it; then not even that.
            for mode in [0o300, 0o000] {
                std::fs::set_permissions(&data, std::fs::Permissions::from_mode(mode)).unwrap();
                let readable = std::fs::read_dir(&data).is_ok(); // by root
                let (shown, next) = (deaths(&data, &k), check(&data, &k));
                std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
                if !readable {
                    assert!(shown.unsure, "{mode:o}: {shown:?}");
                    assert_eq!(next, Verdict::LastRunDied, "{mode:o}");
                }
            }
            assert_eq!(deaths(&data, &k).new, 1, "it still counts once");
        }
    }

    #[test]
    fn games_at_once_count_each_death_once() {
        let (d, k) = (tempfile::tempdir().unwrap(), key("a"));
        die(d.path(), &k);
        let one = std::thread::scope(|s| {
            let runs: Vec<_> = (0..8).map(|_| s.spawn(|| {
                let v = check(d.path(), &k);
                Marker::write(d.path(), &k).unwrap().finish();
                v
            })).collect();
            runs.into_iter().map(|r| r.join().unwrap()).filter(|v| *v == Verdict::LastRunDied).count()
        });
        assert_eq!(one, 1);
        assert_eq!(check(d.path(), &k), Verdict::Go);
        assert!(markers(d.path()).unwrap().is_empty());
    }

    #[test]
    fn this_system_has_a_key() {
        let k = Key::here("1");
        assert_eq!(k.windows.is_empty(), !cfg!(windows), "{k:?}");
        assert!(!k.windows.ends_with(".0"), "{k:?}");
    }
}
