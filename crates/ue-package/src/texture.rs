//! Pictures: the first mip of a `Texture` export, and the plain TGA files of the menu art.

use crate::error::{PackageError, Result};
use crate::package::Package;
use crate::props::{PropertyTag, object_ref, read_leading_block};
use crate::reader::Reader;
use crate::tables::{ObjRef, non_negative};

/// A picture: rows from the top, 4 bytes a pixel (R, G, B, A), alpha not multiplied in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// Values of a texture's `Format` property that can be decoded.
const FORMAT_P8: u8 = 0;
const FORMAT_DXT1: u8 = 3;
const FORMAT_DXT5: u8 = 8;

fn invalid(offset: usize, reason: impl Into<String>) -> PackageError {
    PackageError::Invalid {
        offset,
        reason: reason.into(),
    }
}

/// The properties of `export`, which must be of class `class`, and a reader at the data after
/// them. The reader stops at the end of the export.
pub(crate) fn object_body<'p>(
    pkg: &'p Package,
    export: usize,
    class: &str,
) -> Result<(Vec<PropertyTag>, Reader<'p>)> {
    let e = pkg.exports.get(export).ok_or(PackageError::BadIndex {
        offset: pkg.summary.export_offset as usize,
        what: "export",
        value: export as i64,
    })?;
    let start = e.serial_offset as usize;
    let found = pkg.class_name(ObjRef::Export(export));
    if !found.eq_ignore_ascii_case(class) {
        let path = pkg.object_path(ObjRef::Export(export));
        return Err(invalid(
            start,
            format!("{path} is a {found}, not a {class}"),
        ));
    }
    let block = read_leading_block(pkg, export)?;
    let data = &pkg.data()[..start + e.serial_size as usize];
    Ok((block.tags, Reader::at(data, block.end)))
}

/// Decodes the first (largest) mip of a `Texture` export. Reads P8, DXT1 and DXT5.
pub fn read_texture(pkg: &Package, export: usize) -> Result<Rgba> {
    let (tags, mut r) = object_body(pkg, export, "Texture")?;
    let value_of = |name: &str| {
        let tag = tags.iter().find(|t| t.name.eq_ignore_ascii_case(name))?;
        Some(r.clone_at(tag.value_offset))
    };
    let format = match value_of("Format") {
        Some(mut v) => v.u8()?,
        None => FORMAT_P8,
    };
    let palette = match value_of("Palette") {
        Some(mut v) => object_ref(pkg, &mut v)?,
        None => ObjRef::Null,
    };

    let start = r.pos();
    if non_negative(&mut r, "mip count")? == 0 {
        return Err(invalid(start, "texture without a mip"));
    }
    let end = r.u32()?;
    let len = non_negative(&mut r, "mip size")?;
    let data_at = r.pos();
    let data = r.bytes(len)?;
    if r.pos() != end as usize {
        let reason = format!("mip data ends at {}, not at the stated {end}", r.pos());
        return Err(invalid(data_at, reason));
    }
    let size_at = r.pos();
    let (w, h) = (r.i32()?, r.i32()?);
    if w <= 0 || h <= 0 {
        return Err(invalid(size_at, format!("mip of {w}x{h}")));
    }
    let (w, h) = (w as u32, h as u32);

    let blocks = u64::from(w.div_ceil(4)) * u64::from(h.div_ceil(4));
    let expected = match format {
        FORMAT_P8 => u64::from(w) * u64::from(h),
        FORMAT_DXT1 => blocks * 8,
        FORMAT_DXT5 => blocks * 16,
        _ => return Err(invalid(start, format!("texture format {format}"))),
    };
    // From here on the size of the picture is bounded by the bytes in the file.
    if len as u64 != expected {
        let reason = format!("{len} bytes for a {w}x{h} mip of format {format}");
        return Err(invalid(data_at, reason));
    }
    let px = match format {
        FORMAT_P8 => {
            let ObjRef::Export(palette) = palette else {
                return Err(invalid(start, "palette texture without a palette"));
            };
            let colours = read_palette(pkg, palette)?;
            let mut px = Vec::with_capacity(len * 4);
            for (i, &texel) in data.iter().enumerate() {
                let colour = colours.get(usize::from(texel)).ok_or_else(|| {
                    invalid(data_at + i, format!("texel {texel} is past the palette"))
                })?;
                px.extend_from_slice(colour);
            }
            px
        }
        FORMAT_DXT1 => decode_blocks::<8>(data, w as usize, h as usize, dxt1_block),
        _ => decode_blocks::<16>(data, w as usize, h as usize, dxt5_block),
    };
    Ok(Rgba { w, h, px })
}

