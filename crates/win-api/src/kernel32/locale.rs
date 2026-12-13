//! Code pages, character types, case mapping, string comparison and locale information for
//! one locale: English (United States), LCID 0x409, ANSI code page 1252, OEM 437.
//!
//! OEM 437 text is converted as 1252 (identical for ASCII). Comparisons are ordinal after
//! optional case folding, not linguistic.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{cp1252_char, encode_cp1252, read_cstr, set_last_error};

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_FLAGS: u32 = 1004;
const LCID: u32 = 0x409;
const NORM_IGNORECASE: u32 = 0x1;
const LCMAP_LOWERCASE: u32 = 0x100;
const LCMAP_UPPERCASE: u32 = 0x200;
const LCMAP_SORTKEY: u32 = 0x400;
const LOCALE_NOUSEROVERRIDE: u32 = 0x8000_0000;
const LOCALE_RETURN_NUMBER: u32 = 0x2000_0000;
const UNSET: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy)]
enum Cp {
    Ansi,
    Utf8,
}

fn code_page(cp: u32) -> Option<Cp> {
    match cp {
        0 | 1 | 3 | 437 | 850 | 1252 | 20127 | 28591 => Some(Cp::Ansi),
        65001 => Some(Cp::Utf8),
        _ => None,
    }
}

fn decode(cp: Cp, b: &[u8]) -> Vec<u16> {
    match cp {
        Cp::Ansi => b.iter().map(|&x| cp1252_char(x) as u16).collect(),
        Cp::Utf8 => String::from_utf8_lossy(b).encode_utf16().collect(),
    }
}

/// Encodes `u`; unmappable characters become `default`. Returns whether any did.
fn encode(cp: Cp, u: &[u16], default: u8) -> (Vec<u8>, bool) {
    let s: String = char::decode_utf16(u.iter().copied())
        .map(|c| c.unwrap_or('\u{FFFD}'))
        .collect();
    match cp {
        Cp::Utf8 => (s.into_bytes(), false),
        Cp::Ansi => {
            let mut used = false;
            let b = s
                .chars()
                .map(|c| {
                    crate::cp1252_byte(c).unwrap_or_else(|| {
                        used = true;
                        default
                    })
                })
                .collect();
            (b, used)
        }
    }
}

/// `len` bytes at `p`, or up to and including the NUL when `len` is -1.
fn read_bytes_n(m: &Machine, p: u32, len: u32) -> Result<Vec<u8>, ExecError> {
    if len == UNSET {
        let mut b = Vec::new();
        loop {
            let x = m.mem().read_u8(p + b.len() as u32)?;
            b.push(x);
            if x == 0 {
                return Ok(b);
            }
        }
    }
    let mut b = vec![0u8; len as usize];
    m.mem().read_bytes(p, &mut b)?;
    Ok(b)
}

/// `len` UTF-16 units at `p`, or up to and including the NUL when `len` is -1.
fn read_units_n(m: &Machine, p: u32, len: u32) -> Result<Vec<u16>, ExecError> {
    let mut u = Vec::new();
    loop {
        if len != UNSET && u.len() as u32 == len {
            return Ok(u);
        }
        let x = m.mem().read_u16(p + 2 * u.len() as u32)?;
        u.push(x);
        if len == UNSET && x == 0 {
            return Ok(u);
        }
    }
}

/// Writes `out` (in `unit`-byte units) to a caller buffer of `cap` units: returns the unit
/// count, or with `cap == 0` just the size needed; 0 + `ERROR_INSUFFICIENT_BUFFER` when short.
fn deliver(m: &mut Machine, dst: u32, cap: u32, out: &[u8], unit: usize) -> Result<u32, ExecError> {
    let n = (out.len() / unit) as u32;
    if cap == 0 {
        return Ok(n);
    }
    if n > cap {
        set_last_error(m, ERROR_INSUFFICIENT_BUFFER)?;
        return Ok(0);
    }
    m.mem_mut().write_bytes(dst, out)?;
    Ok(n)
}

fn units_to_bytes(u: &[u16]) -> Vec<u8> {
    u.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

pub(crate) fn get_acp(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1252, 0)
}

