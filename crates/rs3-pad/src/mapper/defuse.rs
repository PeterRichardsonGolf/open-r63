//! Defusal mode: the pad while a Wire Defusal panel is up (CE pack `R6WireDefusal` 0.7, the Dynamic Ops bombs).
//!
//! The panel is an interaction, not a menu: it takes the digits 1-5 (and NumPad 1-5) as wire cuts and Escape as the
//! withdraw, swallows every other key while it is up, and a second wrong cut sets the bomb off. In the game layout
//! three pad outputs are wire keys (the pad hint NumPad3, D-pad up's ROE NumPad4, night vision 5), so a stray touch
//! could cut a wire. The smart-target mod raises mask bit [`STATE_DEFUSE`] while the panel is up; the pad then sends
//! only this table:
//!
//! | Control | Sends |
//! |---|---|
//! | A | Action, held while down (the panel closes when the disarm hold drops) |
//! | D-pad up, right, down, left | wire 1, 2, 3, 4 (the keys `1`-`4`, one tap on the press) |
//! | Y | wire 5 (`5`) |
//! | B | Escape (withdraw) |
//! | everything else | nothing: no game key, no pad hint, no pulse |
//!
//! Mode change: on either edge everything held is let go and every control that is down is dead until released,
//! except A held into the panel: its Action stays held, so the disarm goes on. The keyboard is not touched.

use super::*;
use crate::keys::Key;

/// The pad's defusal table: button, the key it taps, and the log's word for it.
pub const DEFUSE_KEYS: [(Btn, Key, &str); 6] = [
    (Btn::DUp, Key::Num1, "wire1"),
    (Btn::DRight, Key::Num2, "wire2"),
    (Btn::DDown, Key::Num3, "wire3"),
    (Btn::DLeft, Key::Num4, "wire4"),
    (Btn::North, Key::Num5, "wire5"),
    (Btn::East, Key::Escape, "withdraw"),
];

/// Whether the mask says a Wire Defusal panel is up (unknown is not).
pub fn defuse_up(mask: Option<u32>) -> bool {
    mask.is_some_and(|m| m & STATE_DEFUSE != 0)
}

impl Mapper {
    /// The defusal edge: let go of everything but a held Action (A down into the panel), dead what is down.
    pub(super) fn defuse_edge(&mut self, on: bool, down: u32, clock: f64) -> Vec<Out> {
        self.defuse_mode = on;
        self.clock = clock;
        let interact = self.cfg.layout.interact.target;
        let keep = on && down & Btn::South.bit() != 0 && self.held.contains(&interact);
        if keep {
            self.held.retain(|t| *t != interact);
        }
        let out = self.release_all();
        if keep {
            self.held.push(interact);
        }
        self.dead = down & !if keep { Btn::South.bit() } else { 0 };
        self.defuse_prev = down & !self.dead;
        self.control_log.push(ControlNote { clock, kind: "defusal_mode", action: if on { "on" } else { "off" }, how: "mask" });
        out
    }

