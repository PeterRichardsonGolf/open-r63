//! Setup: from an empty data folder to profiles that play. This holds what is on its screens and
//! what the player's input does there. The disk is touched only by the [`Job`]s, which the window
//! gives to other threads; what became of them comes back as a [`Did`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rs3_launch::names;
use rs3_launch::setup::check::CheckError;
use rs3_launch::setup::run::{Amount, Have, Preview, SetupError, SetupReport};
use rs3_launch::setup::size_text;

use crate::folder_pick::{FolderList, Listing, Picked, SHOWN};
use crate::input::Act;
use crate::page::parts;
use crate::state::{Action, Dialog, Input, count, model, sentence, short_path, strings};
use crate::ui;

/// The version Open-R63 runs, in the player's words.
const GAME: &str = "Raven Shield 1.60 (build 412)";
const IN_LIBRARY: &str = "If the Steam game is installed in another library, pick that folder.";
const VERIFY: &str = "In Steam: open Rainbow Six 3, press the gear, then Properties > Installed \
                      Files > Verify integrity of game files.";

const STAYS: &str = "The saves and settings in the folder above stay there.";

/// A game folder that Steam, or an earlier setup, knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Which library it is in.
    pub name: String,
    pub dir: PathBuf,
}

/// What a folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Game,
    /// The Open-R63 folder, on a drive with more room.
    Data,
}

/// What Setup has done on another thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Look for the game in the Steam libraries: [`Did::Found`], then a [`Did::Version`] of each.
    Find,
    Check(PathBuf),
    /// Only the free space.
    Space,
    /// Make the profiles: of the game folder's mods, or of a pack's. `refresh` also brings those
    /// up to date that are there with other files.
    Copy {
        game: PathBuf,
        pack: Option<PathBuf>,
        refresh: bool,
    },
    /// Stop that copy. It answers for itself.
    StopCopy,
    /// Look at the game folder after Steam's Verify.
    CheckAgain(PathBuf),
    LookAtPack {
        game: PathBuf,
        pack: PathBuf,
    },
    /// Do not offer the pack again.
    Decline(PathBuf),
    /// The system's own window for picking a folder.
    AskSystem {
        title: &'static str,
        start: Option<PathBuf>,
    },
    List(Option<PathBuf>),
    /// Use this folder, or one in it, for the player's data from now on. Not one in a game folder.
    UseData(PathBuf),
    /// Show a folder in the desktop's file manager.
    Open(PathBuf),
}

/// How far the copy is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copied {
    pub layer: String,
    pub files_done: usize,
    pub files: usize,
    pub bytes_done: u64,
    pub bytes: u64,
    pub elapsed: Duration,
}

/// What became of a [`Job`].
#[derive(Debug, Clone, PartialEq)]
pub enum Did {
    Found(Vec<Found>),
    Version(PathBuf, Result<(), CheckError>),
    Checked {
        look: Result<Preview, CheckError>,
        /// Why nothing can be written in the Open-R63 folder.
        no_data: Option<String>,
    },
    Space(Option<u64>),
    Progress(Copied),
    Copied(Result<SetupReport, SetupError>),
    CheckedAgain(Result<Preview, String>),
    Pack(Result<Preview, String>),
    Picked(Picked),
    Listed(Listing),
    Data(Result<PathBuf, NoFolder>),
}

/// Where Setup goes when it is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// To Home as it was, or out of the launcher when there is nothing to go back to.
    Back,
    /// To the last mod profile on Home.
    ModProfiles,
    /// To Vanilla on Home.
    Vanilla,
}

/// What a button of Setup does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    UseFolder,
    PickFolder,
    /// Look for Steam's installs again.
    FindAgain,
    CheckAgain,
    CheckSpace,
    ShowChanged,
    Make,
    /// Make the profiles that are new and leave the others.
    MakeNew,
    MakeAndRefresh,
    OtherDataFolder,
    CancelCopy,
    Stop,
    StopAndQuit,
    KeepCopying,
    TryAgain,
    ShowUnread,
    OpenProfiles,
    OpenSteam,
    CheckAfterVerify,
    PlayNow,
    ShowLeftFiles,
    Next,
    MakeFromPack,
    NotNow,
    OpenDataFolder,
    GoToProfiles,
    UseHere,
    Places,
    CancelPick,
    ListHere,
}

/// What X and Y press: the first of these that is there.
const ON_X: [Do; 5] = [
    Do::UseHere,
    Do::PickFolder,
    Do::ShowUnread,
    Do::PlayNow,
    Do::NotNow,
];
const ON_Y: [Do; 4] = [
    Do::FindAgain,
    Do::CheckSpace,
    Do::CheckAfterVerify,
    Do::CheckAgain,
];

impl Do {
    /// Its button in a dialog.
    pub fn in_dialog(self) -> &'static str {
        match self {
            Self::Stop => "STOP",
            Self::StopAndQuit => "STOP AND QUIT",
            Self::KeepCopying => "KEEP COPYING",
            Self::MakeAndRefresh => "REFRESH THEM",
            Self::MakeNew => "KEEP AS THEY ARE",
            Self::ListHere => "PICK FROM A LIST",
            _ => "CANCEL",
        }
    }
}

/// Which screen it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Finding,
    Find,
    /// The launcher's own list of folders.
    Folders(Wanted),
    Checking,
    /// The folder is not the game, or not its right version.
    Wrong,
    /// Nothing can be written in the Open-R63 folder.
    NoData,
    /// What will be copied.
    Ready,
    Copying,
    Failed,
    /// Copied; Steam's Verify is next.
    Made,
    CheckingAgain,
    Clean,
    StillChanged,
    LookingAtPack,
    Pack,
    CopyingPack,
    PackFailed,
    Done,
}

/// Where on the screen a button is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// In this row under everything.
    Foot,
    /// Beside or under this step of what is to be done in order.
    Task(usize),
    /// Under the amber box about the changed files.
    Box,
    /// Under the table.
    Table,
}

#[derive(Debug, Clone)]
struct But {
    does: Do,
    label: String,
    on: bool,
    primary: bool,
    place: Place,
}

fn but(does: Do, label: impl Into<String>, place: Place) -> But {
    But {
        does,
        label: label.into(),
        on: true,
        primary: false,
        place,
    }
}

impl But {
    fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
    fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
}

/// What has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// The selected row of a list.
    Row,
    Button(Do),
    Back,
    /// Nothing: the arrows scroll the page, before or after the buttons in it.
    Page {
        below: bool,
    },
}

/// The folder that stands in the way of the player's data, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoFolder {
    /// The Open-R63 folder that is used now.
    Present(String),
    /// The one that the player picked in its place.
    Picked(PathBuf, String),
    /// The folder of settings, where the launcher keeps which one was picked.
    Settings(PathBuf, String),
}

/// How Setup's page lies in its window, in the window's own lengths.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PageAt {
    /// How far it is scrolled, how far it can be, and how much of it is seen.
    pub at: f32,
    pub beyond: f32,
    pub seen: f32,
    /// Where on it the things are that can have the focus, from where to where: the rows of a list,
    /// the buttons under the table, those under the box, and each task.
    pub places: [(f32, f32); 7],
}

impl PageAt {
    /// There is more of it below, or above. A few pixels of its margin do not count.
    fn more(&self, down: bool) -> bool {
        let left = if down { self.beyond - self.at } else { self.at };
        left > self.seen * 0.02
    }

    /// Scrolls by most of what is seen, so that no line is left out.
    fn scroll(&mut self, down: bool) -> f32 {
        let by = self.seen * if down { 0.8 } else { -0.8 };
        self.at = (self.at + by).clamp(0.0, self.beyond.max(0.0));
        self.at
    }

    /// The place begins in view, or for the way up, ends in it.
    fn sees(&self, (from, to): (f32, f32), down: bool) -> bool {
        if down {
            from < self.at + self.seen
        } else {
            to > self.at
        }
    }
}

/// What Setup asks of the rest of the launcher.
#[derive(Debug, Default)]
pub struct Out {
    pub jobs: Vec<(u64, Job)>,
    pub open_steam: bool,
    pub(crate) dialog: Option<Dialog>,
    /// The dialog on the screen is about something that is over.
    pub close_dialog: bool,
    pub leave: Option<Leave>,
    pub quit: bool,
    /// Scroll the page to here.
    pub scroll: Option<f32>,
}

/// What Setup knows from the rest of the launcher.
#[derive(Debug, Clone, Default)]
pub struct Around {
    pub data: PathBuf,
    /// The player may choose another Open-R63 folder: no mod profile is in this one yet.
    pub can_move_data: bool,
    /// Saves or settings are in it, and would stay there.
    pub has_files: bool,
    /// There are profiles to go back to.
    pub can_leave: bool,
    pub mod_profiles: Vec<String>,
    /// The saves of vanilla, in words.
    pub saves: String,
    /// The game folder of the last setup.
    pub game: Option<PathBuf>,
    pub stacked: bool,
}

pub struct Flow {
    stage: Stage,
    /// Goes up when what was asked before does not matter any more.
    turn: u64,
    spot: Spot,
    page: PageAt,
    around: Around,
    found: Vec<Found>,
    versions: Vec<(PathBuf, Result<(), CheckError>)>,
    selected: usize,
    game: PathBuf,
    wrong: Option<CheckError>,
    no_data: NoFolder,
    look: Preview,
    pack: PathBuf,
    pack_look: Preview,
    /// The run refreshes the profiles that are there as well.
    refresh: bool,
    copied: Copied,
    /// The layers that are copied, and what was done before the one that is being copied.
    finished: BTreeSet<String>,
    before_layer: u64,
    stopping: bool,
    quit_after: bool,
    error: SetupError,
    report: SetupReport,
    again: Option<Preview>,
    folders: FolderList,
    /// Where the folder list was opened from.
    opened_from: Stage,
    /// The system's window is open for this.
    asked: Option<Wanted>,
    /// The Open-R63 folder has saves or settings, and another one is being chosen.
    left_files_in_old: bool,
    /// Said in the help box until something else happens.
    note: Option<String>,
    pack_made: bool,
    pub out: Out,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            stage: Stage::Finding,
            turn: 0,
            spot: Spot::Back,
            page: PageAt::default(),
            around: Around::default(),
            found: Vec::new(),
            versions: Vec::new(),
            selected: 0,
            game: PathBuf::new(),
            wrong: None,
            no_data: NoFolder::Present(String::new()),
            look: Preview::default(),
            pack: PathBuf::new(),
            pack_look: Preview::default(),
            refresh: false,
            copied: Copied::default(),
            finished: BTreeSet::new(),
            before_layer: 0,
            stopping: false,
            quit_after: false,
            error: SetupError::default(),
            report: SetupReport::default(),
            again: None,
            folders: FolderList::default(),
            opened_from: Stage::Find,
            asked: None,
            left_files_in_old: false,
            note: None,
            pack_made: false,
            out: Out::default(),
        }
    }
}

impl Flow {
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// Mod files are being copied: the game must wait, and so must the end of the program.
    pub fn is_copying(&self) -> bool {
        matches!(self.stage, Stage::Copying | Stage::CopyingPack)
    }

