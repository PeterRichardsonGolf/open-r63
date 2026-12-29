//! Our own script mods as part of the program: with `squad_orders` on (the default) every mod
//! profile plays with SmartTarget, and the ones that run Elite Counter-Terror's squad AI with
//! ECTFix too. The compiled packages are built into the program and written to `<data>/mods/`
//! as the layers `rs3 mods smart-target` and `rs3 mods ect-fix` install.
//!
//! Profile files are never written, so switching the option off (or on again) only changes what
//! the next start plays with.
//!
//! **Whose copy a layer is.** Each layer we write carries a stamp ([`STAMP_FILE`]) with the
//! version and a fingerprint of every file as written. A later program replaces the files only
//! while they still match the stamp, and only when its own version is higher. A file that is gone
//! under our stamp is written again; a changed one is the player's, and a changed package makes the
//! whole layer his. A layer from before stamps is ours when its files are byte for byte a release's
//! ([`BuiltIn::released`]). Anything else is the player's own copy and stays as it is; moving its
//! folder away brings ours back.
//!
//! **What plays.** A layer counts only when it is ready ([`BuiltIn::is_ready`]): its marker and its
//! package are files that can be read. The same answer decides which layers a start mounts, whether
//! ours is added, and whether the overlay is set up for it, so an unusable one leaves nothing behind.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::ini_seed::{find_ci, fingerprint};
use crate::modprofile::ModProfile;
use crate::{ectfix, smarttarget};

/// The stamp of a layer the program wrote, at the layer's root.
pub const STAMP_FILE: &str = "rs3-built-in.txt";
/// What the stamp says after `rs3 mods smart-target` or `ect-fix` installed another package.
const BY_HAND: &str = "installed by hand\n";
/// The version of the built-in packages. Raise it whenever a file in `data/prebuilt/` changes, or
/// players who have the older layer keep it (a test pins it to the files' bytes). 1 stands for the
/// releases without stamps, 0 in a stamp for a write that was cut short (see [`BuiltIn::ensure`]).
const VERSION: u32 = 12;

const SMART_TARGET_U: &[u8] = include_bytes!("../../../data/prebuilt/SmartTarget.u");
const SMART_TARGET_INT: &[u8] = include_bytes!("../../../data/prebuilt/SmartTarget.int");
const ECT_FIX_U: &[u8] = include_bytes!("../../../data/prebuilt/ECTFix.u");

/// One of our layers.
struct BuiltIn {
    layer: &'static str,
    marker: &'static str,
    package: &'static str,
    /// The files we may replace, under the layer's `system/`. ECTFix's settings file is not one of
    /// them: it is the player's once written.
    files: &'static [(&'static str, &'static [u8])],
    /// The settings file under `system/`, which is the player's once written.
    settings: Option<&'static str>,
    /// Fingerprints of `files`, in their order, for each release that had no stamps.
    released: &'static [&'static [u64]],
    marker_text: &'static [u8],
    write: fn(&Path) -> io::Result<()>,
}

const SMART_TARGET: BuiltIn = BuiltIn {
    layer: smarttarget::LAYER,
    marker: smarttarget::MARKER_FILE,
    package: "SmartTarget.u",
    files: &[
        ("SmartTarget.u", SMART_TARGET_U),
        ("SmartTarget.int", SMART_TARGET_INT),
    ],
    settings: None,
    released: &[
        &[0x7255_df4b_1878_ecdc, 0xc553_f7bd_9a60_8da5],
        // The same release from a clone that converted the `.int` to CRLF line endings.
        &[0x7255_df4b_1878_ecdc, 0xab08_6063_bf64_425a],
    ],
    marker_text: smarttarget::MARKER_TEXT,
    write: |data| smarttarget::write_layer(data, SMART_TARGET_U, Some(SMART_TARGET_INT)),
};

const ECT_FIX: BuiltIn = BuiltIn {
    layer: ectfix::LAYER,
    marker: ectfix::MARKER_FILE,
    package: "ECTFix.u",
    files: &[("ECTFix.u", ECT_FIX_U)],
    settings: Some(ectfix::INI_FILE),
    released: &[&[0x68e7_7894_467c_c0a0]],
    marker_text: ectfix::MARKER_TEXT,
    write: |data| ectfix::write_layer(data, ECT_FIX_U),
};

/// Whether nothing is at `path`, not even a link to nothing.
fn is_gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// The error of a file that is there and cannot be read, with its name.
fn cannot_read(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("cannot read {}: {e}", path.display()))
}

/// The bytes of the regular file at `path` (or that a link there leads to). Anything else is not
/// opened: a pipe with no writer, or a device, could keep the start waiting for ever.
pub(crate) fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    if std::fs::metadata(path)?.is_file() {
        std::fs::read(path)
    } else {
        Err(io::Error::other("not a regular file"))
    }
}

/// [`read_file`] as text.
fn read_text(path: &Path) -> io::Result<String> {
    String::from_utf8(read_file(path)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.utf8_error()))
}

/// The entry of `dir` named `name` in any letter case; `None` without one or without the folder. Two of them are an
/// error that names both: the game reads one, and nobody knows which the player means.
fn one_ci(dir: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        entries => entries.map_err(|e| cannot_read(dir, e))?,
    };
    let mut found: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| cannot_read(dir, e))?;
        if entry.file_name().eq_ignore_ascii_case(name) {
            found.push(entry.path());
        }
    }
    found.sort();
    match &found[..] {
        [a, b, ..] => Err(io::Error::other(format!(
            "both {} and {} are there; keep one of them",
            a.display(),
            b.display()
        ))),
        _ => Ok(found.pop()),
    }
}

/// Where the file `name` of `layer` is, or goes: in the `system` folder that is there, under the name that is
/// there, whatever their letter case.
pub(crate) fn place(layer: &Path, name: &str) -> io::Result<PathBuf> {
    let system = one_ci(layer, "system")?.unwrap_or_else(|| layer.join("system"));
    Ok(one_ci(&system, name)?.unwrap_or_else(|| system.join(name)))
}

/// Writes `path` whole or not at all: another copy of the program may be reading it.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default();
    let of = |n: u32| {
        let mut tmp = name.to_os_string();
        tmp.push(format!(".{n}.new"));
        path.with_file_name(tmp)
    };
    let (tmp, mut file) = crate::setup::copy::first_free(name, (std::process::id()..).map(of))?;
    let written = std::io::Write::write_all(&mut file, bytes);
    drop(file);
    written
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// `name` without the ending [`replace_file`] gives its temporary files, when it has one.
fn temp_of(name: &str) -> Option<&str> {
    let (target, n) = name.strip_suffix(".new")?.rsplit_once('.')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(target)
}

/// Whether `rel`, a path in a layer folder, is a file our program writes there or its temporary file.
fn is_our_file(rel: &str) -> bool {
    let rel = rel.replace('\\', "/");
    let rel = temp_of(&rel).unwrap_or(&rel);
    let in_system = |f: &str| rel.eq_ignore_ascii_case(&format!("system/{f}"));
    rel.eq_ignore_ascii_case(STAMP_FILE)
        || in_system(ectfix::INI_FILE)
        || [&SMART_TARGET, &ECT_FIX].iter().any(|b| {
            rel.eq_ignore_ascii_case(b.marker) || b.files.iter().any(|(f, _)| in_system(f))
        })
}

/// The first file under `folder` that `wanted` picks by its path from there. A link counts as a file: it is not
/// followed. A folder that is not there holds none.
fn find_file(folder: &Path, wanted: impl Fn(&str) -> bool) -> io::Result<Option<PathBuf>> {
    let mut folders = vec![folder.to_path_buf()];
    while let Some(dir) = folders.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                folders.push(path);
                continue;
            }
            let rel = path.strip_prefix(folder).unwrap_or(&path);
            if wanted(&rel.to_string_lossy()) {
                return Ok(Some(rel.to_path_buf()));
            }
        }
    }
    Ok(None)
}

/// What a stamp says: the version, and for each of the layer's files the fingerprints that are ours.
struct Stamp {
    version: u32,
    prints: Vec<Vec<u64>>,
}

/// A file of a layer against its fingerprints in the stamp.
#[derive(Clone, Copy, PartialEq)]
enum OnDisk {
    Same,
    Changed,
    Missing,
}

/// What a start has to write of a layer.
#[derive(PartialEq)]
enum Due {
    Nothing,
    /// The whole layer: it is not there, was cut short, or is an older or incomplete one of ours.
    All,
    /// Only the files that are gone: the player changed another one.
    Missing,
}

impl BuiltIn {
    fn dir(&self, data: &Path) -> PathBuf {
        data.join("mods").join(self.layer)
    }

    fn stamp(&self) -> String {
        self.stamp_text(&Stamp {
            version: VERSION,
            prints: self.built_in_prints(),
        })
    }

    fn built_in_prints(&self) -> Vec<Vec<u64>> {
        self.files
            .iter()
            .map(|(_, bytes)| vec![fingerprint(bytes)])
            .collect()
    }

