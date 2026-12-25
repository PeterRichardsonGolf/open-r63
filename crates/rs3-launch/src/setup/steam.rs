//! Finds the player's Rainbow Six 3 Gold install in every Steam library on the machine.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use super::state::strip_verbatim;

/// Steam's app id for Rainbow Six 3 Gold.
pub const APP_ID: u32 = 19830;

/// One install found: the Steam library that holds it and the game folder itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamInstall {
    pub library: PathBuf,
    pub game_dir: PathBuf,
}

/// Where Steam itself may live, best guess first. `env` reads environment variables.
pub fn steam_roots(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    {
        if let Some(p) = registry::steam_path() {
            roots.push(p);
        }
        let _ = &env;
        roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = env("HOME").filter(|v| !v.is_empty()).map(PathBuf::from) {
            roots.push(home.join(".local/share/Steam"));
            roots.push(home.join(".steam/steam"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        }
    }
    roots
}

/// The library folders named in a `libraryfolders.vdf`, in file order. Reads only each
/// library's `path`; the newer layout (`"0" { "path" ... }`) and the older numbered
/// string keys (`"1" "D:\\SteamLibrary"`) both work.
pub fn library_paths(libraryfolders_vdf: &str) -> Vec<PathBuf> {
    let tree = parse(libraryfolders_vdf);
    let mut out = Vec::new();
    for (key, value) in &tree {
        if !key.eq_ignore_ascii_case("libraryfolders") {
            continue;
        }
        let Value::Block(children) = value else { continue };
        for (k, v) in children {
            match v {
                Value::Block(inner) => {
                    if let Some(Value::Str(p)) = get(inner, "path") {
                        out.push(PathBuf::from(p));
                    }
                }
                Value::Str(p) if !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) => {
                    out.push(PathBuf::from(p));
                }
                Value::Str(_) => {}
            }
        }
    }
    out
}

/// The `installdir` of an `appmanifest_*.acf`: the game's folder name under `steamapps/common`.
pub fn installdir(appmanifest_acf: &str) -> Option<String> {
    let tree = parse(appmanifest_acf);
    let Value::Block(state) = get(&tree, "AppState")? else { return None };
    let Value::Str(dir) = get(state, "installdir")? else { return None };
    // One plain folder name only: never a path that climbs out of `common`.
    let mut comps = Path::new(dir).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Some(dir.clone()),
        _ => None,
    }
}

/// Every install of the game across the roots and their libraries. A library reached twice
/// (a symlinked root, a root repeated in the vdf) counts once. Order: roots, then libraries.
/// Paths are canonical (without a Windows `\\?\` prefix), as setup remembers the game folder.
pub fn find_installs(roots: &[PathBuf]) -> Vec<SteamInstall> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut found = Vec::new();
    for root in roots {
        let mut libs = vec![root.clone()];
        if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            libs.extend(library_paths(&text));
        }
        for lib in libs {
            let Ok(lib) = lib.canonicalize() else { continue };
            if seen.contains(&lib) {
                continue;
            }
            seen.push(lib.clone());
            let manifest = lib
                .join("steamapps")
                .join(format!("appmanifest_{APP_ID}.acf"));
            let Some(dir) = std::fs::read_to_string(&manifest)
                .ok()
                .and_then(|t| installdir(&t))
            else {
                continue;
            };
            let Ok(game_dir) = lib.join("steamapps").join("common").join(dir).canonicalize() else { continue };
            if game_dir.is_dir() {
                found.push(SteamInstall { library: strip_verbatim(&lib), game_dir: strip_verbatim(&game_dir) });
            }
        }
    }
    found
}

// A minimal Valve KeyValues reader: quoted strings, braces, `\\` `\"` `\n` `\t` escapes.

enum Value {
    Str(String),
    Block(Vec<(String, Value)>),
}

enum Tok {
    Str(String),
    Open,
    Close,
}

