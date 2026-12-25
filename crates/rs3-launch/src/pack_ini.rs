//! What a new profile keeps of a mod pack's `user.ini`. A pack brings the file as its author last
//! played with it. The key binds and the mods' settings in it are part of the pack; the author's
//! name, mouse, volume, grey crosshair and hidden HUD parts are not: those are the player's own.
//!
//! The file counts as the author's while it has the author's placeholder for a name. The game writes
//! the player's name there, so a pack folder that somebody has played from keeps what is in it.

use std::path::{Path, PathBuf};

use crate::modprofile::ModProfile;
use crate::profile_ini::with_ini_value;
use crate::setup::check::ini_text;
use crate::setup::copy::{Meter, child_ci, write_whole};

const OPTIONS: &str = "Engine.R6GameOptions";
const INPUT: &str = "Engine.PlayerInput";
/// What the Community Edition (2.5 and 2.6) has for a name.
const NO_NAME: &str = "XX";

/// A setting that is the player's: `(section, key, as the pack ships it, as the stock game ships it)`.
type Own = (&'static str, &'static str, &'static str, &'static str);

/// Each on its own: one that is not as the pack ships it was set by somebody.
const EACH: &[Own] = &[
    (OPTIONS, "HUDShowCharacterInfo", "False", "True"),
    (OPTIONS, "HUDShowCurrentTeamInfo", "False", "True"),
    (OPTIONS, "HUDShowOtherTeamInfo", "False", "True"),
    (OPTIONS, "HUDShowWeaponInfo", "False", "True"),
    (OPTIONS, "HUDShowFPWeapon", "True", "True"),
    (OPTIONS, "HUDShowReticule", "False", "True"),
    (OPTIONS, "HUDShowWaypointInfo", "True", "True"),
    (OPTIONS, "HUDShowActionIcon", "True", "True"),
    (OPTIONS, "HUDShowPlayersName", "False", "True"),
    (OPTIONS, "ShowRadar", "False", "True"),
    // The crosshair: grey in the pack, also over a team mate.
    ("R6Weapons.R6Reticule", "m_Color", "(R=127,G=127,B=127,A=127)", "(R=255,G=0,B=0)"),
    (OPTIONS, "m_reticuleFriendColour", "(B=127,G=127,R=127,A=127)", "(B=0,G=255,R=0,A=0)"),
    (OPTIONS, "InvertMouse", "False", "False"),
    (OPTIONS, "AmbientVolume", "100", "100"),
    (OPTIONS, "VoicesVolume", "100", "100"),
    (OPTIONS, "MusicVolume", "100", "100"),
    (OPTIONS, "ArmPatchTexture", "LIGHTNING01.TGA", ""),
    (OPTIONS, "CharacterName", NO_NAME, "JOHNDOE"),
    ("DefaultPlayer", "Name", "JohnDoe", "JOHNDOE"),
];

/// All of them or none: the speed of the mouse is made of all four. The last is a time that the game
/// measures, so it does not tell whether somebody set the mouse.
const MOUSE: &[Own] = &[
    (OPTIONS, "MouseSensitivity", "0.000000", "16.000000"),
    (INPUT, "MouseSensitivity", "1.000000", "3.000000"),
    (INPUT, "MouseSmoothingMode", "0", "1"),
    (INPUT, "MouseSamplingTime", "0.001060", "0.011064"),
];

/// The author's password for a server.
const PASSWORD: &str = "m_szLastAdminPassword";

/// The first value of `key` in `[section]`.
fn value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.trim().eq_ignore_ascii_case(section);
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(v.trim());
        }
    }
    None
}

/// Nobody has played with this file since the pack's author.
fn is_the_authors(text: &str) -> bool {
    value(text, OPTIONS, "CharacterName").is_some_and(|n| n.eq_ignore_ascii_case(NO_NAME))
}

