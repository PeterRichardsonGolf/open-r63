//! The copy rules of first-start setup: a copy adds files to the data folder and never replaces
//! one that is already there. Earlier runs may have left saves and key binds in an overlay; those
//! win, and the files left out are listed.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use ue_package::PackageSummary;

/// What tells a file from another version of it: its size and, for a package, the GUID in its
/// header.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct FileId {
    pub(crate) size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) guid: Option<String>,
}

impl FileId {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = Vec::new();
        file.take(0x2000).read_to_end(&mut head)?;
        let guid = PackageSummary::parse_head(&head).ok().map(|s| s.guid.iter().map(|b| format!("{b:02x}")).collect());
        Ok(Self { size, guid })
    }
}

/// Reads a finished copy back: an error when it is not the file the source was (`want`).
pub(crate) fn check_copy(copy: &Path, want: &FileId) -> io::Result<()> {
    let got = FileId::read(copy)?;
    if got == *want {
        return Ok(());
    }
    Err(io::Error::other(if got.size == want.size {
        "the copy is not the same package as the source".to_string()
    } else {
        format!("the copy has {} bytes, the source {}", got.size, want.size)
    }))
}

/// Writes a file whole: whoever reads it, and a write that fails, finds the old file or the new one.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let part = path.with_file_name(format!(".{name}.writing"));
    std::fs::File::create(&part)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
}

/// What one or more copies did. Paths are the destination files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub copied: Vec<PathBuf>,
    /// Files (or links) at the destination that differ from the source and were left as they
    /// are: the player's own versions.
    pub skipped_existing: Vec<PathBuf>,
    /// Files at the destination with the same bytes as the source: already there.
    pub already_there: Vec<PathBuf>,
}

impl CopyReport {
    pub fn extend(&mut self, other: CopyReport) {
        self.copied.extend(other.copied);
        self.skipped_existing.extend(other.skipped_existing);
        self.already_there.extend(other.already_there);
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
/// listed in [`CopyReport::already_there`] when its bytes are the source's, else in
/// [`CopyReport::skipped_existing`]. Symbolic links (and Windows junctions) are never
/// followed: not in `from`, and not on the destination path below `base` (the folder the copy
/// writes into, such as the data folder), where a link is left as it is and listed as skipped.
/// A missing `from` copies nothing.
pub fn copy_missing(from: &Path, to: &Path, base: &Path) -> io::Result<CopyReport> {
    let mut report = CopyReport::default();
    if !std::fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) {
        return Ok(report);
    }
    // Every folder from `base` down to `to` that exists must be a real folder.
    if let Ok(below) = to.strip_prefix(base) {
        let mut at = base.to_path_buf();
        for c in below.components() {
            at.push(c);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                    report.skipped_existing.push(at);
                    return Ok(report);
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    } else if std::fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink()) {
        report.skipped_existing.push(to.to_path_buf());
        return Ok(report);
    }
    copy_dir(from, to, &mut report)?;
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
        let there = std::fs::symlink_metadata(&dst).ok();
        if meta.is_dir() {
            if there.is_some_and(|m| m.file_type().is_symlink() || !m.is_dir()) {
                // A file or a link where the folder would go: the player's, left as it is.
                report.skipped_existing.push(dst);
                continue;
            }
            copy_dir(&src, &dst, report)?;
        } else if meta.is_file() {
            if let Some(m) = there {
                if m.is_file() && same_bytes(&src, &dst) {
                    report.already_there.push(dst);
                } else {
                    report.skipped_existing.push(dst);
                }
                continue;
            }
            std::fs::create_dir_all(to)?;
            let copied = copy_new(&src, to, &name, &dst)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", src.display())))?;
            if copied {
                report.copied.push(dst);
            } else {
                report.skipped_existing.push(dst);
            }
        }
    }
    Ok(())
}

/// Copies `part` to `dst`, created exclusively (never replacing a file); a copy that fails part
/// way removes what it wrote. Returns whether it copied (false: `dst` was there).
fn write_new(part: &Path, dst: &Path) -> io::Result<bool> {
    let mut f = match std::fs::OpenOptions::new().write(true).create_new(true).open(dst) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    };
    let copied = std::fs::File::open(part)
        .and_then(|mut p| io::copy(&mut p, &mut f))
        .and_then(|_| check_copy(dst, &FileId::read(part)?));
    match copied {
        Ok(()) => Ok(true),
        Err(e) => {
            drop(f);
            let _ = std::fs::remove_file(dst);
            Err(e)
        }
    }
}

