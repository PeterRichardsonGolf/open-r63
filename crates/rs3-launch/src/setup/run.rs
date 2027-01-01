//! The setup run: checks the game folder, makes one mod profile per mod found in it, offers to
//! import a Community Edition pack folder found next to it, copies the player's saves and key
//! binds into the profiles' overlays, asks for Steam's Verify when stock files changed, and
//! remembers what it found.
//!
//! Setup never writes inside the game folder or a pack folder: it copies out of them only, and it
//! refuses a data folder inside either.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::check::{CheckError, FolderReport, check_game, classify, ini_text};
use super::copy::{CopyReport, Meter, child_ci, free_space, save_in};
use super::state::{Scan, SetupState, normalise_game_path, scan_folder, strip_verbatim};
use super::stocklist::StockList;
use crate::devenv::how_to_use_a_copy;
use crate::launcher::profiles::{
    Newer, Refresh, SourceRecord, begin, import_watched, is_half_refreshed, remove_layer, same_name,
};
use crate::devenv::{OldSaves, migrate_legacy_while};
use crate::modimport::{
    GameFolderRef, ImportPlan, ImportReport, PlannedLayer, Renamed, StockListRef, copy_layer,
    copy_save, ext_skipped, import_metered, layer_dir, pack_guard, plan_checked, plan_import_with,
};
use crate::modprofile::ModProfile;

pub use super::copy::Progress;

/// A question setup asks the player. The answer is yes (`true`) or no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// A Community Edition pack folder was found here: make mod profiles from it?
    ImportPack(PathBuf),
    /// Stock files were changed or mods were copied into the game folder: run Steam's "Verify
    /// integrity of game files", then answer. Yes means the player says they ran it.
    VerifyInSteam,
    /// Setup made this mod profile earlier: refresh its mod files from the folder? Its overlay
    /// (saves, key binds) is kept either way.
    RefreshMod(String),
}

/// What a setup run did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupReport {
    /// The game folder's files that are not stock (after Steam's Verify, when the player ran it).
    pub folder: FolderReport,
    pub profiles_made: Vec<String>,
    pub profiles_refreshed: Vec<String>,
    /// The saves and key binds copied into the overlays, and those left as they were.
    pub copies: CopyReport,
    /// The questions asked, in order.
    pub asks: Vec<Ask>,
    pub vanilla_ready: bool,
    /// Bytes of mod files copied into mod layers (a modded game folder can mean about a gigabyte).
    pub layer_bytes: u64,
    /// Pack folders whose import failed, with the reason. The rest of setup went on.
    pub pack_errors: Vec<(PathBuf, String)>,
    /// Profiles of this run's imports that use a layer already in the data folder, which the
    /// import left as it was (made by an earlier setup, another source or the player), with
    /// those layers.
    pub on_kept_layers: Vec<(String, Vec<String>)>,
    /// The saves of the old `.run/overlay` were moved into vanilla's overlay first.
    pub legacy_moved: bool,
    /// What to tell the player about files that stayed there.
    pub old_saves: Option<String>,
    /// Stock files still changed after the player said Steam's Verify ran.
    pub verify_left: Vec<String>,
    /// Profiles made from a pack folder while vanilla is not ready: they run on top of a game
    /// folder Steam has not verified yet.
    pub pack_profiles_unverified: Vec<String>,
    /// Profiles that were not made because the player renamed or removed them after an earlier
    /// setup made them. An import brings them back.
    pub left_out: Vec<String>,
    /// What the mods of [`Self::left_out`] call themselves, by their names in there.
    pub titles: BTreeMap<String, String>,
    /// The mods of a pack whose layer has another name than the mod.
    pub renamed: Vec<Renamed>,
}

/// Why a setup run did not get to its end. Mod profiles that were finished are kept, and the next
/// run goes on after them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupError {
    pub text: String,
    /// The copy was told to stop.
    pub stopped: bool,
    /// The drive of the player data folder is full.
    pub full: bool,
    /// The mod layer whose copy did not end.
    pub layer: Option<String>,
    /// The files of the game folder or the pack that could not be read.
    pub unread: Vec<PathBuf>,
    /// The mod profiles that this run made before.
    pub made: Vec<String>,
    /// The files of mod profiles are half refreshed. The next start puts them right.
    pub half_refreshed: bool,
    /// Nothing is known about how it ended: the launcher made an error of its own.
    pub lost: bool,
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl From<String> for SetupError {
    fn from(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}

/// What of a setup a run does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part<'a> {
    /// The game folder, then the pack folders beside it.
    All,
    /// The game folder only. Pack folders are neither asked about nor remembered as declined.
    Folder,
    /// This pack folder only.
    Pack(&'a Path),
}

/// The check's result in plain words for the player.
pub fn check_error_text(e: &CheckError) -> String {
    match e {
        CheckError::NotAGameFolder => "This folder is not a Rainbow Six 3 install.".into(),
        CheckError::WrongVersion { found } => {
            format!("This is not version 1.60 (build 412), which Open-R63 needs: {found}.")
        }
        CheckError::Missing(files) => format!("These files are missing: {}.", files.join(", ")),
        CheckError::Unreadable(why) => format!("Something cannot be read: {why}."),
    }
}

/// The game folder a launch uses, and what setup remembered about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGame {
    pub game_dir: PathBuf,
    /// Game paths no profile sees (lowercase, `/`, relative to the game folder).
    pub hidden_game_paths: HashSet<String>,
    /// The vanilla profile can run from the folder.
    pub vanilla_ready: bool,
    /// The folder's files changed since setup looked at it (mods added or a Steam update).
    pub folder_changed: bool,
}

/// Whether two paths name the same folder (both must exist).
fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => strip_verbatim(&a) == strip_verbatim(&b),
        _ => false,
    }
}

/// The game folder for a launch: `arg` when given (taken as it is: nothing hidden, vanilla can
/// run, unless it is the folder setup remembered), else the folder setup remembered in the data
/// folder `data` with what it found there, else `./game`. A remembered state that cannot be read,
/// or whose folder is gone, is an error.
pub fn resolve_game(arg: Option<&Path>, data: &Path) -> Result<ResolvedGame, String> {
    let state = SetupState::load(data);
    if let Some(game) = arg {
        if let Some(s) = state
            && same_folder(game, &s.game_dir)
        {
            return Ok(ResolvedGame { game_dir: game.to_path_buf(), ..from_state(s) });
        }
        return Ok(ResolvedGame {
            game_dir: game.to_path_buf(),
            hidden_game_paths: HashSet::new(),
            vanilla_ready: true,
            folder_changed: false,
        });
    }
    if let Some(s) = state {
        if !s.game_dir.is_dir() {
            return Err(format!("The game folder `{}` is gone: run `rs3 setup` again.", s.game_dir.display()));
        }
        return Ok(from_state(s));
    }
    let path = SetupState::path(data);
    if path.exists() {
        return Err(format!("{} cannot be read: run `rs3 setup` again.", path.display()));
    }
    Ok(ResolvedGame {
        game_dir: PathBuf::from("game"),
        hidden_game_paths: HashSet::new(),
        vanilla_ready: true,
        folder_changed: false,
    })
}

/// What setup remembered, with the native code added to the folder since then hidden too.
fn from_state(s: SetupState) -> ResolvedGame {
    let now = scan_folder(&s.game_dir).ok();
    let folder_changed = now.as_ref() != Some(&s.scan);
    let mut hidden: HashSet<String> = s.hidden_game_paths.iter().map(|p| normalise_game_path(p)).collect();
    if let Some(now) = &now {
        hidden.extend(new_natives(&s.scan, now));
    }
    let changed = |now| !stock_changed_since(&s, now, &StockList::load_builtin()).is_empty();
    let vanilla_ready = s.vanilla_ready && !now.as_ref().is_some_and(changed);
    ResolvedGame {
        game_dir: s.game_dir,
        hidden_game_paths: hidden,
        vanilla_ready,
        folder_changed,
    }
}

/// The game's own files that changed since setup and are not as Steam ships them. The files are
/// read only when one of them has another size or time in `now`, the scan of the folder.
pub fn stock_changed_since(s: &SetupState, now: &Scan, stock: &StockList) -> Vec<String> {
    let touched = |rel: &String| s.scan.get(rel) != now.get(rel);
    // No scan to compare with: nothing can be told changed.
    if s.scan.is_empty() || !now.keys().any(|k| touched(k) && stock.get(k).is_some()) {
        return Vec::new();
    }
    let mut changed = classify(&s.game_dir, stock)
        .map(|r| r.changed)
        .unwrap_or_default();
    changed.retain(touched);
    changed
}

/// The files of `now` that are not in `then` and are native code (`.dll`, `.asi`), or share a
/// name (stem) with such a file, or are a known loader's settings beside one, normalised as the
/// hidden set keys them. Files `then` already had are stock or hidden by setup already.
pub(crate) fn new_natives(then: &Scan, now: &Scan) -> Vec<String> {
    // No scan to compare with: nothing can be told new (and the stock files must stay seen).
    if then.is_empty() {
        return Vec::new();
    }
    let old: HashSet<String> = then.keys().map(|k| normalise_game_path(k)).collect();
    let new: Vec<String> = now.keys().map(|k| normalise_game_path(k)).filter(|k| !old.contains(k)).collect();
    let natives: Vec<&String> =
        new.iter().filter(|k| k.ends_with(".dll") || k.ends_with(".asi")).collect();
    let stems: HashSet<&str> = natives.iter().map(|k| super::check::stem_of(k)).collect();
    let companions: HashSet<String> = natives.iter().flat_map(|k| super::check::loader_companions(k)).collect();
    new.iter()
        .filter(|k| stems.contains(super::check::stem_of(k)) || companions.contains(*k))
        .cloned()
        .collect()
}

/// The game paths no profile sees: the added files and the native code Open-R63 does not use,
/// normalised and sorted.
fn hidden_paths(folder: &FolderReport) -> Vec<String> {
    let hidden: BTreeSet<String> =
        folder.added.iter().chain(&folder.unused_natives).map(|p| normalise_game_path(p)).collect();
    hidden.into_iter().collect()
}

/// The profile made from a game folder whose changes come with no added `Mods/*.mod`.
pub const MODDED: &str = "modded";

/// The prefix of the layers made from the game folder itself, so they never share a name with a
/// pack folder's layers.
pub const STEAM_PREFIX: &str = "steam-";

/// The plan's layer names (and the profiles' references to them) with [`STEAM_PREFIX`].
fn steam_layers(mut plan: ImportPlan) -> ImportPlan {
    for l in &mut plan.layers {
        l.name = format!("{STEAM_PREFIX}{}", l.name);
    }
    for p in &mut plan.profiles {
        for l in &mut p.layers {
            *l = format!("{STEAM_PREFIX}{l}");
        }
    }
    plan
}

/// `p` made absolute and canonical as far as it exists, with the rest of it appended.
pub(crate) fn canonical_lenient(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf())
    };
    loop {
        if let Ok(mut c) = at.canonicalize() {
            for r in rest.iter().rev() {
                c.push(r);
            }
            return strip_verbatim(&c);
        }
        match (at.file_name().map(|n| n.to_os_string()), at.parent().map(Path::to_path_buf)) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                at = parent;
            }
            _ => return strip_verbatim(p),
        }
    }
}

/// The folders in the data folder that may be links to another drive, and that a launcher writes in.
const LINKED: [&str; 2] = ["mods", "overlays"];

/// Refuses a data folder that is the game folder or one of `others` (packs, ECT), or inside one:
/// setup never writes into a folder it copies from. The same for its [`LINKED`] folders.
pub fn guard_data(data: &Path, game: &Path, others: &[PathBuf]) -> Result<(), String> {
    for part in std::iter::once(None).chain(LINKED.map(Some)) {
        let real = canonical_lenient(&part.map_or_else(|| data.to_path_buf(), |p| data.join(p)));
        if real.starts_with(canonical_lenient(game)) {
            return Err(refuse_place(data, part, "game folder", game));
        }
        for other in others {
            if real.starts_with(canonical_lenient(other)) {
                return Err(refuse_place(data, part, "pack folder", other));
            }
        }
    }
    guard_place(data)
}

/// Refuses a data folder that is in any game folder, known or not, or with a [`LINKED`] folder that
/// leads into one. Ask this before anything is written or deleted there.
pub fn guard_place(data: &Path) -> Result<(), String> {
    guard_data_place(data)?;
    LINKED
        .iter()
        .try_for_each(|part| match game_around(&data.join(part)) {
            Some(game) => Err(refuse_place(data, Some(part), "game folder", &game)),
            None => Ok(()),
        })
}

/// The data folder part of [`guard_place`]: enough for a start, which writes nothing in the others.
pub fn guard_data_place(data: &Path) -> Result<(), String> {
    match game_around(data) {
        Some(game) => Err(refuse_place(data, None, "game folder", &game)),
        None => Ok(()),
    }
}

/// `part` is one of the [`LINKED`] folders; `None` is the data folder itself.
fn refuse_place(data: &Path, part: Option<&str>, what: &str, folder: &Path) -> String {
    let refuse = |name: &str, at: &Path| {
        format!(
            "The {name} folder {} is inside the {what} {}, and Open-R63 never writes there.",
            at.display(),
            folder.display()
        )
    };
    match part {
        Some(name) => format!(
            "{} Make it a link to a folder outside it.",
            refuse(name, &data.join(name))
        ),
        // No launcher opens now, so the message has the whole way.
        None => format!(
            "{} To keep the saves and mod profiles in it, first copy the whole folder to a place \
             outside the game. Then {}, and start again.",
            refuse("data", data),
            how_to_use_a_copy()
        ),
    }
}

/// Refuses an overlay that is the game folder, or in one: its files would be written there. The same
/// for each link in it, to a folder or a file: the start and the game write through those.
pub fn guard_overlay(overlay: &Path, game: &Path) -> Result<(), String> {
    let game = canonical_lenient(game);
    let check = |what: &str, at: &Path, real: &Path| {
        let around = if canonical_lenient(real).starts_with(&game) { Some(game.clone()) } else { led_into(real) };
        around.map_or(Ok(()), |game| Err(refuse_write(what, at, &game)))
    };
    check("overlay", overlay, overlay)?;
    let mut folders = vec![overlay.to_path_buf()];
    while let Some(dir) = folders.pop() {
        // What cannot be read holds no link that anything is written through.
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (at, kind) = (e.path(), e.file_type());
            if kind.as_ref().is_ok_and(|k| k.is_symlink()) {
                // A link to nothing has no real name yet, but the file would be made there.
                let to = std::fs::read_link(&at).map_or_else(|_| at.clone(), |to| at.with_file_name("").join(to));
                check("overlay's link", &at, if at.exists() { &at } else { &to })?;
            } else if kind.is_ok_and(|k| k.is_dir()) {
                folders.push(at);
            }
        }
    }
    // Links in a folder that is linked are not looked for, but the game always writes this file.
    crate::keys::start::user_ini(overlay)
        .map_or(Ok(()), |ini| refuse_game_file(overlay, &ini, &game).map_err(|e| e.to_string()))
}

/// An error when `dir` is, or would be, in a game folder: for what writes in a folder that may be a link.
pub(crate) fn refuse_game(what: &str, dir: &Path) -> std::io::Result<()> {
    led_into(dir).map_or(Ok(()), |game| Err(std::io::Error::other(refuse_write(what, dir, &game))))
}

/// An error when writing `file`, which is below `root`, a folder of our own, would write in `game` or in another
/// game folder. A link anywhere on the way can lead there, also one in a folder that is a link itself. What `root`
/// has of a game counts for nothing, as in [`led_into`].
pub(crate) fn refuse_game_file(root: &Path, file: &Path, game: &Path) -> std::io::Result<()> {
    let (own, game) = (canonical_lenient(root), canonical_lenient(game));
    // A link to nothing has no real name yet, but the file would be made there.
    let to = std::fs::read_link(file).map_or_else(|_| file.to_path_buf(), |to| file.with_file_name("").join(to));
    let around = |at: &Path| {
        if canonical_lenient(at).starts_with(&game) { Some(game.clone()) } else { game_around(at).filter(|g| *g != own) }
    };
    let folder = file.parent().unwrap_or(root);
    let found = [folder, file, &to].into_iter().find_map(around).or_else(|| led_into(root));
    found.map_or(Ok(()), |game| Err(std::io::Error::other(refuse_write("file", file, &game))))
}

/// The game folder that writing in `dir` would write in. A folder of our own is none, whatever is in it: an
/// overlay or a layer can have a `system/Core.u` of its own. A link counts as what it leads to.
fn led_into(dir: &Path) -> Option<PathBuf> {
    let parent = dir.parent().map(canonical_lenient);
    match (parent, dir.file_name()) {
        (Some(parent), Some(name)) if parent.join(name) == canonical_lenient(dir) => game_around(&parent),
        _ => game_around(dir),
    }
}

fn refuse_write(what: &str, at: &Path, game: &Path) -> String {
    format!(
        "The {what} {} is inside the game folder {}, and Open-R63 never writes there.",
        at.display(),
        game.display()
    )
}

/// The game folder (stock, or a pack's) that `dir` is, or that it is or would be inside, whether
/// setup knows of it or not.
pub fn game_around(dir: &Path) -> Option<PathBuf> {
    let dir = canonical_lenient(dir);
    let is_game = |d: &&Path| {
        child_ci(d, "System").and_then(|s| child_ci(&s, "Core.u")).is_some_and(|c| c.is_file())
    };
    dir.ancestors().find(is_game).map(Path::to_path_buf)
}

/// The plan for importing the pack folder `pack` beside the game folder `game`: against the game
/// folder (byte compare) when it is clean, else against the stock list (the pack is a full game
/// folder). No layer of it has the name of one of our own. It ends with an error when `go_on` says no.
pub fn plan_pack(
    pack: &Path,
    game: &Path,
    game_clean: bool,
    stock: &StockList,
    ect: Option<&Path>,
    go_on: &dyn Fn() -> bool,
) -> Result<ImportPlan, String> {
    pack_guard(pack, game)?;
    let plan = if game_clean {
        plan_checked(pack, &GameFolderRef::new(game)?, ect, go_on)?
    } else {
        let stock = StockListRef {
            list: stock,
            folder: pack,
        };
        plan_checked(pack, &stock, ect, go_on)?
    };
    Ok(plan.without_built_in_names())
}

