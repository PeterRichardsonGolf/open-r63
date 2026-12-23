//! `--pads`: every pad that SDL lists, whether it opens, and how often it reports. `--steam` shows
//! the same beside the mouse and key events.

use std::ffi::{CStr, CString, c_char};
use std::io::Write;
use std::time::Instant;

use rs3_pad::probe::PadIs;
use sdl3_sys::events as ev;
use sdl3_sys::gamepad as g;
use sdl3_sys::joystick as j;
use sdl3_sys::sensor::SDL_SENSOR_GYRO;

/// What Steam sets for a game that it starts, as far as it is about pads. Others may name the
/// player's account and are not read.
const STEAMS: [&str; 7] = [
    "SDL_GAMECONTROLLER_IGNORE_DEVICES",
    "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
    "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD",
    "SDL_JOYSTICK_HIDAPI",
    "SDL_JOYSTICK_HIDAPI_STEAM",
    "SteamGameId",
    "EnableConfiguratorSupport",
];

/// Lines with their time, to the console or to a file.
pub struct Log {
    start: Instant,
    to: Box<dyn Write>,
}

impl Log {
    pub fn new(to: Box<dyn Write>) -> Self {
        Self {
            start: Instant::now(),
            to,
        }
    }

    pub fn now(&self) -> f32 {
        self.start.elapsed().as_secs_f32()
    }

    /// The time of something that was seen earlier, maybe on another thread.
    #[cfg(windows)]
    pub fn at(&self, seen: Instant) -> f32 {
        seen.saturating_duration_since(self.start).as_secs_f32()
    }

    pub fn line(&mut self, text: &str) {
        self.line_at(self.now(), text);
    }

    pub fn line_at(&mut self, t: f32, text: &str) {
        // A full disk or a closed console is no reason to stop.
        let _ = writeln!(self.to, "{t:8.3} {text}");
    }

    pub fn flush(&mut self) {
        let _ = self.to.flush();
    }
}

struct Pad {
    id: j::SDL_JoystickID,
    raw: *mut g::SDL_Gamepad,
    /// Gyro reports, and SDL updates with something new in them, since the last count.
    gyro: u32,
    updates: u32,
    /// The same since the last [`Pads::take`].
    taken: (u32, u32),
    is: PadIs,
    state: String,
}

/// A pad's number, how it is, and its updates and gyro reports if it is or was open.
pub type Seen = (u32, PadIs, Option<(u32, u32)>);

pub struct Pads {
    pads: Vec<Pad>,
    /// Those that went since the last [`Pads::take`].
    gone: Vec<Seen>,
    opening: bool,
    /// Whether what is done with the pads is written down, and not only how often they report.
    moves: bool,
    counted: f32,
    sampled: f32,
    // SDL ends with it.
    _sdl: (sdl3::GamepadSubsystem, sdl3::Sdl),
}

