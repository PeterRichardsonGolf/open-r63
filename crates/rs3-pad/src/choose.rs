//! Which of the connected pads drives the game: one at a time, the one that is used.

use crate::detect::Kind;
use crate::layout::Btn;
use crate::mapper::{Move, PadState};

/// A pad that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub id: u32,
    pub kind: Kind,
    /// It was used since the last call (see [`Use`]).
    pub used: bool,
}

/// The `pad_device` setting: which pads may drive the game.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PadPin {
    #[default]
    Auto,
    /// Steam Controllers only.
    Steam,
    /// Every pad but a Steam Controller.
    Gamepad,
}

impl PadPin {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "steam" => Some(Self::Steam),
            "gamepad" => Some(Self::Gamepad),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Steam => "steam",
            Self::Gamepad => "gamepad",
        }
    }

    /// Whether a pad of this kind may be used. Steam's virtual pad may be a copy of any pad: for it,
    /// ask [`PadPin::allows_copy`].
    pub fn allows(self, kind: Kind) -> bool {
        match self {
            _ if kind == Kind::SteamVirtual => true,
            Self::Auto => true,
            Self::Steam => kind.is_steam_controller(),
            Self::Gamepad => !kind.is_steam_controller(),
        }
    }

    /// Whether Steam's copy of a pad may be used, by the kind that its ids name:
    /// [`Kind::SteamVirtual`] where they do not tell what is behind it. Such a one is an Xbox pad
    /// to all that can be seen, so it is no Steam Controller.
    pub fn allows_copy(self, of: Kind) -> bool {
        match self {
            Self::Auto => true,
            Self::Steam => of.is_steam_controller(),
            Self::Gamepad => !of.is_steam_controller(),
        }
    }
}

/// What the reader says each frame.
#[derive(Debug, Clone)]
pub enum Polled {
    /// No pad drives the game.
    None,
    State(PadState),
    /// Another pad than before drives the game, or none does any more. Everything that is held has
    /// to be let go ([`crate::Mapper::release_all`]). Then the next pad gets a new mapper, which
    /// takes this first state of it.
    Changed(Option<PadState>),
}

/// The pad to use, given the one in use `now` and all that can be opened.
pub fn choose(now: Option<u32>, seen: &[Seen], pin: PadPin) -> Option<u32> {
    // Steam's virtual pad doubles a real one. One that the pin excludes does not count.
    let is_real = |s: &Seen| s.kind != Kind::SteamVirtual;
    let real = seen.iter().any(|s| is_real(s) && pin.allows(s.kind));
    let fits = |s: &&Seen| pin.allows(s.kind) && (is_real(s) || !real);
    // One that was used goes first, then the one in use, then the Steam Controllers.
    let order = |s: &&Seen| {
        (
            !s.used,
            now != Some(s.id),
            !s.kind.is_steam_controller(),
            s.id,
        )
    };
    seen.iter().filter(fits).min_by_key(order).map(|s| s.id)
}

/// Bits above the buttons' ([`Btn::bit`]) for the sticks and the trackpads, left and right.
const STICKS: [u32; 2] = [1 << 28, 1 << 29];
pub(crate) const SLIDES: [u32; 2] = [1 << 30, 1 << 31];

/// How far a stick or a trigger goes to count as use.
const USED: f32 = 0.5;

/// How far a finger slides over a trackpad to count as use, in trackpad widths. A thumb that rests
/// on it moves less.
pub const SLIDE: f32 = 0.15;

/// A new press on a pad: of a button, or a stick, a trigger or a finger that went far enough.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    /// [`Btn::bit`], or a bit above those.
    pub bit: u32,
    /// The time of its event. Without one, the time at which it was seen.
    pub at: f64,
}

/// A pad's use, for [`Seen::used`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Use {
    /// What is down. `None` until the pad's first state.
    held: Option<u32>,
    /// Where the fingers came down on the trackpads.
    from: [Option<(f32, f32)>; 2],
}

