//! Paths, directories, attributes and directory enumeration, all through the [`crate::Vfs`].

use std::time::UNIX_EPOCH;

use x86_jit::{ExecError, HostRet, Machine};

use crate::vfs::ask::{self, Ask};
use crate::{
    FindEntry, FindObj, Object, Win32Error, encode_cp1252, read_cstr, read_wstr, set_last_error,
    state, state_mut, utf16z,
};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
const INVALID: u32 = 0xFFFF_FFFF;
const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_FIXED: u32 = 3;

/// A path argument, ANSI or UTF-16.
fn path_arg(m: &Machine, n: u32, wide: bool) -> Result<String, ExecError> {
    let p = m.arg(n)?;
    if wide {
        read_wstr(m, p)
    } else {
        read_cstr(m, p)
    }
}

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// TRUE, or FALSE with the last error set.
fn bool_ret(m: &mut Machine, r: Result<(), Win32Error>, args: u32) -> Result<HostRet, ExecError> {
    match r {
        Ok(()) => ret(m, 1, args),
        Err(e) => {
            set_last_error(m, e.0)?;
            ret(m, 0, args)
        }
    }
}

/// A host file's modification time as a FILETIME.
pub(crate) fn file_time(meta: &std::fs::Metadata) -> u64 {
    let d = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    116_444_736_000_000_000 + d.as_secs() * 10_000_000 + u64::from(d.subsec_nanos()) / 100
}

/// Copies a string result to a caller buffer of `cap` characters: the length without the
/// terminator when it fits, else the size needed including it. Returns that count and the
/// byte offset of each character boundary (for `GetFullPathName`'s file part).
fn put_string(m: &mut Machine, s: &str, buf: u32, cap: u32, wide: bool) -> Result<u32, ExecError> {
    let bytes = if wide {
        utf16z(s)
    } else {
        let mut b = encode_cp1252(s).0;
        b.push(0);
        b
    };
    let unit = if wide { 2 } else { 1 };
    let n = (bytes.len() / unit) as u32; // including the terminator
    if cap >= n {
        m.mem_mut().write_bytes(buf, &bytes)?;
        Ok(n - 1)
    } else {
        Ok(n)
    }
}

fn get_current_directory(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (cap, buf) = (m.arg(0)?, m.arg(1)?);
    let cwd = state(m).vfs.cwd();
    let n = put_string(m, &cwd, buf, cap, wide)?;
    ret(m, n, 2)
}

/// `DWORD GetCurrentDirectoryA(DWORD, LPSTR)`
pub(crate) fn get_current_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_current_directory(m, false)
}

pub(crate) fn get_current_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_current_directory(m, true)
}

fn set_current_directory(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, wide)?;
    let r = state_mut(m).vfs.set_cwd(&p);
    bool_ret(m, r, 1)
}

/// `BOOL SetCurrentDirectoryA(LPCSTR)`
pub(crate) fn set_current_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_current_directory(m, false)
}

pub(crate) fn set_current_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_current_directory(m, true)
}

fn get_full_path_name(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, wide)?;
    let (cap, buf, file_part) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let full = state(m).vfs.absolute(&p);
    let n = put_string(m, &full, buf, cap, wide)?;
    if file_part != 0 && cap > n {
        let at = match full.rfind('\\') {
            Some(i) if i + 1 < full.len() => {
                let chars = full[..=i].encode_utf16().count() as u32;
                buf + chars * if wide { 2 } else { 1 }
            }
            _ => 0,
        };
        m.mem_mut().write_u32(file_part, at)?;
    }
    ret(m, n, 4)
}

/// `DWORD GetFullPathNameA(LPCSTR, DWORD, LPSTR, LPSTR* file_part)`
pub(crate) fn get_full_path_name_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_full_path_name(m, false)
}

pub(crate) fn get_full_path_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_full_path_name(m, true)
}

fn get_file_attributes(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, wide)?;
    let vfs = &state(m).vfs;
    let r = ask::timed(Ask::Attributes, || match vfs.find(&p) {
        Some(h) if h.is_dir() => Ok(FILE_ATTRIBUTE_DIRECTORY),
        Some(_) => Ok(FILE_ATTRIBUTE_ARCHIVE),
        None => Err(vfs.missing_error(&p)),
    });
    match r {
        Ok(a) => ret(m, a, 1),
        Err(e) => {
            set_last_error(m, e.0)?;
            ret(m, INVALID, 1)
        }
    }
}

/// `DWORD GetFileAttributesA(LPCSTR)`
pub(crate) fn get_file_attributes_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_file_attributes(m, false)
}