fn text(p: *const c_char) -> String {
    if p.is_null() {
        return "(none)".into();
    }
    // SAFETY: SDL returns a NUL-terminated string that outlives this call.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn error() -> String {
    text(sdl3_sys::error::SDL_GetError())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

impl Pads {
    /// Starts SDL. For `--steam` the moves are written down, and the pads are only listed until
    /// [`Pads::open_all`]. `--pads` may run while somebody uses a pad for something else: it opens
    /// them at once and writes no moves.
    pub fn start(log: &mut Log, steam: bool) -> Result<Self, String> {
        for name in STEAMS {
            if let Ok(value) = std::env::var(name) {
                log.line(&format!("environment {name}={value}"));
            }
        }
        // The file says which pad is behind each virtual one.
        match std::env::var("SteamVirtualGamepadInfo").map(std::fs::read_to_string) {
            Ok(Ok(info)) => log.line(&format!("SteamVirtualGamepadInfo: {info:?}")),
            Ok(Err(e)) => log.line(&format!("SteamVirtualGamepadInfo cannot be read: {e}")),
            Err(_) => {}
        }
        // SDL leaves Steam's virtual pads out unless this is in the environment.
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1") };
        for (name, value) in [
            ("SDL_NO_SIGNAL_HANDLERS", "1"),
            ("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1"),
            ("SDL_JOYSTICK_HIDAPI_STEAM", "1"),
            // Steam hides the real pads with these.
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES", ""),
            ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", ""),
        ] {
            let (k, v) = (CString::new(name).unwrap(), CString::new(value).unwrap());
            // A plain hint loses to the environment, which is where Steam sets its own.
            // SAFETY: valid NUL-terminated strings, which SDL copies.
            let set = unsafe {
                sdl3_sys::hints::SDL_SetHintWithPriority(
                    k.as_ptr(),
                    v.as_ptr(),
                    sdl3_sys::hints::SDL_HINT_OVERRIDE,
                )
            };
            if !set {
                log.line(&format!("hint {name} not taken: {}", error()));
            }
        }
        let since = Instant::now();
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let init = ms(since);
        let gamepads = sdl.gamepad().map_err(|e| e.to_string())?;
        let mut n = 0;
        // SAFETY: `n` is a valid out pointer; the array is freed at once.
        unsafe { sdl3_sys::stdinc::SDL_free(j::SDL_GetJoysticks(&mut n).cast()) };
        log.line(&format!(
            "SDL {}: init {init:.1} ms, with its pads {:.1} ms; {n} pad(s) listed right after",
            sdl3_sys::version::SDL_GetVersion(),
            ms(since),
        ));
        let now = log.now();
        Ok(Self {
            pads: Vec::new(),
            gone: Vec::new(),
            opening: !steam,
            moves: steam,
            counted: now,
            sampled: now,
            _sdl: (gamepads, sdl),
        })
    }

    /// How every pad is, and what it did since the last time. One that went is told once.
    pub fn take(&mut self) -> Vec<Seen> {
        let mut all = std::mem::take(&mut self.gone);
        all.extend(self.pads.iter_mut().map(Pad::take));
        all
    }

    #[cfg(windows)]
    pub fn open_all(&mut self, log: &mut Log) {
        self.opening = true;
        for pad in self.pads.iter_mut().filter(|p| p.raw.is_null()) {
            pad.open(log);
        }
    }

    /// Takes SDL's events and writes them down. Call it often: a pad's reports are only fetched here.
    pub fn poll(&mut self, log: &mut Log) {
        let mut e = ev::SDL_Event::default();
        // SAFETY: `e` is a valid out pointer.
        while unsafe { ev::SDL_PollEvent(&mut e) } {
            self.event(&e, log);
        }
        let now = log.now();
        if self.moves && now - self.sampled >= 0.05 {
            self.sampled = now;
            for p in self.pads.iter_mut().filter(|p| !p.raw.is_null()) {
                let state = p.read();
                if state != p.state {
                    log.line(&format!("pad {} {state}", p.id.0));
                    p.state = state;
                }
            }
        }
        if now - self.counted >= 1.0 {
            for p in self.pads.iter_mut().filter(|p| !p.raw.is_null()) {
                log.line(&format!(
                    "pad {} per second: {:.0} gyro reports, {:.0} updates",
                    p.id.0,
                    p.gyro as f32 / (now - self.counted),
                    p.updates as f32 / (now - self.counted),
                ));
                (p.gyro, p.updates) = (0, 0);
            }
            self.counted = now;
        }
    }

    fn event(&mut self, e: &ev::SDL_Event, log: &mut Log) {
        // SAFETY: every event starts with its type.
        let kind = ev::SDL_EventType(unsafe { e.r#type });
        // SAFETY: in each arm below the field read is the one of that event type.
        unsafe {
            match kind {
                ev::SDL_EVENT_JOYSTICK_ADDED => {
                    let mut pad = Pad::new(e.jdevice.which, log);
                    if self.opening {
                        pad.open(log);
                    }
                    self.pads.push(pad);
                }
                ev::SDL_EVENT_JOYSTICK_REMOVED => {
                    let id = e.jdevice.which;
                    log.line(&format!("pad {} is gone", id.0));
                    for p in self.pads.iter_mut().filter(|p| p.id == id) {
                        let (id, _, reports) = p.take();
                        self.gone.push((id, PadIs::Gone, reports));
                    }
                    self.pads.retain(|p| p.id != id);
                }
                ev::SDL_EVENT_JOYSTICK_UPDATE_COMPLETE => {
                    self.with(e.jdevice.which, |p| {
                        p.updates += 1;
                        p.taken.0 += 1;
                    });
                }
                ev::SDL_EVENT_GAMEPAD_SENSOR_UPDATE => {
                    self.with(e.gsensor.which, |p| {
                        p.gyro += 1;
                        p.taken.1 += 1;
                    });
                }
                // The trackpads' clicks have a number only, no name.
                ev::SDL_EVENT_JOYSTICK_BUTTON_DOWN | ev::SDL_EVENT_JOYSTICK_BUTTON_UP
                    if self.moves =>
                {
                    let b = e.jbutton;
                    log.line(&format!(
                        "pad {} button {} {}",
                        b.which.0,
                        b.button,
                        updown(b.down)
                    ));
                }
                ev::SDL_EVENT_GAMEPAD_BUTTON_DOWN | ev::SDL_EVENT_GAMEPAD_BUTTON_UP
                    if self.moves =>
                {
                    let b = e.gbutton;
                    let name =
                        g::SDL_GetGamepadStringForButton(g::SDL_GamepadButton(b.button.into()));
                    log.line(&format!(
                        "pad {} {} {}",
                        b.which.0,
                        text(name),
                        updown(b.down)
                    ));
                }
                _ => {}
            }
        }
    }

    fn with(&mut self, id: j::SDL_JoystickID, f: impl FnOnce(&mut Pad)) {
        if let Some(p) = self.pads.iter_mut().find(|p| p.id == id) {
            f(p);
        }
    }
}

pub fn updown(down: bool) -> &'static str {
    if down { "down" } else { "up" }
}

impl Pad {
    fn new(id: j::SDL_JoystickID, log: &mut Log) -> Self {
        // SAFETY: plain queries by id.
        unsafe {
            log.line(&format!(
                "pad {} is there: {:04x}:{:04x} version {:04x}, {}, type {}, name {:?}, path {}",
                id.0,
                j::SDL_GetJoystickVendorForID(id),
                j::SDL_GetJoystickProductForID(id),
                j::SDL_GetJoystickProductVersionForID(id),
                if g::SDL_IsGamepad(id) {
                    "a gamepad"
                } else {
                    "NOT a gamepad for SDL"
                },
                text(g::SDL_GetGamepadStringForType(
                    g::SDL_GetRealGamepadTypeForID(id)
                )),
                text(j::SDL_GetJoystickNameForID(id)),
                text(j::SDL_GetJoystickPathForID(id)),
            ));
        }
        Self {
            id,
            raw: std::ptr::null_mut(),
            gyro: 0,
            updates: 0,
            taken: (0, 0),
            is: PadIs::Closed,
            state: String::new(),
        }
    }

    fn take(&mut self) -> Seen {
        let reports = std::mem::take(&mut self.taken);
        (self.id.0, self.is, (!self.raw.is_null()).then_some(reports))
    }

    fn open(&mut self, log: &mut Log) {
        let since = Instant::now();
        // SAFETY: SDL gave the id; the handle is closed when the pad is dropped.
        self.raw = unsafe { g::SDL_OpenGamepad(self.id) };
        let took = ms(since);
        if self.raw.is_null() {
            self.is = PadIs::Failed;
            return log.line(&format!("pad {} does not open: {}", self.id.0, error()));
        }
        self.is = PadIs::Open;
        // SAFETY: `raw` is live.
        unsafe {
            let gyro = g::SDL_SetGamepadSensorEnabled(self.raw, SDL_SENSOR_GYRO, true);
            log.line(&format!(
                "pad {} opened in {took:.1} ms: gyro {gyro}, {} trackpad(s), Steam's handle {:#x}",
                self.id.0,
                g::SDL_GetNumGamepadTouchpads(self.raw),
                // Not 0: this is Steam's virtual pad, whatever ids it shows.
                g::SDL_GetGamepadSteamHandle(self.raw),
            ));
        }
    }

    /// The sticks, the triggers and the trackpads.
    fn read(&self) -> String {
        let axis = |a| {
            // SAFETY: only called with `raw` live.
            f32::from(unsafe { g::SDL_GetGamepadAxis(self.raw, a) }) / 32767.0
        };
        let mut line = format!(
            "L({:+.1},{:+.1}) R({:+.1},{:+.1}) LT {:.1} RT {:.1}",
            axis(g::SDL_GAMEPAD_AXIS_LEFTX),
            axis(g::SDL_GAMEPAD_AXIS_LEFTY),
            axis(g::SDL_GAMEPAD_AXIS_RIGHTX),
            axis(g::SDL_GAMEPAD_AXIS_RIGHTY),
            axis(g::SDL_GAMEPAD_AXIS_LEFT_TRIGGER),
            axis(g::SDL_GAMEPAD_AXIS_RIGHT_TRIGGER),
        );
        // SAFETY: as above; the out pointers are valid locals, and pressure is not asked for.
        unsafe {
            for t in 0..g::SDL_GetNumGamepadTouchpads(self.raw) {
                let (mut down, mut x, mut y) = (false, 0.0_f32, 0.0_f32);
                let none = std::ptr::null_mut();
                g::SDL_GetGamepadTouchpadFinger(self.raw, t, 0, &mut down, &mut x, &mut y, none);
                if down {
                    line += &format!(" trackpad {t} ({x:.2},{y:.2})");
                }
            }
        }
        line
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `raw` is live and used by nobody else.
            unsafe { g::SDL_CloseGamepad(self.raw) };
        }
    }
}

/// The `--pads` probe.
pub fn run(secs: f32) {
    let mut log = Log::new(Box::new(std::io::stdout()));
    #[cfg(windows)]
    super::steam::describe(&mut log);
    let mut pads = match Pads::start(&mut log, false) {
        Ok(p) => p,
        Err(e) => return log.line(&format!("SDL does not start: {e}")),
    };
    let end = log.now() + secs;
    while log.now() < end {
        pads.poll(&mut log);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for (id, is, reports) in pads.take() {
        log.line(&format!(
            "pad {id} at the end: {is:?}, updates and gyro reports {reports:?}"
        ));
    }
    log.line("end");
    log.flush();
}
