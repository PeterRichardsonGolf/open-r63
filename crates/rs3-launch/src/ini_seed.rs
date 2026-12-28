//! The overlay's own copies of the game's ini files, seeded from the same tree the game would
//! read them from: the top-most mod layer that has the file, else the game. A layer's
//! `RavenShield.ini` or `user.ini` is the mod pack's settings (its console class, cache sizes,
//! key bindings), so a copy started from the vanilla file silently drops them.
//!
//! The overlay's `RavenShield.ini` carries a seed record beside it (`RavenShield.ini.rs3-seed`:
//! the hash of the text we wrote and where it came from). A file that still hashes to the record
//! is ours and unchanged, so it can be re-seeded when the layers change; anything else is the
//! player's (or the game's own rewrite of it) and is never overwritten. `reseed-ini` merges such
//! a file with the layer's by hand, with a diff and a backup.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// The name of the seeded file.
const INI: &str = "RavenShield.ini";
/// The record's file name suffix, appended to [`INI`].
const RECORD: &str = ".rs3-seed";
/// The suffix of the note that [`retire_twi_console`] leaves: the console it (or the seed) took out. An empty one
/// says that there is none to put back (see [`note_old_console`]).
const CONSOLE_NOTE: &str = ".rs3-console";

/// FNV-1a, 64 bit: a stable fingerprint of a seeded text (not a security boundary).
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The seed text for the windowed run (as in the oracle) from `text`.
pub fn windowed(text: &str) -> String {
    text.replace("StartupFullscreen=True", "StartupFullscreen=False")
}

/// The game's own player console class, used when the game's ini does not say.
const DEFAULT_CONSOLE: &str = "R6Game.R6Console";

/// The `PlayerConsole` values of `text`.
fn player_consoles(text: &str) -> Vec<String> {
    parse(text).remove(&("engine.engine".to_string(), "playerconsole".to_string())).map_or_else(Vec::new, |e| e.2)
}

/// The player console `text` names, when that is Twi's.
fn twi_console(text: &str) -> Option<String> {
    player_consoles(text).into_iter().find(|v| v.to_ascii_lowercase().contains("advancedconsole"))
}

/// Whether `text` names Twi's console as the player console.
fn has_twi_console(text: &str) -> bool {
    twi_console(text).is_some()
}

/// `text` with `PlayerConsole` set to the game's own console when it names Twi's: the smart-target
/// mod has its own squad commands (with Twi's names), and his console draws an icon over the mod's
/// tags and holds a single selection. Anything else, including another mod's console, is left alone.
pub fn without_twi_console(text: &str, game_console: &str) -> String {
    if !has_twi_console(text) {
        return text.to_string();
    }
    set_values(text, "Engine.Engine", "PlayerConsole", &[game_console.to_string()])
}

/// The game's own `PlayerConsole` (the vanilla ini's), else [`DEFAULT_CONSOLE`].
fn game_console(game: &Path, sys: &str) -> String {
    find_ci(game, &[sys, INI])
        .and_then(|p| read_text(&p).ok())
        .and_then(|t| {
            parse(&t)
                .get(&("engine.engine".to_string(), "playerconsole".to_string()))
                .and_then(|e| e.2.first().cloned())
        })
        .filter(|v| !v.is_empty() && !v.to_ascii_lowercase().contains("advancedconsole"))
        .unwrap_or_else(|| DEFAULT_CONSOLE.to_string())
}

/// Whether Twi's console is to be dropped: the smart-target layer is on, and `RS3_KEEP_TWI_CONSOLE=1`
/// (for testing the mod's fallback with his console active) is not set.
fn drop_twi_console(layers: &[PathBuf]) -> bool {
    drop_twi_console_with(layers, keep_twi_console())
}

fn keep_twi_console() -> bool {
    std::env::var("RS3_KEEP_TWI_CONSOLE").as_deref() == Ok("1")
}

fn drop_twi_console_with(layers: &[PathBuf], keep: bool) -> bool {
    crate::smarttarget::enabled(layers) && !keep
}

/// The seed text for a start: windowed, and without Twi's console when `drop` says so.
fn seed_text(text: &str, game: &Path, sys: &str, drop: bool) -> String {
    let w = windowed(text);
    if drop { without_twi_console(&w, &game_console(game, sys)) } else { w }
}

/// With the smart-target layer on, an overlay `RavenShield.ini` that still names Twi's console (the
/// player's copy, which the seed never overwrites) gets that one key set to the game's own console. The
/// old file is saved beside it. `Some(backup)` when it changed something. A note keeps the console
/// that was there, or that the layers' own ini names, for [`restore_twi_console`].
pub fn retire_twi_console(game: &Path, layers: &[PathBuf], overlay: &Path) -> io::Result<Option<PathBuf>> {
    if !drop_twi_console(layers) {
        return Ok(None);
    }
    let sys = system_name(game);
    let file = overlay.join(&sys).join(INI);
    let Ok(text) = read_text(&file) else { return Ok(None) };
    let layers_own = || seed_source(game, layers, &[&sys, INI]).and_then(|(p, _)| read_text(&p).ok());
    if let Some(console) = twi_console(&text).or_else(|| twi_console(&layers_own()?)) {
        std::fs::write(file.with_file_name(format!("{INI}{CONSOLE_NOTE}")), console)?;
    }
    if !has_twi_console(&text) {
        return Ok(None);
    }
    let backup = backup_path(&file);
    std::fs::copy(&file, &backup)?;
    std::fs::write(&file, without_twi_console(&text, &game_console(game, &sys)))?;
    Ok(Some(backup))
}

