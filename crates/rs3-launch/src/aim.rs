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

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rs3_pad::mapper::PostureSnap;
use x86_jit::{ExecError, HostRet, Machine};

use crate::aimdevice::Device;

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
/// `AR6PlayerController::m_wAutoAim`, a byte: the auto-aim level the native goes by, 0 (off) to
/// [`MAX_LEVEL`] (it divides by 4 less the level).
const LEVEL: u32 = 0x7ef;
const MAX_LEVEL: u8 = 3;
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

/// The auto-aim levels of the settings, each for what the player looks around with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Levels {
    pub pad: u8,
    /// None: the level the player has set in the game.
    pub mouse: Option<u8>,
}

impl Levels {
    fn of(self, device: Device) -> Option<u8> {
        match device {
            Device::Pad => Some(self.pad),
            Device::Mouse => self.mouse,
        }
    }
}

/// The level the native has to see instead of `field`, the one the game has there now; none:
/// leave it. `option` is the player's own in the game's options. In a network game the level is
/// 0 for everybody and stays so. A 0 that is not the player's own is a mod that wants no
/// auto-aim, or the first moment of a mission.
pub fn level_for(wanted: Option<u8>, field: u8, option: i32, standalone: bool) -> Option<u8> {
    let wanted = wanted?.min(MAX_LEVEL);
    (standalone && (field != 0 || option == 0) && wanted != field).then_some(wanted)
}

/// Where the game keeps what the level rests on, found by name.
#[derive(Debug, Clone, Copy)]
struct LevelAt {
    /// In the controller: the level (map) and the player's options.
    map: u32,
    options: u32,
    /// `LevelInfo.NetMode` and `R6GameOptions.AutoTargetSlider`.
    net_mode: u32,
    slider: u32,
}

/// And the speed of the game's mouse slider: the controller's `PlayerInput` and its
/// `MouseSensitivity`.
#[derive(Debug, Clone, Copy)]
struct SpeedAt {
    input: u32,
    speed: u32,
}

/// A lookup by name that can fail while the game is not ready: again after
/// [`LOOKUP_TICKS`], and one log line when it does not come at all.
#[derive(Debug)]
struct Lookup<T> {
    at: Option<T>,
    next: u64,
    tries: u32,
}

impl<T> Default for Lookup<T> {
    fn default() -> Self {
        Self { at: None, next: 0, tries: 0 }
    }
}

const LOOKUP_TICKS: u64 = 600;

impl<T: Copy> Lookup<T> {
    fn get(&mut self, tick: u64, what: &str, find: impl FnOnce() -> Option<T>) -> Option<T> {
        if self.at.is_none() && tick >= self.next {
            self.at = find();
            self.next = tick + LOOKUP_TICKS;
            self.tries += 1;
            if self.at.is_none() && self.tries == 2 {
                eprintln!("[aim] {what} was not found: it stays as the game has it");
            }
        }
        self.at
    }
}

/// The levels, the device, and what came of them.
#[derive(Debug, Default)]
struct AimLevel {
    levels: Levels,
    device: Device,
    level_at: Lookup<LevelAt>,
    speed_at: Lookup<SpeedAt>,
    ticks: u64,
    /// The level the native saw at the last tick, and the game's own then.
    used: Option<(u8, u8)>,
}

/// Turns the levels of the settings on: the native sees the one for the device
/// ([`set_device`]) and the game's own fields keep the player's. The game's look speed is not
/// known until its controller ticks.
pub fn set_levels(m: &mut Machine, levels: Levels) {
    GAME_SPEED.store(0, Ordering::Relaxed);
    m.set_ext(AimLevel { levels, ..Default::default() });
}

/// What the player looks around with now.
pub fn set_device(m: &mut Machine, device: Device) {
    if let Some(a) = m.ext_mut::<AimLevel>() {
        a.device = device;
    }
}

/// The device, the level the native saw at the last tick and the game's own level then.
pub fn level_stats(m: &Machine) -> Option<(Device, Option<(u8, u8)>)> {
    m.ext::<AimLevel>().map(|a| (a.device, a.used))
}

/// The speed of the game's mouse slider at the last controller tick (`f32` bits, 0: unknown).
static GAME_SPEED: AtomicU32 = AtomicU32::new(0);

/// How fast the game turns a mouse count (its slider makes it 1 to 15), as last read.
pub fn game_speed_now() -> Option<f32> {
    let v = f32::from_bits(GAME_SPEED.load(Ordering::Relaxed));
    (v.is_finite() && v > 0.0).then_some(v)
}

fn object_at(m: &Machine, at: u32) -> Option<u32> {
    m.mem().read_u32(at).ok().filter(|&o| o != 0)
}

