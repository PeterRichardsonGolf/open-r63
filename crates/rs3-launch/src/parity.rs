//! Screenshot parity against the oracle.

use d3d8::{Image, Rect};

/// How far apart two screenshots are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parity {
    /// Mean absolute difference per RGB channel (0..=255).
    pub mae: f64,
    /// Fraction of pixels with some channel more than 48 apart.
    pub frac_over_48: f64,
}

impl Parity {
    /// Small, spread-out errors (x87-as-f64 rounding, filtering, JPEG) pass; a wrong texture,
    /// layout or missing element moves more than 2% of the pixels by a lot.
    pub fn passes(&self) -> bool {
        self.mae <= 6.0 && self.frac_over_48 <= 0.02
    }
}

/// Compares RGB (alpha ignored); different sizes are as far apart as possible.
pub fn parity(a: &Image, b: &Image) -> Parity {
    parity_excluding(a, b, &[])
}

/// As [`parity`], over the pixels outside `skip` (content that differs by design, such as a
/// picture the game chooses at random).
pub fn parity_excluding(a: &Image, b: &Image, skip: &[Rect]) -> Parity {
    if (a.w, a.h) != (b.w, b.h) || a.rgba.is_empty() {
        return Parity {
            mae: 255.0,
            frac_over_48: 1.0,
        };
    }
    let inside = |x: u32, y: u32| {
        skip.iter()
            .any(|r| (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y))
    };
    let (mut sum, mut over, mut n) = (0u64, 0u64, 0u64);
    for (i, (p, q)) in a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0)
        .enumerate()
    {
        let (x, y) = (i as u32 % a.w, i as u32 / a.w);
        if inside(x, y) {
            continue;
        }
        n += 1;
        let d = [0, 1, 2].map(|c| p[c].abs_diff(q[c]));
        sum += d.iter().map(|&x| u64::from(x)).sum::<u64>();
        if d.iter().any(|&x| x > 48) {
            over += 1;
        }
    }
    let n = n.max(1) as f64;
    Parity {
        mae: sum as f64 / (3.0 * n),
        frac_over_48: over as f64 / n,
    }
}
