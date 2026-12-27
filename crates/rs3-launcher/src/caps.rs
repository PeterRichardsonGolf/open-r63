//! Captions in the game's own caps font, read from the player's install. The font is a set of bitmap
//! strikes: a caption takes the one nearest its size, pixel by pixel. One that is larger than all of
//! them is drawn from the largest.

use std::collections::HashMap;
use std::path::Path;

use rs3_launch::launcher::log;
use rs3_launch::setup::copy::child_ci;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use ue_package::{Font, ObjRef, Package, Rgba, read_font};

/// Height of the bundled sans's capitals, as a part of its size. The design's sizes are that font's.
const CAP_HEIGHT: f32 = 1409.0 / 2048.0;
/// The design's sizes were drawn a little smaller than their numbers.
pub const TYPE_FACTOR: f32 = 0.98;

/// Package, `Font` object, height of H, row under the capitals (see `docs/re/font-and-menu-art.md`).
const STRIKES: [(&str, &str, u32, u32); 12] = [
    ("R6Font.utx", "Rainbow6_12pt", 7, 9),
    ("R6Font.utx", "Rainbow6_14pt", 8, 11),
    ("R6Font.utx", "Rainbow6_15pt", 9, 12),
    ("R6Font.utx", "Rainbow6_17pt", 10, 13),
    ("R6Font.utx", "Rainbow6_22pt", 12, 17),
    ("R6HudFonts.utx", "Rainbow24", 14, 19),
    ("R6HudFonts.utx", "Rainbow30", 17, 23),
    ("R6HudFonts.utx", "Rainbow32", 20, 26),
    ("R6Font.utx", "Rainbow6_36pt", 21, 28),
    ("R6HudFonts.utx", "Rainbow36", 22, 29),
    ("R6HudFonts.utx", "Rainbow40", 25, 32),
    ("R6HudFonts.utx", "Rainbow42", 26, 34),
];

struct Strike {
    font: Font,
    cap: u32,
    baseline: u32,
}

/// The strikes found in the install.
#[derive(Default)]
pub struct Strikes(Vec<Strike>);

/// Draws captions, each once.
#[derive(Default)]
pub struct Caps {
    strikes: Vec<Strike>,
    drawn: HashMap<(String, usize, u32, u32), Image>,
}

impl Strikes {
    /// Reads the strikes of the game folder. What cannot be read is left out; with none, every
    /// caption is drawn in the bundled font.
    pub fn load(game: &Path) -> Self {
        let mut strikes = Vec::new();
        let mut packages: HashMap<&str, Option<Package>> = HashMap::new();
        for (file, name, cap, baseline) in STRIKES {
            let pkg = packages.entry(file).or_insert_with(|| {
                let path = child_ci(&child_ci(game, "textures")?, file)?;
                Package::open(&path)
                    .inspect_err(|e| log::say(format_args!("[launcher] {file}: {e}")))
                    .ok()
            });
            if let Some(font) = pkg.as_ref().and_then(|p| find_font(p, name)) {
                strikes.push(Strike {
                    font,
                    cap,
                    baseline,
                });
            }
        }
        Self(strikes)
    }
}

impl Caps {
    pub fn new(strikes: Strikes) -> Self {
        Self {
            strikes: strikes.0,
            drawn: HashMap::new(),
        }
    }

