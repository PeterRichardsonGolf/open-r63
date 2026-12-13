//! Where a player's files live: one folder per user, outside the repo and the game.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The player's data folder: `RS3_DATA_DIR`, else `XDG_DATA_HOME/rs3`, else `APPDATA/rs3`
/// (Windows), else `HOME/.local/share/rs3` (else `.rs3` here, with no home at all).
pub fn data_dir() -> PathBuf {
    data_dir_from(|k| std::env::var_os(k))
}

/// [`data_dir`] over any environment.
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
