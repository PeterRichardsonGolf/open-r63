//! What the Mods page has done on the disk, each [`Job`] on a thread of its own, and the release
//! check. Nothing of the window.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::launcher::log;
use rs3_launch::launcher::profiles::{self, Answer, Newer, PackLook};
use rs3_launch::modimport::{ImportPlan, ImportReport};
use rs3_launch::setup::check::classify;
use rs3_launch::setup::copy::free_space;
use rs3_launch::setup::releases::{LastCheck, Look};
use rs3_launch::setup::run::{SetupError, guard_data, plan_pack};
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::stocklist::StockList;

use crate::folder_pick;
use crate::mods::{Did, Job};
use crate::setup_work::ask_system;

/// What the jobs work with.
#[derive(Clone)]
pub struct Worker {
    pub data: PathBuf,
    pub stock: Arc<StockList>,
    /// Set to stop the import.
    pub stop: Arc<AtomicBool>,
}

impl Worker {
    /// Does the job and says what became of it.
    pub fn work(&self, job: Job, tell: &mut dyn FnMut(Did)) {
        let data = &self.data;
        match job {
            Job::Rename { from, to } => {
                let done = profiles::rename(data, &from, &to).map(|()| to);
                tell(Did::Renamed(done));
            }
            Job::Remove { name, keep_plans } => {
                let now = SystemTime::now();
                tell(Did::Removed(profiles::remove(data, &name, keep_plans, now)));
            }
            Job::Restore(r) => tell(Did::Restored(profiles::restore(data, &r))),
            Job::OriginalHud { name, on } => {
                tell(Did::HudSet(profiles::set_original_hud(data, &name, on)));
            }
            Job::DeleteNow(r) => tell(Did::Deleted(profiles::delete_now(data, &r))),
            Job::Look(pack) => tell(Did::Looked(self.look(&pack))),
            Job::Space => tell(Did::Space(free_space(data))),
            Job::Import { pack, answers } => {
                let done = self.import(&pack, &answers, tell);
                tell(Did::Imported(done));
            }
            Job::AskSystem { start } => {
                let picked = ask_system("Pick the mod pack folder", start.as_deref());
                tell(Did::Picked(picked));
            }
            Job::List(dir) => tell(Did::Listed(folder_pick::list(dir.as_deref()))),
            // The window does this itself.
            Job::StopImport => {}
        }
    }

    /// The plan is made against the game folder when that is as Steam ships it, else against the
    /// list of the stock files. An error when `stop` is set meanwhile.
    fn plan(&self, pack: &Path) -> Result<ImportPlan, String> {
        let game = SetupState::load(&self.data)
            .ok_or("Setup is not finished, so the game folder is not known.")?
            .game_dir;
        guard_data(&self.data, &game, &[pack.to_path_buf()])?;
        let clean = classify(&game, &self.stock)?.is_clean();
        let go_on = || !self.stop.load(Relaxed);
        plan_pack(pack, &game, clean, &self.stock, None, &go_on)
    }

    fn look(&self, pack: &Path) -> Result<(PackLook, Option<u64>), String> {
        // The mark is of an import, perhaps of one before.
        let looks = Self {
            stop: Arc::default(),
            ..self.clone()
        };
        let look = profiles::look_at_pack(&self.data, &looks.plan(pack)?)?;
        Ok((look, free_space(&self.data)))
    }

    fn import(
        &self,
        pack: &Path,
        answers: &[(String, Answer)],
        tell: &mut dyn FnMut(Did),
    ) -> Result<ImportReport, SetupError> {
        let plan = self.plan(pack).map_err(|text| SetupError {
            text,
            stopped: self.stop.load(Relaxed),
            ..SetupError::default()
        })?;
        // One that the player was not asked about stays as it is.
        let answer = |name: &str| {
            let mut all = answers.iter();
            all.find(|(n, _)| n == name)
                .map_or(Newer::Skip.into(), |a| a.1.clone())
        };
        let mut progress = crate::setup_work::progress(&self.stop, |c| tell(Did::Progress(c)));
        profiles::import_watched(plan, &self.data, &answer, &mut progress)
    }
}

/// How long GitHub has for its answer.
const PATIENCE: Duration = Duration::from_secs(10);

