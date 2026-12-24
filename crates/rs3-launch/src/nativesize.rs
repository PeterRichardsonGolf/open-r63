//! `render_size = native`: a mission renders at the host window's size whatever the game's ini or
//! menu asks, by the hook of EnhancedRS3's borderless `DisplayMode` (`display_mode.cpp`, MIT):
//! D3DDrv's `UD3DRenderDevice::SetRes(viewport, x, y, fullscreen)` gets the host size and windowed.
//! With a size of its own (`render_size = 1280x720`) it gets that one, and the picture is scaled
//! into the window.
//!
//! The menus and the debriefing keep their own 640x480 (EnhancedRS3 gives them the screen's size
//! too): they are drawn at a fixed size, so in a larger picture they would stand small in its
//! middle, and the window scales a 640x480 picture to fit. `docs/re/menu-and-mission-size.md` has
//! who asks for which.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity;

const SET_RES: &str = "?SetRes@UD3DRenderDevice@@UAEHPAVUViewport@@HHH@Z";
/// Where `UGameEngine::Draw` answers a script's `Canvas.m_bChangeResRequested` with `SetRes`: the
/// return address in Engine.dll of build 412. Its first argument slot, `[ebp+8]`, is then 1 when
/// the script left the size open (0x0: "the player's resolution", which only a mission asks for)
/// and 0 when it named one (the menus, 640x480). The numbers alone do not tell: a player may have
/// picked 640x480 for missions.
const DRAW_ASKS: u32 = 0xae597;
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

/// What the game renders at, whatever it asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderAt {
    /// The host window's size.
    Window,
    /// Borderless: the host window covers the monitor, whose size is the desktop's; the host's
    /// own size can still be the game's client size until the window exists (and is, headless).
    Screen,
    Size(u32, u32),
}

impl RenderAt {
    /// The size for this host window and desktop.
    pub fn size(self, host: (u32, u32), desktop: (u32, u32)) -> (u32, u32) {
        match self {
            RenderAt::Size(w, h) => (w, h),
            at => native_target(host, desktop, at == RenderAt::Screen),
        }
    }
}

/// What the hook did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub calls: u64,
    pub asked: (u32, u32),
    pub given: (u32, u32),
    pub shows: Shows,
}

struct Hook {
    /// The original `SetRes`, behind the detour.
    original: u32,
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
/// build 412's and exports it, and Engine.dll is build 412's too.
pub fn install(m: &mut Machine, d3ddrv: u32, render_at: RenderAt) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, d3ddrv, "D3DDrv.dll") {
        return Ok(false);
    }
    let engine = m.module_handle(Some("engine.dll"));
    let Some(engine) = engine.filter(|&e| identity::image_is_412(m, e, "Engine.dll")) else {
        return Ok(false);
    };
    let Some(at) = m.get_proc_address(d3ddrv, SET_RES) else { return Ok(false) };
    let d = crate::hle::detour::entry(m, at, "NativeSetRes", set_res)?;
    m.set_ext(Hook {
        original: d.original,
        engine,
        at: render_at,
        stats: Stats::default(),
    });
    Ok(true)
}

/// `SetRes(viewport, x, y, fullscreen)` (thiscall): in a mission the size of [`RenderAt`], else the
/// menus' own; always windowed.
fn set_res(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (esp, ebp) = (m.cpu().gpr[4], m.cpu().gpr[5]);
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
    let original = h.original;
    Ok(crate::hle::detour::pass(m, original))
}

/// The size to render at now for `shows`.
fn target(m: &Machine, shows: Shows) -> (u32, u32) {
    if let Shows::Own(size) = shows {
        return size;
    }
    let at = m.ext::<Hook>().map_or(RenderAt::Window, |h| h.at);
    at.size(win_api::window::host_size(m), win_api::window::desktop(m))
}

/// What the hook did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borderless_takes_the_desktop_when_the_host_is_smaller() {
        assert_eq!(host_target((640, 480), (2560, 1440), true), (2560, 1440));
        assert_eq!(host_target((640, 480), (2560, 1440), false), (640, 480), "windowed: the window");
        assert_eq!(host_target((3440, 1440), (2560, 1440), true), (3440, 1440));
    }

    #[test]
    fn the_resize_asks_for_what_set_res_gives() {
        // Headless and before the window exists the host reads as the game's own 640x480: a
        // resize to that changes nothing (the bug of 98da9190), so it asks for the desktop too.
        assert_eq!(native_target((640, 480), (2560, 1440), true), (2560, 1440));
        assert_eq!(native_target((320, 200), (320, 200), false), (640, 480));
    }

    #[test]
    fn a_chosen_size_is_the_same_in_every_window() {
        for host in [(640, 480), (1280, 720), (3840, 2160)] {
            assert_eq!(
                RenderAt::Size(1280, 720).size(host, (2560, 1440)),
                (1280, 720)
            );
        }
        assert_eq!(
            RenderAt::Window.size((1600, 900), (2560, 1440)),
            (1600, 900)
        );
        assert_eq!(
            RenderAt::Screen.size((640, 480), (2560, 1440)),
            (2560, 1440)
        );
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
