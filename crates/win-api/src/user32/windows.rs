//! user32 windows, classes and messages over [`crate::window::WindowSys`].

use std::collections::BTreeMap;

use x86_jit::{ExecError, HostRet, Machine};

use crate::window::{Msg, Wnd, WndClass};
use crate::{Entry, alloc_guest, read_cstr, read_wstr, state, state_mut, utf16z};

const U: &str = "user32.dll";

const WM_CREATE: u32 = 0x01;
const WM_DESTROY: u32 = 0x02;
const WM_MOVE: u32 = 0x03;
const WM_SIZE: u32 = 0x05;
const WM_CLOSE: u32 = 0x10;
const WM_QUIT: u32 = 0x12;
const WM_ERASEBKGND: u32 = 0x14;
const WM_SHOWWINDOW: u32 = 0x18;
const WM_NCCREATE: u32 = 0x81;
const WM_NCDESTROY: u32 = 0x82;
const WM_KEYDOWN: u32 = 0x100;
const WM_CHAR: u32 = 0x102;
const WM_SYSCOMMAND: u32 = 0x112;
const SC_CLOSE: u32 = 0xF060;
const CW_USEDEFAULT: u32 = 0x8000_0000;
const WS_POPUP: u32 = 0x8000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const GWL_WNDPROC: i32 = -4;
const GWL_HINSTANCE: i32 = -6;
const GWL_HWNDPARENT: i32 = -8;
const GWL_ID: i32 = -12;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const GWL_USERDATA: i32 = -21;
const PM_REMOVE: u32 = 1;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
use crate::window::{desktop, display_modes};
const DESKTOP_HWND: u32 = 0x0001_0010;

pub(crate) const FUNCTIONS: &[Entry] = &[
    (U, "RegisterClassExW", register_class_ex_w),
    (U, "RegisterClassExA", register_class_ex_a),
    (U, "RegisterClassW", register_class_w),
    (U, "RegisterClassA", register_class_a),
    (U, "GetClassInfoExW", get_class_info_ex_w),
    (U, "GetClassInfoExA", get_class_info_ex_a),
    (U, "GetClassInfoW", get_class_info_w),
    (U, "GetClassInfoA", get_class_info_a),
    (U, "UnregisterClassW", true2),
    (U, "UnregisterClassA", true2),
    (U, "CreateWindowExW", create_window_ex_w),
    (U, "CreateWindowExA", create_window_ex_a),
    (U, "DestroyWindow", destroy_window),
    (U, "IsWindow", is_window),
    (U, "IsWindowVisible", is_window_visible),
    (U, "ShowWindow", show_window),
    (U, "UpdateWindow", true1),
    (U, "InvalidateRect", true3),
    (U, "ValidateRect", true2),
    (U, "GetClientRect", get_client_rect),
    (U, "GetWindowRect", get_window_rect),
    (U, "ClientToScreen", client_to_screen),
    (U, "ScreenToClient", screen_to_client),
    (U, "AdjustWindowRect", true3),
    (U, "AdjustWindowRectEx", true4),
    (U, "MoveWindow", move_window),
    (U, "SetWindowPos", set_window_pos),
    (U, "SetWindowTextW", set_window_text_w),
    (U, "SetWindowTextA", set_window_text_a),
    (U, "GetWindowLongW", get_window_long),
    (U, "GetWindowLongA", get_window_long),
    (U, "SetWindowLongW", set_window_long),
    (U, "SetWindowLongA", set_window_long),
    (U, "CallWindowProcW", call_window_proc),
    (U, "CallWindowProcA", call_window_proc),
    (U, "DefWindowProcW", def_window_proc),
    (U, "DefWindowProcA", def_window_proc),
    (U, "PeekMessageW", peek_message),
    (U, "PeekMessageA", peek_message),
    (U, "GetMessageW", get_message),
    (U, "GetMessageA", get_message),
    (U, "TranslateMessage", translate_message),
    (U, "DispatchMessageW", dispatch_message),
    (U, "DispatchMessageA", dispatch_message),
    (U, "PostMessageW", post_message),
    (U, "PostMessageA", post_message),
    (U, "SendMessageW", send_message),
    (U, "SendMessageA", send_message),
    (U, "PostQuitMessage", post_quit_message),
    (U, "WaitMessage", wait_message),
    (U, "GetCursorPos", get_cursor_pos),
    (U, "SetCursorPos", set_cursor_pos),
    (U, "ShowCursor", show_cursor),
    (U, "ClipCursor", clip_cursor),
    (U, "SetCursor", zero1),
    (U, "LoadCursorW", load_cursor),
    (U, "LoadCursorA", load_cursor),
    (U, "LoadIconW", load_icon),
    (U, "LoadIconA", load_icon),
    (U, "SetCapture", set_capture),
    (U, "ReleaseCapture", true0),
    (U, "GetCapture", get_capture),
    (U, "GetFocus", get_focus),
    (U, "SetFocus", set_focus),
    (U, "GetForegroundWindow", get_main),
    (U, "SetForegroundWindow", true1),
    (U, "GetActiveWindow", get_main),
    (U, "SetActiveWindow", set_focus),
    (U, "GetDesktopWindow", get_desktop_window),
    (U, "RegisterWindowMessageW", register_window_message_w),
    (U, "RegisterWindowMessageA", register_window_message_a),
    (U, "SetPropW", set_prop_w),
    (U, "SetPropA", set_prop_a),
    (U, "GetPropW", get_prop_w),
    (U, "GetPropA", get_prop_a),
    (U, "RemovePropW", remove_prop_w),
    (U, "RemovePropA", remove_prop_a),
    (U, "GetWindowTextW", get_window_text_w),
    (U, "GetWindowTextA", get_window_text_a),
    (U, "GetWindowTextLengthW", get_window_text_length),
    (U, "GetWindowTextLengthA", get_window_text_length),
    (U, "GetParent", get_parent),
    (U, "SetParent", set_parent),
    (U, "IsChild", is_child),
    (U, "EnableWindow", zero2),
    (U, "IsWindowEnabled", true1),
    (U, "IsIconic", zero1),
    (U, "IsZoomed", zero1),
    (U, "SetTimer", set_timer),
    (U, "KillTimer", true2),
    (U, "MessageBeep", true1),
    (U, "FindWindowW", zero2),
    (U, "FindWindowA", zero2),
    (U, "GetKeyState", get_key_state),
    (U, "SetKeyboardState", set_keyboard_state),
    (U, "GetKeyboardState", get_keyboard_state),
    (U, "GetAsyncKeyState", get_key_state),
    (U, "SystemParametersInfoW", system_parameters_info),
    (U, "SystemParametersInfoA", system_parameters_info),
    (U, "CreateMenu", new_user_handle0),
    (U, "CreatePopupMenu", new_user_handle0),
    (U, "AppendMenuW", true4),
    (U, "AppendMenuA", true4),
    (U, "SetMenu", true2),
    (U, "GetMenu", zero1),
    (U, "DestroyMenu", true1),
    (U, "LoadAcceleratorsW", new_user_handle2),
    (U, "LoadAcceleratorsA", new_user_handle2),
    (U, "TranslateAcceleratorW", zero3),
    (U, "TranslateAcceleratorA", zero3),
    (U, "GetWindow", get_window),
    (U, "GetTopWindow", get_top_window),
    (U, "GetClassLongA", get_class_long),
    (U, "GetClassLongW", get_class_long),
    (U, "PostThreadMessageA", post_thread_message),
    (U, "PostThreadMessageW", post_thread_message),
    (U, "GetDlgCtrlID", get_dlg_ctrl_id),
    (U, "GetDlgItem", get_dlg_item),
    (U, "GetWindowThreadProcessId", get_window_thread_process_id),
    (U, "MapWindowPoints", map_window_points),
    (U, "BringWindowToTop", true1),
    (U, "AttachThreadInput", true3),
    (U, "GetCursor", get_cursor),
    (U, "GetMessageTime", get_message_time),
    (U, "WindowFromPoint", window_from_point),
    (U, "GetUpdateRect", zero3),
    (U, "RegisterHotKey", true4),
    (U, "UnregisterHotKey", true2),
    (U, "DrawTextExW", draw_text_ex),
    (U, "DrawTextExA", draw_text_ex),
    (U, "DrawEdge", true4),
    (U, "DrawFocusRect", true2),
    (U, "GetDC", get_dc),
    (U, "GetWindowDC", get_dc),
    (U, "ReleaseDC", true2),
    (U, "BeginPaint", begin_paint),
    (U, "EndPaint", true2),
    (U, "FillRect", true3),
    (U, "GetSysColor", get_sys_color),
    (U, "GetSysColorBrush", get_sys_color_brush),
    (U, "DrawTextW", draw_text),
    (U, "DrawTextA", draw_text),
    (U, "GetSystemMetrics", get_system_metrics),
    (U, "ChangeDisplaySettingsW", zero2),
    (U, "ChangeDisplaySettingsA", zero2),
    (U, "EnumDisplaySettingsW", enum_display_settings_w),
    (U, "EnumDisplaySettingsA", enum_display_settings_a),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn true0(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 0)
}
fn true1(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 1)
}
fn true2(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 2)
}
fn true3(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 3)
}
fn true4(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 1, 4)
}
fn zero1(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}
fn zero2(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 2)
}

