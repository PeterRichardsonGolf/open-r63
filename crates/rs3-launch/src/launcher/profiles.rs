//! What a launcher does to mod profiles: rename, remove and restore them, repair their mod files
//! and import a pack that has another copy of a mod.
//!
//! **Removed profiles** wait in `<data>/removed-profiles/<id>/` for 30 days: the profile file,
//! its overlay and the layers no other profile uses. Removing and restoring only rename folders
//! and files inside the data folder. Each writes down its renames first, and the profile file is
//! renamed first when removing and last when restoring. So wherever a crash stops them, the
//! profile is either still in use or in the list of removed ones, and the next change of any
//! profile finishes the rest. What is read back is checked: a name or a path that could leave the
//! data folder makes the file count as unreadable, and nothing is moved.
//!
//! **A refresh** of the profiles that have older files copies the new ones to a place of their own
//! first. Nothing of a profile changes before all of them are there; then it writes down its
//! renames and does them. So a profile is wholly the old one or wholly the new one, also when the
//! rest of the renames has to wait for the next start.
//!
//! **Source records** (`<data>/mods/<layer>.source.json`) say which folder a layer was copied
//! from and what each file was: its path, size and, for a package, GUID.
//!
//! **The program's own layers** ([`is_built_in`]) are no profile's: they stay in `mods/` whatever
//! happens to a profile that names them, and nothing here copies or repairs them.
//!
//! Every function that changes something holds the [`GameLock`] while it does, so none works
//! while the game is running.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::GameLock;
use crate::builtin_layers::is_built_in;
use crate::modimport::{
    ImportPlan, ImportReport, PlannedLayer, copy_save, import_plan, layer_dir, restore_interrupted,
};
use crate::modprofile::{ModProfile, valid_name};
use crate::setup::copy::{
    CopyReport, FileId, Meter, Progress, check_copy, child_ci, clear_dir, copy_missing, same_bytes,
    write_whole,
};
use crate::setup::run::{STEAM_PREFIX, layers_named};
use crate::setup::state::{SetupState, strip_verbatim};

const HOLDING: &str = "removed-profiles";
/// What the entry of a removed profile holds: [`Entry`], the profile file and the overlay. The
/// layers are under `mods/`, as in the data folder.
const ENTRY: &str = "entry.json";
const PROFILE: &str = "profile.json";
const OVERLAY: &str = "overlay";
/// An entry on its way out has its folder renamed to this first.
const DELETING: &str = ".deleting-";
const RENAMING: &str = ".renaming.json";
/// The renames that end a [`Refresh`].
const REFRESHING: &str = ".refreshing.json";
/// Where a refresh keeps its files until then: the new ones under [`NEW`], and those that nobody
/// needs after it under [`OLD`], both as in the data folder.
const REFRESH: &str = "mods/.refreshing";
const NEW: &str = "new";
const OLD: &str = "old";

const KEEP_DAYS: u64 = 30;
const DAY: u64 = 24 * 60 * 60;
/// 2026-01-01. A profile removed before this was removed under a clock that was not set.
const FIRST_REMOVAL: u64 = 20_454 * DAY;

/// Why a profile was not renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameError {
    /// Another profile has the name (in any case).
    NameTaken,
    /// The name cannot be a file name on every system: why.
    BadName(String),
    Io(String),
}

/// A removed profile that can be restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    pub when: SystemTime,
    /// Days until it is deleted.
    pub days_left: u32,
    pub bytes: u64,
    /// Its folder's name in the holding folder.
    id: String,
}

/// What a repair did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepairReport {
    /// The mod files copied from the source again.
    pub copied: Vec<PathBuf>,
    /// Where the damaged files they replaced are now.
    pub kept: Vec<PathBuf>,
    /// Layers with no source record, which were not looked at.
    pub unchecked: Vec<String>,
}

/// Why a profile was not repaired. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairError {
    /// The folder the mod files came from is unknown or gone, or its files are not the same any more.
    SourceGone,
    Io(String),
}

/// What to do with a mod the player has when a pack has another copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Newer {
    /// Make a second profile, `Name (pack)`.
    KeepBoth,
    /// The old profile goes to the removed ones; the new one gets its name, plans and key binds.
    Replace,
    Skip,
}

// ---- Changing one thing at a time

/// Takes the game lock and finishes what an earlier change left undone when it was cut short.
pub(crate) fn begin(data: &Path) -> Result<GameLock, String> {
    let lock = GameLock::take(data)
        .map_err(|e| format!("{}: {e}", data.display()))?
        .ok_or(
            "The game is running, or its files are being changed. Try again when that is done.",
        )?;
    finish_interrupted(data)?;
    Ok(lock)
}

/// Finishes what an earlier change left undone, for a caller that holds the game lock already. An
/// error when the files of mod profiles are still half changed.
pub fn finish_interrupted(data: &Path) -> Result<(), String> {
    settle(data);
    if is_half_refreshed(data) {
        return Err(HALF_REFRESHED.into());
    }
    if let Some(r) = read_renaming(data)
        && rename_moves(&r)
            .iter()
            .any(|(from, to)| exists(&data.join(to)) && !exists(&data.join(from)))
    {
        // Played now, it would get a new, empty overlay, and the old one could never join it.
        return Err(format!(
            "{} has only half of its new name, {}, and the rest cannot be done yet. \
             Close programs that use its files and try again.",
            r.from, r.to
        ));
    }
    Ok(())
}

/// The files of mod profiles are half changed: the next start, or the next change of the profiles,
/// finishes it.
pub(crate) fn is_half_refreshed(data: &Path) -> bool {
    exists(&data.join(REFRESHING))
}

const HALF_REFRESHED: &str = "An update of the mod files was cut short and cannot be finished yet. \
    Close programs that use them and try again.";

