//! The rule that turns the player's choices into the binds of a profile. It reads and writes no file.
//!
//! First our lines are taken out, so what stood there before comes back. Then each function takes the
//! first of its wishes that is free. So the same files always give the same keys, and what the player or a
//! pack bound is either in the file or noted under a line of ours.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rs3_pad::{Input, Key};

use super::choices::{self, Want, Word, Words};
use super::functions::{self, Function, Section};
use super::ini::{Binds, Name};
use super::note::{InGame, Line, State};

/// Whether a profile has a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Has {
    Yes,
    /// It may be the pack's own: only when it had a key that we did not write.
    IfFound,
    No,
}

pub struct Given<'a> {
    /// The binds as they are in the file.
    pub binds: &'a Binds,
    pub state: Option<&'a State>,
    /// The choices for this profile.
    pub own: &'a Words,
    /// The choices for all profiles.
    pub all: &'a Words,
    pub has: &'a dyn Fn(&Function) -> Has,
    /// The keys that the window keeps for itself.
    pub window: &'a [Key],
}

/// Which kind of wish gave the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum From {
    /// The player's choice for this profile, in the launcher.
    Own,
    /// The same, in the game.
    Game,
    All,
    Standard,
}

/// Who has a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// The game or a pack, for this.
    Use(Name),
    Function(&'static Function),
    Window,
}

/// A wish that came before the key that the function got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub key: Name,
    pub from: From,
    pub by: By,
    /// The player gave the key to something else in the game, after choosing it for the function.
    pub set_in_game: bool,
}

/// What became of one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub function: &'static Function,
    /// The profile has it.
    pub exists: bool,
    pub key: Option<Name>,
    /// Where the key came from.
    pub from: Option<From>,
    /// What the key did before, and does again without us.
    pub under: Option<Name>,
    /// The first wish, when the function did not get it.
    pub wanted: Option<Wanted>,
    /// The player chose no key.
    pub off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub binds: Binds,
    pub state: State,
    /// The binds without us.
    pub base: Binds,
    pub rows: Vec<Row>,
}

struct Wish {
    rank: usize,
    /// The number of the choice.
    n: Option<u64>,
    /// The function's place in the table.
    order: usize,
    key: Name,
    over: Vec<Name>,
    from: From,
}

fn is_ours(action: &Name) -> bool {
    functions::of_action(action.as_str()).is_some()
}

pub fn plan(g: &Given) -> Planned {
    let (base, mut state) = without_us(g);
    let window: Vec<Name> = g.window.iter().map(|&k| Input::Key(k).into()).collect();
    let ours: Vec<&'static Function> = functions::of(Section::Input).collect();
    // A key in the game that is older than the last choice does not count.
    state.game.retain(|f, w| g.own.get(f.as_str()).is_none_or(|own| own.n < w.n));
    let exists = |f: &Function| match (g.has)(f) {
        Has::Yes => true,
        Has::IfFound => state.found.contains(&f.action.into()),
        Has::No => false,
    };
    let mut off = vec![false; ours.len()];
    let mut all: Vec<Wish> = Vec::new();
    for (i, f) in ours.iter().enumerate().filter(|(_, f)| exists(f)) {
        let (w, no_key) = wishes(f, i, g, &state, &window);
        off[i] = no_key;
        all.extend(w);
    }
    all.sort_by_key(|w| (w.rank, Reverse(w.n), w.order));

    let lost = |w: &Wish| {
        let f: Name = ours[w.order].action.into();
        w.n.is_some_and(|n| state.lost.get(&f).is_some_and(|l| l.contains(&n)))
    };
    let mut lines: BTreeMap<Name, Line> = Default::default();
    let mut got: Vec<Option<&Wish>> = vec![None; ours.len()];
    for w in &all {
        if got[w.order].is_some() || lines.contains_key(&w.key) || window.contains(&w.key) {
            continue;
        }
        let under = base.get(&w.key);
        if under.is_some_and(|u| lost(w) || !w.over.contains(u)) {
            continue;
        }
        let also = under.map_or_else(Vec::new, |u| {
            base.iter().filter(|(k, a)| *a == u && **k != w.key).map(|(k, _)| k.clone()).collect()
        });
        let function = ours[w.order].action.into();
        lines.insert(w.key.clone(), Line { function, under: under.cloned(), also, n: w.n });
        got[w.order] = Some(w);
    }

    let mut binds = base.clone();
    for (k, l) in &lines {
        binds.set(k.clone(), Some(l.function.clone()));
    }
    let rows = ours.iter().enumerate().map(|(i, &f)| {
        let has = got[i];
        let first = all.iter().find(|w| w.order == i).filter(|w| has.is_none_or(|h| !std::ptr::eq(h, *w)));
        Row {
            function: f,
            exists: exists(f),
            key: has.map(|w| w.key.clone()),
            from: has.map(|w| w.from),
            under: has.and_then(|w| base.get(&w.key)).cloned(),
            wanted: first.map(|w| Wanted {
                key: w.key.clone(),
                from: w.from,
                by: if window.contains(&w.key) {
                    By::Window
                } else if let Some(l) = lines.get(&w.key) {
                    By::Function(functions::of_action(l.function.as_str()).expect("one of ours"))
                } else {
                    By::Use(base.get(&w.key).expect("nothing else is in the way").clone())
                },
                set_in_game: lost(w) || (w.from == From::Game && w.over.is_empty() && base.get(&w.key).is_some()),
            }),
            off: off[i],
        }
    });
    let rows = rows.collect();

    let numbers = |w: &Words| w.values().map(|w| w.n).max().unwrap_or(0);
    let in_game = state.game.values().map(|w| w.n).max().unwrap_or(0);
    state.seen = state.seen.max(numbers(g.own)).max(numbers(g.all)).max(in_game);
    // Of a choice that is gone, nothing has to be known.
    state.lost.retain(|f, l| {
        l.retain(|&n| [g.own, g.all].iter().any(|w| w.get(f.as_str()).is_some_and(|w| w.n == n)));
        !l.is_empty()
    });
    state.lines = lines;
    Planned { binds, state, base, rows }
}

