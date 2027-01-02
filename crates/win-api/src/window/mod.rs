//! Guest windows and the message queue over a host [`WindowBackend`].
//!
//! R3 has one host window: the first top-level guest window gets it, and child windows exist
//! only as guest bookkeeping. `PeekMessage`/`GetMessage` pump the backend synchronously on the
//! guest's (host main) thread; native events become `WM_*` messages for the main window and
//! update the input state that DirectInput reads.

mod fresh;
mod headless;
mod winit_backend;

use std::collections::{BTreeMap, HashMap, VecDeque};

pub use fresh::{Fate, FreshKeys, KeyCodes, WindowKeys};
pub use headless::HeadlessBackend;
pub use winit_backend::{WinitBackend, key_codes, sendable_keys};
/// The window system's events, for the launcher, whose windows have the same ones.
pub use winit::event as winit_event;

use x86_jit::Machine;

/// A native window event, already in client coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
    Key {
        vk: u8,
        scan: u16,
        down: bool,
    },
    Char(char),
    MouseMove {
        x: i32,
        y: i32,
    },
    /// Relative motion (a grabbed pointer): moves from wherever the cursor is, warps included.
    MouseDelta {
        dx: i32,
        dy: i32,
    },
    /// 0 left, 1 right, 2 middle, 3 and 4 the side buttons (back, forward).
    MouseButton {
        button: u8,
        down: bool,
    },
    /// In `WHEEL_DELTA` units (120 per notch).
    Wheel(i32),
    Resize {
        w: u32,
        h: u32,
    },
    Focus(bool),
    Minimized(bool),
    Close,
}

/// The size of the first of these screens that has one: a screen can say 0x0 for a moment, while it
/// wakes up or is plugged in.
pub fn screen_size(screens: impl IntoIterator<Item = (u32, u32)>) -> Option<(u32, u32)> {
    screens.into_iter().find(|s| s.0 > 0 && s.1 > 0)
}

/// The host window's default size: 4:3 at 85% of the monitor's height (even sizes), or
/// 1280x960 when the monitor is unknown. The game's own client area (640x480 menus, the
/// chosen resolution in missions) is scaled into it.
pub fn default_host_size(monitor: Option<(u32, u32)>) -> (u32, u32) {
    let Some((mw, mh)) = screen_size(monitor) else {
        return (1280, 960);
    };
    let h = (((mh as f32 * 0.85) as u32).min(mw * 3 / 4) & !1).max(2);
    ((h * 4 / 3) & !1, h)
}

/// The size of a mission's picture, as far as it is known before the window is made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Picture {
    /// The one that is set in the game.
    #[default]
    Game,
    /// The size of the screen.
    Screen,
    Size(u32, u32),
}

impl Picture {
    /// The size of a window for this picture on this screen, title bar included.
    pub fn window(self, monitor: Option<(u32, u32)>) -> (u32, u32) {
        let monitor = screen_size(monitor);
        match (self, monitor) {
            (Picture::Size(w, h), _) => chosen_host_size((w, h), monitor),
            (Picture::Screen, Some(whole)) => chosen_host_size(whole, monitor),
            _ => default_host_size(monitor),
        }
    }
}

/// What the host window covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Covers {
    /// A part of the screen: [`WindowBackend::host_size`].
    Part,
    /// The whole screen, with its size once the window system has said it.
    Screen(Option<(u32, u32)>),
}

/// The size that a fullscreen window covers, as far as it is known. `host` counts when the window system
/// `told` it after the change to fullscreen. It also counts when it is the screen's: then nothing changed, and
/// the window system says nothing.
pub fn covered_size(told: bool, host: (u32, u32), screen: Option<(u32, u32)>) -> Option<(u32, u32)> {
    (told || screen == Some(host)).then_some(host)
}

/// The size of a window for a picture of the size `chosen`: that size, or smaller in the same shape
/// when it does not fit on the screen with its title bar.
pub fn chosen_host_size(chosen: (u32, u32), monitor: Option<(u32, u32)>) -> (u32, u32) {
    let Some((mw, mh)) = screen_size(monitor) else {
        return chosen;
    };
    let (w, h) = (f64::from(chosen.0), f64::from(chosen.1));
    let (mw, mh) = (f64::from(mw), f64::from(mh));
    if w <= mw && h <= mh * 0.95 {
        return chosen;
    }
    let s = (mw * 0.9 / w).min(mh * 0.85 / h);
    let even = |v: f64| ((v + 0.001) as u32 & !1).max(2);
    (even(w * s), even(h * s))
}

/// Where `content` is drawn inside `area`, aspect preserved and centred: (x, y, w, h).
pub fn fit_rect(content: (u32, u32), area: (u32, u32)) -> (u32, u32, u32, u32) {
    let (cw, ch) = (content.0.max(1) as f64, content.1.max(1) as f64);
    let (aw, ah) = (area.0 as f64, area.1 as f64);
    let s = (aw / cw).min(ah / ch);
    let (w, h) = ((cw * s).round() as u32, (ch * s).round() as u32);
    (
        (area.0 - w.min(area.0)) / 2,
        (area.1 - h.min(area.1)) / 2,
        w,
        h,
    )
}

/// A host-window cursor position in the game's client coordinates (clamped to the client).
pub fn host_to_client(pos: (f64, f64), client: (u32, u32), host: (u32, u32)) -> (i32, i32) {
    let (x, y, w, h) = fit_rect(client, host);
    let map = |p: f64, o: u32, len: u32, n: u32| {
        let v = ((p - o as f64) * n as f64 / len.max(1) as f64).floor();
        v.clamp(0.0, n.saturating_sub(1) as f64) as i32
    };
    (map(pos.0, x, w, client.0), map(pos.1, y, h, client.1))
}