pub(crate) fn get_oemcp(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 437, 0)
}

/// `BOOL IsValidCodePage(UINT)`
pub(crate) fn is_valid_code_page(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = !matches!(m.arg(0)?, 0..=3) && code_page(m.arg(0)?).is_some();
    ret(m, u32::from(ok), 1)
}

/// `BOOL GetCPInfo(UINT, LPCPINFO)`: single-byte pages, or UTF-8 (4 bytes max).
pub(crate) fn get_cp_info(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (cp, p) = (m.arg(0)?, m.arg(1)?);
    let Some(kind) = code_page(cp) else {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        return ret(m, 0, 2);
    };
    let mem = m.mem_mut();
    mem.write_bytes(p, &[0u8; 18])?;
    mem.write_u32(p, if matches!(kind, Cp::Utf8) { 4 } else { 1 })?;
    mem.write_u8(p + 4, b'?')?;
    ret(m, 1, 2)
}

/// `BOOL IsDBCSLeadByteEx(UINT, BYTE)` / `IsDBCSLeadByte(BYTE)`: no double-byte pages.
pub(crate) fn is_dbcs_lead_byte_ex(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 2)
}

pub(crate) fn is_dbcs_lead_byte(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}

/// `int MultiByteToWideChar(UINT cp, DWORD flags, LPCSTR, int, LPWSTR, int)`
pub(crate) fn multi_byte_to_wide_char(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (cp, src, len, dst, cap) = (m.arg(0)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let Some(cp) = code_page(cp).filter(|_| len != 0) else {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        return ret(m, 0, 6);
    };
    let b = read_bytes_n(m, src, len)?;
    let out = units_to_bytes(&decode(cp, &b));
    let n = deliver(m, dst, cap, &out, 2)?;
    ret(m, n, 6)
}

/// `int WideCharToMultiByte(UINT cp, DWORD, LPCWSTR, int, LPSTR, int, LPCSTR default,
/// LPBOOL used_default)`
pub(crate) fn wide_char_to_multi_byte(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (cp, src, len, dst, cap, def, used) = (
        m.arg(0)?,
        m.arg(2)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
        m.arg(6)?,
        m.arg(7)?,
    );
    let Some(cp) = code_page(cp).filter(|_| len != 0) else {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        return ret(m, 0, 8);
    };
    let u = read_units_n(m, src, len)?;
    let default = if def == 0 {
        b'?'
    } else {
        m.mem().read_u8(def)?
    };
    let (out, was_used) = encode(cp, &u, default);
    if used != 0 {
        m.mem_mut().write_u32(used, u32::from(was_used))?;
    }
    let n = deliver(m, dst, cap, &out, 1)?;
    ret(m, n, 8)
}

/// `CT_CTYPE1` flags of `c`.
fn ctype1(c: char) -> u16 {
    let mut f = 0;
    if c.is_uppercase() {
        f |= 0x1;
    }
    if c.is_lowercase() {
        f |= 0x2;
    }
    if c.is_ascii_digit() {
        f |= 0x4;
    }
    if c.is_whitespace() {
        f |= 0x8;
    }
    if !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control() && c != '\0' {
        f |= 0x10;
    }
    if c.is_control() {
        f |= 0x20;
    }
    if c == ' ' || c == '\t' {
        f |= 0x40;
    }
    if c.is_ascii_hexdigit() {
        f |= 0x80;
    }
    if c.is_alphabetic() {
        f |= 0x100;
    }
    f
}

fn string_type(m: &mut Machine, kind: u32, chars: &[u16], out: u32) -> Result<u32, ExecError> {
    for (i, &u) in chars.iter().enumerate() {
        let c = char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}');
        let v = match kind {
            1 => ctype1(c),
            4 if c.is_alphabetic() => 0x8000, // C3_ALPHA
            _ => 0,
        };
        m.mem_mut().write_u16(out + 2 * i as u32, v)?;
    }
    Ok(1)
}

/// Explicit or NUL-terminated length, not counting the NUL.
fn strip_nul(mut u: Vec<u16>, len: u32) -> Vec<u16> {
    if len == UNSET {
        u.pop();
    }
    u
}

