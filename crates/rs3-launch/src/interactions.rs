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
//! has had its call).
//!
//! The menus hold a level too. Their root window is built while the mission's map still runs,
//! and OpenRVS's server list page spawns its list fetcher (`OpenServerList`, an actor) in that
//! level and keeps it in `OpenMultiPlayerWidget.OS`. The page lives until the next mission
//! starts, after the load's collections, so the old map outlives them all. The same hook empties
//! that reference: the page checks it before each use, and the actor cannot work in a level that
//! no longer runs. Two facts of 1.60 decide which references go:
//! - The engine announces a change while the old level still runs: `UGameEngine::LoadMap` and the
//!   way back to the menus in `Browse` call `NotifyLevelChange` before they take the player out of
//!   the old level and put the next one in. So the level the player is in at that moment is the one
//!   to let go of, not one to spare.
//! - `Entry`, the menus' level, is never unloaded. A page built there (the menus of the game's
//!   start) keeps its actor: it holds no mission's map.
//!
//! `RS3_NOTIFY_INTERACTIONS=0` keeps 1.60's behaviour (the hook then only counts the level
//! changes, which the object census uses).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::guest_reflect::{PropKind, Reflect, layout};
use crate::staticbatch;

const GAME_ENGINE_NOTIFY: &str = "?NotifyLevelChange@UGameEngine@@UAEXXZ";
const INTERACTION_NOTIFY: &str = "?eventNotifyLevelChange@UInteraction@@QAEXXZ";

/// Menu pages that keep an actor of the level they were built in, and the property it is in:
/// (class, property), subclasses included.
const PAGE_ACTORS: [(&str, &str); 1] = [("OpenMultiPlayerWidget", "OS")];
/// The menus' level (its package): it stays loaded for the whole run.
const ENTRY: &str = "Entry";

static LEVEL_CHANGES: AtomicU64 = AtomicU64::new(0);
static DELIVERED: AtomicU64 = AtomicU64::new(0);
/// The garbage collections run by the last level change.
static COLLECTIONS_AT_CHANGE: AtomicU64 = AtomicU64::new(0);
/// What the hook's own look at the object table cost at the last level change, microseconds.
static SCAN_US: AtomicU64 = AtomicU64::new(0);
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

/// The garbage collections run (`staticbatch::collections`) when the last level change was
/// announced: a load's own collections all come after that.
pub fn collections_at_change() -> u64 {
    COLLECTIONS_AT_CHANGE.load(Ordering::Relaxed)
}

/// What finding the interactions and menu pages cost at the last level change, ms.
pub fn scan_ms() -> f64 {
    SCAN_US.load(Ordering::Relaxed) as f64 / 1000.0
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
    // One look at the object table, before the engine's own call: an actor that call makes for a
    // page is not one of an earlier level.
    let mut told = None;
    if on && let Ok(r) = Reflect::probe(m) {
        let started = Instant::now();
        let found = Found::look(m, &r);
        SCAN_US.store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        if let Err(e) = drop_page_actors(m, &r, &found.pages) {
            eprintln!("[interactions] menu pages: {e:?}");
        }
        told = Some((r, found.interactions));
    }
    m.call_this(original, this, &[])?;
    COLLECTIONS_AT_CHANGE.store(staticbatch::collections(m), Ordering::Relaxed);
    LEVEL_CHANGES.fetch_add(1, Ordering::Relaxed);
    if let Some((r, interactions)) = told
        && let Err(e) = deliver(m, &r, notify, &interactions)
    {
        eprintln!("[interactions] NotifyLevelChange: {e:?}");
    }
    Ok(HostRet::Ret)
}

/// What a level change concerns, from one pass over the object table.
#[derive(Debug, Default)]
struct Found {
    /// The interactions that are not consoles: (object, class).
    interactions: Vec<(u32, u32)>,
    /// The pages of [`PAGE_ACTORS`]: (which, object, class).
    pages: Vec<(usize, u32, u32)>,
}