/// The host side of the game's window.
pub trait WindowBackend {
    fn create(&mut self, title: &str, w: u32, h: u32, borderless: bool) -> Result<(), String>;
    /// Native events since the last call (never blocks).
    fn pump(&mut self) -> Vec<HostEvent>;
    fn client_size(&self) -> (u32, u32);
    /// The host window's real size (the game's client area is scaled into it).
    fn host_size(&self) -> (u32, u32) {
        self.client_size()
    }
    /// What the host window covers now; none without a window on a real screen.
    fn covers(&self) -> Option<Covers> {
        None
    }
    fn set_size(&mut self, w: u32, h: u32);
    fn set_title(&mut self, title: &str);
    fn window_handle(&self) -> Option<raw_window_handle::RawWindowHandle>;
    fn display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle>;
    /// Locks (and hides) the host pointer to the window while the game captures the mouse
    /// (`ClipCursor`), or releases it.
    fn set_cursor_grab(&mut self, _grab: bool) {}
    /// The host's screens (none when the backend has none or has not heard of them yet).
    /// `wait`: the first read at start gives the event loop a few turns to name them; a later
    /// read (when the game asks for its modes) does not wait.
    fn screens(&mut self, _wait: bool) -> Vec<Screen> {
        Vec::new()
    }
    /// Whether this backend can report screens at all (a headless one cannot).
    fn reports_screens(&self) -> bool {
        false
    }
    /// The refresh rate of the monitor the window is on, in millihertz, when known.
    fn refresh_millihz(&mut self) -> Option<u32> {
        None
    }
    /// The multiplier on physical pointer motion (raw motion while grabbed). Only physical motion
    /// is scaled: scripted and pad events never pass through the backend.
    fn set_mouse_gain(&mut self, _gain: f64) {}
    /// See [`take_raw_motion`].
    fn take_raw_motion(&mut self) -> f64 {
        0.0
    }
}

/// Whether the pointer is grabbed: the game wants it and the window has focus, and, when not
/// grabbed already, the pointer is inside the client area or has just clicked there (so focus
/// coming back over a windowed host's title bar never grabs it and the window stays draggable).
pub fn want_grab(wanted: bool, focused: bool, inside: bool, clicked_inside: bool, grabbed: bool) -> bool {
    wanted && focused && (grabbed || inside || clicked_inside)
}

/// Adds `d * gain` to the sub-pixel rest `rest` and takes out its whole-pixel part (truncated
/// toward zero), if any. The rest carries over, so no motion is lost to rounding at any gain,
/// and a gain change applies from the next sample on.
pub fn scale_motion(rest: &mut (f64, f64), d: (f64, f64), gain: f64) -> Option<(i32, i32)> {
    rest.0 += d.0 * gain;
    rest.1 += d.1 * gain;
    let (ix, iy) = (rest.0.trunc(), rest.1.trunc());
    if ix == 0.0 && iy == 0.0 {
        return None;
    }
    rest.0 -= ix;
    rest.1 -= iy;
    Some((ix as i32, iy as i32))
}

/// The desktop the guest sees when no screen is known (headless runs, a failed read).
pub const DEFAULT_DESKTOP: (u32, u32) = (1920, 1080);

/// The smallest mode offered (the game's own floor).
const MIN_MODE: (u32, u32) = (640, 480);

/// The largest side a mode may have: the renderer's texture limit (wgpu's default, 8192).
const MAX_SIDE: u32 = 8192;

/// Common display sizes: 4:3, 5:4, 16:10, 16:9, 21:9 and 32:9, with handheld and laptop panels.
/// A desktop's list holds those that fit (see [`modes_for`]).
pub const COMMON_MODES: &[(u32, u32)] = &[
    (640, 480),
    (800, 600),
    (1024, 768),
    (1152, 864),
    (1280, 960),
    (1400, 1050),
    (1600, 1200),
    (2048, 1536),
    (1280, 1024),
    (1280, 800),
    (1440, 900),
    (1680, 1050),
    (1920, 1200),
    (2560, 1600),
    (2880, 1800),
    (3840, 2400),
    (1280, 720),
    (1366, 768),
    (1600, 900),
    (1920, 1080),
    (2560, 1440),
    (3200, 1800),
    (3840, 2160),
    (5120, 2880),
    (7680, 4320),
    (2560, 1080),
    (3440, 1440),
    (3840, 1600),
    (5120, 2160),
    (3840, 1080),
    (5120, 1440),
];

/// One real screen of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    /// Its size in pixels.
    pub size: (u32, u32),
    /// The video modes it reports (sizes only; may be empty).
    pub modes: Vec<(u32, u32)>,
    /// The game's window is on this screen.
    pub holds_window: bool,
}

impl Screen {
    pub fn new(name: &str, size: (u32, u32)) -> Self {
        Self { name: name.to_owned(), size, modes: Vec::new(), holds_window: false }
    }
}

/// Where the desktop size came from (logged and sent as telemetry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopSource {
    /// `RS3_DESKTOP` / `--desktop`.
    Asked,
    /// The screen the game's window is on.
    WindowScreen,
    LargestScreen,
    /// The default, and why.
    Default(&'static str),
}

impl DesktopSource {
    pub fn label(self) -> String {
        match self {
            Self::Asked => "asked for".into(),
            Self::WindowScreen => "window screen".into(),
            Self::LargestScreen => "largest screen".into(),
            Self::Default(why) => format!("default ({why})"),
        }
    }
}

/// The desktop for these screens and where it came from: the size of the screen the window is
/// on, else the largest screen (by area), else the default. `backend_has_screens` says whether
/// the backend can report screens at all (a headless one cannot), for the reason of a default.
pub fn desktop_for(screens: &[Screen], backend_has_screens: bool) -> ((u32, u32), DesktopSource) {
    if let Some(s) = screens.iter().find(|s| s.holds_window) {
        return (s.size, DesktopSource::WindowScreen);
    }
    let largest = screens.iter().max_by_key(|s| u64::from(s.size.0) * u64::from(s.size.1));
    match largest {
        Some(s) => (s.size, DesktopSource::LargestScreen),
        None if backend_has_screens => (DEFAULT_DESKTOP, DesktopSource::Default("no screen reported")),
        None => (DEFAULT_DESKTOP, DesktopSource::Default("backend has no screens")),
    }
}

