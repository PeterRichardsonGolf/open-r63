//! What first-start setup remembers between launches: `<data>/setup.json`. It holds the game
//! folder, the game paths hidden from every profile, whether vanilla can run, and a cache of the
//! last scan (each file's size and modified time) so a launch can tell cheaply whether the folder
//! changed since setup.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Size and modified time (seconds since the epoch, 0 when unreadable) of every file of the game
/// folder, by its path relative to the folder with `/`, in the case it has on disk.
pub type Scan = BTreeMap<String, (u64, i64)>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SetupState {
    pub game_dir: PathBuf,
    /// Game paths no profile sees (lowercase, `/`, relative to the game folder).
    #[serde(default)]
    pub hidden_game_paths: Vec<String>,
    #[serde(default)]
    pub scan: Scan,
    /// The vanilla profile can run from the game folder.
    #[serde(default)]
    pub vanilla_ready: bool,
    /// Look for a newer release at each launch.
    #[serde(default = "yes")]
    pub update_check: bool,
    /// The player said they ran Steam's "Verify integrity of game files" for this folder.
    #[serde(default)]
    pub verify_confirmed: bool,
    /// Pack folders the player chose not to import; they are not offered again.
    #[serde(default)]
    pub declined_packs: Vec<PathBuf>,
    /// The `Save/` folders each profile setup made fills its overlay from, in order. Every run
    /// copies the files still missing from them again (never replacing one).
    #[serde(default)]
    pub save_sources: BTreeMap<String, Vec<PathBuf>>,
    /// The layers setup's imports wrote (lowercase): a refresh drops these from a profile it
    /// replaces and keeps the rest (layers the player added).
    #[serde(default)]
    pub setup_layers: std::collections::BTreeSet<String>,
    /// The mod's own layer of each profile setup made (lowercase). A profile that is not there
    /// any more was renamed or removed by the player, and setup does not make it again.
    #[serde(default)]
    pub made_layers: std::collections::BTreeSet<String>,
    /// The first setup of this folder was stopped or failed on the way.
    #[serde(default)]
    pub unfinished: bool,
    /// The profile the player last played from the launcher.
    #[serde(default)]
    pub last_profile: Option<String>,
    /// What a later release wrote there. It is kept, so that going back one release loses nothing.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

fn yes() -> bool {
    true
}

/// One change of the file at a time. Several threads of the launcher make them.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SetupState {
    /// A state for `game_dir` with nothing set up yet.
    pub fn new(game_dir: PathBuf) -> Self {
        Self {
            game_dir,
            hidden_game_paths: Vec::new(),
            scan: Scan::new(),
            vanilla_ready: false,
            update_check: true,
            verify_confirmed: false,
            declined_packs: Vec::new(),
            save_sources: BTreeMap::new(),
            setup_layers: Default::default(),
            made_layers: Default::default(),
            unfinished: false,
            last_profile: None,
            other: Default::default(),
        }
    }

    /// Where the state lives in the data folder.
    pub fn path(data: &Path) -> PathBuf {
        data.join("setup.json")
    }

    /// The saved state, or `None` when there is none or it cannot be read.
    pub fn load(data: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(Self::path(data)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Writes the state (under a temporary name first, so a cut-short write leaves the old one).
    /// It replaces all of it: a change of a state that is there goes through [`Self::update`].
    pub fn save(&self, data: &Path) -> io::Result<()> {
        let _one = one_at_a_time();
        self.write(data)
    }

    /// [`Self::save`] at the end of long work, with what the player set in the launcher meanwhile.
    pub(crate) fn save_after_work(&mut self, data: &Path) -> io::Result<()> {
        let _one = one_at_a_time();
        if let Some(now) = Self::load(data) {
            self.update_check = now.update_check;
        }
        self.write(data)
    }

    fn write(&self, data: &Path) -> io::Result<()> {
        std::fs::create_dir_all(data)?;
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        super::copy::write_whole(&Self::path(data), text.as_bytes())
    }

    /// Changes the state on the disk. No other change of this program can come between, so `change`
    /// has no slow work to do.
    pub fn update(data: &Path, change: impl FnOnce(&mut Self)) -> Result<(), String> {
        let _one = one_at_a_time();
        let mut s = Self::load(data).ok_or("Setup is not finished.")?;
        let before = s.clone();
        change(&mut s);
        if s == before {
            return Ok(());
        }
        s.write(data).map_err(|e| format!("{}: {e}", Self::path(data).display()))
    }

    /// The game folder's files differ from the last scan (a file added, removed, or with another
    /// size or modified time), or the folder cannot be read.
    pub fn folder_changed(&self) -> bool {
        !scan_folder(&self.game_dir).is_ok_and(|now| now == self.scan)
    }
}

/// Every regular file under `game` with its size and modified time. A link to a file counts as
/// that file (as setup's check reads it); links to folders are not followed.
pub fn scan_folder(game: &Path) -> io::Result<Scan> {
    let mut out = Scan::new();
    let mut todo = vec![(game.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = todo.pop() {
        for item in std::fs::read_dir(&dir)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let meta = std::fs::symlink_metadata(item.path())?;
            if meta.is_dir() {
                todo.push((item.path(), rel));
            } else if meta.is_file() {
                out.insert(rel, (meta.len(), mtime_secs(&meta)));
            } else if meta.file_type().is_symlink()
                && let Ok(target) = std::fs::metadata(item.path())
                && target.is_file()
            {
                out.insert(rel, (target.len(), mtime_secs(&target)));
            }
        }
    }
    Ok(out)
}

fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs() as i64,
        Ok(Err(before)) => -(before.duration().as_secs() as i64),
        Err(_) => 0,
    }
}

/// A game path as the hidden set keys it: lowercase, `/`, no leading or trailing `/`.
pub(crate) fn normalise_game_path(rel: &str) -> String {
    rel.replace('\\', "/").trim_matches('/').to_ascii_lowercase()
}

/// `p` without a Windows extended-length prefix (`\\?\C:\…` becomes `C:\…`, `\\?\UNC\host\…`
/// becomes `\\host\…`), as `canonicalize` returns it on Windows.
pub(crate) fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_state_round_trips_and_update_check_defaults_on() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(SetupState::load(dir.path()), None);
        let mut s = SetupState::new(PathBuf::from("/games/rs3"));
        s.hidden_game_paths = vec!["system/d3d8.dll".into()];
        s.scan.insert("System/Core.u".into(), (300, 1_700_000_000));
        s.vanilla_ready = true;
        s.last_profile = Some("overhaul".into());
        s.save(dir.path()).unwrap();
        assert_eq!(SetupState::load(dir.path()), Some(s));
        assert!(SetupState::new(PathBuf::new()).update_check);
    }

    #[test]
    fn an_older_or_newer_file_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let text = r#"{"game_dir": "/g", "a_later_field": 3}"#;
        fs::write(SetupState::path(dir.path()), text).unwrap();
        let s = SetupState::load(dir.path()).unwrap();
        assert_eq!(s.game_dir, PathBuf::from("/g"));
        assert!(s.update_check && !s.vanilla_ready && !s.verify_confirmed);
        assert_eq!(s.last_profile, None);
        // What a later release wrote there stays, also when this one writes the file.
        SetupState::update(dir.path(), |s| s.last_profile = Some("zombies".into())).unwrap();
        let text = fs::read_to_string(SetupState::path(dir.path())).unwrap();
        let now: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (&now["a_later_field"], &now["last_profile"]),
            (&3.into(), &"zombies".into()),
            "{text}"
        );
        fs::write(SetupState::path(dir.path()), "not json").unwrap();
        assert_eq!(SetupState::load(dir.path()), None);
    }

    #[test]
    fn folder_changed_sees_added_removed_and_resized_files() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        fs::create_dir_all(game.join("System")).unwrap();
        fs::write(game.join("System/Core.u"), "core").unwrap();
        let mut s = SetupState::new(game.clone());
        s.scan = scan_folder(&game).unwrap();
        assert_eq!(s.scan.keys().collect::<Vec<_>>(), ["System/Core.u"]);
        assert!(!s.folder_changed());
        fs::write(game.join("System/Core.u"), "core, longer").unwrap();
        assert!(s.folder_changed());
        s.scan = scan_folder(&game).unwrap();
        fs::remove_file(game.join("System/Core.u")).unwrap();
        assert!(s.folder_changed());
        s.game_dir = dir.path().join("gone");
        assert!(s.folder_changed());
    }

    #[test]
    fn verbatim_prefixes_are_stripped() {
        assert_eq!(strip_verbatim(Path::new(r"\\?\C:\Games\RS3")), PathBuf::from(r"C:\Games\RS3"));
        assert_eq!(strip_verbatim(Path::new(r"\\?\UNC\nas\games")), PathBuf::from(r"\\nas\games"));
        assert_eq!(strip_verbatim(Path::new("/games/rs3")), PathBuf::from("/games/rs3"));
    }

    #[test]
    fn hidden_paths_are_normalised() {
        assert_eq!(normalise_game_path(r"\System\D3D8.dll"), "system/d3d8.dll");
        assert_eq!(normalise_game_path("Mods/Zombies/"), "mods/zombies");
    }

    /// Several threads of the launcher write the state: nobody's change is lost.
    #[test]
    fn changes_of_the_state_at_the_same_time_are_all_kept() {
        let d = tempfile::tempdir().unwrap();
        SetupState::new("/game".into()).save(d.path()).unwrap();
        std::thread::scope(|s| {
            for t in 0..4 {
                let data = d.path();
                s.spawn(move || {
                    for i in 0..25 {
                        let _ = SetupState::update(data, |s| s.declined_packs.push(format!("/{t}/{i}").into()));
                    }
                });
            }
        });
        assert_eq!(SetupState::load(d.path()).unwrap().declined_packs.len(), 100);
        assert!(SetupState::update(&d.path().join("none"), |_| panic!("there is no state")).is_err());
        assert!(!d.path().join("none").exists());
    }
}
