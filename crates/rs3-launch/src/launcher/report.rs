//! The zip that a player puts in a bug report: `<data>/reports/open-r63-report-<date>-<time>.zip`.
//!
//! Only files of a fixed list go in, each cleaned of what is personal ([`clean`]). A file that
//! cannot be cleaned is left out and named. Nothing here uses the network: the player attaches the
//! zip in the web browser.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::LastRun;
use crate::devenv::{local_date, local_time, stamp};
use crate::modprofile::ModProfile;
use crate::setup::releases::REPO;
use crate::setup::state::SetupState;

pub mod clean;
pub mod computer;
mod crash;
mod known;
mod others;
mod own_log;
mod zip;

use clean::{Known, MOST_PLAYERS, Private, players_in};
use computer::Computer;

/// The folder of the reports in the player folder.
pub const FOLDER: &str = "reports";

const KB: usize = 1024;
const MB: usize = 1024 * KB;
/// A file over this is not read.
const TOO_LARGE: u64 = 64 * MB as u64;
/// The most of a file that is only read to know something: `setup.json`, a profile, a `user.ini`.
const SMALL: u64 = MB as u64;
/// So many profiles, mods and `user.ini` files are looked at.
const MANY: usize = 300;

/// How a file is cleaned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// Text with copies of the game's memory in it.
    Crash,
    Settings,
    /// One document.
    Json,
    /// One document on each line.
    Lines,
    /// Numbers, a line of names over them or not.
    Numbers { head: bool },
}

/// Every file that can go in: its name, how it is cleaned, and the most of it.
const OF_PLAYER: [(&str, Kind, usize); 3] = [
    ("launcher.log", Kind::Text, 256 * KB),
    ("launcher.log.old", Kind::Text, 256 * KB),
    ("settings.toml", Kind::Settings, 64 * KB),
];
const OF_SESSION: [(&str, Kind, usize); 6] = [
    ("crash.txt", Kind::Crash, MB),
    ("game-log.txt", Kind::Text, 6 * MB),
    ("events.jsonl", Kind::Lines, 8 * MB),
    ("live.json", Kind::Json, MB),
    ("mem.csv", Kind::Numbers { head: true }, 3 * MB),
    ("dt.txt", Kind::Numbers { head: false }, 3 * MB),
];
/// The log that the game wrote itself, when the session has no copy of it; and when it has one that is
/// not the same. All together stays below what a bug report takes.
const OWN_LOG: usize = 6 * MB;
const OWN_LOG_TOO: usize = MB;
/// The files with the game's log in them.
const LOGS: [&str; 2] = ["session/game-log.txt", "session/RavenShield.log"];

/// A run of the game that a report can be about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Its folder under `sessions/`.
    pub name: String,
    /// `31 Dec 2026, 06:20` on the computer's own clock.
    pub when: String,
    pub crashed: bool,
}

