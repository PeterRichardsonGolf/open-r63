//! A pad in the launcher's menus: what its buttons and its left stick mean there, and how a held
//! direction repeats. The time is passed in, so nothing here waits.

use crate::detect::{Kind, classify};
use crate::layout::Btn;
use crate::mapper::PadState;

/// One thing that a button or a key means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// A, Enter.
    Activate,
    /// B, Esc.
    Back,
    /// X, F2: the page's own action.
    Secondary,
    /// Y, F5: look again.
    Refresh,
    /// LB, RB.
    PrevTab,
    NextTab,
    Up,
    Down,
    Left,
    Right,
    /// The Menu button: the text is written.
    Done,
    /// The View button, F1: report a problem.
    Report,

    // The keyboard has these as well.
    /// Straight to this tab.
    Tab(usize),
    NextArea,
    PrevArea,
    AskQuit,
    /// Del: the key of this function goes.
    Delete,
}

/// How a pad's buttons are drawn, and whether it is the one that the game knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadKind {
    SteamController,
    PlayStation,
    /// A, B, X and Y.
    Other,
}

/// The pad in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadNow {
    pub kind: PadKind,
    /// The game can be played with it. The menus do not read the `pad_device` setting, which may
    /// exclude a pad: [`PadNow::new`] says yes to every one.
    pub game_supports: bool,
}

impl PadNow {
    /// By its USB ids, and whether its buttons have the PlayStation's shapes.
    pub fn new(vendor: u16, product: u16, shapes: bool) -> Self {
        // Steam's virtual pad may have a Steam Controller behind it, but it is an Xbox pad here.
        let steam = classify(vendor, product).is_some_and(|k| k != Kind::SteamVirtual);
        Self {
            kind: match (steam, shapes) {
                (true, _) => PadKind::SteamController,
                (_, true) => PadKind::PlayStation,
                _ => PadKind::Other,
            },
            game_supports: true,
        }
    }
}

/// A held direction repeats after this many seconds, then every [`REPEAT_NEXT`].
pub const REPEAT_FIRST: f64 = 0.4;
pub const REPEAT_NEXT: f64 = 0.1;

/// How far the stick goes to mean a direction, and how far back it comes to mean none.
const STICK_ON: f32 = 0.6;
const STICK_OFF: f32 = 0.4;

const DIRECTIONS: [(Btn, Act); 4] = [
    (Btn::DUp, Act::Up),
    (Btn::DDown, Act::Down),
    (Btn::DLeft, Act::Left),
    (Btn::DRight, Act::Right),
];

fn meaning(b: Btn) -> Option<Act> {
    Some(match b {
        Btn::South => Act::Activate,
        Btn::East => Act::Back,
        Btn::West => Act::Secondary,
        Btn::North => Act::Refresh,
        Btn::LShoulder => Act::PrevTab,
        Btn::RShoulder => Act::NextTab,
        Btn::Start => Act::Done,
        Btn::Back => Act::Report,
        _ => return DIRECTIONS.iter().find(|d| d.0 == b).map(|d| d.1),
    })
}

/// How far the stick is pushed in a direction.
fn along(pad: &PadState, direction: Act) -> f32 {
    match direction {
        Act::Up => -pad.ly,
        Act::Down => pad.ly,
        Act::Left => -pad.lx,
        _ => pad.lx,
    }
}

/// One pad's presses. What is held when it is first seen (after the game, or after the window
/// was in the background) means nothing until it is let go.
#[derive(Debug, Clone, Default)]
pub struct PadMenu {
    seen: bool,
    /// Bits of the buttons that are down.
    held: u32,
    stick: Option<Act>,
    /// The direction that repeats, and when it does next.
    repeats: Option<(Act, f64)>,
}

impl PadMenu {
    /// What the pad's new state means, at `now` seconds of any clock.
    pub fn update(&mut self, now: f64, pad: &PadState) -> Vec<Act> {
        let mut pressed = Vec::new();
        let mut change = |held: &mut u32, b: Btn, down: bool| {
            if down && *held & b.bit() == 0 {
                pressed.extend(meaning(b));
            }
            *held = if down {
                *held | b.bit()
            } else {
                *held & !b.bit()
            };
        };
        // A tap between two looks at the pad is only in the events.
        let mut told = 0;
        for &(b, down, _) in &pad.edges {
            told |= b.bit();
            change(&mut self.held, b, down);
        }
        for b in Btn::ALL.into_iter().filter(|b| told & b.bit() == 0) {
            change(&mut self.held, b, pad.buttons & b.bit() != 0);
        }

        let before = self.stick;
        self.stick = before.filter(|d| along(pad, *d) > STICK_OFF).or_else(|| {
            let far = |d: &Act| along(pad, *d);
            let all = DIRECTIONS.map(|d| d.1);
            all.into_iter()
                .max_by(|a, b| far(a).total_cmp(&far(b)))
                .filter(|d| far(d) > STICK_ON)
        });
        if self.stick != before {
            pressed.extend(self.stick);
        }

        if !std::mem::replace(&mut self.seen, true) {
            return Vec::new();
        }
        if let Some(d) = pressed.iter().rev().find(|a| self.holds(**a)) {
            self.repeats = Some((*d, now + REPEAT_FIRST));
        } else if let Some((d, at)) = self.repeats {
            if !self.holds(d) {
                self.repeats = None;
            } else if now >= at {
                pressed.push(d);
                // After a pause of the program it does not catch up.
                let from = if now - at < REPEAT_NEXT { at } else { now };
                self.repeats = Some((d, from + REPEAT_NEXT));
            }
        }
        pressed
    }

