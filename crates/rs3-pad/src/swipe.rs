//! A horizontal swipe on a touchpad: previous / next member on a pad with one touchpad and no
//! grips (the DualSense; spec 5.2). Pure timing and geometry: the mapper feeds it the touch each
//! poll and carries out what it returns.
//!
//! A swipe fires once, the moment the finger has travelled [`MIN_TRAVEL`] of the pad's width
//! sideways, mostly sideways (twice as far across as up or down), inside [`MAX_SECS`] of the
//! touch. A slower drag is a slide, not a swipe, and a touch fires at most once.

use crate::trackpad::Touch;

/// Fraction of the pad's width the finger must cross.
pub const MIN_TRAVEL: f32 = 0.30;
/// The longest a swipe may take, in seconds.
pub const MAX_SECS: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swipe {
    Left,
    Right,
}

#[derive(Debug, Default)]
pub struct SwipeDetector {
    start: Option<(f32, f32, f64)>,
    fired: bool,
}

impl SwipeDetector {
    /// One poll of the touch at time `now`.
    pub fn update(&mut self, t: &Touch, now: f64) -> Option<Swipe> {
        if !t.down {
            *self = Self::default();
            return None;
        }
        let (x0, y0, t0) = *self.start.get_or_insert((t.x, t.y, now));
        if self.fired || now - t0 > MAX_SECS {
            return None;
        }
        let (dx, dy) = (t.x - x0, t.y - y0);
        if dx.abs() >= MIN_TRAVEL && dx.abs() >= 2.0 * dy.abs() {
            self.fired = true;
            return Some(if dx < 0.0 { Swipe::Left } else { Swipe::Right });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(x: f32, y: f32) -> Touch {
        Touch { down: true, x, y }
    }

    fn drag(d: &mut SwipeDetector, from: (f32, f32), to: (f32, f32), t0: f64, secs: f64) -> Vec<Swipe> {
        let mut out = Vec::new();
        let n = 10;
        for i in 0..=n {
            let f = i as f32 / n as f32;
            let x = from.0 + (to.0 - from.0) * f;
            let y = from.1 + (to.1 - from.1) * f;
            out.extend(d.update(&touch(x, y), t0 + secs * f64::from(i) / f64::from(n)));
        }
        out.extend(d.update(&Touch::default(), t0 + secs + 0.01));
        out
    }

    #[test]
    fn a_quick_sideways_drag_is_one_swipe_in_its_direction() {
        let mut d = SwipeDetector::default();
        assert_eq!(drag(&mut d, (0.7, 0.5), (0.2, 0.5), 0.0, 0.25), vec![Swipe::Left]);
        assert_eq!(drag(&mut d, (0.2, 0.5), (0.8, 0.52), 1.0, 0.25), vec![Swipe::Right]);
    }

    #[test]
    fn a_short_a_slow_or_a_diagonal_drag_is_no_swipe() {
        let mut d = SwipeDetector::default();
        assert!(drag(&mut d, (0.5, 0.5), (0.35, 0.5), 0.0, 0.2).is_empty(), "too short");
        assert!(drag(&mut d, (0.8, 0.5), (0.2, 0.5), 1.0, 1.5).is_empty(), "too slow");
        assert!(drag(&mut d, (0.7, 0.9), (0.3, 0.2), 3.0, 0.25).is_empty(), "mostly vertical");
    }

    #[test]
    fn a_touch_fires_once_and_a_tap_in_place_is_nothing() {
        let mut d = SwipeDetector::default();
        let mut n = 0;
        for i in 0..20 {
            n += usize::from(d.update(&touch(0.9 - 0.04 * i as f32, 0.5), 0.01 * f64::from(i)).is_some());
        }
        assert_eq!(n, 1, "one swipe per touch, however far it goes");
        let mut d = SwipeDetector::default();
        assert!(drag(&mut d, (0.5, 0.5), (0.5, 0.5), 0.0, 0.1).is_empty());
    }
}