/// `BOOL GetStringTypeW(DWORD type, LPCWSTR, int, LPWORD)`
pub(crate) fn get_string_type_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (kind, src, len, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let u = strip_nul(read_units_n(m, src, len)?, len);
    let r = string_type(m, kind, &u, out)?;
    ret(m, r, 4)
}

/// `BOOL GetStringTypeA(LCID, DWORD type, LPCSTR, int, LPWORD)`
pub(crate) fn get_string_type_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (kind, src, len, out) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let u = strip_nul(decode(Cp::Ansi, &read_bytes_n(m, src, len)?), len);
    let r = string_type(m, kind, &u, out)?;
    ret(m, r, 5)
}

fn map_case(u: &[u16], upper: bool) -> Vec<u16> {
    u.iter()
        .map(|&x| {
            let Some(c) = char::from_u32(u32::from(x)) else {
                return x;
            };
            let mut it: Box<dyn Iterator<Item = char>> = if upper {
                Box::new(c.to_uppercase())
            } else {
                Box::new(c.to_lowercase())
            };
            match (it.next(), it.next()) {
                (Some(d), None) if (d as u32) < 0x1_0000 => d as u16,
                _ => x,
            }
        })
        .collect()
}

/// A sort key: case-folded (with `NORM_IGNORECASE`) UTF-16 big-endian, then the separators
/// and terminator Windows keys end with.
fn sort_key(u: &[u16], flags: u32) -> Vec<u8> {
    let folded = if flags & NORM_IGNORECASE != 0 {
        map_case(u, true)
    } else {
        u.to_vec()
    };
    let mut k: Vec<u8> = folded
        .iter()
        .filter(|&&x| x != 0)
        .flat_map(|x| x.to_be_bytes())
        .collect();
    k.extend([1, 1, 1, 1, 0]);
    k
}

fn lc_map(u: &[u16], flags: u32) -> Option<Vec<u16>> {
    if flags & LCMAP_UPPERCASE != 0 {
        Some(map_case(u, true))
    } else if flags & LCMAP_LOWERCASE != 0 {
        Some(map_case(u, false))
    } else {
        None
    }
}

/// `int LCMapStringW(LCID, DWORD flags, LPCWSTR, int, LPWSTR, int)`
pub(crate) fn lc_map_string_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (flags, src, len, dst, cap) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let u = read_units_n(m, src, len)?;
    let n = if flags & LCMAP_SORTKEY != 0 {
        deliver(m, dst, cap, &sort_key(&u, flags), 1)?
    } else {
        let out = lc_map(&u, flags).unwrap_or(u);
        deliver(m, dst, cap, &units_to_bytes(&out), 2)?
    };
    ret(m, n, 6)
}

/// `int LCMapStringA(LCID, DWORD flags, LPCSTR, int, LPSTR, int)`
pub(crate) fn lc_map_string_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (flags, src, len, dst, cap) = (m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let u = decode(Cp::Ansi, &read_bytes_n(m, src, len)?);
    let out = if flags & LCMAP_SORTKEY != 0 {
        sort_key(&u, flags)
    } else {
        let mapped = lc_map(&u, flags).unwrap_or(u);
        encode(Cp::Ansi, &mapped, b'?').0
    };
    let n = deliver(m, dst, cap, &out, 1)?;
    ret(m, n, 6)
}

pub(crate) fn compare(a: Vec<u16>, b: Vec<u16>, flags: u32) -> u32 {
    let fold = |v: Vec<u16>| {
        let v: Vec<u16> = v.into_iter().take_while(|&x| x != 0).collect();
        if flags & NORM_IGNORECASE != 0 {
            map_case(&v, true)
        } else {
            v
        }
    };
    match fold(a).cmp(&fold(b)) {
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
        std::cmp::Ordering::Greater => 3,
    }
}

/// `int CompareStringA(LCID, DWORD flags, LPCSTR, int, LPCSTR, int)`: 1 less, 2 equal,
/// 3 greater.
pub(crate) fn compare_string_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let flags = m.arg(1)?;
    let a = decode(Cp::Ansi, &read_bytes_n(m, m.arg(2)?, m.arg(3)?)?);
    let b = decode(Cp::Ansi, &read_bytes_n(m, m.arg(4)?, m.arg(5)?)?);
    let r = compare(a, b, flags);
    ret(m, r, 6)
}