fn string_arg(m: &Machine, p: u32, wide: bool) -> Result<String, ExecError> {
    if p == 0 {
        Ok(String::new())
    } else if wide {
        read_wstr(m, p)
    } else {
        read_cstr(m, p)
    }
}

/// A class name argument: a string, or an atom in the low word.
fn class_arg(m: &Machine, p: u32, wide: bool) -> Result<String, ExecError> {
    if p >> 16 == 0 {
        return Ok(state(m)
            .window
            .atoms
            .get(&p)
            .cloned()
            .unwrap_or_else(|| format!("#{p}")));
    }
    Ok(string_arg(m, p, wide)?.to_lowercase())
}

/// Calls a guest window procedure. A fault or exception inside it is contained (the message
/// returns 0), as Windows does for window-procedure callbacks in 32-bit processes.
pub(crate) fn call_wndproc(
    m: &mut Machine,
    wndproc: u32,
    hwnd: u32,
    msg: u32,
    wparam: u32,
    lparam: u32,
) -> Result<u32, ExecError> {
    if wndproc == 0 {
        return Ok(0);
    }
    // A faulting procedure unwinds no further than this call: what the caller relies on (the
    // callee-saved registers, DF, the x87 state and the thread's SEH chain head) is put back
    // as it was, as if the procedure had returned 0.
    let fs = m.cpu().fs_base;
    let seh = m.mem().read_u32(fs)?;
    let saved = [3, 5, 6, 7].map(|r| m.cpu().gpr[r]);
    let (flags, fpu, mxcsr) = (m.cpu().flags, m.cpu().fpu, m.cpu().mxcsr);
    match m.call(wndproc, &[hwnd, msg, wparam, lparam]) {
        Ok(v) => Ok(v),
        Err(e @ (ExecError::UnhandledException { .. } | ExecError::PageFault { .. })) => {
            eprintln!("[win-api] window procedure for message 0x{msg:x} faulted: {e}");
            let cpu = m.cpu_mut();
            for (r, v) in [3, 5, 6, 7].into_iter().zip(saved) {
                cpu.gpr[r] = v;
            }
            cpu.flags = (cpu.flags & !x86_jit::flag::DF) | (flags & x86_jit::flag::DF);
            cpu.fpu = fpu;
            cpu.mxcsr = mxcsr;
            m.mem_mut().write_u32(fs, seh)?;
            Ok(0)
        }
        Err(e) => Err(e),
    }
}

fn wndproc_of(m: &Machine, hwnd: u32) -> Option<u32> {
    state(m).window.windows.get(&hwnd).map(|w| w.wndproc)
}

fn send(m: &mut Machine, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Result<u32, ExecError> {
    match wndproc_of(m, hwnd) {
        Some(p) => call_wndproc(m, p, hwnd, msg, wparam, lparam),
        None => Ok(0),
    }
}

fn register(m: &mut Machine, name: String, wndproc: u32) -> u32 {
    let ws = &mut state_mut(m).window;
    let atom = 0xC000 + ws.atoms.len() as u32 + 1;
    ws.atoms.insert(atom, name.clone());
    ws.classes.insert(name, WndClass { wndproc });
    atom
}

fn register_class_ex(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let wc = m.arg(0)?;
    let wndproc = m.mem().read_u32(wc + 8)?;
    let name = class_arg(m, m.mem().read_u32(wc + 40)?, wide)?;
    let atom = register(m, name, wndproc);
    ret(m, atom, 1)
}

/// `ATOM RegisterClassExW(const WNDCLASSEXW*)`
fn register_class_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_class_ex(m, true)
}

fn register_class_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_class_ex(m, false)
}

fn register_class(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let wc = m.arg(0)?;
    let wndproc = m.mem().read_u32(wc + 4)?;
    let name = class_arg(m, m.mem().read_u32(wc + 36)?, wide)?;
    let atom = register(m, name, wndproc);
    ret(m, atom, 1)
}

/// `ATOM RegisterClassW(const WNDCLASSW*)`
fn register_class_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_class(m, true)
}

fn register_class_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_class(m, false)
}

/// Fills a `WNDCLASS(EX)` for a registered class; `ex` structures start with `cbSize`.
fn get_class_info(m: &mut Machine, wide: bool, ex: bool) -> Result<HostRet, ExecError> {
    let (name, out) = (class_arg(m, m.arg(1)?, wide)?, m.arg(2)?);
    let ws = &state(m).window;
    let found = ws
        .classes
        .get(&name)
        .map(|c| c.wndproc)
        .zip(ws.atoms.iter().find(|(_, n)| **n == name).map(|(a, _)| *a));
    let Some((wndproc, atom)) = found else {
        crate::set_last_error(m, 1411)?; // ERROR_CLASS_DOES_NOT_EXIST
        return ret(m, 0, 3);
    };
    let base = if ex { 4 } else { 0 };
    m.mem_mut().write_u32(out + base + 4, wndproc)?;
    ret(m, atom, 3)
}

/// `BOOL GetClassInfoExW(HINSTANCE, LPCWSTR, LPWNDCLASSEXW)`: the class atom when registered.
fn get_class_info_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_class_info(m, true, true)
}

fn get_class_info_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_class_info(m, false, true)
}

fn get_class_info_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_class_info(m, true, false)
}

fn get_class_info_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_class_info(m, false, false)
}

