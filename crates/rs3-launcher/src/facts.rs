//! What Home shows, read from the player's data folder. Nothing is changed here.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rs3_launch::builtin_layers::{is_built_in, own_build};
use rs3_launch::devenv::{can_choose_data_dir_from, local_date};
use rs3_launch::launcher::profiles::Removed;
use rs3_launch::launcher::{LastRun, last_played, log, profiles, settings_edit};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::names;
use rs3_launch::original_hud::{self, GameFile};
use rs3_launch::setup::check::classify;
use rs3_launch::setup::copy::{child_ci, free_space};
use rs3_launch::setup::run::{Amount, stock_changed_since};
use rs3_launch::setup::state::{SetupState, scan_folder};
use rs3_launch::setup::stocklist::StockList;

use crate::speed::Speed;

pub const VANILLA: &str = "vanilla";

/// One profile, in the words of the screens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    /// The name of its file.
    pub name: String,
    /// The one in its file, see `ModProfile::title`.
    pub own_title: Option<String>,
    /// What it is called on the screen: [`Facts::name_profiles`] writes it.
    pub shown: String,
    pub what: String,
    /// Where its files came from, when that is known.
    pub made: Option<String>,
    /// The folder its files came from, as in "if ... still has them".
    pub source: String,
    pub plans: usize,
    pub campaigns: usize,
    pub key_binds: bool,
    pub last_played: Option<SystemTime>,
    pub layers: Vec<Layer>,
    /// Its saves, key binds and what else it wrote.
    pub saves: Amount,
    /// Where its own mod files came from, and when.
    pub from: Source,
    pub made_on: Option<SystemTime>,
    /// Nothing else is known to have its mod files.
    pub only_copy: bool,
    /// The folder with its saves; the player's data folder when it has none yet.
    pub folder: PathBuf,
    /// Its mod brings HUD pictures, and whether the player has the game's own instead.
    pub own_hud: bool,
    pub original_hud: bool,
}

/// Mod files that are laid over the game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layer {
    pub title: String,
    pub files: usize,
    pub bytes: u64,
    pub from: Source,
    /// It stays when the profile is removed.
    pub shared: bool,
}

/// Where mod files came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    /// The game's own folder.
    Game,
    /// The folder of a mod pack.
    Pack,
    #[default]
    Unknown,
}

impl Profile {
    pub fn title(&self) -> &str {
        &self.shown
    }

    /// The small line under its name, where the page has one.
    pub fn author(&self) -> Option<&'static str> {
        names::author(&self.name, self.own_title.as_deref())
    }
}

/// A profile whose last run ended with an error before the main menu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trouble {
    /// What the game said, when it said something.
    pub why: Option<String>,
    /// Its mod files that are missing or not as they were copied.
    pub damaged: Vec<String>,
    pub report: Option<PathBuf>,
    /// A repair found that the source does not have the files any more.
    pub source_gone: bool,
    /// Whether its files were looked at.
    pub looked: Looked,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Looked {
    #[default]
    Yes,
    /// That goes on.
    Now,
    /// It broke off.
    Failed,
}

/// A release newer than the running program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewRelease {
    pub version: String,
    /// The day it came out.
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The profiles are only names yet: what is in them is still being read.
    pub unread: bool,
    /// Setup has run to its end.
    pub set_up: bool,
    /// The player's data folder, and whether another one can be chosen: no mod profile is in it yet.
    pub data: PathBuf,
    pub can_move_data: bool,
    /// There are saves or settings in it.
    pub has_files: bool,
    pub game_dir: PathBuf,
    pub game_missing: bool,
    /// The game folder's own HUD pictures.
    pub game_hud: GameFile,
    /// Vanilla first.
    pub profiles: Vec<Profile>,
    pub last_profile: Option<String>,
    pub vanilla_ready: bool,
    /// The game's own files that mods changed, when vanilla is not ready.
    pub changed_files: Vec<String>,
    /// The game folder is not as setup left it, and the mods that are new in it.
    pub folder_changed: bool,
    pub new_mods: Vec<String>,
    /// The last run's profile, when it ended before the main menu.
    pub trouble: Option<(String, Trouble)>,
    pub release: Option<NewRelease>,
    /// The removed profiles that can be restored.
    pub removed: Vec<Removed>,
    /// Finished layers in the mods folder that no profile uses, and their size.
    pub unused: (usize, u64),
    /// The file that cannot be read, when a removed profile stays after its 30 days because of it.
    pub blocked: Option<PathBuf>,
    /// The player put in a build of the squad orders of their own.
    pub own_build: bool,
    /// The size of the player's data folder, and the free space on its drive.
    pub used: u64,
    pub free: Option<u64>,
    /// The text of `settings.toml`, or why it cannot be read.
    pub settings: Result<String, String>,
    /// How the game's code runs, for Game speed mode.
    pub speed: Speed,
    /// Look for a newer release at each start.
    pub update_check: bool,
}

