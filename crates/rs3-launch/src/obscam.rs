//! The Community Edition observer's helmet camera, without the operator's own helmet in it.
//!
//! The pack's `R6CinematicObserver` mod adds a free, a helmet and a gun camera to the observer.
//! The helmet camera sits a hand's width off the observed operator's `R6 Head` bone, looking
//! along the operator's view. The mod makes the controller the view target (the native first-
//! person view makes the operator the view target, and the engine then leaves that operator's
//! own gear out of the picture), so the helmet's visor and shell are drawn, close enough to fill
//! the screen (play report 2026-11-28).
//!
//! The mod's own `CameraMode` (1 is the helmet camera) and `Selected` (the observed
//! `R6Rainbow`) are read from the guest each frame. While the helmet camera is up, the head
//! gear of `Selected` (`m_Helmet`, `m_GasMask`, `m_NightVision`: the `R6Rainbow` attachments on
//! the `R6 Head` bone) gets `Actor.bHidden`; in any other camera, or on another operator, what
//! this module hid is shown again. A hide is made only on an attachment that was showing, so
//! gear the game hides itself (night vision off) is never switched on by the restore.
//!
//! The mod's package is third-party: only its property names are used here. Without the mod
//! nothing is found and nothing is touched.

use x86_jit::Machine;

use crate::devenv::guest_reflect::{Prop, PropKind, Reflect};

/// `UObject::Class`.
const OBJ_CLASS: u32 = 0x24;
/// The mod's class, and its `CameraMode` value for the helmet camera.
const MOD_CLASS: &str = "R6CinematicObserverActor";
const HELMET_CAMERA: u8 = 1;
/// `R6Rainbow`'s attachments on the head bone.
const HEAD_GEAR: [&str; 3] = ["m_Helmet", "m_GasMask", "m_NightVision"];
/// Frames between searches for the mod's actor while it is not known (a scan of the object
/// table; the mod's actor exists from the mission's start, or never).
const RESCAN_FRAMES: u64 = 120;
/// Frames between passes over the head gear while the helmet camera stays on one operator.
const REHIDE_FRAMES: u64 = 30;

/// What a frame did, for the session's `observer_cam` event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The helmet camera is up on a new operator: this many head attachments were hidden.
    Hid(usize),
    /// The camera or the operator changed: this many attachments were shown again.
    Restored(usize),
}

struct ModActor {
    obj: u32,
    class: u32,
    camera: Prop,
    selected: Prop,
}

pub struct HelmetCam {
    reflect: Reflect,
    actor: Option<ModActor>,
    scanned: Option<u64>,
    /// Attachments hidden here (the actor, its class, its `bHidden`), and the operator they
    /// belong to.
    hidden: Vec<(u32, u32, Prop)>,
    operator: u32,
    /// The frame the gear was last hidden in.
    hid_at: Option<u64>,
}

impl HelmetCam {
    /// `None` while `Core.dll`'s data is not ready (try again later).
    pub fn new(m: &mut Machine) -> Option<HelmetCam> {
        Reflect::new(m).map(HelmetCam::with_reflect)
    }

    pub fn with_reflect(reflect: Reflect) -> HelmetCam {
        HelmetCam { reflect, actor: None, scanned: None, hidden: Vec::new(), operator: 0, hid_at: None }
    }

    fn find_actor(&mut self, m: &mut Machine) -> Option<ModActor> {
        let (obj, class) = self.reflect.objects_of_class(m, MOD_CLASS).into_iter().next()?;
        let camera = self.reflect.find_property(m, class, "CameraMode").filter(|p| p.kind == PropKind::Byte)?;
        let selected = self.reflect.find_property(m, class, "Selected").filter(|p| p.kind == PropKind::Object)?;
        Some(ModActor { obj, class, camera, selected })
    }

    /// Call after each frame (`frame` counts from 0).
    pub fn after_frame(&mut self, m: &mut Machine, frame: u64) -> Option<Change> {
        if self.actor.as_ref().is_some_and(|a| !self.reflect.is_alive(m, a.obj, a.class)) {
            // The mission ended: its objects, and what was hidden on them, are gone.
            self.actor = None;
            self.hidden.clear();
            self.operator = 0;
            self.hid_at = None;
        }
        if self.actor.is_none() {
            if self.scanned.is_some_and(|at| frame < at + RESCAN_FRAMES) {
                return None;
            }
            self.scanned = Some(frame);
            self.reflect.forget();
            self.actor = self.find_actor(m);
        }
        let a = self.actor.as_ref()?;
        let camera = m.mem().read_u8(a.obj + a.camera.offset).ok()?;
        let selected = m.mem().read_u32(a.obj + a.selected.offset).ok()?;
        let want = if camera == HELMET_CAMERA { selected } else { 0 };
        let mut change = None;
        if want != self.operator {
            let n = self.restore(m);
            if n > 0 {
                change = Some(Change::Restored(n));
            }
            self.operator = want;
            self.hid_at = None;
        }
        // On a new operator, then now and again: the game shows night vision when it is
        // switched on.
        if want != 0 && self.hid_at.is_none_or(|at| frame >= at + REHIDE_FRAMES) {
            self.hid_at = Some(frame);
            let before = self.hidden.len();
            self.hide(m, want);
            if before == 0 && !self.hidden.is_empty() {
                change = Some(Change::Hid(self.hidden.len()));
            }
        }
        change
    }

    /// The head attachments of `pawn` that exist, with their `bHidden`.
    fn gear(&mut self, m: &mut Machine, pawn: u32) -> Vec<(u32, u32, Prop)> {
        let mut out = Vec::new();
        let Some(class) = m.mem().read_u32(pawn + OBJ_CLASS).ok().filter(|&c| c != 0) else { return out };
        if !self.reflect.is_alive(m, pawn, class) {
            return out;
        }
        for name in HEAD_GEAR {
            let Some(slot) = self.reflect.find_property(m, class, name).filter(|p| p.kind == PropKind::Object) else {
                continue;
            };
            let Some(item) = m.mem().read_u32(pawn + slot.offset).ok().filter(|&i| i != 0) else { continue };
            let Some(item_class) = m.mem().read_u32(item + OBJ_CLASS).ok().filter(|&c| c != 0) else { continue };
            if !self.reflect.is_alive(m, item, item_class) {
                continue;
            }
            if let Some(hidden) = self.reflect.find_property(m, item_class, "bHidden").filter(|p| p.kind == PropKind::Bool) {
                out.push((item, item_class, hidden));
            }
        }
        out
    }

    /// Hides the showing head gear of `pawn`.
    fn hide(&mut self, m: &mut Machine, pawn: u32) {
        for (item, class, p) in self.gear(m, pawn) {
            let Ok(flags) = m.mem().read_u32(item + p.offset) else { continue };
            if flags & p.bitmask == 0 && m.mem_mut().write_u32(item + p.offset, flags | p.bitmask).is_ok() {
                self.hidden.push((item, class, p));
            }
        }
    }

    /// Shows again what [`HelmetCam::hide`] hid (and is still there and still hidden).
    fn restore(&mut self, m: &mut Machine) -> usize {
        let mut shown = 0;
        for (item, class, p) in std::mem::take(&mut self.hidden) {
            if !self.reflect.is_alive(m, item, class) {
                continue;
            }
            let Ok(flags) = m.mem().read_u32(item + p.offset) else { continue };
            if flags & p.bitmask != 0 && m.mem_mut().write_u32(item + p.offset, flags & !p.bitmask).is_ok() {
                shown += 1;
            }
        }
        shown
    }
}
