//! Picking a folder: in the window the system has for it, or in a list of the launcher's own,
//! which a pad can steer as well.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rs3_launch::setup::copy::child_ci;

/// Rows of the list that are shown at once.
pub const SHOWN: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub path: PathBuf,
}

/// What is in a folder. Without one (`dir`) it is the places to start from: the drives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub dir: Option<PathBuf>,
    pub folders: Vec<Folder>,
    /// Why it could not be read.
    pub error: Option<String>,
    /// It holds `System` and `Maps`.
    pub is_game: bool,
}

/// Reads the folders in `dir`, or the places to start from. A slow drive takes its time, so this
/// is not for the window's thread.
pub fn list(dir: Option<&Path>) -> Listing {
    let Some(dir) = dir else {
        return Listing {
            folders: places(),
            ..Listing::default()
        };
    };
    let mut out = Listing {
        dir: Some(dir.to_path_buf()),
        ..Listing::default()
    };
    let items = match std::fs::read_dir(dir) {
        Ok(items) => items,
        Err(e) => {
            out.error = Some(match e.kind() {
                ErrorKind::PermissionDenied => "You are not allowed to open this folder.".into(),
                ErrorKind::NotFound => "This folder is not there any more.".into(),
                _ => format!("This folder cannot be opened: {e}."),
            });
            return out;
        }
    };
    let is_dir = |e: &std::fs::DirEntry| match e.file_type() {
        // A link may lead to a folder.
        Ok(t) if t.is_symlink() => e.path().is_dir(),
        Ok(t) => t.is_dir(),
        Err(_) => false,
    };
    out.folders = items
        .flatten()
        .filter(is_dir)
        .map(|e| Folder {
            name: e.file_name().to_string_lossy().into_owned(),
            path: e.path(),
        })
        .collect();
    // Hidden ones last: Steam's own folder is in one.
    out.folders
        .sort_by_cached_key(|f| (f.name.starts_with('.'), f.name.to_lowercase()));
    let has = |name: &str| child_ci(dir, name).is_some_and(|p| p.is_dir());
    out.is_game = has("System") && has("Maps");
    out
}

/// The player's own folder and the drives.
fn places() -> Vec<Folder> {
    let mut out = Vec::new();
    let mut add = |name: String, path: PathBuf| out.push(Folder { name, path });
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    if let Some(home) = std::env::var_os(home).filter(|h| !h.is_empty()) {
        add("Your home folder".into(), home.into());
    }
    #[cfg(windows)]
    for letter in 'A'..='Z' {
        let root = PathBuf::from(format!("{letter}:\\"));
        if root.is_dir() {
            add(format!("Drive {letter}:"), root);
        }
    }
    #[cfg(not(windows))]
    {
        for drive in drives(&["/run/media", "/media"], &["/mnt", "/Volumes"]) {
            let name = drive.file_name().unwrap_or(drive.as_os_str());
            add(name.to_string_lossy().into_owned(), drive.clone());
        }
        add("The whole system".into(), "/".into());
    }
    out
}

