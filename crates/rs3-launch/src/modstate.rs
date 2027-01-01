//! The game's mod state, and the return to the main menu after the launcher's mod switch.
//!
//! The launcher starts a profile's mod through OpenRVS's `ForceStartMod` (see `seed_start_mod`).
//! OpenRVS applies it from the Options > Custom Game page as the menus are built: it selects the
//! mod and calls `ActivateMOD`, which is the player's "Activate" button. The game's own switch
//! (`R6Console.CleanAndChangeMod`, then `LeaveR6Game(LG_InitMod)`; the next `PostRender` runs
//! `ChangeCurrentWidget(previous)`, `ChangeCurrentWidget(OptionsWidgetID)` and
//! `InitAllModObjects`) ends on the Options page: right for a player who pressed the button
//! there, wrong for a game that is only starting. The original game does the same, so this is
//! not an engine difference.
//!
//! When that switch has finished, [`MenuReturn`] queues what the console itself would run to
//! leave the game for the main menu: `m_eNextStep = LG_MainMenu` and `bReturnToMenu = true`.
//! The next `PostRender` then runs `ChangeCurrentWidget(MainMenuWidgetID)`. It only touches the
//! first switch to the profile's mod, in the first frames of a run.

use x86_jit::Machine;

use crate::devenv::guest_reflect::{NotReady, Reflect};

/// `R6Console` after `UObject` (0x2c): `UInteraction` (0x2c..0x38), `UConsole` (to 0x11c),
/// `UWindowConsole` (to 0x584), from the 1.60 headers (checked in a run: `Root` is at 0x254).
/// `UInteraction::ViewportOwner` is at 0x30, and `UPlayer::Console` (at 0x38 of the viewport)
/// points back, which is how the console object is recognised.
const VIEWPORT: u32 = 0x30;
const PLAYER_CONSOLE: u32 = 0x38;
/// `m_eNextStep` (a byte) and the dword of bit fields with `bReturnToMenu` (bit 3).
const NEXT_STEP: u32 = 0x584;
const FLAGS: u32 = 0x590;
const RETURN_TO_MENU: u32 = 1 << 3;
const LG_MAIN_MENU: u8 = 0;
const LG_INIT_MOD: u8 = 9;
/// The frames in which the launcher's switch can happen: the menus are built in the first ones.
pub(crate) const WINDOW: u64 = 600;

/// The mod manager's state, read from the guest: the current mod's keyword and the keywords of
/// every registered mod, in order. `None` before `Engine.dll` is up or when the layout is not
/// what the 1.60 headers say.
pub fn mod_state(m: &Machine) -> Option<(String, Vec<String>)> {
    let base = m.module_handle(Some("engine.dll"))?;
    let slot = m.get_proc_address(base, "?GModMgr@@3PAVUR6ModMgr@@A")?;
    let mgr = m.mem().read_u32(slot).ok().filter(|&p| p != 0)?;
    // UR6ModMgr after UObject (0x2c): bShowLog, m_pUPackageMgr, m_pCurrentMod (0x34), m_pRVS,
    // m_aMods (0x3c: data, count, max). UR6Mod's `m_szKeyWord` (an FString) is at 0x94.
    let keyword = |obj: u32| -> Option<String> {
        let data = m.mem().read_u32(obj + 0x94).ok().filter(|&p| p != 0)?;
        win_api::read_wstr(m, data).ok()
    };
    let current = keyword(m.mem().read_u32(mgr + 0x34).ok().filter(|&p| p != 0)?)?;
    let data = m.mem().read_u32(mgr + 0x3c).ok()?;
    let count = m.mem().read_u32(mgr + 0x40).ok()?.min(256);
    let all = (0..count).filter_map(|i| keyword(m.mem().read_u32(data + 4 * i).ok()?)).collect();
    Some((current, all))
}

/// What the console's state asks for after a frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    /// The mod switch has finished and left the game on Options: queue the main menu.
    ReturnToMenu,
}

