//! The SDL3 reader: finds the pads through SDL, on every system, and reads one [`PadState`] per
//! frame from the one that drives the game ([`Pads`]). Steam Input is not needed: its virtual pad is
//! used only when no real pad that may be used can be opened.
//!
//! This layer holds no mapping logic; it only converts SDL's values to [`PadState`].

use std::time::{Duration, Instant};

use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button, Gamepad, GamepadType};
use sdl3::joystick::JoystickId;
use sdl3_sys::gamepad as sys;
use sdl3_sys::sensor::SDL_SENSOR_GYRO;

pub use crate::choose::Polled;
use crate::choose::{Echo, PadPin, Press, Seen, Use, choose, keep_own};
use crate::detect::{Kind, classify, kind_of};
use crate::layout::Btn;
use crate::mapper::{Move, PadState};
use crate::menu::{PadKind, PadNow};
use crate::trackpad::Touch;

/// Where [`MenuPads`] says which pads there are; the terminal when nothing else is set.
static SAY: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// Has [`MenuPads`] say it with this, from the first pad on.
pub fn say_with(say: fn(&str)) {
    let _ = SAY.set(say);
}

fn say(line: &str) {
    SAY.get().map_or_else(|| eprintln!("{line}"), |say| say(line));
}

pub struct SdlPad {
    // Keeps SDL initialised for the pad's lifetime. `None` for one of [`Pads`], which does that.
    _sdl: Option<sdl3::Sdl>,
    pad: Gamepad,
    pub name: String,
    pub kind: Kind,
    pub has_gyro: bool,
    pub touchpads: u16,
    /// SDL buttons to ours, the face buttons resolved by their printed label.
    buttons: Vec<(Button, Btn)>,
    /// The same by SDL's raw button number, for button events.
    raw: Vec<(i32, Btn)>,
    id: sdl3_sys::joystick::SDL_JoystickID,
    /// Report times (seconds, SDL's clock) seen since the last [`SdlPad::take_reports`], with
    /// whether each is a sensor update (a heartbeat).
    reports: Vec<(f64, bool)>,
    /// Button events that no [`PadState`] has had yet.
    edges: Vec<(Btn, bool, f64)>,
    /// The same for the sticks and the triggers, and where the sticks are by the events so far.
    moves: Vec<(f64, Move)>,
    sticks: [(f32, f32); 2],
    /// LT and the right stick at the last state.
    before: (f32, (f32, f32)),
    /// The pad's own keyboard/mouse ("lizard mode") held away from the desktop and the game
    /// while we read it; released with the pad. Empty for one of [`Pads`], which holds them all.
    pub lizard: crate::lizard::LizardGrab,
}

/// SDL's raw numbers for [`BUTTONS`], in the same order.
const RAW: [sys::SDL_GamepadButton; 18] = [
    sys::SDL_GAMEPAD_BUTTON_SOUTH,
    sys::SDL_GAMEPAD_BUTTON_EAST,
    sys::SDL_GAMEPAD_BUTTON_WEST,
    sys::SDL_GAMEPAD_BUTTON_NORTH,
    sys::SDL_GAMEPAD_BUTTON_BACK,
    sys::SDL_GAMEPAD_BUTTON_START,
    sys::SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,
    sys::SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER,
    sys::SDL_GAMEPAD_BUTTON_LEFT_STICK,
    sys::SDL_GAMEPAD_BUTTON_RIGHT_STICK,
    sys::SDL_GAMEPAD_BUTTON_DPAD_UP,
    sys::SDL_GAMEPAD_BUTTON_DPAD_DOWN,
    sys::SDL_GAMEPAD_BUTTON_DPAD_LEFT,
    sys::SDL_GAMEPAD_BUTTON_DPAD_RIGHT,
    sys::SDL_GAMEPAD_BUTTON_LEFT_PADDLE1,
    sys::SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1,
    sys::SDL_GAMEPAD_BUTTON_LEFT_PADDLE2,
    sys::SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2,
];

/// Our face button for the label SDL reports at a position (A, B, X, Y), else the position.
fn face(raw: *mut sys::SDL_Gamepad, pos: sys::SDL_GamepadButton, fallback: Btn) -> Btn {
    // SAFETY: `raw` is a live gamepad handle.
    let label = unsafe { sys::SDL_GetGamepadButtonLabel(raw, pos) };
    match label {
        sys::SDL_GAMEPAD_BUTTON_LABEL_A => Btn::South,
        sys::SDL_GAMEPAD_BUTTON_LABEL_B => Btn::East,
        sys::SDL_GAMEPAD_BUTTON_LABEL_X => Btn::West,
        sys::SDL_GAMEPAD_BUTTON_LABEL_Y => Btn::North,
        _ => fallback,
    }
}

const BUTTONS: [(Button, Btn); 18] = [
    (Button::South, Btn::South),
    (Button::East, Btn::East),
    (Button::West, Btn::West),
    (Button::North, Btn::North),
    (Button::Back, Btn::Back),
    (Button::Start, Btn::Start),
    (Button::LeftShoulder, Btn::LShoulder),
    (Button::RightShoulder, Btn::RShoulder),
    (Button::LeftStick, Btn::LStick),
    (Button::RightStick, Btn::RStick),
    (Button::DPadUp, Btn::DUp),
    (Button::DPadDown, Btn::DDown),
    (Button::DPadLeft, Btn::DLeft),
    (Button::DPadRight, Btn::DRight),
    (Button::LeftPaddle1, Btn::LGrip1),
    (Button::RightPaddle1, Btn::RGrip1),
    (Button::LeftPaddle2, Btn::LGrip2),
    (Button::RightPaddle2, Btn::RGrip2),
];

