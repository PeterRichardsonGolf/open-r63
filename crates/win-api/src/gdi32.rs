//! gdi32.dll for a renderer that draws through Direct3D: GDI objects are handles with no
//! pixels, device contexts report a 1920x1080 32-bit 96-dpi display, and text measures as a
//! fixed 8x16 cell. Drawing calls succeed and draw nothing.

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
