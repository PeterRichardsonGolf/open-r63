//! The default button layout, against Raven Shield's own default key bindings.
//!
//! Each binding names the game action it relies on (the alias in `[Engine.Input]` of the
//! game's `DefUser.ini`); a test checks the key really is bound to that action by default.

use crate::keys::Key;
pub use crate::keys::{MOUSE_NAMES, WHEEL_NAMES};

/// A digital input on the pad. Triggers are analog; the mapper thresholds them into
/// `LTrigger` and `RTrigger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// The face buttons by their printed label (A, B, X, Y); the SDL reader maps each
    /// position to its label, so they follow what is on the pad.
    South,
    East,
    West,
    North,
    Back,
    Start,
    LShoulder,
    RShoulder,
    LStick,
    RStick,
    DUp,
    DDown,
    DLeft,
    DRight,
    /// The grips under the pad: SDL's paddles 1 (upper) and 2 (lower) per side.
    LGrip1,
    RGrip1,
    LGrip2,
    RGrip2,
    LTrigger,
    RTrigger,
    /// The left trackpad pressed in (a click, not a touch): SDL raw joystick button 17 on the
    /// 2026 Steam Controller (probed on SDL 3.4.20, Bluetooth).
    LPadClick,
    /// The right trackpad pressed in: raw joystick button 16 (probed with the left one).
    RPadClick,
    /// The `...` button of the 2026 Steam Controller: raw joystick button 11 (probed on SDL
    /// 3.4.20, Bluetooth). SDL's gamepad mapping does not expose it. No action is bound yet.
    Misc,
}

impl Btn {
    pub const fn bit(self) -> u32 {
        1 << self as u32
    }

    /// Every digital input, in bit order.
    pub const ALL: [Btn; 23] = [
        Btn::South,
        Btn::East,
        Btn::West,
        Btn::North,
        Btn::Back,
        Btn::Start,
        Btn::LShoulder,
        Btn::RShoulder,
        Btn::LStick,
        Btn::RStick,
        Btn::DUp,
        Btn::DDown,
        Btn::DLeft,
        Btn::DRight,
        Btn::LGrip1,
        Btn::RGrip1,
        Btn::LGrip2,
        Btn::RGrip2,
        Btn::LTrigger,
        Btn::RTrigger,
        Btn::LPadClick,
        Btn::RPadClick,
        Btn::Misc,
    ];

    /// The inputs the SDL reader takes from raw joystick buttons: the Steam Controller's trackpad
    /// clicks and its `...` button.
    pub const RAW: [i32; 3] = [17, 16, 11];

    /// The input read from a Steam Controller raw joystick button, if it is one of [`Btn::RAW`].
    pub const fn from_raw(i: i32) -> Option<Btn> {
        match i {
            17 => Some(Btn::LPadClick),
            16 => Some(Btn::RPadClick),
            11 => Some(Btn::Misc),
            _ => None,
        }
    }
}

/// What a binding presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Key(Key),
    /// 0 left, 1 right, 2 middle, 3 and 4 the side buttons.
    Mouse(u8),
    /// The mouse wheel: up (true) or down. Held, it turns one notch at a time.
    Wheel(bool),
}

impl Target {
    /// The name in the game's `[Engine.Input]` section.
    pub fn name(self) -> &'static str {
        match self {
            Target::Key(k) => k.ini_name(),
            Target::Mouse(n) => MOUSE_NAMES[usize::from(n)],
            Target::Wheel(up) => WHEEL_NAMES[usize::from(up)],
        }
    }
}

/// A pad control bound to a key or mouse button, with the game action it is meant to hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub target: Target,
    pub action: &'static str,
}

const fn key(k: Key, action: &'static str) -> Binding {
    Binding {
        target: Target::Key(k),
        action,
    }
}

const fn wheel(up: bool, action: &'static str) -> Binding {
    Binding {
        target: Target::Wheel(up),
        action,
    }
}

const fn mouse(b: u8, action: &'static str) -> Binding {
    Binding {
        target: Target::Mouse(b),
        action,
    }
}