/// The newest copy that [`backup_path`] named beside `file`: its time in seconds, and its text.
fn newest_backup(file: &Path) -> Option<(u64, String)> {
    let prefix = format!("{}.bak-", file.file_name()?.to_string_lossy());
    let mut found: Vec<((u64, u64), PathBuf)> = std::fs::read_dir(file.parent()?)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let time = name.strip_prefix(&prefix)?;
            let (secs, n) = time.split_once('-').unwrap_or((time, "0"));
            Some(((secs.parse().ok()?, n.parse().ok()?), e.path()))
        })
        .collect();
    found.sort();
    let ((secs, _), path) = found.pop()?;
    Some((secs, read_text(&path).ok()?))
}

/// When a file was last written, in seconds. `None`: there is none.
fn written(file: &Path) -> Option<u64> {
    let time = file.metadata().ok()?.modified().ok()?;
    Some(time.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

/// The first release took Twi's console out of the overlay's `RavenShield.ini` without a note, so a start with the
/// smart-target layer off could not put it back. Once per overlay, before anything else is seeded: when there is no
/// note, writes the one that release should have left. Its evidence is the seed record (the text it wrote is the
/// layers' ini without his console) or the copy it saved just before the change. Such a copy is newer than the seed
/// record: whatever else saves one (a new seed, `reseed-ini`) writes the record after it, and then the player may
/// have taken the console out himself. No evidence: an empty note, so a console the player picks later is never
/// taken for that release's work.
pub fn note_old_console(game: &Path, layers: &[PathBuf], overlay: &Path) -> io::Result<()> {
    let sys = system_name(game);
    let file = overlay.join(&sys).join(INI);
    let note = file.with_file_name(format!("{INI}{CONSOLE_NOTE}"));
    if layers.is_empty() || !file.is_file() || note.exists() {
        return Ok(());
    }
    let record_file = file.with_file_name(format!("{INI}{RECORD}"));
    let seeded = || {
        let record = read_record(&record_file).filter(|r| !r.merged)?;
        let (src, _) = seed_source(game, layers, &[&sys, INI])?;
        let text = read_text(&src).ok()?;
        let console = twi_console(&text)?;
        (record.hash == fingerprint(seed_text(&text, game, &sys, true).as_bytes())).then_some(console)
    };
    let saved = || {
        let (secs, text) = newest_backup(&file)?;
        written(&record_file).is_none_or(|record| record < secs).then(|| twi_console(&text))?
    };
    let console = seeded().or_else(saved);
    crate::setup::copy::write_whole(&note, console.unwrap_or_default().as_bytes())
}

/// The smart-target layer is off again: puts the console that [`retire_twi_console`] noted back, when
/// the overlay's `RavenShield.ini` still names the game's own (another console is the player's
/// choice). The note is used once and is empty then. Returns whether it changed the file.
pub fn restore_twi_console(game: &Path, layers: &[PathBuf], overlay: &Path) -> io::Result<bool> {
    if drop_twi_console(layers) {
        return Ok(false);
    }
    let sys = system_name(game);
    let file = overlay.join(&sys).join(INI);
    let note = file.with_file_name(format!("{INI}{CONSOLE_NOTE}"));
    let (Ok(console), Ok(text)) = (read_text(&note), read_text(&file)) else { return Ok(false) };
    if console.trim().is_empty() {
        return Ok(false);
    }
    let own = game_console(game, &sys);
    let is_own = player_consoles(&text).iter().any(|v| v.trim().eq_ignore_ascii_case(own.trim()));
    if is_own {
        std::fs::write(&file, set_values(&text, "Engine.Engine", "PlayerConsole", &[console]))?;
    }
    std::fs::write(&note, "")?;
    Ok(is_own)
}

/// `base` joined with `rel` matching each component's case-insensitively, when it exists.
pub fn find_ci(base: &Path, rel: &[&str]) -> Option<PathBuf> {
    let mut at = base.to_path_buf();
    for part in rel {
        let direct = at.join(part);
        at = if direct.exists() {
            direct
        } else {
            std::fs::read_dir(&at)
                .ok()?
                .flatten()
                .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?
                .path()
        };
    }
    Some(at)
}

/// Where a seed for `rel` (components under the install root) comes from, as `(file, name)`:
/// the last layer that has it, else the game. The name is the layer folder, or `game`.
pub fn seed_source(game: &Path, layers: &[PathBuf], rel: &[&str]) -> Option<(PathBuf, String)> {
    layers
        .iter()
        .rev()
        .chain(std::iter::once(&game.to_path_buf()))
        .find_map(|base| {
            let name = if base == game {
                "game".to_string()
            } else {
                base.file_name().map_or_else(|| "layer".into(), |n| n.to_string_lossy().into_owned())
            };
            find_ci(base, rel).filter(|p| p.is_file()).map(|p| (p, name))
        })
}

/// The game's stock defaults, `<system>/Default.ini`, for a game folder without its own
/// `RavenShield.ini` (the original game makes it from them on its first start).
fn default_ini(game: &Path, sys: &str) -> Option<(PathBuf, String)> {
    find_ci(game, &[sys, "Default.ini"]).filter(|p| p.is_file()).map(|p| (p, "game".to_string()))
}

/// The `system` folder's name in the game install (its own spelling).
fn system_name(game: &Path) -> String {
    win_api::run::system_dir(game)
        .file_name()
        .map_or_else(|| "system".into(), |n| n.to_string_lossy().into_owned())
}

fn read_text(path: &Path) -> io::Result<String> {
    Ok(String::from_utf8_lossy(&crate::builtin_layers::read_file(path)?).into_owned())
}

/// What a start did to the overlay's `RavenShield.ini`.
#[derive(Debug, PartialEq, Eq)]
pub enum Seeded {
    /// No file yet: written from `from`.
    Created { from: String },
    /// A seeded copy nobody changed, now written again from `from` (the old file is saved as
    /// `backup`).
    Reseeded { from: String, backup: PathBuf },
    /// A seeded copy nobody changed that is already what the layers give.
    Current,
    /// The player's file: left alone. `hint` when the layers have an ini it never got.
    Kept { hint: bool },
}

/// What the seed record says: the hash of the text written, where it came from, and whether
/// it is a merge with the player's changes (`reseed-ini`), which later starts never replace.
struct Record {
    hash: u64,
    from: String,
    merged: bool,
}

fn record_text(hash: u64, from: &str, merged: bool) -> String {
    format!("hash={hash:016x}\nfrom={from}\nmerged={}\n", u8::from(merged))
}

fn read_record(path: &Path) -> Option<Record> {
    let text = read_text(path).ok()?;
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
    Some(Record {
        hash: u64::from_str_radix(&get("hash=")?, 16).ok()?,
        from: get("from=")?,
        merged: get("merged=").as_deref() == Some("1"),
    })
}

fn backup_path(file: &Path) -> PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut n = 0;
    loop {
        let suffix = if n == 0 { String::new() } else { format!("-{n}") };
        let p = file.with_file_name(format!("{name}.bak-{secs}{suffix}"));
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// Seeds the overlay's `RavenShield.ini`: windowed, as in the oracle, started from the top
/// layer's file (else the game's). See the module docs for when an existing copy is replaced.
pub fn seed_overlay_ini(game: &Path, layers: &[PathBuf], overlay: &Path) -> io::Result<Seeded> {
    let sys = system_name(game);
    let out_dir = overlay.join(&sys);
    let out = out_dir.join(INI);
    let record = out_dir.join(format!("{INI}{RECORD}"));
    let rel = [sys.as_str(), INI];
    let (src, from) = seed_source(game, layers, &rel)
        .or_else(|| default_ini(game, &sys))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{sys}/{INI} not found")))?;
    let wanted = seed_text(&read_text(&src)?, game, &sys, drop_twi_console(layers));
    let write = |text: &str, from: &str| -> io::Result<()> {
        std::fs::create_dir_all(&out_dir)?;
        std::fs::write(&out, text)?;
        std::fs::write(&record, record_text(fingerprint(text.as_bytes()), from, false))
    };
    if !out.exists() {
        write(&wanted, &from)?;
        return Ok(Seeded::Created { from });
    }
    let have = crate::builtin_layers::read_file(&out)?;
    let have_hash = fingerprint(&have);
    let vanilla = || {
        seed_source(game, &[], &rel)
            .or_else(|| default_ini(game, &sys))
            .and_then(|(p, _)| read_text(&p).ok())
            .map(|v| seed_text(&v, game, &sys, drop_twi_console(layers)))
    };
    // Ours and unchanged: the record says so. Without a record (a file from before records) it
    // is ours when it is exactly the vanilla seed the old launcher wrote.
    let record_now = read_record(&record);
    let unchanged = match &record_now {
        Some(r) => !r.merged && r.hash == have_hash,
        None => vanilla().is_some_and(|v| fingerprint(v.as_bytes()) == have_hash),
    };
    if !unchanged {
        let seen = record_now.as_ref().is_some_and(|r| r.merged || r.from == from);
        let hint = !seen && vanilla().is_some_and(|v| v != wanted);
        return Ok(Seeded::Kept { hint });
    }
    if have == wanted.as_bytes() {
        std::fs::write(&record, record_text(have_hash, &from, false))?;
        return Ok(Seeded::Current);
    }
    let backup = backup_path(&out);
    std::fs::copy(&out, &backup)?;
    write(&wanted, &from)?;
    Ok(Seeded::Reseeded { from, backup })
}

/// Logs what [`seed_overlay_ini`] did, in the launcher's voice.
pub fn log_seeded(outcome: &Seeded) {
    match outcome {
        Seeded::Created { from } if from != "game" => {
            eprintln!("[ini] seeded RavenShield.ini from layer {from}");
        }
        Seeded::Reseeded { from, backup } => eprintln!(
            "[ini] RavenShield.ini was the unchanged vanilla seed: re-seeded from {from} (old copy: {})",
            backup.display()
        ),
        Seeded::Kept { hint: true } => eprintln!(
            "[ini] the overlay's RavenShield.ini predates this profile's layer ini and has your changes; \
             run `rs3 overlay reseed-ini --profile <name>` to see the merge"
        ),
        _ => {}
    }
}

/// One `[section] key` whose values differ between two texts.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub section: String,
    pub key: String,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

type Keyed = BTreeMap<(String, String), (String, String, Vec<String>)>;

/// Every `key=value` by (section, key) lowercase, with the spellings and the values in order
/// (a key may repeat: `Paths=`, `Aliases[0]=`...). Comments and blank lines are skipped.
fn parse(text: &str) -> Keyed {
    let mut map = Keyed::new();
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_string();
        } else if !line.starts_with(';')
            && let Some((k, v)) = raw.split_once('=')
        {
            let key = k.trim();
            let e = map
                .entry((section.to_ascii_lowercase(), key.to_ascii_lowercase()))
                .or_insert_with(|| (section.clone(), key.to_string(), Vec::new()));
            e.2.push(v.trim_end_matches(['\r', '\n']).to_string());
        }
    }
    map
}

/// The differences from `a` to `b`: keys with other values, added or removed.
pub fn changes(a: &str, b: &str) -> Vec<Change> {
    let (pa, pb) = (parse(a), parse(b));
    let mut out = Vec::new();
    for (id, (section, key, old)) in &pa {
        let new = pb.get(id).map(|e| e.2.clone()).unwrap_or_default();
        if &new != old {
            out.push(Change { section: section.clone(), key: key.clone(), old: old.clone(), new });
        }
    }
    for (id, (section, key, new)) in &pb {
        if !pa.contains_key(id) {
            out.push(Change { section: section.clone(), key: key.clone(), old: Vec::new(), new: new.clone() });
        }
    }
    out
}

/// `text` with every line of `key` in `section` replaced by one line per value (at the first
/// one's place; at the end of the section, or a new section, when there is none).
pub(crate) fn set_values(text: &str, section: &str, key: &str, values: &[String]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let new_lines = |out: &mut Vec<String>| {
        out.extend(values.iter().map(|v| format!("{key}={v}{eol}")));
    };
    let mut out: Vec<String> = Vec::new();
    let (mut inside, mut found_section, mut done) = (false, false, false);
    let mut end_of_section = None;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.eq_ignore_ascii_case(section);
            found_section |= inside;
        } else if inside
            && !line.starts_with(';')
            && raw.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        {
            if !done {
                new_lines(&mut out);
                done = true;
            }
            continue;
        }
        out.push(raw.to_string());
        // The insertion point: after the section's last key, or right after its header when it
        // has none yet.
        if inside && (line.starts_with('[') || !line.is_empty() && !line.starts_with(';')) {
            end_of_section = Some(out.len());
        }
    }
    if !done {
        if let (true, Some(at)) = (found_section, end_of_section) {
            if !out[at - 1].ends_with('\n') {
                out[at - 1].push_str(eol);
            }
            let mut add = Vec::new();
            new_lines(&mut add);
            out.splice(at..at, add);
        } else {
            if let Some(l) = out.last_mut()
                && !l.ends_with('\n')
            {
                l.push_str(eol);
            }
            if !found_section {
                out.push(format!("[{section}]{eol}"));
            }
            new_lines(&mut out);
        }
    }
    out.concat()
}