/// [`BUTTONS`] with the face buttons by the labels of this pad.
fn labelled(raw: *mut sys::SDL_Gamepad) -> Vec<(Button, Btn)> {
    let mut buttons = BUTTONS.to_vec();
    for (b, pos) in buttons.iter_mut().zip(RAW).take(4) {
        b.1 = face(raw, pos, b.1);
    }
    buttons
}

fn axis(pad: &Gamepad, a: Axis) -> f32 {
    (f32::from(pad.axis(a)) / 32767.0).clamp(-1.0, 1.0)
}

impl SdlPad {
    /// Opens the first real Steam Controller SDL sees. `Ok(None)`: none present (or only
    /// Steam's virtual pad, which is not the pad).
    pub fn open() -> Result<Option<Self>, String> {
        // Set before init. Without it the pad stops reporting when the game window loses
        // focus, which on a slower machine happens when another window is raised.
        sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let sub = sdl.gamepad().map_err(|e| e.to_string())?;
        let ids = sub.gamepads().map_err(|e| e.to_string())?;
        for id in ids {
            let (Some(v), Some(p)) = (sub.vendor_for_id(id), sub.product_for_id(id)) else {
                continue;
            };
            let Some(kind) = classify(v, p) else { continue };
            if kind == Kind::SteamVirtual {
                continue;
            }
            let mut pad = Self::of(&sub, id, kind)?;
            pad._sdl = Some(sdl);
            pad.lizard = crate::lizard::LizardGrab::grab();
            eprintln!(
                "[pad] lizard mode held off: {} input device(s) of the pad grabbed",
                pad.lizard.len()
            );
            return Ok(Some(pad));
        }
        Ok(None)
    }

    /// Opens one pad. `kind` is what its ids say.
    fn of(sub: &sdl3::GamepadSubsystem, id: JoystickId, kind: Kind) -> Result<Self, String> {
        let pad = sub.open(id).map_err(|e| e.to_string())?;
        let raw = pad.raw();
        // SAFETY: `raw` is the live handle `pad` owns.
        let has_gyro = unsafe { sys::SDL_GamepadHasSensor(raw, SDL_SENSOR_GYRO) };
        if has_gyro {
            // SAFETY: as above.
            unsafe { sys::SDL_SetGamepadSensorEnabled(raw, SDL_SENSOR_GYRO, true) };
        }
        // Another pad's touchpad is no trackpad: a thumb that rests on it must not open a rose.
        let touchpads = if kind.is_steam_controller() {
            pad.touchpads_count()
        } else {
            0
        };
        let buttons = labelled(raw);
        let raw_map = RAW.iter().zip(&buttons).map(|(r, b)| (r.0, b.1)).collect();
        eprintln!(
            "[pad] face buttons (south, east, west, north) are {:?}",
            buttons[..4].iter().map(|b| b.1).collect::<Vec<_>>()
        );
        let mut this = Self {
            lizard: Default::default(),
            name: pad.name().unwrap_or_default(),
            _sdl: None,
            // SAFETY: `raw` is live.
            id: unsafe { sys::SDL_GetGamepadID(raw) },
            pad,
            kind,
            has_gyro,
            touchpads,
            buttons,
            raw: raw_map,
            reports: Vec::new(),
            edges: Vec::new(),
            moves: Vec::new(),
            sticks: Default::default(),
            before: Default::default(),
        };
        // What was heard before is about nothing yet; where the axes are is known.
        this.state();
        Ok(this)
    }

    /// The raw joystick buttons (not the gamepad mapping): how many there are and which are
    /// down. For finding out what the pad reports beyond the standard buttons, such as a
    /// trackpad click; the probe example prints it.
    /// Raw joystick button `i` is down.
    fn raw_button(&self, i: i32) -> bool {
        // SAFETY: the gamepad handle is live; the joystick it returns is owned by SDL.
        unsafe {
            let joy = sys::SDL_GetGamepadJoystick(self.pad.raw());
            !joy.is_null() && sdl3_sys::joystick::SDL_GetJoystickButton(joy, i)
        }
    }

    /// Plays a haptic pulse as a short rumble: motor strengths 0..=65535, `ms` long. Whether the
    /// 2026 Steam Controller's driver honours it is unchecked on hardware; false when SDL
    /// refuses.
    pub fn rumble(&self, low: u16, high: u16, ms: u32) -> bool {
        // SAFETY: the gamepad handle is live; SDL copies the arguments.
        unsafe { sys::SDL_RumbleGamepad(self.pad.raw(), low, high, ms) }
    }

    pub fn raw_joystick_buttons(&self) -> (i32, Vec<i32>) {
        // SAFETY: the gamepad handle is live; the joystick it returns is owned by SDL and is
        // only used for these reads.
        unsafe {
            let joy = sys::SDL_GetGamepadJoystick(self.pad.raw());
            if joy.is_null() {
                return (0, Vec::new());
            }
            let n = sdl3_sys::joystick::SDL_GetNumJoystickButtons(joy);
            (n, (0..n).filter(|&i| sdl3_sys::joystick::SDL_GetJoystickButton(joy, i)).collect())
        }
    }

    fn touch(&self, touchpad: u16) -> Touch {
        if touchpad >= self.touchpads {
            return Touch::default();
        }
        let (mut down, mut x, mut y, mut pressure) = (false, 0.0_f32, 0.0_f32, 0.0_f32);
        // SAFETY: the handle is live and the out pointers are valid locals.
        let ok = unsafe {
            sys::SDL_GetGamepadTouchpadFinger(
                self.pad.raw(),
                i32::from(touchpad),
                0,
                &mut down,
                &mut x,
                &mut y,
                &mut pressure,
            )
        };
        Touch {
            down: ok && down,
            x,
            y,
        }
    }

