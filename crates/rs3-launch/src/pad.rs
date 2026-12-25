//! Steam Controller input for the frame loop: pad events become the same host events a
//! keyboard and mouse produce. The mapping lives in `rs3-pad`; this is the glue.

use rs3_pad::Out;
use rs3_pad::gyro::GyroMode;
use win_api::window::HostEvent;

/// Whether to read a Steam Controller.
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

/// How often a missing pad is looked for again: one switched on, woken or reconnected over
/// Bluetooth mid-game is picked up (until it is, it stays in its own mouse/keyboard mode).
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
pub(crate) const RECONNECT_SECS: f32 = 2.0;

/// Paces the reconnect attempts.
#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
#[derive(Debug, Default)]
pub(crate) struct Reconnect {
    waited: f32,
}

#[cfg_attr(not(feature = "steam-controller"), allow(dead_code))]
impl Reconnect {
    /// True once [`RECONNECT_SECS`] have passed since the last attempt.
    pub fn due(&mut self, dt: f32) -> bool {
        self.waited += dt;
        if self.waited >= RECONNECT_SECS {
            self.waited = 0.0;
            true
        } else {
            false
        }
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

    /// Host events for this frame. The clock is the sum of the frames' `dt`.
    pub fn frame(&mut self, dt: f32) -> Vec<HostEvent> {
        let mut state = self.pad.state(self.frame);
        self.frame += 1;
        self.clock += f64::from(dt);
        state.now = self.clock;
        state.posture = crate::aim::posture_now();
        state.rose_mask = rose_mask_now();
        state.observing = observing_now();
        state.menu_up = menu_up_now();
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

#[cfg(feature = "steam-controller")]
pub(crate) struct PadDriver {
    live: Option<(rs3_pad::sdl::SdlPad, rs3_pad::Mapper)>,
    mode: PadMode,
    gyro: GyroMode,
    layout: rs3_pad::layout::Layout,
    rose_mode: rs3_pad::mapper::RoseMode,
    /// The player's aim-assist setting (0 off).
    aim_assist: u8,
    /// The player's look speed for the pad (`pad_look_sensitivity`).
    look: f32,
    /// Possession changes seen as of the last frame.
    pawn_seen: u32,
    retry: Reconnect,
    /// Haptic pulses SDL refused in a row; after a few the pad is left alone.
    haptic_fails: u8,
    /// Report timing and look counts for the telemetry, and the gaps not yet logged.
    meter: rs3_pad::telemetry::ReportMeter,
}

#[cfg(feature = "steam-controller")]
fn open_pad(
    gyro: GyroMode,
    layout: &rs3_pad::layout::Layout,
    rose_mode: rs3_pad::mapper::RoseMode,
    aim_assist: u8,
    look: f32,
    quiet: bool,
) -> Option<(rs3_pad::sdl::SdlPad, rs3_pad::Mapper)> {
    match rs3_pad::sdl::SdlPad::open() {
        Ok(Some(pad)) => {
            eprintln!(
                "Steam Controller: {:?} ({}), gyro {}, {} trackpads",
                pad.name,
                pad.kind.label(),
                if pad.has_gyro { "yes" } else { "no" },
                pad.touchpads
            );
            let mut cfg = rs3_pad::mapper::MapperCfg::default();
            cfg.gyro.mode = gyro;
            cfg.layout = layout.clone();
            cfg.rose_mode = rose_mode;
            cfg.assist = rs3_pad::mapper::AssistCfg::for_level(aim_assist);
            cfg.look_scale = look;
            Some((pad, rs3_pad::Mapper::new(cfg)))
        }
        Ok(None) => None,
        Err(e) => {
            if !quiet {
                eprintln!("Steam Controller: SDL error: {e}");
            }
            None
        }
    }
}

#[cfg(not(feature = "steam-controller"))]
pub(crate) struct PadDriver;

#[cfg(feature = "steam-controller")]
impl PadDriver {
    pub fn start(
        mode: PadMode,
        gyro: GyroMode,
        layout: rs3_pad::layout::Layout,
        rose_mode: rs3_pad::mapper::RoseMode,
        aim_assist: u8,
        look: f32,
    ) -> Self {
        let mut d = Self {
            live: None,
            mode,
            gyro,
            layout,
            rose_mode,
            aim_assist,
            look,
            pawn_seen: crate::aim::pawn_changes(),
            retry: Reconnect::default(),
            haptic_fails: 0,
            meter: Default::default(),
        };
        if mode == PadMode::Off {
            return d;
        }
        let presence = rs3_pad::detect::detect();
        if let Some(advice) = rs3_pad::detect::advice(&presence) {
            eprintln!("{advice}");
        }
        if presence.worth_opening() {
            d.live = open_pad(gyro, &d.layout, rose_mode, aim_assist, look, false);
        }
        if d.live.is_none() && mode == PadMode::On {
            eprintln!("Steam Controller: none found (looking again every {RECONNECT_SECS} s)");
        }
        d
    }

    /// What is connected, and how its reports are arriving (telemetry, the F10 line).
    pub fn status(&self) -> String {
        match &self.live {
            Some((pad, _)) => format!(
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
        self.live.as_ref().map(|_| self.meter.stats())
    }

    /// The gaps (ms with no new report from the pad) that ended since the last call.
    pub fn take_gaps(&mut self) -> Vec<f64> {
        self.meter.take_gaps()
    }

    /// The rose decisions since the last call.
    pub fn take_rose_log(&mut self) -> Vec<rs3_pad::mapper::RoseNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_rose_log())
    }

    /// The door decisions since the last call.
    pub fn take_door_log(&mut self) -> Vec<rs3_pad::mapper::DoorNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_door_log())
    }

    /// The LB tap decisions since the last call.
    pub fn take_lb_log(&mut self) -> Vec<rs3_pad::mapper::LbNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_lb_log())
    }

    /// The fast-order latch decisions since the last call.
    pub fn take_fast_log(&mut self) -> Vec<rs3_pad::mapper::FastNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_fast_log())
    }

    /// D-pad items and View chords since the last call (`pad_control` events).
    pub fn take_control_log(&mut self) -> Vec<rs3_pad::mapper::ControlNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_control_log())
    }

    /// The Zoom key changes since the last call (clock, reason, down).
    pub fn take_zoom_log(&mut self) -> Vec<(f64, rs3_pad::mapper::ZoomReason, bool)> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_zoom_log())
    }

    /// The menu-mode changes since the last call.
    pub fn take_menu_log(&mut self) -> Vec<rs3_pad::mapper::MenuNote> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| m.take_menu_log())
    }

    /// How the pad looked around in the last frame, while one is open.
    pub fn look(&self) -> Option<crate::aimdevice::PadLook> {
        self.live.as_ref().map(|(_, m)| look_of(m))
    }

    /// What the on-screen command wheel shows.
    pub fn wheel_view(&self) -> Option<rs3_pad::mapper::WheelView> {
        self.live.as_ref().map(|(_, m)| m.wheel_view())
    }

    /// The TEST RUN's pad chords: on or off, the note box open or not; returns the verdicts the
    /// pad gave since the last call (the mapper's `testrun`).
    pub fn test_run(&mut self, on: bool, note: bool) -> Vec<rs3_pad::mapper::TestPad> {
        self.live.as_mut().map_or_else(Vec::new, |(_, m)| {
            m.set_test_run(on);
            m.set_test_note(note);
            m.take_test_verdicts()
        })
    }


    /// Host events for this frame.
    pub fn frame(&mut self, dt: f32) -> Vec<HostEvent> {
        // The cheap sysfs scan first: opening SDL stalls this thread for about 200 ms, and with no
        // pad on the machine it would do so every RECONNECT_SECS.
        if self.live.is_none()
            && self.mode != PadMode::Off
            && self.retry.due(dt)
            && rs3_pad::detect::detect().worth_opening()
        {
            self.live = open_pad(self.gyro, &self.layout, self.rose_mode, self.aim_assist, self.look, true);
        }
        let Some((pad, mapper)) = &mut self.live else {
            return Vec::new();
        };
        match pad.poll() {
            Some(mut state) => {
                state.posture = crate::aim::posture_now();
                state.rose_mask = rose_mask_now();
                state.observing = observing_now();
                state.menu_up = menu_up_now();
                state.target_locked = crate::aim::lock_now().unwrap_or(false);
                state.game_speed = crate::aim::game_speed_now();
                let changes = crate::aim::pawn_changes();
                state.pawn_changed = changes != self.pawn_seen;
                self.pawn_seen = changes;
                let outs = mapper.update(&state, dt);
                set_aim_lock(mapper.aim_lock());
                for (t, heart) in pad.take_reports() {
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
                let ev = outs.into_iter().map(out_to_host).collect();
                if let Some(h) = mapper.take_haptic()
                    && self.haptic_fails < 3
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
                ev
            }
            None => {
                eprintln!("Steam Controller: disconnected (reconnects when it is back)");
                let ev = mapper.release_all().into_iter().map(out_to_host).collect();
                self.live = None;
                self.meter = Default::default();
                ev
            }
        }
    }

    /// Releases everything at exit.
    pub fn finish(&mut self) -> Vec<HostEvent> {
        self.live
            .as_mut()
            .map(|(_, m)| m.release_all().into_iter().map(out_to_host).collect())
            .unwrap_or_default()
    }
}