/// The pack's `user.ini` with the player's own settings, from `own` (a file of the player's) or
/// else as the stock game ships them. `None`: it is not the author's, and stays.
fn with_own_settings(pack: &str, own: Option<&str>) -> Option<String> {
    if !is_the_authors(pack) {
        return None;
    }
    let as_shipped = |&(section, key, shipped, _): &Own| {
        value(pack, section, key).is_some_and(|v| v.eq_ignore_ascii_case(shipped))
    };
    let mouse = if MOUSE[..3].iter().all(as_shipped) { MOUSE } else { &[] };
    let mut out = pack.to_string();
    for (section, key, _, stock) in EACH.iter().filter(|o| as_shipped(o)).chain(mouse) {
        let v = own.and_then(|t| value(t, section, key)).unwrap_or(stock);
        out = with_ini_value(&out, section, key, v);
    }
    let blank = |line: &str| {
        let key = line.split_once('=').map(|(k, _)| k.trim());
        if key.is_some_and(|k| k.eq_ignore_ascii_case(PASSWORD)) {
            let end = &line[line.trim_end_matches(['\r', '\n']).len()..];
            return format!("{PASSWORD}={end}");
        }
        line.to_string()
    };
    Some(out.split_inclusive('\n').map(blank).collect())
}

/// The text of a `user.ini`, and whether it is UTF-16: the game writes that when a name has letters
/// that its code page lacks. Any other file is read byte for byte.
fn decoded(bytes: &[u8]) -> (String, bool) {
    if bytes.starts_with(&[0xff, 0xfe]) {
        (ini_text(bytes), true)
    } else {
        (bytes.iter().copied().map(char::from).collect(), false)
    }
}