    fn stamp_text(&self, stamp: &Stamp) -> String {
        let mut s = format!("version {}\n", stamp.version);
        for ((name, _), prints) in self.files.iter().zip(&stamp.prints) {
            for print in prints {
                s.push_str(&format!("{name} {print:016x}\n"));
            }
        }
        s
    }

    /// Whether the layer's files on disk have these fingerprints, in the order of `files`.
    fn on_disk_is(&self, dir: &Path, prints: &[u64]) -> bool {
        prints.len() == self.files.len()
            && self.files.iter().zip(prints).all(|((name, _), print)| {
                self.print_on_disk(dir, name)
                    .is_ok_and(|p| p == Some(*print))
            })
    }

    /// Whether the layer's files on disk are the ones built in.
    fn is_current(&self, dir: &Path) -> bool {
        let prints: Vec<u64> = self
            .files
            .iter()
            .map(|(_, bytes)| fingerprint(bytes))
            .collect();
        self.on_disk_is(dir, &prints)
    }

    /// Where the layer's file `name` is, in whatever case the player wrote it.
    fn on_disk_as(&self, dir: &Path, name: &str) -> io::Result<Option<PathBuf>> {
        place(dir, name).map(|file| (!is_gone(&file)).then_some(file))
    }

    /// The fingerprint of the layer's file `name`; `None` when it is not there or a link to nothing. What is there
    /// and cannot be read is an error: nobody knows whose it is.
    fn print_on_disk(&self, dir: &Path, name: &str) -> io::Result<Option<u64>> {
        let Some(file) = self.on_disk_as(dir, name)? else {
            return Ok(None);
        };
        match read_file(&file) {
            Ok(bytes) => Ok(Some(fingerprint(&bytes))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(cannot_read(&file, e)),
        }
    }

    /// An error when one of the layer's files is there and cannot be read.
    fn can_be_read(&self, dir: &Path) -> io::Result<()> {
        self.files
            .iter()
            .try_for_each(|(name, _)| self.print_on_disk(dir, name).map(drop))
    }

    /// Each file on disk against the stamp's fingerprints, in the order of `files`. A link to nothing is a file
    /// that is there. A write cut short by a program that noted no fingerprints left files of ours. An error when
    /// any other file cannot be read, also one without a fingerprint.
    fn on_disk(&self, dir: &Path, stamp: &Stamp) -> io::Result<Vec<OnDisk>> {
        let state = |(name, prints): (&str, &Vec<u64>)| {
            Ok(if self.on_disk_as(dir, name)?.is_none() {
                OnDisk::Missing
            } else if stamp.version == 0 && prints.is_empty() {
                OnDisk::Same
            } else {
                match self.print_on_disk(dir, name)? {
                    Some(print) if prints.contains(&print) => OnDisk::Same,
                    _ => OnDisk::Changed,
                }
            })
        };
        self.files
            .iter()
            .map(|(name, _)| *name)
            .zip(&stamp.prints)
            .map(state)
            .collect()
    }

    /// What a start has to write.
    fn due(&self, dir: &Path) -> io::Result<Due> {
        let text = match read_text(&dir.join(STAMP_FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Not a layer yet: no folder, or what a first write left that was stopped before its stamp.
                let empty = is_gone(&dir.join(STAMP_FILE))
                    && find_file(dir, |f| !(temp_of(f).is_some() && is_our_file(f)))?.is_none();
                let ours = empty
                    || self.is_current(dir)
                    || self.released.iter().any(|r| self.on_disk_is(dir, r));
                if !ours {
                    self.can_be_read(dir)?;
                }
                return Ok(if ours { Due::All } else { Due::Nothing });
            }
            Err(e) => return Err(cannot_read(&dir.join(STAMP_FILE), e)),
        };
        // The player's own, or a newer program's layer.
        let Some(stamp) = self.read_stamp(&text).filter(|s| s.version <= VERSION) else {
            return self.can_be_read(dir).map(|()| Due::Nothing);
        };
        let files = self.on_disk(dir, &stamp)?;
        // The player's own build of the package.
        if files[0] == OnDisk::Changed {
            return Ok(Due::Nothing);
        }
        let incomplete = files.contains(&OnDisk::Missing) || is_gone(&dir.join(self.marker));
        Ok(match files.contains(&OnDisk::Changed) {
            false if incomplete || stamp.version < VERSION => Due::All,
            true if incomplete => Due::Missing,
            _ => Due::Nothing,
        })
    }

    /// Whether the layer is the player's own copy: other files than its stamp says, or none of our stamps on
    /// files that are not a release's. Not when one of them cannot be read.
    fn is_the_players(&self, dir: &Path) -> bool {
        match read_text(&dir.join(STAMP_FILE)) {
            Ok(text) => match self.read_stamp(&text) {
                None => self.can_be_read(dir).is_ok(),
                Some(stamp) => {
                    let files = self.on_disk(dir, &stamp);
                    files.is_ok_and(|f| f.contains(&OnDisk::Changed))
                }
            },
            Err(e) => {
                e.kind() == io::ErrorKind::NotFound
                    && self.due(dir).is_ok_and(|d| d == Due::Nothing)
            }
        }
    }

    /// What `text` says. `None`: not a stamp of ours.
    fn read_stamp(&self, text: &str) -> Option<Stamp> {
        let mut lines = text.lines();
        let version = lines
            .next()?
            .strip_prefix("version ")?
            .trim()
            .parse()
            .ok()?;
        let noted: Vec<(&str, u64)> = lines
            .filter_map(|l| {
                let (name, print) = l.split_once(' ')?;
                Some((name, u64::from_str_radix(print.trim(), 16).ok()?))
            })
            .collect();
        let of = |name: &str| {
            let prints = noted.iter().filter(|(n, _)| *n == name);
            prints.map(|(_, print)| *print).collect()
        };
        Some(Stamp {
            version,
            prints: self.files.iter().map(|(name, _)| of(name)).collect(),
        })
    }

    /// Writes what is due. The stamp comes first and never forgets which files are ours, so a write that fails or is
    /// cut short leaves the rest to the next start, and what the player puts there until then is his.
    fn ensure(&self, data: &Path) -> io::Result<()> {
        let dir = self.dir(data);
        // Before anything is written: two spellings of one file are the player's to sort out.
        for name in self
            .files
            .iter()
            .map(|(name, _)| *name)
            .chain(self.settings)
        {
            place(&dir, name)?;
        }
        let due = self.due(&dir)?;
        if due != Due::Nothing {
            crate::setup::run::refuse_game("layer", &dir)?;
            let system = place(&dir, self.package)?;
            crate::setup::run::refuse_game("layer's folder", system.parent().unwrap_or(&dir))?;
        }
        match due {
            Due::Nothing => Ok(()),
            Due::All => {
                std::fs::create_dir_all(&dir)?;
                // All that is there now is ours, as is what comes. A link to nothing has no fingerprint; it is
                // written over.
                let mut prints = self.built_in_prints();
                for ((name, _), prints) in self.files.iter().zip(&mut prints) {
                    prints.extend(self.print_on_disk(&dir, name)?);
                }
                let half = Stamp { version: 0, prints };
                replace_file(&dir.join(STAMP_FILE), self.stamp_text(&half).as_bytes())?;
                (self.write)(data)?;
                replace_file(&dir.join(STAMP_FILE), self.stamp().as_bytes())
            }
            Due::Missing => {
                // Not up to date: the changed file stays, so the stamp keeps its version and the fingerprints
                // of what is not written.
                let text = read_text(&dir.join(STAMP_FILE))?;
                let mut stamp = self.read_stamp(&text).ok_or(io::ErrorKind::InvalidData)?;
                for ((name, bytes), prints) in self.files.iter().zip(&mut stamp.prints) {
                    if self.on_disk_as(&dir, name)?.is_none() {
                        *prints = vec![fingerprint(bytes)];
                    }
                }
                replace_file(&dir.join(STAMP_FILE), self.stamp_text(&stamp).as_bytes())?;
                for (name, bytes) in self.files {
                    let file = place(&dir, name)?;
                    if is_gone(&file) {
                        std::fs::create_dir_all(file.parent().unwrap_or(&dir))?;
                        replace_file(&file, bytes)?;
                    }
                }
                let marker = dir.join(self.marker);
                if is_gone(&marker) {
                    replace_file(&marker, self.marker_text)?;
                }
                Ok(())
            }
        }
    }

    /// Whether `layer` is this one: by its folder name or its marker file.
    fn is(&self, layer: &Path) -> bool {
        self.is_named(layer) || layer.join(self.marker).is_file()
    }

    fn is_named(&self, layer: &Path) -> bool {
        layer
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(self.layer))
    }

    /// Whether a start can play `layer` as this one: the marker and the package are there, and the package is a
    /// regular file that can be opened.
    fn is_ready(&self, layer: &Path) -> bool {
        layer.join(self.marker).is_file()
            && find_ci(layer, &["system", self.package])
                .is_some_and(|p| p.is_file() && std::fs::File::open(p).is_ok())
    }

    /// [`BuiltIn::is_ready`]. A `preview` also counts what the start writes.
    fn is_usable(&self, dir: &Path, preview: bool) -> bool {
        self.is_ready(dir)
            || (preview && self.is_named(dir) && self.due(dir).is_ok_and(|d| d != Due::Nothing))
    }

