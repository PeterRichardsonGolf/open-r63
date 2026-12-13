//! D3D8 texel formats to RGBA8 (everything is stored as `Rgba8Unorm` on the GPU; DXT is
//! decoded on the CPU).

const A8R8G8B8: u32 = 21;
const X8R8G8B8: u32 = 22;
const R5G6B5: u32 = 23;
const X1R5G5B5: u32 = 24;
const A1R5G5B5: u32 = 25;
const A4R4G4B4: u32 = 26;
const A8: u32 = 28;
const P8: u32 = 41;
const L8: u32 = 50;
const A8L8: u32 = 51;
const DXT1: u32 = 0x3154_5844;
const DXT2: u32 = 0x3254_5844;
const DXT3: u32 = 0x3354_5844;
const DXT4: u32 = 0x3454_5844;
const DXT5: u32 = 0x3554_5844;

pub(crate) fn is_dxt(format: u32) -> bool {
    (DXT1..=DXT5).contains(&format)
}

fn expand(v: u32, bits: u32) -> u8 {
    let max = (1 << bits) - 1;
    ((v * 255 + max / 2) / max) as u8
}

fn rgb565(c: u16) -> [u8; 3] {
    let c = u32::from(c);
    [
        expand(c >> 11, 5),
        expand((c >> 5) & 0x3F, 6),
        expand(c & 0x1F, 5),
    ]
}

/// One texel of an uncompressed format, from its little-endian bytes.
fn texel(format: u32, b: &[u8]) -> [u8; 4] {
    let u16le = || u32::from(u16::from_le_bytes([b[0], b[1]]));
    match format {
        A8R8G8B8 => [b[2], b[1], b[0], b[3]],
        X8R8G8B8 => [b[2], b[1], b[0], 0xFF],
        R5G6B5 => {
            let [r, g, bl] = rgb565(u16le() as u16);
            [r, g, bl, 0xFF]
        }
        X1R5G5B5 | A1R5G5B5 => {
            let c = u16le();
            let a = if format == X1R5G5B5 || c & 0x8000 != 0 {
                0xFF
            } else {
                0
            };
            [
                expand((c >> 10) & 0x1F, 5),
                expand((c >> 5) & 0x1F, 5),
                expand(c & 0x1F, 5),
                a,
            ]
        }
        A4R4G4B4 => {
            let c = u16le();
            [
                expand((c >> 8) & 0xF, 4),
                expand((c >> 4) & 0xF, 4),
                expand(c & 0xF, 4),
                expand(c >> 12, 4),
            ]
        }
        A8 => [0, 0, 0, b[0]],
        L8 => [b[0], b[0], b[0], 0xFF],
        A8L8 => [b[0], b[0], b[0], b[1]],
        P8 => [0xFF, 0xFF, 0xFF, 0xFF], // no palette support yet: opaque white
        _ => [0xFF, 0x00, 0xFF, 0xFF],  // unknown: magenta
    }
}

pub(crate) fn bytes_per_texel(format: u32) -> usize {
    match format {
        A8R8G8B8 | X8R8G8B8 => 4,
        R5G6B5 | X1R5G5B5 | A1R5G5B5 | A4R4G4B4 | A8L8 => 2,
        _ => 1,
    }
}

/// The four colours of a DXT colour block (3 + transparent black when `c0 <= c1` in DXT1).
fn dxt_palette(b: &[u8], dxt1: bool) -> [[u8; 4]; 4] {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (rgb565(c0), rgb565(c1));
    let mix = |a: u8, b: u8, wa: u32, wb: u32| {
        ((u32::from(a) * wa + u32::from(b) * wb) / (wa + wb)) as u8
    };
    let lerp = |wa, wb| {
        [
            mix(p0[0], p1[0], wa, wb),
            mix(p0[1], p1[1], wa, wb),
            mix(p0[2], p1[2], wa, wb),
            0xFF,
        ]
    };
    let (e0, e1) = ([p0[0], p0[1], p0[2], 0xFF], [p1[0], p1[1], p1[2], 0xFF]);
    if !dxt1 || c0 > c1 {
        [e0, e1, lerp(2, 1), lerp(1, 2)]
    } else {
        [e0, e1, lerp(1, 1), [0, 0, 0, 0]]
    }
}

