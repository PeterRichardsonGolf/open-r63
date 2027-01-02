//! `render_size = native`: a mission renders at the host window's size whatever the game's ini or
//! menu asks, by the hook of EnhancedRS3's borderless `DisplayMode` (`display_mode.cpp`, MIT):
//! D3DDrv's `UD3DRenderDevice::SetRes(viewport, x, y, fullscreen)` gets the host size and windowed.
//! With a size of its own (`render_size = 1280x720`) it gets that one, and the picture is scaled
//! into the window.
//!
//! The menus and the debriefing ask for their own 640x480. With `menu_size` at the screen's they get the
//! mission's size too, as EnhancedRS3 gives them, and `hudwide`'s menus scale them up in it. Without it they
//! keep 640x480 and the window scales the picture to fit. `docs/re/menu-and-mission-size.md` has who asks for
//! which.

use win_api::window::Covers;
use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity;
use crate::settings::{DisplayMode, RenderSize};

const SET_RES: &str = "?SetRes@UD3DRenderDevice@@UAEHPAVUViewport@@HHH@Z";
/// Where `UGameEngine::Draw` answers a script's `Canvas.m_bChangeResRequested` with `SetRes`: the
/// return address in Engine.dll of build 412. Its first argument slot, `[ebp+8]`, is then 1 when
/// the script left the size open (0x0: "the player's resolution": a mission starts, or is played
/// again from the debriefing) and 0 when it named one (the menus, 640x480). The numbers alone do
/// not tell: a player may have picked 640x480 for missions.
const DRAW_ASKS: u32 = 0xae597;
/// A new size of the host window counts when it stayed for this many frames: on the way into or out
/// of fullscreen a window can have others for a moment.
const STEADY: u32 = 15;
/// `UViewport::RenDev`.
const VIEWPORT_REN_DEV: u32 = 0x8c;
/// What the menus are drawn at.
const MENU: (u32, u32) = (640, 480);

/// What the game is drawing, by the last thing that `Draw` asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    /// Something with a size of its own: the menus, planning, the debriefing.
    Own((u32, u32)),
    Mission,
}

impl Default for Shows {
    /// The main menu comes first, and the engine opens it at 640x480 whatever the ini says.
    fn default() -> Self {
        Shows::Own(MENU)
    }
}

impl Shows {
    /// After a `SetRes(asked)` that returns to `from` in Engine.dll. `open`: `Draw`'s flag for a
    /// size that the script left open. Every other caller (the in-game Options, WinDrv)
    /// changes nothing about what is shown.
    fn after(self, from: Option<u32>, open: bool, asked: (u32, u32)) -> Shows {
        match from {
            Some(DRAW_ASKS) if open => Shows::Mission,
            Some(DRAW_ASKS) => Shows::Own(asked),
            _ => self,
        }
    }
}

/// The size to render at for a host client area `host`: the host's, never below 640x480.
pub fn native_size(host: (u32, u32)) -> (u32, u32) {
    (host.0.max(640), host.1.max(480))
}

/// What a mission is rendered at, whatever the game asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderAt {
    /// The host window's size. `Screen` is the borderless one, for as long as the window system does
    /// not say what the window covers: its size is the desktop's then, as the host's own can still
    /// be the game's client size (and is, headless).
    Window,
    Screen,
    Size(u32, u32),
}

impl RenderAt {
    /// What the settings ask for. `None`: the game's own size. `headless`: the size given for the window of
    /// a run that has none, so nothing else can tell it.
    pub fn from_settings(size: RenderSize, mode: DisplayMode, headless: Option<(u32, u32)>) -> Option<Self> {
        let (w, h) = match (size, headless) {
            (RenderSize::Game, _) => return None,
            (RenderSize::Size(w, h), _) => (w, h),
            (RenderSize::Native, Some(window)) => native_size(window),
            (RenderSize::Native, None) if mode == DisplayMode::Borderless => return Some(RenderAt::Screen),
            (RenderSize::Native, None) => return Some(RenderAt::Window),
        };
        Some(RenderAt::Size(w, h))
    }

    /// The size for this host window and desktop.
    pub fn size(
        self,
        covers: Option<Covers>,
        host: (u32, u32),
        desktop: (u32, u32),
    ) -> (u32, u32) {
        match (self, covers) {
            (RenderAt::Size(w, h), _) => (w, h),
            (_, Some(Covers::Part)) => native_size(host),
            (_, Some(Covers::Screen(Some(whole)))) => native_size(whole),
            (_, Some(Covers::Screen(None))) => native_target(host, desktop, true),
            (at, None) => native_target(host, desktop, at == RenderAt::Screen),
        }
    }
}

