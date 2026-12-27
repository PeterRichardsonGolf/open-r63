//! What a start does with the player's keys, before the game's code runs: it finds the profile's
//! `user.ini`, lets [`super::plan`] work out the binds, and writes the file and its note.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use rs3_pad::{Input, Key};
use serde_json::{Value, json};
use win_api::window::WindowKeys;

use super::choices::{self, Window, Words};
use super::functions::{self, Function, Needs, Section};
use super::ini::{Binds, binds, decoded, encoded, with_binds};
use super::note::{Note, State, Unusable, Write, writes};
use super::plan::{By, From, Given, Has, Planned, Row, plan};
use crate::builtin_layers::read_file;
use crate::ini_seed::{find_ci, seed_source};
use crate::setup::copy::{write_new_whole, write_whole};

const USER_INI: [&str; 3] = ["Save", "Profiles", "user.ini"];

/// Whose keys a run plays with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Keys {
    /// The standard ones: a run that is not in a folder of the player's.
    #[default]
    Standard,
    /// The player's, for the profile whose folder it is.
    Player { own: Words, all: Words, window: Window },
    /// The profile keeps the keys it has, and nothing is written. The window has the standard keys, except
    /// for the ones given: those of a recording.
    AsIs(Window),
}

impl Keys {
    /// The player's choices for the profile `name`. When they cannot be read, the profile keeps the keys it
    /// has, and there is a text for the player.
    pub fn read(data: &Path, name: &str) -> (Self, Option<String>) {
        let read = || -> Result<(Self, Vec<String>), String> {
            let c = choices::read(data)?;
            let mut skipped = c.skipped;
            let own = if name == "vanilla" {
                c.vanilla
            } else {
                crate::modprofile::ModProfile::load(data, name)?.keys.words(&mut skipped)?
            };
            Ok((Self::Player { own, all: c.all, window: c.window }, skipped))
        };
        match read() {
            Ok((keys, skipped)) => {
                skipped.iter().for_each(|s| eprintln!("[keys] skipped {s}"));
                (keys, None)
            }
            Err(e) => {
                eprintln!("[keys] {e}");
                (Self::AsIs(Window::new()), Some("Your key settings cannot be read, so the keys are as they were.".into()))
            }
        }
    }

    /// The key of each of the window's functions. A key that two of them have goes to the one that the
    /// player gave it, and then to the first.
    pub fn of_window(&self) -> Vec<(&'static Function, Option<Key>)> {
        let none = Window::new();
        let chosen = match self {
            Self::Player { window, .. } | Self::AsIs(window) => window,
            Self::Standard => &none,
        };
        let all: Vec<_> = functions::of(Section::Window).collect();
        let mut out: Vec<Option<Key>> = vec![None; all.len()];
        for by_player in [true, false] {
            for (i, f) in all.iter().enumerate().filter(|(_, f)| chosen.contains_key(f.action) == by_player) {
                let key = chosen.get(f.action).copied().unwrap_or(Some(f.standard[0]));
                out[i] = key.filter(|k| !out.contains(&Some(*k)));
            }
        }
        all.into_iter().zip(out).collect()
    }
}

