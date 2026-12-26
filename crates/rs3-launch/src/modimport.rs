//! `rs3 mods import`: turns a Community Edition pack (and optionally ECT) into mod layers
//! under `<data>/mods/` plus one launch profile per mod. Planning (`plan_import`) only reads
//! file names and `.mod` text; `import_pack` executes a plan by copying.
//!
//! The pack is compared with a stock reference ([`StockRef`]): a clean game folder
//! ([`GameFolderRef`], the pack is a separate folder) or the stock 1.60 file list
//! ([`StockListRef`], the pack is the game folder itself, with the mods copied into it).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::builtin_layers::is_built_in;
use crate::launcher::profiles::{SourceRecord, check_name, same_name};
use crate::launcher::staging::{Staging, has_mark, take_back};
use crate::modprofile::ModProfile;
use crate::setup::check::{STOCK_INI_KEYS, ini_mod_keys_differ, ini_text, proven_stock_or_player};
use crate::setup::copy::{
    CopyReport, Links, Meter, check_copy, child_ci, copy_missing_while, readable, same_bytes, save_in, stopped,
    sync_files, sync_names, write_whole,
};
use crate::setup::stocklist::{StockList, is_player_written_path};

/// What an import produced.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub layers: Vec<String>,
    pub profiles: Vec<String>,
    pub skipped: Vec<PathBuf>,
    /// Pack files left out because they equal the stock reference (or are the player's own).
    pub vanilla_dropped: usize,
    /// The game's ini files whose mod keys (package paths, mods) differ from the stock ones: a
    /// mod changed them, so they went into `ce-base`.
    pub changed_ini: Vec<PathBuf>,
    /// Layers already in `<data>/mods/` that were left as they were.
    pub kept: Vec<String>,
    /// Profiles that already existed and were left as they were.
    pub kept_profiles: Vec<String>,
    /// The mods of which no profile was made, and why.
    pub not_made: Vec<NotMade>,
    /// Bytes copied into `<data>/mods/` (the layers copied or replaced).
    pub bytes_copied: u64,
    /// The saves and key binds that the new profiles got.
    pub saves: CopyReport,
    /// See [`ImportPlan::renamed`].
    pub renamed: Vec<Renamed>,
    /// Each profile that was replaced, with the links in its plans and key binds. The new one has none
    /// of what they lead to; they are in the removed profile.
    pub left_out: Vec<(String, Vec<String>)>,
}

/// A mod of a pack of which no profile was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotMade {
    pub name: String,
    /// See [`ModProfile::title`].
    pub title: Option<String>,
    pub why: String,
}

/// A mod of a pack that is named like one of our own layers, and the layer it gets instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub from: String,
    pub to: String,
}

/// The line for the player.
impl std::fmt::Display for Renamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { from, to } = self;
        write!(f, "The files of the mod {from} are in the layer {to}, because {from} is the name of one of our own mods.")
    }
}

/// One file to copy: `src` into the layer at the layer-relative path `rel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFile {
    pub src: PathBuf,
    pub rel: PathBuf,
}

#[derive(Debug)]
pub struct PlannedLayer {
    pub name: String,
    pub files: Vec<PlanFile>,
    dirs: HashMap<String, String>,
    seen: HashSet<String>,
}

impl PlannedLayer {
    pub(crate) fn new(name: &str) -> Self {
        Self { name: name.into(), files: Vec::new(), dirs: HashMap::new(), seen: HashSet::new() }
    }

    /// Adds a file. Directory spellings merge case-insensitively into the first one seen;
    /// a file whose path collides case-insensitively with an earlier one goes to `skipped`.
    pub(crate) fn add(&mut self, src: &Path, rel: &Path, skipped: &mut Vec<PathBuf>) {
        let comps: Vec<String> =
            rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut out = PathBuf::new();
        let mut key = String::new();
        for (i, c) in comps.iter().enumerate() {
            key.push('/');
            key.push_str(&c.to_ascii_lowercase());
            if i + 1 == comps.len() {
                if !self.seen.insert(key.clone()) {
                    skipped.push(src.to_path_buf());
                    return;
                }
                out.push(c);
            } else {
                out.push(self.dirs.entry(key.clone()).or_insert_with(|| c.clone()));
            }
        }
        self.files.push(PlanFile { src: src.to_path_buf(), rel: out });
    }

    /// The size of its files, as far as they can be read.
    pub(crate) fn bytes(&self) -> u64 {
        self.files.iter().filter_map(|f| std::fs::metadata(&f.src).ok()).map(|m| m.len()).sum()
    }
}

#[derive(Debug)]
pub struct ImportPlan {
    pub layers: Vec<PlannedLayer>,
    pub profiles: Vec<ModProfile>,
    pub skipped: Vec<PathBuf>,
    pub vanilla_dropped: usize,
    /// See [`ImportReport::changed_ini`].
    pub changed_ini: Vec<PathBuf>,
    /// The `Save/` folders that a new profile gets its saves and key binds from, the first one
    /// first: that of the folder the mods are in.
    pub saves: Vec<PathBuf>,
    /// The layer `ect` and its profile are from a folder of their own.
    pub(crate) with_ect: bool,
    /// The mods whose layer has another name than the mod.
    pub renamed: Vec<Renamed>,
}

impl ImportPlan {
    /// The [`ImportPlan::saves`] for a profile of the plan. They are not the ones of ECT's own.
    pub(crate) fn saves_of(&self, p: &ModProfile) -> &[PathBuf] {
        if self.with_ect && p.layers == ["ect"] { &[] } else { &self.saves }
    }

    /// The plan of a pack, with another name (`-2`, else `-3` and so on) for each layer that is
    /// named like one of our own ([`is_built_in`]): that folder is ours, or holds a build that the
    /// player put in. The new name depends on the plan alone, never on what is on the disk, so a
    /// pack gets the same names every time.
    pub(crate) fn without_built_in_names(mut self) -> Self {
        for i in 0..self.layers.len() {
            let from = self.layers[i].name.clone();
            if !is_built_in(&from) {
                continue;
            }
            let taken = |n: &str| is_built_in(n) || self.layers.iter().any(|l| l.name.eq_ignore_ascii_case(n));
            let to = (2..).map(|n| format!("{from}-{n}")).find(|n| !taken(n)).expect("a name is free");
            self.layers[i].name.clone_from(&to);
            for l in self.profiles.iter_mut().flat_map(|p| &mut p.layers).filter(|l| **l == from) {
                l.clone_from(&to);
            }
            self.renamed.push(Renamed { from, to });
        }
        self
    }
}

/// Copies what is missing in the profile's overlay from a `Save/` folder.
pub(crate) fn copy_save(
    from: &Path,
    overlay: &Path,
    data: &Path,
    meter: &mut Meter<'_>,
) -> Result<CopyReport, String> {
    let to = child_ci(overlay, "Save").unwrap_or_else(|| overlay.join("Save"));
    copy_missing_while(from, &to, data, Links::Follow, &mut || meter.tell())
        .inspect_err(|e| meter.write_failed(e))
        .map_err(|e| format!("copying {} to {}: {e}", from.display(), to.display()))
}

/// The profile of the pack's `SupplyDrop.mod`: blueq's guide calls the pack "the Overhaul
/// Mod" (the single-player overhaul), so players look for that name.
pub const OVERHAUL: &str = "overhaul";

const PROXY_DLLS: [&str; 8] =
    ["d3d8", "d3dimm", "ddraw", "dinput8", "dsound", "dsoal-aldrv", "winmm", "wsock32"];
/// The pack's DARE audio chain: `SNDDSound3DDLL_ret.dll` is a forwarding proxy over
/// `R6MenuSong_DARE.dll`, which forwards to `R6DeathCam_DARE.dll` (Steam's own sound DLL under
/// another name). The proxy replaces a vanilla DLL and the other two have no package, so the
/// changed-DLL and unpaired-DLL rules would drop them; they only work as a set.
const DARE_CHAIN: [&str; 3] = ["snddsound3ddll_ret", "r6menusong_dare", "r6deathcam_dare"];
const PACKAGE_EXTS: [&str; 5] = ["u", "utx", "uax", "usx", "ukx"];
const NEVER_COPIED: [&str; 4] = ["asi", "exe", "bak", "log"];

fn lower_ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn lower_stem(p: &Path) -> String {
    p.file_stem().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// The name that a mod gets from its `.mod` file, for its layer and its profile. A dot in front
/// would hide its folder, and Windows drops dots and spaces at the end.
fn mod_name(stem: &str) -> String {
    stem.to_ascii_lowercase()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_string()
}

fn lower_components(rel: &Path) -> Vec<String> {
    rel.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).collect()
}

