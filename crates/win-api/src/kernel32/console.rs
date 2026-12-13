//! Standard handles and console output. stdout/stderr are captured in [`crate::WinState`] (and
//! mirrored to the host when `echo_output` is set); stdin reads as empty.

use std::io::Write;

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Win32Error, read_cstr, set_last_error, state, state_mut};

pub(crate) const STD_INPUT: u32 = 3;
pub(crate) const STD_OUTPUT: u32 = 7;
pub(crate) const STD_ERROR: u32 = 11;
pub(crate) const STD_HANDLES: [u32; 3] = [STD_INPUT, STD_OUTPUT, STD_ERROR];
const FILE_TYPE_DISK: u32 = 1;
const FILE_TYPE_CHAR: u32 = 2;

pub(crate) fn is_console(h: u32) -> bool {
    STD_HANDLES.contains(&h)
}

/// Appends guest output for console handle `h`.
pub(crate) fn write_console(m: &mut Machine, h: u32, bytes: &[u8]) {
    let st = state_mut(m);
    let echo = st.cfg.echo_output;
    match h {
        STD_ERROR => {
            st.stderr.extend_from_slice(bytes);
            if echo {
                let _ = std::io::stderr().write_all(bytes);
            }
        }
        STD_OUTPUT => {
            st.stdout.extend_from_slice(bytes);
            if echo {
                let mut out = std::io::stdout();
                let _ = out.write_all(bytes);
                let _ = out.flush();
            }
        }
        _ => {}
    }
}

/// `HANDLE GetStdHandle(DWORD)`: -10 input, -11 output, -12 error.
pub(crate) fn get_std_handle(m: &mut Machine) -> Result<HostRet, ExecError> {
    let which = m.arg(0)? as i32;
    let h = match which {
        -12..=-10 => state(m).std_handles[(-10 - which) as usize],
        _ => {
            set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
            0xFFFF_FFFF
        }
    };
    m.set_eax(h);
    Ok(HostRet::RetN(4))
}

/// `BOOL SetStdHandle(DWORD, HANDLE)`
pub(crate) fn set_std_handle(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (which, h) = (m.arg(0)? as i32, m.arg(1)?);
    let ok = (-12..=-10).contains(&which);
    if ok {
        state_mut(m).std_handles[(-10 - which) as usize] = h;
    }
    m.set_eax(u32::from(ok));
    Ok(HostRet::RetN(8))
}

/// `DWORD GetFileType(HANDLE)`
pub(crate) fn get_file_type(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let t = if is_console(h) {
        FILE_TYPE_CHAR
    } else if state(m).handles.get(h).is_some() {
        FILE_TYPE_DISK
    } else {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
        0
    };
    m.set_eax(t);
    Ok(HostRet::RetN(4))
}

/// `UINT SetHandleCount(UINT)`
pub(crate) fn set_handle_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = m.arg(0)?;
    m.set_eax(n);
    Ok(HostRet::RetN(4))
}

fn console_write(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, buf, n, written) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if !is_console(h) {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
        m.set_eax(0);
        return Ok(HostRet::RetN(20));
    }
    let bytes = if wide {
        let mut units = vec![0u16; n as usize];
        for (i, u) in units.iter_mut().enumerate() {
            *u = m.mem().read_u16(buf + 2 * i as u32)?;
        }
        String::from_utf16_lossy(&units).into_bytes()
    } else {
        let mut b = vec![0u8; n as usize];
        m.mem().read_bytes(buf, &mut b)?;
        b
    };
    write_console(m, h, &bytes);
    if written != 0 {
        m.mem_mut().write_u32(written, n)?;
    }
    m.set_eax(1);
    Ok(HostRet::RetN(20))
}

/// `BOOL WriteConsoleA(HANDLE, const VOID*, DWORD, LPDWORD, LPVOID)`
pub(crate) fn write_console_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    console_write(m, false)
}

/// `BOOL WriteConsoleW(…)`: written to the capture as UTF-8.
pub(crate) fn write_console_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    console_write(m, true)
}

/// `BOOL GetConsoleMode(HANDLE, LPDWORD)`
pub(crate) fn get_console_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, out) = (m.arg(0)?, m.arg(1)?);
    let ok = is_console(h);
    if ok {
        let mode = if h == STD_INPUT { 0x7 } else { 0x3 };
        m.mem_mut().write_u32(out, mode)?;
    } else {
        set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
    }
    m.set_eax(u32::from(ok));
    Ok(HostRet::RetN(8))
}

/// `BOOL SetConsoleMode(HANDLE, DWORD)`
pub(crate) fn set_console_mode(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = is_console(m.arg(0)?);
    m.set_eax(u32::from(ok));
    Ok(HostRet::RetN(8))
}

/// `UINT GetConsoleCP(void)` / `GetConsoleOutputCP`: OEM 437.
pub(crate) fn get_console_cp(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(437);
    Ok(HostRet::RetN(0))
}

/// `BOOL GetNumberOfConsoleInputEvents(HANDLE, LPDWORD)`: never any input.
pub(crate) fn get_number_of_console_input_events(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(1)?;
    m.mem_mut().write_u32(out, 0)?;
    m.set_eax(1);
    Ok(HostRet::RetN(8))
}

/// `BOOL PeekConsoleInputA(HANDLE, PINPUT_RECORD, DWORD, LPDWORD)`: no events.
pub(crate) fn peek_console_input(m: &mut Machine) -> Result<HostRet, ExecError> {
    let out = m.arg(3)?;
    m.mem_mut().write_u32(out, 0)?;
    m.set_eax(1);
    Ok(HostRet::RetN(16))
}

/// `BOOL SetConsoleTitleA(LPCSTR)`: logged.
pub(crate) fn set_console_title_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = read_cstr(m, m.arg(0)?)?;
    eprintln!("[win-api] console title: {t}");
    m.set_eax(1);
    Ok(HostRet::RetN(4))
}
