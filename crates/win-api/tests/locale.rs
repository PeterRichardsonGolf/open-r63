//! kernel32 code pages, character types, case mapping, comparison and locale info.

mod common;

use win_api::last_error;
use win_api::testing::{guest_str, guest_wstr, scratch, stdcall};
use x86_jit::Machine;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn units(m: &Machine, at: u32, n: u32) -> Vec<u16> {
    (0..n)
        .map(|i| m.mem().read_u16(at + 2 * i).unwrap())
        .collect()
}

fn bytes(m: &Machine, at: u32, n: u32) -> Vec<u8> {
    let mut b = vec![0u8; n as usize];
    m.mem().read_bytes(at, &mut b).unwrap();
    b
}

const MINUS1: u32 = 0xFFFF_FFFF;

#[test]
fn code_pages() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert_eq!(k32(&mut m, "GetACP", &[]), 1252);
    assert_eq!(k32(&mut m, "GetOEMCP", &[]), 437);
    assert_eq!(k32(&mut m, "IsValidCodePage", &[1252]), 1);
    assert_eq!(k32(&mut m, "IsValidCodePage", &[9999]), 0);
    let info = scratch(&mut m, &[0xEEu8; 20]);
    assert_eq!(k32(&mut m, "GetCPInfo", &[1252, info]), 1);
    assert_eq!(m.mem().read_u32(info).unwrap(), 1, "MaxCharSize");
    assert_eq!(m.mem().read_u8(info + 4).unwrap(), b'?', "DefaultChar");
    assert_eq!(m.mem().read_u8(info + 6).unwrap(), 0, "no lead bytes");
    assert_eq!(k32(&mut m, "IsDBCSLeadByteEx", &[1252, 0x81]), 0);
}

#[test]
fn multibyte_to_wide() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let src = scratch(&mut m, b"h\x80i\0");
    assert_eq!(
        k32(&mut m, "MultiByteToWideChar", &[0, 0, src, MINUS1, 0, 0]),
        4
    );
    let dst = scratch(&mut m, &[0u8; 16]);
    assert_eq!(
        k32(
            &mut m,
            "MultiByteToWideChar",
            &[1252, 0, src, MINUS1, dst, 8]
        ),
        4
    );
    assert_eq!(units(&m, dst, 4), [b'h' as u16, 0x20AC, b'i' as u16, 0]);
    assert_eq!(
        k32(&mut m, "MultiByteToWideChar", &[0, 0, src, 3, dst, 2]),
        0
    );
    assert_eq!(last_error(&m), 122, "ERROR_INSUFFICIENT_BUFFER");
    let utf8 = scratch(&mut m, "é".as_bytes());
    assert_eq!(
        k32(&mut m, "MultiByteToWideChar", &[65001, 0, utf8, 2, dst, 8]),
        1
    );
    assert_eq!(units(&m, dst, 1), [0xE9]);
}

#[test]
fn wide_to_multibyte() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let src = guest_wstr(&mut m, "a€\u{4e00}");
    let used = scratch(&mut m, &[0u8; 4]);
    assert_eq!(
        k32(
            &mut m,
            "WideCharToMultiByte",
            &[1252, 0, src, MINUS1, 0, 0, 0, 0]
        ),
        4
    );
    let dst = scratch(&mut m, &[0xEEu8; 8]);
    assert_eq!(
        k32(
            &mut m,
            "WideCharToMultiByte",
            &[0, 0, src, MINUS1, dst, 8, 0, used]
        ),
        4
    );
    assert_eq!(bytes(&m, dst, 4), [b'a', 0x80, b'?', 0]);
    assert_eq!(m.mem().read_u32(used).unwrap(), 1, "default char used");
    assert_eq!(
        k32(&mut m, "WideCharToMultiByte", &[0, 0, src, 2, dst, 1, 0, 0]),
        0
    );
    assert_eq!(last_error(&m), 122);
}

