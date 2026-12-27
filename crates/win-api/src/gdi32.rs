//! gdi32.dll for a renderer that draws through Direct3D: GDI objects are handles with no
//! pixels, device contexts report a 1920x1080 32-bit 96-dpi display, and text measures as a
//! fixed 8x16 cell. Drawing calls succeed and draw nothing. A program that rasterises its own
//! text with `GetGlyphOutline` gets the letters of that cell.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Entry, state, state_mut};

const G: &str = "gdi32.dll";
const STOCK_BASE: u32 = 0x0080_0000;
pub(crate) const SCREEN_DC: u32 = 0x0100_0001;
const CELL: (u32, u32) = (8, 16);

pub(crate) const FUNCTIONS: &[Entry] = &[
    (G, "CreateSolidBrush", new_object1),
    (G, "CreatePen", new_object3),
    (G, "CreateFontW", new_object14),
    (G, "CreateFontA", new_object14),
    (G, "CreateFontIndirectW", new_object1),
    (G, "CreateFontIndirectA", new_object1),
    (G, "CreateBitmap", new_object5),
    (G, "CreateCompatibleBitmap", new_object3),
    (G, "CreateRectRgn", new_object4),
    (G, "GetStockObject", get_stock_object),
    (G, "SelectObject", select_object),
    (G, "DeleteObject", true1),
    (G, "CreateCompatibleDC", new_object1),
    (G, "CreateDCW", new_object4),
    (G, "CreateDCA", new_object4),
    (G, "DeleteDC", true1),
    (G, "GetDeviceCaps", get_device_caps),
    (G, "SetTextColor", zero2),
    (G, "SetBkColor", white2),
    (G, "SetBkMode", opaque2),
    (G, "SetMapMode", one2),
    (G, "SetStretchBltMode", one2),
    (G, "SetTextAlign", zero2),
    (G, "GetTextExtentPoint32W", get_text_extent),
    (G, "GetTextExtentPoint32A", get_text_extent),
    (G, "GetTextExtentPointW", get_text_extent),
    (G, "GetTextExtentPointA", get_text_extent),
    (G, "GetTextMetricsW", get_text_metrics_w),
    (G, "GetTextMetricsA", get_text_metrics_a),
    (G, "TextOutW", true5),
    (G, "TextOutA", true5),
    (G, "ExtTextOutW", true8),
    (G, "ExtTextOutA", true8),
    (G, "BitBlt", true9),
    (G, "StretchBlt", true11),
    (G, "StretchDIBits", stretch_dib_bits),
    (G, "PatBlt", true6),
    (G, "Rectangle", true5),
    (G, "MoveToEx", true4),
    (G, "LineTo", true3),
    (G, "GetObjectW", get_object),
    (G, "GetObjectA", get_object),
    (G, "CreateDIBSection", create_dib_section),
    (G, "GdiFlush", true0),
    (G, "SetPixel", set_pixel),
    (G, "GetPixel", get_pixel),
    (G, "GetDIBits", get_di_bits),
    (G, "GetTextFaceW", get_text_face_w),
    (G, "GetGlyphOutlineW", get_glyph_outline_w),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

macro_rules! consts {
    ($($name:ident = ($v:expr, $n:expr);)*) => {$(
        fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            ret(m, $v, $n)
        }
    )*};
}
consts! {
    true0 = (1, 0); true1 = (1, 1); true3 = (1, 3); true4 = (1, 4); true5 = (1, 5);
    true6 = (1, 6); true8 = (1, 8); true9 = (1, 9); true11 = (1, 11);
    zero2 = (0, 2); white2 = (0x00FF_FFFF, 2); opaque2 = (2, 2); one2 = (1, 2);
}

fn new_handle(m: &mut Machine) -> u32 {
    let st = state_mut(m);
    st.gdi_next += 4;
    st.gdi_next
}

macro_rules! creators {
    ($($name:ident = $n:expr;)*) => {$(
        fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            let h = new_handle(m);
            ret(m, h, $n)
        }
    )*};
}
creators! {
    new_object1 = 1; new_object3 = 3; new_object4 = 4; new_object5 = 5; new_object14 = 14;
}

/// `HGDIOBJ GetStockObject(int)`
fn get_stock_object(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)?;
    ret(m, STOCK_BASE + i, 1)
}

/// `HGDIOBJ SelectObject(HDC, HGDIOBJ)`: the previously selected object of the same DC.
fn select_object(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dc, obj) = (m.arg(0)?, m.arg(1)?);
    let prev = state_mut(m)
        .gdi_selected
        .insert(dc, obj)
        .unwrap_or(STOCK_BASE + 13); // SYSTEM_FONT, as a fresh DC has
    ret(m, prev, 2)
}