    /// Reads the pad now. `None` once it is unplugged.
    pub fn poll(&mut self) -> Option<PadState> {
        // SAFETY: plain SDL call; the gamepad subsystem is initialised for our lifetime.
        unsafe { sys::SDL_UpdateGamepads() };
        if !self.pad.connected() {
            return None;
        }
        self.hear(&take_events());
        Some(self.state())
    }

    /// The buttons that are down.
    fn down(&self) -> u32 {
        let mut buttons = 0;
        for &(sdl, ours) in &self.buttons {
            if self.pad.button(sdl) {
                buttons |= ours.bit();
            }
        }
        // A Steam Controller's trackpad clicks and its `...` button come only as raw joystick
        // buttons. On another pad these numbers are something else.
        if self.kind.is_steam_controller() {
            for i in Btn::RAW {
                if self.raw_button(i)
                    && let Some(b) = Btn::from_raw(i)
                {
                    buttons |= b.bit();
                }
            }
        }
        buttons
    }

    /// What the pad says now, with the events heard since the last time. It is asked after the
    /// events were taken, which updates the pads: a button is then not up here and down there.
    fn state(&mut self) -> PadState {
        let buttons = self.down();
        let edges = std::mem::take(&mut self.edges);
        let moves = std::mem::take(&mut self.moves);
        let stick = |x, y| (axis(&self.pad, x), axis(&self.pad, y));
        self.sticks = [
            stick(Axis::LeftX, Axis::LeftY),
            stick(Axis::RightX, Axis::RightY),
        ];
        let lt = axis(&self.pad, Axis::TriggerLeft).max(0.0);
        let before = std::mem::replace(&mut self.before, (lt, self.sticks[1]));
        // SAFETY: plain SDL call.
        let now = unsafe { sdl3_sys::timer::SDL_GetTicksNS() } as f64 / 1e9;
        let gyro = if self.has_gyro {
            let mut d = [0.0_f32; 3];
            // SAFETY: the handle is live and `d` has the three floats a gyro reports.
            let ok = unsafe {
                sys::SDL_GetGamepadSensorData(self.pad.raw(), SDL_SENSOR_GYRO, d.as_mut_ptr(), 3)
            };
            ok.then_some(d)
        } else {
            None
        };
        PadState {
            lx: self.sticks[0].0,
            ly: self.sticks[0].1,
            rx: self.sticks[1].0,
            ry: self.sticks[1].1,
            lt,
            rt: axis(&self.pad, Axis::TriggerRight).max(0.0),
            buttons,
            left_pad: self.touch(0),
            right_pad: self.touch(1),
            gyro,
            edges,
            moves,
            before: Some(before),
            now,
            target_locked: false,
            game_speed: None,
            posture: None,
            rose_mask: None,
            pawn_changed: false,
            observing: false,
            menu_up: None,
            menu_lines: 0,
            lean: None,
        }
    }

    /// The reports (event times, heartbeat or not) since the last call.
    pub fn take_reports(&mut self) -> Vec<(f64, bool)> {
        std::mem::take(&mut self.reports)
    }

    /// Takes this pad's events: its button presses and releases with SDL's event times, so taps and
    /// holds are timed by the hand and not by the frame rate, and its reports.
    fn hear(&mut self, heard: &[Heard]) {
        for h in heard.iter().filter(|h| h.which == self.id) {
            self.reports.push((h.stamp, matches!(h.what, What::Sensor)));
            match h.what {
                What::Button(number, down) => {
                    if let Some(&(_, ours)) = self.raw.iter().find(|(r, _)| *r == number) {
                        self.edges.push((ours, down, h.stamp));
                    }
                }
                What::Axis(number, value) => {
                    let to = (f32::from(value) / 32767.0).clamp(-1.0, 1.0);
                    let [left, right] = &mut self.sticks;
                    let moved = match sys::SDL_GamepadAxis(number.into()) {
                        sys::SDL_GAMEPAD_AXIS_LEFT_TRIGGER => Move::Lt(to.max(0.0)),
                        sys::SDL_GAMEPAD_AXIS_RIGHT_TRIGGER => Move::Rt(to.max(0.0)),
                        sys::SDL_GAMEPAD_AXIS_LEFTX => {
                            left.0 = to;
                            Move::LStick(left.0, left.1)
                        }
                        sys::SDL_GAMEPAD_AXIS_LEFTY => {
                            left.1 = to;
                            Move::LStick(left.0, left.1)
                        }
                        sys::SDL_GAMEPAD_AXIS_RIGHTX => {
                            right.0 = to;
                            Move::RStick(right.0, right.1)
                        }
                        sys::SDL_GAMEPAD_AXIS_RIGHTY => {
                            right.1 = to;
                            Move::RStick(right.0, right.1)
                        }
                        _ => continue,
                    };
                    self.moves.push((h.stamp, moved));
                }
                What::Sensor | What::Other => {}
            }
        }
    }
}

impl Drop for SdlPad {
    /// Whoever has the pad next finds the gyro off, as it is on a desktop. SDL switches the mouse and
    /// the keys of an open Steam Controller off again and again; by its source the pad switches them
    /// on by itself when that stops.
    fn drop(&mut self) {
        if self.has_gyro {
            // SAFETY: the handle is live until `pad` is dropped, after this.
            unsafe { sys::SDL_SetGamepadSensorEnabled(self.pad.raw(), SDL_SENSOR_GYRO, false) };
        }
    }
}

/// An event of a pad.
struct Heard {
    which: sdl3_sys::joystick::SDL_JoystickID,
    /// SDL's time of it, in seconds.
    stamp: f64,
    what: What,
}

