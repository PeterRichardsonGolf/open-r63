//! Guest Windows paths onto host files.
//!
//! The guest sees its install at `C:\RS3\` (current directory `C:\RS3\System\` by default).
//! Lookups are case-insensitive and accept `\` and `/`. Reads come from the overlay first, then
//! read-only mod layers (the last one wins), then the pristine game directory. **Every write
//! goes to the overlay**: opening an existing game file for writing copies it into the overlay
//! first, so `game/` is never modified.
//!
//! Some game paths can be hidden (see [`Vfs::with_hidden_game`]): the game tree then behaves as
//! if it lacked them, while a layer's or the overlay's copy of the same path still resolves.
//! For others the game's own file can win over the layers (see [`Vfs::with_game_first`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::Win32Error;

/// The install root as the guest sees it.
pub const GUEST_ROOT: &str = r"C:\RS3";
const ROOT_DIR: &str = "RS3";

/// Where a resolved path came from (VFS telemetry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The pristine game directory.
    Game,
    /// The index into the layers given to [`Vfs::with_layers`].
    Layer(usize),
    Overlay,
}

/// One entry of a merged directory listing.
#[derive(Debug, Clone)]
pub struct DirEntry {
    /// On-disk name (the first tree's when several have it).
    pub name: String,
    pub host_path: PathBuf,
    pub is_dir: bool,
    /// Size and time, where the listing brings them along (Windows; not for a link).
    listed: Option<std::fs::Metadata>,
}

/// The same entry; what the listing brought along does not count.
impl PartialEq for DirEntry {
    fn eq(&self, o: &Self) -> bool {
        (&self.name, &self.host_path, self.is_dir) == (&o.name, &o.host_path, o.is_dir)
    }
}

impl Eq for DirEntry {}

impl DirEntry {
    /// Size and time of the file or folder, through a link.
    pub fn metadata(&self) -> Option<std::fs::Metadata> {
        self.listed.clone().or_else(|| std::fs::metadata(&self.host_path).ok())
    }
}