    /// What is around it changed: facts, or the layout.
    pub fn set_around(&mut self, around: Around) {
        self.around = around;
        self.keep_spot();
    }

    /// Where the page is now. The window says it before each input.
    pub fn set_page(&mut self, page: PageAt) {
        self.page = page;
    }

    // ---- From screen to screen

    /// Opens Setup. With `check` it goes straight to the check of the game folder it knows.
    pub fn start(&mut self, check: bool) {
        if self.is_copying() {
            return;
        }
        let (around, turn) = (std::mem::take(&mut self.around), self.turn);
        let out = std::mem::take(&mut self.out);
        *self = Self {
            around,
            turn,
            out,
            ..Self::default()
        };
        match self.around.game.clone().filter(|_| check) {
            Some(game) => self.check(game),
            None => self.find(),
        }
    }

    fn job(&mut self, job: Job) {
        self.out.jobs.push((self.turn, job));
    }

    /// Goes to a screen. What was asked for the one before does not matter any more.
    fn go(&mut self, stage: Stage) {
        self.turn += 1;
        self.stage = stage;
        self.note = None;
        self.spot = self.first_spot();
    }

    fn find(&mut self) {
        self.versions.clear();
        self.go(Stage::Finding);
        self.job(Job::Find);
    }

    fn check(&mut self, game: PathBuf) {
        self.game = game.clone();
        self.go(Stage::Checking);
        self.job(Job::Check(game));
    }

    fn copy(&mut self, refresh: bool) {
        self.refresh = refresh;
        self.start_copy(Stage::Copying, None);
    }

    fn start_copy(&mut self, stage: Stage, pack: Option<PathBuf>) {
        self.copied = Copied::default();
        self.finished.clear();
        self.before_layer = 0;
        self.stopping = false;
        self.go(stage);
        self.job(Job::Copy {
            game: self.game.clone(),
            pack,
            refresh: self.refresh && stage == Stage::Copying,
        });
    }

    /// After the folder's own profiles: a pack, or the end.
    fn after_folder(&mut self) {
        // `again` was read later.
        let packs = &self.again.as_ref().unwrap_or(&self.look).packs;
        match packs.first().cloned() {
            Some(pack) => {
                self.pack = pack.clone();
                self.go(Stage::LookingAtPack);
                self.job(Job::LookAtPack {
                    game: self.game.clone(),
                    pack,
                });
            }
            None => self.go(Stage::Done),
        }
    }

    /// One level back.
    fn back(&mut self) {
        match self.stage {
            Stage::Finding | Stage::Find => self.out.leave = Some(Leave::Back),
            Stage::Folders(_) if self.opened_from == Stage::Find => {
                self.go(Stage::Find);
            }
            Stage::Folders(_) => {
                let stage = self.opened_from;
                self.go(stage);
            }
            Stage::Copying | Stage::CopyingPack => self.ask_stop(false),
            Stage::CheckingAgain | Stage::StillChanged => self.go(Stage::Made),
            Stage::PackFailed => self.go(Stage::Pack),
            Stage::Done => {}
            _ if self.found.is_empty() => self.find(),
            _ => self.go(Stage::Find),
        }
    }

    // ---- What became of the jobs

    pub fn did(&mut self, turn: u64, did: Did) {
        // What a folder is does not change with what is on the screen.
        if turn != self.turn && !matches!(did, Did::Version(..)) {
            return;
        }
        match did {
            Did::Found(mut found) => {
                if let Some(game) = &self.around.game
                    && game.is_absolute()
                    && !found.iter().any(|f| f.dir == *game)
                {
                    let name = "Used before".into();
                    let dir = game.clone();
                    found.insert(0, Found { name, dir });
                }
                self.found = found;
                self.selected = 0;
                self.stage = Stage::Find;
                self.spot = self.first_spot();
            }
            Did::Version(dir, version) => {
                self.versions.retain(|(d, _)| *d != dir);
                self.versions.push((dir, version));
            }
            Did::Checked { look, no_data } => self.checked(look, no_data),
            Did::Space(free) => {
                self.look.free = free;
                self.pack_look.free = free;
                self.spot = self.first_spot();
                let refresh = !self.has_new() && self.has_other() && self.stage == Stage::Ready;
                let short = self.short().is_some() || refresh && self.short_for_refresh().is_some();
                self.note = Some(match short {
                    true => "There is still not enough space.".into(),
                    false => "There is enough space now.".into(),
                });
            }
            Did::Progress(copied) => {
                if copied.layer != self.copied.layer {
                    let done = std::mem::take(&mut self.copied.layer);
                    if !done.is_empty() {
                        self.finished.insert(done);
                    }
                    self.before_layer = copied.bytes_done;
                }
                self.copied = copied;
            }
            Did::Copied(result) => self.copy_ended(result),
            Did::CheckedAgain(Ok(look)) => {
                let changed = look.folder.has_changed_stock();
                self.again = Some(look);
                self.go(if changed {
                    Stage::StillChanged
                } else {
                    Stage::Clean
                });
            }
            Did::CheckedAgain(Err(why)) => {
                self.go(Stage::Made);
                self.note = Some(format!("The game folder could not be checked. {why}"));
            }
            // Nothing new in it: Mods can still import it.
            Did::Pack(Ok(look)) if !look.profiles.iter().any(|p| p.have == Have::Nothing) => {
                self.go(Stage::Done);
            }
            Did::Pack(Ok(look)) => {
                self.pack_look = look;
                self.go(Stage::Pack);
            }
            Did::Pack(Err(why)) => {
                self.go(Stage::Done);
                self.note = Some(format!(
                    "The Community Edition folder could not be read, so it was left out: {why}"
                ));
            }
            Did::Picked(picked) => {
                let Some(wanted) = self.asked.take() else {
                    return;
                };
                self.out.close_dialog = true;
                match picked {
                    Picked::Folder(dir) => self.use_picked(wanted, dir),
                    Picked::Cancelled => self.turn += 1,
                    Picked::NoWindow => self.list_folders(wanted),
                }
            }
            Did::Listed(listing) => {
                self.folders.listed(listing);
                self.keep_spot();
            }
            Did::Data(Ok(dir)) => {
                let old = std::mem::replace(&mut self.around.data, dir);
                let left = std::mem::take(&mut self.left_files_in_old);
                let game = self.game.clone();
                self.check(game);
                self.note = left.then(|| {
                    format!(
                        "Your Open-R63 folder is the new one now. The saves and settings in {} \
                         stay there.",
                        short_path(&shown(&old))
                    )
                });
            }
            Did::Data(Err(why)) => {
                self.no_data = why;
                self.go(Stage::NoData);
            }
        }
    }

    fn checked(&mut self, look: Result<Preview, CheckError>, no_data: Option<String>) {
        let note = self.note.take();
        match look {
            Err(e) => {
                self.wrong = Some(e);
                self.go(Stage::Wrong);
            }
            Ok(look) => {
                self.look = look;
                self.again = None;
                if let Some(why) = no_data {
                    self.no_data = NoFolder::Present(why);
                    self.go(Stage::NoData);
                } else if self.has_new() || self.has_other() || self.short().is_some() {
                    self.go(Stage::Ready);
                } else {
                    // Nothing to decide: only the saves, and what Setup has to remember.
                    self.copy(false);
                }
            }
        }
        self.note = note;
    }

    fn copy_ended(&mut self, result: Result<SetupReport, SetupError>) {
        self.out.close_dialog = true;
        if self.quit_after {
            // Not here any more when the player reads it.
            self.out.quit = true;
        }
        let of_pack = self.stage == Stage::CopyingPack;
        match result {
            Ok(report) if of_pack => {
                self.report.profiles_made.extend(report.profiles_made);
                self.report.renamed.extend(report.renamed);
                self.pack_made = true;
                self.go(Stage::Done);
            }
            Ok(report) => {
                let ready = report.vanilla_ready;
                self.report = report;
                if ready {
                    self.after_folder();
                } else {
                    self.go(Stage::Made);
                }
            }
            Err(e) if e.stopped && of_pack => {
                self.go(Stage::LookingAtPack);
                self.job(Job::LookAtPack {
                    game: self.game.clone(),
                    pack: self.pack.clone(),
                });
            }
            Err(e) if e.stopped => {
                let refresh = self.refreshes();
                let game = self.game.clone();
                self.check(game);
                self.note = Some(if refresh {
                    "The copy was stopped. Finished profiles are kept; a refresh that did not \
                     finish changed nothing."
                        .into()
                } else {
                    "The copy was stopped. Finished profiles are kept.".into()
                });
            }
            Err(e) => {
                self.error = e;
                self.go(if of_pack {
                    Stage::PackFailed
                } else {
                    Stage::Failed
                });
            }
        }
    }

    // ---- What the player does

    pub fn act(&mut self, act: Act, from: Input) {
        let in_list = matches!(self.stage, Stage::Folders(_));
        match act {
            Act::Activate => self.activate(from),
            Act::Back => self.back(),
            Act::Secondary => self.press(&ON_X, from),
            Act::Refresh => self.press(&ON_Y, from),
            // A folder can hold thousands of others.
            Act::PrevTab if in_list => self.leaf(-1),
            Act::NextTab if in_list => self.leaf(1),
            Act::Up | Act::Down | Act::Left | Act::Right => self.step(act),
            Act::NextArea | Act::PrevArea => self.next_area(act == Act::NextArea),
            _ => {}
        }
    }

    /// The first of these that can be pressed here.
    fn press(&mut self, any: &[Do], from: Input) {
        if let Some(d) = self.pressable(any) {
            self.run(d, from);
        }
    }

    fn pressable(&self, any: &[Do]) -> Option<Do> {
        let buttons = self.buttons();
        any.iter()
            .copied()
            .find(|d| buttons.iter().any(|b| b.on && b.does == *d))
    }

    fn leaf(&mut self, pages: isize) {
        self.spot = Spot::Row;
        self.folders.step(pages * SHOWN as isize);
    }

    /// A letter was typed: in the folder list it goes to the next folder that begins with it.
    pub fn letter(&mut self, letter: &str) -> bool {
        let is = matches!(self.stage, Stage::Folders(_));
        if is {
            self.spot = Spot::Row;
            self.folders.letter(letter);
        }
        is
    }

    /// The wheel over a list.
    pub fn scroll(&mut self, by: isize) {
        self.folders.scroll(by);
    }

    fn has_rows(&self) -> bool {
        match self.stage {
            Stage::Find => !self.found.is_empty(),
            // The row keeps the focus while the next folder is read.
            Stage::Folders(_) => !self.folders.is_empty() || self.folders.loading,
            _ => false,
        }
    }

    /// Everything that can have the focus, in Tab order.
    fn spots(&self) -> Vec<Spot> {
        let mut out = Vec::new();
        if self.has_rows() {
            out.push(Spot::Row);
        }
        let buttons = self.buttons();
        out.extend(
            buttons
                .iter()
                .filter(|b| b.on)
                .map(|b| Spot::Button(b.does)),
        );
        if !self.back_label().is_empty() {
            out.push(Spot::Back);
        }
        out
    }

