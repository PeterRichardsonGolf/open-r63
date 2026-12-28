//! The pages of the keys in Settings: what each row shows, and what is told about it. The keys were
//! worked out as the next start of each profile does it. No window and no files here.

use rs3_launch::keys::choices::{Change, Scope, Want};
use rs3_launch::keys::functions::{FUNCTIONS, SCREENSHOT};
use rs3_launch::keys::ini::Name;
use rs3_launch::keys::names;
use rs3_launch::keys::plan::{By, From, Row, Wanted};
use rs3_launch::keys::view::{Difference, KeysView, Loaded, Moved, ProfileKeys, Use};
use rs3_launch::keys::{Function, Page, Section};
use rs3_pad::{Input, Key, gestures::gesture};

use crate::ui::KeyState;

/// Whom the keys are for, before the player picks a profile.
pub(crate) const ALL_PROFILES: &str = "All profiles";
/// What stands in a box without a key.
const NO_KEY: &str = "No key";
/// A sentence or two of what a key does too; the rest is counted.
const ALSO: usize = 2;

/// A row of a page of the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyRow {
    /// Whom the keys are for.
    For,
    Of(&'static Function),
}

/// What a row shows of its function.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Box {
    pub key: String,
    pub state: KeyState,
    /// Left of the box.
    pub note: String,
}

impl Box {
    fn new(key: impl Into<String>, state: KeyState) -> Self {
        Self {
            key: key.into(),
            state,
            note: String::new(),
        }
    }

    /// It is there, but the player cannot change it.
    fn off(note: &str) -> Self {
        Self {
            note: note.into(),
            ..Self::new(NO_KEY, KeyState::Off)
        }
    }
}

/// What the player pressed while a function waits for its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressed {
    Input(Input),
    /// The key that belongs to the system.
    Windows,
    /// A key that the game has no name for.
    Unknown,
}

/// Changes of keys that are saved at once, and what the player was told that they do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeySave {
    pub changes: Vec<Change>,
    /// `None`: it is saved whatever it does.
    pub told: Option<Difference>,
}

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeysSaved {
    Yes,
    /// Not, and why.
    No(String),
    /// It would do something else than what the player was told. Nothing is saved.
    Changed,
}

/// A function that waits for its key.
struct Wait {
    f: &'static Function,
    /// Why the last key cannot be used.
    why: Option<String>,
}

/// The question that is on the screen, or the save that goes on.
#[derive(Clone)]
struct Asked {
    f: &'static Function,
    key: Input,
    save: KeySave,
    /// What is said when it is saved.
    what: String,
}

/// What comes of a key that the player pressed.
pub(crate) enum Answer {
    /// The wait goes on.
    Waits,
    /// It is over, and nothing changes.
    Over,
    Save(KeySave),
    Ask(Question),
}

/// The dialog for a key in use.
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    pub lines: Vec<String>,
    /// What the button is called that uses the key. Without one it cannot be used.
    pub use_it: Option<String>,
}

/// The question before the standard keys come back.
pub(crate) struct Restore {
    pub text: String,
    pub does: Does,
    /// A box to tick: also what profiles chose for themselves. And what it does then.
    pub own: Option<(String, Does)>,
}

/// What a restore does.
#[derive(Default)]
pub(crate) struct Does {
    /// What changes, a line for each.
    pub lines: Vec<String>,
    pub tail: String,
}

pub(crate) struct KeysPage {
    /// `None`: they were not read yet.
    view: Option<KeysView>,
    scope: Scope,
    wait: Option<Wait>,
    asked: Option<Asked>,
    /// What a yes saves, as the dialog says it: without the box ticked, and with it.
    restoring: [KeySave; 2],
    /// What is said when the save that goes on is done.
    saving: Option<String>,
}

impl Default for KeysPage {
    fn default() -> Self {
        Self {
            view: None,
            scope: Scope::All,
            wait: None,
            asked: None,
            restoring: Default::default(),
            saving: None,
        }
    }
}

/// The name that the player reads for a key of `user.ini`.
fn key_name(key: &Name) -> String {
    let input = Input::from_ini_name(key.as_str());
    input.map_or_else(|| key.to_string(), |i| i.shown().into())
}

/// The name of an action of the game's, or how a pack writes its own.
fn action_name(action: &Name) -> String {
    match names::of(action.as_str()) {
        Some((name, _)) => name.into(),
        None => format!("`{action}`"),
    }
}

/// Who has a key, in a sentence.
fn has_it(by: &By) -> String {
    match by {
        By::Use(action) => action_name(action),
        By::Function(f) => capital(&the(f)),
        By::Window => "The window".into(),
    }
}

/// The standard keys: the first, and what comes when that is in use.
fn standard(f: &Function) -> String {
    let all: Vec<&str> = f.standard.iter().map(|k| k.shown()).collect();
    all.join(", else ")
}

/// It works as a digit only with Num Lock.
fn needs_num_lock(key: Input) -> bool {
    use Key::{
        NumPad0, NumPad1, NumPad2, NumPad3, NumPad4, NumPad5, NumPad6, NumPad7, NumPad8, NumPad9,
        NumPadPeriod,
    };
    let digits = [
        NumPad0,
        NumPad1,
        NumPad2,
        NumPad3,
        NumPad4,
        NumPad5,
        NumPad6,
        NumPad7,
        NumPad8,
        NumPad9,
        NumPadPeriod,
    ];
    matches!(key, Input::Key(k) if digits.contains(&k))
}

/// The profile chose this key itself, in the launcher or in the game.
fn is_own(from: From) -> bool {
    matches!(from, From::Own | From::Game)
}

/// `the weapon menu`, `point aiming`.
fn the(f: &Function) -> String {
    let name = f.sentence_name;
    if ["point", "radio"].iter().any(|w| name.starts_with(w)) {
        name.into()
    } else {
        format!("the {name}")
    }
}

/// The verb after [`the`]: `gets`, `get`.
fn verb(f: &Function, one: &'static str, more: &'static str) -> &'static str {
    if f.sentence_name.starts_with("rules") {
        more
    } else {
        one
    }
}

/// With a capital letter, for the beginning of a sentence.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

/// `A`, `A and B`, `A, B and C`, each of them once.
fn listed(names: impl IntoIterator<Item = String>) -> String {
    let mut all: Vec<String> = Vec::new();
    for n in names {
        if !all.contains(&n) {
            all.push(n);
        }
    }
    crate::setup_flow::listed(&all)
}