impl Use {
    /// Takes a pad's new state and says what was newly pressed, pushed or slid on it, also if it is
    /// over already. What is only held, like a button that the pad lies on, is no use.
    pub fn step(&mut self, s: &PadState) -> Vec<Press> {
        let mut fresh: Vec<Press> = Vec::new();
        for &(b, _, at) in s.edges.iter().filter(|e| e.1) {
            fresh.push(Press { bit: b.bit(), at });
        }
        let mut held = s.buttons;
        // What is down in the first state may have been down for long.
        let first = self.held.is_none();
        let mut before = self.held.unwrap_or_default();
        for &(at, m) in &s.moves {
            let (bit, far) = match m {
                Move::Lt(v) => (Btn::LTrigger.bit(), v),
                Move::Rt(v) => (Btn::RTrigger.bit(), v),
                Move::LStick(x, y) => (STICKS[0], x.hypot(y)),
                Move::RStick(x, y) => (STICKS[1], x.hypot(y)),
            };
            if far <= USED {
                before &= !bit;
            } else if before & bit == 0 {
                before |= bit;
                if !first {
                    fresh.push(Press { bit, at });
                }
            }
        }
        for (bit, far) in [
            (STICKS[0], s.lx.hypot(s.ly)),
            (STICKS[1], s.rx.hypot(s.ry)),
            (Btn::LTrigger.bit(), s.lt),
            (Btn::RTrigger.bit(), s.rt),
        ] {
            if far > USED {
                held |= bit;
            }
        }
        for (i, pad) in [s.left_pad, s.right_pad].into_iter().enumerate() {
            if !pad.down {
                self.from[i] = None;
                continue;
            }
            let from = *self.from[i].get_or_insert((pad.x, pad.y));
            // Once a slide, it stays one until the finger is lifted.
            if before & SLIDES[i] != 0 || (pad.x - from.0).hypot(pad.y - from.1) > SLIDE {
                held |= SLIDES[i];
            }
        }
        if !first {
            let told = fresh.iter().fold(0, |m, p| m | p.bit);
            let mut rest = held & !before & !told;
            while rest != 0 {
                let bit = rest & rest.wrapping_neg();
                fresh.push(Press { bit, at: s.now });
                rest &= !bit;
            }
        }
        self.held = Some(held);
        fresh
    }
}

/// For so long after a press on the pad that drives the game, a pad that may be a copy of it does
/// not take over.
pub const ECHO_SECS: f64 = 0.25;

/// Tells a second pad that is used from one that repeats the first. Steam's copy of a pad might be
/// listed as an Xbox pad that does not say what it is. Whether Windows shows such a copy is not
/// measured. It would say everything a moment later, and by a press of its own it would take over
/// and send that press again.
///
/// All times are those of the events. A frame may read them late.
#[derive(Debug, Clone, Copy, Default)]
pub struct Echo {
    /// The last press on the pad in use.
    at: Option<f64>,
    /// Its sticks and triggers that are out, however little. A copy may pass the threshold later.
    out: u32,
}

impl Echo {
    /// The pad in use says `s`, with `fresh` from [`Use::step`].
    pub fn hear(&mut self, fresh: &[Press], s: &PadState) {
        for p in fresh {
            self.at = Some(self.at.map_or(p.at, |at| at.max(p.at)));
        }
        let touch = s.left_pad.down || s.right_pad.down;
        self.out = 0;
        for (bit, is) in [
            // Steam can make a stick out of a trackpad.
            (STICKS[0], touch || s.lx.hypot(s.ly) > USED / 2.0),
            (STICKS[1], touch || s.rx.hypot(s.ry) > USED / 2.0),
            (Btn::LTrigger.bit(), s.lt > USED / 2.0),
            (Btn::RTrigger.bit(), s.rt > USED / 2.0),
        ] {
            if is {
                self.out |= bit;
            }
        }
    }

    /// Whether a press on another pad makes that pad the last one used. One that `may_copy` the pad
    /// in use has to do it by a press that cannot be a repeated one. Steam may have put another
    /// button in its place, so all buttons count.
    pub fn own(&self, p: &Press, may_copy: bool) -> bool {
        let since = self.at.map_or(f64::INFINITY, |at| p.at - at);
        since > 0.0 && !(may_copy && (since < ECHO_SECS || p.bit & self.out != 0))
    }
}