/// Finds [`LevelAt`] through the controller's own objects.
fn find_level_at(m: &mut Machine, this: u32) -> Option<LevelAt> {
    use crate::devenv::guest_reflect::{PropKind, Reflect, layout};
    let r = Reflect::new(m)?;
    let class = |m: &Machine, o: u32| object_at(m, o + layout::OBJ_CLASS);
    let prop = |m: &mut Machine, o: u32, name: &str, kind: PropKind| {
        let c = class(m, o)?;
        r.find_property(m, c, name).filter(|p| p.kind == kind).map(|p| p.offset)
    };
    let map = prop(m, this, "Level", PropKind::Object)?;
    let options = prop(m, this, "m_GameOptions", PropKind::Object)?;
    let (level, opts) = (object_at(m, this + map)?, object_at(m, this + options)?);
    Some(LevelAt {
        map,
        options,
        net_mode: prop(m, level, "NetMode", PropKind::Byte)?,
        slider: prop(m, opts, "AutoTargetSlider", PropKind::Int)?,
    })
}

/// Finds [`SpeedAt`] the same way.
fn find_speed_at(m: &mut Machine, this: u32) -> Option<SpeedAt> {
    use crate::devenv::guest_reflect::{PropKind, Reflect, layout};
    let r = Reflect::new(m)?;
    let class = object_at(m, this + layout::OBJ_CLASS)?;
    let input = r.find_property(m, class, "PlayerInput").filter(|p| p.kind == PropKind::Object)?.offset;
    let class = object_at(m, object_at(m, this + input)? + layout::OBJ_CLASS)?;
    let speed = r.find_property(m, class, "MouseSensitivity").filter(|p| p.kind == PropKind::Float)?.offset;
    Some(SpeedAt { input, speed })
}

