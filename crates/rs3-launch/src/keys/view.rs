//! What the launcher shows and asks about the keys: for every profile the keys that its next start would
//! give, and what else uses a key. It runs the same functions as a start, and writes nothing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rs3_pad::Input;
use rs3_pad::layout::OUTER_ACTIONS;

use super::choices::{self, Choices, Scope, Want};
use super::functions::{self, Function, Section};
use super::ini::{Binds, Name};
use super::plan::Row;
use super::readers::{self, By, Reader};
use super::start::{Keys, Parts, Place};
use crate::builtin_layers::{Around, preview_layers};
use crate::ini_seed::find_ci;
use crate::modprofile::ModProfile;
use crate::names::Names;

/// All that the pages of the keys need.
#[derive(Debug, Clone, Default)]
pub struct KeysView {
    pub choices: Choices,
    /// Why the player's keys cannot be read. Then there are no profiles, and nothing can be saved.
    pub unreadable: Option<String>,
    /// Vanilla first, in the order of the profile list.
    pub profiles: Vec<ProfileKeys>,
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
    /// The mod packages with keys of their own that it plays with.
    pub packages: Vec<&'static str>,
}

/// Something else that uses a key in a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The profile's shown name.
    pub profile: String,
    pub action: Name,
    /// It carries an order of the controller.
    pub pad_order: bool,
}

/// What a key is used for, for the question before a function gets it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uses {
    /// The function cannot have it: what to tell the player.
    pub refused: Option<String>,
    /// The function has it already, so there is nothing to save.
    pub current: bool,
    /// Another function of the window that has it.
    pub window: Option<&'static Function>,
    /// Other functions of ours that have it, with the profile.
    pub ours: Vec<(String, &'static Function)>,
    /// The function of ours that has it for all profiles, when no profile has that one yet: the player may have
    /// no mod.
    pub for_all: Option<&'static Function>,
    /// What the game or a pack does with it, also under a function of ours.
    pub game: Vec<Use>,
    /// Who reads it, whatever it is bound to, with the profiles for a pack's.
    pub readers: Vec<(&'static Reader, Vec<String>)>,
}

impl Uses {
    /// It can be saved without a question.
    pub fn is_free(&self) -> bool {
        self.refused.is_none()
            && self.window.is_none()
            && self.ours.is_empty()
            && self.for_all.is_none()
            && self.game.is_empty()
    }

    /// What the player says yes to: the `over` of the choice.
    pub fn over(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for u in &self.game {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(u.action.as_str())) {
                out.push(u.action.to_string());
            }
        }
        out
    }
}

/// Works out the keys of every profile. `game`: the game folder and what it does not show.
pub fn all(data: &Path, game: Option<(&Path, &HashSet<String>)>, squad_orders: bool) -> KeysView {
    let choices = match choices::read(data) {
        Ok(c) => c,
        Err(e) => return KeysView { unreadable: Some(e), ..KeysView::default() },
    };
    let names = Names::of(data);
    let profile = |name: String| ProfileKeys {
        shown: names.shown(&name),
        keys: load(data, game, squad_orders, &choices, &name),
        name,
    };
    let profiles = ModProfile::list(data).into_iter().map(profile).collect();
    let keys = Keys::Player { own: Default::default(), all: Default::default(), window: choices.window.clone() };
    KeysView { unreadable: None, profiles, window: keys.of_window(), choices }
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
    let keys = Keys::Player { own, all: choices.all.clone(), window: choices.window.clone() };
    let vanilla = ModProfile::vanilla().overlay_dir(data);
    let vanilla = (name != "vanilla").then_some(vanilla.as_path());
    let place = Place { game, layers: &with.layers, overlay: &overlay, vanilla };
    let parts = Parts::new(game, hidden, &with.layers, with.smart_target, with.ect_fix);
    let Some(preview) = place.preview(&keys, parts)? else { return Ok(Loaded::default()) };
    let packages = packages(game, hidden, &with.layers, &p.mod_keyword);
    Ok(Loaded { rows: preview.planned.rows, base: preview.planned.base, packages })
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

impl Loaded {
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

impl KeysView {
    /// The profiles that count for a scope: all complete ones, or the one.
    fn in_scope<'a>(&'a self, scope: &'a Scope) -> impl Iterator<Item = (&'a ProfileKeys, &'a Loaded)> {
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
    fn is_current(&self, scope: &Scope, f: &Function, key: Input) -> bool {
        let wanted_elsewhere = |k: &Loaded| {
            k.row(f).is_some_and(|r| r.exists && r.wanted.as_ref().is_some_and(|w| w.key == key.into()))
        };
        match scope {
            _ if f.section == Section::Window => self.for_all(f) == Some(key),
            Scope::All => self.for_all(f) == Some(key) && !self.in_scope(scope).any(|(_, k)| wanted_elsewhere(k)),
            Scope::Profile(_) => {
                let mut rows = self.in_scope(scope).filter_map(|(_, k)| k.row(f));
                // With another key wanted, this one is only what it got instead: that it is wanted is new.
                rows.any(|r| r.key == Some(key.into()) && r.wanted.is_none())
            }
        }
    }

    /// What is in the way when the function `f` gets `key`.
    pub fn uses(&self, scope: &Scope, f: &'static Function, key: Input) -> Uses {
        let mut out = Uses { refused: f.refusal(key), ..Uses::default() };
        if out.refused.is_some() {
            return out;
        }
        out.current = self.is_current(scope, f, key);
        let has_it = |(w, k): &&(&'static Function, Option<rs3_pad::Key>)| *w != f && k.map(Input::Key) == Some(key);
        out.window = self.window.iter().find(has_it).map(|w| w.0);
        let name = Name::from(key);
        // The window's keys are the same in every profile.
        let everywhere = Scope::All;
        let scope = if f.section == Section::Window { &everywhere } else { scope };
        // Without the function, whatever the key does there goes on.
        let exists = |k: &Loaded| f.section == Section::Window || k.row(f).is_some_and(|r| r.exists);
        let profiles: Vec<_> = self.in_scope(scope).filter(|(_, k)| exists(k)).collect();
        for (p, k) in &profiles {
            for r in k.rows.iter().filter(|r| r.function != f && r.key.as_ref() == Some(&name)) {
                out.ours.push((p.shown.clone(), r.function));
            }
            if let Some(action) = k.base.get(&name) {
                let pad_order = OUTER_ACTIONS.iter().any(|a| action.as_str().eq_ignore_ascii_case(a));
                out.game.push(Use { profile: p.shown.clone(), action: action.clone(), pad_order });
            }
        }
        if *scope == Scope::All {
            let mut others = functions::of(Section::Input).filter(|o| *o != f && self.for_all(o) == Some(key));
            out.for_all = others.find(|o| !out.ours.iter().any(|(_, had)| had == o));
        }
        for r in readers::of(key) {
            let with: Vec<String> = profiles.iter().filter(|(_, k)| k.has(r)).map(|(p, _)| p.shown.clone()).collect();
            if !with.is_empty() {
                out.readers.push((r, with));
            }
        }
        out
    }
}
