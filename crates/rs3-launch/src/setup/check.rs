//! Checks that a folder is the Steam 1.60 build 412 game, and sorts its files against the stock
//! list: stock, changed (a stock path with other contents), added (not in the list) or the
//! player's own (files the original game writes while playing).
//!
//! The version check cannot rest on the packages' saved build alone: most stock asset packages
//! carry an older build (see `docs/re/stock-install-facts.md`). It asks for the 21 script packages
//! of `system/` saved by build 412, `Core.dll` with build 412's header numbers, and `Core.u` with
//! the stock size and GUID.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use x86_jit::pe_id::{build_412, pe_identity_of_file};

use super::stocklist::{is_language_variant, is_player_written_path, Kind, StockEntry, StockList};

/// The build whose script packages Open-R63 runs.
const BUILD: u32 = 412;

/// The packages whose stock size and GUID identify 1.60, next to `Core.dll`.
const IDENTITY_PACKAGES: &[&str] = &["system/Core.u"];

/// The mod-relevant keys of the stock `system/RavenShield.ini`, in ini form.
pub const STOCK_INI_KEYS: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/stock-1.60-ini-keys.txt"));

/// The ini keys that say which packages and mods the game loads.
const MOD_KEYS: &[&str] = &["paths", "editpackages", "serverpackages", "currentmod"];

/// How many bytes of a file are read for its header numbers.
const HEAD: u64 = 0x2000;

/// Why a folder cannot be used as the game.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CheckError {
    /// No `System/Core.u`: not a Rainbow Six 3 install.
    NotAGameFolder,
    /// A Rainbow Six 3 install, but not 1.60 build 412; `found` says what was seen.
    WrongVersion { found: String },
    /// Stock files (not language files) that are not in the folder.
    Missing(Vec<String>),
    /// The folder (or a folder inside it) cannot be read; the reason.
    Unreadable(String),
}

/// What one file of the folder is, compared with the stock list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileState {
    Stock,
    /// A stock path whose size or header numbers differ.
    Changed,
    /// Not in the stock list.
    Added,
    /// Written by the original game while playing: the player's, not a mod's.
    Player,
}

/// The files of a game folder that are not stock, by kind. Paths are relative to the folder,
/// with forward slashes, in the case they have on disk, sorted.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FolderReport {
    pub changed: Vec<String>,
    pub added: Vec<String>,
    pub player: Vec<String>,
    /// The names of the added `Mods/*.mod` files, without the extension.
    pub mods: Vec<String>,
    /// Added native code Open-R63 does not use: every added `.dll`, every `.asi`, and the files
    /// beside them that share their name (an ASI plugin's or loader's `.ini`). Setup hides them;
    /// they are also in `added`.
    pub unused_natives: Vec<String>,
    /// Game ini files that could not be read, so their mod keys are unknown: counted as changed.
    pub unreadable: Vec<String>,
}

impl FolderReport {
    /// Nothing changed or added: the folder is stock (the player's own files aside).
    pub fn is_clean(&self) -> bool {
        self.changed.is_empty() && self.added.is_empty()
    }

    /// A stock file has other contents.
    pub fn has_changed_stock(&self) -> bool {
        !self.changed.is_empty()
    }
}

/// One file found in the folder.
struct Found {
    rel: String,
    full: PathBuf,
    size: u64,
}

