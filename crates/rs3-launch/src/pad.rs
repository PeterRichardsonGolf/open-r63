//! Pad input for the frame loop: pad events become the same host events a
//! keyboard and mouse produce. The mapping lives in `rs3-pad`; this is the glue.

use rs3_pad::Out;
use rs3_pad::choose::PadPin;
use rs3_pad::detect::Kind;
use rs3_pad::gyro::GyroMode;
use win_api::window::HostEvent;

/// Whether to read a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadMode {
    Off,
    /// Use a pad if one is found and openable; say why if it is present but not usable.
    Auto,
    /// As `Auto`, but a missing pad is a warning (the player asked for it).
    On,
}

impl PadMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// A pad output as the window layer's event.
pub fn out_to_host(o: Out) -> HostEvent {
    match o {
        Out::Key { vk, scan, down } => HostEvent::Key { vk, scan, down },
        Out::MouseButton { button, down } => HostEvent::MouseButton { button, down },
        Out::MouseDelta { dx, dy } => HostEvent::MouseDelta { dx, dy },
        Out::Wheel { delta } => HostEvent::Wheel(delta),
    }
}

/// The smart-target mod's rose-open mask, as last published by the frame loop (a read of the
/// mod's installer object, see `modstate::rose_open_mask`): `0` never published, else the time
/// in ms since the first publish in the high bits (from bit 16 up), [`SIGNAL_VALID`] for "valid"
/// and the mask bits ([`rs3_pad::mapper::SIGNAL_BITS`]) below. A value older than
/// [`ROSE_SIGNAL_FRESH`] counts as unknown, so a stalled publisher cannot hold a rose shut.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
static ROSE_SIGNAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
const ROSE_SIGNAL_FRESH: std::time::Duration = std::time::Duration::from_millis(600);

/// The "published" flag of [`ROSE_SIGNAL`]. It sits above every mask bit (`SIGNAL_BITS` is 0x37ff)
/// and below the timestamp.
const SIGNAL_VALID: u64 = 0x8000;
const _: () = assert!(rs3_pad::mapper::SIGNAL_BITS as u64 & SIGNAL_VALID == 0);

#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
fn signal_epoch() -> std::time::Instant {
    static T: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *T.get_or_init(std::time::Instant::now)
}