/// The keys for the window that the game runs in. One that types, or that a test run's card uses, would be
/// taken from both: that function goes without.
pub fn for_window(keys: &[(&'static Function, Option<Key>)]) -> WindowKeys {
    let of = |action: &str| {
        let (f, key) = keys.iter().find(|(f, _)| f.action == action)?;
        key.filter(|&k| f.refusal(Input::Key(k)).is_none()).map(Key::codes)
    };
    WindowKeys { fullscreen: of("fullscreen"), screenshot: of("screenshot"), panel: of("panel") }
}

/// The window's keys as a recording has them.
pub fn window_names(keys: &[(&'static Function, Option<Key>)]) -> BTreeMap<String, Option<String>> {
    keys.iter().map(|(f, k)| (f.action.into(), k.map(|k| k.ini_name().into()))).collect()
}

/// Which functions a profile has, by what it plays with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub squad_orders: Has,
    pub ect_fixes: bool,
}

impl Parts {
    pub fn of(game: &Path, layers: &[PathBuf]) -> Self {
        let on = crate::smarttarget::enabled(layers);
        Self::new(game, layers, on, crate::ectfix::enabled(layers))
    }

    /// With what is known about our own layers, also of folders that are not written yet.
    pub fn new(game: &Path, layers: &[PathBuf], squad_orders: bool, ect_fixes: bool) -> Self {
        let squad_orders = if squad_orders {
            Has::Yes
        } else if crate::smarttarget::in_pack(game, layers) {
            Has::IfFound
        } else {
            Has::No
        };
        Self { squad_orders, ect_fixes }
    }

    pub fn has(&self, f: &Function) -> Has {
        match f.needs {
            Needs::Nothing => Has::Yes,
            Needs::SquadOrders => self.squad_orders,
            // The function itself is the pack's.
            Needs::EctFixes => if self.ect_fixes { Has::Yes } else { Has::IfFound },
        }
    }
}

/// The `user.ini` in a profile's folder: the one that is there, else where it goes.
pub fn user_ini(overlay: &Path) -> PathBuf {
    find_ci(overlay, &USER_INI).unwrap_or_else(|| USER_INI.iter().fold(overlay.to_path_buf(), |p, n| p.join(n)))
}

fn note_of(ini: &Path) -> PathBuf {
    ini.with_file_name(super::NOTE)
}

/// The note beside a `user.ini`. A broken one counts as none.
fn read_note(ini: &Path) -> Result<Option<Note>, String> {
    let path = note_of(ini);
    let Ok(bytes) = read_file(&path) else { return Ok(None) };
    match Note::read(&bytes) {
        Ok(n) => Ok(Some(n)),
        Err(Unusable::Broken(e)) => {
            eprintln!("[keys] {}: {e}; it is written anew", path.display());
            Ok(None)
        }
        Err(Unusable::Newer) => Err(format!("{} is from a newer version", path.display())),
    }
}

/// Vanilla's `user.ini` for a profile that has none: as it is without us, because vanilla's own keys are
/// vanilla's.
pub fn from_vanilla(overlay: &Path) -> io::Result<Option<Vec<u8>>> {
    let ini = user_ini(overlay);
    if !ini.is_file() {
        return Ok(None);
    }
    let bytes = read_file(&ini)?;
    let note = read_note(&ini).ok().flatten();
    let (text, utf16) = decoded(&bytes);
    let base = without_us(&binds(&text), note.as_ref().and_then(|n| n.state(&bytes)));
    Ok(Some(encoded(&with_binds(&text, &base), utf16)))
}

fn without_us(binds: &Binds, state: Option<&State>) -> Binds {
    let none = Words::new();
    plan(&Given { binds, state, own: &none, all: &none, has: &|_| Has::No, window: &[] }).base
}

/// Where a profile's keys come from.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub game: &'a Path,
    pub layers: &'a [PathBuf],
    pub overlay: &'a Path,
    /// The folder of vanilla, for another profile that may not have been started yet.
    pub vanilla: Option<&'a Path>,
}

impl Place<'_> {
    /// The `user.ini` that the profile starts from, and whether it is its own already: that one, else
    /// vanilla's, else the top layer's, else the game's. `None`: there is none anywhere.
    pub fn first_file(&self) -> io::Result<Option<(Vec<u8>, bool)>> {
        let own = user_ini(self.overlay);
        if own.symlink_metadata().is_ok() {
            return read_file(&own).map(|b| Some((b, true)));
        }
        if let Some(b) = self.vanilla.map_or(Ok(None), from_vanilla)? {
            return Ok(Some((b, false)));
        }
        let first = seed_source(self.game, self.layers, &USER_INI);
        first.map(|(p, _)| read_file(&p).map(|b| (b, false))).transpose()
    }

    /// What a start would do with the keys. It writes nothing.
    pub fn preview(&self, keys: &Keys, parts: Parts) -> Result<Option<Preview>, String> {
        let failed = |e: io::Error| format!("{}: {e}", user_ini(self.overlay).display());
        let Some((bytes, is_own)) = self.first_file().map_err(failed)? else { return Ok(None) };
        // Without its `user.ini` a note says nothing.
        let note = if is_own { read_note(&user_ini(self.overlay))? } else { None };
        let none = Words::new();
        let (own, all) = if let Keys::Player { own, all, .. } = keys { (own, all) } else { (&none, &none) };
        let window: Vec<Key> = keys.of_window().into_iter().filter_map(|(_, k)| k).collect();
        let (text, utf16) = decoded(&bytes);
        let planned = plan(&Given {
            binds: &binds(&text),
            state: note.as_ref().and_then(|n| n.state(&bytes)),
            own,
            all,
            has: &|f| parts.has(f),
            window: &window,
        });
        let new = encoded(&with_binds(&text, &planned.binds), utf16);
        Ok(Some(Preview { bytes, is_own, note, new, planned }))
    }
}

/// See [`Place::preview`].
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The file it starts from.
    bytes: Vec<u8>,
    is_own: bool,
    note: Option<Note>,
    new: Vec<u8>,
    pub planned: Planned,
}

