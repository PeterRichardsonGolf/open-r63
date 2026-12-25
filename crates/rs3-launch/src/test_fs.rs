//! For tests on real folders: links to folders, and what keeps a program from changing a file,
//! each by the means of the system the tests run on.

use std::fs::File;
use std::path::{Path, PathBuf};

/// Makes `link` lead to the folder `target`: a symbolic link, or on Windows a junction, which
/// needs no special right there.
#[cfg(unix)]
pub(crate) fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
pub(crate) fn link_dir(target: &Path, link: &Path) {
    use std::os::windows::process::CommandExt;
    let plain = |p: &Path| p.to_str().unwrap().replace('/', "\\");
    let made = std::process::Command::new("cmd")
        .raw_arg(format!("/D /S /C \"mklink /J \"{}\" \"{}\"\"", plain(link), plain(target)))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert!(link.symlink_metadata().unwrap().is_symlink());
}

/// Takes away a link that [`link_dir`] made.
pub(crate) fn unlink_dir(link: &Path) {
    assert!(link.symlink_metadata().unwrap().is_symlink());
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
}

/// Whether a message names the file. On Windows a path can be joined with either slash.
pub(crate) fn names(text: &str, file: &Path) -> bool {
    let plain = |s: &str| if cfg!(windows) { s.replace('/', "\\") } else { s.into() };
    plain(text).contains(&plain(&file.to_string_lossy()))
}

/// Something that keeps a file or folder from being changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Block {
    /// Nothing can be made, renamed or deleted in the folder: the one the file is in, or the
    /// folder itself.
    #[cfg(unix)]
    FolderMode,
    /// Another program has it open and shares this with others (`FILE_SHARE_*`): nothing, reading,
    /// or everything, as a virus scanner does. No folder around it can then be renamed.
    #[cfg(windows)]
    Open(u32),
    #[cfg(windows)]
    ReadOnly,
}

/// What can be in the way of a change of the file or folder.
#[cfg(unix)]
pub(crate) fn blocks(_: &Path) -> &'static [Block] {
    &[Block::FolderMode]
}

#[cfg(windows)]
pub(crate) fn blocks(_: &Path) -> &'static [Block] {
    // A folder too: a window of the Explorer or a command prompt has it open, and it can have the
    // mark of a read-only file.
    &[Block::Open(0), Block::Open(1), Block::Open(3), Block::Open(7), Block::ReadOnly]
}

impl Block {
    /// In the way until the result is dropped. `None` where nothing can be: a file mode does not
    /// stop root.
    #[cfg(unix)]
    pub(crate) fn set(self, at: &Path) -> Option<Blocked> {
        use std::os::unix::fs::PermissionsExt;
        let dir = if at.is_dir() { at } else { at.parent().unwrap() };
        let file = File::open(dir).unwrap();
        file.set_permissions(std::fs::Permissions::from_mode(0o555)).unwrap();
        let blocked = Blocked { file: Some(file), at: at.to_path_buf() };
        let probe = dir.join(".probe");
        let stops_us = File::create(&probe).is_err();
        let _ = std::fs::remove_file(&probe);
        stops_us.then_some(blocked)
    }

    #[cfg(windows)]
    pub(crate) fn set(self, at: &Path) -> Option<Blocked> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let file = match self {
            Self::Open(share) => {
                let mut how = File::options();
                // The flag is what opens a folder.
                how.read(true).share_mode(share).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
                Some(how.open(at).unwrap())
            }
            Self::ReadOnly => {
                set_read_only(at, true);
                None
            }
        };
        Some(Blocked { file, at: at.to_path_buf() })
    }
}

#[cfg(windows)]
fn set_read_only(at: &Path, on: bool) {
    let mut p = std::fs::metadata(at).unwrap().permissions();
    p.set_readonly(on);
    std::fs::set_permissions(at, p).unwrap();
}

/// A [`Block`] that is in the way until this is dropped.
pub(crate) struct Blocked {
    file: Option<File>,
    #[cfg_attr(unix, allow(dead_code))]
    at: PathBuf,
}

impl Drop for Blocked {
    fn drop(&mut self) {
        // By the open folder: it may have another name now.
        #[cfg(unix)]
        if let Some(dir) = &self.file {
            use std::os::unix::fs::PermissionsExt;
            let _ = dir.set_permissions(std::fs::Permissions::from_mode(0o755));
        }
        #[cfg(windows)]
        if self.file.take().is_none() && self.at.exists() {
            set_read_only(&self.at, false);
        }
    }
}

/// Runs `f` while `file` cannot be renamed or deleted: nothing can be in its folder `dir` on Unix,
/// and on Windows another program has the file open. Not as root, whom nothing stops.
pub(crate) fn stuck(dir: &Path, file: &Path, f: impl FnOnce()) {
    assert!(dir.is_dir(), "{} is not there", dir.display());
    assert!(file.symlink_metadata().is_ok(), "{} is not there", file.display());
    #[cfg(unix)]
    let blocked = Block::FolderMode.set(dir);
    #[cfg(windows)]
    let blocked = Block::Open(1).set(file);
    if let Some(blocked) = blocked {
        f();
        drop(blocked);
    }
}

/// Runs `f` while `file` cannot be read: by its mode, or on Windows because another program has it
/// open for itself. Not as root, whom nothing stops.
pub(crate) fn unreadable(file: &Path, f: impl FnOnce()) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |m| std::fs::set_permissions(file, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        if File::open(file).is_err() {
            f();
        }
        mode(0o644);
    }
    #[cfg(windows)]
    {
        let blocked = Block::Open(0).set(file);
        f();
        drop(blocked);
    }
}

#[test]
fn deleting_a_folder_deletes_a_link_in_it_and_not_what_it_leads_to() {
    // All deletions of whole folders are `remove_dir_all`.
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let theirs = outside.path().join("a/theirs.txt");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, "theirs").unwrap();
    let dir = d.path().join("dir");
    std::fs::create_dir_all(dir.join("deep")).unwrap();
    link_dir(outside.path(), &dir.join("deep/link"));
    link_dir(&outside.path().join("a"), &dir.join("link"));
    assert!(dir.join("deep/link/a/theirs.txt").is_file(), "it leads there");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(dir.symlink_metadata().is_err() && theirs.is_file());
    // The folder itself is one.
    link_dir(outside.path(), &dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(dir.symlink_metadata().is_err() && theirs.is_file());
}
