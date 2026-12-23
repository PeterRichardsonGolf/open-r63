//! The small FPS counter at the top right, under the player's team block (`fps_counter`,
//! Shift+F10): `118 FPS   8.5 ms`. Drawn by the host over the finished image in the window, so
//! screenshots and marks don't include it.

use std::time::Duration;

use super::frames::FrameLog;
use crate::Image;
use crate::hudwide::rules::{DESIGN_H, DESIGN_W, View};

/// The glyphs, drawn once and large by `tools/gen-counter-glyphs.py` (the layout is described
/// there) from Noto Sans Regular: SIL Open Font License 1.1, see `NotoSans-LICENSE.txt`.
static GLYPHS: &[u8] = include_bytes!("counter-glyphs.bin");

/// The numbers are the mean over this long and change this often.
const PERIOD: Duration = Duration::from_millis(500);
/// A longer frame is a load or a stop, not a frame rate: the last numbers stay.
const STALL: Duration = Duration::from_secs(1);
/// How soon to look again while there is no half second of frames yet.
const RETRY: Duration = Duration::from_millis(50);

/// The place and the size at 1080 lines, where the HUD draws a design unit 1.8 pixels large: the
/// middle of the usual text ([`USUAL`]) from the right edge, its baseline from the top (a line
/// that starts at 74), the height of its capitals.
const UNIT: f32 = 1.8;
const RIGHT: f32 = 136.0 / UNIT;
const BASELINE: f32 = 93.0 / UNIT;
const CAP: f32 = 12.14;
/// The smallest capitals that can still be read, in pixels.
const MIN_CAP: u32 = 7;

/// A text of the usual length, which is centred. Other texts keep the word FPS where this one has
/// it, so a digit more or less moves no other letter.
const USUAL: &str = "118 FPS   8.5 ms";

const TEXT: f32 = 225.0;
const SHADOW_ALPHA: f32 = 0.85;

/// Where the counter goes: the sizes it depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// The game's back buffer, which holds the HUD.
    pub back: (u32, u32),
    /// The host window; the back buffer is scaled into it, centred.
    pub host: (u32, u32),
    /// `hud_scale` and `hud_max_aspect` of the widescreen HUD; `None` with the game's stock HUD.
    pub wide: Option<(f32, f32)>,
}

/// The counter's place in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    /// The middle of the usual text.
    pub x: f32,
    /// The line the letters stand on.
    pub baseline: f32,
    /// The size against 1080 lines.
    pub scale: f32,
}

/// The counter's place: held to the right edge of the HUD's area as the team block above it is.
pub fn spot(s: &Screen) -> Spot {
    let (w, h) = (s.back.0.max(1) as f32, s.back.1.max(1) as f32);
    let (x, y, unit) = match s.wide {
        Some((hud_scale, max_aspect)) => {
            let v = View {
                w,
                h,
                hud_scale,
                max_aspect,
            };
            let (left, width) = v.area();
            let u = v.uniform();
            (left + width - RIGHT * u, BASELINE * u, u)
        }
        // The stock HUD stretches its places over the screen; the letters keep their shape.
        None => {
            let (sx, sy) = (w / DESIGN_W, h / DESIGN_H);
            (w - RIGHT * sx, BASELINE * sy, sx.min(sy))
        }
    };
    let (vx, vy, vw, _) = win_api::window::fit_rect(s.back, s.host);
    let k = vw as f32 / w;
    Spot {
        x: vx as f32 + x * k,
        baseline: vy as f32 + y * k,
        scale: unit * k / UNIT,
    }
}

/// The counter's text for a mean frame time (above zero).
pub fn text(mean: Duration) -> String {
    let ms = mean.as_secs_f64() * 1000.0;
    format!("{:.0} FPS   {ms:.1} ms", 1000.0 / ms)
}

/// One glyph of [`GLYPHS`].
struct Glyph {
    width: usize,
    advance: f32,
    pixels: &'static [u8],
}

/// The size of the capitals in [`GLYPHS`] and the margin above and below them.
fn atlas_sizes() -> (f32, f32) {
    (f32::from(GLYPHS[0]), f32::from(GLYPHS[1]))
}

