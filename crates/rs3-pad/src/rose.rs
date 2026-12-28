//! The one state machine every rose shares: the go-code rose (RB), the team rose (LB) and the gun
//! rose (X), and the host wheel that stands in for the go-code rose when no mod provides one.
//!
//! Open by holding the rose's button (or touching the left pad for the go-code rose); its key
//! goes down. Pick with the right stick, the left pad or a D-pad flick: all three choose one of
//! four directions (the game's roses have four sectors), sent as a single mouse flick that way:
//! the game's rose picks on one axis event past 5 counts (`C_iMouseDelta`) and has no centre, so
//! a flick of 40 counts straight up, right, down or left lands on that entry whatever the stick's
//! ramp. Host mouse y grows downward; the rose's top entry is a negative host dy. Confirm with A
//! or RT (a left click). Releasing the opener fires the highlighted entry, or cancels when
//! nothing is highlighted (a pick that was moved off, back to the centre, is cancelled by the
//! mod's cancel key, as B does). Only the extras differ: see [`Spec`].
//!
//! Pure: [`Rose`] returns [`Act`]s for the mapper to apply, so every rose is tested the same way.

use crate::layout::{Btn, Target};
use crate::mapper::Haptic;
use crate::math::radial_dead_zone;
use crate::trackpad::{RegionCfg, Sel, Touch, WheelPad};

/// Which rose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// RB: the go-code rose (and the left pad's touch). Without a key it is the host wheel.
    Go,
    /// LB: the team rose. The only one L3 arms fast move in and RB queues on Zulu in.
    Team,
    /// X: the gun rose.
    Gun,
    /// Y: the gear rose.
    Gear,
    /// A held at a door: the script opens the player's door rose itself. The pad only points,
    /// confirms with RT and cancels; A's own release fires it.
    Door,
}

/// What opened it, and so what closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opener {
    Btn(Btn),
    /// A finger on the left pad (the go-code rose only).
    Pad,
}

/// One rose's parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub opener: Opener,
    /// The key that opens it while held. `None`: the host-drawn wheel (the go-code rose without
    /// the mod): nothing is pressed, the host fires the entry.
    pub key: Option<Target>,
    /// The key is the vanilla Action key, whose rose opens [`crate::mapper::WHEEL_OPEN_SECS`]
    /// after it goes down and only cancels on release (a click executes).
    pub vanilla: bool,
    /// The host wheel has an outer ring.
    pub outer: bool,
    /// The mod's cancel key, tapped before the rose key goes up when a rose is cancelled. `None`: the player took
    /// it off, and [`Act::CloseMenu`] does it.
    pub cancel: Option<Target>,
    /// The script opened it: the pad holds no key for it, and presses and releases nothing.
    pub external: bool,
}

/// What the mapper should do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Key(Target, bool),
    /// A left (0) or right (1) click.
    Click(u8),
    /// A left click now and the key up a moment later (the click lands while the rose is open).
    ClickThenKeyUp(Target),
    Delta(i32, i32),
    /// A key tapped (down, then up a pulse later).
    Tap(Target),
    /// The mod's menu closes with no order ([`crate::keys::MENU_CANCEL`]).
    CloseMenu,
    Haptic(Haptic),
    /// The host wheel's entry to fire.
    Fire(Sel),
}

/// D-pad bits, as passed in [`Inputs`].
pub const DP_UP: u8 = 1;
pub const DP_RIGHT: u8 = 2;
pub const DP_DOWN: u8 = 4;
pub const DP_LEFT: u8 = 8;

/// This frame's pointer inputs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inputs {
    /// The right stick, raw (y down).
    pub stick: (f32, f32),
    /// The left pad.
    pub pad: Touch,
    /// D-pad bits held now, and pressed since the last frame.
    pub dpad_held: u8,
    pub dpad_pressed: u8,
}

