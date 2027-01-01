//! The News page: the newest release, the check for it, the update to it and the way back to the version
//! before. No window and no requests here.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::devenv::{local_date, local_time};
use rs3_launch::setup::releases::{LastCheck, Look, REPO, Release, parse_tag, running_from};
use rs3_launch::setup::size_text;
use rs3_launch::update::previous::Previous;
use rs3_launch::update::{self, Failure, Step};

use crate::facts::{Facts, NewRelease};
use crate::page::{Lie, Out, pairs, round, sheet};
use crate::state::{Act, Effect, model, strings};
use crate::ui;

/// The program's own number.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const OUR_BUILD: &str = concat!("Open-R63 ", env!("CARGO_PKG_VERSION"));

/// More of the notes is not shown: the page of the release has the rest.
const NOTES: usize = 8000;

/// What a button of this page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Update,
    /// Put the version that is kept in the place of this one.
    GoBack,
    StopUpdate,
    OpenRelease,
    OpenReleases,
    TryAgain,
    TurnOn,
    TurnOff,
}

/// The check of this session.
#[derive(Debug, Default)]
enum Check {
    #[default]
    NotYet,
    Running,
    Answer(Box<Look>),
    Failed(String),
}

/// What is known of the update to the newer release. While the player goes back, or when that failed, it is about that.
#[derive(Debug, Default)]
enum Update {
    /// It was not looked yet whether the launcher can do it.
    #[default]
    NotLooked,
    Can,
    /// Why the launcher cannot do it.
    Cannot(String),
    Runs {
        step: Step,
        stopping: bool,
    },
    Failed(Failure),
}

const NO_LIST: &str = "This release has no signed list, which the launcher needs to check it.";

/// Whether a version is higher than this one.
fn is_newer(version: &str) -> bool {
    parse_tag(version) > parse_tag(VERSION)
}

/// What an update did before this start, for the player. When this version is the lower one, the player
/// went back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    /// This version was put in the place of this other one.
    Updated { from: String },
    /// The update to this version was undone.
    Undone { to: String },
    /// Files are missing or mixed: which.
    NotBack(String),
    /// Nobody can tell whether files are missing or mixed: why, and what the player can do.
    ByHand(String),
}

