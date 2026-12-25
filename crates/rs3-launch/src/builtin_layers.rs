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
//! while they still match the stamp, and only when its own version is higher. A layer from before
//! stamps is ours when its files are byte for byte a release's ([`BuiltIn::released`]). Anything
//! else is the player's own copy and stays as it is; deleting its folder brings ours back.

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
/// releases without stamps, 0 in a stamp for a write that was cut short.
const VERSION: u32 = 2;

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
    /// Fingerprints of `files`, in their order, for each release that had no stamps.
    released: &'static [&'static [u64]],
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
    released: &[
        &[0x7255_df4b_1878_ecdc, 0xc553_f7bd_9a60_8da5],
        // The same release from a clone that converted the `.int` to CRLF line endings.
        &[0x7255_df4b_1878_ecdc, 0xab08_6063_bf64_425a],
    ],
    write: |data| smarttarget::write_layer(data, SMART_TARGET_U, Some(SMART_TARGET_INT)),
};

const ECT_FIX: BuiltIn = BuiltIn {
    layer: ectfix::LAYER,
    marker: ectfix::MARKER_FILE,
    package: "ECTFix.u",
    files: &[("ECTFix.u", ECT_FIX_U)],
    released: &[&[0x68e7_7894_467c_c0a0]],
    write: |data| ectfix::write_layer(data, ECT_FIX_U),
};

/// Writes `path` whole or not at all: another copy of the program may be reading it.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.new", std::process::id()));
    let tmp = path.with_file_name(name);
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

impl BuiltIn {
    fn dir(&self, data: &Path) -> PathBuf {
        data.join("mods").join(self.layer)
    }

    fn stamp(&self) -> String {
        let mut s = format!("version {VERSION}\n");
        for (name, bytes) in self.files {
            s.push_str(&format!("{name} {:016x}\n", fingerprint(bytes)));
        }
        s
    }

    /// Whether the layer's files on disk have these fingerprints, in the order of `files`.
    fn on_disk_is(&self, dir: &Path, prints: &[u64]) -> bool {
        prints.len() == self.files.len()
            && self.files.iter().zip(prints).all(|((name, _), print)| {
                std::fs::read(dir.join("system").join(name))
                    .is_ok_and(|b| fingerprint(&b) == *print)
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

    /// Whether the layer is missing, or an older one of ours that nobody changed.
    fn wants_writing(&self, dir: &Path) -> io::Result<bool> {
        match std::fs::read_to_string(dir.join(STAMP_FILE)) {
            Ok(text) => Ok(self.read_stamp(&text).is_some_and(|(version, written)| {
                version == 0 || (version < VERSION && self.on_disk_is(dir, &written))
            })),
            // No marker and no package either: not a layer yet. A first write that was stopped
            // before its stamp leaves such a folder.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((!dir.join(self.marker).exists()
                && !self.has_package(dir))
                || self.is_current(dir)
                || self.released.iter().any(|r| self.on_disk_is(dir, r))),
            Err(e) => Err(e),
        }
    }

    /// The version and the fingerprints, in the order of `files`. `None`: not a stamp of ours.
    fn read_stamp(&self, text: &str) -> Option<(u32, Vec<u64>)> {
        let mut lines = text.lines();
        let version = lines
            .next()?
            .strip_prefix("version ")?
            .trim()
            .parse()
            .ok()?;
        let prints: Vec<(&str, u64)> = lines
            .filter_map(|l| {
                let (name, print) = l.split_once(' ')?;
                Some((name, u64::from_str_radix(print.trim(), 16).ok()?))
            })
            .collect();
        let of = |name: &str| prints.iter().find(|(n, _)| *n == name).map(|(_, p)| *p);
        Some((
            version,
            self.files.iter().filter_map(|(name, _)| of(name)).collect(),
        ))
    }

    fn ensure(&self, data: &Path) -> io::Result<()> {
        let dir = self.dir(data);
        if !self.wants_writing(&dir)? {
            return Ok(());
        }
        std::fs::create_dir_all(&dir)?;
        replace_file(&dir.join(STAMP_FILE), b"version 0\n")?;
        (self.write)(data)?;
        replace_file(&dir.join(STAMP_FILE), self.stamp().as_bytes())
    }

    /// Whether a newer version of the program wrote the layer and nobody changed it since.
    fn is_newer(&self, dir: &Path) -> bool {
        std::fs::read_to_string(dir.join(STAMP_FILE))
            .ok()
            .and_then(|text| self.read_stamp(&text))
            .is_some_and(|(version, written)| version > VERSION && self.on_disk_is(dir, &written))
    }

    /// Whether `layer` is this one: by its folder name or its marker file.
    fn is(&self, layer: &Path) -> bool {
        layer
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(self.layer))
            || layer.join(self.marker).is_file()
    }