/// `rs3 mods import`: imports the pack folder `pack` (and ECT, `ect`) into the data folder `data`
/// with the same reference rule as setup ([`plan_pack`]). Nothing that is there is changed, as in the
/// launcher ([`import_watched`]); `choose` is asked about each mod that the player has with other
/// files. It is refused while the game is running. An error has the profiles that were made or
/// replaced before it.
pub fn import_pack_folder(
    pack: &Path,
    game: &Path,
    data: &Path,
    stock: &StockList,
    ect: Option<&Path>,
    choose: &dyn Fn(&str) -> Newer,
) -> Result<ImportReport, SetupError> {
    let sources: Vec<PathBuf> = [Some(pack), ect]
        .into_iter()
        .flatten()
        .map(Path::to_path_buf)
        .collect();
    guard_data(data, game, &sources)?;
    pack_guard(pack, game)?;
    let clean = classify(game, stock)?.is_clean();
    let plan = plan_pack(pack, game, clean, stock, ect, &|| true)?;
    import_watched(plan, data, &|n| choose(n).into(), &mut |_| true)
}

/// Runs setup for the game folder `game` with the player data folder `data`. `answer` gets each
/// question and returns the player's answer. `progress` hears how far the copy of the mod files
/// is, and stops it by returning `false`: what is finished stays, the unfinished layer goes, and
/// the next run goes on from there. The saves of the old in-repo `.run/overlay` move into
/// vanilla's overlay first. It is refused while the game is running.
pub fn run_setup(
    game: &Path,
    data: &Path,
    stock: &StockList,
    part: Part<'_>,
    answer: &mut dyn FnMut(&Ask) -> bool,
    progress: &mut dyn FnMut(Progress<'_>) -> bool,
) -> Result<SetupReport, SetupError> {
    let mut meter = Meter::new(progress);
    let mut made = Vec::new();
    run_metered(game, data, stock, Path::new(".run/overlay"), part, answer, &mut meter, &mut made).map_err(|text| {
        SetupError {
            text,
            stopped: meter.stopped,
            full: meter.full,
            layer: Some(meter.at().to_string()).filter(|l| !l.is_empty()),
            unread: std::mem::take(&mut meter.unread),
            made,
            half_refreshed: is_half_refreshed(data),
            lost: false,
        }
    })
}

/// [`run_setup`] of everything, with the old overlay folder `legacy`.
#[cfg(test)]
pub(crate) fn run_setup_in(
    game: &Path,
    data: &Path,
    stock: &StockList,
    legacy: &Path,
    answer: &mut dyn FnMut(&Ask) -> bool,
) -> Result<SetupReport, String> {
    let mut always = |_: Progress<'_>| true;
    run_metered(game, data, stock, legacy, Part::All, answer, &mut Meter::new(&mut always), &mut Vec::new())
}

/// [`run_setup`], copying with `meter`. `made` gets the profiles it makes, also when it fails. An error
/// after the old saves were moved says too which of them stayed: the next run does not look again.
#[allow(clippy::too_many_arguments)]
fn run_metered(
    game: &Path,
    data: &Path,
    stock: &StockList,
    legacy: &Path,
    part: Part<'_>,
    answer: &mut dyn FnMut(&Ask) -> bool,
    meter: &mut Meter<'_>,
    made: &mut Vec<String>,
) -> Result<SetupReport, String> {
    let mut old = OldSaves::default();
    run_noting(game, data, stock, legacy, part, answer, meter, made, &mut old).map_err(|e| match old.notice(legacy) {
        Some(notice) => format!("{}. {notice}", e.trim_end_matches('.')),
        None => e,
    })
}

/// [`run_metered`]. `old` gets what the move of the old saves did.
#[allow(clippy::too_many_arguments)]
fn run_noting(
    game: &Path,
    data: &Path,
    stock: &StockList,
    legacy: &Path,
    part: Part<'_>,
    answer: &mut dyn FnMut(&Ask) -> bool,
    meter: &mut Meter<'_>,
    made: &mut Vec<String>,
    old: &mut OldSaves,
) -> Result<SetupReport, String> {
    check_game(game, stock).map_err(|e| check_error_text(&e))?;
    let mut folder = classify(game, stock)?;
    let game_c = game.canonicalize().map_err(|e| format!("{}: {e}", game.display()))?;
    let game_dir = strip_verbatim(&game_c);
    let load = || {
        let mut state = SetupState::load(data).unwrap_or_else(|| SetupState::new(game_dir.clone()));
        if state.game_dir != game_dir {
            // Another folder: what the player confirmed was about the old one.
            state = SetupState {
                update_check: state.update_check,
                declined_packs: std::mem::take(&mut state.declined_packs),
                save_sources: std::mem::take(&mut state.save_sources),
                setup_layers: std::mem::take(&mut state.setup_layers),
                made_layers: std::mem::take(&mut state.made_layers),
                last_profile: state.last_profile.take(),
                other: std::mem::take(&mut state.other),
                ..SetupState::new(game_dir.clone())
            };
        }
        state
    };
    let mut packs = match part {
        Part::All => {
            let declined = load().declined_packs;
            let mut packs = find_pack_folders(&game_c, &library_of(&game_c));
            packs.retain(|p| !declined.contains(p));
            packs
        }
        Part::Folder => Vec::new(),
        Part::Pack(p) => vec![p.to_path_buf()],
    };
    // Before anything is written.
    guard_data(data, &game_c, &packs)?;
    let vanilla_overlay = ModProfile::vanilla().overlay_dir(data);
    guard_overlay(&vanilla_overlay, &game_c)?;
    let _lock = begin(data)?;
    // Before any profile is made: a new one gets the player's own settings from vanilla's.
    *old = migrate_legacy_while(legacy, &vanilla_overlay, &mut || meter.tell())
        .inspect_err(|e| meter.write_failed(e))
        .map_err(|e| format!("moving saves from {}: {e}", legacy.display()))?;
    // Again now that nothing else changes it: taking the lock may have finished a rename.
    let mut state = load();
    let is_new = SetupState::load(data).is_none();
    packs.retain(|p| part == Part::Pack(p) || !state.declined_packs.contains(p));
    state.made_layers.extend(own_layers_of_setup(data, &state.setup_layers));

    let game_save = save_in(game);
    let mut asker = Asker { answer, asks: Vec::new() };
    let mut done = Done {
        setup_layers: state.setup_layers.clone(),
        made_layers: state.made_layers.clone(),
        ..Done::default()
    };

    // Never a state without a scan: an earlier complete state of this folder gets only the new
    // records; on a first run the state saved from here on is complete for the folder as it is (its
    // scan and hidden files), with vanilla not ready until a run finishes.
    let keep = Keep {
        data,
        state: match SetupState::load(data).filter(|s| s.game_dir == state.game_dir && !s.scan.is_empty()) {
            Some(on_disk) => on_disk,
            None => SetupState {
                hidden_game_paths: hidden_paths(&folder),
                scan: scan_folder(game).map_err(|e| format!("{}: {e}", game.display()))?,
                vanilla_ready: false,
                unfinished: true,
                ..state.clone()
            },
        },
    };

    if is_new {
        first_settings(data, game);
    }

    // A copy that failed or was stopped. What was finished before it still gets its saves and its
    // place in the state, so that the next run goes on from there.
    let mut trouble = None;
    let folder_plan = if let Part::Pack(_) = part { Ok(None) } else { folder_plan(game, stock, &folder) };
    let in_place = folder_plan.and_then(|plan| match plan {
        Some(plan) => install_plan(plan, &keep, &mut asker, &mut done, game_save.iter().cloned().collect(), meter),
        None => Ok(()),
    });
    trouble = trouble.or(in_place.err());
    let made_in_place = done.made.len();

    // A Community Edition pack folder beside the game. A declined one is not offered again; one
    // that fails to import is listed and the run goes on.
    let mut pack_errors = Vec::new();
    for pack in packs {
        if trouble.is_some() {
            break;
        }
        if !asker.ask(Ask::ImportPack(pack.clone())) {
            state.declined_packs.push(pack);
            continue;
        }
        let r = (|| {
            let asked = std::cell::RefCell::new(&mut *meter);
            let go_on = || asked.borrow_mut().tell().is_ok();
            let plan = plan_pack(&pack, game, folder.is_clean(), stock, None, &go_on)?;
            // The pack's own saves and binds first, then the game folder's fill the gaps.
            let saves = save_in(&pack).into_iter().chain(game_save.clone());
            install_plan(plan, &keep, &mut asker, &mut done, saves.collect(), meter)
        })();
        match r {
            Ok(()) => state.declined_packs.retain(|p| *p != pack),
            Err(e) if meter.stopped || part != Part::All => trouble = Some(e),
            Err(e) => pack_errors.push((pack, e)),
        }
    }
    made.extend(done.made.iter().map(|(n, _)| n.clone()));

    // Where each profile setup made gets its saves from, kept so a run cut short (or a copy that
    // ran out of space) is completed by the next one.
    for (name, saves) in &done.made {
        state.save_sources.insert(name.clone(), saves.clone());
    }
    state.setup_layers = done.setup_layers.clone();
    state.made_layers = done.made_layers.clone();
    let early = SetupState { declined_packs: state.declined_packs.clone(), ..keep.state };
    let saved = Keep { data, state: early }.save(&done, &[]).inspect_err(|e| meter.write_failed(e));
    if let Err(e) = saved {
        return Err(trouble.unwrap_or_else(|| format!("{}: {e}", SetupState::path(data).display())));
    }

    // The player's saves and key binds, before Steam's Verify could put back the stock ones, and
    // before any profile is resolved (resolving seeds a new mod profile's user.ini from vanilla's
    // only when it has none). The old in-repo overlay's are there already, and the game folder's
    // fill the gaps in vanilla's; files already in an overlay win. A mod profile gets the saves
    // and binds of the folder its mods came from (a pack's, then the game folder's), not
    // vanilla's: those binds went with those mods.
    // The new mod profiles got theirs before their files were written, so this is for vanilla and for
    // what an earlier run did not finish.
    // After a refresh the profiles are the new ones already, so it is no stopped run any more.
    meter.to_the_end = !done.refreshed.is_empty();
    let mut copies = std::mem::take(&mut done.copies);
    copies.skipped_existing.extend(old.kept.iter().map(|p| vanilla_overlay.join(p)));
    let saves = copy_saves(data, game_save.as_deref(), &state.save_sources, &mut copies, meter);
    if let Some(e) = trouble {
        return Err(e);
    }
    saves?;

    // Vanilla: the added files are hidden; a changed stock file needs Steam's Verify. Mods in the
    // folder may also have changed files in ways the stock list cannot prove, so they ask too,
    // once: after the player says Verify ran, the folder is checked again and only the provable
    // checks count.
    let mut verify_left = Vec::new();
    let vanilla_ready = if !folder.has_changed_stock() && (folder.mods.is_empty() || state.verify_confirmed) {
        true
    } else if asker.ask(Ask::VerifyInSteam) {
        state.verify_confirmed = true;
        check_game(game, stock).map_err(|e| check_error_text(&e))?;
        folder = classify(game, stock)?;
        verify_left = folder.changed.clone();
        !folder.has_changed_stock()
    } else {
        false
    };
    let pack_profiles_unverified = if vanilla_ready {
        Vec::new()
    } else {
        done.made[made_in_place..].iter().map(|(n, _)| n.clone()).collect()
    };

    state.hidden_game_paths = hidden_paths(&folder);
    state.vanilla_ready = vanilla_ready;
    state.unfinished = false;
    state.scan = scan_folder(game).map_err(|e| format!("{}: {e}", game.display()))?;
    state.save_after_work(data).map_err(|e| format!("{}: {e}", SetupState::path(data).display()))?;

    Ok(SetupReport {
        folder,
        profiles_made: done.made.into_iter().map(|(n, _)| n).collect(),
        profiles_refreshed: done.refreshed,
        copies,
        asks: asker.asks,
        vanilla_ready,
        layer_bytes: done.bytes,
        pack_errors,
        on_kept_layers: done.on_kept_layers,
        legacy_moved: !old.moved.is_empty(),
        old_saves: old.notice(legacy),
        verify_left,
        pack_profiles_unverified,
        left_out: done.left_out,
        titles: done.titles,
        renamed: done.renamed,
    })
}

/// What a new player's settings file has: the picture is as large as the screen, not the 800x600 of
/// the game's first start, and the field of view follows its shape where no mod sets one.
pub const FIRST_SETTINGS: [(&str, &str); 2] = [("render_size", "native"), ("fov", "auto-unless-mod")];

/// Makes the first settings file as a first start does it: only for a player of whom nothing is there. The saves of the
/// old folder are in vanilla's overlay by now.
fn first_settings(data: &Path, game: &Path) {
    if let Err(e) = crate::settings::first_start(data, &ModProfile::vanilla().overlay_dir(data), game) {
        // The game plays without it.
        eprintln!("[setup] the first settings are not saved: {e}");
    }
}

/// What the state file says while the copy goes on.
struct Keep<'a> {
    data: &'a Path,
    state: SetupState,
}

impl Keep<'_> {
    /// Saves it with what is `done`, and with the profiles to come and their `Save/` folders:
    /// should this run be killed, the next one still knows where the saves of a profile are.
    fn save(&self, done: &Done, to_come: &[(String, Vec<PathBuf>)]) -> std::io::Result<()> {
        let mut state = self.state.clone();
        state.save_sources.extend(done.made.iter().chain(to_come).cloned());
        state.setup_layers = done.setup_layers.clone();
        state.made_layers = done.made_layers.clone();
        state.save_after_work(self.data)
    }
}

/// The plan for the mods found in the game folder itself; `None` when there is nothing to copy.
fn folder_plan(game: &Path, stock: &StockList, folder: &FolderReport) -> Result<Option<ImportPlan>, String> {
    if !folder.mods.is_empty() {
        // Mods copied into the game folder: one mod profile per mod, from the folder itself.
        // Changed stock files stay in the base layer (`steam-ce-base`), not in a `modded`
        // profile of their own: every mod profile stacks the base layer, and a mod copied in may
        // need the stock files it overwrote (its scripts, textures or sounds). Which mod changed
        // which file cannot be told, so after Steam's Verify each mod profile keeps them all.
        let plan = plan_import_with(game, &StockListRef { list: stock, folder: game }, None)?;
        return Ok(Some(steam_layers(plan)));
    }
    if folder.is_clean() {
        return Ok(None);
    }
    // Changes with no mod file of their own: one profile that holds them.
    modded_plan(game, stock, folder)
}

/// The mod's own layer (lowercase) of each profile that a setup made and that is there: the last
/// one of its chain that setup wrote. An earlier version did not remember them.
fn own_layers_of_setup(data: &Path, setup_layers: &BTreeSet<String>) -> Vec<String> {
    let made = ModProfile::list(data).into_iter().filter_map(|n| ModProfile::load(data, &n).ok());
    made.filter(|p| p.made_by_setup)
        // Layers the player added come after it.
        .filter_map(|p| p.layers.iter().rev().map(|l| l.to_ascii_lowercase()).find(|l| is_setup_layer(l, setup_layers)))
        .collect()
}

/// A setup import wrote the layer (its name in lowercase).
fn is_setup_layer(layer: &str, setup_layers: &BTreeSet<String>) -> bool {
    layer.starts_with(STEAM_PREFIX) || setup_layers.contains(layer)
}

/// The layer that tells which mod a planned profile is of: the last of its chain (lowercase).
fn own_layer(p: &ModProfile) -> Option<String> {
    p.layers.last().map(|l| l.to_ascii_lowercase())
}

/// Copies the player's saves and key binds: those of the game folder into vanilla's overlay, and each
/// folder of `sources` into its profile's.
fn copy_saves(
    data: &Path,
    game_save: Option<&Path>,
    sources: &std::collections::BTreeMap<String, Vec<PathBuf>>,
    copies: &mut CopyReport,
    meter: &mut Meter<'_>,
) -> Result<(), String> {
    let vanilla_overlay = ModProfile::vanilla().overlay_dir(data);
    let mut copy = |from: &Path, overlay: &Path, meter: &mut Meter<'_>| -> Result<(), String> {
        let mut r = copy_save(from, overlay, data, meter)?;
        // This run knows it already.
        r.already_there.retain(|p| !copies.copied.contains(p) && !copies.already_there.contains(p));
        r.skipped_existing.retain(|p| !copies.skipped_existing.contains(p));
        copies.extend(r);
        Ok(())
    };
    if let Some(save) = game_save {
        copy(save, &vanilla_overlay, meter)?;
    }
    for (name, saves) in sources {
        let Ok(p) = ModProfile::load(data, name) else { continue };
        if !p.made_by_setup {
            continue;
        }
        let overlay = p.overlay_dir(data);
        for save in saves {
            copy(save, &overlay, meter)?;
        }
        crate::pack_ini::keep_own_settings(data, &p, saves, meter)?;
    }
    Ok(())
}

/// The pack folder is not offered again. Mods can still import it.
pub fn decline_pack(data: &Path, pack: &Path) -> Result<(), String> {
    SetupState::update(data, |s| {
        if !s.declined_packs.iter().any(|p| p == pack) {
            s.declined_packs.push(pack.to_path_buf());
        }
    })
}

/// Files and their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Amount {
    pub files: usize,
    pub bytes: u64,
}

impl std::ops::AddAssign for Amount {
    fn add_assign(&mut self, o: Self) {
        self.files += o.files;
        self.bytes += o.bytes;
    }
}

/// What the player has of a mod that a setup run would make a profile of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Have {
    /// Nothing: its profile will be made.
    Nothing,
    /// Its profile, with these files.
    Same,
    /// Its profile, made by setup from other files: the run asks before it refreshes them.
    Other,
    /// A profile of that name that is the player's own; it stays as it is.
    Theirs,
    /// The profile was renamed or removed after an earlier setup made it.
    LeftOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedProfile {
    pub name: String,
    /// See [`ModProfile::title`].
    pub title: Option<String>,
    pub have: Have,
    /// The layers that no other profile of the plan uses, and their files.
    pub layers: Vec<String>,
    pub amount: Amount,
}


