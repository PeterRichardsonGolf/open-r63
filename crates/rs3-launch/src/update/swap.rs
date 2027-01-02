//! Puts the files of another version in the places of the ones here, or none of them. The old files stay in
//! [`DIR`] until the new launcher has opened its window, and a journal there says what was done, so
//! that a start after a crash or a power cut finishes the swap or undoes it. After that they are the version
//! that is kept ([`previous`]). "New" and "old" are about the swap: when the player goes back, the new version
//! has the lower number.
//!
//! What a journal's files need is read from the files themselves: doing a part of it twice is the same
//! as once.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{Failure, GAME, LAUNCHER, file_trouble, kept, previous, program, unpack};
use crate::setup::copy::{patiently, write_whole};
use crate::setup::releases::REPO;

/// The folder of an update, in the program folder: what is moved stays on one drive.
pub const DIR: &str = "open-r63-update";
/// In it: the unpacked release, and the files that were replaced.
pub const NEW: &str = "new";
pub const OLD: &str = "old";
const JOURNAL: &str = "journal.json";
const LOCK: &str = "lock";
const NOTE: &str = "READ ME.txt";
/// Room on the drive for the journal of an undo: a drive that is full by then does not keep the old files away.
const RESERVE: &str = "reserve";
const RESERVED: usize = 256 * 1024;

const FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    /// Some of the files are in their places, or all.
    Swapping,
    /// All are, and the new launcher has not opened its window yet.
    Placed,
    Opened,
    /// The old files are back, and the player was not told yet.
    Undone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Swapped {
    name: String,
    /// There was a file with this name.
    replaces: bool,
    /// The new version has no such file: this one only goes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Journal {
    format: u32,
    from: String,
    to: String,
    phase: Phase,
    /// How often the new launcher was started without the old one waiting for its window.
    starts: u32,
    files: Vec<Swapped>,
    /// Folders that were made for new files.
    made: Vec<String>,
    /// Folders that are deleted when the swap is over, if they are empty then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    leaves: Vec<String>,
}

enum Read {
    Nothing,
    /// It is damaged, or it is gone and there are files that were replaced.
    Unreadable,
    /// A later version of the launcher wrote it.
    Later,
    Is(Journal),
}

impl Journal {
    fn read(folder: &Path) -> Read {
        let text = match fs::read(folder.join(DIR).join(JOURNAL)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound && files_of_old(folder).is_empty() => {
                return Read::Nothing;
            }
            Err(_) => return Read::Unreadable,
        };
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        if serde_json::from_slice::<Format>(&text).is_ok_and(|j| j.format > FORMAT) {
            return Read::Later;
        }
        match serde_json::from_slice::<Self>(&text) {
            // The file could be anybody's: no name in it leads out of the folder.
            Ok(j) if j.format == FORMAT && j.names().all(is_good) => Read::Is(j),
            _ => Read::Unreadable,
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        let files = self.files.iter().map(|f| &*f.name);
        files.chain(self.made.iter().chain(&self.leaves).map(|d| &**d))
    }

    fn write(&self, folder: &Path) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let dir = folder.join(DIR);
        // The tests write some thousand of them, and no power is cut there.
        if cfg!(test) {
            return fs::write(dir.join(JOURNAL), &text);
        }
        write_whole(&dir.join(JOURNAL), &text)?;
        flush_dir(&dir);
        Ok(())
    }
}

/// Whether a file of a version may have this name in the program folder.
pub(super) fn is_good(name: &str) -> bool {
    let ours = |p: &str| {
        [DIR, previous::DIR]
            .iter()
            .any(|d| p.eq_ignore_ascii_case(d))
    };
    unpack::parts(name).is_some_and(|p| !ours(p[0]))
}

/// Has the names in a folder written to the drive. Windows writes them in order by itself.
pub(super) fn flush_dir(dir: &Path) {
    #[cfg(unix)]
    let _ = File::open(dir).and_then(|d| d.sync_all());
    #[cfg(not(unix))]
    let _ = dir;
}

/// Whether a name in the program folder is reached through plain folders only. A link or a junction may lead
/// out of it, to files of the player's.
fn is_inside(folder: &Path, name: &str) -> bool {
    let is_plain = |(end, _)| {
        let dir = folder.join(&name[..end]).symlink_metadata();
        dir.is_ok_and(|m| m.is_dir())
    };
    name.match_indices('/').all(is_plain)
}

/// Whether a folder on the way to a name is none, but a link or a junction. One that is gone is not meant.
fn is_led_away(folder: &Path, name: &str) -> bool {
    let is_other = |(end, _)| {
        let dir = folder.join(&name[..end]).symlink_metadata();
        dir.is_ok_and(|m| !m.is_dir())
    };
    name.match_indices('/').any(is_other)
}

/// Deletes these folders, the last one first. One that the player put something in stays, and so does a link.
fn remove_empty(folder: &Path, dirs: &[String]) {
    for dir in dirs.iter().rev() {
        if is_inside(folder, &format!("{dir}/")) {
            let _ = fs::remove_dir(folder.join(dir));
        }
    }
}

/// Whether something has this name, also a link that leads nowhere.
pub(super) fn is_there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// The right to change what is in [`DIR`], until it is dropped or the process ends.
#[derive(Debug)]
pub struct Lock(File);

impl Lock {
    /// Takes the lock for a new update, in a folder of an update that is empty but for it.
    pub fn make(folder: &Path) -> Result<Self, Failure> {
        let dir = folder.join(DIR);
        let trouble = |e: io::Error| Failure::Kept(file_trouble(DIR, &e));
        match fs::create_dir(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(trouble(e)),
            _ => flush_dir(folder),
        }
        let busy = "Another launcher is updating this folder.";
        let lock = Self::take(folder)
            .map_err(trouble)?
            .ok_or_else(|| kept(busy))?;
        // An update that is not over is for the next start.
        let over = match Journal::read(folder) {
            Read::Nothing => true,
            Read::Unreadable => return Err(kept(damaged())),
            Read::Later => return Err(kept(later())),
            // The old files are back. What is left of it could not be deleted then.
            Read::Is(j) if j.phase == Phase::Undone => true,
            Read::Is(j) if j.phase == Phase::Opened => {
                keep(&Disk::real(), folder, j)
                    .map_err(|e| Failure::Kept(file_trouble(previous::DIR, &e)))?;
                true
            }
            Read::Is(_) => false,
        };
        if !over {
            return Err(kept(
                "The update before is not finished yet. Please start the launcher again first.",
            ));
        }
        empty(&dir).map_err(trouble)?;
        Ok(lock)
    }