/// The runs that are there, the newest first.
pub fn runs(data: &Path) -> Vec<Run> {
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(data.join("sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| began(name).is_some())
        .collect();
    all.sort_by(|a, b| of_name(&b.0).cmp(&of_name(&a.0)));
    let run = |(name, dir): (String, PathBuf)| {
        let at = began(&name).unwrap_or(UNIX_EPOCH);
        Run {
            name,
            when: format!("{}, {}", local_date(at), local_time(at)),
            crashed: is_file(&dir.join("crash.txt")),
        }
    };
    all.into_iter().map(run).collect()
}

/// The parts of the name of a session: `20261231-062027`, the process, and the number behind that
/// when it was not the first one, or 0. In this order the names are in the order of their time.
pub(super) fn of_name(name: &str) -> Option<(&str, u32, u32)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (stamp, rest) = name.split_at_checked(15)?;
    let (day, clock) = stamp.split_once('-')?;
    let (pid, n) = rest.strip_prefix('-')?.split_once('.').map_or((rest.strip_prefix('-')?, None), |(p, n)| (p, Some(n)));
    if day.len() != 8 || !digits(day) || !digits(clock) || !digits(pid) || !n.is_none_or(digits) {
        return None;
    }
    Some((stamp, pid.parse().ok()?, n.map_or(Some(0), |n| n.parse().ok())?))
}

/// When a session of this name began: `20261231-062027-4711`, `.2` after it or not.
fn began(name: &str) -> Option<SystemTime> {
    let (day, clock) = of_name(name)?.0.split_once('-')?;
    let n = |s: &str| s.parse::<u64>().ok();
    let (y, m, d) = (n(&day[..4])?, n(&day[4..6])?, n(&day[6..])?);
    let (h, min, s) = (n(&clock[..2])?, n(&clock[2..4])?, n(&clock[4..])?);
    if !(1970..3000).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    // Days from the first of March of the year 0, as a year ends with February here.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1;
    let secs = days.checked_sub(719_468)? * 86_400 + h * 3600 + min * 60 + s;
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

/// What the launcher asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// A name of [`runs`]; none when there was no run.
    pub run: Option<String>,
    /// Version and commit.
    pub build: String,
    /// The size of the screen that the launcher is on.
    pub screen: Option<(u32, u32)>,
}

/// A report that was made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub zip: PathBuf,
    /// The zip's own size.
    pub size: u64,
    /// The files in it, each with its size before it is packed.
    pub files: Vec<(String, u64)>,
    /// Files that are there and did not go in, each with the reason.
    pub left_out: Vec<(String, String)>,
    /// The address of the bug form, with the fields filled in that say nothing personal.
    pub form: String,
}

/// Makes the zip. An error is for the player.
pub fn make(data: &Path, asked: &Asked) -> Result<Report, String> {
    let known = Known::here(data, game_dir(data).as_deref());
    make_with(data, asked, known, &Computer::here(), SystemTime::now())
}

fn make_with(
    data: &Path,
    asked: &Asked,
    mut known: Known,
    computer: &Computer,
    now: SystemTime,
) -> Result<Report, String> {
    let run = asked.run.as_deref().filter(|r| began(r).is_some());
    let session = run.map(|r| data.join("sessions").join(r));
    // Each file is read once: what is looked for in it, and what goes in, are the same bytes.
    let of_player = OF_PLAYER.iter().map(|f| Taken::read(&data.join(f.0), f.0.to_string(), f));
    let of_session = session.iter().flat_map(|dir| {
        OF_SESSION.iter().map(|f| Taken::read(&dir.join(f.0), format!("session/{}", f.0), f))
    });
    let mut taken: Vec<Taken> = of_player.chain(of_session).collect();
    let copy = taken.iter().position(|t| t.name == "session/game-log.txt" && matches!(t.text, Ok(Some(_))));
    let own_log = run.map_or(Ok(None), |r| own_log::of_run(data, r, game_dir(data).as_deref()));
    let copied = matches!((&own_log, copy), (Ok(Some(log)), Some(at)) if own_log::is_copied(log, &taken[at].bytes));
    let own_log = Taken {
        name: format!("session/{}", own_log::NAME),
        kind: Kind::Text,
        most: if copy.is_some() { OWN_LOG_TOO } else { OWN_LOG },
        text: own_log.and_then(|log| log.map(|bytes| Read::of(&bytes, Kind::Text)).transpose()),
        bytes: Vec::new(),
    };
    taken.push(own_log);

    let players = players(data, session.as_deref(), &taken);
    // All that can have a name in it stays out then: which ones are in it nobody knows.
    let no_names = players.as_ref().err().copied();
    known.players.extend(players.unwrap_or_default());
    let private = Private::new(&known);
    let modules = session.as_ref().map_or_else(String::new, |s| small_text(&s.join("modules.txt")));
    let logs = LOGS.iter().filter_map(|name| taken_text(&taken, name)).map(|t| (t.text.as_str(), t.long == 0));
    let others = others::can_be_named(&logs.collect::<Vec<_>>(), text_in(&taken, "session/crash.txt"));
    let graphics = graphics_of(&taken);
    if copied {
        // It is the same text.
        taken.pop();
    }

    let mut files: Vec<(String, String)> = Vec::new();
    let mut left_out: Vec<(String, String)> = Vec::new();
    for Taken { name, kind, most, text, .. } in taken {
        let has_names = !matches!(kind, Kind::Settings | Kind::Numbers { .. });
        let text = match text {
            Ok(None) => continue,
            Ok(Some(text)) => text,
            Err(why) => {
                left_out.push((name, why));
                continue;
            }
        };
        if others && LOGS.contains(&name.as_str()) {
            left_out.push((name, others::WHY.into()));
            continue;
        }
        let of_log = others && kind == Kind::Crash && crash::has_log(&text.text);
        match cleaned(text, kind, most, &private, &modules, others) {
            Ok(_) if has_names && no_names.is_some() => left_out.push((name, no_names.unwrap_or_default().into())),
            Ok(text) => {
                if of_log {
                    left_out.push((format!("the game's log in {name}"), others::WHY.into()));
                }
                files.push((name, text));
            }
            Err(why) => left_out.push((name, why)),
        }
    }

    // Not that of another run: the player can have changed the card.
    let graphics = graphics.or_else(|| computer.graphics.clone());
    // Cleaned before it is cut: a half name is not known.
    let graphics = graphics.and_then(|g| private.ours(&g)).unwrap_or_else(|| "not known".into());
    let graphics: String = graphics.chars().take(400).collect();
    let facts = private.mark_ours(&about_computer(asked, computer, &graphics))
        + &private.mark(&about(data, run, no_names, &files, &left_out));
    match private.finish(&facts) {
        Some(text) => files.insert(0, ("report.txt".into(), text)),
        None => left_out.insert(0, ("report.txt".into(), PERSONAL.into())),
    }

    let (day, clock) = date_of(&stamp(now));
    let bytes: Vec<(&str, &[u8])> = files.iter().map(|(n, t)| (n.as_str(), t.as_bytes())).collect();
    let packed = zip::pack(&bytes, day, clock).map_err(|e| format!("The zip could not be made: {e}."))?;
    let zip = put(data, &stamp(now), &packed)?;
    let form = form_address(&asked.build, computer, &graphics, asked.screen, &private);
    Ok(Report {
        zip,
        size: packed.len() as u64,
        files: files.into_iter().map(|(n, t)| (n, t.len() as u64)).collect(),
        left_out,
        form,
    })
}