/// Finishes the renames that were written down and not done. What cannot be finished now stays
/// written down for the next time.
fn settle(data: &Path) {
    let journal = data.join(REFRESHING);
    if let Some(swaps) = read_json::<Vec<Swap>>(&journal)
        && swaps.iter().all(Swap::stays_inside)
        && swaps.iter().try_for_each(|s| s.swap(data)).is_ok()
    {
        let _ = std::fs::remove_file(&journal);
    }
    if !exists(&journal) && real_dir(&data.join(REFRESH)) {
        let _ = std::fs::remove_dir_all(data.join(REFRESH));
    }
    if let Some(r) = read_renaming(data) {
        let _ = finish_rename(data, &r);
    }
    for (dir, entry) in entries(data) {
        let _ = match &entry.step {
            // Cut short before the profile file moved: the profile is still in use.
            Step::Removing { .. } if !dir.join(PROFILE).exists() => {
                drop_entry(&dir);
                Ok(())
            }
            Step::Removing { .. } => finish_remove(data, &dir, entry),
            Step::Restoring { .. } => finish_restore(data, &dir, entry),
            Step::Removed => Ok(()),
        };
    }
    for dir in folders(&data.join(HOLDING)) {
        if file_name(&dir).starts_with(DELETING) && real_dir(&dir) && real_dir(&data.join(HOLDING))
        {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// A rename inside the data folder: from and to, relative to it.
type Move = (PathBuf, PathBuf);

/// Whether both ends of a rename that was read from a file are inside the data folder.
fn stays_inside(m: &Move) -> bool {
    let inside = |p: &Path| {
        p.components().next().is_some() && p.components().all(|c| matches!(c, Component::Normal(_)))
    };
    inside(&m.0) && inside(&m.1)
}

/// Does the renames in order, leaving out those already done (nothing at `from`). On an error
/// it puts back what it had moved, last first, as far as that goes.
fn move_all(data: &Path, moves: &[Move]) -> Result<(), String> {
    let mut done = Vec::new();
    for (from, to) in moves {
        let (from, to) = (data.join(from), data.join(to));
        match move_one(&from, &to) {
            Ok(true) => done.push((from, to)),
            Ok(false) => {}
            Err(e) => {
                roll_back(&done);
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Puts back what was moved, last first. It stops at the first that cannot go back, so the
/// profile file, which a removal moves first, goes back only after everything else has.
fn roll_back(done: &[Move]) {
    for (from, to) in done.iter().rev() {
        if move_one(to, from).is_err() {
            break;
        }
    }
}

fn move_back(data: &Path, moves: &[Move]) {
    let done: Vec<Move> = moves
        .iter()
        .map(|(from, to)| (data.join(from), data.join(to)))
        .collect();
    roll_back(&done);
}

/// Renames `from` to `to`, never over something. Returns whether there was something to rename.
fn move_one(from: &Path, to: &Path) -> Result<bool, String> {
    if !exists(from) {
        return Ok(false);
    }
    // On a disk that ignores case, a name that differs only in case is the same file.
    let same = || same_name(&file_name(from), &file_name(to)) && canonical(from) == canonical(to);
    if exists(to) && !same() {
        return Err(format!("{} is there already", to.display()));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::rename(from, to)
        .map_err(|e| format!("moving {} to {}: {e}", from.display(), to.display()))?;
    Ok(true)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    write_json_io(path, value).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_json_io(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let text = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    write_whole(path, &text)
}

/// Something is there: a file, a folder or a link (which is not followed).
fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// A folder that is not a link.
fn real_dir(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Something is there under exactly this name, on a disk that ignores case too.
fn is_spelled(p: &Path) -> bool {
    let dir = p.parent().and_then(|dir| std::fs::read_dir(dir).ok());
    dir.into_iter()
        .flatten()
        .flatten()
        .any(|e| Some(e.file_name().as_os_str()) == p.file_name())
}

fn canonical(p: &Path) -> Option<PathBuf> {
    p.canonicalize().ok().map(|p| strip_verbatim(&p))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The folders (and links to folders) in `dir`, sorted.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

// ---- Names

/// Names are the same when a disk that ignores case would say so.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Whether every system can hold a profile file and folder of this name; else why not.
fn check_name(name: &str) -> Result<(), String> {
    let device = |stem: &str| {
        let s = stem.trim_end().to_uppercase();
        let numbered = |s: &str| {
            let mut c = s.chars();
            matches!(
                (c.next(), c.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        };
        ["CON", "PRN", "AUX", "NUL"].contains(&s.as_str())
            || s.strip_prefix("COM")
                .or(s.strip_prefix("LPT"))
                .is_some_and(numbered)
    };
    if name.trim().is_empty() {
        Err("The name is empty.".into())
    } else if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || "<>:\"/\\|?*".contains(*c))
    {
        Err(if c.is_control() {
            "A name has no control characters.".into()
        } else {
            format!("The character {c} cannot be in a name.")
        })
    } else if name.ends_with(['.', ' ']) {
        Err("A name cannot end with a dot or a space.".into())
    } else if device(name.split('.').next().unwrap_or_default()) {
        Err("Windows keeps this name for itself.".into())
    } else if name.len() > 200 {
        // A file name has at most 255 bytes, and some are for what we add to it.
        Err("The name is too long.".into())
    } else {
        valid_name(name)
    }
}

fn is_vanilla(name: &str) -> bool {
    same_name(name, "vanilla")
}

/// `name`, or the first free one of `name (tag)`, `name (tag 2)`...
fn free_name(name: &str, tag: &str, taken: &dyn Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    tagged_name(name, tag, taken)
}

fn tagged_name(name: &str, tag: &str, taken: &dyn Fn(&str) -> bool) -> String {
    std::iter::once(format!("{name} ({tag})"))
        .chain((2..).map(|n| format!("{name} ({tag} {n})")))
        .find(|n| !taken(n))
        .expect("the numbers do not run out")
}

/// A profile has the name, or an overlay folder without a profile does.
fn profile_taken(data: &Path, name: &str) -> bool {
    ModProfile::list(data).iter().any(|n| same_name(n, name))
        || folders(&data.join("overlays"))
            .iter()
            .any(|d| same_name(&file_name(d), name))
}

/// A layer (or the source record of one) has the name.
fn layer_taken(mods: &Path, name: &str) -> bool {
    let record = SourceRecord::file(name);
    std::fs::read_dir(mods)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .any(|n| same_name(&n, name) || same_name(&n, &record))
}

/// The profile, with every layer name checked to stay inside `mods/`.
fn open_profile(data: &Path, name: &str) -> Result<ModProfile, String> {
    let p = ModProfile::load(data, name)?;
    check_names(&p)?;
    Ok(p)
}

/// The profile's own name and its layers' can be used as file names.
fn check_names(p: &ModProfile) -> Result<(), String> {
    valid_name(&p.name).map_err(|e| format!("profile {e}"))?;
    p.layers
        .iter()
        .try_for_each(|l| valid_name(l).map_err(|e| format!("profile {}: layer {e}", p.name)))
}

/// A profile file that is not in its usual place or has another name in it.
fn read_profile(file: &Path) -> Result<ModProfile, String> {
    let p: ModProfile = read_json(file).ok_or_else(|| format!("cannot read {}", file.display()))?;
    check_names(&p)?;
    Ok(p)
}

fn profile_file(name: &str) -> PathBuf {
    Path::new("mod-profiles").join(format!("{name}.json"))
}

fn overlay_folder(name: &str) -> PathBuf {
    Path::new("overlays").join(name)
}

/// Changes where setup fills the profiles' saves from. A state that cannot be written keeps the
/// old name, which only means that setup does not complete an interrupted copy.
fn change_save_sources(data: &Path, change: impl FnOnce(&mut BTreeMap<String, Vec<PathBuf>>)) {
    if let Some(mut s) = SetupState::load(data) {
        let before = s.save_sources.clone();
        change(&mut s.save_sources);
        if s.save_sources != before {
            let _ = s.save(data);
        }
    }
}

// ---- Rename

/// A rename under way.
#[derive(Serialize, Deserialize)]
struct Renaming {
    from: String,
    to: String,
}

fn rename_moves(r: &Renaming) -> [Move; 2] {
    [
        (overlay_folder(&r.from), overlay_folder(&r.to)),
        (profile_file(&r.from), profile_file(&r.to)),
    ]
}

/// Gives the profile `from` the name `to`, with its saves, plans and key binds.
pub fn rename(data: &Path, from: &str, to: &str) -> Result<(), RenameError> {
    check_name(to).map_err(RenameError::BadName)?;
    let _lock = begin(data).map_err(RenameError::Io)?;
    if is_vanilla(from) {
        return Err(RenameError::Io(
            "Vanilla is built in and keeps its name.".into(),
        ));
    }
    open_profile(data, from).map_err(RenameError::Io)?;
    if from == to {
        return Ok(());
    }
    // Its own name in another case is free.
    let others = ModProfile::list(data)
        .into_iter()
        .chain(folders(&data.join("overlays")).iter().map(|d| file_name(d)))
        .any(|n| n != from && same_name(&n, to));
    if others {
        return Err(RenameError::NameTaken);
    }
    let r = Renaming {
        from: from.into(),
        to: to.into(),
    };
    write_json(&data.join(RENAMING), &r).map_err(RenameError::Io)?;
    finish_rename(data, &r).map_err(RenameError::Io)
}

/// The rename that was written down and is not done.
fn read_renaming(data: &Path) -> Option<Renaming> {
    read_json::<Renaming>(&data.join(RENAMING))
        .filter(|r| valid_name(&r.from).and(valid_name(&r.to)).is_ok())
}

fn finish_rename(data: &Path, r: &Renaming) -> Result<(), String> {
    let moves = rename_moves(r);
    let file = data.join(profile_file(&r.to));
    let old = data.join(profile_file(&r.from));
    let profile = read_profile(if exists(&old) { &old } else { &file });
    let done = profile.and_then(|mut p| {
        move_all(data, &moves)?;
        p.name = r.to.clone();
        p.save(data).map_err(|e| {
            move_back(data, &moves);
            format!("{}: {e}", file.display())
        })
    });
    if done.is_ok() {
        change_save_sources(data, |s| {
            if let Some(from) = s.remove(&r.from) {
                s.insert(r.to.clone(), from);
            }
        });
    }
    // Not while something still has the new name: the next change goes on from there.
    if done.is_ok() || !moves.iter().any(|(_, to)| is_spelled(&data.join(to))) {
        let _ = std::fs::remove_file(data.join(RENAMING));
    }
    done
}

// ---- Removed profiles

/// What is known of a removed profile, beside its files.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    name: String,
    /// Seconds since 1970.
    when: u64,
    /// When a purge first saw it 30 days old.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    old_since: Option<u64>,
    step: Step,
    layers: Vec<EntryLayer>,
    /// The profile's `SetupState::save_sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    save_sources: Option<Vec<PathBuf>>,
}

/// A layer of a removed profile. It may be with the entry, still in `mods/` for another profile, or with
/// the entry of a profile removed later. Its record tells it from another layer of the same name.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct EntryLayer {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    record: Option<SourceRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Removing {
        moves: Vec<Move>,
    },
    Removed,
    /// `was` is the profile in the entry; `new` has the names it gets.
    Restoring {
        was: Box<ModProfile>,
        new: Box<ModProfile>,
        moves: Vec<Move>,
    },
}

/// The holding folder; an error when it is a link or a file.
fn holding(data: &Path) -> Result<PathBuf, String> {
    let dir = data.join(HOLDING);
    if exists(&dir) && !real_dir(&dir) {
        return Err(format!(
            "{} is a link or a file, not a folder",
            dir.display()
        ));
    }
    Ok(dir)
}

/// The entry in `dir`; none when it cannot be read or says something that could leave the data
/// folder.
fn read_entry(dir: &Path) -> Option<Entry> {
    let e: Entry = read_json(&dir.join(ENTRY))?;
    let moves_ok = |moves: &[Move]| moves.iter().all(stays_inside);
    let step_ok = match &e.step {
        Step::Removing { moves } => moves_ok(moves),
        Step::Removed => true,
        Step::Restoring { was, new, moves } => {
            moves_ok(moves) && check_names(was).and(check_names(new)).is_ok()
        }
    };
    let names_ok =
        valid_name(&e.name).is_ok() && e.layers.iter().all(|l| valid_name(&l.name).is_ok());
    (step_ok && names_ok).then_some(e)
}

/// The entries of the holding folder. A link is not one.
fn entries(data: &Path) -> Vec<(PathBuf, Entry)> {
    let Ok(dir) = holding(data) else {
        return Vec::new();
    };
    folders(&dir)
        .into_iter()
        .filter(|d| real_dir(d) && !file_name(d).starts_with('.'))
        .filter_map(|d| read_entry(&d).map(|e| (d, e)))
        .collect()
}

fn find_entry(data: &Path, r: &Removed) -> Result<(PathBuf, Entry), String> {
    entries(data)
        .into_iter()
        .find(|(d, e)| file_name(d) == r.id && e.name == r.name)
        .ok_or_else(|| format!("{} is not among the removed profiles any more", r.name))
}

/// Takes away an entry whose files have all moved out. With anything else in it, it stays.
fn drop_entry(dir: &Path) {
    let _ = std::fs::remove_dir(dir.join("mods"));
    let rest = std::fs::read_dir(dir).into_iter().flatten().flatten();
    if rest.filter(|e| e.file_name() != ENTRY).count() > 0 {
        return;
    }
    let _ = std::fs::remove_file(dir.join(ENTRY));
    let _ = std::fs::remove_dir(dir);
    if let Some(holding) = dir.parent() {
        let _ = std::fs::remove_dir(holding);
    }
}

/// The layers profiles other than `except` use; none when one of them cannot be read (it may use
/// any layer).
fn layers_in_use(data: &Path, except: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for name in ModProfile::list(data).iter().filter(|n| *n != except) {
        match ModProfile::load(data, name) {
            Ok(p) => out.extend(p.layers),
            Err(_) => out.extend(layers_named(data, name)?),
        }
    }
    Some(out)
}

/// The renames that take a layer and its source record from one `mods` folder to another.
fn layer_moves(data: &Path, layer: &Path, to_mods: &Path, name: &str) -> Vec<Move> {
    let mut out = Vec::new();
    let mut add = |from: PathBuf, to: PathBuf| {
        let inside = |p: &Path| p.strip_prefix(data).unwrap_or(p).to_path_buf();
        out.push((inside(&from), inside(&to)));
    };
    add(layer.to_path_buf(), to_mods.join(name));
    if let Some(record) = layer
        .parent()
        .and_then(|mods| child_ci(mods, SourceRecord::file(&file_name(layer))))
    {
        add(record, to_mods.join(SourceRecord::file(name)));
    }
    out
}

/// Moves the profile `name` to the removed ones, with its overlay and the layers no other
/// profile uses. `keep_plans` first copies its plans into vanilla's, replacing none. Returns the
/// plans vanilla did not get (paths in the plan folder): it has another one of that name, or
/// they are links.
pub fn remove(
    data: &Path,
    name: &str,
    keep_plans: bool,
    now: SystemTime,
) -> Result<Vec<String>, String> {
    let _lock = begin(data)?;
    if is_vanilla(name) {
        return Err("Vanilla is built in and cannot be removed.".into());
    }
    let p = open_profile(data, name)?;
    let mut left_out = Vec::new();
    if keep_plans {
        let vanilla = ModProfile::vanilla().overlay_dir(data);
        left_out = copy_save_folder(data, &p.overlay_dir(data), &vanilla, "Plan")?;
    }
    remove_locked(data, name, now, &[])?;
    Ok(left_out)
}

/// Copies what is missing of `Save/<part>` from one overlay to another. Returns what was left
/// out, as paths in that folder: files that differ from the ones there, and links.
fn copy_save_folder(
    data: &Path,
    from: &Path,
    to: &Path,
    part: &str,
) -> Result<Vec<String>, String> {
    let folder = |overlay: &Path| {
        let save = child_ci(overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
        child_ci(&save, part).unwrap_or_else(|| save.join(part))
    };
    let (from, to) = (folder(from), folder(to));
    let report = copy_missing(&from, &to, data)
        .map_err(|e| format!("copying {} to {}: {e}", from.display(), to.display()))?;
    let mut out: Vec<String> = report
        .skipped_existing
        .iter()
        .map(|p| {
            p.strip_prefix(&to)
                .map_or_else(|_| p.display().to_string(), slashed)
        })
        .collect();
    links_in(&from, Path::new(""), &mut out);
    Ok(out)
}

/// The links under `root` at `rel`, itself included, as paths in `root`.
fn links_in(root: &Path, rel: &Path, out: &mut Vec<String>) {
    let at = root.join(rel);
    let Ok(m) = at.symlink_metadata() else { return };
    if m.is_symlink() {
        let name = if rel.as_os_str().is_empty() {
            at.display().to_string()
        } else {
            slashed(rel)
        };
        out.push(name);
    } else if m.is_dir() {
        for e in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            links_in(root, &rel.join(e.file_name()), out);
        }
    }
}

/// [`remove`] with the lock held. The layers named in `also_used` stay in `mods/` too.
fn remove_locked(
    data: &Path,
    name: &str,
    now: SystemTime,
    also_used: &[String],
) -> Result<PathBuf, String> {
    let (dir, entry) = start_remove(data, name, now, also_used)?;
    finish_remove(data, &dir, entry)?;
    Ok(dir)
}

/// Makes the entry and writes down the renames.
fn start_remove(
    data: &Path,
    name: &str,
    now: SystemTime,
    also_used: &[String],
) -> Result<(PathBuf, Entry), String> {
    let p = open_profile(data, name)?;
    let holding = holding(data)?;
    let when = seconds(now);
    std::fs::create_dir_all(&holding).map_err(|e| format!("{}: {e}", holding.display()))?;
    let dir = (1..)
        .map(|n| holding.join(format!("{when}-{n}")))
        .find(|d| !exists(d) && !exists(&holding.join(format!("{DELETING}{}", file_name(d)))))
        .expect("the numbers do not run out");
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let mods = data.join("mods");
    let inside = dir.strip_prefix(data).unwrap_or(&dir);
    let in_use = layers_in_use(data, name);
    let used = |l: &str| {
        in_use
            .as_ref()
            .is_none_or(|u| u.iter().chain(also_used).any(|n| same_name(n, l)))
    };
    // The profile file goes first: from then on the profile is a removed one.
    let mut moves = vec![(profile_file(name), inside.join(PROFILE))];
    let mut layers: Vec<EntryLayer> = Vec::new();
    for l in &p.layers {
        if is_built_in(l) || layers.iter().any(|have| same_name(&have.name, l)) {
            continue;
        }
        layers.push(EntryLayer {
            name: l.clone(),
            record: SourceRecord::read(&mods, l),
        });
        if let Some(at) = layer_dir(&mods, l).filter(|_| !used(l)) {
            moves.extend(layer_moves(data, &at, &dir.join("mods"), &file_name(&at)));
        }
    }
    if exists(&data.join(overlay_folder(name))) {
        moves.push((overlay_folder(name), inside.join(OVERLAY)));
    }
    let save_sources = SetupState::load(data).and_then(|s| s.save_sources.get(name).cloned());
    let entry = Entry {
        name: name.into(),
        when,
        old_since: None,
        step: Step::Removing { moves },
        layers,
        save_sources,
    };
    write_json(&dir.join(ENTRY), &entry).inspect_err(|_| drop_entry(&dir))?;
    Ok((dir, entry))
}

/// Does the renames. On an error the profile is back where it was.
fn finish_remove(data: &Path, dir: &Path, mut entry: Entry) -> Result<(), String> {
    let Step::Removing { moves } = std::mem::replace(&mut entry.step, Step::Removed) else {
        return Ok(());
    };
    let done = move_all(data, &moves).and_then(|()| {
        write_json(&dir.join(ENTRY), &entry).inspect_err(|_| move_back(data, &moves))
    });
    if let Err(e) = done {
        // Only when all of it went back. Else the entry keeps its renames to go on with.
        if !exists(&dir.join(PROFILE)) {
            drop_entry(dir);
        }
        return Err(e);
    }
    change_save_sources(data, |s| {
        s.remove(&entry.name);
    });
    Ok(())
}

fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The removed profiles, newest first.
pub fn removed(data: &Path) -> Vec<Removed> {
    removed_at(data, SystemTime::now())
}

fn removed_at(data: &Path, now: SystemTime) -> Vec<Removed> {
    let mut out: Vec<Removed> = entries(data)
        .into_iter()
        .filter(|(dir, _)| dir.join(PROFILE).is_file())
        .map(|(dir, e)| Removed {
            when: UNIX_EPOCH + Duration::from_secs(e.when),
            days_left: KEEP_DAYS.saturating_sub(days_since(&e, now)) as u32,
            bytes: bytes_in(&dir),
            id: file_name(&dir),
            name: e.name,
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.id.cmp(&a.id)));
    out
}

/// How many days ago it was removed; 0 when that time cannot be right.
fn days_since(e: &Entry, now: SystemTime) -> u64 {
    if e.when < FIRST_REMOVAL {
        return 0;
    }
    seconds(now).saturating_sub(e.when) / DAY
}

/// The size of the files under `dir`. Links are not followed.
fn bytes_in(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.path(), e.path().symlink_metadata().ok()?)))
        .map(|(p, m)| if m.is_dir() { bytes_in(&p) } else { m.len() })
        .sum()
}

/// Where a layer of the entry `own` is now: with it, in `mods/`, or with another entry. A layer
/// with the same record is the one meant whatever its name is now; else one with the name.
fn locate(
    data: &Path,
    own: &Path,
    others: &[(PathBuf, Entry)],
    layer: &EntryLayer,
) -> Option<PathBuf> {
    let places: Vec<PathBuf> = [own.join("mods"), data.join("mods")]
        .into_iter()
        .chain(
            others
                .iter()
                .filter(|(d, _)| d != own)
                .map(|(d, _)| d.join("mods")),
        )
        .collect();
    let same = |at: &PathBuf| {
        let record = at
            .parent()
            .and_then(|mods| SourceRecord::read(mods, &file_name(at)));
        record.map(|r| r.made) == layer.record.as_ref().map(|r| r.made.clone())
    };
    let by_record = || places.iter().flat_map(|mods| folders(mods)).find(same);
    layer
        .record
        .as_ref()
        .and_then(|_| by_record())
        .or_else(|| places.iter().find_map(|mods| layer_dir(mods, &layer.name)))
}

/// Puts a removed profile back and returns the name it got: its own, or `Name (restored)` when
/// that is taken now.
pub fn restore(data: &Path, r: &Removed) -> Result<String, String> {
    let _lock = begin(data)?;
    let (dir, _) = find_entry(data, r)?;
    restore_locked(data, &dir)
}

fn restore_locked(data: &Path, dir: &Path) -> Result<String, String> {
    let entry = read_entry(dir).ok_or_else(|| format!("cannot read {}", dir.display()))?;
    let (name, entry) = match &entry.step {
        // It stopped half-way: it goes on, with the names it had picked.
        Step::Restoring { new, .. } => (new.name.clone(), entry),
        Step::Removed => start_restore(data, dir, entry)?,
        // Some of it is still where it was, and `begin` could not move it.
        Step::Removing { .. } => return Err(half_moved(&entry)),
    };
    finish_restore(data, dir, entry)?;
    Ok(name)
}

/// Picks the names and writes them and the renames down.
fn start_restore(data: &Path, dir: &Path, mut entry: Entry) -> Result<(String, Entry), String> {
    let file = dir.join(PROFILE);
    let was = Box::new(read_profile(&file)?);
    let mods = data.join("mods");
    let others = entries(data);
    let name = free_name(&entry.name, "restored", &|n| profile_taken(data, n));
    let mut new = was.clone();
    new.name = name.clone();
    let mut moves = Vec::new();
    for l in &mut new.layers {
        let known = entry.layers.iter().find(|k| same_name(&k.name, l));
        let Some(at) = known.and_then(|k| locate(data, dir, &others, k)) else {
            continue;
        };
        if at.parent() == Some(&mods) {
            if !same_name(&file_name(&at), l) {
                *l = file_name(&at);
            }
            continue;
        }
        let planned = |n: &str| {
            moves
                .iter()
                .any(|(_, to): &Move| same_name(&file_name(to), n))
        };
        let to = free_name(&file_name(&at), "restored", &|n| {
            layer_taken(&mods, n) || planned(n)
        });
        moves.extend(layer_moves(data, &at, &mods, &to));
        if !same_name(&to, l) {
            *l = to;
        }
    }
    let inside = dir.strip_prefix(data).unwrap_or(dir);
    if exists(&dir.join(OVERLAY)) {
        moves.push((inside.join(OVERLAY), overlay_folder(&name)));
    }
    // The profile file goes last: until then the profile is a removed one.
    moves.push((inside.join(PROFILE), profile_file(&name)));
    entry.step = Step::Restoring { was, new, moves };
    write_json(&dir.join(ENTRY), &entry)?;
    Ok((name, entry))
}

/// Does the renames. On an error the profile is among the removed ones again. When not all of it
/// could go back there, the entry keeps its renames to go on with.
fn finish_restore(data: &Path, dir: &Path, mut entry: Entry) -> Result<(), String> {
    let Step::Restoring { was, new, moves } = std::mem::replace(&mut entry.step, Step::Removed)
    else {
        return Ok(());
    };
    let file = dir.join(PROFILE);
    let rewrite = new != was && file.exists();
    let done = if rewrite {
        write_json(&file, &new)
    } else {
        Ok(())
    };
    if let Err(e) = done.and_then(|()| move_all(data, &moves)) {
        if rewrite {
            let _ = write_json(&file, &was);
        }
        if moves.iter().all(|(from, _)| exists(&data.join(from))) {
            let _ = write_json(&dir.join(ENTRY), &entry);
        }
        return Err(e);
    }
    // A shared layer that is nowhere any more: with its record, a repair can make it again.
    let mods = data.join("mods");
    for l in &entry.layers {
        if let Some(record) = l.record.as_ref().filter(|_| !layer_taken(&mods, &l.name)) {
            let _ = record.write(&mods, &l.name);
        }
    }
    if let Some(from) = entry.save_sources.take() {
        change_save_sources(data, |s| {
            s.insert(new.name, from);
        });
    }
    drop_entry(dir);
    Ok(())
}

/// Deletes a removed profile for good.
pub fn delete_now(data: &Path, r: &Removed) -> Result<(), String> {
    let _lock = begin(data)?;
    let (dir, entry) = find_entry(data, r)?;
    if !matches!(entry.step, Step::Removed) {
        return Err(half_moved(&entry));
    }
    delete_entry(data, &dir)
}

fn half_moved(e: &Entry) -> String {
    format!(
        "Some files of {} could not be moved yet. Close programs that use them and try again.",
        e.name
    )
}

/// Deletes the profiles removed 30 days ago or earlier, and does nothing while the game runs. A
/// wrong clock must not delete anything, so the first purge that sees one that old only notes the
/// time, and one a day or more later deletes it if it is still that old. What fails is logged and
/// tried again by the next purge.
pub fn purge_old(data: &Path, now: SystemTime) {
    let left = [RENAMING, REFRESHING, REFRESH];
    if !real_dir(&data.join(HOLDING)) && !left.iter().any(|f| exists(&data.join(f))) {
        return;
    }
    let Ok(_lock) = begin(data) else { return };
    let today = seconds(now);
    for (dir, mut e) in entries(data) {
        if !matches!(e.step, Step::Removed) {
            continue;
        }
        let before = (e.when, e.old_since);
        if e.when < FIRST_REMOVAL {
            (e.when, e.old_since) = (today, None);
        } else if days_since(&e, now) < KEEP_DAYS {
            e.old_since = None;
        } else {
            match e.old_since {
                None => e.old_since = Some(today),
                Some(seen) if seen > today => e.old_since = None,
                Some(seen) if today - seen >= DAY => {
                    if let Err(why) = delete_entry(data, &dir) {
                        eprintln!("[launcher] {}, removed long ago, is still there: {why}", e.name);
                    }
                    continue;
                }
                Some(_) => {}
            }
        }
        if (e.when, e.old_since) != before
            && let Err(why) = write_json(&dir.join(ENTRY), &e)
        {
            eprintln!("[launcher] {}: {why}", dir.join(ENTRY).display());
        }
    }
}

fn delete_entry(data: &Path, dir: &Path) -> Result<(), String> {
    // A layer that another removed profile needs goes to that one's entry.
    let all = entries(data);
    for at in folders(&dir.join("mods")) {
        let needs = |(d, e): &&(PathBuf, Entry)| {
            d != dir
                && e.layers
                    .iter()
                    .any(|l| locate(data, d, &all, l).as_deref() == Some(&at))
        };
        if let Some((heir, _)) = all.iter().find(needs) {
            move_all(
                data,
                &layer_moves(data, &at, &heir.join("mods"), &file_name(&at)),
            )?;
        }
    }
    // Out of the list in one step; `remove_dir_all` deletes links, not what they lead to.
    let gone = holding(data)?.join(format!("{DELETING}{}", file_name(dir)));
    move_one(dir, &gone)?;
    std::fs::remove_dir_all(&gone).map_err(|e| format!("deleting {}: {e}", gone.display()))?;
    let _ = std::fs::remove_dir(data.join(HOLDING));
    Ok(())
}

/// Whether the profile's mod files may be nowhere else: a layer came from the game's own folder
/// (which Steam's Verify cleans), its source folder is gone, or its source is not known.
pub fn is_only_copy(data: &Path, name: &str) -> bool {
    if name == "vanilla" {
        return false;
    }
    let Ok(p) = open_profile(data, name) else {
        return true;
    };
    let game = SetupState::load(data).and_then(|s| canonical(&s.game_dir));
    p.layers.iter().filter(|l| !is_built_in(l)).any(|l| {
        let Some(record) = SourceRecord::read(&data.join("mods"), l) else {
            return true;
        };
        let source = record
            .source
            .as_deref()
            .and_then(|s| canonical(Path::new(s)));
        let from_game =
            l.to_lowercase().starts_with(STEAM_PREFIX) || (source.is_some() && source == game);
        !record.files.is_empty() && (from_game || !source.is_some_and(|s| s.is_dir()))
    })
}

/// Where a profile's mod files came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub folder: PathBuf,
    /// It is the game's own folder.
    pub is_game: bool,
    /// When they were copied.
    pub when: SystemTime,
}

/// Where the profile's own mod files came from: its last layer whose source is known (the ones
/// before it are shared).
pub fn origin(data: &Path, p: &ModProfile) -> Option<Origin> {
    let game = SetupState::load(data).map(|s| s.game_dir);
    p.layers.iter().rev().find_map(|l| {
        let record = SourceRecord::read(&data.join("mods"), l)?;
        let folder = PathBuf::from(record.source?);
        let nanos: u64 = record.made.split('-').next()?.parse().ok()?;
        Some(Origin {
            is_game: game
                .as_deref()
                .is_some_and(|g| g == folder || canonical(g).is_some_and(|g| g == folder)),
            folder,
            when: UNIX_EPOCH + Duration::from_nanos(nanos),
        })
    })
}

/// The mod files of the profile that are missing or are not as they were copied: what
/// [`repair`] would put back. Paths in their layer, with `/`.
pub fn damaged(data: &Path, name: &str) -> Vec<String> {
    let mods = data.join("mods");
    let Ok(p) = open_profile(data, name) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for l in &p.layers {
        let Some(record) = SourceRecord::read(&mods, l) else {
            continue;
        };
        let dir = layer_dir(&mods, l).unwrap_or_else(|| mods.join(l));
        let bad = |f: &SourceFile| {
            !find_in(&dir, &f.path).is_ok_and(|p| is_as_recorded(&p, &f.id))
        };
        out.extend(record.files.into_iter().filter(bad).map(|f| f.path));
    }
    out
}

// ---- Source records and repair

/// `<data>/mods/<layer>.source.json`: where a layer was copied from and what it held then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceRecord {
    /// The folder; none for a layer with no files.
    source: Option<String>,
    /// When, as a name for this layer that no other has.
    made: String,
    files: Vec<SourceFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SourceFile {
    /// Its path in the layer, with `/`.
    path: String,
    /// Its path in the source when that is spelled another way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(flatten)]
    id: FileId,
}

/// A relative path with `/`.
fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

impl SourceRecord {
    /// The record of a planned layer, from the source files as they are now.
    pub(crate) fn of(layer: &PlannedLayer) -> Result<Self, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = layer
            .files
            .first()
            .and_then(|f| f.src.ancestors().nth(f.rel.components().count()));
        let mut files = Vec::new();
        for f in &layer.files {
            let path = slashed(&f.rel);
            let from = root
                .and_then(|r| f.src.strip_prefix(r).ok())
                .map(slashed)
                .filter(|from| *from != path);
            let id = FileId::read(&f.src).map_err(|e| format!("{}: {e}", f.src.display()))?;
            files.push(SourceFile { path, from, id });
        }
        Ok(Self {
            source: root.map(|r| {
                canonical(r)
                    .unwrap_or_else(|| r.to_path_buf())
                    .to_string_lossy()
                    .into_owned()
            }),
            made: format!("{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed)),
            files,
        })
    }

    /// The source files, in the planned layer's order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = &FileId> {
        self.files.iter().map(|f| &f.id)
    }

    /// The file name of the record of the layer `name`.
    fn file(name: &str) -> String {
        format!("{name}.source.json")
    }

    /// Where the record of the layer `name` is, or goes.
    pub(crate) fn path(mods: &Path, name: &str) -> PathBuf {
        let file = Self::file(name);
        child_ci(mods, &file).unwrap_or_else(|| mods.join(file))
    }

    fn read(mods: &Path, name: &str) -> Option<Self> {
        read_json(&Self::path(mods, name))
    }

    pub(crate) fn write(&self, mods: &Path, name: &str) -> std::io::Result<()> {
        write_json_io(&Self::path(mods, name), self)
    }

    fn by_path(&self) -> BTreeMap<String, &FileId> {
        self.files
            .iter()
            .map(|f| (f.path.to_lowercase(), &f.id))
            .collect()
    }

    /// Every file of the record is in the folder `layer` as it was recorded.
    pub(crate) fn holds(&self, layer: &Path) -> bool {
        self.files
            .iter()
            .all(|f| find_in(layer, &f.path).is_ok_and(|p| is_as_recorded(&p, &f.id)))
    }

    /// The layer `name` was made from these files.
    fn is_of(&self, mods: &Path, name: &str) -> bool {
        match Self::read(mods, name) {
            Some(r) => r.by_path() == self.by_path(),
            None => {
                !self.files.is_empty() && layer_dir(mods, name).is_some_and(|dir| self.holds(&dir))
            }
        }
    }

    /// The layer `name`, made from the same files, has this record's source from now on.
    fn resource(&self, mods: &Path, name: &str) -> Result<(), String> {
        let old = Self::read(mods, name);
        let made = old.as_ref().map_or(&self.made, |r| &r.made).clone();
        let new = Self {
            made,
            ..self.clone()
        };
        if old.as_ref() == Some(&new) {
            Ok(())
        } else {
            new.write(mods, name)
                .map_err(|e| format!("{}: {e}", Self::path(mods, name).display()))
        }
    }
}

/// A file (not a link) of this size and GUID.
fn is_as_recorded(p: &Path, id: &FileId) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file()) && FileId::read(p).is_ok_and(|now| now == *id)
}

/// The path of `rel` (with `/`, names in any case) under `root`, there or not. An error when it
/// leaves `root` or a link or a file is in a folder's place.
fn find_in(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut at = root.to_path_buf();
    for name in rel.split('/') {
        valid_name(name)?;
        if exists(&at) && !real_dir(&at) {
            return Err(format!(
                "{} is a link or a file, not a folder",
                at.display()
            ));
        }
        at = child_ci(&at, name).unwrap_or_else(|| at.join(name));
    }
    Ok(at)
}

/// Copies `src` (known as `id`) to `dst`, checked, in one step. What is at `dst` moves to `kept`
/// or, when that is taken, beside it; returns where.
fn put_file(
    src: &Path,
    dst: &Path,
    id: &FileId,
    kept: &Path,
    meter: &mut Meter<'_>,
) -> Result<Option<PathBuf>, String> {
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let dir = dst.parent().unwrap_or(dst);
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let part = dir.join(format!(".{}.repairing", file_name(dst)));
    let _ = std::fs::remove_file(&part);
    let mut put = || {
        meter.copy(src, &part).map_err(|e| io(src, e))?;
        check_copy(&part, id).map_err(|e| io(dst, e))?;
        let kept = free_file(kept, &exists);
        let moved = move_one(dst, &kept)?;
        std::fs::rename(&part, dst).map_err(|e| {
            let _ = move_one(&kept, dst);
            io(dst, e)
        })?;
        Ok(moved.then_some(kept))
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// `p`, or the first of `name (2).ext`, `name (3).ext`... that is not taken.
fn free_file(p: &Path, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    std::iter::once(p.to_path_buf())
        .chain((2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))))
        .find(|k| !taken(k))
        .expect("the numbers do not run out")
}

fn kept_path(data: &Path, layer: &str, rel: &str) -> PathBuf {
    data.join("kept").join(layer).join(rel)
}

/// Copies the profile's missing and damaged mod files from their source again. A damaged file
/// moves to `<data>/kept/<layer>/`; other files in the layers are left alone.
pub fn repair(data: &Path, name: &str) -> Result<RepairReport, RepairError> {
    let _lock = begin(data).map_err(RepairError::Io)?;
    let p = open_profile(data, name).map_err(RepairError::Io)?;
    let mods = data.join("mods");
    let mut report = RepairReport::default();
    let mut todo = Vec::new();
    for l in p.layers.iter().filter(|l| !is_built_in(l)) {
        let Some(record) = SourceRecord::read(&mods, l) else {
            report.unchecked.push(l.clone());
            continue;
        };
        let dir = layer_dir(&mods, l).unwrap_or_else(|| mods.join(l));
        let source = record.source.as_deref().map(Path::new);
        for f in record.files {
            let dst = find_in(&dir, &f.path).map_err(RepairError::Io)?;
            if is_as_recorded(&dst, &f.id) {
                continue;
            }
            let src = source
                .and_then(|s| find_in(s, f.from.as_ref().unwrap_or(&f.path)).ok())
                .filter(|src| is_as_recorded(src, &f.id))
                .ok_or(RepairError::SourceGone)?;
            todo.push((src, dst, f.id, kept_path(data, l, &f.path)));
        }
    }
    if todo.is_empty() && !report.unchecked.is_empty() {
        return Err(RepairError::SourceGone);
    }
    let mut always = |_: Progress<'_>| true;
    let mut meter = Meter::new(&mut always);
    for (src, dst, id, kept) in todo {
        report
            .kept
            .extend(put_file(&src, &dst, &id, &kept, &mut meter).map_err(RepairError::Io)?);
        report.copied.push(dst);
    }
    Ok(report)
}

// ---- Refresh

/// A new file for the place of an old one: three paths relative to the data folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Swap {
    new: PathBuf,
    to: PathBuf,
    /// Where the old one goes.
    old: PathBuf,
}

impl Swap {
    fn stays_inside(&self) -> bool {
        stays_inside(&(self.new.clone(), self.to.clone()))
            && stays_inside(&(self.to.clone(), self.old.clone()))
    }

    /// Puts the new file in its place, unless that was done before.
    fn swap(&self, data: &Path) -> Result<(), String> {
        let [new, to, old] = [&self.new, &self.to, &self.old].map(|p| data.join(p));
        if !exists(&new) {
            return Ok(());
        }
        move_one(&to, &old)?;
        move_one(&new, &to).map(drop)
    }

    /// Puts the old file back, as far as the swap came.
    fn undo(&self, data: &Path) -> Result<(), String> {
        let [new, to, old] = [&self.new, &self.to, &self.old].map(|p| data.join(p));
        if !exists(&new) {
            move_one(&to, &new)?;
        }
        move_one(&old, &to).map(drop)
    }
}

/// Brings layers that are there, and their profiles, up to an import plan. The files that are
/// missing or changed are copied to a place of their own; [`Refresh::finish`] then puts all of them
/// in at once. The files they replace go to `<data>/kept/`, and the rest is left alone. Without
/// `finish` nothing has changed.
pub(crate) struct Refresh<'a> {
    data: &'a Path,
    swaps: Vec<Swap>,
    /// How much was copied.
    pub(crate) bytes: u64,
}

