//! What the launcher shows and asks about the keys: for every profile the keys that its next start would
//! give, and what else uses a key. It runs the same functions as a start, and writes nothing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rs3_pad::Input;
use rs3_pad::layout::OUTER_ACTIONS;

use super::choices::{self, Change, Choices, Scope, Want, Word, Words};
use super::functions::{Function, SCREENSHOT, Section};
use super::ini::{Binds, Name};
use super::plan::{From, Given, Has, Planned, Row, plan};
use super::readers::{self, By, Reader};
use super::start::{Found, Keys, Parts, Place};
use crate::builtin_layers::{Around, preview_layers};
use crate::ini_seed::find_ci;
use crate::modprofile::ModProfile;
use crate::names::Names;

/// All that the pages of the keys need.
#[derive(Debug, Clone)]
pub struct KeysView {
    pub choices: Choices,
    /// Why the player's keys cannot be read. Then there are no profiles, and nothing can be saved.
    pub unreadable: Option<String>,
    /// Vanilla first, in the order of the profile list.
    pub profiles: Vec<ProfileKeys>,
    /// A profile that has every function, no use of the game's and no key of its own: what a choice for all
    /// profiles gives where nothing is in the way.
    pub for_all: Loaded,
    /// The keys of the window's functions.
    pub window: Vec<(&'static Function, Option<rs3_pad::Key>)>,
}

#[derive(Debug, Clone)]
pub struct ProfileKeys {
    pub name: String,
    pub shown: String,
    /// An error: the profile is not complete, and why.
    pub keys: Result<Loaded, String>,
}

#[derive(Debug, Clone, Default)]
pub struct Loaded {
    /// One for each function on the page Menus & orders. Empty when the profile has no `user.ini`.
    pub rows: Vec<Row>,
    /// What the keys do without us.
    pub base: Binds,
    /// What they do after the next start.
    pub binds: Binds,
    /// The mod packages with keys of their own that it plays with.
    pub packages: Vec<&'static str>,
    /// What the keys were worked out from. `None`: there is no `user.ini`.
    source: Option<Source>,
}

#[derive(Debug, Clone)]
struct Source {
    found: Found,
    /// The choices for this profile.
    own: Words,
    parts: Parts,
}

/// Something else that uses a key in a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The profile's shown name.
    pub profile: String,
    pub key: Name,
    pub action: Name,
    /// It carries an order of the controller.
    pub pad_order: bool,
}

impl Use {
    pub fn new(profile: &str, key: &Name, action: &Name) -> Self {
        let pad_order = OUTER_ACTIONS.iter().any(|a| action.as_str().eq_ignore_ascii_case(a));
        Self { profile: profile.into(), key: key.clone(), action: action.clone(), pad_order }
    }
}

/// A function that has another key after a change, or none any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// The profile's shown name. `None`: in [`KeysView::for_all`], or it is a function of the window.
    pub profile: Option<String>,
    pub function: &'static Function,
    pub from: Option<Name>,
    pub to: Option<Name>,
}

/// All that a change makes different at the next start, in every profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Difference {
    pub moved: Vec<Moved>,
    /// Uses that lose their key to a function of ours.
    pub lost: Vec<Use>,
    /// Uses whose key the window keeps from the game now.
    pub hidden: Vec<Use>,
    /// Uses whose key takes a picture too now.
    pub shared: Vec<Use>,
    /// Uses that have their key again.
    pub back: Vec<Use>,
}

/// What is known about a key before a function gets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uses {
    /// The function cannot have it: what to tell the player.
    pub refused: Option<String>,
    /// The function has it already, so there is nothing to save.
    pub current: bool,
    /// Who reads it, whatever it is bound to, with the profiles for a pack's.
    pub readers: Vec<(&'static Reader, Vec<String>)>,
}

/// Works out the keys of every profile. `game`: the game folder and what it does not show.
pub fn all(data: &Path, game: Option<(&Path, &HashSet<String>)>, squad_orders: bool) -> KeysView {
    let choices = match choices::read(data) {
        Ok(c) => c,
        Err(e) => return KeysView::unreadable(e),
    };
    let names = Names::of(data);
    let profile = |name: String| ProfileKeys {
        shown: names.shown(&name),
        keys: load(data, game, squad_orders, &choices, &name),
        name,
    };
    let profiles = ModProfile::list(data).into_iter().map(profile).collect();
    KeysView { profiles, ..KeysView::of(choices) }
}

fn window_of(choices: &Choices) -> Vec<(&'static Function, Option<rs3_pad::Key>)> {
    Keys::Player { own: Words::new(), all: Words::new(), window: choices.window.clone() }.of_window()
}