#[cfg(not(feature = "steam-controller"))]
impl PadDriver {
    pub fn start(
        mode: PadMode,
        _gyro: GyroMode,
        _layout: rs3_pad::layout::Layout,
        _rose_mode: rs3_pad::mapper::RoseMode,
        _aim_assist: u8,
        _look: f32,
    ) -> Self {
        if mode == PadMode::On {
            eprintln!(
                "Steam Controller: this build has no controller support \
                 (rebuild with --features steam-controller)"
            );
        }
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

    pub fn frame(&mut self, _dt: f32) -> Vec<HostEvent> {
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

    #[test]
    fn reconnect_is_tried_every_two_seconds() {
        let mut r = Reconnect::default();
        assert!(!r.due(1.0));
        assert!(r.due(1.5), "2 s since the pad went away");
        assert!(!r.due(1.9));
        assert!(r.due(0.2));
    }

    #[test]
    fn a_driver_that_is_off_reads_nothing() {
        let mut d = PadDriver::start(
            PadMode::Off,
            GyroMode::default(),
            rs3_pad::layout::Layout::default_rs3(),
            rs3_pad::mapper::RoseMode::Hold,
            1,
            1.0,
        );
        assert!(d.frame(0.016).is_empty());
        assert!(d.finish().is_empty());
    }
}