/// Every regular file under `folder`. A link to a file counts as that file; links to folders
/// are not followed (a link loop cannot hang the walk). A file that vanishes during the walk is
/// left out.
fn walk(folder: &Path) -> Result<Vec<Found>, String> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut out = Vec::new();
    let mut todo = vec![(folder.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = todo.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if gone(&e) && !prefix.is_empty() => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        for item in rd {
            let item = item.map_err(|e| format!("{}: {e}", dir.display()))?;
            let full = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let meta = match std::fs::symlink_metadata(&full) {
                Ok(m) => m,
                Err(e) if gone(&e) => continue,
                Err(e) => return Err(format!("{rel}: {e}")),
            };
            if meta.is_dir() {
                todo.push((full, rel));
            } else if meta.is_file() {
                out.push(Found { rel, full, size: meta.len() });
            } else if meta.file_type().is_symlink()
                && let Ok(target) = std::fs::metadata(&full)
                && target.is_file()
            {
                out.push(Found { rel, full, size: target.len() });
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

fn lower(rel: &str) -> String {
    rel.replace('\\', "/").to_ascii_lowercase()
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
    Some(head)
}

/// The header numbers of a package that setup compares.
#[derive(Debug, PartialEq, Eq)]
struct PackageHead {
    guid: [u8; 16],
    generations: u32,
    exports: u32,
    saved_build: Option<u32>,
}

/// The header numbers of a package from the first bytes of the file (the package reader's
/// head-only parse, so the layout is read in one place).
fn package_head(head: &[u8]) -> Option<PackageHead> {
    let s = ue_package::PackageSummary::parse_head(head).ok()?;
    Some(PackageHead {
        guid: s.guid,
        generations: s.generations.len() as u32,
        exports: s.export_count,
        saved_build: s.saved_build,
    })
}

/// The script packages of `system/` in the stock list (21 in 1.60).
fn script_packages(stock: &StockList) -> impl Iterator<Item = &StockEntry> {
    stock.iter().filter(|e| {
        let k = lower(&e.path);
        e.kind == Kind::Package
            && k.strip_prefix("system/").is_some_and(|n| !n.contains('/') && n.ends_with(".u"))
    })
}

/// Whether a stock file is only there to install, update or edit the game. The Steam copy has them;
/// the same game from a disc or another shop may not, and nothing that Open-R63 runs reads them.
fn not_for_play(rel: &str) -> bool {
    let k = lower(rel);
    !k.contains('/')
        || ["directx/", "support/", "system/editorres/"].iter().any(|d| k.starts_with(d))
        || ["edsplash.bmp", "defunrealed.ini", "setup.exe", "unrealed.exe", "upgradelauncher.exe", "copyscript.bat", "rvs_noloop.bat"]
            .iter()
            .any(|n| k.strip_prefix("system/") == Some(n))
}

/// Checks that `folder` is the 1.60 build 412 game with every stock file that playing needs. Language
/// files (another language ships other ones), the ini files the game rewrites (it writes them again
/// when they are missing) and what [`not_for_play`] names are not required.
pub fn check_game(folder: &Path, stock: &StockList) -> Result<(), CheckError> {
    if !folder.is_dir() {
        return Err(CheckError::NotAGameFolder);
    }
    let files = walk(folder).map_err(CheckError::Unreadable)?;
    let on_disk: HashMap<String, &Found> = files.iter().map(|f| (lower(&f.rel), f)).collect();
    let find = |rel: &str| on_disk.get(&lower(rel)).copied();

    let Some(core_u) = find("system/Core.u") else {
        return Err(CheckError::NotAGameFolder);
    };
    let wrong = |found: String| Err(CheckError::WrongVersion { found });

    // Core.u first: it says the most about which game this is.
    match read_head(&core_u.full).as_deref().and_then(package_head) {
        None => return wrong("System/Core.u is not an Unreal package".into()),
        Some(h) if h.saved_build != Some(BUILD) => return wrong(build_words("Core.u", h.saved_build)),
        Some(_) => {}
    }

    if let Some(dll) = find("system/Core.dll") {
        let want = build_412("Core.dll").expect("build 412 table has Core.dll");
        match read_head(&dll.full).as_deref().and_then(pe_identity_of_file) {
            None => return wrong("System/Core.dll is not a Windows DLL".into()),
            Some(have)
                if have.time_date_stamp != want.time_date_stamp
                    || have.size_of_image != want.size_of_image =>
            {
                return wrong(format!(
                    "Core.dll from another build (dated {}, image size {})",
                    have.time_date_stamp, have.size_of_image
                ));
            }
            Some(_) => {}
        }
    }

    for rel in IDENTITY_PACKAGES {
        let (Some(entry), Some(file)) = (stock.get(rel), find(rel)) else { continue };
        let head = read_head(&file.full).as_deref().and_then(package_head);
        if file.size != entry.size || head.map(|h| h.guid) != entry.guid {
            let name = rel.rsplit('/').next().unwrap_or(rel);
            return wrong(format!("{name} differs from 1.60 ({} bytes)", file.size));
        }
    }

    for entry in script_packages(stock) {
        let Some(file) = find(&entry.path) else { continue };
        let build = read_head(&file.full).as_deref().and_then(package_head).and_then(|h| h.saved_build);
        if build != Some(BUILD) {
            let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
            return wrong(build_words(name, build));
        }
    }

    let missing: Vec<String> = stock
        .iter()
        .filter(|e| !e.localised && !e.player_written && !not_for_play(&e.path) && find(&e.path).is_none())
        .map(|e| e.path.clone())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(CheckError::Missing(missing))
    }
}

fn build_words(name: &str, build: Option<u32>) -> String {
    match build {
        Some(b) => format!("{name} of build {b}"),
        None => format!("{name} with no build number"),
    }
}

/// The mod-relevant entries of an ini text: `(section, key, value)`, lowercased and trimmed.
/// `CurrentMod=RavenShield` (the stock game) is left out.
fn mod_entries(ini: &str) -> BTreeSet<(String, String, String)> {
    let mut section = String::new();
    let mut out = BTreeSet::new();
    for line in ini.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim().to_ascii_lowercase();
        if !MOD_KEYS.contains(&k.as_str()) {
            continue;
        }
        let v = v.trim().replace('/', "\\").to_ascii_lowercase();
        if k == "currentmod" && v == "ravenshield" {
            continue;
        }
        out.insert((section.clone(), k, v));
    }
    out
}

/// Whether `ini` loads other packages or another mod than `stock_ini`: its `Paths`,
/// `EditPackages`, `ServerPackages` or `CurrentMod` values differ (case and order aside;
/// `CurrentMod=RavenShield` is the stock game).
pub fn ini_mod_keys_differ(stock_ini: &str, ini: &str) -> bool {
    mod_entries(stock_ini) != mod_entries(ini)
}

/// An ini file's text: UTF-16 with a byte order mark, else bytes as text.
pub(crate) fn ini_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// A file the game writes while playing: the player's, unless it is an ini whose mod keys differ
/// from stock (or that cannot be read). Only `system/RavenShield.ini` has stock mod keys; any
/// other ini has none.
fn player_or_changed(f: &Found) -> FileState {
    let k = lower(&f.rel);
    if !k.ends_with(".ini") {
        return FileState::Player;
    }
    let stock_ini = if k == "system/ravenshield.ini" { STOCK_INI_KEYS } else { "" };
    match std::fs::read(&f.full) {
        Ok(bytes) if !ini_mod_keys_differ(stock_ini, &ini_text(&bytes)) => FileState::Player,
        _ => FileState::Changed,
    }
}

/// A log the original game writes: `system/<name>.log` (where it was measured).
fn is_game_log(rel: &str) -> bool {
    lower(rel).strip_prefix("system/").is_some_and(|n| n.ends_with(".log") && !n.contains('/'))
}

/// The server settings file `system/RavenShield.ini` names (`CurrentServerFile`), relative to
/// the folder and lowercased: the game writes it as `Server.ini` is written.
fn current_server_file(files: &[Found]) -> Option<String> {
    let ini = files.iter().find(|f| lower(&f.rel) == "system/ravenshield.ini")?;
    let text = ini_text(&std::fs::read(&ini.full).ok()?);
    let v = text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case("currentserverfile").then(|| v.trim().to_string())
    })?;
    let name = v.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    (!name.is_empty() && !name.contains("..")).then(|| format!("system/{name}"))
}

