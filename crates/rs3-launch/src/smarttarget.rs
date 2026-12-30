//! The smart-target QoL layer: a compiled `SmartTarget.u` (source in `mods-src/smart-target/`).
//!
//! How it starts, in order of preference:
//! 1. `ServerActors`: the engine itself spawns a mod's `ServerActors` only when it listens for
//!    network players (`ULevel::Listen`), but OpenRVS, with `bUseMPModsInSinglePlayer=True`,
//!    spawns the active mod's `ServerActors` in single-player levels too. The launcher adds
//!    `ServerActors=SmartTarget.SmartTargetActor` to the overlay's copy of the active `.mod`.
//! 2. Fallback, without that OpenRVS setting: every mission builds one in-game root window from
//!    the class `InGameSingleRoot` names in the menu class defines file, so the launcher points
//!    that entry at `SmartTarget.SmartTargetRoot` (the game's own root window plus an
//!    installer), unless another mod already owns that entry.
//!
//! Either way it binds the roses' keys.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::modprofile::{ModProfile, valid_name};

/// The layer folder under `<data>/mods/`.
pub const LAYER: &str = "smart-target";
/// A layer with this file at its root is a smart-target layer.
pub const MARKER_FILE: &str = "rs3-smart-target.txt";
pub(crate) const MARKER_TEXT: &[u8] =
    b"smart-target layer: the launcher points InGameSingleRoot at SmartTarget.SmartTargetRoot\n";
/// The section and key in the menu class defines file.
pub const DEFINES_SECTION: &str = "UWindow.UWindowMenuClassDefines";
pub const DEFINES_KEY: &str = "InGameSingleRoot";
pub const VANILLA_ROOT: &str = "R6Menu.R6MenuInGameRootWindow";
pub const ROOT: &str = "SmartTarget.SmartTargetRoot";
/// The alias the go-code rose listens to.
/// The standard keys of these are in [`crate::keys::functions`].
pub const GO_ROSE_ALIAS: &str = rs3_pad::layout::ROSE_ACTION;
/// The alias of the team rose on its own key.
pub const TEAM_ROSE_ALIAS: &str = "SmartTeamRose";
/// The one-tap context order alias.
pub const COMMAND_ALIAS: &str = "SmartCommand";
/// The aim sample an LB tap sends first, bound to [`rs3_pad::layout::AIM_KEY`].
pub const AIM_ALIAS: &str = rs3_pad::layout::SMART_AIM_ACTION;
/// What the game binds to the aim key: a multiplayer drawing tool. The key is ours while the layer is on.
pub const AIM_KEY_STOCK: &str = "DrawingTool";
/// The weapon rose alias.
pub const GUN_ROSE_ALIAS: &str = "SmartGunRose";
/// The point-aim toggle's alias (`TogglePointAim` in the gun rose), bound to its own key.
pub const POINT_AIM_ALIAS: &str = rs3_pad::layout::POINT_AIM_ACTION;
/// The equipment rose alias.
pub const GEAR_ROSE_ALIAS: &str = "SmartGearRose";
/// Closes any open mod rose.
pub const ROSE_CANCEL_ALIAS: &str = "SmartRoseCancel";
/// Held while the pad is in use (the mod's hints name pad inputs then).
pub const PAD_HINT_ALIAS: &str = rs3_pad::layout::PAD_HINT_ACTION;
/// The mod's ROE cycle (with a caption): the pad's D-pad up
/// tap away from a door.
pub const ROE_ALIAS: &str = rs3_pad::layout::ROE_ACTION;

