//! Trackpad arithmetic: region selection for command pads, and relative aiming with smoothing.
//!
//! Finger positions are 0..=1 across the pad with y growing downward (SDL's convention).

/// One finger on a pad.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Touch {
    pub down: bool,
    pub x: f32,
    pub y: f32,
}

/// Region layout of the command wheel.
#[derive(Debug, Clone, Copy)]
pub struct RegionCfg {
    /// 4 or 8 sectors; sector 0 points up and indices run clockwise.
    pub count: usize,
    /// Radius (-1..=1 pad units) a finger must pass to pick a sector: a wide neutral centre.
    pub centre_radius: f32,
    /// Radius below which a picked sector is lost again (less than `centre_radius`, so a
    /// finger on the border does not flicker).
    pub leave_radius: f32,
    /// Radius past which the outer ring is picked, and the one it must fall below to leave it.
    pub outer_radius: f32,
    pub outer_leave: f32,
    /// A finger must pass the border to the next sector by this fraction of a sector's width
    /// before the pick moves.
    pub angle_margin: f32,
}

impl Default for RegionCfg {
    fn default() -> Self {
        Self {
            count: 8,
            centre_radius: 0.40,
            leave_radius: 0.30,
            outer_radius: 0.82,
            outer_leave: 0.74,
            angle_margin: 0.22,
        }
    }
}

/// Which sector a finger is in, or `None` in the neutral centre (or if the pad is not 4 or 8
/// way).
pub fn region_of(t: &Touch, cfg: &RegionCfg) -> Option<usize> {
    if cfg.count != 4 && cfg.count != 8 {
        return None;
    }
    let (x, y) = (t.x * 2.0 - 1.0, t.y * 2.0 - 1.0);
    if x.hypot(y) < cfg.centre_radius {
        return None;
    }
    let tau = std::f32::consts::TAU;
    let angle = x.atan2(-y).rem_euclid(tau);
    let width = tau / cfg.count as f32;
    Some((((angle + width / 2.0) / width) as usize) % cfg.count)
}

/// A choice on the wheel: the ring (0 inner, 1 outer) and the sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub ring: u8,
    pub sector: usize,
}

/// What one frame of the wheel pad did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WheelStep {
    /// The pick moved onto a (new) entry: a haptic tick.
    pub changed: bool,
    /// The pad was pressed in on this entry.
    pub fired: Option<Sel>,
}

/// The command wheel on a trackpad: touching shows it and picks a sector with a wide dead zone
/// and hysteresis; pressing the pad in fires the pick; lifting without a press does nothing.
#[derive(Debug, Default)]
pub struct WheelPad {
    pub cfg: RegionCfg,
    sel: Option<Sel>,
    touching: bool,
    /// The pad is pressed in: the pick is held where it was, as the finger rolls with the click.
    clicked: bool,
}

/// Distance between two sector indices on the ring, and the sector's centre angle.
fn angle_of(t: &Touch) -> (f32, f32) {
    let (x, y) = (t.x * 2.0 - 1.0, t.y * 2.0 - 1.0);
    (x.hypot(y), x.atan2(-y).rem_euclid(std::f32::consts::TAU))
}

impl WheelPad {
    pub fn new(cfg: RegionCfg) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    /// A finger is on the pad: the wheel is shown.
    pub fn visible(&self) -> bool {
        self.touching
    }

    /// The entry under the finger now (for telemetry and the on-screen wheel).
    pub fn highlighted(&self) -> Option<Sel> {
        self.sel
    }