fn create_window(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let ex_style = m.arg(0)?;
    let class = class_arg(m, m.arg(1)?, wide)?;
    let title = string_arg(m, m.arg(2)?, wide)?;
    let (style, x, y, w, h) = (m.arg(3)?, m.arg(4)?, m.arg(5)?, m.arg(6)?, m.arg(7)?);
    let (parent, menu, instance, param) = (m.arg(8)?, m.arg(9)?, m.arg(10)?, m.arg(11)?);
    let Some(cls) = state(m).window.classes.get(&class).cloned() else {
        eprintln!("[win-api] CreateWindowEx: unknown class {class}");
        crate::set_last_error(m, 1407)?; // ERROR_CANNOT_FIND_WND_CLASS
        return ret(m, 0, 12);
    };
    let pick = |v: u32, default: u32| if v == CW_USEDEFAULT { default } else { v };
    let (w, h) = (pick(w, 640), pick(h, 480));
    let (x, y) = (pick(x, 0) as i32, pick(y, 0) as i32);
    let ws = &mut state_mut(m).window;
    let hwnd = ws.next_hwnd;
    ws.next_hwnd += 4;
    let top_level = parent == 0 || parent == DESKTOP_HWND;
    ws.windows.insert(
        hwnd,
        Wnd {
            class: class.clone(),
            wndproc: cls.wndproc,
            style,
            ex_style,
            parent,
            x,
            y,
            w,
            h,
            visible: false,
            title: title.clone(),
            id: menu,
            instance,
            user_data: 0,
            extra: BTreeMap::new(),
            props: BTreeMap::new(),
        },
    );
    if top_level && ws.main.is_none() {
        ws.main = Some(hwnd);
        ws.focus = hwnd;
    }
    let is_main = ws.main == Some(hwnd);
    // CREATESTRUCT: lpCreateParams, hInstance, hMenu, hwndParent, cy, cx, y, x, style,
    // lpszName, lpszClass, dwExStyle.
    let name_ptr = alloc_guest(m, &utf16z(&title))?;
    let class_ptr = alloc_guest(m, &utf16z(&class))?;
    let fields = [
        param, instance, menu, parent, h, w, y as u32, x as u32, style, name_ptr, class_ptr,
        ex_style,
    ];
    let cs: Vec<u8> = fields.iter().flat_map(|v| v.to_le_bytes()).collect();
    let cs = alloc_guest(m, &cs)?;
    if send(m, hwnd, WM_NCCREATE, 0, cs)? == 0 {
        state_mut(m).window.windows.remove(&hwnd);
        return ret(m, 0, 12);
    }
    if send(m, hwnd, WM_CREATE, 0, cs)? == u32::MAX {
        state_mut(m).window.windows.remove(&hwnd);
        return ret(m, 0, 12);
    }
    if is_main {
        let borderless = style & WS_POPUP != 0 && style & WS_CAPTION != WS_CAPTION;
        let r = state_mut(m).window.backend.create(&title, w, h, borderless);
        if let Err(e) = r {
            return Err(ExecError::Host(format!("cannot open the game window: {e}")));
        }
        state_mut(m).window.host_created = true;
        // The host knows which screen the window is on only now.
        crate::window::refresh_display(m);
    }
    send(m, hwnd, WM_SIZE, 0, (h << 16) | (w & 0xFFFF))?;
    send(
        m,
        hwnd,
        WM_MOVE,
        0,
        ((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF),
    )?;
    if style & WS_VISIBLE != 0 {
        show(m, hwnd, true, true)?;
    }
    ret(m, hwnd, 12)
}

/// `HWND CreateWindowExW(DWORD ex, LPCWSTR class, LPCWSTR name, DWORD style, int x, int y,
/// int w, int h, HWND parent, HMENU, HINSTANCE, LPVOID param)`
fn create_window_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_window(m, true)
}

fn create_window_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    create_window(m, false)
}

fn destroy(m: &mut Machine, hwnd: u32) -> Result<bool, ExecError> {
    if !state(m).window.windows.contains_key(&hwnd) {
        return Ok(false);
    }
    send(m, hwnd, WM_DESTROY, 0, 0)?;
    send(m, hwnd, WM_NCDESTROY, 0, 0)?;
    let ws = &mut state_mut(m).window;
    ws.windows.remove(&hwnd);
    ws.queue.retain(|q| q.hwnd != hwnd);
    Ok(true)
}

/// `BOOL DestroyWindow(HWND)`
fn destroy_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = destroy(m, m.arg(0)?)?;
    if !ok {
        crate::set_last_error(m, ERROR_INVALID_WINDOW_HANDLE)?;
    }
    ret(m, u32::from(ok), 1)
}

fn is_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = state(m).window.windows.contains_key(&m.arg(0)?);
    ret(m, u32::from(ok), 1)
}

fn is_window_visible(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = state(m)
        .window
        .windows
        .get(&m.arg(0)?)
        .is_some_and(|w| w.visible);
    ret(m, u32::from(v), 1)
}

/// Shows or hides; returns the previous visibility.
/// Shows or hides a window. Showing a top-level window with `activate` makes it the active,
/// focused window, with Windows' messages in Windows' order.
fn show(m: &mut Machine, hwnd: u32, visible: bool, activate: bool) -> Result<bool, ExecError> {
    let Some(wnd) = state_mut(m).window.windows.get_mut(&hwnd) else {
        return Ok(false);
    };
    let was = std::mem::replace(&mut wnd.visible, visible);
    let (w, h) = (wnd.w, wnd.h);
    let top_level = wnd.parent == 0 || wnd.parent == DESKTOP_HWND;
    if was != visible {
        send(m, hwnd, WM_SHOWWINDOW, u32::from(visible), 0)?;
        if visible && activate && top_level && state(m).window.active != hwnd {
            activate_window(m, hwnd)?;
        }
        if visible {
            send(m, hwnd, WM_SIZE, 0, (h << 16) | (w & 0xFFFF))?;
        }
    }
    Ok(was)
}

/// `WM_ACTIVATEAPP`, `WM_NCACTIVATE`, `WM_ACTIVATE(WA_ACTIVE)`, `WM_SETFOCUS`.
fn activate_window(m: &mut Machine, hwnd: u32) -> Result<(), ExecError> {
    let first = state(m).window.active == 0;
    state_mut(m).window.active = hwnd;
    state_mut(m).window.focus = hwnd;
    if first {
        send(m, hwnd, 0x1C, 1, 0)?; // WM_ACTIVATEAPP
    }
    send(m, hwnd, 0x86, 1, 0)?; // WM_NCACTIVATE
    send(m, hwnd, 0x06, 1, 0)?; // WM_ACTIVATE (WA_ACTIVE)
    send(m, hwnd, 0x07, 0, 0)?; // WM_SETFOCUS
    Ok(())
}

/// `BOOL ShowWindow(HWND, int)`: the previous visibility. SW_SHOWNOACTIVATE (4),
/// SW_SHOWMINNOACTIVE (7) and SW_SHOWNA (8) show without activating.
fn show_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, cmd) = (m.arg(0)?, m.arg(1)?);
    let was = show(m, hwnd, cmd != 0, !matches!(cmd, 4 | 7 | 8))?;
    ret(m, u32::from(was), 2)
}

fn rect_of(m: &Machine, hwnd: u32) -> Option<(i32, i32, u32, u32)> {
    state(m)
        .window
        .windows
        .get(&hwnd)
        .map(|w| (w.x, w.y, w.w, w.h))
}