#[derive(Debug)]
pub struct Rose {
    pub spec: Spec,
    pub opened_at: f64,
    /// Toggle mode: the opener was let go and the rose stays open.
    pub opener_up: bool,
    /// The game has reported this rose open (see `PadState::rose_mask`).
    pub seen_open: bool,
    wheel: WheelPad,
    /// A D-pad flick's pointer position, kept until the stick or pad takes over.
    latch: Option<(f32, f32)>,
    /// A direction was flicked into the game's rose since it opened and not undone by a cancel:
    /// the game has something highlighted that only the cancel key can clear.
    game_hl: bool,
    /// The current highlight was already executed (A, RT, RB, the pad): the release adds nothing.
    acted: bool,
    /// RB was pressed before the rose was ready to take it: it queues once it is.
    queue_waiting: bool,
    /// The clock of the last update; a flick may go out once it is past `opened_at`.
    last_now: f64,
    /// A pick not yet sent: the pointer chose an entry in the frame the rose's key went down.
    /// The game reads the mouse queue before the key queue in one tick, so a flick sent with the
    /// key down arrives before the rose is open and is lost. It goes out a frame later, or
    /// before the key up, whichever comes first.
    flick_pending: bool,
    /// The flick size of the last update (the mapper's `rose_throw`).
    throw: f32,
}

impl Rose {
    /// Opens a rose: its key goes down.
    pub fn open(spec: Spec, now: f64, cfg: RegionCfg) -> (Rose, Vec<Act>) {
        let rose = Rose {
            spec,
            opened_at: now,
            opener_up: false,
            seen_open: false,
            // The game's roses have four sectors; the host wheel has eight.
            wheel: WheelPad::new(RegionCfg {
                count: if spec.key.is_some() { 4 } else { cfg.count },
                ..cfg
            }),
            latch: None,
            game_hl: false,
            acted: false,
            queue_waiting: false,
            last_now: now,
            flick_pending: false,
            throw: 40.0,
        };
        let acts = spec
            .key
            .filter(|_| !spec.external)
            .map(|k| Act::Key(k, true))
            .into_iter()
            .collect();
        (rose, acts)
    }

    /// The game's rose is ready for pointer movement: at once for a mod's key, after the
    /// vanilla Action rose's opening delay otherwise.
    pub fn ready(&self, now: f64) -> bool {
        !self.spec.vanilla || now - self.opened_at >= crate::mapper::WHEEL_OPEN_SECS
    }

    /// The highlighted entry.
    pub fn highlight(&self) -> Option<Sel> {
        self.wheel.highlighted()
    }

    /// The pointer position this frame: the stick if pushed, else the left pad, else the D-pad's
    /// latched flick.
    fn target(&mut self, inp: &Inputs, dead: f32) -> (f32, f32) {
        if inp.dpad_pressed != 0 {
            // A tap that is over within the frame is not held any more: the press tells where.
            let h = if inp.dpad_held & inp.dpad_pressed != 0 {
                inp.dpad_held
            } else {
                inp.dpad_pressed
            };
            let vx = f32::from(u8::from(h & DP_RIGHT != 0)) - f32::from(u8::from(h & DP_LEFT != 0));
            let vy = f32::from(u8::from(h & DP_DOWN != 0)) - f32::from(u8::from(h & DP_UP != 0));
            if vx != 0.0 || vy != 0.0 {
                let n = vx.hypot(vy);
                self.latch = Some((vx / n, vy / n));
            }
        }
        let (sx, sy) = radial_dead_zone(inp.stick.0, inp.stick.1, dead);
        if sx != 0.0 || sy != 0.0 {
            self.latch = None;
            return (sx, sy);
        }
        if inp.pad.down {
            let (px, py) = radial_dead_zone(inp.pad.x * 2.0 - 1.0, inp.pad.y * 2.0 - 1.0, dead);
            if px != 0.0 || py != 0.0 {
                self.latch = None;
                return (px, py);
            }
        }
        self.latch.unwrap_or((0.0, 0.0))
    }

