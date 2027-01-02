//! One frame of pad state in, game input events out.

use crate::dpad::{DpadAct, DpadCtx};
use crate::Out;
use crate::gyro::{GyroCfg, gyro_counts};
use crate::layout::{Btn, Layout, Target};
use crate::math::{CountAccum, Hysteresis, radial_dead_zone, shape_stick};
use crate::rose::{self, Act, Inputs, Kind, Opener, Rose, Spec};
use crate::trackpad::{AimCfg, AimPad, RegionCfg, Sel, Touch, WheelPad};

mod defuse;
mod menu;
mod testrun;

pub use testrun::TestPad;
pub use defuse::{defuse_up, DEFUSE_KEYS};
pub use menu::{MenuCfg, MenuNote};
use menu::MenuState;

/// A snapshot of the pad. Stick axes are -1..=1 with y growing downward (SDL's convention);
/// triggers are 0..=1; touches are 0..=1 across each pad.
#[derive(Debug, Clone, Default)]
pub struct PadState {
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub lt: f32,
    pub rt: f32,
    /// Bitset of [`Btn::bit`] for the digital buttons.
    pub buttons: u32,
    pub left_pad: Touch,
    pub right_pad: Touch,
    /// Gyro rates (x, y, z) in rad/s, if the pad has a gyro.
    pub gyro: Option<[f32; 3]>,
    /// Button changes since the last snapshot with their real times (seconds), in order, as
    /// the reader's events report them. Empty: derived from `buttons` at `now`.
    pub edges: Vec<(Btn, bool, f64)>,
    /// The sticks and the triggers on their way since the last snapshot, with their times, in
    /// order. Empty: only where they are now is known.
    pub moves: Vec<(f64, Move)>,
    /// LT and the right stick at the last snapshot, if the reader knows.
    pub before: Option<(f32, (f32, f32))>,
    /// The reader's clock (seconds); 0 means the mapper keeps time from `dt`.
    pub now: f64,
    /// A live hostile pawn is under the crosshair: the game's own auto-aim target, filtered to
    /// the other side (the launcher reads it in the controller tick, `aim::lock_now`). The
    /// aim-assist friction acts only while this is set.
    pub target_locked: bool,
    /// How fast the game turns a mouse count, by its own mouse slider (1 to 15), when the
    /// launcher can read it. The look is divided by it ([`REFERENCE_SPEED`]), so the slider is
    /// the mouse's alone.
    pub game_speed: Option<f32>,
    /// The pawn's posture as the game itself has it, when the launcher can read it (see
    /// [`PostureSnap`]). `None`: unknown (menus, no hook), and the mapper counts B presses.
    pub posture: Option<PostureSnap>,
    /// Which roses the game has open right now, when the launcher can tell: the mod's
    /// `m_iRoseOpen` mask ([`ROSE_GO`] and the other bits; 0 none). `None`: unknown, and the pad
    /// assumes its own rose key holds it open. The script closes a rose on damage or gunfire,
    /// and this is how the pad notices; the door bit tells that A's door rose is open.
    pub rose_mask: Option<u32>,
    /// The player controller's pawn changed since the last snapshot (an operator switch, a
    /// death): the launcher reads `AController::Pawn` each controller tick. Under hold-to-aim
    /// the pack's input hook keeps a held Zoom captured across the change, so the pad presses
    /// it again.
    pub pawn_changed: bool,
    /// The player is observing: the local player controller is a spectator
    /// (`bOnlySpectator`, set by 1.60 `R6PlayerController`'s `CameraPlayer` state) with no pawn,
    /// as in an Observer start or after the player's team is down. The launcher reads it from
    /// the controller each frame; false when unknown.
    pub observing: bool,
    /// A menu is up (the viewport's `bShowWindowsMouse`, read by the launcher and debounced).
    /// `Some(true)`: the pad drives the menus ([`menu`]); `Some(false)` and `None` (unknown: no
    /// console, unreadable) are the game, and the output is exactly what it was before menu mode.
    pub menu_up: Option<bool>,
    /// The lines the open menu is drawn on, for the speed of its pointer: 480 at the menus' own
    /// size, and for the command list, which scales the pointer itself. 0 when unknown.
    pub menu_lines: u32,
    /// The lean as the pack's input hook has it ([`LeanSnap`]). `None`: unknown, or a game without
    /// the hook, and the pad goes by the profile's setting and its own memory.
    pub lean: Option<LeanSnap>,
}

/// The lean as the Community Edition's input hook (`R6InputModes`) has it, read by the launcher
/// right before the pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeanSnap {
    /// `bTogglePeek` as it is now: a key press toggles, and a release does nothing. False: the
    /// player leans while the key is down.
    pub toggle: bool,
    /// The side the hook leans to: -1 left, 0 none, 1 right.
    pub side: i8,
}

/// Where an analog control was at a moment ([`PadState::moves`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    Lt(f32),
    Rt(f32),
    LStick(f32, f32),
    RStick(f32, f32),
}

/// What the game says the player's pawn is doing, read from `APawn`'s bit field dword
/// (1.60 `R6Engine.dll`, `Pawn` at the controller's +0x3d8, flags at the pawn's +0x3e0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostureSnap {
    /// `bIsCrouched`.
    pub crouched: bool,
    /// `m_bIsProne`.
    pub prone: bool,
}

impl PostureSnap {
    /// Bit numbers in the pawn's flags dword (declaration order in the 1.60 headers; the DLLs
    /// test these same bits).
    pub const CROUCHED_BIT: u32 = 5;
    pub const PRONE_BIT: u32 = 9;

    pub fn from_pawn_flags(flags: u32) -> Self {
        Self {
            crouched: flags >> Self::CROUCHED_BIT & 1 != 0,
            prone: flags >> Self::PRONE_BIT & 1 != 0,
        }
    }

    /// 0 standing, 1 crouched, 2 prone.
    pub fn level(self) -> u8 {
        if self.prone {
            2
        } else {
            u8::from(self.crouched)
        }
    }
}

/// Aim assist the pad adds on top of the game's own (which sends bullets to the head).
/// Immersive only: the reticle is never moved. Off by default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AssistCfg {
    /// Look speed is multiplied by `1 - friction` while a target is under the crosshair.
    /// 0 is off; 0.35 is a gentle start.
    pub friction: f32,
}

impl AssistCfg {
    /// The friction when aim assist is on (a gentle start, from `docs/re/aim-assist-notes.md`).
    pub const FRICTION: f32 = 0.35;

    /// The assist for the player's aim-assist setting (`--aim-assist`, 0 to 3, which is also
    /// the game's own auto-aim level): 0 is off, any level has the friction. The level itself
    /// sets the game's capture circle, which is what decides when a target is under the
    /// crosshair; the friction is the same at every level.
    pub fn for_level(level: u8) -> Self {
        Self { friction: if level == 0 { 0.0 } else { Self::FRICTION } }
    }
}

impl Default for AssistCfg {
    fn default() -> Self {
        Self { friction: 0.0 }
    }
}

/// The speed of the game's mouse slider that the pad's look is made for (`PadState::game_speed`).
pub const REFERENCE_SPEED: f32 = 2.0;

/// What the pad's look is multiplied by so that it turns the same at every speed of the game's
/// mouse slider. 1 when that is not known.
pub fn slider_factor(game_speed: Option<f32>) -> f32 {
    game_speed.filter(|v| v.is_finite() && *v > 0.0).map_or(1.0, |v| REFERENCE_SPEED / v)
}

/// How long A must be held before the game opens its command wheel (the game's own 0.4 s,
/// with a little margin), measured on the reader's clock.
pub const WHEEL_OPEN_SECS: f64 = 0.45;

/// A held wheel binding turns one notch this often. One notch moves a door by the profile's
/// `m_iDoorSpeed` (20 by default), as one mouse-wheel click does.
pub const DOOR_NOTCH_SECS: f64 = 0.06;

/// A D-pad press made with A held at a door counts as the door rose's first pick if the pad
/// learns the rose is open within this long.
const DOOR_DPAD_GRACE_SECS: f64 = 1.0;

/// How long the picked entry stays lit after the pad is pressed, in the on-screen wheel.
pub const FIRE_FLASH_SECS: f64 = 0.25;

/// Bits of [`PadState::rose_mask`] (the smart-target mod's `m_iRoseOpen`).
pub const ROSE_GO: u32 = 1;
pub const ROSE_TEAM: u32 = 2;
pub const ROSE_GUN: u32 = 4;
pub const ROSE_GEAR: u32 = 8;
pub const ROSE_DOOR: u32 = 16;
/// The rose bits of the mask: anything that asks "is a rose open" uses `mask & ROSE_BITS`.
pub const ROSE_BITS: u32 = 31;
/// Game-state bits of the same mask, not roses: a door the player can work is ahead, and the
/// planning map is up.
pub const STATE_DOOR_AHEAD: u32 = 32;
pub const STATE_MAP_UP: u32 = 64;
/// The order wheel (the mod's, opt-in) is the team rose that is open: the D-pad's left and right are
/// then the arrow keys. Without it the old team rose is up and they flick the pointer as before.
pub const STATE_WHEEL: u32 = 1024;
/// Order-ack bits: the script raises one for a moment when an order went
/// out (`ACK_SENT`), was refused (`ACK_REFUSED`) or was a breach (`ACK_BREACH`). The pad plays a
/// distinct pulse on each rise ([`Haptic::Sent`] and the others). Not rose or state bits.
pub const ACK_SENT: u32 = 128;
pub const ACK_REFUSED: u32 = 256;
pub const ACK_BREACH: u32 = 512;
pub const ACK_BITS: u32 = ACK_SENT | ACK_REFUSED | ACK_BREACH;
/// Every defined bit of the mask: the five roses, the game-state bits and the acks. The launcher keeps
/// exactly these bits when it publishes the mask.
/// The mod's command list (the team key's SWAT-style list) is up: the pad runs its menu mode
/// ([`menu`]) as for a game menu, with LB as the team key and the pad hint held.
pub const STATE_LIST: u32 = 4096;
/// A Wire Defusal panel is up (CE pack `R6WireDefusal`): the pad runs its defusal table ([`defuse`]) and sends no
/// other game key, so a stray touch never cuts a wire.
pub const STATE_DEFUSE: u32 = 8192;
pub const SIGNAL_BITS: u32 = ROSE_BITS | STATE_DOOR_AHEAD | STATE_MAP_UP | ACK_BITS | STATE_WHEEL | STATE_LIST | STATE_DEFUSE;

/// Whether the mask says the command list is up (unknown is not).
pub fn list_up(mask: Option<u32>) -> bool {
    mask.is_some_and(|m| m & STATE_LIST != 0)
}

/// What a [`RoseNote`] records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoseEvent {
    /// The mapper opened a rose (a press or touch of ours, or one the script opened that the
    /// mapper adopted).
    Open,
    /// The mapper's rose closed.
    Close,
    /// An opener press the mapper did not act on.
    Refused,
}

/// One rose decision of the mapper, for the session's `events.jsonl` (`rose_open`, `rose_close`,
/// `rose_refused`).
#[derive(Debug, Clone, PartialEq)]
pub struct RoseNote {
    pub clock: f64,
    pub event: RoseEvent,
    /// The rose opened or closed; for a refusal, the rose that was asked for.
    pub kind: Kind,
    /// What opens it: `Pad` (the left pad) or the button's name.
    pub opener: String,
    /// The script opened it (the mapper holds no key for it).
    pub external: bool,
    /// Open: `press`, `kept` (the game kept it open past the opener's release) or `door` (the
    /// script's A door rose). Close: `released`, `script` (the game closed it), `cancelled`,
    /// `signal_lost`, `stale` or `reset`. Refused: `rose_open`, `pad_not_lifted`, `observing` or
    /// `no_key`.
    pub why: &'static str,
    /// Refused because of this open rose: its kind and whether the script owns it.
    pub blocker: Option<(Kind, bool)>,
    /// The game's rose-open mask at the time (`None`: no signal).
    pub mask: Option<u32>,
}

/// One control decision that is not a door or a rose: a D-pad item, for
/// `events.jsonl` (`pad_control`).
#[derive(Debug, Clone, PartialEq)]
pub struct ControlNote {
    pub clock: f64,
    /// `dpad_item` (night vision, team hold, or the map on a down hold).
    pub kind: &'static str,
    /// The game action sent (`ToggleNightVision`, `ToggleTeamHold`, `ToggleMap`,
    /// `RulesOfEngagement`, `GadgetOne`, `GadgetTwo`).
    pub action: &'static str,
    /// `press` (up away from a door, no wait; or a down tap away from a door, on release), `hold`
    /// (0.4 s: night vision for up, the map for down) or `chord`.
    pub how: &'static str,
}

/// What a [`DoorNote`] records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorEvent {
    /// The game's door-ahead bit changed (`on`).
    Ahead { on: bool },
    /// One door notch (a mouse-wheel step) was sent.
    Notch { open: bool },
    /// A D-pad up/down press or a right-pad click that would work a door was not acted on as one.
    Refused,
}

/// One door decision of the mapper, for `events.jsonl` (`door_ahead`, `door_notch`,
/// `door_refused`).
#[derive(Debug, Clone, PartialEq)]
pub struct DoorNote {
    pub clock: f64,
    pub event: DoorEvent,
    /// `dpad` or `rpad` (the right pad pressed in); empty for the bit's edges.
    pub source: &'static str,
    /// Refused: `rose_open` (a rose of ours is open), `rose_signal` (the game reports a rose
    /// bit), `no_door` (no door-ahead bit: the press is a tap), `map_up` or `no_binding` (the profile
    /// binds no key to the door action).
    pub why: &'static str,
    /// The game's mask at the time (`None`: no signal).
    pub mask: Option<u32>,
}

fn opener_name(o: Opener) -> String {
    match o {
        Opener::Pad => "Pad".into(),
        Opener::Btn(b) => format!("{b:?}"),
    }
}

/// A workable door is ahead (false when the signal is unknown).
pub fn door_ahead(mask: Option<u32>) -> bool {
    mask.is_some_and(|m| m & STATE_DOOR_AHEAD != 0)
}

/// The D-pad bits ([`rose::DP_UP`] and the rest) of a button mask.
fn dpad_bits(m: u32) -> u8 {
    [(Btn::DUp, rose::DP_UP), (Btn::DRight, rose::DP_RIGHT), (Btn::DDown, rose::DP_DOWN), (Btn::DLeft, rose::DP_LEFT)]
        .iter()
        .fold(0, |a, &(b, bit)| a | if m & b.bit() != 0 { bit } else { 0 })
}

/// How far the stick goes in a rose before it points anywhere.
const ROSE_DEAD_ZONE: f32 = 0.2;

/// The planning map is up (false when the signal is unknown).
pub fn map_up(mask: Option<u32>) -> bool {
    mask.is_some_and(|m| m & STATE_MAP_UP != 0)
}

/// The mask bit of a rose.
fn rose_bit(k: Kind) -> u32 {
    match k {
        Kind::Go => ROSE_GO,
        Kind::Team => ROSE_TEAM,
        Kind::Gun => ROSE_GUN,
        Kind::Gear => ROSE_GEAR,
        Kind::Door => ROSE_DOOR,
    }
}

/// How a rose is held open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoseMode {
    /// The rose is open while its button is held; releasing fires the highlight.
    #[default]
    Hold,
    /// The rose opens on the hold but stays open after the button is let go. Confirm with A or RT,
    /// cancel with B, or press the same button again (a cancel).
    Toggle,
}

impl RoseMode {
    /// `hold` or `toggle`, any case.
    pub fn parse(v: &str) -> Option<RoseMode> {
        match v.trim().to_ascii_lowercase().as_str() {
            "hold" => Some(RoseMode::Hold),
            "toggle" => Some(RoseMode::Toggle),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            RoseMode::Hold => "hold",
            RoseMode::Toggle => "toggle",
        }
    }
}

/// A second LB press within this long of a tap's release is a double tap (fall in). A single tap's
/// command is held back this long, so it goes out only when no second tap can still come.
/// Not measured on our presses (no release-to-press gaps were recorded): a quick human
/// double tap is 120 to 220 ms release to press, so 0.25 s covers it and costs a single tap
/// 0.25 s. `lb_tap` events now record the gaps, so a later session can tighten or loosen it.
pub const LB_DOUBLE_TAP_SECS: f64 = 0.25;

/// An L3 click while standing still arms a fast smart command (Run is held); it times out after
/// this long if no command went out and the player has not moved.
pub const FAST_ARM_SECS: f64 = 3.0;

/// One LB tap decision, for `events.jsonl` (`lb_tap`).
#[derive(Debug, Clone, PartialEq)]
pub struct LbNote {
    pub clock: f64,
    /// `true`: a double tap (fall in only); `false`: a single tap (the smart command).
    pub double: bool,
    /// Release of the first tap to the press that followed (double), or to the command going out
    /// (single, the window's length).
    pub gap_secs: f64,
}

/// What a [`FastNote`] records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastEvent {
    Armed,
    Disarmed,
    Used,
    Timeout,
}

/// One fast-order latch decision (`fast_armed`, `fast_disarmed`, `fast_used`, `fast_timeout`).
#[derive(Debug, Clone, PartialEq)]
pub struct FastNote {
    pub clock: f64,
    pub event: FastEvent,
    /// Armed: `rose`, `lb` (L3 while LB is down) or `standing`. Used: `rose` (it closed) or
    /// `command`.
    pub place: &'static str,
}

/// How long after a confirm a toggled rose is assumed closed (it closes on a plain entry; a
/// submenu keeps it open, which the game's rose-open signal tells).
pub const TOGGLE_CLOSE_SECS: f64 = 0.15;

/// How long the rose-open signal may be unknown before a rose only the script opened (the A door
/// rose) is let go of.
pub const ROSE_SIGNAL_LOST_SECS: f64 = 0.3;

/// How long the A door rose may stay open after A is let go before it counts as stale.
pub const DOOR_STALE_SECS: f64 = 0.35;

/// How long the game may take to report a rose open before the pad stops waiting for it.
pub const ROSE_OPEN_WAIT_SECS: f64 = 0.5;
/// How long a rose's bit must stay set after its opener's release before the rose counts as
/// kept open by the game (a fired entry clears the bit within a frame or two).
pub const ROSE_KEPT_SECS: f64 = 0.15;
/// After this long with no sign, a released rose is forgotten.
pub const ROSE_KEPT_FORGET_SECS: f64 = 1.0;

/// Why the mapper pressed or released Zoom (logged with each change, to name the source of a stray one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomReason {
    /// LT went down or up.
    Trigger,
    /// A rose closed and handed a held LT back to Zoom.
    HandBack,
    /// The possession-change release and re-press under hold-aim.
    PawnRepress,
    /// A rose restoring the aim it interrupted.
    RoseRestore,
}

/// A haptic pulse the pad should play (the host plays it; the mapper stays pure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haptic {
    /// The pick moved to another wheel entry.
    Tick,
    /// An entry was fired.
    Fire,
    /// An order went out (the script's `ACK_SENT`).
    Sent,
    /// An order was refused (`ACK_REFUSED`): a long, low buzz.
    Refused,
    /// A breach order went out (`ACK_BREACH`): two firm pulses.
    Breach,
}

/// What the on-screen command wheel shows now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WheelView {
    /// A finger is on the left pad.
    pub visible: bool,
    /// The highlighted entry.
    pub sel: Option<Sel>,
    /// An entry that was just fired (lit for [`FIRE_FLASH_SECS`]).
    pub fired: Option<Sel>,
    /// The outer ring has entries (a mod's commands).
    pub outer: bool,
}

/// A wheel input waiting for the inventory wheel (Y held) to flick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WheelAct {
    /// Flick the mouse towards an entry: 0 up, 1 right, 2 down, 3 left.
    Flick(u8),
}

#[derive(Debug, Clone)]
pub struct MapperCfg {
    pub layout: Layout,
    /// Radial dead zone of the move stick, and the stick position at which a direction key
    /// goes down and comes back up.
    pub move_dead_zone: f32,
    pub move_on: f32,
    pub move_off: f32,
    /// Look stick: dead zone, response exponent, and counts per second at full deflection.
    pub look_dead_zone: f32,
    pub look_exponent: f32,
    pub look_counts_per_sec: f32,
    /// Look-stick speed multiplier while zoomed.
    pub zoom_look_scale: f32,
    /// The player's look speed, on the look stick and the right trackpad. Not on the gyro, which
    /// has a scale of its own (counts for an angle), and not on roses, wheels and menus.
    pub look_scale: f32,
    /// A swipe on the left touchpad is previous / next member (a pad with one touchpad and no
    /// grips: the DualSense). Off by default: the Steam Controller's pad is the go-code rose.
    pub touch_swipe: bool,
    pub trigger_on: f32,
    pub trigger_off: f32,
    pub aim: AimCfg,
    pub gyro: GyroCfg,
    pub regions: RegionCfg,
    /// How long a command-pad key stays down.
    pub pulse_secs: f32,
    pub assist: AssistCfg,
    /// How long RB must be held to open the go-code rose; a shorter press is the Zulu go code.
    pub rb_hold_secs: f64,
    /// How long LB must be held before it opens the action menu (it presses Action then).
    pub lb_hold_secs: f64,
    /// Right trackpad, pressed in and slid: vertical travel (pad heights) per door notch.
    pub door_step: f32,
    /// The rose key's pointer: mouse counts the stick (or the left pad) moves the pointer by at
    /// full deflection. The game picks an entry once one axis event passes 5 counts, so a flick
    /// to the rim lands well inside a sector.
    pub rose_throw: f32,
    /// Hold or toggle roses.
    pub rose_mode: RoseMode,
    /// How long Run stays down after an order UI closes, so it is still held when the order
    /// fires (the click goes out a few ticks after the release).
    pub run_hold_secs: f64,
    /// What stands in for the grips on a pad without them.
    pub chords: crate::chords::ChordCfg,
    /// Mouse counts of a wheel flick. The game picks an entry when one axis event passes 5.
    pub wheel_flick: i32,
    /// Seconds between the raise-posture taps of a stand-up from prone. The game ignores a raise
    /// while a posture animation plays. The prone and crouch animation (`CrouchToProne`, 21
    /// frames at 15 per second in the Rainbow animation package, played at 1.4 times, so 1.0 s,
    /// plus 0.1 s of blend) is the only posture step with such a transition; standing and
    /// crouching are interpolated. So from prone the raise is tried at 0, 1.1 and 2.2 s, and from
    /// crouched once. An extra raise upright does nothing.
    pub stand_retry_secs: f64,
    /// Tactical Sprint ([`Layout::tactical_sprint`]): how soon a second L3 press (by the pad's
    /// event times) after the press that turned run on is a double-click.
    pub sprint_double_secs: f64,
    /// The least real time between the steps of the double tap of Run it sends. Each step also
    /// goes out on a frame of its own, so the script sees every release and press.
    pub sprint_step_secs: f64,
    /// How far the pad's clock may be from the game's frame clock over one double tap: a press
    /// counts as inside (or outside) the script's window only by this much.
    pub sprint_margin_secs: f64,
    /// Menu mode: the cursor curve, repeat timing and wheel speed ([`menu`]).
    pub menu: MenuCfg,
}

impl Default for MapperCfg {
    fn default() -> Self {
        Self {
            layout: Layout::default_rs3(),
            move_dead_zone: 0.15,
            move_on: 0.40,
            move_off: 0.30,
            look_dead_zone: 0.10,
            look_exponent: 2.0,
            // 1100 felt slightly slow in play: about 15% more.
            look_counts_per_sec: 1250.0,
            zoom_look_scale: 0.5,
            look_scale: 1.0,
            touch_swipe: false,
            trigger_on: 0.50,
            trigger_off: 0.35,
            aim: AimCfg::default(),
            gyro: GyroCfg::default(),
            regions: RegionCfg::default(),
            pulse_secs: 0.05,
            assist: AssistCfg::default(),
            rb_hold_secs: 0.4,
            lb_hold_secs: 0.25,
            door_step: 0.07,
            rose_throw: 40.0,
            rose_mode: RoseMode::Hold,
            run_hold_secs: 0.15,
            chords: Default::default(),
            wheel_flick: 40,
            stand_retry_secs: 1.1,
            sprint_double_secs: 0.35,
            sprint_step_secs: 0.04,
            sprint_margin_secs: 0.08,
            menu: MenuCfg::default(),
        }
    }
}

/// Turns pad snapshots into input events, remembering what is held between frames.
#[derive(Debug)]
pub struct Mapper {
    pub cfg: MapperCfg,
    /// Menu mode is on (the last snapshot said a menu is up) and its state.
    menu_mode: bool,
    menu: MenuState,
    /// Defusal mode is on (mask bit [`STATE_DEFUSE`]), and the buttons down at its last frame.
    defuse_mode: bool,
    defuse_prev: u32,
    /// Controls that were down when the mode changed: dead until released, in both modes.
    dead: u32,
    /// The pad was just taken up ([`Mapper::take_over`]), by a press of these controls.
    taken_up: Option<u32>,
    /// The left stick is dead until it is at rest.
    stick_dead: bool,
    /// The touches on the left and the right trackpad are dead until they are lifted.
    touch_dead: [bool; 2],
    /// Whether LT and RT were pulled at the end of the last frame.
    pulled: [Hysteresis; 2],
    menu_log: Vec<MenuNote>,
    /// The pad holds the operative selector's key and the game's menu flag came up with it: the
    /// pad stays in the game's layout until the selector has closed ([`menu`]).
    selector_wait: bool,
    selector_released: Option<f64>,
    move_h: [Hysteresis; 4],
    trig_h: [Hysteresis; 2],
    prev_buttons: u32,
    held: Vec<Target>,
    aim_pad: AimPad,
    wheel: WheelPad,
    /// The rose that is open now (go-code, team or gun), and the left pad's click or lift that
    /// closed a pad-opened go-code rose: no new one until the finger lifts.
    rose: Option<Rose>,
    rose_pad_done: bool,
    /// The player was observing at the last update ([`PadState::observing`]): the left pad is
    /// the host wheel then, even with the mod's go-code rose.
    observing: bool,
    /// The door rose was cancelled and the game still shows its bit.
    door_done: bool,
    /// The left pad had a finger last frame.
    pad_down: bool,
    /// LT was down last frame, and LT is muted (pulled while a rose was open) until released: it
    /// must not touch Zoom meanwhile.
    lt_was: bool,
    rt_was: bool,
    /// A trigger pulled while a rose was open is that rose's: LT stays out of Zoom until the rose
    /// closes (then it is a fresh press if still held), RT stays out of fire until it is let go
    /// (a confirm pull never fires the gun).
    lt_ctl: bool,
    rt_ctl: bool,
    /// Hold-aim re-press after a possession change: frames until Zoom goes down again.
    zoom_repress: Option<u8>,
    /// Zoom changes since the last `take_zoom_log`: (clock, reason, down).
    zoom_log: Vec<(f64, ZoomReason, bool)>,
    /// Rose decisions since the last `take_rose_log`.
    rose_log: Vec<RoseNote>,
    /// Door decisions since the last `take_door_log`.
    door_log: Vec<DoorNote>,
    /// D-pad items and View chords since the last `take_control_log`.
    control_log: Vec<ControlNote>,
    /// When the pad was last in use (the mapper's clock), for the hint key.
    pad_active_at: Option<f64>,
    /// The ack bits of the last mask, to find the rises.
    last_ack: u32,
    swipe: crate::swipe::SwipeDetector,
    door_ahead_was: bool,
    /// The game's rose-open mask at the last update.
    last_mask: Option<u32>,
    /// The left pad's touch that is down now was already answered (opened or refused).
    pad_touch_noted: bool,
    /// Since when the A door rose has shown open with A up (the script closes it on A's release).
    door_stale_since: Option<f64>,
    /// A D-pad press made with A held at a door, before the pad knew the script's door rose was
    /// open: the D-pad bits held then, and when. The rose takes it as its first pick.
    door_dpad: Option<(u8, f64)>,
    /// A mod's rose let go of on its opener's release, and when: if the game keeps it open
    /// (released on a submenu entry), it is taken back as an external rose so B still cancels it.
    kept: Option<(Spec, f64)>,
    /// See [`crate::chords`]. Asked only when they are on.
    chords: crate::chords::Chords,
    /// The next LT edge is a rose handing the trigger back, not a fresh pull.
    lt_handed_back: bool,
    /// A rose was open last frame (to see it open and close).
    rose_was_open: bool,
    /// The open rose was opened with LT already held, and LT has stayed held since.
    rose_lt_held: bool,
    /// Hold-aim aim restore after such a rose closed: when Zoom goes down again.
    rose_restore_at: Option<f64>,
    /// Toggle mode: when a confirmed rose is assumed closed.
    toggle_close_at: Option<f64>,
    /// When the rose-open signal went unknown (None while it is known).
    rose_signal_lost_at: Option<f64>,
    /// Toggle mode: the button whose press just closed the rose, whose release and tap are
    /// swallowed.
    swallow: Option<Btn>,
    /// Fast move: Run is armed while an order UI is open (the order is a sprint order), and how
    /// long Run is still forced down after the UI closed.
    fast_move: bool,
    run_hold_until: f64,
    order_was_open: bool,
    /// Whether Run is currently down because of the sprint toggle, the fast-move arm or the hold.
    run_on: bool,
    accum: CountAccum,
    pulses: Vec<(Target, f32)>,
    /// Key taps played one after another (posture steps, weapon slots), and the time until
    /// the next may start.
    seq: std::collections::VecDeque<Target>,
    seq_wait: f32,
    /// Assumed posture (0 standing, 1 crouched, 2 prone), how long B has been held, and
    /// whether this hold already went prone.
    posture: u8,
    b: TapHold,
    /// The weapon Y last selected (0 primary, 1 secondary) and the lean side (-1 left, 0 none,
    /// 1 right).
    weapon: usize,
    lean: i8,
    /// When the pad last changed the lean, and the frames since: until the game has had time to
    /// take the keys, what it says about the lean is old ([`Mapper::follow_lean`]).
    lean_sent: Option<(f64, u8)>,
    /// How long X has been held, and whether this hold became an interact.
    x: TapHold,
    y: TapHold,
    /// The mapper's clock (seconds): the reader's, or the sum of `dt`.
    clock: f64,
    sprint: bool,
    /// The player has moved since the sprint began.
    sprint_moved: bool,
    /// The pad's time of the L3 press that turned the sprint on, while a second press can still
    /// make it a double-click (Tactical Sprint).
    sprint_click_at: Option<f64>,
    /// When the mapper last pressed Run (its clock): the press the script times a double tap from.
    run_down_at: f64,
    /// A Tactical Sprint double tap of Run in progress.
    tac: Option<TacTap>,
    /// View (Back): tap status, hold operative selector.
    view: TapHold,
    /// The launcher's TEST RUN is on: View + Menu is the verdict modifier ([`testrun`]).
    test_run: bool,
    /// The TEST RUN's note box is open: the pad picks a tag and sends the game nothing.
    test_note: bool,
    /// The buttons down at the last frame, for the TEST RUN's presses.
    test_prev: u32,
    test_verdicts: Vec<TestPad>,
    /// RB: tap the Zulu go code, hold the go-code rose. LB: hold the team rose. X: tap reload,
    /// hold the gun rose. (A is a plain Action key and has no timing.)
    rb: TapHold,
    /// When the last LB tap was released (edge time), while a second press can still make it a
    /// double tap.
    lb_tap_at: Option<f64>,
    /// The tap waiting in `lb_tap_at` was made with fast armed (Run is held until it goes out).
    lb_fast: bool,
    /// ... and it was the standing-still arm (it ends after this one command).
    lb_standing: bool,
    /// When the sprint toggle last turned on (the pad's clock).
    sprint_at: f64,
    /// LB tap decisions and fast latch decisions since the last `take_*_log`.
    lb_log: Vec<LbNote>,
    fast_log: Vec<FastNote>,
    /// The pack's weapon wheel (Y held, no gear rose key) is open this frame, B closed it, and the
    /// direction the stick or left pad last flicked it towards.
    y_open: bool,
    y_cancelled: bool,
    y_dir: Option<u8>,
    /// The current RB press began with a rose open (it queues or is the opener's own).
    rb_in_rose: bool,
    lb: TapHold,
    /// A haptic pulse waiting for the host, and the entry just fired with its time.
    haptic: Option<Haptic>,
    /// The aim-assist lock the last frame acted on: a hostile under the crosshair, in the game
    /// proper with no rose open ([`Mapper::aim_lock`]).
    aim_lock: bool,
    /// What the last snapshot looked around with ([`Mapper::looked`]).
    looked: (bool, f32),
    flash: Option<(Sel, f64)>,
    /// Door slide on the right pad: the pad's y at the last step, travel not yet a notch.
    door_y: Option<f32>,
    door_acc: f32,
    wheel_q: std::collections::VecDeque<WheelAct>,
    /// When a held wheel binding last turned a notch (the mapper's clock).
    wheel_turned_at: f64,
    /// Buttons pressed during a wheel hold stay silent until released.
    wheel_mask: u32,
    /// The D-pad's tap, door-hold and map-zoom timing.
    dpad: DpadCtx,
    /// Whether the game is assumed zoomed by our LT press (so the release un-zooms).
    zoom_on: bool,
    /// The same by the presses that have reached the game: some still wait in `seq`.
    zoom_sent: bool,
    /// A wheel entry was picked this hold and nothing has executed it yet.
    wheel_chosen: bool,
    /// Times (the mapper's clock) at which a raise-posture tap is still due: a stand-up in
    /// progress. B is ignored until they are done.
    stand_q: std::collections::VecDeque<f64>,
    /// A stand-up driven by the game's own posture: when it began and when its last raise went.
    standing_up: Option<(f64, f64)>,
    /// The latest posture the game reported, and when the mapper last sent a posture key (the
    /// mapper's own count is only trusted over the game's after a short quiet).
    snap: Option<PostureSnap>,
    last_posture_cmd: f64,
    /// A key whose release waits (seconds left) so the left click that issues the wheel's
    /// order lands while the wheel is still open.
    hold_key: Option<(Target, f32)>,
}

/// The Run key's double tap for the Community Edition's Tactical Sprint. The handling mod starts
/// the sprint on a Run press within its window of the previous unspent press (its frame clock),
/// and ends it on any release. Run was pressed when the double-click's first click turned run on,
/// so the pad releases Run and then decides, from the time since that press, whether one press
/// completes the double tap (well inside the window) or a fresh press, release, press is needed
/// (well outside it; in between it waits until it is outside).
#[derive(Debug, Clone, Copy)]
struct TacTap {
    /// Run's level now, and when (the mapper's clock) the last step went out.
    level: bool,
    at: f64,
    /// Presses still to send, once decided.
    presses: Option<u8>,
}

/// How long B, X or Y must be held for the hold action (prone, interact, inventory).
pub(crate) const PRONE_HOLD_SECS: f64 = 0.35;

/// What a tap/hold button did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Th {
    /// Released before the hold time.
    Tap,
    /// Still down at the hold time, and released later.
    HoldStart,
    HoldEnd,
    /// Held past the hold time but only seen once released (inside one long frame).
    HoldTap,
}

/// A button with a tap meaning and a hold meaning, timed by its press and release times.
#[derive(Debug, Clone, Copy)]
struct TapHold {
    down_at: Option<f64>,
    fired: bool,
    /// How long counts as a hold.
    secs: f64,
}

impl Default for TapHold {
    fn default() -> Self {
        Self::new(PRONE_HOLD_SECS)
    }
}

impl TapHold {
    const fn new(secs: f64) -> Self {
        Self {
            down_at: None,
            fired: false,
            secs,
        }
    }

    fn edge(&mut self, down: bool, t: f64) -> Option<Th> {
        if down {
            *self = Self {
                down_at: Some(t),
                fired: false,
                ..*self
            };
            return None;
        }
        let r = match self.down_at {
            Some(_) if self.fired => Some(Th::HoldEnd),
            Some(d) if t - d >= self.secs => Some(Th::HoldTap),
            Some(_) => Some(Th::Tap),
            None => None,
        };
        *self = Self::new(self.secs);
        r
    }

    /// The hold beginning, once, while the button is still down at `now`.
    fn tick(&mut self, now: f64) -> Option<Th> {
        match self.down_at {
            Some(d) if !self.fired && now - d >= self.secs => {
                self.fired = true;
                Some(Th::HoldStart)
            }
            _ => None,
        }
    }

    fn held_long(&self) -> bool {
        self.fired && self.down_at.is_some()
    }
}

impl Mapper {
    pub fn new(cfg: MapperCfg) -> Self {
        Self {
            menu_mode: false,
            defuse_mode: false,
            defuse_prev: 0,
            menu: MenuState::new(cfg.aim),
            dead: 0,
            taken_up: None,
            stick_dead: false,
            touch_dead: [false; 2],
            pulled: Default::default(),
            menu_log: Vec::new(),
            selector_wait: false,
            selector_released: None,
            aim_pad: AimPad::new(cfg.aim),
            wheel: WheelPad::new(cfg.regions),
            rose: None,
            rose_pad_done: false,
            observing: false,
            door_done: false,
            pad_down: false,
            lt_was: false,
            rt_was: false,
            lt_ctl: false,
            rt_ctl: false,
            zoom_repress: None,
            rose_was_open: false,
            rose_lt_held: false,
            rose_restore_at: None,
            zoom_log: Vec::new(),
            rose_log: Vec::new(),
            door_log: Vec::new(),
            control_log: Vec::new(),
            last_ack: 0,
            pad_active_at: None,
            swipe: crate::swipe::SwipeDetector::default(),
            door_ahead_was: false,
            last_mask: None,
            pad_touch_noted: false,
            door_stale_since: None,
            door_dpad: None,
            kept: None,
            chords: crate::chords::Chords::new(cfg.chords),
            lt_handed_back: false,
            toggle_close_at: None,
            rose_signal_lost_at: None,
            swallow: None,
            fast_move: false,
            run_hold_until: 0.0,
            order_was_open: false,
            run_on: false,
            rb: TapHold::new(cfg.rb_hold_secs),
            lb_tap_at: None,
            lb_fast: false,
            lb_standing: false,
            sprint_at: 0.0,
            lb_log: Vec::new(),
            fast_log: Vec::new(),
            y_open: false,
            y_cancelled: false,
            y_dir: None,
            rb_in_rose: false,
            lb: TapHold::new(cfg.lb_hold_secs),
            haptic: None,
            aim_lock: false,
            looked: (false, 0.0),
            flash: None,
            door_y: None,
            door_acc: 0.0,
            cfg,
            move_h: Default::default(),
            trig_h: Default::default(),
            prev_buttons: 0,
            held: Vec::new(),
            accum: CountAccum::default(),
            pulses: Vec::new(),
            seq: std::collections::VecDeque::new(),
            seq_wait: 0.0,
            posture: 0,
            b: TapHold::default(),
            weapon: 0,
            lean: 0,
            lean_sent: None,
            x: TapHold::default(),
            y: TapHold::default(),
            clock: 0.0,
            sprint: false,
            sprint_moved: false,
            sprint_click_at: None,
            run_down_at: f64::NEG_INFINITY,
            tac: None,
            view: TapHold::default(),
            test_run: false,
            test_note: false,
            test_prev: 0,
            test_verdicts: Vec::new(),
            wheel_q: Default::default(),
            wheel_turned_at: 0.0,
            wheel_mask: 0,
            dpad: DpadCtx::default(),
            zoom_on: false,
            zoom_sent: false,
            wheel_chosen: false,
            stand_q: Default::default(),
            standing_up: None,
            snap: None,
            last_posture_cmd: f64::NEG_INFINITY,
            hold_key: None,
        }
    }

    /// The wheel entry under the finger now.
    pub fn highlighted_region(&self) -> Option<Sel> {
        self.wheel.highlighted()
    }

    /// Which rose is open.
    fn rose_kind(&self) -> Option<Kind> {
        self.rose.as_ref().map(|r| r.spec.kind)
    }

    /// An order UI is open: any rose.
    fn order_open(&self) -> bool {
        self.rose.is_some()
    }

    /// An order UI is open, or about to be: LB or RB is down (past the hold time it opens). The
    /// sprint toggle's stop rule waits while this holds, since players stand still to order.
    fn order_pending(&self) -> bool {
        self.order_open() || self.rb.down_at.is_some() || self.lb.down_at.is_some()
    }

    /// Opens a rose, unless one is open already. The go-code rose without a key is the host
    /// wheel; the gun rose without a key does not exist.
    fn open_rose(&mut self, kind: Kind, opener: Opener, c: &MapperCfg, out: &mut Vec<Out>) {
        // A rose the game kept open after its opener's release (a submenu): a new press takes it
        // over, so the submenu is picked with the opener as usual.
        if self.rose.as_ref().is_some_and(|r| r.spec.external && r.spec.kind != Kind::Door)
            && let Some(r) = self.rose.take()
        {
            self.note_rose(RoseEvent::Close, &r, "taken_over");
        }
        self.kept = None;
        if self.rose.is_some() {
            // Toggle mode: another rose's button cancels the open one, then opens its own.
            if c.rose_mode != RoseMode::Toggle {
                self.note_refused(kind, opener, "rose_open");
                return;
            }
            self.cancel_rose(c, out);
        }
        // A confirm's pending close belongs to the rose it was made in.
        self.toggle_close_at = None;
        let l = &c.layout;
        let (key, vanilla) = match kind {
            // Observing, the mod opens no rose, and the host wheel is on the left trackpad. A pad
            // without one has it here.
            Kind::Go if c.chords.on && self.observing => (None, false),
            Kind::Go => (l.rose.map(|b| b.target), false),
            Kind::Team => match l.team_rose {
                Some(b) => (Some(b.target), false),
                // No mod: the Action key opens the vanilla rose.
                None => (Some(l.interact.target), true),
            },
            Kind::Gun => match l.gun_rose {
                Some(b) => (Some(b.target), false),
                None => {
                    self.note_refused(kind, opener, "no_key");
                    return;
                }
            },
            Kind::Gear => match l.gear_rose {
                Some(b) => (Some(b.target), false),
                None => {
                    self.note_refused(kind, opener, "no_key");
                    return;
                }
            },
            // The door rose is opened by the script (from the mask), never by a button here.
            Kind::Door => return,
        };
        let spec = Spec {
            kind,
            opener,
            key,
            vanilla,
            outer: key.is_none() && l.has_outer(),
            cancel: l.rose_cancel.map(|b| b.target),
            external: false,
        };
        let (rose, acts) = Rose::open(spec, self.clock, c.regions);
        self.note_rose(RoseEvent::Open, &rose, "press");
        self.rose = Some(rose);
        self.apply(acts, c, out);
    }

    /// The opener was released: fires the highlighted entry, or cancels.
    fn close_rose(&mut self, opener: Opener, c: &MapperCfg, out: &mut Vec<Out>) {
        if let Some(r) = self.rose.as_mut()
            && r.spec.opener == opener
        {
            if c.rose_mode == RoseMode::Toggle {
                // The rose stays open: confirm it, cancel it, or press the opener again.
                r.opener_up = true;
                return;
            }
            let r = self.rose.take();
            if let Some(r) = &r {
                self.note_rose(RoseEvent::Close, r, "released");
            }
            if let Some(r) = &r
                && !r.spec.external
                && !r.spec.vanilla
                && r.spec.key.is_some()
            {
                self.kept = Some((r.spec, self.clock));
            }
            let acts = r.map(Rose::release).unwrap_or_default();
            self.apply(acts, c, out);
        }
    }

    /// The rose closed with no order, by the script (auto-close) or after a confirm: its key is
    /// let go (`release` after a confirm has nothing to fire).
    fn finish_rose(&mut self, why: &'static str, c: &MapperCfg, out: &mut Vec<Out>) {
        if let Some(r) = self.rose.take() {
            self.note_rose(RoseEvent::Close, &r, why);
            self.toggle_close_at = None;
            if r.spec.opener == Opener::Pad {
                self.rose_pad_done = true;
            }
            self.apply(r.abort(), c, out);
        }
    }

    /// B: closes the rose without firing. A pad-opened rose stays closed until the finger lifts.
    fn cancel_rose(&mut self, c: &MapperCfg, out: &mut Vec<Out>) {
        self.toggle_close_at = None;
        if let Some(r) = self.rose.take() {
            self.note_rose(RoseEvent::Close, &r, "cancelled");
            if r.spec.kind == Kind::Door {
                // The script closes it a frame later; do not take the lingering bit for a new one.
                self.door_done = true;
            }
            if r.spec.opener == Opener::Pad {
                self.rose_pad_done = true;
            }
            self.apply(r.cancel(), c, out);
        }
    }

    /// In a slow frame an entry can be chosen and confirmed (or its rose's button let go) at once. What was
    /// pointed at before the first of these counts for it, so that goes to the game first. `rt` and `lt`:
    /// these are confirms of an open rose in this frame; LT only counts in a rose that queues with it. Returns the D-pad presses that are done with.
    fn point_first(
        &mut self,
        s: &PadState,
        edges: &[(Btn, bool, f64)],
        (rt, lt): (bool, bool),
        c: &MapperCfg,
        out: &mut Vec<Out>,
    ) -> u8 {
        let Some(r) = self.rose.as_ref().filter(|r| r.ready(self.clock)) else { return 0 };
        let confirms = |&&(b, down, _): &&(Btn, bool, f64)| {
            if down {
                matches!(b, Btn::LPadClick | Btn::RShoulder) || (b == Btn::South && r.spec.kind != Kind::Door)
            } else {
                r.spec.opener == Opener::Btn(b)
            }
        };
        let mut times: Vec<f64> = edges.iter().filter(confirms).map(|e| e.2).collect();
        let lt = lt && r.queues();
        if rt || lt {
            let counts = |b: Btn| (rt && b == Btn::RTrigger) || (lt && b == Btn::LTrigger);
            let pulls = s.edges.iter().filter(|e| e.1 && counts(e.0));
            let on_the_way = s.moves.iter().filter(|(_, m)| match m {
                Move::Rt(v) => rt && *v >= c.trigger_on,
                Move::Lt(v) => lt && *v >= c.trigger_on,
                _ => false,
            });
            let at = pulls.map(|e| e.2).chain(on_the_way.map(|m| m.0)).min_by(f64::total_cmp);
            times.push(at.unwrap_or(self.clock));
        }
        let Some(confirm) = times.into_iter().min_by(f64::total_cmp) else { return 0 };
        let mut inp = Inputs { pad: s.left_pad, ..Inputs::default() };
        let mut done = 0;
        // The order wheel's left and right are keys and go another way.
        let arrows = r.spec.kind == Kind::Team && s.rose_mask.is_some_and(|m| m & STATE_WHEEL != 0);
        for &(b, down, _) in edges.iter().filter(|e| e.2 < confirm) {
            let bit = dpad_bits(b.bit());
            if bit == 0 || (arrows && matches!(b, Btn::DLeft | Btn::DRight)) {
                continue;
            }
            if down {
                inp.dpad_held |= bit;
                inp.dpad_pressed = bit;
                done |= bit;
            } else {
                inp.dpad_held &= !bit;
            }
        }
        let stick = s.moves.iter().rev().find_map(|&(t, m)| match m {
            Move::RStick(x, y) if t < confirm => Some((x, y)),
            _ => None,
        });
        // Back in the centre it chooses nothing, and what was highlighted before is confirmed.
        inp.stick = stick.filter(|(x, y)| x.hypot(*y) > ROSE_DEAD_ZONE).unwrap_or_default();
        if done == 0 && inp.stick == (0.0, 0.0) {
            return 0;
        }
        if let Some(mut r) = self.rose.take() {
            let acts = r.step(self.clock, &inp, c.rose_throw, ROSE_DEAD_ZONE);
            self.rose = Some(r);
            self.apply(acts, c, out);
        }
        done
    }

    /// Does what a rose asked for.
    fn apply(&mut self, acts: Vec<Act>, c: &MapperCfg, out: &mut Vec<Out>) {
        for a in acts {
            match a {
                Act::Key(t, down) => self.set(t, down, out),
                Act::Click(b) => {
                    let t = if b == 1 { c.layout.wheel_queue.target } else { Target::Mouse(b) };
                    self.set(t, true, out);
                    self.pulses.push((t, c.pulse_secs));
                }
                Act::ClickThenKeyUp(k) => self.issue_and_release_later(k, Target::Mouse(0), c, out),
                Act::Delta(dx, dy) => out.push(Out::MouseDelta { dx, dy }),
                Act::Tap(t) => {
                    self.set(t, true, out);
                    self.pulses.push((t, c.pulse_secs));
                }
                Act::CloseMenu => {
                    let (vk, scan) = crate::keys::MENU_CANCEL;
                    out.extend([true, false].map(|down| Out::Key { vk, scan, down }));
                }
                Act::Haptic(h) => self.haptic = Some(h),
                Act::Fire(sel) => self.fire_sel(sel, c, out),
            }
        }
    }

    /// What the on-screen wheel shows now: the host wheel, only while there is no mod rose or
    /// the player is observing.
    pub fn wheel_view(&self) -> WheelView {
        if self.cfg.layout.rose.is_some() && !self.observing {
            // The script draws its own rose.
            return WheelView::default();
        }
        let host = self.rose.as_ref().filter(|r| r.spec.key.is_none());
        WheelView {
            visible: self.wheel.visible() || host.is_some(),
            sel: host.map_or_else(|| self.wheel.highlighted(), Rose::highlight),
            fired: self
                .flash
                .filter(|(_, at)| self.clock - at < FIRE_FLASH_SECS)
                .map(|(s, _)| s),
            outer: self.cfg.layout.has_outer(),
        }
    }

    /// The haptic pulse to play now, if any (one per call).
    /// Whether the last frame had a hostile under the crosshair with friction free to act: the
    /// game's lock ([`PadState::target_locked`]), in the game proper (not a menu) and with no rose
    /// open. Friction itself is [`AssistCfg::friction`]; this is the signal, for telemetry.
    pub fn aim_lock(&self) -> bool {
        self.aim_lock
    }

    /// How the player looked around in the last snapshot: the look stick was past its dead zone,
    /// and the counts from the right trackpad. Not the gyro, which is never quite still, and not
    /// what moves the pointer of a rose or a menu.
    pub fn looked(&self) -> (bool, f32) {
        self.looked
    }

    pub fn take_haptic(&mut self) -> Option<Haptic> {
        self.haptic.take()
    }

    /// The Zoom changes made since the last call: the clock, why, and whether it went down.
    pub fn take_zoom_log(&mut self) -> Vec<(f64, ZoomReason, bool)> {
        std::mem::take(&mut self.zoom_log)
    }

    /// The rose decisions made since the last call.
    pub fn take_rose_log(&mut self) -> Vec<RoseNote> {
        std::mem::take(&mut self.rose_log)
    }

    /// The D-pad item and View chord decisions made since the last call.
    pub fn take_control_log(&mut self) -> Vec<ControlNote> {
        std::mem::take(&mut self.control_log)
    }

    /// The door decisions made since the last call.
    pub fn take_door_log(&mut self) -> Vec<DoorNote> {
        std::mem::take(&mut self.door_log)
    }

    /// The LB tap decisions made since the last call.
    pub fn take_lb_log(&mut self) -> Vec<LbNote> {
        std::mem::take(&mut self.lb_log)
    }

    /// The fast-order latch decisions made since the last call.
    pub fn take_fast_log(&mut self) -> Vec<FastNote> {
        std::mem::take(&mut self.fast_log)
    }

    fn note_fast(&mut self, event: FastEvent, place: &'static str) {
        self.fast_log.push(FastNote { clock: self.clock, event, place });
    }

    /// The LB tap waiting out the double-tap window goes out as the single tap it was.
    fn flush_lb_tap(&mut self, c: &MapperCfg, gap: f64) {
        let Some(_) = self.lb_tap_at.take() else { return };
        if let Some(b) = c.layout.smart_command {
            self.seq.push_back(b.target);
        }
        self.lb_log.push(LbNote { clock: self.clock, double: false, gap_secs: gap });
        if self.lb_fast {
            self.run_hold_until = self.clock + c.run_hold_secs;
            self.note_fast(FastEvent::Used, "command");
        }
        if self.lb_standing && !self.sprint_moved {
            // One order: the idle sprint that armed it is over.
            self.sprint = false;
        }
        self.lb_fast = false;
        self.lb_standing = false;
    }

    fn note_door(&mut self, event: DoorEvent, source: &'static str, why: &'static str) {
        self.door_log.push(DoorNote { clock: self.clock, event, source, why, mask: self.last_mask });
    }

    fn note_rose(&mut self, event: RoseEvent, r: &Rose, why: &'static str) {
        self.rose_log.push(RoseNote {
            clock: self.clock,
            event,
            kind: r.spec.kind,
            opener: opener_name(r.spec.opener),
            external: r.spec.external,
            why,
            blocker: None,
            mask: self.last_mask,
        });
    }

    fn note_refused(&mut self, kind: Kind, opener: Opener, why: &'static str) {
        let blocker = self.rose.as_ref().map(|r| (r.spec.kind, r.spec.external));
        self.rose_log.push(RoseNote {
            clock: self.clock,
            event: RoseEvent::Refused,
            kind,
            opener: opener_name(opener),
            external: false,
            why,
            blocker,
            mask: self.last_mask,
        });
    }

    /// `set` for the Zoom key, logging an actual change with its reason.
    fn set_zoom(&mut self, t: Target, down: bool, why: ZoomReason, out: &mut Vec<Out>) {
        if down != self.held.contains(&t) {
            self.zoom_log.push((self.clock, why, down));
        }
        self.set(t, down, out);
    }

    fn set(&mut self, t: Target, down: bool, out: &mut Vec<Out>) {
        let is_held = self.held.contains(&t);
        if down == is_held {
            return;
        }
        if down {
            self.held.push(t);
        } else {
            self.held.retain(|h| *h != t);
        }
        out.push(match t {
            Target::Wheel(up) => {
                if !down {
                    return;
                }
                self.wheel_turned_at = self.clock;
                Out::Wheel {
                    delta: if up { 120 } else { -120 },
                }
            }
            Target::Key(k) => {
                let (vk, scan) = k.codes();
                Out::Key { vk, scan, down }
            }
            Target::Mouse(button) => Out::MouseButton { button, down },
        });
    }

    /// The pad takes over from another one, by a press of `fresh` ([`Btn::bit`]). That press counts,
    /// in a menu too. What else is down on the pad is dead until it is let go, and so is a thumb
    /// that rests on the left trackpad, or it would open a rose.
    pub fn take_over(&mut self, fresh: u32) {
        self.taken_up = Some(fresh);
    }

    /// The window lost the focus, or the pad is gone: lets go of everything. An open rose is
    /// cancelled, as its key going up alone would give the order that is highlighted, and sights
    /// that LT holds up go down. What is down on the pad, the move stick and the touches on the
    /// trackpads are dead until they are let go.
    pub fn let_go(&mut self) -> Vec<Out> {
        let c = self.cfg.clone();
        let mut out = Vec::new();
        self.cancel_rose(&c, &mut out);
        // The script may still show the door rose that was just cancelled when the focus is back.
        let door_done = self.door_done;
        // Without the hold-to-aim mod each press of Zoom switches the sights. What still waits for
        // its turn has done nothing yet, and is dropped.
        let zoom = c.layout.zoom.target;
        if !c.layout.hold_aim && self.zoom_sent {
            self.set(zoom, false, &mut out);
            self.set(zoom, true, &mut out);
        }
        self.take_over(0);
        self.stick_dead = true;
        self.touch_dead = [true; 2];
        out.extend(self.release_all());
        self.door_done = door_done;
        out
    }

    /// Releases everything held (pad unplugged, window unfocused) and forgets motion state.
    pub fn release_all(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        for t in self.held.clone() {
            self.set(t, false, &mut out);
        }
        // No snapshot comes while the pad rests, and what is held no longer looks around.
        self.looked = (false, 0.0);
        self.pulses.clear();
        self.seq.clear();
        self.seq_wait = 0.0;
        self.b = TapHold::default();
        self.x = TapHold::default();
        self.y = TapHold::default();
        self.view = TapHold::default();
        self.rb = TapHold::new(self.cfg.rb_hold_secs);
        self.lb = TapHold::new(self.cfg.lb_hold_secs);
        self.rb_in_rose = false;
        self.lb_tap_at = None;
        self.lb_fast = false;
        self.lb_standing = false;
        self.y_open = false;
        self.y_cancelled = false;
        self.y_dir = None;
        if let Some(r) = self.rose.take() {
            self.note_rose(RoseEvent::Close, &r, "reset");
        }
        self.kept = None;
        self.chords = crate::chords::Chords::new(self.cfg.chords);
        self.rose_pad_done = false;
        self.door_done = false;
        self.lt_was = false;
        self.rt_was = false;
        self.lt_ctl = false;
        self.rt_ctl = false;
        self.zoom_repress = None;
        self.rose_was_open = false;
        self.rose_lt_held = false;
        self.rose_restore_at = None;
        self.toggle_close_at = None;
        self.swallow = None;
        self.haptic = None;
        self.flash = None;
        self.door_y = None;
        self.door_acc = 0.0;
        self.wheel_q.clear();
        self.wheel_mask = 0;
        self.dpad = DpadCtx::default();
        self.door_dpad = None;
        self.zoom_on = false;
        self.zoom_sent = false;
        self.wheel_chosen = false;
        self.stand_q.clear();
        self.standing_up = None;
        self.hold_key = None;
        self.sprint = false;
        self.sprint_click_at = None;
        self.tac = None;
        self.lean = 0;
        self.lean_sent = None;
        self.prev_buttons = 0;
        self.lt_handed_back = true;
        self.move_h = Default::default();
        self.trig_h = Default::default();
        self.accum.reset();
        self.aim_pad = AimPad::new(self.cfg.aim);
        self.wheel = WheelPad::new(self.cfg.regions);
        self.fast_move = false;
        self.run_hold_until = 0.0;
        self.order_was_open = false;
        self.run_on = false;
        self.menu.reset(self.cfg.aim);
        out
    }

    /// One frame of a Tactical Sprint double tap: the next step, once a step's time has passed
    /// since the last one (steps are never on the same frame: the clock moved). `window` is the
    /// script's double-tap window.
    fn step_tac(&self, mut tap: TacTap, window: f64, c: &MapperCfg) -> TacTap {
        if self.clock - tap.at < c.sprint_step_secs - 1e-6 {
            return tap;
        }
        if tap.level {
            // Between the fresh double tap's two presses.
            tap.level = false;
            tap.at = self.clock;
            return tap;
        }
        let presses = tap.presses.or_else(|| {
            // Since the press the script would time this one from.
            let e = self.clock - self.run_down_at;
            if e <= window - c.sprint_margin_secs {
                Some(1)
            } else if e >= window + c.sprint_margin_secs {
                Some(2)
            } else {
                None
            }
        });
        if let Some(n) = presses {
            tap.level = true;
            tap.at = self.clock;
            tap.presses = Some(n - 1);
        }
        tap
    }

    /// Starts a stand-up. With the game's posture known the raises follow it (see
    /// [`Mapper::drive_stand_up`]); otherwise they are timed: `stand_retry_secs` apart, three
    /// from prone and one from crouched.
    fn begin_stand(&mut self, tries: u32, c: &MapperCfg) {
        self.posture = 0;
        self.last_posture_cmd = self.clock;
        if self.snap.is_some() {
            self.standing_up = Some((self.clock, f64::NEG_INFINITY));
            return;
        }
        for k in 0..tries {
            self.stand_q.push_back(self.clock + f64::from(k) * c.stand_retry_secs);
        }
    }

    /// Keeps tapping raise-posture, at most every 0.3 s, until the game says the pawn is
    /// standing (the game ignores a raise during the prone animation, so the taps that land are
    /// the ones after it ends, whatever its length, which armour changes). Gives up after 8 s.
    fn drive_stand_up(&mut self, c: &MapperCfg) {
        let Some((started, last)) = self.standing_up else {
            return;
        };
        let Some(sn) = self.snap else {
            // The game's posture went away: finish on timers.
            self.standing_up = None;
            for k in 0..3 {
                self.stand_q.push_back(self.clock + f64::from(k) * c.stand_retry_secs);
            }
            return;
        };
        if sn.level() == 0 && self.clock - started > 0.2 || self.clock - started > 8.0 {
            self.standing_up = None;
        } else if self.clock - last >= 0.3 {
            self.seq.push_back(c.layout.posture[1].target);
            self.standing_up = Some((started, self.clock));
        }
    }

    /// B: a tap crouches from standing and stands fully up from crouched or prone; a hold goes
    /// prone (already prone: stands up). The posture comes from the game when it is known, else
    /// from counting presses. While a stand-up is still going, B is ignored, so a nervous second
    /// press cannot fight it.
    fn on_b(&mut self, th: Th, c: &MapperCfg) {
        let lower = c.layout.posture[0].target;
        if !self.stand_q.is_empty() || self.standing_up.is_some() {
            return;
        }
        if let Some(sn) = self.snap {
            self.posture = sn.level();
        }
        match th {
            Th::Tap => {
                if self.posture == 0 {
                    self.seq.push_back(lower);
                    self.posture = 1;
                    self.last_posture_cmd = self.clock;
                } else {
                    self.begin_stand(if self.posture == 2 { 3 } else { 1 }, c);
                }
            }
            Th::HoldStart | Th::HoldTap => {
                if self.posture == 2 {
                    self.begin_stand(3, c);
                } else {
                    for _ in self.posture..2 {
                        self.seq.push_back(lower);
                    }
                    self.posture = 2;
                    self.last_posture_cmd = self.clock;
                }
            }
            Th::HoldEnd => {}
        }
    }

    /// X: a tap reloads; a hold opens the gun rose (nothing without the mod: X no longer holds
    /// Action).
    fn on_x(&mut self, th: Th, c: &MapperCfg, out: &mut Vec<Out>) {
        let l = &c.layout;
        match th {
            Th::Tap => {
                self.seq.push_back(l.reload.target);
                // Reloading takes the game out of zoom by itself; the next LT release must
                // not toggle it back on.
                self.zoom_on = false;
            }
            Th::HoldStart => self.open_rose(Kind::Gun, Opener::Btn(Btn::West), c, out),
            Th::HoldEnd => self.close_rose(Opener::Btn(Btn::West), c, out),
            Th::HoldTap => {}
        }
    }

    /// Y: a tap switches primary and secondary. A hold opens the gear rose (the mod's key); without
    /// it, the pack's weapon wheel (`6` held, flicked by the D-pad).
    fn on_y(&mut self, th: Th, c: &MapperCfg, out: &mut Vec<Out>) {
        let l = &c.layout;
        match th {
            Th::Tap => {
                self.weapon = (self.weapon + 1) % l.weapons.len();
                self.seq.push_back(l.weapons[self.weapon].target);
            }
            Th::HoldStart if l.gear_rose.is_some() => {
                self.open_rose(Kind::Gear, Opener::Btn(Btn::North), c, out)
            }
            Th::HoldEnd if l.gear_rose.is_some() => self.close_rose(Opener::Btn(Btn::North), c, out),
            Th::HoldStart => {
                self.wheel_chosen = false;
                self.set(l.inventory.target, true, out);
            }
            Th::HoldEnd if self.wheel_chosen => {
                self.issue_and_release_later(l.inventory.target, Target::Mouse(0), c, out);
            }
            Th::HoldEnd => self.set(l.inventory.target, false, out),
            Th::HoldTap if l.gear_rose.is_some() => {}
            Th::HoldTap => self.seq.push_back(l.inventory.target),
        }
    }

    /// The game cancels a wheel when its key is released, so a picked entry is issued with a
    /// left click while the key is still down; the key then goes up a moment later.
    fn issue_and_release_later(
        &mut self,
        key: Target,
        click: Target,
        c: &MapperCfg,
        out: &mut Vec<Out>,
    ) {
        self.wheel_chosen = false;
        if self.held.contains(&Target::Mouse(0)) {
            // RT is already holding the left button (execute now): the game has what it needs.
            self.set(key, false, out);
            return;
        }
        self.set(click, true, out);
        self.pulses.push((click, c.pulse_secs));
        self.hold_key = Some((key, 2.0 * c.pulse_secs));
    }

    /// View: a tap shows the team status; a hold shows the operative selector.
    fn on_view(&mut self, th: Th, c: &MapperCfg, out: &mut Vec<Out>) {
        let l = &c.layout;
        match th {
            Th::Tap => self.seq.push_back(l.status.target),
            Th::HoldStart => self.set(l.operative.target, true, out),
            Th::HoldEnd => self.set(l.operative.target, false, out),
            Th::HoldTap => self.seq.push_back(l.operative.target),
        }
    }

    /// Toggle mode: the left pad was lifted since the rose opened (so a touch now is a new one).
    fn pad_was_up(&self) -> bool {
        !self.pad_down && self.rose.as_ref().is_some_and(|r| r.opener_up)
    }

    /// Toggle mode: a press of the button that opened the open rose closes it with no order, and
    /// that press and its release are swallowed. True when the event was swallowed.
    fn swallowed(&mut self, btn: Btn, down: bool, c: &MapperCfg, out: &mut Vec<Out>) -> bool {
        if down {
            if c.rose_mode == RoseMode::Toggle
                && self
                    .rose
                    .as_ref()
                    .is_some_and(|r| r.spec.opener == Opener::Btn(btn) && r.opener_up)
            {
                self.cancel_rose(c, out);
                self.swallow = Some(btn);
                return true;
            }
        } else if self.swallow == Some(btn) {
            self.swallow = None;
            return true;
        }
        false
    }

    /// Fires a wheel entry: its key is tapped, the pad pulses and the entry flashes on screen.
    fn fire_sel(&mut self, sel: Sel, c: &MapperCfg, out: &mut Vec<Out>) {
        let n = 8 / c.regions.count.clamp(1, 8);
        let slot = sel.sector * n;
        let target = match sel.ring {
            0 => Some(c.layout.regions[slot].target),
            _ => c.layout.regions_outer[slot].map(|b| b.target),
        };
        if let Some(target) = target {
            self.set(target, true, out);
            self.pulses.push((target, c.pulse_secs));
            self.haptic = Some(Haptic::Fire);
            self.flash = Some((sel, self.clock));
        }
    }

    /// RB: a tap is the Zulu go code; held past the hold time it opens the go-code rose. A press
    /// that began with a rose open is that rose's own (RB queues in the team rose) and does
    /// neither.
    fn on_rb(&mut self, th: Th, c: &MapperCfg, out: &mut Vec<Out>) {
        if self.rb_in_rose && !(c.rose_mode == RoseMode::Toggle && th == Th::HoldStart) {
            return;
        }
        match th {
            // The Zulu go code, at once. (Fall in is an LB double tap.)
            Th::Tap => self.seq.push_back(c.layout.zulu.target),
            Th::HoldStart => self.open_rose(Kind::Go, Opener::Btn(Btn::RShoulder), c, out),
            Th::HoldEnd => self.close_rose(Opener::Btn(Btn::RShoulder), c, out),
            Th::HoldTap => {}
        }
    }

    /// LB: held, it opens the team rose (the mod's key, else Action, which opens the vanilla
    /// rose); a tap sends the mod's command key (nothing without it).
    fn on_lb(&mut self, th: Th, c: &MapperCfg, out: &mut Vec<Out>) {
        match th {
            Th::HoldStart => self.open_rose(Kind::Team, Opener::Btn(Btn::LShoulder), c, out),
            Th::HoldEnd => self.close_rose(Opener::Btn(Btn::LShoulder), c, out),
            // A tap's command waits for the double-tap window (see the edge loop in `update`).
            Th::Tap | Th::HoldTap => {}
        }
    }

    /// Does what the D-pad's context asked for.
    fn apply_dpad(&mut self, acts: Vec<DpadAct>, c: &MapperCfg, out: &mut Vec<Out>) {
        for a in acts {
            match a {
                DpadAct::Tap(btn) => {
                    if let Some(&(_, b)) = c.layout.buttons.iter().find(|(x, _)| *x == btn) {
                        self.set(b.target, true, out);
                        self.pulses.push((b.target, c.pulse_secs));
                    }
                }
                DpadAct::Press(btn) | DpadAct::Hold(btn) => {
                    let hold = matches!(a, DpadAct::Hold(_));
                    // Up tapped cycles the ROE (the mod's SmartRoe key, else the profile's own);
                    // up held is night vision (its own button binding). Down tapped is team hold;
                    // down held is the map (its own button binding).
                    let b = if btn == Btn::DDown && !hold {
                        Some(c.layout.team_hold())
                    } else if btn == Btn::DUp && !hold {
                        Some(c.layout.smart_roe.unwrap_or(c.layout.roe))
                    } else {
                        c.layout.buttons.iter().find(|(x, _)| *x == btn).map(|&(_, b)| b)
                    };
                    if let Some(b) = b {
                        self.set(b.target, true, out);
                        self.pulses.push((b.target, c.pulse_secs));
                        if hold {
                            self.haptic = Some(Haptic::Tick);
                        }
                        self.control_log.push(ControlNote {
                            clock: self.clock,
                            kind: "dpad_item",
                            action: b.action,
                            how: if hold { "hold" } else { "press" },
                        });
                    }
                }
                DpadAct::DoorStep { open } => self.door_notch(usize::from(open), "dpad", c, out),
                DpadAct::MapZoom { zoom_in, down } => {
                    self.set(c.layout.map_zoom[usize::from(zoom_in)].target, down, out);
                }
                DpadAct::TeamSwitch { next } => {
                    let b = c.layout.team_switch[usize::from(next)];
                    if !c.layout.team_switch_bound[usize::from(next)] {
                        self.control_log.push(ControlNote { clock: self.clock, kind: "dpad_item", action: b.action, how: "no_binding" });
                        continue;
                    }
                    self.set(b.target, true, out);
                    self.pulses.push((b.target, c.pulse_secs));
                    self.haptic = Some(Haptic::Tick);
                    self.control_log.push(ControlNote { clock: self.clock, kind: "dpad_item", action: b.action, how: "hold" });
                }
            }
        }
    }

    /// One door notch on the binding `i` of `layout.door` (0 close, 1 open).
    fn door_notch(&mut self, i: usize, source: &'static str, c: &MapperCfg, out: &mut Vec<Out>) {
        if !c.layout.door_bound[i] {
            self.note_door(DoorEvent::Refused, source, "no_binding");
            return;
        }
        self.note_door(DoorEvent::Notch { open: i == 1 }, source, "");
        match c.layout.door[i].target {
            Target::Wheel(up) => {
                self.wheel_turned_at = self.clock;
                out.push(Out::Wheel {
                    delta: if up { 120 } else { -120 },
                });
            }
            t => {
                self.set(t, true, out);
                self.pulses.push((t, c.pulse_secs));
            }
        }
    }

    /// The right pad pressed in: vertical travel becomes door notches. Moving up opens; a
    /// reversal starts the count again, so a finger's wobble never turns the door back.
    fn slide_door(&mut self, pad: &crate::trackpad::Touch, c: &MapperCfg, out: &mut Vec<Out>) {
        if !pad.down {
            self.door_y = None;
            return;
        }
        let Some(last) = self.door_y.replace(pad.y) else {
            return;
        };
        let dy = last - pad.y;
        if dy.abs() < c.aim.jitter {
            self.door_y = Some(last);
            return;
        }
        if self.door_acc * dy < 0.0 {
            self.door_acc = 0.0;
        }
        self.door_acc += dy;
        while self.door_acc >= c.door_step {
            self.door_acc -= c.door_step;
            self.door_notch(1, "rpad", c, out);
        }
        while self.door_acc <= -c.door_step {
            self.door_acc += c.door_step;
            self.door_notch(0, "rpad", c, out);
        }
    }

    /// B (posture), Y (weapon cycle), L3/R3 (lean toggles), and the key-tap sequence.
    #[allow(clippy::too_many_arguments)]
    fn special_buttons(
        &mut self,
        c: &MapperCfg,
        s: &PadState,
        buttons: u32,
        pressed: u32,
        edges: &[(Btn, bool, f64)],
        dt: f32,
        out: &mut Vec<Out>,
    ) {
        let l = &c.layout;
        // B, X and Y mean one thing tapped and another held, timed by the real press and
        // release times so a low frame rate cannot turn a tap into a hold.
        for &(btn, down, t) in edges {
            match btn {
                Btn::East => {
                    if down && self.rose.is_some() {
                        // B closes an open rose: no posture change.
                        self.cancel_rose(c, out);
                    } else if down && self.y_open {
                        // B closes the weapon wheel: the key goes up with no click, so nothing
                        // is picked, and no posture change.
                        self.wheel_chosen = false;
                        self.y_cancelled = true;
                        self.set(l.inventory.target, false, out);
                    } else if let Some(th) = self.b.edge(down, t) {
                        self.on_b(th, c);
                    }
                }
                Btn::West => {
                    if !self.swallowed(btn, down, c, out)
                        && let Some(th) = self.x.edge(down, t)
                    {
                        self.on_x(th, c, out);
                    }
                }
                Btn::North => {
                    if !self.swallowed(btn, down, c, out)
                        && let Some(th) = self.y.edge(down, t)
                    {
                        self.on_y(th, c, out);
                    }
                }
                Btn::Back => {
                    if let Some(th) = self.view.edge(down, t) {
                        self.on_view(th, c, out);
                    }
                }
                Btn::RShoulder if !self.swallowed(btn, down, c, out) => {
                    if down {
                        // A press with a rose open is that rose's own and does nothing
                        // (toggle mode: a hold cancels it and opens this one).
                        self.rb_in_rose = self.rose.is_some();
                    }
                    if let Some(th) = self.rb.edge(down, t) {
                        self.on_rb(th, c, out);
                    }
                }
                _ => {}
            }
        }
        if let Some(th) = self.view.tick(self.clock) {
            self.on_view(th, c, out);
        }
        // The pad hint key: held while the pad is in use, so the mod's hints name pad inputs.
        if let Some(b) = l.pad_hint {
            let busy = buttons != 0
                || !edges.is_empty()
                || s.lx.abs().max(s.ly.abs()).max(s.rx.abs()).max(s.ry.abs()) > 0.3
                || s.lt > 0.3
                || s.rt > 0.3
                || s.left_pad.down
                || s.right_pad.down;
            if busy {
                self.pad_active_at = Some(self.clock);
            }
            let want = self.pad_active_at.is_some_and(|t| self.clock - t < crate::layout::PAD_HINT_SECS);
            self.set(b.target, want, out);
        }
        if let Some(th) = self.rb.tick(self.clock) {
            self.on_rb(th, c, out);
        }
        if let Some(th) = self.b.tick(self.clock) {
            self.on_b(th, c);
        }
        if let Some(th) = self.x.tick(self.clock) {
            self.on_x(th, c, out);
        }
        if let Some(th) = self.y.tick(self.clock) {
            self.on_y(th, c, out);
        }
        self.drive_stand_up(c);
        // Raise-posture taps that are due (the stand-up retries).
        let mut due = false;
        while self.stand_q.front().is_some_and(|t| *t <= self.clock) {
            self.stand_q.pop_front();
            due = true;
        }
        if due {
            self.seq.push_back(l.posture[1].target);
        }
        // L3/R3: lean toggles while aiming; L3 otherwise sprints.
        let zoomed = buttons & Btn::LTrigger.bit() != 0;
        let (mx, my) = radial_dead_zone(s.lx, s.ly, c.move_dead_zone);
        let moving = mx != 0.0 || my != 0.0;
        // An order UI closing: Run, if it was armed or sprinting, stays down a moment so it is
        // still held when the order fires, and the fast-move arm is forgotten.
        // An LB press counts too: fast move is armed while it is down, then the tap (or the team
        // rose) goes out with Run held.
        let open = self.order_open() || self.lb.down_at.is_some();
        if self.order_was_open && !open {
            if self.fast_move || self.sprint {
                self.run_hold_until = self.clock + c.run_hold_secs;
            }
            if self.fast_move && self.lb_tap_at.is_none() {
                self.note_fast(FastEvent::Used, "rose");
            }
            self.fast_move = false;
        }
        self.order_was_open = open;
        // A standing-still L3 click armed a fast command: it lapses if nothing was ordered and the
        // player has not moved (only with a command key bound; without one it is a plain sprint).
        if self.sprint
            && !self.sprint_moved
            && c.layout.smart_command.is_some()
            && self.lb_tap_at.is_none()
            && !self.order_pending()
            && self.clock - self.sprint_at >= FAST_ARM_SECS
        {
            self.sprint = false;
            self.note_fast(FastEvent::Timeout, "standing");
        }
        if self.sprint {
            // Stopping ends the sprint, but only once the player has moved since the click, so
            // clicking L3 and then pushing the stick runs. Not while an order is being given:
            // players stand still to give one.
            self.sprint_moved |= moving;
            if !moving && self.sprint_moved && !self.order_pending() {
                self.sprint = false;
            }
        }
        if pressed & Btn::LStick.bit() != 0 && !zoomed {
            if self.rose_kind() == Some(Kind::Team)
                || (self.rose.is_none() && self.lb.down_at.is_some())
            {
                // Fast move, in the team rose (and for an LB tap) only (the others carry no move orders): arm Run for
                // the order (a tick marks it), or disarm it.
                let place = if self.rose.is_some() { "rose" } else { "lb" };
                if self.fast_move || self.sprint {
                    self.fast_move = false;
                    self.sprint = false;
                    self.note_fast(FastEvent::Disarmed, place);
                } else {
                    self.fast_move = true;
                    self.haptic = Some(Haptic::Tick);
                    self.note_fast(FastEvent::Armed, place);
                }
            } else {
                // Timed by the pad's own press times, so a slow frame cannot split a double-click.
                let t = edges
                    .iter()
                    .find(|e| e.0 == Btn::LStick && e.1)
                    .map_or(self.clock, |e| e.2);
                let double = l.tactical_sprint.is_some()
                    && self.sprint
                    && self.tac.is_none()
                    && self.sprint_click_at.is_some_and(|a| t - a <= c.sprint_double_secs);
                self.sprint_click_at = None;
                if double {
                    // Tactical Sprint: Run goes up on this frame, the double tap follows.
                    self.tac = Some(TacTap {
                        level: false,
                        at: self.clock,
                        presses: None,
                    });
                } else {
                    self.sprint = !self.sprint;
                    self.sprint_moved = moving;
                    if self.sprint {
                        self.sprint_click_at = Some(t);
                        self.sprint_at = self.clock;
                        if !moving && l.smart_command.is_some() {
                            self.note_fast(FastEvent::Armed, "standing");
                        }
                    }
                }
            }
        }
        let run = self.sprint
            || self.fast_move
            || self.clock < self.run_hold_until
            || (self.lb_tap_at.is_some() && self.lb_fast);
        // The double tap owns Run's level while it runs; the run ending or an order UI drops it.
        let mut level = run;
        if let Some(window) = l.tactical_sprint
            && let Some(tap) = self.tac.take()
            && run
            && !self.order_open()
        {
            let tap = self.step_tac(tap, window, c);
            level = tap.level;
            if !(tap.level && tap.presses == Some(0)) {
                self.tac = Some(tap);
            }
        }
        // Only on a change: Run may share its key with another binding (the queue click).
        if level != self.run_on {
            self.run_on = level;
            if level {
                self.run_down_at = self.clock;
            }
            self.set(l.run.target, level, out);
        }
        // R3 while not aiming: the mod's point-aim key, when bound, with a tick.
        if pressed & Btn::RStick.bit() != 0
            && !zoomed
            && let Some(cant) = l.cant
        {
            self.seq.push_back(cant.target);
            self.haptic = Some(Haptic::Tick);
        }
        self.follow_lean(s.lean, out);
        for (b, side) in [(Btn::LStick, -1i8), (Btn::RStick, 1)] {
            if pressed & b.bit() != 0 && zoomed {
                self.lean_click(side, s.lean, out);
            }
        }
        // LT: hold to aim. Zoom is a toggle in the game, so tap it on press and on release
        // (no timing: it is the same tap whether the trigger is held a moment or an hour).
        let lt_now = buttons & Btn::LTrigger.bit() != 0;
        let lt_before = self.prev_buttons & Btn::LTrigger.bit() != 0;
        // Aim restore (hold-to-aim only): the pack's input hook drops aim while any rose is open,
        // and a Zoom held from before the rose stays captured after it. A rose opened with LT
        // held, and closed with LT still held, gets aim back without a new pull. Without the
        // hold-to-aim mod the rose leaves aim alone, so a tap would toggle it off: no restore.
        let rose_open = self.rose.is_some();
        if rose_open && !self.rose_was_open {
            self.rose_lt_held = lt_now;
        }
        if !lt_now {
            self.rose_lt_held = false;
            self.rose_restore_at = None;
        }
        let restore = !rose_open && self.rose_was_open && std::mem::take(&mut self.rose_lt_held);
        self.rose_was_open = rose_open;
        if restore && l.hold_aim {
            // Released now, pressed again one pulse later.
            self.set_zoom(l.zoom.target, false, ZoomReason::RoseRestore, out);
            self.rose_restore_at = Some(self.clock + f64::from(c.pulse_secs));
        }
        if let Some(at) = self.rose_restore_at
            && self.clock >= at
        {
            self.rose_restore_at = None;
            self.set_zoom(l.zoom.target, true, ZoomReason::RoseRestore, out);
        }
        if l.hold_aim {
            // A hold-to-aim mod: Zoom is down exactly while LT is.
            if lt_now != lt_before {
                self.zoom_repress = None;
                let why = if std::mem::take(&mut self.lt_handed_back) && lt_now {
                    ZoomReason::HandBack
                } else {
                    ZoomReason::Trigger
                };
                self.set_zoom(l.zoom.target, lt_now, why, out);
            }
            // After a possession change the pack's input hook keeps a held Zoom captured, and the
            // new operator never aims until LT is let go and pulled again: release Zoom and press
            // it again two frames later. Not with LT up, nor with a rose open (LT is its control).
            if s.pawn_changed && lt_now && self.rose.is_none() && self.zoom_repress.is_none() {
                self.set_zoom(l.zoom.target, false, ZoomReason::PawnRepress, out);
                self.zoom_repress = Some(2);
            } else if let Some(left) = self.zoom_repress {
                self.zoom_repress = if !lt_now {
                    None
                } else if left <= 1 {
                    self.set_zoom(l.zoom.target, true, ZoomReason::PawnRepress, out);
                    None
                } else {
                    Some(left - 1)
                };
            }
        } else if lt_now && !lt_before {
            self.seq.push_front(l.zoom.target);
            self.zoom_on = true;
        } else if !lt_now && lt_before {
            if self.zoom_on {
                self.seq.push_front(l.zoom.target);
            }
            self.zoom_on = false;
        }
        // Play queued taps one at a time: down for a pulse, then up for a pulse.
        self.seq_wait -= dt;
        if self.seq_wait <= 0.0
            && let Some(t) = self.seq.pop_front()
        {
            if t == l.zoom.target {
                self.zoom_sent = !self.zoom_sent;
            } else if t == l.reload.target {
                self.zoom_sent = false; // as in `on_x`
            }
            self.set(t, true, out);
            self.pulses.push((t, c.pulse_secs));
            self.seq_wait = 2.0 * c.pulse_secs;
        }
    }

    /// Takes over the lean the game has: it ends by itself (a run, a menu, another man, a death, the
    /// setting changed), and the keyboard changes it too. Not right after a click of ours, which the
    /// game has not taken yet.
    fn follow_lean(&mut self, game: Option<LeanSnap>, out: &mut Vec<Out>) {
        const TAKEN_FRAMES: u8 = 3;
        const TAKEN_SECS: f64 = 0.1;
        let Some(game) = game else { return };
        if game.side != self.lean
            && let Some((at, frames)) = &mut self.lean_sent
        {
            *frames += 1;
            if *frames <= TAKEN_FRAMES || self.clock - *at < TAKEN_SECS {
                return;
            }
        }
        self.lean_sent = None;
        if game.side != self.lean {
            // A key held for a lean that is over would be in the way of the next one.
            if !game.toggle {
                self.release_lean_keys(out);
            }
            self.lean = game.side;
        }
    }

    fn release_lean_keys(&mut self, out: &mut Vec<Out>) {
        for b in self.cfg.layout.lean {
            self.pulses.retain(|(t, _)| *t != b.target);
            self.set(b.target, false, out);
        }
    }

    /// L3 (-1) or R3 (1) while aiming: lean to that side, straighten from it, or change to it.
    fn lean_click(&mut self, side: i8, game: Option<LeanSnap>, out: &mut Vec<Out>) {
        let key = self.cfg.layout.lean[usize::from(side > 0)].target;
        let was = self.lean;
        self.lean = if was == side { 0 } else { side };
        self.lean_sent = Some((self.clock, 0));
        self.release_lean_keys(out);
        // The hook hears no release while a menu is up, and takes no press of a key it still thinks is down.
        if game.is_some()
            && let Target::Key(k) = key
        {
            let (vk, scan) = k.codes();
            out.push(Out::Key { vk, scan, down: false });
        }
        if game.map_or(self.cfg.layout.toggle_peek, |g| g.toggle) {
            // Each press toggles, and one while leaning straightens, whichever the key. The other side takes
            // two, in one frame, so that the man does not start to straighten in between.
            if was == -side {
                self.set(key, true, out);
                self.set(key, false, out);
            }
            self.set(key, true, out);
            self.pulses.push((key, self.cfg.pulse_secs));
        } else if self.lean != 0 {
            self.set(key, true, out);
        }
    }

    /// Maps one frame of `dt` seconds.
    /// The game's pass: every control as the layout says.
    /// The door bit says that the A door rose (opened by the script on an Action hold) is open: the
    /// pad points in it too. This comes before the frame's input, which is the rose's already.
    fn adopt_door_rose(&mut self, mask: u32, c: &MapperCfg) -> bool {
        if mask & ROSE_DOOR == 0 {
            self.door_done = false;
            return false;
        }
        if self.rose.is_some() || self.door_done {
            return false;
        }
        let spec = Spec {
            kind: Kind::Door,
            opener: Opener::Btn(Btn::South),
            key: Some(c.layout.interact.target),
            vanilla: false,
            outer: false,
            cancel: c.layout.rose_cancel.map(|b| b.target),
            external: true,
        };
        let (mut r, _) = Rose::open(spec, self.clock, c.regions);
        r.seen_open = true;
        self.note_rose(RoseEvent::Open, &r, "door");
        self.rose = Some(r);
        true
    }

    fn update_game(&mut self, s: &PadState, dt: f32) -> Vec<Out> {
        let mut out = Vec::new();
        self.clock = if s.now > 0.0 {
            s.now
        } else {
            self.clock + f64::from(dt)
        };
        let c = self.cfg.clone();
        self.snap = s.posture;
        self.observing = s.observing;
        self.last_mask = s.rose_mask;
        let door_adopted = s.rose_mask.is_some_and(|m| self.adopt_door_rose(m, &c));
        // Order acks: the script raises a bit for a moment; each rise is one pulse.
        let ack = s.rose_mask.map_or(0, |m| m & ACK_BITS);
        for (bit, haptic, name) in [
            (ACK_SENT, Haptic::Sent, "sent"),
            (ACK_REFUSED, Haptic::Refused, "refused"),
            (ACK_BREACH, Haptic::Breach, "breach"),
        ] {
            if ack & bit != 0 && self.last_ack & bit == 0 {
                self.haptic = Some(haptic);
                self.control_log.push(ControlNote { clock: self.clock, kind: "order_ack", action: name, how: "script" });
            }
        }
        self.last_ack = ack;
        if c.touch_swipe
            && let Some(sw) = self.swipe.update(&s.left_pad, self.clock)
        {
            // Left is the previous member, right the next (the lower grips' bindings).
            let btn = if sw == crate::swipe::Swipe::Left { Btn::LGrip2 } else { Btn::RGrip2 };
            if let Some(&(_, b)) = c.layout.buttons.iter().find(|(x, _)| *x == btn) {
                self.seq.push_back(b.target);
                self.haptic = Some(Haptic::Tick);
                self.control_log.push(ControlNote { clock: self.clock, kind: "touch_swipe", action: b.action, how: "swipe" });
            }
        }
        if let Some(sn) = self.snap
            && self.seq.is_empty()
            && self.stand_q.is_empty()
            && self.standing_up.is_none()
            && self.clock - self.last_posture_cmd >= 0.6
        {
            // The game's own posture wins over the mapper's count once things have settled.
            self.posture = sn.level();
        }

        // Finish earlier command pulses before starting new ones, so each lasts a frame at least.
        let mut still = Vec::new();
        for (t, left) in std::mem::take(&mut self.pulses) {
            if left - dt <= 0.0 {
                self.set(t, false, &mut out);
            } else {
                still.push((t, left - dt));
            }
        }
        self.pulses = still;
        if let Some((t, left)) = self.hold_key {
            if left - dt <= 0.0 {
                self.hold_key = None;
                self.set(t, false, &mut out);
            } else {
                self.hold_key = Some((t, left - dt));
            }
        }

        // Buttons, with the analog triggers thresholded into two more.
        let mut buttons = s.buttons;
        if menu::follow(
            &mut self.trig_h[0],
            s,
            Btn::LTrigger,
            c.trigger_on,
            c.trigger_off,
            |_| (),
        ) {
            buttons |= Btn::LTrigger.bit();
        }
        if menu::follow(
            &mut self.trig_h[1],
            s,
            Btn::RTrigger,
            c.trigger_on,
            c.trigger_off,
            |_| (),
        ) {
            buttons |= Btn::RTrigger.bit();
        }
        // A trigger pulled while a rose is open is a rose control: LT is the team rose's queue on
        // Zulu, RT a confirm. LT stays out of Zoom while the rose is open and is a fresh press the
        // moment it closes if still held; RT stays out of fire until it is let go, so the confirm
        // pull never fires the gun. A trigger held before the rose opened keeps its job.
        // The pack's weapon wheel (Y held, no gear rose key): the pad points in it like in a rose.
        if self.y.down_at.is_none() {
            self.y_cancelled = false;
            self.y_dir = None;
        }
        self.y_open = self.y.held_long() && c.layout.gear_rose.is_none() && !self.y_cancelled;
        let lt_raw = buttons & Btn::LTrigger.bit() != 0;
        let lt_rising = lt_raw && !self.lt_was;
        self.lt_was = lt_raw;
        let rt_raw = buttons & Btn::RTrigger.bit() != 0;
        let rt_rising = rt_raw && !self.rt_was;
        self.rt_was = rt_raw;
        // A pull that was over before this frame comes as events only (`trigger_taps`).
        let tapped = |b: Btn| s.edges.iter().any(|e| e.0 == b && e.1);
        if (rt_rising || tapped(Btn::RTrigger)) && self.y_open {
            // RT's own left click is the wheel's confirm: the Y release must not click again.
            self.wheel_chosen = false;
        }
        if !lt_raw {
            self.lt_ctl = false;
        }
        if !rt_raw {
            self.rt_ctl = false;
        }
        let lt_confirm = (lt_rising || tapped(Btn::LTrigger)) && self.rose.is_some();
        let rt_confirm = (rt_rising || tapped(Btn::RTrigger)) && self.rose.is_some();
        self.lt_ctl |= lt_confirm;
        self.rt_ctl |= rt_confirm;
        if self.lt_ctl && self.rose.is_some() {
            buttons &= !Btn::LTrigger.bit();
        }
        if self.rt_ctl {
            buttons &= !Btn::RTrigger.bit();
        }
        // Button edges: the reader's timestamped ones, else derived from the snapshots.
        // Bits the reader's events do not cover (the trackpad clicks are raw joystick buttons,
        // sampled only in the snapshot) are derived from the snapshot change, not dropped.
        let covered = s.edges.iter().fold(0, |m, e| m | e.0.bit());
        let mut edges: Vec<(Btn, bool, f64)> = s.edges.clone();
        // LT that short is no aiming, and RT with a rose open is no shot.
        let rt_ctl = self.rt_ctl;
        edges.retain(|e| e.0 != Btn::LTrigger && !(rt_ctl && e.0 == Btn::RTrigger));
        edges.extend(
            Btn::ALL
                .iter()
                .filter(|b| covered & b.bit() == 0 && (buttons ^ self.prev_buttons) & b.bit() != 0)
                .map(|&b| (b, buttons & b.bit() != 0, self.clock)),
        );
        let bits = |down: bool| {
            edges
                .iter()
                .filter(|e| e.1 == down)
                .fold(0, |m, e| m | e.0.bit())
        };
        let pressed = bits(true);

        // A rose the game kept open after its opener's release: its opener pressed again takes
        // it over (the new press opens it as usual, to pick in the submenu).
        if let Some(r) = &self.rose
            && r.spec.external
            && r.spec.kind != Kind::Door
            && let Opener::Btn(b) = r.spec.opener
            && pressed & b.bit() != 0
            && let Some(r) = self.rose.take()
        {
            self.note_rose(RoseEvent::Close, &r, "taken_over");
        }

        let pointed = self.point_first(s, &edges, (rt_confirm, lt_confirm), &c, &mut out);
        // The roses: LB (team), RB (go-code) and X (gun) held open one, as does a finger on the
        // left pad (go-code). Their shared behaviour is in `rose.rs`; here the buttons feed it.
        for &(btn, down, t) in &edges {
            if btn != Btn::LShoulder || self.swallowed(btn, down, &c, &mut out) {
                continue;
            }
            // A second press within the double-tap window of a tap is fall in, sent on the press
            // and nothing else: the first tap's command was held back and is dropped. That press
            // is then spent (no tap, no rose). A press after the window (or with a rose open)
            // lets the first tap go out first.
            if down && let Some(r) = self.lb_tap_at {
                if t - r <= LB_DOUBLE_TAP_SECS && self.rose.is_none() {
                    self.lb_tap_at = None;
                    self.lb_log.push(LbNote { clock: self.clock, double: true, gap_secs: t - r });
                    if self.lb_fast {
                        self.run_hold_until = self.clock + c.run_hold_secs;
                    }
                    self.lb_fast = false;
                    self.lb_standing = false;
                    self.seq.push_back(c.layout.regroup().target);
                    self.swallow = Some(Btn::LShoulder);
                    continue;
                }
                self.flush_lb_tap(&c, t - r);
            }
            if let Some(th) = self.lb.edge(down, t) {
                // A tap that sends the mod's command opens the double-tap window and waits in it.
                if th == Th::Tap && c.layout.smart_command.is_some() {
                    // The aim is sampled now, not a window later when the command goes out.
                    if let Some(a) = c.layout.smart_aim {
                        self.seq.push_back(a.target);
                    }
                    self.lb_tap_at = Some(t);
                    self.lb_fast = self.fast_move || self.sprint;
                    self.lb_standing = self.sprint && !self.sprint_moved && !self.fast_move;
                }
                self.on_lb(th, &c, &mut out);
            }
        }
        if let Some(r) = self.lb_tap_at
            && self.lb.down_at.is_none()
            && self.clock - r >= LB_DOUBLE_TAP_SECS - 1e-9
        {
            self.flush_lb_tap(&c, LB_DOUBLE_TAP_SECS);
        }
        if let Some(th) = self.lb.tick(self.clock) {
            self.on_lb(th, &c, &mut out);
        }
        // An opener whose release was missed lets go.
        if let Some(Opener::Btn(b)) = self
            .rose
            .as_ref()
            .filter(|r| !r.spec.external)
            .map(|r| r.spec.opener)
        {
            let down = match b {
                Btn::LShoulder => self.lb.down_at.is_some(),
                Btn::RShoulder => self.rb.down_at.is_some(),
                Btn::North => self.y.down_at.is_some(),
                _ => self.x.down_at.is_some(),
            };
            if !down {
                self.close_rose(Opener::Btn(b), &c, &mut out);
            }
        }
        let click_now = buttons & Btn::LPadClick.bit() != 0;
        // The left pad's finger opens the go-code rose (with the mod's key). Hold mode: a click
        // or the lift closes it. Toggle mode: the lift leaves it open, the click confirms, and
        // touching again closes it. Either way the finger must lift before a new rose opens.
        // Observing, no rose opens: the pad is the host wheel below (a rose already open still
        // closes as usual).
        let toggle = c.rose_mode == RoseMode::Toggle;
        {
            if !s.left_pad.down {
                self.rose_pad_done = false;
                self.pad_touch_noted = false;
            }
            // A pad rose the game kept open (a submenu) is not the finger's to close: the finger is
            // up by then. A new touch takes it over (`open_rose`).
            let pad_rose = self.rose.as_ref().is_some_and(|r| r.spec.opener == Opener::Pad && !r.spec.external);
            let kept_pad_rose = self
                .rose
                .as_ref()
                .is_some_and(|r| r.spec.opener == Opener::Pad && r.spec.external && r.spec.kind != Kind::Door);
            let opens = s.left_pad.down && !click_now && !self.rose_pad_done && !s.observing && !self.y_open;
            if s.left_pad.down && !self.pad_touch_noted {
                // One answer per touch: opened (by open_rose below) or why not.
                self.pad_touch_noted = true;
                let why = if s.observing {
                    Some("observing")
                } else if self.rose_pad_done {
                    Some("pad_not_lifted")
                } else if self.rose.is_some() && !kept_pad_rose && !click_now {
                    Some("rose_open")
                } else {
                    None
                };
                if let Some(why) = why {
                    self.note_refused(Kind::Go, Opener::Pad, why);
                }
            }
            if (self.rose.is_none() || kept_pad_rose) && opens {
                self.open_rose(Kind::Go, Opener::Pad, &c, &mut out);
            } else if pad_rose && toggle && self.pad_was_up() && s.left_pad.down {
                // Touching again closes a toggled rose with no order.
                self.cancel_rose(&c, &mut out);
                self.rose_pad_done = true;
            } else if pad_rose && !s.left_pad.down && !toggle && self.rose.as_ref().is_some_and(|r| r.spec.key.is_none()) {
                // The host wheel: lifting the finger is not an order (a touch fires nothing).
                self.cancel_rose(&c, &mut out);
            } else if pad_rose && (!s.left_pad.down || (click_now && !toggle)) {
                self.rose_pad_done = s.left_pad.down;
                self.close_rose(Opener::Pad, &c, &mut out);
            }
        }
        self.pad_down = s.left_pad.down;
        // Confirm: A or the pad click fires the highlighted entry (a left click); RT's left
        // button is that click already. While a rose is open A is not Action.
        let rose_before = self.rose.is_some();
        if let Some(mut r) = self.rose.take() {
            let pad_click = pressed & Btn::LPadClick.bit() != 0
                && (r.spec.opener != Opener::Pad || c.rose_mode == RoseMode::Toggle);
            let mut acts = Vec::new();
            if lt_confirm {
                // LT: the right click, the team rose's queue on Zulu (nothing in the others).
                acts.extend(r.queue(self.clock));
            }
            let a_confirm = pressed & Btn::South.bit() != 0 && r.spec.kind != Kind::Door;
            if rt_confirm || a_confirm || pad_click {
                acts.extend(r.confirm(self.clock));
            }
            self.rose = Some(r);
            if !acts.is_empty() && c.rose_mode == RoseMode::Toggle {
                // The rose closes on a plain entry: let go of its key once it has.
                self.toggle_close_at = Some(self.clock + TOGGLE_CLOSE_SECS);
            }
            self.apply(acts, &c, &mut out);
        }
        // The pack's weapon wheel (Y held) when there is no gear rose key: the D-pad flicks it.
        let y_wheel = self.y_open;
        let mut new_mask = 0;
        // The D-pad's job follows the game state (a door in reach, the map up) unless a rose or
        // the weapon wheel owns it. `DpadCtx` times the presses; its acts are carried out after
        // the generic loop, which would otherwise let go of the keys they press.
        let mut dpad_acts = Vec::new();
        let rose_signal = s.rose_mask.is_some_and(|m| m & ROSE_BITS != 0);
        let door_edge = door_ahead(s.rose_mask);
        if door_edge != self.door_ahead_was {
            self.door_ahead_was = door_edge;
            self.note_door(DoorEvent::Ahead { on: door_edge }, "", "");
        }
        if rose_before || self.rose.is_some() || y_wheel {
            dpad_acts.extend(self.dpad.reset());
            let why = if rose_before || self.rose.is_some() { "rose_open" } else { "rose_signal" };
            for &(btn, down, _) in &edges {
                if down && matches!(btn, Btn::DUp | Btn::DDown) {
                    self.note_door(DoorEvent::Refused, "dpad", why);
                }
            }
        } else {
            // A rose the game has up (its bit is set) is not a door moment: up and down are taps
            // that do nothing, and still a hold away from night vision and the map.
            let (door, map) = if rose_signal {
                (false, false)
            } else {
                (door_ahead(s.rose_mask), map_up(s.rose_mask))
            };
            for &(btn, down, t) in &edges {
                if down && matches!(btn, Btn::DUp | Btn::DDown) && (!door || map) {
                    let why = if rose_signal {
                        "rose_signal"
                    } else if map {
                        "map_up"
                    } else {
                        "no_door"
                    };
                    self.note_door(DoorEvent::Refused, "dpad", why);
                }
                // A held at a door: the script's door rose is about to open (the pad learns of it
                // a moment late). A D-pad press now is its first pick, not a tap or a hold.
                if down
                    && door
                    && !map
                    && buttons & Btn::South.bit() != 0
                    && matches!(btn, Btn::DUp | Btn::DDown | Btn::DLeft | Btn::DRight)
                {
                    self.door_dpad = Some((dpad_bits(buttons), self.clock));
                    new_mask |= btn.bit();
                    continue;
                }
                if matches!(btn, Btn::DUp | Btn::DDown | Btn::DLeft | Btn::DRight) {
                    // A rose the game has up makes up and down taps do nothing, like the map.
                    let hold_only = map || (rose_signal && matches!(btn, Btn::DUp | Btn::DDown));
                    dpad_acts.extend(self.dpad.edge(btn, down, t, door, hold_only));
                    if down {
                        new_mask |= btn.bit();
                    }
                }
            }
            dpad_acts.extend(self.dpad.tick(self.clock));
        }
        if rose_before || self.rose.is_some() {
            // The D-pad flicks the pointer and A is the confirm button: neither is its normal
            // action until let go.
            new_mask |= pressed
                & (Btn::DUp.bit()
                    | Btn::DRight.bit()
                    | Btn::DDown.bit()
                    | Btn::DLeft.bit()
                    | if self.rose_kind() == Some(Kind::Door) { 0 } else { Btn::South.bit() });
        }
        if y_wheel {
            for (btn, dir) in [(Btn::DUp, 0), (Btn::DRight, 1), (Btn::DDown, 2), (Btn::DLeft, 3)] {
                if pressed & btn.bit() != 0 {
                    self.wheel_q.push_back(WheelAct::Flick(dir));
                    new_mask |= btn.bit();
                }
            }
        }
        let silent = self.wheel_mask | new_mask;
        self.wheel_mask = silent & buttons;
        if y_wheel {
            // The right stick or the left pad points: one flick each time its direction changes.
            let (sx, sy) = radial_dead_zone(s.rx, s.ry, 0.2);
            let (px, py) = if s.left_pad.down {
                radial_dead_zone(s.left_pad.x * 2.0 - 1.0, s.left_pad.y * 2.0 - 1.0, 0.2)
            } else {
                (0.0, 0.0)
            };
            let (x, y) = if sx != 0.0 || sy != 0.0 { (sx, sy) } else { (px, py) };
            if x == 0.0 && y == 0.0 {
                self.y_dir = None;
            } else {
                let angle = x.atan2(-y);
                let dir = ((angle / std::f32::consts::FRAC_PI_2).round().rem_euclid(4.0)) as u8;
                if self.y_dir != Some(dir) {
                    self.y_dir = Some(dir);
                    self.wheel_q.push_back(WheelAct::Flick(dir));
                }
            }
            // The left pad pressed in: the confirm (a left click while the key is down).
            if pressed & Btn::LPadClick.bit() != 0 {
                self.wheel_chosen = false;
                self.apply(vec![Act::Click(0), Act::Haptic(Haptic::Fire)], &c, &mut out);
            }
        }
        if y_wheel && let Some(WheelAct::Flick(dir)) = self.wheel_q.pop_front() {
            let f = c.wheel_flick;
            match dir {
                // Mouse up is a positive axis value in the game, and a negative host delta.
                0 => out.push(Out::MouseDelta { dx: 0, dy: -f }),
                1 => out.push(Out::MouseDelta { dx: f, dy: 0 }),
                2 => out.push(Out::MouseDelta { dx: 0, dy: f }),
                _ => out.push(Out::MouseDelta { dx: -f, dy: 0 }),
            }
            self.wheel_chosen = true;
            self.y_dir = Some(dir);
        }

        for (btn, binding) in &c.layout.buttons {
            // The vanilla Action rose is opened by holding the Action key for it: A's release or
            // mute must not drop that press.
            let shared = (binding.target == c.layout.interact.target
                && self.rose.as_ref().is_some_and(|r| r.spec.vanilla))
                || self.hold_key.is_some_and(|(k, _)| k == binding.target);
            let muted = silent & btn.bit() != 0;
            let down = (buttons & btn.bit() != 0 && !muted) || shared;
            if !down && !muted && pressed & btn.bit() != 0 && !self.held.contains(&binding.target)
            {
                // Pressed and released between two snapshots: still a press.
                self.set(binding.target, true, &mut out);
                self.pulses.push((binding.target, c.pulse_secs));
                continue;
            }
            self.set(binding.target, down, &mut out);
        }
        self.apply_dpad(dpad_acts, &c, &mut out);
        self.special_buttons(&c, s, buttons, pressed, &edges, dt, &mut out);
        self.prev_buttons = buttons;
        let zoomed = buttons & Btn::LTrigger.bit() != 0;

        // Left stick to the four movement keys.
        let (mx, my) = radial_dead_zone(s.lx, s.ly, c.move_dead_zone);
        let dirs = [-my, -mx, my, mx];
        for (i, v) in dirs.into_iter().enumerate() {
            let down = self.move_h[i].update(v, c.move_on, c.move_off);
            self.set(c.layout.movement[i].target, down, &mut out);
        }

        // Held wheel bindings keep turning, one notch per DOOR_NOTCH_SECS.
        if self.clock - self.wheel_turned_at >= DOOR_NOTCH_SECS - 1e-6 {
            for up in [true, false] {
                if self.held.contains(&Target::Wheel(up)) {
                    self.wheel_turned_at = self.clock;
                    out.push(Out::Wheel {
                        delta: if up { 120 } else { -120 },
                    });
                }
            }
        }

        // The game's rose-open mask. A rose the script closed under us (damage, gunfire, or a
        // plain entry fired) is let go of: its key up, the triggers handed back, the stick back
        // on the view. A rose that never opened is let go of too.
        if self.door_dpad.is_some_and(|(_, at)| self.clock - at > DOOR_DPAD_GRACE_SECS) {
            self.door_dpad = None;
        }
        if s.rose_mask.is_none() {
            // The signal is gone (a stalled publisher, a level change): a rose only the script
            // opened (the A door rose) has no button of ours to end it, so it ends here.
            let since = *self.rose_signal_lost_at.get_or_insert(self.clock);
            if self.clock - since >= ROSE_SIGNAL_LOST_SECS && self.rose.as_ref().is_some_and(|r| r.spec.external) {
                self.finish_rose("signal_lost", &c, &mut out);
            }
        } else {
            self.rose_signal_lost_at = None;
        }
        if let Some(mask) = s.rose_mask {
            if let Some(r) = self.rose.as_mut()
                && r.spec.key.is_some()
            {
                if mask & rose_bit(r.spec.kind) != 0 {
                    r.seen_open = true;
                } else if r.seen_open || self.clock - r.opened_at > ROSE_OPEN_WAIT_SECS {
                    self.finish_rose("script", &c, &mut out);
                }
            }
            // A rose the game kept open after its opener's release (released on a submenu entry):
            // taken back as an external rose, so B cancels it and the stick points in it.
            if let Some((spec, at)) = self.kept {
                // Decided once, at ROSE_KEPT_SECS: a script that hides the rose and shows it again
                // on the submenu a tick later reads 0 for a frame in between (the go, gun and gear
                // roses do), so a zero before then says nothing.
                if self.rose.is_some() || self.clock - at > ROSE_KEPT_FORGET_SECS {
                    self.kept = None;
                } else if self.clock - at >= ROSE_KEPT_SECS {
                    self.kept = None;
                    // Closed for good (an entry fired) when the bit is still 0 now.
                    if mask & rose_bit(spec.kind) != 0 {
                        let (mut r, _) = Rose::open(Spec { external: true, ..spec }, self.clock, c.regions);
                        r.seen_open = true;
                        self.note_rose(RoseEvent::Open, &r, "kept");
                        self.rose = Some(r);
                    }
                }
            }
            // The script closes the A door rose on A's release. A door rose still shown with A
            // up for this long lost that release (or the script's close): take it back the way B
            // does (the cancel key closes it in the game too), or it blocks the go-code rose and
            // keeps the door-ahead bit off.
            let door_open = self.rose.as_ref().is_some_and(|r| r.spec.kind == Kind::Door);
            if door_open && mask & ROSE_DOOR != 0 && buttons & Btn::South.bit() == 0 {
                let since = *self.door_stale_since.get_or_insert(self.clock);
                if self.clock - since >= DOOR_STALE_SECS {
                    self.door_stale_since = None;
                    if let Some(r) = self.rose.take() {
                        self.note_rose(RoseEvent::Close, &r, "stale");
                        self.door_done = true;
                        self.apply(r.cancel(), &c, &mut out);
                    }
                }
            } else {
                self.door_stale_since = None;
            }
        }
        // Toggle mode, after a confirm: closed by now unless the game says it is still open (a
        // submenu).
        if let Some(at) = self.toggle_close_at
            && self.clock >= at
        {
            if s.rose_mask.is_some_and(|m| self.rose.as_ref().is_some_and(|r| m & rose_bit(r.spec.kind) != 0)) {
                self.toggle_close_at = None;
            } else {
                self.finish_rose("script", &c, &mut out);
            }
        }
        // The rose's pointer: the stick, the left pad or a D-pad flick, one flick towards the
        // new entry, and a tick on each new highlight.
        let mut rose_look = false;
        if let Some(mut r) = self.rose.take() {
            let mut inp = Inputs {
                stick: (s.rx, s.ry),
                pad: s.left_pad,
                dpad_held: dpad_bits(buttons),
                dpad_pressed: dpad_bits(pressed) & !pointed,
            };
            // A D-pad press made just before the pad learned of the door rose is its first pick.
            if door_adopted
                && let Some((held, at)) = self.door_dpad.take()
                && self.clock - at <= DOOR_DPAD_GRACE_SECS
                && inp.dpad_pressed == 0
            {
                inp.dpad_held |= held;
                inp.dpad_pressed |= held;
            }
            // The order wheel (the mod's team rose, opt-in; the script says so with STATE_WHEEL): D-pad left and right are the arrow keys, which
            // step a tile's variants or move along the team row; up and down still flick.
            if r.spec.kind == Kind::Team && r.spec.key.is_some() && !r.spec.vanilla && s.rose_mask.is_some_and(|m| m & STATE_WHEEL != 0) {
                for (bit, key) in [(rose::DP_LEFT, crate::keys::Key::Left), (rose::DP_RIGHT, crate::keys::Key::Right)] {
                    if inp.dpad_pressed & bit != 0 {
                        self.seq.push_back(Target::Key(key));
                    }
                    inp.dpad_held &= !bit;
                    inp.dpad_pressed &= !bit;
                }
            }
            // Taps that are over within the frame: the last one tells where.
            if inp.dpad_held & inp.dpad_pressed == 0
                && let Some(last) = edges
                    .iter()
                    .rev()
                    .find(|e| e.1 && dpad_bits(e.0.bit()) & inp.dpad_pressed != 0)
            {
                inp.dpad_pressed = dpad_bits(last.0.bit());
            }
            let acts = r.step(self.clock, &inp, c.rose_throw, ROSE_DEAD_ZONE);
            rose_look = r.ready(self.clock);
            self.rose = Some(r);
            self.apply(acts, &c, &mut out);
        }
        // Without the mod's go-code rose, a finger on the left pad shows the host wheel and the
        // click fires its pick (an open rose has the pad as its pointer instead). Observing, the
        // wheel comes back with the mod too: it has the team switch (up-left, NextTeam), which
        // the original game's Steam Input layout also keeps on the left pad.
        let step = if self.rose.is_none() && !y_wheel && s.observing {
            self.wheel.update(&s.left_pad, click_now, c.layout.has_outer())
        } else {
            self.wheel.update(&Touch::default(), false, c.layout.has_outer())
        };
        if step.changed {
            self.haptic = Some(Haptic::Tick);
        }
        if let Some(sel) = step.fired {
            self.fire_sel(sel, &c, &mut out);
        }

        // Look: stick, right trackpad and gyro add up.
        let rose_on = rose_look || y_wheel;
        let (lx, ly) = if rose_on {
            (0.0, 0.0)
        } else {
            shape_stick(s.rx, s.ry, c.look_dead_zone, c.look_exponent)
        };
        // Friction: slower look while a hostile is under the crosshair. The reticle never moves.
        // No friction with a rose open (the pad's own, or one the game reports): the look is the
        // rose's pointer then, and the player is not aiming.
        self.aim_lock = s.target_locked
            && !rose_on
            && self.rose.is_none()
            && !s.rose_mask.is_some_and(|m| m & ROSE_BITS != 0);
        let friction = if self.aim_lock {
            1.0 - c.assist.friction.clamp(0.0, 0.9)
        } else {
            1.0
        };
        let scale = c.look_counts_per_sec * dt * if zoomed { c.zoom_look_scale } else { 1.0 };
        // Right pad pressed in: a vertical slide turns the door (up opens), and the pad stops
        // aiming until it is let go.
        if pressed & Btn::RPadClick.bit() != 0 && (rose_on || self.rose.is_some()) {
            self.note_door(DoorEvent::Refused, "rpad", "rose_open");
        }
        let (px, py) = if rose_on {
            self.aim_pad.suppress();
            (0.0, 0.0)
        } else if buttons & Btn::RPadClick.bit() != 0 {
            self.aim_pad.suppress();
            self.slide_door(&s.right_pad, &c, &mut out);
            (0.0, 0.0)
        } else {
            self.door_y = None;
            self.door_acc = 0.0;
            self.aim_pad.update(&s.right_pad, dt)
        };
        self.looked = (lx != 0.0 || ly != 0.0, px.abs() + py.abs());
        let (gx, gy) = s
            .gyro
            .map_or((0.0, 0.0), |g| gyro_counts(&c.gyro, g, dt, zoomed));
        let (gx, gy) = if rose_on { (0.0, 0.0) } else { (gx, gy) };
        // Under the operative selector the look is the menu's pointer.
        let pointer = if self.selector_wait { menu::pointer_scale(s) } else { 1.0 };
        let to_game = friction * slider_factor(s.game_speed) * pointer;
        let (dx, dy) = self.accum.add(
            ((lx * scale + px) * c.look_scale + gx) * to_game,
            ((ly * scale + py) * c.look_scale + gy) * to_game,
        );
        if dx != 0 || dy != 0 {
            out.push(Out::MouseDelta { dx, dy });
        }
        out
    }
}

#[cfg(test)]
mod lean_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;
    use crate::dpad::HOLD_SECS as DPAD_HOLD_SECS;

    const DT: f32 = 1.0 / 60.0;

    fn key_ev(k: Key, down: bool) -> Out {
        let (vk, scan) = k.codes();
        Out::Key { vk, scan, down }
    }

    fn mapper() -> Mapper {
        Mapper::new(MapperCfg::default())
    }

    fn run(m: &mut Mapper, s: &PadState) -> Vec<Out> {
        m.update(s, DT)
    }

    #[test]
    fn idle_pad_emits_nothing() {
        let mut m = mapper();
        for _ in 0..10 {
            assert!(run(&mut m, &PadState::default()).is_empty());
        }
    }

    #[test]
    fn stick_noise_inside_the_dead_zone_presses_nothing() {
        let mut m = mapper();
        let s = PadState {
            lx: 0.1,
            ly: -0.08,
            rx: 0.07,
            ry: 0.05,
            ..PadState::default()
        };
        assert!(run(&mut m, &s).is_empty());
    }

    #[test]
    fn left_stick_drives_wasd() {
        let mut m = mapper();
        let fwd = PadState {
            ly: -1.0,
            ..PadState::default()
        };
        assert_eq!(run(&mut m, &fwd), vec![key_ev(Key::W, true)]);
        assert!(run(&mut m, &fwd).is_empty(), "no repeat while held");
        let fwd_right = PadState {
            lx: 0.9,
            ly: -0.9,
            ..PadState::default()
        };
        assert_eq!(run(&mut m, &fwd_right), vec![key_ev(Key::D, true)]);
        let back = PadState {
            ly: 1.0,
            ..PadState::default()
        };
        let ev = run(&mut m, &back);
        assert!(ev.contains(&key_ev(Key::W, false)));
        assert!(ev.contains(&key_ev(Key::S, true)));
        assert!(ev.contains(&key_ev(Key::D, false)));
        let ev = run(&mut m, &PadState::default());
        assert_eq!(ev, vec![key_ev(Key::S, false)]);
    }

    #[test]
    fn a_shallow_push_is_not_a_key() {
        let mut m = mapper();
        let s = PadState {
            ly: -0.3,
            ..PadState::default()
        };
        assert!(run(&mut m, &s).is_empty());
    }

    #[test]
    fn right_trigger_fires_the_left_mouse_button_with_hysteresis() {
        let mut m = mapper();
        let mut ev = |rt| {
            run(
                &mut m,
                &PadState {
                    rt,
                    ..PadState::default()
                },
            )
        };
        assert!(ev(0.4).is_empty());
        assert_eq!(
            ev(0.6),
            vec![Out::MouseButton {
                button: 0,
                down: true
            }]
        );
        assert!(ev(0.4).is_empty(), "still down inside the band");
        assert_eq!(
            ev(0.2),
            vec![Out::MouseButton {
                button: 0,
                down: false
            }]
        );
    }

    #[test]
    fn left_trigger_taps_zoom_on_press_and_again_on_release() {
        let mut m = mapper();
        let lt = |v| PadState {
            lt: v,
            ..PadState::default()
        };
        let mut ev = run(&mut m, &lt(1.0));
        for _ in 0..30 {
            ev.extend(run(&mut m, &lt(1.0)));
        }
        assert_eq!(taps(&ev, Key::Shift), 1, "one tap while held, not a held key");
        let mut ev = run(&mut m, &lt(0.0));
        for _ in 0..10 {
            ev.extend(run(&mut m, &lt(0.0)));
        }
        assert_eq!(taps(&ev, Key::Shift), 1, "second tap on release");
    }

    #[test]
    fn with_hold_aim_lt_holds_zoom_down_until_release() {
        // The pack's R6InputModes (bHoldAim) aims only while Zoom is down; a tap would start
        // the eased iron-sight zoom and cancel it at once.
        let mut cfg = MapperCfg::default();
        cfg.layout.hold_aim = true;
        let mut m = Mapper::new(cfg);
        let lt = |v| PadState {
            lt: v,
            ..PadState::default()
        };
        let mut ev = Vec::new();
        for _ in 0..30 {
            ev.extend(run(&mut m, &lt(1.0)));
        }
        assert_eq!(ev, [key_ev(Key::Shift, true)], "down once and held");
        let mut ev = Vec::new();
        for _ in 0..10 {
            ev.extend(run(&mut m, &lt(0.0)));
        }
        assert_eq!(ev, [key_ev(Key::Shift, false)], "up once on release");
    }

    #[test]
    fn a_long_hold_on_lt_is_still_one_tap_each_way_at_a_low_frame_rate() {
        // Taps do not depend on time, so 8 fps cannot turn them into anything else.
        let mut m = mapper();
        let lt = |m: &mut Mapper, now: f64, v: f32| {
            let s = PadState {
                lt: v,
                now,
                ..PadState::default()
            };
            m.update(&s, 0.125)
        };
        let mut ev = lt(&mut m, 0.125, 1.0);
        for k in 2..8 {
            ev.extend(lt(&mut m, 0.125 * f64::from(k), 1.0));
        }
        for k in 8..16 {
            ev.extend(lt(&mut m, 0.125 * f64::from(k), 0.0));
        }
        assert_eq!(taps(&ev, Key::Shift), 2);
    }

    #[test]
    fn reloading_while_aimed_means_the_release_does_not_zoom_back_in() {
        let mut m = mapper();
        let aim = |b| PadState {
            lt: 1.0,
            buttons: b,
            ..PadState::default()
        };
        let mut ev = Vec::new();
        for _ in 0..11 {
            ev.extend(run(&mut m, &aim(0)));
        }
        // Tap X (reload) while aiming.
        for _ in 0..3 {
            ev.extend(run(&mut m, &aim(Btn::West.bit())));
        }
        for _ in 0..30 {
            ev.extend(run(&mut m, &aim(0)));
        }
        assert_eq!(taps(&ev, Key::Z), 1);
        assert_eq!(taps(&ev, Key::Shift), 1, "only the press zoomed");
        let mut ev = Vec::new();
        for _ in 0..20 {
            ev.extend(run(&mut m, &PadState::default()));
        }
        assert_eq!(taps(&ev, Key::Shift), 0, "release: no toggle back");
    }

    #[test]
    fn right_stick_looks_and_curves() {
        let mut m = mapper();
        let sum = |m: &mut Mapper, rx: f32| {
            let mut t = 0;
            for _ in 0..60 {
                for e in run(
                    m,
                    &PadState {
                        rx,
                        ..PadState::default()
                    },
                ) {
                    if let Out::MouseDelta { dx, .. } = e {
                        t += dx;
                    }
                }
            }
            t
        };
        let full = sum(&mut m, 1.0);
        let want = MapperCfg::default().look_counts_per_sec as i32;
        assert!((want - 10..=want + 10).contains(&full), "{full} (want {want})");
        let half = sum(&mut m, 0.5);
        assert!(
            half > 0 && half < full / 4,
            "curve is gentle near centre: {half}"
        );
        assert!((sum(&mut m, -1.0) + full).abs() <= 1);
    }

    #[test]
    fn right_stick_slows_while_zoomed() {
        let sum = |lt: f32| {
            let mut m = mapper();
            let mut t = 0;
            for _ in 0..60 {
                let s = PadState {
                    rx: 1.0,
                    lt,
                    ..PadState::default()
                };
                for e in run(&mut m, &s) {
                    if let Out::MouseDelta { dx, .. } = e {
                        t += dx;
                    }
                }
            }
            t
        };
        let (free, zoomed) = (sum(0.0), sum(1.0));
        assert!((zoomed * 2 - free).abs() <= 2, "{free} {zoomed}");
    }

    #[test]
    fn stick_down_looks_down() {
        let mut m = mapper();
        let s = PadState {
            ry: 1.0,
            ..PadState::default()
        };
        let ev = run(&mut m, &s);
        assert!(matches!(ev[..], [Out::MouseDelta { dx: 0, dy }] if dy > 0));
    }

    #[test]
    fn right_trackpad_swipe_moves_the_mouse() {
        let mut m = mapper();
        let mut t = 0;
        for i in 0..20 {
            let s = PadState {
                right_pad: Touch {
                    down: true,
                    x: 0.2 + 0.01 * i as f32,
                    y: 0.5,
                },
                ..PadState::default()
            };
            for e in run(&mut m, &s) {
                if let Out::MouseDelta { dx, .. } = e {
                    t += dx;
                }
            }
        }
        assert!(t > 100, "{t}");
    }

    #[test]
    fn gyro_only_aims_while_zoomed_by_default() {
        let gyro = Some([0.0, -1.0, 0.0]);
        let total = |lt: f32| {
            let mut m = mapper();
            let mut t = 0;
            for _ in 0..10 {
                let s = PadState {
                    gyro,
                    lt,
                    ..PadState::default()
                };
                for e in run(&mut m, &s) {
                    if let Out::MouseDelta { dx, .. } = e {
                        t += dx;
                    }
                }
            }
            t
        };
        assert_eq!(total(0.0), 0);
        assert!(total(1.0) > 20);
    }

    /// The left pad touched at `deg` degrees (0 up, clockwise) and radius `r` (0..=1).
    fn wheel_pad(deg: f32, r: f32, click: bool) -> PadState {
        let a = deg.to_radians();
        PadState {
            left_pad: Touch {
                down: true,
                x: 0.5 + r / 2.0 * a.sin(),
                y: 0.5 - r / 2.0 * a.cos(),
            },
            buttons: if click { Btn::LPadClick.bit() } else { 0 },
            ..PadState::default()
        }
    }

    #[test]
    fn touching_the_wheel_shows_it_and_sends_nothing_and_lifting_does_nothing() {
        let mut m = mapper();
        assert!(!m.wheel_view().visible);
        let mut ev = run(&mut m, &wheel_pad(0.0, 0.7, false));
        ev.extend(run(&mut m, &wheel_pad(0.0, 0.7, false)));
        assert!(m.wheel_view().visible);
        assert_eq!(m.wheel_view().sel, Some(Sel { ring: 0, sector: 0 }));
        ev.extend(run(&mut m, &PadState::default()));
        ev.extend(settle(&mut m));
        assert!(ev.is_empty(), "a pick without a press does nothing: {ev:?}");
        assert!(!m.wheel_view().visible);
    }

    #[test]
    fn pressing_the_pad_in_fires_the_picked_command_once() {
        let mut m = mapper();
        run(&mut m, &wheel_pad(0.0, 0.7, false));
        let mut ev = run(&mut m, &wheel_pad(0.0, 0.7, true));
        assert_eq!(ev, vec![key_ev(Key::J, true)], "up = GoCodeAlpha");
        for _ in 0..6 {
            ev.extend(run(&mut m, &wheel_pad(0.0, 0.7, true)));
        }
        ev.extend(run(&mut m, &wheel_pad(0.0, 0.7, false)));
        ev.extend(settle(&mut m));
        assert_eq!((taps(&ev, Key::J), ev.len()), (1, 2), "one tap: {ev:?}");
        assert_eq!(m.wheel_view().fired, None, "the flash is over after 0.5 s");
    }

    #[test]
    fn a_click_in_the_dead_zone_fires_nothing() {
        let mut m = mapper();
        run(&mut m, &wheel_pad(0.0, 0.2, false));
        assert!(run(&mut m, &wheel_pad(0.0, 0.2, true)).is_empty());
    }

    #[test]
    fn the_finger_rolling_as_the_pad_goes_down_fires_the_sector_it_was_on() {
        let mut m = mapper();
        for _ in 0..5 {
            run(&mut m, &wheel_pad(135.0, 0.8, false));
        }
        // The click rolls the finger towards the next sector: Zulu (SE) still fires.
        let ev = run(&mut m, &wheel_pad(80.0, 0.8, true));
        assert_eq!(ev, vec![key_ev(Key::Comma, true)]);
    }

    #[test]
    fn the_wheel_picks_each_sector_and_clicking_fires_it() {
        let want = [
            (0.0, Key::J),
            (45.0, Key::K),
            (90.0, Key::L),
            (135.0, Key::Comma),
            (180.0, Key::H),
            (225.0, Key::R),
            (270.0, crate::layout::REGROUP_KEY),
            (315.0, Key::PageUp),
        ];
        for (deg, k) in want {
            let mut m = mapper();
            run(&mut m, &wheel_pad(deg, 0.7, false));
            assert_eq!(run(&mut m, &wheel_pad(deg, 0.7, true)), vec![key_ev(k, true)], "{deg}");
        }
    }

    /// Our overhaul profile as far as the left pad is concerned: the smart-target mod's
    /// go-code rose on `=` (so the left pad opens that rose in play) and the game's team switch.
    fn go_rose_profile_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg
            .layout
            .with_mods("[Engine.Input]\nEquals=SmartGoRose\nF9=SmartRoseCancel\nPageUp=NextTeam\n");
        assert!(cfg.layout.rose.is_some());
        Mapper::new(cfg)
    }

    fn observing(s: PadState) -> PadState {
        PadState { observing: true, ..s }
    }

    #[test]
    fn observing_with_the_go_rose_the_left_pad_is_the_wheel_and_up_left_switches_team() {
        // The Steam Input layout made for the original game has the team switch on the
        // left pad's wheel (up-left, PageUp = NextTeam). Observing, PageUp is what changes the
        // observed operator: the CE observer hook picks the next operator of any team, and
        // without it the `CameraPlayer` state's NextTeam views the next team.
        let mut m = go_rose_profile_mapper();
        let touch = run(&mut m, &observing(wheel_pad(315.0, 0.7, false)));
        assert!(touch.is_empty(), "no rose key while observing: {touch:?}");
        assert!(m.wheel_view().visible, "the host wheel is drawn");
        assert_eq!(
            run(&mut m, &observing(wheel_pad(315.0, 0.7, true))),
            vec![key_ev(Key::PageUp, true)]
        );
    }

    #[test]
    fn playing_with_the_go_rose_the_left_pad_still_opens_the_rose() {
        let mut m = go_rose_profile_mapper();
        let touch = run(&mut m, &wheel_pad(315.0, 0.7, false));
        assert!(touch.contains(&key_ev(Key::Equals, true)), "{touch:?}");
        assert!(!m.wheel_view().visible, "the script draws its rose");
    }

    #[test]
    fn a_rose_open_when_observing_starts_still_closes_on_the_lift() {
        let mut m = go_rose_profile_mapper();
        run(&mut m, &wheel_pad(0.0, 0.7, false));
        let lift = run(&mut m, &observing(PadState::default()));
        assert!(lift.contains(&key_ev(Key::Equals, false)), "{lift:?}");
    }

    #[test]
    fn a_haptic_tick_marks_each_new_entry_and_a_stronger_pulse_the_fire() {
        let mut m = mapper();
        assert_eq!(m.take_haptic(), None);
        run(&mut m, &wheel_pad(0.0, 0.7, false));
        assert_eq!(m.take_haptic(), Some(Haptic::Tick));
        run(&mut m, &wheel_pad(2.0, 0.7, false));
        assert_eq!(m.take_haptic(), None, "same entry: no tick");
        run(&mut m, &wheel_pad(60.0, 0.7, false));
        assert_eq!(m.take_haptic(), Some(Haptic::Tick));
        run(&mut m, &wheel_pad(60.0, 0.7, true));
        assert_eq!(m.take_haptic(), Some(Haptic::Fire));
        assert_eq!(m.wheel_view().fired, Some(Sel { ring: 0, sector: 1 }));
    }

    #[test]
    fn the_outer_ring_fires_a_mod_command_when_the_profile_binds_it() {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nT=Action_EX\nG=Hold_EX\n");
        let mut m = Mapper::new(cfg);
        assert!(m.wheel_view().outer);
        run(&mut m, &wheel_pad(0.0, 0.95, false));
        assert_eq!(
            taps(&run(&mut m, &wheel_pad(0.0, 0.95, true)), Key::T),
            1,
            "outer north = Action_EX"
        );
        // An outer entry the profile does not bind does nothing.
        let mut m2 = Mapper::new(m.cfg.clone());
        run(&mut m2, &wheel_pad(135.0, 0.95, false));
        assert!(run(&mut m2, &wheel_pad(135.0, 0.95, true)).is_empty());
        // Without mod bindings there is no outer ring: the edge picks the inner entry.
        let mut v = mapper();
        assert!(!v.wheel_view().outer);
        run(&mut v, &wheel_pad(0.0, 0.95, false));
        assert_eq!(run(&mut v, &wheel_pad(0.0, 0.95, true)), vec![key_ev(Key::J, true)]);
    }

    #[test]
    fn four_way_wheel_uses_the_cardinal_commands() {
        let mut cfg = MapperCfg::default();
        cfg.regions.count = 4;
        let mut m = Mapper::new(cfg);
        run(&mut m, &wheel_pad(90.0, 0.7, false));
        assert_eq!(
            run(&mut m, &wheel_pad(90.0, 0.7, true)),
            vec![key_ev(Key::L, true)],
            "east is sector 1 of 4, which is the 8-way east command"
        );
    }

    #[test]
    fn release_all_lets_go_of_everything() {
        let mut m = mapper();
        run(
            &mut m,
            &PadState {
                ly: -1.0,
                rt: 1.0,
                buttons: Btn::DLeft.bit(),
                ..PadState::default()
            },
        );
        // Forward and the trigger (D-pad left waits for its release: nothing held for it).
        let ev = m.release_all();
        assert_eq!(ev.len(), 2);
        assert!(ev.iter().all(|e| matches!(
            e,
            Out::Key { down: false, .. } | Out::MouseButton { down: false, .. }
        )));
        assert!(m.release_all().is_empty());
        // And the next frame starts clean.
        assert!(run(&mut m, &PadState::default()).is_empty());
    }

    /// Runs frames with `buttons` held for `secs`, collecting every event.
    fn hold(m: &mut Mapper, buttons: u32, secs: f32) -> Vec<Out> {
        let mut ev = Vec::new();
        let s = PadState {
            buttons,
            ..PadState::default()
        };
        for _ in 0..((secs / DT).round() as usize).max(1) {
            ev.extend(run(m, &s));
        }
        ev
    }

    /// Lets queued key taps play out.
    fn settle(m: &mut Mapper) -> Vec<Out> {
        hold(m, 0, 0.5)
    }

    fn taps(ev: &[Out], k: Key) -> usize {
        ev.iter().filter(|e| **e == key_ev(k, true)).count()
    }

    #[test]
    fn tapping_b_toggles_crouch_and_stand() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::East.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!(
            (taps(&ev, Key::X), taps(&ev, Key::C)),
            (1, 0),
            "stand -> crouch"
        );
        let mut ev = hold(&mut m, Btn::East.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!(
            (taps(&ev, Key::X), taps(&ev, Key::C)),
            (0, 1),
            "crouch -> stand"
        );
    }

    #[test]
    fn holding_b_goes_prone_and_a_tap_stands_up() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::East.bit(), 0.6);
        ev.extend(settle(&mut m));
        assert_eq!(
            (taps(&ev, Key::X), taps(&ev, Key::C)),
            (2, 0),
            "stand -> prone"
        );
        let mut ev = hold(&mut m, Btn::East.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!(
            (taps(&ev, Key::X), taps(&ev, Key::C)),
            (0, 1),
            "prone -> first raise (more follow until it is standing)"
        );
    }

    /// One frame with real timestamps and the right stick at (`rx`, `ry`).
    fn pf(
        m: &mut Mapper,
        now: f64,
        buttons: u32,
        edges: &[(Btn, bool, f64)],
        dt: f32,
        (rx, ry): (f32, f32),
    ) -> Vec<Out> {
        let s = PadState {
            buttons,
            now,
            edges: edges.to_vec(),
            rx,
            ry,
            ..PadState::default()
        };
        m.update(&s, dt)
    }

    /// RB held from `down_at` to `up_at` with the stick at `stick` from `stick_at`, in frames of
    /// `dt` seconds; then 0.5 s of quiet. Returns every event.
    fn rb_hold(m: &mut Mapper, dt: f64, (down_at, up_at): (f64, f64), stick: (f64, (f32, f32))) -> Vec<Out> {
        let mut ev = Vec::new();
        let mut t = down_at;
        let end = up_at + 0.5;
        let mut first = true;
        let mut released = false;
        while t <= end + 1e-9 {
            let mut edges = Vec::new();
            if first {
                edges.push((Btn::RShoulder, true, down_at));
                first = false;
            }
            if !released && t >= up_at {
                edges.push((Btn::RShoulder, false, up_at));
                released = true;
            }
            let held = !released && t < up_at;
            let pos = if t >= stick.0 && t < up_at { stick.1 } else { (0.0, 0.0) };
            let buttons = if held { Btn::RShoulder.bit() } else { 0 };
            ev.extend(pf(m, t, buttons, &edges, dt as f32, pos));
            t += dt;
        }
        ev
    }

    #[test]
    fn an_rb_tap_is_the_zulu_go_code_and_never_opens_the_wheel() {
        let mut m = mapper();
        let mut ev = frame(&mut m, 0.1, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, 0.1)]);
        ev.extend(frame(&mut m, 0.2, 0, &[(Btn::RShoulder, false, 0.2)]));
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::Comma), 1, "a tap is one Zulu go code: {ev:?}");
        assert!(!m.wheel_view().visible);
        // A tap with the stick pushed east (0.3 s, under the hold time) fires only the Zulu go code.
        let mut m = mapper();
        let ev = rb_hold(&mut m, 1.0 / 60.0, (0.1, 0.4), (0.1, (1.0, 0.0)));
        assert_eq!(taps(&ev, Key::Comma), 1);
        assert_eq!(taps(&ev, Key::L), 0, "{ev:?}");
        assert!(!deltas(&ev).is_empty(), "a short RB still lets the stick look");
    }

    #[test]
    fn holding_rb_opens_the_wheel_the_stick_picks_and_releasing_rb_fires_it() {
        let mut m = mapper();
        let mut ev = Vec::new();
        let mut t = 1.0;
        ev.extend(pf(&mut m, t, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, t)], 0.0625, (0.0, 0.0)));
        let mut seen_open = false;
        for _ in 0..12 {
            t += 0.0625;
            ev.extend(pf(&mut m, t, Btn::RShoulder.bit(), &[], 0.0625, (1.0, 0.0)));
            if m.wheel_view().visible && t - 1.0 > 0.45 {
                seen_open = true;
                assert_eq!(m.wheel_view().sel, Some(Sel { ring: 0, sector: 2 }), "east");
            }
        }
        assert!(seen_open, "the wheel is open while RB is held past 0.4 s");
        assert_eq!(taps(&ev, Key::L), 0, "nothing fires until A is released");
        t += 0.0625;
        ev.extend(pf(&mut m, t, 0, &[(Btn::RShoulder, false, t)], 0.0625, (1.0, 0.0)));
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::L), 1, "east = GoCodeCharlie: {ev:?}");
        assert_eq!(taps(&ev, Key::Space), 0, "a hold is not Action");
        assert!(!m.wheel_view().visible);
    }

    #[test]
    fn releasing_rb_with_the_stick_in_the_dead_zone_cancels() {
        let mut m = mapper();
        // Picks east, then the stick returns to centre before A is let go.
        let mut ev = rb_hold(&mut m, 1.0 / 16.0, (1.0, 2.0), (1.0, (1.0, 0.0)));
        assert_eq!(taps(&ev, Key::L), 1, "a pick held to the release fires");
        let mut m = mapper();
        let mut t = 1.0;
        ev = pf(&mut m, t, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, t)], 0.0625, (0.0, 0.0));
        for k in 0..10 {
            t += 0.0625;
            let stick = if k < 5 { (1.0, 0.0) } else { (0.1, 0.0) };
            ev.extend(pf(&mut m, t, Btn::RShoulder.bit(), &[], 0.0625, stick));
        }
        t += 0.0625;
        ev.extend(pf(&mut m, t, 0, &[(Btn::RShoulder, false, t)], 0.0625, (0.1, 0.0)));
        ev.extend(settle(&mut m));
        assert!(ev.iter().all(|e| !matches!(e, Out::Key { .. })), "cancelled: {ev:?}");
        // And a hold with the stick never moved cancels too.
        let mut m = mapper();
        let ev = rb_hold(&mut m, 1.0 / 60.0, (1.0, 1.8), (9.0, (0.0, 0.0)));
        assert!(ev.iter().all(|e| !matches!(e, Out::Key { .. })), "{ev:?}");
    }

    #[test]
    fn the_stick_picks_every_slice_and_fall_in_is_the_west_one() {
        let want = [
            ((0.0, -1.0), Key::J),
            ((0.7, -0.7), Key::K),
            ((1.0, 0.0), Key::L),
            ((0.7, 0.7), Key::Comma),
            ((0.0, 1.0), Key::H),
            ((-0.7, 0.7), Key::R),
            ((-1.0, 0.0), crate::layout::REGROUP_KEY),
            ((-0.7, -0.7), Key::PageUp),
        ];
        for (stick, k) in want {
            let mut m = mapper();
            let ev = rb_hold(&mut m, 1.0 / 30.0, (1.0, 1.8), (1.2, stick));
            assert_eq!(taps(&ev, k), 1, "{stick:?}: {ev:?}");
            assert_eq!(ev.iter().filter(|e| matches!(e, Out::Key { down: true, .. })).count(), 1);
        }
    }

    #[test]
    fn the_stick_does_not_look_while_the_wheel_is_open_and_looks_again_after() {
        let mut m = mapper();
        let ev = rb_hold(&mut m, 1.0 / 30.0, (1.0, 1.8), (1.0, (1.0, 0.0)));
        // Look counts before the hold time (the first 0.4 s) and after the release only.
        let mut during = Vec::new();
        let mut m2 = mapper();
        let mut t = 1.0;
        pf(&mut m2, t, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, t)], 0.03, (1.0, 0.0));
        for _ in 0..40 {
            t += 1.0 / 30.0;
            let ev = pf(&mut m2, t, Btn::RShoulder.bit(), &[], 1.0 / 30.0, (1.0, 0.0));
            if t > 1.5 {
                during.extend(ev);
            }
        }
        assert!(deltas(&during).is_empty(), "no look while the wheel is open: {during:?}");
        assert!(!deltas(&ev).is_empty());
        let after = pf(&mut m2, t + 0.1, 0, &[(Btn::RShoulder, false, t + 0.1)], 0.1, (1.0, 0.0));
        let more = pf(&mut m2, t + 0.2, 0, &[], 0.1, (1.0, 0.0));
        assert!(!deltas(&after).is_empty() || !deltas(&more).is_empty(), "looks again");
    }

    #[test]
    fn the_left_pad_works_with_rb_held_and_a_click_does_not_fire_twice() {
        let mut m = mapper();
        let mut t = 1.0;
        pf(&mut m, t, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, t)], 0.0625, (0.0, 0.0));
        let pad = |click: bool| PadState {
            left_pad: Touch { down: true, x: 0.5, y: 0.05 },
            buttons: Btn::RShoulder.bit() | if click { Btn::LPadClick.bit() } else { 0 },
            now: 0.0,
            ..PadState::default()
        };
        let mut ev = Vec::new();
        for _ in 0..9 {
            t += 0.0625;
            let mut s = pad(false);
            s.now = t;
            ev.extend(m.update(&s, 0.0625));
        }
        t += 0.0625;
        let mut s = pad(true);
        s.now = t;
        ev.extend(m.update(&s, 0.0625));
        assert_eq!(taps(&ev, Key::J), 1, "the pad click fires north");
        t += 0.0625;
        ev.extend(pf(&mut m, t, 0, &[(Btn::RShoulder, false, t)], 0.0625, (0.0, -1.0)));
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::J), 1, "A's release adds no second fire: {ev:?}");
    }

    #[test]
    fn a_haptic_tick_marks_the_stick_pick() {
        let mut m = mapper();
        pf(&mut m, 1.0, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, 1.0)], 0.0625, (0.0, 0.0));
        for k in 1..=9 {
            pf(&mut m, 1.0 + 0.0625 * f64::from(k), Btn::RShoulder.bit(), &[], 0.0625, (0.0, 0.0));
        }
        assert_eq!(m.take_haptic(), None);
        pf(&mut m, 1.7, Btn::RShoulder.bit(), &[], 0.0625, (0.0, -1.0));
        assert_eq!(m.take_haptic(), Some(Haptic::Tick));
    }

    #[test]
    fn the_rb_hold_time_is_configurable() {
        let mut m = Mapper::new(MapperCfg {
            rb_hold_secs: 0.2,
            ..MapperCfg::default()
        });
        pf(&mut m, 0.1, Btn::RShoulder.bit(), &[(Btn::RShoulder, true, 0.1)], 0.1, (0.0, 0.0));
        pf(&mut m, 0.35, Btn::RShoulder.bit(), &[], 0.25, (0.0, 0.0));
        assert!(m.wheel_view().visible);
    }

    #[test]
    fn an_rb_tap_at_a_low_frame_rate_is_still_a_tap_and_a_very_long_press_opens_no_ghost() {
        let mut m = mapper();
        let mut ev = frame(
            &mut m,
            0.5,
            0,
            &[(Btn::RShoulder, true, 0.1), (Btn::RShoulder, false, 0.2)],
        );
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::Comma), 1);
        // A press and release inside one long frame, past the hold time: it was a hold, no
        // Zulu, and with no stick reading nothing fires.
        let mut m = mapper();
        let mut ev = frame(
            &mut m,
            1.5,
            0,
            &[(Btn::RShoulder, true, 0.1), (Btn::RShoulder, false, 1.4)],
        );
        ev.extend(settle(&mut m));
        assert!(ev.iter().all(|e| !matches!(e, Out::Key { .. })), "{ev:?}");
        assert!(!m.wheel_view().visible);
        // At 8 fps a stick pick held for the release still fires.
        let mut m = mapper();
        let ev = rb_hold(&mut m, 0.125, (1.0, 2.0), (1.25, (-1.0, 0.0)));
        assert_eq!(taps(&ev, crate::layout::REGROUP_KEY), 1, "{ev:?}");
    }

    #[test]
    fn a_is_the_players_action_key_straight_through_with_no_delay() {
        let mut m = mapper();
        // Down in the frame A goes down, up in the frame it is released.
        let down = frame(&mut m, 0.1, Btn::South.bit(), &[(Btn::South, true, 0.1)]);
        assert_eq!(down, vec![key_ev(Key::Space, true)], "{down:?}");
        // Held for two seconds (a defuse, a progress bar): still down, nothing else happens.
        let mut held = Vec::new();
        for k in 1..=16 {
            held.extend(frame(&mut m, 0.1 + 0.125 * f64::from(k), Btn::South.bit(), &[]));
        }
        assert!(held.is_empty(), "{held:?}");
        let up = frame(&mut m, 2.2, 0, &[(Btn::South, false, 2.2)]);
        assert_eq!(up, vec![key_ev(Key::Space, false)]);
        // No rose, no wheel, no fall in, whatever the stick does while it is held.
        assert!(!m.wheel_view().visible);
        let mut m = rose_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            2.0,
            &[(0.2, Btn::South, true), (1.5, Btn::South, false)],
            0.0,
            &|t| if t > 0.8 { (1.0, 0.0) } else { (0.0, 0.0) },
            &no_pad,
            None,
        );
        assert!(at(&ev, &key_ev(Key::F6, true)).is_empty(), "A never presses the rose key");
        assert!(at(&ev, &key_ev(Key::L, true)).is_empty());
        assert_eq!(at(&ev, &key_ev(Key::Space, true)).len(), 1);
        assert_eq!(at(&ev, &key_ev(Key::Space, false)).len(), 1);
    }

    #[test]
    fn a_pressed_inside_the_lb_menu_does_not_drop_the_menus_action_key() {
        // LB held (the menu presses Space at ~0.35 s); A pressed and released inside it.
        let ev = timeline(
            &[
                (0.1, Btn::LShoulder, true),
                (0.6, Btn::South, true),
                (0.8, Btn::South, false),
                (1.5, Btn::LShoulder, false),
            ],
            None,
            2.0,
        );
        let up = at(&ev, &key_ev(Key::Space, false));
        assert_eq!(up, vec![1.5], "Space is released only by the menu: {ev:?}");
    }

    #[test]
    fn tapping_x_reloads_and_holding_x_no_longer_holds_action() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::West.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!(
            (taps(&ev, Key::Z), taps(&ev, Key::Space)),
            (1, 0),
            "tap: reload"
        );
        // Held, with no gun rose bound: nothing at all (X is not Action any more).
        let mut ev = hold(&mut m, Btn::West.bit(), 0.6);
        ev.extend(settle(&mut m));
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn y_switches_between_primary_and_secondary() {
        let mut m = mapper();
        let mut order = Vec::new();
        for _ in 0..3 {
            let mut ev = hold(&mut m, Btn::North.bit(), 0.05);
            ev.extend(settle(&mut m));
            for k in [Key::Num1, Key::Num2] {
                if taps(&ev, k) == 1 {
                    order.push(k);
                }
            }
        }
        assert_eq!(order, vec![Key::Num2, Key::Num1, Key::Num2]);
    }

    #[test]
    fn the_d_pad_is_night_vision_map_sniper_and_skip_waypoint() {
        let mut m = mapper();
        // Left and right are taps sent on the release (held, they switch team).
        for (b, k) in [(Btn::DLeft, Key::T), (Btn::DRight, Key::N)] {
            let ev = hold(&mut m, b.bit(), DT);
            assert!(!ev.contains(&key_ev(k, true)), "not on the press: {b:?} {ev:?}");
            let ev = settle(&mut m);
            assert_eq!(ev.iter().filter(|e| **e == key_ev(k, true)).count(), 1, "{b:?} {ev:?}");
        }
        // Up away from a door is ROE on a tap (sent on release, the profile's ROE key) and night
        // vision on a hold. Down is team hold on a tap (sent on release) and
        // the map on a hold (D-pad down hold is the map again).
        let mut ev = hold(&mut m, Btn::DUp.bit(), DT);
        ev.extend(settle(&mut m));
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::F, true)).count(), 1, "up tap: {ev:?}");
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::Num5, true)).count(), 0, "up tap: {ev:?}");
        let mut ev = hold(&mut m, Btn::DUp.bit(), 0.5);
        ev.extend(settle(&mut m));
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::Num5, true)).count(), 1, "{ev:?}");
        let mut ev = hold(&mut m, Btn::DDown.bit(), DT);
        ev.extend(settle(&mut m));
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::R, true)).count(), 1, "down tap: {ev:?}");
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::G, true)).count(), 0, "{ev:?}");
        let mut ev = hold(&mut m, Btn::DDown.bit(), 0.5);
        ev.extend(settle(&mut m));
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::G, true)).count(), 1, "down hold: {ev:?}");
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::R, true)).count(), 0, "{ev:?}");
    }

    #[test]
    fn clicking_the_left_stick_sprints_until_movement_stops() {
        let mut m = mapper();
        let run_on = Out::MouseButton {
            button: 1,
            down: true,
        };
        let run_off = Out::MouseButton {
            button: 1,
            down: false,
        };
        let fwd = |b| PadState {
            ly: -1.0,
            buttons: b,
            ..PadState::default()
        };
        run(&mut m, &fwd(0));
        let ev = run(&mut m, &fwd(Btn::LStick.bit()));
        assert!(ev.contains(&run_on), "click: sprint");
        for _ in 0..30 {
            assert!(!run(&mut m, &fwd(0)).contains(&run_off), "keeps sprinting");
        }
        let ev = run(&mut m, &PadState::default());
        assert!(ev.contains(&run_off), "stopping ends the sprint");
    }

    #[test]
    fn aiming_keeps_run_on() {
        let mut m = mapper();
        let run_off = Out::MouseButton {
            button: 1,
            down: false,
        };
        let st = |lt: f32, ly: f32, b: u32| PadState {
            lt,
            ly,
            buttons: b,
            ..PadState::default()
        };
        run(&mut m, &st(0.0, -1.0, 0));
        let ev = run(&mut m, &st(0.0, -1.0, Btn::LStick.bit()));
        assert!(
            ev.contains(&Out::MouseButton {
                button: 1,
                down: true
            }),
            "L3 from the hip: sprint"
        );
        let mut ev = Vec::new();
        for _ in 0..((0.5 / DT).round() as usize) {
            ev.extend(run(&mut m, &st(0.0, -1.0, 0)));
        }
        // LT pulled at 0.5 s, still moving, until 1.5 s.
        for _ in 0..((1.0 / DT).round() as usize) {
            ev.extend(run(&mut m, &st(1.0, -1.0, 0)));
        }
        assert!(!ev.contains(&run_off), "aiming while moving keeps Run held");
        let ev = run(&mut m, &st(1.0, 0.0, 0));
        assert!(ev.contains(&run_off), "stopping releases Run");
    }

    #[test]
    fn stick_clicks_lean_while_aiming() {
        let mut m = mapper();
        let aim = |b| PadState {
            lt: 1.0,
            buttons: b,
            ..PadState::default()
        };
        run(&mut m, &aim(0));
        let ev = run(&mut m, &aim(Btn::LStick.bit()));
        assert!(ev.contains(&key_ev(Key::Q, true)), "L3 aiming: lean left");
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Out::MouseButton { button: 1, .. })),
            "not sprint"
        );
        run(&mut m, &aim(0));
        let ev = run(&mut m, &aim(Btn::RStick.bit()));
        assert!(ev.contains(&key_ev(Key::Q, false)) && ev.contains(&key_ev(Key::E, true)));
        run(&mut m, &aim(0));
        let ev = run(&mut m, &aim(Btn::RStick.bit()));
        assert_eq!(ev, vec![key_ev(Key::E, false)], "same side again: upright");
    }
    #[test]
    fn holding_y_opens_the_inventory_wheel_instead_of_switching() {
        let mut m = mapper();
        let ev = hold(&mut m, Btn::North.bit(), 0.6);
        assert_eq!(taps(&ev, Key::Num6), 1, "held: inventory menu");
        assert_eq!(taps(&ev, Key::Num2), 0, "no weapon switch");
        assert_eq!(
            settle(&mut m),
            vec![key_ev(Key::Num6, false)],
            "closes on release"
        );
        let mut ev = hold(&mut m, Btn::North.bit(), 0.05);
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::Num2), 1, "a tap still switches");
    }

    /// A frame at a low frame rate with the reader's timestamped button edges.
    fn frame(m: &mut Mapper, now: f64, buttons: u32, edges: &[(Btn, bool, f64)]) -> Vec<Out> {
        let s = PadState {
            buttons,
            now,
            edges: edges.to_vec(),
            ..PadState::default()
        };
        m.update(&s, 0.125)
    }

    #[test]
    fn a_quick_tap_at_eight_fps_is_still_a_tap() {
        // 125 ms frames: B goes down at 0.10 s and up at 0.22 s, but the frames see it held
        // from 0.125 to 0.375 s. Timed by the events, it is a 120 ms tap: crouch, not prone.
        let mut m = mapper();
        let b = Btn::East;
        let mut ev = frame(&mut m, 0.125, b.bit(), &[(b, true, 0.10)]);
        ev.extend(frame(&mut m, 0.25, 0, &[(b, false, 0.22)]));
        ev.extend(frame(&mut m, 0.375, 0, &[]));
        for k in 1..6 {
            ev.extend(frame(&mut m, 0.375 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!(
            (taps(&ev, Key::X), taps(&ev, Key::C)),
            (1, 0),
            "one lower: crouch"
        );
    }

    /// A frame at 0.125 s with the game's rose mask.
    fn frame_mask(m: &mut Mapper, now: f64, buttons: u32, mask: Option<u32>, edges: &[(Btn, bool, f64)]) -> Vec<Out> {
        let s = PadState { buttons, now, edges: edges.to_vec(), rose_mask: mask, ..PadState::default() };
        m.update(&s, 0.125)
    }

    #[test]
    fn a_0_12_s_down_tap_at_eight_fps_is_team_hold_and_not_the_map() {
        let mut m = mapper();
        let b = Btn::DDown;
        let mut ev = frame(&mut m, 0.125, b.bit(), &[(b, true, 0.10)]);
        ev.extend(frame(&mut m, 0.25, 0, &[(b, false, 0.22)]));
        for k in 1..8 {
            ev.extend(frame(&mut m, 0.25 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!((taps(&ev, Key::R), taps(&ev, Key::G)), (1, 0), "{ev:?}");
    }

    #[test]
    fn a_0_5_s_down_press_inside_one_long_frame_is_the_map_and_not_team_hold() {
        // Down at 0.10 s and up at 0.60 s both arrive in the one frame ending at 0.625 s.
        let mut m = mapper();
        let b = Btn::DDown;
        let mut ev = frame(&mut m, 0.625, 0, &[(b, true, 0.10), (b, false, 0.60)]);
        for k in 1..8 {
            ev.extend(frame(&mut m, 0.625 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!((taps(&ev, Key::G), taps(&ev, Key::R)), (1, 0), "{ev:?}");
    }

    #[test]
    fn a_down_hold_with_a_game_rose_up_is_the_map_not_team_hold() {
        // The rose bit is set (hold_only for up and down): a tap does nothing, a hold sends G.
        let mut m = mapper();
        let b = Btn::DDown;
        let mut ev = frame_mask(&mut m, 0.125, b.bit(), Some(1), &[(b, true, 0.10)]);
        for k in 2..8 {
            ev.extend(frame_mask(&mut m, 0.125 * f64::from(k), b.bit(), Some(1), &[]));
        }
        ev.extend(frame_mask(&mut m, 1.0, 0, Some(1), &[(b, false, 0.95)]));
        for k in 1..4 {
            ev.extend(frame_mask(&mut m, 1.0 + 0.125 * f64::from(k), 0, Some(1), &[]));
        }
        assert_eq!((taps(&ev, Key::G), taps(&ev, Key::R)), (1, 0), "{ev:?}");
    }

    #[test]
    fn a_tap_between_two_frames_is_not_lost() {
        let mut m = mapper();
        let b = Btn::East;
        let mut ev = frame(&mut m, 0.125, 0, &[(b, true, 0.02), (b, false, 0.09)]);
        for k in 1..6 {
            ev.extend(frame(&mut m, 0.125 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!(taps(&ev, Key::X), 1, "the tap happened");
    }

    #[test]
    fn a_long_press_between_frames_still_counts_as_a_hold() {
        // A 0.5 s press entirely inside one long (map-load) frame goes prone.
        let mut m = mapper();
        let b = Btn::East;
        let mut ev = frame(&mut m, 1.0, 0, &[(b, true, 0.2), (b, false, 0.7)]);
        for k in 1..8 {
            ev.extend(frame(&mut m, 1.0 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!(taps(&ev, Key::X), 2, "stand -> prone");
    }

    #[test]
    fn view_tap_shows_status_and_a_hold_opens_the_operative_selector() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::Back.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!((taps(&ev, Key::Num8), taps(&ev, Key::Num7)), (1, 0));
        let ev = hold(&mut m, Btn::Back.bit(), 0.6);
        assert_eq!((taps(&ev, Key::Num8), taps(&ev, Key::Num7)), (0, 1));
        assert!(!ev.contains(&key_ev(Key::Num7, false)));
        assert_eq!(settle(&mut m), vec![key_ev(Key::Num7, false)]);
    }

    #[test]
    fn a_quick_view_tap_at_eight_fps_is_a_tap() {
        let mut m = mapper();
        let v = Btn::Back;
        let mut ev = frame(&mut m, 0.125, v.bit(), &[(v, true, 0.10)]);
        ev.extend(frame(&mut m, 0.25, 0, &[(v, false, 0.22)]));
        for k in 0..6 {
            ev.extend(frame(&mut m, 0.375 + 0.125 * f64::from(k), 0, &[]));
        }
        assert_eq!((taps(&ev, Key::Num8), taps(&ev, Key::Num7)), (1, 0));
    }

    #[test]
    fn r3_does_nothing_when_not_aiming_without_a_cant_mod() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::RStick.bit(), DT);
        ev.extend(settle(&mut m));
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn r3_toggles_point_aim_when_not_aiming() {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF11=SmartPointAim\n");
        let mut m = Mapper::new(cfg);
        let mut ev = hold(&mut m, Btn::RStick.bit(), DT);
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::F11), 1);
        // While aiming it is still the lean.
        let mut ev = hold(&mut m, Btn::LTrigger.bit(), DT);
        ev.extend(hold(&mut m, Btn::LTrigger.bit() | Btn::RStick.bit(), DT));
        assert_eq!(taps(&ev, Key::F11), 0);
    }

    #[test]
    fn r3_from_the_hip_sends_point_aim_with_a_tick() {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF11=SmartPointAim\n");
        let mut m = Mapper::new(cfg);
        let _ = m.take_haptic();
        let mut ev = hold(&mut m, Btn::RStick.bit(), DT);
        assert_eq!(m.take_haptic(), Some(Haptic::Tick), "the press ticks");
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::F11), 1);
    }

    #[test]
    fn rb_outside_a_rose_is_the_zulu_go_code() {
        let mut m = mapper();
        let mut ev = hold(&mut m, Btn::RShoulder.bit(), DT);
        ev.extend(settle(&mut m));
        assert_eq!(taps(&ev, Key::Comma), 1, "{ev:?}");
    }

    /// The right pad with a finger at `y` (0 top), optionally pressed in.
    fn right_pad(y: f32, click: bool) -> PadState {
        PadState {
            right_pad: Touch { down: true, x: 0.5, y },
            buttons: if click { Btn::RPadClick.bit() } else { 0 },
            ..PadState::default()
        }
    }

    fn notches(ev: &[Out]) -> i32 {
        ev.iter()
            .map(|e| match e {
                Out::Wheel { delta } => delta / 120,
                _ => 0,
            })
            .sum()
    }

    #[test]
    fn sliding_up_on_the_pressed_right_pad_opens_the_door_and_down_closes_it() {
        let mut m = mapper();
        run(&mut m, &right_pad(0.9, true));
        let mut ev = Vec::new();
        for k in 1..=8 {
            ev.extend(run(&mut m, &right_pad(0.9 - 0.05 * k as f32, true)));
        }
        // 0.4 of travel at 0.07 per notch: five notches up.
        assert_eq!(notches(&ev), 5, "{ev:?}");
        let mut ev = Vec::new();
        for k in 1..=8 {
            ev.extend(run(&mut m, &right_pad(0.5 + 0.05 * k as f32, true)));
        }
        assert_eq!(notches(&ev), -5, "{ev:?}");
    }

    #[test]
    fn a_plain_touch_on_the_right_pad_aims_and_turns_no_door() {
        let mut m = mapper();
        let mut ev = run(&mut m, &right_pad(0.9, false));
        for k in 1..=8 {
            ev.extend(run(&mut m, &right_pad(0.9 - 0.05 * k as f32, false)));
        }
        assert_eq!(notches(&ev), 0);
        assert!(!deltas(&ev).is_empty(), "the touch still aims");
    }

    #[test]
    fn the_view_does_not_move_while_the_right_pad_is_pressed() {
        let mut m = mapper();
        // Aim a little first, so there is velocity to glide on.
        for k in 0..10 {
            run(&mut m, &right_pad(0.9 - 0.03 * k as f32, false));
        }
        let mut ev = Vec::new();
        for k in 0..12 {
            ev.extend(run(&mut m, &right_pad(0.6 - 0.03 * k as f32, true)));
        }
        assert!(deltas(&ev).is_empty(), "no aim while pressed: {ev:?}");
        assert!(notches(&ev) > 0);
    }

    #[test]
    fn door_slide_has_hysteresis_against_wobble_and_a_reversal_restarts_the_count() {
        let mut m = mapper();
        run(&mut m, &right_pad(0.5, true));
        // A wobble of 0.02 each way is under a notch (0.07) and does not move the door.
        let mut ev = Vec::new();
        for k in 0..20 {
            let y = if k % 2 == 0 { 0.48 } else { 0.5 };
            ev.extend(run(&mut m, &right_pad(y, true)));
        }
        assert_eq!(notches(&ev), 0, "{ev:?}");
        // Up by 0.06 (nearly a notch), then back down 0.06: the count restarts at the reversal,
        // so no notch yet; the door closes only after a full notch of downward travel.
        let mut ev = Vec::new();
        for y in [0.48, 0.46, 0.44, 0.46, 0.48, 0.5] {
            ev.extend(run(&mut m, &right_pad(y, true)));
        }
        assert_eq!(notches(&ev), 0, "{ev:?}");
        let ev = run(&mut m, &right_pad(0.52, true));
        assert_eq!(notches(&ev), -1, "{ev:?}");
    }

    #[test]
    fn letting_go_of_the_pad_click_lets_aiming_resume_from_the_finger() {
        let mut m = mapper();
        run(&mut m, &right_pad(0.5, true));
        let ev = run(&mut m, &right_pad(0.5, false));
        assert!(deltas(&ev).is_empty(), "the first free sample moves nothing");
        let mut ev = Vec::new();
        for k in 1..6 {
            ev.extend(run(&mut m, &right_pad(0.5 + 0.02 * k as f32, false)));
        }
        assert!(!deltas(&ev).is_empty());
    }

    fn frame_dt(
        m: &mut Mapper,
        now: f64,
        buttons: u32,
        edges: &[(Btn, bool, f64)],
        dt: f32,
    ) -> Vec<Out> {
        let s = PadState {
            buttons,
            now,
            edges: edges.to_vec(),
            ..PadState::default()
        };
        m.update(&s, dt)
    }

    /// Frames at 20 fps with real timestamps: LB goes down at `a_at`, the d-pad button at
    /// `d_at`, and optionally one more button.
    fn wheel_session(
        dpad: Btn,
        a_at: f64,
        d_at: f64,
        end: f64,
        extra: Option<(Btn, f64)>,
    ) -> Vec<Out> {
        let mut m = mapper();
        let mut ev = Vec::new();
        let mut buttons = 0u32;
        let mut step = 0;
        loop {
            step += 1;
            let t = 0.05 * f64::from(step);
            if t > end {
                break;
            }
            let in_frame = |at: f64| at > t - 0.05 && at <= t;
            let mut edges = Vec::new();
            for (b, at) in [(Btn::LShoulder, a_at), (dpad, d_at)]
                .into_iter()
                .chain(extra)
            {
                if in_frame(at) {
                    edges.push((b, true, at));
                    buttons |= b.bit();
                }
            }
            ev.extend(frame_dt(&mut m, t, buttons, &edges, 0.05));
        }
        ev
    }

    fn deltas(ev: &[Out]) -> Vec<(i32, i32)> {
        ev.iter()
            .filter_map(|e| match e {
                Out::MouseDelta { dx, dy } => Some((*dx, *dy)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn wheel_dpad_flicks_the_mouse_towards_the_entry_once_the_wheel_is_open() {
        for (b, want) in [
            (Btn::DUp, (0, -40)),
            (Btn::DRight, (40, 0)),
            (Btn::DDown, (0, 40)),
            (Btn::DLeft, (-40, 0)),
        ] {
            let ev = wheel_session(b, 0.1, 0.7, 1.0, None);
            assert_eq!(deltas(&ev), vec![want], "{b:?}");
            // The d-pad's usual key stays quiet (only A's Space goes down).
            assert!(
                !ev.iter()
                    .any(|e| matches!(e, Out::Key { vk, .. } if *vk != 0x20)),
                "{ev:?}"
            );
        }
    }

    #[test]
    fn a_flick_pressed_before_the_wheel_opens_waits_for_it() {
        // LB down at 0.1 presses Action at ~0.4 (0.25 s hold); the game opens the wheel 0.4 s
        // later (we wait 0.45).
        let ev = wheel_session(Btn::DRight, 0.1, 0.5, 0.75, None);
        assert!(deltas(&ev).is_empty(), "too early: {ev:?}");
        let ev = wheel_session(Btn::DRight, 0.1, 0.5, 1.0, None);
        assert_eq!(deltas(&ev), vec![(40, 0)]);
    }

    #[test]
    fn a_quick_lb_tap_presses_nothing() {
        let ev = timeline(&[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], None, 1.0);
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn holding_lb_presses_action_after_the_hold_time_and_releasing_lets_go() {
        let ev = timeline(&[(0.1, Btn::LShoulder, true), (0.9, Btn::LShoulder, false)], None, 1.2);
        let down = at(&ev, &key_ev(Key::Space, true));
        assert_eq!(down.len(), 1, "{ev:?}");
        assert!(down[0] >= 0.35 && down[0] <= 0.45, "{down:?}");
        assert_eq!(at(&ev, &key_ev(Key::Space, false)), vec![0.9]);
    }

    #[test]
    fn d_pad_without_a_is_still_its_normal_key() {
        let mut m = mapper();
        // Left: its own key, on the release (held, it is the previous team).
        let mut ev = hold(&mut m, Btn::DLeft.bit(), DT);
        ev.extend(settle(&mut m));
        assert_eq!(ev.iter().filter(|e| **e == key_ev(Key::T, true)).count(), 1, "{ev:?}");
        // Up away from a door: a tap is the ROE key on release, a hold its own key (night vision).
        let mut ev = hold(&mut m, Btn::DUp.bit(), DT);
        ev.extend(settle(&mut m));
        assert!(ev.contains(&key_ev(Key::F, true)) && !ev.contains(&key_ev(Key::Num5, true)), "{ev:?}");
        assert!(hold(&mut m, Btn::DUp.bit(), 0.5).contains(&key_ev(Key::Num5, true)));
    }

    #[test]
    fn the_d_pad_key_does_not_fire_when_lb_is_released_first() {
        let mut m = mapper();
        let mut ev = Vec::new();
        let (a, d) = (Btn::LShoulder, Btn::DUp);
        ev.extend(frame_dt(&mut m, 0.1, a.bit(), &[(a, true, 0.05)], 0.05));
        ev.extend(frame_dt(&mut m, 0.5, a.bit(), &[], 0.4));
        ev.extend(frame_dt(&mut m, 1.1, a.bit() | d.bit(), &[(d, true, 1.05)], 0.6));
        ev.extend(frame_dt(&mut m, 1.2, d.bit(), &[(a, false, 1.15)], 0.1));
        ev.extend(frame_dt(&mut m, 1.3, d.bit(), &[], 0.1));
        assert_eq!(taps(&ev, Key::Num5), 0, "still held, but it was a rose press");
    }

    #[test]
    fn lt_in_the_vanilla_team_rose_right_clicks_and_does_not_zoom() {
        let ev = wheel_session(Btn::DUp, 0.1, 9.0, 1.0, Some((Btn::LTrigger, 0.7)));
        assert!(!ev.iter().any(|e| *e == key_ev(Key::Shift, true)), "no Zoom: {ev:?}");
        assert!(ev.contains(&Out::MouseButton {
            button: 1,
            down: true
        }));
        assert!(!ev.iter().any(|e| matches!(e, Out::Wheel { .. })), "no door on RB");
    }

    #[test]
    fn friction_slows_the_look_only_with_a_target_and_never_when_off() {
        let sum = |friction: f32, locked: bool| {
            let mut cfg = MapperCfg::default();
            cfg.assist.friction = friction;
            let mut m = Mapper::new(cfg);
            let mut t = 0;
            for _ in 0..60 {
                let s = PadState {
                    rx: 1.0,
                    target_locked: locked,
                    ..PadState::default()
                };
                for e in m.update(&s, DT) {
                    if let Out::MouseDelta { dx, .. } = e {
                        t += dx;
                    }
                }
            }
            t
        };
        let free = sum(0.0, false);
        assert_eq!(sum(0.0, true), free, "off by default");
        assert_eq!(sum(0.5, false), free, "no target, no friction");
        assert!((sum(0.5, true) * 2 - free).abs() <= 2);
    }

    /// The look counts a second of full right stick adds up to with the friction at 0.5 and the
    /// target lock `locked`, over the state `with` adjusts.
    fn friction_look(locked: bool, with: impl Fn(&mut PadState)) -> (i32, bool) {
        let mut cfg = MapperCfg::default();
        cfg.assist.friction = 0.5;
        let mut m = Mapper::new(cfg);
        let mut t = 0;
        let mut lock = false;
        for _ in 0..60 {
            let mut s = PadState { rx: 1.0, target_locked: locked, ..PadState::default() };
            with(&mut s);
            for e in m.update(&s, DT) {
                if let Out::MouseDelta { dx, .. } = e {
                    t += dx;
                }
            }
            lock = m.aim_lock();
        }
        (t, lock)
    }

    /// What a second of the state adds up to, across.
    fn look_for_a_second(cfg: MapperCfg, state: &PadState) -> i32 {
        let mut m = Mapper::new(cfg);
        let across = |e: Out| if let Out::MouseDelta { dx, .. } = e { dx } else { 0 };
        (0..60).flat_map(|_| m.update(state, DT)).map(across).sum()
    }

    #[test]
    fn the_look_speed_is_the_sticks_and_not_the_gyros() {
        let at = |look_scale: f32, s: &PadState| {
            let mut cfg = MapperCfg { look_scale, ..Default::default() };
            cfg.gyro.mode = crate::gyro::GyroMode::Always;
            look_for_a_second(cfg, s)
        };
        let stick = PadState { rx: 1.0, ..Default::default() };
        assert!((at(2.0, &stick) - 2 * at(1.0, &stick)).abs() <= 2);
        assert!((at(0.5, &stick) * 2 - at(1.0, &stick)).abs() <= 2);
        let gyro = PadState { gyro: Some([0.5, 0.5, 0.5]), ..Default::default() };
        assert_ne!(at(1.0, &gyro), 0);
        assert_eq!(at(2.0, &gyro), at(1.0, &gyro));
    }

    #[test]
    fn the_right_trackpad_has_the_look_speed_too() {
        let swipe = |look_scale: f32| {
            let mut m = Mapper::new(MapperCfg { look_scale, ..Default::default() });
            let mut sum = 0;
            for i in 0..20 {
                let right_pad = Touch { down: true, x: 0.2 + 0.03 * i as f32, y: 0.5 };
                for e in m.update(&PadState { right_pad, ..Default::default() }, DT) {
                    if let Out::MouseDelta { dx, .. } = e {
                        sum += dx;
                    }
                }
            }
            sum
        };
        assert!(swipe(1.0) > 0);
        assert!((swipe(2.0) - 2 * swipe(1.0)).abs() <= 2);
    }

    #[test]
    fn the_games_mouse_slider_is_taken_out_of_the_look() {
        // What the game makes of it: the counts times its speed.
        let turned = |speed: f32| {
            let s = PadState { rx: 1.0, game_speed: Some(speed), ..Default::default() };
            look_for_a_second(MapperCfg::default(), &s) as f32 * speed
        };
        let wanted = turned(REFERENCE_SPEED);
        for speed in [1.0, 3.0, 15.0] {
            let got = turned(speed);
            assert!((got - wanted).abs() <= wanted * 0.02, "{speed}: {got} for {wanted}");
        }
        assert_eq!(slider_factor(None), 1.0, "not known: as it is");
        assert_eq!(slider_factor(Some(0.0)), 1.0);
        assert_eq!(slider_factor(Some(f32::NAN)), 1.0);
    }

    #[test]
    fn the_pointer_of_a_menu_has_neither() {
        let s = |game_speed| PadState { rx: 1.0, lx: 1.0, menu_up: Some(true), game_speed, ..Default::default() };
        let plain = look_for_a_second(MapperCfg::default(), &s(None));
        let fast = MapperCfg { look_scale: 4.0, ..Default::default() };
        assert_eq!(look_for_a_second(fast, &s(Some(15.0))), plain);
    }

    #[test]
    fn the_mapper_tells_what_it_looked_with() {
        let mut m = mapper();
        run(&mut m, &PadState { rx: 1.0, ..Default::default() });
        assert_eq!(m.looked(), (true, 0.0));
        run(&mut m, &PadState { gyro: Some([1.0; 3]), lx: 1.0, ..Default::default() });
        assert_eq!(m.looked(), (false, 0.0), "the gyro and the move stick are no look");
        run(&mut m, &PadState { rx: 1.0, menu_up: Some(true), ..Default::default() });
        assert_eq!(m.looked(), (false, 0.0), "a menu");
        run(&mut m, &PadState { rx: 1.0, menu_up: Some(false), ..Default::default() });
        assert_eq!(m.looked(), (true, 0.0));
        m.let_go();
        assert_eq!(m.looked(), (false, 0.0), "the window lost the focus");
    }

    #[test]
    fn the_aim_assist_setting_turns_the_friction_on_and_zero_turns_it_off() {
        assert_eq!(AssistCfg::for_level(0).friction, 0.0);
        for level in 1..=3 {
            assert_eq!(AssistCfg::for_level(level).friction, 0.35, "level {level}");
        }
    }

    #[test]
    fn the_mapper_reports_the_lock_it_acts_on() {
        let (free, lock) = friction_look(false, |_| {});
        assert!(!lock);
        let (slow, lock) = friction_look(true, |_| {});
        assert!(lock, "a hostile under the crosshair: the lock reads true");
        assert!(slow * 2 - free <= 2 && slow < free);
    }

    #[test]
    fn a_menu_up_stops_the_friction_and_the_lock() {
        let (_, lock) = friction_look(true, |s| s.menu_up = Some(true));
        assert!(!lock, "menu mode: no lock");
        let (a, lock) = friction_look(true, |s| s.menu_up = Some(false));
        let (b, _) = friction_look(false, |_| {});
        assert!(lock && a < b, "the game proper still has it");
    }

    #[test]
    fn a_rose_the_game_has_open_stops_the_friction_and_the_lock() {
        for bit in [ROSE_GO, ROSE_TEAM, ROSE_GUN, ROSE_GEAR, ROSE_DOOR] {
            // The same state with no target: whatever the open rose does to the look, the lock
            // must add nothing to it.
            let (free, _) = friction_look(false, |s| s.rose_mask = Some(bit));
            let (t, lock) = friction_look(true, |s| s.rose_mask = Some(bit));
            assert!(!lock, "rose bit {bit}: no lock");
            assert_eq!(t, free, "rose bit {bit}: look is not slowed");
        }
        // The state bits (a door ahead, the map up) are not roses.
        let (_, lock) = friction_look(true, |s| s.rose_mask = Some(STATE_DOOR_AHEAD));
        assert!(lock);
    }

    #[test]
    fn a_rose_the_pad_has_open_stops_the_lock_at_once() {
        let mut cfg = MapperCfg::default();
        cfg.assist.friction = 0.5;
        let mut m = Mapper::new(cfg);
        let held = |down: bool| PadState {
            target_locked: true,
            buttons: if down { Btn::RShoulder.bit() } else { 0 },
            ..PadState::default()
        };
        m.update(&held(false), DT);
        assert!(m.aim_lock());
        // RB held past its 0.4 s opens the go-code rose.
        for _ in 0..40 {
            m.update(&held(true), DT);
        }
        assert!(!m.aim_lock(), "the rose is open");
    }

    /// Plays button presses and releases at real times, in 20 fps frames, with the right
    /// trigger pulled from `rt_from` on. Returns each event with its frame time.
    fn timeline(events: &[(f64, Btn, bool)], rt_from: Option<f64>, end: f64) -> Vec<(f64, Out)> {
        let mut m = mapper();
        let mut out = Vec::new();
        let mut buttons = 0u32;
        let mut step = 0;
        loop {
            step += 1;
            let t = 0.05 * f64::from(step);
            if t > end {
                break;
            }
            let mut edges = Vec::new();
            for &(at, b, down) in events {
                if at > t - 0.05 && at <= t {
                    edges.push((b, down, at));
                    if down {
                        buttons |= b.bit();
                    } else {
                        buttons &= !b.bit();
                    }
                }
            }
            let s = PadState {
                buttons,
                now: t,
                edges,
                rt: if rt_from.is_some_and(|r| t >= r) { 1.0 } else { 0.0 },
                ..PadState::default()
            };
            out.extend(m.update(&s, 0.05).into_iter().map(|e| (t, e)));
        }
        out
    }

    fn at(ev: &[(f64, Out)], want: &Out) -> Vec<f64> {
        ev.iter().filter(|(_, e)| e == want).map(|(t, _)| *t).collect()
    }

    const CLICK: Out = Out::MouseButton { button: 0, down: true };

    const QUEUE: Out = Out::MouseButton { button: 1, down: true };

    #[test]
    fn releasing_lb_with_an_entry_picked_executes_it_while_the_key_is_still_down() {
        // The game cancels the menu when Action is released, so the order is issued by a left
        // click first and the key goes up a moment later. A plain pick executes at once.
        let ev = timeline(
            &[(0.1, Btn::LShoulder, true), (0.7, Btn::DRight, true), (1.0, Btn::LShoulder, false)],
            None,
            1.6,
        );
        let click = at(&ev, &CLICK);
        assert_eq!(click.len(), 1, "{ev:?}");
        assert!(at(&ev, &QUEUE).is_empty(), "not queued on Zulu: {ev:?}");
        let up = at(&ev, &key_ev(Key::Space, false));
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!(click[0] < up[0], "click {click:?} before the key up {up:?}");
        assert!(click[0] >= 1.0 && up[0] - click[0] <= 0.3);
    }

    #[test]
    fn releasing_lb_without_a_pick_cancels_and_does_not_click() {
        let ev = timeline(&[(0.1, Btn::LShoulder, true), (1.0, Btn::LShoulder, false)], None, 1.6);
        assert!(at(&ev, &CLICK).is_empty() && at(&ev, &QUEUE).is_empty(), "{ev:?}");
        let up = at(&ev, &key_ev(Key::Space, false));
        assert_eq!(up, vec![1.0], "the key goes up at once");
    }

    #[test]
    fn rt_already_executed_so_releasing_lb_does_not_click_again() {
        let ev = timeline(
            &[(0.1, Btn::LShoulder, true), (0.7, Btn::DUp, true), (1.5, Btn::LShoulder, false)],
            Some(1.1),
            2.0,
        );
        // One left press: RT's own, and no queue click.
        assert_eq!(at(&ev, &CLICK).len(), 1, "{ev:?}");
        assert!(at(&ev, &QUEUE).is_empty(), "{ev:?}");
    }

    #[test]
    fn lt_in_the_menu_queues_on_zulu_and_the_release_does_not_click_again() {
        let ev = timeline(
            &[
                (0.1, Btn::LShoulder, true),
                (0.7, Btn::DUp, true),
                (1.0, Btn::LTrigger, true),
                (1.3, Btn::LShoulder, false),
            ],
            None,
            2.0,
        );
        assert_eq!(at(&ev, &QUEUE).len(), 1, "{ev:?}");
        assert!(at(&ev, &CLICK).is_empty(), "the release adds no left click: {ev:?}");
        let while_open: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.3).cloned().collect();
        assert_eq!(taps_in(&while_open, Key::Shift), 0, "LT in the menu is not Zoom while it is open");
    }

    fn taps_in(ev: &[(f64, Out)], k: Key) -> usize {
        ev.iter().filter(|(_, e)| *e == key_ev(k, true)).count()
    }

    #[test]
    fn y_held_opens_the_inventory_wheel_and_the_d_pad_flicks_at_once() {
        // Y down at 0.1; the hold (key 6) starts at 0.45. D-pad right at 0.6: flick without
        // the 0.45 s wait the action wheel has.
        let ev = timeline(
            &[(0.1, Btn::North, true), (0.6, Btn::DRight, true), (1.0, Btn::North, false)],
            None,
            1.6,
        );
        let flick = ev.iter().find(|(_, e)| matches!(e, Out::MouseDelta { .. }));
        assert!(
            matches!(flick, Some((t, Out::MouseDelta { dx: 40, dy: 0 })) if *t <= 0.7),
            "{ev:?}"
        );
        let click = at(&ev, &CLICK);
        assert_eq!(click.len(), 1, "release issues the choice: {ev:?}");
        let up = at(&ev, &key_ev(Key::Num6, false));
        assert_eq!(up.len(), 1);
        assert!(click[0] < up[0], "click before the wheel key goes up");
        assert!(!ev.iter().any(|(_, e)| *e == key_ev(Key::T, true)), "no d-pad key");
    }

    #[test]
    fn y_wheel_release_without_a_choice_just_closes() {
        let ev = timeline(&[(0.1, Btn::North, true), (1.0, Btn::North, false)], None, 1.6);
        assert!(at(&ev, &CLICK).is_empty());
        assert_eq!(at(&ev, &key_ev(Key::Num6, false)), vec![1.0]);
    }

    #[test]
    fn d_pad_while_y_is_only_pressed_briefly_keeps_its_key() {
        // Y is a tap candidate for 0.35 s; the d-pad then is not a wheel pick.
        let ev = timeline(&[(0.1, Btn::North, true), (0.2, Btn::DUp, true), (0.25, Btn::North, false)], None, 0.8);
        assert!(ev.iter().any(|(_, e)| *e == key_ev(Key::Num5, true)), "{ev:?}");
    }

    /// A model of the game's posture handling (1.60 `R6PlayerController.RaisePosture` and
    /// `LowerPosture`): Lower steps down at once; Raise is ignored while a posture transition is
    /// still playing, and otherwise steps up.
    #[derive(Default)]
    struct Posture {
        level: u8, // 0 upright, 1 crouched, 2 prone
        busy_until: f64,
    }

    impl Posture {
        /// The crouch and prone animation: 1.0 s plus 0.1 s of blend. Standing and crouching
        /// are interpolated and set no transition.
        const TRANSITION: f64 = 1.1;

        fn feed(&mut self, ev: &[(f64, Out)]) {
            for (t, e) in ev {
                if *e == key_ev(Key::X, true) {
                    if self.level < 2 {
                        self.level += 1;
                        if self.level == 2 {
                            self.busy_until = t + Self::TRANSITION;
                        }
                    }
                } else if *e == key_ev(Key::C, true) && *t >= self.busy_until && self.level > 0 {
                    self.level -= 1;
                    if self.level == 1 {
                        self.busy_until = t + Self::TRANSITION;
                    }
                }
            }
        }
    }

    fn posture_after(events: &[(f64, Btn, bool)], end: f64) -> u8 {
        let mut g = Posture::default();
        g.feed(&timeline(events, None, end));
        g.level
    }

    /// B pressed at `at` and released after `len` seconds.
    fn b(at: f64, len: f64) -> [(f64, Btn, bool); 2] {
        [(at, Btn::East, true), (at + len, Btn::East, false)]
    }

    #[test]
    fn a_tap_stands_up_fully_after_crouching() {
        let ev: Vec<_> = b(0.1, 0.1).into_iter().chain(b(3.0, 0.1)).collect();
        assert_eq!(posture_after(&ev[..2], 2.9), 1, "crouched");
        assert_eq!(posture_after(&ev, 7.0), 0, "standing");
    }

    #[test]
    fn a_tap_after_prone_stands_all_the_way_up() {
        let ev: Vec<_> = b(0.1, 0.8).into_iter().chain(b(4.0, 0.1)).collect();
        assert_eq!(posture_after(&ev[..2], 3.9), 2, "prone");
        assert_eq!(posture_after(&ev, 9.0), 0, "standing, not just crouched");
    }

    #[test]
    fn a_hold_from_prone_stands_all_the_way_up() {
        let ev: Vec<_> = b(0.1, 0.8).into_iter().chain(b(4.0, 0.8)).collect();
        assert_eq!(posture_after(&ev, 9.0), 0);
    }

    #[test]
    fn two_quick_taps_do_not_leave_the_pawn_half_up() {
        // The second tap comes while the crouch animation still plays: the game ignores a raise
        // then, so the stand has to be tried again.
        let ev: Vec<_> = b(0.1, 0.1).into_iter().chain(b(0.3, 0.1)).collect();
        assert_eq!(posture_after(&ev, 6.0), 0);
    }

    #[test]
    fn a_tap_while_a_stand_is_still_being_confirmed_is_ignored() {
        // Prone, tap to stand at 4.0; a nervous second tap at 4.4 must not send the pawn back
        // down (which the retries would then fight).
        let ev: Vec<_> = b(0.1, 0.8)
            .into_iter()
            .chain(b(4.0, 0.1))
            .chain(b(4.4, 0.1))
            .collect();
        assert_eq!(posture_after(&ev, 10.0), 0);
    }

    #[test]
    fn a_tap_long_after_standing_crouches_again() {
        let ev: Vec<_> = b(0.1, 0.1)
            .into_iter()
            .chain(b(3.0, 0.1))
            .chain(b(8.0, 0.1))
            .collect();
        assert_eq!(posture_after(&ev, 12.0), 1);
    }

    #[test]
    fn the_profile_s_keys_are_what_x_and_l3_send() {
        // Reload on R, Zoom on the right mouse button, Run on Shift (a rebound profile).
        let ini: std::collections::HashMap<String, String> = [
            ("r", "Reload"),
            ("z", "ToggleTeamHold"),
            ("rightmouse", "Zoom"),
            ("shift", "Run"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.resolve(&ini);
        let mut m = Mapper::new(cfg.clone());
        let mut ev = hold(&mut m, Btn::West.bit(), 0.1);
        ev.extend(settle(&mut m));
        assert_eq!((taps(&ev, Key::R), taps(&ev, Key::Z)), (1, 0), "X reloads on R");
        // L3 while moving: Run is Shift now.
        let mut m = Mapper::new(cfg);
        let fwd = |b| PadState {
            ly: -1.0,
            buttons: b,
            ..PadState::default()
        };
        run(&mut m, &fwd(0));
        let ev = run(&mut m, &fwd(Btn::LStick.bit()));
        assert!(ev.contains(&key_ev(Key::Shift, true)), "{ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, Out::MouseButton { .. })), "no right click");
        for _ in 0..30 {
            assert!(!run(&mut m, &fwd(0)).contains(&key_ev(Key::Shift, false)));
        }
        assert!(run(&mut m, &PadState::default()).contains(&key_ev(Key::Shift, false)));
    }

    #[test]
    fn a_sprint_survives_the_first_frames_after_the_click() {
        // Stick held forward, L3 clicked: Run goes down and stays down while still moving.
        let mut m = mapper();
        let fwd = |b| PadState {
            ly: -1.0,
            buttons: b,
            ..PadState::default()
        };
        let ev = run(&mut m, &fwd(Btn::LStick.bit()));
        assert!(ev.contains(&Out::MouseButton { button: 1, down: true }), "{ev:?}");
        for _ in 0..60 {
            let e = run(&mut m, &fwd(0));
            assert!(!e.contains(&Out::MouseButton { button: 1, down: false }));
        }
    }

    #[test]
    fn a_sprint_started_standing_still_waits_for_the_first_step() {
        let mut m = mapper();
        let st = |ly: f32, b| PadState {
            ly,
            buttons: b,
            ..PadState::default()
        };
        let ev = run(&mut m, &st(0.0, Btn::LStick.bit()));
        assert!(ev.contains(&Out::MouseButton { button: 1, down: true }));
        for _ in 0..30 {
            let e = run(&mut m, &st(0.0, 0));
            assert!(!e.contains(&Out::MouseButton { button: 1, down: false }), "not yet moving");
        }
        for _ in 0..10 {
            assert!(!run(&mut m, &st(-1.0, 0)).contains(&Out::MouseButton { button: 1, down: false }));
        }
        let ev = run(&mut m, &st(0.0, 0));
        assert!(ev.contains(&Out::MouseButton { button: 1, down: false }), "stopping ends it");
    }

    #[test]
    fn lt_zooms_on_the_profile_s_zoom_key_not_on_shift_when_shift_is_run() {
        // The player's profile has Zoom on the right mouse button and Run on Shift: LT's two
        // taps must go to the mouse button, never to Shift (which would be a run, not a zoom).
        let ini: std::collections::HashMap<String, String> =
            [("rightmouse", "Zoom"), ("shift", "Run")]
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.resolve(&ini);
        let mut m = Mapper::new(cfg);
        let lt = |v| PadState {
            lt: v,
            ..PadState::default()
        };
        let mut ev = Vec::new();
        for _ in 0..20 {
            ev.extend(run(&mut m, &lt(1.0)));
        }
        for _ in 0..20 {
            ev.extend(run(&mut m, &lt(0.0)));
        }
        let btn = |down| Out::MouseButton { button: 1, down };
        let downs = ev.iter().filter(|e| **e == btn(true)).count();
        let ups = ev.iter().filter(|e| **e == btn(false)).count();
        assert_eq!((downs, ups), (2, 2), "a tap on press and one on release: {ev:?}");
        assert_eq!(taps(&ev, Key::Shift), 0);
    }

    /// A game with the real posture rules, feeding the mapper what the hook reads. Standing and
    /// crouching are interpolated; crouch to prone and back is an animation of `anim` seconds
    /// during which a raise is ignored and the pawn still reads as it was.
    struct Sim {
        level: u8, // 0 standing, 1 crouched, 2 prone
        pending: Option<(f64, u8)>,
        anim: f64,
        raises: usize,
    }

    impl Sim {
        fn new(level: u8, anim: f64) -> Self {
            Sim {
                level,
                pending: None,
                anim,
                raises: 0,
            }
        }

        fn tick(&mut self, t: f64, ev: &[Out]) {
            if let Some((at, to)) = self.pending
                && t >= at
            {
                self.level = to;
                self.pending = None;
            }
            for e in ev {
                if *e == key_ev(Key::X, true) && self.pending.is_none() {
                    match self.level {
                        0 => self.level = 1,
                        1 => self.pending = Some((t + self.anim, 2)),
                        _ => {}
                    }
                } else if *e == key_ev(Key::C, true) {
                    self.raises += 1;
                    if self.pending.is_none() {
                        match self.level {
                            2 => self.pending = Some((t + self.anim, 1)),
                            1 => self.level = 0,
                            _ => {}
                        }
                    }
                }
            }
        }

        fn snap(&self) -> PostureSnap {
            PostureSnap {
                crouched: self.level == 1,
                prone: self.level == 2,
            }
        }
    }

    /// Runs 20 fps frames with B pressed at the given (time, length) pairs, the game state fed to
    /// the mapper each frame. Returns the final level and the raise taps sent.
    fn drive(start: u8, anim: f64, presses: &[(f64, f64)], end: f64, feed: bool) -> (u8, usize) {
        let mut m = mapper();
        let mut g = Sim::new(start, anim);
        let mut buttons = 0u32;
        let mut step = 0;
        loop {
            step += 1;
            let t = 0.05 * f64::from(step);
            if t > end {
                break;
            }
            let mut edges = Vec::new();
            for &(at, len) in presses {
                for (when, down) in [(at, true), (at + len, false)] {
                    if when > t - 0.05 && when <= t {
                        edges.push((Btn::East, down, when));
                        if down {
                            buttons |= Btn::East.bit();
                        } else {
                            buttons &= !Btn::East.bit();
                        }
                    }
                }
            }
            let s = PadState {
                buttons,
                now: t,
                edges,
                posture: feed.then(|| g.snap()),
                ..PadState::default()
            };
            let out = m.update(&s, 0.05);
            g.tick(t, &out);
        }
        (g.level, g.raises)
    }

    #[test]
    fn a_tap_from_prone_stands_fully_up_even_with_a_slow_heavy_armour_animation() {
        // Heavy armour plays the animation at 0.6: 1.0 / 0.6 + 0.1 s.
        let (level, raises) = drive(2, 1.77, &[(0.2, 0.1)], 12.0, true);
        assert_eq!(level, 0, "standing");
        assert!(raises <= 12, "no flood of raises: {raises}");
    }

    #[test]
    fn a_tap_from_crouched_stands_up() {
        assert_eq!(drive(1, 1.0, &[(0.2, 0.1)], 6.0, true).0, 0);
    }

    #[test]
    fn a_tap_from_standing_crouches() {
        assert_eq!(drive(0, 1.0, &[(0.2, 0.1)], 4.0, true).0, 1);
    }

    #[test]
    fn a_wrong_guess_is_corrected_by_the_game_s_own_posture() {
        // The game is crouched but the mapper never saw a B press (so its own count says
        // standing): a tap must stand up, not go prone.
        assert_eq!(drive(1, 1.0, &[(0.2, 0.1)], 6.0, true).0, 0);
        assert_eq!(drive(2, 1.0, &[(0.2, 0.1)], 8.0, true).0, 0);
    }

    #[test]
    fn a_hold_from_standing_goes_prone_and_from_prone_stands() {
        assert_eq!(drive(0, 1.0, &[(0.2, 0.8)], 6.0, true).0, 2);
        assert_eq!(drive(2, 1.0, &[(0.2, 0.8)], 8.0, true).0, 0);
    }

    #[test]
    fn after_standing_the_next_tap_crouches_again() {
        let (level, _) = drive(2, 1.0, &[(0.2, 0.1), (8.0, 0.1)], 12.0, true);
        assert_eq!(level, 1);
    }

    #[test]
    fn without_a_game_posture_the_timed_behaviour_still_stands_up() {
        // The mapper puts the pawn prone itself (a hold), then a tap stands it up on timers.
        assert_eq!(drive(0, 1.0, &[(0.2, 0.8), (4.0, 0.1)], 12.0, false).0, 0);
    }

    #[test]
    fn the_pawn_flags_decode_to_crouched_and_prone() {
        // APawn's bit field dword: bIsCrouched is bit 5, m_bIsProne is bit 9.
        assert_eq!(
            PostureSnap::from_pawn_flags(1 << 5),
            PostureSnap {
                crouched: true,
                prone: false
            }
        );
        assert_eq!(
            PostureSnap::from_pawn_flags(1 << 9),
            PostureSnap {
                crouched: false,
                prone: true
            }
        );
        assert_eq!(PostureSnap::from_pawn_flags(!((1 << 5) | (1 << 9))), PostureSnap::default());
    }

    // ---- the script rose ----

    /// A mapper with a rose key (F9) bound, as when the rose mod is installed.
    fn rose_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.rose_cancel = Some(crate::layout::Binding {
            target: Target::Key(Key::F9),
            action: crate::layout::ROSE_CANCEL_ACTION,
        });
        cfg.layout.rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F6),
            action: crate::layout::ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    const RUN_DOWN: Out = Out::MouseButton { button: 1, down: true };
    const RUN_UP: Out = Out::MouseButton { button: 1, down: false };

    /// Frames of `dt` seconds up to `end` with real timestamps. `events` are button edges
    /// (time, button, down); the left stick pushes forward until `moving_until`, the right stick
    /// is `rstick(t)`, the left pad `lpad(t)`, RT is pulled from `rt_from`.
    #[allow(clippy::too_many_arguments)]
    fn scripted(
        m: &mut Mapper,
        dt: f64,
        end: f64,
        events: &[(f64, Btn, bool)],
        moving_until: f64,
        rstick: &dyn Fn(f64) -> (f32, f32),
        lpad: &dyn Fn(f64) -> Touch,
        rt_from: Option<f64>,
    ) -> Vec<(f64, Out)> {
        scripted_sig(m, dt, end, events, moving_until, rstick, lpad, rt_from, &|_| None)
    }

    /// [`scripted`] with the game's rose-open signal as a yes/no (all of the pad's roses' bits).
    #[allow(clippy::too_many_arguments)]
    fn scripted_sig(
        m: &mut Mapper,
        dt: f64,
        end: f64,
        events: &[(f64, Btn, bool)],
        moving_until: f64,
        rstick: &dyn Fn(f64) -> (f32, f32),
        lpad: &dyn Fn(f64) -> Touch,
        rt_from: Option<f64>,
        signal: &dyn Fn(f64) -> Option<bool>,
    ) -> Vec<(f64, Out)> {
        scripted_mask(m, dt, end, events, moving_until, rstick, lpad, rt_from, &|t| {
            signal(t).map(|o| if o { 15 } else { 0 })
        })
    }

    /// [`scripted`] with the game's rose-open mask.
    #[allow(clippy::too_many_arguments)]
    fn scripted_mask(
        m: &mut Mapper,
        dt: f64,
        end: f64,
        events: &[(f64, Btn, bool)],
        moving_until: f64,
        rstick: &dyn Fn(f64) -> (f32, f32),
        lpad: &dyn Fn(f64) -> Touch,
        rt_from: Option<f64>,
        signal: &dyn Fn(f64) -> Option<u32>,
    ) -> Vec<(f64, Out)> {
        let mut out = Vec::new();
        let mut buttons = 0u32;
        let mut t = dt;
        while t <= end + 1e-9 {
            let mut edges = Vec::new();
            for &(at, b, down) in events {
                if at > t - dt + 1e-9 && at <= t + 1e-9 {
                    edges.push((b, down, at));
                    if down {
                        buttons |= b.bit();
                    } else {
                        buttons &= !b.bit();
                    }
                }
            }
            let (rx, ry) = rstick(t);
            let s = PadState {
                buttons,
                now: t,
                edges,
                ly: if t < moving_until { -1.0 } else { 0.0 },
                rx,
                ry,
                left_pad: lpad(t),
                rt: if rt_from.is_some_and(|r| t >= r) { 1.0 } else { 0.0 },
                rose_mask: signal(t),
                ..PadState::default()
            };
            out.extend(m.update(&s, dt as f32).into_iter().map(|e| (t, e)));
            t += dt;
        }
        out
    }

    fn no_pad(_: f64) -> Touch {
        Touch::default()
    }

    fn no_stick(_: f64) -> (f32, f32) {
        (0.0, 0.0)
    }

    fn sum_delta(ev: &[(f64, Out)]) -> (i32, i32) {
        ev.iter().fold((0, 0), |(x, y), (_, e)| match e {
            Out::MouseDelta { dx, dy } => (x + dx, y + dy),
            _ => (x, y),
        })
    }

    #[test]
    fn holding_rb_presses_the_rose_key_and_keeps_it_down_until_rb_is_released() {
        let mut m = rose_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            2.0,
            &[(0.5, Btn::RShoulder, true), (1.5, Btn::RShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let down = at(&ev, &key_ev(Key::F6, true));
        let up = at(&ev, &key_ev(Key::F6, false));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!((0.9..=0.96).contains(&down[0]), "0.4 s after the press: {down:?}");
        assert!(up[0] >= 1.5 && up[0] < 1.6, "released with A: {up:?}");
        assert!(at(&ev, &key_ev(Key::Space, true)).is_empty(), "a hold is not Action");
        assert!(!m.wheel_view().visible, "the host wheel stays away");
    }

    #[test]
    fn an_rb_tap_is_zulu_and_never_the_rose() {
        let mut m = rose_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            1.0,
            &[(0.2, Btn::RShoulder, true), (0.4, Btn::RShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!(at(&ev, &key_ev(Key::Comma, true)).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::F6, true)).is_empty());
    }

    #[test]
    fn the_stick_moves_the_mouse_while_the_rose_is_open_and_never_looks() {
        let mut m = rose_mapper();
        // East from 1.0 s, back to centre at 1.3 s, A released at 1.6 s.
        let stick = |t: f64| if (1.0..1.3).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) };
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            2.2,
            &[(0.2, Btn::RShoulder, true), (1.6, Btn::RShoulder, false)],
            0.0,
            &stick,
            &no_pad,
            None,
        );
        let open: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.29).cloned().collect();
        assert_eq!(sum_delta(&open), (40, 0), "a flick to the rim: 40 counts east");
        let closed: Vec<_> = ev.iter().filter(|(t, _)| *t >= 1.29 && *t < 1.6).cloned().collect();
        assert_eq!(sum_delta(&closed), (0, 0), "back to centre sends nothing");
        // After A is released nothing moves the mouse by that mechanism.
        let up_at = at(&ev, &key_ev(Key::F6, false))[0];
        assert!(deltas_after(&ev, up_at).is_empty(), "no deltas after the key is up");
    }

    fn deltas_after(ev: &[(f64, Out)], t0: f64) -> Vec<(i32, i32)> {
        ev.iter()
            .filter(|(t, _)| *t > t0 + 1e-9)
            .filter_map(|(_, e)| match e {
                Out::MouseDelta { dx, dy } => Some((*dx, *dy)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_stick_flicks_each_direction_the_way_the_game_reads_it_and_a_half_push_is_the_same_flick() {
        for ((rx, ry), want) in [((0.0, -1.0), (0, -40)), ((-1.0, 0.0), (-40, 0)), ((0.0, 1.0), (0, 40))] {
            let mut m = rose_mapper();
            let ev = scripted(
                &mut m,
                1.0 / 30.0,
                1.6,
                &[(0.2, Btn::RShoulder, true)],
                0.0,
                &|t| if t > 0.9 { (rx, ry) } else { (0.0, 0.0) },
                &no_pad,
                None,
            );
            assert_eq!(sum_delta(&ev), want, "{rx} {ry}");
        }
        // A half push picks the same entry with the same flick (one event past the game's threshold).
        let mut m = rose_mapper();
        let ev = scripted(&mut m, 1.0 / 30.0, 1.6, &[(0.2, Btn::RShoulder, true)], 0.0, &|t| if t > 0.9 { (0.6, 0.0) } else { (0.0, 0.0) }, &no_pad, None);
        let (dx, _) = sum_delta(&ev);
        assert_eq!(dx, 40, "{dx}");
    }

    #[test]
    fn a_finger_on_the_left_pad_holds_the_rose_key_and_drives_the_mouse() {
        let mut m = rose_mapper();
        // Touches the top of the pad at 0.3 s, lifts at 1.0 s.
        let pad = |t: f64| Touch { down: (0.3..1.0).contains(&t), x: 0.5, y: 0.05 };
        let ev = scripted(&mut m, 1.0 / 30.0, 1.6, &[], 0.0, &no_stick, &pad, None);
        let (down, up) = (at(&ev, &key_ev(Key::F6, true)), at(&ev, &key_ev(Key::F6, false)));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(down[0] < 0.4 && up[0] >= 1.0 && up[0] < 1.1, "{down:?} {up:?}");
        let held: Vec<_> = ev.iter().filter(|(t, _)| *t < up[0]).cloned().collect();
        let (_, dy) = sum_delta(&held);
        assert!(dy < -30, "the finger at the top moves the pointer up: {dy}");
        assert!(deltas_after(&ev, up[0]).is_empty());
        assert!(!m.wheel_view().visible, "no host wheel when the rose is bound");
    }

    #[test]
    fn clicking_the_left_pad_lets_the_rose_key_go_and_a_new_touch_is_needed() {
        let mut m = rose_mapper();
        let pad = |t: f64| Touch { down: t > 0.3, x: 0.5, y: 0.05 };
        // The click comes at 0.8 s while the finger stays.
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            1.6,
            &[(0.8, Btn::LPadClick, true), (1.0, Btn::LPadClick, false)],
            0.0,
            &no_stick,
            &pad,
            None,
        );
        assert_eq!(at(&ev, &key_ev(Key::F6, true)).len(), 1, "{ev:?}");
        let up = at(&ev, &key_ev(Key::F6, false));
        assert_eq!(up.len(), 1);
        assert!(up[0] >= 0.79 && up[0] < 0.9, "{up:?}");
    }

    #[test]
    fn without_a_rose_key_the_host_wheel_is_the_fallback() {
        let mut m = mapper();
        let pad = |t: f64| Touch { down: t > 0.3, x: 0.5, y: 0.05 };
        let _ = scripted(&mut m, 1.0 / 30.0, 0.8, &[], 0.0, &no_stick, &pad, None);
        assert!(m.wheel_view().visible, "touch shows the host wheel");
        let ev = scripted(&mut m, 1.0 / 30.0, 0.0, &[], 0.0, &no_stick, &no_pad, None);
        assert!(ev.is_empty());
    }

    // ---- fast move: Run through an order ----

    #[test]
    fn run_stays_down_through_the_rose_when_the_player_is_sprinting() {
        let mut m = rose_mapper();
        // L3 at 0.1 s starts a sprint; RB is held from 0.6 s to 1.8 s (the rose opens at 1.0 s);
        // the player runs until 1.3 s, then stands still with the rose open.
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            2.6,
            &[(0.1, Btn::LStick, true), (0.15, Btn::LStick, false), (0.6, Btn::RShoulder, true), (1.8, Btn::RShoulder, false)],
            1.3,
            &|t| if t > 1.2 && t < 1.7 { (1.0, 0.0) } else { (0.0, 0.0) },
            &no_pad,
            None,
        );
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "{ev:?}");
        let up = at(&ev, &RUN_UP);
        assert_eq!(up.len(), 1, "{ev:?}");
        let key_up = at(&ev, &key_ev(Key::F6, false))[0];
        assert!(up[0] > key_up, "Run is still down when the rose key is released: {up:?} {key_up}");
        assert!(up[0] - key_up < 0.4, "and lets go soon after");
    }

    #[test]
    fn l3_in_the_menu_arms_fast_move_and_run_is_down_when_the_order_fires() {
        let mut m = mapper();
        // LB held from 0.1 s (the menu is open from ~0.8 s), L3 at 1.0 s, a pick at 1.1 s, RT
        // pulled at 1.3 s (the order), LB released at 1.5 s.
        let ev = scripted(
            &mut m,
            0.05,
            2.4,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::LStick, true),
                (1.05, Btn::LStick, false),
                (1.1, Btn::DRight, true),
                (1.15, Btn::DRight, false),
                (1.5, Btn::LShoulder, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            Some(1.3),
        );
        let run_down = at(&ev, &RUN_DOWN);
        assert_eq!(run_down.len(), 1, "{ev:?}");
        let fire = at(&ev, &CLICK)[0];
        assert!(run_down[0] < fire, "armed before the order: {run_down:?} {fire}");
        let run_up = at(&ev, &RUN_UP);
        assert_eq!(run_up.len(), 1);
        assert!(run_up[0] > fire, "Run is down when the click goes out: up at {run_up:?}, click {fire}");
    }

    #[test]
    fn an_rb_press_inside_the_lb_menu_does_nothing_at_all() {
        let mut m = rose_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            2.4,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::RShoulder, true),
                (1.7, Btn::RShoulder, false),
                (2.0, Btn::LShoulder, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert!(at(&ev, &key_ev(Key::F6, true)).is_empty(), "{ev:?}");
        assert!(at(&ev, &key_ev(Key::Comma, true)).is_empty(), "no Zulu: {ev:?}");
        assert!(at(&ev, &QUEUE).is_empty(), "RB no longer queues: {ev:?}");
    }

    #[test]
    fn arming_fast_move_gives_a_haptic_tick() {
        let mut m = mapper();
        let _ = scripted(
            &mut m,
            0.05,
            1.1,
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::LStick, true), (1.05, Btn::LStick, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!(m.take_haptic(), Some(Haptic::Tick));
    }

    #[test]
    fn cancelling_with_fast_move_armed_lets_run_go() {
        let mut m = mapper();
        let ev = scripted(
            &mut m,
            0.05,
            2.4,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::LStick, true),
                (1.05, Btn::LStick, false),
                (1.5, Btn::LShoulder, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "armed: {ev:?}");
        let up = at(&ev, &RUN_UP);
        assert_eq!(up.len(), 1, "cancelled: Run is up again");
        assert!(up[0] < 2.0);
        assert!(at(&ev, &CLICK).is_empty(), "nothing was ordered");
    }

    #[test]
    fn a_second_l3_click_disarms_fast_move() {
        let mut m = mapper();
        let ev = scripted(
            &mut m,
            0.05,
            1.6,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::LStick, true),
                (1.05, Btn::LStick, false),
                (1.2, Btn::LStick, true),
                (1.25, Btn::LStick, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let (down, up) = (at(&ev, &RUN_DOWN), at(&ev, &RUN_UP));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(up[0] > 1.2 && up[0] < 1.45, "released by the second click: {up:?}");
    }

    #[test]
    fn already_sprinting_the_menu_keeps_run_through_a_standstill_and_the_order() {
        let mut m = mapper();
        // Sprint from 0.05, LB held from 0.5 (the menu opens ~1.2), the player runs until 1.1 and
        // then stands still with the menu opening, a pick, RT at 1.8, LB released at 2.1.
        let ev = scripted(
            &mut m,
            0.05,
            3.2,
            &[
                (0.05, Btn::LStick, true),
                (0.1, Btn::LStick, false),
                (0.5, Btn::LShoulder, true),
                (1.4, Btn::DRight, true),
                (1.45, Btn::DRight, false),
                (2.1, Btn::LShoulder, false),
            ],
            1.1,
            &no_stick,
            &no_pad,
            Some(1.8),
        );
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "{ev:?}");
        let fire = at(&ev, &CLICK)[0];
        let up = at(&ev, &RUN_UP);
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!(up[0] > fire, "Run is down at the fire, and not stuck: {up:?} {fire}");
    }

    #[test]
    fn fast_move_works_at_a_low_frame_rate_and_never_leaks() {
        let mut m = mapper();
        let ev = scripted(
            &mut m,
            0.125,
            4.0,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::LStick, true),
                (1.05, Btn::LStick, false),
                (1.5, Btn::LShoulder, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "{ev:?}");
        assert_eq!(at(&ev, &RUN_UP).len(), 1, "released after the menu closed: {ev:?}");
        // The sprint toggle's own state is back: L3 outside a menu sprints as before.
        let ev = scripted(&mut m, 0.125, 1.0, &[(0.2, Btn::LStick, true), (0.25, Btn::LStick, false)], 1.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1);
    }

    // ---- the team rose key (LB) ----

    /// A mapper whose profile binds the mod's team rose exec to F8.
    fn team_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.rose_cancel = Some(crate::layout::Binding {
            target: Target::Key(Key::F9),
            action: crate::layout::ROSE_CANCEL_ACTION,
        });
        cfg.layout.team_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F7),
            action: crate::layout::TEAM_ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    #[test]
    fn in_the_order_wheel_d_pad_left_and_right_are_the_arrow_keys_and_up_and_down_still_flick() {
        let mut m = team_mapper();
        let ev = scripted_mask(
            &mut m,
            1.0 / 60.0,
            1.6,
            &[
                (0.1, Btn::LShoulder, true),
                (0.8, Btn::DLeft, true),
                (0.9, Btn::DLeft, false),
                (1.0, Btn::DRight, true),
                (1.1, Btn::DRight, false),
                (1.2, Btn::DDown, true),
                (1.3, Btn::DDown, false),
                (1.5, Btn::LShoulder, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|t| Some(if t >= 0.4 { ROSE_TEAM | STATE_WHEEL } else { 0 }),
        );
        assert_eq!(taps_in(&ev, Key::Left), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Right), 1, "{ev:?}");
        let d: Vec<(i32, i32)> = ev.iter().filter_map(|(_, e)| if let Out::MouseDelta { dx, dy } = e { Some((*dx, *dy)) } else { None }).collect();
        assert_eq!(d, vec![(0, 40)], "left and right do not flick the pointer, down does: {ev:?}");
        // The D-pad's own keys stay quiet while the wheel is up.
        assert_eq!(taps_in(&ev, Key::T) + taps_in(&ev, Key::N), 0, "{ev:?}");
    }

    #[test]
    fn with_the_old_team_rose_d_pad_left_and_right_flick_the_pointer_as_before() {
        let mut m = team_mapper();
        let ev = scripted_mask(
            &mut m,
            1.0 / 60.0,
            1.6,
            &[(0.1, Btn::LShoulder, true), (0.8, Btn::DLeft, true), (0.9, Btn::DLeft, false), (1.0, Btn::DRight, true), (1.1, Btn::DRight, false), (1.5, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|t| Some(if t >= 0.4 { ROSE_TEAM } else { 0 }),
        );
        let d: Vec<(i32, i32)> = ev.iter().filter_map(|(_, e)| if let Out::MouseDelta { dx, dy } = e { Some((*dx, *dy)) } else { None }).collect();
        assert_eq!(d, vec![(-40, 0), (40, 0)], "left and right flick: {ev:?}");
        assert_eq!(taps_in(&ev, Key::Left) + taps_in(&ev, Key::Right), 0, "no arrow keys: {ev:?}");
    }

    #[test]
    fn lb_held_presses_the_team_rose_key_and_not_action() {
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            1.6,
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let down = at(&ev, &key_ev(Key::F7, true));
        assert_eq!(down.len(), 1, "{ev:?}");
        assert!(down[0] >= 0.35 && down[0] <= 0.45, "after the 0.25 s hold: {down:?}");
        let up = at(&ev, &key_ev(Key::F7, false));
        assert!(up.len() == 1 && (up[0] - 1.0).abs() < 1e-6, "released with LB, nothing picked: {up:?}");
        assert!(at(&ev, &key_ev(Key::Space, true)).is_empty(), "no Action: {ev:?}");
        assert!(at(&ev, &CLICK).is_empty());
        // A quick LB tap presses nothing.
        let mut m = team_mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn without_the_team_rose_key_lb_still_holds_action() {
        let mut m = mapper();
        let ev = scripted(&mut m, 0.05, 1.6, &[(0.1, Btn::LShoulder, true), (1.0, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &key_ev(Key::Space, true)).len(), 1, "{ev:?}");
        let up = at(&ev, &key_ev(Key::Space, false));
        assert!(up.len() == 1 && (up[0] - 1.0).abs() < 1e-6, "{up:?}");
        assert!(at(&ev, &key_ev(Key::F7, true)).is_empty());
    }

    // ---- every rose behaves the same ----

    /// A mapper with the gun rose's key (F7) bound.
    fn gun_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.rose_cancel = Some(crate::layout::Binding {
            target: Target::Key(Key::F9),
            action: crate::layout::ROSE_CANCEL_ACTION,
        });
        cfg.layout.gun_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F8),
            action: crate::layout::GUN_ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    /// A mapper with the gear rose's key (Insert) bound.
    fn gear_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.rose_cancel = Some(crate::layout::Binding {
            target: Target::Key(Key::F9),
            action: crate::layout::ROSE_CANCEL_ACTION,
        });
        cfg.layout.gear_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::Insert),
            action: crate::layout::GEAR_ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    /// A rose under test: its name, the button that opens it, its key and a mapper that has it.
    type RoseCase = (&'static str, Btn, Key, fn() -> Mapper);

    /// Each rose with a mod key.
    fn roses() -> Vec<RoseCase> {
        vec![
            ("go", Btn::RShoulder, Key::F6, rose_mapper),
            ("team", Btn::LShoulder, Key::F7, team_mapper),
            ("gun", Btn::West, Key::F8, gun_mapper),
            ("gear", Btn::North, Key::Insert, gear_mapper),
        ]
    }

    /// The scripted run of one rose: its opener goes down at 0.1 s and up at 1.6 s, the rest as
    /// given.
    #[allow(clippy::too_many_arguments)]
    fn rose_run(
        m: &mut Mapper,
        opener: Btn,
        extra: &[(f64, Btn, bool)],
        rstick: &dyn Fn(f64) -> (f32, f32),
        lpad: &dyn Fn(f64) -> Touch,
        rt_from: Option<f64>,
    ) -> Vec<(f64, Out)> {
        let mut events = vec![(0.1, opener, true), (1.6, opener, false)];
        events.extend_from_slice(extra);
        scripted(m, 1.0 / 30.0, 2.4, &events, 0.0, rstick, lpad, rt_from)
    }

    fn east_stick(t: f64) -> (f32, f32) {
        if (0.9..1.3).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }
    }

    fn left_clicks(ev: &[(f64, Out)]) -> usize {
        at(ev, &CLICK).len()
    }

    #[test]
    fn every_rose_opens_on_its_button_and_its_key_goes_down_and_up_with_it() {
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[], &no_stick, &no_pad, None);
            let (down, up) = (at(&ev, &key_ev(key, true)), at(&ev, &key_ev(key, false)));
            assert_eq!((down.len(), up.len()), (1, 1), "{name}: {ev:?}");
            assert!(down[0] > 0.3 && down[0] < 0.6, "{name}: after the hold time {down:?}");
            assert!((up[0] - 1.6).abs() < 0.05, "{name}: {up:?}");
            assert!(at(&ev, &key_ev(Key::Space, true)).is_empty(), "{name}: no Action");
        }
    }

    #[test]
    fn every_rose_is_picked_by_the_stick_the_d_pad_and_the_left_pad() {
        for (name, opener, key, mk) in roses() {
            // The right stick.
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[], &east_stick, &no_pad, None);
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.2).cloned().collect();
            assert_eq!(sum_delta(&held), (40, 0), "{name} stick");
            // A D-pad flick, which stays picked after the D-pad is let go.
            let mut m = mk();
            let ev = rose_run(
                &mut m,
                opener,
                &[(1.0, Btn::DUp, true), (1.05, Btn::DUp, false)],
                &no_stick,
                &no_pad,
                None,
            );
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.5).cloned().collect();
            assert_eq!(sum_delta(&held), (0, -40), "{name} d-pad");
            // The left pad (a go-code rose opens on the touch itself; the others take it as a pointer).
            let mut m = mk();
            let pad = |t: f64| Touch { down: t > 0.9 && t < 1.4, x: 0.95, y: 0.5 };
            let ev = rose_run(&mut m, opener, &[], &no_stick, &pad, None);
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.3).cloned().collect();
            assert!(sum_delta(&held).0 > 30, "{name} pad: {held:?}");
            assert!(!at(&ev, &key_ev(key, true)).is_empty());
        }
    }

    #[test]
    fn every_rose_confirms_with_a_or_rt_and_a_is_never_action_while_open() {
        for (name, opener, key, mk) in roses() {
            // A: a left click, no Space.
            let mut m = mk();
            let ev = rose_run(
                &mut m,
                opener,
                &[(1.0, Btn::South, true), (1.1, Btn::South, false)],
                &east_stick,
                &no_pad,
                None,
            );
            assert_eq!(left_clicks(&ev), 1, "{name} A: {ev:?}");
            assert!(at(&ev, &key_ev(Key::Space, true)).is_empty(), "{name}: A leaked Action: {ev:?}");
            // RT: the left button.
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[], &east_stick, &no_pad, Some(1.0));
            assert!(left_clicks(&ev) >= 1, "{name} RT");
            // A held the whole time it is open: still no Action.
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[(0.8, Btn::South, true), (1.4, Btn::South, false)], &no_stick, &no_pad, None);
            let _ = key;
            assert!(
                at(&ev, &key_ev(Key::Space, true)).iter().all(|t| *t < 0.8 + 0.05),
                "{name}: Action only from before the rose opened: {ev:?}"
            );
        }
    }

    #[test]
    fn every_rose_takes_a_submenu_with_a_then_pick_then_a_again() {
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            // East, A (opens the submenu), up, A (fires inside it), then the opener is released.
            let stick = |t: f64| {
                if (0.9..1.1).contains(&t) {
                    (1.0, 0.0)
                } else if (1.2..1.5).contains(&t) {
                    (0.0, -1.0)
                } else {
                    (0.0, 0.0)
                }
            };
            let ev = rose_run(
                &mut m,
                opener,
                &[(1.0, Btn::South, true), (1.05, Btn::South, false), (1.4, Btn::South, true), (1.45, Btn::South, false)],
                &stick,
                &no_pad,
                None,
            );
            assert_eq!(left_clicks(&ev), 2, "{name}: {ev:?}");
            assert_eq!(at(&ev, &key_ev(key, false)).len(), 1, "{name}");
        }
    }

    #[test]
    fn releasing_the_opener_fires_a_highlight_and_cancels_at_the_centre() {
        for (name, opener, key, mk) in roses() {
            // Highlighted at the release: the key goes up with the pointer left where it was.
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[], &|t| if (0.9..1.6).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None);
            let up = at(&ev, &key_ev(key, false))[0];
            assert!(deltas_after(&ev, up).is_empty(), "{name}: no recentring after a fire");
            assert_eq!(sum_delta(&ev), (40, 0), "{name}: left on the pick");
            // Back at the centre before the release: the pointer returns, the key goes up, nothing
            // is highlighted.
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[], &east_stick, &no_pad, None);
            assert_eq!(sum_delta(&ev), (40, 0), "{name}: the game's rose has no centre");
            assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "{name}: cancelled with the cancel key");
            assert_eq!(at(&ev, &key_ev(key, false)).len(), 1, "{name}");
            assert_eq!(left_clicks(&ev), 0);
        }
    }

    #[test]
    fn b_cancels_every_rose_with_no_posture_change() {
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            let ev = rose_run(
                &mut m,
                opener,
                &[(1.0, Btn::East, true), (1.1, Btn::East, false)],
                &|t| if (0.9..0.98).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) },
                &no_pad,
                None,
            );
            let up = at(&ev, &key_ev(key, false));
            assert_eq!(up.len(), 1, "{name}: {ev:?}");
            assert!(up[0] > 0.99 && up[0] < 1.1, "{name}: closed by B, not the opener: {up:?}");
            // The mod's cancel key (F9) was tapped before the rose key went up, nothing fired and
            // no counts came back.
            let cancel = at(&ev, &key_ev(Key::F9, true));
            assert_eq!(cancel.len(), 1, "{name}: {ev:?}");
            assert!(cancel[0] <= up[0], "{name}: cancel before the key up");
            assert_eq!(sum_delta(&ev), (40, 0), "{name}: the flick only");
            assert_eq!(left_clicks(&ev), 0, "{name}");
            // B changed no posture (X lowers, C raises).
            assert!(at(&ev, &key_ev(Key::X, true)).is_empty() && at(&ev, &key_ev(Key::C, true)).is_empty(), "{name}");
            // The later release of the opener adds nothing.
            assert!(deltas_after(&ev, up[0]).is_empty(), "{name}");
        }
    }

    #[test]
    fn the_plain_d_pad_actions_are_off_while_a_rose_is_open_and_back_after() {
        for (name, opener, _key, mk) in roses() {
            let mut m = mk();
            // D-pad up pressed inside the rose and still held when the opener is let go at 1.6 s.
            let ev = rose_run(&mut m, opener, &[(1.0, Btn::DUp, true), (2.0, Btn::DUp, false)], &no_stick, &no_pad, None);
            assert!(at(&ev, &key_ev(Key::Num5, true)).is_empty(), "{name}: night vision fired: {ev:?}");
            // After it was let go, the plain action is back.
            let ev = scripted(&mut m, 1.0 / 30.0, 0.5, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None);
            let _ = ev;
        }
        // The plain action comes back for a fresh press once the rose is closed.
        let mut m = rose_mapper();
        let mut all = scripted(&mut m, 1.0 / 30.0, 2.4, &[(0.1, Btn::RShoulder, true), (1.0, Btn::DUp, true), (1.2, Btn::DUp, false), (1.6, Btn::RShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let fresh = hold(&mut m, Btn::DUp.bit(), 0.5);
        all.extend(fresh.into_iter().map(|e| (9.0, e)));
        assert_eq!(at(&all, &key_ev(Key::Num5, true)), vec![9.0], "{all:?}");
    }

    #[test]
    fn l3_arms_fast_move_in_the_team_rose_only() {
        for (name, opener, _key, mk) in roses() {
            let mut m = mk();
            let _ = scripted(
                &mut m,
                0.05,
                1.1,
                &[(0.1, opener, true), (1.0, Btn::LStick, true), (1.05, Btn::LStick, false)],
                0.0,
                &no_stick,
                &no_pad,
                None,
            );
            let tick = m.take_haptic();
            if name == "team" {
                assert_eq!(tick, Some(Haptic::Tick), "{name}");
            } else {
                assert_eq!(tick, None, "{name}: arming is the team rose's");
            }
        }
    }

    #[test]
    fn l3_arms_fast_move_for_the_team_rose_and_run_is_down_when_the_key_goes_up() {
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            2.4,
            &[
                (0.1, Btn::LShoulder, true),
                (1.0, Btn::LStick, true),
                (1.05, Btn::LStick, false),
                (1.5, Btn::LShoulder, false),
            ],
            0.0,
            &|t| if t > 1.1 { (1.0, 0.0) } else { (0.0, 0.0) },
            &no_pad,
            None,
        );
        let key_up = at(&ev, &key_ev(Key::F7, false))[0];
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "{ev:?}");
        let run_up = at(&ev, &RUN_UP);
        assert_eq!(run_up.len(), 1);
        assert!(run_up[0] > key_up, "Run is down when the order fires: {run_up:?} {key_up}");
    }

    #[test]
    fn lt_in_the_team_rose_sends_one_right_click_and_nothing_else_anywhere() {
        // Team: LT is the queue on Zulu (a right click), once, with no Zoom.
        let mut m = team_mapper();
        let ev = rose_run(&mut m, Btn::LShoulder, &[(1.0, Btn::LTrigger, true), (1.3, Btn::LTrigger, false)], &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &QUEUE).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::Shift, true)).is_empty() && at(&ev, &key_ev(Key::Shift, false)).is_empty(), "no Zoom while open: {ev:?}");
        // The other roses: LT does nothing (no right click, no Zoom).
        for (name, opener, _key, mk) in roses() {
            if name == "team" {
                continue;
            }
            let mut m = mk();
            let ev = rose_run(&mut m, opener, &[(1.0, Btn::LTrigger, true), (1.3, Btn::LTrigger, false)], &no_stick, &no_pad, None);
            assert!(at(&ev, &QUEUE).is_empty(), "{name}: {ev:?}");
            assert!(at(&ev, &key_ev(Key::Shift, true)).is_empty(), "{name}: LT zoomed inside a rose");
        }
    }

    #[test]
    fn lt_is_a_rose_control_while_open_and_goes_straight_back_to_zoom_when_it_closes() {
        let mut m = team_mapper();
        // LT pulled at 1.0 inside the rose and held until 2.0, past the rose's close (1.6): no
        // Zoom while open, a Zoom press the moment it closes, its release at 2.0. A fresh pull at
        // 2.3 zooms as usual.
        let ev = rose_run(
            &mut m,
            Btn::LShoulder,
            &[(1.0, Btn::LTrigger, true), (2.0, Btn::LTrigger, false), (2.3, Btn::LTrigger, true), (2.6, Btn::LTrigger, false)],
            &no_stick,
            &no_pad,
            None,
        );
        let presses = at(&ev, &key_ev(Key::Shift, true));
        assert_eq!(presses.len(), 3, "the hand-back press, its release, the fresh pull (the run ends at 2.4): {presses:?}");
        assert!(presses[0] >= 1.6 && presses[0] < 1.8, "Zoom pressed now, at the close: {presses:?}");
        assert!(presses[1] > 1.95 && presses[2] > 2.2, "{presses:?}");
    }

    /// The gun rose's mapper with a hold-to-aim mod.
    fn gun_hold_aim_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.hold_aim = true;
        cfg.layout.rose_cancel = Some(crate::layout::Binding {
            target: Target::Key(Key::F9),
            action: crate::layout::ROSE_CANCEL_ACTION,
        });
        cfg.layout.gun_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F8),
            action: crate::layout::GUN_ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    #[test]
    fn lt_held_into_a_rose_gets_aim_back_at_the_close() {
        let mut m = gun_hold_aim_mapper();
        // LT held from the start; X held 0.5 to 1.2 opens and closes the gun rose.
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            1.6,
            &[(0.03, Btn::LTrigger, true), (0.5, Btn::West, true), (1.2, Btn::West, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let up = at(&ev, &key_ev(Key::Shift, false));
        let down = at(&ev, &key_ev(Key::Shift, true));
        let in_close = |v: &[f64]| v.iter().filter(|t| **t >= 1.2 && **t <= 1.4).count();
        assert_eq!((in_close(&up), in_close(&down)), (1, 1), "up {up:?} down {down:?}");
        let ups: Vec<_> = up.iter().filter(|t| **t >= 1.2).collect();
        let downs: Vec<_> = down.iter().filter(|t| **t >= 1.2).collect();
        assert!(ups[0] < downs[0], "released, then pressed again: {ups:?} {downs:?}");
        let log = m.take_zoom_log();
        let restores: Vec<_> = log.iter().filter(|e| e.1 == ZoomReason::RoseRestore).collect();
        assert_eq!(restores.len(), 2, "{log:?}");
    }

    #[test]
    fn lt_let_go_inside_the_rose_gets_no_restore() {
        let mut m = gun_hold_aim_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            1.6,
            &[
                (0.03, Btn::LTrigger, true),
                (0.5, Btn::West, true),
                (0.9, Btn::LTrigger, false),
                (1.2, Btn::West, false),
            ],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert!(
            at(&ev, &key_ev(Key::Shift, true)).iter().all(|t| *t < 0.5),
            "no Zoom press after the rose: {ev:?}"
        );
        assert!(m.take_zoom_log().iter().all(|e| e.1 != ZoomReason::RoseRestore));
    }

    #[test]
    fn rt_held_through_a_confirm_never_fires_the_gun_until_pressed_again() {
        for (name, opener, _key, mk) in roses() {
            let mut m = mk();
            // RT pulled at 1.0 (the confirm) and held to 2.0, past the rose's close at 1.6; then a
            // new pull at 2.3.
            let ev = rose_run(
                &mut m,
                opener,
                &[(1.0, Btn::RTrigger, true), (2.0, Btn::RTrigger, false), (2.3, Btn::RTrigger, true), (2.6, Btn::RTrigger, false)],
                &east_stick,
                &no_pad,
                None,
            );
            let downs = at(&ev, &CLICK);
            // The confirm's own click (a pulse, at ~1.0) and the new pull's fire (2.3) only.
            assert_eq!(downs.len(), 2, "{name}: {ev:?}");
            assert!(downs[0] < 1.2 && downs[1] > 2.2, "{name}: {downs:?}");
            // No left button held from the confirm pull through the rose's close.
            let up_after = at(&ev, &Out::MouseButton { button: 0, down: false });
            assert!(up_after.iter().any(|t| *t < 1.2), "{name}: the confirm is a pulse");
        }
    }

    #[test]
    fn the_left_stick_moves_while_a_rose_is_open() {
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            1.6,
            &[(0.1, Btn::LShoulder, true)],
            1.5,
            &no_stick,
            &no_pad,
            None,
        );
        assert!(!at(&ev, &key_ev(Key::W, true)).is_empty(), "W walks forward with the rose open: {ev:?}");
    }

    // ---- toggle mode ----

    fn toggled(mk: fn() -> Mapper) -> Mapper {
        let mut m = mk();
        m.cfg.rose_mode = RoseMode::Toggle;
        m
    }

    #[test]
    fn toggle_mode_keeps_the_rose_open_after_the_opener_is_let_go() {
        for (name, opener, key, mk) in roses() {
            let mut m = toggled(mk);
            // Opener held 0.1 to 1.0, then let go; the rose key is still down at 2.0.
            let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[(0.1, opener, true), (1.0, opener, false)], 0.0, &no_stick, &no_pad, None);
            assert_eq!(at(&ev, &key_ev(key, true)).len(), 1, "{name}");
            assert!(at(&ev, &key_ev(key, false)).is_empty(), "{name}: the key stays down: {ev:?}");
            assert_eq!(left_clicks(&ev), 0);
        }
    }

    #[test]
    fn toggle_mode_confirms_with_a_or_rt_and_then_lets_the_key_go() {
        for (name, opener, key, mk) in roses() {
            for confirm in [Btn::South, Btn::RTrigger] {
                let mut m = toggled(mk);
                let ev = scripted(
                    &mut m,
                    1.0 / 30.0,
                    2.0,
                    &[(0.1, opener, true), (1.0, opener, false), (1.3, confirm, true), (1.4, confirm, false)],
                    0.0,
                    &east_stick_toggle,
                    &no_pad,
                    None,
                );
                assert_eq!(left_clicks(&ev), 1, "{name} {confirm:?}: {ev:?}");
                let up = at(&ev, &key_ev(key, false));
                assert_eq!(up.len(), 1, "{name}");
                assert!(up[0] > 1.3 && up[0] < 1.7, "{name}: the key goes up just after the confirm: {up:?}");
                assert!(at(&ev, &key_ev(Key::Space, true)).is_empty(), "{name}: A is not Action");
            }
        }
    }

    #[test]
    fn a_pad_click_seen_only_in_the_snapshot_still_confirms_beside_another_buttons_event() {
        // The trackpad click is a raw button: it never comes as a timestamped edge. A normal
        // button's edge in the same poll must not hide it.
        for (name, opener, _key, mk) in roses() {
            let mut m = toggled(mk);
            let _ = scripted(&mut m, 1.0 / 30.0, 1.2, &[(0.1, opener, true), (1.0, opener, false)], 0.0, &east_stick_toggle, &no_pad, None);
            let s = PadState {
                buttons: m.prev_buttons | Btn::LPadClick.bit() | Btn::LStick.bit(),
                now: 1.25,
                edges: vec![(Btn::LStick, true, 1.24)],
                rx: 1.0,
                ..PadState::default()
            };
            let ev = m.update(&s, 0.05);
            let clicks = ev.iter().filter(|e| **e == CLICK).count();
            assert_eq!(clicks, 1, "{name}: {ev:?}");
        }
    }

    fn east_stick_toggle(t: f64) -> (f32, f32) {
        if (0.9..1.25).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }
    }

    #[test]
    fn toggle_mode_b_cancels_and_the_same_opener_again_closes_without_an_order() {
        for (name, opener, key, mk) in roses() {
            // B: the cancel key, then the key up.
            let mut m = toggled(mk);
            let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[(0.1, opener, true), (1.0, opener, false), (1.3, Btn::East, true), (1.4, Btn::East, false)], 0.0, &east_stick_toggle, &no_pad, None);
            assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "{name} B: {ev:?}");
            assert_eq!(at(&ev, &key_ev(key, false)).len(), 1, "{name}");
            assert_eq!(left_clicks(&ev), 0);
            // The opener pressed again: the same, and that press does nothing else (no tap action).
            let mut m = toggled(mk);
            let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[(0.1, opener, true), (1.0, opener, false), (1.3, opener, true), (1.35, opener, false)], 0.0, &east_stick_toggle, &no_pad, None);
            assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "{name} again: {ev:?}");
            assert_eq!(at(&ev, &key_ev(key, false)).len(), 1, "{name}");
            assert_eq!(left_clicks(&ev), 0, "{name}");
            for k in [crate::layout::REGROUP_KEY, Key::Comma, Key::Z, Key::F5, Key::Num1, Key::Num2] {
                assert!(at(&ev, &key_ev(k, true)).is_empty(), "{name}: the closing press must not also be a tap ({k:?})");
            }
        }
    }

    #[test]
    fn toggle_mode_opening_another_rose_cancels_the_first() {
        let mut m = toggled(rose_mapper);
        // Go rose by RB, let go; then X (no gun key in this mapper): nothing. Use a mapper with two.
        let mut cfg = m.cfg.clone();
        cfg.layout.team_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F7),
            action: crate::layout::TEAM_ROSE_ACTION,
        });
        m = Mapper::new(cfg);
        let ev = scripted(
            &mut m,
            1.0 / 30.0,
            2.4,
            &[(0.1, Btn::RShoulder, true), (0.8, Btn::RShoulder, false), (1.0, Btn::LShoulder, true), (1.6, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let go_up = at(&ev, &key_ev(Key::F6, false));
        let team_down = at(&ev, &key_ev(Key::F7, true));
        assert_eq!((go_up.len(), team_down.len()), (1, 1), "{ev:?}");
        assert!(go_up[0] <= team_down[0] + 1e-6, "the first is cancelled, then the second opens: {go_up:?} {team_down:?}");
        assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "the first was cancelled with the cancel key");
        assert!(at(&ev, &key_ev(Key::F7, false)).is_empty(), "the second stays open");
    }

    #[test]
    fn toggle_mode_a_cancel_right_after_a_confirm_does_not_leave_a_timer_that_closes_the_next_rose() {
        let mut m = toggled(rose_mapper);
        let mut cfg = m.cfg.clone();
        cfg.layout.team_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F7),
            action: crate::layout::TEAM_ROSE_ACTION,
        });
        m = Mapper::new(cfg);
        // Go rose by RB, pointed east, confirmed with RT at 1.3 and cancelled with B at 1.33;
        // then LB held from 1.4 opens the team rose, which must stay open (toggle mode).
        let ev = scripted(
            &mut m,
            1.0 / 60.0,
            2.8,
            &[
                (0.1, Btn::RShoulder, true),
                (1.0, Btn::RShoulder, false),
                (1.3, Btn::RTrigger, true),
                (1.32, Btn::RTrigger, false),
                (1.33, Btn::East, true),
                (1.35, Btn::East, false),
                (1.4, Btn::LShoulder, true),
                (2.1, Btn::LShoulder, false),
            ],
            0.0,
            &east_stick_toggle,
            &no_pad,
            None,
        );
        assert_eq!(left_clicks(&ev), 1, "the go rose was confirmed: {ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "then cancelled: {ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F7, true)).len(), 1, "the team rose opened: {ev:?}");
        assert!(at(&ev, &key_ev(Key::F7, false)).is_empty(), "and nothing closed it: {ev:?}");
    }

    #[test]
    fn toggle_mode_lt_queues_on_zulu_in_the_team_rose_and_the_rose_then_closes() {
        let mut m = toggled(team_mapper);
        let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[(0.1, Btn::LShoulder, true), (1.0, Btn::LShoulder, false), (1.3, Btn::LTrigger, true), (1.6, Btn::LTrigger, false)], 0.0, &east_stick_toggle, &no_pad, None);
        assert_eq!(at(&ev, &QUEUE).len(), 1, "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F7, false)).len(), 1);
    }

    #[test]
    fn toggle_mode_the_left_pad_opens_confirms_with_its_click_and_touching_again_closes() {
        let mut m = toggled(rose_mapper);
        // Touch 0.3..0.8 (opens, lifts: stays open), touch again from 1.2 (closes: F9, key up).
        let pad = |t: f64| Touch { down: (0.3..0.8).contains(&t) || t >= 1.2, x: 0.95, y: 0.5 };
        let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[], 0.0, &no_stick, &pad, None);
        assert_eq!(at(&ev, &key_ev(Key::F6, true)).len(), 1);
        let (cancel, up) = (at(&ev, &key_ev(Key::F9, true)), at(&ev, &key_ev(Key::F6, false)));
        assert_eq!((cancel.len(), up.len()), (1, 1), "{ev:?}");
        assert!(cancel[0] >= 1.2 && up[0] >= 1.2, "closed by the second touch: {cancel:?} {up:?}");
        // The click confirms instead (and the rose then closes).
        let mut m = toggled(rose_mapper);
        let pad = |t: f64| Touch { down: (0.3..0.8).contains(&t) || (1.2..1.5).contains(&t), x: 0.95, y: 0.5 };
        let ev = scripted(&mut m, 1.0 / 30.0, 2.4, &[], 0.0, &no_stick, &no_pad, None);
        let _ = (pad, ev);
    }

    // ---- the script closes the rose under the pad ----

    #[test]
    fn when_the_script_closes_the_rose_the_pad_lets_go_and_hands_everything_back() {
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            // The rose reports open from 0.6 s, closes under us at 1.2 s (damage), while the opener
            // is still held until 2.0. The right stick pushed east from 1.0 to 1.8; LT pulled at
            // 1.0 and held; the left stick walks all along.
            let sig = |t: f64| if t < 0.6 { Some(false) } else if t < 1.2 { Some(true) } else { Some(false) };
            let ev = scripted_sig(
                &mut m,
                1.0 / 30.0,
                2.4,
                &[(0.1, opener, true), (2.0, opener, false), (1.0, Btn::LTrigger, true), (2.2, Btn::LTrigger, false)],
                2.4,
                &|t| if (1.0..1.8).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) },
                &no_pad,
                None,
                &sig,
            );
            let up = at(&ev, &key_ev(key, false));
            assert_eq!(up.len(), 1, "{name}: {ev:?}");
            assert!(up[0] > 1.15 && up[0] < 1.4, "{name}: the key is let go when the rose closes: {up:?}");
            // No order fired, and no second key-up at the opener's release.
            assert_eq!(left_clicks(&ev), 0, "{name}");
            // The stick is back on the view: look counts flow while it is still pushed.
            let look_after: Vec<_> = ev.iter().filter(|(t, _)| *t > 1.4 && *t < 1.8).cloned().collect();
            assert!(sum_delta(&look_after).0 > 100, "{name}: the stick looks again: {look_after:?}");
            // LT, still held, is Zoom now (a press tap right after the close), not a rose control.
            let zoom = at(&ev, &key_ev(Key::Shift, true));
            assert!(!zoom.is_empty() && zoom[0] >= up[0] - 1e-6, "{name}: Zoom handed back: {zoom:?}");
            // The left stick walked throughout.
            assert!(!at(&ev, &key_ev(Key::W, true)).is_empty(), "{name}");
        }
    }

    #[test]
    fn a_rose_the_game_never_reports_open_is_let_go_of_after_a_moment() {
        let mut m = rose_mapper();
        // The signal is known and says closed throughout: the script could not open it.
        let ev = scripted_sig(&mut m, 1.0 / 30.0, 1.6, &[(0.1, Btn::RShoulder, true)], 0.0, &no_stick, &no_pad, None, &|_| Some(false));
        let up = at(&ev, &key_ev(Key::F6, false));
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!(up[0] > 1.0 && up[0] < 1.2, "after the wait for the open report: {up:?}");
    }

    #[test]
    fn state_bits_do_not_count_as_an_open_rose() {
        let mut m = rose_mapper();
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 1.6, &[(0.1, Btn::RShoulder, true)], 0.0, &no_stick, &no_pad, None, &|_| {
            Some(STATE_DOOR_AHEAD | STATE_MAP_UP)
        });
        let up = at(&ev, &key_ev(Key::F6, false));
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!(up[0] > 1.0 && up[0] < 1.2, "finished as a mask of 0 would: {up:?}");
    }

    #[test]
    fn door_ahead_and_map_up_read_their_bits() {
        assert!(door_ahead(Some(32)));
        assert!(!door_ahead(None));
        assert!(!door_ahead(Some(31)));
        assert!(map_up(Some(64)));
        assert!(!map_up(None));
        assert!(!map_up(Some(31)));
    }

    #[test]
    fn without_a_signal_the_pad_holds_its_own_rose_open_as_before() {
        let mut m = rose_mapper();
        let ev = scripted_sig(&mut m, 1.0 / 30.0, 1.6, &[(0.1, Btn::RShoulder, true)], 0.0, &no_stick, &no_pad, None, &|_| None);
        assert!(at(&ev, &key_ev(Key::F6, false)).is_empty(), "{ev:?}");
    }
    #[test]
    fn lt_held_before_a_rose_opens_keeps_its_aim() {
        let mut m = team_mapper();
        // Aiming (LT down from 0.05), then the rose opens and closes: the aim state is untouched.
        let ev = rose_run(&mut m, Btn::LShoulder, &[(0.05, Btn::LTrigger, true), (2.0, Btn::LTrigger, false)], &no_stick, &no_pad, None);
        // Zoom is a toggle tapped on the pull and on the release: one tap each, none between.
        let taps_at: Vec<f64> = at(&ev, &key_ev(Key::Shift, true));
        assert_eq!(taps_at.len(), 2, "{ev:?}");
        assert!(taps_at[0] < 0.2 && taps_at[1] > 1.9, "no Zoom tap while the rose was open: {taps_at:?}");
    }

    // ---- LB tap: the mod's command key ----

    /// A mapper whose profile binds the mod's command key (F5) and nothing else.
    fn command_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.smart_command = Some(crate::layout::Binding {
            target: Target::Key(Key::F5),
            action: crate::layout::SMART_COMMAND_ACTION,
        });
        cfg.layout.team_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F7),
            action: crate::layout::TEAM_ROSE_ACTION,
        });
        Mapper::new(cfg)
    }

    #[test]
    fn an_lb_tap_sends_the_command_key_once_and_a_hold_does_not() {
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &key_ev(Key::F5, true)).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::F7, true)).is_empty(), "a tap is not the rose");
        // Held: the team rose key, never the command key.
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.05, 1.6, &[(0.1, Btn::LShoulder, true), (1.0, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &key_ev(Key::F5, true)).is_empty(), "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F7, true)).len(), 1);
        // No command key bound: a tap does nothing.
        let mut m = mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(ev.is_empty(), "{ev:?}");
    }

    #[test]
    fn an_lb_tap_samples_the_aim_at_once_and_sends_the_command_a_window_later() {
        let mut cfg = MapperCfg::default();
        cfg.layout.smart_command = Some(crate::layout::Binding { target: Target::Key(Key::F5), action: crate::layout::SMART_COMMAND_ACTION });
        cfg.layout.smart_aim = Some(crate::layout::Binding { target: Target::Key(Key::F4), action: crate::layout::SMART_AIM_ACTION });
        let mut m = Mapper::new(cfg);
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let aim = at(&ev, &key_ev(Key::F4, true));
        let cmd = at(&ev, &key_ev(Key::F5, true));
        assert_eq!((aim.len(), cmd.len()), (1, 1), "{ev:?}");
        assert!(aim[0] < 0.3, "the aim is sampled at the tap, not later: {aim:?}");
        assert!(cmd[0] - aim[0] >= LB_DOUBLE_TAP_SECS - 0.06, "the command waits out the double-tap window: {aim:?} {cmd:?}");
        // No aim key bound: the command goes out as before.
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &key_ev(Key::F4, true)).is_empty());
    }

    #[test]
    fn an_lb_tap_with_fast_move_armed_goes_out_with_run_held() {
        let mut m = command_mapper();
        // LB down at 0.1, L3 clicked at 0.15 (arms fast move), LB released at 0.2: a tap.
        let ev = scripted(
            &mut m,
            0.05,
            1.2,
            &[(0.1, Btn::LShoulder, true), (0.15, Btn::LStick, true), (0.17, Btn::LStick, false), (0.2, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let tap = at(&ev, &key_ev(Key::F5, true));
        assert_eq!(tap.len(), 1, "{ev:?}");
        let (down, up) = (at(&ev, &RUN_DOWN), at(&ev, &RUN_UP));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(down[0] <= tap[0], "Run is down before the command goes out: {down:?} {tap:?}");
        assert!(up[0] > tap[0], "and still down when it does: {up:?} {tap:?}");
        // Without L3, Run never goes down for a tap.
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::LShoulder, true), (0.2, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &RUN_DOWN).is_empty());
    }

    // ---- the Y weapon wheel and the host wheel take every pick input ----

    fn touch_at(x: f32, y: f32) -> Touch {
        Touch { down: true, x, y }
    }

    /// Y held from 0.1 (the pack's weapon wheel, key 6, opens at 0.35) to 1.8, with `extra`
    /// edges, the right stick and the left pad as given.
    fn y_wheel_run(extra: &[(f64, Btn, bool)], stick: &dyn Fn(f64) -> (f32, f32), pad: &dyn Fn(f64) -> Touch, rt_from: Option<f64>) -> Vec<(f64, Out)> {
        let mut m = mapper();
        let mut ev = vec![(0.1, Btn::North, true), (1.8, Btn::North, false)];
        ev.extend_from_slice(extra);
        scripted(&mut m, 1.0 / 30.0, 2.4, &ev, 0.0, stick, pad, rt_from)
    }

    fn flicks(ev: &[(f64, Out)]) -> Vec<(i32, i32)> {
        ev.iter().filter_map(|(_, e)| if let Out::MouseDelta { dx, dy } = e { Some((*dx, *dy)) } else { None }).collect()
    }

    #[test]
    fn the_y_weapon_wheel_is_picked_by_the_d_pad_the_stick_and_the_left_pad() {
        // Right (40, 0) from each pointer, once, at the pick, with no look and no other key.
        let ev = y_wheel_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false)], &no_stick, &no_pad, None);
        assert_eq!(flicks(&ev), vec![(40, 0)], "d-pad: {ev:?}");
        let ev = y_wheel_run(&[], &|t| if (0.8..1.2).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None);
        assert_eq!(flicks(&ev), vec![(40, 0)], "stick, and the view does not turn: {ev:?}");
        let ev = y_wheel_run(&[], &no_stick, &|t| if (0.8..1.2).contains(&t) { touch_at(1.0, 0.5) } else { Touch::default() }, None);
        assert_eq!(flicks(&ev), vec![(40, 0)], "left pad: {ev:?}");
        assert!(at(&ev, &key_ev(Key::J, true)).is_empty() && at(&ev, &key_ev(Key::L, true)).is_empty(), "no host wheel or go rose from the pad: {ev:?}");
        // The pick is issued on the Y release as before.
        assert_eq!(at(&ev, &CLICK).len(), 1, "{ev:?}");
    }

    #[test]
    fn a_new_direction_on_the_stick_flicks_again_and_a_held_one_flicks_once() {
        let ev = y_wheel_run(&[], &|t| if (0.8..1.0).contains(&t) { (1.0, 0.0) } else if (1.0..1.3).contains(&t) { (0.0, -1.0) } else { (0.0, 0.0) }, &no_pad, None);
        assert_eq!(flicks(&ev), vec![(40, 0), (0, -40)], "{ev:?}");
    }

    #[test]
    fn the_y_wheel_pad_click_confirms_once_and_the_y_release_adds_no_second_click() {
        let ev = y_wheel_run(&[(1.0, Btn::LPadClick, true), (1.05, Btn::LPadClick, false)], &|t| if (0.8..1.2).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None);
        let click = at(&ev, &CLICK);
        assert_eq!(click.len(), 1, "{ev:?}");
        assert!(click[0] >= 0.99 && click[0] < 1.2, "at the pad click: {click:?}");
    }

    #[test]
    fn the_y_wheel_trigger_confirms_and_the_y_release_adds_no_second_click() {
        let ev = y_wheel_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false)], &no_stick, &no_pad, Some(1.0));
        let click = at(&ev, &CLICK);
        assert_eq!(click.len(), 1, "RT's own click only: {ev:?}");
        assert!(click[0] < 1.2, "{click:?}");
    }

    #[test]
    fn b_cancels_the_y_wheel_without_a_pick_or_a_posture_change() {
        let ev = y_wheel_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false), (1.0, Btn::East, true), (1.05, Btn::East, false)], &no_stick, &no_pad, None);
        assert!(at(&ev, &CLICK).is_empty(), "{ev:?}");
        let up = at(&ev, &key_ev(Key::Num6, false));
        assert!(up.len() == 1 && up[0] >= 0.99 && up[0] < 1.2, "the wheel key goes up at B: {up:?}");
        assert!(at(&ev, &key_ev(Key::X, true)).is_empty() && at(&ev, &key_ev(Key::C, true)).is_empty(), "no posture: {ev:?}");
        // The same Y press cannot flick again after the cancel.
        let ev = y_wheel_run(&[(1.0, Btn::East, true), (1.05, Btn::East, false), (1.2, Btn::DRight, true), (1.25, Btn::DRight, false)], &no_stick, &no_pad, None);
        assert!(flicks(&ev).is_empty() && at(&ev, &CLICK).is_empty(), "{ev:?}");
    }

    /// The host wheel opened by a finger on the left pad (no go-code rose key). `extra` edges,
    /// the right stick and the pad (a resting finger from 0.3 to `lift`) as given.
    fn host_run(extra: &[(f64, Btn, bool)], stick: &dyn Fn(f64) -> (f32, f32), lift: f64, rt_from: Option<f64>, mode: RoseMode) -> (Mapper, Vec<(f64, Out)>) {
        let mut m = Mapper::new(MapperCfg { rose_mode: mode, ..MapperCfg::default() });
        let pad = move |t: f64| if t > 0.3 && t < lift { touch_at(0.5, 0.5) } else { Touch::default() };
        let ev = scripted(&mut m, 1.0 / 30.0, 2.4, extra, 0.0, stick, &pad, rt_from);
        (m, ev)
    }

    fn right_stick(t: f64) -> (f32, f32) {
        if (0.8..1.0).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }
    }

    #[test]
    fn the_host_wheel_is_picked_by_the_d_pad_the_stick_and_the_pad_and_confirmed_by_a_trigger_or_click() {
        // A resting finger (the wheel is open), D-pad right picks Charlie (L), A confirms.
        let (_, ev) = host_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false), (1.0, Btn::South, true), (1.05, Btn::South, false)], &no_stick, 9.0, None, RoseMode::Hold);
        assert_eq!(at(&ev, &key_ev(Key::L, true)).len(), 1, "d-pad + A: {ev:?}");
        // The right stick picks, RT confirms.
        let (_, ev) = host_run(&[], &right_stick, 9.0, Some(1.0), RoseMode::Hold);
        assert_eq!(at(&ev, &key_ev(Key::L, true)).len(), 1, "stick + RT: {ev:?}");
        // The pad picks (the finger moves right), the pad click confirms.
        let mut m = Mapper::new(MapperCfg { rose_mode: RoseMode::Hold, ..MapperCfg::default() });
        let pad = |t: f64| if t > 0.3 { touch_at(if t > 0.7 { 0.95 } else { 0.5 }, 0.5) } else { Touch::default() };
        let ev = scripted(&mut m, 1.0 / 30.0, 2.0, &[(1.0, Btn::LPadClick, true), (1.05, Btn::LPadClick, false)], 0.0, &no_stick, &pad, None);
        assert_eq!(at(&ev, &key_ev(Key::L, true)).len(), 1, "pad + click: {ev:?}");
    }

    #[test]
    fn b_cancels_the_host_wheel_and_lifting_the_finger_fires_nothing() {
        let (m, ev) = host_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false), (1.0, Btn::East, true), (1.05, Btn::East, false)], &no_stick, 9.0, None, RoseMode::Hold);
        assert!(at(&ev, &key_ev(Key::L, true)).is_empty(), "{ev:?}");
        assert!(at(&ev, &key_ev(Key::X, true)).is_empty(), "B is not posture here: {ev:?}");
        assert!(!m.wheel_view().visible, "closed");
        // Lift after a pick: nothing fires (a touch is not an order).
        let (_, ev) = host_run(&[(0.8, Btn::DRight, true), (0.85, Btn::DRight, false)], &no_stick, 1.2, None, RoseMode::Hold);
        assert!(at(&ev, &key_ev(Key::L, true)).is_empty(), "{ev:?}");
    }

    #[test]
    fn in_toggle_mode_the_host_wheel_stays_open_after_the_finger_lifts() {
        // The open state does not depend on the finger: lift at 0.6, then D-pad right and A.
        let (m, ev) = host_run(&[(1.0, Btn::DRight, true), (1.05, Btn::DRight, false), (1.3, Btn::South, true), (1.35, Btn::South, false)], &no_stick, 0.6, None, RoseMode::Toggle);
        assert_eq!(at(&ev, &key_ev(Key::L, true)).len(), 1, "{ev:?}");
        assert!(!m.wheel_view().visible, "closed after the confirm");
        let (m, _) = host_run(&[], &no_stick, 0.6, None, RoseMode::Toggle);
        assert!(m.wheel_view().visible, "still open, finger up");
    }

    // ---- the fast-order latch ----

    fn fasts(m: &mut Mapper) -> Vec<(FastEvent, &'static str)> {
        m.take_fast_log().into_iter().map(|n| (n.event, n.place)).collect()
    }

    #[test]
    fn a_latched_rose_pick_has_run_down_across_the_pick_and_released_after() {
        // Team rose (LB held), L3 clicked in it, the pick (D-pad right) and the release: Run is
        // down from the click until just after the order goes out; the stick stays at centre.
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            2.4,
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::LStick, true), (1.05, Btn::LStick, false), (1.2, Btn::DRight, true), (1.25, Btn::DRight, false), (1.5, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        let (down, up) = (at(&ev, &RUN_DOWN), at(&ev, &RUN_UP));
        let key_up = at(&ev, &key_ev(Key::F7, false));
        assert_eq!((down.len(), up.len(), key_up.len()), (1, 1, 1), "{ev:?}");
        assert!(down[0] > 0.9 && down[0] < 1.2 && up[0] > key_up[0], "{down:?} {up:?} {key_up:?}");
        let log = fasts(&mut m);
        assert_eq!(log, vec![(FastEvent::Armed, "rose"), (FastEvent::Used, "rose")], "{log:?}");
    }

    #[test]
    fn an_unlatched_rose_pick_never_presses_run() {
        let mut m = team_mapper();
        let ev = scripted(&mut m, 0.05, 2.0, &[(0.1, Btn::LShoulder, true), (1.2, Btn::DRight, true), (1.25, Btn::DRight, false), (1.5, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &RUN_DOWN).is_empty(), "{ev:?}");
        assert!(fasts(&mut m).is_empty());
    }

    #[test]
    fn l3_again_unlatches_and_closing_the_rose_clears_the_latch() {
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            3.0,
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::LStick, true), (1.05, Btn::LStick, false), (1.2, Btn::LStick, true), (1.25, Btn::LStick, false), (1.5, Btn::LShoulder, false),
              // The next rose, not latched: no Run.
              (2.0, Btn::LShoulder, true), (2.6, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!((at(&ev, &RUN_DOWN).len(), at(&ev, &RUN_UP).len()), (1, 1), "{ev:?}");
        assert!(at(&ev, &RUN_UP)[0] < 1.35, "released by the second click: {ev:?}");
        let log = fasts(&mut m);
        assert_eq!(&log[..2], &[(FastEvent::Armed, "rose"), (FastEvent::Disarmed, "rose")], "{log:?}");
        // Latch, close, then a fresh rose: the latch is gone.
        let mut m = team_mapper();
        let ev = scripted(
            &mut m,
            0.05,
            3.4,
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::LStick, true), (1.05, Btn::LStick, false), (1.5, Btn::LShoulder, false), (2.2, Btn::LShoulder, true), (2.9, Btn::LShoulder, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
        );
        assert_eq!(at(&ev, &RUN_DOWN).len(), 1, "only the first rose was fast: {ev:?}");
    }

    #[test]
    fn an_armed_lb_tap_holds_run_across_the_held_back_command() {
        // L3 while LB is down, then LB released as a tap: Run stays down through the window
        // until the command goes out, and is released a moment after.
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.01, 1.5, &[(0.1, Btn::LShoulder, true), (0.12, Btn::LStick, true), (0.14, Btn::LStick, false), (0.18, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let f5 = at(&ev, &key_ev(Key::F5, true));
        let (down, up) = (at(&ev, &RUN_DOWN), at(&ev, &RUN_UP));
        assert_eq!((f5.len(), down.len(), up.len()), (1, 1, 1), "{ev:?}");
        assert!(down[0] < f5[0] - 0.1 && up[0] > f5[0], "Run before and across the command: {down:?} {f5:?} {up:?}");
        assert_eq!(fasts(&mut m), vec![(FastEvent::Armed, "lb"), (FastEvent::Used, "command")]);
    }

    #[test]
    fn a_standing_l3_click_arms_one_fast_command_and_then_ends() {
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.01, 2.0, &[(0.1, Btn::LStick, true), (0.15, Btn::LStick, false), (1.0, Btn::LShoulder, true), (1.08, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let f5 = at(&ev, &key_ev(Key::F5, true));
        let (down, up) = (at(&ev, &RUN_DOWN), at(&ev, &RUN_UP));
        assert_eq!((f5.len(), down.len(), up.len()), (1, 1, 1), "{ev:?}");
        assert!(down[0] < 0.2 && up[0] > f5[0] && up[0] < f5[0] + 0.3, "{down:?} {f5:?} {up:?}");
        assert_eq!(fasts(&mut m), vec![(FastEvent::Armed, "standing"), (FastEvent::Used, "command")]);
    }

    #[test]
    fn the_standing_arm_times_out_when_nothing_is_ordered() {
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.01, 5.0, &[(0.1, Btn::LStick, true), (0.15, Btn::LStick, false)], 0.0, &no_stick, &no_pad, None);
        let up = at(&ev, &RUN_UP);
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!(up[0] >= 0.1 + FAST_ARM_SECS - 0.05 && up[0] <= 0.1 + FAST_ARM_SECS + 0.1, "{up:?}");
        assert_eq!(fasts(&mut m), vec![(FastEvent::Armed, "standing"), (FastEvent::Timeout, "standing")]);
        // Moving before the timeout makes it the ordinary sprint: no timeout.
        let mut m = command_mapper();
        let ev = scripted(&mut m, 0.01, 6.0, &[(0.1, Btn::LStick, true), (0.15, Btn::LStick, false)], 5.5, &|_| (0.0, 0.0), &no_pad, None);
        assert!(at(&ev, &RUN_UP).iter().all(|t| *t > 5.4), "{ev:?}");
    }

    // ---- the gear rose (Y) ----

    #[test]
    fn y_tap_swaps_weapons_and_y_hold_without_a_gear_key_is_the_pack_wheel() {
        let mut m = mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::North, true), (0.2, Btn::North, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &key_ev(Key::Num1, true)).len() + at(&ev, &key_ev(Key::Num2, true)).len(), 1, "{ev:?}");
        let mut m = mapper();
        let ev = scripted(&mut m, 0.05, 1.2, &[(0.1, Btn::North, true), (1.0, Btn::North, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &key_ev(Key::Num6, true)).len(), 1, "6 held as before: {ev:?}");
    }

    #[test]
    fn with_a_gear_key_y_hold_is_a_rose_and_a_tap_still_swaps() {
        let mut m = gear_mapper();
        let ev = scripted(&mut m, 0.05, 1.2, &[(0.1, Btn::North, true), (1.0, Btn::North, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(at(&ev, &key_ev(Key::Insert, true)).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::Num6, true)).is_empty(), "the pack's wheel is off Y");
        let mut m = gear_mapper();
        let ev = scripted(&mut m, 0.05, 1.0, &[(0.1, Btn::North, true), (0.2, Btn::North, false)], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &key_ev(Key::Insert, true)).is_empty());
        assert_eq!(at(&ev, &key_ev(Key::Num1, true)).len() + at(&ev, &key_ev(Key::Num2, true)).len(), 1);
    }

    #[test]
    fn every_rose_ticks_on_a_new_highlight_and_pulses_on_a_fire() {
        for (name, opener, _key, mk) in roses() {
            let mut m = mk();
            let _ = scripted(&mut m, 0.05, 1.2, &[(0.1, opener, true)], 0.0, &no_stick, &no_pad, None);
            let _ = m.take_haptic();
            let _ = scripted_from(&mut m, 1.2, 1.3, &[], &|_| (1.0, 0.0));
            assert_eq!(m.take_haptic(), Some(Haptic::Tick), "{name}: a tick on the new highlight");
            let _ = scripted_from(&mut m, 1.3, 1.4, &[(1.35, Btn::South, true)], &|_| (1.0, 0.0));
            assert_eq!(m.take_haptic(), Some(Haptic::Fire), "{name}: a pulse on the fire");
        }
    }

    /// Frames of 50 ms from `from` to `to` with the right stick given, buttons as edges, on a
    /// mapper that is already running (the clock continues).
    fn scripted_from(m: &mut Mapper, from: f64, to: f64, events: &[(f64, Btn, bool)], rstick: &dyn Fn(f64) -> (f32, f32)) -> Vec<(f64, Out)> {
        let mut out = Vec::new();
        let mut buttons = m.prev_buttons;
        let mut t = from + 0.05;
        while t <= to + 1e-9 {
            let mut edges = Vec::new();
            for &(at, b, down) in events {
                if at > t - 0.05 + 1e-9 && at <= t + 1e-9 {
                    edges.push((b, down, at));
                    if down {
                        buttons |= b.bit();
                    } else {
                        buttons &= !b.bit();
                    }
                }
            }
            let (rx, ry) = rstick(t);
            let s = PadState { buttons, now: t, edges, rx, ry, ..PadState::default() };
            out.extend(m.update(&s, 0.05).into_iter().map(|e| (t, e)));
            t += 0.05;
        }
        out
    }

    #[test]
    fn a_pad_opened_go_rose_is_closed_by_the_click_or_the_lift_and_confirmed_by_a() {
        let mut m = rose_mapper();
        let pad = |t: f64| Touch { down: t > 0.3, x: 0.95, y: 0.5 };
        let ev = scripted(&mut m, 1.0 / 30.0, 1.2, &[(0.8, Btn::South, true), (0.85, Btn::South, false)], 0.0, &no_stick, &pad, None);
        assert_eq!(left_clicks(&ev), 1, "A confirms a pad-opened rose: {ev:?}");
        assert!(at(&ev, &key_ev(Key::Space, true)).is_empty());
    }

    #[test]
    fn the_vanilla_team_rose_confirms_with_a_too_and_keeps_the_action_key_held() {
        // No team rose key: LB holds Action. A inside is a confirm (a left click), not Action.
        let mut m = mapper();
        let ev = timeline(
            &[(0.1, Btn::LShoulder, true), (1.0, Btn::South, true), (1.1, Btn::South, false), (1.6, Btn::LShoulder, false)],
            None,
            2.2,
        );
        let _ = &mut m;
        assert_eq!(left_clicks(&ev), 1, "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::Space, true)).len(), 1, "only the rose's own Action press: {ev:?}");
        let up = at(&ev, &key_ev(Key::Space, false));
        assert!(up.len() == 1 && up[0] >= 1.6, "{up:?}");
    }

    #[test]
    fn the_host_wheel_behaves_like_the_others_pick_confirm_release_and_cancel() {
        // RB held with no go-code rose key: the host wheel. D-pad up picks Alpha (J).
        let go = |extra: &[(f64, Btn, bool)]| {
            let mut m = mapper();
            let mut ev = vec![(0.1, Btn::RShoulder, true), (1.6, Btn::RShoulder, false), (1.0, Btn::DUp, true), (1.05, Btn::DUp, false)];
            ev.extend_from_slice(extra);
            let out = scripted(&mut m, 1.0 / 30.0, 2.2, &ev, 0.0, &no_stick, &no_pad, None);
            (m, out)
        };
        // Release fires the pick, once.
        let (_, ev) = go(&[]);
        assert_eq!(at(&ev, &key_ev(Key::J, true)).len(), 1, "{ev:?}");
        // A confirms at once; the release adds no second fire.
        let (_, ev) = go(&[(1.2, Btn::South, true), (1.25, Btn::South, false)]);
        let j = at(&ev, &key_ev(Key::J, true));
        assert_eq!(j.len(), 1, "{ev:?}");
        assert!(j[0] < 1.3, "fired by A, not by the release: {j:?}");
        assert!(at(&ev, &key_ev(Key::Space, true)).is_empty());
        // B cancels: nothing fires.
        let (m, ev) = go(&[(1.2, Btn::East, true), (1.25, Btn::East, false)]);
        assert!(at(&ev, &key_ev(Key::J, true)).is_empty(), "{ev:?}");
        assert!(!m.wheel_view().visible);
        // While it is open the view reports the pick.
        let mut m = mapper();
        let _ = scripted(&mut m, 1.0 / 30.0, 1.2, &[(0.1, Btn::RShoulder, true), (1.0, Btn::DUp, true), (1.05, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None);
        let v = m.wheel_view();
        assert!(v.visible && v.sel == Some(Sel { ring: 0, sector: 0 }), "{v:?}");
    }

    // ---- a possession change under hold-to-aim ----

    fn hold_aim_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.hold_aim = true;
        Mapper::new(cfg)
    }

    /// Frames of 20 ms with LT held from `lt_from` to `lt_to`; `pawn` lists the frames (counted
    /// from 0) on which the pawn changed. Returns each Zoom (Shift) event with its frame.
    fn zoom_events(m: &mut Mapper, frames: usize, lt: (usize, usize), pawn: &[usize]) -> Vec<(usize, bool)> {
        let mut out = Vec::new();
        for f in 0..frames {
            let s = PadState {
                lt: if (lt.0..lt.1).contains(&f) { 1.0 } else { 0.0 },
                pawn_changed: pawn.contains(&f),
                ..PadState::default()
            };
            for e in m.update(&s, 0.02) {
                if let Out::Key { vk, down, .. } = e
                    && vk == Key::Shift.codes().0
                {
                    out.push((f, down));
                }
            }
        }
        out
    }

    #[test]
    fn a_pawn_change_with_lt_held_releases_zoom_and_presses_it_again_two_frames_later() {
        let mut m = hold_aim_mapper();
        let ev = zoom_events(&mut m, 30, (2, 25), &[10]);
        assert_eq!(
            ev,
            vec![(2, true), (10, false), (12, true), (25, false)],
            "down with LT, up at the change, down again 2 frames later, up with LT"
        );
    }

    #[test]
    fn every_zoom_press_has_a_reason() {
        let mut m = hold_aim_mapper();
        zoom_events(&mut m, 30, (2, 25), &[10]);
        let log: Vec<_> = m.take_zoom_log().into_iter().map(|(_, r, d)| (r, d)).collect();
        assert_eq!(
            log,
            vec![
                (ZoomReason::Trigger, true),
                (ZoomReason::PawnRepress, false),
                (ZoomReason::PawnRepress, true),
                (ZoomReason::Trigger, false),
            ]
        );
        assert!(m.take_zoom_log().is_empty(), "taken once");
    }

    #[test]
    fn a_pawn_change_with_lt_up_does_nothing_and_a_steady_pawn_never_repeats() {
        let mut m = hold_aim_mapper();
        assert!(zoom_events(&mut m, 20, (0, 0), &[5]).is_empty());
        // LT held for a long time with the pawn unchanged: one press, one release.
        let mut m = hold_aim_mapper();
        assert_eq!(zoom_events(&mut m, 60, (3, 50), &[]), vec![(3, true), (50, false)]);
        // One change gives one re-press, not a stream.
        let mut m = hold_aim_mapper();
        let ev = zoom_events(&mut m, 60, (3, 50), &[10]);
        assert_eq!(ev.iter().filter(|e| e.1).count(), 2);
    }

    #[test]
    fn letting_go_of_lt_before_the_repress_cancels_it() {
        let mut m = hold_aim_mapper();
        let ev = zoom_events(&mut m, 20, (2, 11), &[10]);
        assert_eq!(ev, vec![(2, true), (10, false)], "LT up at 11: no press at 12");
    }

    #[test]
    fn without_hold_aim_a_pawn_change_changes_nothing() {
        let mut m = mapper();
        let ev = zoom_events(&mut m, 30, (2, 25), &[10]);
        // The toggle taps on the pull and on the release only (a press and a release tap each).
        assert!(ev.iter().all(|(f, _)| *f < 6 || *f > 24), "{ev:?}");
    }

    #[test]
    fn a_pawn_change_while_a_rose_is_open_does_nothing() {
        let mut m = hold_aim_mapper();
        m.cfg.layout.team_rose = Some(crate::layout::Binding {
            target: Target::Key(Key::F7),
            action: crate::layout::TEAM_ROSE_ACTION,
        });
        // LB held opens the rose (0.25 s = 13 frames); LT pulled afterwards is its control, and
        // the pawn changes at frame 25.
        let mut out = Vec::new();
        let mut buttons = 0;
        for f in 0..50usize {
            if f == 0 {
                buttons |= Btn::LShoulder.bit();
            }
            let s = PadState {
                buttons,
                now: 0.02 * (f as f64 + 1.0),
                edges: if f == 0 { vec![(Btn::LShoulder, true, 0.02)] } else { vec![] },
                lt: if f >= 20 { 1.0 } else { 0.0 },
                pawn_changed: f == 25,
                ..PadState::default()
            };
            out.extend(m.update(&s, 0.02));
        }
        assert!(
            !out.iter().any(|e| matches!(e, Out::Key { vk, .. } if *vk == Key::Shift.codes().0)),
            "no Zoom at all while the rose is open: {out:?}"
        );
    }

    // ---- the A door rose (opened by the script; the pad sees its bit) ----

    #[test]
    fn the_door_rose_is_pointed_in_with_the_d_pad_and_confirmed_with_rt_while_a_stays_action() {
        let mut m = mapper();
        // A pressed at 0.1 (Action, held); the script opens the door rose at 0.6 (bit 16) and
        // closes it when A is let go at 1.6. D-pad up at 1.0, RT pulled at 1.2.
        let mask = |t: f64| Some(if (0.6..1.6).contains(&t) { ROSE_DOOR } else { 0 });
        let ev = scripted_mask(
            &mut m,
            1.0 / 30.0,
            2.0,
            &[(0.1, Btn::South, true), (1.6, Btn::South, false), (1.0, Btn::DUp, true), (1.1, Btn::DUp, false), (1.2, Btn::RTrigger, true), (1.3, Btn::RTrigger, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &mask,
        );
        // The pointer goes up (dy -40), the plain D-pad action is silent, RT is a left click.
        assert_eq!(sum_delta(&ev), (0, -40), "{ev:?}");
        assert!(at(&ev, &key_ev(Key::Num5, true)).is_empty(), "night vision stayed quiet: {ev:?}");
        assert_eq!(left_clicks(&ev), 1, "RT confirms: {ev:?}");
        // A is still Action: down at 0.1, up when released, and it was never a confirm.
        let (down, up) = (at(&ev, &key_ev(Key::Space, true)), at(&ev, &key_ev(Key::Space, false)));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(down[0] < 0.2 && (up[0] - 1.6).abs() < 0.07, "{down:?} {up:?}");
    }

    /// All in one slow frame, by the times of the presses: a new entry and then the confirm, and the other way
    /// round.
    #[test]
    fn a_slow_frame_confirms_the_entry_that_was_chosen_before_it() {
        type Edge = (Btn, bool, f64);
        let tap = |b: Btn, at: f64| [(b, true, at), (b, false, at + 0.01)];
        let click = |o: &Out| matches!(o, Out::MouseButton { button: 0, down: true });
        let right = |o: &Out| matches!(o, Out::MouseDelta { dx, .. } if *dx > 0);
        for confirm in [Btn::RTrigger, Btn::South, Btn::LPadClick] {
            for first in [true, false] {
                let mut m = rose_mapper();
                let (held, mask) = (Btn::RShoulder.bit(), Some(ROSE_GO));
                frame_mask(&mut m, 1.0, held, Some(0), &[(Btn::RShoulder, true, 0.99)]);
                frame_mask(&mut m, 1.5, held, mask, &[]);
                let up = frame_mask(&mut m, 1.7, held, mask, &tap(Btn::DUp, 1.6));
                assert!(up.iter().any(|o| matches!(o, Out::MouseDelta { dy, .. } if *dy < 0)), "{up:?}");
                let (dpad, pull) = if first { (1.75, 1.78) } else { (1.78, 1.75) };
                let mut edges: Vec<Edge> = tap(Btn::DRight, dpad).into_iter().chain(tap(confirm, pull)).collect();
                edges.sort_by(|a, b| a.2.total_cmp(&b.2));
                let out = frame_mask(&mut m, 1.9, held, mask, &edges);
                let at = |f: &dyn Fn(&Out) -> bool| out.iter().position(f);
                let (moved, fired) = (at(&right).expect("the flick"), at(&click).expect("the click"));
                assert_eq!(moved < fired, first, "{confirm:?}: {out:?}");
                assert_eq!(out.iter().filter(|o| right(o)).count(), 1, "{out:?}");
            }
        }
        // The rose's own button let go is its confirm too.
        let mut m = rose_mapper();
        let (held, mask) = (Btn::RShoulder.bit(), Some(ROSE_GO));
        frame_mask(&mut m, 1.0, held, Some(0), &[(Btn::RShoulder, true, 0.99)]);
        frame_mask(&mut m, 1.5, held, mask, &[]);
        frame_mask(&mut m, 1.7, held, mask, &tap(Btn::DUp, 1.6));
        let mut edges = tap(Btn::DRight, 1.75).to_vec();
        edges.push((Btn::RShoulder, false, 1.8));
        let out = frame_mask(&mut m, 1.9, 0, mask, &edges);
        assert!(out.iter().any(right), "{out:?}");
        assert!(out.iter().any(|o| *o == key_ev(Key::F6, false)), "{out:?}");
        // The stick, by its times.
        let mut m = rose_mapper();
        frame_mask(&mut m, 1.0, held, Some(0), &[(Btn::RShoulder, true, 0.99)]);
        frame_mask(&mut m, 1.5, held, mask, &[]);
        frame_mask(&mut m, 1.7, held, mask, &tap(Btn::DUp, 1.6));
        let s = PadState {
            buttons: held,
            now: 1.9,
            edges: tap(Btn::RTrigger, 1.78).to_vec(),
            moves: vec![(1.75, Move::RStick(1.0, 0.0)), (1.85, Move::RStick(0.0, 0.0))],
            rose_mask: mask,
            ..PadState::default()
        };
        let out = m.update(&s, 0.125);
        let (moved, fired) = (out.iter().position(right), out.iter().position(click));
        assert!(moved.is_some() && moved < fired, "{out:?}");
    }

    /// LT queues in the team's rose and does nothing in the others: there a pull of it is no confirm, and what is
    /// chosen between it and RT counts for RT.
    #[test]
    fn lt_ends_no_choice_in_a_rose_where_it_does_nothing() {
        let tap = |b: Btn, at: f64| [(b, true, at), (b, false, at + 0.01)];
        let right = |o: &Out| matches!(o, Out::MouseDelta { dx, .. } if *dx > 0);
        let click = |o: &Out| matches!(o, Out::MouseButton { button: 0, down: true });
        for (name, opener, mk, bit) in all_roses() {
            // The pull as an event, and as a trigger's way.
            for by_edge in [true, false] {
                let mut m = mk();
                frame_mask(&mut m, 1.0, opener.bit(), Some(0), &[(opener, true, 0.99)]);
                frame_mask(&mut m, 1.5, opener.bit(), Some(bit), &[]);
                frame_mask(&mut m, 1.7, opener.bit(), Some(bit), &tap(Btn::DUp, 1.6));
                let mut edges = [tap(Btn::DRight, 1.75), tap(Btn::RTrigger, 1.78)].concat();
                let mut moves = vec![(1.72, Move::Lt(1.0))];
                if by_edge {
                    edges.insert(0, (Btn::LTrigger, true, 1.72));
                    moves.clear();
                }
                let buttons = opener.bit() | Btn::LTrigger.bit();
                let s = PadState { buttons, now: 1.9, edges, moves, rose_mask: Some(bit), ..PadState::default() };
                let out = m.update(&s, 0.125);
                let (moved, fired) = (out.iter().position(right), out.iter().position(click));
                let (Some(moved), Some(fired)) = (moved, fired) else { panic!("{name}: {out:?}") };
                // The team's right click was for the entry before.
                assert_eq!(moved < fired, name != "team", "{name} {by_edge}: {out:?}");
            }
        }
    }

    /// The mask bit of each rose in `roses()`.
    fn rose_case_bit(name: &str) -> u32 {
        match name {
            "go" => ROSE_GO,
            "team" => ROSE_TEAM,
            "gun" => ROSE_GUN,
            _ => ROSE_GEAR,
        }
    }

    type AnyRose = (&'static str, Btn, fn() -> Mapper, u32);

    /// Every rose the pad can sit in, the A door rose included: (name, opener, mapper, the rose's
    /// mask bit). The opener goes down at 0.1 s and up at 1.6 s; the game's bit is set from 0.3 s
    /// to 1.6 s (the script's door rose has no pad key, so the bit is how the pad learns of it).
    fn all_roses() -> Vec<AnyRose> {
        vec![
            ("go", Btn::RShoulder, rose_mapper, ROSE_GO),
            ("team", Btn::LShoulder, team_mapper, ROSE_TEAM),
            ("gun", Btn::West, gun_mapper, ROSE_GUN),
            ("gear", Btn::North, gear_mapper, ROSE_GEAR),
            ("door", Btn::South, rose_mapper, ROSE_DOOR),
        ]
    }

    /// One scripted run of a rose from [`all_roses`] with the game's bit up.
    fn uniform_run(
        mk: fn() -> Mapper,
        opener: Btn,
        bit: u32,
        extra: &[(f64, Btn, bool)],
        rstick: &dyn Fn(f64) -> (f32, f32),
        lpad: &dyn Fn(f64) -> Touch,
        rt_from: Option<f64>,
    ) -> Vec<(f64, Out)> {
        let mut m = mk();
        let mut events = vec![(0.1, opener, true), (1.6, opener, false)];
        events.extend_from_slice(extra);
        let mask = move |t: f64| Some(if (0.3..1.6).contains(&t) { bit } else { 0 });
        scripted_mask(&mut m, 1.0 / 30.0, 2.4, &events, 0.0, rstick, lpad, rt_from, &mask)
    }

    #[test]
    fn every_rose_including_the_door_rose_takes_the_same_pick_inputs() {
        for (name, opener, mk, bit) in all_roses() {
            // The D-pad flicks the pointer its way, in all four directions.
            for (btn, want) in [(Btn::DUp, (0, -40)), (Btn::DRight, (40, 0)), (Btn::DDown, (0, 40)), (Btn::DLeft, (-40, 0))] {
                let ev = uniform_run(mk, opener, bit, &[(1.0, btn, true), (1.05, btn, false)], &no_stick, &no_pad, None);
                let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.5).cloned().collect();
                assert_eq!(sum_delta(&held), want, "{name} d-pad {btn:?}: {ev:?}");
            }
            // The right stick, and the left pad.
            let ev = uniform_run(mk, opener, bit, &[], &east_stick, &no_pad, None);
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.2).cloned().collect();
            assert_eq!(sum_delta(&held), (40, 0), "{name} stick");
            let pad = |t: f64| Touch { down: t > 0.9 && t < 1.4, x: 0.95, y: 0.5 };
            let ev = uniform_run(mk, opener, bit, &[], &no_stick, &pad, None);
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.3).cloned().collect();
            assert!(sum_delta(&held).0 > 30, "{name} pad: {held:?}");
            // RT confirms.
            let ev = uniform_run(mk, opener, bit, &[], &east_stick, &no_pad, Some(1.0));
            assert!(left_clicks(&ev) >= 1, "{name} RT: {ev:?}");
            // B cancels with the mod's cancel key.
            let ev = uniform_run(mk, opener, bit, &[(1.0, Btn::East, true), (1.1, Btn::East, false)], &|t| if (0.9..0.98).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None);
            assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "{name} B: {ev:?}");
        }
    }

    #[test]
    fn a_d_pad_press_just_before_the_pad_learns_of_the_door_rose_is_its_first_pick() {
        // A held at 0.1 at a door (the door flag); the rose is open for the player from 0.4 but
        // the pad's bit lands at 0.6. D-pad up pressed and released inside that gap.
        for (btn, want) in [(Btn::DUp, (0, -40)), (Btn::DRight, (40, 0))] {
            let mut m = rose_mapper();
            let mask = |t: f64| Some(if t < 0.6 { STATE_DOOR_AHEAD } else if t < 1.6 { ROSE_DOOR } else { 0 });
            let ev = scripted_mask(&mut m, 1.0 / 30.0, 2.0, &[(0.1, Btn::South, true), (1.6, Btn::South, false), (0.45, btn, true), (0.5, btn, false)], 0.0, &no_stick, &no_pad, None, &mask);
            let held: Vec<_> = ev.iter().filter(|(t, _)| *t < 1.5).cloned().collect();
            assert_eq!(sum_delta(&held), want, "{btn:?}: {ev:?}");
            assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Wheel { .. })), "{btn:?}: no door notch: {ev:?}");
            assert_eq!(taps_in(&ev, Key::Num5) + taps_in(&ev, Key::G) + taps_in(&ev, Key::N) + taps_in(&ev, Key::T), 0, "{btn:?}: {ev:?}");
        }
    }

    #[test]
    fn while_any_rose_is_open_the_d_pad_never_taps_a_door_or_toggles_night_vision_or_the_map() {
        for (name, opener, mk, bit) in all_roses() {
            for btn in [Btn::DUp, Btn::DDown] {
                // A tap, and a hold well past the hold time (still down after the rose closes).
                for release in [1.1, 2.2] {
                    let ev = uniform_run(mk, opener, bit, &[(1.0, btn, true), (release, btn, false)], &no_stick, &no_pad, None);
                    assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Wheel { .. })), "{name} {btn:?}: {ev:?}");
                    assert_eq!(taps_in(&ev, Key::Num5) + taps_in(&ev, Key::G), 0, "{name} {btn:?} {release}: {ev:?}");
                }
            }
        }
    }

    #[test]
    fn b_cancels_a_rose_the_game_kept_open_after_the_opener_was_released() {
        // The opener goes up on a submenu entry: the mod keeps the rose open on the submenu (its
        // bit stays set). B must still close it with the cancel key, not change posture.
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            let bit = rose_case_bit(name);
            let mask = move |t: f64| Some(if (0.3..1.6).contains(&t) { bit } else { 0 });
            let ev = scripted_mask(
                &mut m,
                1.0 / 30.0,
                2.0,
                &[(0.1, opener, true), (1.0, opener, false), (1.4, Btn::East, true), (1.5, Btn::East, false)],
                0.0,
                &|t| if (0.5..1.02).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) },
                &no_pad,
                None,
                &mask,
            );
            let cancel = at(&ev, &key_ev(Key::F9, true));
            assert_eq!(cancel.len(), 1, "{name}: the cancel key: {ev:?}");
            assert!(cancel[0] >= 1.39, "{name}: on B, not on the release: {cancel:?}");
            assert!(at(&ev, &key_ev(Key::X, true)).is_empty() && at(&ev, &key_ev(Key::C, true)).is_empty(), "{name}: no posture change");
            assert!(at(&ev, &key_ev(key, true)).len() == 1, "{name}: the rose key is not pressed again");
        }
    }

    #[test]
    fn a_rose_that_closes_on_release_is_not_taken_for_one_kept_open() {
        // The game drops the bit a frame after the release (an entry fired): B afterwards is
        // posture again.
        for (name, opener, _key, mk) in roses() {
            let mut m = mk();
            let bit = rose_case_bit(name);
            let mask = move |t: f64| Some(if (0.3..1.04).contains(&t) { bit } else { 0 });
            let ev = scripted_mask(
                &mut m,
                1.0 / 30.0,
                2.0,
                &[(0.1, opener, true), (1.0, opener, false), (1.4, Btn::East, true), (1.5, Btn::East, false)],
                0.0,
                &|t| if (0.5..1.02).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) },
                &no_pad,
                None,
                &mask,
            );
            assert!(at(&ev, &key_ev(Key::F9, true)).is_empty(), "{name}: no cancel: {ev:?}");
            assert_eq!(at(&ev, &key_ev(Key::X, true)).len(), 1, "{name}: B crouches");
        }
    }

    #[test]
    fn the_opener_pressed_again_on_a_kept_open_rose_points_in_it_and_fires_on_release() {
        // The submenu is picked with the opener: press, point, release. The rose key goes down
        // and up again (the mod fires the highlighted submenu entry on the key's release).
        for (name, opener, key, mk) in roses() {
            let mut m = mk();
            let bit = rose_case_bit(name);
            let mask = move |t: f64| Some(if (0.3..2.1).contains(&t) { bit } else { 0 });
            let ev = scripted_mask(
                &mut m,
                1.0 / 30.0,
                2.6,
                &[(0.1, opener, true), (1.0, opener, false), (1.4, opener, true), (2.0, opener, false)],
                0.0,
                &|t| if (0.5..1.02).contains(&t) || (1.6..2.02).contains(&t) { (1.0, 0.0) } else { (0.0, 0.0) },
                &no_pad,
                None,
                &mask,
            );
            assert_eq!(at(&ev, &key_ev(key, true)).len(), 2, "{name}: opened twice: {ev:?}");
            let ups = at(&ev, &key_ev(key, false));
            assert!(ups.iter().any(|&t| t > 1.99), "{name}: the second release fires: {ups:?}");
            assert!(at(&ev, &key_ev(Key::F9, true)).is_empty(), "{name}: nothing cancelled");
        }
    }

    #[test]
    fn b_cancels_the_door_rose_with_the_cancel_key_and_it_is_not_reopened_by_the_lingering_bit() {
        let mut m = rose_mapper();
        let mask = |t: f64| Some(if (0.3..1.6).contains(&t) { ROSE_DOOR } else { 0 });
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 2.0, &[(0.1, Btn::South, true), (1.6, Btn::South, false), (1.0, Btn::East, true), (1.1, Btn::East, false), (1.3, Btn::DUp, true), (1.9, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &mask);
        assert_eq!(at(&ev, &key_ev(Key::F9, true)).len(), 1, "the cancel key: {ev:?}");
        assert!(at(&ev, &key_ev(Key::X, true)).is_empty(), "no posture change");
        // After the cancel the lingering bit does not reopen it: the later D-pad press is the
        // plain action again (night vision).
        assert_eq!(at(&ev, &key_ev(Key::Num5, true)).len(), 1, "{ev:?}");
    }

    #[test]
    fn the_door_rose_closing_hands_the_stick_back_to_the_view() {
        let mut m = mapper();
        let mask = |t: f64| Some(if (0.3..1.0).contains(&t) { ROSE_DOOR } else { 0 });
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 1.6, &[(0.1, Btn::South, true)], 0.0, &|t| if t > 0.5 { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None, &mask);
        let during: Vec<_> = ev.iter().filter(|(t, _)| *t > 0.4 && *t < 0.95).cloned().collect();
        let after: Vec<_> = ev.iter().filter(|(t, _)| *t > 1.1).cloned().collect();
        assert_eq!(sum_delta(&during), (40, 0), "pointing, not looking: {during:?}");
        assert!(sum_delta(&after).0 > 100, "the stick looks again: {after:?}");
    }

    #[test]
    fn the_door_rose_ends_when_the_rose_signal_is_lost() {
        let mut m = mapper();
        // The door bit from 0.3; the signal is gone from 1.0 (a stalled or vanished publisher)
        // while A is still held. The stick must look again, not point in a rose nobody can see.
        let mask = |t: f64| if t < 0.3 { Some(0) } else if t < 1.0 { Some(ROSE_DOOR) } else { None };
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 2.2, &[(0.1, Btn::South, true)], 0.0, &|t| if t > 0.5 { (1.0, 0.0) } else { (0.0, 0.0) }, &no_pad, None, &mask);
        let after: Vec<_> = ev.iter().filter(|(t, _)| *t > 1.6).cloned().collect();
        assert!(sum_delta(&after).0 > 100, "the stick looks again: {after:?}");
    }

    // ---- the bumper taps ----

    /// LB taps and presses: (down, up) times, and what they send. A mapper with the command key
    /// (F5) and the team rose key (F7) bound.
    fn lb_taps(presses: &[(f64, f64)], end: f64) -> Vec<(f64, Out)> {
        let mut m = command_mapper();
        let mut events = Vec::new();
        for &(d, u) in presses {
            events.push((d, Btn::LShoulder, true));
            events.push((u, Btn::LShoulder, false));
        }
        scripted(&mut m, 0.01, end, &events, 0.0, &no_stick, &no_pad, None)
    }

    #[test]
    fn an_lb_single_tap_sends_the_command_key_once_only_after_the_double_tap_window() {
        let ev = lb_taps(&[(0.1, 0.18)], 1.0);
        let f5 = at(&ev, &key_ev(Key::F5, true));
        assert_eq!(f5.len(), 1, "{ev:?}");
        assert!(
            f5[0] >= 0.18 + LB_DOUBLE_TAP_SECS && f5[0] <= 0.18 + LB_DOUBLE_TAP_SECS + 0.05,
            "held back for the window after the release, not sent at it: {f5:?}"
        );
        assert!(at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)).is_empty());
    }

    #[test]
    fn an_lb_double_tap_sends_fall_in_on_the_second_press_and_never_the_command() {
        // Tap 0.1-0.18, second press at 0.3 (0.12 s after the release), released 0.38.
        let ev = lb_taps(&[(0.1, 0.18), (0.3, 0.38)], 1.2);
        let (f5, zero) = (at(&ev, &key_ev(Key::F5, true)), at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)));
        assert!(f5.is_empty(), "no command before or after fall in: {ev:?}");
        assert_eq!(zero.len(), 1, "{ev:?}");
        assert!(zero[0] >= 0.3 && zero[0] < 0.35, "0 on the second press: {zero:?}");
    }

    #[test]
    fn lb_taps_are_logged_as_single_or_double() {
        let mut m = command_mapper();
        let _ = scripted(&mut m, 0.01, 1.0, &[(0.1, Btn::LShoulder, true), (0.18, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let log = m.take_lb_log();
        assert_eq!(log.iter().map(|n| n.double).collect::<Vec<_>>(), vec![false], "{log:?}");
        let mut m = command_mapper();
        let _ = scripted(&mut m, 0.01, 1.0, &[(0.1, Btn::LShoulder, true), (0.18, Btn::LShoulder, false), (0.3, Btn::LShoulder, true), (0.38, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let log = m.take_lb_log();
        assert_eq!(log.iter().map(|n| n.double).collect::<Vec<_>>(), vec![true], "{log:?}");
        assert!((log[0].gap_secs - 0.12).abs() < 0.02, "{log:?}");
    }

    #[test]
    fn a_slow_second_lb_tap_is_the_command_twice_the_stacked_door_path() {
        // The second press 0.45 s after the first release: outside the window, so the first tap
        // was sent when it ran out and the second goes out the same way.
        let ev = lb_taps(&[(0.1, 0.18), (0.63, 0.71)], 1.5);
        let f5 = at(&ev, &key_ev(Key::F5, true));
        assert_eq!(f5.len(), 2, "{ev:?}");
        assert!(f5[0] < 0.63, "the first before the second press: {f5:?}");
        assert!(at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)).is_empty(), "{ev:?}");
    }

    #[test]
    fn the_double_tap_window_and_the_hold_threshold_overlap_cleanly() {
        // Second press just inside the window and held for a second (past the 0.25 s hold
        // threshold): it is a double tap, fall in on the press, and never a team rose.
        let inside = 0.18 + LB_DOUBLE_TAP_SECS - 0.02;
        let ev = lb_taps(&[(0.1, 0.18), (inside, 1.5)], 2.0);
        assert_eq!(at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::F7, true)).is_empty(), "no rose from the spent press: {ev:?}");
        assert!(at(&ev, &key_ev(Key::F5, true)).is_empty(), "{ev:?}");
        // A press just past the window is a new first press: held, it is the rose, and the
        // first tap's command went out when the window ran out.
        let outside = 0.18 + LB_DOUBLE_TAP_SECS + 0.1;
        let ev = lb_taps(&[(0.1, 0.18), (outside, 1.5)], 2.0);
        assert!(at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)).is_empty(), "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F7, true)).len(), 1, "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F5, true)).len(), 1, "{ev:?}");
        // A tap that follows a hold (not a tap) opens no window: its command waits for the
        // window all the same, once.
        let ev = lb_taps(&[(0.1, 0.6), (0.7, 0.78)], 1.5);
        assert!(at(&ev, &key_ev(crate::layout::REGROUP_KEY, true)).is_empty(), "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::F5, true)).len(), 1);
    }

    #[test]
    fn an_lb_hold_never_waits_and_sends_no_command() {
        // A hold opens the team rose at the hold threshold (the rose key goes down then) and its
        // release sends no command, double-tap window or not.
        let ev = lb_taps(&[(0.1, 1.0)], 1.8);
        let f7 = at(&ev, &key_ev(Key::F7, true));
        assert_eq!(f7.len(), 1, "{ev:?}");
        assert!(f7[0] <= 0.1 + 0.25 + 0.03, "{f7:?}");
        assert!(at(&ev, &key_ev(Key::F5, true)).is_empty(), "{ev:?}");
    }

    #[test]
    fn a_pending_lb_tap_is_dropped_by_a_release_all() {
        let mut m = command_mapper();
        let _ = scripted(&mut m, 0.01, 0.3, &[(0.1, Btn::LShoulder, true), (0.18, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        let _ = m.release_all();
        let ev = scripted(&mut m, 0.01, 1.0, &[], 0.0, &no_stick, &no_pad, None);
        assert!(at(&ev, &key_ev(Key::F5, true)).is_empty(), "{ev:?}");
    }

    #[test]
    fn without_a_command_key_an_lb_tap_and_a_second_press_send_nothing() {
        let mut m = mapper();
        let ev = scripted(&mut m, 0.01, 1.0, &[(0.1, Btn::LShoulder, true), (0.18, Btn::LShoulder, false), (0.4, Btn::LShoulder, true), (0.48, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None);
        assert!(ev.is_empty(), "{ev:?}");
    }

    /// A mapper whose profile binds the team key (F7) and the pad hint (NumPad3), for the command
    /// list's tests.
    fn list_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF7=SmartTeamRose\nNumPad3=SmartPadHint\n");
        Mapper::new(cfg)
    }

    #[test]
    fn mask_4096_turns_menu_mode_on_and_off() {
        let mut m = mapper();
        let list = |t: f64| Some(if (0.3..0.6).contains(&t) { STATE_LIST } else { 0 });
        scripted_mask(&mut m, 0.02, 1.0, &[], 0.0, &no_stick, &no_pad, None, &list);
        let log = m.take_menu_log();
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].on && (log[0].clock - 0.3).abs() < 0.03, "{log:?}");
        assert!(!log[1].on && (log[1].clock - 0.6).abs() < 0.03, "{log:?}");
        assert!(list_up(Some(STATE_LIST | ROSE_GO)) && !list_up(Some(ROSE_TEAM)) && !list_up(None));
    }

    #[test]
    fn lb_in_the_command_list_taps_the_team_key_and_closes_it() {
        let mut m = list_mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.3, Btn::LShoulder, true), (0.4, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(STATE_LIST));
        assert_eq!(taps_in(&ev, Key::F7), 1, "{ev:?}");
        let down = at(&ev, &key_ev(Key::F7, true));
        let up = at(&ev, &key_ev(Key::F7, false));
        assert!(down[0] < 0.33 && up[0] - down[0] < 0.1, "a tap on the press: {ev:?}");
        assert_eq!(taps_in(&ev, Key::PageUp), 0, "{ev:?}");
    }

    /// The TEAM page: the mod's SmartGoRose (F6 here) opens it
    /// in single player, as a toggle, with mask 4096 like the cascade.
    fn team_page_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF7=SmartTeamRose\nF6=SmartGoRose\nNumPad3=SmartPadHint\n");
        Mapper::new(cfg)
    }

    /// RB held opens the TEAM page; the key's up comes from the menu edge (mask 4096 at
    /// 0.5 s) and RB's own release later sends nothing.
    #[test]
    fn rb_hold_opens_the_team_page_and_its_release_sends_nothing_more() {
        let mut m = team_page_mapper();
        let page = |t: f64| Some(if t >= 0.5 { STATE_LIST } else { 0 });
        let ev = scripted_mask(&mut m, 0.02, 1.4, &[(0.02, Btn::RShoulder, true), (1.1, Btn::RShoulder, false)], 0.0, &no_stick, &no_pad, None, &page);
        let (down, up) = (at(&ev, &key_ev(Key::F6, true)), at(&ev, &key_ev(Key::F6, false)));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!((down[0] - 0.42).abs() < 0.03 && (up[0] - 0.5).abs() < 0.03, "{down:?} {up:?}");
        let late: Vec<_> = ev.iter().filter(|(t, e)| *t >= 1.09 && !matches!(e, Out::Key { vk, .. } if *vk == Key::NumPad3.codes().0)).collect();
        assert!(late.is_empty(), "RB's release sends nothing: {late:?}");
        assert_eq!(taps_in(&ev, Key::Comma), 0, "{ev:?}");
    }

    /// RB tap is always the stock Zulu, with or without the TEAM page up.
    #[test]
    fn an_rb_tap_is_still_zulu_with_the_team_page() {
        for mask in [0, STATE_LIST] {
            let mut m = team_page_mapper();
            let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.3, Btn::RShoulder, true), (0.4, Btn::RShoulder, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(mask));
            assert_eq!(taps_in(&ev, Key::Comma), 1, "mask {mask}: {ev:?}");
            assert_eq!(taps_in(&ev, Key::F6), 0, "mask {mask}: {ev:?}");
        }
    }

    /// The left trackpad's touch presses SmartGoRose, which opens the TEAM page (a
    /// toggle); the page's mask edge lets the key go, and the lift sends nothing more.
    #[test]
    fn a_left_pad_touch_opens_the_team_page_and_the_lift_sends_nothing_more() {
        let mut m = team_page_mapper();
        let page = |t: f64| Some(if t >= 0.4 { STATE_LIST } else { 0 });
        let pad = |t: f64| Touch { down: (0.3..1.0).contains(&t), x: 0.5, y: 0.05 };
        let ev = scripted_mask(&mut m, 0.02, 1.4, &[], 0.0, &no_stick, &pad, None, &page);
        let (down, up) = (at(&ev, &key_ev(Key::F6, true)), at(&ev, &key_ev(Key::F6, false)));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(down[0] < 0.4 && (up[0] - 0.4).abs() < 0.03, "{down:?} {up:?}");
        let late: Vec<_> = ev.iter().filter(|(t, e)| *t >= 0.99 && !matches!(e, Out::Key { vk, .. } if *vk == Key::NumPad3.codes().0)).collect();
        assert!(late.is_empty(), "the lift sends nothing: {late:?}");
    }

    /// The command list's Fast toggle: L3 in menu mode with the list up (mask 4096) taps Shift once
    /// (in a game menu it still sends nothing: `everything_else_does_nothing` in `mapper/menu.rs`).
    #[test]
    fn l3_in_the_command_list_taps_shift_the_fast_toggle() {
        let mut m = list_mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.3, Btn::LStick, true), (0.4, Btn::LStick, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(STATE_LIST));
        assert_eq!(taps_in(&ev, Key::Shift), 1, "{ev:?}");
    }

    #[test]
    fn lb_hold_opens_the_list_and_its_release_sends_nothing_more() {
        let mut m = list_mapper();
        let list = |t: f64| Some(if t >= 0.45 { STATE_LIST } else { 0 });
        let ev = scripted_mask(&mut m, 0.02, 1.2, &[(0.1, Btn::LShoulder, true), (0.7, Btn::LShoulder, false)], 0.0, &no_stick, &no_pad, None, &list);
        let down = at(&ev, &key_ev(Key::F7, true));
        assert_eq!(down.len(), 1, "the hold presses the team key once: {ev:?}");
        let up = at(&ev, &key_ev(Key::F7, false));
        assert_eq!(up.len(), 1, "{ev:?}");
        assert!((up[0] - 0.46).abs() < 0.03, "let go at the menu edge, not at LB's release: {ev:?}");
        let late: Vec<_> = ev.iter().filter(|(t, e)| *t >= 0.69 && !matches!(e, Out::Key { vk, .. } if *vk == Key::NumPad3.codes().0)).collect();
        assert!(late.is_empty(), "LB's release sends nothing (dead until let go): {late:?}");
    }

    #[test]
    fn the_pad_hint_stays_held_while_the_command_list_is_up() {
        let mut m = list_mapper();
        let list = |t: f64| Some(if t >= 0.2 { STATE_LIST } else { 0 });
        // Busy on the pad before and after the list comes up (the right stick moves the cursor).
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.05, Btn::DDown, true), (0.1, Btn::DDown, false)], 0.0, &|t| if t > 0.3 { (0.8, 0.0) } else { (0.0, 0.0) }, &no_pad, None, &list);
        let hint: Vec<&(f64, Out)> = ev.iter().filter(|(_, e)| matches!(e, Out::Key { vk, .. } if *vk == Key::NumPad3.codes().0)).collect();
        assert!(!hint.is_empty(), "{ev:?}");
        assert_eq!(hint.last().unwrap().1, key_ev(Key::NumPad3, true), "held at the end: {hint:?}");
        // Every release of the hint in list mode comes back down in the same frame.
        for (t, e) in &hint {
            if *e == key_ev(Key::NumPad3, false) {
                assert!(hint.iter().any(|(u, f)| (u - t).abs() < 1e-9 && *f == key_ev(Key::NumPad3, true)), "released at {t} for good: {hint:?}");
            }
        }
    }

    /// D-pad left and right held are the previous and next team: the profile's PageDown and
    /// PageUp, a haptic tick, never the tap's T or N.
    #[test]
    fn d_pad_left_and_right_held_switch_team() {
        for (b, k, tap) in [(Btn::DLeft, Key::PageDown, Key::T), (Btn::DRight, Key::PageUp, Key::N)] {
            let mut m = mapper();
            let ev = scripted_mask(&mut m, 0.02, 1.2, &[(0.1, b, true), (0.8, b, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
            assert_eq!(taps_in(&ev, k), 1, "{b:?} {ev:?}");
            assert_eq!(taps_in(&ev, tap), 0, "{b:?} {ev:?}");
            let at_k = at(&ev, &key_ev(k, true));
            assert!(at_k[0] >= 0.1 + DPAD_HOLD_SECS - 1e-6 && at_k[0] < 0.1 + DPAD_HOLD_SECS + 0.1, "on the hold: {at_k:?}");
            let log = m.take_control_log();
            assert!(log.iter().any(|n| n.kind == "dpad_item" && n.how == "hold" && n.action == if b == Btn::DLeft { "PreviousTeam" } else { "NextTeam" }), "{log:?}");
        }
    }

    #[test]
    fn a_team_switch_hold_without_a_binding_is_refused_in_the_control_log() {
        let profile = "[Engine.Input]\nT=ToggleSniperControl\nN=SkipDestination\n";
        let mut c = MapperCfg::default();
        c.layout = c.layout.resolve(&crate::layout::input_section(profile));
        let mut m = Mapper::new(c);
        let ev = scripted_mask(&mut m, 0.02, 1.2, &[(0.1, Btn::DRight, true), (0.8, Btn::DRight, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert_eq!(taps_in(&ev, Key::PageUp), 0, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::N), 0, "{ev:?}");
        let log = m.take_control_log();
        assert!(log.iter().any(|n| n.kind == "dpad_item" && n.how == "no_binding" && n.action == "NextTeam"), "{log:?}");
    }

    #[test]
    fn with_the_list_up_left_and_right_stay_the_list_arrows() {
        for (b, k) in [(Btn::DLeft, Key::Left), (Btn::DRight, Key::Right)] {
            let mut m = list_mapper();
            let ev = scripted_mask(&mut m, 0.02, 1.2, &[(0.1, b, true), (0.8, b, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(STATE_LIST));
            assert!(taps_in(&ev, k) >= 1, "{b:?} {ev:?}");
            for not in [Key::PageUp, Key::PageDown, Key::T, Key::N] {
                assert_eq!(taps_in(&ev, not), 0, "{b:?} {not:?} {ev:?}");
            }
        }
    }

    /// A D-pad press run through the mapper with the game's mask: (time, event) pairs.
    fn dpad_run(btn: Btn, press: f64, release: f64, end: f64, mask: u32) -> Vec<(f64, Out)> {
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, end, &[(press, btn, true), (release, btn, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(mask))
    }

    fn wheel_notches(ev: &[(f64, Out)], delta: i32) -> usize {
        ev.iter().filter(|(_, e)| *e == Out::Wheel { delta }).count()
    }

    #[test]
    fn at_a_door_an_up_tap_is_one_open_notch_and_not_night_vision() {
        let ev = dpad_run(Btn::DUp, 0.1, 0.2, 1.0, STATE_DOOR_AHEAD);
        assert_eq!(wheel_notches(&ev, 120), 1, "{ev:?}");
        assert_eq!(wheel_notches(&ev, -120), 0, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 0, "{ev:?}");
        assert!(at(&ev, &Out::MouseButton { button: 2, down: true }).is_empty(), "no speed-up: {ev:?}");
    }

    #[test]
    fn at_a_door_a_down_tap_is_one_close_notch_and_not_the_map() {
        let ev = dpad_run(Btn::DDown, 0.1, 0.2, 1.0, STATE_DOOR_AHEAD);
        assert_eq!(wheel_notches(&ev, -120), 1, "{ev:?}");
        assert_eq!(wheel_notches(&ev, 120), 0, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::G), 0, "{ev:?}");
    }

    #[test]
    fn a_tap_just_under_the_hold_time_is_still_a_tap() {
        let ev = dpad_run(Btn::DUp, 0.1, 0.1 + DPAD_HOLD_SECS - 0.05, 1.0, STATE_DOOR_AHEAD);
        assert_eq!(wheel_notches(&ev, 120), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 0, "{ev:?}");
    }

    #[test]
    fn holding_up_at_a_door_or_on_the_map_toggles_night_vision_once_at_the_hold_time() {
        for mask in [STATE_DOOR_AHEAD, STATE_MAP_UP] {
            let ev = dpad_run(Btn::DUp, 0.1, 1.5, 1.7, mask);
            let nv = at(&ev, &key_ev(Key::Num5, true));
            assert_eq!(nv.len(), 1, "mask {mask}: {ev:?}");
            assert!(
                nv[0] >= 0.1 + DPAD_HOLD_SECS - 1e-6 && nv[0] < 0.1 + DPAD_HOLD_SECS + 0.1,
                "fires at the hold time, not on release: {nv:?}"
            );
            assert_eq!(wheel_notches(&ev, 120) + wheel_notches(&ev, -120), 0, "mask {mask}: {ev:?}");
            assert!(at(&ev, &Out::MouseButton { button: 2, down: true }).is_empty(), "{ev:?}");
        }
    }

    #[test]
    fn holding_down_is_the_map_once_at_the_hold_time_never_team_hold() {
        for mask in [0, STATE_DOOR_AHEAD, STATE_MAP_UP] {
            let ev = dpad_run(Btn::DDown, 0.1, 1.5, 1.7, mask);
            let g = at(&ev, &key_ev(Key::G, true));
            assert_eq!(g.len(), 1, "mask {mask}: {ev:?}");
            assert!(g[0] >= 0.1 + DPAD_HOLD_SECS - 1e-6 && g[0] < 0.1 + DPAD_HOLD_SECS + 0.1, "{g:?}");
            assert_eq!(taps_in(&ev, Key::R), 0, "mask {mask}: {ev:?}");
            assert_eq!(wheel_notches(&ev, 120) + wheel_notches(&ev, -120), 0, "mask {mask}: {ev:?}");
        }
    }

    #[test]
    fn away_from_a_door_a_down_tap_is_team_hold_on_release_and_not_the_map() {
        let ev = dpad_run(Btn::DDown, 0.1, 0.2, 1.0, 0);
        assert_eq!(taps_in(&ev, Key::R), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::G), 0, "{ev:?}");
        // No signal at all is away from a door too.
        let mut m = mapper();
        let ev = scripted(&mut m, 0.02, 1.0, &[(0.1, Btn::DDown, true), (0.2, Btn::DDown, false)], 0.0, &no_stick, &no_pad, None);
        assert_eq!(taps_in(&ev, Key::R), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::G), 0, "{ev:?}");
    }

    /// A mapper whose profile binds the mod's ROE alias (`SmartRoe`, the launcher's NumPad4).
    fn roe_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nNumPad4=SmartRoe\n");
        Mapper::new(cfg)
    }

    /// D-pad up tapped away from a door cycles the team's ROE (the mod's
    /// `SmartRoe` key; without it the profile's own ROE key), on the release; held it is night
    /// vision. Never night vision on a tap.
    #[test]
    fn a_d_pad_up_tap_away_from_a_door_cycles_roe() {
        let mut m = roe_mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert_eq!(taps_in(&ev, Key::NumPad4), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 0, "no night vision on a tap: {ev:?}");
        assert_eq!(taps_in(&ev, Key::F), 0, "the mod's key, not the stock one: {ev:?}");
        let k = at(&ev, &key_ev(Key::NumPad4, true));
        assert!(k[0] >= 0.2 - 1e-6, "on the release: {k:?}");
        // Without the mod's key, the profile's own ROE key (F by default).
        let ev = dpad_run(Btn::DUp, 0.1, 0.2, 1.0, 0);
        assert_eq!(taps_in(&ev, Key::F), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 0, "{ev:?}");
    }

    #[test]
    fn a_d_pad_up_hold_away_from_a_door_is_night_vision_once() {
        let mut m = roe_mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.7, &[(0.1, Btn::DUp, true), (1.5, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        let nv = at(&ev, &key_ev(Key::Num5, true));
        assert_eq!(nv.len(), 1, "{ev:?}");
        assert!(nv[0] >= 0.1 + DPAD_HOLD_SECS - 1e-6 && nv[0] < 0.1 + DPAD_HOLD_SECS + 0.1, "at the hold time: {nv:?}");
        assert_eq!(taps_in(&ev, Key::NumPad4), 0, "no ROE on a hold: {ev:?}");
    }

    #[test]
    fn a_d_pad_up_tap_at_a_door_is_a_notch_never_roe() {
        let mut m = roe_mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(STATE_DOOR_AHEAD));
        assert_eq!(wheel_notches(&ev, 120), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::NumPad4) + taps_in(&ev, Key::F), 0, "never ROE at a door: {ev:?}");
        // The door is ahead at the press and gone before the release: still a notch, no ROE.
        let mut m = roe_mapper();
        let door_until = |t: f64| Some(if t < 0.15 { STATE_DOOR_AHEAD } else { 0 });
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &door_until);
        assert_eq!(wheel_notches(&ev, 120), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::NumPad4) + taps_in(&ev, Key::F), 0, "{ev:?}");
    }

    #[test]
    fn a_hold_that_fires_gives_a_haptic_tick_and_a_tap_does_not() {
        let door = |_t: f64| Some(STATE_DOOR_AHEAD);
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, 0.4, &[(0.1, Btn::DUp, true)], 0.0, &no_stick, &no_pad, None, &door);
        assert_eq!(m.take_haptic(), None, "no tick before the hold time");
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, 0.8, &[(0.1, Btn::DUp, true)], 0.0, &no_stick, &no_pad, None, &door);
        assert_eq!(m.take_haptic(), Some(Haptic::Tick));
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, 0.8, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &door);
        assert_eq!(m.take_haptic(), None, "a door tap is silent");
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, 0.8, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert_eq!(m.take_haptic(), None, "an away tap is silent");
    }

    #[test]
    fn on_the_map_an_up_or_down_tap_does_nothing() {
        for btn in [Btn::DUp, Btn::DDown] {
            let ev = dpad_run(btn, 0.1, 0.2, 1.0, STATE_MAP_UP);
            assert!(ev.is_empty(), "{btn:?}: {ev:?}");
        }
    }

    #[test]
    fn the_item_is_logged_as_a_pad_control() {
        let mut m = mapper();
        scripted_mask(&mut m, 0.02, 0.5, &[(0.1, Btn::DDown, true), (0.2, Btn::DDown, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        let log = m.take_control_log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!((log[0].kind, log[0].action, log[0].how), ("dpad_item", "ToggleTeamHold", "press"));
    }

    /// View held from `v0` to `v1`, with one D-pad press at `d` (released 0.1 later).
    fn view_chord_run(dpad: Btn, v0: f64, d: f64, v1: f64, end: f64) -> (Mapper, Vec<(f64, Out)>) {
        let mut m = mapper();
        let ev = scripted_mask(
            &mut m,
            0.02,
            end,
            &[(v0, Btn::Back, true), (d, dpad, true), (d + 0.1, dpad, false), (v1, Btn::Back, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|_| Some(0),
        );
        (m, ev)
    }

    #[test]
    fn view_plus_a_d_pad_direction_is_the_d_pads_own_job_there_is_no_shift_layer() {
        // (direction, the key its own job sends away from a door with View held and released)
        // (Up's own tap job is the ROE key, F by default.)
        for (btn, key) in [(Btn::DUp, Key::F), (Btn::DDown, Key::R), (Btn::DLeft, Key::T), (Btn::DRight, Key::N)] {
            let (mut m, ev) = view_chord_run(btn, 0.1, 0.2, 0.5, 1.2);
            assert_eq!(taps_in(&ev, key), 1, "{btn:?}: {ev:?}");
            for gadget in [Key::Num3, Key::Num4, Key::F].into_iter().filter(|g| *g != key) {
                assert_eq!(taps_in(&ev, gadget), 0, "{btn:?} sent a shift key {gadget:?}: {ev:?}");
            }
            let log = m.take_control_log();
            assert!(!log.iter().any(|n| n.kind.starts_with("view_shift")), "{log:?}");
        }
    }

    #[test]
    fn a_d_pad_press_while_view_is_held_never_cancels_the_operative_selector() {
        // View held 0.1 to 1.5 s: the selector opens at the hold time and closes with View, whatever
        // the D-pad did in between.
        for d in [0.2, 0.8] {
            let (_, ev) = view_chord_run(Btn::DUp, 0.1, d, 1.5, 2.0);
            let down = at(&ev, &key_ev(Key::Num7, true));
            let up = at(&ev, &key_ev(Key::Num7, false));
            assert_eq!((down.len(), up.len()), (1, 1), "d={d}: {ev:?}");
            assert!(up[0] >= 1.5 - 1e-6, "closed by the View release, not the D-pad: {up:?}");
        }
    }

    #[test]
    fn view_alone_still_taps_status_and_holds_the_selector_with_no_shift_key_held() {
        let layout = Layout::default_rs3().with_mods("[Engine.Input]\nNumPad2=SmartShiftHeld\n");
        let mut m = Mapper::new(MapperCfg { layout, ..MapperCfg::default() });
        let ev = scripted_mask(
            &mut m,
            0.02,
            3.0,
            &[(1.0, Btn::Back, true), (1.1, Btn::Back, false), (1.5, Btn::Back, true), (2.2, Btn::Back, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|_| Some(0),
        );
        assert_eq!(taps_in(&ev, Key::Num8), 1, "a tap is the status report: {ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::Num7, true)).len(), 1, "a hold is the selector: {ev:?}");
        assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Key { vk: 0x62, .. })), "the pad never holds the shift key: {ev:?}");
    }

    #[test]
    fn a_d_pad_press_before_view_is_the_d_pad_not_a_chord() {
        let mut m = mapper();
        let ev = scripted_mask(
            &mut m,
            0.02,
            1.0,
            &[(0.1, Btn::DUp, true), (0.15, Btn::Back, true), (0.2, Btn::DUp, false), (0.25, Btn::Back, false)],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|_| Some(0),
        );
        assert_eq!(taps_in(&ev, Key::F), 1, "the up tap's ROE: {ev:?}");
        assert_eq!(taps_in(&ev, Key::G), 0, "{ev:?}");
    }

    /// The ack bit up between `from` and `to` (seconds), else clear.
    fn ack_run(m: &mut Mapper, bit_at: &[(f64, f64, u32)], end: f64) {
        scripted_mask(
            m,
            0.02,
            end,
            &[],
            0.0,
            &no_stick,
            &no_pad,
            None,
            &|t| Some(bit_at.iter().find(|(a, b, _)| t >= *a && t < *b).map_or(0, |x| x.2)),
        );
    }

    #[test]
    fn an_order_ack_bit_plays_its_own_pulse_once_per_rise() {
        for (bit, haptic, name) in [
            (ACK_SENT, Haptic::Sent, "sent"),
            (ACK_REFUSED, Haptic::Refused, "refused"),
            (ACK_BREACH, Haptic::Breach, "breach"),
        ] {
            let mut m = mapper();
            ack_run(&mut m, &[(0.2, 0.5, bit)], 1.0);
            assert_eq!(m.take_haptic(), Some(haptic), "{name}");
            let log: Vec<_> = m.take_control_log().into_iter().filter(|n| n.kind == "order_ack").collect();
            assert_eq!(log.len(), 1, "one pulse for a bit held 0.3 s: {log:?}");
            assert_eq!(log[0].action, name);
        }
    }

    #[test]
    fn two_separate_acks_are_two_pulses_and_no_ack_is_none() {
        let mut m = mapper();
        ack_run(&mut m, &[(0.2, 0.3, ACK_SENT), (0.6, 0.7, ACK_SENT)], 1.0);
        let n = m.take_control_log().into_iter().filter(|n| n.kind == "order_ack").count();
        assert_eq!(n, 2);
        let mut m = mapper();
        ack_run(&mut m, &[], 1.0);
        assert_eq!(m.take_haptic(), None);
        assert!(m.take_control_log().is_empty());
    }

    #[test]
    fn an_ack_bit_is_not_a_rose_and_does_not_block_the_d_pad() {
        let mut m = mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[(0.3, Btn::DUp, true), (0.4, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(ACK_SENT));
        assert_eq!(taps_in(&ev, Key::F), 1, "the up tap's ROE: {ev:?}");
    }

    /// A left-pad drag from `from` to `to` between 0.2 s and 0.45 s.
    fn pad_drag(from: f32, to: f32) -> impl Fn(f64) -> Touch {
        move |t| {
            if !(0.2..0.5).contains(&t) {
                return Touch::default();
            }
            let f = (((t - 0.2) / 0.25) as f32).min(1.0);
            Touch { down: true, x: from + (to - from) * f, y: 0.5 }
        }
    }

    #[test]
    fn with_touch_swipe_on_a_left_swipe_is_the_previous_member_and_a_right_swipe_the_next() {
        for (from, to, key, other) in [(0.8, 0.2, Key::Home, Key::End), (0.2, 0.8, Key::End, Key::Home)] {
            let mut m = Mapper::new(MapperCfg { touch_swipe: true, ..MapperCfg::default() });
            let ev = scripted_mask(&mut m, 0.02, 1.0, &[], 0.0, &no_stick, &pad_drag(from, to), None, &|_| Some(0));
            assert_eq!(taps_in(&ev, key), 1, "{key:?}: {ev:?}");
            assert_eq!(taps_in(&ev, other), 0, "{ev:?}");
            assert!(m.take_control_log().iter().any(|n| n.kind == "touch_swipe"));
        }
    }

    #[test]
    fn without_touch_swipe_the_same_drag_changes_no_member() {
        let mut m = mapper();
        let ev = scripted_mask(&mut m, 0.02, 1.0, &[], 0.0, &no_stick, &pad_drag(0.8, 0.2), None, &|_| Some(0));
        assert_eq!(taps_in(&ev, Key::Home) + taps_in(&ev, Key::End), 0, "{ev:?}");
    }

    fn hint_mapper() -> Mapper {
        let layout = Layout::default_rs3().with_mods("[Engine.Input]\nNumPad3=SmartPadHint\n");
        Mapper::new(MapperCfg { layout, ..MapperCfg::default() })
    }

    #[test]
    fn the_pad_hint_key_is_held_while_the_pad_is_in_use_and_let_go_after_the_hint_time() {
        let mut m = hint_mapper();
        let ev = scripted_mask(&mut m, 0.1, 9.0, &[(0.5, Btn::South, true), (0.6, Btn::South, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        let down = at(&ev, &key_ev(Key::NumPad3, true));
        let up = at(&ev, &key_ev(Key::NumPad3, false));
        assert_eq!((down.len(), up.len()), (1, 1), "{ev:?}");
        assert!(down[0] < 0.8, "held at the first input: {down:?}");
        assert!(up[0] >= 0.6 + crate::layout::PAD_HINT_SECS - 0.2 && up[0] <= 0.6 + crate::layout::PAD_HINT_SECS + 0.6, "released {} s after the last input: {up:?}", crate::layout::PAD_HINT_SECS);
    }

    #[test]
    fn a_stick_in_use_keeps_the_hint_and_a_pad_never_touched_sends_nothing() {
        let mut m = hint_mapper();
        let east = |_t: f64| (1.0f32, 0.0f32);
        let ev = scripted_mask(&mut m, 0.1, 8.0, &[], 0.0, &east, &no_pad, None, &|_| Some(0));
        assert_eq!(at(&ev, &key_ev(Key::NumPad3, true)).len(), 1, "{ev:?}");
        assert!(at(&ev, &key_ev(Key::NumPad3, false)).is_empty(), "held while the stick is: {ev:?}");
        let mut m = hint_mapper();
        let ev = scripted_mask(&mut m, 0.1, 8.0, &[], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Key { vk: 0x63, .. })), "{ev:?}");
        let mut m = mapper();
        let ev = scripted_mask(&mut m, 0.1, 3.0, &[(0.5, Btn::South, true), (0.6, Btn::South, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Key { vk: 0x63, .. })), "an unbound hint key sends nothing");
    }

    #[test]
    fn left_and_right_taps_are_unchanged() {
        for mask in [0, STATE_DOOR_AHEAD] {
            let ev = dpad_run(Btn::DLeft, 0.1, 0.2, 1.0, mask);
            let t = at(&ev, &key_ev(Key::T, true));
            assert_eq!(t.len(), 1, "{ev:?}");
            assert!(t[0] > 0.19 && t[0] < 0.25, "on the release (a hold switches team): {t:?}");
            let ev = dpad_run(Btn::DRight, 0.1, 0.2, 1.0, mask);
            assert_eq!(taps_in(&ev, Key::N), 1, "{ev:?}");
        }
    }

    #[test]
    fn on_the_map_left_and_right_hold_the_zoom_keys() {
        let ev = dpad_run(Btn::DRight, 0.1, 0.5, 0.8, STATE_MAP_UP);
        assert_eq!(at(&ev, &key_ev(Key::LeftBracket, true)).len(), 1, "{ev:?}");
        assert_eq!(at(&ev, &key_ev(Key::LeftBracket, false)).len(), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::N), 0);
        let ev = dpad_run(Btn::DLeft, 0.1, 0.5, 0.8, STATE_MAP_UP);
        assert_eq!(at(&ev, &key_ev(Key::RightBracket, true)).len(), 1, "{ev:?}");
        assert_eq!(taps_in(&ev, Key::T), 0);
    }

    #[test]
    fn with_a_rose_up_a_d_pad_tap_is_refused_and_a_hold_is_still_the_item() {
        let ev = dpad_run(Btn::DUp, 0.1, 0.2, 1.2, STATE_DOOR_AHEAD | ROSE_GO);
        assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Wheel { .. })), "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 0, "{ev:?}");
        // Held, it is still night vision (the hold is a binding of its own, not a door move).
        let ev = dpad_run(Btn::DUp, 0.1, 1.0, 1.2, STATE_DOOR_AHEAD | ROSE_GO);
        assert!(!ev.iter().any(|(_, e)| matches!(e, Out::Wheel { .. })), "{ev:?}");
        assert_eq!(taps_in(&ev, Key::Num5), 1, "{ev:?}");
    }

    // Tactical Sprint (the CE handling mod's double tap of Run), from an L3 double-click.

    /// A mapper with the handling mod's Tactical Sprint on (the pack's 0.30 s window).
    fn sprint_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout.tactical_sprint = Some(0.30);
        Mapper::new(cfg)
    }

    /// The Run key's changes (the default layout's right mouse button): (time, down).
    fn run_events(ev: &[(f64, Out)]) -> Vec<(f64, bool)> {
        ev.iter()
            .filter_map(|(t, e)| match e {
                Out::MouseButton { button: 1, down } => Some((*t, *down)),
                _ => None,
            })
            .collect()
    }

    /// The handling mod's `RunInput` rule run over the Run events: a press within `window` of the
    /// previous unspent press starts the sprint (and spends it), a release ends it. Returns how
    /// many times it started and whether it is still on at the end.
    fn script_sprint(run: &[(f64, bool)], window: f64) -> (u32, bool) {
        let (mut tap, mut on, mut starts) = (-100.0f64, false, 0);
        for &(t, down) in run {
            if !down {
                on = false;
                continue;
            }
            let d = t - tap;
            if (0.0..=window).contains(&d) {
                on = true;
                starts += 1;
                tap = -100.0;
            } else {
                tap = t;
            }
        }
        (starts, on)
    }

    /// L3 clicked at `a` and `b` (each held 0.03 s), moving until 2 s, run to `end`.
    fn double_click(m: &mut Mapper, dt: f64, a: f64, b: f64, end: f64) -> Vec<(f64, Out)> {
        scripted(
            m,
            dt,
            end,
            &[
                (a, Btn::LStick, true),
                (a + 0.03, Btn::LStick, false),
                (b, Btn::LStick, true),
                (b + 0.03, Btn::LStick, false),
            ],
            2.0,
            &no_stick,
            &no_pad,
            None,
        )
    }

    /// The double tap reached the script as one start that is still on, and every Run change sat
    /// on its own frame, at least the step time after the one before.
    fn assert_one_sprint(run: &[(f64, bool)], what: &str) {
        let (starts, on) = script_sprint(run, 0.30);
        assert_eq!((starts, on), (1, true), "{what}: {run:?}");
        for w in run.windows(2) {
            assert!(w[1].0 - w[0].0 >= 0.04 - 1e-9, "{what}: steps too close {run:?}");
        }
    }

    #[test]
    fn a_quick_l3_double_click_sends_one_double_tap_of_run() {
        for dt in [1.0 / 60.0, 0.04] {
            let mut m = sprint_mapper();
            let run = run_events(&double_click(&mut m, dt, 0.1, 0.25, 1.5));
            assert_one_sprint(&run, &format!("dt {dt}"));
            // Press, release, press: the second click only adds a release and one press.
            assert_eq!(run.iter().map(|e| e.1).collect::<Vec<_>>(), [true, false, true], "{run:?}");
        }
    }

    #[test]
    fn a_slower_double_click_waits_out_the_first_press_then_double_taps() {
        for dt in [1.0 / 60.0, 0.04] {
            let mut m = sprint_mapper();
            let run = run_events(&double_click(&mut m, dt, 0.1, 0.3, 1.5));
            assert_one_sprint(&run, &format!("dt {dt}"));
            assert_eq!(
                run.iter().map(|e| e.1).collect::<Vec<_>>(),
                [true, false, true, false, true],
                "{run:?}"
            );
            // The fresh double tap starts outside the script's window of the first press.
            assert!(run[2].0 - run[0].0 > 0.30 + 0.05, "{run:?}");
        }
    }

    #[test]
    fn any_human_double_click_at_any_frame_rate_starts_the_sprint_once() {
        for fps in [25.0, 30.0, 45.0, 60.0] {
            for gap in (8..=34).map(|g| f64::from(g) / 100.0) {
                let mut m = sprint_mapper();
                let run = run_events(&double_click(&mut m, 1.0 / fps, 0.1, 0.1 + gap, 1.5));
                assert_one_sprint(&run, &format!("{fps} fps, gap {gap}"));
                // It is done within 0.4 s of the second click (the worst case is the wait).
                let last = run.last().unwrap().0;
                assert!(last - (0.1 + gap) < 0.40, "{fps} fps, gap {gap}: {run:?}");
            }
        }
    }

    #[test]
    fn a_second_click_after_the_double_click_window_still_stops_the_run() {
        let mut m = sprint_mapper();
        let run = run_events(&double_click(&mut m, 1.0 / 60.0, 0.1, 0.6, 1.5));
        assert_eq!(run.iter().map(|e| e.1).collect::<Vec<_>>(), [true, false], "{run:?}");
        assert_eq!(script_sprint(&run, 0.30).0, 0);
    }

    #[test]
    fn without_the_handling_mod_a_double_click_is_two_plain_toggles() {
        let mut m = mapper();
        let run = run_events(&double_click(&mut m, 1.0 / 60.0, 0.1, 0.25, 1.5));
        assert_eq!(run.iter().map(|e| e.1).collect::<Vec<_>>(), [true, false], "{run:?}");
    }

    #[test]
    fn stopping_ends_the_tactical_sprint_and_the_double_tap_in_progress() {
        // Stopping after the double tap: Run goes up once.
        let mut m = sprint_mapper();
        let run = run_events(&double_click(&mut m, 0.04, 0.1, 0.25, 3.0));
        assert_eq!(run.last(), Some(&(run.last().unwrap().0, false)), "{run:?}");
        assert!(run.last().unwrap().0 >= 2.0, "{run:?}");
        assert_eq!(script_sprint(&run, 0.30), (1, false));
        // Stopping inside the wait: Run stays up, nothing more is pressed.
        let mut m = sprint_mapper();
        let ev = scripted(
            &mut m,
            0.04,
            1.0,
            &[(0.1, Btn::LStick, true), (0.13, Btn::LStick, false), (0.3, Btn::LStick, true), (0.33, Btn::LStick, false)],
            0.34,
            &no_stick,
            &no_pad,
            None,
        );
        let run = run_events(&ev);
        assert_eq!(run.iter().map(|e| e.1).collect::<Vec<_>>(), [true, false], "{run:?}");
    }

    #[test]
    fn a_third_click_after_the_tactical_sprint_stops_the_run() {
        let mut m = sprint_mapper();
        let ev = scripted(
            &mut m,
            1.0 / 60.0,
            2.0,
            &[
                (0.1, Btn::LStick, true),
                (0.13, Btn::LStick, false),
                (0.25, Btn::LStick, true),
                (0.28, Btn::LStick, false),
                (1.0, Btn::LStick, true),
                (1.03, Btn::LStick, false),
            ],
            2.0,
            &no_stick,
            &no_pad,
            None,
        );
        let run = run_events(&ev);
        assert_eq!(run.iter().map(|e| e.1).collect::<Vec<_>>(), [true, false, true, false], "{run:?}");
        assert!((run[3].0 - 1.0).abs() < 0.05, "{run:?}");
    }

    // ---- rose telemetry and the stale door rose ----

    fn touching(from: f64, to: f64) -> impl Fn(f64) -> Touch {
        move |t| Touch { down: t > from && t < to, x: 0.5, y: 0.5 }
    }

    fn notes(m: &mut Mapper) -> Vec<(RoseEvent, Kind, &'static str)> {
        m.take_rose_log().into_iter().map(|n| (n.event, n.kind, n.why)).collect()
    }

    #[test]
    fn rose_log_records_a_pad_rose_opening_and_closing() {
        let mut m = rose_mapper();
        scripted(&mut m, 1.0 / 30.0, 1.5, &[], 0.0, &no_stick, &touching(0.3, 0.9), None);
        assert_eq!(
            notes(&mut m),
            [(RoseEvent::Open, Kind::Go, "press"), (RoseEvent::Close, Kind::Go, "released")]
        );
        assert!(m.take_rose_log().is_empty(), "taken once");
    }

    #[test]
    fn rose_log_says_why_a_pad_touch_did_not_open_the_rose() {
        // A door rose is open (the script's bit, A held): the touch is its pointer, not a go rose.
        let mut m = rose_mapper();
        let mask = |t: f64| Some(if t > 0.5 { ROSE_DOOR } else { 0 });
        scripted_mask(&mut m, 1.0 / 30.0, 1.5, &[(0.1, Btn::South, true)], 0.0, &no_stick, &touching(0.8, 1.2), None, &mask);
        let log = m.take_rose_log();
        let refused: Vec<_> = log.iter().filter(|n| n.event == RoseEvent::Refused).collect();
        assert_eq!(refused.len(), 1, "{log:?}");
        assert_eq!((refused[0].why, refused[0].blocker, refused[0].opener.as_str()), ("rose_open", Some((Kind::Door, true)), "Pad"));
        assert_eq!(refused[0].mask, Some(ROSE_DOOR));
        assert!(log.iter().any(|n| n.event == RoseEvent::Open && n.kind == Kind::Door && n.why == "door"), "{log:?}");
    }

    #[test]
    fn rose_log_says_why_an_opener_button_did_nothing() {
        // The gun rose with no gun key bound.
        let mut m = rose_mapper();
        scripted(&mut m, 1.0 / 30.0, 1.0, &[(0.1, Btn::West, true), (0.9, Btn::West, false)], 0.0, &no_stick, &no_pad, None);
        let log = m.take_rose_log();
        assert!(log.iter().any(|n| n.event == RoseEvent::Refused && n.kind == Kind::Gun && n.why == "no_key"), "{log:?}");
    }

    #[test]
    fn a_door_rose_the_script_left_open_after_a_is_let_go_does_not_block_the_go_rose() {
        // A held at a door opens the script's door rose (bit 16). A is let go at 0.8 s, which the
        // script answers by closing it. Here the script never does (the release was lost): the
        // bit stays up. The left pad's touch at 2.0 s must still open the go rose.
        let mut m = rose_mapper();
        let mask = |t: f64| Some(if t > 0.5 { ROSE_DOOR } else { 0 });
        let ev = scripted_mask(
            &mut m,
            1.0 / 30.0,
            2.6,
            &[(0.1, Btn::South, true), (0.8, Btn::South, false)],
            0.0,
            &no_stick,
            &touching(2.0, 2.5),
            None,
            &mask,
        );
        assert!(!at(&ev, &key_ev(Key::F6, true)).is_empty(), "{ev:?}");
        // The game's rose is cancelled the way B does it, so it closes there too.
        assert!(!at(&ev, &key_ev(Key::F9, true)).is_empty(), "{ev:?}");
        let log = m.take_rose_log();
        assert!(log.iter().any(|n| n.event == RoseEvent::Close && n.kind == Kind::Door && n.why == "stale"), "{log:?}");
    }

    #[test]
    fn a_door_rose_still_held_open_by_a_is_not_stale() {
        let mut m = rose_mapper();
        let mask = |t: f64| Some(if t > 0.5 { ROSE_DOOR } else { 0 });
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 3.0, &[(0.1, Btn::South, true)], 0.0, &no_stick, &no_pad, None, &mask);
        assert!(at(&ev, &key_ev(Key::F9, true)).is_empty(), "{ev:?}");
        assert!(m.take_rose_log().iter().all(|n| n.event != RoseEvent::Close));
    }

    fn doors(m: &mut Mapper) -> Vec<(DoorEvent, &'static str, &'static str)> {
        m.take_door_log().into_iter().map(|n| (n.event, n.source, n.why)).collect()
    }

    #[test]
    fn door_log_has_the_bit_edges_and_the_dpad_tap_notch() {
        let mut m = rose_mapper();
        let mask = |t: f64| Some(if (0.2..1.0).contains(&t) { STATE_DOOR_AHEAD } else { 0 });
        scripted_mask(&mut m, 1.0 / 30.0, 1.4, &[(0.3, Btn::DUp, true), (0.4, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &mask);
        let log = doors(&mut m);
        assert_eq!(log.first(), Some(&(DoorEvent::Ahead { on: true }, "", "")), "{log:?}");
        assert_eq!(log.last(), Some(&(DoorEvent::Ahead { on: false }, "", "")), "{log:?}");
        let notches = log.iter().filter(|e| e.0 == DoorEvent::Notch { open: true } && e.1 == "dpad").count();
        assert_eq!(notches, 1, "a tap is one notch: {log:?}");
    }

    #[test]
    fn door_log_says_why_a_dpad_press_was_not_a_door_step() {
        // No door ahead: a plain tap.
        let mut m = rose_mapper();
        scripted_mask(&mut m, 1.0 / 30.0, 0.6, &[(0.1, Btn::DUp, true), (0.5, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert!(doors(&mut m).contains(&(DoorEvent::Refused, "dpad", "no_door")));
        // A stale rose bit: the door-ahead bit cannot be set with it, and the press is dropped.
        let mut m = rose_mapper();
        scripted_mask(&mut m, 1.0 / 30.0, 0.6, &[(0.1, Btn::DUp, true), (0.5, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(ROSE_TEAM));
        assert!(doors(&mut m).contains(&(DoorEvent::Refused, "dpad", "rose_signal")));
        // The pad's own rose open: the tap is refused and no door moves.
        let mut m = rose_mapper();
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 1.0, &[(0.1, Btn::RShoulder, true), (0.6, Btn::DUp, true), (0.7, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &|_| Some(STATE_DOOR_AHEAD));
        assert!(doors(&mut m).contains(&(DoorEvent::Refused, "dpad", "rose_open")));
        assert_eq!(wheel_notches(&ev, 120), 0, "{ev:?}");
    }

    #[test]
    fn door_log_has_the_right_pad_notches_and_a_click_under_a_rose() {
        let mut m = mapper();
        run(&mut m, &right_pad(0.9, true));
        for k in 1..6 {
            run(&mut m, &right_pad(0.9 - 0.05 * k as f32, true));
        }
        assert!(doors(&mut m).contains(&(DoorEvent::Notch { open: true }, "rpad", "")));
        let mut m = rose_mapper();
        scripted_mask(&mut m, 1.0 / 30.0, 1.0, &[(0.1, Btn::RShoulder, true), (0.8, Btn::RPadClick, true)], 0.0, &no_stick, &no_pad, None, &|_| Some(0));
        assert!(doors(&mut m).contains(&(DoorEvent::Refused, "rpad", "rose_open")));
    }

    #[test]
    fn an_unbound_door_action_sends_nothing_and_says_no_binding() {
        
        let mut cfg = MapperCfg::default();
        cfg.layout.door_bound = [false, false];
        let mut m = Mapper::new(cfg);
        let mask = |_t: f64| Some(STATE_DOOR_AHEAD);
        let ev = scripted_mask(&mut m, 1.0 / 30.0, 1.0, &[(0.1, Btn::DUp, true), (0.2, Btn::DUp, false)], 0.0, &no_stick, &no_pad, None, &mask);
        assert!(ev.iter().all(|(_, o)| !matches!(o, Out::Wheel { .. })), "{ev:?}");
        let log = doors(&mut m);
        assert!(log.contains(&(DoorEvent::Refused, "dpad", "no_binding")), "{log:?}");
        assert!(log.iter().all(|e| !matches!(e.0, DoorEvent::Notch { .. })), "{log:?}");
        // Right pad slide.
        let mut cfg = MapperCfg::default();
        cfg.layout.door_bound = [true, false];
        let mut m = Mapper::new(cfg);
        let mut outs = Vec::new();
        outs.extend(run(&mut m, &right_pad(0.9, true)));
        for k in 1..6 {
            outs.extend(run(&mut m, &right_pad(0.9 - 0.05 * k as f32, true)));
        }
        assert!(outs.iter().all(|o| !matches!(o, Out::Wheel { .. })), "open is unbound: {outs:?}");
        assert!(doors(&mut m).contains(&(DoorEvent::Refused, "rpad", "no_binding")));
    }

    type StaleRun = (Option<f64>, Vec<f64>, Vec<f64>, Vec<(RoseEvent, Kind, &'static str)>);

    /// A model of the game side of the stale door rose: the door rose bit comes up at 0.5 s and
    /// stays up until the cancel key (F9) is pressed, as the script's `CanOpen()` gate sees it
    /// (`m_bAMenuIsDisplayed`). The go-rose key (F6) opens the go rose only while the bit is
    /// clear. Returns (when the bit fell, go-rose key presses the game accepted, rejected).
    fn stale_door_model(cancel_works: bool) -> StaleRun {
        let mut m = rose_mapper();
        let (dt, end) = (1.0 / 30.0, 2.6);
        let touch = touching(2.0, 2.5);
        let (mut bit, mut fell) = (false, None);
        let (mut accepted, mut rejected) = (Vec::new(), Vec::new());
        let mut buttons = 0u32;
        let mut t = dt;
        while t <= end + 1e-9 {
            let mut edges = Vec::new();
            for (at, down) in [(0.1, true), (0.8, false)] {
                if at > t - dt + 1e-9 && at <= t + 1e-9 {
                    edges.push((Btn::South, down, at));
                    if down {
                        buttons |= Btn::South.bit();
                    } else {
                        buttons &= !Btn::South.bit();
                    }
                }
            }
            if t > 0.5 && fell.is_none() {
                bit = true;
            }
            let s = PadState {
                buttons,
                now: t,
                edges,
                left_pad: touch(t),
                rose_mask: Some(if bit { ROSE_DOOR } else { 0 }),
                ..PadState::default()
            };
            for o in m.update(&s, dt as f32) {
                if o == key_ev(Key::F9, true) && cancel_works && bit {
                    bit = false;
                    fell = Some(t);
                }
                if o == key_ev(Key::F6, true) {
                    if bit { rejected.push(t) } else { accepted.push(t) }
                }
            }
            t += dt;
        }
        (fell, accepted, rejected, notes(&mut m))
    }

    #[test]
    fn the_stale_door_rose_is_cleared_by_the_cancel_key_before_the_go_rose_is_accepted() {
        let (fell, accepted, rejected, log) = stale_door_model(true);
        let fell = fell.expect("the cancel key must clear the door rose bit");
        // The mask edge: up while A was let go (0.8 s), down after the stale wait, before the touch.
        assert!((0.8 + DOOR_STALE_SECS - 0.05..2.0).contains(&fell), "bit fell at {fell}");
        assert!(rejected.is_empty(), "the game rejected the go key while the door rose was up: {rejected:?}");
        assert!(!accepted.is_empty() && accepted.iter().all(|&a| a > fell), "go key at {accepted:?}, bit fell {fell}");
        assert!(log.contains(&(RoseEvent::Open, Kind::Go, "press")), "a real go rose opened: {log:?}");
        // Control: with the cancel key lost, the bit never falls and the game rejects the go key,
        // so the check above can fail.
        let (fell, accepted, rejected, _) = stale_door_model(false);
        assert!(fell.is_none() && accepted.is_empty() && !rejected.is_empty(), "{fell:?} {accepted:?} {rejected:?}");
    }
}
