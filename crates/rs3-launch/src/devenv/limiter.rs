//! The frame-rate limiter: holds each frame to a target period with an accurate wait, whatever
//! vsync does. The wait is its own phase in the frame telemetry, so the other phases (and the
//! CPU time, which the wait doesn't count) stay what the game itself cost.

use std::time::{Duration, Instant};

/// How long before the deadline the OS sleep ends: the rest is spun, because sleeps overshoot
/// by up to a scheduler tick.
const SPIN: Duration = Duration::from_micros(1500);

/// The cap to pace by: `fps_limit` in play, and in a menu the lower of it and `menu_fps_limit`
/// (0 is off for either).
pub fn effective_limit(fps_limit: u32, menu_fps_limit: u32, in_menu: bool) -> u32 {
    match (in_menu, fps_limit, menu_fps_limit) {
        (false, game, _) | (true, game, 0) => game,
        (true, 0, menu) => menu,
        (true, game, menu) => game.min(menu),
    }
}

/// Paces frames to `fps` (0: off).
#[derive(Debug, Clone)]
pub struct FrameLimiter {
    period: Duration,
    /// When the frame in progress should end; `None` until the first frame ends.
    deadline: Option<Instant>,
}

impl FrameLimiter {
    pub fn new(fps: u32) -> Self {
        let mut l = Self {
            period: Duration::ZERO,
            deadline: None,
        };
        l.set_limit(fps);
        l
    }

    /// Changes the target (0: off).
    pub fn set_limit(&mut self, fps: u32) {
        self.period = if fps == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(1.0 / f64::from(fps))
        };
        self.deadline = None;
    }

    pub fn is_on(&self) -> bool {
        !self.period.is_zero()
    }

    /// A frame finished at `now`: how long to wait so it ends on the deadline. A frame that
    /// ran over doesn't wait, and a hitch longer than a period isn't made up with a burst of
    /// fast frames: the clock restarts from `now`.
    pub fn wait_for(&mut self, now: Instant) -> Duration {
        if !self.is_on() {
            return Duration::ZERO;
        }
        let Some(deadline) = self.deadline else {
            self.deadline = Some(now + self.period);
            return Duration::ZERO;
        };
        if now > deadline + self.period {
            self.deadline = Some(now + self.period);
            return Duration::ZERO;
        }
        self.deadline = Some(deadline + self.period);
        deadline.saturating_duration_since(now)
    }

    /// Ends the frame: waits (sleeping, then spinning the last stretch) and returns how long
    /// it waited.
    pub fn wait(&mut self) -> Duration {
        let start = Instant::now();
        let w = self.wait_for(start);
        if w.is_zero() {
            return Duration::ZERO;
        }
        let until = start + w;
        if w > SPIN {
            std::thread::sleep(w - SPIN);
        }
        while Instant::now() < until {
            std::hint::spin_loop();
        }
        start.elapsed()
    }
}
