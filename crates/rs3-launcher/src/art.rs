//! The grounds and the emblem, made from the menu pictures of the player's own install. Nothing
//! of the game is in this program. The pictures have the logo, the emblem and the publishers'
//! marks painted on them, so the ground is filled in where those are, and the logo and the emblem
//! are cut out. See `docs/re/font-and-menu-art.md` for where they are.

use std::ops::Range;
use std::path::Path;

use rs3_launch::launcher::log;
use rs3_launch::setup::copy::child_ci;
use slint::{Image, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};
use ue_package::{Rgba, read_tga};

/// The pictures without their screen border.
const W: usize = 634;
const H: usize = 474;
const BORDER: usize = 3;

/// Columns of the logo, and the rows of the red band behind it.
const LOGO: (usize, usize) = (323, 607);
const BAND: (usize, usize) = (16, 116);
/// Rows above which the ground is the band's stripes.
const BAND_END: usize = 118;
const EMBLEM: (usize, usize) = (173, 169);
const EMBLEM_HALF: usize = 168;
/// Radius of the round picture inside the emblem's ring.
const EMBLEM_INNER: f32 = 104.0;
/// The publishers' marks at the bottom: left, top, right, bottom.
const MARKS: [(usize, usize, usize, usize); 2] = [(247, 415, 397, 470), (0, 395, 48, 474)];
/// Rows of the stripes on top of the options screen, with the white line that ends them.
const HEADER: usize = 45;

/// The main menu's picture that is asked for first; any other does as well.
const MENUS: [&str; 6] = [
    "Main_menu_04.tga",
    "Main_menu_01.tga",
    "Main_menu_02.tga",
    "Main_menu_03.tga",
    "Main_menu_05.tga",
    "Main_menu_06.tga",
];

/// A picture to calculate with: red, green, blue and alpha, 0 to 255.
#[derive(Clone)]
struct Pic {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Pic {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![[0.0; 4]; w * h],
        }
    }

    fn at(&self, x: usize, y: usize) -> [f32; 4] {
        self.px[y * self.w + x]
    }

    fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Self {
        let row = |y: usize| self.px[y * self.w + x..][..w].iter().copied();
        Self {
            w,
            h,
            px: (y..y + h).flat_map(row).collect(),
        }
    }

    /// Scaled to `w` by `h`: smoothly up, and with every pixel counted down.
    fn resized(&self, w: usize, h: usize, filter: Filter) -> Self {
        let columns = weights(self.w, w, filter);
        let rows = weights(self.h, h, filter);
        let mut wide = Self::new(w, self.h);
        for y in 0..self.h {
            let from = &self.px[y * self.w..][..self.w];
            for (to, (first, ws)) in wide.px[y * w..][..w].iter_mut().zip(&columns) {
                *to = blend(ws, |i| from[first + i]);
            }
        }
        let mut out = Self::new(w, h);
        for (y, (first, ws)) in rows.iter().enumerate() {
            for x in 0..w {
                out.px[y * w + x] = blend(ws, |i| wide.at(x, first + i));
            }
        }
        out
    }

    /// A Gaussian blur.
    fn blurred(&self, sigma: f32) -> Self {
        let mut out = self.clone();
        for c in 0..4 {
            let plane: Vec<f32> = self.px.iter().map(|p| p[c]).collect();
            let plane = blur_plane(&plane, self.w, self.h, sigma);
            out.px.iter_mut().zip(plane).for_each(|(p, v)| p[c] = v);
        }
        out
    }

    /// Draws `top` with its left upper corner at `x`, `y`; `cover` times its alpha is how much of
    /// a pixel it covers. What is outside is left out.
    fn draw(&mut self, top: &Pic, x: isize, y: isize, cover: impl Fn(usize, usize) -> f32) {
        for ty in 0..top.h {
            for tx in 0..top.w {
                let (px, py) = (x + tx as isize, y + ty as isize);
                if px < 0 || py < 0 || px as usize >= self.w || py as usize >= self.h {
                    continue;
                }
                let c = top.at(tx, ty);
                self.mix(px as usize, py as usize, c, c[3] / 255.0 * cover(tx, ty));
            }
        }
    }

    fn mix(&mut self, x: usize, y: usize, c: [f32; 4], a: f32) {
        let p = &mut self.px[y * self.w + x];
        for i in 0..3 {
            p[i] += (c[i] - p[i]) * a;
        }
    }

    fn rgb(&self) -> Image {
        let mut out = SharedPixelBuffer::<Rgb8Pixel>::new(self.w as u32, self.h as u32);
        for (to, p) in out.make_mut_slice().iter_mut().zip(&self.px) {
            let [r, g, b, _] = p.map(|v| (v + 0.5) as u8);
            *to = Rgb8Pixel { r, g, b };
        }
        Image::from_rgb8(out)
    }

    fn rgba(&self) -> Image {
        let mut out = SharedPixelBuffer::<Rgba8Pixel>::new(self.w as u32, self.h as u32);
        for (to, p) in out.make_mut_slice().iter_mut().zip(&self.px) {
            let [r, g, b, a] = p.map(|v| (v + 0.5) as u8);
            *to = Rgba8Pixel { r, g, b, a };
        }
        Image::from_rgba8(out)
    }
}