fn write_rect(m: &mut Machine, p: u32, l: i32, t: i32, r: i32, b: i32) -> Result<(), ExecError> {
    for (i, v) in [l, t, r, b].into_iter().enumerate() {
        m.mem_mut().write_u32(p + 4 * i as u32, v as u32)?;
    }
    Ok(())
}

/// `BOOL GetClientRect(HWND, LPRECT)`
fn get_client_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, p) = (m.arg(0)?, m.arg(1)?);
    match rect_of(m, hwnd) {
        Some((_, _, w, h)) => {
            write_rect(m, p, 0, 0, w as i32, h as i32)?;
            ret(m, 1, 2)
        }
        None => ret(m, 0, 2),
    }
}

/// `BOOL GetWindowRect(HWND, LPRECT)`
fn get_window_rect(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, p) = (m.arg(0)?, m.arg(1)?);
    let r = if hwnd == DESKTOP_HWND {
        Some((0, 0, desktop(m).0, desktop(m).1))
    } else {
        rect_of(m, hwnd)
    };
    match r {
        Some((x, y, w, h)) => {
            write_rect(m, p, x, y, x + w as i32, y + h as i32)?;
            ret(m, 1, 2)
        }
        None => ret(m, 0, 2),
    }
}

fn offset_point(m: &mut Machine, sign: i32) -> Result<HostRet, ExecError> {
    let (hwnd, p) = (m.arg(0)?, m.arg(1)?);
    let (x, y, _, _) = rect_of(m, hwnd).unwrap_or((0, 0, 0, 0));
    let px = m.mem().read_u32(p)? as i32 + sign * x;
    let py = m.mem().read_u32(p + 4)? as i32 + sign * y;
    m.mem_mut().write_u32(p, px as u32)?;
    m.mem_mut().write_u32(p + 4, py as u32)?;
    ret(m, 1, 2)
}

/// `BOOL ClientToScreen(HWND, LPPOINT)`
fn client_to_screen(m: &mut Machine) -> Result<HostRet, ExecError> {
    offset_point(m, 1)
}

fn screen_to_client(m: &mut Machine) -> Result<HostRet, ExecError> {
    offset_point(m, -1)
}

fn reposition(
    m: &mut Machine,
    hwnd: u32,
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
) -> Result<bool, ExecError> {
    let ws = &mut state_mut(m).window;
    let is_main = ws.main == Some(hwnd);
    let Some(wnd) = ws.windows.get_mut(&hwnd) else {
        return Ok(false);
    };
    if let Some((x, y)) = pos {
        wnd.x = x;
        wnd.y = y;
    }
    let resized = size.filter(|&s| s != (wnd.w, wnd.h));
    if let Some((w, h)) = size {
        wnd.w = w;
        wnd.h = h;
    }
    if let (true, Some((w, h))) = (is_main, resized) {
        ws.backend.set_size(w, h);
    }
    if let Some((w, h)) = resized {
        send(m, hwnd, WM_SIZE, 0, (h << 16) | (w & 0xFFFF))?;
    }
    Ok(true)
}

/// `BOOL MoveWindow(HWND, int x, int y, int w, int h, BOOL repaint)`
fn move_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, x, y, w, h) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let ok = reposition(m, hwnd, Some((x as i32, y as i32)), Some((w, h)))?;
    ret(m, u32::from(ok), 6)
}

/// `BOOL SetWindowPos(HWND, HWND after, int x, int y, int cx, int cy, UINT flags)`
fn set_window_pos(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, x, y, w, h, flags) = (
        m.arg(0)?,
        m.arg(2)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
        m.arg(6)?,
    );
    let size = (flags & 0x1 == 0).then_some((w, h)); // SWP_NOSIZE
    let pos = (flags & 0x2 == 0).then_some((x as i32, y as i32)); // SWP_NOMOVE
    let ok = reposition(m, hwnd, pos, size)?;
    ret(m, u32::from(ok), 7)
}

fn set_window_text(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let hwnd = m.arg(0)?;
    let text = string_arg(m, m.arg(1)?, wide)?;
    let ws = &mut state_mut(m).window;
    if ws.main == Some(hwnd) {
        ws.backend.set_title(&text);
    }
    let ok = ws.windows.get_mut(&hwnd).map(|w| w.title = text).is_some();
    ret(m, u32::from(ok), 2)
}

/// `BOOL SetWindowTextW(HWND, LPCWSTR)`
fn set_window_text_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_window_text(m, true)
}

fn set_window_text_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_window_text(m, false)
}

fn window_long(w: &Wnd, idx: i32) -> u32 {
    match idx {
        GWL_WNDPROC => w.wndproc,
        GWL_HINSTANCE => w.instance,
        GWL_HWNDPARENT => w.parent,
        GWL_ID => w.id,
        GWL_STYLE => w.style,
        GWL_EXSTYLE => w.ex_style,
        GWL_USERDATA => w.user_data,
        i => w.extra.get(&i).copied().unwrap_or(0),
    }
}

/// `LONG GetWindowLongW(HWND, int)`
fn get_window_long(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, idx) = (m.arg(0)?, m.arg(1)? as i32);
    let v = state(m)
        .window
        .windows
        .get(&hwnd)
        .map_or(0, |w| window_long(w, idx));
    ret(m, v, 2)
}

/// `LONG SetWindowLongW(HWND, int, LONG)`: the previous value.
fn set_window_long(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, idx, v) = (m.arg(0)?, m.arg(1)? as i32, m.arg(2)?);
    let Some(w) = state_mut(m).window.windows.get_mut(&hwnd) else {
        crate::set_last_error(m, ERROR_INVALID_WINDOW_HANDLE)?;
        return ret(m, 0, 3);
    };
    let old = window_long(w, idx);
    match idx {
        GWL_WNDPROC => w.wndproc = v,
        GWL_HINSTANCE => w.instance = v,
        GWL_HWNDPARENT => w.parent = v,
        GWL_ID => w.id = v,
        GWL_STYLE => w.style = v,
        GWL_EXSTYLE => w.ex_style = v,
        GWL_USERDATA => w.user_data = v,
        i => {
            w.extra.insert(i, v);
        }
    }
    ret(m, old, 3)
}

/// `LRESULT CallWindowProcW(WNDPROC, HWND, UINT, WPARAM, LPARAM)`
fn call_window_proc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, hwnd, msg, w, l) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    let r = call_wndproc(m, p, hwnd, msg, w, l)?;
    ret(m, r, 5)
}

/// `LRESULT DefWindowProcW(HWND, UINT, WPARAM, LPARAM)`
fn def_window_proc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, msg, wparam) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let r = match msg {
        WM_NCCREATE | WM_ERASEBKGND => 1,
        WM_CLOSE => {
            destroy(m, hwnd)?;
            0
        }
        WM_SYSCOMMAND if wparam & 0xFFF0 == SC_CLOSE => {
            state_mut(m).window.queue.push_back(Msg {
                hwnd,
                msg: WM_CLOSE,
                wparam: 0,
                lparam: 0,
            });
            0
        }
        _ => 0,
    };
    ret(m, r, 4)
}

fn matches(q: &Msg, hwnd: u32, min: u32, max: u32) -> bool {
    (hwnd == 0 || q.hwnd == hwnd) && ((min == 0 && max == 0) || (min..=max).contains(&q.msg))
}

