//! What the player looks around with now: the mouse or the pad. Both reach the game as mouse
//! motion, so this is worked out from what each of them did before that, once a frame.
//!
//! A device takes over when it is really used and the other one was not for a moment. The gyro
//! alone never takes over (it drifts), and neither do buttons, triggers, the move stick or a rose.

use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    #[default]
    Mouse,
    Pad,
}

impl Device {
    pub fn name(self) -> &'static str {
        match self {
            Device::Mouse => "mouse",
            Device::Pad => "pad",
        }
    }
}

/// How the pad looked around in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PadLook {
    /// The look stick is past its dead zone.
    pub stick: bool,
    /// Counts from the right trackpad.
    pub counts: f32,
}

/// How long the stick has to be out before the pad is used.
const STICK_SECS: f32 = 0.05;
/// This many counts within this time are motion, and not a knock on the table.
const COUNTS: f32 = 8.0;
const WINDOW_SECS: f32 = 0.1;
/// How long the other device must have rested.
const REST_SECS: f32 = 0.25;

/// The counts of the last [`WINDOW_SECS`]: (age, counts).
#[derive(Debug, Default)]
struct Window(VecDeque<(f32, f32)>);

impl Window {
    /// Whether they make motion, with this frame's.
    fn add(&mut self, counts: f32, dt: f32) -> bool {
        for e in &mut self.0 {
            e.0 += dt;
        }
        while self.0.front().is_some_and(|e| e.0 >= WINDOW_SECS) {
            self.0.pop_front();
        }
        if counts > 0.0 {
            self.0.push_back((0.0, counts));
        }
        self.0.iter().map(|e| e.1).sum::<f32>() >= COUNTS
    }
}

#[derive(Debug, Default)]
pub struct AimDevice {
    now: Device,
    started: bool,
    stick: f32,
    pad: Window,
    mouse: Window,
    /// Seconds since each was last used; none: not yet.
    pad_rest: Option<f32>,
    mouse_rest: Option<f32>,
}

impl AimDevice {
    /// One frame of `dt` seconds. `pad` is none while no pad is open, `mouse` the mouse's own
    /// counts before any speed setting. While a menu is up nothing changes: the mouse is its
    /// cursor. The first frame takes the pad if there is one.
    pub fn frame(&mut self, pad: Option<PadLook>, mouse: f32, menu_up: bool, dt: f32) -> Device {
        if !self.started {
            self.started = true;
            self.now = if pad.is_some() { Device::Pad } else { Device::Mouse };
        }
        let Some(pad) = pad else {
            *self = Self { started: true, ..Default::default() };
            return self.now;
        };
        if menu_up {
            *self = Self { now: self.now, started: true, ..Default::default() };
            return self.now;
        }
        self.stick = if pad.stick { self.stick + dt } else { 0.0 };
        let pad_used = self.pad.add(pad.counts, dt) || self.stick >= STICK_SECS;
        let mouse_used = self.mouse.add(mouse, dt);
        let rest = |was: Option<f32>, used: bool| if used { Some(0.0) } else { was.map(|s| s + dt) };
        self.pad_rest = rest(self.pad_rest, pad_used);
        self.mouse_rest = rest(self.mouse_rest, mouse_used);
        let rested = |s: Option<f32>| s.is_none_or(|s| s >= REST_SECS);
        if pad_used && rested(self.mouse_rest) {
            self.now = Device::Pad;
        } else if mouse_used && rested(self.pad_rest) {
            self.now = Device::Mouse;
        }
        self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const STILL: Option<PadLook> = Some(PadLook { stick: false, counts: 0.0 });
    const STICK: Option<PadLook> = Some(PadLook { stick: true, counts: 0.0 });

    /// `frames` frames of the same, and the device after them.
    fn run(d: &mut AimDevice, frames: u32, pad: Option<PadLook>, mouse: f32) -> Device {
        (0..frames).map(|_| d.frame(pad, mouse, false, DT)).last().unwrap()
    }

    /// The mouse aims, and the pad lies there.
    fn on_mouse() -> AimDevice {
        let mut d = AimDevice::default();
        assert_eq!(run(&mut d, 30, STILL, 20.0), Device::Mouse);
        run(&mut d, 60, STILL, 0.0);
        d
    }

    #[test]
    fn it_starts_with_the_pad_if_there_is_one() {
        assert_eq!(run(&mut AimDevice::default(), 1, STILL, 0.0), Device::Pad);
        assert_eq!(run(&mut AimDevice::default(), 1, None, 0.0), Device::Mouse);
        // One that comes later waits until it is used.
        let mut d = AimDevice::default();
        run(&mut d, 1, None, 0.0);
        assert_eq!(run(&mut d, 60, STILL, 0.0), Device::Mouse);
        assert_eq!(run(&mut d, 5, STICK, 0.0), Device::Pad);
    }

    #[test]
    fn each_takes_over_when_it_is_used() {
        let mut d = on_mouse();
        assert_eq!(run(&mut d, 5, STICK, 0.0), Device::Pad);
        run(&mut d, 60, STILL, 0.0);
        assert_eq!(run(&mut d, 2, STILL, 20.0), Device::Mouse);
        run(&mut d, 60, STILL, 0.0);
        let pad = Some(PadLook { stick: false, counts: 5.0 });
        assert_eq!(run(&mut d, 2, pad, 0.0), Device::Pad);
    }

    #[test]
    fn a_knock_and_stick_noise_change_nothing() {
        let mut d = AimDevice::default();
        run(&mut d, 1, STILL, 0.0);
        for _ in 0..20 {
            assert_eq!(run(&mut d, 1, STILL, 5.0), Device::Pad, "a knock on the mouse");
            run(&mut d, 10, STILL, 0.0);
        }
        let mut d = on_mouse();
        for _ in 0..20 {
            assert_eq!(run(&mut d, 1, STICK, 0.0), Device::Mouse, "one frame of the stick");
            run(&mut d, 2, STILL, 0.0);
        }
        // The gyro is not in what the pad says of itself, so its drift is a pad that lies still.
        assert_eq!(run(&mut d, 600, STILL, 0.0), Device::Mouse);
    }

    #[test]
    fn both_at_once_leave_it_as_it_is() {
        let mut d = on_mouse();
        run(&mut d, 5, STILL, 20.0);
        assert_eq!(run(&mut d, 120, STICK, 20.0), Device::Mouse);
        // The mouse rests: the pad has it a quarter of a second later.
        assert_eq!(run(&mut d, 12, STICK, 0.0), Device::Mouse);
        assert_eq!(run(&mut d, 12, STICK, 0.0), Device::Pad);
        assert_eq!(run(&mut d, 120, STICK, 20.0), Device::Pad);
    }

    #[test]
    fn a_menu_changes_nothing_and_a_pad_that_goes_gives_the_mouse() {
        let mut d = AimDevice::default();
        run(&mut d, 1, STILL, 0.0);
        for _ in 0..60 {
            assert_eq!(d.frame(STILL, 30.0, true, DT), Device::Pad, "the mouse is the cursor");
        }
        assert_eq!(run(&mut d, 1, STILL, 0.0), Device::Pad, "and the menu's motion is forgotten");
        assert_eq!(d.frame(None, 0.0, true, DT), Device::Mouse, "unplugged");
        assert_eq!(run(&mut d, 60, STILL, 0.0), Device::Mouse, "and back");
    }
}
