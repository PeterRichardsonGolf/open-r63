//! The setup run: checks the game folder, makes one mod profile per mod found in it, offers to
//! import a Community Edition pack folder found next to it, copies the player's saves and key
//! binds into the profiles' overlays, asks for Steam's Verify when stock files changed, and
//! remembers what it found.
//!
//! Setup never writes inside the game folder or a pack folder: it copies out of them only, and it
//! refuses a data folder inside either.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::check::{CheckError, FolderReport, check_game, classify, ini_text};
use super::copy::{CopyReport, child_ci, copy_missing};
use super::state::{Scan, SetupState, normalise_game_path, scan_folder, strip_verbatim};
use super::stocklist::StockList;
use crate::launcher::profiles::{begin, refresh_layer};
use crate::modimport::{
    GameFolderRef, ImportPlan, ImportReport, PlannedLayer, StockListRef, ext_skipped, import_plan, layer_dir,
    pack_guard, plan_checked, plan_import_with, restore_interrupted,
};
use crate::modprofile::ModProfile;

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
    /// Stock files still changed after the player said Steam's Verify ran.
    pub verify_left: Vec<String>,
    /// Profiles made from a pack folder while vanilla is not ready: they run on top of a game
    /// folder Steam has not verified yet.
    pub pack_profiles_unverified: Vec<String>,
}

