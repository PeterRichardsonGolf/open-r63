//! The Mods page: the mod profiles, the removed ones, and the import of a pack folder. No window
//! and no files here: `mods_work` does the [`Job`]s.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rs3_launch::devenv::local_date;
use rs3_launch::launcher::profiles::{
    self, Answer, ModHave, Newer, PackLook, PackMod, Removed, RenameError, Saves,
};
use rs3_launch::modimport::ImportReport;
use rs3_launch::names;
use rs3_launch::original_hud::GameFile;
use rs3_launch::settings;
use rs3_launch::setup::run::{Amount, SetupError};
use rs3_launch::setup::size_text;

use crate::facts::{Facts, Profile, Source, VANILLA, layer_title};
use crate::folder_pick::{FolderList, Listing, Picked, SHOWN};
use crate::osk::TextAsk;
use crate::page::{Lie, Out, column, pairs, parts, round, row, sheet};
use crate::setup_flow::{Copied, listed, percent, short_size, time_left};
use crate::state::{
    Act, Action, Dialog, Effect, Input, count, model, plans, saves_of, shown_path, strings, tag,
};
use crate::ui;

/// Work for a thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Rename {
        from: String,
        to: String,
    },
    Remove {
        name: String,
        keep_plans: bool,
    },
    Restore(Removed),
    DeleteNow(Removed),
    /// The game's own HUD pictures for this profile, or the mod's.
    OriginalHud {
        name: String,
        on: bool,
    },
    /// Look at a pack folder.
    Look(PathBuf),
    /// The free space on the drive of the player's data, again.
    Space,
    /// Import it. The answers for the mods that the player has with other files, by profile.
    Import {
        pack: PathBuf,
        answers: Vec<(String, Answer)>,
    },
    StopImport,
    /// The system's own window for picking a folder.
    AskSystem {
        start: Option<PathBuf>,
    },
    List(Option<PathBuf>),
}

/// What became of a [`Job`].
#[derive(Debug)]
// There is one at a time.
#[allow(clippy::large_enum_variant)]
pub enum Did {
    Renamed(Result<String, RenameError>),
    /// The plans that Vanilla did not get.
    Removed(Result<Vec<String>, String>),
    /// The name it got.
    Restored(Result<String, String>),
    Deleted(Result<(), String>),
    HudSet(Result<(), String>),
    /// And the free space on the drive of the player's data.
    Looked(Result<(PackLook, Option<u64>), String>),
    Space(Option<u64>),
    Progress(Copied),
    Imported(Result<ImportReport, SetupError>),
    Picked(Picked),
    Listed(Listing),
}

/// What a button of this page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Rename,
    OpenFolder,
    AskRemove,
    Remove,
    Restore,
    AskDelete,
    Delete,
    PickPack,
    /// Import the folder, after the questions about mods the player has.
    Make,
    /// The answer to one of them.
    Answer(Newer),
    /// Leave the import.
    Close,
    /// Leave it at one of the questions.
    CancelImport,
    AskStop,
    Stop,
    StopAndQuit,
    KeepGoing,
    /// Look at the same folder again.
    Again,
    ShowNew,
    ListHere,
    UseHere,
    Places,
}

impl Do {
    /// Its button in a dialog.
    pub fn in_dialog(self) -> &'static str {
        match self {
            Self::Remove => "REMOVE",
            Self::Delete => "DELETE NOW",
            Self::Answer(Newer::KeepBoth) => "KEEP BOTH",
            Self::Answer(Newer::Replace) => "REPLACE",
            Self::Answer(Newer::Skip) => "SKIP",
            Self::Stop => "STOP",
            Self::StopAndQuit => "STOP AND QUIT",
            Self::KeepGoing => "KEEP IMPORTING",
            Self::ListHere => "PICK FROM A LIST",
            _ => "CANCEL",
        }
    }
}

type But = (Do, String, bool);

/// How the game looks with a profile: what is turned on or off beside the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    OriginalHud,
}

/// One of them, as it is shown.
struct Switch {
    look: Look,
    label: &'static str,
    on: bool,
    /// What it does, in one line, and all of it.
    short: &'static str,
    about: &'static str,
    /// Why it cannot be turned on.
    why_not: Option<&'static str>,
    /// It can be pressed. One that is on can always be turned off.
    works: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Spot {
    /// The selected row of the list.
    #[default]
    Row,
    Import,
    /// The selected row of the table beside the list.
    Table,
    /// One of the [`Switch`]es between the text and the buttons.
    Switch(usize),
    Button(usize),
    /// The text between the list and the buttons, in the one-column layout.
    Text,
    Return,
}

/// What is selected, however the list changes.
pub(crate) enum Selected {
    Nothing,
    Profile(String),
    Removed(Removed),
}

/// What an open question to remove or delete is about.
enum Asked {
    Profile(String),
    /// With what was shown for it.
    Removed(Box<Removed>, String),
}

/// A pack folder that was looked at.
#[derive(Debug, Clone)]
struct Pack {
    dir: PathBuf,
    look: PackLook,
    free: Option<u64>,
}

impl Pack {
    /// What is copied when every mod that the player has with other files is skipped.
    fn least(&self) -> Amount {
        let asked = self.look.mods.iter();
        let asked = asked.filter(|m| matches!(m.have, ModHave::Other(_)));
        let asked: Vec<&str> = asked.map(|m| m.name.as_str()).collect();
        self.look.to_copy_without(&asked)
    }
}

/// How far the import is.
#[derive(Debug, Default)]
enum Stage {
    #[default]
    Idle,
    /// The launcher's own list of folders.
    Folders,
    Looking(PathBuf),
    CannotLook(PathBuf, String),
    Ready(Pack),
    Copying(Pack, Copied),
    Done(PathBuf, Box<ImportReport>),
    Stopped(PathBuf, Box<SetupError>),
}

#[derive(Default)]
pub struct Mods {
    /// A row of the list: the mod profiles, then the removed ones.
    row: usize,
    /// The import is beside the list, not the selected row.
    import: bool,
    spot: Spot,
    /// The selected removed profile.
    removed: usize,
    stage: Stage,
    folders: FolderList,
    /// The answers so far about mods that the player has with other files.
    answers: Vec<(String, Answer)>,
    /// The layers that the import has begun to copy.
    begun: Vec<String>,
    stopping: bool,
    /// The launcher ends when the import has stopped.
    quit_after: bool,
    /// The file name of the profile that is being renamed.
    renaming: Option<String>,
    /// Its old and new name, until that is done.
    renamed: Option<(String, String)>,
    asked: Option<Asked>,
    /// What the launcher does with the player's folder at its start, with the lock for it.
    pub(crate) held: Option<&'static str>,
    /// The profiles changed since the pack folder was looked at.
    stale: bool,
    /// What is being done to the profiles, and what the player reads when it is done.
    doing: Option<(&'static str, String)>,
    /// The job of that.
    changing: Option<Job>,
    /// Said in the help box until something else is selected.
    note: Option<String>,
    /// Goes up with each step of an import, so that an answer that comes too late is known. A
    /// change of a profile leaves it alone: its answer always counts, and it takes none away.
    turn: u64,
    pub(crate) out: Out,
}

impl Mods {
    /// The next step of an import.
    fn job(&mut self, job: Job) {
        self.turn += 1;
        self.out.effects.push(Effect::Mods(self.turn, job));
    }

    /// A change of a profile: what is being done, and what the player reads when it is.
    fn change(&mut self, what: &'static str, said: String, job: Job) {
        self.changing = Some(job.clone());
        self.doing = Some((what, said));
        self.out.effects.push(Effect::Mods(self.turn, job));
    }

    /// The rows of the list: the mod profiles, and the removed ones when there are any.
    fn rows(f: &Facts) -> usize {
        f.mods().len() + usize::from(!f.removed.is_empty())
    }

    /// The selected mod profile.
    fn profile<'a>(&self, f: &'a Facts) -> Option<&'a Profile> {
        f.mods().get(self.row).filter(|_| !self.import).copied()
    }

    /// The removed profiles are beside the list.
    fn on_removed(&self, f: &Facts) -> bool {
        !self.import && self.row == f.mods().len() && !f.removed.is_empty()
    }

