//! The game window on winit, pumped synchronously from the guest's message loop
//! (`pump_app_events` with a zero timeout: never blocks, works on the main thread on every
//! platform).

use std::time::Duration;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::monitor::MonitorHandle;
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use super::{Covers, Fate, HostEvent, Picture, WindowBackend, WindowKeys};

mod keys;
pub use keys::{sendable as sendable_keys, win32_key as key_codes};

struct App {
    window: Option<Window>,
    /// Requested on `create`, made on the next `resumed`/pump.
    request: Option<(String, u32, u32, bool)>,
    events: Vec<HostEvent>,
    /// The game's client size (what the guest sees), and the host window's real size; the
    /// client area is scaled into the host window.
    size: (u32, u32),
    host: (u32, u32),
    /// A host size asked for on the command line (else fitted to the monitor).
    host_wanted: Option<(u32, u32)>,
    error: Option<String>,
    /// The game wants the mouse captured; it is grabbed while the window also has focus.
    grab_wanted: bool,
    grabbed: bool,
    focused: bool,
    /// Raw motion not yet delivered (less than a pixel).
    motion: (f64, f64),
    /// The multiplier on raw motion (`set_mouse_gain`).
    gain: f64,
    /// Raw motion since the last `take_raw_motion`, both ways added up, before the gain.
    raw: f64,
    /// The pointer is over the client area (always, in fullscreen).
    inside: bool,
    /// The size of a mission's picture (`render_size`): a window has it, as far as it fits.
    picture: Picture,
    /// Borderless fullscreen (the default unless a window size was asked for); a key
    /// ([`WindowKeys`]) or Alt+Enter toggles it.
    fullscreen: bool,
    /// `host` was told by the window system since the window covers the screen.
    covered: bool,
    modifiers: ModifiersState,
    fresh: super::FreshKeys,
    /// Keys with no Win32 mapping, each reported once on stderr (the session log).
    dropped_keys: std::collections::HashSet<String>,
    /// The host's screens, once the event loop has told us.
    screens: Vec<super::Screen>,
    /// `screens` was read with the window's screen known (or given up on after `screen_reads`).
    screens_settled: bool,
    screen_reads: u32,
    /// The refresh rate (millihertz) of the largest screen, once the event loop has told us.
    refresh: Option<u32>,
}

/// The size of the first of these screens that has one.
fn first_screen(screens: impl Iterator<Item = MonitorHandle>) -> Option<(u32, u32)> {
    super::screen_size(screens.map(|m| (m.size().width, m.size().height)))
}

impl App {
    /// Before there is a window. `host_wanted`: the size that was asked for on the command line.
    fn new(host_wanted: Option<(u32, u32)>) -> Self {
        Self {
            window: None,
            request: None,
            events: Vec::new(),
            size: (640, 480),
            host: (640, 480),
            host_wanted,
            error: None,
            grab_wanted: false,
            grabbed: false,
            focused: true,
            motion: (0.0, 0.0),
            gain: 1.0,
            raw: 0.0,
            inside: true,
            picture: Picture::Game,
            fullscreen: host_wanted.is_none(),
            covered: false,
            modifiers: ModifiersState::empty(),
            fresh: super::FreshKeys::default(),
            dropped_keys: std::collections::HashSet::new(),
            screens: Vec::new(),
            screens_settled: false,
            screen_reads: 0,
            refresh: None,
        }
    }

    /// The size of a window that was asked for: on the command line, or as the picture's.
    fn window_size(&self, monitor: Option<(u32, u32)>) -> (u32, u32) {
        self.host_wanted.unwrap_or_else(|| self.picture.window(monitor))
    }