/// The check's result in plain words for the player.
pub fn check_error_text(e: &CheckError) -> String {
    match e {
        CheckError::NotAGameFolder => "This folder is not a Rainbow Six 3 install.".into(),
        CheckError::WrongVersion { found } => {
            format!("This is not version 1.60 (build 412), which Open-R63 needs: {found}.")
        }
        CheckError::Missing(files) => format!("These files are missing: {}.", files.join(", ")),
        CheckError::Unreadable(why) => format!("The game folder cannot be read: {why}."),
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
    ResolvedGame { game_dir: s.game_dir, hidden_game_paths: hidden, vanilla_ready: s.vanilla_ready, folder_changed }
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
fn canonical_lenient(p: &Path) -> PathBuf {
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

/// Refuses a data folder that is the game folder or a pack folder, or inside one: setup never
/// writes into a folder it copies from.
pub fn guard_data(data: &Path, game: &Path, packs: &[PathBuf]) -> Result<(), String> {
    let d = canonical_lenient(data);
    let refuse = |what: &str, folder: &Path| {
        format!(
            "The data folder {} is inside the {what} {}, and Open-R63 never writes there: set RS3_DATA_DIR to a folder outside it.",
            data.display(),
            folder.display()
        )
    };
    if d.starts_with(canonical_lenient(game)) {
        return Err(refuse("game folder", game));
    }
    for pack in packs {
        if d.starts_with(canonical_lenient(pack)) {
            return Err(refuse("pack folder", pack));
        }
    }
    Ok(())
}

/// The plan for importing the pack folder `pack` beside the game folder `game`: against the game
/// folder (byte compare) when it is clean, else against the stock list (the pack is a full game
/// folder).
pub fn plan_pack(pack: &Path, game: &Path, game_clean: bool, stock: &StockList) -> Result<ImportPlan, String> {
    pack_guard(pack, game)?;
    if game_clean {
        plan_checked(pack, &GameFolderRef::new(game)?, None)
    } else {
        plan_import_with(pack, &StockListRef { list: stock, folder: pack }, None)
    }
}

/// `rs3 mods import`: imports the pack folder `pack` (and ECT, `ect`) into the data folder `data`
/// with the same reference rule as setup ([`plan_pack`]). Layers and profiles already there are
/// replaced. It is refused while the game is running.
pub fn import_pack_folder(
    pack: &Path,
    game: &Path,
    data: &Path,
    stock: &StockList,
    ect: Option<&Path>,
) -> Result<ImportReport, String> {
    guard_data(data, game, &[pack.to_path_buf()])?;
    pack_guard(pack, game)?;
    let _lock = begin(data)?;
    let clean = classify(game, stock)?.is_clean();
    let plan = if clean {
        plan_checked(pack, &GameFolderRef::new(game)?, ect)?
    } else {
        plan_import_with(pack, &StockListRef { list: stock, folder: pack }, ect)?
    };
    import_plan(plan, data, &|_| true, &|_| true)
}

/// Runs setup for the game folder `game` with the player data folder `data`. `answer` gets each
/// question and returns the player's answer. The saves of the old in-repo `.run/overlay` move
/// into vanilla's overlay first when it has none. It is refused while the game is running.
pub fn run_setup(
    game: &Path,
    data: &Path,
    stock: &StockList,
    answer: &mut dyn FnMut(&Ask) -> bool,
) -> Result<SetupReport, String> {
    run_setup_in(game, data, stock, Path::new(".run/overlay"), answer)
}

/// [`run_setup`] with the old overlay folder `legacy`.
pub fn run_setup_in(
    game: &Path,
    data: &Path,
    stock: &StockList,
    legacy: &Path,
    answer: &mut dyn FnMut(&Ask) -> bool,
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
                last_profile: state.last_profile.take(),
                ..SetupState::new(game_dir.clone())
            };
        }
        state
    };
    let mut packs = find_pack_folders(&game_c, &library_of(&game_c));
    let declined = load().declined_packs;
    packs.retain(|p| !declined.contains(p));
    // Before anything is written.
    guard_data(data, &game_c, &packs)?;
    let _lock = begin(data)?;
    // Again now that nothing else changes it: taking the lock may have finished a rename.
    let mut state = load();
    packs.retain(|p| !state.declined_packs.contains(p));

    let game_save = child_ci(game, "Save").filter(|s| s.is_dir());
    let mut asker = Asker { answer, asks: Vec::new() };
    let mut done = Done { setup_layers: state.setup_layers.clone(), ..Done::default() };

    if !folder.mods.is_empty() {
        // Mods copied into the game folder: one mod profile per mod, from the folder itself.
        // Changed stock files stay in the base layer (`steam-ce-base`), not in a `modded`
        // profile of their own: every mod profile stacks the base layer, and a mod copied in may
        // need the stock files it overwrote (its scripts, textures or sounds). Which mod changed
        // which file cannot be told, so after Steam's Verify each mod profile keeps them all.
        let plan = plan_import_with(game, &StockListRef { list: stock, folder: game }, None)?;
        install_plan(steam_layers(plan), data, &mut asker, &mut done, game_save.iter().cloned().collect())?;
    } else if !folder.is_clean()
        && let Some(plan) = modded_plan(game, stock, &folder)?
    {
        // Changes with no mod file of their own: one profile that holds them.
        install_plan(plan, data, &mut asker, &mut done, game_save.iter().cloned().collect())?;
    }
    let made_in_place = done.made.len();

    // A Community Edition pack folder beside the game. A declined one is not offered again; one
    // that fails to import is listed and the run goes on.
    let mut pack_errors = Vec::new();
    for pack in packs {
        if !asker.ask(Ask::ImportPack(pack.clone())) {
            state.declined_packs.push(pack);
            continue;
        }
        let r = (|| {
            let plan = plan_pack(&pack, game, folder.is_clean(), stock)?;
            // The pack's own saves and binds first, then the game folder's fill the gaps.
            let saves = child_ci(&pack, "Save").filter(|s| s.is_dir()).into_iter().chain(game_save.clone());
            install_plan(plan, data, &mut asker, &mut done, saves.collect())
        })();
        if let Err(e) = r {
            pack_errors.push((pack, e));
        }
    }

    // Where each profile setup made gets its saves from, kept so a run cut short (or a copy that
    // ran out of space) is completed by the next one. Saved now, before any copy.
    for (name, saves) in &done.made {
        state.save_sources.insert(name.clone(), saves.clone());
    }
    state.setup_layers = done.setup_layers.clone();
    // Never a state without a scan: an earlier complete state of this folder gets only these
    // records; on a first run the state saved now is complete for the folder as it is (its scan
    // and hidden files), with vanilla not ready until a run finishes.
    let early = match SetupState::load(data).filter(|s| s.game_dir == state.game_dir && !s.scan.is_empty()) {
        Some(on_disk) => SetupState {
            save_sources: state.save_sources.clone(),
            setup_layers: state.setup_layers.clone(),
            declined_packs: state.declined_packs.clone(),
            ..on_disk
        },
        None => SetupState {
            hidden_game_paths: hidden_paths(&folder),
            scan: scan_folder(game).map_err(|e| format!("{}: {e}", game.display()))?,
            vanilla_ready: false,
            ..state.clone()
        },
    };
    early.save(data).map_err(|e| format!("{}: {e}", SetupState::path(data).display()))?;

    // The player's saves and key binds, before Steam's Verify could put back the stock ones, and
    // before any profile is resolved (resolving seeds a new mod profile's user.ini from vanilla's
    // only when it has none). The old in-repo overlay's saves first, then the game folder's
    // fill the gaps in vanilla's; files already in an overlay win. A mod profile gets the saves
    // and binds of the folder its mods came from (a pack's, then the game folder's), not
    // vanilla's: those binds went with those mods.
    let vanilla_overlay = ModProfile::vanilla().overlay_dir(data);
    let legacy_moved = crate::devenv::migrate_legacy(legacy, &vanilla_overlay)
        .map_err(|e| format!("moving saves from {}: {e}", legacy.display()))?;
    let mut copies = CopyReport::default();
    let mut copy = |from: &Path, overlay: &Path| -> Result<(), String> {
        let to = child_ci(overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
        let r = copy_missing(from, &to, data)
            .map_err(|e| format!("copying {} to {}: {e}", from.display(), to.display()))?;
        copies.extend(r);
        Ok(())
    };
    if let Some(save) = &game_save {
        copy(save, &vanilla_overlay)?;
    }
    for (name, saves) in &state.save_sources {
        let Ok(p) = ModProfile::load(data, name) else { continue };
        if !p.made_by_setup {
            continue;
        }
        let overlay = p.overlay_dir(data);
        for save in saves {
            copy(save, &overlay)?;
        }
    }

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
    state.scan = scan_folder(game).map_err(|e| format!("{}: {e}", game.display()))?;
    state.save(data).map_err(|e| format!("{}: {e}", SetupState::path(data).display()))?;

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
        legacy_moved,
        verify_left,
        pack_profiles_unverified,
    })
}

