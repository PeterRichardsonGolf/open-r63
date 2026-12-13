//! GDI: object handles and metrics; nothing is drawn (the game renders through Direct3D).

mod common;

use win_api::testing::{guest_wstr, scratch, stdcall};
use x86_jit::Machine;

fn gdi(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "gdi32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn user(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "user32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

#[test]
fn gdi_objects_and_selection() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let brush = gdi(&mut m, "CreateSolidBrush", &[0x00FF_0000]);
    let pen = gdi(&mut m, "CreatePen", &[0, 1, 0]);
    assert!(brush != 0 && pen != 0 && brush != pen);
    let stock = gdi(&mut m, "GetStockObject", &[13]); // SYSTEM_FONT
    assert_ne!(stock, 0);
    let dc = gdi(&mut m, "CreateCompatibleDC", &[0]);
    assert_ne!(dc, 0);
    let prev = gdi(&mut m, "SelectObject", &[dc, brush]);
    assert_ne!(prev, 0);
    assert_eq!(gdi(&mut m, "SelectObject", &[dc, prev]), brush);
    assert_eq!(gdi(&mut m, "DeleteObject", &[brush]), 1);
    assert_eq!(gdi(&mut m, "DeleteDC", &[dc]), 1);
    let font = gdi(
        &mut m,
        "CreateFontW",
        &[16, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    assert_ne!(font, 0);
}

#[test]
fn device_caps_and_text_metrics() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let dc = user(&mut m, "GetDC", &[0]);
    assert_ne!(dc, 0);
    assert_eq!(gdi(&mut m, "GetDeviceCaps", &[dc, 12]), 32, "BITSPIXEL");
    assert_eq!(gdi(&mut m, "GetDeviceCaps", &[dc, 88]), 96, "LOGPIXELSX");
    let text = guest_wstr(&mut m, "Raven");
    let size = scratch(&mut m, &[0u8; 8]);
    assert_eq!(
        gdi(&mut m, "GetTextExtentPoint32W", &[dc, text, 5, size]),
        1
    );
    assert_eq!(m.mem().read_u32(size).unwrap(), 40);
    assert_eq!(m.mem().read_u32(size + 4).unwrap(), 16);
    let tm = scratch(&mut m, &[0u8; 60]);
    assert_eq!(gdi(&mut m, "GetTextMetricsW", &[dc, tm]), 1);
    assert_eq!(m.mem().read_u32(tm).unwrap(), 16, "tmHeight");
    assert_eq!(user(&mut m, "ReleaseDC", &[0, dc]), 1);
}

#[test]
fn dib_section_gets_guest_bits() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    // BITMAPINFOHEADER: size 40, w 4, h -4 (top-down), planes 1, bpp 32.
    let mut bmi = vec![0u8; 44];
    bmi[0..4].copy_from_slice(&40u32.to_le_bytes());
    bmi[4..8].copy_from_slice(&4u32.to_le_bytes());
    bmi[8..12].copy_from_slice(&(-4i32).to_le_bytes());
    bmi[12..14].copy_from_slice(&1u16.to_le_bytes());
    bmi[14..16].copy_from_slice(&32u16.to_le_bytes());
    let bmi = scratch(&mut m, &bmi);
    let bits = scratch(&mut m, &[0u8; 4]);
    let h = gdi(&mut m, "CreateDIBSection", &[0, bmi, 0, bits, 0, 0]);
    assert_ne!(h, 0);
    let p = m.mem().read_u32(bits).unwrap();
    assert!(m.mem().is_mapped(p, 64), "4x4x32bpp bits");
}

#[test]
fn pixels_read_back_and_dib_queries_succeed() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let dc = user(&mut m, "GetDC", &[0]);
    // SetPixel returns the colour actually drawn; GetPixel reads it back, unset reads black.
    assert_eq!(gdi(&mut m, "GetPixel", &[dc, 3, 4]), 0);
    assert_eq!(gdi(&mut m, "SetPixel", &[dc, 3, 4, 0x00AB_CDEF]), 0x00AB_CDEF);
    assert_eq!(gdi(&mut m, "GetPixel", &[dc, 3, 4]), 0x00AB_CDEF);
    assert_eq!(gdi(&mut m, "GetPixel", &[dc, 4, 3]), 0);
    // GetDIBits with no bit buffer only fills the header: success, no pixels.
    let bmp = gdi(&mut m, "CreateCompatibleBitmap", &[dc, 8, 8]);
    let bi = scratch(&mut m, &[0u8; 44]);
    m.mem_mut().write_u32(bi, 40).unwrap();
    assert_eq!(gdi(&mut m, "GetDIBits", &[dc, bmp, 0, 8, 0, bi, 0]), 1);
}
