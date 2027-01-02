//! The launcher replaces itself, and the game program beside it, with a newer release: the signed list
//! ([`list`]), the download ([`fetch`]), the unpacking ([`unpack`]), the swap of the files and its undo
//! ([`swap`]), the version that is kept and the way back to it ([`previous`]), the programs that run
//! ([`programs`]) and where none of it is done ([`place`]).
//!
//! The design is in `docs/superpowers/specs/2026-12-31-launcher-update.md`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::AcqRel, Ordering::Acquire};
use std::time::Duration;

use crate::launcher::GameLock;
use crate::setup::copy::free_space;
use crate::setup::releases::running_from;
use crate::setup::size_text;

pub mod fetch;
pub mod list;
pub mod place;
pub mod previous;
pub mod programs;
pub mod swap;
pub mod unpack;

#[cfg(test)]
#[path = "../../tests/made_up_release/mod.rs"]
mod made_up_release;

pub use fetch::Source;
pub use swap::{Settled, awaited, give_up, opened, settle, tidy};

/// The files of a release that say what is in it.
pub const LIST: &str = "updates.json";
pub const SIGNATURE: &str = "updates.json.sig";

/// The two programs of a release, without `.exe`.
pub const LAUNCHER: &str = "open-r63";
pub const GAME: &str = "rs3";

/// A program's file on this system.
pub fn program(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Why there is no update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The player stopped it. Nothing was changed.
    Stopped,
    /// Why, for the player. The old version is there and whole.
    Kept(String),
    /// Why, for the player. The old version could not be put back whole.
    NotBack(String),
}

pub(crate) fn kept(why: impl Into<String>) -> Failure {
    Failure::Kept(why.into())
}

/// Whether an update can still be stopped. The window and the thread that updates agree on it once: the player
/// stopped it, or the files are being swapped and the launcher has to stay.
#[derive(Debug, Default)]
pub struct Stop(AtomicU8);

const ASKED: u8 = 1;
const SWAPS: u8 = 2;

impl Stop {
    /// Asks for the stop. `false`: it is too late for that.
    pub fn ask(&self) -> bool {
        self.become_one(ASKED)
    }

    pub fn is_asked(&self) -> bool {
        self.0.load(Acquire) == ASKED
    }

    /// The files are swapped now, unless somebody asked for the stop before.
    pub fn swap(&self) -> Result<(), Failure> {
        if self.become_one(SWAPS) {
            Ok(())
        } else {
            Err(Failure::Stopped)
        }
    }

    fn become_one(&self, what: u8) -> bool {
        let was = self.0.compare_exchange(0, what, AcqRel, Acquire);
        was.map_or_else(|was| was == what, |_| true)
    }
}

/// How far an update or a going back is. The second one begins with `Check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    List,
    Download {
        done: u64,
        total: u64,
    },
    Unpack,
    Check,
    /// From here on it cannot be stopped.
    Swap,
    Restart,
}

/// The update that the player asked for.
#[derive(Debug, Clone)]
pub struct Update {
    pub source: Source,
    /// The folder with the programs.
    pub folder: PathBuf,
    /// The version that runs.
    pub running: String,
    /// The tag of the release that was offered.
    pub tag: String,
    /// The player's data, whose lock keeps games away.
    pub data: PathBuf,
}

/// The way back that the player asked for: to the version that is kept, or from there to the newer one again.
#[derive(Debug, Clone)]
pub struct Back {
    /// As in [`Update`].
    pub folder: PathBuf,
    pub running: String,
    pub data: PathBuf,
    /// The version that is kept.
    pub to: String,
}

/// The new files are in their places, and the old ones beside them until the new launcher is open.
#[derive(Debug)]
pub struct Placed {
    folder: PathBuf,
    lock: swap::Lock,
    version: String,
    files: Vec<unpack::File>,
}

/// Downloads the release, checks it and puts it in the place of the running one. On any failure
/// the folder is as it was, or [`Failure::NotBack`] says that it is not.
pub fn install(u: &Update, stop: &Stop, tell: &mut dyn FnMut(Step)) -> Result<Placed, Failure> {
    let had_data = has_files(&u.data);
    let lock = swap::Lock::make(&u.folder)?;
    let placed = prepare(u, stop, tell).and_then(|(files, to)| {
        stop.swap()?;
        tell(Step::Swap);
        let change = change(&files, &u.running, &to);
        put_in(&u.folder, (&u.data, had_data), &files, &change)?;
        Ok((files, to))
    });
    end(&u.folder, lock, placed)
}

