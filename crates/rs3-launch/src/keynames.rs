//! Names for the side mouse buttons in the key-binding menu: EnhancedRS3's Localization
//! (`localization.cpp`, MIT). 1.60's `Interaction.GetKeyName` asks
//! `Localize("Interactions", "IK_" + key, "R6Menu")`, and the game's English text names the side
//! buttons `Unknown05` and `Unknown06`. For the English (`int`) text only, Core's wide `Localize`
//! answers "Mouse Button 4" and "Mouse Button 5" for those two keys.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity;

const LOCALIZE: &str = "?Localize@@YAPBGPBG000HH@Z";
const GET_LANGUAGE: &str = "?GetLanguage@UObject@@SAPBGXZ";
const NAMES: [(&str, &str); 2] = [("IK_Unknown05", "Mouse Button 4"), ("IK_Unknown06", "Mouse Button 5")];

/// The name to give for `key` in `section`, in `language` (or English with `force_int`).
pub fn key_name(section: &str, key: &str, language: &str, force_int: bool) -> Option<&'static str> {
    if !section.eq_ignore_ascii_case("Interactions") || !(force_int || language.eq_ignore_ascii_case("int")) {
        return None;
    }
    NAMES.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, n)| *n)
}

struct Hook {
    original: u32,
    get_language: u32,
    /// The two names as guest wide strings.
    names: [u32; 2],
    supplied: u64,
}

/// Detours Core.dll's wide `Localize` (module at `core`). False unless build 412's.
pub fn install(m: &mut Machine, core: u32) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, core, "Core.dll") {
        return Ok(false);
    }
    let (Some(at), Some(get_language)) = (m.get_proc_address(core, LOCALIZE), m.get_proc_address(core, GET_LANGUAGE)) else {
        return Ok(false);
    };
    let wide = |s: &str| -> Vec<u8> { s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() };
    let names = [win_api::alloc_guest(m, &wide(NAMES[0].1))?, win_api::alloc_guest(m, &wide(NAMES[1].1))?];
    let d = crate::hle::detour::entry(m, at, "KeyNamesLocalize", localize)?;
    m.set_ext(Hook { original: d.original, get_language, names, supplied: 0 });
    Ok(true)
}

/// `Localize(section, key, package, language, optional, forceInt)` (cdecl).
fn localize(m: &mut Machine) -> Result<HostRet, ExecError> {
    let esp = m.cpu().gpr[4];
    let mut args = [0u32; 6];
    for (k, a) in args.iter_mut().enumerate() {
        *a = m.mem().read_u32(esp + 4 + 4 * k as u32)?;
    }
    let (original, get_language, names) = {
        let h = m.ext::<Hook>().expect("installed with the detour");
        (h.original, h.get_language, h.names)
    };
    let result = m.call(original, &args)?;
    let text = |m: &Machine, p: u32| if p == 0 { String::new() } else { win_api::read_wstr(m, p).unwrap_or_default() };
    let mut answer = result;
    // Most calls are other sections: compare the section in place before reading anything.
    if wide_eq_ci(m, args[0], "Interactions") {
        let (section, key) = ("Interactions".to_owned(), text(m, args[1]));
        let language = if args[3] != 0 { text(m, args[3]) } else { let p = m.call(get_language, &[])?; text(m, p) };
        if let Some(name) = key_name(&section, &key, &language, args[5] != 0) {
            answer = if name == NAMES[0].1 { names[0] } else { names[1] };
            m.ext_mut::<Hook>().expect("installed").supplied += 1;
        }
    }
    m.cpu_mut().gpr[0] = answer;
    Ok(HostRet::Ret)
}

/// Whether the guest wide string at `p` is `s` (ASCII, case ignored), read no further than needed.
fn wide_eq_ci(m: &Machine, p: u32, s: &str) -> bool {
    if p == 0 {
        return false;
    }
    for (k, c) in s.bytes().chain([0]).enumerate() {
        let Ok(w) = m.mem().read_u16(p + 2 * k as u32) else { return false };
        if w > 0x7f || !(w as u8).eq_ignore_ascii_case(&c) {
            return false;
        }
    }
    true
}

/// Names supplied so far, if installed.
pub fn supplied(m: &Machine) -> Option<u64> {
    m.ext::<Hook>().map(|h| h.supplied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_4_and_5_have_names() {
        assert_eq!(key_name("Interactions", "IK_Unknown05", "int", false), Some("Mouse Button 4"));
        assert_eq!(key_name("interactions", "ik_unknown06", "INT", false), Some("Mouse Button 5"));
    }

    #[test]
    fn other_languages_and_sections_are_left() {
        assert_eq!(key_name("Interactions", "IK_Unknown05", "frt", false), None);
        assert_eq!(key_name("Options", "IK_Unknown05", "int", false), None);
        assert_eq!(key_name("Interactions", "IK_Space", "int", false), None);
    }

    #[test]
    fn force_int_wins_over_the_language() {
        assert_eq!(key_name("Interactions", "IK_Unknown05", "frt", true), Some("Mouse Button 4"));
    }
}
