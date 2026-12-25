//! The SDL3 reader: opens the Steam Controller through SDL's HIDAPI driver and reads one
//! [`PadState`] per frame. Steam Input is not used.
//!
//! This layer holds no mapping logic; it only converts SDL's values to [`PadState`].


use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button, Gamepad, GamepadType};
use sdl3::joystick::JoystickId;
use sdl3_sys::gamepad as sys;
use sdl3_sys::sensor::SDL_SENSOR_GYRO;

use crate::detect::{Kind, classify};
use crate::layout::Btn;
use crate::mapper::PadState;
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
    // Keeps SDL initialised for the pad's lifetime.
    _sdl: sdl3::Sdl,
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
    /// The pad's own keyboard/mouse ("lizard mode") held away from the desktop and the game
    /// while we read it; released with the pad.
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
            let pad = sub.open(id).map_err(|e| e.to_string())?;
            let raw = pad.raw();
            // SAFETY: `raw` is the live handle `pad` owns.
            let has_gyro = unsafe { sys::SDL_GamepadHasSensor(raw, SDL_SENSOR_GYRO) };
            if has_gyro {
                // SAFETY: as above.
                unsafe { sys::SDL_SetGamepadSensorEnabled(raw, SDL_SENSOR_GYRO, true) };
            }
            let touchpads = pad.touchpads_count();
            let buttons = labelled(raw);
            let raw_map = RAW.iter().zip(&buttons).map(|(r, b)| (r.0, b.1)).collect();
            // SAFETY: `raw` is live.
            let pad_id = unsafe { sys::SDL_GetGamepadID(raw) };
            eprintln!(
                "[pad] face buttons (south, east, west, north) are {:?}",
                buttons[..4].iter().map(|b| b.1).collect::<Vec<_>>()
            );
            let lizard = crate::lizard::LizardGrab::grab();
            eprintln!(
                "[pad] lizard mode held off: {} input device(s) of the pad grabbed",
                lizard.len()
            );
            return Ok(Some(Self {
                lizard,
                name: pad.name().unwrap_or_default(),
                _sdl: sdl,
                pad,
                kind,
                has_gyro,
                touchpads,
                buttons,
                raw: raw_map,
                id: pad_id,
                reports: Vec::new(),
            }));
        }
        Ok(None)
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
        let mut buttons = 0;
        for &(sdl, ours) in &self.buttons {
            if self.pad.button(sdl) {
                buttons |= ours.bit();
            }
        }
        // The trackpad clicks and the `...` button come only as raw joystick buttons (this reader
        // opens Steam Controllers only, see `detect::classify`).
        for i in Btn::RAW {
            if self.raw_button(i)
                && let Some(b) = Btn::from_raw(i)
            {
                buttons |= b.bit();
            }
        }
        let edges = self.button_edges();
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
        Some(PadState {
            lx: axis(&self.pad, Axis::LeftX),
            ly: axis(&self.pad, Axis::LeftY),
            rx: axis(&self.pad, Axis::RightX),
            ry: axis(&self.pad, Axis::RightY),
            lt: axis(&self.pad, Axis::TriggerLeft).max(0.0),
            rt: axis(&self.pad, Axis::TriggerRight).max(0.0),
            buttons,
            left_pad: self.touch(0),
            right_pad: self.touch(1),
            gyro,
            edges,
            now,
            target_locked: false,
            game_speed: None,
            posture: None,
            rose_mask: None,
            pawn_changed: false,
            observing: false,
            menu_up: None,
        })
    }

    /// The reports (event times, heartbeat or not) since the last call.
    pub fn take_reports(&mut self) -> Vec<(f64, bool)> {
        std::mem::take(&mut self.reports)
    }

    /// This pad's button presses and releases since the last poll, with SDL's event times, so
    /// taps and holds are timed by the hand and not by the frame rate.
    fn button_edges(&mut self) -> Vec<(Btn, bool, f64)> {
        use sdl3_sys::events as ev;
        // SAFETY: plain SDL call; queues pending device events.
        unsafe { ev::SDL_PumpEvents() };
        let mut out = Vec::new();
        // Two ranges: axis and button events, then touchpad and sensor events. The device
        // events between them (added, removed, remapped) stay queued for whoever wants them.
        let ranges: [(u32, u32); 2] = [
            (ev::SDL_EVENT_GAMEPAD_AXIS_MOTION.into(), ev::SDL_EVENT_GAMEPAD_BUTTON_UP.into()),
            (ev::SDL_EVENT_GAMEPAD_TOUCHPAD_DOWN.into(), ev::SDL_EVENT_GAMEPAD_SENSOR_UPDATE.into()),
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
            // SAFETY: a gamepad event was returned, and every event starts with `common`.
            let (kind, stamp) = unsafe {
                let e = e.assume_init_ref();
                (e.common.r#type, e.common.timestamp as f64 / 1e9)
            };
            if kind == u32::from(ev::SDL_EVENT_GAMEPAD_BUTTON_DOWN)
                || kind == u32::from(ev::SDL_EVENT_GAMEPAD_BUTTON_UP)
            {
                // SAFETY: a gamepad button event, so `gbutton` is the active field.
                let b = unsafe { e.assume_init().gbutton };
                if b.which != self.id {
                    continue;
                }
                self.reports.push((stamp, false));
                if let Some(&(_, ours)) = self.raw.iter().find(|(r, _)| *r == i32::from(b.button)) {
                    out.push((ours, b.down, stamp));
                }
            } else {
                // SAFETY: axis, touchpad and sensor events all start `{type, reserved, timestamp,
                // which}`; the sensor event is the one that carries a heartbeat.
                let (which, heart) = unsafe {
                    let e = e.assume_init_ref();
                    if kind == u32::from(ev::SDL_EVENT_GAMEPAD_SENSOR_UPDATE) {
                        (e.gsensor.which, true)
                    } else if kind == u32::from(ev::SDL_EVENT_GAMEPAD_AXIS_MOTION) {
                        (e.gaxis.which, false)
                    } else {
                        (e.gtouchpad.which, false)
                    }
                };
                if which == self.id {
                    self.reports.push((stamp, heart));
                }
            }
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
}

/// Every game pad of the computer, for the launcher's menus: any of them may be used there.
/// Dropping it closes them all and SDL, so that the game can have its own.
pub struct MenuPads {
    pads: Vec<MenuPad>,
    /// Held while the menus are in front, or a Steam Controller's presses would come as keys too.
    pub lizard: crate::lizard::LizardHold,
    since: std::time::Instant,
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
    since: std::time::Instant,
}

/// A pad that was just opened looks as if nothing were held until its first report is in.
const FIRST_REPORT: std::time::Duration = std::time::Duration::from_millis(100);

impl OpenPad {
    fn new(pad: Gamepad) -> Self {
        Self {
            buttons: labelled(pad.raw()),
            pad,
            since: std::time::Instant::now(),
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
            since: std::time::Instant::now(),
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
