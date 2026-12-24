//! `render_size = native`: the game renders at the host window's
//! size whatever its ini or menu asks, as EnhancedRS3's borderless `DisplayMode` does
//! (`display_mode.cpp`, MIT): D3DDrv's `UD3DRenderDevice::SetRes(viewport, x, y, fullscreen)`
//! gets the host size and windowed. With a size of its own (`render_size = 1280x720`) it gets that
//! one, and the picture is scaled into the window.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity;

const SET_RES: &str = "?SetRes@UD3DRenderDevice@@UAEHPAVUViewport@@HHH@Z";
/// `UViewport::RenDev`: build 412 WinDrv's `TryRenderDevice` and `EndFullscreen` call
/// `RenDev->SetRes(viewport, x, y, fullscreen)` through `[viewport+0x8c]` (vtable slot 0x6c,
/// D3DDrv's `SetRes`). `ResizeViewport` only resizes the window; it never reaches `SetRes`.
const VIEWPORT_RENDEV: u32 = 0x8c;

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
}

struct Hook {
    /// `SetRes`'s entry (detoured: a call there goes through [`set_res`]) and the original.
    entry: u32,
    original: u32,
    at: RenderAt,
    stats: Stats,
}

/// The size `SetRes` is given, and the one the start resize asks for: [`host_target`] at no less
/// than 640x480. Both must use it: a resize that asks for the client's own size changes nothing.
pub fn native_target(host: (u32, u32), desktop: (u32, u32), borderless: bool) -> (u32, u32) {
    native_size(host_target(host, desktop, borderless))
}

/// The host size to render at: the larger of the host window and, borderless, the desktop.
pub fn host_target(host: (u32, u32), desktop: (u32, u32), borderless: bool) -> (u32, u32) {
    if borderless && desktop.0 * desktop.1 > host.0 * host.1 { desktop } else { host }
}

/// Detours D3DDrv.dll's `SetRes` (module at `d3ddrv`). False, with nothing changed, unless it is
/// build 412's and exports it.
pub fn install(m: &mut Machine, d3ddrv: u32, render_at: RenderAt) -> Result<bool, ExecError> {
    if !identity::image_is_412(m, d3ddrv, "D3DDrv.dll") {
        return Ok(false);
    }
    let Some(at) = m.get_proc_address(d3ddrv, SET_RES) else { return Ok(false) };
    let d = crate::hle::detour::entry(m, at, "NativeSetRes", set_res)?;
    m.set_ext(Hook {
        entry: at,
        original: d.original,
        at: render_at,
        stats: Stats::default(),
    });
    Ok(true)
}

/// `SetRes(viewport, x, y, fullscreen)` (thiscall): the size of [`RenderAt`], windowed.
fn set_res(m: &mut Machine) -> Result<HostRet, ExecError> {
    let esp = m.cpu().gpr[4];
    let asked = (m.mem().read_u32(esp + 8)?, m.mem().read_u32(esp + 12)?);
    let given = target(m);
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
    let original = h.original;
    Ok(crate::hle::detour::pass(m, original))
}

/// The game's first `SetRes` runs during engine start, before the launcher can install the hook,
/// so the start size is the ini's: once a viewport and its render device exist, `SetRes` is called
/// once the way WinDrv calls it (`RenDev->SetRes(viewport, x, y, 0)`), through the hook.
/// True when done (or there is nothing to do), false to try again later.
pub fn resize_once(m: &mut Machine) -> Result<bool, ExecError> {
    if m.ext::<Hook>().is_none_or(|h| h.stats.calls > 0) {
        return Ok(true);
    }
    let set_res = m.ext::<Hook>().map(|h| h.entry).expect("checked above");
    let Some(r) = crate::devenv::guest_reflect::Reflect::new(m) else {
        eprintln!("[display] native resize: reflection not ready");
        return Ok(false);
    };
    let Some(&(viewport, _)) = r.objects_of_class(m, "WindowsViewport").first() else {
        eprintln!("[display] native resize: no WindowsViewport yet");
        return Ok(false);
    };
    let rendev = m.mem().read_u32(viewport + VIEWPORT_RENDEV)?;
    if rendev == 0 {
        eprintln!("[display] native resize: viewport {viewport:#x} has no render device yet");
        return Ok(false);
    }
    let size = target(m);
    eprintln!("[display] native resize: viewport {viewport:#x}, render device {rendev:#x}, asking {}x{}", size.0, size.1);
    let ok = m.call_this(set_res, rendev, &[viewport, size.0, size.1, 0])?;
    let calls = m.ext::<Hook>().map_or(0, |h| h.stats.calls);
    eprintln!("[display] native resize: SetRes returned {ok}, hooked SetRes calls {calls}");
    Ok(true)
}

/// The size to render at now.
fn target(m: &Machine) -> (u32, u32) {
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
    fn native_never_below_640x480() {
        assert_eq!(native_size((2560, 1440)), (2560, 1440));
        assert_eq!(native_size((320, 200)), (640, 480));
        assert_eq!(native_size((800, 300)), (800, 480));
    }
}