/// What the orders do that the pad sends with keys of their own.
fn order_name(action: &Name) -> String {
    let name = match action.as_str().to_ascii_lowercase().as_str() {
        "action_ex" => "Act",
        "cover_ex" => "Cover",
        "hold_ex" => "Hold",
        "selectteam_ex" => "Let go of all men",
        "previousmember_ex" => "Previous Member",
        "nextmember_ex" => "Next Member",
        "previousteam_ex" => "Previous Team",
        "nextteam_ex" => "Next Team",
        _ => return action_name(action),
    };
    name.into()
}

/// The key also does what the game has on it: the window keeps its own keys from the game, but for the
/// screenshot's.
fn sees(f: &Function) -> bool {
    f.section == Section::Input || f.action == SCREENSHOT
}

/// Adds a profile to those of a function.
fn add(to: &mut Vec<(&'static Function, Vec<String>)>, f: &'static Function, profile: String) {
    match to.iter_mut().find(|(o, _)| *o == f) {
        Some((_, all)) => all.push(profile),
        None => to.push((f, vec![profile])),
    }
}

/// `of the gear menu in Iron Wrath`.
fn of_in((f, profiles): &(&'static Function, Vec<String>)) -> String {
    format!("of {} in {}", the(f), listed(profiles.iter().cloned()))
}

/// A line of a dialog about some profiles. It has room for two rows in the smallest window, and is cut at its
/// end, where the key is: so it has two names at most, or one when they are long, and how many more there are.
fn about(profiles: &[String], line: impl Fn(&str) -> String) -> String {
    const ROOM: usize = 76;
    // With the first names, each without its last `cut` letters.
    let with = |n: usize, cut: usize| {
        let mut names = profiles[..n].to_vec();
        if cut > 0 {
            for name in &mut names {
                let stay = name.chars().count().saturating_sub(cut + 1).max(8);
                let short: String = name.chars().take(stay).collect();
                *name = format!("{}\u{2026}", short.trim_end());
            }
        }
        if profiles.len() > n {
            names.push(format!("{} more", profiles.len() - n));
        }
        line(&crate::setup_flow::listed(&names))
    };
    let length = |s: &str| s.chars().count();
    let two = with(profiles.len().min(2), 0);
    if length(&two) <= ROOM || profiles.is_empty() {
        return two;
    }
    let one = with(1, 0);
    match length(&one).saturating_sub(ROOM) {
        0 => one,
        cut => with(1, cut),
    }
}

fn without_dot(s: String) -> String {
    s.strip_suffix('.').map(String::from).unwrap_or(s)
}

/// Puts a change into words. All that it says comes from the keys before and after it.
struct Teller<'a> {
    view: &'a KeysView,
    after: &'a KeysView,
    /// It is about one profile, so none is named.
    one: bool,
    /// It writes lines, which are cut at their end, and not sentences.
    lines: bool,
}

impl Teller<'_> {
    fn in_view<'a>(view: &'a KeysView, shown: &str) -> Option<&'a Loaded> {
        let p = view.profiles.iter().find(|p| p.shown == shown)?;
        p.keys.as_ref().ok()
    }

    fn after_in(&self, shown: &str) -> Option<&Loaded> {
        Self::in_view(self.after, shown)
    }

    /// ` in Iron Wrath`. Nothing when it is so in every profile.
    fn at(&self, profiles: &[String]) -> String {
        let all = self.view.profiles.iter().filter(|p| p.keys.is_ok()).count();
        if self.one || profiles.is_empty() || profiles.len() == all {
            String::new()
        } else {
            format!(" in {}", listed(profiles.iter().cloned()))
        }
    }

    /// The same at the end of a whole sentence or line. A line names only as many as it has room for.
    fn with_place(&self, profiles: &[String], write: impl Fn(&str) -> String) -> String {
        let at = self.at(profiles);
        if self.lines && !at.is_empty() {
            about(profiles, |who| write(&format!(" in {who}")))
        } else {
            write(&at)
        }
    }

    /// A sentence for each function and its new key.
    fn moves<'a>(&self, moved: impl Iterator<Item = &'a Moved>) -> Vec<String> {
        let moved: Vec<&Moved> = moved.collect();
        let mut out = Vec::new();
        for f in &FUNCTIONS {
            let mut groups: Vec<(&Option<Name>, Vec<String>)> = Vec::new();
            for m in moved.iter().filter(|m| m.function == f) {
                let i = groups.iter().position(|g| *g.0 == m.to).unwrap_or_else(|| {
                    groups.push((&m.to, Vec::new()));
                    groups.len() - 1
                });
                groups[i].1.extend(m.profile.clone());
            }
            let with = KeysPage::with(self.view, f).count();
            let everywhere = groups.len() == 1 && groups[0].1.len() == with;
            let nowhere = groups.iter().all(|g| g.1.is_empty());
            for (to, profiles) in groups {
                let to = match to {
                    Some(k) => format!("{} {}", verb(f, "gets", "get"), key_name(k)),
                    None => format!("{} no key", verb(f, "has", "have")),
                };
                let at = if everywhere || self.one {
                    String::new()
                } else if nowhere {
                    " for all profiles; the keys in your profiles stay as they are".into()
                } else if profiles.is_empty() {
                    " for all other profiles".into()
                } else {
                    self.at(&profiles)
                };
                out.push(format!("{} then {to}{at}.", capital(&the(f))));
            }
        }
        out
    }

    /// The use has another key in this profile.
    fn has_another_key(&self, u: &Use) -> bool {
        let keys = self
            .after_in(&u.profile)
            .map(|k| k.binds.keys_of(&u.action));
        keys.is_some_and(|k| k.iter().any(|k| **k != u.key))
    }

    /// What was under a function of ours already, and stays without the key: the new choice needs leave for
    /// that too.
    fn under(
        &self,
        scope: &Scope,
        keys: &[(&'static Function, Option<Input>)],
        does: &Difference,
    ) -> Vec<String> {
        let (mut none, mut other) = (Vec::new(), Vec::new());
        for (p, k) in self.after.in_scope(scope) {
            for (f, key) in keys
                .iter()
                .filter_map(|(f, k)| Some((f, Name::from((*k)?))))
            {
                let row = k.row(f).filter(|r| r.key.as_ref() == Some(&key));
                let counts = |r: &&Row| match r.from {
                    Some(From::All) => !self.one,
                    Some(From::Own) => self.one,
                    _ => false,
                };
                let Some(action) = row.filter(counts).and_then(|r| r.under.clone()) else {
                    continue;
                };
                if does
                    .lost
                    .iter()
                    .any(|u| u.profile == p.shown && u.key == key)
                {
                    continue;
                }
                let u = Use::new(&p.shown, &key, &action);
                if self.has_another_key(&u) {
                    other.push(format!(
                        "{} stays without {}.",
                        use_name(&u),
                        key_name(&u.key)
                    ));
                } else {
                    none.push(use_name(&u));
                }
            }
        }
        other.sort();
        other.dedup();
        none.sort();
        none.dedup();
        let mut out = Vec::new();
        if !none.is_empty() {
            let stay = if none.len() == 1 { "stays" } else { "stay" };
            out.push(format!("{} {stay} without a key.", listed(none)));
        }
        out.extend(other);
        out
    }

    /// The uses that lose another key than `but`, a sentence for each.
    fn others(&self, does: &Difference, but: &Name) -> Vec<String> {
        let mut out = Vec::new();
        for (kind, uses) in [&does.lost, &does.hidden, &does.shared]
            .into_iter()
            .enumerate()
        {
            for (u, profiles) in grouped(uses.iter().filter(|u| u.key != *but)) {
                let (name, key) = (use_name(u), key_name(&u.key));
                out.push(self.with_place(&profiles, |at| match kind {
                    0 => format!("{name} then loses {key}{at}."),
                    1 => format!("The game then no longer sees {key} for {name}{at}."),
                    _ if self.lines => format!("The game sees {key} too, for {name}{at}."),
                    _ => format!(
                        "The game sees {key} too: each press takes a picture and does {name}{at}."
                    ),
                }));
            }
        }
        out
    }

    /// The uses that have their key again.
    fn back(&self, uses: &[Use]) -> Vec<String> {
        let line = |(u, profiles): (&Use, Vec<String>)| {
            let (key, name) = (key_name(&u.key), use_name(u));
            self.with_place(&profiles, |at| {
                format!("{key} is free for {name} again{at}.")
            })
        };
        grouped(uses.iter()).into_iter().map(line).collect()
    }

    /// The key that the profile chose for a function, when it did not get it.
    fn wanted_itself(&self, profile: Option<&str>, f: &Function) -> Option<String> {
        let row = Self::in_view(self.view, profile?)?.row(f)?;
        let wanted = row.wanted.as_ref().filter(|w| is_own(w.from))?;
        Some(key_name(&wanted.key))
    }

    /// The uses that the key has in the game and in packs: whose they are, for the lines above the question.
    /// Returns what becomes of them.
    fn of_the_game(
        &self,
        f: &'static Function,
        key: Input,
        uses: &[&Use],
        lines: &mut Vec<String>,
        text: &mut Vec<String>,
    ) -> String {
        let shown = key.shown();
        let first = uses[0];
        let same = uses.iter().all(|u| u.action == first.action);
        let everywhere = self.one || uses.len() == self.count(f);
        if same && everywhere {
            text.push(match first.pad_order {
                true => format!(
                    "{shown} carries an order of the controller: {}.",
                    use_name(first)
                ),
                false => names::whose(key, first.action.as_str()),
            });
        } else {
            text.push(format!(
                "{shown} has another use in {} of your {} profiles.",
                uses.len(),
                self.view.profiles.len()
            ));
            lines.extend(
                uses.iter()
                    .map(|u| format!("{}: {}", u.profile, use_name(u))),
            );
        }
        let name = use_name(first);
        let another = uses.iter().filter(|u| self.has_another_key(u)).count();
        if f.section == Section::Window {
            if f.action == SCREENSHOT {
                let does = if same { name } else { "its other use".into() };
                format!("The game sees {shown} too: each press takes a picture and does {does}.")
            } else {
                format!("The game then no longer sees {shown}. Its own key setting stays as it is.")
            }
        } else if !same {
            "Those uses then lose the key.".into()
        } else if first.pad_order {
            "That order then no longer works on the controller.".into()
        } else if another == uses.len() {
            format!("{name} then keeps only its other key.")
        } else if another > 0 {
            format!("{name} then loses the key.")
        } else if names::of(first.action.as_str()).is_some() {
            format!("{name} then has no key until you give it one in the game's Options.")
        } else {
            format!("{name} then has no key.")
        }
    }

    /// How many profiles have the function.
    fn count(&self, f: &Function) -> usize {
        if f.section == Section::Window {
            return self.view.profiles.iter().filter(|p| p.keys.is_ok()).count();
        }
        KeysPage::with(self.view, f).count()
    }
}

/// The uses with the same key and action together, with their profiles.
fn grouped<'a>(uses: impl Iterator<Item = &'a Use>) -> Vec<(&'a Use, Vec<String>)> {
    let mut out: Vec<(&Use, Vec<String>)> = Vec::new();
    for u in uses {
        match out
            .iter_mut()
            .find(|(o, _)| (&o.key, &o.action) == (&u.key, &u.action))
        {
            Some((_, all)) => all.push(u.profile.clone()),
            None => out.push((u, vec![u.profile.clone()])),
        }
    }
    out
}

