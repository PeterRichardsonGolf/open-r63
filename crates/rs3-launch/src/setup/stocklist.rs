//! The stock list: every file of the Steam 1.60 build 412 install, as plain facts (path, size,
//! and for packages and PE files a few header numbers). `data/stock-1.60.csv` holds it; setup
//! compares a game folder with it to tell a clean install from a changed one. The list keeps no
//! hash or checksum of any file.
//!
//! `Save/` and the game's `ScreenShot/` folder are never listed: the player's own files live
//! there. Stock files the game rewrites while playing (`system/RavenShield.ini`) are listed and
//! marked `player_written`; [`is_player_written_path`] also knows the ones that do not ship.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

use x86_jit::pe_id::{pe_identity_of_file, PeIdentity};

/// The CSV header of the stock list.
pub const CSV_HEADER: &str =
    "path,size,kind,guid,generations,exports,time_date_stamp,size_of_image,localised,player_written";

/// The committed list of the Steam 1.60 build 412 install.
const BUILTIN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/stock-1.60.csv"));

/// What a file is, by its first bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// An Unreal package (starts with the package magic and its header parses).
    Package,
    /// A PE32 file (`.exe`, `.dll`, ...).
    Pe,
    Other,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Package => "package",
            Kind::Pe => "pe",
            Kind::Other => "other",
        }
    }
}

/// One file of the stock install.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StockEntry {
    /// Relative to the game folder, forward slashes, the case it has on disk.
    pub path: String,
    pub size: u64,
    pub kind: Kind,
    /// Package header: GUID, generation count and export count.
    pub guid: Option<[u8; 16]>,
    pub generations: Option<u32>,
    pub exports: Option<u32>,
    /// PE header numbers. `checksum` is always `None`: the list keeps no checksum.
    pub pe: Option<PeIdentity>,
    /// Depends on the game's language (see [`is_localised_path`]).
    pub localised: bool,
    /// The game rewrites it while playing (see [`is_player_written_path`]).
    pub player_written: bool,
}

/// The stock files, looked up by path in any case and with either slash.
#[derive(Clone, Debug, Default)]
pub struct StockList {
    entries: Vec<StockEntry>,
    by_path: HashMap<String, usize>,
}

/// `rel` lowercased with forward slashes and no leading slash: the lookup key.
fn key(rel: &str) -> String {
    rel.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}