/// Whether a pack or the game folder has a SmartTarget package of its own, without our layer. One that the game
/// folder does not show (`hidden`) is not loaded, so it does not count.
pub fn in_pack(game: &Path, hidden: &HashSet<String>, layers: &[PathBuf]) -> bool {
    const PACKAGE: [&str; 2] = ["system", "SmartTarget.u"];
    let package = |d: &Path| crate::ini_seed::find_ci(d, &PACKAGE).is_some_and(|p| p.is_file());
    let shown = || !win_api::Vfs::new(game, game).with_hidden_game(hidden.clone()).hides_game(&PACKAGE.join("/"));
    layers.iter().any(|l| package(l)) || (package(game) && shown())
}

/// Dynamic Ops' Compliance key in our overlay (ruling 4, 2026-12-03): V, so H stays All Teams
/// Hold. The mod sends it (SmartTargetCA.COMPLY_KEY); nothing binds it in the profile.
pub const COMPLY_KEY: rs3_pad::keys::Key = rs3_pad::keys::Key::V;
/// ECT's ToggleRadioSilence, bound in the overlay's profile when the ECT fix layer is on.
pub const RADIO_SILENCE_ACTION: &str = crate::keys::functions::RADIO_SILENCE;
/// Pre-Recorded Messages leaves V (Comply's key) for I.
pub const PRE_REC_ACTION: &str = "PreRecMessages";
pub const PRE_REC_KEY: rs3_pad::keys::Key = rs3_pad::keys::Key::I;

/// The actor OpenRVS spawns in single player from the active mod's `ServerActors`.
pub const ACTOR: &str = "SmartTarget.SmartTargetActor";

/// Whether any layer is a smart-target layer that can play: with its marker and its package.
pub fn enabled(layers: &[PathBuf]) -> bool {
    crate::builtin_layers::has_smart_target(layers)
}

/// Whether an `openrvs.ini` text turns on `bUseMPModsInSinglePlayer`, the OpenRVS switch that
/// spawns the active mod's `ServerActors` in single-player levels.
pub fn openrvs_runs_server_actors(text: &str) -> bool {
    text.lines().any(|l| {
        l.split_once('=').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("bUseMPModsInSinglePlayer")
                && v.trim().eq_ignore_ascii_case("true")
        })
    })
}

/// Adds `ServerActors=<ACTOR>` to the `[Engine.GameEngine]` section of a `.mod` file's text,
/// after the section's last line (a new section at the end when there is none). Line endings
/// are kept. `None` when it is already listed (compared ignoring case).
pub fn with_server_actor(text: &str) -> Option<String> {
    with_list_entry(text, "Engine.GameEngine", "ServerActors", ACTOR)
}

/// The package whose `R6GadgetDescription` classes the gear menus list (the active mod's
/// `m_aDescriptionPackage`) and whose `.int` holds their names (`m_ALocFile`): the breaching shotgun's.
pub const DESC_PACKAGE: &str = "SmartTarget";

/// `text` (a `.mod` file) with `SmartTarget` in the `[Engine.R6Mod]` section's `m_aDescriptionPackage`
/// and `m_ALocFile` lists. `None` when both are already there.
pub fn with_desc_package(text: &str) -> Option<String> {
    let a = with_list_entry(text, "Engine.R6Mod", "m_aDescriptionPackage", DESC_PACKAGE);
    let t = a.as_deref().unwrap_or(text);
    with_list_entry(t, "Engine.R6Mod", "m_ALocFile", DESC_PACKAGE).or(a)
}

/// Undoes [`with_server_actor`] and [`with_desc_package`]: what an earlier start with the layer left
/// in the overlay's `.mod`. `None` when none of our entries is there.
pub fn without_mod_entries(text: &str) -> Option<String> {
    let ours = [
        ("Engine.GameEngine", "ServerActors", ACTOR),
        ("Engine.R6Mod", "m_aDescriptionPackage", DESC_PACKAGE),
        ("Engine.R6Mod", "m_ALocFile", DESC_PACKAGE),
    ];
    let mut section = "";
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim();
        }
        let is_ours = line.split_once('=').is_some_and(|(k, v)| {
            ours.iter().any(|(s, key, value)| {
                section.eq_ignore_ascii_case(s) && k.trim().eq_ignore_ascii_case(key) && v.trim().eq_ignore_ascii_case(value)
            })
        });
        if !is_ours {
            out.push_str(raw);
        }
    }
    (out.len() != text.len()).then_some(out)
}