    /// The lock of an update folder that is there. `None`: another process has it.
    fn take(folder: &Path) -> io::Result<Option<Self>> {
        let dir = folder.join(DIR);
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("it is no folder"));
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // As in `GameLock`.
        let _ = self.0.unlock();
    }
}

/// Deletes all in the update folder but the lock. The journal goes last: until then it says that the rest is
/// not needed.
fn empty(dir: &Path) -> io::Result<()> {
    for name in [NEW, OLD] {
        // On Windows a program that was replaced may be ending right now.
        match patiently(cfg!(windows), || fs::remove_dir_all(dir.join(name))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let mut files = Vec::new();
    for f in fs::read_dir(dir)? {
        let name = f?.file_name();
        if name != LOCK && name != JOURNAL {
            files.push(name);
        }
    }
    files.push(JOURNAL.into());
    for name in files {
        match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Deletes the folder of an update that is over. What cannot be deleted yet is left for the next start.
pub(super) fn clean(folder: &Path, lock: Lock) -> bool {
    let dir = folder.join(DIR);
    if empty(&dir).is_err() {
        return false;
    }
    drop(lock);
    let _ = fs::remove_file(dir.join(LOCK));
    fs::remove_dir(&dir).is_ok()
}

/// Ends a swap whose new launcher is open: the old files become the version that is kept.
fn finish(disk: &Disk, folder: &Path, journal: Journal, lock: Lock) -> bool {
    keep(disk, folder, journal).is_ok() && clean(folder, lock)
}

fn keep(disk: &Disk, folder: &Path, j: Journal) -> io::Result<()> {
    remove_empty(folder, &j.leaves);
    let (there, added) = j.files.into_iter().partition::<Vec<_>, _>(|f| f.replaces);
    let names = |all: Vec<Swapped>| all.into_iter().map(|f| f.name).collect();
    let replaced = previous::Replaced {
        version: j.from,
        beside: j.to,
        files: names(there),
        added: names(added),
        made: j.made,
    };
    previous::keep(disk, folder, &replaced)
}

/// How files are moved: the tests have it fail and stop at each step.
pub struct Disk {
    /// A file can have two names. Then the old one never goes away before the new one is there.
    links: bool,
    #[cfg(test)]
    test: tests::Trouble,
}

impl Disk {
    pub fn real() -> Self {
        Self {
            // Windows refuses to replace a program that runs, so there it is always two steps.
            links: cfg!(unix),
            #[cfg(test)]
            test: tests::Trouble::default(),
        }
    }

    pub(super) fn step(&self) -> io::Result<()> {
        #[cfg(test)]
        self.test.step()?;
        Ok(())
    }

    pub(super) fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.step()?;
        #[cfg(test)]
        self.test.flushed.set(false);
        patiently(cfg!(windows), || fs::rename(from, to))
    }

    fn link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.step()?;
        fs::hard_link(from, to)
    }

    #[cfg(test)]
    pub fn steps(&self) -> u32 {
        self.test.done.get()
    }

    fn write(&self, j: &Journal, folder: &Path) -> io::Result<()> {
        self.step()?;
        #[cfg(test)]
        if self.test.full && folder.join(DIR).join(RESERVE).exists() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        #[cfg(test)]
        if matches!(j.phase, Phase::Placed | Phase::Undone)
            && matches!(Journal::read(folder), Read::Is(was) if was.phase == Phase::Swapping)
        {
            assert!(self.test.flushed.get(), "the names go to the drive first");
        }
        j.write(folder)
    }
}

/// The three places of a file.
struct At {
    here: PathBuf,
    new: PathBuf,
    old: PathBuf,
}

impl At {
    fn of(folder: &Path, name: &str) -> Self {
        let work = folder.join(DIR);
        Self {
            here: folder.join(name),
            new: work.join(NEW).join(name),
            old: work.join(OLD).join(name),
        }
    }
}

/// What a swap is to do.
#[derive(Debug, Clone, Default)]
pub(super) struct Change {
    pub from: String,
    pub to: String,
    /// The files in [`NEW`].
    pub files: Vec<String>,
    /// Files that the version `to` does not have, and folders that are empty without them.
    pub removes: Vec<String>,
    pub leaves: Vec<String>,
}

/// Puts the new files in their places. On a failure the old ones are back, or it is [`Failure::NotBack`].
pub(super) fn swap(disk: &Disk, folder: &Path, change: &Change) -> Result<(), Failure> {
    let journal = plan(folder, change)?;
    match do_swap(disk, folder, journal) {
        Ok(()) => Ok(()),
        Err(why) => Err(match undo_all(disk, folder) {
            Ok(()) => Failure::Kept(why),
            Err(e) => Failure::NotBack(format!("{why} {e}")),
        }),
    }
}

/// What is to be done. Nothing is changed here.
fn plan(folder: &Path, change: &Change) -> Result<Journal, Failure> {
    let (game, launcher) = (program(GAME), program(LAUNCHER));
    let mut files: Vec<&String> = change.files.iter().collect();
    // The two programs come last, and one after the other: when one is missing after a power cut, the other is
    // whole and puts it back.
    files.sort_by_key(|f| (**f == launcher, **f == game));
    let mut journal = Journal {
        format: FORMAT,
        from: change.from.clone(),
        to: change.to.clone(),
        phase: Phase::Swapping,
        starts: 0,
        files: Vec::new(),
        made: Vec::new(),
        leaves: change.leaves.clone(),
    };
    for name in &change.removes {
        // One that is gone already, or that the player made a folder of, is left alone, and so is what is in a folder
        // that is somewhere else now.
        let here = folder.join(name).symlink_metadata();
        let is_file = here.is_ok_and(|m| !m.is_dir());
        if is_good(name) && !files.contains(&name) && is_file && is_inside(folder, name) {
            journal.files.push(Swapped {
                name: name.clone(),
                replaces: true,
                removes: true,
            });
        }
    }
    for name in files {
        if !is_good(name) {
            return Err(kept(format!("{name} is no name for a file of a release.")));
        }
        for (end, _) in name.match_indices('/') {
            let dir = &name[..end];
            match folder.join(dir).symlink_metadata() {
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    return Err(kept(format!(
                        "{dir} in the program folder is no plain folder."
                    )));
                }
                Err(_) if journal.made.iter().any(|d| d == dir) => {}
                Err(_) => journal.made.push(dir.into()),
            }
        }
        let here = folder.join(name).symlink_metadata();
        if here.as_ref().is_ok_and(fs::Metadata::is_dir) {
            return Err(kept(format!("{name} in the program folder is a folder.")));
        }
        journal.files.push(Swapped {
            name: name.clone(),
            replaces: here.is_ok(),
            removes: false,
        });
    }
    Ok(journal)
}

fn do_swap(disk: &Disk, folder: &Path, mut journal: Journal) -> Result<(), String> {
    let work = folder.join(DIR);
    // The folders for the old files, before the journal: they change nothing.
    let mut dirs = vec![work.join(OLD)];
    dirs.extend(journal.files.iter().filter_map(|f| {
        let at = At::of(folder, &f.name);
        at.old.parent().map(Path::to_path_buf)
    }));
    for dir in dirs {
        fs::create_dir_all(&dir).map_err(|e| file_trouble(OLD, &e))?;
    }
    write_note(&work, OLD, &journal.from, &journal.to);
    let trouble = |e: io::Error| file_trouble("The journal of the update", &e);
    reserve(&work).map_err(trouble)?;
    disk.write(&journal, folder).map_err(trouble)?;
    for dir in &journal.made {
        match fs::create_dir(folder.join(dir)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {
                return Err(file_trouble(dir, &e));
            }
            _ => {}
        }
    }
    for f in &journal.files {
        put(disk, &At::of(folder, &f.name), f).map_err(|e| file_trouble(&f.name, &e))?;
    }
    flush(disk, folder, &journal);
    journal.phase = Phase::Placed;
    disk.write(&journal, folder).map_err(trouble)
}

fn reserve(work: &Path) -> io::Result<()> {
    use std::io::Write as _;
    let mut file = File::create(work.join(RESERVE))?;
    // Not the same byte all over: some drives would keep no room for that.
    let mut n = 1u32;
    let bytes = std::iter::repeat_with(|| {
        n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        b' ' + ((n >> 24) % 95) as u8
    });
    file.write_all(&bytes.take(RESERVED).collect::<Vec<_>>())?;
    if cfg!(test) {
        return Ok(());
    }
    file.sync_all()
}

/// Gives the room to the journal that is written next.
fn free_reserve(folder: &Path) {
    let _ = fs::remove_file(folder.join(DIR).join(RESERVE));
}

/// For a player whose launcher does not start any more: how to start the version whose files are in `files`,
/// a folder in `dir`.
pub(super) fn write_note(dir: &Path, files: &str, version: &str, beside: &str) {
    let text = format!(
        "The folder \"{files}\" has the programs of Open-R63 {version}, which {beside} replaced.\n\n\
         If the launcher of {beside} does not start, you can start {version} by hand:\n\n\
         1. Close Open-R63 if it still runs.\n\
         2. Download Open-R63 {version} from https://github.com/{REPO}/releases\n   \
         and unpack all of it into a new, empty folder.\n\
         3. Start {} there.\n\n\
         Keep this folder until that one runs, and copy nothing out of it: it may not be complete.\n\
         Your saves, settings, mods and profiles are in another folder, and the new one uses them too.\n",
        program(LAUNCHER)
    );
    let text = if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text
    };
    // It is a help, and nothing depends on it.
    let _ = fs::write(dir.join(NOTE), text);
}