    /// The removed profile that is selected, and what is shown for it.
    fn gone<'a>(&self, f: &'a Facts) -> Option<(&'a Removed, String)> {
        let gone = f.removed.get(self.removed).filter(|_| self.on_removed(f))?;
        let name = profiles::shown_removed(&f.removed).swap_remove(self.removed);
        Some((gone, name))
    }

    pub(crate) fn is_copying(&self) -> bool {
        matches!(self.stage, Stage::Copying(..))
    }

    /// What the game must wait for.
    pub(crate) fn waits_for(&self) -> Option<&'static str> {
        if self.is_copying() {
            return Some("Mods is importing a pack...");
        }
        let doing = self.doing.as_ref().map(|(what, _)| *what);
        doing.or(self.held)
    }

    /// Goes to this profile.
    pub(crate) fn select(&mut self, name: &str, f: &Facts) {
        if let Some(i) = f.mods().iter().position(|p| p.name == name) {
            self.go_to(i);
        }
        self.spot = Spot::Row;
    }

    fn go_to(&mut self, row: usize) {
        if self.import || row != self.row {
            self.note = None;
            self.removed = 0;
        }
        self.row = row;
        self.import = false;
    }

    /// What this profile is called in new facts, which can come before the answer of a rename.
    pub(crate) fn name_now(&self, name: &str, f: &Facts) -> String {
        let renamed = self.renamed.as_ref().filter(|(from, to)| {
            let has = |n: &String| f.profiles.iter().any(|p| p.name == *n);
            from == name && !has(from) && has(to)
        });
        renamed.map_or(name, |(_, to)| to).to_string()
    }

    /// What is selected in the list, also while the import is beside it.
    pub(crate) fn selected(&self, f: &Facts) -> Selected {
        match (f.mods().get(self.row), f.removed.get(self.removed)) {
            (Some(p), _) => Selected::Profile(p.name.clone()),
            (None, Some(r)) => Selected::Removed(r.clone()),
            _ => Selected::Nothing,
        }
    }

    /// New facts: the selection stays on what it was on.
    pub(crate) fn keep(&mut self, on: Selected, f: &Facts) {
        match on {
            Selected::Profile(name) => {
                let name = self.name_now(&name, f);
                if let Some(i) = f.mods().iter().position(|p| p.name == name) {
                    self.row = i;
                }
            }
            Selected::Removed(r) => {
                self.row = f.mods().len();
                if let Some(i) = f.removed.iter().position(|now| is_same(now, &r)) {
                    self.removed = i;
                }
            }
            Selected::Nothing => {}
        }
        self.settle(f);
    }

    /// After the facts changed: nothing selected is gone.
    pub(crate) fn settle(&mut self, f: &Facts) {
        self.row = self.row.min(Self::rows(f).saturating_sub(1));
        self.removed = self.removed.min(f.removed.len().saturating_sub(1));
        let ok = match self.spot {
            Spot::Row => !self.import && Self::rows(f) > 0,
            Spot::Table => self.has_table(f),
            Spot::Switch(i) => self.switches(f).get(i).is_some_and(|s| s.works),
            Spot::Button(i) => self.buttons(f).get(i).is_some_and(|b| b.2),
            Spot::Import | Spot::Text | Spot::Return => true,
        };
        if !ok {
            self.spot = self.first_spot(f);
        }
    }

    fn first_spot(&self, f: &Facts) -> Spot {
        if self.import {
            return match &self.stage {
                Stage::Folders => Spot::Table,
                // Its CANCEL is there, but not under a finger that is still on the button.
                Stage::Looking(_) => Spot::Import,
                _ => self.first_button(f).unwrap_or(Spot::Import),
            };
        }
        if Self::rows(f) > 0 {
            Spot::Row
        } else {
            Spot::Import
        }
    }

    fn has_table(&self, f: &Facts) -> bool {
        match self.stage {
            Stage::Folders if self.import => !self.folders.is_empty() || self.folders.loading,
            _ => self.on_removed(f),
        }
    }

    // ---- Input

    pub(crate) fn act(&mut self, act: Act, from: Input, f: &Facts, lie: Lie, stacked: bool) {
        let in_folders = self.import && matches!(self.stage, Stage::Folders);
        match act {
            Act::Activate => self.activate(from, f),
            Act::Back => self.back(f),
            Act::Secondary if in_folders => self.run(Do::UseHere, from, f, false),
            Act::Secondary if self.profile(f).is_some() => self.run(Do::Rename, from, f, false),
            Act::Up | Act::Down | Act::Left | Act::Right => self.step(act, f, lie, stacked),
            Act::NextArea | Act::PrevArea => self.next_area(act == Act::NextArea, f),
            _ => {}
        }
    }

    fn back(&mut self, f: &Facts) {
        match self.spot {
            _ if self.import && self.is_copying() => self.ask_stop(false),
            Spot::Button(_) | Spot::Switch(_) | Spot::Table | Spot::Text if !self.import => {
                self.spot = Spot::Row;
            }
            _ if self.import => self.close_import(f),
            _ => self.out.leave = true,
        }
    }

    /// Everything that is one area, in Tab order.
    fn areas(&self, f: &Facts) -> Vec<Spot> {
        let mut out = Vec::new();
        if Self::rows(f) > 0 {
            out.push(Spot::Row);
        }
        out.push(Spot::Import);
        if self.has_table(f) {
            out.push(Spot::Table);
        }
        out.extend(self.next_switch(f, None, true));
        out.extend(self.first_button(f));
        out.push(Spot::Return);
        out
    }

    fn next_area(&mut self, forward: bool, f: &Facts) {
        let areas = self.areas(f);
        let here = match self.spot {
            Spot::Button(_) => self.first_button(f).unwrap_or(Spot::Return),
            Spot::Switch(_) => self.next_switch(f, None, true).unwrap_or(Spot::Import),
            Spot::Text => Spot::Import,
            s => s,
        };
        let at = areas.iter().position(|a| *a == here).unwrap_or(0);
        self.focus_on(areas[round(at, areas.len(), forward)], f);
    }

    /// The row of the list shows itself beside the list when it gets the focus.
    fn focus_on(&mut self, spot: Spot, f: &Facts) {
        if spot == Spot::Row && Self::rows(f) > 0 {
            self.go_to(self.row);
        }
        self.spot = spot;
    }

    fn first_button(&self, f: &Facts) -> Option<Spot> {
        let buttons = self.buttons(f);
        let on = |i: usize| buttons[i].2;
        (0..buttons.len()).find(|i| on(*i)).map(Spot::Button)
    }

    /// The switch that can be pressed after this one, or before it. From none: the first or last.
    fn next_switch(&self, f: &Facts, from: Option<usize>, down: bool) -> Option<Spot> {
        let all = self.switches(f);
        let mut works = (0..all.len()).filter(|i| all[*i].works);
        let i = match from {
            None if down => works.next(),
            None => works.next_back(),
            Some(at) if down => works.find(|i| *i > at),
            Some(at) => works.rfind(|i| *i < at),
        };
        i.map(Spot::Switch)
    }

    fn step(&mut self, act: Act, f: &Facts, lie: Lie, stacked: bool) {
        let down = act == Act::Down;
        let rows = Self::rows(f);
        let beside = if self.has_table(f) {
            Some(Spot::Table)
        } else {
            self.first_button(f)
        };
        // What is right under the text, and what is right above the buttons.
        let under = self.next_switch(f, None, true).or(beside);
        let above = self.next_switch(f, None, false);
        let buttons: Vec<usize> = {
            let all = self.buttons(f);
            (0..all.len()).filter(|i| all[*i].2).collect()
        };
        let to = match (self.spot, act) {
            (Spot::Row, Act::Up) if self.row > 0 => {
                self.go_to(self.row - 1);
                Spot::Row
            }
            (Spot::Row, Act::Down) if self.row + 1 < rows => {
                self.go_to(self.row + 1);
                Spot::Row
            }
            (Spot::Row, Act::Down) => Spot::Import,
            (Spot::Import, Act::Up) if rows > 0 => {
                self.go_to(rows - 1);
                Spot::Row
            }
            (Spot::Row | Spot::Import | Spot::Text, Act::Right) => beside.unwrap_or(self.spot),
            (Spot::Text, Act::Down) | (Spot::Import, Act::Down) if stacked => {
                match lie.read_past(true) {
                    Some(e) => {
                        self.out.effects.push(e);
                        Spot::Text
                    }
                    None => under.unwrap_or(Spot::Return),
                }
            }
            (Spot::Text, Act::Up) => match lie.read_past(false) {
                Some(e) => {
                    self.out.effects.push(e);
                    Spot::Text
                }
                None => Spot::Import,
            },
            (Spot::Import, Act::Down) => Spot::Return,
            (Spot::Table, Act::Up | Act::Down) => {
                let moved = self.step_table(down, f);
                match self.first_button(f) {
                    _ if moved => Spot::Table,
                    Some(b) if down => b,
                    _ if down => Spot::Return,
                    _ if stacked => Spot::Import,
                    _ => Spot::Table,
                }
            }
            // Left and Right go up and down the tree of folders.
            (Spot::Table, Act::Left) if self.import => {
                if let Some(up) = self.folders.up() {
                    self.open_folder(up);
                }
                Spot::Table
            }
            (Spot::Table, Act::Right) if self.import => {
                if let Some(to) = self.folders.chosen() {
                    self.open_folder(to);
                }
                Spot::Table
            }
            (Spot::Table, Act::Left) => Spot::Row,
            (Spot::Table, Act::Right) => self.first_button(f).unwrap_or(Spot::Table),
            (Spot::Switch(i), Act::Up | Act::Down) => match self.next_switch(f, Some(i), down) {
                Some(next) => next,
                // Beside a list the last one reads the text, as the buttons do without one.
                None if !stacked => match lie.read(down) {
                    Some(e) => return self.out.effects.push(e),
                    None if down => self.first_button(f).unwrap_or(Spot::Return),
                    None => self.spot,
                },
                None if down => self.first_button(f).unwrap_or(Spot::Return),
                None => match lie.read_past(false) {
                    Some(e) => {
                        self.out.effects.push(e);
                        Spot::Text
                    }
                    None => Spot::Import,
                },
            },
            (Spot::Switch(_), Act::Left) if !stacked => Spot::Row,
            (Spot::Switch(_), Act::Right) if !stacked => self.first_button(f).unwrap_or(self.spot),
            (Spot::Button(i), Act::Left | Act::Right) => {
                let at = buttons.iter().position(|b| *b == i).unwrap_or(0);
                match at.checked_add_signed(if act == Act::Right { 1 } else { -1 }) {
                    Some(to) => Spot::Button(buttons[to.min(buttons.len() - 1)]),
                    None if stacked => self.spot,
                    None if self.import || rows == 0 => Spot::Import,
                    None => Spot::Row,
                }
            }
            // There they stand one below the other, or in rows.
            (Spot::Button(i), Act::Down) if stacked && buttons.iter().any(|b| *b > i) => {
                let next = buttons.iter().find(|b| **b > i);
                next.map_or(self.spot, |b| Spot::Button(*b))
            }
            (Spot::Button(i), Act::Up) if stacked && buttons.iter().any(|b| *b < i) => {
                let before = buttons.iter().rev().find(|b| **b < i);
                before.map_or(self.spot, |b| Spot::Button(*b))
            }
            (Spot::Button(_), Act::Up) if above.is_some() => above.unwrap_or(self.spot),
            (Spot::Button(_), Act::Up | Act::Down) => {
                // In the one column the text is above the buttons, and only their end is below.
                let read = if stacked && !down {
                    lie.read_past(false)
                } else {
                    lie.read(down)
                };
                if let Some(e) = read {
                    if stacked && !down {
                        self.spot = Spot::Text;
                    }
                    return self.out.effects.push(e);
                }
                match act {
                    Act::Down => Spot::Return,
                    _ if self.has_table(f) => Spot::Table,
                    _ if stacked => Spot::Import,
                    _ => self.spot,
                }
            }
            (Spot::Return, Act::Up) if stacked => {
                let last = buttons.last().map(|b| Spot::Button(*b));
                last.or(above).unwrap_or(Spot::Import)
            }
            (Spot::Return, Act::Up) => Spot::Import,
            (Spot::Return, Act::Right) => beside.unwrap_or(self.spot),
            (s, _) => s,
        };
        self.spot = to;
    }

    fn step_table(&mut self, down: bool, f: &Facts) -> bool {
        if self.import {
            return self.folders.step(if down { 1 } else { -1 });
        }
        let to = self.removed.checked_add_signed(if down { 1 } else { -1 });
        let to = to.filter(|i| *i < f.removed.len());
        self.removed = to.unwrap_or(self.removed);
        to.is_some()
    }

    fn activate(&mut self, from: Input, f: &Facts) {
        match self.spot {
            Spot::Row => {
                let beside = if self.has_table(f) {
                    Some(Spot::Table)
                } else {
                    self.first_button(f)
                };
                self.spot = beside.unwrap_or(self.spot);
            }
            Spot::Import => self.start_import(from, f),
            Spot::Text => self.spot = self.first_button(f).unwrap_or(Spot::Return),
            Spot::Switch(i) => self.turn_over(i, f),
            Spot::Table if self.import => {
                if let Some(to) = self.folders.chosen() {
                    self.open_folder(to);
                }
            }
            Spot::Table => self.spot = self.first_button(f).unwrap_or(self.spot),
            Spot::Button(i) => {
                if let Some((d, _, true)) = self.buttons(f).get(i) {
                    self.run(*d, from, f, false);
                }
            }
            Spot::Return => self.out.leave = true,
        }
    }

    pub(crate) fn click(&mut self, area: ui::Area, i: usize, f: &Facts) {
        match area {
            ui::Area::List if i < Self::rows(f) => {
                self.go_to(i);
                self.spot = Spot::Row;
            }
            ui::Area::Add => {
                self.spot = Spot::Import;
                self.start_import(Input::Mouse, f);
            }
            ui::Area::Table if self.has_table(f) => {
                if self.import {
                    // The rows that are shown are numbered from the first of them.
                    let i = self.folders.first + i;
                    let again = self.spot == Spot::Table && self.folders.selected == i;
                    self.folders.select(i);
                    self.spot = Spot::Table;
                    if again && let Some(to) = self.folders.chosen() {
                        self.open_folder(to);
                    }
                } else if i < f.removed.len() {
                    self.removed = i;
                    self.spot = Spot::Table;
                }
            }
            ui::Area::Switch if self.switches(f).get(i).is_some_and(|s| s.works) => {
                self.spot = Spot::Switch(i);
                self.turn_over(i, f);
            }
            ui::Area::Preview => {
                if let Some((d, _, true)) = self.buttons(f).get(i) {
                    self.spot = Spot::Button(i);
                    self.run(*d, Input::Mouse, f, false);
                }
            }
            ui::Area::Quit => self.out.leave = true,
            _ => {}
        }
    }

    /// The layout has no text of its own to go to.
    pub(crate) fn leave_text(&mut self) {
        if self.spot == Spot::Text {
            self.spot = Spot::Import;
        }
    }

    /// The list of folders has the focus: letters and the shoulder buttons are for it.
    pub(crate) fn in_folders(&self) -> bool {
        self.import && matches!(self.stage, Stage::Folders)
    }

    pub(crate) fn letter(&mut self, letter: &str) -> bool {
        if self.in_folders() {
            self.spot = Spot::Table;
            self.folders.letter(letter);
        }
        self.in_folders()
    }

    pub(crate) fn leaf(&mut self, pages: isize) {
        self.spot = Spot::Table;
        self.folders.step(pages * SHOWN as isize);
    }

    pub(crate) fn scroll(&mut self, by: isize) {
        self.folders.scroll(by);
    }

    // ---- The switches of a profile

    fn switches(&self, f: &Facts) -> Vec<Switch> {
        let Some(p) = self.profile(f).filter(|_| !f.unread) else {
            return Vec::new();
        };
        // While one is saved it stays as it is, with the focus on it.
        let saves = self.doing.is_some() && matches!(self.changing, Some(Job::OriginalHud { .. }));
        let waits = self.waits_for().is_some() && !saves;
        let why_not = match f.game_hud {
            _ if !p.own_hud => Some("This mod already uses the original HUD."),
            GameFile::Changed => {
                Some("Your game folder has a changed HUD file. Verify the game in Steam.")
            }
            GameFile::NoFolder => Some("Your game folder is not there."),
            GameFile::Original => None,
        };
        vec![Switch {
            look: Look::OriginalHud,
            label: "Original HUD",
            on: p.original_hud,
            short: "The game's own HUD pictures in place of the mod's.",
            about: "The game's own HUD pictures in place of the mod's. They come from your game \
                    folder. Takes effect at the next start.",
            why_not,
            works: !waits && (p.original_hud || why_not.is_none()),
        }]
    }

    fn turn_over(&mut self, i: usize, f: &Facts) {
        let all = self.switches(f);
        let Some(s) = all.get(i).filter(|s| s.works) else {
            return;
        };
        let Some(p) = self.profile(f).filter(|_| self.waits_for().is_none()) else {
            return;
        };
        let (name, on) = (p.name.clone(), !s.on);
        let word = if on { "on" } else { "off" };
        let said = format!(
            "{} is {word} for {} from its next start.",
            s.label,
            p.title()
        );
        let job = match s.look {
            Look::OriginalHud => Job::OriginalHud { name, on },
        };
        self.change("Saving...", said, job);
    }

    // ---- What the buttons do

    /// The buttons beside the list, and whether each can be pressed.
    fn buttons(&self, f: &Facts) -> Vec<But> {
        let but = |d: Do, label: &str| (d, label.to_string(), true);
        let waits = self.waits_for().is_some();
        if !self.import {
            let mut out = if self.profile(f).is_some() {
                vec![
                    but(Do::Rename, "RENAME"),
                    but(Do::OpenFolder, "OPEN FOLDER"),
                    but(Do::AskRemove, "REMOVE PROFILE"),
                ]
            } else if self.gone(f).is_some() {
                vec![
                    but(Do::Restore, "RESTORE"),
                    but(Do::AskDelete, "DELETE NOW"),
                ]
            } else {
                Vec::new()
            };
            let folder = self.profile(f).is_some_and(|p| p.folder != Path::new(""));
            for b in &mut out {
                // Not known yet: its folder, and whether it has plans to keep.
                b.2 = match b.0 {
                    Do::OpenFolder => !f.unread && folder,
                    Do::AskRemove => !waits && !f.unread,
                    _ => !waits,
                };
            }
            return out;
        }
        match &self.stage {
            Stage::Idle => Vec::new(),
            Stage::Looking(_) => vec![but(Do::Close, "CANCEL")],
            Stage::Folders => {
                let here = self.folders.dir().is_some();
                let ok = here && self.folders.error().is_none() && !self.folders.loading;
                vec![
                    (Do::UseHere, "USE THIS FOLDER".into(), ok),
                    (Do::Places, "DRIVES".into(), here),
                    but(Do::Close, "CANCEL"),
                ]
            }
            Stage::CannotLook(..) => vec![
                but(Do::PickPack, "PICK ANOTHER FOLDER"),
                but(Do::Again, "TRY AGAIN"),
                but(Do::Close, "CANCEL"),
            ],
            Stage::Ready(p) => match to_make(&p.look).count() {
                0 => vec![
                    but(Do::PickPack, "PICK ANOTHER FOLDER"),
                    but(Do::Close, "CLOSE"),
                ],
                n => {
                    let what = if n == 1 { "PROFILE" } else { "PROFILES" };
                    let fits = p.free.is_none_or(|b| b >= p.least().bytes);
                    vec![
                        (Do::Make, format!("MAKE {n} {what}"), fits && !waits),
                        but(Do::PickPack, "PICK ANOTHER FOLDER"),
                        but(Do::Close, "CANCEL"),
                    ]
                }
            },
            Stage::Copying(..) => vec![(Do::AskStop, "STOP IMPORT".into(), !self.stopping)],
            Stage::Done(_, r) => {
                let mut out = Vec::new();
                if !r.profiles.is_empty() {
                    out.push(but(Do::ShowNew, "SHOW IN THE LIST"));
                }
                out.push(but(Do::Close, "CLOSE"));
                out
            }
            Stage::Stopped(..) => vec![
                but(Do::Again, "LOOK AT THE FOLDER AGAIN"),
                but(Do::Close, "CLOSE"),
            ],
        }
    }

    /// `check`: the box of the dialog that asked was ticked.
    pub(crate) fn run(&mut self, d: Do, from: Input, f: &Facts, check: bool) {
        match d {
            Do::Rename => {
                let p = self.profile(f).filter(|_| self.waits_for().is_none());
                let Some((name, shown)) = p.map(|p| (p.name.clone(), p.title())) else {
                    return;
                };
                let others = f.profiles.iter().filter(|p| p.name != name);
                self.out.ask = Some(TextAsk {
                    title: "RENAME MOD PROFILE".into(),
                    note: "Each profile needs its own name, up to 40 characters. Files, saves and \
                           key binds stay as they are."
                        .into(),
                    text: shown.into(),
                    limit: 40,
                    taken: others
                        .map(|p| (p.name.clone(), p.title().to_string()))
                        .collect(),
                });
                self.renaming = Some(name);
            }
            Do::OpenFolder => {
                let dir = self.profile(f).map(|p| p.folder.clone());
                self.out.effects.extend(dir.map(Effect::OpenFile));
            }
            Do::AskRemove => {
                if let Some(p) = self.profile(f) {
                    self.out.dialog = Some(ask_remove(p, f));
                    self.asked = Some(Asked::Profile(p.name.clone()));
                }
            }
            Do::Remove => {
                let Some(Asked::Profile(name)) = self.asked.take() else {
                    return;
                };
                if !f.mods().iter().any(|p| p.name == name) {
                    let name = f.shown(&name);
                    let gone = format!("{name} is not there any more. Nothing was removed.");
                    self.note = Some(gone);
                    return;
                }
                self.change(
                    "Removing a profile...",
                    format!("{} is in Removed profiles for 30 days.", f.shown(&name)),
                    Job::Remove {
                        name,
                        keep_plans: check,
                    },
                );
            }
            Do::Restore => {
                if let Some((r, _)) = self.gone(f) {
                    let r = r.clone();
                    self.change("Restoring a profile...", String::new(), Job::Restore(r));
                }
            }
            Do::AskDelete => {
                if let Some((r, name)) = self.gone(f).map(|(r, name)| (r.clone(), name)) {
                    self.out.dialog = Some(Dialog {
                        title: format!("DELETE {} NOW?", name.to_uppercase()),
                        text: format!(
                            "Its mod files, saves and key binds ({}) are deleted at once. This \
                             cannot be undone.",
                            size_text(r.bytes)
                        ),
                        // The title has one line, which may be too short for all of the name.
                        pairs: vec![
                            ("PROFILE".into(), name.clone()),
                            ("FILE NAME".into(), r.name.clone()),
                            ("REMOVED".into(), local_date(r.when)),
                            ("SAVES".into(), saves_removed(&r.saves)),
                        ],
                        tail: "Your Steam folder and pack folders are not changed.".into(),
                        buttons: vec![Action::Mods(Do::Delete), Action::Cancel],
                        focus: 1,
                        width: 640.0,
                        ..Dialog::default()
                    });
                    self.asked = Some(Asked::Removed(Box::new(r), name));
                }
            }
            Do::Delete => {
                let Some(Asked::Removed(r, name)) = self.asked.take() else {
                    return;
                };
                if !f.removed.iter().any(|now| is_same(now, &r)) {
                    self.note = Some(format!(
                        "{name} is not in Removed profiles any more. Nothing was deleted."
                    ));
                    return;
                }
                let said = format!("{name} is deleted.");
                self.change("Deleting a profile...", said, Job::DeleteNow(*r));
            }
            Do::PickPack => self.pick(from),
            Do::Make => {
                self.note = None;
                if self.look_again() {
                    return;
                }
                self.answers.clear();
                self.ask_next(f);
            }
            Do::Answer(a) => {
                let next = self.open_question().map(|(m, old)| {
                    let name = m.beside.as_deref().filter(|_| a == Newer::KeepBoth);
                    let name = name.map(str::to_string);
                    (old.to_string(), Answer { newer: a, name })
                });
                self.answers.extend(next);
                self.ask_next(f);
            }
            Do::Close => self.close_import(f),
            Do::CancelImport => {
                self.close_import(f);
                self.note = Some("The import was cancelled. Nothing was copied or changed.".into());
            }
            Do::AskStop => self.ask_stop(false),
            Do::Stop | Do::StopAndQuit => {
                if self.is_copying() {
                    self.stopping = true;
                    self.quit_after = d == Do::StopAndQuit;
                    // Not a job of its own: the import's answer still counts.
                    self.out
                        .effects
                        .push(Effect::Mods(self.turn, Job::StopImport));
                } else if d == Do::StopAndQuit {
                    self.out.effects.push(Effect::Quit);
                }
            }
            Do::KeepGoing => {}
            Do::Again => {
                let dir = match &self.stage {
                    Stage::CannotLook(d, _) | Stage::Stopped(d, _) => d.clone(),
                    _ => return,
                };
                self.look_at(dir);
            }
            Do::ShowNew => {
                let first = match &self.stage {
                    Stage::Done(_, r) => r.profiles.iter().min().cloned(),
                    _ => None,
                };
                self.close_import(f);
                self.select(&first.unwrap_or_default(), f);
            }
            Do::ListHere => self.list_folders(),
            Do::UseHere => {
                let ok = self.folders.error().is_none() && !self.folders.loading;
                if let Some(dir) = self.folders.dir().filter(|_| ok) {
                    self.look_at(dir.to_path_buf());
                }
            }
            Do::Places => self.open_folder(None),
        }
    }

    /// The player wrote a name.
    pub(crate) fn written(&mut self, to: String) {
        if let Some(from) = self.renaming.take() {
            self.renamed = Some((from.clone(), to.clone()));
            let job = Job::Rename { from, to };
            self.change("Renaming a profile...", String::new(), job);
        }
    }

    // ---- The import

    pub(crate) fn start_import(&mut self, from: Input, f: &Facts) {
        let back = !std::mem::replace(&mut self.import, true);
        self.note = None;
        match self.stage {
            // It is there already.
            Stage::Copying(..) | Stage::Looking(_) => {}
            // A pack that was looked at stays. It has a button for another one.
            Stage::Ready(_) if back => {
                if !self.look_again() {
                    self.job(Job::Space);
                }
            }
            _ => self.pick(from),
        }
        self.spot = self.first_spot(f);
    }

    fn close_import(&mut self, f: &Facts) {
        self.stage = Stage::Idle;
        // An answer to an open question must not bring the import back.
        self.turn += 1;
        self.import = false;
        self.spot = Spot::Row;
        self.settle(f);
    }

    /// A pad cannot steer the system's own window.
    fn pick(&mut self, from: Input) {
        if from == Input::Pad {
            return self.list_folders();
        }
        self.job(Job::AskSystem { start: None });
        self.out.dialog = Some(Dialog {
            title: "PICK THE FOLDER".into(),
            text: "Your system's own window for picking a folder is open. Without it, pick the \
                   folder from a list here."
                .into(),
            buttons: vec![Action::Mods(Do::ListHere), Action::Mods(Do::Close)],
            focus: 1,
            back: Some(Action::Mods(Do::Close)),
            width: 580.0,
            ..Dialog::default()
        });
    }

    fn list_folders(&mut self) {
        self.stage = Stage::Folders;
        self.folders = FolderList::default();
        self.open_folder(None);
    }

    fn open_folder(&mut self, dir: Option<PathBuf>) {
        self.folders.go(dir.clone());
        self.job(Job::List(dir));
        self.spot = Spot::Table;
    }

    fn look_at(&mut self, dir: PathBuf) {
        self.stage = Stage::Looking(dir.clone());
        self.stale = false;
        self.job(Job::Look(dir));
        self.spot = Spot::Import;
    }

    /// Looks at the folder again when the profiles are not the ones that it was compared with.
    fn look_again(&mut self) -> bool {
        match &self.stage {
            Stage::Ready(p) if self.stale => {
                let dir = p.dir.clone();
                self.look_at(dir);
                true
            }
            _ => false,
        }
    }

    /// The next mod that the player has with other files and was not asked about, and the player's
    /// profile.
    fn open_question(&self) -> Option<(&PackMod, &str)> {
        self.open_questions().next()
    }

    fn open_questions(&self) -> impl Iterator<Item = (&PackMod, &str)> {
        let look = match &self.stage {
            Stage::Ready(p) => &p.look.mods[..],
            _ => &[],
        };
        look.iter().filter_map(|m| match &m.have {
            ModHave::Other(old) if self.answer(old).is_none() => Some((m, &**old)),
            _ => None,
        })
    }

    fn answer(&self, old: &str) -> Option<&Answer> {
        let mut all = self.answers.iter();
        all.find(|(n, _)| n == old).map(|(_, a)| a)
    }

    fn is_skipped(&self, m: &PackMod) -> bool {
        match &m.have {
            ModHave::Nothing => false,
            ModHave::Other(old) => self.answer(old).is_some_and(|a| a.newer == Newer::Skip),
            _ => true,
        }
    }

    /// The pack's saves for profiles that take the place of old ones: those keep their own.
    fn not_wanted(&self, p: &Pack) -> Amount {
        let mut out = Amount::default();
        for m in &p.look.mods {
            if let ModHave::Other(old) = &m.have
                && self.answer(old).is_some_and(|a| a.newer == Newer::Replace)
            {
                out += m.saves;
            }
        }
        out
    }

    /// The name of the profile that the import makes of it.
    fn name_of<'a>(&'a self, m: &'a PackMod) -> &'a str {
        match &m.have {
            ModHave::Other(old) => match self.answer(old) {
                Some(Answer {
                    newer: Newer::KeepBoth,
                    name: Some(n),
                }) => n,
                _ => old,
            },
            _ => &m.name,
        }
    }

    /// What will be shown for those profiles, in the order of the pack's mods.
    fn shown_after(&self, look: &PackLook, f: &Facts) -> Vec<String> {
        let mods = look.mods.iter().map(|m| {
            let name = self.name_of(m);
            let there = f.profiles.iter().find(|p| p.name == name);
            let title = match there {
                Some(p) => p.own_title.clone(),
                None => names::copied(m.title.as_deref(), &m.name, name),
            };
            (name, title)
        });
        let mods: Vec<_> = mods.collect();
        let others = f.profiles.iter();
        let others = others.filter(|p| !mods.iter().any(|(name, _)| *name == p.name));
        let others = others.map(|p| (p.name.as_str(), p.own_title.as_deref()));
        let all = mods.iter().map(|(name, title)| (*name, title.as_deref()));
        let mut shown = names::shown_in_list(&all.chain(others).collect::<Vec<_>>());
        shown.truncate(mods.len());
        shown
    }

    /// Asks it, or starts the import when nothing is left to ask.
    fn ask_next(&mut self, f: &Facts) {
        let Some((m, old)) = self.open_question() else {
            return self.copy();
        };
        let beside = shown_as(m, m.beside.as_deref().unwrap_or(old));
        let name = f.shown(old);
        let last = self.open_questions().count() == 1;
        // With SKIP here nothing is left to import.
        let only = matches!(&self.stage, Stage::Ready(p)
            if p.look.mods.iter().filter(|m| !self.is_skipped(m)).count() == 1);
        self.out.dialog = Some(Dialog {
            title: format!("{} HAS OTHER FILES", name.to_uppercase()),
            text: format!(
                "You have {name} already, and the files of this pack are not the same as yours."
            ),
            pairs: vec![
                (
                    "KEEP BOTH".into(),
                    format!("Makes \"{beside}\" next to yours. Nothing of yours changes."),
                ),
                (
                    "REPLACE".into(),
                    "Yours moves to Removed profiles for 30 days. Its plans and key binds go into \
                     the new one."
                        .into(),
                ),
                ("SKIP".into(), "Leaves this mod of the pack out.".into()),
                (
                    "CANCEL".into(),
                    "Leaves the import. Nothing is copied or changed.".into(),
                ),
            ],
            tail: if last && only {
                "KEEP BOTH or REPLACE starts the import.".into()
            } else if last {
                "The import starts after this answer.".into()
            } else {
                String::new()
            },
            buttons: [
                Do::Answer(Newer::Replace),
                Do::Answer(Newer::Skip),
                Do::Answer(Newer::KeepBoth),
                Do::CancelImport,
            ]
            .map(Action::Mods)
            .into(),
            focus: 2,
            back: Some(Action::Mods(Do::Answer(Newer::Skip))),
            width: 680.0,
            ..Dialog::default()
        });
    }

    fn copy(&mut self) {
        let Stage::Ready(p) = std::mem::take(&mut self.stage) else {
            return;
        };
        let skipped = p.look.mods.iter().filter(|m| self.is_skipped(m));
        let skipped: Vec<&str> = skipped.map(|m| m.name.as_str()).collect();
        let need = p.look.to_copy_without(&skipped).bytes;
        let need = need.saturating_sub(self.not_wanted(&p).bytes);
        let all = skipped.len() == p.look.mods.len();
        if let Some(free) = p.free.filter(|b| *b < need && !all) {
            self.note = Some(format!(
                "Nothing was imported: that needs {}, and {} are free. Skip more of the mods, or \
                 make room on the drive and pick the folder again.",
                size_text(need),
                size_text(free)
            ));
            self.stage = Stage::Ready(p);
            return;
        }
        if all {
            self.note = Some("Nothing was imported: every mod was skipped.".into());
            self.stage = Stage::Ready(p);
            return;
        }
        self.job(Job::Import {
            pack: p.dir.clone(),
            answers: self.answers.clone(),
        });
        self.stage = Stage::Copying(p, Copied::default());
        self.begun.clear();
        self.stopping = false;
        self.spot = Spot::Button(0);
    }

    /// `quits`: the player wants to leave the launcher.
    pub(crate) fn ask_stop(&mut self, quits: bool) {
        let stop = if quits { Do::StopAndQuit } else { Do::Stop };
        self.out.dialog = Some(Dialog {
            title: if quits {
                "STOP THE IMPORT AND QUIT?"
            } else {
                "STOP THE IMPORT?"
            }
            .into(),
            text: "Profiles that are finished stay. Import the folder again later to make the \
                   rest."
                .into(),
            buttons: vec![Action::Mods(stop), Action::Mods(Do::KeepGoing)],
            focus: 1,
            back: Some(Action::Mods(Do::KeepGoing)),
            width: 580.0,
            ..Dialog::default()
        });
    }

    // ---- What became of it

    /// `f` has the profiles as they are now.
    pub(crate) fn did(&mut self, turn: u64, did: Did, f: &Facts) {
        // Changes count always: they happened.
        let late = turn != self.turn;
        match did {
            Did::Renamed(Ok(name)) => {
                self.renamed = None;
                self.stale = true;
                self.done(Some(format!("The profile is called {name} now.")));
                self.select_quietly(&name, f);
            }
            Did::Renamed(Err(e)) => {
                self.renamed = None;
                self.failed(
                    "THE PROFILE WAS NOT RENAMED",
                    match e {
                        RenameError::NameTaken => "Another profile already uses that name.".into(),
                        RenameError::BadName(why) | RenameError::Io(why) => why,
                    },
                );
            }
            Did::Removed(Ok(left)) => {
                self.stale = true;
                let said = self.done(None);
                if !left.is_empty() {
                    self.out.dialog = Some(Dialog {
                        title: "SOME PLANS WERE NOT COPIED".into(),
                        text: format!(
                            "{said} {} not copied, because Vanilla has another plan of that name. \
                             The removed profile keeps what is listed here.",
                            match left.len() {
                                1 => "1 plan was".to_string(),
                                n => format!("{n} plans were"),
                            }
                        ),
                        lines: left,
                        buttons: vec![Action::Close],
                        width: 660.0,
                        ..Dialog::default()
                    });
                }
            }
            Did::Removed(Err(why)) => self.failed("THE PROFILE WAS NOT REMOVED", why),
            Did::Restored(Ok(name)) => {
                self.stale = true;
                let shown = f.shown(&name);
                self.done(Some(format!("{shown} is back, with its saves.")));
                self.select_quietly(&name, f);
            }
            Did::Restored(Err(why)) => self.failed("THE PROFILE WAS NOT RESTORED", why),
            Did::Deleted(Ok(())) => drop(self.done(None)),
            Did::Deleted(Err(why)) => self.failed("THE PROFILE WAS NOT DELETED", why),
            Did::HudSet(Ok(())) => drop(self.done(None)),
            Did::HudSet(Err(why)) => self.failed("NOT SAVED", why),
            Did::Imported(result) => {
                if let Stage::Copying(p, _) = std::mem::take(&mut self.stage) {
                    self.stage = match result {
                        Ok(r) => Stage::Done(p.dir, r.into()),
                        Err(e) => Stage::Stopped(p.dir, e.into()),
                    };
                    self.stopping = false;
                    self.out.close_dialog = Some(Action::Mods(Do::KeepGoing));
                    if self.quit_after {
                        self.out.effects.push(Effect::Quit);
                    }
                    if self.import {
                        self.spot = self.first_spot(f);
                    }
                }
            }
            _ if late => {}
            Did::Progress(c) => {
                if let Stage::Copying(_, now) = &mut self.stage {
                    if !c.layer.is_empty() && !self.begun.contains(&c.layer) {
                        self.begun.push(c.layer.clone());
                    }
                    *now = c;
                }
            }
            Did::Looked(result) => {
                if let Stage::Looking(dir) = std::mem::take(&mut self.stage) {
                    self.stage = match result {
                        Ok((look, free)) => Stage::Ready(Pack { dir, look, free }),
                        Err(why) => Stage::CannotLook(dir, why),
                    };
                    match self.spot {
                        Spot::Import if self.import => self.spot = self.first_spot(f),
                        // CANCEL has the focus. It must not turn into MAKE under the finger.
                        Spot::Button(_) if self.import => {
                            let mut all = self.buttons(f).into_iter();
                            let at = all.position(|b| b.0 == Do::Close);
                            self.spot = at.map_or(Spot::Import, Spot::Button);
                        }
                        _ => {}
                    }
                }
            }
            Did::Space(free) => {
                if let Stage::Ready(p) = &mut self.stage {
                    p.free = free;
                }
            }
            Did::Picked(Picked::Folder(dir)) => {
                self.out.close_dialog = Some(Action::Mods(Do::ListHere));
                self.look_at(dir);
            }
            Did::Picked(Picked::Cancelled) => {
                self.out.close_dialog = Some(Action::Mods(Do::ListHere));
                if matches!(self.stage, Stage::Idle) {
                    self.close_import(f);
                }
            }
            Did::Picked(Picked::NoWindow) => {
                self.out.close_dialog = Some(Action::Mods(Do::ListHere));
                self.list_folders();
            }
            Did::Listed(l) => self.folders.listed(l),
        }
        self.settle(f);
    }

    /// The facts with the names that are right after a change that went well. What is in the
    /// profiles is still the old one, or not known.
    pub(crate) fn after(&self, did: &Did, f: &Facts) -> Option<Facts> {
        // The mark of the last run is the window's to know.
        let mut f = Facts {
            trouble: None,
            ..f.clone()
        };
        let mut new: &[String] = &[];
        match (did, &self.changing) {
            (Did::Renamed(Ok(to)), Some(Job::Rename { from, .. })) => {
                f.profiles.iter_mut().for_each(|p| {
                    if p.name == *from {
                        p.name.clone_from(to);
                        p.own_title = Some(to.clone());
                        // It has the old name.
                        p.folder.clear();
                    }
                });
            }
            (Did::Removed(Ok(_)), Some(Job::Remove { name, .. })) => {
                f.profiles.retain(|p| p.name != *name);
            }
            (Did::Restored(Ok(name)), Some(Job::Restore(r))) => {
                f.removed.retain(|now| !is_same(now, r));
                new = std::slice::from_ref(name);
            }
            (Did::Deleted(Ok(())), Some(Job::DeleteNow(r))) => {
                f.removed.retain(|now| !is_same(now, r));
            }
            (Did::HudSet(Ok(())), Some(Job::OriginalHud { name, on })) => {
                let mut all = f.profiles.iter_mut();
                if let Some(p) = all.find(|p| p.name == *name) {
                    p.original_hud = *on;
                }
            }
            (Did::Imported(Ok(r)), _) => new = &r.profiles,
            (Did::Imported(Err(e)), _) => new = &e.made,
            _ => return None,
        }
        let title_of = |name: &str| match (did, &self.changing, &self.stage) {
            (Did::Restored(_), Some(Job::Restore(r)), _) => {
                names::copied(r.title.as_deref(), &r.name, name)
            }
            (Did::Imported(_), _, Stage::Copying(p, _)) => {
                let m = p.look.mods.iter().find(|m| self.name_of(m) == name)?;
                names::copied(m.title.as_deref(), &m.name, name)
            }
            _ => None,
        };
        for name in new {
            // Also one with that name before is another one now.
            f.profiles.retain(|p| p.name != *name);
            f.profiles.push(Profile {
                name: name.clone(),
                own_title: title_of(name),
                ..Profile::default()
            });
            f.unread = true;
        }
        f.profiles.sort_by(|a, b| {
            let key = |p: &Profile| (p.name != VANILLA, p.name.clone());
            key(a).cmp(&key(b))
        });
        Some(f)
    }

    /// The profile gets the selection, but the focus stays where the player went meanwhile.
    fn select_quietly(&mut self, name: &str, f: &Facts) {
        if self.import {
            return;
        }
        if let Some(i) = f.mods().iter().position(|p| p.name == name) {
            self.row = i;
            if self.spot == Spot::Table {
                self.spot = Spot::Row;
            }
        }
    }

    /// A change is done. Returns what the player reads of it.
    fn done(&mut self, say: Option<String>) -> String {
        let (_, said) = self.doing.take().unwrap_or_default();
        let said = say.unwrap_or(said);
        self.note = Some(said.clone());
        said
    }

    fn failed(&mut self, title: &str, why: String) {
        self.doing = None;
        self.out.dialog = Some(Dialog {
            title: title.into(),
            text: why,
            buttons: vec![Action::Close],
            width: 640.0,
            ..Dialog::default()
        });
    }

    // ---- What is shown

    pub(crate) fn focus(&self) -> (ui::Area, usize) {
        match self.spot {
            Spot::Row => (ui::Area::List, self.row),
            Spot::Import => (ui::Area::Add, 0),
            Spot::Table if self.import => {
                let i = self.folders.selected.saturating_sub(self.folders.first);
                (ui::Area::Table, i)
            }
            Spot::Table => (ui::Area::Table, self.removed),
            Spot::Switch(i) => (ui::Area::Switch, i),
            Spot::Button(i) => (ui::Area::Preview, i),
            Spot::Text => (ui::Area::Text, 0),
            Spot::Return => (ui::Area::Quit, 0),
        }
    }

    /// What the buttons do, as in [`crate::setup_flow::Flow::hints`].
    pub(crate) fn hints(&self, f: &Facts) -> Vec<(char, String)> {
        let hint = |k: char, t: &str| (k, t.to_string());
        let at_button = matches!(self.spot, Spot::Button(_));
        if self.import && self.is_copying() && at_button {
            return vec![hint('S', "Stop import (asks first)")];
        }
        let mut out = vec![match self.spot {
            Spot::Table if self.import => hint('A', "Open the folder"),
            Spot::Text => hint('A', "To the buttons"),
            Spot::Switch(_) => hint('A', "Turn on/off"),
            _ => hint('A', "Select"),
        }];
        if self.in_folders() {
            if self.buttons(f).iter().any(|b| b.0 == Do::UseHere && b.2) {
                out.push(hint('X', "Use this folder"));
            }
            out.push(hint('L', "Page"));
        } else {
            if self.profile(f).is_some() {
                out.push(hint('X', "Rename"));
            }
            let text = self.spot == Spot::Text;
            out.push(hint('+', if text { "Scroll" } else { "Move" }));
            out.push(hint('P', "Pages"));
        }
        let back = match self.spot {
            _ if self.import && self.is_copying() => "Stop import",
            _ if self.import => "Close the import",
            Spot::Button(_) | Spot::Switch(_) | Spot::Table | Spot::Text => "Back to list",
            _ => "Back",
        };
        out.push(hint('B', back));
        out
    }

    pub(crate) fn view(&self, f: &Facts, stacked: bool) -> ui::ModsView {
        let rows = f.mods().into_iter().map(|p| ui::Row {
            name: p.title().into(),
            parts: parts(p.title()),
            tag: if f.unread { "".into() } else { tag(p).into() },
            ..ui::Row::default()
        });
        let gone = f.removed.len();
        let mut detail = if self.import {
            self.import_sheet(f, stacked)
        } else if let Some(p) = self.profile(f).filter(|_| f.unread) {
            ui::SheetView {
                text: "Reading the profile...".into(),
                ..sheet("LAYERS AND SAVES", p.title())
            }
        } else if let Some(p) = self.profile(f) {
            profile_sheet(p, f, stacked)
        } else if self.on_removed(f) {
            self.removed_sheet(f, stacked)
        } else {
            ui::SheetView {
                text: "A mod profile is the game with a mod laid over it. Import a mod pack \
                       folder to make one for each mod in it. Your game folder is not changed."
                    .into(),
                ..sheet("LAYERS AND SAVES", "No mod profiles yet")
            }
        };
        let switches = self.switches(f).into_iter().map(|s| ui::SwitchRow {
            label: s.label.into(),
            // The one column has no help box for the rest of it.
            note: match s.why_not {
                Some(why) => why,
                None if stacked => s.about,
                None => s.short,
            }
            .into(),
            on: s.on,
            off: !s.works,
        });
        detail.switches = model(switches.collect());
        let buttons = self.buttons(f);
        detail.buttons = strings(buttons.iter().map(|b| b.1.as_str()));
        detail.off = model(buttons.iter().map(|b| !b.2).collect());
        ui::ModsView {
            rows: model(rows.collect()),
            selected: if self.import { -1 } else { self.row as i32 },
            removed: if gone == 0 {
                "".into()
            } else {
                format!("{gone}, kept 30 days").into()
            },
            importing: self.import,
            detail,
            help: self.help(f).into(),
            said: match self.under_way() {
                Some(what) => what.into(),
                None => {
                    let left = || self.blocked(f).or_else(|| self.unused(f, true));
                    let note = self.note.clone().or_else(left);
                    note.unwrap_or_default().into()
                }
            },
        }
    }

    /// Why the buttons are off. An import shows how far it is on its own page.
    fn under_way(&self) -> Option<&'static str> {
        self.waits_for().filter(|_| !self.is_copying())
    }

    /// Nothing on the page has the focus that needs the help text.
    fn on_the_list(&self) -> bool {
        !self.import && matches!(self.spot, Spot::Row | Spot::Import | Spot::Return)
    }

    /// The file that keeps an old removed profile from being deleted.
    fn blocked(&self, f: &Facts) -> Option<String> {
        let file = f.blocked.as_ref().filter(|_| self.on_the_list())?;
        Some(format!(
            "A profile removed over 30 days ago stays, because {} cannot be read. Repair or delete \
             that file.",
            file.strip_prefix(&f.data).unwrap_or(file).display()
        ))
    }

    /// The mod files that no profile uses, while the list has the focus. They may be the player's own,
    /// so nothing here deletes them.
    fn unused(&self, f: &Facts, short: bool) -> Option<String> {
        let (layers, bytes) = f.unused;
        (layers > 0 && self.on_the_list()).then(|| {
            let (place, ways) = if short {
                ("", "An import or Setup may use them.")
            } else {
                (
                    ", in your Open-R63 folder",
                    "Importing their pack or running Setup again may use them.",
                )
            };
            format!(
                "No profile uses {} of mod files, {}{place}. {ways}",
                count(layers, "layer"),
                size_text(bytes)
            )
        })
    }

    fn help(&self, f: &Facts) -> String {
        if let Some(what) = self.under_way() {
            return what.into();
        }
        if let Some(note) = &self.note {
            return note.clone();
        }
        if let Some(left) = self.blocked(f).or_else(|| self.unused(f, false)) {
            return left;
        }
        if self.import {
            return match &self.stage {
                Stage::Copying(..) => {
                    "The pack folder is only read. Stop asks first; finished profiles are kept."
                }
                Stage::Folders => {
                    "Open the folder that holds the pack's System and Mods folders, then Use this \
                     folder. It is only read."
                }
                Stage::Ready(p) if !p.look.others().is_empty() => {
                    "Mods you already have are skipped. For each one with other files you choose \
                     next what happens to yours."
                }
                Stage::Ready(_) => {
                    "Mods you already have are skipped. The pack folder is only read."
                }
                _ => "The pack folder is only read.",
            }
            .into();
        }
        if let Spot::Switch(i) = self.spot
            && let Some(s) = self.switches(f).get(i)
        {
            return s.about.into();
        }
        if let Some((_, name)) = self.gone(f) {
            return format!(
                "Restore puts {name} back in Mods and on Home, with its saves. Delete now asks first."
            );
        }
        let mut out = "Remove asks first and keeps the profile in Removed profiles for 30 days. \
                       Your Steam folder and pack folders are never changed."
            .to_string();
        if self.profile(f).is_some_and(|p| p.from == Source::Game) {
            out += " When Setup refreshes a profile, files that the mod no longer has stay in it.";
        }
        out
    }

    fn removed_sheet(&self, f: &Facts, stacked: bool) -> ui::SheetView {
        let shown = profiles::shown_removed(&f.removed);
        let rows = f.removed.iter().zip(&shown).map(|(r, name)| {
            let until = r.when + Duration::from_secs(30 * 24 * 60 * 60);
            let mut row = row(
                "",
                name,
                &[
                    &local_date(r.when),
                    &local_date(until),
                    &short_size(r.bytes),
                ],
            );
            row.strong = true;
            row
        });
        let mut more = Vec::new();
        if let Some((r, _)) = self.gone(f) {
            more.push(("ITS SAVES", saves_removed(&r.saves)));
            let days = count(r.days_left as usize, "more day");
            more.push((
                "USES",
                format!("{} in your Open-R63 folder for {days}", size_text(r.bytes)),
            ));
        }
        ui::SheetView {
            text: "A removed profile stays here for 30 days, then it is deleted. Restore puts it \
                   back as it was, with its layers and saves."
                .into(),
            first_column: "PROFILE".into(),
            columns: model(vec![
                ui::Column {
                    left: true,
                    ..column("REMOVED", if stacked { 0.0 } else { 220.0 })
                },
                ui::Column {
                    left: true,
                    ..column("KEPT UNTIL", 110.0)
                },
                column("SIZE", 80.0),
            ]),
            rows: model(rows.collect()),
            row_height: 40.0,
            selectable: true,
            selected: self.removed as i32,
            pairs: pairs(more),
            ..sheet("REMOVED PROFILES", "Removed profiles")
        }
    }

    fn import_sheet(&self, f: &Facts, stacked: bool) -> ui::SheetView {
        const PANEL: &str = "IMPORT A PACK FOLDER";
        let with = |dir: &Path, heading: &str| ui::SheetView {
            heading_size: 28.0,
            path_key: "FOLDER".into(),
            path: shown_path(dir).into(),
            ..sheet(PANEL, heading)
        };
        let all = |names: &[String]| {
            let shown: Vec<String> = names.iter().map(|n| f.shown(n)).collect();
            listed(&shown)
        };
        match &self.stage {
            Stage::Idle => ui::SheetView {
                text: "Pick the folder of a mod pack. Each mod in it becomes a mod profile.".into(),
                ..sheet(PANEL, "Import a pack folder")
            },
            Stage::Folders => {
                let mut v = with(Path::new(""), "Pick the pack folder");
                v.path = self
                    .folders
                    .dir()
                    .map_or("Your drives".into(), |d| shown_path(d).into());
                if let Some(why) = self.folders.error() {
                    v.text = why.into();
                }
                if self.folders.loading {
                    v.foot = "Reading the folder...".into();
                }
                let names = self.folders.shown();
                let rows = names.map(|n| row("", if n == ".." { "Up one folder" } else { n }, &[]));
                v.rows = model(rows.collect());
                v.row_height = 32.0;
                v.selectable = true;
                v.selected = self.folders.selected as i32 - self.folders.first as i32;
                let n = self.folders.len();
                if n > SHOWN && !self.folders.loading {
                    let first = self.folders.first;
                    v.foot = format!("{} to {} of {n}", first + 1, (first + SHOWN).min(n)).into();
                }
                v
            }
            Stage::Looking(dir) => ui::SheetView {
                text: "Comparing the pack with the game and with your profiles...".into(),
                ..with(dir, "Looking at the folder")
            },
            Stage::CannotLook(dir, why) => ui::SheetView {
                text: why.into(),
                tag: "NOT IMPORTED".into(),
                tag_amber: true,
                ..with(dir, "This folder cannot be imported")
            },
            Stage::Ready(p) => {
                let make = to_make(&p.look).count();
                let new = p.look.mods.iter().filter(|m| m.have == ModHave::Nothing);
                let heading = match (make, new.count()) {
                    (0, _) if p.look.mods.is_empty() => "No mods in this folder".into(),
                    (0, _) => "You have every mod of this pack".into(),
                    (_, 0) => format!("{} with other files", count(make, "mod")),
                    (_, new) => format!("{} in this pack", count(new, "new mod")),
                };
                let mut v = with(&p.dir, &heading);
                let free = p.free.map_or(String::new(), |b| {
                    format!(" Free on that drive: {}.", size_text(b))
                });
                // The pack's file comes with its saves; a profile that is replaced keeps its own.
                if to_make(&p.look).any(|m| m.saves.files > 0) {
                    v.text = PACK_KEYS.into();
                }
                if make > 0 {
                    let up_to = if p.look.others().is_empty() {
                        ""
                    } else {
                        "up to "
                    };
                    v.foot = format!(
                        "Copies {up_to}{} into your Open-R63 folder.{free}",
                        size_text(p.look.to_copy.bytes)
                    )
                    .into();
                    if let Some(free) = p.free.filter(|b| *b < p.look.to_copy.bytes) {
                        let what = if free < p.least().bytes {
                            ""
                        } else {
                            " for all of it"
                        };
                        v.foot = format!("{} That is not enough{what}.", v.foot).into();
                        v.foot_amber = true;
                    }
                }
                self.pack_table(&mut v, p, f, stacked, |m| match &m.have {
                    ModHave::Nothing => ("new".into(), ui::Mark::None, false),
                    ModHave::Same(n) if *n == m.name => {
                        ("you have it".into(), ui::Mark::None, true)
                    }
                    ModHave::Same(n) => {
                        (format!("you have it: {}", f.shown(n)), ui::Mark::None, true)
                    }
                    ModHave::Other(_) => ("other files in this pack".into(), ui::Mark::Warn, false),
                    ModHave::Unreadable => ("yours can't be read".into(), ui::Mark::Warn, true),
                });
                v
            }
            Stage::Copying(p, c) => {
                let skipped = |m: &PackMod| self.is_skipped(m);
                let n = p.look.mods.iter().filter(|m| !skipped(m)).count();
                let mut v = with(&p.dir, &format!("Importing {}", count(n, "mod")));
                v.bar = percent(c.bytes_done, c.bytes) as f32 / 100.0;
                v.status = if self.stopping {
                    "Stopping...".into()
                } else if c.bytes == 0 {
                    "Comparing the pack with the game and with your profiles...".into()
                } else {
                    format!(
                        "Copying {}: {} of {}{}, then a check",
                        // By the mod's own name; a layer that several share has none.
                        p.look
                            .mods
                            .iter()
                            .position(|m| has(m, &c.layer))
                            .map_or_else(
                                || layer_title(&c.layer),
                                |i| self.shown_after(&p.look, f).swap_remove(i)
                            ),
                        size_text(c.bytes_done),
                        size_text(c.bytes),
                        time_left(c)
                    )
                    .into()
                };
                // A layer beside the player's own has a name such as `zombies (pack)`.
                self.pack_table(&mut v, p, f, stacked, |m| {
                    if skipped(m) {
                        ("skipped".into(), ui::Mark::None, true)
                    } else if has(m, &c.layer) {
                        ("copying".into(), ui::Mark::None, false)
                    } else if m.there || self.begun.iter().any(|l| has(m, l)) {
                        (String::new(), ui::Mark::Tick, false)
                    } else {
                        ("-".into(), ui::Mark::None, true)
                    }
                });
                v
            }
            Stage::Done(dir, r) => {
                let made = r.profiles.len();
                let heading = match made {
                    0 => "Nothing was imported".to_string(),
                    n => format!("{} made", count(n, "mod profile")),
                };
                let mut more = Vec::new();
                if made > 0 {
                    more.push(("NEW", all(&r.profiles)));
                    more.push((
                        "COPIED",
                        format!("{}, and checked", size_text(r.bytes_copied)),
                    ));
                }
                if !r.kept_profiles.is_empty() {
                    more.push(("AS THEY WERE", all(&r.kept_profiles)));
                }
                if !r.not_made.is_empty() {
                    let lines = r
                        .not_made
                        .iter()
                        .map(|n| format!("{}: {}", f.shown_or(&n.name, n.title.as_deref()), n.why));
                    more.push(("NOT MADE", lines.collect::<Vec<_>>().join("\n")));
                }
                if !r.renamed.is_empty() {
                    let lines: Vec<String> = r.renamed.iter().map(ToString::to_string).collect();
                    more.push(("OTHER NAME", lines.join("\n")));
                }
                if !r.left_out.is_empty() {
                    let lines = r.left_out.iter().map(|(name, links)| {
                        let more = match links.len().saturating_sub(5) {
                            0 => String::new(),
                            n => format!(" and {n} more"),
                        };
                        let named = &links[..links.len().min(5)];
                        format!(
                            "{}: links are not copied: {}{more}. The old profile, in Removed profiles for \
                             30 days, has them.",
                            f.shown(name),
                            named.join(", ")
                        )
                    });
                    more.push(("LEFT OUT", lines.collect::<Vec<_>>().join("\n")));
                }
                ui::SheetView {
                    pairs: pairs(more),
                    ..with(dir, &heading)
                }
            }
            Stage::Stopped(dir, e) => {
                let heading = if e.stopped {
                    "The import was stopped"
                } else if e.full {
                    "The drive is full"
                } else {
                    "The import did not finish"
                };
                let mut more = Vec::new();
                more.push((
                    "FINISHED",
                    match &e.made[..] {
                        _ if e.lost => {
                            "Not known. The list of mod profiles shows what is there now.".into()
                        }
                        [] => "No profile. Nothing half made was left behind.".into(),
                        made => format!("{}. The rest was not made.", all(made)),
                    },
                ));
                if let Some(l) = e.layer.as_ref().filter(|_| !e.stopped) {
                    more.push(("STOPPED AT", layer_title(l)));
                }
                ui::SheetView {
                    text: if e.stopped {
                        "Look at the folder again to go on with the rest.".into()
                    } else {
                        e.text.as_str().into()
                    },
                    pairs: pairs(more),
                    ..with(dir, heading)
                }
            }
        }
    }

    /// The mods of the pack, and what is said of each: the word, its mark, and whether it steps
    /// back.
    fn pack_table(
        &self,
        v: &mut ui::SheetView,
        p: &Pack,
        f: &Facts,
        stacked: bool,
        say: impl Fn(&PackMod) -> (String, ui::Mark, bool),
    ) {
        let names = if self.is_copying() {
            self.shown_after(&p.look, f)
        } else {
            p.look.shown()
        };
        let rows = p.look.mods.iter().zip(names).map(|(m, name)| {
            let (word, mark, quiet) = say(m);
            let files = m.amount.files.to_string();
            ui::SheetRow {
                mark,
                quiet,
                ..row("", &name, &[&files, &short_size(m.amount.bytes), &word])
            }
        });
        let copying = self.is_copying();
        v.rows = model(rows.collect());
        v.row_height = 27.0;
        v.first_column = "MOD".into();
        v.columns = model(vec![
            column("FILES", if stacked { 0.0 } else { 80.0 }),
            column("SIZE", if stacked && !copying { 0.0 } else { 90.0 }),
            column(
                if copying { "COPY" } else { "YOU HAVE" },
                match (stacked, copying) {
                    (true, true) => 80.0,
                    (true, false) => 190.0,
                    _ => 250.0,
                },
            ),
        ]);
    }
}