    fn first_spot(&self) -> Spot {
        if self.has_rows() {
            return Spot::Row;
        }
        if self.is_copying() && !self.stopping {
            return Spot::Button(Do::CancelCopy);
        }
        let on: Vec<But> = self.buttons().into_iter().filter(|b| b.on).collect();
        let first = on.iter().find(|b| b.primary).or(on.first());
        first.map_or(Spot::Back, |b| Spot::Button(b.does))
    }

    fn keep_spot(&mut self) {
        if !matches!(self.spot, Spot::Page { .. }) && !self.spots().contains(&self.spot) {
            self.spot = self.first_spot();
        }
    }

    fn step(&mut self, act: Act) {
        if self.spot == Spot::Row {
            let by = match act {
                Act::Up => -1,
                Act::Down => 1,
                _ => 0,
            };
            let moved = match self.stage {
                Stage::Folders(_) => match act {
                    // Left and Right go up and down the tree.
                    Act::Left => {
                        if let Some(up) = self.folders.up() {
                            self.open_folder(up);
                        }
                        return;
                    }
                    Act::Right => {
                        if let Some(to) = self.folders.chosen() {
                            self.open_folder(to);
                        }
                        return;
                    }
                    _ => self.folders.step(by),
                },
                _ => {
                    let to = self.selected.saturating_add_signed(by);
                    let ok = by != 0 && to < self.found.len() && to != self.selected;
                    if ok {
                        self.selected = to;
                    }
                    ok
                }
            };
            if moved || act == Act::Left {
                return;
            }
        }
        let spots = self.spots();
        let on_page = self.on_page();
        let n = on_page.len();
        let back = matches!(act, Act::Up | Act::Left);
        // Where it is among the spots; between two of them on the page itself.
        let (before, after) = match self.spot {
            Spot::Page { below } => {
                let i = if below { n } else { 0 };
                (i.checked_sub(1), i)
            }
            spot => {
                let i = spots.iter().position(|s| *s == spot).unwrap_or(0);
                (i.checked_sub(1), i + 1)
            }
        };
        let next = if back { before } else { Some(after) };
        let next = next.filter(|i| *i < spots.len());
        let reading = matches!(self.spot, Spot::Page { .. });
        if act == Act::Down && next.is_none() && !reading && spots.len() > n {
            // The last thing of the foot. Without one there may be text below the buttons.
            return;
        }
        if matches!(act, Act::Up | Act::Down) && self.read(act == Act::Down, next, &on_page) {
            return;
        }
        if let Some(i) = next {
            self.spot = spots[i];
        }
    }

    /// The places of the spots that scroll with the page. They come first of all.
    fn on_page(&self) -> Vec<(f32, f32)> {
        let rows = self.has_rows().then_some(self.page.places[0]);
        let buttons = self.buttons();
        let on = buttons
            .iter()
            .filter(|b| b.on)
            .filter_map(|b| match b.place {
                Place::Foot => None,
                Place::Table => Some(self.page.places[1]),
                Place::Box => Some(self.page.places[2]),
                Place::Task(i) => self.page.places.get(3 + i).copied(),
            });
        rows.into_iter().chain(on).collect()
    }

    /// Scrolls the page when there is something to read before the focus gets to `next`. Returns
    /// whether that is all that the key does.
    fn read(&mut self, down: bool, next: Option<usize>, on_page: &[(f32, f32)]) -> bool {
        let n = on_page.len();
        let reading = matches!(self.spot, Spot::Page { .. });
        let place = next.and_then(|i| on_page.get(i).copied());
        // From the foot, or from the text above or below the buttons.
        let into_page = match (down, next) {
            // Between two buttons of the page, or two at its foot.
            (true, Some(i)) if i != n && !(reading && i < n) => return false,
            (false, Some(i)) if i >= n => return false,
            (false, Some(i)) if i + 1 < n => return false,
            // The last button, with the focus on the way up from the foot.
            _ => place,
        };
        if into_page.is_some_and(|p| self.page.sees(p, down)) {
            return false;
        }
        if self.page.more(down) {
            let below = match (down, next) {
                (true, Some(i)) => i >= n,
                (true, None) => true,
                (false, next) => next.is_some(),
            };
            self.spot = Spot::Page {
                below: below && n > 0,
            };
            self.out.scroll = Some(self.page.scroll(down));
            return true;
        }
        // Nothing above: from the foot to the text, so that it can be scrolled down.
        if !down && !reading && n == 0 && self.page.more(true) {
            self.spot = Spot::Page { below: false };
            return true;
        }
        false
    }

    fn next_area(&mut self, forward: bool) {
        if let Spot::Page { .. } = self.spot {
            self.spot = self.first_spot();
            return;
        }
        // The buttons are one area.
        let mut areas = self.spots();
        let is_button = |s: &Spot| matches!(s, Spot::Button(_));
        let first = areas.iter().copied().find(is_button);
        areas.retain(|s| !is_button(s) || Some(*s) == first);
        let here = if is_button(&self.spot) {
            first
        } else {
            Some(self.spot)
        };
        let n = areas.len();
        let at = areas.iter().position(|s| Some(*s) == here).unwrap_or(0);
        if n > 0 {
            self.spot = areas[(at + if forward { 1 } else { n - 1 }) % n];
        }
    }

    fn activate(&mut self, from: Input) {
        match self.spot {
            Spot::Row => match self.stage {
                Stage::Folders(_) => {
                    if let Some(to) = self.folders.chosen() {
                        self.open_folder(to);
                    }
                }
                _ => self.run(Do::UseFolder, from),
            },
            Spot::Button(d) => self.run(d, from),
            Spot::Back => self.back(),
            Spot::Page { .. } => self.spot = self.first_spot(),
        }
    }

    /// A click on a row, on a button by its number, or on BACK.
    pub fn click(&mut self, area: ui::Area, index: usize) {
        match area {
            ui::Area::List if matches!(self.stage, Stage::Folders(_)) => {
                // The row that is selected opens.
                let again = self.spot == Spot::Row && self.folders.selected == index;
                self.spot = Spot::Row;
                self.folders.select(index);
                if again && let Some(to) = self.folders.chosen() {
                    self.open_folder(to);
                }
            }
            ui::Area::List if index < self.found.len() => {
                self.spot = Spot::Row;
                self.selected = index;
            }
            ui::Area::Preview => {
                if let Some(b) = self.buttons().get(index).filter(|b| b.on) {
                    self.spot = Spot::Button(b.does);
                    self.run(b.does, Input::Mouse);
                }
            }
            ui::Area::Quit if self.stage != Stage::Done => {
                self.spot = Spot::Back;
                self.back();
            }
            _ => {}
        }
    }

    /// Does what a button says, here or in a dialog.
    pub fn run(&mut self, d: Do, from: Input) {
        self.note = None;
        match d {
            Do::UseFolder => {
                if let Some(f) = self.found.get(self.selected) {
                    let dir = f.dir.clone();
                    self.check(dir);
                }
            }
            Do::PickFolder => self.pick(Wanted::Game, from),
            Do::OtherDataFolder => self.pick(Wanted::Data, from),
            Do::FindAgain => self.find(),
            Do::CheckAgain => {
                let game = self.game.clone();
                self.check(game);
            }
            Do::CheckSpace => self.job(Job::Space),
            Do::ShowChanged => self.show_changed(),
            Do::Make if self.has_other() => self.ask_refresh(),
            Do::Make | Do::MakeNew => self.copy(false),
            Do::MakeAndRefresh => self.copy(true),
            Do::TryAgain if self.stage == Stage::PackFailed => self.make_from_pack(),
            Do::TryAgain => {
                let refresh = self.refresh;
                self.copy(refresh);
            }
            Do::CancelCopy => self.ask_stop(false),
            Do::Stop | Do::StopAndQuit if self.is_copying() => {
                self.stopping = true;
                self.quit_after = d == Do::StopAndQuit;
                self.job(Job::StopCopy);
            }
            Do::StopAndQuit => self.out.quit = true,
            Do::Stop | Do::KeepCopying => {}
            Do::ShowUnread => {
                let n = self.error.unread.len();
                self.out.dialog = Some(Dialog {
                    title: format!("{} COULD NOT BE READ", count(n, "file").to_uppercase()),
                    text: "Another program may hold them, or the drive has errors or is not \
                           connected."
                        .into(),
                    lines: self.names(&self.error.unread),
                    buttons: vec![Action::Close],
                    width: 660.0,
                    ..Dialog::default()
                });
            }
            Do::OpenProfiles => self.job(Job::Open(self.around.data.join("mods"))),
            Do::OpenDataFolder => self.job(Job::Open(self.around.data.clone())),
            Do::OpenSteam => self.out.open_steam = true,
            Do::CheckAfterVerify => {
                self.go(Stage::CheckingAgain);
                self.job(Job::CheckAgain(self.game.clone()));
            }
            Do::PlayNow => self.out.leave = Some(Leave::ModProfiles),
            Do::GoToProfiles => self.out.leave = Some(Leave::Vanilla),
            Do::ShowLeftFiles => self.show_left_files(),
            Do::Next => self.after_folder(),
            Do::MakeFromPack => self.make_from_pack(),
            Do::NotNow => {
                self.job(Job::Decline(self.pack.clone()));
                self.go(Stage::Done);
            }
            Do::UseHere => {
                if let (Stage::Folders(wanted), Some(dir)) = (self.stage, self.folders.dir()) {
                    let dir = dir.to_path_buf();
                    self.use_picked(wanted, dir);
                }
            }
            Do::Places => self.open_folder(None),
            Do::CancelPick => {
                self.asked = None;
                self.turn += 1;
            }
            Do::ListHere => {
                if let Some(wanted) = self.asked.take() {
                    self.list_folders(wanted);
                }
            }
        }
    }

    fn make_from_pack(&mut self) {
        let pack = self.pack.clone();
        self.start_copy(Stage::CopyingPack, Some(pack));
    }

    // ---- Folders

    /// Has the player pick a folder. The system's window cannot be steered with a pad, so a pad
    /// gets the launcher's own list.
    fn pick(&mut self, wanted: Wanted, from: Input) {
        self.opened_from = self.stage;
        if from == Input::Pad {
            self.list_folders(wanted);
            return;
        }
        self.asked = Some(wanted);
        // An answer to an older question must not count.
        self.turn += 1;
        self.job(Job::AskSystem {
            title: match wanted {
                Wanted::Game => "Pick the Raven Shield folder",
                Wanted::Data => "Pick a folder for Open-R63",
            },
            start: self.start_folder(wanted),
        });
        self.out.dialog = Some(Dialog {
            title: "PICK THE FOLDER".into(),
            text: "Your system's own window for picking a folder is open. Without it, pick the \
                   folder from a list here."
                .into(),
            buttons: vec![Action::Setup(Do::ListHere), Action::Setup(Do::CancelPick)],
            focus: 1,
            back: Some(Action::Setup(Do::CancelPick)),
            width: 580.0,
            ..Dialog::default()
        });
    }

    fn start_folder(&self, wanted: Wanted) -> Option<PathBuf> {
        let known = self.found.get(self.selected).map(|f| &f.dir);
        let game = Some(&self.game).filter(|g| g.is_absolute()).or(known);
        match wanted {
            Wanted::Game => game.and_then(|g| g.parent()).map(Path::to_path_buf),
            Wanted::Data => None,
        }
    }