/// A Gaussian blur of `w` by `h` values; the ones at the edges count for those beyond.
pub(crate) fn blur_plane(from: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil() as isize;
    let mut ws: Vec<f32> = (-r..=r)
        .map(|d| (-((d * d) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = ws.iter().sum();
    ws.iter_mut().for_each(|w| *w /= sum);
    let clamp = |i: usize, d: usize, n: usize| {
        (i as isize + d as isize - r).clamp(0, n as isize - 1) as usize
    };
    let mean =
        |at: &dyn Fn(usize) -> f32| ws.iter().enumerate().map(|(d, w)| at(d) * w).sum::<f32>();
    let wide: Vec<f32> = (0..w * h)
        .map(|i| mean(&|d| from[i / w * w + clamp(i % w, d, w)]))
        .collect();
    (0..w * h)
        .map(|i| mean(&|d| wide[clamp(i / w, d, h) * w + i % w]))
        .collect()
}

fn blend(ws: &[f32], at: impl Fn(usize) -> [f32; 4]) -> [f32; 4] {
    let mut sum = [0.0; 4];
    for (i, w) in ws.iter().enumerate() {
        let p = at(i);
        for c in 0..4 {
            sum[c] += p[c] * w;
        }
    }
    sum.map(|v| v.clamp(0.0, 255.0))
}

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    /// For grounds, which have no edges.
    Linear,
    /// Keeps the logo's and the emblem's edges.
    Sharp,
}

/// For each of `to` pixels: the first of the `from` pixels it is made of, and their weights.
fn weights(from: usize, to: usize, filter: Filter) -> Vec<(usize, Vec<f32>)> {
    let step = from as f32 / to as f32;
    let widen = step.max(1.0);
    let reach = widen * if filter == Filter::Sharp { 3.0 } else { 1.0 };
    let weight = |d: f32| {
        let sinc = |x: f32| {
            let x = x * std::f32::consts::PI;
            if x.abs() < 1e-5 { 1.0 } else { x.sin() / x }
        };
        match filter {
            Filter::Linear => (1.0 - d.abs()).max(0.0),
            Filter::Sharp if d.abs() < 3.0 => sinc(d) * sinc(d / 3.0),
            Filter::Sharp => 0.0,
        }
    };
    (0..to)
        .map(|i| {
            let middle = (i as f32 + 0.5) * step;
            let first = (middle - reach).floor().max(0.0) as usize;
            let last = ((middle + reach).ceil() as usize).min(from);
            let mut ws: Vec<f32> = (first..last)
                .map(|j| weight((j as f32 + 0.5 - middle) / widen))
                .collect();
            let sum: f32 = ws.iter().sum();
            ws.iter_mut().for_each(|w| *w /= sum);
            (first, ws)
        })
        .collect()
}

/// Replaces the columns `x` of the rows above `rows` with a fade from the mean of the columns
/// `left` to that of the columns `right`.
fn fade_across(p: &mut Pic, x: Range<usize>, rows: usize, left: Range<usize>, right: Range<usize>) {
    for y in 0..rows {
        let mean = |r: &Range<usize>| {
            blend(&vec![1.0 / r.len() as f32; r.len()], |i| {
                p.at(r.start + i, y)
            })
        };
        let (l, r) = (mean(&left), mean(&right));
        let last = (x.len() - 1).max(1) as f32;
        for (i, x) in x.clone().enumerate() {
            let t = i as f32 / last;
            p.px[y * p.w + x] = between(l, r, t);
        }
    }
}

/// Replaces the rows `rows` with a fade from the row above them to the row below.
fn fade_down(p: &mut Pic, rows: Range<usize>) {
    for x in 0..p.w {
        let (a, b) = (p.at(x, rows.start - 1), p.at(x, rows.end));
        for y in rows.clone() {
            let t = (y + 1 - rows.start) as f32 / (rows.len() + 1) as f32;
            p.px[y * p.w + x] = between(a, b, t);
        }
    }
}

fn between(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

/// Fills the pixels that are not `known` from the known ones around them: from a picture of half
/// the size, which is filled the same way.
fn fill(p: &Pic, known: &[f32]) -> Pic {
    if known.iter().all(|k| *k > 0.5) {
        return p.clone();
    }
    let (w, h) = (p.w.div_ceil(2), p.h.div_ceil(2));
    let mut half = Pic::new(w, h);
    let mut half_known = vec![0.0; w * h];
    let mut mean = [0.0; 4];
    let mut any = 0.0;
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut n) = ([0.0; 4], 0.0);
            for (px, py) in [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (2 * x + a, 2 * y + b)) {
                if px < p.w && py < p.h && known[py * p.w + px] > 0.5 {
                    let c = p.at(px, py);
                    (0..4).for_each(|i| sum[i] += c[i]);
                    n += 1.0;
                }
            }
            if n > 0.0 {
                half.px[y * w + x] = sum.map(|v| v / n);
                half_known[y * w + x] = 1.0;
                (0..4).for_each(|i| mean[i] += sum[i]);
                any += n;
            }
        }
    }
    let half = if w <= 2 || h <= 2 {
        let mean = mean.map(|v| v / f32::max(any, 1.0));
        half.px.iter_mut().zip(&half_known).for_each(|(p, k)| {
            if *k < 0.5 {
                *p = mean;
            }
        });
        half
    } else {
        fill(&half, &half_known)
    };
    let mut out = half.resized(p.w, p.h, Filter::Linear);
    for (to, (from, k)) in out.px.iter_mut().zip(p.px.iter().zip(known)) {
        if *k > 0.5 {
            *to = *from;
        }
    }
    out
}