/// Before anything was read.
impl Default for Facts {
    fn default() -> Self {
        Self {
            unread: false,
            set_up: false,
            data: PathBuf::new(),
            can_move_data: false,
            has_files: false,
            game_dir: PathBuf::new(),
            game_missing: false,
            game_hud: GameFile::default(),
            profiles: Vec::new(),
            last_profile: None,
            vanilla_ready: false,
            changed_files: Vec::new(),
            folder_changed: false,
            new_mods: Vec::new(),
            trouble: None,
            release: None,
            removed: Vec::new(),
            unused: (0, 0),
            blocked: None,
            own_build: false,
            used: 0,
            free: None,
            settings: Ok(String::new()),
            speed: Speed::default(),
            update_check: false,
        }
    }
}

impl Facts {
    /// The mod profiles: all but Vanilla.
    pub fn mods(&self) -> Vec<&Profile> {
        let all = self.profiles.iter();
        all.filter(|p| p.name != VANILLA).collect()
    }

    /// Gives each profile the name that is shown for it. That depends on the others.
    pub fn name_profiles(&mut self) {
        let all = self.profiles.iter();
        let all: Vec<_> = all.map(|p| (&*p.name, p.own_title.as_deref())).collect();
        let shown = names::shown_in_list(&all);
        for (p, shown) in self.profiles.iter_mut().zip(shown) {
            p.shown = shown;
        }
    }

    /// The name that is shown for this profile, also when it is not there (any more).
    pub fn shown(&self, name: &str) -> String {
        self.shown_or(name, None)
    }

    /// The same, with the title that the mod has when the profile is not there.
    pub fn shown_or(&self, name: &str, title: Option<&str>) -> String {
        let there = self.profiles.iter().find(|p| p.name == name);
        there.map_or_else(|| names::shown(name, title), |p| p.title().into())
    }

    /// Only what a few small files say: enough for the first picture.
    pub fn quick(data: &Path) -> Self {
        Self::quick_in(data, |k| std::env::var_os(k))
    }

    /// [`Self::quick`] in an environment.
    pub fn quick_in(data: &Path, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let names = ModProfile::list(data);
        // The list has Vanilla always, also without a file of it.
        let no_mods = names.iter().all(|n| n == VANILLA);
        let save = child_ci(&ModProfile::vanilla().overlay_dir(data), "Save");
        let facts = Self {
            data: data.to_path_buf(),
            can_move_data: no_mods && can_choose_data_dir_from(env),
            has_files: save.is_some() || data.join("settings.toml").is_file(),
            settings: settings_edit::read(data),
            speed: Speed::read(data),
            ..Self::default()
        };
        let Some(state) = SetupState::load(data) else {
            return facts;
        };
        let profile = |name: String| Profile {
            own_title: ModProfile::load(data, &name).ok().and_then(|p| p.title),
            name,
            ..Profile::default()
        };
        let mut f = Self {
            set_up: !state.unfinished,
            game_missing: !state.game_dir.is_dir(),
            game_dir: state.game_dir,
            profiles: names.into_iter().map(profile).collect(),
            last_profile: state.last_profile,
            vanilla_ready: state.vanilla_ready,
            update_check: state.update_check,
            unread: true,
            ..facts
        };
        f.name_profiles();
        f
    }

    /// All of it. This reads the whole game folder's file list, so not for the window's thread.
    pub fn load(data: &Path) -> Self {
        Self::load_in(data, |k| std::env::var_os(k))
    }