/// Writes the zip under a name that is free.
fn put(data: &Path, stamp: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = data.join(FOLDER);
    let no = |e: std::io::Error| format!("The zip could not be written to {}: {e}.", dir.display());
    std::fs::create_dir_all(&dir).map_err(no)?;
    for n in 1..1000 {
        let more = if n > 1 { format!("-{n}") } else { String::new() };
        let path = dir.join(format!("open-r63-report-{stamp}{more}.zip"));
        if crate::setup::copy::write_new_whole(&path, bytes).map_err(no)? {
            return Ok(path);
        }
    }
    Err(format!("The zip could not be written to {}: every name is taken.", dir.display()))
}

/// Year, month and day, and the time, of a [`stamp`].
fn date_of(stamp: &str) -> ((u16, u16, u16), (u16, u16, u16)) {
    let n = |r: std::ops::Range<usize>| stamp.get(r).and_then(|s| s.parse().ok()).unwrap_or(0);
    ((n(0..4), n(4..6), n(6..8)), (n(9..11), n(11..13), n(13..15)))
}

// ---- The files

const NO_TEXT: &str = "it is no text";
const PERSONAL: &str = "something personal may still be in it";
const MANY_NAMES: &str = "there are too many names of players to take out";
const UNREAD_NAMES: &str = "the names of the players could not be read";
/// A line over this is no line of a log, and to look through it can take very long.
const LONGEST_LINE: usize = 64 * KB;

fn is_file(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// The bytes of a plain file; `None` when there is nothing of that name.
fn read(path: &Path, most: u64) -> Result<Option<Vec<u8>>, String> {
    let unreadable = |e: std::io::Error| match e.kind() {
        // The path would name the player's folders.
        std::io::ErrorKind::PermissionDenied => "it may not be read".to_string(),
        _ => "it could not be read".to_string(),
    };
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => return Ok(None),
        Err(e) => return Err(unreadable(e)),
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        return Err("it is no plain file".into());
    }
    let too_large = || Err(format!("it is over {}", size_text(most)));
    if meta.len() > most {
        return too_large();
    }
    let mut bytes = Vec::new();
    // It can grow while it is read.
    let file = std::fs::File::open(path).map_err(unreadable)?;
    file.take(most + 1).read_to_end(&mut bytes).map_err(unreadable)?;
    if bytes.len() as u64 > most {
        return too_large();
    }
    Ok(Some(bytes))
}