/// Whether the original game writes this file (relative to the game folder) while playing:
/// everything under `Save/` and `ScreenShot/`, and in `system/` the files `RavenShield.ini`,
/// `RavenShield.log`, `Sound.ini`, `WindowsPos.ini`, `Server.ini` and `Shot*.bmp` (a number,
/// with or without a dash before it). Any case, either slash.
pub fn is_player_written_path(rel: &str) -> bool {
    let k = key(rel);
    if k.starts_with("save/") || k.starts_with("screenshot/") {
        return true;
    }
    let Some(name) = k.strip_prefix("system/") else {
        return false;
    };
    matches!(
        name,
        "ravenshield.ini" | "ravenshield.log" | "sound.ini" | "windowspos.ini" | "server.ini"
    ) || name
        .strip_prefix("shot")
        .and_then(|n| n.strip_suffix(".bmp"))
        .map(|n| n.strip_prefix('-').unwrap_or(n))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Unreal's language codes, as the localised files' extensions and language folders use them.
pub const LANGUAGE_CODES: [&str; 5] = ["int", "frt", "det", "est", "itt"];

/// Whether this file (relative to the game folder) is a language's own file, of this install's
/// language or another: a file with a language extension (`.int`, `.frt`, `.det`, `.est`,
/// `.itt`), a file in a language folder of `sounds/`, `Videos/` or `system/Res/` (named by such a
/// code), or a file in a folder of `Support/`. Any case, either slash.
pub fn is_language_variant(rel: &str) -> bool {
    let k = key(rel);
    let parts: Vec<&str> = k.split('/').collect();
    let ext = parts.last().and_then(|n| n.rsplit_once('.')).map_or("", |(_, e)| e);
    if LANGUAGE_CODES.contains(&ext) {
        return true;
    }
    match parts.as_slice() {
        ["sounds" | "videos", lang, _, ..] | ["system", "res", lang, _, ..] => LANGUAGE_CODES.contains(lang),
        ["support", _, _, ..] => true,
        _ => false,
    }
}

/// Whether this file (relative to the game folder) depends on the game's language: every
/// `.int` file and everything under `sounds/int/`, `Videos/int/`, `system/Res/int/` and
/// `Support/English_UK/`. Any case, either slash.
pub fn is_localised_path(rel: &str) -> bool {
    let k = key(rel);
    k.ends_with(".int")
        || ["sounds/int/", "videos/int/", "system/res/int/", "support/english_uk/"]
            .iter()
            .any(|p| k.starts_with(p))
}

/// Never listed: the player's own folders and the game's logs.
fn never_listed(rel: &str) -> bool {
    let k = key(rel);
    k.starts_with("save/") || k.starts_with("screenshot/") || k.ends_with(".log")
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

fn hex16(b: &[u8; 16]) -> String {
    b.iter().fold(String::with_capacity(32), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn parse_hex16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A CSV field (RFC 4180): quoted, with quotes doubled, when it holds a comma, a quote or a
/// line break; else as it is.
fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// The fields of one CSV row (RFC 4180 quoting; a row is one line).
fn csv_fields(row: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = row.chars().peekable();
    loop {
        let mut field = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') if chars.peek() == Some(&'"') => {
                        chars.next();
                        field.push('"');
                    }
                    Some('"') => break,
                    Some(c) => field.push(c),
                    None => return Err("a quoted field is not closed".into()),
                }
            }
            match chars.next() {
                None => {
                    out.push(field);
                    return Ok(out);
                }
                Some(',') => {}
                Some(c) => return Err(format!("{c:?} after a quoted field")),
            }
        } else {
            loop {
                match chars.next() {
                    None => {
                        out.push(field);
                        return Ok(out);
                    }
                    Some(',') => break,
                    Some('"') => return Err("a quote inside an unquoted field".into()),
                    Some(c) => field.push(c),
                }
            }
        }
        out.push(field);
    }
}

impl StockEntry {
    fn to_row(&self) -> String {
        format!(
            "{},{},{},{},{},{},{},{},{},{}",
            csv_field(&self.path),
            self.size,
            self.kind.as_str(),
            self.guid.as_ref().map(hex16).unwrap_or_default(),
            opt(self.generations),
            opt(self.exports),
            opt(self.pe.map(|p| p.time_date_stamp)),
            opt(self.pe.map(|p| p.size_of_image)),
            u8::from(self.localised),
            u8::from(self.player_written),
        )
    }

    fn from_row(row: &str) -> Result<StockEntry, String> {
        let fields = csv_fields(row)?;
        let f: Vec<&str> = fields.iter().map(String::as_str).collect();
        if f.len() != 10 {
            return Err(format!("{} fields, want 10", f.len()));
        }
        let num = |i: usize| -> Result<Option<u32>, String> {
            if f[i].is_empty() {
                Ok(None)
            } else {
                f[i].parse().map(Some).map_err(|e| format!("field {}: {e}", i + 1))
            }
        };
        let flag = |i: usize| match f[i] {
            "0" => Ok(false),
            "1" => Ok(true),
            v => Err(format!("field {}: {v:?} is not 0 or 1", i + 1)),
        };
        let kind = match f[2] {
            "package" => Kind::Package,
            "pe" => Kind::Pe,
            "other" => Kind::Other,
            v => return Err(format!("unknown kind {v:?}")),
        };
        let guid = if f[3].is_empty() {
            None
        } else {
            Some(parse_hex16(f[3]).ok_or_else(|| format!("bad guid {:?}", f[3]))?)
        };
        let pe = match (num(6)?, num(7)?) {
            (Some(time_date_stamp), Some(size_of_image)) => {
                Some(PeIdentity { time_date_stamp, size_of_image, checksum: None })
            }
            (None, None) => None,
            _ => return Err("time_date_stamp and size_of_image go together".into()),
        };
        if f[0].is_empty() || f[0].contains('\\') {
            return Err(format!("bad path {:?}", f[0]));
        }
        Ok(StockEntry {
            path: f[0].to_string(),
            size: f[1].parse().map_err(|e| format!("size: {e}"))?,
            kind,
            guid,
            generations: num(4)?,
            exports: num(5)?,
            pe,
            localised: flag(8)?,
            player_written: flag(9)?,
        })
    }
}