    /// [`Self::load`] in an environment.
    pub fn load_in(data: &Path, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let mut f = Self::quick_in(data, env);
        let Some(state) = SetupState::load(data) else {
            return f;
        };
        f.profiles = f.profiles.iter().map(|p| profile(data, &p.name)).collect();
        f.name_profiles();
        f.trouble = last_trouble(data);
        f.unread = false;
        f.removed = profiles::removed(data);
        let unused = profiles::unused_layers(data);
        f.unused = (unused.len(), unused.iter().map(|l| l.1.bytes).sum());
        f.blocked = profiles::blocked_by(data, SystemTime::now());
        f.own_build = own_build(data);
        f.used = profiles::amount_in(data).bytes;
        f.free = free_space(data);
        let stock = StockList::load_builtin();
        f.game_hud = original_hud::game_file(&state.game_dir, &stock);
        if f.game_missing {
            return f;
        }
        if let Ok(now) = scan_folder(&state.game_dir) {
            f.folder_changed = now != state.scan;
            let old: BTreeSet<String> = state.scan.keys().map(|k| k.to_lowercase()).collect();
            f.new_mods = now
                .keys()
                .filter(|k| !old.contains(&k.to_lowercase()))
                .filter_map(|k| mod_name(k))
                .collect();
            // Vanilla reads the game folder itself.
            let changed = stock_changed_since(&state, &now, &stock);
            f.vanilla_ready &= changed.is_empty();
        }
        if !f.vanilla_ready
            && let Ok(report) = classify(&state.game_dir, &stock)
        {
            f.changed_files = report.changed;
        }
        f
    }
}

/// What is shown for `Mods/Zombies.mod`.
fn mod_name(rel: &str) -> Option<String> {
    let (folder, file) = rel.split_once('/')?;
    let (stem, ext) = file.rsplit_once('.')?;
    let is_mod = folder.eq_ignore_ascii_case("mods") && ext.eq_ignore_ascii_case("mod");
    (is_mod && !stem.contains('/')).then(|| names::of_mod(stem))
}

/// The profile of the last run, when that ended before the main menu.
fn last_trouble(data: &Path) -> Option<(String, Trouble)> {
    let run = LastRun::read(data)?;
    let name = run.profile?;
    if run.ok || run.reached_menu || run.error.is_some() || run.graphics_lost.is_some() {
        return None;
    }
    Some((name.clone(), trouble(data, &name, run.report)))
}

/// What is known about a run of the profile that ended before the main menu.
pub fn trouble(data: &Path, name: &str, report: Option<PathBuf>) -> Trouble {
    let (damaged, looked) = match profiles::damaged(data, name) {
        Ok(damaged) => (damaged, Looked::Yes),
        Err(e) => {
            log::note(format_args!("[launcher] a mod file cannot be read: {e}"));
            (Vec::new(), Looked::Failed)
        }
    };
    Trouble {
        why: None,
        damaged,
        report: report.filter(|r| r.is_file()),
        source_gone: false,
        looked,
    }
}

fn profile(data: &Path, name: &str) -> Profile {
    let Ok(p) = ModProfile::load(data, name) else {
        return Profile {
            name: name.into(),
            what: "Its file cannot be read".into(),
            ..Profile::default()
        };
    };
    let overlay = p.overlay_dir(data);
    let has = profiles::saves_in(&overlay);
    let from = profiles::origin(data, &p);
    let (source, made) = match &from {
        _ if name == VANILLA => (
            String::new(),
            Some("Your Steam folder (read in place)".into()),
        ),
        Some(o) => {
            let folder = if o.is_game {
                "Your Steam folder".to_string()
            } else {
                let name = o.folder.file_name().unwrap_or(o.folder.as_os_str());
                name.to_string_lossy().into_owned()
            };
            let made = format!("{folder}, {}", local_date(o.when));
            let source = if o.is_game {
                "your Steam folder"
            } else {
                "its pack folder"
            };
            (source.to_string(), Some(made))
        }
        None => ("its folder".to_string(), None),
    };
    // Not the program's own: every mod profile plays with those.
    let layers: Vec<&String> = p.layers.iter().filter(|l| !is_built_in(l)).collect();
    let what = if name == VANILLA {
        "Raven Shield 1.60 (build 412) as shipped".to_string()
    } else {
        let names: Vec<String> = layers.iter().map(|l| layer_title(l)).collect();
        if names.is_empty() && !p.layers.is_empty() {
            "Raven Shield with our squad orders".into()
        } else if names.is_empty() {
            p.mod_keyword.clone()
        } else {
            names.join(" + ")
        }
    };
    let source_of = |o: &Option<profiles::Origin>| match o {
        Some(o) if o.is_game => Source::Game,
        Some(_) => Source::Pack,
        None => Source::Unknown,
    };
    Profile {
        name: name.into(),
        own_title: p.title.clone(),
        shown: String::new(),
        what,
        made,
        source,
        plans: has.plans,
        campaigns: has.campaigns,
        key_binds: has.key_binds,
        last_played: last_played(&overlay),
        layers: profiles::parts(data, &p)
            .into_iter()
            .map(|l| Layer {
                title: layer_title(&l.layer),
                files: l.amount.files,
                bytes: l.amount.bytes,
                from: source_of(&l.from),
                shared: l.shared,
            })
            .collect(),
        saves: profiles::amount_in(&overlay),
        from: source_of(&from),
        made_on: from.map(|o| o.when),
        only_copy: name != VANILLA && profiles::is_only_copy(data, name),
        folder: if overlay.is_dir() {
            overlay
        } else {
            data.to_path_buf()
        },
        own_hud: original_hud::mod_has_own(data, &p),
        original_hud: p.original_hud,
    }
}