/// Which ground a screen is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// The menu's ground with the red band and the logo.
    Home,
    /// The menu's ground with the stripes of the options screen.
    Page,
    /// Flat steel, for setup and for an install whose pictures cannot be read.
    Neutral,
}

/// The parts of the game's menu, ready to be drawn at any size.
pub struct Art {
    ground: Pic,
    band: Pic,
    logo: Pic,
    emblem: Pic,
    header: Option<Pic>,
}

impl Art {
    /// Reads the menu's pictures of the game folder. `None` when there are none.
    pub fn load(game: &Path) -> Option<Self> {
        let folder = child_ci(game, "backgrounds")?;
        let menu = MENUS
            .iter()
            .find_map(|name| picture(&child_ci(&folder, name)?))?;
        let header = child_ci(&folder, "Option")
            .and_then(|d| picture(&child_ci(&d, "Option_BG.tga")?))
            .map(|p| p.crop(0, 0, W, HEADER));

        // The logo off the band, then the emblem and the marks off the ground.
        let mut g = menu.clone();
        fade_across(&mut g, 7..300, BAND_END, 0..6, 300..320);
        fade_across(&mut g, 321..609, BAND_END, 300..320, 609..630);
        let mut known = vec![1.0; W * H];
        let (cx, cy) = EMBLEM;
        let far = |x: usize, y: usize| (x as f32 - cx as f32).hypot(y as f32 - cy as f32);
        for y in BAND_END..H {
            for x in 0..W {
                let mark = MARKS
                    .iter()
                    .any(|&(l, t, r, b)| (l..=r).contains(&x) && (t..=b).contains(&y));
                if far(x, y) <= 166.0 || mark {
                    known[y * W + x] = 0.0;
                }
            }
        }
        let filled = fill(&g, &known);
        let band = filled.crop(0, BAND.0, W, BAND.1 - BAND.0);
        let logo = menu.crop(LOGO.0, BAND.0, LOGO.1 - LOGO.0, BAND.1 - BAND.0);

        let side = 2 * EMBLEM_HALF;
        let (left, top) = (cx - EMBLEM_HALF, cy - EMBLEM_HALF);
        let mut emblem = menu.crop(left, top, side, side);
        let behind = filled.crop(left, top, side, side);
        let mut cover = Pic::new(side, side);
        let r = |i: usize| far(left + i % side, top + i / side);
        for (i, c) in cover.px.iter_mut().enumerate() {
            let (p, q) = (emblem.px[i], behind.px[i]);
            let off: f32 = (0..3).map(|c| (p[c] - q[c]).abs()).sum();
            c[3] = match r(i) {
                r if r <= EMBLEM_INNER => 255.0,
                r if r >= 166.0 => 0.0,
                _ => ((off - 10.0) * 4.0).clamp(0.0, 255.0),
            };
        }
        let cover = cover.blurred(0.7);
        for (i, p) in emblem.px.iter_mut().enumerate() {
            if r(i) > EMBLEM_INNER {
                // The ring is silver; the red band shines through its glow, so its colour goes.
                let grey = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
                *p = [grey, grey, grey, cover.px[i][3]];
            }
        }

        let mut ground = filled;
        fade_down(&mut ground, 18..115);
        Some(Self {
            ground: ground.blurred(1.3),
            band,
            logo,
            emblem,
            header,
        })
    }