/// Before the native: publishes the game's look speed, and says which level the native has to
/// see: (the game's own, ours). None: as it is.
fn before_native(m: &mut Machine, this: u32) -> Option<(u8, u8)> {
    // Out of the machine while the lookups need all of it.
    let mut a = std::mem::take(m.ext_mut::<AimLevel>()?);
    let tick = a.ticks;
    a.ticks += 1;
    let speed = a
        .speed_at
        .get(tick, "the game's mouse speed", || find_speed_at(m, this))
        .and_then(|at| m.mem().read_f32(object_at(m, this + at.input)? + at.speed).ok());
    GAME_SPEED.store(speed.unwrap_or(0.0).to_bits(), Ordering::Relaxed);
    let field = m.mem().read_u8(this + LEVEL).ok();
    let ours = a.level_at.get(tick, "the game's auto-aim level", || find_level_at(m, this)).and_then(|at| {
        let net_mode = m.mem().read_u8(object_at(m, this + at.map)? + at.net_mode).ok()?;
        let option = m.mem().read_u32(object_at(m, this + at.options)? + at.slider).ok()? as i32;
        level_for(a.levels.of(a.device), field?, option, net_mode == 0)
    });
    a.used = field.map(|f| (ours.unwrap_or(f), f));
    if let Some(slot) = m.ext_mut::<AimLevel>() {
        *slot = a;
    }
    Some((field?, ours?))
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
    crate::lean::install(m);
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
    // The game's own level is back before anything else runs, also when the native fails: F2 and
    // the Options page work on the field and would store ours as the player's.
    let level = if watch_only { None } else { before_native(m, this) };
    if let Some((_, ours)) = level {
        m.mem_mut().write_u8(this + LEVEL, ours)?;
    }
    let called = m.call_this(native, this, &[dt]);
    if let Some((own, _)) = level {
        m.mem_mut().write_u8(this + LEVEL, own)?;
    }
    called?;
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
    crate::lean::on_tick(m, this);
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
mod level_tests {
    use super::*;
    use guest_mem::{GuestMemory, Prot};

    #[test]
    fn the_level_is_the_devices_in_single_player_only() {
        let levels = Levels { pad: 2, mouse: None };
        assert_eq!(levels.of(Device::Pad), Some(2));
        assert_eq!(levels.of(Device::Mouse), None, "the player's own");
        assert_eq!(Levels { pad: 2, mouse: Some(0) }.of(Device::Mouse), Some(0));

        assert_eq!(level_for(Some(2), 1, 1, true), Some(2));
        assert_eq!(level_for(Some(0), 1, 1, true), Some(0), "off with the pad, on with the mouse");
        assert_eq!(level_for(Some(1), 0, 0, true), Some(1), "off with the mouse, on with the pad");
        assert_eq!(level_for(Some(2), 2, 2, true), None, "the same: nothing to do");
        assert_eq!(level_for(None, 1, 1, true), None);
        assert_eq!(level_for(Some(2), 0, 0, false), None, "a network game");
        assert_eq!(level_for(Some(2), 0, 1, true), None, "a mod wants none");
        assert_eq!(level_for(Some(9), 1, 1, true), Some(3));
    }

    const BASE: u32 = 0x1000_0000;
    const DATA: u32 = 0x2000_0000;
    const SEEN: u32 = DATA;
    const CTRL: u32 = DATA + 0x100;
    const MAP: u32 = DATA + 0x1000;
    const OPTIONS: u32 = DATA + 0x1100;
    const INPUT: u32 = DATA + 0x1200;
    /// Fields of the controller that the hook itself does not use.
    const AT: LevelAt = LevelAt { map: 0x10, options: 0x14, net_mode: 4, slider: 8 };
    const SPEED: SpeedAt = SpeedAt { input: 0x18, speed: 0xc };

    /// A machine with the call site and a native that writes down the level it sees, and then
    /// returns or, with `fails`, runs into an illegal instruction.
    fn machine(fails: bool) -> (Machine, u32) {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(BASE, 0x4_0000, Prot::RWX).unwrap();
        mem.map(DATA, 0x2000, Prot::RW).unwrap();
        // mov al, [ecx+LEVEL]; mov [SEEN], al; ret 4 (or ud2)
        let mut native = vec![0x8A, 0x81];
        native.extend(LEVEL.to_le_bytes());
        native.push(0xA2);
        native.extend(SEEN.to_le_bytes());
        native.extend(if fails { [0x0F, 0x0B, 0x90] } else { [0xC2, 0x04, 0x00] });
        mem.write_bytes(BASE + NATIVE, &native).unwrap();
        // mov ecx, CTRL; push 0; call the native; ret
        let start = BASE + CALL_SITE - 10;
        let mut c = vec![0xB9];
        c.extend(CTRL.to_le_bytes());
        c.extend([0x68, 0, 0, 0, 0, 0xE8]);
        c.extend(NATIVE.wrapping_sub(CALL_SITE + 5).to_le_bytes());
        c.push(0xC3);
        mem.write_bytes(start, &c).unwrap();
        for (at, v) in [
            (CTRL + AT.map, MAP),
            (CTRL + AT.options, OPTIONS),
            (CTRL + SPEED.input, INPUT),
            (INPUT + SPEED.speed, 3.0f32.to_bits()),
        ] {
            mem.write_u32(at, v).unwrap();
        }
        let mut m = Machine::new(mem).unwrap();
        assert!(hook_controller(&mut m, BASE, false).unwrap());
        set_levels(&mut m, Levels { pad: 2, mouse: None });
        let a = m.ext_mut::<AimLevel>().unwrap();
        a.level_at.at = Some(AT);
        a.speed_at.at = Some(SPEED);
        (m, start)
    }

    /// `GAME_SPEED` is the process's: the tests here take turns.
    fn turn() -> std::sync::MutexGuard<'static, ()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The player's own level, as the game has it in both places.
    fn own(m: &mut Machine, level: u8) {
        m.mem_mut().write_u8(CTRL + LEVEL, level).unwrap();
        m.mem_mut().write_u32(OPTIONS + AT.slider, level.into()).unwrap();
    }

    #[test]
    fn the_native_sees_our_level_and_the_game_keeps_its_own() {
        let _turn = turn();
        let (mut m, start) = machine(false);
        own(&mut m, 1);
        let run = |m: &mut Machine| {
            m.call(start, &[]).unwrap();
            assert_eq!(m.mem().read_u8(CTRL + LEVEL).unwrap(), 1, "the player's level is back");
            assert_eq!(m.mem().read_u32(OPTIONS + AT.slider).unwrap(), 1);
            m.mem().read_u8(SEEN).unwrap()
        };
        assert_eq!(run(&mut m), 1, "the mouse");
        set_device(&mut m, Device::Pad);
        assert_eq!(run(&mut m), 2, "the pad");
        assert_eq!(level_stats(&m), Some((Device::Pad, Some((2, 1)))));
        m.mem_mut().write_u8(MAP + AT.net_mode, 3).unwrap();
        assert_eq!(run(&mut m), 1, "a network game");
        assert_eq!(game_speed_now(), Some(3.0));
    }

    #[test]
    fn a_new_run_does_not_know_the_game_speed_of_the_last() {
        let _turn = turn();
        let (mut m, start) = machine(false);
        m.call(start, &[]).unwrap();
        assert_eq!(game_speed_now(), Some(3.0));
        let _next = machine(false);
        assert_eq!(game_speed_now(), None);
    }

    #[test]
    fn the_level_is_back_when_the_native_fails() {
        let _turn = turn();
        let (mut m, start) = machine(true);
        own(&mut m, 1);
        set_device(&mut m, Device::Pad);
        assert!(m.call(start, &[]).is_err());
        assert_eq!(m.mem().read_u8(SEEN).unwrap(), 2);
        assert_eq!(m.mem().read_u8(CTRL + LEVEL).unwrap(), 1);
    }

    #[test]
    fn nothing_changes_while_the_game_cannot_be_read() {
        let _turn = turn();
        let (mut m, start) = machine(false);
        own(&mut m, 1);
        set_device(&mut m, Device::Pad);
        // No game modules here, so the lookup by name finds nothing.
        let a = m.ext_mut::<AimLevel>().unwrap();
        a.level_at.at = None;
        m.call(start, &[]).unwrap();
        assert_eq!(m.mem().read_u8(SEEN).unwrap(), 1);
        assert_eq!(level_stats(&m), Some((Device::Pad, Some((1, 1)))));
    }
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