/// The glyph of `c` (`None` for a character the counter never writes).
fn glyph(c: char) -> Option<Glyph> {
    let (rows, count) = (usize::from(GLYPHS[2]), usize::from(GLYPHS[3]));
    let mut at = 4 + 4 * count;
    for g in GLYPHS[4..at].as_chunks::<4>().0 {
        let width = usize::from(g[1]);
        if char::from(g[0]) == c {
            let advance = f32::from(u16::from_le_bytes([g[2], g[3]])) / 64.0;
            return Some(Glyph {
                width,
                advance,
                pixels: &GLYPHS[at..at + width * rows],
            });
        }
        at += width * rows;
    }
    None
}

/// The mean coverage, 0 to 1, of the glyph over the rectangle `x0..x1`, `y0..y1` of its pixels.
fn coverage(g: &Glyph, (x0, x1): (f32, f32), (y0, y1): (f32, f32)) -> f32 {
    let rows = g.pixels.len() / g.width.max(1);
    // How much of pixel `i` lies between `a` and `b`.
    let part = |i: usize, a: f32, b: f32| (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
    let mut sum = 0.0;
    for y in y0.max(0.0) as usize..(y1.max(0.0).ceil() as usize).min(rows) {
        let mut line = 0.0;
        for x in x0.max(0.0) as usize..(x1.max(0.0).ceil() as usize).min(g.width) {
            line += part(x, x0, x1) * f32::from(g.pixels[y * g.width + x]);
        }
        sum += line * part(y, y0, y1);
    }
    sum / (255.0 * (x1 - x0) * (y1 - y0))
}

/// The height of the capitals at `scale`, in pixels.
fn cap_at(scale: f32) -> u32 {
    ((CAP * scale).round() as u32).max(MIN_CAP)
}

/// The shadow's distance from its letter at `scale`, in pixels.
fn shadow_at(scale: f32) -> usize {
    (scale.round() as usize).max(1)
}

/// How far the pen goes over `text` at `scale`, in pixels.
fn width_at(text: &str, scale: f32) -> usize {
    let k = cap_at(scale) as f32 / atlas_sizes().0;
    text.chars().filter_map(glyph).map(|g| step(&g, k)).sum()
}

/// How far the pen goes over one glyph drawn `k` times its size.
fn step(g: &Glyph, k: f32) -> usize {
    (g.advance * k).round() as usize
}

/// `text` as light letters with a dark shadow on a transparent image, and the row its baseline is
/// on. `scale` is the size against 1080 lines. The capitals are a whole number of pixels high and
/// every letter starts on a whole pixel, so equal letters look equal and the lines are sharp.
pub fn render(text: &str, scale: f32) -> (Image, u32) {
    let (atlas_cap, atlas_margin) = atlas_sizes();
    let cap = cap_at(scale);
    let k = cap as f32 / atlas_cap;
    // Below the size at 1080 lines a stem is thinner than a pixel: its coverage is raised, or it
    // would fade into the image.
    let strength = (cap as f32 / CAP).clamp(0.6, 1.0);
    let shadow = shadow_at(scale);
    let margin = (atlas_margin * k).ceil() as usize;
    let glyphs: Vec<Glyph> = text.chars().filter_map(glyph).collect();
    let w = glyphs.iter().map(|g| step(g, k)).sum::<usize>() + shadow;
    let h = cap as usize + 2 * margin + shadow;
    let mut cover = vec![0.0f32; w * h];
    let mut pen = 0;
    for g in &glyphs {
        for y in 0..h - shadow {
            let top = atlas_margin + (y as f32 - margin as f32) / k;
            for x in 0..((g.width as f32 * k).ceil() as usize).min(w - pen) {
                let c = coverage(g, (x as f32 / k, (x + 1) as f32 / k), (top, top + 1.0 / k));
                let at = &mut cover[y * w + pen + x];
                *at = at.max(c.powf(strength));
            }
        }
        pen += step(g, k);
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let letter = cover[y * w + x];
            let under = if x >= shadow && y >= shadow {
                cover[(y - shadow) * w + x - shadow]
            } else {
                0.0
            };
            // The letter over the black shadow, with straight alpha.
            let a = letter + under * SHADOW_ALPHA * (1.0 - letter);
            let grey = if a > 0.0 {
                (TEXT * letter / a).round() as u8
            } else {
                0
            };
            rgba.extend_from_slice(&[grey, grey, grey, (a * 255.0).round() as u8]);
        }
    }
    (
        Image {
            w: w as u32,
            h: h as u32,
            rgba,
        },
        cap + margin as u32,
    )
}