enum What {
    /// SDL's number of the button, and whether it is down.
    Button(i32, bool),
    /// SDL's number of the axis, and where it is.
    Axis(u8, i16),
    /// A gyro report, which also comes when nothing is moved.
    Sensor,
    Other,
}

/// All that the pads did since the last call. The device events (added, removed, remapped) stay
/// queued for whoever wants them.
fn take_events() -> Vec<Heard> {
    use sdl3_sys::events as ev;
    // SAFETY: plain SDL call; queues pending device events.
    unsafe { ev::SDL_PumpEvents() };
    let mut out = Vec::new();
    // Two ranges: axis and button events, then touchpad and sensor events, with the device events
    // between them.
    let ranges: [(u32, u32); 2] = [
        (
            ev::SDL_EVENT_GAMEPAD_AXIS_MOTION.into(),
            ev::SDL_EVENT_GAMEPAD_BUTTON_UP.into(),
        ),
        (
            ev::SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN.into(),
            ev::SDL_EVENT_GAMEPAD_SENSOR_UPDATE.into(),
        ),
    ];
    let mut range = 0;
    while range < ranges.len() {
        let mut e = std::mem::MaybeUninit::<ev::SDL_Event>::zeroed();
        let (lo, hi) = ranges[range];
        // SAFETY: one event slot; SDL writes it when it returns 1.
        let n = unsafe { ev::SDL_PeepEvents(e.as_mut_ptr(), 1, ev::SDL_GETEVENT, lo, hi) };
        if n <= 0 {
            range += 1;
            continue;
        }
        // SAFETY: a gamepad event was returned. Every event starts with `common`, and in each arm
        // the field that is read is the one of that event type.
        out.push(unsafe {
            let e = e.assume_init_ref();
            let kind = e.common.r#type;
            let (which, what) = if kind == u32::from(ev::SDL_EVENT_GAMEPAD_BUTTON_DOWN)
                || kind == u32::from(ev::SDL_EVENT_GAMEPAD_BUTTON_UP)
            {
                (
                    e.gbutton.which,
                    What::Button(e.gbutton.button.into(), e.gbutton.down),
                )
            } else if kind == u32::from(ev::SDL_EVENT_GAMEPAD_SENSOR_UPDATE) {
                (e.gsensor.which, What::Sensor)
            } else if kind == u32::from(ev::SDL_EVENT_GAMEPAD_AXIS_MOTION) {
                (e.gaxis.which, What::Axis(e.gaxis.axis, e.gaxis.value))
            } else {
                (e.gtouchpad.which, What::Other)
            };
            Heard {
                which,
                stamp: e.common.timestamp as f64 / 1e9,
                what,
            }
        });
    }
    // SDL also queues joystick-level events (axis, hat, button) and an "update complete"
    // per update, for every pad. Nobody reads them, so without this they fill SDL's queue
    // (65 535 events, a few minutes of play) and SDL then drops new events, the gyro
    // heartbeats and button presses with them. The device events stay queued as above.
    // SAFETY: plain SDL calls; they only drop queued events of these types.
    unsafe {
        ev::SDL_FlushEvents(
            ev::SDL_EVENT_JOYSTICK_AXIS_MOTION.into(),
            ev::SDL_EVENT_JOYSTICK_BUTTON_UP.into(),
        );
        ev::SDL_FlushEvents(
            ev::SDL_EVENT_JOYSTICK_BATTERY_UPDATED.into(),
            ev::SDL_EVENT_JOYSTICK_UPDATE_COMPLETE.into(),
        );
        ev::SDL_FlushEvents(
            ev::SDL_EVENT_GAMEPAD_UPDATE_COMPLETE.into(),
            ev::SDL_EVENT_GAMEPAD_STEAM_HANDLE_UPDATED.into(),
        );
    }
    out
}

/// Whether a pad came or went since the last call.
fn devices_changed() -> bool {
    use sdl3_sys::events as ev;
    let (lo, hi) = (
        ev::SDL_EVENT_GAMEPAD_ADDED.into(),
        ev::SDL_EVENT_GAMEPAD_REMAPPED.into(),
    );
    // SAFETY: plain SDL calls; they look for queued events of these types and drop them.
    unsafe {
        let any = ev::SDL_HasEvents(lo, hi);
        ev::SDL_FlushEvents(lo, hi);
        ev::SDL_FlushEvents(
            ev::SDL_EVENT_JOYSTICK_ADDED.into(),
            ev::SDL_EVENT_JOYSTICK_REMOVED.into(),
        );
        any
    }
}

/// How often a pad that could not be opened is tried again.
pub const RETRY: Duration = Duration::from_secs(2);

/// So long a pad cannot be had before the player is told. One behind a wireless receiver is listed
/// a moment after Steam's copy of it, and a pad that was just plugged in may not open at once.
const ADVISE_AFTER: Duration = Duration::from_secs(3);

/// Steam hides the real pads from the programs that it starts, with these in the environment.
const HIDDEN: [&str; 2] = [
    "SDL_GAMECONTROLLER_IGNORE_DEVICES",
    "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT",
];

/// SDL lists Steam's virtual pad only with this in the environment, set to `1`; a hint does not do
/// it. Whoever wants that pad sets it before the first thread starts: nothing here does, as another
/// thread may read the environment at that moment.
pub const ALLOW_STEAM_COPY: &str = "SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD";

/// Steam's number for a pad that is its copy of another, else 0.
fn steam_handle(id: u32) -> u64 {
    let id = sdl3_sys::joystick::SDL_JoystickID(id);
    // SAFETY: SDL checks the handle; there is none for a pad that is not open.
    unsafe { sys::SDL_GetGamepadSteamHandle(sys::SDL_GetGamepadFromID(id)) }
}

