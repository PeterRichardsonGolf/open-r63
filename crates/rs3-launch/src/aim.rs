//! Console-style aim assist: the game's own auto-aim still picks the target and sends the
//! bullets to its head, but the reticle stays centred instead of sliding onto the target.
//!
//! 1.60 `R6Engine.dll` (preferred base): `execUpdateReticule` (+0x33220) calls the native
//! `AR6PlayerController::UpdateReticule` (+0x31010, thiscall, one float, `ret 4`) at +0x33298
//! every tick. The native picks `m_targetedPawn` (+0x8b0) and its head (+0x918), and moves the
//! reticle's lock position (+0x86c/+0x870) and current position (+0x874/+0x878), floats,
//! toward the target. `AR6Reticule::UpdateReticule` in `R6Weapons.dll` draws the reticle from
//! the current position; the firing direction uses only the target and head. See
//! `docs/re/aim-assist-notes.md`.
//!
//! The hook points that call at a host function. It runs the native, remembers the lock
//! position from ticks with no target (the rest position), and on ticks with a target writes
//! the rest position back into both reticle positions.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rs3_pad::mapper::PostureSnap;
use x86_jit::{ExecError, HostRet, Machine};

const CALL_SITE: u32 = 0x33298;
const NATIVE: u32 = 0x31010;
const TARGET: u32 = 0x8b0;
const LOCK: u32 = 0x86c;
const CURRENT: u32 = 0x874;
/// `AController::Pawn`, and the pawn's `APawn` bit field dword (bIsCrouched, m_bIsProne). Both
/// confirmed in 1.60 `R6Engine.dll`, which loads the pawn, then that dword, and tests its prone
/// bit.
const PAWN: u32 = 0x3d8;
const PAWN_FLAGS: u32 = 0x3e0;
/// `EPawnType` values of `Pawn.m_ePawnType` (Actor.uc: `PAWN_NotDefined`, `Rainbow`, `Terrorist`,
/// `Hostage`) and `Pawn.eHealth` (`Healthy`, `Wounded`, `Incapacitated`, `Dead`).
const PAWN_RAINBOW: u8 = 1;
const PAWN_TERRORIST: u8 = 2;
const HEALTH_INCAPACITATED: u8 = 2;

/// Whether the game's auto-aim target is a pawn the player is fighting: a live (healthy or
/// wounded) pawn of the other side. The native picks only live pawns whose head it can see
/// (a trace from the camera); this adds the side, which it does not look at (a Rainbow
/// operative or a hostage in the circle is a target to it too).
pub fn is_hostile(own: u8, target: u8, health: u8) -> bool {
    let side = |t: u8| t == PAWN_RAINBOW || t == PAWN_TERRORIST;
    side(own) && side(target) && own != target && health < HEALTH_INCAPACITATED
}

/// The newest posture read in a controller tick: milliseconds since the first read in the high
/// bits, 0x80 for "valid", then the snapshot. A snapshot is only used while it is fresh, so
/// menus and loading (no controller tick) read as unknown.
static POSTURE: AtomicU64 = AtomicU64::new(0);
/// The newest "a hostile is under the crosshair" reading, in the same shape as [`POSTURE`]: time
/// in the high bits, 0x80 for valid, bit 0 the lock.
static HOSTILE_LOCK: AtomicU64 = AtomicU64::new(0);
const FRESH: Duration = Duration::from_millis(300);

fn epoch() -> Instant {
    static T: OnceLock<Instant> = OnceLock::new();
    *T.get_or_init(Instant::now)
}

fn publish_posture(snap: Option<PostureSnap>) {
    let ms = epoch().elapsed().as_millis() as u64;
    let v = match snap {
        Some(s) => (ms << 8) | 0x80 | u64::from(s.crouched) | u64::from(s.prone) << 1,
        None => 0,
    };
    POSTURE.store(v, Ordering::Relaxed);
}

fn publish_lock(locked: bool) {
    let ms = epoch().elapsed().as_millis() as u64;
    HOSTILE_LOCK.store((ms << 8) | 0x80 | u64::from(locked), Ordering::Relaxed);
}

/// Whether a live hostile pawn is under the crosshair as of the last controller tick, if that
/// was just now. `None` (menus, loading: no controller tick) reads as no lock.
pub fn lock_now() -> Option<bool> {
    let v = HOSTILE_LOCK.load(Ordering::Relaxed);
    if v & 0x80 == 0 {
        return None;
    }
    let age = epoch().elapsed().saturating_sub(Duration::from_millis(v >> 8));
    (age <= FRESH).then_some(v & 1 != 0)
}

