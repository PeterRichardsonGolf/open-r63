//! Modules: translated DLLs go through the linker; hosted DLLs are pseudo-modules whose
//! "exports" are the registered host functions.

use x86_jit::{ExecError, HostRet, Machine, module_key};

use crate::{
    GUEST_ROOT, HOSTED_DLLS, encode_cp1252, read_cstr, read_wstr, set_last_error, state, utf16z,
    vfs::{
        Origin,
        ask::{self, Ask},
    },
};

const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const ERROR_DLL_INIT_FAILED: u32 = 1114;
const PSEUDO_BASE: u32 = 0x7C80_0000;
const PSEUDO_STEP: u32 = 0x10_0000;

/// Hosted DLLs answer `GetModuleHandle`/`LoadLibrary`, plus `ntdll.dll`.
fn pseudo_dlls() -> impl Iterator<Item = &'static str> {
    HOSTED_DLLS.iter().copied().chain(["ntdll.dll"])
}

fn pseudo_handle(name: &str) -> Option<u32> {
    let key = module_key(name);
    pseudo_dlls()
        .position(|d| d == key)
        .map(|i| PSEUDO_BASE + PSEUDO_STEP * i as u32)
}

fn pseudo_name(h: u32) -> Option<&'static str> {
    if h < PSEUDO_BASE || !(h - PSEUDO_BASE).is_multiple_of(PSEUDO_STEP) {
        return None;
    }
    pseudo_dlls().nth(((h - PSEUDO_BASE) / PSEUDO_STEP) as usize)
}

fn module_handle(m: &Machine, name: Option<&str>) -> Option<u32> {
    match name {
        Some(n) => pseudo_handle(n).or_else(|| m.module_handle(Some(n))),
        None => m.module_handle(None),
    }
}

fn get_module_handle(m: &mut Machine, name: Option<String>) -> Result<HostRet, ExecError> {
    match module_handle(m, name.as_deref()) {
        Some(h) => m.set_eax(h),
        None => {
            set_last_error(m, ERROR_MOD_NOT_FOUND)?;
            m.set_eax(0);
        }
    }
    Ok(HostRet::RetN(4))
}

/// `HMODULE GetModuleHandleA(LPCSTR)`; NULL is the executable.
pub(crate) fn get_module_handle_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let name = if p == 0 { None } else { Some(read_cstr(m, p)?) };
    get_module_handle(m, name)
}

pub(crate) fn get_module_handle_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let name = if p == 0 { None } else { Some(read_wstr(m, p)?) };
    get_module_handle(m, name)
}

/// `BOOL GetModuleHandleExW(DWORD flags, LPCWSTR name_or_address, HMODULE*)`. Flag 4 treats the
/// second argument as an address inside the module; pin (1) and unchanged-refcount (2) need
/// nothing here, as modules are never unloaded.
pub(crate) fn get_module_handle_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    const FROM_ADDRESS: u32 = 4;
    let (flags, arg, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let found = if flags & FROM_ADDRESS != 0 {
        m.modules()
            .iter()
            .find(|i| arg >= i.base && arg - i.base < i.size)
            .map(|i| i.base)
    } else {
        let name = if arg == 0 {
            None
        } else {
            Some(read_wstr(m, arg)?)
        };
        module_handle(m, name.as_deref())
    };
    if out != 0 {
        m.mem_mut().write_u32(out, found.unwrap_or(0))?;
    }
    if found.is_none() {
        set_last_error(m, ERROR_MOD_NOT_FOUND)?;
    }
    m.set_eax(u32::from(found.is_some()));
    Ok(HostRet::RetN(12))
}

/// The guest path of module `h` (0 = the executable).
fn module_path(m: &Machine, h: u32) -> Option<String> {
    if let Some(n) = pseudo_name(h) {
        return Some(format!(r"C:\WINDOWS\system32\{n}"));
    }
    let exe = m.module_handle(None);
    if h == 0 || Some(h) == exe {
        return Some(state(m).cfg.exe_path.clone());
    }
    let img = m.module(h)?;
    // The on-disk name, as the guest would see it in its System directory.
    let on_disk = std::fs::read_dir(state(m).cfg.game_dir.join("system"))
        .ok()
        .and_then(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .find(|n| n.eq_ignore_ascii_case(&img.name))
        })
        .unwrap_or_else(|| img.name.clone());
    let dir = state(m)
        .vfs
        .canonical_path(r"\RS3\System")
        .unwrap_or_else(|| format!(r"{GUEST_ROOT}\System"));
    Some(format!(r"{dir}\{on_disk}"))
}