/// Says when the running mission has to be rendered at another size.
#[derive(Debug, Default)]
struct Follow {
    wanted: (u32, u32),
    frames: u32,
}

impl Follow {
    /// Once a frame: true when `wanted` is not the size `given` and was the same for [`STEADY`]
    /// frames.
    fn step(&mut self, wanted: (u32, u32), given: (u32, u32)) -> bool {
        if wanted == given || wanted != self.wanted {
            *self = Follow { wanted, frames: 0 };
            return false;
        }
        self.frames += 1;
        self.frames == STEADY
    }
}

/// What the hook did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// `render_size = native`, and not a size of its own.
    pub native: bool,
    pub calls: u64,
    pub asked: (u32, u32),
    pub given: (u32, u32),
    pub shows: Shows,
    /// How often a running mission got a new size because the host window has one.
    pub followed: u64,
}

struct Hook {
    /// `SetRes`'s entry (a call there comes to [`set_res`]) and the original, behind the detour.
    entry: u32,
    original: u32,
    /// The render device and the viewport of the last call.
    device: u32,
    viewport: u32,
    follow: Follow,
    /// Engine.dll's base.
    engine: u32,
    at: RenderAt,
    stats: Stats,
}

/// The size that a mission gets: [`host_target`] at no less than 640x480.
pub fn native_target(host: (u32, u32), desktop: (u32, u32), borderless: bool) -> (u32, u32) {
    native_size(host_target(host, desktop, borderless))
}

/// The host size to render at: the larger of the host window and, borderless, the desktop.
pub fn host_target(host: (u32, u32), desktop: (u32, u32), borderless: bool) -> (u32, u32) {
    if borderless && desktop.0 * desktop.1 > host.0 * host.1 { desktop } else { host }
}

/// Detours D3DDrv.dll's `SetRes` (module at `d3ddrv`). False, with nothing changed, unless it is
/// build 412's and exports it, and Engine.dll is build 412's too, with the call that we tell a
/// mission by.
pub fn install(m: &mut Machine, d3ddrv: u32, render_at: RenderAt, native: bool) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, d3ddrv, "D3DDrv.dll") {
        return Ok(false);
    }
    let engine = m.module_handle(Some("engine.dll"));
    let Some(engine) = engine.filter(|&e| identity::image_is_412(m, e, "Engine.dll")) else {
        return Ok(false);
    };
    // `call [esi+6Ch]`, and the read of the flag behind it.
    let (mut call, mut flag) = ([0u8; 3], [0u8; 3]);
    m.mem().read_bytes(engine + DRAW_ASKS - 3, &mut call)?;
    m.mem().read_bytes(engine + DRAW_ASKS + 12, &mut flag)?;
    if (call, flag) != ([0xFF, 0x56, 0x6C], [0x8B, 0x45, 0x08]) {
        return Ok(false);
    }
    let Some(at) = m.get_proc_address(d3ddrv, SET_RES) else { return Ok(false) };
    let d = crate::hle::detour::entry(m, at, "NativeSetRes", set_res)?;
    m.set_ext(Hook {
        entry: at,
        original: d.original,
        device: 0,
        viewport: 0,
        follow: Follow::default(),
        engine,
        at: render_at,
        stats: Stats { native, ..Stats::default() },
    });
    Ok(true)
}

/// `SetRes(viewport, x, y, fullscreen)` (thiscall): in a mission the size of [`RenderAt`], else the
/// menus' own; always windowed.
fn set_res(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (device, esp, ebp) = (m.cpu().gpr[1], m.cpu().gpr[4], m.cpu().gpr[5]);
    let viewport = m.mem().read_u32(esp + 4)?;
    let asked = (m.mem().read_u32(esp + 8)?, m.mem().read_u32(esp + 12)?);
    let h = m.ext::<Hook>().expect("installed with the detour");
    let from = m.mem().read_u32(esp)?.checked_sub(h.engine);
    let was = h.stats.shows;
    let open = from == Some(DRAW_ASKS) && m.mem().read_u32(ebp + 8)? != 0;
    let shows = was.after(from, open, asked);
    let given = target(m, shows);
    if m.ext::<Hook>().is_some_and(|h| h.stats.calls == 0) {
        eprintln!("[display] SetRes {}x{} asked, {}x{} given", asked.0, asked.1, given.0, given.1);
    }
    m.mem_mut().write_u32(esp + 8, given.0)?;
    m.mem_mut().write_u32(esp + 12, given.1)?;
    m.mem_mut().write_u32(esp + 16, 0)?;
    let h = m.ext_mut::<Hook>().expect("installed with the detour");
    h.stats.calls += 1;
    h.stats.asked = asked;
    h.stats.given = given;
    h.stats.shows = shows;
    (h.device, h.viewport) = (device, viewport);
    let original = h.original;
    Ok(crate::hle::detour::pass(m, original))
}