/// `layer` with the player's own changes laid over it. A key is the player's change when its
/// values in `player` differ from `vanilla` (the text the overlay was seeded from before layers
/// counted): the player (or the game, on exit) wrote it. Everything else comes from `layer`.
pub fn merge_player_changes(layer: &str, vanilla: &str, player: &str) -> String {
    let (pv, pp) = (parse(vanilla), parse(player));
    let mut merged = layer.to_string();
    for (id, (section, key, values)) in &pp {
        if pv.get(id).map(|e| &e.2) == Some(values) {
            continue;
        }
        if parse(&merged).get(id).map(|e| &e.2) == Some(values) {
            continue;
        }
        merged = set_values(&merged, section, key, values);
    }
    merged
}

/// A planned re-seed of the overlay's `RavenShield.ini`.
#[derive(Debug)]
pub struct Reseed {
    pub file: PathBuf,
    pub from: String,
    /// The overlay file now (empty when there is none).
    pub current: String,
    pub merged: String,
}

impl Reseed {
    /// The changes from the file now to the merged one.
    pub fn diff(&self) -> Vec<Change> {
        changes(&self.current, &self.merged)
    }

    /// Saves the file beside itself as `.bak-<time>` and writes the merged one.
    pub fn apply(&self) -> io::Result<Option<PathBuf>> {
        let backup = if self.file.exists() {
            let b = backup_path(&self.file);
            std::fs::copy(&self.file, &b)?;
            Some(b)
        } else {
            None
        };
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.file, &self.merged)?;
        let record = self.file.with_file_name(format!("{INI}{RECORD}"));
        std::fs::write(record, record_text(fingerprint(self.merged.as_bytes()), &self.from, true))?;
        Ok(backup)
    }
}