/// Puts the version that is kept in the place of the running one, as [`install`] does it with a new one.
pub fn go_back(b: &Back, stop: &Stop, tell: &mut dyn FnMut(Step)) -> Result<Placed, Failure> {
    let had_data = has_files(&b.data);
    let lock = swap::Lock::make(&b.folder)?;
    let placed = take_out(b, stop, tell).and_then(|ready| {
        stop.swap()?;
        tell(Step::Swap);
        let change = swap::Change {
            removes: ready.removes,
            leaves: ready.leaves,
            ..change(&ready.files, &b.running, &b.to)
        };
        put_in(&b.folder, (&b.data, had_data), &ready.files, &change)?;
        Ok((ready.files, b.to.clone()))
    });
    end(&b.folder, lock, placed)
}

fn change(files: &[unpack::File], from: &str, to: &str) -> swap::Change {
    swap::Change {
        from: from.into(),
        to: to.into(),
        files: files.iter().map(|f| f.name.clone()).collect(),
        ..swap::Change::default()
    }
}

fn end(
    folder: &Path,
    lock: swap::Lock,
    placed: Result<(Vec<unpack::File>, String), Failure>,
) -> Result<Placed, Failure> {
    match placed {
        Ok((files, version)) => Ok(Placed {
            folder: folder.into(),
            lock,
            version,
            files,
        }),
        Err(why) => {
            // With files that are not back, their journal and they themselves are still needed.
            if !matches!(why, Failure::NotBack(_)) {
                swap::clean(folder, lock);
            }
            Err(why)
        }
    }
}

fn stopped(stop: &Stop) -> Result<(), Failure> {
    if stop.is_asked() {
        Err(Failure::Stopped)
    } else {
        Ok(())
    }
}

/// Everything before the first file of the player's folder changes. Returns the new files and
/// their version.
fn prepare(
    u: &Update,
    stop: &Stop,
    tell: &mut dyn FnMut(Step),
) -> Result<(Vec<unpack::File>, String), Failure> {
    tell(Step::List);
    let text = fetch::small(&u.source, &u.tag, LIST, list::LONGEST, stop)?;
    let signature = fetch::small(&u.source, &u.tag, SIGNATURE, 64, stop)?;
    let running = running_from(&u.running);
    let package = list::read(&text, &signature, u.source.keys(), &u.tag, &running)?;
    if package.program != program(LAUNCHER) {
        return Err(kept(
            "The launcher has another name in the new release, so it cannot replace this one.",
        ));
    }

    // The archive, what is in it, and some room to spare.
    room(&u.folder, package.size.saturating_mul(5))?;

    let work = u.folder.join(swap::DIR);
    let archive = work.join("download");
    fetch::archive(&u.source, &u.tag, &package, &archive, stop, &mut |done| {
        tell(Step::Download {
            done,
            total: package.size,
        });
    })?;

    tell(Step::Unpack);
    let new = work.join(swap::NEW);
    let files = unpack::unpack(&archive, &package.top, &new, stop)?;
    let _ = std::fs::remove_file(&archive);
    for needed in [LAUNCHER, GAME].map(program) {
        if !files.iter().any(|f| f.name == needed) {
            return Err(kept(format!("The download has no {needed} in it.")));
        }
    }

    tell(Step::Check);
    check(&new, &files, &package.version, stop)?;
    Ok((files, package.version))
}

/// The same for the version that is kept.
fn take_out(b: &Back, stop: &Stop, tell: &mut dyn FnMut(Step)) -> Result<previous::Ready, Failure> {
    tell(Step::Check);
    let size = previous::size(&b.folder, &b.running, &b.to)?;
    room(&b.folder, size.saturating_add(size / 10))?;
    let new = b.folder.join(swap::DIR).join(swap::NEW);
    let ready = previous::take_out(&b.folder, &b.running, &b.to, &new, stop)?;
    check(&new, &ready.files, &b.to, stop)?;
    Ok(ready)
}

