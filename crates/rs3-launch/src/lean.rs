//! The player's lean as the Community Edition's input hook has it, for the pad's L3/R3.
//!
//! `R6InputModes.R6InputHook` is an interaction of the local player. It takes the lean keys and keeps the side
//! (`PeekSide`: -1, 0, 1) and the setting it goes by (`LastTogglePeek`, a copy of `bTogglePeek` it renews each tick, when
//! it also ends a lean on a change). It is read right before the pad, by the names of its fields. Unknown without it.

use rs3_pad::mapper::LeanSnap;
use x86_jit::Machine;

use crate::devenv::guest_reflect::{PropKind, Reflect};

const HOOK_CLASS: &str = "R6InputHook";
/// More interactions than any mod set has.
const MOST: u32 = 64;
/// Reads of the pad before a failed lookup is tried again.
const RETRY: u32 = 60;

/// Where the hook is, and its fields.
#[derive(Debug, Clone, Copy)]
struct Hook {
    obj: u32,
    class: u32,
    side: u32,
    toggle: (u32, u32),
}

#[derive(Default)]
struct Lean {
    /// The controllers that ticked since the last look.
    ticked: Vec<u32>,
    reflect: Option<Reflect>,
    /// The size of the object table at the last look: smaller means a collection.
    objects: u32,
    /// `PlayerController.Player`: set for the player at this machine only.
    player_at: Option<u32>,
    wait: u32,
    /// The viewport's class and the offset of its `LocalInteractions`.
    list: Option<(u32, u32)>,
    /// The interactions at the last look, with no hook of the pack among them.
    without: Vec<u32>,
    hook: Option<Hook>,
}

/// A new controller hook: nothing is known.
pub(crate) fn install(m: &mut Machine) {
    m.set_ext(Lean::default());
}

/// Controller `ctrl` ticked.
pub(crate) fn on_tick(m: &mut Machine, ctrl: u32) {
    if let Some(l) = m.ext_mut::<Lean>()
        && !l.ticked.contains(&ctrl)
    {
        l.ticked.push(ctrl);
    }
}

/// The lean now, asked once a frame right before the pad is read. `None`: no controller has ticked since the last
/// time (a menu, a load), or the hook is not there or cannot be read.
pub(crate) fn now(m: &mut Machine) -> Option<LeanSnap> {
    let mut l = m.ext_mut::<Lean>().map(std::mem::take)?;
    let ticked = std::mem::take(&mut l.ticked);
    let snap = l.of_player(m, &ticked);
    m.set_ext(l);
    snap
}

impl Lean {
    fn of_player(&mut self, m: &mut Machine, ticked: &[u32]) -> Option<LeanSnap> {
        if ticked.is_empty() {
            return None;
        }
        self.wait = self.wait.saturating_sub(1);
        if self.wait > 0 {
            return None;
        }
        let r = match self.reflect.take().or_else(|| Reflect::new(m)) {
            Some(r) => r,
            None => {
                self.wait = RETRY;
                return None;
            }
        };
        let objects = r.object_count(m);
        if objects < self.objects {
            r.forget();
        }
        self.objects = objects;
        let snap = ticked.iter().find_map(|&ctrl| {
            let class = r.class_of(m, ctrl).filter(|&c| r.is_alive(m, ctrl, c))?;
            let at = match self.player_at {
                Some(at) => at,
                None => {
                    let p = r.find_property(m, class, "Player").filter(|p| p.kind == PropKind::Object);
                    let Some(p) = p else {
                        self.wait = RETRY;
                        return None;
                    };
                    *self.player_at.insert(p.offset)
                }
            };
            let player = m.mem().read_u32(ctrl.checked_add(at)?).ok().filter(|&p| p != 0)?;
            self.look(m, &r, player)
        });
        self.reflect = Some(r);
        snap
    }

    fn look(&mut self, m: &mut Machine, r: &Reflect, player: u32) -> Option<LeanSnap> {
        let class = r.class_of(m, player)?;
        let at = match self.list {
            Some((c, at)) if c == class => at,
            _ => {
                let at = r.find_array(m, class, "LocalInteractions")?;
                self.list = Some((class, at));
                at
            }
        };
        let list = r.read_words(m, player.checked_add(at)?, MOST)?;
        let known = self.hook.filter(|h| list.contains(&h.obj) && r.class_of(m, h.obj) == Some(h.class));
        let hook = match known {
            Some(h) => h,
            None => {
                self.hook = None;
                if list == self.without {
                    return None;
                }
                let Some(h) = find(m, r, &list) else {
                    self.without = list;
                    return None;
                };
                self.without.clear();
                self.hook = Some(h);
                h
            }
        };
        let side = m.mem().read_u32(hook.obj.checked_add(hook.side)?).ok()? as i32;
        let toggle = m.mem().read_u32(hook.obj.checked_add(hook.toggle.0)?).ok()? & hook.toggle.1 != 0;
        Some(LeanSnap { toggle, side: side.signum() as i8 })
    }
}

