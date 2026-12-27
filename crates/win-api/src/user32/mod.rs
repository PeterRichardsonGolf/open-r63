//! user32.dll (windows and messages in [`windows`]; message boxes are logged and answered
//! `IDOK`, the clipboard is always empty), shell32.dll (launches logged, not performed) and
//! ole32.dll stand-ins.

mod windows;

pub(crate) use windows::{
    FUNCTIONS as WINDOW_FUNCTIONS, pump_and_dispatch, register_system_classes,
};

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Entry, read_cstr, read_wstr, state_mut};

const U: &str = "user32.dll";

pub(crate) const FUNCTIONS: &[Entry] = &[
    (U, "MessageBoxW", message_box_w),
    (U, "MessageBoxA", message_box_a),
    (U, "CharUpperW", char_upper_w),
    (U, "CharUpperBuffW", char_upper_buff_w),
    (U, "OpenClipboard", true1),
    (U, "CloseClipboard", true0),
    (U, "EmptyClipboard", true0),
    (U, "GetClipboardData", get_clipboard_data),
    (U, "SetClipboardData", set_clipboard_data),
    ("shell32.dll", "ShellExecuteA", shell_execute_a),
    ("shell32.dll", "ShellExecuteW", shell_execute_w),
    ("ole32.dll", "CoCreateGuid", co_create_guid),
    ("comctl32.dll", "#17", init_common_controls),
    ("comctl32.dll", "InitCommonControls", init_common_controls),
    ("comctl32.dll", "InitCommonControlsEx", true1),
    // No input method editor: every window has no input context.
    // No network adapters are reported: ERROR_NO_DATA (the host's MACs stay private).
    ("iphlpapi.dll", "GetAdaptersInfo", no_adapters),
    ("imm32.dll", "ImmGetContext", imm_zero1),
    ("imm32.dll", "ImmAssociateContext", imm_zero2),
    ("imm32.dll", "ImmReleaseContext", imm_one2),
    ("imm32.dll", "ImmGetOpenStatus", imm_zero1),
    ("imm32.dll", "ImmSetOpenStatus", imm_one2),
    ("imm32.dll", "ImmGetCompositionStringW", imm_zero4),
    ("imm32.dll", "ImmSetCompositionWindow", imm_one2),
    ("imm32.dll", "ImmGetConversionStatus", imm_zero3),
    ("imm32.dll", "ImmSetConversionStatus", imm_one3),
];

/// comctl32 `void InitCommonControls(void)`: the common controls need no registration here.
fn init_common_controls(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::RetN(0))
}

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn opt_str(m: &Machine, p: u32, wide: bool) -> Result<String, ExecError> {
    if p == 0 {
        Ok(String::new())
    } else if wide {
        read_wstr(m, p)
    } else {
        read_cstr(m, p)
    }
}

fn message_box(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let text = opt_str(m, m.arg(1)?, wide)?;
    let caption = opt_str(m, m.arg(2)?, wide)?;
    eprintln!("[win-api] MessageBox \"{caption}\": {text}");
    ret(m, 1, 4)
}

/// `int MessageBoxW(HWND, LPCWSTR text, LPCWSTR caption, UINT)`: logged, never blocks.
fn message_box_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    message_box(m, true)
}

fn message_box_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    message_box(m, false)
}

fn upper(u: u16) -> u16 {
    char::from_u32(u32::from(u))
        .and_then(|c| {
            let mut it = c.to_uppercase();
            match (it.next(), it.next()) {
                (Some(d), None) if (d as u32) < 0x1_0000 => Some(d as u16),
                _ => None,
            }
        })
        .unwrap_or(u)
}

/// `LPWSTR CharUpperW(LPWSTR)`: a character when the high word is zero, else in place.
fn char_upper_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    if p >> 16 == 0 {
        return ret(m, u32::from(upper(p as u16)), 1);
    }
    let mut at = p;
    loop {
        let u = m.mem().read_u16(at)?;
        if u == 0 {
            break;
        }
        m.mem_mut().write_u16(at, upper(u))?;
        at += 2;
    }
    ret(m, p, 1)
}

/// `DWORD CharUpperBuffW(LPWSTR, DWORD count)`: in place, terminators included; returns the count.
fn char_upper_buff_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, n) = (m.arg(0)?, m.arg(1)?);
    for i in 0..n {
        let u = m.mem().read_u16(p + 2 * i)?;
        m.mem_mut().write_u16(p + 2 * i, upper(u))?;
    }
    ret(m, n, 2)
}

fn true0(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 0)
}

fn true1(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 1)
}

/// `HANDLE GetClipboardData(UINT)`: the clipboard is empty.
fn get_clipboard_data(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}

/// `HANDLE SetClipboardData(UINT, HANDLE)`: accepted and dropped.
fn set_clipboard_data(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(1)?;
    ret(m, h, 2)
}

/// Whether a path names the game program: `RavenShield.exe`, or the engine's own name for it,
/// which its `RELAUNCH` command starts.
fn is_game_program(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    ["unrealtournament.exe", "ravenshield.exe"].iter().any(|p| name.eq_ignore_ascii_case(p))
}

fn shell_execute(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let op = opt_str(m, m.arg(1)?, wide)?;
    let file = opt_str(m, m.arg(2)?, wide)?;
    eprintln!("[win-api] ShellExecute({op}, {file}) not performed");
    if is_game_program(&file) {
        state_mut(m).restart_requested = true;
    }
    ret(m, 33, 6)
}

/// `HINSTANCE ShellExecuteA(HWND, LPCSTR op, LPCSTR file, LPCSTR, LPCSTR, INT)`: logged, not
/// run (starting the game program again is noted, see [`crate::restart_requested`]); returns a
/// success value (> 32).
fn shell_execute_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    shell_execute(m, false)
}

fn shell_execute_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    shell_execute(m, true)
}

/// `HRESULT CoCreateGuid(GUID*)`: deterministic per run (a counter in a fixed GUID).
fn co_create_guid(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let st = state_mut(m);
    st.guid_counter += 1;
    let n = st.guid_counter;
    let mut g = [
        0x52u8, 0x53, 0x33, 0x00, 0x00, 0x00, 0x00, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 0,
    ];
    g[8..16].copy_from_slice(&(0x8000_0000_0000_0000u64 | n).to_be_bytes());
    m.mem_mut().write_bytes(p, &g)?;
    ret(m, 0, 1)
}

macro_rules! imm_consts {
    ($($name:ident = ($v:expr, $n:expr);)*) => {$(
        fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            m.set_eax($v);
            Ok(HostRet::RetN(4 * $n))
        }
    )*};
}
imm_consts! {
    imm_zero1 = (0, 1); imm_zero2 = (0, 2); imm_zero3 = (0, 3); imm_zero4 = (0, 4);
    imm_one2 = (1, 2); imm_one3 = (1, 3);
}

/// `DWORD GetAdaptersInfo(PIP_ADAPTER_INFO, PULONG)`
fn no_adapters(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(232);
    Ok(HostRet::RetN(8))
}