/// Takes the next matching message (pumping the host first); WM_QUIT once the queue is empty.
fn next_message(m: &mut Machine, hwnd: u32, min: u32, max: u32, remove: bool) -> Option<Msg> {
    // Other threads own no windows: they see only messages posted to them.
    let (tid, main) = (state(m).threads.current_tid(), state(m).threads.main_tid());
    if tid != main {
        let q = state_mut(m).window.thread_queues.entry(tid).or_default();
        let i = q.iter().position(|q| matches(q, hwnd, min, max))?;
        return if remove {
            q.remove(i)
        } else {
            q.get(i).copied()
        };
    }
    let ws = &mut state_mut(m).window;
    ws.pump();
    if let Some(i) = ws.queue.iter().position(|q| matches(q, hwnd, min, max)) {
        ws.messages_pumped += 1;
        return if remove {
            ws.queue.remove(i)
        } else {
            ws.queue.get(i).copied()
        };
    }
    let code = ws.quit?;
    if remove {
        ws.quit = None;
    }
    Some(Msg {
        hwnd: 0,
        msg: WM_QUIT,
        wparam: code,
        lparam: 0,
    })
}

fn write_msg(m: &mut Machine, p: u32, q: &Msg) -> Result<(), ExecError> {
    let ticks = crate::kernel32::time::tick_ms(m);
    let input = &state(m).window.input;
    let (px, py) = (input.mouse_x as u32, input.mouse_y as u32);
    for (i, v) in [q.hwnd, q.msg, q.wparam, q.lparam, ticks, px, py]
        .into_iter()
        .enumerate()
    {
        m.mem_mut().write_u32(p + 4 * i as u32, v)?;
    }
    Ok(())
}

/// `BOOL PeekMessageW(LPMSG, HWND, UINT min, UINT max, UINT remove)`
fn peek_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, hwnd, min, max, flags) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    match next_message(m, hwnd, min, max, flags & PM_REMOVE != 0) {
        Some(q) => {
            write_msg(m, p, &q)?;
            ret(m, 1, 5)
        }
        None => ret(m, 0, 5),
    }
}

/// `BOOL GetMessageW(LPMSG, HWND, UINT min, UINT max)`: waits for a message; 0 for WM_QUIT.
/// Waiting yields to other guest threads, or sleeps a millisecond, and retries.
fn get_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, hwnd, min, max) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if let Some(q) = next_message(m, hwnd, min, max, true) {
        state_mut(m).threads.set_wait(None);
        write_msg(m, p, &q)?;
        return ret(m, u32::from(q.msg != WM_QUIT), 4);
    }
    // A worker's queue only fills when another thread posts to it: skip it until then.
    if !state(m).threads.on_main() {
        state_mut(m)
            .threads
            .set_wait(Some(crate::thread::Wait::Message));
    }
    let resume = crate::thread::retry_call(m);
    if !crate::thread::switch(m, resume) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Ok(HostRet::Jump)
}

/// `BOOL WaitMessage(void)`
fn wait_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    std::thread::sleep(std::time::Duration::from_millis(1));
    ret(m, 1, 0)
}

/// The character a key produces on a US layout, for `TranslateMessage`. Caps Lock is not
/// tracked (letters follow Shift only), and the numpad is read as if NumLock were on.
fn key_char(vk: u32, shift: bool) -> Option<u32> {
    let pick = |plain: u8, shifted: u8| u32::from(if shift { shifted } else { plain });
    Some(match vk {
        0x41..=0x5A if shift => vk,
        0x41..=0x5A => vk + 0x20,
        0x30..=0x39 if shift => u32::from(b")!@#$%^&*("[(vk - 0x30) as usize]),
        0x30..=0x39 | 0x20 | 0x08 | 0x09 | 0x1B => vk,
        0x60..=0x69 => vk - 0x60 + 0x30,
        0x6A => u32::from(b'*'),
        0x6B => u32::from(b'+'),
        0x6D => u32::from(b'-'),
        0x6E => u32::from(b'.'),
        0x6F => u32::from(b'/'),
        0xBA => pick(b';', b':'),
        0xBB => pick(b'=', b'+'),
        0xBC => pick(b',', b'<'),
        0xBD => pick(b'-', b'_'),
        0xBE => pick(b'.', b'>'),
        0xBF => pick(b'/', b'?'),
        // The console key: the game's own `Typing` state filters ` and ~ out of the line.
        0xC0 => pick(b'`', b'~'),
        0xDB => pick(b'[', b'{'),
        0xDC => pick(b'\\', b'|'),
        0xDD => pick(b']', b'}'),
        0xDE => pick(b'\'', b'"'),
        0x0D => u32::from(b'\r'),
        _ => return None,
    })
}

/// `BOOL TranslateMessage(const MSG*)`: queues WM_CHAR for character keys.
fn translate_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let (hwnd, msg, wparam) = (
        m.mem().read_u32(p)?,
        m.mem().read_u32(p + 4)?,
        m.mem().read_u32(p + 8)?,
    );
    let ws = &mut state_mut(m).window;
    let ch = (msg == WM_KEYDOWN)
        .then(|| key_char(wparam, ws.input.shift))
        .flatten();
    if let Some(c) = ch {
        ws.queue.push_front(Msg {
            hwnd,
            msg: WM_CHAR,
            wparam: c,
            lparam: 1,
        });
    }
    ret(m, u32::from(ch.is_some()), 1)
}

/// `LRESULT DispatchMessageW(const MSG*)`
fn dispatch_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let (hwnd, msg, w, l) = (
        m.mem().read_u32(p)?,
        m.mem().read_u32(p + 4)?,
        m.mem().read_u32(p + 8)?,
        m.mem().read_u32(p + 12)?,
    );
    let r = send(m, hwnd, msg, w, l)?;
    ret(m, r, 1)
}

/// `BOOL PostMessageW(HWND, UINT, WPARAM, LPARAM)`
fn post_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, msg, wparam, lparam) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    state_mut(m).window.queue.push_back(Msg {
        hwnd,
        msg,
        wparam,
        lparam,
    });
    ret(m, 1, 4)
}

/// `LRESULT SendMessageW(HWND, UINT, WPARAM, LPARAM)`
fn send_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, msg, wparam, lparam) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let r = send(m, hwnd, msg, wparam, lparam)?;
    ret(m, r, 4)
}

/// `void PostQuitMessage(int)`
fn post_quit_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let code = m.arg(0)?;
    state_mut(m).window.quit = Some(code);
    ret(m, 0, 1)
}

/// `BOOL GetCursorPos(LPPOINT)`: the client position (the window sits at the origin).
fn get_cursor_pos(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    state_mut(m).window.pump();
    let input = &state(m).window.input;
    let (x, y) = (input.mouse_x as u32, input.mouse_y as u32);
    m.mem_mut().write_u32(p, x)?;
    m.mem_mut().write_u32(p + 4, y)?;
    ret(m, 1, 1)
}

/// `int ShowCursor(BOOL)`: the display counter.
fn show_cursor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let show = m.arg(0)? != 0;
    let ws = &mut state_mut(m).window;
    ws.cursor_count += if show { 1 } else { -1 };
    let c = ws.cursor_count as u32;
    ret(m, c, 1)
}

fn load_cursor(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0x0002_0001, 2)
}

fn load_icon(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0x0002_0002, 2)
}