fn rel_key(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// The lowercase stem of a `system/<name>.u` key (a script package of the base `system/`).
fn system_package(key: &str) -> Option<String> {
    let (dir, name) = key.split_once('/')?;
    let name = name.strip_suffix(".u")?;
    (dir == "system" && !name.contains('/')).then(|| name.to_string())
}

/// A file an import never copies: programs, ASI plugins, backups, logs and proxy DLLs, and one with
/// the name of the launcher's own file.
pub(crate) fn ext_skipped(rel: &Path) -> bool {
    let ext = lower_ext(rel);
    has_mark(rel)
        || NEVER_COPIED.contains(&ext.as_str())
        || (ext == "dll" && PROXY_DLLS.contains(&lower_stem(rel).as_str()))
}

/// A game ini (`key`, a player-written path) at `abs` whose mod keys (package paths, mods) differ
/// from the stock ones: a mod changed it. Only `system/RavenShield.ini` has stock mod keys.
fn ini_mod_keys_changed(key: &str, abs: &Path) -> bool {
    if !key.ends_with(".ini") {
        return false;
    }
    let stock = if key == "system/ravenshield.ini" { STOCK_INI_KEYS } else { "" };
    std::fs::read(abs).is_ok_and(|b| ini_mod_keys_differ(stock, &ini_text(&b)))
}

/// All files under `root` as (relative, absolute), in a deterministic (name-sorted) walk.
/// Symlinks are not followed and not returned.
fn walk(root: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    fn go(dir: &Path, rel: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let r = rel.join(e.file_name());
            let ty = e.file_type().map_err(|e2| format!("{}: {e2}", e.path().display()))?;
            if ty.is_dir() {
                go(&e.path(), &r, out)?;
            } else if ty.is_file() {
                out.push((r, e.path()));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(root, Path::new(""), &mut out)?;
    Ok(out)
}

struct ModInfo {
    keyword: String,
    /// Lowercased folder names under `Mods/` named by `m_aExtraPaths=..\mods\<F>\...`.
    extra_folders: Vec<String>,
    /// Lowercased `m_aDescriptionPackage` values.
    description_packages: Vec<String>,
    /// `m_aExtraModMaps` keywords, in file order.
    extra_mod_maps: Vec<String>,
}

/// Reads a `.mod` file: `m_szKeyword` (any key case; value trimmed, quotes stripped, empty or
/// missing means the file stem), extra-path folders and description packages.
fn parse_mod(path: &Path) -> Result<ModInfo, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut keyword = None;
    let mut extra_folders = Vec::new();
    let mut description_packages = Vec::new();
    let mut extra_mod_maps = Vec::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().trim_matches('"').trim());
        match k.as_str() {
            "m_szkeyword" if keyword.is_none() && !v.is_empty() => keyword = Some(v.to_string()),
            "m_aextrapaths" => {
                let v = v.replace('\\', "/").to_ascii_lowercase();
                let mut parts = v.split('/').filter(|p| !p.is_empty() && *p != "..");
                if parts.next() == Some("mods")
                    && let Some(folder) = parts.next()
                    && !folder.contains('*')
                {
                    extra_folders.push(folder.to_string());
                }
            }
            "m_aextramodmaps" if !v.is_empty() => extra_mod_maps.push(v.to_string()),
            "m_adescriptionpackage" if !v.is_empty() => {
                description_packages.push(v.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    let keyword = keyword.unwrap_or_else(|| {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    });
    Ok(ModInfo { keyword, extra_folders, description_packages, extra_mod_maps })
}

/// What the pack is compared with. Keys are relative paths, lowercased, with `/`.
pub trait StockRef {
    /// A stock file exists at this path.
    fn has(&self, rel_key: &str) -> bool;
    /// The pack's file `abs` (at `rel`, as spelled in the pack) equals the stock one. An error when
    /// the stock one cannot be read, or once `go_on` says no.
    fn same(
        &self,
        rel_key: &str,
        rel: &Path,
        abs: &Path,
        go_on: &dyn Fn() -> bool,
    ) -> std::io::Result<bool>;
    /// The lowercase stems of the stock `system/*.u` script packages.
    fn system_packages(&self) -> Vec<String>;
    /// Whether `pack` can be imported against this reference.
    fn check_pack(&self, _pack: &Path) -> Result<(), String> {
        Ok(())
    }
    /// The pack is the game folder itself: its `Save/` is the player's, never a mod's.
    fn in_place(&self) -> bool {
        false
    }
}

fn canon(p: &Path) -> Result<PathBuf, String> {
    p.canonicalize().map_err(|e| format!("{}: {e}", p.display()))
}

/// A separate pack must not be the game folder, inside it, or contain it.
pub(crate) fn pack_guard(pack: &Path, game: &Path) -> Result<(), String> {
    let (cg, cp) = (canon(game)?, canon(pack)?);
    if cg.starts_with(&cp) || cp.starts_with(&cg) {
        return Err(format!("game folder {} is the pack, inside it, or contains it", game.display()));
    }
    Ok(())
}

/// A clean game folder: a pack file equals stock when the game has the same bytes at that path.
pub struct GameFolderRef {
    game: PathBuf,
    files: HashMap<String, PathBuf>,
}

impl GameFolderRef {
    pub fn new(game: &Path) -> Result<Self, String> {
        canon(game)?;
        let files: HashMap<String, PathBuf> =
            walk(game)?.into_iter().map(|(r, a)| (rel_key(&r), a)).collect();
        if !files.contains_key("system/core.u") {
            return Err(format!("{} is not a game folder: no system/Core.u", game.display()));
        }
        Ok(Self { game: game.to_path_buf(), files })
    }
}

impl StockRef for GameFolderRef {
    fn has(&self, rel_key: &str) -> bool {
        self.files.contains_key(rel_key)
    }
    fn same(
        &self,
        rel_key: &str,
        _rel: &Path,
        abs: &Path,
        go_on: &dyn Fn() -> bool,
    ) -> std::io::Result<bool> {
        let Some(orig) = self.files.get(rel_key) else {
            return Ok(false);
        };
        let mut on = || if go_on() { Ok(()) } else { Err(stopped()) };
        same_bytes(abs, orig, &mut on).or_else(|e| {
            // A file of the pack that cannot be read is planned: the copy then names all of them.
            if go_on() && !readable(abs) {
                Ok(false)
            } else {
                Err(e)
            }
        })
    }
    fn system_packages(&self) -> Vec<String> {
        self.files.keys().filter_map(|k| system_package(k)).collect()
    }
    fn check_pack(&self, pack: &Path) -> Result<(), String> {
        pack_guard(pack, &self.game)
    }
}

/// The stock 1.60 file list, for a game folder with mods copied into it (`folder`, which is
/// also the pack). A file equals stock only when that is proven: a package or PE file whose size
/// and header numbers match the list, or the player's own file (a game ini only with stock mod
/// keys). Any other file at a stock path (sounds, images, text, language files) may be a mod's
/// same-size change, so it is copied into `ce-base`.
pub struct StockListRef<'a> {
    pub list: &'a StockList,
    pub folder: &'a Path,
}

impl StockRef for StockListRef<'_> {
    /// Listed, or a file the game writes while playing (listed or not; logs anywhere).
    fn has(&self, rel_key: &str) -> bool {
        self.list.get(rel_key).is_some() || is_player_written_path(rel_key) || rel_key.ends_with(".log")
    }
    fn same(
        &self,
        _rel_key: &str,
        rel: &Path,
        _abs: &Path,
        _: &dyn Fn() -> bool,
    ) -> std::io::Result<bool> {
        let rel: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Ok(proven_stock_or_player(
            self.folder,
            &rel.join("/"),
            self.list,
        ))
    }
    /// The stock list's `system/*.u` (the folder's own are the pack's, which the planner adds).
    fn system_packages(&self) -> Vec<String> {
        self.list.iter().filter_map(|e| system_package(&rel_key(Path::new(&e.path)))).collect()
    }
    fn check_pack(&self, pack: &Path) -> Result<(), String> {
        if canon(pack)? != canon(self.folder)? {
            return Err(format!(
                "{} is not the folder the stock list is compared with ({})",
                pack.display(),
                self.folder.display()
            ));
        }
        Ok(())
    }
    fn in_place(&self) -> bool {
        true
    }
}

/// Decides which source file goes to which layer-relative path, which profiles to write
/// and which files to leave out, against a clean game folder. Reads file names and `.mod` text
/// (and, for files at a stock path, their bytes) only.
pub fn plan_import(pack: &Path, game: &Path, ect: Option<&Path>) -> Result<ImportPlan, String> {
    pack_guard(pack, game)?;
    plan_checked(pack, &GameFolderRef::new(game)?, ect, &|| true)
}

/// [`plan_import`] against any stock reference.
pub fn plan_import_with(
    pack: &Path,
    stock: &dyn StockRef,
    ect: Option<&Path>,
) -> Result<ImportPlan, String> {
    stock.check_pack(pack)?;
    plan_checked(pack, stock, ect, &|| true)
}

/// [`plan_import_with`] once the pack is known to suit the reference. It ends with an error when
/// `go_on` says no: comparing a large pack with the game takes long.
pub(crate) fn plan_checked(
    pack: &Path,
    stock: &dyn StockRef,
    ect: Option<&Path>,
    go_on: &dyn Fn() -> bool,
) -> Result<ImportPlan, String> {
    let in_place = stock.in_place();
    let mut vanilla_dropped = 0;
    let mut changed_ini = Vec::new();
    let files = walk(pack)?;
    // Script packages the game or the pack's base `system/` already provides.
    let sys_pkgs: HashSet<String> = stock
        .system_packages()
        .into_iter()
        .chain(files.iter().filter_map(|(r, _)| system_package(&rel_key(r))))
        .collect();
    let paired: HashSet<String> = files
        .iter()
        .filter(|(r, _)| PACKAGE_EXTS.contains(&lower_ext(r).as_str()))
        .map(|(r, _)| lower_stem(r))
        .collect();

    let mut skipped = Vec::new();
    let mut base = PlannedLayer::new("ce-base");
    // (stem, `.mod` file, its rel path, parsed contents)
    let mut mods: Vec<(String, PathBuf, PathBuf, ModInfo)> = Vec::new();
    let mut mod_dir_files: Vec<(PathBuf, PathBuf)> = Vec::new();


    let add_base = |rel: &Path,
                    abs: &PathBuf,
                    base: &mut PlannedLayer,
                    skipped: &mut Vec<PathBuf>,
                    dropped: &mut usize,
                    changed_ini: &mut Vec<PathBuf>|
     -> Result<(), String> {
        let key = rel_key(rel);
        // A file equal to stock is left out (counted), whatever its type.
        if stock.has(&key)
            && stock
                .same(&key, rel, abs, go_on)
                .map_err(|e| e.to_string())?
        {
            *dropped += 1;
            return Ok(());
        }
        if ext_skipped(rel) {
            skipped.push(abs.clone());
            return Ok(());
        }
        // A changed file at a vanilla path is the pack's own version (textures, sounds,
        // scripts, R6ClassDefines.ini) and goes in, except a changed DLL, which is listed
        // (R6GameService.dll: decided with online play).
        let dare = lower_ext(rel) == "dll"
            && lower_components(rel).len() == 2
            && lower_components(rel)[0] == "system"
            && DARE_CHAIN.contains(&lower_stem(rel).as_str());
        if dare {
            base.add(abs, rel, skipped);
            return Ok(());
        }
        if stock.has(&key) {
            if lower_ext(rel) == "dll" {
                skipped.push(abs.clone());
            } else {
                if is_player_written_path(&key) && ini_mod_keys_changed(&key, abs) {
                    changed_ini.push(abs.clone());
                }
                base.add(abs, rel, skipped);
            }
            return Ok(());
        }
        if lower_ext(rel) == "dll" && !paired.contains(&lower_stem(rel)) {
            skipped.push(abs.clone());
            return Ok(());
        }
        base.add(abs, rel, skipped);
        Ok(())
    };

    for (rel, abs) in &files {
        if !go_on() {
            return Err(stopped().to_string());
        }
        let top = rel.components().next().unwrap().as_os_str().to_string_lossy().to_ascii_lowercase();
        let depth = rel.components().count();
        match top.as_str() {
            // A separate pack's plans are content; its profiles (user.ini) would replace the
            // player's. In the game folder itself, all of `Save/` is the player's.
            "save" if !in_place && depth > 2 && lower_components(rel)[1] == "plan" => {
                add_base(
                    rel,
                    abs,
                    &mut base,
                    &mut skipped,
                    &mut vanilla_dropped,
                    &mut changed_ini,
                )?;
            }
            "save" | "song-tool" => {}
            "mods" if depth == 1 => skipped.push(abs.clone()),
            // Custom operatives: base files, new to vanilla only (like any other base path).
            "mods" if depth > 2 && lower_components(rel)[1] == "newoperative" => {
                add_base(
                    rel,
                    abs,
                    &mut base,
                    &mut skipped,
                    &mut vanilla_dropped,
                    &mut changed_ini,
                )?;
            }
            "mods" if depth == 2 => {
                let name = rel.file_name().unwrap().to_string_lossy().to_ascii_lowercase();
                if name.ends_with(".mod") {
                    // The pack's own list for the vanilla mod (OpenRVS beacon and server,
                    // OpenRenderFix, BloodSplats, SFXMOD, RealSmoke, TangoAI, headmic). No
                    // profile starts it with `ce-base` layered: each profile that layers
                    // `ce-base` starts another mod keyword (SupplyDrop and the rest have
                    // their own lists), and `ect` brings its own. Only a vanilla-plus-pack
                    // profile would load it, and it names `R6headmic`, which the pack no
                    // longer ships.
                    if name == "ravenshield.mod" {
                        let key = rel_key(rel);
                        if stock.has(&key)
                            && stock
                                .same(&key, rel, abs, go_on)
                                .map_err(|e| e.to_string())?
                        {
                            vanilla_dropped += 1;
                        } else {
                            skipped.push(abs.clone());
                        }
                        continue;
                    }
                    let info = parse_mod(abs)?;
                    let stem = mod_name(&lower_stem(rel));
                    if stem.is_empty() || stem == "vanilla" {
                        if stem == "vanilla" {
                            return Err(format!("{} would shadow the vanilla profile", abs.display()));
                        }
                        skipped.push(abs.clone());
                        continue;
                    }
                    mods.push((stem, abs.clone(), rel.clone(), info));
                } else if name.ends_with(".mod.disabled") || ext_skipped(rel) {
                    skipped.push(abs.clone());
                } else {
                    base.add(abs, rel, &mut skipped);
                }
            }
            "mods" => mod_dir_files.push((rel.clone(), abs.clone())),
            _ => add_base(
                rel,
                abs,
                &mut base,
                &mut skipped,
                &mut vanilla_dropped,
                &mut changed_ini,
            )?,
        }
    }

    // Also in the last file.
    if !go_on() {
        return Err(stopped().to_string());
    }
    let mut layers = vec![base];
    let mut profiles = Vec::new();
    let mut claimed: HashSet<String> = HashSet::new();
    for (stem, mod_abs, mod_rel, info) in &mods {
        let kw = &info.keyword;
        check_name(stem).map_err(|e| {
            format!(
                "{} cannot be imported under this name. {e}",
                mod_abs.display()
            )
        })?;
        if layers.iter().any(|l| &l.name == stem) {
            return Err(format!("two mods map to layer {stem}"));
        }
        let mut layer = PlannedLayer::new(stem);
        layer.add(mod_abs, mod_rel, &mut skipped);
        let mut wanted: HashSet<String> = info.extra_folders.iter().cloned().collect();
        wanted.insert(kw.to_ascii_lowercase());
        let have = |pkg: &str, folders: &HashSet<String>| {
            sys_pkgs.contains(pkg)
                || mod_dir_files.iter().any(|(rel, _)| {
                    let c = lower_components(rel);
                    c.len() == 4 && c[2] == "system" && folders.contains(&c[1]) && lower_stem(rel) == pkg
                })
        };
        let own = wanted.clone();
        for pkg in &info.description_packages {
            if have(pkg, &own) {
                continue;
            }
            for (rel, _) in &mod_dir_files {
                let c = lower_components(rel);
                if c.len() == 4
                    && c[2] == "system"
                    && Path::new(&c[3]).extension().is_some_and(|e| e == "u")
                    && &lower_stem(rel) == pkg
                {
                    wanted.insert(c[1].clone());
                }
            }
        }
        for (rel, abs) in &mod_dir_files {
            let folder = rel.components().nth(1).unwrap().as_os_str().to_string_lossy();
            let folder = folder.to_ascii_lowercase();
            if !wanted.contains(&folder) {
                continue;
            }
            claimed.insert(folder);
            if ext_skipped(rel) {
                skipped.push(abs.clone());
            } else {
                layer.add(abs, rel, &mut skipped);
            }
        }
        layers.push(layer);
        let mut chain = vec!["ce-base".to_string()];
        for want in &info.extra_mod_maps {
            let w = mod_name(want);
            let hit = mods.iter().find(|(st, _, _, i)| *st == w && i.keyword.eq_ignore_ascii_case(want));
            match hit {
                Some((st, ..)) if st != stem => chain.push(st.clone()),
                Some(_) => {}
                None => {
                    return Err(format!(
                        "{}: m_aExtraModMaps={want} but no {want}.mod with that keyword",
                        mod_abs.display()
                    ));
                }
            }
        }
        chain.push(stem.clone());
        let name = if stem == "supplydrop" { OVERHAUL.to_string() } else { stem.clone() };
        if profiles.iter().any(|p: &ModProfile| p.name == name) {
            return Err(format!("two mods map to profile {name}"));
        }
        // Community Edition 2.6 (the first with the HD menu package): its main mod has a feature list.
        let features = (name == OVERHAUL && sys_pkgs.contains("r6cemenuhd")).then(|| "ce-2.6".to_string());
        profiles.push(ModProfile {
            name,
            mod_keyword: kw.clone(),
            layers: chain,
            hidden_gadgets: Vec::new(),
            features,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        });
    }
    // Mod folders no enabled `.mod` names (a disabled mod's, or a game type's): base files. The
    // original install has them and enabled mods read them at run time (Supply Drops' PMC
    // Command bootstrap reads `Mods/PMCCommand`, Zombie Extraction loads its textures).
    for (rel, abs) in &mod_dir_files {
        let folder = rel.components().nth(1).unwrap().as_os_str().to_string_lossy();
        if claimed.contains(&folder.to_ascii_lowercase()) {
            continue;
        }
        if ext_skipped(rel) {
            skipped.push(abs.clone());
        } else {
            layers[0].add(abs, rel, &mut skipped);
        }
    }

    for p in profiles
        .iter_mut()
        .filter(|p| !crate::names::is_known(&p.name))
    {
        p.title = own_name(&layers, p);
    }

    if let Some(ect) = ect {
        if layers.iter().any(|l| l.name == "ect") {
            return Err("a pack mod maps to layer ect, which is the ECT layer's name".into());
        }
        let src = ect.join("StandaloneFiles").join("VanillaVersion");
        let mut layer = PlannedLayer::new("ect");
        for (rel, abs) in walk(&src)? {
            if ext_skipped(&rel) {
                skipped.push(abs);
            } else {
                layer.add(&abs, &rel, &mut skipped);
            }
        }
        layers.push(layer);
        profiles.push(ModProfile {
            name: "ect".into(),
            mod_keyword: "RavenShield".into(),
            layers: vec!["ect".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        });
    }
    let saves = save_in(pack).into_iter().collect();
    Ok(ImportPlan { layers, profiles, skipped, vanilla_dropped, changed_ini, saves, with_ect: ect.is_some(), renamed: Vec::new() })
}

/// What the mod of this profile calls itself in the game's menus: `ModName` in the section of its
/// keyword, in the layer that wins first. Each has it in `R6Mod.int`; the mod's own may have it in
/// any other `.int` file.
fn own_name(layers: &[PlannedLayer], p: &ModProfile) -> Option<String> {
    let chain = p.layers.iter().rev();
    let chain = chain.filter_map(|n| layers.iter().find(|l| l.name == *n));
    chain.enumerate().find_map(|(i, layer)| {
        let ints = layer.files.iter().filter(|f| lower_ext(&f.rel) == "int");
        let (first, mut rest): (Vec<_>, Vec<_>) = ints.partition(|f| lower_stem(&f.rel) == "r6mod");
        if i > 0 {
            rest.clear();
        }
        first.into_iter().chain(rest).find_map(|f| {
            // A text of a few lines. What is much larger is none.
            let small = std::fs::metadata(&f.src).is_ok_and(|m| m.len() < 1 << 20);
            let bytes = small.then(|| std::fs::read(&f.src).ok())??;
            mod_name_in(&int_text(&bytes), &p.mod_keyword)
        })
    })
}

/// UTF-16 or UTF-8 with its mark, UTF-8 without one, or else what Windows had before those.
fn int_text(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => text.into(),
            Err(_) => bytes.iter().map(|b| windows_1252(*b)).collect(),
        },
    }
}

/// The letter of a byte in the code page of Western Windows. Five bytes have none.
fn windows_1252(byte: u8) -> char {
    const FROM_80: [char; 32] = [
        '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{fffd}', '\u{17d}',
        '\u{fffd}', '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}',
        '\u{fffd}', '\u{17e}', '\u{178}',
    ];
    match byte {
        0x80..=0x9f => FROM_80[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

fn mod_name_in(text: &str, keyword: &str) -> Option<String> {
    let mut ours = false;
    for line in text.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            ours = section.eq_ignore_ascii_case(keyword);
        } else if ours
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("ModName")
        {
            let name = crate::names::clean(value.trim().trim_matches('"'));
            // It has to fit in a list.
            return name.filter(|n| n.chars().count() <= 40);
        }
    }
    None
}

/// The folder of layer `name` in `mods_dir`, its name in any case (Windows and macOS file
/// systems ignore case); `None` when there is none.
pub(crate) fn layer_dir(mods_dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = mods_dir.join(name);
    if exact.is_dir() {
        return Some(exact);
    }
    let mut hits: Vec<PathBuf> = std::fs::read_dir(mods_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name) && e.path().is_dir())
        .map(|e| e.path())
        .collect();
    hits.sort();
    hits.into_iter().next()
}

/// Copies the layer into `mods_dir`, where it is not there yet, with its source record. Every copied
/// file is read back.
pub(crate) fn copy_layer(layer: &PlannedLayer, mods_dir: &Path, meter: &mut Meter<'_>) -> Result<(), String> {
    meter.layer(&layer.name);
    copy_layer_with(layer, mods_dir, meter, &mut |meter, src, dst| meter.copy(src, dst))
        .inspect_err(|_| meter.look_at(layer.files.iter().map(|f| f.src.as_path())))
}

/// [`copy_layer`], copying each file with `copy`.
fn copy_layer_with<'a>(
    layer: &PlannedLayer,
    mods_dir: &Path,
    meter: &mut Meter<'a>,
    copy: &mut dyn FnMut(&mut Meter<'a>, &Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let record = SourceRecord::of(layer, meter)?;
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let tmp = Staging::make(mods_dir, &format!(".{}.importing", layer.name))
        .inspect_err(|e| meter.write_failed(e))
        .map_err(|e| io(mods_dir, e))?;
    for (f, id) in layer.files.iter().zip(record.ids()) {
        let dst = tmp.path().join(&f.rel);
        if let Some(d) = dst.parent() {
            make_dir(d, meter)?;
        }
        copy(meter, &f.src, &dst).map_err(|e| io(&f.src, e))?;
        check_copy(&dst, id).map_err(|e| io(&f.src, e))?;
    }
    sync_files(
        tmp.path(),
        layer.files.iter().map(|f| tmp.path().join(&f.rel)),
    )
    .inspect_err(|e| meter.write_failed(e))
    .map_err(|e| io(tmp.path(), e))?;
    // A record without its layer may be there. None is better than that one beside the new layer,
    // should this stop here.
    let dest = mods_dir.join(&layer.name);
    // But the record of a layer that is there after all is that layer's.
    if dest.symlink_metadata().is_ok() {
        return Err(io(&dest, std::io::ErrorKind::AlreadyExists.into()));
    }
    let record_file = SourceRecord::path(mods_dir, &layer.name);
    let old_record = std::fs::read(&record_file).ok();
    let _ = std::fs::remove_file(&record_file);
    if let Err(e) = tmp.publish(&dest) {
        if let Some(bytes) = old_record {
            let _ = write_whole(&record_file, &bytes);
        }
        return Err(io(&dest, e));
    }
    record
        .write(mods_dir, &layer.name)
        .inspect_err(|e| {
            meter.write_failed(e);
            take_back(&dest);
        })
        .map_err(|e| io(&record_file, e))?;
    sync_names(mods_dir);
    Ok(())
}

/// Makes the folder and those above it; `meter` hears of a full drive.
fn make_dir(dir: &Path, meter: &mut Meter<'_>) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .inspect_err(|e| meter.write_failed(e))
        .map_err(|e| format!("{}: {e}", dir.display()))
}

/// Copies the planned layers into `<data>/mods/` and writes the profiles, against a clean
/// game folder.
pub fn import_pack(
    pack: &Path,
    game: &Path,
    data: &Path,
    ect: Option<&Path>,
) -> Result<ImportReport, String> {
    import_plan(plan_import(pack, game, ect)?, data)
}

/// [`import_pack`] against any stock reference.
pub fn import_with(
    pack: &Path,
    stock: &dyn StockRef,
    data: &Path,
    ect: Option<&Path>,
) -> Result<ImportReport, String> {
    import_plan(plan_import_with(pack, stock, ect)?, data)
}

/// Executes a plan. A layer that is in `<data>/mods/` already and a profile that exists are left as
/// they are, and are listed in [`ImportReport::kept`] and [`ImportReport::kept_profiles`].
pub fn import_plan(plan: ImportPlan, data: &Path) -> Result<ImportReport, String> {
    let mut always = |_: crate::setup::copy::Progress<'_>| true;
    let mut meter = Meter::new(&mut always);
    import_metered(plan, data, &mut meter, &mut |_| Ok(()))
}

/// [`import_plan`], copying with `meter`, which can stop it. A profile is written as soon as its
/// layers and, for a new one, its saves and key binds are there. So a profile that exists is whole,
/// whenever the copy ends: one without key binds would get vanilla's when it is played. `made` hears
/// of each new profile once its file is there.
pub(crate) fn import_metered(
    plan: ImportPlan,
    data: &Path,
    meter: &mut Meter<'_>,
    made: &mut dyn FnMut(&ModProfile) -> std::io::Result<()>,
) -> Result<ImportReport, String> {
    let mods_dir = data.join("mods");
    make_dir(&mods_dir, meter)?;
    let existing = ModProfile::list(data);
    let mut kept_profiles = Vec::new();
    let mut saves = CopyReport::default();
    let mut write = |p: &ModProfile, meter: &mut Meter<'_>| -> Result<(), String> {
        // Windows and macOS file systems take some names for one.
        if existing.iter().any(|n| same_name(n, &p.name)) {
            kept_profiles.push(p.name.clone());
            return Ok(());
        }
        for from in plan.saves_of(p) {
            saves.extend(copy_save(from, &p.overlay_dir(data), data, meter)?);
        }
        crate::pack_ini::keep_own_settings(data, p, plan.saves_of(p), meter)?;
        // The last time that a stop is heard before the profile is there.
        meter.tell().map_err(|e| e.to_string())?;
        let mut failed = |e: std::io::Error| {
            meter.write_failed(&e);
            format!("profile {}: {e}", p.name)
        };
        if p.save_new(data).map_err(&mut failed)? {
            made(p).map_err(failed)?;
        } else {
            // Made by someone else since the list was read: theirs.
            kept_profiles.push(p.name.clone());
        }
        Ok(())
    };
    // The profiles still to write, each after the last of its layers.
    let mut waiting: Vec<&ModProfile> = plan.profiles.iter().collect();
    let mut write_ready = |to_come: &[PlannedLayer], meter: &mut Meter<'_>| -> Result<(), String> {
        let (wait, ready): (Vec<_>, Vec<_>) = std::mem::take(&mut waiting)
            .into_iter()
            .partition(|p| to_come.iter().any(|l| p.layers.iter().any(|n| n.eq_ignore_ascii_case(&l.name))));
        waiting = wait;
        ready.into_iter().try_for_each(|p| write(p, meter))
    };
    let mut kept = Vec::new();
    let mut bytes_copied = 0;
    for (i, l) in plan.layers.iter().enumerate() {
        if layer_dir(&mods_dir, &l.name).is_some() {
            kept.push(l.name.clone());
        } else {
            copy_layer(l, &mods_dir, meter)?;
            bytes_copied += l.bytes();
        }
        write_ready(&plan.layers[i + 1..], meter)?;
    }
    write_ready(&[], meter)?;
    Ok(ImportReport {
        layers: plan.layers.iter().map(|l| l.name.clone()).collect(),
        profiles: plan.profiles.iter().map(|p| p.name.clone()).collect(),
        skipped: plan.skipped,
        vanilla_dropped: plan.vanilla_dropped,
        changed_ini: plan.changed_ini,
        kept,
        kept_profiles,
        not_made: Vec::new(),
        bytes_copied,
        saves,
        renamed: plan.renamed,
        left_out: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs3-modimport-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn game_dir(tag: &str) -> PathBuf {
        let d = tmp(tag);
        put(&d, "System/Core.u", "core");
        d
    }

    fn put(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    fn layer<'a>(plan: &'a ImportPlan, name: &str) -> &'a PlannedLayer {
        plan.layers.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("no layer {name}"))
    }

    fn rels(l: &PlannedLayer) -> Vec<String> {
        let mut v: Vec<String> =
            l.files.iter().map(|f| f.rel.to_string_lossy().replace('\\', "/")).collect();
        v.sort();
        v
    }

    #[test]
    fn base_files_new_or_changed_go_to_ce_base_and_identical_copies_do_not() {
        let (pack, game, data) = (tmp("b-pack"), game_dir("b-game"), tmp("b-data"));
        put(&game, "System/Vanilla.ini", "v");
        put(&pack, "system/vanilla.INI", "override");
        put(&game, "Sounds/Same.uax", "same");
        put(&pack, "sounds/same.uax", "same");
        put(&pack, "system/New.u", "n");
        put(&pack, "Mods/Extra.game", "g");
        put(&pack, "Save/Profiles/user.ini", "s");
        put(&pack, "Song-Tool/t.txt", "t");
        let r = import_pack(&pack, &game, &data, None).unwrap();
        assert_eq!(r.layers, ["ce-base"]);
        let base = data.join("mods/ce-base");
        assert!(base.join("system/New.u").is_file());
        assert!(base.join("Mods/Extra.game").is_file());
        assert_eq!(fs::read_to_string(base.join("system/vanilla.INI")).unwrap(), "override");
        assert!(!base.join("sounds").exists(), "an identical copy of a vanilla file is left out");
        assert!(!base.join("Save/Profiles").exists() && !base.join("Song-Tool").exists());
    }

    /// Planning compares a pack with the game, which can take long.
    #[test]
    fn planning_can_be_stopped_also_inside_a_large_file() {
        let (pack, game) = (tmp("st-pack"), game_dir("st-game"));
        for root in [&pack, &game] {
            put(root, "Textures/Long.utx", &"x".repeat(9 << 20));
        }
        let stock = GameFolderRef::new(&game).unwrap();
        let calls = std::cell::Cell::new(0);
        let count = || {
            calls.set(calls.get() + 1);
            true
        };
        assert_eq!(
            plan_checked(&pack, &stock, None, &count)
                .unwrap()
                .vanilla_dropped,
            1
        );
        let all = calls.get();
        assert!(all > 3, "{all}");
        for n in 0..all {
            calls.set(0);
            let go_on = || {
                calls.set(calls.get() + 1);
                calls.get() <= n
            };
            assert!(
                plan_checked(&pack, &stock, None, &go_on).is_err(),
                "{n} of {all}"
            );
        }
    }

    /// The name of the `.mod` file becomes the name of a layer and of a profile.
    #[test]
    fn layers_get_names_that_every_system_can_hold() {
        let (pack, game) = (tmp("n-pack"), game_dir("n-game"));
        put(&pack, "System/Core.u", "core");
        put(
            &pack,
            "Mods/ Zombies. .mod",
            "m_szKeyword=Zombies\nm_aExtraModMaps=.Refreshing\n",
        );
        put(&pack, "Mods/..mod", "m_szKeyword=Nothing\n");
        // A map list names another mod by its file and its keyword.
        put(&pack, "Mods/.Refreshing.mod", "m_szKeyword=.Refreshing\n");
        let plan = plan_import(&pack, &game, None).unwrap();
        let mut names: Vec<_> = plan.profiles.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        assert_eq!(names, [" zombies", "refreshing"]);
        assert_eq!(
            plan.profiles
                .iter()
                .find(|p| p.name == " zombies")
                .unwrap()
                .layers,
            ["ce-base", "refreshing", " zombies"]
        );
        put(&pack, "Mods/Con.mod", "m_szKeyword=Con\n");
        let e = plan_import(&pack, &game, None).unwrap_err();
        assert!(
            e.contains("Con.mod") && e.contains("Windows keeps this name"),
            "{e}"
        );
    }

    #[test]
    fn a_new_profile_gets_the_packs_saves_and_one_that_is_there_keeps_its_own() {
        let (pack, game, data, ect) = (tmp("sv-pack"), game_dir("sv-game"), tmp("sv-data"), tmp("sv-ect"));
        put(&pack, "System/Core.u", "core");
        for name in ["Merc", "Zombies"] {
            put(&pack, &format!("Mods/{name}.mod"), &format!("m_szKeyword={name}\n"));
            put(&pack, &format!("Mods/{name}/System/{name}.u"), name);
        }
        put(&pack, "Save/Profiles/user.ini", "the pack's");
        put(&ect, "StandaloneFiles/VanillaVersion/Textures/ECT_Main.utx", "e");
        put(&data, "mod-profiles/merc.json", r#"{"name": "merc", "mod_keyword": "X", "layers": []}"#);
        put(&data, "overlay/Save/Profiles/user.ini", "vanilla's");
        let r = import_pack(&pack, &game, &data, Some(&ect)).unwrap();
        assert_eq!(r.profiles, ["merc", "zombies", "ect"]);
        assert_eq!(r.saves.copied, [data.join("overlays/zombies/Save/Profiles/user.ini")]);
        let binds = |name: &str| {
            let r = ModProfile::load(&data, name).unwrap().resolve(&data).unwrap();
            fs::read_to_string(r.overlay.join("Save/Profiles/user.ini")).unwrap()
        };
        assert_eq!(binds("zombies"), "the pack's");
        assert_eq!(binds("merc"), "vanilla's", "it was there");
        assert_eq!(binds("ect"), "vanilla's", "its files are not the pack's");
    }

    #[test]
    fn a_short_copy_is_not_checked() {
        use crate::setup::check::tests::package;
        let (pack, data) = (tmp("sc-pack"), tmp("sc-data"));
        put(&pack, "Sounds/a.uax", "sound");
        put_bytes(&pack, "System/B.u", &package(1, 5, 412, 300));
        let mut l = PlannedLayer::new("x");
        for rel in ["Sounds/a.uax", "System/B.u"] {
            l.add(&pack.join(rel), Path::new(rel), &mut Vec::new());
        }
        copy_layer(&l, &data, &mut Meter::new(&mut |_| true)).unwrap();
        put(&data, "x/mine.txt", "mine");
        let record = fs::read(data.join("x.source.json")).unwrap();
        // Cut short, and as long as it should be but another package.
        for (file, bytes) in [("a.uax", b"sou".to_vec()), ("B.u", package(2, 5, 412, 300))] {
            let mut copy = |_: &mut Meter<'_>, src: &Path, dst: &Path| {
                if src.ends_with(file) { fs::write(dst, &bytes) } else { fs::copy(src, dst).map(drop) }
            };
            let e = copy_layer_with(&l, &data, &mut Meter::new(&mut |_| true), &mut copy).unwrap_err();
            assert!(e.contains(file), "{e}");
            assert!(data.join("x/mine.txt").is_file(), "the old layer is still there");
            assert_eq!(fs::read(data.join("x.source.json")).unwrap(), record);
            assert_eq!(fs::read_dir(&data).unwrap().count(), 2, "nothing half-copied is left");
        }
    }

    #[test]
    fn a_drive_that_is_full_in_the_middle_of_a_layer_leaves_nothing_of_it() {
        let (pack, data) = (tmp("middle-pack"), tmp("middle-data"));
        let mut l = PlannedLayer::new("x");
        for rel in ["a.uax", "b.uax"] {
            put(&pack, rel, "sound");
            l.add(&pack.join(rel), Path::new(rel), &mut Vec::new());
        }
        put(&data, "y/mine.txt", "mine");
        // What the system says then: of the disk, and on Windows of a file and of a quota too.
        let codes: &[i32] = if cfg!(windows) { &[112, 39, 1295] } else { &[28] };
        for code in codes {
            let mut always = |_: crate::setup::copy::Progress<'_>| true;
            let mut meter = Meter::new(&mut always);
            let mut copy = |m: &mut Meter<'_>, src: &Path, dst: &Path| {
                if src.ends_with("a.uax") {
                    return m.copy(src, dst);
                }
                fs::write(dst, "so")?;
                let e = std::io::Error::from_raw_os_error(*code);
                m.write_failed(&e);
                Err(e)
            };
            assert!(copy_layer_with(&l, &data, &mut meter, &mut copy).is_err());
            assert!(meter.full, "{code}");
            assert_eq!(fs::read_to_string(data.join("y/mine.txt")).unwrap(), "mine");
            assert_eq!(fs::read_dir(&data).unwrap().count(), 1, "nothing half-copied is left");
        }
    }

    /// A layer is copied while something is in the way of each file and folder there, and of the
    /// pack.
    #[test]
    fn a_layer_with_something_in_its_way_is_there_whole_or_not_at_all() {
        use crate::test_fs::blocks;
        let start = || {
            let d = tempfile::tempdir().unwrap();
            put(d.path(), "pack/Mods/X/a.u", "new");
            put(d.path(), "pack/Mods/X.mod", "new");
            put(d.path(), "mods/y/Mods/Y.mod", "another");
            put(d.path(), "mods/.x.importing/Mods/X.mod", "not ours");
            d
        };
        let copy = |root: &Path| {
            let mut l = PlannedLayer::new("x");
            for rel in ["Mods/X/a.u", "Mods/X.mod"] {
                l.add(&root.join("pack").join(rel), Path::new(rel), &mut Vec::new());
            }
            copy_layer(&l, &root.join("mods"), &mut Meter::new(&mut |_| true))
        };
        let d = start();
        for (rel, at) in all(d.path()) {
            for block in blocks(&at) {
                let d = start();
                let mods = d.path().join("mods");
                let what = format!("{block:?} at {}", rel.display());
                let Some(blocked) = block.set(&d.path().join(&rel)) else { return };
                let done = copy(d.path());
                drop(blocked);
                if done.is_err() {
                    assert_eq!(fs::read_dir(&mods).unwrap().count(), 2, "{what}: {done:?}");
                    copy(d.path()).unwrap_or_else(|e| panic!("{what}, again: {e}"));
                }
                let read = |rel: &str| fs::read_to_string(mods.join(rel)).unwrap();
                assert_eq!((read("x/Mods/X.mod"), read("x/Mods/X/a.u")), ("new".into(), "new".into()), "{what}");
                assert_eq!(read("y/Mods/Y.mod"), "another", "{what}");
                assert_eq!(read(".x.importing/Mods/X.mod"), "not ours", "{what}");
                assert_eq!(fs::read_dir(&mods).unwrap().count(), 4, "{what}: and the record of the layer");
                assert!(copy(d.path()).is_err(), "{what}: never over one that is there");
            }
        }
    }

    #[test]
    fn what_an_earlier_copy_left_does_not_join_the_new_layer() {
        let (pack, d) = (tmp("stray-pack"), tempfile::tempdir().unwrap());
        let data = d.path();
        put(&pack, "a.u", "new");
        let mut l = PlannedLayer::new("x");
        l.add(&pack.join("a.u"), Path::new("a.u"), &mut Vec::new());
        let mut left = Staging::make(data, ".x.importing").unwrap();
        left.keep();
        put(left.path(), "Mods/stray.u", "of another version");
        let dir = left.path().join("Mods");
        crate::test_fs::stuck(&dir, &dir.join("stray.u"), || {
            assert!(crate::launcher::staging::delete(left.path()).is_err());
            copy_layer(&l, data, &mut Meter::new(&mut |_| true)).unwrap();
            assert_eq!(fs::read_dir(data.join("x")).unwrap().count(), 1);
            assert_eq!(fs::read_to_string(data.join("x/a.u")).unwrap(), "new");
        });
        crate::launcher::staging::delete(left.path()).expect("still known as ours");
    }

    /// Every file and folder under `root`.
    fn all(root: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(dir) = todo.pop() {
            for at in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                if at.symlink_metadata().unwrap().is_dir() {
                    todo.push(at.clone());
                }
                out.push((at.strip_prefix(root).unwrap().to_path_buf(), at));
            }
        }
        out
    }

    #[test]
    fn what_a_link_leads_to_outlives_the_layer_it_is_in() {
        use crate::test_fs::link_dir;
        let (pack, outside) = (tmp("link-pack"), tmp("link-outside"));
        put(&outside, "Maps/mine.rsm", "mine");
        put(&pack, "a.u", "a");
        let mut l = PlannedLayer::new("x");
        l.add(&pack.join("a.u"), Path::new("a.u"), &mut Vec::new());
        for failed in [false, true] {
            // In the folder of an earlier copy, and in the place of it or of the layer.
            for at in [".x.importing/link", ".x.importing", "x"] {
                let d = tempfile::tempdir().unwrap();
                let data = d.path();
                fs::create_dir_all(data.join(at).parent().unwrap()).unwrap();
                link_dir(&outside, &data.join(at));
                let mut copy = |m: &mut Meter<'_>, src: &Path, dst: &Path| {
                    if failed { Err(std::io::Error::other("no")) } else { m.copy(src, dst) }
                };
                let done = copy_layer_with(&l, data, &mut Meter::new(&mut |_| true), &mut copy);
                assert_eq!(done.is_err(), failed || at == "x", "{at}: {done:?}");
                assert_eq!(fs::read_to_string(outside.join("Maps/mine.rsm")).unwrap(), "mine", "{at}");
                assert_eq!(fs::read_dir(&outside).unwrap().count(), 1, "{at}: nothing was written there");
                assert!(data.join(at).join("Maps/mine.rsm").is_file(), "{at}: the link stays");
                assert_eq!(data.join("x/a.u").is_file(), done.is_ok(), "{at}");
                assert!(data.join(".x.importing 2").symlink_metadata().is_err(), "{at}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_drive_that_is_full_at_the_end_of_a_layer_is_noticed() {
        let (pack, data) = (tmp("full-pack"), tmp("full-data"));
        put(&pack, "Sounds/a.uax", "sound");
        let mut l = PlannedLayer::new("x");
        l.add(&pack.join("Sounds/a.uax"), Path::new("Sounds/a.uax"), &mut Vec::new());
        // What is written there meets a full device.
        std::os::unix::fs::symlink("/dev/full", data.join(".x.source.json.writing")).unwrap();
        let mut always = |_: crate::setup::copy::Progress<'_>| true;
        let mut meter = Meter::new(&mut always);
        let e = copy_layer(&l, &data, &mut meter).unwrap_err();
        assert!(meter.full && e.contains("x.source.json"), "{e}");
    }

    #[test]
    fn pack_plans_go_to_ce_base_but_its_profiles_do_not() {
        // The pack ships 409 planning files (custom maps, DLC); the player's own plans and
        // profiles live in the overlay, which wins over a same-named pack plan.
        let (pack, game, data) = (tmp("plan-pack"), game_dir("plan-game"), tmp("plan-data"));
        put(&game, "Save/Plan/Embassy/Mission/Same.pln", "same");
        put(&pack, "Save/Plan/Embassy/Mission/Same.pln", "same");
        put(&pack, "Save/Plan/Custom Map/Mission/New.pln", "new");
        put(&pack, "Save/Profiles/user.ini", "s");
        import_pack(&pack, &game, &data, None).unwrap();
        let base = data.join("mods/ce-base");
        assert!(base.join("Save/Plan/Custom Map/Mission/New.pln").is_file());
        assert!(!base.join("Save/Plan/Embassy").exists(), "an identical vanilla plan is left out");
        assert!(!base.join("Save/Profiles").exists());
    }

    #[test]
    fn the_supply_drop_mod_is_the_overhaul_profile() {
        // blueq's guide installs the pack as "the Overhaul Mod": its SupplyDrop.mod (with ECT
        // built in) is the profile players mean, so it gets that name; its layer keeps the mod's.
        let (pack, game) = (tmp("o-pack"), game_dir("o-game"));
        put(&pack, "Mods/SupplyDrop.mod", "m_szKeyword=SupplyDrop\n");
        put(&pack, "Mods/SupplyDrop/System/a.u", "a");
        let plan = plan_import(&pack, &game, None).unwrap();
        let names: Vec<&str> = plan.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["overhaul"]);
        assert_eq!(plan.profiles[0].layers, ["ce-base", "supplydrop"]);
        assert_eq!(plan.profiles[0].mod_keyword, "SupplyDrop");
    }

    /// The game shows `ModName` of the section that has the mod's keyword.
    #[test]
    fn a_mod_that_we_do_not_know_brings_its_own_name() {
        let (pack, game, data) = (tmp("mn-pack"), game_dir("mn-game"), tmp("mn-data"));
        let wide = |text: &str| -> Vec<u8> {
            let units = text.encode_utf16().flat_map(u16::to_le_bytes);
            [0xff, 0xfe].into_iter().chain(units).collect()
        };
        for name in [
            "RandomOps",
            "Budget",
            "Latin",
            "Plain",
            "Empty",
            "Zombies",
            "Mark",
            "Big",
            "Quote",
            "Turned",
            "Base",
        ] {
            put(
                &pack,
                &format!("Mods/{name}.mod"),
                &format!("m_szKeyword={name}\n"),
            );
            put(&pack, &format!("Mods/{name}/System/a.u"), "a");
        }
        let int = |rel: &str, bytes: &[u8]| {
            put(&pack, rel, "");
            fs::write(pack.join(rel), bytes).unwrap();
        };
        int(
            "Mods/RandomOps/System/A.int",
            b"[RandomOps]\nModName=Not this\n",
        );
        int(
            "Mods/RandomOps/System/R6Mod.INT",
            &wide("[Other]\r\nModName=No\r\n[randomops]\r\nmodname = Random Ops\r\n"),
        );
        int(
            "Mods/Budget/System/Loc.int",
            b"[Budget]\nModInfo=x\nModName=\"Budget Ops\"\n",
        );
        int(
            "Mods/Latin/System/R6Mod.int",
            b"[Latin]\nModName=Op\xe9ration\n",
        );
        int(
            "Mods/Empty/System/R6Mod.int",
            b"[Empty]\nModName= \n[X]\nModName=X\n",
        );
        int(
            "Mods/Zombies/System/R6Mod.int",
            b"[Zombies]\nModName=ZOMBIES!\n",
        );
        int(
            "Mods/Mark/System/R6Mod.int",
            b"\xef\xbb\xbf[Mark]\nModName=With a mark\n",
        );
        let big = "[Big]\r\nModName=Big first\r\n".encode_utf16();
        let big: Vec<u8> = big.flat_map(u16::to_be_bytes).collect();
        int(
            "Mods/Big/System/R6Mod.int",
            &[&[0xfe, 0xff][..], &big].concat(),
        );
        // Windows' own apostrophe, dash and euro sign.
        int(
            "Mods/Quote/System/R6Mod.int",
            b"[Quote]\nModName=Ding\x92s \x96 5 \x80\n",
        );
        int(
            "Mods/Turned/System/R6Mod.int",
            &wide("[Turned]\r\nModName=\u{202e}Turned\u{2028}round\u{200f}\r\n"),
        );
        // In the pack's own file for all of its mods.
        int(
            "System/R6Mod.int",
            b"[Base]\nModName=From the base\n[Budget]\nModName=No\n",
        );
        import_pack(&pack, &game, &data, None).unwrap();
        for (name, want) in [
            ("randomops", "Random Ops"),
            ("budget", "Budget Ops"),
            ("latin", "Op\u{e9}ration"),
            ("plain", "plain"),
            ("empty", "empty"),
            ("zombies", "Zombies"),
            ("mark", "With a mark"),
            ("big", "Big first"),
            ("quote", "Ding\u{2019}s \u{2013} 5 \u{20ac}"),
            ("turned", "Turned round"),
            ("base", "From the base"),
        ] {
            let p = ModProfile::load(&data, name).unwrap();
            assert_eq!(
                p.title.as_deref().unwrap_or(want),
                want,
                "clean in the file"
            );
            assert_eq!(p.shown(), want);
        }
    }

    #[test]
    fn a_26_import_names_its_feature_list() {
        for (tag, hd) in [("f26", true), ("f25", false)] {
            let (pack, game, data) = (tmp(&format!("{tag}-pack")), game_dir(&format!("{tag}-game")), tmp(&format!("{tag}-data")));
            put(&pack, "Mods/SupplyDrop.mod", "m_szKeyword=SupplyDrop\n");
            put(&pack, "Mods/SupplyDrop/System/a.u", "a");
            put(&pack, "Mods/Merc2.mod", "m_szKeyword=Merc2\n");
            if hd {
                put(&pack, "system/R6CEMenuHD.u", "hd");
            }
            import_pack(&pack, &game, &data, None).unwrap();
            let features = |name: &str| ModProfile::load(&data, name).unwrap().features;
            assert_eq!(features("overhaul").as_deref(), hd.then_some("ce-2.6"));
            assert_eq!(features("merc2"), None, "the list is the main mod's");
        }
    }

    #[test]
    fn a_changed_vanilla_dll_is_skipped_and_reported() {
        // The pack's patched R6GameService.dll: whether pack profiles run it is decided with
        // online play (M6), so the import leaves it out and lists it.
        let (pack, game) = (tmp("gs-pack"), game_dir("gs-game"));
        put(&game, "System/R6GameService.dll", "vanilla");
        put(&game, "System/R6GameService.u", "pkg");
        put(&pack, "system/R6GameService.dll", "patched");
        put(&pack, "system/R6GameService.u", "pkg");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert!(rels(layer(&plan, "ce-base")).is_empty());
        assert!(plan.skipped.iter().any(|p| p.ends_with("system/R6GameService.dll")));
        assert_eq!(plan.vanilla_dropped, 1, "the identical .u is counted, not copied");
    }

    #[test]
    fn the_dare_chain_dlls_go_to_ce_base_together() {
        // The proxy changes a vanilla DLL and its two targets have no package: all three are
        // wanted, and only under system/.
        let (pack, game) = (tmp("dare-pack"), game_dir("dare-game"));
        put(&game, "System/SNDDSound3DDLL_ret.dll", "steam");
        put(&pack, "system/SNDDSound3DDLL_ret.dll", "proxy");
        put(&pack, "system/R6MenuSong_DARE.dll", "menu");
        put(&pack, "system/R6DeathCam_DARE.dll", "death");
        put(&pack, "other/R6DeathCam_DARE.dll", "elsewhere");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(
            rels(layer(&plan, "ce-base")),
            [
                "system/R6DeathCam_DARE.dll",
                "system/R6MenuSong_DARE.dll",
                "system/SNDDSound3DDLL_ret.dll"
            ]
        );
        assert!(plan.skipped.iter().any(|p| p.ends_with("other/R6DeathCam_DARE.dll")));
    }

    #[test]
    fn class_defines_is_the_one_intended_override() {
        let (pack, game) = (tmp("c-pack"), game_dir("c-game"));
        put(&game, "System/R6ClassDefines.ini", "v");
        put(&pack, "system/R6ClassDefines.ini", "openrvs");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(rels(layer(&plan, "ce-base")), ["system/R6ClassDefines.ini"]);
    }

    #[test]
    fn proxy_and_asi_files_are_skipped_and_reported() {
        let (pack, game) = (tmp("p-pack"), game_dir("p-game"));
        for f in [
            "system/D3D8.dll",
            "system/DSOAL-aldrv.DLL",
            "system/dinput8.dll",
            "system/x.asi",
            "y.exe",
            "system/z.bak",
            "system/w.log",
            "system/Lone.dll",
        ] {
            put(&pack, f, "x");
        }
        put(&pack, "system/Pair.dll", "d");
        put(&pack, "system/PAIR.u", "u");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(rels(layer(&plan, "ce-base")), ["system/PAIR.u", "system/Pair.dll"]);
        assert_eq!(plan.skipped.len(), 8, "{:?}", plan.skipped);
        for name in ["D3D8.dll", "DSOAL-aldrv.DLL", "x.asi", "Lone.dll", "y.exe"] {
            assert!(plan.skipped.iter().any(|p| p.ends_with(name)), "{name}");
        }
    }

    #[test]
    fn each_enabled_mod_gets_a_layer_and_a_profile() {
        let (pack, game, data) = (tmp("m-pack"), game_dir("m-game"), tmp("m-data"));
        put(&pack, "Mods/X.mod", "[Engine.R6Mod]\n m_szKeyWord = \"X\" \n");
        put(&pack, "Mods/X/System/a.u", "a");
        put(&pack, "Mods/X/System/hook.dll", "mod code");
        put(&pack, "Mods/X2.mod", "m_szKeyword=X\n");
        put(&pack, "Mods/Y.mod.disabled", "m_szKeyword=Y\n");
        put(&pack, "Mods/Y/b.u", "b");
        put(&pack, "Mods/RavenShield.mod", "m_szKeyword=RavenShield\n");
        put(&pack, "Mods/NewOperative/c.u", "c");
        let r = import_pack(&pack, &game, &data, None).unwrap();
        assert_eq!(r.layers, ["ce-base", "x", "x2"]);
        assert_eq!(r.profiles, ["x", "x2"]);
        for l in ["x", "x2"] {
            assert!(data.join("mods").join(l).join("Mods/X/System/a.u").is_file());
            assert!(data.join("mods").join(l).join("Mods/X/System/hook.dll").is_file());
        }
        assert!(data.join("mods/x/Mods/X.mod").is_file());
        assert!(!data.join("mods/x/Mods/X2.mod").exists());
        assert!(!data.join("mods/y").exists());
        let p = ModProfile::load(&data, "x").unwrap();
        assert_eq!(p.mod_keyword, "X");
        assert_eq!(p.layers, ["ce-base", "x"]);
        assert!(!data.join("mods/x/Mods/Y").exists());
        // NewOperative holds custom operatives: new files go to ce-base like any base file.
        assert!(data.join("mods/ce-base/Mods/NewOperative/c.u").is_file());
    }

    /// The pack keeps the folders of mods it ships disabled, and enabled mods read them at run
    /// time (Supply Drops' PMC Command bootstrap reads `Mods/PMCCommand`; the Zombie Extraction
    /// game type loads `Mods/ZombieExpedition/Textures`). The original install has them, so
    /// ce-base does too; the `.mod.disabled` file itself stays out.
    #[test]
    fn folders_no_enabled_mod_claims_go_to_ce_base() {
        let (pack, game, data) = (tmp("u-pack"), game_dir("u-game"), tmp("u-data"));
        put(&pack, "Mods/X.mod", "m_szKeyword=X\n");
        put(&pack, "Mods/X/System/a.u", "a");
        put(&pack, "Mods/Y.mod.disabled", "m_szKeyword=Y\n");
        put(&pack, "Mods/Y/Maps/Bank.ini", "y");
        put(&pack, "Mods/Z/Textures/z.utx", "z");
        import_pack(&pack, &game, &data, None).unwrap();
        assert!(data.join("mods/ce-base/Mods/Y/Maps/Bank.ini").is_file());
        assert!(data.join("mods/ce-base/Mods/Z/Textures/z.utx").is_file());
        assert!(!data.join("mods/ce-base/Mods/Y.mod.disabled").exists());
        assert!(!data.join("mods/x/Mods/Y").exists());
        assert!(!data.join("mods/ce-base/Mods/X").exists(), "a claimed folder stays in its layer");
    }

    #[test]
    fn extra_mod_maps_add_the_named_mods_layers_to_the_profile() {
        let (pack, game) = (tmp("em-pack"), game_dir("em-game"));
        put(&pack, "Mods/X.mod", "m_szKeyword=X\nm_aExtraModMaps=Y\nm_aextramodmaps=W\n");
        put(&pack, "Mods/Y.mod", "m_szKeyword=Y\n");
        put(&pack, "Mods/Y2.mod", "m_szKeyword=Y\n");
        put(&pack, "Mods/W.mod", "m_szKeyword=W\n");
        let plan = plan_import(&pack, &game, None).unwrap();
        let p = plan.profiles.iter().find(|p| p.name == "x").unwrap();
        assert_eq!(p.layers, ["ce-base", "y", "w", "x"]);
        let y = plan.profiles.iter().find(|p| p.name == "y").unwrap();
        assert_eq!(y.layers, ["ce-base", "y"]);
    }

    #[test]
    fn an_extra_mod_map_with_no_matching_mod_is_an_error() {
        let (pack, game) = (tmp("en-pack"), game_dir("en-game"));
        put(&pack, "Mods/X.mod", "m_szKeyword=X\nm_aExtraModMaps=Nope\n");
        let e = plan_import(&pack, &game, None).unwrap_err();
        assert!(e.contains("Nope"), "{e}");
    }

    #[test]
    fn new_operative_files_follow_the_base_rule() {
        let (pack, game) = (tmp("no-pack"), game_dir("no-game"));
        put(&game, "Mods/NewOperative/vanilla.u", "v");
        // Windows has no two folders whose names differ only in case.
        let other = if cfg!(windows) { "NewOperative" } else { "newoperative" };
        put(&pack, &format!("Mods/{other}/Vanilla.u"), "v");
        put(&pack, "Mods/NewOperative/custom.u", "c");
        let plan = plan_import(&pack, &game, None).unwrap();
        // (A disk that ignores case has one folder, spelled as it was made first.)
        let got = rels(layer(&plan, "ce-base"));
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].eq_ignore_ascii_case("Mods/NewOperative/custom.u"), "{got:?}");
        assert_eq!(plan.vanilla_dropped, 1);
    }

    #[test]
    fn empty_keyword_falls_back_to_the_file_stem() {
        let (pack, game) = (tmp("k-pack"), game_dir("k-game"));
        put(&pack, "Mods/Zed.mod", "m_szKeyword=  \n");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(plan.profiles[0].mod_keyword, "Zed");
    }

    #[test]
    fn ect_becomes_its_own_vanilla_profile() {
        let (pack, game, data, ect) = (tmp("e-pack"), game_dir("e-game"), tmp("e-data"), tmp("e-ect"));
        put(&ect, "StandaloneFiles/VanillaVersion/Mods/RavenShield.mod", "m");
        put(&ect, "StandaloneFiles/VanillaVersion/Textures/ECT_Main.utx", "t");
        put(&ect, "readme.txt", "r");
        let r = import_pack(&pack, &game, &data, Some(&ect)).unwrap();
        assert_eq!(r.layers, ["ce-base", "ect"]);
        assert!(data.join("mods/ect/Mods/RavenShield.mod").is_file());
        assert!(data.join("mods/ect/Textures/ECT_Main.utx").is_file());
        assert!(!data.join("mods/ect/readme.txt").exists());
        let p = ModProfile::load(&data, "ect").unwrap();
        assert_eq!((p.mod_keyword.as_str(), p.layers), ("RavenShield", vec!["ect".to_string()]));
    }

    // Windows has no two folders whose names differ only in case.
    #[cfg(not(windows))]
    #[test]
    fn case_only_duplicate_dirs_merge_into_one() {
        let (pack, game) = (tmp("d-pack"), game_dir("d-game"));
        put(&pack, "Textures/a.utx", "1");
        put(&pack, "textures/b.utx", "2");
        put(&pack, "textures/A.utx", "3");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(rels(layer(&plan, "ce-base")), ["Textures/a.utx", "Textures/b.utx"]);
        if pack.join("TEXTURES").exists() {
            // This disk ignores case: the pack has one folder and one `a.utx`, so there is no
            // second file to leave out.
            assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
            return;
        }
        assert_eq!(plan.skipped.len(), 1);
        assert!(plan.skipped[0].ends_with("textures/A.utx"));
    }

    #[test]
    fn extra_paths_and_description_packages_pull_in_other_mod_folders() {
        let (pack, game) = (tmp("x-pack"), game_dir("x-game"));
        put(
            &pack,
            "Mods/Z.mod",
            "m_szKeyword=Z\nm_aExtraPaths=..\\MODS\\SupplyDrop\\guns\\*.utx\nm_aextrapaths=..\\mods\\Other\\System\\*.u\nm_aDescriptionPackage=DescPkg\n",
        );
        put(&pack, "Mods/Z/own.u", "z");
        put(&pack, "Mods/supplydrop/guns/a.utx", "a");
        put(&pack, "Mods/supplydrop/System/b.u", "b");
        put(&pack, "Mods/Other/System/o.u", "o");
        put(&pack, "Mods/Holder/System/DescPkg.u", "d");
        put(&pack, "Mods/Unused/c.u", "c");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(
            rels(layer(&plan, "z")),
            [
                "Mods/Holder/System/DescPkg.u",
                "Mods/Other/System/o.u",
                "Mods/Z.mod",
                "Mods/Z/own.u",
                "Mods/supplydrop/System/b.u",
                "Mods/supplydrop/guns/a.utx",
            ]
        );
        // A folder no mod claims is a base file now (see folders_no_enabled_mod_claims_go_to_ce_base).
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        assert_eq!(rels(layer(&plan, "ce-base")), ["Mods/Unused/c.u"]);
    }

    #[test]
    fn a_failed_copy_leaves_no_layer_and_no_temp_dir() {
        let (pack, game, data) = (tmp("f-pack"), game_dir("f-game"), tmp("f-data"));
        put(&pack, "system/A.u", "a");
        put(&pack, "system/B.u", "b");
        crate::test_fs::unreadable(&pack.join("system/B.u"), || {
            assert!(import_pack(&pack, &game, &data, None).is_err());
        });
        assert_eq!(fs::read_dir(data.join("mods")).unwrap().count(), 0);
    }

    #[test]
    fn a_game_dir_without_core_u_is_rejected() {
        let (pack, game) = (tmp("g-pack"), tmp("g-game"));
        put(&game, "System/Other.u", "x");
        let e = plan_import(&pack, &game, None).unwrap_err();
        assert!(e.contains("Core.u"), "{e}");
    }

    #[test]
    fn a_game_dir_inside_the_pack_is_rejected() {
        let pack = tmp("i-pack");
        let game = pack.join("inner");
        put(&game, "system/Core.u", "x");
        let e = plan_import(&pack, &game, None).unwrap_err();
        assert!(e.contains("inside"), "{e}");
        let e = plan_import(&pack, &pack, None).unwrap_err();
        assert!(e.contains("inside"), "{e}");
    }

    #[test]
    fn ect_clashing_with_a_pack_layer_is_an_error() {
        let (pack, game, ect) = (tmp("n-pack"), game_dir("n-game"), tmp("n-ect"));
        put(&pack, "Mods/Ect.mod", "m_szKeyword=Ect\n");
        put(&ect, "StandaloneFiles/VanillaVersion/Mods/RavenShield.mod", "m");
        let e = plan_import(&pack, &game, Some(&ect)).unwrap_err();
        assert!(e.contains("ect"), "{e}");
    }

    #[test]
    fn a_mod_named_vanilla_is_rejected() {
        let (pack, game) = (tmp("v-pack"), game_dir("v-game"));
        put(&pack, "Mods/Vanilla.mod", "m_szKeyword=V\n");
        assert!(plan_import(&pack, &game, None).unwrap_err().contains("vanilla"));
    }

    #[test]
    fn a_plain_file_named_mods_does_not_panic() {
        let (pack, game) = (tmp("w-pack"), game_dir("w-game"));
        put(&pack, "Mods", "not a dir");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(plan.skipped.len(), 1);
    }

    #[test]
    fn description_packages_are_pulled_only_when_missing() {
        let (pack, game) = (tmp("q-pack"), game_dir("q-game"));
        put(&game, "System/InGame.u", "g");
        put(
            &pack,
            "Mods/Q.mod",
            "m_szKeyword=Q\nm_aExtraPaths=..\\mods\\Ext\\system\\*.u\nm_aDescriptionPackage=InBase\nm_aDescriptionPackage=InGame\nm_aDescriptionPackage=InOwn\nm_aDescriptionPackage=InExtra\nm_aDescriptionPackage=Needed\n",
        );
        put(&pack, "system/inbase.u", "b");
        put(&pack, "Mods/Q/System/InOwn.u", "o");
        put(&pack, "Mods/Ext/system/InExtra.u", "e");
        put(&pack, "Mods/H4/System/InExtra.u", "x");
        put(&pack, "Mods/H1/System/InBase.u", "x");
        put(&pack, "Mods/H2/System/InGame.u", "x");
        put(&pack, "Mods/H3/System/Needed.u", "n");
        let plan = plan_import(&pack, &game, None).unwrap();
        let q = rels(layer(&plan, "q"));
        assert!(q.iter().any(|r| r.starts_with("Mods/H3/")), "{q:?}");
        assert!(q.iter().any(|r| r.starts_with("Mods/Ext/")));
        for no in ["Mods/H1/", "Mods/H2/", "Mods/H4/"] {
            assert!(!q.iter().any(|r| r.starts_with(no)), "{no} pulled: {q:?}");
        }
    }

    #[test]
    fn a_pack_inside_the_game_dir_is_rejected() {
        let game = game_dir("s-game");
        let pack = game.join("pack");
        put(&pack, "system/x.u", "x");
        let e = plan_import(&pack, &game, None).unwrap_err();
        assert!(e.contains("inside"), "{e}");
    }

    fn put_bytes(root: &Path, rel: &str, body: &[u8]) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    /// A small Steam folder of packages, PE files and the game's ini (files whose stock state can
    /// be proven), plus `extra` files; and the stock list made from it before anything is added.
    fn steam_dir_with(tag: &str, extra: &[(&str, &str)]) -> (PathBuf, StockList) {
        use crate::setup::check::tests::{package, pe};
        let d = tmp(tag);
        put_bytes(&d, "System/Core.u", &package(1, 5, 412, 300));
        put_bytes(&d, "System/Engine.u", &package(2, 9, 412, 400));
        put_bytes(&d, "System/Core.dll", &pe(0x1234, 0x5000, 0x400));
        put_bytes(&d, "System/RavenShield.exe", &pe(0x2345, 0x9000, 0x400));
        put(&d, "System/RavenShield.ini", &stock_ini(""));
        put_bytes(&d, "Sounds/Same.uax", &package(3, 2, 277, 200));
        for (p, b) in extra {
            put(&d, p, b);
        }
        let list = StockList::parse(&StockList::generate(&d).unwrap()).unwrap();
        (d, list)
    }

    fn steam_dir(tag: &str) -> (PathBuf, StockList) {
        steam_dir_with(tag, &[])
    }

    /// The game's `RavenShield.ini`: a setting, the stock mod keys, then `extra`.
    fn stock_ini(extra: &str) -> String {
        format!("[Engine.Engine]\r\nResolution=640x480\r\n{}\r\n{extra}", crate::setup::check::STOCK_INI_KEYS)
    }

    const STEAM_FILES: usize = 6;

    #[test]
    fn stock_list_ref_drops_stock_files() {
        let (dir, list) = steam_dir("sl-steam");
        put(&dir, "Mods/X.mod", "m_szKeyword=X\n");
        put(&dir, "Mods/X/System/a.u", "a");
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert!(rels(layer(&plan, "ce-base")).is_empty(), "{:?}", rels(layer(&plan, "ce-base")));
        assert_eq!(rels(layer(&plan, "x")), ["Mods/X.mod", "Mods/X/System/a.u"]);
        assert_eq!(plan.vanilla_dropped, STEAM_FILES);
        assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
        assert!(plan.changed_ini.is_empty());
    }

    #[test]
    fn stock_list_ref_system_packages_are_the_stock_script_packages() {
        let (dir, list) = steam_dir("sp-steam");
        put(&dir, "system/Added.u", "a");
        let mut got = StockListRef { list: &list, folder: &dir }.system_packages();
        got.sort();
        got.dedup();
        assert_eq!(got, ["core", "engine"], "the folder's own are added by the planner from its walk");
    }

    #[test]
    fn in_place_import_makes_one_profile_per_mod() {
        let mods = [
            ("Mods/SupplyDrop.mod", "m_szKeyword=SupplyDrop\n"),
            ("Mods/SupplyDrop/System/a.u", "a"),
            ("Mods/Zombies.mod", "m_szKeyword=Zombies\n"),
            ("Mods/Zombies/System/z.u", "z"),
        ];
        let (dir, list) = steam_dir("ip-steam");
        let data = tmp("ip-data");
        for (p, b) in mods {
            put(&dir, p, b);
        }
        let r = import_with(
            &dir,
            &StockListRef {
                list: &list,
                folder: &dir,
            },
            &data,
            None,
        )
        .unwrap();
        assert_eq!(r.profiles, ["overhaul", "zombies"]);
        assert_eq!(r.vanilla_dropped, STEAM_FILES);
        assert!(!data.join("mods/ce-base/System").exists(), "no stock file is copied");
        assert!(data.join("mods/supplydrop/Mods/SupplyDrop/System/a.u").is_file());
        assert!(data.join("mods/zombies/Mods/Zombies/System/z.u").is_file());
        // The same mods as a separate pack give the same profiles.
        let (pack, game) = (tmp("ip-pack"), game_dir("ip-game"));
        for (p, b) in mods {
            put(&pack, p, b);
        }
        let plan = plan_import(&pack, &game, None).unwrap();
        let names: Vec<&str> = plan.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, r.profiles);
        let sd = ModProfile::load(&data, "overhaul").unwrap();
        assert_eq!(sd.layers, ["ce-base", "supplydrop"]);
    }

    #[test]
    fn in_place_import_never_plans_save() {
        let (dir, list) = steam_dir("sv-steam");
        put(&dir, "Save/Plan/Custom Map/Mission/New.pln", "plan");
        put(&dir, "Save/Profiles/user.ini", "u");
        put(&dir, "ScreenShot/Shot0001.bmp", "s");
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        for l in &plan.layers {
            for r in rels(l) {
                assert!(!r.to_ascii_lowercase().starts_with("save/"), "{} plans {r}", l.name);
            }
        }
    }

    #[test]
    fn in_place_game_ini_with_stock_mod_keys_stays_and_changed_keys_go_to_ce_base() {
        let (dir, list) = steam_dir("ini-steam");
        // The player's own settings: not a mod change.
        put(&dir, "System/RavenShield.ini", &stock_ini("[Engine.Engine]\r\nResolution=1920x1080\r\n"));
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert!(rels(layer(&plan, "ce-base")).is_empty());
        assert!(plan.changed_ini.is_empty());
        // A mod added a package path: a mod change, in ce-base and reported.
        put(&dir, "System/RavenShield.ini", &stock_ini("[Core.System]\r\nPaths=..\\Mods\\X\\System\\*.u\r\n"));
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert_eq!(rels(layer(&plan, "ce-base")), ["System/RavenShield.ini"]);
        assert_eq!(plan.changed_ini.len(), 1);
        assert!(plan.changed_ini[0].ends_with("System/RavenShield.ini"));
    }

    #[test]
    fn in_place_added_proxies_and_asi_are_not_copied() {
        let (dir, list) = steam_dir("px-steam");
        put(&dir, "System/d3d8.dll", "proxy");
        put(&dir, "System/x.asi", "asi");
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert!(rels(layer(&plan, "ce-base")).is_empty());
        assert_eq!(plan.skipped.len(), 2, "{:?}", plan.skipped);
    }

    #[test]
    fn a_stock_list_ref_imports_only_its_own_folder() {
        let (dir, list) = steam_dir("of-steam");
        let other = tmp("of-other");
        let e = plan_import_with(&other, &StockListRef { list: &list, folder: &dir }, None).unwrap_err();
        assert!(e.contains("not the folder"), "{e}");
    }

    #[test]
    fn a_game_folder_ref_drops_same_bytes_and_guards_the_game_folder() {
        let (pack, game) = (tmp("gf-pack"), game_dir("gf-game"));
        put(&game, "Sounds/Same.uax", "same");
        put(&pack, "sounds/same.uax", "same");
        put(&pack, "system/New.u", "n");
        put(&pack, "Mods/X.mod", "m_szKeyword=X\n");
        put(&pack, "Mods/X/System/a.u", "a");
        let a = plan_import(&pack, &game, None).unwrap();
        assert_eq!(a.vanilla_dropped, 1);
        assert_eq!(rels(layer(&a, "ce-base")), ["system/New.u"]);
        // The separate-pack guard holds through the reference.
        let e = plan_import_with(&game, &GameFolderRef::new(&game).unwrap(), None).unwrap_err();
        assert!(e.contains("inside"), "{e}");
    }

    #[test]
    fn a_pack_ini_is_reported_changed_only_when_its_mod_keys_differ() {
        let (pack, game) = (tmp("ck-pack"), game_dir("ck-game"));
        put(&game, "System/RavenShield.ini", &stock_ini(""));
        // Other settings only: copied (it differs) but not a mod change.
        put(&pack, "System/RavenShield.ini", &stock_ini("[Engine.Engine]\r\nResolution=1920x1080\r\n"));
        put(&pack, "System/Sound.ini", "[x]\r\ny=1\r\n");
        let plan = plan_import(&pack, &game, None).unwrap();
        assert!(plan.changed_ini.is_empty(), "{:?}", plan.changed_ini);
        put(&pack, "System/RavenShield.ini", &stock_ini("[Core.System]\r\nPaths=..\\Mods\\X\\System\\*.u\r\n"));
        let plan = plan_import(&pack, &game, None).unwrap();
        assert_eq!(plan.changed_ini.len(), 1, "{:?}", plan.changed_ini);
    }

    #[test]
    fn profile_and_layer_names_match_in_any_case() {
        let (pack, game, data) = (tmp("ci-pack"), game_dir("ci-game"), tmp("ci-data"));
        put(&pack, "Mods/Zombies.mod", "m_szKeyword=Zombies\n");
        put(&pack, "Mods/Zombies/System/z.u", "z");
        let theirs = r#"{"name": "Zombies", "mod_keyword": "Zombies", "layers": ["Zombies"]}"#;
        put(&data, "mod-profiles/Zombies.json", theirs);
        put(&data, "mods/Zombies/mine.txt", "mine");
        let r = import_with(&pack, &GameFolderRef::new(&game).unwrap(), &data, None).unwrap();
        assert_eq!(r.kept_profiles, ["zombies"], "Zombies.json is the planned zombies");
        assert!(r.kept.contains(&"zombies".to_string()), "{:?}", r.kept);
        assert_eq!(fs::read_to_string(data.join("mod-profiles/Zombies.json")).unwrap(), theirs);
        // By the names in the folder: a disk that ignores case finds it under the other name too.
        let names: Vec<_> = fs::read_dir(data.join("mod-profiles")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["Zombies.json"]);
        assert_eq!(fs::read_to_string(data.join("mods/Zombies/mine.txt")).unwrap(), "mine");
    }

    #[test]
    fn a_new_profile_never_replaces_a_file_made_meanwhile() {
        let data = tmp("cn-data");
        let p = ModProfile {
            name: "x".into(),
            mod_keyword: "X".into(),
            layers: vec![],
            hidden_gadgets: vec![],
            features: None,
            made_by_setup: true,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        assert!(p.save_new(&data).unwrap());
        put(&data, "mod-profiles/x.json", "theirs");
        assert!(!p.save_new(&data).unwrap());
        assert_eq!(fs::read_to_string(data.join("mod-profiles/x.json")).unwrap(), "theirs");
    }

    #[test]
    fn an_existing_layer_is_kept_and_reported() {
        let (pack, game, data) = (tmp("k2-pack"), game_dir("k2-game"), tmp("k2-data"));
        put(&pack, "system/New.u", "n");
        put(&data, "mods/ce-base/stale.txt", "old");
        put(&pack, "Mods/X.mod", "m_szKeyword=X\n");
        put(&data, "mod-profiles/x.json", "the player's edit");
        let r = import_with(&pack, &GameFolderRef::new(&game).unwrap(), &data, None).unwrap();
        assert_eq!(r.kept, ["ce-base"]);
        assert!(data.join("mods/ce-base/stale.txt").is_file());
        assert!(!data.join("mods/ce-base/system/New.u").exists());
        assert_eq!(r.kept_profiles, ["x"]);
        assert_eq!(fs::read_to_string(data.join("mod-profiles/x.json")).unwrap(), "the player's edit");
        // A new layer is still copied.
        assert!(data.join("mods/x/Mods/X.mod").is_file());
    }

    #[test]
    fn in_place_stock_paths_that_cannot_be_proven_stock_go_to_ce_base() {
        // Sounds, images, text and language files are listed by size only (or not compared at
        // all): a mod's same-size change cannot be told from stock, so they are copied.
        let (dir, list) = steam_dir_with(
            "np-steam",
            &[("Sounds/High/x.SB0", "aaaa"), ("System/R6Ammo.int", "x=1"), ("maps/Untouched.tga", "t")],
        );
        put(&dir, "Sounds/High/x.SB0", "bbbb");
        put(&dir, "System/R6Ammo.int", "x=2");
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert_eq!(
            rels(layer(&plan, "ce-base")),
            ["Sounds/High/x.SB0", "System/R6Ammo.int", "maps/Untouched.tga"]
        );
        assert_eq!(plan.vanilla_dropped, STEAM_FILES);
    }

    #[test]
    fn in_place_a_changed_package_header_goes_to_ce_base() {
        use crate::setup::check::tests::package;
        let (dir, list) = steam_dir("ph-steam");
        put_bytes(&dir, "System/Engine.u", &package(9, 9, 412, 400));
        let plan = plan_import_with(&dir, &StockListRef { list: &list, folder: &dir }, None).unwrap();
        assert_eq!(rels(layer(&plan, "ce-base")), ["System/Engine.u"]);
        assert_eq!(plan.vanilla_dropped, STEAM_FILES - 1);
    }

    /// A stock Steam folder imported in place: packages and PE files are proven stock and left
    /// out; only stock paths that cannot be proven (kind `Other`, language files) are planned,
    /// all into ce-base, and no profile.
    #[test]
    #[ignore = "needs the real game folder"]
    fn real_stock_folder_in_place_plans_only_unprovable_files() {
        if std::env::var_os("RS3_SKIP_GAME_TESTS").is_some_and(|v| v == "1") {
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| root.join("game"), PathBuf::from);
        if !game.is_dir() {
            eprintln!("real_stock_folder_in_place_plans_only_unprovable_files: no game folder, skipped");
            return;
        }
        let list = StockList::load_builtin();
        let plan = plan_import_with(&game, &StockListRef { list: &list, folder: &game }, None).unwrap();
        let base = layer(&plan, "ce-base");
        let bytes: u64 = base.files.iter().map(|f| fs::metadata(&f.src).map(|m| m.len()).unwrap_or(0)).sum();
        println!(
            "dropped {}, skipped {}, planned {} files, {} MB",
            plan.vanilla_dropped,
            plan.skipped.len(),
            base.files.len(),
            bytes / (1024 * 1024)
        );
        assert_eq!(plan.layers.len(), 1);
        assert!(plan.profiles.is_empty());
        for f in &base.files {
            let e = list.get(&f.rel.to_string_lossy()).unwrap_or_else(|| panic!("{:?} is not stock", f.rel));
            assert!(
                e.localised || e.kind == crate::setup::stocklist::Kind::Other,
                "{:?} is a package or PE file and should be proven stock",
                f.rel
            );
        }
        for p in &plan.skipped {
            println!("skipped {}", p.display());
        }
    }

    /// Reads names and `.mod` text only; copies nothing.
    #[test]
    #[ignore = "needs the real game, pack and ECT folders"]
    fn real_pack_plan() {
        if std::env::var_os("RS3_SKIP_GAME_TESTS").is_some_and(|v| v == "1") {
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let env = |k: &str, d: &str| {
            std::env::var_os(k).map_or_else(|| root.join(d), PathBuf::from)
        };
        let game = env("RS3_GAME_DIR", "game");
        let pack = env("RS3_PACK_DIR", "mods/community-edition/Rainbow Six 3 Community Edition");
        let ect = env("RS3_ECT_DIR", "mods/ect-2.074");
        if !game.is_dir() || !pack.is_dir() || !ect.is_dir() {
            eprintln!("real_pack_plan: paths missing, skipped");
            return;
        }
        let plan = plan_import(&pack, &game, Some(&ect)).unwrap();
        for l in &plan.layers {
            println!("layer {:14} {} files", l.name, l.files.len());
        }
        println!("profiles: {:?}", plan.profiles.iter().map(|p| (&p.name, &p.mod_keyword)).collect::<Vec<_>>());
        println!("skipped: {}", plan.skipped.len());
        let names: Vec<&str> = plan.layers.iter().map(|l| l.name.as_str()).collect();
        for want in ["ce-base", "supplydrop", "athenasword", "ironwrath", "zombies", "merc2", "modu", "ect"] {
            assert!(names.contains(&want), "missing layer {want}: {names:?}");
        }
        assert!(!names.iter().any(|n| n.contains("disabled")), "{names:?}");
        let base = rels(layer(&plan, "ce-base"));
        for want in [
            "system/R6ClassDefines.ini",
            "system/OpenRVS.u",
            "system/R6IntelTask.dll",
            "system/SNDDSound3DDLL_ret.dll",
            "system/R6MenuSong_DARE.dll",
            "system/R6DeathCam_DARE.dll",
        ] {
            assert!(
                base.iter().any(|r| r.eq_ignore_ascii_case(want)),
                "ce-base lacks {want}"
            );
        }
        let sd = plan.profiles.iter().find(|p| p.name == "overhaul").unwrap();
        assert_eq!(sd.layers, ["ce-base", "ironwrath", "athenasword", "supplydrop"]);
        // The pack's own versions of vanilla files (HD textures, weapon sounds and scripts).
        for want in ["textures/R61stWeapons_T.utx", "system/R6Weapons.u", "sounds/high/Assault_AK47.SB0"] {
            assert!(base.iter().any(|r| r.eq_ignore_ascii_case(want)), "ce-base lacks {want}");
        }
        assert!(base.iter().any(|r| r.starts_with("Mods/NewOperative/")), "no NewOperative in ce-base");
        for (layer_name, no) in [("athenasword", "Mods/Merc2/"), ("ironwrath2", "Mods/AthenaSword/")] {
            assert!(
                !rels(layer(&plan, layer_name)).iter().any(|r| r.starts_with(no)),
                "{layer_name} pulled {no}"
            );
        }
        for (layer_name, want) in [("zombies", "Mods/SupplyDrop/guns/"), ("supplydrop", "Mods/RandomOps/System/")] {
            assert!(
                rels(layer(&plan, layer_name))
                    .iter()
                    .any(|r| r.to_ascii_lowercase().starts_with(&want.to_ascii_lowercase())),
                "{layer_name} lacks {want}"
            );
        }
        println!("vanilla overrides dropped: {}", plan.vanilla_dropped);
        for l in &plan.layers {
            for f in &l.files {
                let stem = lower_stem(&f.rel);
                assert!(
                    !(lower_ext(&f.rel) == "dll" && PROXY_DLLS.contains(&stem.as_str())),
                    "proxy dll in plan: {:?}",
                    f.rel
                );
            }
        }
    }
}