#[derive(Debug, Clone)]
pub struct Layout {
    /// Held while the control is held.
    pub buttons: Vec<(Btn, Binding)>,
    /// Left stick: up, left, down, right.
    pub movement: [Binding; 4],
    /// The command wheel's inner ring, clockwise from up. Only the first `count` entries are used
    /// (4-way uses 0, 2, 4, 6 of the 8).
    pub regions: [Binding; 8],
    /// B: a tap toggles stand and crouch, a hold goes prone (lower, raise posture keys).
    pub posture: [Binding; 2],
    /// Y: a tap switches between these two; a hold opens the inventory wheel (held while Y is).
    pub weapons: [Binding; 2],
    pub inventory: Binding,
    /// L3/R3 while aiming: lean left/right, toggled (the same side again stands up straight).
    pub lean: [Binding; 2],
    /// X: a tap reloads, a hold interacts (held while X is).
    pub reload: Binding,
    pub interact: Binding,
    /// L3 (not aiming): sprint, held until the move stick returns to centre or L3 again. With
    /// [`Layout::tactical_sprint`], an L3 double-click double-taps it (Tactical Sprint).
    pub run: Binding,
    /// LT: hold to aim. Vanilla Zoom is a toggle, so it is tapped on press and on release.
    pub zoom: Binding,
    /// View (Back): a tap shows the team status, a hold shows the operative selector (held while
    /// the button is).
    pub status: Binding,
    pub operative: Binding,
    /// Right trackpad pressed in and slid: close and open a door, one mouse-wheel notch per
    /// step of travel.
    pub door: [Binding; 2],
    /// Whether the profile really binds each of [`Layout::door`]'s actions (close, open). The
    /// pad never sends a default wheel step for an action nothing is bound to: the game would
    /// run whatever the wheel does instead. [`Layout::resolve`] clears it.
    pub door_bound: [bool; 2],
    /// The team switch, previous then next (D-pad left and right held): the profile's keys for
    /// `PreviousTeam` and `NextTeam` (stock PageDown, PageUp).
    pub team_switch: [Binding; 2],
    /// Whether the profile binds each of [`Layout::team_switch`]'s actions; a hold with none is refused.
    pub team_switch_bound: [bool; 2],
    /// The map's zoom keys, out then in (D-pad left and right while the map is up).
    pub map_zoom: [Binding; 2],
    /// The rules of engagement and gadgets one and two, as the profile binds them. No pad input sends
    /// them since the View shift was removed; the gear rose carries the gadgets.
    pub roe: Binding,
    pub gadget: [Binding; 2],
    /// `SmartPadHint`, when the profile binds it: held while the pad is in use (see [`PAD_HINT_KEY`]).
    pub pad_hint: Option<Binding>,
    /// `SmartRoe`, when the profile binds it: the mod's ROE cycle with a caption (D-pad up tapped
    /// away from a door, see [`ROE_KEY`]). Without it the tap sends [`Layout::roe`].
    pub smart_roe: Option<Binding>,
    /// The faster door move (`SpeedUpDoor`, the middle mouse button). No pad input holds it now
    /// (door moves are D-pad taps and the right pad's slide); it stays resolved from the profile.
    pub speed_door: Binding,
    /// The wheel's outer ring (clockwise from up), filled with the mod commands the profile
    /// binds: AdvancedCommands' `_EX` functions ([`OUTER_ACTIONS`]).
    pub regions_outer: [Option<Binding>; 8],
    /// The mod's point-aim key (`SmartPointAim`), when the profile binds it: R3 while not aiming.
    pub cant: Option<Binding>,
    /// RB tapped: the Zulu go code, sent at once.
    pub zulu: Binding,
    /// `SmartRoseCancel`, the key that closes any of the mod's open roses with no action (B).
    pub rose_cancel: Option<Binding>,
    /// `SmartCommand`, the mod's command key: an LB tap sends it. `None`: an LB tap does nothing.
    pub smart_command: Option<Binding>,
    /// `SmartAim`: pressed at the moment of an LB tap, before the double-tap window, so the command
    /// that goes out a window later acts on what the crosshair was on at the tap. `None`: no sample.
    pub smart_aim: Option<Binding>,
    /// The key of the script's command rose (`SmartGoRose`). In single player it opens the
    /// smart-target TEAM page (a toggle: the key goes down and up once); in multiplayer it is the
    /// go-code rose drawn with the game's own rose code, held while RB is held past its hold time
    /// or while a finger is on the left pad, the mouse deltas picking the entry and the release
    /// firing it. With a page up (mask 4096) an RB held past its hold time taps it once. `None`:
    /// no such mod, and the host-drawn wheel is used instead.
    pub rose: Option<Binding>,
    /// The key of the vanilla team rose, opened for whatever is under the crosshair: the mod's
    /// exec (`SmartTeamRose`, bound to a spare key). LB held presses it. `None`: no such mod, and
    /// LB holds the Action key instead, which opens the same rose through the Action key's own
    /// path.
    pub team_rose: Option<Binding>,
    /// The key of the gun rose (the mod's exec, `SmartGunRose`): X held presses it. `None`: no
    /// gun rose, and X held does nothing (a tap still reloads).
    pub gun_rose: Option<Binding>,
    /// The key of the gear rose (the mod's exec, `SmartGearRose`): Y held presses it. `None`: Y
    /// held opens the pack's weapon wheel (key `6` held) as before.
    pub gear_rose: Option<Binding>,
    /// Action menu (LB held, then the d-pad flicks the mouse; RB right-clicks): the right
    /// click is "queue on Zulu". The left click (RT, already fire) executes.
    pub wheel_queue: Binding,
    /// Zoom is held while aiming, not tapped (a mod such as the Community Edition's
    /// R6InputModes with `bHoldAim=True` aims only while the Zoom key is down).
    pub hold_aim: bool,
    /// The Community Edition's Tactical Sprint (`R6ModernHandling`, a double tap of Run): its
    /// double-tap window in seconds (`RunDoubleTapSeconds`, as the script clamps it). An L3
    /// double-click then sends Run as a double tap the script sees. `None`: no such mod, and a
    /// double-click is two plain run toggles.
    pub tactical_sprint: Option<f64>,
}

/// The key the launcher binds to `RegroupOnMe` in the overlay's `user.ini`.
pub const REGROUP_KEY: Key = Key::Num0;
/// The game's own fall-in order, which its default profile binds to no key.
pub const REGROUP_ACTION: &str = "RegroupOnMe";

/// The key the launcher binds to `SmartGoRose` (the smart-target mod's go-code rose): key down
/// opens it, key up fires the highlighted entry.
pub const GO_ROSE_KEY: Key = Key::F6;

/// The key the launcher binds to `SmartCommand` (the smart-target mod's one-tap context order:
/// stack up at a door, move, the game's order for an object, or fall in). Pad LB tap.
pub const COMMAND_KEY: Key = Key::F5;

/// The key the launcher binds to `SmartAim` (see [`SMART_AIM_ACTION`]). The Community Edition binds
/// F4 to a multiplayer drawing tool; the launcher takes it over for this.
pub const AIM_KEY: Key = Key::F4;

/// The key the launcher binds to `SmartTeamRose` (the smart-target mod's team rose on its own
/// key, for the pad's team-orders button): key down opens the game's team rose for whatever is
/// under the crosshair, key up fires the highlighted entry. Not F7: the Community Edition's tuning
/// panel opens on it ([`RAW_READ_KEYS`]).
pub const TEAM_ROSE_KEY: Key = Key::SingleQuote;
/// The default before that, for a profile where the player uses [`TEAM_ROSE_KEY`] for something else.
pub const OLD_TEAM_ROSE_KEY: Key = Key::F7;