impl Preview {
    /// Puts it on the disk. An error leaves files from which the next start ends the same.
    fn write(&self, overlay: &Path) -> io::Result<()> {
        let ini = user_ini(overlay);
        let note = note_of(&ini);
        if !self.is_own {
            std::fs::create_dir_all(ini.parent().expect("a file in a folder"))?;
            // A note without its file is about another one.
            match std::fs::remove_file(&note) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            write_new_whole(&ini, &self.bytes)?;
        }
        for w in writes(&self.bytes, self.note.as_ref(), self.new.clone(), self.planned.state.clone()) {
            match w {
                Write::Note(n) => write_whole(&note, &n.bytes())?,
                Write::Ini(b) => write_whole(&ini, &b)?,
            }
        }
        Ok(())
    }
}

/// What a start did with the keys.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// For the log and the telemetry.
    pub mode: &'static str,
    pub rows: Vec<Row>,
    /// What went wrong; the start goes on.
    pub errors: Vec<String>,
    /// Nothing may be written.
    pub untouched: bool,
}

/// Gives the functions their keys in the profile's `user.ini`.
pub fn apply(place: &Place, keys: &Keys, parts: Parts) -> Outcome {
    let mode = match keys {
        Keys::AsIs(_) => return Outcome { mode: "as is", untouched: true, ..Outcome::default() },
        Keys::Standard => "standard",
        Keys::Player { .. } => "player",
    };
    match place.preview(keys, parts) {
        Ok(None) => Outcome { mode, untouched: true, ..Outcome::default() },
        Ok(Some(p)) => match p.write(place.overlay) {
            Ok(()) => Outcome { mode, rows: p.planned.rows, ..Outcome::default() },
            Err(e) => {
                let e = format!("{}: {e}", user_ini(place.overlay).display());
                Outcome { mode, errors: vec![e], ..Outcome::default() }
            }
        },
        Err(e) => Outcome { mode, errors: vec![e], untouched: true, ..Outcome::default() },
    }
}

fn from_name(f: From) -> &'static str {
    match f {
        From::Own => "own",
        From::Game => "game",
        From::All => "all",
        From::Standard => "standard",
    }
}

impl Outcome {
    /// What to tell the player on the game's picture.
    pub fn message(&self) -> Option<String> {
        (!self.errors.is_empty()).then(|| "Your keys could not be set, so they are as they were.".into())
    }

    /// The lines for the log.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.errors.clone();
        for r in self.rows.iter().filter(|r| r.exists) {
            let key = r.key.as_ref().map_or("no key", |k| k.as_str());
            let from = r.from.map_or(String::new(), |f| format!(" ({})", from_name(f)));
            let under = r.under.as_ref().map_or(String::new(), |u| format!(", over {u}"));
            let wanted = r.wanted.as_ref().map_or(String::new(), |w| {
                let by = match &w.by {
                    By::Use(u) => u.to_string(),
                    By::Function(f) => format!("the {}", f.sentence_name),
                    By::Window => "the window".into(),
                };
                format!("; {} has {by}", w.key)
            });
            out.push(format!("{}: {key}{from}{under}{wanted}", r.function.sentence_name));
        }
        out
    }

    /// For the telemetry, with the window's keys.
    pub fn json(&self, keys: &Keys) -> Value {
        let row = |r: &Row| {
            let mut v = json!({ "key": r.key, "from": r.from.map(from_name) });
            if let Some(u) = &r.under {
                v["under"] = json!(u);
            }
            if let Some(w) = &r.wanted {
                let by = match &w.by {
                    By::Use(u) => u.to_string(),
                    By::Function(f) => f.action.into(),
                    By::Window => "window".into(),
                };
                v["wanted"] = json!({ "key": w.key, "from": from_name(w.from), "by": by });
            }
            (r.function.action.to_string(), v)
        };
        let rows: serde_json::Map<_, _> = self.rows.iter().filter(|r| r.exists).map(row).collect();
        json!({ "mode": self.mode, "input": rows, "window": window_names(&keys.of_window()), "errors": self.errors })
    }
}
