//! Where a player's files live: one folder per user, outside the repo and the game.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The player's data folder: `RS3_DATA_DIR`, else the one the player chose in the launcher (see
/// [`choose_data_dir`]), else the usual one: `XDG_DATA_HOME/rs3`, else `APPDATA/rs3` (Windows),
/// else `HOME/.local/share/rs3` (else `.rs3` here, with no home at all).
pub fn data_dir() -> PathBuf {
    chosen_data_dir(|k| std::env::var_os(k))
}

/// The file in the usual data folder that names the folder used in its place.
const CHOSEN: &str = "data-folder.txt";

fn chosen_data_dir(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let usual = data_dir_from(&env);
    if is_set_by_hand(&env) {
        return usual;
    }
    let chosen = std::fs::read_to_string(usual.join(CHOSEN)).ok();
    chosen.map(|t| PathBuf::from(t.trim())).filter(|p| p.is_absolute()).unwrap_or(usual)
}

fn is_set_by_hand(env: impl Fn(&str) -> Option<OsString>) -> bool {
    env("RS3_DATA_DIR").is_some_and(|v| !v.is_empty())
}

/// From now on the data folder is `dir`, for the launcher and for `rs3`. What is in the old one
/// stays there. `RS3_DATA_DIR` has the last word, so with it this is refused.
pub fn choose_data_dir(dir: &Path) -> io::Result<()> {
    choose_data_dir_from(dir, |k| std::env::var_os(k))
}

/// Whether [`choose_data_dir`] can be used.
pub fn can_choose_data_dir() -> bool {
    !is_set_by_hand(|k| std::env::var_os(k))
}

fn choose_data_dir_from(dir: &Path, env: impl Fn(&str) -> Option<OsString>) -> io::Result<()> {
    if is_set_by_hand(&env) {
        return Err(io::Error::other("RS3_DATA_DIR names the folder"));
    }
    let name = dir.to_str().filter(|n| dir.is_absolute() && !n.contains('\n'));
    let name = name.ok_or_else(|| io::Error::other("the folder's name cannot be written down"))?;
    let usual = data_dir_from(&env);
    std::fs::create_dir_all(&usual)?;
    crate::setup::copy::write_whole(&usual.join(CHOSEN), name.as_bytes())
}

/// The data folder of an environment, without what the player chose.
pub fn data_dir_from(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = set("RS3_DATA_DIR") {
        return d;
    }
    if let Some(x) = set("XDG_DATA_HOME") {
        return x.join("rs3");
    }
    if let Some(a) = set("APPDATA") {
        return a.join("rs3");
    }
    match set("HOME") {
        Some(h) => h.join(".local/share/rs3"),
        None => PathBuf::from(".rs3"),
    }
}

/// The folders a player keeps (saved plans and profiles, screenshots).
const KEPT: [&str; 2] = ["Save", "ScreenShots"];

/// First run with a new player folder: copies the saves (and screenshots) of the old
/// in-repo overlay across. Only when `overlay` doesn't exist yet and `legacy/Save` does;
/// `legacy` is left as it was. Returns whether it copied.
pub fn migrate_legacy(legacy: &Path, overlay: &Path) -> io::Result<bool> {
    if overlay.exists() || !legacy.join("Save").is_dir() {
        return Ok(false);
    }
    for name in KEPT {
        let from = legacy.join(name);
        if from.is_dir() {
            copy_tree(&from, &overlay.join(name))?;
        }
    }
    Ok(true)
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_can_choose_another_data_folder() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        let env = |k: &str| (k == "XDG_DATA_HOME").then(|| home.clone().into_os_string());
        let other = d.path().join("Big drive/Open-R63");
        assert_eq!(chosen_data_dir(env), home.join("rs3"));
        choose_data_dir_from(&other, env).unwrap();
        assert_eq!(chosen_data_dir(env), other, "also when its drive is not there");
        assert!(choose_data_dir_from(Path::new("not/absolute"), env).is_err());
        assert_eq!(chosen_data_dir(env), other);
        // RS3_DATA_DIR has the last word.
        let by_hand = |k: &str| if k == "RS3_DATA_DIR" { Some("/by/hand".into()) } else { env(k) };
        assert_eq!(chosen_data_dir(by_hand), Path::new("/by/hand"));
        assert!(choose_data_dir_from(&other, by_hand).is_err());
        // A file that says nothing useful is no choice.
        std::fs::write(home.join("rs3").join(CHOSEN), "\n").unwrap();
        assert_eq!(chosen_data_dir(env), home.join("rs3"));
    }
}
