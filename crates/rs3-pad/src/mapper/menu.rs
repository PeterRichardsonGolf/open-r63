//! Menu mode: the pad as a mouse and a keyboard while a menu is up.
//!
//! The launcher says a menu is up ([`PadState::menu_up`]). While it is, [`Mapper::update`] runs
//! the table below instead of the game's layout, and the game pass sees no input at all. With the
//! flag false or unknown the output is what it was before this mode existed.
//!
//! | Control | Sends |
//! |---|---|
//! | D-pad | the arrow keys; held: repeat after 0.40 s, then 10 a second |
//! | A, RT, right pad click | left mouse button, held while down |
//! | Y, LT, left pad click | right mouse button, held while down |
//! | B, Start | Escape (one tap, never repeated: the in-game menu ignores a repeated one) |
//! | X | Enter |
//! | LB, RB | Page Up, Page Down (repeat like the D-pad); with a page up (mask 4096: the LB cascade or the RB TEAM page), LB taps the team key (the cascade's toggle), and RB is the game layout's RB: a tap is the stock Zulu, held past `rb_hold_secs` it taps the TEAM key (SmartGoRose) once |
//! | L3 | with the command list up: Shift (the list's Fast toggle); otherwise nothing |
//! | left stick | mouse wheel (vertical), up to 8 notches a second |
//! | right stick | the cursor: dead zone 0.12, deflection^1.8, sub-pixel accumulator |
//! | right pad touch | the cursor, relative |
//! | everything else | nothing |
//!
//! The mod's command list (mask bit [`STATE_LIST`]) turns menu mode on like a game menu; while it is
//! up the pad hint key stays held while the pad is in use, so the list's footer names pad inputs.
//!
//! Mode change: on either edge everything held is released and every control that is down is dead
//! until it is let go, so a press that opened or closed a menu never acts on the other side.

use super::*;
use crate::keys::Key;

/// Menu-mode tuning. Plain fields, like the other gains; the numbers are first guesses to tune in
/// play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuCfg {
    /// Right stick dead zone and response exponent.
    pub dead_zone: f32,
    pub exponent: f32,
    /// Cursor speed at full deflection, in pixels per second of a picture of 480 lines. The game moves
    /// its pointer in pixels, so a higher picture gets as many more.
    pub top_px_per_sec: f32,
    /// Menu pixels the cursor moves per host count (`MENU_CURSOR_GAIN` in the launcher).
    pub cursor_gain: f32,
    /// The right trackpad's counts are multiplied by this (menu space).
    pub trackpad_scale: f32,
    /// A held D-pad direction or page key repeats after `repeat_delay`, then every `repeat_period`.
    pub repeat_delay: f64,
    pub repeat_period: f64,
    /// Left stick vertical dead zone and notches a second at full deflection.
    pub wheel_dead: f32,
    pub wheel_notches_per_sec: f32,
    /// How long a tapped key stays down.
    pub tap_secs: f32,
}

/// How much larger than its own 480 lines the open menu is drawn: its pointer goes that much faster.
pub(super) fn pointer_scale(s: &PadState) -> f32 {
    s.menu_lines.max(480) as f32 / 480.0
}

impl Default for MenuCfg {
    fn default() -> Self {
        Self {
            dead_zone: 0.12,
            exponent: 1.8,
            top_px_per_sec: 420.0,
            cursor_gain: 0.5,
            trackpad_scale: 1.0,
            repeat_delay: 0.40,
            repeat_period: 0.10,
            wheel_dead: 0.25,
            wheel_notches_per_sec: 8.0,
            tap_secs: 0.04,
        }
    }
}

/// A menu-mode change the mapper made, for `events.jsonl` (`menu_latch`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuNote {
    pub clock: f64,
    /// Menu mode turned on (true) or off.
    pub on: bool,
    /// Controls (as [`Btn::bit`]) that were down at the change and are dead until released.
    pub dead: u32,
}

/// Auto-repeat of one key: a tap at once, then after the delay, then at the period.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Repeater {
    next: Option<f64>,
}

impl Repeater {
    /// Whether to tap now. `pressed` is a press edge this frame (taps even if the level is
    /// already back up: a tap between two frames).
    pub fn step(&mut self, down: bool, pressed: bool, now: f64, c: &MenuCfg) -> bool {
        if !down && !pressed {
            self.next = None;
            return false;
        }
        match self.next {
            None => {
                self.next = down.then_some(now + c.repeat_delay);
                true
            }
            Some(at) if down && now >= at => {
                self.next = Some(if now - at > c.repeat_period { now + c.repeat_period } else { at + c.repeat_period });
                true
            }
            _ => false,
        }
    }
}

/// Everything menu mode remembers between frames.
#[derive(Debug)]
pub(super) struct MenuState {
    /// D-pad up, down, left, right, then LB and RB.
    rep: [Repeater; 6],
    rt: Hysteresis,
    lt: Hysteresis,
    /// Buttons down at the last menu frame (with RT and LT folded in).
    prev: u32,
    cursor: CountAccum,
    wheel: f32,
    pad: AimPad,
    /// RB with a page up (mask 4096): when it went down, and whether its hold already sent the page key.
    rb_at: Option<f64>,
    rb_sent: bool,
}

impl MenuState {
    pub fn new(aim: AimCfg) -> Self {
        Self {
            rep: Default::default(),
            rt: Hysteresis::default(),
            lt: Hysteresis::default(),
            prev: 0,
            cursor: CountAccum::default(),
            wheel: 0.0,
            pad: AimPad::new(aim),
            rb_at: None,
            rb_sent: false,
        }
    }

    pub fn reset(&mut self, aim: AimCfg) {
        *self = Self::new(aim);
    }
}

/// Moves `h` along with LT or RT, also through where it was since the last frame: one that is pulled
/// and eased back a little is still held. `changed` gets the time of each press and release.
pub(super) fn follow(
    h: &mut Hysteresis,
    s: &PadState,
    b: Btn,
    on: f32,
    off: f32,
    mut changed: impl FnMut(f64),
) -> bool {
    let lt = b == Btn::LTrigger;
    let way = s.moves.iter().filter_map(|&(t, m)| match m {
        Move::Lt(v) if lt => Some((t, v)),
        Move::Rt(v) if !lt => Some((t, v)),
        _ => None,
    });
    for (t, v) in way.chain([(s.now, if lt { s.lt } else { s.rt })]) {
        let before = h.down;
        if h.update(v, on, off) != before {
            changed(t);
        }
    }
    h.down
}

impl Mapper {
    /// One frame of pad state in, game input events out: the menu table while a menu is up, else
    /// the game's layout. See the module doc for the mode change.
    pub fn update(&mut self, s: &PadState, dt: f32) -> Vec<Out> {
        #[cfg(test)]
        let forced;
        // `RS3_PAD_TEST_MENU=false` runs every test with the menu flag known to be false: the
        // identity check of the whole existing suite.
        #[cfg(test)]
        let s = if s.menu_up.is_none() && std::env::var("RS3_PAD_TEST_MENU").as_deref() == Ok("false") {
            forced = PadState { menu_up: Some(false), ..s.clone() };
            &forced
        } else {
            s
        };
        // The launcher's TEST RUN chords and note box come first (`testrun`): off, they do nothing.
        let (test_out, note_open) = self.test_frame(s);
        if note_open {
            return test_out;
        }
        let clock = if s.now > 0.0 { s.now } else { self.clock + f64::from(dt) };
        let up = self.menu_wanted(s.menu_up == Some(true) || list_up(s.rose_mask), clock);
        let down = self.down_bits(s);
        let mut out = Vec::new();
        if up != self.menu_mode {
            // Either edge: let go of everything and mark what is down dead until it is released.
            self.menu_mode = up;
            self.clock = clock;
            out = self.release_all();
            self.dead = down;
            self.menu_log.push(MenuNote { clock, on: up, dead: down });
        }
        // A Wire Defusal panel (mask bit 8192) and no menu over it: the defusal table only.
        let defuse = !up && defuse_up(s.rose_mask);
        if defuse != self.defuse_mode {
            out.extend(self.defuse_edge(defuse, down, clock));
        }
        if let Some(fresh) = self.taken_up.take() {
            self.dead = (self.dead | down) & !fresh;
            self.defuse_prev &= !fresh;
            self.touch_dead[0] |= fresh & crate::choose::SLIDES[0] == 0;
        }
        self.stick_dead &= s.lx.hypot(s.ly) > self.cfg.move_dead_zone;
        self.touch_dead[0] &= s.left_pad.down;
        self.touch_dead[1] &= s.right_pad.down;
        let mut masked;
        let mut st = if self.dead != 0 || self.stick_dead || self.touch_dead != [false; 2] {
            masked = self.without_dead(s);
            &masked
        } else {
            s
        };
        let taps = self.trigger_taps(st);
        if !taps.is_empty() {
            masked = st.clone();
            masked.edges.extend(taps);
            masked.edges.sort_by(|a, b| a.2.total_cmp(&b.2));
            st = &masked;
        }
        self.dead &= down;
        self.looked = (false, 0.0);
        if up {
            self.aim_lock = false;
            out.extend(self.menu_update(st, dt, clock));
        } else if defuse {
            out.extend(self.defuse_update(st, dt, clock));
        } else if self.cfg.chords.on {
            // The game may have a rose open that this mapper takes up only below. A door rose that
            // was closed shows for a moment longer.
            let closed = if self.door_done { ROSE_DOOR } else { 0 };
            let shown = st.rose_mask.unwrap_or(0) & ROSE_BITS & !closed;
            let rose_open = self.rose.is_some() || self.y_open || shown != 0;
            let timed = PadState {
                now: clock,
                ..st.clone()
            };
            let st = self.chords.apply(timed, rose_open);
            out.extend(self.update_game(&st, dt));
        } else {
            out.extend(self.update_game(st, dt));
        }
        if !test_out.is_empty() {
            let mut all = test_out;
            all.extend(out);
            return all;
        }
        out
    }