/// Publishes the rose-open mask (`None`: unknown).
pub fn set_rose_mask(mask: Option<u32>) {
    let ms = signal_epoch().elapsed().as_millis() as u64;
    let v = mask.map_or(0, |m| (ms << 16) | SIGNAL_VALID | u64::from(m & rs3_pad::mapper::SIGNAL_BITS));
    ROSE_SIGNAL.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// The rose-open mask if it was published lately.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
pub fn rose_mask_now() -> Option<u32> {
    let v = ROSE_SIGNAL.load(std::sync::atomic::Ordering::Relaxed);
    let at = std::time::Duration::from_millis(v >> 16);
    if v & SIGNAL_VALID == 0 || signal_epoch().elapsed().saturating_sub(at) > ROSE_SIGNAL_FRESH {
        return None;
    }
    Some((v & u64::from(rs3_pad::mapper::SIGNAL_BITS)) as u32)
}

/// Whether the player is observing, as last published by the frame loop (see
/// `modstate::observing`); false when unknown.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
static OBSERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Publishes whether the player is observing (`None`: unknown, read as not observing).
pub fn set_observing(observing: Option<bool>) {
    OBSERVING.store(observing == Some(true), std::sync::atomic::Ordering::Relaxed);
}

#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
fn observing_now() -> bool {
    OBSERVING.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether a menu is up, as last published by the frame loop (`modstate::MenuProbe`, debounced by
/// `modstate::MenuDebounce`): 0 unknown, 1 no, 2 yes. Unknown reads as the game.
static MENU_UP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Publishes whether a menu is up (`None`: unknown).
pub fn set_menu_up(up: Option<bool>) {
    let v = match up {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    MENU_UP.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// How high the menus' 480 lines are drawn now, as last published by the frame loop; 0 unknown.
static MENU_LINES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Publishes the scale the open menu is drawn at (1 without one, or for one of its own 640x480).
pub fn set_menu_scale(scale: f32) {
    MENU_LINES.store((480.0 * scale) as u32, std::sync::atomic::Ordering::Relaxed);
}

fn menu_lines_now() -> u32 {
    MENU_LINES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The published menu state.
pub fn menu_up_now() -> Option<bool> {
    match MENU_UP.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// What the mapper's aim-assist lock was at the last frame (`Mapper::aim_lock`): 0 no pad
/// mapping yet, 1 no, 2 yes. For `live.json` `pad_aim_lock`.
static AIM_LOCK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn set_aim_lock(locked: bool) {
    AIM_LOCK.store(if locked { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
}

/// The mapper's aim-assist lock as of its last frame, `None` while no pad is mapped.
pub fn aim_lock_now() -> Option<bool> {
    match AIM_LOCK.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn look_of(m: &rs3_pad::Mapper) -> crate::aimdevice::PadLook {
    let (stick, counts) = m.looked();
    crate::aimdevice::PadLook { stick, counts }
}

/// Whether the player is using the pad now: a stick pushed, a trigger pulled, a finger on a
/// trackpad or a button down.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
fn input_active(s: &rs3_pad::PadState) -> bool {
    s.lx.hypot(s.ly) > 0.1
        || s.rx.hypot(s.ry) > 0.1
        || s.lt > 0.1
        || s.rt > 0.1
        || s.left_pad.down
        || s.right_pad.down
        || s.buttons != 0
}

/// The mapper of the pad that drives the game, and what every new one is made with.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
struct Mapping {
    mapper: Option<rs3_pad::Mapper>,
    gyro: GyroMode,
    layout: rs3_pad::layout::Layout,
    rose_mode: rs3_pad::mapper::RoseMode,
    /// The player's aim-assist setting (0 off).
    aim_assist: u8,
    /// The player's look speed for the pad (`pad_look_sensitivity`).
    look: f32,
}

#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
impl Mapping {
    /// Another pad drives the game, or none (`None`): lets go of all that the last one holds and
    /// starts afresh. `by` is what was pressed to change it ([`rs3_pad::Mapper::take_over`]).
    fn change(&mut self, to: Option<Kind>, by: u32) -> Vec<HostEvent> {
        let mut last = self.mapper.take();
        self.mapper = to.map(|kind| {
            let mut mapper = rs3_pad::Mapper::new(self.cfg(kind));
            mapper.take_over(by);
            mapper
        });
        let outs = last.as_mut().map(rs3_pad::Mapper::let_go);
        outs.unwrap_or_default()
            .into_iter()
            .map(out_to_host)
            .collect()
    }

    fn cfg(&self, kind: Kind) -> rs3_pad::mapper::MapperCfg {
        let mut cfg = rs3_pad::mapper::MapperCfg::default();
        cfg.gyro.mode = self.gyro;
        cfg.layout = self.layout.clone();
        cfg.rose_mode = self.rose_mode;
        cfg.chords.on = !kind.is_steam_controller();
        cfg.assist = rs3_pad::mapper::AssistCfg::for_level(self.aim_assist);
        cfg.look_scale = self.look;
        cfg
    }
}

/// A scripted pad (`PlayConfig::pad_script`, `RS3_PAD_SCRIPT`): the SDL reader is replaced by a
/// frame-numbered script, and the rest is as in play (the mapper, the game-side signals, the
/// host events). For headless runs.
pub(crate) struct ScriptedDriver {
    pad: rs3_pad::script::ScriptedPad,
    mapper: rs3_pad::Mapper,
    frame: u64,
    clock: f64,
}

impl ScriptedDriver {
    pub fn load(path: &std::path::Path, layout: rs3_pad::layout::Layout, aim_assist: u8, look: f32) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let pad = rs3_pad::script::ScriptedPad::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let cfg = rs3_pad::mapper::MapperCfg {
            layout,
            assist: rs3_pad::mapper::AssistCfg::for_level(aim_assist),
            look_scale: look,
            ..Default::default()
        };
        Ok(Self { pad, mapper: rs3_pad::Mapper::new(cfg), frame: 0, clock: 0.0 })
    }

    /// Host events for this frame. The clock is the sum of the frames' `dt`. `lean`: see [`crate::lean`].
    pub fn frame(&mut self, dt: f32, lean: Option<rs3_pad::mapper::LeanSnap>) -> Vec<HostEvent> {
        let mut state = self.pad.state(self.frame);
        self.frame += 1;
        self.clock += f64::from(dt);
        state.now = self.clock;
        state.posture = crate::aim::posture_now();
        state.rose_mask = rose_mask_now();
        state.observing = observing_now();
        state.menu_up = menu_up_now();
        state.menu_lines = menu_lines_now();
        state.lean = lean;
        state.target_locked = crate::aim::lock_now().unwrap_or(false);
        state.game_speed = crate::aim::game_speed_now();
        let outs = self.mapper.update(&state, dt);
        set_aim_lock(self.mapper.aim_lock());
        outs.into_iter().map(out_to_host).collect()
    }

    pub fn take_menu_log(&mut self) -> Vec<rs3_pad::mapper::MenuNote> {
        self.mapper.take_menu_log()
    }

    /// As [`PadDriver::look`].
    pub fn look(&self) -> crate::aimdevice::PadLook {
        look_of(&self.mapper)
    }

    /// As [`PadDriver::test_run`].
    pub fn test_run(&mut self, on: bool, note: bool) -> Vec<rs3_pad::mapper::TestPad> {
        self.mapper.set_test_run(on);
        self.mapper.set_test_note(note);
        self.mapper.take_test_verdicts()
    }
}

/// One frame of the pad, for the game's window.
pub(crate) fn feed(pad: &mut PadDriver, m: &mut x86_jit::Machine, dt: f32, lean: Option<rs3_pad::mapper::LeanSnap>) {
    let focused = win_api::window::take_focus(m);
    for e in pad.frame(dt, focused, lean) {
        win_api::window::push_event(m, e);
    }
}

/// The running SDL with the pads. It is started before the game boots, as the profile is seeded for
/// a pad then, and lasts as long as the game.
#[cfg(feature = "steam-controller")]
pub(crate) struct Reader {
    pads: Option<rs3_pad::sdl::Pads>,
    pin: PadPin,
}

#[cfg(feature = "steam-controller")]
impl Reader {
    pub fn start(mode: PadMode, pin: PadPin) -> Self {
        if mode == PadMode::Off {
            return Self { pads: None, pin };
        }
        let mut advised = false;
        if cfg!(target_os = "linux")
            && pin != PadPin::Gamepad
            && let Some(advice) = rs3_pad::detect::advice(&rs3_pad::detect::detect())
        {
            eprintln!("{advice}");
            advised = true;
        }
        let pads = rs3_pad::sdl::Pads::start();
        let mut pads = pads
            .map_err(|e| eprintln!("[pad] no pads, SDL does not start: {e}"))
            .ok();
        if let Some(pads) = &mut pads {
            pads.advised = advised;
        }
        let mut reader = Self { pads, pin };
        if mode == PadMode::On && reader.pads.is_some() && !reader.any() {
            eprintln!("[pad] none found yet; one that is switched on later is used");
        }
        reader
    }

    /// Whether a pad is there to play with.
    pub fn any(&mut self) -> bool {
        let pin = self.pin;
        self.pads.as_mut().is_some_and(|p| p.any(pin)) || self.receiver()
    }

    /// A Steam Controller's receiver whose pad SDL does not list, because it has sent nothing yet.
    fn receiver(&self) -> bool {
        cfg!(target_os = "linux")
            && self.pads.is_some()
            && self.pin != PadPin::Gamepad
            && matches!(
                rs3_pad::detect::detect(),
                rs3_pad::detect::Presence::Ready(_)
            )
    }
}

#[cfg(not(feature = "steam-controller"))]
pub(crate) struct Reader;

#[cfg(not(feature = "steam-controller"))]
impl Reader {
    pub fn start(mode: PadMode, _pin: PadPin) -> Self {
        if mode == PadMode::On {
            eprintln!(
                "[pad] this build has no controller support \
                 (rebuild with --features steam-controller)"
            );
        }
        Self
    }

    #[cfg(test)]
    pub fn any(&mut self) -> bool {
        false
    }
}

#[cfg(feature = "steam-controller")]
pub(crate) struct PadDriver {
    reader: Reader,
    map: Mapping,
    /// Possession changes seen as of the last frame.
    pawn_seen: u32,
    /// Haptic pulses SDL refused in a row; after a few the pad is left alone.
    haptic_fails: u8,
    /// The window had the focus in the last frame.
    focused: bool,
    /// Report timing and look counts for the telemetry, and the gaps not yet logged.
    meter: rs3_pad::telemetry::ReportMeter,
}

#[cfg(not(feature = "steam-controller"))]
pub(crate) struct PadDriver;

#[cfg(feature = "steam-controller")]
impl PadDriver {
    pub fn start(
        reader: Reader,
        gyro: GyroMode,
        layout: rs3_pad::layout::Layout,
        rose_mode: rs3_pad::mapper::RoseMode,
        aim_assist: u8,
        look: f32,
    ) -> Self {
        Self {
            reader,
            map: Mapping {
                mapper: None,
                gyro,
                layout,
                rose_mode,
                aim_assist,
                look,
            },
            pawn_seen: crate::aim::pawn_changes(),
            haptic_fails: 0,
            focused: true,
            meter: Default::default(),
        }
    }

    fn pad(&self) -> Option<&rs3_pad::sdl::SdlPad> {
        self.reader.pads.as_ref().and_then(|p| p.current())
    }

    /// What is connected, and how its reports are arriving (telemetry, the F10 line).
    pub fn status(&self) -> String {
        match self.pad() {
            Some(pad) => format!(
                "{} ({}), {}",
                pad.name,
                pad.kind.label(),
                self.meter.stats().line()
            ),
            None => "none".into(),
        }
    }

    /// The input telemetry now, while a pad is connected.
    pub fn input_stats(&self) -> Option<rs3_pad::telemetry::PadTelemetry> {
        self.pad().map(|_| self.meter.stats())
    }

    /// The gaps (ms with no new report from the pad) that ended since the last call.
    pub fn take_gaps(&mut self) -> Vec<f64> {
        self.meter.take_gaps()
    }

    /// The rose decisions since the last call.
    pub fn take_rose_log(&mut self) -> Vec<rs3_pad::mapper::RoseNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_rose_log())
    }

    /// The door decisions since the last call.
    pub fn take_door_log(&mut self) -> Vec<rs3_pad::mapper::DoorNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_door_log())
    }

    /// The LB tap decisions since the last call.
    pub fn take_lb_log(&mut self) -> Vec<rs3_pad::mapper::LbNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_lb_log())
    }

    /// The fast-order latch decisions since the last call.
    pub fn take_fast_log(&mut self) -> Vec<rs3_pad::mapper::FastNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_fast_log())
    }

    /// D-pad items and View chords since the last call (`pad_control` events).
    pub fn take_control_log(&mut self) -> Vec<rs3_pad::mapper::ControlNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_control_log())
    }

    /// The Zoom key changes since the last call (clock, reason, down).
    pub fn take_zoom_log(&mut self) -> Vec<(f64, rs3_pad::mapper::ZoomReason, bool)> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_zoom_log())
    }

    /// The menu-mode changes since the last call.
    pub fn take_menu_log(&mut self) -> Vec<rs3_pad::mapper::MenuNote> {
        self.map
            .mapper
            .as_mut()
            .map_or_else(Vec::new, |m| m.take_menu_log())
    }

    /// How the pad looked around in the last frame, while one is open.
    pub fn look(&self) -> Option<crate::aimdevice::PadLook> {
        self.map.mapper.as_ref().map(look_of)
    }

    /// What the on-screen command wheel shows.
    pub fn wheel_view(&self) -> Option<rs3_pad::mapper::WheelView> {
        self.map.mapper.as_ref().map(|m| m.wheel_view())
    }

    /// The TEST RUN's pad chords: on or off, the note box open or not; returns the verdicts the
    /// pad gave since the last call (the mapper's `testrun`).
    pub fn test_run(&mut self, on: bool, note: bool) -> Vec<rs3_pad::mapper::TestPad> {
        self.map.mapper.as_mut().map_or_else(Vec::new, |m| {
            m.set_test_run(on);
            m.set_test_note(note);
            m.take_test_verdicts()
        })
    }


    /// Host events for this frame. Without `focused` everything that is held is let go, the pads
    /// are the desktop's, and nothing that is done with them is for the game.
    pub fn frame(&mut self, dt: f32, focused: bool, lean: Option<rs3_pad::mapper::LeanSnap>) -> Vec<HostEvent> {
        use rs3_pad::choose::Polled;
        let pin = self.reader.pin;
        let Some(pads) = &mut self.reader.pads else {
            return Vec::new();
        };
        let had_focus = std::mem::replace(&mut self.focused, focused);
        if !focused {
            pads.rest();
            // The time without focus is no gap in the reports.
            self.meter = Default::default();
            return if had_focus { self.let_go() } else { Vec::new() };
        }
        let polled = pads.poll(pin);
        // After the poll, which may just have found the pad.
        if let Some(advice) = pads.take_advice() {
            eprintln!("[pad] {advice}");
        }
        let mut released = Vec::new();
        let mut state = match polled {
            Polled::None => return Vec::new(),
            Polled::Changed(first) => {
                match pads.current() {
                    Some(pad) => eprintln!(
                        "[pad] {:?} ({}) drives the game, gyro {}, {} trackpads",
                        pad.name,
                        pad.kind.label(),
                        if pad.has_gyro { "yes" } else { "no" },
                        pad.touchpads
                    ),
                    None => eprintln!("[pad] disconnected (reconnects when it is back)"),
                }
                self.haptic_fails = 0;
                self.meter = Default::default();
                let kind = pads.current().map(|p| p.kind);
                let by = pads.taken_with();
                released = self.map.change(kind, by);
                // The new pad's first input counts in this frame already.
                let Some(first) = first else {
                    return released;
                };
                first
            }
            Polled::State(state) => state,
        };
        let Some(mapper) = &mut self.map.mapper else {
            return released;
        };
        state.posture = crate::aim::posture_now();
        state.rose_mask = rose_mask_now();
        state.observing = observing_now();
        state.menu_up = menu_up_now();
        state.menu_lines = menu_lines_now();
        state.lean = lean;
        state.target_locked = crate::aim::lock_now().unwrap_or(false);
        state.game_speed = crate::aim::game_speed_now();
        let changes = crate::aim::pawn_changes();
        state.pawn_changed = changes != self.pawn_seen;
        self.pawn_seen = changes;
        let outs = mapper.update(&state, dt);
        set_aim_lock(mapper.aim_lock());
        for (t, heart) in pads.take_reports() {
            self.meter.report(t, heart);
        }
        let looked: u32 = outs
            .iter()
            .map(|o| match o {
                Out::MouseDelta { dx, dy } => dx.unsigned_abs() + dy.unsigned_abs(),
                _ => 0,
            })
            .sum();
        self.meter.frame(
            state.now,
            input_active(&state),
            state.rx.hypot(state.ry).min(1.0),
            looked,
        );
        if let Some(h) = mapper.take_haptic()
            && self.haptic_fails < 3
            && let Some(pad) = pads.current()
        {
            // A short rumble: a light tick on a new entry, a firmer pulse on a fire.
            let (lo, hi, ms) = match h {
                rs3_pad::mapper::Haptic::Tick => (0, 0x5000, 25),
                rs3_pad::mapper::Haptic::Fire => (0x6000, 0xA000, 70),
                rs3_pad::mapper::Haptic::Sent => (0x2000, 0x7000, 40),
                rs3_pad::mapper::Haptic::Refused => (0x9000, 0x1000, 220),
                rs3_pad::mapper::Haptic::Breach => (0xA000, 0xC000, 110),
            };
            if pad.rumble(lo, hi, ms) {
                self.haptic_fails = 0;
            } else {
                self.haptic_fails += 1;
                if self.haptic_fails == 3 {
                    eprintln!("[pad] SDL refused the haptic pulses: no tick on the wheel");
                }
            }
        }
        released.extend(outs.into_iter().map(out_to_host));
        released
    }

    /// Releases everything at exit.
    pub fn finish(&mut self) -> Vec<HostEvent> {
        self.map.change(None, 0)
    }

    /// The window lost the focus: nothing stays held.
    fn let_go(&mut self) -> Vec<HostEvent> {
        set_aim_lock(false);
        let mapper = self.map.mapper.as_mut();
        let outs = mapper.map(rs3_pad::Mapper::let_go).unwrap_or_default();
        outs.into_iter().map(out_to_host).collect()
    }
}