/// Undoes [`with_root`]: `InGameSingleRoot` points at the game's own root again. `None` when it does
/// not point at ours.
pub fn without_root(text: &str) -> Option<String> {
    (with_root(text) == Ok(None))
        .then(|| crate::profile_ini::with_ini_value(text, DEFINES_SECTION, DEFINES_KEY, VANILLA_ROOT))
}

/// Adds `key=value` to `[section]` of an ini text, after the section's last non-blank line (a new
/// section at the end when there is none). Line endings are kept. `None` when that entry is already
/// there (compared ignoring case).
pub fn with_list_entry(text: &str, section: &str, key: &str, value: &str) -> Option<String> {
    let eol = match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let (mut inside, mut found, mut last) = (false, false, 0usize);
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if inside {
                break;
            }
            inside = name.trim().eq_ignore_ascii_case(section);
            found |= inside;
            if inside {
                last = i;
            }
        } else if inside && !line.is_empty() {
            last = i;
            if let Some((k, v)) = line.split_once('=')
                && k.trim().eq_ignore_ascii_case(key)
                && v.trim().eq_ignore_ascii_case(value)
            {
                return None;
            }
        }
    }
    let add = format!("{key}={value}{eol}");
    if found {
        if !lines[last].ends_with('\n') {
            lines[last].push_str(eol);
        }
        lines.insert(last + 1, add);
    } else {
        if let Some(l) = lines.last_mut()
            && !l.ends_with('\n')
        {
            l.push_str(eol);
        }
        lines.push(format!("[{section}]{eol}"));
        lines.push(add);
    }
    Some(lines.concat())
}

/// What the menu defines text should become: `InGameSingleRoot` pointing at [`ROOT`].
/// `Ok(None)` when it already does; `Err(current)` when another mod owns the entry (a value that
/// is neither vanilla's nor ours), which is left alone.
pub fn with_root(text: &str) -> Result<Option<String>, String> {
    let current = text
        .lines()
        .skip_while(|l| !l.trim().eq_ignore_ascii_case(&format!("[{DEFINES_SECTION}]")))
        .skip(1)
        .take_while(|l| !l.trim().starts_with('['))
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case(DEFINES_KEY).then(|| v.trim().to_string())
        });
    match current.as_deref() {
        Some(v) if v.eq_ignore_ascii_case(ROOT) => Ok(None),
        None => Ok(Some(crate::profile_ini::with_ini_value(text, DEFINES_SECTION, DEFINES_KEY, ROOT))),
        Some(v) if v.eq_ignore_ascii_case(VANILLA_ROOT) => {
            Ok(Some(crate::profile_ini::with_ini_value(text, DEFINES_SECTION, DEFINES_KEY, ROOT)))
        }
        Some(other) => Err(other.to_string()),
    }
}

/// Writes the layer's files: the compiled package, its own strings (read with
/// `Localize(..., "SmartTarget")`; without them an older copy is removed) and the marker, last.
pub(crate) fn write_layer(data: &Path, package: &[u8], int: Option<&[u8]>) -> std::io::Result<()> {
    use crate::builtin_layers::{place, replace_file};
    let layer = data.join("mods").join(LAYER);
    let (file, layer_int) = (place(&layer, "SmartTarget.u")?, place(&layer, "SmartTarget.int")?);
    std::fs::create_dir_all(file.parent().unwrap_or(&layer))?;
    replace_file(&file, package)?;
    match int {
        Some(int) => replace_file(&layer_int, int)?,
        None => match std::fs::remove_file(&layer_int) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        },
    }
    replace_file(&layer.join(MARKER_FILE), MARKER_TEXT)
}

