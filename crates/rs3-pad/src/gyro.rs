//! Gyro aiming: angular rate to mouse counts.
//!
//! Axes follow SDL3's gamepad convention (pad held facing you): +X right, +Y up, +Z toward
//! you, rates in rad/s by the right-hand rule. Turning right is a negative rate about Y, so
//! `dx = -rate_y`; tipping the top away from you is a negative rate about X, which is aiming
//! up (negative mouse dy), so `dy = +rate_x`. Unverified on hardware: use the `invert_*` flags.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GyroMode {
    /// The default (our choice, 2026-11-26): gyro was for testing; parity is the sticks.
    #[default]
    Off,
    Always,
    /// Only while aiming down sights (fine aim without drifting the view).
    OnlyZoomed,
}

impl GyroMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "always" => Some(Self::Always),
            "zoomed" | "only-zoomed" => Some(Self::OnlyZoomed),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Always => "always",
            Self::OnlyZoomed => "zoomed",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GyroCfg {
    pub mode: GyroMode,
    /// Total rate (rad/s) below which the pad counts as still, so sensor bias is ignored.
    pub still: f32,
    /// A frame longer than this (s) is treated as this long, so a hitch is not a huge turn.
    pub max_step: f32,
    pub counts_per_rad: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for GyroCfg {
    fn default() -> Self {
        Self {
            mode: GyroMode::OnlyZoomed,
            still: 0.01,
            max_step: 0.1,
            counts_per_rad: 400.0,
            invert_x: false,
            invert_y: false,
        }
    }
}

/// Mouse counts (fractional) for one frame of gyro data `rate` = (x, y, z) in rad/s.
pub fn gyro_counts(cfg: &GyroCfg, rate: [f32; 3], dt: f32, zoomed: bool) -> (f32, f32) {
    let active = match cfg.mode {
        GyroMode::Off => false,
        GyroMode::Always => true,
        GyroMode::OnlyZoomed => zoomed,
    };
    if !active || rate.iter().any(|v| !v.is_finite()) {
        return (0.0, 0.0);
    }
    if (rate[0] * rate[0] + rate[1] * rate[1] + rate[2] * rate[2]).sqrt() < cfg.still {
        return (0.0, 0.0);
    }
    let dt = dt.clamp(0.0, cfg.max_step);
    let sx = if cfg.invert_x { 1.0 } else { -1.0 };
    let sy = if cfg.invert_y { -1.0 } else { 1.0 };
    (
        sx * rate[1] * dt * cfg.counts_per_rad,
        sy * rate[0] * dt * cfg.counts_per_rad,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_gate_the_output() {
        let mut c = GyroCfg::default();
        let r = [0.0, -1.0, 0.0];
        assert_eq!(gyro_counts(&c, r, 0.01, false), (0.0, 0.0));
        assert!(gyro_counts(&c, r, 0.01, true).0 > 0.0);
        c.mode = GyroMode::Always;
        assert!(gyro_counts(&c, r, 0.01, false).0 > 0.0);
        c.mode = GyroMode::Off;
        assert_eq!(gyro_counts(&c, r, 0.01, true), (0.0, 0.0));
    }

    #[test]
    fn still_threshold_hides_bias() {
        let c = GyroCfg {
            mode: GyroMode::Always,
            ..GyroCfg::default()
        };
        assert_eq!(
            gyro_counts(&c, [0.004, -0.006, 0.003], 0.01, true),
            (0.0, 0.0)
        );
        assert_ne!(gyro_counts(&c, [0.0, -0.02, 0.0], 0.01, true), (0.0, 0.0));
    }

    #[test]
    fn long_frames_are_capped() {
        let c = GyroCfg {
            mode: GyroMode::Always,
            ..GyroCfg::default()
        };
        let r = [0.0, -1.0, 0.0];
        let capped = gyro_counts(&c, r, 5.0, true);
        let at_cap = gyro_counts(&c, r, c.max_step, true);
        assert_eq!(capped, at_cap);
    }

    #[test]
    fn one_radian_per_second_for_one_second_is_counts_per_rad() {
        let c = GyroCfg {
            mode: GyroMode::Always,
            max_step: 1.0,
            ..GyroCfg::default()
        };
        let (dx, dy) = gyro_counts(&c, [0.0, -1.0, 0.0], 1.0, true);
        assert!((dx - c.counts_per_rad).abs() < 1e-3 && dy == 0.0);
    }

    #[test]
    fn axis_signs_and_inversion() {
        let mut c = GyroCfg {
            mode: GyroMode::Always,
            ..GyroCfg::default()
        };
        // Turn right: negative about Y, positive dx. Aim up: negative about X, negative dy.
        let (dx, dy) = gyro_counts(&c, [-0.5, -0.5, 0.0], 0.01, true);
        assert!(dx > 0.0 && dy < 0.0);
        c.invert_x = true;
        c.invert_y = true;
        let (dx, dy) = gyro_counts(&c, [-0.5, -0.5, 0.0], 0.01, true);
        assert!(dx < 0.0 && dy > 0.0);
    }

    #[test]
    fn roll_alone_does_not_move_the_view() {
        let c = GyroCfg {
            mode: GyroMode::Always,
            ..GyroCfg::default()
        };
        assert_eq!(gyro_counts(&c, [0.0, 0.0, 2.0], 0.01, true), (0.0, 0.0));
    }

    #[test]
    fn bad_data_is_ignored() {
        let c = GyroCfg {
            mode: GyroMode::Always,
            ..GyroCfg::default()
        };
        assert_eq!(
            gyro_counts(&c, [f32::NAN, 1.0, 0.0], 0.01, true),
            (0.0, 0.0)
        );
    }

    #[test]
    fn parse_modes() {
        assert_eq!(GyroMode::parse("off"), Some(GyroMode::Off));
        assert_eq!(GyroMode::parse("always"), Some(GyroMode::Always));
        assert_eq!(GyroMode::parse("zoomed"), Some(GyroMode::OnlyZoomed));
        assert_eq!(GyroMode::parse("nope"), None);
    }
}