/// The switch has finished when the game is in the profile's mod, the console's next step is
/// still `LG_InitMod` and its return flag is down (the `PostRender` that ran `InitMod` cleared
/// it).
pub fn decide(in_target_mod: bool, next_step: u8, flags: u32) -> Step {
    if in_target_mod && next_step == LG_INIT_MOD && flags & RETURN_TO_MENU == 0 {
        Step::ReturnToMenu
    } else {
        Step::Wait
    }
}

/// Returns the game to the main menu once, after the launcher's mod switch.
pub struct MenuReturn {
    keyword: String,
    console: Option<u32>,
    done: bool,
    /// The frame the return was queued in.
    returned_at: Option<u64>,
}

impl MenuReturn {
    /// For a run that starts in `keyword` (not vanilla).
    pub fn new(keyword: &str) -> Self {
        Self { keyword: keyword.to_string(), console: None, done: false, returned_at: None }
    }

    /// The frame the return to the main menu was queued in, once it was.
    pub fn returned_at(&self) -> Option<u64> {
        self.returned_at
    }

    /// Call after each frame; `frame` counts from 0.
    pub fn after_frame(&mut self, m: &mut Machine, frame: u64) {
        if self.done {
            return;
        }
        if frame > WINDOW {
            self.done = true;
            return;
        }
        let Some(console) = self.console.or_else(|| find_console(m)) else {
            return;
        };
        self.console = Some(console);
        let (Ok(step), Ok(flags)) =
            (m.mem().read_u8(console + NEXT_STEP), m.mem().read_u32(console + FLAGS))
        else {
            return;
        };
        let in_target = mod_state(m).is_some_and(|(cur, _)| cur.eq_ignore_ascii_case(&self.keyword));
        if decide(in_target, step, flags) == Step::ReturnToMenu {
            let ok = m.mem_mut().write_u8(console + NEXT_STEP, LG_MAIN_MENU).is_ok()
                && m.mem_mut().write_u32(console + FLAGS, flags | RETURN_TO_MENU).is_ok();
            eprintln!(
                "[mod] frame {frame}: the switch to {} finished on Options; going back to the main menu{}",
                self.keyword,
                if ok { "" } else { " (write failed)" }
            );
            self.done = true;
            self.returned_at = ok.then_some(frame);
        }
    }
}

/// The console object: a live object of `Console` or a subclass (the pack's
/// `[Engine.Engine] PlayerConsole` may be a subclass of `R6Console`), accepted only when its
/// viewport points back at it (`UPlayer::Console`), which checks the field offsets.
pub(crate) fn find_console(m: &mut Machine) -> Option<u32> {
    let r = reflect(m)?;
    r.objects_of_class(m, "Console").into_iter().map(|(p, _)| p).find(|&p| {
        let viewport = m.mem().read_u32(p.wrapping_add(VIEWPORT)).unwrap_or(0);
        viewport != 0 && m.mem().read_u32(viewport.wrapping_add(PLAYER_CONSOLE)).ok() == Some(p)
    })
}

/// A layout mismatch the finders met, kept on the machine until the play loop logs it.
#[derive(Default)]
struct LayoutWarning {
    given: bool,
    pending: Option<String>,
}

/// The reflection reader for the finders, noting the first layout mismatch.
fn reflect(m: &mut Machine) -> Option<Reflect> {
    let r = Reflect::probe(m);
    noted(m, r)
}

fn noted(m: &mut Machine, r: Result<Reflect, NotReady>) -> Option<Reflect> {
    match r {
        Ok(r) => Some(r),
        Err(NotReady::Later) => None,
        Err(NotReady::Mismatch(why)) => {
            if m.ext::<LayoutWarning>().is_none() {
                m.set_ext(LayoutWarning::default());
            }
            let w = m.ext_mut::<LayoutWarning>()?;
            if !w.given {
                w.given = true;
                w.pending = Some(why);
            }
            None
        }
    }
}

/// The finders' layout mismatch, once per run (the play loop logs it as a `warn` event).
pub fn take_layout_warning(m: &mut Machine) -> Option<String> {
    m.ext_mut::<LayoutWarning>()?.pending.take()
}

