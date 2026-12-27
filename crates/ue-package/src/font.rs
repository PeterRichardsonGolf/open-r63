//! The game's bitmap fonts: `Font` exports, whose glyphs are boxes in texture pages.

use crate::error::{PackageError, Result};
use crate::package::Package;
use crate::props::object_ref;
use crate::tables::{ObjRef, non_negative};
use crate::texture::{Rgba, object_body, read_texture};

/// Most texture pages accepted. The game's fonts have up to 4; the limit keeps a file that
/// names one large page many times from filling the memory.
const MAX_PAGES: usize = 16;

/// A bitmap font at its one native size.
#[derive(Debug, Clone)]
pub struct Font {
    /// Height in pixels of every line, accents and descenders included.
    pub line_height: u32,
    chars_per_page: usize,
    pages: Vec<Page>,
}

#[derive(Debug, Clone)]
struct Page {
    w: usize,
    /// One byte a texel: how much of it the glyph covers.
    coverage: Vec<u8>,
    glyphs: Vec<Glyph>,
}

/// A glyph's box in its page, in texels.
#[derive(Debug, Clone, Copy)]
struct Glyph {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// Codes that are real characters in the game's caps fonts, as inclusive Latin-1 ranges.
///
/// Every other code has a box too, but it holds a hollow placeholder, nothing, or a picture
/// that differs from size to size, and nothing in the file says so. This is a list because
/// comparing with the placeholder's pixels is not reliable: they vary from code to code in
/// some fonts, and the blank codes would pass.
const REAL_CODES: [(u32, u32); 5] = [
    (0x20, 0x7E),
    (0xA1, 0xA9),
    (0xAE, 0xB1),
    (0xB4, 0xB8),
    (0xBF, 0xFF),
];

/// Reads a `Font` export and its texture pages. Fonts with a character remap (the console's)
/// are not supported.
pub fn read_font(pkg: &Package, export: usize) -> Result<Font> {
    let (_, mut r) = object_body(pkg, export, "Font")?;
    let invalid = |offset, reason: String| PackageError::Invalid { offset, reason };

    let at = r.pos();
    let page_count = non_negative(&mut r, "page count")?;
    if page_count > MAX_PAGES {
        return Err(invalid(at, format!("font with {page_count} pages")));
    }
    let mut pages = Vec::with_capacity(page_count);
    for _ in 0..page_count {
        let at = r.pos();
        let ObjRef::Export(texture) = object_ref(pkg, &mut r)? else {
            return Err(invalid(at, "font page without a texture".into()));
        };
        let texture = read_texture(pkg, texture)?;
        let glyph_count = non_negative(&mut r, "glyph count")?;
        let boxes_at = r.pos();
        let boxes = r.bytes(glyph_count.saturating_mul(16))?;
        let mut glyphs = Vec::with_capacity(glyph_count);
        for (i, b) in boxes.as_chunks::<16>().0.iter().enumerate() {
            let [x, y, w, h] = std::array::from_fn(|n| {
                i32::from_le_bytes(std::array::from_fn(|byte| b[n * 4 + byte]))
            });
            let inside = |start: i32, len: i32, side: u32| {
                start >= 0 && len >= 0 && i64::from(start) + i64::from(len) <= i64::from(side)
            };
            if !inside(x, w, texture.w) || !inside(y, h, texture.h) {
                let reason = format!("glyph box {x},{y} {w}x{h} is outside its page");
                return Err(invalid(boxes_at + i * 16, reason));
            }
            glyphs.push(Glyph {
                x: x as usize,
                y: y as usize,
                w: w as usize,
                h: h as usize,
            });
        }
        pages.push(Page {
            w: texture.w as usize,
            coverage: texture.px.iter().skip(3).step_by(4).copied().collect(),
            glyphs,
        });
    }

    let at = r.pos();
    let chars_per_page = r.i32()?;
    if chars_per_page <= 0 {
        let reason = format!("{chars_per_page} characters per font page");
        return Err(invalid(at, reason));
    }
    let remap_count = non_negative(&mut r, "remap count")?;
    r.bytes(remap_count.saturating_mul(4))?;
    let at = r.pos();
    if r.i32()? != 0 {
        return Err(invalid(at, "font with a character remap".into()));
    }

    let heights = pages.iter().flat_map(|p| &p.glyphs).map(|g| g.h);
    Ok(Font {
        line_height: heights.max().unwrap_or(0) as u32,
        chars_per_page: chars_per_page as usize,
        pages,
    })
}

impl Font {
    fn glyph(&self, c: char) -> Option<(&Page, Glyph)> {
        let code = u32::from(c);
        if !REAL_CODES.iter().any(|&(a, b)| (a..=b).contains(&code)) {
            return None;
        }
        let page = self.pages.get(code as usize / self.chars_per_page)?;
        let glyph = *page.glyphs.get(code as usize % self.chars_per_page)?;
        (glyph.w > 0 && glyph.h > 0).then_some((page, glyph))
    }