#[cfg(not(feature = "steam-controller"))]
impl PadDriver {
    pub fn start(
        _reader: Reader,
        _gyro: GyroMode,
        _layout: rs3_pad::layout::Layout,
        _rose_mode: rs3_pad::mapper::RoseMode,
        _aim_assist: u8,
        _look: f32,
    ) -> Self {
        Self
    }

    pub fn status(&self) -> String {
        "unsupported build".into()
    }

    pub fn wheel_view(&self) -> Option<rs3_pad::mapper::WheelView> {
        None
    }

    pub fn look(&self) -> Option<crate::aimdevice::PadLook> {
        None
    }

    pub fn input_stats(&self) -> Option<rs3_pad::telemetry::PadTelemetry> {
        None
    }

    pub fn take_gaps(&mut self) -> Vec<f64> {
        Vec::new()
    }

    pub fn take_zoom_log(&mut self) -> Vec<(f64, rs3_pad::mapper::ZoomReason, bool)> {
        Vec::new()
    }

    pub fn take_rose_log(&mut self) -> Vec<rs3_pad::mapper::RoseNote> {
        Vec::new()
    }

    pub fn take_menu_log(&mut self) -> Vec<rs3_pad::mapper::MenuNote> {
        Vec::new()
    }

    pub fn take_door_log(&mut self) -> Vec<rs3_pad::mapper::DoorNote> {
        Vec::new()
    }