    /// The whole ground of a window of `w` by `h` screen pixels, at `k` of them per design pixel.
    pub fn ground(&self, kind: Ground, w: usize, h: usize, k: f32, stacked: bool) -> Image {
        if kind == Ground::Neutral {
            return neutral(w, h);
        }
        let s = h as f32 / H as f32;
        let mut out = self.map(w, h, s);
        grid(&mut out, s);
        frame(&mut out, s, [120.0, 132.0, 152.0, 255.0]);
        match (&self.header, kind) {
            (Some(header), Ground::Page) => {
                let strip = header.resized(px(W as f32 * s), px(HEADER as f32 * s), Filter::Sharp);
                let strip = widened(&strip, w);
                out.draw(&strip, 0, 0, |_, _| 1.0);
            }
            (None, Ground::Page) => {}
            _ => self.lockup(&mut out, k, stacked),
        }
        out.rgb()
    }

    /// The map, over the whole height and at the right edge, mirrored where the window is wider.
    fn map(&self, w: usize, h: usize, s: f32) -> Pic {
        let g = self.ground.resized(px(W as f32 * s), h, Filter::Linear);
        if g.w >= w {
            g.crop(g.w - w, 0, w, h)
        } else {
            widened(&g, w)
        }
    }

    /// The red band over the whole width, and the logo on it.
    fn lockup(&self, out: &mut Pic, k: f32, stacked: bool) {
        let (scale, top) = if stacked {
            (0.8 * k, 8.0)
        } else {
            (0.96 * k, 12.0)
        };
        let y = px(top * k) as isize;
        let h = px(self.band.h as f32 * scale).max(1);
        let soft = |edge: f32| px(edge * scale).max(2);
        let fade = |i: usize, n: usize, edge: usize| {
            ((i.min(n - 1 - i) + 1) as f32 / (edge + 1) as f32).min(1.0)
        };
        let band = self.band.resized(out.w, h, Filter::Sharp);
        out.draw(&band, 0, y, |_, y| fade(y, h, soft(6.0)));
        let w = px(self.logo.w as f32 * scale).max(1);
        let logo = self.logo.resized(w, h, Filter::Sharp);
        let x = if stacked {
            (out.w as f32 - w as f32) / 2.0
        } else {
            out.w as f32 - 40.0 * k - w as f32
        };
        out.draw(&logo, x.round() as isize, y, |x, _| fade(x, w, soft(22.0)));
    }

    /// The emblem on nothing, `side` screen pixels wide and high.
    pub fn emblem(&self, side: usize) -> Image {
        self.emblem
            .resized(side.max(1), side.max(1), Filter::Sharp)
            .rgba()
    }
}

fn px(v: f32) -> usize {
    v.round() as usize
}

/// One menu picture without its border; `None` when it is not one.
fn picture(path: &Path) -> Option<Pic> {
    let bytes = std::fs::read(path).ok()?;
    let p: Rgba = read_tga(&bytes)
        .inspect_err(|e| log::say(format_args!("[launcher] {}: {e}", path.display())))
        .ok()?;
    let (w, h) = (p.w as usize, p.h as usize);
    (w == W + 2 * BORDER && h == H + 2 * BORDER).then(|| {
        let px = p.px.as_chunks::<4>().0.iter();
        Pic {
            w,
            h,
            px: px
                .map(|c| [c[0].into(), c[1].into(), c[2].into(), 255.0])
                .collect(),
        }
        .crop(BORDER, BORDER, W, H)
    })
}

