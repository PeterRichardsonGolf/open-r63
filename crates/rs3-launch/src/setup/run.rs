//! The setup run: checks the game folder, makes the vanilla profile ready and one mod profile per
//! mod found in it, offers to import a Community Edition pack folder found next to it, copies the
//! player's saves and key binds into the profiles' overlays, and remembers what it found.
//!
//! Setup never writes inside the game folder or a pack folder: it copies out of them only.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::check::{CheckError, FolderReport, check_game, classify};
use super::copy::{CopyReport, child_ci, copy_missing};
use super::state::{SetupState, normalise_game_path, scan_folder, strip_verbatim};
use super::stocklist::StockList;
use crate::modimport::{GameFolderRef, StockListRef, StockRef, import_plan, plan_import_with};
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
        state = SetupState { update_check: state.update_check, ..SetupState::new(game_dir) };
    }
    let mut asker = Asker { answer, asks: Vec::new() };
    let mut done = Done::default();

    // Mods copied into the game folder: one mod profile per mod, from the folder itself.
    if !folder.mods.is_empty() {
        import_for_setup(game, &StockListRef { list: stock, folder: game }, data, &mut asker, &mut done)?;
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

    // A Community Edition pack folder beside the game.
    for pack in find_pack_folders(&game_c, &library_of(&game_c)) {
        if !asker.ask(Ask::ImportPack(pack.clone())) {
            continue;
        }
        let r = if folder.is_clean() {
            import_for_setup(&pack, &GameFolderRef::new(game)?, data, &mut asker, &mut done)
        } else {
            // The pack is a full game folder: compare it with the stock list.
            import_for_setup(&pack, &StockListRef { list: stock, folder: &pack }, data, &mut asker, &mut done)
        };
        r.map_err(|e| format!("pack folder {}: {e}", pack.display()))?;
    }

    // The player's saves and key binds: into vanilla first, then into each new mod profile, before
    // any profile is resolved (resolving seeds a mod profile's user.ini from vanilla).
    let mut copies = CopyReport::default();
    if let Some(save) = child_ci(game, "Save").filter(|s| s.is_dir()) {
        let mut overlays = vec![ModProfile::vanilla().overlay_dir(data)];
        for name in &done.made {
            overlays.push(ModProfile::load(data, name)?.overlay_dir(data));
        }
        for overlay in overlays {
            let to = child_ci(&overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
            let r = copy_missing(&save, &to).map_err(|e| format!("copying {} to {}: {e}", save.display(), to.display()))?;
            copies.extend(r);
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
        profiles_made: done.made,
        profiles_refreshed: done.refreshed,
        copies,
        asks: asker.asks,
        vanilla_ready,
        layer_bytes: done.bytes,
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
    made: Vec<String>,
    refreshed: Vec<String>,
    bytes: u64,
}

/// Imports `pack` as setup does. A profile that does not exist yet is made (marked as setup's).
/// One setup made earlier is refreshed only when the player agrees; one the player made is never
/// touched. A layer already in the data folder is replaced only when every profile using it is
/// one the player agreed to refresh.
fn import_for_setup(
    pack: &Path,
    stock: &dyn StockRef,
    data: &Path,
    asker: &mut Asker,
    done: &mut Done,
) -> Result<(), String> {
    let mut plan = plan_import_with(pack, stock, None)?;
    let existing: HashMap<String, Option<ModProfile>> = ModProfile::list(data)
        .into_iter()
        .filter(|n| n != "vanilla")
        .map(|n| {
            let p = ModProfile::load(data, &n).ok();
            (n, p)
        })
        .collect();
    let mut agreed = HashSet::new();
    for p in &mut plan.profiles {
        p.made_by_setup = true;
        if let Some(Some(old)) = existing.get(&p.name)
            && old.made_by_setup
            && asker.ask(Ask::RefreshMod(p.name.clone()))
        {
            agreed.insert(p.name.clone());
        }
    }
    let replace_layer = |layer: &str| {
        let mut users = existing.values().flatten().filter(|p| p.layers.iter().any(|l| l == layer)).peekable();
        users.peek().is_some() && users.all(|p| agreed.contains(&p.name))
    };
    let replace_profile = |name: &str| agreed.contains(name);
    let r = import_plan(plan, data, &replace_layer, &replace_profile)?;
    for name in r.profiles {
        if !existing.contains_key(&name) {
            done.made.push(name);
        } else if agreed.contains(&name) && !done.made.contains(&name) && !done.refreshed.contains(&name) {
            done.refreshed.push(name);
        }
    }
    done.bytes += r.bytes_copied;
    Ok(())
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
/// one. Paths are canonical, each once, in the order found.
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
            if !c.is_dir() || c.starts_with(&game) || game.starts_with(&c) || out.contains(&c) {
                continue;
            }
            if is_pack(&c) {
                out.push(c);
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
}