    /// Whether the pad is in menu mode this frame, given the launcher's flag. The operative
    /// selector is the exception: the pad opens it by holding a key, and the game's menu flag comes
    /// up with it, but letting go of the key at the mode switch would close it. While the pad holds
    /// that key, and until the flag has gone down again after it lets go, the flag is ignored.
    fn menu_wanted(&mut self, flag: bool, clock: f64) -> bool {
        let selector = self.held.contains(&self.cfg.layout.operative.target);
        if self.selector_wait {
            if selector {
                self.selector_released = None;
            } else if self.selector_released.is_none() {
                self.selector_released = Some(clock);
            }
            if !flag || self.selector_released.is_some_and(|t| clock - t > 0.5) {
                self.selector_wait = false;
            }
        }
        if !self.menu_mode && flag && selector {
            self.selector_wait = true;
            self.selector_released = None;
        }
        flag && !self.selector_wait
    }

    /// The controls down in `s` as [`Btn::bit`]s, the triggers included (pulled past the release
    /// threshold: a control that was down stays "down" until it is clearly let go).
    pub(super) fn down_bits(&self, s: &PadState) -> u32 {
        let off = self.cfg.trigger_off;
        let mut d = s.buttons;
        if s.lt >= off {
            d |= Btn::LTrigger.bit();
        }
        if s.rt >= off {
            d |= Btn::RTrigger.bit();
        }
        d
    }

    /// `s` with the dead controls taken out (their edges too).
    fn without_dead(&self, s: &PadState) -> PadState {
        let mut t = s.clone();
        t.buttons &= !self.dead;
        t.edges.retain(|e| self.dead & e.0.bit() == 0);
        if self.dead & Btn::LTrigger.bit() != 0 {
            t.lt = 0.0;
            t.moves.retain(|m| !matches!(m.1, Move::Lt(_)));
            if let Some(before) = &mut t.before {
                before.0 = 0.0;
            }
        }
        if self.dead & Btn::RTrigger.bit() != 0 {
            t.rt = 0.0;
            t.moves.retain(|m| !matches!(m.1, Move::Rt(_)));
        }
        if self.stick_dead {
            (t.lx, t.ly) = (0.0, 0.0);
        }
        if self.touch_dead[0] {
            t.left_pad = Touch::default();
        }
        if self.touch_dead[1] {
            t.right_pad = Touch::default();
        }
        t
    }

    /// Pulls of LT and RT that began and ended since the last frame, as events of a button. The
    /// frames before and after do not show them.
    fn trigger_taps(&mut self, s: &PadState) -> Vec<(Btn, bool, f64)> {
        let (on, off) = (self.cfg.trigger_on, self.cfg.trigger_off);
        let mut taps = Vec::new();
        for (i, b) in [Btn::LTrigger, Btn::RTrigger].into_iter().enumerate() {
            let was = self.pulled[i].down;
            let mut tap = None;
            let is = follow(&mut self.pulled[i], s, b, on, off, |t| {
                tap = Some((tap.map_or(t, |(from, _)| from), t));
            });
            if let Some((from, to)) = tap
                && !was
                && !is
            {
                taps.extend([(b, true, from), (b, false, to)]);
            }
        }
        taps
    }

    /// A key tap: down now, up after the configured time. A tap of a key whose last tap is
    /// still down lets go first, so two quick presses are two key presses, not one.
    pub(super) fn tap(&mut self, key: Key, out: &mut Vec<Out>) {
        let t = Target::Key(key);
        if let Some(i) = self.pulses.iter().position(|(p, _)| *p == t) {
            self.pulses.remove(i);
            self.set(t, false, out);
        }
        self.set(t, true, out);
        self.pulses.push((t, self.cfg.menu.tap_secs));
    }

    /// One frame of menu mode.
    fn menu_update(&mut self, s: &PadState, dt: f32, clock: f64) -> Vec<Out> {
        let mut out = Vec::new();
        self.clock = clock;
        let c = self.cfg.menu;
        let mut still = Vec::new();
        for (t, left) in std::mem::take(&mut self.pulses) {
            if left - dt <= 0.0 {
                self.set(t, false, &mut out);
            } else {
                still.push((t, left - dt));
            }
        }
        self.pulses = still;

        // Buttons, RT folded in; presses the snapshot missed come from the reader's edges.
        let mut buttons = s.buttons;
        if follow(
            &mut self.menu.rt,
            s,
            Btn::RTrigger,
            self.cfg.trigger_on,
            self.cfg.trigger_off,
            |_| (),
        ) {
            buttons |= Btn::RTrigger.bit();
        }
        if follow(
            &mut self.menu.lt,
            s,
            Btn::LTrigger,
            self.cfg.trigger_on,
            self.cfg.trigger_off,
            |_| (),
        ) {
            buttons |= Btn::LTrigger.bit();
        }
        let mut pressed = buttons & !self.menu.prev;
        for e in s.edges.iter().filter(|e| e.1) {
            pressed |= e.0.bit();
        }
        self.menu.prev = buttons;
        let level = buttons | pressed;
        let has = |m: u32, b: Btn| m & b.bit() != 0;

        self.set(
            Target::Mouse(0),
            has(level, Btn::South) || has(level, Btn::RTrigger) || has(level, Btn::RPadClick),
            &mut out,
        );
        self.set(Target::Mouse(1), has(level, Btn::North) || has(level, Btn::LTrigger) || has(level, Btn::LPadClick), &mut out);

        // The command list: LB is the team key (one tap closes the list), and the pad hint is held
        // while the pad is in use, so the list's footer names pad inputs.
        let list = list_up(s.rose_mask);
        let team = self.cfg.layout.team_rose.filter(|_| list);
        if let Some(b) = team
            && has(pressed, Btn::LShoulder)
            && let Target::Key(k) = b.target
        {
            self.tap(k, &mut out);
        }
        if list && let Some(b) = self.cfg.layout.pad_hint {
            let busy = buttons != 0
                || s.lx.abs().max(s.ly.abs()).max(s.rx.abs()).max(s.ry.abs()) > 0.3
                || s.right_pad.down
                || s.left_pad.down;
            if busy {
                self.pad_active_at = Some(clock);
            }
            let want = self.pad_active_at.is_some_and(|t| clock - t < crate::layout::PAD_HINT_SECS);
            self.set(b.target, want, &mut out);
        }

        for (i, (b, k)) in [
            (Btn::DUp, Key::Up),
            (Btn::DDown, Key::Down),
            (Btn::DLeft, Key::Left),
            (Btn::DRight, Key::Right),
            (Btn::LShoulder, Key::PageUp),
            (Btn::RShoulder, Key::PageDown),
        ]
        .into_iter()
        .enumerate()
        {
            if (b == Btn::LShoulder && team.is_some()) || (b == Btn::RShoulder && list) {
                continue;
            }
            if self.menu.rep[i].step(has(buttons, b), has(pressed, b), clock, &c) {
                self.tap(k, &mut out);
            }
        }
        // RB with a page up (the cascade or the TEAM page): classified like the game
        // layout's RB. Let go before the hold time: the stock Zulu (its key, tapped); reaching it: the
        // TEAM key (SmartGoRose) once, which toggles the TEAM page or switches to it; the later release
        // sends nothing. Never Page Down. A press arrives between frames, so it counts from the frame before.
        if list {
            let rb_down = has(buttons, Btn::RShoulder);
            if has(pressed, Btn::RShoulder) && self.menu.rb_at.is_none() {
                self.menu.rb_at = Some(clock - f64::from(dt));
                self.menu.rb_sent = false;
            }
            if let Some(t0) = self.menu.rb_at {
                if rb_down && !self.menu.rb_sent && clock - t0 >= self.cfg.rb_hold_secs - 1e-6 {
                    self.menu.rb_sent = true;
                    if let Some(b) = self.cfg.layout.rose
                        && let Target::Key(k) = b.target
                    {
                        self.tap(k, &mut out);
                    }
                }
                if !rb_down {
                    if !self.menu.rb_sent
                        && let Target::Key(k) = self.cfg.layout.zulu.target
                    {
                        self.tap(k, &mut out);
                    }
                    self.menu.rb_at = None;
                }
            }
        } else {
            self.menu.rb_at = None;
        }
        // The command list's Fast toggle: L3 taps Shift; the list holds Run for the order.
        if list && has(pressed, Btn::LStick) {
            self.tap(Key::Shift, &mut out);
        }
        if has(pressed, Btn::East) || has(pressed, Btn::Start) {
            self.tap(Key::Escape, &mut out);
        }
        if has(pressed, Btn::West) {
            self.tap(Key::Enter, &mut out);
        }

        // Left stick, vertical: the mouse wheel (SDL's up is negative y; wheel up is positive).
        let live = ((s.ly.abs() - c.wheel_dead) / (1.0 - c.wheel_dead)).clamp(0.0, 1.0);
        if live == 0.0 {
            self.menu.wheel = 0.0;
        } else {
            let sign = if s.ly < 0.0 { 1.0 } else { -1.0 };
            if self.menu.wheel * sign < 0.0 {
                self.menu.wheel = 0.0;
            }
            self.menu.wheel += sign * live * c.wheel_notches_per_sec * dt;
            while self.menu.wheel.abs() >= 1.0 {
                let n = self.menu.wheel.signum();
                self.menu.wheel -= n;
                out.push(Out::Wheel { delta: 120 * n as i32 });
            }
        }

        // The cursor: right stick through the menu curve, plus the right trackpad.
        let (sx, sy) = shape_stick(s.rx, s.ry, c.dead_zone, c.exponent);
        let picture = pointer_scale(s);
        let per_count = c.top_px_per_sec / c.cursor_gain * dt * picture;
        let (px, py) = self.menu.pad.update(&s.right_pad, dt);
        let pad = c.trackpad_scale * picture;
        let (dx, dy) = self.menu.cursor.add(sx * per_count + px * pad, sy * per_count + py * pad);
        if dx != 0 || dy != 0 {
            out.push(Out::MouseDelta { dx, dy });
        }
        out
    }