    pub fn take_lb_log(&mut self) -> Vec<rs3_pad::mapper::LbNote> {
        Vec::new()
    }

    pub fn take_fast_log(&mut self) -> Vec<rs3_pad::mapper::FastNote> {
        Vec::new()
    }

    pub fn take_control_log(&mut self) -> Vec<rs3_pad::mapper::ControlNote> {
        Vec::new()
    }

    pub fn frame(&mut self, _dt: f32, _focused: bool, _lean: Option<rs3_pad::mapper::LeanSnap>) -> Vec<HostEvent> {
        Vec::new()
    }

    pub fn test_run(&mut self, _on: bool, _note: bool) -> Vec<rs3_pad::mapper::TestPad> {
        Vec::new()
    }

    pub fn finish(&mut self) -> Vec<HostEvent> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that publish a rose mask share one process-wide signal: they take turns.
    static SIGNAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn pad_outputs_become_the_matching_host_events() {
        let key = Out::Key {
            vk: 0x57,
            scan: 0x11,
            down: true,
        };
        assert_eq!(
            out_to_host(key),
            HostEvent::Key {
                vk: 0x57,
                scan: 0x11,
                down: true
            }
        );
        let btn = Out::MouseButton {
            button: 1,
            down: false,
        };
        assert_eq!(
            out_to_host(btn),
            HostEvent::MouseButton {
                button: 1,
                down: false
            }
        );
        assert_eq!(
            out_to_host(Out::MouseDelta { dx: -3, dy: 4 }),
            HostEvent::MouseDelta { dx: -3, dy: 4 }
        );
    }