/// Plans the merge of the layers' `RavenShield.ini` with the player's changes in the overlay's.
pub fn plan_reseed(game: &Path, layers: &[PathBuf], overlay: &Path) -> Result<Reseed, String> {
    plan_reseed_with(game, layers, overlay, crate::smarttarget::enabled(layers))
}

/// [`plan_reseed`] where the caller knows whether SmartTarget plays: for a preview its layer may not be
/// written yet (see [`crate::builtin_layers::preview_layers`]).
pub fn plan_reseed_with(game: &Path, layers: &[PathBuf], overlay: &Path, smart_target: bool) -> Result<Reseed, String> {
    let drop = smart_target && !keep_twi_console();
    let sys = system_name(game);
    let rel = [sys.as_str(), INI];
    let (src, from) = seed_source(game, layers, &rel).ok_or_else(|| format!("{sys}/{INI} not found"))?;
    let (vanilla_path, _) = seed_source(game, &[], &rel).ok_or_else(|| format!("game {sys}/{INI} not found"))?;
    let io = |p: &Path, e: io::Error| format!("{}: {e}", p.display());
    let layer = seed_text(&read_text(&src).map_err(|e| io(&src, e))?, game, &sys, drop);
    let vanilla = seed_text(&read_text(&vanilla_path).map_err(|e| io(&vanilla_path, e))?, game, &sys, drop);
    let file = overlay.join(&sys).join(INI);
    let current = if file.exists() { read_text(&file).map_err(|e| io(&file, e))? } else { String::new() };
    let merged = if current.is_empty() { layer } else { merge_player_changes(&layer, &vanilla, &current) };
    Ok(Reseed { file, from, current, merged })
}