/// `int GetDeviceCaps(HDC, int)`
fn get_device_caps(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = match m.arg(1)? {
        8 => 1920,      // HORZRES
        10 => 1080,     // VERTRES
        12 => 32,       // BITSPIXEL
        14 => 1,        // PLANES
        24 => u32::MAX, // NUMCOLORS: more than 256
        88 | 90 => 96,  // LOGPIXELSX/Y
        116 => 60,      // VREFRESH
        117 => 1920,    // DESKTOPVERTRES / desktop width
        118 => 1080,
        _ => 0,
    };
    ret(m, v, 2)
}

/// `BOOL GetTextExtentPoint32W(HDC, LPCWSTR, int, LPSIZE)`: a fixed 8x16 cell per character.
fn get_text_extent(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (n, out) = (m.arg(2)?, m.arg(3)?);
    m.mem_mut().write_u32(out, CELL.0 * n)?;
    m.mem_mut().write_u32(out + 4, CELL.1)?;
    ret(m, 1, 4)
}

fn text_metrics(m: &mut Machine, size: u32) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_bytes(out, &vec![0u8; size as usize])?;
    // tmHeight, tmAscent, tmDescent, tmInternalLeading, tmExternalLeading, tmAveCharWidth,
    // tmMaxCharWidth, tmWeight.
    for (i, v) in [CELL.1, 13, 3, 0, 0, CELL.0, CELL.0, 400]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(out + 4 * i as u32, v)?;
    }
    ret(m, 1, 2)
}

/// `BOOL GetTextMetricsW(HDC, LPTEXTMETRICW)`
fn get_text_metrics_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    text_metrics(m, 60)
}

fn get_text_metrics_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    text_metrics(m, 56)
}

/// `int GetObjectW(HANDLE, int, LPVOID)`: the size of a DIB section's `BITMAP`, or 0.
fn get_object(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, n, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let dib = state(m).gdi_dibs.get(&h).copied();
    let Some((w, height, bpp, bits)) = dib else {
        return ret(m, 0, 3);
    };
    if out != 0 && n >= 24 {
        // BITMAP: bmType, bmWidth, bmHeight, bmWidthBytes, bmPlanes|bmBitsPixel, bmBits.
        let stride = (w * bpp / 8).next_multiple_of(4);
        for (i, v) in [0, w, height, stride, 1 | (bpp << 16), bits]
            .into_iter()
            .enumerate()
        {
            m.mem_mut().write_u32(out + 4 * i as u32, v)?;
        }
    }
    ret(m, 24, 3)
}

/// `HBITMAP CreateDIBSection(HDC, const BITMAPINFO*, UINT, VOID** bits, HANDLE, DWORD)`: the
/// pixels live in guest memory.
fn create_dib_section(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (bmi, bits_out) = (m.arg(1)?, m.arg(3)?);
    let w = m.mem().read_u32(bmi + 4)?;
    let h = (m.mem().read_u32(bmi + 8)? as i32).unsigned_abs();
    let bpp = u32::from(m.mem().read_u16(bmi + 14)?);
    let stride = (w * bpp / 8).next_multiple_of(4);
    let size = stride
        .checked_mul(h)
        .ok_or_else(|| ExecError::Host("DIB section too large".into()))?;
    let bits = crate::alloc_guest(m, &vec![0u8; size.max(4) as usize])?;
    if bits_out != 0 {
        m.mem_mut().write_u32(bits_out, bits)?;
    }
    let handle = new_handle(m);
    state_mut(m).gdi_dibs.insert(handle, (w, h, bpp, bits));
    ret(m, handle, 6)
}

/// `int StretchDIBits(…)` (13 args): the number of scan lines "copied".
fn stretch_dib_bits(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(8)?; // source height
    ret(m, h, 13)
}

/// `COLORREF SetPixel(HDC, x, y, COLORREF)`: nothing is drawn, but the colour is remembered so
/// a program that probes the display format by writing and reading back a pixel sees its own
/// value. Returns the colour "drawn".
fn set_pixel(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dc, x, y, c) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)? & 0x00FF_FFFF);
    state_mut(m).gdi_pixels.insert((dc, x, y), c);
    ret(m, c, 4)
}

/// `COLORREF GetPixel(HDC, x, y)`: the last `SetPixel` value there, else black.
fn get_pixel(m: &mut Machine) -> Result<HostRet, ExecError> {
    let key = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let c = state(m).gdi_pixels.get(&key).copied().unwrap_or(0);
    ret(m, c, 3)
}

/// `int GetDIBits(HDC, HBITMAP, UINT start, UINT lines, LPVOID bits, LPBITMAPINFO, UINT use)`:
/// bitmaps hold no pixels, so a header query (null `bits`) succeeds without filling in the
/// header, and a bit copy copies nothing (0).
fn get_di_bits(m: &mut Machine) -> Result<HostRet, ExecError> {
    let bits = m.arg(4)?;
    ret(m, u32::from(bits == 0), 7)
}

/// The one face there is: whatever font a program creates and selects, this is what it gets.
const FACE: &str = "System";