    fn list_folders(&mut self, wanted: Wanted) {
        self.folders = FolderList::default();
        let start = self.start_folder(wanted);
        self.go(Stage::Folders(wanted));
        self.open_folder(start);
    }

    fn open_folder(&mut self, dir: Option<PathBuf>) {
        self.folders.go(dir.clone());
        self.job(Job::List(dir));
        self.spot = Spot::Row;
    }

    fn use_picked(&mut self, wanted: Wanted, dir: PathBuf) {
        match wanted {
            Wanted::Game => self.check(dir),
            Wanted::Data => {
                self.left_files_in_old = self.around.has_files;
                self.go(Stage::Checking);
                self.job(Job::UseData(dir));
            }
        }
    }

    // ---- Questions and lists

    /// Asks whether to stop the copy. With `quit` the launcher ends after it.
    pub fn ask_stop(&mut self, quit: bool) {
        if self.stopping {
            self.quit_after |= quit;
            return;
        }
        let names: Vec<String> = self.finished_profiles();
        let kept = match &names[..] {
            [] => String::new(),
            [one] => format!(" {one} is finished and kept."),
            more => format!(" {} are finished and kept.", listed(more)),
        };
        let stop = if quit { Do::StopAndQuit } else { Do::Stop };
        self.out.dialog = Some(Dialog {
            title: if quit {
                "STOP COPYING AND QUIT?"
            } else {
                "STOP COPYING?"
            }
            .into(),
            text: format!(
                "{} stops at {}%.{kept}{}\nYour game folder stays as it is. Make mod profiles \
                 again later to finish.",
                self.layer_name(&self.copied.layer),
                self.layer_percent(),
                if self.refreshes() {
                    " A refresh that did not finish changes nothing."
                } else {
                    ""
                }
            ),
            buttons: vec![Action::Setup(stop), Action::Setup(Do::KeepCopying)],
            focus: 1,
            back: Some(Action::Setup(Do::KeepCopying)),
            width: 640.0,
            ..Dialog::default()
        });
    }

    /// The copy brings profiles up to date that are there. All of them change at once at its end.
    fn refreshes(&self) -> bool {
        self.stage == Stage::Copying && self.refresh && self.has_other()
    }

    /// How much space a refresh needs besides what there is: the new profiles are made with it.
    fn short_for_refresh(&self) -> Option<u64> {
        let need = self.look.to_copy.bytes + self.look.refresh.bytes;
        need.checked_sub(self.look.free?).filter(|more| *more > 0)
    }

    fn ask_refresh(&mut self) {
        let all = self.look.profiles.iter().zip(self.look.shown());
        let others = all.filter(|(p, _)| p.have == Have::Other);
        let names: Vec<String> = others.map(|(_, name)| name).collect();
        let short = self.short_for_refresh();
        let mut buttons = vec![Action::Setup(Do::MakeNew), Action::Cancel];
        if short.is_none() {
            buttons.insert(0, Action::Setup(Do::MakeAndRefresh));
        }
        self.out.dialog = Some(Dialog {
            title: "REFRESH YOUR MOD PROFILES TOO?".into(),
            text: format!(
                "You have {} already, made from other files. A refresh copies the files that \
                 changed in your game folder ({}). Saves, plans and key binds are kept either \
                 way.{}",
                listed(&names),
                size_text(self.look.refresh.bytes),
                short.map_or(String::new(), |more| format!(
                    "\nThere is not enough space to refresh them: {} more is needed.",
                    size_text(more)
                ))
            ),
            focus: usize::from(short.is_none()),
            buttons,
            width: 680.0,
            ..Dialog::default()
        });
    }

    fn show_changed(&mut self) {
        let look = self.again.as_ref().unwrap_or(&self.look);
        let n = look.folder.changed.len();
        self.out.dialog = Some(Dialog {
            title: format!("{} CHANGED BY MODS", count(n, "stock file").to_uppercase()),
            text: "Mods replaced these game files in your Steam folder. They go into the mod \
                   profiles as they are now; Steam's Verify then puts the stock versions back for \
                   vanilla."
                .into(),
            lines: look.folder.changed.clone(),
            buttons: vec![Action::Close],
            width: 800.0,
            ..Dialog::default()
        });
    }

    fn show_left_files(&mut self) {
        let (kept, unused) = self.left_files();
        let mut lines = self.names(kept);
        lines.extend(unused.iter().map(|f| format!("Not used: {f}")));
        self.out.dialog = Some(Dialog {
            title: "FILES THAT WERE NOT COPIED".into(),
            text: "Your own versions of saves and key binds are kept. DLL and ASI add-ons replace \
                   parts of the old engine, so Open-R63 does not use them."
                .into(),
            lines,
            buttons: vec![Action::Close],
            width: 800.0,
            ..Dialog::default()
        });
    }

    /// The player's own files that were kept, and the add-ons that are not used.
    fn left_files(&self) -> (&[PathBuf], &[String]) {
        (
            &self.report.copies.skipped_existing,
            &self.look.folder.unused_natives,
        )
    }

    /// Paths as the player knows them: from the folder they are in.
    fn names(&self, paths: &[PathBuf]) -> Vec<String> {
        let roots = [&self.around.data, &self.game, &self.pack];
        let name = |p: &PathBuf| {
            let mut roots = roots.iter().filter(|r| r.is_absolute());
            let short = roots.find_map(|r| p.strip_prefix(r).ok());
            short.unwrap_or(p).display().to_string()
        };
        paths.iter().map(name).collect()
    }

    // ---- What it knows

    /// The look that the copy or the offer on the screen is about.
    fn current(&self) -> &Preview {
        match self.stage {
            Stage::LookingAtPack | Stage::Pack | Stage::CopyingPack | Stage::PackFailed => {
                &self.pack_look
            }
            _ => &self.look,
        }
    }

    fn has_new(&self) -> bool {
        let mut of = self.look.profiles.iter();
        of.any(|p| p.have == Have::Nothing)
    }

    fn has_other(&self) -> bool {
        let mut of = self.look.profiles.iter();
        of.any(|p| p.have == Have::Other)
    }

    /// What the copy on the screen is or will be: all of it.
    fn total(&self) -> Amount {
        let look = self.current();
        let mut all = look.to_copy;
        if self.refresh && std::ptr::eq(look, &self.look) {
            all += look.refresh;
        }
        all
    }

    /// How much space is missing.
    fn short(&self) -> Option<u64> {
        let free = self.current().free?;
        let need = self.total().bytes;
        (need > free).then(|| need - free)
    }

    /// The name of the row that a layer is counted in.
    fn layer_name(&self, layer: &str) -> String {
        let look = self.current();
        let own = look
            .profiles
            .iter()
            .position(|p| p.layers.iter().any(|l| l == layer));
        match own {
            Some(i) => look.shown().swap_remove(i),
            None if layer.is_empty() => "The copy".into(),
            None => "The shared part".into(),
        }
    }

    fn finished_profiles(&self) -> Vec<String> {
        let look = self.current();
        // A layer that is not copied is there already.
        let done = |p: &&rs3_launch::setup::run::PlannedProfile| {
            p.have == Have::Nothing && self.has_all(p)
        };
        let all = look.profiles.iter().zip(look.shown());
        let all = all.filter(|(p, _)| done(p));
        all.map(|(_, name)| name).collect()
    }

    /// What the page shows for the profiles of these names.
    fn shown_for(&self, names: &[String]) -> Vec<String> {
        let look = self.current();
        let shown = look.shown();
        let one = |name: &String| {
            let at = look.profiles.iter().position(|p| p.name == *name);
            at.map_or_else(|| names::shown(name, None), |i| shown[i].clone())
        };
        names.iter().map(one).collect()
    }

    /// All of the profile is copied: its own part and the part that several share. Which
    /// profiles need the shared part is not known here, so all wait for it.
    fn has_all(&self, p: &rs3_launch::setup::run::PlannedProfile) -> bool {
        (self.current().shared.files == 0 || self.has_shared())
            && p.layers.iter().all(|l| self.finished.contains(l))
    }

    fn has_shared(&self) -> bool {
        self.finished.iter().any(|l| !self.is_own(l))
    }

    /// One profile alone has this layer.
    fn is_own(&self, layer: &str) -> bool {
        let mut profiles = self.current().profiles.iter();
        profiles.any(|p| p.layers.iter().any(|l| l == layer))
    }

    /// The files and bytes of the row with this layer.
    fn row_amount(&self, layer: &str) -> Amount {
        let look = self.current();
        let own = look
            .profiles
            .iter()
            .find(|p| p.layers.iter().any(|l| l == layer));
        own.map_or(look.shared, |p| p.amount)
    }

    fn layer_percent(&self) -> u64 {
        percent(
            self.copied.bytes_done.saturating_sub(self.before_layer),
            self.row_amount(&self.copied.layer).bytes,
        )
    }

    // ---- The buttons