/// Both files hold the same bytes (an unreadable one counts as different).
pub(crate) fn same_bytes(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => {}
        _ => return false,
    }
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// Copies `src` to `dst` (in the folder `to`) only if `dst` does not exist: the bytes go to a
/// temporary file of its own first (so a copy cut short never looks like a finished file), which
/// is then read back ([`check_copy`]) and published without replacing anything. Returns whether it
/// copied.
fn copy_new(src: &Path, to: &Path, name: &OsStr, dst: &Path) -> io::Result<bool> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let (part, mut file) = loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let part = to.join(format!(".{}.{}-{n}.copying", name.to_string_lossy(), std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(f) => break (part, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let want = FileId::read(src);
    let filled = std::fs::File::open(src).and_then(|mut s| io::copy(&mut s, &mut file)).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = filled.and_then(|()| check_copy(&part, &want?)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    publish(&part, dst)
}

/// Gives the finished temporary file `part` the name `dst` without replacing a file that is
/// already there, then removes `part`. Returns whether `dst` is the copy now.
fn publish(part: &Path, dst: &Path) -> io::Result<bool> {
    let linked = std::fs::hard_link(part, dst);
    let r = match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // A file system without hard links: write the new name itself, created exclusively.
        Err(_) => write_new(part, dst),
    };
    let _ = std::fs::remove_file(part);
    r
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
        let r = copy_missing(&from, &to, dir.path()).unwrap();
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
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert_eq!(r.skipped_existing, [to.join("profiles/USER.ini")]);
        assert!(r.copied.is_empty());
        assert!(!to.join("Profiles").exists(), "no second folder in another case");
    }

    #[test]
    fn a_missing_source_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = copy_missing(&dir.path().join("none"), &dir.path().join("to"), dir.path()).unwrap();
        assert_eq!(r, CopyReport::default());
        assert!(!dir.path().join("to").exists());
    }

    #[test]
    fn a_second_copy_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        copy_missing(&from, &to, dir.path()).unwrap();
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert!(r.copied.is_empty() && r.skipped_existing.is_empty());
        assert_eq!(r.already_there, [to.join("Profiles/user.ini")]);
    }

    #[test]
    fn an_old_temporary_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&to, "Profiles/.user.ini.copying", "someone else's");
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert_eq!(r.copied, [to.join("Profiles/user.ini")]);
        assert_eq!(fs::read_to_string(to.join("Profiles/.user.ini.copying")).unwrap(), "someone else's");
        let left: Vec<_> = fs::read_dir(to.join("Profiles")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "no temporary file of ours is left: {left:?}");
    }

    #[test]
    fn publishing_never_replaces_a_file_that_appeared() {
        let dir = tempfile::tempdir().unwrap();
        let (part, dst) = (dir.path().join(".a.copying"), dir.path().join("a"));
        fs::write(&part, "ours").unwrap();
        fs::write(&dst, "theirs, made after the check").unwrap();
        assert!(!publish(&part, &dst).unwrap());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "theirs, made after the check");
        assert!(!part.exists());
        fs::write(&part, "ours").unwrap();
        fs::remove_file(&dst).unwrap();
        assert!(publish(&part, &dst).unwrap());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "ours");
        assert!(!part.exists());
    }

    #[test]
    fn a_copy_that_differs_from_its_source_is_an_error() {
        use crate::setup::check::tests::package;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, package(1, 5, 412, 300)).unwrap();
        let want = FileId::read(&a).unwrap();
        assert_eq!((want.size, want.guid.as_deref()), (300, Some("01".repeat(16).as_str())));
        assert!(check_copy(&a, &want).is_ok());
        for wrong in [package(2, 5, 412, 300), package(1, 5, 412, 299), Vec::new()] {
            fs::write(&b, wrong).unwrap();
            assert!(check_copy(&b, &want).is_err());
        }
        assert!(check_copy(&dir.path().join("none"), &want).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_destination_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (from, data, elsewhere) = (dir.path().join("from"), dir.path().join("data"), dir.path().join("elsewhere"));
        put(&from, "Profiles/user.ini", "theirs");
        fs::create_dir_all(data.join("overlay")).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        // The overlay's Save is a link to another folder (a game folder, say).
        std::os::unix::fs::symlink(&elsewhere, data.join("overlay/Save")).unwrap();
        let r = copy_missing(&from, &data.join("overlay/Save"), &data).unwrap();
        assert!(r.copied.is_empty());
        assert_eq!(r.skipped_existing, [data.join("overlay/Save")]);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written through the link");
        // A link deeper down is left as it is too.
        fs::remove_file(data.join("overlay/Save")).unwrap();
        fs::create_dir_all(data.join("overlay/Save")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join("overlay/Save/Profiles")).unwrap();
        let r = copy_missing(&from, &data.join("overlay/Save"), &data).unwrap();
        assert_eq!(r.skipped_existing, [data.join("overlay/Save/Profiles")]);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn a_copy_without_hard_links_that_fails_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        // A folder as the source: opening works, reading fails.
        let (part, dst) = (dir.path().join("part"), dir.path().join("dst"));
        fs::create_dir(&part).unwrap();
        assert!(write_new(&part, &dst).is_err());
        assert!(!dst.exists(), "the half-written file is removed");
        fs::write(&dst, "theirs").unwrap();
        assert!(!write_new(&part, &dst).unwrap(), "an existing file is never replaced");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "theirs");
        let ok = dir.path().join("ok");
        fs::write(&ok, "bytes").unwrap();
        let dst2 = dir.path().join("dst2");
        assert!(write_new(&ok, &dst2).unwrap());
        assert_eq!(fs::read_to_string(&dst2).unwrap(), "bytes");
    }
}