/// The entry for one file of `game`; `rel` is its path relative to `game`. `unparsed` gets the
/// path of a file that starts with the package magic but does not parse (it is listed as
/// `other`).
fn read_entry(game: &Path, rel: &str, unparsed: &mut Vec<String>) -> Result<StockEntry, String> {
    let full = game.join(rel);
    let err = |e: std::io::Error| format!("{}: {e}", full.display());
    let size = std::fs::metadata(&full).map_err(err)?.len();
    let mut head = Vec::new();
    std::fs::File::open(&full).map_err(err)?.take(0x2000).read_to_end(&mut head).map_err(err)?;
    let mut entry = StockEntry {
        path: rel.to_string(),
        size,
        kind: Kind::Other,
        guid: None,
        generations: None,
        exports: None,
        pe: None,
        localised: is_localised_path(rel),
        player_written: is_player_written_path(rel),
    };
    if head.starts_with(&ue_package::MAGIC.to_le_bytes()) {
        // The header's table offsets are checked against the whole file, so read all of it.
        let bytes = std::fs::read(&full).map_err(err)?;
        if let Ok(s) = ue_package::PackageSummary::parse(&bytes) {
            entry.kind = Kind::Package;
            entry.guid = Some(s.guid);
            entry.generations = Some(s.generations.len() as u32);
            entry.exports = Some(s.export_count);
        } else {
            unparsed.push(rel.to_string());
        }
    } else if let Some(id) = pe_identity_of_file(&head) {
        entry.kind = Kind::Pe;
        entry.pe = Some(PeIdentity { checksum: None, ..id });
    }
    Ok(entry)
}