/// The size to render at now for `shows`.
fn target(m: &Machine, shows: Shows) -> (u32, u32) {
    // The menus have their own 640x480, unless they are scaled (`menu_size`).
    if let Shows::Own(size) = shows
        && !(size == (640, 480) && crate::hudwide::menus_scaled(m))
    {
        return size;
    }
    let at = m.ext::<Hook>().map_or(RenderAt::Window, |h| h.at);
    at.size(
        win_api::window::covers(m),
        win_api::window::host_size(m),
        win_api::window::desktop(m),
    )
}

/// The picture that `viewport` shows now. The game opens the main menu's before the hook is there: with
/// scaled menus [`follow_window`] takes it from here.
pub fn already_open(m: &mut Machine, viewport: u32, size: (u32, u32)) -> Result<(), ExecError> {
    if m.ext::<Hook>().is_none_or(|h| h.viewport != 0) {
        return Ok(());
    }
    let device = m.mem().read_u32(viewport + VIEWPORT_REN_DEV)?;
    if device != 0 {
        let h = m.ext_mut::<Hook>().expect("asked above");
        (h.device, h.viewport) = (device, viewport);
        (h.stats.asked, h.stats.given) = (size, size);
    }
    Ok(())
}

/// Once a frame: a mission that runs gets the new size when the host window has one (F11,
/// Alt+Enter, a screen that says its size late), by the same call as the in-game Options.
pub fn follow_window(m: &mut Machine) -> Result<(), ExecError> {
    let Some(Stats { shows, given, .. }) = stats(m) else { return Ok(()) };
    if m.ext::<Hook>().is_none_or(|h| h.viewport == 0) {
        return Ok(());
    }
    if shows != Shows::Mission && !crate::hudwide::menus_scaled(m) {
        return Ok(());
    }
    if win_api::window::is_minimized(m) {
        return Ok(());
    }
    let wanted = target(m, shows);
    let h = m.ext_mut::<Hook>().expect("it has stats");
    if !h.follow.step(wanted, given) {
        return Ok(());
    }
    h.stats.followed += 1;
    let (entry, device, viewport) = (h.entry, h.device, h.viewport);
    eprintln!("[display] the window changed: the picture goes from {}x{} to {}x{}", given.0, given.1, wanted.0, wanted.1);
    m.call_this(entry, device, &[viewport, wanted.0, wanted.1, 0])?;
    Ok(())
}

/// What the hook did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