    /// Whether this is a direction and it is held.
    fn holds(&self, act: Act) -> bool {
        self.stick == Some(act)
            || DIRECTIONS
                .iter()
                .any(|(b, d)| *d == act && self.held & b.bit() != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(buttons: &[Btn]) -> PadState {
        PadState {
            buttons: buttons.iter().map(|b| b.bit()).sum(),
            ..PadState::default()
        }
    }

    fn stick(lx: f32, ly: f32) -> PadState {
        PadState {
            lx,
            ly,
            ..PadState::default()
        }
    }

    /// A pad that was seen with nothing held.
    fn fresh() -> PadMenu {
        let mut m = PadMenu::default();
        assert_eq!(m.update(0.0, &PadState::default()), []);
        m
    }

    #[test]
    fn every_button_has_its_meaning_once_per_press() {
        for (b, act) in [
            (Btn::South, Act::Activate),
            (Btn::East, Act::Back),
            (Btn::West, Act::Secondary),
            (Btn::North, Act::Refresh),
            (Btn::LShoulder, Act::PrevTab),
            (Btn::RShoulder, Act::NextTab),
            (Btn::Start, Act::Done),
            (Btn::Back, Act::Report),
            (Btn::DUp, Act::Up),
            (Btn::DDown, Act::Down),
            (Btn::DLeft, Act::Left),
            (Btn::DRight, Act::Right),
        ] {
            let mut m = fresh();
            assert_eq!(m.update(0.01, &down(&[b])), [act]);
            assert_eq!(m.update(0.02, &down(&[b])), []);
            assert_eq!(m.update(0.03, &down(&[])), []);
            assert_eq!(m.update(0.04, &down(&[b])), [act], "again");
        }
        let mut m = fresh();
        assert_eq!(m.update(0.01, &down(&[Btn::RStick, Btn::LStick])), []);
    }

    #[test]
    fn a_held_direction_repeats_and_a_button_does_not() {
        for pad in [down(&[Btn::DDown]), stick(0.1, 0.9)] {
            let mut m = fresh();
            let mut times = Vec::new();
            for ms in 10..=1000_i32 {
                for act in m.update(f64::from(ms) / 1000.0, &pad) {
                    assert_eq!(act, Act::Down);
                    times.push(ms);
                }
            }
            let wanted = [10, 410, 510, 610, 710, 810, 910];
            assert_eq!(times.len(), wanted.len(), "{times:?}");
            for (t, w) in times.iter().zip(wanted) {
                assert!((t - w).abs() <= 1, "{times:?}");
            }
            assert_eq!(m.update(1.0, &down(&[])), []);
            assert_eq!(m.update(9.0, &down(&[])), [], "let go");
        }
        let mut m = fresh();
        let a = down(&[Btn::South]);
        let count: usize = (1..500)
            .map(|i| m.update(f64::from(i) / 100.0, &a).len())
            .sum();
        assert_eq!(count, 1);
    }

    #[test]
    fn a_pause_of_the_program_is_not_caught_up() {
        let mut m = fresh();
        let pad = down(&[Btn::DUp]);
        assert_eq!(m.update(0.0, &pad), [Act::Up]);
        assert_eq!(m.update(5.0, &pad), [Act::Up]);
        assert_eq!(m.update(5.01, &pad), []);
        assert_eq!(m.update(5.1, &pad), [Act::Up]);
    }

    #[test]
    fn the_stick_means_one_direction_at_a_time() {
        let mut m = fresh();
        assert_eq!(m.update(0.0, &stick(0.5, 0.0)), [], "not far enough");
        assert_eq!(m.update(0.1, &stick(0.7, 0.1)), [Act::Right]);
        assert_eq!(m.update(0.2, &stick(0.45, 0.1)), [], "it wavers");
        assert_eq!(m.update(0.3, &stick(0.7, 0.7)), []);
        assert_eq!(m.update(0.35, &stick(0.2, 0.9)), [Act::Down]);
        assert_eq!(m.update(0.5, &stick(0.0, 0.0)), []);
        assert_eq!(m.update(0.6, &stick(0.0, -1.0)), [Act::Up]);
    }

    #[test]
    fn a_tap_between_two_looks_counts_once() {
        let tap = PadState {
            edges: vec![(Btn::South, true, 0.01), (Btn::South, false, 0.02)],
            ..PadState::default()
        };
        let mut m = fresh();
        assert_eq!(m.update(0.1, &tap), [Act::Activate]);
        assert_eq!(m.update(0.2, &PadState::default()), []);
        // The event comes with this look and the button's state only with the next.
        let early = PadState {
            edges: vec![(Btn::South, true, 0.3)],
            ..PadState::default()
        };
        assert_eq!(m.update(0.3, &early), [Act::Activate]);
        assert_eq!(m.update(0.4, &down(&[Btn::South])), []);
    }

    #[test]
    fn what_is_held_at_first_sight_means_nothing() {
        let mut m = PadMenu::default();
        let pad = down(&[Btn::South, Btn::DDown]);
        for i in 0..200 {
            assert_eq!(m.update(f64::from(i) / 50.0, &pad), []);
        }
        assert_eq!(m.update(5.0, &down(&[])), []);
        assert_eq!(m.update(5.1, &down(&[Btn::South])), [Act::Activate]);
    }

    #[test]
    fn a_pads_kind_is_told_by_its_ids_and_shapes() {
        let kind = |v, p, shapes| PadNow::new(v, p, shapes).kind;
        for product in [0x1302, 0x1303, 0x1304, 0x1305] {
            assert_eq!(kind(0x28DE, product, false), PadKind::SteamController);
        }
        assert_eq!(kind(0x28DE, 0x11FF, false), PadKind::Other);
        assert_eq!(kind(0x054C, 0x0CE6, true), PadKind::PlayStation);
        assert_eq!(kind(0x045E, 0x0B12, false), PadKind::Other);
    }
}