/// A diff a person can read: one block per changed key, `-` the file now, `+` what it becomes.
pub fn render_diff(changes: &[Change]) -> String {
    let mut s = String::new();
    for c in changes {
        s.push_str(&format!("[{}] {}\n", c.section, c.key));
        for v in &c.old {
            s.push_str(&format!("  - {v}\n"));
        }
        for v in &c.new {
            s.push_str(&format!("  + {v}\n"));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const VANILLA: &str = "[Engine.Engine]\r\nConsole=Engine.Console\r\nPlayerConsole=R6Game.R6Console\r\n[Core.System]\r\nCacheSizeMegs=32\r\nPaths=..\\System\\*.u\r\nPaths=..\\Maps\\*.rsm\r\n[WinDrv.WindowsClient]\r\nStartupFullscreen=True\r\nWindowedViewportX=800\r\n";
    const LAYER: &str = "[Engine.Engine]\r\nConsole=Engine.Console\r\nPlayerConsole=AdvancedCommands.AdvancedConsole\r\n[Core.System]\r\nCacheSizeMegs=64\r\nPurgeCacheDays=999\r\nPaths=..\\System\\*.u\r\nPaths=..\\Mods\\X\\*.u\r\n[WinDrv.WindowsClient]\r\nStartupFullscreen=True\r\nWindowedViewportX=800\r\n";

    fn tree(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let b = std::env::temp_dir().join(format!("rs3-iniseed-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&b);
        let (game, layer, overlay) = (b.join("game"), b.join("layer"), b.join("overlay"));
        fs::create_dir_all(game.join("system")).unwrap();
        fs::create_dir_all(layer.join("System")).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        fs::write(game.join("system/RavenShield.ini"), VANILLA).unwrap();
        (game, layer, overlay)
    }

    fn overlay_ini(overlay: &Path) -> String {
        fs::read_to_string(overlay.join("system/RavenShield.ini")).unwrap()
    }

    #[test]
    fn a_new_overlay_is_seeded_from_the_top_layer_windowed() {
        let (game, layer, overlay) = tree("top");
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        let other = layer.parent().unwrap().join("layer2");
        fs::create_dir_all(&other).unwrap(); // a layer without the file does not hide it
        let got = seed_overlay_ini(&game, &[layer.clone(), other], &overlay).unwrap();
        assert_eq!(got, Seeded::Created { from: "layer".into() });
        let text = overlay_ini(&overlay);
        assert!(text.contains("PlayerConsole=AdvancedCommands.AdvancedConsole"), "{text}");
        assert!(text.contains("CacheSizeMegs=64"));
        assert!(text.contains("StartupFullscreen=False"));
        assert_eq!(fs::read_to_string(game.join("system/RavenShield.ini")).unwrap(), VANILLA);
    }

    /// A layer folder that is a smart-target layer (the marker file the launcher looks for).
    fn smart_layer(layer: &Path) {
        fs::write(layer.join(crate::smarttarget::MARKER_FILE), "x").unwrap();
        fs::create_dir_all(layer.join("System")).unwrap();
        fs::write(layer.join("System/SmartTarget.u"), "x").unwrap();
    }

    #[test]
    fn the_smart_target_layer_does_not_seed_twis_console() {
        let (game, layer, overlay) = tree("smart");
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        smart_layer(&layer);
        seed_overlay_ini(&game, &[layer], &overlay).unwrap();
        let text = overlay_ini(&overlay);
        assert!(text.contains("PlayerConsole=R6Game.R6Console\r\n"), "{text}");
        assert!(!text.to_ascii_lowercase().contains("advancedconsole"), "{text}");
        assert!(text.contains("CacheSizeMegs=64"), "the rest of the pack's ini is kept");
        assert!(text.contains("Paths=..\\Mods\\X\\*.u"));
    }

    #[test]
    fn the_keep_switch_leaves_twis_console_alone() {
        let (_, layer, _) = tree("keep-switch");
        smart_layer(&layer);
        let layers = [layer];
        assert!(drop_twi_console_with(&layers, false));
        assert!(!drop_twi_console_with(&layers, true), "RS3_KEEP_TWI_CONSOLE=1 keeps it");
        assert!(!drop_twi_console_with(&[], false), "no smart-target layer: kept");
    }

    #[test]
    fn another_mods_console_is_left_alone() {
        let t = "[Engine.Engine]\r\nPlayerConsole=Other.OtherConsole\r\n";
        assert_eq!(without_twi_console(t, "R6Game.R6Console"), t);
        let twi = "[Engine.Engine]\r\nConsole=Engine.Console\r\nPlayerConsole=AdvancedCommands.AdvancedConsole\r\n[X]\r\nPlayerConsole=keep\r\n";
        assert_eq!(
            without_twi_console(twi, "R6Game.R6Console"),
            "[Engine.Engine]\r\nConsole=Engine.Console\r\nPlayerConsole=R6Game.R6Console\r\n[X]\r\nPlayerConsole=keep\r\n"
        );
    }

    #[test]
    fn a_players_overlay_ini_with_twis_console_is_retired_with_a_backup() {
        let (game, layer, overlay) = tree("retire");
        smart_layer(&layer);
        // The player's own copy (it differs from any seed), naming Twi's console.
        let mine = LAYER.replace("WindowedViewportX=800", "WindowedViewportX=1920");
        fs::create_dir_all(overlay.join("system")).unwrap();
        fs::write(overlay.join("system/RavenShield.ini"), &mine).unwrap();
        let backup = retire_twi_console(&game, std::slice::from_ref(&layer), &overlay).unwrap().expect("changed");
        assert_eq!(fs::read_to_string(backup).unwrap(), mine, "the old file is kept");
        let text = overlay_ini(&overlay);
        assert!(text.contains("PlayerConsole=R6Game.R6Console") && text.contains("WindowedViewportX=1920"), "{text}");
        // Nothing left to do the second time.
        assert_eq!(retire_twi_console(&game, std::slice::from_ref(&layer), &overlay).unwrap(), None);
    }

    #[test]
    fn twis_console_comes_back_when_the_smart_target_layer_is_off_again() {
        let (game, pack, overlay) = tree("console-back");
        fs::write(pack.join("System/RavenShield.ini"), LAYER).unwrap();
        let smart = pack.parent().unwrap().join("smart");
        fs::create_dir_all(&smart).unwrap();
        smart_layer(&smart);
        let on = [pack.clone(), smart];
        let start = |layers: &[PathBuf]| {
            seed_overlay_ini(&game, layers, &overlay).unwrap();
            retire_twi_console(&game, layers, &overlay).unwrap();
            restore_twi_console(&game, layers, &overlay).unwrap();
            overlay_ini(&overlay)
        };
        assert!(start(&on).contains("PlayerConsole=R6Game.R6Console"));
        // The game writes its ini again when it runs, so the seed no longer replaces it.
        let played = overlay_ini(&overlay).replace("WindowedViewportX=800", "WindowedViewportX=1920");
        fs::write(overlay.join("system/RavenShield.ini"), &played).unwrap();
        let text = start(std::slice::from_ref(&pack));
        assert!(text.contains("PlayerConsole=AdvancedCommands.AdvancedConsole") && text.contains("WindowedViewportX=1920"), "{text}");
        // Off stays off: the player's own choice of the game's console is kept from then on.
        fs::write(overlay.join("system/RavenShield.ini"), &played).unwrap();
        assert!(start(std::slice::from_ref(&pack)).contains("PlayerConsole=R6Game.R6Console"));
        assert!(start(&on).contains("PlayerConsole=R6Game.R6Console"));
    }

    /// The first release took his console out and left no note; the layer goes off at the first start after the update.
    #[test]
    fn twis_console_comes_back_after_a_release_that_left_no_note() {
        // It was in the layers' ini (the release's seed), or in the player's own (the release saved a copy of it).
        for seeded in [true, false] {
            let (game, pack, overlay) = tree(if seeded { "old-seed" } else { "old-copy" });
            fs::write(pack.join("System/RavenShield.ini"), LAYER).unwrap();
            let sys = overlay.join("system");
            fs::create_dir_all(&sys).unwrap();
            let without = without_twi_console(&windowed(LAYER), "R6Game.R6Console");
            if seeded {
                fs::write(sys.join("RavenShield.ini.rs3-seed"), record_text(fingerprint(without.as_bytes()), "layer", false)).unwrap();
            } else {
                fs::write(sys.join("RavenShield.ini.bak-5"), VANILLA).unwrap();
                fs::write(sys.join("RavenShield.ini.bak-100"), LAYER).unwrap();
            }
            let played = without.replace("WindowedViewportX=800", "WindowedViewportX=1920");
            fs::write(sys.join("RavenShield.ini"), &played).unwrap();
            let off = std::slice::from_ref(&pack);
            let start = || {
                note_old_console(&game, off, &overlay).unwrap();
                seed_overlay_ini(&game, off, &overlay).unwrap();
                restore_twi_console(&game, off, &overlay).unwrap();
                overlay_ini(&overlay)
            };
            let text = start();
            assert!(text.contains("PlayerConsole=AdvancedCommands.AdvancedConsole") && text.contains("WindowedViewportX=1920"), "{text}");
            // Once: the player's own pick of the game's console stays from then on.
            fs::write(sys.join("RavenShield.ini"), &played).unwrap();
            assert_eq!(start(), played);
        }
    }

    #[test]
    fn a_console_the_player_picked_is_not_taken_for_the_old_releases_work() {
        let (game, pack, overlay) = tree("old-choice");
        fs::write(pack.join("System/RavenShield.ini"), LAYER).unwrap();
        let sys = overlay.join("system");
        fs::create_dir_all(&sys).unwrap();
        // The release wrote his console (it ran without the smart-target layer); the player took it out.
        fs::write(sys.join("RavenShield.ini.rs3-seed"), record_text(fingerprint(windowed(LAYER).as_bytes()), "layer", false)).unwrap();
        let mine = without_twi_console(&windowed(LAYER), "R6Game.R6Console");
        fs::write(sys.join("RavenShield.ini"), &mine).unwrap();
        for _ in 0..2 {
            note_old_console(&game, std::slice::from_ref(&pack), &overlay).unwrap();
            restore_twi_console(&game, std::slice::from_ref(&pack), &overlay).unwrap();
            assert_eq!(overlay_ini(&overlay), mine);
            // A copy saved later proves nothing.
            fs::write(sys.join("RavenShield.ini.bak-100"), LAYER).unwrap();
        }
    }

    /// A copy that a new seed saved says nothing: the player took the console out later. The seed wrote its record
    /// after that copy. The release that took it out wrote no record.
    #[test]
    fn a_copy_that_a_new_seed_saved_is_no_evidence() {
        for seeds in [true, false] {
            let (game, pack, overlay) = tree(if seeds { "seeds-copy" } else { "releases-copy" });
            let sys = overlay.join("system");
            fs::create_dir_all(&sys).unwrap();
            fs::write(sys.join("RavenShield.ini.bak-1000"), LAYER).unwrap();
            let record = sys.join("RavenShield.ini.rs3-seed");
            fs::write(&record, record_text(1, "layer", false)).unwrap();
            let written = std::time::UNIX_EPOCH + std::time::Duration::from_secs(if seeds { 1000 } else { 900 });
            fs::File::options().write(true).open(&record).unwrap().set_modified(written).unwrap();
            let mine = without_twi_console(&windowed(LAYER), "R6Game.R6Console");
            fs::write(sys.join("RavenShield.ini"), &mine).unwrap();
            note_old_console(&game, std::slice::from_ref(&pack), &overlay).unwrap();
            let put_back = restore_twi_console(&game, std::slice::from_ref(&pack), &overlay).unwrap();
            assert_eq!(put_back, !seeds);
            assert_eq!(overlay_ini(&overlay) == mine, seeds);
        }
    }

    #[test]
    fn a_profile_without_the_smart_target_layer_keeps_twis_console() {
        let (game, layer, overlay) = tree("keep");
        fs::create_dir_all(overlay.join("system")).unwrap();
        fs::write(overlay.join("system/RavenShield.ini"), LAYER).unwrap();
        assert_eq!(retire_twi_console(&game, &[layer], &overlay).unwrap(), None);
        assert!(overlay_ini(&overlay).contains("AdvancedCommands.AdvancedConsole"));
    }

    #[test]
    fn the_last_layer_with_the_file_wins() {
        let (game, a, overlay) = tree("last");
        let b = a.parent().unwrap().join("b");
        fs::create_dir_all(b.join("system")).unwrap();
        fs::write(a.join("System/RavenShield.ini"), LAYER).unwrap();
        fs::write(b.join("system/RavenShield.ini"), "[X]\r\nFrom=b\r\n").unwrap();
        seed_overlay_ini(&game, &[a, b], &overlay).unwrap();
        assert_eq!(overlay_ini(&overlay), "[X]\r\nFrom=b\r\n");
    }

    #[test]
    fn no_layer_ini_seeds_the_vanilla_one_windowed() {
        let (game, layer, overlay) = tree("vanilla");
        let got = seed_overlay_ini(&game, &[layer], &overlay).unwrap();
        assert_eq!(got, Seeded::Created { from: "game".into() });
        assert_eq!(overlay_ini(&overlay), windowed(VANILLA));
    }

    #[test]
    fn a_game_without_its_ini_seeds_from_default_ini() {
        let (game, layer, overlay) = tree("default");
        fs::remove_file(game.join("system/RavenShield.ini")).unwrap();
        fs::write(game.join("system/Default.ini"), VANILLA).unwrap();
        let got = seed_overlay_ini(&game, &[layer], &overlay).unwrap();
        assert_eq!(got, Seeded::Created { from: "game".into() });
        assert_eq!(overlay_ini(&overlay), windowed(VANILLA));
        assert!(!game.join("system/RavenShield.ini").exists(), "the game folder is not written");
    }

    #[test]
    fn an_unchanged_vanilla_seed_is_reseeded_with_a_backup() {
        let (game, layer, overlay) = tree("legacy");
        // What the old launcher wrote: no record, vanilla text.
        fs::create_dir_all(overlay.join("system")).unwrap();
        fs::write(overlay.join("system/RavenShield.ini"), windowed(VANILLA)).unwrap();
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        let got = seed_overlay_ini(&game, &[layer], &overlay).unwrap();
        let Seeded::Reseeded { from, backup } = got else { panic!("{got:?}") };
        assert_eq!(from, "layer");
        assert_eq!(fs::read_to_string(backup).unwrap(), windowed(VANILLA));
        assert!(overlay_ini(&overlay).contains("CacheSizeMegs=64"));
    }

    #[test]
    fn a_changed_file_is_never_overwritten() {
        let (game, layer, overlay) = tree("changed");
        fs::create_dir_all(overlay.join("system")).unwrap();
        let mine = windowed(VANILLA).replace("WindowedViewportX=800", "WindowedViewportX=1920");
        fs::write(overlay.join("system/RavenShield.ini"), &mine).unwrap();
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        let got = seed_overlay_ini(&game, std::slice::from_ref(&layer), &overlay).unwrap();
        assert_eq!(got, Seeded::Kept { hint: true });
        assert_eq!(overlay_ini(&overlay), mine);
        // With a record too: edited after we wrote it.
        fs::remove_file(overlay.join("system/RavenShield.ini")).unwrap();
        seed_overlay_ini(&game, std::slice::from_ref(&layer), &overlay).unwrap();
        let edited = format!("{}WindowedViewportY=1080\r\n", overlay_ini(&overlay));
        fs::write(overlay.join("system/RavenShield.ini"), &edited).unwrap();
        let got = seed_overlay_ini(&game, &[layer], &overlay).unwrap();
        assert_eq!(got, Seeded::Kept { hint: false }, "it came from the layer already");
        assert_eq!(overlay_ini(&overlay), edited);
    }

    #[test]
    fn a_recorded_seed_follows_a_changed_layer_stack_until_edited() {
        let (game, layer, overlay) = tree("follow");
        assert_eq!(
            seed_overlay_ini(&game, &[], &overlay).unwrap(),
            Seeded::Created { from: "game".into() }
        );
        assert_eq!(seed_overlay_ini(&game, &[], &overlay).unwrap(), Seeded::Current);
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        assert!(matches!(
            seed_overlay_ini(&game, &[layer], &overlay).unwrap(),
            Seeded::Reseeded { .. }
        ));
        assert!(overlay_ini(&overlay).contains("CacheSizeMegs=64"));
    }

    #[test]
    fn the_merge_keeps_the_players_changes_and_takes_the_layers_for_the_rest() {
        let player = windowed(VANILLA)
            .replace("WindowedViewportX=800", "WindowedViewportX=1920")
            .replace("Paths=..\\Maps\\*.rsm\r\n", "Paths=..\\Maps\\*.rsm\r\nPaths=..\\Mine\\*.u\r\n")
            .replace("[Core.System]", "[My.New]\r\nA=1\r\n[Core.System]");
        let merged = merge_player_changes(&windowed(LAYER), &windowed(VANILLA), &player);
        assert!(merged.contains("PlayerConsole=AdvancedCommands.AdvancedConsole"));
        assert!(merged.contains("CacheSizeMegs=64"));
        assert!(merged.contains("PurgeCacheDays=999"));
        assert!(merged.contains("WindowedViewportX=1920"));
        assert!(merged.contains("[My.New]\r\nA=1\r\n"), "{merged}");
        // The player's changed key list replaces the layer's.
        let p = parse(&merged);
        let paths = &p[&("core.system".to_string(), "paths".to_string())].2;
        assert_eq!(paths, &["..\\System\\*.u", "..\\Maps\\*.rsm", "..\\Mine\\*.u"]);
        assert!(merged.contains("StartupFullscreen=False"));
        // Merging again changes nothing.
        assert_eq!(merge_player_changes(&windowed(LAYER), &windowed(VANILLA), &merged), merged);
    }

    #[test]
    fn set_values_keeps_the_line_endings_and_other_sections() {
        let t = "[A]\nx=1\ny=2\n[B]\nx=9\n";
        assert_eq!(set_values(t, "A", "y", &["5".into()]), "[A]\nx=1\ny=5\n[B]\nx=9\n");
        assert_eq!(set_values(t, "A", "z", &["5".into()]), "[A]\nx=1\ny=2\nz=5\n[B]\nx=9\n");
        assert_eq!(set_values("[A]\nx=1", "C", "z", &["5".into()]), "[A]\nx=1\n[C]\nz=5\n");
    }

    #[test]
    fn set_values_puts_a_key_of_an_empty_section_under_that_section() {
        let t = "[A]\n[B]\nx=9\n";
        assert_eq!(set_values(t, "A", "z", &["5".into()]), "[A]\nz=5\n[B]\nx=9\n");
        let t = "[A]\n; only a comment\n\n[B]\nx=9\n";
        assert_eq!(set_values(t, "A", "z", &["5".into()]), "[A]\nz=5\n; only a comment\n\n[B]\nx=9\n");
    }

    #[test]
    fn a_reseed_plan_shows_a_diff_and_apply_backs_up() {
        let (game, layer, overlay) = tree("plan");
        fs::write(layer.join("System/RavenShield.ini"), LAYER).unwrap();
        fs::create_dir_all(overlay.join("system")).unwrap();
        let mine = windowed(VANILLA).replace("WindowedViewportX=800", "WindowedViewportX=1920");
        fs::write(overlay.join("system/RavenShield.ini"), &mine).unwrap();
        let plan = plan_reseed(&game, std::slice::from_ref(&layer), &overlay).unwrap();
        let diff = plan.diff();
        let keys: Vec<&str> = diff.iter().map(|c| c.key.as_str()).collect();
        assert!(keys.contains(&"PlayerConsole") && keys.contains(&"CacheSizeMegs"), "{keys:?}");
        assert!(!keys.contains(&"WindowedViewportX"), "the player's value stays: {keys:?}");
        assert_eq!(overlay_ini(&overlay), mine, "planning writes nothing");
        let backup = plan.apply().unwrap().expect("a backup");
        assert_eq!(fs::read_to_string(backup).unwrap(), mine);
        let now = overlay_ini(&overlay);
        assert!(now.contains("WindowedViewportX=1920") && now.contains("CacheSizeMegs=64"));
        // A merged file is the player's from now on: starts keep it, even when the layer moves.
        assert_eq!(seed_overlay_ini(&game, &[layer], &overlay).unwrap(), Seeded::Kept { hint: false });
        assert_eq!(overlay_ini(&overlay), now);
    }

    #[test]
    fn a_user_ini_seed_source_prefers_the_top_layer() {
        let (game, layer, _) = tree("user");
        let rel = ["Save", "Profiles", "user.ini"];
        fs::create_dir_all(game.join("Save/Profiles")).unwrap();
        fs::write(game.join("Save/Profiles/user.ini"), "g").unwrap();
        assert_eq!(seed_source(&game, std::slice::from_ref(&layer), &rel).unwrap().1, "game");
        fs::create_dir_all(layer.join("save/profiles")).unwrap();
        fs::write(layer.join("save/profiles/user.ini"), "l").unwrap();
        let (p, name) = seed_source(&game, &[layer], &rel).unwrap();
        assert_eq!((fs::read_to_string(p).unwrap().as_str(), name.as_str()), ("l", "layer"));
    }
}