/// A small file that is only read to know something, also through a link; empty when it cannot be read.
fn small_text(path: &Path) -> String {
    let small = path.metadata().is_ok_and(|m| m.is_file() && m.len() <= SMALL);
    let file = small.then(|| std::fs::File::open(path).ok()).flatten();
    let mut bytes = Vec::new();
    if file.is_some_and(|f| f.take(SMALL).read_to_end(&mut bytes).is_err()) {
        bytes.clear();
    }
    any_text(&bytes)
}

/// The game's folder, as setup knows it.
fn game_dir(data: &Path) -> Option<PathBuf> {
    serde_json::from_str::<SetupState>(&small_text(&SetupState::path(data))).ok().map(|s| s.game_dir)
}

/// The text of a file, whatever it is written in: UTF-16, or line by line UTF-8 or one byte for each
/// letter, as the game writes on many systems. A letter that is cut at the end does not count, when
/// other letters show that the file is UTF-8; else it can be a whole one of one byte.
fn any_text(bytes: &[u8]) -> String {
    decoded(bytes).0
}

/// [`any_text`], and whether a line was in neither UTF-8 nor UTF-16.
fn decoded(bytes: &[u8]) -> (String, bool) {
    let mut one_byte = false;
    let wide = |b: &[u8], order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| order(*c)).collect();
        String::from_utf16_lossy(&units)
    };
    // One zero is no sign of anything.
    let zeros = |odd: usize| bytes.iter().skip(odd).step_by(2).filter(|b| **b == 0).count() > (bytes.len() / 5).max(1);
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ if zeros(1) && !zeros(0) => wide(bytes, u16::from_le_bytes),
        _ if zeros(0) && !zeros(1) => wide(bytes, u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            let mut out = String::with_capacity(bytes.len());
            for line in bytes.split_inclusive(|b| *b == b'\n') {
                match std::str::from_utf8(line) {
                    Ok(line) => out += line,
                    Err(e) => {
                        let whole = String::from_utf8_lossy(&line[..e.valid_up_to()]);
                        let utf_8 = !one_byte && !(out.is_ascii() && whole.is_ascii());
                        if e.error_len().is_none() && utf_8 {
                            out += &whole;
                        } else {
                            one_byte = true;
                            out.extend(line.iter().map(|b| char::from(*b)));
                        }
                    }
                }
            }
            out
        }
    };
    (text.replace('\0', ""), one_byte)
}

/// A file as it was read.
struct Taken {
    name: String,
    kind: Kind,
    most: usize,
    /// None when there is no such file; an error is the reason why it does not go in.
    text: Result<Option<Read>, String>,
    /// Of the session's copy of the game's log, to compare it.
    bytes: Vec<u8>,
}

impl Taken {
    fn read(path: &Path, name: String, (file, kind, most): &(&str, Kind, usize)) -> Self {
        let limit = match kind {
            Kind::Json | Kind::Settings => *most as u64,
            _ => TOO_LARGE,
        };
        let bytes = read(path, limit);
        let text = bytes.as_ref().map_err(String::clone).and_then(|b| b.as_deref().map(|b| Read::of(b, *kind)).transpose());
        let bytes = bytes.ok().flatten().filter(|_| *file == "game-log.txt").unwrap_or_default();
        Self { name, kind: *kind, most: *most, text, bytes }
    }
}

/// What was read of the file with this name in the zip.
fn taken_text<'a>(taken: &'a [Taken], name: &str) -> Option<&'a Read> {
    taken.iter().find(|t| t.name == name)?.text.as_ref().ok()?.as_ref()
}

/// Its text; empty when there is none.
fn text_in<'a>(taken: &'a [Taken], name: &str) -> &'a str {
    taken_text(taken, name).map_or("", |t| &t.text)
}