    /// Feeds one frame. `clicked` is the pad pressed in; `outer` whether an outer ring exists.
    pub fn update(&mut self, t: &Touch, clicked: bool, outer: bool) -> WheelStep {
        let mut step = WheelStep::default();
        if !t.down {
            *self = Self::new(self.cfg);
            return step;
        }
        self.touching = true;
        if clicked {
            if !self.clicked {
                step.fired = self.sel;
            }
            self.clicked = true;
            return step;
        }
        self.clicked = false;
        let c = self.cfg;
        let n = c.count.clamp(1, 8);
        let (r, angle) = angle_of(t);
        let before = self.sel;
        let ring_now = before.map_or(0, |s| s.ring);
        let ring = u8::from(
            outer
                && (r >= c.outer_radius || ring_now == 1 && r >= c.outer_leave),
        );
        let raw = region_of(t, &c);
        self.sel = match before {
            Some(cur) if r >= c.leave_radius => {
                // Keep the sector until the finger is past the border by the margin.
                let width = std::f32::consts::TAU / n as f32;
                let centre = cur.sector as f32 * width;
                let mut d = (angle - centre).rem_euclid(std::f32::consts::TAU);
                if d > std::f32::consts::PI {
                    d = std::f32::consts::TAU - d;
                }
                let sector = if d > width * (0.5 + c.angle_margin) {
                    raw.unwrap_or(cur.sector)
                } else {
                    cur.sector
                };
                Some(Sel { ring, sector })
            }
            Some(_) => None,
            None => raw.map(|sector| Sel { ring, sector }),
        };
        step.changed = self.sel.is_some() && self.sel != before;
        step
    }
}

/// Tuning for relative aiming on a trackpad. Speeds are in pad widths per second.
#[derive(Debug, Clone, Copy)]
pub struct AimCfg {
    /// Mouse counts for a swipe across the whole pad.
    pub counts_per_width: f32,
    /// Per-frame movement (pad widths) below which the finger counts as still.
    pub jitter: f32,
    /// Per-frame movement above which a sample is a jump (a new touch), and is dropped.
    pub jump_guard: f32,
    /// Below `slow` the smoothing time constant is `tau_slow`; above `fast`, `tau_fast`.
    pub slow: f32,
    pub fast: f32,
    pub tau_slow: f32,
    pub tau_fast: f32,
    /// Release speed at or above which lifting the finger glides on.
    pub flick: f32,
    /// A finger still for this long before lifting cancels the glide.
    pub rest: f32,
    /// The glide's length; its speed falls linearly to zero.
    pub glide: f32,
}

impl Default for AimCfg {
    fn default() -> Self {
        Self {
            counts_per_width: 1400.0,
            jitter: 0.0015,
            jump_guard: 0.25,
            slow: 0.25,
            fast: 1.0,
            tau_slow: 0.05,
            tau_fast: 0.012,
            flick: 3.5,
            rest: 0.06,
            glide: 0.15,
        }
    }
}

/// Relative aiming on a trackpad: finger motion becomes mouse counts.
#[derive(Debug, Default)]
pub struct AimPad {
    pub cfg: AimCfg,
    prev: Option<(f32, f32)>,
    vel: (f32, f32),
    rest: f32,
    glide_left: f32,
    glide_vel: (f32, f32),
}

impl AimPad {
    pub fn new(cfg: AimCfg) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    /// The pad is being used for something else (pressed in): forget the finger and any glide,
    /// so aiming resumes from where the finger is when it is let go.
    pub fn suppress(&mut self) {
        self.prev = None;
        self.vel = (0.0, 0.0);
        self.rest = 0.0;
        self.glide_left = 0.0;
    }