pub(crate) fn compare_string_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let flags = m.arg(1)?;
    let a = read_units_n(m, m.arg(2)?, m.arg(3)?)?;
    let b = read_units_n(m, m.arg(4)?, m.arg(5)?)?;
    let r = compare(a, b, flags);
    ret(m, r, 6)
}

const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// English (United States) locale data.
fn locale_value(kind: u32) -> Option<String> {
    let s = match kind {
        0x01 | 0x09 => "0409",
        0x02 => "English (United States)",
        0x03 => "ENU",
        0x04 | 0x1001 => "English",
        0x05 | 0x0A | 0x0D | 0x12 => "1",
        0x06 | 0x08 | 0x1002 => "United States",
        0x07 => "USA",
        0x0B => "437",
        0x0C | 0x0F | 0x17 => ",",
        0x0E | 0x16 => ".",
        0x10 | 0x18 => "3;0",
        0x11 | 0x19 => "2",
        0x14 => "$",
        0x15 => "USD",
        0x1B | 0x1C | 0x21 | 0x23 | 0x25 | 0x100C => "0",
        0x1D => "/",
        0x1E => ":",
        0x1F => "M/d/yyyy",
        0x20 => "dddd, MMMM dd, yyyy",
        0x28 => "AM",
        0x29 => "PM",
        0x2A..=0x30 => DAYS[(kind - 0x2A) as usize],
        0x31..=0x37 => return Some(DAYS[(kind - 0x31) as usize][..3].to_owned()),
        0x38..=0x43 => MONTHS[(kind - 0x38) as usize],
        0x44..=0x4F => return Some(MONTHS[(kind - 0x44) as usize][..3].to_owned()),
        0x50 => "",
        0x51 => "-",
        0x59 => "en",
        0x5A => "US",
        0x1003 => "h:mm:ss tt",
        0x1004 => "1252",
        0x1009 => "6",
        0x1014 => "10000",
        _ => return None,
    };
    Some(s.to_owned())
}

fn get_locale_info(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (kind, buf, cap) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let number = kind & LOCALE_RETURN_NUMBER != 0;
    let Some(v) = locale_value(kind & !(LOCALE_NOUSEROVERRIDE | LOCALE_RETURN_NUMBER)) else {
        eprintln!("[win-api] GetLocaleInfo: unknown LCTYPE 0x{kind:x}");
        set_last_error(m, ERROR_INVALID_FLAGS)?;
        return ret(m, 0, 4);
    };
    let unit = if wide { 2 } else { 1 };
    let out = if number {
        v.parse::<u32>().unwrap_or(0).to_le_bytes().to_vec()
    } else if wide {
        crate::utf16z(&v)
    } else {
        let mut b = encode_cp1252(&v).0;
        b.push(0);
        b
    };
    let n = deliver(m, buf, cap, &out, unit)?;
    ret(m, n, 4)
}

/// `int GetLocaleInfoA(LCID, LCTYPE, LPSTR, int)`
pub(crate) fn get_locale_info_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_locale_info(m, false)
}

pub(crate) fn get_locale_info_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_locale_info(m, true)
}

/// `LCID GetUserDefaultLCID(void)` and friends (also `LANGID` variants).
pub(crate) fn get_default_lcid(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, LCID, 0)
}

/// `BOOL IsValidLocale(LCID, DWORD)`
pub(crate) fn is_valid_locale(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = matches!(m.arg(0)?, 0x409 | 0x400 | 0x800 | 0x7F);
    ret(m, u32::from(ok), 2)
}

/// `BOOL EnumSystemLocalesA(LOCALE_ENUMPROCA, DWORD)`: calls the guest callback once, with
/// `"00000409"`.
pub(crate) fn enum_system_locales_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cb = m.arg(0)?;
    let s = crate::alloc_guest(m, b"00000409\0")?;
    m.call(cb, &[s])?;
    let _ = read_cstr(m, s)?;
    ret(m, 1, 2)
}