fn load(
    data: &Path,
    game: Option<(&Path, &HashSet<String>)>,
    squad_orders: bool,
    choices: &Choices,
    name: &str,
) -> Result<Loaded, String> {
    let p = ModProfile::load(data, name)?;
    let overlay = p.overlay_dir(data);
    let with = preview_layers(&p, data, squad_orders, Around { overlay: &overlay, game })?;
    let (nowhere, nothing) = (overlay.join("no game folder"), HashSet::new());
    let (game, hidden) = game.unwrap_or((&nowhere, &nothing));
    let own = if name == "vanilla" { choices.vanilla.clone() } else { p.keys.words(&mut Vec::new())? };
    let keys = Keys::Player { own: own.clone(), all: choices.all.clone(), window: choices.window.clone() };
    let vanilla = ModProfile::vanilla().overlay_dir(data);
    let vanilla = (name != "vanilla").then_some(vanilla.as_path());
    let place = Place { game, layers: &with.layers, overlay: &overlay, vanilla };
    let parts = Parts::new(game, hidden, &with.layers, with.smart_target, with.ect_fix);
    let Some(preview) = place.preview(&keys, parts)? else { return Ok(Loaded::default()) };
    let packages = packages(game, hidden, &with.layers, &p.mod_keyword);
    let mut out = Loaded { packages, source: Some(Source { found: preview.found, own, parts }), ..Loaded::default() };
    out.set(preview.planned);
    Ok(out)
}

/// The packages in the table of readers that a profile plays with: in the folder that all mods share, or in
/// the one of its own mod. What the game folder does not show (`hidden`) is not loaded.
fn packages(game: &Path, hidden: &HashSet<String>, layers: &[PathBuf], keyword: &str) -> Vec<&'static str> {
    let vfs = win_api::Vfs::new(game, game).with_hidden_game(hidden.clone());
    let is_there = |package: &str| {
        let file = format!("{package}.u");
        [&["system", file.as_str()][..], &["Mods", keyword, "System", &file]].into_iter().any(|rel| {
            let has = |root: &Path| find_ci(root, rel).is_some_and(|p| p.is_file());
            layers.iter().any(|l| has(l)) || (has(game) && !vfs.hides_game(&rel.join("/")))
        })
    };
    let mut out: Vec<&'static str> = Vec::new();
    for r in readers::READERS {
        let By::Pack(packages) = r.by else { continue };
        for p in packages {
            if !out.contains(p) && is_there(p) {
                out.push(p);
            }
        }
    }
    out
}

impl Source {
    fn plan(&self, all: &Words, window: &[rs3_pad::Key]) -> Planned {
        plan(&Given {
            binds: &self.found.binds,
            state: self.found.state.as_ref(),
            own: &self.own,
            all,
            has: &|f| self.parts.has(f),
            window,
        })
    }
}

impl Loaded {
    fn set(&mut self, p: Planned) {
        (self.rows, self.base, self.binds) = (p.rows, p.base, p.binds);
    }

    /// The function of ours that has this key.
    pub fn holder(&self, key: &Name) -> Option<&'static Function> {
        self.rows.iter().find(|r| r.key.as_ref() == Some(key)).map(|r| r.function)
    }

    /// The profile chose something for this function itself, in the launcher or in the game.
    pub fn chose(&self, f: &Function) -> bool {
        let from_game = |r: &Row| r.from == Some(From::Game) || r.wanted.as_ref().is_some_and(|w| w.from == From::Game);
        let own = self.source.as_ref().and_then(|s| s.own.get(f.action));
        own.is_some_and(|w| w.want != Want::AsForAll) || self.row(f).is_some_and(from_game)
    }

    pub fn row(&self, f: &Function) -> Option<&Row> {
        self.rows.iter().find(|r| r.function == f)
    }

    /// Whether the profile has this reader of a key.
    fn has(&self, r: &Reader) -> bool {
        match r.by {
            By::Pack(p) => p.iter().any(|p| self.packages.contains(p)),
            By::Orders => self.rows.iter().any(|r| r.exists && r.function.needs == super::Needs::SquadOrders),
            By::TestRun | By::Game => true,
        }
    }
}

impl Default for KeysView {
    fn default() -> Self {
        Self::of(Choices::default())
    }
}

/// How the game gets a key that is one of the window's.
fn held_by_window(view: &KeysView, key: &Name) -> Option<&'static Function> {
    let held = view.window.iter().find(|(_, k)| k.is_some_and(|k| Name::from(Input::Key(k)) == *key));
    held.map(|(f, _)| *f)
}

impl KeysView {
    /// These choices, without any profile.
    fn of(choices: Choices) -> Self {
        let mut out = Self {
            unreadable: None,
            profiles: Vec::new(),
            for_all: Loaded {
                source: Some(Source {
                    found: Found::default(),
                    own: Words::new(),
                    parts: Parts { squad_orders: Has::Yes, ect_fixes: true },
                }),
                ..Loaded::default()
            },
            window: Vec::new(),
            choices,
        };
        out.plan();
        out
    }

