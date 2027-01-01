//! Watches the hip reticle's hide flag (`Controller.m_bHideReticule`) from the player
//! controller's tick: telemetry for a crosshair that goes missing, and a guard for the one cause
//! the scripts explain.
//!
//! The flag defaults to true. The stock game clears it only in the EndState of the weapon states
//! Reloading, RaiseWeapon and BringWeaponUp, and those write to the weapon our controller at
//! that moment. A possession (the player's operator is downed and the camera moves to another AI
//! operator) sets the flag, and the pack's ModernHandling writes the class default back whenever
//! the presented weapon changes. A new operator whose gun is already up never runs a raise, so
//! nothing clears the flag until the player reloads. (The cause is script reading until a
//! `possession_reticle` / `reticle_missing` pair from a play session confirms it.)
//!
//! The guard clears the flag only when it has been true since the last possession, the player is
//! alive, not zoomed, in no menu, the view is on his own pawn, and the gun has been idle for
//! [`GUARD_SETTLE`]. A hide set later (a cheat toggle, a scope, a gadget) is never touched.
//! `RS3_RETICLE_GUARD=0` turns it off.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use x86_jit::{ExecError, Machine};

use crate::devenv::features::player::{PlayerWatch, Use};
use crate::devenv::guest_reflect::{PropKind, Reflect, layout};

/// Hidden this long with the player alive and not zoomed: `reticle_missing`.
pub const MISSING_AFTER: f64 = 0.5;
/// A stale flag with the gun idle this long is cleared. Aiming does not start the time again, but
/// the flag is only written once the player no longer aims.
pub const GUARD_SETTLE: f64 = 0.25;
/// At most one clear per this many seconds for the same operator.
pub const GUARD_SPACING: f64 = 3.0;
/// A gap between ticks this long (a load, a menu) restarts every timer.
pub const GAP_RESET: f64 = 1.0;
/// The possession snapshot is taken again this long after it.
pub const SETTLED_AFTER: f64 = 2.0;
/// A hide flag that comes up within this long of a possession is that possession's (the real
/// game sets it a few frames after the switch, not on the switch tick).
pub const POSSESSION_WINDOW: f64 = 5.0;

/// What one controller tick showed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sample {
    pub hide: bool,
    /// The player has a live operator.
    pub alive: bool,
    /// Zoomed in any way (bZooming, sniper mode, scope zoom, helmet camera).
    pub zoomed: bool,
    pub menu: bool,
    /// The view is on something other than the player's pawn, such as a mission's camera shot,
    /// which hides the reticle for its length.
    pub away: bool,
    /// The weapon is a gun in the empty state with no raise, reload, fire or change under way.
    pub idle_gun: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    /// Hidden past [`MISSING_AFTER`] with nothing explaining it.
    Missing,
    /// The flag came back after a `Missing`: after this many seconds hidden.
    Back { secs: f64 },
    /// Clear the flag (the guard).
    Clear,
}

/// The pure state machine.
#[derive(Debug)]
pub struct Watch {
    guard: bool,
    last_now: Option<f64>,
    missing_since: Option<f64>,
    reported: bool,
    /// The flag is true and came up within [`POSSESSION_WINDOW`] of a possession, and has stayed.
    stale: bool,
    /// When the last possession was.
    possession_at: Option<f64>,
    idle_since: Option<f64>,
    last_clear: f64,
}

impl Watch {
    pub fn new(guard: bool) -> Self {
        Self {
            guard,
            last_now: None,
            missing_since: None,
            reported: false,
            stale: false,
            possession_at: None,
            idle_since: None,
            last_clear: f64::NEG_INFINITY,
        }
    }

    pub fn tick(&mut self, now: f64, possession: bool, s: Sample) -> Vec<Action> {
        let mut out = Vec::new();
        if self.last_now.is_some_and(|t| now - t > GAP_RESET) {
            self.missing_since = None;
            self.idle_since = None;
        }
        self.last_now = Some(now);
        if possession {
            self.possession_at = Some(now);
            self.stale = false;
            self.missing_since = None;
            self.idle_since = None;
            self.reported = false;
            self.last_clear = f64::NEG_INFINITY;
        }
        if !s.hide {
            if let (Some(since), true) = (self.missing_since, self.reported) {
                out.push(Action::Back { secs: now - since });
            }
            self.missing_since = None;
            self.reported = false;
            self.idle_since = None;
            self.stale = false;
            return out;
        }
        // The flag is up: the possession's, if it came up soon after one (and was not up before).
        if !self.reported && self.missing_since.is_none() && !self.stale {
            self.stale = self.possession_at.is_some_and(|t| now - t <= POSSESSION_WINDOW);
        }
        let present = s.alive && !s.menu && !s.away;
        if present && self.guard && self.stale && s.idle_gun {
            self.idle_since.get_or_insert(now);
        } else {
            self.idle_since = None;
        }
        if !present || s.zoomed {
            self.missing_since = None;
            return out;
        }
        let since = *self.missing_since.get_or_insert(now);
        if !self.reported && now - since >= MISSING_AFTER {
            self.reported = true;
            out.push(Action::Missing);
        }
        if self.idle_since.is_some_and(|idle| now - idle >= GUARD_SETTLE) && now - self.last_clear >= GUARD_SPACING {
            self.last_clear = now;
            self.stale = false;
            self.idle_since = None;
            out.push(Action::Clear);
        }
        out
    }
}

/// Events for the session log, taken by the frame loop.
static EVENTS: Mutex<Vec<(&'static str, serde_json::Value)>> = Mutex::new(Vec::new());
static WATCH_PLAYER: AtomicBool = AtomicBool::new(false);
/// The found colour settings, class object in the high half and its class in the low; 0 for none.
static COLOURS: AtomicU64 = AtomicU64::new(0);
static USES: Mutex<Vec<Use>> = Mutex::new(Vec::new());
static FRAME: AtomicU64 = AtomicU64::new(0);
static LAST_POSSESSION_FRAME: AtomicU64 = AtomicU64::new(0);
static CLEARS: AtomicU64 = AtomicU64::new(0);
static MISSING: AtomicU64 = AtomicU64::new(0);

/// The frame loop tells the hook which frame it is.
pub fn set_frame(frame: u64) {
    FRAME.store(frame, Ordering::Relaxed);
}

/// Turns the player's weapon and sight sampling on (a feature list is active) or off.
pub fn watch_player(on: bool) {
    WATCH_PLAYER.store(on, Ordering::Relaxed);
}

/// Where the last scan found the reticle colour settings
/// ([`COLOURS`](crate::devenv::features::player::COLOURS)): (class object, its class).
pub fn watch_colours(at: Option<(u32, u32)>) {
    COLOURS.store(at.map_or(0, |(o, c)| u64::from(o) << 32 | u64::from(c)), Ordering::Relaxed);
}

/// The weapon and sight uses since the last call.
pub fn take_uses() -> Vec<Use> {
    USES.lock().map_or_else(|_| Vec::new(), |mut u| std::mem::take(&mut *u))
}

/// Events since the last call: (kind, fields). The caller adds nothing; `frame` is in them.
pub fn take_events() -> Vec<(&'static str, serde_json::Value)> {
    EVENTS.lock().map_or_else(|_| Vec::new(), |mut e| std::mem::take(&mut *e))
}

/// (`reticle_missing` episodes, guard clears) so far, for `live.json`.
pub fn counters() -> (u64, u64) {
    (MISSING.load(Ordering::Relaxed), CLEARS.load(Ordering::Relaxed))
}

fn push(kind: &'static str, mut v: serde_json::Value) {
    v["frame"] = FRAME.load(Ordering::Relaxed).into();
    if let Ok(mut e) = EVENTS.lock() {
        e.push((kind, v));
    }
}

/// What the other hooks were doing this tick, for the event.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hooks {
    /// Calls of the widescreen reticle's offset rewrite so far (`None`: not installed). The count
    /// not moving while the flag is false means the reticle script did not draw.
    pub widescreen_updates: Option<u64>,
    /// The aim hook's centring is on, and the ticks it held the reticle at its rest position.
    pub aim_centre: bool,
    pub aim_held: u64,
    pub aim_ticks: u64,
    /// The hook is there for the feature log alone: only the player's weapon and sight are read,
    /// with no guard (it writes the flag), no events and no scan of the object table.
    pub watch_only: bool,
}