#[test]
fn string_types() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let s = guest_wstr(&mut m, "A1 a.");
    let out = scratch(&mut m, &[0u8; 10]);
    assert_eq!(k32(&mut m, "GetStringTypeW", &[1, s, 5, out]), 1);
    assert_eq!(units(&m, out, 5), [0x181, 0x84, 0x48, 0x182, 0x10]);
    let a = guest_str(&mut m, "\x09");
    assert_eq!(k32(&mut m, "GetStringTypeA", &[0x409, 1, a, 1, out]), 1);
    assert_eq!(units(&m, out, 1), [0x68], "tab: space | cntrl | blank");
}

#[test]
fn case_mapping_and_sort_keys() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let s = guest_wstr(&mut m, "abé");
    let dst = scratch(&mut m, &[0u8; 16]);
    assert_eq!(k32(&mut m, "LCMapStringW", &[0x409, 0x200, s, 3, 0, 0]), 3);
    assert_eq!(
        k32(&mut m, "LCMapStringW", &[0x409, 0x200, s, 3, dst, 3]),
        3
    );
    assert_eq!(units(&m, dst, 3), [b'A' as u16, b'B' as u16, 0xC9]);
    let a = guest_str(&mut m, "MiXeD");
    assert_eq!(
        k32(&mut m, "LCMapStringA", &[0x409, 0x100, a, MINUS1, dst, 16]),
        6
    );
    assert_eq!(bytes(&m, dst, 6), *b"mixed\0");
    // Sort keys of case-insensitively equal strings are equal.
    let k1 = scratch(&mut m, &[0u8; 32]);
    let k2 = scratch(&mut m, &[0u8; 32]);
    let x = guest_str(&mut m, "Abc");
    let y = guest_str(&mut m, "aBC");
    let n1 = k32(&mut m, "LCMapStringA", &[0x409, 0x401, x, 3, k1, 32]);
    let n2 = k32(&mut m, "LCMapStringA", &[0x409, 0x401, y, 3, k2, 32]);
    assert!(n1 > 0);
    assert_eq!(bytes(&m, k1, n1), bytes(&m, k2, n2));
}

#[test]
fn compare_strings() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let a = guest_str(&mut m, "abc");
    let b = guest_str(&mut m, "ABD");
    let c = guest_str(&mut m, "ABC");
    assert_eq!(
        k32(&mut m, "CompareStringA", &[0x409, 1, a, MINUS1, b, MINUS1]),
        1
    );
    assert_eq!(
        k32(&mut m, "CompareStringA", &[0x409, 1, a, MINUS1, c, MINUS1]),
        2
    );
    assert_eq!(
        k32(&mut m, "CompareStringA", &[0x409, 1, b, MINUS1, a, MINUS1]),
        3
    );
    let w1 = guest_wstr(&mut m, "same");
    let w2 = guest_wstr(&mut m, "same");
    assert_eq!(k32(&mut m, "CompareStringW", &[0x409, 0, w1, 4, w2, 4]), 2);
}

#[test]
fn locale_info() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert_eq!(k32(&mut m, "GetUserDefaultLCID", &[]), 0x409);
    assert_eq!(k32(&mut m, "IsValidLocale", &[0x409, 2]), 1);
    let buf = scratch(&mut m, &[0u8; 64]);
    assert_eq!(k32(&mut m, "GetLocaleInfoA", &[0x409, 0x1004, buf, 0]), 5);
    assert_eq!(k32(&mut m, "GetLocaleInfoA", &[0x409, 0x1004, buf, 64]), 5);
    assert_eq!(bytes(&m, buf, 5), *b"1252\0");
    assert_eq!(k32(&mut m, "GetLocaleInfoW", &[0x409, 0x0E, buf, 64]), 2);
    assert_eq!(units(&m, buf, 2), [b'.' as u16, 0]);
    assert_eq!(k32(&mut m, "GetLocaleInfoA", &[0x409, 0x1004, buf, 2]), 0);
    assert_eq!(last_error(&m), 122);
    assert_eq!(k32(&mut m, "GetLocaleInfoA", &[0x409, 0x7777, buf, 64]), 0);
    assert_eq!(last_error(&m), 1004, "ERROR_INVALID_FLAGS");
}