/// The display modes these screens offer: the common sizes that fit, every mode a screen
/// reports (at least 640x480) and each screen's own size, within the cap (the largest screen in
/// each direction, never less than 1920x1080 nor more than 8192), unique and sorted by width then height.
pub fn modes_for(screens: &[Screen]) -> Vec<(u32, u32)> {
    let cap = screens.iter().fold(DEFAULT_DESKTOP, |c, s| (c.0.max(s.size.0), c.1.max(s.size.1)));
    let cap = (cap.0.min(MAX_SIDE), cap.1.min(MAX_SIDE));
    let fits = |m: &(u32, u32)| m.0 >= MIN_MODE.0 && m.1 >= MIN_MODE.1 && m.0 <= cap.0 && m.1 <= cap.1;
    let mut modes: Vec<(u32, u32)> = COMMON_MODES.iter().copied().filter(fits).collect();
    for s in screens {
        modes.extend(s.modes.iter().copied().filter(fits));
        if fits(&s.size) {
            modes.push(s.size);
        }
    }
    modes.sort_unstable();
    modes.dedup();
    modes
}

/// The desktop size the guest sees.
pub fn desktop(m: &Machine) -> (u32, u32) {
    crate::state(m).window.desktop
}

/// Sets the desktop size the guest sees (before the game asks for display modes).
pub fn set_desktop(m: &mut Machine, desktop: (u32, u32)) {
    crate::state_mut(m).window.set_asked_desktop(desktop);
}

/// Sets the host window's size, as the player does at its border.
pub fn set_host_size(m: &mut Machine, (w, h): (u32, u32)) {
    crate::state_mut(m).window.backend.set_size(w, h);
}

/// The one place the game's questions about the display share: while no screen is known, asks
/// the backend again (the host window exists by the time the game asks for its modes). A
/// screen found now sets the desktop and the list; so does the window's own screen, once it is
/// known. The answer is kept for the run after that.
pub fn refresh_display(m: &mut Machine) {
    let w = &mut crate::state_mut(m).window;
    if !w.display_final && w.late_reads < 64 {
        w.read_screens(false, true);
    }
}

/// The display report made since the last call (at start, on a late find, or on `set_desktop`).
pub fn take_display_report(m: &mut Machine) -> Option<DisplayReport> {
    crate::state_mut(m).window.display_report.take()
}

/// What the game was told about the display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayReport {
    /// Found after the start read (the game's window existed by then).
    pub late: bool,
    pub screens: Vec<Screen>,
    pub desktop: (u32, u32),
    pub source: DesktopSource,
    /// How many display modes the game gets.
    pub modes: usize,
}

impl DisplayReport {
    /// The log line (after `[display] `): each screen, the desktop and its source.
    pub fn line(&self) -> String {
        let screens = self
            .screens
            .iter()
            .map(|s| format!("{} {}x{}{}", s.name, s.size.0, s.size.1, if s.holds_window { " (window)" } else { "" }))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "desktop {}x{} [{}], {} display modes, screens: {}{}",
            self.desktop.0,
            self.desktop.1,
            self.source.label(),
            self.modes,
            if screens.is_empty() { "none".to_owned() } else { screens },
            if self.late { " (found late)" } else { "" },
        )
    }
}

/// The display modes the guest may pick (see [`modes_for`]).
pub fn display_modes(m: &Machine) -> Vec<(u32, u32)> {
    crate::state(m).window.modes.clone()
}

#[derive(Debug, Clone)]
pub(crate) struct WndClass {
    pub wndproc: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Wnd {
    pub class: String,
    pub wndproc: u32,
    pub style: u32,
    pub ex_style: u32,
    pub parent: u32,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub visible: bool,
    pub title: String,
    pub id: u32,
    pub instance: u32,
    pub user_data: u32,
    /// `cbWndExtra` bytes, by offset.
    pub extra: BTreeMap<i32, u32>,
    /// `SetProp` values by lowercase name.
    pub props: BTreeMap<String, u32>,
}

/// A queued message (`MSG` without the time field, which is filled when read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Msg {
    pub hwnd: u32,
    pub msg: u32,
    pub wparam: u32,
    pub lparam: u32,
}

/// Keyboard and mouse state, read by DirectInput.
#[derive(Debug, Clone)]
pub struct InputState {
    /// Key state by scan code (0x80 = down).
    pub keys: [u8; 256],
    /// Key state by virtual-key code (for `GetKeyState`).
    pub vk: [bool; 256],
    pub mouse_x: i32,
    pub mouse_y: i32,
    /// Mouse movement not yet read by DirectInput.
    pub mouse_dx: i32,
    pub mouse_dy: i32,
    pub wheel: i32,
    /// 0 left, 1 right, 2 middle.
    /// Left, right, middle, then the two side buttons (`XBUTTON1`, `XBUTTON2`).
    pub buttons: [bool; 5],
    /// Buffered keyboard events for DirectInput: (scan, down).
    pub key_events: VecDeque<(u16, bool)>,
    /// Buffered mouse events for DirectInput: (`DIMOFS_*` offset, data): relative axis
    /// movement, or 0x80/0 for a button.
    pub mouse_events: VecDeque<(u32, u32)>,
    pub shift: bool,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            keys: [0; 256],
            vk: [false; 256],
            mouse_x: 0,
            mouse_y: 0,
            mouse_dx: 0,
            mouse_dy: 0,
            wheel: 0,
            buttons: [false; 5],
            key_events: VecDeque::new(),
            mouse_events: VecDeque::new(),
            shift: false,
        }
    }
}