/// Reads the game folder again after the player ran Steam's Verify, and remembers whether vanilla
/// can run now. Files that are new since the last setup stay new: only a setup run makes profiles
/// of them. Nothing is copied.
pub fn check_again(data: &Path, stock: &StockList) -> Result<FolderReport, String> {
    let mut state = SetupState::load(data).ok_or("There is no setup to check. Run setup first.")?;
    check_game(&state.game_dir, stock).map_err(|e| check_error_text(&e))?;
    let folder = classify(&state.game_dir, stock)?;
    let mut now =
        scan_folder(&state.game_dir).map_err(|e| format!("{}: {e}", state.game_dir.display()))?;
    now.retain(|path, _| state.scan.contains_key(path));
    state.scan = now;
    state.verify_confirmed = true;
    state.vanilla_ready = !folder.has_changed_stock();
    state.save(data).map_err(|e| format!("{}: {e}", SetupState::path(data).display()))?;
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
    on_kept_layers: Vec<(String, Vec<String>)>,
    /// Every layer a setup import wrote, earlier runs' and this run's (lowercase).
    setup_layers: BTreeSet<String>,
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
        made_by_setup: true,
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
        ImportPlan { layers: vec![layer], profiles: Vec::new(), skipped, vanilla_dropped: 0, changed_ini: Vec::new() }
    };
    if plan.layers.first().is_none_or(|l| l.files.is_empty()) {
        return Ok(None);
    }
    plan.profiles.push(profile);
    Ok(Some(plan))
}

/// Installs an import plan as setup does. A profile that does not exist yet is made (marked as
/// setup's) and its overlay is later filled from `saves`. One made earlier in this run (from
/// another source) is kept without a question. One setup made in an earlier run is refreshed
/// only when the player agrees, keeping the layers the player added to it (after the new ones;
/// layers any setup import wrote, such as another source's, are dropped) and its hidden gadgets; one the player made is never touched. A layer already in the data
/// folder is refreshed (see [`refresh_layer`]: its other files stay, and a file that is replaced is
/// kept aside) only when every profile using it is one the player agreed to refresh; a
/// profile file that cannot be read counts as one that did not agree (with the layers it names,
/// or every layer when even those cannot be read). Names match in any case.
fn install_plan(
    mut plan: ImportPlan,
    data: &Path,
    asker: &mut Asker,
    done: &mut Done,
    saves: Vec<PathBuf>,
) -> Result<(), String> {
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
    let setup_layer = |l: &str| {
        let l = l.to_ascii_lowercase();
        l.starts_with(STEAM_PREFIX) || done.setup_layers.contains(&l)
    };
    let mut agreed = HashSet::new();
    let mut written = Vec::new();
    for mut p in std::mem::take(&mut plan.profiles) {
        p.made_by_setup = true;
        if made_now(&done.made, &p.name) {
            // Made from another source earlier in this run: that one keeps the name.
            continue;
        }
        match existing.get(&p.name.to_ascii_lowercase()) {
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
                p.name = on_disk.clone();
                written.push(p);
            }
            // The player's, unreadable, or not to be refreshed: left as it is.
            Some(_) => {}
        }
    }
    // Only the layers a profile written now uses are copied.
    plan.layers.retain(|l| written.iter().any(|p| p.layers.iter().any(|n| n.eq_ignore_ascii_case(&l.name))));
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
    let mut refreshed = Vec::new();
    for l in &plan.layers {
        restore_interrupted(&mods, &l.name)?;
        if layer_dir(&mods, &l.name).is_some() && refresh(&l.name) {
            done.bytes += refresh_layer(data, l)?;
            refreshed.push(l.name.clone());
        }
    }
    let mut r = import_plan(plan, data, &|_| false, &replace_profile)?;
    r.kept.retain(|l| !refreshed.contains(l));
    let mut made_or_refreshed = Vec::new();
    for name in r.profiles {
        if r.kept_profiles.contains(&name) {
            // Made by someone else meanwhile: theirs.
            continue;
        }
        let key = name.to_ascii_lowercase();
        if !existing.contains_key(&key) {
            done.made.push((name.clone(), saves.clone()));
        } else if !done.refreshed.contains(&name) {
            done.refreshed.push(name.clone());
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
    Ok(())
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

/// A folder with `System/Core.u` and a `Mods/*.mod` other than the stock `RavenShield.mod`.
fn is_pack(dir: &Path) -> bool {
    let core = child_ci(dir, "System").and_then(|s| child_ci(&s, "Core.u"));
    if !core.is_some_and(|c| c.is_file()) {
        return false;
    }
    let Some(mods) = child_ci(dir, "Mods") else { return false };
    std::fs::read_dir(mods).into_iter().flatten().flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        name.ends_with(".mod") && name != "ravenshield.mod" && e.path().is_file()
    })
}

