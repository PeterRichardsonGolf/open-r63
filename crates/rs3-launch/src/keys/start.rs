//! What a start does with the player's keys, before the game's code runs: it finds the profile's
//! `user.ini`, lets [`super::plan`] work out the binds, and writes the file and its note.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use rs3_pad::{Input, Key};
use serde_json::{Value, json};
use win_api::window::WindowKeys;

use super::choices::{self, Window, Words};
use super::functions::{self, Function, Needs, Section};
use super::ini::{Binds, binds, changed_since, decoded, encoded, with_binds};
use super::note::{Note, State, Unusable, Write, writes};
use super::plan::{By, From, Given, Has, Planned, Row, plan};
use crate::builtin_layers::read_file;
use crate::ini_seed::{find_ci, seed_source};
use crate::setup::copy::{sync_names, write_new_whole};

const USER_INI: [&str; 3] = ["Save", "Profiles", "user.ini"];

/// Beside a profile's `user.ini`: vanilla's keys could not be read when the profile should have got them. The
/// next start tries again, also when the game has made a `user.ini` there meanwhile. In it is the file that the
/// game began with.
const WAIT: &str = "user.ini.rs3-wait";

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
    /// player gave it, and then to the first. One that the function cannot have is none: it types, or a test
    /// run's card uses it, and the window would take it from both.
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
                let key = key.filter(|&k| f.refusal(Input::Key(k)).is_none());
                out[i] = key.filter(|k| !out.contains(&Some(*k)));
            }
        }
        all.into_iter().zip(out).collect()
    }
}

