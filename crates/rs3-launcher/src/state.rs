//! What is on the screens and what the player's input does to it. No window and no files here:
//! the window shows what [`State::show`] says and does the [`Effect`]s.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use slint::{Model as _, ModelRc, SharedString, VecModel};

use crate::facts::{Facts, Looked, Profile, Trouble, VANILLA};
use crate::keys_page::{KeySave, KeysSaved, Pressed};
use crate::mods::{self, Mods};
use crate::news::{Before, News};
use crate::osk::{self, Does, Entry, Outcome, Place};
use crate::page::{Out, pairs, parts};
use crate::report_page::{self, ReportPage};
use crate::settings_page::{self, SettingsPage};
use crate::setup_flow::{Around, Did, Do, Flow, Job, Leave, PageAt, shown};
use crate::speed::Speed;
use crate::ui;
use rs3_launch::devenv::local_date;
use rs3_launch::keys::view::KeysView;
use rs3_launch::launcher::Ended;
use rs3_launch::launcher::profiles::{Newer, RepairError, RepairReport};
use rs3_launch::launcher::report::{Report, Run};
use rs3_launch::setup::releases::{LastCheck, Look};
use rs3_launch::update::previous::Previous;
use rs3_launch::update::{Failure, Step};

pub use crate::input::{Act, PadKind, PadNow};
pub use crate::page::Lie;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Setup,
    Home,
    Mods,
    Settings,
    News,
}

/// The pages of the tabs, in order.
const PAGES: [Screen; 4] = [Screen::Home, Screen::Mods, Screen::Settings, Screen::News];

/// What the last input came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Pad,
    Keys,
    Mouse,
}

/// Something that can have the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// The selected profile in the list.
    Row,
    /// IMPORT A PACK FOLDER under an empty list.
    Add,
    /// A button of the preview.
    Preview(usize),
    Play,
    Quit,
}