/// Window manager state (lives in [`crate::WinState`]).
pub struct WindowSys {
    pub(crate) backend: Box<dyn WindowBackend>,
    /// The desktop the guest sees (its size).
    pub(crate) desktop: (u32, u32),
    /// The display modes the guest may pick (see [`modes_for`]).
    pub(crate) modes: Vec<(u32, u32)>,
    /// Where `desktop` came from.
    pub(crate) desktop_source: DesktopSource,
    /// The host's screens, as last read.
    pub(crate) screens: Vec<Screen>,
    /// The answer is settled for the run (the window's screen is known, the host has no screens,
    /// or a desktop was asked for); until then each question about the display reads again.
    display_final: bool,
    late_reads: u32,
    /// A display report for the launcher's telemetry, not yet taken.
    display_report: Option<DisplayReport>,
    pub(crate) classes: HashMap<String, WndClass>,
    pub(crate) atoms: HashMap<u32, String>,
    /// `RegisterWindowMessage` ids by lowercase name.
    pub(crate) messages: HashMap<String, u32>,
    pub(crate) windows: BTreeMap<u32, Wnd>,
    pub(crate) next_hwnd: u32,
    /// The window backed by the host window.
    pub(crate) main: Option<u32>,
    pub(crate) host_created: bool,
    pub(crate) queue: VecDeque<Msg>,
    /// Events pushed by scripts and tests, delivered at the next pump.
    pub(crate) pending: VecDeque<HostEvent>,
    pub(crate) quit: Option<u32>,
    pub(crate) focus: u32,
    /// The host window has the focus (until told otherwise).
    host_focus: bool,
    /// It was lost since [`take_focus`].
    focus_lost: bool,
    /// The active (foreground) window, 0 before any is activated.
    pub(crate) active: u32,
    /// The game has confined the cursor (`ClipCursor`): the host pointer is grabbed.
    pub(crate) grabbed: bool,
    /// The host window is minimized (nothing to present to).
    pub(crate) minimized: bool,
    /// Messages posted to threads other than the window (main) thread, by thread id.
    pub(crate) thread_queues: HashMap<u32, VecDeque<Msg>>,
    pub(crate) capture: u32,
    pub(crate) cursor_count: i32,
    pub input: InputState,
    /// Telemetry: messages delivered through `PeekMessage`/`GetMessage`.
    pub messages_pumped: u64,
    /// The keys of the host's own functions ([`set_window_keys`]).
    keys: WindowKeys,
    /// The screenshot key was pressed: the host saves one (the game still gets the key).
    pub(crate) screenshot_requested: bool,
    /// The panel key was pressed: the host toggles its dev overlay (the game never sees the key).
    pub(crate) overlay_requested: bool,
    /// It was pressed with Shift: the host toggles its FPS counter.
    counter_requested: bool,
    /// These two keys are held: auto-repeat key-downs are not new presses.
    screenshot_held: bool,
    panel_held: bool,
    /// The left and the right Shift are held, whether the game or the host took the press.
    shift_held: [bool; 2],
    /// The keys (with their scan codes) and mouse buttons of the host window that the game holds:
    /// it gets their releases when the window loses the focus ([`WindowSys::release_held`]).
    window_keys: Vec<(u8, u16)>,
    window_buttons: [bool; 5],
    /// The scan codes of the window's keys whose release was given out when the focus went: the
    /// real one, if it still comes, is not given again.
    released_early: Vec<u16>,
    /// See [`set_menu_cancel`].
    menu_cancel: Option<(u8, u16)>,
    /// The scan code of the Shift to record as released after the next event
    /// ([`WindowSys::log_taken_shift`]).
    shift_to_log: Option<u16>,
    /// Every event delivered, while recording (sessions write it as a replayable script).
    pub(crate) input_log: Option<Vec<HostEvent>>,
    /// Keys the host takes before the game ([`set_claimed_keys`]).
    claimed_keys: [bool; 256],
    /// While set, the host takes every key and character ([`set_text_capture`]).
    text_capture: bool,
    /// Keys whose press the host took, with their scan codes (the two Shifts are one key code):
    /// their release is the host's too.
    claimed_down: Vec<(u8, u16)>,
    /// The claimed events not yet taken ([`take_claimed`]).
    claimed: Vec<HostEvent>,
    /// The multiplier on physical pointer motion (see [`set_mouse_gain`]).
    pub(crate) mouse_gain: f64,
}

impl std::fmt::Debug for WindowSys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowSys")
            .field("windows", &self.windows.len())
            .field("queue", &self.queue.len())
            .finish()
    }
}

pub(crate) const HWND_BASE: u32 = 0x0001_0060;

impl WindowSys {
    pub fn new(backend: Box<dyn WindowBackend>) -> Self {
        Self {
            backend,
            desktop: DEFAULT_DESKTOP,
            modes: modes_for(&[]),
            desktop_source: DesktopSource::Default("no screen reported"),
            screens: Vec::new(),
            display_final: false,
            late_reads: 0,
            display_report: None,
            classes: HashMap::new(),
            atoms: HashMap::new(),
            messages: HashMap::new(),
            windows: BTreeMap::new(),
            next_hwnd: HWND_BASE,
            main: None,
            host_created: false,
            queue: VecDeque::new(),
            pending: VecDeque::new(),
            quit: None,
            focus: 0,
            host_focus: true,
            focus_lost: false,
            active: 0,
            grabbed: false,
            minimized: false,
            thread_queues: HashMap::new(),
            capture: 0,
            cursor_count: 0,
            input: InputState::default(),
            messages_pumped: 0,
            keys: WindowKeys::default(),
            screenshot_requested: false,
            overlay_requested: false,
            counter_requested: false,
            screenshot_held: false,
            panel_held: false,
            shift_held: [false; 2],
            window_keys: Vec::new(),
            window_buttons: [false; 5],
            released_early: Vec::new(),
            menu_cancel: None,
            shift_to_log: None,
            input_log: None,
            claimed_keys: [false; 256],
            text_capture: false,
            claimed_down: Vec::new(),
            claimed: Vec::new(),
            mouse_gain: 1.0,
        }
    }

