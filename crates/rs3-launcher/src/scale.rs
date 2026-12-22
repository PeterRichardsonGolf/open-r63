//! How large everything is drawn: the design's unit, and the game font's whole-number scale.

/// The smallest window with the wide layout.
pub const WIDE_MIN_W: f32 = 1280.0;

/// Whether a window of this size gets the one-column layout: a portrait one, or one that is too
/// narrow for the wide layout.
pub fn stacked(w: f32, h: f32) -> bool {
    w < h || w < WIDE_MIN_W
}

/// The design unit: the size of one design pixel in a window of `w` by `h`. The wide layout is
/// designed at 1280x720, the one-column layout at 390x844.
pub fn unit(w: f32, h: f32) -> f32 {
    let u = if w < h {
        w / 390.0
    } else if stacked(w, h) {
        (w / 390.0).min(h / 844.0)
    } else {
        (h / 720.0).min(w / 1280.0)
    };
    u.max(0.1)
}

/// How many screen pixels one pixel of the game's bitmap font takes, for `k` screen pixels per
/// design pixel: never a fraction, 1 up to 900 rows and 2 from 1440 to 2160.
pub fn font_scale(k: f32) -> u32 {
    // The unit of a 1440-row window may come out a hair under 2.
    let k = k + 0.001;
    if k < 2.0 { 1 } else { (k / 2.0) as u32 * 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_of_each_designed_window() {
        for (w, h, u) in [
            (1280.0, 720.0, 1.0),
            (1280.0, 800.0, 1.0),
            (1920.0, 1080.0, 1.5),
            (2560.0, 1440.0, 2.0),
            (3440.0, 1440.0, 2.0),
            (3840.0, 2160.0, 3.0),
            (390.0, 844.0, 1.0),
            (1080.0, 1920.0, 1080.0 / 390.0),
        ] {
            assert_eq!(unit(w, h), u, "{w}x{h}");
        }
    }

    #[test]
    fn a_narrow_window_is_stacked_and_still_fits() {
        assert!(stacked(1000.0, 700.0) && stacked(390.0, 844.0));
        assert!(!stacked(1280.0, 720.0));
        assert!(unit(1000.0, 700.0) * 844.0 <= 700.0);
    }

    #[test]
    fn the_game_font_is_scaled_by_whole_numbers() {
        for (rows, scale) in [
            (720, 1),
            (900, 1),
            (1080, 1),
            (1439, 1),
            (1440, 2),
            (2160, 2),
        ] {
            assert_eq!(font_scale(rows as f32 / 720.0), scale, "{rows}");
        }
        assert_eq!(font_scale(0.4), 1);
    }
}