#[derive(Debug, Clone)]
pub struct Vfs {
    game: PathBuf,
    /// Read-only mod trees in priority order (last wins), all below the overlay.
    layers: Vec<PathBuf>,
    overlay: PathBuf,
    /// Game paths the game tree does not show (lowercase, `/`-separated, relative to the
    /// game root); a hidden directory hides everything under it.
    hidden: std::sync::Arc<HashSet<String>>,
    /// Files (as in `hidden`) that come from the game tree when it has them, whatever a layer has.
    game_first: std::sync::Arc<HashSet<String>>,
    /// The game tree's symbolic links (lowercase components below the game root) and the game
    /// root's real path, gathered only when something is hidden: a lookup through a link is
    /// also checked at the path the link reaches, so a link cannot show a hidden file by another
    /// name. A link that reaches outside the game root is not followed for this.
    game_links: std::sync::Arc<(Vec<Vec<String>>, Option<PathBuf>)>,
    /// Current directory below the install root, in on-disk case.
    cwd: Vec<String>,
    /// Bumped by every guest change to the file system (overlay writes, deletes, renames,
    /// new directories), so callers can cache "not found" answers until something changes.
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Vfs {
    /// The file-system generation: it changes whenever the guest changes a file or directory.
    pub fn generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn changed(&self) {
        self.generation.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// A VFS over `game_dir` and `overlay_dir`, with the current directory `C:\RS3\System`.
    pub fn new(game_dir: impl AsRef<Path>, overlay_dir: impl AsRef<Path>) -> Self {
        Self::with_layers(game_dir, &[], overlay_dir)
    }

    /// Like [`Vfs::new`] with read-only `layers` between the game and the overlay. Later
    /// layers shadow earlier ones; the overlay shadows all of them.
    pub fn with_layers(
        game_dir: impl AsRef<Path>,
        layers: &[PathBuf],
        overlay_dir: impl AsRef<Path>,
    ) -> Self {
        let mut vfs = Self {
            game: game_dir.as_ref().to_path_buf(),
            layers: layers.to_vec(),
            overlay: overlay_dir.as_ref().to_path_buf(),
            hidden: Default::default(),
            game_first: Default::default(),
            game_links: Default::default(),
            cwd: Vec::new(),
            generation: Default::default(),
        };
        vfs.cwd = vfs
            .canonical(&["System".to_owned()])
            .unwrap_or_else(|| vec!["System".to_owned()]);
        vfs
    }

    /// Hides `hidden` game paths: lowercase, `/`-separated and relative to the game root
    /// (e.g. `mods/zombies.mod`, `system/d3d8.dll`), matched case-insensitively. Only the game
    /// tree is affected: lookups fall through as if the game lacked the path, and listings
    /// leave it out unless a layer or the overlay has it. A hidden directory hides everything
    /// under it. Keys are normalised first (lowercase, `\` to `/`, no leading or trailing `/`).
    pub fn with_hidden_game(mut self, hidden: HashSet<String>) -> Self {
        self.hidden = std::sync::Arc::new(keys(hidden));
        self.game_links = std::sync::Arc::new(if self.hidden.is_empty() {
            Default::default()
        } else {
            (links_below(&self.game), self.game.canonicalize().ok())
        });
        self.cwd = self
            .canonical(&["System".to_owned()])
            .unwrap_or_else(|| vec!["System".to_owned()]);
        self
    }

    /// For the files in `first` the game tree comes before the layers. The overlay's copy still wins,
    /// and a layer's is found when the game has none or hides it. The paths are spelled as for
    /// [`Vfs::with_hidden_game`].
    pub fn with_game_first(mut self, first: HashSet<String>) -> Self {
        self.game_first = std::sync::Arc::new(keys(first));
        self
    }

    /// Whether the game's own file at `comps` wins over the layers', and is there.
    fn is_game_first(&self, comps: &[String]) -> bool {
        // Nearly every lookup of nearly every run ends here.
        !self.game_first.is_empty()
            && self.game_first.contains(&comps.join("/").to_ascii_lowercase())
            && self.resolve_tree(&self.game, Origin::Game, comps).is_some()
    }

    /// Whether the game tree hides `rel` (`/`-separated, relative to the game root, any case),
    /// itself or through a hidden directory above it.
    pub fn hides_game(&self, rel: &str) -> bool {
        if self.hidden.is_empty() {
            return false;
        }
        let comps: Vec<String> = rel.split(['/', '\\']).filter(|c| !c.is_empty()).map(str::to_owned).collect();
        self.game_hides(&comps)
    }

    /// [`Vfs::hides_game`] for the file `name` in the game folder `dir` (`system`, say), without
    /// building the path when nothing is hidden.
    pub fn hides_game_in(&self, dir: &str, name: &str) -> bool {
        if self.hidden.is_empty() {
            return false;
        }
        self.game_hides(&[dir.to_owned(), name.to_owned()])
    }

    /// Whether `comps` (below the install root) or a directory above them is hidden in the game,
    /// as spelled or at the path a link on the way reaches.
    fn game_hides(&self, comps: &[String]) -> bool {
        if self.hidden.is_empty() {
            return false;
        }
        self.key_hides(comps.iter().map(String::as_str)) || self.link_hides(comps)
    }

    /// Whether the path made of `comps` (any case) or a directory above it is in the hidden set.
    fn key_hides<'a>(&self, comps: impl Iterator<Item = &'a str>) -> bool {
        let mut key = String::new();
        for c in comps {
            if !key.is_empty() {
                key.push('/');
            }
            key.push_str(&c.to_ascii_lowercase());
            if self.hidden.contains(&key) {
                return true;
            }
        }
        false
    }

    /// Whether `comps` passes through a link of the game tree to a path inside the game root
    /// that is hidden.
    fn link_hides(&self, comps: &[String]) -> bool {
        let (links, Some(real_root)) = &*self.game_links else { return false };
        let through = links.iter().any(|l| {
            l.len() <= comps.len() && l.iter().zip(comps).all(|(a, b)| a.eq_ignore_ascii_case(b))
        });
        if !through {
            return false;
        }
        // The deepest part of the path that exists, at its real place.
        let mut at = comps.len();
        let real = loop {
            if let Some(p) = resolve_in(&self.game, &comps[..at])
                && let Ok(r) = p.canonicalize()
            {
                break r;
            }
            if at == 0 {
                return false;
            }
            at -= 1;
        };
        let Ok(rel) = real.strip_prefix(real_root) else { return false };
        let rest = comps[at..].iter().map(String::as_str);
        let rel: Vec<String> = rel.iter().map(|c| c.to_string_lossy().into_owned()).collect();
        self.key_hides(rel.iter().map(String::as_str).chain(rest))
    }

    /// `comps` in one tree, as [`resolve_in`], except that the game tree lacks hidden paths.
    fn resolve_tree(&self, base: &Path, origin: Origin, comps: &[String]) -> Option<PathBuf> {
        if origin == Origin::Game && self.game_hides(comps) {
            return None;
        }
        resolve_in(base, comps)
    }

    pub fn game_dir(&self) -> &Path {
        &self.game
    }

    pub fn layers(&self) -> &[PathBuf] {
        &self.layers
    }

    pub fn overlay_dir(&self) -> &Path {
        &self.overlay
    }

    /// The current directory as a guest path, e.g. `C:\RS3\System`.
    pub fn cwd(&self) -> String {
        let mut s = GUEST_ROOT.to_owned();
        for c in &self.cwd {
            s.push('\\');
            s.push_str(c);
        }
        s
    }

    /// `SetCurrentDirectory`: the target must be an existing directory inside the install.
    pub fn set_cwd(&mut self, guest_path: &str) -> Result<(), Win32Error> {
        let comps = self
            .components(guest_path)
            .ok_or(Win32Error::PATH_NOT_FOUND)?;
        let canon = self.canonical(&comps).ok_or(Win32Error::PATH_NOT_FOUND)?;
        if !self.join_existing(&comps).is_some_and(|(p, _)| p.is_dir()) {
            return Err(Win32Error::PATH_NOT_FOUND);
        }
        self.cwd = canon;
        Ok(())
    }

    /// Absolute guest path for `guest_path` (resolving `.`, `..` and the current directory),
    /// or `None` when it is outside the install.
    pub fn full_path(&self, guest_path: &str) -> Option<String> {
        let comps = self.components(guest_path)?;
        let mut s = GUEST_ROOT.to_owned();
        for c in comps {
            s.push('\\');
            s.push_str(&c);
        }
        Some(s)
    }

    /// Host path to read `guest_path` from: the overlay copy if there is one, else the game's.
    pub fn resolve_read(&self, guest_path: &str) -> Option<PathBuf> {
        self.resolve_read_origin(guest_path).map(|(p, _)| p)
    }

    /// [`Vfs::resolve_read`] plus which tree the file came from.
    pub fn resolve_read_origin(&self, guest_path: &str) -> Option<(PathBuf, Origin)> {
        let comps = self.components(guest_path)?;
        self.join_existing(&comps)
    }

    /// The error a failed open of a missing `guest_path` reports: `ERROR_FILE_NOT_FOUND` when
    /// its directory exists, else `ERROR_PATH_NOT_FOUND`.
    pub fn missing_error(&self, guest_path: &str) -> Win32Error {
        let parent_exists = self.components(guest_path).is_some_and(|comps| {
            let parent = &comps[..comps.len().saturating_sub(1)];
            self.join_existing(parent).is_some_and(|(p, _)| p.is_dir())
        });
        if parent_exists {
            Win32Error::FILE_NOT_FOUND
        } else {
            Win32Error::PATH_NOT_FOUND
        }
    }

    /// Host path to write `guest_path` to, always inside the overlay. The overlay's parent
    /// directories are created as needed; an existing game file is copied in first
    /// (copy-on-write), so opening for append or read-write sees its contents.
    pub fn resolve_write(&self, guest_path: &str) -> Result<PathBuf, Win32Error> {
        self.overlay_target(guest_path, true)
    }

    /// The overlay path for `guest_path` (parents created); with `copy`, an existing game file
    /// is copied in first.
    fn overlay_target(&self, guest_path: &str, copy: bool) -> Result<PathBuf, Win32Error> {
        self.changed();
        let comps = self
            .components(guest_path)
            .ok_or(Win32Error::PATH_NOT_FOUND)?;
        let Some((name, parent)) = comps.split_last() else {
            return Err(Win32Error::ACCESS_DENIED);
        };
        let parent = self.canonical(parent).ok_or(Win32Error::PATH_NOT_FOUND)?;
        if !self.join_existing(&parent).is_some_and(|(p, _)| p.is_dir()) {
            return Err(Win32Error::PATH_NOT_FOUND);
        }
        let mut full = parent.clone();
        full.push(name.clone());
        let name = self
            .canonical(&full)
            .and_then(|c| c.last().cloned())
            .unwrap_or_else(|| name.clone());
        let rel: PathBuf = parent.iter().collect();
        let out_dir = self.overlay.join(&rel);
        // A file may be created there (or its parents): their cached listings go.
        forget_listings_under(&self.overlay);
        let target = out_dir.join(&name);
        if target.is_dir()
            || self
                .trees()
                .any(|(base, origin)| self.resolve_tree(base, origin, &full).is_some_and(|p| p.is_dir()))
        {
            return Err(Win32Error::ACCESS_DENIED);
        }
        std::fs::create_dir_all(&out_dir).map_err(|_| Win32Error::ACCESS_DENIED)?;
        if copy
            && !target.exists()
            && let Some((src, _)) = self.join_existing(&full)
            && src.is_file()
        {
            std::fs::copy(&src, &target).map_err(|_| Win32Error::ACCESS_DENIED)?;
        }
        Ok(target)
    }

    /// The absolute guest path in on-disk case, when it exists.
    pub fn canonical_path(&self, guest_path: &str) -> Option<String> {
        let comps = self.components(guest_path)?;
        let canon = self.canonical(&comps)?;
        self.join_existing(&comps)?;
        let mut s = GUEST_ROOT.to_owned();
        for c in canon {
            s.push('\\');
            s.push_str(&c);
        }
        Some(s)
    }

    /// `GetFullPathName`: `guest_path` made absolute against the current directory, with `.`
    /// and `..` resolved. Works for any path, inside the install or not; a trailing separator
    /// is kept.
    pub fn absolute(&self, guest_path: &str) -> String {
        let p = guest_path.replace('/', "\\");
        let (drive, rest) = match p.as_bytes() {
            [d, b':', ..] => (format!("{}:", char::from(*d).to_ascii_uppercase()), &p[2..]),
            _ => ("C:".to_owned(), &p[..]),
        };
        let mut comps: Vec<String> = if rest.starts_with('\\') || drive != "C:" {
            Vec::new()
        } else {
            std::iter::once(ROOT_DIR.to_owned())
                .chain(self.cwd.iter().cloned())
                .collect()
        };
        for c in rest.split('\\') {
            match c {
                "" | "." => {}
                ".." => {
                    comps.pop();
                }
                c => comps.push(c.to_owned()),
            }
        }
        let mut s = format!("{drive}\\{}", comps.join("\\"));
        if p.ends_with('\\') && !comps.is_empty() {
            s.push('\\');
        }
        s
    }

    /// Entries of a guest directory: earlier trees (overlay, layers, game) shadow later ones,
    /// sorted by uppercase name as NTFS returns them. `None` when the directory does not exist.
    pub fn read_dir(&self, guest_dir: &str) -> Option<Vec<DirEntry>> {
        let comps = self.components(guest_dir)?;
        let (dir, _) = self.join_existing(&comps)?;
        if !dir.is_dir() {
            return None;
        }
        let mut entries: BTreeMap<String, DirEntry> = BTreeMap::new();
        for (base, origin) in self.trees() {
            let Some(tree_dir) = self.resolve_tree(base, origin, &comps) else {
                continue;
            };
            let Ok(rd) = std::fs::read_dir(tree_dir) else {
                continue;
            };
            // The directory itself is not hidden (it resolved), so only each entry's own key
            // can be: the parent's key is built once.
            let checks = origin == Origin::Game && !self.hidden.is_empty();
            let parent_key = if checks { comps.iter().map(|c| c.to_ascii_lowercase()).collect::<Vec<_>>().join("/") } else { String::new() };
            let mut key = String::new();
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if checks {
                    key.clear();
                    key.push_str(&parent_key);
                    if !key.is_empty() {
                        key.push('/');
                    }
                    key.push_str(&name.to_ascii_lowercase());
                    if self.hidden.contains(&key) {
                        continue;
                    }
                    if !self.game_links.0.is_empty() {
                        let mut child = comps.clone();
                        child.push(name.clone());
                        if self.link_hides(&child) {
                            continue;
                        }
                    }
                }
                if matches!(origin, Origin::Layer(_)) && !self.game_first.is_empty() {
                    let mut child = comps.clone();
                    child.push(name.clone());
                    if self.is_game_first(&child) {
                        continue;
                    }
                }
                let path = e.path();
                entries
                    .entry(name.to_uppercase())
                    .or_insert_with(|| {
                        // The listing knows, except where a link leads.
                        let own = e.file_type().ok().filter(|t| !t.is_symlink());
                        DirEntry {
                            is_dir: own.map_or_else(|| path.is_dir(), |t| t.is_dir()),
                            // On Linux this would be one more call for each entry.
                            listed: own.filter(|_| cfg!(windows)).and_then(|_| e.metadata().ok()),
                            name,
                            host_path: path,
                        }
                    });
            }
        }
        Some(entries.into_values().collect())
    }

