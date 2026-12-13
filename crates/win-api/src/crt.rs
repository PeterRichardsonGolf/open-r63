//! The Universal CRT apisets (`api-ms-win-crt-*`) that MinGW-built community DLL mods import:
//! the few functions they actually call, hosted. The game's own msvcrt/msvcr71 stay translated.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{alloc_guest, cp1252_char, read_cstr, read_wstr, state_mut};

pub(crate) const RUNTIME: &str = "api-ms-win-crt-runtime-l1-1-0.dll";
pub(crate) const STDIO: &str = "api-ms-win-crt-stdio-l1-1-0.dll";
pub(crate) const PRIVATE: &str = "api-ms-win-crt-private-l1-1-0.dll";
pub(crate) const STRING: &str = "api-ms-win-crt-string-l1-1-0.dll";
pub(crate) const CONVERT: &str = "api-ms-win-crt-convert-l1-1-0.dll";

pub(crate) const FUNCTIONS: &[(&str, &str, x86_jit::HostFn)] = &[
    (RUNTIME, "_initterm", initterm),
    (RUNTIME, "_initterm_e", initterm_e),
    (RUNTIME, "abort", abort),
    (STDIO, "__acrt_iob_func", acrt_iob_func),
    (STDIO, "__stdio_common_vfprintf", stdio_common_vfprintf),
    (PRIVATE, "memcpy", memcpy),
    (STRING, "strlen", strlen),
    (STRING, "strcpy", strcpy),
    (STRING, "strcmp", strcmp),
    (STRING, "_stricmp", stricmp),
    (STRING, "isalnum", isalnum),
    (CONVERT, "atof", atof),
    (STDIO, "__stdio_common_vsprintf", stdio_common_vsprintf),
];

/// Guest addresses of the fake `FILE` structures for stdin, stdout and stderr.
struct Files([u32; 3]);

/// `void _initterm(PVFV* first, PVFV* last)`: calls each non-null entry in order.
fn initterm(m: &mut Machine) -> Result<HostRet, ExecError> {
    run_table(m)?;
    Ok(HostRet::Ret)
}

/// `int _initterm_e(PIFV* first, PIFV* last)`: stops at the first non-zero result and returns it.
fn initterm_e(m: &mut Machine) -> Result<HostRet, ExecError> {
    let r = run_table(m)?;
    m.set_eax(r);
    Ok(HostRet::Ret)
}

fn run_table(m: &mut Machine) -> Result<u32, ExecError> {
    let (first, last) = (m.arg(0)?, m.arg(1)?);
    let mut p = first;
    while p < last {
        let f = m.mem().read_u32(p)?;
        if f != 0 {
            let r = m.call(f, &[])?;
            if r != 0 {
                return Ok(r);
            }
        }
        p += 4;
    }
    Ok(0)
}

/// `void abort(void)`: the guest gave up. Stops with a named error (the crash bundle shows it).
fn abort(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Err(ExecError::Host("guest called abort()".into()))
}

/// `void* memcpy(void* dst, const void* src, size_t n)`; overlap-safe.
fn memcpy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let mut buf = vec![0u8; n as usize];
    m.mem().read_bytes(src, &mut buf)?;
    m.mem_mut().write_bytes(dst, &buf)?;
    m.set_eax(dst);
    Ok(HostRet::Ret)
}

/// `FILE* __acrt_iob_func(unsigned index)`: 0 = stdin, 1 = stdout, 2 = stderr.
fn acrt_iob_func(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)? as usize;
    if m.ext::<Files>().is_none() {
        let mut a = [0u32; 3];
        for slot in &mut a {
            *slot = alloc_guest(m, &[0u8; 64])?;
        }
        m.set_ext(Files(a));
    }
    let p = m.ext::<Files>().and_then(|f| f.0.get(i).copied());
    m.set_eax(p.unwrap_or(0));
    Ok(HostRet::Ret)
}