impl Before {
    /// For Home: the news, and what to do.
    pub(crate) fn in_words(&self) -> (String, String) {
        match self {
            Self::Updated { from } if is_newer(from) => (
                format!("Open-R63 is back at {VERSION}."),
                format!("You had {from}. The way to it is under News."),
            ),
            Self::Undone { to } if !is_newer(to) => (
                format!("Going back to {to} did not work."),
                format!("It was cut short, or its window did not open. {VERSION} is here again."),
            ),
            Self::Updated { from } => (
                format!("Open-R63 is updated to {VERSION}."),
                format!("You had {from}. See what changed under News."),
            ),
            Self::Undone { to } => (
                format!("The update to {to} was undone."),
                format!(
                    "It was cut short, or its window did not open. {VERSION} is back and works."
                ),
            ),
            Self::NotBack(why) => (
                "An update stopped halfway, and Open-R63 is not whole.".into(),
                format!(
                    "PLAY is off until it is. Start the launcher again; News says what else helps. {why}"
                ),
            ),
            Self::ByHand(_) => (
                "The launcher cannot finish an update by itself.".into(),
                "News says why, and what to do.".into(),
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// A button of the main panel, or after those the one beside it.
    Button(usize),
    Return,
}

pub struct News {
    check: Check,
    update: Update,
    pub(crate) before: Option<Before>,
    /// The version that is kept, and the one that the player left.
    previous: Previous,
    /// Set while the player goes back, and when that failed: the version.
    back: Option<String>,
    /// The version that the launcher was last updated to, or tried to.
    wanted: String,
    /// What an update has to wait for, when an input comes.
    pub(crate) busy: Option<&'static str>,
    last: LastCheck,
    spot: Spot,
    /// The page was just opened: it stands at its beginning, also when its button is far below.
    still: bool,
    pub(crate) out: Out,
}

impl Default for News {
    fn default() -> Self {
        Self {
            check: Check::default(),
            update: Update::default(),
            before: None,
            previous: Previous::default(),
            back: None,
            wanted: String::new(),
            busy: None,
            last: LastCheck::default(),
            spot: Spot::Button(0),
            still: true,
            out: Out::default(),
        }
    }
}

impl News {
    /// Looks for a newer release, when the player wants that and it was not done yet.
    pub(crate) fn check_once(&mut self, f: &Facts) {
        if f.set_up && f.update_check && matches!(self.check, Check::NotYet) {
            self.ask();
        }
    }

    fn ask(&mut self) {
        if !matches!(self.check, Check::Running) {
            self.check = Check::Running;
            self.out.effects.push(Effect::CheckReleases);
        }
    }

    pub(crate) fn opened(&mut self, f: &Facts) {
        self.spot = Spot::Button(0);
        self.still = true;
        self.forget_back();
        self.check_once(f);
        self.look();
    }

    /// Looks whether the launcher can update itself: a game may run now, or not any more.
    fn look(&mut self) {
        let newer = matches!(&self.check, Check::Answer(l) if l.newer.is_some());
        if newer && !matches!(self.update, Update::Runs { .. } | Update::Failed(_)) {
            self.out.effects.push(Effect::LookAtUpdate);
        }
    }

    /// Whether the launcher can update itself, or why not.
    pub(crate) fn looked(&mut self, can: Result<(), String>, f: &Facts) {
        if matches!(self.update, Update::Runs { .. } | Update::Failed(_)) {
            return;
        }
        let listed =
            matches!(&self.check, Check::Answer(l) if l.newer.as_ref().is_some_and(|r| r.has_list));
        let can = if listed {
            can
        } else {
            can.and(Err(NO_LIST.into()))
        };
        let was = self.buttons(f).get(self.button()).copied();
        self.update = match can {
            Ok(()) => Update::Can,
            Err(why) => Update::Cannot(why),
        };
        // The brackets stay on their button, but for the first one of a page that was just opened.
        if !self.still
            && let Some(at) = self.buttons(f).iter().position(|b| Some(*b) == was)
        {
            self.set_button(at);
        }
        self.keep_spot(f);
    }

    /// What is known of other versions in the launcher's folder.
    pub(crate) fn set_previous(&mut self, previous: Previous, f: &Facts) {
        let was = self.buttons(f).get(self.button()).copied();
        self.previous = previous;
        if let Some(at) = self.buttons(f).iter().position(|b| Some(*b) == was) {
            self.set_button(at);
        }
        self.keep_spot(f);
    }

    /// Whether the player went back from this release, or from one after it.
    fn is_left(&self, r: &Release) -> bool {
        let left = self.previous.left.as_deref().and_then(parse_tag);
        left.is_some() && parse_tag(&r.tag) <= left
    }

    pub(crate) fn goes_back(&self) -> bool {
        self.back.is_some()
    }

    /// The version to go back to, while the button for it is not in the main panel.
    fn kept(&self) -> Option<&str> {
        match self.update {
            Update::Runs { .. } | Update::Failed(Failure::NotBack(_)) => None,
            Update::Failed(_) if self.back.is_some() => None,
            _ => self.previous.kept.as_deref(),
        }
    }

    /// Files are missing or mixed. Nothing else is said until that is repaired.
    fn is_broken(&self) -> bool {
        matches!(self.update, Update::Failed(Failure::NotBack(_)))
            || matches!(self.before, Some(Before::NotBack(_) | Before::ByHand(_)))
    }

    /// Files are missing or mixed: what Home says of that. No game may start with them.
    pub(crate) fn not_back(&self) -> Option<(String, String)> {
        match (&self.update, &self.before) {
            (Update::Failed(Failure::NotBack(why)), _) | (_, Some(Before::NotBack(why))) => {
                Some(Before::NotBack(why.clone()).in_words())
            }
            _ => None,
        }
    }

    /// Going back failed, and this version is whole.
    fn back_failed(&self) -> bool {
        self.back.is_some() && matches!(self.update, Update::Failed(Failure::Kept(_)))
    }

    /// The player has read why going back failed.
    fn forget_back(&mut self) {
        if self.back_failed() {
            self.back = None;
            self.update = Update::NotLooked;
        }
    }

    fn button(&self) -> usize {
        match self.spot {
            Spot::Button(i) => i,
            Spot::Return => 0,
        }
    }

    fn set_button(&mut self, i: usize) {
        if let Spot::Button(at) = &mut self.spot {
            *at = i;
        }
    }

    pub(crate) fn update_step(&mut self, now: Step) {
        // An earlier step that the window hears of late.
        if self.must_stay() && !matches!(now, Step::Swap | Step::Restart) {
            return;
        }
        if let Update::Runs { step, stopping } = &mut self.update {
            *step = now;
            // A Cancel that came too late.
            *stopping &= !matches!(now, Step::Swap | Step::Restart);
        }
    }

    /// It was too late for a stop, and the page may not know yet that the files are being swapped.
    pub(crate) fn swaps(&mut self) {
        if !self.must_stay() {
            self.update_step(Step::Swap);
        }
    }

    pub(crate) fn update_failed(&mut self, why: Failure) {
        self.update = match why {
            // What was known of the update before may be old.
            Failure::Stopped if self.back.take().is_some() => Update::NotLooked,
            Failure::Stopped => Update::Can,
            why => Update::Failed(why),
        };
        self.set_button(0);
        if matches!(self.update, Update::NotLooked) {
            self.still = true;
            self.look();
        }
    }

    /// What a game and other work with files has to wait for.
    pub(crate) fn waits(&self) -> Option<&'static str> {
        self.is_updating().then_some("Updating Open-R63...")
    }

    pub(crate) fn is_updating(&self) -> bool {
        matches!(self.update, Update::Runs { .. })
    }

    /// The files are being swapped, or the new launcher starts: the window has to stay.
    pub(crate) fn must_stay(&self) -> bool {
        matches!(
            self.update,
            Update::Runs {
                step: Step::Swap | Step::Restart,
                ..
            }
        )
    }

    /// Whether the launcher can install the newer release.
    pub(crate) fn can_update(&self) -> bool {
        matches!(self.update, Update::Can)
    }

    /// What was known from earlier sessions.
    pub(crate) fn set_last(&mut self, last: LastCheck) {
        self.last = last;
    }

    pub(crate) fn checked(&mut self, result: Result<Look, String>, last: LastCheck, f: &Facts) {
        self.check = match result {
            Ok(look) => Check::Answer(Box::new(look)),
            Err(why) => Check::Failed(why),
        };
        self.last = last;
        // What was said of the release before is not said of this one.
        if matches!(self.update, Update::Cannot(_) | Update::Can) {
            self.update = Update::NotLooked;
        }
        self.keep_spot(f);
    }

    /// The release for Home's note: not one that the player went back from.
    pub(crate) fn newer(&self) -> Option<NewRelease> {
        match &self.check {
            Check::Answer(l) => {
                let newer = l.newer.as_ref().filter(|r| !self.is_left(r));
                newer.map(|r| NewRelease {
                    version: number(r).into(),
                    date: day(&r.published),
                })
            }
            _ => None,
        }
    }

    /// The check was turned on or off, and that is saved.
    pub(crate) fn turned(&mut self, f: &Facts) {
        if f.update_check && !matches!(self.check, Check::Answer(_)) {
            self.ask();
        }
        self.keep_spot(f);
    }

    fn keep_spot(&mut self, f: &Facts) {
        if let Spot::Button(i) = self.spot {
            let last = self.buttons(f).len() - 1;
            self.spot = Spot::Button(i.min(last));
        }
    }

    /// The release that the page is about.
    fn release(&self, f: &Facts) -> Option<&Release> {
        match &self.check {
            Check::Answer(l) if f.update_check => l.newer.as_ref().or(l.own.as_ref()),
            _ => None,
        }
    }

    /// The buttons of the main panel, then those beside it.
    fn buttons(&self, f: &Facts) -> Vec<Do> {
        let mut out = self.main_buttons(f);
        out.extend(self.side_buttons(f));
        out
    }

    fn main_buttons(&self, f: &Facts) -> Vec<Do> {
        let newer = match &self.check {
            Check::Answer(l) => l.newer.as_ref(),
            _ => None,
        };
        if self.is_updating() {
            vec![Do::StopUpdate]
        } else if self.is_broken() {
            vec![Do::OpenReleases]
        } else if self.back_failed() {
            vec![Do::GoBack, Do::OpenReleases]
        } else if newer.is_some() && matches!(self.update, Update::Failed(_)) {
            // The player asked for it, so it stays the first choice.
            let known = self.release(f).is_some();
            vec![
                Do::Update,
                if known {
                    Do::OpenRelease
                } else {
                    Do::OpenReleases
                },
            ]
        } else if !f.update_check {
            vec![Do::TurnOn, Do::OpenReleases]
        } else if let Some(r) = newer
            && matches!(self.update, Update::Can)
        {
            // The player went back from it, so it is not the first choice.
            if self.is_left(r) {
                vec![Do::OpenRelease, Do::Update]
            } else {
                vec![Do::Update, Do::OpenRelease]
            }
        } else if self.release(f).is_some() {
            vec![Do::OpenRelease]
        } else if matches!(self.check, Check::Failed(_)) {
            vec![Do::TryAgain, Do::OpenReleases]
        } else {
            vec![Do::OpenReleases]
        }
    }

    fn side_buttons(&self, f: &Facts) -> Vec<Do> {
        let mut out = Vec::new();
        if self.kept().is_some() && !self.is_broken() {
            out.push(Do::GoBack);
        }
        if f.update_check && !self.is_updating() {
            out.push(Do::TurnOff);
        }
        out
    }

    pub(crate) fn act(&mut self, act: Act, f: &Facts, lie: Lie, stacked: bool) {
        let all = self.buttons(f);
        let n = all.len();
        // How many are in the main panel.
        let main = self.main_buttons(f).len();
        let was_still = std::mem::replace(&mut self.still, false);
        let read = |down: bool| match stacked {
            true if down && was_still => lie.read_past(true),
            _ => lie.read(down),
        };
        match (act, self.spot) {
            (Act::Back, _) | (Act::Activate, Spot::Return) => self.out.leave = true,
            (Act::Activate, Spot::Button(i)) => self.run(all[i.min(n - 1)], f),
            // The buttons beside the main panel stand one under the other.
            (Act::Right, Spot::Button(i)) if i + 1 < n && (stacked || i < main) => {
                self.spot = Spot::Button(i + 1);
            }
            (Act::Left, Spot::Button(i)) if i >= main && !stacked => {
                self.spot = Spot::Button(main - 1);
            }
            (Act::Left, Spot::Button(i)) if i > 0 => self.spot = Spot::Button(i - 1),
            (Act::Up | Act::Down, Spot::Button(i)) => {
                let down = act == Act::Down;
                let to = match (down, stacked) {
                    (true, _) if i + 1 < n && (stacked || i >= main) => Spot::Button(i + 1),
                    (true, _) => Spot::Return,
                    (false, _) if i > 0 && (stacked || i > main) => Spot::Button(i - 1),
                    (false, _) => self.spot,
                };
                // The notes scroll first. They are the main panel's.
                let reads = i < main || stacked;
                match read(down).filter(|_| reads) {
                    Some(e) => {
                        self.still = was_still && stacked;
                        self.out.effects.push(e);
                    }
                    None => self.spot = to,
                }
            }
            (Act::Up | Act::Right, Spot::Return) => {
                self.spot = Spot::Button(if stacked { n - 1 } else { 0 });
            }
            (Act::NextArea | Act::PrevArea, _) => {
                let mut areas = vec![Spot::Button(0)];
                if main < n {
                    areas.push(Spot::Button(main));
                }
                areas.push(Spot::Return);
                let here = match self.spot {
                    Spot::Button(i) if i < main => Spot::Button(0),
                    Spot::Button(_) => Spot::Button(main),
                    s => s,
                };
                let at = areas.iter().position(|a| *a == here).unwrap_or(0);
                self.spot = areas[round(at, areas.len(), act == Act::NextArea)];
            }
            (Act::Refresh, _) if self.may_refresh(f) => {
                // The player may have done something about it.
                if matches!(self.update, Update::Failed(Failure::Kept(_))) {
                    self.update = Update::NotLooked;
                    self.back = None;
                    self.keep_spot(f);
                }
                self.ask();
            }
            _ => {}
        }
    }

    pub(crate) fn click(&mut self, area: ui::Area, i: usize, f: &Facts) {
        match area {
            ui::Area::Preview => {
                if let Some(d) = self.buttons(f).get(i) {
                    self.spot = Spot::Button(i);
                    self.run(*d, f);
                }
            }
            ui::Area::Quit => self.out.leave = true,
            _ => {}
        }
    }

    fn may_refresh(&self, f: &Facts) -> bool {
        f.update_check && !self.is_updating() && !self.is_broken()
    }

    fn begin(&mut self, step: Step) {
        let stopping = false;
        self.update = Update::Runs { step, stopping };
        self.spot = Spot::Button(0);
    }

    fn run(&mut self, d: Do, f: &Facts) {
        let effect = match d {
            Do::Update => {
                let Check::Answer(look) = &self.check else {
                    return;
                };
                let Some(newer) = &look.newer else {
                    return;
                };
                if self.busy.is_some() {
                    return;
                }
                let tag = newer.tag.clone();
                self.wanted = number(newer).into();
                self.back = None;
                self.begin(Step::List);
                Effect::Update(tag)
            }
            Do::GoBack => {
                if self.busy.is_some() {
                    return;
                }
                let Some(to) = self.back.clone().or(self.previous.kept.clone()) else {
                    return;
                };
                self.back = Some(to.clone());
                self.begin(Step::Check);
                Effect::GoBack(to)
            }
            Do::StopUpdate => match &mut self.update {
                Update::Runs { step, stopping }
                    if !*stopping && !matches!(step, Step::Swap | Step::Restart) =>
                {
                    *stopping = true;
                    Effect::StopUpdate
                }
                _ => return,
            },
            Do::OpenRelease => match self.release(f) {
                // Only a page of the project's own opens, whatever the answer said.
                Some(r) if r.url.starts_with(&format!("{}/", releases_page())) => {
                    Effect::OpenPage(r.url.clone())
                }
                _ => Effect::OpenPage(releases_page()),
            },
            Do::OpenReleases => Effect::OpenPage(releases_page()),
            Do::TryAgain => return self.ask(),
            Do::TurnOn => Effect::SetUpdateCheck(true),
            Do::TurnOff => Effect::SetUpdateCheck(false),
        };
        self.out.effects.push(effect);
    }

    fn focused(&self, f: &Facts) -> Option<Do> {
        match self.spot {
            Spot::Button(i) => self.buttons(f).get(i).copied(),
            Spot::Return => None,
        }
    }

    pub(crate) fn focus(&self) -> (ui::Area, usize) {
        match self.spot {
            Spot::Button(i) => (ui::Area::Preview, i),
            Spot::Return => (ui::Area::Quit, 0),
        }
    }

    pub(crate) fn hints(&self, f: &Facts) -> Vec<(char, String)> {
        let hint = |k: char, t: &str| (k, t.to_string());
        let mut out = vec![hint('A', "Select"), hint('+', "Move")];
        if self.may_refresh(f) {
            out.push(hint('Y', "Check now"));
        }
        out.extend([hint('P', "Pages"), hint('B', "Back")]);
        out
    }

    /// When the last check was, for Settings.
    pub(crate) fn last_checked(&self, f: &Facts) -> String {
        match (self.last.tried, f.update_check) {
            (_, false) => "Not checked (off)".into(),
            (None, _) => "Not yet".into(),
            (Some(t), _) if self.last.failed => format!("{}: no answer", when(t)),
            (Some(t), _) => when(t),
        }
    }

    /// `busy`: what an update has to wait for.
    pub(crate) fn view(&self, f: &Facts, busy: Option<&str>) -> ui::NewsView {
        let release = self.release(f);
        let mut help = "Opens the project's releases page in your web browser.".to_string();
        let mut main = ui::SheetView {
            text_size: 19.0,
            under: true,
            ..sheet("RELEASES", "")
        };
        if let (Some(to), Update::Runs { .. } | Update::Failed(_)) = (&self.back, &self.update) {
            self.view_back(&mut main, &mut help, to);
        } else if let Update::Failed(why) = &self.update {
            self.view_failed(&mut main, &mut help, why);
        } else if let Some(Before::NotBack(why)) = &self.before {
            main.panel = "YOUR BUILD".into();
            not_whole(&mut main, VERSION, why);
        } else if let Some(Before::ByHand(why)) = &self.before {
            main.panel = "YOUR BUILD".into();
            by_hand(&mut main, why);
        } else if !f.update_check && !self.is_updating() {
            main.heading = "The release check is off".into();
            main.text = format!(
                "Open-R63 does not look for newer releases, so this page cannot say whether one \
                 is out. Your build is {OUR_BUILD}."
            )
            .into();
            main.primary = 0;
            help = "Turning it on lets the launcher read the newest release number when it \
                    starts. Nothing about you is sent, and nothing is downloaded by itself."
                .into();
        } else {
            match &self.check {
                Check::Answer(look) => {
                    let out = release.map(|r| format!("Released {}.", day(&r.published)));
                    let out = out.unwrap_or_default();
                    main.heading = OUR_BUILD.into();
                    main.tag = "NEWEST BUILD".into();
                    main.tag_text = format!("You have the newest release. {out}").into();
                    main.panel = "YOUR BUILD".into();
                    if let Some(r) = &look.newer {
                        main.heading = title(r).into();
                        main.tag = "NEW".into();
                        main.tag_text = format!("{out} You have {VERSION}.").into();
                        if self.is_left(r) {
                            main.tag = "NOT IN USE".into();
                            main.tag_text = format!("{out} You went back to {VERSION}.").into();
                        }
                        main.panel = "NEW RELEASE".into();
                    }
                    if let Some(r) = release {
                        main.caption = format!("WHAT'S IN {}", number(r)).into();
                        main.notes = notes(&r.notes).into();
                        help = format!("Opens the {} release page in your web browser.", number(r));
                    }
                    if let Some(r) = &look.newer {
                        self.view_update(&mut main, &mut help, r, busy, self.focused(f));
                    } else if let Some(Before::Updated { from }) = &self.before {
                        main.tag = if is_newer(from) {
                            "WENT BACK".into()
                        } else {
                            "UPDATED".into()
                        };
                        main.tag_text = format!("You had {from}. {out}").into();
                    }
                }
                Check::Failed(why) => {
                    main.heading = "Could not check for new releases".into();
                    let at = self.last.tried.map(|t| local_time(at(t)));
                    main.tag = at
                        .map_or("NO ANSWER".into(), |t| format!("NO ANSWER AT {t}"))
                        .into();
                    main.tag_amber = true;
                    main.text = format!(
                        "GitHub gave no answer that can be read; this computer may be offline. \
                         Your build, {OUR_BUILD}, works as before. Only the check failed, and it \
                         tries again the next time the launcher starts."
                    )
                    .into();
                    main.caption = "WHAT WENT WRONG".into();
                    main.notes = why.into();
                    main.primary = 0;
                    help = "Tries GitHub once more now. Without internet the check simply waits; \
                            nothing else in the launcher needs it."
                        .into();
                }
                Check::NotYet | Check::Running => {
                    main.heading = "Looking for new releases...".into();
                    main.text = format!("Your build is {OUR_BUILD}.").into();
                }
            }
        }
        let go_back = match self.kept() {
            Some(v) if is_newer(v) => format!("USE {v} AGAIN"),
            Some(v) => format!("GO BACK TO {v}"),
            None => "TRY AGAIN".into(),
        };
        if let (Some(v), Some(Do::GoBack)) = (self.kept(), self.focused(f)) {
            help = match busy {
                Some(what) => format!("This has to wait: {what}"),
                None => format!(
                    "Puts {v} in the place of {VERSION} and starts the launcher again. It is kept here, so \
                     nothing is downloaded. Your saves and settings stay."
                ),
            };
        }
        let labels: Vec<&str> = self
            .buttons(f)
            .into_iter()
            .map(|d| match d {
                Do::Update if matches!(self.update, Update::Failed(_)) => "TRY AGAIN",
                Do::GoBack => &go_back,
                Do::Update => "UPDATE NOW",
                Do::StopUpdate => "CANCEL",
                Do::OpenRelease => "OPEN RELEASE PAGE",
                Do::OpenReleases => "OPEN RELEASES PAGE",
                Do::TryAgain => "TRY AGAIN",
                Do::TurnOn => "TURN THE CHECK ON",
                Do::TurnOff => "TURN THE CHECK OFF",
            })
            .collect();
        let n = self.main_buttons(f).len();
        main.buttons = strings(labels[..n].iter().copied());
        let off = |d: &Do| match (d, &self.update) {
            (Do::Update | Do::GoBack, _) => busy.is_some(),
            (Do::StopUpdate, Update::Runs { step, stopping }) => {
                *stopping || matches!(step, Step::Swap | Step::Restart)
            }
            _ => false,
        };
        main.off = model(self.main_buttons(f).iter().map(off).collect());
        let mut side = ui::SheetView {
            heading_size: 22.0,
            text: format!(
                "{}, the launcher reads the newest release number from GitHub. Nothing about you \
                 is sent. A release is downloaded only when you press Update now.",
                if f.update_check {
                    "When it starts"
                } else {
                    "When on, each time it starts"
                }
            )
            .into(),
            stacked: true,
            first: n as i32,
            buttons: strings(labels[n..].iter().copied()),
            off: model(self.side_buttons(f).iter().map(off).collect()),
            ..sheet("RELEASE CHECK", if f.update_check { "On" } else { "Off" })
        };
        let mut more = Vec::new();
        if f.update_check && self.last.failed {
            more.push(("LAST TRY", self.last_checked(f)));
            let answer = self
                .last
                .answered
                .map(|t| format!("{}: {} was the newest", when(t), self.last.newest));
            more.push(("LAST ANSWER", answer.unwrap_or("None yet".into())));
        } else {
            more.push(("LAST CHECKED", self.last_checked(f)));
        }
        more.push(("YOUR BUILD", OUR_BUILD.into()));
        side.pairs = pairs(more);
        ui::NewsView {
            main,
            side,
            still: self.still,
            help: help.into(),
            said: "".into(),
        }
    }
}

impl News {
    /// What the page says of the update to the newer release `r`.
    fn view_update(
        &self,
        main: &mut ui::SheetView,
        help: &mut String,
        r: &Release,
        busy: Option<&str>,
        focused: Option<Do>,
    ) {
        let to = number(r);
        match &self.update {
            Update::NotLooked | Update::Failed(_) => {}
            // It can be installed again, but the launcher does not ask for it.
            Update::Can if self.is_left(r) && focused != Some(Do::Update) => {}
            Update::Can => {
                if !self.is_left(r) {
                    main.primary = 0;
                }
                if focused == Some(Do::OpenRelease) {
                    return;
                }
                *help = match busy {
                    Some(what) => format!("The update has to wait: {what}"),
                    None => format!(
                        "Downloads {to}, checks it, puts it in the place of {VERSION} and starts the \
                         launcher again. Your saves and settings stay."
                    ),
                };
            }
            Update::Cannot(why) => {
                main.foot = format!("The launcher cannot install it here. {why}").into();
            }
            Update::Runs { step, stopping } => {
                main.heading = format!("Updating to {}", title(r)).into();
                main.tag = "".into();
                main.tag_text = "".into();
                (main.caption, main.notes) = ("".into(), "".into());
                view_steps(main, help, *step, *stopping);
            }
        }
    }

    /// Why there was no update, also when the check is off now or finds nothing.
    fn view_failed(&self, main: &mut ui::SheetView, help: &mut String, why: &Failure) {
        let to = &self.wanted;
        main.panel = "NEW RELEASE".into();
        match why {
            Failure::Stopped => {}
            Failure::Kept(why) => {
                main.heading = "The update did not work".into();
                main.tag = "NOT UPDATED".into();
                main.tag_amber = true;
                main.tag_text = format!("{VERSION} is still here and works.").into();
                main.caption = "WHAT WENT WRONG".into();
                main.notes = why.into();
                main.primary = 0;
                *help = format!(
                    "Tries the update to {to} once more. You can also download it from the release page."
                );
            }
            Failure::NotBack(why) => not_whole(main, to, why),
        }
    }
}

impl News {
    /// What the page says while the player goes back to `to`, and when that failed.
    fn view_back(&self, main: &mut ui::SheetView, help: &mut String, to: &str) {
        main.panel = if is_newer(to) {
            "THE NEWER VERSION".into()
        } else {
            "GOING BACK".into()
        };
        match &self.update {
            Update::Runs { step, stopping } => {
                main.heading = format!("Going back to Open-R63 {to}").into();
                if is_newer(to) {
                    main.heading = format!("Changing to Open-R63 {to}").into();
                }
                view_steps(main, help, *step, *stopping);
            }
            Update::Failed(Failure::Kept(why)) => {
                main.heading = format!("{to} is not in place").into();
                main.tag = "NOT CHANGED".into();
                main.tag_amber = true;
                main.tag_text = format!("{VERSION} is still here and works.").into();
                main.caption = "WHAT WENT WRONG".into();
                main.notes = why.into();
                main.primary = 0;
                *help = format!(
                    "Tries it once more. You can also download {to} from the releases page and unpack it into a \
                     folder of its own."
                );
            }
            Update::Failed(Failure::NotBack(why)) => not_whole(main, VERSION, why),
            _ => {}
        }
    }
}

fn view_steps(main: &mut ui::SheetView, help: &mut String, step: Step, stopping: bool) {
    main.text = format!(
        "Your saves and settings stay. The game has to wait until this is done. If the launcher does not \
         start after it, READ ME.txt in the folder {}, beside the launcher, says how to start {VERSION} again.",
        update::swap::DIR
    )
    .into();
    let (part, status) = in_words(step);
    main.bar = part;
    main.status = if stopping {
        "Stopping...".into()
    } else {
        status.into()
    };
    *help = if matches!(step, Step::Swap | Step::Restart) {
        "This takes a moment. Please leave the launcher open.".into()
    } else {
        format!("Stops it. {VERSION} stays as it is.")
    };
}

/// Files are missing or mixed. `download`: the version that repairs it.
fn not_whole(main: &mut ui::SheetView, download: &str, why: &str) {
    main.heading = "The update stopped halfway".into();
    main.tag = "NOT WHOLE".into();
    main.tag_amber = true;
    main.tag_text = "Some files of the old version are not back yet.".into();
    main.caption = "WHAT TO DO".into();
    main.notes = format!(
        "Close the launcher and start it again: it puts the files back. If that does not help, download \
         {download} from the releases page, unpack it into a new folder and start that one. Your saves and settings \
         are somewhere else and are not affected.\n\n{why}"
    )
    .into();
}

/// The launcher does not know what an update left.
fn by_hand(main: &mut ui::SheetView, why: &str) {
    main.heading = "An update is not finished".into();
    main.tag = "BY HAND".into();
    main.tag_amber = true;
    main.tag_text = "The launcher cannot finish it by itself.".into();
    main.caption = "WHAT TO DO".into();
    main.notes =
        format!("{why} Your saves and settings are somewhere else and are not affected.").into();
}

/// How much of an update is done, and what is being done.
fn in_words(step: Step) -> (f32, String) {
    match step {
        Step::List => (0.0, "Reading the list of the release...".into()),
        Step::Download { done, total } => (
            // The rest is short.
            0.9 * done as f32 / total.max(1) as f32,
            format!("Downloading: {} of {}", size_text(done), size_text(total)),
        ),
        Step::Unpack => (0.9, "Unpacking...".into()),
        Step::Check => (0.94, "Checking the files...".into()),
        Step::Swap => (0.98, "Putting the files in place...".into()),
        Step::Restart => (1.0, "Restarting...".into()),
    }
}

fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// What an answer says of the running program's own release and a newer one.
pub fn read_answer(json: &str) -> Result<Look, String> {
    rs3_launch::setup::releases::look(&running_from(VERSION), json)
}

/// `0.5.0` of the tag `v0.5.0`.
fn number(r: &Release) -> &str {
    r.tag.strip_prefix('v').unwrap_or(&r.tag)
}

/// The release's own title, or the program's name and the number when that is all it says.
fn title(r: &Release) -> String {
    if r.name == r.tag || r.name.is_empty() {
        format!("Open-R63 {}", number(r))
    } else {
        r.name.clone()
    }
}

/// The notes as they were written, as plain text.
fn notes(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return "This release has no notes.".into();
    }
    let mut out: String = text.chars().take(NOTES).collect();
    if out.len() < text.len() {
        out += "...";
    }
    out
}

/// `15 Dec 2026` of `2026-12-15T08:00:00Z`; anything else stays.
fn day(published: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = published.split('T').next().unwrap_or_default();
    let mut parts = date.split('-').map(str::parse::<usize>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(y)), Some(Ok(m @ 1..=12)), Some(Ok(d))) => {
            format!("{d} {} {y}", MONTHS[m - 1])
        }
        _ => date.into(),
    }
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// `Today at 21:40`.
fn when(secs: u64) -> String {
    let (t, now) = (at(secs), SystemTime::now());
    let day = local_date(t);
    let day = if day == local_date(now) {
        "Today".into()
    } else if day == local_date(now - Duration::from_secs(24 * 60 * 60)) {
        "Yesterday".into()
    } else {
        day
    };
    format!("{day} at {}", local_time(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_in_the_players_words() {
        let r = |name: &str| Release {
            tag: "v0.5.0".into(),
            name: name.into(),
            published: String::new(),
            notes: String::new(),
            url: String::new(),
            prerelease: false,
            has_list: false,
        };
        assert_eq!(title(&r("v0.5.0")), "Open-R63 0.5.0");
        assert_eq!(title(&r("Winter release")), "Winter release");
        assert_eq!(day("2026-12-15T08:00:00Z"), "15 Dec 2026");
        assert_eq!(day("soon"), "soon");
        assert_eq!(notes("## New\r\n- a\u{7}\r\n"), "## New\n- a");
        assert_eq!(notes(" \n"), "This release has no notes.");
        assert_eq!(notes(&"x".repeat(NOTES + 1)).len(), NOTES + 3);
    }
}