    fn has_package(&self, layer: &Path) -> bool {
        find_ci(layer, &["system", self.package]).is_some_and(|p| p.is_file())
    }

    /// Whether a start can play the layer in `dir`. A `preview` also counts what the start writes.
    fn is_usable(&self, dir: &Path, preview: bool) -> bool {
        (dir.join(self.marker).is_file() && self.has_package(dir))
            || (preview && self.wants_writing(dir).unwrap_or(false))
    }

    /// Puts the layer on top of `layers`, unless one of them is it or has its package already.
    fn add_to(&self, layers: &mut Vec<PathBuf>, data: &Path, preview: bool) {
        if layers.iter().any(|l| self.is(l) || self.has_package(l)) {
            return;
        }
        let dir = self.dir(data);
        if self.is_usable(&dir, preview) {
            layers.push(dir);
        } else {
            eprintln!(
                "warning: squad orders: no usable layer at {}; starting without it",
                dir.display()
            );
        }
    }
}

/// One line for each of our layers in `layers` that is the player's own copy and differs from the
/// built-in one, so that a kept older copy is no surprise.
fn kept_notes(layers: &[PathBuf], data: &Path) -> Vec<String> {
    let kept = |b: &&&BuiltIn| {
        let dir = b.dir(data);
        layers.contains(&dir) && !b.is_current(&dir) && !b.is_newer(&dir)
    };
    let note = |b: &BuiltIn| {
        format!(
            "squad orders: {} holds your own copy, which is not updated; delete that folder to get the built-in one",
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
    let ours = |rel: &Path| {
        let rel = rel
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let stamp = STAMP_FILE.to_ascii_lowercase();
        rel.starts_with(&stamp)
            || rel == format!("system/{}", ectfix::INI_FILE).to_ascii_lowercase()
            || [&SMART_TARGET, &ECT_FIX].iter().any(|b| {
                rel == b.marker.to_ascii_lowercase()
                    || b.files
                        .iter()
                        .any(|(f, _)| rel == format!("system/{f}").to_ascii_lowercase())
            })
    };
    let mut folders = vec![layer.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            // A link counts as a file: it is not followed.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
                continue;
            }
            let rel = path.strip_prefix(layer).unwrap_or(&path);
            if !ours(rel) {
                return Some(format!(
                    "warning: squad_orders = off leaves out all of {}, which also holds files that are not ours ({}); move them to a layer of their own to keep them",
                    layer.display(),
                    rel.display()
                ));
            }
        }
    }
    None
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
        b.has_package(&dir)
            && !b.is_current(&dir)
            && !b.is_newer(&dir)
            && !b.wants_writing(&dir).unwrap_or(false)
    })
}

/// Writes our layers from the program itself when missing or older; a player's own newer or changed
/// copy stays.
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

/// The layers this profile plays with. On: adds SmartTarget, and ECTFix when a layer sets an Elite
/// Counter-Terror squad AI. Off: takes both out. Vanilla: returned as it is. Profile files are
/// never written.
pub fn with_squad_orders(
    p: &ModProfile,
    layers: Vec<PathBuf>,
    data: &Path,
    on: bool,
) -> Result<Vec<PathBuf>, String> {
    orders(p, layers, data, on, false)
}

fn orders(
    p: &ModProfile,
    layers: Vec<PathBuf>,
    data: &Path,
    on: bool,
    preview: bool,
) -> Result<Vec<PathBuf>, String> {
    let mut layers = layers;
    if p.name == "vanilla" {
        return Ok(layers);
    }
    if !on {
        layers.retain(|l| {
            let ours = SMART_TARGET.is(l) || ECT_FIX.is(l);
            if ours
                && !preview
                && let Some(note) = left_out_note(l)
            {
                eprintln!("{note}");
            }
            !ours
        });
        return Ok(layers);
    }
    SMART_TARGET.add_to(&mut layers, data, preview);
    if sets_ect_ai(&layers, &p.mod_keyword)? {
        ECT_FIX.add_to(&mut layers, data, preview);
    }
    Ok(layers)
}