    /// One frame: moves the pointer (as the change in mouse counts) and ticks on a new highlight.
    pub fn step(&mut self, now: f64, inp: &Inputs, throw: f32, dead: f32) -> Vec<Act> {
        let (tx, ty) = self.target(inp, dead);
        self.last_now = now;
        self.throw = throw;
        let mut acts = Vec::new();
        if !self.ready(now) {
            return acts;
        }
        let changed = self
            .wheel
            .update(
                &Touch {
                    down: true,
                    x: (tx + 1.0) / 2.0,
                    y: (ty + 1.0) / 2.0,
                },
                false,
                self.spec.outer,
            )
            .changed;
        // The D-pad has no centre to go back to, so pressing the picked direction again is a new
        // pick: a submenu can have its entry on the side that opened it.
        let again = inp.dpad_pressed != 0 && self.latch.is_some() && self.spec.key.is_some();
        let changed = changed || again;
        if changed {
            self.acted = false;
            acts.push(Act::Haptic(Haptic::Tick));
        }
        if std::mem::take(&mut self.queue_waiting) {
            self.acted = true;
            acts.push(Act::Click(1));
            acts.push(Act::Haptic(Haptic::Fire));
        }
        // A mod's or the vanilla rose: one flick towards the new entry (the host wheel needs no
        // mouse counts). Going back to the centre sends nothing: the game's rose has no centre.
        // A pick made in the opening frame waits for the next one (see `flick_pending`).
        if changed {
            self.flick_pending = self.spec.key.is_some() && self.wheel.highlighted().is_some();
        }
        if self.flick_pending && self.flick_allowed() {
            acts.extend(self.take_flick());
        }
        acts
    }

    /// Whether a flick may go out: not in the frame the key went down (the script's own door rose
    /// has no key of ours).
    fn flick_allowed(&self) -> bool {
        self.spec.external || self.last_now > self.opened_at
    }

    /// The pending pick as a flick towards the highlighted entry.
    fn take_flick(&mut self) -> Option<Act> {
        if !std::mem::take(&mut self.flick_pending) {
            return None;
        }
        let sel = self.wheel.highlighted()?;
        let angle = sel.sector as f32 * std::f32::consts::TAU / 4.0;
        let (dx, dy) = ((angle.sin() * self.throw).round() as i32, (-angle.cos() * self.throw).round() as i32);
        self.game_hl = true;
        Some(Act::Delta(dx, dy))
    }

    /// A or RT's left click, or a pad click: fires the highlighted entry (or opens its submenu).
    pub fn confirm(&mut self, now: f64) -> Vec<Act> {
        if !self.ready(now) {
            return Vec::new();
        }
        self.acted = true;
        match (self.spec.key, self.wheel.highlighted()) {
            (None, Some(sel)) => vec![Act::Fire(sel), Act::Haptic(Haptic::Fire)],
            (None, None) => Vec::new(),
            (Some(_), _) => {
                // The pick still waiting goes first, so the click lands on it.
                let mut acts: Vec<Act> = if self.flick_allowed() { self.take_flick().into_iter().collect() } else { Vec::new() };
                acts.extend([Act::Click(0), Act::Haptic(Haptic::Fire)]);
                acts
            }
        }
    }

    /// RT was pulled: the left button is down already, so the game has the click.
    pub fn external_click(&mut self) {
        self.acted = true;
    }

    /// Whether [`Rose::queue`] does anything here: only in the team's rose.
    pub fn queues(&self) -> bool {
        self.spec.kind == Kind::Team && self.spec.key.is_some()
    }

    /// RB inside the team rose: the right click, which queues the order on Zulu.
    pub fn queue(&mut self, now: f64) -> Vec<Act> {
        if !self.queues() {
            return Vec::new();
        }
        if !self.ready(now) {
            self.queue_waiting = true;
            return Vec::new();
        }
        self.acted = true;
        vec![Act::Click(1), Act::Haptic(Haptic::Fire)]
    }

    /// The opener was released: fire the highlighted entry if there is one, else cancel.
    pub fn release(mut self) -> Vec<Act> {
        if self.spec.external {
            // The script fires it on the opener's own release.
            return Vec::new();
        }
        let firing = self.wheel.highlighted().filter(|_| !self.acted);
        // A pick that never went out reaches the game now, ahead of the key up (the mouse queue
        // is read first, and the rose has been open since an earlier tick).
        let late: Option<Act> = if self.flick_allowed() && !self.acted { self.take_flick() } else { None };
        let mut acts: Vec<Act> = late.into_iter().collect();
        acts.extend(self.release_acts(firing));
        acts
    }

