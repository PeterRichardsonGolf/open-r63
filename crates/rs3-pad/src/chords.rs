//! The chords of a pad that has no grips: B, Y and the View button with a stick, a trigger or the
//! D-pad stand in for them. They rewrite the pad's state before the mapper reads it, so the grips'
//! bindings, and everything that hangs on them, stay in one place.
//!
//! | Held | With | Is the grip |
//! |---|---|---|
//! | B | the right stick moved | upper left (fluid posture) |
//! | Y | LT pulled at the press | upper right (the sight's second function) |
//! | View | D-pad left, right | lower left, lower right (the teammates) |
//!
//! B and View wait until it is known what they are. A press that turns out to be a plain one is
//! passed on with its own time, so its taps and holds are timed as without this layer.

use crate::layout::Btn;
use crate::mapper::{PRONE_HOLD_SECS, PadState};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChordCfg {
    pub on: bool,
    /// How long B and View wait for their partner.
    pub hold_secs: f64,
    /// How far the right stick goes for B's chord.
    pub stick_move: f32,
    /// How far LT is pulled for Y's.
    pub trigger_on: f32,
}

impl Default for ChordCfg {
    fn default() -> Self {
        Self {
            on: false,
            hold_secs: PRONE_HOLD_SECS,
            stick_move: 0.30,
            trigger_on: 0.50,
        }
    }
}

/// What a press is. It stays that until the button is let go.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Press {
    /// Not pressed.
    #[default]
    Up,
    /// Held back since then. The right stick was there at the press.
    Waits(f64, (f32, f32)),
    /// Passed on as it is.
    Plain,
    /// A chord, with the button that stands for it down.
    Is(Btn),
    /// A chord's other half, or nothing any more: nothing is passed on.
    Spent,
}

/// The buttons that this layer reads and passes on itself.
const MINE: [Btn; 5] = [Btn::East, Btn::North, Btn::Back, Btn::DLeft, Btn::DRight];
const VIEW: usize = 2;

#[derive(Debug, Clone, Default)]
pub struct Chords {
    cfg: ChordCfg,
    /// One for each of [`MINE`].
    press: [Press; 5],
    /// Buttons that were passed on as down.
    given: u32,
    /// This frame's events.
    edges: Vec<(Btn, bool, f64)>,
}

impl Chords {
    pub fn new(cfg: ChordCfg) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    /// View belongs to something else until it is let go.
    pub fn take_view(&mut self) {
        if matches!(self.press[VIEW], Press::Waits(..)) {
            self.press[VIEW] = Press::Spent;
        }
    }

    /// The pad's state with the chords replaced by the grips they stand for. An open rose gets
    /// every new press as it is, and a press that was still waiting is nothing any more.
    pub fn apply(&mut self, s: &PadState, rose_open: bool) -> PadState {
        let stick = (s.rx, s.ry);
        // A button that has no event of its own changed with the snapshot.
        let told = s.edges.iter().fold(0, |m, e| m | e.0.bit());
        let mut edges = s.edges.clone();
        for (i, b) in MINE.into_iter().enumerate() {
            let down = s.buttons & b.bit() != 0;
            if told & b.bit() == 0 && down != (self.press[i] != Press::Up) {
                edges.push((b, down, s.now));
            }
        }
        for (b, down, t) in edges {
            let Some(i) = MINE.iter().position(|m| *m == b) else {
                self.edges.push((b, down, t));
                continue;
            };
            if down != (self.press[i] == Press::Up) {
                continue;
            }
            if down {
                self.press[i] = self.pressed(b, t, s.lt, stick, rose_open);
                match self.press[i] {
                    Press::Plain => self.give(b, true, t),
                    Press::Is(grip) => self.give(grip, true, t),
                    _ => {}
                }
                continue;
            }
            match std::mem::take(&mut self.press[i]) {
                Press::Waits(at, _) if !rose_open => {
                    self.give(b, true, at);
                    self.give(b, false, t);
                }
                Press::Plain => self.give(b, false, t),
                Press::Is(grip) => self.give(grip, false, t),
                Press::Up | Press::Waits(..) | Press::Spent => {}
            }
        }
        for (i, b) in MINE.into_iter().enumerate() {
            let Press::Waits(at, from) = self.press[i] else {
                continue;
            };
            if rose_open {
                self.press[i] = Press::Spent;
            } else if b == Btn::East && self.moved(from, stick) {
                self.press[i] = Press::Is(Btn::LGrip1);
                self.give(Btn::LGrip1, true, s.now);
            } else if s.now - at >= self.cfg.hold_secs {
                self.press[i] = Press::Plain;
                self.give(b, true, at);
            }
        }
        let mine = MINE.iter().fold(0, |m, b| m | b.bit());
        PadState {
            buttons: s.buttons & !mine | self.given,
            edges: std::mem::take(&mut self.edges),
            ..s.clone()
        }
    }

