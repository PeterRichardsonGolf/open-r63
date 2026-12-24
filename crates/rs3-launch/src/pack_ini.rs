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

/// The bytes of the file, as [`decoded`] found it. A letter that does not fit makes it UTF-16.
fn encoded(text: &str, utf16: bool) -> Vec<u8> {
    let bytes: Result<Vec<u8>, _> = text.chars().map(u8::try_from).collect();
    match bytes {
        Ok(bytes) if !utf16 => bytes,
        _ => [0xfe_ff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
    }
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
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let bytes = std::fs::read(&path).map_err(failed)?;
    let read = |save: &PathBuf| std::fs::read(under(save)?).ok();
    if !saves.iter().filter_map(read).any(|b| b == bytes) {
        return Ok(());
    }
    let (pack, utf16) = decoded(&bytes);
    // A file without a name in it has none of these settings.
    let is_own = |t: &String| value(t, OPTIONS, "CharacterName").is_some() && !is_the_authors(t);
    let vanilla = save_of(&ModProfile::vanilla());
    let own = vanilla.iter().chain(saves).filter_map(|s| Some(decoded(&read(s)?).0)).find(is_own);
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
            (encoded(&named("\u{41b}\u{435}\u{432}"), true), ("\u{41b}\u{435}\u{432}", true)),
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
    }
}
