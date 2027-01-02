//! The widescreen HUD's rules, with no guest state: where a HUD tile goes, how large text is,
//! how a magnified tile is split, which font size draws enlarged text, how a label wraps.

use std::ops::Range;

/// The HUD's design space (`AR6HUD`: `m_fScaleX = SizeX / 800`, `m_fScaleY = SizeY / 600`).
pub const DESIGN_W: f32 = 800.0;
pub const DESIGN_H: f32 = 600.0;
/// The size the HUD's proportions are taken from.
pub const BASE_H: f32 = 480.0;
/// The width the menus are laid out for, with [`BASE_H`].
pub const BASE_W: f32 = 640.0;

/// The factor at which a 640x480 menu fits a `w` x `h` screen, never below its native size.
pub fn menu_scale(w: f32, h: f32) -> f32 {
    (w / BASE_W).min(h / BASE_H).max(1.0)
}

/// How much wider and higher than [`menu_scale`] a 640x480 menu is made to fill a `w` x `h` screen (`menu_fill`).
pub fn menu_fill(w: f32, h: f32) -> [f32; 2] {
    let scale = menu_scale(w, h);
    [w / (BASE_W * scale), h / (BASE_H * scale)].map(|f| f.max(1.0))
}

/// Where a native HUD tile is held when the screen is wider than the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Left,
    Center,
    Right,
    /// Centred on a projected world point (a waypoint marker): it narrows about that point.
    World,
}

/// The blocks of `AR6HUD::execDrawNativeHUD` (R6Game.dll, build 412) by the return address of
/// their tile draws, as RVAs (EnhancedRS3's table). Anything else is held left.
const REGIONS: [(u32, u32, Anchor); 6] = [
    (0xbeb0, 0xc30a, Anchor::Right),  // DrawCharacterInfo
    (0xc340, 0xcbcf, Anchor::Right),  // DisplayOtherTeamInfo
    (0xd338, 0xdbcc, Anchor::Right),  // DisplayCurrentTeamInfo
    (0xe592, 0xf1b0, Anchor::Center), // order and action text
    (0xf1b0, 0xf6a0, Anchor::World),  // DisplayWaypointInfo
    (0xf6a0, 0xf752, Anchor::Center), // go-code text
];

pub fn anchor_for(rva: u32) -> Anchor {
    REGIONS.iter().find(|(from, to, _)| (*from..*to).contains(&rva)).map_or(Anchor::Left, |r| r.2)
}

fn weight(a: Anchor) -> f32 {
    match a {
        Anchor::Right => 1.0,
        Anchor::Center => 0.5,
        Anchor::Left | Anchor::World => 0.0,
    }
}

/// The vertical hold of a piece whose middle is at design height `yd`: the top third stays at
/// the top, the bottom third at the bottom, the rest in the middle.
pub fn v_weight(yd: f32) -> f32 {
    if yd < DESIGN_H / 3.0 {
        0.0
    } else if yd > DESIGN_H * 2.0 / 3.0 {
        1.0
    } else {
        0.5
    }
}

/// The screen and the HUD settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub w: f32,
    pub h: f32,
    /// `hud_scale`: 1.0 is the 640x480 proportion.
    pub hud_scale: f32,
    /// `hud_max_aspect`: the widest area the left and right anchors use; 0 for the whole screen.
    pub max_aspect: f32,
}

impl View {
    /// The stock HUD's per-axis factors.
    pub fn scale_x(&self) -> f32 {
        self.w / DESIGN_W
    }
    pub fn scale_y(&self) -> f32 {
        self.h / DESIGN_H
    }

    /// The size of engine text against its native size (EnhancedRS3's `HUDScale`, with the
    /// setting in the place of its constant), never below the native size.
    pub fn scale(&self) -> f32 {
        (1.0 + (self.h / BASE_H - 1.0) * self.hud_scale).max(1.0)
    }

    /// The HUD's one factor from design units to pixels: the height's at 4:3 and wider, the
    /// width's on a narrower screen (so nothing leaves it), times the setting's part.
    pub fn uniform(&self) -> f32 {
        let fit = self.scale_x().min(self.scale_y());
        let natural = self.h / BASE_H;
        // At the default size the factor is the stock one bit for bit, so a 4:3 screen draws
        // exactly as without this.
        if natural <= 1.0 || self.hud_scale == 1.0 { fit } else { fit * self.scale() / natural }
    }