/// A property resolved on a class.
#[derive(Debug, Clone, Copy)]
struct P {
    off: u32,
    mask: u32,
}

#[derive(Debug, Default, Clone)]
struct CtrlProps {
    hide: Option<P>,
    zooming: Option<P>,
    sniper: Option<P>,
    scope_zoom: Option<P>,
    helmet: Option<P>,
    menu: Option<P>,
    pawn: Option<P>,
    view_target: Option<P>,
}

/// The body snapshot is taken at a possession and this many more times, this far apart.
pub const BODY_SAMPLES: u32 = 12;
pub const BODY_EVERY: f64 = 0.5;
/// The vision flags are read this often.
pub const VISION_EVERY: f64 = 0.1;
/// The body looks after a possession walk the object table for the pawns and cameras near it this often, and
/// use the objects found then in between: a pass takes milliseconds.
const NEAR_EVERY: f64 = 3.0;

/// The object table's pawns, observer cameras and death cameras (0, 1, 2), with their classes.
type Near = Vec<(usize, u32, u32)>;
const NEAR: [&str; 3] = ["R6Pawn", "R6CinematicObserverActor", "R6FinalKillCamActor"];

/// The properties the vision look reads, found once for a class: a class has hundreds of fields, and a
/// look by name reads their names one by one. A class object reused for another class has another name or
/// super.
#[derive(Default)]
struct Fields(HashMap<(u32, u32, u32, &'static str), Option<crate::devenv::guest_reflect::Prop>>);

impl Fields {
    fn prop(&mut self, r: &Reflect, m: &mut Machine, obj: u32, name: &'static str, kind: PropKind) -> Option<crate::devenv::guest_reflect::Prop> {
        let class = r.class_of(m, obj)?;
        let word = |m: &Machine, at: u32| m.mem().read_u32(class.wrapping_add(at)).ok();
        let key = (class, word(m, layout::OBJ_NAME)?, word(m, layout::FIELD_SUPER).unwrap_or(0), name);
        if let Some(p) = self.0.get(&key) {
            return *p;
        }
        let p = find(r, m, class, name, kind);
        self.0.insert(key, p);
        p
    }

    fn flag(&mut self, r: &Reflect, m: &mut Machine, obj: u32, name: &'static str) -> Option<bool> {
        let p = self.prop(r, m, obj, name, PropKind::Bool)?;
        Some(m.mem().read_u32(obj.wrapping_add(p.offset)).ok()? & p.bitmask != 0)
    }

    fn object(&mut self, r: &Reflect, m: &mut Machine, obj: u32, name: &'static str) -> Option<u32> {
        let p = self.prop(r, m, obj, name, PropKind::Object)?;
        r.read_ref(m, obj, &p)
    }
}

#[derive(Debug, Default, Clone)]
struct PawnProps {
    weapon: Option<P>,
    health: Option<P>,
    changing: Option<P>,
    reloading: Option<P>,
    pawn_reloading: Option<P>,
    firing: Option<P>,
    transition: Option<P>,
}

struct Watcher {
    reflect: Option<Reflect>,
    ctrl: HashMap<u32, CtrlProps>,
    pawn: HashMap<u32, PawnProps>,
    watch: Watch,
    t0: Instant,
    /// Possession: the pawn last seen, the snapshot due after it settles.
    last_pawn: u32,
    settled_due: Option<f64>,
    missing_updates: Option<u64>,
    /// Times (watcher clock) the body snapshot is due again after a possession.
    body_due: Vec<f64>,
    /// The next vision-state sample (watcher clock) and the last one logged.
    vision_next: f64,
    vision_last: Option<serde_json::Value>,
    /// The player's weapon and sight, for the feature log.
    player: PlayerWatch,
    vision_fields: Fields,
    /// The objects the body looks compare with, and when the table was walked for them.
    near: Option<(f64, Near)>,
}

fn resolve(r: &Reflect, m: &mut Machine, class: u32, name: &str, kind: PropKind) -> Option<P> {
    r.find_property(m, class, name).filter(|p| p.kind == kind).map(|p| P { off: p.offset, mask: p.bitmask.max(1) })
}

fn flag(m: &Machine, obj: u32, p: Option<P>) -> Option<bool> {
    let p = p?;
    Some(m.mem().read_u32(obj.checked_add(p.off)?).ok()? & p.mask != 0)
}

fn reference(m: &Machine, obj: u32, p: Option<P>) -> Option<u32> {
    let p = p?;
    m.mem().read_u32(obj.checked_add(p.off)?).ok().filter(|&v| v != 0)
}

/// Whether `class` (a `UClass` address) is or derives from a class called `name`.
fn derives(r: &Reflect, m: &mut Machine, mut class: u32, name: &str) -> bool {
    for _ in 0..40 {
        if class == 0 {
            return false;
        }
        if r.object_name(m, class).as_deref() == Some(name) {
            return true;
        }
        class = m.mem().read_u32(class + layout::FIELD_SUPER).unwrap_or(0);
    }
    false
}

/// States a gun is idle in: the empty state (`None`, or the class name for a bare frame).
fn idle_state(state: &str, class: &str) -> bool {
    state == "None" || state == class
}

/// The weapon's description for events: (class, state).
fn weapon_text(r: &Reflect, m: &mut Machine, weapon: u32) -> (String, String) {
    let class = r.class_name(m, weapon).unwrap_or_default();
    let state = r.state_name(m, weapon).unwrap_or_default();
    (class, state)
}

/// The per-tick hook, called from the player controller's `UpdateReticule` hook with the
/// controller (`this`) after the native ran. Cheap while the flag is false.
pub fn on_tick(m: &mut Machine, this: u32, hooks: Hooks, posture: Option<rs3_pad::mapper::PostureSnap>) -> Result<(), ExecError> {
    if m.ext::<Watcher>().is_none() {
        let guard = std::env::var("RS3_RETICLE_GUARD").map(|v| v != "0").unwrap_or(true);
        m.set_ext(Watcher {
            reflect: None,
            ctrl: HashMap::new(),
            pawn: HashMap::new(),
            watch: Watch::new(guard),
            t0: Instant::now(),
            last_pawn: 0,
            settled_due: None,
            missing_updates: None,
            body_due: Vec::new(),
            vision_next: 0.0,
            vision_last: None,
            player: PlayerWatch::default(),
            vision_fields: Fields::default(),
            near: None,
        });
    }
    if m.ext::<Watcher>().is_some_and(|w| w.reflect.is_none()) {
        let r = Reflect::new(m);
        m.ext_mut::<Watcher>().expect("set above").reflect = r;
    }
    let Some(r) = m.ext_mut::<Watcher>().and_then(|w| w.reflect.take()) else {
        return Ok(());
    };
    let res = tick_with(m, this, hooks, posture, &r);
    if let Some(w) = m.ext_mut::<Watcher>() {
        w.reflect = Some(r);
    }
    res
}

/// The player's weapon and sight for the feature log: what `pawn` (0 for none) holds this tick.
fn sample_player(m: &mut Machine, r: &Reflect, pawn: u32, now: f64) {
    let w = m.ext_mut::<Watcher>().expect("set by on_tick");
    // The gap that restarts the timers, also when this tick has no pawn.
    if w.watch.last_now.is_some_and(|t| now - t > GAP_RESET) {
        w.player.forget();
    }
    if pawn == 0 {
        w.player.forget();
        return;
    }
    let mut player = std::mem::take(&mut w.player);
    let at = COLOURS.load(Ordering::Relaxed);
    let colours = (at != 0).then_some(((at >> 32) as u32, at as u32));
    let used = player.step(m, r, pawn, colours);
    m.ext_mut::<Watcher>().expect("set by on_tick").player = player;
    if !used.is_empty()
        && let Ok(mut u) = USES.lock()
    {
        u.extend(used);
    }
}

fn tick_with(
    m: &mut Machine,
    this: u32,
    hooks: Hooks,
    posture: Option<rs3_pad::mapper::PostureSnap>,
    r: &Reflect,
) -> Result<(), ExecError> {
    let class = m.mem().read_u32(this + layout::OBJ_CLASS)?;
    let cached = m.ext::<Watcher>().and_then(|w| w.ctrl.get(&class).cloned());
    let c = match cached {
        Some(c) => c,
        None => {
            let c = CtrlProps {
                hide: resolve(r, m, class, "m_bHideReticule", PropKind::Bool),
                zooming: resolve(r, m, class, "bZooming", PropKind::Bool),
                sniper: resolve(r, m, class, "m_bSniperMode", PropKind::Bool),
                scope_zoom: resolve(r, m, class, "m_bScopeZoom", PropKind::Bool),
                helmet: resolve(r, m, class, "m_bHelmetCameraOn", PropKind::Bool),
                menu: resolve(r, m, class, "m_bAMenuIsDisplayed", PropKind::Bool),
                pawn: resolve(r, m, class, "Pawn", PropKind::Object),
                view_target: resolve(r, m, class, "ViewTarget", PropKind::Object),
            };
            if let Some(w) = m.ext_mut::<Watcher>() {
                w.ctrl.insert(class, c.clone());
            }
            c
        }
    };
    let (Some(hide_p), Some(_)) = (c.hide, c.pawn) else {
        return Ok(());
    };
    let now = m.ext::<Watcher>().map_or(0.0, |w| w.t0.elapsed().as_secs_f64());
    let pawn = reference(m, this, c.pawn).unwrap_or(0);
    if hooks.watch_only {
        if WATCH_PLAYER.load(Ordering::Relaxed) {
            sample_player(m, r, pawn, now);
        }
        // For the gap check; the timers' own tick sets it otherwise.
        m.ext_mut::<Watcher>().expect("set above").watch.last_now = Some(now);
        return Ok(());
    }
    let (last_pawn, settled_due) = m.ext::<Watcher>().map_or((0, None), |w| (w.last_pawn, w.settled_due));
    // The last pawn is kept across a gap with none (a death), so the next one is a possession.
    let possession = pawn != 0 && last_pawn != 0 && pawn != last_pawn;
    let hide = flag(m, this, c.hide).unwrap_or(false);
    let due = settled_due.is_some_and(|t| now >= t);
    let body_now = {
        let w = m.ext_mut::<Watcher>().expect("set above");
        if possession {
            w.body_due = (0..=BODY_SAMPLES).map(|k| now + f64::from(k) * BODY_EVERY).collect();
        }
        let n = w.body_due.iter().take_while(|&&t| t <= now).count();
        w.body_due.drain(..n);
        n > 0 && pawn != 0
    };
    if body_now {
        let known = m.ext_mut::<Watcher>().and_then(|w| w.near.take()).filter(|(at, _)| !possession && now - at < NEAR_EVERY);
        let (at, near) = known.unwrap_or_else(|| (now, r.objects_of_classes(m, &NEAR)));
        let v = body_snapshot(m, r, this, pawn, &near);
        m.ext_mut::<Watcher>().expect("set above").near = Some((at, near));
        push("possession_body", v);
    }
    // Night, scope and heat vision: logged when any of the flags the scripts gate them on changes.
    let vision_now = {
        let w = m.ext_mut::<Watcher>().expect("set above");
        let due = now >= w.vision_next && pawn != 0;
        if due {
            w.vision_next = now + VISION_EVERY;
        }
        due
    };
    if vision_now {
        let mut fields = m.ext_mut::<Watcher>().map(|w| std::mem::take(&mut w.vision_fields)).unwrap_or_default();
        let v = vision_snapshot(m, r, &mut fields, this, pawn);
        m.ext_mut::<Watcher>().expect("set above").vision_fields = fields;
        let changed = m.ext::<Watcher>().is_some_and(|w| w.vision_last.as_ref() != Some(&v));
        if changed {
            m.ext_mut::<Watcher>().expect("set above").vision_last = Some(v.clone());
            push("vision_state", v);
        }
    }
    if WATCH_PLAYER.load(Ordering::Relaxed) {
        sample_player(m, r, pawn, now);
    }
    let heavy = hide || possession || due;
    // Without a reason to look closer, only the flag matters.
    let mut sample = Sample { hide, ..Sample::default() };
    let mut weapon_info = (String::new(), String::new());
    let mut pawn_flags = (false, false, false, false);
    if heavy {
        let zoomed = [c.zooming, c.sniper, c.scope_zoom, c.helmet].into_iter().any(|p| flag(m, this, p) == Some(true));
        sample.zoomed = zoomed;
        sample.menu = flag(m, this, c.menu) == Some(true);
        sample.away = reference(m, this, c.view_target).is_some_and(|v| v != pawn);
        if pawn != 0 {
            let pclass = m.mem().read_u32(pawn + layout::OBJ_CLASS)?;
            let cached = m.ext::<Watcher>().and_then(|w| w.pawn.get(&pclass).cloned());
            let pp = match cached {
                Some(p) => p,
                None => {
                    let p = PawnProps {
                        weapon: resolve(r, m, pclass, "EngineWeapon", PropKind::Object),
                        health: r.find_property(m, pclass, "m_eHealth").filter(|p| p.kind == PropKind::Byte).map(|p| P { off: p.offset, mask: 0xff }),
                        changing: resolve(r, m, pclass, "m_bChangingWeapon", PropKind::Bool),
                        reloading: resolve(r, m, pclass, "m_bReloadingWeapon", PropKind::Bool),
                        pawn_reloading: resolve(r, m, pclass, "m_bPawnIsReloading", PropKind::Bool),
                        firing: resolve(r, m, pclass, "m_bIsFiringState", PropKind::Bool),
                        transition: resolve(r, m, pclass, "m_bWeaponTransition", PropKind::Bool),
                    };
                    if let Some(w) = m.ext_mut::<Watcher>() {
                        w.pawn.insert(pclass, p.clone());
                    }
                    p
                }
            };
            let health = pp.health.and_then(|p| m.mem().read_u8(pawn + p.off).ok());
            sample.alive = health.is_some_and(|h| h < 2);
            let busy = [pp.changing, pp.reloading, pp.pawn_reloading, pp.firing, pp.transition]
                .into_iter()
                .any(|p| flag(m, pawn, p) == Some(true));
            pawn_flags = (
                flag(m, pawn, pp.changing) == Some(true),
                flag(m, pawn, pp.reloading) == Some(true),
                flag(m, pawn, pp.firing) == Some(true),
                flag(m, pawn, pp.transition) == Some(true),
            );
            if let Some(weapon) = reference(m, pawn, pp.weapon) {
                weapon_info = weapon_text(r, m, weapon);
                let wclass = m.mem().read_u32(weapon + layout::OBJ_CLASS)?;
                let gun = derives(r, m, wclass, "R6Weapons") && !derives(r, m, wclass, "R6GrenadeWeapon");
                sample.idle_gun = gun && !busy && idle_state(&weapon_info.1, &weapon_info.0);
            }
        }
    }
    let actions = {
        let w = m.ext_mut::<Watcher>().expect("set above");
        if pawn != 0 {
            w.last_pawn = pawn;
        }
        w.watch.tick(now, possession, sample)
    };
    let posture_name = posture.map(|p| if p.prone { "prone" } else if p.crouched { "crouched" } else { "standing" });
    let hooks_json = serde_json::json!({
        "widescreen_reticle": hooks.widescreen_updates.is_some(),
        "widescreen_updates": hooks.widescreen_updates,
        "aim_centre": hooks.aim_centre,
        "aim_held_ticks": hooks.aim_held,
        "aim_ticks": hooks.aim_ticks,
    });
    let snapshot = |why: &str| {
        serde_json::json!({
            "why": why, "hide": sample.hide, "alive": sample.alive, "zoomed": sample.zoomed,
            "menu": sample.menu, "weapon": weapon_info.0, "weapon_state": weapon_info.1,
            "posture": posture_name, "changing": pawn_flags.0, "reloading": pawn_flags.1,
            "firing": pawn_flags.2, "transition": pawn_flags.3, "pawn": pawn,
        })
    };
    if possession {
        LAST_POSSESSION_FRAME.store(FRAME.load(Ordering::Relaxed), Ordering::Relaxed);
        push("possession_reticle", snapshot("possession"));
        if let Some(w) = m.ext_mut::<Watcher>() {
            w.settled_due = Some(now + SETTLED_AFTER);
        }
    } else if due {
        push("possession_reticle", snapshot("settled"));
        if let Some(w) = m.ext_mut::<Watcher>() {
            w.settled_due = None;
        }
    }
    for a in actions {
        match a {
            Action::Missing => {
                MISSING.fetch_add(1, Ordering::Relaxed);
                let mut v = snapshot("missing");
                v["last_possession_frame"] = LAST_POSSESSION_FRAME.load(Ordering::Relaxed).into();
                v["hooks"] = hooks_json.clone();
                if let Some(w) = m.ext_mut::<Watcher>() {
                    w.missing_updates = hooks.widescreen_updates;
                }
                push("reticle_missing", v);
            }
            Action::Back { secs } => {
                let mut v = snapshot("back");
                v["secs"] = secs.into();
                push("reticle_back", v);
            }
            Action::Clear => {
                let at = this + hide_p.off;
                let word = m.mem().read_u32(at)?;
                m.mem_mut().write_u32(at, word & !hide_p.mask)?;
                CLEARS.fetch_add(1, Ordering::Relaxed);
                let mut v = snapshot("guard");
                v["last_possession_frame"] = LAST_POSSESSION_FRAME.load(Ordering::Relaxed).into();
                push("reticle_guard", v);
                eprintln!("[reticle] cleared a hide flag left from the last possession ({})", weapon_info.0);
            }
        }
    }
    Ok(())
}

/// `EPhysics`.
fn physics_name(p: u8) -> &'static str {
    match p {
        0 => "None",
        1 => "Walking",
        2 => "Falling",
        3 => "Swimming",
        4 => "Flying",
        5 => "Rotating",
        6 => "Projectile",
        7 => "Interpolating",
        8 => "MovingBrush",
        9 => "Spider",
        10 => "Trailer",
        11 => "Ladder",
        _ => "?",
    }
}

fn find(r: &Reflect, m: &mut Machine, class: u32, name: &str, kind: PropKind) -> Option<crate::devenv::guest_reflect::Prop> {
    r.find_property(m, class, name).filter(|p| p.kind == kind)
}

fn vec3(r: &Reflect, m: &mut Machine, obj: u32, class: u32, name: &str) -> Option<[f32; 3]> {
    let at = r.find_struct(m, class, name)?;
    r.read_vec3(m, obj, at)
}

fn bool_of(r: &Reflect, m: &mut Machine, obj: u32, class: u32, name: &str) -> Option<bool> {
    let p = find(r, m, class, name, PropKind::Bool)?;
    Some(m.mem().read_u32(obj + p.offset).ok()? & p.bitmask != 0)
}

fn object_of(r: &Reflect, m: &mut Machine, obj: u32, class: u32, name: &str) -> Option<u32> {
    let p = find(r, m, class, name, PropKind::Object)?;
    r.read_ref(m, obj, &p)
}

/// Where the possessed body is and what it stands on, and the camera the player sees it with:
/// everything a body "walking in the air" or a camera left above it would show. Read-only.
fn body_snapshot(m: &mut Machine, r: &Reflect, ctrl: u32, pawn: u32, near: &Near) -> serde_json::Value {
    let ctrl_class = m.mem().read_u32(ctrl + layout::OBJ_CLASS).unwrap_or(0);
    let pawn_class = m.mem().read_u32(pawn + layout::OBJ_CLASS).unwrap_or(0);
    let name = |m: &mut Machine, o: Option<u32>| o.map(|o| r.object_name(m, o).unwrap_or_else(|| format!("{o:#x}")));
    let pawn_loc = vec3(r, m, pawn, pawn_class, "Location");
    let ctrl_loc = vec3(r, m, ctrl, ctrl_class, "Location");
    let physics = find(r, m, pawn_class, "Physics", PropKind::Byte).and_then(|p| m.mem().read_u8(pawn + p.offset).ok());
    let eye = find(r, m, pawn_class, "EyeHeight", PropKind::Float).and_then(|p| r.read_f32(m, pawn, &p));
    let base_eye = find(r, m, pawn_class, "BaseEyeHeight", PropKind::Float).and_then(|p| r.read_f32(m, pawn, &p));
    let velocity = vec3(r, m, pawn, pawn_class, "Velocity");
    let base = object_of(r, m, pawn, pawn_class, "Base");
    let base_class = base.and_then(|b| m.mem().read_u32(b + layout::OBJ_CLASS).ok()).filter(|&c| c != 0);
    let base_is_pawn = base_class.is_some_and(|c| derives(r, m, c, "Pawn"));
    let view_target = object_of(r, m, ctrl, ctrl_class, "ViewTarget");
    let health = find(r, m, pawn_class, "m_eHealth", PropKind::Byte).and_then(|p| m.mem().read_u8(pawn + p.offset).ok());
    // Other pawns near this body, in plan: the nearest one below it is what it could stand on.
    let mut below = None::<(f32, f32, u32)>;
    if let Some(pl) = pawn_loc {
        for &(_, o, c) in near.iter().filter(|n| n.0 == 0) {
            if o == pawn || !r.is_alive(m, o, c) {
                continue;
            }
            let Some(l) = vec3(r, m, o, c, "Location") else { continue };
            let dxy = ((l[0] - pl[0]).powi(2) + (l[1] - pl[1]).powi(2)).sqrt();
            let dz = pl[2] - l[2];
            if dxy < 120.0 && dz > 0.0 && below.is_none_or(|b| dz < b.1) {
                below = Some((dxy, dz, o));
            }
        }
    }
    let below = below.map(|(dxy, dz, o)| {
        serde_json::json!({"pawn": r.object_name(m, o), "dxy": dxy, "dz": dz,
            "health": find(r, m, m.mem().read_u32(o + layout::OBJ_CLASS).unwrap_or(0), "m_eHealth", PropKind::Byte)
                .and_then(|p| m.mem().read_u8(o + p.offset).ok())})
    });
    // The pack's observer and death camera, when they exist.
    let first = |m: &mut Machine, k: usize| near.iter().find(|n| n.0 == k && r.is_alive(m, n.1, n.2)).map(|n| (n.1, n.2));
    let observer = first(m, 1).and_then(|(o, c)| {
        find(r, m, c, "CameraMode", PropKind::Byte).and_then(|p| m.mem().read_u8(o + p.offset).ok())
    });
    let killcam = first(m, 2).and_then(|(o, c)| bool_of(r, m, o, c, "bCameraActive"));
    let dz_ctrl = ctrl_loc.zip(pawn_loc).map(|(c, p)| c[2] - p[2]);
    let (ctrl_state, pawn_state) = (r.state_name(m, ctrl), r.state_name(m, pawn));
    serde_json::json!({
        "pawn": r.object_name(m, pawn), "pawn_class": r.class_name(m, pawn), "health": health,
        "pawn_loc": pawn_loc, "pawn_velocity": velocity,
        "physics": physics, "physics_name": physics.map(physics_name),
        "base": name(m, base), "base_class": base_class.and_then(|c| r.object_name(m, c)), "base_is_pawn": base_is_pawn,
        "eye_height": eye, "base_eye_height": base_eye,
        "ladder": bool_of(r, m, pawn, pawn_class, "m_bIsClimbingLadder"),
        "pawn_state": pawn_state, "pawn_below": below,
        "ctrl_loc": ctrl_loc, "ctrl_above_pawn": dz_ctrl, "ctrl_state": ctrl_state,
        "behind_view": bool_of(r, m, ctrl, ctrl_class, "bBehindView"),
        "attach_to_eyes": bool_of(r, m, ctrl, ctrl_class, "m_bAttachCameraToEyes"),
        "free_camera": bool_of(r, m, ctrl, ctrl_class, "bFreeCamera"),
        "camera_locked": bool_of(r, m, ctrl, ctrl_class, "bCameraPositionLocked"),
        "view_target": name(m, view_target), "view_target_is_pawn": view_target == Some(pawn),
        "observer_camera_mode": observer, "final_kill_cam_active": killcam,
    })
}

/// The flags night, scope and heat vision are gated on, for the player's pawn and the gun's
/// optics gadget (the CE Reap-IR turns heat vision on only when the gadget's `Player`, `OurPawn`
/// and the pawn's `EngineWeapon` match the controller's, the zoom is in position and no reload,
/// weapon change or point aim is running; `Pawn.ToggleHeatVision` acts only with scope vision on
/// and `Level.m_bHeartBeatOn` off; night vision is refused while heat vision is on).
fn vision_snapshot(m: &mut Machine, r: &Reflect, f: &mut Fields, ctrl: u32, pawn: u32) -> serde_json::Value {
    let weapon = f.object(r, m, pawn, "EngineWeapon");
    let gadget = weapon.and_then(|w| f.object(r, m, w, "m_SelectedWeaponGadget"));
    let mut g = serde_json::Value::Null;
    if let Some(go) = gadget {
        let owner = f.object(r, m, go, "OurPawn");
        let player = f.object(r, m, go, "Player");
        g = serde_json::json!({
            "class": r.class_name(m, go),
            "player_is_controller": player == Some(ctrl),
            "our_pawn_is_pawn": owner == Some(pawn),
            "in_zoom": f.flag(r, m, go, "bInZoom"),
            "in_pos": f.flag(r, m, go, "bInPos"),
            "point_aim": f.flag(r, m, go, "bHandlingPointAim"),
            "thermal_active": f.flag(r, m, go, "ThermalViewActive"),
        });
    }
    // The pawn's own level: the menus' `LevelInfo` stays loaded too.
    let heartbeat = f.object(r, m, pawn, "Level").and_then(|l| f.flag(r, m, l, "m_bHeartBeatOn"));
    serde_json::json!({
        "pawn": r.object_name(m, pawn),
        "has_weapon": weapon.is_some(),
        "gadget": g,
        "heat": f.flag(r, m, pawn, "m_bActivateHeatVision"),
        "scope_vision": f.flag(r, m, pawn, "m_bActivateScopeVision"),
        "night": f.flag(r, m, pawn, "m_bActivateNightVision"),
        "reloading": f.flag(r, m, pawn, "m_bReloadingWeapon"),
        "changing": f.flag(r, m, pawn, "m_bChangingWeapon"),
        "ctrl_heat": f.flag(r, m, ctrl, "m_bHeatVisionActive"),
        "sniper_mode": f.flag(r, m, ctrl, "m_bSniperMode"),
        "helmet_cam": f.flag(r, m, ctrl, "m_bHelmetCameraOn"),
        "heartbeat": heartbeat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(hide: bool) -> Sample {
        Sample { hide, alive: true, idle_gun: true, ..Sample::default() }
    }

    fn run(w: &mut Watch, from: f64, to: f64, step: f64, poss_first: bool, smp: Sample) -> Vec<(f64, Action)> {
        let mut out = Vec::new();
        let mut t = from;
        let mut first = poss_first;
        while t <= to + 1e-9 {
            for a in w.tick(t, std::mem::take(&mut first), smp) {
                out.push((t, a));
            }
            t += step;
        }
        out
    }

    #[test]
    fn missing_after_half_a_second_once_then_back() {
        let mut w = Watch::new(false);
        let a = run(&mut w, 0.0, 2.0, 0.1, false, s(true));
        let missing: Vec<_> = a.iter().filter(|(_, x)| *x == Action::Missing).collect();
        assert_eq!(missing.len(), 1, "one event per episode: {a:?}");
        assert!(missing[0].0 >= 0.5 && missing[0].0 < 0.7);
        let back = w.tick(2.1, false, s(false));
        assert!(matches!(back[..], [Action::Back { secs }] if (secs - 2.1).abs() < 1e-6), "{back:?}");
        assert!(w.tick(2.2, false, s(false)).is_empty());
    }

    #[test]
    fn a_short_hide_or_an_explained_one_is_not_missing() {
        let mut w = Watch::new(false);
        assert!(run(&mut w, 0.0, 0.4, 0.1, false, s(true)).is_empty());
        w.tick(0.5, false, s(false));
        for smp in [
            Sample { zoomed: true, ..s(true) },
            Sample { menu: true, ..s(true) },
            Sample { alive: false, ..s(true) },
            Sample { away: true, ..s(true) },
        ] {
            let mut w = Watch::new(false);
            assert!(run(&mut w, 0.0, 5.0, 0.1, false, smp).is_empty(), "{smp:?}");
        }
    }

    #[test]
    fn zooming_restarts_the_half_second() {
        let mut w = Watch::new(false);
        run(&mut w, 0.0, 0.4, 0.1, false, s(true));
        run(&mut w, 0.5, 3.0, 0.1, false, Sample { zoomed: true, ..s(true) });
        let a = run(&mut w, 3.1, 3.5, 0.1, false, s(true));
        assert!(a.is_empty(), "the clock restarted at 3.1: {a:?}");
    }

    #[test]
    fn a_stale_flag_after_a_possession_is_cleared_once_the_gun_is_idle() {
        let mut w = Watch::new(true);
        let a = run(&mut w, 0.0, 3.0, 0.1, true, s(true));
        let clears: Vec<_> = a.iter().filter(|(_, x)| *x == Action::Clear).collect();
        assert_eq!(clears.len(), 1, "{a:?}");
        assert!(clears[0].0 >= GUARD_SETTLE && clears[0].0 < GUARD_SETTLE + 0.2, "after the settle time: {}", clears[0].0);
    }

    #[test]
    fn aiming_after_a_possession_does_not_keep_the_reticle_away() {
        let aims = Sample { zoomed: true, ..s(true) };
        let cleared = |a: &[(f64, Action)]| a.iter().find(|(_, x)| *x == Action::Clear).map(|c| c.0);
        // He aims from the first moment on: nothing is written while he does, and the reticle is
        // there as soon as he stops.
        let mut w = Watch::new(true);
        assert_eq!(cleared(&run(&mut w, 0.0, 2.0, 0.1, true, aims)), None, "aiming owns the flag");
        let a = run(&mut w, 2.1, 4.0, 0.1, false, s(true));
        assert!(cleared(&a).is_some_and(|t| t < 2.2), "{a:?}");
        // Another operator on aiming: the old one's time does not count.
        let mut w = Watch::new(true);
        run(&mut w, 0.0, 2.0, 0.1, true, aims);
        let a = run(&mut w, 2.1, 4.0, 0.1, true, s(true));
        assert!(cleared(&a).is_some_and(|t| t >= 2.1 + GUARD_SETTLE), "{a:?}");
    }

    #[test]
    fn a_second_operator_soon_after_the_first_gets_his_reticle_too() {
        let mut w = Watch::new(true);
        run(&mut w, 0.0, 0.6, 0.1, true, s(true));
        let a = run(&mut w, 0.7, 2.0, 0.1, true, s(true));
        let clear = a.iter().find(|(_, x)| *x == Action::Clear).map(|c| c.0);
        assert!(clear.is_some_and(|t| t < 0.7 + GUARD_SETTLE + 0.2), "{a:?}");
    }

    #[test]
    fn the_guard_waits_for_an_idle_gun_and_leaves_a_later_hide_alone() {
        // A raise under way: not idle, nothing cleared however long it takes.
        let mut w = Watch::new(true);
        let busy = Sample { idle_gun: false, ..s(true) };
        assert!(!run(&mut w, 0.0, 5.0, 0.1, true, busy).iter().any(|(_, a)| *a == Action::Clear));
        // The gun settles: cleared soon after.
        let a = run(&mut w, 5.1, 6.5, 0.1, false, s(true));
        assert!(a.iter().any(|(_, x)| *x == Action::Clear), "{a:?}");
        // The flag came back false, then a cheat toggles it true: not stale, no guard.
        w.tick(7.0, false, s(false));
        let a = run(&mut w, 7.1, 20.0, 0.1, false, s(true));
        assert!(!a.iter().any(|(_, x)| *x == Action::Clear), "a hide set later is the game's: {a:?}");
    }

    #[test]
    fn a_flag_that_comes_up_just_after_the_possession_tick_is_the_possessions() {
        // The real game: the flag is down on the switch tick and up a few frames later, with the
        // gun in its empty state, and nothing clears it.
        let mut w = Watch::new(true);
        w.tick(0.0, true, s(false));
        let a = run(&mut w, 0.1, 4.0, 0.1, false, s(true));
        let clears: Vec<_> = a.iter().filter(|(_, x)| *x == Action::Clear).collect();
        assert_eq!(clears.len(), 1, "{a:?}");
        assert!(clears[0].0 < MISSING_AFTER, "back before it counts as missing: {a:?}");
    }

    #[test]
    fn a_flag_that_comes_up_long_after_a_possession_is_not_stale() {
        let mut w = Watch::new(true);
        w.tick(0.0, true, s(false));
        for t in 1..=60 {
            w.tick(f64::from(t) * 0.1, false, s(false));
        }
        let a = run(&mut w, 6.1, 20.0, 0.1, false, s(true));
        assert!(!a.iter().any(|(_, x)| *x == Action::Clear), "{a:?}");
    }

    #[test]
    fn the_guard_off_only_reports() {
        let mut w = Watch::new(false);
        let a = run(&mut w, 0.0, 10.0, 0.1, true, s(true));
        assert!(a.iter().any(|(_, x)| *x == Action::Missing));
        assert!(!a.iter().any(|(_, x)| *x == Action::Clear));
    }

    #[test]
    fn a_long_gap_restarts_the_timers() {
        let mut w = Watch::new(true);
        w.tick(0.0, true, s(true));
        w.tick(0.2, false, s(true));
        // A load: the next tick is far off. Idle time does not count across it.
        assert!(w.tick(30.0, false, s(true)).is_empty());
        let a = w.tick(30.2, false, s(true));
        assert!(a.is_empty(), "{a:?}");
    }

    #[test]
    fn idle_states_are_the_empty_one() {
        assert!(idle_state("None", "R6Weapons"));
        assert!(idle_state("mpNormalMP5A4", "mpNormalMP5A4"));
        for s in ["RaiseWeapon", "BringWeaponUp", "Reloading", "NormalFire", "ZoomIn", "ZoomOut", "PutWeaponDown"] {
            assert!(!idle_state(s, "mpNormalMP5A4"), "{s}");
        }
    }
}

#[cfg(test)]
mod guest_tests {
    use super::*;
    use crate::devenv::guest_reflect::world::{self, World};

    /// The event queue is process-wide: tests that read it run one at a time.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct Scene {
        w: World,
        ctrl: u32,
        pawn: u32,
        weapon: u32,
        wstate: u32,
        r: Reflect,
    }

    /// A controller, its pawn and the pawn's gun laid out as the scripts do, the flag set.
    fn scene() -> Scene {
        let mut w = World::new();
        let (b, by, o) = (w.bool_prop, w.byte_prop, w.obj_prop);
        let cc = w.class("R6ModernHandlingController", 0);
        for (name, off, mask) in [
            ("m_bHideReticule", 0x40, 1),
            ("bZooming", 0x44, 1),
            ("m_bSniperMode", 0x44, 2),
            ("m_bScopeZoom", 0x44, 4),
            ("m_bHelmetCameraOn", 0x44, 8),
            ("m_bAMenuIsDisplayed", 0x44, 16),
        ] {
            w.prop(cc, name, b, off, mask);
        }
        w.prop(cc, "Pawn", o, 0x48, 0);
        let pc = w.class("R6Rainbow", 0);
        w.prop(pc, "EngineWeapon", o, 0x40, 0);
        w.prop(pc, "m_eHealth", by, 0x44, 0);
        for (name, mask) in [
            ("m_bChangingWeapon", 1),
            ("m_bReloadingWeapon", 2),
            ("m_bPawnIsReloading", 4),
            ("m_bIsFiringState", 8),
            ("m_bWeaponTransition", 16),
        ] {
            w.prop(pc, name, b, 0x48, mask);
        }
        let base = w.class("R6Weapons", 0);
        let gun = w.class("mpNormalMP5A4", base);
        let ctrl = w.object("Ctrl0", cc);
        let pawn = w.object("Pawn0", pc);
        let weapon = w.object("mpNormalMP5A4_0", gun);
        let wstate = w.object("None", gun);
        let frame = w.object("Frame", gun);
        w.set(weapon + 0x0c, frame);
        w.set(frame + 0x04, wstate);
        w.set(ctrl + 0x48, pawn);
        w.set(pawn + 0x40, weapon);
        let ge = w.get_entry;
        let r = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        w.set(ctrl + 0x40, 1);
        Scene { w, ctrl, pawn, weapon, wstate, r }
    }

    /// The scene with two levels loaded, the menus' first in the table: (the menus' level, the pawn's).
    fn with_levels(sc: &mut Scene) -> (u32, u32) {
        let class = sc.w.class("LevelInfo", 0);
        let (b, o) = (sc.w.bool_prop, sc.w.obj_prop);
        sc.w.prop(class, "m_bHeartBeatOn", b, 0x40, 1);
        let pawn_class = sc.w.m.mem().read_u32(sc.pawn + layout::OBJ_CLASS).unwrap();
        sc.w.prop(pawn_class, "Level", o, 0x4c, 0);
        let (menus, mission) = (sc.w.object("LevelInfo0", class), sc.w.object("LevelInfo1", class));
        sc.w.set(sc.pawn + 0x4c, mission);
        (menus, mission)
    }

    #[test]
    fn the_vision_look_reads_the_pawns_own_level_and_walks_no_table() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        let (_, mission) = with_levels(&mut sc);
        let _ = take_events();
        sc.w.set(mission + 0x40, 1);
        tick(&mut sc, 0.0);
        let looked_up = sc.r.name_lookups();
        tick(&mut sc, 0.2);
        let again = sc.r.name_lookups() - looked_up;
        sc.w.set(mission + 0x40, 0);
        tick(&mut sc, 0.4);
        let seen: Vec<_> = take_events().into_iter().filter(|(k, _)| *k == "vision_state").map(|(_, v)| v["heartbeat"].clone()).collect();
        assert_eq!(seen, [true, false], "the heartbeat of the level the pawn is in");
        assert_eq!(sc.r.scans.get(), 0, "no pass over the object table");
        assert!(again < 10, "the fields are found once, not at every look: {again} names read again");
    }

    #[test]
    fn the_body_looks_after_a_change_of_man_share_their_passes_over_the_table() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        let _ = with_levels(&mut sc);
        let _ = take_events();
        tick(&mut sc, 0.0);
        let pc = sc.w.m.mem().read_u32(sc.pawn + layout::OBJ_CLASS).unwrap();
        let next = sc.w.object("Pawn1", pc);
        sc.w.set(sc.ctrl + 0x48, next);
        for i in 0..80 {
            tick(&mut sc, 1.0 + f64::from(i) * 0.1);
        }
        let looks = take_events().into_iter().filter(|(k, _)| *k == "possession_body").count();
        assert_eq!(looks, BODY_SAMPLES as usize + 1);
        assert!(sc.r.scans.get() <= 3, "{} passes for {looks} looks", sc.r.scans.get());
    }

    fn tick(sc: &mut Scene, t: f64) {
        tick_as(sc, t, Hooks::default());
    }

    fn tick_as(sc: &mut Scene, t: f64, hooks: Hooks) {
        let (m, r) = (&mut sc.w.m, &sc.r);
        if m.ext::<Watcher>().is_none() {
            m.set_ext(Watcher {
                reflect: None,
                ctrl: HashMap::new(),
                pawn: HashMap::new(),
                watch: Watch::new(true),
                t0: Instant::now(),
                last_pawn: 0,
                settled_due: None,
                missing_updates: None,
                body_due: Vec::new(),
                vision_next: 0.0,
                vision_last: None,
                player: PlayerWatch::default(),
                vision_fields: Fields::default(),
                near: None,
            });
        }
        // Time is driven by the test: shift the watcher's origin.
        m.ext_mut::<Watcher>().unwrap().t0 = Instant::now() - std::time::Duration::from_secs_f64(t);
        tick_with(m, sc.ctrl, hooks, None, r).unwrap();
    }

    fn hide(sc: &Scene) -> u32 {
        sc.w.m.mem().read_u32(sc.ctrl + 0x40).unwrap() & 1
    }

    #[test]
    fn the_guard_clears_a_flag_left_from_a_possession_and_logs_what_it_saw() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        let _ = take_events();
        sc.w.set(sc.pawn + 0x44, 0);
        tick(&mut sc, 0.0);
        // A possession: another pawn, the flag still true, the gun in its empty state.
        let (pawn2, weapon2) = (sc.pawn, sc.weapon);
        let _ = (pawn2, weapon2);
        let pc = sc.w.m.mem().read_u32(sc.pawn + 0x24).unwrap();
        let p2 = sc.w.object("Pawn1", pc);
        sc.w.set(p2 + 0x40, sc.weapon);
        sc.w.set(sc.ctrl + 0x48, p2);
        for i in 0..40 {
            tick(&mut sc, 0.1 + f64::from(i) * 0.1);
        }
        let ev = take_events();
        let kinds: Vec<_> = ev.iter().map(|(k, _)| *k).collect();
        assert!(kinds.contains(&"possession_reticle"), "{kinds:?}");
        assert!(!kinds.contains(&"reticle_missing"), "back before it counts as missing: {kinds:?}");
        assert!(kinds.contains(&"reticle_guard"), "{kinds:?}");
        assert_eq!(hide(&sc), 0, "the flag is cleared");
        let poss = ev.iter().find(|(k, _)| *k == "possession_reticle").unwrap();
        assert_eq!(poss.1["hide"], true);
        assert_eq!(poss.1["weapon_state"], "None");
        assert_eq!(poss.1["weapon"], "mpNormalMP5A4");
        let _ = sc.wstate;
    }

    #[test]
    fn a_camera_shot_is_not_a_missing_reticle() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        let o = sc.w.obj_prop;
        let cc = sc.w.m.mem().read_u32(sc.ctrl + 0x24).unwrap();
        sc.w.prop(cc, "ViewTarget", o, 0x4c, 0);
        let cam = sc.w.object("CECamera0", cc);
        let missing = |ev: Vec<(&'static str, serde_json::Value)>| ev.iter().filter(|(k, _)| *k == "reticle_missing").count();
        let _ = take_events();
        // Three seconds of a shot, the flag up.
        sc.w.set(sc.ctrl + 0x4c, cam);
        for i in 0..30 {
            tick(&mut sc, f64::from(i) * 0.1);
        }
        assert_eq!(missing(take_events()), 0, "the shot hid it");
        // Back on the pawn, and still hidden.
        sc.w.set(sc.ctrl + 0x4c, sc.pawn);
        for i in 30..40 {
            tick(&mut sc, f64::from(i) * 0.1);
        }
        assert_eq!(missing(take_events()), 1, "hidden with the view on the pawn");
    }

    #[test]
    fn a_change_of_a_vision_flag_is_logged_once() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        let _ = take_events();
        for i in 0..5 {
            tick(&mut sc, f64::from(i) * 0.2);
        }
        let first: Vec<_> = take_events().into_iter().filter(|(k, _)| *k == "vision_state").collect();
        assert_eq!(first.len(), 1, "the first sight, then no repeat: {first:?}");
        assert_eq!(first[0].1["pawn"], "Pawn0");
        assert_eq!(first[0].1["sniper_mode"], false);
        // The player aims: sniper mode comes up.
        sc.w.set(sc.ctrl + 0x44, 2);
        for i in 5..10 {
            tick(&mut sc, f64::from(i) * 0.2);
        }
        let next: Vec<_> = take_events().into_iter().filter(|(k, _)| *k == "vision_state").collect();
        assert_eq!(next.len(), 1, "{next:?}");
        assert_eq!(next[0].1["sniper_mode"], true);
    }

    /// The scene with a round count on its gun, 30 in it.
    fn armed_scene() -> (Scene, u32) {
        let mut sc = scene();
        let by = sc.w.byte_prop;
        let gun = sc.w.m.mem().read_u32(sc.weapon + 0x24).unwrap();
        sc.w.prop(gun, "m_iNbBulletsInWeapon", by, 0x60, 0);
        sc.w.set(sc.weapon + 0x60, 30);
        (sc, gun)
    }

    #[test]
    fn the_feature_watch_sees_only_the_players_shots() {
        use crate::devenv::features::player::Use;
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut sc, gun) = armed_scene();
        // A teammate with a gun of the same class.
        let pc = sc.w.m.mem().read_u32(sc.pawn + 0x24).unwrap();
        let mate = sc.w.object("Pawn1", pc);
        let mate_gun = sc.w.object("mpNormalMP5A4_1", gun);
        sc.w.set(mate + 0x40, mate_gun);
        sc.w.set(mate_gun + 0x60, 30);
        let shot = || vec![Use::Fired("mpNormalMP5A4".into())];
        let _ = take_uses();
        tick(&mut sc, 0.0);
        sc.w.set(sc.weapon + 0x60, 29);
        tick(&mut sc, 0.02);
        assert_eq!(take_uses(), Vec::new(), "off until a feature list asks");
        watch_player(true);
        tick(&mut sc, 0.04);
        sc.w.set(mate_gun + 0x60, 20);
        tick(&mut sc, 0.06);
        assert_eq!(take_uses(), Vec::new(), "a teammate fires");
        sc.w.set(sc.weapon + 0x60, 28);
        tick(&mut sc, 0.08);
        assert_eq!(take_uses(), shot());
        sc.w.set(sc.ctrl + 0x48, mate);
        tick(&mut sc, 0.10);
        assert_eq!(take_uses(), Vec::new(), "a switch to an operator with fewer rounds");
        sc.w.set(mate_gun + 0x60, 19);
        tick(&mut sc, 0.12);
        watch_player(false);
        assert_eq!(take_uses(), shot(), "now the player's operator");
    }

    #[test]
    fn watch_only_sees_the_shot_and_tells_nothing_else() {
        use crate::devenv::features::player::Use;
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut sc, gun) = armed_scene();
        let shot = || vec![Use::Fired("mpNormalMP5A4".into())];
        let look = |sc: &mut Scene, t| tick_as(sc, t, Hooks { watch_only: true, ..Hooks::default() });
        let _ = (take_uses(), take_events());
        watch_player(true);
        look(&mut sc, 0.0);
        sc.w.set(sc.weapon + 0x60, 29);
        look(&mut sc, 0.5);
        let fired = take_uses();
        // The same after a load: fewer rounds are not a shot.
        sc.w.set(sc.weapon + 0x60, 28);
        look(&mut sc, 5.0);
        let after_gap = take_uses();
        // A possession, then the hide flag up for longer than the guard and the report wait.
        let pc = sc.w.m.mem().read_u32(sc.pawn + 0x24).unwrap();
        let mate = sc.w.object("Pawn1", pc);
        let mate_gun = sc.w.object("mpNormalMP5A4_1", gun);
        sc.w.set(mate + 0x40, mate_gun);
        sc.w.set(sc.ctrl + 0x48, mate);
        for i in 0..40 {
            look(&mut sc, 5.1 + f64::from(i) * 0.1);
        }
        watch_player(false);
        assert_eq!((fired, after_gap, take_uses()), (shot(), Vec::new(), Vec::new()));
        assert_eq!(take_events(), Vec::new());
        assert_eq!(hide(&sc), 1, "the flag is left alone");
    }

    #[test]
    fn a_colour_change_is_seen_once_the_settings_are_found() {
        use crate::devenv::features::player::Use;
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut sc, gun) = armed_scene();
        let (o, int) = (sc.w.obj_prop, sc.w.class("IntProperty", 0));
        sc.w.prop(gun, "m_SelectedWeaponGadget", o, 0x64, 0);
        let sight_class = sc.w.class("Opticsrmr", 0);
        sc.w.prop(sight_class, "RuntimeColorSerial", int, 0x48, 0);
        let sight = sc.w.object("Sight0", sight_class);
        sc.w.set(sc.weapon + 0x64, sight);
        let meta = sc.w.m.mem().read_u32(sc.w.base + layout::OBJ_CLASS).unwrap();
        let settings = sc.w.class("ReticleSettings", 0);
        sc.w.set(settings + layout::OBJ_CLASS, meta);
        sc.w.prop(settings, "Preset", int, 0x40, 0);
        sc.w.prop(settings, "EXPSChoice", int, 0x70, 0);
        let data = sc.w.give_defaults(settings, 0x74);
        let _ = take_uses();
        watch_player(true);
        watch_colours(None);
        tick(&mut sc, 0.0);
        watch_colours(Some((settings, meta)));
        tick(&mut sc, 0.02);
        let found = take_uses();
        // From the gear menu, then with the key.
        sc.w.set(data + 0x40 + 4 * 3, 8);
        tick(&mut sc, 0.04);
        let menu = take_uses();
        sc.w.set(sight + 0x48, 1);
        tick(&mut sc, 0.06);
        sc.w.set(data + 0x40 + 4 * 3, 9);
        tick(&mut sc, 0.08);
        watch_player(false);
        watch_colours(None);
        let class = || "Opticsrmr".to_string();
        assert_eq!((found, menu), (Vec::new(), Vec::new()));
        assert_eq!(take_uses(), [Use::ColourTap(class()), Use::ColourChanged(class())]);
    }

    #[test]
    fn fewer_rounds_after_a_gap_in_the_ticks_are_not_a_shot() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut sc, _) = armed_scene();
        let _ = take_uses();
        watch_player(true);
        tick(&mut sc, 0.0);
        // A level load: no ticks, then the same addresses.
        sc.w.set(sc.weapon + 0x60, 29);
        tick(&mut sc, 5.0);
        let after_gap = take_uses();
        // The same with no pawn yet on the first tick after the gap.
        sc.w.set(sc.ctrl + 0x48, 0);
        tick(&mut sc, 10.0);
        sc.w.set(sc.ctrl + 0x48, sc.pawn);
        sc.w.set(sc.weapon + 0x60, 28);
        tick(&mut sc, 10.02);
        watch_player(false);
        assert_eq!((after_gap, take_uses()), (Vec::new(), Vec::new()));
    }

    #[test]
    fn fewer_rounds_after_a_tick_with_no_gun_are_not_a_shot() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mut sc, _) = armed_scene();
        let _ = take_uses();
        watch_player(true);
        tick(&mut sc, 0.0);
        // No pawn, then a pawn with no weapon, then a weapon that is gone; no gap in the ticks.
        let (ctrl, pawn, weapon) = (sc.ctrl, sc.pawn, sc.weapon);
        let ways = [
            (ctrl + 0x48, 0, pawn),
            (pawn + 0x40, 0, weapon),
            (weapon + layout::OBJ_FLAGS, layout::RF_DESTROYED, 0),
        ];
        let mut uses = Vec::new();
        for (i, (at, without, with)) in (0u32..).zip(ways) {
            let now = 0.1 * f64::from(i);
            sc.w.set(at, without);
            tick(&mut sc, now + 0.02);
            sc.w.set(at, with);
            sc.w.set(weapon + 0x60, 29 - i);
            tick(&mut sc, now + 0.04);
            uses.push(take_uses());
        }
        watch_player(false);
        assert_eq!(uses, [Vec::new(), Vec::new(), Vec::new()]);
    }

    #[test]
    fn a_zoomed_player_keeps_the_flag() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut sc = scene();
        sc.w.set(sc.ctrl + 0x44, 2);
        let pc = sc.w.m.mem().read_u32(sc.pawn + 0x24).unwrap();
        let p2 = sc.w.object("Pawn1", pc);
        sc.w.set(p2 + 0x40, sc.weapon);
        tick(&mut sc, 0.0);
        sc.w.set(sc.ctrl + 0x48, p2);
        for i in 0..60 {
            tick(&mut sc, 0.1 + f64::from(i) * 0.1);
        }
        assert_eq!(hide(&sc), 1, "ADS owns the flag");
    }
}