/// The key the launcher binds to `SmartGunRose` (the weapon rose): key down opens it, key up
/// fires the highlighted entry. Not F8: the Community Edition's sight alignment editor opens on it.
pub const GUN_ROSE_KEY: Key = Key::GreyStar;
/// The default before that, as [`OLD_TEAM_ROSE_KEY`].
pub const OLD_GUN_ROSE_KEY: Key = Key::F8;

/// The key the launcher binds to `SmartGearRose` (the equipment rose: primary, secondary and the
/// two gadgets, labelled with what the operator carries). Pad Y hold.
pub const GEAR_ROSE_KEY: Key = Key::NumPad0;

/// The key the launcher binds to `SmartRoseCancel`: closes any of the mod's open roses with no
/// action (the pad's B).
pub const ROSE_CANCEL_KEY: Key = Key::F9;

/// The key the launcher binds to `SmartPadHint`: held while the pad has been used lately (the
/// last [`PAD_HINT_SECS`]), so the mod's on-screen hints name pad inputs; released after, so they
/// name keys and mouse.
pub const PAD_HINT_KEY: Key = Key::NumPad3;
pub const PAD_HINT_ACTION: &str = "SmartPadHint";
pub const PAD_HINT_SECS: f64 = 5.0;

/// The key the launcher binds to `SmartPointAim` (the mod's point-aim toggle): R3 from the hip
/// taps it. Not NumPad1, which the pack's desktop tasks read raw ([`RAW_READ_KEYS`]).
pub const POINT_AIM_KEY: Key = Key::F11;

/// The key the launcher binds to `SmartRoe` (the mod's ROE cycle, with a caption): a D-pad up tap
/// away from a door sends it. Free in the overhaul profile, not read raw.
pub const ROE_KEY: Key = Key::NumPad4;
pub const ROE_ACTION: &str = "SmartRoe";

impl Layout {
    /// The same layout on the keys the player's profile really binds to each action. The
    /// defaults assume `DefUser.ini`, but a profile can rebind anything (a modern profile has
    /// Zoom on the right mouse button and Run on Shift, Reload on R). `ini` is the profile's
    /// `[Engine.Input]` table as lower-case key name to action. A binding keeps its default
    /// key when that key still does the action, takes the first key that does otherwise, and
    /// keeps the default when no key does.
    pub fn resolve(&self, ini: &std::collections::HashMap<String, String>) -> Layout {
        let pick = |b: &Binding| -> Binding {
            let mut found = targets_for(ini, b.action);
            let first = found.next();
            if first == Some(b.target) || found.any(|t| t == b.target) {
                return *b;
            }
            Binding {
                target: first.unwrap_or(b.target),
                action: b.action,
            }
        };
        let mut l = self.clone();
        for (_, b) in &mut l.buttons {
            *b = pick(b);
        }
        for b in l
            .movement
            .iter_mut()
            .chain(l.regions.iter_mut())
            .chain(l.posture.iter_mut())
            .chain(l.weapons.iter_mut())
            .chain(l.lean.iter_mut())
        {
            *b = pick(b);
        }
        for b in [
            &mut l.inventory,
            &mut l.reload,
            &mut l.interact,
            &mut l.run,
            &mut l.zoom,
            &mut l.status,
            &mut l.operative,
            &mut l.zulu,
        ] {
            *b = pick(b);
        }
        for b in l.door.iter_mut().chain(l.map_zoom.iter_mut()).chain(l.gadget.iter_mut()) {
            *b = pick(b);
        }
        l.speed_door = pick(&l.speed_door);
        l.roe = pick(&l.roe);
        for (bound, b) in l.door_bound.iter_mut().zip(&self.door) {
            *bound = targets_for(ini, b.action).next().is_some();
        }
        for b in &mut l.team_switch {
            *b = pick(b);
        }
        for (bound, b) in l.team_switch_bound.iter_mut().zip(&self.team_switch) {
            *bound = targets_for(ini, b.action).next().is_some();
        }
        l
    }

    /// One line per door direction for the startup log: the action and the key it resolved to,
    /// or that nothing is bound (the pad then sends no door step and logs `no_binding`).
    pub fn door_report(&self) -> Vec<String> {
        self.door
            .iter()
            .zip(self.door_bound)
            .map(|(b, bound)| {
                if bound {
                    format!("{} on {}", b.action, b.target.name())
                } else {
                    format!("{}: no binding in the profile, the pad's door step is unavailable", b.action)
                }
            })
            .collect()
    }