    /// The player's keys cannot be read. The game then has the standard keys, as far as nothing else is known.
    pub fn unreadable(why: String) -> Self {
        Self { unreadable: Some(why), ..Self::default() }
    }

    /// Works out the keys of every profile from the choices.
    fn plan(&mut self) {
        self.window = window_of(&self.choices);
        let window: Vec<_> = self.window.iter().filter_map(|w| w.1).collect();
        let profiles = self.profiles.iter_mut().filter_map(|p| p.keys.as_mut().ok());
        for k in profiles.chain([&mut self.for_all]) {
            if let Some(p) = k.source.as_ref().map(|s| s.plan(&self.choices.all, &window)) {
                k.set(p);
            }
        }
    }

    /// The highest number of a choice, and of what a start knew.
    fn highest(&self) -> u64 {
        let sources = self.profiles.iter().filter_map(|p| p.keys.as_ref().ok()?.source.as_ref());
        let words = [&self.choices.all, &self.choices.vanilla].into_iter().chain(sources.clone().map(|s| &s.own));
        let seen = sources.filter_map(|s| s.found.state.as_ref()).map(|s| {
            let in_game = s.game.values().map(|w| w.n).max();
            s.seen.max(in_game.unwrap_or(0))
        });
        words.flat_map(Words::values).map(|w| w.n).chain(seen).max().unwrap_or(0)
    }

    /// The keys after these changes: what [`choices::save`] and the next starts would do. Nothing is written.
    pub fn after(&self, changes: &[Change]) -> Self {
        let mut out = self.clone();
        let n = self.highest() + 2;
        for c in changes {
            let action = c.function.action;
            if c.function.section == Section::Window {
                match &c.want {
                    Some(Want::Key { key: Input::Key(k), .. }) => out.choices.window.insert(action, Some(*k)),
                    Some(Want::Key { .. } | Want::NoKey) => out.choices.window.insert(action, None),
                    None | Some(Want::AsForAll) => out.choices.window.remove(action),
                };
                continue;
            }
            let put = |words: &mut Words| match &c.want {
                Some(want) => words.insert(action, Word { want: want.clone(), n }),
                None => words.remove(action),
            };
            match &c.scope {
                Scope::All => {
                    put(&mut out.choices.all);
                }
                Scope::Profile(name) => {
                    if name == "vanilla" {
                        put(&mut out.choices.vanilla);
                    }
                    let mut named = out.profiles.iter_mut().filter(|p| p.name == *name);
                    if let Some(s) = named.next().and_then(|p| p.keys.as_mut().ok()?.source.as_mut()) {
                        put(&mut s.own);
                    }
                }
            }
        }
        out.plan();
        out
    }

    /// The changes that give each of the functions its key, or none, and the keys after them. A choice has leave
    /// for the uses that it takes the key from, and for no other.
    pub fn give(&self, scope: &Scope, keys: &[(&'static Function, Option<Input>)]) -> (Vec<Change>, Self) {
        let change = |f: &'static Function, key: Option<Input>, over: Vec<String>| Change {
            scope: if f.section == Section::Window { Scope::All } else { scope.clone() },
            function: f,
            want: Some(key.map_or(Want::NoKey, |key| Want::Key { key, over })),
        };
        let from = if *scope == Scope::All { From::All } else { From::Own };
        let uses = |view: &Self, f: &'static Function, key: Option<Input>, taken: bool| {
            let mut out: Vec<String> = Vec::new();
            let Some(key) = key.filter(|_| f.section == Section::Input).map(Name::from) else { return out };
            for (_, k) in view.in_scope(scope) {
                let took = |r: &Row| r.key.as_ref() == Some(&key) && r.from == Some(from);
                let under = k.base.get(&key).filter(|_| !taken || k.row(f).is_some_and(took));
                if let Some(u) = under.filter(|u| !out.iter().any(|o| Name::from(o.as_str()) == **u)) {
                    out.push(u.to_string());
                }
            }
            out
        };
        // First with leave for everything, to see what they take.
        let all: Vec<Change> = keys.iter().map(|&(f, key)| change(f, key, uses(self, f, key, false))).collect();
        let after = self.after(&all);
        let only: Vec<Change> = keys.iter().map(|&(f, key)| change(f, key, uses(&after, f, key, true))).collect();
        if only == all {
            return (only, after);
        }
        let after = self.after(&only);
        (only, after)
    }

