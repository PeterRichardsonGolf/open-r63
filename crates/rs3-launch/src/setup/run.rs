//! The setup run: checks the game folder, makes the vanilla profile ready and one mod profile per
//! mod found in it, offers to import a Community Edition pack folder found next to it, copies the
//! player's saves and key binds into the profiles' overlays, and remembers what it found.
//!
//! Setup never writes inside the game folder or a pack folder: it copies out of them only.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::check::{CheckError, FolderReport, check_game, classify, ini_text};
use super::copy::{CopyReport, child_ci, copy_missing};
use super::state::{SetupState, normalise_game_path, scan_folder, strip_verbatim};
use super::stocklist::StockList;
use crate::modimport::{GameFolderRef, ImportPlan, PlannedLayer, StockListRef, import_plan, plan_import_with};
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
    /// The game folder's files that are not stock.
    pub folder: FolderReport,
    pub profiles_made: Vec<String>,
    pub profiles_refreshed: Vec<String>,
    /// The saves and key binds copied into the overlays, and those left as they were.
    pub copies: CopyReport,
    /// The questions asked, in order.
    pub asks: Vec<Ask>,
    pub vanilla_ready: bool,
    /// Bytes copied into mod layers (a modded game folder can mean about a gigabyte).
    pub layer_bytes: u64,
    /// Pack folders whose import failed, with the reason. The rest of setup went on.
    pub pack_errors: Vec<(PathBuf, String)>,
}