/// Community Edition pack folders: folders beside the game folder, in each library and in its
/// `steamapps` and `steamapps/common`, that hold `System/Core.u` and a `Mods/*.mod` other than
/// the stock `RavenShield.mod`. The game folder itself (or one inside it or around it) is never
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
        Fix { lib: lib.canonicalize().unwrap(), game, data, legacy, stock, _dir: dir }
    }

    fn add_mod(root: &Path, name: &str, body: &str) {
        write(root, &format!("Mods/{name}.mod"), format!("m_szKeyword={name}\n").as_bytes());
        write(root, &format!("Mods/{name}/System/{name}.u"), body.as_bytes());
    }

    /// Every file under `root` with its size (or contents when `bytes`), sorted.
    fn tree(root: &Path, bytes: bool) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                    let v = if bytes { fs::read(&p).unwrap() } else { fs::metadata(&p).unwrap().len().to_le_bytes().to_vec() };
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

    fn yes(_: &Ask) -> bool {
        true
    }

    fn read(p: PathBuf) -> String {
        fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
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
        assert_eq!(s.game_dir, f.game.canonicalize().unwrap());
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
        assert!(import_pack_folder(&pack, &f.game, &f.data, &f.stock, None).unwrap_err().contains("running"));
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
            made_by_setup: false,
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
        let pack = pack.canonicalize().unwrap();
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
        pack.canonicalize().unwrap()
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
        assert_eq!(s.game_dir, f.game.canonicalize().unwrap());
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
        assert_eq!(r.game_dir, f.game.canonicalize().unwrap());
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
    fn a_refresh_keeps_the_layers_and_hidden_gadgets_the_player_added() {
        let f = fixture();
        add_mod(&f.game, "Zombies", "v1");
        run(&f, &mut yes);
        // As `rs3 mods ect-fix` and the gear menu settings do.
        let mut p = ModProfile::load(&f.data, "zombies").unwrap();
        p.layers.push("ect-fix".into());
        p.hidden_gadgets = vec!["LegacyDescHolo".into()];
        p.save(&f.data).unwrap();
        write(&f.data, "mods/ect-fix/System/Fix.u", b"fix");
        add_mod(&f.game, "Zombies", "version 2");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        let p = ModProfile::load(&f.data, "zombies").unwrap();
        assert_eq!(p.layers, ["steam-ce-base", "steam-zombies", "ect-fix"]);
        assert_eq!(p.hidden_gadgets, ["LegacyDescHolo"]);
        assert_eq!(read(f.data.join("mods/ect-fix/System/Fix.u")), "fix");
        assert_eq!(read(f.data.join("mods/steam-zombies/Mods/Zombies/System/Zombies.u")), "version 2");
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
            made_by_setup: true,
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
        import_pack_folder(&pack, &f.game, &f.data, &f.stock, None).unwrap();
        assert_eq!(fs::read(f.data.join("mods/ce-base/Maps/Peaks.rsm")).unwrap(), package(9, 7, 277, 500));
        // A clean game folder: compared byte for byte.
        let g = fixture();
        let pack = make_pack(&g.lib, "CE");
        import_pack_folder(&pack, &g.game, &g.data, &g.stock, None).unwrap();
        assert!(!g.data.join("mods/ce-base/Maps/Peaks.rsm").exists());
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
        let e = import_pack_folder(&pack, &f.game, &pack.join("data"), &f.stock, None).unwrap_err();
        assert!(e.contains("inside the pack folder"), "{e}");
        assert_eq!(tree(&pack, false), pack_before, "nothing written");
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
        let r = run(&f, &mut yes);
        assert!(r.asks.iter().filter(|a| **a == Ask::RefreshMod("zombies".into())).count() == 2, "{:?}", r.asks);
        assert_eq!(ModProfile::load(&f.data, "zombies").unwrap().layers, ["ce-base", "zombies", "ect-fix"]);
        assert!(SetupState::load(&f.data).unwrap().setup_layers.contains("steam-zombies"));
    }
}
