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
use crate::ini_seed::{find_ci, merge_player_changes, seed_source};
use crate::setup::copy::{sync_names, write_new_whole};
use crate::setup::run::refuse_game_file;

const USER_INI: [&str; 3] = ["Save", "Profiles", "user.ini"];

/// Beside a profile's `user.ini`: vanilla's keys could not be read when the profile should have got them. The
/// next start tries again, also when the game has made a `user.ini` there meanwhile. In it is the file that the
/// game began with, or [`NO_BASE`].
const WAIT: &str = "user.ini.rs3-wait";

/// Nobody knows what the game began with.
const NO_BASE: &[u8] = b"; no base\r\n";

/// Beside a `user.ini`: its last note that made no sense.
const BROKEN: &str = "user.ini.rs3-keys.broken";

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

/// The `user.ini` in a profile's folder: the one that is there, else where it goes, in the folders that are
/// there. An error: a folder cannot be read, so it cannot be told.
pub fn user_ini(overlay: &Path) -> io::Result<PathBuf> {
    USER_INI.iter().try_fold(overlay.to_path_buf(), |dir, name| {
        entry(&dir, name).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.display())))
    })
}

/// The entry `name` of a folder, in any letters. What is not there has the name as given.
fn entry(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let exact = dir.join(name);
    if is_there(&exact)? {
        return Ok(exact);
    }
    let entries = match std::fs::read_dir(dir) {
        // A link to nothing is no folder that is missing.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !is_there(dir)? => return Ok(exact),
        entries => entries?,
    };
    let mut same = Vec::new();
    for e in entries {
        let e = e?;
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            same.push(e.path());
        }
    }
    Ok(same.into_iter().min().unwrap_or(exact))
}

fn note_of(ini: &Path) -> PathBuf {
    ini.with_file_name(super::NOTE)
}

/// The bytes of the note in a profile's folder, if there is one.
pub(super) fn note_bytes(overlay: &Path) -> io::Result<Option<Vec<u8>>> {
    read_there(&note_of(&user_ini(overlay)?))
}