/// The image to show and its top-left corner in the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub img: Image,
    pub x: u32,
    pub y: u32,
}

impl Shown {
    /// `text` at its place in the window.
    pub fn new(text: &str, screen: &Screen) -> Self {
        let at = spot(screen);
        let (img, baseline) = render(text, at.scale);
        // The left end of the number of frames.
        let number = |t: &str| width_at(t.split(' ').next().unwrap_or_default(), at.scale) as f32;
        let usual = (width_at(USUAL, at.scale) + shadow_at(at.scale)) as f32;
        let x = (at.x - usual / 2.0).round() + number(USUAL) - number(text);
        let y = (at.baseline.round() as u32).saturating_sub(baseline);
        Self {
            img,
            x: x.max(0.0) as u32,
            y,
        }
    }
}

/// The counter: whether it is on, and what it shows.
#[derive(Debug, Default)]
pub struct FpsCounter {
    on: bool,
    /// When the numbers are due next (`None`: now).
    due: Option<Duration>,
    /// Empty until there is half a second of frames.
    text: String,
    /// What the shown image was made for (`None`: a new one is needed).
    made_for: Option<Screen>,
}

impl FpsCounter {
    pub fn new(on: bool) -> Self {
        Self {
            on,
            ..Self::default()
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Shows or hides it; whether it is on now. When it went off, clear the panel.
    pub fn toggle(&mut self) -> bool {
        *self = Self::new(!self.on);
        self.on
    }

    /// After each frame, which ended at `now` and is the last one in `log`: a new image when the
    /// text or the window changed.
    pub fn frame(
        &mut self,
        now: Duration,
        log: &FrameLog,
        minimized: bool,
        screen: Screen,
    ) -> Option<Shown> {
        if !self.on {
            return None;
        }
        if minimized {
            // Nobody sees it, and these frames say nothing about the ones shown afterwards.
            self.due = Some(now + PERIOD);
            return None;
        }
        if self.due.is_none_or(|t| now >= t) {
            let mean = log.mean_over(PERIOD, STALL);
            self.due = Some(now + if mean.is_some() { PERIOD } else { RETRY });
            if let Some(new) = mean.map(text).filter(|t| *t != self.text) {
                self.text = new;
                self.made_for = None;
            }
        }
        if self.text.is_empty() || self.made_for == Some(screen) {
            return None;
        }
        self.made_for = Some(screen);
        Some(Shown::new(&self.text, &screen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::frames::Phases;

    const WIDE: Option<(f32, f32)> = Some((1.0, 1.778));

    fn screen(w: u32, h: u32, wide: Option<(f32, f32)>) -> Screen {
        Screen {
            back: (w, h),
            host: (w, h),
            wide,
        }
    }

    fn near(s: Spot, x: f32, baseline: f32, scale: f32) {
        let ok = (s.x - x).abs() < 0.6
            && (s.baseline - baseline).abs() < 0.6
            && (s.scale - scale).abs() < 0.01;
        assert!(ok, "{s:?}, wanted x {x} baseline {baseline} scale {scale}");
    }

    #[test]
    fn the_text_has_whole_fps_and_the_frame_time_of_the_same_mean() {
        let t = |us| text(Duration::from_micros(us));
        assert_eq!(t(8_474), "118 FPS   8.5 ms");
        assert_eq!(t(16_667), "60 FPS   16.7 ms");
        assert_eq!(t(1_000), "1000 FPS   1.0 ms");
        assert_eq!(t(400), "2500 FPS   0.4 ms");
        assert_eq!(t(700_000), "1 FPS   700.0 ms");
    }

    #[test]
    fn it_sits_under_the_team_block_at_every_window_size() {
        near(spot(&screen(1920, 1080, WIDE)), 1784.0, 93.0, 1.0);
        near(spot(&screen(1024, 768, WIDE)), 1024.0 - 96.7, 66.1, 0.711);
        near(spot(&screen(800, 600, WIDE)), 800.0 - 75.6, 51.7, 0.556);
        near(spot(&screen(3840, 2160, WIDE)), 3568.0, 186.0, 2.0);
        // Ultra wide: the HUD stays in the 16:9 middle, or spreads to the edges when asked to.
        near(
            spot(&screen(3440, 1440, WIDE)),
            3000.2 - 181.3,
            124.0,
            1.333,
        );
        near(
            spot(&screen(3440, 1440, Some((1.0, 0.0)))),
            3440.0 - 181.3,
            124.0,
            1.333,
        );
    }

    #[test]
    fn it_follows_the_huds_size_and_the_stock_huds_stretch() {
        // hud_scale 0.5 at 1080 lines: 1 + 1.25 / 2 = 1.625 of the native size, against 2.25.
        let k = 1.625 / 2.25;
        near(
            spot(&screen(1920, 1080, Some((0.5, 1.778)))),
            1920.0 - 136.0 * k,
            93.0 * k,
            k,
        );
        // The stock HUD spreads its places over the width; the letters keep their shape.
        near(
            spot(&screen(1920, 1080, None)),
            1920.0 - 136.0 * 4.0 / 3.0,
            93.0,
            1.0,
        );
        near(spot(&screen(1024, 768, None)), 1024.0 - 96.7, 66.1, 0.711);
    }

    #[test]
    fn it_follows_the_image_in_a_window_of_another_shape() {
        // The menus' 640x480 in a 1920x1080 window: 1440x1080 in the middle.
        let s = Screen {
            back: (640, 480),
            host: (1920, 1080),
            wide: WIDE,
        };
        near(spot(&s), 240.0 + 1440.0 - 136.0, 93.0, 1.0);
        // 1920x1080 in a 1280x1024 window: 1280x720 with 152 lines above.
        let s = Screen {
            back: (1920, 1080),
            host: (1280, 1024),
            wide: WIDE,
        };
        near(spot(&s), 1280.0 - 90.7, 152.0 + 62.0, 0.667);
    }

    fn px(i: &Image, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * i.w + x) * 4) as usize;
        i.rgba[o..o + 4].try_into().unwrap()
    }

    /// The rows that hold light letter pixels.
    fn letter_rows(i: &Image) -> (u32, u32) {
        let lit = |y: &u32| (0..i.w).any(|x| px(i, x, *y)[0] > 150 && px(i, x, *y)[3] > 150);
        (
            (0..i.h).find(lit).unwrap(),
            (0..i.h).rev().find(lit).unwrap(),
        )
    }

    #[test]
    fn the_letters_are_light_with_a_dark_shadow_on_nothing() {
        let (img, baseline) = render("1", 1.0);
        assert_eq!(px(&img, 0, 0), [0; 4], "no box");
        let (top, bottom) = letter_rows(&img);
        assert_eq!(
            (bottom - top + 1, bottom + 1),
            (12, baseline),
            "12-pixel capitals that stand on the baseline"
        );
        // Under the stem's last row: the shadow, dark, and nothing below it.
        let row = |y: u32| {
            (0..img.w)
                .map(|x| px(&img, x, y))
                .max_by_key(|p| p[3])
                .unwrap()
        };
        assert!(
            row(baseline)[3] > 150 && row(baseline)[0] < 40,
            "{:?}",
            row(baseline)
        );
        assert!(baseline + 1 >= img.h || row(baseline + 1)[3] == 0);
    }

    #[test]
    fn every_size_is_drawn_at_its_own_resolution_and_none_gets_unreadable() {
        let caps = |scale: f32| {
            let (t, b) = letter_rows(&render("F", scale).0);
            b - t + 1
        };
        assert_eq!(caps(1440.0 / 1080.0), 16);
        assert_eq!(caps(2.0), 24);
        assert_eq!(caps(4.0), 49);
        assert_eq!(caps(600.0 / 1080.0), MIN_CAP);
        assert_eq!(caps(0.1), MIN_CAP);
        // Smooth edges: coverage between none and full.
        for scale in [1.0, 1.333, 2.0] {
            let (img, _) = render("8", scale);
            assert!(
                img.rgba
                    .chunks(4)
                    .filter(|p| p[0] > 60 && p[3] > 40 && p[3] < 230)
                    .count()
                    > 4,
                "{scale}"
            );
        }
    }

    #[test]
    fn a_thin_stem_stays_clear_at_600_lines() {
        // The stem of a 1 is thinner than a pixel there and lies across two.
        let (img, baseline) = render("1", 600.0 / 1080.0);
        let light = |x| px(&img, x, baseline - 1).map(u32::from);
        let stem = (0..img.w)
            .map(|x| light(x)[0] * light(x)[3] / 255)
            .max()
            .unwrap();
        assert!(stem > 135, "{stem}");
    }

    #[test]
    fn every_digit_is_as_wide_as_any_other() {
        let w = |t: &str| render(t, 1.0).0.w;
        for d in '0'..='9' {
            assert_eq!(w(&format!("{d}{d}{d} FPS")), w("888 FPS"));
        }
    }

    const MS: Duration = Duration::from_millis(1);

    /// Runs `n` frames of `step`; the images it gave.
    fn run(
        c: &mut FpsCounter,
        log: &mut FrameLog,
        at: &mut Duration,
        n: u32,
        step: Duration,
        s: Screen,
    ) -> Vec<Shown> {
        (0..n)
            .filter_map(|_| {
                *at += step;
                log.push(*at, step, Phases::default());
                c.frame(*at, log, false, s)
            })
            .collect()
    }

    fn fresh(on: bool) -> (FpsCounter, FrameLog, Duration, Screen) {
        (
            FpsCounter::new(on),
            FrameLog::new(Duration::from_secs(10)),
            Duration::ZERO,
            screen(1920, 1080, WIDE),
        )
    }

    #[test]
    fn nothing_is_made_while_it_is_hidden_and_the_numbers_come_at_once_when_shown() {
        let (mut c, mut log, mut at, s) = fresh(false);
        assert!(run(&mut c, &mut log, &mut at, 200, 8 * MS, s).is_empty());
        assert!(c.toggle() && c.is_on());
        let got = run(&mut c, &mut log, &mut at, 1, 8 * MS, s);
        let (want, base) = render("125 FPS   8.0 ms", 1.0);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].img, want);
        assert_eq!(got[0].y + base, 93);
        assert!(
            (got[0].x + want.w / 2).abs_diff(1784) <= 1,
            "centred: {} + {}",
            got[0].x,
            want.w
        );
        assert!(!c.toggle() && !c.is_on());
        assert!(run(&mut c, &mut log, &mut at, 200, 8 * MS, s).is_empty());
        // Shown again at the same rate: the panel was cleared, so it is made again.
        c.toggle();
        assert_eq!(run(&mut c, &mut log, &mut at, 1, 8 * MS, s).len(), 1);
    }

    #[test]
    fn an_image_is_made_only_for_a_new_text_at_most_twice_a_second() {
        let (mut c, mut log, mut at, s) = fresh(true);
        assert!(
            run(&mut c, &mut log, &mut at, 62, 8 * MS, s).is_empty(),
            "nothing before half a second"
        );
        assert_eq!(
            run(&mut c, &mut log, &mut at, 1000, 8 * MS, s).len(),
            1,
            "8 s at one rate: one image"
        );
        // A rate that never settles, for 4 s.
        let n: usize = (0..400)
            .map(|i| run(&mut c, &mut log, &mut at, 1, (8 + i / 40) * MS, s).len())
            .sum();
        assert!((5..=11).contains(&n), "{n} images");
    }

    #[test]
    fn a_new_window_size_moves_it_at_once() {
        let (mut c, mut log, mut at, s) = fresh(true);
        run(&mut c, &mut log, &mut at, 200, 8 * MS, s);
        let got = run(
            &mut c,
            &mut log,
            &mut at,
            1,
            8 * MS,
            screen(3840, 2160, WIDE),
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].img, render("125 FPS   8.0 ms", 2.0).0);
    }