/// All pads, for the game. One of them drives it at a time ([`choose`]). SDL is started once and
/// kept: its start took about 200 ms on the one Windows machine that was measured, and later pads
/// are found by the running SDL. Everything happens on the thread that called [`Pads::start`].
pub struct Pads {
    pads: Vec<Known>,
    /// The pad that drives the game.
    now: Option<u32>,
    pin: PadPin,
    echo: Echo,
    taken_with: u32,
    /// Empty between two polls.
    read: Vec<Read>,
    seen: Vec<Seen>,
    /// How Steam's number of a pad is read. Tests have another way.
    #[doc(hidden)]
    pub steam_handle: fn(u32) -> u64,
    /// Whether a pad does not let itself be opened. For tests.
    #[doc(hidden)]
    pub refuses: fn(u32) -> bool,
    /// Whether a key of a Steam Controller's own mouse and keyboard is down. Tests have another way.
    #[doc(hidden)]
    pub own_key_down: fn() -> bool,
    /// The window has no focus ([`Pads::rest`]), or no frame was drawn yet. No Steam Controller is
    /// opened meanwhile.
    resting: bool,
    /// Since when a pad cannot be had, and whether the player was told.
    trouble: Option<Instant>,
    pub advised: bool,
    /// Holds the mouse and the keys of the Steam Controllers away.
    pub lizard: crate::lizard::LizardHold,
    since: Instant,
    tried: Instant,
    gamepads: sdl3::GamepadSubsystem,
    // SDL goes last.
    _sdl: sdl3::Sdl,
}

/// What a pad said in a poll.
struct Read {
    id: u32,
    kind: Kind,
    may_copy: bool,
    fresh: Vec<Press>,
    state: PadState,
}

/// Whether a pad may be Steam's copy of another without saying so. Such a copy looks like an Xbox
/// pad. SDL's type counts beside the maker: Windows does not tell which ids an XInput pad has, and
/// SDL guesses them.
fn may_copy(id: JoystickId, vendor: u16, kind: Kind) -> bool {
    let id = sdl3_sys::joystick::SDL_JoystickID(id.raw());
    // SAFETY: plain SDL call; SDL checks the id.
    let of = unsafe { sys::SDL_GetRealGamepadTypeForID(id) };
    let xbox = of == sys::SDL_GAMEPAD_TYPE_XBOX360 || of == sys::SDL_GAMEPAD_TYPE_XBOXONE;
    kind == Kind::Gamepad && (xbox || matches!(vendor, 0 | 0x045E))
}

/// A pad that SDL lists.
struct Known {
    id: JoystickId,
    kind: Kind,
    /// The kind that its ids name. In a program that Steam started, SDL gives Steam's copy the ids
    /// of the pad behind it. From SDL's source, not measured.
    ids: Kind,
    may_copy: bool,
    open: Option<SdlPad>,
    used: Use,
    /// It could not be opened the last time, and whether the player was told.
    failed: bool,
    told: bool,
    /// It is closed because the window has no focus. It is opened when its desktop devices are
    /// held.
    asleep: bool,
    /// When it was opened after that.
    woke: Option<Instant>,
}

impl Known {
    fn open(&mut self, gamepads: &sdl3::GamepadSubsystem, refuses: fn(u32) -> bool) {
        if self.open.is_some() || self.failed || self.asleep {
            return;
        }
        let pad = if refuses(self.id.raw()) {
            Err("it is refused".into())
        } else {
            SdlPad::of(gamepads, self.id, self.kind)
        };
        match pad {
            Ok(pad) => self.open = Some(pad),
            Err(e) => {
                if !std::mem::replace(&mut self.told, true) {
                    eprintln!("[pad] a {} cannot be opened: {e}", self.kind.label());
                }
                self.failed = true;
            }
        }
    }

    /// It is there for the game, open or only closed for the time without focus.
    fn is_had(&self) -> bool {
        self.open.is_some() || self.asleep
    }

    /// Takes what it said, which is not for the game. What is down now is no new press later.
    fn pass_over(&mut self, heard: &[Heard]) {
        if let Some(open) = &mut self.open {
            open.hear(heard);
            open.reports.clear();
            let state = open.state();
            self.used.step(&state);
        }
    }

    /// Whether it was opened so short a time ago that what is held on it may not be known. True at
    /// least once, however long the frame took.
    fn is_waking(&mut self) -> bool {
        let woke = self.woke;
        self.woke = woke.filter(|w| w.elapsed() < FIRST_REPORT);
        woke.is_some()
    }

    /// Steam's number was found on it: it is a copy, whatever its ids say.
    fn is_copy(&mut self) {
        self.kind = Kind::SteamVirtual;
        self.asleep = false;
        if let Some(open) = &mut self.open {
            open.kind = self.kind;
            open.touchpads = 0;
        }
    }
}