/// The smart-target mod's rose-open signal. `SmartTargetInstaller` (an interaction the mod adds
/// to the local player) keeps `m_iRoseOpen`, its first script variable, up to date every frame:
/// the dword at `ROSE_OPEN` (0x38, after `UInteraction`'s flags, `ViewportOwner` and `Master`).
/// Bits: 1 go rose, 2 team rose (the game's, opened by its key or a held Action), 4 gun rose,
/// 8 gear rose, 16 player door rose; 0 when no rose is open. Two game-state bits ride along: 32 a
/// workable door is ahead, 64 the planning map is up (the pad masks the rose bits with
/// `ROSE_BITS`).
pub const ROSE_OPEN: u32 = 0x38;

/// The installer object's address, found in `UObject::GObjObjects` by class name. Scanning the
/// object array is slow: call this when the mission starts (and again if a read stops making
/// sense, e.g. after a level change) and keep the address; read it each frame with
/// [`rose_open_mask`]. `None` while the mod is not installed.
/// A found installer: its address and its class, so each read can check it is still that object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoseSignal {
    pub addr: u32,
    pub class: u32,
}

///
/// `reader` is made at the first call and stays the caller's: it knows the classes' names from the
/// look before, and a look with a new one reads all of them again.
pub fn find_rose_signal(m: &mut Machine, reader: &mut Option<Reflect>) -> Option<RoseSignal> {
    if reader.is_none() {
        *reader = reflect(m);
    }
    let r = reader.as_ref()?;
    r.forget();
    // A live one: its `ViewportOwner` is set.
    r.objects_of_class(m, "SmartTargetInstaller")
        .into_iter()
        .find(|&(p, _)| m.mem().read_u32(p.wrapping_add(VIEWPORT)).ok().is_some_and(|v| v != 0))
        .map(|(addr, class)| RoseSignal { addr, class })
}

/// The open-rose bit mask at an address from [`find_rose_signal`]; cheap enough to read every
/// frame.
pub fn rose_open_mask(m: &Machine, sig: RoseSignal) -> Option<u32> {
    let read = |off: u32| m.mem().read_u32(sig.addr + off).ok();
    checked_mask(sig.class, read(0x24), read(VIEWPORT), read(ROSE_OPEN))
}

/// `UPlayer::Actor`, the viewport's player controller (just before `Console` at 0x38; the
/// 1.60 `WinDrv.dll` keeps `bWindowsMouseAvailable` in the bit field at 0x3c after them).
const PLAYER_ACTOR: u32 = 0x34;
/// `AController::Pawn` (see `aim.rs`).
const CONTROLLER_PAWN: u32 = 0x3d8;
/// `APlayerController`'s first dword of bit fields, after `AController` (ends at 0x4ec), 12
/// bytes and 11 ints, from the 1.60 headers. `bOnlySpectator` is its bit 14: 1.60
/// `R6Engine.dll`'s `AR6PlayerController::UpdateCircumstantialAction` tests
/// `0x24000` there (`bOnlySpectator` or `bCheatFlying`) on the controller whose pawn it reads at
/// 0x3d8.
const PC_FLAGS: u32 = 0x524;
const ONLY_SPECTATOR: u32 = 1 << 14;

/// Whether the player is observing: the controller is a spectator and has no pawn. 1.60
/// `R6PlayerController`'s `CameraPlayer` state (Observer starts, the player's team down) sets
/// `bOnlySpectator` on entry and clears it on exit.
pub fn observing_from(pc_flags: u32, pawn: u32) -> bool {
    pc_flags & ONLY_SPECTATOR != 0 && pawn == 0
}

/// [`observing_from`] for the local player, reached from the installer found by
/// [`find_rose_signal`] (`ViewportOwner`, then its `Actor`). `None` when the installer is gone
/// or the controller cannot be read.
pub fn observing(m: &Machine, sig: RoseSignal) -> Option<bool> {
    let read = |a: u32| m.mem().read_u32(a).ok();
    if read(sig.addr + 0x24)? != sig.class {
        return None;
    }
    let viewport = read(sig.addr + VIEWPORT).filter(|&v| v != 0)?;
    let pc = read(viewport + PLAYER_ACTOR).filter(|&p| p != 0)?;
    Some(observing_from(read(pc + PC_FLAGS)?, read(pc + CONTROLLER_PAWN)?))
}