/// Decodes one 4x4 block into 16 RGBA texels (row-major).
fn dxt_block(format: u32, b: &[u8]) -> [[u8; 4]; 16] {
    let (alpha, color) = if format == DXT1 {
        (None, b)
    } else {
        (Some(&b[..8]), &b[8..])
    };
    let pal = dxt_palette(color, format == DXT1);
    let idx = u32::from_le_bytes([color[4], color[5], color[6], color[7]]);
    let mut out = [[0u8; 4]; 16];
    for (i, t) in out.iter_mut().enumerate() {
        *t = pal[((idx >> (2 * i)) & 3) as usize];
    }
    match (format, alpha) {
        (DXT2 | DXT3, Some(a)) => {
            let bits = u64::from_le_bytes(a.try_into().expect("8 bytes"));
            for (i, t) in out.iter_mut().enumerate() {
                t[3] = expand(((bits >> (4 * i)) & 0xF) as u32, 4);
            }
        }
        (DXT4 | DXT5, Some(a)) => {
            let (a0, a1) = (u32::from(a[0]), u32::from(a[1]));
            let mut pal = [0u8; 8];
            pal[0] = a0 as u8;
            pal[1] = a1 as u8;
            for k in 1..7u32 {
                pal[k as usize + 1] = if a0 > a1 {
                    ((a0 * (7 - k) + a1 * k) / 7) as u8
                } else if k < 5 {
                    ((a0 * (5 - k) + a1 * k) / 5) as u8
                } else if k == 5 {
                    0
                } else {
                    255
                };
            }
            let mut bits = 0u64;
            for (k, &v) in a[2..8].iter().enumerate() {
                bits |= u64::from(v) << (8 * k);
            }
            for (i, t) in out.iter_mut().enumerate() {
                t[3] = pal[((bits >> (3 * i)) & 7) as usize];
            }
        }
        _ => {}
    }
    out
}

/// Converts an uploaded rectangle (`w` x `h` texels; rows of `pitch` bytes, block rows for DXT)
/// into tightly packed RGBA8.
pub(crate) fn to_rgba(format: u32, w: u32, h: u32, pitch: u32, bytes: &[u8]) -> Vec<u8> {
    let (w, h, pitch) = (w as usize, h as usize, pitch as usize);
    let mut out = vec![0u8; w * h * 4];
    if is_dxt(format) {
        let block = if format == DXT1 { 8 } else { 16 };
        for by in 0..h.div_ceil(4) {
            for bx in 0..w.div_ceil(4) {
                let at = by * pitch + bx * block;
                let Some(src) = bytes.get(at..at + block) else {
                    continue;
                };
                let texels = dxt_block(format, src);
                for (i, t) in texels.iter().enumerate() {
                    let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                    if x < w && y < h {
                        out[(y * w + x) * 4..][..4].copy_from_slice(t);
                    }
                }
            }
        }
        return out;
    }
    let bpt = bytes_per_texel(format);
    for y in 0..h {
        for x in 0..w {
            let at = y * pitch + x * bpt;
            if let Some(src) = bytes.get(at..at + bpt) {
                out[(y * w + x) * 4..][..4].copy_from_slice(&texel(format, src));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_convert_to_rgba() {
        assert_eq!(to_rgba(A8R8G8B8, 1, 1, 4, &[1, 2, 3, 4]), [3, 2, 1, 4]);
        assert_eq!(to_rgba(X8R8G8B8, 1, 1, 4, &[1, 2, 3, 0]), [3, 2, 1, 255]);
        assert_eq!(
            to_rgba(R5G6B5, 1, 1, 2, &0xF800u16.to_le_bytes()),
            [255, 0, 0, 255]
        );
        assert_eq!(
            to_rgba(A1R5G5B5, 1, 1, 2, &0x001Fu16.to_le_bytes()),
            [0, 0, 255, 0]
        );
        assert_eq!(
            to_rgba(A4R4G4B4, 1, 1, 2, &0xF0F0u16.to_le_bytes()),
            [0, 255, 0, 255]
        );
        assert_eq!(to_rgba(L8, 1, 1, 1, &[7]), [7, 7, 7, 255]);
    }

    #[test]
    fn dxt5_alpha_and_dxt1_transparency() {
        // DXT1 with c0 <= c1: index 3 is transparent black.
        let b = [0x1F, 0x00, 0x00, 0xF8, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(&to_rgba(DXT1, 4, 4, 8, &b)[..4], &[0, 0, 0, 0]);
        // DXT5: alpha endpoints 255/0, all alpha indices 1 (= a1 = 0); colour all c0 (white).
        let mut b = vec![255, 0, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24];
        b.extend([0xFF, 0xFF, 0x00, 0x00, 0, 0, 0, 0]);
        assert_eq!(&to_rgba(DXT5, 4, 4, 16, &b)[..4], &[255, 255, 255, 0]);
    }
}
