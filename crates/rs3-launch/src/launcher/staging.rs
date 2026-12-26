//! The folders that the launcher works in and deletes again: a copy that is being made, the new
//! files of a refresh, a removed profile on its way out.
//!
//! **One rule:** a folder is deleted only when the launcher made it. Each of these is a new folder,
//! never one that was there, and the first thing in it is a small file of ours ([`MARK`]). What a
//! start finds without that file stays, whatever its name is. When the finished folder gets its
//! real name, the file goes first: from then on it is the player's.

use std::io;
use std::path::{Path, PathBuf};

use super::profiles::same_name;

const MARK: &str = ".open-r63-staging";

/// Such a folder. It is deleted when this is dropped, unless it was published or is kept.
pub(crate) struct Staging {
    dir: PathBuf,
    keep: bool,
}

impl Staging {
    /// Makes a folder in `parent` with this name, or with a number behind it when that is taken.
    /// The name begins with a dot, as [`left_in`] looks for that.
    pub(crate) fn make(parent: &Path, name: &str) -> io::Result<Self> {
        debug_assert!(name.starts_with('.'));
        std::fs::create_dir_all(parent)?;
        let mut names = numbered(name);
        let dir = loop {
            let dir = parent.join(names.next().expect("the numbers do not run out"));
            match std::fs::create_dir(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        };
        mark(&dir).inspect_err(|_| {
            let _ = std::fs::remove_dir(&dir);
        })?;
        Ok(Self { dir, keep: false })
    }

    /// Takes a folder that the launcher made, and that is not needed any more, out of use in one
    /// step.
    pub(crate) fn retire(dir: &Path) -> io::Result<Self> {
        if !dir.symlink_metadata()?.is_dir() {
            // Our file would get to where the link leads.
            return Err(io::ErrorKind::NotADirectory.into());
        }
        match mark(dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && is_ours(dir) => {}
            marked => marked?,
        }
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        let to = numbered(&format!(".deleting-{name}"))
            .map(|n| dir.with_file_name(n))
            .find(|p| p.symlink_metadata().is_err())
            .expect("the numbers do not run out");
        std::fs::rename(dir, &to).inspect_err(|_| {
            let _ = std::fs::remove_file(dir.join(MARK));
        })?;
        Ok(Self {
            dir: to,
            keep: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }

    /// It stays when this is dropped, for the next start.
    pub(crate) fn keep(&mut self) {
        self.keep = true;
    }

    /// Whether folders beside this one can be renamed now: it gets another name of ours and its own
    /// back.
    pub(crate) fn try_rename(&mut self) -> io::Result<()> {
        let own = self.dir.clone();
        let name = own.file_name().unwrap_or_default().to_string_lossy();
        let to = numbered(&name)
            .map(|n| own.with_file_name(n))
            .find(|p| p.symlink_metadata().is_err())
            .expect("the numbers do not run out");
        std::fs::rename(&own, &to)?;
        self.dir.clone_from(&to);
        std::fs::rename(&to, &own)?;
        self.dir = own;
        Ok(())
    }

    /// Gives the finished folder its real name, never in the place of something. On an error the
    /// folder is deleted.
    pub(crate) fn publish(mut self, to: &Path) -> io::Result<()> {
        if to.symlink_metadata().is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::remove_file(self.dir.join(MARK))?;
        std::fs::rename(&self.dir, to).inspect_err(|_| {
            let _ = mark(&self.dir);
        })?;
        self.keep = true;
        Ok(())
    }

    pub(crate) fn delete(mut self) -> io::Result<()> {
        self.keep = true;
        delete(&self.dir)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            let _ = delete(&self.dir);
        }
    }
}

fn numbered(name: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(name.to_string()).chain((2..).map(move |n| format!("{name} {n}")))
}

fn mark(dir: &Path) -> io::Result<()> {
    std::fs::File::create_new(dir.join(MARK)).map(drop)
}

/// A real folder, not a link to one, with our file in it.
fn is_ours(dir: &Path) -> bool {
    dir.symlink_metadata().is_ok_and(|m| m.is_dir())
        && dir.join(MARK).symlink_metadata().is_ok_and(|m| m.is_file())
}

/// The folders of ours in `parent` that an earlier run left.
pub(crate) fn left_in(parent: &Path) -> Vec<PathBuf> {
    let items = std::fs::read_dir(parent).into_iter().flatten().flatten();
    items
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| is_ours(p))
        .collect()
}

/// Deletes a folder of ours; an error for any other. Our file goes last, so one that was deleted
/// half-way is still known. Links in it are deleted, not what they lead to.
pub(crate) fn delete(dir: &Path) -> io::Result<()> {
    if !is_ours(dir) {
        return Err(io::Error::other("Open-R63 did not make this folder"));
    }
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if e.file_name() == MARK {
            continue;
        } else if e.file_type()?.is_dir() {
            std::fs::remove_dir_all(&p)?;
        } else {
            // On Windows a link to a folder goes like a folder.
            std::fs::remove_file(&p).or_else(|e| std::fs::remove_dir(&p).map_err(|_| e))?;
        }
    }
    std::fs::remove_file(dir.join(MARK))?;
    std::fs::remove_dir(dir)
}