impl<'a> Refresh<'a> {
    /// The caller holds the game lock.
    pub(crate) fn new(data: &'a Path) -> Result<Self, String> {
        // Its files are those of a refresh that is not finished.
        if exists(&data.join(REFRESHING)) {
            return Err(HALF_REFRESHED.into());
        }
        let dir = data.join(REFRESH);
        clear_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self {
            data,
            swaps: Vec::new(),
            bytes: 0,
        })
    }

    /// The place for the new file of `to`.
    fn new_file(&self, to: &Path) -> PathBuf {
        self.data.join(REFRESH).join(NEW).join(to)
    }

    /// The path of something in the data folder, relative to it.
    fn inside(&self, p: &Path) -> Result<PathBuf, String> {
        p.strip_prefix(self.data)
            .map(Path::to_path_buf)
            .map_err(|e| format!("{}: {e}", p.display()))
    }

    /// A file that is written again as a whole: nobody needs the old one after this.
    fn replace(&mut self, to: PathBuf) {
        self.swaps.push(Swap {
            new: Path::new(REFRESH).join(NEW).join(&to),
            old: Path::new(REFRESH).join(OLD).join(&to),
            to,
        });
    }

    /// Copies the files of the layer that are missing or not the plan's.
    pub(crate) fn layer(
        &mut self,
        layer: &PlannedLayer,
        meter: &mut Meter<'_>,
    ) -> Result<(), String> {
        meter.layer(&layer.name);
        self.copy(layer, meter)
            .inspect_err(|_| meter.look_at(layer.files.iter().map(|f| f.src.as_path())))
    }

    fn copy(&mut self, layer: &PlannedLayer, meter: &mut Meter<'_>) -> Result<(), String> {
        let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        let mods = self.data.join("mods");
        let dir = layer_dir(&mods, &layer.name).unwrap_or_else(|| mods.join(&layer.name));
        let record = SourceRecord::of(layer)?;
        let mut taken = HashSet::new();
        for (f, known) in layer.files.iter().zip(&record.files) {
            let to = find_in(&dir, &known.path)?;
            let there = to.symlink_metadata().is_ok_and(|m| m.is_file());
            if there && same_bytes(&f.src, &to) {
                meter.skip(known.id.size);
                continue;
            }
            let to = self.inside(&to)?;
            let new = self.new_file(&to);
            let parent = new.parent().unwrap_or(&new);
            std::fs::create_dir_all(parent)
                .inspect_err(|e| meter.write_failed(e))
                .map_err(|e| io(parent, e))?;
            meter.copy(&f.src, &new).map_err(|e| io(&f.src, e))?;
            check_copy(&new, &known.id).map_err(|e| io(&f.src, e))?;
            // The renames may reach the disk before the bytes do.
            File::options()
                .write(true)
                .open(&new)
                .and_then(|f| f.sync_all())
                .inspect_err(|e| meter.write_failed(e))
                .map_err(|e| io(&new, e))?;
            let kept = kept_path(self.data, &layer.name, &known.path);
            let old = free_file(&kept, &|p| exists(p) || taken.contains(p));
            taken.insert(old.clone());
            self.swaps.push(Swap {
                new: self.inside(&new)?,
                old: self.inside(&old)?,
                to,
            });
            self.bytes += known.id.size;
        }
        let name = file_name(&dir);
        let to = self.inside(&SourceRecord::path(&mods, &name))?;
        let new = self.new_file(&to);
        let parent = new.parent().unwrap_or(&new);
        std::fs::create_dir_all(parent)
            .and_then(|()| write_json_io(&new, &record))
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| io(&new, e))?;
        self.replace(to);
        Ok(())
    }

    /// The profile's file becomes this one.
    pub(crate) fn profile(&mut self, p: &ModProfile, meter: &mut Meter<'_>) -> Result<(), String> {
        p.save(&self.data.join(REFRESH).join(NEW))
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("profile {}: {e}", p.name))?;
        self.replace(profile_file(&p.name));
        Ok(())
    }

    /// Puts all of it in its place. On an error everything is as it was, or the next start finishes
    /// it.
    pub(crate) fn finish(mut self, meter: &mut Meter<'_>) -> Result<(), String> {
        let swaps = std::mem::take(&mut self.swaps);
        let journal = self.data.join(REFRESHING);
        write_json_io(&journal, &swaps)
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("{}: {e}", journal.display()))?;
        for (i, s) in swaps.iter().enumerate() {
            if let Err(e) = s.swap(self.data) {
                if swaps[..=i].iter().rev().all(|s| s.undo(self.data).is_ok()) {
                    let _ = std::fs::remove_file(&journal);
                }
                return Err(e);
            }
        }
        // While it is there the next start looks at it, and finds all of it done.
        let _ = std::fs::remove_file(&journal);
        Ok(())
    }
}

