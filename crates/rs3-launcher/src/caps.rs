//! Captions in the game's own caps font, read from the player's install and drawn at whole-number
//! scales. The font is a set of bitmap strikes: a caption takes the one nearest its size.

use std::collections::HashMap;
use std::path::Path;

use rs3_launch::launcher::log;
use rs3_launch::setup::copy::child_ci;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use ue_package::{Font, ObjRef, Package, Rgba, read_font};

use crate::scale;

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
        // The page title is larger than every strike: it takes one at twice the scale.
        let scale = scale::font_scale(k) * if size >= 40.0 { 2 } else { 1 };
        let off = |s: &Strike| ((s.cap * scale) as f32 - wanted).abs();
        let nearest = (0..self.strikes.len())
            .min_by(|a, b| off(&self.strikes[*a]).total_cmp(&off(&self.strikes[*b])));
        let Some(i) = nearest else {
            return Image::default();
        };
        let tracking = k.round().max(1.0) as u32;
        let strike = &self.strikes[i];
        self.drawn
            .entry((text.to_owned(), i, scale, tracking))
            .or_insert_with(|| {
                let drawn = strike.font.render(text, tracking, scale);
                drawn.map_or_else(Image::default, |p| {
                    centred(&p, strike.cap * scale, strike.baseline * scale)
                })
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
        let alpha = crate::art::blur_plane(&alpha, w as usize, h as usize, 3.0 * k);
        let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
        for (p, a) in out.make_mut_slice().iter_mut().zip(alpha) {
            // Drawn twice, for a dark heart.
            let a = a * 0.92;
            *p = Rgba8Pixel::new(6, 10, 20, ((a + a * (1.0 - a)) * 255.0).round() as u8);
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

#[cfg(test)]
mod tests {
    use super::*;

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