/// The text of a file, without the lines that cannot go in.
struct Read {
    text: String,
    /// Some of it is neither UTF-8 nor UTF-16: which letters its bytes stand for is a guess.
    guessed: bool,
    /// So many lines were too long.
    long: usize,
}

impl Read {
    fn of(bytes: &[u8], kind: Kind) -> Result<Self, String> {
        let (text, guessed) = decoded(bytes);
        let no_letter = |c: &char| c.is_control() && !"\n\r\t\u{1b}".contains(*c);
        if text.chars().filter(no_letter).count() * 20 > text.len() {
            return Err(NO_TEXT.into());
        }
        let mut text = text.replace("\r\n", "\n");
        let mut long = 0;
        if matches!(kind, Kind::Text | Kind::Crash) {
            // The last line may be half a one, and half a name is not known.
            text.truncate(text.rfind('\n').map_or(0, |at| at + 1));
            long = keep_lines(&mut text, |l| l.len() <= LONGEST_LINE);
        }
        Ok(Self { text, guessed, long })
    }
}

/// Drops the lines that are not to be kept, and says how many.
fn keep_lines(text: &mut String, keep: impl Fn(&str) -> bool) -> usize {
    let dropped = text.lines().filter(|l| !keep(l)).count();
    if dropped > 0 {
        *text = text.split_inclusive('\n').filter(|l| keep(l.trim_end_matches('\n'))).collect();
    }
    dropped
}

/// The file as it goes into the zip. An error is the reason why it does not go in. With `others`, other
/// people can be named in the game's log.
fn cleaned(read: Read, kind: Kind, most: usize, private: &Private, modules: &str, others: bool) -> Result<String, String> {
    let Read { mut text, guessed, long } = read;
    let mut left = String::new();
    if long > 0 {
        left += &format!("# {long} lines over {} were left out.\n", size_text(LONGEST_LINE as u64));
    }
    if guessed && private.has_other_letters() {
        let n = keep_lines(&mut text, str::is_ascii);
        left += &format!("# {n} lines were left out: their letters cannot be read for certain, and a name can be in them.\n");
    }
    let personal = || PERSONAL.to_string();
    // Cut before it is cleaned, to be done soon, and again as the marks can be longer than the names.
    let of_text = |text: &str, clean: &dyn Fn(&str) -> Option<String>| {
        let (cut, rest) = newest(text, most);
        let clean = clean(rest).ok_or_else(personal)?;
        let (more, rest) = newest(&clean, most);
        Ok::<_, String>(note_of_cut(cut + more) + &left + rest)
    };
    let out = match kind {
        Kind::Text => of_text(&text, &|t| private.text(t))?,
        Kind::Crash => {
            of_text(&crash::known(&text, modules, private, others), &|t| private.finish(&private.mark_plain(t)))?
        }
        Kind::Settings => private.text(&settings_only(&text)).ok_or_else(personal)?,
        Kind::Json => {
            let v: Value = serde_json::from_str(&text).map_err(|_| "it is damaged".to_string())?;
            private.json(&v).ok_or_else(personal)? + "\n"
        }
        Kind::Lines => {
            // What the run began with is worth more than the lines after it.
            let first = text.lines().next().unwrap_or_default();
            let (cut, rest) = newest(&text, most.saturating_sub(first.len()));
            let mut out = String::new();
            let mut damaged = 0;
            let lines = (cut > 0).then_some(first).into_iter().chain(rest.lines());
            for line in lines.filter(|l| !l.trim().is_empty()) {
                match serde_json::from_str::<Value>(line) {
                    Ok(v) => {
                        out += &private.json(&v).ok_or_else(personal)?;
                        out.push('\n');
                    }
                    Err(_) => damaged += 1,
                }
            }
            let mut note = |what: String| out += &(serde_json::json!({ "kind": "report", "note": what }).to_string() + "\n");
            if cut > 0 {
                note(format!("the oldest {} after the first line were cut", size_text(cut as u64)));
            }
            if damaged > 0 {
                note(format!("{damaged} damaged lines were left out"));
            }
            out
        }
        Kind::Numbers { head } => numbers_only(&text, head, most),
    };
    // Only an address or a name in very many places makes a file so much longer.
    if out.len() > most + most / 4 {
        return Err(format!("it is over {}", size_text(most as u64)));
    }
    Ok(out)
}

