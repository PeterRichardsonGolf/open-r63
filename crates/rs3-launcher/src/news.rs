//! The News page: the newest release and the check for it. No window and no requests here.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::devenv::{local_date, local_time};
use rs3_launch::setup::releases::{LastCheck, Look, REPO, Release, running_from};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// A button of the main panel, or after those the one beside it.
    Button(usize),
    Return,
}

pub struct News {
    check: Check,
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
        self.check_once(f);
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
        self.keep_spot(f);
    }

    /// The release for Home's note.
    pub(crate) fn newer(&self) -> Option<NewRelease> {
        match &self.check {
            Check::Answer(l) => l.newer.as_ref().map(|r| NewRelease {
                version: number(r).into(),
                date: day(&r.published),
            }),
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

    /// The buttons of the main panel, then the one beside it.
    fn buttons(&self, f: &Facts) -> Vec<Do> {
        let mut out = if !f.update_check {
            // That button is in the main panel then.
            return vec![Do::TurnOn, Do::OpenReleases];
        } else if self.release(f).is_some() {
            vec![Do::OpenRelease]
        } else if matches!(self.check, Check::Failed(_)) {
            vec![Do::TryAgain, Do::OpenReleases]
        } else {
            vec![Do::OpenReleases]
        };
        out.push(Do::TurnOff);
        out
    }

    pub(crate) fn act(&mut self, act: Act, f: &Facts, lie: Lie, stacked: bool) {
        let all = self.buttons(f);
        let n = all.len();
        // How many are in the main panel.
        let main = n - usize::from(f.update_check);
        let was_still = std::mem::replace(&mut self.still, false);
        let read = |down: bool| match stacked {
            true if down && was_still => lie.read_past(true),
            _ => lie.read(down),
        };
        match (act, self.spot) {
            (Act::Back, _) | (Act::Activate, Spot::Return) => self.out.leave = true,
            (Act::Activate, Spot::Button(i)) => self.run(all[i.min(n - 1)], f),
            (Act::Right, Spot::Button(i)) if i + 1 < n => self.spot = Spot::Button(i + 1),
            (Act::Left, Spot::Button(i)) if i > 0 => self.spot = Spot::Button(i - 1),
            (Act::Up | Act::Down, Spot::Button(i)) => {
                let down = act == Act::Down;
                let to = match (down, stacked) {
                    (true, true) if i + 1 < n => Spot::Button(i + 1),
                    (true, _) => Spot::Return,
                    (false, true) if i > 0 => Spot::Button(i - 1),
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
                    s => s,
                };
                let at = areas.iter().position(|a| *a == here).unwrap_or(0);
                self.spot = areas[round(at, areas.len(), act == Act::NextArea)];
            }
            (Act::Refresh, _) if f.update_check => self.ask(),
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

    fn run(&mut self, d: Do, f: &Facts) {
        let effect = match d {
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

    pub(crate) fn focus(&self) -> (ui::Area, usize) {
        match self.spot {
            Spot::Button(i) => (ui::Area::Preview, i),
            Spot::Return => (ui::Area::Quit, 0),
        }
    }

    pub(crate) fn hints(&self, f: &Facts) -> Vec<(char, String)> {
        let hint = |k: char, t: &str| (k, t.to_string());
        let mut out = vec![hint('A', "Select"), hint('+', "Move")];
        if f.update_check {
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

    pub(crate) fn view(&self, f: &Facts) -> ui::NewsView {
        let release = self.release(f);
        let mut help = "Opens the project's releases page in your web browser.".to_string();
        let mut main = ui::SheetView {
            text_size: 19.0,
            under: true,
            ..sheet("RELEASES", "")
        };
        if !f.update_check {
            main.heading = "The release check is off".into();
            main.text = format!(
                "Open-R63 does not look for newer releases, so this page cannot say whether one \
                 is out. Your build is {OUR_BUILD}."
            )
            .into();
            main.primary = 0;
            help = "Turning it on lets the launcher read the newest release number when it \
                    starts. Nothing about you is sent, and it never downloads."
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
                        main.panel = "NEW RELEASE".into();
                    }
                    if let Some(r) = release {
                        main.caption = format!("WHAT'S IN {}", number(r)).into();
                        main.notes = notes(&r.notes).into();
                        help = format!(
                            "Opens the {} release page in your web browser. The launcher never \
                             downloads a release itself.",
                            number(r)
                        );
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
        let labels: Vec<&str> = self
            .buttons(f)
            .into_iter()
            .map(|d| match d {
                Do::OpenRelease => "OPEN RELEASE PAGE",
                Do::OpenReleases => "OPEN RELEASES PAGE",
                Do::TryAgain => "TRY AGAIN",
                Do::TurnOn => "TURN THE CHECK ON",
                Do::TurnOff => "TURN THE CHECK OFF",
            })
            .collect();
        let n = labels.len() - usize::from(f.update_check);
        main.buttons = strings(labels[..n].iter().copied());
        main.off = model(vec![false; n]);
        let mut side = ui::SheetView {
            heading_size: 22.0,
            text: format!(
                "{}, the launcher reads the newest release number from GitHub. Nothing about you \
                 is sent, and nothing is downloaded.",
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
        }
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