/// The bytes of the file, as [`decoded`] found it.
fn encoded(text: &str, utf16: bool) -> Vec<u8> {
    if utf16 {
        [0xfe_ff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
    } else {
        text.chars().map(|c| c as u8).collect() // each of them was a byte
    }
}

/// `text` without the lines that have other letters than ASCII ones.
fn ascii_lines(text: &str) -> String {
    text.split_inclusive('\n').filter(|l| l.is_ascii()).collect()
}

/// Whether the pack in the folder `pack` has key binds for new profiles.
pub(crate) fn has_key_binds(pack: &Path) -> bool {
    child_ci(pack, "Save").and_then(|s| child_ci(&s, "Profiles")).and_then(|p| child_ci(&p, "user.ini")).is_some()
}

/// Gives the profile `p` the player's own settings while its `user.ini` is still, byte for byte, the
/// one of a folder in `saves`, where `p` got its saves from: nobody has played with it, also when the
/// run that copied it was cut short. The settings come from the plain game's profile, or while that
/// has none, from `saves`.
pub(crate) fn keep_own_settings(
    data: &Path,
    p: &ModProfile,
    saves: &[PathBuf],
    meter: &mut Meter<'_>,
) -> Result<(), String> {
    let under = |save: &Path| child_ci(&child_ci(save, "Profiles")?, "user.ini");
    let save_of = |p: &ModProfile| child_ci(&p.overlay_dir(data), "Save");
    let Some(path) = save_of(p).and_then(|s| under(&s)) else { return Ok(()) };
    // What a link leads to is not the profile's. A junction of Windows is no folder here either.
    let is_dir = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    let is_file = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
    if !is_file || !path.ancestors().skip(1).take_while(|p| *p != data).all(is_dir) {
        return Ok(());
    }
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let bytes = std::fs::read(&path).map_err(failed)?;
    let read = |save: &PathBuf| std::fs::read(under(save)?).ok();
    if !saves.iter().filter_map(read).any(|b| b == bytes) {
        return Ok(());
    }
    let (pack, utf16) = decoded(&bytes);
    // A file without a name in it has none of these settings.
    let is_own = |t: &str| value(t, OPTIONS, "CharacterName").is_some() && !is_the_authors(t);
    let vanilla = save_of(&ModProfile::vanilla());
    let own = vanilla.iter().chain(saves).filter_map(|s| Some(decoded(&read(s)?))).find(|(t, _)| is_own(t));
    // Which letters the bytes of a file stand for is not known, so none go from one kind to the other.
    let own = own.map(|(t, wide)| if wide == utf16 { t } else { ascii_lines(&t) });
    let Some(text) = with_own_settings(&pack, own.as_deref()) else { return Ok(()) };
    write_whole(&path, &encoded(&text, utf16)).inspect_err(|e| meter.write_failed(e)).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with all these settings as the pack has them, a key bind and a setting of a mod.
    fn pack() -> String {
        let mut text = "[Engine.Input]\r\nR=Reload\r\n[A.Mod]\r\nm_iDoorSpeed=20\r\n\
                        m_szLastAdminPassword=secret\r\n"
            .to_string();
        for (section, key, shipped, _) in EACH.iter().chain(MOUSE) {
            text = with_ini_value(&text, section, key, shipped);
        }
        text
    }

    #[test]
    fn without_a_file_of_the_player_the_stock_settings_go_in() {
        let got = with_own_settings(&pack(), None).unwrap();
        for (section, key, _, stock) in EACH.iter().chain(MOUSE) {
            assert_eq!(value(&got, section, key), Some(*stock), "{section} {key}");
        }
        assert!(got.starts_with("[Engine.Input]\r\nR=Reload\r\n[A.Mod]\r\nm_iDoorSpeed=20\r\nm_szLastAdminPassword=\r\n"), "{got}");
        assert_eq!(with_own_settings(&got, None), None, "once is enough");
    }

    #[test]
    fn the_players_own_settings_go_in() {
        let mut own = String::new();
        for (section, key, v) in [
            (OPTIONS, "CharacterName", "Ding"),
            (OPTIONS, "HUDShowReticule", "False"),
            (OPTIONS, "MusicVolume", "40"),
            (OPTIONS, "MouseSensitivity", "7.000000"),
            ("Engine.Input", "R", "ToggleTeamHold"),
        ] {
            own = with_ini_value(&own, section, key, v);
        }
        let got = with_own_settings(&pack(), Some(&own)).unwrap();
        let v = |section, key| value(&got, section, key).unwrap();
        assert_eq!((v(OPTIONS, "CharacterName"), v(OPTIONS, "HUDShowReticule")), ("Ding", "False"));
        assert_eq!((v(OPTIONS, "MusicVolume"), v(OPTIONS, "MouseSensitivity")), ("40", "7.000000"));
        assert_eq!(v(OPTIONS, "HUDShowWeaponInfo"), "True", "not in the player's file: as stock");
        assert_eq!(v("Engine.Input", "R"), "Reload", "the pack's key bind");
    }

    #[test]
    fn what_somebody_set_in_the_pack_stays() {
        let named = with_ini_value(&pack(), OPTIONS, "CharacterName", "Ding");
        assert_eq!(with_own_settings(&named, None), None, "the player's file as a whole");
        let set = with_ini_value(&pack(), OPTIONS, "MusicVolume", "30");
        let set = with_ini_value(&set, INPUT, "MouseSmoothingMode", "1");
        let got = with_own_settings(&set, None).unwrap();
        assert_eq!(value(&got, OPTIONS, "MusicVolume"), Some("30"));
        assert_eq!(value(&got, INPUT, "MouseSensitivity"), Some("1.000000"), "no half of a mouse");
        assert_eq!(value(&got, OPTIONS, "HUDShowReticule"), Some("True"));
    }

    #[test]
    fn only_a_file_that_nobody_played_with_changes() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let put = |save: &Path, bytes: &[u8]| {
            std::fs::create_dir_all(save.join("Profiles")).unwrap();
            std::fs::write(save.join("Profiles/user.ini"), bytes).unwrap();
        };
        let named = |name: &str| with_ini_value(&pack(), OPTIONS, "CharacterName", name);
        let p = ModProfile { name: "merc".into(), ..ModProfile::vanilla() };
        let to = p.overlay_dir(&data).join("Save");
        let name = || {
            let (text, utf16) = decoded(&std::fs::read(to.join("Profiles/user.ini")).unwrap());
            (value(&text, OPTIONS, "CharacterName").unwrap().to_string(), utf16)
        };
        let (from, game) = (dir.path().join("pack/Save"), dir.path().join("game/Save"));
        let saves = [from.clone(), game.clone()];
        let keep = || keep_own_settings(&data, &p, &saves, &mut Meter::new(&mut |_| true)).unwrap();
        put(&from, pack().as_bytes());
        put(&game, &encoded(&named("Ren\u{e9}"), false));

        let played = with_ini_value(&pack(), "Engine.Input", "R", "Hold");
        put(&to, played.as_bytes());
        keep();
        assert_eq!(name(), (NO_NAME.into(), false), "played with: it stays");
        put(&to, pack().as_bytes());
        keep();
        assert_eq!(name(), ("Ren\u{e9}".into(), false), "from the game folder, byte for byte");

        // The plain game's profile comes first, but not with a pack's file in it, or without a name.
        let plain = ModProfile::vanilla().overlay_dir(&data).join("Save");
        for (own, want) in [
            (pack().into_bytes(), ("Ren\u{e9}", false)),
            (b"[Engine.Input]\r\nR=Hold\r\n".to_vec(), ("Ren\u{e9}", false)),
            (named("Ding").into_bytes(), ("Ding", false)),
            (encoded(&named("\u{41b}\u{435}\u{432}"), true), ("JOHNDOE", false)),
        ] {
            put(&plain, &own);
            put(&to, pack().as_bytes());
            keep();
            assert_eq!(name(), (want.0.to_string(), want.1));
        }

        // A pack's file in UTF-16 stays one.
        put(&plain, named("Ding").as_bytes());
        for save in [&from, &to] {
            put(save, &encoded(&pack(), true));
        }
        keep();
        assert_eq!(name(), ("Ding".into(), true));
        put(&plain, &encoded(&named("\u{41b}\u{435}\u{432}"), true));
        put(&to, &encoded(&pack(), true));
        keep();
        assert_eq!(name(), ("\u{41b}\u{435}\u{432}".into(), true));
    }

    /// The lines as the Community Edition 2.6 has them, not made from the lists.
    #[test]
    fn the_lines_of_the_pack_are_known() {
        let text = "[Engine.PlayerInput]\nMouseSensitivity=1.000000\nMouseSmoothingMode=0\nMouseSamplingTime=0.002000\n\
                    [R6Weapons.R6Reticule]\nm_Color=(R=127,G=127,B=127,A=127)\n[Engine.R6GameOptions]\n\
                    MouseSensitivity=0.000000\nHUDShowReticule=False\nInvertMouse=False\nCharacterName=XX\n";
        let own = "[Engine.PlayerInput]\nMouseSensitivity=2.500000\nMouseSmoothingMode=1\nMouseSamplingTime=0.009000\n\
                   [Engine.R6GameOptions]\nMouseSensitivity=9.000000\nInvertMouse=True\nCharacterName=Ding\n";
        let want = "[Engine.PlayerInput]\nMouseSensitivity=2.500000\nMouseSmoothingMode=1\nMouseSamplingTime=0.009000\n\
                    [R6Weapons.R6Reticule]\nm_Color=(R=255,G=0,B=0)\n[Engine.R6GameOptions]\n\
                    MouseSensitivity=9.000000\nHUDShowReticule=True\nInvertMouse=True\nCharacterName=Ding\n";
        assert_eq!(with_own_settings(text, Some(own)).as_deref(), Some(want));
    }

    #[test]
    fn a_link_is_left_alone_with_what_it_leads_to() {
        use crate::test_fs::link_dir;
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("pack/Save");
        std::fs::create_dir_all(from.join("Profiles")).unwrap();
        let file = from.join("Profiles/user.ini");
        std::fs::write(&file, pack()).unwrap();
        let p = ModProfile { name: "merc".into(), ..ModProfile::vanilla() };
        for link in ["", "Save", "Save/Profiles", "Save/Profiles/user.ini"] {
            let data = dir.path().join(format!("data-{}", link.replace('/', "-")));
            let mut at = p.overlay_dir(&data);
            if link.is_empty() {
                // The folder of all overlays: this one is in what it leads to.
                std::fs::create_dir_all(&data).unwrap();
                std::fs::create_dir_all(dir.path().join("elsewhere/merc/Save/Profiles")).unwrap();
                link_dir(&dir.path().join("elsewhere"), at.parent().unwrap());
                let there = dir.path().join("elsewhere/merc/Save/Profiles/user.ini");
                std::fs::write(&there, pack()).unwrap();
                keep_own_settings(&data, &p, std::slice::from_ref(&from), &mut Meter::new(&mut |_| true)).unwrap();
                assert_eq!(std::fs::read_to_string(&there).unwrap(), pack());
                continue;
            }
            at.push(link);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            let to = from.parent().unwrap().join(link);
            if to.is_dir() {
                link_dir(&to, &at);
            } else {
                // On Windows a link to a file needs a special right.
                #[cfg(unix)]
                std::os::unix::fs::symlink(&to, &at).unwrap();
                #[cfg(windows)]
                continue;
            }
            keep_own_settings(&data, &p, std::slice::from_ref(&from), &mut Meter::new(&mut |_| true)).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), pack(), "{link}");
            assert!(std::fs::symlink_metadata(&at).unwrap().file_type().is_symlink(), "{link}");
        }
        // A folder of that name is no error either.
        let data = dir.path().join("folder");
        std::fs::create_dir_all(p.overlay_dir(&data).join("Save/Profiles/user.ini")).unwrap();
        keep_own_settings(&data, &p, &[from], &mut Meter::new(&mut |_| true)).unwrap();
    }
}