fn set_capture(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let old = std::mem::replace(&mut state_mut(m).window.capture, h);
    ret(m, old, 1)
}

fn get_capture(m: &mut Machine) -> Result<HostRet, ExecError> {
    let c = state(m).window.capture;
    ret(m, c, 0)
}

fn get_focus(m: &mut Machine) -> Result<HostRet, ExecError> {
    let f = state(m).window.focus;
    ret(m, f, 0)
}

fn set_focus(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let old = std::mem::replace(&mut state_mut(m).window.focus, h);
    ret(m, old, 1)
}

fn get_main(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ws = &state(m).window;
    let h = if ws.active != 0 {
        ws.active
    } else {
        ws.main.unwrap_or(0)
    };
    ret(m, h, 0)
}

fn get_desktop_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, DESKTOP_HWND, 0)
}

/// `int GetSystemMetrics(int)`
fn get_system_metrics(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = match m.arg(0)? {
        0 | 16 | 78 => desktop(m).0, // SM_CXSCREEN, SM_CXFULLSCREEN, SM_CXVIRTUALSCREEN
        1 | 17 | 79 => desktop(m).1,
        80 => 1, // SM_CMONITORS
        _ => 0,
    };
    ret(m, v, 1)
}

/// The mode at `index` (`ENUM_CURRENT_SETTINGS` = -1 is the desktop): (w, h, bpp, hz), all at
/// 32 bpp and 60 Hz.
fn mode(m: &mut Machine, index: u32) -> Option<(u32, u32, u32, u32)> {
    crate::window::refresh_display(m);
    let (w, h) = if index == u32::MAX || index == u32::MAX - 1 {
        desktop(m)
    } else {
        *display_modes(m).get(index as usize)?
    };
    Some((w, h, 32, 60))
}

fn enum_display_settings(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (index, dm) = (m.arg(1)?, m.arg(2)?);
    let Some((w, h, bpp, hz)) = mode(m, index) else {
        return ret(m, 0, 3);
    };
    // DEVMODEA offsets; DEVMODEW's WCHAR device name adds 32 bytes before dmFormName and its
    // WCHAR form name another 32 after it.
    let (fields, pels) = if wide { (72, 168) } else { (40, 104) };
    let mem = m.mem_mut();
    mem.write_u32(dm + fields, 0x5C_0000)?; // BITSPERPEL | PELSWIDTH | PELSHEIGHT | DISPLAYFREQUENCY
    mem.write_u32(dm + pels, bpp)?;
    mem.write_u32(dm + pels + 4, w)?;
    mem.write_u32(dm + pels + 8, h)?;
    mem.write_u32(dm + pels + 16, hz)?;
    ret(m, 1, 3)
}

/// `BOOL EnumDisplaySettingsW(LPCWSTR, DWORD mode, DEVMODEW*)`
fn enum_display_settings_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    enum_display_settings(m, true)
}

fn enum_display_settings_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    enum_display_settings(m, false)
}

/// One pass of a Windows message loop (`PeekMessage(PM_REMOVE)` / `TranslateMessage` /
/// `DispatchMessage` until the queue is empty), run by the host launcher. Returns whether
/// WM_QUIT was seen.
pub(crate) fn pump_and_dispatch(m: &mut Machine) -> Result<bool, ExecError> {
    while let Some(q) = next_message(m, 0, 0, 0, true) {
        if q.msg == WM_QUIT {
            return Ok(true);
        }
        if q.msg == WM_KEYDOWN {
            let ws = &mut state_mut(m).window;
            if let Some(c) = key_char(q.wparam, ws.input.shift) {
                ws.queue.push_front(Msg {
                    hwnd: q.hwnd,
                    msg: WM_CHAR,
                    wparam: c,
                    lparam: 1,
                });
            }
        }
        send(m, q.hwnd, q.msg, q.wparam, q.lparam)?;
    }
    Ok(false)
}

/// The predefined window classes (system controls) the game's UI framework subclasses. Their
/// window procedure is `DefWindowProcW`: controls exist as windows but draw nothing.
const SYSTEM_CLASSES: &[&str] = &[
    "button",
    "edit",
    "static",
    "listbox",
    "combobox",
    "scrollbar",
    "mdiclient",
    "richedit",
    "richedit20a",
    "richedit20w",
    "systreeview32",
    "syslistview32",
    "systabcontrol32",
    "msctls_trackbar32",
    "msctls_progress32",
    "msctls_updown32",
    "toolbarwindow32",
    "msctls_statusbar32",
    "sysheader32",
    "comboboxex32",
    "tooltips_class32",
    "#32770",
];

pub(crate) fn register_system_classes(m: &mut Machine) {
    let proc_ = m
        .host_thunk(U, "DefWindowProcW")
        .expect("DefWindowProcW registered");
    for name in SYSTEM_CLASSES {
        register(m, (*name).to_owned(), proc_);
    }
}

/// `HDC GetDC(HWND)`: one shared screen DC.
fn get_dc(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, crate::gdi32::SCREEN_DC, 1)
}

/// `HDC BeginPaint(HWND, LPPAINTSTRUCT)`: nothing to repaint.
fn begin_paint(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ps = m.arg(1)?;
    m.mem_mut().write_bytes(ps, &[0u8; 64])?;
    m.mem_mut().write_u32(ps, crate::gdi32::SCREEN_DC)?;
    ret(m, crate::gdi32::SCREEN_DC, 2)
}

/// `DWORD GetSysColor(int)`: the classic light-grey scheme.
fn get_sys_color(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0x00C0_C0C0, 1)
}

fn get_sys_color_brush(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)?;
    ret(m, 0x0080_0100 + i, 1)
}

/// `int DrawTextW(HDC, LPCWSTR, int, LPRECT, UINT)`: the text height (one line).
fn draw_text(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 16, 5)
}

fn zero3(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 3)
}

fn new_user_handle(m: &mut Machine, args: u32) -> Result<HostRet, ExecError> {
    let st = state_mut(m);
    st.gdi_next += 4;
    let h = st.gdi_next;
    ret(m, h, args)
}

fn new_user_handle0(m: &mut Machine) -> Result<HostRet, ExecError> {
    new_user_handle(m, 0)
}

fn new_user_handle2(m: &mut Machine) -> Result<HostRet, ExecError> {
    new_user_handle(m, 2)
}

fn register_window_message(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let name = string_arg(m, m.arg(0)?, wide)?.to_lowercase();
    let ws = &mut state_mut(m).window;
    let next = 0xC200 + ws.messages.len() as u32;
    let id = *ws.messages.entry(name).or_insert(next);
    ret(m, id, 1)
}

/// `UINT RegisterWindowMessageW(LPCWSTR)`: one id per (case-insensitive) name.
fn register_window_message_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_window_message(m, true)
}

fn register_window_message_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    register_window_message(m, false)
}

/// A property name: a string, or an atom in the low word.
fn prop_name(m: &Machine, p: u32, wide: bool) -> Result<String, ExecError> {
    if p >> 16 == 0 {
        return Ok(format!("#{p}"));
    }
    Ok(string_arg(m, p, wide)?.to_lowercase())
}

fn set_prop(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (hwnd, name, v) = (m.arg(0)?, prop_name(m, m.arg(1)?, wide)?, m.arg(2)?);
    let ok = state_mut(m)
        .window
        .windows
        .get_mut(&hwnd)
        .map(|w| w.props.insert(name, v))
        .is_some();
    ret(m, u32::from(ok), 3)
}

