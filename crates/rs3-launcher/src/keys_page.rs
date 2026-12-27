//! The pages of the keys in Settings: what each row shows, and what is told about it. The keys were
//! worked out as the next start of each profile does it. No window and no files here.

use rs3_launch::keys::choices::Scope;
use rs3_launch::keys::functions::FUNCTIONS;
use rs3_launch::keys::ini::Name;
use rs3_launch::keys::names;
use rs3_launch::keys::plan::{By, From, Row, Wanted};
use rs3_launch::keys::view::{KeysView, ProfileKeys};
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

pub(crate) struct KeysPage {
    /// `None`: they were not read yet.
    view: Option<KeysView>,
    scope: Scope,
}

impl Default for KeysPage {
    fn default() -> Self {
        Self {
            view: None,
            scope: Scope::All,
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
        By::Function(f) => format!("The {}", f.sentence_name),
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

impl KeysPage {
    pub fn read(&mut self, view: KeysView) {
        // A profile can be gone, or have another name.
        if let Scope::Profile(name) = &self.scope
            && !view.profiles.iter().any(|p| p.name == *name)
        {
            self.scope = Scope::All;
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

    pub fn set_scope(&mut self, i: usize) {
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
        f.section == Section::Input && readers.iter().any(|(r, _)| r.amber)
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
                By::Function(o) => format!("{key} is the key of the {} there", o.sentence_name),
                By::Window => format!("{key} is a key of the window"),
            };
            let now = match &r.key {
                Some(k) => format!("is on {}", key_name(k)),
                None => "has no key".into(),
            };
            Some(format!(
                "{}: {uses}; the {} {now}.",
                p.shown, f.sentence_name
            ))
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
                (None, ..) if r.off && view.for_all(f).is_some() => "no key".into(),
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

    /// The small heads and values in the help of a function.
    pub fn pairs(&self, f: &'static Function) -> Vec<(&'static str, String)> {
        let mut out = vec![("STANDARD KEY", standard(f))];
        if let Some(does) = gesture(f.action) {
            out.push(("ON A CONTROLLER", does.into()));
        }
        let Some(view) = &self.view else {
            return out;
        };
        let mut says = self.also(view, f);
        let more = says.len().saturating_sub(ALSO);
        says.truncate(ALSO);
        if more > 0 {
            says.push(format!("And {more} more, not during normal play."));
        }
        if !says.is_empty() {
            out.push(("ALSO DOES", says.join("\n")));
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
            let own = row.wanted.as_ref().is_some_and(|w| is_own(w.from))
                || row.from.is_some_and(is_own)
                || (row.off && view.for_all(f).is_some());
            if own && row.exists {
                let all = view.for_all(f);
                out.push(("ALL PROFILES", all.map_or(NO_KEY, |k| k.shown()).into()));
            }
        }
        out
    }
}