    /// What is different in `after`, which has the same profiles.
    pub fn difference(&self, after: &Self) -> Difference {
        let mut out = Difference::default();
        for ((f, from), (_, to)) in self.window.iter().zip(&after.window).filter(|(a, b)| a.1 != b.1) {
            let name = |k: &Option<rs3_pad::Key>| k.map(|k| Input::Key(k).into());
            out.moved.push(Moved { profile: None, function: f, from: name(from), to: name(to) });
        }
        let real = self.profiles.iter().zip(&after.profiles).filter_map(|(a, b)| {
            Some((Some(&a.shown), a.keys.as_ref().ok()?, b.keys.as_ref().ok()?))
        });
        for (profile, was, is) in real.chain([(None, &self.for_all, &after.for_all)]) {
            for (a, b) in was.rows.iter().zip(&is.rows).filter(|(a, b)| a.key != b.key) {
                let (from, to) = (a.key.clone(), b.key.clone());
                out.moved.push(Moved { profile: profile.cloned(), function: a.function, from, to });
            }
            let Some(profile) = profile else { continue };
            for (key, action) in was.base.iter() {
                let one = Use::new(profile, key, action);
                // Whether the use has its key, and which function of the window has it.
                let state = |view: &Self, k: &Loaded| {
                    let window = held_by_window(view, key);
                    let has = k.binds.get(key) == Some(action) && window.is_none_or(|f| f.action == SCREENSHOT);
                    (has, window.is_some())
                };
                match (state(self, was), state(after, is)) {
                    ((true, _), (false, true)) => out.hidden.push(one),
                    ((true, _), (false, false)) => out.lost.push(one),
                    ((_, false) | (false, _), (true, true)) => out.shared.push(one),
                    ((false, _), (true, _)) => out.back.push(one),
                    _ => {}
                }
            }
        }
        out
    }

    /// The profiles that count for a scope: all complete ones, or the one.
    pub fn in_scope<'a>(&'a self, scope: &'a Scope) -> impl Iterator<Item = (&'a ProfileKeys, &'a Loaded)> {
        self.profiles.iter().filter_map(move |p| {
            let counts = match scope {
                Scope::All => true,
                Scope::Profile(name) => p.name == *name,
            };
            p.keys.as_ref().ok().filter(|_| counts).map(|k| (p, k))
        })
    }

    /// The key that a function has for all profiles, whatever becomes of it in each.
    pub fn for_all(&self, f: &Function) -> Option<Input> {
        if f.section == Section::Window {
            return self.window.iter().find(|(w, _)| *w == f)?.1.map(Input::Key);
        }
        match self.choices.all.get(f.action).map(|w| &w.want) {
            Some(Want::Key { key, .. }) => Some(*key),
            Some(Want::NoKey) => None,
            Some(Want::AsForAll) | None => Some(Input::Key(f.standard[0])),
        }
    }

    /// The function has the key already: in the profile, or for all profiles in each that has no other of
    /// its own.
    fn is_current(&self, scope: &Scope, f: &'static Function, key: Input) -> bool {
        let wanted_elsewhere = |k: &Loaded| {
            k.row(f).is_some_and(|r| r.exists && r.wanted.as_ref().is_some_and(|w| w.key == key.into()))
        };
        match scope {
            _ if f.section == Section::Window => self.for_all(f) == Some(key),
            Scope::All => {
                let mut all = self.in_scope(scope).map(|(_, k)| k).chain([&self.for_all]);
                // A profile whose own choice cannot be has this one, unless something is on the key there.
                let changes = || {
                    let (_, after) = self.give(scope, &[(f, Some(key))]);
                    self.difference(&after) != Difference::default()
                };
                self.for_all(f) == Some(key) && !all.any(wanted_elsewhere) && !changes()
            }
            Scope::Profile(_) => {
                let mut rows = self.in_scope(scope).filter_map(|(_, k)| k.row(f));
                // With another key wanted, this one is only what it got instead: that it is wanted is new.
                rows.any(|r| r.key == Some(key.into()) && r.wanted.is_none())
            }
        }
    }

    /// What there is to know when the function `f` gets `key`. What the key does already, and who loses it, says
    /// [`Self::difference`].
    pub fn uses(&self, scope: &Scope, f: &'static Function, key: Input) -> Uses {
        let mut out = Uses { refused: f.refusal(key), ..Uses::default() };
        if out.refused.is_some() {
            return out;
        }
        out.current = self.is_current(scope, f, key);
        // The window's keys are the same in every profile.
        let everywhere = Scope::All;
        let scope = if f.section == Section::Window { &everywhere } else { scope };
        // Without the function, whatever the key does there goes on.
        let exists = |k: &Loaded| f.section == Section::Window || k.row(f).is_some_and(|r| r.exists);
        let profiles: Vec<_> = self.in_scope(scope).filter(|(_, k)| exists(k)).collect();
        for r in readers::of(key) {
            let with: Vec<String> = profiles.iter().filter(|(_, k)| k.has(r)).map(|(p, _)| p.shown.clone()).collect();
            if !with.is_empty() {
                out.readers.push((r, with));
            }
        }
        out
    }
}