fn read_palette(pkg: &Package, export: usize) -> Result<&[[u8; 4]]> {
    let (_, mut r) = object_body(pkg, export, "Palette")?;
    let count = non_negative(&mut r, "palette count")?;
    let bytes = r.bytes(count.saturating_mul(4))?;
    Ok(bytes.as_chunks::<4>().0)
}

/// The 16 texels of a block, row by row.
type Block = [[u8; 4]; 16];

/// Puts 4x4 blocks together; parts of a block outside the picture are dropped.
fn decode_blocks<const N: usize>(
    data: &[u8],
    w: usize,
    h: usize,
    decode: fn(&[u8; N]) -> Block,
) -> Vec<u8> {
    let mut px = vec![0; w * h * 4];
    let across = w.div_ceil(4);
    for (i, block) in data.as_chunks::<N>().0.iter().enumerate() {
        let (left, top) = (i % across * 4, i / across * 4);
        for (t, texel) in decode(block).iter().enumerate() {
            let (x, y) = (left + t % 4, top + t / 4);
            if x < w && y < h {
                let at = (y * w + x) * 4;
                px[at..at + 4].copy_from_slice(texel);
            }
        }
    }
    px
}

fn dxt1_block(b: &[u8; 8]) -> Block {
    colour_block(b, true)
}

fn dxt5_block(b: &[u8; 16]) -> Block {
    let (alpha, colour) = b.split_at(8);
    let mut out = colour_block(colour.try_into().expect("8 of 16 bytes"), false);
    let (a0, a1) = (u32::from(alpha[0]), u32::from(alpha[1]));
    let codes = alpha[2..]
        .iter()
        .rev()
        .fold(0u64, |v, &b| v << 8 | u64::from(b));
    for (i, texel) in out.iter_mut().enumerate() {
        let code = (codes >> (3 * i) & 7) as u32;
        texel[3] = match code {
            0 => a0,
            1 => a1,
            _ if a0 > a1 => ((8 - code) * a0 + (code - 1) * a1) / 7,
            6 => 0,
            7 => 255,
            _ => ((6 - code) * a0 + (code - 1) * a1) / 5,
        } as u8;
    }
    out
}

/// The colour part of a DXT block. `three_colours`: ends in rising order mean three colours
/// and a clear one (DXT1 only).
fn colour_block(b: &[u8; 8], three_colours: bool) -> Block {
    let ends = [
        u16::from_le_bytes([b[0], b[1]]),
        u16::from_le_bytes([b[2], b[3]]),
    ];
    let [c0, c1] = ends.map(|c| {
        let (r, g, b) = (c >> 11, c >> 5 & 63, c & 31);
        [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
    });
    let mix = |m0: u16, m1: u16| {
        let [r, g, b] = [0, 1, 2].map(|i| ((m0 * c0[i] + m1 * c1[i]) / (m0 + m1)) as u8);
        [r, g, b, 255]
    };
    let colours = if three_colours && ends[0] <= ends[1] {
        [mix(1, 0), mix(0, 1), mix(1, 1), [0; 4]]
    } else {
        [mix(1, 0), mix(0, 1), mix(2, 1), mix(1, 2)]
    };
    let codes = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| colours[(codes >> (2 * i) & 3) as usize])
}