    /// Whether one of `layers` plays as this one.
    fn is_among(&self, layers: &[PathBuf], preview: bool) -> bool {
        layers.iter().any(|l| self.is_usable(l, preview))
    }

    /// Takes a layer of ours out of `layers` that a start cannot play. When one is `wanted` and none is left, the
    /// one in `mods/` goes on top. Returns what to tell the player when there is none to play.
    fn settle(
        &self,
        layers: &mut Vec<PathBuf>,
        data: &Path,
        wanted: bool,
        preview: bool,
    ) -> Vec<String> {
        let unusable = |l: &mut PathBuf| self.is(l) && !self.is_usable(l, preview);
        let mut dropped: Vec<PathBuf> = layers.extract_if(.., unusable).collect();
        if !(wanted || !dropped.is_empty()) || self.is_among(layers, preview) {
            return Vec::new();
        }
        let dir = self.dir(data);
        if wanted && self.is_usable(&dir, preview) {
            layers.push(dir);
            return Vec::new();
        }
        if dropped.is_empty() {
            dropped.push(dir);
        }
        dropped.iter().map(|l| self.unusable_note(l)).collect()
    }

    fn unusable_note(&self, dir: &Path) -> String {
        let hint = if self.is_the_players(dir) {
            " (the folder holds your own files; move it out of `mods` to get the built-in one)"
        } else {
            ""
        };
        format!(
            "warning: squad orders: no usable layer at {}; starting without it{hint}",
            dir.display()
        )
    }
}

/// Whether one of `layers` plays as the smart-target layer.
pub(crate) fn has_smart_target(layers: &[PathBuf]) -> bool {
    SMART_TARGET.is_among(layers, false)
}

/// Whether one of `layers` plays as the ECT-fix layer.
pub(crate) fn has_ect_fix(layers: &[PathBuf]) -> bool {
    ECT_FIX.is_among(layers, false)
}

/// Whether `text` is a `SmartTarget.int` that the program or a release came with.
pub(crate) fn is_shipped_int(text: &[u8]) -> bool {
    let print = fingerprint(text);
    text == SMART_TARGET_INT
        || SMART_TARGET
            .released
            .iter()
            .any(|r| r.get(1) == Some(&print))
}

/// One line for each of our layers in `layers` that is the player's own copy and differs from the
/// built-in one, so that a kept older copy is no surprise.
fn kept_notes(layers: &[PathBuf], data: &Path) -> Vec<String> {
    let kept = |b: &&&BuiltIn| {
        let dir = b.dir(data);
        layers.contains(&dir) && !b.is_current(&dir) && b.is_the_players(&dir)
    };
    let note = |b: &BuiltIn| {
        format!(
            "squad orders: {} holds your own copy, which is not updated; to get the built-in one, move that folder out of `mods` (your settings and other files stay in it)",
            b.dir(data).display()
        )
    };
    [&SMART_TARGET, &ECT_FIX]
        .iter()
        .filter(kept)
        .map(|b| note(b))
        .collect()
}

/// The line for a layer that `off` leaves out although it also holds files that are not ours.
fn left_out_note(layer: &Path) -> Option<String> {
    let theirs = find_file(layer, |f| !is_our_file(f)).ok()??;
    Some(format!(
        "warning: squad_orders = off leaves out all of {}, which also holds files that are not ours ({}); move them to a layer of their own to keep them",
        layer.display(),
        theirs.display()
    ))
}

/// Whether the layer of this name is one of ours. It belongs to the program and to every mod
/// profile, whether the profile's file names it or not, so what works on a profile's own layers
/// leaves it out.
pub fn is_built_in(layer: &str) -> bool {
    [&SMART_TARGET, &ECT_FIX]
        .iter()
        .any(|b| layer.eq_ignore_ascii_case(b.layer))
}

/// Whether the player put in a build of our squad orders of their own, which every start uses in the
/// place of the built-in one.
pub fn own_build(data: &Path) -> bool {
    [&SMART_TARGET, &ECT_FIX].iter().any(|b| {
        let dir = b.dir(data);
        b.is_ready(&dir) && !b.is_current(&dir) && b.is_the_players(&dir)
    })
}

/// Those lines for a profile's `layers`: for ours among them, and for ours that `on` would add from `mods/`.
fn left_out_notes(p: &ModProfile, layers: &[PathBuf], data: &Path, around: Around) -> Vec<String> {
    let mut out: Vec<PathBuf> = layers
        .iter()
        .filter(|l| SMART_TARGET.is(l) || ECT_FIX.is(l))
        .cloned()
        .collect();
    if !SMART_TARGET.is_among(layers, false) {
        out.push(SMART_TARGET.dir(data));
    }
    if !ECT_FIX.is_among(layers, false)
        && sets_ect_ai(layers, &p.mod_keyword, around).unwrap_or(false)
    {
        out.push(ECT_FIX.dir(data));
    }
    out.iter().filter_map(|l| left_out_note(l)).collect()
}

/// Writes our layers from the program itself when missing, incomplete or older; a player's own newer or
/// changed copy stays.
pub fn ensure_layers(data: &Path) -> io::Result<()> {
    let named = |b: &BuiltIn| {
        b.ensure(data)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", b.dir(data).display())))
    };
    // One that fails does not hold up the other.
    let (first, second) = (named(&SMART_TARGET), named(&ECT_FIX));
    first.and(second)
}

/// Stamps a layer that a command just installed from the player's package: as ours when it is what
/// the program has built in, else as the player's, which [`ensure_layers`] never replaces.
pub(crate) fn stamp_installed(data: &Path, layer: &str) -> io::Result<()> {
    let Some(b) = [&SMART_TARGET, &ECT_FIX]
        .into_iter()
        .find(|b| b.layer == layer)
    else {
        return Ok(());
    };
    let dir = b.dir(data);
    let stamp = if b.is_current(&dir) {
        b.stamp()
    } else {
        BY_HAND.to_string()
    };
    replace_file(&dir.join(STAMP_FILE), stamp.as_bytes())
}

/// The folders around the layers that the game reads too: the overlay above them and the game below.
#[derive(Clone, Copy)]
pub struct Around<'a> {
    pub overlay: &'a Path,
    /// The game folder and what it does not show; `None` where the caller has none.
    pub game: Option<(&'a Path, &'a HashSet<String>)>,
}

/// The layers this profile plays with. On: adds SmartTarget, and ECTFix when the `.mod` the game will
/// read sets an Elite Counter-Terror squad AI. Off: takes both out. Vanilla: returned as it is.
/// Profile files are never written.
fn orders(
    p: &ModProfile,
    layers: Vec<PathBuf>,
    data: &Path,
    on: bool,
    around: Around,
    preview: bool,
) -> Result<Vec<PathBuf>, String> {
    let mut layers = layers;
    if p.name == "vanilla" {
        return Ok(layers);
    }
    if !on {
        if !preview {
            for note in left_out_notes(p, &layers, data, around) {
                eprintln!("{note}");
            }
        }
        layers.retain(|l| !SMART_TARGET.is(l) && !ECT_FIX.is(l));
        return Ok(layers);
    }
    let mut notes = SMART_TARGET.settle(&mut layers, data, true, preview);
    let ect = sets_ect_ai(&layers, &p.mod_keyword, around)?;
    notes.extend(ECT_FIX.settle(&mut layers, data, ect, preview));
    for note in notes {
        eprintln!("{note}");
    }
    Ok(layers)
}

/// The folders a start of `p` with its own overlay mounts (see [`play_layers_in`]).
pub fn play_layers(
    p: &ModProfile,
    data: &Path,
    squad_orders: bool,
) -> Result<Vec<PathBuf>, String> {
    let overlay = p.overlay_dir(data);
    play_layers_in(
        p,
        data,
        squad_orders,
        Around {
            overlay: &overlay,
            game: None,
        },
    )
}

/// The folders a start of `p` mounts, checked to exist: the profile's own, with our layers in or
/// out as `squad_orders` says. A layer of ours that cannot be written is left out with a warning.
pub fn play_layers_in(
    p: &ModProfile,
    data: &Path,
    squad_orders: bool,
    around: Around,
) -> Result<Vec<PathBuf>, String> {
    if squad_orders
        && p.name != "vanilla"
        && let Err(e) = ensure_layers(data)
    {
        eprintln!("warning: squad orders: our script mods are not up to date: {e}");
    }
    let layers = orders(
        p,
        listed_layers(p, data)?,
        data,
        squad_orders,
        around,
        false,
    )?;
    if squad_orders && p.name != "vanilla" {
        for note in kept_notes(&layers, data) {
            eprintln!("{note}");
        }
    }
    Ok(layers)
}

/// The profile's own layers, checked to exist. A layer of ours that it lists but the folder lacks is
/// left out: no reason not to start.
fn listed_layers(p: &ModProfile, data: &Path) -> Result<Vec<PathBuf>, String> {
    let mut there = p.clone();
    there
        .layers
        .retain(|l| !is_built_in(l) || data.join("mods").join(l).is_dir());
    there.resolve_layers(data)
}