/// Watches a controller's `Pawn` pointer for possession changes (an operator switch, a death).
/// The first reading is only remembered; every later reading from the same controller that
/// differs counts one change. The last pawn is kept per controller (the tick hook runs for every
/// controller: alternating between them is not a change, and does not hide a real one).
#[derive(Debug, Default)]
pub struct PawnWatch {
    last: Vec<(u32, u32)>,
    changes: u32,
    /// Changes not yet logged: (controller, old, new).
    log: Vec<(u32, u32, u32)>,
}

impl PawnWatch {
    pub const fn new() -> Self {
        Self { last: Vec::new(), changes: 0, log: Vec::new() }
    }

    pub fn note(&mut self, controller: u32, pawn: u32) {
        match self.last.iter_mut().find(|e| e.0 == controller) {
            Some(e) => {
                if e.1 != pawn {
                    self.changes = self.changes.wrapping_add(1);
                    self.log.push((controller, e.1, pawn));
                    e.1 = pawn;
                }
            }
            None => self.last.push((controller, pawn)),
        }
    }

    /// How many changes have been seen (a counter: compare with the last value read).
    pub fn changes(&self) -> u32 {
        self.changes
    }
}

static PAWN_WATCH: std::sync::Mutex<PawnWatch> = std::sync::Mutex::new(PawnWatch::new());

/// The number of possession changes seen so far in controller ticks.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
pub fn pawn_changes() -> u32 {
    PAWN_WATCH.lock().map_or(0, |w| w.changes())
}

/// Possession changes since the last call: (controller, old pawn, new pawn).
pub fn take_pawn_log() -> Vec<(u32, u32, u32)> {
    PAWN_WATCH.lock().map_or_else(|_| Vec::new(), |mut w| std::mem::take(&mut w.log))
}

/// The posture published at the last controller tick (the tick that is running), however old.
fn posture_now_unchecked() -> Option<PostureSnap> {
    let v = POSTURE.load(Ordering::Relaxed);
    (v & 0x80 != 0).then_some(PostureSnap { crouched: v & 1 != 0, prone: v & 2 != 0 })
}

/// The game's posture as of the last controller tick, if that was just now.
pub fn posture_now() -> Option<PostureSnap> {
    let v = POSTURE.load(Ordering::Relaxed);
    if v & 0x80 == 0 {
        return None;
    }
    let age = epoch().elapsed().saturating_sub(Duration::from_millis(v >> 8));
    (age <= FRESH).then_some(PostureSnap {
        crouched: v & 1 != 0,
        prone: v & 2 != 0,
    })
}

/// Reads the pawn's posture from a controller (guest address). `None`: no pawn.
fn read_posture(m: &Machine, this: u32) -> Result<Option<PostureSnap>, ExecError> {
    let pawn = m.mem().read_u32(this + PAWN)?;
    if let Ok(mut w) = PAWN_WATCH.lock() {
        w.note(this, pawn);
    }
    if pawn == 0 {
        return Ok(None);
    }
    Ok(Some(PostureSnap::from_pawn_flags(m.mem().read_u32(pawn + PAWN_FLAGS)?)))
}

/// The hook's state: the native's address and the remembered rest position.
struct Reticle {
    native: u32,
    rest: Option<(u32, u32)>,
    /// Hold the reticle centred (off: the hook only feeds the other per-tick features).
    centre: bool,
    /// Only look, for the feature log: nothing is written to the guest or told to the pad.
    watch_only: bool,
    /// Ticks run, and ticks where a target's reticle was held at the rest position.
    ticks: u64,
    held: u64,
    /// Ticks with a hostile under the crosshair, and the lock at the last tick.
    locked_ticks: u64,
    locked: bool,
    /// Where `m_ePawnType` and `m_eHealth` sit in a pawn (resolved by name the first time a
    /// target is seen), and when the lookup last failed (it is retried, not every tick).
    pawn_props: Option<(u32, u32)>,
    lookup_failed_at: u64,
}

/// Points `R6Engine.dll`'s `UpdateReticule` call (module at `base`) at the centring hook.
/// False, with nothing changed, when the bytes there aren't that call (another build).
pub fn hook_reticle(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    hook_controller(m, base, true)
}

/// The same per-tick hook with the centring optional (`centre` false: the reticle slides as
/// the game has it, and the hook only publishes the posture and runs [`crate::fov`]).
pub fn hook_controller(m: &mut Machine, base: u32, centre: bool) -> Result<bool, ExecError> {
    hook(m, base, centre, false)
}

/// The same hook for the feature log alone, in a run where nothing else needs it: it runs the
/// native and looks at the player, so the game plays as it does without the hook.
pub fn hook_watch_only(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    hook(m, base, false, true)
}