    /// Whether there is nothing to correct: a 4:3 screen at the default size. The game's own
    /// two factors can differ in their last bit there (640 / 800 against 480 / 600 in single
    /// precision), so "equal" is taken with a margin and the hooks then leave every number as
    /// the game wrote it.
    pub fn is_stock(&self) -> bool {
        self.hud_scale == 1.0 && (self.scale_x() - self.scale_y()).abs() <= 1e-4 * self.scale_y()
    }

    /// The area the left and right anchors use: its left edge and its width.
    pub fn area(&self) -> (f32, f32) {
        let widest = if self.max_aspect > 0.0 { self.h * self.max_aspect } else { self.w };
        let aw = self.w.min(widest);
        ((self.w - aw) * 0.5, aw)
    }

    /// A native HUD tile's X corners, given in the stock stretched pixels, where they belong.
    pub fn correct_x(&self, x0: f32, x1: f32, anchor: Anchor) -> (f32, f32) {
        let u = self.uniform();
        if self.is_stock() {
            return (x0, x1);
        }
        if anchor == Anchor::World {
            let (c, half) = ((x0 + x1) * 0.5, (x1 - x0) * 0.5 * u / self.scale_x());
            return (c - half, c + half);
        }
        let (ax, aw) = self.area();
        let at = |x: f32| ax + x / self.scale_x() * u + weight(anchor) * (aw - DESIGN_W * u);
        (at(x0), at(x1))
    }

    /// The same for its Y corners: unchanged while the HUD fills the height.
    pub fn correct_y(&self, y0: f32, y1: f32) -> (f32, f32) {
        let (u, sy) = (self.uniform(), self.scale_y());
        let slack = self.h - DESIGN_H * u;
        if self.is_stock() || u == sy || slack.abs() < 0.01 {
            return (y0, y1);
        }
        let wy = v_weight((y0 + y1) * 0.5 / sy);
        (y0 / sy * u + wy * slack, y1 / sy * u + wy * slack)
    }
}

/// A full-screen overlay's rectangle `[x0, y0, x1, y1]` confined to 4:3 about its centre
/// (EnhancedRS3's `ConfineTo43`): a square texture on a wider quad would go oval.
pub fn confine_43(r: [f32; 4]) -> [f32; 4] {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    if w * 3.0 > h * 4.0 {
        let inset = (w - h * 4.0 / 3.0) * 0.5;
        [r[0] + inset, r[1], r[2] - inset, r[3]]
    } else {
        let inset = (h - w * 3.0 / 4.0) * 0.5;
        [r[0], r[1] + inset, r[2], r[3] - inset]
    }
}

/// The parts of a `w` x `h` screen outside `r`, to be filled black.
pub fn strips(r: [f32; 4], w: f32, h: f32) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    if r[0] > 0.0 {
        out.push([0.0, 0.0, r[0], h]);
    }
    if r[1] > 0.0 {
        out.push([0.0, 0.0, w, r[1]]);
    }
    if r[2] < w {
        out.push([r[2].floor(), 0.0, w, h]);
    }
    if r[3] < h {
        out.push([0.0, r[3].floor(), w, h]);
    }
    out
}

/// One piece of a tile along an axis: screen from `p1` to `p2`, texture from `t1` to `t2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub p1: f32,
    pub p2: f32,
    pub t1: f32,
    pub t2: f32,
}

/// A tile's axis split so that bilinear sampling never reaches the neighbouring tile of the
/// texture (EnhancedRS3's `SplitAxis`): a tile drawn larger than its texels becomes two edge
/// strips sampled at the edge texels' centres and a middle; one drawn at its own size is left.
pub fn split_axis(p1: f32, p2: f32, t1: f32, t2: f32) -> Vec<Span> {
    let (extent, span) = (p2 - p1, t2 - t1);
    if extent.abs() <= span.abs() * 1.01 {
        return vec![Span { p1, p2, t1, t2 }];
    }
    let half = 0.5f32.copysign(span);
    if span.abs() <= 1.0 {
        let mid = (t1 + t2) * 0.5;
        return vec![Span { p1, p2, t1: mid, t2: mid }];
    }
    // Whole pixels, so the pieces' edges truncate the same way in the tile primitive.
    let strip = (0.5 * (extent / span).abs() - 0.5).ceil().copysign(extent);
    if 2.0 * strip.abs() >= extent.abs() {
        return vec![Span { p1, p2, t1: t1 + half, t2: t2 - half }];
    }
    let inner = span * (strip / extent);
    vec![
        Span { p1, p2: p1 + strip, t1: t1 + half, t2: t1 + half },
        Span { p1: p1 + strip, p2: p2 - strip, t1: t1 + inner, t2: t2 - inner },
        Span { p1: p2 - strip, p2, t1: t2 - half, t2: t2 - half },
    ]
}