/// Said before new profiles are made.
pub(crate) const PACK_KEYS: &str = "New profiles use the pack's key binds and mod settings, so some keys may \
                         not be the ones you know. HUD, mouse, sound and name stay your own.";

/// What is shown for a profile of the mod that gets this name.
fn shown_as(m: &PackMod, name: &str) -> String {
    let title = names::copied(m.title.as_deref(), &m.name, name);
    names::shown(name, title.as_deref())
}

/// The mods of which a profile can be made.
fn to_make(look: &PackLook) -> impl Iterator<Item = &PackMod> {
    let mods = look.mods.iter();
    mods.filter(|m| matches!(m.have, ModHave::Nothing | ModHave::Other(_)))
}

/// Why the profile has the only copy of its mod files, when it has.
fn only_copy(p: &Profile, f: &Facts) -> Option<&'static str> {
    let why = match p.from {
        Source::Game if f.vanilla_ready => "Your Steam folder no longer has them.",
        Source::Game => "Steam's Verify takes them out of your Steam folder.",
        Source::Pack => "The folder they came from is not there any more.",
        Source::Unknown => "It is not known where they came from.",
    };
    p.only_copy.then_some(why)
}

/// The same removal: its days left and its size can be other ones by now.
fn is_same(a: &Removed, b: &Removed) -> bool {
    (&a.name, a.when) == (&b.name, b.when)
}

