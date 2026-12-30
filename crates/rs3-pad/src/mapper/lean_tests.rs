//! L3/R3 while aiming, against a model of the pack's input hook (`R6InputModes`): the lean the game has, with either
//! value of its setting, is what the clicks say ([`super::LeanSnap`]).

use super::*;
use crate::keys::Key;

/// The hook as its script has it: a key counts once until it is let go; with `toggle` a press straightens a man who
/// leans and leans one who stands straight, and a release does nothing; without it he leans while one key is down.
#[derive(Default)]
struct Hook {
    toggle: bool,
    side: i8,
    captured: [bool; 2],
    keys: [bool; 2],
}

impl Hook {
    fn key(&mut self, k: usize, down: bool) {
        if self.captured[k] == down {
            return;
        }
        (self.captured[k], self.keys[k]) = (down, down);
        let side = if k == 0 { -1 } else { 1 };
        if !self.toggle {
            self.side = i8::from(self.keys[1]) - i8::from(self.keys[0]);
        } else if down {
            self.side = if self.side != 0 { 0 } else { side };
        }
    }

    /// `ResetModes`: a menu, another man, a death, the setting changed. A key that is down stays captured.
    fn reset(&mut self) {
        self.side = 0;
        self.keys = [false; 2];
    }
}

struct Rig {
    m: Mapper,
    hook: Hook,
    /// The game takes the keys this many frames late.
    late: usize,
    queue: Vec<Vec<Out>>,
    /// The launcher can read the hook.
    seen: bool,
    /// LT, the aim.
    lt: f32,
    now: f64,
    /// The sides the man leaned to, each change.
    path: Vec<i8>,
}

impl Rig {
    fn new(toggle: bool, seen: bool, late: usize) -> Rig {
        let mut cfg = MapperCfg::default();
        cfg.layout.hold_aim = true;
        cfg.layout.toggle_peek = toggle;
        let hook = Hook { toggle, ..Hook::default() };
        let mut r = Rig { m: Mapper::new(cfg), hook, late, queue: Vec::new(), seen, lt: 1.0, now: 0.0, path: Vec::new() };
        r.frames(5, 0, false);
        r
    }

    fn frames(&mut self, n: usize, buttons: u32, menu: bool) {
        for _ in 0..n {
            self.now += 0.02;
            let s = PadState {
                lt: self.lt,
                buttons,
                now: self.now,
                menu_up: Some(menu),
                lean: self.seen.then_some(LeanSnap { toggle: self.hook.toggle, side: self.hook.side }),
                ..PadState::default()
            };
            let out = self.m.update(&s, 0.02);
            self.queue.push(out);
            if self.queue.len() > self.late {
                for e in self.queue.remove(0) {
                    // The hook hears no key while a menu is up, not even a release.
                    if let Out::Key { vk, down, .. } = e
                        && !menu
                        && let Some(k) = [Key::Q, Key::E].iter().position(|k| k.codes().0 == vk)
                    {
                        self.hook.key(k, down);
                        if self.path.last().copied().unwrap_or(0) != self.hook.side {
                            self.path.push(self.hook.side);
                        }
                    }
                }
            }
        }
    }

    /// After a menu LT counts again from its next pull.
    fn aim_again(&mut self) {
        self.lt = 0.0;
        self.frames(5, 0, false);
        self.lt = 1.0;
        self.frames(5, 0, false);
    }

    fn click(&mut self, b: Btn) -> i8 {
        self.frames(3, b.bit(), false);
        self.frames(12, 0, false);
        self.hook.side
    }
}

const L: Btn = Btn::LStick;
const R: Btn = Btn::RStick;

/// Every way the pad can know the setting: from the profile alone, and from the game, at once or late.
fn rigs() -> Vec<Rig> {
    let mut v = Vec::new();
    for toggle in [true, false] {
        for (seen, late) in [(false, 0), (true, 0), (true, 1), (true, 2)] {
            v.push(Rig::new(toggle, seen, late));
        }
    }
    v
}

#[test]
fn a_click_leans_the_same_again_straightens_and_the_other_side_changes_it() {
    for mut r in rigs() {
        let what = (r.hook.toggle, r.seen, r.late);
        let got: Vec<i8> = [L, L, R, R, L, R, L, L].into_iter().map(|b| r.click(b)).collect();
        assert_eq!(got, [-1, 0, 1, 0, -1, 1, -1, 0], "{what:?}");
        assert!(!r.hook.captured[0] && !r.hook.captured[1], "{what:?}: a lean key stays down");
    }
}

#[test]
fn quick_clicks_all_count() {
    for mut r in rigs() {
        let what = (r.hook.toggle, r.seen, r.late);
        for b in [L, L, R] {
            r.frames(1, b.bit(), false);
            r.frames(1, 0, false);
        }
        r.frames(15, 0, false);
        assert_eq!(r.hook.side, 1, "{what:?}");
    }
}

#[test]
fn a_change_of_side_is_one_frame_of_keys() {
    let mut r = Rig::new(true, true, 0);
    r.click(L);
    r.frames(1, R.bit(), false);
    assert_eq!(r.hook.side, 1, "he straightens for a while before he leans to the other side");
}

/// A run, another man, a death, the end of a mission: the game ends the lean and the pad did nothing.
#[test]
fn the_next_click_leans_after_the_game_has_ended_the_lean() {
    for toggle in [true, false] {
        for late in 0..3 {
            let mut r = Rig::new(toggle, true, late);
            assert_eq!(r.click(L), -1);
            r.hook.reset();
            r.frames(10, 0, false);
            assert_eq!(r.click(L), -1, "toggle {toggle}, {late} late: the same side");
            r.hook.reset();
            r.frames(10, 0, false);
            assert_eq!(r.click(R), 1, "toggle {toggle}, {late} late: the other side");
            assert_eq!(r.click(R), 0);
        }
    }
}

#[test]
fn a_menu_ends_the_lean() {
    for toggle in [true, false] {
        let mut r = Rig::new(toggle, true, 0);
        r.click(L);
        r.hook.reset();
        r.frames(20, 0, true);
        r.aim_again();
        assert_eq!(r.click(L), -1, "toggle {toggle}");
        assert_eq!(r.click(L), 0, "toggle {toggle}");
    }
}

/// The pack's options page changes the setting while the game runs; the profile's value at the start is old then.
#[test]
fn the_setting_changed_in_the_options_counts_at_once() {
    for from in [true, false] {
        for leaning in [true, false] {
            let mut r = Rig::new(from, true, 0);
            if leaning {
                r.click(L);
            }
            r.frames(5, 0, true);
            r.hook.toggle = !from;
            r.hook.reset();
            r.frames(5, 0, true);
            r.aim_again();
            let got: Vec<i8> = [L, R, R, L, L].into_iter().map(|b| r.click(b)).collect();
            assert_eq!(got, [-1, 1, 0, -1, 0], "from {from}, leaning {leaning}");
        }
    }
}

/// The keyboard leans him, the pad straightens him.
#[test]
fn the_pad_goes_on_from_a_lean_of_the_keyboard() {
    let mut r = Rig::new(true, true, 0);
    r.hook.key(0, true);
    r.hook.key(0, false);
    r.frames(5, 0, false);
    assert_eq!(r.click(L), 0);
}