    /// Swaps in the host backend and reads its screens (the first read waits a few event-loop
    /// turns for them): the desktop and the modes follow, and the start report is made.
    pub(crate) fn set_backend(&mut self, backend: Box<dyn WindowBackend>) {
        self.backend = backend;
        self.display_final = false;
        self.late_reads = 0;
        self.read_screens(true, false);
    }

    /// Reads the host's screens and sets the desktop and the mode list from them. A late read
    /// (the game is asking) that finds no screen changes nothing. One log line and a report for
    /// the telemetry are made at start and whenever the answer changes.
    pub(crate) fn read_screens(&mut self, wait: bool, late: bool) {
        let mut screens = self.backend.screens(wait);
        // One that says 0x0 is waking up: as good as none.
        screens.retain(|s| screen_size([s.size]).is_some());
        if late {
            self.late_reads += 1;
            if screens.is_empty() {
                return;
            }
        }
        let (desktop, source) = desktop_for(&screens, self.backend.reports_screens());
        let modes = modes_for(&screens);
        let changed = !late || (desktop, source, &modes) != (self.desktop, self.desktop_source, &self.modes);
        // Settled once the window's own screen is known (the window does not exist at the start
        // read), or the host has no screens to tell.
        self.display_final = screens.iter().any(|s| s.holds_window) || !self.backend.reports_screens();
        (self.desktop, self.desktop_source, self.modes, self.screens) = (desktop, source, modes, screens);
        if changed {
            self.report_display(late);
        }
    }

    /// The display line and the report for the launcher.
    fn report_display(&mut self, late: bool) {
        let report = DisplayReport {
            late,
            screens: self.screens.clone(),
            desktop: self.desktop,
            source: self.desktop_source,
            modes: self.modes.len(),
        };
        eprintln!("[display] {}", report.line());
        self.display_report = Some(report);
    }

    /// Sets the desktop the game was asked to see (`RS3_DESKTOP`): the modes are those of a
    /// screen of that size, and the answer is kept.
    pub(crate) fn set_asked_desktop(&mut self, desktop: (u32, u32)) {
        self.screens = vec![Screen::new("asked", desktop)];
        self.desktop = desktop;
        self.desktop_source = DesktopSource::Asked;
        self.modes = modes_for(&self.screens);
        self.display_final = true;
        self.report_display(false);
    }

    /// Whether the host takes `e` before the game. The keys of the panel and of the screenshot are never
    /// claimed: they keep their own handling. A release goes where its press went: to the game for a key the game holds,
    /// to the host for a key whose press the host took.
    ///
    /// With Num Lock off (or Shift held) a numpad key comes as the navigation key it types with the
    /// numpad's own non-extended scan code (NumPad8 as Up, scan 0x48). When that numpad key is
    /// claimed (or its press was taken), the event is taken by its scan code and handed over as the
    /// numpad key (`e` is rewritten), so a claimed numpad key works the same with Num Lock on or
    /// off. The real navigation keys have extended scan codes and keep their meaning.
    fn claims(&mut self, e: &mut HostEvent) -> bool {
        let HostEvent::Key { vk, scan, down } = *e else {
            return matches!(e, HostEvent::Char(_)) && self.text_capture;
        };
        if fresh::is(self.keys.panel, vk, scan) || fresh::is(self.keys.screenshot, vk, scan) {
            return false;
        }
        // A release of a key the game holds is the game's, whatever is claimed now. The scan code
        // tells, not the key code: the game may hold one Shift and the host the other, or both.
        if !down && self.input.keys[usize::from(dik(scan))] != 0 {
            return false;
        }
        let target = numpad_vk(scan)
            .filter(|&n| {
                self.claimed_keys[usize::from(n)]
                    || (!down && self.claimed_down.contains(&(n, scan)))
            })
            .unwrap_or(vk);
        let held = self.claimed_down.len();
        self.claimed_down.retain(|&k| k != (target, scan));
        let mut take = self.text_capture || self.claimed_keys[usize::from(target)];
        if !down {
            take |= self.claimed_down.len() < held;
        } else if take {
            self.claimed_down.push((target, scan));
        }
        if take {
            *e = HostEvent::Key { vk: target, scan, down };
        }
        take
    }

    /// The host's own keys, each once per press: the dev overlay's, with Shift the FPS counter's, and
    /// the screenshot's. Sees every event in order, before anyone takes it.
    fn host_keys(&mut self, e: &HostEvent) {
        match *e {
            HostEvent::Key {
                vk: VK_SHIFT,
                scan,
                down,
            } => self.shift_held[usize::from(scan == SCAN_RSHIFT)] = down,
            HostEvent::Key { vk, scan, down } if fresh::is(self.keys.panel, vk, scan) => {
                if down && !self.panel_held {
                    if self.shift_held.contains(&true) {
                        self.counter_requested = true;
                        self.log_taken_shift();
                    } else {
                        self.overlay_requested = true;
                    }
                }
                self.panel_held = down;
            }
            HostEvent::Key { vk, scan, down } if fresh::is(self.keys.screenshot, vk, scan) => {
                if down && !self.screenshot_held {
                    self.screenshot_requested = true;
                }
                self.screenshot_held = down;
            }
            // The releases of what is held now may never come, so the next press is a new one. A
            // key kept down over the change is none: `FreshKeys` drops its repeats.
            HostEvent::Focus(false) => {
                self.shift_held = [false; 2];
                (self.panel_held, self.screenshot_held) = (false, false);
            }
            _ => {}
        }
    }

