//! The dev overlay (F10, unless the player chose another key): a text panel drawn by the host over the game's image in the window
//! (never into the game's back buffer, so screenshots and marks don't include it).

use font8x8::UnicodeFonts;

use super::frames::FrameStats;
use crate::Image;
use crate::keys::functions::Function;
use rs3_pad::Key;

const BG: [u8; 4] = [0, 0, 0, 160];
const FG: [u8; 4] = [255, 255, 255, 255];

/// `lines` in an 8x8 font scaled by `scale`, with one glyph of padding all round, on a
/// translucent black panel. Characters outside ASCII are drawn as `?`.
pub fn render(lines: &[String], scale: u32) -> Image {
    let scale = scale.max(1);
    let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u32;
    let (w, h) = ((cols + 2) * 8 * scale, (lines.len() as u32 + 2) * 8 * scale);
    let mut rgba: Vec<u8> = BG.iter().copied().cycle().take((w * h * 4) as usize).collect();
    for (row, line) in lines.iter().enumerate() {
        draw_text(&mut rgba, w, 8 * scale, (row as u32 + 1) * 8 * scale, line, scale, FG);
    }
    Image { w, h, rgba }
}

/// Where [`notice`] is shown in the window, in from the corner. It leaves as much free on the other side.
pub const NOTICE_AT: u32 = 16;

/// A few sentences for the player, in lines that fit the host window at [`NOTICE_AT`].
pub fn notice(text: &str, host: (u32, u32)) -> Image {
    let room = (host.0.saturating_sub(2 * NOTICE_AT), host.1.saturating_sub(2 * NOTICE_AT));
    let cols = (room.0 / 8).saturating_sub(2).clamp(20, 60);
    let lines = crate::testrun::card::wrap(text, cols as usize);
    render(&lines, scale_for(&lines, room))
}

/// Draws `text` in the 8x8 font scaled by `scale` with its top-left corner at pixel (`x`, `y`) of an
/// RGBA image `w` pixels wide. Characters outside ASCII are drawn as `?`; pixels outside the image
/// are left out.
pub(crate) fn draw_text(rgba: &mut [u8], w: u32, x: u32, y: u32, text: &str, scale: u32, fg: [u8; 4]) {
    for (col, c) in text.chars().enumerate() {
        let c = if c.is_ascii() { c } else { '?' };
        let Some(glyph) = font8x8::BASIC_FONTS.get(c) else {
            continue;
        };
        for (gy, bits) in glyph.iter().enumerate() {
            for gx in 0..8 {
                if bits & (1 << gx) == 0 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let px = x + col as u32 * 8 * scale + gx * scale + sx;
                        let py = y + gy as u32 * scale + sy;
                        let i = ((py * w + px) * 4) as usize;
                        if px < w && i + 4 <= rgba.len() {
                            rgba[i..i + 4].copy_from_slice(&fg);
                        }
                    }
                }
            }
        }
    }
}

/// The largest scale (2 on tall windows, else 1) at which `lines` fit the host window.
pub fn scale_for(lines: &[String], host: (u32, u32)) -> u32 {
    let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u32;
    let fits = |s: u32| (cols + 2) * 8 * s <= host.0 && (lines.len() as u32 + 2) * 8 * s <= host.1;
    if host.1 >= 900 && fits(2) { 2 } else { 1 }
}

/// The panel's SMAA line: on or off, the frames it ran on, and its GPU time when measured
/// (`RS3_SMAA_TIMING=1`).
pub fn smaa_line() -> String {
    let (timed, ns, max) = d3d8::tuning::smaa_gpu_ns();
    let on = if d3d8::tuning::smaa() { "on" } else { "off" };
    let frames = d3d8::tuning::smaa_frames();
    if timed > 0 {
        format!(
            "smaa: {on}, {frames} frames, gpu {:.2} ms mean {:.2} max",
            ns as f64 / timed as f64 / 1e6,
            max as f64 / 1e6
        )
    } else {
        format!("smaa: {on}, {frames} frames")
    }
}