    /// The caption for a design size of `size` at `k` screen pixels per design pixel, white with
    /// the letters as alpha. The capitals are centred in the picture's height. Empty when the
    /// game's font is not there or lacks a character.
    pub fn image(&mut self, text: &str, size: f32, k: f32) -> Image {
        let wanted = size * TYPE_FACTOR * CAP_HEIGHT * k;
        let off = |s: &Strike| (s.cap as f32 - wanted).abs();
        let nearest = (0..self.strikes.len())
            .min_by(|a, b| off(&self.strikes[*a]).total_cmp(&off(&self.strikes[*b])));
        let Some(i) = nearest else {
            return Image::default();
        };
        let strike = &self.strikes[i];
        let own = strike.cap as f32;
        // A little larger is not worth the soft edges.
        let cap = if wanted > own * 1.08 {
            wanted.round() as u32
        } else {
            strike.cap
        };
        let tracking = (k * own / cap as f32).round().max(1.0) as u32;
        self.drawn
            .entry((text.to_owned(), i, cap, tracking))
            .or_insert_with(|| {
                let Some(p) = strike.font.render(text, tracking, 1) else {
                    return Image::default();
                };
                let p = trimmed(&p);
                if cap == strike.cap {
                    centred(&p, strike.cap, strike.baseline)
                } else {
                    enlarged(&p, strike.cap, strike.baseline, cap)
                }
            })
            .clone()
    }

    /// The blurred shadow of [`Self::image`], `edge` screen pixels larger on every side.
    pub fn shadow(&mut self, text: &str, size: f32, k: f32, edge: u32) -> Image {
        let Some(p) = self.image(text, size, k).to_rgba8() else {
            return Image::default();
        };
        let (w, h) = (p.width() + 2 * edge, p.height() + 2 * edge);
        if p.width() == 0 {
            return Image::default();
        }
        let mut alpha = vec![0.0; (w * h) as usize];
        for (i, c) in p.as_slice().iter().enumerate() {
            let (x, y) = (i as u32 % p.width() + edge, i as u32 / p.width() + edge);
            alpha[(y * w + x) as usize] = f32::from(c.a) / 255.0;
        }
        let alpha = crate::art::blur_plane(&alpha, w as usize, h as usize, 1.2 * k);
        let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
        for (p, a) in out.make_mut_slice().iter_mut().zip(alpha) {
            *p = Rgba8Pixel::new(6, 10, 20, (a * 0.7 * 255.0).round() as u8);
        }
        Image::from_rgba8(out)
    }
}

/// A panel's title strip, `w` screen pixels wide: the gradient, its frame above and below, and in
/// the wide panels a notch in the top edge, through which the ground shows.
pub fn strip(w: usize, k: f32, notch: bool, solid: bool) -> Image {
    let px = |v: f32| (v * k).round() as usize;
    let (h, line) = (px(30.0).max(1), px(1.0).max(1));
    // The panel's fill is under the gradient.
    let fill = [10.0, 14.0, 24.0, if solid { 248.0 } else { 196.0 } / 255.0];
    let cover: f32 = 236.0 / 255.0;
    let alpha = cover + fill[3] * (1.0 - cover);
    let (top, bottom) = ([66.0, 90.0, 116.0], [46.0, 66.0, 90.0]);
    let frame = Rgba8Pixel::new(0xE2, 0xE8, 0xEE, 255);
    let notch = (notch && w as f32 > 200.0 * k).then(|| {
        let right = w - px(16.0);
        (right - px(70.0), right, px(5.0))
    });
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w as u32, h as u32);
    for (i, p) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        // How far down the top edge is in this column.
        let edge = notch.map_or(0, |(left, right, depth)| {
            if x < left || x > right {
                0
            } else {
                depth.min(x - left).min(right - x)
            }
        });
        let on_frame = x < line || x >= w - line || y >= h - line || (y >= edge && y < edge + line);
        *p = if y < edge {
            Rgba8Pixel::new(0, 0, 0, 0)
        } else if on_frame {
            frame
        } else {
            let t = y as f32 / h as f32;
            let c = |i: usize| {
                let g: f32 = top[i] + (bottom[i] - top[i]) * t;
                ((g * cover + fill[i] * fill[3] * (1.0 - cover)) / alpha).round() as u8
            };
            Rgba8Pixel::new(c(0), c(1), c(2), (alpha * 255.0).round() as u8)
        };
    }
    Image::from_rgba8(out)
}

