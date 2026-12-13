//! `lstr*`: NUL-terminated string helpers. Comparisons are the same ordinal ones as
//! `CompareString` here; a NULL string is empty.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{cp1252_char, read_wstr};

const NORM_IGNORECASE: u32 = 1;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// The string's code units (without the terminator); NULL is empty.
fn units(m: &Machine, p: u32, wide: bool) -> Result<Vec<u16>, ExecError> {
    if p == 0 {
        return Ok(Vec::new());
    }
    Ok(if wide {
        read_wstr(m, p)?.encode_utf16().collect()
    } else {
        let mut b = Vec::new();
        for i in 0.. {
            let c = m.mem().read_u8(p + i)?;
            if c == 0 {
                break;
            }
            b.push(c);
        }
        b.into_iter().map(|c| cp1252_char(c) as u16).collect()
    })
}

fn write_units(m: &mut Machine, p: u32, u: &[u16], wide: bool) -> Result<(), ExecError> {
    let bytes: Vec<u8> = if wide {
        u.iter().chain([&0]).flat_map(|c| c.to_le_bytes()).collect()
    } else {
        let s = String::from_utf16_lossy(u);
        let mut b = crate::encode_cp1252(&s).0;
        b.push(0);
        b
    };
    m.mem_mut().write_bytes(p, &bytes)?;
    Ok(())
}

fn lstrlen(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let n = units(m, p, wide)?.len();
    ret(m, n as u32, 1)
}

/// `int lstrlenW(LPCWSTR)`
pub(crate) fn lstrlen_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrlen(m, true)
}

pub(crate) fn lstrlen_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrlen(m, false)
}

fn lstrcpy(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let u = units(m, src, wide)?;
    write_units(m, dst, &u, wide)?;
    ret(m, dst, 2)
}

/// `LPWSTR lstrcpyW(LPWSTR dst, LPCWSTR src)`
pub(crate) fn lstrcpy_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcpy(m, true)
}

pub(crate) fn lstrcpy_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcpy(m, false)
}

fn lstrcpyn(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (dst, src, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    if n == 0 {
        return ret(m, dst, 3);
    }
    let mut u = units(m, src, wide)?;
    u.truncate(n as usize - 1);
    write_units(m, dst, &u, wide)?;
    ret(m, dst, 3)
}

/// `LPWSTR lstrcpynW(LPWSTR dst, LPCWSTR src, int n)`: at most `n - 1` characters, terminated.
pub(crate) fn lstrcpyn_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcpyn(m, true)
}

pub(crate) fn lstrcpyn_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcpyn(m, false)
}

fn lstrcat(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (dst, src) = (m.arg(0)?, m.arg(1)?);
    let mut u = units(m, dst, wide)?;
    u.extend(units(m, src, wide)?);
    write_units(m, dst, &u, wide)?;
    ret(m, dst, 2)
}

/// `LPWSTR lstrcatW(LPWSTR dst, LPCWSTR src)`
pub(crate) fn lstrcat_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcat(m, true)
}

pub(crate) fn lstrcat_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcat(m, false)
}

fn lstrcmp(m: &mut Machine, wide: bool, flags: u32) -> Result<HostRet, ExecError> {
    let (a, b) = (units(m, m.arg(0)?, wide)?, units(m, m.arg(1)?, wide)?);
    let r = super::locale::compare(a, b, flags) as i32 - 2;
    ret(m, r as u32, 2)
}

/// `int lstrcmpW(LPCWSTR, LPCWSTR)`: <0, 0, >0.
pub(crate) fn lstrcmp_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcmp(m, true, 0)
}

pub(crate) fn lstrcmp_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcmp(m, false, 0)
}

pub(crate) fn lstrcmpi_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcmp(m, true, NORM_IGNORECASE)
}

pub(crate) fn lstrcmpi_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    lstrcmp(m, false, NORM_IGNORECASE)
}
