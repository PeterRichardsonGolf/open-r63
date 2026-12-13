//! The pad's command wheel, drawn by the host over the game's image like the F10 overlay
//! (never into the game's back buffer), in the style of the game's own action rose: a
//! translucent red disc, dark bars between the sectors, small white labels, the picked sector
//! brighter and a small hub with arrow notches. Eight sectors instead of four; an optional outer
//! ring carries a mod's commands. It is drawn procedurally: the game's rose art (`R6HUD`
//! `QuadDisplay_*`) is four-sector artwork and is not read or copied.

use font8x8::UnicodeFonts;
use rs3_pad::layout::Layout;
use rs3_pad::mapper::WheelView;
use rs3_pad::trackpad::Sel;

use crate::Image;

/// Disc radius fractions: the hub, and the outer ring's inner edge. Picking starts further out
/// than the hub (the dead zone, `RegionCfg`), but the outer ring's edge matches the pad's.
const HUB: f32 = 0.20;
const OUTER: f32 = 0.80;

const BASE: [u8; 4] = [196, 34, 24, 165];
const LIT: [u8; 4] = [236, 42, 24, 235];
const FIRED: [u8; 4] = [255, 178, 66, 244];
const UNBOUND: [u8; 4] = [58, 14, 12, 140];
const BAR: [u8; 4] = [38, 10, 8, 215];
const HUB_FILL: [u8; 4] = [34, 10, 8, 235];
const HUB_EDGE: [u8; 4] = [14, 4, 4, 255];
const NOTCH: [u8; 4] = [160, 66, 56, 255];
const NOTCH_LIT: [u8; 4] = [255, 236, 224, 255];
const TEXT: [u8; 4] = [236, 196, 190, 255];
const TEXT_LIT: [u8; 4] = [255, 255, 255, 255];

/// What each sector reads: the full action name per entry.
#[derive(Debug, Clone)]
pub struct Labels {
    pub inner: [String; 8],
    pub outer: [Option<String>; 8],
}

impl Labels {
    pub fn of(layout: &Layout) -> Self {
        Self {
            inner: std::array::from_fn(|i| layout.regions[i].action.to_owned()),
            outer: std::array::from_fn(|i| layout.regions_outer[i].map(|b| b.action.to_owned())),
        }
    }

    fn full(&self, s: Sel) -> Option<&str> {
        match s.ring {
            0 => self.inner.get(s.sector).map(String::as_str),
            _ => self.outer.get(s.sector)?.as_deref(),
        }
    }
}

/// A short name for a sector.
pub fn short(action: &str) -> String {
    match action {
        "GoCodeAlpha" => "Alpha".into(),
        "GoCodeBravo" => "Bravo".into(),
        "GoCodeCharlie" => "Charlie".into(),
        "GoCodeZulu" => "Zulu".into(),
        "ToggleAllTeamsHold" => "All hold".into(),
        "ToggleTeamHold" => "Team hold".into(),
        "RegroupOnMe" => "Fall in".into(),
        "PreviousTeam" => "Prev team".into(),
        "NextTeam" => "Next team".into(),
        "Action_EX" => "Order".into(),
        "Cover_EX" => "Cover".into(),
        "Hold_EX" => "Hold".into(),
        "SelectTeam_EX" => "Deselect".into(),
        "PreviousMember_EX" => "Prev op".into(),
        "NextMember_EX" => "Next op".into(),
        "PreviousTeam_EX" => "Prev team".into(),
        "NextTeam_EX" => "Next team".into(),
        other => other.trim_end_matches("_EX").chars().take(9).collect(),
    }
}

/// The disc's diameter, in window pixels, for a window `host` pixels across.
pub fn size_for(host: (u32, u32)) -> u32 {
    ((host.1 as f32 * 0.5) as u32).clamp(280, 560) & !1
}

/// The text scale for a disc of `size`.
fn text_scale(size: u32) -> u32 {
    if size >= 420 { 2 } else { 1 }
}

/// The panel's height: the disc plus a caption line under it.
pub fn panel_height(size: u32) -> u32 {
    size + 2 * 8 * text_scale(size) + 6
}