/// Has every name that the swap changed written to the drive before the journal says that it is over: in the folders of
/// the program, and in those beside them that files were moved from or to.
fn flush(disk: &Disk, folder: &Path, journal: &Journal) {
    #[cfg(test)]
    disk.test.flushed.set(true);
    #[cfg(not(test))]
    let _ = disk;
    // As for the journal itself.
    if cfg!(test) {
        return;
    }
    let work = folder.join(DIR);
    let mut dirs = std::collections::BTreeSet::from([""]);
    for name in journal.names() {
        dirs.extend(name.match_indices('/').map(|(end, _)| &name[..end]));
    }
    for root in [folder.to_path_buf(), work.join(NEW), work.join(OLD)] {
        dirs.iter().for_each(|dir| flush_dir(&root.join(dir)));
    }
    flush_dir(&work);
}

fn put(disk: &Disk, at: &At, f: &Swapped) -> io::Result<()> {
    if f.removes {
        return disk.rename(&at.here, &at.old);
    }
    if !f.replaces {
        // It came after the look at the folder, so it is the player's.
        if is_there(&at.here) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        return disk.rename(&at.new, &at.here);
    }
    // Not every drive has links.
    if !disk.links || disk.link(&at.here, &at.old).is_err() {
        disk.rename(&at.here, &at.old)?;
    }
    disk.rename(&at.new, &at.here)
}

/// Whether the file is in its place, and the old one kept.
fn is_in(at: &At, f: &Swapped) -> bool {
    !is_there(&at.new) && is_there(&at.here) != f.removes && (!f.replaces || is_there(&at.old))
}

fn put_back(disk: &Disk, at: &At, replaces: bool) -> io::Result<()> {
    if !replaces {
        if is_there(&at.new) || !is_there(&at.here) {
            return Ok(());
        }
        return disk.rename(&at.here, &at.new);
    }
    if !is_there(&at.old) {
        return Ok(());
    }
    let aside = !disk.links && is_there(&at.here);
    if aside {
        disk.rename(&at.here, &at.new)?;
    }
    if let Err(e) = disk.rename(&at.old, &at.here) {
        // The place is not left empty: this can be the last program that starts.
        if aside {
            let _ = disk.rename(&at.new, &at.here);
        }
        return Err(e);
    }
    // Two names of one file: the rename did nothing then.
    if is_there(&at.old) {
        disk.step()?;
        fs::remove_file(&at.old)?;
    }
    Ok(())
}

/// Puts all the old files back. An error says, for the player, which are not; the journal stays then.
pub(super) fn undo_all(disk: &Disk, folder: &Path) -> Result<(), String> {
    match Journal::read(folder) {
        // Nothing was moved before there was one.
        Read::Nothing => Ok(()),
        Read::Unreadable => Err(damaged()),
        Read::Later => Err(later()),
        Read::Is(j) => undo(disk, folder, j),
    }
}