fn get_module_file_name(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, buf, size) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let Some(path) = ask::timed(Ask::ModuleName, || module_path(m, h)) else {
        set_last_error(m, ERROR_MOD_NOT_FOUND)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(12));
    };
    // Windows XP: a too-small buffer gets `size` characters and no terminator.
    let units: Vec<u16> = path.encode_utf16().collect();
    let n = units.len().min(size as usize);
    let term = n < size as usize;
    if wide {
        let mut b = utf16z(&path);
        b.truncate(2 * n + if term { 2 } else { 0 });
        m.mem_mut().write_bytes(buf, &b)?;
    } else {
        let mut b = encode_cp1252(&path).0;
        b.truncate(n);
        if term {
            b.push(0);
        }
        m.mem_mut().write_bytes(buf, &b)?;
    }
    m.set_eax(n as u32);
    Ok(HostRet::RetN(12))
}

/// `DWORD GetModuleFileNameA(HMODULE, LPSTR, DWORD)`
pub(crate) fn get_module_file_name_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_module_file_name(m, false)
}

pub(crate) fn get_module_file_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_module_file_name(m, true)
}

/// Loads a translated DLL. The module source serves the game's System dir (and hides some
/// DLLs). A name with a directory is resolved through the VFS (game, layers and overlay), so mod folders
/// work; a bare name resolves in `System\`, where an overlay or layer copy is a fallback. Identity is
/// the base name, so a module already loaded under it is reused whatever the path.
fn load_translated(m: &mut Machine, name: &str) -> Result<u32, ExecError> {
    if let Some(h) = m.module_handle(Some(name)) {
        return Ok(h);
    }
    let system = format!(r"{GUEST_ROOT}\System");
    let guest = if name.contains(['\\', '/']) {
        name.to_owned()
    } else {
        format!(r"{system}\{}", module_key(name))
    };
    let (file, in_system) = {
        let vfs = &state(m).vfs;
        let in_system = vfs
            .full_path(&guest)
            .and_then(|f| {
                f.rsplit_once('\\')
                    .map(|(d, _)| d.eq_ignore_ascii_case(&system))
            })
            .unwrap_or(false);
        (vfs.resolve_read_origin(&guest), in_system)
    };
    let from_file = |m: &mut Machine, path: std::path::PathBuf| {
        let bytes = std::fs::read(&path)
            .map_err(|e| ExecError::Host(format!("{}: {e}", path.display())))?;
        m.load_module(name, &bytes)
    };
    match (file, in_system) {
        (Some((path, _)), false) => from_file(m, path),
        // Only an overlay or layer copy is a fallback: a game DLL the source hides stays hidden.
        (file, true) => match (m.load_library(name), file) {
            (Err(ExecError::Host(_)), Some((path, Origin::Overlay | Origin::Layer(_)))) => {
                from_file(m, path)
            }
            (r, _) => r,
        },
        (None, false) => m.load_library(name),
    }
}

fn load_library(m: &mut Machine, name: &str, args: u32) -> Result<HostRet, ExecError> {
    let key = name.to_ascii_lowercase();
    let generation = state(m).vfs.generation();
    if state(m).failed_loads.get(&key) == Some(&generation) {
        set_last_error(m, ERROR_MOD_NOT_FOUND)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(4 * args));
    }
    let r = match pseudo_handle(name) {
        Some(h) => Ok(h),
        None => load_translated(m, name),
    };
    match r {
        Ok(h) => m.set_eax(h),
        Err(ExecError::Host(msg)) => {
            // Said once per name: the game retries some (PunkBuster's) every frame.
            if crate::state_mut(m).failed_loads.insert(key, generation).is_none() {
                eprintln!("[win-api] LoadLibrary({name}) failed: {msg}");
            }
            set_last_error(m, ERROR_MOD_NOT_FOUND)?;
            m.set_eax(0);
        }
        // An exception escaping DllMain stops at the host call boundary: the load fails.
        Err(ExecError::UnhandledException { code, eip }) => {
            eprintln!(
                "[win-api] LoadLibrary({name}): exception 0x{code:08x} at 0x{eip:08x} in DllMain"
            );
            set_last_error(m, ERROR_DLL_INIT_FAILED)?;
            m.set_eax(0);
        }
        Err(e) => return Err(e),
    }
    Ok(HostRet::RetN(4 * args))
}