    fn buttons(&self) -> Vec<But> {
        use Place::{Box, Foot, Table, Task};
        let pick = "PICK ANOTHER FOLDER";
        let changed = self.look.folder.changed.len();
        let show_changed = || {
            let label = match changed {
                1 => "SHOW THE CHANGED FILE".into(),
                n => format!("SHOW THE {n} CHANGED FILES"),
            };
            but(Do::ShowChanged, label, Box)
        };
        let mut out = Vec::new();
        match self.stage {
            Stage::Finding | Stage::Checking | Stage::CheckingAgain | Stage::LookingAtPack => {}
            Stage::Find if self.found.is_empty() => {
                out.push(but(Do::PickFolder, "PICK THE FOLDER", Foot).primary());
                out.push(but(Do::FindAgain, "CHECK AGAIN", Foot));
            }
            Stage::Find => {
                out.push(but(Do::UseFolder, "USE THIS FOLDER", Foot).primary());
                out.push(but(Do::PickFolder, pick, Foot));
            }
            Stage::Folders(_) => {
                let here = self.folders.dir().is_some() && self.folders.error().is_none();
                let mut b = but(Do::UseHere, "USE THIS FOLDER", Foot);
                b.primary = self.folders.is_game();
                out.push(b.on(here && !self.folders.loading));
                out.push(but(Do::Places, "DRIVES", Foot).on(self.folders.dir().is_some()));
            }
            Stage::Wrong => {
                out.push(but(Do::PickFolder, pick, Foot).primary());
                out.push(but(Do::CheckAgain, "CHECK AGAIN", Foot));
            }
            Stage::NoData => {
                if self.around.can_move_data {
                    out.push(but(Do::OtherDataFolder, "CHOOSE ANOTHER FOLDER", Foot).primary());
                }
                out.push(but(Do::CheckAgain, "CHECK AGAIN", Foot));
            }
            Stage::Ready => {
                if changed > 0 {
                    out.push(show_changed());
                }
                let short = self.short().is_some();
                if self.has_new() || !self.has_other() {
                    let mut b = but(Do::Make, "MAKE MOD PROFILES", Task(0)).on(!short);
                    b.primary = !short;
                    out.push(b);
                } else {
                    out.push(but(Do::MakeNew, "KEEP THEM AS THEY ARE", Task(0)).primary());
                    let room = self.short_for_refresh().is_none();
                    out.push(but(Do::MakeAndRefresh, "REFRESH THEM", Task(0)).on(room));
                    if !room && !short {
                        out.push(but(Do::CheckSpace, "CHECK SPACE AGAIN", Task(0)));
                    }
                }
                if short {
                    if self.around.can_move_data {
                        out.push(
                            but(Do::OtherDataFolder, "CHOOSE ANOTHER FOLDER", Task(0)).primary(),
                        );
                    }
                    out.push(but(Do::CheckSpace, "CHECK SPACE AGAIN", Task(0)));
                }
                out.push(but(Do::CheckAfterVerify, "CHECK AGAIN", Task(2)).on(false));
            }
            Stage::Copying | Stage::CopyingPack => {
                let label = if self.stopping {
                    "STOPPING..."
                } else {
                    "CANCEL COPY"
                };
                out.push(but(Do::CancelCopy, label, Task(0)).on(!self.stopping));
                if self.stage == Stage::Copying && self.needs_verify() {
                    if changed > 0 {
                        out.insert(0, show_changed());
                    }
                    out.push(but(Do::CheckAfterVerify, "CHECK AGAIN", Task(2)).on(false));
                }
            }
            Stage::Failed | Stage::PackFailed => {
                out.push(but(Do::TryAgain, "TRY AGAIN", Task(0)).primary());
                match self.error.unread.len() {
                    0 => {}
                    1 => out.push(but(Do::ShowUnread, "SHOW THE FILE", Task(0))),
                    n => out.push(but(Do::ShowUnread, format!("SHOW THE {n} FILES"), Task(0))),
                }
                if self.stage == Stage::PackFailed {
                    out.push(but(Do::NotNow, "NOT NOW", Task(0)));
                } else if self.needs_verify() {
                    out.push(but(Do::CheckAfterVerify, "CHECK AGAIN", Task(2)).on(false));
                }
            }
            Stage::Made => {
                let (kept, unused) = self.left_files();
                let left = kept.len() + unused.len();
                if left > 0 {
                    let label = match left {
                        1 => "SHOW THIS FILE".into(),
                        n => format!("SHOW THESE {n} FILES"),
                    };
                    out.push(but(Do::ShowLeftFiles, label, Table));
                }
                out.push(but(Do::OpenProfiles, "OPEN FOLDER", Task(0)));
                out.push(but(Do::OpenSteam, "OPEN IN STEAM", Task(1)).primary());
                out.push(but(Do::CheckAfterVerify, "CHECK AGAIN", Task(2)));
                if !self.around.mod_profiles.is_empty() {
                    out.push(but(Do::PlayNow, "PLAY MOD PROFILES NOW", Task(3)));
                }
            }
            Stage::Clean => out.push(but(Do::Next, "NEXT", Foot).primary()),
            Stage::StillChanged => {
                out.push(but(Do::OpenSteam, "OPEN IN STEAM", Foot).primary());
                out.push(but(Do::CheckAfterVerify, "CHECK AGAIN", Foot));
                if !self.around.mod_profiles.is_empty() {
                    out.push(but(Do::PlayNow, "PLAY MOD PROFILES NOW", Foot));
                }
            }
            Stage::Pack => {
                let n = self.pack_new();
                let label = match n {
                    1 => "MAKE 1 PROFILE".into(),
                    n => format!("MAKE {n} PROFILES"),
                };
                let short = self.short().is_some();
                let mut make = but(Do::MakeFromPack, label, Foot).on(!short);
                make.primary = !short;
                out.push(make);
                let mut not_now = but(Do::NotNow, "NOT NOW", Foot);
                not_now.primary = short;
                out.push(not_now);
                if short {
                    out.push(but(Do::CheckSpace, "CHECK SPACE AGAIN", Foot));
                }
            }
            Stage::Done => {
                out.push(but(Do::OpenDataFolder, "OPEN FOLDER", Foot));
                out.push(but(Do::GoToProfiles, "GO TO PROFILES", Foot).primary());
            }
        }
        out
    }

    fn pack_new(&self) -> usize {
        let all = self.pack_look.profiles.iter();
        all.filter(|p| p.have == Have::Nothing).count()
    }

    /// Steam's Verify is needed before vanilla can run.
    fn needs_verify(&self) -> bool {
        !self.look.vanilla_ready
    }

    // ---- What is shown

    pub fn focus(&self) -> (ui::Area, usize) {
        match self.spot {
            Spot::Row => (ui::Area::List, self.selected_row()),
            Spot::Button(d) => {
                let at = self.buttons().iter().position(|b| b.does == d);
                (ui::Area::Preview, at.unwrap_or(0))
            }
            Spot::Back => (ui::Area::Quit, 0),
            Spot::Page { .. } => (ui::Area::Add, 0),
        }
    }

    fn selected_row(&self) -> usize {
        match self.stage {
            Stage::Folders(_) => self.folders.selected,
            _ => self.selected,
        }
    }

    /// The buttons and keys that do something here: which, and what.
    pub fn hints(&self) -> Vec<(char, String)> {
        let label = |d: Do| {
            let buttons = self.buttons();
            let b = buttons.iter().find(|b| b.does == d);
            b.map_or(String::new(), |b| sentence(&b.label))
        };
        let back = self.back_label();
        let in_list = matches!(self.stage, Stage::Folders(_));
        let mut out = Vec::new();
        match self.spot {
            Spot::Row if in_list => out.push(('A', "Open".into())),
            Spot::Row => out.push(('A', "Use this folder".into())),
            Spot::Button(Do::CancelCopy) => {
                return vec![
                    ('A', "Stop copying (asks first)".into()),
                    ('B', "Stop copying".into()),
                ];
            }
            Spot::Button(d) => out.push(('A', label(d))),
            Spot::Back => out.push(('A', sentence(back))),
            Spot::Page { .. } => {}
        }
        let here = match self.spot {
            Spot::Button(d) => Some(d),
            _ => None,
        };
        for (key, any) in [('X', &ON_X[..]), ('Y', &ON_Y[..])] {
            if let Some(d) = self.pressable(any).filter(|d| Some(*d) != here) {
                out.push((key, label(d)));
            }
        }
        if self.spots().len() > 2 || self.found.len() > 1 {
            out.push(if in_list {
                ('L', "Page".into())
            } else {
                ('+', "Move".into())
            });
        }
        if self.is_copying() && !self.stopping {
            out.push(('B', "Stop copying".into()));
        } else if !back.is_empty() {
            out.push(('B', sentence(back)));
        }
        out
    }