    /// One frame of defusal mode.
    pub(super) fn defuse_update(&mut self, s: &PadState, dt: f32, clock: f64) -> Vec<Out> {
        let mut out = Vec::new();
        self.clock = clock;
        let mut still = Vec::new();
        for (t, left) in std::mem::take(&mut self.pulses) {
            if left - dt <= 0.0 {
                self.set(t, false, &mut out);
            } else {
                still.push((t, left - dt));
            }
        }
        self.pulses = still;
        let buttons = s.buttons;
        let mut pressed = buttons & !self.defuse_prev;
        for e in s.edges.iter().filter(|e| e.1) {
            pressed |= e.0.bit();
        }
        self.defuse_prev = buttons;
        let interact = self.cfg.layout.interact.target;
        self.set(interact, (buttons | pressed) & Btn::South.bit() != 0, &mut out);
        for (btn, key, word) in DEFUSE_KEYS {
            if pressed & btn.bit() != 0 {
                self.tap(key, &mut out);
                self.control_log.push(ControlNote { clock, kind: "defusal_key", action: word, how: "tap" });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defuse_mapper() -> Mapper {
        let mut cfg = MapperCfg::default();
        cfg.layout = cfg.layout.with_mods("[Engine.Input]\nNumPad3=SmartPadHint\nNumPad4=SmartRoe\nF7=SmartTeamRose\n");
        Mapper::new(cfg)
    }

    fn frame(m: &mut Mapper, t: f64, buttons: u32, edges: Vec<(Btn, bool, f64)>, mask: u32) -> Vec<Out> {
        let s = PadState { buttons, now: t, edges, rose_mask: Some(mask), ..PadState::default() };
        m.update(&s, 0.02)
    }

    /// A press and release of `b` at `t` (two frames) with `mask`, then 0.3 s of idle frames: the events.
    fn press(m: &mut Mapper, t: f64, b: Btn, hold: f64, mask: u32, base: u32) -> Vec<Out> {
        let mut out = frame(m, t, base | b.bit(), vec![(b, true, t)], mask);
        let mut x = t + 0.02;
        while x < t + hold {
            out.extend(frame(m, x, base | b.bit(), vec![], mask));
            x += 0.02;
        }
        out.extend(frame(m, x, base, vec![(b, false, x)], mask));
        for i in 1..15 {
            out.extend(frame(m, x + 0.02 * f64::from(i), base, vec![], mask));
        }
        out
    }

    fn key(k: Key, down: bool) -> Out {
        let (vk, scan) = k.codes();
        Out::Key { vk, scan, down }
    }

    fn presses(ev: &[Out]) -> Vec<u8> {
        ev.iter().filter_map(|e| if let Out::Key { vk, down: true, .. } = e { Some(*vk) } else { None }).collect()
    }

    #[test]
    fn with_the_panel_up_the_wire_keys_come_only_from_the_defusal_table() {
        let mut m = defuse_mapper();
        let _ = frame(&mut m, 0.0, 0, vec![], STATE_DEFUSE);
        // D-up tapped (ROE NumPad4 in the game layout) and held (night vision 5): wire 1 once, nothing else.
        let ev = press(&mut m, 0.1, Btn::DUp, 0.04, STATE_DEFUSE, 0);
        assert_eq!(presses(&ev), vec![Key::Num1.codes().0], "{ev:?}");
        let ev = press(&mut m, 1.0, Btn::DUp, 0.8, STATE_DEFUSE, 0);
        assert_eq!(presses(&ev), vec![Key::Num1.codes().0], "a hold is one wire, never night vision: {ev:?}");
        for (b, k) in [(Btn::DRight, Key::Num2), (Btn::DDown, Key::Num3), (Btn::DLeft, Key::Num4), (Btn::North, Key::Num5), (Btn::East, Key::Escape)] {
            let ev = press(&mut m, 3.0, b, 0.04, STATE_DEFUSE, 0);
            assert_eq!(presses(&ev), vec![k.codes().0], "{b:?} {ev:?}");
        }
        // The pad is busy all along: no pad hint (NumPad3 is wire 3), and the sticks and other buttons send nothing.
        for b in [Btn::South, Btn::West, Btn::LShoulder, Btn::RShoulder, Btn::Start, Btn::LStick] {
            if b == Btn::South {
                continue;
            }
            let ev = press(&mut m, 5.0, b, 0.6, STATE_DEFUSE, 0);
            assert!(presses(&ev).is_empty(), "{b:?} {ev:?}");
        }
        let log = m.take_control_log();
        assert!(log.iter().any(|n| n.kind == "defusal_mode" && n.action == "on"), "{log:?}");
    }

    #[test]
    fn a_held_into_the_panel_stays_the_held_action() {
        let mut m = defuse_mapper();
        let space = key(Key::Space, true);
        let ev = frame(&mut m, 0.0, Btn::South.bit(), vec![(Btn::South, true, 0.0)], 0);
        assert!(ev.contains(&space), "{ev:?}");
        // The panel comes up while A is held: Action is not let go; a wire cut meanwhile keeps it held.
        let mut ev = frame(&mut m, 0.02, Btn::South.bit(), vec![], STATE_DEFUSE);
        ev.extend(press(&mut m, 0.1, Btn::DRight, 0.04, STATE_DEFUSE, Btn::South.bit()));
        assert!(!ev.contains(&key(Key::Space, false)), "Action let go: {ev:?}");
        assert_eq!(presses(&ev), vec![Key::Num2.codes().0], "{ev:?}");
        // A let go: Action up.
        let ev = frame(&mut m, 1.0, 0, vec![(Btn::South, false, 1.0)], STATE_DEFUSE);
        assert!(ev.contains(&key(Key::Space, false)), "{ev:?}");
    }

    #[test]
    fn the_panel_gone_the_game_layout_is_back() {
        let mut m = defuse_mapper();
        let _ = press(&mut m, 0.1, Btn::DDown, 0.04, STATE_DEFUSE, 0);
        let _ = frame(&mut m, 1.0, 0, vec![], 0);
        let log = m.take_control_log();
        assert!(log.iter().any(|n| n.kind == "defusal_mode" && n.action == "off"), "{log:?}");
        // D-up held is night vision again.
        let ev = press(&mut m, 2.0, Btn::DUp, 0.8, 0, 0);
        assert!(presses(&ev).contains(&Key::Num5.codes().0), "{ev:?}");
        assert!(!presses(&ev).contains(&Key::Num1.codes().0), "{ev:?}");
    }

    #[test]
    fn a_menu_wins_over_the_panel() {
        assert!(defuse_up(Some(STATE_DEFUSE)) && !defuse_up(Some(STATE_LIST)) && !defuse_up(None));
    }
}
