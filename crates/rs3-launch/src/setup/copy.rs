//! The copy rules of first-start setup: a copy adds files to the data folder and never replaces
//! one that is already there. Earlier runs may have left saves and key binds in an overlay; those
//! win, and the files left out are listed.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// What one or more copies did. Paths are the destination files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub copied: Vec<PathBuf>,
    /// Files that already existed at the destination and were left as they are.
    pub skipped_existing: Vec<PathBuf>,
}

impl CopyReport {
    pub fn extend(&mut self, other: CopyReport) {
        self.copied.extend(other.copied);
        self.skipped_existing.extend(other.skipped_existing);
    }
}

/// The entry of `dir` named `name` in any case (the game reads its files in any case): the exact
/// name first, else the first entry whose name matches ignoring ASCII case.
pub(crate) fn child_ci(dir: &Path, name: impl AsRef<OsStr>) -> Option<PathBuf> {
    let name = name.as_ref();
    let exact = dir.join(name);
    if exact.symlink_metadata().is_ok() {
        return Some(exact);
    }
    let want = name.to_string_lossy().to_ascii_lowercase();
    let mut hits: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == want)
        .map(|e| e.path())
        .collect();
    hits.sort();
    hits.into_iter().next()
}

/// Copies every file under `from` into `to` at the same relative path, making folders as needed.
/// A file that already exists at the destination (its name in any case) is left as it is and
/// listed in [`CopyReport::skipped_existing`]. Symbolic links are skipped. A missing `from`
/// copies nothing.
pub fn copy_missing(from: &Path, to: &Path) -> io::Result<CopyReport> {
    let mut report = CopyReport::default();
    if std::fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) {
        copy_dir(from, to, &mut report)?;
    }
    Ok(report)
}

fn copy_dir(from: &Path, to: &Path, report: &mut CopyReport) -> io::Result<()> {
    let mut items = std::fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()?;
    items.sort_by_key(|e| e.file_name());
    for item in items {
        let src = item.path();
        let meta = std::fs::symlink_metadata(&src)?;
        let name = item.file_name();
        let dst = child_ci(to, &name).unwrap_or_else(|| to.join(&name));
        if meta.is_dir() {
            if dst.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                // A file where the folder would go: the player's, left as it is.
                report.skipped_existing.push(dst);
                continue;
            }
            copy_dir(&src, &dst, report)?;
        } else if meta.is_file() {
            if dst.symlink_metadata().is_ok() {
                report.skipped_existing.push(dst);
                continue;
            }
            std::fs::create_dir_all(to)?;
            // Copy under a temporary name, so a copy cut short never looks like a finished file.
            let part = to.join(format!(".{}.copying", name.to_string_lossy()));
            std::fs::copy(&src, &part)?;
            std::fs::rename(&part, &dst)?;
            report.copied.push(dst);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn copies_missing_files_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&from, "Plan/Map/Mission/a.pln", "plan");
        put(&to, "Profiles/user.ini", "mine");
        let r = copy_missing(&from, &to).unwrap();
        assert_eq!(fs::read_to_string(to.join("Profiles/user.ini")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(to.join("Plan/Map/Mission/a.pln")).unwrap(), "plan");
        assert_eq!(r.copied, [to.join("Plan/Map/Mission/a.pln")]);
        assert_eq!(r.skipped_existing, [to.join("Profiles/user.ini")]);
    }

    #[test]
    fn an_existing_file_in_another_case_wins() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&to, "profiles/USER.ini", "mine");
        let r = copy_missing(&from, &to).unwrap();
        assert_eq!(r.skipped_existing, [to.join("profiles/USER.ini")]);
        assert!(r.copied.is_empty());
        assert!(!to.join("Profiles").exists(), "no second folder in another case");
    }

    #[test]
    fn a_missing_source_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = copy_missing(&dir.path().join("none"), &dir.path().join("to")).unwrap();
        assert_eq!(r, CopyReport::default());
        assert!(!dir.path().join("to").exists());
    }

    #[test]
    fn a_second_copy_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        copy_missing(&from, &to).unwrap();
        let r = copy_missing(&from, &to).unwrap();
        assert!(r.copied.is_empty());
        assert_eq!(r.skipped_existing, [to.join("Profiles/user.ini")]);
    }
}