    fn back_label(&self) -> &'static str {
        match self.stage {
            Stage::Finding | Stage::Find if !self.around.can_leave => "QUIT",
            Stage::Done => "",
            // It ends by itself.
            _ if self.stopping => "",
            _ => "BACK",
        }
    }

    pub fn view(&self) -> ui::SetupView {
        let mut v = ui::SetupView {
            done: self.stage == Stage::Done,
            lead_in: if self.around.can_leave && self.stage != Stage::Done {
                "Run Setup again"
            } else if self.around.stacked {
                "Not set up yet"
            } else {
                "Raven Shield is not set up yet"
            }
            .into(),
            steps: model(self.steps()),
            files: strings(self.your_files().iter().copied()),
            back: self.back_label().into(),
            ..ui::SetupView::default()
        };
        v.foot = self.group(Place::Foot);
        v.boxed = self.group(Place::Box);
        v.under_table = self.group(Place::Table);
        self.fill(&mut v);
        if let Some(note) = &self.note {
            v.help = note.as_str().into();
        }
        v
    }

    /// The buttons at one place. They stand together in the list of all.
    fn group(&self, place: Place) -> ui::ButtonGroup {
        let all = self.buttons();
        let first = all.iter().position(|b| b.place == place).unwrap_or(0);
        let here: Vec<&But> = all.iter().filter(|b| b.place == place).collect();
        ui::ButtonGroup {
            labels: strings(here.iter().map(|b| b.label.as_str())),
            off: model(here.iter().map(|b| !b.on).collect()),
            primary: here.iter().position(|b| b.primary).map_or(-1, |i| i as i32),
            first: first as i32,
        }
    }

    /// The tasks with their buttons.
    fn tasks(&self, mut tasks: Vec<ui::Task>) -> slint::ModelRc<ui::Task> {
        for (i, t) in tasks.iter_mut().enumerate() {
            t.buttons = self.group(Place::Task(i));
        }
        model(tasks)
    }

    fn fill(&self, v: &mut ui::SetupView) {
        match self.stage {
            Stage::Finding => {
                v.title = "FIND THE GAME".into();
                v.lead = "Looking for Raven Shield in your Steam libraries...".into();
                v.help = "This takes a moment. Nothing is changed.".into();
            }
            Stage::Find => self.fill_find(v),
            Stage::Folders(wanted) => self.fill_folders(v, wanted),
            Stage::Checking => {
                v.title = "CHECK THE FILES".into();
                v.lead = "Checking the game files...".into();
                v.pairs = pairs([("FOLDER", short_path(&shown(&self.game)))]);
                v.help = "This takes a moment. The launcher only reads the folder.".into();
            }
            Stage::Wrong => self.fill_wrong(v),
            Stage::NoData => self.fill_no_data(v),
            Stage::Ready | Stage::Copying | Stage::Failed | Stage::Made => self.fill_work(v),
            Stage::CopyingPack | Stage::PackFailed => self.fill_pack_work(v),
            Stage::CheckingAgain => {
                v.title = "CHECK THE FOLDER AGAIN".into();
                v.lead = "Checking the game files again...".into();
                v.pairs = pairs([("FOLDER", short_path(&shown(&self.game)))]);
                v.help = "This takes a moment. The launcher only reads the folder.".into();
            }
            Stage::Clean => self.fill_clean(v),
            Stage::StillChanged => self.fill_still_changed(v),
            Stage::LookingAtPack => {
                v.title = "COMMUNITY EDITION FOUND".into();
                v.lead = "Looking at the Community Edition folder...".into();
                v.pairs = pairs([("FOUND AT", short_path(&shown(&self.pack)))]);
                v.help = "This takes a moment. The launcher only reads the folder.".into();
            }
            Stage::Pack => self.fill_pack(v),
            Stage::Done => self.fill_done(v),
        }
    }

    fn step_now(&self) -> usize {
        match self.stage {
            Stage::Finding | Stage::Find | Stage::Folders(Wanted::Game) => 1,
            Stage::Checking | Stage::Wrong => 2,
            Stage::Folders(Wanted::Data)
            | Stage::NoData
            | Stage::Ready
            | Stage::Copying
            | Stage::Failed => 3,
            Stage::Made | Stage::CheckingAgain | Stage::Clean | Stage::StillChanged => 4,
            Stage::LookingAtPack | Stage::Pack | Stage::CopyingPack | Stage::PackFailed => 5,
            Stage::Done => 6,
        }
    }

    fn steps(&self) -> Vec<ui::Step> {
        let now = self.step_now();
        let names = [
            "Find the game",
            "Check the files",
            "Make mod profiles",
            "Run Steam's Verify",
            if now == 6 {
                "Import a pack"
            } else {
                "Import a pack (optional)"
            },
            "Done",
        ];
        let no_mods = self.look.profiles.is_empty();
        let step = |(i, name): (usize, &&str)| {
            let n = i + 1;
            let mut s = ui::Step {
                name: (*name).into(),
                now: n == now,
                tick: n < now || n == now && matches!(self.stage, Stage::Clean | Stage::Done),
                past: n <= now,
                ..ui::Step::default()
            };
            if n == 2 && self.stage == Stage::Wrong {
                s.warning = match &self.wrong {
                    Some(CheckError::WrongVersion { .. }) => "not 1.60",
                    Some(CheckError::NotAGameFolder) => "not the game",
                    Some(CheckError::Missing(_)) => "files missing",
                    _ => "not read",
                }
                .into();
            }
            if n == 3 && matches!(self.stage, Stage::NoData) {
                s.warning = "no folder".into();
            }
            let skipped = match n {
                3 => no_mods && now > 4,
                // Vanilla was ready before.
                4 => now > 4 && self.again.is_none(),
                5 => now == 6 && !self.pack_made,
                _ => false,
            };
            if skipped {
                s.tick = false;
                s.note = if n == 5 { "skipped" } else { "not needed" }.into();
            }
            s
        };
        names.iter().enumerate().map(step).collect()
    }

    fn your_files(&self) -> &'static [&'static str] {
        if self.stage == Stage::Done {
            return &[
                "The game folder was only read.",
                "Copies are in your Open-R63 folder.",
                "Saves and key binds are in every profile.",
            ];
        }
        &[
            "The game folder is only read.",
            "Copies go to your Open-R63 folder.",
            "Saves and key binds go into every profile.",
            "Files already in your Open-R63 folder are kept.",
        ]
    }

    fn fill_find(&self, v: &mut ui::SetupView) {
        v.title = "FIND THE GAME".into();
        let n = self.found.len();
        if n == 0 {
            v.lead = "Raven Shield was not found in Steam".into();
            v.intro = "Install Rainbow Six 3 Gold in Steam and press Check again, or pick the \
                       folder it is in."
                .into();
            v.help =
                "Pick the folder that holds System and Maps. The launcher never changes it.".into();
            return;
        }
        let steam = self
            .found
            .iter()
            .filter(|f| f.name != "Used before")
            .count();
        v.lead = match steam {
            0 => "Raven Shield was not found in Steam".into(),
            1 => "Found Raven Shield in Steam".into(),
            n => format!("Found Raven Shield in {n} Steam libraries"),
        }
        .into();
        v.intro = if n > 1 {
            "Pick the one you play. The launcher only reads it; next it checks the files."
        } else {
            "The launcher only reads it; next it checks the files."
        }
        .into();
        let row = |(i, f): (usize, &Found)| {
            let version = self.versions.iter().find(|(d, _)| *d == f.dir);
            let (right, tick, warn) = match version.map(|(_, v)| v) {
                None => ("Not checked yet".to_string(), false, false),
                Some(Ok(())) => (GAME.into(), true, false),
                Some(Err(e)) => (wrong_short(e).into(), false, true),
            };
            ui::SetupRow {
                name: f.name.as_str().into(),
                detail: short_path(&shown(&f.dir)).into(),
                right: right.into(),
                tick,
                warn,
                selected: i == self.selected,
                index: i as i32,
            }
        };
        v.rows = model(self.found.iter().enumerate().map(row).collect());
        v.help = "Not listed? Pick another folder: the one that holds System and Maps. The \
                  launcher never changes it."
            .into();
    }

    fn fill_folders(&self, v: &mut ui::SetupView, wanted: Wanted) {
        v.title = match wanted {
            Wanted::Game => "PICK THE GAME FOLDER",
            Wanted::Data => "PICK A FOLDER FOR OPEN-R63",
        }
        .into();
        v.folders = true;
        let at = self.folders.dir().map(|d| short_path(&shown(d)));
        v.pairs = pairs([("FOLDER", at.unwrap_or("Your drives".into()))]);
        if self.folders.loading {
            v.intro = "Reading the folder...".into();
        } else {
            let first = self.folders.first;
            let row = |(i, name): (usize, &str)| ui::SetupRow {
                name: if name == ".." { "Up one folder" } else { name }.into(),
                selected: first + i == self.folders.selected,
                index: (first + i) as i32,
                ..ui::SetupRow::default()
            };
            v.rows = model(self.folders.shown().enumerate().map(row).collect());
            v.first = first as i32;
            v.total = self.folders.len() as i32;
        }
        if let Some(why) = self.folders.error() {
            v.box_text = why.into();
            v.box_amber = true;
        } else if self.folders.is_game() && wanted == Wanted::Game {
            v.box_text = "This folder holds System and Maps.".into();
        }
        v.help = match wanted {
            Wanted::Game => {
                "Open the folder that holds System and Maps, then Use this folder. The launcher \
                 never changes it."
            }
            Wanted::Data if self.around.has_files => {
                "Copies, saves and settings go into this folder from now on. Those in the old \
                 folder stay there."
            }
            Wanted::Data => {
                "Copies, saves and settings go into this folder from now on. Pick one on a drive \
                 with enough space."
            }
        }
        .into();
    }

    fn fill_wrong(&self, v: &mut ui::SetupView) {
        v.title = "CHECK THE FILES".into();
        let folder = ("FOLDER", short_path(&shown(&self.game)));
        let needed = ("NEEDED", format!("{GAME}, the version Steam sells today"));
        v.todo = "WHAT TO DO".into();
        let bullets: &[&str] = match &self.wrong {
            Some(CheckError::WrongVersion { found }) => {
                v.lead = "This is another version; Open-R63 needs 1.60 (build 412).".into();
                v.pairs = pairs([folder, ("FOUND", capital(found)), needed]);
                &[
                    "If this is your Steam copy, let Steam finish updating it, then press Check again.",
                    IN_LIBRARY,
                    "Other versions may work later; Open-R63 supports only 1.60 (build 412) for now.",
                ]
            }
            Some(CheckError::Missing(files)) => {
                v.lead = match files.len() {
                    1 => "A game file is missing.".into(),
                    n => format!("{n} game files are missing."),
                }
                .into();
                let mut names = files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                if files.len() > 3 {
                    names += &format!(" and {} more", files.len() - 3);
                }
                v.pairs = pairs([folder, ("MISSING", names), needed]);
                &[
                    "In Steam, run Verify integrity of game files, then press Check again. It also \
                     puts back stock files that mods changed.",
                    IN_LIBRARY,
                ]
            }
            Some(CheckError::Unreadable(why)) => {
                v.lead = "This folder cannot be read.".into();
                v.pairs = pairs([folder, ("WHY", capital(why))]);
                &[
                    "Connect its drive if it is not connected, then press Check again.",
                    "Close other programs that may hold its files.",
                    IN_LIBRARY,
                ]
            }
            _ => {
                v.lead = "This folder is not a Rainbow Six 3 install.".into();
                v.pairs = pairs([folder, needed]);
                &[
                    "Pick the folder that holds System and Maps, not one inside it.",
                    IN_LIBRARY,
                ]
            }
        };
        v.bullets = strings(bullets.iter().copied());
        v.help = "Nothing in this folder was changed; the launcher only read it.".into();
    }

    fn fill_no_data(&self, v: &mut ui::SetupView) {
        v.title = "YOUR OPEN-R63 FOLDER".into();
        let (lead, folder, why) = match &self.no_data {
            NoFolder::Present(why) => (
                "The launcher can't write in your Open-R63 folder.",
                &self.around.data,
                why,
            ),
            NoFolder::Picked(dir, why) => {
                ("The launcher can't use the folder you picked.", dir, why)
            }
            NoFolder::Settings(dir, why) => {
                ("The launcher can't write in its settings folder.", dir, why)
            }
        };
        v.lead = lead.into();
        v.pairs = pairs([
            ("FOLDER", short_path(&shown(folder))),
            ("WHY", capital(why)),
        ]);
        v.todo = "WHAT TO DO".into();
        let mut bullets = vec!["Connect its drive if it is not connected, then press Check again."];
        if let NoFolder::Settings(..) = self.no_data {
            bullets = vec![
                "Make sure that you may write in it: the launcher keeps there which folder you \
                 picked.",
                "Then choose the folder again.",
            ];
        } else if let NoFolder::Picked(..) = self.no_data {
            bullets = vec![
                "Choose another folder. Copies, saves and settings go there then.",
                "Check again looks at the folder you had before.",
            ];
        } else if self.around.can_move_data {
            bullets.push("Or choose another folder. Copies, saves and settings go there then.");
            if self.around.has_files {
                bullets.push(STAYS);
            }
        } else {
            bullets
                .push("Make sure that you may write in it, and that its drive is not read-only.");
        }
        v.bullets = strings(bullets);
        v.help = "Nothing was copied. The game folder is as it was.".into();
    }

    fn mods_line(&self) -> String {
        let n = self.look.folder.mods.len();
        if n == 0 {
            return format!(
                "Your Steam folder is {GAME} with files changed or added by hand. They become a \
                 mod profile of their own. Your saves and key binds go into every profile, vanilla \
                 too."
            );
        }
        let mods = count(n, "mod");
        if self.stage == Stage::Made {
            return format!("Your Steam folder is {GAME} with {mods} copied in by hand.");
        }
        let each = if n == 1 {
            "It becomes its own mod profile"
        } else {
            "Each mod becomes its own mod profile"
        };
        format!(
            "Your Steam folder is {GAME} with {mods} copied in by hand. {each}. Your saves and \
             key binds go into every profile, vanilla too."
        )
    }

    /// The table of what is copied, the tasks beside it.
    fn fill_work(&self, v: &mut ui::SetupView) {
        v.work = true;
        v.title = if self.look.folder.is_clean() {
            "YOUR SAVES AND KEY BINDS"
        } else {
            "MODS FOUND IN YOUR GAME FOLDER"
        }
        .into();
        v.intro = if self.look.folder.is_clean() {
            format!("Your Steam folder is {GAME}. Your saves and key binds are copied for Vanilla.")
        } else {
            self.mods_line()
        }
        .into();
        v.table = self.table();
        self.fill_space(v);
        let n = self.look.folder.changed.len();
        let stock = match n {
            0 => "any stock files the mods changed".into(),
            n => format!("the {} the mods changed", count(n, "stock file")),
        };
        let verify = self.needs_verify();
        if verify {
            v.box_text = format!(
                "Make mod profiles first. Steam's Verify puts back {stock}, so the mods stop \
                 working from your Steam folder."
            )
            .into();
            v.box_amber = true;
        }
        let total = self.total();
        let amount = size_text(total.bytes);
        let first = match self.stage {
            Stage::Ready => match self.short() {
                Some(more) => {
                    let text = format!("Make mod profiles: needs {} more space.", size_text(more));
                    v.help = if self.around.can_move_data {
                        format!(
                            "Copies need {amount}. Free space on that drive, or choose a folder on \
                             another drive for your Open-R63 folder. Nothing has been copied yet."
                        )
                    } else {
                        format!(
                            "Copies need {amount}. Free space on that drive, then check again. \
                             What was copied before is kept."
                        )
                    }
                    .into();
                    task(text)
                }
                None if !self.has_new() && self.has_other() => {
                    v.help = "A refresh copies the files that changed in your game folder. Saves, \
                              plans and key binds are kept either way."
                        .into();
                    let size = size_text(self.look.refresh.bytes);
                    task(match self.short_for_refresh() {
                        Some(more) => format!(
                            "Your mod profiles were made from other files. A refresh ({size}) needs \
                             {} more space.",
                            size_text(more)
                        ),
                        None => format!(
                            "Your mod profiles were made from other files. Refresh them ({size})?"
                        ),
                    })
                }
                None => {
                    let n = self.look.profiles.iter();
                    let n = n.filter(|p| p.have == Have::Nothing).count();
                    let how_long = if total.bytes > 1_000_000_000 {
                        ", a few minutes"
                    } else {
                        ""
                    };
                    v.help = format!(
                        "Copies the mods, your saves and key binds into {} ({amount}{how_long}). \
                         The game folder is only read.",
                        count(n, "mod profile")
                    )
                    .into();
                    task(format!("Make mod profiles ({amount})."))
                }
            },
            Stage::Copying => {
                v.help = if verify {
                    "Don't run Steam's Verify until this says done: after the copy, every file is \
                     checked."
                } else {
                    "Every file is checked after it is copied. The game folder is only read."
                }
                .into();
                self.copying_task()
            }
            Stage::Failed => {
                self.fill_error(v);
                task("Make mod profiles: stopped.".into())
            }
            _ => self.fill_made(v, &stock),
        };
        let mut tasks = vec![first];
        if verify || self.stage == Stage::Made {
            let made = self.stage == Stage::Made;
            tasks.push(ui::Task {
                text: if made {
                    VERIFY
                } else {
                    "Run Steam's Verify after step 1"
                }
                .into(),
                locked: !made,
                ..ui::Task::default()
            });
            tasks.push(ui::Task {
                text: if made {
                    "Check the folder again after Steam says it's done."
                } else {
                    "Check the folder again after step 2"
                }
                .into(),
                off: !made,
                ..ui::Task::default()
            });
            if made && !self.around.mod_profiles.is_empty() {
                tasks.push(ui::Task {
                    apart: true,
                    ..ui::Task::default()
                });
            }
        }
        v.tasks = self.tasks(tasks);
    }

    fn fill_made(&self, v: &mut ui::SetupView, stock: &str) -> ui::Task {
        let r = &self.report;
        let n = r.profiles_made.len() + r.profiles_refreshed.len();
        v.box_amber = false;
        v.box_text = if n > 0 {
            let all = self.total();
            format!(
                "Copied and checked: {}, {} in {}. You can run Verify now.",
                count(all.files, "file"),
                size_text(all.bytes),
                count(n, "mod profile")
            )
        } else if self.around.mod_profiles.is_empty() {
            "There was nothing to copy. You can run Verify now.".into()
        } else {
            "Your mod profiles have their own copies. You can run Verify now.".into()
        }
        .into();
        let (kept, unused) = self.left_files();
        let mut extra = Vec::new();
        if !kept.is_empty() {
            extra.push(format!(
                "Kept {} already in your Open-R63 folder.",
                count(kept.len(), "file")
            ));
        }
        if !unused.is_empty() {
            let are = if unused.len() == 1 { "is" } else { "are" };
            extra.push(format!(
                "{} {are} not used by Open-R63.",
                count(unused.len(), "DLL or ASI add-on")
            ));
        }
        if !r.left_out.is_empty() {
            extra.push(format!(
                "Not made again, as you renamed or removed them: {}.",
                self.shown_for(&r.left_out).join(", ")
            ));
        }
        v.extra = strings(extra.iter().map(String::as_str));
        v.help = if self.spot == Spot::Button(Do::PlayNow) {
            "Your mod profiles have their own checked copies and work now. Only Vanilla waits for \
             Verify."
                .into()
        } else {
            format!(
                "Opens Rainbow Six 3 in Steam. Verify puts back {stock}; your mod profiles keep \
                 their own checked copies."
            )
            .into()
        };
        ui::Task {
            text: "Mod profiles made.".into(),
            tick: true,
            ..ui::Task::default()
        }
    }

    fn copying_task(&self) -> ui::Task {
        let c = &self.copied;
        // The rows that are copied, in the order of the copy.
        let rows = self.rows_to_copy();
        let text = if self.stopping {
            "Stopping the copy...".into()
        } else if c.layer.is_empty() {
            "Getting ready to copy...".into()
        } else if c.files_done >= c.files {
            "Copying your saves and key binds...".into()
        } else {
            let shared = !self.is_own(&c.layer);
            let what = if shared {
                "the shared part".into()
            } else {
                self.layer_name(&c.layer)
            };
            let at = (self.finished.len() + 1).min(rows);
            format!("Copying {what} ({at} of {rows})")
        };
        let done = format!(
            "{} of {}{}",
            size_text(c.bytes_done),
            size_text(c.bytes),
            time_left(c)
        );
        ui::Task {
            text: text.into(),
            strong: true,
            bar: if c.bytes == 0 {
                0.0
            } else {
                (c.bytes_done as f32 / c.bytes as f32).clamp(0.0, 1.0)
            },
            has_bar: true,
            under: if c.bytes == 0 {
                "The files are being read.".into()
            } else {
                done.into()
            },
            ..ui::Task::default()
        }
    }

    /// How many rows of the table this copy fills, the saves among them.
    fn rows_to_copy(&self) -> usize {
        let look = self.current();
        let new = |h: Have| h == Have::Nothing || self.refresh && h == Have::Other;
        // One without files of its own has only the shared part.
        let own = look
            .profiles
            .iter()
            .filter(|p| new(p.have) && p.amount.files > 0)
            .count();
        own + usize::from(look.shared.files > 0) + usize::from(look.saves.files > 0)
    }

    fn fill_error(&self, v: &mut ui::SetupView) {
        let e = &self.error;
        let at = e.layer.as_deref().map(|l| self.layer_name(l));
        let at = at.map_or(String::new(), |n| format!(" at {n}"));
        let names = self.shown_for(&e.made);
        let kept = match &names[..] {
            [] => String::new(),
            [one] => format!(" {one} is copied and kept."),
            more => format!(" {} are copied and kept.", listed(more)),
        };
        let refresh = self.refresh && self.stage == Stage::Failed && self.has_other();
        let kept = if e.half_refreshed {
            kept + " The refresh of your mod profiles is only half done; the next start of the \
                    launcher puts them right."
        } else if refresh {
            kept + " A refresh that did not finish changed nothing."
        } else {
            kept
        };
        let gone = [&self.game, &self.pack]
            .into_iter()
            .find(|p| p.is_absolute() && !e.unread.is_empty() && e.unread[0].starts_with(p));
        let n = e.unread.len();
        let (why, help) = if e.full {
            (
                format!("Copy stopped{at}: the drive is full."),
                "Free some space on the drive of your Open-R63 folder, then Try again; finished \
                 profiles are kept.",
            )
        } else if n > 0 && gone.is_some() && e.unread.iter().all(|f| !f.exists()) {
            (
                format!("Copy stopped{at}: the folder it copies from can't be found any more."),
                "Connect its drive or put the folder back, then Try again; finished profiles are \
                 kept.",
            )
        } else if n > 0 {
            (
                format!("Copy stopped{at}: {} could not be read.", count(n, "file")),
                "A file can't be read when another program holds it or the drive has errors. Close \
                 other programs, then Try again; finished profiles are kept.",
            )
        } else {
            (
                format!("Setup stopped{at}. {}", capital(&e.text)),
                "Your game folder is as it was. Try again when the cause is gone; finished \
                 profiles are kept.",
            )
        };
        v.box_text = format!("{why}{kept}").into();
        v.box_amber = true;
        v.help = help.into();
    }

    fn table(&self) -> ui::SetupTable {
        let look = self.current();
        let (copying, made) = match self.stage {
            Stage::Copying | Stage::CopyingPack | Stage::Failed | Stage::PackFailed => {
                (true, false)
            }
            Stage::Made => (false, true),
            _ => (false, false),
        };
        let failed = matches!(self.stage, Stage::Failed | Stage::PackFailed);
        let at = match failed {
            true => self.error.layer.as_deref().unwrap_or_default(),
            false => &self.copied.layer,
        };
        let row = |name: &str, a: Amount| ui::TableRow {
            name: name.into(),
            parts: parts(name),
            files: a.files.to_string().into(),
            size: short_size(a.bytes).into(),
            ..ui::TableRow::default()
        };
        let state = |mut r: ui::TableRow, is_at: bool, done: bool| {
            if made || copying && done {
                r.tick = true;
            } else if copying && is_at && failed {
                r.tag = "stopped".into();
            } else if copying && is_at {
                r.state = format!("{}%", self.layer_percent()).into();
            } else if copying {
                r.state = "-".into();
            }
            r
        };
        let mut rows = Vec::new();
        for (p, name) in look.profiles.iter().zip(look.shown()) {
            let mut r = row(&name, p.amount);
            let there = match p.have {
                Have::Nothing => "",
                Have::Same => "you have it",
                Have::Other if self.refresh && (copying || made) => "",
                Have::Other => "other files",
                Have::Theirs => "your own",
                Have::LeftOut => "left out",
            };
            if there.is_empty() {
                let is_at = p.layers.iter().any(|l| l == at);
                let done = self.has_all(p);
                r = state(r, is_at && !at.is_empty(), done);
            } else {
                r.state = there.into();
                r.quiet = true;
            }
            rows.push(r);
        }
        // More than there is room for.
        const ROWS: usize = 8;
        if rows.len() > ROWS {
            let more = rows.split_off(ROWS - 1).len();
            rows.push(ui::TableRow {
                parts: parts(&format!("{more} more mod profiles")),
                name: format!("{more} more mod profiles").into(),
                quiet: true,
                ..ui::TableRow::default()
            });
        }
        if look.shared.files > 0 {
            let is_at = !at.is_empty() && !self.is_own(at);
            let done = self.has_shared();
            rows.push(state(
                row("Shared by all profiles", look.shared),
                is_at,
                done,
            ));
        }
        if look.saves.files > 0 {
            rows.push(state(row("Saves and key binds", look.saves), false, false));
        }
        let mut total = row("Total", self.total());
        total.strong = true;
        let words = rows.iter().any(|r| r.state.len() > 4);
        if !look.profiles.is_empty() || look.saves.files > 0 {
            rows.push(total);
        }
        ui::SetupTable {
            title: "WHAT WILL BE COPIED".into(),
            columns: strings(["PROFILE", "FILES", "SIZE", ""]),
            rows: model(rows),
            state_room: words.into(),
            ..ui::SetupTable::default()
        }
    }

    fn fill_space(&self, v: &mut ui::SetupView) {
        // After a copy that stopped the number is an old one.
        let stopped = matches!(self.stage, Stage::Failed | Stage::PackFailed);
        let Some(free) = self.current().free.filter(|_| !stopped) else {
            return;
        };
        v.space = match self.short() {
            Some(more) if matches!(self.stage, Stage::Ready | Stage::Pack) => {
                v.space_amber = true;
                format!(
                    "Free space on that drive: {}. The copy needs {}: {} more.",
                    size_text(free),
                    size_text(self.total().bytes),
                    size_text(more)
                )
            }
            Some(_) => return,
            None if self.stage == Stage::Ready
                && self.has_other()
                && self.short_for_refresh().is_some() =>
            {
                format!("Free space on that drive: {}.", size_text(free))
            }
            None => format!("Free space on that drive: {}. Enough.", size_text(free)),
        }
        .into();
    }

    fn fill_clean(&self, v: &mut ui::SetupView) {
        v.title = "CHECK THE FOLDER AGAIN".into();
        v.box_text = format!("Your Steam folder is stock {GAME} again. Vanilla is ready.").into();
        let look = self.again.as_ref().unwrap_or(&self.look);
        let added = look.folder.added.len();
        let mut all = vec![(
            "CHECKED",
            "The game's own files: none changed by mods".to_string(),
        )];
        if added > 0 {
            let are = if added == 1 { "is" } else { "are" };
            all.push((
                "ADDED FILES",
                format!(
                    "{} {are} still in the folder. Steam's Verify leaves added files; Vanilla runs \
                     with them hidden.",
                    count(added, "mod file")
                ),
            ));
        }
        let n = self.around.mod_profiles.len();
        if n > 0 {
            let each = if n == 1 { "with" } else { "each with" };
            all.push(("MOD PROFILES", format!("{n}, {each} its own checked copy")));
        }
        v.pairs = pairs(all);
        v.help = if look.packs.is_empty() {
            "Everything is ready. Next: Done."
        } else {
            "Next: the Community Edition folder that was found, then Done."
        }
        .into();
    }

    fn fill_still_changed(&self, v: &mut ui::SetupView) {
        v.title = "CHECK THE FOLDER AGAIN".into();
        let look = self.again.as_ref().unwrap_or(&self.look);
        let (changed, added) = (&look.folder.changed, &look.folder.added);
        let n = changed.len();
        let are = if n == 1 { "is" } else { "are" };
        v.box_text = format!(
            "{} {are} still changed. Steam's Verify may not have finished; Vanilla waits.",
            count(n, "stock file")
        )
        .into();
        v.box_amber = true;
        const ROWS: usize = 6;
        let of = |name: &String, what: &str, warn: bool| ui::TableRow {
            name: name.as_str().into(),
            parts: parts(name),
            state: what.into(),
            warn,
            ..ui::TableRow::default()
        };
        // Some room for the added ones, but the changed ones matter.
        let first = changed
            .len()
            .min(if added.is_empty() { ROWS } else { ROWS - 2 });
        let second = added.len().min(ROWS - first);
        let mut rows: Vec<ui::TableRow> = Vec::new();
        rows.extend(
            changed[..first]
                .iter()
                .map(|f| of(f, "Still changed", true)),
        );
        rows.extend(
            added[..second]
                .iter()
                .map(|f| of(f, "Added by a mod", false)),
        );
        let more: Vec<String> = [
            (changed.len() - first, "more changed file"),
            (added.len() - second, "more added file"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| count(n, what))
        .collect();
        v.table = ui::SetupTable {
            columns: strings(["FILE", "", "", "WHAT"]),
            rows: model(rows),
            more: more.join(", ").into(),
            state_room: 2,
            ..ui::SetupTable::default()
        };
        // Steam's list does not have this one, so Verify never puts it back.
        let settings = changed
            .iter()
            .any(|f| f.eq_ignore_ascii_case("system/ravenshield.ini"));
        v.after = if settings {
            "Verify does not put back System/RavenShield.ini: delete it, or take the mods' lines \
             out of it. The game writes a new one."
        } else {
            "Changed files: run Verify again and wait until Steam says it's done. Added files can \
             stay: Vanilla runs with them hidden."
        }
        .into();
        let files = match n {
            1 => "this file".into(),
            n => format!("these {n} files"),
        };
        v.help = if self.around.mod_profiles.is_empty() {
            format!("Vanilla waits for {files}. Nothing else is wrong.")
        } else {
            format!(
                "Your mod profiles have their own checked copies and work now. Only Vanilla waits \
                 for {files}."
            )
        }
        .into();
    }

    fn fill_pack(&self, v: &mut ui::SetupView) {
        v.title = "COMMUNITY EDITION FOUND".into();
        v.lead = "Make mod profiles from this Community Edition folder?".into();
        v.pairs = pairs([("FOUND AT", short_path(&shown(&self.pack)))]);
        let look = &self.pack_look;
        let row = |(p, name): (&rs3_launch::setup::run::PlannedProfile, String)| {
            let (state, warn) = match p.have {
                Have::Nothing => ("new", false),
                Have::Same => ("you have it", false),
                Have::Other => ("other files", true),
                Have::Theirs => ("you have your own", false),
                Have::LeftOut => ("renamed or removed", false),
            };
            ui::TableRow {
                name: name.as_str().into(),
                parts: parts(&name),
                files: p.amount.files.to_string().into(),
                size: short_size(p.amount.bytes).into(),
                state: state.into(),
                warn,
                quiet: p.have != Have::Nothing,
                ..ui::TableRow::default()
            }
        };
        let mut rows: Vec<ui::TableRow> = look.profiles.iter().zip(look.shown()).map(row).collect();
        const ROWS: usize = 8;
        let mut more = String::new();
        if rows.len() > ROWS {
            more = format!("{} more mods", rows.split_off(ROWS).len());
        }
        v.table = ui::SetupTable {
            columns: strings(["MOD", "FILES", "SIZE", "STATUS"]),
            rows: model(rows),
            more: more.into(),
            state_room: 2,
            ..ui::SetupTable::default()
        };
        let keys = look.pack_binds;
        v.after = format!(
            "Copies {}. Mods you already have are skipped; this folder is only read.{}{}",
            size_text(look.to_copy.bytes),
            if keys { " " } else { "" },
            if keys { crate::mods::PACK_KEYS } else { "" }
        )
        .into();
        if self.short().is_some() {
            self.fill_space(v);
        }
        v.help = "Optional. Not now goes to Done; Mods can import this folder later.".into();
    }

    fn fill_pack_work(&self, v: &mut ui::SetupView) {
        v.work = true;
        v.title = "COMMUNITY EDITION".into();
        v.intro =
            "Each mod of the Community Edition folder becomes its own mod profile. The folder \
                   is only read."
                .into();
        v.table = self.table();
        v.help = "Every file is checked after it is copied.".into();
        let first = if self.stage == Stage::PackFailed {
            self.fill_error(v);
            task("Make mod profiles: stopped.".into())
        } else {
            self.copying_task()
        };
        v.tasks = self.tasks(vec![first]);
    }

    fn fill_done(&self, v: &mut ui::SetupView) {
        v.title = "YOU'RE SET UP".into();
        v.lead = "Ready to play".into();
        let mods = &self.around.mod_profiles;
        let mut names = mods.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        if mods.len() > 8 {
            names += &format!(" and {} more", mods.len() - 8);
        }
        if names.is_empty() {
            names = "None yet. Mods can make them from a pack folder.".into();
        }
        let saves = match (&self.around.saves[..], mods.is_empty()) {
            ("", _) => "No saves yet".into(),
            (s, true) => format!("{s}, copied for Vanilla"),
            (s, false) => format!("{s}, copied into every profile"),
        };
        let renamed: Vec<String> = self
            .report
            .renamed
            .iter()
            .map(ToString::to_string)
            .collect();
        let mut all = vec![
            ("VANILLA", format!("Steam folder checked: {GAME}.")),
            ("MOD PROFILES", names),
            ("YOUR SAVES", saves),
            ("GAME FOLDER", "Not changed by Open-R63".into()),
        ];
        if !renamed.is_empty() {
            all.insert(2, ("ANOTHER NAME", renamed.join("\n")));
        }
        if let Some(text) = &self.report.old_saves {
            all.insert(1, ("OLD SAVES", text.clone()));
        }
        v.pairs = pairs(all);
        v.help =
            "Profiles opens next, on Vanilla. Everything above is also listed under Mods.".into();
    }
}

