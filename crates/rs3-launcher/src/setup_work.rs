//! What Setup has done on the disk, each [`Job`] on a thread of its own. Nothing of the window.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use rs3_launch::devenv::NotChosen;
use rs3_launch::launcher::log;
use rs3_launch::setup::check::{CheckError, check_game};
use rs3_launch::setup::copy::free_space;
use rs3_launch::setup::run::{
    self, Ask, Part, Preview, Progress, check_error_text, decline_pack, game_around, run_setup,
};
use rs3_launch::setup::steam::{find_installs, steam_roots};
use rs3_launch::setup::stocklist::StockList;

use crate::folder_pick::{self, Picked};
use crate::setup_flow::{Copied, Did, Found, Job, NoFolder, library_name};
use crate::single::{self, First};

/// How often the window hears of the copy.
const EVERY: Duration = Duration::from_millis(100);

/// What the jobs work with.
#[derive(Clone)]
pub struct Worker {
    pub data: PathBuf,
    pub stock: Arc<StockList>,
    /// Where Steam may be.
    pub roots: Vec<PathBuf>,
    /// Set to stop the copy.
    pub stop: Arc<AtomicBool>,
}

impl Worker {
    pub fn new(data: &Path) -> Self {
        Self {
            data: data.to_path_buf(),
            stock: Arc::new(StockList::load_builtin()),
            roots: steam_roots(|k| std::env::var_os(k)),
            stop: Arc::default(),
        }
    }

    /// Does the job and says what became of it.
    pub fn work(&self, job: Job, mut tell: impl FnMut(Did)) {
        match job {
            Job::Find => {
                let found = |i: rs3_launch::setup::steam::SteamInstall| Found {
                    name: library_name(&i.library),
                    dir: i.game_dir,
                };
                let found: Vec<Found> = find_installs(&self.roots).into_iter().map(found).collect();
                let dirs: Vec<PathBuf> = found.iter().map(|f| f.dir.clone()).collect();
                tell(Did::Found(found));
                for dir in dirs {
                    let version = check_game(&dir, &self.stock);
                    tell(Did::Version(dir, version));
                }
            }
            Job::Check(game) => {
                let look = self.look(&game, Part::Folder);
                let no_data = look.as_ref().ok().and_then(|_| {
                    outside_games(&self.data)
                        .and_then(|()| can_write(&self.data))
                        .err()
                });
                tell(Did::Checked { look, no_data });
            }
            Job::Space => tell(Did::Space(free_space(&self.data))),
            Job::Copy {
                game,
                pack,
                refresh,
            } => {
                let result = self.copy(&game, pack.as_deref(), refresh, &mut tell);
                tell(Did::Copied(result));
            }
            Job::CheckAgain(game) => {
                let again = run::check_again(&self.data, &self.stock);
                let look = || {
                    self.look(&game, Part::Folder)
                        .map_err(|e| check_error_text(&e))
                };
                tell(Did::CheckedAgain(again.and_then(|_| look())));
            }
            Job::LookAtPack { game, pack } => {
                let look = self.look(&game, Part::Pack(&pack));
                tell(Did::Pack(look.map_err(|e| match e {
                    CheckError::Unreadable(why) => why,
                    e => check_error_text(&e),
                })));
            }
            Job::Decline(pack) => {
                if let Err(e) = decline_pack(&self.data, &pack) {
                    log::say(format_args!("[launcher] {e}"));
                }
            }
            Job::AskSystem { title, start } => {
                tell(Did::Picked(ask_system(title, start.as_deref())));
            }
            Job::List(dir) => tell(Did::Listed(folder_pick::list(dir.as_deref()))),
            // The window does these itself.
            Job::StopCopy | Job::UseData(_) | Job::Open(_) => {}
        }
    }

    fn look(&self, game: &Path, part: Part<'_>) -> Result<Preview, CheckError> {
        run::preview(game, &self.data, &self.stock, part)
    }

    fn copy(
        &self,
        game: &Path,
        pack: Option<&Path>,
        refresh: bool,
        tell: &mut impl FnMut(Did),
    ) -> Result<run::SetupReport, run::SetupError> {
        let mut progress = progress(&self.stop, |c| tell(Did::Progress(c)));
        let mut answer = |ask: &Ask| match ask {
            Ask::ImportPack(_) => true,
            // Setup's next screen is about it.
            Ask::VerifyInSteam => false,
            Ask::RefreshMod(_) => refresh,
        };
        let part = pack.map_or(Part::Folder, Part::Pack);
        run_setup(
            game,
            &self.data,
            &self.stock,
            part,
            &mut answer,
            &mut progress,
        )
    }
}