/// `int __stdio_common_vfprintf(uint64 options, FILE*, const char* fmt, _locale_t, va_list)`:
/// formats into the process's stdout or stderr buffer (what the telemetry shows) and returns the
/// length. Other streams are formatted and discarded.
fn stdio_common_vfprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (stream, fmt, va) = (m.arg(2)?, m.arg(3)?, m.arg(5)?);
    let fmt = read_cstr_bytes(m, fmt)?;
    let out = format_printf(m, &fmt, va)?;
    let which = m
        .ext::<Files>()
        .and_then(|f| f.0.iter().position(|&p| p == stream));
    match which {
        Some(1) => state_mut(m).stdout.extend_from_slice(&out),
        Some(2) => state_mut(m).stderr.extend_from_slice(&out),
        _ => {}
    }
    if which.is_some() {
        eprint!("[guest stdio] {}", String::from_utf8_lossy(&out));
    }
    m.set_eax(out.len() as u32);
    Ok(HostRet::Ret)
}

/// `size_t strlen(const char*)`.
fn strlen(m: &mut Machine) -> Result<HostRet, ExecError> {
    let s = read_cstr_bytes(m, m.arg(0)?)?;
    m.set_eax(s.len() as u32);
    Ok(HostRet::Ret)
}

/// `char* strcpy(char* dst, const char* src)`: copies the NUL too; returns `dst`.
fn strcpy(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let mut s = read_cstr_bytes(m, src)?;
    s.push(0);
    m.mem_mut().write_bytes(dst, &s)?;
    m.set_eax(dst);
    Ok(HostRet::Ret)
}

fn compare(a: &[u8], b: &[u8], fold: bool) -> u32 {
    let f = |c: u8| if fold { c.to_ascii_lowercase() } else { c };
    let ord = a.iter().map(|&c| f(c)).cmp(b.iter().map(|&c| f(c)));
    ord as i32 as u32
}

/// `int strcmp(const char*, const char*)`: byte order, sign only.
fn strcmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (read_cstr_bytes(m, m.arg(0)?)?, read_cstr_bytes(m, m.arg(1)?)?);
    m.set_eax(compare(&a, &b, false));
    Ok(HostRet::Ret)
}

/// `int _stricmp(const char*, const char*)`: ASCII case folded (the C locale).
fn stricmp(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (read_cstr_bytes(m, m.arg(0)?)?, read_cstr_bytes(m, m.arg(1)?)?);
    m.set_eax(compare(&a, &b, true));
    Ok(HostRet::Ret)
}

/// `int isalnum(int)`: the C locale (ASCII letters and digits only).
fn isalnum(m: &mut Machine) -> Result<HostRet, ExecError> {
    let c = m.arg(0)?;
    m.set_eax(u32::from(u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric())));
    Ok(HostRet::Ret)
}

/// `double atof(const char*)`: the longest numeric prefix after leading white space (0 if
/// none); the result goes back in ST(0).
fn atof(m: &mut Machine) -> Result<HostRet, ExecError> {
    let s = read_cstr_bytes(m, m.arg(0)?)?;
    let s = String::from_utf8_lossy(&s);
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let ok = |n: usize| t[..n].parse::<f64>().ok();
    let v = (1..=t.len())
        .rev()
        .filter(|&n| t.is_char_boundary(n))
        .find_map(ok)
        .unwrap_or(0.0);
    m.fpu_push(v);
    Ok(HostRet::Ret)
}

/// `int __stdio_common_vsprintf(uint64 options, char* buf, size_t size, const char* fmt,
/// _locale_t, va_list)`: formats into `buf` (cut to `size - 1` bytes, always NUL terminated
/// when `size > 0`) and returns the full length.
fn stdio_common_vsprintf(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (buf, size, fmt, va) = (m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(6)?);
    let fmt = read_cstr_bytes(m, fmt)?;
    let mut out = format_printf(m, &fmt, va)?;
    let full = out.len() as u32;
    if size > 0 {
        out.truncate(size as usize - 1);
        out.push(0);
        m.mem_mut().write_bytes(buf, &out)?;
    }
    m.set_eax(full);
    Ok(HostRet::Ret)
}

fn read_cstr_bytes(m: &Machine, mut p: u32) -> Result<Vec<u8>, ExecError> {
    let mut v = Vec::new();
    loop {
        match m.mem().read_u8(p)? {
            0 => return Ok(v),
            b => v.push(b),
        }
        p = p.wrapping_add(1);
    }
}

/// A cursor over a guest `va_list` (arguments packed on the stack: 4 bytes, doubles and
/// 64-bit integers 8).
struct VaList(u32);