impl Pads {
    /// Starts SDL. Without [`ALLOW_STEAM_COPY`] in the environment, Steam's virtual pad is not seen.
    pub fn start() -> Result<Self, String> {
        for name in [
            // Without it the pads stop reporting when the game's window loses the focus, and SDL
            // knows of no window here.
            "SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS",
            // SDL would take SIGTERM and Ctrl+C for itself.
            "SDL_NO_SIGNAL_HANDLERS",
            "SDL_JOYSTICK_HIDAPI_STEAM",
            // Taking the events is what updates the pads.
            "SDL_AUTO_UPDATE_JOYSTICKS",
        ] {
            // A plain hint loses to the environment, which is where Steam sets its own.
            sdl3::hint::set_with_priority(name, "1", &sdl3::hint::Hint::Override);
        }
        // Only for this program's SDL: the environment stays as it is.
        for name in HIDDEN {
            if std::env::var_os(name).is_some() {
                sdl3::hint::set_with_priority(name, "", &sdl3::hint::Hint::Override);
            }
        }
        let since = Instant::now();
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let gamepads = sdl.gamepad().map_err(|e| e.to_string())?;
        eprintln!(
            "[pad] SDL started in {:.0} ms",
            since.elapsed().as_secs_f64() * 1e3
        );
        Ok(Self {
            pads: Vec::new(),
            now: None,
            pin: PadPin::Auto,
            echo: Echo::default(),
            taken_with: 0,
            read: Vec::new(),
            seen: Vec::new(),
            steam_handle,
            refuses: |_| false,
            own_key_down: crate::lizard::lizard_key_down,
            resting: true,
            trouble: None,
            advised: false,
            lizard: Default::default(),
            since,
            tried: since,
            gamepads,
            _sdl: sdl,
        })
    }

    /// Whether there is a pad that `pin` allows, now. One behind a wireless receiver shows up only
    /// with its first report.
    pub fn any(&mut self, pin: PadPin) -> bool {
        self.look(pin, false);
        self.pads.iter().any(Known::is_had)
    }

    /// The pad that drives the game.
    pub fn current(&self) -> Option<&SdlPad> {
        let of = |p: &&Known| Some(p.id.raw()) == self.now;
        self.pads.iter().find(of).and_then(|p| p.open.as_ref())
    }

    /// The controls whose press made the last change of pad ([`Btn::bit`]; none where the last pad
    /// is gone), for [`crate::Mapper::take_over`].
    pub fn taken_with(&self) -> u32 {
        self.taken_with
    }

    /// The reports of the pad that drives the game, see [`SdlPad::take_reports`].
    pub fn take_reports(&mut self) -> Vec<(f64, bool)> {
        let of = |p: &&mut Known| Some(p.id.raw()) == self.now;
        let pad = self.pads.iter_mut().find(of).and_then(|p| p.open.as_mut());
        pad.map(SdlPad::take_reports).unwrap_or_default()
    }

    /// Goes through SDL's list: forgets who is gone, and opens who may be used. `back`: the window has
    /// the focus again since this frame.
    fn look(&mut self, pin: PadPin, back: bool) {
        self.pin = pin;
        let away = back || self.resting;
        let ids = self.gamepads.gamepads().unwrap_or_default();
        self.pads
            .retain(|p| ids.contains(&p.id) && p.open.as_ref().is_none_or(|o| o.pad.connected()));
        for id in ids {
            if self.pads.iter().any(|p| p.id == id) {
                continue;
            }
            let vendor = self.gamepads.vendor_for_id(id).unwrap_or_default();
            let product = self.gamepads.product_for_id(id).unwrap_or_default();
            let kind = kind_of(vendor, product);
            self.pads.push(Known {
                id,
                kind,
                ids: kind,
                may_copy: may_copy(id, vendor, kind),
                open: None,
                used: Use::default(),
                failed: false,
                told: false,
                asleep: false,
                woke: None,
            });
        }
        if self.tried.elapsed() >= RETRY {
            self.tried = Instant::now();
            self.pads.iter_mut().for_each(|p| p.failed = false);
        }
        let own_key_down = self.own_key_down;
        for p in &mut self.pads {
            if p.kind == Kind::SteamVirtual {
                continue;
            }
            if pin.allows(p.kind) {
                // Whatever the reason to look was, its desktop devices come first. Opening a Steam
                // Controller switches its own mouse and keys off. When one of them is down (its click
                // may have brought the window to the front), it is treated as one that was closed
                // without focus: the desktop sees the key go up, then come its desktop devices.
                let new = p.kind.is_steam_controller() && p.open.is_none() && !p.failed;
                if new && (away || own_key_down()) {
                    p.asleep = true;
                }
                p.open(&self.gamepads, self.refuses);
            } else {
                p.open = None;
                p.asleep = false;
                p.failed = false; // nobody wants it
            }
        }
        self.find_copies();
        // Steam's virtual pad doubles a real one: it is open only when there is none. A pad that the
        // pin excludes, or that does not open, is none.
        let real = |p: &Known| p.kind != Kind::SteamVirtual && p.is_had();
        let real = self.pads.iter().any(real);
        for p in &mut self.pads {
            if p.kind != Kind::SteamVirtual {
                continue;
            }
            if !real && pin.allows_copy(p.ids) {
                p.open(&self.gamepads, self.refuses);
            } else {
                p.open = None;
            }
        }
    }

    /// Looks at Steam's numbers of the open pads. SDL may learn them only after a pad was opened.
    /// Returns whether a pad turned out to be a copy.
    fn find_copies(&mut self) -> bool {
        let mut found = false;
        for p in &mut self.pads {
            if p.kind != Kind::SteamVirtual
                && p.open.is_some()
                && (self.steam_handle)(p.id.raw()) != 0
            {
                p.is_copy();
                found = true;
                if self.now == Some(p.id.raw()) {
                    // It gets a new mapper, if it stays at all.
                    self.now = None;
                }
            }
        }
        found
    }

    /// The game's window has no focus: the pads are the desktop's. Call it once a frame instead of
    /// [`Pads::poll`]. The Steam Controllers are closed. SDL then switches their mouse and keys off
    /// no more, and Steam or the pad itself does with them what it did before. The other pads have
    /// no such modes and stay open, but what is done with them is nothing to the game.
    pub fn rest(&mut self) {
        self.resting = true;
        // Without focus nothing is tried, so that time says nothing about a pad.
        self.trouble = None;
        let heard = take_events();
        for p in &mut self.pads {
            if p.kind.is_steam_controller() && p.open.is_some() {
                p.open = None;
                p.asleep = true;
            }
            p.pass_over(&heard);
        }
        self.hold(&[]);
    }

