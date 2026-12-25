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

/// The file that names the folder used in place of the usual data folder. It is not in the usual
/// one, which may be one that cannot be written: `XDG_CONFIG_HOME/rs3`, else `LOCALAPPDATA/rs3`
/// (Windows, where the usual one is in `APPDATA`), else `HOME/.config/rs3`.
fn choice_file(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| env(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let config = set("XDG_CONFIG_HOME")
        .or_else(|| set("LOCALAPPDATA"))
        .or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("rs3").join("data-folder.txt"))
}

/// [`data_dir`] of an environment.
pub fn chosen_data_dir(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let usual = data_dir_from(&env);
    if is_set_by_hand(&env) {
        return usual;
    }
    let chosen = choice_file(&env).and_then(|f| std::fs::read_to_string(f).ok());
    chosen.map(|t| PathBuf::from(t.trim())).filter(|p| p.is_absolute()).unwrap_or(usual)
}

fn is_set_by_hand(env: impl Fn(&str) -> Option<OsString>) -> bool {
    env("RS3_DATA_DIR").is_some_and(|v| !v.is_empty())
}

/// From now on the data folder is `dir`, for the launcher and for `rs3`. What is in the old one
/// stays there. `RS3_DATA_DIR` has the last word, so with it this is refused.
pub fn choose_data_dir(dir: &Path) -> Result<(), NotChosen> {
    choose_data_dir_from(dir, |k| std::env::var_os(k))
}

/// Why another data folder could not be chosen.
#[derive(Debug)]
pub struct NotChosen {
    /// The folder of settings that the choice is kept in, when that is what could not be written.
    pub settings: Option<PathBuf>,
    pub error: io::Error,
}

/// Whether [`choose_data_dir`] can be used.
pub fn can_choose_data_dir() -> bool {
    let env = |k: &str| std::env::var_os(k);
    !is_set_by_hand(env) && choice_file(env).is_some()
}

/// [`choose_data_dir`] of an environment.
pub fn choose_data_dir_from(dir: &Path, env: impl Fn(&str) -> Option<OsString>) -> Result<(), NotChosen> {
    let no = |why: &str| NotChosen { settings: None, error: io::Error::other(why) };
    if is_set_by_hand(&env) {
        return Err(no("RS3_DATA_DIR names the folder"));
    }
    let name = dir.to_str().filter(|n| dir.is_absolute() && !n.contains('\n'));
    let name = name.ok_or_else(|| no("the folder's name cannot be written down"))?;
    let file = choice_file(&env).ok_or_else(|| no("there is no home folder to write it down in"))?;
    let folder = file.parent().unwrap_or(&file);
    std::fs::create_dir_all(folder)
        .and_then(|()| crate::setup::copy::write_whole(&file, name.as_bytes()))
        .map_err(|error| NotChosen { settings: Some(folder.to_path_buf()), error })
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
    // Under another name until all of it is there: an overlay is only filled while there is none.
    let mut part = overlay.as_os_str().to_owned();
    part.push(".moving");
    let part = PathBuf::from(part);
    crate::setup::copy::clear_dir(&part)?;
    let copied = KEPT
        .iter()
        .filter(|name| legacy.join(name).is_dir())
        .try_for_each(|name| copy_tree(&legacy.join(name), &part.join(name)))
        .and_then(|()| std::fs::rename(&part, overlay));
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    copied.map(|()| true)
}

/// Links to folders are left out.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if !e.path().is_dir() {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_migration_that_fails_half_way_is_made_again() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        for name in ["a", "b", "c"] {
            std::fs::create_dir_all(legacy.join("Save/Plan")).unwrap();
            std::fs::write(legacy.join(format!("Save/Plan/{name}.pln")), name).unwrap();
        }
        // A link to a folder is not followed, and does not stop the rest.
        crate::test_fs::link_dir(d.path(), &legacy.join("Save/link"));
        for name in ["a", "b", "c"] {
            // What a run that was cut short left.
            std::fs::create_dir_all(d.path().join("data/overlay.moving/Save/Plan/old")).unwrap();
            crate::test_fs::unreadable(&legacy.join(format!("Save/Plan/{name}.pln")), || {
                assert!(migrate_legacy(&legacy, &overlay).is_err());
                assert!(!overlay.exists(), "or the next start takes it for done");
            });
        }
        assert!(migrate_legacy(&legacy, &overlay).unwrap());
        assert_eq!(std::fs::read_dir(overlay.join("Save/Plan")).unwrap().count(), 3);
        assert!(overlay.join("Save/link").symlink_metadata().is_err());
        assert_eq!(std::fs::read_dir(d.path().join("data")).unwrap().count(), 1);
    }

    #[test]
    fn the_player_can_choose_another_data_folder() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        // On Linux, with the folders named one by one, and on Windows.
        type System<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str);
        let systems: [System<'_>; 3] = [
            (&[("HOME", "")], ".local/share/rs3", ".config"),
            (&[("HOME", ""), ("XDG_DATA_HOME", "data"), ("XDG_CONFIG_HOME", "conf")], "data/rs3", "conf"),
            (&[("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")], "Roaming/rs3", "Local"),
        ];
        for (vars, usual, config) in systems {
            let env = |k: &str| {
                vars.iter().find(|(n, _)| *n == k).map(|(_, dir)| home.join(dir).into_os_string())
            };
            let (usual, other) = (home.join(usual), d.path().join("Big drive/Open-R63"));
            // The usual folder cannot be made: a file is in its place.
            std::fs::create_dir_all(usual.parent().unwrap()).unwrap();
            std::fs::write(&usual, "").unwrap();
            assert_eq!(chosen_data_dir(env), usual);
            choose_data_dir_from(&other, env).unwrap();
            assert_eq!(chosen_data_dir(env), other, "also when its drive is not there");
            assert!(choose_data_dir_from(Path::new("not/absolute"), env).is_err());
            assert_eq!(chosen_data_dir(env), other);
            // RS3_DATA_DIR has the last word.
            let by_hand = |k: &str| if k == "RS3_DATA_DIR" { Some("/by/hand".into()) } else { env(k) };
            assert_eq!(chosen_data_dir(by_hand), Path::new("/by/hand"));
            assert!(choose_data_dir_from(&other, by_hand).is_err());
            // A file that says nothing useful is no choice.
            std::fs::write(home.join(config).join("rs3/data-folder.txt"), "\n").unwrap();
            assert_eq!(chosen_data_dir(env), usual);
        }
        assert!(choose_data_dir_from(&home, |_| None).is_err());
    }
}
