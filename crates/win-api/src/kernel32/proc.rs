//! Process and system information: version, command line, environment, ids, exit.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{
    Win32Error, alloc_guest, encode_cp1252, read_cstr, read_wstr, set_last_error, state, state_mut,
    utf16z,
};

const ERROR_ENVVAR_NOT_FOUND: u32 = 203;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub(crate) const PROCESS_ID: u32 = 0x0000_0D10;
pub(crate) const THREAD_ID: u32 = 0x0000_0D14;

/// `DWORD GetVersion(void)`: Windows XP (5.1), build 2600.
pub(crate) fn get_version(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(0x0A28_0105);
    Ok(HostRet::RetN(0))
}

fn get_version_ex(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let size = m.mem().read_u32(p)?;
    let (base, ex) = if wide { (276, 284) } else { (148, 156) };
    if size != base && size != ex {
        set_last_error(m, ERROR_INSUFFICIENT_BUFFER)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(4));
    }
    let mem = m.mem_mut();
    for (i, v) in [5u32, 1, 2600, 2].into_iter().enumerate() {
        mem.write_u32(p + 4 + 4 * i as u32, v)?;
    }
    let csd = "Service Pack 2";
    if wide {
        mem.write_bytes(p + 20, &[0u8; 256])?;
        mem.write_bytes(p + 20, &utf16z(csd))?;
    } else {
        mem.write_bytes(p + 20, &[0u8; 128])?;
        mem.write_bytes(p + 20, csd.as_bytes())?;
    }
    if size == ex {
        mem.write_u16(p + base, 2)?; // wServicePackMajor
        mem.write_u16(p + base + 2, 0)?;
        mem.write_u16(p + base + 4, 0x100)?; // VER_SUITE_SINGLEUSERTS
        mem.write_u8(p + base + 6, 1)?; // VER_NT_WORKSTATION
        mem.write_u8(p + base + 7, 0)?;
    }
    m.set_eax(1);
    Ok(HostRet::RetN(4))
}

/// `BOOL GetVersionExA(LPOSVERSIONINFOA)`
pub(crate) fn get_version_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_version_ex(m, false)
}

pub(crate) fn get_version_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_version_ex(m, true)
}

/// `void GetStartupInfoA(LPSTARTUPINFOA)`: an all-defaults startup.
pub(crate) fn get_startup_info(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    m.mem_mut().write_bytes(p, &[0u8; 68])?;
    m.mem_mut().write_u32(p, 68)?;
    Ok(HostRet::RetN(4))
}

/// The command line: the exe path, then the arguments (quoted when they contain spaces).
fn command_line(m: &Machine) -> String {
    let cfg = &state(m).cfg;
    let mut s = cfg.exe_path.clone();
    for a in &cfg.args {
        s.push(' ');
        if a.contains(' ') || a.is_empty() {
            s.push('"');
            s.push_str(a);
            s.push('"');
        } else {
            s.push_str(a);
        }
    }
    s
}

fn cmdline_buffers(m: &mut Machine) -> Result<(u32, u32), ExecError> {
    if let Some(c) = state(m).cmdline {
        return Ok(c);
    }
    let s = command_line(m);
    let mut a = encode_cp1252(&s).0;
    a.push(0);
    let pa = alloc_guest(m, &a)?;
    let pw = alloc_guest(m, &utf16z(&s))?;
    state_mut(m).cmdline = Some((pa, pw));
    Ok((pa, pw))
}

/// `LPSTR GetCommandLineA(void)`
pub(crate) fn get_command_line_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, _) = cmdline_buffers(m)?;
    m.set_eax(a);
    Ok(HostRet::RetN(0))
}

pub(crate) fn get_command_line_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (_, w) = cmdline_buffers(m)?;
    m.set_eax(w);
    Ok(HostRet::RetN(0))
}

fn env_block(m: &Machine) -> String {
    let mut s = String::new();
    for (k, v) in &state(m).env {
        s.push_str(k);
        s.push('=');
        s.push_str(v);
        s.push('\0');
    }
    if s.is_empty() {
        s.push('\0');
    }
    s
}