/// Asks for the newest release, and writes down how that went.
pub fn check_releases(
    data: &Path,
    fetch: impl FnOnce(Duration) -> Result<String, String>,
) -> (Result<Look, String>, LastCheck) {
    let result = fetch(PATIENCE).and_then(|json| crate::news::read_answer(&json));
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.ok().map(|d| d.as_secs());
    let mut last = LastCheck::load(data);
    last.tried = now;
    last.failed = result.is_err();
    if let Ok(look) = &result {
        last.answered = now;
        let newest = look.newer.as_ref().map(|r| r.tag.trim_start_matches('v'));
        last.newest = newest.unwrap_or(crate::news::VERSION).into();
    }
    if let Err(e) = last.save(data) {
        log::say(format_args!(
            "[launcher] the release check cannot be remembered: {e}"
        ));
    }
    (result, last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs3_launch::launcher::profiles::ModHave;
    use rs3_launch::modprofile::ModProfile;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// The last answer of a job.
    fn done(w: &Worker, job: Job) -> Did {
        let mut last = None;
        w.work(job, &mut |did| last = Some(did));
        last.expect("an answer")
    }

    /// A pack is looked at, imported, and its profile renamed, removed and restored, all on the
    /// disk; the game and the pack stay as they are.
    #[test]
    fn a_pack_becomes_a_profile() {
        let d = tempfile::tempdir().unwrap();
        let (game, pack, data) = (
            d.path().join("game"),
            d.path().join("pack"),
            d.path().join("data"),
        );
        for root in [&game, &pack] {
            for name in ["Core.u", "Engine.u"] {
                put(root, &format!("System/{name}"), "x");
            }
        }
        put(&pack, "Mods/Merc.mod", "m_szKeyword=Merc\n");
        put(&pack, "Mods/Merc/System/Merc.int", "merc");
        put(&data, "settings.toml", "");
        let mut s = SetupState::new(game.clone());
        s.vanilla_ready = true;
        s.save(&data).unwrap();
        let w = Worker {
            data: data.clone(),
            stock: Arc::new(StockList::load_builtin()),
            stop: Arc::default(),
        };
        let Did::Looked(look) = done(&w, Job::Look(pack.clone())) else {
            panic!("no look");
        };
        let (look, free) = look.unwrap();
        assert_eq!(look.mods.len(), 1);
        let name = look.mods[0].name.clone();
        assert_eq!(look.mods[0].have, ModHave::Nothing);
        assert!(free.is_some());
        assert_eq!(
            ModProfile::list(&data),
            ["vanilla"],
            "nothing is written yet"
        );

        let mut progress = 0;
        let mut last = None;
        let job = Job::Import {
            pack: pack.clone(),
            answers: Vec::new(),
        };
        w.work(job, &mut |did| match did {
            Did::Progress(_) => progress += 1,
            did => last = Some(did),
        });
        let Some(Did::Imported(Ok(report))) = last else {
            panic!("{last:?}");
        };
        assert_eq!(report.profiles, std::slice::from_ref(&name));
        assert!(progress > 0);

        // Another case is another name.
        let to = name.to_uppercase();
        let job = Job::Rename {
            from: name,
            to: to.clone(),
        };
        assert!(matches!(done(&w, job), Did::Renamed(Ok(n)) if n == to));
        assert!(ModProfile::list(&data).contains(&to));
        let job = Job::OriginalHud {
            name: to.clone(),
            on: true,
        };
        assert!(matches!(done(&w, job), Did::HudSet(Ok(()))));
        assert!(ModProfile::load(&data, &to).unwrap().original_hud);
        let job = Job::OriginalHud {
            name: "gone".into(),
            on: true,
        };
        assert!(matches!(done(&w, job), Did::HudSet(Err(_))));
        let job = Job::Remove {
            name: to.clone(),
            keep_plans: true,
        };
        assert!(matches!(done(&w, job), Did::Removed(Ok(left)) if left.is_empty()));
        let gone = profiles::removed(&data);
        assert_eq!(gone.len(), 1);
        let back = done(&w, Job::Restore(gone[0].clone()));
        assert!(matches!(back, Did::Restored(Ok(n)) if n == to));
        // A stopped import, of a pack that is new again.
        done(
            &w,
            Job::Remove {
                name: to,
                keep_plans: false,
            },
        );
        w.stop.store(true, Relaxed);
        assert!(
            w.plan(&pack).is_err(),
            "a stop is heard while files are compared"
        );
        let looked = done(&w, Job::Look(pack.clone()));
        assert!(
            matches!(looked, Did::Looked(Ok(_))),
            "that is no import: {looked:?}"
        );
        let answers = Vec::new();
        let stopped = done(&w, Job::Import { pack, answers });
        assert!(matches!(stopped, Did::Imported(Err(e)) if e.stopped));
        let gone = profiles::removed(&data);
        assert!(matches!(
            done(&w, Job::DeleteNow(gone[0].clone())),
            Did::Deleted(Ok(()))
        ));
        assert!(profiles::removed(&data).is_empty());
    }

    #[test]
    fn the_check_remembers_how_it_went() {
        let d = tempfile::tempdir().unwrap();
        let answer = r#"[{"tag_name":"v99.0.0","name":"","published_at":"2026-12-15T08:00:00Z","body":"new","html_url":"https://github.com/x/y","prerelease":false,"draft":false}]"#;
        let (look, last) = check_releases(d.path(), |_| Ok(answer.into()));
        assert_eq!(look.unwrap().newer.unwrap().tag, "v99.0.0");
        assert_eq!((last.failed, last.newest.as_str()), (false, "99.0.0"));
        // Without an answer, or with one that cannot be read, the last good one stays.
        for text in [Err("offline".to_string()), Ok("<html>".into())] {
            let (look, now) = check_releases(d.path(), |_| text);
            assert!(look.is_err());
            assert!(now.failed && now.tried.is_some());
            assert_eq!((now.answered, &*now.newest), (last.answered, "99.0.0"));
            assert_eq!(LastCheck::load(d.path()), now);
        }
    }
}