fn use_name(u: &Use) -> String {
    if u.pad_order {
        order_name(&u.action)
    } else {
        action_name(&u.action)
    }
}

impl KeysPage {
    /// A function waits for its key: the page gets no other input.
    pub fn waits(&self) -> bool {
        self.wait.is_some()
    }

    /// The function waits from now on. Not when its key cannot be changed, or while a save goes on.
    pub fn start(&mut self, f: &'static Function) {
        if self.saving.is_none() && self.shown(f).state != KeyState::Off {
            self.wait = Some(Wait { f, why: None });
        }
    }

    /// The wait is over, and nothing changes.
    pub fn stop(&mut self) {
        self.wait = None;
    }

    /// Asks for another key instead of the one of the question.
    pub fn again(&mut self) {
        if let Some(a) = self.asked.take() {
            self.start(a.f);
        }
    }

    /// The save that the player said yes to.
    pub fn yes(&mut self) -> Option<KeySave> {
        let a = self.asked.clone()?;
        self.saving = Some(a.what);
        Some(a.save)
    }

    /// A key, a mouse button or the wheel, while a function waits.
    pub fn press(&mut self, p: Pressed) -> Answer {
        let (Some(wait), Some(view)) = (&mut self.wait, &self.view) else {
            return Answer::Over;
        };
        let f = wait.f;
        let key = match p {
            Pressed::Input(Input::Key(Key::Escape) | Input::Mouse(0)) => {
                self.wait = None;
                return Answer::Over;
            }
            Pressed::Input(key) => key,
            Pressed::Windows | Pressed::Unknown => {
                let why = if p == Pressed::Windows {
                    "The Windows key belongs to your system. Press another key."
                } else {
                    "The game does not know this key. Press another key."
                };
                wait.why = Some(why.into());
                return Answer::Waits;
            }
        };
        let uses = view.uses(&self.scope, f, key);
        if let Some(why) = uses.refused {
            wait.why = Some(why);
            return Answer::Waits;
        }
        self.wait = None;
        if uses.current {
            return Answer::Over;
        }
        let answer = self.asks(f, key);
        if let Answer::Save(_) = answer {
            self.saving = self.asked.as_ref().map(|a| a.what.clone());
        }
        answer
    }