/// The check's result in plain words for the player.
pub fn check_error_text(e: &CheckError) -> String {
    match e {
        CheckError::NotAGameFolder => "This folder is not a Rainbow Six 3 install.".into(),
        CheckError::WrongVersion { found } => {
            format!("This is not version 1.60 (build 412), which Open-R63 needs: {found}.")
        }
        CheckError::Missing(files) => format!("These files are missing: {}.", files.join(", ")),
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

/// The game folder for a launch: `arg` when given (taken as it is: nothing hidden, vanilla can
/// run), else the folder setup remembered in the data folder `data` with what it found there,
/// else `./game`. A remembered state that cannot be read is an error.
pub fn resolve_game(arg: Option<&Path>, data: &Path) -> Result<ResolvedGame, String> {
    if let Some(game) = arg {
        return Ok(ResolvedGame {
            game_dir: game.to_path_buf(),
            hidden_game_paths: HashSet::new(),
            vanilla_ready: true,
            folder_changed: false,
        });
    }
    if let Some(s) = SetupState::load(data) {
        return Ok(ResolvedGame {
            folder_changed: s.folder_changed(),
            game_dir: s.game_dir,
            hidden_game_paths: s.hidden_game_paths.into_iter().collect(),
            vanilla_ready: s.vanilla_ready,
        });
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

/// The profile made from a game folder whose changes come with no added `Mods/*.mod`.
pub const MODDED: &str = "modded";

/// Runs setup for the game folder `game` with the player data folder `data`. `answer` gets each
/// question and returns the player's answer.
pub fn run_setup(
    game: &Path,
    data: &Path,
    stock: &StockList,
    answer: &mut dyn FnMut(&Ask) -> bool,
) -> Result<SetupReport, String> {
    check_game(game, stock).map_err(|e| check_error_text(&e))?;
    let folder = classify(game, stock)?;
    let game_c = game.canonicalize().map_err(|e| format!("{}: {e}", game.display()))?;
    let game_dir = strip_verbatim(&game_c);
    let mut state = SetupState::load(data).unwrap_or_else(|| SetupState::new(game_dir.clone()));
    if state.game_dir != game_dir {
        // Another folder: what the player confirmed was about the old one.
        state = SetupState {
            update_check: state.update_check,
            declined_packs: std::mem::take(&mut state.declined_packs),
            ..SetupState::new(game_dir)
        };
    }
    let game_save = child_ci(game, "Save").filter(|s| s.is_dir());
    let mut asker = Asker { answer, asks: Vec::new() };
    let mut done = Done::default();

    if !folder.mods.is_empty() {
        // Mods copied into the game folder: one mod profile per mod, from the folder itself.
        let plan = plan_import_with(game, &StockListRef { list: stock, folder: game }, None)?;
        install_plan(plan, data, &mut asker, &mut done, game_save.iter().cloned().collect())?;
    } else if !folder.is_clean()
        && let Some(plan) = modded_plan(game, stock, &folder)?
    {
        // Changes with no mod file of their own: one profile that holds them.
        install_plan(plan, data, &mut asker, &mut done, game_save.iter().cloned().collect())?;
    }

    // Vanilla: the added files are hidden; a changed stock file needs Steam's Verify. Mods in the
    // folder may also have changed files in ways the stock list cannot prove, so they ask too,
    // once: after the player says Verify ran, only the provable checks count.
    let changed = folder.has_changed_stock();
    let vanilla_ready = if !changed && (folder.mods.is_empty() || state.verify_confirmed) {
        true
    } else if asker.ask(Ask::VerifyInSteam) {
        state.verify_confirmed = true;
        !changed
    } else {
        false
    };

    // A Community Edition pack folder beside the game. A declined one is not offered again; one
    // that fails to import is listed and the run goes on.
    let mut pack_errors = Vec::new();
    for pack in find_pack_folders(&game_c, &library_of(&game_c)) {
        if state.declined_packs.contains(&pack) {
            continue;
        }
        if !asker.ask(Ask::ImportPack(pack.clone())) {
            state.declined_packs.push(pack);
            continue;
        }
        let r = (|| {
            let plan = if folder.is_clean() {
                plan_import_with(&pack, &GameFolderRef::new(game)?, None)?
            } else {
                // The pack is a full game folder: compare it with the stock list.
                plan_import_with(&pack, &StockListRef { list: stock, folder: &pack }, None)?
            };
            // The pack's own saves and binds first, then the game folder's fill the gaps.
            let saves = child_ci(&pack, "Save").filter(|s| s.is_dir()).into_iter().chain(game_save.clone());
            install_plan(plan, data, &mut asker, &mut done, saves.collect())
        })();
        if let Err(e) = r {
            pack_errors.push((pack, e));
        }
    }

    // The player's saves and key binds, before any profile is resolved (resolving seeds a new mod
    // profile's user.ini from vanilla's only when it has none). Vanilla first; files already in
    // its overlay win. A new mod profile gets the saves and binds of the folder its mods came
    // from (a pack's, then the game folder's), not vanilla's: those binds went with those mods.
    let mut copies = CopyReport::default();
    let mut copy = |from: &Path, overlay: &Path| -> Result<(), String> {
        let to = child_ci(overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
        let r = copy_missing(from, &to)
            .map_err(|e| format!("copying {} to {}: {e}", from.display(), to.display()))?;
        copies.extend(r);
        Ok(())
    };
    if let Some(save) = &game_save {
        copy(save, &ModProfile::vanilla().overlay_dir(data))?;
    }
    for (name, saves) in &done.made {
        let overlay = ModProfile::load(data, name)?.overlay_dir(data);
        for save in saves {
            copy(save, &overlay)?;
        }
    }
    // A profile setup made in a run that stopped before its copy: its overlay is still missing.
    if let Some(save) = &game_save {
        for name in ModProfile::list(data) {
            let Ok(p) = ModProfile::load(data, &name) else { continue };
            let overlay = p.overlay_dir(data);
            if p.made_by_setup && !overlay.exists() {
                copy(save, &overlay)?;
            }
        }
    }

    let hidden: BTreeSet<String> =
        folder.added.iter().chain(&folder.unused_natives).map(|p| normalise_game_path(p)).collect();
    state.hidden_game_paths = hidden.into_iter().collect();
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
    })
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
/// copied too, since Steam's Verify will put back the stock ones). With added files only, its
/// layer holds those files, the native code Open-R63 does not use aside. `None` when the layer
/// would be empty.
fn modded_plan(game: &Path, stock: &StockList, folder: &FolderReport) -> Result<Option<ImportPlan>, String> {
    let profile = ModProfile {
        name: MODDED.into(),
        mod_keyword: current_mod(game).unwrap_or_else(|| "RavenShield".into()),
        layers: vec![MODDED.into()],
        hidden_gadgets: Vec::new(),
        made_by_setup: true,
    };
    let mut plan = if folder.has_changed_stock() {
        let mut plan = plan_import_with(game, &StockListRef { list: stock, folder: game }, None)?;
        // No mod file, so the plan holds the base layer only.
        plan.layers.truncate(1);
        plan.layers[0].name = MODDED.into();
        plan.profiles.clear();
        plan
    } else {
        let mut layer = PlannedLayer::new(MODDED);
        let mut skipped = Vec::new();
        for rel in folder.added.iter().filter(|r| !folder.unused_natives.contains(r)) {
            layer.add(&game.join(rel), Path::new(rel), &mut skipped);
        }
        ImportPlan {
            layers: vec![layer],
            profiles: Vec::new(),
            skipped,
            vanilla_dropped: 0,
            changed_ini: Vec::new(),
        }
    };
    if plan.layers.first().is_none_or(|l| l.files.is_empty()) {
        return Ok(None);
    }
    plan.profiles.push(profile);
    Ok(Some(plan))
}

/// Installs an import plan as setup does. A profile that does not exist yet is made (marked as
/// setup's) and its overlay is later filled from `saves`. One setup made earlier is refreshed
/// only when the player agrees; one the player made is never touched. A layer already in the data
/// folder is replaced only when every profile using it is one the player agreed to refresh; a
/// profile file that cannot be read counts as one that did not agree (with the layers it names,
/// or every layer when even those cannot be read).
fn install_plan(
    mut plan: ImportPlan,
    data: &Path,
    asker: &mut Asker,
    done: &mut Done,
    saves: Vec<PathBuf>,
) -> Result<(), String> {
    let existing: HashMap<String, Result<ModProfile, Option<Vec<String>>>> = ModProfile::list(data)
        .into_iter()
        .filter(|n| n != "vanilla")
        .map(|n| {
            let p = ModProfile::load(data, &n).map_err(|_| layers_named(data, &n));
            (n, p)
        })
        .collect();
    let mut agreed = HashSet::new();
    for p in &mut plan.profiles {
        p.made_by_setup = true;
        if let Some(Ok(old)) = existing.get(&p.name)
            && old.made_by_setup
            && asker.ask(Ask::RefreshMod(p.name.clone()))
        {
            agreed.insert(p.name.clone());
        }
    }
    let replace_layer = |layer: &str| {
        let mut used = false;
        for (name, p) in &existing {
            let uses = match p {
                Ok(p) => p.layers.iter().any(|l| l == layer),
                Err(Some(layers)) => layers.iter().any(|l| l == layer),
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
    let replace_profile = |name: &str| agreed.contains(name);
    let r = import_plan(plan, data, &replace_layer, &replace_profile)?;
    for name in r.profiles {
        let made_now = done.made.iter().any(|(n, _)| *n == name);
        if !existing.contains_key(&name) {
            done.made.push((name, saves.clone()));
        } else if agreed.contains(&name) && !made_now && !done.refreshed.contains(&name) {
            done.refreshed.push(name);
        }
    }
    done.bytes += r.bytes_copied;
    Ok(())
}

/// The `layers` a profile file names, read as plain JSON (for a file that does not load as a
/// profile); `None` when even that fails.
fn layers_named(data: &Path, name: &str) -> Option<Vec<String>> {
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
        Fix { lib: lib.canonicalize().unwrap(), game, data, stock, _dir: dir }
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
        let r = run_setup(&f.game, &f.data, &f.stock, answer).unwrap();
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
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "z");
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
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "v1");
        // Agreed: the layer is refreshed.
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "version 2");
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
        assert_eq!(find_pack_folders(&f.game, std::slice::from_ref(&f.lib)), [pack.clone()]);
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
        let e = run_setup(&f.game, &f.data, &f.stock, &mut yes).unwrap_err();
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
        assert_eq!((p.mod_keyword.as_str(), p.layers.as_slice()), ("RavenShield", &[MODDED.to_string()][..]));
        let layer = f.data.join("mods").join(MODDED);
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
        let layer = f.data.join("mods").join(MODDED);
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
        write(&f.data, "mod-profiles/other.json", br#"{"name": "wrong", "mod_keyword": "X", "layers": ["ce-base"]}"#);
        write(&f.game, "System/Default.ini", b"[Engine.Engxne]\r\n");
        add_mod(&f.game, "Zombies", "z2");
        let r = run(&f, &mut yes);
        assert_eq!(r.profiles_refreshed, ["zombies"]);
        assert_eq!(read(f.data.join("mods/ce-base/System/Default.ini")), "[Engine.Engine]\r\n");
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "z2");
        // A file that is not even JSON keeps every layer.
        write(&f.data, "mod-profiles/other.json", b"not json");
        add_mod(&f.game, "Zombies", "z3");
        run(&f, &mut yes);
        assert_eq!(read(f.data.join("mods/zombies/Mods/Zombies/System/Zombies.u")), "z2");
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
}