    fn release_acts(&self, firing: Option<Sel>) -> Vec<Act> {
        match (self.spec.key, firing) {
            // The host wheel fires itself.
            (None, Some(sel)) => vec![Act::Fire(sel), Act::Haptic(Haptic::Fire)],
            (None, None) => Vec::new(),
            // The vanilla rose only cancels on release: a click executes the entry first.
            (Some(k), Some(_)) if self.spec.vanilla => {
                vec![Act::ClickThenKeyUp(k), Act::Haptic(Haptic::Fire)]
            }
            // A mod's rose fires the highlight on the key's release itself.
            (Some(k), Some(_)) => vec![Act::Key(k, false), Act::Haptic(Haptic::Fire)],
            // Nothing highlighted here, but the game's rose may still hold an entry the pointer
            // left (a flick, then back to the centre): the cancel key clears it first.
            (Some(k), None) if self.game_hl && !self.acted && !self.spec.vanilla => {
                vec![self.close(), Act::Key(k, false)]
            }
            (Some(k), None) => vec![Act::Key(k, false)],
        }
    }

    /// The rose is already closed in the game (it closed on a plain entry after a confirm, or the
    /// script closed it): let go of its key, firing nothing.
    pub fn abort(self) -> Vec<Act> {
        if self.spec.external {
            return Vec::new();
        }
        self.spec.key.map(|k| Act::Key(k, false)).into_iter().collect()
    }

    fn close(&self) -> Act {
        self.spec.cancel.map_or(Act::CloseMenu, Act::Tap)
    }

    /// B: close without firing. A mod's rose gets its cancel key (the game's rose cannot be
    /// un-highlighted by the mouse) and the key goes up; the vanilla rose cancels on the release.
    pub fn cancel(self) -> Vec<Act> {
        let Some(k) = self.spec.key else {
            return Vec::new();
        };
        let mut acts = Vec::new();
        if !self.spec.vanilla {
            acts.push(self.close());
        }
        if !self.spec.external {
            acts.push(Act::Key(k, false));
        }
        acts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;

    fn spec(vanilla: bool, key: Option<Target>) -> Spec {
        Spec {
            kind: Kind::Team,
            opener: Opener::Btn(Btn::LShoulder),
            key,
            vanilla,
            outer: false,
            cancel: key.filter(|_| !vanilla).map(|_| F9),
            external: false,
        }
    }

    const F8: Target = Target::Key(Key::F8);
    const F9: Target = Target::Key(Key::F9);

    fn east() -> Inputs {
        Inputs {
            stick: (1.0, 0.0),
            ..Inputs::default()
        }
    }

    #[test]
    fn opening_presses_the_key_and_the_host_wheel_presses_nothing() {
        let (_, acts) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        assert_eq!(acts, vec![Act::Key(F8, true)]);
        let (_, acts) = Rose::open(spec(false, None), 0.0, RegionCfg::default());
        assert!(acts.is_empty());
    }

    #[test]
    fn the_stick_flicks_the_mouse_towards_an_entry_and_the_centre_sends_nothing() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        let a = r.step(0.1, &east(), 40.0, 0.2);
        assert!(a.contains(&Act::Delta(40, 0)) && a.contains(&Act::Haptic(Haptic::Tick)), "{a:?}");
        assert_eq!(r.highlight(), Some(Sel { ring: 0, sector: 1 }), "four sectors: east is 1");
        // The game's rose has no centre: going back sends no counts (a cancel is the cancel key).
        let a = r.step(0.2, &Inputs::default(), 40.0, 0.2);
        assert!(a.is_empty(), "{a:?}");
        assert_eq!(r.highlight(), None);
    }

    #[test]
    fn each_direction_is_one_flick_the_way_the_game_reads_it() {
        // Host dy grows downward; the game's rose has up as a negative host dy and right as
        // a positive dx. One flick per direction, a single axis each.
        for (stick, want) in [((0.0, -1.0), (0, -40)), ((1.0, 0.0), (40, 0)), ((0.0, 1.0), (0, 40)), ((-1.0, 0.0), (-40, 0))] {
            let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
            let a = r.step(0.1, &Inputs { stick, ..Inputs::default() }, 40.0, 0.2);
            assert!(a.contains(&Act::Delta(want.0, want.1)), "{stick:?}: {a:?}");
        }
        // A slow ramp of the stick still gives one big flick, not a run of small ones.
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        let mut flicks = Vec::new();
        for k in 1..=10 {
            let v = k as f32 / 10.0;
            for a in r.step(0.1 + 0.02 * k as f64, &Inputs { stick: (v, 0.0), ..Inputs::default() }, 40.0, 0.2) {
                if let Act::Delta(dx, dy) = a {
                    flicks.push((dx, dy));
                }
            }
        }
        assert_eq!(flicks, vec![(40, 0)], "one flick well over the game's 5-count threshold");
    }