    /// Draws one line of text: white, with the glyphs' coverage as alpha, so the caller
    /// supplies the colour. Every pixel of a glyph becomes a square of `scale` pixels.
    /// `tracking` is the space between two glyphs in pixels of the result; `scale` does not
    /// change it.
    ///
    /// `None` if the font has no glyph for a character, or if `scale` is 0.
    pub fn render(&self, text: &str, tracking: u32, scale: u32) -> Option<Rgba> {
        if scale == 0 {
            return None;
        }
        let (tracking, scale) = (tracking as usize, scale as usize);
        let glyphs = text
            .chars()
            .map(|c| self.glyph(c))
            .collect::<Option<Vec<_>>>()?;
        let w = glyphs.iter().map(|(_, g)| g.w * scale).sum::<usize>()
            + tracking * glyphs.len().saturating_sub(1);
        let h = self.line_height as usize * scale;

        let mut px = [255, 255, 255, 0].repeat(w * h);
        let mut left = 0;
        for (page, g) in glyphs {
            for y in 0..g.h * scale {
                let from = (g.y + y / scale) * page.w + g.x;
                for x in 0..g.w * scale {
                    px[(y * w + left + x) * 4 + 3] = page.coverage[from + x / scale];
                }
            }
            left += g.w * scale + tracking;
        }
        Some(Rgba {
            w: u32::try_from(w).ok()?,
            h: u32::try_from(h).ok()?,
            px,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::write_index;
    use crate::texture::fixtures::{FONT, PALETTE, TEXTURE, package, palette, texture};

    const CHARS: usize = 128;
    type Rect = [i32; 4];

    /// The boxes of a page whose glyphs are all empty except `given`.
    fn page(given: &[(u8, Rect)]) -> Vec<Rect> {
        let mut boxes = vec![[0; 4]; CHARS];
        for &(code, b) in given {
            boxes[code as usize % CHARS] = b;
        }
        boxes
    }

    /// A font payload; each page is an object number and its boxes.
    fn font(pages: &[(u8, Vec<Rect>)], chars_per_page: i32, remapped: i32) -> Vec<u8> {
        let mut p = vec![0]; // end of the properties
        write_index(&mut p, pages.len() as i32);
        for (object, boxes) in pages {
            p.push(*object);
            write_index(&mut p, boxes.len() as i32);
            for v in boxes.iter().flatten() {
                p.extend_from_slice(&v.to_le_bytes());
            }
        }
        p.extend_from_slice(&chars_per_page.to_le_bytes());
        p.push(0); // no remap entries
        p.extend_from_slice(&remapped.to_le_bytes());
        p
    }

    /// A package whose export 0 is the font. Page texture (object 2) is 4x2 texels:
    /// ```text
    /// 10 20 30 40
    /// 50 60 70 80
    /// ```
    fn with_font(payload: &[u8]) -> Package {
        package(|[_, t, _]| {
            let texels = [1, 2, 3, 4, 5, 6, 7, 8];
            let greys: Vec<_> = (0..9).map(|i| [i * 10; 4]).collect();
            [
                (FONT, "F", payload.to_vec()),
                (TEXTURE, "Page", texture(t, None, Some(3), (4, 2), &texels)),
                (PALETTE, "Greys", palette(&greys)),
            ]
        })
    }

    fn read(payload: &[u8]) -> Result<Font> {
        read_font(&with_font(payload), 0)
    }

    /// A is 1 texel wide, B is 2; both are 2 high. 0x7F and 0xC0 (page 1) have boxes too.
    fn sample() -> Vec<u8> {
        let a = [0, 0, 1, 2];
        let first = page(&[(b'A', a), (b'B', [2, 0, 2, 2]), (0x7F, a)]);
        let second = page(&[(0xC0, [1, 0, 1, 2]), (0x85, a)]);
        font(&[(2, first), (2, second)], CHARS as i32, 0)
    }

    fn alphas(p: &Rgba) -> Vec<u8> {
        p.px.iter().skip(3).step_by(4).copied().collect()
    }

    #[test]
    fn renders_glyphs_with_tracking() {
        let f = read(&sample()).unwrap();
        assert_eq!(f.line_height, 2);
        let p = f.render("AB", 1, 1).unwrap();
        assert_eq!((p.w, p.h), (1 + 1 + 2, 2));
        assert_eq!(alphas(&p), [10, 0, 30, 40, 50, 0, 70, 80]);
        // White everywhere, clear parts included, so that tinted edges do not turn dark.
        assert!(p.px.chunks(4).all(|c| c[..3] == [255; 3]));
        assert_eq!(f.render("AB", 0, 1).unwrap().w, 3);
    }

    #[test]
    fn scale_doubles_each_pixel() {
        let f = read(&sample()).unwrap();
        let p = f.render("AB", 0, 2).unwrap();
        assert_eq!((p.w, p.h), (6, 4));
        let top = [10, 10, 30, 30, 40, 40];
        let bottom = [50, 50, 70, 70, 80, 80];
        assert_eq!(alphas(&p), [top, top, bottom, bottom].concat());
        assert!(f.render("AB", 1, 0).is_none());
    }

    #[test]
    fn tracking_is_not_scaled() {
        let f = read(&sample()).unwrap();
        let p = f.render("AB", 1, 2).unwrap();
        assert_eq!((p.w, p.h), (7, 4));
        let top = [10, 10, 0, 30, 30, 40, 40];
        let bottom = [50, 50, 0, 70, 70, 80, 80];
        assert_eq!(alphas(&p), [top, top, bottom, bottom].concat());
    }

    #[test]
    fn second_page_is_latin_1() {
        let f = read(&sample()).unwrap();
        assert_eq!(alphas(&f.render("À", 0, 1).unwrap()), [20, 60]);
    }

    #[test]
    fn missing_glyph_is_none() {
        let f = read(&sample()).unwrap();
        // No box in this font; the placeholder codes 7F and 85, which have one; not Latin-1.
        for text in ["C", "AC", "A\u{7F}", "\u{85}", "A…", "→"] {
            assert!(f.render(text, 1, 1).is_none(), "{text:?}");
        }
    }

    #[test]
    fn empty_text_is_an_empty_picture() {
        let p = read(&sample()).unwrap().render("", 1, 1).unwrap();
        assert_eq!((p.w, p.h, p.px.len()), (0, 2, 0));
    }

    #[test]
    fn page_without_a_texture_is_error() {
        assert!(read(&font(&[(0, page(&[]))], CHARS as i32, 0)).is_err());
    }

    #[test]
    fn box_outside_its_page_is_error() {
        for b in [
            [3, 0, 2, 2],
            [0, 1, 1, 2],
            [-1, 0, 1, 1],
            [i32::MAX, 0, i32::MAX, 1],
        ] {
            let p = font(&[(2, page(&[(b'A', b)]))], CHARS as i32, 0);
            assert!(read(&p).is_err(), "{b:?}");
        }
    }

    #[test]
    fn absurd_counts_are_errors() {
        for chars_per_page in [0, -1] {
            assert!(read(&font(&[(2, page(&[]))], chars_per_page, 0)).is_err());
        }
        let count = |before: &[u8], n: i32| {
            let mut p = before.to_vec();
            write_index(&mut p, n);
            p.extend_from_slice(&[2; 40]);
            read(&p).unwrap_err()
        };
        for n in [-1, i32::MAX] {
            count(&[0], n); // pages
            count(&[0, 1, 2], n); // glyphs of page 0
        }
        let e = read(&font(&vec![(2, vec![]); MAX_PAGES + 1], 64, 0)).unwrap_err();
        assert!(e.to_string().contains("pages"), "{e}");
    }

    #[test]
    fn remapped_font_is_error() {
        let e = read(&font(&[(2, page(&[]))], CHARS as i32, 1)).unwrap_err();
        assert!(e.to_string().contains("remap"), "{e}");
    }

    #[test]
    fn cut_off_font_is_error() {
        let whole = sample();
        for len in 0..whole.len() {
            assert!(read(&whole[..len]).is_err(), "cut at {len}");
        }
    }

    #[test]
    fn another_class_is_error() {
        assert!(read_font(&with_font(&sample()), 1).is_err());
    }
}