impl Drop for Refresh<'_> {
    fn drop(&mut self) {
        if !exists(&self.data.join(REFRESHING)) {
            let _ = std::fs::remove_dir_all(self.data.join(REFRESH));
        }
    }
}

// ---- A pack with another copy of a mod

/// What an import finds in the data folder.
struct Found {
    /// The records the plan's layers would get, by layer name.
    records: HashMap<String, SourceRecord>,
    /// For each profile of the plan, in order.
    profiles: Vec<Have>,
}

enum Have {
    /// No profile has the name or these mod files.
    Nothing,
    /// The mod is there already, in this profile.
    Same(ModProfile),
    /// The profile of this name has other mod files.
    Other(ModProfile),
    /// The profile of this name cannot be read; it stays as it is.
    Unreadable,
}

fn find(data: &Path, plan: &ImportPlan) -> Result<Found, String> {
    let mods = data.join("mods");
    let mut records = HashMap::new();
    for l in &plan.layers {
        records.insert(l.name.clone(), SourceRecord::of(l)?);
    }
    let names = ModProfile::list(data);
    let readable: Vec<ModProfile> = names
        .iter()
        .filter(|n| *n != "vanilla")
        .filter_map(|n| open_profile(data, n).ok())
        .collect();
    let made_from = |have: &ModProfile, p: &ModProfile| {
        p.layers.iter().all(|l| {
            records
                .get(l)
                .is_some_and(|r| have.layers.iter().any(|h| r.is_of(&mods, h)))
        })
    };
    let profiles = plan.profiles.iter().map(|p| {
        // Under another name (a second copy, or renamed) only with nothing added to it.
        let elsewhere = || {
            readable.iter().find(|h| {
                h.mod_keyword == p.mod_keyword
                    && h.layers.iter().filter(|l| !is_built_in(l)).count() == p.layers.len()
                    && made_from(h, p)
            })
        };
        let named = readable.iter().find(|h| same_name(&h.name, &p.name));
        match named {
            Some(h) if made_from(h, p) => Have::Same(h.clone()),
            _ if names.iter().any(|n| same_name(n, &p.name)) && named.is_none() => Have::Unreadable,
            _ => match (elsewhere(), named) {
                (Some(h), _) => Have::Same(h.clone()),
                (None, Some(h)) => Have::Other(h.clone()),
                (None, None) => Have::Nothing,
            },
        }
    });
    let profiles = profiles.collect();
    Ok(Found { records, profiles })
}

/// The profiles that have a mod of the plan with other files than the pack's: the ones
/// [`import_choosing`] will ask about.
pub fn newer_in(data: &Path, plan: &ImportPlan) -> Result<Vec<String>, String> {
    let found = find(data, plan)?;
    Ok(found
        .profiles
        .into_iter()
        .filter_map(|h| match h {
            Have::Other(p) => Some(p.name),
            _ => None,
        })
        .collect())
}

/// Imports a pack beside what is there. `choose` is asked about each profile [`newer_in`] names.
/// No layer or profile that is there is changed: a layer with the pack's files is used as it is
/// (and [`repair`] looks for its source in this pack from now on), and one with other files gets
/// a second one beside it. In the report, `layers` and `profiles` are the ones made, `kept` and
/// `kept_profiles` the ones that were there. A new profile gets the saves and key binds of the
/// pack before its file is written; one that replaces another gets those of the old one.
pub fn import_choosing(
    mut plan: ImportPlan,
    data: &Path,
    choose: &dyn Fn(&str) -> Newer,
) -> Result<ImportReport, String> {
    let _lock = begin(data)?;
    let mods = data.join("mods");
    for l in &plan.layers {
        restore_interrupted(&mods, &l.name)?;
    }
    let Found { records, profiles } = find(data, &plan)?;

    // The profiles to make: each with the folders of its saves, or `None` when it replaces the one
    // of its name.
    let mut make: Vec<(ModProfile, Option<Vec<PathBuf>>)> = Vec::new();
    let mut kept_profiles = Vec::new();
    let planned: Vec<String> = plan.profiles.iter().map(|p| p.name.clone()).collect();
    for (mut p, have) in std::mem::take(&mut plan.profiles).into_iter().zip(profiles) {
        let saves = plan.saves_of(&p).to_vec();
        let replaces = match have {
            Have::Nothing => false,
            Have::Unreadable => {
                kept_profiles.push(p.name);
                continue;
            }
            Have::Same(old) => {
                for r in p.layers.iter().filter_map(|l| records.get(l)) {
                    if let Some(l) = old.layers.iter().find(|l| r.is_of(&mods, l)) {
                        r.resource(&mods, l)?;
                    }
                }
                kept_profiles.push(p.name);
                continue;
            }
            Have::Other(old) => match choose(&old.name) {
                Newer::Skip => {
                    kept_profiles.push(old.name);
                    continue;
                }
                Newer::KeepBoth => {
                    let taken =
                        |n: &str| profile_taken(data, n) || planned.iter().any(|p| same_name(p, n));
                    p.name = tagged_name(&old.name, "pack", &taken);
                    false
                }
                Newer::Replace => {
                    p.name = old.name;
                    true
                }
            },
        };
        make.push((p, (!replaces).then_some(saves)));
    }

    // The layers they need: one that is there with the pack's files, else a new one.
    let mut kept = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut new_layers: Vec<PlannedLayer> = Vec::new();
    for mut l in std::mem::take(&mut plan.layers) {
        if !make.iter().any(|(p, _)| p.layers.contains(&l.name)) {
            continue;
        }
        let record = &records[&l.name];
        let version_of = |have: &str| {
            same_name(have, &l.name)
                || have
                    .to_lowercase()
                    .starts_with(&format!("{} (", l.name.to_lowercase()))
        };
        let there = folders(&mods).into_iter().find(|d| {
            version_of(&file_name(d)) && record.is_of(&mods, &file_name(d)) && record.holds(d)
        });
        let name = match there {
            Some(dir) => {
                record.resource(&mods, &file_name(&dir))?;
                kept.push(file_name(&dir));
                file_name(&dir)
            }
            None => {
                let taken = |n: &str| {
                    layer_taken(&mods, n) || new_layers.iter().any(|l| same_name(&l.name, n))
                };
                free_name(&l.name, "pack", &taken)
            }
        };
        let old_name = std::mem::replace(&mut l.name, name.clone());
        if !kept.contains(&name) {
            new_layers.push(l);
        }
        names.insert(old_name, name);
    }
    for l in make.iter_mut().flat_map(|(p, _)| &mut p.layers) {
        if let Some(name) = names.get(l) {
            *l = name.clone();
        }
    }

    let made_layers: Vec<String> = new_layers.iter().map(|l| l.name.clone()).collect();
    let all_layers: Vec<String> = names.into_values().collect();
    plan.layers = new_layers;
    let result = import_plan(plan, data, &|_| false, &|_| false).and_then(|mut report| {
        for (p, saves) in make {
            let made = match saves {
                None => replace(data, &p, &all_layers).map(|()| true),
                Some(saves) => make_with_saves(data, &p, &saves, &mut report.saves),
            };
            if made? {
                report.profiles.push(p.name);
            } else {
                kept_profiles.push(p.name);
            }
        }
        Ok(ImportReport {
            kept,
            kept_profiles,
            ..report
        })
    });
    if result.is_err() {
        // The layers just copied, but not those of a profile that was made before the error.
        let used: Option<HashSet<String>> =
            layers_in_use(data, "vanilla").map(|u| u.iter().map(|l| l.to_lowercase()).collect());
        for l in made_layers.iter().filter(|l| {
            used.as_ref()
                .is_some_and(|u| !u.contains(&l.to_lowercase()))
        }) {
            remove_layer(&mods, l);
        }
    }
    result
}

/// Removes a layer that no profile uses, and its source record.
pub(crate) fn remove_layer(mods: &Path, name: &str) {
    let _ = std::fs::remove_dir_all(mods.join(name));
    let _ = std::fs::remove_file(SourceRecord::path(mods, name));
}

/// Fills the overlay of a new profile, then writes its file. Returns whether it did: not when a
/// profile of the name is there.
fn make_with_saves(
    data: &Path,
    p: &ModProfile,
    saves: &[PathBuf],
    copies: &mut CopyReport,
) -> Result<bool, String> {
    if ModProfile::list(data).iter().any(|n| same_name(n, &p.name)) {
        return Ok(false);
    }
    let overlay = p.overlay_dir(data);
    let new = !exists(&overlay);
    let mut always = |_: Progress<'_>| true;
    let mut meter = Meter::new(&mut always);
    let made = (|| {
        for from in saves {
            copies.extend(copy_save(from, &overlay, data, &mut meter)?);
        }
        p.save_new(data)
            .map_err(|e| format!("profile {}: {e}", p.name))
    })();
    if new && !matches!(made, Ok(true)) {
        let _ = std::fs::remove_dir_all(&overlay);
    }
    made
}