fn undo(disk: &Disk, folder: &Path, mut journal: Journal) -> Result<(), String> {
    // A stop from here on is one in the middle again, whatever the journal said before.
    let trouble = |e: io::Error| file_trouble("The journal of the update", &e);
    free_reserve(folder);
    if journal.phase != Phase::Swapping {
        journal.phase = Phase::Swapping;
        disk.write(&journal, folder).map_err(trouble)?;
    }
    let programs = [LAUNCHER, GAME].map(program);
    let mut left = Vec::new();
    for f in journal.files.iter().rev() {
        let at = At::of(folder, &f.name);
        let is_moved = if f.replaces {
            is_there(&at.old)
        } else {
            !is_there(&at.new) && is_there(&at.here)
        };
        if is_moved && is_led_away(folder, &f.name) {
            // What has that name now can be the player's.
            left.push(format!(
                "{} is not back: its folder is a link to another one now. Put a plain folder there.",
                f.name
            ));
            continue;
        }
        match put_back(disk, &at, f.replaces) {
            Err(e) => {
                left.push(file_trouble(&f.name, &e));
                // Neither the old one nor the new one is there. The other program is the way back, so it is not moved.
                if programs.contains(&f.name) && !is_there(&at.here) {
                    let other = programs
                        .iter()
                        .find(|p| **p != f.name && is_there(&folder.join(p)));
                    left.extend(other.map(|p| {
                        format!(
                            "{} is missing now. Start {p}: it puts the files back.",
                            f.name
                        )
                    }));
                    break;
                }
            }
            Ok(()) if f.replaces && !is_there(&at.here) => {
                left.push(format!("{} is missing.", f.name));
            }
            Ok(()) => {}
        }
    }
    if !left.is_empty() {
        return Err(left.join(" "));
    }
    remove_empty(folder, &journal.made);
    flush(disk, folder, &journal);
    journal.phase = Phase::Undone;
    disk.write(&journal, folder).map_err(trouble)
}

/// What a start found of an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    Nothing,
    /// This is the first start of the new version, or one that nobody waits for. Its window
    /// is to be told with [`opened`].
    New {
        from: String,
        to: String,
    },
    /// The update to `to` was undone. `running_new`: this program itself is the new one, and the old one
    /// is to be started.
    Undone {
        to: String,
        running_new: bool,
    },
    /// Files are still missing or mixed: which, for the player.
    NotBack(String),
    /// Nobody can tell how far a swap came, and this program leaves it alone. What the player can do.
    ByHand(String),
}

/// Finishes or undoes what an update left in the folder of the running programs. `running`: this program's
/// version. `launcher`: whether it is the launcher, which tells the player and opens the window that
/// an update waits for.
pub fn settle(folder: &Path, running: &str, launcher: bool) -> Settled {
    settle_with(&Disk::real(), folder, running, launcher)
}

/// How long a start waits for a swap that is under way.
const MOMENT: Duration = Duration::from_secs(5);

pub(super) fn settle_with(disk: &Disk, folder: &Path, running: &str, launcher: bool) -> Settled {
    if !folder.join(DIR).is_dir() {
        return Settled::Nothing;
    }
    let begun = Instant::now();
    let lock = loop {
        match Lock::take(folder) {
            Ok(Some(lock)) => break lock,
            // The launcher that updates has it. It waits for this one, or it swaps the files right now.
            Ok(None) => match Journal::read(folder) {
                Read::Is(j) if j.phase == Phase::Placed && launcher && j.to == running => {
                    return Settled::New {
                        from: j.from,
                        to: j.to,
                    };
                }
                Read::Is(j) if j.phase == Phase::Swapping && begun.elapsed() < MOMENT => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => return Settled::Nothing,
            },
            // A folder that cannot be written now. When files are missing, that is to be said.
            Err(e) => {
                return match Journal::read(folder) {
                    Read::Is(j) if j.phase == Phase::Swapping => {
                        Settled::NotBack(file_trouble(DIR, &e))
                    }
                    _ => Settled::Nothing,
                };
            }
        }
    };
    let mut journal = match Journal::read(folder) {
        Read::Is(j) => j,
        Read::Nothing => {
            clean(folder, lock);
            return Settled::Nothing;
        }
        // The note in the folder is that version's own.
        Read::Later => return Settled::ByHand(later()),
        Read::Unreadable => {
            put_back_missing(folder);
            // Nobody knows which version the others belong to, so they stay.
            if !files_of_old(folder).is_empty() {
                let why = damaged();
                let _ = fs::write(folder.join(DIR).join(NOTE), format!("{why}\n"));
                return Settled::ByHand(why);
            }
            clean(folder, lock);
            return Settled::Nothing;
        }
    };
    // The player unpacked another version over it: those files are to stay.
    if ![&journal.from, &journal.to].iter().any(|v| *v == running) {
        clean(folder, lock);
        return Settled::Nothing;
    }
    if journal.phase == Phase::Swapping {
        let all = |f: &Swapped| is_in(&At::of(folder, &f.name), f);
        if !journal.files.iter().all(all) {
            return undone(disk, folder, journal, running);
        }
        // The process that moved the files may have ended before it did this.
        flush(disk, folder, &journal);
        journal.phase = Phase::Placed;
        if let Err(e) = disk.write(&journal, folder) {
            return Settled::NotBack(file_trouble("The journal of the update", &e));
        }
    }
    match journal.phase {
        // `rs3` leaves these to the launcher.
        Phase::Placed | Phase::Undone | Phase::Opened if !launcher => Settled::Nothing,
        Phase::Placed if running != journal.to => undone(disk, folder, journal, running),
        Phase::Placed if journal.starts > 0 => undone(disk, folder, journal, running),
        Phase::Placed => {
            journal.starts += 1;
            // Without this count a new launcher that never opens would be started again and again.
            if disk.write(&journal, folder).is_err() {
                return undone(disk, folder, journal, running);
            }
            Settled::New {
                from: journal.from,
                to: journal.to,
            }
        }
        Phase::Undone => {
            clean(folder, lock);
            Settled::Undone {
                to: journal.to,
                running_new: false,
            }
        }
        Phase::Opened | Phase::Swapping => {
            // What is not done yet is for the next start.
            finish(disk, folder, journal, lock);
            Settled::Nothing
        }
    }
}

fn undone(disk: &Disk, folder: &Path, journal: Journal, running: &str) -> Settled {
    let (to, running_new) = (journal.to.clone(), running == journal.to);
    match undo(disk, folder, journal) {
        // The journal says so until a launcher of the old version has told the player.
        Ok(()) => Settled::Undone { to, running_new },
        Err(why) => Settled::NotBack(why),
    }
}

/// What the player can do when nobody can tell how far a swap came. The files that it replaced are kept.
fn by_hand() -> String {
    format!(
        "The files that it replaced are kept in {DIR}/{OLD}, beside the launcher. Download Open-R63 again, unpack \
         the whole of it into a new folder and start that one. Keep the folder {DIR} until it runs. As long as it is \
         there, this launcher does not update."
    )
}

fn damaged() -> String {
    format!("The journal of an update cannot be read. {}", by_hand())
}

fn later() -> String {
    format!(
        "A later version of Open-R63 changed the files here and did not finish. {}",
        by_hand()
    )
}