    /// The menu-mode events since the last call.
    pub fn take_menu_log(&mut self) -> Vec<MenuNote> {
        std::mem::take(&mut self.menu_log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;

    const DT: f64 = 0.01;

    fn key(k: Key, down: bool) -> Out {
        let (vk, scan) = k.codes();
        Out::Key { vk, scan, down }
    }

    fn click(button: u8, down: bool) -> Out {
        Out::MouseButton { button, down }
    }

    /// A mapper driven at 100 frames a second on an explicit clock, so repeat times are exact.
    struct Rig {
        m: Mapper,
        t: f64,
        menu: Option<bool>,
    }

    impl Rig {
        fn new(menu: Option<bool>) -> Self {
            Self { m: Mapper::new(MapperCfg::default()), t: 0.0, menu }
        }

        /// A frame with `s` (its `menu_up` and clock are set here); events with their times.
        fn frame(&mut self, mut s: PadState) -> Vec<(f64, Out)> {
            self.t += DT;
            s.now = self.t;
            s.menu_up = self.menu;
            let t = self.t;
            self.m.update(&s, DT as f32).into_iter().map(|o| (t, o)).collect()
        }

        /// `secs` of frames with the same state.
        fn hold(&mut self, s: &PadState, secs: f64) -> Vec<(f64, Out)> {
            (0..(secs / DT).round() as usize).flat_map(|_| self.frame(s.clone())).collect()
        }

        fn idle(&mut self, secs: f64) -> Vec<(f64, Out)> {
            self.hold(&PadState::default(), secs)
        }
    }

    fn pad(btn: Btn) -> PadState {
        PadState { buttons: btn.bit(), ..PadState::default() }
    }

    fn outs(ev: &[(f64, Out)]) -> Vec<Out> {
        ev.iter().map(|(_, o)| *o).collect()
    }

    /// A rig already in menu mode and settled.
    fn in_menu() -> Rig {
        let mut r = Rig::new(Some(true));
        r.idle(0.2);
        r
    }

    // ---- the table, one control at a time ----

    #[test]
    fn lt_is_a_right_click_in_menu_mode() {
        let mut r = in_menu();
        let ev = outs(&r.hold(&PadState { lt: 1.0, ..PadState::default() }, 0.1));
        assert_eq!(ev.iter().filter(|e| **e == click(1, true)).count(), 1, "{ev:?}");
        let ev = outs(&r.idle(0.1));
        assert!(ev.contains(&click(1, false)), "{ev:?}");
    }

    #[test]
    fn lb_in_a_game_menu_is_still_page_up_and_the_pad_hint_is_never_held() {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF7=SmartTeamRose\nNumPad3=SmartPadHint\n");
        let mut r = Rig { m: Mapper::new(cfg), t: 0.0, menu: Some(true) };
        r.idle(0.2);
        let ev = outs(&r.hold(&pad(Btn::LShoulder), 0.1));
        assert!(ev.contains(&key(Key::PageUp, true)), "{ev:?}");
        assert!(!ev.contains(&key(Key::F7, true)), "{ev:?}");
        assert!(!ev.contains(&key(Key::NumPad3, true)), "{ev:?}");
    }

    #[test]
    fn dpad_taps_the_arrow_keys() {
        for (b, k) in [(Btn::DUp, Key::Up), (Btn::DDown, Key::Down), (Btn::DLeft, Key::Left), (Btn::DRight, Key::Right)] {
            let mut r = in_menu();
            let ev = outs(&r.hold(&pad(b), 0.3));
            assert_eq!(ev, vec![key(k, true), key(k, false)], "{b:?} press and hold under the repeat delay");
            assert!(r.idle(0.3).is_empty(), "{b:?} release sends nothing more");
        }
    }

    #[test]
    fn a_and_rt_and_the_right_pad_click_hold_the_left_button() {
        let rt = PadState { rt: 1.0, ..PadState::default() };
        for (name, s) in [("A", pad(Btn::South)), ("RT", rt), ("right pad click", pad(Btn::RPadClick))] {
            let mut r = in_menu();
            assert_eq!(outs(&r.hold(&s, 0.3)), vec![click(0, true)], "{name} presses once and holds");
            assert_eq!(outs(&r.idle(0.3)), vec![click(0, false)], "{name} releases");
        }
    }

    #[test]
    fn two_things_on_the_left_button_release_it_only_when_both_are_up() {
        let mut r = in_menu();
        let both = PadState { buttons: Btn::South.bit(), rt: 1.0, ..PadState::default() };
        assert_eq!(outs(&r.hold(&both, 0.1)), vec![click(0, true)]);
        assert!(r.hold(&PadState { rt: 1.0, ..PadState::default() }, 0.1).is_empty(), "A up, RT still down");
        assert_eq!(outs(&r.idle(0.1)), vec![click(0, false)]);
    }

    #[test]
    fn y_and_the_left_pad_click_hold_the_right_button() {
        for (name, b) in [("Y", Btn::North), ("left pad click", Btn::LPadClick)] {
            let mut r = in_menu();
            assert_eq!(outs(&r.hold(&pad(b), 0.3)), vec![click(1, true)], "{name}");
            assert_eq!(outs(&r.idle(0.3)), vec![click(1, false)], "{name}");
        }
    }

    #[test]
    fn a_second_b_while_the_first_escape_is_still_down_taps_again() {
        // Two quick B presses 20 ms apart, inside the 40 ms tap: two Escapes, not one (a
        // list box takes the first Escape itself, so the second is the one that goes back).
        let mut r = in_menu();
        let mut ev = r.frame(pad(Btn::East));
        ev.extend(r.frame(PadState::default()));
        ev.extend(r.frame(pad(Btn::East)));
        ev.extend(r.idle(0.2));
        let o = outs(&ev);
        let downs = o.iter().filter(|e| **e == key(Key::Escape, true)).count();
        let ups = o.iter().filter(|e| **e == key(Key::Escape, false)).count();
        assert_eq!((downs, ups), (2, 2), "{o:?}");
        assert_eq!(o.first(), Some(&key(Key::Escape, true)), "{o:?}");
        assert_eq!(o.last(), Some(&key(Key::Escape, false)), "{o:?}");
    }

    #[test]
    fn b_and_start_tap_escape_once_and_never_repeat_it() {
        for b in [Btn::East, Btn::Start] {
            let mut r = in_menu();
            let ev = r.hold(&pad(b), 2.0);
            assert_eq!(outs(&ev), vec![key(Key::Escape, true), key(Key::Escape, false)], "{b:?}");
            let up = ev[1].0 - ev[0].0;
            assert!((0.03..0.08).contains(&up), "{b:?}: down for {up} s");
        }
    }

    #[test]
    fn x_taps_enter() {
        let mut r = in_menu();
        assert_eq!(outs(&r.hold(&pad(Btn::West), 0.3)), vec![key(Key::Enter, true), key(Key::Enter, false)]);
    }

    #[test]
    fn the_shoulders_tap_the_page_keys() {
        for (b, k) in [(Btn::LShoulder, Key::PageUp), (Btn::RShoulder, Key::PageDown)] {
            let mut r = in_menu();
            assert_eq!(outs(&r.hold(&pad(b), 0.3)), vec![key(k, true), key(k, false)], "{b:?}");
        }
    }

    #[test]
    fn a_tap_between_two_frames_still_taps() {
        let mut r = in_menu();
        let s = PadState { edges: vec![(Btn::West, true, r.t + 0.003), (Btn::West, false, r.t + 0.006)], ..PadState::default() };
        let ev = outs(&r.frame(s));
        assert!(ev.contains(&key(Key::Enter, true)), "{ev:?}");
        let rest = outs(&r.idle(0.2));
        assert!(rest.contains(&key(Key::Enter, false)), "{rest:?}");
    }

    #[test]
    fn everything_else_does_nothing() {
        // (LT is a right click since the command list.)
        for b in [Btn::Back, Btn::Misc, Btn::LStick, Btn::RStick, Btn::LGrip1, Btn::RGrip1, Btn::LGrip2, Btn::RGrip2] {
            let mut r = in_menu();
            let s = pad(b);
            assert!(r.hold(&s, 1.0).is_empty(), "{b:?} press and hold");
            assert!(r.idle(0.5).is_empty(), "{b:?} release");
        }
    }

    #[test]
    fn nothing_from_the_game_layout_leaks_into_a_menu() {
        // A would be Space, L3 Run (a right click), the left stick W A S D, the left pad a wheel.
        let mut r = in_menu();
        let s = PadState {
            buttons: Btn::South.bit() | Btn::LStick.bit() | Btn::East.bit() | Btn::West.bit(),
            lx: 1.0,
            left_pad: Touch { down: true, x: 0.5, y: 0.2 },
            ..PadState::default()
        };
        let ev = outs(&r.hold(&s, 1.0));
        let allowed = [click(0, true), key(Key::Escape, true), key(Key::Escape, false), key(Key::Enter, true), key(Key::Enter, false)];
        assert!(ev.iter().all(|o| allowed.contains(o)), "{ev:?}");
        assert!(!ev.iter().any(|o| matches!(o, Out::Wheel { .. } | Out::MouseDelta { .. })), "{ev:?}");
    }

    // ---- repeat ----

    #[test]
    fn a_held_direction_repeats_after_0_4_s_then_ten_a_second() {
        let mut r = in_menu();
        let t0 = r.t;
        let ev = r.hold(&pad(Btn::DDown), 1.0);
        let downs: Vec<f64> = ev.iter().filter(|(_, o)| *o == key(Key::Down, true)).map(|(t, _)| t - t0).collect();
        let want = [0.01, 0.41, 0.51, 0.61, 0.71, 0.81, 0.91];
        assert_eq!(downs.len(), want.len(), "{downs:?}");
        for (g, w) in downs.iter().zip(want) {
            assert!((g - w).abs() < 0.025, "got {downs:?}, want {want:?}");
        }
        let ups = ev.iter().filter(|(_, o)| *o == key(Key::Down, false)).count();
        assert_eq!(ups, downs.len(), "every tap lets go");
    }

    #[test]
    fn the_page_keys_repeat_too_and_letting_go_stops_it() {
        let mut r = in_menu();
        let n = r.hold(&pad(Btn::RShoulder), 0.75).iter().filter(|(_, o)| *o == key(Key::PageDown, true)).count();
        assert_eq!(n, 5, "taps at 0, 0.4, 0.5, 0.6 and 0.7 s into the hold");
        r.idle(0.1);
        assert!(r.idle(1.0).is_empty());
    }

    // ---- the cursor ----

    fn sum_delta(ev: &[(f64, Out)]) -> (i32, i32) {
        ev.iter().fold((0, 0), |a, (_, o)| match o {
            Out::MouseDelta { dx, dy } => (a.0 + dx, a.1 + dy),
            _ => a,
        })
    }

    /// Counts a stick deflection of `d` should move the cursor by in `secs`, from the curve.
    fn want_counts(d: f32, secs: f32) -> f32 {
        let c = MenuCfg::default();
        let m = ((d - c.dead_zone) / (1.0 - c.dead_zone)).clamp(0.0, 1.0);
        m.powf(c.exponent) * c.top_px_per_sec / c.cursor_gain * secs
    }

    #[test]
    fn the_right_stick_at_the_rim_crosses_840_counts_a_second() {
        let mut r = in_menu();
        let (dx, dy) = sum_delta(&r.hold(&PadState { rx: 1.0, ..PadState::default() }, 1.0));
        assert!((dx as f32 - 840.0).abs() <= 2.0, "{dx}");
        assert_eq!(dy, 0);
        let (dx, dy) = sum_delta(&r.hold(&PadState { ry: -1.0, ..PadState::default() }, 0.5));
        assert_eq!(dx, 0);
        assert!((dy as f32 + 420.0).abs() <= 2.0, "{dy}");
    }

    #[test]
    fn the_cursor_crosses_a_large_menu_in_the_same_time() {
        let stick = |lines| {
            let s = PadState { rx: 1.0, menu_lines: lines, ..PadState::default() };
            sum_delta(&in_menu().hold(&s, 1.0)).0
        };
        let finger = |lines| {
            let mut r = in_menu();
            let frame = |i: i32| PadState {
                right_pad: Touch { down: true, x: 0.2 + 0.01 * i as f32, y: 0.5 },
                menu_lines: lines,
                ..PadState::default()
            };
            (0..20).map(|i| sum_delta(&r.frame(frame(i))).0).sum::<i32>()
        };
        for (name, counts) in [("stick", &stick as &dyn Fn(u32) -> i32), ("finger", &finger)] {
            let one = counts(480);
            assert_eq!((counts(0), counts(240)), (one, one), "{name}: unknown or smaller");
            assert!((counts(2160) as f32 - 4.5 * one as f32).abs() <= 5.0, "{name}: {one}, {}", counts(2160));
        }
    }

    #[test]
    fn a_light_push_is_not_rounded_to_zero() {
        // 0.2 deflection moves about 11 counts a second: a fraction of a count a frame.
        let mut r = in_menu();
        let (dx, _) = sum_delta(&r.hold(&PadState { rx: 0.2, ..PadState::default() }, 1.0));
        let want = want_counts(0.2, 1.0);
        assert!(want > 5.0 && (dx as f32 - want).abs() <= 1.0, "got {dx}, want {want}");
    }

    #[test]
    fn inside_the_dead_zone_the_cursor_stays() {
        let mut r = in_menu();
        assert!(r.hold(&PadState { rx: 0.08, ry: 0.08, ..PadState::default() }, 1.0).is_empty());
    }

    #[test]
    fn the_curve_is_deflection_to_the_1_8() {
        let mut r = in_menu();
        let half = sum_delta(&r.hold(&PadState { rx: 0.56, ..PadState::default() }, 1.0)).0 as f32;
        // 0.56 is half way through the live range (0.12..1): half^1.8 of the top speed.
        assert!((half - 840.0 * 0.5f32.powf(1.8)).abs() <= 2.0, "{half}");
    }

    #[test]
    fn the_right_trackpad_moves_the_cursor() {
        let mut r = in_menu();
        let mut total = 0;
        for i in 0..20 {
            let s = PadState { right_pad: Touch { down: true, x: 0.2 + 0.01 * i as f32, y: 0.5 }, ..PadState::default() };
            total += sum_delta(&r.frame(s)).0;
        }
        assert!(total > 100, "{total}");
    }

    // ---- the wheel ----

    fn wheel_sum(ev: &[(f64, Out)]) -> i32 {
        ev.iter().map(|(_, o)| if let Out::Wheel { delta } = o { *delta } else { 0 }).sum()
    }

    #[test]
    fn the_left_stick_scrolls_eight_notches_a_second_at_the_rim() {
        let mut r = in_menu();
        // SDL: up is negative y, and wheel up is positive.
        let up = wheel_sum(&r.hold(&PadState { ly: -1.0, ..PadState::default() }, 1.0));
        assert!((up - 8 * 120).abs() <= 120, "{up}");
        let down = wheel_sum(&r.hold(&PadState { ly: 1.0, ..PadState::default() }, 0.5));
        assert!((down + 4 * 120).abs() <= 120, "{down}");
    }

    #[test]
    fn a_light_push_scrolls_slower_and_a_sideways_one_not_at_all() {
        let mut r = in_menu();
        let slow = wheel_sum(&r.hold(&PadState { ly: -0.5, ..PadState::default() }, 1.0));
        assert!(slow > 0 && slow < 6 * 120, "{slow}");
        assert!(r.hold(&PadState { ly: -0.2, ..PadState::default() }, 1.0).is_empty(), "inside the dead zone");
        assert!(r.hold(&PadState { lx: 1.0, ..PadState::default() }, 1.0).is_empty(), "left/right does nothing");
    }

    // ---- the mode change ----

    /// The pad held while the mode flips: game outputs before, none during, then released.
    #[test]
    fn a_held_a_going_into_a_menu_lets_go_of_space_and_does_not_click() {
        let mut r = Rig::new(Some(false));
        let space = key(Key::Space, true);
        let ev = outs(&r.hold(&pad(Btn::South), 0.2));
        assert!(ev.contains(&space), "A is the action key in the game: {ev:?}");
        r.menu = Some(true);
        let ev = outs(&r.hold(&pad(Btn::South), 0.5));
        assert_eq!(ev, vec![key(Key::Space, false)], "released at the edge, nothing after");
        assert!(r.idle(0.2).is_empty(), "letting go sends nothing");
        assert_eq!(outs(&r.hold(&pad(Btn::South), 0.2)), vec![click(0, true)], "a fresh press clicks");
    }

    #[test]
    fn a_held_a_coming_out_of_a_menu_lets_go_of_the_click_and_does_not_act() {
        let mut r = in_menu();
        assert_eq!(outs(&r.hold(&pad(Btn::South), 0.2)), vec![click(0, true)]);
        r.menu = Some(false);
        let ev = outs(&r.hold(&pad(Btn::South), 0.5));
        assert_eq!(ev, vec![click(0, false)], "click released at the edge, no Space after");
        assert!(r.idle(0.3).iter().all(|(_, o)| *o != key(Key::Space, true)));
        let ev = outs(&r.hold(&pad(Btn::South), 0.2));
        assert!(ev.contains(&key(Key::Space, true)), "a fresh press is the game's again: {ev:?}");
    }

    #[test]
    fn rt_held_when_the_menu_opens_is_not_a_fire_click_and_not_a_menu_click() {
        let mut r = Rig::new(Some(false));
        let rt = PadState { rt: 1.0, ..PadState::default() };
        assert!(outs(&r.hold(&rt, 0.2)).contains(&click(0, true)), "fire in the game");
        r.menu = Some(true);
        assert_eq!(outs(&r.hold(&rt, 0.5)), vec![click(0, false)], "fire released, no menu click while held");
        r.idle(0.1);
        assert_eq!(outs(&r.hold(&rt, 0.2)), vec![click(0, true)], "pulled again: a menu click");
    }

    #[test]
    fn b_that_closes_the_menu_does_not_crouch_in_the_game() {
        let mut r = in_menu();
        let ev = outs(&r.hold(&pad(Btn::East), 0.1));
        assert!(ev.contains(&key(Key::Escape, true)));
        r.menu = Some(false);
        let ev = outs(&r.hold(&pad(Btn::East), 1.0));
        assert!(ev.iter().all(|o| !matches!(o, Out::Key { down: true, .. })), "B held across the edge: {ev:?}");
        let ev = outs(&r.idle(1.0));
        assert!(ev.iter().all(|o| !matches!(o, Out::Key { down: true, .. })), "and no tap on release: {ev:?}");
    }

    #[test]
    fn after_the_edges_nothing_is_left_held() {
        let mut r = Rig::new(Some(false));
        r.hold(&PadState { lx: 1.0, buttons: Btn::LStick.bit(), rt: 1.0, ..PadState::default() }, 0.3);
        r.menu = Some(true);
        r.hold(&PadState { lx: 1.0, buttons: Btn::North.bit() | Btn::DUp.bit(), ..PadState::default() }, 0.3);
        r.menu = Some(false);
        r.hold(&PadState { buttons: Btn::North.bit(), ..PadState::default() }, 0.3);
        r.idle(0.5);
        assert!(r.m.release_all().is_empty(), "no key or button left down");
    }

    #[test]
    fn the_mapper_notes_each_edge_with_what_was_dead() {
        let mut r = Rig::new(Some(false));
        r.idle(0.1);
        r.menu = Some(true);
        r.frame(pad(Btn::South));
        r.menu = Some(false);
        r.frame(PadState::default());
        let log = r.m.take_menu_log();
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].on && log[0].dead == Btn::South.bit(), "{:?}", log[0]);
        assert!(!log[1].on && log[1].dead == 0, "{:?}", log[1]);
        assert!(r.m.take_menu_log().is_empty());
    }