pub(crate) fn get_file_attributes_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_file_attributes(m, true)
}

/// `BOOL GetFileAttributesExW(LPCWSTR, GET_FILEEX_INFO_LEVELS, WIN32_FILE_ATTRIBUTE_DATA*)`: the
/// modification time stands for all three times.
pub(crate) fn get_file_attributes_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    const GET_FILE_EX_INFO_STANDARD: u32 = 0;
    let p = path_arg(m, 0, true)?;
    let (level, out) = (m.arg(1)?, m.arg(2)?);
    let vfs = &state(m).vfs;
    let r = if level != GET_FILE_EX_INFO_STANDARD {
        Err(Win32Error::INVALID_PARAMETER)
    } else {
        ask::timed(Ask::Attributes, || {
            vfs.resolve_read(&p)
                .and_then(|h| std::fs::metadata(h).ok())
                .ok_or_else(|| vfs.missing_error(&p))
        })
    };
    let r = match r {
        Ok(meta) => {
            let (kind, size) = if meta.is_dir() {
                (FILE_ATTRIBUTE_DIRECTORY, 0)
            } else {
                (FILE_ATTRIBUTE_ARCHIVE, meta.len())
            };
            let time = file_time(&meta);
            let mem = m.mem_mut();
            mem.write_u32(out, kind)?;
            for i in 0..3 {
                mem.write_u64(out + 4 + 8 * i, time)?;
            }
            mem.write_u32(out + 28, (size >> 32) as u32)?;
            mem.write_u32(out + 32, size as u32)?;
            Ok(())
        }
        Err(e) => Err(e),
    };
    bool_ret(m, r, 3)
}

fn set_file_attributes(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, wide)?;
    let vfs = &state(m).vfs;
    let r = match vfs.resolve_read(&p) {
        Some(_) => Ok(()),
        None => Err(vfs.missing_error(&p)),
    };
    bool_ret(m, r, 2)
}

/// `BOOL SetFileAttributesA(LPCSTR, DWORD)`: attributes are not stored.
pub(crate) fn set_file_attributes_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_file_attributes(m, false)
}

pub(crate) fn set_file_attributes_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_file_attributes(m, true)
}

/// `BOOL CreateDirectoryA(LPCSTR, LPSECURITY_ATTRIBUTES)`
pub(crate) fn create_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, false)?;
    let r = state(m).vfs.create_dir(&p);
    bool_ret(m, r, 2)
}

pub(crate) fn create_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, true)?;
    let r = state(m).vfs.create_dir(&p);
    bool_ret(m, r, 2)
}

/// `BOOL RemoveDirectoryA(LPCSTR)`
pub(crate) fn remove_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, false)?;
    let r = state(m).vfs.remove_dir(&p);
    bool_ret(m, r, 1)
}

pub(crate) fn remove_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, true)?;
    let r = state(m).vfs.remove_dir(&p);
    bool_ret(m, r, 1)
}

/// `BOOL DeleteFileA(LPCSTR)`
pub(crate) fn delete_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, false)?;
    let r = state(m).vfs.delete_file(&p);
    bool_ret(m, r, 1)
}

pub(crate) fn delete_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = path_arg(m, 0, true)?;
    let r = state(m).vfs.delete_file(&p);
    bool_ret(m, r, 1)
}

/// `BOOL MoveFileA(LPCSTR, LPCSTR)`
pub(crate) fn move_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (path_arg(m, 0, false)?, path_arg(m, 1, false)?);
    let r = state(m).vfs.rename(&a, &b);
    bool_ret(m, r, 2)
}

pub(crate) fn move_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (path_arg(m, 0, true)?, path_arg(m, 1, true)?);
    let r = state(m).vfs.rename(&a, &b);
    bool_ret(m, r, 2)
}

fn copy_file(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (src, dst) = (path_arg(m, 0, wide)?, path_arg(m, 1, wide)?);
    let fail_if_exists = m.arg(2)? != 0;
    let vfs = &state(m).vfs;
    let r = (|| {
        let from = vfs
            .resolve_read(&src)
            .ok_or_else(|| vfs.missing_error(&src))?;
        if fail_if_exists && vfs.resolve_read(&dst).is_some() {
            return Err(Win32Error::FILE_EXISTS);
        }
        let to = vfs.resolve_write(&dst)?;
        std::fs::copy(&from, &to).map_err(|_| Win32Error::ACCESS_DENIED)?;
        Ok(())
    })();
    bool_ret(m, r, 3)
}

/// `BOOL CopyFileA(LPCSTR, LPCSTR, BOOL fail_if_exists)`
pub(crate) fn copy_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    copy_file(m, false)
}