    #[test]
    fn the_order_ack_bits_survive_the_signal_round_trip() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use rs3_pad::mapper::{ACK_BITS, ACK_BREACH, ACK_REFUSED, ACK_SENT, ROSE_TEAM};
        for mask in [ACK_SENT, ACK_REFUSED, ACK_BREACH, ACK_BITS | ROSE_TEAM] {
            set_rose_mask(Some(mask));
            assert_eq!(rose_mask_now(), Some(mask), "mask {mask:#x} survives the round trip");
        }
        set_rose_mask(None);
    }

    #[test]
    fn the_list_bit_reaches_the_mapper() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use rs3_pad::mapper::{STATE_LIST, list_up};
        set_rose_mask(Some(STATE_LIST));
        assert_eq!(rose_mask_now(), Some(STATE_LIST));
        assert!(list_up(rose_mask_now()));
        set_rose_mask(Some(0));
        assert!(!list_up(rose_mask_now()));
        set_rose_mask(None);
    }

    #[test]
    fn the_game_state_bits_reach_the_mapper() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use rs3_pad::mapper::{ROSE_DOOR, STATE_DOOR_AHEAD, STATE_MAP_UP, SIGNAL_BITS, door_ahead, map_up};
        for mask in [STATE_DOOR_AHEAD, STATE_MAP_UP, STATE_DOOR_AHEAD | STATE_MAP_UP, ROSE_DOOR | STATE_MAP_UP, SIGNAL_BITS] {
            set_rose_mask(Some(mask));
            assert_eq!(rose_mask_now(), Some(mask), "mask {mask:#x} survives the round trip");
        }
        set_rose_mask(Some(STATE_DOOR_AHEAD));
        assert!(door_ahead(rose_mask_now()));
        assert!(!map_up(rose_mask_now()));
        set_rose_mask(Some(STATE_MAP_UP));
        assert!(map_up(rose_mask_now()));
        assert!(!door_ahead(rose_mask_now()));
        set_rose_mask(Some(0));
        assert_eq!(rose_mask_now(), Some(0), "an empty mask is still a published one");
        set_rose_mask(None);
    }

    #[test]
    fn the_rose_signal_is_unknown_until_published_and_goes_stale() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_rose_mask(None);
        assert_eq!(rose_mask_now(), None);
        set_rose_mask(Some(0b10));
        assert_eq!(rose_mask_now(), Some(2));
        set_rose_mask(Some(0));
        assert_eq!(rose_mask_now(), Some(0), "published as none open");
        set_rose_mask(Some(16));
        assert_eq!(rose_mask_now(), Some(16));
        std::thread::sleep(ROSE_SIGNAL_FRESH + std::time::Duration::from_millis(100));
        assert_eq!(rose_mask_now(), None, "a stalled publisher counts as unknown");
        set_rose_mask(None);
    }

    #[test]
    fn the_menu_signal_round_trips_and_unknown_is_the_game() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_menu_up(None);
        assert_eq!(menu_up_now(), None);
        set_menu_up(Some(true));
        assert_eq!(menu_up_now(), Some(true));
        set_menu_up(Some(false));
        assert_eq!(menu_up_now(), Some(false));
        set_menu_up(None);
        assert_eq!(menu_up_now(), None);
    }

    #[test]
    fn a_pad_is_active_when_something_is_pushed() {
        let mut s = rs3_pad::PadState::default();
        assert!(!input_active(&s));
        s.rx = 0.5;
        assert!(input_active(&s));
        s.rx = 0.05;
        assert!(!input_active(&s), "inside the noise");
        s.buttons = rs3_pad::layout::Btn::South.bit();
        assert!(input_active(&s));
    }

    /// Review Focus 1 and 2 of the plan: a pad that is pulled out, or another pad that takes over,
    /// leaves nothing held.
    #[test]
    fn a_change_of_pad_releases_every_key() {
        let mut layout = rs3_pad::layout::Layout::default_rs3();
        layout.hold_aim = true;
        let mut map = Mapping {
            mapper: None,
            gyro: GyroMode::default(),
            layout,
            rose_mode: rs3_pad::mapper::RoseMode::Hold,
            aim_assist: 1,
            look: 1.0,
        };
        let frame = |map: &mut Mapping, s: &rs3_pad::PadState| -> Vec<HostEvent> {
            let mapper = map.mapper.as_mut().expect("a pad");
            let outs = mapper.update(s, 0.016);
            outs.into_iter().map(out_to_host).collect()
        };
        let down = |events: &[HostEvent]| -> Vec<(bool, u16, bool)> {
            let of = |e: &HostEvent| match *e {
                HostEvent::Key { vk, down, .. } => Some((true, u16::from(vk), down)),
                HostEvent::MouseButton { button, down } => Some((false, u16::from(button), down)),
                _ => None,
            };
            events.iter().filter_map(of).collect()
        };
        use rs3_pad::layout::Btn;
        const PULLED: u32 = Btn::LTrigger.bit() | Btn::RTrigger.bit();
        let pulled = rs3_pad::PadState {
            lt: 1.0,
            rt: 1.0,
            ..Default::default()
        };
        for to in [Some(Kind::Gamepad), Some(Kind::Wired), None] {
            assert!(map.change(Some(Kind::Puck), PULLED).is_empty());
            let held = down(&frame(&mut map, &pulled));
            assert_eq!(held.len(), 2, "fire and aim: {held:?}");
            assert!(held.iter().all(|h| h.2));
            let mut up = down(&map.change(to, PULLED));
            up.sort();
            let mut wanted: Vec<_> = held.iter().map(|h| (h.0, h.1, false)).collect();
            wanted.sort();
            assert_eq!(up, wanted);
            if to.is_some() {
                assert!(
                    frame(&mut map, &Default::default()).is_empty(),
                    "nothing is left"
                );
                assert_eq!(down(&frame(&mut map, &pulled)), held, "the new pad's own");
                assert_eq!(map.change(None, 0).len(), 2);
            }
            assert!(map.mapper.is_none());
        }
    }

    /// The whole way from a pad to what the game hears, with SDL's virtual pads. It is one test, as
    /// SDL stays on the thread that started it.
    #[cfg(feature = "steam-controller")]
    #[test]
    fn virtual_pads_drive_the_game() {
        let _turn = SIGNAL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_rose_mask(None);
        rs3_pad::virtual_pad::hide_real_pads();
        let reader = Reader::start(PadMode::On, PadPin::Gamepad);
        assert!(reader.pads.is_some(), "SDL");
        let mut d = PadDriver::start(
            reader,
            GyroMode::default(),
            rs3_pad::layout::Layout::default_rs3(),
            rs3_pad::mapper::RoseMode::Hold,
            1,
            1.0,
        );
        type Test = (&'static str, fn(&mut PadDriver));
        let tests: [Test; 7] = [
            ("unplugged in a chord", unplugged_in_a_chord),
            ("a trigger that takes over", a_trigger_that_takes_over),
            ("a chord that takes over", a_chord_that_takes_over),
            ("the old pad lets go first", the_old_pad_lets_go_first),
            (
                "focus lost in a chord",
                focus_lost_in_a_chord_releases_every_key,
            ),
            ("focus lost in a menu", focus_lost_in_a_menu),
            (
                "a Steam Controller that comes back",
                a_steam_controller_that_comes_back,
            ),
        ];
        let mut failed = Vec::new();
        for (name, test) in tests {
            set_menu_up(None);
            let run = std::panic::AssertUnwindSafe(|| test(&mut d));
            if std::panic::catch_unwind(run).is_err() {
                failed.push(name);
            }
        }
        set_menu_up(None);
        assert!(failed.is_empty(), "{failed:?}");
    }

    /// Unplugs its pad at the end, also after a failure.
    #[cfg(feature = "steam-controller")]
    struct Plugged(rs3_pad::virtual_pad::VirtualPad);

    #[cfg(feature = "steam-controller")]
    impl Drop for Plugged {
        fn drop(&mut self) {
            self.0.unplug();
        }
    }

    /// One frame: the keys (by number) and mouse buttons (from 0) that go down or up.
    #[cfg(feature = "steam-controller")]
    fn heard(d: &mut PadDriver) -> Vec<(u8, bool)> {
        let of = |e: &HostEvent| match *e {
            HostEvent::Key { vk, down, .. } => Some((vk, down)),
            HostEvent::MouseButton { button, down } => Some((button, down)),
            _ => None,
        };
        d.frame(0.016, true, None).iter().filter_map(of).collect()
    }

    /// The first pad drives the game, and the second is there and idle.
    #[cfg(feature = "steam-controller")]
    fn two_pads(d: &mut PadDriver) -> (Plugged, Plugged) {
        use rs3_pad::virtual_pad::{VirtualPad, XBOX, XBOX_2};
        while d.pad().is_some() {
            heard(d);
        }
        let first = Plugged(VirtualPad::plug(XBOX));
        heard(d);
        let second = Plugged(VirtualPad::plug(XBOX_2));
        for _ in 0..3 {
            assert!(heard(d).is_empty());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        (first, second)
    }

    /// SDL's numbers.
    #[cfg(feature = "steam-controller")]
    mod number {
        pub const B: i32 = 1;
        pub const RIGHT_X: i32 = 2;
        pub const RT: i32 = 5;
    }

    #[cfg(feature = "steam-controller")]
    fn unplugged_in_a_chord(d: &mut PadDriver) {
        use rs3_pad::virtual_pad::{VirtualPad, XBOX, XBOX_2};
        let ctrl = rs3_pad::Key::Ctrl.codes().0;
        for next in [false, true] {
            let pad = VirtualPad::plug(XBOX);
            let other = next.then(|| Plugged(VirtualPad::plug(XBOX_2)));
            assert!(d.frame(0.016, true, None).is_empty(), "the change");
            assert!(heard(d).is_empty());
            pad.press(number::B, true);
            assert!(heard(d).is_empty(), "B waits");
            pad.axis(number::RIGHT_X, 0.8);
            assert_eq!(heard(d), [(ctrl, true)]);
            pad.axis(number::RT, 1.0);
            assert_eq!(heard(d), [(0, true)]);
            pad.unplug();
            let mut up = heard(d);
            up.sort();
            assert_eq!(up, [(0, false), (ctrl, false)]);
            assert!(heard(d).is_empty(), "and nothing comes back");
            assert_eq!(d.pad().is_some(), next);
            drop(other);
            heard(d);
            heard(d);
        }
    }

    /// RT on the second pad is one click, in play and in a menu, however short it is.
    #[cfg(feature = "steam-controller")]
    fn a_trigger_that_takes_over(d: &mut PadDriver) {
        let mut wrong = Vec::new();
        for menu in [false, true] {
            for frames in [0, 1, 5] {
                let (_first, second) = two_pads(d);
                set_menu_up(Some(menu));
                second.0.axis(number::RT, 1.0);
                let mut events = Vec::new();
                for _ in 0..frames {
                    events.extend(heard(d));
                }
                second.0.axis(number::RT, 0.0);
                for _ in 0..20 {
                    events.extend(heard(d));
                }
                if events != [(0, true), (0, false)] {
                    wrong.push((menu, frames, events));
                }
                set_menu_up(None);
            }
        }
        assert!(wrong.is_empty(), "(menu, frames down, heard): {wrong:?}");
    }

    /// B on the second pad, with the stick after it, is the chord from the first press on.
    #[cfg(feature = "steam-controller")]
    fn a_chord_that_takes_over(d: &mut PadDriver) {
        let ctrl = rs3_pad::Key::Ctrl.codes().0;
        let mut wrong = Vec::new();
        for frames in [0, 1, 2] {
            let (_first, second) = two_pads(d);
            second.0.press(number::B, true);
            let mut events = Vec::new();
            for _ in 0..frames {
                events.extend(heard(d));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            second.0.axis(number::RIGHT_X, 0.4);
            // Past the time after which B alone would go prone.
            for _ in 0..50 {
                events.extend(heard(d));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if events != [(ctrl, true)] {
                wrong.push((frames, events));
            }
        }
        assert!(
            wrong.is_empty(),
            "(frames before the stick, heard): {wrong:?}"
        );
    }

    /// Fire held on the first pad, and fire on the second: up and down again, in one frame.
    #[cfg(feature = "steam-controller")]
    fn the_old_pad_lets_go_first(d: &mut PadDriver) {
        use rs3_pad::virtual_pad::{SONY, VirtualPad, XBOX};
        while d.pad().is_some() {
            heard(d);
        }
        let first = Plugged(VirtualPad::plug(XBOX));
        heard(d);
        let second = Plugged(VirtualPad::plug(SONY));
        heard(d);
        first.0.axis(number::RT, 1.0);
        assert_eq!(heard(d), [(0, true)]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        second.0.axis(number::RT, 1.0);
        assert_eq!(heard(d), [(0, false), (0, true)]);
        assert!(heard(d).is_empty());
        second.0.axis(number::RT, 0.0);
        assert_eq!(heard(d), [(0, false)]);
    }

    /// The game's window without the game. What reaches it is taken from its input log.
    #[cfg(feature = "steam-controller")]
    struct Window {
        m: x86_jit::Machine,
        _dir: tempfile::TempDir,
    }

    #[cfg(feature = "steam-controller")]
    impl Window {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut m = x86_jit::Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
            win_api::install(&mut m, win_api::ProcessConfig::new(dir.path(), dir.path()));
            let backend = win_api::window::HeadlessBackend::new(640, 480);
            win_api::install_window(&mut m, Box::new(backend));
            win_api::window::set_input_log(&mut m, true);
            Self { m, _dir: dir }
        }

        fn focus(&mut self, on: bool) {
            win_api::window::push_event(&mut self.m, HostEvent::Focus(on));
            win_api::window::pump_input(&mut self.m);
        }

        /// One turn of the frame loop: all that the pad gives to the window.
        fn frame(&mut self, d: &mut PadDriver) -> Vec<HostEvent> {
            win_api::window::take_input_log(&mut self.m);
            feed(d, &mut self.m, 0.016, None);
            win_api::window::pump_input(&mut self.m);
            win_api::window::take_input_log(&mut self.m)
        }
    }

    #[cfg(feature = "steam-controller")]
    fn alone(d: &mut PadDriver, ids: rs3_pad::virtual_pad::Ids) -> Plugged {
        while d.pad().is_some() {
            heard(d);
        }
        let pad = Plugged(rs3_pad::virtual_pad::VirtualPad::plug(ids));
        heard(d);
        assert!(d.pad().is_some());
        pad
    }

    #[cfg(feature = "steam-controller")]
    fn focus_lost_in_a_chord_releases_every_key(d: &mut PadDriver) {
        let ctrl = rs3_pad::Key::Ctrl.codes().0;
        // The focus stays away for some frames, or it is back before the pad is asked again.
        for quick in [false, true] {
            let mut w = Window::new();
            let pad = alone(d, rs3_pad::virtual_pad::XBOX);
            pad.0.press(number::B, true);
            w.frame(d);
            pad.0.axis(number::RIGHT_X, 0.8);
            w.frame(d);
            pad.0.axis(number::RT, 1.0);
            w.frame(d);
            w.focus(false);
            if quick {
                w.focus(true);
            }
            let mut up = w.frame(d);
            up.sort_by_key(|e| matches!(e, HostEvent::Key { .. }));
            let [
                HostEvent::MouseButton {
                    button: 0,
                    down: false,
                },
                HostEvent::Key {
                    vk, down: false, ..
                },
            ] = up[..]
            else {
                panic!("{up:?}");
            };
            assert_eq!(vk, ctrl);
            if !quick {
                // What is done meanwhile is not for the game.
                pad.0.press(number::B, false);
                pad.0.press(0, true);
                pad.0.axis(number::RIGHT_X, -1.0);
                for _ in 0..5 {
                    assert_eq!(w.frame(d), []);
                }
                pad.0.axis(number::RT, 0.0);
                pad.0.axis(number::RT, 1.0);
                w.focus(true);
            }
            pad.0.axis(number::RIGHT_X, 0.0);
            for _ in 0..40 {
                assert_eq!(w.frame(d), [], "{quick}");
            }
            // The pad is as good as before.
            pad.0.axis(number::RT, 0.0);
            assert_eq!(w.frame(d), []);
            pad.0.axis(number::RT, 1.0);
            let fire = HostEvent::MouseButton {
                button: 0,
                down: true,
            };
            assert_eq!(w.frame(d), [fire]);
            pad.0.axis(number::RT, 0.0);
            w.frame(d);
        }
    }

    #[cfg(feature = "steam-controller")]
    fn focus_lost_in_a_menu(d: &mut PadDriver) {
        let mut w = Window::new();
        let pad = alone(d, rs3_pad::virtual_pad::XBOX);
        set_menu_up(Some(true));
        w.frame(d);
        pad.0.press(0, true);
        let click = |down| HostEvent::MouseButton { button: 0, down };
        assert_eq!(w.frame(d), [click(true)]);
        w.focus(false);
        assert_eq!(w.frame(d), [click(false)]);
        pad.0.press(0, false);
        pad.0.press(0, true);
        assert_eq!(w.frame(d), []);
        w.focus(true);
        assert_eq!(w.frame(d), []);
        pad.0.press(0, false);
        assert_eq!(w.frame(d), []);
        pad.0.press(0, true);
        assert_eq!(w.frame(d), [click(true)]);
        pad.0.press(0, false);
        w.frame(d);
        set_menu_up(None);
    }

    #[cfg(feature = "steam-controller")]
    fn a_steam_controller_that_comes_back(d: &mut PadDriver) {
        use rs3_pad::virtual_pad::STEAM;
        while d.pad().is_some() {
            heard(d);
        }
        let pin = std::mem::replace(&mut d.reader.pin, PadPin::Auto);
        let mut w = Window::new();
        let pad = alone(d, STEAM);
        pad.0.axis(number::RT, 1.0);
        let fire = |down| HostEvent::MouseButton { button: 0, down };
        assert_eq!(w.frame(d), [fire(true)]);
        w.focus(false);
        assert_eq!(w.frame(d), [fire(false)]);
        assert!(!pad.0.is_open());
        assert_eq!(w.frame(d), []);
        w.focus(true);
        // RT is still down when the pad is open again.
        for _ in 0..30 {
            assert_eq!(w.frame(d), []);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(pad.0.is_open());
        pad.0.axis(number::RT, 0.0);
        w.frame(d);
        pad.0.axis(number::RT, 1.0);
        assert_eq!(w.frame(d), [fire(true)]);
        drop(pad);
        w.frame(d);
        d.reader.pin = pin;
    }

    #[test]
    fn a_driver_that_is_off_reads_nothing() {
        let mut reader = Reader::start(PadMode::Off, PadPin::Auto);
        assert!(!reader.any());
        let mut d = PadDriver::start(
            reader,
            GyroMode::default(),
            rs3_pad::layout::Layout::default_rs3(),
            rs3_pad::mapper::RoseMode::Hold,
            1,
            1.0,
        );
        assert!(d.frame(0.016, true, None).is_empty());
        assert!(d.finish().is_empty());
    }
}