/// What a run of a [`Part`] would do. Nothing is written to find it out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preview {
    pub folder: FolderReport,
    pub profiles: Vec<PlannedProfile>,
    /// The files of the layers that several of the profiles use.
    pub shared: Amount,
    /// The player's saves and key binds that the profiles do not have yet.
    pub saves: Amount,
    /// The pack has key binds of its own, and new profiles get them.
    pub pack_binds: bool,
    /// What the new profiles still need copied, with the saves.
    pub to_copy: Amount,
    /// What a refresh of the profiles that have other files copies besides, at the most.
    pub refresh: Amount,
    /// The free space of the player data folder's drive, when it can be told.
    pub free: Option<u64>,
    /// The pack folders that are offered.
    pub packs: Vec<PathBuf>,
    /// Vanilla can run from the folder as it is.
    pub vanilla_ready: bool,
}

impl Preview {
    /// The names to show for the profiles in their list.
    pub fn shown(&self) -> Vec<String> {
        let all = self.profiles.iter();
        let all = all.map(|p| (p.name.as_str(), p.title.as_deref()));
        crate::names::shown_in_list(&all.collect::<Vec<_>>())
    }
}

/// Checks the game folder and says what a run would copy. `Err` is what is wrong with the folder.
pub fn preview(
    game: &Path,
    data: &Path,
    stock: &StockList,
    part: Part<'_>,
) -> Result<Preview, CheckError> {
    let broken = CheckError::Unreadable;
    check_game(game, stock)?;
    let folder = classify(game, stock).map_err(broken)?;
    let game_c = strip_verbatim(&game.canonicalize().map_err(|e| broken(e.to_string()))?);
    let state = SetupState::load(data).unwrap_or_else(|| SetupState::new(game_c.clone()));
    let mut packs = find_pack_folders(&game_c, &library_of(&game_c));
    packs.retain(|p| !state.declined_packs.contains(p));
    let mut saves: Vec<PathBuf> = save_in(game).into_iter().collect();
    let plan = match part {
        Part::Pack(pack) => {
            saves.splice(0..0, save_in(pack));
            Some(plan_pack(pack, game, folder.is_clean(), stock, None, &|| true).map_err(broken)?)
        }
        _ => folder_plan(game, stock, &folder).map_err(broken)?,
    };
    let verified = state.game_dir == game_c && state.verify_confirmed;
    let mut out = Preview {
        vanilla_ready: !folder.has_changed_stock() && (folder.mods.is_empty() || verified),
        folder,
        free: free_space(data),
        packs,
        ..Preview::default()
    };
    if let (Some(save), Part::All | Part::Folder) = (save_in(game), part) {
        out.saves += missing_from(&save, &ModProfile::vanilla().overlay_dir(data).join("Save"));
    }
    let Some(plan) = plan else {
        out.to_copy += out.saves;
        return Ok(out);
    };
    let mods = data.join("mods");
    let mut made_layers = state.made_layers;
    made_layers.extend(own_layers_of_setup(data, &state.setup_layers));
    let there = ModProfile::list(data);
    let layers: HashMap<&str, (&PlannedLayer, Amount)> = plan
        .layers
        .iter()
        .map(|l| (l.name.as_str(), (l, Amount { files: l.files.len(), bytes: l.bytes() })))
        .collect();
    let mut always = |_: Progress<'_>| true;
    let meter = std::cell::RefCell::new(Meter::new(&mut always));
    // A mod file that cannot be read is no older one, and no newer one either.
    let unread = std::cell::RefCell::new(None);
    let has_files = |name: &String| {
        let Some((l, amount)) = layers.get(name.as_str()) else { return true };
        amount.files == 0
            || layer_dir(&mods, name).is_some_and(|dir| {
                let record = SourceRecord::of(l, &mut meter.borrow_mut());
                let holds = record.and_then(|r| r.holds(&dir).map_err(|e| e.to_string()));
                holds.unwrap_or_else(|e| {
                    unread.borrow_mut().get_or_insert(e);
                    true
                })
            })
    };
    let (mut wanted, mut again) = (BTreeSet::new(), BTreeSet::new());
    for p in &plan.profiles {
        let old = there
            .iter()
            .find(|n| n.eq_ignore_ascii_case(&p.name))
            .map(|n| ModProfile::load(data, n));
        let have = match &old {
            Some(Ok(old)) if old.made_by_setup && p.layers.iter().all(has_files) => Have::Same,
            Some(Ok(old)) if old.made_by_setup => Have::Other,
            Some(_) => Have::Theirs,
            // On some systems it is the same name.
            None if there.iter().any(|n| same_name(n, &p.name)) => Have::Theirs,
            None if own_layer(p).is_some_and(|l| made_layers.contains(&l)) => Have::LeftOut,
            None => Have::Nothing,
        };
        if have == Have::Other {
            again.extend(p.layers.iter().filter(|l| !has_files(l)).cloned());
        }
        if let Have::Same | Have::Other = have {
            // An earlier run may have been killed before it copied them.
            let to = data.join("overlays").join(&p.name).join("Save");
            let from = state.save_sources.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.name));
            for s in from.into_iter().flat_map(|(_, s)| s) {
                out.saves += missing_from(s, &to);
            }
        }
        if have == Have::Nothing {
            // A layer that is there stays as it is.
            wanted.extend(p.layers.iter().filter(|l| layer_dir(&mods, l).is_none()).cloned());
            let to = data.join("overlays").join(&p.name).join("Save");
            for s in &saves {
                out.saves += missing_from(s, &to);
            }
        }
        let shared = |l: &str| plan.profiles.iter().filter(|p| p.layers.iter().any(|n| n == l)).count() > 1;
        let own: Vec<String> = p.layers.iter().filter(|l| !shared(l)).cloned().collect();
        let mut amount = Amount::default();
        own.iter()
            .filter_map(|l| layers.get(l.as_str()))
            .for_each(|(_, a)| amount += *a);
        out.profiles.push(PlannedProfile {
            name: p.name.clone(),
            // The player knows the mod by the profile that is there.
            title: match &old {
                Some(Ok(old)) => Some(old.shown()),
                _ => p.title.clone(),
            },
            have,
            layers: own,
            amount,
        });
    }
    if let Some(why) = unread.take() {
        return Err(broken(why));
    }
    for (name, (_, amount)) in &layers {
        if !out.profiles.iter().any(|p| p.layers.iter().any(|l| l == name)) {
            out.shared += *amount;
        }
    }
    let size = |l: &String| layers.get(l.as_str()).map(|(_, a)| *a).unwrap_or_default();
    wanted.iter().for_each(|l| out.to_copy += size(l));
    again.difference(&wanted).for_each(|l| out.refresh += size(l));
    out.to_copy += out.saves;
    let new = out.profiles.iter().any(|p| p.have == Have::Nothing);
    out.pack_binds = new && matches!(part, Part::Pack(pack) if crate::pack_ini::has_key_binds(pack));
    Ok(out)
}

/// The files under `from` that are not under `to`. It counts what links lead to, as the copy follows
/// them, and nothing of one that has no end.
pub(crate) fn missing_from(from: &Path, to: &Path) -> Amount {
    missing_in(from, to, &mut Vec::new())
}

/// `around`: the real names of the folders that `from` was reached through.
fn missing_in(from: &Path, to: &Path, around: &mut Vec<PathBuf>) -> Amount {
    let mut out = Amount::default();
    let real = canonical_lenient(from);
    if canonical_lenient(to).starts_with(&real) || around.iter().any(|dir| dir.starts_with(&real)) {
        return out;
    }
    around.push(real);
    for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let there = child_ci(to, e.file_name());
        match std::fs::metadata(e.path()) {
            Ok(m) if m.is_dir() => {
                out += missing_in(&e.path(), &there.unwrap_or_else(|| to.join(e.file_name())), around);
            }
            Ok(m) if m.is_file() && there.is_none() => out += Amount { files: 1, bytes: m.len() },
            _ => {}
        }
    }
    around.pop();
    out
}

/// Reads the game folder again after the player ran Steam's Verify, and remembers whether vanilla
/// can run now. Files that are new since the last setup stay new: only a setup run makes profiles
/// of them. Nothing is copied.
pub fn check_again(data: &Path, stock: &StockList) -> Result<FolderReport, String> {
    check_again_with(data, stock, scan_folder)
}

fn check_again_with(
    data: &Path,
    stock: &StockList,
    scan: impl FnOnce(&Path) -> std::io::Result<Scan>,
) -> Result<FolderReport, String> {
    let state = SetupState::load(data).ok_or("There is no setup to check. Run setup first.")?;
    check_game(&state.game_dir, stock).map_err(|e| check_error_text(&e))?;
    let folder = classify(&state.game_dir, stock)?;
    let mut now = scan(&state.game_dir).map_err(|e| format!("{}: {e}", state.game_dir.display()))?;
    // That took its time, and the player can have changed the state meanwhile.
    SetupState::update(data, |s| {
        if s.game_dir == state.game_dir {
            now.retain(|path, _| s.scan.contains_key(path));
            s.scan = now;
            s.verify_confirmed = true;
            s.vanilla_ready = !folder.has_changed_stock();
        }
    })?;
    Ok(folder)
}

/// Asks the player and keeps the questions for the report.
struct Asker<'a> {
    answer: &'a mut dyn FnMut(&Ask) -> bool,
    asks: Vec<Ask>,
}

impl Asker<'_> {
    fn ask(&mut self, a: Ask) -> bool {
        let yes = (self.answer)(&a);
        self.asks.push(a);
        yes
    }
}

/// What the imports of one run did.
#[derive(Default)]
struct Done {
    /// Each profile made, with the `Save/` folders its overlay is filled from, in order.
    made: Vec<(String, Vec<PathBuf>)>,
    refreshed: Vec<String>,
    bytes: u64,
    /// The saves of the profiles made.
    copies: CopyReport,
    on_kept_layers: Vec<(String, Vec<String>)>,
    /// Every layer a setup import wrote, earlier runs' and this run's (lowercase).
    setup_layers: BTreeSet<String>,
    /// The mod's own layer of each profile that a setup made, earlier or now (lowercase).
    made_layers: BTreeSet<String>,
    left_out: Vec<String>,
    titles: BTreeMap<String, String>,
    renamed: Vec<Renamed>,
}

/// The `CurrentMod` of the game folder's `System/RavenShield.ini` when it is not the stock game.
fn current_mod(game: &Path) -> Option<String> {
    let ini = child_ci(game, "System").and_then(|s| child_ci(&s, "RavenShield.ini"))?;
    let text = ini_text(&std::fs::read(ini).ok()?);
    text.lines().find_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        let v = v.trim();
        (k.trim().eq_ignore_ascii_case("currentmod") && !v.is_empty() && !v.eq_ignore_ascii_case("ravenshield"))
            .then(|| v.to_string())
    })
}

/// The plan of the [`MODDED`] profile, for a changed folder with no added `Mods/*.mod`. With a
/// changed stock file, its layer is the in-place import's (files that cannot be proven stock are
/// copied too, since Steam's Verify will put back the stock ones), with the folder's
/// `Mods/RavenShield.mod` (the list of what the stock mod loads, which the profile starts). With
/// added files only, its layer holds those files, the native code Open-R63 does not use and the
/// files an import never copies aside. `None` when the layer would be empty. Its layer name has
/// the [`STEAM_PREFIX`].
fn modded_plan(game: &Path, stock: &StockList, folder: &FolderReport) -> Result<Option<ImportPlan>, String> {
    let layer_name = format!("{STEAM_PREFIX}{MODDED}");
    let profile = ModProfile {
        name: MODDED.into(),
        mod_keyword: current_mod(game).unwrap_or_else(|| "RavenShield".into()),
        layers: vec![layer_name.clone()],
        hidden_gadgets: Vec::new(),
        features: None,
        made_by_setup: true,
        title: None,
        original_hud: false,
        keys: Default::default(),
    };
    let mut plan = if folder.has_changed_stock() {
        let mut plan = plan_import_with(game, &StockListRef { list: stock, folder: game }, None)?;
        // No mod file, so the plan holds the base layer only.
        plan.layers.truncate(1);
        plan.layers[0].name = layer_name.clone();
        plan.profiles.clear();
        if let Some(mods) = child_ci(game, "Mods")
            && let Some(file) = child_ci(&mods, "RavenShield.mod").filter(|f| f.is_file())
        {
            let rel = Path::new(mods.file_name().unwrap_or_default()).join(file.file_name().unwrap_or_default());
            plan.skipped.retain(|s| *s != file);
            plan.layers[0].add(&file, &rel, &mut plan.skipped);
        }
        plan
    } else {
        let mut layer = PlannedLayer::new(&layer_name);
        let mut skipped = Vec::new();
        for rel in folder.added.iter().filter(|r| !folder.unused_natives.contains(r)) {
            if ext_skipped(Path::new(rel)) {
                skipped.push(game.join(rel));
            } else {
                layer.add(&game.join(rel), Path::new(rel), &mut skipped);
            }
        }
        ImportPlan { layers: vec![layer], profiles: Vec::new(), skipped, vanilla_dropped: 0, changed_ini: Vec::new(), saves: Vec::new(), with_ect: false, renamed: Vec::new() }
    };
    if plan.layers.first().is_none_or(|l| l.files.is_empty()) {
        return Ok(None);
    }
    plan.profiles.push(profile);
    Ok(Some(plan))
}

/// Installs an import plan as setup does. A profile that does not exist yet is made (marked as
/// setup's), its overlay filled from `saves` first, unless an earlier setup made it: then the
/// player renamed or removed it. One made earlier in this run (from
/// another source) is kept without a question. One setup made in an earlier run is refreshed
/// only when the player agrees, keeping the layers the player added to it (after the new ones;
/// layers any setup import wrote, such as another source's, are dropped) and its hidden gadgets and
/// feature list; one the player made is never touched. A layer already in the data
/// folder is refreshed (see [`Refresh`]: its other files stay, and a file that is replaced is
/// kept aside) only when every profile using it is one the player agreed to refresh; a
/// profile file that cannot be read counts as one that did not agree (with the layers it names,
/// or every layer when even those cannot be read). Names match in any case.
fn install_plan(
    mut plan: ImportPlan,
    keep: &Keep<'_>,
    asker: &mut Asker,
    done: &mut Done,
    saves: Vec<PathBuf>,
    meter: &mut Meter<'_>,
) -> Result<(), String> {
    let data = keep.data;
    plan.saves.clone_from(&saves);
    // Existing profiles by lowercase name: their spelling on disk and what loads of them.
    let existing: HashMap<String, (String, Loaded)> = ModProfile::list(data)
        .into_iter()
        .filter(|n| n != "vanilla")
        .map(|n| {
            let p = ModProfile::load(data, &n).map_err(|_| layers_named(data, &n));
            (n.to_ascii_lowercase(), (n, p))
        })
        .collect();
    let made_now = |made: &[(String, Vec<PathBuf>)], name: &str| made.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
    done.setup_layers.extend(plan.layers.iter().map(|l| l.name.to_ascii_lowercase()));
    let setup_layers = done.setup_layers.clone();
    let setup_layer = |l: &str| is_setup_layer(&l.to_ascii_lowercase(), &setup_layers);
    let mut agreed = HashSet::new();
    let mut written = Vec::new();
    for mut p in std::mem::take(&mut plan.profiles) {
        p.made_by_setup = true;
        if made_now(&done.made, &p.name) {
            // Made from another source earlier in this run: that one keeps the name.
            continue;
        }
        match existing.get(&p.name.to_ascii_lowercase()) {
            // Another name that some systems take for this one: the player's.
            None if existing.values().any(|(n, _)| same_name(n, &p.name)) => {}
            None if own_layer(&p).is_some_and(|l| done.made_layers.contains(&l)) => {
                done.titles.extend(p.title.map(|t| (p.name.clone(), t)));
                done.left_out.push(p.name);
            }
            None => written.push(p),
            Some((on_disk, Ok(old))) if old.made_by_setup && asker.ask(Ask::RefreshMod(p.name.clone())) => {
                agreed.insert(p.name.to_ascii_lowercase());
                // A refresh updates the layers and keeps the profile: what the player added
                // stays, the layers of setup's imports (this source's old ones, another
                // source's) go. The file keeps its spelling.
                for l in &old.layers {
                    if !setup_layer(l) && !p.layers.iter().any(|n| n.eq_ignore_ascii_case(l)) {
                        p.layers.push(l.clone());
                    }
                }
                p.hidden_gadgets = old.hidden_gadgets.clone();
                if old.features.is_some() {
                    p.features = old.features.clone();
                }
                p.keep_choices_of(old);
                p.name = on_disk.clone();
                written.push(p);
            }
            // The player's, unreadable, or not to be refreshed: left as it is.
            Some(_) => {}
        }
    }
    // Only the layers a profile written now uses are copied.
    plan.layers.retain(|l| written.iter().any(|p| p.layers.iter().any(|n| n.eq_ignore_ascii_case(&l.name))));
    plan.renamed.retain(|r| plan.layers.iter().any(|l| l.name == r.to));
    plan.profiles = written;
    let chains: Vec<(String, Vec<String>)> = plan.profiles.iter().map(|p| (p.name.clone(), p.layers.clone())).collect();
    let refresh = |layer: &str| {
        let mut used = false;
        for (name, (_, p)) in &existing {
            let uses = match p {
                Ok(p) => p.layers.iter().any(|l| l.eq_ignore_ascii_case(layer)),
                Err(Some(layers)) => layers.iter().any(|l| l.eq_ignore_ascii_case(layer)),
                Err(None) => return false,
            };
            if uses {
                if p.is_err() || !agreed.contains(name) {
                    return false;
                }
                used = true;
            }
        }
        used
    };
    let replace_profile = |name: &str| agreed.contains(&name.to_ascii_lowercase());
    let mods = data.join("mods");
    // A layer that a refresh added and was killed after: it is there, for no profile.
    let left_over = |layer: &str| {
        let uses = |layers: &[String]| layers.iter().any(|l| l.eq_ignore_ascii_case(layer));
        let nobody = existing.values().all(|(_, p)| match p {
            Ok(p) => !uses(&p.layers),
            Err(layers) => layers.as_ref().is_some_and(|l| !uses(l)),
        });
        nobody
            && plan.profiles.iter().any(|p| replace_profile(&p.name) && uses(&p.layers))
            && layer_dir(&mods, layer).is_some()
            && SourceRecord::path(&mods, layer).is_file()
    };
    let mut refreshed = Vec::new();
    let mut to_refresh = Vec::new();
    for l in &plan.layers {
        if refresh(&l.name) || left_over(&l.name) {
            to_refresh.push(l.name.clone());
        }
        if layer_dir(&mods, &l.name).is_none() || to_refresh.contains(&l.name) {
            meter.expect(l.files.len(), l.bytes());
        }
    }
    let new = |name: &str| !existing.contains_key(&name.to_ascii_lowercase());
    let to_come: Vec<_> =
        plan.profiles.iter().filter(|p| new(&p.name)).map(|p| (p.name.clone(), saves.clone())).collect();
    let r = (|| {
        if !plan.layers.is_empty() {
            keep.save(done, &to_come).inspect_err(|e| meter.write_failed(e)).map_err(|e| state_error(data, &e))?;
        }
        if !agreed.is_empty() {
            let again: Vec<&ModProfile> = plan.profiles.iter().filter(|p| replace_profile(&p.name)).collect();
            std::fs::create_dir_all(&mods)
                .inspect_err(|e| meter.write_failed(e))
                .map_err(|e| format!("{}: {e}", mods.display()))?;
            let mut added = Vec::new();
            let r = (|| {
                // First the layers that are new for these profiles: nobody uses them yet.
                let mut bytes = 0;
                for l in &plan.layers {
                    let used = again.iter().any(|p| p.layers.iter().any(|n| n.eq_ignore_ascii_case(&l.name)));
                    if used && layer_dir(&mods, &l.name).is_none() {
                        copy_layer(l, &mods, meter)?;
                        added.push(l.name.clone());
                        bytes += l.bytes();
                    }
                }
                let mut all = Refresh::new(data, meter)?;
                for l in plan.layers.iter().filter(|l| to_refresh.contains(&l.name)) {
                    all.layer(l, meter)?;
                }
                again.iter().try_for_each(|p| all.profile(p, meter))?;
                done.bytes += bytes + all.bytes;
                all.finish(meter)
            })();
            if r.is_err() && !is_half_refreshed(data) {
                added.iter().for_each(|l| remove_layer(&mods, l));
            }
            r?;
            refreshed.extend(added.into_iter().chain(to_refresh));
        }
        import_metered(plan, data, meter, &mut |p| {
            // From here on the profile is the player's to rename or remove.
            done.made_layers.extend(own_layer(p));
            done.made.push((p.name.clone(), saves.clone()));
            keep.save(done, &to_come)
        })
    })();
    let mut r = r?;
    r.kept.retain(|l| !refreshed.contains(l));
    let mut made_or_refreshed = Vec::new();
    for name in r.profiles {
        if !new(&name) {
            if !done.refreshed.contains(&name) {
                done.refreshed.push(name.clone());
            }
        } else if r.kept_profiles.contains(&name) {
            // Made by someone else meanwhile: theirs.
            continue;
        }
        made_or_refreshed.push(name);
    }
    // Profiles written now that use a layer the import left as it was.
    for (name, chain) in chains {
        if !made_or_refreshed.contains(&name) {
            continue;
        }
        let kept: Vec<String> = chain.into_iter().filter(|l| r.kept.iter().any(|k| k.eq_ignore_ascii_case(l))).collect();
        if kept.is_empty() {
            continue;
        }
        match done.on_kept_layers.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            Some((_, layers)) => layers.extend(kept.into_iter().filter(|l| !layers.contains(l)).collect::<Vec<_>>()),
            None => done.on_kept_layers.push((name, kept)),
        }
    }
    done.bytes += r.bytes_copied;
    done.copies.extend(r.saves);
    done.renamed.extend(r.renamed);
    Ok(())
}