/// The Rainbow6 font sizes, smallest first, with the rows where the ink of an 'H' sits in each
/// cell (cap top, baseline), as EnhancedRS3 measured them: sizes are matched on these rows.
pub const RAINBOW6: [(&str, i32, i32); 6] = [
    ("R6Font.Rainbow6_12pt", 2, 9),
    ("R6Font.Rainbow6_14pt", 3, 11),
    ("R6Font.Rainbow6_15pt", 3, 12),
    ("R6Font.Rainbow6_17pt", 3, 13),
    ("R6Font.Rainbow6_22pt", 5, 17),
    ("R6Font.Rainbow6_36pt", 7, 28),
];
/// The console's font, and the Rainbow6 size the canvas hands out in its place.
pub const SMALL_FONT: &str = "R6Font.SmallFont";
pub const SMALL_FONT_STAND_IN: usize = 1;

/// The size that draws text of size `from` enlarged by `stretch`, and the stretch left for it
/// (EnhancedRS3's `Sharper`): the smallest size at least as tall as the drawn text, since
/// shrinking a bitmap font keeps it sharp; past the largest, the largest. `None` when under a
/// pixel of enlargement or when no larger size exists. `heights` are the fonts' line heights
/// (0: not loaded).
pub fn sharper(heights: &[i32; 6], from: usize, stretch: f32) -> Option<(usize, f32)> {
    let h = heights[from] as f32;
    if h <= 0.0 || h * stretch < h + 1.0 {
        return None;
    }
    let mut to = None;
    for (i, &size) in heights.iter().enumerate() {
        if size <= heights[from] {
            continue;
        }
        to = Some(i);
        if size as f32 >= h * stretch {
            break;
        }
    }
    to.map(|i| (i, h * stretch / heights[i] as f32))
}

const SPACE: u16 = b' ' as u16;

/// The words of `text` as ranges (runs of anything but spaces).
fn words(text: &[u16]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &c) in text.iter().enumerate() {
        match (c == SPACE, start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                out.push(s..i);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s..text.len());
    }
    out
}

/// `text` as lines no wider than `box_w`, broken at spaces only. With `strict`, `None` when a
/// single word is wider than the box; otherwise that word gets a line of its own.
fn wrap(text: &[u16], box_w: f32, strict: bool, width: &mut dyn FnMut(&[u16]) -> f32) -> Option<Vec<Range<usize>>> {
    let mut lines: Vec<Range<usize>> = Vec::new();
    for w in words(text) {
        if width(&text[w.clone()]) > box_w && strict {
            return None;
        }
        match lines.last_mut() {
            Some(line) if width(&text[line.start..w.end]) <= box_w => line.end = w.end,
            _ => lines.push(w),
        }
    }
    Some(lines)
}

/// `text` wrapped into a box, each line a range of it, broken at spaces only; `None` when one
/// word alone is wider than the box.
pub fn wrap_words(text: &[u16], box_w: f32, mut width: impl FnMut(&[u16]) -> f32) -> Option<Vec<Range<usize>>> {
    wrap(text, box_w, true, &mut width)
}

/// The font size (an index, `from` or smaller) and the lines that put `text` into a box of
/// `box_w` in at most `max_lines` lines without splitting a word: the label steps down a size
/// until it fits. At the smallest size it is laid out as it comes: a word too wide for the box
/// keeps a line to itself, whole.
pub fn fit_label(
    text: &[u16],
    box_w: f32,
    max_lines: usize,
    from: usize,
    mut width: impl FnMut(usize, &[u16]) -> f32,
) -> (usize, Vec<Range<usize>>) {
    for size in (1..=from).rev() {
        if let Some(lines) = wrap(text, box_w, true, &mut |s| width(size, s))
            && lines.len() <= max_lines
        {
            return (size, lines);
        }
    }
    let lines = wrap(text, box_w, false, &mut |s| width(0, s)).unwrap_or_default();
    (0, lines)
}