impl Found {
    fn look(m: &mut Machine, r: &Reflect) -> Found {
        let names: Vec<&str> = ["Interaction", "Console"].into_iter().chain(PAGE_ACTORS.map(|(c, _)| c)).collect();
        let mut f = Found::default();
        let mut consoles = Vec::new();
        for (k, obj, class) in r.objects_of_classes(m, &names) {
            match k {
                0 => f.interactions.push((obj, class)),
                1 => consoles.push(obj),
                _ => f.pages.push((k - 2, obj, class)),
            }
        }
        f.interactions.retain(|(o, _)| !consoles.contains(o));
        f
    }
}

/// Empties [`PAGE_ACTORS`] in these pages, but for an actor of the menus' own level. Returns how
/// many it emptied.
fn drop_page_actors(m: &mut Machine, r: &Reflect, pages: &[(usize, u32, u32)]) -> Result<u32, ExecError> {
    let mut dropped = 0;
    for &(k, obj, class) in pages {
        let Some(p) = r.find_property(m, class, PAGE_ACTORS[k].1).filter(|p| p.kind == PropKind::Object) else { continue };
        if let Some(actor) = r.read_ref(m, obj, &p)
            && !in_entry(m, r, actor)
        {
            m.mem_mut().write_u32(obj + p.offset, 0)?;
            dropped += 1;
        }
    }
    Ok(dropped)
}

/// Whether `obj` belongs to the menus' level: the outermost object around it is that map's package
/// (an actor's `Outer` is the package itself, not the `Level`).
fn in_entry(m: &mut Machine, r: &Reflect, obj: u32) -> bool {
    let mut at = obj;
    // Three deep at most in the game; the bound is for a chain that is not one.
    for _ in 0..8 {
        match m.mem().read_u32(at.wrapping_add(layout::OBJ_OUTER)) {
            Ok(0) => return at != obj && r.object_name(m, at).is_some_and(|n| n.eq_ignore_ascii_case(ENTRY)),
            Ok(outer) => at = outer,
            Err(_) => return false,
        }
    }
    false
}

