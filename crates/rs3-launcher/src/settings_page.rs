//! The Settings page: the player's `settings.toml`, a few keys of it. A change is saved as it is
//! made. No window and no files here.

use rs3_launch::keys;
use rs3_launch::keys::view::KeysView;
use rs3_launch::settings::{self, Settings};
use rs3_launch::setup::run::FIRST_SETTINGS as FIRST;
use rs3_launch::setup::size_text;

use crate::facts::Facts;
use crate::keys_page::{KeyRow, KeysPage};
use crate::page::{Lie, Out, pairs, sheet};
use crate::setup_flow::listed;
use crate::speed;
use crate::state::{Act, Action, Dialog, Effect, count, model, shown_path};
use crate::ui;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Looks {
    Choice,
    Number,
    Check,
}

/// Before the disk was read.
const READING: &str = "Reading...";

/// One setting.
struct Item {
    key: &'static str,
    label: &'static str,
    /// In a sentence, and over its description.
    name: &'static str,
    help: &'static str,
    looks: Looks,
}

const fn item(
    key: &'static str,
    looks: Looks,
    label: &'static str,
    name: &'static str,
    help: &'static str,
) -> Item {
    Item {
        key,
        label,
        name,
        help,
        looks,
    }
}

/// The release check is not in `settings.toml`, but it is a setting to the player.
const CHECK: &str = "release check";

use Looks::{Check, Choice, Number};

const DISPLAY: [Item; 13] = [
    item(
        "display_mode",
        Choice,
        "Display mode",
        "display mode",
        "Borderless fills the whole screen. Window opens a window as large as the resolution, or \
         smaller when that does not fit on the screen. With Set in game, the window is almost as \
         high as the screen. F11 changes between the two while you play.",
    ),
    item(
        "render_size",
        Choice,
        "Resolution",
        "resolution",
        "How large the picture of a mission is. Size of the screen is the sharpest. A lower size \
         draws faster and is made larger to fit. Set in game: the one you pick in the game's \
         Options.",
    ),
    item(
        "fps_limit",
        Choice,
        "Frame-rate cap",
        "frame-rate cap",
        "Highest frame rate the game draws. A lower cap saves power and heat on Steam Deck and \
         laptops. Auto stays just below what your screen can show.",
    ),
    item(
        "vsync",
        Check,
        "VSync",
        "VSync",
        "Waits for the screen, so the picture does not tear. Off: less delay on your input, but \
         the picture can tear. Set a frame-rate cap then, or the game draws as fast as it can.",
    ),
    item(
        "fov",
        Number,
        "Field of view",
        "field of view",
        "How wide you see, in degrees. A number here also replaces a mod's own: the Community \
         Edition uses 106. Scopes zoom as before.",
    ),
    item(
        "skip_intros",
        Check,
        "Skip intro videos",
        "skip intro videos",
        "Starts at the main menu, without the logos and the opening film.",
    ),
    item(
        "brightness",
        Number,
        "Brightness",
        "brightness",
        "How light the picture is. 100% is the original picture.",
    ),
    item(
        "contrast",
        Number,
        "Contrast",
        "contrast",
        "How far light and dark are apart. 100% is the original picture.",
    ),
    item(
        "saturation",
        Number,
        "Saturation",
        "saturation",
        "How strong the colours are. 100% is the original picture, 0% is black and white.",
    ),
    item(
        "smaa",
        Check,
        "Edge smoothing (SMAA)",
        "edge smoothing",
        "Smooths stair-steps on edges in the finished picture, at little cost. As long as you \
         never changed it, a mod pack that asks for it gets it.",
    ),
    item(
        "msaa",
        Choice,
        "Multisampling (MSAA)",
        "multisampling",
        "Smooths the edges of the 3D scene. It looks calmer in motion than SMAA and needs a \
         faster graphics card.",
    ),
    item(
        "shadow_resolution",
        Choice,
        "Shadow detail",
        "shadow detail",
        "How fine the shadows of people are. The game draws these shadows only when its own \
         Options have shadows on High.",
    ),
    item(
        "hud_scale",
        Number,
        "HUD size",
        "HUD size",
        "How large the health, ammo and team displays are in a mission. 100% is the size that \
         the game was made with.",
    ),
];

const GAMEPLAY: [Item; 2] = [
    item(
        "squad_orders",
        Check,
        "Squad orders",
        "squad orders",
        "Open-R63's own orders for your team, in every mod profile. Off, mod profiles play with \
         the game's own orders. Vanilla never has them.",
    ),
    item(
        speed::KEY,
        Choice,
        "Game speed mode",
        "game speed mode",
        // It depends on the system, see `Speed::help`.
        "",
    ),
];

const MOUSE: [Item; 2] = [
    item(
        "look_sensitivity",
        Number,
        "Mouse look speed",
        "mouse look speed",
        "How fast you turn with the mouse. It comes on top of Mouse Sensitivity in the game's \
         Options.",
    ),
    item(
        "mouse_aim_snap",
        Choice,
        "Mouse aim snap (classic)",
        "mouse aim snap",
        "The game's own auto-aim, while you look around with the mouse: a shot that passes close \
         to a head hits it. Set in game: the Auto Aim of the game's Options, which F2 changes \
         too. With another choice here those two do nothing. Only in single player.",
    ),
];