    /// Adds what the player's mods give the pad, read from the profile (`profile` is the
    /// `user.ini` text) and the mod's own ini: the first key the profile binds to each mod
    /// action. A profile that binds none of them leaves the layout as it is.
    pub fn with_mods(&self, profile: &str) -> Layout {
        let ini = input_section(profile);
        let mut l = self.clone();
        let bound = |action: &'static str| {
            targets_for(&ini, action).next().map(|target| Binding { target, action })
        };
        for (slot, action) in l.regions_outer.iter_mut().zip(OUTER_ACTIONS) {
            *slot = bound(action);
        }
        l.rose = bound(ROSE_ACTION);
        l.team_rose = bound(TEAM_ROSE_ACTION);
        l.gun_rose = bound(GUN_ROSE_ACTION);
        l.gear_rose = bound(GEAR_ROSE_ACTION);
        l.rose_cancel = bound(ROSE_CANCEL_ACTION);
        l.smart_command = bound(SMART_COMMAND_ACTION);
        l.smart_aim = bound(SMART_AIM_ACTION);
        l.cant = bound(POINT_AIM_ACTION);
        l.pad_hint = bound(PAD_HINT_ACTION);
        l.smart_roe = bound(ROE_ACTION);
        l
    }

    /// Takes out what [`Layout::with_mods`] read for the smart-target mod: the profile still has its
    /// keys, but the mod is not running.
    pub fn clear_smart_target(&mut self) {
        for slot in [
            &mut self.rose,
            &mut self.team_rose,
            &mut self.gun_rose,
            &mut self.gear_rose,
            &mut self.rose_cancel,
            &mut self.smart_command,
            &mut self.smart_aim,
            &mut self.cant,
            &mut self.pad_hint,
            &mut self.smart_roe,
        ] {
            *slot = None;
        }
    }

    /// With AdvancedCommands as the console: the lower grips send its member switch
    /// (`PreviousMember_EX`, `NextMember_EX`), which puts the team on hold first, so switching
    /// operator does not regroup the team. A grip whose `_EX` action the profile does not bind
    /// keeps the game's own switch.
    pub fn use_advanced_member_swap(&mut self) {
        for (btn, slot) in [(Btn::LGrip2, 4), (Btn::RGrip2, 5)] {
            if let Some(adv) = self.regions_outer[slot] {
                for (b, bind) in self.buttons.iter_mut() {
                    if *b == btn {
                        *bind = adv;
                    }
                }
            }
        }
    }

    /// The fall-in binding: the inner ring's west slot (an RB tap, and the host wheel's slice).
    pub fn regroup(&self) -> Binding {
        self.regions[6]
    }

    /// The team-hold binding (a D-pad down tap away from a door; a hold is the map).
    pub fn team_hold(&self) -> Binding {
        self.regions[5]
    }

    /// Whether the outer ring of the wheel has anything on it.
    pub fn has_outer(&self) -> bool {
        self.regions_outer.iter().any(Option::is_some)
    }

    /// The bindings that differ from `other`, as `Action: old -> new` lines (for the log).
    pub fn rebinds_from(&self, other: &Layout) -> Vec<String> {
        let all = |l: &Layout| -> Vec<Binding> {
            l.all().copied().collect::<Vec<_>>()
        };
        all(other)
            .iter()
            .zip(all(self))
            .filter(|(a, b)| a.target != b.target)
            .map(|(a, b)| format!("{}: {} -> {}", a.action, a.target.name(), b.target.name()))
            .collect()
    }

    /// Rainbow Six Siege's console layout on Raven Shield's default keys.
    pub fn default_rs3() -> Self {
        use Btn::*;
        Self {
            buttons: vec![
                (RTrigger, mouse(0, "PrimaryFire")),
                // A: the player's Action key, passed straight through (no timing: defusing and
                // progress bars need it held).
                (South, key(Key::Space, "Action")),
                // The D-pad: night vision and map (held 0.4 s; a tap at a door is a door notch),
                // sniper control and skip waypoint (taps, on release; held 0.4 s they are the previous
                // and next team, `team_switch`). Rate of fire is in the gun rose.
                (DUp, key(Key::Num5, "ToggleNightVision")),
                (DLeft, key(Key::T, "ToggleSniperControl")),
                (DDown, key(Key::G, "ToggleMap")), // held 0.4 s; a tap is team hold or a door notch
                (DRight, key(Key::N, "SkipDestination")),
                (Start, key(Key::Escape, "Menu")),
                (LGrip1, key(Key::Ctrl, "FluidPosture")),
                (RGrip1, key(Key::Alt, "SecondaryFire")),
                (LGrip2, key(Key::Home, "PreviousMember")),
                (RGrip2, key(Key::End, "NextMember")),
            ],
            movement: [
                key(Key::W, "MoveForward"),
                key(Key::A, "StrafeLeft"),
                key(Key::S, "MoveBackward"),
                key(Key::D, "StrafeRight"),
            ],
            regions: [
                key(Key::J, "GoCodeAlpha"),
                key(Key::K, "GoCodeBravo"),
                key(Key::L, "GoCodeCharlie"),
                key(Key::Comma, "GoCodeZulu"),
                key(Key::H, "ToggleAllTeamsHold"),
                key(Key::R, "ToggleTeamHold"),
                // Fall in. The default profile leaves its key unbound; the launcher writes the
                // binding into the overlay's `user.ini`.
                key(REGROUP_KEY, REGROUP_ACTION),
                key(Key::PageUp, "NextTeam"),
            ],
            posture: [key(Key::X, "LowerPosture"), key(Key::C, "RaisePosture")],
            weapons: [
                key(Key::Num1, "PrimaryWeapon"),
                key(Key::Num2, "SecondaryWeapon"),
            ],
            inventory: key(Key::Num6, "InventoryMenu"),
            lean: [key(Key::Q, "PeekLeft"), key(Key::E, "PeekRight")],
            reload: key(Key::Z, "Reload"),
            interact: key(Key::Space, "Action"),
            run: mouse(1, "Run"),
            zoom: key(Key::Shift, "Zoom"),
            status: key(Key::Num8, "TeamsStatus"),
            operative: key(Key::Num7, "OperativeSelector"),
            door: [
                wheel(false, "GraduallyCloseDoor"),
                wheel(true, "GraduallyOpenDoor"),
            ],
            map_zoom: [key(Key::RightBracket, "MapZoomOut"), key(Key::LeftBracket, "MapZoomIn")],
            roe: key(Key::F, "RulesOfEngagement"),
            gadget: [key(Key::Num3, "GadgetOne"), key(Key::Num4, "GadgetTwo")],
            pad_hint: None,
            smart_roe: None,
            door_bound: [true, true],
            team_switch: [key(Key::PageDown, "PreviousTeam"), key(Key::PageUp, "NextTeam")],
            team_switch_bound: [true, true],
            speed_door: mouse(2, "SpeedUpDoor"),
            regions_outer: [None; 8],
            cant: None,
            zulu: key(Key::Comma, "GoCodeZulu"),
            rose_cancel: None,
            smart_command: None,
            smart_aim: None,
            rose: None,
            team_rose: None,
            gun_rose: None,
            gear_rose: None,
            hold_aim: false,
            tactical_sprint: None,
            wheel_queue: mouse(1, "Run"),
        }
    }

    /// Every binding with its human label, for the design doc and the dev view.
    pub fn all(&self) -> impl Iterator<Item = &Binding> {
        self.buttons
            .iter()
            .map(|(_, b)| b)
            .chain(self.movement.iter())
            .chain(self.regions.iter())
            .chain(self.posture.iter())
            .chain(self.weapons.iter())
            .chain(self.lean.iter())
            .chain(self.door.iter())
            .chain(self.map_zoom.iter())
            .chain(self.gadget.iter())
            .chain([&self.speed_door, &self.zulu, &self.roe])
            .chain([
                &self.reload,
                &self.interact,
                &self.run,
                &self.inventory,
                &self.zoom,
                &self.status,
                &self.operative,
            ])
    }
}