/// `UPlayer`'s dword of bit fields at the viewport's 0x3c: `bShowWindowsMouse` is bit 1 (after
/// `bWindowsMouseAvailable`). `WindowConsole.LaunchUWindow` sets it and `CloseUWindow` clears it.
const PLAYER_FLAGS: u32 = 0x3c;
const SHOW_WINDOWS_MOUSE: u32 = 1 << 1;
/// `UWindowConsole::bUWindowActive`, the dword after `ConsoleLines` at the console's 0x130, bit 7
/// by header order (derived, so it is only logged next to the real signal, never trusted alone).
const CONSOLE_FLAGS: u32 = 0x130;
const UWINDOW_ACTIVE: u32 = 1 << 7;

/// Whether a menu is up, from the viewport's flags dword. `None` (unreadable) is unknown: the pad
/// treats it as the game, so a failed read never steals gameplay input.
pub fn menu_up_from(player_flags: Option<u32>) -> Option<bool> {
    player_flags.map(|f| f & SHOW_WINDOWS_MOUSE != 0)
}

/// Smooths [`menu_up_from`] over frames: a menu coming up counts at once (so no gameplay key goes
/// into it), but one going away must read "not up" for [`MenuDebounce::FALL_FRAMES`] frames in a
/// row (the ESC toggle can flicker the bit for a frame). Unknown passes through at once.
#[derive(Debug, Default)]
pub struct MenuDebounce {
    up: bool,
    low: u8,
}

impl MenuDebounce {
    pub const FALL_FRAMES: u8 = 2;

    pub fn step(&mut self, raw: Option<bool>) -> Option<bool> {
        match raw {
            None => {
                *self = Self::default();
                None
            }
            Some(true) => {
                self.up = true;
                self.low = 0;
                Some(true)
            }
            Some(false) => {
                if self.up {
                    self.low += 1;
                    if self.low >= Self::FALL_FRAMES {
                        *self = Self::default();
                    }
                }
                Some(self.up)
            }
        }
    }
}

/// One read of the menu signal, for the launcher's frame loop: the real bit, and the console's
/// own flag for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuRead {
    pub up: Option<bool>,
    pub player_flags: Option<u32>,
    pub console_flags: Option<u32>,
}

/// Finds the console and reads the menu signal off it every frame.
#[derive(Default)]
pub struct MenuProbe {
    console: Option<u32>,
    scan: RoseScan,
}

impl MenuProbe {
    /// `now` is real seconds (the scan for the console is paced like [`RoseScan`]).
    pub fn read(&mut self, m: &mut Machine, now: f64) -> MenuRead {
        if self.console.is_none() && self.scan.due(now, false) {
            self.console = find_console(m);
        }
        let none = MenuRead { up: None, player_flags: None, console_flags: None };
        let Some(console) = self.console else { return none };
        let viewport = m.mem().read_u32(console + VIEWPORT).ok().filter(|&v| v != 0);
        // A level change frees objects: the console must still be the viewport's console.
        if viewport.is_none_or(|v| m.mem().read_u32(v + PLAYER_CONSOLE).ok() != Some(console)) {
            self.console = None;
            self.scan.invalidate();
            return none;
        }
        let player_flags = viewport.and_then(|v| m.mem().read_u32(v + PLAYER_FLAGS).ok());
        let console_flags = m.mem().read_u32(console + CONSOLE_FLAGS).ok();
        MenuRead { up: menu_up_from(player_flags), player_flags, console_flags }
    }
}

/// The console's `bUWindowActive` bit, for the log.
pub fn uwindow_active(console_flags: Option<u32>) -> Option<bool> {
    console_flags.map(|f| f & UWINDOW_ACTIVE != 0)
}

/// The mask, only while the object is still the installer found: the same class and a
/// `ViewportOwner` (a level change frees it, and the memory may then hold anything). `None`
/// tells the caller to look for it again.
fn checked_mask(class: u32, class_now: Option<u32>, viewport: Option<u32>, mask: Option<u32>) -> Option<u32> {
    if class_now != Some(class) || viewport.is_none_or(|v| v == 0) {
        return None;
    }
    mask
}

/// When to look for the installer object ([`find_rose_signal`] is a slow scan of every object).
#[derive(Debug, Default)]
pub struct RoseScan {
    last: Option<f64>,
}

