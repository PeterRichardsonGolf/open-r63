//! advapi32.dll: the user name and an in-memory registry. The registry starts empty (every
//! open of an existing-looking key fails with `ERROR_FILE_NOT_FOUND`) and holds what the guest
//! writes for the life of the process.

use std::collections::BTreeMap;

use x86_jit::{ExecError, HostRet, Machine};

use crate::{
    Entry, Object, encode_cp1252, read_cstr, read_wstr, set_last_error, state, state_mut, utf16z,
};

const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_MORE_DATA: u32 = 234;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_MULTI_SZ: u32 = 7;
pub(crate) const USER_NAME: &str = "Player";

/// Registry contents: uppercase key path -> uppercase value name -> (type, data). String
/// values are kept as UTF-16.
#[derive(Debug, Default)]
pub struct Registry {
    keys: BTreeMap<String, BTreeMap<String, (u32, Vec<u8>)>>,
}

const A: &str = "advapi32.dll";

pub(crate) const FUNCTIONS: &[Entry] = &[
    (A, "GetUserNameA", get_user_name_a),
    (A, "GetUserNameW", get_user_name_w),
    (A, "RegOpenKeyA", reg_open_key_a),
    (A, "RegOpenKeyW", reg_open_key_w),
    (A, "RegOpenKeyExA", reg_open_key_ex_a),
    (A, "RegOpenKeyExW", reg_open_key_ex_w),
    (A, "RegCreateKeyA", reg_create_key_a),
    (A, "RegCreateKeyW", reg_create_key_w),
    (A, "RegCloseKey", reg_close_key),
    (A, "RegQueryValueExA", reg_query_value_ex_a),
    (A, "RegQueryValueExW", reg_query_value_ex_w),
    (A, "RegSetValueExA", reg_set_value_ex_a),
    (A, "RegSetValueExW", reg_set_value_ex_w),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn get_user_name(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (buf, size_p) = (m.arg(0)?, m.arg(1)?);
    let cap = m.mem().read_u32(size_p)?;
    let need = USER_NAME.len() as u32 + 1;
    m.mem_mut().write_u32(size_p, need)?;
    if cap < need {
        set_last_error(m, ERROR_INSUFFICIENT_BUFFER)?;
        return ret(m, 0, 2);
    }
    let bytes = if wide {
        utf16z(USER_NAME)
    } else {
        let mut b = USER_NAME.as_bytes().to_vec();
        b.push(0);
        b
    };
    m.mem_mut().write_bytes(buf, &bytes)?;
    ret(m, 1, 2)
}

/// `BOOL GetUserNameA(LPSTR, LPDWORD size)`: "Player"; the size includes the terminator.
fn get_user_name_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_user_name(m, false)
}

fn get_user_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_user_name(m, true)
}

fn root_name(h: u32) -> Option<&'static str> {
    Some(match h {
        0x8000_0000 => "HKCR",
        0x8000_0001 => "HKCU",
        0x8000_0002 => "HKLM",
        0x8000_0003 => "HKU",
        0x8000_0005 => "HKCC",
        _ => return None,
    })
}

/// The path of an open key handle.
fn key_path(m: &Machine, h: u32) -> Option<String> {
    root_name(h)
        .map(str::to_owned)
        .or_else(|| match state(m).handles.get(h) {
            Some(Object::RegKey(p)) => Some(p.clone()),
            _ => None,
        })
}

fn join(base: &str, sub: &str) -> String {
    let mut p = base.to_owned();
    for c in sub.split('\\').filter(|c| !c.is_empty()) {
        p.push('\\');
        p.push_str(&c.to_uppercase());
    }
    p
}

fn open_key(
    m: &mut Machine,
    h: u32,
    sub: Option<String>,
    create: bool,
    out: u32,
) -> Result<u32, ExecError> {
    let Some(base) = key_path(m, h) else {
        return Ok(ERROR_INVALID_HANDLE);
    };
    let path = join(&base, sub.as_deref().unwrap_or(""));
    let st = state_mut(m);
    let exists = root_name(h).is_some() && path == base || st.registry.keys.contains_key(&path);
    if !exists {
        if !create {
            return Ok(ERROR_FILE_NOT_FOUND);
        }
        // Create the key and its parents.
        let mut p = base.clone();
        for c in path[base.len()..].split('\\').filter(|c| !c.is_empty()) {
            p.push('\\');
            p.push_str(c);
            st.registry.keys.entry(p.clone()).or_default();
        }
    }
    let handle = st.handles.insert(Object::RegKey(path));
    m.mem_mut().write_u32(out, handle)?;
    Ok(ERROR_SUCCESS)
}