/// `HMODULE LoadLibraryA(LPCSTR)`
pub(crate) fn load_library_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?;
    load_library(m, &name, 1)
}

pub(crate) fn load_library_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_wstr(m, m.arg(0)?)?;
    load_library(m, &name, 1)
}

/// `HMODULE LoadLibraryExW(LPCWSTR, HANDLE, DWORD flags)`; flags are ignored.
pub(crate) fn load_library_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_wstr(m, m.arg(0)?)?;
    load_library(m, &name, 3)
}

pub(crate) fn load_library_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?;
    load_library(m, &name, 3)
}

/// `BOOL FreeLibrary(HMODULE)`: modules stay loaded.
pub(crate) fn free_library(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(1);
    Ok(HostRet::RetN(4))
}

/// `BOOL K32EnumProcessModules(HANDLE, HMODULE*, DWORD cb, LPDWORD needed)`: the translated modules,
/// the executable first. Hosted DLLs have no image to look at and are left out.
pub(crate) fn enum_process_modules(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (out, cb, needed) = (m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let mut found: Vec<(bool, u32)> = m.modules().iter().map(|i| (i.is_dll, i.base)).collect();
    found.sort_by_key(|&(is_dll, _)| is_dll);
    for (i, &(_, base)) in found.iter().take(cb as usize / 4).enumerate() {
        m.mem_mut().write_u32(out + 4 * i as u32, base)?;
    }
    m.mem_mut().write_u32(needed, 4 * found.len() as u32)?;
    m.set_eax(1);
    Ok(HostRet::RetN(16))
}

/// kernel32 functions newer than Windows XP, the version the guest is told it runs on. A module that
/// imports one gets it, but `GetProcAddress` does not find it: the C runtimes of older DLLs ask for
/// some of these by name and would leave their XP path.
pub(crate) const NOT_IN_XP: &[&str] = &[
    "AcquireSRWLockExclusive",
    "AcquireSRWLockShared",
    "FlsAlloc",
    "FlsGetValue",
    "FlsSetValue",
    "GetActiveProcessorCount",
    "GetThreadId",
    "InitOnceExecuteOnce",
    "K32EnumProcessModules",
    "ReleaseSRWLockExclusive",
    "ReleaseSRWLockShared",
    "SleepConditionVariableSRW",
    "TryAcquireSRWLockExclusive",
    "WakeAllConditionVariable",
    "WakeConditionVariable",
];

/// `FARPROC GetProcAddress(HMODULE, LPCSTR)`. On a hosted DLL only implemented functions are
/// found, so callers take their fallback path instead of reaching a trap.
pub(crate) fn get_proc_address(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, p) = (m.arg(0)?, m.arg(1)?);
    let name = if p >> 16 == 0 {
        format!("#{p}")
    } else {
        read_cstr(m, p)?
    };
    let addr = match pseudo_name(h) {
        Some("kernel32.dll") if NOT_IN_XP.contains(&name.as_str()) => None,
        Some(dll) => m.guest_stub(dll, &name).or_else(|| m.host_thunk(dll, &name)),
        None => m.get_proc_address(h, &name),
    };
    match addr {
        Some(a) => m.set_eax(a),
        None => {
            if pseudo_name(h).is_some() {
                eprintln!("[win-api] GetProcAddress: {} not implemented", name);
            }
            set_last_error(m, ERROR_PROC_NOT_FOUND)?;
            m.set_eax(0);
        }
    }
    Ok(HostRet::RetN(8))
}