    /// Feeds one frame of `dt` seconds; returns mouse counts (fractional) for the frame.
    pub fn update(&mut self, t: &Touch, dt: f32) -> (f32, f32) {
        let c = self.cfg;
        let dt = dt.max(1e-4);
        if t.down {
            self.glide_left = 0.0;
            let cur = (t.x, t.y);
            let Some(prev) = self.prev.replace(cur) else {
                self.vel = (0.0, 0.0);
                self.rest = 0.0;
                return (0.0, 0.0);
            };
            let (mut dx, mut dy) = (cur.0 - prev.0, cur.1 - prev.1);
            if dx.abs() > c.jump_guard || dy.abs() > c.jump_guard {
                // The finger lifted and landed elsewhere between samples.
                self.vel = (0.0, 0.0);
                self.rest = 0.0;
                return (0.0, 0.0);
            }
            if dx.hypot(dy) < c.jitter {
                (dx, dy) = (0.0, 0.0);
                self.rest += dt;
            } else {
                self.rest = 0.0;
            }
            let raw = (dx / dt, dy / dt);
            let speed = raw.0.hypot(raw.1);
            let k = ((speed - c.slow) / (c.fast - c.slow)).clamp(0.0, 1.0);
            let tau = c.tau_slow + (c.tau_fast - c.tau_slow) * k;
            let alpha = 1.0 - (-dt / tau).exp();
            self.vel.0 += (raw.0 - self.vel.0) * alpha;
            self.vel.1 += (raw.1 - self.vel.1) * alpha;
            return (
                self.vel.0 * dt * c.counts_per_width,
                self.vel.1 * dt * c.counts_per_width,
            );
        }
        if self.prev.take().is_some() {
            if self.vel.0.hypot(self.vel.1) >= c.flick && self.rest < c.rest {
                self.glide_left = c.glide;
                self.glide_vel = self.vel;
            }
            self.vel = (0.0, 0.0);
        }
        if self.glide_left > 0.0 {
            let step = dt.min(self.glide_left);
            let fade = self.glide_left / c.glide;
            self.glide_left -= step;
            return (
                self.glide_vel.0 * fade * step * c.counts_per_width,
                self.glide_vel.1 * fade * step * c.counts_per_width,
            );
        }
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Touch {
        Touch { down: true, x, y }
    }
    const UP: Touch = Touch {
        down: false,
        x: 0.0,
        y: 0.0,
    };

    #[test]
    fn eight_way_sectors_run_clockwise_from_up() {
        let cfg = RegionCfg::default();
        // Pad coordinates: centre (0.5, 0.5); up is y = 0.
        let probe = [
            (0.5, 0.0, 0),
            (1.0, 0.0, 1),
            (1.0, 0.5, 2),
            (1.0, 1.0, 3),
            (0.5, 1.0, 4),
            (0.0, 1.0, 5),
            (0.0, 0.5, 6),
            (0.0, 0.0, 7),
        ];
        for (x, y, want) in probe {
            assert_eq!(region_of(&at(x, y), &cfg), Some(want), "at ({x}, {y})");
        }
    }

    #[test]
    fn four_way_sectors_use_the_diagonals_as_borders() {
        let cfg = RegionCfg {
            count: 4,
            ..RegionCfg::default()
        };
        assert_eq!(region_of(&at(0.5, 0.05), &cfg), Some(0));
        assert_eq!(region_of(&at(0.95, 0.5), &cfg), Some(1));
        assert_eq!(region_of(&at(0.5, 0.95), &cfg), Some(2));
        assert_eq!(region_of(&at(0.05, 0.5), &cfg), Some(3));
        // Just up-right of the diagonal goes up, just below it goes right.
        assert_eq!(region_of(&at(0.75, 0.20), &cfg), Some(0));
        assert_eq!(region_of(&at(0.75, 0.30), &cfg), Some(1));
    }

    #[test]
    fn sector_borders_sit_halfway_between_directions() {
        let cfg = RegionCfg::default();
        // 22.5 degrees is the border between up and up-right.
        let a = 22.0_f32.to_radians();
        let b = 23.0_f32.to_radians();
        let p = |ang: f32| at(0.5 + 0.45 * ang.sin(), 0.5 - 0.45 * ang.cos());
        assert_eq!(region_of(&p(a), &cfg), Some(0));
        assert_eq!(region_of(&p(b), &cfg), Some(1));
    }

    #[test]
    fn centre_is_neutral() {
        assert_eq!(region_of(&at(0.5, 0.5), &RegionCfg::default()), None);
        assert_eq!(region_of(&at(0.6, 0.45), &RegionCfg::default()), None);
    }

    #[test]
    fn unsupported_counts_select_nothing() {
        let cfg = RegionCfg {
            count: 6,
            ..RegionCfg::default()
        };
        assert_eq!(region_of(&at(0.5, 0.0), &cfg), None);
    }

    fn wheel_at(angle_deg: f32, r: f32) -> Touch {
        let a = angle_deg.to_radians();
        at(0.5 + r / 2.0 * a.sin(), 0.5 - r / 2.0 * a.cos())
    }

    #[test]
    fn the_wheel_shows_on_touch_and_picks_a_sector_past_the_dead_zone() {
        let mut w = WheelPad::default();
        assert!(!w.visible());
        let s = w.update(&at(0.5, 0.5), false, false);
        assert!(w.visible() && w.highlighted().is_none() && !s.changed);
        let s = w.update(&wheel_at(90.0, 0.6), false, false);
        assert_eq!(w.highlighted(), Some(Sel { ring: 0, sector: 2 }));
        assert!(s.changed);
        assert_eq!(s.fired, None, "touching alone never fires");
    }

    #[test]
    fn pressing_the_pad_fires_the_pick_once_and_lifting_alone_does_nothing() {
        let mut w = WheelPad::default();
        w.update(&wheel_at(0.0, 0.7), false, false);
        let s = w.update(&wheel_at(0.0, 0.7), true, false);
        assert_eq!(s.fired, Some(Sel { ring: 0, sector: 0 }));
        assert_eq!(w.update(&wheel_at(0.0, 0.7), true, false).fired, None, "once per press");
        w.update(&wheel_at(0.0, 0.7), false, false);
        assert_eq!(w.update(&UP, false, false), WheelStep::default());
        assert!(!w.visible());
        // A pick with no click.
        w.update(&wheel_at(180.0, 0.7), false, false);
        assert_eq!(w.update(&UP, false, false).fired, None);
    }

    #[test]
    fn the_pick_does_not_move_while_the_pad_is_pressed() {
        let mut w = WheelPad::default();
        w.update(&wheel_at(0.0, 0.7), false, false);
        // The finger rolls to the next sector as the pad goes down: the old pick fires.
        let s = w.update(&wheel_at(60.0, 0.7), true, false);
        assert_eq!(s.fired, Some(Sel { ring: 0, sector: 0 }));
        w.update(&wheel_at(100.0, 0.7), true, false);
        assert_eq!(w.highlighted(), Some(Sel { ring: 0, sector: 0 }));
    }

    #[test]
    fn a_click_in_the_dead_zone_fires_nothing() {
        let mut w = WheelPad::default();
        w.update(&at(0.55, 0.5), false, false);
        assert_eq!(w.update(&at(0.55, 0.5), true, false).fired, None);
    }

    #[test]
    fn the_border_between_sectors_has_hysteresis() {
        let mut w = WheelPad::default();
        w.update(&wheel_at(0.0, 0.7), false, false);
        // 22.5 degrees is the border; a few degrees past it still keeps the old sector.
        for deg in [24.0, 28.0, 30.0, 26.0, 23.0] {
            w.update(&wheel_at(deg, 0.7), false, false);
            assert_eq!(w.highlighted().map(|s| s.sector), Some(0), "at {deg}");
        }
        let s = w.update(&wheel_at(36.0, 0.7), false, false);
        assert_eq!(w.highlighted().map(|s| s.sector), Some(1));
        assert!(s.changed);
        // And it does not snap straight back at the same border.
        w.update(&wheel_at(20.0, 0.7), false, false);
        assert_eq!(w.highlighted().map(|s| s.sector), Some(1));
    }

    #[test]
    fn a_pick_is_kept_until_the_finger_falls_well_inside_the_dead_zone() {
        let mut w = WheelPad::default();
        w.update(&wheel_at(90.0, 0.6), false, false);
        // Between the leave and enter radii the pick stays.
        w.update(&wheel_at(90.0, 0.34), false, false);
        assert!(w.highlighted().is_some());
        w.update(&wheel_at(90.0, 0.25), false, false);
        assert!(w.highlighted().is_none());
        // Coming back out needs the enter radius.
        w.update(&wheel_at(90.0, 0.34), false, false);
        assert!(w.highlighted().is_none());
        w.update(&wheel_at(90.0, 0.45), false, false);
        assert!(w.highlighted().is_some());
    }

    #[test]
    fn the_outer_ring_exists_only_when_asked_for() {
        let mut w = WheelPad::default();
        w.update(&wheel_at(0.0, 0.95), false, false);
        assert_eq!(w.highlighted(), Some(Sel { ring: 0, sector: 0 }));
        let mut w = WheelPad::default();
        w.update(&wheel_at(0.0, 0.6), false, true);
        assert_eq!(w.highlighted().map(|s| s.ring), Some(0));
        let s = w.update(&wheel_at(0.0, 0.95), false, true);
        assert_eq!(w.highlighted(), Some(Sel { ring: 1, sector: 0 }));
        assert!(s.changed);
        // Hysteresis on the ring edge.
        w.update(&wheel_at(0.0, 0.78), false, true);
        assert_eq!(w.highlighted().map(|s| s.ring), Some(1));
        w.update(&wheel_at(0.0, 0.7), false, true);
        assert_eq!(w.highlighted().map(|s| s.ring), Some(0));
    }

    #[test]
    fn aim_first_sample_moves_nothing() {
        let mut a = AimPad::default();
        assert_eq!(a.update(&at(0.2, 0.2), 0.016), (0.0, 0.0));
    }

    #[test]
    fn aim_follows_finger_direction() {
        let mut a = AimPad::default();
        a.update(&at(0.2, 0.5), 0.016);
        let mut total = (0.0, 0.0);
        for i in 1..=20 {
            let (dx, dy) = a.update(&at(0.2 + 0.01 * i as f32, 0.5 + 0.005 * i as f32), 0.016);
            total.0 += dx;
            total.1 += dy;
        }
        assert!(total.0 > 0.0 && total.1 > 0.0, "{total:?}");
        // 0.2 of the pad width at 1400 counts per width is 280 counts, minus smoothing lag.
        assert!((150.0..=300.0).contains(&total.0), "{total:?}");
    }

    #[test]
    fn aim_ignores_jitter() {
        let mut a = AimPad::default();
        a.update(&at(0.5, 0.5), 0.016);
        for i in 0..50 {
            let w = if i % 2 == 0 { 0.0005 } else { -0.0005 };
            let (dx, dy) = a.update(&at(0.5 + w, 0.5), 0.016);
            assert_eq!((dx, dy), (0.0, 0.0));
        }
    }

    #[test]
    fn aim_drops_jumps() {
        let mut a = AimPad::default();
        a.update(&at(0.1, 0.1), 0.016);
        assert_eq!(a.update(&at(0.9, 0.9), 0.016), (0.0, 0.0));
        // Motion resumes from the new spot.
        let (dx, _) = a.update(&at(0.91, 0.9), 0.016);
        assert!(dx > 0.0);
    }

    #[test]
    fn aim_smoothing_is_lighter_when_fast() {
        // The same step is followed more closely at high speed (short time constant).
        let run = |step: f32| {
            let mut a = AimPad::default();
            a.update(&at(0.1, 0.5), 0.016);
            let (dx, _) = a.update(&at(0.1 + step, 0.5), 0.016);
            dx / (step * a.cfg.counts_per_width)
        };
        assert!(run(0.02) > run(0.002));
    }

    #[test]
    fn flick_glides_then_stops() {
        let mut a = AimPad::default();
        a.update(&at(0.1, 0.5), 0.016);
        for i in 1..=10 {
            a.update(&at(0.1 + 0.08 * i as f32 / 1.0, 0.5), 0.016);
        }
        let mut glide = 0.0;
        let mut frames = 0;
        loop {
            let (dx, _) = a.update(&UP, 0.016);
            if dx == 0.0 {
                break;
            }
            glide += dx;
            frames += 1;
            assert!(frames < 20, "glide must end");
        }
        assert!(glide > 0.0);
        // The glide lasts about 0.15 s: ten frames of 16 ms, give or take one.
        assert!((8..=11).contains(&frames), "{frames}");
    }

    #[test]
    fn resting_finger_does_not_glide() {
        let mut a = AimPad::default();
        a.update(&at(0.1, 0.5), 0.016);
        for i in 1..=10 {
            a.update(&at(0.1 + 0.08 * i as f32, 0.5), 0.016);
        }
        for _ in 0..6 {
            a.update(&at(0.9, 0.5), 0.016);
        }
        assert_eq!(a.update(&UP, 0.016), (0.0, 0.0));
    }

    #[test]
    fn slow_drag_does_not_glide() {
        let mut a = AimPad::default();
        a.update(&at(0.1, 0.5), 0.016);
        for i in 1..=10 {
            a.update(&at(0.1 + 0.005 * i as f32, 0.5), 0.016);
        }
        assert_eq!(a.update(&UP, 0.016), (0.0, 0.0));
    }
}
