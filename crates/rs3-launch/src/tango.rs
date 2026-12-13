//! Twi's Tango AI (a Community Edition mod, package `TangoAI`) reads its tuning from
//! `system/TangoAI.ini`, section `[TangoAI.UpgradeTangoAI]`. The pack ships the suicide-bomber
//! chances at 8, 26 and 44 percent (recruit, veteran, elite); we chose lower ones, so the launcher writes the client settings `tango_suicide_recruit`,
//! `tango_suicide_veteran` and `tango_suicide_elite` into the overlay's copy of that file. The
//! layer's file (the pack's, under `mods/`) is never touched, and the other keys stay as shipped.

use crate::profile_ini::with_ini_value;

const SECTION: &str = "TangoAI.UpgradeTangoAI";
const KEYS: [&str; 3] = ["SUICIDE_recruit", "SUICIDE_veteran", "SUICIDE_elite"];

/// The value of `key` in `[SECTION]` of an ini text.
fn value(text: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.trim().eq_ignore_ascii_case(SECTION);
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

/// `current` (the overlay's file, else the pack's) with the three suicide keys set from
/// `want`: a number, or for `None` the pack's own value from `shipped`. `None` when nothing
/// changes (or the file lacks the section: a different TangoAI).
pub fn with_suicide(current: &str, shipped: &str, want: [Option<u8>; 3]) -> Option<String> {
    value(current, KEYS[0])?;
    let mut text = current.to_owned();
    for (key, want) in KEYS.iter().zip(want) {
        let v = match want {
            Some(n) => n.to_string(),
            None => value(shipped, key)?,
        };
        text = with_ini_value(&text, SECTION, key, &v);
    }
    (text != current).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACK: &str = "[TangoAI.UpgradeTangoAI]\r\nPATROL_veteran=18\r\n//SUICIDE BOMBERS\r\nSUICIDE_recruit=8\r\nSUICIDE_veteran=26\r\nSUICIDE_elite=44\r\nFLANKING_elite=50\r\n";

    #[test]
    fn the_three_chances_are_set_and_the_rest_stays() {
        let got = with_suicide(PACK, PACK, [Some(3), Some(5), Some(10)]).unwrap();
        assert_eq!(
            got,
            "[TangoAI.UpgradeTangoAI]\r\nPATROL_veteran=18\r\n//SUICIDE BOMBERS\r\nSUICIDE_recruit=3\r\nSUICIDE_veteran=5\r\nSUICIDE_elite=10\r\nFLANKING_elite=50\r\n"
        );
        assert_eq!(with_suicide(&got, PACK, [Some(3), Some(5), Some(10)]), None, "idempotent");
    }

    #[test]
    fn shipped_restores_the_packs_value() {
        let low = with_suicide(PACK, PACK, [Some(3), Some(5), Some(10)]).unwrap();
        assert_eq!(with_suicide(&low, PACK, [None, None, None]).as_deref(), Some(PACK));
        let mixed = with_suicide(&low, PACK, [None, Some(5), None]).unwrap();
        assert!(mixed.contains("SUICIDE_recruit=8") && mixed.contains("SUICIDE_veteran=5") && mixed.contains("SUICIDE_elite=44"));
    }

    #[test]
    fn a_file_without_the_section_is_left_alone() {
        assert_eq!(with_suicide("[Other]\r\nSUICIDE_elite=1\r\n", PACK, [Some(1), Some(1), Some(1)]), None);
    }
}