/// Where the panel's top-left goes: the disc is centred in the window, like the game's rose.
pub fn position_for(host: (u32, u32), size: u32) -> (u32, u32) {
    (host.0.saturating_sub(size) / 2, host.1.saturating_sub(size) / 2)
}

fn draw_text(img: &mut Image, text: &str, cx: f32, cy: f32, scale: u32, colour: [u8; 4]) {
    let w = text.chars().count() as f32 * 8.0 * scale as f32;
    let (x0, y0) = ((cx - w / 2.0).round() as i32, (cy - 4.0 * scale as f32).round() as i32);
    for (col, c) in text.chars().enumerate() {
        let Some(glyph) = font8x8::BASIC_FONTS.get(if c.is_ascii() { c } else { '?' }) else {
            continue;
        };
        for (gy, bits) in glyph.iter().enumerate() {
            for gx in 0..8 {
                if bits & (1 << gx) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let x = x0 + ((col as u32 * 8 + gx) * scale + sx) as i32;
                        let y = y0 + (gy as u32 * scale + sy) as i32;
                        if x >= 0 && y >= 0 && (x as u32) < img.w && (y as u32) < img.h {
                            let i = ((y as u32 * img.w + x as u32) * 4) as usize;
                            img.rgba[i..i + 4].copy_from_slice(&colour);
                        }
                    }
                }
            }
        }
    }
}

/// `over` drawn on `px` with `over`'s alpha scaled by `k` (0..=1), as straight RGBA.
fn mix(px: &mut [u8], over: [u8; 4], k: f32) {
    let a = f32::from(over[3]) / 255.0 * k.clamp(0.0, 1.0);
    let b = f32::from(px[3]) / 255.0;
    let out = a + b * (1.0 - a);
    if out <= 0.0 {
        return;
    }
    for i in 0..3 {
        let c = (f32::from(over[i]) * a + f32::from(px[i]) * b * (1.0 - a)) / out;
        px[i] = c.round() as u8;
    }
    px[3] = (out * 255.0).round() as u8;
}

/// Whether a point at radius `r` and angle offset `d` (radians, from a sector's axis) is inside
/// one of the hub's arrow notches (`R` is the disc radius in pixels).
fn in_notch(r: f32, d: f32, big_r: f32) -> bool {
    let along = r * d.cos() * big_r;
    let across = (r * d.sin() * big_r).abs();
    let (base, apex) = (0.085 * big_r, 0.175 * big_r);
    if !(base..=apex).contains(&along) {
        return false;
    }
    across <= (apex - along) / (apex - base) * 0.05 * big_r
}