fn sub_arg(m: &Machine, n: u32, wide: bool) -> Result<Option<String>, ExecError> {
    let p = m.arg(n)?;
    if p == 0 {
        return Ok(None);
    }
    Ok(Some(if wide {
        read_wstr(m, p)?
    } else {
        read_cstr(m, p)?
    }))
}

/// `LONG RegOpenKeyA(HKEY, LPCSTR, PHKEY)`
fn reg_open_key_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(2)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 3)
}

fn reg_open_key_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(2)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 3)
}

/// `LONG RegOpenKeyExA(HKEY, LPCSTR, DWORD options, REGSAM, PHKEY)`
fn reg_open_key_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(4)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 5)
}

fn reg_open_key_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(4)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 5)
}

/// `LONG RegCreateKeyA(HKEY, LPCSTR, PHKEY)`
fn reg_create_key_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(2)?);
    let r = open_key(m, h, sub, true, out)?;
    ret(m, r, 3)
}

fn reg_create_key_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(2)?);
    let r = open_key(m, h, sub, true, out)?;
    ret(m, r, 3)
}

/// `LONG RegCloseKey(HKEY)`
fn reg_close_key(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = if root_name(h).is_some() {
        ERROR_SUCCESS
    } else {
        match state(m).handles.get(h) {
            Some(Object::RegKey(_)) => {
                state_mut(m).handles.close(h);
                ERROR_SUCCESS
            }
            _ => ERROR_INVALID_HANDLE,
        }
    };
    ret(m, r, 1)
}

fn is_string(ty: u32) -> bool {
    matches!(ty, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ)
}

fn query_value(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, name, ty_p, data, cb_p) = (
        m.arg(0)?,
        sub_arg(m, 1, wide)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
    );
    let Some(path) = key_path(m, h) else {
        return ret(m, ERROR_INVALID_HANDLE, 6);
    };
    let name = name.unwrap_or_default().to_uppercase();
    let Some((ty, raw)) = state(m)
        .registry
        .keys
        .get(&path)
        .and_then(|vals| vals.get(&name))
        .cloned()
    else {
        return ret(m, ERROR_FILE_NOT_FOUND, 6);
    };
    let bytes = if is_string(ty) && !wide {
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        encode_cp1252(&String::from_utf16_lossy(&units)).0
    } else {
        raw
    };
    if ty_p != 0 {
        m.mem_mut().write_u32(ty_p, ty)?;
    }
    let mut r = ERROR_SUCCESS;
    if cb_p != 0 {
        let cap = m.mem().read_u32(cb_p)?;
        if data != 0 {
            if cap < bytes.len() as u32 {
                r = ERROR_MORE_DATA;
            } else {
                m.mem_mut().write_bytes(data, &bytes)?;
            }
        }
        m.mem_mut().write_u32(cb_p, bytes.len() as u32)?;
    }
    ret(m, r, 6)
}

/// `LONG RegQueryValueExA(HKEY, LPCSTR, LPDWORD, LPDWORD type, LPBYTE, LPDWORD size)`
fn reg_query_value_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    query_value(m, false)
}

fn reg_query_value_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    query_value(m, true)
}

fn set_value(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, name, ty, data, cb) = (
        m.arg(0)?,
        sub_arg(m, 1, wide)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
    );
    let Some(path) = key_path(m, h) else {
        return ret(m, ERROR_INVALID_HANDLE, 6);
    };
    let mut raw = vec![0u8; cb as usize];
    m.mem().read_bytes(data, &mut raw)?;
    if is_string(ty) && !wide {
        let s: String = raw.iter().map(|&b| crate::cp1252_char(b)).collect();
        raw = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    }
    let name = name.unwrap_or_default().to_uppercase();
    state_mut(m)
        .registry
        .keys
        .entry(path)
        .or_default()
        .insert(name, (ty, raw));
    ret(m, ERROR_SUCCESS, 6)
}

/// `LONG RegSetValueExA(HKEY, LPCSTR, DWORD, DWORD type, const BYTE*, DWORD)`
fn reg_set_value_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_value(m, false)
}

fn reg_set_value_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_value(m, true)
}