/// `BOOL SetPropW(HWND, LPCWSTR, HANDLE)`
fn set_prop_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_prop(m, true)
}

fn set_prop_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_prop(m, false)
}

fn get_prop(m: &mut Machine, wide: bool, remove: bool) -> Result<HostRet, ExecError> {
    let (hwnd, name) = (m.arg(0)?, prop_name(m, m.arg(1)?, wide)?);
    let v = state_mut(m).window.windows.get_mut(&hwnd).and_then(|w| {
        if remove {
            w.props.remove(&name)
        } else {
            w.props.get(&name).copied()
        }
    });
    ret(m, v.unwrap_or(0), 2)
}

/// `HANDLE GetPropW(HWND, LPCWSTR)`
fn get_prop_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_prop(m, true, false)
}

fn get_prop_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_prop(m, false, false)
}

/// `HANDLE RemovePropW(HWND, LPCWSTR)`: the removed value.
fn remove_prop_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_prop(m, true, true)
}

fn remove_prop_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_prop(m, false, true)
}

fn window_title(m: &Machine, hwnd: u32) -> String {
    state(m)
        .window
        .windows
        .get(&hwnd)
        .map(|w| w.title.clone())
        .unwrap_or_default()
}

fn get_window_text(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (hwnd, buf, cap) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let title = window_title(m, hwnd);
    if cap == 0 {
        return ret(m, 0, 3);
    }
    let units: Vec<u16> = title.encode_utf16().take(cap as usize - 1).collect();
    let n = units.len() as u32;
    if wide {
        let mut b: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        b.extend([0, 0]);
        m.mem_mut().write_bytes(buf, &b)?;
    } else {
        let mut b = crate::encode_cp1252(&String::from_utf16_lossy(&units)).0;
        b.push(0);
        m.mem_mut().write_bytes(buf, &b)?;
    }
    ret(m, n, 3)
}

/// `int GetWindowTextW(HWND, LPWSTR, int)`: characters copied (without the terminator).
fn get_window_text_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_window_text(m, true)
}

fn get_window_text_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_window_text(m, false)
}

fn get_window_text_length(m: &mut Machine) -> Result<HostRet, ExecError> {
    let n = window_title(m, m.arg(0)?).encode_utf16().count() as u32;
    ret(m, n, 1)
}

fn get_parent(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = state(m)
        .window
        .windows
        .get(&m.arg(0)?)
        .map_or(0, |w| w.parent);
    ret(m, p, 1)
}

fn set_parent(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, parent) = (m.arg(0)?, m.arg(1)?);
    let old = state_mut(m)
        .window
        .windows
        .get_mut(&hwnd)
        .map_or(0, |w| std::mem::replace(&mut w.parent, parent));
    ret(m, old, 2)
}

/// `BOOL IsChild(HWND parent, HWND)`
fn is_child(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (parent, mut h) = (m.arg(0)?, m.arg(1)?);
    let ws = &state(m).window;
    let mut found = false;
    for _ in 0..64 {
        match ws.windows.get(&h).map(|w| w.parent) {
            Some(p) if p == parent => {
                found = true;
                break;
            }
            Some(p) if p != 0 => h = p,
            _ => break,
        }
    }
    ret(m, u32::from(found), 2)
}

/// `UINT_PTR SetTimer(HWND, UINT_PTR id, UINT ms, TIMERPROC)`: timers never fire in R3.
fn set_timer(m: &mut Machine) -> Result<HostRet, ExecError> {
    let id = m.arg(1)?;
    ret(m, if id == 0 { 1 } else { id }, 4)
}

/// `SHORT GetKeyState(int vk)`: 0x8000 when down.
fn get_key_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let vk = (m.arg(0)? & 0xFF) as usize;
    state_mut(m).window.pump();
    let down = state(m).window.input.vk[vk];
    ret(m, if down { 0xFFFF_8000 } else { 0 }, 1)
}

/// `BOOL SystemParametersInfoW(UINT action, UINT, PVOID, UINT)`
fn system_parameters_info(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (action, out) = (m.arg(0)?, m.arg(2)?);
    if action == 0x30 && out != 0 {
        // SPI_GETWORKAREA
        let (w, h) = desktop(m);
        write_rect(m, out, 0, 0, w as i32, h as i32)?;
    }
    ret(m, 1, 4)
}

/// `BOOL SetKeyboardState(LPBYTE)`: 256 key bytes, high bit = down.
fn set_keyboard_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let mut keys = [0u8; 256];
    m.mem().read_bytes(p, &mut keys)?;
    let vk = &mut state_mut(m).window.input.vk;
    for (i, k) in keys.iter().enumerate() {
        vk[i] = k & 0x80 != 0;
    }
    ret(m, 1, 1)
}

/// `BOOL GetKeyboardState(PBYTE)`
fn get_keyboard_state(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    state_mut(m).window.pump();
    let keys: Vec<u8> = state(m)
        .window
        .input
        .vk
        .iter()
        .map(|&d| if d { 0x80 } else { 0 })
        .collect();
    m.mem_mut().write_bytes(p, &keys)?;
    ret(m, 1, 1)
}

/// Child windows of `parent`, in creation (handle) order.
fn children(m: &Machine, parent: u32) -> Vec<u32> {
    state(m)
        .window
        .windows
        .iter()
        .filter(|(_, w)| w.parent == parent)
        .map(|(&h, _)| h)
        .collect()
}

fn is_child_window(m: &Machine, hwnd: u32) -> bool {
    state(m)
        .window
        .windows
        .get(&hwnd)
        .is_some_and(|w| w.style & 0x4000_0000 != 0)
}

/// `HWND GetWindow(HWND, UINT cmd)`: first/last/next/prev sibling, owner, child.
fn get_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, cmd) = (m.arg(0)?, m.arg(1)?);
    let parent = state(m).window.windows.get(&hwnd).map_or(0, |w| w.parent);
    let siblings = children(m, parent);
    let pos = siblings.iter().position(|&h| h == hwnd);
    let r = match cmd {
        0 => siblings.first().copied(),                      // GW_HWNDFIRST
        1 => siblings.last().copied(),                       // GW_HWNDLAST
        2 => pos.and_then(|i| siblings.get(i + 1).copied()), // GW_HWNDNEXT
        3 => pos.and_then(|i| i.checked_sub(1)).map(|i| siblings[i]), // GW_HWNDPREV
        4 => (!is_child_window(m, hwnd)).then_some(parent),  // GW_OWNER
        5 => children(m, hwnd).first().copied(),             // GW_CHILD
        _ => None,
    };
    ret(m, r.unwrap_or(0), 2)
}

/// `HWND GetTopWindow(HWND)`: the first child (0 means the desktop, whose children are the
/// top-level windows), or NULL.
fn get_top_window(m: &mut Machine) -> Result<HostRet, ExecError> {
    let top = children(m, m.arg(0)?).first().copied().unwrap_or(0);
    ret(m, top, 1)
}

/// `DWORD GetClassLongA(HWND, int)`: `GCL_WNDPROC` (-24) and `GCL_HMODULE` (-16) come from the
/// registered class and the window; every other index (icons, cursor, style, extra) is 0.
fn get_class_long(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (hwnd, idx) = (m.arg(0)?, m.arg(1)? as i32);
    let ws = &state(m).window;
    let v = ws.windows.get(&hwnd).map_or(0, |w| match idx {
        -24 => ws.classes.get(&w.class).map_or(0, |c| c.wndproc),
        -16 => w.instance,
        _ => 0,
    });
    ret(m, v, 2)
}