const CONTROLLER: [Item; 5] = [
    item(
        "pad",
        Choice,
        "Game pad",
        "game pad",
        "Auto uses a pad when there is one. On also tells you when none is found. Off leaves \
         pads alone.",
    ),
    item(
        "pad_look_sensitivity",
        Number,
        "Look speed",
        "look speed",
        "How fast you turn with the right stick and the right trackpad. Mouse Sensitivity in the \
         game's Options does not change it, and it does not change gyro aiming.",
    ),
    item(
        "aim_assist",
        Choice,
        "Aim assist",
        "aim assist",
        "While you look around with a pad: a shot that passes close to a head hits it, and you \
         turn slower over an enemy. Higher levels reach further. Only in single player.",
    ),
    item(
        "gyro",
        Choice,
        "Gyro aiming",
        "gyro aiming",
        "Aims when you turn the pad in your hands, if the pad can feel that: always, or only \
         while you look through a sight.",
    ),
    item(
        "rose_mode",
        Choice,
        "Menus open",
        "menus open",
        "While held: a menu shows while you hold its button. After a press: it stays until you \
         pick, cancel or press again.",
    ),
];

const LAUNCHER: [Item; 1] = [item(
    CHECK,
    Check,
    "Check for a new release when the launcher starts",
    "release check",
    "When on, each time it starts, the launcher reads the newest release number from GitHub. \
     Nothing about you is sent, and nothing is downloaded.",
)];

/// What stands over the rows, and the rows.
struct Page {
    name: &'static str,
    rows: Rows,
}

enum Rows {
    /// Of `settings.toml`.
    Settings(&'static [Item]),
    /// The functions of a page of the keys.
    Keys(keys::Page),
}

struct Section {
    name: &'static str,
    /// The only one of a section may have the section's name. Then it is not listed under it.
    pages: &'static [Page],
}

impl Section {
    /// The pages that are listed under it while it is open.
    fn listed(&self) -> &'static [Page] {
        match self.pages {
            [only] if only.name == self.name => &[],
            all => all,
        }
    }
}

/// A section that is one page.
macro_rules! alone {
    ($name:literal, $items:expr) => {
        Section {
            name: $name,
            pages: &[Page {
                name: $name,
                rows: Rows::Settings($items),
            }],
        }
    };
}

const SECTIONS: [Section; 5] = [
    alone!("Display", &DISPLAY),
    alone!("Gameplay", &GAMEPLAY),
    Section {
        name: "Keyboard & Mouse",
        pages: &[
            Page {
                name: "Mouse",
                rows: Rows::Settings(&MOUSE),
            },
            Page {
                name: "Menus & orders",
                rows: Rows::Keys(keys::Page::Orders),
            },
        ],
    },
    alone!("Controller", &CONTROLLER),
    alone!("Launcher", &LAUNCHER),
];
const LAST: usize = SECTIONS.len() - 1;

/// The sizes that games are played at.
const SIZES: [(u32, u32); 12] = [
    (1280, 720),
    (1280, 800),
    (1600, 900),
    (1920, 1080),
    (1920, 1200),
    (2560, 1440),
    (2560, 1600),
    (3440, 1440),
    (3840, 2160),
    (1024, 768),
    (1280, 960),
    (1600, 1200),
];

/// Width and height of a screen, when it is known.
type Size = Option<(u32, u32)>;

/// The resolutions: the screen's, the usual ones that fit on it, and the game's own. The very wide
/// ones are only for such a screen.
fn resolutions(screen: Size) -> Vec<Stop> {
    let whole = match screen {
        Some((w, h)) => format!("{SCREEN} ({w}x{h})"),
        None => SCREEN.into(),
    };
    let is_wide = |(w, h): (u32, u32)| w > 2 * h;
    let fits = |s: &&(u32, u32)| {
        screen.is_none_or(|on| s.0 <= on.0 && s.1 <= on.1 && (is_wide(on) || !is_wide(**s)))
    };
    let sizes = SIZES.iter().filter(fits).map(|(w, h)| format!("{w}x{h}"));
    let mut out = vec![("native".into(), whole)];
    out.extend(sizes.map(|s| (s.clone(), s)));
    out.push(("game".into(), "Set in game".into()));
    out
}

const SCREEN: &str = "Size of the screen";

/// What a setting can be: the text in the file, and what the player reads.
type Stop = (String, String);

fn number(range: std::ops::RangeInclusive<u32>, step: usize) -> impl Iterator<Item = u32> {
    range.step_by(step)
}

/// The choices of a setting, in order.
fn stops(key: &str, screen: Size) -> Vec<Stop> {
    let named = |all: &[(&str, &str)]| {
        let own = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
        all.iter().map(own).collect::<Vec<_>>()
    };
    let numbers = |all: &mut dyn Iterator<Item = u32>| all.map(|n| shown(key, n)).collect();
    match key {
        "display_mode" => named(&[("borderless", "Borderless"), ("windowed", "Window")]),
        "render_size" => resolutions(screen),
        "fps_limit" => {
            let mut out = named(&[("0", "Off"), ("auto", "Auto")]);
            out.extend([30, 60, 90, 120, 144, 165, 240].map(|n| shown(key, n)));
            out
        }
        "fov" => numbers(&mut std::iter::once(0).chain(number(65..=140, 5))),
        "brightness" | "contrast" => numbers(&mut number(50..=200, 5)),
        "saturation" => numbers(&mut number(0..=200, 5)),
        "hud_scale" => numbers(&mut number(50..=150, 5)),
        "look_sensitivity" | "pad_look_sensitivity" => {
            let small = number(10..=100, 5).chain(number(110..=200, 10));
            numbers(&mut small.chain([225, 250, 275, 300, 350, 400, 500, 600, 700, 800, 900, 1000]))
        }
        "msaa" => numbers(&mut [0, 2, 4, 8].into_iter()),
        "shadow_resolution" => numbers(&mut [128, 256, 512, 1024].into_iter()),
        speed::KEY => named(&[(speed::AUTO, "Automatic"), ("safe", "Safe")]),
        "pad" => named(&[("auto", "Auto"), ("on", "On"), ("off", "Off")]),
        "gyro" => named(&[
            ("off", "Off"),
            ("zoomed", "While zoomed"),
            ("always", "Always"),
        ]),
        "rose_mode" => named(&[("hold", "While held"), ("toggle", "After a press")]),
        "aim_assist" => named(&LEVELS),
        "mouse_aim_snap" => {
            let mut out = named(&[("game", "Set in game")]);
            out.extend(named(&LEVELS));
            out
        }
        _ => named(&[("false", "Off"), ("true", "On")]),
    }
}