fn room(folder: &Path, needed: u64) -> Result<(), Failure> {
    match free_space(folder).filter(|free| *free < needed) {
        Some(free) => Err(kept(format!(
            "This needs {} of free space beside the launcher, and there is {}.",
            size_text(needed),
            size_text(free)
        ))),
        None => Ok(()),
    }
}

/// Whether both programs in `new` run here, and all files are there after that.
fn check(new: &Path, files: &[unpack::File], version: &str, stop: &Stop) -> Result<(), Failure> {
    for name in [GAME, LAUNCHER] {
        programs::says_version(new, name, version, stop)?;
    }
    unpack::all_there(new, files)?;
    stopped(stop)
}

/// Whether the player's folder is there. An empty one can be the place of a drive that was taken out.
fn has_files(data: &Path) -> bool {
    match std::fs::read_dir(data) {
        Ok(mut files) => files.next().is_some(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// `data`: the player's folder, and whether it was there when the update began.
fn put_in(
    folder: &Path,
    (data, had_data): (&Path, bool),
    files: &[unpack::File],
    change: &swap::Change,
) -> Result<(), Failure> {
    let others = programs::others(folder);
    if let Some(why) = place::in_use(&others) {
        return Err(Failure::Kept(why));
    }
    // Held until the files are swapped: no game starts, and no copy of mod files runs. Without the player's folder
    // there is neither, and the lock would make a new one, which looks as if all saves were gone.
    let there = has_files(data);
    if had_data && !there {
        return Err(kept(format!(
            "The folder with your saves and settings is not there any more: {}. Connect its drive, and try again.",
            data.display()
        )));
    }
    let _game = match there.then(|| GameLock::take(data)) {
        None => None,
        Some(Ok(Some(lock))) => Some(lock),
        Some(Ok(None)) => {
            return Err(kept(
                "A game is running, or mod files are being copied. Try again when that is done.",
            ));
        }
        // As a game that is started: it runs without the lock then.
        Some(Err(_)) => None,
    };
    swap::swap(&swap::Disk::real(), folder, change)?;
    // Security software may take a file away as soon as it stands there.
    if let Err(Failure::Kept(why)) = unpack::all_there(folder, files) {
        return Err(put_back(folder, why));
    }
    Ok(())
}

fn put_back(folder: &Path, why: String) -> Failure {
    match swap::undo_all(&swap::Disk::real(), folder) {
        Ok(()) => Failure::Kept(why),
        Err(e) => Failure::NotBack(format!("{why} {e}")),
    }
}

impl Placed {
    /// Starts the new launcher and waits until its window is open: then this process has to end. When
    /// the new one does not open it within `patience`, it is ended and the old files are put back.
    pub fn hand_over(self, patience: Duration) -> Result<(), Failure> {
        let Some(why) = programs::open_new(&self.folder, &self.version, patience) else {
            return Ok(());
        };
        let gone = unpack::all_there(&self.folder, &self.files);
        let why = match gone {
            Err(Failure::Kept(gone)) => gone,
            _ => why,
        };
        let failure = put_back(&self.folder, why);
        if !matches!(failure, Failure::NotBack(_)) {
            swap::clean(&self.folder, self.lock);
        }
        Err(failure)
    }
}

/// What the player reads about a file that the system or its security software does not allow.
pub(crate) fn blocked(name: &str, how: &str) -> String {
    format!(
        "Windows or your security software {how} {name}, a file of Open-R63. The programs are not \
         signed yet, so this can happen. Please leave the file where it was put, and tell us which security \
         software you have and what it said."
    )
}

/// Whether an error is security software's, or a rule of the system about programs.
pub(crate) fn is_blocked(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(225 | 226 | 1260 | 4551))
}

/// Why a file could not be written or moved, for the player.
pub(crate) fn file_trouble(name: &str, e: &std::io::Error) -> String {
    if is_blocked(e) {
        blocked(name, "blocked")
    } else if e.kind() == std::io::ErrorKind::StorageFull {
        format!("The drive is full: {name} could not be written.")
    } else {
        format!("{name}: {e}.")
    }
}