    /// Whether the game or any layer (all read-only to the guest) has `guest_path`.
    fn in_game(&self, guest_path: &str) -> bool {
        self.components(guest_path).is_some_and(|c| {
            self.trees()
                .skip(1)
                .any(|(base, origin)| self.resolve_tree(base, origin, &c).is_some())
        })
    }

    /// `CreateDirectory`: created in the overlay.
    pub fn create_dir(&self, guest_path: &str) -> Result<(), Win32Error> {
        self.changed();
        if self.resolve_read(guest_path).is_some() {
            return Err(Win32Error::ALREADY_EXISTS);
        }
        let target = self.overlay_target(guest_path, false)?;
        forget_parent(&target);
        std::fs::create_dir(&target).map_err(|_| Win32Error::ACCESS_DENIED)
    }

    /// `RemoveDirectory`: only directories that exist solely in the overlay.
    pub fn remove_dir(&self, guest_path: &str) -> Result<(), Win32Error> {
        self.changed();
        let (p, _) = self
            .resolve_read_origin(guest_path)
            .ok_or_else(|| self.missing_error(guest_path))?;
        if !p.is_dir() {
            return Err(Win32Error::DIRECTORY);
        }
        if self.in_game(guest_path) {
            return Err(Win32Error::ACCESS_DENIED);
        }
        forget_parent(&p);
        std::fs::remove_dir(&p).map_err(|_| Win32Error::DIR_NOT_EMPTY)
    }