/// A program of the game that Open-R63 never runs or reads: all but `UCC.exe`, whose code starts
/// the engine. Players often have another `RavenShield.exe`, and on Linux Steam's Verify puts its
/// own beside one whose name has other capitals, so asking for the stock one could go on for ever.
fn never_run(rel: &str) -> bool {
    let rel = lower(rel);
    rel.ends_with(".exe") && rel != "system/ucc.exe"
}

/// The state of one stock-listed file.
fn listed_state(f: &Found, e: &StockEntry) -> FileState {
    if e.player_written {
        return player_or_changed(f);
    }
    if e.localised {
        // Another language ships other text, voices and videos at these paths.
        return FileState::Stock;
    }
    if never_run(&e.path) {
        return FileState::Stock;
    }
    if f.size != e.size {
        return FileState::Changed;
    }
    let same = match e.kind {
        Kind::Other => true,
        Kind::Package => read_head(&f.full).as_deref().and_then(package_head).is_some_and(|h| {
            Some(h.guid) == e.guid && Some(h.generations) == e.generations && Some(h.exports) == e.exports
        }),
        Kind::Pe => match (read_head(&f.full).as_deref().and_then(pe_identity_of_file), e.pe) {
            (Some(have), Some(want)) => {
                have.time_date_stamp == want.time_date_stamp && have.size_of_image == want.size_of_image
            }
            _ => false,
        },
    };
    if same {
        FileState::Stock
    } else {
        FileState::Changed
    }
}

/// The state of `f` against the stock list. `server_file` is the server settings file the game
/// ini names, which the game writes too.
fn state_of(f: &Found, stock: &StockList, server_file: Option<&str>) -> FileState {
    match stock.get(&f.rel) {
        Some(e) => listed_state(f, e),
        // The game's logs (the stock list never lists one).
        None if is_player_written_path(&f.rel) || is_game_log(&f.rel) => player_or_changed(f),
        None if server_file == Some(lower(&f.rel).as_str()) => player_or_changed(f),
        // Another language's files at their own paths: like the stock language files.
        None if is_language_variant(&f.rel) => FileState::Stock,
        None => FileState::Added,
    }
}

/// The path of `k` without its extension (`system/d3d8.dll` gives `system/d3d8`).
pub(crate) fn stem_of(k: &str) -> &str {
    split_ext(k).0
}

/// Settings files that known loaders of native code read from beside them, for a native file
/// `k` (lowercase, `/`): OpenAL Soft's `alsoft.ini` beside a DirectSound or OpenAL DLL.
pub(crate) fn loader_companions(k: &str) -> Vec<String> {
    let dir = k.rfind('/').map_or("", |i| &k[..=i]);
    let name = &k[dir.len()..];
    match name {
        "dsound.dll" | "dsoal-aldrv.dll" | "openal32.dll" => vec![format!("{dir}alsoft.ini")],
        _ => Vec::new(),
    }
}