/// The mod actions of the wheel's outer ring, clockwise from up: AdvancedCommands' `exec`
/// functions (its console class `AdvancedConsole`; see the pack's manual by Twi). `SelectTeam_EX`
/// bare deselects every selected operator. `SnipersFree_EX`, `SnipersTag_EX`, `MoveOut_EX` (done by
/// `Action_EX` itself), `NoHud_EX` and `Debug_EX` are not on the wheel.
pub const OUTER_ACTIONS: [&str; 8] = [
    "Action_EX",
    "Cover_EX",
    "Hold_EX",
    "SelectTeam_EX",
    "PreviousMember_EX",
    "NextMember_EX",
    "PreviousTeam_EX",
    "NextTeam_EX",
];

/// The `[Engine.Input]` action of the rose key: the smart-target mod's go-code rose alias. A
/// profile that binds it (the launcher binds [`GO_ROSE_KEY`] when the mod is on, or
/// `RS3_PAD_ROSE_KEY`, see the launcher) turns the rose on.
pub const ROSE_ACTION: &str = "SmartGoRose";

/// The `[Engine.Input]` action of the team rose key (LB held). A placeholder name until the mod
/// helper confirms its own; a profile that binds it turns the key path on.
pub const TEAM_ROSE_ACTION: &str = "SmartTeamRose";

/// The `[Engine.Input]` action of the gun rose key (X held).
pub const GUN_ROSE_ACTION: &str = "SmartGunRose";
/// The mod's point-aim toggle (Modern Handling's pose), on its own key: R3 from the hip.
pub const POINT_AIM_ACTION: &str = "SmartPointAim";

/// The `[Engine.Input]` action of the gear rose key (Y held).
pub const GEAR_ROSE_ACTION: &str = "SmartGearRose";

/// The `[Engine.Input]` action of the rose cancel key (B while a rose is open).
pub const ROSE_CANCEL_ACTION: &str = "SmartRoseCancel";

/// The `[Engine.Input]` action of the mod's command key (an LB tap).
pub const SMART_COMMAND_ACTION: &str = "SmartCommand";

/// The `[Engine.Input]` action of the aim sample key (an LB tap presses it at once).
pub const SMART_AIM_ACTION: &str = "SmartAim";

/// The key `RS3_PAD_ROSE_KEY=default` stands for: the mod's own rose key.
pub const ROSE_PLACEHOLDER_KEY: Key = GO_ROSE_KEY;

/// Keys the pack's scripts read raw (`IK_*` in the source text embedded in its packages, found by
/// scanning `R6*.u` of the Community Edition layers), so no ini binding of ours may take them: a
/// key we bind to an exec still reaches those scripts, and the exec would fire with it.
/// `I`: Weapon Inspect (R6ModernHandling). `H`: R6CinematicObserver. `1`, `5`, `Space`, `NumPad1`,
/// `NumPad5`: the Intel and wire-defusal desktop tasks. `Minus`, `GreyMinus`: R6MenuSong. `F10`:
/// R6SupplyHub. `Tilde`: the final kill cam. `Tab`: R6Terrorism. `Slash`: Modern Handling's
/// point-aim key (`WeaponCantKey`, configurable). `F7`: Modern Handling's tuning panel. `F8`: the
/// sight alignment editor, with a gun that has one. The whole list, with the keys read only inside a
/// panel or by a mod's own game mode, is in `docs/re/keys-in-use.md`.
pub const RAW_READ_KEYS: [&str; 14] = [
    "I", "H", "1", "5", "Space", "NumPad1", "NumPad5", "Minus", "GreyMinus", "F10", "Tilde", "Tab", "F7", "F8",
];

/// Spare keys the launcher binds to those actions in the overlay's profile when the profile's
/// console is AdvancedConsole (a key is only used when the profile leaves it empty).
pub const OUTER_KEYS: [Key; 8] = [
    Key::Num9,
    Key::Insert,
    Key::M,
    Key::O,
    Key::P,
    Key::Period,
    Key::Semicolon,
    Key::Backslash,
];

/// Every key, mouse button and wheel direction the profile binds to `action`.
fn targets_for<'a>(
    ini: &'a std::collections::HashMap<String, String>,
    action: &'a str,
) -> impl Iterator<Item = Target> + 'a {
    let does = move |name: &str| {
        ini.get(&name.to_ascii_lowercase())
            .is_some_and(|v| v.eq_ignore_ascii_case(action))
    };
    Key::ALL
        .into_iter()
        .filter(move |k| does(k.ini_name()))
        .map(Target::Key)
        .chain(
            MOUSE_NAMES
                .iter()
                .enumerate()
                .filter(move |(_, n)| does(n))
                .map(|(i, _)| Target::Mouse(i as u8)),
        )
        .chain(
            [false, true]
                .into_iter()
                .filter(move |&up| does(WHEEL_NAMES[usize::from(up)]))
                .map(Target::Wheel),
        )
}

