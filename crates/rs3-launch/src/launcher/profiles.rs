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
//! **What is deleted** is only what the launcher made itself: see [`super::staging`].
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
use super::staging::{self, Staging, take_back};
use crate::builtin_layers::is_built_in;
use crate::modimport::{
    ImportPlan, ImportReport, NotMade, PlannedLayer, copy_layer, copy_save, layer_dir,
};
use crate::modprofile::{ModProfile, valid_name};
use crate::names;
use crate::setup::copy::{
    CopyReport, FileId, GoOn, Links, Meter, Progress, check_copy, child_ci, copy_missing_while, in_file,
    new_part, same_bytes, write_whole,
};
use crate::setup::run::{
    Amount, STEAM_PREFIX, SetupError, guard_place, layers_named, missing_from,
};
use crate::setup::state::{SetupState, strip_verbatim};

const HOLDING: &str = "removed-profiles";
/// What the entry of a removed profile holds: [`Entry`], the profile file and the overlay. The
/// layers are under `mods/`, as in the data folder.
const ENTRY: &str = "entry.json";
const PROFILE: &str = "profile.json";
const OVERLAY: &str = "overlay";
const RENAMING: &str = ".renaming.json";
/// The renames that end a [`Refresh`].
const REFRESHING: &str = ".refreshing.json";
/// Where a refresh keeps its files until then: the new ones under [`NEW`], and those that nobody
/// needs after it under [`OLD`], both as in the data folder.
const REFRESH: &str = ".refreshing";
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
    /// See [`ModProfile::title`].
    pub title: Option<String>,
    pub when: SystemTime,
    /// Days until it is deleted.
    pub days_left: u32,
    pub bytes: u64,
    pub saves: Saves,
    /// Its folder's name in the holding folder.
    id: String,
}

/// What of the player's is in a profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saves {
    pub plans: usize,
    pub campaigns: usize,
    pub key_binds: bool,
    /// The files that are none of these: settings, screenshots and what else was written.
    pub other: usize,
}

/// The names to show for the removed profiles in their list.
pub fn shown_removed(all: &[Removed]) -> Vec<String> {
    let all = all.iter().map(|r| (r.name.as_str(), r.title.as_deref()));
    names::shown_in_list(&all.collect::<Vec<_>>())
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

/// What the player said about a mod that a pack has another copy of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub newer: Newer,
    /// With [`Newer::KeepBoth`]: the name of the second profile that the player was shown
    /// ([`PackMod::beside`]). When another profile has it by then, the mod is not imported.
    pub name: Option<String>,
}

impl From<Newer> for Answer {
    fn from(newer: Newer) -> Self {
        Self { newer, name: None }
    }
}

// ---- Changing one thing at a time

/// Takes the game lock and finishes what an earlier change left undone when it was cut short.
/// Refused when it would change files in a game folder.
pub(crate) fn begin(data: &Path) -> Result<GameLock, String> {
    guard_place(data)?;
    let lock = GameLock::take(data)
        .map_err(|e| format!("{}: {e}", data.display()))?
        .ok_or(
            "The game is running, or its files are being changed. Try again when that is done.",
        )?;
    finish_interrupted(data)?;
    for dir in leftovers(data) {
        let _ = staging::delete(&dir);
    }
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
        // All of it can be done, and only the note of it stay.
        && finish_rename(data, &r).is_err()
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
}

/// The folders of ours that a run which was cut short left behind. Under the game lock, and with no
/// [`REFRESHING`] any more, only a profile that the player made with one of them needs it: that one
/// stays. All in `mods` and `overlays` stay when a profile cannot be read.
fn leftovers(data: &Path) -> Vec<PathBuf> {
    let [mods, overlays] = LEFT_IN.map(|dir| staging::left_in(&data.join(dir)));
    let mut out = holding(data).map_or_else(|_| Vec::new(), |dir| staging::left_in(&dir));
    if mods.is_empty() && overlays.is_empty() {
        return out;
    }
    match layers_named_anywhere(data) {
        Ok(layers) => {
            let profiles = ModProfile::list(data);
            out.extend(mods.into_iter().filter(|d| !is_used(d, &layers)));
            out.extend(overlays.into_iter().filter(|d| !is_used(d, &profiles)));
        }
        Err(file) => super::log::say(format_args!(
            "[launcher] what an earlier run left in {} stays, because this file cannot be read: {}",
            LEFT_IN.join(" and "),
            file.display()
        )),
    }
    out
}

/// Where a run that was cut short leaves folders, beside [`HOLDING`].
const LEFT_IN: [&str; 2] = ["mods", "overlays"];

/// One of these names, of folders beside `dir`, is `dir` or a link that leads to it or into it.
fn is_used(dir: &Path, names: &[String]) -> bool {
    let (beside, real) = (dir.parent().unwrap_or(dir), canonical(dir));
    names.iter().any(|n| {
        let leads_to = layer_dir(beside, n).and_then(|p| canonical(&p));
        same_name(n, &file_name(dir))
            || leads_to
                .zip(real.as_ref())
                .is_some_and(|(p, real)| p.starts_with(real))
    })
}

/// The layers of all profiles, the removed ones too. An error is the file that cannot be read: its
/// profile may have any layer.
fn layers_named_anywhere(data: &Path) -> Result<Vec<String>, PathBuf> {
    let mut out = layers_in_use(data, "")?;
    let holding = data.join(HOLDING);
    let entries = folders(&holding).into_iter().filter(|_| real_dir(&holding));
    for dir in entries.filter(|d| real_dir(d) && !file_name(d).starts_with('.')) {
        match read_entry(&dir) {
            Some(e) => out.extend(e.layers.into_iter().map(|l| l.name)),
            None if exists(&dir.join(ENTRY)) || exists(&dir.join(PROFILE)) => {
                return Err(dir.join(ENTRY));
            }
            None => {}
        }
    }
    Ok(out)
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

/// Names are the same when a system would take one for the other: many ignore case, and Windows
/// also the dots and spaces at the end.
pub(crate) fn same_name(a: &str, b: &str) -> bool {
    let read = |n: &str| n.trim_end_matches(['.', ' ']).to_lowercase();
    read(a) == read(b)
}

/// Whether every system can hold a profile file and folder of this name; else why not.
pub fn check_name(name: &str) -> Result<(), String> {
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
    name.to_lowercase() == "vanilla"
}

/// Whether a new profile can have this name, for a caller that holds the game lock: every system
/// can hold it, and no other profile has it.
pub(crate) fn check_new_name(data: &Path, name: &str) -> Result<(), String> {
    check_name(name)?;
    match ModProfile::list(data).iter().find(|n| same_name(n, name)) {
        Some(n) => Err(format!("The profile {n} has this name already.")),
        None => Ok(()),
    }
}

/// An error when the saves of the profile `name` are in the folder of another one: Windows reads
/// `Name.` and `Name` as one folder, and earlier versions made both profiles.
fn check_own_saves(data: &Path, name: &str) -> Result<(), String> {
    let folder = |name: &str| canonical(&data.join(overlay_folder(name)));
    let Some(real) = folder(name).filter(|r| file_name(r).to_lowercase() != name.to_lowercase())
    else {
        return Ok(());
    };
    let mut others = ModProfile::list(data).into_iter();
    match others.find(|n| n != name && same_name(n, name) && folder(n).as_ref() == Some(&real)) {
        Some(other) => Err(format!(
            "The saves of \"{name}\" are in the folder of the profile \"{other}\", because Windows \
             reads both names as one. Rename \"{other}\" first."
        )),
        None => Ok(()),
    }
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

/// The second profile of a mod cannot have the name: a profile has it, or a mod of the pack.
fn beside_taken(data: &Path, planned: &[String], name: &str) -> bool {
    profile_taken(data, name) || planned.iter().any(|p| same_name(p, name))
}

/// The name of a second profile beside `old`, for the look at a pack and for its import.
fn name_beside(data: &Path, planned: &[String], old: &str) -> String {
    tagged_name(old, "pack", &|n| beside_taken(data, planned, n))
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
pub(crate) fn open_profile(data: &Path, name: &str) -> Result<ModProfile, String> {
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
    let _ = SetupState::update(data, |s| change(&mut s.save_sources));
}

/// Turns the original HUD of a mod profile on or off, for its next start.
pub fn set_original_hud(data: &Path, name: &str, on: bool) -> Result<(), String> {
    let _lock = begin(data)?;
    if is_vanilla(name) {
        return Err("Vanilla always has the original HUD.".into());
    }
    let mut p = open_profile(data, name)?;
    if p.original_hud == on {
        return Ok(());
    }
    p.original_hud = on;
    p.save(data).map_err(|e| format!("{name}: {e}"))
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
    let mut p = open_profile(data, from).map_err(RenameError::Io)?;
    if from == to {
        // The player wants to see it, whatever was shown.
        if p.title.as_deref() != Some(to) {
            p.title = Some(to.into());
            p.save(data)
                .map_err(|e| RenameError::Io(format!("{from}: {e}")))?;
        }
        return Ok(());
    }
    check_own_saves(data, from).map_err(RenameError::Io)?;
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
        p.title = Some(r.to.clone());
        p.save(data).map_err(|e| {
            move_back(data, &moves);
            format!("{}: {e}", file.display())
        })
    });
    if done.is_ok() {
        // As with `change_save_sources`, a state that cannot be written is no great loss.
        let _ = SetupState::update(data, |s| {
            if let Some(from) = s.save_sources.remove(&r.from) {
                s.save_sources.insert(r.to.clone(), from);
            }
            if s.last_profile.as_ref() == Some(&r.from) {
                s.last_profile = Some(r.to.clone());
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

/// The layers profiles other than `except` use. An error is the profile file that cannot be read (it
/// may use any layer), or their folder.
fn layers_in_use(data: &Path, except: &str) -> Result<Vec<String>, PathBuf> {
    let mut out = Vec::new();
    let all = data.join("mod-profiles");
    if let Err(e) = std::fs::read_dir(&all)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(all);
    }
    for name in ModProfile::list(data).iter().filter(|n| *n != except) {
        match ModProfile::load(data, name) {
            Ok(p) => out.extend(p.layers),
            Err(_) => {
                out.extend(layers_named(data, name).ok_or_else(|| data.join(profile_file(name)))?)
            }
        }
    }
    Ok(out)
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
    check_own_saves(data, name)?;
    let mut left_out = Vec::new();
    if keep_plans {
        let vanilla = ModProfile::vanilla().overlay_dir(data);
        let overlay = p.overlay_dir(data);
        left_out = copy_save_folder(data, &overlay, &vanilla, "Plan", &mut || Ok(()))?;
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
    go_on: &mut GoOn<'_>,
) -> Result<Vec<String>, String> {
    let folder = |overlay: &Path| {
        let save = child_ci(overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
        child_ci(&save, part).unwrap_or_else(|| save.join(part))
    };
    let (from, to) = (folder(from), folder(to));
    let report = copy_missing_while(&from, &to, data, Links::Leave, go_on)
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
    check_own_saves(data, name)?;
    let holding = holding(data)?;
    let when = seconds(now);
    std::fs::create_dir_all(&holding).map_err(|e| format!("{}: {e}", holding.display()))?;
    let dir = (1..)
        .map(|n| holding.join(format!("{when}-{n}")))
        .find(|d| !exists(d))
        .expect("the numbers do not run out");
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let mods = data.join("mods");
    let inside = dir.strip_prefix(data).unwrap_or(&dir);
    let in_use = layers_in_use(data, name).ok();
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
            bytes: amount_in(&dir).bytes,
            saves: saves_to_delete(&dir.join(OVERLAY)),
            id: file_name(&dir),
            title: read_profile(&dir.join(PROFILE)).ok().and_then(|p| p.title),
            name: e.name,
        })
        .collect();
    out.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.id.cmp(&a.id)));
    out
}

/// What of the player's is in an overlay. A folder of saves that is a link counts too: the game
/// uses it.
pub fn saves_in(overlay: &Path) -> Saves {
    saves(overlay, true)
}

/// The same without what a link leads to: that stays when the overlay is deleted.
fn saves_to_delete(overlay: &Path) -> Saves {
    saves(overlay, false)
}

fn saves(overlay: &Path, links: bool) -> Saves {
    fn count(dir: &Path, end: &str) -> usize {
        let items = std::fs::read_dir(dir).into_iter().flatten().flatten();
        items
            .map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => count(&e.path(), end),
                Ok(t) if t.is_file() => {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    usize::from(name.ends_with(end))
                }
                _ => 0,
            })
            .sum()
    }
    let own = |p: &PathBuf| links || !p.is_symlink();
    let save = child_ci(overlay, "Save").filter(own);
    let part = |name: &str| save.as_ref().and_then(|s| child_ci(s, name)).filter(own);
    let plans = part("Plan").map_or(0, |d| count(&d, ".pln"));
    let campaigns = part("campaigns").map_or(0, |d| count(&d, ".cmp"));
    let binds = part("Profiles").and_then(|d| child_ci(&d, "user.ini"));
    let binds = binds.filter(own);
    let key_binds = binds.is_some_and(|f| f.is_file());
    let known = plans + campaigns + usize::from(key_binds);
    Saves {
        plans,
        campaigns,
        key_binds,
        other: amount_in(overlay).files.saturating_sub(known),
    }
}

/// How many days ago it was removed; 0 when that time cannot be right.
fn days_since(e: &Entry, now: SystemTime) -> u64 {
    if e.when < FIRST_REMOVAL {
        return 0;
    }
    seconds(now).saturating_sub(e.when) / DAY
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

/// The name of a profile that is restored: its own, or `Name (restored)`. An earlier version could
/// give it one that not every system can hold, and some of those stay bad with more behind them.
fn restored_name(data: &Path, name: &str) -> String {
    let taken = |n: &str| profile_taken(data, n) || check_name(n).is_err();
    if !taken(name) {
        return name.into();
    }
    let bases = [name.to_string(), format!("Restored {name}")];
    let longest = |b: &String| format!("{b} (restored 9999)");
    match bases.iter().find(|b| check_name(&longest(b)).is_ok()) {
        Some(base) => free_name(base, "restored", &taken),
        None => free_name("Restored profile", "restored", &taken),
    }
}

/// Picks the names and writes them and the renames down.
fn start_restore(data: &Path, dir: &Path, mut entry: Entry) -> Result<(String, Entry), String> {
    let file = dir.join(PROFILE);
    let was = Box::new(read_profile(&file)?);
    let mods = data.join("mods");
    let others = entries(data);
    let name = restored_name(data, &entry.name);
    let mut new = was.clone();
    new.name = name.clone();
    new.title = names::copied(was.title.as_deref(), &was.name, &name);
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

/// The folders that a purge has still to delete. Nothing else may change the profiles until then.
pub struct Purge {
    data: PathBuf,
    dirs: Vec<PathBuf>,
    _lock: GameLock,
}

impl Purge {
    /// Deletes them, which can take long. What fails is logged and tried again by the next purge.
    pub fn finish(self) {
        for dir in &self.dirs {
            // Without its name: that is the player's.
            match staging::delete(dir) {
                Ok(()) => {
                    super::log::note("[launcher] a folder that is not needed any more is deleted")
                }
                Err(e) => super::log::say(format_args!(
                    "[launcher] a folder that is not needed any more is still there: {}",
                    e.kind()
                )),
            }
        }
        let _ = std::fs::remove_dir(self.data.join(HOLDING));
    }
}

/// Deletes the profiles removed 30 days ago or earlier and the folders of ours that a run which was
/// killed left. It does nothing while the game runs. The removed profiles stay when a profile cannot
/// be read: what that one needs is not known ([`blocked_by`]).
pub fn purge_old(data: &Path, now: SystemTime) {
    if let Some(purge) = start_purge(data, now) {
        purge.finish();
    }
}

/// The quick part of [`purge_old`]: after it the profiles are as they will be. Returns what is left
/// to delete, if anything is.
///
/// A wrong clock must not delete anything, so the first purge that sees a removed profile that is
/// 30 days old only notes the time, and one a day or more later deletes it if it is still that old.
pub fn start_purge(data: &Path, now: SystemTime) -> Option<Purge> {
    let nothing = !real_dir(&data.join(HOLDING))
        && ![RENAMING, REFRESHING].iter().any(|f| exists(&data.join(f)))
        && LEFT_IN
            .iter()
            .all(|dir| staging::left_in(&data.join(dir)).is_empty());
    if nothing {
        return None;
    }
    if let Err(why) = guard_place(data) {
        super::log::say(format_args!("[launcher] nothing is cleaned up. {why}"));
        return None;
    }
    let lock = GameLock::take(data).ok()??;
    settle(data);
    if is_half_refreshed(data) {
        return None;
    }
    let blocked = blocked_by(data, now);
    if let Some(file) = &blocked {
        super::log::say(format_args!(
            "[launcher] a profile removed more than {KEEP_DAYS} days ago stays, because this file \
             cannot be read: {}",
            file.display()
        ));
    }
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
                Some(_) if is_due(&e, now) && blocked.is_some() => {}
                Some(_) if is_due(&e, now) => {
                    match put_out(data, &dir) {
                        Ok(mut gone) => gone.keep(),
                        Err(why) => super::log::say(format_args!(
                            "[launcher] a profile removed long ago is still there: {why}"
                        )),
                    }
                    continue;
                }
                Some(_) => {}
            }
        }
        if (e.when, e.old_since) != before
            && let Err(why) = write_json(&dir.join(ENTRY), &e)
        {
            super::log::say(format_args!("[launcher] {}: {why}", dir.join(ENTRY).display()));
        }
    }
    let dirs = leftovers(data);
    (!dirs.is_empty()).then(|| Purge {
        data: data.into(),
        dirs,
        _lock: lock,
    })
}