/// Whether a file of `folder` is proven stock or is the player's own: a package or PE file at a
/// stock path whose size and header numbers match, or a file the game writes while playing (an
/// ini only with stock mod keys). A stock path of kind `Other` (size alone) or one that depends on
/// the language is never proven: a mod can change it and keep the size. Stricter than
/// [`classify`], which counts those as stock.
pub(crate) fn proven_stock_or_player(folder: &Path, rel: &str, stock: &StockList) -> bool {
    let full = folder.join(rel);
    let Ok(m) = std::fs::metadata(&full) else { return false };
    if !m.is_file() {
        return false;
    }
    let f = Found { rel: rel.replace('\\', "/"), full, size: m.len() };
    match stock.get(&f.rel) {
        Some(e) if e.player_written => player_or_changed(&f) == FileState::Player,
        Some(e) if e.localised || e.kind == Kind::Other => false,
        Some(_) => state_of(&f, stock, None) == FileState::Stock,
        None => state_of(&f, stock, None) == FileState::Player,
    }
}

/// The extension (lowercase) and the path without it.
fn split_ext(k: &str) -> (&str, &str) {
    let name_at = k.rfind('/').map_or(0, |i| i + 1);
    match k[name_at..].rfind('.') {
        Some(dot) => (&k[..name_at + dot], &k[name_at + dot + 1..]),
        None => (k, ""),
    }
}