/// Our file's name is in the path, as some system reads it. Such a file is never a mod's, so no copy
/// of mod files takes it along.
pub(crate) fn has_mark(path: &Path) -> bool {
    path.iter().any(|n| same_name(&n.to_string_lossy(), MARK))
}

/// Deletes a folder that this very run made and published, after an error. One that cannot be
/// marked and moved out of use stays as it is.
pub(crate) fn take_back(dir: &Path) {
    match Staging::retire(dir) {
        Ok(gone) => drop(gone),
        // Without its name: that is the player's.
        Err(e) => super::log::say(format_args!(
            "[launcher] a folder that is not needed any more cannot be deleted and stays: {}",
            e.kind()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fs::link_dir;
    use std::fs;

    #[test]
    fn a_folder_is_never_one_that_was_there() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join(".x/theirs")).unwrap();
        fs::write(d.path().join(".x 2"), "a file").unwrap();
        let s = Staging::make(d.path(), ".x").unwrap();
        assert_eq!(s.path(), d.path().join(".x 3"));
        assert_eq!(left_in(d.path()), [s.path()]);
        drop(s);
        assert!(left_in(d.path()).is_empty());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2);
        assert!(delete(&d.path().join(".x")).is_err());
        assert!(d.path().join(".x/theirs").is_dir());
    }

    #[test]
    fn a_folder_that_was_renamed_to_try_it_is_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Staging::make(d.path(), ".x").unwrap();
        fs::write(s.path().join("a.u"), "a").unwrap();
        fs::write(d.path().join(".x 2"), "a file").unwrap();
        s.try_rename().unwrap();
        assert_eq!(s.path(), d.path().join(".x"));
        assert!(s.path().join("a.u").exists());
        assert_eq!(left_in(d.path()), [s.path()]);
        drop(s);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_published_folder_has_nothing_of_ours_and_replaces_none() {
        let d = tempfile::tempdir().unwrap();
        let there = d.path().join("there");
        fs::create_dir(&there).unwrap();
        let s = Staging::make(d.path(), ".x").unwrap();
        assert!(s.publish(&there).is_err(), "also not an empty one");
        assert!(!d.path().join(".x").exists());
        let s = Staging::make(d.path(), ".x").unwrap();
        fs::write(s.path().join("a.u"), "a").unwrap();
        let to = d.path().join("x");
        s.publish(&to).unwrap();
        let names: Vec<_> = fs::read_dir(&to)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.u"]);
        take_back(&to);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_read_only_file_does_not_keep_a_folder() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Staging::make(d.path(), ".x").unwrap();
        s.keep();
        fs::create_dir(s.path().join("Maps")).unwrap();
        for file in ["a.u", "Maps/a.rsm"].map(|f| s.path().join(f)) {
            fs::write(&file, "a").unwrap();
            let mut p = fs::metadata(&file).unwrap().permissions();
            p.set_readonly(true);
            fs::set_permissions(&file, p).unwrap();
        }
        delete(s.path()).unwrap();
        assert!(!s.path().exists());
    }

    /// Something of the player's has the name of our file, so the folder cannot be marked.
    #[test]
    fn a_folder_that_cannot_be_retired_stays() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("x");
        fs::create_dir_all(dir.join(MARK)).unwrap();
        fs::write(dir.join("a.u"), "a").unwrap();
        take_back(&dir);
        assert!(dir.join("a.u").is_file());
    }

    #[test]
    fn what_a_link_leads_to_stays() {
        let d = tempfile::tempdir().unwrap();
        let theirs = d.path().join("theirs");
        fs::create_dir(&theirs).unwrap();
        fs::write(theirs.join("a"), "a").unwrap();
        let mut s = Staging::make(&d.path().join("in"), ".x").unwrap();
        s.keep();
        link_dir(&theirs, &s.path().join("link"));
        let link = d.path().join(".y");
        link_dir(s.path(), &link);
        assert!(left_in(d.path()).is_empty() && delete(&link).is_err());
        delete(s.path()).unwrap();
        assert!(theirs.join("a").is_file() && !s.path().exists());
        // A link in the place of a folder that a run made: nothing is written where it leads.
        let link = d.path().join("x");
        link_dir(&theirs, &link);
        assert!(Staging::retire(&link).is_err());
        assert_eq!(fs::read_dir(&theirs).unwrap().count(), 1);
        assert!(link.join("a").is_file(), "it stays");
    }
}