fn note_of_cut(cut: usize) -> String {
    if cut > 0 { format!("# The oldest {} of this file were cut.\n", size_text(cut as u64)) } else { String::new() }
}

/// The lines of numbers: with `head` under the names that this program writes over them, and as many
/// in a line as there are names. The last line can be half written, and half a number is a wrong one.
fn numbers_only(text: &str, head: bool, most: usize) -> String {
    let names = crate::devenv::hostmem::CSV_HEADER.trim_end();
    let whole = text.rfind('\n').map_or("", |at| &text[..=at]);
    let columns = if head { names.split(',').count() } else { 1 };
    let (cut, rest) = newest(whole, most);
    let numbers = |l: &&str| {
        l.bytes().any(|b| b.is_ascii_digit())
            && l.split(',').count() == columns
            && l.split(',').all(|n| n.is_empty() || n.trim().parse::<f64>().is_ok())
    };
    let mut out = note_of_cut(cut);
    let first = whole.lines().next().filter(|l| head && *l == names);
    for line in first.into_iter().chain(rest.lines().filter(numbers)) {
        out += line;
        out.push('\n');
    }
    out
}

/// How many bytes were cut from the start of the text, and the rest from the start of a line on.
fn newest(text: &str, most: usize) -> (usize, &str) {
    if text.len() <= most {
        return (0, text);
    }
    let mut from = text.len() - most;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let from = text[from..].find('\n').map_or(text.len(), |n| from + n + 1);
    (from, &text[from..])
}

/// The settings as this program reads them, not the lines themselves.
fn settings_only(text: &str) -> String {
    let (settings, not_known) = crate::settings::parse(text);
    let mut out = String::from("# The settings as the program reads them; those not in the file are the defaults.\n");
    for (key, value) in settings.to_json().as_object().into_iter().flatten() {
        out += &format!("{key} = {value}\n");
    }
    if !not_known.is_empty() {
        out += &format!("# Lines that are no known settings: {}. They were left out.\n", not_known.len());
    }
    out
}

/// The names that the player has in the game: in the `user.ini` files and in what the run wrote. An
/// error says why they are not known: there are more than can be looked for, or a file cannot be read.
fn players(data: &Path, session: Option<&Path>, taken: &[Taken]) -> Result<Vec<String>, &'static str> {
    let mut out = BTreeSet::new();
    let mut ini = Vec::new();
    let start = session.map(|s| s.join("start-overlay"));
    for dir in [data.join("overlay"), data.join("overlays")].into_iter().chain(start) {
        user_inis(&dir, 0, &mut ini)?;
    }
    for name in LOGS.into_iter().chain(["session/crash.txt"]) {
        players_in(text_in(taken, name), false, &mut out);
    }
    // As the strings are, not as they are written: a name ends at the end of its line.
    for line in text_in(taken, "session/events.jsonl").lines() {
        let low = line.to_ascii_lowercase();
        if !low.contains("name") && !low.contains("login") {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            strings_of(&v, &mut |s| if s.len() <= LONGEST_LINE { players_in(s, false, &mut out) });
        }
    }
    if ini.len() > MANY {
        return Err(MANY_NAMES);
    }
    if let Some(game) = game_dir(data) {
        for path in [&["Save", "Profiles", "user.ini"][..], &["System", "user.ini"]] {
            let first = vec![game.clone()];
            ini.extend(path.iter().fold(first, |all, name| all.iter().flat_map(|dir| spelled(dir, name)).collect()));
        }
    }
    for file in ini.iter().filter(|f| !f.is_dir()) {
        let mut bytes = Vec::new();
        // To open a pipe can wait for ever.
        let open = if file.is_file() { std::fs::File::open(file) } else { Err(std::io::ErrorKind::NotFound.into()) };
        let read = open.and_then(|f| f.take(SMALL + 1).read_to_end(&mut bytes));
        if read.is_err() || bytes.len() as u64 > SMALL {
            return Err(UNREAD_NAMES);
        }
        players_in(&any_text(&bytes), true, &mut out);
    }
    if out.len() > MOST_PLAYERS { Err(MANY_NAMES) } else { Ok(out.into_iter().collect()) }
}