    /// The recorded input holds only what the game got. When the host took the Shift before the panel's
    /// key, a press and release of it are recorded around that key, or the replay would toggle the dev
    /// overlay.
    fn log_taken_shift(&mut self) {
        if self.input.vk[usize::from(VK_SHIFT)] {
            return; // the game's own Shift is in the record
        }
        let shift = self.claimed_down.iter().find(|k| k.0 == VK_SHIFT);
        if let (Some(log), Some(&(_, scan))) = (&mut self.input_log, shift) {
            log.push(HostEvent::Key {
                vk: VK_SHIFT,
                scan,
                down: true,
            });
            self.shift_to_log = Some(scan);
        }
    }

    /// Pulls native and scripted events into the queue and the input state.
    pub(crate) fn pump(&mut self) {
        let mut events: Vec<(HostEvent, bool)> =
            self.pending.drain(..).map(|e| (e, false)).collect();
        events.extend(self.backend.pump().into_iter().map(|e| (e, true)));
        // Events are judged in order, each after the ones before it were delivered.
        for (mut e, from_window) in events {
            self.host_keys(&e);
            if from_window && self.already_released(&e) {
                continue;
            }
            if self.claims(&mut e) {
                self.claimed.push(e);
                continue;
            }
            match e {
                HostEvent::Focus(false) => self.release_held(),
                HostEvent::Key { vk, scan, down } if from_window && !fresh::is(self.keys.panel, vk, scan) => {
                    self.window_keys.retain(|&k| k != (vk, scan));
                    if down {
                        self.window_keys.push((vk, scan));
                    }
                }
                HostEvent::MouseButton { button, down } if from_window => {
                    self.window_buttons[usize::from(button.min(4))] = down;
                }
                _ => {}
            }
            self.give(e);
        }
    }

    /// Whether `e` is the release of a key that [`Self::release_held`] released before it.
    fn already_released(&mut self, e: &HostEvent) -> bool {
        let HostEvent::Key { scan, down, .. } = *e else {
            return false;
        };
        let known = self.released_early.len();
        self.released_early.retain(|&s| s != scan);
        !down && self.released_early.len() < known
    }

    /// Records an event of the game and delivers it.
    fn give(&mut self, e: HostEvent) {
        if let Some(log) = &mut self.input_log {
            log.push(e);
            if let Some(scan) = self.shift_to_log.take() {
                log.push(HostEvent::Key {
                    vk: VK_SHIFT,
                    scan,
                    down: false,
                });
            }
        }
        self.deliver(e);
    }

    /// The window loses the focus: not every window system tells about the releases that follow,
    /// so the game and the host get the release of all they hold of the window's keys and buttons
    /// now. What a pad or a script holds is its own to release.
    fn release_held(&mut self) {
        if let Some((vk, scan)) = self.menu_cancel {
            for down in [true, false] {
                self.give(HostEvent::Key { vk, scan, down });
            }
        }
        for (vk, scan) in std::mem::take(&mut self.window_keys) {
            self.released_early.push(scan);
            self.give(HostEvent::Key {
                vk,
                scan,
                down: false,
            });
        }
        for button in 0..5u8 {
            if std::mem::take(&mut self.window_buttons[usize::from(button)]) {
                self.give(HostEvent::MouseButton {
                    button,
                    down: false,
                });
            }
        }
        for (vk, scan) in std::mem::take(&mut self.claimed_down) {
            self.released_early.push(scan);
            self.claimed.push(HostEvent::Key {
                vk,
                scan,
                down: false,
            });
        }
    }

    fn post(&mut self, msg: u32, wparam: u32, lparam: u32) {
        if let Some(hwnd) = self.main {
            self.queue.push_back(Msg {
                hwnd,
                msg,
                wparam,
                lparam,
            });
        }
    }

    /// The player closed the window, and the game has not taken the message yet.
    pub(crate) fn wants_close(&self) -> bool {
        self.queue.iter().any(|q| q.msg == WM_CLOSE && Some(q.hwnd) == self.main)
    }

    fn mouse_keys(&self) -> u32 {
        let mut mk = 0;
        if self.input.buttons[0] {
            mk |= 0x1;
        }
        if self.input.buttons[1] {
            mk |= 0x2;
        }
        if self.input.shift {
            mk |= 0x4;
        }
        if self.input.buttons[2] {
            mk |= 0x10;
        }
        if self.input.buttons[3] {
            mk |= 0x20; // MK_XBUTTON1
        }
        if self.input.buttons[4] {
            mk |= 0x40; // MK_XBUTTON2
        }
        mk
    }