    #[test]
    fn unknown_is_the_game() {
        let mut r = Rig::new(None);
        let ev = outs(&r.hold(&pad(Btn::South), 0.2));
        assert!(ev.contains(&key(Key::Space, true)), "{ev:?}");
        assert!(r.m.take_menu_log().is_empty(), "None never enters menu mode");
    }

    // ---- the operative selector ----

    #[test]
    fn the_selectors_cursor_goes_by_its_size_and_the_look_does_not() {
        let turned = |menu: bool, lines| {
            let mut r = Rig::new(Some(false));
            r.hold(&pad(Btn::Back), 0.6);
            r.menu = Some(menu);
            r.hold(&pad(Btn::Back), 0.1);
            let s = PadState { buttons: Btn::Back.bit(), rx: 1.0, menu_lines: lines, ..PadState::default() };
            sum_delta(&r.hold(&s, 0.5)).0
        };
        let one = turned(true, 480);
        assert!(one > 0 && (turned(true, 2160) as f32 - 4.5 * one as f32).abs() <= 5.0, "{one}, {}", turned(true, 2160));
        assert_eq!(turned(false, 2160), one, "no menu: the look keeps its speed");
    }

    /// The selector is a menu the pad opens by holding a key (View held, key 7): the game raises
    /// its menu flag while it shows, but taking the mode switch would let go of that key and close
    /// it at once. The pad stays in the game's layout (the stick moves the cursor, RT clicks) until
    /// the selector has closed.
    #[test]
    fn the_operative_selector_the_pad_holds_is_not_menu_mode() {
        let mut r = Rig::new(Some(false));
        let seven = key(Key::Num7, true);
        let ev = outs(&r.hold(&pad(Btn::Back), 0.6));
        assert!(ev.contains(&seven), "View held: the selector key: {ev:?}");
        r.menu = Some(true); // the game shows its selector and raises the flag
        let ev = outs(&r.hold(&pad(Btn::Back), 0.5));
        assert!(ev.is_empty(), "the key stays down, no mode switch: {ev:?}");
        assert!(r.m.take_menu_log().is_empty(), "no menu_latch");
        // The stick still moves the cursor the game's way, RT still clicks.
        let ev = r.hold(&PadState { buttons: Btn::Back.bit(), rt: 1.0, ..PadState::default() }, 0.2);
        assert!(outs(&ev).contains(&click(0, true)), "RT picks: {ev:?}");
        // View let go: the key comes up; the flag is still up for a frame or two.
        let ev = outs(&r.hold(&PadState::default(), 0.1));
        assert!(ev.contains(&key(Key::Num7, false)), "{ev:?}");
        assert!(r.m.take_menu_log().is_empty(), "still no mode switch while the selector closes");
        r.menu = Some(false);
        r.idle(0.1);
        r.menu = Some(true); // a real menu afterwards (ESC)
        r.idle(0.1);
        let ev = outs(&r.hold(&pad(Btn::South), 0.2));
        assert_eq!(ev, vec![click(0, true)], "menu mode again: A clicks");
    }