fn saves_removed(s: &Saves) -> String {
    let all = saves_of(s.plans, s.campaigns, s.key_binds, s.other > 0);
    all.unwrap_or_else(|| "None".into())
}

fn ask_remove(p: &Profile, f: &Facts) -> Dialog {
    // Only its own layers go; one that another profile uses stays.
    let own: Vec<_> = p.layers.iter().filter(|l| !l.shared).collect();
    let bytes = own.iter().map(|l| l.bytes).sum::<u64>() + p.saves.bytes;
    let moves = match own.len() {
        0 => "its saves".into(),
        n => count(n, "layer"),
    };
    let stays = match p.layers.len() - own.len() {
        0 => String::new(),
        1 => " 1 layer stays: another profile uses it.".into(),
        n => format!(" {n} layers stay: other profiles use them."),
    };
    let its = plans(p.plans);
    Dialog {
        title: format!("REMOVE {}?", p.title().to_uppercase()),
        text: format!(
            "It moves to Removed profiles in Mods: {moves}, {}.{stays} You can restore it there for \
             30 days; then it is deleted.",
            size_text(bytes)
        ),
        note: only_copy(p, f).map_or(String::new(), |why| {
            format!("This is the only copy of these mod files. {why}")
        }),
        check: (p.plans > 0).then(|| {
            let them = if p.plans == 1 { "it" } else { "them" };
            (format!("Keep its {its}: copy {them} into Vanilla"), true)
        }),
        tail: "Your Steam folder and pack folders are not changed.".into(),
        buttons: vec![Action::Mods(Do::Remove), Action::Cancel],
        focus: 1,
        width: 660.0,
        ..Dialog::default()
    }
}