/// `LPCH GetEnvironmentStrings(void)`: a new block, `K=V\0…\0\0`.
pub(crate) fn get_environment_strings_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let mut b = encode_cp1252(&env_block(m)).0;
    b.push(0);
    let p = alloc_guest(m, &b)?;
    m.set_eax(p);
    Ok(HostRet::RetN(0))
}

pub(crate) fn get_environment_strings_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let b = utf16z(&env_block(m));
    let p = alloc_guest(m, &b)?;
    m.set_eax(p);
    Ok(HostRet::RetN(0))
}

/// `BOOL FreeEnvironmentStrings{A,W}(LPCH)`
pub(crate) fn free_environment_strings(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let h = state(m).heaps.process;
    let _ = crate::heap::free(m, h, p);
    m.set_eax(1);
    Ok(HostRet::RetN(4))
}

/// `DWORD GetEnvironmentVariableA(LPCSTR name, LPSTR buf, DWORD size)`
pub(crate) fn get_environment_variable_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (name, buf, size) = (read_cstr(m, m.arg(0)?)?, m.arg(1)?, m.arg(2)?);
    let value = state(m)
        .env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&name))
        .map(|(_, v)| v.clone());
    let Some(v) = value else {
        set_last_error(m, ERROR_ENVVAR_NOT_FOUND)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(12));
    };
    let mut b = encode_cp1252(&v).0;
    let len = b.len() as u32;
    if len < size {
        b.push(0);
        m.mem_mut().write_bytes(buf, &b)?;
        m.set_eax(len);
    } else {
        m.set_eax(len + 1);
    }
    Ok(HostRet::RetN(12))
}

fn set_env(m: &mut Machine, name: String, value: Option<String>) {
    let env = &mut state_mut(m).env;
    env.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
    if let Some(v) = value {
        env.push((name, v));
    }
}

/// `BOOL SetEnvironmentVariableA(LPCSTR name, LPCSTR value)`; NULL value deletes.
pub(crate) fn set_environment_variable_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?;
    let v = m.arg(1)?;
    let value = if v == 0 { None } else { Some(read_cstr(m, v)?) };
    set_env(m, name, value);
    m.set_eax(1);
    Ok(HostRet::RetN(8))
}

pub(crate) fn set_environment_variable_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_wstr(m, m.arg(0)?)?;
    let v = m.arg(1)?;
    let value = if v == 0 { None } else { Some(read_wstr(m, v)?) };
    set_env(m, name, value);
    m.set_eax(1);
    Ok(HostRet::RetN(8))
}

fn ret_const(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// `HANDLE GetCurrentProcess(void)`: the pseudo-handle -1.
pub(crate) fn get_current_process(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, 0xFFFF_FFFF, 0)
}

/// `HANDLE GetCurrentThread(void)`: the pseudo-handle -2.
pub(crate) fn get_current_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, 0xFFFF_FFFE, 0)
}

pub(crate) fn get_current_process_id(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, PROCESS_ID, 0)
}

pub(crate) fn get_current_thread_id(m: &mut Machine) -> Result<HostRet, ExecError> {
    let tid = state(m).threads.current_tid();
    ret_const(m, tid, 0)
}

/// `LPTOP_LEVEL_EXCEPTION_FILTER SetUnhandledExceptionFilter(LPTOP_LEVEL_EXCEPTION_FILTER)`
pub(crate) fn set_unhandled_exception_filter(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = m.arg(0)?;
    let old = std::mem::replace(&mut state_mut(m).unhandled_filter, f);
    ret_const(m, old, 1)
}

/// `LONG UnhandledExceptionFilter(EXCEPTION_POINTERS*)`: no debugger, so
/// `EXCEPTION_EXECUTE_HANDLER`.
pub(crate) fn unhandled_exception_filter(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ptrs = m.arg(0)?;
    let rec = m.mem().read_u32(ptrs).unwrap_or(0);
    let code = m.mem().read_u32(rec).unwrap_or(0);
    let addr = m.mem().read_u32(rec + 0xC).unwrap_or(0);
    eprintln!("[win-api] UnhandledExceptionFilter: exception 0x{code:08x} at 0x{addr:08x}");
    ret_const(m, 1, 1)
}