    /// `DeleteFile`: only files that exist solely in the overlay; the game's files are
    /// read-only to the guest.
    pub fn delete_file(&self, guest_path: &str) -> Result<(), Win32Error> {
        self.changed();
        let (p, _) = self
            .resolve_read_origin(guest_path)
            .ok_or_else(|| self.missing_error(guest_path))?;
        if p.is_dir() || self.in_game(guest_path) {
            return Err(Win32Error::ACCESS_DENIED);
        }
        forget_parent(&p);
        std::fs::remove_file(&p).map_err(|_| Win32Error::ACCESS_DENIED)
    }

    /// `MoveFile`: renames an overlay-only file or directory; the target must not exist.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), Win32Error> {
        self.changed();
        let (src, _) = self
            .resolve_read_origin(from)
            .ok_or_else(|| self.missing_error(from))?;
        if self.in_game(from) {
            return Err(Win32Error::ACCESS_DENIED);
        }
        if self.resolve_read(to).is_some() {
            return Err(Win32Error::ALREADY_EXISTS);
        }
        let dst = self.overlay_target(to, false)?;
        forget_parent(&src);
        forget_parent(&dst);
        std::fs::rename(&src, &dst).map_err(|_| Win32Error::ACCESS_DENIED)
    }

    /// Splits a guest path into components below the install root, resolving `.`, `..` and the
    /// current directory. `None` when the path is outside `C:\RS3` or not a local path.
    fn components(&self, guest_path: &str) -> Option<Vec<String>> {
        let p = guest_path.replace('/', "\\");
        if p.starts_with(r"\\") {
            return None; // UNC and device paths
        }
        let rest = match p.as_bytes() {
            [d, b':', ..] => {
                if !d.eq_ignore_ascii_case(&b'c') {
                    return None;
                }
                &p[2..]
            }
            _ => &p[..],
        };
        // Components from the drive root, starting with the install directory.
        let mut out: Vec<String> = if rest.starts_with('\\') {
            Vec::new()
        } else {
            std::iter::once(ROOT_DIR.to_owned())
                .chain(self.cwd.iter().cloned())
                .collect()
        };
        for c in rest.split('\\') {
            match c {
                "" | "." => {}
                ".." => {
                    out.pop();
                }
                c => out.push(c.to_owned()),
            }
        }
        match out.split_first() {
            Some((root, below)) if root.eq_ignore_ascii_case(ROOT_DIR) => Some(below.to_vec()),
            _ => None,
        }
    }

    /// The trees in lookup order: overlay, layers (last first), game.
    fn trees(&self) -> impl Iterator<Item = (&Path, Origin)> {
        std::iter::once((self.overlay.as_path(), Origin::Overlay))
            .chain(
                self.layers
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, l)| (l.as_path(), Origin::Layer(i))),
            )
            .chain(std::iter::once((self.game.as_path(), Origin::Game)))
    }

    /// On-disk names for `comps`: each component takes the spelling of the first tree (in
    /// lookup order) that has it. The trees may spell a directory differently, so the prefix
    /// is re-resolved case-insensitively in each tree.
    fn canonical(&self, comps: &[String]) -> Option<Vec<String>> {
        let mut out: Vec<String> = Vec::with_capacity(comps.len());
        // The hidden-set key of `out`, built once; a hidden directory hides all below it.
        let mut key = String::new();
        let mut hidden = false;
        for c in comps {
            out.push(c.clone());
            if !hidden && !self.hidden.is_empty() {
                if !key.is_empty() {
                    key.push('/');
                }
                key.push_str(&c.to_ascii_lowercase());
                hidden = self.hidden.contains(&key) || self.link_hides(&out);
            }
            let game_first = self.is_game_first(&out);
            let name = self.trees().find_map(|(base, origin)| {
                if game_first && matches!(origin, Origin::Layer(_)) {
                    return None;
                }
                if origin == Origin::Game && hidden {
                    return None;
                }
                find_name(&resolve_in(base, &out[..out.len() - 1])?, c)
            })?;
            *out.last_mut().expect("pushed above") = name;
        }
        Some(out)
    }

    /// The host path and tree of the first tree that has `comps` (any spelling).
    fn join_existing(&self, comps: &[String]) -> Option<(PathBuf, Origin)> {
        let game_first = self.is_game_first(comps);
        self.trees()
            .filter(|(_, origin)| !(game_first && matches!(origin, Origin::Layer(_))))
            .find_map(|(base, origin)| self.resolve_tree(base, origin, comps).map(|p| (p, origin)))
    }
}