fn hook(m: &mut Machine, base: u32, centre: bool, watch_only: bool) -> Result<bool, ExecError> {
    let site = base + CALL_SITE;
    let native = base + NATIVE;
    let mut call = [0u8; 5];
    m.mem().read_bytes(site, &mut call)?;
    let rel = u32::from_le_bytes([call[1], call[2], call[3], call[4]]);
    if call[0] != 0xE8 || site.wrapping_add(5).wrapping_add(rel) != native {
        return Ok(false);
    }
    m.set_ext(Reticle {
        native,
        rest: None,
        centre,
        watch_only,
        ticks: 0,
        held: 0,
        locked_ticks: 0,
        locked: false,
        pawn_props: None,
        lookup_failed_at: 0,
    });
    let hook = m.register_host("rs3", "UpdateReticuleCentred", update_reticule);
    let rel = hook.wrapping_sub(site.wrapping_add(5));
    m.mem_mut().write_bytes(site + 1, &rel.to_le_bytes())?;
    // The call site may already be translated.
    m.forget_translations();
    Ok(true)
}

/// Stands in for `AR6PlayerController::UpdateReticule(float)` (thiscall, `ret 4`).
fn update_reticule(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.cpu().gpr[1];
    let dt = m.mem().read_u32(m.cpu().gpr[4] + 4)?;
    let r = m.ext::<Reticle>().expect("installed with the hook");
    let (native, watch_only) = (r.native, r.watch_only);
    m.call_this(native, this, &[dt])?;
    if watch_only {
        let hooks = crate::reticle_watch::Hooks { watch_only, ..Default::default() };
        if let Err(e) = crate::reticle_watch::on_tick(m, this, hooks, None) {
            eprintln!("[reticle] watch: {e:?}");
        }
        return Ok(HostRet::RetN(4));
    }
    // The hook sees every controller tick: publish the pawn's posture for the pad's B button.
    publish_posture(read_posture(m, this).unwrap_or(None));
    crate::fov::on_controller_tick(m, this)?;
    // The pad's aim-assist friction: is the game's own target a live hostile?
    let locked = hostile_lock(m, this).unwrap_or(false);
    publish_lock(locked);
    if let Some(r) = m.ext_mut::<Reticle>() {
        r.locked = locked;
        r.locked_ticks += u64::from(locked);
    }
    let (centre, ticks, held) = m.ext::<Reticle>().map_or((false, 0, 0), |r| (r.centre, r.ticks, r.held));
    // The hide-flag watch runs after the centring below too, so it sees what the game drew with.
    let hooks = crate::reticle_watch::Hooks {
        widescreen_updates: crate::reticle::stats(m).map(|s| s.updates),
        aim_centre: centre,
        aim_held: held,
        aim_ticks: ticks,
        watch_only: false,
    };
    if let Err(e) = crate::reticle_watch::on_tick(m, this, hooks, posture_now_unchecked()) {
        eprintln!("[reticle] watch: {e:?}");
    }
    if !centre {
        return Ok(HostRet::RetN(4));
    }
    let target = m.mem().read_u32(this + TARGET)?;
    let mem = m.mem();
    let lock = (mem.read_u32(this + LOCK)?, mem.read_u32(this + LOCK + 4)?);
    let r = m.ext_mut::<Reticle>().expect("installed with the hook");
    r.ticks += 1;
    if target == 0 {
        r.rest = Some(lock);
    } else if let Some((x, y)) = r.rest {
        r.held += 1;
        if r.held == 1 {
            eprintln!("[aim] a target is under the crosshair: the reticle is held centred");
        }
        let mem = m.mem_mut();
        for at in [LOCK, CURRENT] {
            mem.write_u32(this + at, x)?;
            mem.write_u32(this + at + 4, y)?;
        }
    }
    Ok(HostRet::RetN(4))
}

/// Whether the controller's `m_targetedPawn` is a live hostile pawn. The native has already run
/// this tick: it clears the field and sets it only to a live pawn whose head the camera sees.
/// An unreadable pawn is not a hostile.
fn hostile_lock(m: &mut Machine, ctrl: u32) -> Result<bool, ExecError> {
    let target = m.mem().read_u32(ctrl + TARGET)?;
    if target == 0 {
        return Ok(false);
    }
    let own = m.mem().read_u32(ctrl + PAWN)?;
    if own == 0 {
        return Ok(false);
    }
    let Some((kind_at, health_at)) = pawn_props(m, target) else {
        return Ok(false);
    };
    let kind = |m: &Machine, p: u32| m.mem().read_u8(p + kind_at);
    let (own_kind, target_kind) = (kind(m, own)?, kind(m, target)?);
    let health = m.mem().read_u8(target + health_at)?;
    Ok(is_hostile(own_kind, target_kind, health))
}

