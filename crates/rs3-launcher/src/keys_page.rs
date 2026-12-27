//! The pages of the keys in Settings: what each row shows, and what is told about it. The keys were
//! worked out as the next start of each profile does it. No window and no files here.

use rs3_launch::keys::choices::{Change, Scope, Want};
use rs3_launch::keys::functions::{FUNCTIONS, SCREENSHOT};
use rs3_launch::keys::ini::Name;
use rs3_launch::keys::names;
use rs3_launch::keys::plan::{By, From, Row, Wanted};
use rs3_launch::keys::view::{KeysView, ProfileKeys, Uses};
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

/// A change of a key, and what the key was used for when the player asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySave {
    pub change: Change,
    /// `None`: the change takes nothing from anybody.
    pub seen: Option<Uses>,
}

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeysSaved {
    Yes,
    /// Not, and why.
    No(String),
    /// A key is used for something else than what the player was told. Nothing is saved.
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
    saves: Vec<KeySave>,
    /// What is said when it is saved.
    what: String,
}

/// What comes of a key that the player pressed.
pub(crate) enum Answer {
    /// The wait goes on.
    Waits,
    /// It is over, and nothing changes.
    Over,
    Save(Vec<KeySave>),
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
    /// What changes, a line for each function.
    pub lines: Vec<String>,
    /// A box to tick: also what profiles chose for themselves.
    pub own: Option<String>,
    pub tail: String,
}

pub(crate) struct KeysPage {
    /// `None`: they were not read yet.
    view: Option<KeysView>,
    scope: Scope,
    wait: Option<Wait>,
    asked: Option<Asked>,
    /// What goes back to the standard after a yes: always, and with the box ticked.
    restoring: (Vec<Change>, Vec<Change>),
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
            restoring: (Vec::new(), Vec::new()),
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

    /// The saves that the player said yes to.
    pub fn yes(&mut self) -> Vec<KeySave> {
        let Some(a) = self.asked.clone() else {
            return Vec::new();
        };
        self.saving = Some(a.what);
        a.saves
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
        let what = format!("{} {}.", f.sentence_name, key.shown());
        let mine = self.save(f, key, &uses);
        let free = uses.is_free();
        let mut asked = Asked {
            f,
            key,
            saves: vec![mine],
            what,
        };
        if free {
            self.asked = Some(asked);
            return Answer::Save(self.yes());
        }
        let question = self.question(&mut asked, &uses);
        self.asked = Some(asked);
        Answer::Ask(question)
    }

    /// `f` gets `key`, and what was seen on it loses it.
    fn save(&self, f: &'static Function, key: Input, uses: &Uses) -> KeySave {
        // The game never loses a key to the window: it only does not hear it.
        let over = match f.section {
            Section::Input => uses.over(),
            Section::Window => Vec::new(),
        };
        KeySave {
            change: self.change(f, Want::Key { key, over }),
            seen: Some(uses.clone()),
        }
    }

    fn change(&self, f: &'static Function, want: Want) -> Change {
        Change {
            scope: match f.section {
                Section::Input => self.scope.clone(),
                Section::Window => Scope::All,
            },
            function: f,
            want: Some(want),
        }
    }