/// The file that cannot be read, when a profile removed more than 30 days ago stays because of it.
pub fn blocked_by(data: &Path, now: SystemTime) -> Option<PathBuf> {
    let due = entries(data).iter().any(|(_, e)| is_due(e, now));
    due.then(|| layers_named_anywhere(data).err()).flatten()
}

/// A purge may delete it: it is old, and a purge saw that a day ago or earlier.
fn is_due(e: &Entry, now: SystemTime) -> bool {
    let today = seconds(now);
    let seen = |s: u64| s <= today && today - s >= DAY;
    matches!(e.step, Step::Removed)
        && days_since(e, now) >= KEEP_DAYS
        && e.old_since.is_some_and(seen)
}

/// The finished layers in `mods/` that no profile uses, also no removed one, by name. An import that
/// was killed leaves them, and the next one of that pack uses them; or somebody made them by hand. None
/// when that cannot be told, because a profile cannot be read.
pub fn unused_layers(data: &Path) -> Vec<(String, Amount)> {
    let Ok(mut used) = layers_in_use(data, "") else {
        return Vec::new();
    };
    used.extend(
        entries(data)
            .into_iter()
            .flat_map(|(_, e)| e.layers)
            .map(|l| l.name),
    );
    let mut out: Vec<_> = folders(&data.join("mods"))
        .into_iter()
        .map(|d| (file_name(&d), d))
        .filter(|(n, _)| !n.starts_with('.') && !is_built_in(n))
        .filter(|(n, _)| !used.iter().any(|u| same_name(u, n)))
        .map(|(n, d)| (n, amount_in(&d)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn delete_entry(data: &Path, dir: &Path) -> Result<(), String> {
    let gone = put_out(data, dir)?;
    let at = gone.path().to_path_buf();
    gone.delete()
        .map_err(|e| format!("deleting {}: {e}", at.display()))?;
    let _ = std::fs::remove_dir(data.join(HOLDING));
    Ok(())
}

/// Takes an entry out of the list. Returns its folder, which is still to be deleted.
fn put_out(data: &Path, dir: &Path) -> Result<Staging, String> {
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
    // Out of the list in one step.
    Staging::retire(dir).map_err(|e| format!("moving {}: {e}", dir.display()))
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
    let mut layers = p.layers.iter().rev();
    layers.find_map(|l| origin_of(data, game.as_deref(), l))
}

/// Where a layer came from. `game` is the game's own folder.
fn origin_of(data: &Path, game: Option<&Path>, layer: &str) -> Option<Origin> {
    let record = SourceRecord::read(&data.join("mods"), layer)?;
    let folder = PathBuf::from(record.source?);
    let nanos: u64 = record.made.split('-').next()?.parse().ok()?;
    Some(Origin {
        is_game: game.is_some_and(|g| g == folder || canonical(g).is_some_and(|g| g == folder)),
        folder,
        when: UNIX_EPOCH + Duration::from_nanos(nanos),
    })
}

/// A layer of a profile, for the player to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub layer: String,
    /// Where it was copied from, when that is known.
    pub from: Option<Origin>,
    /// What is in its folder now.
    pub amount: Amount,
    /// It stays when the profile is removed: another one uses it, or may.
    pub shared: bool,
}

/// The layers of a profile, the lowest first, without our own.
pub fn parts(data: &Path, p: &ModProfile) -> Vec<Part> {
    let mods = data.join("mods");
    let game = SetupState::load(data).map(|s| s.game_dir);
    let layers = p.layers.iter().filter(|l| !is_built_in(l));
    let in_use = layers_in_use(data, &p.name).ok();
    let shared = |l: &str| {
        let used = in_use.as_ref();
        used.is_none_or(|u| u.iter().any(|n| same_name(n, l)))
    };
    layers
        .map(|l| Part {
            layer: l.clone(),
            from: origin_of(data, game.as_deref(), l),
            amount: layer_dir(&mods, l).map_or(Amount::default(), |d| amount_in(&d)),
            shared: shared(l),
        })
        .collect()
}

/// The files under `dir`. Links are not followed.
pub fn amount_in(dir: &Path) -> Amount {
    let mut out = Amount::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        match path.symlink_metadata() {
            Ok(m) if m.is_dir() => out += amount_in(&path),
            Ok(m) => out += Amount { files: 1, bytes: m.len() },
            Err(_) => {}
        }
    }
    out
}

/// The mod files of the profile that are missing or are not as they were copied, as far as their
/// size and GUID tell. [`repair`] also compares the bytes, which takes too long for a page. Paths in
/// their layer, with `/`. An error when a file cannot be read: it may be as good as ever.
pub fn damaged(data: &Path, name: &str) -> std::io::Result<Vec<String>> {
    let mods = data.join("mods");
    let mut out = Vec::new();
    let Ok(p) = open_profile(data, name) else {
        return Ok(out);
    };
    for l in &p.layers {
        let Some(record) = SourceRecord::read(&mods, l) else {
            continue;
        };
        let dir = layer_dir(&mods, l).unwrap_or_else(|| mods.join(l));
        for f in record.files {
            if !holds_file(&dir, &f)? {
                out.push(f.path);
            }
        }
    }
    Ok(out)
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
    pub(crate) fn of(layer: &PlannedLayer, meter: &mut Meter<'_>) -> Result<Self, String> {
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
            meter.tell().map_err(|e| e.to_string())?;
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
        let mut record: Self = read_json(&Self::path(mods, name))?;
        record
            .files
            .retain(|f| !staging::has_mark(Path::new(&f.path)));
        Some(record)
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
    pub(crate) fn holds(&self, layer: &Path) -> std::io::Result<bool> {
        for f in &self.files {
            if !holds_file(layer, f)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Compares the plan's layer, whose record this is, with the layer `name` that is there: the
    /// record of that one and its files. The bytes of files that are no packages are compared too,
    /// as only packages have a number that tells two versions of one size apart.
    fn compare(
        &self,
        planned: &PlannedLayer,
        mods: &Path,
        name: &str,
        meter: &mut Meter<'_>,
    ) -> Result<Same, String> {
        let record = Self::read(mods, name);
        if record
            .as_ref()
            .is_some_and(|r| r.by_path() != self.by_path())
        {
            return Ok(Same::No);
        }
        let dir = layer_dir(mods, name);
        let text = |e: std::io::Error| e.to_string();
        if record.is_none() {
            let holds = |d: &PathBuf| self.holds(d).map_err(text);
            if self.files.is_empty() || !dir.as_ref().map_or(Ok(false), holds)? {
                return Ok(Same::No);
            }
        }
        let Some(dir) = dir else {
            return Ok(Same::ButMissing);
        };
        let mut all = Same::Yes;
        let mut to_read = Vec::new();
        for (f, source) in self.files.iter().zip(&planned.files) {
            // Through links: the player may have moved large files to another drive.
            let at = f.path.split('/').fold(dir.clone(), |at, name| {
                child_ci(&at, name).unwrap_or_else(|| at.join(name))
            });
            let read = std::fs::metadata(&at).and_then(|m| {
                let id = m.is_file().then(|| FileId::read(&at));
                id.transpose()
            });
            match read {
                Ok(Some(id)) if id == f.id => {
                    if id.guid.is_none() {
                        to_read.push((&source.src, at));
                    }
                }
                Ok(_) => return Ok(Same::No),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => all = Same::ButMissing,
                Err(e) if is_absent(&e) => return Ok(Same::No),
                Err(e) => return Err(text(in_file(&at, e))),
            }
        }
        for (source, at) in to_read {
            if !same_bytes(source, &at, &mut || meter.tell()).map_err(text)? {
                return Ok(Same::No);
            }
        }
        Ok(all)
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

/// Whether a layer that is there has the files of a planned one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Same {
    Yes,
    /// Those that are there: a [`repair`] brings the others back.
    ButMissing,
    No,
}

/// The file is in the folder `layer` as it was recorded.
fn holds_file(layer: &Path, f: &SourceFile) -> std::io::Result<bool> {
    find_in(layer, &f.path).map_or(Ok(false), |p| is_as_recorded(&p, &f.id))
}

/// A file (not a link) of this size and GUID. An error, with the path, when it cannot be read.
fn is_as_recorded(p: &Path, id: &FileId) -> std::io::Result<bool> {
    let read = p
        .symlink_metadata()
        .and_then(|m| Ok(m.is_file() && FileId::read(p)? == *id));
    match read {
        Err(e) if is_absent(&e) => Ok(false),
        read => read.map_err(|e| in_file(p, e)),
    }
}

/// The error says that there is no such file.
fn is_absent(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory)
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
    // Two files of our own, whatever is there.
    let own = |end| new_part(dir, dst.file_name().unwrap_or_default(), end).map(|(p, _)| p).map_err(|e| io(dst, e));
    let part = own("repairing")?;
    let whole = own("repaired").inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    let clean = || {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&whole);
    };
    let mut put = || {
        meter.copy(src, &part).map_err(|e| io(src, e))?;
        check_copy(&part, id).map_err(|e| io(dst, e))?;
        // While a program has the folder for itself, the old file could leave it, but neither of
        // the two get in.
        std::fs::rename(&part, &whole).map_err(|e| io(dst, e))?;
        let kept = free_file(kept, &exists);
        let moved = move_one(dst, &kept)?;
        std::fs::rename(&whole, dst).map_err(|e| {
            let _ = move_one(&kept, dst);
            io(dst, e)
        })?;
        Ok(moved.then_some(kept))
    };
    put().inspect_err(|_| clean())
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
/// moves to `<data>/kept/<layer>/`; other files in the layers are left alone. A file that is no
/// package counts as damaged when its bytes are not the source's. Nothing is changed when a file
/// cannot be read, here or there: that says nothing about what is in it.
pub fn repair(data: &Path, name: &str) -> Result<RepairReport, RepairError> {
    let _lock = begin(data).map_err(RepairError::Io)?;
    let p = open_profile(data, name).map_err(RepairError::Io)?;
    let mods = data.join("mods");
    let unread = |e: std::io::Error| RepairError::Io(e.to_string());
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
            let looks_right = is_as_recorded(&dst, &f.id).map_err(unread)?;
            if looks_right && f.id.guid.is_some() {
                continue;
            }
            let mut src = source.and_then(|s| find_in(s, f.from.as_ref().unwrap_or(&f.path)).ok());
            if let Some(at) = &src
                && !is_as_recorded(at, &f.id).map_err(unread)?
            {
                src = None;
            }
            // Without the source there is nothing to compare it with.
            if looks_right
                && src
                    .as_ref()
                    .map_or(Ok(true), |src| same_bytes(src, &dst, &mut || Ok(())))
                    .map_err(unread)?
            {
                continue;
            }
            let src = src.ok_or(RepairError::SourceGone)?;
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
    place: Staging,
    swaps: Vec<Swap>,
    /// How much was copied.
    pub(crate) bytes: u64,
}

impl<'a> Refresh<'a> {
    /// The caller holds the game lock.
    pub(crate) fn new(data: &'a Path, meter: &mut Meter<'_>) -> Result<Self, String> {
        // Another one's renames are still to do.
        if exists(&data.join(REFRESHING)) {
            return Err(HALF_REFRESHED.into());
        }
        let mods = data.join("mods");
        let place = Staging::make(&mods, REFRESH)
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("{}: {e}", mods.display()))?;
        Ok(Self {
            data,
            place,
            swaps: Vec::new(),
            bytes: 0,
        })
    }

    /// The place for the new file of `to`.
    fn new_file(&self, to: &Path) -> PathBuf {
        self.place.path().join(NEW).join(to)
    }

    /// The path of something in the data folder, relative to it.
    fn inside(&self, p: &Path) -> Result<PathBuf, String> {
        p.strip_prefix(self.data)
            .map(Path::to_path_buf)
            .map_err(|e| format!("{}: {e}", p.display()))
    }

    /// A file that is written again as a whole: nobody needs the old one after this.
    fn replace(&mut self, to: PathBuf) -> Result<(), String> {
        let place = self.inside(self.place.path())?;
        self.swaps.push(Swap {
            new: place.join(NEW).join(&to),
            old: place.join(OLD).join(&to),
            to,
        });
        Ok(())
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
        let record = SourceRecord::of(layer, meter)?;
        let mut taken = HashSet::new();
        for (f, known) in layer.files.iter().zip(&record.files) {
            let to = find_in(&dir, &known.path)?;
            let there = to.symlink_metadata().is_ok_and(|m| m.is_file());
            let same = there
                && same_bytes(&f.src, &to, &mut || meter.tell()).map_err(|e| e.to_string())?;
            if same {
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
        self.replace(to)
    }

    /// The profile's file becomes this one.
    pub(crate) fn profile(&mut self, p: &ModProfile, meter: &mut Meter<'_>) -> Result<(), String> {
        p.save(&self.place.path().join(NEW))
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("profile {}: {e}", p.name))?;
        self.replace(profile_file(&p.name))
    }

    /// Puts all of it in its place. On an error everything is as it was, or the next start finishes
    /// it.
    pub(crate) fn finish(mut self, meter: &mut Meter<'_>) -> Result<(), String> {
        let swaps = std::mem::take(&mut self.swaps);
        let journal = self.data.join(REFRESHING);
        // The last time that a stop is heard.
        meter.tell().map_err(|e| e.to_string())?;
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
        if exists(&self.data.join(REFRESHING)) {
            self.place.keep();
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
    /// What was compared: a layer of the plan with one that is there. That can take long.
    compared: HashMap<(String, String), Same>,
}

enum Have {
    /// No profile has the name or these mod files.
    Nothing,
    /// The mod is there already, in this profile.
    Same(ModProfile),
    /// The profile of this name has other mod files.
    Other(ModProfile),
    /// The same, but the profile `beside` it has the pack's: the player kept both.
    Both { old: ModProfile, beside: ModProfile },
    /// The profile of this name cannot be read; it stays as it is.
    Unreadable,
}

impl Found {
    fn compare(
        &mut self,
        mods: &Path,
        planned: &PlannedLayer,
        name: &str,
        meter: &mut Meter<'_>,
    ) -> Result<Same, String> {
        let key = (planned.name.clone(), name.to_string());
        if let Some(same) = self.compared.get(&key) {
            return Ok(*same);
        }
        let same = self.records[&planned.name].compare(planned, mods, name, meter)?;
        self.compared.insert(key, same);
        Ok(same)
    }

    /// The profile `have` has the files of every layer of the planned profile `p`.
    fn has_all(
        &mut self,
        mods: &Path,
        plan: &ImportPlan,
        have: &ModProfile,
        p: &ModProfile,
        meter: &mut Meter<'_>,
    ) -> Result<bool, String> {
        for l in &p.layers {
            let Some(planned) = plan.layers.iter().find(|x| x.name == *l) else {
                return Ok(false);
            };
            let mut found = false;
            for name in &have.layers {
                found = found || self.compare(mods, planned, name, meter)? != Same::No;
            }
            if !found {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The layer that has the files of the planned one already, all of them: of its name, or a
    /// later one beside it.
    fn layer_there(
        &mut self,
        mods: &Path,
        planned: &PlannedLayer,
        meter: &mut Meter<'_>,
    ) -> Result<Option<PathBuf>, String> {
        let beside = format!("{} (", planned.name.to_lowercase());
        for dir in folders(mods) {
            let name = file_name(&dir);
            let version =
                same_name(&name, &planned.name) || name.to_lowercase().starts_with(&beside);
            if version
                && self.compare(mods, planned, &name, meter)? == Same::Yes
                && self.records[&planned.name]
                    .holds(&dir)
                    .map_err(|e| e.to_string())?
            {
                return Ok(Some(dir));
            }
        }
        Ok(None)
    }
}

fn find(data: &Path, plan: &ImportPlan, meter: &mut Meter<'_>) -> Result<Found, String> {
    let mods = data.join("mods");
    let mut out = Found {
        records: HashMap::new(),
        profiles: Vec::new(),
        compared: HashMap::new(),
    };
    for l in &plan.layers {
        out.records
            .insert(l.name.clone(), SourceRecord::of(l, meter)?);
    }
    let names = ModProfile::list(data);
    let readable: Vec<ModProfile> = names
        .iter()
        .filter(|n| *n != "vanilla")
        .filter_map(|n| open_profile(data, n).ok())
        .collect();
    for p in &plan.profiles {
        let named = readable.iter().find(|h| same_name(&h.name, &p.name));
        let have = match named {
            Some(h) if out.has_all(&mods, plan, h, p, meter)? => Have::Same(h.clone()),
            None if names.iter().any(|n| same_name(n, &p.name)) => Have::Unreadable,
            _ => {
                // Under another name (a second copy, or renamed) only with nothing added to it.
                let mut elsewhere = None;
                for h in &readable {
                    if h.mod_keyword == p.mod_keyword
                        && h.layers.iter().filter(|l| !is_built_in(l)).count() == p.layers.len()
                        && out.has_all(&mods, plan, h, p, meter)?
                    {
                        elsewhere = Some(h.clone());
                        break;
                    }
                }
                match (elsewhere, named.cloned()) {
                    (Some(beside), Some(old)) => Have::Both { old, beside },
                    (Some(h), None) => Have::Same(h),
                    (None, Some(h)) => Have::Other(h),
                    (None, None) => Have::Nothing,
                }
            }
        };
        out.profiles.push(have);
    }
    Ok(out)
}

/// The profiles that have a mod of the plan with other files than the pack's: the ones
/// [`import_choosing`] will ask about.
pub fn newer_in(data: &Path, plan: &ImportPlan) -> Result<Vec<String>, String> {
    let found = find(data, plan, &mut Meter::new(&mut |_| true))?;
    Ok(found
        .profiles
        .into_iter()
        .filter_map(|h| match h {
            Have::Other(p) | Have::Both { old: p, .. } => Some(p.name),
            _ => None,
        })
        .collect())
}

/// What the player has of a mod of a pack.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ModHave {
    #[default]
    Nothing,
    /// This profile has it, with the pack's files.
    Same(String),
    /// This profile has it, with other files: [`import_choosing`] asks about it.
    Other(String),
    /// The profile of its name cannot be read; it stays as it is.
    Unreadable,
}

/// A mod of a pack.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackMod {
    pub name: String,
    /// See [`ModProfile::title`].
    pub title: Option<String>,
    pub have: ModHave,
    /// With [`ModHave::Other`]: the name that it gets when the player keeps both.
    pub beside: Option<String>,
    /// Its own layers, without those that several mods of the pack share, and what is in them.
    pub layers: Vec<String>,
    pub amount: Amount,
    /// The saves and key binds of the pack that a new profile of it gets. One that takes the place
    /// of an old profile gets none of them.
    pub saves: Amount,
    /// The player's folder has them already: nothing of them is copied.
    pub there: bool,
}

/// What an import would find and do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackLook {
    pub mods: Vec<PackMod>,
    /// What it copies, at the most: when no mod is skipped.
    pub to_copy: Amount,
    /// What of that is only for some of the mods: their names, and how much it is.
    pub parts: Vec<(Vec<String>, Amount)>,
}

impl PackLook {
    /// The names to show for the mods in their list.
    pub fn shown(&self) -> Vec<String> {
        let all = self.mods.iter();
        let all = all.map(|m| (m.name.as_str(), m.title.as_deref()));
        names::shown_in_list(&all.collect::<Vec<_>>())
    }

    /// What it copies when the player skips these mods.
    pub fn to_copy_without(&self, skipped: &[&str]) -> Amount {
        let mut out = self.to_copy;
        for (mods, part) in &self.parts {
            if mods.iter().all(|m| skipped.contains(&m.as_str())) {
                out.files = out.files.saturating_sub(part.files);
                out.bytes = out.bytes.saturating_sub(part.bytes);
            }
        }
        out
    }

    /// The profiles that have a mod of the pack with other files.
    pub fn others(&self) -> Vec<&str> {
        let mods = self.mods.iter();
        mods.filter_map(|m| match &m.have {
            ModHave::Other(p) => Some(p.as_str()),
            _ => None,
        })
        .collect()
    }
}

/// Says what [`import_choosing`] would do with the plan. Nothing is written.
pub fn look_at_pack(data: &Path, plan: &ImportPlan) -> Result<PackLook, String> {
    let mods = data.join("mods");
    let mut always = |_: Progress<'_>| true;
    let meter = &mut Meter::new(&mut always);
    let mut found = find(data, plan, meter)?;
    let profiles = std::mem::take(&mut found.profiles);
    let planned = plan.layers.iter();
    let sizes: HashMap<&str, Amount> = planned.map(|l| (l.name.as_str(), amount_of(l))).collect();
    let users = |l: &str| {
        let with = plan.profiles.iter().filter(|p| p.layers.iter().any(|n| n == l));
        with.count()
    };
    let planned: Vec<String> = plan.profiles.iter().map(|p| p.name.clone()).collect();
    let made = |have: &Have| matches!(have, Have::Nothing | Have::Other(_));
    let mut out = PackLook::default();
    let mut there = HashSet::new();
    for l in &plan.layers {
        let users = plan.profiles.iter().zip(&profiles);
        let users = users.filter(|(p, have)| made(have) && p.layers.contains(&l.name));
        let users: Vec<String> = users.map(|(p, _)| p.name.clone()).collect();
        if users.is_empty() {
            continue;
        }
        if found.layer_there(&mods, l, meter)?.is_some() {
            there.insert(l.name.as_str());
        } else {
            out.parts.push((users, sizes[l.name.as_str()]));
        }
    }
    for (p, have) in plan.profiles.iter().zip(profiles) {
        let own = p.layers.iter().filter(|l| users(l) == 1);
        let own: Vec<String> = own.cloned().collect();
        let mut amount = Amount::default();
        for l in &own {
            amount += sizes.get(l.as_str()).copied().unwrap_or_default();
        }
        let mut saves = Amount::default();
        if made(&have) {
            // Kept beside the old one it is a new profile, with all of the pack's.
            let overlay = match have {
                Have::Nothing => p.overlay_dir(data),
                _ => data.join("overlays/.new"),
            };
            saves = saves_for(plan.saves_of(p), &overlay);
            out.parts.push((vec![p.name.clone()], saves));
        }
        let needs = if own.is_empty() { &p.layers } else { &own };
        let there = needs.iter().all(|l| there.contains(l.as_str()));
        let (have, beside) = match have {
            Have::Nothing => (ModHave::Nothing, None),
            Have::Same(old) | Have::Both { beside: old, .. } => (ModHave::Same(old.name), None),
            Have::Other(old) => {
                let beside = name_beside(data, &planned, &old.name);
                (ModHave::Other(old.name), Some(beside))
            }
            Have::Unreadable => (ModHave::Unreadable, None),
        };
        out.mods.push(PackMod {
            name: p.name.clone(),
            title: p.title.clone(),
            have,
            beside,
            layers: own,
            amount,
            saves,
            there,
        });
    }
    for (_, part) in &out.parts {
        out.to_copy += *part;
    }
    Ok(out)
}

fn amount_of(l: &PlannedLayer) -> Amount {
    Amount {
        files: l.files.len(),
        bytes: l.bytes(),
    }
}

/// The saves that a new profile with this overlay gets.
fn saves_for(saves: &[PathBuf], overlay: &Path) -> Amount {
    let mut out = Amount::default();
    for s in saves {
        out += missing_from(s, &overlay.join("Save"));
    }
    out
}

/// [`import_choosing`]. `progress` hears how far the copy is, and stops it by returning `false`: the
/// profiles that are finished stay, and the layer that is not goes.
pub fn import_watched(
    plan: ImportPlan,
    data: &Path,
    choose: &dyn Fn(&str) -> Answer,
    progress: &mut dyn FnMut(Progress<'_>) -> bool,
) -> Result<ImportReport, SetupError> {
    let mut meter = Meter::new(progress);
    let mut made = Vec::new();
    import_with(plan, data, choose, &mut meter, &mut made).map_err(|text| SetupError {
        text,
        stopped: meter.stopped,
        full: meter.full,
        layer: Some(meter.at().to_string()).filter(|l| !l.is_empty()),
        unread: std::mem::take(&mut meter.unread),
        made,
        half_refreshed: false,
        lost: false,
    })
}

/// Imports a pack beside what is there. `choose` is asked about each profile [`newer_in`] names;
/// where the player kept both before, only [`Newer::Replace`] does something: the old profile goes
/// to the removed ones, and the second one stays as it is.
/// No layer or profile that is there is changed: a layer with the pack's files is used as it is
/// (and [`repair`] looks for its source in this pack from now on), and one with other files gets
/// a second one beside it. In the report, `layers` and `profiles` are the ones made, `kept` and
/// `kept_profiles` the ones that were there. A new profile gets the saves and key binds of the
/// pack before its file is written; one that replaces another gets those of the old one.
pub fn import_choosing(
    plan: ImportPlan,
    data: &Path,
    choose: &dyn Fn(&str) -> Newer,
) -> Result<ImportReport, String> {
    import_watched(plan, data, &|n| choose(n).into(), &mut |_| true).map_err(|e| e.text)
}

/// `made` gets the profiles that are made, also when it ends with an error.
fn import_with(
    mut plan: ImportPlan,
    data: &Path,
    choose: &dyn Fn(&str) -> Answer,
    meter: &mut Meter<'_>,
    made: &mut Vec<String>,
) -> Result<ImportReport, String> {
    let _lock = begin(data)?;
    let mods = data.join("mods");
    let mut found = find(data, &plan, meter)?;
    let profiles = std::mem::take(&mut found.profiles);

    // The profiles to make: each with the folders of its saves, or `None` when it replaces the one
    // of its name.
    let mut make: Vec<(ModProfile, Option<Vec<PathBuf>>)> = Vec::new();
    let mut kept_profiles = Vec::new();
    let mut not_made = Vec::new();
    let planned: Vec<String> = plan.profiles.iter().map(|p| p.name.clone()).collect();
    for (mut p, have) in std::mem::take(&mut plan.profiles).into_iter().zip(profiles) {
        let saves = plan.saves_of(&p).to_vec();
        let beside = match &have {
            Have::Both { beside, .. } => Some(beside.name.clone()),
            _ => None,
        };
        let replaces = match have {
            Have::Nothing => false,
            Have::Unreadable => {
                kept_profiles.push(p.name);
                continue;
            }
            Have::Same(mut old) => {
                // An earlier version did not ask the mod for its name.
                if old.title.is_none() && p.title.is_some() && p.name == old.name {
                    old.title.clone_from(&p.title);
                    // Without it the name of its file is shown, as before.
                    let _ = old.save(data);
                }
                for l in plan.layers.iter().filter(|l| p.layers.contains(&l.name)) {
                    for name in &old.layers {
                        if found.compare(&mods, l, name, meter)? != Same::No {
                            found.records[&l.name].resource(&mods, name)?;
                            break;
                        }
                    }
                }
                kept_profiles.push(p.name);
                continue;
            }
            Have::Other(old) | Have::Both { old, .. } => {
                let Answer { newer, name } = choose(&old.name);
                if let Some(beside) = beside {
                    kept_profiles.push(beside);
                    if newer != Newer::Replace {
                        continue;
                    }
                }
                match newer {
                    Newer::Skip => {
                        kept_profiles.push(old.name);
                        continue;
                    }
                    Newer::KeepBoth => {
                        // The player was told the name: it is this one or none.
                        if let Some(n) = name.as_ref().filter(|n| beside_taken(data, &planned, n)) {
                            let title = names::copied(p.title.as_deref(), &p.name, n);
                            let n = names::shown(n, title.as_deref());
                            let why = format!(
                                "Another profile has the name {n} by now. Import the folder again \
                                 to make this one."
                            );
                            let (name, title) = (p.name, p.title);
                            not_made.push(NotMade { name, title, why });
                            continue;
                        }
                        let name = name.unwrap_or_else(|| name_beside(data, &planned, &old.name));
                        p.title = names::copied(p.title.as_deref(), &p.name, &name);
                        p.name = name;
                        false
                    }
                    Newer::Replace => {
                        // An earlier version could give it such a name. No new profile gets one.
                        if let Err(why) = check_name(&old.name) {
                            let why =
                                format!("{why} Rename your profile \"{}\" first.", old.shown());
                            let (name, title) = (p.name, p.title);
                            not_made.push(NotMade { name, title, why });
                            continue;
                        }
                        p.keep_choices_of(&old);
                        p.name = old.name;
                        true
                    }
                }
            }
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
        let name = match found.layer_there(&mods, &l, meter)? {
            Some(dir) => {
                found.records[&l.name].resource(&mods, &file_name(&dir))?;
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

    // Only the mods that got another name, with the one their layer has in the end.
    plan.renamed.retain_mut(|r| {
        let to = names.get(&r.to);
        r.to = to.cloned().unwrap_or_default();
        to.is_some()
    });

    let made_layers: Vec<String> = new_layers.iter().map(|l| l.name.clone()).collect();
    let all_layers: Vec<String> = names.into_values().collect();
    for l in &new_layers {
        meter.expect(l.files.len(), l.bytes());
    }
    let mut saves_copied = CopyReport::default();
    let mut left_out = Vec::new();
    let mut bytes_copied = 0;
    let mut copied: Vec<&String> = Vec::new();
    let result = (|| {
        std::fs::create_dir_all(&mods)
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("{}: {e}", mods.display()))?;
        // A new profile is made as soon as its layers are there, so a stop finds it whole or not
        // begun. No profile is replaced before all layers are there.
        let (replacing, mut waiting): (Vec<_>, Vec<_>) =
            make.into_iter().partition(|(_, saves)| saves.is_none());
        let mut fresh = Vec::new();
        for done in 0..=new_layers.len() {
            let to_come = &made_layers[done..];
            let (now, later): (Vec<_>, Vec<_>) = waiting
                .into_iter()
                .partition(|(p, _)| !p.layers.iter().any(|l| to_come.contains(l)));
            waiting = later;
            for (p, saves) in now {
                let saves = saves.unwrap_or_default();
                if let Some(new) = make_with_saves(data, &p, &saves, &mut saves_copied, meter)? {
                    let overlay = new.overlay.then(|| p.overlay_dir(data));
                    fresh.push((data.join(profile_file(&p.name)), overlay));
                    made.push(p.name);
                } else {
                    kept_profiles.push(p.name);
                }
            }
            let Some(l) = new_layers.get(done) else {
                break;
            };
            copy_layer(l, &mods, meter).inspect_err(|_| {
                // After an error everything is as it was. This run made all of these files.
                if !meter.stopped {
                    for (file, overlay) in fresh.drain(..) {
                        let _ = std::fs::remove_file(file);
                        overlay.as_deref().map(take_back);
                    }
                    made.clear();
                }
            })?;
            copied.push(&l.name);
            bytes_copied += l.bytes();
        }
        for (p, _) in replacing {
            let left = replace(data, &p, &all_layers, meter)?;
            if !left.is_empty() {
                left_out.push((p.name.clone(), left));
            }
            made.push(p.name);
        }
        Ok(())
    })();
    if let Err(e) = result {
        // The layers just copied, but not those of a profile that was made before the error.
        if let Ok(used) = layers_in_use(data, "vanilla") {
            copied.retain(|l| !used.iter().any(|u| same_name(u, l)));
            copied.iter().for_each(|l| remove_layer(&mods, l));
        }
        return Err(e);
    }
    Ok(ImportReport {
        layers: made_layers,
        profiles: made.clone(),
        skipped: plan.skipped,
        vanilla_dropped: plan.vanilla_dropped,
        changed_ini: plan.changed_ini,
        kept,
        kept_profiles,
        not_made,
        bytes_copied,
        saves: saves_copied,
        renamed: plan.renamed,
        left_out,
    })
}

/// Removes a layer that this run copied and no profile uses, and its source record.
pub(crate) fn remove_layer(mods: &Path, name: &str) {
    take_back(&mods.join(name));
    let _ = std::fs::remove_file(SourceRecord::path(mods, name));
}

/// A profile that was made.
struct Made {
    /// Its overlay is new too.
    overlay: bool,
}

/// Fills the overlay of a new profile, then writes its file. `None` when a profile of the name is
/// there.
fn make_with_saves(
    data: &Path,
    p: &ModProfile,
    saves: &[PathBuf],
    copies: &mut CopyReport,
    meter: &mut Meter<'_>,
) -> Result<Option<Made>, String> {
    if ModProfile::list(data).iter().any(|n| same_name(n, &p.name)) {
        return Ok(None);
    }
    let overlay = p.overlay_dir(data);
    // Only a folder that was made here is taken away again.
    let new = !saves.is_empty()
        && std::fs::create_dir_all(overlay.parent().unwrap_or(data)).is_ok()
        && std::fs::create_dir(&overlay).is_ok();
    let made = (|| {
        for from in saves {
            copies.extend(copy_save(from, &overlay, data, meter)?);
        }
        crate::pack_ini::keep_own_settings(data, p, saves, meter)?;
        // The last time that a stop is heard before the profile is there.
        meter.tell().map_err(|e| e.to_string())?;
        p.save_new(data)
            .inspect_err(|e| meter.write_failed(e))
            .map_err(|e| format!("profile {}: {e}", p.name))
    })();
    if new && !matches!(made, Ok(true)) {
        take_back(&overlay);
    }
    Ok(made?.then_some(Made { overlay: new }))
}

/// Whether a file can get into the folder of `file` now: one of ours goes in, as `file` does when it is put
/// back, and is deleted. While a program has the folder for itself, the old profile could leave it, but
/// neither the new nor the old one get in.
fn takes_a_file(data: &Path, file: &Path) -> Result<(), String> {
    let name = file.file_name().unwrap_or_default();
    let dir = file.parent().unwrap_or(data);
    let io = |e: std::io::Error| format!("{}: {e}", dir.display());
    let (from, _) = new_part(data, name, "trying").map_err(io)?;
    let to = dir.join(from.file_name().unwrap_or_default());
    let went = std::fs::rename(&from, &to).map_err(io);
    let _ = std::fs::remove_file(if went.is_ok() { &to } else { &from });
    went
}

/// Puts `new` in the place of the profile of its name, which goes to the removed ones; `new`
/// gets copies of its plans and key binds. On an error, or a stop before the old one goes, the old
/// profile is there as it was. Returns the links in the old plans and key binds (paths in `Save/`), which
/// `new` did not get.
fn replace(
    data: &Path,
    new: &ModProfile,
    new_layers: &[String],
    meter: &mut Meter<'_>,
) -> Result<Vec<String>, String> {
    let overlay = new.overlay_dir(data);
    let mut left_out = Vec::new();
    let io = |e: std::io::Error| format!("{}: {e}", overlay.display());
    let mut staged = None;
    if let Some(overlays) = overlay.parent().filter(|_| exists(&overlay)) {
        let mut to = Staging::make(overlays, &format!(".{}.new", new.name))
            .inspect_err(|e| meter.write_failed(e))
            .map_err(io)?;
        for part in ["Plan", "Profiles"] {
            let left = copy_save_folder(data, &overlay, to.path(), part, &mut || meter.tell())?;
            left_out.extend(left.into_iter().map(|name| match Path::new(&name).is_absolute() {
                true => name,
                false => format!("{part}/{name}"),
            }));
        }
        // While a program has the folder of the saves for itself, the old saves could leave it but
        // not come back.
        to.try_rename().map_err(io)?;
        staged = Some(to);
    }
    takes_a_file(data, &data.join(profile_file(&new.name)))?;
    // The last time that a stop is heard.
    meter.tell().map_err(|e| e.to_string())?;
    let entry = remove_locked(data, &new.name, SystemTime::now(), new_layers)?;
    let copied = staged.is_some();
    let published = staged.map_or(Ok(()), |s| s.publish(&overlay));
    let made = published.map_err(io).and_then(|()| {
        let saved = match new.save_new(data) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("profile {} is there already", new.name)),
            Err(e) => Err(format!("profile {}: {e}", new.name)),
        };
        saved.inspect_err(|_| {
            if copied {
                take_back(&overlay);
            }
        })
    });
    made.or_else(|e| {
        restore_locked(data, &entry)?;
        Err(e)
    })?;
    Ok(left_out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin_layers::play_layers;
    use crate::modimport::plan_import;
    use crate::setup::check::tests::package;
    use crate::test_fs::{blocks, link_dir, names, stuck, unlink_dir, unreadable};
    use std::cell::Cell;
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
        let mut r = Refresh::new(d.path(), &mut Meter::new(&mut |_| true)).unwrap();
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
                assert!(!data.join(REFRESHING).exists() && !data.join("mods/.refreshing").exists());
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
        assert!(!d.path().join("mods/.refreshing").exists());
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
        let more = Refresh::new(data, &mut Meter::new(&mut |_| true));
        assert!(more.is_err(), "it would lose the files");
        assert!(
            rename(data, "zombies", "Undead").is_err(),
            "nothing else changes either"
        );
        fs::remove_file(data.join("kept/zombies")).unwrap();
        finish_interrupted(data).unwrap();
        assert_eq!(read(data.join("mods/zombies/Mods/zombies.mod")), "newer");
        purge_old(data, at_day(0));
        assert!(!data.join("mods/.refreshing").exists());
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

    /// A folder of ours with a file in it, as a launcher that was killed leaves it.
    fn left_by_us(parent: PathBuf, name: &str) -> PathBuf {
        let mut s = Staging::make(&parent, name).unwrap();
        s.keep();
        put(s.path(), "Maps/a.rsm", "half");
        s.path().to_path_buf()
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

    // ---- the original HUD

    /// One file is written, and turned off again it is the file it was.
    #[test]
    fn the_original_hud_is_turned_on_and_off_in_the_profile_file_alone() {
        let d = two_profiles();
        let data = d.path();
        let file = Path::new("mod-profiles/zombies.json");
        let before = tree(data);
        set_original_hud(data, "zombies", true).unwrap();
        assert!(ModProfile::load(data, "zombies").unwrap().original_hud);
        assert!(!ModProfile::load(data, "merc").unwrap().original_hud);
        let mut now = tree(data);
        assert_ne!(now.get(file), before.get(file));
        now.insert(file.into(), before[file].clone());
        assert_eq!(unlike(&now, &before), Vec::<String>::new());
        set_original_hud(data, "zombies", false).unwrap();
        assert_eq!(unlike(&tree(data), &before), Vec::<String>::new());
        assert!(set_original_hud(data, "vanilla", true).is_err());
        assert!(set_original_hud(data, "nobody", true).is_err());
        assert_eq!(unlike(&tree(data), &before), Vec::<String>::new());
    }

    /// Through a rename, a removal and a restore, and when a pack's newer files take its place.
    /// The pack's profile beside it is a new one.
    #[test]
    fn the_original_hud_stays_chosen_whatever_happens_to_the_profile() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let on = |name: &str| ModProfile::load(&f.data, name).unwrap().original_hud;
        assert!(!on("zombies") && !on("merc"), "off in new profiles");
        set_original_hud(&f.data, "zombies", true).unwrap();
        rename(&f.data, "zombies", "Undead").unwrap();
        assert!(on("Undead"));
        remove(&f.data, "Undead", false, SystemTime::now()).unwrap();
        restore(&f.data, &removed(&f.data)[0]).unwrap();
        assert!(on("Undead"));
        import(&f, &not_asked).unwrap();
        assert!(on("Undead"), "the same files");
        // Another version of the mod belongs to the profile of its name.
        rename(&f.data, "Undead", "Zombies").unwrap();
        newer_zombies(&f);
        let r = import(&f, &|_| Newer::KeepBoth).unwrap();
        assert_eq!(r.profiles, ["Zombies (pack)"]);
        assert!(on("Zombies") && !on("Zombies (pack)"));
        remove(&f.data, "Zombies (pack)", false, SystemTime::now()).unwrap();
        let r = import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(r.profiles, ["Zombies"], "it was replaced");
        assert!(on("Zombies") && !on("merc"));
    }

    // ---- the player's keys

    /// The keys of a profile go where it goes, and its other choice stays with them.
    #[test]
    fn a_profiles_own_keys_stay_whatever_happens_to_it() {
        use crate::keys::choices::{Change, Scope, Want, save};
        let f = packs();
        import(&f, &not_asked).unwrap();
        let roe = crate::keys::functions::of_action("SmartRoe").unwrap();
        let change = Change {
            scope: Scope::Profile("zombies".into()),
            function: roe,
            want: Some(Want::NoKey),
        };
        save(&f.data, &[change]).unwrap();
        let has = |name: &str| !ModProfile::load(&f.data, name).unwrap().keys.is_empty();
        assert!(has("zombies") && !has("merc"));
        rename(&f.data, "zombies", "Undead").unwrap();
        assert!(has("Undead"));
        remove(&f.data, "Undead", false, SystemTime::now()).unwrap();
        restore(&f.data, &removed(&f.data)[0]).unwrap();
        assert!(has("Undead"));
        repair(&f.data, "Undead").unwrap();
        assert!(has("Undead"));
        rename(&f.data, "Undead", "Zombies").unwrap();
        newer_zombies(&f);
        import(&f, &|_| Newer::Replace).unwrap();
        assert!(has("Zombies"), "another version of the mod took its place");
    }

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

    /// What the player types is what is shown, whatever the profile was called before.
    #[test]
    fn a_rename_leaves_no_other_name_to_show() {
        let d = two_profiles();
        let data = d.path();
        let mut p = profile("randomops", &["base"]);
        p.title = Some("Random Ops".into());
        p.save(data).unwrap();
        let shown = |name: &str| ModProfile::load(data, name).unwrap().shown();
        rename(data, "randomops", "mine").unwrap();
        assert_eq!(shown("mine"), "mine");
        rename(data, "mine", "overhaul").unwrap();
        assert_eq!(shown("overhaul"), "overhaul");
        // Its own file's name, which was not shown.
        assert_eq!(shown("zombies"), "Zombies");
        rename(data, "zombies", "zombies").unwrap();
        assert_eq!(shown("zombies"), "zombies");
    }

    #[test]
    fn a_title_goes_with_a_removed_profile_and_comes_back() {
        let d = two_profiles();
        let data = d.path();
        let mut p = profile("randomops", &["base"]);
        p.title = Some("Random Ops".into());
        p.save(data).unwrap();
        remove(data, "randomops", false, SystemTime::now()).unwrap();
        let gone = removed(data).remove(0);
        assert_eq!(shown_removed(std::slice::from_ref(&gone)), ["Random Ops"]);
        p.save(data).unwrap();
        let name = restore(data, &gone).unwrap();
        assert_eq!(name, "randomops (restored)");
        let back = ModProfile::load(data, &name).unwrap();
        assert_eq!(back.shown(), "Random Ops (restored)");
    }

    #[test]
    fn a_second_profile_of_a_mod_and_a_new_one_keep_its_title() {
        let f = packs();
        let int = "Mods/Merc/System/R6Mod.int";
        put(&f.pack, int, "[Merc]\nModName=Hired Guns\n");
        import(&f, &not_asked).unwrap();
        let shown = |name: &str| ModProfile::load(&f.data, name).unwrap().shown();
        assert_eq!(shown("merc"), "Hired Guns");
        put(&f.pack, "Mods/Merc/System/Merc.u", package(3, 5, 412, 300));
        let look = look_at_pack(&f.data, &plan_import(&f.pack, &f.game, None).unwrap()).unwrap();
        let merc = look.mods.iter().position(|m| m.name == "merc").unwrap();
        assert_eq!(look.shown()[merc], "Hired Guns");
        import(&f, &|_| Newer::KeepBoth).unwrap();
        assert_eq!(shown("merc (pack)"), "Hired Guns (pack)");
        remove(&f.data, "merc (pack)", false, SystemTime::now()).unwrap();
        // One that the player renamed keeps that name when the pack's files take its place.
        rename(&f.data, "merc", "Merc").unwrap();
        import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(shown("Merc"), "Merc");
    }

    /// Also when it is the name of the mod's file.
    #[test]
    fn an_import_keeps_the_name_that_the_player_typed() {
        let f = packs();
        put(
            &f.pack,
            "Mods/Merc/System/R6Mod.int",
            "[Merc]\nModName=Hired Guns\n",
        );
        import(&f, &not_asked).unwrap();
        rename(&f.data, "merc", "merc").unwrap();
        let shown = || ModProfile::load(&f.data, "merc").unwrap().shown();
        assert_eq!(shown(), "merc");
        import(&f, &not_asked).unwrap();
        assert_eq!(shown(), "merc", "the same files");
        put(&f.pack, "Mods/Merc/System/Merc.u", package(3, 5, 412, 300));
        import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(shown(), "merc", "other files");
    }

    /// An earlier version did not ask the mod for its name.
    #[test]
    fn an_import_of_the_same_pack_brings_the_name_of_an_old_profile() {
        let f = packs();
        put(
            &f.pack,
            "Mods/Merc/System/R6Mod.int",
            "[Merc]\nModName=Hired Guns\n",
        );
        import(&f, &not_asked).unwrap();
        let mut p = ModProfile::load(&f.data, "merc").unwrap();
        p.title = None;
        p.save(&f.data).unwrap();
        import(&f, &not_asked).unwrap();
        assert_eq!(
            ModProfile::load(&f.data, "merc").unwrap().shown(),
            "Hired Guns"
        );
    }

    /// The name to show is no reason to fail.
    #[test]
    fn a_name_that_cannot_be_written_does_not_stop_an_import() {
        let f = packs();
        put(
            &f.pack,
            "Mods/Merc/System/R6Mod.int",
            "[Merc]\nModName=Hired Guns\n",
        );
        import(&f, &not_asked).unwrap();
        let mut p = ModProfile::load(&f.data, "merc").unwrap();
        p.title = None;
        p.save(&f.data).unwrap();
        let file = f.data.join("mod-profiles/merc.json");
        stuck(&f.data.join("mod-profiles"), &file, || {
            let r = import(&f, &not_asked).unwrap();
            assert!(r.kept_profiles.contains(&"merc".to_string()));
        });
        assert_eq!(ModProfile::load(&f.data, "merc").unwrap(), p);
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
    fn a_rename_that_is_done_is_not_half_done_because_its_note_stays() {
        let d = two_profiles();
        let data = d.path();
        rename(data, "zombies", "undead").unwrap();
        let r = Renaming { from: "zombies".into(), to: "undead".into() };
        let note = data.join(RENAMING);
        write_json(&note, &r).unwrap();
        let after = tree(&data.join("overlays"));
        stuck(data, &note, || {
            finish_interrupted(data).unwrap();
            assert!(note.exists());
        });
        assert_eq!(tree(&data.join("overlays")), after);
        finish_interrupted(data).unwrap();
        assert!(!note.exists());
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
                        drop(begin(data).unwrap());
                    } else if let Err(e) = done {
                        assert_eq!(unlike(&files_of(data), &before), [""; 0], "{at}: {e}");
                        change(data).unwrap_or_else(|e| panic!("{at}, again: {e}"));
                    }
                    if what == "remove" && data.join("mods/zombies").exists() {
                        // Another profile could not be read, so its layers stay for that one.
                        let unread = ["mod-profiles", "mod-profiles/merc.json"];
                        assert!(unread.iter().any(|p| place == Path::new(p)), "{at}");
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
                // As the next change does.
                for dir in leftovers(data) {
                    staging::delete(&dir).unwrap();
                }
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
            put(&f.data, "mods/zombies/mine.txt", "my mod");
            f
        };
        let theirs = |data: &Path| {
            let mut kept: Vec<_> = tree(data).into_values().flatten().collect();
            kept.retain(|b| [&b"plan"[..], b"mine", b"my mod"].contains(&&b[..]));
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
                    assert_eq!(theirs(&f.data), 3, "{at}");
                    let overlay = f.data.join("overlays/zombies/Save");
                    assert_eq!(read(overlay.join("Plan/a.pln")), "plan", "{at}");
                    assert_eq!(read(overlay.join("Profiles/user.ini")), "mine", "{at}");
                    let p = ModProfile::load(&f.data, "zombies").unwrap();
                    assert!(
                        damaged(&f.data, "zombies").unwrap().is_empty(),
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
            import(&f, &|_| Newer::Replace).unwrap();
            assert_eq!(binds(), "mine");
        });
        assert_eq!(read(left.join("user.ini")), "of last month", "not ours");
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
        assert!(damaged(data, "zombies").unwrap().is_empty());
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

        // What runs that were cut short left, with a link in it.
        let left = [
            (mods.clone(), ".x.importing"),
            (mods.clone(), REFRESH),
            (data.join("overlays"), ".x.new"),
            (data.join(HOLDING), ".deleting-1-1"),
        ]
        .map(|(parent, name)| left_by_us(parent, name));
        for dir in &left {
            link(dir.join("link"));
            link(dir.join("deep/link"));
        }
        purge_old(data, at_day(0));
        assert!(left.iter().all(|dir| !exists(dir)), "{left:?}");
        // A link in the place of the folder of a refresh is not ours, and stays.
        let mut always = |_: Progress<'_>| true;
        let mut meter = Meter::new(&mut always);
        link(mods.join(REFRESH));
        let r = Refresh::new(data, &mut meter).unwrap();
        let place = r.place.path().to_path_buf();
        link(place.join("link"));
        drop(r);
        assert!(!exists(&place) && exists(&mods.join(REFRESH)));
        // A layer, with a link in it. One that is a link is none that a run copied.
        link(mods.join("zombies/link"));
        remove_layer(&mods, "zombies");
        assert!(!exists(&mods.join("zombies")));
        link(mods.join("zombies"));
        remove_layer(&mods, "zombies");
        assert!(exists(&mods.join("zombies")));
        assert_eq!(tree(outside.path()), theirs);

        // The overlay of a profile that could not be made.
        let from = data.join("from");
        put(&from, "Profiles/user.ini", "binds");
        link(from.join("Plan"));
        let bad = profile("new", &["no/layer"]);
        let mut copies = CopyReport::default();
        assert!(make_with_saves(data, &bad, &[from], &mut copies, &mut meter).is_err());
        assert!(!exists(&data.join("overlays/new")));
        // A link where an import that replaces a profile makes the new overlay.
        let f = packs();
        import(&f, &not_asked).unwrap();
        newer_zombies(&f);
        link(f.data.join("overlays/.zombies.new"));
        import(&f, &|_| Newer::Replace).unwrap();
        assert!(exists(&f.data.join("overlays/.zombies.new")));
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

    /// A launcher that was killed in the middle of an import leaves the copy it was making.
    #[test]
    fn the_next_start_deletes_a_half_made_copy() {
        let d = two_profiles();
        let data = d.path();
        let before = tree(data);
        for (place, name) in [
            ("mods", ".merc.importing"),
            ("mods", ".refreshing"),
            ("overlays", ".merc.new"),
        ] {
            left_by_us(data.join(place), name);
        }
        // While something else changes the files, the copy may be a live one.
        let game = GameLock::take(data).unwrap().unwrap();
        purge_old(data, at_day(0));
        assert!(data.join("mods/.merc.importing/Maps/a.rsm").exists());
        drop(game);
        purge_old(data, at_day(0));
        let mut left = tree(data);
        left.remove(Path::new("game.lock"));
        assert_eq!(left, before);
    }

    /// The mods may be on another drive, through a link. A folder of ours is not known by its name,
    /// and a link to one is none.
    #[test]
    fn what_only_looks_like_a_half_made_copy_stays() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        fs::rename(two_profiles().keep(), &data).unwrap();
        let ours = left_by_us(d.path().join("theirs"), ".x.importing");
        put(&data, "mods/.x.importing/a.txt", "x");
        put(&data, "mods/.importing.txt", "x");
        let skip_lock = |mut t: Tree| {
            t.remove(Path::new("data/game.lock"));
            t
        };
        let before = skip_lock(tree(d.path()));
        let link = data.join("mods/.y.importing");
        link_dir(&ours, &link);
        purge_old(&data, at_day(0));
        unlink_dir(&link);
        assert_eq!(skip_lock(tree(d.path())), before);
        // The folder of the mods is a link.
        fs::rename(data.join("mods"), d.path().join("elsewhere")).unwrap();
        put(d.path(), "elsewhere/.z.importing/a.txt", "x");
        link_dir(&d.path().join("elsewhere"), &data.join("mods"));
        let ours = left_by_us(d.path().join("elsewhere"), ".z.importing");
        purge_old(&data, at_day(0));
        assert!(!ours.exists());
        assert!(d.path().join("elsewhere/.z.importing/a.txt").exists());
    }

    /// The player kept a half-made copy with our file in it and plays with it.
    #[test]
    fn a_folder_of_ours_that_a_profile_uses_stays() {
        let d = two_profiles();
        let data = d.path();
        let mut used = vec![
            left_by_us(data.join("mods"), ".my-layer"),
            left_by_us(data.join("mods"), ".removed"),
            left_by_us(data.join("overlays"), ".my"),
        ];
        profile(".my", &["base", ".My-Layer"]).save(data).unwrap();
        profile("gone", &["base", ".removed"]).save(data).unwrap();
        profile("too", &["base", ".removed"]).save(data).unwrap();
        used.push(left_by_us(data.join("mods"), ".behind"));
        link_dir(&data.join("mods/.behind"), &data.join("mods/link"));
        profile("linked", &["link"]).save(data).unwrap();
        let unused = left_by_us(data.join("mods"), ".x.importing");
        remove(data, "gone", false, at_day(0)).unwrap();
        assert!(!unused.exists(), "a change cleans up too");
        let unused = left_by_us(data.join("mods"), ".x.importing");
        purge_old(data, at_day(0));
        assert!(!unused.exists());
        for dir in used.drain(..) {
            assert!(dir.join("Maps/a.rsm").exists(), "{}", dir.display());
        }
    }

    /// Whatever its name is, and also when no profile has it.
    #[test]
    fn a_folder_that_the_launcher_did_not_make_stays() {
        let d = two_profiles();
        let data = d.path();
        let theirs = [
            "mods/.x.importing/System/A.u",
            "mods/.refreshing/System/A.u",
            "overlays/.merc.new/Save/campaigns/me.cmp",
            "removed-profiles/.deleting-1-1/A.u",
        ];
        for file in theirs {
            put(data, file, "mine");
        }
        profile("odd", &["base", ".x.importing"])
            .save(data)
            .unwrap();
        drop(begin(data).unwrap());
        purge_old(data, at_day(0));
        // A refresh works beside them.
        drop(Refresh::new(data, &mut Meter::new(&mut |_| true)).unwrap());
        for file in theirs {
            assert_eq!(read(data.join(file)), "mine");
        }
    }

    /// The folders that an import works in are not somebody's.
    #[test]
    fn an_import_works_beside_layers_and_saves_with_odd_names() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "mods/.zombies (pack).importing/A.u", "a layer");
        put(
            &f.data,
            "overlays/.zombies.new/Save/campaigns/me.cmp",
            "saves",
        );
        profile(".zombies.new", &[".zombies (pack).importing"])
            .save(&f.data)
            .unwrap();
        newer_zombies(&f);
        assert_eq!(
            import(&f, &|_| Newer::Replace).unwrap().profiles,
            ["zombies"]
        );
        assert_eq!(
            read(f.data.join("mods/.zombies (pack).importing/A.u")),
            "a layer"
        );
        let saves = "overlays/.zombies.new/Save/campaigns/me.cmp";
        assert_eq!(read(f.data.join(saves)), "saves");
    }

    #[test]
    fn a_mod_with_a_dot_in_front_is_imported_and_stays() {
        let f = packs();
        put(&f.pack, "Mods/.X.importing.mod", "m_szKeyword=Zombies\n");
        let r = import(&f, &not_asked).unwrap();
        assert!(r.profiles.contains(&"x.importing".to_string()), "{r:?}");
        assert!(
            folders(&f.data.join("mods"))
                .iter()
                .all(|d| !file_name(d).starts_with('.'))
        );
        let before = tree(&f.data);
        purge_old(&f.data, at_day(0));
        assert_eq!(tree(&f.data), before);
    }

    /// The renames come first and the list is right; the deletion, which can take long, is a second
    /// step, and the game waits for it.
    #[test]
    fn a_purge_deletes_after_everything_else_is_done() {
        let d = two_profiles();
        let data = d.path();
        remove(data, "merc", false, at_day(0)).unwrap();
        purge_old(data, at_day(30));
        let ours = left_by_us(data.join("mods"), ".zombies.importing");
        let purge = start_purge(data, at_day(31)).expect("something to delete");
        assert!(removed(data).is_empty());
        assert!(ours.exists(), "not yet");
        assert!(GameLock::take(data).unwrap().is_none());
        purge.finish();
        assert!(!ours.exists());
        assert!(!exists(&data.join(HOLDING)));
        assert!(GameLock::take(data).unwrap().is_some());
        assert!(start_purge(data, at_day(31)).is_none());
    }

    /// The start of the game does not wait for that. A change of the profiles does: without the
    /// launcher nothing else would delete it.
    #[test]
    fn the_game_leaves_a_half_made_copy_to_the_next_change() {
        let d = two_profiles();
        let ours = left_by_us(d.path().join("mods"), ".x.importing");
        finish_interrupted(d.path()).unwrap();
        assert!(ours.exists());
        drop(begin(d.path()).unwrap());
        assert!(!ours.exists());
    }

    /// A launcher that is killed in the first mod's layer leaves the finished one, which no
    /// profile has: it is named, it stays, and the next import uses it.
    #[test]
    fn a_killed_import_leaves_finished_layers_that_are_named() {
        let f = packs();
        let killed = f.game.parent().unwrap().join("killed");
        let mut seen = Vec::new();
        import_watched(plan_of(&f), &f.data, &|n| not_asked(n).into(), &mut |p| {
            if !p.layer.is_empty() && !seen.contains(&p.layer.to_string()) {
                seen.push(p.layer.to_string());
                if seen.len() == 2 {
                    fs::create_dir_all(&killed).unwrap();
                    plant(&killed, &tree(&f.data));
                }
            }
            true
        })
        .unwrap();
        assert_eq!(seen.len(), 3, "{seen:?}");
        purge_old(&killed, at_day(0));
        let left: Vec<_> = folders(&killed.join("mods"))
            .iter()
            .map(|d| file_name(d))
            .collect();
        assert_eq!(left, seen[..1]);
        assert_eq!(ModProfile::list(&killed), ["vanilla"]);
        let unused = unused_layers(&killed);
        assert_eq!(
            unused.iter().map(|u| &u.0).collect::<Vec<_>>(),
            left.iter().collect::<Vec<_>>()
        );
        assert!(unused.iter().all(|u| u.1.bytes > 0));

        let plan = plan_import(&f.pack, &f.game, None).unwrap();
        import_choosing(plan, &killed, &not_asked).unwrap();
        assert!(unused_layers(&killed).is_empty(), "the import used them");
        assert_eq!(folders(&killed.join("mods")).len(), 3);
        // A removed profile still has its shared layer, and one that cannot be read may have any.
        remove(&killed, "merc", false, at_day(0)).unwrap();
        assert!(unused_layers(&killed).is_empty());
        put(&killed, "mods/by-hand/a", "x");
        assert_eq!(unused_layers(&killed).len(), 1);
        put(&killed, "mod-profiles/odd.json", "{");
        assert!(unused_layers(&killed).is_empty());
    }

    #[test]
    fn a_part_says_whether_it_stays_when_the_profile_goes() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let p = ModProfile::load(&f.data, "zombies").unwrap();
        let stays =
            |p: &ModProfile| -> Vec<bool> { parts(&f.data, p).iter().map(|m| m.shared).collect() };
        assert_eq!(stays(&p), [true, false]);
        remove(&f.data, "merc", false, at_day(0)).unwrap();
        assert_eq!(stays(&p), [false, false]);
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
            title: None,
            when: at_day(0),
            days_left: 0,
            bytes: 0,
            saves: Saves::default(),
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

    /// Nobody knows then whether the game runs.
    #[test]
    fn nothing_changes_when_the_lock_cannot_be_taken() {
        let f = packs();
        let data = &f.data;
        import(&f, &not_asked).unwrap();
        remove(data, "merc", false, at_day(0)).unwrap();
        let r = removed(data).remove(0);
        fs::remove_file(data.join(ZOMBIES_U)).unwrap();
        newer_zombies(&f);
        fs::remove_file(data.join("game.lock")).unwrap();
        fs::create_dir(data.join("game.lock")).unwrap();
        let before = tree(data);
        assert!(rename(data, "zombies", "x").is_err());
        assert!(remove(data, "zombies", true, at_day(0)).is_err());
        assert!(restore(data, &r).is_err() && delete_now(data, &r).is_err());
        assert!(repair(data, "zombies").is_err());
        assert!(import(&f, &|_| Newer::Replace).is_err());
        purge_old(data, at_day(99));
        assert_eq!(tree(data), before);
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
        assert!(
            damaged(data, "zombies").unwrap().is_empty()
                && damaged(data, "vanilla").unwrap().is_empty()
        );

        put(data, ZOMBIES_U, package(9, 5, 412, 300));
        fs::remove_file(data.join("mods/ce-base/System/New.u")).unwrap();
        assert_eq!(
            damaged(data, "zombies").unwrap(),
            ["System/New.u", "Mods/Zombies/System/Zombies.u"]
        );
    }

    #[test]
    fn a_repair_copies_only_missing_and_damaged_files() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let data = &f.data;
        assert_eq!(repair(data, "zombies").unwrap(), RepairReport::default());
        // Another GUID, another size, other bytes of the same size, a missing file; the player's own
        // file is left alone.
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
                data.join("mods/zombies/Mods/Zombies.mod"),
                data.join(ZOMBIES_U)
            ]
        );
        assert_eq!(
            r.kept,
            [
                data.join("kept/ce-base/System/New.int"),
                data.join("kept/zombies/Mods/Zombies.mod"),
                data.join("kept/zombies/Mods/Zombies/System/Zombies.u")
            ]
        );
        assert_eq!(read(r.kept[0].clone()), "longer text");
        assert_eq!(read(r.kept[1].clone()), "m_szKeyword=ZOMBIES\n");
        assert_eq!(fs::read(&r.kept[2]).unwrap(), package(9, 5, 412, 300));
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
            "m_szKeyword=Zombies\n"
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

    /// Whatever the player called them.
    #[test]
    fn a_repair_leaves_files_with_names_like_its_own() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let dir = f.data.join(ZOMBIES_U).with_file_name("");
        for end in ["repairing", "repaired"] {
            fs::write(dir.join(format!(".Zombies.u.{end}")), "my backup").unwrap();
        }
        put(&f.data, ZOMBIES_U, "damaged");
        let count = fs::read_dir(&dir).unwrap().count();
        assert_eq!(repair(&f.data, "zombies").unwrap().copied.len(), 1);
        for end in ["repairing", "repaired"] {
            assert_eq!(read(dir.join(format!(".Zombies.u.{end}"))), "my backup");
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), count, "nothing of ours is left");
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
        assert!(damaged(&f.data, "zombies").unwrap().is_empty());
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
        let r = import(&f, &|_| Newer::KeepBoth).unwrap();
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
    fn a_replacing_import_names_the_links_that_the_new_profile_did_not_get() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
        put(&f.data, "far/b.pln", "far");
        link_dir(&f.data.join("far"), &f.data.join("overlays/zombies/Save/Plan/link"));
        newer_zombies(&f);
        let r = import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(r.left_out, [("zombies".to_string(), vec!["Plan/link".to_string()])]);
        let new = f.data.join("overlays/zombies/Save/Plan");
        assert!(new.join("a.pln").is_file() && new.join("link").symlink_metadata().is_err());
        assert_eq!(read(f.data.join("far/b.pln")), "far");
    }

    #[test]
    fn a_new_profile_gets_the_packs_key_binds_and_the_players_own_settings() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "[Engine.Input]\nR=Reload\n[Engine.R6GameOptions]\nCharacterName=XX\nHUDShowReticule=False\nHUDShowWeaponInfo=False\n");
        put(&f.data, "overlay/Save/Profiles/user.ini", "[Engine.Input]\nR=Hold\n[Engine.R6GameOptions]\nCharacterName=Ding\nHUDShowWeaponInfo=False\n");
        import(&f, &not_asked).unwrap();
        let file = f.data.join("overlays/zombies/Save/Profiles/user.ini");
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            "[Engine.Input]\nR=Reload\n[Engine.R6GameOptions]\nCharacterName=Ding\nHUDShowReticule=True\nHUDShowWeaponInfo=False\n"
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

    /// Also one that was finished before the error.
    #[test]
    fn a_failed_import_leaves_no_new_profile_and_no_saves_of_the_player_go() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "binds");
        // Saves with no profile, from an earlier time.
        put(&f.data, "overlays/merc/Save/campaigns/me.cmp", "mine");
        let mut plan = plan_of(&f);
        let zombies = plan
            .layers
            .iter_mut()
            .find(|l| l.name == "zombies")
            .unwrap();
        zombies.files.last_mut().unwrap().rel = "Mods/Zombies.mod/Zombies.u".into();
        let answer = |n: &str| not_asked(n).into();
        let e = import_watched(plan, &f.data, &answer, &mut |_| true).unwrap_err();
        assert!(!e.stopped && e.made.is_empty(), "{e:?}");
        assert_eq!(ModProfile::list(&f.data), ["vanilla"]);
        assert!(folders(&f.data.join("mods")).is_empty());
        assert_eq!(
            read(f.data.join("overlays/merc/Save/campaigns/me.cmp")),
            "mine"
        );
        assert_eq!(folders(&f.data.join("overlays")).len(), 1);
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

    /// A second import with KEEP BOTH leaves a copy with the pack's files. The first profile is still
    /// another one, and still the one that gives way.
    #[test]
    fn replace_works_after_keep_both_and_loses_no_copy() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        put(&f.data, ZOMBIES_U, package(9, 5, 412, 300));
        put(&f.data, "overlays/zombies/Save/Plan/a.pln", "plan");
        let asked = std::cell::RefCell::new(Vec::new());
        let say = |answer| {
            let asked = &asked;
            move |n: &str| {
                asked.borrow_mut().push(n.to_string());
                answer
            }
        };
        let r = import(&f, &say(Newer::KeepBoth)).unwrap();
        assert_eq!(r.profiles, ["zombies (pack)"]);
        put(
            &f.data,
            "overlays/zombies (pack)/Save/Plan/b.pln",
            "other plan",
        );
        // With KEEP BOTH again, or SKIP, both are there already.
        for answer in [Newer::KeepBoth, Newer::Skip] {
            let before = tree(&f.data);
            let r = import(&f, &say(answer)).unwrap();
            assert_eq!((r.profiles.len(), r.bytes_copied), (0, 0));
            assert_eq!(tree(&f.data), before);
        }
        let r = import(&f, &say(Newer::Replace)).unwrap();
        assert_eq!(
            (r.profiles, r.bytes_copied),
            (vec!["zombies".to_string()], 0)
        );
        assert_eq!(*asked.borrow(), ["zombies"; 4]);
        let file_of = |name: &str| {
            let p = ModProfile::load(&f.data, name).unwrap();
            let layer = f.data.join("mods").join(p.layers.last().unwrap());
            fs::read(layer.join("Mods/Zombies/System/Zombies.u")).unwrap()
        };
        assert_eq!(file_of("zombies"), package(2, 5, 412, 300));
        assert_eq!(
            read(f.data.join("overlays/zombies/Save/Plan/a.pln")),
            "plan"
        );
        // The second one stays, with its saves.
        assert_eq!(file_of("zombies (pack)"), package(2, 5, 412, 300));
        let theirs = "overlays/zombies (pack)/Save/Plan/b.pln";
        assert_eq!(read(f.data.join(theirs)), "other plan");
        // The player's comes back with its own file.
        let back = restore(&f.data, &removed(&f.data)[0]).unwrap();
        assert_eq!(file_of(&back), package(9, 5, 412, 300));
        // And now the import finds the pack's.
        assert!(import(&f, &not_asked).unwrap().profiles.is_empty());
    }

    /// Only packages have a number that tells two versions of one size apart.
    #[test]
    fn a_file_of_the_same_size_with_other_bytes_is_another_one() {
        // In the pack, or in the player's folder.
        for in_pack in [true, false] {
            let f = packs();
            put(&f.pack, "Mods/Zombies/System/Zombies.int", "one");
            import(&f, &not_asked).unwrap();
            if in_pack {
                put(&f.pack, "Mods/Zombies/System/Zombies.int", "two");
            } else {
                put(
                    &f.data,
                    "mods/zombies/Mods/Zombies/System/Zombies.int",
                    "two",
                );
            }
            let look = look_at_pack(&f.data, &plan_of(&f)).unwrap();
            assert_eq!(look.mods[1].have, ModHave::Other("zombies".into()));
            assert_eq!(look.mods[0].have, ModHave::Same("merc".into()));
            // What a start or a page reads stays cheap: it does not say so.
            assert!(damaged(&f.data, "zombies").unwrap().is_empty());
            let r = import(&f, &|_| Newer::KeepBoth).unwrap();
            assert_eq!(r.profiles, ["zombies (pack)"]);
            let int = f
                .data
                .join("mods/zombies (pack)/Mods/Zombies/System/Zombies.int");
            assert_eq!(read(int), if in_pack { "two" } else { "one" });
        }
    }

    // ---- a stop

    fn import_until(
        f: &Packs,
        go_on: &dyn Fn(&Progress<'_>) -> bool,
    ) -> Result<ImportReport, SetupError> {
        import_watched(plan_of(f), &f.data, &|n| not_asked(n).into(), &mut |p| {
            go_on(&p)
        })
    }

    #[test]
    fn a_stop_while_the_saves_are_copied_makes_no_profile() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "binds");
        put(&f.pack, "Save/campaigns/big.cmp", vec![7; 9 << 20]);
        let overlays = f.data.join("overlays");
        let e = import_until(&f, &|_| !overlays.exists()).unwrap_err();
        assert!(e.stopped && e.made.is_empty(), "{e:?}");
        assert_eq!(ModProfile::list(&f.data), ["vanilla"]);
        assert_eq!(folders(&overlays), Vec::<PathBuf>::new());
        assert_eq!(import(&f, &not_asked).unwrap().profiles.len(), 2);
    }

    #[test]
    fn a_stop_after_the_last_file_publishes_no_profile() {
        let f = packs();
        let last = f.data.join("mods/zombies");
        let e = import_until(&f, &|_| !last.exists()).unwrap_err();
        assert!(e.stopped, "{e:?}");
        assert_eq!(e.made, ["merc"], "it was finished before");
        assert_eq!(ModProfile::list(&f.data), ["vanilla", "merc"]);
        assert!(!last.exists());

        // Nor does it put one in the place of the player's.
        import(&f, &not_asked).unwrap();
        newer_zombies(&f);
        let before = tree(&f.data);
        let last = f.data.join("mods/zombies (pack)");
        let e = import_watched(
            plan_of(&f),
            &f.data,
            &|_| Newer::Replace.into(),
            &mut |_| !last.exists(),
        );
        assert!(e.unwrap_err().stopped);
        assert_eq!(tree(&f.data), before);
    }

    #[test]
    fn a_stop_is_heard_while_files_are_compared() {
        let f = packs();
        put(&f.pack, "Mods/Zombies/Sounds/Long.wav", vec![7; 9 << 20]);
        import(&f, &not_asked).unwrap();
        let before = tree(&f.data);
        let calls = Cell::new(0);
        let count = |_: &Progress<'_>| {
            calls.set(calls.get() + 1);
            true
        };
        import_until(&f, &count).unwrap();
        let all = calls.get();
        assert!(all > 3, "also inside a large file: {all}");
        for n in 0..all {
            let left = Cell::new(n);
            let e = import_until(&f, &|_| left.replace(left.get().max(1) - 1) > 0);
            assert!(e.unwrap_err().stopped, "{n} of {all}");
            assert_eq!(tree(&f.data), before);
        }
    }

    // ---- the launcher deletes only what it made

    /// Another program, an older version or the player made a folder with such a name.
    #[test]
    fn a_layer_that_a_profile_uses_through_a_link_is_not_deleted() {
        let d = two_profiles();
        let data = d.path();
        put(data, "mods/.legacy.importing/System/A.u", "mine");
        link_dir(
            &data.join("mods/.legacy.importing"),
            &data.join("mods/legacy"),
        );
        profile("old", &["legacy"]).save(data).unwrap();
        purge_old(data, at_day(0));
        assert_eq!(read(data.join("mods/legacy/System/A.u")), "mine");
    }

    #[test]
    fn a_start_deletes_nothing_in_a_game_folder_that_mods_leads_into() {
        let d = tempfile::tempdir().unwrap();
        let (game, data) = (d.path().join("game"), d.path().join("data"));
        put(&game, "System/Core.u", "core");
        put(&game, "Mods/.refreshing/mine.txt", "mine");
        fs::create_dir(&data).unwrap();
        link_dir(&game.join("Mods"), &data.join("mods"));
        let before = tree(&game);
        purge_old(&data, at_day(0));
        assert_eq!(tree(&game), before);
        assert!(!data.join("game.lock").exists(), "nothing is written");
    }

    #[test]
    fn a_replacement_leaves_a_backup_with_a_name_like_its_own_alone() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        profile(".zombies.new", &["ce-base"]).save(&f.data).unwrap();
        let backup = "overlays/.zombies 2.new/Save/campaigns/me.cmp";
        put(&f.data, backup, "saves");
        newer_zombies(&f);
        let r = import(&f, &|_| Newer::Replace).unwrap();
        assert_eq!(r.profiles, ["zombies"]);
        assert_eq!(read(f.data.join(backup)), "saves");
    }

    #[test]
    fn an_old_removed_profile_that_stays_says_which_file_is_in_the_way() {
        for broken in [
            "mod-profiles/broken.json",
            "removed-profiles/1-1/entry.json",
        ] {
            let d = two_profiles();
            let data = d.path();
            remove(data, "merc", false, at_day(0)).unwrap();
            put(data, broken, "{");
            let ours = left_by_us(data.join("mods"), ".x.importing");
            purge_old(data, at_day(30));
            assert!(ours.exists(), "that profile may use it");
            assert_eq!(blocked_by(data, at_day(30)), None, "nothing is due yet");
            purge_old(data, at_day(31));
            assert_eq!(removed(data).len(), 1);
            assert_eq!(blocked_by(data, at_day(31)), Some(data.join(broken)));
            fs::remove_file(data.join(broken)).unwrap();
            assert_eq!(blocked_by(data, at_day(31)), None);
            purge_old(data, at_day(31));
            assert!(removed(data).is_empty() && !ours.exists());
        }
    }

    // ---- the name of our file

    /// A pack that was made of a half-made copy: our file is no mod file, whatever its case, and
    /// a folder of that name would be in its way.
    #[test]
    fn an_import_and_a_repair_never_take_a_file_with_the_name_of_ours() {
        let f = packs();
        for file in [
            ".open-r63-staging",
            "Maps/.Open-R63-Staging",
            "Mods/Zombies/System/.open-r63-staging",
            "Mods/Merc/.OPEN-R63-STAGING/a.u",
            "Mods/NoMod/.open-r63-staging",
            "Save/Plan/.open-r63-staging",
        ] {
            put(&f.pack, file, "");
        }
        put(&f.pack, "Maps/a.rsm", "map");
        let ect = f.pack.with_file_name("ect");
        let files = ect.join("StandaloneFiles/VanillaVersion");
        put(&files, "System/ECT_Main.u", "ect");
        put(&files, ".open-r63-staging", "");
        import_choosing(
            plan_import(&f.pack, &f.game, Some(&ect)).unwrap(),
            &f.data,
            &not_asked,
        )
        .unwrap();
        let ours = |t: Tree| -> Vec<PathBuf> {
            let found = |p: &PathBuf| {
                p.to_string_lossy()
                    .to_lowercase()
                    .contains(".open-r63-staging")
            };
            t.into_keys().filter(found).collect()
        };
        assert!(ours(tree(&f.data)).is_empty());
        assert!(f.data.join("mods/ce-base/Maps/a.rsm").exists());
        // An earlier version could write it down.
        let mods = f.data.join("mods");
        let mut record = SourceRecord::read(&mods, "ce-base").unwrap();
        record.files.push(SourceFile {
            path: ".open-r63-staging".into(),
            from: None,
            id: FileId::read(&f.pack.join(".open-r63-staging")).unwrap(),
        });
        record.write(&mods, "ce-base").unwrap();
        assert!(damaged(&f.data, "zombies").unwrap().is_empty());
        repair(&f.data, "zombies").unwrap();
        assert!(ours(tree(&f.data)).is_empty());
    }

    // ---- stop, up to the replacement

    #[test]
    fn a_stop_during_or_after_the_save_copy_of_a_replacement_replaces_nothing() {
        for (seen, size) in [("Plan", 9 << 20), ("Profiles/user.ini", 5)] {
            let f = packs();
            import(&f, &not_asked).unwrap();
            put(&f.data, "overlays/zombies/Save/Plan/a.pln", vec![7; size]);
            put(&f.data, "overlays/zombies/Save/Profiles/user.ini", "binds");
            newer_zombies(&f);
            let before = tree(&f.data);
            let copy = f.data.join("overlays/.zombies.new/Save").join(seen);
            let e = import_watched(
                plan_of(&f),
                &f.data,
                &|_| Newer::Replace.into(),
                &mut |_| !copy.exists(),
            );
            assert!(e.expect_err(seen).stopped);
            assert_eq!(tree(&f.data), before, "{seen}");
        }
    }

    // ---- files that cannot be read

    #[test]
    fn a_repair_leaves_a_file_that_cannot_be_read_where_it_is() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let before = tree(&f.data);
        // Of the player and of the pack; a package and another file.
        for file in [
            f.data.join(ZOMBIES_U),
            f.data.join("mods/ce-base/System/New.int"),
            f.pack.join("System/New.int"),
        ] {
            unreadable(&file, || {
                let Err(RepairError::Io(e)) = repair(&f.data, "zombies") else {
                    panic!("{}", file.display())
                };
                assert!(names(&e, &file), "{e}");
            });
            assert_eq!(tree(&f.data), before);
        }
    }

    #[test]
    fn a_mod_file_that_cannot_be_read_is_not_another_one() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        let before = tree(&f.data);
        for file in [ZOMBIES_U, "mods/ce-base/System/New.int"].map(|p| f.data.join(p)) {
            unreadable(&file, || {
                assert!(damaged(&f.data, "zombies").is_err());
                let e = import(&f, &|n| panic!("asked about {n}")).unwrap_err();
                assert!(names(&e, &file), "{e}");
            });
            assert_eq!(tree(&f.data), before);
        }
    }

    // ---- names of restored profiles

    #[test]
    fn a_restored_profile_gets_a_name_that_every_system_can_hold() {
        let long = "x".repeat(210);
        for name in ["CON.foo", "nul", "a?b", &long, "campaign."] {
            // On Windows no profile can have most of them.
            if cfg!(windows) && name != "campaign." {
                continue;
            }
            let d = two_profiles();
            let data = d.path();
            profile(name, &["base"]).save(data).unwrap();
            put(
                data,
                &format!("overlays/{name}/Save/campaigns/me.cmp"),
                "saves",
            );
            for _ in 0..2 {
                remove(data, name, false, at_day(0)).unwrap();
                let got = restore(data, &removed(data)[0]).unwrap();
                assert_eq!(check_name(&got), Ok(()), "{got}");
                let saves = data
                    .join("overlays")
                    .join(&got)
                    .join("Save/campaigns/me.cmp");
                assert_eq!(read(saves), "saves");
                // Another one of the old name.
                profile(name, &["base"]).save(data).unwrap();
                put(
                    data,
                    &format!("overlays/{name}/Save/campaigns/me.cmp"),
                    "saves",
                );
            }
        }
    }

    // ---- names that Windows reads as another one

    #[test]
    fn a_profile_whose_saves_are_another_ones_is_neither_moved_nor_removed() {
        let d = two_profiles();
        let data = d.path();
        profile("zombies.", &["base"]).save(data).unwrap();
        // What Windows does with the dot, this link does here.
        #[cfg(unix)]
        link_dir(
            &data.join("overlays/zombies"),
            &data.join("overlays/zombies."),
        );
        let before = tree_with_links(data);
        let e = remove(data, "zombies.", true, at_day(0)).unwrap_err();
        assert!(e.contains("zombies") && e.contains("Rename"), "{e}");
        assert!(matches!(
            rename(data, "zombies.", "mine"),
            Err(RenameError::Io(_))
        ));
        assert_eq!(tree_with_links(data), before);
        // It is listed and plays all the same, and the other one is free to go.
        assert!(
            ModProfile::load(data, "zombies.")
                .unwrap()
                .resolve(data)
                .is_ok()
        );
        rename(data, "zombies", "undead").unwrap();
        #[cfg(unix)]
        unlink_dir(&data.join("overlays/zombies."));
        rename(data, "zombies.", "mine").unwrap();
    }

    /// The names of all there is, links too, without following them.
    fn tree_with_links(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in fs::read_dir(d).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    todo.push(e.path());
                }
                out.push(e.path());
            }
        }
        out.sort();
        out.retain(|p| !p.ends_with("game.lock"));
        out
    }

    #[test]
    fn a_new_profile_never_gets_a_name_that_windows_reads_as_another() {
        let d = two_profiles();
        let data = d.path();
        profile("undead.", &["base"]).save(data).unwrap();
        assert_eq!(rename(data, "merc", "undead"), Err(RenameError::NameTaken));
        // One that was removed with such a name comes back with a good one.
        remove(data, "undead.", false, at_day(0)).unwrap();
        let back = restore(data, &removed(data)[0]).unwrap();
        assert_eq!(check_name(&back), Ok(()), "{back}");

        // The pack's copy cannot take the place of one, nor share its folder.
        let f = packs();
        import(&f, &not_asked).unwrap();
        for dir in ["mod-profiles", "overlays"] {
            fs::create_dir_all(f.data.join(dir)).unwrap();
        }
        fs::remove_file(f.data.join("mod-profiles/zombies.json")).unwrap();
        profile("zombies.", &["base"]).save(&f.data).unwrap();
        newer_zombies(&f);
        let before = files_of(&f.data.join("mod-profiles"));
        let r = import(&f, &|_| Newer::Replace).unwrap();
        assert!(r.profiles.is_empty() && r.not_made.len() == 1, "{r:?}");
        assert_eq!(files_of(&f.data.join("mod-profiles")), before);
        let r = import(&f, &|_| Newer::KeepBoth).unwrap();
        assert_eq!(r.profiles, ["zombies. (pack)"]);
    }

    // ---- what the launcher shows of an import

    fn plan_of(f: &Packs) -> ImportPlan {
        plan_import(&f.pack, &f.game, None).unwrap()
    }

    #[test]
    fn the_look_at_a_pack_says_what_the_import_will_do_and_changes_nothing() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "binds");
        let look = |f: &Packs| {
            let before = tree(&f.data);
            let look = look_at_pack(&f.data, &plan_of(f)).unwrap();
            assert_eq!(tree(&f.data), before);
            look
        };
        let short = |l: &PackLook| {
            let m = l.mods.iter();
            m.map(|m| (m.name.clone(), m.have.clone(), m.amount.files))
                .collect::<Vec<_>>()
        };
        let new = |n: &str| (n.to_string(), ModHave::Nothing, 2);
        let l = look(&f);
        assert_eq!(short(&l), [new("merc"), new("zombies")]);
        // Two files each, two of the base, and the key binds for both.
        let binds = 2 * "binds".len() as u64;
        assert_eq!(l.to_copy.files, 2 + 2 + 2 + 2);
        let bytes = l.mods.iter().map(|m| m.amount.bytes).sum::<u64>();
        assert_eq!(l.to_copy.bytes, bytes + 300 + 4 + binds);

        import(&f, &not_asked).unwrap();
        rename(&f.data, "merc", "Mine").unwrap();
        newer_zombies(&f);
        let l = look(&f);
        assert_eq!(l.mods[0].have, ModHave::Same("Mine".into()));
        assert_eq!(l.mods[1].have, ModHave::Other("zombies".into()));
        assert_eq!((l.to_copy.files, l.others()), (2 + 1, vec!["zombies"]));

        // A removed profile can come back this way.
        remove(&f.data, "Mine", false, SystemTime::now()).unwrap();
        assert_eq!(look(&f).mods[0].have, ModHave::Nothing);
    }

    /// The player reads the name before the import, and gets it or nothing.
    #[test]
    fn the_second_profile_gets_the_name_that_was_shown() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        newer_zombies(&f);
        import(&f, &|_| Newer::KeepBoth).unwrap();
        put(&f.pack, "Mods/Zombies/System/Zombies.u", package(4, 5, 412, 300));
        let shown = look_at_pack(&f.data, &plan_of(&f)).unwrap().mods[1].beside.clone();
        let answer = |_: &str| Answer { newer: Newer::KeepBoth, name: shown.clone() };
        let start = || import_watched(plan_of(&f), &f.data, &answer, &mut |_| true).unwrap();
        // Another program takes it first.
        let taken = f.data.join("overlays").join(shown.as_deref().unwrap_or("none"));
        let was_there = taken.exists();
        fs::create_dir_all(&taken).unwrap();
        let before = tree(&f.data);
        let r = start();
        let why = r
            .not_made
            .first()
            .map(|n| n.why.clone())
            .unwrap_or_default();
        assert_eq!(
            (r.profiles, was_there),
            (vec![], false),
            "it is not renamed"
        );
        assert_eq!(r.not_made[0].name, "zombies");
        assert!(why.contains("Zombies (pack 2)"), "{why}");
        assert_eq!(tree(&f.data), before);
        fs::remove_dir(&taken).unwrap();
        assert_eq!(start().profiles, [shown.clone().unwrap()]);
        assert_eq!(shown.as_deref(), Some("zombies (pack 2)"));
    }

    #[test]
    fn the_look_says_what_a_skipped_mod_saves_and_which_files_are_there() {
        let f = packs();
        let look = || look_at_pack(&f.data, &plan_of(&f)).unwrap();
        // Two files of the base, which both need, and two of each.
        let without = |l: &PackLook, n: &[&str]| l.to_copy_without(n).files;
        let l = look();
        assert_eq!(l.to_copy.files, 6);
        assert_eq!([without(&l, &["merc"]), without(&l, &["merc", "zombies"])], [4, 0]);
        let there = |l: &PackLook| l.mods.iter().map(|m| m.there).collect::<Vec<_>>();
        assert_eq!(there(&l), [false, false]);
        import(&f, &not_asked).unwrap();
        newer_zombies(&f);
        // The profile is gone, its layer is not.
        fs::remove_file(f.data.join("mod-profiles/merc.json")).unwrap();
        let l = look();
        assert_eq!(l.mods[0].have, ModHave::Nothing);
        assert_eq!(there(&l), [true, false]);
        assert_eq!((l.to_copy.files, without(&l, &["zombies"])), (2, 0));
    }

    #[test]
    fn the_look_says_how_much_of_a_mod_are_saves() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "binds");
        let l = look_at_pack(&f.data, &plan_of(&f)).unwrap();
        let saves: Vec<_> = l.mods.iter().map(|m| (m.saves.files, m.saves.bytes)).collect();
        assert_eq!(saves, [(1, 5), (1, 5)]);
    }

    #[test]
    fn a_rename_keeps_the_last_played_profile() {
        let d = two_profiles();
        let mut s = SetupState::new(PathBuf::from("/game"));
        s.last_profile = Some("zombies".into());
        s.save(d.path()).unwrap();
        rename(d.path(), "merc", "other").unwrap();
        rename(d.path(), "zombies", "mine").unwrap();
        let last = SetupState::load(d.path()).unwrap().last_profile;
        assert_eq!(last.as_deref(), Some("mine"));
    }

    #[test]
    fn an_import_tells_how_far_it_is_and_keeps_finished_profiles_when_it_is_stopped() {
        let f = packs();
        put(&f.pack, "Save/Profiles/user.ini", "binds");
        let total = look_at_pack(&f.data, &plan_of(&f)).unwrap().to_copy;
        let mut last = Vec::new();
        import_watched(plan_of(&f), &f.data, &|n| not_asked(n).into(), &mut |p| {
            // While it looks at what is there, it does not know yet.
            if p.files == 0 {
                return true;
            }
            // All but the key binds of both.
            assert_eq!((p.files + 2, p.bytes + 10), (total.files, total.bytes));
            last.push((p.layer.to_string(), p.bytes_done));
            true
        })
        .unwrap();
        assert_eq!(last.last().unwrap().1 + 10, total.bytes, "{last:?}");
        assert!(last.iter().any(|(l, _)| l == "ce-base"), "{last:?}");

        let f = packs();
        // Stopped in the middle of the second mod's layer.
        let mut mods = Vec::new();
        let e = import_watched(plan_of(&f), &f.data, &|n| not_asked(n).into(), &mut |p| {
            if !["", "ce-base"].contains(&p.layer) && !mods.contains(&p.layer.to_string()) {
                mods.push(p.layer.to_string());
            }
            mods.len() < 2
        })
        .unwrap_err();
        assert!(e.stopped && !e.full, "{e:?}");
        assert_eq!(e.made, [mods[0].clone()]);
        let names = ModProfile::list(&f.data);
        assert_eq!(names, ["vanilla".to_string(), mods[0].clone()]);
        let left = folders(&f.data.join("mods"));
        let left: Vec<String> = left.iter().map(|d| file_name(d)).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(!left.contains(&mods[1]), "the unfinished one is gone");
        // The next import goes on from there.
        let r = import(&f, &not_asked).unwrap();
        assert_eq!((r.profiles, r.kept_profiles), (vec![mods[1].clone()], vec![mods[0].clone()]));
    }

    #[test]
    fn the_report_has_the_names_that_the_layers_really_got() {
        let f = packs();
        for name in ["smart-target", "ect-fix"] {
            put(&f.pack, &format!("Mods/{name}.mod"), format!("m_szKeyword={name}\n"));
            put(&f.pack, &format!("Mods/{name}/System/{name}x.u"), package(4, 5, 412, 300));
        }
        // A layer of the player's has the name that the plan gives.
        put(&f.data, "mods/smart-target-2/System/Mine.u", "mine");
        let plan = || plan_of(&f).without_built_in_names();
        let r = import_choosing(plan(), &f.data, &not_asked).unwrap();
        let to: Vec<&str> = r.renamed.iter().map(|r| &*r.to).collect();
        for t in &to {
            assert!(r.layers.iter().any(|l| l == t), "{t} of {:?}", r.layers);
        }
        assert!(to.contains(&"smart-target-2 (pack)"), "{to:?}");
        assert!(to.contains(&"ect-fix-2"), "{to:?}");
        // Nothing is copied the second time, so nothing has another name.
        let r = import_choosing(plan(), &f.data, &not_asked).unwrap();
        assert_eq!(r.renamed, []);
    }

    #[test]
    fn what_a_profile_is_made_of() {
        let f = packs();
        import(&f, &not_asked).unwrap();
        SetupState::new(f.game.clone()).save(&f.data).unwrap();
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        p.layers.push("smart-target".into());
        put(&f.data, "mods/by-hand/System/A.u", "four");
        p.layers.push("by-hand".into());
        let made = parts(&f.data, &p);
        let short: Vec<_> = made.iter().map(|m| (&*m.layer, m.amount.files)).collect();
        assert_eq!(short, [("ce-base", 2), ("zombies", 2), ("by-hand", 1)]);
        assert_eq!(made[2].amount.bytes, 4);
        assert_eq!(made[2].from, None);
        let from = made[1].from.as_ref().unwrap();
        assert_eq!((&from.folder, from.is_game), (&f.pack, false));
    }

    #[test]
    fn a_removed_profile_says_what_of_the_players_it_has() {
        let d = two_profiles();
        put(d.path(), "overlays/zombies/ScreenShots/a.bmp", "x");
        let before = saves_in(&d.path().join("overlays/zombies"));
        assert_eq!(before.other, 1, "{before:?}");
        put(d.path(), "overlays/zombies/Save/Plan/Peaks/More.PLN", "x");
        put(d.path(), "overlays/zombies/Save/Plan/Peaks/notes.txt", "x");
        remove(d.path(), "zombies", false, SystemTime::now()).unwrap();
        let r = &removed(d.path())[0].saves;
        assert_eq!((r.plans, r.other), (2, before.other + 1));
        assert_eq!((r.campaigns, r.key_binds), (1, true), "{r:?}");
    }

    /// What a link leads to stays, so it is not among what would be deleted.
    #[test]
    fn a_removed_profile_does_not_count_what_a_link_leads_to() {
        let d = two_profiles();
        let save = d.path().join("overlays/zombies/Save");
        for n in 0..3 {
            put(d.path(), &format!("elsewhere/{n}.pln"), "x");
        }
        put(d.path(), "elsewhere/user.ini", "x");
        for (part, to) in [("Plan", "elsewhere"), ("Profiles", "elsewhere")] {
            std::fs::remove_dir_all(save.join(part)).unwrap();
            link_dir(&d.path().join(to), &save.join(part));
        }
        remove(d.path(), "zombies", false, SystemTime::now()).unwrap();
        let r = &removed(d.path())[0].saves;
        assert_eq!((r.plans, r.campaigns, r.key_binds), (0, 1, false), "{r:?}");
        assert_eq!(r.other, 2, "the two links");
    }
}