/// The keys for the window that the game runs in.
pub fn for_window(keys: &[(&'static Function, Option<Key>)]) -> WindowKeys {
    let of = |action: &str| keys.iter().find(|(f, _)| f.action == action)?.1.map(Key::codes);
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
    /// `hidden`: what the game folder does not show.
    pub fn of(game: &Path, hidden: &HashSet<String>, layers: &[PathBuf]) -> Self {
        let on = crate::smarttarget::enabled(layers);
        Self::new(game, hidden, layers, on, crate::ectfix::enabled(layers))
    }

    /// With what is known about our own layers, also of folders that are not written yet.
    pub fn new(game: &Path, hidden: &HashSet<String>, layers: &[PathBuf], squad_orders: bool, ect_fixes: bool) -> Self {
        let squad_orders = if squad_orders {
            Has::Yes
        } else if crate::smarttarget::in_pack(game, hidden, layers) {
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

/// The note beside a `user.ini`. A broken one counts as none. One that cannot be read is an error: without it
/// nobody knows what stood under our lines.
fn read_note(ini: &Path) -> Result<Option<Note>, String> {
    let path = note_of(ini);
    let bytes = match read_file(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match Note::read(&bytes) {
        Ok(n) => Ok(Some(n)),
        Err(Unusable::Broken(e)) => {
            eprintln!("[keys] {}: {e}; it is written anew", path.display());
            Ok(None)
        }
        Err(Unusable::Newer) => Err(format!("{} is from a newer version", path.display())),
    }
}

/// Whether there is something with this name, a link to nothing too. An error: it cannot be told.
fn is_there(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Removes a file, if there is one.
fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Vanilla's `user.ini` for a profile that has none: as it is without us, because vanilla's own keys are
/// vanilla's.
fn from_vanilla(overlay: &Path) -> io::Result<Option<Vec<u8>>> {
    let ini = user_ini(overlay);
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", ini.display()));
    if !is_there(&ini).map_err(named)? {
        return Ok(None);
    }
    let bytes = read_file(&ini).map_err(named)?;
    let note = read_note(&ini).map_err(io::Error::other)?;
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
        if let Some(b) = self.vanillas_file()? {
            return Ok(Some((b, false)));
        }
        let own = user_ini(self.overlay);
        if is_there(&own)? {
            return read_file(&own).map(|b| Some((b, true)));
        }
        Ok(self.without_vanilla()?.map(|b| (b, false)))
    }

    /// The top layer's file, else the game's.
    fn without_vanilla(&self) -> io::Result<Option<Vec<u8>>> {
        seed_source(self.game, self.layers, &USER_INI).map(|(p, _)| read_file(&p)).transpose()
    }

    /// Vanilla's file, when the profile is to start from it. If the game made a file in a start that could not
    /// read vanilla's, the keys that differ there from what the game began with are the player's, and newer.
    fn vanillas_file(&self) -> io::Result<Option<Vec<u8>>> {
        let own = user_ini(self.overlay);
        let has_own = is_there(&own)?;
        let wait = own.with_file_name(WAIT);
        if has_own && !is_there(&wait)? {
            return Ok(None);
        }
        let Some(bytes) = self.vanilla.map_or(Ok(None), from_vanilla)? else { return Ok(None) };
        if !has_own {
            return Ok(Some(bytes));
        }
        let began = binds(&decoded(&read_file(&wait)?).0);
        let (text, utf16) = decoded(&bytes);
        let mut to = binds(&text);
        for (key, action) in changed_since(&began, &binds(&decoded(&read_file(&own)?).0)) {
            to.set(key, action);
        }
        Ok(Some(encoded(&with_binds(&text, &to), utf16)))
    }

    /// Gives a profile without a `user.ini` vanilla's, before anything else is done with the keys. When that one
    /// cannot be read, the start goes on: [`apply`] then writes nothing, and the next start tries again. An
    /// error: nothing can be written there.
    pub fn copy_vanillas(&self) -> io::Result<()> {
        let ini = user_ini(self.overlay);
        let wait = ini.with_file_name(WAIT);
        match self.vanillas_file() {
            Ok(Some(bytes)) => put_first(&ini, &bytes),
            Ok(None) => remove(&wait),
            Err(e) => {
                eprintln!("[keys] {e}");
                if is_there(&wait)? {
                    return Ok(());
                }
                std::fs::create_dir_all(ini.parent().expect("a file in a folder"))?;
                // What cannot be read the game does not begin with either.
                let begins = self.without_vanilla().ok().flatten().unwrap_or_default();
                write_whole(&wait, &begins)
            }
        }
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

/// Writes a file whole, and before anything that is written afterwards: a power cut never leaves only the later one.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::setup::copy::write_whole(path, bytes)?;
    sync_names(path.parent().expect("a file in a folder"));
    Ok(())
}

/// Puts the first `user.ini` of a profile there, without a note: one that is left over is about another file.
fn put_first(ini: &Path, bytes: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(ini.parent().expect("a file in a folder"))?;
    remove(&note_of(ini))?;
    let wait = ini.with_file_name(WAIT);
    // Whole or not at all: the next start takes a file that is there for the player's.
    if is_there(&wait)? {
        write_whole(ini, bytes)?;
    } else {
        write_new_whole(ini, bytes)?;
    }
    remove(&wait)
}

impl Preview {
    /// Puts it on the disk. An error leaves the old `user.ini` and its old note.
    fn write(&self, overlay: &Path) -> io::Result<()> {
        let ini = user_ini(overlay);
        let note = note_of(&ini);
        if !self.is_own {
            put_first(&ini, &self.bytes)?;
        }
        let mut has_new_keys = false;
        for w in writes(&self.bytes, self.note.as_ref(), self.new.clone(), self.planned.state.clone()) {
            match w {
                Write::Note(n) => match write_whole(&note, &n.bytes()) {
                    // The first note knows the new file too.
                    Err(e) if has_new_keys => eprintln!("[keys] {}: {e}", note.display()),
                    done => done?,
                },
                Write::Ini(b) => {
                    if let Err(e) = write_whole(&ini, &b) {
                        // The game goes on with the old file, and may write it: the note must be of that one.
                        let old = self.note.as_ref().map_or_else(|| remove(&note), |n| write_whole(&note, &n.bytes()));
                        old.unwrap_or_else(|e| eprintln!("[keys] {}: {e}", note.display()));
                        return Err(e);
                    }
                    has_new_keys = true;
                }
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
    /// The profile does not have vanilla's keys yet.
    pub waits: bool,
}

/// Gives the functions their keys in the profile's `user.ini`.
pub fn apply(place: &Place, keys: &Keys, parts: Parts) -> Outcome {
    let mode = match keys {
        Keys::AsIs(_) => "as is",
        Keys::Standard => "standard",
        Keys::Player { .. } => "player",
    };
    let wait = user_ini(place.overlay).with_file_name(WAIT);
    // If it cannot be told, the `user.ini` beside it cannot be read either.
    if is_there(&wait).unwrap_or(false) {
        let e = format!("{}: this profile waits for vanilla's keys", wait.display());
        return Outcome { mode, errors: vec![e], untouched: true, waits: true, ..Outcome::default() };
    }
    if let Keys::AsIs(_) = keys {
        return Outcome { mode, untouched: true, ..Outcome::default() };
    }
    match place.preview(keys, parts) {
        Ok(None) => Outcome { mode, untouched: true, ..Outcome::default() },
        Ok(Some(p)) => match p.write(place.overlay) {
            Ok(()) => Outcome { mode, rows: p.planned.rows, ..Outcome::default() },
            Err(e) => {
                let e = format!("{}: {e}", user_ini(place.overlay).display());
                Outcome { mode, errors: vec![e], untouched: true, ..Outcome::default() }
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
        let text = if self.waits {
            "Vanilla's keys could not be read, so this profile does not have them yet. The next start tries again."
        } else if self.untouched {
            "Your keys could not be set, so they are as they were."
        } else {
            // Those that the program fills in afterwards.
            "Some keys that a controller uses could not be set."
        };
        (!self.errors.is_empty()).then(|| text.into())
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