/// `NotifyLevelChange` on each of these interactions that is still alive: the engine's own call or
/// another one's handler may have ended it.
fn deliver(m: &mut Machine, r: &Reflect, notify: u32, interactions: &[(u32, u32)]) -> Result<(), ExecError> {
    let mut names = Vec::new();
    for &(obj, class) in interactions {
        if !r.is_alive(m, obj, class) {
            continue;
        }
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
    use crate::devenv::guest_reflect::{layout, world};

    /// A world with the server list page's class, a subclass of it and two maps' packages.
    struct Pages {
        w: world::World,
        page: u32,
        sub: u32,
        entry: u32,
        mission: u32,
    }

    fn pages() -> Pages {
        let mut w = world::World::new();
        let class_class = w.m.mem().read_u32(w.actor_class + layout::OBJ_CLASS).unwrap();
        let (object, objp) = (w.base, w.obj_prop);
        let page = w.class("OpenMultiPlayerWidget", object);
        w.set(page + layout::OBJ_CLASS, class_class);
        w.prop(page, "OS", objp, 0x60, 0);
        w.prop(page, "Other", objp, 0x64, 0);
        let sub = w.class("SomePacksPage", page);
        w.set(sub + layout::OBJ_CLASS, class_class);
        let (entry, mission) = (w.object("Entry", object), w.object("Penthouse", object));
        Pages { w, page, sub, entry, mission }
    }

    /// An actor of the map whose package is `package`.
    fn actor_in(w: &mut world::World, name: &str, package: u32) -> u32 {
        let class = w.actor_class;
        let a = w.object(name, class);
        w.set(a + layout::OBJ_OUTER, package);
        a
    }

    fn change(w: &mut world::World) -> u32 {
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, w.get_entry).unwrap();
        let found = Found::look(&mut w.m, &r);
        assert_eq!(r.scans.get(), 1, "one pass over the table");
        drop_page_actors(&mut w.m, &r, &found.pages).unwrap()
    }

    #[test]
    fn a_menu_page_lets_go_of_the_old_levels_actor() {
        let Pages { mut w, page, sub, mission, .. } = pages();
        let actor = actor_in(&mut w, "OpenServerList1", mission);
        let (a, b) = (w.object("Page0", sub), w.object("Page1", page));
        w.set(a + 0x60, actor);
        w.set(a + 0x64, actor);
        assert_eq!(change(&mut w), 1, "the other page held nothing");
        assert_eq!(w.m.mem().read_u32(a + 0x60).unwrap(), 0);
        assert_eq!(w.m.mem().read_u32(b + 0x60).unwrap(), 0);
        assert_eq!(w.m.mem().read_u32(a + 0x64).unwrap(), actor, "nothing else is touched");
        assert_eq!(change(&mut w), 0);
    }

    #[test]
    fn a_page_built_in_the_menus_level_keeps_its_actor() {
        // The game's start: the page is built in `Entry`, then the player joins a server and
        // comes back. `Entry` never goes, so its actor holds no map.
        let Pages { mut w, page, entry, mission, .. } = pages();
        let (kept, gone) = (actor_in(&mut w, "OpenServerList0", entry), actor_in(&mut w, "OpenServerList1", mission));
        let (a, b) = (w.object("Page0", page), w.object("Page1", page));
        w.set(a + 0x60, kept);
        w.set(b + 0x60, gone);
        for _ in 0..2 {
            change(&mut w);
            assert_eq!(w.m.mem().read_u32(a + 0x60).unwrap(), kept);
            assert_eq!(w.m.mem().read_u32(b + 0x60).unwrap(), 0);
        }
    }

    #[test]
    fn a_page_actor_inside_the_menus_level_object_counts_as_the_menus_too() {
        let Pages { mut w, page, entry, .. } = pages();
        let level = actor_in(&mut w, "MyLevel", entry);
        let kept = actor_in(&mut w, "OpenServerList0", level);
        let a = w.object("Page0", page);
        w.set(a + 0x60, kept);
        assert_eq!(change(&mut w), 0);
        // An actor with no package at all, or a reference to nothing readable, is let go of.
        w.set(kept + layout::OBJ_OUTER, 0);
        assert_eq!(change(&mut w), 1);
        w.set(a + 0x60, 0xdead_0000);
        assert_eq!(change(&mut w), 1);
    }

    #[test]
    fn one_look_finds_the_interactions_without_the_consoles() {
        let Pages { mut w, page, .. } = pages();
        let class_class = w.m.mem().read_u32(w.actor_class + layout::OBJ_CLASS).unwrap();
        let object = w.base;
        let interaction = w.class("Interaction", object);
        let console = w.class("Console", interaction);
        for c in [interaction, console] {
            w.set(c + layout::OBJ_CLASS, class_class);
        }
        let (i, p) = (w.object("Hud0", interaction), w.object("Page0", page));
        w.object("Console0", console);
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, w.get_entry).unwrap();
        let f = Found::look(&mut w.m, &r);
        assert_eq!(f.interactions, [(i, interaction)]);
        assert_eq!(f.pages, [(0, p, page)]);
    }

    #[test]
    fn a_function_address_is_found_in_the_dwords_of_an_image() {
        let mut image = vec![0u8; 64];
        image[16..20].copy_from_slice(&0x1039_f3d0u32.to_le_bytes());
        image[41..45].copy_from_slice(&0x1039_f3d0u32.to_le_bytes()); // unaligned: not a slot
        assert_eq!(find_word(&image, 0x1052_e500, 0x1039_f3d0), vec![0x1052_e510]);
        assert!(find_word(&image, 0, 0xdead_beef).is_empty());
    }
}