/// Looked up by class and name: a folder in the package may have the font's name.
fn find_font(pkg: &Package, name: &str) -> Option<Font> {
    let export = (0..pkg.exports.len())
        .map(ObjRef::Export)
        .position(|o| pkg.class_name(o) == "Font" && pkg.object_name(o) == name)?;
    read_font(pkg, export)
        .inspect_err(|e| log::say(format_args!("[launcher] {name}: {e}")))
        .ok()
}

/// `p` with empty rows added above or below, so that the middle of the capitals (`cap` rows above
/// the row `baseline`) is the middle of the picture.
fn centred(p: &Rgba, cap: u32, baseline: u32) -> Image {
    if p.w == 0 {
        return Image::default();
    }
    // In half rows.
    let middle = 2 * baseline - cap;
    let half = middle.max(2 * p.h - middle);
    let above = (half - middle) / 2;
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(p.w, half);
    let row = p.w as usize * 4;
    let at = above as usize * row;
    out.make_mut_bytes()[at..at + p.px.len()].copy_from_slice(&p.px);
    Image::from_rgba8(out)
}

/// `p` without its empty columns at the left and at the right: the ends of a caption are the ends
/// of its letters.
fn trimmed(p: &Rgba) -> Rgba {
    let used = |x: &u32| (0..p.h).any(|y| p.px[((y * p.w + x) * 4 + 3) as usize] > 8);
    let Some(first) = (0..p.w).find(used) else {
        return Rgba {
            w: 0,
            h: p.h,
            px: Vec::new(),
        };
    };
    let end = (0..p.w).rfind(used).map_or(p.w, |x| x + 1);
    let rows = p.px.chunks_exact(p.w as usize * 4);
    let part = first as usize * 4..end as usize * 4;
    Rgba {
        w: end - first,
        h: p.h,
        px: rows.flat_map(|r| r[part.clone()].iter().copied()).collect(),
    }
}

/// `p`, whose capitals are the `from` rows above the row `baseline`, with capitals `cap` rows high
/// in the middle of its height. They begin and end at whole rows, and an edge is as narrow as in
/// the strike, not wider by as much as the letters are.
fn enlarged(p: &Rgba, from: u32, baseline: u32, cap: u32) -> Image {
    if p.w == 0 {
        return Image::default();
    }
    let r = cap as f32 / from as f32;
    let above = ((baseline - from) as f32 * r).ceil() as u32;
    let below = (p.h.saturating_sub(baseline) as f32 * r).ceil() as u32;
    let edge = above.max(below);
    // Each pixel of the result: which ones of `p` it is made of, and how much of each.
    let taps = |n: u32, first: f32| -> Vec<Vec<(usize, f32)>> {
        let one = |i: u32| {
            let at = first + (i as f32 + 0.5) / r - 0.5;
            let near = at.floor() as i64 - 2..=at.floor() as i64 + 3;
            let ws: Vec<(i64, f32)> = near.map(|j| (j, lanczos(j as f32 - at))).collect();
            let sum: f32 = ws.iter().map(|w| w.1).sum();
            ws.into_iter()
                .filter_map(|(j, w)| Some((usize::try_from(j).ok()?, w / sum)))
                .collect()
        };
        (0..n).map(one).collect()
    };
    let (w, h) = ((p.w as f32 * r).ceil() as u32, cap + 2 * edge);
    let columns = taps(w, 0.0);
    let rows = taps(h, (baseline - from) as f32 - edge as f32 / r);
    let of = |x: usize, y: usize| {
        let a = p.px.get((y * p.w as usize + x) * 4 + 3);
        a.filter(|_| x < p.w as usize)
            .map_or(0.0, |a| f32::from(*a) / 255.0)
    };
    let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let px = out.make_mut_slice();
    for (y, rows) in rows.iter().enumerate() {
        for (x, columns) in columns.iter().enumerate() {
            let across = |y: usize| columns.iter().map(|(x, w)| of(*x, y) * w).sum::<f32>();
            let a: f32 = rows.iter().map(|(y, w)| across(*y) * w).sum();
            let a = ((a - 0.5) * r.max(1.0) + 0.5).clamp(0.0, 1.0);
            px[y * w as usize + x] = Rgba8Pixel::new(255, 255, 255, (a * 255.0).round() as u8);
        }
    }
    Image::from_rgba8(out)
}