    /// What a new press at `t` is.
    fn pressed(&mut self, b: Btn, t: f64, lt: f32, stick: (f32, f32), rose_open: bool) -> Press {
        if rose_open {
            return Press::Plain;
        }
        let member = match b {
            Btn::East | Btn::Back => return Press::Waits(t, stick),
            Btn::North if lt >= self.cfg.trigger_on => return Press::Is(Btn::RGrip1),
            Btn::DLeft => Btn::LGrip2,
            Btn::DRight => Btn::RGrip2,
            _ => return Press::Plain,
        };
        match self.press[VIEW] {
            Press::Waits(at, _) if t - at >= self.cfg.hold_secs => {
                self.press[VIEW] = Press::Plain;
                self.give(Btn::Back, true, at);
                Press::Plain
            }
            Press::Waits(..) | Press::Spent => {
                self.press[VIEW] = Press::Spent;
                Press::Is(member)
            }
            _ => Press::Plain,
        }
    }

    /// Whether the right stick was moved for B's chord. A stick that was out at the press, in the
    /// middle of a turn, has to move on from there: B tapped in a turn is a crouch.
    fn moved(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        let far = self.cfg.stick_move;
        to.0.hypot(to.1) > far && (to.0 - from.0).hypot(to.1 - from.1) > far
    }