/// Opens the system's own window for picking a folder.
pub fn ask_system(title: &str, start: Option<&Path>) -> Picked {
    let asked = Instant::now();
    match folder_pick::system_window(title, start) {
        Some(dir) => Picked::Folder(dir),
        // Nobody closes a window that fast: there was none.
        None if asked.elapsed() < Duration::from_secs(1) => Picked::NoWindow,
        None => Picked::Cancelled,
    }
}

/// Tells the window how far a copy is, now and then, until `stop` is set.
pub fn progress(
    stop: &AtomicBool,
    mut tell: impl FnMut(Copied),
) -> impl FnMut(Progress<'_>) -> bool {
    let started = Instant::now();
    let mut told: Option<(Instant, String)> = None;
    move |p: Progress<'_>| {
        let news = told
            .as_ref()
            .is_none_or(|(when, layer)| when.elapsed() >= EVERY || layer != p.layer);
        if news {
            told = Some((Instant::now(), p.layer.to_string()));
            tell(Copied {
                layer: p.layer.into(),
                files_done: p.files_done,
                files: p.files,
                bytes_done: p.bytes_done,
                bytes: p.bytes,
                elapsed: started.elapsed(),
            });
        }
        !stop.load(Relaxed)
    }
}

/// Open-R63 never writes in a game folder: not in the one it was set up with, nor in another
/// install or a pack.
fn outside_games(data: &Path) -> Result<(), String> {
    match game_around(data) {
        None => Ok(()),
        Some(game) => Err(format!(
            "It is inside a game folder ({}), and Open-R63 never writes there. Pick a folder \
             outside it.",
            game.display()
        )),
    }
}

/// Makes the folder when it is not there, and writes in it to see that it can be done.
fn can_write(dir: &Path) -> Result<(), String> {
    let probe = || {
        std::fs::create_dir_all(dir)?;
        for n in 0.. {
            // Never a file that is there: that one is the player's, or of another launcher.
            let probe = dir.join(format!(".can-write-{}-{n}", std::process::id()));
            match std::fs::File::create_new(&probe) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                made => {
                    let written = made.and_then(|mut f| f.write_all(b"x"));
                    return written.and_then(|()| std::fs::remove_file(&probe));
                }
            }
        }
        Ok(())
    };
    probe().map_err(|e: std::io::Error| e.to_string())
}

/// The folder for the player's data in the one that was picked: that one when it is empty or is
/// such a folder already, else a new one in it.
fn data_folder_in(dir: &Path) -> PathBuf {
    let empty = std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    let named = dir.file_name().is_some_and(|n| n == "Open-R63");
    if empty || named || dir.join("setup.json").is_file() {
        dir.to_path_buf()
    } else {
        dir.join("Open-R63")
    }
}

/// Makes the player's data folder in the picked one, becomes its launcher, and has `choose`
/// remember it. When that fails nothing new is left behind.
pub fn use_data(
    dir: &Path,
    choose: impl FnOnce(&Path) -> Result<(), NotChosen>,
) -> Result<(PathBuf, First), NoFolder> {
    let data = data_folder_in(dir);
    let picked = |why: String| NoFolder::Picked(data.clone(), why);
    outside_games(&data).map_err(picked)?;
    let files = single::FILES.map(|f| data.join(f));
    let parents = data.ancestors().map(Path::to_path_buf);
    let new: Vec<PathBuf> = files
        .into_iter()
        .chain(parents)
        // A link that leads nowhere is the player's: its drive may not be connected.
        .filter(|p| p.symlink_metadata().is_err())
        .collect();
    let used = (|| {
        can_write(&data).map_err(picked)?;
        let first = single::claim(&data)
            .ok_or_else(|| picked("Another Open-R63 launcher uses this folder.".into()))?;
        choose(&data).map_err(|e| match e.settings {
            Some(settings) => NoFolder::Settings(settings, e.error.to_string()),
            None => picked(e.error.to_string()),
        })?;
        Ok(first)
    })();
    match used {
        Ok(first) => Ok((data, first)),
        Err(e) => {
            // The files first, then the folders from the inside out. One with something in it stays.
            for p in new {
                let _ = std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir(&p));
            }
            Err(e)
        }
    }
}