/// The profile's aliases as (alias name, command), from the `Aliases[n]=(Command="..",Alias="..")`
/// lines of `[Engine.Input]`.
pub fn alias_commands(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        } else if inside && line.starts_with("Aliases[") {
            let field = |name: &str| {
                let at = line.find(&format!("{name}=\""))? + name.len() + 2;
                let rest = &line[at..];
                Some(rest[..rest.find('"')?].to_owned())
            };
            if let (Some(c), Some(a)) = (field("Command"), field("Alias"))
                && !a.is_empty()
                && a != ")"
            {
                out.push((a, c.trim().to_owned()));
            }
        }
    }
    out
}

/// The `[Engine.Input]` key to action table of a `user.ini` text (keys in lower case).
pub fn input_section(text: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        } else if inside
            && !line.starts_with("Aliases[")
            && let Some((k, v)) = line.split_once('=')
        {
            map.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_ascii_lowercase(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn raw_button_eleven_is_the_steam_controller_misc_button() {
        assert_eq!(Btn::from_raw(11), Some(Btn::Misc));
        assert_eq!(Btn::from_raw(16), Some(Btn::RPadClick));
        assert_eq!(Btn::from_raw(17), Some(Btn::LPadClick));
        assert_eq!(Btn::from_raw(12), None);
    }

    #[test]
    fn every_button_has_its_own_bit() {
        let all = Btn::ALL.iter().fold(0u32, |m, b| m | b.bit());
        assert_eq!(all.count_ones() as usize, Btn::ALL.len());
        assert!(Btn::ALL.contains(&Btn::Misc));
    }

    #[test]
    fn a_rebound_profile_moves_the_pad_to_the_keys_it_really_uses() {
        // The player's own profile: Reload on R, team hold on Z, Zoom on the right mouse
        // button and Run on Shift.
        let l = Layout::default_rs3().resolve(&profile(&[
            ("R", "Reload"),
            ("Z", "ToggleTeamHold"),
            ("RightMouse", "Zoom"),
            ("Shift", "Run"),
            ("X", "LowerPosture"),
        ]));
        assert_eq!(l.reload.target, Target::Key(Key::R));
        assert_eq!(l.zoom.target, Target::Mouse(1));
        assert_eq!(l.run.target, Target::Key(Key::Shift));
        assert_eq!(l.posture[0].target, Target::Key(Key::X), "unchanged stays");
        // The command pad's team-hold sector follows too.
        assert_eq!(l.regions[5].target, Target::Key(Key::Z));
    }

    #[test]
    fn a_door_action_the_profile_does_not_bind_is_unavailable_not_a_default_wheel_step() {
        let d = Layout::default_rs3();
        assert_eq!(d.door_bound, [true, true], "the stock layout assumes DefUser");
        // Only the open action is bound (on a key): close has nothing, so it is unbound.
        let l = d.resolve(&profile(&[("PageUp", "GraduallyOpenDoor")]));
        assert_eq!(l.door_bound, [false, true]);
        assert_eq!(l.door[1].target, Target::Key(Key::PageUp));
        // Nothing bound: both unavailable, and the startup report says so.
        let l = d.resolve(&profile(&[("A", "Fire")]));
        assert_eq!(l.door_bound, [false, false]);
        let r = l.door_report();
        assert!(r.iter().all(|s| s.contains("no binding")), "{r:?}");
        let r = d.door_report();
        assert!(r[0].contains("GraduallyCloseDoor") && r[0].contains("MouseWheelDown"), "{r:?}");
    }

    #[test]
    fn the_door_steps_are_wheel_notches_and_follow_a_rebound_profile() {
        let d = Layout::default_rs3();
        assert_eq!(d.door[0].target, Target::Wheel(false));
        assert_eq!(d.door[0].action, "GraduallyCloseDoor");
        assert_eq!(d.door[1].target, Target::Wheel(true));
        assert_eq!(d.door[1].action, "GraduallyOpenDoor");
        assert_eq!(Target::Wheel(true).name(), "MouseWheelUp");
        // A profile with the door actions swapped onto the other wheel directions.
        let l = d.resolve(&profile(&[
            ("MouseWheelDown", "GraduallyOpenDoor"),
            ("MouseWheelUp", "GraduallyCloseDoor"),
        ]));
        assert_eq!(l.door[1].target, Target::Wheel(false));
        assert_eq!(l.door[0].target, Target::Wheel(true));
    }

    const CE_PROFILE: &str = "[Engine.Input]\n\
        Aliases[18]=(Command=\"modweapon 1\",Alias=\"rmr\")\n\
        Aliases[19]=(Command=\"modweapon 0\",Alias=\"irons\")\n\
        Aliases[22]=(Command=\"set controller fovangle 90\",Alias=\"fov\")\n\
        Equals=rmr\nMinus=irons\nNumPad0=fov\nT=Action_EX\nG=Hold_EX\nZ=ToggleTeamHold\n";

    #[test]
    fn point_aim_is_its_own_key_not_the_handling_cant_key() {
        // The profile line the launcher seeds makes `cant` that key.
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nF11=SmartPointAim\n");
        assert_eq!(l.cant.map(|b| b.target), Some(Target::Key(POINT_AIM_KEY)));
        assert_eq!(l.cant.map(|b| b.action), Some(POINT_AIM_ACTION));
        // Modern Handling's own WeaponCantKey (`/`, which matches no key) is no longer used.
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nSlash=WeaponCantKey\n");
        assert!(l.cant.is_none());
    }

    #[test]
    fn the_pad_finds_its_button_on_every_key_and_mouse_button() {
        use crate::keys::Input;
        for i in Input::all() {
            let l = Layout::default_rs3().with_mods(&format!("[Engine.Input]\n{}=SmartPointAim\n", i.ini_name()));
            let want = match i {
                Input::Key(k) => Target::Key(k),
                Input::Mouse(b) => Target::Mouse(b),
                Input::Wheel(up) => Target::Wheel(up),
            };
            assert_eq!(l.cant.map(|b| b.target), Some(want), "{i:?}");
            assert_eq!(want.name(), i.ini_name());
        }
    }

    #[test]
    fn mod_bindings_are_found_in_the_profile_and_in_the_mod_ini() {
        let l = Layout::default_rs3().with_mods(CE_PROFILE);
        assert!(l.has_outer());
        assert_eq!(l.regions_outer[0].map(|b| b.target), Some(Target::Key(Key::T)));
        assert_eq!(l.regions_outer[2].map(|b| b.target), Some(Target::Key(Key::G)));
        assert!(l.regions_outer[1].is_none() && l.regions_outer[3].is_none(), "unbound mod actions stay off the wheel");
    }

    #[test]
    fn with_advanced_commands_the_lower_grips_switch_members_without_a_regroup() {
        let profile = "[Engine.Input]\nP=PreviousMember_EX\nPeriod=NextMember_EX\n";
        let mut l = Layout::default_rs3().with_mods(profile);
        l.use_advanced_member_swap();
        let grip = |b: Btn| l.buttons.iter().find(|(x, _)| *x == b).map(|(_, bind)| *bind);
        assert_eq!(grip(Btn::LGrip2).map(|b| b.action), Some("PreviousMember_EX"));
        assert_eq!(grip(Btn::LGrip2).map(|b| b.target), Some(Target::Key(Key::P)));
        assert_eq!(grip(Btn::RGrip2).map(|b| b.action), Some("NextMember_EX"));

        // Without those bindings the grips keep the game's own member switch.
        let mut v = Layout::default_rs3().with_mods("[Engine.Input]\n");
        v.use_advanced_member_swap();
        let grip = |b: Btn| v.buttons.iter().find(|(x, _)| *x == b).map(|(_, bind)| bind.action);
        assert_eq!(grip(Btn::LGrip2), Some("PreviousMember"));
        assert_eq!(grip(Btn::RGrip2), Some("NextMember"));
    }

    #[test]
    fn the_rose_key_comes_from_the_profile_and_is_off_without_one() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nF6=SmartGoRose\n");
        assert_eq!(l.rose.map(|b| b.target), Some(Target::Key(Key::F6)));
        assert_eq!(l.rose.map(|b| b.action), Some(ROSE_ACTION));
        assert!(Layout::default_rs3().with_mods("[Engine.Input]\n").rose.is_none());
    }

    #[test]
    fn no_key_we_bind_to_a_mod_exec_is_one_the_pack_reads_raw() {
        let taken = |k: Key| RAW_READ_KEYS.iter().any(|r| r.eq_ignore_ascii_case(k.ini_name()));
        for k in OUTER_KEYS {
            assert!(!taken(k), "{} is read raw by the pack", k.ini_name());
        }
        for k in [GO_ROSE_KEY, TEAM_ROSE_KEY, GUN_ROSE_KEY, GEAR_ROSE_KEY, ROSE_CANCEL_KEY, COMMAND_KEY, AIM_KEY, REGROUP_KEY, ROSE_PLACEHOLDER_KEY, POINT_AIM_KEY, ROE_KEY] {
            assert!(!taken(k), "{} is read raw by the pack", k.ini_name());
        }
        // F10 is the dev overlay's and the supply hub's; the mod's F-keys stay clear of it.
        assert!(RAW_READ_KEYS.contains(&"F10"));
        // And the keys are all distinct.
        let mut all: Vec<&str> = OUTER_KEYS.iter().map(|k| k.ini_name()).collect();
        all.extend([GO_ROSE_KEY, TEAM_ROSE_KEY, GUN_ROSE_KEY, GEAR_ROSE_KEY, ROSE_CANCEL_KEY, COMMAND_KEY, AIM_KEY, POINT_AIM_KEY, ROE_KEY, PAD_HINT_KEY].map(|k| k.ini_name()));
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "a key is bound twice");
    }

    #[test]
    fn the_cancel_and_command_keys_come_from_the_profile() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nF9=SmartRoseCancel\nF5=SmartCommand\nF4=SmartAim\n");
        assert_eq!(l.smart_aim.map(|b| b.target), Some(Target::Key(Key::F4)));
        assert_eq!(l.rose_cancel.map(|b| b.target), Some(Target::Key(Key::F9)));
        assert_eq!(l.smart_command.map(|b| b.target), Some(Target::Key(Key::F5)));
        let v = Layout::default_rs3().with_mods("[Engine.Input]\n");
        assert!(v.rose_cancel.is_none() && v.smart_command.is_none());
        assert_eq!(v.regroup().action, "RegroupOnMe");
    }

    #[test]
    fn the_gun_rose_key_comes_from_the_profile_and_none_binds_a_fixed_key() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nF7=SmartGunRose\nF8=SmartTeamRose\nF9=SmartGoRose\n");
        assert_eq!(l.gun_rose.map(|b| b.target), Some(Target::Key(Key::F7)));
        assert_eq!(l.team_rose.map(|b| b.target), Some(Target::Key(Key::F8)));
        assert_eq!(l.rose.map(|b| b.target), Some(Target::Key(Key::F9)));
        assert!(Layout::default_rs3().gun_rose.is_none());
        let g = Layout::default_rs3().with_mods("[Engine.Input]\nInsert=SmartGearRose\n");
        assert_eq!(g.gear_rose.map(|b| b.target), Some(Target::Key(Key::Insert)));
        assert!(Layout::default_rs3().gear_rose.is_none());
    }

    #[test]
    fn the_d_pad_is_night_vision_map_sniper_and_skip_waypoint() {
        let l = Layout::default_rs3();
        let find = |b: Btn| l.buttons.iter().find(|(x, _)| *x == b).unwrap().1;
        assert_eq!((find(Btn::DUp).target, find(Btn::DUp).action), (Target::Key(Key::Num5), "ToggleNightVision"));
        assert_eq!((find(Btn::DDown).target, find(Btn::DDown).action), (Target::Key(Key::G), "ToggleMap"));
        assert_eq!((find(Btn::DLeft).target, find(Btn::DLeft).action), (Target::Key(Key::T), "ToggleSniperControl"));
        assert_eq!((find(Btn::DRight).target, find(Btn::DRight).action), (Target::Key(Key::N), "SkipDestination"));
    }

    #[test]
    fn the_team_rose_key_comes_from_the_profile_and_is_off_without_one() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nF8=SmartTeamRose\n");
        assert_eq!(l.team_rose.map(|b| b.target), Some(Target::Key(Key::F8)));
        assert_eq!(l.team_rose.map(|b| b.action), Some(TEAM_ROSE_ACTION));
        assert!(Layout::default_rs3().with_mods("[Engine.Input]\n").team_rose.is_none());
    }

    #[test]
    fn the_shift_actions_are_the_games_own_and_follow_a_keyboard_rebind() {
        let l = Layout::default_rs3();
        assert_eq!((l.roe.target, l.roe.action), (Target::Key(Key::F), "RulesOfEngagement"));
        assert_eq!((l.gadget[0].target, l.gadget[0].action), (Target::Key(Key::Num3), "GadgetOne"));
        assert_eq!((l.gadget[1].target, l.gadget[1].action), (Target::Key(Key::Num4), "GadgetTwo"));
        assert_eq!(l.team_hold().action, "ToggleTeamHold");
        let l = l.resolve(&input_section("[Engine.Input]\nY=GadgetTwo\nU=RulesOfEngagement\n"));
        assert_eq!(l.gadget[1].target, Target::Key(Key::Y));
        assert_eq!(l.roe.target, Target::Key(Key::U));
        assert!(l.all().any(|b| b.action == "GadgetOne"), "listed with the other bindings");
    }

    #[test]
    fn the_pad_hint_key_is_read_from_the_profile() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nNumPad3=SmartPadHint\n");
        assert_eq!(l.pad_hint.map(|b| b.target), Some(Target::Key(Key::NumPad3)));
        assert!(Layout::default_rs3().with_mods("[Engine.Input]\n").pad_hint.is_none());
    }

    #[test]
    fn a_vanilla_profile_gets_no_mod_bindings() {
        let l = Layout::default_rs3().with_mods(
            "[Engine.Input]\nT=ToggleSniperControl\nZ=ToggleTeamHold\n",
        );
        assert!(l.cant.is_none() && !l.has_outer());
    }

    #[test]
    fn aliases_are_read_with_their_commands() {
        let a = alias_commands(CE_PROFILE);
        assert!(a.contains(&("rmr".to_owned(), "modweapon 1".to_owned())));
        assert!(a.contains(&("fov".to_owned(), "set controller fovangle 90".to_owned())));
    }

    #[test]
    fn a_default_key_that_still_does_the_action_wins_over_another_key() {
        let l = Layout::default_rs3().resolve(&profile(&[("Z", "Reload"), ("R", "Reload")]));
        assert_eq!(l.reload.target, Target::Key(Key::Z));
    }

    #[test]
    fn an_action_with_no_key_keeps_the_default() {
        let l = Layout::default_rs3().resolve(&profile(&[("Z", ""), ("Q", "Talk")]));
        assert_eq!(l.reload.target, Target::Key(Key::Z));
    }

    #[test]
    fn ini_names_round_trip() {
        for k in Key::ALL {
            assert_eq!(Key::from_ini_name(k.ini_name()), Some(k));
        }
        assert_eq!(Key::from_ini_name("shift"), Some(Key::Shift));
        assert_eq!(Key::from_ini_name("Nope"), None);
    }

    #[test]
    fn no_two_buttons_share_a_control_or_a_key() {
        let l = Layout::default_rs3();
        let mut btns: Vec<_> = l.buttons.iter().map(|(b, _)| *b as u32).collect();
        btns.sort_unstable();
        btns.dedup();
        assert_eq!(btns.len(), l.buttons.len());
        let held: Vec<_> = l
            .buttons
            .iter()
            .map(|(_, b)| b.target)
            .chain(l.movement.iter().map(|b| b.target))
            .collect();
        for (i, a) in held.iter().enumerate() {
            assert!(!held[i + 1..].contains(a), "{a:?} bound twice");
        }
    }

    #[test]
    fn button_bits_are_distinct() {
        let l = Layout::default_rs3();
        let all = l.buttons.iter().fold(0, |m, (b, _)| m | b.bit());
        assert_eq!(all.count_ones() as usize, l.buttons.len());
    }

    #[test]
    fn fire_is_the_left_mouse_button_and_zoom_is_shift() {
        let l = Layout::default_rs3();
        let find = |b: Btn| l.buttons.iter().find(|(x, _)| *x == b).unwrap().1;
        assert_eq!(find(Btn::RTrigger).target, Target::Mouse(0));
        assert_eq!(l.zoom.target, Target::Key(Key::Shift));
        assert!(
            l.buttons.iter().all(|(b, _)| *b != Btn::LTrigger),
            "LT is handled by the mapper (tap on press and release)"
        );
        assert!(
            l.buttons
                .iter()
                .all(|(b, _)| !matches!(b, Btn::LShoulder | Btn::RShoulder)),
            "LB and RB are tap/hold buttons handled by the mapper"
        );
    }
}