/// Paths as keys: lowercase, `/`-separated, without one at either end.
fn keys(paths: HashSet<String>) -> HashSet<String> {
    let key = |p: String| p.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
    paths.into_iter().map(key).filter(|k| !k.is_empty()).collect()
}

/// The symbolic links (and Windows junctions) under `root`, as lowercase components below it.
/// Links are not followed.
fn links_below(root: &Path) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut todo = vec![(root.to_path_buf(), Vec::<String>::new())];
    while let Some((dir, prefix)) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ty) = e.file_type() else { continue };
            let mut comps = prefix.clone();
            comps.push(e.file_name().to_string_lossy().to_ascii_lowercase());
            if ty.is_symlink() {
                out.push(comps);
            } else if ty.is_dir() {
                todo.push((e.path(), comps));
            }
        }
    }
    out
}

/// `comps` below `base`, matched case-insensitively component by component; `None` when
/// `base` does not have the whole path.
fn resolve_in(base: &Path, comps: &[String]) -> Option<PathBuf> {
    let exact: PathBuf = base.join(comps.iter().collect::<PathBuf>());
    if exact.exists() {
        return Some(exact);
    }
    let mut dir = base.to_path_buf();
    for c in comps {
        dir = dir.join(find_name(&dir, c)?);
    }
    Some(dir)
}

/// The entry of `dir` named `name` (ASCII case-insensitive), exact match first.
fn find_name(dir: &Path, name: &str) -> Option<String> {
    if dir.join(name).exists() {
        return Some(name.to_owned());
    }
    listing(dir)?.get(&name.to_ascii_lowercase()).cloned()
}

/// `dir`'s entries by lowercase name, cached while the directory's modification time stays
/// the same (adding, removing or renaming an entry changes it). Listing a directory on every
/// lookup of a name that isn't spelled as on disk was over 2% of an in-mission frame.
type Listing = (
    std::time::SystemTime,
    std::sync::Arc<std::collections::HashMap<String, String>>,
);

static LISTINGS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Listing>>> =
    std::sync::LazyLock::new(Default::default);

/// Drops the cached listing of `p`'s directory (the guest is about to change it).
fn forget_parent(p: &Path) {
    if let (Some(dir), Ok(mut c)) = (p.parent(), LISTINGS.lock()) {
        c.remove(dir);
    }
}

/// Drops the cached listings of `root` and everything below it.
fn forget_listings_under(root: &Path) {
    if let Ok(mut c) = LISTINGS.lock() {
        c.retain(|d, _| !d.starts_with(root));
    }
}