fn state_error(data: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", SetupState::path(data).display())
}

/// A profile file as it loads: the profile, or the layers it names when it does not load as one
/// (`None` when even those cannot be read).
type Loaded = Result<ModProfile, Option<Vec<String>>>;

/// The `layers` a profile file names, read as plain JSON (for a file that does not load as a
/// profile); `None` when even that fails.
pub(crate) fn layers_named(data: &Path, name: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(data.join("mod-profiles").join(format!("{name}.json"))).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("layers")?.as_array()?.iter().map(|l| l.as_str().map(str::to_string)).collect()
}

/// The Steam library holding `game` when it sits at `<library>/steamapps/common/<folder>`.
fn library_of(game: &Path) -> Vec<PathBuf> {
    let is = |p: Option<&Path>, name: &str| {
        p.and_then(|p| p.file_name()).is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    let common = game.parent();
    let steamapps = common.and_then(Path::parent);
    match steamapps.and_then(Path::parent) {
        Some(lib) if is(common, "common") && is(steamapps, "steamapps") => vec![lib.to_path_buf()],
        _ => Vec::new(),
    }
}

/// The script of the Community Edition's own menus, in every version of it that is known.
const PACK_MARK: &str = "R6ModernMenus.u";

/// A Community Edition pack folder: a whole game folder with the pack's own scripts in it. Other
/// game folders may have `Mods/*.mod` files too, such as the one Steam installs Athena Sword in.
fn is_pack(dir: &Path) -> bool {
    let Some(system) = child_ci(dir, "System") else { return false };
    let has = |name: &str| child_ci(&system, name).is_some_and(|f| f.is_file());
    has("Core.u") && has(PACK_MARK)
}

/// Community Edition pack folders: folders beside the game folder, in each library and in its
/// `steamapps` and `steamapps/common`, that hold the pack (see [`is_pack`]). The game folder itself (or one inside it or around it) is never
/// one. Paths are canonical (without a Windows `\\?\` prefix), each once, in the order found.
pub fn find_pack_folders(game: &Path, libraries: &[PathBuf]) -> Vec<PathBuf> {
    let game = game.canonicalize().unwrap_or_else(|_| game.to_path_buf());
    let mut parents: Vec<PathBuf> = game.parent().map(Path::to_path_buf).into_iter().collect();
    for lib in libraries {
        parents.push(lib.clone());
        parents.push(lib.join("steamapps"));
        parents.push(lib.join("steamapps").join("common"));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for parent in parents {
        let mut dirs: Vec<PathBuf> =
            std::fs::read_dir(&parent).into_iter().flatten().flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let Ok(c) = dir.canonicalize() else { continue };
            if !c.is_dir() || c.starts_with(&game) || game.starts_with(&c) {
                continue;
            }
            let shown = strip_verbatim(&c);
            if !out.contains(&shown) && is_pack(&c) {
                out.push(shown);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::check::tests::{package, pe};
    use std::fs;
    use x86_jit::pe_id::build_412;

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    /// The path as setup reports it: the real one, on Windows without the `\\?\` before it.
    fn real(p: &Path) -> PathBuf {
        strip_verbatim(&p.canonicalize().unwrap())
    }

    fn stock_files() -> Vec<(&'static str, Vec<u8>)> {
        let id = build_412("Core.dll").unwrap();
        vec![
            ("System/Core.u", package(1, 5, 412, 300)),
            ("System/Engine.u", package(2, 9, 412, 400)),
            ("System/Core.dll", pe(id.time_date_stamp, id.size_of_image, 0x400)),
            ("System/Default.ini", b"[Engine.Engine]\r\n".to_vec()),
            ("Maps/Peaks.rsm", package(3, 7, 277, 500)),
            ("Mods/RavenShield.mod", b"[Engine.R6Mod]\r\n".to_vec()),
        ]
    }

    /// A Steam library holding a stock game folder with the player's saves, and a data folder.
    struct Fix {
        _dir: tempfile::TempDir,
        lib: PathBuf,
        game: PathBuf,
        data: PathBuf,
        /// The old in-repo overlay folder (absent unless a test makes it).
        legacy: PathBuf,
        stock: StockList,
    }

    fn fixture() -> Fix {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        let game = lib.join("steamapps/common/Rainbow Six 3 Gold");
        for (p, b) in stock_files() {
            write(&game, p, &b);
        }
        let stock = StockList::parse(&StockList::generate(&game).unwrap()).unwrap();
        write(&game, "Save/Profiles/user.ini", b"theirs");
        write(&game, "Save/Plan/Peaks/Mission/Mine.pln", b"plan");
        let data = dir.path().join("data");
        let legacy = dir.path().join("repo/.run/overlay");
        Fix { lib: real(&lib), game, data, legacy, stock, _dir: dir }
    }

    fn add_mod(root: &Path, name: &str, body: &str) {
        write(root, &format!("Mods/{name}.mod"), format!("m_szKeyword={name}\n").as_bytes());
        write(root, &format!("Mods/{name}/System/{name}.u"), body.as_bytes());
    }

    /// Every file under `root` (with `/`) with its size (or contents when `bytes`), sorted. The
    /// game lock counts as empty: on Windows nobody can read it while a run holds it.
    fn tree(root: &Path, bytes: bool) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
                    let v = if rel == "game.lock" { Vec::new() } else if bytes { fs::read(&p).unwrap() } else { fs::metadata(&p).unwrap().len().to_le_bytes().to_vec() };
                    out.push((rel, v));
                }
            }
        }
        out.sort();
        out
    }

    fn run(f: &Fix, answer: &mut dyn FnMut(&Ask) -> bool) -> SetupReport {
        let before = tree(&f.game, false);
        let r = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, answer).unwrap();
        assert_eq!(tree(&f.game, false), before, "the game folder is never written");
        r
    }

    const BOTH: &dyn Fn(&str) -> Newer = &|_| Newer::KeepBoth;

    fn yes(_: &Ask) -> bool {
        true
    }

    fn read(p: PathBuf) -> String {
        fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn a_new_player_starts_at_the_size_of_the_screen() {
        // Who has a profile in the game's folder has played: without a size that can be read, as here, too.
        let f = fixture();
        run(&f, &mut yes);
        assert!(!f.data.join("settings.toml").exists());

        let f = fixture();
        fs::remove_file(f.game.join("Save/Profiles/user.ini")).unwrap();
        run(&f, &mut yes);
        let file = f.data.join("settings.toml");
        assert_eq!(read(file.clone()), "render_size = native\nfov = auto-unless-mod\n");
        let (s, bad) = crate::settings::parse(&read(file.clone()));
        assert_eq!(
            (s.render_size, bad.len()),
            (crate::settings::RenderSize::Native, 0)
        );
        // Not for a player who was here before: the file is theirs, and so is having none.
        fs::remove_file(&file).unwrap();
        run(&f, &mut yes);
        assert!(!file.exists());
    }

    /// A profile in an overlay is a player's: from a play before any Setup, or moved in by this very run.
    #[test]
    fn a_player_with_a_profile_in_an_overlay_is_not_new() {
        for of_legacy in [false, true] {
            let f = fixture();
            fs::remove_file(f.game.join("Save/Profiles/user.ini")).unwrap();
            let tree = if of_legacy { &f.legacy } else { &f.data.join("overlay") };
            write(tree, "Save/Profiles/user.ini", b"mine");
            run(&f, &mut yes);
            assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "mine");
            assert!(!f.data.join("settings.toml").exists(), "from the old folder: {of_legacy}");
        }
    }

    #[test]
    fn settings_that_exist_are_not_changed_by_setup() {
        for text in ["", "render_size = game\n", "fov = 90\n"] {
            let f = fixture();
            write(&f.data, "settings.toml", text.as_bytes());
            run(&f, &mut yes);
            assert_eq!(read(f.data.join("settings.toml")), text);
        }
    }

    #[test]
    fn existing_user_ini_wins() {
        let f = fixture();
        write(&f.data, "overlay/Save/Profiles/user.ini", b"mine");
        let r = run(&f, &mut yes);
        let ini = f.data.join("overlay/Save/Profiles/user.ini");
        assert_eq!(read(ini.clone()), "mine");
        assert!(r.copies.skipped_existing.contains(&ini), "{:?}", r.copies);
        assert_eq!(read(f.data.join("overlay/Save/Plan/Peaks/Mission/Mine.pln")), "plan");
    }

    #[test]
    fn clean_folder_gives_vanilla_only() {
        let f = fixture();
        let r = run(&f, &mut yes);
        assert!(r.folder.is_clean(), "{:?}", r.folder);
        assert!(r.vanilla_ready && r.asks.is_empty() && r.profiles_made.is_empty());
        assert_eq!(ModProfile::list(&f.data), ["vanilla"]);
        assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "theirs");
        assert!(!f.data.join("mods").exists(), "nothing imported");
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.vanilla_ready && s.hidden_game_paths.is_empty() && s.update_check);
        assert_eq!(s.game_dir, real(&f.game));
    }

    #[test]
    fn modded_folder_gives_profile_per_mod_and_hides_added() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        add_mod(&f.game, "Merc", "m");
        write(&f.game, "System/d3d8.dll", b"proxy");
        write(&f.game, "System/Widescreen.asi", b"asi");
        let r = run(&f, &mut yes);
        let mut made = r.profiles_made.clone();
        made.sort();
        assert_eq!(made, ["merc", "zombies"]);
        assert_eq!(r.asks, [Ask::VerifyInSteam]);
        assert!(r.vanilla_ready, "added files only, Verify confirmed: vanilla runs with them hidden");
        assert!(r.layer_bytes > 0);
        for name in ["merc", "zombies"] {
            let p = ModProfile::load(&f.data, name).unwrap();
            assert!(p.made_by_setup, "{name}");
            assert_eq!(read(f.data.join(format!("overlays/{name}/Save/Profiles/user.ini"))), "theirs");
        }
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "z");
        assert_eq!(ModProfile::load(&f.data, "zombies").unwrap().layers, ["steam-ce-base", "steam-zombies"]);
        let s = SetupState::load(&f.data).unwrap();
        for p in ["mods/zombies.mod", "mods/zombies/system/zombies.u", "system/d3d8.dll", "system/widescreen.asi"] {
            assert!(s.hidden_game_paths.iter().any(|h| h == p), "{p} not in {:?}", s.hidden_game_paths);
        }
        assert!(s.hidden_game_paths.iter().all(|h| *h == h.to_ascii_lowercase()));
        assert!(s.verify_confirmed && s.vanilla_ready);
    }

    #[test]
    fn changed_stock_asks_verify_and_blocks_vanilla() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        let r = run(&f, &mut |_| false);
        assert_eq!(r.folder.changed, ["Maps/Peaks.rsm"]);
        assert_eq!(r.asks, [Ask::VerifyInSteam]);
        assert!(!r.vanilla_ready);
        assert!(!SetupState::load(&f.data).unwrap().vanilla_ready);
        // "I ran Verify", but the file is still changed: vanilla stays blocked.
        let r = run(&f, &mut yes);
        assert!(!r.vanilla_ready);
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.verify_confirmed && !s.vanilla_ready);
        // Steam put the stock file back: vanilla is ready without another question.
        write(&f.game, "Maps/Peaks.rsm", &package(3, 7, 277, 500));
        let r = run(&f, &mut |_| false);
        assert!(r.vanilla_ready && r.asks.is_empty(), "{:?}", r.asks);
    }

    #[test]
    fn check_again_unblocks_vanilla_and_leaves_new_mods_new() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        run(&f, &mut |_| false);
        let profiles = ModProfile::list(&f.data);
        add_mod(&f.game, "Zombies", "z");
        let r = check_again(&f.data, &f.stock).unwrap();
        assert_eq!(r.changed, ["Maps/Peaks.rsm"]);
        assert!(!SetupState::load(&f.data).unwrap().vanilla_ready);

        write(&f.game, "Maps/Peaks.rsm", &package(3, 7, 277, 500));
        let r = check_again(&f.data, &f.stock).unwrap();
        assert!(r.changed.is_empty() && r.mods == ["Zombies"], "{r:?}");
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.vanilla_ready && s.folder_changed(), "the new mod is still to be set up");
        assert!(!s.scan.keys().any(|k| k.contains("Zombies")));
        assert_eq!(ModProfile::list(&f.data), profiles, "no profile is made");

        std::fs::remove_dir_all(&f.game).unwrap();
        assert!(check_again(&f.data, &f.stock).is_err());
        assert!(SetupState::load(&f.data).unwrap().vanilla_ready, "the state stays as it was");
    }

    /// Reading a large folder takes seconds, and the player goes on meanwhile.
    #[test]
    fn a_check_of_the_folder_keeps_what_the_player_changed_during_it() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        assert!(SetupState::load(&f.data).unwrap().save_sources.contains_key("zombies"));
        check_again_with(&f.data, &f.stock, |game| {
            SetupState::update(&f.data, |s| {
                s.update_check = false;
                s.last_profile = Some("mine".into());
            })
            .unwrap();
            crate::launcher::profiles::rename(&f.data, "zombies", "mine").unwrap();
            scan_folder(game)
        })
        .unwrap();
        let s = SetupState::load(&f.data).unwrap();
        let sources: Vec<_> = s.save_sources.keys().map(String::as_str).collect();
        assert_eq!((s.update_check, sources, s.last_profile.as_deref()), (false, vec!["mine"], Some("mine")));
        assert!(s.verify_confirmed && s.vanilla_ready);

        // Another game folder meanwhile: what was read is not about it.
        check_again_with(&f.data, &f.stock, |game| {
            SetupState::update(&f.data, |s| *s = SetupState::new("/other".into())).unwrap();
            scan_folder(game)
        })
        .unwrap();
        assert_eq!(SetupState::load(&f.data).unwrap(), SetupState::new("/other".into()));
    }

    /// The Settings page can be used while Setup copies.
    #[test]
    fn a_setup_run_keeps_the_choice_of_the_release_check() {
        let f = fixture();
        run(&f, &mut yes);
        add_mod(&f.game, "Zombies", "z");
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        run(&f, &mut |_| {
            SetupState::update(&f.data, |s| s.update_check = false).unwrap();
            true
        });
        assert!(!SetupState::load(&f.data).unwrap().update_check);
    }

    #[test]
    fn second_run_is_idempotent() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        let profiles = ModProfile::list(&f.data);
        let overlays = (tree(&f.data.join("overlay"), true), tree(&f.data.join("overlays"), true));
        let state = SetupState::load(&f.data).unwrap();
        let r = run(&f, &mut yes);
        assert_eq!(ModProfile::list(&f.data), profiles);
        assert!(profiles.iter().all(|p| !p.ends_with("-2")), "{profiles:?}");
        assert!(r.profiles_made.is_empty());
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert!(r.copies.copied.is_empty());
        assert_eq!((tree(&f.data.join("overlay"), true), tree(&f.data.join("overlays"), true)), overlays);
        assert_eq!(SetupState::load(&f.data).unwrap(), state);
    }

    #[test]
    fn second_run_adds_new_mod_profile() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        add_mod(&f.game, "Merc", "m");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_made, ["merc"]);
        assert_eq!(ModProfile::list(&f.data), ["vanilla", "merc", "zombies"]);
        assert_eq!(read(f.data.join("overlays/merc/Save/Profiles/user.ini")), "theirs");
    }

    #[test]
    fn a_renamed_or_removed_profile_is_not_made_again() {
        use crate::launcher::profiles::{remove, rename};
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        add_mod(&f.game, "Merc", "m");
        run(&f, &mut yes);
        rename(&f.data, "zombies", "Undead").unwrap();
        remove(&f.data, "merc", false, std::time::SystemTime::now()).unwrap();
        let before = ModProfile::list(&f.data);
        add_mod(&f.game, "Ops", "o");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_made, ["ops"], "only the new mod");
        let mut left = r.left_out.clone();
        left.sort();
        assert_eq!(left, ["merc", "zombies"]);
        assert!(!r.asks.iter().any(|a| matches!(a, Ask::RefreshMod(_))), "{:?}", r.asks);
        let mut now = ModProfile::list(&f.data);
        now.retain(|n| n != "ops");
        assert_eq!(now, before);
        // Another game folder and back: still known.
        let other = f.lib.join("steamapps/common/Another copy");
        for (p, b) in stock_files() {
            write(&other, p, &b);
        }
        run_setup_in(&other, &f.data, &f.stock, &f.legacy, &mut |_| false).unwrap();
        assert!(run(&f, &mut yes).profiles_made.is_empty());
    }

    #[test]
    fn a_profile_made_before_its_layer_was_remembered_is_not_made_again() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        // The state of a version that did not remember it.
        let path = SetupState::path(&f.data);
        let mut v: serde_json::Value = serde_json::from_str(&read(path.clone())).unwrap();
        v.as_object_mut().unwrap().remove("made_layers");
        fs::write(&path, v.to_string()).unwrap();
        run(&f, &mut |_| false);
        crate::launcher::profiles::rename(&f.data, "zombies", "Undead").unwrap();
        assert!(run(&f, &mut yes).profiles_made.is_empty());
    }

    #[test]
    fn an_import_brings_a_removed_profile_back() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        run(&f, &mut yes);
        crate::launcher::profiles::remove(&f.data, "zombies", false, std::time::SystemTime::now()).unwrap();
        assert!(run(&f, &mut yes).profiles_made.is_empty());
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
        assert!(ModProfile::list(&f.data).contains(&"zombies".to_string()));
    }

    /// A run of one part, with what the progress said.
    fn part(f: &Fix, part: Part<'_>, stop: &mut dyn FnMut(Progress<'_>) -> bool) -> Result<SetupReport, SetupError> {
        let before = tree(&f.game, false);
        let r = run_setup(&f.game, &f.data, &f.stock, part, &mut yes, &mut |p| !stop(p));
        assert_eq!(tree(&f.game, false), before, "the game folder is never written");
        r
    }

    #[test]
    fn the_progress_counts_every_file_of_the_layers_to_the_end() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        add_mod(&f.game, "Merc", "m");
        write(&f.game, "Maps/New.rsm", b"map");
        let mut all: Vec<(String, usize, usize, u64, u64)> = Vec::new();
        let r = part(&f, Part::All, &mut |p| {
            all.push((p.layer.into(), p.files_done, p.files, p.bytes_done, p.bytes));
            false
        });
        let r = r.unwrap();
        let mut names: Vec<&str> = all.iter().map(|a| a.0.as_str()).collect();
        names.dedup();
        assert_eq!(names, ["steam-ce-base", "steam-merc", "steam-zombies"]);
        assert!(all.iter().all(|a| (a.2, a.4) == (6, r.layer_bytes)), "{all:?}");
        assert!(all.is_sorted_by_key(|a| (a.3, a.1)), "{all:?}");
        let last = all.last().unwrap();
        assert_eq!((last.1, last.3), (6, r.layer_bytes));
    }

    #[test]
    fn a_stopped_copy_keeps_what_is_finished_and_goes_on_later() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        add_mod(&f.game, "Merc", "m");
        // At the second file of the last layer.
        let e = part(&f, Part::Folder, &mut |p| p.layer == "steam-zombies" && p.bytes_done > 18).unwrap_err();
        assert!(e.stopped && !e.full && e.unread.is_empty(), "{e:?}");
        assert_eq!((e.layer.as_deref(), &e.made[..]), (Some("steam-zombies"), &["merc".to_string()][..]));
        assert_eq!(ModProfile::list(&f.data), ["vanilla", "merc"]);
        assert_eq!(read(f.data.join("overlays/merc/Save/Profiles/user.ini")), "theirs", "it is whole");
        assert!(!f.data.join("mods/steam-zombies").exists() && !f.data.join("mods/.steam-zombies.importing").exists());
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.unfinished && !s.vanilla_ready);
        // The lock is free, and the next run makes the rest only.
        let r = part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!((&r.profiles_made[..], r.asks.len()), (&["zombies".to_string()][..], 2), "{:?}", r.asks);
        let zombies = "m_szKeyword=Zombies\n".len() + "zombies".len();
        assert_eq!(
            r.layer_bytes, zombies as u64,
            "merc has these files already"
        );
        assert!(!SetupState::load(&f.data).unwrap().unfinished);
    }

    #[test]
    fn a_stop_in_a_later_run_does_not_undo_the_first() {
        let f = fixture();
        run(&f, &mut yes);
        add_mod(&f.game, "Zombies", "zombies");
        assert!(part(&f, Part::Folder, &mut |_| true).unwrap_err().stopped);
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.vanilla_ready && !s.unfinished && s.folder_changed());
    }

    #[test]
    fn a_source_that_goes_away_or_cannot_be_read_names_every_file() {
        let f = fixture();
        for name in ["Merc", "Zombies"] {
            add_mod(&f.game, name, "z");
        }
        write(&f.game, "Mods/Zombies/System/B.int", b"b");
        let gone = f.lib.join("gone");
        let e = run_setup(&f.game, &f.data, &f.stock, Part::Folder, &mut yes, &mut |p| {
            if p.layer == "steam-zombies" && !gone.exists() {
                fs::rename(&f.game, &gone).unwrap();
            }
            true
        });
        let e = e.unwrap_err();
        assert!(!e.stopped && !e.full);
        assert_eq!(e.unread.len(), 3, "{:?}", e.unread);
        assert_eq!((e.layer.as_deref(), &e.made[..]), (Some("steam-zombies"), &["merc".to_string()][..]));
        assert!(!f.data.join("mods/.steam-zombies.importing").exists());
        // Back again: the rest is made.
        fs::rename(&gone, &f.game).unwrap();
        assert_eq!(part(&f, Part::Folder, &mut |_| false).unwrap().profiles_made, ["zombies"]);
    }

    #[test]
    fn a_pack_alone_leaves_the_folder_and_the_other_packs_alone() {
        let f = fixture();
        add_mod(&f.game, "Merc", "m");
        let pack = make_pack(&f.lib, "CE");
        add_mod(&pack, "Ops", "o");
        let r = part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!((&r.profiles_made[..], &r.asks[..]), (&["merc".to_string()][..], &[Ask::VerifyInSteam][..]));
        assert!(SetupState::load(&f.data).unwrap().declined_packs.is_empty(), "it was not asked about");
        add_mod(&f.game, "New", "n");
        let r = part(&f, Part::Pack(&pack), &mut |_| false).unwrap();
        let mut made = r.profiles_made.clone();
        made.sort();
        assert_eq!(made, ["ops", "zombies"]);
        assert!(r.vanilla_ready, "as before");
        // Declined, it is not offered again; taken later all the same, it is.
        decline_pack(&f.data, &pack).unwrap();
        let look = || preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap().packs;
        assert!(look().is_empty());
        part(&f, Part::Pack(&pack), &mut |_| false).unwrap();
        assert_eq!(look(), std::slice::from_ref(&pack));
        // A pack that cannot be read is an error of the run.
        fs::remove_dir_all(&pack).unwrap();
        assert!(part(&f, Part::Pack(&pack), &mut |_| false).is_err());
    }

    #[test]
    fn a_preview_says_what_the_run_then_copies() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        add_mod(&f.game, "Merc", "m");
        write(&f.game, "Maps/New.rsm", b"map");
        let see = || preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
        let p = see();
        assert!(!f.data.exists(), "nothing is written");
        let of = |p: &Preview| p.profiles.iter().map(|p| (p.name.clone(), p.have, p.amount.files)).collect::<Vec<_>>();
        assert_eq!(of(&p), [("merc".into(), Have::Nothing, 2), ("zombies".into(), Have::Nothing, 2)]);
        assert_eq!(p.profiles[0].layers, ["steam-merc"]);
        // The map, and the stock mod file, which no header proves to be stock.
        assert_eq!(p.shared, Amount { files: 2, bytes: 3 + 17 });
        assert_eq!(p.saves.files, 2 * 3, "vanilla and two profiles");
        assert!(p.free.unwrap() > 0 && !p.vanilla_ready);
        let r = part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!(p.to_copy.bytes, r.layer_bytes + p.saves.bytes);
        assert_eq!(p.to_copy.files, 6 + r.copies.copied.len());

        let p = see();
        assert!(p.profiles.iter().all(|p| p.have == Have::Same) && p.to_copy == Amount::default(), "{p:?}");
        assert!(p.vanilla_ready, "the player said that Verify ran");
        crate::launcher::profiles::rename(&f.data, "merc", "Soldiers").unwrap();
        add_mod(&f.game, "Zombies", "zombies, version 2");
        let p = see();
        assert_eq!(of(&p), [("merc".into(), Have::LeftOut, 2), ("zombies".into(), Have::Other, 2)]);
        assert_eq!(p.to_copy, Amount::default());
        assert_eq!((p.refresh.files, p.refresh.bytes), (2, 20 + 18), "its own layer only");
        fs::remove_file(f.game.join("System/Core.u")).unwrap();
        assert_eq!(preview(&f.game, &f.data, &f.stock, Part::Folder), Err(CheckError::NotAGameFolder));
    }

    /// The data folder as a kill at this moment would leave it.
    fn as_killed_now(data: &Path, to: &Path) {
        let _ = fs::remove_dir_all(to);
        for (rel, bytes) in tree(data, true) {
            if rel != "game.lock" {
                write(to, &rel, &bytes);
            }
        }
    }

    #[test]
    fn a_profile_that_was_finished_before_a_kill_gets_its_saves_later() {
        let mut f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        add_mod(&f.game, "Merc", "m");
        let killed = f.lib.join("killed");
        let r = part(&f, Part::Folder, &mut |p| {
            if p.layer == "steam-zombies" && !killed.exists() {
                as_killed_now(&f.data, &killed);
            }
            false
        });
        r.unwrap();
        f.data = killed;
        assert_eq!(ModProfile::list(&f.data), ["vanilla", "merc"]);
        assert_eq!(read(f.data.join("overlays/merc/Save/Profiles/user.ini")), "theirs", "before its profile");
        // As an earlier version left it: the profile without its saves.
        fs::remove_dir_all(f.data.join("overlays/merc")).unwrap();
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.unfinished && !s.vanilla_ready && s.setup_layers.contains("steam-merc"));
        assert_eq!(s.made_layers.iter().collect::<Vec<_>>(), ["steam-merc"], "zombies is still to be made");
        let look = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
        assert_eq!(look.saves.files, 6, "of Vanilla, merc and zombies: {look:?}");
        let r = part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!(r.profiles_made, ["zombies"]);
        for name in ["merc", "zombies"] {
            assert_eq!(read(f.data.join(format!("overlays/{name}/Save/Profiles/user.ini"))), "theirs", "{name}");
        }
    }

    #[test]
    fn a_pack_copy_that_is_killed_leaves_the_packs_binds_with_the_profile_that_is_there() {
        let mut f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        part(&f, Part::Folder, &mut |_| false).unwrap();
        assert!(!SetupState::load(&f.data).unwrap().unfinished);
        let pack = folder_with(&f.lib, "CE", &["System/R6ModernMenus.u"]);
        add_mod(&pack, "Merc", "m");
        add_mod(&pack, "Ops", "ops");
        write(&pack, "Save/Profiles/user.ini", b"the pack's");
        write(&pack, "Save/Plan/Peaks/Mission/Pack.pln", b"the pack's plan");
        let killed = f.lib.join("killed");
        let r = part(&f, Part::Pack(&pack), &mut |p| {
            if p.layer == "ops" && !killed.exists() {
                as_killed_now(&f.data, &killed);
            }
            false
        });
        r.unwrap();
        f.data = killed;
        assert_eq!(ModProfile::list(&f.data), ["vanilla", "merc", "zombies"]);
        // The player starts it at once.
        let r = ModProfile::load(&f.data, "merc").unwrap().resolve(&f.data).unwrap();
        assert_eq!(read(r.overlay.join("Save/Profiles/user.ini")), "the pack's");
        assert_eq!(read(r.overlay.join("Save/Plan/Peaks/Mission/Pack.pln")), "the pack's plan");
        let before = tree(&r.overlay, true);
        let made = part(&f, Part::Pack(&pack), &mut |_| false).unwrap();
        assert_eq!(made.profiles_made, ["ops"]);
        assert_eq!(tree(&r.overlay, true), before);
    }

    /// A profile of one mod, and then a game folder where that mod builds on another one, new here.
    fn to_refresh_with_a_new_layer() -> Fix {
        let f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        run(&f, &mut yes);
        add_mod(&f.game, "Zombies", "zombies, version 2");
        write(&f.game, "Mods/Zombies.mod", b"m_szKeyword=Zombies\nm_aExtraModMaps=Ops\n");
        add_mod(&f.game, "Ops", "ops");
        f
    }

    #[test]
    fn a_stopped_refresh_takes_the_layers_that_it_added_away_again() {
        let f = to_refresh_with_a_new_layer();
        let before = mod_files(&f.data);
        let r = part(&f, Part::Folder, &mut |p| p.layer == "steam-zombies");
        assert!(r.unwrap_err().stopped);
        assert_eq!(mod_files(&f.data), before);
        part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!(read(f.data.join("mods/steam-ops/Mods/Ops/System/Ops.u")), "ops");
    }

    #[test]
    fn a_layer_that_a_killed_refresh_added_is_brought_up_to_date_by_the_next() {
        let mut f = to_refresh_with_a_new_layer();
        let killed = f.lib.join("killed");
        let r = part(&f, Part::Folder, &mut |p| {
            if p.layer == "steam-zombies" && !killed.exists() {
                as_killed_now(&f.data, &killed);
            }
            false
        });
        r.unwrap();
        f.data = killed;
        assert!(f.data.join("mods/steam-ops").is_dir());
        add_mod(&f.game, "Ops", "ops, version 2");
        part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!(read(f.data.join("mods/steam-ops/Mods/Ops/System/Ops.u")), "ops, version 2");
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "zombies, version 2");
    }

    /// The profiles and their mod files; and what a refresh works with, which must be gone.
    fn mod_files(data: &Path) -> Vec<(String, String)> {
        let mut out = tree(data, true);
        out.retain(|(rel, _)| rel != "game.lock" && rel != "setup.json" && !rel.starts_with("overlay"));
        out.into_iter().map(|(rel, b)| (rel, String::from_utf8_lossy(&b).into_owned())).collect()
    }

    /// Two profiles from the game folder, which then has other files for both and their shared
    /// layer.
    fn to_refresh() -> Fix {
        let f = fixture();
        add_mod(&f.game, "Zombies", "zombies");
        add_mod(&f.game, "Merc", "m");
        write(&f.game, "Maps/New.rsm", b"map");
        run(&f, &mut yes);
        write(&f.data, "mods/steam-zombies/mine.txt", b"mine");
        add_mod(&f.game, "Zombies", "ZOMBIES");
        write(&f.game, "Mods/Zombies/System/Extra.u", b"extra");
        write(&f.game, "Maps/New.rsm", b"other map");
        write(&f.game, "Mods/Merc/System/More.int", b"more");
        f
    }

    #[test]
    fn a_refresh_that_is_stopped_or_killed_leaves_every_profile_as_it_was() {
        let f = to_refresh();
        let before = mod_files(&f.data);
        let killed = f.lib.join("killed");
        let mut n = 0;
        loop {
            let mut at = 0;
            let r = part(&f, Part::Folder, &mut |_| {
                at += 1;
                if at > n {
                    as_killed_now(&f.data, &killed);
                }
                at > n
            });
            let Err(e) = r else { break };
            assert!(e.stopped, "{e}");
            assert_eq!(mod_files(&f.data), before, "stopped at {n}");
            crate::launcher::profiles::purge_old(&killed, std::time::SystemTime::now());
            assert_eq!(mod_files(&killed), before, "killed at {n}");
            n += 1;
        }
        assert!(n > 8, "{n}");
        let layer = f.data.join("mods/steam-zombies");
        assert_eq!(read(layer.join("Mods/Zombies/System/Zombies.u")), "ZOMBIES");
        assert_eq!(read(layer.join("mine.txt")), "mine");
        assert_eq!(read(f.data.join("mods/steam-ce-base/Maps/New.rsm")), "other map");
        for name in ["merc", "zombies"] {
            let r = crate::launcher::profiles::repair(&f.data, name).unwrap();
            assert!(r.copied.is_empty() && r.unchecked.is_empty(), "{r:?}");
        }
    }

    #[test]
    fn a_stop_after_the_last_copy_of_a_refresh_changes_nothing() {
        let f = to_refresh();
        let before = mod_files(&f.data);
        // The profile files are the last thing that it writes before it begins.
        let last = f
            .data
            .join("mods/.refreshing/new/mod-profiles/zombies.json");
        let e = part(&f, Part::Folder, &mut |_| last.exists()).unwrap_err();
        assert!(e.stopped, "{e}");
        assert_eq!(mod_files(&f.data), before);
    }

    /// It would make a layer of the player's look like a folder of ours.
    #[test]
    fn a_refresh_never_takes_a_file_with_the_name_of_ours() {
        let f = to_refresh();
        for file in [
            ".open-r63-staging",
            "Mods/.open-r63-staging",
            "Mods/Zombies/.Open-R63-Staging",
        ] {
            write(&f.game, file, b"");
        }
        part(&f, Part::Folder, &mut |_| false).unwrap();
        assert_eq!(
            read(
                f.data
                    .join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")
            ),
            "ZOMBIES"
        );
        let found: Vec<_> = tree(&f.data, false)
            .into_iter()
            .filter(|e| {
                format!("{e:?}")
                    .to_lowercase()
                    .contains(".open-r63-staging")
            })
            .collect();
        assert!(found.is_empty(), "{found:?}");
    }

    /// Windows reads `campaign.` and `campaign` as one name, and earlier versions made the first.
    #[test]
    fn setup_makes_no_second_name_for_a_profile() {
        let f = fixture();
        let old = ModProfile {
            name: "campaign.".into(),
            layers: Vec::new(),
            ..ModProfile::vanilla()
        };
        for made_by_setup in [false, true] {
            ModProfile {
                made_by_setup,
                ..old.clone()
            }
            .save(&f.data)
            .unwrap();
            add_mod(&f.game, "campaign.", "c");
            let look = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
            assert_eq!(look.profiles[0].have, Have::Theirs);
            let r = run(&f, &mut yes);
            assert!(
                r.profiles_made.is_empty() && r.profiles_refreshed.is_empty(),
                "{r:?}"
            );
            assert_eq!(ModProfile::list(&f.data), ["vanilla", "campaign."]);
            assert!(
                ModProfile::load(&f.data, "campaign.")
                    .unwrap()
                    .layers
                    .is_empty()
            );
        }
    }

    #[test]
    fn a_preview_does_not_take_a_file_that_cannot_be_read_for_an_older_one() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        let file = f
            .data
            .join("mods/steam-zombies/Mods/Zombies/System/Zombies.u");
        crate::test_fs::unreadable(&file, || {
            let e = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap_err();
            assert!(
                crate::test_fs::names(&check_error_text(&e), &file),
                "{e:?}"
            );
        });
    }

    /// The stock files under `lib/name`, with these files besides.
    fn folder_with(lib: &Path, name: &str, more: &[&str]) -> PathBuf {
        let dir = lib.join(name);
        for (p, b) in stock_files() {
            write(&dir, p, &b);
        }
        more.iter().for_each(|p| write(&dir, p, b"x"));
        real(&dir)
    }

    #[test]
    fn only_a_community_edition_folder_is_a_pack() {
        let f = fixture();
        // Steam's own Athena Sword is a game folder of its own beside this one.
        folder_with(
            &f.lib.join("steamapps/common"),
            "Rainbow Six 3 Gold 19840",
            &["Mods/AthenaSword.mod", "Mods/AthenaSword/System/ASGame.u", "Mods/NewOperative/Maps/a.rsm"],
        );
        folder_with(&f.lib, "Another game folder", &["Mods/IronWrath.mod", "System/OpenRVS.u"]);
        folder_with(&f.lib, "Stock", &[]);
        let packs = [
            // As it is now, and an older one.
            folder_with(
                &f.lib,
                "A 2.6",
                &["Mods/SupplyDrop.mod", "Mods/PMCCommand.mod.disabled", "System/R6ModernMenus.u", "System/OpenRVS.u"],
            ),
            folder_with(&f.lib, "B older", &["Mods/SupplyDrop.mod", "Mods/Zombies.mod", "System/r6modernmenus.u"]),
            // Copied over the game's own folder.
            folder_with(
                &f.lib.join("steamapps/common"),
                "Rainbow Six 3 Gold with it",
                &["Mods/AthenaSword.mod", "Mods/SupplyDrop.mod", "System/R6ModernMenus.u"],
            ),
        ];
        let mut found = find_pack_folders(&f.game, std::slice::from_ref(&f.lib));
        found.sort();
        assert_eq!(found, packs);
        let look = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
        assert_eq!(look.packs.len(), 3);
    }

    #[test]
    fn refresh_declined_keeps_layer() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        run(&f, &mut yes);
        add_mod(&f.game, "Zombies", "version 2");
        let r = run(&f, &mut |a| !matches!(a, Ask::RefreshMod(_)));
        assert!(r.asks.contains(&Ask::RefreshMod("zombies".into())), "{:?}", r.asks);
        assert!(r.profiles_refreshed.is_empty() && r.profiles_made.is_empty());
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "v1");
        // Agreed: the layer is refreshed.
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "version 2");
    }

    /// Also when it is the name of the mod's file.
    #[test]
    fn a_refresh_keeps_the_name_that_the_player_typed() {
        use crate::launcher::profiles::rename;
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        add_mod(&f.game, "RandomOps", "v1");
        write(
            &f.game,
            "Mods/RandomOps/System/R6Mod.int",
            b"[RandomOps]\nModName=Night Patrol\n",
        );
        run(&f, &mut yes);
        let shown = |name: &str| ModProfile::load(&f.data, name).unwrap().shown();
        assert_eq!(
            (shown("zombies"), shown("randomops")),
            ("Zombies".into(), "Night Patrol".into())
        );
        rename(&f.data, "zombies", "zombies").unwrap();
        rename(&f.data, "randomops", "RandomOps").unwrap();
        add_mod(&f.game, "Zombies", "version 2");
        add_mod(&f.game, "RandomOps", "version 2");
        let look = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
        let mut names = look.shown();
        names.sort();
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed.len(), 2, "{r:?}");
        assert_eq!(
            (shown("zombies"), shown("RandomOps")),
            ("zombies".into(), "RandomOps".into())
        );
        assert_eq!(
            names,
            ["RandomOps", "zombies"],
            "what the player knows them by"
        );
    }

    #[test]
    fn a_refresh_adds_and_keeps_what_it_replaces() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        write(&f.game, "Mods/Zombies/System/Old.int", b"old");
        run(&f, &mut yes);
        let layer = f.data.join("mods/steam-zombies/Mods/Zombies/System");
        write(&f.data, "mods/steam-zombies/Mods/Zombies/System/mine.txt", b"mine");
        // The same size: only the bytes tell.
        add_mod(&f.game, "Zombies", "v2");
        write(&f.game, "Mods/Zombies/System/New.int", b"new");
        fs::remove_file(f.game.join("Mods/Zombies/System/Old.int")).unwrap();
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert_eq!(r.layer_bytes, 5, "two files");
        assert!(r.on_kept_layers.is_empty(), "{:?}", r.on_kept_layers);
        assert_eq!(read(layer.join("Zombies.u")), "v2");
        assert_eq!(read(layer.join("New.int")), "new");
        assert_eq!((read(layer.join("Old.int")), read(layer.join("mine.txt"))), ("old".into(), "mine".into()));
        assert_eq!(read(f.data.join("kept/steam-zombies/Mods/Zombies/System/Zombies.u")), "v1");
        // The record is the new source's: nothing to repair.
        let r = crate::launcher::profiles::repair(&f.data, "zombies").unwrap();
        assert!(r.copied.is_empty() && r.unchecked.is_empty(), "{r:?}");
    }

    #[test]
    fn setup_and_import_wait_for_the_game_to_end() {
        let f = fixture();
        let _game = crate::launcher::GameLock::take(&f.data).unwrap().unwrap();
        assert!(run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut yes).unwrap_err().contains("running"));
        let pack = make_pack(&f.lib, "CE");
        assert!(
            import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH)
                .unwrap_err()
                .text
                .contains("running")
        );
        assert!(!f.data.join("mods").exists() && !SetupState::path(&f.data).exists());
    }

    #[test]
    fn setup_reads_its_state_after_finishing_an_interrupted_rename() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        let saves = SetupState::load(&f.data).unwrap().save_sources["zombies"].clone();
        write(&f.data, ".renaming.json", br#"{"from":"zombies","to":"undead"}"#);
        run(&f, &mut yes);
        assert!(ModProfile::list(&f.data).contains(&"undead".to_string()));
        assert_eq!(SetupState::load(&f.data).unwrap().save_sources.get("undead"), Some(&saves));
    }

    #[test]
    fn hand_made_profile_untouched() {
        let f = fixture();
        let mine = ModProfile {
            name: "zombies".into(),
            mod_keyword: "Zombies".into(),
            layers: vec!["mine".into(), "zombies".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        mine.save(&f.data).unwrap();
        write(&f.data, "mods/mine/a.txt", b"mine");
        write(&f.data, "mods/zombies/Mods/Zombies/System/Zombies.u", b"old");
        let json = fs::read(f.data.join("mod-profiles/zombies.json")).unwrap();
        add_mod(&f.game, "Zombies", "new");
        let r = run(&f, &mut yes);
        assert!(!r.asks.iter().any(|a| matches!(a, Ask::RefreshMod(_))), "{:?}", r.asks);
        assert!(!r.profiles_made.contains(&"zombies".to_string()));
        assert!(r.profiles_refreshed.is_empty());
        assert_eq!(fs::read(f.data.join("mod-profiles/zombies.json")).unwrap(), json);
        assert_eq!(read(f.data.join("mods/mine/a.txt")), "mine");
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "old");
    }

    #[test]
    fn pack_folder_next_to_library_is_offered() {
        let f = fixture();
        let pack = f.lib.join("Rainbow Six 3 Community Edition");
        for (p, b) in stock_files() {
            write(&pack, p, &b);
        }
        add_mod(&pack, "Zombies", "z");
        write(&pack, "System/R6ModernMenus.u", b"menus");
        let pack = real(&pack);
        assert_eq!(find_pack_folders(&f.game, std::slice::from_ref(&f.lib)), std::slice::from_ref(&pack));
        let pack_before = tree(&pack, false);
        let r = run(&f, &mut yes);
        assert_eq!(r.asks, [Ask::ImportPack(pack.clone())]);
        assert_eq!(r.profiles_made, ["zombies"]);
        assert!(ModProfile::load(&f.data, "zombies").unwrap().made_by_setup);
        assert_eq!(read(f.data.join("overlays/zombies/Save/Profiles/user.ini")), "theirs");
        assert_eq!(tree(&pack, false), pack_before, "the pack folder is never written");
        // Declined: nothing is made.
        let g = fixture();
        let pack = g.lib.join("CE");
        for (p, b) in stock_files() {
            write(&pack, p, &b);
        }
        add_mod(&pack, "Zombies", "z");
        write(&pack, "System/R6ModernMenus.u", b"menus");
        let r = run(&g, &mut |_| false);
        assert_eq!(r.asks.len(), 1);
        assert!(r.profiles_made.is_empty() && !g.data.join("mods").exists());
    }

    #[test]
    fn the_game_folder_is_not_a_pack() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        assert!(find_pack_folders(&f.game, std::slice::from_ref(&f.lib)).is_empty());
    }

    #[test]
    fn folder_changed_after_new_file() {
        let f = fixture();
        run(&f, &mut yes);
        let s = SetupState::load(&f.data).unwrap();
        assert!(!s.folder_changed());
        write(&f.game, "Maps/New.rsm", b"new");
        assert!(s.folder_changed());
    }

    #[test]
    fn a_folder_that_is_not_the_game_is_refused() {
        let f = fixture();
        fs::remove_file(f.game.join("System/Core.u")).unwrap();
        let e = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut yes).unwrap_err();
        assert!(e.contains("not a Rainbow Six 3 install"), "{e}");
        assert!(!f.data.exists(), "nothing written");
    }

    fn make_pack(lib: &Path, name: &str) -> PathBuf {
        let pack = lib.join(name);
        for (p, b) in stock_files() {
            write(&pack, p, &b);
        }
        add_mod(&pack, "Zombies", "z");
        write(&pack, "System/R6ModernMenus.u", b"menus");
        real(&pack)
    }

    /// A game with no mods, played on Linux: another `RavenShield.exe`, copies of programs put
    /// aside and a screenshot. There is nothing to make a profile of.
    #[test]
    fn a_folder_without_mods_gives_no_modded_profile() {
        let f = fixture();
        write(&f.game, "system/ravenshield.exe", b"MZ another");
        write(&f.game, "Core.dll", b"MZ core");
        write(&f.game, "system/backup exe and core/Core.dll", b"MZ core");
        write(&f.game, "system/backup exe and core/RavenShield.exe", b"MZ stock");
        write(&f.game, "system/Shot-0001.bmp", b"BM");
        let r = run(&f, &mut |_| false);
        assert!(r.profiles_made.is_empty(), "{:?}", r.profiles_made);
        assert!(r.vanilla_ready);
    }

    #[test]
    fn added_files_only_give_a_modded_profile_without_verify() {
        let f = fixture();
        write(&f.game, "Maps/Custom.rsm", b"custom map");
        write(&f.game, "System/d3d8.dll", b"proxy");
        let r = run(&f, &mut yes);
        assert!(r.asks.is_empty(), "{:?}", r.asks);
        assert!(r.vanilla_ready);
        assert_eq!(r.profiles_made, [MODDED]);
        let p = ModProfile::load(&f.data, MODDED).unwrap();
        assert!(p.made_by_setup);
        assert_eq!((p.mod_keyword.as_str(), p.layers.as_slice()), ("RavenShield", &["steam-modded".to_string()][..]));
        let layer = f.data.join("mods/steam-modded");
        assert_eq!(tree(&layer, true), [("Maps/Custom.rsm".to_string(), b"custom map".to_vec())]);
        assert_eq!(read(f.data.join("overlays/modded/Save/Profiles/user.ini")), "theirs");
    }

    #[test]
    fn changed_stock_without_a_mod_file_gives_a_modded_profile_and_asks_verify() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        write(&f.game, "System/RavenShield.ini", b"[Core.System]\r\nCurrentMod=CustomOps\r\n");
        let r = run(&f, &mut |_| false);
        assert_eq!(r.asks, [Ask::VerifyInSteam]);
        assert!(!r.vanilla_ready);
        assert_eq!(r.profiles_made, [MODDED]);
        let p = ModProfile::load(&f.data, MODDED).unwrap();
        assert_eq!(p.mod_keyword, "CustomOps");
        let layer = f.data.join("mods/steam-modded");
        assert_eq!(fs::read(layer.join("Maps/Peaks.rsm")).unwrap(), package(9, 7, 277, 500));
        assert!(layer.join("System/RavenShield.ini").is_file());
        // A stock path that cannot be proven stock is kept too: Verify will replace it.
        assert!(layer.join("System/Default.ini").is_file());
    }

    #[test]
    fn a_declined_pack_is_not_offered_again() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        let r = run(&f, &mut |_| false);
        assert_eq!(r.asks, [Ask::ImportPack(pack.clone())]);
        assert_eq!(SetupState::load(&f.data).unwrap().declined_packs, [pack]);
        let r = run(&f, &mut yes);
        assert!(r.asks.is_empty() && r.profiles_made.is_empty(), "{r:?}");
    }

    #[test]
    fn another_game_folder_keeps_the_last_played_profile() {
        let f = fixture();
        run(&f, &mut yes);
        let mut s = SetupState::load(&f.data).unwrap();
        s.game_dir = f.lib.join("the old game folder");
        s.last_profile = Some("overhaul".into());
        s.save(&f.data).unwrap();
        run(&f, &mut yes);
        let s = SetupState::load(&f.data).unwrap();
        assert_eq!(s.game_dir, real(&f.game));
        assert_eq!(s.last_profile.as_deref(), Some("overhaul"));
    }

    #[test]
    fn a_failed_pack_import_is_reported_and_setup_goes_on() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        write(&pack, "Mods/Vanilla.mod", b"m_szKeyword=Vanilla\n");
        let r = run(&f, &mut yes);
        assert_eq!(r.pack_errors.len(), 1, "{:?}", r.pack_errors);
        assert_eq!(r.pack_errors[0].0, pack);
        assert!(r.pack_errors[0].1.contains("vanilla"), "{}", r.pack_errors[0].1);
        assert!(SetupState::load(&f.data).is_some(), "state saved");
        assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "theirs");
    }

    #[test]
    fn an_interrupted_run_fills_the_overlay_next_time() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        // As if the run had stopped after making the profile, before copying the saves.
        fs::remove_dir_all(f.data.join("overlays/zombies")).unwrap();
        let r = run(&f, &mut yes);
        assert!(r.profiles_made.is_empty());
        assert_eq!(read(f.data.join("overlays/zombies/Save/Profiles/user.ini")), "theirs");
        assert_eq!(read(f.data.join("overlays/zombies/Save/Plan/Peaks/Mission/Mine.pln")), "plan");
    }

    #[test]
    fn pack_profile_takes_the_pack_saves_first() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        write(&pack, "Save/Profiles/user.ini", b"pack");
        write(&pack, "Save/Plan/Custom/Mission/Pack.pln", b"pack plan");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_made, ["zombies"]);
        let o = f.data.join("overlays/zombies/Save");
        assert_eq!(read(o.join("Profiles/user.ini")), "pack");
        assert_eq!(read(o.join("Plan/Custom/Mission/Pack.pln")), "pack plan");
        assert_eq!(read(o.join("Plan/Peaks/Mission/Mine.pln")), "plan", "the game folder's fill the gaps");
        assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "theirs");
    }

    #[test]
    fn a_pack_profile_takes_the_players_settings_from_the_game_folder() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        let binds = || preview(&f.game, &f.data, &f.stock, Part::Pack(&pack)).unwrap().pack_binds;
        assert!(!binds(), "the pack has none");
        write(&pack, "Save/Profiles/user.ini", "[Engine.Input]\nR=Reload\n[Engine.R6GameOptions]\nCharacterName=XX\nHUDShowReticule=False\nHUDShowWeaponInfo=False\n".as_bytes());
        write(&f.game, "Save/Profiles/user.ini", "[Engine.Input]\nR=Hold\n[Engine.R6GameOptions]\nCharacterName=Ding\nHUDShowWeaponInfo=False\n".as_bytes());
        assert!(binds());
        let r = run(&f, &mut yes);
        assert!(!binds(), "no new profile is left");
        let left: Vec<_> = r.copies.skipped_existing.iter().filter(|p| p.ends_with("Save/Profiles/user.ini")).collect();
        assert_eq!(left, Vec::<&PathBuf>::new(), "this run made it");
        assert_eq!(
            read(f.data.join("overlays/zombies/Save/Profiles/user.ini")),
            "[Engine.Input]\nR=Reload\n[Engine.R6GameOptions]\nCharacterName=Ding\nHUDShowReticule=True\nHUDShowWeaponInfo=False\n"
        );
    }

    #[test]
    fn a_new_mod_profile_takes_its_folders_binds_not_vanillas() {
        let f = fixture();
        write(&f.data, "overlay/Save/Profiles/user.ini", b"mine");
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "mine");
        assert_eq!(read(f.data.join("overlays/zombies/Save/Profiles/user.ini")), "theirs");
    }

    #[test]
    fn an_unreadable_profile_keeps_shared_layers() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut yes);
        // Its name field does not match its file name, so it does not load as a profile.
        write(&f.data, "mod-profiles/other.json", br#"{"name": "wrong", "mod_keyword": "X", "layers": ["steam-ce-base"]}"#);
        write(&f.game, "System/Default.ini", b"[Engine.Engxne]\r\n");
        add_mod(&f.game, "Zombies", "z2");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert_eq!(read(f.data.join("mods/steam-ce-base/System/Default.ini")), "[Engine.Engine]\r\n");
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "z2");
        // A file that is not even JSON keeps every layer.
        write(&f.data, "mod-profiles/other.json", b"not json");
        add_mod(&f.game, "Zombies", "z3");
        run(&f, &mut yes);
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "z2");
    }

    #[test]
    fn a_game_flag_wins_over_the_remembered_folder() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        run(&f, &mut |_: &Ask| false);
        let r = resolve_game(Some(Path::new("/elsewhere/rs3")), &f.data).unwrap();
        assert_eq!(r.game_dir, PathBuf::from("/elsewhere/rs3"));
        assert!(r.hidden_game_paths.is_empty() && r.vanilla_ready && !r.folder_changed);
    }

    #[test]
    fn the_remembered_folder_brings_its_hidden_paths_and_vanilla_state() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        write(&f.game, "System/d3d8.dll", b"proxy");
        // No Verify: the mods may have changed files the stock list cannot prove.
        run(&f, &mut |_: &Ask| false);
        let r = resolve_game(None, &f.data).unwrap();
        assert_eq!(r.game_dir, real(&f.game));
        assert!(r.hidden_game_paths.contains("system/d3d8.dll"), "{:?}", r.hidden_game_paths);
        assert!(r.hidden_game_paths.contains("mods/zombies.mod"), "{:?}", r.hidden_game_paths);
        assert!(!r.vanilla_ready && !r.folder_changed);
        run(&f, &mut yes);
        assert!(resolve_game(None, &f.data).unwrap().vanilla_ready);
    }

    #[test]
    fn a_changed_folder_is_noticed() {
        let f = fixture();
        run(&f, &mut yes);
        assert!(!resolve_game(None, &f.data).unwrap().folder_changed);
        add_mod(&f.game, "Zombies", "z");
        let r = resolve_game(None, &f.data).unwrap();
        assert!(r.folder_changed && r.vanilla_ready);
        // A mod that was copied over the game's own files.
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 501));
        assert!(!resolve_game(None, &f.data).unwrap().vanilla_ready);
    }

    #[test]
    fn no_setup_means_the_game_folder_here() {
        let dir = tempfile::tempdir().unwrap();
        let r = resolve_game(None, dir.path()).unwrap();
        assert_eq!(r.game_dir, PathBuf::from("game"));
        assert!(r.hidden_game_paths.is_empty() && r.vanilla_ready && !r.folder_changed);
        fs::write(SetupState::path(dir.path()), "not json").unwrap();
        let e = resolve_game(None, dir.path()).unwrap_err();
        assert!(e.contains("run `rs3 setup` again"), "{e}");
    }
    #[test]
    fn a_refresh_keeps_the_layers_hidden_gadgets_and_feature_list_the_player_added() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        run(&f, &mut yes);
        // As `rs3 mods ect-fix` and the gear menu settings do.
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        p.layers.push("ect-fix".into());
        p.hidden_gadgets = vec!["LegacyDescHolo".into()];
        p.features = Some("ce-2.6".into());
        p.original_hud = true;
        p.save(&f.data).unwrap();
        write(&f.data, "mods/ect-fix/System/Fix.u", b"fix");
        add_mod(&f.game, "Zombies", "version 2");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        let p = ModProfile::load(&f.data, "zombies").unwrap();
        assert_eq!(p.layers, ["steam-ce-base", "steam-zombies", "ect-fix"]);
        assert_eq!(p.hidden_gadgets, ["LegacyDescHolo"]);
        assert_eq!(p.features.as_deref(), Some("ce-2.6"));
        assert!(p.original_hud);
        assert_eq!(read(f.data.join("mods/ect-fix/System/Fix.u")), "fix");
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "version 2");
    }

    /// Our own layers come with the program: a refresh leaves them, and what the profile says of them.
    #[test]
    fn a_refresh_leaves_the_built_in_layers_alone() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        add_mod(&f.game, "Merc", "v1");
        run(&f, &mut yes);
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        crate::builtin_layers::play_layers(&p, &f.data, true).unwrap();
        p.layers.push("smart-target".into());
        p.save(&f.data).unwrap();
        let ours = || ["smart-target", "ect-fix"].map(|l| tree(&f.data.join("mods").join(l), true));
        let before = ours();
        assert!(before.iter().all(|t| t.len() > 2), "{before:?}");
        add_mod(&f.game, "Zombies", "version 2");
        add_mod(&f.game, "Merc", "version 2");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed.len(), 2, "{:?}", r.profiles_refreshed);
        assert_eq!(ours(), before);
        for l in ["smart-target", "ect-fix"] {
            assert!(!f.data.join("kept").join(l).exists());
            assert!(!SourceRecord::path(&f.data.join("mods"), l).exists());
        }
        let layers = |n: &str| ModProfile::load(&f.data, n).unwrap().layers;
        assert_eq!(layers("zombies"), ["steam-ce-base", "steam-zombies", "smart-target"]);
        assert_eq!(layers("merc"), ["steam-ce-base", "steam-merc"]);
    }

    #[test]
    fn a_refresh_gives_an_old_profile_the_packs_feature_list() {
        let f = fixture();
        add_mod(&f.game, "SupplyDrop", "v1");
        run(&f, &mut yes);
        assert_eq!(ModProfile::load(&f.data, "overhaul").unwrap().features, None);
        // The folder now holds the pack that has a list.
        write(&f.game, "System/R6CEMenuHD.u", b"hd");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["overhaul"]);
        assert_eq!(ModProfile::load(&f.data, "overhaul").unwrap().features.as_deref(), Some("ce-2.6"));
    }

    #[test]
    fn steam_and_pack_layers_are_apart_and_the_first_profile_keeps_its_name() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "steam");
        let pack = f.lib.join("CE");
        for (p, b) in stock_files() {
            write(&pack, p, &b);
        }
        add_mod(&pack, "Zombies", "pack");
        write(&pack, "System/R6ModernMenus.u", b"menus");
        add_mod(&pack, "Merc", "m");
        let r = run(&f, &mut yes);
        // Made from the Steam folder first; the pack's zombies is not asked about in this run.
        assert!(!r.asks.iter().any(|a| matches!(a, Ask::RefreshMod(_))), "{:?}", r.asks);
        let mut made = r.profiles_made.clone();
        made.sort();
        assert_eq!(made, ["merc", "zombies"]);
        assert_eq!(ModProfile::load(&f.data, "zombies").unwrap().layers, ["steam-ce-base", "steam-zombies"]);
        assert_eq!(ModProfile::load(&f.data, "merc").unwrap().layers, ["ce-base", "merc"]);
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "steam");
        assert!(!f.data.join("mods/zombies").exists(), "no profile uses the pack's zombies layer: not copied");
        // A later run asks before the pack's zombies replaces the Steam folder's; declined, nothing
        // is copied and no profile is said to use a layer it does not use.
        let bytes_before = tree(&f.data.join("mods"), true);
        let r = run(&f, &mut |a| !matches!(a, Ask::RefreshMod(_)));
        assert!(r.asks.contains(&Ask::RefreshMod("zombies".into())), "{:?}", r.asks);
        assert_eq!(ModProfile::load(&f.data, "zombies").unwrap().layers, ["steam-ce-base", "steam-zombies"]);
        assert!(r.on_kept_layers.is_empty(), "{:?}", r.on_kept_layers);
        assert_eq!(r.layer_bytes, 0);
        assert_eq!(tree(&f.data.join("mods"), true), bytes_before);
    }

    #[test]
    fn an_interrupted_first_run_hides_nothing_of_the_stock_game() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        write(&f.game, "System/d3d8.dll", b"proxy");
        // Stopped at the Verify question (Ctrl-C).
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut |a| {
                assert!(*a != Ask::VerifyInSteam, "stopped here");
                true
            })
        }));
        assert!(stopped.is_err());
        let s = SetupState::load(&f.data).expect("the early state");
        assert!(!s.scan.is_empty() && !s.vanilla_ready);
        let r = resolve_game(None, &f.data).unwrap();
        assert!(!r.folder_changed && !r.vanilla_ready);
        let hidden: Vec<_> = r.hidden_game_paths.into_iter().collect();
        assert_eq!(hidden, ["system/d3d8.dll"], "only the added proxy");
    }

    #[test]
    fn with_no_scan_nothing_is_new() {
        let now: Scan = [("System/Core.dll".to_string(), (1, 1)), ("System/Core.u".to_string(), (1, 1))].into();
        assert!(new_natives(&Scan::new(), &now).is_empty());
    }

    #[test]
    fn a_refresh_writes_the_profile_file_in_its_own_spelling() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        let made = ModProfile {
            name: "Zombies".into(),
            mod_keyword: "Zombies".into(),
            layers: vec!["steam-ce-base".into(), "steam-zombies".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: true,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        made.save(&f.data).unwrap();
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["Zombies"]);
        let files: Vec<_> = fs::read_dir(f.data.join("mod-profiles")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(files, ["Zombies.json"]);
        assert!(ModProfile::load(&f.data, "Zombies").unwrap().made_by_setup);
    }

    #[test]
    fn a_new_profile_on_a_layer_already_there_is_reported() {
        let f = fixture();
        write(&f.data, "mods/steam-zombies/old.txt", b"orphan");
        add_mod(&f.game, "Zombies", "z");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_made, ["zombies"]);
        assert_eq!(r.on_kept_layers, [("zombies".to_string(), vec!["steam-zombies".to_string()])]);
        assert_eq!(read(f.data.join("mods/steam-zombies/old.txt")), "orphan");
    }

    #[test]
    fn a_changed_ravenshield_mod_is_kept_in_the_modded_layer() {
        let f = fixture();
        write(&f.game, "Mods/RavenShield.mod", b"[Engine.R6Mod]\r\nm_aExtraPaths=..\\Mods\\Mine\\*.u\r\n");
        let r = run(&f, &mut |_| false);
        assert_eq!(r.folder.changed, ["Mods/RavenShield.mod"]);
        assert_eq!(r.profiles_made, [MODDED]);
        assert!(read(f.data.join("mods/steam-modded/Mods/RavenShield.mod")).contains("Mods\\Mine"));
    }

    #[test]
    fn mods_import_compares_with_the_stock_list_when_the_game_folder_is_modded() {
        let f = fixture();
        // The same changed stock file in the game folder and the pack.
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        let pack = make_pack(&f.lib, "CE");
        write(&pack, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
        assert_eq!(fs::read(f.data.join("mods/ce-base/Maps/Peaks.rsm")).unwrap(), package(9, 7, 277, 500));
        // A clean game folder: compared byte for byte.
        let g = fixture();
        let pack = make_pack(&g.lib, "CE");
        import_pack_folder(&pack, &g.game, &g.data, &g.stock, None, BOTH).unwrap();
        assert!(!g.data.join("mods/ce-base/Maps/Peaks.rsm").exists());
    }

    /// The same command twice, with a pack whose mod was changed meanwhile: what the player has stays,
    /// down to the last byte, also after KEEP BOTH in the launcher.
    #[test]
    fn mods_import_changes_nothing_that_is_there() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
        write(&f.data, "overlays/zombies/Save/Plan/Mine.pln", b"mine");
        // The records say where a repair looks: the newest pack with these files.
        let all = || {
            let mut files = tree(&f.data, true);
            files.retain(|(path, _)| !path.ends_with(".source.json") && path != "game.lock");
            files
        };
        for (round, body) in ["other files", "others again"].into_iter().enumerate() {
            let before = all();
            write(&pack, "Mods/Zombies/System/Zombies.u", body.as_bytes());
            if round == 0 {
                // KEEP BOTH in the launcher.
                let plan = plan_pack(&pack, &f.game, true, &f.stock, None, &|| true).unwrap();
                crate::launcher::profiles::import_choosing(plan, &f.data, BOTH).unwrap();
            } else {
                import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
            }
            let after = all();
            for file in &before {
                assert!(
                    after.contains(file),
                    "round {round}: {} was changed",
                    file.0
                );
            }
            assert!(
                after.len() > before.len(),
                "round {round}: the new files are there too"
            );
            assert_eq!(ModProfile::list(&f.data).len(), 3 + round);
        }
        let before = all();
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
        assert_eq!(all(), before, "nothing new in the pack");
        // Only when the player says so, and then the old one is kept.
        write(&pack, "Mods/Zombies/System/Zombies.u", b"the last of them");
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, &|_| Newer::Replace).unwrap();
        let removed = crate::launcher::profiles::removed(&f.data);
        assert_eq!(
            (
                removed.len(),
                removed[0].name.as_str(),
                removed[0].saves.plans
            ),
            (1, "zombies", 1)
        );
    }

    /// A pack with mods of these names, each with a script package of its own.
    fn pack_with(f: &Fix, mods: &[&str]) -> PathBuf {
        let pack = make_pack(&f.lib, "CE");
        mods.iter().for_each(|m| add_mod(&pack, m, m));
        pack
    }

    fn layers_of(f: &Fix, profile: &str) -> Vec<String> {
        ModProfile::load(&f.data, profile).unwrap().layers
    }

    #[test]
    fn an_import_leaves_a_build_of_our_mods_that_the_player_put_in() {
        for (name, layer) in [("Smart-Target", "smart-target"), ("ect-fix", "ect-fix")] {
            let f = fixture();
            let mine = f.data.join("mods").join(layer);
            write(&mine, "system/Mine.u", b"my build");
            write(&mine, "rs3-built-in.txt", b"installed by hand\n");
            let before = tree(&mine, true);
            let pack = pack_with(&f, &[name]);
            let own = format!("{layer}-2");
            // A clean game folder, then a modded one: the plan is made in another way.
            for modded in [false, true] {
                if modded {
                    write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
                }
                let r = import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH).unwrap();
                assert_eq!(tree(&mine, true), before, "{layer}, modded: {modded}");
                assert_eq!(layers_of(&f, layer), ["ce-base", own.as_str()]);
                assert_eq!(read(f.data.join(format!("mods/{own}/Mods/{name}/System/{name}.u"))), name);
                assert_eq!(r.renamed, [Renamed { from: layer.into(), to: own.clone() }]);
            }
            assert!(!f.data.join(format!("mods/{layer}-3")).exists());
        }
    }

    #[test]
    fn setup_gives_a_pack_mod_named_like_ours_a_layer_of_its_own_every_time() {
        let f = fixture();
        write(&f.data, "mods/smart-target/system/SmartTarget.u", b"ours");
        let pack = pack_with(&f, &["Smart-Target"]);
        let r = run(&f, &mut yes);
        assert_eq!(r.renamed, [Renamed { from: "smart-target".into(), to: "smart-target-2".into() }]);
        assert!(r.on_kept_layers.is_empty(), "{:?}", r.on_kept_layers);
        let look = preview(&f.game, &f.data, &f.stock, Part::Pack(&pack)).unwrap();
        assert!(look.profiles.iter().all(|p| p.have == Have::Same), "{:?}", look.profiles);
        // A refresh writes the records again, with another time in them.
        let layers = || {
            let mut files = tree(&f.data.join("mods"), true);
            files.retain(|(path, _)| !path.ends_with(".source.json"));
            files
        };
        let after = layers();
        run(&f, &mut yes);
        assert_eq!(layers(), after, "no second copy");
        assert_eq!(layers_of(&f, "smart-target"), ["ce-base", "smart-target-2"]);
        assert_eq!(read(f.data.join("mods/smart-target/system/SmartTarget.u")), "ours");
    }

    #[test]
    fn the_other_names_of_the_pack_are_not_taken() {
        let f = fixture();
        let pack = pack_with(&f, &["smart-target", "smart-target-2"]);
        // What is on the disk has no say.
        write(&f.data, "mods/smart-target-3/mine.txt", b"mine");
        let plan = plan_pack(&pack, &f.game, true, &f.stock, None, &|| true).unwrap();
        let names: Vec<&str> = plan.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["ce-base", "zombies", "smart-target-2", "smart-target-3"]);
        let chain = |name: &str| &plan.profiles.iter().find(|p| p.name == name).unwrap().layers;
        assert_eq!(chain("smart-target")[1..], ["smart-target-3"]);
        assert_eq!(chain("smart-target-2")[1..], ["smart-target-2"]);
    }

    #[test]
    fn a_mod_that_builds_on_a_renamed_one_uses_the_new_name() {
        let f = fixture();
        let pack = pack_with(&f, &["Smart-Target"]);
        write(&pack, "Mods/More.mod", b"m_szKeyword=More\nm_aExtraModMaps=Smart-Target\n");
        let plan = plan_pack(&pack, &f.game, true, &f.stock, None, &|| true).unwrap();
        let more = plan.profiles.iter().find(|p| p.name == "more").unwrap();
        assert_eq!(more.layers, ["ce-base", "smart-target-2", "more"]);
    }

    #[test]
    fn a_mod_in_the_game_folder_keeps_its_name() {
        let f = fixture();
        add_mod(&f.game, "Smart-Target", "s");
        let r = run(&f, &mut yes);
        assert_eq!(layers_of(&f, "smart-target"), ["steam-ce-base", "steam-smart-target"]);
        assert!(r.renamed.is_empty(), "{:?}", r.renamed);
    }

    #[test]
    fn a_data_folder_inside_the_game_or_a_pack_is_refused() {
        let f = fixture();
        let before = tree(&f.game, false);
        let e = run_setup_in(&f.game, &f.game.join("Open-R63"), &f.stock, &f.legacy, &mut yes).unwrap_err();
        assert!(e.contains("inside the game folder"), "{e}");
        let e = run_setup_in(&f.game, &f.game, &f.stock, &f.legacy, &mut yes).unwrap_err();
        assert!(e.contains("inside the game folder"), "{e}");
        assert_eq!(tree(&f.game, false), before, "nothing written");
        let pack = make_pack(&f.lib, "CE");
        let pack_before = tree(&pack, false);
        let e = run_setup_in(&f.game, &pack.join("data"), &f.stock, &f.legacy, &mut yes).unwrap_err();
        assert!(e.contains("inside the pack folder"), "{e}");
        let e = import_pack_folder(&pack, &f.game, &pack.join("data"), &f.stock, None, BOTH)
            .unwrap_err()
            .text;
        assert!(e.contains("inside the pack folder"), "{e}");
        assert_eq!(tree(&pack, false), pack_before, "nothing written");
        // A game folder that this setup knows nothing of.
        let other = folder_with(f._dir.path(), "elsewhere", &[]);
        let e = run_setup_in(&f.game, &other.join("a/b"), &f.stock, &f.legacy, &mut yes).unwrap_err();
        assert!(e.contains("inside the game folder"), "{e}");
        assert!(!other.join("a").exists());
    }

    /// Whoever has such a folder reads how to keep what is in it.
    #[test]
    fn the_refusal_of_a_data_folder_says_how_to_keep_the_saves() {
        let f = fixture();
        let data = f.game.join("Open-R63");
        let e = guard_data_place(&data).unwrap_err();
        assert!(e.contains("copy") && e.contains("saves"), "{e}");
        assert!(
            e.contains("RS3_DATA_DIR") || e.contains("data-folder.txt"),
            "{e}"
        );
        assert_eq!(guard_place(&data), Err(e));
    }

    /// The saves of the plain game go there, and those of an older version are moved there.
    #[test]
    fn setup_does_not_write_through_a_linked_overlay_into_the_game() {
        use crate::test_fs::{link_dir, unlink_dir};
        let f = fixture();
        write(&f.legacy, "Save/Plan/Peaks/Mission/Old.pln", b"old");
        fs::create_dir_all(&f.data).unwrap();
        let overlay = f.data.join("overlay");
        let before = tree(&f.game, true);
        link_dir(&f.game, &overlay);
        let e = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut yes).expect_err("refused");
        assert!(e.contains("inside the game folder") && e.contains("never writes there"), "{e}");
        assert_eq!(tree(&f.game, true), before);
        assert!(!f.data.join("game.lock").exists(), "before anything is written");
        unlink_dir(&overlay);
    }

    /// In any letters, and by a link anywhere in the overlay: the game writes through it too.
    #[test]
    fn an_overlay_with_a_link_into_the_game_is_refused() {
        use crate::test_fs::{link_dir, unlink_dir};
        let f = fixture();
        let other = folder_with(f._dir.path(), "elsewhere", &[]);
        let overlay = f.data.join("overlay");
        for (link, to) in [
            ("save", f.game.join("Save")),
            ("SAVE/profiles", f.game.join("Save/Profiles")),
            ("Save/Plan", f.game.join("Save/Plan")),
            ("system", other.join("System")),
        ] {
            let link = overlay.join(link);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            link_dir(&to, &link);
            let e = guard_overlay(&overlay, &f.game).expect_err(&link.to_string_lossy());
            assert!(e.contains("inside the game folder") && crate::test_fs::names(&e, &link), "{e}");
            unlink_dir(&link);
            fs::remove_dir_all(&overlay).unwrap();
        }
        // The folder of the keys, by a link in a folder that is a link itself.
        let shared = f._dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        link_dir(&f.game.join("Save/Profiles"), &shared.join("Profiles"));
        link_dir(&shared, &overlay.join("Save"));
        let e = guard_overlay(&overlay, &f.game).unwrap_err();
        assert!(e.contains("inside the game folder"), "{e}");
        unlink_dir(&overlay.join("Save"));
        unlink_dir(&shared.join("Profiles"));
        // A link to somewhere else is the player's matter, and so is a package of his own.
        fs::create_dir_all(overlay.join("Save")).unwrap();
        write(&overlay, "system/Core.u", b"his");
        let away = f._dir.path().join("big drive");
        fs::create_dir(&away).unwrap();
        link_dir(&away, &overlay.join("Save/Plan"));
        assert_eq!(guard_overlay(&overlay, &f.game), Ok(()));
    }

    /// A linked file is written through too, also one that is not there yet.
    #[cfg(unix)]
    #[test]
    fn an_overlay_with_a_file_linked_into_the_game_is_refused() {
        let f = fixture();
        let dir = f.data.join("overlay/Save/Profiles");
        fs::create_dir_all(&dir).unwrap();
        for name in ["user.ini", "not there.ini"] {
            let link = dir.join(name);
            std::os::unix::fs::symlink(f.game.join("Save/Profiles").join(name), &link).unwrap();
            let e = guard_overlay(&f.data.join("overlay"), &f.game).expect_err(name);
            assert!(e.contains("inside the game folder"), "{e}");
            fs::remove_file(&link).unwrap();
        }
    }

    /// ECT's folder is no game folder, but it is read and not written.
    #[test]
    fn a_mods_folder_that_leads_into_the_ect_folder_is_refused() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        let ect = f.lib.join("ECT");
        write(
            &ect,
            "StandaloneFiles/VanillaVersion/System/ECT_Main.u",
            b"ect",
        );
        fs::create_dir_all(&f.data).unwrap();
        crate::test_fs::link_dir(&ect, &f.data.join("mods"));
        let before = tree(&ect, true);
        let e = import_pack_folder(&pack, &f.game, &f.data, &f.stock, Some(&ect), BOTH);
        let e = e.expect_err("refused").text;
        assert!(e.contains(&*ect.to_string_lossy()), "{e}");
        assert_eq!(tree(&ect, true), before);
    }

    /// The mods may be on another drive, through a link. Not in a game folder or in the pack.
    #[test]
    fn a_linked_mods_folder_is_used_unless_it_leads_into_a_game_or_the_pack() {
        use crate::test_fs::{link_dir, unlink_dir};
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        let import = || import_pack_folder(&pack, &f.game, &f.data, &f.stock, None, BOTH);
        fs::create_dir_all(&f.data).unwrap();
        let link = f.data.join("mods");
        for (inside, what) in [(&f.game, "game folder"), (&pack, "pack folder")] {
            let into = inside.join("Shared");
            fs::create_dir(&into).unwrap();
            let before = tree(inside, false);
            link_dir(&into, &link);
            let e = import().unwrap_err().text;
            assert!(e.contains(what), "{e}");
            assert!(
                !f.data.join("game.lock").exists(),
                "before anything is written"
            );
            assert_eq!(tree(inside, false), before);
            unlink_dir(&link);
        }
        // Also what does not come from Setup or an import.
        link_dir(&f.game.join("Shared"), &link);
        assert!(crate::launcher::profiles::repair(&f.data, "vanilla").is_err());
        assert!(crate::launcher::profiles::rename(&f.data, "a", "b").is_err());
        // Not even a folder that the launcher made.
        let mut ours =
            crate::launcher::staging::Staging::make(&f.game.join("Shared"), ".x").unwrap();
        ours.keep();
        crate::launcher::profiles::purge_old(&f.data, std::time::SystemTime::now());
        assert!(ours.path().is_dir(), "nothing is deleted there either");
        ours.delete().unwrap();
        assert!(!f.data.join("game.lock").exists());
        unlink_dir(&link);
        for d in [&f.game, &pack] {
            fs::remove_dir(d.join("Shared")).unwrap();
        }
        let elsewhere = f._dir.path().join("big drive");
        fs::create_dir(&elsewhere).unwrap();
        link_dir(&elsewhere, &link);
        import().unwrap();
        assert!(elsewhere.join("ce-base").is_dir());
    }

    #[test]
    fn saves_are_copied_before_verify_and_the_state_is_the_folder_after_it() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        let game = f.game.clone();
        // "Verify": Steam puts back the stock map and the stock key binds.
        let r = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut |a| {
            if *a == Ask::VerifyInSteam {
                write(&game, "Maps/Peaks.rsm", &package(3, 7, 277, 500));
                write(&game, "Save/Profiles/user.ini", b"steam's");
            }
            true
        })
        .unwrap();
        assert!(r.vanilla_ready && r.folder.is_clean() && r.verify_left.is_empty(), "{r:?}");
        assert_eq!(read(f.data.join("overlay/Save/Profiles/user.ini")), "theirs", "copied before Verify");
        let s = SetupState::load(&f.data).unwrap();
        assert!(s.vanilla_ready);
        assert_eq!(s.scan, scan_folder(&f.game).unwrap(), "the scan is of the folder after Verify");
        assert!(!s.folder_changed());
    }

    #[test]
    fn a_file_verify_did_not_restore_is_named() {
        let f = fixture();
        write(&f.game, "System/RavenShield.ini", b"[Core.System]\r\nPaths=..\\Mods\\X\\*.u\r\n");
        let r = run(&f, &mut yes);
        assert!(!r.vanilla_ready);
        assert_eq!(r.verify_left, ["System/RavenShield.ini"]);
    }

    #[test]
    fn pack_profiles_over_an_unverified_folder_are_named() {
        let f = fixture();
        write(&f.game, "Maps/Peaks.rsm", &package(9, 7, 277, 500));
        make_pack(&f.lib, "CE");
        let r = run(&f, &mut |a| matches!(a, Ask::ImportPack(_)));
        assert!(!r.vanilla_ready);
        assert_eq!(r.pack_profiles_unverified, ["zombies"]);
        assert!(r.profiles_made.contains(&MODDED.to_string()));
    }

    #[test]
    fn the_old_repo_overlay_moves_in_before_the_steam_saves() {
        let f = fixture();
        write(&f.legacy, "Save/Profiles/user.ini", b"old repo binds");
        write(&f.legacy, "Save/Plan/Old/Mission/Old.pln", b"old plan");
        let r = run(&f, &mut yes);
        assert!(r.legacy_moved);
        let o = f.data.join("overlay/Save");
        assert_eq!(read(o.join("Profiles/user.ini")), "old repo binds");
        assert_eq!(read(o.join("Plan/Old/Mission/Old.pln")), "old plan");
        assert_eq!(read(o.join("Plan/Peaks/Mission/Mine.pln")), "plan", "the Steam saves fill the gaps");
    }

    #[test]
    fn the_old_repo_overlay_fills_the_gaps_of_one_that_was_played() {
        let f = fixture();
        write(&f.data, "overlay/Save/Profiles/user.ini", b"new binds");
        write(&f.legacy, "Save/Profiles/user.ini", b"old repo binds");
        write(&f.legacy, "Save/Plan/Old/Mission/Old.pln", b"old plan");
        let r = run(&f, &mut yes);
        assert!(r.legacy_moved);
        let o = f.data.join("overlay/Save");
        assert_eq!(read(o.join("Profiles/user.ini")), "new binds");
        assert_eq!(read(o.join("Plan/Old/Mission/Old.pln")), "old plan");
        assert_eq!(r.copies.skipped_existing, [o.join("Profiles/user.ini")], "it is named");
        assert!(r.old_saves.is_some_and(|t| crate::test_fs::names(&t, &f.legacy)));
    }

    /// The pack's `user.ini` is its author's.
    #[test]
    fn a_new_pack_profile_gets_the_settings_of_the_old_repo_overlay() {
        let f = fixture();
        write(&f.legacy, "Save/Profiles/user.ini", b"[Engine.R6GameOptions]\nCharacterName=Ding\n");
        let pack = make_pack(&f.lib, "CE");
        write(&pack, "Save/Profiles/user.ini", b"[Engine.Input]\nR=Reload\n[Engine.R6GameOptions]\nCharacterName=XX\n");
        run(&f, &mut yes);
        let ini = read(f.data.join("overlays/zombies/Save/Profiles/user.ini"));
        assert!(ini.contains("CharacterName=Ding") && ini.contains("R=Reload"), "{ini}");
    }

    /// The move is done once, so the next run would not name them.
    #[test]
    fn a_setup_that_fails_after_the_move_names_the_old_files_that_stayed() {
        let f = fixture();
        write(&f.data, "overlay/Save/Profiles/user.ini", b"new binds");
        write(&f.legacy, "Save/Profiles/user.ini", b"old repo binds");
        let mut e = String::new();
        crate::test_fs::unreadable(&f.game.join("Save/Plan/Peaks/Mission/Mine.pln"), || {
            e = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut yes).unwrap_err();
        });
        assert!(e.contains("Mine.pln") && e.contains("user.ini") && crate::test_fs::names(&e, &f.legacy), "{e}");
    }

    #[test]
    fn a_link_to_a_folder_around_the_new_saves_is_not_counted() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "data/mods/big.utx", b"big");
        write(d.path(), "Save/a.pln", b"a");
        crate::test_fs::link_dir(&d.path().join("data"), &d.path().join("Save/link"));
        assert_eq!(missing_from(&d.path().join("Save"), &d.path().join("data/overlay/Save")).files, 1);
    }

    /// The saves of the game folder and of a pack, also when the whole folder is a link.
    #[test]
    fn saves_behind_a_link_are_counted_and_copied() {
        for whole in [false, true] {
            let f = fixture();
            let far = f.lib.join("far");
            write(&far, "Mission/Far.pln", b"far");
            let link = if whole { "Save" } else { "Save/Plan/Far" };
            let pack = make_pack(&f.lib, "CE");
            for root in [&f.game, &pack] {
                if whole {
                    let _ = fs::remove_dir_all(root.join("Save"));
                } else {
                    fs::create_dir_all(root.join("Save/Plan")).unwrap();
                }
                crate::test_fs::link_dir(&far, &root.join(link));
            }
            let look = preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
            assert_eq!(look.saves.files, if whole { 1 } else { 3 }, "{link}");
            run(&f, &mut yes);
            for overlay in ["overlay", "overlays/zombies"] {
                let copy = f.data.join(overlay).join(link);
                assert_eq!(read(copy.join("Mission/Far.pln")), "far", "{overlay}");
                assert!(!copy.is_symlink());
            }
        }
    }

    /// Neither one that leads nowhere nor one that leads round in a circle is passed over.
    #[test]
    fn a_link_in_the_saves_that_cannot_be_copied_stops_setup_and_is_named() {
        for (link, to) in [("Save/Plan/link", "gone"), ("Save", "gone"), ("Save/Plan/link", "Save")] {
            let f = fixture();
            let at = f.game.join(link);
            if link == "Save" {
                fs::remove_dir_all(&at).unwrap();
            }
            let gone = f.lib.join(to);
            let to = if to == "gone" { fs::create_dir(&gone).unwrap(); gone.clone() } else { f.game.join(to) };
            crate::test_fs::link_dir(&to, &at);
            let _ = fs::remove_dir(&gone);
            preview(&f.game, &f.data, &f.stock, Part::Folder).unwrap();
            let e = run_setup_in(&f.game, &f.data, &f.stock, &f.legacy, &mut yes).unwrap_err();
            assert!(crate::test_fs::names(&e, &at), "{e}");
            assert_eq!(e.to_lowercase().contains("delete"), link != "Save", "{e}");
            crate::test_fs::unlink_dir(&at);
            run(&f, &mut yes);
        }
    }

    #[test]
    fn a_partial_save_copy_is_completed_next_run_pack_first() {
        let f = fixture();
        let pack = make_pack(&f.lib, "CE");
        write(&pack, "Save/Profiles/user.ini", b"pack");
        run(&f, &mut yes);
        let o = f.data.join("overlays/zombies/Save");
        // As if the copy had stopped part way.
        fs::remove_file(o.join("Profiles/user.ini")).unwrap();
        fs::remove_file(o.join("Plan/Peaks/Mission/Mine.pln")).unwrap();
        let r = run(&f, &mut |_| false);
        assert!(r.profiles_made.is_empty());
        assert_eq!(read(o.join("Profiles/user.ini")), "pack", "the pack's saves first");
        assert_eq!(read(o.join("Plan/Peaks/Mission/Mine.pln")), "plan");
        assert_eq!(SetupState::load(&f.data).unwrap().save_sources["zombies"].len(), 2);
    }

    #[test]
    fn native_code_added_after_setup_is_hidden() {
        let f = fixture();
        run(&f, &mut yes);
        write(&f.game, "System/winmm.dll", b"proxy");
        write(&f.game, "System/plugins/Wide.asi", b"asi");
        write(&f.game, "System/plugins/Wide.ini", b"[x]");
        write(&f.game, "System/dsound.dll", b"proxy");
        write(&f.game, "System/alsoft.ini", b"[general]");
        write(&f.game, "Maps/New.rsm", b"map");
        let r = resolve_game(None, &f.data).unwrap();
        assert!(r.folder_changed);
        let mut hidden: Vec<_> = r.hidden_game_paths.into_iter().collect();
        hidden.sort();
        assert_eq!(
            hidden,
            ["system/alsoft.ini", "system/dsound.dll", "system/plugins/wide.asi", "system/plugins/wide.ini", "system/winmm.dll"]
        );
    }

    #[test]
    fn a_remembered_folder_that_is_gone_says_so() {
        let f = fixture();
        run(&f, &mut yes);
        let game_dir = SetupState::load(&f.data).unwrap().game_dir;
        fs::rename(&f.game, f.lib.join("moved")).unwrap();
        let e = resolve_game(None, &f.data).unwrap_err();
        assert_eq!(e, format!("The game folder `{}` is gone: run `rs3 setup` again.", game_dir.display()));
    }

    #[test]
    fn a_game_flag_naming_the_remembered_folder_brings_its_state() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "z");
        write(&f.game, "System/d3d8.dll", b"proxy");
        run(&f, &mut |_: &Ask| false);
        let r = resolve_game(Some(&f.game), &f.data).unwrap();
        assert_eq!(r.game_dir, f.game);
        assert!(r.hidden_game_paths.contains("system/d3d8.dll"), "{:?}", r.hidden_game_paths);
        assert!(!r.vanilla_ready && !r.folder_changed);
    }

    #[test]
    fn a_pack_refreshing_a_steam_made_profile_keeps_only_the_players_layers() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "steam");
        run(&f, &mut yes);
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        p.layers.push("ect-fix".into());
        p.save(&f.data).unwrap();
        write(&f.data, "mods/ect-fix/System/Fix.u", b"fix");
        let pack = f.lib.join("CE");
        for (p, b) in stock_files() {
            write(&pack, p, &b);
        }
        add_mod(&pack, "Zombies", "pack");
        write(&pack, "System/R6ModernMenus.u", b"menus");
        let r = run(&f, &mut yes);
        assert!(r.asks.iter().filter(|a| **a == Ask::RefreshMod("zombies".into())).count() == 2, "{:?}", r.asks);
        assert_eq!(ModProfile::load(&f.data, "zombies").unwrap().layers, ["ce-base", "zombies", "ect-fix"]);
        assert!(SetupState::load(&f.data).unwrap().setup_layers.contains("steam-zombies"));
    }
}