/// The files that were replaced, by their names. Folders alone do not count: they are made before anything is moved.
fn files_of_old(folder: &Path) -> Vec<String> {
    fn all(dir: &Path, below: &str, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = format!("{below}{}", e.file_name().to_string_lossy());
            match e.file_type() {
                Ok(t) if t.is_dir() => all(&e.path(), &format!("{name}/"), out),
                _ => out.push(name),
            }
        }
    }
    let mut names = Vec::new();
    all(&folder.join(DIR).join(OLD), "", &mut names);
    names
}

/// Without a journal that can be read: each old file whose place is empty goes back there.
fn put_back_missing(folder: &Path) {
    for name in files_of_old(folder) {
        let at = At::of(folder, &name);
        if !is_there(&at.here) && is_inside(folder, &name) {
            let _ = fs::rename(at.old, at.here);
        }
    }
}

/// The version before, when this program is a new one whose window is awaited: for a process that goes on in the
/// place of one that has called [`settle`].
pub fn awaited(folder: &Path, running: &str) -> Option<String> {
    match Journal::read(folder) {
        Read::Is(j) if j.phase == Phase::Placed && j.to == running => Some(j.from),
        _ => None,
    }
}

/// Undoes an update whose launcher, this program, cannot open its window, when no other launcher waits for
/// that. Returns whether the old version is back.
pub fn give_up(folder: &Path, running: &str) -> bool {
    let Ok(Some(_lock)) = Lock::take(folder) else {
        return false;
    };
    match Journal::read(folder) {
        Read::Is(j) if j.phase == Phase::Placed && j.to == running => {
            undo(&Disk::real(), folder, j).is_ok()
        }
        _ => false,
    }
}

/// The new launcher's window is open: the swap will not be undone any more.
pub fn opened(folder: &Path, running: &str) -> io::Result<()> {
    match Journal::read(folder) {
        Read::Is(mut j) if j.phase == Phase::Placed && j.to == running => {
            j.phase = Phase::Opened;
            free_reserve(folder);
            j.write(folder)
        }
        _ => Ok(()),
    }
}

/// Whether the new launcher's window is open.
pub(super) fn is_open(folder: &Path) -> bool {
    matches!(Journal::read(folder), Read::Is(j) if j.phase == Phase::Opened)
}

