//! A briefing voice that is speaking keeps its sound bank.
//!
//! The briefing page loads the mission's voices, marks them to be dropped at the next clean-up of
//! the sound banks, and starts the first one. Community Edition starts its gun sound mods on that
//! same page, and they ask for a clean-up: build 412's `UDareAudioSubsystem::CleanUp` then stops
//! the voice and drops all of them, so the whole briefing is silent. Here a marked bank with a
//! voice that is speaking stays through a clean-up. It stays marked: the next one drops it, once
//! the page has stopped the voice (`docs/re/briefing-voices.md`).

use win_api::read_wstr;
use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::guest_reflect::GET_ENTRY;
use crate::hle::{detour, identity};

const CLEAN_UP: &str = "?CleanUp@UDareAudioSubsystem@@UAEXXZ";
const CLEAN_UP_RVA: u32 = 0x61b0;
/// `UDareAudioSubsystem`: the sounds that play (an array of pointers) and the banks (a map).
const PLAYING: u32 = 0x34;
const BANKS: u32 = 0x40;
/// A pair of that map and the pointer to the bank in it.
const PAIR_SIZE: u32 = 0x14;
const PAIR_BANK: u32 = 0x10;
/// A bank: its name (a string's text), what happens to it at a clean-up, and what loaded it.
const BANK_STATE: u32 = 0xc;
const BANK_KIND: u32 = 0x10;
const LOADED: u32 = 1;
const TO_DROP: u32 = 2;
/// `LBS_Gun`: what the briefing page loads its voices as, and what `BANK_UnloadGun` marks.
const KIND_GUN: u32 = 3;
/// A sound that plays: the `USound` and the slot it plays in.
const PLAYING_SLOT: u32 = 0xc;
const SLOT_SPEAK: u32 = 7;
/// `UObject::Outer` and `Name`; the name entry's text.
const OBJ_OUTER: u32 = 0x18;
const OBJ_NAME: u32 = 0x20;
const ENTRY_TEXT: u32 = 0xc;
/// No list here is near this long: the bound only stops a bad read.
const MOST: u32 = 4096;

struct Hook {
    original: u32,
    get_entry: u32,
    kept: u64,
    /// `RS3_VOICE_BANK=0`: as the game does it.
    on: bool,
}

/// Detours `CleanUp` of DareAudio.dll at `dare`. False, with nothing changed, unless the code is
/// build 412's.
pub fn install(m: &mut Machine, dare: u32, core: u32) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, dare, "DareAudio.dll")
        || !identity::image_is_412(m, core, "Core.dll")
        || m.get_proc_address(dare, CLEAN_UP) != Some(dare + CLEAN_UP_RVA)
    {
        return Ok(false);
    }
    let Some(get_entry) = m.get_proc_address(core, GET_ENTRY) else { return Ok(false) };
    let d = detour::entry(m, dare + CLEAN_UP_RVA, "KeepSpeakingVoice", clean_up)?;
    let on = std::env::var("RS3_VOICE_BANK").as_deref() != Ok("0");
    m.set_ext(Hook { original: d.original, get_entry, kept: 0, on });
    Ok(true)
}

/// `CleanUp` (thiscall, no arguments): the banks to keep count as loaded while it runs.
fn clean_up(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.cpu().gpr[1];
    let (original, get_entry, on) = {
        let h = m.ext::<Hook>().expect("installed with the detour");
        (h.original, h.get_entry, h.on)
    };
    // A list that cannot be read: the clean-up runs as the game has it.
    let keep = if on { speaking_banks(m, this, get_entry).unwrap_or_default() } else { Vec::new() };
    if keep.is_empty() {
        // The name lookup uses the register that holds `this`.
        m.cpu_mut().gpr[1] = this;
        return Ok(detour::pass(m, original));
    }
    for bank in &keep {
        m.mem_mut().write_u32(bank + BANK_STATE, LOADED)?;
    }
    m.ext_mut::<Hook>().expect("installed").kept += keep.len() as u64;
    let done = m.call_this(original, this, &[]);
    // `CleanUp` frees only the banks that it drops, so these are still there.
    for bank in &keep {
        m.mem_mut().write_u32(bank + BANK_STATE, TO_DROP)?;
    }
    done?;
    Ok(HostRet::Ret)
}