/// `p` in the middle of a picture `w` wide, with mirrored copies beside it.
fn widened(p: &Pic, w: usize) -> Pic {
    let mut out = Pic::new(w, p.h);
    let first = (w as isize - p.w as isize) / 2;
    for x in 0..w {
        let at = x as isize - first;
        let (copy, i) = (
            at.div_euclid(p.w as isize),
            at.rem_euclid(p.w as isize) as usize,
        );
        let i = if copy % 2 == 0 { i } else { p.w - 1 - i };
        for y in 0..p.h {
            out.px[y * w + x] = p.at(i, y);
        }
    }
    out
}

/// The menu's grid, drawn again at screen pixels: a line every 8 pixels of the menu's picture,
/// every fourth one stronger.
fn grid(p: &mut Pic, s: f32) {
    let white = [255.0; 4];
    for (n, a) in (0..).map(|n| (n, if n % 4 == 0 { 20.0 } else { 9.0 } / 255.0)) {
        let at = px(n as f32 * 8.0 * s);
        if at >= p.w.max(p.h) {
            break;
        }
        let thick = if n % 4 == 0 && s >= 2.5 { 2 } else { 1 };
        for i in at..at + thick {
            if i < p.w {
                (0..p.h).for_each(|y| p.mix(i, y, white, a));
            }
            if i < p.h {
                (0..p.w).for_each(|x| p.mix(x, i, white, a));
            }
        }
    }
}

/// The thin line along the window's edge.
fn frame(p: &mut Pic, s: f32, colour: [f32; 4]) {
    let b = px(0.7 * s).max(1);
    if p.w <= 2 * b || p.h <= 2 * b {
        return;
    }
    let (right, bottom) = (p.w - 1 - b, p.h - 1 - b);
    for x in b..=right {
        p.mix(x, b, colour, 1.0);
        p.mix(x, bottom, colour, 1.0);
    }
    for y in b..=bottom {
        p.mix(b, y, colour, 1.0);
        p.mix(right, y, colour, 1.0);
    }
}

/// The ground without the game: steel, lit from the top right.
pub fn neutral(w: usize, h: usize) -> Image {
    let mut out = Pic::new(w, h);
    let (top, bottom, light) = ([30.0, 38.0, 56.0], [15.0, 19.0, 31.0], [44.0, 54.0, 74.0]);
    for y in 0..h {
        let t = y as f32 / h.max(2) as f32;
        let dy = y as f32 / (0.8 * h as f32);
        for x in 0..w {
            let dx = (x as f32 - 0.95 * w as f32) / (0.7 * w as f32);
            let lit = (1.0 - dx.hypot(dy)).max(0.0) * 0.45;
            let c: [f32; 3] = std::array::from_fn(|c| {
                let steel = top[c] + (bottom[c] - top[c]) * t;
                steel + (light[c] - steel) * lit
            });
            out.px[y * w + x] = [c[0], c[1], c[2], 255.0];
        }
    }
    frame(&mut out, h as f32 / H as f32, [96.0, 110.0, 132.0, 255.0]);
    out.rgb()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fill_takes_the_colours_around_the_hole() {
        let mut p = Pic::new(32, 32);
        p.px.fill([80.0, 90.0, 100.0, 255.0]);
        let mut known = vec![1.0; 32 * 32];
        for i in (10..20).flat_map(|y| (8..25).map(move |x| y * 32 + x)) {
            p.px[i] = [255.0, 0.0, 0.0, 255.0];
            known[i] = 0.0;
        }
        for c in fill(&p, &known).px {
            assert!(
                (c[0] - 80.0).abs() < 0.1 && (c[2] - 100.0).abs() < 0.1,
                "{c:?}"
            );
        }
    }

    #[test]
    fn resizing_keeps_a_flat_colour_and_the_order() {
        let mut p = Pic::new(8, 4);
        p.px.fill([10.0, 20.0, 30.0, 255.0]);
        p.px[0] = [250.0, 20.0, 30.0, 255.0];
        for filter in [Filter::Linear, Filter::Sharp] {
            for (w, h) in [(3, 2), (8, 4), (21, 9)] {
                let r = p.resized(w, h, filter);
                assert!((r.at(w - 1, h - 1)[1] - 20.0).abs() < 0.1);
                assert!(r.at(0, 0)[0] > r.at(w - 1, 0)[0] + 20.0);
            }
        }
    }

    #[test]
    fn a_wide_window_gets_mirrored_sides() {
        let mut p = Pic::new(4, 1);
        (0..4).for_each(|i| p.px[i] = [i as f32; 4]);
        let row: Vec<f32> = widened(&p, 10).px.iter().map(|c| c[0]).collect();
        assert_eq!(row, [2.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 2.0, 1.0]);
    }
}