/// Keeps the old files, and deletes the folder of the update, as soon as the old launcher has ended. Waits for that
/// for `patience`; the next start tries again.
pub fn tidy(folder: &Path, patience: Duration) -> bool {
    let begun = Instant::now();
    loop {
        if !folder.join(DIR).is_dir() {
            return true;
        }
        if is_open(folder)
            && let Ok(Some(lock)) = Lock::take(folder)
            && let Read::Is(j) = Journal::read(folder)
            && finish(&Disk::real(), folder, j, lock)
        {
            return true;
        }
        if begun.elapsed() >= patience {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::BTreeMap;

    /// Has a step fail, and with `dead` every one after it, as when the power is cut.
    #[derive(Default)]
    pub struct Trouble {
        at: Option<u32>,
        dead: bool,
        /// How many steps fail one after the other.
        row: u32,
        /// Whether the names of the files that were moved are on the drive. After a stop nobody knows.
        pub(super) flushed: Cell<bool>,
        /// The drive is full: a journal is only written once there is the room that was kept for it.
        pub(super) full: bool,
        pub(super) done: Cell<u32>,
    }

    impl Trouble {
        pub fn step(&self) -> io::Result<()> {
            let n = self.done.replace(self.done.get() + 1);
            match self.at {
                Some(at) if n >= at && (self.dead || n < at + self.row) => {
                    Err(io::Error::other(format!("step {at} was to fail")))
                }
                _ => Ok(()),
            }
        }
    }

    pub fn disk(links: bool, at: Option<u32>, dead: bool) -> Disk {
        let done = Cell::new(0);
        Disk {
            links,
            test: Trouble {
                at,
                dead,
                row: 1,
                flushed: Cell::new(false),
                full: false,
                done,
            },
        }
    }

    pub type Tree = BTreeMap<String, String>;

    pub fn put_file(root: &Path, name: &str, text: &str) {
        let p = root.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    /// What is in the program folder, without our own two folders.
    pub fn tree(root: &Path) -> Tree {
        fn walk(root: &Path, dir: &Path, out: &mut Tree) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                let name = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                if name == DIR || name == previous::DIR {
                    continue;
                } else if p.is_dir() {
                    out.insert(format!("{name}/"), String::new());
                    walk(root, &p, out);
                } else {
                    out.insert(name, fs::read_to_string(&p).unwrap());
                }
            }
        }
        let mut out = Tree::new();
        walk(root, root, &mut out);
        out
    }

    pub const FROM: &str = "1.0.0";
    pub const TO: &str = "1.1.0";

    /// A program folder with things of the player's, an unpacked release beside it, and what puts it in. The
    /// new version has no `mods/Gone.u` and no folder `gone`.
    pub fn folder() -> (tempfile::TempDir, Change) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        for name in [
            program(LAUNCHER),
            program(GAME),
            "README.txt".into(),
            "mods/A.u".into(),
            "mods/Gone.u".into(),
            "gone/deep/D.txt".into(),
        ] {
            put_file(root, &name, "old");
        }
        put_file(root, "mods/Mine.u", "the player's");
        put_file(root, "notes.txt", "the player's");
        let new = root.join(DIR).join(NEW);
        let files = [
            program(LAUNCHER),
            "mods/A.u".into(),
            "README.txt".into(),
            program(GAME),
            "mods/B.u".into(),
            "more/deep/C.txt".into(),
        ];
        for name in &files {
            put_file(&new, name, "new");
        }
        let change = Change {
            from: FROM.into(),
            to: TO.into(),
            files: files.to_vec(),
            removes: ["mods/Gone.u", "gone/deep/D.txt", "mods/Never.u"]
                .map(String::from)
                .to_vec(),
            leaves: ["gone", "gone/deep"].map(String::from).to_vec(),
        };
        (d, change)
    }

    /// What the folder is with the old release, and with the new one.
    pub fn old_and_new() -> (Tree, Tree) {
        let (d, change) = folder();
        let old = tree(d.path());
        let mut new = old.clone();
        new.extend(change.files.into_iter().map(|f| (f, "new".into())));
        new.retain(|f, _| f != "mods/Gone.u" && f != "gone/deep/D.txt");
        new.extend(["more/", "more/deep/"].map(|f| (f.into(), String::new())));
        (old, new)
    }

    #[test]
    fn the_files_of_the_release_are_new_and_the_players_stay() {
        let (_, new) = old_and_new();
        for links in [cfg!(unix), false] {
            let (d, change) = folder();
            let root = d.path();
            swap(&disk(links, None, false), root, &change).unwrap();
            assert_eq!(tree(root), new);
            assert_eq!(new["mods/Mine.u"], "the player's");
            assert_eq!(
                fs::read_to_string(root.join(DIR).join(OLD).join("mods/A.u")).unwrap(),
                "old"
            );
            // The new launcher starts, opens its window, and the old files go.
            let note = fs::read_to_string(root.join(DIR).join(NOTE)).unwrap();
            assert!(note.contains(&format!("start {FROM} by hand")), "{note}");
            assert!(note.contains(&format!("Download Open-R63 {FROM} from https://")));
            assert!(!tidy(root, Duration::ZERO), "they stay until then");
            let first = settle(root, TO, true);
            assert_eq!(
                first,
                Settled::New {
                    from: FROM.into(),
                    to: TO.into()
                }
            );
            assert!(!is_open(root));
            opened(root, FROM).unwrap();
            assert!(!is_open(root), "not another version's window");
            opened(root, TO).unwrap();
            assert!(is_open(root));
            assert!(tidy(root, Duration::ZERO));
            assert!(!root.join(DIR).exists());
            assert_eq!(settle(root, TO, true), Settled::Nothing);
            // The folders that only the old version had are gone too, but for one with a file of the player's.
            let mut over = new.clone();
            over.retain(|f, _| !f.starts_with("gone/"));
            assert_eq!(tree(root), over);
        }
    }

    #[test]
    fn a_failure_at_any_step_puts_the_old_files_back() {
        let (old, new) = old_and_new();
        for links in [cfg!(unix), false] {
            let mut failed = 0;
            for at in 0.. {
                let (d, change) = folder();
                let disk = disk(links, Some(at), false);
                let result = swap(&disk, d.path(), &change);
                if disk.test.done.get() <= at {
                    result.unwrap();
                    break;
                }
                match result {
                    // A link that cannot be made is a rename.
                    Ok(()) if links => assert_eq!(tree(d.path()), new, "step {at}"),
                    Err(Failure::Kept(why)) => {
                        failed += 1;
                        assert!(why.contains("was to fail"), "{why}");
                        assert_eq!(tree(d.path()), old, "step {at}");
                    }
                    r => panic!("step {at}: {r:?}"),
                }
            }
            assert!(failed >= 8, "{failed} steps failed");
        }
    }

    /// The power is cut after any step of the swap, and once more after any step of the repair.
    #[test]
    fn a_stop_at_any_step_is_finished_or_undone_at_the_next_start() {
        let (old, new) = old_and_new();
        let whole = |root: &Path, what: &str| {
            let now = tree(root);
            assert!(now == old || now == new, "{what}: {now:?}");
            now == new
        };
        for links in [cfg!(unix), false] {
            let (mut undone, mut finished) = (0, 0);
            'swap: for at in 0.. {
                for again in 0.. {
                    let (d, change) = folder();
                    let root = d.path();
                    let first = disk(links, Some(at), true);
                    let result = swap(&first, root, &change);
                    if first.test.done.get() <= at {
                        result.unwrap();
                        break 'swap;
                    }
                    let what = format!("links {links}, step {at}, then {again}");
                    let there = |name| root.join(program(name)).exists();
                    assert!(there(GAME) || there(LAUNCHER), "{what}");
                    if links {
                        assert!(there(GAME) && there(LAUNCHER), "{what}");
                    }
                    // The one that is there repairs it, as the version that it is.
                    let name = if there(LAUNCHER) { LAUNCHER } else { GAME };
                    let is_new = fs::read_to_string(root.join(program(name))).unwrap() == "new";
                    let running = if is_new { TO } else { FROM };
                    let launcher = name == LAUNCHER;
                    let second = disk(links, Some(again), true);
                    settle_with(&second, root, running, launcher);
                    let over = second.test.done.get() <= again;
                    settle_with(&disk(links, None, false), root, running, launcher);
                    let is_new = whole(root, &what);
                    if is_new {
                        finished += 1;
                    } else {
                        undone += 1;
                    }
                    // The launcher that is there now says so, once.
                    let running = if is_new { TO } else { FROM };
                    let said = settle(root, running, true);
                    let journal = root.join(DIR).join(JOURNAL).exists();
                    match said {
                        Settled::New { .. } => assert!(is_new && journal, "{what}"),
                        // The second start of a new one that never opened.
                        Settled::Undone {
                            running_new: true, ..
                        } => {
                            assert_eq!(tree(root), old, "{what}");
                        }
                        Settled::Undone { .. } => assert!(!is_new && !journal, "{what}"),
                        Settled::Nothing => assert!(!is_new, "{what}"),
                        s => panic!("{what}: {s:?}"),
                    }
                    if over {
                        break;
                    }
                }
            }
            assert!(
                undone > 20 && finished > 0,
                "{undone} undone, {finished} finished"
            );
        }
    }

    #[test]
    fn a_new_version_that_never_opens_is_undone_at_its_second_start() {
        let (old, _) = old_and_new();
        let (d, change) = folder();
        let root = d.path();
        swap(&Disk::real(), root, &change).unwrap();
        // The game program does not count, and does not end the wait.
        assert_eq!(settle(root, TO, false), Settled::Nothing);
        assert!(matches!(settle(root, TO, true), Settled::New { .. }));
        let undone = |running_new| Settled::Undone {
            to: TO.into(),
            running_new,
        };
        assert_eq!(settle(root, TO, true), undone(true));
        assert_eq!(tree(root), old);
        assert_eq!(settle(root, FROM, false), Settled::Nothing);
        assert_eq!(
            settle(root, FROM, true),
            undone(false),
            "the old one tells it once"
        );
        assert_eq!(settle(root, FROM, true), Settled::Nothing);
        assert!(!root.join(DIR).exists());

        // One that knows that it has no window does not wait for the second.
        let (d, change) = folder();
        let root = d.path();
        swap(&Disk::real(), root, &change).unwrap();
        assert!(!give_up(root, FROM));
        let waiting = Lock::take(root).unwrap().unwrap();
        assert!(!give_up(root, TO), "the old launcher waits and does it");
        assert!(matches!(settle(root, TO, true), Settled::New { .. }));
        assert!(
            matches!(settle(root, TO, true), Settled::New { .. }),
            "nor does it count then"
        );
        drop(waiting);
        assert!(give_up(root, TO));
        assert_eq!(tree(root), old);
    }

    #[test]
    fn files_of_another_version_are_not_touched() {
        let (d, change) = folder();
        let root = d.path();
        assert!(swap(&disk(false, Some(5), true), root, &change).is_err());
        // The player unpacks another release over the half of this one.
        for name in &change.files {
            put_file(root, name, "by hand");
        }
        let now = tree(root);
        assert_eq!(settle(root, "1.2.0", true), Settled::Nothing);
        assert_eq!(tree(root), now);
        assert!(!root.join(DIR).exists());
    }

    #[test]
    fn a_journal_that_cannot_be_used_only_brings_missing_files_back() {
        let bad = |j: &str| {
            let (d, change) = folder();
            let root = d.path();
            assert!(swap(&disk(false, Some(4), true), root, &change).is_err());
            let journal = root.join(DIR).join(JOURNAL);
            let text = fs::read_to_string(&journal).unwrap();
            assert!(
                !root.join("mods/A.u").exists(),
                "the first file is on its way"
            );
            let outside = root.parent().unwrap().join("outside");
            fs::write(&outside, "x").unwrap();
            fs::write(
                &journal,
                j.replace("ALL", &text).replace("mods/B.u", "../outside"),
            )
            .unwrap();
            assert_eq!(settle(root, FROM, true), Settled::Nothing);
            // Empty folders of the new release can stay.
            let mut now = tree(root);
            now.retain(|name, _| !name.starts_with("more/"));
            assert_eq!(now, old_and_new().0);
            assert_eq!(fs::read_to_string(&outside).unwrap(), "x");
        };
        bad("");
        bad("{\"format\": 1}");
        // A name that leads out of the folder.
        bad("ALL");
    }

    /// Files were replaced already, and nobody can tell how far it came.
    #[test]
    fn a_journal_that_cannot_be_used_deletes_no_old_file() {
        for (text, says) in [
            (None, "cannot be read"),
            (Some("{"), "cannot be read"),
            (Some("{\"format\": 2, \"what\": 1}"), "A later version"),
        ] {
            let (d, change) = folder();
            let root = d.path();
            // The first file is in its place, and the second one on its way.
            assert!(swap(&disk(false, Some(6), true), root, &change).is_err());
            let (here, work) = (root.join("mods/A.u"), root.join(DIR));
            assert_eq!(fs::read_to_string(&here).unwrap(), "new");
            let before = tree(root);
            match text {
                None => fs::remove_file(work.join(JOURNAL)).unwrap(),
                Some(text) => fs::write(work.join(JOURNAL), text).unwrap(),
            }
            let found = tree(&work);
            for launcher in [false, true, true] {
                let Settled::ByHand(why) = settle(root, FROM, launcher) else {
                    panic!("{text:?}");
                };
                assert!(why.contains(says) && why.contains(DIR), "{why}");
                assert_eq!(
                    fs::read_to_string(work.join("old/mods/A.u")).unwrap(),
                    "old"
                );
            }
            assert!(matches!(Lock::make(root), Err(Failure::Kept(why)) if why.contains(says)));
            assert!(undo_all(&Disk::real(), root).is_err());
            if says == "A later version" {
                // Its own version knows what to do, and its note says it.
                let mut now = tree(&work);
                now.remove(LOCK);
                assert!(now == found && tree(root) == before);
                continue;
            }
            // Nothing is lost: with the files that are kept, all are there.
            for (name, text) in tree(&work.join(OLD)) {
                if !name.ends_with('/') {
                    put_file(root, &name, &text);
                }
            }
            fs::remove_dir_all(&work).unwrap();
            let mut now = tree(root);
            now.retain(|name, _| !name.starts_with("more/"));
            assert_eq!(now, old_and_new().0);
            assert_eq!(settle(root, FROM, true), Settled::Nothing);
            assert!(Lock::make(root).is_ok());
        }
    }

    /// A folder of the version that goes is somewhere else now, with a link in its place.
    #[test]
    fn nothing_is_removed_through_a_link() {
        let (d, mut change) = folder();
        let root = d.path();
        let outside = tempfile::tempdir().unwrap();
        put_file(outside.path(), "deep/D.txt", "the player's");
        fs::create_dir(outside.path().join("empty")).unwrap();
        change.leaves.push("gone/empty".into());
        fs::remove_dir_all(root.join("gone")).unwrap();
        crate::test_fs::link_dir(outside.path(), &root.join("gone"));
        swap(&Disk::real(), root, &change).unwrap();
        assert!(!root.join("mods/Gone.u").exists(), "the others go");
        opened(root, TO).unwrap();
        assert!(tidy(root, Duration::ZERO));
        let theirs = outside.path().join("deep/D.txt");
        assert_eq!(fs::read_to_string(theirs).unwrap(), "the player's");
        assert!(outside.path().join("empty").is_dir());
        assert!(root.join("gone").is_symlink());
    }

    /// The swap was cut short, and before the next start the player moved a folder and made a link to it.
    #[test]
    fn an_undo_does_not_go_through_a_link() {
        for name in ["mods/A.u", "more/deep/C.txt"] {
            let dir = name.split('/').next().unwrap();
            for links in [cfg!(unix), false] {
                // Every stop at which the new file is in its place.
                let mut stops = 0;
                for at in 0.. {
                    let (d, change) = folder();
                    let root = d.path();
                    let stopped = disk(links, Some(at), true);
                    if swap(&stopped, root, &change).is_ok() {
                        break;
                    }
                    if fs::read_to_string(root.join(name)).ok().as_deref() != Some("new") {
                        continue;
                    }
                    stops += 1;
                    let outside = tempfile::tempdir().unwrap();
                    put_file(outside.path(), &name[dir.len() + 1..], "the player's");
                    let theirs = tree(outside.path());
                    fs::rename(root.join(dir), root.join("aside")).unwrap();
                    crate::test_fs::link_dir(outside.path(), &root.join(dir));
                    let kept = root.join(DIR).join(OLD).join(name);
                    for _ in 0..2 {
                        let said = settle(root, FROM, true);
                        assert!(
                            matches!(&said, Settled::NotBack(why) if why.contains(name)),
                            "{name}, step {at}: {said:?}"
                        );
                        assert_eq!(tree(outside.path()), theirs, "{name}, step {at}");
                        assert_eq!(kept.exists(), name == "mods/A.u", "{name}, step {at}");
                    }
                    // The folder is back.
                    crate::test_fs::unlink_dir(&root.join(dir));
                    fs::rename(root.join("aside"), root.join(dir)).unwrap();
                    let said = settle(root, FROM, true);
                    assert!(matches!(said, Settled::Undone { .. }), "{said:?}");
                    assert_eq!(tree(root), old_and_new().0, "{name}, step {at}");
                }
                assert!(stops > 1, "{name}: {stops}");
            }
        }
    }

    /// Security software can hold both the old program and the new one while an undo changes them.
    #[test]
    fn an_undo_that_leaves_a_program_out_stops_before_the_other_one() {
        let (launcher, game) = (program(LAUNCHER), program(GAME));
        let mut out = 0;
        for at in 0.. {
            let (d, change) = folder();
            let root = d.path();
            swap(&disk(false, None, false), root, &change).unwrap();
            let mut fails = disk(false, Some(at), false);
            fails.test.row = 2;
            let result = undo_all(&fails, root);
            if fails.steps() <= at {
                result.unwrap();
                break;
            }
            let read = |name: &str| fs::read_to_string(root.join(name)).ok();
            if read(&launcher).is_none() {
                out += 1;
                assert_eq!(read(&game).as_deref(), Some("new"), "step {at}");
                assert_eq!(read("README.txt").as_deref(), Some("new"), "step {at}");
                let why = result.unwrap_err();
                assert!(why.contains(&launcher) && why.contains(&game), "{why}");
                // `rs3` is what the player can start.
                let said = settle(root, TO, false);
                assert!(matches!(said, Settled::Undone { .. }), "{said:?}");
            } else {
                let _ = undo_all(&Disk::real(), root);
            }
            assert_eq!(read(&launcher).as_deref(), Some("old"), "step {at}");
            settle(root, FROM, true);
            assert_eq!(tree(root), old_and_new().0, "step {at}");
        }
        assert_eq!(out, 1);
    }

    #[test]
    fn a_full_drive_does_not_keep_the_old_files_away() {
        let old = old_and_new().0;
        for links in [cfg!(unix), false] {
            let mut full = disk(links, None, false);
            full.test.full = true;
            let swapped = || {
                let (d, change) = folder();
                swap(&disk(links, None, false), d.path(), &change).unwrap();
                d
            };
            // The new launcher did not open, and the old one waited for it.
            let d = swapped();
            assert_eq!(undo_all(&full, d.path()), Ok(()));
            assert_eq!(tree(d.path()), old);
            assert!(matches!(
                settle(d.path(), FROM, true),
                Settled::Undone { .. }
            ));
            // Nobody waited: the start of the new one cannot be counted.
            let d = swapped();
            let said = settle_with(&full, d.path(), TO, true);
            assert!(
                matches!(
                    said,
                    Settled::Undone {
                        running_new: true,
                        ..
                    }
                ),
                "{said:?}"
            );
            assert_eq!(tree(d.path()), old);
            // It fills up in the middle of the swap.
            let (d, change) = folder();
            let root = d.path();
            assert!(swap(&disk(links, Some(4), true), root, &change).is_err());
            let said = settle_with(&full, root, FROM, true);
            assert!(matches!(said, Settled::Undone { .. }), "{said:?}");
            assert_eq!(tree(root), old);
        }
    }

    /// Security software can hold the old program while it is put back.
    #[test]
    fn the_place_of_a_program_is_never_left_empty_by_an_undo() {
        let mut failed = 0;
        for at in 0.. {
            let (d, change) = folder();
            let root = d.path();
            swap(&disk(false, None, false), root, &change).unwrap();
            let fails = disk(false, Some(at), false);
            let result = undo_all(&fails, root);
            for name in &change.files {
                let there = root.join(name).exists();
                assert!(
                    there || ["mods/B.u", "more/deep/C.txt"].contains(&&**name),
                    "step {at}: {name}"
                );
            }
            if fails.steps() <= at {
                result.unwrap();
                break;
            }
            failed += u32::from(result.is_err());
            let running = if fs::read_to_string(root.join(program(LAUNCHER))).unwrap() == "new" {
                TO
            } else {
                FROM
            };
            for _ in 0..2 {
                settle(root, running, true);
            }
            let now = tree(root);
            assert!(now == old_and_new().0, "step {at}: {now:?}");
        }
        assert!(failed > 10, "{failed}");
    }

    /// A program that still ended kept its file then.
    #[test]
    fn what_is_left_of_an_undone_update_does_not_refuse_the_next_one() {
        let (d, change) = folder();
        swap(&Disk::real(), d.path(), &change).unwrap();
        undo_all(&Disk::real(), d.path()).unwrap();
        let lock = Lock::make(d.path()).unwrap();
        assert!(!d.path().join(DIR).join(JOURNAL).exists());
        assert!(clean(d.path(), lock));
    }

    #[test]
    fn what_stands_in_the_way_is_said_before_anything_changes() {
        let why = |root: &Path, change: &Change| {
            let before = tree(root);
            let result = swap(&Disk::real(), root, change);
            assert_eq!(tree(root), before);
            assert!(!root.join(DIR).join(JOURNAL).exists());
            match result {
                Err(Failure::Kept(why)) => why,
                r => panic!("{r:?}"),
            }
        };
        let (d, change) = folder();
        fs::create_dir(d.path().join("mods/B.u")).unwrap();
        assert!(why(d.path(), &change).contains("is a folder"));
        let (d, change) = folder();
        fs::write(d.path().join("more"), "a file").unwrap();
        assert!(why(d.path(), &change).contains("no plain folder"));
        let (d, change) = folder();
        let elsewhere = tempfile::tempdir().unwrap();
        crate::test_fs::link_dir(elsewhere.path(), &d.path().join("more"));
        assert!(why(d.path(), &change).contains("no plain folder"));
        let (d, _) = folder();
        assert!(
            ["open-r63-update/lock", "Open-R63-Previous/files/rs3"]
                .into_iter()
                .all(|name| {
                    let files = vec![name.into()];
                    why(
                        d.path(),
                        &Change {
                            files,
                            ..Change::default()
                        },
                    )
                    .contains("no name")
                })
        );
    }

    #[test]
    fn two_updates_of_one_folder_do_not_meet() {
        let d = tempfile::tempdir().unwrap();
        let first = Lock::make(d.path()).unwrap();
        fs::write(d.path().join(DIR).join("download"), "half").unwrap();
        assert!(matches!(Lock::make(d.path()), Err(Failure::Kept(why)) if why.contains("Another")));
        assert_eq!(settle(d.path(), FROM, true), Settled::Nothing);
        assert!(
            d.path().join(DIR).join("download").exists(),
            "the other one's"
        );
        // It was killed: the next one begins anew.
        drop(first);
        let second = Lock::make(d.path()).unwrap();
        assert!(!d.path().join(DIR).join("download").exists());
        assert!(clean(d.path(), second));
        assert!(!d.path().join(DIR).exists());
        // What a killed one left is deleted by the next start.
        drop(Lock::make(d.path()).unwrap());
        assert_eq!(settle(d.path(), FROM, true), Settled::Nothing);
        assert!(!d.path().join(DIR).exists());
    }
}
