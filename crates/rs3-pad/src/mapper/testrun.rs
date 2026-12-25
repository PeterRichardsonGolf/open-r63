//! The launcher's TEST RUN on the pad:
//! every verdict has a chord, so a run needs no keyboard. Only while the launcher has a run on
//! ([`Mapper::set_test_run`]); otherwise nothing here acts.
//!
//! | Chord (View held, then Menu, both held) | Verdict |
//! |---|---|
//! | A | pass |
//! | B | fail, then the note box |
//! | X | note, then the note box |
//! | Y | skip |
//! | D-pad up | set the scene up again |
//! | D-pad left | back one test |
//!
//! View and Menu are taken from the game once both are down: Menu sends no Escape, View's tap
//! (status) and hold (operative selector) are forgotten. Hold View first: Menu pressed alone is
//! the game's Escape at once, as always. While the note box is open the D-pad's left and right
//! move the tag and A picks it; the pad then sends the game nothing at all.

use super::*;

/// A pad verdict for the TEST RUN's runner (the launcher's `runner::PadVerdict`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestPad {
    Pass,
    Fail,
    Note,
    Skip,
    Again,
    Back,
    TagLeft,
    TagRight,
    TagPick,
}

/// The chord's verdicts: the button pressed with View and Menu held.
const CHORD: [(Btn, TestPad); 6] = [
    (Btn::South, TestPad::Pass),
    (Btn::East, TestPad::Fail),
    (Btn::West, TestPad::Note),
    (Btn::North, TestPad::Skip),
    (Btn::DUp, TestPad::Again),
    (Btn::DLeft, TestPad::Back),
];

/// The note box's buttons.
const NOTE: [(Btn, TestPad); 3] = [(Btn::DLeft, TestPad::TagLeft), (Btn::DRight, TestPad::TagRight), (Btn::South, TestPad::TagPick)];

const MODIFIER: u32 = Btn::Back.bit() | Btn::Start.bit();

impl Mapper {
    /// Turns the TEST RUN chords on or off (the launcher, at a run's start and end).
    pub fn set_test_run(&mut self, on: bool) {
        self.test_run = on;
        if !on {
            self.test_note = false;
            self.test_verdicts.clear();
        }
    }

    /// The TEST RUN's note box opened or closed.
    pub fn set_test_note(&mut self, open: bool) {
        self.test_note = self.test_run && open;
    }

    /// The verdicts given since the last call, in order.
    pub fn take_test_verdicts(&mut self) -> Vec<TestPad> {
        std::mem::take(&mut self.test_verdicts)
    }