/// The panel's text.
pub fn lines(
    stats: &FrameStats,
    audio: &dsound::Stats,
    latency_ms: f64,
    pad: &str,
    hud: &str,
    last_mark: Option<u32>,
    window_keys: &[(&'static Function, Option<Key>)],
) -> Vec<String> {
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    let p = &stats.mean;
    let mut out = vec![
        format!(
            "{:5.1} fps  frame p50 {:.1} p95 {:.1} max {:.1} ms",
            stats.fps, stats.p50_ms, stats.p95_ms, stats.max_ms
        ),
        format!(
            "game {:.1}  present {:.1}  jit {:.1}  timers {:.1}  threads {:.1}  audio {:.1}  limit {:.1} ms",
            ms(p.game),
            ms(p.present),
            ms(p.jit),
            ms(p.timers),
            ms(p.threads),
            ms(p.audio),
            ms(p.limit)
        ),
        format!(
            "audio: {} gaps, {} underrun frames, latency {:.0} ms, peak {:.2}",
            audio.dropouts, audio.underruns, latency_ms, audio.peak
        ),
        format!("pad: {pad}"),
        smaa_line(),
        hud.to_owned(),
    ];
    out.extend(keys_line(last_mark, window_keys));
    out
}

/// `last mark: 0003  (F12 marks, F10 hides)`, with what there is of it.
fn keys_line(last_mark: Option<u32>, window_keys: &[(&'static Function, Option<Key>)]) -> Option<String> {
    let does = |action: &str, what: &str| {
        let key = window_keys.iter().find(|(f, _)| f.action == action)?.1?;
        Some(format!("{} {what}", key.shown()))
    };
    let keys: Vec<String> = [does("screenshot", "marks"), does("panel", "hides")].into_iter().flatten().collect();
    let keys = keys.join(", ");
    match last_mark {
        Some(n) if keys.is_empty() => Some(format!("last mark: {n:04}")),
        Some(n) => Some(format!("last mark: {n:04}  ({keys})")),
        None => Some(keys).filter(|k| !k.is_empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Keys;

    #[test]
    fn the_panel_names_the_keys_that_there_are() {
        let line = |mark, window: &[(&'static str, Option<Key>)]| {
            keys_line(mark, &Keys::AsIs(window.iter().copied().collect()).of_window())
        };
        assert_eq!(line(None, &[]).unwrap(), "F12 marks, F10 hides");
        assert_eq!(line(Some(3), &[("panel", Some(Key::ScrollLock))]).unwrap(), "last mark: 0003  (F12 marks, Scroll Lock hides)");
        assert_eq!(line(Some(3), &[("screenshot", None)]).unwrap(), "last mark: 0003  (F10 hides)");
        assert_eq!(line(Some(3), &[("screenshot", None), ("panel", None)]).unwrap(), "last mark: 0003");
        assert_eq!(line(None, &[("screenshot", None), ("panel", None)]), None);
    }

    /// At its place it ends inside the smallest window we open.
    #[test]
    fn the_notice_of_a_software_driver_fits_the_window() {
        let fits = |host: (u32, u32)| {
            let img = notice(&d3d8::software_notice(), host);
            assert!(img.w + 32 <= host.0 && img.h + 32 <= host.1, "{}x{} in {host:?}", img.w, img.h);
            img.w
        };
        for host in [(320, 240), (640, 480), (1920, 1080)] {
            fits(host);
        }
        // The large letters alone would fit from here on, but not with what stays free beside them.
        let large = fits((1920, 1080));
        for free in [0, 16, 31] {
            assert_eq!(fits((large + free, 1000)), large / 2, "{free} pixels to spare");
        }
        assert_eq!(fits((large + 32, 1000)), large);
    }
}