fn named(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// The note beside a `user.ini`, and what one holds that makes no sense, which counts as none. One that
/// cannot be read is an error: without it nobody knows what stood under our lines.
fn read_note(ini: &Path) -> Result<(Option<Note>, Option<Vec<u8>>), String> {
    let path = note_of(ini);
    let failed = |e: io::Error| named(&path, e).to_string();
    if !is_there(&path).map_err(failed)? {
        return Ok((None, None));
    }
    let bytes = read_file(&path).map_err(failed)?;
    match Note::read(&bytes) {
        Ok(n) => Ok((Some(n), None)),
        Err(Unusable::Broken(e)) => {
            eprintln!("[keys] {}: {e}", path.display());
            Ok((None, Some(bytes)))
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

/// Removes a file, if there is one, before anything that is written afterwards.
fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(()) => {
            sync_names(path.parent().expect("a file in a folder"));
            Ok(())
        }
    }
}

/// The file's bytes. `None`: there is nothing with this name.
fn read_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let read = || if is_there(path)? { read_file(path).map(Some) } else { Ok(None) };
    read().map_err(|e| named(path, e))
}

/// Vanilla's `user.ini` for a profile that has none: as it is without us, because vanilla's own keys are
/// vanilla's.
fn from_vanilla(overlay: &Path) -> io::Result<Option<Vec<u8>>> {
    let ini = user_ini(overlay)?;
    let Some(bytes) = read_there(&ini)? else { return Ok(None) };
    let (note, _) = read_note(&ini).map_err(io::Error::other)?;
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

/// Why a profile does not get vanilla's file.
enum Failed {
    /// Vanilla's cannot be read.
    Vanilla(io::Error),
    /// The profile's own cannot.
    Own(io::Error),
}

/// `vanillas` with what the player changed in a session that began with `began` and left `own`: of the binds
/// each key, and every other setting.
fn with_session(vanillas: &[u8], began: &[u8], own: &[u8]) -> Vec<u8> {
    let (text, utf16) = decoded(vanillas);
    let (began, own) = (decoded(began).0, decoded(own).0);
    let mut to = binds(&text);
    for (key, action) in changed_since(&binds(&began), &binds(&own)) {
        to.set(key, action);
    }
    let new = with_binds(&merge_player_changes(&text, &began, &own), &to);
    let utf16 = utf16 || new.chars().any(|c| u32::from(c) > 0xff);
    encoded(&new, utf16)
}

impl Place<'_> {
    /// The `user.ini` that the profile starts from, and whether it is its own already: that one, else
    /// vanilla's, else what the game begins with. `None`: there is nothing anywhere.
    pub fn first_file(&self) -> io::Result<Option<(Vec<u8>, bool)>> {
        let vanillas = self.vanillas_file().map_err(|e| match e {
            Failed::Vanilla(e) | Failed::Own(e) => e,
        })?;
        if let Some(b) = vanillas {
            return Ok(Some((b, false)));
        }
        if let Some(b) = read_there(&user_ini(self.overlay)?)? {
            return Ok(Some((b, true)));
        }
        Ok(self.the_games_first()?.map(|b| (b, false)))
    }

    /// What the game begins with when the profile has no `user.ini`: the top layer's file, else the game's, else
    /// the text of `DefUser.ini`, of which it makes one (`docs/re/stock-install-facts.md`). That one it finds as any
    /// file: in the profile's own folder first.
    fn the_games_first(&self) -> io::Result<Option<Vec<u8>>> {
        for root in self.layers.iter().rev().map(PathBuf::as_path).chain([self.game]) {
            if let Some(b) = read_there(&user_ini(root)?)? {
                return Ok(Some(b));
            }
        }
        let rel = ["system", "DefUser.ini"];
        let own = find_ci(self.overlay, &rel).filter(|p| p.is_file());
        let defaults = own.or_else(|| seed_source(self.game, self.layers, &rel).map(|(p, _)| p));
        defaults.map(|p| read_file(&p).map_err(|e| named(&p, e))).transpose()
    }

    /// [`Place::the_games_first`]. `None` also when nobody knows.
    fn begins(&self) -> Option<Vec<u8>> {
        self.the_games_first().unwrap_or_else(|e| {
            eprintln!("[keys] {e}");
            None
        })
    }

    /// Vanilla's file, when the profile is to start from it. If the game made a file in a start that could not
    /// read vanilla's, what differs there from what the game began with is the player's, and newer. When nobody
    /// knows what it began with, the profile keeps that file.
    fn vanillas_file(&self) -> Result<Option<Vec<u8>>, Failed> {
        let ini = user_ini(self.overlay).map_err(Failed::Own)?;
        let own = is_there(&ini).map_err(Failed::Own)?;
        let wait = ini.with_file_name(WAIT);
        if own && !is_there(&wait).map_err(Failed::Own)? {
            return Ok(None);
        }
        let vanillas = self.vanilla.map_or(Ok(None), from_vanilla).map_err(Failed::Vanilla)?;
        let bytes = match vanillas {
            Some(b) if own => b,
            other => return Ok(other),
        };
        let read = |p: &Path| read_file(p).map_err(|e| Failed::Own(named(p, e)));
        let (began, own) = (read(&wait)?, read(&ini)?);
        // Then what the player changed cannot be told from the rest, and none of it may be lost.
        Ok((began != NO_BASE).then(|| with_session(&bytes, &began, &own)))
    }

    /// Gives a profile without a `user.ini` vanilla's, before anything else is done with the keys. When that one
    /// cannot be read, the start goes on: [`apply`] then writes nothing, and the next start tries again. An
    /// error: nothing can be written there.
    pub fn copy_vanillas(&self) -> io::Result<()> {
        let ini = user_ini(self.overlay)?;
        refuse_game_file(self.overlay, &ini, self.game)?;
        let wait = ini.with_file_name(WAIT);
        match self.vanillas_file() {
            Ok(Some(bytes)) => put_first(&ini, &bytes),
            Ok(None) => remove(&wait),
            // `apply` says it.
            Err(Failed::Own(e)) => if is_there(&wait)? { Ok(()) } else { Err(e) },
            Err(Failed::Vanilla(e)) => {
                eprintln!("[keys] {e}");
                // The game goes on with a file that it made in an earlier start.
                if is_there(&ini)? {
                    return Ok(());
                }
                std::fs::create_dir_all(ini.parent().expect("a file in a folder"))?;
                // It is about a file that is gone.
                remove(&note_of(&ini))?;
                write_whole(&wait, self.begins().as_deref().unwrap_or(NO_BASE))
            }
        }
    }

    /// What a start would do with the keys. It writes nothing.
    pub fn preview(&self, keys: &Keys, parts: Parts) -> Result<Option<Preview>, String> {
        let ini = user_ini(self.overlay).map_err(|e| e.to_string())?;
        let Some((bytes, is_own)) = self.first_file().map_err(|e| e.to_string())? else { return Ok(None) };
        // Without its `user.ini` a note says nothing.
        let (note, broken_note) = if is_own { read_note(&ini)? } else { (None, None) };
        let none = Words::new();
        let (own, all) = if let Keys::Player { own, all, .. } = keys { (own, all) } else { (&none, &none) };
        let window: Vec<Key> = keys.of_window().into_iter().filter_map(|(_, k)| k).collect();
        let (text, utf16) = decoded(&bytes);
        let found = Found { binds: binds(&text), state: note.as_ref().and_then(|n| n.state(&bytes)).cloned() };
        let planned = plan(&Given {
            binds: &found.binds,
            state: found.state.as_ref(),
            own,
            all,
            has: &|f| parts.has(f),
            window: &window,
        });
        let new = encoded(&with_binds(&text, &planned.binds), utf16);
        Ok(Some(Preview { ini, bytes, is_own, note, broken_note, new, found, planned }))
    }
}

/// See [`Place::preview`].
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The profile's `user.ini`, which may not be there yet.
    ini: PathBuf,
    /// The file it starts from.
    bytes: Vec<u8>,
    is_own: bool,
    note: Option<Note>,
    /// What the note holds that makes no sense.
    broken_note: Option<Vec<u8>>,
    new: Vec<u8>,
    pub found: Found,
    pub planned: Planned,
}