fn get<'a>(items: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    items
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o),
                            None => break,
                        },
                        _ => s.push(c),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if it.peek() == Some(&'/') => {
                for c in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn parse(text: &str) -> Vec<(String, Value)> {
    let toks = tokens(text);
    let mut pos = 0;
    block(&toks, &mut pos, 0)
}

fn block(toks: &[Tok], pos: &mut usize, depth: usize) -> Vec<(String, Value)> {
    let mut items = Vec::new();
    while *pos < toks.len() {
        match &toks[*pos] {
            Tok::Close => {
                *pos += 1;
                return items;
            }
            Tok::Open => *pos += 1, // stray brace
            Tok::Str(key) => {
                *pos += 1;
                match toks.get(*pos) {
                    Some(Tok::Str(v)) => {
                        items.push((key.clone(), Value::Str(v.clone())));
                        *pos += 1;
                    }
                    Some(Tok::Open) if depth < 32 => {
                        *pos += 1;
                        let inner = block(toks, pos, depth + 1);
                        items.push((key.clone(), Value::Block(inner)));
                    }
                    _ => {}
                }
            }
        }
    }
    items
}

#[cfg(windows)]
mod registry {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            len: *mut u32,
        ) -> i32;
    }

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x2;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// `HKCU\Software\Valve\Steam`, value `SteamPath`.
    pub fn steam_path() -> Option<PathBuf> {
        let sub = wide(r"Software\Valve\Steam");
        let val = wide("SteamPath");
        let mut len = 0u32;
        // SAFETY: both names are NUL-terminated; a null data pointer asks for the size only.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if rc != 0 || len < 2 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        let mut len2 = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `len2` writable bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len2,
            )
        };
        if rc != 0 {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        (n > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn lib_with_manifest(dir: &Path, installdir: &str) {
        let steamapps = dir.join("steamapps");
        fs::create_dir_all(steamapps.join("common").join(installdir)).unwrap();
        fs::write(
            steamapps.join(format!("appmanifest_{APP_ID}.acf")),
            format!("\"AppState\"\n{{\n\t\"appid\"\t\"{APP_ID}\"\n\t\"installdir\"\t\"{installdir}\"\n}}\n"),
        )
        .unwrap();
    }

    #[test]
    fn reads_libraries_from_vdf() {
        let vdf = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/games/Steam"
		"label"		""
		"apps"
		{
			"19830"		"2000000000"
		}
	}
	"1"
	{
		"PATH"		"D:\\Steam Library\\Ünïcode"
		"contentid"		"123"
	}
}
"#;
        assert_eq!(
            library_paths(vdf),
            vec![
                PathBuf::from("/games/Steam"),
                PathBuf::from(r"D:\Steam Library\Ünïcode"),
            ]
        );
    }

    #[test]
    fn reads_old_numbered_keys() {
        let vdf = "\"LibraryFolders\"\n{\n\t\"TimeNextStatsReport\"\t\"1\"\n\t\"1\"\t\"D:\\\\SteamLibrary\"\n}\n";
        assert_eq!(library_paths(vdf), vec![PathBuf::from(r"D:\SteamLibrary")]);
    }

    /// A path as a KeyValues string body (backslashes and quotes escaped), as Steam writes it.
    fn vdf_text(p: &Path) -> String {
        p.display().to_string().replace('\\', "\\\\").replace('"', "\\\"")
    }

    #[test]
    fn reads_escaped_quotes() {
        let vdf = r#""libraryfolders" { "0" { "path" "D:\\My \"Games\"" } }"#;
        assert_eq!(library_paths(vdf), vec![PathBuf::from(r#"D:\My "Games""#)]);
    }

    #[test]
    fn reads_installdir() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\"19830\"\n\t\"installdir\"\t\"Raven Shield Gold\"\n}\n";
        assert_eq!(installdir(acf).as_deref(), Some("Raven Shield Gold"));
        assert_eq!(installdir("\"AppState\" { \"installdir\" \"..\" }"), None);
        assert_eq!(installdir("\"AppState\" { }"), None);
    }

    #[test]
    fn finds_install_across_two_libraries() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Steam");
        let second = t.path().join("Second");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        lib_with_manifest(&second, "Rainbow Six 3 Gold");
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}",
                vdf_text(&root),
                vdf_text(&second)
            ),
        )
        .unwrap();
        let found = find_installs(&[root]);
        // As setup remembers a game folder, so that the launcher knows it again: on Windows
        // without the `\\?\` of `canonicalize`.
        let second = strip_verbatim(&second.canonicalize().unwrap());
        assert_eq!(
            found,
            vec![SteamInstall {
                game_dir: second.join("steamapps/common/Rainbow Six 3 Gold"),
                library: second,
            }]
        );
    }

    /// As setup remembers it: a folder that was moved to another drive, with a link in its place.
    #[test]
    fn a_linked_game_folder_is_named_by_where_it_is() {
        let t = tempfile::tempdir().unwrap();
        let (root, real) = (t.path().join("Steam"), t.path().join("Big drive/RS3"));
        lib_with_manifest(&root, "RS3");
        fs::remove_dir_all(root.join("steamapps/common/RS3")).unwrap();
        fs::create_dir_all(&real).unwrap();
        crate::test_fs::link_dir(&real, &root.join("steamapps/common/RS3"));
        let found = find_installs(&[root]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].game_dir, strip_verbatim(&real.canonicalize().unwrap()));
    }

    #[test]
    fn same_library_via_two_roots_counts_once() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("share/Steam");
        lib_with_manifest(&real, "RS3");
        fs::create_dir_all(t.path().join(".steam")).unwrap();
        crate::test_fs::link_dir(&real, &t.path().join(".steam/steam"));
        let found = find_installs(&[real.clone(), t.path().join(".steam/steam")]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].library, strip_verbatim(&real.canonicalize().unwrap()));
    }

    #[test]
    fn no_manifest_no_install() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("steamapps/common/RS3")).unwrap();
        assert!(find_installs(&[t.path().to_path_buf(), t.path().join("missing")]).is_empty());
    }

    #[cfg(not(windows))]
    #[test]
    fn roots_follow_home() {
        let env = |k: &str| (k == "HOME").then(|| OsString::from("/h"));
        let r = steam_roots(env);
        assert_eq!(r[0], PathBuf::from("/h/.local/share/Steam"));
        assert_eq!(r.len(), 3);
        assert!(steam_roots(|_| None).is_empty());
    }
}
