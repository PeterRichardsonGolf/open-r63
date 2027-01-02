//! What is in the trees that nothing changes while the game runs (the game's folder and the mods'),
//! read from the disk once a folder and answered from here after that: what is there, and what is
//! not. The player's own tree is not kept.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::{DirEntry, ask};

/// What is known of a path in such a tree.
pub(super) enum Answer {
    /// It is there, so spelled, and whether it is a folder.
    Is(PathBuf, bool),
    Missing,
    /// Only the disk can say: the path leads through a link, or is spelled in a way that Windows
    /// reads differently, or a folder could not be read.
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    /// Where it leads can change without a change here.
    Link,
}

#[derive(Debug)]
struct Entry {
    name: String,
    kind: Kind,
    below: OnceLock<Below>,
}

/// A folder's entries by their lowercase names; on Linux several can share one.
type Folder = HashMap<String, Vec<Entry>>;

#[derive(Debug)]
enum Below {
    Folder(Folder),
    /// No such folder.
    Missing,
    /// It could not be read.
    Unknown,
}

fn read(dir: &Path) -> Below {
    let list = match ask::list(dir) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Below::Missing,
        Err(_) => return Below::Unknown,
    };
    let mut folder = Folder::new();
    for e in list {
        let name = e.file_name().to_string_lossy().into_owned();
        let kind = match e.file_type() {
            Ok(t) if t.is_dir() => Kind::Folder,
            Ok(t) if t.is_file() => Kind::File,
            _ => Kind::Link,
        };
        folder.entry(name.to_ascii_lowercase()).or_default().push(Entry { name, kind, below: OnceLock::new() });
    }
    Below::Folder(folder)
}

/// Whether `name` can only mean the entry of that name, in any case. Windows drops dots and spaces
/// at the end, has short names with a `~`, and folds more than ASCII letters.
pub(super) fn is_plain(name: &str) -> bool {
    name.is_ascii() && !name.ends_with(['.', ' ']) && !name.contains(['~', ':', '*', '?', '"', '<', '>', '|', '/', '\\'])
}

/// A listing of the kept trees merged: each entry with its uppercase name, sorted by it.
pub(super) type Merged = Vec<(String, Arc<DirEntry>)>;

/// A merged listing with the places of links in it.
type WithLinks = Arc<(Merged, Vec<usize>)>;

#[derive(Debug)]
pub(super) struct Kept {
    /// One for each tree: the game's, then the layers'.
    roots: Vec<OnceLock<Below>>,
    /// Their merged listings by the folders they were made of, with the places of links. Only folders found in what
    /// is kept: where a link leads can change.
    pub(super) merged: Mutex<HashMap<Vec<PathBuf>, WithLinks>>,
}

impl Kept {
    pub(super) fn new(layers: usize) -> Self {
        Kept { roots: (0..=layers).map(|_| OnceLock::new()).collect(), merged: Mutex::default() }
    }

    /// `comps` in the tree at `base`, the `tree`th (0: the game's; a layer's index plus one).
    pub(super) fn find(&self, tree: usize, base: &Path, comps: &[String]) -> Answer {
        if !comps.iter().all(|c| is_plain(c)) {
            return Answer::Ask;
        }
        let mut path = base.join(PathBuf::new());
        let mut at = self.roots[tree].get_or_init(|| read(base));
        for (i, c) in comps.iter().enumerate() {
            let folder = match at {
                Below::Folder(f) => f,
                Below::Missing => return Answer::Missing,
                Below::Unknown => return Answer::Ask,
            };
            let Some(same) = folder.get(&c.to_ascii_lowercase()) else { return Answer::Missing };
            let Some(e) = same.iter().find(|e| e.name == *c).or(same.last()) else { return Answer::Missing };
            path.push(&e.name);
            match e.kind {
                Kind::Link => return Answer::Ask,
                Kind::File if i + 1 < comps.len() => return Answer::Missing,
                Kind::File => return Answer::Is(path, false),
                Kind::Folder if i + 1 == comps.len() => return Answer::Is(path, true),
                Kind::Folder => at = e.below.get_or_init(|| read(&path)),
            }
        }
        match at {
            Below::Folder(_) => Answer::Is(path, true),
            Below::Missing => Answer::Missing,
            Below::Unknown => Answer::Ask,
        }
    }
}