    #[test]
    fn a_selector_the_pad_did_not_open_is_an_ordinary_menu() {
        let mut r = Rig::new(Some(false));
        r.idle(0.1);
        r.menu = Some(true);
        r.idle(0.1);
        assert_eq!(outs(&r.hold(&pad(Btn::South), 0.2)), vec![click(0, true)]);
    }

    // ---- identity ----

    /// A deterministic pseudo-random pad: buttons, sticks, triggers, touches, edges.
    fn scripted(frames: usize) -> Vec<PadState> {
        let mut x = 0x2545_F491u32;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let mut buttons = 0u32;
        let mut v = Vec::new();
        for i in 0..frames {
            if rnd() % 7 == 0 {
                buttons ^= Btn::ALL[(rnd() % 23) as usize].bit();
            }
            let f = |r: u32| (r % 2001) as f32 / 1000.0 - 1.0;
            v.push(PadState {
                buttons,
                lx: f(rnd()),
                ly: f(rnd()),
                rx: f(rnd()),
                ry: f(rnd()),
                lt: (rnd() % 1001) as f32 / 1000.0,
                rt: (rnd() % 1001) as f32 / 1000.0,
                left_pad: Touch { down: rnd() % 3 == 0, x: (rnd() % 1001) as f32 / 1000.0, y: (rnd() % 1001) as f32 / 1000.0 },
                right_pad: Touch { down: rnd() % 3 == 0, x: (rnd() % 1001) as f32 / 1000.0, y: (rnd() % 1001) as f32 / 1000.0 },
                now: (i + 1) as f64 / 60.0,
                rose_mask: if rnd() % 5 == 0 { Some(rnd() % 128) } else { None },
                observing: rnd() % 50 == 0,
                ..PadState::default()
            });
        }
        v
    }