/// The sharp filter, three pixels to each side.
fn lanczos(d: f32) -> f32 {
    let sinc = |x: f32| {
        let x = x * std::f32::consts::PI;
        if x.abs() < 1e-5 { 1.0 } else { x.sin() / x }
    };
    if d.abs() < 3.0 {
        sinc(d) * sinc(d / 3.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of one letter: a stem as high as the capitals, with empty columns beside it.
    fn stem() -> Rgba {
        let on = |x, y| (2..5).contains(&x) && (3..13).contains(&y);
        Rgba {
            w: 9,
            h: 17,
            px: (0..17)
                .flat_map(|y| (0..9).map(move |x| (x, y)))
                .flat_map(|(x, y)| [255, 255, 255, if on(x, y) { 255 } else { 0 }])
                .collect(),
        }
    }

    #[test]
    fn a_caption_ends_where_its_letters_end() {
        let p = trimmed(&stem());
        assert_eq!((p.w, p.h, p.px.len()), (3, 17, 3 * 17 * 4));
        assert_eq!(centred(&p, 10, 13).size().width, 3);
        // A space has no letters.
        let none = Rgba {
            w: 2,
            h: 1,
            px: vec![255, 255, 255, 0, 255, 255, 255, 0],
        };
        assert_eq!(trimmed(&none).w, 0);
        assert!(enlarged(&trimmed(&none), 1, 1, 9).to_rgba8().is_none());
    }

    #[test]
    fn a_large_caption_has_the_wanted_height_and_sharp_edges() {
        for cap in [14, 25, 40] {
            let img = enlarged(&trimmed(&stem()), 10, 13, cap).to_rgba8().unwrap();
            let (w, h) = (img.width() as usize, img.height() as usize);
            let column: Vec<u8> = (0..h).map(|y| img.as_slice()[y * w + w / 2].a).collect();
            let full = column.iter().filter(|a| **a > 250).count();
            assert!(
                full + 1 >= cap as usize - 1 && full <= cap as usize,
                "{column:?}"
            );
            let half = column.iter().filter(|a| **a >= 128).count();
            assert_eq!(half, cap as usize, "{column:?}");
            let grey = column.iter().filter(|a| (6..250).contains(*a)).count();
            assert!(grey <= 4, "{cap}: {column:?}");
            // As much air above as below.
            let first = column.iter().position(|a| *a >= 128).unwrap();
            let last = column.iter().rposition(|a| *a >= 128).unwrap();
            assert_eq!(first, h - 1 - last);
        }
    }

    #[test]
    fn the_capitals_are_in_the_middle() {
        // Six rows; the capitals are rows 1 and 2.
        let p = Rgba {
            w: 1,
            h: 6,
            px: (0..6).flat_map(|y| [255, 255, 255, y]).collect(),
        };
        let img = centred(&p, 2, 3).to_rgba8().unwrap();
        assert_eq!(img.height(), 8);
        let rows: Vec<u8> = img.as_slice().iter().map(|p| p.a).collect();
        assert_eq!(rows, [0, 0, 0, 1, 2, 3, 4, 5]);
    }

    /// The graphics card's renderer stops the program on a picture of no size.
    #[test]
    fn no_text_is_no_picture() {
        let p = Rgba {
            w: 0,
            h: 6,
            px: Vec::new(),
        };
        assert!(centred(&p, 2, 3).to_rgba8().is_none());
    }

    #[test]
    fn without_the_game_there_is_no_picture() {
        let mut caps = Caps::new(Strikes::load(Path::new("nowhere")));
        assert_eq!(caps.image("PLAY", 30.0, 1.0).size().width, 0);
    }
}