/// Sorts every file of `folder` against the stock list (read only).
pub fn classify(folder: &Path, stock: &StockList) -> Result<FolderReport, String> {
    let files = walk(folder)?;
    let server_file = current_server_file(&files);
    let mut report = FolderReport::default();
    for f in &files {
        match state_of(f, stock, server_file.as_deref()) {
            FileState::Stock => {}
            FileState::Changed => {
                if lower(&f.rel).ends_with(".ini") && std::fs::read(&f.full).is_err() {
                    report.unreadable.push(f.rel.clone());
                }
                report.changed.push(f.rel.clone());
            }
            FileState::Player => report.player.push(f.rel.clone()),
            FileState::Added => report.added.push(f.rel.clone()),
        }
    }

    // Native code: added DLLs and every ASI plugin, with the files named like them beside them
    // and the settings their loaders read. Another language's files are never among them.
    let native_files: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let k = lower(&f.rel);
            let ext = split_ext(&k).1;
            let added = stock.get(&f.rel).is_none() && !is_language_variant(&f.rel);
            ((ext == "dll" && added) || ext == "asi").then_some(k)
        })
        .collect();
    let natives: BTreeSet<&str> = native_files.iter().map(|k| stem_of(k)).collect();
    let companions: BTreeSet<String> = native_files.iter().flat_map(|k| loader_companions(k)).collect();
    report.unused_natives = files
        .iter()
        .filter(|f| {
            let k = lower(&f.rel);
            let (stem, ext) = split_ext(&k);
            let added = stock.get(&f.rel).is_none() && !is_language_variant(&f.rel);
            (natives.contains(stem) || companions.contains(&k)) && (ext == "asi" || added)
        })
        .map(|f| f.rel.clone())
        .collect();

    report.mods = report
        .added
        .iter()
        .filter_map(|rel| {
            let (dir, name) = rel.split_once('/')?;
            let (stem, ext) = name.rsplit_once('.')?;
            (dir.eq_ignore_ascii_case("mods") && ext.eq_ignore_ascii_case("mod") && !stem.contains('/'))
                .then(|| stem.to_string())
        })
        .collect();
    Ok(report)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// A package header that `PackageSummary::parse` accepts: version 118, licensee 14, `exports`
    /// exports, one generation, GUID `guid`, saved build `build`, padded to `len` bytes.
    pub(crate) fn package(guid: u8, exports: u32, build: u32, len: usize) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0x9E2A_83C1u32.to_le_bytes());
        b.extend_from_slice(&118u16.to_le_bytes());
        b.extend_from_slice(&14u16.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        for v in [2u32, 100, exports, 100, 0, 100] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend([guid; 16]);
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&exports.to_le_bytes());
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&build.to_le_bytes());
        b.resize(len, 0);
        b
    }

    /// The first bytes of a PE32 file with this `TimeDateStamp` and `SizeOfImage`.
    pub(crate) fn pe(stamp: u32, size: u32, len: usize) -> Vec<u8> {
        let mut b = vec![0u8; len.max(0x200)];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x88..0x8c].copy_from_slice(&stamp.to_le_bytes());
        b[0x98..0x9a].copy_from_slice(&0x10bu16.to_le_bytes());
        b[0x98 + 56..0x98 + 60].copy_from_slice(&size.to_le_bytes());
        b
    }

    fn core_dll() -> Vec<u8> {
        let id = build_412("Core.dll").unwrap();
        pe(id.time_date_stamp, id.size_of_image, 0x400)
    }

    /// A stock `RavenShield.ini`: a setting, then the stock mod keys.
    fn stock_ini() -> String {
        format!("[Engine.Engine]\r\nResolution=640x480\r\n{STOCK_INI_KEYS}")
    }

    /// A small stock install: its files (path, bytes) and the stock list made from them.
    fn stock_files() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("System/Core.u", package(1, 5, 412, 300)),
            ("System/Engine.u", package(2, 9, 412, 400)),
            ("System/Core.dll", core_dll()),
            ("System/Core.int", b"[Public]\r\n".to_vec()),
            ("System/Default.ini", b"[Engine.Engine]\r\n".to_vec()),
            ("System/RavenShield.ini", stock_ini().into_bytes()),
            ("Maps/Peaks.rsm", package(3, 7, 277, 500)),
            ("Mods/RavenShield.mod", b"[Engine.R6Mod]\r\n".to_vec()),
            ("Sounds/int/Voices_A.SB0", vec![1; 40]),
        ]
    }

    fn stock_list() -> StockList {
        let dir = tempfile::tempdir().unwrap();
        for (p, b) in stock_files() {
            write(dir.path(), p, &b);
        }
        StockList::parse(&StockList::generate(dir.path()).unwrap()).unwrap()
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    fn stock_tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (p, b) in stock_files() {
            write(dir.path(), p, &b);
        }
        dir
    }

    #[test]
    fn stock_tree_checks_and_is_clean() {
        let stock = stock_list();
        assert_eq!(stock.get("system/raVenshield.ini").map(|e| e.player_written), Some(true));
        let dir = stock_tree();
        assert_eq!(check_game(dir.path(), &stock), Ok(()));
        let r = classify(dir.path(), &stock).unwrap();
        assert!(r.is_clean(), "{r:?}");
        // The game rewrites RavenShield.ini, so it is always the player's file.
        assert_eq!(r, FolderReport { player: vec!["System/RavenShield.ini".into()], ..Default::default() });
    }

    #[test]
    fn clean_played_install_is_clean() {
        let stock = stock_list();
        let dir = stock_tree();
        let root = dir.path();
        let played = stock_ini().replace("640x480", "1920x1080") + "[FirstRun]\r\nFirstRun=1\r\n";
        write(root, "System/RavenShield.ini", played.as_bytes());
        write(root, "System/RavenShield.log", b"Log: hello\r\n");
        write(root, "System/Sound.ini", b"[Sound]\r\nVolume=1\r\n");
        write(root, "System/WindowsPos.ini", b"[Pos]\r\nX=1\r\n");
        write(root, "System/Shot0001.bmp", b"BM");
        write(root, "ScreenShot/Peaks_1.bmp", b"BM");
        write(root, "Save/Profiles/user.ini", b"[Engine.Input]\r\nF=Fire\r\n");
        write(root, "Save/Plan/Backup/Backup.pln", b"plan");
        // Another language's text at a localised path, and a missing localised file.
        write(root, "System/Core.int", b"[Public]\r\nlonger text\r\n");
        fs::remove_file(root.join("Sounds/int/Voices_A.SB0")).unwrap();

        assert_eq!(check_game(root, &stock), Ok(()));
        let r = classify(root, &stock).unwrap();
        assert!(r.is_clean(), "{r:?}");
        assert!(!r.has_changed_stock());
        assert_eq!(
            r.player,
            [
                "Save/Plan/Backup/Backup.pln",
                "Save/Profiles/user.ini",
                "ScreenShot/Peaks_1.bmp",
                "System/RavenShield.ini",
                "System/RavenShield.log",
                "System/Shot0001.bmp",
                "System/Sound.ini",
                "System/WindowsPos.ini",
            ]
        );
    }

    #[test]
    fn mod_paths_in_ini_make_it_changed() {
        let stock = stock_list();
        let dir = stock_tree();
        let ini = format!("{}[Editor.EditorEngine]\r\nEditPackages=SupplyDrop\r\n", stock_ini());
        write(dir.path(), "System/RavenShield.ini", ini.as_bytes());
        // An ini the stock install does not ship, naming mod packages.
        write(dir.path(), "System/Server.ini", b"[Engine.GameEngine]\r\nServerPackages=Zombies\r\n");
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(r.changed, ["System/RavenShield.ini", "System/Server.ini"]);
        assert!(r.player.is_empty(), "{r:?}");
        assert!(!r.is_clean());
    }

    #[test]
    fn ini_mod_keys_compare_without_case_order_or_other_keys() {
        let stock = "[Core.System]\nPaths=..\\System\\*.u\nPaths=..\\Maps\\*.rsm\nCurrentMod=RavenShield\n";
        let same = "[core.system]\r\nPATHS = ..\\maps\\*.RSM\r\nSuppress=DevLoad\r\npaths=..\\System\\*.u\r\n";
        assert!(!ini_mod_keys_differ(stock, same));
        assert!(ini_mod_keys_differ(stock, "[Core.System]\nPaths=..\\System\\*.u\n"), "a path removed");
        assert!(ini_mod_keys_differ(stock, &format!("{stock}CurrentMod=AthenaSword\n")));
        assert!(!ini_mod_keys_differ("", "[X]\nCurrentMod=RavenShield\nVolume=3\n"));
        assert!(ini_mod_keys_differ("", "[Core.System]\nPaths=..\\Mods\\Zombies\\*.u\n"));
        // The committed stock keys parse and include the stock game's packages.
        let keys = mod_entries(STOCK_INI_KEYS);
        assert!(keys.contains(&("core.system".into(), "paths".into(), "..\\system\\*.u".into())));
        assert!(keys.iter().any(|(s, k, v)| s == "editor.editorengine" && k == "editpackages" && v == "r6game"));
        assert!(!ini_mod_keys_differ(STOCK_INI_KEYS, STOCK_INI_KEYS));
        // UTF-16 ini text is read too.
        let wide: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain("[Core.System]\r\nPaths=..\\Mods\\Z\\*.u\r\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert!(ini_mod_keys_differ("", &ini_text(&wide)));
    }

    #[test]
    fn added_mod_file_is_added() {
        let stock = stock_list();
        let dir = stock_tree();
        write(dir.path(), "Mods/Zombies.mod", b"[Engine.R6Mod]\r\n");
        write(dir.path(), "Mods/Zombies/System/Zombies.u", &package(9, 3, 412, 100));
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(r.added, ["Mods/Zombies.mod", "Mods/Zombies/System/Zombies.u"]);
        assert_eq!(r.mods, ["Zombies"]);
        assert!(r.changed.is_empty() && !r.has_changed_stock() && !r.is_clean());
        assert!(r.unused_natives.is_empty());
    }

    #[test]
    fn added_native_code_is_unused() {
        let stock = stock_list();
        let dir = stock_tree();
        for p in ["System/d3d8.dll", "System/winmm.dll", "Mods/X/System/R6HitMarker.dll"] {
            write(dir.path(), p, &pe(1, 0x1000, 0x200));
        }
        write(dir.path(), "System/plugins/Fix.asi", &pe(1, 0x1000, 0x200));
        write(dir.path(), "System/plugins/Fix.ini", b"[Main]\r\n");
        write(dir.path(), "System/Other.ini", b"[Main]\r\n");
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(
            r.unused_natives,
            [
                "Mods/X/System/R6HitMarker.dll",
                "System/d3d8.dll",
                "System/plugins/Fix.asi",
                "System/plugins/Fix.ini",
                "System/winmm.dll",
            ]
        );
        assert!(r.added.contains(&"System/Other.ini".to_string()));
        assert!(r.unused_natives.iter().all(|p| r.added.contains(p)));
    }

    #[test]
    fn replaced_package_is_changed_stock() {
        let stock = stock_list();
        let dir = stock_tree();
        write(dir.path(), "Maps/Peaks.rsm", &package(0x77, 7, 277, 500));
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(r.changed, ["Maps/Peaks.rsm"]);
        assert!(r.has_changed_stock());

        // A PE with another stamp, and an other file with another size.
        write(dir.path(), "Maps/Peaks.rsm", &package(3, 7, 277, 500));
        let mut dll = core_dll();
        dll[0x88] ^= 1;
        write(dir.path(), "System/Core.dll", &dll);
        write(dir.path(), "Mods/RavenShield.mod", b"[Engine.R6Mod]\r\nx=1\r\n");
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(r.changed, ["Mods/RavenShield.mod", "System/Core.dll"]);
        assert!(r.mods.is_empty());
    }

    /// Another `RavenShield.exe` is no reason to wait for Steam's Verify, also when Verify put the
    /// stock one beside it. The engine starts from `UCC.exe`, so that one counts.
    #[test]
    fn a_replaced_program_that_never_runs_is_not_changed_stock() {
        let dir = stock_tree();
        write(dir.path(), "system/RavenShield.exe", &pe(1, 0x9000, 0x600));
        write(dir.path(), "system/UCC.exe", &pe(2, 0x9000, 0x600));
        let stock = StockList::parse(&StockList::generate(dir.path()).unwrap()).unwrap();
        write(dir.path(), "system/RavenShield.exe", &pe(3, 0x5000, 0x400));
        assert!(classify(dir.path(), &stock).unwrap().is_clean());
        write(dir.path(), "system/RavenShield.exe", &pe(1, 0x9000, 0x600));
        write(dir.path(), "system/ravenshield.exe", &pe(3, 0x5000, 0x400));
        assert!(classify(dir.path(), &stock).unwrap().is_clean());
        write(dir.path(), "system/UCC.exe", &pe(3, 0x5000, 0x400));
        // Where names have no case, the folder of the stock tree is the one that was written to.
        let folder = if dir.path().join("SYSTEM").exists() { "System" } else { "system" };
        assert_eq!(classify(dir.path(), &stock).unwrap().changed, [format!("{folder}/UCC.exe")]);
    }

    #[test]
    fn case_differences_are_stock() {
        let stock = stock_list();
        let dir = tempfile::tempdir().unwrap();
        for (p, b) in stock_files() {
            write(dir.path(), &p.to_ascii_lowercase(), &b);
        }
        assert!(dir.path().join("system/core.u").is_file());
        assert_eq!(check_game(dir.path(), &stock), Ok(()));
        assert!(classify(dir.path(), &stock).unwrap().is_clean());
    }

    #[test]
    fn wrong_core_dll_is_wrong_version() {
        let stock = stock_list();
        let dir = stock_tree();
        let id = build_412("Core.dll").unwrap();
        write(dir.path(), "System/Core.dll", &pe(id.time_date_stamp - 1, id.size_of_image, 0x400));
        let Err(CheckError::WrongVersion { found }) = check_game(dir.path(), &stock) else {
            panic!("not WrongVersion");
        };
        assert!(found.contains("Core.dll"), "{found}");
    }

    #[test]
    fn old_script_package_or_other_core_u_is_wrong_version() {
        let stock = stock_list();
        let dir = stock_tree();
        write(dir.path(), "System/Engine.u", &package(2, 9, 410, 400));
        assert_eq!(
            check_game(dir.path(), &stock),
            Err(CheckError::WrongVersion { found: "Engine.u of build 410".into() })
        );

        let dir = stock_tree();
        write(dir.path(), "System/Core.u", &package(0x55, 5, 412, 300));
        let Err(CheckError::WrongVersion { found }) = check_game(dir.path(), &stock) else {
            panic!("not WrongVersion");
        };
        assert!(found.contains("Core.u"), "{found}");

        // An asset package of an older build is normal.
        assert_eq!(check_game(stock_tree().path(), &stock), Ok(()));
    }

    #[test]
    fn not_a_game_folder_without_core_u() {
        let stock = stock_list();
        let dir = stock_tree();
        fs::remove_file(dir.path().join("System/Core.u")).unwrap();
        assert_eq!(check_game(dir.path(), &stock), Err(CheckError::NotAGameFolder));
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(check_game(empty.path(), &stock), Err(CheckError::NotAGameFolder));
        assert_eq!(check_game(&empty.path().join("nope"), &stock), Err(CheckError::NotAGameFolder));
    }

    #[test]
    fn missing_files_are_listed() {
        let stock = stock_list();
        let dir = stock_tree();
        fs::remove_file(dir.path().join("Maps/Peaks.rsm")).unwrap();
        fs::remove_file(dir.path().join("System/Default.ini")).unwrap();
        fs::remove_file(dir.path().join("System/Core.int")).unwrap();
        assert_eq!(
            check_game(dir.path(), &stock),
            Err(CheckError::Missing(vec!["Maps/Peaks.rsm".into(), "System/Default.ini".into()]))
        );
    }

    /// A copy from a disc or another shop has no DirectX installer and no Steam install script.
    #[test]
    fn files_that_only_install_or_edit_the_game_are_not_required() {
        let extra = [
            "DirectX/DSETUP.dll",
            "Support/Readme.txt",
            "installscript.vdf",
            "RavenShield.ico",
            "System/EditorRes/ModeAdd.bmp",
            "System/UnrealEd.exe",
            "System/UpgradeLauncher.exe",
        ];
        let needed = ["System/UCC.exe", "System/Editor.dll", "Maps/Setup.exe"];
        let src = tempfile::tempdir().unwrap();
        for (p, b) in &stock_files() {
            write(src.path(), p, b);
        }
        for p in extra.iter().chain(&needed) {
            write(src.path(), p, b"x");
        }
        let stock = StockList::parse(&StockList::generate(src.path()).unwrap()).unwrap();
        for p in extra {
            fs::remove_file(src.path().join(p)).unwrap();
        }
        assert_eq!(check_game(src.path(), &stock), Ok(()));
        for p in needed {
            fs::remove_file(src.path().join(p)).unwrap();
            assert_eq!(check_game(src.path(), &stock), Err(CheckError::Missing(vec![p.into()])), "{p}");
            write(src.path(), p, b"x");
        }
    }

    #[test]
    fn missing_player_written_files_are_not_required() {
        let mut stock_rows = stock_files();
        stock_rows.push(("System/Server.ini", b"[Engine.GameInfo]\r\n".to_vec()));
        let src = tempfile::tempdir().unwrap();
        for (p, b) in &stock_rows {
            write(src.path(), p, b);
        }
        let stock = StockList::parse(&StockList::generate(src.path()).unwrap()).unwrap();
        assert!(stock.get("system/server.ini").unwrap().player_written);
        for gone in ["System/RavenShield.ini", "System/Server.ini"] {
            let dir = tempfile::tempdir().unwrap();
            for (p, b) in &stock_rows {
                write(dir.path(), p, b);
            }
            fs::remove_file(dir.path().join(gone)).unwrap();
            assert_eq!(check_game(dir.path(), &stock), Ok(()), "{gone}");
        }
    }

    #[test]
    fn symlink_loop_does_not_hang() {
        let stock = stock_list();
        let dir = stock_tree();
        crate::test_fs::link_dir(dir.path(), &dir.path().join("System/loop"));
        assert_eq!(check_game(dir.path(), &stock), Ok(()));
        assert!(classify(dir.path(), &stock).unwrap().is_clean());
    }

    #[test]
    fn package_head_matches_the_full_parser() {
        // The stock list reads whole files; the check reads only their first bytes.
        let bytes = package(4, 11, 412, 0x3000);
        let s = ue_package::PackageSummary::parse(&bytes).unwrap();
        let h = package_head(&bytes[..HEAD as usize]).unwrap();
        assert_eq!(
            h,
            PackageHead {
                guid: s.guid,
                generations: s.generations.len() as u32,
                exports: s.export_count,
                saved_build: s.saved_build,
            }
        );
        assert!(package_head(b"not a package").is_none());
    }

    #[test]
    fn another_languages_files_are_not_added() {
        let stock = stock_list();
        let dir = stock_tree();
        let root = dir.path();
        for p in [
            "Sounds/frt/Voices_A.SB0",
            "Videos/det/RS_Intro.bik",
            "System/Res/itt/UpgradeLauncher.itt",
            "Support/French/readme.txt",
            "System/Core.frt",
            "System/Core.est",
        ] {
            write(root, p, b"localised");
        }
        // Not a language folder: added.
        write(root, "Sounds/High/New.SB0", b"new");
        let r = classify(root, &stock).unwrap();
        assert_eq!(r.added, ["Sounds/High/New.SB0"]);
        assert!(r.unused_natives.is_empty());
    }

    #[test]
    fn the_named_server_file_and_system_logs_are_the_players() {
        let stock = stock_list();
        let dir = stock_tree();
        let root = dir.path();
        let ini = format!("{}[Engine.GameEngine]\r\nCurrentServerFile=MyServer.ini\r\n", stock_ini());
        write(root, "System/RavenShield.ini", ini.as_bytes());
        write(root, "System/MyServer.ini", b"[Engine.GameInfo]\r\nMaxPlayers=8\r\n");
        write(root, "System/UCC.log", b"log");
        write(root, "Maps/Notes.log", b"a mod's log");
        let r = classify(root, &stock).unwrap();
        assert!(r.player.contains(&"System/MyServer.ini".to_string()), "{r:?}");
        assert!(r.player.contains(&"System/UCC.log".to_string()), "{r:?}");
        assert_eq!(r.added, ["Maps/Notes.log"]);
    }

    #[test]
    fn a_loaders_settings_beside_a_proxy_are_unused_natives() {
        let stock = stock_list();
        let dir = stock_tree();
        write(dir.path(), "System/dsound.dll", b"proxy");
        write(dir.path(), "System/alsoft.ini", b"[general]");
        let r = classify(dir.path(), &stock).unwrap();
        assert_eq!(r.unused_natives, ["System/alsoft.ini", "System/dsound.dll"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_stock_file_counts() {
        let stock = stock_list();
        let dir = stock_tree();
        let root = dir.path();
        let elsewhere = tempfile::tempdir().unwrap();
        let map = elsewhere.path().join("Peaks.rsm");
        fs::rename(root.join("Maps/Peaks.rsm"), &map).unwrap();
        std::os::unix::fs::symlink(&map, root.join("Maps/Peaks.rsm")).unwrap();
        assert_eq!(check_game(root, &stock), Ok(()));
        assert!(classify(root, &stock).unwrap().is_clean());
    }

    #[test]
    fn an_unreadable_ini_is_named() {
        let stock = stock_list();
        let dir = stock_tree();
        crate::test_fs::unreadable(&dir.path().join("System/RavenShield.ini"), || {
            let r = classify(dir.path(), &stock).unwrap();
            assert_eq!(r.unreadable, ["System/RavenShield.ini"]);
            assert_eq!(r.changed, ["System/RavenShield.ini"]);
        });
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_not_called_another_game() {
        let stock = stock_list();
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(check_game(&dir.path().join("none"), &stock), Err(CheckError::NotAGameFolder));
    }
}