/// The marked banks that a voice speaks from now.
fn speaking_banks(m: &mut Machine, this: u32, get_entry: u32) -> Result<Vec<u32>, ExecError> {
    let (pairs, count) = array(m, this + BANKS)?;
    let mut marked = Vec::new();
    for i in 0..count {
        let bank = m.mem().read_u32(pairs + i * PAIR_SIZE + PAIR_BANK)?;
        if m.mem().read_u32(bank + BANK_STATE)? == TO_DROP && m.mem().read_u32(bank + BANK_KIND)? == KIND_GUN {
            let text = m.mem().read_u32(bank)?;
            marked.push((bank, read_wstr(m, text)?));
        }
    }
    if marked.is_empty() {
        return Ok(Vec::new());
    }
    let (sounds, count) = array(m, this + PLAYING)?;
    let mut speaking = Vec::new();
    for i in 0..count {
        let playing = m.mem().read_u32(sounds + i * 4)?;
        if m.mem().read_u32(playing + PLAYING_SLOT)? == SLOT_SPEAK {
            let sound = m.mem().read_u32(playing)?;
            speaking.push(package_name(m, sound, get_entry)?);
        }
    }
    let speaks = |name: &str| speaking.iter().flatten().any(|s| s.eq_ignore_ascii_case(name));
    Ok(marked.into_iter().filter(|(_, name)| speaks(name)).map(|(bank, _)| bank).collect())
}

/// An array's data and its length.
fn array(m: &Machine, at: u32) -> Result<(u32, u32), ExecError> {
    Ok((m.mem().read_u32(at)?, m.mem().read_u32(at + 4)?.min(MOST)))
}

/// The name of the package that `object` is in, which is its bank's name.
fn package_name(m: &mut Machine, object: u32, get_entry: u32) -> Result<Option<String>, ExecError> {
    if object == 0 {
        return Ok(None);
    }
    let mut at = object;
    for _ in 0..16 {
        match m.mem().read_u32(at + OBJ_OUTER)? {
            0 => break,
            outer => at = outer,
        }
    }
    let index = m.mem().read_u32(at + OBJ_NAME)?;
    let entry = m.call(get_entry, &[index])?;
    if entry == 0 {
        return Ok(None);
    }
    Ok(read_wstr(m, entry + ENTRY_TEXT).ok())
}