/// The functions whose choices lose their yes, because the player chose "Restore to default" in the game's
/// Options since the last start. The game then puts in its own keys and takes all of ours out at once. Radio
/// silence does not count: it can be among a pack's own keys. When only one of ours was in the file, the player
/// may as well have given just that key to something else: then it is only about that one.
fn restored(g: &Given) -> Vec<&'static Function> {
    let ours = |a: &Name| functions::of_action(a.as_str()).filter(|f| f.action != functions::RADIO_SILENCE);
    if g.binds.iter().any(|(_, a)| ours(a).is_some()) {
        return Vec::new();
    }
    let had: Vec<_> = g.state.iter().flat_map(|s| s.lines.values()).filter_map(|l| ours(&l.function)).collect();
    if had.len() > 1 { functions::of(Section::Input).collect() } else { had }
}

/// The binds without us, and the state with what the player changed in the game since the last start.
fn without_us(g: &Given) -> (Binds, State) {
    let mut state = g.state.cloned().unwrap_or_default();
    let now = g.binds;
    let mut base = now.clone();
    for (k, _) in now.iter().filter(|(_, a)| is_ours(a)) {
        base.set(k.clone(), None);
    }
    for (k, line) in &state.lines {
        let stands = now.get(k);
        if stands.is_none_or(|a| is_ours(a) || *a == line.function) {
            // It comes back, unless the player gave that use a new key.
            let moved = |u: &Name| now.iter().any(|(x, a)| a == u && !line.also.contains(x));
            base.set(k.clone(), line.under.clone().filter(|u| !moved(u)));
        }
        if stands.is_some_and(|a| *a != line.function) {
            if let Some(n) = line.n {
                state.lost.entry(line.function.clone()).or_default().insert(n);
            }
            if let Some(w) = state.game.get_mut(&line.function).filter(|w| w.key == *k) {
                w.over.clear();
            }
        }
    }
    for f in restored(g) {
        let action = Name::from(f.action);
        // Only of what the last start knew. A choice that needs no yes stays.
        let known = [g.own, g.all].into_iter().filter_map(|w| w.get(f.action)).filter(|w| w.n <= state.seen);
        state.lost.entry(action.clone()).or_default().extend(known.map(|w| w.n));
        if let Some(w) = state.game.get_mut(&action) {
            w.over.clear();
        }
    }
    // Newer than all that the last start knew, and older than each save since.
    let n = choices::after(g.state.map_or(0, |s| s.seen));
    for f in functions::of(Section::Input) {
        let action = Name::from(f.action);
        let at = now.keys_of(&action);
        let put_by_us = |k: &&Name| state.lines.get(k).is_some_and(|l| l.function == action);
        let Some(&k) = at.first().filter(|_| !at.iter().any(put_by_us)) else { continue };
        state.found.insert(action.clone());
        if g.state.is_none() && *k == Input::Key(f.standard[0]).into() {
            continue; // as an older version put it there
        }
        // Put where the window takes it, it is no choice, and an older one stays.
        if g.window.iter().any(|&w| *k == Input::Key(w).into()) {
            continue;
        }
        let over = base.get(k).cloned().into_iter().collect();
        state.game.insert(action, InGame { key: k.clone(), over, n });
    }
    (base, state)
}

/// The wishes of a function, and whether they end with "no key". One of the game's that the window has the key of
/// is remembered, and counts again when the window gives the key back.
fn wishes(f: &'static Function, order: usize, g: &Given, state: &State, window: &[Name]) -> (Vec<Wish>, bool) {
    let mut out = Vec::new();
    let chosen = |rank, from, w: &Word| match &w.want {
        Want::Key { key, over } => {
            let over = over.iter().map(|o| o.as_str().into()).collect();
            Some(Wish { rank, n: Some(w.n), order, key: (*key).into(), over, from })
        }
        Want::NoKey | Want::AsForAll => None,
    };
    if let Some(w) = state.game.get(&f.action.into()).filter(|w| !window.contains(&w.key)) {
        let (key, over) = (w.key.clone(), w.over.clone());
        out.push(Wish { rank: 1, n: Some(w.n), order, key, over, from: From::Game });
    } else if let Some(w) = g.own.get(f.action) {
        if w.want == Want::NoKey {
            return (out, true);
        }
        out.extend(chosen(1, From::Own, w));
    }
    if let Some(w) = g.all.get(f.action) {
        if w.want == Want::NoKey {
            let off = out.is_empty();
            return (out, off);
        }
        out.extend(chosen(2, From::All, w));
    }
    out.extend(f.standard.iter().enumerate().map(|(i, &k)| Wish {
        rank: 3 + i,
        n: None,
        order,
        key: Input::Key(k).into(),
        over: Vec::new(),
        from: From::Standard,
    }));
    (out, false)
}

#[cfg(test)]
mod tests;