/// Every file under `dir` as a path relative to the game folder (`prefix` is `dir`'s).
fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for item in rd {
        let item = item.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = item.file_name();
        let name = name.to_str().ok_or_else(|| format!("{}: name is not UTF-8", item.path().display()))?;
        let rel = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        // Links are not followed: the list holds the install's own files.
        let meta = std::fs::symlink_metadata(item.path()).map_err(|e| format!("{rel}: {e}"))?;
        if meta.is_dir() {
            walk(&item.path(), &rel, out)?;
        } else if meta.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

impl StockList {
    /// The committed list of the Steam 1.60 build 412 install (`data/stock-1.60.csv`).
    pub fn load_builtin() -> StockList {
        StockList::parse(BUILTIN).expect("data/stock-1.60.csv parses")
    }

    /// Reads the CSV form (header line first, then one row per file).
    pub fn parse(csv: &str) -> Result<StockList, String> {
        let mut lines = csv.lines();
        if lines.next() != Some(CSV_HEADER) {
            return Err(format!("the first line is not `{CSV_HEADER}`"));
        }
        let mut list = StockList::default();
        for (n, row) in lines.enumerate() {
            let e = StockEntry::from_row(row).map_err(|e| format!("line {}: {e}", n + 2))?;
            if list.by_path.insert(key(&e.path), list.entries.len()).is_some() {
                return Err(format!("line {}: {} is listed twice", n + 2, e.path));
            }
            list.entries.push(e);
        }
        Ok(list)
    }

    /// The CSV form: the header line, then one row per entry in list order.
    pub fn to_csv(&self) -> String {
        let mut s = String::from(CSV_HEADER);
        s.push('\n');
        for e in &self.entries {
            s.push_str(&e.to_row());
            s.push('\n');
        }
        s
    }

    /// The entry for `rel` (relative to the game folder; any case, `\\` or `/`).
    pub fn get(&self, rel: &str) -> Option<&StockEntry> {
        self.by_path.get(&key(rel)).map(|&i| &self.entries[i])
    }

    pub fn iter(&self) -> impl Iterator<Item = &StockEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Lists a game folder (read only) and returns the CSV text, rows sorted by lowercase path.
    /// `Save/`, `ScreenShot/` and `*.log` files are left out.
    pub fn generate(game: &Path) -> Result<String, String> {
        Self::generate_noting(game).map(|(csv, _)| csv)
    }

    /// [`StockList::generate`], also returning the files that start with the package magic but
    /// do not parse as a package (listed as `other`), for the generator to warn about.
    pub fn generate_noting(game: &Path) -> Result<(String, Vec<String>), String> {
        let mut unparsed = Vec::new();
        let mut paths = Vec::new();
        walk(game, "", &mut paths)?;
        paths.retain(|p| !never_listed(p));
        paths.sort_by_key(|p| (p.to_ascii_lowercase(), p.clone()));
        let mut list = StockList::default();
        for rel in paths {
            // A row is one line, and paths use `/`.
            if rel.contains(['\n', '\r', '\\']) {
                return Err(format!("{rel}: the path cannot go in the list"));
            }
            let e = read_entry(game, &rel, &mut unparsed)?;
            if list.by_path.insert(key(&rel), list.entries.len()).is_some() {
                return Err(format!("{rel}: two files differ only by case"));
            }
            list.entries.push(e);
        }
        Ok((list.to_csv(), unparsed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HEADER: &str =
        "path,size,kind,guid,generations,exports,time_date_stamp,size_of_image,localised,player_written";

    /// A package header that `PackageSummary::parse` accepts: version 118, licensee 14,
    /// `exports` exports, two generations, the GUID 00 01 .. 0f, padded to 200 bytes.
    fn package(exports: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0x9E2A_83C1u32.to_le_bytes());
        b.extend_from_slice(&118u16.to_le_bytes());
        b.extend_from_slice(&14u16.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes()); // flags
        for v in [2u32, 100, exports, 100, 0, 100] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend((0u8..16).collect::<Vec<_>>());
        b.extend_from_slice(&2u32.to_le_bytes());
        for v in [1u32, 2, exports, 2] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&412u32.to_le_bytes());
        b.resize(200, 0);
        b
    }

    /// The first bytes of a PE32 file with this `TimeDateStamp` and `SizeOfImage`.
    fn pe(stamp: u32, size: u32) -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x88..0x8c].copy_from_slice(&stamp.to_le_bytes());
        b[0x98..0x9a].copy_from_slice(&0x10bu16.to_le_bytes());
        b[0x98 + 56..0x98 + 60].copy_from_slice(&size.to_le_bytes());
        b[0x98 + 64..0x98 + 68].copy_from_slice(&0x1234u32.to_le_bytes());
        b
    }

    #[test]
    fn parse_round_trips_a_package_row() {
        let row = "system/Core.u,1234,package,000102030405060708090a0b0c0d0e0f,2,3,,,0,0";
        let csv = format!("{HEADER}\n{row}\n");
        let list = StockList::parse(&csv).unwrap();
        let e = list.get("system/Core.u").unwrap();
        assert_eq!(e.path, "system/Core.u");
        assert_eq!(e.size, 1234);
        assert_eq!(e.kind, Kind::Package);
        assert_eq!(e.guid, Some(core::array::from_fn(|i| i as u8)));
        assert_eq!(e.generations, Some(2));
        assert_eq!(e.exports, Some(3));
        assert_eq!(e.pe, None);
        assert!(!e.localised && !e.player_written);
        assert_eq!(list.to_csv(), csv);
    }

    #[test]
    fn parse_round_trips_a_pe_row() {
        let csv = format!("{HEADER}\nsystem/Core.dll,99,pe,,,,1060000000,512000,0,0\n");
        let list = StockList::parse(&csv).unwrap();
        let id = list.get("system/core.dll").unwrap().pe.unwrap();
        assert_eq!((id.time_date_stamp, id.size_of_image, id.checksum), (1_060_000_000, 512_000, None));
        assert_eq!(list.to_csv(), csv);
    }

    #[test]
    fn parse_refuses_a_bad_header_or_row() {
        assert!(StockList::parse("path,size\n").is_err());
        assert!(StockList::parse(&format!("{HEADER}\nsystem/a.txt,x,other,,,,,,0,0\n")).is_err());
        assert!(StockList::parse(&format!("{HEADER}\nsystem/a.txt,1,other,,,,,,0\n")).is_err());
        assert!(StockList::parse(&format!("{HEADER}\nsystem/a.txt,1,odd,,,,,,0,0\n")).is_err());
        assert!(StockList::parse(&format!("{HEADER}\nsystem/a.txt,1,package,0102,1,1,,,0,0\n")).is_err());
    }

    #[test]
    fn lookup_ignores_case_and_slash_direction() {
        let csv = format!("{HEADER}\nSystem/Core.u,1,other,,,,,,0,0\n");
        let list = StockList::parse(&csv).unwrap();
        assert_eq!(list.get("SYSTEM\\core.U").unwrap().path, "System/Core.u");
        assert_eq!(list.get("system/core.u").unwrap().path, "System/Core.u");
        assert!(list.get("system/core.dll").is_none());
    }

    #[test]
    fn path_rules_ignore_case() {
        for p in [
            "Save/Profiles/user.ini",
            "save\\plan\\Backup\\Backup.pln",
            "System/RavenShield.ini",
            "system/ravenshield.log",
            "system/Sound.ini",
            "system/WindowsPos.ini",
            "system/Shot0001.bmp",
            "system/Server.ini",
            "ScreenShot/Peaks_1.bmp",
        ] {
            assert!(is_player_written_path(p), "{p}");
        }
        for p in ["system/Default.ini", "system/DefUser.ini", "system/Shot.txt", "Saved/x", "system/Core.u"] {
            assert!(!is_player_written_path(p), "{p}");
        }
        for p in [
            "system/Core.INT",
            "System/Res/int/UpgradeLauncher.int",
            "Sounds/INT/Voices_A.SB0",
            "videos/int/RS_Intro.bik",
            "support/english_uk/readme.txt",
        ] {
            assert!(is_localised_path(p), "{p}");
        }
        for p in ["system/Core.u", "Videos/RS_Logo.bik", "sounds/Foley.uax", "system/int.txt"] {
            assert!(!is_localised_path(p), "{p}");
        }
    }

    #[test]
    fn generate_reads_headers_from_synthetic_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["system", "Save/Profiles", "ScreenShot", "Textures"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::write(root.join("system/Core.u"), package(3)).unwrap();
        fs::write(root.join("system/Core.dll"), pe(0x3f00_0000, 0x0004_0000)).unwrap();
        fs::write(root.join("system/Core.int"), b"[Public]\r\n").unwrap();
        fs::write(root.join("system/RavenShield.ini"), b"[Engine.Engine]\r\n").unwrap();
        fs::write(root.join("system/RavenShield.log"), b"Log: x\r\n").unwrap();
        fs::write(root.join("Save/Profiles/user.ini"), b"[x]\r\n").unwrap();
        fs::write(root.join("ScreenShot/a.bmp"), b"BM").unwrap();
        fs::write(root.join("Textures/Odd.utx"), b"not a package").unwrap();

        let csv = StockList::generate(root).unwrap();
        assert!(csv.starts_with(&format!("{HEADER}\n")), "{csv}");
        let list = StockList::parse(&csv).unwrap();
        assert_eq!(list.len(), 5, "{csv}");

        let core = list.get("system/core.u").unwrap();
        assert_eq!((core.kind, core.size), (Kind::Package, 200));
        assert_eq!(core.guid, Some(core::array::from_fn(|i| i as u8)));
        assert_eq!((core.generations, core.exports), (Some(2), Some(3)));

        let dll = list.get("system/Core.dll").unwrap();
        assert_eq!(dll.kind, Kind::Pe);
        let id = dll.pe.unwrap();
        assert_eq!((id.time_date_stamp, id.size_of_image, id.checksum), (0x3f00_0000, 0x0004_0000, None));
        assert!(!csv.contains(&0x1234u32.to_string()), "no checksum column: {csv}");

        let int = list.get("system/Core.int").unwrap();
        assert!(int.localised && !int.player_written);
        assert_eq!(int.kind, Kind::Other);

        let ini = list.get("system/RavenShield.ini").unwrap();
        assert!(ini.player_written && !ini.localised);

        assert_eq!(list.get("textures/odd.utx").unwrap().kind, Kind::Other);
        assert!(list.get("Save/Profiles/user.ini").is_none());
        assert!(list.get("ScreenShot/a.bmp").is_none());
        assert!(list.get("system/RavenShield.log").is_none());
        assert!(list.iter().all(|e| !e.path.contains('\\')));
    }

    /// The committed list parses, keeps nothing from `Save/`, and knows the core files.
    #[test]
    fn builtin_list_loads() {
        let list = StockList::load_builtin();
        assert!(list.len() > 1000, "{}", list.len());
        assert!(list.iter().all(|e| !e.path.to_ascii_lowercase().starts_with("save/")));
        assert_eq!(list.get("system/Core.u").unwrap().kind, Kind::Package);
        assert_eq!(list.get("system/Core.dll").unwrap().kind, Kind::Pe);
        assert!(list.get("system/Core.int").unwrap().localised);
        assert!(list.get("system/RavenShield.ini").unwrap().player_written);
        assert_eq!(StockList::parse(&list.to_csv()).unwrap().len(), list.len());
    }

    #[test]
    fn language_variants_and_screenshots() {
        for p in ["System/Core.FRT", "sounds/det/V.SB0", "Videos/est/a.bik", "system/res/itt/x.bmp", "Support/French/a.pdf"] {
            assert!(is_language_variant(p), "{p}");
        }
        for p in ["sounds/high/a.sb0", "sounds/int.sb0", "Videos/a.bik", "support/readme.txt", "maps/frt/a.rsm"] {
            assert!(!is_language_variant(p), "{p}");
        }
        assert!(is_player_written_path("system/Shot0042.bmp"));
        assert!(is_player_written_path("system/Shot-0001.bmp"));
        assert!(!is_player_written_path("system/ShotgunSkin.bmp"));
        assert!(!is_player_written_path("system/Shot.bmp"));
    }

    #[test]
    fn the_generator_names_package_like_files_that_do_not_parse_and_skips_links() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("System")).unwrap();
        let mut bad = ue_package::MAGIC.to_le_bytes().to_vec();
        bad.extend([0u8; 8]);
        fs::write(dir.path().join("System/Broken.u"), bad).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("System/Broken.u"), dir.path().join("System/Link.u")).unwrap();
        let (csv, unparsed) = StockList::generate_noting(dir.path()).unwrap();
        assert_eq!(unparsed, ["System/Broken.u"]);
        let list = StockList::parse(&csv).unwrap();
        assert_eq!(list.get("system/broken.u").map(|e| e.kind), Some(Kind::Other));
        assert!(list.get("system/link.u").is_none(), "links are not listed");
    }

    // Windows allows no quotes in a name.
    #[cfg(not(windows))]
    #[test]
    fn paths_with_commas_and_quotes_are_quoted() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Maps")).unwrap();
        // Windows allows no quote in a file name, so there the list gets the row by hand.
        let made = if cfg!(windows) { "Maps/A, B.rsm" } else { "Maps/A, B \"x\".rsm" };
        fs::write(dir.path().join(made), b"map").unwrap();
        fs::write(dir.path().join("Maps/Plain.rsm"), b"plain").unwrap();
        let csv = StockList::generate(dir.path()).unwrap();
        let csv = csv.replace("\"Maps/A, B.rsm\",", "\"Maps/A, B \"\"x\"\".rsm\",");
        assert!(csv.contains("\"Maps/A, B \"\"x\"\".rsm\",3,other"), "{csv}");
        assert!(csv.contains("\nMaps/Plain.rsm,5,other"), "plain paths stay unquoted: {csv}");
        let list = StockList::parse(&csv).unwrap();
        assert_eq!(list.get("maps/a, b \"x\".rsm").map(|e| e.size), Some(3));
        assert_eq!(list.to_csv(), csv);
        assert!(StockList::parse(&format!("{CSV_HEADER}\n\"open,1,other,,,,,,0,0\n")).is_err());
    }
}