    /// Holds the desktop devices of these Steam Controllers, and of no other. Returns whether it
    /// looked for them now.
    fn hold(&mut self, steam: &[u32]) -> bool {
        let held = self.lizard.held();
        let now = self.since.elapsed().as_secs_f64();
        let looked = self.lizard.keep_unless(now, steam, self.own_key_down);
        if self.lizard.held() != held {
            eprintln!(
                "[pad] lizard mode held off: {} input device(s) of the pads grabbed",
                self.lizard.held()
            );
        }
        looked
    }

    /// What to tell the player about a pad that the game does not get. It comes once.
    pub fn take_advice(&mut self) -> Option<&'static str> {
        let copy = |p: &&Known| p.kind == Kind::SteamVirtual;
        let excluded = |p: &Known| !copy(&p) && !self.pin.allows(p.kind);
        let drives = |p: &Known| copy(&p) && Some(p.id.raw()) == self.now;
        // Steam's copy drives the game, or a pad does not open. A copy that does not tell what is
        // behind it may be the one of a pad that the player excluded. One that tells is of a pad
        // that is wanted, or it would not be open.
        let unknown = |p: &Known| p.ids == Kind::SteamVirtual;
        let trouble = self.pads.iter().any(|p| p.failed && !copy(&p))
            || self
                .pads
                .iter()
                .any(|p| drives(p) && !(unknown(p) && self.pads.iter().any(excluded)));
        if !trouble {
            self.trouble = None;
            return None;
        }
        let since = *self.trouble.get_or_insert_with(Instant::now);
        if self.advised || since.elapsed() < ADVISE_AFTER {
            return None;
        }
        self.advised = true;
        Some(crate::detect::TAKEOVER_ADVICE)
    }

    /// Reads all pads and says what the one that drives the game does.
    pub fn poll(&mut self, pin: PadPin) -> Polled {
        let before = self.now;
        let mut heard = take_events();
        let back = std::mem::take(&mut self.resting);
        if back {
            // What was done up to now was done without focus.
            self.pads.iter_mut().for_each(|p| p.pass_over(&heard));
            heard.clear();
        }
        let gone = |p: &Known| p.open.as_ref().is_some_and(|o| !o.pad.connected());
        let retry = self.pads.iter().any(|p| p.failed) && self.tried.elapsed() >= RETRY;
        let changed = devices_changed();
        if self.find_copies() || changed || self.pin != pin || retry || self.pads.iter().any(gone) {
            self.look(pin, back);
        }
        let steam: Vec<u32> = self
            .pads
            .iter()
            .filter(|p| p.is_had() && p.kind.is_steam_controller())
            .map(|p| p.id.raw())
            .collect();
        if self.hold(&steam) {
            for p in self.pads.iter_mut().filter(|p| p.asleep) {
                p.asleep = false;
                p.woke = Some(Instant::now());
                p.open(&self.gamepads, self.refuses);
            }
        }

        // The pad in use is not back yet.
        let mut waits = false;
        let mut read = std::mem::take(&mut self.read);
        for p in &mut self.pads {
            if p.asleep || (p.open.is_some() && p.is_waking()) {
                p.pass_over(&heard);
                waits |= Some(p.id.raw()) == self.now;
                continue;
            }
            if let Some(open) = &mut p.open {
                open.hear(&heard);
                let state = open.state();
                read.push(Read {
                    id: p.id.raw(),
                    kind: p.kind,
                    may_copy: p.may_copy,
                    fresh: p.used.step(&state),
                    state,
                });
            }
        }
        if waits {
            read.clear();
            self.read = read;
            return Polled::None;
        }
        if let Some(now) = self.now {
            if let Some(r) = read.iter().find(|r| r.id == now) {
                self.echo.hear(&r.fresh, &r.state);
            }
            for r in read.iter_mut().filter(|r| r.id != now) {
                r.fresh.retain(|p| self.echo.own(p, r.may_copy));
            }
        }
        self.seen.clear();
        self.seen.extend(read.iter().map(|r| Seen {
            id: r.id,
            kind: r.kind,
            used: !r.fresh.is_empty(),
        }));
        let next = choose(self.now, &self.seen, pin);
        let mut of = read.drain(..).find(|r| Some(r.id) == next);
        self.read = read;
        let changed = next != self.now || self.now != before;
        self.now = next;
        for p in &mut self.pads {
            if let Some(open) = &mut p.open
                && Some(p.id.raw()) != next
            {
                open.reports.clear();
            }
        }
        if changed {
            self.echo = Echo::default();
            self.taken_with = 0;
            if let Some(r) = &mut of {
                self.taken_with = r.fresh.iter().fold(0, |m, p| m | p.bit);
                self.echo.hear(&r.fresh, &r.state);
                keep_own(&mut r.state, &r.fresh);
            }
            return Polled::Changed(of.map(|r| r.state));
        }
        of.map_or(Polled::None, |r| Polled::State(r.state))
    }
}

/// Every game pad of the computer, for the launcher's menus: any of them may be used there.
/// Dropping it closes them all and SDL, so that the game can have its own.
pub struct MenuPads {
    pads: Vec<MenuPad>,
    /// Held while the menus are in front, or a Steam Controller's presses would come as keys too.
    pub lizard: crate::lizard::LizardHold,
    since: Instant,
    pump: sdl3::EventPump,
    gamepads: sdl3::GamepadSubsystem,
    // SDL goes last.
    _sdl: sdl3::Sdl,
}