/// What a folder has of this name, in every spelling: on Linux there can be more than one.
fn spelled(dir: &Path, name: &str) -> Vec<PathBuf> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter(|e| e.file_name().eq_ignore_ascii_case(name)).map(|e| e.path()).collect()
}

/// Every string in a JSON document.
fn strings_of(v: &Value, found: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => found(s),
        Value::Array(all) => all.iter().for_each(|v| strings_of(v, found)),
        Value::Object(all) => all.values().for_each(|v| strings_of(v, found)),
        _ => {}
    }
}

/// The `user.ini` files below a folder: one more than [`MANY`] says that there are too many. An error
/// when a folder is there and cannot be looked into.
fn user_inis(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) -> Result<(), &'static str> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let all = match std::fs::read_dir(dir) {
        Ok(all) => all,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => return Ok(()),
        Err(_) => return Err(UNREAD_NAMES),
    };
    for e in all.flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() && deep < 5 => user_inis(&e.path(), deep + 1, out)?,
            Ok(t) if !t.is_dir() && e.file_name().eq_ignore_ascii_case("user.ini") && out.len() <= MANY => out.push(e.path()),
            _ => {}
        }
    }
    Ok(())
}

/// The graphics card that a run drew with.
fn graphics_of(taken: &[Taken]) -> Option<String> {
    let events = text_in(taken, "session/events.jsonl").lines().filter(|l| l.contains("\"gpu\""));
    let mut events = events.filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let of_events = events.find(|v| v["kind"] == "gpu").and_then(|v| computer::of_session(&v));
    of_events.or_else(|| computer::of_session(&crash::graphics(text_in(taken, "session/crash.txt"))?))
}

// ---- The first file

/// `key: value`, in one line.
fn line_of(key: &str, value: &str) -> String {
    format!("{key}: {}\n", value.replace(['\n', '\r'], " "))
}

fn about_computer(asked: &Asked, computer: &Computer, graphics: &str) -> String {
    let screen = asked.screen.map_or("not known".into(), |(w, h)| format!("{w} x {h}"));
    [
        ("Open-R63", asked.build.as_str()),
        ("System", &computer.system),
        ("Platform", computer.platform.in_form()),
        ("Processor", &computer.processor),
        ("Graphics card", graphics),
        ("Screen", &screen),
    ]
    .map(|(key, value)| line_of(key, value))
    .concat()
}

