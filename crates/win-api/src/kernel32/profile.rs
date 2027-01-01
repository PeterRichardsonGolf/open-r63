//! Private profile (ini) files. Reads come through the VFS (overlay over game); writes go to
//! the overlay. A bare file name means the Windows directory, which the VFS does not map: those
//! read as empty and writes fail.

use x86_jit::{ExecError, HostRet, Machine};

use crate::vfs::ask::{self, Ask};
use crate::{cp1252_byte, cp1252_char, read_cstr, state};

/// One ini file: sections in order, each with its keys in order (original case).
type Ini = Vec<(String, Vec<(String, String)>)>;

fn parse(text: &str) -> Ini {
    let mut ini: Ini = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            ini.push((name.trim().to_owned(), Vec::new()));
        } else if let (Some((k, v)), Some(sec)) = (line.split_once('='), ini.last_mut()) {
            sec.1.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    ini
}

fn render(ini: &Ini) -> String {
    let mut s = String::new();
    for (name, keys) in ini {
        s.push_str(&format!("[{name}]\r\n"));
        for (k, v) in keys {
            s.push_str(&format!("{k}={v}\r\n"));
        }
        s.push_str("\r\n");
    }
    s
}

fn load(m: &Machine, file: &str) -> Ini {
    ask::timed(Ask::Ini, || {
        state(m)
            .vfs
            .resolve_read(file)
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| parse(&b.iter().map(|&c| cp1252_char(c)).collect::<String>()))
            .unwrap_or_default()
    })
}

fn section<'a>(ini: &'a Ini, name: &str) -> Option<&'a Vec<(String, String)>> {
    ini.iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, k)| k)
}

fn opt_str(m: &Machine, p: u32) -> Result<Option<String>, ExecError> {
    if p == 0 {
        Ok(None)
    } else {
        read_cstr(m, p).map(Some)
    }
}

fn bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| cp1252_byte(c).unwrap_or(b'?')).collect()
}

/// `DWORD GetPrivateProfileStringA(app, key, default, buf, size, file)`: with a NULL `app`
/// the section names, with a NULL `key` the section's keys (NUL-separated, double-NUL ended).
pub(crate) fn get_private_profile_string_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (app, key) = (opt_str(m, m.arg(0)?)?, opt_str(m, m.arg(1)?)?);
    let dflt = opt_str(m, m.arg(2)?)?.unwrap_or_default();
    let (buf, size, file) = (m.arg(3)?, m.arg(4)?, read_cstr(m, m.arg(5)?)?);
    let ini = load(m, &file);
    let list = |items: Vec<&String>| {
        let mut b = Vec::new();
        for i in items {
            b.extend(bytes(i));
            b.push(0);
        }
        b
    };
    let n = match (app, key) {
        (None, _) => Some(list(ini.iter().map(|(n, _)| n).collect())),
        (Some(a), None) => Some(list(
            section(&ini, &a).map_or(Vec::new(), |k| k.iter().map(|(k, _)| k).collect()),
        )),
        _ => None,
    };
    let n = if let Some(mut b) = n {
        // A list: truncated lists end with two NULs inside the buffer (size - 2 returned).
        if size < 2 {
            0
        } else {
            let fits = b.len() < size as usize;
            if !fits {
                b.truncate(size as usize - 2);
                b.push(0);
            }
            b.push(0);
            m.mem_mut().write_bytes(buf, &b)?;
            (b.len() - 1).min(size as usize - 2) as u32
        }
    } else {
        let (app, key) = (read_cstr(m, m.arg(0)?)?, read_cstr(m, m.arg(1)?)?);
        let value = section(&ini, &app)
            .and_then(|s| s.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)))
            .map_or(dflt, |(_, v)| v.clone());
        if size == 0 {
            0
        } else {
            let mut b = bytes(&value);
            b.truncate(size as usize - 1);
            let n = b.len() as u32;
            b.push(0);
            m.mem_mut().write_bytes(buf, &b)?;
            n
        }
    };
    m.set_eax(n);
    Ok(HostRet::RetN(24))
}

/// `UINT GetPrivateProfileIntA(app, key, default, file)`: leading decimal digits, else the
/// default.
pub(crate) fn get_private_profile_int_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (app, key, dflt) = (
        read_cstr(m, m.arg(0)?)?,
        read_cstr(m, m.arg(1)?)?,
        m.arg(2)?,
    );
    let file = read_cstr(m, m.arg(3)?)?;
    let ini = load(m, &file);
    let v = section(&ini, &app)
        .and_then(|s| s.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)))
        .and_then(|(_, v)| {
            let (neg, digits) = v
                .strip_prefix('-')
                .map_or((false, v.as_str()), |d| (true, d));
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            let n: i64 = digits[..end].parse().ok()?;
            Some((if neg { -n } else { n }) as u32)
        })
        .unwrap_or(dflt);
    m.set_eax(v);
    Ok(HostRet::RetN(16))
}

/// `BOOL WritePrivateProfileStringA(app, key, value, file)`: a NULL key deletes the section, a
/// NULL value deletes the key.
pub(crate) fn write_private_profile_string_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let app = read_cstr(m, m.arg(0)?)?;
    let (key, value) = (opt_str(m, m.arg(1)?)?, opt_str(m, m.arg(2)?)?);
    let file = read_cstr(m, m.arg(3)?)?;
    let mut ini = load(m, &file);
    let idx = match ini.iter().position(|(n, _)| n.eq_ignore_ascii_case(&app)) {
        Some(i) => i,
        None => {
            ini.push((app.clone(), Vec::new()));
            ini.len() - 1
        }
    };
    match (key, value) {
        (None, _) => {
            ini.remove(idx);
        }
        (Some(k), None) => ini[idx].1.retain(|(x, _)| !x.eq_ignore_ascii_case(&k)),
        (Some(k), Some(v)) => {
            let keys = &mut ini[idx].1;
            match keys.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(&k)) {
                Some(e) => e.1 = v,
                None => keys.push((k, v)),
            }
        }
    }
    let ok = state(m)
        .vfs
        .resolve_write(&file)
        .ok()
        .is_some_and(|p| std::fs::write(p, bytes(&render(&ini))).is_ok());
    m.set_eax(u32::from(ok));
    Ok(HostRet::RetN(16))
}