/// [`play_layers_in`] for a preview, which writes nothing: a layer of ours that a start would write is in
/// the list although its folder may not be there yet (then on top, wherever the profile lists it).
pub fn preview_layers(
    p: &ModProfile,
    data: &Path,
    squad_orders: bool,
    around: Around,
) -> Result<Previewed, String> {
    let layers = orders(p, listed_layers(p, data)?, data, squad_orders, around, true)?;
    let smart_target = SMART_TARGET.is_among(&layers, true);
    let ect_fix = ECT_FIX.is_among(&layers, true);
    Ok(Previewed { layers, smart_target, ect_fix })
}

/// What a profile would play with ([`preview_layers`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Previewed {
    pub layers: Vec<PathBuf>,
    /// SmartTarget plays, also when its folder is not written yet.
    pub smart_target: bool,
    /// The same for ECTFix.
    pub ect_fix: bool,
}

/// Whether the `.mod` the profile starts (keyword `kw`) names the Elite Counter-Terror squad AI that
/// ECTFix patches. It is the file the game reads, so the overlay's copy counts first (see
/// [`ectfix::squad_ai`] for a copy of ours that a newer pack made old).
fn sets_ect_ai(layers: &[PathBuf], kw: &str, around: Around) -> Result<bool, String> {
    let nowhere = around.overlay.join("no game folder");
    let (game, hidden) = match around.game {
        Some((game, hidden)) => (game, hidden.clone()),
        None => (nowhere.as_path(), HashSet::new()),
    };
    let vfs = win_api::Vfs::with_layers(game, layers, around.overlay).with_hidden_game(hidden);
    let ai = ectfix::squad_ai(&vfs, kw)?;
    Ok(ai
        .and_then(|ai| ai.wanted)
        .is_some_and(|c| ectfix::is_ect(&c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::copy::fail_writes_of;
    use std::fs;

    const ECT_MOD: &str = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\n";

    /// A data folder with the layers `ect` (a `SupplyDrop.mod` with ECT's squad AI) and `plain`.
    fn data() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for (l, file, text) in [
            ("ect", "SupplyDrop.mod", ECT_MOD),
            (
                "plain",
                "Zombies.mod",
                "[Engine.R6Mod]\r\nm_szKeyword=Zombies\r\n",
            ),
        ] {
            let mods = d.path().join("mods").join(l).join("Mods");
            fs::create_dir_all(&mods).unwrap();
            fs::write(mods.join(file), text).unwrap();
        }
        d
    }

    fn profile(name: &str, kw: &str, layers: &[&str]) -> ModProfile {
        ModProfile {
            name: name.into(),
            mod_keyword: kw.into(),
            layers: layers.iter().map(|l| l.to_string()).collect(),
            ..ModProfile::vanilla()
        }
    }

    /// No overlay and no game folder.
    fn around(data: &Path) -> Around<'_> {
        Around {
            overlay: data,
            game: None,
        }
    }

    /// The names of the layers a start of `p` mounts.
    fn played(p: &ModProfile, data: &Path, on: bool) -> Vec<String> {
        let layers = play_layers(p, data, on).unwrap();
        layers
            .iter()
            .map(|l| l.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn an_existing_mod_profile_gets_them() {
        let d = data();
        // A profile file from before the option.
        fs::create_dir_all(d.path().join("mod-profiles")).unwrap();
        let old = r#"{"name": "sd", "mod_keyword": "SupplyDrop", "layers": ["plain", "ect"]}"#;
        fs::write(d.path().join("mod-profiles/sd.json"), old).unwrap();
        let p = ModProfile::load(d.path(), "sd").unwrap();
        assert_eq!(
            played(&p, d.path(), true),
            ["plain", "ect", "smart-target", "ect-fix"]
        );
        let layers = play_layers(&p, d.path(), true).unwrap();
        assert!(smarttarget::enabled(&layers) && ectfix::enabled(&layers));
        let st = d.path().join("mods/smart-target/system");
        assert!(fs::read(st.join("SmartTarget.u")).unwrap() == SMART_TARGET_U);
        assert!(fs::read(st.join("SmartTarget.int")).unwrap() == SMART_TARGET_INT);
        let fix = d.path().join("mods/ect-fix/system");
        assert!(fs::read(fix.join("ECTFix.u")).unwrap() == ECT_FIX_U);
        assert_eq!(
            fs::read_to_string(fix.join(ectfix::INI_FILE)).unwrap(),
            ectfix::INI_DEFAULT
        );
    }

    #[test]
    fn only_ect_profiles_get_ect_fix() {
        let d = data();
        assert_eq!(
            played(&profile("z", "Zombies", &["plain"]), d.path(), true),
            ["plain", "smart-target"]
        );
        // ECT's `.mod` is there, but the profile starts another one.
        assert_eq!(
            played(&profile("z", "Zombies", &["ect", "plain"]), d.path(), true),
            ["ect", "plain", "smart-target"]
        );
        // A `.mod` named differently from its keyword.
        let top = d.path().join("mods/top/mods");
        fs::create_dir_all(&top).unwrap();
        fs::write(
            top.join("File.MOD"),
            "m_szKeyword=Other\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\n",
        )
        .unwrap();
        assert_eq!(
            played(&profile("o", "other", &["top"]), d.path(), true),
            ["top", "smart-target", "ect-fix"]
        );
        // The top layer's file wins, and a comment sets nothing.
        fs::write(
            top.join("SupplyDrop.mod"),
            "m_szKeyword=SupplyDrop\n//m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\n",
        )
        .unwrap();
        assert_eq!(
            played(&profile("s", "SupplyDrop", &["ect", "top"]), d.path(), true),
            ["ect", "top", "smart-target"]
        );
    }

    #[test]
    fn vanilla_gets_neither() {
        let d = data();
        for on in [true, false] {
            assert!(played(&ModProfile::vanilla(), d.path(), on).is_empty());
        }
        assert!(
            !d.path().join("mods/smart-target").exists(),
            "nothing is written for vanilla"
        );
        let given = vec![PathBuf::from("x/smart-target")];
        assert_eq!(
            orders(
                &ModProfile::vanilla(),
                given.clone(),
                d.path(),
                false,
                around(d.path()),
                false
            )
            .unwrap(),
            given
        );
    }

    #[test]
    fn off_also_drops_a_hand_installed_layer() {
        let d = data();
        // Installed by hand, one of them under a name of the player's own.
        for (l, marker) in [
            ("smart-target", smarttarget::MARKER_FILE),
            ("my-orders", smarttarget::MARKER_FILE),
            ("ect-fix", ectfix::MARKER_FILE),
        ] {
            fs::create_dir_all(d.path().join("mods").join(l)).unwrap();
            fs::write(d.path().join("mods").join(l).join(marker), "x").unwrap();
        }
        let p = profile(
            "sd",
            "SupplyDrop",
            &["ect", "smart-target", "my-orders", "ect-fix", "plain"],
        );
        assert_eq!(played(&p, d.path(), false), ["ect", "plain"]);
        // Listed, but the folder is gone.
        fs::remove_dir_all(d.path().join("mods/smart-target")).unwrap();
        assert_eq!(played(&p, d.path(), false), ["ect", "plain"]);
        assert!(
            !d.path().join("mods/smart-target").exists(),
            "off writes nothing"
        );
    }

    #[test]
    fn a_hand_installed_layer_is_not_added_twice() {
        let d = data();
        let p = profile("sd", "SupplyDrop", &["smart-target", "ect-fix", "ect"]);
        assert_eq!(
            played(&p, d.path(), true),
            ["smart-target", "ect-fix", "ect"],
            "its place is kept too"
        );
        // A pack that ships the package itself.
        let pack = d.path().join("mods/pack/System");
        fs::create_dir_all(&pack).unwrap();
        fs::write(pack.join("smarttarget.u"), "theirs").unwrap();
        let p = profile("k", "X", &["pack"]);
        assert_eq!(
            played(&p, d.path(), true),
            ["pack", "smart-target"],
            "a bare package is not our layer: it would never be started"
        );
        assert_eq!(
            played(&p, d.path(), false),
            ["pack"],
            "the pack's layer is not ours to drop"
        );
    }

    /// The layer as an older program left it: other files, and a stamp that matches them.
    fn older(b: &BuiltIn, data: &Path) -> PathBuf {
        let dir = b.dir(data);
        (b.write)(data).unwrap();
        let mut stamp = format!("version {}\n", VERSION - 1);
        for (name, _) in b.files {
            fs::write(dir.join("system").join(name), format!("old {name}")).unwrap();
            stamp.push_str(&format!(
                "{name} {:016x}\n",
                fingerprint(format!("old {name}").as_bytes())
            ));
        }
        fs::write(dir.join(STAMP_FILE), stamp).unwrap();
        dir
    }

    #[test]
    fn an_older_built_in_layer_is_updated_a_players_own_is_not() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let name = b.layer;
            let package = b.dir(d.path()).join("system").join(b.package);
            let ours_after_ensure = || {
                ensure_layers(d.path()).unwrap();
                fs::read(&package).unwrap() == b.files[0].1
            };

            let dir = older(b, d.path());
            fs::write(dir.join("system/ECTFix.ini"), "my settings").unwrap();
            assert!(ours_after_ensure(), "{name}: older and unchanged");
            assert_eq!(fs::read_to_string(dir.join(STAMP_FILE)).unwrap(), b.stamp());
            assert_eq!(
                fs::read_to_string(dir.join("system/ECTFix.ini")).unwrap(),
                "my settings"
            );

            older(b, d.path());
            fs::write(&package, "mine").unwrap();
            assert!(
                !ours_after_ensure(),
                "{name}: older, but the player changed it"
            );

            older(b, d.path());
            let stamp = fs::read_to_string(dir.join(STAMP_FILE)).unwrap();
            let newer = stamp.replacen(
                &format!("version {}", VERSION - 1),
                &format!("version {}", VERSION + 1),
                1,
            );
            fs::write(dir.join(STAMP_FILE), newer).unwrap();
            assert!(!ours_after_ensure(), "{name}: a newer program's");

            fs::remove_file(dir.join(STAMP_FILE)).unwrap();
            assert!(
                !ours_after_ensure(),
                "{name}: no stamp and an unknown package"
            );
            assert!(!dir.join(STAMP_FILE).exists());

            (b.write)(d.path()).unwrap();
            assert!(
                ours_after_ensure(),
                "{name}: no stamp and a package of ours"
            );
            assert!(
                dir.join(STAMP_FILE).is_file(),
                "{name}: from now on it is kept up to date"
            );

            fs::write(dir.join(STAMP_FILE), "version 0\n").unwrap();
            fs::write(&package, "half").unwrap();
            assert!(ours_after_ensure(), "{name}: our own write was cut short");
        }
    }

    /// A layer that is due, whose folder or `system` leads into a game folder.
    #[test]
    fn a_layer_that_leads_into_a_game_folder_is_not_written() {
        use crate::test_fs::{link_dir, unlink_dir};
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let system = d.path().join("game/System");
            fs::create_dir_all(&system).unwrap();
            fs::write(system.join("Core.u"), "core").unwrap();
            // A folder that holds anything is taken for a layer of the player's, and nothing is written there.
            let empty = d.path().join("game/Mods/Empty");
            fs::create_dir_all(&empty).unwrap();
            let dir = older(b, d.path());
            fs::remove_dir_all(dir.join("system")).unwrap();
            link_dir(&system, &dir.join("system"));
            let stamp = fs::read(dir.join(STAMP_FILE)).unwrap();
            for whole in [false, true] {
                let e = b.ensure(d.path()).expect_err(&format!("{} {whole}", b.layer)).to_string();
                assert!(e.contains("inside the game folder") && e.contains("never writes there"), "{e}");
                assert_eq!(fs::read_dir(&system).unwrap().count(), 1, "{}", b.layer);
                assert_eq!(fs::read_dir(&empty).unwrap().count(), 0, "{}", b.layer);
                if !whole {
                    assert_eq!(fs::read(dir.join(STAMP_FILE)).unwrap(), stamp, "before the stamp");
                    unlink_dir(&dir.join("system"));
                    fs::remove_dir_all(&dir).unwrap();
                    link_dir(&empty, &dir);
                }
            }
        }
    }

    #[test]
    fn a_package_installed_by_command_is_the_players_unless_it_is_the_built_in_one() {
        let d = data();
        let src = d.path().join("SmartTarget.u");
        fs::write(&src, "my build").unwrap();
        smarttarget::install(d.path(), &src, "vanilla", Some("v")).unwrap();
        ensure_layers(d.path()).unwrap();
        let layer = d.path().join("mods/smart-target");
        assert_eq!(
            fs::read_to_string(layer.join("system/SmartTarget.u")).unwrap(),
            "my build"
        );
        assert_eq!(fs::read_to_string(layer.join(STAMP_FILE)).unwrap(), BY_HAND);
        // The built-in one: a later version may update it.
        fs::write(&src, SMART_TARGET_U).unwrap();
        fs::write(d.path().join("SmartTarget.int"), SMART_TARGET_INT).unwrap();
        smarttarget::install(d.path(), &src, "vanilla", Some("v")).unwrap();
        assert_eq!(
            fs::read_to_string(layer.join(STAMP_FILE)).unwrap(),
            SMART_TARGET.stamp()
        );
    }

    #[test]
    fn the_profile_file_is_unchanged() {
        let d = data();
        profile("sd", "SupplyDrop", &["ect", "smart-target"])
            .save(d.path())
            .unwrap();
        let file = d.path().join("mod-profiles/sd.json");
        let before = fs::read(&file).unwrap();
        for (on, want) in [
            (true, vec!["ect", "smart-target", "ect-fix"]),
            (false, vec!["ect"]),
            (true, vec!["ect", "smart-target", "ect-fix"]),
        ] {
            assert_eq!(
                played(&ModProfile::load(d.path(), "sd").unwrap(), d.path(), on),
                want
            );
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }

    #[test]
    fn a_data_folder_that_cannot_be_written_still_starts_without_them() {
        let d = data();
        // Plain files where the layers' folders go: neither can be made, on any system and as any user.
        for l in ["smart-target", "ect-fix"] {
            fs::write(d.path().join("mods").join(l), "in the way").unwrap();
        }
        let e = ensure_layers(d.path()).unwrap_err();
        assert!(
            e.to_string().contains("smart-target"),
            "what the warning says: {e}"
        );
        assert_eq!(
            played(&profile("sd", "SupplyDrop", &["ect"]), d.path(), true),
            ["ect"]
        );
        assert_eq!(
            played(
                &profile("sd", "SupplyDrop", &["ect", "smart-target"]),
                d.path(),
                true
            ),
            ["ect"]
        );
    }

    /// A clone with converted line endings has the release's package and a CRLF `.int`.
    #[test]
    fn the_release_is_known_with_converted_line_endings_too() {
        let int = String::from_utf8_lossy(SMART_TARGET_INT);
        assert!(!int.contains('\r'));
        let package = SMART_TARGET.released[0][0];
        for text in [int.to_string(), int.replace('\n', "\r\n")] {
            let row = [package, fingerprint(text.as_bytes())];
            assert!(
                SMART_TARGET.released.contains(&row.as_slice()),
                "{:x?} (SmartTarget.int is still the release's; when it changes, pin these two)",
                row
            );
        }
    }

    #[test]
    fn a_kept_copy_of_the_players_is_named_at_the_start() {
        let d = data();
        let p = profile("sd", "SupplyDrop", &["ect"]);
        let notes = || kept_notes(&play_layers(&p, d.path(), true).unwrap(), d.path());
        assert!(notes().is_empty(), "both are the built-in ones");
        let dir = SMART_TARGET.dir(d.path());
        fs::write(dir.join("system/SmartTarget.u"), "mine").unwrap();
        let n = notes();
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(
            n[0].contains(&dir.display().to_string()) && n[0].contains("move that folder"),
            "{n:?}"
        );
        // A newer program wrote it: nothing to say.
        let stamp = format!(
            "version {}\nSmartTarget.u {:016x}\nSmartTarget.int {:016x}\n",
            VERSION + 1,
            fingerprint(b"mine"),
            fingerprint(SMART_TARGET_INT)
        );
        fs::write(dir.join(STAMP_FILE), stamp).unwrap();
        assert!(notes().is_empty());
        // Not played: not named.
        fs::write(ECT_FIX.dir(d.path()).join("system/ECTFix.u"), "mine").unwrap();
        let z = play_layers(&profile("z", "Zombies", &["plain"]), d.path(), true).unwrap();
        assert!(kept_notes(&z, d.path()).is_empty());
        assert_eq!(notes().len(), 1);
    }

    #[test]
    fn a_folder_left_by_a_first_write_that_was_cut_short_is_written() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let dir = b.dir(d.path());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(format!("{STAMP_FILE}.123.new")), "vers").unwrap();
            ensure_layers(d.path()).unwrap();
            assert!(
                b.is_current(&dir) && dir.join(b.marker).is_file(),
                "{}",
                b.layer
            );
        }
    }

    /// Every file below `dir` with its bytes, by path.
    fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                out.extend(contents(&e.path()));
            } else {
                out.push((e.path(), fs::read(e.path()).unwrap_or_default()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_folder_with_a_file_of_the_players_is_not_a_missing_layer() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            for file in [
                "system/SmartTarget.int",
                "system/ECTFix.ini",
                "notes.new",
                "textures/a.utx",
            ] {
                let d = data();
                let dir = b.dir(d.path());
                fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
                fs::write(dir.join(file), "mine").unwrap();
                // What a write of ours that was cut short left beside it changes nothing.
                fs::write(dir.join(format!("{STAMP_FILE}.12.new")), "vers").unwrap();
                let before = contents(&dir);
                ensure_layers(d.path()).unwrap();
                assert!(before == contents(&dir), "{}: {file}", b.layer);
                let note = b.unusable_note(&dir);
                assert!(note.contains("your own files"), "{note}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_nothing_is_a_file_of_the_players() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let system = b.dir(d.path()).join("system");
            fs::create_dir_all(&system).unwrap();
            let link = system.join(b.package);
            std::os::unix::fs::symlink("/nowhere/build.u", &link).unwrap();
            ensure_layers(d.path()).unwrap();
            assert!(
                fs::symlink_metadata(&link).unwrap().is_symlink(),
                "{}",
                b.layer
            );
            assert!(!b.dir(d.path()).join(STAMP_FILE).exists());
            // Under our own stamp too.
            fs::write(b.dir(d.path()).join(STAMP_FILE), b.stamp()).unwrap();
            ensure_layers(d.path()).unwrap();
            assert!(
                fs::symlink_metadata(&link).unwrap().is_symlink(),
                "{}",
                b.layer
            );
        }
    }

    #[test]
    fn a_file_that_is_gone_under_our_stamp_is_written_again() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let names = b.files.iter().map(|(n, _)| format!("system/{n}"));
            for gone in names.chain([b.marker.to_string(), "system".into()]) {
                for old in [false, true] {
                    let d = tempfile::tempdir().unwrap();
                    ensure_layers(d.path()).unwrap();
                    let dir = b.dir(d.path());
                    if old {
                        older(b, d.path());
                    }
                    if gone == "system" {
                        fs::remove_dir_all(dir.join(&gone)).unwrap();
                    } else {
                        fs::remove_file(dir.join(&gone)).unwrap();
                    }
                    assert!(b.is_usable(&dir, true), "a preview counts on it");
                    ensure_layers(d.path()).unwrap();
                    assert!(
                        b.is_current(&dir) && b.is_usable(&dir, false),
                        "{gone}, older: {old}"
                    );
                    assert_eq!(fs::read_to_string(dir.join(STAMP_FILE)).unwrap(), b.stamp());
                }
            }
        }
    }

    #[test]
    fn a_changed_file_stays_when_another_one_is_written_again() {
        for old in [false, true] {
            let d = tempfile::tempdir().unwrap();
            ensure_layers(d.path()).unwrap();
            let dir = SMART_TARGET.dir(d.path());
            if old {
                older(&SMART_TARGET, d.path());
            }
            let (package, int) = (
                dir.join("system/SmartTarget.u"),
                dir.join("system/SmartTarget.int"),
            );
            fs::write(&int, "my words").unwrap();
            fs::remove_file(&package).unwrap();
            fs::remove_file(dir.join(SMART_TARGET.marker)).unwrap();
            for _ in 0..2 {
                ensure_layers(d.path()).unwrap();
                assert!(fs::read(&package).unwrap() == SMART_TARGET_U);
                assert_eq!(fs::read_to_string(&int).unwrap(), "my words");
                assert!(SMART_TARGET.is_usable(&dir, false));
            }
            let notes = kept_notes(std::slice::from_ref(&dir), d.path());
            assert_eq!(notes.len(), 1, "{notes:?}");
        }
    }

    /// A changed `.int` keeps an older layer old. What else is written again there must not make the old package
    /// look like the player's: with the `.int` back, the layer is updated.
    #[test]
    fn an_older_layer_with_a_changed_file_is_still_ours_when_the_file_is_put_back() {
        for gone in [SMART_TARGET.marker, "system/SmartTarget.u"] {
            let d = tempfile::tempdir().unwrap();
            let dir = older(&SMART_TARGET, d.path());
            let int = dir.join("system/SmartTarget.int");
            let theirs = fs::read(&int).unwrap();
            fs::write(&int, "my words").unwrap();
            fs::remove_file(dir.join(gone)).unwrap();
            for _ in 0..2 {
                ensure_layers(d.path()).unwrap();
                assert!(SMART_TARGET.is_usable(&dir, false), "{gone}");
                assert_eq!(fs::read_to_string(&int).unwrap(), "my words", "{gone}");
            }
            fs::write(&int, theirs).unwrap();
            ensure_layers(d.path()).unwrap();
            assert!(SMART_TARGET.is_current(&dir), "{gone}: not updated");
        }
    }

    /// A write that failed half way: what the player puts there afterwards is his, what is ours is finished.
    #[test]
    fn a_failed_write_does_not_forget_which_files_are_ours() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            for healing in [false, true] {
                let d = tempfile::tempdir().unwrap();
                let dir = older(b, d.path());
                if healing {
                    fs::remove_file(dir.join(b.marker)).unwrap();
                }
                // The package cannot be written.
                let package = dir.join("system").join(b.package);
                assert!(fail_writes_of(b.package, || ensure_layers(d.path())).is_err());

                let old = fs::read(&package).unwrap();
                fs::write(&package, "my build").unwrap();
                ensure_layers(d.path()).unwrap();
                assert!(fs::read(&package).unwrap() == b"my build", "{}", b.layer);
                assert!(b.is_the_players(&dir), "{}", b.layer);

                fs::write(&package, old).unwrap();
                ensure_layers(d.path()).unwrap();
                assert!(b.is_current(&dir), "{}: not finished", b.layer);
                assert_eq!(fs::read_to_string(dir.join(STAMP_FILE)).unwrap(), b.stamp());
            }
        }
    }

    /// The first builds with stamps noted no fingerprints for a write that was cut short: all files are ours, also
    /// one that cannot be read.
    #[cfg(unix)]
    #[test]
    fn a_cut_short_write_is_finished_over_a_link_to_nothing() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let dir = older(b, d.path());
            fs::write(dir.join(STAMP_FILE), "version 0\n").unwrap();
            let package = dir.join("system").join(b.package);
            fs::remove_file(&package).unwrap();
            std::os::unix::fs::symlink("/nowhere/build.u", &package).unwrap();
            ensure_layers(d.path()).unwrap();
            assert!(b.is_current(&dir), "{}: not finished", b.layer);
            assert_eq!(fs::read_to_string(dir.join(STAMP_FILE)).unwrap(), b.stamp());
        }
    }

    /// A file that is there and cannot be read now is left for the next start, with the stamp as it was: written
    /// over without its fingerprint, it could later pass for the player's.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_is_left_for_the_next_start() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            let dir = older(b, d.path());
            fs::write(dir.join(STAMP_FILE), "version 0\n").unwrap();
            let package = dir.join("system").join(b.package);
            fs::remove_file(&package).unwrap();
            std::os::unix::fs::symlink(&package, &package).unwrap();
            let e = b.ensure(d.path()).expect_err("written over").to_string();
            assert!(
                e.starts_with("cannot read ") && e.contains(b.package),
                "{e}"
            );
            let stamp = fs::read_to_string(dir.join(STAMP_FILE)).unwrap();
            assert_eq!(stamp, "version 0\n", "{}: stamp changed", b.layer);
            fs::remove_file(&package).unwrap();
            b.ensure(d.path()).unwrap();
            assert!(b.is_current(&dir), "{}: not finished", b.layer);
        }
    }

    /// With any stamp: an unreadable package is named as such, not called the player's, and stays.
    #[cfg(unix)]
    #[test]
    fn a_package_that_cannot_be_read_is_not_called_the_players() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            // The last two: a version whose fingerprints are gone, and a newer program's.
            let stamps = [
                Some(b.stamp()),
                None,
                Some(BY_HAND.to_string()),
                Some(format!("version {VERSION}\n")),
                Some(format!("version {}\n", VERSION + 1)),
            ];
            for stamp in stamps {
                let d = tempfile::tempdir().unwrap();
                b.ensure(d.path()).unwrap();
                let dir = b.dir(d.path());
                match &stamp {
                    Some(text) => fs::write(dir.join(STAMP_FILE), text).unwrap(),
                    None => fs::remove_file(dir.join(STAMP_FILE)).unwrap(),
                }
                let package = dir.join("system").join(b.package);
                fs::remove_file(&package).unwrap();
                std::os::unix::fs::symlink(&package, &package).unwrap();
                let e = ensure_layers(d.path()).unwrap_err().to_string();
                assert!(
                    e.contains(&format!("cannot read {}", package.display())),
                    "{e}"
                );
                assert!(!b.is_the_players(&dir), "{}: {stamp:?}", b.layer);
                assert_eq!(
                    kept_notes(std::slice::from_ref(&dir), d.path()),
                    Vec::<String>::new()
                );
                assert!(!b.unusable_note(&dir).contains("your own files"));
                assert!(fs::symlink_metadata(&package).unwrap().is_symlink());
                // One that can be read is his, whatever is in it, unless it has no stamp or a full one.
                if stamp.as_ref().is_none_or(|s| *s == b.stamp()) {
                    continue;
                }
                fs::remove_file(&package).unwrap();
                fs::write(&package, b"his own build").unwrap();
                ensure_layers(d.path()).unwrap();
                assert!(b.is_the_players(&dir), "{}: {stamp:?}", b.layer);
                assert_eq!(fs::read(&package).unwrap(), b"his own build");
            }
        }
    }

    /// A named pipe without a writer in place of a file: opening it would wait for ever. It counts as a file
    /// that cannot be read, whatever the stamp says.
    #[cfg(unix)]
    #[test]
    fn a_pipe_in_a_layer_does_not_hold_up_the_start() {
        let (tx, rx) = std::sync::mpsc::channel();
        // A thread of its own: with the fault it never comes back.
        std::thread::spawn(move || {
            let b = &SMART_TARGET;
            for file in ["system/SmartTarget.u", "system/SmartTarget.int", STAMP_FILE] {
                for stamp in [BY_HAND.to_string(), b.stamp(), String::new()] {
                    let d = tempfile::tempdir().unwrap();
                    b.ensure(d.path()).unwrap();
                    let dir = b.dir(d.path());
                    fs::write(dir.join("system").join(b.package), "his own build").unwrap();
                    if stamp.is_empty() {
                        fs::remove_file(dir.join(STAMP_FILE)).unwrap();
                    } else {
                        fs::write(dir.join(STAMP_FILE), &stamp).unwrap();
                    }
                    let pipe = dir.join(file);
                    let _ = fs::remove_file(&pipe);
                    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
                    assert!(made.unwrap().success());
                    let e = ensure_layers(d.path()).unwrap_err().to_string();
                    let players = b.is_the_players(&dir);
                    let usable = b.is_usable(&dir, true);
                    tx.send((file, stamp, pipe, e, players, usable)).unwrap();
                }
            }
        });
        for _ in 0..9 {
            let (file, stamp, pipe, e, players, usable) = rx
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("the start waits for a pipe");
            let case = format!("{file} {stamp:?}");
            assert!(
                e.contains(&format!("cannot read {}", pipe.display())),
                "{case}: {e}"
            );
            assert!(!players, "{case}");
            assert_eq!(usable, file != "system/SmartTarget.u", "{case}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_for_the_settings_file_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let dir = older(&ECT_FIX, d.path());
        let ini = dir.join("system").join(ectfix::INI_FILE);
        fs::remove_file(&ini).unwrap();
        std::os::unix::fs::symlink("/nowhere/my.ini", &ini).unwrap();
        ensure_layers(d.path()).unwrap();
        assert!(ECT_FIX.is_current(&dir));
        assert!(fs::symlink_metadata(&ini).unwrap().is_symlink());
    }

    #[test]
    fn a_settings_file_in_another_letter_case_is_the_settings_file() {
        let d = tempfile::tempdir().unwrap();
        let dir = older(&ECT_FIX, d.path());
        let system = dir.join("system");
        fs::remove_file(system.join(ectfix::INI_FILE)).unwrap();
        fs::write(system.join("ectfix.ini"), "my settings").unwrap();
        ensure_layers(d.path()).unwrap();
        assert!(ECT_FIX.is_current(&dir));
        let inis = contents(&system)
            .into_iter()
            .filter(|(p, _)| p.extension().is_some_and(|e| e == "ini"))
            .map(|(_, text)| String::from_utf8(text).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(inis, ["my settings"], "one settings file, his");
    }

    #[test]
    fn a_file_missing_in_a_players_own_build_is_left_alone_and_said() {
        // His build over ours, and one installed by command.
        for stamp in [SMART_TARGET.stamp(), BY_HAND.to_string()] {
            let d = data();
            ensure_layers(d.path()).unwrap();
            let dir = SMART_TARGET.dir(d.path());
            fs::write(dir.join(STAMP_FILE), &stamp).unwrap();
            fs::write(dir.join("system/SmartTarget.u"), "my build").unwrap();
            fs::remove_file(dir.join("system/SmartTarget.int")).unwrap();
            let p = profile("z", "Zombies", &["plain"]);
            let before = contents(&dir);
            let layers = play_layers(&p, d.path(), true).unwrap();
            assert!(before == contents(&dir), "{stamp}");
            assert_eq!(kept_notes(&layers, d.path()).len(), 1, "{stamp}");
        }
        // His build under a name in another case is there too.
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = tempfile::tempdir().unwrap();
            ensure_layers(d.path()).unwrap();
            let system = b.dir(d.path()).join("system");
            fs::remove_file(system.join(b.package)).unwrap();
            fs::write(system.join(b.package.to_ascii_lowercase()), "my build").unwrap();
            let before = contents(&system);
            ensure_layers(d.path()).unwrap();
            assert!(before == contents(&system), "{}", b.layer);
        }
        // Without its package it cannot be played, which is said too.
        let d = data();
        ensure_layers(d.path()).unwrap();
        let dir = SMART_TARGET.dir(d.path());
        fs::write(dir.join(STAMP_FILE), BY_HAND).unwrap();
        fs::remove_file(dir.join("system/SmartTarget.u")).unwrap();
        assert_eq!(
            played(&profile("z", "Zombies", &["plain"]), d.path(), true),
            ["plain"]
        );
        assert!(!dir.join("system/SmartTarget.u").exists());
        assert!(SMART_TARGET.unusable_note(&dir).contains("your own files"));
    }

    /// A layer of ours that cannot be brought up to date is still ours, not "your own copy".
    #[test]
    fn a_layer_of_ours_that_cannot_be_rewritten_is_not_called_the_players() {
        let d = data();
        ensure_layers(d.path()).unwrap();
        for b in [&SMART_TARGET, &ECT_FIX] {
            older(b, d.path());
        }
        assert!(fail_writes_of(STAMP_FILE, || ensure_layers(d.path())).is_err());
        let layers = play_layers(&profile("sd", "SupplyDrop", &["ect"]), d.path(), true).unwrap();
        assert_eq!(layers.len(), 3, "the older ones still play");
        assert_eq!(kept_notes(&layers, d.path()), Vec::<String>::new());
    }

    #[test]
    fn off_names_an_unlisted_layer_of_ours_that_holds_other_files() {
        let d = data();
        ensure_layers(d.path()).unwrap();
        let notes = |p: &ModProfile| {
            let layers = p.resolve_layers(d.path()).unwrap();
            left_out_notes(p, &layers, d.path(), around(d.path()))
        };
        let ect = profile("sd", "SupplyDrop", &["ect"]);
        assert!(notes(&ect).is_empty(), "only our files");
        for b in [&SMART_TARGET, &ECT_FIX] {
            fs::write(b.dir(d.path()).join("system/Mine.u"), "x").unwrap();
        }
        let n = notes(&ect);
        assert!(
            n.len() == 2 && n[0].contains("smart-target") && n[1].contains("ect-fix"),
            "{n:?}"
        );
        // Listed: named once, as before.
        assert_eq!(
            notes(&profile(
                "sd",
                "SupplyDrop",
                &["ect", "smart-target", "ect-fix"]
            ))
            .len(),
            2
        );
        // On would not add ECTFix here, so off leaves nothing of it out.
        let n = notes(&profile("z", "Zombies", &["plain"]));
        assert!(n.len() == 1 && n[0].contains("smart-target"), "{n:?}");
    }

    /// The name that our own temporary file would have is taken by a link to somebody's file.
    #[cfg(unix)]
    #[test]
    fn a_write_does_not_go_through_a_link_with_the_name_of_our_temporary_file() {
        let d = tempfile::tempdir().unwrap();
        let (file, letter) = (d.path().join("a.u"), d.path().join("letter.txt"));
        fs::write(&letter, "dear").unwrap();
        let link = d.path().join(format!("a.u.{}.new", std::process::id()));
        std::os::unix::fs::symlink(&letter, &link).unwrap();
        replace_file(&file, b"package").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"package");
        assert_eq!(fs::read_to_string(&letter).unwrap(), "dear");
        assert!(link.is_symlink() && !file.is_symlink());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3);
    }

    #[test]
    fn our_temporary_files_are_ours() {
        let d = data();
        ensure_layers(d.path()).unwrap();
        for b in [&SMART_TARGET, &ECT_FIX] {
            let dir = b.dir(d.path());
            for f in [
                format!("system/{}", b.package),
                b.marker.into(),
                STAMP_FILE.into(),
            ] {
                fs::write(dir.join(format!("{f}.4711.new")), "half").unwrap();
            }
            assert_eq!(left_out_note(&dir), None);
            fs::write(dir.join("system/Mine.u.4711.new"), "x").unwrap();
            assert!(left_out_note(&dir).unwrap().contains("Mine.u.4711.new"));
        }
    }

    #[test]
    fn off_names_a_layer_that_also_holds_other_files() {
        let d = data();
        ensure_layers(d.path()).unwrap();
        for b in [&SMART_TARGET, &ECT_FIX] {
            let dir = b.dir(d.path());
            assert_eq!(left_out_note(&dir), None, "only our files");
            fs::create_dir_all(dir.join("textures")).unwrap();
            fs::write(dir.join("textures/Mine.utx"), "x").unwrap();
            let note = left_out_note(&dir).unwrap();
            assert!(
                note.contains(&dir.display().to_string()) && note.contains("Mine.utx"),
                "{note}"
            );
        }
    }

    #[test]
    fn a_preview_names_the_layers_of_a_start_and_writes_nothing() {
        let d = data();
        let p = profile("sd", "SupplyDrop", &["ect", "smart-target"]);
        let seen = preview_layers(&p, d.path(), true, around(d.path())).unwrap();
        assert!(!SMART_TARGET.dir(d.path()).exists() && !ECT_FIX.dir(d.path()).exists());
        let mods = d.path().join("mods");
        assert_eq!(
            seen.layers,
            ["ect", "smart-target", "ect-fix"].map(|l| mods.join(l))
        );
        assert!(seen.smart_target && seen.ect_fix);
        let off = preview_layers(&p, d.path(), false, around(d.path())).unwrap();
        assert!(off.layers == [mods.join("ect")] && !off.smart_target && !off.ect_fix);
        assert_eq!(
            preview_layers(&ModProfile::vanilla(), d.path(), true, around(d.path())).unwrap(),
            Previewed { layers: vec![], smart_target: false, ect_fix: false }
        );
        // After a start the preview is the same.
        play_layers(&p, d.path(), true).unwrap();
        assert!(
            preview_layers(&p, d.path(), true, around(d.path()))
                .unwrap()
                .smart_target
        );
    }

    /// A listed or hand-made layer of ours that cannot be played: the start goes on without it, and nothing takes it
    /// for one that is there.
    #[test]
    fn a_layer_that_cannot_be_played_is_left_out() {
        for (b, enabled) in [
            (
                &SMART_TARGET,
                smarttarget::enabled as fn(&[PathBuf]) -> bool,
            ),
            (&ECT_FIX, ectfix::enabled),
        ] {
            let d = data();
            ensure_layers(d.path()).unwrap();
            let dir = b.dir(d.path());
            assert!(enabled(std::slice::from_ref(&dir)));
            // His own copy, which we do not repair: a folder where its package goes.
            fs::write(dir.join(STAMP_FILE), BY_HAND).unwrap();
            let package = dir.join("system").join(b.package);
            fs::remove_file(&package).unwrap();
            fs::create_dir(&package).unwrap();
            assert!(
                !enabled(std::slice::from_ref(&dir)),
                "{}: only the marker counted",
                b.layer
            );
            let listed = profile("sd", "SupplyDrop", &["ect", "smart-target", "ect-fix"]);
            for p in [&listed, &profile("sd", "SupplyDrop", &["ect"])] {
                let layers = played(p, d.path(), true);
                assert!(!layers.iter().any(|l| l == b.layer), "{layers:?}");
                assert_eq!(layers.len(), 2, "{layers:?}");
                let seen = preview_layers(p, d.path(), true, around(d.path())).unwrap();
                assert!(!seen.layers.contains(&dir), "{seen:?}");
            }
        }
    }

    /// The same under a folder name of the player's own. The warning names that folder.
    #[test]
    fn a_layer_under_another_name_that_cannot_be_played_is_left_out() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            let d = data();
            let mods = d.path().join("mods");
            let (plain, mine) = (mods.join("plain"), mods.join("my-orders"));
            fs::create_dir_all(mine.join("system")).unwrap();
            fs::write(mine.join(b.marker), "x").unwrap();
            for preview in [false, true] {
                let mut layers = vec![plain.clone(), mine.clone()];
                let notes = b.settle(&mut layers, d.path(), false, preview);
                assert_eq!(layers, std::slice::from_ref(&plain), "{}", b.layer);
                assert!(
                    notes.len() == 1 && notes[0].contains(&mine.display().to_string()),
                    "{notes:?}"
                );
            }
            // With its package it plays.
            fs::write(mine.join("system").join(b.package), "x").unwrap();
            let mut layers = vec![mine.clone()];
            assert!(b.settle(&mut layers, d.path(), true, false).is_empty());
            assert_eq!(layers, [mine]);
        }
    }

    /// A layer whose folder is `System`, as one copied from Windows has it: an update writes there, not beside it.
    #[test]
    fn an_update_keeps_the_spelling_on_the_disk() {
        for b in [&SMART_TARGET, &ECT_FIX] {
            for gone in [None, Some(b.package)] {
                let d = tempfile::tempdir().unwrap();
                let dir = older(b, d.path());
                let ini = dir.join("system/ECTFix.ini");
                fs::write(&ini, "my settings").unwrap();
                fs::rename(&ini, dir.join("system/ectfix.INI")).unwrap();
                let lower = b.package.to_ascii_lowercase();
                fs::rename(
                    dir.join("system").join(b.package),
                    dir.join("system").join(&lower),
                )
                .unwrap();
                if gone.is_some() {
                    fs::remove_file(dir.join("system").join(&lower)).unwrap();
                }
                fs::rename(dir.join("system"), dir.join("System")).unwrap();
                ensure_layers(d.path()).unwrap();
                let names = |dir: &Path| -> Vec<String> {
                    fs::read_dir(dir)
                        .unwrap()
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                };
                assert!(
                    !names(&dir).contains(&"system".to_string()),
                    "{:?}",
                    names(&dir)
                );
                let package = if gone.is_some() { b.package } else { &lower };
                assert!(
                    fs::read(dir.join("System").join(package)).unwrap() == b.files[0].1,
                    "{}",
                    b.layer
                );
                assert_eq!(
                    names(&dir.join("System")).len(),
                    b.files.len() + 1,
                    "{:?}",
                    names(&dir.join("System"))
                );
                assert_eq!(
                    fs::read_to_string(dir.join("System/ectfix.INI")).unwrap(),
                    "my settings"
                );
                assert!(b.is_current(&dir) && b.is_usable(&dir, false));
            }
        }
    }

    /// Two spellings at once (not possible on every system): nothing is changed, and the warning names both.
    #[cfg(target_os = "linux")]
    #[test]
    fn two_spellings_at_once_change_nothing_and_are_named() {
        for (first, second) in [
            ("system/SmartTarget.u", "System/SmartTarget.u"),
            ("system/SmartTarget.int", "system/smarttarget.INT"),
            ("system/ECTFix.ini", "system/ectfix.ini"),
        ] {
            let d = data();
            let b = if first.contains("ECT") {
                &ECT_FIX
            } else {
                &SMART_TARGET
            };
            let dir = older(b, d.path());
            fs::create_dir_all(dir.join(second).parent().unwrap()).unwrap();
            fs::write(dir.join(second), "another").unwrap();
            let before = contents(&dir);
            let e = b.ensure(d.path()).unwrap_err().to_string();
            assert!(before == contents(&dir), "{second}: changed");
            for f in [first, second] {
                // The folders are what is there twice in the first case.
                let f = if first[7..] == second[7..] {
                    &f[..6]
                } else {
                    f
                };
                assert!(e.contains(&dir.join(f).display().to_string()), "{e}");
            }
        }
    }

    /// The game reads the overlay's `.mod` first, so that one decides about ECTFix.
    #[test]
    fn the_mod_file_in_the_overlay_decides_about_ect_fix() {
        let d = data();
        let p = profile("sd", "SupplyDrop", &["ect"]);
        let mods = p.overlay_dir(d.path()).join("Mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(
            mods.join("SupplyDrop.mod"),
            ECT_MOD.replace(ectfix::ECT_AI, "Mine.Squad"),
        )
        .unwrap();
        assert_eq!(played(&p, d.path(), true), ["ect", "smart-target"]);
        fs::write(mods.join("SupplyDrop.mod"), ECT_MOD).unwrap();
        assert_eq!(
            played(&p, d.path(), true),
            ["ect", "smart-target", "ect-fix"]
        );
    }

    /// A changed package needs a new [`VERSION`], or the layers already on players' disks stay old.
    #[test]
    fn the_version_belongs_to_these_packages() {
        let all: Vec<u64> = SMART_TARGET
            .files
            .iter()
            .chain(ECT_FIX.files)
            .map(|(_, b)| fingerprint(b))
            .collect();
        assert_eq!(
            (VERSION, all),
            (
                12,
                vec![
                    0x0a3a_1445_72ed_d996,
                    0xc553_f7bd_9a60_8da5,
                    0x68e7_7894_467c_c0a0
                ]
            ),
            "a file in data/prebuilt/ changed: raise VERSION and put its fingerprint here"
        );
    }

    #[test]
    fn a_build_of_the_players_own_is_told_from_ours() {
        let d = data();
        assert!(!own_build(d.path()), "nothing is there yet");
        ensure_layers(d.path()).unwrap();
        assert!(!own_build(d.path()), "ours");
        older(&SMART_TARGET, d.path());
        assert!(!own_build(d.path()), "an older one of ours, which the next start replaces");
        // One of a newer program.
        let dir = SMART_TARGET.dir(d.path());
        let stamp = fs::read_to_string(dir.join(STAMP_FILE)).unwrap();
        let (_, prints) = stamp.split_once('\n').unwrap();
        let newer = format!("version {}\n{prints}", VERSION + 1);
        fs::write(dir.join(STAMP_FILE), newer).unwrap();
        assert!(!own_build(d.path()));
        for own in [&SMART_TARGET, &ECT_FIX] {
            let d = data();
            ensure_layers(d.path()).unwrap();
            let package = own.dir(d.path()).join("system").join(own.package);
            fs::write(&package, "my build").unwrap();
            assert!(own_build(d.path()), "{}", own.layer);
            fs::remove_file(&package).unwrap();
            assert!(!own_build(d.path()), "no build at all");
        }
    }
}