    #[test]
    fn a_load_keeps_the_last_numbers_and_never_counts() {
        let (mut c, mut log, mut at, s) = fresh(true);
        run(&mut c, &mut log, &mut at, 200, 8 * MS, s);
        assert!(run(&mut c, &mut log, &mut at, 1, Duration::from_secs(5), s).is_empty());
        assert!(run(&mut c, &mut log, &mut at, 49, 10 * MS, s).is_empty());
        let got = run(&mut c, &mut log, &mut at, 12, 10 * MS, s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].img, render("100 FPS   10.0 ms", 1.0).0);
    }

    #[test]
    fn a_minimised_window_gets_no_image_and_its_frames_are_not_shown_later() {
        let (mut c, mut log, mut at, s) = fresh(true);
        run(&mut c, &mut log, &mut at, 200, 8 * MS, s);
        for _ in 0..3000 {
            at += MS;
            log.push(at, MS, Phases::default());
            assert_eq!(c.frame(at, &log, true, s), None);
        }
        let got = run(&mut c, &mut log, &mut at, 60, 10 * MS, s);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].img, render("100 FPS   10.0 ms", 1.0).0);
    }

    /// The columns of the shown window that hold light letter pixels.
    fn lit_columns(s: &Shown) -> Vec<u32> {
        let lit = |x: &u32| {
            (0..s.img.h).any(|y| px(&s.img, *x, y)[0] > 150 && px(&s.img, *x, y)[3] > 150)
        };
        (0..s.img.w).filter(lit).map(|x| s.x + x).collect()
    }

    #[test]
    fn one_digit_more_moves_no_other_letter() {
        for s in [
            screen(1920, 1080, WIDE),
            screen(1024, 768, WIDE),
            screen(3840, 2160, WIDE),
        ] {
            let columns = |t: &str| lit_columns(&Shown::new(t, &s));
            let (two, three, four) = (
                columns("99 FPS   10.1 ms"),
                columns("100 FPS   10.1 ms"),
                columns("1000 FPS   10.1 ms"),
            );
            assert!(
                three.ends_with(&two[two.len() / 2..]) && four.ends_with(&three[three.len() / 2..]),
                "{two:?} {three:?} {four:?}"
            );
            assert!(three.len() > two.len());
            // The usual text is centred at its place.
            let usual = columns("118 FPS   8.5 ms");
            let middle = (usual[0] + usual[usual.len() - 1]) as f32 / 2.0;
            assert!(
                (middle - spot(&s).x).abs() < 3.0 * spot(&s).scale.max(1.0),
                "{middle} {:?}",
                spot(&s)
            );
        }
    }

    #[test]
    fn it_stays_inside_a_tiny_window() {
        let (mut c, mut log, mut at, _) = fresh(true);
        let s = Screen {
            back: (640, 480),
            host: (120, 90),
            wide: WIDE,
        };
        let got = run(&mut c, &mut log, &mut at, 200, 8 * MS, s);
        assert!(got[0].x < 120 && got[0].y < 90);
    }

    /// What the shown counter costs the game thread. Run alone, in a release build, with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn the_cost_on_the_game_thread() {
        let us = |d: Duration, n: u32| d.as_secs_f64() * 1e6 / f64::from(n);
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let t = std::time::Instant::now();
            for i in 0..1000 {
                std::hint::black_box(render(
                    &text(Duration::from_micros(8000 + i)),
                    spot(&screen(w, h, WIDE)).scale,
                ));
            }
            println!(
                "a new text at {w}x{h}: {:.1} us, at most twice a second",
                us(t.elapsed(), 1000)
            );
        }
        let (mut c, mut log, mut at, s) = fresh(true);
        run(&mut c, &mut log, &mut at, 10_000, MS, s);
        let t = std::time::Instant::now();
        for _ in 0..1_000_000 {
            std::hint::black_box(c.frame(std::hint::black_box(at), &log, false, s));
        }
        println!(
            "a frame with nothing new: {:.4} us",
            us(t.elapsed(), 1_000_000)
        );
    }
}
