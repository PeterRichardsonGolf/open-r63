//! Which of the connected pads drives the game: one at a time, the one that is used.

use crate::detect::Kind;
use crate::layout::Btn;
use crate::mapper::PadState;

/// A pad that can be opened.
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

    /// Whether a pad of this kind may be used. Steam's virtual pad may be a copy of any pad.
    pub fn allows(self, kind: Kind) -> bool {
        match self {
            _ if kind == Kind::SteamVirtual => true,
            Self::Auto => true,
            Self::Steam => kind.is_steam_controller(),
            Self::Gamepad => !kind.is_steam_controller(),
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
    /// to be let go ([`crate::Mapper::release_all`]), and the next pad gets a new mapper.
    Changed,
}

/// The pad to use, given the one in use `now` and all that can be opened.
pub fn choose(now: Option<u32>, seen: &[Seen], pin: PadPin) -> Option<u32> {
    // Steam's virtual pad doubles a real one, whichever pad the pin asks for.
    let real = seen.iter().any(|s| s.kind != Kind::SteamVirtual);
    let fits = |s: &&Seen| pin.allows(s.kind) && !(real && s.kind == Kind::SteamVirtual);
    let mut all: Vec<&Seen> = seen.iter().filter(fits).collect();
    // The one in use goes first, then the Steam Controllers.
    all.sort_by_key(|s| (now != Some(s.id), !s.kind.is_steam_controller(), s.id));
    all.iter().find(|s| s.used).or(all.first()).map(|s| s.id)
}

/// A pad's use, for [`Seen::used`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Use {
    /// The buttons that are down, with [`STICKS`].
    held: u32,
}

/// Bits above the buttons' for the left and the right stick.
const STICKS: [u32; 2] = [1 << 30, 1 << 31];

/// How far a stick or a trigger goes to count as use.
const USED: f32 = 0.5;

impl Use {
    /// Takes a pad's new state. The pad that drives the game is used as long as anything is held;
    /// another one only when something is newly pressed, so that a pad that lies on a button, or
    /// that repeats a moment later what the first one did, does not take over.
    pub fn step(&mut self, s: &PadState, drives: bool) -> bool {
        let mut held = s.buttons;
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
        let new = held & !self.held != 0 || s.edges.iter().any(|e| e.1);
        self.held = held;
        new || drives && held != 0
    }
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
        // What Steam copies here is most likely the pad that is not wanted.
        let copy = [
            seen(1, Kind::Wired, false),
            seen(2, Kind::SteamVirtual, true),
        ];
        assert_eq!(choose(None, &copy, PadPin::Gamepad), None);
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

    #[test]
    fn only_a_new_press_makes_another_pad_a_used_one() {
        let idle = PadState::default();
        let rest = PadState {
            rx: 0.3,
            lt: 0.2,
            ..idle.clone()
        };
        let tap = PadState {
            edges: vec![(Btn::South, true, 0.1), (Btn::South, false, 0.11)],
            ..idle.clone()
        };
        for used in [
            PadState {
                buttons: Btn::Back.bit(),
                ..idle.clone()
            },
            PadState {
                ly: -0.6,
                ..idle.clone()
            },
            PadState {
                rt: 0.6,
                ..idle.clone()
            },
        ] {
            let mut other = Use::default();
            assert!(!other.step(&rest, false));
            assert!(other.step(&used, false));
            assert!(!other.step(&used, false), "it lies on the button");
            assert!(!other.step(&rest, false));
            assert!(other.step(&used, false), "again");
            let mut first = Use::default();
            assert!(
                first.step(&used, true) && first.step(&used, true),
                "still held"
            );
            assert!(!first.step(&idle, true));
        }
        for drives in [false, true] {
            let mut u = Use::default();
            assert!(u.step(&tap, drives), "over before the next look");
            assert!(!u.step(&idle, drives));
        }
    }
}