fn task(text: String) -> ui::Task {
    ui::Task {
        text: text.into(),
        ..ui::Task::default()
    }
}

fn pairs<'a>(all: impl IntoIterator<Item = (&'a str, String)>) -> slint::ModelRc<ui::Pair> {
    let pair = |(key, value): (&str, String)| ui::Pair {
        key: key.into(),
        value: value.into(),
    };
    model(all.into_iter().map(pair).collect())
}

pub(crate) fn percent(done: u64, of: u64) -> u64 {
    (done.min(of) * 100).checked_div(of).unwrap_or(0)
}

/// A size for a column.
pub(crate) fn short_size(bytes: u64) -> String {
    match bytes {
        0 => "-".into(),
        1..1_000_000 => "< 1 MB".into(),
        _ => size_text(bytes),
    }
}

/// What is left to copy at the speed so far.
pub(crate) fn time_left(c: &Copied) -> String {
    let secs = c.elapsed.as_secs_f64();
    if secs < 3.0 || c.bytes_done == 0 || c.bytes_done >= c.bytes {
        return String::new();
    }
    let left = secs / c.bytes_done as f64 * (c.bytes - c.bytes_done) as f64;
    let minutes = (left / 60.0).ceil();
    if minutes <= 1.0 {
        ", less than a minute left".into()
    } else {
        format!(", about {minutes:.0} minutes left")
    }
}