/// The game's levels of auto-aim.
const LEVELS: [(&str, &str); 4] = [("0", "Off"), ("1", "Low"), ("2", "Medium"), ("3", "High")];

/// A number as the file has it and as the player reads it.
fn shown(key: &str, n: u32) -> Stop {
    let text = match (key, n) {
        ("fov", 0) => "Game or mod default".into(),
        ("fps_limit" | "msaa", 0) => "Off".into(),
        ("fov", n) => format!("{n}\u{b0}"),
        ("fps_limit", n) => format!("{n} fps"),
        ("msaa", n) => format!("{n}x"),
        ("shadow_resolution", 128) => "Original".into(),
        ("shadow_resolution", n) => format!("{n} x {n}"),
        _ => format!("{n}%"),
    };
    let value = match key {
        "hud_scale" | "look_sensitivity" | "pad_look_sensitivity" => {
            format!("{}.{:02}", n / 100, n % 100)
        }
        _ => n.to_string(),
    };
    (value, text)
}

/// What the game takes for this key, as one of the [`stops`] or in the same form.
fn value(key: &str, s: &Settings) -> Stop {
    let number = |n: u32| shown(key, n);
    let word = |w: &str| {
        let all = stops(key, None).into_iter();
        let mut all = all.filter(|(v, _)| v == w);
        all.next().unwrap_or((w.into(), w.into()))
    };
    match key {
        "display_mode" => word(s.display_mode.name()),
        "render_size" => word(&s.render_size.name()),
        "fps_limit" if s.fps_limit_auto => word("auto"),
        "fps_limit" => number(s.fps_limit),
        "fov" => number(s.fov),
        "brightness" => number(s.brightness),
        "contrast" => number(s.contrast),
        "saturation" => number(s.saturation),
        "hud_scale" => number(s.hud_scale_pct),
        "look_sensitivity" => number((s.look_sensitivity_milli + 5) / 10),
        "pad_look_sensitivity" => number((s.pad_look_sensitivity_milli + 5) / 10),
        "msaa" => number(s.msaa.into()),
        "shadow_resolution" => number(s.shadow_resolution),
        speed::KEY => word(s.exec.name()),
        "pad" => word(s.pad.name()),
        "gyro" => word(s.gyro.name()),
        "rose_mode" => word(match s.rose_mode {
            rs3_pad::mapper::RoseMode::Hold => "hold",
            rs3_pad::mapper::RoseMode::Toggle => "toggle",
        }),
        "aim_assist" => word(&s.aim_assist.to_string()),
        "mouse_aim_snap" => word(&s.mouse_aim_snap_name()),
        "vsync" => word(on(s.vsync)),
        "skip_intros" => word(on(s.skip_intros)),
        "smaa" => word(on(s.smaa)),
        "squad_orders" => word(on(s.squad_orders)),
        _ => unreachable!("no setting of the page: {key}"),
    }
}

/// The same from the file's text.
fn parsed(key: &str, text: &str) -> Stop {
    value(key, &settings::parse(text).0)
}

/// What Setup writes for a new player, where that is not what counts without a file.
fn first_value(key: &str) -> Option<&'static str> {
    FIRST.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn on(yes: bool) -> &'static str {
    if yes { "true" } else { "false" }
}

/// The choices, with the one that is set when the player wrote another one into the file. Returns
/// also where that is.
fn stops_with(key: &str, now: &Stop, screen: Size) -> (Vec<Stop>, usize) {
    let mut all = stops(key, screen);
    if let Some(i) = all.iter().position(|(v, _)| *v == now.0) {
        return (all, i);
    }
    let as_number = |s: &Stop| s.0.parse::<f64>().ok();
    let mine = as_number(now);
    let after = |s: &Stop| matches!((as_number(s), mine), (Some(a), Some(b)) if a > b);
    let end = match key {
        // Before "Set in game".
        "render_size" => all.len() - 1,
        _ => all.len(),
    };
    let i = all.iter().position(after).unwrap_or(end);
    all.insert(i, now.clone());
    (all, i)
}

/// It is no number, and longer than one.
fn is_word(text: &str) -> bool {
    !text.starts_with(|c: char| c.is_ascii_digit())
}

/// The number of a setting in percent, whose slider has 100% in the middle.
fn percent(key: &str, stop: &Stop) -> Option<f32> {
    let n: f32 = stop.0.parse().ok()?;
    match key {
        "brightness" | "contrast" | "saturation" => Some(n),
        "hud_scale" | "look_sensitivity" | "pad_look_sensitivity" => Some(n * 100.0),
        _ => None,
    }
}