/// The wheel as an image `size` wide and [`panel_height`] tall: the disc, and the picked entry's
/// name under it. `outer` shows the outer ring.
pub fn render(view: &WheelView, labels: &Labels, size: u32) -> Image {
    let size = size.max(96);
    let h = panel_height(size);
    let mut img = Image {
        w: size,
        h,
        rgba: vec![0; (size * h * 4) as usize],
    };
    let big_r = size as f32 / 2.0;
    let tau = std::f32::consts::TAU;
    let width = tau / 8.0;
    let ring_edge = if view.outer { OUTER } else { 1.0 };
    let bar_px = (big_r * 0.04).max(2.5);
    for py in 0..size {
        for px in 0..size {
            let (dx, dy) = ((px as f32 + 0.5 - big_r) / big_r, (py as f32 + 0.5 - big_r) / big_r);
            let r = dx.hypot(dy);
            let edge = ((1.0 - r) * big_r / 1.3).clamp(0.0, 1.0);
            if edge <= 0.0 {
                continue;
            }
            let i = ((py * size + px) * 4) as usize;
            let angle = dx.atan2(-dy).rem_euclid(tau);
            let sector = (((angle + width / 2.0) / width) as usize) % 8;
            let axis = sector as f32 * width;
            let mut d = (angle - axis + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
            if d.abs() > width {
                d = 0.0;
            }
            if r < HUB {
                let lit_notch = view.sel.or(view.fired).is_some_and(|s| s.sector == sector);
                let px4 = &mut img.rgba[i..i + 4];
                mix(px4, HUB_FILL, 1.0);
                if r > HUB - 2.0 / big_r {
                    mix(px4, HUB_EDGE, 1.0);
                }
                if in_notch(r, d, big_r) {
                    mix(px4, if lit_notch { NOTCH_LIT } else { NOTCH }, 1.0);
                }
                continue;
            }
            let ring = u8::from(view.outer && r >= OUTER);
            let sel = Sel { ring, sector };
            let bound = ring == 0 || labels.outer[sector].is_some();
            let colour = if !bound {
                UNBOUND
            } else if view.fired == Some(sel) {
                FIRED
            } else if view.sel == Some(sel) {
                LIT
            } else {
                BASE
            };
            let px4 = &mut img.rgba[i..i + 4];
            mix(px4, colour, edge);
            // The dark bars between sectors (along the borders), the hub's rim and the ring edge.
            let to_border = (width / 2.0 - d.abs()) * r * big_r;
            let bar = (1.0 - (to_border - bar_px / 2.0).max(0.0) / 1.2).clamp(0.0, 1.0);
            let rim = (1.0 - ((r - HUB) * big_r - 1.5).max(0.0) / 1.2).clamp(0.0, 1.0);
            let split = if view.outer {
                (1.0 - (((r - ring_edge).abs() * big_r) - bar_px / 2.0).max(0.0) / 1.2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            mix(px4, BAR, bar.max(rim).max(split) * edge);
        }
    }
    let scale = text_scale(size);
    let picked = view.sel.or(view.fired);
    for sector in 0..8usize {
        let a = sector as f32 * width;
        let lit = |ring: u8| picked == Some(Sel { ring, sector });
        let at = |rmid: f32| (big_r + rmid * big_r * a.sin(), big_r - rmid * big_r * a.cos());
        let top = if view.outer { OUTER } else { 1.0 };
        let (cx, cy) = at((HUB + top) / 2.0 + 0.03);
        let colour = if lit(0) { TEXT_LIT } else { TEXT };
        draw_text(&mut img, &short(&labels.inner[sector]), cx, cy, scale, colour);
        if view.outer
            && let Some(o) = &labels.outer[sector]
        {
            // The outer ring is thin: one letter, and the whole name under the disc when picked.
            let (cx, cy) = at((OUTER + 1.0) / 2.0);
            let colour = if lit(1) { TEXT_LIT } else { TEXT };
            draw_text(&mut img, &short(o).chars().take(1).collect::<String>(), cx, cy, scale, colour);
        }
    }
    if let Some(s) = picked
        && let Some(full) = labels.full(s)
    {
        let y = size as f32 + (panel_height(size) - size) as f32 / 2.0;
        draw_text(&mut img, &short(full), big_r, y, scale, TEXT_LIT);
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Labels {
        Labels::of(&Layout::default_rs3())
    }

    /// The pixel at disc coordinates (`ux`, `uy`) in -1..=1, y down.
    fn at(img: &Image, ux: f32, uy: f32) -> [u8; 4] {
        let r = img.w as f32 / 2.0;
        let (px, py) = ((r + ux * r) as u32, (r + uy * r) as u32);
        let i = ((py * img.w + px) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    }

    /// A point inside `sector` (0 up, clockwise) at radius `r`, off the label.
    fn in_sector(sector: usize, r: f32) -> (f32, f32) {
        let a = (sector as f32 * 45.0 + 11.0).to_radians();
        (r * a.sin(), -r * a.cos())
    }

    fn view(sel: Option<Sel>, fired: Option<Sel>) -> WheelView {
        WheelView {
            visible: true,
            sel,
            fired,
            outer: false,
        }
    }

    #[test]
    fn the_rose_is_a_translucent_red_disc_with_the_picked_sector_brighter() {
        let sel = Sel { ring: 0, sector: 2 };
        let img = render(&view(Some(sel), None), &labels(), 400);
        assert_eq!((img.w, img.h), (400, panel_height(400)));
        // Outside the disc: transparent. Inside an unlit sector: the base red, translucent.
        assert_eq!(at(&img, 0.97, -0.97)[3], 0);
        let (x, y) = in_sector(5, 0.88);
        let base = at(&img, x, y);
        assert_eq!(base, BASE);
        assert!(base[0] > 150 && base[1] < 60 && base[3] < 255, "red and translucent");
        // The picked sector (east) is the lit, brighter red.
        let (x, y) = in_sector(2, 0.88);
        assert_eq!(at(&img, x, y), LIT);
        assert!(LIT[0] > BASE[0] && LIT[3] > BASE[3]);
    }

    #[test]
    fn dark_bars_split_the_sectors_and_a_hub_with_notches_sits_in_the_middle() {
        let img = render(&view(None, None), &labels(), 400);
        // On the border between north and north-east (22.5 degrees): a bar.
        let a = 22.5_f32.to_radians();
        let (x, y) = (0.8 * a.sin(), -0.8 * a.cos());
        let bar = at(&img, x, y);
        assert!(bar[0] < 70 && bar[3] > BASE[3], "a dark bar: {bar:?}");
        // The hub is dark; a notch points north inside it.
        assert_eq!(at(&img, 0.0, 0.0), HUB_FILL);
        assert_eq!(at(&img, 0.0, -0.13), NOTCH);
        // The picked sector lights its notch.
        let lit = render(&view(Some(Sel { ring: 0, sector: 0 }), None), &labels(), 400);
        assert_eq!(at(&lit, 0.0, -0.13), NOTCH_LIT);
    }

    #[test]
    fn labels_are_small_white_text_and_the_picked_name_is_written_under_the_disc() {
        let sel = Sel { ring: 0, sector: 3 };
        let img = render(&view(Some(sel), None), &labels(), 400);
        let white = img.rgba.chunks(4).filter(|p| *p == TEXT_LIT).count();
        let dim = img.rgba.chunks(4).filter(|p| *p == TEXT).count();
        assert!(white > 20 && dim > 100, "lit label, dim labels: {white} {dim}");
        // The caption row holds white pixels only for a pick.
        let caption = |img: &Image| {
            img.rgba[(img.w * (img.h - 14) * 4) as usize..]
                .chunks(4)
                .any(|p| p == TEXT_LIT)
        };
        assert!(caption(&img));
        assert!(!caption(&render(&view(None, None), &labels(), 400)));
    }

    #[test]
    fn a_fired_entry_flashes_and_nothing_is_lit_untouched() {
        let s = Sel { ring: 0, sector: 0 };
        let img = render(&view(Some(s), Some(s)), &labels(), 400);
        let (x, y) = in_sector(0, 0.88);
        assert_eq!(at(&img, x, y), FIRED);
        let img = render(&view(None, None), &labels(), 400);
        assert!(!img.rgba.chunks(4).any(|p| p == LIT || p == FIRED));
    }

    #[test]
    fn the_outer_ring_is_drawn_only_when_there_is_one() {
        let l = Layout::default_rs3().with_mods("[Engine.Input]\nT=Action_EX\n");
        let lab = Labels::of(&l);
        let mut v = view(Some(Sel { ring: 1, sector: 0 }), None);
        v.outer = true;
        let img = render(&v, &lab, 400);
        let (x, y) = in_sector(0, 0.92);
        assert_eq!(at(&img, x, y), LIT, "the outer north entry is lit");
        // An unbound outer entry is dark and never lit.
        v.sel = Some(Sel { ring: 1, sector: 4 });
        let img = render(&v, &lab, 400);
        let (x, y) = in_sector(4, 0.92);
        assert_eq!(at(&img, x, y), UNBOUND);
        // The ring is split from the inner ring by a bar.
        let split = at(&img, 0.0, -OUTER);
        assert!(split[0] < 80, "a bar between the rings: {split:?}");
    }

    #[test]
    fn names_are_short_and_the_rose_sits_in_the_middle_of_the_window() {
        assert_eq!(short("GoCodeZulu"), "Zulu");
        assert_eq!(short("RegroupOnMe"), "Fall in");
        assert_eq!(short("SnipersFree_EX"), "SnipersFr");
        let size = size_for((1920, 1080));
        assert!((280..=560).contains(&size) && size.is_multiple_of(2));
        let (x, y) = position_for((1920, 1080), size);
        assert_eq!((x + size / 2, y + size / 2), (960, 540), "the disc's centre is the screen's");
        assert_eq!(size_for((640, 480)), 280);
    }
}