impl VaList {
    fn u32(&mut self, m: &Machine) -> Result<u32, ExecError> {
        let v = m.mem().read_u32(self.0)?;
        self.0 += 4;
        Ok(v)
    }
    fn u64(&mut self, m: &Machine) -> Result<u64, ExecError> {
        let v = m.mem().read_u64(self.0)?;
        self.0 += 8;
        Ok(v)
    }
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

fn pad(out: &mut Vec<u8>, body: &[u8], sp: &Spec, numeric: bool) {
    let n = body.len();
    if n >= sp.width {
        out.extend_from_slice(body);
    } else if sp.left {
        out.extend_from_slice(body);
        out.resize(out.len() + sp.width - n, b' ');
    } else if sp.zero && numeric {
        // Zeros go after the sign / 0x prefix.
        let sign = body
            .iter()
            .take_while(|&&b| matches!(b, b'+' | b'-' | b' '))
            .count();
        let sign = if body[sign..].starts_with(b"0x") || body[sign..].starts_with(b"0X") {
            sign + 2
        } else {
            sign
        };
        out.extend_from_slice(&body[..sign]);
        out.resize(out.len() + sp.width - n, b'0');
        out.extend_from_slice(&body[sign..]);
    } else {
        out.resize(out.len() + sp.width - n, b' ');
        out.extend_from_slice(body);
    }
}

/// C-style `%e`: `d.ddde+XX`.
fn fmt_e(v: f64, prec: usize, upper: bool) -> String {
    let s = format!("{v:.prec$e}");
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let e = format!(
        "{mant}e{}{:02}",
        if exp < 0 { '-' } else { '+' },
        exp.unsigned_abs()
    );
    if upper { e.to_uppercase() } else { e }
}

fn fmt_g(v: f64, prec: usize, alt: bool, upper: bool) -> String {
    let p = prec.max(1);
    if v == 0.0 {
        return if alt {
            format!("{v:.*}", p - 1)
        } else {
            "0".into()
        };
    }
    let exp = fmt_e(v, p - 1, false)
        .split_once('e')
        .and_then(|(_, e)| e.parse::<i32>().ok())
        .unwrap_or(0);
    let strip = |s: String| -> String {
        if alt || !s.contains('.') {
            return s;
        }
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    if exp < -4 || exp >= p as i32 {
        let e = fmt_e(v, p - 1, upper);
        let (m, x) = e.split_at(e.find(['e', 'E']).unwrap_or(e.len()));
        format!("{}{x}", strip(m.to_owned()))
    } else {
        strip(format!("{v:.*}", (p as i32 - 1 - exp).max(0) as usize))
    }
}

/// `printf` formatting over a guest `va_list`: flags `-+ #0`, width, precision (also `*`),
/// length `h hh l ll z j t I64 w`, and `d i u x X o c s p f F e E g G %`.
fn format_printf(m: &Machine, fmt: &[u8], va: u32) -> Result<Vec<u8>, ExecError> {
    let mut va = VaList(va);
    let mut out = Vec::new();
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut sp = Spec::default();
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => sp.left = true,
                b'+' => sp.plus = true,
                b' ' => sp.space = true,
                b'#' => sp.alt = true,
                b'0' => sp.zero = true,
                _ => break,
            }
            i += 1;
        }
        if fmt.get(i) == Some(&b'*') {
            let w = va.u32(m)? as i32;
            sp.left |= w < 0;
            sp.width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while let Some(d) = fmt.get(i).filter(|b| b.is_ascii_digit()) {
                sp.width = sp.width * 10 + usize::from(d - b'0');
                i += 1;
            }
        }
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            if fmt.get(i) == Some(&b'*') {
                let p = va.u32(m)? as i32;
                sp.prec = (p >= 0).then_some(p as usize);
                i += 1;
            } else {
                let mut p = 0usize;
                while let Some(d) = fmt.get(i).filter(|b| b.is_ascii_digit()) {
                    p = p * 10 + usize::from(d - b'0');
                    i += 1;
                }
                sp.prec = Some(p);
            }
        }
        // Length: bits of the integer argument (32 or 64), and whether `s`/`c` are wide.
        let (mut wide64, mut short, mut wide_chr) = (false, 0u8, false);
        loop {
            match fmt.get(i) {
                Some(b'l') if fmt.get(i + 1) == Some(&b'l') => {
                    wide64 = true;
                    i += 2;
                }
                Some(b'l') => {
                    wide_chr = true;
                    i += 1;
                }
                Some(b'h') => {
                    short += 1;
                    i += 1;
                }
                Some(b'j') => {
                    wide64 = true;
                    i += 1;
                }
                Some(b'z' | b't') => i += 1,
                Some(b'w') => {
                    wide_chr = true;
                    i += 1;
                }
                Some(b'I') if fmt[i..].starts_with(b"I64") => {
                    wide64 = true;
                    i += 3;
                }
                Some(b'I') if fmt[i..].starts_with(b"I32") => i += 3,
                _ => break,
            }
        }
        let Some(&conv) = fmt.get(i) else { break };
        i += 1;
        match conv {
            b'%' => out.push(b'%'),
            b'd' | b'i' => {
                let v: i64 = if wide64 {
                    va.u64(m)? as i64
                } else {
                    let r = va.u32(m)?;
                    match short {
                        0 => i64::from(r as i32),
                        1 => i64::from(r as i16),
                        _ => i64::from(r as i8),
                    }
                };
                let mut digits = v.unsigned_abs().to_string();
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let sign = if v < 0 {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                sp.zero &= sp.prec.is_none();
                pad(&mut out, format!("{sign}{digits}").as_bytes(), &sp, true);
            }
            b'u' | b'x' | b'X' | b'o' => {
                let v: u64 = if wide64 {
                    va.u64(m)?
                } else {
                    let r = va.u32(m)?;
                    match short {
                        0 => u64::from(r),
                        1 => u64::from(r as u16),
                        _ => u64::from(r as u8),
                    }
                };
                let mut digits = match conv {
                    b'u' => v.to_string(),
                    b'x' => format!("{v:x}"),
                    b'X' => format!("{v:X}"),
                    _ => format!("{v:o}"),
                };
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let prefix = match (sp.alt && v != 0, conv) {
                    (true, b'x') => "0x",
                    (true, b'X') => "0X",
                    (true, b'o') => "0",
                    _ => "",
                };
                sp.zero &= sp.prec.is_none();
                pad(&mut out, format!("{prefix}{digits}").as_bytes(), &sp, true);
            }
            b'p' => {
                let v = va.u32(m)?;
                pad(&mut out, format!("{v:08X}").as_bytes(), &sp, false);
            }
            b'c' => {
                let v = va.u32(m)?;
                let ch = if wide_chr {
                    char::from_u32(v & 0xFFFF).unwrap_or('?').to_string()
                } else {
                    cp1252_char(v as u8).to_string()
                };
                pad(&mut out, ch.as_bytes(), &sp, false);
            }
            b's' | b'S' => {
                let p = va.u32(m)?;
                // `%s` is narrow unless `l`/`w`; `%S` is the opposite (MSVC).
                let wide = wide_chr != (conv == b'S');
                let mut s = if p == 0 {
                    "(null)".to_owned()
                } else if wide {
                    read_wstr(m, p)?
                } else {
                    read_cstr(m, p)?
                };
                if let Some(n) = sp.prec {
                    s = s.chars().take(n).collect();
                }
                pad(&mut out, s.as_bytes(), &sp, false);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let v = f64::from_bits(va.u64(m)?);
                let prec = sp.prec.unwrap_or(6);
                let mut body = if v.is_nan() {
                    "nan".to_owned()
                } else if v.is_infinite() {
                    "inf".to_owned()
                } else {
                    match conv {
                        b'f' | b'F' => format!("{:.prec$}", v.abs()),
                        b'e' | b'E' => fmt_e(v.abs(), prec, conv == b'E'),
                        _ => fmt_g(v.abs(), prec, sp.alt, conv == b'G'),
                    }
                };
                let neg = v.is_sign_negative() && !v.is_nan();
                let sign = if neg {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                body.insert_str(0, sign);
                sp.zero &= v.is_finite();
                pad(&mut out, body.as_bytes(), &sp, true);
            }
            // `%n` and anything unknown: print it literally rather than guess an argument.
            other => {
                out.push(b'%');
                out.push(other);
            }
        }
    }
    Ok(out)
}