pub(crate) fn copy_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    copy_file(m, true)
}

/// Case-insensitive `*`/`?` match. A trailing `.*` also matches names without an extension,
/// and `*.*` matches everything, as on Windows.
fn wildcard(pattern: &str, name: &str) -> bool {
    if pattern == "*" || pattern == "*.*" {
        return true;
    }
    // The game asks for one name after another in folders of hundreds.
    if !pattern.contains(['*', '?']) && pattern.is_ascii() && name.is_ascii() {
        return pattern.eq_ignore_ascii_case(name);
    }
    // `*.ext`, the usual search.
    if let Some(end) = pattern.strip_prefix('*')
        && !end.contains(['*', '?'])
        && pattern.is_ascii()
        && name.is_ascii()
    {
        return name.len() >= end.len() && name[name.len() - end.len()..].eq_ignore_ascii_case(end);
    }
    fn rec(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => rec(&p[1..], n) || (!n.is_empty() && rec(p, &n[1..])),
            (Some('?'), Some(_)) => rec(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a == b && rec(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.to_uppercase().chars().collect();
    let n: Vec<char> = name.to_uppercase().chars().collect();
    if rec(&p, &n) {
        return true;
    }
    pattern.ends_with(".*") && !name.contains('.') && rec(&p[..p.len() - 2], &n)
}

fn find_first(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    ask::timed(Ask::Search, || search(m, wide))
}

fn search(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let spec = path_arg(m, 0, wide)?.replace('/', "\\");
    let data = m.arg(1)?;
    let (dir, pattern) = match spec.rfind('\\') {
        Some(i) => (spec[..=i].to_owned(), spec[i + 1..].to_owned()),
        None => (".".to_owned(), spec.clone()),
    };
    let r = (|| {
        let vfs = &state(m).vfs;
        let many = pattern.contains(['*', '?']);
        let list = if many { vfs.read_dir_sizes(&dir) } else { vfs.read_dir(&dir) };
        let list = list.ok_or(Win32Error::PATH_NOT_FOUND)?;
        let dots = [".", ".."].into_iter().filter(|n| wildcard(&pattern, n)).map(|n| FindEntry {
            name: n.to_owned(),
            is_dir: true,
            size: 0,
            mtime: 0,
        });
        let entries: Vec<FindEntry> = dots
            .chain(list.iter().filter(|e| wildcard(&pattern, &e.name)).map(|e| {
                // Only for what is asked for: the game looks for one name after another in folders of
                // hundreds.
                let meta = e.metadata();
                FindEntry {
                    size: meta.as_ref().filter(|m| m.is_file()).map_or(0, |m| m.len()),
                    mtime: meta.as_ref().map_or(0, file_time),
                    name: e.name.clone(),
                    is_dir: e.is_dir,
                }
            }))
            .collect();
        if entries.is_empty() {
            return Err(Win32Error::FILE_NOT_FOUND);
        }
        Ok(entries)
    })();
    match r {
        Ok(entries) => {
            write_find_data(m, data, &entries[0], wide)?;
            let h = state_mut(m)
                .handles
                .insert(Object::Find(FindObj { entries, next: 1 }));
            ret(m, h, 2)
        }
        Err(e) => {
            set_last_error(m, e.0)?;
            ret(m, INVALID, 2)
        }
    }
}

fn write_find_data(m: &mut Machine, at: u32, e: &FindEntry, wide: bool) -> Result<(), ExecError> {
    let size = if wide { 592 } else { 320 };
    let mem = m.mem_mut();
    mem.write_bytes(at, &vec![0u8; size])?;
    let attrs = if e.is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_ARCHIVE
    };
    mem.write_u32(at, attrs)?;
    for off in [4, 12, 20] {
        mem.write_u64(at + off, e.mtime)?;
    }
    mem.write_u32(at + 28, (e.size >> 32) as u32)?;
    mem.write_u32(at + 32, e.size as u32)?;
    if wide {
        let mut b = utf16z(&e.name);
        b.truncate(520);
        mem.write_bytes(at + 44, &b)?;
    } else {
        let mut b = encode_cp1252(&e.name).0;
        b.truncate(259);
        mem.write_bytes(at + 44, &b)?;
    }
    Ok(())
}

/// `HANDLE FindFirstFileA(LPCSTR, LPWIN32_FIND_DATAA)`
pub(crate) fn find_first_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_first(m, false)
}

pub(crate) fn find_first_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_first(m, true)
}