fn profile_sheet(p: &Profile, f: &Facts, stacked: bool) -> ui::SheetView {
    let from = |from: Source| match from {
        Source::Game => "Steam folder",
        Source::Pack => "Pack folder",
        Source::Unknown => "Not known",
    };
    let cells = |files: usize, bytes: u64, from: &str| {
        [from.to_string(), files.to_string(), short_size(bytes)]
    };
    let mut rows: Vec<(String, [String; 3])> = p
        .layers
        .iter()
        .map(|l| (l.title.clone(), cells(l.files, l.bytes, from(l.from))))
        .collect();
    rows.push((
        "Your saves and key binds".into(),
        cells(p.saves.files, p.saves.bytes, "Yours"),
    ));
    let rows = rows.iter().enumerate().map(|(i, (name, cells))| {
        row(
            &(i + 1).to_string(),
            name,
            &[&cells[0], &cells[1], &cells[2]],
        )
    });
    let mut more = vec![(
        "SAVES",
        saves_of(p.plans, p.campaigns, p.key_binds, false).unwrap_or("No saves yet".into()),
    )];
    if let Some(on) = p.made_on {
        let place = match p.from {
            Source::Game => "from your Steam folder",
            _ => "from a pack folder",
        };
        more.push(("MADE", format!("{}, {place}", local_date(on))));
    }
    if let Some(why) = only_copy(p, f) {
        more.push(("ONLY COPY", format!("Yes. {why}")));
    }
    let on = settings::parse(f.settings.as_deref().unwrap_or_default())
        .0
        .squad_orders;
    let own = on && f.own_build && !p.layers.is_empty();
    ui::SheetView {
        text: format!(
            "{}A mod profile is the game plus layers of mod files, laid over it in this order. The \
             top layer wins where two layers have the same file.",
            p.author().map_or(String::new(), |a| format!("{a}\n"))
        )
        .into(),
        lead: "#".into(),
        first_column: "LAYER".into(),
        columns: model(vec![
            ui::Column {
                left: true,
                ..column("FROM", if stacked { 0.0 } else { 120.0 })
            },
            column("FILES", if stacked { 54.0 } else { 60.0 }),
            column("SIZE", if stacked { 74.0 } else { 96.0 }),
        ]),
        rows: model(rows.collect()),
        foot: if own {
            "Your own build of the squad orders is in use.".into()
        } else {
            "".into()
        },
        pairs: pairs(more),
        ..sheet("LAYERS AND SAVES", p.title())
    }
}

/// Whether a layer of the import is one of this mod's: it may have been given another name.
fn has(m: &PackMod, layer: &str) -> bool {
    let mut own = m.layers.iter();
    own.any(|l| l == layer || layer.starts_with(&format!("{l} (")))
}