    fn give(&mut self, b: Btn, down: bool, t: f64) {
        if down {
            self.given |= b.bit();
        } else {
            self.given &= !b.bit();
        }
        self.edges.push((b, down, t));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::Out;
    use crate::keys::Key;
    use crate::layout::{Binding, Layout, OUTER_ACTIONS, Target};
    use crate::mapper::{Mapper, MapperCfg, STATE_DOOR_AHEAD, STATE_MAP_UP};
    use crate::trackpad::Touch;

    const FLUID: Target = Target::Key(Key::Ctrl);
    const SIGHTS: Target = Target::Key(Key::Alt);
    const PREVIOUS: Target = Target::Key(Key::Home);
    const NEXT: Target = Target::Key(Key::End);
    const LOWER: Target = Target::Key(Key::X);
    const PRIMARY: Target = Target::Key(Key::Num1);
    const SECONDARY: Target = Target::Key(Key::Num2);
    const STATUS: Target = Target::Key(Key::Num8);
    const SELECTOR: Target = Target::Key(Key::Num7);
    const SNIPERS: Target = Target::Key(Key::T);
    const PREVIOUS_TEAM: Target = Target::Key(Key::PageDown);
    const GO: Target = Target::Key(Key::Equals);
    const GEAR: Target = Target::Key(Key::Insert);

    type Edge = (f64, Btn, bool);

    /// The mapper of a pad without grips, or of a Steam Controller.
    fn mapper(grips: bool, profile: &str) -> Mapper {
        let mut cfg = MapperCfg {
            layout: Layout::default_rs3().with_mods(profile),
            ..MapperCfg::default()
        };
        cfg.chords.on = !grips;
        Mapper::new(cfg)
    }

    fn plain() -> Mapper {
        mapper(false, "")
    }

    fn mods() -> Mapper {
        let keys = "[Engine.Input]\nEquals=SmartGoRose\nInsert=SmartGearRose\n";
        mapper(false, keys)
    }

    fn target(out: &Out) -> Option<(Target, bool)> {
        match *out {
            Out::Key { vk, down, .. } => {
                let key = Key::ALL.iter().find(|k| k.codes().0 == vk);
                Some((Target::Key(*key.expect("a known key")), down))
            }
            Out::MouseButton { button, down } => Some((Target::Mouse(button), down)),
            Out::Wheel { delta } => Some((Target::Wheel(delta > 0), true)),
            _ => None,
        }
    }

    /// Plays button events in frames of `dt`; `rest` gives the sticks, the triggers and what the
    /// game says. Returns each key or button that changes, with its frame's time.
    fn play(
        m: &mut Mapper,
        dt: f64,
        end: f64,
        events: &[Edge],
        rest: &dyn Fn(f64) -> PadState,
    ) -> Vec<(f64, Target, bool)> {
        let mut out = Vec::new();
        let mut buttons = 0;
        for frame in 1..=(end / dt).round() as u32 {
            let now = f64::from(frame) * dt;
            let mut edges = Vec::new();
            for &(at, b, down) in events {
                if at > now - dt + 1e-9 && at <= now + 1e-9 {
                    edges.push((b, down, at));
                    buttons = if down {
                        buttons | b.bit()
                    } else {
                        buttons & !b.bit()
                    };
                }
            }
            let s = PadState {
                buttons,
                now,
                edges,
                ..rest(now)
            };
            let outs = m.update(&s, dt as f32);
            out.extend(
                outs.iter()
                    .filter_map(target)
                    .map(|(t, down)| (now, t, down)),
            );
        }
        out
    }

    const DT: f64 = 1.0 / 50.0;

    fn idle(_: f64) -> PadState {
        PadState::default()
    }

    fn aiming(_: f64) -> PadState {
        PadState {
            lt: 1.0,
            ..PadState::default()
        }
    }

    fn turning(from: f64) -> impl Fn(f64) -> PadState {
        move |t| PadState {
            rx: if t >= from { 0.6 } else { 0.0 },
            ..PadState::default()
        }
    }

    fn press(b: Btn, from: f64, to: f64) -> [Edge; 2] {
        [(from, b, true), (to, b, false)]
    }

    /// What went down, in order.
    fn downs(ev: &[(f64, Target, bool)]) -> Vec<Target> {
        ev.iter().filter(|e| e.2).map(|e| e.1).collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1.5 * DT
    }

    #[test]
    fn b_held_and_the_stick_moved_is_fluid_posture() {
        let ev = play(
            &mut plain(),
            DT,
            2.0,
            &press(Btn::East, 0.1, 1.0),
            &turning(0.2),
        );
        assert_eq!(ev.len(), 2, "no crouch and no prone: {ev:?}");
        assert!(ev[0].1 == FLUID && ev[0].2 && near(ev[0].0, 0.2), "{ev:?}");
        assert!(ev[1].1 == FLUID && !ev[1].2 && near(ev[1].0, 1.0), "{ev:?}");
        // The stick may rest again before B is let go.
        let nudge = |t: f64| turning(0.2)(if t < 0.3 { t } else { 0.0 });
        let ev = play(&mut plain(), DT, 2.0, &press(Btn::East, 0.1, 1.0), &nudge);
        assert!(ev.len() == 2 && near(ev[1].0, 1.0), "{ev:?}");
    }

    #[test]
    fn b_held_still_is_prone() {
        let b = press(Btn::East, 0.1, 1.0);
        let want = play(&mut mapper(true, ""), DT, 3.0, &b, &idle);
        assert_eq!(downs(&want), [LOWER, LOWER]);
        assert_eq!(play(&mut plain(), DT, 3.0, &b, &idle), want);
        // Once it is prone, the stick is the look again.
        assert_eq!(play(&mut plain(), DT, 3.0, &b, &turning(0.6)), want);
    }

    #[test]
    fn a_b_tap_inside_one_long_frame_is_one_crouch() {
        for rest in [&idle as &dyn Fn(f64) -> PadState, &turning(0.2)] {
            let ev = play(&mut plain(), 0.5, 3.0, &press(Btn::East, 0.1, 0.2), rest);
            assert_eq!(downs(&ev), [LOWER], "{ev:?}");
        }
        let ev = play(&mut plain(), DT, 2.0, &press(Btn::East, 0.1, 0.2), &idle);
        assert_eq!(downs(&ev), [LOWER], "{ev:?}");
    }

    #[test]
    fn b_tapped_in_a_turn_is_a_crouch() {
        // The stick was out before the press: it does not start the chord, and neither does
        // letting it go.
        let stops = |t: f64| turning(0.0)(if t < 0.15 { t } else { -1.0 });
        for rest in [&turning(0.0) as &dyn Fn(f64) -> PadState, &stops] {
            let ev = play(&mut plain(), DT, 2.0, &press(Btn::East, 0.1, 0.2), rest);
            assert_eq!(downs(&ev), [LOWER], "{ev:?}");
        }
        let turns_back = |t: f64| PadState {
            rx: if t < 0.2 { 0.6 } else { -0.6 },
            ..PadState::default()
        };
        let ev = play(
            &mut plain(),
            DT,
            2.0,
            &press(Btn::East, 0.1, 1.0),
            &turns_back,
        );
        assert_eq!(downs(&ev), [FLUID], "{ev:?}");
    }

    #[test]
    fn y_while_aiming_is_the_sights_second_function() {
        for mut m in [plain(), mods()] {
            let ev = play(&mut m, DT, 2.0, &press(Btn::North, 0.5, 1.3), &aiming);
            let ev: Vec<_> = ev.into_iter().filter(|e| e.0 > 0.4).collect();
            assert_eq!(ev.len(), 2, "no swap, no wheel, no gear rose: {ev:?}");
            assert!(ev[0].1 == SIGHTS && ev[0].2 && near(ev[0].0, 0.5), "{ev:?}");
            assert!(
                ev[1].1 == SIGHTS && !ev[1].2 && near(ev[1].0, 1.3),
                "{ev:?}"
            );
        }
    }

    #[test]
    fn y_from_the_hip_still_swaps() {
        let y = press(Btn::North, 0.1, 0.3);
        let ev = play(&mut plain(), DT, 2.0, &y, &idle);
        assert_eq!(downs(&ev), [SECONDARY]);
        // LT comes after Y: Y is what it was.
        let late = |t: f64| if t < 0.2 { idle(t) } else { aiming(t) };
        let ev = play(&mut plain(), DT, 2.0, &y, &late);
        assert!(
            downs(&ev).contains(&SECONDARY) && !downs(&ev).contains(&SIGHTS),
            "{ev:?}"
        );
        let ev = play(&mut mods(), DT, 2.0, &press(Btn::North, 0.1, 1.0), &idle);
        assert_eq!(downs(&ev), [GEAR]);
    }

    #[test]
    fn lt_let_go_first_does_not_swap() {
        let lets_go = |t: f64| if t < 0.7 { aiming(t) } else { idle(t) };
        for mut m in [plain(), mods()] {
            let ev = play(&mut m, DT, 2.0, &press(Btn::North, 0.5, 1.3), &lets_go);
            let sights: Vec<_> = ev.iter().filter(|e| e.1 == SIGHTS).collect();
            assert!(sights.len() == 2 && near(sights[1].0, 1.3), "{ev:?}");
            for no in [PRIMARY, SECONDARY, GEAR, Target::Key(Key::Num6)] {
                assert!(!downs(&ev).contains(&no), "{ev:?}");
            }
        }
    }

    #[test]
    fn view_and_dpad_sideways_is_the_teammate() {
        for (dpad, member) in [(Btn::DLeft, PREVIOUS), (Btn::DRight, NEXT)] {
            // A short and a long press of the D-pad, View let go before it and after it.
            for (d, v) in [((0.2, 0.25), 0.4), ((0.2, 1.5), 1.6), ((0.2, 1.5), 0.3)] {
                let mut events = press(Btn::Back, 0.1, v).to_vec();
                events.extend(press(dpad, d.0, d.1));
                let ev = play(&mut plain(), DT, 2.5, &events, &idle);
                assert_eq!(downs(&ev), [member], "{ev:?}");
                assert!(near(ev[0].0, 0.2), "at once: {ev:?}");
            }
            // View stays down: once more, and the other way.
            let mut events = press(Btn::Back, 0.1, 2.0).to_vec();
            events.extend(press(dpad, 0.2, 0.3));
            events.extend(press(dpad, 1.0, 1.1));
            events.extend(press(Btn::DRight, 1.5, 1.6));
            let ev = play(&mut plain(), DT, 2.5, &events, &idle);
            assert_eq!(downs(&ev), [member, member, NEXT], "{ev:?}");
        }
    }

    #[test]
    fn view_alone_is_as_before() {
        for (to, want) in [(0.2, STATUS), (1.0, SELECTOR)] {
            let view = press(Btn::Back, 0.1, to);
            let before = play(&mut mapper(true, ""), DT, 2.0, &view, &idle);
            assert_eq!(downs(&before), [want]);
            assert_eq!(play(&mut plain(), DT, 2.0, &view, &idle), before);
        }
        // The test run's chord takes a waiting View away.
        for menu in [0.15, 0.6] {
            let mut m = plain();
            m.set_test_run(true);
            let mut events = press(Btn::Back, 0.1, 1.0).to_vec();
            events.extend(press(Btn::Start, menu, 1.1));
            let ev = play(&mut m, DT, 2.0, &events, &idle);
            let selector = usize::from(menu > 0.5);
            assert_eq!(ev.len(), 2 * selector, "nothing is left of it: {ev:?}");
            assert!(ev.iter().all(|e| e.1 == SELECTOR));
        }
    }

    #[test]
    fn after_the_selector_opened_the_dpad_is_its_own() {
        for (to, own) in [(0.7, SNIPERS), (1.4, PREVIOUS_TEAM)] {
            let mut events = press(Btn::Back, 0.1, 1.6).to_vec();
            events.extend(press(Btn::DLeft, 0.6, to));
            let ev = play(&mut plain(), DT, 2.5, &events, &idle);
            assert_eq!(downs(&ev), [SELECTOR, own], "{ev:?}");
        }
        // The same when both fall into one long frame.
        let mut events = press(Btn::Back, 0.1, 1.9).to_vec();
        events.extend(press(Btn::DLeft, 0.6, 0.7));
        let ev = play(&mut plain(), 0.8, 4.0, &events, &idle);
        assert!(!downs(&ev).contains(&PREVIOUS), "{ev:?}");
    }

    #[test]
    fn an_open_rose_gets_every_button_unchanged() {
        let run = |grips: bool, events: &[Edge], rest: &dyn Fn(f64) -> PadState| {
            let keys = "[Engine.Input]\nEquals=SmartGoRose\nF9=SmartRoseCancel\n";
            let mut m = mapper(grips, keys);
            let mut all = press(Btn::RShoulder, 0.1, 1.5).to_vec();
            all.extend_from_slice(events);
            let ev = play(&mut m, DT, 3.0, &all, rest);
            assert_eq!(downs(&ev)[0], GO);
            ev
        };
        let pull = |t: f64| PadState {
            lt: if t > 0.7 { 1.0 } else { 0.0 },
            ..turning(0.7)(t)
        };
        for b in [
            Btn::East,
            Btn::North,
            Btn::Back,
            Btn::DLeft,
            Btn::DRight,
            Btn::DUp,
        ] {
            for to in [0.9, 1.4, 1.8] {
                for rest in [&idle as &dyn Fn(f64) -> PadState, &pull] {
                    let events = press(b, 0.8, to);
                    assert_eq!(
                        run(false, &events, rest),
                        run(true, &events, rest),
                        "{b:?} {to}"
                    );
                }
            }
        }
        let mut both = press(Btn::Back, 0.8, 1.4).to_vec();
        both.extend(press(Btn::DLeft, 0.9, 1.0));
        assert_eq!(run(false, &both, &idle), run(true, &both, &idle));
        // A press that was waiting when the rose opened is nothing any more.
        let ev = run(false, &press(Btn::East, 0.3, 0.6), &idle);
        assert_eq!(downs(&ev), [GO], "{ev:?}");
    }

    #[test]
    fn a_reset_forgets_a_waiting_press() {
        let mut m = plain();
        play(&mut m, DT, 0.2, &[(0.1, Btn::East, true)], &idle);
        m.release_all();
        assert!(play(&mut m, DT, 1.0, &[], &idle).is_empty());
    }

    /// Everything a person can do with the pad, one at a time.
    fn gestures(grips: bool) -> Vec<(Vec<Edge>, PadState)> {
        use Btn::*;
        let mut all = Vec::new();
        let twice = |b: Btn, secs: f64| {
            let mut e = press(b, 0.1, 0.1 + secs).to_vec();
            e.extend(press(b, 1.5, 1.5 + secs));
            e
        };
        let mut buttons = vec![
            South, East, West, North, Back, Start, LShoulder, RShoulder, LStick, RStick, DUp,
            DDown, DLeft, DRight,
        ];
        if grips {
            buttons.extend([LGrip1, RGrip1, LGrip2, RGrip2, LPadClick, RPadClick]);
        }
        let masks = [0, STATE_DOOR_AHEAD, STATE_MAP_UP].map(|mask| PadState {
            rose_mask: Some(mask),
            ..PadState::default()
        });
        for rest in masks {
            for lt in [0.0, 1.0] {
                for &b in &buttons {
                    for secs in [0.1, 1.0] {
                        all.push((twice(b, secs), PadState { lt, ..rest.clone() }));
                    }
                }
            }
        }
        let round: Vec<(f32, f32)> = (0..8)
            .map(|i| (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos())
            .collect();
        for &(x, y) in &round {
            // The wheel's inner and outer ring.
            for far in [0.7, 1.0] {
                let (x, y) = (x * far, y * far);
                all.push((
                    vec![],
                    PadState {
                        lx: x,
                        ly: -y,
                        ..PadState::default()
                    },
                ));
                for b in [East, West, North, LShoulder, RShoulder] {
                    all.push((
                        twice(b, 1.0),
                        PadState {
                            rx: x,
                            ry: -y,
                            ..PadState::default()
                        },
                    ));
                }
                if grips {
                    let left_pad = Touch {
                        down: true,
                        x: 0.5 + x / 2.0,
                        y: 0.5 - y / 2.0,
                    };
                    all.push((
                        twice(LPadClick, 0.2),
                        PadState {
                            left_pad,
                            ..PadState::default()
                        },
                    ));
                }
            }
        }
        all.push((
            vec![],
            PadState {
                rt: 1.0,
                ..PadState::default()
            },
        ));
        for d in [DLeft, DRight] {
            let mut e = press(Back, 0.1, 0.6).to_vec();
            e.extend(press(d, 0.2, 0.3));
            all.push((e, PadState::default()));
        }
        all
    }

    /// The names of the actions that the pad reaches.
    fn reached(grips: bool, profile: &str, observing: bool) -> BTreeSet<&'static str> {
        let mut layout = Layout::default_rs3().with_mods(profile);
        layout.use_advanced_member_swap();
        let mut names: Vec<Binding> = layout.all().copied().collect();
        names.extend(layout.regions_outer.iter().flatten());
        let own = [
            layout.rose,
            layout.team_rose,
            layout.gun_rose,
            layout.gear_rose,
        ];
        let more = [
            layout.smart_command,
            layout.smart_aim,
            layout.smart_roe,
            layout.cant,
        ];
        names.extend(own.iter().chain(&more).flatten());
        let mut hit = BTreeSet::new();
        for (events, rest) in gestures(grips) {
            let mut cfg = MapperCfg {
                layout: layout.clone(),
                ..MapperCfg::default()
            };
            cfg.chords.on = !grips;
            let rest = |t: f64| {
                // The sticks and the pads move once the buttons are down.
                let mut s = if t > 0.2 && t < 1.2 || t > 1.6 && t < 2.6 {
                    rest.clone()
                } else {
                    PadState {
                        lt: rest.lt,
                        rose_mask: rest.rose_mask,
                        left_pad: rest.left_pad,
                        ..PadState::default()
                    }
                };
                s.observing = observing;
                s
            };
            let ev = play(&mut Mapper::new(cfg), DT, 4.0, &events, &rest);
            for t in downs(&ev) {
                hit.extend(names.iter().filter(|b| b.target == t).map(|b| b.action));
            }
        }
        hit
    }

    #[test]
    fn every_action_of_the_steam_layout_is_reachable_without_grips_and_trackpads() {
        let mut full = String::from("[Engine.Input]\nPageUp=NextTeam\n");
        for (key, action) in [
            ("Equals", "SmartGoRose"),
            ("F7", "SmartTeamRose"),
            ("F8", "SmartGunRose"),
            ("Insert", "SmartGearRose"),
            ("F5", "SmartCommand"),
            ("F11", "SmartPointAim"),
            ("NumPad4", "SmartRoe"),
        ] {
            full += &format!("{key}={action}\n");
        }
        for (key, action) in crate::layout::OUTER_KEYS.iter().zip(OUTER_ACTIONS) {
            full += &format!("{}={action}\n", key.ini_name());
        }
        for profile in ["", &full] {
            for observing in [false, true] {
                let steam = reached(true, profile, observing);
                let mut others = reached(false, profile, observing);
                if observing && steam.contains("SmartGoRose") {
                    // The mod opens no rose for an observer: RB has the wheel instead.
                    assert!(others.insert("SmartGoRose"));
                }
                for action in [
                    "FluidPosture",
                    "SecondaryFire",
                    "PrimaryFire",
                    "GraduallyOpenDoor",
                    "NextTeam",
                ] {
                    assert!(steam.contains(action), "{action}: {steam:?}");
                }
                assert_eq!(
                    others,
                    steam,
                    "mods: {}, observing: {observing}",
                    !profile.is_empty()
                );
            }
        }
    }

    #[test]
    fn a_steam_controller_never_meets_the_chords() {
        assert!(!MapperCfg::default().chords.on);
        let mut m = mapper(true, "");
        let ev = play(&mut m, DT, 3.0, &press(Btn::East, 0.1, 1.0), &turning(0.2));
        assert_eq!(downs(&ev), [LOWER, LOWER]);
        let ev = play(
            &mut mapper(true, ""),
            DT,
            2.0,
            &press(Btn::North, 0.5, 0.6),
            &aiming,
        );
        assert!(downs(&ev).contains(&SECONDARY) && !downs(&ev).contains(&SIGHTS));
        let mut events = press(Btn::Back, 0.1, 0.4).to_vec();
        events.extend(press(Btn::DLeft, 0.2, 0.25));
        let ev = play(&mut mapper(true, ""), DT, 2.0, &events, &idle);
        assert_eq!(downs(&ev), [SNIPERS, STATUS]);
    }
}