/// `UINT SetErrorMode(UINT)`: returns the previous mode.
pub(crate) fn set_error_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let mode = m.arg(0)?;
    let old = std::mem::replace(&mut state_mut(m).error_mode, mode);
    ret_const(m, old, 1)
}

/// `BOOL SetConsoleCtrlHandler(PHANDLER_ROUTINE, BOOL)`
pub(crate) fn set_console_ctrl_handler(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, 1, 2)
}

/// `void ExitProcess(UINT)`
pub(crate) fn exit_process(m: &mut Machine) -> Result<HostRet, ExecError> {
    Err(ExecError::Exit(m.arg(0)?))
}

/// `BOOL TerminateProcess(HANDLE, UINT)`: only the current process.
pub(crate) fn terminate_process(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, code) = (m.arg(0)?, m.arg(1)?);
    if h == 0xFFFF_FFFF {
        return Err(ExecError::Exit(code));
    }
    set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
    ret_const(m, 0, 2)
}

/// `BOOL CreateProcessA(LPCSTR program, LPSTR command_line, ...)`: no other program is started for the
/// game. The call is logged and fails as for a program that is not there, which the game handles
/// (its "look for update" button and `AutoPatchDownload` start Ubisoft's old `UpgradeLauncher.exe`).
pub(crate) fn create_process_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_process(m, false)
}

pub(crate) fn create_process_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_process(m, true)
}

fn create_process(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let text = |p: u32| match p {
        0 => Ok(String::new()),
        p if wide => read_wstr(m, p),
        p => read_cstr(m, p),
    };
    let (program, command_line) = (text(m.arg(0)?)?, text(m.arg(1)?)?);
    eprintln!("[win-api] CreateProcess({program}, {command_line}) not performed");
    set_last_error(m, Win32Error::FILE_NOT_FOUND.0)?;
    ret_const(m, 0, 10)
}

/// `void GetSystemInfo(LPSYSTEM_INFO)`: one Pentium III-class processor.
pub(crate) fn get_system_info(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let mem = m.mem_mut();
    mem.write_bytes(p, &[0u8; 36])?;
    mem.write_u32(p + 4, 4096)?;
    mem.write_u32(p + 8, 0x0001_0000)?;
    mem.write_u32(p + 12, 0x7FFE_FFFF)?;
    mem.write_u32(p + 16, 1)?;
    mem.write_u32(p + 20, 1)?;
    mem.write_u32(p + 24, 586)?;
    mem.write_u32(p + 28, 0x1_0000)?;
    mem.write_u16(p + 32, 6)?;
    mem.write_u16(p + 34, 0x0801)?;
    Ok(HostRet::RetN(4))
}

/// `BOOL IsProcessorFeaturePresent(DWORD)`: MMX, SSE, RDTSC, CMPXCHG8B; no SSE2 or 3DNow!.
pub(crate) fn is_processor_feature_present(m: &mut Machine) -> Result<HostRet, ExecError> {
    let present = matches!(m.arg(0)?, 1 | 3 | 6 | 8);
    ret_const(m, u32::from(present), 1)
}

/// `BOOL DisableThreadLibraryCalls(HMODULE)`
pub(crate) fn disable_thread_library_calls(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, 1, 1)
}

/// `HANDLE CreateThread(LPSECURITY_ATTRIBUTES, SIZE_T, LPTHREAD_START_ROUTINE, LPVOID,
/// DWORD flags, LPDWORD tid)`: a cooperative guest thread (see `thread.rs`). It first runs
/// when another thread blocks.
pub(crate) fn create_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (start, param, flags, tid_p) = (m.arg(2)?, m.arg(3)?, m.arg(4)?, m.arg(5)?);
    let h = start_thread(m, start, param, flags, tid_p)?;
    ret_const(m, h, 6)
}

/// Makes the thread and its handle; stores the id at `tid_p` unless that is null.
pub(crate) fn start_thread(
    m: &mut Machine,
    start: u32,
    param: u32,
    flags: u32,
    tid_p: u32,
) -> Result<u32, ExecError> {
    let tid = crate::thread::spawn(m, start, param, flags)?;
    let st = state_mut(m);
    st.threads_created += 1;
    let h = st
        .handles
        .insert(crate::Object::Thread { start, param, tid });
    if tid_p != 0 {
        m.mem_mut().write_u32(tid_p, tid)?;
    }
    Ok(h)
}