/// How often a bank was kept so far, if installed.
pub fn kept(m: &Machine) -> Option<u64> {
    m.ext::<Hook>().map(|h| h.kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Banks of (name, state, kind) and playing sounds of (package, slot) as the game keeps them.
    /// The stand-in for the name lookup returns its argument: a name's index is its entry.
    fn game(banks: &[(&str, u32, u32)], sounds: &[(&str, u32)]) -> (Machine, u32, u32, Vec<u32>) {
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        // mov eax, [esp+4]; xor ecx, ecx; ret (the game's lookup does not keep ECX either)
        let get_entry = win_api::testing::scratch(&mut m, &[0x8b, 0x44, 0x24, 0x04, 0x31, 0xc9, 0xc3]);
        let at = win_api::testing::scratch(&mut m, &[0u8; 0x1000]);
        let mut free = at + 0x100;
        let mut take = |n: u32| {
            free += n;
            free - n
        };
        let text = |m: &mut Machine, at: u32, s: &str| {
            for (i, c) in s.encode_utf16().chain([0]).enumerate() {
                m.mem_mut().write_u16(at + 2 * i as u32, c).unwrap();
            }
        };
        let (pairs, list) = (take(0x100), take(0x40));
        let mut made = Vec::new();
        for (i, (name, state, kind)) in banks.iter().enumerate() {
            let (bank, chars) = (take(0x20), take(0x40));
            text(&mut m, chars, name);
            for (off, v) in [(0, chars), (BANK_STATE, *state), (BANK_KIND, *kind)] {
                m.mem_mut().write_u32(bank + off, v).unwrap();
            }
            m.mem_mut().write_u32(pairs + i as u32 * PAIR_SIZE + PAIR_BANK, bank).unwrap();
            made.push(bank);
        }
        for (i, (package, slot)) in sounds.iter().enumerate() {
            let (playing, sound, pack, entry) = (take(0x10), take(0x30), take(0x30), take(0x60));
            text(&mut m, entry + ENTRY_TEXT, package);
            for (a, v) in [(list + 4 * i as u32, playing), (playing, sound), (playing + PLAYING_SLOT, *slot),
                (sound + OBJ_OUTER, pack), (pack + OBJ_NAME, entry)]
            {
                m.mem_mut().write_u32(a, v).unwrap();
            }
        }
        for (off, v) in [(PLAYING, list), (PLAYING + 4, sounds.len() as u32), (BANKS, pairs), (BANKS + 4, banks.len() as u32)] {
            m.mem_mut().write_u32(at + off, v).unwrap();
        }
        (m, at, get_entry, made)
    }

    #[test]
    fn only_a_marked_bank_with_a_speaking_voice_stays() {
        let banks = [("Voices_A", TO_DROP, KIND_GUN), ("Voices_B", TO_DROP, KIND_GUN), ("Voices_C", LOADED, KIND_GUN),
            ("Voices_D", TO_DROP, 2), ("Guns_E", TO_DROP, KIND_GUN)];
        let sounds = [("voices_a", SLOT_SPEAK), ("Voices_C", SLOT_SPEAK), ("Voices_D", SLOT_SPEAK), ("Guns_E", 2)];
        let (mut m, this, get_entry, made) = game(&banks, &sounds);
        assert_eq!(speaking_banks(&mut m, this, get_entry).unwrap(), vec![made[0]]);
    }

    #[test]
    fn the_bank_counts_as_loaded_in_the_clean_up_and_is_marked_again_after_it() {
        let (mut m, this, get_entry, made) = game(&[("Voices_A", TO_DROP, KIND_GUN)], &[("Voices_A", SLOT_SPEAK)]);
        // The clean-up's stand-in copies the state it finds: mov eax, [bank+0xc]; mov [this], eax; ret
        let mut code = vec![0xa1];
        code.extend((made[0] + BANK_STATE).to_le_bytes());
        code.extend([0x89, 0x01, 0xc3]);
        let original = win_api::testing::scratch(&mut m, &code);
        m.set_ext(Hook { original, get_entry, kept: 0, on: true });
        let hooked = m.register_host("rs3", "KeepSpeakingVoice", clean_up);
        m.call_this(hooked, this, &[]).unwrap();
        assert_eq!(m.mem().read_u32(this).unwrap(), LOADED, "in the clean-up");
        assert_eq!(m.mem().read_u32(made[0] + BANK_STATE).unwrap(), TO_DROP, "after it");
        assert_eq!(kept(&m), Some(1));
        // The voice has stopped: the clean-up sees the mark.
        m.mem_mut().write_u32(this + PLAYING + 4, 0).unwrap();
        m.call_this(hooked, this, &[]).unwrap();
        assert_eq!(m.mem().read_u32(this).unwrap(), TO_DROP);
        assert_eq!(kept(&m), Some(1));
    }

    #[test]
    fn the_clean_up_gets_its_object_when_another_voice_speaks() {
        let (mut m, this, get_entry, _) = game(&[("Voices_A", TO_DROP, KIND_GUN)], &[("Voices_B", SLOT_SPEAK)]);
        // The stand-in keeps its `this`: mov [ecx], ecx; ret
        let original = win_api::testing::scratch(&mut m, &[0x89, 0x09, 0xc3]);
        m.set_ext(Hook { original, get_entry, kept: 0, on: true });
        let hooked = m.register_host("rs3", "KeepSpeakingVoice", clean_up);
        m.call_this(hooked, this, &[]).unwrap();
        assert_eq!(m.mem().read_u32(this).unwrap(), this);
    }
}