/// The folders in which drives show: per user in the first ones, straight in the others.
#[cfg(not(windows))]
fn drives(per_user: &[&str], straight: &[&str]) -> Vec<PathBuf> {
    let inside = |dir: &Path| -> Vec<PathBuf> {
        let folders = list(Some(dir)).folders.into_iter();
        folders.map(|f| f.path).collect()
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in per_user {
        let users = inside(Path::new(dir));
        out.extend(users.iter().flat_map(|u| inside(u)));
    }
    out.extend(straight.iter().flat_map(|d| inside(Path::new(d))));
    out
}

/// The list on the screen: where it is and what is selected.
#[derive(Debug, Clone, Default)]
pub struct FolderList {
    /// The folder that is open, or is being opened.
    at: Option<PathBuf>,
    listing: Listing,
    pub loading: bool,
    /// The row with the focus. The first one leads one folder up.
    pub selected: usize,
    /// The first row that is shown.
    pub first: usize,
}

impl FolderList {
    /// Goes to a folder; [`Self::listed`] brings what is in it.
    pub fn go(&mut self, dir: Option<PathBuf>) {
        self.at = dir;
        self.loading = true;
    }

    /// The folder was read. The one the player came up from is selected.
    pub fn listed(&mut self, listing: Listing) {
        if listing.dir != self.at {
            return;
        }
        let from = std::mem::replace(&mut self.listing, listing);
        self.loading = false;
        let at = self.listing.folders.iter();
        let came = at
            .map(|f| &f.path)
            .position(|p| Some(p) == from.dir.as_ref());
        // Else the first folder, not the way up.
        let first = usize::from(self.up_row() && !self.listing.folders.is_empty());
        self.selected = came.map_or(first, |i| i + usize::from(self.up_row()));
        self.first = 0;
        self.reveal();
    }

    pub fn dir(&self) -> Option<&Path> {
        self.at.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.listing.error.as_deref().filter(|_| !self.loading)
    }

    pub fn is_game(&self) -> bool {
        self.listing.is_game && !self.loading
    }

    /// The first row leads up, except where there is no up.
    fn up_row(&self) -> bool {
        self.listing.dir.is_some()
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.listing.folders.len() + usize::from(self.up_row())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The names of the rows that are shown.
    pub fn shown(&self) -> impl Iterator<Item = &str> {
        let up = self.up_row().then_some("..");
        let names = self.listing.folders.iter().map(|f| f.name.as_str());
        up.into_iter().chain(names).skip(self.first).take(SHOWN)
    }

    /// Selects a row.
    pub fn select(&mut self, row: usize) {
        self.selected = row.min(self.len().saturating_sub(1));
        self.reveal();
    }

    /// Moves the selection. Returns whether it could go that way.
    pub fn step(&mut self, by: isize) -> bool {
        let before = self.selected;
        self.select(before.saturating_add_signed(by));
        self.selected != before
    }

    /// Scrolls with the wheel; the selection stays.
    pub fn scroll(&mut self, by: isize) {
        let last = self.len().saturating_sub(SHOWN);
        self.first = self.first.saturating_add_signed(by).min(last);
    }

    fn reveal(&mut self) {
        self.first = self
            .first
            .clamp((self.selected + 1).saturating_sub(SHOWN), self.selected);
    }

    /// Selects the next folder that begins with this letter.
    pub fn letter(&mut self, letter: &str) {
        let letter = letter.to_lowercase();
        let up = usize::from(self.up_row());
        let n = self.listing.folders.len();
        let here = (self.selected + 1).saturating_sub(up);
        let begins = |i: &usize| {
            let name = self.listing.folders[*i].name.to_lowercase();
            name.starts_with(&letter)
        };
        if let Some(i) = (0..n).map(|i| (here + i) % n).find(begins) {
            self.select(i + up);
        }
    }

    /// Where the selected row leads.
    pub fn chosen(&self) -> Option<Option<PathBuf>> {
        if self.loading {
            return None;
        }
        match self.selected.checked_sub(usize::from(self.up_row())) {
            None => self.up(),
            Some(i) => self.listing.folders.get(i).map(|f| Some(f.path.clone())),
        }
    }

    /// One folder up; above the topmost are the places.
    pub fn up(&self) -> Option<Option<PathBuf>> {
        let at = self.at.as_ref()?;
        Some(at.parent().map(Path::to_path_buf))
    }
}

/// How the system's own window for picking a folder ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    Folder(PathBuf),
    /// The player closed it.
    Cancelled,
    /// There is none, so the launcher's own list is shown.
    NoWindow,
}

/// Opens the system's own window for picking a folder, and waits for it. `None`: it was closed,
/// or there is no such window; the two cannot be told apart here.
pub fn system_window(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let mut window = rfd::FileDialog::new().set_title(title);
    if let Some(dir) = start.filter(|d| d.is_dir()) {
        window = window.set_directory(dir);
    }
    window.pick_folder()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(dir: &Path) -> FolderList {
        let mut l = FolderList::default();
        l.go(Some(dir.to_path_buf()));
        l.listed(list(Some(dir)));
        l
    }

    #[test]
    fn a_folder_with_thousands_of_entries() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..5000 {
            std::fs::create_dir(d.path().join(format!("Folder {i:04}"))).unwrap();
        }
        std::fs::write(d.path().join("a file"), "x").unwrap();
        std::fs::create_dir(d.path().join("zebra")).unwrap();
        std::fs::create_dir(d.path().join(".hidden")).unwrap();
        let mut l = opened(d.path());
        assert_eq!(l.len(), 1 + 5002, "and the way up; no file");
        assert_eq!((l.selected, l.shown().count()), (1, SHOWN));
        assert!(!l.step(-1) || l.selected == 0);
        l.select(1);
        for _ in 0..20 {
            l.step(1);
        }
        assert_eq!((l.selected, l.first), (21, 21 + 1 - SHOWN));
        l.step(SHOWN as isize);
        assert_eq!(l.selected, 29);
        l.letter("Z");
        assert_eq!(l.chosen(), Some(Some(d.path().join("zebra"))));
        l.letter("f");
        assert_eq!(l.selected, 1, "round to the start");
        l.letter("f");
        assert_eq!(l.selected, 2, "and on");
        l.letter("q");
        assert_eq!(l.selected, 2, "no such folder");
        l.step(1_000_000);
        assert_eq!(l.chosen(), Some(Some(d.path().join(".hidden"))));
        assert!(!l.step(1));
        assert_eq!(l.shown().count(), SHOWN);
        // The wheel leaves the selection.
        l.scroll(-1_000_000);
        assert_eq!((l.first, l.selected), (0, 5002));
        l.scroll(1_000_000);
        assert_eq!(l.first, 5003 - SHOWN);
    }

    #[test]
    fn up_to_the_drives_and_back() {
        let d = tempfile::tempdir().unwrap();
        let inner = d.path().join("b/c");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::create_dir(d.path().join("a")).unwrap();
        let mut l = opened(&inner);
        assert_eq!(l.len(), 1, "an empty folder has only the way up");
        assert_eq!(l.chosen(), Some(Some(d.path().join("b"))));
        l.go(l.up().unwrap());
        assert!(l.chosen().is_none(), "nothing while it is read");
        l.listed(list(Some(&d.path().join("b"))));
        l.go(l.up().unwrap());
        // An answer that comes late, about another folder.
        l.listed(list(Some(&inner)));
        assert!(l.loading);
        l.listed(list(Some(d.path())));
        assert_eq!(l.shown().collect::<Vec<_>>(), ["..", "a", "b"]);
        assert_eq!(l.selected, 2, "where it came from");
        // Above the root are the places, and there is nothing above them.
        let root = d.path().ancestors().last().unwrap().to_path_buf();
        let mut l = opened(&root);
        assert!(l.error().is_none() && l.len() > 1);
        assert_eq!(l.up(), Some(None));
        l.go(None);
        l.listed(list(None));
        assert!(!l.is_empty() && l.up().is_none());
        assert!(l.shown().all(|n| n != ".."));
        l.select(0);
        assert!(matches!(l.chosen(), Some(Some(_))));
    }

    #[test]
    fn a_folder_that_cannot_be_opened_says_why_and_leads_up() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone");
        let l = opened(&gone);
        assert_eq!(l.error(), Some("This folder is not there any more."));
        assert_eq!(l.chosen(), Some(Some(d.path().to_path_buf())));
        // On Windows only an access list shuts a folder, and tests change none.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let shut = d.path().join("shut");
            std::fs::create_dir(&shut).unwrap();
            let mode = |m| std::fs::set_permissions(&shut, PermissionsExt::from_mode(m)).unwrap();
            mode(0o000);
            let l = opened(&shut);
            let may = std::fs::read_dir(&shut).is_ok();
            mode(0o755);
            // An administrator may open it all the same.
            if !may {
                assert_eq!(l.error(), Some("You are not allowed to open this folder."));
                assert_eq!(l.chosen(), Some(Some(d.path().to_path_buf())));
            }
        }
    }

    #[test]
    fn a_game_folder_is_known_by_its_folders() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("system")).unwrap();
        assert!(!opened(d.path()).is_game());
        std::fs::create_dir(d.path().join("MAPS")).unwrap();
        assert!(opened(d.path()).is_game());
    }

    #[test]
    fn a_link_to_a_folder_is_a_folder() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("real")).unwrap();
        for (target, link) in [("real", "link"), ("none", "broken")] {
            let (target, link) = (d.path().join(target), d.path().join(link));
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, link).unwrap();
            // A junction: it needs no special right.
            #[cfg(windows)]
            assert!(
                std::process::Command::new("cmd")
                    .args(["/D", "/C", "mklink", "/J"])
                    .args([link, target])
                    .output()
                    .is_ok_and(|o| o.status.success())
            );
        }
        let l = opened(d.path());
        assert_eq!(l.shown().collect::<Vec<_>>(), ["..", "link", "real"]);
        #[cfg(not(windows))]
        assert_eq!(
            drives(&[], &[d.path().to_str().unwrap(), "/not/there"]).len(),
            2
        );
    }
}