/// The rest of the first file. With `no_names`, the reason why the names of the players are not known,
/// no sentence of the last run goes in.
fn about(
    data: &Path,
    run: Option<&str>,
    no_names: Option<&str>,
    files: &[(String, String)],
    left_out: &[(String, String)],
) -> String {
    let mut out = String::new();
    let mut say = |key: &str, value: &str| out += &line_of(key, value);
    let settings = crate::settings::parse(&small_text(&data.join("settings.toml"))).0;
    say("Game speed mode, the setting", settings.exec.name());
    if let Some(forced) = std::env::var_os("RS3_EXEC") {
        say("Game speed mode, RS3_EXEC", forced_mode(&forced.to_string_lossy()));
    }
    let profiles = profiles(data);
    let last: Option<LastRun> = serde_json::from_str(&small_text(&LastRun::path(data))).ok();
    match &last {
        None => say("Last run", "none is known"),
        Some(l) => {
            let how = match (l.ok, l.reached_menu) {
                (true, _) => "ended well",
                (_, true) => "ended with an error",
                (_, false) => "ended before its menu",
            };
            say("Last run", how);
            let shown = |name: &str| match profiles.iter().find(|(n, ..)| n == name) {
                Some((_, shown, _)) => shown.clone(),
                None if crate::names::is_known(name) => crate::names::shown(name, None),
                None => "one that is not there now".into(),
            };
            say("Last run, profile", &l.profile.as_deref().map_or("none".into(), shown));
            let mode = match l.exec.as_deref() {
                Some("native") => "fast (native)",
                Some("jit") => "safe (jit)",
                _ => "not known",
            };
            say("Last run, game speed mode", mode);
            for (key, text) in [
                ("Last run, why not the fast mode", &l.exec_reason),
                ("Last run, error", &l.error),
                ("Last run, graphics card lost", &l.graphics_lost),
            ] {
                if let Some(t) = text {
                    say(key, no_names.unwrap_or(t));
                }
            }
        }
    }
    say("Session in this report", run.unwrap_or("none"));

    out += "\nMod profiles\n";
    for (_, shown, what) in &profiles {
        out += &format!("  {shown}{what}\n");
    }
    let mut mods: Vec<String> = std::fs::read_dir(data.join("mods"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .take(MANY)
        .collect();
    mods.sort();
    out += &format!("\nMods\n  {}\n", if mods.is_empty() { "none".into() } else { mods.join("\n  ") });

    out += "\nFiles\n";
    for (name, text) in files {
        out += &format!("  {name}, {}\n", size_text(text.len() as u64));
    }
    for (name, why) in left_out {
        out += &format!("  {name} was left out: {why}\n");
    }
    out += "\nFolders and names were taken out: <data> is the player folder, <game> the game's folder,\n\
            <folder> any other one.\n";
    out
}

/// Every profile: its name, what stands for it here, and its mods. A name or a title that the player
/// typed does not go in.
fn profiles(data: &Path) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut own = 0;
    for name in ModProfile::list(data).into_iter().take(MANY) {
        let file = data.join("mod-profiles").join(format!("{name}.json"));
        // This one has no file.
        let vanilla = (name == "vanilla").then(|| Ok(ModProfile::vanilla()));
        let what = match vanilla.unwrap_or_else(|| serde_json::from_str(&small_text(&file))) {
            Ok(p) if p.layers.is_empty() => format!(" [{}]: no mods", p.mod_keyword),
            Ok(p) => format!(" [{}]: {}", p.mod_keyword, p.layers.join(", ")),
            Err(_) => ": its file is damaged".into(),
        };
        let shown = match crate::names::is_known(&name) {
            true => crate::names::shown(&name, None),
            false => {
                own += 1;
                format!("profile {own}")
            }
        };
        out.push((name, shown, what));
    }
    out
}

/// What `RS3_EXEC` asks for. What it says when that is nothing we know can be anything.
fn forced_mode(value: &str) -> &'static str {
    use crate::backend::Choice;
    match crate::backend::asked(Some(value)) {
        Some(Choice::Native) => "native",
        Some(Choice::Jit) => "jit",
        Some(Choice::Auto) => "auto",
        None => "not a mode that is known",
    }
}

/// `12 KB`, for the player.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_024_000 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)),
    }
}

// ---- The form

/// The most that an address has. Browsers and GitHub take more.
const LONGEST_ADDRESS: usize = 1800;
/// The most letters of one field.
const LONGEST_FIELD: usize = 240;
/// The most of what a graphics card is called: it comes from the driver.
const LONGEST_CARD: usize = 80;

/// The bug form without anything filled in.
pub fn plain_form() -> String {
    format!("https://github.com/{REPO}/issues/new?template=bug_report.yml")
}

fn form_address(
    build: &str,
    computer: &Computer,
    graphics: &str,
    screen: Option<(u32, u32)>,
    private: &Private,
) -> String {
    let screen = screen.map_or(String::new(), |(w, h)| format!(", screen {w} x {h}"));
    let platform = computer.platform.in_form();
    let graphics = private.ours(graphics).unwrap_or_else(|| "not known".into());
    let graphics: String = graphics.chars().take(LONGEST_CARD).collect();
    let details = format!("{platform}: {}, {}, {graphics}{screen}", computer.system, computer.processor);
    let mut out = plain_form();
    for (field, value) in [("version", build), ("platform", platform), ("platform-details", &details)] {
        let Some(value) = private.ours(value) else { continue };
        let value: String = value.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST_FIELD).collect();
        let more = format!("&{field}={}", encoded(&value));
        if out.len() + more.len() <= LONGEST_ADDRESS {
            out += &more;
        }
    }
    out
}

/// A value for the query of an address.
fn encoded(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(char::from(b)),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

#[cfg(test)]
mod tests;