/// Where the knob is at this one of the steps, from 0 to 1.
fn share_of(key: &str, all: &[Stop], at: usize) -> f32 {
    let last = all.len() - 1;
    // A speed goes from a tenth to ten times: each step is a part of what is there.
    let log = key.ends_with("look_sensitivity");
    let of = |i: usize| percent(key, &all[i]).map(|n| if log { 50.0 * n.log10() } else { n });
    let (Some(low), Some(n), Some(high)) = (of(0), of(at), of(last)) else {
        return at as f32 / last.max(1) as f32;
    };
    if n <= 100.0 {
        (n - low) / (100.0 - low) / 2.0
    } else {
        0.5 + (n - 100.0) / (high - 100.0) / 2.0
    }
}

/// What a button of this page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// Asks whether to.
    AskRestore,
    Restore,
    OpenFolder,
    /// Opens `settings.toml`, which cannot be read.
    OpenFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Spot {
    #[default]
    Section,
    Row(usize),
    Restore,
    Folder,
    /// The description below them, in the one-column layout.
    Text,
    Return,
}

/// The open list of a choice.
struct List {
    row: usize,
    all: Vec<Stop>,
    /// The one that is set.
    chosen: usize,
    /// The one that would be picked.
    at: usize,
}

/// What is said in the help box.
enum Said {
    Saved(String),
    Failed(String),
}

#[derive(Default)]
pub struct SettingsPage {
    section: usize,
    /// Which page of the section.
    page: usize,
    spot: Spot,
    list: Option<List>,
    /// The screen that the launcher is on.
    pub(crate) screen: Size,
    said: Option<Said>,
    /// How the last change is called, until it is saved.
    saving: Option<String>,
    pub(crate) keys: KeysPage,
    pub(crate) out: Out,
}