    /// The dialog for a key in use, and what else its first button saves.
    fn question(&self, asked: &mut Asked, uses: &Uses) -> Question {
        let (f, key) = (asked.f, asked.key.shown());
        let mut out = Question {
            title: format!("{} IS IN USE", key.to_uppercase()),
            text: String::new(),
            lines: Vec::new(),
            use_it: Some(format!("USE {} HERE", key.to_uppercase())),
        };
        let is_window = f.section == Section::Window;
        if let Some(w) = uses.window.filter(|_| !is_window) {
            out.text = format!(
                "{key} is the key of {}, in every profile. Change that on the page Window first.",
                the(w)
            );
            out.use_it = None;
            return out;
        }
        let of = |o: &(String, &'static Function)| {
            let all = self.view.as_ref().and_then(|v| v.for_all(o.1));
            self.scope == Scope::All && all != Some(asked.key)
        };
        // Only in some profiles, which have a key of their own there.
        let (elsewhere, here): (Vec<_>, Vec<_>) = uses.ours.iter().partition(|o| of(o));
        let ours = here.first().map(|o| o.1).or(uses.for_all);
        let other = uses.window.or(ours);
        if is_window && let Some(o) = ours.or(elsewhere.first().map(|e| e.1)) {
            let only = if ours.is_none() {
                format!(" in {}", listed(elsewhere.iter().map(|e| e.0.clone())))
            } else {
                String::new()
            };
            out.text = format!("{key} is the key of {}{only}. Change that first.", the(o));
            out.use_it = None;
            return out;
        }
        let mut text = Vec::new();
        let mut under: Vec<Name> = Vec::new();
        if let Some(o) = other {
            let old = self.input(f).filter(|k| o.refusal(*k).is_none());
            let is = format!("{key} is the key of {}.", the(o));
            match old {
                Some(old) => {
                    let seen = self.view.as_ref().map(|v| v.uses(&self.scope, o, old));
                    let seen = seen.unwrap_or_default();
                    under.extend(seen.game.iter().map(|u| u.action.clone()));
                    asked.saves.push(self.save(o, old, &seen));
                    asked.what = format!(
                        "{} {key}, {} {}.",
                        f.sentence_name,
                        o.sentence_name,
                        old.shown()
                    );
                    let then = format!(
                        "{} then {} {}.",
                        capital(&the(o)),
                        verb(o, "gets", "get"),
                        old.shown()
                    );
                    text.push(format!("{is} Swap them? {then}"));
                    out.use_it = Some("SWAP THEM".into());
                }
                None => {
                    asked.saves.push(KeySave {
                        change: self.change(o, Want::NoKey),
                        seen: None,
                    });
                    let then = format!(
                        "{} then {} no key.",
                        capital(&the(o)),
                        verb(o, "has", "have")
                    );
                    text.push(format!("{is} Use {key} for {}? {then}", the(f)));
                }
            }
        }
        if !elsewhere.is_empty() {
            let one = |o: &'static Function| {
                let with = elsewhere.iter().filter(|e| e.1 == o).map(|e| e.0.clone());
                format!("of {} in {}", the(o), listed(with))
            };
            let what = listed(elsewhere.iter().map(|e| one(e.1)));
            text.push(format!("{key} is the key {what}, and stays it there."));
            if other.is_none() {
                text.push(format!("Use {key} for {} in the other profiles?", the(f)));
            }
        }
        // What the game has on the key is under one of ours already, or loses the key now.
        let has_ours = |p: &str| uses.ours.iter().any(|o| o.0 == p);
        let (covered, open): (Vec<_>, Vec<_>) =
            uses.game.iter().partition(|u| has_ours(&u.profile));
        if other.is_some() {
            under.extend(covered.iter().map(|u| u.action.clone()));
        }
        if !under.is_empty() {
            let one = under.iter().all(|u| *u == under[0]);
            let stay = if one { "stays" } else { "stay" };
            let names = listed(under.iter().map(action_name));
            text.push(format!("{names} {stay} without a key."));
        }
        if !open.is_empty() {
            self.of_the_game(&mut out, &mut text, asked, &open, other.is_some());
        }
        out.text = text.join("\n\n");
        out
    }

    /// The part of the question about the uses of the game and of packs.
    fn of_the_game(
        &self,
        out: &mut Question,
        text: &mut Vec<String>,
        asked: &Asked,
        uses: &[&rs3_launch::keys::view::Use],
        told: bool,
    ) {
        let (f, key) = (asked.f, asked.key.shown());
        let first = &uses[0].action;
        let same = uses.iter().all(|u| u.action == *first);
        let profiles = self.view.as_ref().map_or(0, |v| v.profiles.len());
        let name = if uses[0].pad_order {
            order_name(first)
        } else {
            action_name(first)
        };
        let everywhere = self.scope != Scope::All || uses.len() == self.count(f);
        if same && everywhere {
            text.push(match uses[0].pad_order {
                true => format!("{key} carries an order of the controller: {name}."),
                false => names::whose(asked.key, first.as_str()),
            });
        } else {
            text.push(format!(
                "{key} has another use in {} of your {profiles} profiles.",
                uses.len()
            ));
            out.lines.extend(uses.iter().map(|u| {
                let name = if u.pad_order {
                    order_name(&u.action)
                } else {
                    action_name(&u.action)
                };
                format!("{}: {name}", u.profile)
            }));
        }
        let then = if f.section == Section::Window {
            if f.action == SCREENSHOT {
                let does = if same { name } else { "its other use".into() };
                format!("The game sees {key} too: each press takes a picture and does {does}.")
            } else {
                format!("The game then no longer sees {key}. Its own key setting stays as it is.")
            }
        } else if !same {
            "Those uses then lose the key.".into()
        } else if uses[0].pad_order {
            "That order then no longer works on the controller.".into()
        } else if self.has_another_key(first) {
            format!("{name} then keeps only its other key.")
        } else if names::of(first.as_str()).is_some() {
            format!("{name} then has no key until you give it one in the game's Options.")
        } else {
            format!("{name} then has no key.")
        };
        text.push(if told {
            then
        } else {
            format!("Use {key} for {}? {then}", the(f))
        });
    }

    /// The use of the game has a second key wherever it is about to lose one.
    fn has_another_key(&self, action: &Name) -> bool {
        let Some(view) = &self.view else { return false };
        let counts = |p: &&ProfileKeys| match &self.scope {
            Scope::All => true,
            Scope::Profile(name) => p.name == *name,
        };
        let mut keys = view
            .profiles
            .iter()
            .filter(counts)
            .filter_map(|p| p.keys.as_ref().ok());
        keys.all(|k| k.base.keys_of(action).len() != 1)
    }

    /// How many profiles have the function.
    fn count(&self, f: &Function) -> usize {
        let Some(view) = &self.view else { return 0 };
        if f.section == Section::Window {
            return view.profiles.iter().filter(|p| p.keys.is_ok()).count();
        }
        Self::with(view, f).count()
    }

    /// The function gets no key. `None`: it has none already, or cannot be changed.
    pub fn no_key(&mut self, f: &'static Function) -> Option<Vec<KeySave>> {
        let shown = self.shown(f);
        let has = self.key(f).is_some() || self.wanted(f).is_some();
        if self.saving.is_some() || shown.state == KeyState::Off || !has {
            return None;
        }
        self.asked = None;
        self.saving = Some(format!("{} has no key.", f.sentence_name));
        Some(vec![KeySave {
            change: self.change(f, Want::NoKey),
            seen: None,
        }])
    }

    /// The profile chose something for this function itself.
    fn chose(view: &KeysView, row: &Row) -> bool {
        let f = row.function;
        row.wanted.as_ref().is_some_and(|w| is_own(w.from))
            || row.from.is_some_and(is_own)
            || (row.off && view.for_all(f).is_some())
    }

    /// The question before the keys of a page go back to the standard. `Err`: nothing differs, and what
    /// is said about that. `None`: not now.
    pub fn ask_restore(&mut self, page: Page) -> Option<Result<Restore, String>> {
        let view = self.view.as_ref().filter(|_| self.saving.is_none())?;
        let functions = || FUNCTIONS.iter().filter(move |f| f.page == page);
        let n = functions().count();
        let (mut now, mut own) = (Vec::new(), Vec::new());
        let mut lines = Vec::new();
        let back = |f: &Function, from: Option<String>, to: Option<Input>| {
            let from = from.unwrap_or_else(|| "no key".into());
            let to = to.map_or("no key", |k| k.shown());
            format!("{}: {from}, back to {to}", f.label)
        };
        if let (Scope::Profile(name), Page::Orders) = (&self.scope, page) {
            for f in functions() {
                let Some(row) = self.row(f).filter(|r| r.exists && Self::chose(view, r)) else {
                    continue;
                };
                let (key, all) = (row.key.as_ref().map(key_name), view.for_all(f));
                lines.push(match &row.wanted {
                    Some(w) if is_own(w.from) => {
                        format!("{}, instead of {}", back(f, key, all), key_name(&w.key))
                    }
                    _ => back(f, key, all),
                });
                now.push(Change {
                    scope: Scope::Profile(name.clone()),
                    function: f,
                    want: Some(Want::AsForAll),
                });
            }
            let shown = self.profile().map_or(name, |p| &p.shown).clone();
            if now.is_empty() {
                return Some(Err(format!("{shown} has no keys of its own.")));
            }
            self.restoring = (now, own);
            return Some(Ok(Restore {
                text: format!("{shown} uses the keys for all profiles again."),
                lines,
                own: None,
                tail: String::new(),
            }));
        }
        for f in functions() {
            let (key, standard) = (view.for_all(f), Input::Key(f.standard[0]));
            let over = match view.choices.all.get(f.action).map(|w| &w.want) {
                Some(Want::Key { over, .. }) => over.as_slice(),
                _ => &[],
            };
            if key != Some(standard) {
                lines.push(back(f, key.map(|k| k.shown().into()), Some(standard)));
            } else if !over.is_empty() {
                let names = listed(over.iter().map(|o| action_name(&Name::from(o.as_str()))));
                lines.push(format!(
                    "{}: {} is free for {names} again",
                    f.label,
                    standard.shown()
                ));
            } else {
                continue;
            }
            now.push(Change {
                scope: Scope::All,
                function: f,
                want: None,
            });
        }
        if page == Page::Orders {
            for p in &view.profiles {
                let rows = p.keys.iter().flat_map(|k| &k.rows);
                own.extend(
                    rows.filter(|r| r.exists && Self::chose(view, r))
                        .map(|r| Change {
                            scope: Scope::Profile(p.name.clone()),
                            function: r.function,
                            want: Some(Want::AsForAll),
                        }),
                );
            }
        }
        if now.is_empty() && own.is_empty() {
            return Some(Err("These are the standard keys.".into()));
        }
        let text = match (page, now.is_empty()) {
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
        let tail = match page {
            Page::Orders => "The game's own keys and the window's keys are not changed.",
            Page::Window => {
                "The game's own keys and those of the menus and orders are not changed."
            }
        };
        let has_own = !own.is_empty();
        self.restoring = (now, own);
        Some(Ok(Restore {
            text,
            lines,
            own: has_own.then(|| "Also in profiles with keys of their own".into()),
            tail: tail.into(),
        }))
    }

    /// The player said yes. `own`: the box is ticked. `Err`: there is nothing to do, and what is said.
    pub fn restore(&mut self, own: bool) -> Result<Vec<KeySave>, String> {
        let (mut changes, more) = std::mem::take(&mut self.restoring);
        if own {
            changes.extend(more);
        }
        if changes.is_empty() {
            return Err("Nothing is changed.".into());
        }
        self.asked = None;
        self.saving = Some(match changes[0] {
            Change {
                scope: Scope::Profile(_),
                ..
            } if !own => "the keys for all profiles.".into(),
            _ => "the standard keys.".into(),
        });
        let save = |change| KeySave { change, seen: None };
        Ok(changes.into_iter().map(save).collect())
    }

    /// What is said of keys that a mod reads too, once, when they are saved.
    fn two_things(&self, saves: &[KeySave]) -> String {
        let mut out = String::new();
        let Some(view) = &self.view else { return out };
        for s in saves {
            let (Some(Want::Key { key, .. }), f) = (&s.change.want, s.change.function) else {
                continue;
            };
            if !sees(f) {
                continue;
            }
            let readers = view.uses(&s.change.scope, f, *key).readers;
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

    /// A save ended, and these are the keys now. Returns what is said, and the next answer when the
    /// key has to be asked about again.
    pub fn saved(
        &mut self,
        how: KeysSaved,
        view: KeysView,
    ) -> (Option<Result<String, String>>, Option<Answer>) {
        let what = self.saving.take().unwrap_or_default();
        self.read(view);
        let asked = self.asked.take();
        match (how, asked) {
            (KeysSaved::Yes, asked) => {
                let more = asked.map_or(String::new(), |a| self.two_things(&a.saves));
                (Some(Ok(what + &more)), None)
            }
            (KeysSaved::No(why), _) => (Some(Err(why)), None),
            (KeysSaved::Changed, Some(a)) => {
                self.start(a.f);
                (None, Some(self.press(Pressed::Input(a.key))))
            }
            (KeysSaved::Changed, None) => (None, None),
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
        let text = if pad {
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
        let quick = FUNCTIONS.iter().find(|f| f.action == rs3_pad::layout::SMART_COMMAND_ACTION);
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
            if row.exists && Self::chose(view, row) {
                let all = view.for_all(f);
                out.push(("ALL PROFILES", all.map_or(NO_KEY, |k| k.shown()).into()));
            }
        }
        out
    }
}