/// Puts `new` in the place of the profile of its name, which goes to the removed ones; `new`
/// gets copies of its plans and key binds. On an error the old profile is back.
fn replace(data: &Path, new: &ModProfile, new_layers: &[String]) -> Result<(), String> {
    let old = new.overlay_dir(data);
    let staged = old.with_file_name(format!(".{}.new", new.name));
    clear_dir(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    let done = (|| {
        for part in ["Plan", "Profiles"] {
            copy_save_folder(data, &old, &staged, part)?;
        }
        let entry = remove_locked(data, &new.name, SystemTime::now(), new_layers)?;
        let made = move_one(&staged, &old).and_then(|_| match new.save_new(data) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("profile {} is there already", new.name)),
            Err(e) => Err(format!("profile {}: {e}", new.name)),
        });
        made.or_else(|e| {
            let _ = move_one(&old, &staged);
            restore_locked(data, &entry)?;
            Err(e)
        })
    })();
    let _ = std::fs::remove_dir_all(&staged);
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_layers::play_layers;
    use crate::modimport::plan_import;
    use crate::setup::check::tests::package;
    use crate::test_fs::{blocks, link_dir, stuck};
    use std::fs;

    fn put(root: &Path, rel: &str, body: impl AsRef<[u8]>) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    fn read(p: PathBuf) -> String {
        fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    type Tree = BTreeMap<PathBuf, Option<Vec<u8>>>;

    /// Every file and folder under `root` (but the game lock), with the files' bytes.
    fn tree(root: &Path) -> Tree {
        let mut out = BTreeMap::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                let rel = p.strip_prefix(root).unwrap().to_path_buf();
                if e.file_type().unwrap().is_dir() {
                    todo.push(p);
                    out.insert(rel, None);
                } else if rel != Path::new("game.lock") {
                    out.insert(rel, Some(fs::read(&p).unwrap()));
                }
            }
        }
        out
    }

    fn profile(name: &str, layers: &[&str]) -> ModProfile {
        ModProfile {
            name: name.into(),
            mod_keyword: "X".into(),
            layers: layers.iter().map(|l| l.to_string()).collect(),
            ..ModProfile::vanilla()
        }
    }

    /// A data folder with the profiles `zombies` and `merc`, each on `base` and a layer of its own,
    /// with saves, plans and key binds.
    fn two_profiles() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        put(data, "mods/base/System/Base.u", "base");
        put(data, "overlay/Save/Profiles/user.ini", "vanilla binds");
        for name in ["zombies", "merc"] {
            profile(name, &["base", name]).save(data).unwrap();
            put(data, &format!("mods/{name}/Mods/{name}.mod"), name);
            let save = format!("overlays/{name}/Save");
            put(
                data,
                &format!("{save}/Profiles/user.ini"),
                format!("{name} binds"),
            );
            put(
                data,
                &format!("{save}/Plan/Peaks/Mission/{name}.pln"),
                format!("{name} plan"),
            );
            put(
                data,
                &format!("{save}/campaigns/me.cmp"),
                format!("{name} saves"),
            );
        }
        d
    }

    /// The saves of the only removed profile.
    fn saves_of_removed(data: &Path) -> PathBuf {
        let (dir, _) = entries(data).remove(0);
        dir.join(OVERLAY).join("Save/campaigns/me.cmp")
    }

    /// What differs between two [`tree`]s.
    fn unlike(now: &Tree, want: &Tree) -> Vec<String> {
        let all: std::collections::BTreeSet<_> = now.keys().chain(want.keys()).collect();
        let text = |t: &Tree, at| match t.get(at) {
            Some(Some(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
            Some(None) => "a folder".into(),
            None => "nothing".into(),
        };
        all.into_iter()
            .filter(|at| now.get(*at) != want.get(*at))
            .map(|at| {
                format!(
                    "{}: {}, not {}",
                    at.display(),
                    text(now, at),
                    text(want, at)
                )
            })
            .collect()
    }

    /// Makes `root` what [`tree`] saw.
    fn plant(root: &Path, tree: &Tree) {
        for (rel, bytes) in tree {
            match bytes {
                Some(b) => put(root, &rel.to_string_lossy(), b),
                None => fs::create_dir_all(root.join(rel)).unwrap(),
            }
        }
    }

    /// The mod files, records and profile files, and what a refresh leaves beside them.
    fn files_of(root: &Path) -> Tree {
        let mut t = tree(root);
        t.retain(|_, bytes| bytes.is_some());
        t
    }

    /// A refresh of `zombies` and the base layer with everything copied, not finished: the data
    /// folder before it, and the refresh.
    fn copied_refresh(d: &tempfile::TempDir) -> (Tree, Refresh<'_>) {
        let before = files_of(d.path());
        let src = d.path().with_extension("source");
        let mut r = Refresh::new(d.path()).unwrap();
        for (layer, rel) in [
            ("base", "System/Base.u"),
            ("base", "System/More/New.u"),
            ("zombies", "Mods/zombies.mod"),
        ] {
            let mut l = PlannedLayer::new(layer);
            put(&src.join(layer), rel, "newer");
            l.add(&src.join(layer).join(rel), Path::new(rel), &mut Vec::new());
            r.layer(&l, &mut Meter::new(&mut |_| true)).unwrap();
            // Two plans for one layer would share its record.
            if rel == "System/Base.u" {
                r.swaps.pop();
            }
        }
        fs::remove_dir_all(src).unwrap();
        r.profile(
            &profile("zombies", &["base", "zombies", "mine"]),
            &mut Meter::new(&mut |_| true),
        )
        .unwrap();
        (before, r)
    }

    #[test]
    fn a_refresh_cut_short_among_its_renames_is_finished_by_the_next_start() {
        let d = two_profiles();
        let (_, r) = copied_refresh(&d);
        let swaps = r.swaps.clone();
        std::mem::forget(r);
        assert_eq!(swaps.len(), 6, "{swaps:?}");
        write_json(&d.path().join(REFRESHING), &swaps).unwrap();
        let cut = tree(d.path());
        let mut ends = Vec::new();
        // After so many whole renames, and in the middle of the next.
        for n in 0..=swaps.len() {
            for half in [false, true] {
                let d = tempfile::tempdir().unwrap();
                let data = d.path();
                plant(data, &cut);
                swaps[..n].iter().for_each(|s| s.swap(data).unwrap());
                if let (true, Some(s)) = (half, swaps.get(n)) {
                    move_one(&data.join(&s.to), &data.join(&s.old)).unwrap();
                }
                purge_old(data, SystemTime::now());
                assert!(!data.join(REFRESHING).exists() && !data.join(REFRESH).exists());
                ends.push(files_of(data));
            }
        }
        ends.dedup();
        assert_eq!(ends.len(), 1, "one end from everywhere");
        let end = |rel: &str| String::from_utf8(ends[0][Path::new(rel)].clone().unwrap()).unwrap();
        assert_eq!(end("mods/base/System/Base.u"), "newer");
        assert_eq!(end("mods/base/System/More/New.u"), "newer");
        assert_eq!(end("kept/base/System/Base.u"), "base");
        assert!(end("mod-profiles/zombies.json").contains("mine"));
    }

    #[test]
    fn a_refresh_that_cannot_rename_a_file_puts_everything_back() {
        let d = two_profiles();
        // The old files cannot go there.
        put(d.path(), "kept/zombies", "a file");
        let (before, r) = copied_refresh(&d);
        assert!(r.finish(&mut Meter::new(&mut |_| true)).is_err());
        assert_eq!(files_of(d.path()), before);
        assert!(!d.path().join(REFRESH).exists());
    }

    #[test]
    fn a_refresh_that_cannot_be_finished_yet_stays_written_down() {
        let d = two_profiles();
        let data = d.path();
        put(data, "kept/zombies", "a file");
        let (_, r) = copied_refresh(&d);
        let swaps = r.swaps.clone();
        std::mem::forget(r);
        write_json(&data.join(REFRESHING), &swaps).unwrap();
        assert!(finish_interrupted(data).is_err());
        assert!(Refresh::new(data).is_err(), "it would lose the files");
        assert!(
            rename(data, "zombies", "Undead").is_err(),
            "nothing else changes either"
        );
        fs::remove_file(data.join("kept/zombies")).unwrap();
        finish_interrupted(data).unwrap();
        assert_eq!(read(data.join("mods/zombies/Mods/zombies.mod")), "newer");
        assert!(!data.join(REFRESH).exists());
        // Renames that leave the data folder are not done.
        put(data, "mods/.refreshing/x", "x");
        let out = Swap {
            new: "mods/.refreshing/x".into(),
            to: "../out".into(),
            old: "o".into(),
        };
        write_json(&data.join(REFRESHING), &[out]).unwrap();
        assert!(finish_interrupted(data).is_err());
        assert!(data.join("mods/.refreshing/x").exists());
    }

    #[test]
    fn a_script_mod_is_installed_only_when_nothing_else_changes_the_files() {
        type Install = fn(&Path, &Path, &str, Option<&str>) -> Result<String, String>;
        let mods: [(&str, &str, Install); 2] = [
            ("smart-target", "SmartTarget.u", crate::smarttarget::install),
            ("ect-fix", "ECTFix.u", crate::ectfix::install),
        ];
        for (layer, file, install) in mods {
            let d = two_profiles();
            let data = d.path();
            let from = tempfile::tempdir().unwrap();
            put(from.path(), file, "my build");
            let package = from.path().join(file);
            let game = GameLock::take(data).unwrap().unwrap();
            let e = install(data, &package, "zombies", None).unwrap_err();
            assert!(e.contains("running"), "{e}");
            assert!(!data.join("mods").join(layer).exists());
            drop(game);
            // A refresh that was cut short is finished first, or its old profile file would win.
            let (_, r) = copied_refresh(&d);
            let swaps = r.swaps.clone();
            std::mem::forget(r);
            write_json(&data.join(REFRESHING), &swaps).unwrap();
            install(data, &package, "zombies", None).unwrap();
            assert!(!data.join(REFRESHING).exists());
            let layers = ModProfile::load(data, "zombies").unwrap().layers;
            assert_eq!(layers, ["base", "zombies", "mine", layer]);
        }
    }

    fn at_day(day: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(20_600 * DAY + day * DAY)
    }

    /// A game folder, a pack folder and a data folder.
    struct Packs {
        _dir: tempfile::TempDir,
        game: PathBuf,
        pack: PathBuf,
        data: PathBuf,
    }

    /// The pack has the mods Zombies and Merc and a base file.
    fn packs() -> Packs {
        let dir = tempfile::tempdir().unwrap();
        // Without the `\\?\` that Windows puts before it: a source is remembered without it.
        let at = canonical(dir.path()).unwrap();
        let f = Packs {
            _dir: dir,
            game: at.join("game"),
            pack: at.join("pack"),
            data: at.join("data"),
        };
        put(&f.game, "System/Core.u", "core");
        put(&f.pack, "System/New.u", package(1, 5, 412, 300));
        put(&f.pack, "System/New.int", "text");
        for name in ["Zombies", "Merc"] {
            put(
                &f.pack,
                &format!("Mods/{name}.mod"),
                format!("m_szKeyword={name}\n"),
            );
            put(
                &f.pack,
                &format!("Mods/{name}/System/{name}.u"),
                package(2, 5, 412, 300),
            );
        }
        fs::create_dir_all(&f.data).unwrap();
        f
    }

    fn import(f: &Packs, choose: &dyn Fn(&str) -> Newer) -> Result<ImportReport, String> {
        import_choosing(
            plan_import(&f.pack, &f.game, None).unwrap(),
            &f.data,
            choose,
        )
    }

    fn not_asked(name: &str) -> Newer {
        panic!("asked about {name}")
    }

    /// The pack folder now has another Zombies.
    fn newer_zombies(f: &Packs) {
        put(
            &f.pack,
            "Mods/Zombies/System/Zombies.u",
            package(3, 5, 412, 300),
        );
    }

    const ZOMBIES_U: &str = "mods/zombies/Mods/Zombies/System/Zombies.u";

    // ---- rename

    #[test]
    fn a_rename_moves_the_profile_its_overlay_and_its_save_sources() {
        let d = two_profiles();
        let data = d.path();
        let mut s = SetupState::new(PathBuf::from("/game"));
        s.save_sources
            .insert("zombies".into(), vec!["/game/Save".into()]);
        s.save(data).unwrap();
        rename(data, "zombies", "Зомби (мои)").unwrap();
        assert_eq!(ModProfile::list(data), ["vanilla", "merc", "Зомби (мои)"]);
        let p = ModProfile::load(data, "Зомби (мои)").unwrap();
        assert_eq!(p.layers, ["base", "zombies"], "the layers keep their names");
        assert_eq!(
            read(p.overlay_dir(data).join("Save/campaigns/me.cmp")),
            "zombies saves"
        );
        assert!(!data.join("overlays/zombies").exists() && !data.join(RENAMING).exists());
        let s = SetupState::load(data).unwrap();
        assert_eq!(s.save_sources.keys().collect::<Vec<_>>(), ["Зомби (мои)"]);
    }

    #[test]
    fn a_rename_can_change_only_the_case() {
        let d = two_profiles();
        rename(d.path(), "zombies", "Zombies").unwrap();
        assert_eq!(ModProfile::list(d.path()), ["vanilla", "Zombies", "merc"]);
        let p = ModProfile::load(d.path(), "Zombies").unwrap();
        assert_eq!(
            read(p.overlay_dir(d.path()).join("Save/campaigns/me.cmp")),
            "zombies saves"
        );
    }

    #[test]
    fn a_name_another_profile_has_in_any_case_is_taken() {
        let d = two_profiles();
        let data = d.path();
        profile("Мои", &[]).save(data).unwrap();
        // Saves with no profile: a rename must not mix two profiles' saves.
        put(data, "overlays/Old/Save/campaigns/me.cmp", "someone's");
        let before = tree(data);
        for to in ["merc", "MERC", "Vanilla", "мои", "old"] {
            assert_eq!(
                rename(data, "zombies", to),
                Err(RenameError::NameTaken),
                "{to}"
            );
        }
        assert_eq!(tree(data), before);
    }

    #[test]
    fn names_windows_cannot_hold_are_refused() {
        let d = two_profiles();
        let long = "x".repeat(201);
        for bad in [
            "", " ", ".", "..", "a/b", "a\\b", "a:b", "what?", "a*", "\"a\"", "<a>", "a|b", "a\tb",
            "a.", "a ", "con", "NUL", "nul.txt", "Com1", "lpt9.x", "COM¹", &long,
        ] {
            let r = rename(d.path(), "zombies", bad);
            assert!(matches!(r, Err(RenameError::BadName(_))), "{bad:?}: {r:?}");
        }
        for good in ["Console", "com10", "v1.2", &"Ж".repeat(60)] {
            let from = ModProfile::list(d.path())
                .into_iter()
                .find(|n| n != "vanilla" && n != "merc")
                .unwrap();
            assert_eq!(rename(d.path(), &from, good), Ok(()), "{good}");
        }
    }

    #[test]
    fn a_rename_cut_short_is_finished_by_the_next_change() {
        for cut in 0..=2 {
            let d = two_profiles();
            let data = d.path();
            let r = Renaming {
                from: "zombies".into(),
                to: "undead".into(),
            };
            write_json(&data.join(RENAMING), &r).unwrap();
            for (from, to) in &rename_moves(&r)[..cut] {
                move_one(&data.join(from), &data.join(to)).unwrap();
            }
            drop(begin(data).unwrap());
            assert_eq!(
                ModProfile::list(data),
                ["vanilla", "merc", "undead"],
                "cut {cut}"
            );
            let p = ModProfile::load(data, "undead").unwrap();
            assert_eq!(
                read(p.overlay_dir(data).join("Save/campaigns/me.cmp")),
                "zombies saves"
            );
            assert!(!data.join(RENAMING).exists());
        }
    }

    #[test]
    fn a_rename_that_fails_half_way_leaves_the_old_profile_whole() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        let file = data.join("mod-profiles/zombies.json");
        stuck(&data.join("mod-profiles"), &file, || {
            assert!(matches!(
                rename(data, "zombies", "undead"),
                Err(RenameError::Io(_))
            ));
        });
        assert_eq!(tree(data), before);
    }

    // ---- remove and restore

    #[test]
    fn remove_then_restore_gives_the_same_tree_back() {
        let d = two_profiles();
        let data = d.path();
        // Written by hand: its bytes come back as they were.
        put(
            data,
            "mod-profiles/zombies.json",
            r#"{"name":"zombies","mod_keyword":"X","layers":["base","zombies"]}"#,
        );
        let mut s = SetupState::new(PathBuf::from("/game"));
        s.save_sources
            .insert("zombies".into(), vec!["/game/Save".into()]);
        s.save(data).unwrap();
        let before = tree(data);
        remove(data, "zombies", false, at_day(0)).unwrap();
        assert_eq!(ModProfile::list(data), ["vanilla", "merc"]);
        assert!(!data.join("mods/zombies").exists() && !data.join("overlays/zombies").exists());
        assert!(SetupState::load(data).unwrap().save_sources.is_empty());
        let gone = removed(data);
        assert_eq!(gone.len(), 1);
        assert_eq!(
            (gone[0].name.as_str(), gone[0].when),
            ("zombies", at_day(0))
        );
        let kept = ["zombies", "zombies binds", "zombies plan", "zombies saves"];
        assert!(gone[0].bytes >= kept.iter().map(|k| k.len() as u64).sum::<u64>());
        assert_eq!(restore(data, &gone[0]).unwrap(), "zombies");
        assert_eq!(tree(data), before);
        assert!(removed(data).is_empty());
        assert!(restore(data, &gone[0]).is_err(), "only once");
    }

    #[test]
    fn a_layer_another_profile_uses_stays() {
        let d = two_profiles();
        let data = d.path();
        profile("other", &["ZOMBIES"]).save(data).unwrap();
        remove(data, "zombies", false, at_day(0)).unwrap();
        assert!(data.join("mods/base/System/Base.u").is_file());
        assert!(
            data.join("mods/zombies/Mods/zombies.mod").is_file(),
            "used in another spelling"
        );
    }

    #[test]
    fn an_unreadable_profile_may_use_any_layer() {
        let d = two_profiles();
        let data = d.path();
        put(data, "mod-profiles/broken.json", "not json");
        remove(data, "zombies", false, at_day(0)).unwrap();
        assert!(data.join("mods/zombies/Mods/zombies.mod").is_file());
        assert_eq!(restore(data, &removed(data)[0]).unwrap(), "zombies");
    }

    #[test]
    fn a_shared_layer_is_found_wherever_it_went() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        // `base` stays with merc, then goes along with it.
        remove(data, "zombies", false, at_day(0)).unwrap();
        remove(data, "merc", false, at_day(1)).unwrap();
        assert!(!data.join("mods/base").exists());
        let gone = removed(data);
        assert_eq!(
            gone.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["merc", "zombies"],
            "newest first"
        );
        restore(data, &gone[1]).unwrap();
        assert!(
            ModProfile::load(data, "zombies")
                .unwrap()
                .resolve(data)
                .is_ok()
        );
        assert_eq!(read(data.join("mods/base/System/Base.u")), "base");
        restore(data, &gone[0]).unwrap();
        assert_eq!(tree(data), before);
    }

    #[test]
    fn deleting_a_profile_leaves_a_removed_one_its_shared_layer() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "zombies", false, at_day(0)).unwrap();
        remove(data, "merc", false, at_day(1)).unwrap();
        delete_now(data, &removed(data)[0]).unwrap();
        let gone = removed(data);
        assert_eq!(gone.len(), 1);
        restore(data, &gone[0]).unwrap();
        assert_eq!(read(data.join("mods/base/System/Base.u")), "base");
        assert!(!data.join("mods/merc").exists());
    }

    #[test]
    fn a_shared_layer_that_is_gone_can_be_repaired_after_the_restore() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        remove(&f.data, "zombies", false, at_day(0)).unwrap();
        // By hand, with its record.
        fs::remove_dir_all(f.data.join("mods/ce-base")).unwrap();
        fs::remove_file(f.data.join("mods/ce-base.source.json")).unwrap();
        assert_eq!(restore(&f.data, &removed(&f.data)[0]).unwrap(), "zombies");
        assert_eq!(repair(&f.data, "zombies").unwrap().copied.len(), 2);
        assert!(
            ModProfile::load(&f.data, "zombies")
                .unwrap()
                .resolve(&f.data)
                .is_ok()
        );
    }

    #[test]
    fn a_layer_name_taken_since_does_not_mix_two_versions() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        remove(&f.data, "zombies", false, at_day(0)).unwrap();
        newer_zombies(&f);
        import(&f, &not_asked).unwrap();
        assert_eq!(
            restore(&f.data, &removed(&f.data)[0]).unwrap(),
            "zombies (restored)"
        );
        let p = ModProfile::load(&f.data, "zombies (restored)").unwrap();
        assert_eq!(p.layers, ["ce-base", "zombies (restored)"]);
        let old = f
            .data
            .join("mods/zombies (restored)/Mods/Zombies/System/Zombies.u");
        assert_eq!(fs::read(old).unwrap(), package(2, 5, 412, 300));
        assert_eq!(
            fs::read(f.data.join(ZOMBIES_U)).unwrap(),
            package(3, 5, 412, 300)
        );
        assert_eq!(repair(&f.data, "zombies").unwrap(), RepairReport::default());
        assert_eq!(
            repair(&f.data, "zombies (restored)").unwrap(),
            RepairReport::default(),
            "its record came along"
        );
    }

    #[test]
    fn a_shared_layer_is_told_from_a_newer_one_of_its_name() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        remove(&f.data, "zombies", false, at_day(0)).unwrap();
        remove(&f.data, "merc", false, at_day(1)).unwrap();
        put(&f.pack, "System/New.int", "newer text");
        import(&f, &not_asked).unwrap();
        let gone = removed(&f.data);
        for (r, name) in gone.iter().zip(["merc (restored)", "zombies (restored)"]) {
            assert_eq!(restore(&f.data, r).unwrap(), name);
            let p = ModProfile::load(&f.data, name).unwrap();
            assert_eq!(p.layers, ["ce-base (restored)", name]);
        }
        assert_eq!(
            read(f.data.join("mods/ce-base (restored)/System/New.int")),
            "text"
        );
        assert_eq!(
            read(f.data.join("mods/ce-base/System/New.int")),
            "newer text"
        );
    }

    #[test]
    fn a_profile_name_taken_since_restores_beside_it() {
        let d = two_profiles();
        let data = d.path();
        for n in 0..2 {
            remove(data, "zombies", false, at_day(n)).unwrap();
            profile("Zombies", &["base"]).save(data).unwrap();
            rename(data, "Zombies", "zombies").unwrap();
        }
        let names: Vec<String> = removed(data)
            .iter()
            .rev()
            .map(|r| restore(data, r).unwrap())
            .collect();
        assert_eq!(names, ["zombies (restored)", "zombies (restored 2)"]);
        let p = ModProfile::load(data, "zombies (restored)").unwrap();
        assert_eq!(
            read(p.overlay_dir(data).join("Save/campaigns/me.cmp")),
            "zombies saves"
        );
        assert_eq!(ModProfile::load(data, "zombies").unwrap().layers, ["base"]);
    }

    #[test]
    fn keep_plans_copies_them_into_vanilla_and_overwrites_none() {
        let d = two_profiles();
        let data = d.path();
        put(data, "overlay/Save/plan/Peaks/Mission/Mine.pln", "mine");
        put(
            data,
            "overlays/zombies/Save/Plan/Peaks/Mission/mine.pln",
            "zombies'",
        );
        remove(data, "zombies", true, at_day(0)).unwrap();
        let plans = data.join("overlay/Save/plan/Peaks/Mission");
        assert_eq!(read(plans.join("Mine.pln")), "mine");
        assert_eq!(read(plans.join("zombies.pln")), "zombies plan");
        assert_eq!(fs::read_dir(plans).unwrap().count(), 2);
        assert_eq!(
            read(data.join("overlay/Save/Profiles/user.ini")),
            "vanilla binds"
        );
        remove(data, "merc", false, at_day(0)).unwrap();
        assert!(
            !data
                .join("overlay/Save/plan/Peaks/Mission/merc.pln")
                .exists()
        );
    }

    #[test]
    fn vanilla_is_neither_renamed_nor_removed() {
        let d = two_profiles();
        let before = tree(d.path());
        for name in ["vanilla", "Vanilla"] {
            assert!(matches!(
                rename(d.path(), name, "mine"),
                Err(RenameError::Io(_))
            ));
            assert!(remove(d.path(), name, false, at_day(0)).is_err());
        }
        assert_eq!(tree(d.path()), before);
    }

    #[test]
    fn a_removal_cut_short_anywhere_keeps_the_profile_or_the_entry() {
        let mut cut = 0;
        loop {
            let d = two_profiles();
            let data = d.path();
            let before = tree(data);
            let (dir, entry) = start_remove(data, "zombies", at_day(0), &[]).unwrap();
            let Step::Removing { moves } = &entry.step else {
                panic!()
            };
            if cut > moves.len() {
                assert!(cut > 3);
                break;
            }
            for (from, to) in &moves[..cut] {
                move_one(&data.join(from), &data.join(to)).unwrap();
            }
            // The crash. What a launcher shows then, before anything is finished:
            let listed = ModProfile::list(data).contains(&"zombies".to_string());
            assert_eq!(removed(data).len(), usize::from(!listed), "cut {cut}");
            if listed {
                drop(begin(data).unwrap());
                assert_eq!(tree(data), before, "nothing had moved yet");
            } else {
                restore(data, &removed(data)[0]).unwrap();
                assert_eq!(tree(data), before, "cut {cut}");
            }
            assert!(!dir.exists());
            cut += 1;
        }
    }

    #[test]
    fn a_restore_cut_short_anywhere_is_finished_by_the_next_change() {
        let mut cut = 0;
        loop {
            let d = two_profiles();
            let data = d.path();
            let before = tree(data);
            remove(data, "zombies", false, at_day(0)).unwrap();
            let (dir, entry) = find_entry(data, &removed(data)[0]).unwrap();
            let (_, entry) = start_restore(data, &dir, entry).unwrap();
            let Step::Restoring { moves, .. } = &entry.step else {
                panic!()
            };
            if cut > moves.len() {
                assert!(cut > 3);
                break;
            }
            for (from, to) in &moves[..cut] {
                move_one(&data.join(from), &data.join(to)).unwrap();
            }
            let listed = ModProfile::list(data).contains(&"zombies".to_string());
            assert_eq!(removed(data).len(), usize::from(!listed), "cut {cut}");
            drop(begin(data).unwrap());
            assert_eq!(tree(data), before, "cut {cut}");
            cut += 1;
        }
    }

    #[test]
    fn a_removal_or_restore_that_fails_half_way_changes_nothing() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        let mod_file = data.join("mods/zombies/Mods/zombies.mod");
        stuck(&data.join("mods"), &mod_file, || {
            assert!(remove(data, "zombies", false, at_day(0)).is_err())
        });
        assert_eq!(tree(data), before);
        remove(data, "zombies", false, at_day(0)).unwrap();
        let held = tree(data);
        stuck(&data.join("overlays"), &saves_of_removed(data), || {
            assert!(restore(data, &removed(data)[0]).is_err())
        });
        assert_eq!(tree(data), held);
        restore(data, &removed(data)[0]).unwrap();
        assert_eq!(tree(data), before);
    }

    #[test]
    fn a_restore_under_other_names_that_fails_can_be_tried_again() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "zombies", false, at_day(0)).unwrap();
        profile("zombies", &["zombies"]).save(data).unwrap();
        put(data, "mods/zombies/new.txt", "new");
        let held = tree(data);
        stuck(&data.join("overlays"), &saves_of_removed(data), || {
            assert!(restore(data, &removed(data)[0]).is_err())
        });
        assert_eq!(tree(data), held);
        assert_eq!(
            restore(data, &removed(data)[0]).unwrap(),
            "zombies (restored)"
        );
        let p = ModProfile::load(data, "zombies (restored)").unwrap();
        assert_eq!(p.layers, ["base", "zombies (restored)"]);
        assert_eq!(
            read(data.join("mods/zombies (restored)/Mods/zombies.mod")),
            "zombies"
        );
        assert_eq!(read(data.join("mods/zombies/new.txt")), "new");
    }

    #[test]
    fn a_half_renamed_profile_is_not_used_until_the_rename_can_go_on() {
        let d = two_profiles();
        let data = d.path();
        let r = Renaming {
            from: "zombies".into(),
            to: "undead".into(),
        };
        write_json(&data.join(RENAMING), &r).unwrap();
        // The program ended after the overlay had its new name.
        let (from, to) = &rename_moves(&r)[0];
        move_one(&data.join(from), &data.join(to)).unwrap();
        let file = data.join("mod-profiles/zombies.json");
        stuck(&data.join("mod-profiles"), &file, || {
            // Played now, it would get an empty overlay, and its saves would be in nobody's.
            assert!(finish_interrupted(data).is_err());
            assert!(remove(data, "zombies", false, at_day(0)).is_err());
        });
        finish_interrupted(data).unwrap();
        assert_eq!(ModProfile::list(data), ["vanilla", "merc", "undead"]);
        let saves = data.join("overlays/undead/Save/campaigns/me.cmp");
        assert_eq!(read(saves), "zombies saves");
    }

    /// A change is made while something is in the way of each file and folder of the data folder in
    /// turn. It is done whole or not at all, and can be made once nothing is in the way. (An empty
    /// folder may stay behind.)
    #[test]
    fn a_change_with_something_in_its_way_is_whole_or_not_at_all() {
        type Change = (&'static str, bool, fn(&Path) -> Result<(), String>);
        // An entry that cannot be read now is not in the list.
        fn first(data: &Path) -> Result<Removed, String> {
            removed(data).pop().ok_or_else(|| "not listed".into())
        }
        let changes: [Change; 4] = [
            ("rename", false, |data| {
                rename(data, "zombies", "undead").map_err(|e| format!("{e:?}"))
            }),
            ("remove", false, |data| {
                remove(data, "zombies", false, at_day(0)).map(drop)
            }),
            ("restore", true, |data| {
                restore(data, &first(data)?).map(drop)
            }),
            ("delete", true, |data| delete_now(data, &first(data)?)),
        ];
        for (what, on_removed, change) in changes {
            let start = || {
                let d = two_profiles();
                if on_removed {
                    remove(d.path(), "zombies", false, at_day(0)).unwrap();
                }
                d
            };
            let d = start();
            let places = tree(d.path());
            let before = files_of(d.path());
            change(d.path()).unwrap();
            let want = files_of(d.path());
            for place in places.keys() {
                for block in blocks(&start().path().join(place)) {
                    let d = start();
                    let data = d.path();
                    let at = format!("{what}, {block:?} at {}", place.display());
                    let Some(blocked) = block.set(&data.join(place)) else {
                        return;
                    };
                    let done = change(data);
                    drop(blocked);
                    // A deletion that fails late has it out of the list all the same.
                    let gone = what == "delete" && removed(data).is_empty();
                    if done.is_ok() || gone {
                        // The next change clears away what is left of it.
                        finish_interrupted(data).unwrap();
                    } else if let Err(e) = done {
                        assert_eq!(unlike(&files_of(data), &before), [""; 0], "{at}: {e}");
                        change(data).unwrap_or_else(|e| panic!("{at}, again: {e}"));
                    }
                    if what == "remove" && data.join("mods/zombies").exists() {
                        // Another profile could not be read, so its layers stay for that one.
                        assert_eq!(place, Path::new("mod-profiles/merc.json"), "{at}");
                        restore(data, &removed(data)[0]).unwrap();
                        assert_eq!(unlike(&files_of(data), &before), [""; 0], "{at}");
                        continue;
                    }
                    assert_eq!(unlike(&files_of(data), &want), [""; 0], "{at}");
                }
            }
        }
    }

    #[test]
    fn a_refresh_with_something_in_its_way_is_whole_or_not_at_all() {
        // The records tell when they were made.
        let files = |data: &Path| {
            let mut files = files_of(data);
            for (rel, bytes) in &mut files {
                if rel.to_string_lossy().ends_with(".source.json") {
                    *bytes = None;
                }
            }
            files
        };
        let d = two_profiles();
        let before = files(d.path());
        let (_, r) = copied_refresh(&d);
        let places = tree(d.path());
        r.finish(&mut Meter::new(&mut |_| true)).unwrap();
        let want = files(d.path());
        for place in places.keys() {
            for block in blocks(&d.path().join(place)) {
                let d = two_profiles();
                let data = d.path();
                let (_, r) = copied_refresh(&d);
                let at = format!("{block:?} at {}", place.display());
                let Some(blocked) = block.set(&data.join(place)) else {
                    return;
                };
                let done = r.finish(&mut Meter::new(&mut |_| true));
                drop(blocked);
                finish_interrupted(data).unwrap();
                let now = files(data);
                match done {
                    Ok(()) => assert_eq!(now, want, "{at}"),
                    Err(e) => assert!(now == before || now == want, "{at}: {e}: {:?}", now.keys()),
                }
            }
        }
    }

    #[test]
    fn a_replacing_import_or_a_repair_with_something_in_its_way_loses_nothing() {
        let start = || {
            let f = packs();
            put(&f.pack, "Save/Profiles/user.ini", "the pack's");
            import(&f, &not_asked).unwrap();
            put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
            put(&f.data, "overlays/zombies/Save/Profiles/user.ini", "mine");
            put(&f.data, "mods/zombies/mine.txt", "mine");
            f
        };
        let theirs = |data: &Path| {
            let mut kept: Vec<_> = tree(data).into_values().flatten().collect();
            kept.retain(|b| b == b"plan" || b == b"mine");
            kept.sort();
            kept.dedup();
            kept.len()
        };
        let f = start();
        let mut places: Vec<(bool, PathBuf)> = Vec::new();
        places.extend(tree(&f.data).into_keys().map(|p| (true, p)));
        places.extend(tree(&f.pack).into_keys().map(|p| (false, p)));
        for repairs in [false, true] {
            for (in_data, place) in &places {
                let root = |f: &Packs| {
                    if *in_data {
                        f.data.clone()
                    } else {
                        f.pack.clone()
                    }
                };
                for block in blocks(&root(&f).join(place)) {
                    let f = start();
                    if repairs {
                        put(&f.data, ZOMBIES_U, package(9, 5, 412, 300));
                    } else {
                        newer_zombies(&f);
                    }
                    let change = || {
                        if repairs {
                            let done = repair(&f.data, "zombies");
                            return done.map(drop).map_err(|e| format!("{e:?}"));
                        }
                        let plan = plan_import(&f.pack, &f.game, None)?;
                        import_choosing(plan, &f.data, &|_| Newer::Replace).map(drop)
                    };
                    let before = files_of(&f.data);
                    let at = format!("repairs {repairs}: {block:?} at {}", place.display());
                    let Some(blocked) = block.set(&root(&f).join(place)) else {
                        return;
                    };
                    let done = change();
                    drop(blocked);
                    if let Err(e) = done {
                        assert_eq!(files_of(&f.data), before, "{at}: {e}");
                    }
                    change().unwrap_or_else(|e| panic!("{at}, again: {e}"));
                    assert_eq!(theirs(&f.data), 2, "{at}");
                    let overlay = f.data.join("overlays/zombies/Save");
                    assert_eq!(read(overlay.join("Plan/a.pln")), "plan", "{at}");
                    assert_eq!(read(overlay.join("Profiles/user.ini")), "mine", "{at}");
                    let p = ModProfile::load(&f.data, "zombies").unwrap();
                    assert!(
                        damaged(&f.data, "zombies").is_empty(),
                        "{at}: {:?}",
                        p.layers
                    );
                }
            }
        }
    }

    #[test]
    fn what_an_earlier_import_left_does_not_join_the_new_profile() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/Profiles/user.ini", "mine");
        newer_zombies(&f);
        let left = f.data.join("overlays/.zombies.new/Save/Profiles");
        put(&left, "user.ini", "of last month");
        let binds = || read(f.data.join("overlays/zombies/Save/Profiles/user.ini"));
        stuck(&left, &left.join("user.ini"), || {
            assert!(import(&f, &|_| Newer::Replace).is_err());
            assert_eq!(binds(), "mine");
            assert!(removed(&f.data).is_empty());
        });
        import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(binds(), "mine");
    }

    #[test]
    fn profiles_in_a_folder_with_a_long_path_are_changed_whole() {
        // More than the 260 characters that Windows had for a path.
        let d = tempfile::tempdir().unwrap();
        let deep = d
            .path()
            .join("a folder with a long name ".repeat(5).trim_end());
        let data = &deep.join("and one more in it ".repeat(8).trim_end());
        fs::create_dir_all(&deep).unwrap();
        fs::rename(two_profiles().keep(), data).unwrap();
        assert!(data.to_string_lossy().len() > 260);
        let before = tree(data);
        rename(data, "zombies", "undead").unwrap();
        rename(data, "undead", "zombies").unwrap();
        remove(data, "zombies", true, at_day(0)).unwrap();
        let plan = data.join("overlay/Save/Plan/Peaks/Mission/zombies.pln");
        assert_eq!(read(plan.clone()), "zombies plan");
        restore(data, &removed(data)[0]).unwrap();
        fs::remove_dir_all(data.join("overlay/Save/Plan")).unwrap();
        // (`tree` has the bytes of the profile file too, which a rename writes anew.)
        assert_eq!(
            tree(data).into_keys().collect::<Vec<_>>(),
            before.into_keys().collect::<Vec<_>>()
        );
        remove(data, "zombies", false, at_day(0)).unwrap();
        delete_now(data, &removed(data)[0]).unwrap();
        assert!(!data.join(HOLDING).exists());

        let mut f = packs();
        f.data = data.clone();
        import(&f, &|_| Newer::Skip).unwrap();
        fs::remove_file(data.join(ZOMBIES_U)).unwrap();
        assert_eq!(
            repair(data, "zombies").unwrap().copied,
            [data.join(ZOMBIES_U)]
        );
        newer_zombies(&f);
        import(&f, &|_| Newer::Replace).unwrap();
        assert!(damaged(data, "zombies").is_empty());
        assert!(removed(data).iter().any(|r| r.name == "zombies"));
    }

    // ---- delete

    #[test]
    fn what_a_link_leads_to_outlives_every_deletion() {
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "System/Mine.u", "mine");
        let theirs = tree(outside.path());
        let link = |at: PathBuf| {
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            link_dir(outside.path(), &at);
        };
        let d = two_profiles();
        let data = d.path();
        let mods = data.join("mods");

        // What a refresh and a deletion that were cut short left.
        link(data.join(REFRESH).join("new/link"));
        let deleting = data.join(HOLDING).join(format!("{DELETING}1-1"));
        link(deleting.join("link"));
        finish_interrupted(data).unwrap();
        assert!(!exists(&data.join(REFRESH)) && !exists(&deleting));
        // The holding folder of a refresh: with a link in it, or one itself.
        link(data.join(REFRESH).join("link"));
        drop(Refresh::new(data).unwrap());
        link(data.join(REFRESH));
        let r = Refresh::new(data).unwrap();
        assert!(!exists(&data.join(REFRESH)));
        link(data.join(REFRESH).join("link"));
        drop(r);
        assert!(!exists(&data.join(REFRESH)));
        // A layer: the same.
        link(mods.join("zombies/link"));
        remove_layer(&mods, "zombies");
        assert!(!exists(&mods.join("zombies")));
        link(mods.join("zombies"));
        remove_layer(&mods, "zombies");
        assert!(!exists(&mods.join("zombies")));
        assert_eq!(tree(outside.path()), theirs);

        // The overlay of a profile that could not be made.
        let from = data.join("from");
        put(&from, "Profiles/user.ini", "binds");
        link(from.join("Plan"));
        let bad = profile("new", &["no/layer"]);
        assert!(make_with_saves(data, &bad, &[from], &mut CopyReport::default()).is_err());
        assert!(!exists(&data.join("overlays/new")));
        // The new overlay of an earlier import that replaced a profile.
        for inside in ["link", ""] {
            let f = packs();
            import(&f, &not_asked).unwrap();
            newer_zombies(&f);
            let staged = f.data.join("overlays/.zombies.new");
            link(if inside.is_empty() {
                staged.clone()
            } else {
                staged.join(inside)
            });
            import(&f, &|_| Newer::Replace).unwrap();
            assert!(!exists(&staged));
        }
        assert_eq!(tree(outside.path()), theirs);
    }

    #[test]
    fn a_removed_profile_goes_a_day_after_it_was_first_seen_30_days_old() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "zombies", false, at_day(0)).unwrap();
        remove(data, "merc", false, at_day(2)).unwrap();
        let days = |day| {
            removed_at(data, at_day(day))
                .iter()
                .map(|r| r.days_left)
                .collect::<Vec<_>>()
        };
        assert_eq!(days(2), [30, 28]);
        purge_old(data, at_day(29));
        assert_eq!(days(29), [3, 1]);
        // 30 days: seen, and seen again too early.
        purge_old(data, at_day(30));
        purge_old(data, at_day(31) - Duration::from_secs(1));
        assert_eq!(days(30), [2, 0]);
        assert_eq!(days(40), [0, 0], "never below 0");
        purge_old(data, at_day(31));
        assert_eq!(days(31), [1]);
        assert_eq!(removed(data)[0].name, "merc");
        let left = tree(data);
        assert!(
            left.keys()
                .all(|p| !p.to_string_lossy().contains("zombies")),
            "{:?}",
            left.keys()
        );
    }

    #[test]
    fn a_wrong_clock_deletes_nothing() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "zombies", false, at_day(0)).unwrap();
        // Far ahead once, then right again: the mark of the first does not count.
        purge_old(data, at_day(9000));
        purge_old(data, at_day(5));
        assert_eq!(removed_at(data, at_day(5))[0].days_left, 25);
        purge_old(data, at_day(30));
        assert_eq!(removed(data).len(), 1, "marked anew");
        // Old enough, but the mark lies ahead.
        purge_old(data, at_day(20));
        purge_old(data, at_day(9000));
        purge_old(data, at_day(40));
        purge_old(data, at_day(41));
        assert_eq!(removed(data).len(), 1);
        purge_old(data, UNIX_EPOCH);
        assert_eq!(removed_at(data, UNIX_EPOCH)[0].days_left, 30);
    }

    #[test]
    fn a_removal_under_a_clock_that_was_not_set_counts_from_the_first_purge() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "zombies", false, UNIX_EPOCH).unwrap();
        assert_eq!(removed_at(data, at_day(0))[0].days_left, 30);
        purge_old(data, at_day(0));
        purge_old(data, at_day(2));
        let left = removed_at(data, at_day(2));
        assert_eq!((left[0].when, left[0].days_left), (at_day(0), 28));
        purge_old(data, at_day(30));
        purge_old(data, at_day(31));
        assert!(removed(data).is_empty());
    }

    // ---- what the files on disk say

    /// Writes `text` with each of `bad` in the place of `BAD`, and checks that no change of a
    /// profile then moves anything, inside the data folder or beside it.
    fn moves_nothing(
        set_up: impl Fn(&Path) -> PathBuf,
        text: &str,
        bad: &[&str],
        then: impl Fn(&Path),
    ) {
        for bad in bad {
            let d = tempfile::tempdir().unwrap();
            let data = d.path().join("data");
            fs::rename(two_profiles().keep(), &data).unwrap();
            put(d.path(), "outside/file.txt", "theirs");
            let file = set_up(&data);
            let bad = bad.replace("ROOT", d.path().to_str().unwrap());
            fs::write(&file, text.replace("BAD", &bad)).unwrap();
            let before = tree(d.path());
            let skip_lock = |mut t: Tree| {
                t.remove(Path::new("data/game.lock"));
                t
            };
            drop(begin(&data).unwrap());
            then(&data);
            assert_eq!(
                skip_lock(tree(d.path())),
                skip_lock(before),
                "{bad}: {text}"
            );
        }
    }

    #[test]
    fn a_rename_file_that_leaves_the_folder_moves_nothing() {
        let journal = |data: &Path| data.join(RENAMING);
        let bad = ["../../outside", "ROOT/outside", "..", "a/b"];
        moves_nothing(journal, r#"{"from":"BAD","to":"mine"}"#, &bad, |_| {});
        moves_nothing(journal, r#"{"from":"zombies","to":"BAD"}"#, &bad, |_| {});
    }

    #[test]
    fn an_entry_that_leaves_the_folder_moves_nothing() {
        let entry = |data: &Path| {
            let dir = data.join(HOLDING).join("1-1");
            put(
                &dir,
                PROFILE,
                r#"{"name":"x","mod_keyword":"X","layers":[]}"#,
            );
            put(&dir, "mods/x/a.txt", "x");
            dir.join(ENTRY)
        };
        let restore_all = |data: &Path| {
            for r in removed(data) {
                assert!(restore(data, &r).is_err());
            }
        };
        let paths = ["../outside", "ROOT/outside", "mods/../../outside", ".."];
        let names = ["../overlay", "ROOT/outside", "..", ""];
        let p = r#"{"name":"x","mod_keyword":"X","layers":[]}"#;
        for text in [
            r#"{"name":"x","when":1,"layers":[],"step":{"removing":{"moves":[["BAD","mods/taken"]]}}}"#.to_string(),
            r#"{"name":"x","when":1,"layers":[],"step":{"removing":{"moves":[["mods/merc","BAD/in"]]}}}"#.to_string(),
            format!(r#"{{"name":"x","when":1,"layers":[],"step":{{"restoring":{{"was":{p},"new":{p},"moves":[["BAD","mods/taken"]]}}}}}}"#),
        ] {
            moves_nothing(entry, &text, &paths, restore_all);
        }
        let named = r#"{"name":"BAD","mod_keyword":"X","layers":[]}"#;
        let layered = r#"{"name":"x","mod_keyword":"X","layers":["BAD"]}"#;
        let moves = r#"[["mods/merc","mods/taken"]]"#;
        let mut texts = vec![
            r#"{"name":"BAD","when":1,"layers":[],"step":"removed"}"#.to_string(),
            r#"{"name":"x","when":1,"layers":[{"name":"BAD"}],"step":"removed"}"#.to_string(),
        ];
        for (was, new) in [(named, p), (p, named), (layered, p), (p, layered)] {
            texts.push(format!(
                r#"{{"name":"x","when":1,"layers":[],"step":{{"restoring":{{"was":{was},"new":{new},"moves":{moves}}}}}}}"#
            ));
        }
        for text in texts {
            moves_nothing(entry, &text, &names, restore_all);
        }
        // The profile file of a good entry.
        let profile = |data: &Path| {
            let e = entry(data);
            fs::write(
                e,
                r#"{"name":"x","when":1,"layers":[{"name":"x"}],"step":"removed"}"#,
            )
            .unwrap();
            data.join(HOLDING).join("1-1").join(PROFILE)
        };
        for text in [named, layered] {
            moves_nothing(profile, text, &names, restore_all);
        }
    }

    // ---- changes that cannot be undone or finished at once

    #[test]
    fn a_roll_back_that_cannot_go_on_leaves_the_rest_in_the_entry() {
        let d = two_profiles();
        let data = d.path();
        let (dir, mut entry) = start_remove(data, "zombies", at_day(0), &[]).unwrap();
        let Step::Removing { moves } = &mut entry.step else {
            panic!()
        };
        // Fails after making the folder the overlay came from, so the overlay cannot go back.
        moves.push(("overlays".into(), "overlays/zombies/in/itself".into()));
        assert!(finish_remove(data, &dir, entry).is_err());
        assert!(dir.join(OVERLAY).join("Save/campaigns/me.cmp").is_file());
        assert!(dir.join(ENTRY).is_file() && dir.join(PROFILE).is_file());
        assert_eq!(removed(data).len(), 1, "still in one of the two lists");
        assert!(!ModProfile::list(data).contains(&"zombies".to_string()));
    }

    #[test]
    fn a_restore_that_cannot_be_finished_yet_is_not_forgotten_or_purged() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        remove(data, "zombies", false, at_day(0)).unwrap();
        let (dir, entry) = find_entry(data, &removed(data)[0]).unwrap();
        let (_, entry) = start_restore(data, &dir, entry).unwrap();
        let Step::Restoring { moves, .. } = &entry.step else {
            panic!()
        };
        // The crash comes after the layer is back.
        let (from, to) = &moves[0];
        move_one(&data.join(from), &data.join(to)).unwrap();
        stuck(&data.join("overlays"), &saves_of_removed(data), || {
            for day in [40, 42] {
                purge_old(data, at_day(day));
            }
            assert!(restore(data, &removed(data)[0]).is_err());
            assert!(data.join("mods/zombies").exists());
        });
        drop(begin(data).unwrap());
        assert_eq!(tree(data), before);
    }

    #[test]
    fn a_half_moved_profile_is_neither_restored_without_its_saves_nor_deleted() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        let (_, entry) = start_remove(data, "zombies", at_day(0), &[]).unwrap();
        let Step::Removing { moves } = &entry.step else {
            panic!()
        };
        let (from, to) = &moves[0];
        move_one(&data.join(from), &data.join(to)).unwrap();
        let r = removed(data).remove(0);
        let saves = data.join("overlays/zombies/Save/campaigns/me.cmp");
        stuck(&data.join("overlays"), &saves, || {
            // The files: an empty folder may have been made for the layers.
            let files = || tree(data).into_iter().filter(|(_, b)| b.is_some());
            let stuck: Vec<_> = files().collect();
            assert!(restore(data, &r).is_err());
            assert!(delete_now(data, &r).is_err());
            assert_eq!(files().collect::<Vec<_>>(), stuck);
        });
        assert_eq!(restore(data, &r).unwrap(), "zombies");
        assert_eq!(tree(data), before);
    }

    #[test]
    fn a_purge_finishes_a_rename_with_no_removed_profiles() {
        let d = two_profiles();
        let data = d.path();
        let r = Renaming {
            from: "zombies".into(),
            to: "undead".into(),
        };
        write_json(&data.join(RENAMING), &r).unwrap();
        purge_old(data, at_day(0));
        assert_eq!(ModProfile::list(data), ["vanilla", "merc", "undead"]);
        assert!(!data.join(RENAMING).exists());
    }

    #[test]
    fn remove_names_the_plans_vanilla_did_not_get() {
        let d = two_profiles();
        let data = d.path();
        put(data, "overlay/Save/Plan/Peaks/Mission/Mine.pln", "mine");
        put(data, "overlay/Save/Plan/Peaks/Mission/same.pln", "same");
        let plans = data.join("overlays/zombies/Save/Plan");
        put(&plans, "Peaks/Mission/mine.pln", "zombies'");
        put(&plans, "Peaks/Mission/same.pln", "same");
        // A link is not followed, so what it leads to is not copied.
        link_dir(&data.join("mods"), &plans.join("linked"));
        let want = ["peaks/mission/mine.pln", "linked"];
        // It is one plan in any case. A disk that ignores case finds vanilla's by the name of
        // the other one, and that is the name that comes back.
        let left = remove(data, "zombies", true, at_day(0)).unwrap();
        let left: Vec<_> = left.iter().map(|p| p.to_ascii_lowercase()).collect();
        assert_eq!(left, want);
        let vanillas = data.join("overlay/Save/Plan/Peaks/Mission/Mine.pln");
        assert_eq!(fs::read_to_string(vanillas).unwrap(), "mine");
        assert!(remove(data, "merc", false, at_day(0)).unwrap().is_empty());
    }

    #[test]
    fn deleting_never_follows_a_link_out_of_the_holding_folder() {
        let d = two_profiles();
        let data = d.path();
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "System/Mine.u", vec![1; 100_000]);
        let theirs = tree(outside.path());
        // A layer and a folder of the overlay are links to somewhere else.
        fs::remove_dir_all(data.join("mods/zombies")).unwrap();
        link_dir(outside.path(), &data.join("mods/zombies"));
        link_dir(outside.path(), &data.join("overlays/zombies/Save/linked"));
        remove(data, "zombies", false, at_day(0)).unwrap();
        let r = removed(data).remove(0);
        assert!(r.bytes < 5000, "what the links lead to is not counted");
        delete_now(data, &r).unwrap();
        assert_eq!(tree(outside.path()), theirs);
        assert!(removed(data).is_empty() && delete_now(data, &r).is_err());

        // An entry that is itself a link is no entry.
        remove(data, "merc", false, at_day(0)).unwrap();
        let holding = data.join(HOLDING);
        let id = removed(data).remove(0).id;
        let moved = outside.path().join("entry");
        fs::rename(holding.join(&id), &moved).unwrap();
        link_dir(&moved, &holding.join(&id));
        let theirs = tree(outside.path());
        let r = Removed {
            name: "merc".into(),
            when: at_day(0),
            days_left: 0,
            bytes: 0,
            id,
        };
        assert!(removed(data).is_empty());
        assert!(delete_now(data, &r).is_err());
        for day in [99, 101] {
            purge_old(data, at_day(day));
        }
        // Nor is anything in a holding folder that is a link, or named by a path.
        fs::remove_dir_all(&holding).unwrap();
        link_dir(outside.path(), &holding);
        for id in ["entry", "../removed-profiles/entry", "."] {
            assert!(
                delete_now(
                    data,
                    &Removed {
                        id: id.into(),
                        ..r.clone()
                    }
                )
                .is_err()
            );
        }
        for day in [99, 101] {
            purge_old(data, at_day(day));
        }
        assert!(removed(data).is_empty());
        profile("x", &[]).save(data).unwrap();
        assert!(remove(data, "x", false, at_day(0)).is_err());
        assert_eq!(tree(outside.path()), theirs);
    }

    // ---- the game lock

    #[test]
    fn nothing_changes_while_the_game_runs() {
        let f = packs();
        let data = &f.data;
        import(&f, &not_asked).unwrap();
        remove(data, "merc", false, at_day(0)).unwrap();
        fs::remove_file(data.join(ZOMBIES_U)).unwrap();
        newer_zombies(&f);
        let r = removed(data).remove(0);
        let before = tree(data);
        let game = GameLock::take(data).unwrap().unwrap();
        assert!(matches!(
            rename(data, "zombies", "x"),
            Err(RenameError::Io(_))
        ));
        assert!(remove(data, "zombies", true, at_day(0)).is_err());
        assert!(restore(data, &r).is_err());
        assert!(delete_now(data, &r).is_err());
        for day in [99, 101] {
            purge_old(data, at_day(day));
        }
        assert!(matches!(repair(data, "zombies"), Err(RepairError::Io(_))));
        assert!(import(&f, &|_| Newer::Replace).is_err());
        assert_eq!(tree(data), before);
        drop(game);
        delete_now(data, &r).unwrap();
        assert!(GameLock::take(data).unwrap().is_some(), "given back");
    }

    // ---- source records and repair

    #[test]
    fn an_import_records_its_source() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let r = SourceRecord::read(&f.data.join("mods"), "zombies").unwrap();
        assert_eq!(r.source.as_deref(), Some(f.pack.to_str().unwrap()));
        let files: Vec<_> = r
            .files
            .iter()
            .map(|s| (s.path.as_str(), s.id.size, s.id.guid.as_deref()))
            .collect();
        let guid = "02".repeat(16);
        assert_eq!(
            files,
            [
                ("Mods/Zombies.mod", 20, None),
                ("Mods/Zombies/System/Zombies.u", 300, Some(guid.as_str()))
            ]
        );
    }

    #[test]
    fn a_profile_tells_where_its_files_came_from_and_which_are_damaged() {
        let f = packs();
        let before = SystemTime::now();
        import(&f, &not_asked).unwrap();
        let data = &f.data;
        let p = ModProfile::load(data, "zombies").unwrap();
        let from = origin(data, &p).unwrap();
        assert_eq!(
            (from.folder.as_path(), from.is_game),
            (f.pack.as_path(), false)
        );
        assert!(from.when >= before && from.when <= SystemTime::now());
        assert_eq!(origin(data, &ModProfile::vanilla()), None);
        assert!(damaged(data, "zombies").is_empty() && damaged(data, "vanilla").is_empty());

        put(data, ZOMBIES_U, package(9, 5, 412, 300));
        fs::remove_file(data.join("mods/ce-base/System/New.u")).unwrap();
        assert_eq!(
            damaged(data, "zombies"),
            ["System/New.u", "Mods/Zombies/System/Zombies.u"]
        );
    }

    #[test]
    fn a_repair_copies_only_missing_and_damaged_files() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let data = &f.data;
        assert_eq!(repair(data, "zombies").unwrap(), RepairReport::default());
        // Another GUID, another size, a missing file; the player's own file and one with the same
        // size and no GUID are left alone.
        put(data, ZOMBIES_U, package(9, 5, 412, 300));
        fs::remove_file(data.join("mods/ce-base/System/New.u")).unwrap();
        put(data, "mods/ce-base/System/New.int", "longer text");
        put(data, "mods/zombies/Mods/Zombies/extra.txt", "mine");
        put(
            data,
            "mods/zombies/Mods/Zombies.mod",
            "m_szKeyword=ZOMBIES\n",
        );
        let r = repair(data, "zombies").unwrap();
        assert_eq!(
            r.copied,
            [
                data.join("mods/ce-base/System/New.int"),
                data.join("mods/ce-base/System/New.u"),
                data.join(ZOMBIES_U)
            ]
        );
        assert_eq!(
            r.kept,
            [
                data.join("kept/ce-base/System/New.int"),
                data.join("kept/zombies/Mods/Zombies/System/Zombies.u")
            ]
        );
        assert_eq!(read(r.kept[0].clone()), "longer text");
        assert_eq!(fs::read(&r.kept[1]).unwrap(), package(9, 5, 412, 300));
        assert_eq!(
            fs::read(data.join(ZOMBIES_U)).unwrap(),
            package(2, 5, 412, 300)
        );
        assert_eq!(read(data.join("mods/ce-base/System/New.int")), "text");
        assert_eq!(
            read(data.join("mods/zombies/Mods/Zombies/extra.txt")),
            "mine"
        );
        assert_eq!(
            read(data.join("mods/zombies/Mods/Zombies.mod")),
            "m_szKeyword=ZOMBIES\n"
        );
        // Damaged again: the first kept file stays too.
        put(data, "mods/ce-base/System/New.int", "again");
        assert_eq!(
            repair(data, "zombies").unwrap().kept,
            [data.join("kept/ce-base/System/New (2).int")]
        );
        assert_eq!(
            read(data.join("kept/ce-base/System/New.int")),
            "longer text"
        );
    }

    #[test]
    fn a_repair_makes_a_missing_layer_again() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let before = tree(&f.data);
        fs::remove_dir_all(f.data.join("mods/zombies")).unwrap();
        assert_eq!(repair(&f.data, "zombies").unwrap().copied.len(), 2);
        assert_eq!(tree(&f.data), before);
    }

    #[test]
    fn a_source_that_changed_or_is_gone_repairs_nothing() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        fs::remove_file(f.data.join(ZOMBIES_U)).unwrap();
        // This one could be copied, but a repair does all or nothing.
        fs::remove_file(f.data.join("mods/ce-base/System/New.int")).unwrap();
        let before = tree(&f.data);
        let gone = || {
            assert_eq!(repair(&f.data, "zombies"), Err(RepairError::SourceGone));
            assert_eq!(tree(&f.data), before);
        };
        newer_zombies(&f);
        gone();
        fs::remove_file(f.pack.join("Mods/Zombies/System/Zombies.u")).unwrap();
        gone();
        fs::remove_dir_all(&f.pack).unwrap();
        gone();
        assert_eq!(repair(&f.data, "vanilla").unwrap(), RepairReport::default());
    }

    #[test]
    fn a_profile_with_no_source_record_is_not_repaired() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        fs::remove_file(f.data.join("mods/zombies.source.json")).unwrap();
        assert_eq!(repair(&f.data, "zombies"), Err(RepairError::SourceGone));
        // What has a record is repaired, and the rest is named.
        fs::remove_file(f.data.join("mods/ce-base/System/New.int")).unwrap();
        let r = repair(&f.data, "zombies").unwrap();
        assert_eq!(
            (r.copied.len(), r.unchecked),
            (1, vec!["zombies".to_string()])
        );
    }

    #[test]
    fn a_repair_does_not_write_through_a_link() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let system = f.data.join("mods/ce-base/System");
        fs::remove_dir_all(&system).unwrap();
        link_dir(elsewhere.path(), &system);
        assert!(matches!(
            repair(&f.data, "zombies"),
            Err(RepairError::Io(_))
        ));
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn only_copy_is_told_by_the_source() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let only = |name: &str| is_only_copy(&f.data, name);
        assert!(!only("zombies") && !only("vanilla"));
        // From the game's own folder, which Steam's Verify cleans.
        SetupState::new(f.pack.clone()).save(&f.data).unwrap();
        assert!(only("zombies"));
        SetupState::new(f.game.clone()).save(&f.data).unwrap();
        assert!(!only("zombies"));
        // Imported before there were records.
        fs::remove_file(f.data.join("mods/zombies.source.json")).unwrap();
        assert!(only("zombies") && !only("merc"));
        fs::rename(&f.pack, f.pack.with_file_name("elsewhere")).unwrap();
        assert!(only("merc"));
    }

    // ---- the program's own layers

    /// The pack's profiles, with our own layers as a start writes them; `zombies` alone also names
    /// them, as `rs3 mods smart-target` and `ect-fix` leave it.
    fn with_our_layers() -> (Packs, Tree) {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        play_layers(&p, &f.data, true).unwrap();
        p.layers.extend(OURS.map(String::from));
        p.save(&f.data).unwrap();
        let ours = our_files(&f.data);
        assert!(ours.contains_key(Path::new("mods/smart-target/system/SmartTarget.u")));
        assert!(ours.contains_key(Path::new("mods/ect-fix/system/ECTFix.u")));
        (f, ours)
    }

    const OURS: [&str; 2] = ["smart-target", "ect-fix"];

    /// What [`tree`] sees of our own layers.
    fn our_files(data: &Path) -> Tree {
        let mut t = tree(data);
        t.retain(|p, _| {
            OURS.iter()
                .any(|l| p.starts_with(Path::new("mods").join(l)))
        });
        t
    }

    #[test]
    fn our_own_layers_stay_when_a_profile_that_names_them_goes_or_comes_back() {
        let (f, ours) = with_our_layers();
        let data = &f.data;
        let chain = ["ce-base", "zombies", "smart-target", "ect-fix"];
        rename(data, "zombies", "mine").unwrap();
        assert_eq!(ModProfile::load(data, "mine").unwrap().layers, chain);
        assert_eq!(our_files(data), ours);

        let now = SystemTime::now();
        remove(data, "mine", false, now).unwrap();
        assert!(
            !data.join("mods/zombies").exists(),
            "its own layer goes with it"
        );
        assert_eq!(our_files(data), ours, "ours are every profile's");
        let r = removed(data).remove(0);
        assert_eq!(restore(data, &r).unwrap(), "mine");
        assert_eq!(ModProfile::load(data, "mine").unwrap().layers, chain);
        assert_eq!(our_files(data), ours);

        remove(data, "mine", false, now).unwrap();
        delete_now(data, &removed(data).remove(0)).unwrap();
        assert_eq!(our_files(data), ours);
        let merc = ModProfile::load(data, "merc").unwrap();
        let played = play_layers(&merc, data, true).unwrap();
        assert!(
            played.contains(&data.join("mods/smart-target")),
            "{played:?}"
        );
    }

    #[test]
    fn our_own_layers_do_not_count_as_files_of_the_player() {
        let (f, ours) = with_our_layers();
        assert!(!is_only_copy(&f.data, "zombies"), "the pack is still there");
        assert_eq!(repair(&f.data, "zombies"), Ok(RepairReport::default()));
        assert!(damaged(&f.data, "zombies").is_empty());
        // The pack again: the mod is there, under its own name and under another one.
        for name in ["zombies", "mine"] {
            if name == "mine" {
                rename(&f.data, "zombies", name).unwrap();
            }
            let r = import(&f, &not_asked).unwrap();
            assert!(r.profiles.is_empty() && r.layers.is_empty(), "{r:?}");
        }
        assert_eq!(our_files(&f.data), ours);
    }

    // ---- a newer pack

    #[test]
    fn keep_both_makes_a_second_profile() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/campaigns/me.cmp", "mine");
        newer_zombies(&f);
        let plan = plan_import(&f.pack, &f.game, None).unwrap();
        assert_eq!(
            newer_in(&f.data, &plan).unwrap(),
            ["zombies"],
            "merc is the same"
        );
        let r = import(&f, &|_| Newer::KeepBoth).unwrap();
        assert_eq!(
            (r.profiles, r.layers),
            (
                vec!["zombies (pack)".to_string()],
                vec!["zombies (pack)".to_string()]
            )
        );
        assert_eq!(
            (r.kept_profiles, r.kept),
            (vec!["merc".to_string()], vec!["ce-base".to_string()])
        );
        assert_eq!(
            ModProfile::load(&f.data, "zombies").unwrap().layers,
            ["ce-base", "zombies"]
        );
        assert_eq!(
            ModProfile::load(&f.data, "zombies (pack)").unwrap().layers,
            ["ce-base", "zombies (pack)"]
        );
        assert_eq!(
            fs::read(f.data.join(ZOMBIES_U)).unwrap(),
            package(2, 5, 412, 300)
        );
        let new = f
            .data
            .join("mods/zombies (pack)/Mods/Zombies/System/Zombies.u");
        assert_eq!(fs::read(new).unwrap(), package(3, 5, 412, 300));
        assert!(
            !f.data
                .join("overlays/zombies (pack)/Save/campaigns")
                .exists()
        );
        // Again: the pack's copy is there already, under its other name.
        let r = import(&f, &not_asked).unwrap();
        assert!(r.layers.is_empty() && r.profiles.is_empty(), "{r:?}");
    }

    #[test]
    fn replace_keeps_plans_and_binds_and_the_old_one_can_be_restored() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        rename(&f.data, "zombies", "Zombies").unwrap();
        put(&f.data, "overlays/Zombies/Save/Plan/Peaks/a.pln", "plan");
        put(&f.data, "overlays/Zombies/Save/Profiles/user.ini", "binds");
        put(&f.data, "overlays/Zombies/Save/campaigns/me.cmp", "saves");
        let old = tree(&f.data.join("overlays/Zombies"));
        newer_zombies(&f);
        let r = import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(
            (r.profiles, r.kept_profiles),
            (vec!["Zombies".to_string()], vec!["merc".to_string()])
        );
        let p = ModProfile::load(&f.data, "Zombies").unwrap();
        let new = f
            .data
            .join("mods")
            .join(&p.layers[1])
            .join("Mods/Zombies/System/Zombies.u");
        assert_eq!(fs::read(new).unwrap(), package(3, 5, 412, 300));
        assert_eq!(
            read(f.data.join("overlays/Zombies/Save/Plan/Peaks/a.pln")),
            "plan"
        );
        assert_eq!(
            read(f.data.join("overlays/Zombies/Save/Profiles/user.ini")),
            "binds"
        );
        assert!(!f.data.join("overlays/Zombies/Save/campaigns").exists());
        assert_eq!(fs::read_dir(f.data.join("overlays")).unwrap().count(), 1);
        let gone = removed(&f.data);
        assert_eq!(
            (gone.len(), gone[0].name.as_str(), gone[0].days_left),
            (1, "Zombies", 30)
        );
        assert_eq!(restore(&f.data, &gone[0]).unwrap(), "Zombies (restored)");
        assert_eq!(tree(&f.data.join("overlays/Zombies (restored)")), old);
        assert_eq!(
            fs::read(f.data.join(ZOMBIES_U)).unwrap(),
            package(2, 5, 412, 300)
        );
    }

    #[test]
    fn new_profiles_get_the_packs_key_binds_and_a_replaced_one_keeps_its_own() {
        let f = packs();
        let ini = |name: &str| {
            let file = format!("overlays/{name}/Save/Profiles/user.ini");
            fs::read_to_string(f.data.join(file)).unwrap()
        };
        put(&f.pack, "Save/Profiles/user.ini", "the pack's");
        import(&f, &not_asked).unwrap();
        assert_eq!(
            (&*ini("zombies"), &*ini("merc")),
            ("the pack's", "the pack's")
        );
        put(&f.data, "overlays/zombies/Save/Profiles/user.ini", "mine");
        put(&f.pack, "Save/Profiles/user.ini", "newer");
        newer_zombies(&f);
        import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(ini("zombies"), "mine");
    }

    #[test]
    fn skip_leaves_the_profile_and_copies_nothing() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        newer_zombies(&f);
        let before = tree(&f.data);
        let r = import(&f, &|_| Newer::Skip).unwrap();
        assert_eq!(r.kept_profiles.len(), 2);
        assert_eq!((r.profiles.len(), r.bytes_copied), (0, 0));
        assert_eq!(tree(&f.data), before);
    }

    #[test]
    fn a_failed_import_leaves_the_old_profile_whole() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
        newer_zombies(&f);
        put(&f.pack, "System/New.int", "longer text");
        let before = tree(&f.data);
        for answer in [Newer::Replace, Newer::KeepBoth] {
            let mut plan = plan_import(&f.pack, &f.game, None).unwrap();
            // The base layer is copied, then this one fails: a file is in a folder's place.
            let zombies = plan
                .layers
                .iter_mut()
                .find(|l| l.name == "zombies")
                .unwrap();
            zombies.files.last_mut().unwrap().rel = "Mods/Zombies.mod/Zombies.u".into();
            assert!(import_choosing(plan, &f.data, &|_| answer).is_err());
            assert_eq!(tree(&f.data), before, "{answer:?}");
        }
    }

    #[test]
    fn a_replace_that_fails_after_the_copy_puts_the_old_profile_back() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
        newer_zombies(&f);
        let before = tree(&f.data);
        let file = f.data.join("mod-profiles/zombies.json");
        stuck(&f.data.join("mod-profiles"), &file, || {
            assert!(import(&f, &|_| Newer::Replace).is_err())
        });
        assert_eq!(tree(&f.data), before);
    }

    #[test]
    fn a_replace_that_cannot_write_the_new_profile_puts_the_old_one_back() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
        newer_zombies(&f);
        let before = tree(&f.data);
        let mut plan = plan_import(&f.pack, &f.game, None).unwrap();
        let p = plan
            .profiles
            .iter_mut()
            .find(|p| p.name == "zombies")
            .unwrap();
        p.layers.push("no/layer".into());
        assert!(import_choosing(plan, &f.data, &|_| Newer::Replace).is_err());
        assert_eq!(tree(&f.data), before);
    }

    #[test]
    fn importing_the_same_pack_from_a_new_place_makes_repair_work_again() {
        let mut f = packs();
        import(&f, &not_asked).unwrap();
        let moved = f.pack.with_file_name("moved");
        fs::rename(&f.pack, &moved).unwrap();
        fs::remove_file(f.data.join(ZOMBIES_U)).unwrap();
        assert_eq!(repair(&f.data, "zombies"), Err(RepairError::SourceGone));
        f.pack = moved;
        assert_eq!(import(&f, &not_asked).unwrap().bytes_copied, 0);
        assert_eq!(
            repair(&f.data, "zombies").unwrap().copied,
            [f.data.join(ZOMBIES_U)]
        );
    }

    #[test]
    fn a_renamed_profile_and_a_new_pack_do_not_share_a_changed_layer() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        rename(&f.data, "zombies", "My zombies").unwrap();
        newer_zombies(&f);
        let r = import(&f, &not_asked).unwrap();
        assert_eq!(r.profiles, ["zombies"]);
        assert_eq!(
            ModProfile::load(&f.data, "zombies").unwrap().layers,
            ["ce-base", "zombies (pack)"]
        );
        assert_eq!(
            fs::read(f.data.join(ZOMBIES_U)).unwrap(),
            package(2, 5, 412, 300)
        );
    }
}