/// `int GetDlgCtrlID(HWND)`
fn get_dlg_ctrl_id(m: &mut Machine) -> Result<HostRet, ExecError> {
    let id = state(m).window.windows.get(&m.arg(0)?).map_or(0, |w| w.id);
    ret(m, id, 1)
}

/// `HWND GetDlgItem(HWND parent, int id)`
fn get_dlg_item(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (parent, id) = (m.arg(0)?, m.arg(1)?);
    let h = state(m)
        .window
        .windows
        .iter()
        .find(|(_, w)| w.parent == parent && w.id == id)
        .map_or(0, |(&h, _)| h);
    ret(m, h, 2)
}

/// `DWORD GetWindowThreadProcessId(HWND, LPDWORD pid)`: every window belongs to the main
/// thread.
fn get_window_thread_process_id(m: &mut Machine) -> Result<HostRet, ExecError> {
    let pid = m.arg(1)?;
    if pid != 0 {
        m.mem_mut()
            .write_u32(pid, crate::kernel32::proc::PROCESS_ID)?;
    }
    let tid = state(m).threads.main_tid();
    ret(m, tid, 2)
}

/// Screen position of a window's client origin (positions are parent-relative).
fn screen_origin(m: &Machine, mut hwnd: u32) -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    for _ in 0..64 {
        match state(m).window.windows.get(&hwnd) {
            Some(w) => {
                x += w.x;
                y += w.y;
                if w.parent == 0 {
                    break;
                }
                hwnd = w.parent;
            }
            None => break,
        }
    }
    (x, y)
}

/// `int MapWindowPoints(HWND from, HWND to, LPPOINT, UINT n)`: the low word is the x shift,
/// the high word the y shift.
fn map_window_points(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (from, to, pts, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let (fx, fy) = if from == 0 {
        (0, 0)
    } else {
        screen_origin(m, from)
    };
    let (tx, ty) = if to == 0 {
        (0, 0)
    } else {
        screen_origin(m, to)
    };
    let (dx, dy) = (fx - tx, fy - ty);
    for i in 0..n.min(4096) {
        let p = pts + 8 * i;
        let x = m.mem().read_u32(p)? as i32 + dx;
        let y = m.mem().read_u32(p + 4)? as i32 + dy;
        m.mem_mut().write_u32(p, x as u32)?;
        m.mem_mut().write_u32(p + 4, y as u32)?;
    }
    ret(m, ((dx as u32) & 0xFFFF) | ((dy as u32) << 16), 4)
}

/// `HCURSOR GetCursor(void)`: the standard arrow.
fn get_cursor(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0x0001_0003, 0)
}

/// `LONG GetMessageTime(void)`
fn get_message_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = crate::kernel32::time::tick_ms(m);
    ret(m, t, 0)
}

/// `HWND WindowFromPoint(POINT)` (by value: two dwords): the first visible top-level window.
fn window_from_point(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = state(m)
        .window
        .windows
        .iter()
        .find(|(_, w)| w.parent == 0 && w.visible)
        .map_or(0, |(&h, _)| h);
    ret(m, h, 2)
}

/// `int DrawTextExW(HDC, LPWSTR, int, LPRECT, UINT, LPDRAWTEXTPARAMS)`: one line's height.
fn draw_text_ex(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 16, 6)
}

/// `BOOL SetCursorPos(int x, int y)` (screen coordinates): warps the tracked cursor relative to
/// the main window's client area. A warp is not movement: DirectInput sees no delta.
fn set_cursor_pos(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (x, y) = (m.arg(0)? as i32, m.arg(1)? as i32);
    let origin = state(m)
        .window
        .main
        .and_then(|h| rect_of(m, h))
        .map_or((0, 0), |(ox, oy, _, _)| (ox, oy));
    state_mut(m).window.pump();
    let input = &mut state_mut(m).window.input;
    input.mouse_x = x - origin.0;
    input.mouse_y = y - origin.1;
    ret(m, 1, 2)
}

/// `BOOL ClipCursor(const RECT*)`: a rectangle grabs the host pointer, NULL releases it.
fn clip_cursor(m: &mut Machine) -> Result<HostRet, ExecError> {
    let grab = m.arg(0)? != 0;
    let ws = &mut state_mut(m).window;
    if ws.grabbed != grab {
        ws.grabbed = grab;
        ws.backend.set_cursor_grab(grab);
    }
    ret(m, 1, 1)
}

/// `BOOL PostThreadMessageW(DWORD tid, UINT, WPARAM, LPARAM)`: queued for that thread (the
/// main thread's go to the window queue, with no window).
fn post_thread_message(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (tid, msg, wparam, lparam) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let q = Msg {
        hwnd: 0,
        msg,
        wparam,
        lparam,
    };
    let main = state(m).threads.main_tid();
    let ws = &mut state_mut(m).window;
    if tid == main {
        ws.queue.push_back(q);
    } else {
        ws.thread_queues.entry(tid).or_default().push_back(q);
    }
    ret(m, 1, 4)
}

#[cfg(test)]
mod key_char_tests {
    use super::key_char;

    fn c(vk: u32, shift: bool) -> Option<char> {
        key_char(vk, shift).and_then(char::from_u32)
    }

    #[test]
    fn oem_keys_follow_the_us_layout() {
        let table = [
            (0xBA, ';', ':'),
            (0xBB, '=', '+'),
            (0xBC, ',', '<'),
            (0xBD, '-', '_'),
            (0xBE, '.', '>'),
            (0xBF, '/', '?'),
            (0xC0, '`', '~'),
            (0xDB, '[', '{'),
            (0xDC, '\\', '|'),
            (0xDD, ']', '}'),
            (0xDE, '\'', '"'),
        ];
        for (vk, plain, shifted) in table {
            assert_eq!(c(vk, false), Some(plain), "vk {vk:#x}");
            assert_eq!(c(vk, true), Some(shifted), "vk {vk:#x} shift");
        }
    }

    #[test]
    fn digits_shift_to_symbols() {
        for (i, s) in ")!@#$%^&*(".chars().enumerate() {
            let vk = 0x30 + i as u32;
            assert_eq!(c(vk, true), Some(s));
            assert_eq!(c(vk, false), char::from_digit(i as u32, 10));
        }
    }

    #[test]
    fn numpad_types_digits_and_operators() {
        for i in 0..10 {
            assert_eq!(c(0x60 + i, false), char::from_digit(i, 10));
        }
        for (vk, ch) in [(0x6A, '*'), (0x6B, '+'), (0x6D, '-'), (0x6E, '.'), (0x6F, '/')] {
            assert_eq!(c(vk, false), Some(ch));
        }
    }

    #[test]
    fn existing_keys_unchanged() {
        assert_eq!(c(0x41, false), Some('a'));
        assert_eq!(c(0x41, true), Some('A'));
        assert_eq!(c(0x20, false), Some(' '));
        assert_eq!(c(0x0D, false), Some('\r'));
        assert_eq!(c(0x70, false), None, "F1 types nothing");
        assert_eq!(c(0x10, false), None, "Shift types nothing");
    }
}