impl RoseScan {
    /// Seconds between looks while the installer is missing.
    pub const MISSING_SECS: f64 = 2.0;
    /// Seconds between re-checks while one is held (a level change makes a new one).
    pub const RECHECK_SECS: f64 = 10.0;

    /// Whether to scan now. `now` is real seconds, so the pace does not depend on the frame
    /// rate. The first look is at once, and after [`Self::invalidate`].
    pub fn due(&mut self, now: f64, have: bool) -> bool {
        let every = if have { Self::RECHECK_SECS } else { Self::MISSING_SECS };
        let due = self.last.is_none_or(|l| now - l >= every - 1e-9);
        if due {
            self.last = Some(now);
        }
        due
    }

    /// The held object stopped reading as the installer: look again at once.
    pub fn invalidate(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drives a scan at `fps` for `secs`, with the installer found from `found_at`; returns
    /// when each scan ran.
    fn scans(fps: f64, secs: f64, found_at: Option<f64>) -> Vec<f64> {
        let mut scan = RoseScan::default();
        let (mut out, mut t, mut frames) = (Vec::new(), 0.0, 0u64);
        while t < secs {
            frames += 1;
            t = frames as f64 / fps;
            let have = found_at.is_some_and(|f| t > f);
            if scan.due(t, have) {
                out.push(t);
            }
        }
        out
    }

    #[test]
    fn the_rose_scan_starts_promptly_and_is_paced_in_real_time() {
        for fps in [25.0, 30.0, 50.0, 60.0] {
            let missing = scans(fps, 20.0, None);
            assert!(missing[0] < 0.1, "{fps} fps: first look at {:?}", missing.first());
            let gaps: Vec<f64> = missing.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(gaps.iter().all(|g| (1.9..2.2).contains(g)), "{fps} fps: gaps {gaps:?}");
            let held = scans(fps, 40.0, Some(0.5));
            let gaps: Vec<f64> = held.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(gaps.iter().all(|g| (9.9..10.2).contains(g)), "{fps} fps: held gaps {gaps:?}");
        }
    }

    #[test]
    fn an_invalidated_installer_is_looked_for_at_once() {
        let mut scan = RoseScan::default();
        assert!(scan.due(0.0, false));
        assert!(!scan.due(0.04, false), "not again within the interval");
        scan.invalidate();
        assert!(scan.due(0.08, false), "right after an invalidation");
    }

    #[test]
    fn the_return_waits_for_the_switch_to_finish() {
        // Queued but not run yet: the return flag is up.
        assert_eq!(decide(true, LG_INIT_MOD, RETURN_TO_MENU), Step::Wait);
        // Run, and in the new mod: the main menu.
        assert_eq!(decide(true, LG_INIT_MOD, 0), Step::ReturnToMenu);
        assert_eq!(decide(true, LG_INIT_MOD, 0x7), Step::ReturnToMenu, "other flags do not matter");
    }

    #[test]
    fn the_mask_is_read_only_from_the_installer_that_was_found() {
        assert_eq!(checked_mask(0x100, Some(0x100), Some(0x5000), Some(16)), Some(16));
        assert_eq!(checked_mask(0x100, Some(0x200), Some(0x5000), Some(16)), None, "another object now");
        assert_eq!(checked_mask(0x100, Some(0x100), Some(0), Some(16)), None, "no longer the player's");
        assert_eq!(checked_mask(0x100, None, Some(0x5000), Some(16)), None, "unreadable");
    }

    #[test]
    fn the_menu_bit_is_the_viewports_show_windows_mouse() {
        assert_eq!(menu_up_from(Some(0b10)), Some(true));
        assert_eq!(menu_up_from(Some(0b11)), Some(true), "bWindowsMouseAvailable beside it");
        assert_eq!(menu_up_from(Some(0xFFFF_FFFF)), Some(true));
        assert_eq!(menu_up_from(Some(0)), Some(false));
        assert_eq!(menu_up_from(Some(0b01)), Some(false), "only the other bit");
        assert_eq!(menu_up_from(Some(!0b10)), Some(false), "every other bit");
        assert_eq!(menu_up_from(None), None, "unreadable is unknown");
    }

    #[test]
    fn a_menu_coming_up_counts_at_once_and_going_away_needs_two_frames() {
        let mut d = MenuDebounce::default();
        assert_eq!(d.step(Some(false)), Some(false));
        assert_eq!(d.step(Some(true)), Some(true), "rising: the same frame");
        assert_eq!(d.step(Some(false)), Some(true), "one low frame: still up");
        assert_eq!(d.step(Some(false)), Some(false), "two in a row: gone");
        assert_eq!(d.step(Some(false)), Some(false));
    }

    #[test]
    fn a_one_frame_flicker_does_not_drop_the_menu() {
        let mut d = MenuDebounce::default();
        d.step(Some(true));
        for _ in 0..5 {
            assert_eq!(d.step(Some(false)), Some(true));
            assert_eq!(d.step(Some(true)), Some(true), "the low count starts over");
        }
    }

    #[test]
    fn unknown_passes_through_and_is_not_a_low_frame() {
        let mut d = MenuDebounce::default();
        d.step(Some(true));
        assert_eq!(d.step(None), None, "unknown is read as the game at once");
        // A menu that comes back after an unknown is a new rising edge.
        assert_eq!(d.step(Some(true)), Some(true));
        assert_eq!(d.step(Some(false)), Some(true));
        assert_eq!(d.step(None), None);
        assert_eq!(d.step(Some(false)), Some(false), "an unknown reset the state: not up");
    }

    #[test]
    fn observing_is_a_spectator_controller_without_a_pawn() {
        assert!(observing_from(ONLY_SPECTATOR, 0));
        assert!(observing_from(ONLY_SPECTATOR | 1 << 17 | 1, 0), "other flags do not matter");
        assert!(!observing_from(ONLY_SPECTATOR, 0x1234_5678), "a pawn: playing");
        assert!(!observing_from(!ONLY_SPECTATOR, 0), "not a spectator (planning, menus)");
    }

    #[test]
    fn the_rose_signal_is_found_again_without_reading_the_class_names() {
        use crate::devenv::guest_reflect::world::{World, OBJECTS};
        let mut w = World::new();
        let base = w.base;
        let installer = w.class("SmartTargetInstaller", base);
        let class_class = w.m.mem().read_u32(base + 0x24).unwrap();
        w.set(installer + 0x24, class_class);
        let default = w.object("SmartTargetInstaller0", installer);
        let live = w.object("SmartTargetInstaller1", installer);
        w.set(live + VIEWPORT, default);
        let mut reader = Reflect::probe_at(&mut w.m, OBJECTS, w.get_entry).ok();
        let want = Some(RoseSignal { addr: live, class: installer });
        assert_eq!(find_rose_signal(&mut w.m, &mut reader), want, "the one with a viewport");
        let before = reader.as_ref().unwrap().name_lookups();
        assert_eq!(find_rose_signal(&mut w.m, &mut reader), want);
        assert_eq!(reader.as_ref().unwrap().name_lookups() - before, 0, "the names were read again");
    }

    #[test]
    fn a_layout_mismatch_is_warned_once() {
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        let later: Result<Reflect, NotReady> = Err(NotReady::Later);
        assert!(noted(&mut m, later).is_none());
        assert_eq!(take_layout_warning(&mut m), None, "not ready yet is not a warning");
        for _ in 0..3 {
            let bad: Result<Reflect, NotReady> = Err(NotReady::Mismatch("name 0 is X".into()));
            assert!(noted(&mut m, bad).is_none());
        }
        assert_eq!(take_layout_warning(&mut m).as_deref(), Some("name 0 is X"));
        assert_eq!(take_layout_warning(&mut m), None, "once");
    }

    #[test]
    fn nothing_else_is_touched() {
        // Still in the old mod: the switch has not happened.
        assert_eq!(decide(false, LG_INIT_MOD, 0), Step::Wait);
        // Any other step (a mission ending, the player leaving a game) is the game's own.
        assert_eq!(decide(true, LG_MAIN_MENU, 0), Step::Wait);
        assert_eq!(decide(true, 3, 0), Step::Wait);
    }
}