/// A layer's folder name in the player's words.
pub(crate) fn layer_title(layer: &str) -> String {
    let name = layer.strip_prefix("steam-").unwrap_or(layer);
    if let Some(known) = names::layer(name) {
        return known;
    }
    match name {
        "ce-base" => "Community Edition base".into(),
        "ect" => "Elite Counter-Terror".into(),
        _ => {
            let mut chars = name.chars();
            match chars.next() {
                Some(c) => c
                    .to_uppercase()
                    .chain(chars)
                    .collect::<String>()
                    .replace('-', " "),
                None => String::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// A data folder that setup has run on, with a mod profile.
    fn data() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        put(data, "game/System/Core.u", "x");
        put(data, "overlay/Save/Plan/Peaks/Mine.pln", "");
        put(data, "overlay/Save/Plan/Peaks/Mine.txt", "");
        put(data, "overlays/zombies/save/profiles/User.ini", "");
        put(data, "mods/ce-base/System/New.u", "");
        put(data, "mods/steam-zombies/Mods/Zombies.mod", "");
        put(data, "mods/steam-zombies/Mods/Zombies/Zombies.u", "");
        let p = ModProfile {
            name: "zombies".into(),
            layers: vec!["ce-base".into(), "steam-zombies".into()],
            ..ModProfile::vanilla()
        };
        p.save(data).unwrap();
        let mut s = SetupState::new(data.join("game"));
        s.scan = scan_folder(&s.game_dir).unwrap();
        s.vanilla_ready = true;
        s.last_profile = Some("zombies".into());
        s.save(data).unwrap();
        d
    }

    #[test]
    fn the_profiles_of_a_data_folder() {
        let d = data();
        let f = Facts::load(d.path());
        assert!(f.set_up && f.vanilla_ready && !f.game_missing && !f.folder_changed);
        assert_eq!(f.last_profile.as_deref(), Some("zombies"));
        let [v, z] = &f.profiles[..] else {
            panic!("{:?}", f.profiles)
        };
        assert_eq!((v.title(), v.plans, v.key_binds), ("Vanilla", 1, false));
        assert_eq!((z.title(), z.plans, z.key_binds), ("Zombies", 0, true));
        assert_eq!(z.what, "Community Edition base + Zombies");
        let l = &z.layers[1];
        assert_eq!(
            (&*l.title, l.files, l.from),
            ("Zombies", 2, Source::Unknown)
        );
        // Where they came from is not known, so they may be nowhere else.
        assert!(z.only_copy && !v.only_copy);
        assert_eq!((z.saves.files, v.saves.files), (1, 2));
        assert_eq!(z.folder, d.path().join("overlays/zombies"));
        assert!(f.used > 0 && f.update_check && f.settings == Ok(String::new()));
        assert_eq!(f.mods(), [z]);
        assert_eq!((&z.made, z.last_played), (&None, None));
        assert_eq!(f.trouble, None);
        let names = |f: &Facts| {
            f.profiles
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<_>>()
        };
        let quick = Facts::quick(d.path());
        assert_eq!(names(&quick), names(&f));
        assert!(quick.unread && !f.unread, "only names at first");
        // An import that was cut short left them, or somebody made them by hand.
        assert_eq!(f.unused, (0, 0));
        put(d.path(), "mods/merc2/System/Merc2.u", "four");
        assert_eq!(Facts::load(d.path()).unused, (1, 4));
    }

    #[test]
    fn a_profiles_hud_pictures_and_the_games() {
        let d = data();
        let f = Facts::load(d.path());
        assert_eq!(f.game_hud, GameFile::Changed, "it has none");
        assert!(!f.profiles[1].own_hud && !f.profiles[1].original_hud);
        put(d.path(), "mods/ce-base/Textures/r6hud.utx", "");
        profiles::set_original_hud(d.path(), "zombies", true).unwrap();
        let f = Facts::load(d.path());
        let hud = f.profiles.iter().map(|p| (p.own_hud, p.original_hud));
        let hud: Vec<_> = hud.collect();
        assert_eq!(hud, [(false, false), (true, true)]);
        std::fs::remove_dir_all(d.path().join("game")).unwrap();
        assert_eq!(Facts::load(d.path()).game_hud, GameFile::NoFolder);
    }

    #[test]
    fn a_mods_own_name_is_known_from_the_start() {
        let d = data();
        let mut p = ModProfile::load(d.path(), "zombies").unwrap();
        p.name = "randomops".into();
        p.title = Some("Random Ops".into());
        p.layers = vec!["supplydrop".into(), "merc2 (pack)".into()];
        p.save(d.path()).unwrap();
        for f in [Facts::quick(d.path()), Facts::load(d.path())] {
            let names: Vec<&str> = f.profiles.iter().map(Profile::title).collect();
            assert_eq!(names, ["Vanilla", "Random Ops", "Zombies"], "{}", f.unread);
        }
        let what = &Facts::load(d.path()).profiles[1].what;
        assert_eq!(what, "Supply Drops + Mercenaries 2 (pack)");
    }

    #[test]
    fn our_own_layers_are_not_shown_as_mods() {
        let d = data();
        let mut p = ModProfile::load(d.path(), "zombies").unwrap();
        p.layers.extend(["smart-target".into(), "ect-fix".into()]);
        p.save(d.path()).unwrap();
        let f = Facts::load(d.path());
        let z = &f.profiles[1];
        assert_eq!(z.what, "Community Edition base + Zombies");
        assert_eq!(z.layers.len(), 2, "{:?}", z.layers);
        // As `rs3 mods smart-target vanilla ... --as smart` makes it.
        p.name = "smart".into();
        p.mod_keyword = "RavenShield".into();
        p.layers = vec!["smart-target".into()];
        p.save(d.path()).unwrap();
        let f = Facts::load(d.path());
        let smart = f.profiles.iter().find(|p| p.name == "smart").unwrap();
        assert_eq!(smart.what, "Raven Shield with our squad orders");
        assert!(smart.layers.is_empty(), "{:?}", smart.layers);
    }

    /// Vanilla plays from the game folder, so it is not ready any more.
    #[test]
    fn a_stock_file_that_a_mod_changed_after_setup() {
        let d = data();
        put(d.path(), "game/Mods/Merc2.mod", "");
        assert!(Facts::load(d.path()).vanilla_ready, "nothing of Steam's");
        put(d.path(), "game/System/Core.u", "changed by a mod");
        let f = Facts::load(d.path());
        assert!(!f.vanilla_ready);
        assert_eq!(f.changed_files, ["System/Core.u"]);
    }

    #[test]
    fn a_new_mod_and_a_folder_that_is_gone() {
        let d = data();
        put(d.path(), "game/Mods/Merc2.mod", "");
        put(d.path(), "game/Mods/Merc2/readme.mod", "");
        let f = Facts::load(d.path());
        assert!(f.folder_changed);
        assert_eq!(f.new_mods, ["Mercenaries 2"]);
        std::fs::remove_dir_all(d.path().join("game")).unwrap();
        assert!(Facts::load(d.path()).game_missing);
        assert!(!Facts::load(Path::new("nowhere")).set_up);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // it has private fields
    fn a_run_that_ended_before_the_menu_is_trouble() {
        let d = data();
        let run = |ok: bool, menu: bool, error: Option<&str>| {
            let mut last = LastRun::default();
            last.profile = Some("zombies".into());
            last.ok = ok;
            last.reached_menu = menu;
            last.error = error.map(str::to_string);
            last.write(d.path()).unwrap();
            Facts::load(d.path()).trouble
        };
        assert_eq!(
            run(false, false, None),
            Some(("zombies".into(), Trouble::default()))
        );
        assert_eq!(run(false, true, None), None);
        assert_eq!(run(true, false, None), None);
        assert_eq!(run(false, false, Some("no such profile")), None);
        let mut lost = LastRun::default();
        lost.profile = Some("zombies".into());
        lost.graphics_lost = Some("the card is gone".into());
        lost.write(d.path()).unwrap();
        assert_eq!(Facts::load(d.path()).trouble, None, "not the profile's fault");
    }
}