/// The console's `MouseScale` in a scaled menu. The console writes it from the player's sensitivity in most draws of
/// the windows, not in all, and any number may be the one it had before. So ours stands there only between two
/// draws: the game's own is put back before each, and what is there after it is the game's again.
#[derive(Debug, Clone, Copy, Default)]
pub struct MouseWay(Option<[f32; 2]>);

impl MouseWay {
    /// Before the windows are drawn, with `now` there: the game's own number, if ours is there.
    pub fn before_draw(&mut self, now: f32) -> Option<f32> {
        self.0.take().filter(|&[_, ours]| now == ours).map(|[own, _]| own)
    }

    /// After it, with `now` there: the number for a menu of this scale. It is the game's own, or still ours when
    /// another draw ran inside this one.
    pub fn after_draw(&mut self, now: f32, scale: f32) -> f32 {
        let own = self.before_draw(now).unwrap_or(now);
        let ours = own / scale;
        self.0 = Some([own, ours]);
        ours
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws of the windows at twice their size; in each the console writes a number, or nothing.
    #[test]
    fn the_mouses_way_is_divided_once_whatever_the_console_writes() {
        let mut way = MouseWay::default();
        let mut there = 0.6;
        // 0.625 is what the draw before left there for 1.25: a player who halves the sensitivity.
        for (written, want) in [
            (Some(1.25), 0.625),
            (None, 0.625),
            (None, 0.625),
            (Some(0.625), 0.3125),
            (Some(0.625), 0.3125),
            (None, 0.3125),
            (Some(1.25), 0.625),
        ] {
            there = way.before_draw(there).unwrap_or(there);
            there = written.unwrap_or(there);
            there = way.after_draw(there, 2.0);
            assert_eq!(there, want, "{written:?}");
        }
        // The menu closes: the game's own number is there again, and stays.
        assert_eq!(way.before_draw(there), Some(1.25));
        assert_eq!(way.before_draw(1.25), None);
        // A draw inside a draw, and the console writes nothing after it.
        there = 1.25;
        for _ in 0..2 {
            there = way.before_draw(there).unwrap_or(there);
        }
        for _ in 0..2 {
            there = way.after_draw(there, 2.0);
            assert_eq!(there, 0.625);
        }
        assert_eq!(way.before_draw(there), Some(1.25));
        // A number that something else wrote in between is not ours to take back.
        way.after_draw(1.25, 2.0);
        assert_eq!(way.before_draw(0.9), None);
    }

    fn view(w: f32, h: f32) -> View {
        View { w, h, hud_scale: 1.0, max_aspect: 16.0 / 9.0 }
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn scale_is_one_at_480_and_2_25_at_1080() {
        assert_eq!(view(640.0, 480.0).scale(), 1.0);
        assert_eq!(view(1920.0, 1080.0).scale(), 2.25);
        assert_eq!(View { hud_scale: 0.5, ..view(1920.0, 1080.0) }.scale(), 1.625);
        // Below 480 lines the text is never smaller than its native size.
        assert_eq!(view(400.0, 300.0).scale(), 1.0);
    }

    #[test]
    fn a_right_tile_at_16_9_moves_by_the_extra_width_and_keeps_its_width_in_height_units() {
        let v = view(1920.0, 1080.0);
        // Design 700..780, drawn by the stock HUD at 2.4 a unit.
        let got = v.correct_x(700.0 * 2.4, 780.0 * 2.4, Anchor::Right);
        assert!(near(got, (1740.0, 1884.0)), "{got:?}");
        // 80 design units at the height's 1.8, ending 20 units from the right edge.
        assert!((got.1 - got.0 - 80.0 * 1.8).abs() < 0.01);
        assert!((1920.0 - got.1 - 20.0 * 1.8).abs() < 0.01);
        assert!(near(v.correct_x(360.0 * 2.4, 440.0 * 2.4, Anchor::Center), (888.0, 1032.0)));
        assert!(near(v.correct_x(20.0 * 2.4, 100.0 * 2.4, Anchor::Left), (36.0, 180.0)));
        assert_eq!(v.correct_y(900.0, 1000.0), (900.0, 1000.0));
    }

    #[test]
    fn a_world_tile_narrows_about_its_centre() {
        let got = view(1920.0, 1080.0).correct_x(1000.0, 1100.0, Anchor::World);
        assert!(near(got, (1012.5, 1087.5)), "{got:?}");
    }

    #[test]
    fn at_4_3_nothing_moves() {
        for (w, h) in [(640.0, 480.0), (800.0, 600.0), (1600.0, 1200.0)] {
            let v = view(w, h);
            for a in [Anchor::Left, Anchor::Center, Anchor::Right, Anchor::World] {
                let got = v.correct_x(0.3 * w, 0.4 * w, a);
                assert!(near(got, (0.3 * w, 0.4 * w)), "{w}x{h} {a:?} {got:?}");
            }
            assert_eq!(v.correct_y(0.1 * h, 0.9 * h), (0.1 * h, 0.9 * h));
        }
    }

    #[test]
    fn at_4_3_the_numbers_come_back_bit_for_bit() {
        // A tile position that does not survive a divide and a multiply unchanged.
        for (w, h) in [(640.0, 480.0), (800.0, 600.0), (1024.0, 768.0), (1600.0, 1200.0)] {
            let v = view(w, h);
            assert!(v.is_stock(), "{w}x{h}");
            for x in [12.3f32, 0.1, 333.333, 517.7] {
                for a in [Anchor::Left, Anchor::Center, Anchor::Right, Anchor::World] {
                    let got = v.correct_x(x, x + 31.7, a);
                    assert_eq!((got.0.to_bits(), got.1.to_bits()), (x.to_bits(), (x + 31.7).to_bits()), "{w}x{h} {a:?}");
                }
                let got = v.correct_y(x, x + 9.9);
                assert_eq!((got.0.to_bits(), got.1.to_bits()), (x.to_bits(), (x + 9.9).to_bits()));
            }
        }
    }

    #[test]
    fn only_4_3_at_the_default_size_is_stock() {
        // The game computes its factors in single precision: 640 / 800 is not 480 / 600 to the bit.
        let v = View { w: 0.799_999_95 * 800.0, h: 0.8 * 600.0, hud_scale: 1.0, max_aspect: 16.0 / 9.0 };
        assert!(v.is_stock());
        assert!(!view(1920.0, 1080.0).is_stock());
        assert!(!view(1280.0, 1024.0).is_stock());
        assert!(!View { hud_scale: 0.9, ..view(640.0, 480.0) }.is_stock());
    }

    #[test]
    fn ultrawide_anchors_stay_inside_16_9() {
        let v = view(2560.0, 1080.0);
        let sx = v.scale_x();
        assert!(near(v.area(), (320.0, 1920.0)), "{:?}", v.area());
        assert!(near(v.correct_x(700.0 * sx, 780.0 * sx, Anchor::Right), (2060.0, 2204.0)));
        assert!(near(v.correct_x(20.0 * sx, 100.0 * sx, Anchor::Left), (356.0, 500.0)));
        // Centre pieces stay on the screen's centre.
        assert!(near(v.correct_x(360.0 * sx, 440.0 * sx, Anchor::Center), (1208.0, 1352.0)));
        // 0 turns the rule off: the screen's own edges.
        let off = View { max_aspect: 0.0, ..v };
        assert!(near(off.correct_x(700.0 * sx, 780.0 * sx, Anchor::Right), (2380.0, 2524.0)));
        let wide = view(3840.0, 1080.0);
        let r = wide.correct_x(780.0 * wide.scale_x(), 800.0 * wide.scale_x(), Anchor::Right);
        assert!((r.1 - (960.0 + 1920.0)).abs() < 0.01, "{r:?}");
    }

    #[test]
    fn anchors_at_each_aspect() {
        // The design's own edges land on the area's edges, and nothing is outside the screen.
        for (w, h) in [(640.0, 480.0), (1280.0, 1024.0), (1680.0, 1050.0), (1920.0, 1080.0), (2560.0, 1080.0), (3840.0, 1080.0)] {
            let v = view(w, h);
            let (sx, sy) = (v.scale_x(), v.scale_y());
            let (ax, aw) = v.area();
            let l = v.correct_x(0.0, 100.0 * sx, Anchor::Left);
            let r = v.correct_x(700.0 * sx, 800.0 * sx, Anchor::Right);
            assert!((l.0 - ax).abs() < 0.01 && (r.1 - (ax + aw)).abs() < 0.01, "{w}x{h} {l:?} {r:?}");
            assert!(l.0 >= -0.01 && r.1 <= w + 0.01);
            let top = v.correct_y(0.0, 50.0 * sy);
            let bottom = v.correct_y(550.0 * sy, 600.0 * sy);
            assert!(top.0.abs() < 0.01 && (bottom.1 - h).abs() < 0.01, "{w}x{h} {top:?} {bottom:?}");
            // One factor on both axes.
            assert!(((l.1 - l.0) / 100.0 - (top.1 - top.0) / 50.0).abs() < 0.001, "{w}x{h}");
        }
    }

    #[test]
    fn the_hud_size_setting_scales_piece_and_position_together() {
        let half = View { hud_scale: 0.5, ..view(1920.0, 1080.0) };
        // S = 1.625 against the natural 2.25: the HUD's unit is 1.8 * 1.625 / 2.25 = 1.3.
        assert!((half.uniform() - 1.3).abs() < 0.001);
        let l = half.correct_x(20.0 * 2.4, 100.0 * 2.4, Anchor::Left);
        assert!(near(l, (26.0, 130.0)), "{l:?}");
        let r = half.correct_x(700.0 * 2.4, 780.0 * 2.4, Anchor::Right);
        assert!((1920.0 - r.1 - 20.0 * 1.3).abs() < 0.01, "{r:?}");
        // A bottom piece stays the same number of its own units from the bottom.
        let b = half.correct_y(540.0 * 1.8, 590.0 * 1.8);
        assert!((1080.0 - b.1 - 10.0 * 1.3).abs() < 0.01, "{b:?}");
    }

    #[test]
    fn confine_keeps_a_square_and_gives_two_strips() {
        let r = confine_43([0.0, 0.0, 1920.0, 1080.0]);
        assert_eq!(r, [240.0, 0.0, 1680.0, 1080.0]);
        assert_eq!(strips(r, 1920.0, 1080.0), vec![[0.0, 0.0, 240.0, 1080.0], [1680.0, 0.0, 1920.0, 1080.0]]);
        let same = confine_43([0.0, 0.0, 640.0, 480.0]);
        assert_eq!(same, [0.0, 0.0, 640.0, 480.0]);
        assert!(strips(same, 640.0, 480.0).is_empty());
    }

    #[test]
    fn a_magnified_tile_splits_into_clamped_edges_and_a_middle() {
        assert_eq!(
            split_axis(0.0, 64.0, 0.0, 32.0),
            vec![
                Span { p1: 0.0, p2: 1.0, t1: 0.5, t2: 0.5 },
                Span { p1: 1.0, p2: 63.0, t1: 0.5, t2: 31.5 },
                Span { p1: 63.0, p2: 64.0, t1: 31.5, t2: 31.5 },
            ]
        );
        // One texel stretched: its centre throughout.
        assert_eq!(split_axis(0.0, 40.0, 7.0, 8.0), vec![Span { p1: 0.0, p2: 40.0, t1: 7.5, t2: 7.5 }]);
    }

    #[test]
    fn a_tile_at_native_size_is_one_span() {
        assert_eq!(split_axis(10.0, 42.0, 0.0, 32.0), vec![Span { p1: 10.0, p2: 42.0, t1: 0.0, t2: 32.0 }]);
        // A mirrored tile at its own size too.
        assert_eq!(split_axis(10.0, 42.0, 32.0, 0.0).len(), 1);
    }

    #[test]
    fn sharper_picks_the_smallest_size_at_least_as_tall() {
        let heights = [12, 14, 15, 17, 22, 36];
        // 12 enlarged 2.25 times is 27 tall: the 36 is the first that tall, drawn at 0.75.
        assert_eq!(sharper(&heights, 0, 2.25), Some((5, 0.75)));
        // 12 at 1.4 is 16.8: the 17.
        let (i, s) = sharper(&heights, 0, 1.4).unwrap();
        assert_eq!(i, 3);
        assert!((s - 16.8 / 17.0).abs() < 0.001);
        // Under a pixel of enlargement, and from the largest: left alone.
        assert_eq!(sharper(&heights, 1, 1.05), None);
        assert_eq!(sharper(&heights, 5, 2.0), None);
        // Past the largest size the largest is enlarged.
        assert_eq!(sharper(&heights, 4, 3.0), Some((5, 66.0 / 36.0)));
        // A size that is not loaded is never picked.
        assert_eq!(sharper(&[12, 14, 15, 17, 22, 0], 0, 2.25), Some((4, 27.0 / 22.0)));
    }

    fn w16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn lines(text: &[u16], l: &[Range<usize>]) -> Vec<String> {
        l.iter().map(|r| String::from_utf16_lossy(&text[r.clone()])).collect()
    }

    #[test]
    fn words_break_only_at_spaces() {
        let t = w16("Open, Grenade & Clear");
        let ten = |s: &[u16]| s.len() as f32 * 10.0;
        let l = wrap_words(&t, 80.0, ten).unwrap();
        assert_eq!(lines(&t, &l), ["Open,", "Grenade", "& Clear"]);
        let l = wrap_words(&t, 130.0, ten).unwrap();
        assert_eq!(lines(&t, &l), ["Open, Grenade", "& Clear"]);
        // A word wider than the box cannot be laid out without a split.
        assert_eq!(wrap_words(&t, 60.0, ten), None);
        assert_eq!(wrap_words(&w16("  "), 60.0, ten), Some(vec![]));
    }

    #[test]
    fn a_word_wider_than_the_box_steps_the_size_down() {
        let t = w16("Open, Grenade & Clear");
        let width = |size: usize, s: &[u16]| s.len() as f32 * (6.0 + 2.0 * size as f32);
        // At size 2 "Grenade" is 70 wide in a box of 60; at size 1 it is 56.
        let (size, l) = fit_label(&t, 60.0, 3, 2, width);
        assert_eq!(size, 1);
        assert_eq!(lines(&t, &l), ["Open,", "Grenade", "& Clear"]);
        // A label that already fits keeps its size.
        assert_eq!(fit_label(&w16("Open"), 60.0, 1, 2, width).0, 2);
        // Too many lines also steps down.
        let (size, l) = fit_label(&w16("Move & Grenade"), 100.0, 1, 2, width);
        assert_eq!((size, l.len()), (0, 1));
    }

    #[test]
    fn at_the_smallest_size_the_word_stays_whole() {
        let t = w16("Open & Grenade");
        let (size, l) = fit_label(&t, 30.0, 2, 2, |size, s| s.len() as f32 * (6.0 + 2.0 * size as f32));
        assert_eq!(size, 0);
        assert_eq!(lines(&t, &l), ["Open", "&", "Grenade"]);
    }

    #[test]
    fn the_blocks_have_their_anchors() {
        assert_eq!(anchor_for(0xbeb0), Anchor::Right);
        assert_eq!(anchor_for(0xc30a), Anchor::Left);
        assert_eq!(anchor_for(0xe600), Anchor::Center);
        assert_eq!(anchor_for(0xf200), Anchor::World);
        assert_eq!(anchor_for(0xf700), Anchor::Center);
        assert_eq!(anchor_for(0xd000), Anchor::Left);
    }

    #[test]
    fn a_filled_menu_reaches_both_edges() {
        for (w, h) in [(1920.0, 1080.0), (3840.0, 2160.0), (1280.0, 1024.0), (1600.0, 1200.0), (1280.0, 480.0)] {
            let (scale, [x, y]) = (menu_scale(w, h), menu_fill(w, h));
            assert!((BASE_W * scale * x - w).abs() < 0.01 && (BASE_H * scale * y - h).abs() < 0.01, "{w}x{h}");
            assert!(x == 1.0 || y == 1.0, "{w}x{h}: one side is full already");
        }
        assert_eq!(menu_fill(640.0, 480.0), [1.0; 2]);
        // A picture smaller than the menu: nothing is squeezed.
        assert_eq!(menu_fill(320.0, 240.0), [1.0; 2]);
    }
}