    /// The TEST RUN's look at a frame, before the game's: the chords' presses become verdicts and
    /// their buttons are dead to the game until released. `Some`: the note box is open and the
    /// frame is the run's alone (these events let go of whatever the game held).
    pub(super) fn test_frame(&mut self, s: &PadState) -> (Vec<Out>, bool) {
        let mut out = Vec::new();
        if !self.test_run {
            return (out, false);
        }
        let down = s.buttons;
        let mut pressed = down & !self.test_prev;
        for (b, d, _) in &s.edges {
            if *d {
                pressed |= b.bit();
            }
        }
        self.test_prev = down;
        if self.test_note {
            if !self.held.is_empty() {
                out = self.release_all();
            }
            for (b, v) in NOTE {
                if pressed & b.bit() != 0 {
                    self.test_verdicts.push(v);
                }
            }
            // Whatever is down now stays away from the game until it is let go.
            self.dead = self.down_bits(s);
            return (out, true);
        }
        if down & MODIFIER == MODIFIER {
            if self.dead & MODIFIER != MODIFIER {
                // The chord is made: Menu's press and View's tap or hold are not the game's.
                self.dead |= MODIFIER;
                if self.view.held_long() {
                    let op = self.cfg.layout.operative.target;
                    self.set(op, false, &mut out);
                }
                self.view = TapHold::new(self.view.secs);
                self.chords.take_view();
            }
            for (b, v) in CHORD {
                if pressed & b.bit() != 0 {
                    self.test_verdicts.push(v);
                    self.dead |= b.bit();
                }
            }
        }
        (out, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;

    /// Buttons down over a span, at 50 frames a second: each `(t, btn, down)` is an edge.
    fn play(m: &mut Mapper, edges: &[(f64, Btn, bool)], until: f64) -> Vec<Out> {
        let mut out = Vec::new();
        let mut buttons = 0u32;
        let mut t = 0.0;
        let mut i = 0;
        while t <= until + 1e-9 {
            let mut e = Vec::new();
            while i < edges.len() && edges[i].0 <= t + 1e-9 {
                let (at, b, down) = edges[i];
                if down {
                    buttons |= b.bit();
                } else {
                    buttons &= !b.bit();
                }
                e.push((b, down, at));
                i += 1;
            }
            let s = PadState { buttons, now: t, edges: e, menu_up: Some(false), ..PadState::default() };
            out.extend(m.update(&s, 0.02));
            t += 0.02;
        }
        out
    }

    fn keys(ev: &[Out]) -> Vec<(u8, bool)> {
        ev.iter().filter_map(|e| if let Out::Key { vk, down, .. } = e { Some((*vk, *down)) } else { None }).collect()
    }

    /// View down, Menu down, `b` tapped, Menu and View let go.
    fn chord(b: Btn) -> Vec<(f64, Btn, bool)> {
        vec![(0.10, Btn::Back, true), (0.20, Btn::Start, true), (0.30, b, true), (0.36, b, false), (0.50, Btn::Start, false), (0.60, Btn::Back, false)]
    }

    #[test]
    fn view_and_menu_held_give_the_verdicts_and_send_the_game_nothing() {
        for (b, v) in [
            (Btn::South, TestPad::Pass),
            (Btn::East, TestPad::Fail),
            (Btn::West, TestPad::Note),
            (Btn::North, TestPad::Skip),
            (Btn::DUp, TestPad::Again),
            (Btn::DLeft, TestPad::Back),
        ] {
            let mut m = Mapper::new(MapperCfg::default());
            m.set_test_run(true);
            let ev = play(&mut m, &chord(b), 2.0);
            assert_eq!(m.take_test_verdicts(), vec![v], "{b:?}");
            assert!(keys(&ev).is_empty(), "{b:?}: the game got {:?}", keys(&ev));
        }
    }

    #[test]
    fn view_held_past_its_hold_time_then_menu_lets_the_selector_go() {
        let mut m = Mapper::new(MapperCfg::default());
        m.set_test_run(true);
        let edges = [(0.10, Btn::Back, true), (0.70, Btn::Start, true), (0.80, Btn::South, true), (0.86, Btn::South, false), (1.0, Btn::Start, false), (1.1, Btn::Back, false)];
        let ev = play(&mut m, &edges, 2.0);
        assert_eq!(m.take_test_verdicts(), vec![TestPad::Pass]);
        let k = keys(&ev);
        let sel = Key::Num7.codes().0;
        // The selector opened at View's hold time and closed when Menu made the chord: no key stays down.
        assert_eq!(k, vec![(sel, true), (sel, false)], "{k:?}");
    }

    #[test]
    fn with_the_test_run_off_the_chord_is_the_games_as_before() {
        let edges = chord(Btn::South);
        let mut a = Mapper::new(MapperCfg::default());
        let mut b = Mapper::new(MapperCfg::default());
        b.set_test_run(true);
        b.set_test_run(false);
        let (ea, eb) = (play(&mut a, &edges, 2.0), play(&mut b, &edges, 2.0));
        assert_eq!(keys(&ea), keys(&eb));
        assert!(keys(&ea).contains(&(Key::Escape.codes().0, true)), "Menu is Escape: {:?}", keys(&ea));
        assert!(b.take_test_verdicts().is_empty());
    }

    #[test]
    fn the_note_box_takes_the_d_pad_and_a_and_the_game_gets_nothing() {
        let mut m = Mapper::new(MapperCfg::default());
        m.set_test_run(true);
        m.set_test_note(true);
        let edges = [
            (0.1, Btn::DRight, true),
            (0.15, Btn::DRight, false),
            (0.2, Btn::DRight, true),
            (0.25, Btn::DRight, false),
            (0.3, Btn::DLeft, true),
            (0.35, Btn::DLeft, false),
            (0.4, Btn::North, true),
            (0.45, Btn::North, false),
            (0.5, Btn::South, true),
            (0.55, Btn::South, false),
        ];
        let ev = play(&mut m, &edges, 1.5);
        assert_eq!(m.take_test_verdicts(), vec![TestPad::TagRight, TestPad::TagRight, TestPad::TagLeft, TestPad::TagPick]);
        assert!(keys(&ev).is_empty(), "the game got {:?}", keys(&ev));
        // The stick does not move the player while the box is open.
        let s = PadState { ly: 1.0, now: 2.0, menu_up: Some(false), ..PadState::default() };
        assert!(keys(&m.update(&s, 0.02)).is_empty());
    }
}
