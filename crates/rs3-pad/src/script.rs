//! A scripted pad for headless runs: `RS3_PAD_SCRIPT=<file>` replaces the SDL reader.
//!
//! One command per line, frame numbered like the launcher's input script (`#` starts a comment):
//! - `<frame> btn <name> down|up`: a digital button (`a b x y back start lb rb l3 r3 up down left
//!   right lg1 rg1 lg2 rg2 lpad rpad misc`)
//! - `<frame> stick l|r <x> <y>`: a stick, -1..1, y down
//! - `<frame> trig l|r <v>`: a trigger, 0..1
//! - `<frame> touch l|r <x> <y>`: a finger on a trackpad (0..1), `<frame> touch l|r lift`
//!
//! The state set by a command holds until another command changes it. [`ScriptedPad::state`]
//! returns the pad as of a frame; the launcher fills in the game-side fields.

use crate::layout::Btn;
use crate::mapper::PadState;
use crate::trackpad::Touch;

#[derive(Debug, Clone, PartialEq)]
enum Cmd {
    Btn(Btn, bool),
    Stick(bool, f32, f32),
    Trig(bool, f32),
    Touch(bool, Touch),
}

/// A parsed pad script and its running state.
#[derive(Debug, Clone, Default)]
pub struct ScriptedPad {
    cmds: Vec<(u64, Cmd)>,
    next: usize,
    state: PadState,
}

fn btn_by_name(n: &str) -> Option<Btn> {
    Some(match n.to_ascii_lowercase().as_str() {
        "a" => Btn::South,
        "b" => Btn::East,
        "x" => Btn::West,
        "y" => Btn::North,
        "back" | "view" => Btn::Back,
        "start" => Btn::Start,
        "lb" => Btn::LShoulder,
        "rb" => Btn::RShoulder,
        "l3" => Btn::LStick,
        "r3" => Btn::RStick,
        "up" => Btn::DUp,
        "down" => Btn::DDown,
        "left" => Btn::DLeft,
        "right" => Btn::DRight,
        "lg1" => Btn::LGrip1,
        "rg1" => Btn::RGrip1,
        "lg2" => Btn::LGrip2,
        "rg2" => Btn::RGrip2,
        "lpad" => Btn::LPadClick,
        "rpad" => Btn::RPadClick,
        "misc" => Btn::Misc,
        _ => return None,
    })
}

fn side(s: &str) -> Result<bool, String> {
    match s {
        "l" => Ok(false),
        "r" => Ok(true),
        _ => Err(format!("expected l or r, got {s:?}")),
    }
}

fn num(s: &str) -> Result<f32, String> {
    s.parse().map_err(|_| format!("not a number: {s:?}"))
}

impl ScriptedPad {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut cmds = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let err = |e: String| format!("line {}: {e}", i + 1);
            let w: Vec<&str> = line.split_whitespace().collect();
            let frame: u64 = w[0].parse().map_err(|_| err(format!("not a frame: {:?}", w[0])))?;
            let cmd = match w.get(1..).unwrap_or(&[]) {
                ["btn", n, d @ ("down" | "up")] => {
                    Cmd::Btn(btn_by_name(n).ok_or_else(|| err(format!("unknown button {n:?}")))?, *d == "down")
                }
                ["stick", s, x, y] => Cmd::Stick(side(s).map_err(err)?, num(x).map_err(err)?, num(y).map_err(err)?),
                ["trig", s, v] => Cmd::Trig(side(s).map_err(err)?, num(v).map_err(err)?),
                ["touch", s, "lift"] => Cmd::Touch(side(s).map_err(err)?, Touch::default()),
                ["touch", s, x, y] => Cmd::Touch(
                    side(s).map_err(err)?,
                    Touch { down: true, x: num(x).map_err(err)?, y: num(y).map_err(err)? },
                ),
                _ => return Err(err(format!("not a pad command: {line:?}"))),
            };
            cmds.push((frame, cmd));
        }
        cmds.sort_by_key(|c| c.0);
        Ok(Self { cmds, next: 0, state: PadState::default() })
    }

    /// The pad as of `frame` (frames must not go backwards).
    pub fn state(&mut self, frame: u64) -> PadState {
        while let Some((f, cmd)) = self.cmds.get(self.next) {
            if *f > frame {
                break;
            }
            let s = &mut self.state;
            match *cmd {
                Cmd::Btn(b, down) => {
                    if down {
                        s.buttons |= b.bit();
                    } else {
                        s.buttons &= !b.bit();
                    }
                }
                Cmd::Stick(false, x, y) => (s.lx, s.ly) = (x, y),
                Cmd::Stick(true, x, y) => (s.rx, s.ry) = (x, y),
                Cmd::Trig(false, v) => s.lt = v,
                Cmd::Trig(true, v) => s.rt = v,
                Cmd::Touch(false, t) => s.left_pad = t,
                Cmd::Touch(true, t) => s.right_pad = t,
            }
            self.next += 1;
        }
        self.state.clone()
    }

    /// The frame of the last command (a run can end after it).
    pub fn last_frame(&self) -> u64 {
        self.cmds.last().map_or(0, |c| c.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_hold_until_changed() {
        let mut p = ScriptedPad::parse(
            "# a comment\n10 btn a down\n20 btn a up  # let go\n5 stick r 0.5 -1\n30 trig r 1\n40 touch r 0.2 0.3\n50 touch r lift\n",
        )
        .unwrap();
        assert_eq!(p.state(4).buttons, 0);
        let s = p.state(5);
        assert_eq!((s.rx, s.ry), (0.5, -1.0));
        assert_eq!(p.state(10).buttons, Btn::South.bit());
        assert_eq!(p.state(19).buttons, Btn::South.bit());
        assert_eq!(p.state(20).buttons, 0);
        assert_eq!(p.state(30).rt, 1.0);
        assert_eq!(p.state(40).right_pad, Touch { down: true, x: 0.2, y: 0.3 });
        assert_eq!(p.state(50).right_pad, Touch::default());
        assert_eq!(p.state(99).rt, 1.0, "a trigger holds");
        assert_eq!(p.last_frame(), 50);
    }

    #[test]
    fn bad_lines_say_which() {
        for (text, want) in [
            ("1 btn zz down", "line 1: unknown button"),
            ("x btn a down", "line 1: not a frame"),
            ("1 btn a down\n2 stick q 0 0", "line 2: expected l or r"),
            ("1 jump", "line 1: not a pad command"),
        ] {
            let e = ScriptedPad::parse(text).unwrap_err();
            assert!(e.starts_with(want), "{text:?}: {e}");
        }
    }
}
