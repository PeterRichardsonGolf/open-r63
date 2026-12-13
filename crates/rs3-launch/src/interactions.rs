//! `Interaction.NotifyLevelChange`, delivered to every interaction.
//!
//! A mod's `Interaction` (an input hook, a HUD panel, a camera driver; the Community Edition
//! ships about twenty-five) sits in the viewport's `LocalInteractions` or the interaction
//! master's `GlobalInteractions` for the whole run, across level changes, and keeps its
//! manager or director: an actor of the level it was built for. Each of them has an
//! `event NotifyLevelChange()` that drops those references (and some remove the interaction),
//! as Unreal's own console forwards the event to its interactions.
//!
//! Raven Shield 1.60 never forwards it. `UGameEngine::NotifyLevelChange` (Engine.dll, called
//! through the vtable at a level change) calls the script event of the viewport's console and
//! of nothing else; `R6Console.NotifyLevelChange` calls `WindowConsole`'s, which does not
//! forward (the 1.60 script has no Super call and no loop over the interactions); and no code
//! in Engine.dll calls `UInteraction::eventNotifyLevelChange` (no call site, no vtable slot, the
//! event's name is used only there and in the engine's own `NotifyLevelChange`). So the handlers
//! are dead code and every interaction holds the last level's actors: a map is left in memory
//! after each mission, and the interactions that remove themselves in their handler pile up, one
//! per map, each holding its own level. The pawns, actors and textures of every mission played stay
//! (`docs/devenv.md`, Object census).
//!
//! This puts the delivery in: the vtable slot of `UGameEngine::NotifyLevelChange` points at a
//! host function that runs the engine's own function (the console's event), then calls
//! `eventNotifyLevelChange` on every live `Interaction` that is not a `Console` (the console
//! has had its call). `RS3_NOTIFY_INTERACTIONS=0` keeps 1.60's behaviour (the hook then only
//! counts the level changes, which the object census uses).

use std::sync::atomic::{AtomicU64, Ordering};

use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::guest_reflect::Reflect;

const GAME_ENGINE_NOTIFY: &str = "?NotifyLevelChange@UGameEngine@@UAEXXZ";
const INTERACTION_NOTIFY: &str = "?eventNotifyLevelChange@UInteraction@@QAEXXZ";

static LEVEL_CHANGES: AtomicU64 = AtomicU64::new(0);
static DELIVERED: AtomicU64 = AtomicU64::new(0);
/// `Class Name` of each interaction the last level change was delivered to, for the crash bundle.
static LAST: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The interactions the last level change was delivered to.
pub fn last_delivery() -> Vec<String> {
    LAST.lock().map(|l| l.clone()).unwrap_or_default()
}

/// (level changes seen, `NotifyLevelChange` calls made on interactions) since start.
pub fn stats() -> (u64, u64) {
    (LEVEL_CHANGES.load(Ordering::Relaxed), DELIVERED.load(Ordering::Relaxed))
}

struct Hook {
    original: u32,
    notify: u32,
    /// Deliver `NotifyLevelChange` to the interactions (off: only count the level changes).
    deliver: bool,
}

/// Addresses of the aligned dwords in `image` (loaded at `base`) that equal `word`.
fn find_word(image: &[u8], base: u32, word: u32) -> Vec<u32> {
    let pat = word.to_le_bytes();
    image
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, c)| **c == pat)
        .map(|(i, _)| base + 4 * i as u32)
        .collect()
}

/// Puts the hook in (always: it counts the level changes for the object census; with
/// `RS3_NOTIFY_INTERACTIONS=0` it delivers nothing). `Ok(false)` when `Engine.dll` is not the
/// build this was checked on (the function is not in exactly one vtable).
pub fn install(m: &mut Machine, engine: u32) -> Result<bool, ExecError> {
    let deliver = std::env::var("RS3_NOTIFY_INTERACTIONS").as_deref() != Ok("0");
    let function = m
        .get_proc_address(engine, GAME_ENGINE_NOTIFY)
        .ok_or_else(|| ExecError::Host("Engine.dll does not export UGameEngine::NotifyLevelChange".into()))?;
    let notify = m
        .get_proc_address(engine, INTERACTION_NOTIFY)
        .ok_or_else(|| ExecError::Host("Engine.dll does not export UInteraction::eventNotifyLevelChange".into()))?;
    let size = m.module(engine).map_or(0, |i| i.size);
    let mut image = vec![0u8; size as usize];
    m.mem().read_bytes(engine, &mut image)?;
    let slots = find_word(&image, engine, function);
    let [slot] = slots[..] else { return Ok(false) };
    m.set_ext(Hook { original: function, notify, deliver });
    let hook = m.register_host("rs3", "GameEngineNotifyLevelChange", on_level_change);
    m.mem_mut().write_u32(slot, hook)?;
    Ok(true)
}

/// Stands in for `UGameEngine::NotifyLevelChange()` (thiscall, no arguments).
fn on_level_change(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.cpu().gpr[1];
    let (original, notify, on) = {
        let h = m.ext::<Hook>().expect("installed with the hook");
        (h.original, h.notify, h.deliver)
    };
    m.call_this(original, this, &[])?;
    LEVEL_CHANGES.fetch_add(1, Ordering::Relaxed);
    if on && let Err(e) = deliver(m, notify) {
        eprintln!("[interactions] NotifyLevelChange: {e:?}");
    }
    Ok(HostRet::Ret)
}

/// `NotifyLevelChange` on each live interaction that is not a console.
fn deliver(m: &mut Machine, notify: u32) -> Result<(), ExecError> {
    let Ok(r) = Reflect::probe(m) else { return Ok(()) };
    let mut all = Vec::new();
    let mut consoles = Vec::new();
    for (k, obj, _) in r.objects_of_classes(m, &["Interaction", "Console"]) {
        if k == 0 { all.push(obj) } else { consoles.push(obj) }
    }
    let mut names = Vec::new();
    for obj in all.into_iter().filter(|o| !consoles.contains(o)) {
        let class = r.class_name(m, obj).unwrap_or_default();
        let name = r.object_name(m, obj).unwrap_or_default();
        names.push(format!("{class} {name}"));
        if let Ok(mut l) = LAST.lock() {
            l.clone_from(&names);
        }
        m.call_this(notify, obj, &[])?;
        DELIVERED.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_address_is_found_in_the_dwords_of_an_image() {
        let mut image = vec![0u8; 64];
        image[16..20].copy_from_slice(&0x1039_f3d0u32.to_le_bytes());
        image[41..45].copy_from_slice(&0x1039_f3d0u32.to_le_bytes()); // unaligned: not a slot
        assert_eq!(find_word(&image, 0x1052_e500, 0x1039_f3d0), vec![0x1052_e510]);
        assert!(find_word(&image, 0, 0xdead_beef).is_empty());
    }
}
