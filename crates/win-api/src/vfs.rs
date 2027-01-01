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
//!
//! While the game runs, nothing changes the game's folder and the mods', so what is in them is read
//! once and kept (see [`Vfs::keep_trees`]). The player's own tree is asked at every lookup.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use crate::Win32Error;

pub(crate) mod ask;
mod kept;

use ask::{Ask, There};
use kept::{Answer, Kept, Merged};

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
    /// Size and time, where the listing brings them along (Windows; not for a link), and once they were asked for with
    /// `fixed`.
    listed: OnceLock<std::fs::Metadata>,
    /// In a tree that the guest cannot change, and no link: the size and time are asked for once.
    fixed: bool,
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
        if let Some(m) = self.listed.get() {
            return Some(m.clone());
        }
        let now = ask::facts(&self.host_path)?;
        if self.fixed {
            let _ = self.listed.set(now.clone());
        }
        Some(now)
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
    /// The folders listed so far ([`Vfs::read_dir`]), by their components as they were asked for.
    dirs: std::sync::Arc<std::sync::Mutex<HashMap<Vec<String>, Listed>>>,
    /// What is in the game's tree and the layers, when it is kept ([`Vfs::keep_trees`]).
    kept: Option<Arc<Kept>>,
}

/// Where a guest path is on the host.
#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    pub origin: Origin,
    /// Whether it is a folder, when the lookup saw it. In the kept trees `None` is one that was asked for.
    dir: Option<bool>,
}

impl Found {
    pub fn is_dir(&self) -> bool {
        self.dir.unwrap_or_else(|| ask::is_dir(&self.path))
    }
}

/// A merged listing, as [`Vfs::read_dir`] gives it.
pub type Listing = Arc<Vec<Arc<DirEntry>>>;

/// A merged listing and what it was made of.
#[derive(Debug, Clone)]
struct Listed {
    generation: u64,
    /// The folder in each tree that has it, and its modification time.
    from: Vec<(PathBuf, SystemTime)>,
    entries: Listing,
    /// The entries that are links: where they lead can change without a change to the folder.
    links: Vec<usize>,
}