fn find(m: &mut Machine, r: &Reflect, list: &[u32]) -> Option<Hook> {
    list.iter().filter(|&&o| o != 0).find_map(|&obj| {
        let class = r.class_of(m, obj)?;
        if !r.class_is(m, class, HOOK_CLASS) {
            return None;
        }
        let side = r.find_property(m, class, "PeekSide").filter(|p| p.kind == PropKind::Int)?;
        let toggle = r.find_property(m, class, "LastTogglePeek").filter(|p| p.kind == PropKind::Bool)?;
        Some(Hook { obj, class, side: side.offset, toggle: (toggle.offset, toggle.bitmask) })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::guest_reflect::layout;
    use crate::devenv::guest_reflect::world::{self, World};

    const LIST: u32 = 0x40;
    const SIDE: u32 = 0x60;
    const MODES: u32 = 0x64;

    /// A player with two interactions: another mod's, and the pack's hook.
    struct Level {
        w: World,
        r: Reflect,
        player: u32,
        other: u32,
        hook: u32,
        list: u32,
        l: Lean,
    }

    fn level() -> Level {
        let mut w = World::new();
        let class_class = w.m.mem().read_u32(w.actor_class + layout::OBJ_CLASS).unwrap();
        let object = w.m.mem().read_u32(w.actor_class + layout::FIELD_SUPER).unwrap();
        let class = |w: &mut World, name: &str, sup: u32| {
            let c = w.class(name, sup);
            w.set(c + layout::OBJ_CLASS, class_class);
            c
        };
        // `IntProperty`, from a property of the test world that is one.
        let mut int = w.m.mem().read_u32(w.actor_class + layout::STRUCT_CHILDREN).unwrap();
        loop {
            let next = w.m.mem().read_u32(int + layout::FIELD_NEXT).unwrap();
            if next == 0 {
                break;
            }
            int = next;
        }
        let int = w.m.mem().read_u32(int + layout::OBJ_CLASS).unwrap();
        let viewport = class(&mut w, "Viewport", object);
        let interaction = class(&mut w, "Interaction", object);
        let hook_class = class(&mut w, HOOK_CLASS, interaction);
        let (bools, arrays) = (w.bool_prop, w.array_prop);
        w.prop(viewport, "LocalInteractions", arrays, LIST, 0);
        w.prop(hook_class, "PeekSide", int, SIDE, 0);
        w.prop(hook_class, "LastHoldAim", bools, MODES, 4);
        w.prop(hook_class, "LastTogglePeek", bools, MODES, 8);
        let (player, other, hook) = (w.object("Viewport0", viewport), w.object("Rose0", interaction), w.object("Hook0", hook_class));
        let list = w.give_defaults_scratch(0x20);
        w.set(list, other);
        w.set(list + 4, hook);
        w.set(player + LIST, list);
        w.set(player + LIST + 4, 2);
        w.set(player + LIST + 8, 8);
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        Level { w, r, player, other, hook, list, l: Lean::default() }
    }

    impl Level {
        fn look(&mut self) -> Option<(bool, i8)> {
            self.l.look(&mut self.w.m, &self.r, self.player).map(|s| (s.toggle, s.side))
        }
    }

    #[test]
    fn the_side_and_the_setting_are_read_as_they_are_now() {
        let mut l = level();
        assert_eq!(l.look(), Some((false, 0)));
        for (side, modes) in [(-1i32, 8u32), (1, 4), (0, 12), (1, 8)] {
            l.w.set(l.hook + SIDE, side as u32);
            l.w.set(l.hook + MODES, modes);
            assert_eq!(l.look(), Some((modes & 8 != 0, side as i8)));
        }
    }

    /// The whole way: the controller that ticked, the player at this machine, his hook.
    #[test]
    fn it_is_the_lean_of_the_player_whose_controller_ticked() {
        const PLAYER: u32 = 0x48;
        let mut l = level();
        let actor = l.w.actor_class;
        let class_class = l.w.m.mem().read_u32(actor + layout::OBJ_CLASS).unwrap();
        let pc = l.w.class("PlayerController", actor);
        l.w.set(pc + layout::OBJ_CLASS, class_class);
        let objects = l.w.obj_prop;
        l.w.prop(pc, "Player", objects, PLAYER, 0);
        let (mine, other) = (l.w.object("Pc0", pc), l.w.object("Pc1", pc));
        l.w.set(mine + PLAYER, l.player);
        l.w.set(l.hook + SIDE, 1);
        l.w.set(l.hook + MODES, 8);
        let ge = l.w.get_entry;
        let m = &mut l.w.m;
        assert_eq!(now(m), None, "no hook");
        install(m);
        let r = Reflect::probe_at(m, world::OBJECTS, ge).ok();
        m.ext_mut::<Lean>().unwrap().reflect = r;
        assert_eq!(now(m), None, "nobody ticked");
        for c in [other, mine, mine] {
            on_tick(m, c);
        }
        assert_eq!(now(m), Some(LeanSnap { toggle: true, side: 1 }));
        assert_eq!(now(m), None, "no tick since");
        on_tick(m, other);
        assert_eq!(now(m), None, "another player's");
        on_tick(m, 0xF000_0000);
        assert_eq!(now(m), None);
    }

    #[test]
    fn a_game_without_the_hook_is_unknown_and_a_hook_that_comes_later_is_found() {
        let mut l = level();
        l.w.set(l.player + LIST + 4, 1);
        assert_eq!((l.look(), l.look()), (None, None));
        let seen = l.r.name_lookups();
        assert_eq!(l.look(), None);
        assert!(l.r.name_lookups() == seen, "the same list is not searched again");
        l.w.set(l.player + LIST + 4, 2);
        assert_eq!(l.look(), Some((false, 0)));
    }

    #[test]
    fn a_hook_that_is_gone_or_another_object_now_is_not_read() {
        let mut l = level();
        l.w.set(l.hook + SIDE, 1);
        assert_eq!(l.look(), Some((false, 1)));
        l.w.set(l.list + 4, l.other);
        assert_eq!(l.look(), None, "taken out of the list");
        l.w.set(l.list + 4, l.hook);
        assert_eq!(l.look(), Some((false, 1)));
        let class = l.w.m.mem().read_u32(l.other + layout::OBJ_CLASS).unwrap();
        l.w.set(l.hook + layout::OBJ_CLASS, class);
        assert_eq!(l.look(), None, "its memory holds another interaction");
        l.w.set(l.player + LIST, 0xF000_0000);
        assert_eq!(l.look(), None, "a wild list");
    }
}