/// `int GetTextFaceW(HDC, int count, LPWSTR)`: the face really selected, so a program that asked for
/// another font can tell. Returns the characters copied, the terminator included.
fn get_text_face_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (count, out) = (m.arg(1)?, m.arg(2)?);
    let mut name: Vec<u16> = FACE.encode_utf16().chain([0]).collect();
    if out != 0 {
        if count == 0 {
            return ret(m, 0, 3);
        }
        name.truncate(count as usize);
        *name.last_mut().expect("not empty") = 0;
        let b: Vec<u8> = name.iter().flat_map(|u| u.to_le_bytes()).collect();
        m.mem_mut().write_bytes(out, &b)?;
    }
    ret(m, name.len() as u32, 3)
}

/// The cell's rows for a character, the leftmost pixel in bit 0: an 8x8 letter at twice its height.
/// Characters without a letter are drawn as `?`.
fn cell_rows(c: u16) -> [u8; CELL.1 as usize] {
    use font8x8::{BASIC_FONTS, LATIN_FONTS, UnicodeFonts};
    let c = char::from_u32(u32::from(c)).unwrap_or('?');
    let rows = BASIC_FONTS
        .get(c)
        .or_else(|| LATIN_FONTS.get(c))
        .or_else(|| BASIC_FONTS.get('?'))
        .unwrap_or_default();
    std::array::from_fn(|y| rows[y / 2])
}

/// `DWORD GetGlyphOutlineW(HDC, UINT char, UINT format, LPGLYPHMETRICS, DWORD size, LPVOID buffer,
/// const MAT2*)`: metrics, 1-bit and 65-level grey bitmaps of the fixed cell, untransformed. With
/// size 0 or no buffer it returns the size one needs. Outlines, glyph indices and transforms fail.
fn get_glyph_outline_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    const GDI_ERROR: u32 = u32::MAX;
    const GGO_METRICS: u32 = 0;
    const GGO_BITMAP: u32 = 1;
    const GGO_GRAY8_BITMAP: u32 = 6;
    const GGO_UNHINTED: u32 = 0x100;
    const ASCENT: u32 = 13;
    let (c, format, gm) = (m.arg(1)? as u16, m.arg(2)? & !GGO_UNHINTED, m.arg(3)?);
    let (size, buf, mat) = (m.arg(4)?, m.arg(5)?, m.arg(6)?);
    let mut matrix = [0u8; 16];
    m.mem().read_bytes(mat, &mut matrix)?;
    let identity = [0x1_0000u32, 0, 0, 0x1_0000];
    let plain = matrix
        .as_chunks::<4>()
        .0
        .iter()
        .zip(identity)
        .all(|(b, w)| *b == w.to_le_bytes());
    if !plain || !matches!(format, GGO_METRICS | GGO_BITMAP | GGO_GRAY8_BITMAP) {
        return ret(m, GDI_ERROR, 7);
    }

    // The black box: the smallest box around the pixels; 1x1 for a blank character.
    let rows = cell_rows(c);
    let used = rows.iter().fold(0, |a, r| a | r);
    let blank = used == 0;
    let top = rows.iter().position(|&r| r != 0).unwrap_or(0) as u32;
    let bottom = rows.iter().rposition(|&r| r != 0).unwrap_or(0) as u32;
    let (left, width) = if blank {
        (0, 1)
    } else {
        (
            used.trailing_zeros(),
            8 - used.leading_zeros() - used.trailing_zeros(),
        )
    };
    let height = bottom - top + 1;
    // GLYPHMETRICS: gmBlackBoxX/Y, gmptGlyphOrigin, gmCellIncX/Y (shorts).
    for (i, v) in [width, height, left, ASCENT.wrapping_sub(top), CELL.0]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(gm + 4 * i as u32, v)?;
    }
    if format == GGO_METRICS || blank {
        return ret(m, 0, 7);
    }

    let pixels = rows[top as usize..=bottom as usize]
        .iter()
        .map(|r| (0..width).map(move |x| r >> (left + x) & 1 != 0));
    // Rows are padded to whole dwords.
    let out: Vec<u8> = if format == GGO_GRAY8_BITMAP {
        let stride = width.next_multiple_of(4) as usize;
        pixels
            .flat_map(|row| {
                let mut b: Vec<u8> = row.map(|on| if on { 64 } else { 0 }).collect();
                b.resize(stride, 0);
                b
            })
            .collect()
    } else {
        // The cell is 8 pixels wide: one byte, the leftmost pixel in its top bit.
        pixels
            .flat_map(|row| {
                let b = row
                    .enumerate()
                    .fold(0u8, |b, (x, on)| b | u8::from(on) << (7 - x));
                [b, 0, 0, 0]
            })
            .collect()
    };
    if buf != 0 && size != 0 {
        if (size as usize) < out.len() {
            return ret(m, GDI_ERROR, 7);
        }
        m.mem_mut().write_bytes(buf, &out)?;
    }
    ret(m, out.len() as u32, 7)
}