/// Decodes an uncompressed true-colour TGA file with 24 or 32 bits a pixel.
pub fn read_tga(bytes: &[u8]) -> Result<Rgba> {
    let mut r = Reader::new(bytes);
    let id_len = r.u8()?;
    let (colour_map, kind) = (r.u8()?, r.u8()?);
    r.bytes(9)?; // colour map and origin, not used
    let (w, h) = (r.u16()?, r.u16()?);
    let (bits, descriptor) = (r.u8()?, r.u8()?);
    if colour_map != 0 || kind != 2 {
        let reason = format!("TGA of type {kind} with colour map {colour_map}");
        return Err(invalid(1, reason));
    }
    if w == 0 || h == 0 {
        return Err(invalid(12, format!("TGA of {w}x{h}")));
    }
    // Low bits of the descriptor: alpha bits a pixel. 0x20: the first row is the top one.
    let has_alpha = match (bits, descriptor & !0x20) {
        (24 | 32, 0) => false,
        (32, 8) => true,
        _ => {
            let reason = format!("TGA with {bits} bits a pixel, descriptor {descriptor:#04x}");
            return Err(invalid(16, reason));
        }
    };
    let top_down = descriptor & 0x20 != 0;
    r.bytes(usize::from(id_len))?;

    let texel = usize::from(bits / 8);
    let row = usize::from(w) * texel;
    let data = r.bytes(row * usize::from(h))?;
    let mut px = Vec::with_capacity(data.len() / texel * 4);
    let mut push = |row: &[u8]| {
        for t in row.chunks_exact(texel) {
            px.extend_from_slice(&[t[2], t[1], t[0], if has_alpha { t[3] } else { 255 }]);
        }
    };
    if top_down {
        data.chunks_exact(row).for_each(&mut push);
    } else {
        data.chunks_exact(row).rev().for_each(&mut push);
    }
    Ok(Rgba {
        w: w.into(),
        h: h.into(),
        px,
    })
}