    /// Borderless fullscreen on or off (then the size that the window opens at).
    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        self.covered = false;
        let Some(win) = &self.window else { return };
        if self.fullscreen {
            win.set_fullscreen(Some(Fullscreen::Borderless(None)));
            // Wherever the pointer is, it is inside now.
            self.apply_grab();
        } else {
            win.set_fullscreen(None);
            let monitor = first_screen(
                win.current_monitor()
                    .into_iter()
                    .chain(win.primary_monitor())
                    .chain(win.available_monitors()),
            );
            let (w, h) = self.window_size(monitor);
            // A size that comes back is in force at once, and no event says so. One without
            // an area is a window that is not shown, as in `Resized`.
            let now = win.request_inner_size(PhysicalSize::new(w, h));
            if let Some(host) = super::screen_size(now.map(|s| (s.width, s.height))) {
                self.host = host;
            }
        }
    }

    /// Locks (else confines) and hides the pointer while wanted and focused; releases it
    /// otherwise (focus loss, e.g. Alt+Tab, always frees the pointer).
    fn apply_grab(&mut self) {
        self.apply_grab_with(false);
    }

    /// [`apply_grab`] after a click inside the client area when `clicked`.
    fn apply_grab_with(&mut self, clicked: bool) {
        let Some(win) = &self.window else { return };
        let inside = self.inside || self.fullscreen;
        let grab = super::want_grab(self.grab_wanted, self.focused, inside, clicked, self.grabbed);
        if grab == self.grabbed {
            return;
        }
        if grab {
            let ok = win
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| win.set_cursor_grab(CursorGrabMode::Confined))
                .is_ok();
            win.set_cursor_visible(false);
            self.grabbed = ok;
        } else {
            let _ = win.set_cursor_grab(CursorGrabMode::None);
            win.set_cursor_visible(true);
            self.grabbed = false;
        }
    }

    /// Reads the screens: while none is known, and (a few turns) until the window's own screen
    /// is known.
    fn note_screens(&mut self, el: &ActiveEventLoop) {
        if self.screens_settled || (!self.screens.is_empty() && self.window.is_none()) {
            return;
        }
        let here = self.window.as_ref().and_then(|w| w.current_monitor());
        let screens: Vec<super::Screen> = el
            .available_monitors()
            .map(|m| super::Screen {
                name: m.name().unwrap_or_else(|| "unnamed".to_owned()),
                size: (m.size().width, m.size().height),
                modes: m.video_modes().map(|v| (v.size().width, v.size().height)).collect(),
                holds_window: here.as_ref() == Some(&m),
            })
            .collect();
        if self.window.is_some() {
            self.screen_reads += 1;
            let known = screens.iter().any(|s| s.holds_window && super::screen_size([s.size]).is_some());
            self.screens_settled = known || self.screen_reads >= 50;
        }
        // The largest screen's refresh rate, the fallback for `fps_limit = auto` before the window exists.
        let refresh = el
            .available_monitors()
            .max_by_key(|m| u64::from(m.size().width) * u64::from(m.size().height))
            .and_then(|m| m.refresh_rate_millihertz());
        self.keep_screens(screens, refresh);
    }

    /// Takes over what was read, when a screen in it has a size: one that wakes up says 0x0.
    fn keep_screens(&mut self, mut screens: Vec<super::Screen>, refresh: Option<u32>) {
        screens.retain(|s| super::screen_size([s.size]).is_some());
        if !screens.is_empty() {
            self.screens = screens;
            self.refresh = refresh;
        }
    }

    fn make_window(&mut self, el: &ActiveEventLoop) {
        self.note_screens(el);
        if self.window.is_some() {
            return;
        }
        let Some((title, w, h, borderless)) = self.request.clone() else {
            return;
        };
        let monitor = first_screen(
            el.primary_monitor()
                .into_iter()
                .chain(el.available_monitors()),
        );
        let host = self.window_size(monitor);
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(PhysicalSize::new(host.0, host.1))
            .with_resizable(false)
            .with_decorations(!borderless)
            .with_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        match el.create_window(attrs) {
            Ok(win) => {
                self.size = (w, h);
                self.host = host;
                self.window = Some(win);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.make_window(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.make_window(el);
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (true, DeviceEvent::MouseMotion { delta: (dx, dy) }) = (self.grabbed, event) {
            self.raw += dx.abs() + dy.abs();
            // Sub-pixel motion accumulates until it makes a whole pixel, after the gain.
            if let Some((dx, dy)) = super::scale_motion(&mut self.motion, (dx, dy), self.gain) {
                self.events.push(HostEvent::MouseDelta { dx, dy });
            }
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let e = match event {
            WindowEvent::CloseRequested => HostEvent::Close,
            WindowEvent::Resized(s) => {
                if s.width == 0 || s.height == 0 {
                    HostEvent::Minimized(true)
                } else {
                    // The host window's size changed; the game's client size did not.
                    self.host = (s.width, s.height);
                    self.covered = self.fullscreen;
                    HostEvent::Resize {
                        w: self.size.0,
                        h: self.size.1,
                    }
                }
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                self.apply_grab();
                if !f {
                    self.fresh.focus_lost();
                }
                HostEvent::Focus(f)
            }
            WindowEvent::CursorMoved {
                position: PhysicalPosition { x, y },
                ..
            } => {
                if self.grabbed {
                    return; // raw motion drives the position while grabbed
                }
                let (x, y) = super::host_to_client((x, y), self.size, self.host);
                HostEvent::MouseMove { x, y }
            }
            WindowEvent::CursorEntered { .. } => {
                self.inside = true;
                return;
            }
            WindowEvent::CursorLeft { .. } => {
                self.inside = false;
                return;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed && !self.grabbed {
                    self.apply_grab_with(true);
                }
                HostEvent::MouseButton {
                    button: button_index(button),
                    down: state == ElementState::Pressed,
                }
            }
            WindowEvent::MouseWheel { delta, .. } => HostEvent::Wheel(match delta {
                MouseScrollDelta::LineDelta(_, y) => (y * 120.0) as i32,
                MouseScrollDelta::PixelDelta(p) => p.y as i32,
            }),
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                return;
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                let Some((vk, scan)) = keys::win32_key(event.physical_key, &event.logical_key)
                else {
                    let what = format!("{:?} typing {:?}", event.physical_key, event.logical_key);
                    if self.dropped_keys.insert(what.clone()) {
                        eprintln!("[window] key {what} has no Win32 key; the game does not see it");
                    }
                    return;
                };
                let down = event.state == ElementState::Pressed;
                let alt = self.modifiers.alt_key();
                match self.fresh.key((vk, scan), down, alt, is_synthetic, event.repeat) {
                    Fate::Pass => {}
                    Fate::Drop => return,
                    Fate::Fullscreen => return self.toggle_fullscreen(),
                }
                HostEvent::Key { vk, scan, down }
            }
            _ => return,
        };
        self.events.push(e);
    }
}

pub struct WinitBackend {
    event_loop: EventLoop<()>,
    app: App,
}

impl WinitBackend {
    pub fn new() -> Result<Self, String> {
        Self::with_host_size(None)
    }

    /// [`WinitBackend::with_host_size`], in a window when `windowed` (`display_mode = windowed`).
    /// Without a host size, a window has the size of `picture`, as far as it fits on the screen.
    /// `keys`: those of the window's own functions.
    pub fn with_options(
        host: Option<(u32, u32)>,
        windowed: bool,
        picture: Picture,
        keys: WindowKeys,
    ) -> Result<Self, String> {
        let mut b = Self::with_host_size(host)?;
        b.app.picture = picture;
        b.app.fresh = super::FreshKeys::new(keys);
        b.app.fullscreen = host.is_none() && !windowed;
        Ok(b)
    }

    /// As [`Self::new`], with the host window's size (else fitted to the monitor).
    pub fn with_host_size(host: Option<(u32, u32)>) -> Result<Self, String> {
        let event_loop = EventLoop::new().map_err(|e| format!("no display: {e}"))?;
        Ok(Self { event_loop, app: App::new(host) })
    }

    fn pump_now(&mut self) {
        let _ = self
            .event_loop
            .pump_app_events(Some(Duration::ZERO), &mut self.app);
    }
}

impl WindowBackend for WinitBackend {
    fn set_mouse_gain(&mut self, gain: f64) {
        self.app.gain = gain;
    }

    fn take_raw_motion(&mut self) -> f64 {
        std::mem::take(&mut self.app.raw)
    }

    fn refresh_millihz(&mut self) -> Option<u32> {
        // The monitor the window is on once it exists (it may move), else the largest one.
        if let Some(r) = self.app.window.as_ref().and_then(|w| w.current_monitor()).and_then(|m| m.refresh_rate_millihertz()) {
            return Some(r);
        }
        // With a window the screens are read while it is pumped. This is asked again and again, so it does not
        // wait then for one that says nothing.
        if self.app.window.is_none() {
            let _ = self.screens(true);
        }
        self.app.refresh
    }
    fn create(&mut self, title: &str, w: u32, h: u32, borderless: bool) -> Result<(), String> {
        self.app.request = Some((title.to_owned(), w, h, borderless));
        for _ in 0..100 {
            self.pump_now();
            if self.app.window.is_some() {
                return Ok(());
            }
            if let Some(e) = self.app.error.take() {
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("the window system did not create the window".into())
    }

    fn pump(&mut self) -> Vec<HostEvent> {
        self.pump_now();
        std::mem::take(&mut self.app.events)
    }

    fn screens(&mut self, wait: bool) -> Vec<super::Screen> {
        // The event loop names its screens on its first turns; the first read waits for them.
        if wait {
            for _ in 0..20 {
                if !self.app.screens.is_empty() {
                    break;
                }
                self.pump_now();
                std::thread::sleep(Duration::from_millis(5));
            }
        } else {
            self.pump_now();
        }
        self.app.screens.clone()
    }

    fn reports_screens(&self) -> bool {
        true
    }

    fn client_size(&self) -> (u32, u32) {
        self.app.size
    }

    /// The game's client size changes (a resolution switch); the host window keeps its size
    /// and the new client area is scaled into it.
    fn set_size(&mut self, w: u32, h: u32) {
        self.app.size = (w, h);
    }

    fn host_size(&self) -> (u32, u32) {
        self.app.host
    }

    fn covers(&self) -> Option<Covers> {
        let win = self.app.window.as_ref()?;
        Some(if self.app.fullscreen {
            let screen = win.current_monitor().map(|m| (m.size().width, m.size().height));
            Covers::Screen(super::covered_size(self.app.covered, self.app.host, screen))
        } else {
            Covers::Part
        })
    }

    fn set_title(&mut self, title: &str) {
        if let Some(win) = &self.app.window {
            win.set_title(title);
        }
    }

    fn window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        Some(self.app.window.as_ref()?.window_handle().ok()?.as_raw())
    }

    fn display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        Some(self.app.window.as_ref()?.display_handle().ok()?.as_raw())
    }

    fn set_cursor_grab(&mut self, grab: bool) {
        self.app.grab_wanted = grab;
        self.app.apply_grab();
    }
}

/// The host's button number for a winit button: 0 left, 1 right, 2 middle, 3 and 4 the side
/// buttons (back, forward: `XBUTTON1`, `XBUTTON2`). Other buttons count as the middle one.
fn button_index(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 0,
        MouseButton::Right => 1,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        _ => 2,
    }
}

#[cfg(test)]
mod button_tests {
    use super::{MouseButton, button_index};

    #[test]
    fn side_buttons_are_not_the_middle_button() {
        assert_eq!(button_index(MouseButton::Left), 0);
        assert_eq!(button_index(MouseButton::Right), 1);
        assert_eq!(button_index(MouseButton::Middle), 2);
        assert_eq!(button_index(MouseButton::Back), 3);
        assert_eq!(button_index(MouseButton::Forward), 4);
        assert_eq!(button_index(MouseButton::Other(7)), 2);
    }
}

#[cfg(test)]
mod app_tests {
    use super::super::Screen;
    use super::*;

    /// A monitor that wakes up says 0x0 for a moment.
    #[test]
    fn a_screen_without_a_size_is_not_kept() {
        let mut app = App::new(None);
        app.keep_screens(vec![Screen::new("asleep", (0, 0))], Some(50_000));
        assert_eq!((app.screens.len(), app.refresh), (0, None), "the wait for a screen goes on");
        let good = Screen::new("awake", (1280, 800));
        app.keep_screens(vec![Screen::new("asleep", (0, 1080)), good.clone()], Some(90_000));
        assert_eq!((&app.screens[..], app.refresh), (&[good.clone()][..], Some(90_000)));
        app.keep_screens(vec![Screen::new("awake", (0, 0))], None);
        assert_eq!((&app.screens[..], app.refresh), (&[good][..], Some(90_000)), "what was known stays");
    }

    /// Needs an X11 display: `xvfb-run cargo test -p win-api --lib -- --ignored pointer`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "opens a window"]
    fn the_pointer_is_held_from_the_change_to_fullscreen_on() {
        use winit::platform::x11::EventLoopBuilderExtX11;
        let event_loop = EventLoop::builder().with_x11().with_any_thread(true).build().unwrap();
        let mut b = WinitBackend { event_loop, app: App::new(Some((640, 480))) };
        b.create("test", 640, 480, false).unwrap();
        for _ in 0..40 {
            b.pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        // The pointer is over the title bar, or beside the window.
        (b.app.focused, b.app.inside) = (true, false);
        b.set_cursor_grab(true);
        assert!(!b.app.grabbed);
        b.app.toggle_fullscreen();
        assert!(b.app.grabbed);
        b.app.toggle_fullscreen();
    }
}