/// The offsets of `m_ePawnType` and `m_eHealth` in a pawn, found by name through the class of
/// `sample` (a pawn) and kept. A failed lookup waits 600 controller ticks before the next.
fn pawn_props(m: &mut Machine, sample: u32) -> Option<(u32, u32)> {
    use crate::devenv::guest_reflect::{PropKind, Reflect, layout};
    let r = m.ext::<Reticle>()?;
    if let Some(p) = r.pawn_props {
        return Some(p);
    }
    if r.ticks < r.lookup_failed_at + 600 && r.lookup_failed_at != 0 {
        return None;
    }
    let found = (|| {
        let reflect = Reflect::new(m)?;
        let class = m.mem().read_u32(sample + layout::OBJ_CLASS).ok().filter(|&c| c != 0)?;
        let byte = |m: &mut Machine, name: &str| {
            reflect.find_property(m, class, name).filter(|p| p.kind == PropKind::Byte).map(|p| p.offset)
        };
        Some((byte(m, "m_ePawnType")?, byte(m, "m_eHealth")?))
    })();
    let r = m.ext_mut::<Reticle>()?;
    match found {
        Some(p) => r.pawn_props = Some(p),
        None => r.lookup_failed_at = r.ticks.max(1),
    }
    found
}

/// Whether a hostile was under the crosshair at the hook's last tick (and how many ticks had
/// one), if the hook is installed and not [`hook_watch_only`]'s. Tests and telemetry; the pad reads [`lock_now`].
pub fn lock_stats(m: &Machine) -> Option<(bool, u64)> {
    m.ext::<Reticle>().filter(|r| !r.watch_only).map(|r| (r.locked, r.locked_ticks))
}

/// (ticks the hook ran, ticks it held the reticle centred on a target), if installed and not
/// [`hook_watch_only`]'s, which counts neither.
pub fn reticle_stats(m: &Machine) -> Option<(u64, u64)> {
    m.ext::<Reticle>().filter(|r| !r.watch_only).map(|r| (r.ticks, r.held))
}

#[cfg(test)]
mod hostile_tests {
    use super::is_hostile;

    #[test]
    fn only_live_pawns_of_the_other_side_are_hostile() {
        // Rainbow player: terrorists, healthy or wounded.
        assert!(is_hostile(1, 2, 0));
        assert!(is_hostile(1, 2, 1));
        assert!(!is_hostile(1, 2, 2), "incapacitated");
        assert!(!is_hostile(1, 2, 3), "dead");
        assert!(!is_hostile(1, 1, 0), "a teammate");
        assert!(!is_hostile(1, 3, 0), "a hostage");
        assert!(!is_hostile(1, 0, 0), "undefined");
        assert!(!is_hostile(0, 2, 0), "no player pawn type");
    }
}

#[cfg(test)]
mod pawn_tests {
    use super::PawnWatch;

    #[test]
    fn a_possession_change_is_counted_once_and_the_first_reading_is_not_one() {
        let mut w = PawnWatch::default();
        w.note(0xA, 0x1000);
        assert_eq!(w.changes(), 0, "the first reading is only remembered");
        for _ in 0..5 {
            w.note(0xA, 0x1000);
        }
        assert_eq!(w.changes(), 0, "a steady pawn changes nothing");
        w.note(0xA, 0x2000);
        assert_eq!(w.changes(), 1, "an operator switch");
        w.note(0xA, 0x2000);
        assert_eq!(w.changes(), 1, "no repeat while the new pawn stays");
        w.note(0xA, 0);
        w.note(0xA, 0x3000);
        assert_eq!(w.changes(), 3, "a death (no pawn) and then a new one are two changes");
    }

    #[test]
    fn alternating_controllers_are_not_possession_changes() {
        let mut w = PawnWatch::default();
        for (c, p) in [(0xA, 0x1000), (0xB, 0x2000), (0xA, 0x1000), (0xB, 0x2000)] {
            w.note(c, p);
        }
        assert_eq!(w.changes(), 0);
    }

    #[test]
    fn a_pawn_change_with_another_controller_interleaved_is_one_change() {
        let mut w = PawnWatch::default();
        for (c, p) in [(0xA, 0x1000), (0xB, 0x2000), (0xA, 0x3000)] {
            w.note(c, p);
        }
        assert_eq!(w.changes(), 1);
    }

    #[test]
    fn a_new_pawn_on_the_same_controller_is_one_change() {
        let mut w = PawnWatch::default();
        w.note(0xA, 0x1000);
        w.note(0xA, 0x2000);
        assert_eq!(w.changes(), 1);
    }
}