fn find_next(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, data) = (m.arg(0)?, m.arg(1)?);
    let next = match state_mut(m).handles.get_mut(h) {
        Some(Object::Find(f)) => {
            let e = f.entries.get(f.next).cloned();
            f.next += 1;
            Ok(e)
        }
        _ => Err(Win32Error::INVALID_HANDLE),
    };
    match next {
        Ok(Some(e)) => {
            write_find_data(m, data, &e, wide)?;
            ret(m, 1, 2)
        }
        Ok(None) => {
            set_last_error(m, Win32Error::NO_MORE_FILES.0)?;
            ret(m, 0, 2)
        }
        Err(e) => {
            set_last_error(m, e.0)?;
            ret(m, 0, 2)
        }
    }
}

/// `BOOL FindNextFileA(HANDLE, LPWIN32_FIND_DATAA)`
pub(crate) fn find_next_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_next(m, false)
}

pub(crate) fn find_next_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    find_next(m, true)
}

/// `BOOL FindClose(HANDLE)`
pub(crate) fn find_close(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = match state_mut(m).handles.close(h) {
        Some(_) => Ok(()),
        None => Err(Win32Error::INVALID_HANDLE),
    };
    bool_ret(m, r, 1)
}

fn drive_type(root: Option<String>) -> u32 {
    match root {
        None => DRIVE_FIXED,
        Some(r) if r.to_ascii_uppercase().starts_with('C') => DRIVE_FIXED,
        Some(_) => DRIVE_NO_ROOT_DIR,
    }
}

/// `UINT GetDriveTypeA(LPCSTR)`: `C:` is the only (fixed) drive.
pub(crate) fn get_drive_type_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let root = if m.arg(0)? == 0 {
        None
    } else {
        Some(path_arg(m, 0, false)?)
    };
    ret(m, drive_type(root), 1)
}

pub(crate) fn get_drive_type_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let root = if m.arg(0)? == 0 {
        None
    } else {
        Some(path_arg(m, 0, true)?)
    };
    ret(m, drive_type(root), 1)
}

/// `DWORD GetLogicalDrives(void)`: drive C only.
pub(crate) fn get_logical_drives(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1 << 2, 0)
}

/// `BOOL GetDiskFreeSpaceA(LPCSTR, LPDWORD spc, LPDWORD bps, LPDWORD free, LPDWORD total)`:
/// 4 KiB clusters, 4 GiB free of 8.
pub(crate) fn get_disk_free_space_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    for (i, v) in [8u32, 512, 0x10_0000, 0x20_0000].into_iter().enumerate() {
        let p = m.arg(1 + i as u32)?;
        if p != 0 {
            m.mem_mut().write_u32(p, v)?;
        }
    }
    ret(m, 1, 5)
}

/// `BOOL GetVolumeInformationA(LPCSTR root, LPSTR name, DWORD, LPDWORD serial,
/// LPDWORD max_component, LPDWORD flags, LPSTR fs_name, DWORD)`: an NTFS volume "RS3".
pub(crate) fn get_volume_information_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (name, name_len, serial, max_comp, flags, fs, fs_len) = (
        m.arg(1)?,
        m.arg(2)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
        m.arg(6)?,
        m.arg(7)?,
    );
    if name != 0 && name_len >= 4 {
        m.mem_mut().write_bytes(name, b"RS3\0")?;
    }
    for (p, v) in [
        (serial, 0x5253_3330u32),
        (max_comp, 255),
        (flags, 0x0000_00FF),
    ] {
        if p != 0 {
            m.mem_mut().write_u32(p, v)?;
        }
    }
    if fs != 0 && fs_len >= 5 {
        m.mem_mut().write_bytes(fs, b"NTFS\0")?;
    }
    ret(m, 1, 8)
}

fn fixed_dir(m: &mut Machine, s: &str, wide: bool) -> Result<HostRet, ExecError> {
    let (buf, cap) = (m.arg(0)?, m.arg(1)?);
    let n = put_string(m, s, buf, cap, wide)?;
    ret(m, n, 2)
}

/// `UINT GetWindowsDirectoryA(LPSTR, UINT)`: `C:\WINDOWS` (outside the install, so nothing
/// there resolves).
pub(crate) fn get_windows_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    fixed_dir(m, r"C:\WINDOWS", false)
}

pub(crate) fn get_windows_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    fixed_dir(m, r"C:\WINDOWS", true)
}

/// `UINT GetSystemDirectoryA(LPSTR, UINT)`: `C:\WINDOWS\system32`.
pub(crate) fn get_system_directory_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    fixed_dir(m, r"C:\WINDOWS\system32", false)
}

pub(crate) fn get_system_directory_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    fixed_dir(m, r"C:\WINDOWS\system32", true)
}