impl SettingsPage {
    fn items(&self) -> &'static [Item] {
        match &self.page().rows {
            Rows::Settings(items) => items,
            Rows::Keys(_) => &[],
        }
    }

    /// The rows of a page of the keys.
    fn key_rows(&self) -> Option<Vec<KeyRow>> {
        match self.page().rows {
            Rows::Settings(_) => None,
            Rows::Keys(page) => Some(KeysPage::rows(page)),
        }
    }

    fn key_row(&self, i: usize) -> Option<KeyRow> {
        self.key_rows()?.get(i).copied()
    }

    /// How many rows the page has.
    fn count(&self) -> usize {
        self.key_rows().map_or(self.items().len(), |k| k.len())
    }

    fn page(&self) -> &'static Page {
        &SECTIONS[self.section].pages[self.page]
    }

    /// The left list from top to bottom: each section, and under the open one its pages.
    fn entries(&self) -> Vec<(usize, Option<usize>)> {
        let mut out = Vec::new();
        for (s, section) in SECTIONS.iter().enumerate() {
            out.push((s, None));
            if s == self.section {
                out.extend((0..section.listed().len()).map(|p| (s, Some(p))));
            }
        }
        out
    }

    /// How many pages the open section lists.
    fn listed(&self) -> usize {
        SECTIONS[self.section].listed().len()
    }

    /// Where the open page is in that list.
    fn entry(&self) -> usize {
        self.section
            + match SECTIONS[self.section].listed() {
                [] => 0,
                _ => 1 + self.page,
            }
    }

    /// The page after the open one, or before it.
    fn beside(&self, next: bool) -> Option<(usize, usize)> {
        let (section, page) = (self.section, self.page);
        let pages = SECTIONS[section].pages.len();
        match next {
            true if page + 1 < pages => Some((section, page + 1)),
            true => (section < LAST).then_some((section + 1, 0)),
            false if page > 0 => Some((section, page - 1)),
            false => {
                let before = section.checked_sub(1)?;
                Some((before, SECTIONS[before].pages.len() - 1))
            }
        }
    }

    /// What can have the focus below the rows.
    fn below(&self) -> Spot {
        match self.key_rows() {
            Some(_) => Spot::Return,
            None if self.section == LAST => Spot::Folder,
            None => Spot::Restore,
        }
    }

    /// The defaults of the page can be restored.
    fn restores(&self) -> bool {
        self.below() == Spot::Restore
    }

    /// A list is open: the page behind it gets no input.
    pub(crate) fn is_open(&self) -> bool {
        self.list.is_some()
    }

    pub(crate) fn close_list(&mut self) {
        self.list = None;
    }

    pub(crate) fn act(&mut self, act: Act, f: &Facts, lie: Lie, stacked: bool) {
        if let Some(list) = &mut self.list {
            match act {
                Act::Up => list.at = list.at.saturating_sub(1),
                Act::Down => list.at = (list.at + 1).min(list.all.len() - 1),
                Act::Activate => {
                    let at = list.at;
                    self.pick(at, f);
                }
                Act::Back => self.list = None,
                _ => {}
            }
            return;
        }
        let n = self.count();
        if let Spot::Row(i) = self.spot
            && let Some(row) = self.key_row(i)
            && self.act_on_key(act, i, row, f)
        {
            return;
        }
        match (act, self.spot) {
            (Act::Back, Spot::Section | Spot::Return) => self.out.leave = true,
            (Act::Back, _) => self.spot = Spot::Section,
            (Act::Secondary, _) if self.restores() => self.run(Do::AskRestore, f),
            (Act::Activate | Act::Right, Spot::Section) => self.spot = Spot::Row(0),
            (Act::Activate, Spot::Return) => self.out.leave = true,
            (Act::Activate, Spot::Restore) => self.run(Do::AskRestore, f),
            (Act::Activate, Spot::Folder) => self.run(Do::OpenFolder, f),
            (Act::Activate, Spot::Row(i)) if self.items()[i].looks == Choice => self.open(i, f),
            (Act::Activate, Spot::Row(i)) => self.change(i, true, true, f),
            (Act::Right, Spot::Row(i)) => self.change(i, true, false, f),
            (Act::Left, Spot::Row(i)) => self.change(i, false, false, f),
            (Act::Up | Act::Down, Spot::Section) => match self.beside(act == Act::Down) {
                Some((section, page)) => self.go(section, page),
                None if act == Act::Up => {}
                None if stacked => self.spot = Spot::Row(0),
                None => self.spot = Spot::Return,
            },
            (Act::Up, Spot::Row(0)) if stacked => self.spot = Spot::Section,
            (Act::Up, Spot::Row(i)) => self.spot = Spot::Row(i.saturating_sub(1)),
            (Act::Down, Spot::Row(i)) if i + 1 < n => self.spot = Spot::Row(i + 1),
            (Act::Down, Spot::Row(_)) => self.spot = self.below(),
            (Act::Up, Spot::Restore | Spot::Folder) => self.spot = Spot::Row(n - 1),
            // The description is below them there.
            (Act::Down, Spot::Restore | Spot::Folder | Spot::Text) => {
                self.spot = match lie.read(true).filter(|_| stacked) {
                    Some(e) => {
                        self.out.effects.push(e);
                        Spot::Text
                    }
                    None => Spot::Return,
                }
            }
            (Act::Up | Act::Activate, Spot::Text) => self.spot = self.below(),
            (Act::Left, Spot::Restore | Spot::Folder) if !stacked => self.spot = Spot::Section,
            (Act::Up, Spot::Return) if self.below() == Spot::Return => {
                self.spot = Spot::Row(n - 1);
            }
            (Act::Up, Spot::Return) => self.spot = self.below(),
            (Act::NextArea | Act::PrevArea, _) => {
                let mut areas = vec![Spot::Section, Spot::Row(0), self.below(), Spot::Return];
                areas.dedup();
                let here = match self.spot {
                    Spot::Row(_) => Spot::Row(0),
                    Spot::Text => self.below(),
                    s => s,
                };
                let at = areas.iter().position(|a| *a == here).unwrap_or(0);
                self.spot = areas[crate::page::round(at, areas.len(), act == Act::NextArea)];
            }
            _ => {}
        }
    }

    /// What a button does on a row of the keys. Returns whether that is all.
    fn act_on_key(&mut self, act: Act, i: usize, row: KeyRow, f: &Facts) -> bool {
        match (act, row) {
            (Act::Activate, KeyRow::For) => self.open(i, f),
            (Act::Left | Act::Right, KeyRow::For) => {
                let (all, at) = self.keys.scopes();
                let to = if act == Act::Left {
                    at.saturating_sub(1)
                } else {
                    at + 1
                };
                if to < all.len() {
                    self.keys.set_scope(to);
                }
            }
            (Act::Left, KeyRow::Of(_)) => self.spot = Spot::Section,
            (Act::Activate | Act::Right, KeyRow::Of(_)) => {}
            _ => return false,
        }
        true
    }

    /// The layout has no text of its own to go to.
    pub(crate) fn leave_text(&mut self) {
        if self.spot == Spot::Text {
            self.spot = self.below();
        }
    }

    /// R restores the defaults, as F2 does.
    pub(crate) fn letter(&mut self, letter: &str, f: &Facts) -> bool {
        let used = letter.eq_ignore_ascii_case("r") && self.restores() && !self.is_open();
        if used {
            self.run(Do::AskRestore, f);
        }
        used
    }

    fn go(&mut self, section: usize, page: usize) {
        if (section, page) != (self.section, self.page) {
            (self.section, self.page) = (section, page);
            self.said = None;
        }
    }

    pub(crate) fn click(&mut self, area: ui::Area, i: usize, f: &Facts) {
        if self.is_open() {
            match area {
                ui::Area::Choice => self.pick(i, f),
                _ => self.list = None,
            }
            return;
        }
        let row = |s: &Self| i < s.count();
        match area {
            ui::Area::List => {
                if let Some(&(section, page)) = self.entries().get(i) {
                    self.go(section, page.unwrap_or(0));
                    self.spot = Spot::Section;
                }
            }
            ui::Area::Table if row(self) => self.spot = Spot::Row(i),
            ui::Area::More if self.key_row(i) == Some(KeyRow::For) => {
                self.spot = Spot::Row(i);
                self.open(i, f);
            }
            ui::Area::Less | ui::Area::More if self.key_rows().is_some() => {}
            ui::Area::Less if row(self) => {
                self.spot = Spot::Row(i);
                self.change(i, false, false, f);
            }
            ui::Area::More if row(self) && self.items()[i].looks == Choice => {
                self.spot = Spot::Row(i);
                self.open(i, f);
            }
            // The arrow of a number, or a whole box: that one goes round.
            ui::Area::More if row(self) => {
                self.spot = Spot::Row(i);
                self.change(i, true, self.items()[i].looks != Number, f);
            }
            ui::Area::Add if self.restores() => {
                self.spot = Spot::Restore;
                self.run(Do::AskRestore, f);
            }
            ui::Area::Preview if self.section == LAST => {
                self.spot = Spot::Folder;
                self.run(Do::OpenFolder, f);
            }
            ui::Area::Quit => self.out.leave = true,
            _ => {}
        }
    }

    /// What is set now; without a file that can be read, the defaults.
    fn now(item: &Item, f: &Facts) -> Stop {
        if item.key == CHECK {
            let all = stops(CHECK, None);
            return all[usize::from(f.update_check)].clone();
        }
        let text = f.settings.as_deref().unwrap_or_default();
        parsed(item.key, text)
    }

    /// Opens the list of a choice.
    fn open(&mut self, row: usize, f: &Facts) {
        if self.key_rows().is_some() {
            let (all, at) = self.keys.scopes();
            let all = all.into_iter().map(|t| (t.clone(), t)).collect();
            self.list = Some(List {
                row,
                all,
                chosen: at,
                at,
            });
            return;
        }
        if let Err(why) = &f.settings {
            return self.unreadable(why);
        }
        let item = &self.items()[row];
        let (all, chosen) = stops_with(item.key, &Self::now(item, f), self.screen);
        self.list = Some(List {
            row,
            all,
            chosen,
            at: chosen,
        });
    }

    /// Closes the list and saves this one of it, when it is another than before. Automatic is also
    /// saved again when that is a new try of the fast mode.
    fn pick(&mut self, i: usize, f: &Facts) {
        let Some(list) = self.list.take() else {
            return;
        };
        let Some(to) = list.all.get(i) else {
            return;
        };
        if self.key_rows().is_some() {
            self.keys.set_scope(i);
            return;
        }
        let item = &self.items()[list.row];
        let again = item.key == speed::KEY && to.0 == speed::AUTO && f.speed.can_choose_again();
        if i != list.chosen || again {
            self.save(item, to, f);
        }
    }

    /// The step of a number that is nearest to where its knob is held.
    pub(crate) fn slide(&self, i: usize, share: f32, f: &Facts) -> ui::Slide {
        let Some((all, at)) = self.steps(i, share, f) else {
            return ui::Slide::default();
        };
        ui::Slide {
            share: share_of(self.items()[i].key, &all, at),
            word: is_word(&all[at].1),
            value: all[at].1.as_str().into(),
        }
    }

    /// The knob was let go.
    pub(crate) fn slid(&mut self, i: usize, share: f32, f: &Facts) {
        let Some((all, at)) = self.steps(i, share, f) else {
            return;
        };
        self.spot = Spot::Row(i);
        self.list = None;
        if let Err(why) = &f.settings {
            return self.unreadable(why);
        }
        let item = &self.items()[i];
        if all[at] != Self::now(item, f) {
            self.save(item, &all[at], f);
        }
    }

    /// The steps of the number in this row, and the one nearest to `share`.
    fn steps(&self, i: usize, share: f32, f: &Facts) -> Option<(Vec<Stop>, usize)> {
        let item = self.items().get(i).filter(|item| item.looks == Number)?;
        let (all, _) = stops_with(item.key, &Self::now(item, f), self.screen);
        let off = |at: &usize| (share_of(item.key, &all, *at) - share).abs();
        let at = (0..all.len()).min_by(|a, b| off(a).total_cmp(&off(b)))?;
        Some((all, at))
    }

    /// The next choice, or the one before. `round`: after the last comes the first.
    fn change(&mut self, i: usize, more: bool, round: bool, f: &Facts) {
        let item = &self.items()[i];
        if item.key != CHECK
            && let Err(why) = &f.settings
        {
            return self.unreadable(why);
        }
        let (all, at) = stops_with(item.key, &Self::now(item, f), self.screen);
        let to = match (more, at) {
            // A box has two sides, and every way leads to the other one.
            _ if item.looks == Check => 1 - at.min(1),
            (true, at) if at + 1 < all.len() => at + 1,
            (true, _) if round => 0,
            (false, at) if at > 0 => at - 1,
            _ => return,
        };
        self.save(item, &all[to], f);
    }

    fn save(&mut self, item: &Item, (value, text): &Stop, f: &Facts) {
        if item.key == CHECK {
            let yes = value == "true";
            self.saving = Some(format!(
                "the release check is {}. It runs the next time the launcher starts.",
                if yes { "on" } else { "off" }
            ));
            self.out.effects.push(Effect::SetUpdateCheck(yes));
            return;
        }
        let text = match item.looks {
            Check if value == "true" => "on",
            Check => "off",
            _ => text,
        };
        let then = if item.key == speed::KEY && value == speed::AUTO {
            f.speed.when_chosen()
        } else {
            speed::APPLIES
        };
        self.saving = Some(format!("{} {text}. {then}", item.name));
        self.out
            .effects
            .push(Effect::SaveSettings(vec![(item.key, Some(value.clone()))]));
    }

    fn unreadable(&mut self, why: &str) {
        self.out.dialog = Some(Dialog {
            title: "YOUR SETTINGS CANNOT BE READ".into(),
            text: format!(
                "Nothing was saved, so that nothing in the file is lost. Save it as plain UTF-8 \
                 text, or move it away to start with the defaults. {why}."
            ),
            buttons: vec![Action::Settings(Do::OpenFile), Action::Close],
            focus: 1,
            width: 640.0,
            ..Dialog::default()
        });
    }

    pub(crate) fn run(&mut self, d: Do, f: &Facts) {
        let page = self.page();
        match d {
            Do::OpenFolder => self.out.effects.push(Effect::OpenFile(f.data.clone())),
            Do::OpenFile => {
                let file = f.data.join(settings::FILE);
                self.out.effects.push(Effect::OpenFile(file));
            }
            Do::AskRestore => {
                if let Err(why) = &f.settings {
                    return self.unreadable(why);
                }
                let names: Vec<String> = self.items().iter().map(|i| i.name.into()).collect();
                let others: Vec<String> = SECTIONS
                    .iter()
                    .flat_map(|s| s.pages)
                    .filter(|p| p.name != page.name)
                    .map(|p| p.name.to_string())
                    .collect();
                let one = names.len() == 1;
                self.out.dialog = Some(Dialog {
                    title: format!("RESTORE {} DEFAULTS?", page.name.to_uppercase()),
                    text: format!(
                        "{} {} {} back to {}: {}.",
                        if one { "This" } else { "These" },
                        count(names.len(), &format!("{} setting", page.name)),
                        if one { "goes" } else { "go" },
                        if one { "its default" } else { "their defaults" },
                        listed(&names)
                    ),
                    tail: format!(
                        "{} are not changed. Applies to every profile.",
                        listed(&others)
                    ),
                    buttons: vec![Action::Settings(Do::Restore), Action::Cancel],
                    focus: 1,
                    width: 640.0,
                    ..Dialog::default()
                });
            }
            Do::Restore => {
                self.saving = Some(format!(
                    "{} defaults. They apply the next time a profile starts.",
                    page.name
                ));
                let first = |i: &Item| (i.key, first_value(i.key).map(String::from));
                let keys = self.items().iter().map(first).collect();
                self.out.effects.push(Effect::SaveSettings(keys));
            }
        }
    }

    /// The last change is in the file, or not: why.
    pub(crate) fn saved(&mut self, result: &Result<(), String>) {
        let what = self.saving.take().unwrap_or_default();
        self.said = Some(match result {
            Ok(()) => Said::Saved(format!("Saved: {what}")),
            Err(why) => Said::Failed(why.clone()),
        });
    }

    pub(crate) fn focus(&self) -> (ui::Area, usize) {
        match self.spot {
            Spot::Section => (ui::Area::List, self.entry()),
            Spot::Row(i) => match &self.list {
                Some(l) => (ui::Area::Choice, l.at),
                None => (ui::Area::Table, i),
            },
            Spot::Restore => (ui::Area::Add, 0),
            Spot::Folder => (ui::Area::Preview, 0),
            Spot::Text => (ui::Area::Text, 0),
            Spot::Return => (ui::Area::Quit, 0),
        }
    }

    /// What the buttons do, as in [`crate::setup_flow::Flow::hints`].
    pub(crate) fn hints(&self, pad: bool) -> Vec<(char, String)> {
        if self.is_open() {
            return vec![
                ('A', "Pick".into()),
                ('V', "Move".into()),
                ('B', "Close".into()),
            ];
        }
        let restore = || {
            let name = self.page().name;
            self.restores()
                .then(|| ('R', format!("Restore {name} defaults")))
        };
        if let Spot::Row(i) = self.spot
            && !pad
            && self
                .items()
                .get(i)
                .is_some_and(|i| i.key == "look_sensitivity")
        {
            let mut out = vec![('<', "Slower".into()), ('>', "Faster".into())];
            out.extend(restore());
            out.push(('B', "Sections".into()));
            return out;
        }
        let a = match self.spot {
            Spot::Section => "Open",
            Spot::Row(i) if self.key_row(i) == Some(KeyRow::For) => "Show choices",
            Spot::Row(i) if self.items().get(i).is_some_and(|i| i.looks == Choice) => {
                "Show choices"
            }
            Spot::Row(_) => "Change",
            Spot::Text => "To the button",
            _ => "Select",
        };
        let b = match self.spot {
            Spot::Section | Spot::Return => "Back",
            _ => "Sections",
        };
        let moves = if self.spot == Spot::Text {
            "Scroll"
        } else {
            "Move"
        };
        let mut out = vec![('A', a.into()), ('+', moves.into())];
        out.extend(restore());
        out.extend([('P', "Pages".into()), ('B', b.into())]);
        out
    }

    pub(crate) fn view(&self, f: &Facts, last_checked: String) -> ui::SettingsView {
        let page = self.page();
        let row = |item: &Item| {
            let now = Self::now(item, f);
            let (all, at) = stops_with(item.key, &now, self.screen);
            ui::SettingRow {
                label: item.label.into(),
                kind: match item.looks {
                    Choice => ui::SettingKind::Choice,
                    Number => ui::SettingKind::Number,
                    Check => ui::SettingKind::Check,
                },
                on: item.looks == Check && at == 1,
                word: is_word(&now.1),
                value: now.1.into(),
                share: share_of(item.key, &all, at),
                middle: percent(item.key, &all[at]).is_some(),
                first: at == 0,
                last: at + 1 == all.len(),
                ..ui::SettingRow::default()
            }
        };
        let key_row = |row: &KeyRow| match row {
            KeyRow::For => {
                let (all, at) = self.keys.scopes();
                ui::SettingRow {
                    label: "Keys for".into(),
                    kind: ui::SettingKind::Choice,
                    value: all[at].as_str().into(),
                    ruled: true,
                    ..ui::SettingRow::default()
                }
            }
            KeyRow::Of(function) => {
                let shown = self.keys.shown(function);
                ui::SettingRow {
                    label: function.label.into(),
                    kind: ui::SettingKind::Key,
                    value: shown.key.into(),
                    key: shown.state,
                    note: shown.note.into(),
                    ..ui::SettingRow::default()
                }
            }
        };
        let chosen = match self.spot {
            Spot::Row(i) => i,
            _ => 0,
        };
        let entries = self.entries().into_iter().enumerate();
        let sections = entries.map(|(i, (section, page))| {
            let s = &SECTIONS[section];
            ui::SectionRow {
                label: page.map_or(s.name, |p| s.pages[p].name).into(),
                page: page.is_some(),
                selected: i == self.entry(),
                open: section == self.section && page.is_none(),
                above: match page {
                    Some(p) => p as i32,
                    None if section > self.section => self.listed() as i32,
                    None => 0,
                },
            }
        });
        let is_last = self.section == LAST;
        let restores = self.restores();
        let trouble = match self.key_rows() {
            Some(_) => self.keys.unreadable().map(|why| {
                format!("Your keys cannot be read, so the standard keys are shown. {why}.")
            }),
            None => f.settings.as_ref().err().map(|why| {
                format!("Your settings cannot be read, so the defaults are shown. {why}.")
            }),
        };
        let head = match (&self.said, &trouble) {
            (Some(Said::Saved(t)), _) => t.clone(),
            (Some(Said::Failed(why)), _) => format!("Not saved. {why}."),
            (None, Some(why)) => why.clone(),
            (None, None) if self.key_rows().is_some() => {
                "Saved at once. Counts the next time a profile starts.".into()
            }
            (None, None) if is_last => "What you change here is saved at once.".into(),
            (None, None) => "What you change here is saved at once. It counts for every profile \
                              the next time one starts."
                .into(),
        };
        let mods = f.mods().len();
        ui::SettingsView {
            sections: model(sections.collect()),
            section: self.entry() as i32,
            pages: self.listed() as i32,
            title: page.name.to_uppercase().into(),
            rows: model(match self.key_rows() {
                Some(rows) => rows.iter().map(key_row).collect(),
                None => self.items().iter().map(row).collect(),
            }),
            keys: self.key_rows().is_some(),
            open: self.list.as_ref().map_or(-1, |l| l.row as i32),
            choices: model(match &self.list {
                Some(l) => l.all.iter().map(|(_, text)| text.into()).collect(),
                None => Vec::new(),
            }),
            chosen: self.list.as_ref().map_or(0, |l| l.chosen as i32),
            at: self.list.as_ref().map_or(0, |l| l.at as i32),
            restore: if restores {
                format!("RESTORE {} DEFAULTS", page.name.to_uppercase()).into()
            } else {
                "".into()
            },
            folder: if is_last {
                shown_path(&f.data).into()
            } else {
                "".into()
            },
            uses: if f.unread {
                READING.into()
            } else {
                format!(
                    "{}: {}, your saves and settings",
                    size_text(f.used),
                    count(mods, "mod profile")
                )
                .into()
            },
            free: match f.free {
                _ if f.unread => READING.into(),
                Some(b) => format!("{} on that drive", size_text(b)).into(),
                None => "It cannot be told".into(),
            },
            about: match self.key_row(chosen) {
                Some(row) => self.about_key(row),
                None => self.about(&self.items()[chosen], last_checked, f),
            },
            said: if self.said.is_some() || trouble.is_some() {
                head.as_str().into()
            } else {
                "".into()
            },
            help: head.into(),
            amber: matches!(self.said, Some(Said::Failed(_)))
                || (self.said.is_none() && trouble.is_some()),
        }
    }

    /// The description of a function that has a key.
    fn about_key(&self, row: KeyRow) -> ui::SheetView {
        let (title, text, more) = match row {
            KeyRow::For => (
                "KEYS FOR".to_string(),
                "With All profiles, a key counts in every profile. Pick a profile to give it keys \
                 of its own.",
                Vec::new(),
            ),
            KeyRow::Of(f) => (f.label.to_uppercase(), f.help, self.keys.pairs(f)),
        };
        ui::SheetView {
            text: text.into(),
            text_size: 18.0,
            pairs: pairs(more),
            stacked: true,
            ..sheet(&title, "")
        }
    }

    /// The keys were read.
    pub(crate) fn keys_read(&mut self, view: KeysView) {
        // The open list may be of profiles that are not there any more.
        if self.key_rows().is_some() {
            self.list = None;
        }
        self.keys.read(view);
    }

    /// The description of a setting.
    fn about(&self, item: &Item, last_checked: String, f: &Facts) -> ui::SheetView {
        let mut more: Vec<(&str, String)> = Vec::new();
        if item.key == CHECK {
            more.push(("LAST CHECKED", last_checked));
            more.push(("YOUR BUILD", crate::news::OUR_BUILD.into()));
            more.push(("RELEASE NOTES", "Under News".into()));
        } else if item.key == speed::KEY {
            // Its text names the choices and the default.
            more.extend(f.speed.pairs(Self::now(item, f).0 == speed::AUTO));
        } else if item.key == "look_sensitivity" {
            more.push(("STANDARD", value(item.key, &Settings::default()).1));
        } else if item.key == "rose_mode" {
            more.push(("COUNTS FOR", "Team, weapon, gear and go-code menus".into()));
        } else {
            let all = stops(item.key, self.screen);
            let names: Vec<&str> = all.iter().map(|(_, t)| t.as_str()).collect();
            more.push((
                "CHOICES",
                match (item.looks, &names[..]) {
                    (Number, [first, next, .., last]) if is_word(first) => {
                        format!("{first}, {next} to {last}")
                    }
                    (Number, [first, .., last]) => format!("{first} to {last}"),
                    _ if item.key == "render_size" => {
                        format!(
                            "{}, {} sizes up to it, Set in game",
                            names[0],
                            names.len() - 2
                        )
                    }
                    _ => names.join(", ").replace(" fps, ", ", "),
                },
            ));
            let default = match first_value(item.key) {
                Some(v) => parsed(item.key, &format!("{} = {v}", item.key)).1,
                None => value(item.key, &Settings::default()).1,
            };
            more.push(("DEFAULT", default));
        }
        ui::SheetView {
            text: match item.key {
                speed::KEY => f.speed.help().into(),
                _ => item.help.into(),
            },
            text_size: 18.0,
            pairs: pairs(more),
            stacked: true,
            ..sheet(&item.name.to_uppercase(), "")
        }
    }

    pub(crate) fn opened(&mut self) {
        self.list = None;
        self.said = None;
        self.spot = Spot::Section;
    }
}