    #[test]
    fn menu_up_false_and_unknown_are_byte_identical_to_each_other_over_a_long_random_play() {
        let mut a = Mapper::new(MapperCfg::default());
        let mut b = Mapper::new(MapperCfg::default());
        let mut total = 0;
        for s in scripted(6000) {
            let sa = PadState { menu_up: None, ..s.clone() };
            let sb = PadState { menu_up: Some(false), ..s };
            let (oa, ob) = (a.update(&sa, 1.0 / 60.0), b.update(&sb, 1.0 / 60.0));
            assert_eq!(oa, ob);
            total += oa.len();
        }
        assert!(total > 500, "the script exercises the mapper: {total} events");
        assert!(a.take_menu_log().is_empty() && b.take_menu_log().is_empty());
    }

    #[test]
    fn menu_up_true_for_the_whole_random_play_never_sends_a_gameplay_key() {
        let mut m = Mapper::new(MapperCfg::default());
        let menu_keys = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Enter, Key::Escape, Key::PageUp, Key::PageDown];
        let allowed: Vec<(u8, u16)> = menu_keys.iter().map(|k| k.codes()).collect();
        for s in scripted(6000) {
            for o in m.update(&PadState { menu_up: Some(true), ..s }, 1.0 / 60.0) {
                if let Out::Key { vk, scan, .. } = o {
                    assert!(allowed.contains(&(vk, scan)), "gameplay key {vk:#x} in a menu");
                }
            }
        }
    }

    // ---- RB in a page (the LB cascade or the TEAM page: mask 4096) ----

    /// A mapper whose profile binds the mod's keys: F7 SmartTeamRose (the cascade), F6 SmartGoRose
    /// (the TEAM page), NumPad3 the pad hint. Driven with the command-list bit and no game menu.
    fn page_rig() -> Rig {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nF7=SmartTeamRose\nF6=SmartGoRose\nNumPad3=SmartPadHint\n");
        Rig { m: Mapper::new(cfg), t: 0.0, menu: None }
    }

    fn listed(mut s: PadState) -> PadState {
        s.rose_mask = Some(crate::mapper::STATE_LIST);
        s
    }

    fn taps(ev: &[(f64, Out)], k: Key) -> Vec<f64> {
        ev.iter().filter(|(_, o)| *o == key(k, true)).map(|(t, _)| *t).collect()
    }

    /// Review Focus 2: RB released under the hold time is the stock Zulu (Comma); reaching it taps the
    /// TEAM key (F6) once, and its release then sends nothing. Never PageDown with a page up.
    #[test]
    fn rb_in_a_page_is_zulu_below_the_hold_time_and_the_page_key_above() {
        for (secs, zulu, rose) in [(0.39, 1, 0), (0.41, 0, 1), (0.40, 0, 1)] {
            let mut r = page_rig();
            r.hold(&listed(PadState::default()), 0.2);
            let start = r.t;
            let mut ev = r.hold(&listed(pad(Btn::RShoulder)), secs);
            ev.extend(r.hold(&listed(PadState::default()), 0.3));
            assert_eq!(taps(&ev, Key::Comma).len(), zulu, "{secs} s: {ev:?}");
            assert_eq!(taps(&ev, Key::F6).len(), rose, "{secs} s: {ev:?}");
            assert!(taps(&ev, Key::PageDown).is_empty(), "{ev:?}");
            if rose == 1 {
                let at = taps(&ev, Key::F6)[0] - start;
                assert!((at - 0.40).abs() < 0.015, "the TEAM key goes at the hold time, not the release: {at}");
            }
        }
    }

    #[test]
    fn an_rb_held_across_the_mask_rise_does_nothing_until_released() {
        let mut r = page_rig();
        r.hold(&PadState { menu_up: None, ..pad(Btn::RShoulder) }, 0.1);
        let mut ev = r.hold(&listed(pad(Btn::RShoulder)), 0.8);
        ev.extend(r.hold(&listed(PadState::default()), 0.2));
        assert!(taps(&ev, Key::Comma).is_empty() && taps(&ev, Key::F6).is_empty() && taps(&ev, Key::PageDown).is_empty(), "{ev:?}");
        // Let go and pressed again: it works.
        let ev = r.hold(&listed(pad(Btn::RShoulder)), 0.1);
        let ev2 = r.hold(&listed(PadState::default()), 0.1);
        assert_eq!(taps(&[ev, ev2].concat(), Key::Comma).len(), 1);
    }

    #[test]
    fn rb_in_a_game_menu_is_still_page_down() {
        let mut r = page_rig();
        r.menu = Some(true);
        r.idle(0.2);
        let ev = r.hold(&pad(Btn::RShoulder), 0.3);
        assert_eq!(outs(&ev), vec![key(Key::PageDown, true), key(Key::PageDown, false)]);
    }

    #[test]
    fn lb_and_rb_in_the_list_tap_their_own_keys() {
        let mut r = page_rig();
        r.hold(&listed(PadState::default()), 0.2);
        let mut ev = r.hold(&listed(pad(Btn::LShoulder)), 0.1);
        ev.extend(r.hold(&listed(PadState::default()), 0.1));
        assert_eq!(taps(&ev, Key::F7).len(), 1, "LB taps the cascade key: {ev:?}");
        let mut ev = r.hold(&listed(pad(Btn::RShoulder)), 0.6);
        ev.extend(r.hold(&listed(PadState::default()), 0.1));
        assert_eq!(taps(&ev, Key::F6).len(), 1, "RB held taps the TEAM key: {ev:?}");
        assert!(taps(&ev, Key::PageDown).is_empty() && taps(&ev, Key::PageUp).is_empty(), "{ev:?}");
    }

    fn downs(outs: &[Out]) -> usize {
        let down = |o: &&Out| {
            matches!(
                o,
                Out::Key { down: true, .. } | Out::MouseButton { down: true, .. }
            )
        };
        outs.iter().filter(down).count()
    }

    #[test]
    fn a_pad_that_takes_over_is_dead_but_for_the_press_that_did_it() {
        let held = PadState {
            buttons: Btn::South.bit() | Btn::West.bit(),
            rt: 1.0,
            edges: vec![(Btn::South, true, 1.0)],
            now: 1.0,
            ..PadState::default()
        };
        for (menu, mask) in [(false, 0), (true, 0), (false, STATE_DEFUSE)] {
            let mut m = Mapper::new(MapperCfg::default());
            m.take_over(Btn::South.bit());
            let mut out = Vec::new();
            for i in 0..60 {
                let s = PadState {
                    now: 1.0 + 0.02 * f64::from(i),
                    edges: if i == 0 { held.edges.clone() } else { vec![] },
                    menu_up: Some(menu),
                    rose_mask: Some(mask),
                    ..held.clone()
                };
                out.extend(m.update(&s, 0.02));
            }
            assert_eq!(
                downs(&out),
                1,
                "A alone, once: menu {menu}, {mask}: {out:?}"
            );
            // Let go and pulled again, the trigger is alive.
            for (rt, now) in [(0.0, 3.0), (1.0, 3.1)] {
                out = m.update(
                    &PadState {
                        rt,
                        now,
                        menu_up: Some(menu),
                        rose_mask: Some(mask),
                        ..PadState::default()
                    },
                    0.02,
                );
            }
            assert!(mask != 0 || downs(&out) == 1, "{out:?}");
        }
    }

    #[test]
    fn a_window_without_focus_holds_nothing() {
        let mut cfg = MapperCfg::default();
        cfg.chords.on = true;
        let mut m = Mapper::new(cfg);
        let mut out = Vec::new();
        let at = |now: f64, rx: f32| PadState {
            buttons: Btn::East.bit(),
            rt: 1.0,
            ly: -1.0,
            rx,
            now,
            ..PadState::default()
        };
        out.extend(m.update(&at(1.0, 0.0), 0.02));
        out.extend(m.update(&at(1.1, 0.8), 0.02));
        assert_eq!(
            downs(&out),
            3,
            "fire, forward and the fluid posture: {out:?}"
        );
        out = m.let_go();
        assert_eq!((out.len(), downs(&out)), (3, 0), "{out:?}");
        for i in 0..50 {
            let outs = m.update(&at(1.2 + 0.02 * f64::from(i), 0.0), 0.02);
            assert_eq!(downs(&outs), 0, "{outs:?}");
        }
        m.update(
            &PadState {
                now: 3.0,
                ..PadState::default()
            },
            0.02,
        );
        let again = m.update(
            &PadState {
                ly: -1.0,
                rt: 1.0,
                now: 3.1,
                ..PadState::default()
            },
            0.02,
        );
        assert_eq!(downs(&again), 2, "{again:?}");
    }

    /// The keys that go down or up, and nothing else.
    fn keys(out: &[Out]) -> Vec<(u8, bool)> {
        let of = |o: &Out| match *o {
            Out::Key { vk, down, .. } => Some((vk, down)),
            _ => None,
        };
        out.iter().filter_map(of).collect()
    }

    #[test]
    fn focus_lost_in_a_rose_orders_nothing() {
        let layout = MapperCfg::default().layout;
        let mods = layout.with_mods("[Engine.Input]\nEquals=SmartGoRose\nF9=SmartRoseCancel\n");
        let key = |b: Option<crate::layout::Binding>| match b.expect("bound").target {
            Target::Key(k) => k.codes().0,
            other => panic!("{other:?}"),
        };
        let (rose, cancel) = (key(mods.rose), key(mods.rose_cancel));
        for mode in [RoseMode::Hold, RoseMode::Toggle] {
            let mut m = Mapper::new(MapperCfg {
                layout: mods.clone(),
                rose_mode: mode,
                ..MapperCfg::default()
            });
            let mut out = Vec::new();
            for i in 0..50 {
                out.extend(m.update(
                    &PadState {
                        buttons: Btn::RShoulder.bit(),
                        // An entry is highlighted at the end.
                        rx: if i > 30 { 1.0 } else { 0.0 },
                        now: 1.0 + 0.02 * f64::from(i),
                        ..PadState::default()
                    },
                    0.02,
                ));
            }
            assert_eq!(keys(&out), [(rose, true)], "{mode:?}: open");
            // The mod's rose does what is highlighted when its key goes up, unless it was cancelled.
            assert_eq!(
                keys(&m.let_go()),
                [(cancel, true), (rose, false), (cancel, false)],
                "{mode:?}"
            );
        }
    }

    /// The player took the key off "Close menu".
    #[test]
    fn focus_lost_in_a_rose_orders_nothing_also_without_a_cancel_key() {
        let mods = MapperCfg::default().layout.with_mods("[Engine.Input]\nEquals=SmartGoRose\n");
        assert!(mods.rose_cancel.is_none());
        let close = crate::keys::MENU_CANCEL.0;
        // The go rose, and the door's, which the script opens while A holds Action.
        for (opener, mask) in [(Btn::RShoulder, crate::mapper::ROSE_GO), (Btn::South, crate::mapper::ROSE_DOOR)] {
            for by_b in [false, true] {
                let mut m = Mapper::new(MapperCfg { layout: mods.clone(), ..MapperCfg::default() });
                let mut out = Vec::new();
                let frame = |m: &mut Mapper, i: usize, more: u32| {
                    let s = PadState {
                        buttons: opener.bit() | more,
                        rx: if i > 30 { 1.0 } else { 0.0 },
                        rose_mask: Some(if i > 20 { mask } else { 0 }),
                        now: 1.0 + 0.02 * i as f64,
                        ..PadState::default()
                    };
                    m.update(&s, 0.02)
                };
                for i in 0..50 {
                    out.extend(frame(&mut m, i, 0));
                }
                let opened = keys(&out);
                let [(key, true)] = opened[..] else { panic!("{opener:?}: {opened:?}") };
                let gone = if by_b { frame(&mut m, 50, Btn::East.bit()) } else { m.let_go() };
                let gone = keys(&gone);
                assert_eq!(gone[..2], [(close, true), (close, false)], "{opener:?} {by_b}: before the key goes up");
                // A is still down after B, and it is the Action key.
                let up = !by_b || opener == Btn::RShoulder;
                assert_eq!(gone[2..].contains(&(key, false)), up, "{opener:?} {by_b}: {gone:?}");
            }
        }
    }

    #[test]
    fn focus_lost_with_the_sights_up_takes_them_down() {
        let zoom = |out: &[Out]| -> Vec<bool> {
            let Target::Key(k) = MapperCfg::default().layout.zoom.target else {
                panic!("a key");
            };
            let keys = keys(out).into_iter();
            keys.filter(|e| e.0 == k.codes().0).map(|e| e.1).collect()
        };
        let mut wrong = Vec::new();
        // How long LT is down, and for how long it is up then, in frames.
        for (pulled, up) in [(1, 0), (2, 0), (40, 0), (40, 1), (40, 40), (3, 1), (2, 2)] {
            let mut m = Mapper::new(MapperCfg::default());
            let mut now = 1.0;
            let mut out = Vec::new();
            let mut frames = |m: &mut Mapper, n: usize, lt: f32| {
                let mut out = Vec::new();
                for _ in 0..n {
                    now += 0.005;
                    let s = PadState {
                        lt,
                        now,
                        ..PadState::default()
                    };
                    out.extend(m.update(&s, 0.005));
                }
                out
            };
            out.extend(frames(&mut m, pulled, 1.0));
            out.extend(frames(&mut m, up, 0.0));
            out.extend(m.let_go());
            let lost = zoom(&out);
            // Each press switches the sights, and they are down at the start.
            let presses = lost.iter().filter(|d| **d).count();
            if presses % 2 != 0 || lost.last() == Some(&true) {
                wrong.push((pulled, up, lost));
            }
            // Still pulled when the focus is back: nothing, until it is pulled again.
            let mut back = frames(&mut m, 40, 1.0);
            back.extend(frames(&mut m, 40, 0.0));
            assert_eq!(zoom(&back), [], "{pulled} {up}");
            assert_eq!(
                zoom(&frames(&mut m, 40, 1.0)),
                [true, false],
                "{pulled} {up}"
            );
        }
        assert!(wrong.is_empty(), "(down, up, Zoom): {wrong:?}");
    }

    /// A reload takes the sights down, but only once its press has reached the game.
    #[test]
    fn focus_lost_with_a_reload_waiting_leaves_the_sights_down() {
        let layout = MapperCfg::default().layout;
        let code = |t: Target| match t {
            Target::Key(k) => k.codes().0,
            other => panic!("{other:?}"),
        };
        let (zoom, reload) = (code(layout.zoom.target), code(layout.reload.target));
        let lt = Btn::LTrigger.bit();
        let (b, x) = (Btn::East.bit(), Btn::West.bit());
        // What is down in each frame of 5 ms. A press is sent every 0.1 s or so at most.
        let cases: [(&str, Vec<u32>); 4] = [
            ("nothing sent yet", vec![b, 0, lt, lt | x, lt]),
            ("only the sights sent", vec![lt, lt | x, lt]),
            ("both sent", [vec![lt, lt | x], vec![lt; 60]].concat()),
            ("LT let go too", vec![lt, lt | x, lt, 0]),
        ];
        for (name, frames) in cases {
            let mut m = Mapper::new(MapperCfg::default());
            let mut out = Vec::new();
            for (i, held) in frames.iter().enumerate() {
                let s = PadState {
                    buttons: held & !lt,
                    lt: if held & lt != 0 { 1.0 } else { 0.0 },
                    now: 1.0 + 0.005 * i as f64,
                    ..PadState::default()
                };
                out.extend(m.update(&s, 0.005));
            }
            out.extend(m.let_go());
            let mut up = false;
            for (vk, _) in keys(&out).into_iter().filter(|k| k.1) {
                up = if vk == zoom { !up } else { up && vk != reload };
            }
            assert!(!up, "{name}: {out:?}");
        }
    }

    /// The focus can be back before the script has closed the door rose that the loss cancelled.
    #[test]
    fn a_door_rose_that_the_lost_focus_cancelled_does_not_come_back() {
        let layout = MapperCfg::default().layout;
        let mut m = Mapper::new(MapperCfg {
            layout: layout.with_mods("[Engine.Input]\nEquals=SmartGoRose\nF9=SmartRoseCancel\n"),
            ..MapperCfg::default()
        });
        let at = |i: u32, buttons: u32, mask: u32| PadState {
            buttons,
            rose_mask: Some(mask),
            now: 1.0 + 0.02 * f64::from(i),
            ..PadState::default()
        };
        for i in 0..30 {
            let mask = if i > 20 { crate::mapper::ROSE_DOOR } else { 0 };
            m.update(&at(i, Btn::South.bit(), mask), 0.02);
        }
        assert!(m.rose.is_some(), "the door rose is open");
        m.let_go();
        for i in 30..35 {
            m.update(&at(i, 0, crate::mapper::ROSE_DOOR), 0.02);
            assert!(m.rose.is_none(), "{i}");
        }
        // The next one is a new one.
        m.update(&at(35, 0, 0), 0.02);
        m.update(&at(36, 0, crate::mapper::ROSE_DOOR), 0.02);
        assert!(m.rose.is_some());
    }

    #[test]
    fn a_touch_that_is_held_through_the_loss_of_focus_is_dead_until_it_is_lifted() {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nEquals=SmartGoRose\n");
        let mut m = Mapper::new(cfg);
        let touch = |now: f64, x: f32, down: bool| {
            let finger = Touch { down, x, y: 0.5 };
            PadState {
                left_pad: finger,
                right_pad: finger,
                now,
                ..PadState::default()
            }
        };
        let mut out = m.update(&touch(1.0, 0.5, true), 0.02);
        out.extend(m.update(&touch(1.1, 0.5, true), 0.02));
        assert_eq!(downs(&out), 1, "the rose's key: {out:?}");
        assert_eq!(downs(&m.let_go()), 1, "only the key that closes the rose");
        for i in 0..30 {
            let i = i as f32;
            let outs = m.update(
                &touch(1.2 + 0.02 * f64::from(i), 0.5 + 0.01 * i, true),
                0.02,
            );
            assert!(outs.is_empty(), "{outs:?}");
        }
        assert!(m.update(&touch(3.0, 0.5, false), 0.02).is_empty());
        assert_eq!(
            downs(&m.update(&touch(3.1, 0.5, true), 0.02)),
            1,
            "a new touch"
        );
    }

    #[test]
    fn a_thumb_that_rests_on_the_pad_that_takes_over_opens_no_rose() {
        let slid = crate::choose::SLIDES[0];
        for (fresh, wanted) in [(Btn::West.bit(), 0), (slid, 1)] {
            let mut cfg = MapperCfg::default();
            cfg.layout = cfg.layout.with_mods("[Engine.Input]\nEquals=SmartGoRose\n");
            let mut m = Mapper::new(cfg);
            m.take_over(fresh);
            let left_pad = Touch {
                down: true,
                x: 0.5,
                y: 0.5,
            };
            let s = |now: f64| PadState {
                left_pad,
                now,
                ..PadState::default()
            };
            let mut out = m.update(&s(1.0), 0.02);
            out.extend(m.update(&s(1.1), 0.02));
            assert_eq!(downs(&out), wanted, "{out:?}");
        }
    }

    #[test]
    fn a_short_pull_of_rt_is_one_shot_or_the_roses_confirm() {
        for (menu, mask) in [(false, 0), (true, 0), (false, ROSE_DOOR)] {
            for end in [0.0, 0.3] {
                let mut m = Mapper::new(MapperCfg::default());
                let at = |now: f64, rt: f32| PadState {
                    now,
                    rt,
                    menu_up: Some(menu),
                    rose_mask: Some(mask),
                    buttons: Btn::South.bit() * u32::from(mask != 0),
                    ..PadState::default()
                };
                m.take_over(0);
                m.update(&at(1.0, 0.0), 0.02);
                let pull = PadState {
                    moves: vec![(1.01, Move::Rt(1.0)), (1.02, Move::Rt(end))],
                    ..at(1.03, end)
                };
                let mut out = m.update(&pull, 0.03);
                for i in 0..10 {
                    out.extend(m.update(&at(1.05 + 0.02 * f64::from(i), end), 0.02));
                }
                let click = |down| Out::MouseButton { button: 0, down };
                assert_eq!(
                    out,
                    [click(true), click(false)],
                    "menu {menu}, {mask}, {end}"
                );
            }
        }
    }

    #[test]
    fn a_trigger_that_is_eased_back_a_little_stays_held() {
        // Pulled and eased back to where it is not let go yet, between two frames.
        for (menu, take) in [(false, false), (false, true), (true, false), (true, true)] {
            for (b, button) in [(Btn::RTrigger, 0), (Btn::LTrigger, 1)] {
                let mut cfg = MapperCfg::default();
                cfg.layout.hold_aim = true;
                let mut m = Mapper::new(cfg);
                let rt = b == Btn::RTrigger;
                let at = |now: f64, v: f32| PadState {
                    now,
                    rt: if rt { v } else { 0.0 },
                    lt: if rt { 0.0 } else { v },
                    menu_up: Some(menu),
                    ..PadState::default()
                };
                if take {
                    m.take_over(b.bit());
                } else {
                    m.update(&at(1.0, 0.0), 0.02);
                }
                let to = |v| if rt { Move::Rt(v) } else { Move::Lt(v) };
                let pull = PadState {
                    moves: vec![(1.01, to(1.0)), (1.02, to(0.45))],
                    ..at(1.03, 0.45)
                };
                let mut out = m.update(&pull, 0.03);
                for i in 0..20 {
                    out.extend(m.update(&at(1.05 + 0.02 * f64::from(i), 0.45), 0.02));
                }
                assert_eq!(
                    (out.len(), downs(&out)),
                    (1, 1),
                    "menu {menu}, take {take}, {b:?}: {out:?}"
                );
                assert!(!menu || out == [Out::MouseButton { button, down: true }]);
                let out = m.update(&at(2.0, 0.3), 0.02);
                assert_eq!((out.len(), downs(&out)), (1, 0), "let go: {out:?}");
            }
        }
    }

    #[test]
    fn a_short_pull_of_rt_confirms_the_weapon_wheel_once() {
        let mut m = Mapper::new(MapperCfg::default());
        let mut out = Vec::new();
        for i in 0..100 {
            let now = 1.0 + 0.02 * f64::from(i);
            let mut s = PadState {
                now,
                ..PadState::default()
            };
            if i < 70 {
                s.buttons = Btn::North.bit();
            }
            // Y held opens the wheel, the D-pad picks, RT confirms between two frames.
            if (40..43).contains(&i) {
                s.buttons |= Btn::DRight.bit();
            }
            if i == 60 {
                s.moves = vec![(now - 0.01, Move::Rt(1.0)), (now - 0.005, Move::Rt(0.0))];
            }
            out.extend(m.update(&s, 0.02));
        }
        assert!(
            out.iter().any(|o| matches!(o, Out::MouseDelta { .. })),
            "the pick: {out:?}"
        );
        let clicks = out.iter().filter(|o| {
            matches!(
                o,
                Out::MouseButton {
                    button: 0,
                    down: true
                }
            )
        });
        assert_eq!(clicks.count(), 1, "{out:?}");
    }

    #[test]
    fn the_last_direction_in_the_first_frame_of_the_door_rose_counts() {
        let (right, left) = (Btn::DRight, Btn::DLeft);
        let tap = |b, t| [(b, true, t), (b, false, t + 0.005)];
        // Both in the rose's first frame, or the first one just before it, at the door.
        for early in [false, true] {
            let mut m = Mapper::new(MapperCfg::default());
            let at = |now: f64, mask: u32| PadState {
                now,
                rose_mask: Some(mask),
                buttons: Btn::South.bit(),
                ..PadState::default()
            };
            m.update(&at(1.0, STATE_DOOR_AHEAD), 0.02);
            let mut first = at(1.04, ROSE_DOOR);
            if early {
                let mut s = at(1.02, STATE_DOOR_AHEAD);
                s.buttons |= right.bit();
                s.edges = vec![(right, true, 1.01)];
                m.update(&s, 0.02);
                first.edges = vec![(right, false, 1.022)];
            } else {
                first.edges = tap(right, 1.021).to_vec();
            }
            first.edges.extend(tap(left, 1.03));
            let mut out = m.update(&first, 0.02);
            for i in 0..10 {
                out.extend(m.update(&at(1.06 + 0.02 * f64::from(i), ROSE_DOOR), 0.02));
            }
            let turns: Vec<i32> = out
                .iter()
                .filter_map(|o| {
                    if let Out::MouseDelta { dx, .. } = o {
                        Some(dx.signum())
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(turns, [-1], "early {early}: {out:?}");
        }
    }

    #[test]
    fn a_tap_in_the_first_frame_of_the_door_rose_is_its_pick() {
        for chords in [false, true] {
            for (to, dx, dy) in [
                (Btn::DRight, 1, 0),
                (Btn::DLeft, -1, 0),
                (Btn::DUp, 0, -1),
                (Btn::DDown, 0, 1),
            ] {
                let mut cfg = MapperCfg::default();
                cfg.chords.on = chords;
                let mut m = Mapper::new(cfg);
                let at = |now: f64, mask: u32, view: bool| PadState {
                    now,
                    rose_mask: Some(mask),
                    buttons: Btn::South.bit() | if view { Btn::Back.bit() } else { 0 },
                    ..PadState::default()
                };
                m.update(&at(1.0, 0, false), 0.02);
                m.update(&at(1.02, 0, chords), 0.02);
                let first = PadState {
                    edges: vec![(to, true, 1.03), (to, false, 1.035)],
                    ..at(1.04, ROSE_DOOR, chords)
                };
                let mut out = m.update(&first, 0.02);
                for i in 0..10 {
                    out.extend(m.update(&at(1.06 + 0.02 * f64::from(i), ROSE_DOOR, chords), 0.02));
                }
                assert_eq!(downs(&out), 0, "{to:?}, chords {chords}: {out:?}");
                let moved = |o: &Out| match *o {
                    Out::MouseDelta { dx, dy } => Some((dx.signum(), dy.signum())),
                    _ => None,
                };
                let flicks: Vec<_> = out.iter().filter_map(moved).collect();
                assert_eq!(flicks, [(dx, dy)], "{to:?}, chords {chords}: {out:?}");
            }
        }
    }
}