    /// What is known in the scope: in the chosen profile, or for all profiles.
    fn known<'a>(&self, view: &'a KeysView) -> Option<&'a Loaded> {
        match &self.scope {
            Scope::All => Some(&view.for_all),
            Scope::Profile(name) => {
                let p = view.profiles.iter().find(|p| p.name == *name)?;
                p.keys.as_ref().ok()
            }
        }
    }

    /// `f` is to get `key`: that is saved at once when nobody else has anything of it. Else the dialog says
    /// what it does, and all of that is the difference between the keys now and after it.
    fn asks(&mut self, f: &'static Function, key: Input) -> Answer {
        let Some(view) = &self.view else {
            return Answer::Over;
        };
        let (name, shown) = (Name::from(key), key.shown());
        let mut out = Question {
            title: format!("{} IS IN USE", shown.to_uppercase()),
            text: String::new(),
            lines: Vec::new(),
            use_it: Some(format!("USE {} HERE", shown.to_uppercase())),
        };
        let is_window = f.section == Section::Window;
        let of_window = view
            .window
            .iter()
            .find(|(w, k)| *w != f && k.map(Input::Key) == Some(key));
        let of_window = of_window.map(|w| w.0);
        // Who has the key now, in the profiles where it can change.
        let everywhere = Scope::All;
        let scope = if is_window { &everywhere } else { &self.scope };
        let one = *scope != Scope::All;
        let known = if is_window {
            Some(&view.for_all)
        } else {
            self.known(view)
        };
        let mut holds: Vec<(&'static Function, Vec<String>)> = Vec::new();
        for (p, k) in view.in_scope(scope) {
            let counts = is_window || k.row(f).is_some_and(|r| r.exists);
            if let Some(o) = k.holder(&name).filter(|o| *o != f && counts) {
                add(&mut holds, o, p.shown.clone());
            }
        }
        let for_all = known.and_then(|k| k.holder(&name)).filter(|o| *o != f);
        if let Some(w) = of_window.filter(|_| !is_window) {
            out.text = format!(
                "{shown} is the key of {}, in every profile. Change that on the page Window first.",
                the(w)
            );
            out.use_it = None;
        } else if is_window && (for_all.is_some() || !holds.is_empty()) {
            holds.retain(|(o, _)| Some(*o) != for_all);
            let first = for_all.map(|o| format!("of {}", the(o)));
            let all = first.into_iter().chain(holds.iter().map(of_in));
            out.text = format!("{shown} is the key {}. Change that first.", listed(all));
            out.use_it = None;
        }
        if out.use_it.is_none() {
            let save = KeySave {
                changes: Vec::new(),
                told: None,
            };
            self.asked = Some(Asked {
                f,
                key,
                save,
                what: String::new(),
            });
            return Answer::Ask(out);
        }

        let other = if is_window { of_window } else { for_all };
        // The key that it really has: the one that was chosen can be in use elsewhere.
        let has = match known.and_then(|k| k.row(f)) {
            Some(row) => row
                .key
                .as_ref()
                .and_then(|k| Input::from_ini_name(k.as_str())),
            None => self.input(f),
        };
        let old = other.and_then(|o| has.filter(|k| o.refusal(*k).is_none()));
        let mut keys = vec![(f, Some(key))];
        keys.extend(other.map(|o| (o, old)));
        let (changes, after) = view.give(&self.scope, &keys);
        let does = view.difference(&after);
        let t = Teller {
            view,
            after: &after,
            one,
            lines: false,
        };

        let is_f = |m: &&Moved| m.function == f && m.to.as_ref() == Some(&name);
        let of_other = |m: &&Moved| Some(m.function) == other;
        let moves = t.moves(does.moved.iter().filter(|m| !is_f(m) && !of_other(m)));
        // Where another function has the key, and has it afterwards too.
        let mut stays: Vec<(&'static Function, Vec<String>)> = Vec::new();
        let mut loses = Vec::new();
        for (o, profiles) in holds {
            for p in profiles {
                let has = t.after_in(&p).and_then(|k| k.holder(&name)) == Some(o);
                if has {
                    add(&mut stays, o, p);
                } else if Some(o) != other {
                    add(&mut loses, o, p);
                }
            }
        }
        let under = t.under(scope, &keys, &does);
        let at_key = |u: &&Use| u.key == name;
        let uses: Vec<&Use> = [&does.lost, &does.hidden, &does.shared]
            .into_iter()
            .flatten()
            .collect();
        let (here, elsewhere): (Vec<&Use>, Vec<&Use>) = uses.into_iter().partition(at_key);

        let mut what = format!("{} {shown}.", f.sentence_name);
        let nothing = other.is_none() && stays.is_empty() && loses.is_empty() && under.is_empty();
        if nothing && here.is_empty() && elsewhere.is_empty() && moves.is_empty() {
            for s in t.back(&does.back) {
                what = format!("{what} {s}");
            }
            let save = KeySave {
                changes,
                told: Some(does),
            };
            self.asked = Some(Asked {
                f,
                key,
                save: save.clone(),
                what,
            });
            return Answer::Save(save);
        }
        if nothing && here.is_empty() {
            out.title = "OTHER KEYS CHANGE TOO".into();
        }

        let mut text = Vec::new();
        let mut question = format!("Use {shown} for {}?", the(f));
        if let Some(o) = other {
            let then = t.moves(does.moved.iter().filter(of_other)).join(" ");
            let ask = if let Some(old) = old {
                out.use_it = Some("SWAP THEM".into());
                what = format!(
                    "{} {shown}, {} {}.",
                    f.sentence_name,
                    o.sentence_name,
                    old.shown()
                );
                "Swap them?"
            } else {
                &question
            };
            text.push(format!("{shown} is the key of {}. {ask} {then}", the(o)));
            question.clear();
        }
        if !loses.is_empty() {
            text.push(format!(
                "{shown} is the key {}.",
                listed(loses.iter().map(of_in))
            ));
        }
        if !stays.is_empty() {
            let of = listed(stays.iter().map(of_in));
            if question.is_empty() {
                text.push(format!("{shown} stays the key {of}."));
            } else {
                text.push(format!("{shown} is the key {of}, and stays it there."));
                question = format!("Use {shown} for {} in the other profiles?", the(f));
            }
        }
        let then = if here.is_empty() {
            String::new()
        } else {
            t.of_the_game(f, key, &here, &mut out.lines, &mut text)
        };
        let ask = [question, then];
        let ask: Vec<&str> = ask
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        text.push(ask.join(" "));
        // One paragraph: a small window has room for few lines.
        let mut also = moves;
        also.extend(under);
        also.extend(t.others(&does, &name));
        also.extend(t.back(&does.back));
        text.push(also.join(" "));
        text.retain(|p| !p.is_empty());
        out.text = text.join("\n\n");
        let save = KeySave {
            changes,
            told: Some(does),
        };
        self.asked = Some(Asked { f, key, save, what });
        Answer::Ask(out)
    }

    /// The function gets no key. `None`: it has none already, or cannot be changed.
    pub fn no_key(&mut self, f: &'static Function) -> Option<KeySave> {
        let shown = self.shown(f);
        let has = self.key(f).is_some() || self.wanted(f).is_some();
        let view = self.view.as_ref()?;
        if self.saving.is_some() || shown.state == KeyState::Off || !has {
            return None;
        }
        self.asked = None;
        let (changes, after) = view.give(&self.scope, &[(f, None)]);
        let does = view.difference(&after);
        // The keys of the window are for all profiles, whichever is chosen.
        let one = f.section != Section::Window && self.scope != Scope::All;
        let t = Teller {
            view,
            after: &after,
            one,
            lines: false,
        };
        // It needs no question: others can only get keys that they wanted.
        let moves = t.moves(does.moved.iter().filter(|m| m.function != f));
        let mut what = format!("{} has no key.", f.sentence_name);
        let others = t.others(&does, &Name::from(""));
        for s in moves.iter().chain(&others).chain(&t.back(&does.back)) {
            what = format!("{what} {s}");
        }
        self.saving = Some(what);
        Some(KeySave {
            changes,
            told: None,
        })
    }

    /// The question before the keys of a page go back to the standard. `Err`: nothing differs, and what
    /// is said about that. `None`: not now.
    pub fn ask_restore(&mut self, page: Page) -> Option<Result<Restore, String>> {
        let view = self.view.as_ref().filter(|_| self.saving.is_none())?;
        let functions = || FUNCTIONS.iter().filter(move |f| f.page == page);
        let n = functions().count();
        // What the profiles chose themselves.
        let own_of = |p: &ProfileKeys| {
            let k = p.keys.as_ref().ok();
            let chose =
                |f: &&Function| k.is_some_and(|k| k.row(f).is_some_and(|r| r.exists) && k.chose(f));
            let change = |f| Change {
                scope: Scope::Profile(p.name.clone()),
                function: f,
                want: Some(Want::AsForAll),
            };
            functions().filter(chose).map(change).collect::<Vec<_>>()
        };
        if let (Scope::Profile(_), Page::Orders) = (&self.scope, page) {
            let p = self.profile()?;
            let now = own_of(p);
            if now.is_empty() {
                return Some(Err(format!("{} has no keys of its own.", p.shown)));
            }
            let (does, save) = Self::does(view, page, true, now);
            let restore = Restore {
                text: format!("{} uses the keys for all profiles again.", p.shown),
                does,
                own: None,
            };
            self.restoring = [save, KeySave::default()];
            return Some(Ok(restore));
        }
        let chosen = |f: &&Function| match f.section {
            Section::Window => view.choices.window.contains_key(f.action),
            Section::Input => view
                .choices
                .all
                .get(f.action)
                .is_some_and(|w| w.want != Want::AsForAll),
        };
        let standard = |f| Change {
            scope: Scope::All,
            function: f,
            want: None,
        };
        let all: Vec<Change> = functions().filter(chosen).map(standard).collect();
        let (does, mut save) = Self::does(view, page, false, all.clone());
        // Choices that do nothing now can do something once the profiles have none: they go back with those.
        if does.lines.is_empty() {
            save = KeySave::default();
        }
        let own: Vec<Change> = match page {
            Page::Orders => view.profiles.iter().flat_map(own_of).collect(),
            Page::Window => Vec::new(),
        };
        let nothing = save.changes.is_empty();
        if nothing && own.is_empty() {
            return Some(Err("These are the standard keys.".into()));
        }
        let text = match (page, nothing) {
            (Page::Window, _) => format!("These {n} keys go back to the standard."),
            (Page::Orders, false) => {
                format!("These {n} keys go back to the standard for all profiles.")
            }
            (Page::Orders, true) => {
                "For all profiles these are the standard keys. Some profiles have keys \
                                     of their own."
                    .into()
            }
        };
        let with_own = (!own.is_empty())
            .then(|| Self::does(view, page, false, all.into_iter().chain(own).collect()));
        let (with_own, ticked) = with_own.unzip();
        let with_own = with_own.map(|d| ("Also in profiles with keys of their own".into(), d));
        self.restoring = [save, ticked.unwrap_or_default()];
        Some(Ok(Restore {
            text,
            does,
            own: with_own,
        }))
    }

    /// What these changes do, a line for each function and each use of the game's. `one`: they are for the
    /// chosen profile. And the save that does that.
    fn does(view: &KeysView, page: Page, one: bool, changes: Vec<Change>) -> (Does, KeySave) {
        let after = view.after(&changes);
        let does = view.difference(&after);
        let t = Teller {
            view,
            after: &after,
            one,
            lines: true,
        };
        let none = || "no key".to_string();
        let key = |k: &Option<Name>| k.as_ref().map_or_else(none, key_name);
        let mut lines = Vec::new();
        for f in &FUNCTIONS {
            let changed = changes.iter().any(|c| c.function == f);
            let moved: Vec<&Moved> = does.moved.iter().filter(|m| m.function == f).collect();
            let line = |head: String, from: &str, to: &Option<Name>, back: bool| {
                let to = key(to);
                let then = if back { "back to" } else { "then" };
                format!("{head}: {from}, {then} {to}")
            };
            if one {
                for m in moved {
                    let mut l = line(f.label.into(), &key(&m.from), &m.to, changed);
                    if let Some(w) = t.wanted_itself(m.profile.as_deref(), f) {
                        l = format!("{l}, instead of {w}");
                    }
                    lines.push(l);
                }
                continue;
            }
            // For all profiles: what the page shows now, and what it is where nothing is in the way.
            let all = moved.iter().find(|m| m.profile.is_none());
            let (from, chosen) = (
                view.for_all(f).map(Name::from),
                after.for_all(f).map(Name::from),
            );
            let to = match f.section {
                Section::Window => chosen.clone(),
                Section::Input => after.for_all.row(f).and_then(|r| r.key.clone()),
            };
            let told = (all.is_some() || from != chosen) && from != to;
            if told {
                let is_standard = to == Some(Input::Key(f.standard[0]).into());
                let mut l = line(f.label.into(), &key(&from), &to, changed && is_standard);
                let window = |k: &Name| {
                    after
                        .window
                        .iter()
                        .any(|(_, w)| w.map(|w| Input::Key(w).into()).as_ref() == Some(k))
                };
                if let Some(k) = chosen.filter(|k| to.as_ref() != Some(k) && window(k)) {
                    l = format!("{l}, because {} is a key of the window", key_name(&k));
                }
                lines.push(l);
            }
            // Where it is another way.
            let mut others: Vec<(&Moved, Vec<String>)> = Vec::new();
            // A profile with a choice of its own is not one of all, also when it goes the same way.
            let is_own = |shown: &String| {
                let p = view.profiles.iter().find(|p| p.shown == *shown);
                p.is_some_and(|p| {
                    let gone = changes
                        .iter()
                        .any(|c| c.function == f && c.scope == Scope::Profile(p.name.clone()));
                    !gone && p.keys.as_ref().is_ok_and(|k| k.chose(f))
                })
            };
            for m in moved {
                let Some(p) = &m.profile else { continue };
                if told && (&m.from, &m.to) == (&from, &to) && !is_own(p) {
                    continue;
                }
                match others
                    .iter_mut()
                    .find(|(o, _)| (&o.from, &o.to) == (&m.from, &m.to))
                {
                    Some((_, all)) => all.push(p.clone()),
                    None => others.push((m, vec![p.clone()])),
                }
            }
            for (m, profiles) in others {
                let from = key(&m.from);
                lines.push(about(&profiles, |who| {
                    line(format!("{} in {who}", f.label), &from, &m.to, false)
                }));
            }
            // Where it had the same key as for all, and does not go with it.
            let stay = view.in_scope(&Scope::All).filter(|(p, k)| {
                let now = t.after_in(&p.shown).and_then(|k| k.row(f));
                told && !is_own(&p.shown)
                    && k.row(f).is_some_and(|r| r.exists && r.key == from)
                    && now.is_some_and(|r| r.key == from)
            });
            let stay: Vec<String> = stay.map(|(p, _)| p.shown.clone()).collect();
            if !stay.is_empty() {
                let what = from.as_ref().map_or("without a key".into(), key_name);
                let verb = verb(f, "stays", "stay");
                lines.push(about(&stay, |who| {
                    format!("{} in {who}: {verb} {what}", f.label)
                }));
            }
        }
        if one && lines.is_empty() {
            let same = changes.iter().map(|c| c.function.label.to_string());
            lines.push(format!("{}: the same key as now", listed(same)));
        }
        lines.extend(
            t.others(&does, &Name::from(""))
                .into_iter()
                .chain(t.back(&does.back))
                .map(without_dot),
        );
        let taken = !does.lost.is_empty();
        let orders = does
            .moved
            .iter()
            .any(|m| m.function.section == Section::Input);
        let tail = match page {
            _ if one => "",
            Page::Orders if taken => "The window's keys are not changed.",
            Page::Orders => "The game's own keys and the window's keys are not changed.",
            Page::Window if orders || !does.hidden.is_empty() => {
                "The game's own key settings stay as they are."
            }
            Page::Window => {
                "The game's own keys and those of the menus and orders are not changed."
            }
        };
        let told = Does {
            lines,
            tail: tail.into(),
        };
        let save = KeySave {
            changes,
            told: Some(does),
        };
        (told, save)
    }

    /// The player said yes. `own`: the box is ticked. `Err`: there is nothing to do, and what is said.
    pub fn restore(&mut self, own: bool) -> Result<KeySave, String> {
        let [without, with] = std::mem::take(&mut self.restoring);
        let save = if own { with } else { without };
        if save.changes.is_empty() {
            return Err("Nothing is changed.".into());
        }
        self.asked = None;
        self.saving = Some(match save.changes[0] {
            Change {
                scope: Scope::Profile(_),
                ..
            } if !own => "the keys for all profiles.".into(),
            _ => "the standard keys.".into(),
        });
        Ok(save)
    }

    /// What is said of keys that a mod reads too, once, when they are saved.
    fn two_things(&self, changes: &[Change]) -> String {
        let mut out = String::new();
        let Some(view) = &self.view else { return out };
        for c in changes {
            let (Some(Want::Key { key, .. }), f) = (&c.want, c.function) else {
                continue;
            };
            if !sees(f) {
                continue;
            }
            let readers = view.uses(&c.scope, f, *key).readers;
            let with = readers
                .into_iter()
                .filter(|(r, _)| r.amber)
                .flat_map(|(_, p)| p);
            let with = listed(with);
            if !with.is_empty() {
                out.push_str(&format!(" In {with}, {} does two things.", key.shown()));
            }
        }
        out
    }

    /// A save ended, and these are the keys now, if nothing newer was read meanwhile. `page`: the page of
    /// Settings that the player sees. Returns what is said, and the next answer when the key has to be asked
    /// about again.
    pub fn saved(
        &mut self,
        how: KeysSaved,
        view: Option<KeysView>,
        page: Option<Page>,
    ) -> (Option<Result<String, String>>, Option<Answer>) {
        let what = self.saving.take().unwrap_or_default();
        let scope = self.scope.clone();
        let asked = self.asked.take();
        if let Some(view) = view {
            self.read(view);
        }
        match (how, asked) {
            (KeysSaved::Yes, asked) => {
                let more = asked.map_or(String::new(), |a| self.two_things(&a.save.changes));
                (Some(Ok(what + &more)), None)
            }
            (KeysSaved::No(why), _) => (Some(Err(why)), None),
            (KeysSaved::Changed, a) => {
                // The same key once more, if it can still be asked for here.
                let again = a.as_ref().filter(|a| {
                    page == Some(a.f.page)
                        && self.scope == scope
                        && self.unreadable().is_none()
                        && self.shown(a.f).state != KeyState::Off
                });
                if let Some((f, key)) = again.map(|a| (a.f, a.key)) {
                    self.start(f);
                    match self.press(Pressed::Input(key)) {
                        Answer::Over => {}
                        answer => return (None, Some(answer)),
                    }
                }
                let what = a.map_or("The keys".into(), |a| format!("The key of {}", the(a.f)));
                let why = format!("{what}: other keys changed meanwhile. Choose again.");
                (Some(Err(why)), None)
            }
        }
    }

    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// What is said while a function waits, and whether it is about a key that cannot be used.
    pub fn waiting(&self) -> Option<(String, bool)> {
        let w = self.wait.as_ref()?;
        Some(match &w.why {
            Some(why) => (why.clone(), true),
            None => (format!("Waiting for a key: {}.", w.f.sentence_name), false),
        })
    }

    /// `Keep Keypad *`, for the button that ends the wait.
    pub fn keep(&self) -> Option<String> {
        let key = self.key(self.wait.as_ref()?.f);
        Some(key.map_or("Keep no key".into(), |k| format!("Keep {k}")))
    }

    /// The help while a function waits.
    pub fn help_waiting(&self, pad: bool) -> Option<(String, Vec<(&'static str, String)>)> {
        let f = self.wait.as_ref()?.f;
        let text = if f.section == Section::Window {
            "Press a key that types nothing, such as F8 or Scroll Lock."
        } else if pad {
            "Press the key on the keyboard, or a mouse button. The buttons of the controller stay \
             as they are."
        } else if f.sentence_name.ends_with(" menu") {
            "Press the key or mouse button you want for this menu."
        } else {
            "Press the key or mouse button you want for this."
        };
        let button = if pad { "B" } else { "Esc" };
        let key = self.key(f);
        let keeps = if key.is_some() {
            "keeps the key you have."
        } else {
            "keeps it without a key."
        };
        let pairs = vec![
            ("NOW", key.unwrap_or_else(|| NO_KEY.into())),
            ("CHANGED YOUR MIND?", format!("{button} {keeps}")),
        ];
        Some((text.into(), pairs))
    }

    pub fn read(&mut self, view: KeysView) {
        // A profile can be gone, or have another name.
        if let Scope::Profile(name) = &self.scope
            && !view.profiles.iter().any(|p| p.name == *name)
        {
            self.scope = Scope::All;
            // What was asked was for that profile alone, not for all of them.
            self.stop();
            self.asked = None;
            self.restoring = Default::default();
        }
        self.view = Some(view);
    }

    pub fn rows(page: Page) -> Vec<KeyRow> {
        let first = (page == Page::Orders).then_some(KeyRow::For);
        let of = FUNCTIONS.iter().filter(|f| f.page == page);
        first.into_iter().chain(of.map(KeyRow::Of)).collect()
    }

    /// Why the player's keys cannot be read.
    pub fn unreadable(&self) -> Option<&str> {
        self.view.as_ref()?.unreadable.as_deref()
    }

    /// All that the keys can be for, and which one it is.
    pub fn scopes(&self) -> (Vec<String>, usize) {
        let profiles = self.view.iter().flat_map(|v| &v.profiles);
        let at = match &self.scope {
            Scope::All => 0,
            Scope::Profile(name) => {
                let at = profiles.clone().position(|p| p.name == *name);
                at.map_or(0, |i| i + 1)
            }
        };
        let shown = profiles.map(|p| p.shown.clone());
        (
            std::iter::once(ALL_PROFILES.into()).chain(shown).collect(),
            at,
        )
    }

    /// Not while a save goes on, which may come back with a question about these.
    pub fn set_scope(&mut self, i: usize) {
        if self.saving.is_some() {
            return;
        }
        let profile = i.checked_sub(1);
        let profile = profile.and_then(|i| self.view.as_ref()?.profiles.get(i));
        self.scope = profile.map_or(Scope::All, |p| Scope::Profile(p.name.clone()));
    }

    /// The chosen profile.
    fn profile(&self) -> Option<&ProfileKeys> {
        let Scope::Profile(name) = &self.scope else {
            return None;
        };
        self.view
            .as_ref()?
            .profiles
            .iter()
            .find(|p| p.name == *name)
    }

    /// The function in the chosen profile, when it is known there.
    fn row(&self, f: &Function) -> Option<&Row> {
        self.profile()?.keys.as_ref().ok()?.row(f)
    }

    /// The key it has: for all profiles, or in the chosen one.
    fn key(&self, f: &'static Function) -> Option<String> {
        match self.row(f) {
            Some(row) => row.key.as_ref().map(key_name),
            None => self.view.as_ref()?.for_all(f).map(|k| k.shown().into()),
        }
    }

    fn input(&self, f: &'static Function) -> Option<Input> {
        match self.row(f) {
            Some(row) => Input::from_ini_name(row.key.as_ref()?.as_str()),
            None => self.view.as_ref()?.for_all(f),
        }
    }

    /// A wish of the player's that is in use in the chosen profile. Our own second standard key is
    /// none.
    fn wanted(&self, f: &Function) -> Option<&Wanted> {
        let row = self.row(f)?;
        let wanted = row.wanted.as_ref()?;
        (wanted.from != From::Standard || row.key.is_none()).then_some(wanted)
    }

    pub fn shown(&self, f: &'static Function) -> Box {
        let Some(view) = &self.view else {
            return Box::new("Reading...", KeyState::Off);
        };
        if self.wait.as_ref().is_some_and(|w| w.f == f) {
            return Box::new("Press a key...", KeyState::Wait);
        }
        if f.section == Section::Input
            && let Some(p) = self.profile()
        {
            match &p.keys {
                Err(_) => return Box::off("Profile not complete"),
                Ok(k) if k.row(f).is_some_and(|r| !r.exists) => {
                    return Box::off("Not in this profile");
                }
                Ok(_) => {}
            }
        }
        let mut out = match self.key(f) {
            Some(key) => Box::new(key, KeyState::Usual),
            None => Box::new(NO_KEY, KeyState::None),
        };
        if !self.not_in(view, f).is_empty() {
            out.state = KeyState::Amber;
        }
        if self.twice(view, f) {
            out.state = KeyState::Amber;
            out.note = "2 uses".into();
        }
        if let Some(w) = self.wanted(f) {
            out.note = format!("{} is in use", key_name(&w.key));
        }
        out
    }

    /// A mod reads the key too, during play.
    fn twice(&self, view: &KeysView, f: &'static Function) -> bool {
        let Some(key) = self.input(f) else {
            return false;
        };
        let readers = view.uses(&self.scope, f, key).readers;
        sees(f) && readers.iter().any(|(r, _)| r.amber)
    }

    /// Every profile that has the function.
    fn with<'a>(
        view: &'a KeysView,
        f: &'a Function,
    ) -> impl Iterator<Item = (&'a ProfileKeys, &'a Row)> {
        let row = |p: &'a ProfileKeys| Some((p, p.keys.as_ref().ok()?.row(f)?));
        view.profiles
            .iter()
            .filter_map(row)
            .filter(|(_, r)| r.exists)
    }

    /// The profiles where the key for all profiles is in use by something else, a line for each.
    fn not_in(&self, view: &KeysView, f: &'static Function) -> Vec<String> {
        let (Scope::All, Some(all)) = (&self.scope, view.for_all(f)) else {
            return Vec::new();
        };
        let line = |(p, r): (&ProfileKeys, &Row)| {
            let w = r.wanted.as_ref()?;
            if is_own(w.from) || r.from.is_some_and(is_own) || w.key != all.into() {
                return None;
            }
            let key = all.shown();
            let uses = match &w.by {
                By::Use(a) => format!("{key} is {} there", action_name(a)),
                By::Function(o) => format!("{key} is the key of {} there", the(o)),
                By::Window => format!("{key} is a key of the window"),
            };
            let now = match &r.key {
                Some(k) => format!("{} on {}", verb(f, "is", "are"), key_name(k)),
                None => format!("{} no key", verb(f, "has", "have")),
            };
            Some(format!("{}: {uses}; {} {now}.", p.shown, the(f)))
        };
        Self::with(view, f).filter_map(line).collect()
    }

    /// The profiles with a key of their own, a line for each.
    fn own_keys(view: &KeysView, f: &'static Function) -> Vec<String> {
        let line = |(p, r): (&ProfileKeys, &Row)| {
            let own = r.wanted.as_ref().filter(|w| is_own(w.from));
            let what = match (own, r.from, &r.key) {
                (Some(w), ..) => format!("{}, which is in use there", key_name(&w.key)),
                (None, Some(from), Some(k)) if is_own(from) => key_name(k),
                // For all profiles it has one.
                (None, ..) if r.off && p.keys.as_ref().is_ok_and(|k| k.chose(f)) => "no key".into(),
                _ => return None,
            };
            Some(format!("{}: {what}", p.shown))
        };
        Self::with(view, f).filter_map(line).collect()
    }

    /// What else the key does.
    fn also(&self, view: &KeysView, f: &'static Function) -> Vec<String> {
        let Some(key) = self.input(f) else {
            return Vec::new();
        };
        let mut says: Vec<String> = Vec::new();
        let mut readers = view.uses(&self.scope, f, key).readers;
        readers.sort_by_key(|(r, _)| !r.amber);
        for (r, _) in readers {
            let s = r.says(key);
            if !says.contains(&s) {
                says.push(s);
            }
        }
        says
    }

    /// What the standard key of a function of the window does, when the window leaves it to the game.
    fn set_free(&self, view: &KeysView, f: &'static Function) -> Option<String> {
        let standard = Input::Key(f.standard[0]);
        let taken = view
            .window
            .iter()
            .any(|w| w.1.map(Input::Key) == Some(standard));
        // The game sees the screenshot's key at all times.
        if f.section != Section::Window || f.action == SCREENSHOT || taken {
            return None;
        }
        let mut out = vec![format!("{} goes to the game again.", standard.shown())];
        let uses = view.uses(&Scope::All, f, standard);
        out.extend(
            uses.readers
                .iter()
                .filter(|(r, _)| r.amber)
                .map(|(r, _)| r.says(standard)),
        );
        Some(out.join(" "))
    }

    /// The name of the key that a function of the window has, for a sentence elsewhere.
    pub fn of_window(&self, action: &str) -> Option<&'static str> {
        let f = FUNCTIONS.iter().find(|f| f.action == action)?;
        match &self.view {
            Some(view) => view.for_all(f).map(|k| k.shown()),
            None => Some(f.standard[0].shown()),
        }
    }

    /// The small heads and values in the help of a function.
    pub fn pairs(&self, f: &'static Function) -> Vec<(&'static str, String)> {
        let mut out = vec![("STANDARD KEY", standard(f))];
        // The pad gives orders with one button only where the squad orders are. The team can then be
        // called back too, which vanilla knows as well.
        let quick = FUNCTIONS
            .iter()
            .find(|f| f.action == rs3_pad::layout::SMART_COMMAND_ACTION);
        let orders = quick.and_then(|f| self.row(f)).is_none_or(|r| r.exists);
        if let Some(does) = gesture(f.action).filter(|_| orders) {
            out.push(("ON A CONTROLLER", does.into()));
        }
        let Some(view) = &self.view else {
            return out;
        };
        let mut says = if sees(f) {
            self.also(view, f)
        } else {
            Vec::new()
        };
        let more = says.len().saturating_sub(ALSO);
        says.truncate(ALSO);
        if more > 0 {
            says.push(format!("And {more} more, not during normal play."));
        }
        if !says.is_empty() {
            out.push(("ALSO DOES", says.join("\n")));
        }
        if let Some(free) = self.set_free(view, f) {
            out.push(("SET FREE", free));
        }
        if self.input(f).is_some_and(needs_num_lock) {
            out.push(("NEEDS", "Num Lock on".into()));
        }
        if self.scope == Scope::All {
            let lines = [
                ("OWN KEYS", Self::own_keys(view, f)),
                ("NOT IN", self.not_in(view, f)),
            ];
            let lines = lines.into_iter().filter(|(_, l)| !l.is_empty());
            out.extend(lines.map(|(head, l)| (head, l.join("\n"))));
        } else if let Some(row) = self.row(f) {
            if let Some(w) = self.wanted(f) {
                let key = key_name(&w.key);
                let set = if w.set_in_game {
                    ", set in the game"
                } else {
                    ""
                };
                let again = if w.by == By::Window {
                    String::new()
                } else {
                    format!(" Press {key} here again to take it.")
                };
                out.push((
                    "WANTED",
                    format!("{key}. {} has it{set}.{again}", has_it(&w.by)),
                ));
            }
            if row.exists && self.known(view).is_some_and(|k| k.chose(f)) {
                let all = view.for_all(f);
                out.push(("ALL PROFILES", all.map_or(NO_KEY, |k| k.shown()).into()));
            }
        }
        out
    }
}