/// The thread id behind a thread handle.
pub(crate) fn thread_tid(m: &Machine, h: u32) -> Option<u32> {
    match state(m).handles.get(h) {
        Some(crate::Object::Thread { tid, .. }) => Some(*tid),
        _ => None,
    }
}

/// `DWORD GetThreadId(HANDLE)`: 0 for anything that is not a thread.
pub(crate) fn get_thread_id(m: &mut Machine) -> Result<HostRet, ExecError> {
    const CURRENT_THREAD: u32 = 0xFFFF_FFFE;
    let h = m.arg(0)?;
    let tid = if h == CURRENT_THREAD {
        Some(state(m).threads.current_tid())
    } else {
        thread_tid(m, h)
    };
    if tid.is_none() {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
    }
    ret_const(m, tid.unwrap_or(0), 1)
}

/// `DWORD GetActiveProcessorCount(WORD group)`: the one processor of `GetSystemInfo`, in group 0.
pub(crate) fn get_active_processor_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    const ALL_PROCESSOR_GROUPS: u32 = 0xFFFF;
    let known = matches!(m.arg(0)? & 0xFFFF, 0 | ALL_PROCESSOR_GROUPS);
    if !known {
        set_last_error(m, Win32Error::INVALID_PARAMETER.0)?;
    }
    ret_const(m, u32::from(known), 1)
}

const FORMAT_MESSAGE_ALLOCATE_BUFFER: u32 = 0x100;
const FORMAT_MESSAGE_FROM_SYSTEM: u32 = 0x1000;
const ERROR_MR_MID_NOT_FOUND: u32 = 317;

/// The system's text for the errors this layer sets most.
fn system_message(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "The operation completed successfully.",
        2 => "The system cannot find the file specified.",
        3 => "The system cannot find the path specified.",
        5 => "Access is denied.",
        6 => "The handle is invalid.",
        8 => "Not enough memory resources are available to process this command.",
        87 => "The parameter is incorrect.",
        122 => "The data area passed to a system call is too small.",
        126 => "The specified module could not be found.",
        127 => "The specified procedure could not be found.",
        1460 => "This operation returned because the timeout period expired.",
        10038 => "An operation was attempted on something that is not a socket.",
        10050 => "A socket operation encountered a dead network.",
        11001 => "No such host is known.",
        _ => return None,
    })
}

/// `DWORD FormatMessageA(DWORD flags, LPCVOID source, DWORD id, DWORD language, LPSTR buffer,
/// DWORD size, va_list*)`: system messages without inserts. Anything else has no message here:
/// 0 with `ERROR_MR_MID_NOT_FOUND`, as for an unknown id.
pub(crate) fn format_message_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (flags, id, buf, size) = (m.arg(0)?, m.arg(2)?, m.arg(4)?, m.arg(5)?);
    let Some(text) = system_message(id).filter(|_| flags & FORMAT_MESSAGE_FROM_SYSTEM != 0) else {
        set_last_error(m, ERROR_MR_MID_NOT_FOUND)?;
        return ret_const(m, 0, 7);
    };
    let bytes = format!("{text}\r\n\0").into_bytes();
    if flags & FORMAT_MESSAGE_ALLOCATE_BUFFER != 0 {
        // The buffer argument is where the pointer goes; the caller frees it with `LocalFree`.
        let p = crate::alloc_guest(m, &bytes)?;
        m.mem_mut().write_u32(buf, p)?;
    } else if bytes.len() > size as usize {
        set_last_error(m, ERROR_INSUFFICIENT_BUFFER)?;
        return ret_const(m, 0, 7);
    } else {
        m.mem_mut().write_bytes(buf, &bytes)?;
    }
    ret_const(m, bytes.len() as u32 - 1, 7)
}

/// `DWORD ResumeThread(HANDLE)`: the previous suspend count.
pub(crate) fn resume_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let prev = match thread_tid(m, m.arg(0)?) {
        Some(tid) => crate::thread::resume(m, tid),
        None => {
            set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
            u32::MAX
        }
    };
    ret_const(m, prev, 1)
}