/// Installs the layer from a compiled package and adds it to a profile. `base` is the profile
/// to start from (`vanilla` is built in and cannot hold layers, so it needs `as_name`); the
/// result is saved as `as_name`, else over `base`. Returns the profile written.
/// Refused while the game runs.
pub fn install(
    data: &Path,
    package: &Path,
    base: &str,
    as_name: Option<&str>,
) -> Result<String, String> {
    let name = as_name.unwrap_or(base);
    valid_name(name).map_err(|e| format!("profile {e}"))?;
    if name == "vanilla" {
        return Err("the built-in vanilla profile cannot take layers; use --as <new name>".into());
    }
    let is_package = package
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("u"))
        && package.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("SmartTarget"));
    if !is_package || !package.is_file() {
        return Err(format!("{} is not a SmartTarget.u file", package.display()));
    }
    let _lock = crate::launcher::profiles::begin(data)?;
    let mut profile = ModProfile::load(data, base)?;
    if !ModProfile::list(data).iter().any(|n| n == name) {
        crate::launcher::profiles::check_new_name(data, name)
            .map_err(|e| format!("{name:?}: {e}"))?;
    }
    let layer = data.join("mods").join(LAYER);
    let io = |e: std::io::Error| format!("installing {}: {e}", layer.display());
    // Our own strings ship as a sibling .int, matched in any case like the package.
    let dir = package.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let sibling = std::fs::read_dir(dir).map_err(io)?.flatten().map(|e| e.path()).find(|p| {
        p.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("SmartTarget.int"))
    });
    let int = sibling.map(std::fs::read).transpose().map_err(io)?;
    write_layer(data, &std::fs::read(package).map_err(io)?, int.as_deref()).map_err(io)?;
    crate::builtin_layers::stamp_installed(data, LAYER).map_err(io)?;
    if name != base {
        profile.title = Some(name.into());
    }
    profile.name = name.to_string();
    if !profile.layers.iter().any(|l| l == LAYER) {
        profile.layers.push(LAYER.to_string());
    }
    profile.save(data).map_err(|e| e.to_string())?;
    Ok(profile.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules of the launcher's RENAME: the file and the folder must work on every system.
    #[test]
    fn a_new_profile_has_a_name_that_no_other_has() {
        let d = tempfile::tempdir().unwrap();
        let package = d.path().join("SmartTarget.u");
        std::fs::write(&package, "x").unwrap();
        let data = d.path().join("data");
        for name in ["Campaign", "old."] {
            let p = ModProfile {
                name: name.into(),
                ..ModProfile::vanilla()
            };
            p.save(&data).unwrap();
        }
        for bad in ["Campaign.", "new ", "con", "a:b", "CAMPAIGN", "old"] {
            let e = install(&data, &package, "vanilla", Some(bad));
            assert!(e.is_err(), "{bad}: {e:?}");
        }
        assert_eq!(ModProfile::list(&data), ["vanilla", "Campaign", "old."]);
        assert!(!data.join("mods").exists(), "nothing is installed");
        // Its own name is no new one.
        assert_eq!(install(&data, &package, "old.", None).unwrap(), "old.");
        assert_eq!(
            install(&data, &package, "vanilla", Some("Campaign")).unwrap(),
            "Campaign"
        );
        assert_eq!(
            install(&data, &package, "vanilla", Some("new")).unwrap(),
            "new"
        );
    }

    #[test]
    fn the_desc_package_and_loc_file_are_added_once() {
        let t = "[Engine.R6Mod]\r\nm_aDescriptionPackage=R6Description\r\n// note\r\n\r\n[Engine.GameEngine]\r\nX=1\r\n";
        let out = with_desc_package(t).unwrap();
        assert_eq!(
            out,
            "[Engine.R6Mod]\r\nm_aDescriptionPackage=R6Description\r\n// note\r\nm_aDescriptionPackage=SmartTarget\r\nm_ALocFile=SmartTarget\r\n\r\n[Engine.GameEngine]\r\nX=1\r\n"
        );
        assert_eq!(with_desc_package(&out), None);
    }

    #[test]
    fn a_mod_file_without_the_section_gets_one() {
        let t = "[Engine.GameEngine]\nX=1";
        let out = with_desc_package(t).unwrap();
        assert_eq!(out, "[Engine.GameEngine]\nX=1\n[Engine.R6Mod]\nm_aDescriptionPackage=SmartTarget\nm_ALocFile=SmartTarget\n");
        // One of the two already there: only the other is added.
        let half = "[Engine.R6Mod]\nm_ALocFile=smarttarget\n";
        assert_eq!(with_desc_package(half).unwrap(), "[Engine.R6Mod]\nm_ALocFile=smarttarget\nm_aDescriptionPackage=SmartTarget\n");
        assert_eq!(with_list_entry("[A]\nk=v\n", "A", "k", "V"), None);
    }

    #[test]
    fn the_mod_and_root_entries_come_out_again() {
        let t = "[Engine.R6Mod]\r\nm_aDescriptionPackage=R6Description\r\n\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n";
        let on = with_server_actor(&with_desc_package(t).unwrap()).unwrap();
        assert_eq!(without_mod_entries(&on).as_deref(), Some(t));
        assert_eq!(without_mod_entries(t), None);
        assert_eq!(without_mod_entries("[Other]\nServerActors=SmartTarget.SmartTargetActor\n"), None);
        let d = "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\n";
        assert_eq!(without_root(&with_root(d).unwrap().unwrap()).as_deref(), Some(d));
        assert_eq!(without_root(d), None);
        assert_eq!(without_root(&d.replace(VANILLA_ROOT, "Other.Root")), None, "another mod's");
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs3-smarttarget-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_actor_is_added_to_the_game_engine_section_once() {
        let t = "[Engine.R6Mod]\r\nA=1\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n\r\n[Z]\r\nB=2\r\n";
        let out = with_server_actor(t).unwrap();
        assert_eq!(out, "[Engine.R6Mod]\r\nA=1\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\nServerActors=SmartTarget.SmartTargetActor\r\n\r\n[Z]\r\nB=2\r\n");
        assert_eq!(with_server_actor(&out), None);
        assert_eq!(
            with_server_actor("[A]\nx=1").unwrap(),
            "[A]\nx=1\n[Engine.GameEngine]\nServerActors=SmartTarget.SmartTargetActor\n"
        );
    }

    #[test]
    fn openrvs_switch_is_read() {
        assert!(openrvs_runs_server_actors("[OpenRVS.OpenMenuIntelWidget]\r\nbUseMPModsInSinglePlayer=True\r\n"));
        assert!(!openrvs_runs_server_actors("bUseMPModsInSinglePlayer=False\n"));
        assert!(!openrvs_runs_server_actors(""));
    }

    #[test]
    fn the_vanilla_root_is_replaced_keeping_line_endings() {
        let t = "[UWindow.UWindowMenuClassDefines]\r\nRegularRoot=R6Menu.R6MenuRootWindow\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\nX=1\r\n";
        let out = with_root(t).unwrap().unwrap();
        assert_eq!(out, t.replace(VANILLA_ROOT, ROOT));
        assert_eq!(with_root(&out), Ok(None));
    }

    #[test]
    fn a_missing_entry_is_added_and_another_mods_entry_is_left_alone() {
        let out = with_root("[UWindow.UWindowMenuClassDefines]\nA=1\n").unwrap().unwrap();
        assert_eq!(out, "[UWindow.UWindowMenuClassDefines]\nA=1\nInGameSingleRoot=SmartTarget.SmartTargetRoot\n");
        let theirs = "[UWindow.UWindowMenuClassDefines]\nInGameSingleRoot=Other.Root\n";
        assert_eq!(with_root(theirs), Err("Other.Root".to_string()));
    }

    #[test]
    fn a_key_in_another_section_does_not_count() {
        let t = "[UWindow.UWindowMenuClassDefines]\nA=1\n[Other]\nInGameSingleRoot=Other.Root\n";
        let out = with_root(t).unwrap().unwrap();
        assert!(out.contains("A=1\nInGameSingleRoot=SmartTarget.SmartTargetRoot\n[Other]"), "{out}");
    }

    #[test]
    fn install_copies_the_package_and_adds_the_layer_once() {
        let d = tmp("install");
        let pkg = d.join("SmartTarget.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec![],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
        .save(&d)
        .unwrap();
        assert_eq!(install(&d, &pkg, "sd", None).unwrap(), "sd");
        assert_eq!(install(&d, &pkg, "sd", None).unwrap(), "sd");
        let p = ModProfile::load(&d, "sd").unwrap();
        assert_eq!(p.layers, [LAYER]);
        assert_eq!(std::fs::read(d.join("mods/smart-target/system/SmartTarget.u")).unwrap(), b"pkg");
        assert!(enabled(&[d.join("mods/smart-target")]));
        assert!(!enabled(&[d]));
    }

    #[test]
    fn install_copies_a_sibling_int_file_when_there_is_one() {
        let d = tmp("int");
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let pkg = src.join("SmartTarget.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        // No .int next to the package: none in the layer.
        install(&d, &pkg, "vanilla", Some("a")).unwrap();
        assert!(!d.join("mods/smart-target/system/SmartTarget.int").exists());
        // A .int next to the package: copied beside the package.
        std::fs::write(src.join("SmartTarget.int"), b"[SmartTargetBreach]\r\nX=Y\r\n").unwrap();
        install(&d, &pkg, "vanilla", Some("b")).unwrap();
        assert_eq!(
            std::fs::read(d.join("mods/smart-target/system/SmartTarget.int")).unwrap(),
            b"[SmartTargetBreach]\r\nX=Y\r\n"
        );
        // A later install from a folder without one: the old strings are removed.
        let bare = d.join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::write(bare.join("SmartTarget.u"), b"pkg").unwrap();
        install(&d, &bare.join("SmartTarget.u"), "vanilla", Some("c")).unwrap();
        assert!(!d.join("mods/smart-target/system/SmartTarget.int").exists());
    }

    #[test]
    fn the_sibling_int_file_is_found_in_any_case() {
        let d = tmp("int-case");
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let pkg = src.join("smarttarget.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        std::fs::write(src.join("smarttarget.INT"), b"[S]\r\n").unwrap();
        install(&d, &pkg, "vanilla", Some("a")).unwrap();
        assert_eq!(std::fs::read(d.join("mods/smart-target/system/SmartTarget.int")).unwrap(), b"[S]\r\n");
    }

    #[test]
    fn vanilla_needs_a_new_name_and_keeps_its_keyword() {
        let d = tmp("vanilla");
        let pkg = d.join("SmartTarget.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        assert!(install(&d, &pkg, "vanilla", None).is_err());
        assert_eq!(install(&d, &pkg, "vanilla", Some("vanilla-smart")).unwrap(), "vanilla-smart");
        let p = ModProfile::load(&d, "vanilla-smart").unwrap();
        assert_eq!((p.mod_keyword.as_str(), p.layers.as_slice()), ("RavenShield", &[LAYER.to_string()][..]));
    }

    #[test]
    fn a_wrong_file_is_refused_before_anything_is_written() {
        let d = tmp("wrong");
        let pkg = d.join("Other.u");
        std::fs::write(&pkg, b"x").unwrap();
        assert!(install(&d, &pkg, "vanilla", Some("v2")).is_err());
        assert!(!d.join("mods").exists());
    }
}