/// What the window has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Play(String),
    Quit,
    /// Steam's page of the game, where Verify is.
    OpenSteam,
    OpenFile(PathBuf),
    /// Read the game folder again, after Verify or after a drive came back.
    CheckAgain,
    Repair(String),
    /// A part of Setup's work, for [`State::setup_did`] with this number.
    Setup(u64, Job),
    /// Scroll Setup's page to here ([`PageAt`]).
    Scroll(f32),
    /// A part of the Mods page's work, for [`State::mods_did`] with this number.
    Mods(u64, mods::Job),
    /// Read `settings.toml` again, for [`State::settings_read`]: the player may have edited it. And
    /// how the last run ran, for [`State::speed_read`], and the keys, for [`State::keys_read`].
    ReadSettings,
    /// Write these keys into it, or take them out, for [`State::settings_saved`]. Automatic for Game
    /// speed mode is also a new try of the fast mode after it crashed.
    SaveSettings(Vec<(&'static str, Option<String>)>),
    /// Save these keys, if each still has only the uses that the player was told, for
    /// [`State::keys_saved`].
    SaveKeys(KeySave),
    /// Turn the release check on or off, for [`State::update_check_saved`].
    SetUpdateCheck(bool),
    /// Ask GitHub for the newest release, for [`State::releases_checked`].
    CheckReleases,
    /// Look whether the launcher can update itself now, for [`State::update_looked`].
    LookAtUpdate,
    /// Install the release with this tag, for [`State::update_step`] and [`State::update_failed`].
    Update(String),
    /// Put this version, which is kept, in the place of the running one. It goes on as an update.
    GoBack(String),
    StopUpdate,
    /// A page of the project, in the web browser.
    OpenPage(String),
    /// Scroll the page to here ([`Lie`]).
    ScrollPage(f32),
    /// The same for the open dialog.
    ScrollDialog(f32),
    /// Look which runs a bug report can be about, for [`State::runs_read`].
    ReadRuns,
    /// Make the zip for a bug report about this run, for [`State::report_made`] with this number.
    MakeReport(u64, Option<String>),
    /// Put this text on the clipboard.
    Copy(String),
}

/// What a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    OpenSteam,
    CheckAgain,
    ShowChanged,
    FindFolder,
    Repair,
    ShowLog,
    Import,
    Manage,
    ShowReport,
    PlayAgain,
    PlayAnyway,
    Quit,
    Close,
    Cancel,
    Setup(Do),
    Mods(mods::Do),
    Settings(settings_page::Do),
    Report(report_page::Do),
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::OpenSteam => "OPEN IN STEAM",
            Self::CheckAgain => "CHECK AGAIN",
            Self::ShowChanged => "SHOW CHANGED FILES",
            Self::FindFolder => "FIND THE FOLDER",
            Self::Repair => "REPAIR",
            Self::ShowLog => "SHOW THE LOG",
            Self::Import => "IMPORT A PACK FOLDER",
            Self::Manage => "MANAGE IN MODS",
            Self::ShowReport => "SHOW THE REPORT",
            Self::PlayAgain => "PLAY AGAIN",
            Self::PlayAnyway => "PLAY ANYWAY",
            Self::Quit => "QUIT",
            Self::Close => "CLOSE",
            Self::Cancel => "CANCEL",
            Self::Setup(d) => d.in_dialog(),
            Self::Mods(d) => d.in_dialog(),
            Self::Settings(settings_page::Do::OpenFile) => "OPEN THE FILE",
            Self::Settings(settings_page::Do::OpenFolder) => "OPEN FOLDER",
            Self::Settings(settings_page::Do::UseKey) => "USE IT HERE",
            Self::Settings(settings_page::Do::AnotherKey) => "ANOTHER KEY",
            Self::Settings(_) => "RESTORE",
            Self::Report(d) => d.label(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Dialog {
    pub title: String,
    pub text: String,
    pub path: Option<String>,
    /// Its caption; empty for LAST SEEN.
    pub path_key: &'static str,
    /// It is shown to its end, however long it is.
    pub path_whole: bool,
    pub lines: Vec<String>,
    /// Amber, with the warning mark.
    pub note: String,
    /// What the buttons do, each with its label.
    pub pairs: Vec<(String, String)>,
    /// A box to tick, and whether it is.
    pub check: Option<(String, bool)>,
    /// The last line.
    pub tail: String,
    /// The list and the last line with the box ticked, when they are others then. With it ticked, those without.
    pub ticked: Option<(Vec<String>, String)>,
    /// The first line of the list that is shown.
    pub scroll: usize,
    pub buttons: Vec<Action>,
    /// The first button's label, when that names a key.
    pub use_it: String,
    /// The first button is what the player most likely came for.
    pub primary: bool,
    pub focus: usize,
    /// What B does; without it the dialog only closes.
    pub back: Option<Action>,
    pub width: f32,
    /// The crash report.
    pub report: Option<PathBuf>,
    /// The name of the run that crashed.
    pub crashed: Option<String>,
}

impl Dialog {
    /// Ticks the box, or takes the tick away.
    fn tick(&mut self) {
        let Some(c) = &mut self.check else { return };
        c.1 = !c.1;
        if let Some((lines, tail)) = &mut self.ticked {
            std::mem::swap(lines, &mut self.lines);
            std::mem::swap(tail, &mut self.tail);
            self.scroll = 0;
        }
    }
}

/// Rows of a dialog's list that are shown at once.
const LINES: usize = 8;

/// How an open dialog lies in a window that is too low for it: how far its text is scrolled, and how
/// far it can be. The buttons are always seen.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DialogLie {
    pub at: f32,
    pub beyond: f32,
    /// How far one press goes.
    pub step: f32,
    /// The list is not a scrolling one of its own.
    pub whole_list: bool,
}

const FOLDER_MISSING: &str = "FOLDER MISSING";

pub struct State {
    pub screen: Screen,
    pub input: Input,
    /// The one-column layout, which has no QUIT and no preview.
    stacked: bool,
    facts: Facts,
    selected: usize,
    spot: Spot,
    dialog: Option<Dialog>,
    /// The windows of a bug report, over that dialog.
    report: Option<ReportPage>,
    /// How many were opened.
    reports: u64,
    /// The runs that crashed since the launcher started. Not every one has a crash report.
    crashed: Vec<String>,
    dialog_lie: DialogLie,
    /// The player is writing something.
    entry: Option<Entry>,
    /// The pad in use.
    pad: Option<PadNow>,
    /// The player knows that the game cannot use the pad.
    pad_told: bool,
    /// The last run's trouble stays with its profile until it plays or is repaired.
    trouble: Vec<(String, Trouble)>,
    /// Said in the help box until another profile is selected.
    note: Option<(String, String)>,
    /// The player tried to quit in the middle of a swap.
    quits: bool,
    /// What the launcher itself does that a game has to wait for.
    held: Option<&'static str>,
    /// Something is being done that the game must wait for: what.
    busy: Option<&'static str>,
    setup: Flow,
    mods: Mods,
    settings: SettingsPage,
    news: News,
    /// How the page lies in the window.
    lie: Lie,
}

const REPORT: Action = Action::Report(report_page::Do::Open);

/// What the pad's B does on a question of an import.
const SKIP: Action = Action::Mods(mods::Do::Answer(Newer::Skip));

impl State {
    pub fn new(mut facts: Facts) -> Self {
        facts.name_profiles();
        let names = |n: &str| facts.profiles.iter().position(|p| p.name == n);
        let last = facts.last_profile.as_deref().and_then(names);
        let blocked = facts.set_up && !facts.vanilla_ready && facts.profiles.len() > 1;
        let selected = last.unwrap_or(usize::from(blocked));
        let screen = if facts.set_up {
            Screen::Home
        } else {
            Screen::Setup
        };
        let mut s = Self {
            screen,
            input: Input::Keys,
            stacked: false,
            facts: Facts::default(),
            selected,
            spot: Spot::Row,
            dialog: None,
            report: None,
            reports: 0,
            crashed: Vec::new(),
            dialog_lie: DialogLie::default(),
            entry: None,
            pad: None,
            pad_told: false,
            trouble: Vec::new(),
            note: None,
            quits: false,
            held: None,
            busy: None,
            setup: Flow::default(),
            mods: Mods::default(),
            settings: SettingsPage::default(),
            news: News::default(),
            lie: Lie::default(),
        };
        s.trouble.extend(facts.trouble.clone());
        s.facts = facts;
        s.mods.settle(&s.facts);
        s.tell_setup();
        s
    }

    /// New facts: the selection stays on its profile.
    pub fn set_facts(&mut self, mut facts: Facts) {
        // These change on the window's thread, so what another thread read may be old.
        if self.facts.set_up && facts.data == self.facts.data {
            std::mem::swap(&mut facts.settings, &mut self.facts.settings);
            facts.speed = std::mem::take(&mut self.facts.speed);
            facts.update_check = self.facts.update_check;
        }
        if self.facts.release.is_some() {
            facts.release = self.facts.release.take();
        }
        let name = self.mods.name_now(&self.profile().name, &facts);
        let in_mods = self.mods.selected(&self.facts);
        if let Some((n, t)) = &facts.trouble
            && !self.trouble.iter().any(|(have, _)| have == n)
        {
            self.trouble.push((n.clone(), t.clone()));
        }
        facts.name_profiles();
        self.facts = facts;
        let at = self.facts.profiles.iter().position(|p| p.name == name);
        self.selected = at.unwrap_or(0);
        self.keep_spot();
        self.mods.keep(in_mods, &self.facts);
        self.tell_setup();
    }

    /// The first thing the launcher does: without a finished setup that is Setup.
    pub fn begin(&mut self) -> Vec<Effect> {
        match self.screen {
            Screen::Setup => self.open_setup(true),
            _ => {
                self.news.check_once(&self.facts);
                self.after_news()
            }
        }
    }

    /// Opens Setup: at the check of the game folder it knows, or at the search for it.
    fn open_setup(&mut self, check: bool) -> Vec<Effect> {
        self.screen = Screen::Setup;
        self.setup.start(check);
        self.after_setup()
    }

    pub fn setup(&self) -> &Flow {
        &self.setup
    }

    /// Presses a button of Setup, wherever the focus is.
    #[doc(hidden)]
    pub fn press_in_setup(&mut self, d: Do) -> Vec<Effect> {
        self.setup.run(d, self.input);
        self.after_setup()
    }

    /// How Setup's page lies in its window: for the input that comes next.
    pub fn set_setup_page(&mut self, page: PageAt) {
        self.setup.set_page(page);
    }

    /// What Setup needs to know of the rest.
    fn tell_setup(&mut self) {
        let f = &self.facts;
        let mods = f.profiles.iter().filter(|p| p.name != VANILLA);
        let vanilla = f.profiles.iter().find(|p| p.name == VANILLA);
        let game = Some(&f.game_dir).filter(|g| g.is_absolute() && !f.game_missing);
        self.setup.set_around(Around {
            data: f.data.clone(),
            can_move_data: f.can_move_data,
            has_files: f.has_files,
            can_leave: f.set_up,
            mod_profiles: mods.map(|p| p.title().to_string()).collect(),
            saves: vanilla.filter(|_| !f.unread).map_or(String::new(), saves),
            game: game.cloned(),
            stacked: self.stacked,
        });
    }

    /// A part of Setup's work ended, or goes on. Setup hears of it also when another page is open.
    pub fn setup_did(&mut self, turn: u64, did: Did) -> Vec<Effect> {
        self.setup.did(turn, did);
        self.after_setup()
    }

    /// Does what Setup asked for.
    fn after_setup(&mut self) -> Vec<Effect> {
        let out = std::mem::take(&mut self.setup.out);
        if out.close_dialog && self.screen == Screen::Setup {
            self.dialog = None;
        }
        if let Some(d) = out.dialog {
            self.dialog = Some(d);
        }
        match out.leave {
            None => {}
            Some(Leave::Back) => self.leave(),
            Some(to) => {
                self.screen = Screen::Home;
                self.spot = Spot::Row;
                self.note = None;
                let profiles = &self.facts.profiles;
                let last = self.facts.last_profile.as_ref();
                let is_last = |p: &&Profile| p.name != VANILLA && Some(&p.name) == last;
                let to = match to {
                    Leave::Vanilla => profiles.iter().find(|p| p.name == VANILLA),
                    _ => profiles
                        .iter()
                        .find(is_last)
                        .or(profiles.iter().find(|p| p.name != VANILLA)),
                };
                let to = to.map(|p| p.name.clone());
                self.selected = profiles
                    .iter()
                    .position(|p| Some(&p.name) == to.as_ref())
                    .unwrap_or(0);
            }
        }
        let jobs = out.jobs.into_iter();
        let mut effects: Vec<Effect> = jobs.map(|(turn, job)| Effect::Setup(turn, job)).collect();
        if out.open_steam {
            effects.push(Effect::OpenSteam);
        }
        if out.quit {
            effects.push(Effect::Quit);
        }
        effects.extend(out.scroll.map(Effect::Scroll));
        effects
    }

    /// The window is asked to close. Returns whether it may: not in the middle of a copy.
    pub fn may_close(&mut self) -> bool {
        !self.ask_stop()
    }

    /// Asks whether to stop a copy, before the launcher ends. Returns whether there is one, or an update that
    /// has to end first. One that still downloads just stops.
    fn ask_stop(&mut self) -> bool {
        if self.news.must_stay() {
            self.quits = true;
            return true;
        }
        if self.setup.is_copying() {
            self.setup.ask_stop(true);
            self.after_setup();
        } else if self.mods.is_copying() {
            self.mods.ask_stop(true);
            self.after_mods();
        } else {
            return false;
        }
        true
    }

    // ---- The pages

    /// Does what a page asked for.
    fn after(&mut self, out: Out) -> Vec<Effect> {
        if let Some(button) = out.close_dialog {
            self.dialog = self.dialog.take().filter(|d| !d.buttons.contains(&button));
        }
        if let Some(d) = out.dialog {
            self.dialog = Some(d);
        }
        if let Some(ask) = out.ask {
            self.entry = Some(Entry::new(ask, self.input == Input::Pad));
        }
        if out.leave {
            self.leave();
        }
        out.effects
    }

    fn after_mods(&mut self) -> Vec<Effect> {
        let out = std::mem::take(&mut self.mods.out);
        self.after(out)
    }

    fn after_settings(&mut self) -> Vec<Effect> {
        let out = std::mem::take(&mut self.settings.out);
        self.hold();
        self.after(out)
    }

    fn after_news(&mut self) -> Vec<Effect> {
        let out = std::mem::take(&mut self.news.out);
        self.hold();
        self.after(out)
    }

    /// Whether the launcher can update itself, or why not.
    pub fn update_looked(&mut self, can: Result<(), String>) {
        self.news.looked(can, &self.facts);
    }

    pub fn update_step(&mut self, step: Step) {
        self.news.update_step(step);
    }

    /// It is too late to stop the update: its files are being swapped. `quits`: the player wanted to leave the launcher.
    pub fn update_swaps(&mut self, quits: bool) {
        self.news.swaps();
        self.quits |= quits;
    }

    /// Why the launcher did not end when the player tried, as long as that is so.
    fn stays(&self) -> Option<[&'static str; 2]> {
        (self.quits && self.news.must_stay()).then_some([
            "The launcher has to stay open for a moment.",
            "It is putting the files of another version in place, and starts again by itself.",
        ])
    }

    /// The update ended, and this launcher goes on.
    pub fn update_failed(&mut self, why: Failure) -> Vec<Effect> {
        // Home says it when another page is open.
        if self.screen != Screen::News && why != Failure::Stopped {
            let what = if self.news.goes_back() {
                "Going back did not work."
            } else {
                "The update did not work."
            };
            self.note = Some((what.into(), "News says what went wrong.".into()));
        }
        self.quits = false;
        self.news.update_failed(why);
        self.after_news()
    }

    /// What is known of other versions in the launcher's folder.
    pub fn set_previous(&mut self, previous: Previous) {
        self.news.set_previous(previous, &self.facts);
        if self.facts.release.is_some() {
            self.facts.release = self.news.newer();
        }
    }

    /// What an update did before this start.
    pub fn set_before(&mut self, before: Option<Before>) {
        self.news.before = before;
    }

    pub fn mods_view(&self) -> ui::ModsView {
        let mut view = self.mods.view(&self.facts, self.stacked);
        if let Some(why) = self.stays() {
            view.said = why.join(" ").into();
            view.help = view.said.clone();
        }
        view
    }

    pub fn settings_view(&self) -> ui::SettingsView {
        let last = self.news.last_checked(&self.facts);
        let pad = self.input == Input::Pad;
        let mut view = self.settings.view(&self.facts, last, pad);
        if self.asks_about_keys() {
            view.help = "Nothing is changed yet.".into();
            view.said = "".into();
            view.amber = false;
        }
        if let Some(why) = self.stays() {
            view.said = why.join(" ").into();
            view.help = view.said.clone();
            view.amber = false;
        }
        view
    }

    /// The question about a key in use is open.
    fn asks_about_keys(&self) -> bool {
        let another = Action::Settings(settings_page::Do::AnotherKey);
        self.dialog
            .as_ref()
            .is_some_and(|d| d.buttons.contains(&another))
    }

    /// A function waits for its key: the window gives what is pressed to [`Self::pressed`].
    pub fn waits_for_key(&self) -> bool {
        self.dialog.is_none() && self.screen == Screen::Settings && self.settings.keys.waits()
    }

    /// A key, a mouse button or the wheel, while a function waits for one. `repeat`: it is still held.
    pub fn pressed(&mut self, p: Pressed, repeat: bool) -> Vec<Effect> {
        if self.waits_for_key() {
            self.settings.pressed(p, repeat);
        }
        self.after_settings()
    }

    /// Another window is in front: no function waits any more.
    pub fn left(&mut self) {
        self.settings.keys.stop();
    }

    /// The save of keys ended, and these are the keys of all profiles now. `None`: newer ones are shown.
    pub fn keys_saved(&mut self, how: KeysSaved, view: impl Into<Option<KeysView>>) -> Vec<Effect> {
        let seen = self.screen == Screen::Settings && self.dialog.is_none();
        if let Some(why) = self.settings.keys_saved(how, view.into(), seen) {
            // Settings says it itself. Home has a line for it too.
            if self.screen != Screen::Settings {
                self.note = Some(("Your key was not saved.".into(), why));
            }
        }
        self.after_settings()
    }

    pub fn news_view(&self) -> ui::NewsView {
        let mut view = self.news.view(&self.facts, self.others_wait());
        if let Some(why) = self.stays() {
            view.said = why.join(" ").into();
            view.help = view.said.clone();
        }
        view
    }

    /// How the page lies in its window: for the input that comes next.
    pub fn set_lie(&mut self, lie: Lie) {
        self.lie = lie;
    }

    pub fn set_dialog_lie(&mut self, lie: DialogLie) {
        self.dialog_lie = if self.dialog().is_some() { lie } else { DialogLie::default() };
    }

    /// A part of the Mods page's work ended, or goes on. What is in the profiles is read later: the
    /// names are right at once.
    pub fn mods_did(&mut self, turn: u64, did: mods::Did) -> Vec<Effect> {
        if let Some(names) = self.mods.after(&did, &self.facts) {
            self.set_facts(names);
        }
        self.mods.did(turn, did, &self.facts);
        self.after_mods()
    }

    pub fn settings_read(&mut self, text: Result<String, String>) {
        self.facts.settings = text;
    }

    /// The keys of all profiles, as the next start of each gives them.
    pub fn keys_read(&mut self, view: KeysView) {
        self.settings.keys_read(view);
    }

    /// How the game's code runs, read at the same times as the file.
    pub fn speed_read(&mut self, speed: Speed) {
        self.facts.speed = speed;
    }

    /// `result`: what is in the file now, or why the change is not in it.
    pub fn settings_saved(&mut self, result: Result<String, String>) {
        self.settings
            .saved(&result.as_ref().map(drop).map_err(Clone::clone));
        if let Ok(text) = result {
            self.facts.settings = Ok(text);
        }
    }

    pub fn update_check_saved(&mut self, on: bool, result: Result<(), String>) -> Vec<Effect> {
        self.settings.saved(&result);
        match result {
            Ok(()) => {
                self.facts.update_check = on;
                if !on {
                    self.facts.release = None;
                }
                if self.screen == Screen::News {
                    self.news.turned(&self.facts);
                }
            }
            Err(why) if self.screen == Screen::News => {
                self.dialog = Some(Dialog {
                    title: "NOT SAVED".into(),
                    text: why,
                    buttons: vec![Action::Close],
                    width: 640.0,
                    ..Dialog::default()
                });
            }
            Err(_) => {}
        }
        self.after_news()
    }

    /// What is known from earlier release checks.
    pub fn set_last_check(&mut self, last: LastCheck) {
        self.news.set_last(last);
    }

    pub fn releases_checked(&mut self, result: Result<Look, String>, last: LastCheck) {
        self.news.checked(result, last, &self.facts);
        // The check may have been turned off meanwhile.
        if self.facts.update_check {
            self.facts.release = self.news.newer();
        }
    }

    /// A letter was typed where no text is written. Returns whether it means something here.
    pub fn letter(&mut self, letter: &str) -> bool {
        let used = self.dialog().is_none()
            && self.entry.is_none()
            && match self.screen {
                Screen::Setup => self.setup.letter(letter),
                Screen::Mods => self.mods.letter(letter),
                Screen::Settings => {
                    let used = self.settings.letter(letter, &self.facts);
                    // It only asks: there is nothing to do yet.
                    let asked = self.after_settings();
                    debug_assert!(asked.is_empty());
                    used
                }
                _ => false,
            };
        if used {
            self.input = Input::Keys;
        }
        used
    }

    /// The wheel over a list, by rows.
    pub fn scroll(&mut self, by: isize) {
        if self.screen == Screen::Mods {
            self.mods.scroll(by);
        } else {
            self.setup.scroll(by);
        }
    }

    /// What the game must wait for.
    pub fn waits_for(&self) -> Option<&'static str> {
        self.others_wait().or(self.news.waits())
    }

    /// The same, without an update.
    fn others_wait(&self) -> Option<&'static str> {
        let copy = self.setup.is_copying();
        self.busy
            .or(self.saving_keys())
            .or(copy.then_some("Setup is copying mod files..."))
            .or(self.mods.waits_for())
    }

    /// Files are being deleted, and the game must wait for the lock of that.
    pub fn set_tidying(&mut self, on: bool) {
        self.set_held(on.then_some("Deleting files that are not needed any more..."));
    }

    /// The launcher looks for work that was cut short. It takes no time, but a game that is started
    /// now would wait for it with no window.
    pub fn set_looking(&mut self) {
        self.set_held(Some("Looking at your Open-R63 folder..."));
    }

    fn set_held(&mut self, what: Option<&'static str>) {
        self.held = what;
        self.hold();
    }

    /// The save has the lock that a game and a change of the profiles need.
    fn saving_keys(&self) -> Option<&'static str> {
        self.settings
            .keys
            .is_saving()
            .then_some("Saving your keys...")
    }

    /// Tells the Mods page what it has to wait for.
    fn hold(&mut self) {
        let what = self.saving_keys().or(self.held).or(self.news.waits());
        if self.mods.held != what {
            self.mods.held = what;
            self.mods.settle(&self.facts);
        }
    }

    /// The size of the screen that the window is on, when it is known.
    pub fn set_screen_size(&mut self, size: Option<(u32, u32)>) {
        self.settings.screen = size;
    }

    pub fn set_stacked(&mut self, stacked: bool) {
        self.stacked = stacked;
        if !stacked {
            self.mods.leave_text();
            self.settings.leave_text();
        }
        self.keep_spot();
        self.tell_setup();
    }

    /// The focus is never on something that is not there any more.
    fn keep_spot(&mut self) {
        if !self.spots().contains(&self.spot) {
            self.spot = Spot::Row;
        }
    }

    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    fn profile(&self) -> &Profile {
        static NONE: LazyLock<Profile> = LazyLock::new(Profile::default);
        self.facts.profiles.get(self.selected).unwrap_or(&NONE)
    }

    fn trouble_of(&self, name: &str) -> Option<&Trouble> {
        let found = self.trouble.iter().find(|(n, _)| n == name);
        found.map(|(_, t)| t).filter(|_| !self.facts.game_missing)
    }

    /// Vanilla needs Steam's Verify first.
    fn blocked(&self, p: &Profile) -> bool {
        p.name == VANILLA && !self.facts.vanilla_ready && !self.facts.game_missing
    }

    fn only_vanilla(&self) -> bool {
        self.facts.profiles.len() <= 1
    }

    // ---- Input

    /// Does what a button or a key means here.
    pub fn act(&mut self, act: Act, from: Input) -> Vec<Effect> {
        self.input = from;
        if act == Act::Report {
            return self.open_report();
        }
        self.news.busy = self.others_wait();
        if self.dialog().is_some() {
            return self.act_in_dialog(act);
        }
        if let Some(e) = &mut self.entry {
            let how = e.act(act, from == Input::Pad, self.stacked);
            return self.wrote(how);
        }
        match act {
            _ if self.waits_for_key() => {
                self.settings
                    .act(act, from, &self.facts, self.lie, self.stacked);
                return self.after_settings();
            }
            Act::AskQuit => {
                self.settings.close_list();
                self.ask_quit();
                return Vec::new();
            }
            _ if self.screen == Screen::Setup => {
                self.setup.act(act, from);
                return self.after_setup();
            }
            _ if self.screen == Screen::Settings && self.settings.is_open() => {
                self.settings
                    .act(act, from, &self.facts, self.lie, self.stacked);
                return self.after_settings();
            }
            Act::Tab(i) => return self.go(i),
            // A folder can hold thousands of others.
            Act::PrevTab | Act::NextTab
                if self.screen == Screen::Mods && self.mods.in_folders() =>
            {
                self.mods.leaf(if act == Act::NextTab { 1 } else { -1 });
            }
            Act::PrevTab | Act::NextTab => {
                if let Some(at) = PAGES.iter().position(|p| *p == self.screen) {
                    let n = PAGES.len();
                    return self.go((at + if act == Act::NextTab { 1 } else { n - 1 }) % n);
                }
            }
            _ => {
                return match self.screen {
                    Screen::Mods => {
                        self.mods
                            .act(act, from, &self.facts, self.lie, self.stacked);
                        self.after_mods()
                    }
                    Screen::Settings => {
                        self.settings
                            .act(act, from, &self.facts, self.lie, self.stacked);
                        self.after_settings()
                    }
                    Screen::News => {
                        self.news.act(act, &self.facts, self.lie, self.stacked);
                        self.after_news()
                    }
                    _ => self.act_at_home(act),
                };
            }
        }
        Vec::new()
    }

    fn go(&mut self, page: usize) -> Vec<Effect> {
        let to = PAGES[page.min(PAGES.len() - 1)];
        if std::mem::replace(&mut self.screen, to) == to {
            return Vec::new();
        }
        match to {
            Screen::News => {
                self.news.opened(&self.facts);
                self.after_news()
            }
            Screen::Settings => {
                self.settings.opened();
                vec![Effect::ReadSettings]
            }
            _ => Vec::new(),
        }
    }

    /// RETURN.
    fn leave(&mut self) {
        if self.facts.set_up {
            self.screen = Screen::Home;
        } else {
            self.ask_quit();
        }
    }

    /// Everything that can have the focus, in Tab order.
    fn spots(&self) -> Vec<Spot> {
        let mut out = vec![Spot::Row];
        if self.only_vanilla() {
            out.push(Spot::Add);
        }
        out.extend((0..self.actions().len()).map(Spot::Preview));
        out.push(Spot::Play);
        if !self.stacked {
            out.push(Spot::Quit);
        }
        out
    }

    fn act_at_home(&mut self, act: Act) -> Vec<Effect> {
        match act {
            Act::Up | Act::Down | Act::Left | Act::Right => self.step(act),
            Act::NextArea | Act::PrevArea => {
                // The preview's buttons are one area.
                let mut areas = self.spots();
                areas.retain(|s| !matches!(s, Spot::Preview(i) if *i > 0));
                let here = match self.spot {
                    Spot::Preview(_) => Spot::Preview(0),
                    s => s,
                };
                let at = areas.iter().position(|s| *s == here).unwrap_or(0);
                let n = areas.len();
                self.spot = areas[(at + if act == Act::NextArea { 1 } else { n - 1 }) % n];
            }
            Act::Activate => return self.activate(),
            // On the keyboard Esc does not quit: it is pressed by habit.
            Act::Back if self.spot != Spot::Row => self.spot = Spot::Row,
            Act::Back if self.input == Input::Pad => self.ask_quit(),
            Act::Secondary => {
                let edits = [Action::Repair, Action::ShowChanged];
                if let Some(a) = self.actions().into_iter().find(|a| edits.contains(a)) {
                    return self.run(a);
                }
            }
            Act::Refresh => {
                if self.facts.game_missing || self.blocked(self.profile()) {
                    return self.run(Action::CheckAgain);
                } else if self.facts.folder_changed && self.waits_for().is_none() {
                    return self.open_setup(true);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn step(&mut self, act: Act) {
        let rows = self.facts.profiles.len();
        let buttons = self.actions().len();
        let below_list = if self.only_vanilla() {
            Spot::Add
        } else if self.stacked && buttons > 0 {
            Spot::Preview(0)
        } else if self.stacked {
            Spot::Play
        } else {
            Spot::Quit
        };
        let below_add = match below_list {
            Spot::Add if self.stacked && buttons > 0 => Spot::Preview(0),
            Spot::Add if self.stacked => Spot::Play,
            _ => Spot::Quit,
        };
        let right_of_list = if buttons > 0 {
            Spot::Preview(0)
        } else {
            Spot::Play
        };
        self.spot = match (self.spot, act) {
            (Spot::Row, Act::Up) if self.selected > 0 => {
                self.select(self.selected - 1);
                Spot::Row
            }
            (Spot::Row, Act::Down) if self.selected + 1 < rows => {
                self.select(self.selected + 1);
                Spot::Row
            }
            (Spot::Row, Act::Down) => below_list,
            (Spot::Row | Spot::Add, Act::Right) => right_of_list,
            (Spot::Add, Act::Up) => Spot::Row,
            (Spot::Add, Act::Down) => below_add,
            (Spot::Preview(0), Act::Up | Act::Left) if self.stacked && self.only_vanilla() => {
                Spot::Add
            }
            (Spot::Preview(0), Act::Up | Act::Left) => Spot::Row,
            (Spot::Preview(i), Act::Up | Act::Left) => Spot::Preview(i - 1),
            (Spot::Preview(i), Act::Right | Act::Down) if i + 1 < buttons => Spot::Preview(i + 1),
            (Spot::Preview(_), Act::Down) => Spot::Play,
            (Spot::Play, Act::Up) if buttons > 0 => Spot::Preview(buttons - 1),
            (Spot::Play, Act::Up) if self.stacked && self.only_vanilla() => Spot::Add,
            (Spot::Play, Act::Up) => Spot::Row,
            (Spot::Play, Act::Left) if !self.stacked => Spot::Quit,
            (Spot::Quit, Act::Right) => Spot::Play,
            (Spot::Quit, Act::Up) if self.only_vanilla() => Spot::Add,
            (Spot::Quit, Act::Up) => Spot::Row,
            (s, _) => s,
        };
    }

    fn select(&mut self, i: usize) {
        if i < self.facts.profiles.len() && i != self.selected {
            self.selected = i;
            self.note = None;
        }
    }

    fn activate(&mut self) -> Vec<Effect> {
        match self.spot {
            Spot::Row if self.facts.game_missing => self.run(Action::FindFolder),
            Spot::Row if self.blocked(self.profile()) => self.run(Action::OpenSteam),
            Spot::Row | Spot::Play => self.play(),
            Spot::Add => self.run(Action::Import),
            Spot::Preview(i) => match self.actions().get(i) {
                Some(a) => self.run(*a),
                None => Vec::new(),
            },
            Spot::Quit => {
                self.ask_quit();
                Vec::new()
            }
        }
    }

    /// PLAY: starts the selected profile, or says why it cannot.
    fn play(&mut self) -> Vec<Effect> {
        let p = self.profile();
        let title = p.title().to_uppercase();
        if p.name.is_empty() || self.waits_for().is_some() || self.news.not_back().is_some() {
            return Vec::new();
        }
        if self.facts.game_missing {
            self.dialog = Some(Dialog {
                title: format!("{title} CAN'T START"),
                text: "Raven Shield's game folder isn't where it was. It may have moved, or its \
                       drive isn't connected. Nothing was started."
                    .into(),
                path: Some(self.facts.game_dir.display().to_string()),
                buttons: vec![Action::FindFolder, Action::Cancel],
                primary: true,
                width: 660.0,
                ..Dialog::default()
            });
        } else if self.blocked(p) {
            self.dialog = Some(Dialog {
                title: "VANILLA NEEDS STEAM VERIFY".into(),
                text: format!("{} {}", self.why_blocked(), IN_STEAM),
                buttons: vec![Action::OpenSteam, Action::Cancel],
                primary: true,
                width: 660.0,
                ..Dialog::default()
            });
        } else if !self.pad_told && self.pad.is_some_and(|p| !p.game_supports) {
            self.pad_told = true;
            self.dialog = Some(Dialog {
                title: "CONTROLLER NOT IN THE GAME YET".into(),
                text: "This controller works in the launcher, but not in the game yet. You will \
                       need mouse and keyboard to play."
                    .into(),
                buttons: vec![Action::PlayAnyway, Action::Cancel],
                primary: true,
                focus: 1,
                width: 580.0,
                ..Dialog::default()
            });
        } else {
            return vec![Effect::Play(p.name.clone())];
        }
        Vec::new()
    }

    /// Every way out leads here, or through [`Self::may_close`].
    fn ask_quit(&mut self) {
        if self.ask_stop() {
            return;
        }
        let back = self.press("B");
        self.dialog = Some(Dialog {
            title: "QUIT OPEN-R63?".into(),
            text: format!(
                "Your profiles, saves and settings are kept. {back} or Cancel goes back{}.",
                if self.screen == Screen::Setup {
                    ""
                } else {
                    " to Profiles"
                }
            ),
            buttons: vec![Action::Quit, Action::Cancel],
            focus: 1,
            width: 500.0,
            ..Dialog::default()
        });
    }

    fn act_in_dialog(&mut self, act: Act) -> Vec<Effect> {
        let keys = self.input == Input::Keys;
        let lie = self.dialog_lie;
        let Some(d) = self.dialog_mut() else {
            return Vec::new();
        };
        let n = d.buttons.len();
        let scrolls = d.lines.len() > LINES && !lie.whole_list;
        match act {
            Act::Down if lie.at + 1.0 < lie.beyond => {
                return vec![Effect::ScrollDialog((lie.at + lie.step).min(lie.beyond))];
            }
            // First back through the buttons.
            Act::Up if d.focus > 0 => d.focus -= 1,
            Act::Up if lie.at > 1.0 && !(scrolls && d.scroll > 0) => {
                return vec![Effect::ScrollDialog((lie.at - lie.step).max(0.0))];
            }
            Act::Down if scrolls && d.scroll < d.lines.len() - LINES => d.scroll += 1,
            Act::Up if scrolls => d.scroll = d.scroll.saturating_sub(1),
            Act::Secondary => d.tick(),
            Act::Left | Act::Up => d.focus = d.focus.saturating_sub(1),
            Act::Right | Act::Down => d.focus = (d.focus + 1).min(n - 1),
            Act::NextArea => d.focus = (d.focus + 1) % n,
            Act::PrevArea => d.focus = (d.focus + n - 1) % n,
            Act::Back => match d.back {
                // The pad's B leaves one mod out; Escape leaves the import, as it leaves all else.
                Some(SKIP) if keys => {
                    return self.run(Action::Mods(mods::Do::CancelImport));
                }
                Some(a) => return self.run(a),
                None => self.dialog = None,
            },
            Act::Activate => {
                let a = d.buttons[d.focus];
                return self.run(a);
            }
            _ => {}
        }
        Vec::new()
    }

    /// A click on something of Home or of the dialog.
    pub fn click(&mut self, area: ui::Area, index: usize) -> Vec<Effect> {
        self.input = Input::Mouse;
        if area == ui::Area::Report {
            return self.open_report();
        }
        self.news.busy = self.others_wait();
        if let Some(d) = self.dialog_mut() {
            if area == ui::Area::Dialog && index < d.buttons.len() {
                d.focus = index;
                let a = d.buttons[index];
                return self.run(a);
            }
            if area == ui::Area::Field {
                d.tick();
            }
            return Vec::new();
        }
        if let Some(e) = &mut self.entry {
            let place = match area {
                // The click is where the caret goes. It does not end the writing.
                ui::Area::Field => {
                    e.at = if e.grid { e.at } else { Place::Field };
                    return Vec::new();
                }
                ui::Area::Clear => Place::Clear,
                ui::Area::Key => Place::Key(index),
                ui::Area::Dialog if index == 0 => Place::Save,
                ui::Area::Dialog => Place::Cancel,
                _ => return Vec::new(),
            };
            let how = e.press(place);
            return self.wrote(how);
        }
        if self.screen == Screen::Setup {
            self.setup.click(area, index);
            return self.after_setup();
        }
        match self.screen {
            Screen::Mods => {
                self.mods.click(area, index, &self.facts);
                return self.after_mods();
            }
            Screen::Settings => {
                self.settings.click(area, index, &self.facts);
                return self.after_settings();
            }
            Screen::News => {
                self.news.click(area, index, &self.facts);
                return self.after_news();
            }
            _ => {}
        }
        let spot = match area {
            ui::Area::List => {
                self.select(index);
                self.spot = Spot::Row;
                return Vec::new();
            }
            ui::Area::Add => Spot::Add,
            ui::Area::Preview => Spot::Preview(index),
            ui::Area::Play => Spot::Play,
            ui::Area::Quit => Spot::Quit,
            _ => return Vec::new(),
        };
        if !self.spots().contains(&spot) {
            return Vec::new();
        }
        self.spot = spot;
        self.activate()
    }

    /// The field was changed with a keyboard. Returns what is in it now.
    pub fn typed(&mut self, text: &str) -> String {
        self.input = Input::Keys;
        match &mut self.entry {
            Some(e) => {
                e.typed(text);
                e.text.clone()
            }
            None => String::new(),
        }
    }

    fn wrote(&mut self, how: Outcome) -> Vec<Effect> {
        match how {
            Outcome::Open => return Vec::new(),
            Outcome::Cancelled => self.entry = None,
            Outcome::Written(text) => {
                self.entry = None;
                // Only that page asks for text.
                self.mods.written(text);
                return self.after_mods();
            }
        }
        Vec::new()
    }

    /// Another pad is in use.
    pub fn pad_used(&mut self, pad: PadNow) {
        self.pad = Some(pad);
    }

    /// The pad in use is gone, or the pads were closed for the game. The focus stays, and the
    /// hints show keys.
    pub fn pad_unplugged(&mut self) {
        self.pad = None;
        if self.input == Input::Pad {
            self.input = Input::Keys;
        }
    }

    /// The pad's buttons have the PlayStation's shapes.
    pub fn shapes(&self) -> bool {
        self.pad.is_some_and(|p| p.kind == PadKind::PlayStation)
    }

    /// The step of a setting that is nearest to where its knob is held.
    pub fn slide(&self, index: usize, share: f32) -> ui::Slide {
        self.settings.slide(index, share, &self.facts)
    }

    /// The knob of a setting was let go.
    pub fn slid(&mut self, index: usize, share: f32) -> Vec<Effect> {
        self.input = Input::Mouse;
        if self.dialog().is_none() && self.screen == Screen::Settings {
            self.settings.slid(index, share, &self.facts);
        }
        self.after_settings()
    }

    /// The pointer moved. Returns whether that changes the screen.
    pub fn pointer(&mut self) -> bool {
        std::mem::replace(&mut self.input, Input::Mouse) != Input::Mouse
    }

    /// The window that is on top.
    fn dialog(&self) -> Option<&Dialog> {
        let report = self.report.as_ref().map(|r| &r.dialog);
        report.or(self.dialog.as_ref())
    }

    fn dialog_mut(&mut self) -> Option<&mut Dialog> {
        let report = self.report.as_mut().map(|r| &mut r.dialog);
        report.or(self.dialog.as_mut())
    }

    /// The windows of a bug report. After a crash they begin with the run that crashed.
    fn open_report(&mut self) -> Vec<Effect> {
        // The player writes a name, or a function waits for its key.
        if self.report.is_some() || self.entry.is_some() || self.waits_for_key() {
            return Vec::new();
        }
        let run = self.dialog.as_ref().and_then(|d| d.crashed.clone());
        self.reports += 1;
        self.report = Some(ReportPage::new(self.reports, run));
        vec![Effect::ReadRuns]
    }

    /// The runs that a bug report can be about, the newest first.
    pub fn runs_read(&mut self, mut runs: Vec<Run>) {
        for r in &mut runs {
            r.crashed |= self.crashed.contains(&r.name);
        }
        if let Some(r) = &mut self.report {
            r.runs_read(runs);
        }
    }

    pub fn is_making_report(&self) -> bool {
        self.report.as_ref().is_some_and(ReportPage::is_making)
    }

    #[cfg(test)]
    pub fn hold_report(&mut self, on: bool) {
        self.report = on.then(|| {
            let mut page = ReportPage::new(0, None);
            page.making();
            page
        });
    }

    /// The zip for a bug report was made, or not: why.
    pub fn report_made(&mut self, turn: u64, how: Result<Report, String>) {
        if let Some(r) = &mut self.report {
            r.made(turn, how);
        }
    }

    fn run(&mut self, a: Action) -> Vec<Effect> {
        if let Action::Report(d) = a {
            // What was open before is still there after it.
            return match (d, &mut self.report) {
                (report_page::Do::Open, _) => self.open_report(),
                (report_page::Do::Close, _) => {
                    self.report = None;
                    Vec::new()
                }
                (d, Some(r)) => r.run(d),
                (_, None) => Vec::new(),
            };
        }
        let report = self.dialog.as_ref().and_then(|d| d.report.clone());
        let check = self.dialog.as_ref().and_then(|d| d.check.as_ref());
        let check = check.is_some_and(|c| c.1);
        // The report is read beside the question whether to play again.
        if a != Action::ShowReport {
            self.dialog = None;
        }
        let name = self.profile().name.clone();
        match a {
            Action::OpenSteam => return vec![Effect::OpenSteam],
            Action::CheckAgain if self.busy.is_none() => {
                self.busy = Some("Looking at the game folder...");
                return vec![Effect::CheckAgain];
            }
            Action::Repair if self.busy.is_none() && self.mods.held.is_none() => {
                self.busy = Some("Repairing the profile...");
                return vec![Effect::Repair(name)];
            }
            Action::CheckAgain | Action::Repair => {}
            Action::ShowChanged => {
                let n = self.facts.changed_files.len();
                self.dialog = Some(Dialog {
                    title: "CHANGED FILES".into(),
                    text: format!(
                        "Mods changed {} in your Steam folder. Steam's Verify puts them back.",
                        count(n, "stock file")
                    ),
                    lines: self.facts.changed_files.clone(),
                    buttons: vec![Action::Close],
                    width: 660.0,
                    ..Dialog::default()
                });
            }
            // Setup changes the same files.
            Action::FindFolder if self.waits_for().is_some() => {}
            Action::FindFolder => return self.open_setup(false),
            Action::Import => {
                self.screen = Screen::Mods;
                self.mods.start_import(self.input, &self.facts);
                return self.after_mods();
            }
            Action::Manage => {
                self.screen = Screen::Mods;
                self.mods.select(&name, &self.facts);
            }
            Action::ShowLog => {
                let log = self.trouble_of(&name).and_then(|t| t.report.clone());
                return log.map(Effect::OpenFile).into_iter().collect();
            }
            Action::ShowReport => return report.map(Effect::OpenFile).into_iter().collect(),
            Action::PlayAgain | Action::PlayAnyway => return self.play(),
            // An update may have begun to swap its files while the question was open.
            Action::Quit if self.ask_stop() => {}
            Action::Quit => return vec![Effect::Quit],
            Action::Close | Action::Cancel => {}
            Action::Setup(d) => {
                self.setup.run(d, self.input);
                return self.after_setup();
            }
            Action::Mods(d) => {
                self.mods.run(d, self.input, &self.facts, check);
                return self.after_mods();
            }
            Action::Settings(d) => {
                self.settings.run(d, check, &self.facts);
                return self.after_settings();
            }
            Action::Report(_) => {}
        }
        Vec::new()
    }

    // ---- What became of it

    /// The game ended (not to be started again): what the player sees of it. When it did not get to
    /// its menu, [`Self::files_checked`] comes after it.
    pub fn ended(&mut self, profile: &str, how: Ended) {
        if let Some(i) = self.facts.profiles.iter().position(|p| p.name == profile) {
            self.select(i);
        }
        self.spot = Spot::Row;
        self.dialog = None;
        self.report = None;
        self.entry = None;
        let title = self.profile().title().to_string();
        match how {
            Ended::Quit | Ended::Restart => {
                self.trouble.retain(|(n, _)| n != profile);
            }
            Ended::AlreadyRunning => self.already_running(),
            Ended::Crashed {
                report,
                session,
                reached_menu,
            } => {
                let crashed = session.and_then(|s| Some(s.file_name()?.to_str()?.to_string()));
                self.crashed.extend(crashed.clone());
                self.trouble.retain(|(n, _)| n != profile);
                if !reached_menu {
                    let looks = Trouble {
                        report: report.clone(),
                        looked: Looked::Now,
                        ..Trouble::default()
                    };
                    self.trouble.push((profile.to_string(), looks));
                }
                let mut buttons = vec![REPORT, Action::PlayAgain, Action::Close];
                if report.is_some() {
                    buttons.insert(0, Action::ShowReport);
                }
                self.dialog = Some(Dialog {
                    title: "THE GAME CRASHED".into(),
                    text: if reached_menu {
                        format!("{title} stopped with an error.")
                    } else {
                        format!("{title} stopped with an error before its main menu.")
                    },
                    focus: buttons.len() - 1,
                    buttons,
                    width: 500.0,
                    report,
                    crashed,
                    ..Dialog::default()
                });
            }
            Ended::GraphicsLost(why) => {
                self.trouble.retain(|(n, _)| n != profile);
                let buttons = vec![REPORT, Action::PlayAgain, Action::Close];
                self.dialog = Some(Dialog {
                    title: "THE GAME STOPPED".into(),
                    text: why,
                    focus: buttons.len() - 1,
                    buttons,
                    width: 660.0,
                    ..Dialog::default()
                });
            }
            Ended::CouldNotStart(why) => {
                self.dialog = Some(Dialog {
                    title: format!("{} CAN'T START", title.to_uppercase()),
                    text: why,
                    buttons: vec![REPORT, Action::Close],
                    focus: 1,
                    width: 660.0,
                    ..Dialog::default()
                });
            }
        }
    }

    /// The files of a profile were looked at, because the game `how` ended before its menu; `None`:
    /// that broke off.
    pub fn files_checked(&mut self, profile: &str, how: &Ended, found: Option<Trouble>) {
        let marked = self.trouble.iter_mut().find(|(n, _)| n == profile);
        match (how, marked) {
            // Without damaged files the reason lies elsewhere, and the profile is not marked.
            (Ended::CouldNotStart(why), marked) => {
                let Some(t) = found.filter(|t| !t.damaged.is_empty()) else {
                    return;
                };
                let why = Some(why.clone());
                let t = Trouble { why, ..t };
                match marked {
                    Some((_, now)) => *now = t,
                    None => self.trouble.push((profile.to_string(), t)),
                }
            }
            (_, Some((_, now))) if now.looked == Looked::Now => {
                let found = found.unwrap_or(Trouble {
                    looked: Looked::Failed,
                    ..Trouble::default()
                });
                let report = now.report.take();
                *now = Trouble { report, ..found };
            }
            _ => {}
        }
        self.keep_spot();
    }

    /// Another game has the player's files.
    pub fn already_running(&mut self) {
        self.dialog = Some(Dialog {
            title: "THE GAME IS ALREADY RUNNING".into(),
            text: "Only one game runs at a time. Quit it first, then press PLAY.".into(),
            buttons: vec![Action::Close],
            width: 500.0,
            ..Dialog::default()
        });
    }

    /// The game folder was read again, or could not be: why. Without `facts` the old ones stay.
    pub fn checked(&mut self, facts: impl Into<Option<Facts>>, result: Result<(), String>) {
        self.busy = None;
        self.set_facts_if_any(facts.into());
        self.note = None;
        if let Err(why) = result {
            self.note = Some(("The game folder could not be checked.".into(), why));
        } else if self.facts.vanilla_ready && !self.facts.game_missing {
            self.note = Some((
                "The game folder is as Steam ships it.".into(),
                "Vanilla is ready to play.".into(),
            ));
        }
    }

    fn set_facts_if_any(&mut self, facts: Option<Facts>) {
        if let Some(facts) = facts {
            self.set_facts(facts);
        }
    }

    /// A repair of the profile ended. Without `facts` the old ones stay.
    pub fn repaired(
        &mut self,
        name: &str,
        facts: impl Into<Option<Facts>>,
        result: Result<RepairReport, RepairError>,
    ) {
        self.busy = None;
        let facts = facts.into();
        match result {
            Ok(r) => {
                self.trouble.retain(|(n, _)| n != name);
                self.set_facts_if_any(facts);
                self.spot = Spot::Row;
                self.note = Some((
                    format!("Repaired: {} copied back.", count(r.copied.len(), "file")),
                    "Nothing else in the profile was changed.".into(),
                ));
            }
            Err(RepairError::SourceGone) => {
                if let Some((_, t)) = self.trouble.iter_mut().find(|(n, _)| n == name) {
                    t.source_gone = true;
                }
                self.set_facts_if_any(facts);
                if self.profile().name == name && !self.actions().is_empty() {
                    self.spot = Spot::Preview(0);
                }
            }
            Err(RepairError::Io(why)) => {
                self.set_facts_if_any(facts);
                self.dialog = Some(Dialog {
                    title: "THE REPAIR STOPPED".into(),
                    text: why,
                    buttons: vec![Action::Close],
                    width: 660.0,
                    ..Dialog::default()
                });
            }
        }
    }

    // ---- What is shown

    /// The buttons of the selected profile's preview.
    fn actions(&self) -> Vec<Action> {
        let p = self.profile();
        if self.facts.game_missing {
            vec![Action::FindFolder, Action::CheckAgain]
        } else if self.blocked(p) {
            let mut out = vec![Action::OpenSteam, Action::CheckAgain];
            if !self.facts.changed_files.is_empty() {
                out.push(Action::ShowChanged);
            }
            out
        } else if let Some(t) = self.trouble_of(&p.name) {
            let mut out = Vec::new();
            if t.source_gone {
                out.push(Action::Import);
            } else if !t.damaged.is_empty() {
                out.push(Action::Repair);
            }
            if t.report.is_some() {
                out.push(Action::ShowLog);
            }
            out
        } else if p.name == VANILLA || self.stacked {
            Vec::new()
        } else {
            vec![Action::Manage]
        }
    }

    /// The long word for what is wrong with a profile, and the short one.
    fn status(&self, p: &Profile) -> (&'static str, &'static str) {
        if self.blocked(p) {
            ("NEEDS STEAM VERIFY", "VERIFY")
        } else if self.trouble_of(&p.name).is_some() {
            ("WON'T START", "FAILED")
        } else {
            ("", "")
        }
    }

    fn why_blocked(&self) -> String {
        match self.facts.changed_files.len() {
            0 => "Mods in your Steam folder may have changed stock files.".into(),
            n => format!(
                "Mods changed {} in your Steam folder.",
                count(n, "stock file")
            ),
        }
    }

    /// Brings `Shown` up to date.
    pub fn show(&self, shown: &ui::Shown<'_>) {
        shown.set_page(match self.screen {
            Screen::Setup => ui::Page::Setup,
            Screen::Home => ui::Page::Home,
            Screen::Mods => ui::Page::Mods,
            Screen::Settings => ui::Page::Settings,
            Screen::News => ui::Page::News,
        });
        shown.set_pad(self.input == Input::Pad);
        shown.set_home(self.home());
        shown.set_setup(self.setup.view());
        match self.screen {
            Screen::Mods => shown.set_mods(self.mods_view()),
            Screen::Settings => {
                let mut view = self.settings_view();
                // Rows that say the same stay: a knob that is held is in one of them.
                let now = shown.get_settings().rows;
                if now.iter().eq(view.rows.iter()) {
                    view.rows = now;
                }
                shown.set_settings(view);
            }
            Screen::News => shown.set_news(self.news_view()),
            _ => {}
        }
        shown.set_dialog(self.dialog_view());
        shown.set_entry(self.entry_view());
        shown.set_focus(self.focus());
        shown.set_hints(model(self.hints()));
    }

    pub fn focus(&self) -> ui::Focus {
        let entry = self.entry.as_ref().map(|e| match e.at {
            Place::Field => (ui::Area::Field, 0),
            Place::Clear => (ui::Area::Clear, 0),
            Place::Save => (ui::Area::Dialog, 0),
            Place::Cancel => (ui::Area::Dialog, 1),
            Place::Key(i) => (ui::Area::Key, i),
        });
        let (area, index) = match (self.dialog(), self.spot) {
            (Some(d), _) => (ui::Area::Dialog, d.focus),
            _ if entry.is_some() => entry.unwrap_or_default(),
            _ if self.screen == Screen::Setup => self.setup.focus(),
            _ if self.screen == Screen::Mods => self.mods.focus(),
            _ if self.screen == Screen::Settings => self.settings.focus(),
            _ if self.screen == Screen::News => self.news.focus(),
            (_, Spot::Row) => (ui::Area::List, 0),
            (_, Spot::Add) => (ui::Area::Add, 0),
            (_, Spot::Preview(i)) => (ui::Area::Preview, i),
            (_, Spot::Play) => (ui::Area::Play, 0),
            (_, Spot::Quit) => (ui::Area::Quit, 0),
        };
        ui::Focus {
            // The brackets are for those who steer without a pointer.
            shown: self.input != Input::Mouse,
            area,
            index: index as i32,
        }
    }

    pub fn dialog_view(&self) -> ui::DialogView {
        let Some(d) = self.dialog() else {
            return ui::DialogView::default();
        };
        ui::DialogView {
            open: true,
            title: d.title.as_str().into(),
            text: d.text.as_str().into(),
            path_key: match d.path_key {
                "" => "LAST SEEN",
                key => key,
            }
            .into(),
            path: match &d.path {
                Some(p) if d.path_whole => p.as_str().into(),
                p => p.as_deref().map(short_path).unwrap_or_default().into(),
            },
            path_whole: d.path_whole,
            lines: strings(d.lines.iter().map(String::as_str)),
            note: d.note.as_str().into(),
            pairs: pairs(d.pairs.iter().map(|(k, v)| (k.as_str(), v.clone()))),
            check: d
                .check
                .as_ref()
                .map(|c| c.0.as_str())
                .unwrap_or_default()
                .into(),
            checked: d.check.as_ref().is_some_and(|c| c.1),
            tail: d.tail.as_str().into(),
            scroll: d.scroll as i32,
            buttons: strings(d.buttons.iter().enumerate().map(|(i, a)| match i {
                0 if !d.use_it.is_empty() => d.use_it.as_str(),
                _ => a.label(),
            })),
            primary: if d.primary { 0 } else { -1 },
            width: d.width,
        }
    }

    pub fn entry_view(&self) -> ui::EntryView {
        let Some(e) = &self.entry else {
            return ui::EntryView::default();
        };
        let key = |k: osk::GridKey| {
            // With the pad's button and the keyboard's key that do the same.
            let (label, button, cap) = match k.does {
                Does::Type(a, b) => (if e.shift { b } else { a }.to_string(), "", ""),
                Does::Shift => ("SHIFT".into(), "", ""),
                Does::Space => ("SPACE".into(), "Y", ""),
                Does::Delete => ("DELETE".into(), "X", ""),
                Does::Cancel => ("CANCEL".into(), "B", "Esc"),
                Does::Done => ("DONE".into(), MENU, "Enter"),
            };
            ui::GridKeyView {
                label: label.into(),
                letter: matches!(k.does, Does::Type(..)),
                on: k.does == Does::Shift && e.shift,
                off: k.does == Does::Done && !e.can_save(),
                button: match self.input {
                    Input::Pad => pad_key(button),
                    // The wide layout has them in its hint row, and little room here.
                    Input::Keys if self.stacked => cap_key(cap),
                    _ => ui::Key::default(),
                },
                row: k.row as i32,
                col: k.col as i32,
                span: k.span as i32,
            }
        };
        let keys = if e.grid {
            osk::keys(self.stacked)
        } else {
            Vec::new()
        };
        ui::EntryView {
            open: true,
            title: e.title.as_str().into(),
            note: e.note.as_str().into(),
            problem: e.problem().unwrap_or_default().into(),
            text: e.text.as_str().into(),
            can_save: e.can_save(),
            // A dialog over it takes the keyboard, and so do its buttons.
            typing: self.dialog().is_none() && (e.grid || e.at == Place::Field),
            keys: model(keys.into_iter().map(key).collect()),
        }
    }

    pub fn home(&self) -> ui::HomeView {
        let f = &self.facts;
        let rows = f.profiles.iter().enumerate().map(|(i, p)| {
            let (status, status_short) = if f.game_missing && self.stacked && i == self.selected {
                // The open row stands in for the preview there. The closed rows leave it to the
                // strip above them.
                (FOLDER_MISSING, "MISSING")
            } else {
                self.status(p)
            };
            ui::Row {
                name: p.title().into(),
                parts: parts(p.title()),
                author: p.author().unwrap_or_default().into(),
                tag: if f.unread { "".into() } else { tag(p).into() },
                status: status.into(),
                status_short: status_short.into(),
                what: p.what.as_str().into(),
                saves: if f.unread { "".into() } else { saves(p).into() },
                reading: f.unread,
            }
        });
        let new = f.new_mods.len();
        let notice = if f.game_missing && self.stacked {
            // No room for more there.
            "Game folder missing".to_string()
        } else if f.game_missing {
            "Game folder missing: no profile can start".to_string()
        } else if f.folder_changed && new > 0 {
            format!("Game folder changed: {}", count(new, "new mod"))
        } else if f.folder_changed {
            "Game folder changed since setup".to_string()
        } else {
            String::new()
        };
        ui::HomeView {
            rows: model(rows.collect()),
            selected: self.selected as i32,
            notice: notice.into(),
            notice_amber: f.game_missing,
            off: f.game_missing,
            waits: self.waits_for().is_some() || self.news.not_back().is_some(),
            preview: self.preview(),
            help: self.help(),
        }
    }

    fn preview(&self) -> ui::Preview {
        let p = self.profile();
        let mut pairs: Vec<(&str, String)> = Vec::new();
        let mut status = self.status(p).0;
        let mut dense = false;
        if self.facts.game_missing {
            status = FOLDER_MISSING;
            pairs.push((
                "WHAT HAPPENED",
                "Raven Shield's folder was moved, renamed, or its drive isn't connected.".into(),
            ));
            pairs.push((
                "WHAT TO DO",
                "Connect the drive, or show the launcher where the folder is now. Your profiles \
                 and saves are safe."
                    .into(),
            ));
        } else if self.blocked(p) {
            dense = true;
            let why = format!("{} Mod profiles have their own copies.", self.why_blocked());
            pairs.push(("WHY", why));
            pairs.push(("IN STEAM", format!("{IN_STEAM} Then Check again.")));
        } else if let Some(t) = self.trouble_of(&p.name) {
            let (happened, to_do) = trouble_text(p, t);
            pairs.push(("WHAT HAPPENED", happened));
            pairs.push(("WHAT TO DO", to_do));
        } else if !self.facts.unread {
            pairs.push(("WHAT IT IS", p.what.clone()));
            pairs.extend(p.made.clone().map(|m| ("MADE FROM", m)));
            pairs.push(("SAVES", saves(p)));
            let last = p.last_played.map_or("Never".into(), local_date);
            pairs.push(("LAST PLAYED", last));
        }
        let pairs = pairs.into_iter().map(|(key, value)| ui::Pair {
            key: key.into(),
            value: value.into(),
        });
        let layers = p.layers.iter().map(|l| ui::Layer {
            name: l.title.as_str().into(),
            files: count(l.files, "file").into(),
        });
        ui::Preview {
            name: p.title().into(),
            author: p.author().unwrap_or_default().into(),
            status: status.into(),
            pairs: model(pairs.collect()),
            buttons: strings(self.actions().into_iter().map(Action::label)),
            layers: model(layers.collect()),
            dense,
            reading: self.facts.unread,
        }
    }

    /// How the player presses a button of the pad: its own name, or the key for it.
    fn press(&self, button: &'static str) -> &'static str {
        match (self.input, button) {
            (Input::Pad, "A") if self.shapes() => "Cross",
            (Input::Pad, "B") if self.shapes() => "Circle",
            (Input::Pad, "X") if self.shapes() => "Square",
            (Input::Pad, "Y") if self.shapes() => "Triangle",
            (Input::Pad, b) => b,
            (_, "B") => "Esc",
            (_, "A") => "Enter",
            (_, "X") => "F2",
            (_, "Y") => "F5",
            (_, b) => b,
        }
    }

    /// What Home says at its foot.
    pub fn help(&self) -> ui::Help {
        let f = &self.facts;
        let p = self.profile();
        let title = p.title();
        let (a, x, y) = (self.press("A"), self.press("X"), self.press("Y"));
        let before = |n: &News| n.before.as_ref().map(Before::in_words).unwrap_or_default();
        let mut amber = true;
        let mut short = None;
        let (head, text) = if let Some(why) = self.stays() {
            amber = false;
            why.map(String::from).into()
        } else if let Some(what) = self.waits_for() {
            amber = false;
            (
                what.to_string(),
                if self.mods.held == Some(what) {
                    "PLAY waits until that is done."
                } else {
                    "PLAY waits for it: the game needs the same files."
                }
                .to_string(),
            )
        } else if let Some(words) = self.news.not_back() {
            words
        } else if f.game_missing {
            short = Some("Raven Shield's game folder is missing.".to_string());
            (
                "Raven Shield's game folder can't be found. No profile can start until it's back."
                    .into(),
                format!(
                    "Press {a} to find the folder, or {y} to look again after you connect the drive."
                ),
            )
        } else if let Some((head, text)) = &self.note {
            amber = false;
            (head.clone(), text.clone())
        } else if self.blocked(p) {
            let why = match f.changed_files.len() {
                0 => "your mods may have changed stock files in the Steam folder.".into(),
                n => format!(
                    "your mods changed {} in the Steam folder.",
                    count(n, "stock file")
                ),
            };
            short = Some("Vanilla needs Steam Verify.".to_string());
            (
                format!("Vanilla needs Steam Verify: {why}"),
                format!(
                    "Press {a} to open it in Steam, then {y} to check again. Mod profiles work now."
                ),
            )
        } else if let Some(t) = self.trouble_of(&p.name) {
            let n = t.damaged.len();
            short = Some(format!("{title} won't start."));
            if t.source_gone {
                short = Some(format!("{title} can't be repaired."));
                let there = if n == 1 {
                    format!("{} isn't", some_files(&t.damaged))
                } else {
                    format!("{n} files aren't")
                };
                (
                    format!(
                        "{title} can't be repaired from {}: {there} there any more.",
                        p.source
                    ),
                    "Import the mod's pack folder to repair it. Other profiles are not affected."
                        .into(),
                )
            } else if n > 0 {
                let what = if n == 1 {
                    "a file is".into()
                } else {
                    format!("{n} files are")
                };
                (
                    format!("{title} won't start: {what} missing or damaged in its copy."),
                    format!(
                        "Press {x} to repair it; nothing else changes. Other profiles are not affected."
                    ),
                )
            } else {
                (
                    format!("{title} stopped with an error before its main menu."),
                    match t.looked {
                        Looked::Yes => {
                            "Its mod files are as they were copied. Other profiles are not affected."
                        }
                        Looked::Now => "Looking at its mod files...",
                        Looked::Failed => {
                            "Its mod files could not be checked. Other profiles are not affected."
                        }
                    }
                    .into(),
                )
            }
        } else if let Some(Before::ByHand(_)) = &self.news.before {
            before(&self.news)
        } else if f.folder_changed {
            amber = false;
            short = Some("Your game folder changed since setup.".to_string());
            let head = match &f.new_mods[..] {
                [] => "Your game folder changed since setup.".into(),
                mods => format!(
                    "Your game folder changed since setup: {} added.",
                    listed(mods)
                ),
            };
            let plays = if f.vanilla_ready {
                "Every profile"
            } else {
                "Every mod profile"
            };
            let make = if f.new_mods.is_empty() {
                ""
            } else {
                " and make their profiles"
            };
            (
                head,
                format!("Press {y} to run Setup again{make}. {plays} still plays."),
            )
        } else if f.unread {
            amber = false;
            (
                "Reading your profiles and saves...".into(),
                "PLAY works already.".into(),
            )
        } else if self.news.before.is_some() {
            amber = false;
            before(&self.news)
        } else if let Some(r) = &f.release {
            amber = false;
            short = Some(format!("Open-R63 {} is out. See News.", r.version));
            (
                format!(
                    "Open-R63 {} is out (you have {}).",
                    r.version,
                    env!("CARGO_PKG_VERSION")
                ),
                if self.news.can_update() {
                    format!(
                        "Released {}. The launcher can install it: see News.",
                        r.date
                    )
                } else {
                    format!("Released {}. See what changed under News.", r.date)
                },
            )
        } else {
            amber = false;
            (format!("{title} is ready to play."), p.what.clone())
        };
        ui::Help {
            short: short.unwrap_or_else(|| head.clone()).into(),
            head: head.into(),
            text: text.into(),
            amber,
        }
    }

    pub fn hints(&self) -> Vec<ui::Hint> {
        let pad = self.input == Input::Pad;
        // For the pad and for the keyboard: the buttons, then what they do.
        let hint = |face: &[&str], keys: &[&str], text: &str| {
            let of = if pad { face } else { keys };
            let key = |label: &&str| match pad {
                true => pad_key(label),
                false => cap_key(label),
            };
            ui::Hint {
                keys: model(of.iter().map(key).collect()),
                text: text.into(),
            }
        };
        let a = |text| hint(&["A"], &["Enter"], text);
        let b = |text| hint(&["B"], &["Esc"], text);
        let x = |text| hint(&["X"], &["F2"], text);
        let y = |text| hint(&["Y"], &["F5"], text);
        let quit = hint(&["B"], &["Ctrl", "Q"], "Quit");
        let pages = hint(&["LB", "RB"], &["Ctrl", "1-4"], "Pages");
        let choose = hint(&["+"], &["↑", "↓"], "Choose profile");
        if let Some(d) = self.dialog() {
            let select = if self.asks_about_keys() {
                "Choose"
            } else {
                "Select"
            };
            let mut out = vec![a(select), b("Cancel")];
            let lie = self.dialog_lie;
            if d.lines.len() > LINES && !lie.whole_list || lie.beyond >= 1.0 {
                out.insert(1, hint(&["+"], &["↑", "↓"], "Scroll"));
            }
            if d.check.is_some() {
                out.insert(
                    1,
                    x(if self.screen == Screen::Settings {
                        "Own keys on/off"
                    } else {
                        "Keep plans on/off"
                    }),
                );
            }
            // B is not always CANCEL. Escape is.
            if pad && d.back == Some(SKIP) {
                out.pop();
                out.push(b("Skip"));
            }
            return out;
        }
        if let Some(e) = &self.entry {
            let done = |text| hint(&[MENU], &["Enter"], text);
            return match (e.grid, e.at) {
                (true, at) if pad => {
                    let does = match at {
                        Place::Clear => "Clear",
                        Place::Key(i) => match osk::keys(self.stacked)[i].does {
                            Does::Type(..) => "Type",
                            Does::Shift => "Shift",
                            Does::Space => "Space",
                            Does::Delete => "Delete",
                            Does::Cancel => "Cancel",
                            Does::Done => "Done",
                        },
                        _ => "Select",
                    };
                    vec![a(does), x("Delete"), y("Space"), done("Done"), b("Cancel")]
                }
                (true, _) => vec![done("Done"), b("Cancel")],
                (_, Place::Clear) => vec![done("Clear"), b("Cancel")],
                (_, Place::Cancel) => vec![done("Cancel"), b("Cancel")],
                _ => vec![done("Save"), b("Cancel")],
            };
        }
        if self.screen != Screen::Home {
            let all = match self.screen {
                Screen::Mods => self.mods.hints(&self.facts),
                Screen::Settings => self.settings.hints(pad),
                Screen::News => self.news.hints(&self.facts),
                _ => self.setup.hints(),
            };
            let hints = all.into_iter().map(|(key, text)| match key {
                'P' => hint(&["LB", "RB"], &["Ctrl", "Tab"], &text),
                // B does the same as A.
                'S' => hint(&["A", "B"], &["Enter", "Esc"], &text),
                'A' => hint(&["A"], &["Enter"], &text),
                'B' => hint(&["B"], &["Esc"], &text),
                'X' => hint(&["X"], &["F2"], &text),
                'R' => hint(&["X"], &["R"], &text),
                'D' => hint(&["Y"], &["Del"], &text),
                '<' => hint(&["+"], &["Left"], &text),
                '>' => hint(&["+"], &["Right"], &text),
                'Y' => hint(&["Y"], &["F5"], &text),
                // On the keyboard a letter goes to the next name that begins with it.
                'L' if pad => hint(&["LB", "RB"], &[], &text),
                'L' => hint(&[], &["A-Z"], "Go to a name"),
                'V' => hint(&["+"], &["↑", "↓"], &text),
                _ => hint(&["+"], &["←", "→", "↑", "↓"], &text),
            });
            return hints.collect();
        }
        let p = self.profile();
        let mut out = match self.spot {
            Spot::Row if self.facts.game_missing => {
                vec![a("Find the folder"), y("Check again"), pages]
            }
            Spot::Row if self.blocked(p) => {
                let mut out = vec![a("Open in Steam")];
                if !self.facts.changed_files.is_empty() {
                    out.push(x("Show changed files"));
                }
                out.push(y("Check again"));
                out
            }
            Spot::Row => {
                let mut out = vec![a("Play")];
                let repair = self.actions().contains(&Action::Repair);
                if repair {
                    out.push(x("Repair"));
                }
                out.push(choose);
                if self.facts.folder_changed {
                    out.push(y("Run Setup again"));
                } else if !repair {
                    out.push(pages);
                }
                out
            }
            _ => {
                let does = match self.spot {
                    Spot::Play => "Play".to_string(),
                    Spot::Quit => "Quit".to_string(),
                    Spot::Add => sentence(Action::Import.label()),
                    Spot::Preview(i) => self
                        .actions()
                        .get(i)
                        .map_or(String::new(), |a| sentence(a.label())),
                    Spot::Row => unreachable!(),
                };
                let moves = hint(&["+"], &["←", "→"], "Move");
                return vec![a(&does), moves, b("Back to list")];
            }
        };
        out.push(quit);
        out
    }
}

/// The Menu button's sign.
const MENU: &str = "\u{2261}";

/// A key of the keyboard.
fn cap_key(label: &str) -> ui::Key {
    ui::Key {
        kind: ui::KeyKind::Cap,
        label: label.into(),
    }
}

/// A button of the pad, by its name; `+` is the D-pad.
fn pad_key(button: &str) -> ui::Key {
    ui::Key {
        kind: match button {
            "LB" | "RB" | MENU => ui::KeyKind::Shoulder,
            "+" => ui::KeyKind::Dpad,
            _ => ui::KeyKind::Face,
        },
        label: if button == "+" { "" } else { button }.into(),
    }
}

const IN_STEAM: &str =
    "Rainbow Six 3 > gear > Properties > Installed Files > Verify integrity of game files.";

/// What happened to a profile that ended before its menu, and what to do.
fn trouble_text(p: &Profile, t: &Trouble) -> (String, String) {
    let files = &t.damaged;
    if t.source_gone {
        let (them, those) = if files.len() == 1 {
            ("it was", "file")
        } else {
            ("they were", "files")
        };
        return (
            format!(
                "Repair stopped: {} no longer has {}; {them} moved, changed or deleted there. \
                 Nothing was changed.",
                p.source,
                some_files(files)
            ),
            format!(
                "Import {}'s pack folder, or put the {those} back, then Repair again.",
                p.title()
            ),
        );
    }
    if !files.is_empty() {
        let (is, those, ones) = match files.len() {
            1 => ("is", "that file", "the same one"),
            _ => ("are", "those files", "the same ones"),
        };
        return (
            format!(
                "The game stopped while loading: {} {is} missing or damaged in this profile's copy.",
                some_files(files)
            ),
            format!(
                "Repair copies back only {those}, if {} still has {ones}. Nothing else \
                 in the profile changes.",
                p.source
            ),
        );
    }
    let why = t.why.clone();
    (
        why.unwrap_or("The game stopped with an error before its main menu.".into()),
        match t.looked {
            Looked::Yes => "Its mod files are as they were copied. The log may say more.",
            Looked::Now => "Looking at its mod files...",
            Looked::Failed => "Its mod files could not be checked. The log may say more.",
        }
        .into(),
    )
}

/// `IronWrath.u` or `IronWrath.u and 2 more files`.
fn some_files(files: &[String]) -> String {
    let Some(first) = files.first() else {
        return "its files".into();
    };
    let name = first.rsplit('/').next().unwrap_or(first);
    match files.len() - 1 {
        0 => name.into(),
        n => format!("{name} and {}", count(n, "more file")),
    }
}

/// `1 file`, `2 files`.
pub(crate) fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// `A was`, `A and B were`, `A, B and C were`.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("{one} was"),
        [start @ .., last] => format!("{} and {last} were", start.join(", ")),
    }
}

/// `FIND THE FOLDER` as a hint says it: `Find the folder`.
pub(crate) fn sentence(label: &str) -> String {
    let mut chars = label.chars();
    let first = chars.next().map(String::from).unwrap_or_default();
    (first + &chars.as_str().to_lowercase())
        .replace("steam", "Steam")
        .replace("mods", "Mods")
}

pub(crate) fn plans(n: usize) -> String {
    if n == 0 {
        "No plans".into()
    } else {
        count(n, "plan")
    }
}

/// For Home, in one line: campaign saves are named when there are no plans.
fn saves(p: &Profile) -> String {
    let campaigns = if p.plans == 0 { p.campaigns } else { 0 };
    let all = saves_of(p.plans, campaigns, p.key_binds, false);
    all.unwrap_or_else(|| "No saves yet".into())
}

/// What of the player's is in a profile, for a list of profiles: the first that it has.
pub(crate) fn tag(p: &Profile) -> String {
    match () {
        () if p.plans > 0 => plans(p.plans),
        () if p.campaigns > 0 => count(p.campaigns, "save"),
        () if p.key_binds => "Key binds".into(),
        () if p.saves.files > 0 => "Settings".into(),
        () => plans(0),
    }
}

/// These things of the player's in one line; none for nothing.
pub(crate) fn saves_of(plans: usize, campaigns: usize, binds: bool, other: bool) -> Option<String> {
    let mut all = Vec::new();
    all.extend((plans > 0).then(|| count(plans, "plan")));
    all.extend((campaigns > 0).then(|| count(campaigns, "campaign save")));
    all.extend(binds.then(|| "your key binds".to_string()));
    all.extend(other.then(|| "other files of yours".to_string()));
    let last = all.pop()?;
    let line = if all.is_empty() {
        last
    } else {
        format!("{} and {last}", all.join(", "))
    };
    let mut letters = line.chars();
    let first = letters.next()?.to_uppercase();
    Some(first.chain(letters).collect())
}

/// A path for the player to read.
pub(crate) fn shown_path(p: &Path) -> String {
    short_path(&shown(p))
}

/// A path that would take more than its three lines loses folders from its middle; the first two
/// and the last two names stay.
pub(crate) fn short_path(path: &str) -> String {
    const ROOM: usize = 200;
    let sep = if path.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = path.split(sep).collect();
    // A path from the root starts with an empty name.
    let first = if parts[0].is_empty() { 3 } else { 2 };
    if path.chars().count() <= ROOM || parts.len() <= first + 2 {
        return path.into();
    }
    let mut from = parts.len() - 2;
    let joined = |from: usize| {
        let sep = sep.to_string();
        format!(
            "{}{sep}…{sep}{}",
            parts[..first].join(&sep),
            parts[from..].join(&sep)
        )
    };
    while from > first + 1 && joined(from - 1).chars().count() <= ROOM {
        from -= 1;
    }
    joined(from)
}

pub(crate) fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

pub(crate) fn strings<'a>(items: impl IntoIterator<Item = &'a str>) -> ModelRc<SharedString> {
    model(items.into_iter().map(SharedString::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn facts(names: &[&str]) -> Facts {
        let profile = |n: &&str| Profile {
            name: n.to_string(),
            what: format!("{n} files"),
            source: "your Steam folder".into(),
            plans: 3,
            key_binds: true,
            ..Profile::default()
        };
        Facts {
            set_up: true,
            game_dir: "/games/rs3".into(),
            profiles: names.iter().map(profile).collect(),
            vanilla_ready: true,
            ..Facts::default()
        }
    }

    const THREE: [&str; 3] = [VANILLA, "Iron Wrath", "Zombies"];

    fn home(f: Facts) -> State {
        State::new(f)
    }

    fn selected(s: &State) -> String {
        s.profile().title().to_string()
    }

    fn labels(m: &ModelRc<SharedString>) -> Vec<String> {
        m.iter().map(|s| s.to_string()).collect()
    }

    fn hints(s: &State) -> Vec<(String, String)> {
        let keys = |h: &ui::Hint| {
            h.keys
                .iter()
                .map(|k| k.label.to_string())
                .collect::<String>()
        };
        s.hints()
            .iter()
            .map(|h| (keys(h), h.text.to_string()))
            .collect()
    }

    fn crashed(menu: bool, report: Option<&str>) -> Ended {
        Ended::Crashed {
            report: report.map(PathBuf::from),
            session: None,
            reached_menu: menu,
        }
    }

    #[test]
    fn the_focus_starts_on_the_last_profile_else_on_one_that_can_play() {
        let start = |last: Option<&str>, ready: bool, names: &[&str]| {
            let s = home(Facts {
                last_profile: last.map(str::to_string),
                vanilla_ready: ready,
                ..facts(names)
            });
            assert_eq!(s.focus().area, ui::Area::List);
            selected(&s)
        };
        assert_eq!(start(Some("Zombies"), true, &THREE), "Zombies");
        assert_eq!(start(None, true, &THREE), "Vanilla");
        assert_eq!(start(Some("Gone"), true, &THREE), "Vanilla");
        assert_eq!(start(None, false, &THREE), "Iron Wrath");
        assert_eq!(start(Some("Gone"), false, &THREE), "Iron Wrath");
        assert_eq!(start(Some(VANILLA), false, &THREE), "Vanilla");
        assert_eq!(start(None, false, &[VANILLA]), "Vanilla");
    }

    #[test]
    fn without_setup_it_starts_there() {
        let mut s = State::new(Facts::default());
        assert_eq!(s.screen, Screen::Setup);
        s.act(Act::NextTab, Input::Pad);
        s.act(Act::Tab(0), Input::Keys);
        assert_eq!(s.screen, Screen::Setup, "nothing else to go to");
        s.act(Act::Back, Input::Pad);
        assert_eq!(s.dialog_view().title, "QUIT OPEN-R63?");
    }

    #[test]
    fn everything_is_reached_with_arrows_and_with_tab() {
        for stacked in [false, true] {
            for ready in [true, false] {
                for names in [&THREE[..], &THREE[..1]] {
                    let fresh = || {
                        let mut s = home(Facts {
                            vanilla_ready: ready,
                            last_profile: Some(VANILLA.into()),
                            changed_files: vec!["Maps/A.rsm".into()],
                            ..facts(names)
                        });
                        s.set_stacked(stacked);
                        s
                    };
                    // Every walk of arrows, breadth first.
                    let mut seen = vec![(Spot::Row, 0)];
                    let mut at = 0;
                    while at < seen.len() {
                        for act in [Act::Up, Act::Down, Act::Left, Act::Right] {
                            let mut s = fresh();
                            (s.spot, s.selected) = seen[at];
                            s.act(act, Input::Pad);
                            assert!(s.spots().contains(&s.spot), "{:?} {act:?}", seen[at]);
                            if !seen.contains(&(s.spot, s.selected)) {
                                seen.push((s.spot, s.selected));
                            }
                        }
                        at += 1;
                    }
                    for spot in fresh().spots() {
                        assert!(
                            seen.iter().any(|(s, _)| *s == spot),
                            "{spot:?} {stacked} {names:?}"
                        );
                    }
                    assert!((0..names.len()).all(|i| seen.contains(&(Spot::Row, i))));

                    let mut s = fresh();
                    let areas = s
                        .spots()
                        .iter()
                        .filter(|s| !matches!(s, Spot::Preview(1..)))
                        .count();
                    for _ in 0..areas {
                        s.act(Act::NextArea, Input::Keys);
                    }
                    assert_eq!(s.spot, Spot::Row, "Tab goes round");
                    s.act(Act::PrevArea, Input::Keys);
                    let last = if stacked { Spot::Play } else { Spot::Quit };
                    assert_eq!(s.spot, last);
                }
            }
        }
    }

    #[test]
    fn a_plays_the_selected_profile() {
        let mut s = home(facts(&THREE));
        s.act(Act::Down, Input::Pad);
        assert_eq!(
            s.act(Act::Activate, Input::Pad),
            [Effect::Play("Iron Wrath".into())]
        );
        assert_eq!(s.click(ui::Area::List, 2), []);
        assert_eq!(s.click(ui::Area::Play, 0), [Effect::Play("Zombies".into())]);
        assert!(!s.focus().shown, "no brackets after a click");
        s.act(Act::Up, Input::Keys);
        assert!(s.focus().shown);
        assert!(s.pointer() && !s.pointer());
    }

    #[test]
    fn quit_asks_and_starts_on_cancel() {
        let mut s = home(facts(&THREE));
        assert_eq!(s.act(Act::Back, Input::Keys), []);
        assert!(!s.dialog_view().open, "Esc does nothing on Home");
        s.act(Act::Back, Input::Pad);
        let d = s.dialog_view();
        assert_eq!(labels(&d.buttons), ["QUIT", "CANCEL"]);
        assert_eq!((s.focus().area, s.focus().index), (ui::Area::Dialog, 1));
        assert_eq!(
            hints(&s),
            [("A".into(), "Select".into()), ("B".into(), "Cancel".into())]
        );
        assert_eq!(s.act(Act::Activate, Input::Pad), []);
        assert_eq!(s.focus().area, ui::Area::List, "back where it was");
        s.act(Act::AskQuit, Input::Keys);
        s.act(Act::Left, Input::Keys);
        assert_eq!(s.act(Act::Activate, Input::Keys), [Effect::Quit]);
    }

    #[test]
    fn a_dialog_holds_the_focus_and_the_pages() {
        let mut s = home(facts(&THREE));
        s.act(Act::AskQuit, Input::Keys);
        for act in [
            Act::NextTab,
            Act::Tab(2),
            Act::Down,
            Act::NextArea,
            Act::Secondary,
            Act::Refresh,
        ] {
            s.act(act, Input::Keys);
            assert_eq!(
                (s.screen, s.focus().area),
                (Screen::Home, ui::Area::Dialog),
                "{act:?}"
            );
        }
        s.click(ui::Area::List, 2);
        assert_eq!(selected(&s), "Vanilla");
    }

    #[test]
    fn the_pages_go_round_and_return_goes_home() {
        let mut s = home(facts(&THREE));
        s.act(Act::PrevTab, Input::Pad);
        assert_eq!(s.screen, Screen::News);
        s.act(Act::NextTab, Input::Pad);
        assert_eq!(s.screen, Screen::Home);
        s.act(Act::Tab(1), Input::Keys);
        assert_eq!(s.screen, Screen::Mods);
        s.act(Act::Back, Input::Keys);
        assert_eq!(s.screen, Screen::Home);
        s.click(ui::Area::Preview, 0);
        assert_eq!(s.screen, Screen::Home, "Vanilla has no button there");
        s.act(Act::Down, Input::Keys);
        s.click(ui::Area::Preview, 0);
        assert_eq!(s.screen, Screen::Mods, "MANAGE IN MODS");
    }

    #[test]
    fn vanilla_that_needs_verify() {
        let mut s = home(Facts {
            vanilla_ready: false,
            changed_files: (0..18).map(|i| format!("Maps/{i}.rsm")).collect(),
            last_profile: Some(VANILLA.into()),
            ..facts(&THREE)
        });
        let h = s.home();
        assert_eq!(h.rows.row_data(0).unwrap().status, "NEEDS STEAM VERIFY");
        assert_eq!(h.preview.status, "NEEDS STEAM VERIFY");
        assert!(h.help.amber && h.help.head.contains("18 stock files"));
        let buttons = ["OPEN IN STEAM", "CHECK AGAIN", "SHOW CHANGED FILES"];
        assert_eq!(labels(&h.preview.buttons), buttons);
        assert_eq!(s.act(Act::Activate, Input::Pad), [Effect::OpenSteam]);
        s.act(Act::Secondary, Input::Pad);
        assert_eq!(s.dialog_view().lines.row_count(), 18);
        for _ in 0..30 {
            s.act(Act::Down, Input::Pad);
        }
        assert_eq!(s.dialog_view().scroll, 10, "the last eight");
        s.act(Act::Back, Input::Pad);
        // PLAY says why not.
        assert_eq!(s.click(ui::Area::Play, 0), []);
        assert_eq!(s.dialog_view().title, "VANILLA NEEDS STEAM VERIFY");
        s.act(Act::Back, Input::Pad);
        s.act(Act::Back, Input::Pad);
        // The other profiles play.
        s.act(Act::Down, Input::Pad);
        assert_eq!(s.act(Act::Activate, Input::Pad).len(), 1);
        s.act(Act::Up, Input::Pad);
        assert_eq!(s.act(Act::Refresh, Input::Pad), [Effect::CheckAgain]);
        assert_eq!(s.act(Act::Refresh, Input::Pad), [], "one at a time");
        s.checked(facts(&THREE), Ok(()));
        assert_eq!(s.home().preview.status, "");
        assert_eq!(s.home().help.text, "Vanilla is ready to play.");
        assert_eq!(
            s.act(Act::Activate, Input::Pad),
            [Effect::Play(VANILLA.into())]
        );
    }

    /// In a dialog that is too high for the window.
    #[test]
    fn up_goes_back_through_the_buttons_and_then_scrolls() {
        let mut s = home(facts(&THREE));
        s.act(Act::Report, Input::Pad);
        let at = |at: f32| DialogLie { at, beyond: 96.0, step: 48.0, whole_list: true };
        s.set_dialog_lie(at(48.0));
        assert_eq!(s.act(Act::Down, Input::Pad), [Effect::ScrollDialog(96.0)]);
        s.set_dialog_lie(at(96.0));
        assert_eq!((s.act(Act::Down, Input::Pad), s.focus().index), (vec![], 1));
        assert_eq!((s.act(Act::Up, Input::Pad), s.focus().index), (vec![], 0));
        assert_eq!(s.act(Act::Up, Input::Pad), [Effect::ScrollDialog(48.0)]);
        // Of no open dialog nothing is kept.
        s.act(Act::Back, Input::Pad);
        s.set_dialog_lie(at(48.0));
        assert_eq!(s.dialog_lie, DialogLie::default());
    }

    #[test]
    fn a_missing_game_folder() {
        let mut s = home(Facts {
            game_missing: true,
            ..facts(&THREE)
        });
        let h = s.home();
        assert!(h.off && h.notice_amber && h.help.amber);
        assert_eq!(h.preview.status, "FOLDER MISSING");
        assert!(h.rows.iter().all(|r| r.status.is_empty()));
        s.set_stacked(true);
        assert_eq!(s.home().notice, "Game folder missing");
        let statuses: Vec<_> = s.home().rows.iter().map(|r| r.status).collect();
        assert_eq!(statuses, ["FOLDER MISSING", "", ""]);
        s.set_stacked(false);
        assert_eq!(s.click(ui::Area::Play, 0), []);
        let d = s.dialog_view();
        assert_eq!(
            (d.title.as_str(), d.path.as_str()),
            ("VANILLA CAN'T START", "/games/rs3")
        );
        assert_eq!(labels(&d.buttons), ["FIND THE FOLDER", "CANCEL"]);
        s.act(Act::Activate, Input::Keys);
        assert_eq!((s.screen, s.dialog_view().open), (Screen::Setup, false));
        s.act(Act::Back, Input::Keys);
        assert_eq!(s.screen, Screen::Home);
        assert_eq!(s.act(Act::Refresh, Input::Keys), [Effect::CheckAgain]);
        s.checked(facts(&THREE), Ok(()));
        assert_eq!(s.home().notice, "");
    }

    #[test]
    fn a_changed_game_folder_still_plays() {
        let mut s = home(Facts {
            folder_changed: true,
            new_mods: vec!["Zombies 2".into(), "Merc2".into()],
            ..facts(&THREE)
        });
        let h = s.home();
        assert_eq!(h.notice, "Game folder changed: 2 new mods");
        assert!(!h.notice_amber && !h.help.amber);
        assert!(
            h.help.head.ends_with("Zombies 2 and Merc2 were added."),
            "{}",
            h.help.head
        );
        assert_eq!(s.act(Act::Activate, Input::Pad).len(), 1);
        s.act(Act::Refresh, Input::Pad);
        assert_eq!(s.screen, Screen::Setup);
    }

    #[test]
    fn a_crash_before_the_menu_marks_the_profile() {
        let mut s = home(facts(&THREE));
        let bad = Trouble {
            damaged: vec!["System/IronWrath.u".into()],
            ..Trouble::default()
        };
        let crash = crashed(false, Some("/s/crash.txt"));
        s.ended("Iron Wrath", crash.clone());
        assert_eq!(labels(&s.home().preview.buttons), ["SHOW THE LOG"]);
        s.files_checked("Iron Wrath", &crash, Some(bad));
        let d = s.dialog_view();
        assert_eq!(d.title, "THE GAME CRASHED");
        assert!(d.text.starts_with("Iron Wrath"));
        assert_eq!(
            labels(&d.buttons),
            [
                "SHOW THE REPORT",
                "REPORT A PROBLEM",
                "PLAY AGAIN",
                "CLOSE"
            ]
        );
        assert_eq!(s.focus().index, 3);
        s.act(Act::Left, Input::Pad);
        s.act(Act::Left, Input::Pad);
        s.act(Act::Left, Input::Pad);
        let report = Effect::OpenFile("/s/crash.txt".into());
        assert_eq!(
            s.act(Act::Activate, Input::Pad),
            std::slice::from_ref(&report)
        );
        assert!(s.dialog_view().open, "still there, to play again");
        s.act(Act::Back, Input::Pad);

        let h = s.home();
        let row = h.rows.row_data(1).unwrap();
        assert_eq!(
            (row.status.as_str(), row.status_short.as_str()),
            ("WON'T START", "FAILED")
        );
        assert_eq!(labels(&h.preview.buttons), ["REPAIR", "SHOW THE LOG"]);
        let pair = h.preview.pairs.row_data(0).unwrap();
        assert!(
            pair.value.contains("IronWrath.u is missing"),
            "{}",
            pair.value
        );
        assert_eq!(s.click(ui::Area::Preview, 1), [report]);
        assert_eq!(
            s.act(Act::Secondary, Input::Pad),
            [Effect::Repair("Iron Wrath".into())]
        );
        assert_eq!(s.click(ui::Area::Play, 0), [], "not while it is repaired");

        s.input = Input::Pad;
        s.repaired("Iron Wrath", facts(&THREE), Err(RepairError::SourceGone));
        assert_eq!(s.spot, Spot::Preview(0));
        assert_eq!(labels(&s.home().preview.buttons)[0], "IMPORT A PACK FOLDER");
        assert!(s.home().help.head.contains("your Steam folder"));
        assert_eq!(hints(&s)[2].1, "Back to list");

        s.repaired("Iron Wrath", facts(&THREE), Ok(RepairReport::default()));
        assert_eq!(s.home().preview.status, "");
    }

    #[test]
    fn a_crash_after_the_menu_marks_nothing() {
        let mut s = home(facts(&THREE));
        s.ended("Zombies", crashed(true, None));
        assert_eq!(selected(&s), "Zombies");
        assert_eq!(
            labels(&s.dialog_view().buttons),
            ["REPORT A PROBLEM", "PLAY AGAIN", "CLOSE"]
        );
        assert_eq!(s.home().preview.status, "");
        s.act(Act::Left, Input::Pad);
        assert_eq!(
            s.act(Act::Activate, Input::Pad),
            [Effect::Play("Zombies".into())]
        );
        s.ended("Zombies", crashed(false, None));
        assert_eq!(s.home().preview.status, "WON'T START");
        s.ended("Zombies", Ended::Quit);
        assert_eq!(s.home().preview.status, "", "it played since");
        assert!(!s.dialog_view().open);
    }

    #[test]
    fn a_crash_after_the_menu_takes_the_mark_of_an_earlier_one() {
        let mut s = home(facts(&THREE));
        s.ended("Zombies", crashed(false, None));
        assert_eq!(s.home().preview.status, "WON'T START");
        s.ended("Zombies", crashed(true, None));
        assert_eq!(s.home().preview.status, "", "it got to its menu since");
        assert_eq!(s.dialog_view().title, "THE GAME CRASHED");
    }

    #[test]
    fn a_game_that_never_started_says_why() {
        let mut s = home(facts(&THREE));
        s.ended("Zombies", Ended::AlreadyRunning);
        assert_eq!(s.dialog_view().title, "THE GAME IS ALREADY RUNNING");
        let how = Ended::CouldNotStart("No program.".into());
        s.ended("Zombies", how.clone());
        s.files_checked("Zombies", &how, Some(Trouble::default()));
        let d = s.dialog_view();
        assert_eq!(
            (d.title.as_str(), d.text.as_str()),
            ("ZOMBIES CAN'T START", "No program.")
        );
        assert_eq!(s.home().preview.status, "", "its files are fine");
        let bad = Trouble {
            damaged: vec!["System/Zombies.u".into()],
            ..Trouble::default()
        };
        s.files_checked("Zombies", &how, Some(bad));
        assert_eq!(labels(&s.home().preview.buttons), ["REPAIR"]);
    }

    #[test]
    fn a_graphics_card_lost_in_play_is_no_fault_of_the_profile() {
        let mut s = home(facts(&THREE));
        s.ended("Zombies", Ended::GraphicsLost("The card is gone.".into()));
        let d = s.dialog_view();
        assert_eq!(
            (d.title.as_str(), d.text.as_str()),
            ("THE GAME STOPPED", "The card is gone.")
        );
        assert_eq!(s.home().preview.status, "");
    }

    /// The player went on before the files were looked at.
    #[test]
    fn a_late_look_at_the_files_does_not_mark_a_profile_that_played() {
        let mut s = home(facts(&THREE));
        let crash = crashed(false, None);
        s.ended("Zombies", crash.clone());
        s.ended("Zombies", Ended::Quit);
        s.files_checked("Zombies", &crash, Some(Trouble::default()));
        assert_eq!(s.home().preview.status, "");
    }

    #[test]
    fn new_facts_keep_the_selection() {
        let mut s = home(facts(&THREE));
        s.act(Act::Down, Input::Pad);
        s.act(Act::Down, Input::Pad);
        s.act(Act::Right, Input::Pad);
        s.set_facts(facts(&[VANILLA, "Zombies"]));
        assert_eq!((selected(&s), s.spot), ("Zombies".into(), Spot::Preview(0)));
        s.set_facts(facts(&[VANILLA]));
        assert_eq!((selected(&s), s.spot), ("Vanilla".into(), Spot::Row));
    }

    #[test]
    fn the_words() {
        assert_eq!(count(1, "plan") + &count(2, "plan"), "1 plan2 plans");
        assert_eq!(
            some_files(&["a/B.u".into(), "c".into()]),
            "B.u and 1 more file"
        );
        assert_eq!(sentence("OPEN IN STEAM"), "Open in Steam");
        assert_eq!(short_path("/games/me/game"), "/games/me/game");
        let long = format!(
            "/games/me/{}/common/Game",
            vec!["folder-name"; 30].join("/")
        );
        let short = short_path(&long);
        assert!(
            short.starts_with("/games/me/…/") && short.ends_with("/common/Game"),
            "{short}"
        );
        assert!(short.chars().count() <= 200);
        let drive = format!(r"C:\games\{}\Game", vec!["x"; 200].join(r"\"));
        assert!(short_path(&drive).starts_with(r"C:\games\…\"));
    }
}