/// What a start finds of the binds, before it does anything with them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub binds: Binds,
    pub state: Option<State>,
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
    fn write(&self) -> io::Result<()> {
        let ini = &self.ini;
        let note = note_of(ini);
        if !self.is_own {
            put_first(ini, &self.bytes)?;
        }
        // It stays where it is too, until the new note takes its place: a start that fails must find it again.
        if let Some(broken) = &self.broken_note {
            write_whole(&ini.with_file_name(BROKEN), broken)?;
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
                    if let Err(e) = write_whole(ini, &b) {
                        // The game goes on with the old file, and may write it: the note must be of that one.
                        let old = self.note.as_ref().map(Note::bytes).or(self.broken_note.clone());
                        let old = old.map_or_else(|| remove(&note), |b| write_whole(&note, &b));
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
    /// The note made no sense and was put aside.
    pub broken_note: bool,
}

/// Gives the functions their keys in the profile's `user.ini`.
pub fn apply(place: &Place, keys: &Keys, parts: Parts) -> Outcome {
    let mode = match keys {
        Keys::AsIs(_) => "as is",
        Keys::Standard => "standard",
        Keys::Player { .. } => "player",
    };
    let failed = |e: String| Outcome { mode, errors: vec![e], untouched: true, ..Outcome::default() };
    match waits(place.overlay) {
        Ok(None) => {}
        Ok(Some(wait)) => {
            return Outcome { waits: true, ..failed(format!("{}: this profile waits for vanilla's keys", wait.display())) };
        }
        Err(e) => return failed(e.to_string()),
    }
    if let Keys::AsIs(_) = keys {
        return Outcome { mode, untouched: true, ..Outcome::default() };
    }
    match place.preview(keys, parts) {
        Ok(None) => Outcome { mode, untouched: true, ..Outcome::default() },
        Ok(Some(p)) => match refuse_game_file(place.overlay, &p.ini, place.game).and_then(|()| p.write()) {
            Ok(()) => Outcome { mode, rows: p.planned.rows, broken_note: p.broken_note.is_some(), ..Outcome::default() },
            Err(e) => failed(named(&p.ini, e).to_string()),
        },
        Err(e) => failed(e),
    }
}

/// The mark of a profile that has no keys of vanilla's yet. An error: they could be read, but not what the
/// profile has itself.
fn waits(overlay: &Path) -> io::Result<Option<PathBuf>> {
    let ini = user_ini(overlay)?;
    let wait = ini.with_file_name(WAIT);
    if read_there(&wait)?.is_none() {
        return Ok(None);
    }
    read_there(&ini).map(|_| Some(wait))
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
        if self.errors.is_empty() {
            return self.broken_note.then(|| {
                format!("The note about your keys was damaged, so what those keys did before is lost. It is kept as {BROKEN}.")
            });
        }
        let text = if self.waits {
            "Vanilla's keys could not be read, so this profile does not have them yet. The next start tries again."
        } else if self.untouched {
            "Your keys could not be set, so they are as they were."
        } else {
            // Those that the program fills in afterwards.
            "Some keys that a controller uses could not be set."
        };
        Some(text.into())
    }

    /// The lines for the log.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.errors.clone();
        if self.broken_note {
            out.push(format!("the note made no sense; it is kept as {BROKEN}"));
        }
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