/// `A, B and C`.
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [start @ .., last] => format!("{} and {last}", start.join(", ")),
    }
}

/// A path as the player knows it, without the `\\?\` that Windows may put before it.
pub(crate) fn shown(p: &Path) -> String {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.into(),
        _ => s.into_owned(),
    }
}

/// What is wrong with a folder in the list of those that were found.
fn wrong_short(e: &CheckError) -> &'static str {
    match e {
        CheckError::NotAGameFolder => "Not the game",
        CheckError::WrongVersion { .. } => "Not 1.60 (build 412)",
        CheckError::Missing(_) => "Files are missing",
        CheckError::Unreadable(_) => "Cannot be read",
    }
}

/// A sentence begins with a capital and ends with a full stop.
fn capital(s: &str) -> String {
    let mut chars = s.trim().chars();
    let first: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    // A path keeps its case.
    let mut out = if s.starts_with(['/', '\\']) {
        s.trim().to_string()
    } else {
        first + chars.as_str()
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// The name of a Steam library by where it is.
pub fn library_name(library: &Path) -> String {
    let parts: Vec<String> = library
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let drive = match &parts[..] {
        ["/", "run", "media", _, name, ..] | ["/", "media", _, name, ..] => Some(*name),
        ["/", "mnt" | "Volumes", name, ..] => Some(*name),
        [first, ..] if first.ends_with(':') => Some(first.trim_start_matches(r"\\?\")),
        _ => None,
    };
    match drive {
        Some(d) => format!("Steam library on {d}"),
        None => "Steam library on this drive".into(),
    }
}