/// The folders a start of `p` mounts, checked to exist: the profile's own, with our layers in or
/// out as `squad_orders` says. A layer of ours that cannot be written is left out with a warning.
pub fn play_layers(
    p: &ModProfile,
    data: &Path,
    squad_orders: bool,
) -> Result<Vec<PathBuf>, String> {
    if squad_orders
        && p.name != "vanilla"
        && let Err(e) = ensure_layers(data)
    {
        eprintln!("warning: squad orders: cannot write our script mods: {e}");
    }
    let layers = orders(p, listed_layers(p, data)?, data, squad_orders, false)?;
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

/// [`play_layers`] for a preview, which writes nothing: a layer of ours that a start would write is in
/// the list although its folder may not be there yet (then on top, wherever the profile lists it). Also whether SmartTarget plays.
pub fn preview_layers(
    p: &ModProfile,
    data: &Path,
    squad_orders: bool,
) -> Result<(Vec<PathBuf>, bool), String> {
    let layers = orders(p, listed_layers(p, data)?, data, squad_orders, true)?;
    let smart = smarttarget::enabled(&layers)
        || layers
            .iter()
            .any(|l| *l == SMART_TARGET.dir(data) && SMART_TARGET.is_usable(l, true));
    Ok((layers, smart))
}

/// Whether the `.mod` the profile starts (keyword `kw`) names the Elite Counter-Terror squad AI that
/// ECTFix patches. The top layer's file counts, as in the game: `Mods/<kw>.mod`, else one with that
/// keyword.
fn sets_ect_ai(layers: &[PathBuf], kw: &str) -> Result<bool, String> {
    let read = |p: &Path| {
        std::fs::read(p)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let own = format!("{kw}.mod");
    if let Some(file) = layers
        .iter()
        .rev()
        .find_map(|l| find_ci(l, &["Mods", &own]).filter(|p| p.is_file()))
    {
        return Ok(ectfix::with_ai_class(&read(&file)?).is_ok());
    }
    for layer in layers.iter().rev() {
        let Some(mods) = find_ci(layer, &["Mods"]) else {
            continue;
        };
        let files = std::fs::read_dir(&mods).map_err(|e| format!("{}: {e}", mods.display()))?;
        let is_mod = |p: &PathBuf| {
            p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mod"))
        };
        let mut files: Vec<PathBuf> = files.flatten().map(|e| e.path()).filter(is_mod).collect();
        files.sort();
        for file in files {
            let text = read(&file)?;
            if crate::ini_value(&text, "m_szKeyword")
                .is_some_and(|k| k.trim_matches('"').trim().eq_ignore_ascii_case(kw))
            {
                return Ok(ectfix::with_ai_class(&text).is_ok());
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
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
            with_squad_orders(&ModProfile::vanilla(), given.clone(), d.path(), false).unwrap(),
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
        assert_eq!(played(&p, d.path(), true), ["pack"]);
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
            n[0].contains(&dir.display().to_string()) && n[0].contains("delete"),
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
        let (seen, smart) = preview_layers(&p, d.path(), true).unwrap();
        assert!(!SMART_TARGET.dir(d.path()).exists() && !ECT_FIX.dir(d.path()).exists());
        let mods = d.path().join("mods");
        assert_eq!(
            seen,
            ["ect", "smart-target", "ect-fix"].map(|l| mods.join(l))
        );
        assert!(smart);
        let (off, smart) = preview_layers(&p, d.path(), false).unwrap();
        assert!(off == [mods.join("ect")] && !smart);
        assert_eq!(
            preview_layers(&ModProfile::vanilla(), d.path(), true).unwrap(),
            (vec![], false)
        );
        // After a start the preview is the same.
        play_layers(&p, d.path(), true).unwrap();
        assert!(preview_layers(&p, d.path(), true).unwrap().1);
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
                2,
                vec![
                    0x799a_239e_b6b8_29c6,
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