/// A folder changed this short a time ago is listed again: a second change within one tick of the file system's clock
/// would not move its modification time.
const SETTLED: Duration = Duration::from_secs(3);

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
            dirs: Default::default(),
            kept: None,
        };
        vfs.cwd = vfs
            .canonical(&["System".to_owned()])
            .unwrap_or_else(|| vec!["System".to_owned()]);
        vfs
    }

    /// From here on what is in the game's tree and the layers counts as fixed: each of their folders is
    /// read from the disk once, and then neither what is there nor what is missing is asked for again.
    /// For the time the game runs. `RS3_VFS_KEEP=0` leaves it off.
    ///
    /// A new file of the player's shows at once in lookups and listings. Opens have a rule of their own, older than
    /// this: one the game tried to read and that was missing stays missing until the game changes a file.
    pub fn keep_trees(mut self) -> Self {
        if std::env::var_os("RS3_VFS_KEEP").is_none_or(|v| v != "0") {
            self.kept = Some(Arc::new(Kept::new(self.layers.len())));
        }
        self
    }

    /// What was listed or kept goes: other rules hold for it now.
    fn forget_kept(&mut self) {
        self.dirs = Default::default();
        self.kept = self.kept.take().map(|_| Arc::new(Kept::new(self.layers.len())));
    }

    /// Hides `hidden` game paths: lowercase, `/`-separated and relative to the game root
    /// (e.g. `mods/zombies.mod`, `system/d3d8.dll`), matched case-insensitively. Only the game
    /// tree is affected: lookups fall through as if the game lacked the path, and listings
    /// leave it out unless a layer or the overlay has it. A hidden directory hides everything
    /// under it. Keys are normalised first (lowercase, `\` to `/`, no leading or trailing `/`).
    pub fn with_hidden_game(mut self, hidden: HashSet<String>) -> Self {
        self.forget_kept();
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
        self.forget_kept();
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
    fn resolve_tree(&self, base: &Path, origin: Origin, comps: &[String]) -> Option<Found> {
        if origin == Origin::Game && self.game_hides(comps) {
            return None;
        }
        self.look_in(base, origin, comps)
    }

    /// [`resolve_in`] for one of the trees, from what is kept of it.
    fn look_in(&self, base: &Path, origin: Origin, comps: &[String]) -> Option<Found> {
        let found = |path, dir| Some(Found { path, origin, dir });
        let Some(kept) = &self.kept else { return found(resolve_in(base, comps)?, None) };
        let tree = match origin {
            Origin::Game => 0,
            Origin::Layer(i) => i + 1,
            Origin::Overlay => {
                let exact = base.join(comps.iter().collect::<PathBuf>());
                return match ask::kind(&exact) {
                    There::Is(dir) => found(exact, Some(dir)),
                    There::No if comps.iter().all(|c| kept::is_plain(c)) => None,
                    There::No | There::Unsure => found(walk_in(base, comps)?, None),
                };
            }
        };
        match kept.find(tree, base, comps) {
            Answer::Is(path, dir) => found(path, Some(dir)),
            Answer::Missing => None,
            Answer::Ask => found(resolve_in(base, comps)?, None),
        }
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
        if !self.join_existing(&comps).is_some_and(|f| f.is_dir()) {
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
        self.find(guest_path).map(|f| (f.path, f.origin))
    }

    /// Where `guest_path` is read from, and whether it is a folder.
    pub fn find(&self, guest_path: &str) -> Option<Found> {
        let comps = self.components(guest_path)?;
        self.join_existing(&comps)
    }

    /// The error a failed open of a missing `guest_path` reports: `ERROR_FILE_NOT_FOUND` when
    /// its directory exists, else `ERROR_PATH_NOT_FOUND`.
    pub fn missing_error(&self, guest_path: &str) -> Win32Error {
        let parent_exists = self.components(guest_path).is_some_and(|comps| {
            let parent = &comps[..comps.len().saturating_sub(1)];
            self.join_existing(parent).is_some_and(|f| f.is_dir())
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
        if !self.join_existing(&parent).is_some_and(|f| f.is_dir()) {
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
                .any(|(base, origin)| self.resolve_tree(base, origin, &full).is_some_and(|f| f.is_dir()))
        {
            return Err(Win32Error::ACCESS_DENIED);
        }
        std::fs::create_dir_all(&out_dir).map_err(|_| Win32Error::ACCESS_DENIED)?;
        if copy
            && !target.exists()
            && let Some(src) = self.join_existing(&full)
            && src.path.is_file()
        {
            std::fs::copy(&src.path, &target).map_err(|_| Win32Error::ACCESS_DENIED)?;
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
    ///
    /// The listing is kept until the guest changes a file or one of the trees' folders changes: the game looks for a
    /// missing package in every folder of its paths, again and again, and reads each of them whole. The sizes and times
    /// of the game's and the mods' files are kept with it, those of the overlay's are not.
    pub fn read_dir(&self, guest_dir: &str) -> Option<Listing> {
        self.listing_of(guest_dir, false)
    }

    /// [`Vfs::read_dir`] for a search that wants the size and time of many entries. On Windows the disk's listing brings
    /// them along, so a folder that the overlay has too is read from the disk there.
    pub fn read_dir_sizes(&self, guest_dir: &str) -> Option<Listing> {
        self.listing_of(guest_dir, true)
    }

    fn listing_of(&self, guest_dir: &str, sizes: bool) -> Option<Listing> {
        let comps = self.components(guest_dir)?;
        if let Some(kept) = &self.kept {
            return self.listing_over(kept, comps);
        }
        if !self.join_existing(&comps)?.is_dir() {
            return None;
        }
        let dirs: Vec<(PathBuf, Origin)> = self
            .trees()
            .filter_map(|(base, origin)| Some((self.resolve_tree(base, origin, &comps)?.path, origin)))
            .collect();
        // Read before the listing: a change during it moves them, and the next call lists again.
        let generation = self.generation();
        let times: Option<Vec<SystemTime>> =
            dirs.iter().map(|(d, _)| ask::facts(d)?.modified().ok()).collect();
        let read = sizes && cfg!(windows) && dirs.iter().any(|(_, o)| *o == Origin::Overlay);
        if !read
            && let Some(times) = &times
            && let Some(kept) = self.kept(&comps, generation, &dirs, times)
        {
            return Some(kept);
        }
        let now = SystemTime::now();
        let (entries, links, mut keep) = self.list(&comps, &dirs);
        let listed: Listing = Arc::new(entries.into_iter().map(|e| e.1).collect());
        let settled = |t: &SystemTime| now.duration_since(*t).is_ok_and(|age| age > SETTLED);
        keep &= times.as_ref().is_some_and(|t| t.iter().all(settled));
        if let Ok(mut c) = self.dirs.lock() {
            if keep {
                let from = dirs.into_iter().map(|(d, _)| d).zip(times.unwrap_or_default()).collect();
                // The guest's own files change without the folder: they are asked for again from now on.
                let entries = if listed.iter().any(|e| !e.fixed && e.listed.get().is_some()) {
                    let again = |e: &DirEntry| match e.fixed {
                        true => e.clone(),
                        false => DirEntry { listed: OnceLock::new(), ..e.clone() },
                    };
                    Arc::new(listed.iter().map(|e| Arc::new(again(e))).collect())
                } else {
                    listed.clone()
                };
                c.insert(comps, Listed { generation, from, entries, links });
            } else {
                c.remove(&comps);
            }
        }
        Some(listed)
    }

    /// The listing of `comps` with the game's tree and the layers from what is kept of them: only the
    /// overlay's folder is read, each time.
    fn listing_over(&self, kept: &Kept, comps: Vec<String>) -> Option<Listing> {
        let found: Vec<Found> =
            self.trees().filter_map(|(base, origin)| self.resolve_tree(base, origin, &comps)).collect();
        let game_first = self.is_game_first(&comps);
        let first = found.iter().find(|f| !(game_first && matches!(f.origin, Origin::Layer(_))))?;
        if !first.is_dir() {
            return None;
        }
        let dirs = |own: bool| -> Vec<(PathBuf, Origin)> {
            let of = found.iter().filter(|f| (f.origin == Origin::Overlay) == own);
            of.map(|f| (f.path.clone(), f.origin)).collect()
        };
        let of = dirs(false);
        let from: Vec<PathBuf> = of.iter().map(|d| d.0.clone()).collect();
        // Not one that was asked for: a link on the way can lead elsewhere the next time.
        let known = !of.is_empty() && found.iter().all(|f| f.origin == Origin::Overlay || f.dir.is_some());
        let have = if known { kept.merged.lock().ok()?.get(&from).cloned() } else { None };
        let below = have.unwrap_or_else(|| {
            let (entries, links, keep) = self.list(&comps, &of);
            let new = Arc::new((entries, links));
            if known && keep && let Ok(mut m) = kept.merged.lock() {
                m.insert(from, new.clone());
            }
            new
        });
        let (below, links) = &*below;
        let own = dirs(true);
        let own = if own.is_empty() { Merged::new() } else { self.list(&comps, &own).0 };
        // Two sorted lists into one: the overlay's entry wins.
        let mut out = Vec::with_capacity(below.len() + own.len());
        let mut own = own.into_iter().peekable();
        for (i, (key, e)) in below.iter().enumerate() {
            while let Some((_, mine)) = own.next_if(|(k, _)| k < key) {
                out.push(mine);
            }
            if let Some((_, mine)) = own.next_if(|(k, _)| k == key) {
                out.push(mine);
                continue;
            }
            // Where a link leads can have changed.
            if links.contains(&i) && ask::is_dir(&e.host_path) != e.is_dir {
                out.push(Arc::new(DirEntry { is_dir: !e.is_dir, ..(**e).clone() }));
            } else {
                out.push(e.clone());
            }
        }
        out.extend(own.map(|(_, mine)| mine));
        Some(Arc::new(out))
    }

    /// The listing of `comps` that was kept, when nothing has changed since.
    fn kept(
        &self,
        comps: &[String],
        generation: u64,
        dirs: &[(PathBuf, Origin)],
        times: &[SystemTime],
    ) -> Option<Listing> {
        let (entries, links) = {
            let c = self.dirs.lock().ok()?;
            let l = c.get(comps)?;
            let same = l.generation == generation
                && l.from.len() == dirs.len()
                && l.from.iter().zip(dirs).zip(times).all(|(((d, t), (dir, _)), time)| d == dir && t == time);
            if !same {
                return None;
            }
            (l.entries.clone(), l.links.clone())
        };
        if links.iter().all(|&i| entries[i].is_dir == ask::is_dir(&entries[i].host_path)) {
            return Some(entries);
        }
        let mut entries = (*entries).clone();
        for i in links {
            let is_dir = ask::is_dir(&entries[i].host_path);
            entries[i] = Arc::new(DirEntry { is_dir, ..(*entries[i]).clone() });
        }
        Some(Arc::new(entries))
    }

    /// Lists `comps` in `dirs`, its folders in the trees that have it. Gives the entries with their uppercase names, which of them are links, and
    /// whether the folders' modification times tell of every change to the listing.
    fn list(&self, comps: &[String], dirs: &[(PathBuf, Origin)]) -> (Merged, Vec<usize>, bool) {
        // Through a link of the game tree, what is hidden goes by where the link leads.
        let mut keep = self.hidden.is_empty() || self.game_links.0.is_empty();
        let mut entries: BTreeMap<String, (DirEntry, bool)> = BTreeMap::new();
        for (tree_dir, origin) in dirs {
            let origin = *origin;
            let Ok(rd) = ask::list(tree_dir) else {
                keep = false;
                continue;
            };
            // The directory itself is not hidden (it resolved), so only each entry's own key
            // can be: the parent's key is built once.
            let checks = origin == Origin::Game && !self.hidden.is_empty();
            let parent_key = if checks { comps.iter().map(|c| c.to_ascii_lowercase()).collect::<Vec<_>>().join("/") } else { String::new() };
            let mut key = String::new();
            for e in rd {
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
                        let mut child = comps.to_vec();
                        child.push(name.clone());
                        if self.link_hides(&child) {
                            continue;
                        }
                    }
                }
                if matches!(origin, Origin::Layer(_)) && !self.game_first.is_empty() {
                    let mut child = comps.to_vec();
                    child.push(name.clone());
                    if self.is_game_first(&child) {
                        continue;
                    }
                }
                let path = e.path();
                // The listing knows, except where a link leads.
                let own = e.file_type().ok().filter(|t| !t.is_symlink());
                // A file that wins over the layers' only while its link leads somewhere.
                keep &= own.is_some() || origin != Origin::Game || self.game_first.is_empty();
                entries
                    .entry(name.to_uppercase())
                    .or_insert_with(|| {
                        let entry = DirEntry {
                            is_dir: own.map_or_else(|| ask::is_dir(&path), |t| t.is_dir()),
                            // On Linux this would be one more call for each entry.
                            listed: match own.filter(|_| cfg!(windows)).and_then(|_| e.metadata().ok()) {
                                Some(m) => m.into(),
                                None => OnceLock::new(),
                            },
                            fixed: own.is_some() && origin != Origin::Overlay,
                            name,
                            host_path: path,
                        };
                        (entry, own.is_none())
                    });
            }
        }
        let links = entries.values().enumerate().filter(|(_, e)| e.1).map(|(i, _)| i).collect();
        (entries.into_iter().map(|(k, e)| (k, Arc::new(e.0))).collect(), links, keep)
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
                if self.kept.is_some() && origin != Origin::Overlay {
                    let found = self.look_in(base, origin, &out)?;
                    return Some(found.path.file_name()?.to_string_lossy().into_owned());
                }
                find_name(&resolve_in(base, &out[..out.len() - 1])?, c)
            })?;
            *out.last_mut().expect("pushed above") = name;
        }
        Some(out)
    }

    /// The host path and tree of the first tree that has `comps` (any spelling).
    fn join_existing(&self, comps: &[String]) -> Option<Found> {
        ask::timed(Ask::Lookup, || {
            let game_first = self.is_game_first(comps);
            self.trees()
                .filter(|(_, origin)| !(game_first && matches!(origin, Origin::Layer(_))))
                .find_map(|(base, origin)| self.resolve_tree(base, origin, comps))
        })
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
    if ask::exists(&exact) {
        return Some(exact);
    }
    walk_in(base, comps)
}

/// [`resolve_in`] for a path that is not there as spelled. Then `base` itself has no other spelling.
fn walk_in(base: &Path, comps: &[String]) -> Option<PathBuf> {
    if comps.is_empty() {
        return None;
    }
    let mut dir = base.to_path_buf();
    for c in comps {
        dir = dir.join(find_name(&dir, c)?);
    }
    Some(dir)
}

/// The entry of `dir` named `name` (ASCII case-insensitive), exact match first.
fn find_name(dir: &Path, name: &str) -> Option<String> {
    if ask::exists(&dir.join(name)) {
        return Some(name.to_owned());
    }
    listing(dir)?.get(&name.to_ascii_lowercase()).cloned()
}

/// `dir`'s entries by lowercase name, cached while the directory's modification time stays
/// the same (adding, removing or renaming an entry changes it). Listing a directory on every
/// lookup of a name that isn't spelled as on disk was over 2% of an in-mission frame.
type NamesAt = (
    std::time::SystemTime,
    std::sync::Arc<std::collections::HashMap<String, String>>,
);

static LISTINGS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, NamesAt>>> =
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
    const CACHE: &std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, NamesAt>>> = &LISTINGS;
    let mtime = ask::facts(dir)?.modified().ok()?;
    if let Some((t, l)) = CACHE.lock().ok()?.get(dir)
        && *t == mtime
    {
        return Some(l.clone());
    }
    let l: HashMap<String, String> = ask::list(dir)
        .ok()?
        .into_iter()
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
        assert!(entry.listed.get().is_some(), "from the listing, without a second look at the disk");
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
            vfs.read_dir(r"C:\RS3\System").unwrap().iter().map(|e| e.name.clone()).collect();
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
            vfs.read_dir(r"C:\RS3\Mods").unwrap().iter().map(|e| e.name.clone()).collect();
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
        let listed = vfs.read_dir(r"C:\RS3\System").unwrap();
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
        assert_eq!(vfs.read_dir(r"C:\RS3\Mods"), Some(Arc::new(Vec::new())));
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
        let names: Vec<String> = vfs.read_dir(r"C:\RS3\Mods2").unwrap().iter().map(|e| e.name.clone()).collect();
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
        let text = |e: &Arc<DirEntry>| (e.name.to_lowercase(), std::fs::read_to_string(&e.host_path).unwrap());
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

#[cfg(test)]
mod kept_tests {
    use super::*;

    /// The trees of one test: a game, a layer and an overlay with a `Mods` folder each.
    struct Trees {
        root: PathBuf,
        vfs: Vfs,
    }

    impl Drop for Trees {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const TREES: [&str; 3] = ["game", "layer", "overlay"];

    fn trees(tag: &str, files: &[&str]) -> Trees {
        let root = std::env::temp_dir().join(format!("rs3-vfs-kept-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for t in TREES {
            std::fs::create_dir_all(root.join(t).join("Mods")).unwrap();
            std::fs::create_dir_all(root.join(t).join("System")).unwrap();
        }
        for f in files {
            std::fs::write(root.join(f), f).unwrap();
        }
        let at = |t: &str| root.join(t);
        let vfs = Vfs::with_layers(at("game"), &[at("layer")], at("overlay"));
        Trees { root, vfs }
    }

    impl Trees {
        /// Sets the `Mods` folders' times to one and the same moment long ago: only what the test does tells of a
        /// change. Windows opens no folder for this, and there the listings of this test are not kept.
        fn settle(&self) {
            let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            for t in TREES {
                let dir = self.root.join(t).join("Mods");
                if cfg!(unix) && dir.is_dir() {
                    std::fs::File::open(dir).unwrap().set_modified(then).unwrap();
                }
            }
        }

        fn list(&self) -> Listing {
            self.vfs.read_dir(r"C:\RS3\Mods").unwrap()
        }

        fn names(&self) -> Vec<String> {
            self.list().iter().map(|e| e.name.clone()).collect()
        }

        /// Settles the folders and has their listing kept.
        fn keep(&self) {
            self.settle();
            let (a, b) = (self.list(), self.list());
            assert_eq!(Arc::ptr_eq(&a, &b), cfg!(unix), "the second is the first");
            assert_eq!(a, Vfs { dirs: Default::default(), ..self.vfs.clone() }.read_dir_sizes(r"C:\RS3\Mods").unwrap());
        }
    }

    #[test]
    fn what_the_guest_changes_is_seen_at_once() {
        let t = trees("guest", &["game/Mods/b.mod"]);
        t.keep();
        let new = t.vfs.resolve_write(r"C:\RS3\Mods\a.mod").unwrap();
        std::fs::write(new, "a").unwrap();
        // The folder's time does not tell: the guest's own change does.
        t.settle();
        assert_eq!(t.names(), ["a.mod", "b.mod"]);
        t.keep();
        t.vfs.rename(r"C:\RS3\Mods\a.mod", r"C:\RS3\Mods\c.mod").unwrap();
        t.settle();
        assert_eq!(t.names(), ["b.mod", "c.mod"]);
        t.keep();
        t.vfs.delete_file(r"C:\RS3\Mods\c.mod").unwrap();
        t.settle();
        assert_eq!(t.names(), ["b.mod"]);
        t.keep();
        t.vfs.create_dir(r"C:\RS3\Mods\New").unwrap();
        t.settle();
        assert_eq!(t.names(), ["b.mod", "New"]);
        t.keep();
        t.vfs.remove_dir(r"C:\RS3\Mods\New").unwrap();
        t.settle();
        assert_eq!(t.names(), ["b.mod"]);
    }

    #[test]
    fn what_changes_on_the_disk_is_seen_too() {
        let t = trees("disk", &["game/Mods/b.mod"]);
        let layer = t.root.join("layer/Mods");
        t.keep();
        std::fs::write(layer.join("a.mod"), "a").unwrap();
        assert_eq!(t.names(), ["a.mod", "b.mod"]);
        t.keep();
        std::fs::rename(layer.join("a.mod"), layer.join("c.mod")).unwrap();
        assert_eq!(t.names(), ["b.mod", "c.mod"]);
        t.keep();
        std::fs::remove_file(layer.join("c.mod")).unwrap();
        assert_eq!(t.names(), ["b.mod"]);
        // A folder that a tree did not have, or has no more.
        t.keep();
        std::fs::remove_dir(&layer).unwrap();
        assert_eq!(t.names(), ["b.mod"]);
        t.keep();
        std::fs::create_dir(&layer).unwrap();
        std::fs::write(layer.join("d.mod"), "d").unwrap();
        t.settle();
        assert_eq!(t.names(), ["b.mod", "d.mod"]);
    }

    #[test]
    fn a_folder_that_has_just_changed_is_not_kept() {
        let t = trees("new", &["game/Mods/b.mod"]);
        t.settle();
        let layer = t.root.join("layer/Mods");
        std::fs::write(layer.join("a.mod"), "a").unwrap();
        assert!(!Arc::ptr_eq(&t.list(), &t.list()), "a change in the same tick would not be seen");
    }

    #[test]
    fn hidden_files_the_order_and_the_winning_layer_stay() {
        let mut t = trees("hidden", &[
            "game/Mods/Zombies.mod",
            "game/Mods/b.mod",
            "game/Mods/C.mod",
            "game/Mods/first.mod",
            "layer/Mods/B.MOD",
            "layer/Mods/first.mod",
            "layer/Mods/a_x.mod",
            "overlay/Mods/c.mod",
        ]);
        let set = |k: &str| HashSet::from([k.to_owned()]);
        t.vfs = t.vfs.clone().with_hidden_game(set("mods/zombies.mod")).with_game_first(set("mods/first.mod"));
        t.keep();
        let kept: Vec<(String, PathBuf)> = t.list().iter().map(|e| (e.name.clone(), e.host_path.clone())).collect();
        let at = |name: &str, tree: &str| (name.to_owned(), t.root.join(tree).join("Mods").join(name));
        let want = [at("a_x.mod", "layer"), at("B.MOD", "layer"), at("c.mod", "overlay"), at("first.mod", "game")];
        assert_eq!(kept, want);
        // The same trees with nothing hidden do not share what was kept.
        let open = t.vfs.clone().with_hidden_game(HashSet::new());
        assert!(open.read_dir(r"C:\RS3\Mods").unwrap().iter().any(|e| e.name == "Zombies.mod"));
        assert_eq!(t.list().len(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_link_is_looked_at_again() {
        let t = trees("link", &[]);
        let to = t.root.join("to");
        std::os::unix::fs::symlink(&to, t.root.join("game/Mods/link")).unwrap();
        t.settle();
        assert!(!t.list()[0].is_dir);
        std::fs::create_dir(&to).unwrap();
        assert!(t.list()[0].is_dir);
    }

    /// The guest changes its own files without a change to the folder. The game's and a mod's it cannot change.
    #[test]
    fn a_kept_listing_has_the_size_a_file_of_the_guest_has_now() {
        let t = trees("size", &["game/Mods/a.mod", "overlay/Mods/b.mod"]);
        let sizes = |t: &Trees| -> Vec<u64> { t.list().iter().map(|e| e.metadata().unwrap().len()).collect() };
        t.keep();
        assert_eq!(sizes(&t), [15, 18]);
        for f in ["game/Mods/a.mod", "overlay/Mods/b.mod"] {
            std::fs::write(t.root.join(f), "twelve bytes").unwrap();
        }
        assert_eq!(sizes(&t)[1], 12);
        if cfg!(unix) {
            assert_eq!(sizes(&t)[0], 15, "asked for once");
        }
        std::fs::write(t.root.join("layer/Mods/c.mod"), "new").unwrap();
        assert_eq!(sizes(&t), [12, 12, 3], "with the folder's next change");
    }
}

#[cfg(test)]
mod kept_tree_tests {
    use super::*;

    struct Trees {
        root: PathBuf,
        /// The same trees, asked at every lookup and kept.
        asking: Vfs,
        kept: Vfs,
    }

    impl Drop for Trees {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const FILES: &[&str] = &[
        "game/System/Core.dll",
        "game/System/Hud.u",
        "game/System/user.ini",
        "game/Mods/Zombies.mod",
        "game/Mods/Zombies/System/z.u",
        "game/Mods/b.mod",
        "game/Maps/Alpines.rsm",
        "low/system/HUD.U",
        "low/Mods/B.MOD",
        "low/Mods/Pack/System/Pack.u",
        "low/Textures/T\u{e9}l\u{e9}.utx",
        "high/SYSTEM/core.dll",
        "high/SYSTEM/hud.u",
        "high/Mods/pack/System/pack.ini",
        "high/Mods/long name here.mod",
        "high/Maps",
        "overlay/System/USER.INI",
        "overlay/Save/Plan/a.pln",
    ];

    fn trees(tag: &str) -> Trees {
        let root = std::env::temp_dir().join(format!("rs3-vfs-trees-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in FILES {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f).unwrap();
        }
        let at = |t: &str| root.join(t);
        // A layer whose folder is not there any more as well.
        let asking = Vfs::with_layers(at("game"), &[at("low"), at("gone"), at("high")], at("overlay"));
        let kept = asking.clone().keep_trees();
        assert!(kept.kept.is_some(), "RS3_VFS_KEEP is set to 0");
        Trees { root, asking, kept }
    }

    /// `p` to compare: on Windows a kept path is spelled as on the disk and one that was asked for as it was asked,
    /// which there is the same file.
    fn same_file(p: impl AsRef<Path>) -> String {
        let p = p.as_ref().to_str().unwrap();
        if cfg!(windows) { p.to_lowercase() } else { p.to_owned() }
    }

    impl Trees {
        fn hidden(tag: &str) -> Trees {
            let mut t = trees(tag);
            let set = |k: &[&str]| k.iter().map(|k| (*k).to_owned()).collect::<HashSet<_>>();
            for v in [&mut t.asking, &mut t.kept] {
                *v = v.clone().with_hidden_game(set(&["mods/zombies.mod", "mods/zombies", "maps/alpines.rsm"])).with_game_first(set(&["system/hud.u"]));
            }
            t
        }

        /// Every answer of the two is the same, twice.
        fn same(&self) {
            let mut paths: Vec<String> = Vec::new();
            for f in FILES {
                let guest = f.split_once('/').unwrap().1.replace('/', "\\");
                for p in [guest.clone(), guest.to_uppercase(), guest.to_lowercase(), format!("{guest}x"), format!("{guest}\\below"), format!("{guest}.")] {
                    let dir = p.rsplit_once('\\').map_or(String::new(), |(d, _)| d.to_owned());
                    paths.extend([p, dir]);
                }
            }
            paths.extend(["", "gone", "Nowhere\\x.u", "Mods\\..\\System", "System\\Core~1.dll", "Mods\\link", "Mods\\link\\in.u"].map(str::to_owned));
            for _ in 0..2 {
                for p in &paths {
                    let p = format!("{GUEST_ROOT}\\{p}");
                    let find = |v: &Vfs| v.find(&p).map(|f| (f.is_dir(), same_file(f.path), f.origin));
                    assert_eq!(find(&self.kept), find(&self.asking), "{p}");
                    assert_eq!(self.kept.canonical_path(&p).map(same_file), self.asking.canonical_path(&p).map(same_file), "{p}");
                    assert_eq!(self.kept.missing_error(&p), self.asking.missing_error(&p), "{p}");
                    assert_eq!(self.kept.in_game(&p), self.asking.in_game(&p), "{p}");
                    let entry = |e: &DirEntry| (e.name.clone(), same_file(&e.host_path), e.is_dir);
                    // Windows brings a folder's time in its parent's listing up to date a little later: two listings may differ.
                    let time = |m: &std::fs::Metadata| (!cfg!(windows) || m.is_file()).then(|| m.modified().unwrap());
                    let facts = |l: Option<Listing>| l.map(|l| l.iter().map(|e| (entry(e), e.metadata().map(|m| (m.is_dir(), m.len() * u64::from(m.is_file()), time(&m))))).collect::<Vec<_>>());
                    assert_eq!(facts(self.kept.read_dir(&p)), facts(self.asking.read_dir(&p)), "{p}");
                    assert_eq!(facts(self.kept.read_dir_sizes(&p)), facts(self.asking.read_dir_sizes(&p)), "{p}");
                }
            }
        }
    }

    #[test]
    fn the_kept_trees_give_the_same_answers() {
        trees("same").same();
        Trees::hidden("same-hidden").same();
        let t = Trees::hidden("order");
        let at = |p: &str| t.kept.find(&format!("{GUEST_ROOT}\\{p}")).map(|f| f.origin);
        assert_eq!(at("system\\core.dll"), Some(Origin::Layer(2)), "the last layer");
        assert_eq!(at("system\\HUD.u"), Some(Origin::Game), "the game's own wins");
        assert_eq!(at("System\\user.ini"), Some(Origin::Overlay));
        assert_eq!(at("Mods\\Zombies.mod"), None, "hidden");
        assert_eq!(at("Mods\\Zombies\\System\\z.u"), None);
        assert_eq!(at("Mods\\b.mod"), Some(Origin::Layer(0)));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_kept_tree_is_followed_each_time() {
        let t = trees("links");
        let to = t.root.join("to");
        std::os::unix::fs::symlink(&to, t.root.join("high/Mods/link")).unwrap();
        let at = |p: &str| t.kept.find(&format!("{GUEST_ROOT}\\Mods\\{p}")).map(|f| f.is_dir());
        let listed = || t.kept.read_dir(r"C:\RS3\Mods").unwrap().iter().find(|e| e.name == "link").map(|e| e.is_dir);
        t.same();
        assert_eq!((at("link"), listed()), (Some(false), Some(false)), "it leads nowhere, and is there");
        std::fs::create_dir(&to).unwrap();
        std::fs::write(to.join("in.u"), "in").unwrap();
        assert_eq!((at("link"), listed()), (Some(true), Some(true)));
        assert_eq!(at("link\\IN.u"), Some(false));
        t.same();
        // What is in there can change without a change in the kept tree, and so can where it leads.
        let below = |v: &Vfs| v.read_dir(r"C:\RS3\Mods\link").unwrap().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(below(&t.kept), ["in.u"]);
        std::fs::write(to.join("later.u"), "in").unwrap();
        assert_eq!(below(&t.kept), ["in.u", "later.u"]);
        assert_eq!(below(&t.kept), below(&t.asking));
    }

    #[test]
    fn a_kept_listing_is_there_once_however_the_folder_is_spelled() {
        let t = trees("spelled");
        let kept = || t.kept.kept.as_ref().unwrap().merged.lock().unwrap().len();
        let all = [r"C:\RS3\Mods", r"C:\RS3\MODS", r"C:\rs3\mods", r"C:\RS3\System\..\mOdS", r"C:\RS3\Mods\"].map(|p| t.kept.read_dir(p).unwrap());
        assert!(all.iter().all(|l| *l == all[0]));
        assert_eq!(kept(), 1);
        // Only the player has it: nothing to keep.
        for p in [r"C:\RS3\Save", r"C:\RS3\SAVE\Plan"] {
            assert_eq!(t.kept.read_dir(p).unwrap().len(), 1);
        }
        assert!(t.kept.read_dir(r"C:\RS3\Nowhere").is_none());
        assert_eq!(kept(), 1);
    }

    #[test]
    fn the_root_is_a_folder_before_the_player_has_one() {
        let t = trees("root");
        std::fs::remove_dir_all(t.root.join("overlay")).unwrap();
        for v in [&t.asking, &t.kept] {
            assert!(v.find(GUEST_ROOT).is_some_and(|f| f.is_dir()));
            assert!(v.read_dir(GUEST_ROOT).unwrap().iter().any(|e| e.name.eq_ignore_ascii_case("System")));
        }
        t.same();
    }

    /// The questions about the game and the layers since the last call, on this thread.
    fn asked(t: &Trees) -> Vec<PathBuf> {
        let all = ask::ASKED.take();
        all.into_iter().filter(|p| !p.starts_with(t.root.join("overlay"))).collect()
    }

    #[test]
    fn a_second_lookup_asks_nothing_of_the_kept_trees() {
        let t = Trees::hidden("count");
        let all = |v: &Vfs| {
            for f in FILES {
                let guest = f.split_once('/').unwrap().1.replace('/', "\\").to_uppercase();
                for p in [guest.clone(), format!("{guest}x")] {
                    let p = format!("{GUEST_ROOT}\\{p}");
                    if p.is_ascii() {
                        v.find(&p).map(|f| f.is_dir());
                        v.missing_error(&p);
                    }
                }
            }
            for dir in ["System", "mods", "Maps", "Nowhere", "Mods\\Pack\\System"] {
                for l in [v.read_dir(&format!("{GUEST_ROOT}\\{dir}")), v.read_dir_sizes(&format!("{GUEST_ROOT}\\{dir}"))].into_iter().flatten() {
                    l.iter().filter(|e| !e.host_path.starts_with(t.root.join("overlay"))).for_each(|e| assert!(e.metadata().is_some()));
                }
            }
        };
        all(&t.kept);
        let first = asked(&t);
        all(&t.kept);
        assert_eq!(asked(&t), Vec::<PathBuf>::new(), "asked again (the first time {})", first.len());
        // The player's folder is asked for once at the most: is it there, and what is in it.
        t.kept.read_dir_sizes(r"C:\RS3\System");
        assert_eq!(ask::ASKED.take().len(), 2);
        t.kept.find(r"C:\RS3\System\Core.dll");
        assert!(!cfg!(windows) || ask::ASKED.take().len() == 1);
        ask::ASKED.take();
        all(&t.asking);
        assert!(asked(&t).len() > 100, "without keeping");
    }

    #[test]
    fn the_players_own_files_are_seen_at_once_whoever_writes_them() {
        let t = trees("own");
        let (own, dir) = (t.root.join("overlay"), r"C:\RS3\Mods");
        let names = || t.kept.read_dir(dir).unwrap().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        let before = names();
        assert!(t.kept.resolve_read(r"C:\RS3\Mods\new.mod").is_none());
        // Another program, in a folder the player did not have.
        std::fs::create_dir(own.join("Mods")).unwrap();
        std::fs::write(own.join("Mods/New.mod"), "12345").unwrap();
        assert!(t.kept.resolve_read(r"C:\RS3\Mods\New.mod").is_some());
        assert_eq!(names().len(), before.len() + 1);
        std::fs::write(own.join("Mods/New.mod"), "1234567").unwrap();
        let size = |n: &str| t.kept.read_dir_sizes(dir).unwrap().iter().find(|e| e.name.eq_ignore_ascii_case(n)).unwrap().metadata().unwrap().len();
        assert_eq!(size("new.mod"), 7);
        // The game: its write goes to the overlay and hides the layer's file.
        let to = t.kept.resolve_write(r"C:\RS3\Mods\b.mod").unwrap();
        std::fs::write(&to, "mine").unwrap();
        assert_eq!((size("b.mod"), to.starts_with(&own)), (4, true));
        t.kept.delete_file(r"C:\RS3\Mods\New.mod").unwrap();
        assert_eq!(names(), before);
        t.kept.create_dir(r"C:\RS3\Mods\Folder").unwrap();
        t.kept.rename(r"C:\RS3\Mods\Folder", r"C:\RS3\Mods\Folder2").unwrap();
        assert!(names().iter().any(|n| n == "Folder2"));
    }

    #[test]
    fn a_tree_that_is_kept_is_as_it_was_and_the_others_are_asked() {
        let t = trees("fixed");
        let new = t.root.join("low/Mods/late.mod");
        assert!(t.kept.resolve_read(r"C:\RS3\Mods\late.mod").is_none());
        std::fs::write(new, "late").unwrap();
        assert!(t.kept.resolve_read(r"C:\RS3\Mods\late.mod").is_none());
        assert!(t.asking.resolve_read(r"C:\RS3\Mods\late.mod").is_some());
        assert!(t.asking.clone().keep_trees().resolve_read(r"C:\RS3\Mods\late.mod").is_some(), "at the next start");
    }
}