    #[test]
    fn the_dpad_latches_a_direction_until_the_stick_takes_over() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        let flick = Inputs {
            dpad_held: DP_UP,
            dpad_pressed: DP_UP,
            ..Inputs::default()
        };
        assert!(r.step(0.1, &flick, 40.0, 0.2).contains(&Act::Delta(0, -40)));
        // Let go of the D-pad: the pick stays.
        assert!(r.step(0.2, &Inputs::default(), 40.0, 0.2).is_empty());
        assert_eq!(r.highlight(), Some(Sel { ring: 0, sector: 0 }));
        // Two directions are a diagonal, which the four-sector rose rounds to a side.
        let both = Inputs {
            dpad_held: DP_UP | DP_RIGHT,
            dpad_pressed: DP_RIGHT,
            ..Inputs::default()
        };
        r.step(0.3, &both, 40.0, 0.2);
        assert!(matches!(r.highlight(), Some(Sel { ring: 0, sector: 0 | 1 })), "{:?}", r.highlight());
        // The stick pushed overrides, and returning it to centre cancels the pick.
        r.step(0.4, &east(), 40.0, 0.2);
        r.step(0.5, &Inputs::default(), 40.0, 0.2);
        assert_eq!(r.highlight(), None);
    }

    /// The gear rose: right opens "Equipment >", and the second gadget is on the right there too.
    #[test]
    fn the_same_dpad_direction_picks_again_in_a_submenu() {
        let press = Inputs {
            dpad_held: DP_RIGHT,
            dpad_pressed: DP_RIGHT,
            ..Inputs::default()
        };
        let held = Inputs {
            dpad_held: DP_RIGHT,
            ..Inputs::default()
        };
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        assert!(r.step(0.1, &press, 40.0, 0.2).contains(&Act::Delta(40, 0)));
        // Held or let go, it is one flick.
        assert!(r.step(0.2, &held, 40.0, 0.2).is_empty());
        assert!(r.step(0.3, &Inputs::default(), 40.0, 0.2).is_empty());
        r.confirm(0.4);
        // The submenu opened with nothing picked: right again is a new pick, and the release fires it.
        let a = r.step(0.5, &press, 40.0, 0.2);
        assert!(a.contains(&Act::Delta(40, 0)) && a.contains(&Act::Haptic(Haptic::Tick)), "{a:?}");
        let a = r.release();
        assert_eq!(a, vec![Act::Key(F8, false), Act::Haptic(Haptic::Fire)]);
    }

    #[test]
    fn the_left_pad_points_too() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        let pad = Inputs {
            pad: Touch { down: true, x: 0.95, y: 0.5 },
            ..Inputs::default()
        };
        r.step(0.1, &pad, 40.0, 0.2);
        assert_eq!(r.highlight(), Some(Sel { ring: 0, sector: 1 }));
    }

    #[test]
    fn confirm_clicks_and_the_release_after_it_adds_nothing_until_a_new_highlight() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        let a = r.confirm(0.2);
        assert_eq!(a, vec![Act::Click(0), Act::Haptic(Haptic::Fire)]);
        // A submenu opened: a new pick re-arms the release.
        r.step(0.3, &Inputs::default(), 40.0, 0.2);
        r.step(0.4, &Inputs { stick: (0.0, -1.0), ..Inputs::default() }, 40.0, 0.2);
        let a = r.release();
        assert!(a.contains(&Act::Haptic(Haptic::Fire)) && a.contains(&Act::Key(F8, false)), "{a:?}");
    }

    #[test]
    fn release_fires_a_highlight_and_cancels_at_the_centre() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        assert_eq!(r.release(), vec![Act::Key(F8, false), Act::Haptic(Haptic::Fire)]);
        let (r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        assert_eq!(r.release(), vec![Act::Key(F8, false)], "nothing highlighted: just the key up");
    }

    #[test]
    fn the_vanilla_rose_waits_to_open_and_a_release_clicks_before_the_key_goes_up() {
        let sp = spec(true, Some(Target::Key(Key::Space)));
        let (mut r, _) = Rose::open(sp, 0.0, RegionCfg::default());
        assert!(r.step(0.2, &east(), 40.0, 0.2).is_empty(), "not open yet: no counts");
        assert!(!r.ready(0.2) && r.ready(0.5));
        r.step(0.5, &east(), 40.0, 0.2);
        let a = r.release();
        assert_eq!(a[0], Act::ClickThenKeyUp(Target::Key(Key::Space)));
    }

    #[test]
    fn cancel_taps_the_mods_cancel_key_before_the_rose_key_goes_up_and_never_fires() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        assert_eq!(r.cancel(), vec![Act::Tap(F9), Act::Key(F8, false)]);
        let (mut v, _) = Rose::open(spec(true, Some(Target::Key(Key::Space))), 0.0, RegionCfg::default());
        v.step(0.6, &east(), 40.0, 0.2);
        assert_eq!(v.cancel(), vec![Act::Key(Target::Key(Key::Space), false)], "no click: the vanilla rose cancels");
    }

    #[test]
    fn releasing_after_the_pointer_came_back_to_the_centre_cancels_with_the_cancel_key() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        r.step(0.2, &Inputs::default(), 40.0, 0.2);
        assert_eq!(r.release(), vec![Act::Tap(F9), Act::Key(F8, false)]);
        // Never moved: just the key up.
        let (r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        assert_eq!(r.release(), vec![Act::Key(F8, false)]);
    }

    #[test]
    fn the_host_wheel_fires_itself_on_release_and_on_confirm() {
        let (mut r, _) = Rose::open(spec(false, None), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        let sel = Sel { ring: 0, sector: 2 };
        assert_eq!(r.confirm(0.2), vec![Act::Fire(sel), Act::Haptic(Haptic::Fire)]);
        assert!(r.release().is_empty(), "already fired");
        let (mut r, _) = Rose::open(spec(false, None), 0.0, RegionCfg::default());
        r.step(0.1, &east(), 40.0, 0.2);
        assert_eq!(r.release()[0], Act::Fire(sel));
    }

    #[test]
    fn a_queue_pressed_before_the_vanilla_rose_is_ready_waits_for_it() {
        let (mut r, _) = Rose::open(spec(true, Some(Target::Key(Key::Space))), 0.0, RegionCfg::default());
        assert!(r.queue(0.1).is_empty());
        assert!(r.step(0.2, &Inputs::default(), 40.0, 0.2).is_empty());
        let a = r.step(0.5, &Inputs::default(), 40.0, 0.2);
        assert!(a.contains(&Act::Click(1)), "{a:?}");
    }

    #[test]
    fn a_door_rose_opened_by_the_script_holds_no_key_and_only_cancels_with_the_cancel_key() {
        let mut sp = spec(false, Some(Target::Key(Key::Space)));
        sp.kind = Kind::Door;
        sp.external = true;
        let (mut r, acts) = Rose::open(sp, 0.0, RegionCfg::default());
        assert!(acts.is_empty(), "nothing pressed: {acts:?}");
        let a = r.step(0.1, &east(), 40.0, 0.2);
        assert!(a.contains(&Act::Delta(40, 0)), "it still points: {a:?}");
        assert_eq!(r.confirm(0.2)[0], Act::Click(0));
        let (mut r2, _) = Rose::open(sp, 0.0, RegionCfg::default());
        r2.step(0.1, &east(), 40.0, 0.2);
        assert!(r2.release().is_empty(), "A's own release fires it");
        let (mut r3, _) = Rose::open(sp, 0.0, RegionCfg::default());
        r3.step(0.1, &east(), 40.0, 0.2);
        assert_eq!(r3.cancel(), vec![Act::Tap(F9)], "no key to let go of");
    }

    #[test]
    fn only_the_team_rose_queues_on_zulu() {
        let (mut r, _) = Rose::open(spec(false, Some(F8)), 0.0, RegionCfg::default());
        assert_eq!(r.queue(0.1)[0], Act::Click(1));
        let mut go = spec(false, Some(F8));
        go.kind = Kind::Go;
        let (mut r, _) = Rose::open(go, 0.0, RegionCfg::default());
        assert!(r.queue(0.1).is_empty());
    }
}