/// `BOOL GetExitCodeThread(HANDLE, LPDWORD)`: `STILL_ACTIVE` (259) while running.
pub(crate) fn get_exit_code_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, out) = (m.arg(0)?, m.arg(1)?);
    let Some(tid) = thread_tid(m, h) else {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
        return ret_const(m, 0, 2);
    };
    let code = state(m).threads.finished(tid).unwrap_or(259);
    m.mem_mut().write_u32(out, code)?;
    ret_const(m, 1, 2)
}

/// `BOOL SetThreadPriority(HANDLE, int)`
pub(crate) fn set_thread_priority(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret_const(m, 1, 2)
}

const COMPUTER_NAME: &str = "RS3";
const ERROR_BUFFER_OVERFLOW: u32 = 111;

fn get_computer_name(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (buf, size_p) = (m.arg(0)?, m.arg(1)?);
    let cap = m.mem().read_u32(size_p)?;
    let len = COMPUTER_NAME.len() as u32;
    if cap <= len {
        m.mem_mut().write_u32(size_p, len + 1)?;
        set_last_error(m, ERROR_BUFFER_OVERFLOW)?;
        return ret_const(m, 0, 2);
    }
    let bytes = if wide {
        utf16z(COMPUTER_NAME)
    } else {
        let mut b = COMPUTER_NAME.as_bytes().to_vec();
        b.push(0);
        b
    };
    m.mem_mut().write_bytes(buf, &bytes)?;
    m.mem_mut().write_u32(size_p, len)?;
    ret_const(m, 1, 2)
}

/// `BOOL GetComputerNameA(LPSTR, LPDWORD size)`: "RS3"; the size excludes the terminator.
pub(crate) fn get_computer_name_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_computer_name(m, false)
}

pub(crate) fn get_computer_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_computer_name(m, true)
}

/// `BOOL GetProcessWorkingSetSize(HANDLE, PSIZE_T min, PSIZE_T max)`: XP's defaults.
pub(crate) fn get_process_working_set_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (min, max) = (m.arg(1)?, m.arg(2)?);
    m.mem_mut().write_u32(min, 204_800)?;
    m.mem_mut().write_u32(max, 1_413_120)?;
    ret_const(m, 1, 3)
}

fn find_atom(m: &Machine, name: &str) -> Option<u32> {
    state(m)
        .atoms
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(name))
        .map(|(&a, _)| a)
}

fn add_atom(m: &mut Machine, name: String) -> u32 {
    if let Some(a) = find_atom(m, &name) {
        return a;
    }
    let atoms = &mut state_mut(m).atoms;
    let a = 0xC000 + atoms.len() as u32;
    atoms.insert(a, name);
    a
}

/// `ATOM GlobalAddAtomW(LPCWSTR)` (also `AddAtomW`): one atom per case-insensitive name.
pub(crate) fn global_add_atom_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_wstr(m, m.arg(0)?)?;
    let a = add_atom(m, name);
    ret_const(m, a, 1)
}

pub(crate) fn global_add_atom_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?;
    let a = add_atom(m, name);
    ret_const(m, a, 1)
}

/// `ATOM GlobalFindAtomW(LPCWSTR)`
pub(crate) fn global_find_atom_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_wstr(m, m.arg(0)?)?;
    let a = find_atom(m, &name).unwrap_or(0);
    ret_const(m, a, 1)
}

/// `UINT GlobalGetAtomNameW(ATOM, LPWSTR, int)`
pub(crate) fn global_get_atom_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (atom, buf, cap) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let Some(name) = state(m).atoms.get(&atom).cloned() else {
        return ret_const(m, 0, 3);
    };
    let units: Vec<u16> = name
        .encode_utf16()
        .take(cap.saturating_sub(1) as usize)
        .collect();
    let mut b: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    b.extend([0, 0]);
    m.mem_mut().write_bytes(buf, &b)?;
    ret_const(m, units.len() as u32, 3)
}

/// `ATOM GlobalDeleteAtom(ATOM)`: 0 on success.
pub(crate) fn global_delete_atom(m: &mut Machine) -> Result<HostRet, ExecError> {
    let a = m.arg(0)?;
    state_mut(m).atoms.remove(&a);
    ret_const(m, 0, 1)
}