struct MenuPad {
    id: JoystickId,
    now: PadNow,
    open: Option<OpenPad>,
}

struct OpenPad {
    pad: Gamepad,
    buttons: Vec<(Button, Btn)>,
    since: Instant,
}

/// A pad that was just opened looks as if nothing were held until its first report is in.
const FIRST_REPORT: Duration = Duration::from_millis(100);

impl OpenPad {
    fn new(pad: Gamepad) -> Self {
        Self {
            buttons: labelled(pad.raw()),
            pad,
            since: Instant::now(),
        }
    }
}

impl MenuPads {
    /// Starts SDL and finds the pads that are there. Call it on the window's thread.
    pub fn open() -> Result<Self, String> {
        // SDL would take SIGTERM and Ctrl+C for itself, and the program would not end on them.
        sdl3::hint::set("SDL_NO_SIGNAL_HANDLERS", "1");
        // SDL has no window here, so to SDL the program is always in the background.
        sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let gamepads = sdl.gamepad().map_err(|e| e.to_string())?;
        let mut pads = Self {
            pads: Vec::new(),
            lizard: Default::default(),
            since: Instant::now(),
            pump: sdl.event_pump().map_err(|e| e.to_string())?,
            gamepads,
            _sdl: sdl,
        };
        for id in pads.gamepads.gamepads().map_err(|e| e.to_string())? {
            pads.add(id);
        }
        Ok(pads)
    }

    fn add(&mut self, id: JoystickId) {
        if self.pads.iter().any(|p| p.id == id) {
            return;
        }
        let pad = match self.gamepads.open(id) {
            Ok(pad) => pad,
            Err(e) => {
                say(&format!("[pad] a pad cannot be opened: {e}"));
                return;
            }
        };
        let shapes = matches!(
            pad.r#type(),
            GamepadType::PS3 | GamepadType::PS4 | GamepadType::PS5
        );
        let (vendor, product) = (
            pad.vendor_id().unwrap_or_default(),
            pad.product_id().unwrap_or_default(),
        );
        let now = PadNow::new(vendor, product, shapes);
        say(&format!(
            "[pad] {} ({vendor:04x}:{product:04x}), {:?}",
            pad.name().unwrap_or_default(),
            now.kind
        ));
        // A Steam Controller is opened when the menus are in front.
        let open = (now.kind != PadKind::SteamController).then(|| OpenPad::new(pad));
        self.pads.push(MenuPad { id, now, open });
    }

    /// Takes the Steam Controllers for the menus, or gives them back to the desktop, where they
    /// may be the player's mouse. That needs both: the devices of their mouse and keys, and no
    /// open pad, as SDL keeps the mouse and the keys of an open one switched off.
    fn hold(&mut self, active: bool) {
        let steam = |p: &&mut MenuPad| p.now.kind == PadKind::SteamController;
        let mut steam: Vec<_> = self.pads.iter_mut().filter(steam).collect();
        let now = self.since.elapsed().as_secs_f64();
        if !active {
            self.lizard.keep(now, &[]);
            for p in steam {
                p.open = None;
            }
            return;
        }
        let ids: Vec<u32> = steam.iter().map(|p| p.id.raw()).collect();
        if self.lizard.keep(now, &ids) {
            for p in steam.iter_mut().filter(|p| p.open.is_none()) {
                p.open = self.gamepads.open(p.id).ok().map(OpenPad::new);
            }
        }
    }

    /// The pads that are connected, each with a number that it keeps while it is, and what they
    /// say now: nothing at all while the menus are not `active`, or while a pad is being opened.
    pub fn poll(&mut self, active: bool) -> Vec<(u32, PadNow, Option<PadState>)> {
        let mut edges = Vec::new();
        let mut added = Vec::new();
        // All events are taken, or SDL's queue would fill up.
        for e in self.pump.poll_iter() {
            match e {
                Event::GamepadAdded { which, .. } => added.push(which),
                Event::GamepadButtonDown {
                    which,
                    button,
                    timestamp,
                } => edges.push((which, button, true, timestamp)),
                Event::GamepadButtonUp {
                    which,
                    button,
                    timestamp,
                } => edges.push((which, button, false, timestamp)),
                _ => {}
            }
        }
        // One that is not open cannot say that it is gone.
        let there = if self.pads.iter().any(|p| p.open.is_none()) {
            self.gamepads.gamepads().unwrap_or_default()
        } else {
            Vec::new()
        };
        self.pads.retain(|p| match &p.open {
            Some(o) => o.pad.connected(),
            None => there.contains(&p.id),
        });
        for id in added {
            self.add(id);
        }
        self.hold(active);
        let state = |p: &MenuPad| {
            let open = p.open.as_ref();
            let open = open.filter(|o| active && o.since.elapsed() >= FIRST_REPORT)?;
            Some(PadState {
                lx: axis(&open.pad, Axis::LeftX),
                ly: axis(&open.pad, Axis::LeftY),
                buttons: open
                    .buttons
                    .iter()
                    .filter(|(sdl, _)| open.pad.button(*sdl))
                    .fold(0, |all, (_, ours)| all | ours.bit()),
                edges: edges
                    .iter()
                    .filter(|e| e.0 == p.id)
                    .filter_map(|e| {
                        let (_, ours) = open.buttons.iter().find(|(sdl, _)| *sdl == e.1)?;
                        Some((*ours, e.2, e.3 as f64 / 1e9))
                    })
                    .collect(),
                ..PadState::default()
            })
        };
        self.pads
            .iter()
            .map(|p| (p.id.raw(), p.now, state(p)))
            .collect()
    }
}