/// Takes out of the first state of a pad that takes over what is not one of its `own` presses: the
/// button events and the pulls that [`Echo`] refused, which may be over already.
pub fn keep_own(s: &mut PadState, own: &[Press]) {
    let since = |b: Btn, at: f64| own.iter().any(|p| p.bit == b.bit() && p.at <= at);
    s.edges.retain(|e| since(e.0, e.2));
    s.moves.retain(|&(at, m)| match m {
        Move::Lt(_) => since(Btn::LTrigger, at),
        Move::Rt(_) => since(Btn::RTrigger, at),
        Move::LStick(..) | Move::RStick(..) => true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(id: u32, kind: Kind, used: bool) -> Seen {
        Seen { id, kind, used }
    }

    const AUTO: PadPin = PadPin::Auto;

    #[test]
    fn the_only_pad_is_taken() {
        assert_eq!(choose(None, &[], AUTO), None);
        for kind in [Kind::Gamepad, Kind::Puck] {
            assert_eq!(choose(None, &[seen(3, kind, false)], AUTO), Some(3));
            assert_eq!(choose(Some(3), &[seen(3, kind, false)], AUTO), Some(3));
        }
        // Before any is used, a Steam Controller goes first.
        let two = [seen(1, Kind::Gamepad, false), seen(2, Kind::Wired, false)];
        assert_eq!(choose(None, &two, AUTO), Some(2));
        let two = [seen(1, Kind::Gamepad, true), seen(2, Kind::Wired, false)];
        assert_eq!(choose(None, &two, AUTO), Some(1));
    }

    #[test]
    fn a_real_pad_beats_steams_copy() {
        for real in [Kind::Gamepad, Kind::Bluetooth] {
            // The copy says the same as the pad behind it.
            for used in [false, true] {
                let both = [seen(1, Kind::SteamVirtual, used), seen(2, real, used)];
                assert_eq!(choose(None, &both, AUTO), Some(2));
                assert_eq!(choose(Some(1), &both, AUTO), Some(2), "it came later");
            }
            let both = [seen(1, Kind::SteamVirtual, true), seen(2, real, false)];
            assert_eq!(choose(Some(2), &both, AUTO), Some(2));
        }
    }

    #[test]
    fn steams_copy_is_taken_when_it_is_alone() {
        let copy = [seen(1, Kind::SteamVirtual, false)];
        for pin in [AUTO, PadPin::Steam, PadPin::Gamepad] {
            assert_eq!(choose(None, &copy, pin), Some(1), "{pin:?}");
        }
    }

    #[test]
    fn the_pad_that_is_used_takes_over() {
        let two = [seen(1, Kind::Wired, false), seen(2, Kind::Gamepad, true)];
        assert_eq!(choose(Some(1), &two, AUTO), Some(2));
        let two = [seen(1, Kind::Wired, true), seen(2, Kind::Gamepad, false)];
        assert_eq!(choose(Some(2), &two, AUTO), Some(1));
    }

    #[test]
    fn an_idle_second_pad_changes_nothing() {
        for used in [false, true] {
            let two = [seen(1, Kind::Wired, false), seen(2, Kind::Gamepad, used)];
            assert_eq!(choose(Some(2), &two, AUTO), Some(2));
        }
    }

    #[test]
    fn both_used_in_one_frame_keeps_the_current() {
        let two = [seen(1, Kind::Wired, true), seen(2, Kind::Gamepad, true)];
        assert_eq!(choose(Some(1), &two, AUTO), Some(1));
        assert_eq!(choose(Some(2), &two, AUTO), Some(2));
    }

    #[test]
    fn a_pin_ignores_the_other_kind() {
        let two = [seen(1, Kind::Wired, true), seen(2, Kind::Gamepad, true)];
        assert_eq!(choose(None, &two, PadPin::Gamepad), Some(2));
        assert_eq!(choose(None, &two, PadPin::Steam), Some(1));
        assert_eq!(choose(Some(1), &two, PadPin::Gamepad), Some(2));
        assert_eq!(choose(None, &two[..1], PadPin::Gamepad), None);
        // An excluded pad does not count as a real one.
        let copy = [
            seen(1, Kind::Gamepad, true),
            seen(2, Kind::SteamVirtual, false),
        ];
        assert_eq!(choose(None, &copy, PadPin::Steam), Some(2));
        assert_eq!(choose(None, &copy, PadPin::Gamepad), Some(1));
        let (steam, xbox, unknown) = (Kind::Wired, Kind::Gamepad, Kind::SteamVirtual);
        assert!(PadPin::Steam.allows_copy(steam));
        assert!(!PadPin::Steam.allows_copy(xbox) && !PadPin::Steam.allows_copy(unknown));
        assert!(PadPin::Gamepad.allows_copy(xbox) && PadPin::Gamepad.allows_copy(unknown));
        assert!(!PadPin::Gamepad.allows_copy(steam));
        for pin in [AUTO, PadPin::Steam, PadPin::Gamepad] {
            assert_eq!(PadPin::parse(pin.name()), Some(pin));
        }
        assert_eq!(PadPin::parse("xbox"), None);
    }

    #[test]
    fn a_pad_that_is_gone_is_dropped() {
        assert_eq!(choose(Some(1), &[], AUTO), None);
        assert_eq!(
            choose(Some(1), &[seen(2, Kind::Gamepad, false)], AUTO),
            Some(2)
        );
    }

    fn step(u: &mut Use, s: &PadState) -> u32 {
        u.step(s).iter().fold(0, |m, p| m | p.bit)
    }

    #[test]
    fn only_a_new_press_is_use() {
        let idle = PadState::default();
        let rest = PadState {
            rx: 0.3,
            lt: 0.2,
            ..idle.clone()
        };
        for (used, bit) in [
            (
                PadState {
                    buttons: Btn::Back.bit(),
                    ..idle.clone()
                },
                Btn::Back.bit(),
            ),
            (
                PadState {
                    ly: -0.6,
                    ..idle.clone()
                },
                STICKS[0],
            ),
            (
                PadState {
                    rt: 0.6,
                    ..idle.clone()
                },
                Btn::RTrigger.bit(),
            ),
        ] {
            let mut u = Use::default();
            assert_eq!(step(&mut u, &rest), 0);
            assert_eq!(step(&mut u, &used), bit);
            assert_eq!(step(&mut u, &used), 0, "it lies on the button");
            assert_eq!(step(&mut u, &rest), 0);
            assert_eq!(step(&mut u, &used), bit, "again");
        }
        let lies = PadState {
            buttons: Btn::South.bit(),
            ..idle.clone()
        };
        assert_eq!(
            step(&mut Use::default(), &lies),
            0,
            "down since before we looked"
        );
        let tap = PadState {
            edges: vec![(Btn::South, true, 0.1), (Btn::South, false, 0.11)],
            ..idle.clone()
        };
        let mut u = Use::default();
        assert_eq!(
            step(&mut u, &tap),
            Btn::South.bit(),
            "over before the next look"
        );
        assert_eq!(step(&mut u, &idle), 0);
    }

    fn touch(x: f32, y: f32) -> PadState {
        PadState {
            right_pad: crate::trackpad::Touch { down: true, x, y },
            ..PadState::default()
        }
    }

    #[test]
    fn a_slide_is_use_and_a_resting_thumb_is_not() {
        let mut u = Use::default();
        for i in 0..200 {
            let wobble = 0.03 * (i as f32).sin();
            assert_eq!(step(&mut u, &touch(0.8 + wobble, 0.4 - wobble)), 0);
        }
        assert_eq!(step(&mut u, &PadState::default()), 0);
        // It counts from where the finger came down, and once.
        let slide = (0..20).map(|i| step(&mut u, &touch(0.2 + 0.02 * i as f32, 0.5)));
        let fresh: Vec<u32> = slide.filter(|f| *f != 0).collect();
        assert_eq!(fresh, [SLIDES[1]]);
        assert_eq!(step(&mut u, &touch(0.2, 0.5)), 0, "and back");
    }

    #[test]
    fn a_pull_that_is_over_before_the_next_look_is_use() {
        let mut u = Use::default();
        let moves = vec![(1.0, Move::Rt(0.9)), (1.02, Move::Rt(0.0))];
        let s = PadState {
            now: 1.1,
            moves,
            ..PadState::default()
        };
        assert!(u.step(&s).is_empty(), "where the axes are at first");
        let bit = Btn::RTrigger.bit();
        assert_eq!(u.step(&s), [Press { bit, at: 1.0 }]);
        let held = PadState {
            now: 2.0,
            rt: 0.9,
            moves: vec![(1.5, Move::Rt(0.9))],
            ..PadState::default()
        };
        assert_eq!(u.step(&held), [Press { bit, at: 1.5 }], "once");
        assert!(u.step(&held).is_empty());
    }

    #[test]
    fn a_pad_that_repeats_the_first_does_not_take_over() {
        let mut echo = Echo::default();
        let a = Btn::South.bit();
        let rt = Btn::RTrigger.bit();
        let press = |bit: u32, at: f64| Press { bit, at };
        assert!(echo.own(&press(a, 0.0), true));
        let state = |now: f64, rt: f32| PadState {
            now,
            rt,
            ..PadState::default()
        };
        // A shot that is over before the copy tells of it. The frame that reads it may be late.
        echo.hear(&[press(rt, 1.0)], &state(1.0, 0.9));
        echo.hear(&[], &state(1.4, 0.0));
        assert!(!echo.own(&press(rt, 1.08), true));
        assert!(
            !echo.own(&press(a, 1.08), true),
            "Steam may have another button for it"
        );
        assert!(echo.own(&press(rt, 1.3), true), "a press of its own");
        // A pad that is no copy takes over at once, but not by a press from before.
        assert!(echo.own(&press(a, 1.08), false));
        assert!(!echo.own(&press(a, 0.98), false));
        // A slow pull passes the copy's threshold late.
        echo.hear(&[press(rt, 2.0)], &state(2.0, 0.6));
        echo.hear(&[], &state(3.0, 0.4));
        assert!(!echo.own(&press(rt, 3.0), true) && echo.own(&press(rt, 3.0), false));
        assert!(
            echo.own(&press(a, 3.0), true),
            "a button beside a trigger that is held"
        );
        // A trackpad may be a stick there.
        echo.hear(&[], &touch(0.5, 0.5));
        assert!(!echo.own(&press(STICKS[1], 9.0), true) && !echo.own(&press(STICKS[0], 9.0), true));
    }
}