/// Packages with textures, made of synthetic bytes.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::testing::{PackageBuilder, write_index};

    pub const TEXTURE: i32 = -1;
    pub const PALETTE: i32 = -2;
    pub const FONT: i32 = -3;

    /// Builds a package of `(class, name, payload)` exports. `exports` gets the file offset of
    /// each export's payload, because a mip stores an absolute offset.
    pub fn package<const N: usize>(
        exports: impl Fn([usize; N]) -> [(i32, &'static str, Vec<u8>); N],
    ) -> Package {
        let build = |offsets| {
            let mut b = PackageBuilder::new(13)
                .name("None", 0)
                .name("Format", 0)
                .name("Palette", 0)
                .import("Core", "Class", 0, "Texture")
                .import("Core", "Class", 0, "Palette")
                .import("Core", "Class", 0, "Font");
            for (class, name, payload) in exports(offsets) {
                b = b.export(class, 0, 0, name, 0, &payload);
            }
            Package::from_bytes(b.build()).unwrap()
        };
        let first = build([0; N]);
        build(std::array::from_fn(|i| {
            first.exports[i].serial_offset as usize
        }))
    }

    /// A texture payload with one mip. `palette` is an object number (export 0 is 1).
    pub fn texture(
        at: usize,
        format: Option<u8>,
        palette: Option<u8>,
        (w, h): (i32, i32),
        data: &[u8],
    ) -> Vec<u8> {
        let mut p = Vec::new();
        if let Some(f) = format {
            p.extend_from_slice(&[1, 0x01, f]);
        }
        if let Some(o) = palette {
            p.extend_from_slice(&[2, 0x05, o]);
        }
        p.extend_from_slice(&[0, 1]); // end of the properties, one mip
        let mut size = Vec::new();
        write_index(&mut size, data.len() as i32);
        let end = at + p.len() + 4 + size.len() + data.len();
        p.extend_from_slice(&(end as u32).to_le_bytes());
        p.extend_from_slice(&size);
        p.extend_from_slice(data);
        p.extend_from_slice(&w.to_le_bytes());
        p.extend_from_slice(&h.to_le_bytes());
        p.extend_from_slice(&[0, 0]);
        p
    }

    pub fn palette(entries: &[[u8; 4]]) -> Vec<u8> {
        let mut p = vec![0];
        write_index(&mut p, entries.len() as i32);
        p.extend(entries.iter().flatten());
        p
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{PALETTE, TEXTURE, package, palette, texture};
    use super::*;
    use crate::testing::write_index;

    fn one(format: u8, size: (i32, i32), data: &[u8]) -> Result<Rgba> {
        let pkg = package(|[at]| [(TEXTURE, "T", texture(at, Some(format), None, size, data))]);
        read_texture(&pkg, 0)
    }

    fn pixel(t: &Rgba, x: usize, y: usize) -> [u8; 4] {
        let i = (y * t.w as usize + x) * 4;
        t.px[i..i + 4].try_into().unwrap()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn palette_texture() {
        let colours = [[1, 2, 3, 4], [10, 20, 30, 40]];
        let pkg = package(|[t, _]| {
            [
                (TEXTURE, "T", texture(t, None, Some(2), (3, 1), &[1, 0, 1])),
                (PALETTE, "P", palette(&colours)),
            ]
        });
        assert_eq!(
            read_texture(&pkg, 0).unwrap(),
            Rgba {
                w: 3,
                h: 1,
                px: [colours[1], colours[0], colours[1]].concat(),
            }
        );
    }

    #[test]
    fn palette_texture_with_an_index_past_the_palette_is_error() {
        let pkg = package(|[t, _]| {
            [
                (TEXTURE, "T", texture(t, Some(0), Some(2), (2, 1), &[0, 2])),
                (PALETTE, "P", palette(&[[0; 4]; 2])),
            ]
        });
        assert!(read_texture(&pkg, 0).is_err());
    }

    #[test]
    fn palette_with_a_count_past_its_data_is_error() {
        let mut lying = vec![0];
        write_index(&mut lying, i32::MAX);
        let pkg = package(|[t, _]| {
            [
                (TEXTURE, "T", texture(t, None, Some(2), (1, 1), &[0])),
                (PALETTE, "P", lying.clone()),
            ]
        });
        assert!(matches!(
            read_texture(&pkg, 0),
            Err(PackageError::Truncated { .. })
        ));
    }

    #[test]
    fn palette_texture_without_a_palette_is_error() {
        assert!(one(0, (1, 1), &[0]).is_err());
        // A palette reference to something that is not a palette: the texture itself.
        let pkg = package(|[t]| [(TEXTURE, "T", texture(t, None, Some(1), (1, 1), &[0]))]);
        assert!(read_texture(&pkg, 0).is_err());
    }

    // Colour ends in 5:6:5 bits, little-endian.
    const RED_565: [u8; 2] = [0x00, 0xF8];
    const BLUE_565: [u8; 2] = [0x1F, 0x00];

    #[test]
    fn dxt1_four_colours() {
        // Red (0xF800) is above blue (0x001F): four opaque colours.
        // Row 0 has the codes 0, 1, 2, 3; the other rows are code 0.
        let data = [&RED_565[..], &BLUE_565, &[0b11_10_01_00, 0, 0, 0]].concat();
        let t = one(3, (4, 4), &data).unwrap();
        assert_eq!((t.w, t.h, t.px.len()), (4, 4, 64));
        assert_eq!(pixel(&t, 0, 0), RED);
        assert_eq!(pixel(&t, 1, 0), BLUE);
        assert_eq!(pixel(&t, 2, 0), [170, 0, 85, 255]);
        assert_eq!(pixel(&t, 3, 0), [85, 0, 170, 255]);
        assert_eq!(pixel(&t, 0, 3), RED);
    }

    #[test]
    fn dxt1_three_colours_and_clear() {
        let data = [&BLUE_565[..], &RED_565, &[0b11_10_01_00, 0, 0, 0]].concat();
        let t = one(3, (4, 4), &data).unwrap();
        assert_eq!(pixel(&t, 1, 0), RED);
        assert_eq!(pixel(&t, 2, 0), [127, 0, 127, 255]);
        assert_eq!(pixel(&t, 3, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn dxt1_size_that_is_not_a_multiple_of_four() {
        let red = [&RED_565[..], &BLUE_565, &[0; 4]].concat();
        let blue = [&RED_565[..], &BLUE_565, &[0x55; 4]].concat();
        let t = one(3, (5, 2), &[red, blue].concat()).unwrap();
        assert_eq!((t.w, t.h, t.px.len()), (5, 2, 40));
        assert_eq!(pixel(&t, 3, 1), RED);
        assert_eq!(pixel(&t, 4, 1), BLUE);
    }

    /// A DXT5 block: alpha ends, 16 alpha codes of 3 bits in `codes`, all texels blue.
    fn dxt5(a0: u8, a1: u8, codes: u64) -> Vec<u8> {
        let mut b = vec![a0, a1];
        b.extend_from_slice(&codes.to_le_bytes()[..6]);
        // Ends in rising order: DXT5 still has four colours, unlike DXT1.
        b.extend_from_slice(&[&BLUE_565[..], &RED_565, &[0, 0, 0, 0b11_00_00_00]].concat());
        b
    }

    #[test]
    fn dxt5_alpha() {
        // Codes 0 to 3 for the first four texels, 7 for texel 5 (crosses a byte).
        let codes = (1 << 3) | (2 << 6) | (3 << 9) | (7 << 15);
        let t = one(8, (4, 4), &dxt5(210, 0, codes)).unwrap();
        let alpha = |x, y| pixel(&t, x, y)[3];
        assert_eq!(
            [alpha(0, 0), alpha(1, 0), alpha(2, 0), alpha(3, 0)],
            [210, 0, 180, 150]
        );
        assert_eq!((alpha(1, 1), alpha(0, 1)), (30, 210));
        assert_eq!(pixel(&t, 0, 0)[..3], [0, 0, 255]);
        assert_eq!(pixel(&t, 3, 3), [170, 0, 85, 210]);
    }

    #[test]
    fn dxt5_alpha_with_fixed_ends() {
        let codes = 2 | (6 << 3) | (7 << 6);
        let t = one(8, (4, 4), &dxt5(50, 100, codes)).unwrap();
        assert_eq!(
            [pixel(&t, 0, 0)[3], pixel(&t, 1, 0)[3], pixel(&t, 2, 0)[3]],
            [60, 0, 255]
        );
    }

    #[test]
    fn unknown_format_is_error() {
        let e = one(200, (1, 1), &[0; 4]).unwrap_err();
        assert!(e.to_string().contains("format 200"), "{e}");
    }

    #[test]
    fn absurd_sizes_are_errors() {
        for size in [
            (i32::MAX, i32::MAX),
            (-4, 4),
            (0, 4),
            (4, 0),
            (8, 4),
            (1, 1),
        ] {
            for format in [0, 3, 8] {
                let pkg = package(|[t, _]| {
                    [
                        (
                            TEXTURE,
                            "T",
                            texture(t, Some(format), Some(2), size, &[0; 32]),
                        ),
                        (PALETTE, "P", palette(&[[0; 4]])),
                    ]
                });
                // 8x4 needs 32 bytes in P8 and in DXT5, so only DXT1 is wrong there.
                if size == (8, 4) && format != 3 {
                    read_texture(&pkg, 0).unwrap();
                } else {
                    assert!(read_texture(&pkg, 0).is_err(), "{size:?} format {format}");
                }
            }
        }
    }

    #[test]
    fn cut_off_texture_is_error() {
        let whole = package(|[t]| [(TEXTURE, "T", texture(t, Some(3), None, (4, 4), &[0; 8]))]);
        read_texture(&whole, 0).unwrap();
        // The last two bytes are the size's bit counts, which the reader does not need.
        let full = whole.export_data(0).len() - 2;
        for len in 0..full {
            let pkg = package(|[t]| {
                let mut p = texture(t, Some(3), None, (4, 4), &[0; 8]);
                p.truncate(len);
                [(TEXTURE, "T", p)]
            });
            assert!(read_texture(&pkg, 0).is_err(), "cut at {len}");
        }
    }

    #[test]
    fn mip_end_that_disagrees_with_its_size_is_error() {
        let pkg = package(|[t]| [(TEXTURE, "T", texture(t + 1, Some(3), None, (4, 4), &[0; 8]))]);
        assert!(read_texture(&pkg, 0).is_err());
    }

    #[test]
    fn texture_without_mips_is_error() {
        let pkg = package(|[_]| [(TEXTURE, "T", vec![0, 0])]);
        assert!(read_texture(&pkg, 0).is_err());
    }

    #[test]
    fn another_class_or_no_such_export_is_error() {
        let pkg = package(|[_]| [(PALETTE, "P", palette(&[]))]);
        let e = read_texture(&pkg, 0).unwrap_err();
        assert!(e.to_string().contains("not a Texture"), "{e}");
        assert!(read_texture(&pkg, 9).is_err());
    }

    fn tga(bits: u8, descriptor: u8, (w, h): (u16, u16), pixels: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 18];
        b[2] = 2;
        b[12..14].copy_from_slice(&w.to_le_bytes());
        b[14..16].copy_from_slice(&h.to_le_bytes());
        b[16] = bits;
        b[17] = descriptor;
        b.extend_from_slice(pixels);
        b
    }

    #[test]
    fn tga_24_bits_bottom_up() {
        // One column: the first row in the file is the bottom one. A footer may follow.
        let t = read_tga(&tga(24, 0, (1, 2), &[1, 2, 3, 4, 5, 6, 99, 99])).unwrap();
        assert_eq!((t.w, t.h), (1, 2));
        assert_eq!(t.px, [6, 5, 4, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn tga_24_bits_top_down() {
        let t = read_tga(&tga(24, 0x20, (1, 2), &[1, 2, 3, 4, 5, 6])).unwrap();
        assert_eq!(t.px, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn tga_32_bits_has_alpha_only_if_the_header_says_so() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
        let t = read_tga(&tga(32, 0x28, (2, 1), &pixels)).unwrap();
        assert_eq!(t.px, [3, 2, 1, 4, 7, 6, 5, 8]);
        let t = read_tga(&tga(32, 0x20, (2, 1), &pixels)).unwrap();
        assert_eq!(t.px, [3, 2, 1, 255, 7, 6, 5, 255]);
        let t = read_tga(&tga(32, 0x08, (1, 2), &pixels)).unwrap();
        assert_eq!(t.px, [7, 6, 5, 8, 3, 2, 1, 4]);
    }

    #[test]
    fn tga_skips_the_image_id() {
        let mut b = tga(24, 0, (1, 1), &[9, 9, 1, 2, 3]);
        b[0] = 2;
        assert_eq!(read_tga(&b).unwrap().px, [3, 2, 1, 255]);
    }

    #[test]
    fn other_kinds_of_tga_are_errors() {
        let good = tga(24, 0, (1, 1), &[1, 2, 3, 4]);
        read_tga(&good).unwrap();
        // Colour map, run-length coded, 16 bits, right to left, interleaved, no width, no height.
        for (at, value) in [
            (1, 1),
            (2, 10),
            (16, 16),
            (17, 0x10),
            (17, 0x40),
            (12, 0),
            (14, 0),
        ] {
            let mut b = good.clone();
            b[at] = value;
            assert!(read_tga(&b).is_err(), "byte {at} = {value}");
        }
    }

    #[test]
    fn cut_off_tga_is_error() {
        let good = tga(24, 0, (2, 2), &[7; 12]);
        read_tga(&good).unwrap();
        for len in 0..good.len() {
            assert!(read_tga(&good[..len]).is_err(), "cut at {len}");
        }
        assert!(matches!(
            read_tga(&tga(32, 0, (u16::MAX, u16::MAX), &[])),
            Err(PackageError::Truncated { .. })
        ));
    }
}