pub(crate) fn listing(dir: &Path) -> Option<std::sync::Arc<std::collections::HashMap<String, String>>> {
    use std::collections::HashMap;
    use std::sync::Arc;
    const CACHE: &std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, Listing>>> = &LISTINGS;
    let mtime = std::fs::metadata(dir).ok()?.modified().ok()?;
    if let Some((t, l)) = CACHE.lock().ok()?.get(dir)
        && *t == mtime
    {
        return Some(l.clone());
    }
    let l: HashMap<String, String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            (n.to_ascii_lowercase(), n)
        })
        .collect();
    let l = Arc::new(l);
    CACHE.lock().ok()?.insert(dir.to_owned(), (mtime, l.clone()));
    Some(l)
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    #[test]
    fn lookups_ignore_case_and_see_new_entries() {
        // Where the system ignores case itself, the name comes back as it was asked for.
        let name = |on_disk: &str, asked: &str| Some(if cfg!(windows) { asked } else { on_disk }.to_owned());
        let dir = std::env::temp_dir().join(format!("rs3-vfs-listing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Engine.INI"), b"").unwrap();
        assert_eq!(find_name(&dir, "engine.ini"), name("Engine.INI", "engine.ini"));
        assert_eq!(find_name(&dir, "User.ini"), None);
        forget_parent(&dir.join("User.ini"));
        std::fs::write(dir.join("User.ini"), b"").unwrap();
        assert_eq!(find_name(&dir, "USER.INI"), name("User.ini", "USER.INI"));
        // The guest's own changes drop the listing (outside ones are seen once the
        // directory's modification time moves).
        forget_parent(&dir.join("Engine.INI"));
        std::fs::remove_file(dir.join("Engine.INI")).unwrap();
        assert_eq!(find_name(&dir, "ENGINE.ini"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod hidden_tests {
    use super::*;
    use std::collections::HashSet;

    /// Removes a test's trees when the test ends.
    struct Clean(PathBuf);

    impl Drop for Clean {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A fresh game, layer and overlay tree under the temp dir, removed when the guard drops.
    fn trees(tag: &str) -> (PathBuf, PathBuf, PathBuf, Clean) {
        let b = std::env::temp_dir().join(format!("rs3-vfs-hidden-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&b);
        let (game, layer, overlay) = (b.join("game"), b.join("layer"), b.join("overlay"));
        for d in [&game, &layer, &overlay] {
            std::fs::create_dir_all(d.join("System")).unwrap();
        }
        std::fs::create_dir_all(game.join("Mods")).unwrap();
        (game, layer, overlay, Clean(b))
    }

    fn hide(keys: &[&str]) -> HashSet<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn hidden_game_file_is_not_found() {
        let (game, _, overlay, _clean) = trees("found");
        std::fs::write(game.join("System/winmm.dll"), b"proxy").unwrap();
        std::fs::write(game.join("System/Core.u"), b"core").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/winmm.dll"]));
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\winmm.dll"), None);
        assert_eq!(vfs.canonical_path(r"C:\RS3\System\winmm.dll"), None);
        assert_eq!(vfs.missing_error(r"C:\RS3\System\winmm.dll"), Win32Error::FILE_NOT_FOUND);
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\Core.u"), Some(game.join("System/Core.u")));
    }

    #[test]
    fn a_listing_tells_folders_from_files_also_through_links() {
        let (game, _, overlay, _clean) = trees("links");
        std::fs::write(game.join("System/file.u"), b"u").unwrap();
        std::fs::create_dir(game.join("System/folder")).unwrap();
        for (to, link) in [("file.u", "to_file"), ("folder", "to_folder"), ("nothing", "to_nothing")] {
            let (to, link) = (game.join("System").join(to), game.join("System").join(link));
            #[cfg(unix)]
            std::os::unix::fs::symlink(to, link).unwrap();
            // A junction leads to a folder only; a link to a file needs a special right.
            #[cfg(windows)]
            if !to.is_file() {
                let mut mklink = std::process::Command::new("cmd");
                mklink.args(["/D", "/C", "mklink", "/J"]).args([link, to]);
                assert!(mklink.output().unwrap().status.success());
            }
        }
        let list = Vfs::new(&game, &overlay).read_dir(r"C:\RS3\System").unwrap();
        let got: Vec<(&str, bool)> = list.iter().map(|e| (e.name.as_str(), e.is_dir)).collect();
        let mut want =
            vec![("file.u", false), ("folder", true), ("to_file", false), ("to_folder", true), ("to_nothing", false)];
        want.retain(|(name, _)| cfg!(unix) || *name != "to_file");
        assert_eq!(got, want);
    }

    #[test]
    fn an_entry_has_the_size_and_time_of_its_file() {
        let (game, _, overlay, _clean) = trees("sizes");
        let file = game.join("System/file.u");
        std::fs::write(&file, b"twelve bytes").unwrap();
        let list = Vfs::new(&game, &overlay).read_dir(r"C:\RS3\System").unwrap();
        let entry = list.iter().find(|e| e.name == "file.u").unwrap();
        #[cfg(windows)]
        assert!(entry.listed.is_some(), "from the listing, without a second look at the disk");
        let got = entry.metadata().unwrap();
        let want = std::fs::metadata(&file).unwrap();
        assert_eq!((got.len(), got.modified().unwrap()), (12, want.modified().unwrap()));
    }

    #[test]
    fn hidden_game_file_is_not_listed() {
        let (game, _, overlay, _clean) = trees("listed");
        std::fs::write(game.join("System/winmm.dll"), b"proxy").unwrap();
        std::fs::write(game.join("System/Core.u"), b"core").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/winmm.dll"]));
        let names: Vec<String> =
            vfs.read_dir(r"C:\RS3\System").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Core.u"]);
    }

    #[test]
    fn hidden_dir_hides_its_children() {
        let (game, _, overlay, _clean) = trees("dir");
        std::fs::create_dir_all(game.join("Mods/Zombies/System")).unwrap();
        std::fs::write(game.join("Mods/Zombies/System/Z.u"), b"z").unwrap();
        std::fs::write(game.join("Mods/Other.mod"), b"o").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["mods/zombies"]));
        assert_eq!(vfs.resolve_read(r"C:\RS3\Mods\Zombies"), None);
        assert_eq!(vfs.resolve_read(r"C:\RS3\Mods\Zombies\System\Z.u"), None);
        assert_eq!(vfs.read_dir(r"C:\RS3\Mods\Zombies"), None);
        let names: Vec<String> =
            vfs.read_dir(r"C:\RS3\Mods").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Other.mod"]);
    }

    #[test]
    fn layer_copy_of_hidden_path_still_resolves() {
        let (game, layer, overlay, _clean) = trees("layer");
        std::fs::write(game.join("System/R6DeathCam_DARE.dll"), b"steam").unwrap();
        std::fs::write(layer.join("System/R6DeathCam_DARE.dll"), b"layer").unwrap();
        let vfs = Vfs::with_layers(&game, std::slice::from_ref(&layer), &overlay)
            .with_hidden_game(hide(&["system/r6deathcam_dare.dll"]));
        assert_eq!(
            vfs.resolve_read_origin(r"C:\RS3\System\R6DeathCam_DARE.dll"),
            Some((layer.join("System/R6DeathCam_DARE.dll"), Origin::Layer(0)))
        );
        let listed: Vec<DirEntry> = vfs.read_dir(r"C:\RS3\System").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].host_path, layer.join("System/R6DeathCam_DARE.dll"));
        // The overlay may hold its own copy too, and the guest may delete that one.
        std::fs::write(overlay.join("System/R6DeathCam_DARE.dll"), b"own").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/r6deathcam_dare.dll"]));
        assert_eq!(
            vfs.resolve_read_origin(r"C:\RS3\System\R6DeathCam_DARE.dll").map(|(_, o)| o),
            Some(Origin::Overlay)
        );
        assert_eq!(vfs.delete_file(r"C:\RS3\System\R6DeathCam_DARE.dll"), Ok(()));
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\R6DeathCam_DARE.dll"), None);
    }

    #[test]
    fn hiding_ignores_case() {
        let (game, _, overlay, _clean) = trees("case");
        std::fs::write(game.join("Mods/Zombies.mod"), b"z").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["mods/zombies.mod"]));
        for p in [r"C:\RS3\Mods\Zombies.mod", r"C:\RS3\MODS\zombies.MOD", "C:/rs3/mods/ZOMBIES.mod"] {
            assert_eq!(vfs.resolve_read(p), None, "{p}");
        }
        assert_eq!(vfs.read_dir(r"C:\RS3\Mods"), Some(Vec::new()));
    }

    #[test]
    fn hidden_keys_are_normalised() {
        let (game, _, overlay, _clean) = trees("norm");
        std::fs::write(game.join("System/D3D8.dll"), b"proxy").unwrap();
        std::fs::create_dir_all(game.join("Mods/x.mod")).unwrap();
        std::fs::write(game.join("Mods/x.mod/a.txt"), b"a").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&[r"System\D3D8.dll", "/mods/x.mod/"]));
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\d3d8.dll"), None);
        assert_eq!(vfs.resolve_read(r"C:\RS3\Mods\x.mod\a.txt"), None);
        assert!(vfs.hides_game("system/d3d8.dll") && vfs.hides_game("Mods/X.mod"));
    }

    #[test]
    fn an_empty_set_hides_nothing() {
        let (game, _, overlay, _clean) = trees("empty");
        std::fs::write(game.join("System/winmm.dll"), b"proxy").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(HashSet::new());
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\winmm.dll"), Some(game.join("System/winmm.dll")));
        assert!(!vfs.hides_game("system/winmm.dll"));
    }

    #[test]
    fn writing_a_hidden_game_file_does_not_copy_it_in() {
        let (game, _, overlay, _clean) = trees("write");
        std::fs::write(game.join("System/winmm.dll"), b"proxy").unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/winmm.dll"]));
        let target = vfs.resolve_write(r"C:\RS3\System\winmm.dll").unwrap();
        assert_eq!(target, overlay.join("System/winmm.dll"));
        assert!(!target.exists(), "the hidden game file is not copied into the overlay");
    }

    #[test]
    fn the_current_directory_cannot_move_into_a_hidden_folder() {
        let (game, _, overlay, _clean) = trees("cwd");
        std::fs::create_dir_all(game.join("Mods/Zombies")).unwrap();
        let mut vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["mods/zombies"]));
        assert_eq!(vfs.set_cwd(r"C:\RS3\Mods\Zombies"), Err(Win32Error::PATH_NOT_FOUND));
        assert_eq!(vfs.set_cwd(r"C:\RS3\Mods"), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_link_cannot_reach_a_hidden_file() {
        let (game, _, overlay, _clean) = trees("dirlink");
        std::fs::write(game.join("Mods/x.mod"), b"x").unwrap();
        std::fs::write(game.join("Mods/y.mod"), b"y").unwrap();
        std::os::unix::fs::symlink(game.join("Mods"), game.join("Mods2")).unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["mods/x.mod"]));
        assert_eq!(vfs.resolve_read(r"C:\RS3\Mods2\x.mod"), None);
        assert_eq!(vfs.resolve_read(r"C:\RS3\Mods2\y.mod"), Some(game.join("Mods2/y.mod")));
        let names: Vec<String> = vfs.read_dir(r"C:\RS3\Mods2").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["y.mod"]);
        assert!(vfs.hides_game("Mods2/X.mod"));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_link_cannot_load_a_hidden_proxy() {
        let (game, _, overlay, _clean) = trees("filelink");
        std::fs::write(game.join("System/d3d8.dll"), b"proxy").unwrap();
        std::os::unix::fs::symlink("d3d8.dll", game.join("System/alias.dll")).unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/d3d8.dll"]));
        assert!(vfs.hides_game_in("system", "alias.dll"));
        assert_eq!(vfs.resolve_read(r"C:\RS3\System\alias.dll"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_game_folder_is_not_followed_for_hiding() {
        let (game, layer, overlay, _clean) = trees("outlink");
        std::fs::write(layer.join("System/d3d8.dll"), b"elsewhere").unwrap();
        std::os::unix::fs::symlink(layer.join("System/d3d8.dll"), game.join("System/out.dll")).unwrap();
        let vfs = Vfs::new(&game, &overlay).with_hidden_game(hide(&["system/d3d8.dll"]));
        assert!(!vfs.hides_game("system/out.dll"));
    }

    const HUD: &str = r"C:\RS3\Textures\R6HUD.utx";

    /// The game and a layer both have the file, in folders that are spelled in different ways.
    fn two_huds(tag: &str) -> (PathBuf, PathBuf, PathBuf, Clean) {
        let t = trees(tag);
        for (root, dir, name) in [(&t.0, "textures", "R6HUD.utx"), (&t.1, "Textures", "r6hud.UTX")] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(name), dir).unwrap();
            std::fs::write(root.join(dir).join("Other.utx"), dir).unwrap();
        }
        t
    }

    fn hud_first(game: &Path, layer: &Path, overlay: &Path) -> Vfs {
        Vfs::with_layers(game, &[layer.to_path_buf()], overlay).with_game_first(hide(&["textures/R6HUD.utx"]))
    }

    #[test]
    fn the_games_own_file_wins_over_the_layers_for_the_named_path_only() {
        let (game, layer, overlay, _clean) = two_huds("first");
        let read = |vfs: &Vfs, p: &str| {
            let (at, from) = vfs.resolve_read_origin(p).unwrap();
            (std::fs::read_to_string(at).unwrap(), from)
        };
        let plain = Vfs::with_layers(&game, std::slice::from_ref(&layer), &overlay);
        assert_eq!(read(&plain, HUD), ("Textures".into(), Origin::Layer(0)));
        let vfs = hud_first(&game, &layer, &overlay);
        for p in [HUD, r"C:\RS3\TEXTURES\r6hud.UTX", r"..\textures\R6Hud.utx", "C:/rs3/Textures/R6HUD.UTX"] {
            assert_eq!(read(&vfs, p), ("textures".into(), Origin::Game), "{p}");
        }
        assert_eq!(read(&vfs, r"..\Textures\Other.utx"), ("Textures".into(), Origin::Layer(0)));
        // A listing gives the same files, each once.
        let list = vfs.read_dir(r"C:\RS3\Textures").unwrap();
        let text = |e: &DirEntry| (e.name.to_lowercase(), std::fs::read_to_string(&e.host_path).unwrap());
        let list: Vec<_> = list.iter().map(text).collect();
        assert_eq!(list, [("other.utx".into(), "Textures".into()), ("r6hud.utx".into(), "textures".into())]);
        assert!(vfs.canonical_path(HUD).unwrap().ends_with("R6HUD.utx"));
    }

    #[test]
    fn the_players_own_file_wins_over_the_games() {
        let (game, layer, overlay, _clean) = two_huds("own");
        let vfs = hud_first(&game, &layer, &overlay);
        // What the game opens for writing starts as what it read.
        let copy = vfs.resolve_write(HUD).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "textures");
        std::fs::write(&copy, "own").unwrap();
        let (at, from) = vfs.resolve_read_origin(HUD).unwrap();
        assert_eq!((std::fs::read_to_string(at).unwrap().as_str(), from), ("own", Origin::Overlay));
        let list = vfs.read_dir(r"C:\RS3\Textures").unwrap();
        let hud = list.iter().find(|e| e.name.eq_ignore_ascii_case("R6HUD.utx")).unwrap();
        assert_eq!(std::fs::read_to_string(&hud.host_path).unwrap(), "own");
    }

    #[test]
    fn the_layers_file_is_there_when_the_game_has_none() {
        let (game, layer, overlay, _clean) = two_huds("none");
        let origin = |vfs: &Vfs| vfs.resolve_read_origin(HUD).map(|(_, o)| o);
        let hidden = hud_first(&game, &layer, &overlay).with_hidden_game(hide(&["textures/r6hud.utx"]));
        assert_eq!(origin(&hidden), Some(Origin::Layer(0)));
        assert_eq!(hidden.read_dir(r"C:\RS3\Textures").unwrap().len(), 2);
        std::fs::remove_file(game.join("textures/R6HUD.utx")).unwrap();
        let vfs = hud_first(&game, &layer, &overlay);
        assert_eq!(origin(&vfs), Some(Origin::Layer(0)));
        assert_eq!(vfs.read_dir(r"C:\RS3\Textures").unwrap().len(), 2);
    }
}