/// The part of the telemetry that is about the size of the picture.
pub fn json(host: (u32, u32), stats: Option<Stats>) -> serde_json::Value {
    serde_json::json!({
        "host": [host.0, host.1],
        "native": stats.is_some_and(|s| s.native),
        "set_res_calls": stats.map_or(0, |s| s.calls),
        "asked": stats.map(|s| [s.asked.0, s.asked.1]),
        "given": stats.map(|s| [s.given.0, s.given.1]),
        "mission": stats.map(|s| s.shows == Shows::Mission),
        "followed": stats.map_or(0, |s| s.followed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_native_size_is_told_as_native() {
        let told = |native| json((1280, 720), native)["native"].clone();
        assert_eq!(told(None), false);
        assert_eq!(told(Some(Stats { native: true, ..Stats::default() })), true);
        assert_eq!(told(Some(Stats::default())), false, "a size of its own");
    }

    /// `rs3 play --headless --window 1280x720`: no window says a size, and the backend has the game's own.
    #[test]
    fn a_run_without_a_window_draws_at_the_size_it_was_given_for_one() {
        let (client, desktop) = ((640, 480), (1920, 1080));
        let drawn = |size, mode, given| {
            RenderAt::from_settings(size, mode, given).map(|at| at.size(None, client, desktop))
        };
        for mode in [DisplayMode::Borderless, DisplayMode::Windowed] {
            assert_eq!(drawn(RenderSize::Native, mode, Some((1280, 720))), Some((1280, 720)));
            assert_eq!(drawn(RenderSize::Native, mode, Some((400, 300))), Some((640, 480)));
            assert_eq!(drawn(RenderSize::Size(1024, 768), mode, Some((1280, 720))), Some((1024, 768)));
            assert_eq!(drawn(RenderSize::Game, mode, Some((1280, 720))), None);
        }
        assert_eq!(drawn(RenderSize::Native, DisplayMode::Borderless, None), Some(desktop));
        assert_eq!(drawn(RenderSize::Native, DisplayMode::Windowed, None), Some(client));
    }

    #[test]
    fn borderless_takes_the_desktop_when_the_host_is_smaller() {
        assert_eq!(host_target((640, 480), (2560, 1440), true), (2560, 1440));
        assert_eq!(host_target((640, 480), (2560, 1440), false), (640, 480), "windowed: the window");
        assert_eq!(host_target((3440, 1440), (2560, 1440), true), (3440, 1440));
    }

    #[test]
    fn a_mission_is_never_below_640x480() {
        // Headless and before the window exists the host reads as the game's own 640x480.
        assert_eq!(native_target((640, 480), (2560, 1440), true), (2560, 1440));
        assert_eq!(native_target((320, 200), (320, 200), false), (640, 480));
    }

    #[test]
    fn a_chosen_size_is_the_same_in_every_window() {
        for host in [(640, 480), (1280, 720), (3840, 2160)] {
            assert_eq!(
                RenderAt::Size(1280, 720).size(None, host, (2560, 1440)),
                (1280, 720)
            );
        }
        assert_eq!(
            RenderAt::Window.size(None, (1600, 900), (2560, 1440)),
            (1600, 900)
        );
        assert_eq!(
            RenderAt::Screen.size(None, (640, 480), (2560, 1440)),
            (2560, 1440)
        );
    }

    /// F11 and Alt+Enter change what the window covers, whatever `display_mode` it was opened with.
    #[test]
    fn the_window_as_it_is_now_decides() {
        let desktop = (1920, 1080);
        for at in [RenderAt::Window, RenderAt::Screen] {
            let size = |covers, host| at.size(Some(covers), host, desktop);
            assert_eq!(size(Covers::Part, (1632, 918)), (1632, 918));
            assert_eq!(size(Covers::Screen(Some(desktop)), desktop), desktop);
            // The window system has not said the size yet: the desktop's.
            assert_eq!(size(Covers::Screen(None), (1632, 918)), desktop);
            // The first start on a small screen that nobody named: the desktop is a guess.
            let small = (1280, 800);
            assert_eq!(size(Covers::Screen(Some(small)), small), small);
        }
        let chosen = RenderAt::Size(1280, 720);
        assert_eq!(chosen.size(Some(Covers::Part), (640, 360), desktop), (1280, 720));
    }

    #[test]
    fn a_running_mission_follows_a_size_that_stays() {
        let mut f = Follow::default();
        let (window, screen) = ((1632, 918), (1920, 1080));
        for _ in 0..100 {
            assert!(!f.step(screen, screen));
        }
        // On the way out of fullscreen: one size for a moment, then the window's.
        for _ in 0..STEADY - 1 {
            assert!(!f.step((640, 480), screen));
        }
        let asks: Vec<u32> = (0..100).filter(|_| f.step(window, screen)).collect();
        assert_eq!(asks, [STEADY], "once, also when the game does not take it");
        assert!(!f.step(window, window));
        assert!((0..=STEADY).any(|_| f.step(screen, window)));
    }

    #[test]
    fn only_draw_says_what_is_shown() {
        let menu = Shows::default();
        let draw = |s: Shows, open, asked| s.after(Some(DRAW_ASKS), open, asked);
        // A mission by the open size, also for a player whose resolution is the menus' size.
        assert_eq!(draw(menu, true, (1024, 768)), Shows::Mission);
        assert_eq!(draw(menu, true, MENU), Shows::Mission);
        assert_eq!(draw(Shows::Mission, false, MENU), menu);
        // The in-game Options and WinDrv, in a mission and in the debriefing.
        for from in [None, Some(0x877c2), Some(DRAW_ASKS + 1)] {
            for shows in [menu, Shows::Mission] {
                assert_eq!(shows.after(from, true, (1024, 768)), shows);
            }
        }
    }

    #[test]
    fn native_never_below_640x480() {
        assert_eq!(native_size((2560, 1440)), (2560, 1440));
        assert_eq!(native_size((320, 200)), (640, 480));
        assert_eq!(native_size((800, 300)), (800, 480));
    }
}