    fn deliver(&mut self, e: HostEvent) {
        let xy = |x: i32, y: i32| ((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF);
        match e {
            // The host's alone: see `host_keys`.
            HostEvent::Key { vk, scan, .. } if fresh::is(self.keys.panel, vk, scan) => {}
            HostEvent::Key { vk, scan, down } => {
                self.input.keys[usize::from(dik(scan))] = if down { 0x80 } else { 0 };
                self.input.key_events.push_back((scan, down));
                // One key code for two Shifts: it is down while either is.
                let held = down
                    || (vk == VK_SHIFT
                        && [SCAN_LSHIFT, SCAN_RSHIFT].iter().any(|&s| self.input.keys[usize::from(dik(s))] != 0));
                self.input.vk[usize::from(vk)] = held;
                if vk == VK_SHIFT {
                    self.input.shift = held;
                }
                let extended = if scan & 0x100 != 0 { 1 << 24 } else { 0 };
                let lparam = 1
                    | (u32::from(scan & 0xFF) << 16)
                    | extended
                    | if down { 0 } else { 0xC000_0000 };
                self.post(if down { 0x100 } else { 0x101 }, u32::from(vk), lparam);
            }
            HostEvent::Char(c) => self.post(0x102, c as u32, 1),
            HostEvent::MouseDelta { dx, dy } => {
                let (x, y) = (self.input.mouse_x + dx, self.input.mouse_y + dy);
                self.deliver(HostEvent::MouseMove { x, y });
            }
            HostEvent::MouseMove { x, y } => {
                let (dx, dy) = (x - self.input.mouse_x, y - self.input.mouse_y);
                self.input.mouse_dx += dx;
                self.input.mouse_dy += dy;
                for (ofs, d) in [(0, dx), (4, dy)] {
                    if d != 0 {
                        self.input.mouse_events.push_back((ofs, d as u32));
                    }
                }
                self.input.mouse_x = x;
                self.input.mouse_y = y;
                let mk = self.mouse_keys();
                self.post(0x200, mk, xy(x, y));
            }
            HostEvent::MouseButton { button, down } => {
                let b = usize::from(button.min(4));
                self.input.buttons[b] = down;
                self.input
                    .mouse_events
                    .push_back((12 + b as u32, if down { 0x80 } else { 0 }));
                let msg = match (b, down) {
                    (0, true) => 0x201,
                    (0, false) => 0x202,
                    (1, true) => 0x204,
                    (1, false) => 0x205,
                    (2, true) => 0x207,
                    (2, false) => 0x208,
                    (_, true) => 0x20B,  // WM_XBUTTONDOWN
                    (_, false) => 0x20C, // WM_XBUTTONUP
                };
                // The side buttons name which one in the high word of wParam.
                let which = if b >= 3 { (b as u32 - 2) << 16 } else { 0 };
                let (mk, p) = (
                    self.mouse_keys() | which,
                    xy(self.input.mouse_x, self.input.mouse_y),
                );
                self.post(msg, mk, p);
                // The game knows no side button. It has names for their key codes though (5 and 6), so
                // they come as keys too, and as held ones: it lets go of a key that is not.
                let vk = b + 2; // VK_XBUTTON1, VK_XBUTTON2
                // One that was released when the focus went does not come up a second time.
                if b >= 3 && (down || self.input.vk[vk]) {
                    self.input.vk[vk] = down;
                    let (msg, l) = if down { (0x100, 1) } else { (0x101, 0xC000_0001) };
                    self.post(msg, vk as u32, l);
                }
            }
            HostEvent::Wheel(d) => {
                self.input.wheel += d;
                self.input.mouse_events.push_back((8, d as u32));
                let p = xy(self.input.mouse_x, self.input.mouse_y);
                self.post(0x20A, ((d as u32) << 16) | self.mouse_keys(), p);
            }
            HostEvent::Resize { w, h } => {
                // Windows tells of a restored window by its size alone.
                self.minimized = false;
                if let Some(wnd) = self.main.and_then(|m| self.windows.get_mut(&m)) {
                    wnd.w = w;
                    wnd.h = h;
                }
                self.post(0x05, 0, (h << 16) | (w & 0xFFFF));
            }
            HostEvent::Focus(on) => {
                self.host_focus = on;
                self.focus_lost |= !on;
                self.post(0x06, u32::from(on), 0); // WM_ACTIVATE
                self.post(0x1C, u32::from(on), 0); // WM_ACTIVATEAPP
                self.post(if on { 0x07 } else { 0x08 }, 0, 0); // WM_SETFOCUS / WM_KILLFOCUS
            }
            HostEvent::Minimized(min) => {
                self.minimized = min;
                let (w, h) = self.backend.client_size();
                let lparam = if min { 0 } else { (h << 16) | (w & 0xFFFF) };
                self.post(0x05, u32::from(min), lparam); // SIZE_MINIMIZED / SIZE_RESTORED
            }
            HostEvent::Close => self.post(WM_CLOSE, 0, 0),
        }
    }
}

/// Queues an event as if it came from the host window (scripts and tests).
pub fn push_event(m: &mut Machine, e: HostEvent) {
    crate::state_mut(m).window.pending.push_back(e);
}

/// The key that closes the game's open menu without an order: pressed for the game when the focus goes, before
/// what is held is released.
pub fn set_menu_cancel(m: &mut Machine, key: Option<(u8, u16)>) {
    crate::state_mut(m).window.menu_cancel = key;
}

/// Whether the host window has the focus, as far as its events told, and has not lost it since the
/// last call: it may be lost and back between two frames. True headless.
pub fn take_focus(m: &mut Machine) -> bool {
    let window = &mut crate::state_mut(m).window;
    !std::mem::take(&mut window.focus_lost) && window.host_focus
}

/// The host window's raw handles, once the game has created its window (None headless).
pub fn raw_handles(
    m: &Machine,
) -> Option<(
    raw_window_handle::RawWindowHandle,
    Option<raw_window_handle::RawDisplayHandle>,
)> {
    let b = &crate::state(m).window.backend;
    Some((b.window_handle()?, b.display_handle()))
}

/// Telemetry: every window as `hwnd class "title" style parent visible`, main window marked.
pub fn window_list(m: &Machine) -> Vec<String> {
    let ws = &crate::state(m).window;
    ws.windows
        .iter()
        .map(|(h, w)| {
            format!(
                "{h:#x} {} {:?} style={:#x} parent={:#x} visible={}{}",
                w.class,
                w.title,
                w.style,
                w.parent,
                w.visible,
                if ws.main == Some(*h) { " [main]" } else { "" }
            )
        })
        .collect()
}

/// The host window's real size (presents scale the back buffer into it).
pub fn host_size(m: &Machine) -> (u32, u32) {
    crate::state(m).window.backend.host_size()
}

/// What the host window covers (see [`WindowBackend::covers`]).
pub fn covers(m: &Machine) -> Option<Covers> {
    crate::state(m).window.backend.covers()
}

/// Whether the host window is minimized.
pub fn is_minimized(m: &Machine) -> bool {
    crate::state(m).window.minimized
}

/// The game window's client size (the main window's, else the backend's).
pub fn client_size(m: &Machine) -> (u32, u32) {
    let ws = &crate::state(m).window;
    ws.main
        .and_then(|h| ws.windows.get(&h))
        .map(|w| (w.w, w.h))
        .unwrap_or_else(|| ws.backend.client_size())
}

/// Runs the message loop once over everything queued (host-driven main loops); true when the
/// guest posted WM_QUIT.
pub fn dispatch_pending(m: &mut Machine) -> Result<bool, x86_jit::ExecError> {
    crate::user32::pump_and_dispatch(m)
}

/// How far the mouse itself moved since the last call, in its own counts (both ways added up,
/// before the gain). The pad's look, which reaches the game as mouse motion too, is not in it.
pub fn take_raw_motion(m: &mut Machine) -> f64 {
    crate::state_mut(m).window.backend.take_raw_motion()
}

const WM_CLOSE: u32 = 0x10;
const VK_SHIFT: u8 = 0x10;
/// The right Shift's scan code (the left one's is 0x2A).
const SCAN_LSHIFT: u16 = 0x2A;
const SCAN_RSHIFT: u16 = 0x36;

/// Sets the multiplier on physical pointer motion (the look or menu-cursor sensitivity); the
/// backend applies it before its sub-pixel accumulation. Pad and scripted events are unscaled.
pub fn set_mouse_gain(m: &mut Machine, gain: f64) {
    let w = &mut crate::state_mut(m).window;
    w.mouse_gain = gain;
    w.backend.set_mouse_gain(gain);
}

/// The monitor's refresh rate in millihertz, when the window backend knows it.
pub fn monitor_refresh_millihz(m: &mut Machine) -> Option<u32> {
    crate::state_mut(m).window.backend.refresh_millihz()
}

/// The multiplier on physical pointer motion last set (1.0 until then).
pub fn mouse_gain(m: &Machine) -> f64 {
    crate::state(m).window.mouse_gain
}

/// Records every input event delivered from now on (`on`), or stops (dropping the log).
pub fn set_input_log(m: &mut Machine, on: bool) {
    crate::state_mut(m).window.input_log = on.then(Vec::new);
}

/// The events recorded since the last call (empty when not recording, or before install).
pub fn take_input_log(m: &mut Machine) -> Vec<HostEvent> {
    let Some(st) = m.ext_mut::<crate::WinState>() else {
        return Vec::new();
    };
    st.window
        .input_log
        .as_mut()
        .map(std::mem::take)
        .unwrap_or_default()
}

/// Gives the host's own functions their keys. The backend of a real window gets the same ones when it is
/// made ([`WinitBackend::with_options`]): it takes the full-screen key itself.
pub fn set_window_keys(m: &mut Machine, keys: WindowKeys) {
    crate::state_mut(m).window.keys = keys;
}

/// The keys the host takes before the game sees them, from now on (an empty list clears them).
/// Claimed events are not delivered to the game and not recorded in the input log; read them with
/// [`take_claimed`]. The keys of the panel and of the screenshot cannot be claimed. Events pushed by a script are judged like the
/// window's own. A claimed numpad key is also taken in its Num Lock off form (the navigation key
/// with the numpad's scan code) and handed over as the numpad key.
pub fn set_claimed_keys(m: &mut Machine, vks: &[u8]) {
    let w = &mut crate::state_mut(m).window;
    w.claimed_keys = [false; 256];
    for vk in vks {
        w.claimed_keys[usize::from(*vk)] = true;
    }
}

/// While on, the host takes every key and character event (a text box of the host is open).
pub fn set_text_capture(m: &mut Machine, on: bool) {
    crate::state_mut(m).window.text_capture = on;
}

/// The claimed key and character events since the last call, in order.
pub fn take_claimed(m: &mut Machine) -> Vec<HostEvent> {
    match m.ext_mut::<crate::WinState>() {
        Some(st) => std::mem::take(&mut st.window.claimed),
        None => Vec::new(),
    }
}

/// Whether the key of the host's dev overlay (without Shift) was pressed since the last call.
pub fn take_overlay_toggle(m: &mut Machine) -> bool {
    std::mem::take(&mut crate::state_mut(m).window.overlay_requested)
}

/// Whether that key was pressed with Shift (the host's FPS counter) since the last call.
pub fn take_counter_toggle(m: &mut Machine) -> bool {
    std::mem::take(&mut crate::state_mut(m).window.counter_requested)
}

/// Whether the host's screenshot key was pressed since the last call.
pub fn take_screenshot_request(m: &mut Machine) -> bool {
    std::mem::take(&mut crate::state_mut(m).window.screenshot_requested)
}

/// Input state for DirectInput, after pumping pending events.
pub fn pump_input(m: &mut Machine) {
    crate::state_mut(m).window.pump();
}

/// The numpad key (as with Num Lock on) of a non-extended numpad scan code: 0-9 and the decimal
/// point. The extended codes (0x100 set) are the separate navigation keys.
fn numpad_vk(scan: u16) -> Option<u8> {
    Some(match scan {
        0x47 => 0x67,
        0x48 => 0x68,
        0x49 => 0x69,
        0x4B => 0x64,
        0x4C => 0x65,
        0x4D => 0x66,
        0x4F => 0x61,
        0x50 => 0x62,
        0x51 => 0x63,
        0x52 => 0x60,
        0x53 => 0x6E,
        _ => return None,
    })
}

/// The DirectInput key code of a scan code (extended keys, 0x100, set the high bit).
pub(crate) fn dik(scan: u16) -> u8 {
    (scan & 0x7F) as u8 | if scan & 0x100 != 0 { 0x80 } else { 0 }
}
