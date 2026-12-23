//! `--steam`: what reaches a window of ours when a pad, Steam, or a real mouse and keyboard is used,
//! and how each event is marked. Windows only.
//!
//! Raw input is registered for this window alone. The low-level hooks see the input of the whole
//! desktop, so they are only there while this window is in front, and only key numbers are written.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ptr::{null, null_mut};
use std::time::Instant;

use rs3_pad::probe::{Injected, Origin, Step, step_at};
use windows_sys::Win32::Foundation::{
    CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::Diagnostics::ToolHelp as tool;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input as input;
use windows_sys::Win32::UI::WindowsAndMessaging as win;

use super::pads::{Log, Pads, updown};

const fn step(secs: f32, open: bool, say: &'static str) -> Step {
    Step { secs, say, open }
}

/// First with the pad only listed, so that what it does to the desktop by itself is seen too.
const WITH_PAD: [Step; 12] = [
    step(
        5.0,
        false,
        "Take the Steam Controller in your hands.\nDo not press anything yet.",
    ),
    step(6.0, false, "Move your thumb around on the RIGHT trackpad."),
    step(4.0, false, "Push the D-pad up, down, left, right."),
    step(4.0, true, "Hands still. Do not touch anything."),
    step(6.0, true, "Move your thumb around on the RIGHT trackpad."),
    step(5.0, true, "Move your thumb around on the LEFT trackpad."),
    step(5.0, true, "Turn the LEFT stick in circles."),
    step(5.0, true, "Turn the RIGHT stick in circles."),
    step(
        7.0,
        true,
        "Press the four GRIP buttons on the back, one after the other.",
    ),
    step(5.0, true, "Push the D-pad up, down, left, right."),
    step(6.0, true, "Press A, B, X, Y, one after the other."),
    step(
        6.0,
        true,
        "Pull the left trigger, then the right trigger.\nThen press LB and RB.",
    ),
];

const WITH_MOUSE: [Step; 8] = [
    step(
        5.0,
        true,
        "Put the Steam Controller down.\nTake the real mouse and keyboard.",
    ),
    step(8.0, true, "Move the MOUSE around."),
    step(6.0, true, "Click the left, then the right mouse button."),
    step(6.0, true, "Turn the mouse wheel up and down."),
    step(8.0, true, "Press W, A, S, D, one after the other."),
    step(6.0, true, "Hold W down until the next text comes."),
    step(6.0, true, "Let go of all keys. Hands still."),
    step(
        10.0,
        true,
        "Move the mouse with one hand and your thumb\non the RIGHT trackpad with the other.",
    ),
];

/// One event, as Windows gave it.
struct Seen {
    at: Instant,
    what: What,
    extra: usize,
}

enum What {
    /// Raw input: the device, its own extra information, and the event.
    Raw(usize, u32, Act),
    Hook(Injected, Act),
}

enum Act {
    Move(i32, i32),
    /// The button flags of raw input, or the message of a hook.
    Button(u32),
    Wheel(i16),
    Key {
        vk: u32,
        scan: u32,
        down: bool,
    },
}

#[derive(Default)]
struct Shared {
    window: usize,
    text: String,
    front: bool,
    closed: bool,
    /// After the last step nothing is taken down any more.
    done: bool,
    hooks: Vec<usize>,
    seen: Vec<Seen>,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    SHARED.with_borrow_mut(f)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn see(what: What, extra: usize) {
    let at = Instant::now();
    shared(|s| {
        if s.front && !s.done {
            s.seen.push(Seen { at, what, extra });
        }
    });
}

/// Whether this window is the one that gets the input now.
fn in_front() -> bool {
    // SAFETY: plain call.
    let front = unsafe { win::GetForegroundWindow() };
    !front.is_null() && shared(|s| s.window) == front as usize
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == win::HC_ACTION as i32 && in_front() {
        // SAFETY: for HC_ACTION `data` points to this struct.
        let m = unsafe { *(data as *const win::MSLLHOOKSTRUCT) };
        let act = match message as u32 {
            win::WM_MOUSEMOVE => Act::Move(m.pt.x, m.pt.y),
            win::WM_MOUSEWHEEL => Act::Wheel((m.mouseData >> 16) as i16),
            other => Act::Button(other),
        };
        see(What::Hook(Injected::of_mouse(m.flags), act), m.dwExtraInfo);
    }
    // SAFETY: the event goes on unchanged.
    unsafe { win::CallNextHookEx(null_mut(), code, message, data) }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == win::HC_ACTION as i32 && in_front() {
        // SAFETY: for HC_ACTION `data` points to this struct.
        let k = unsafe { *(data as *const win::KBDLLHOOKSTRUCT) };
        let act = Act::Key {
            vk: k.vkCode,
            scan: k.scanCode,
            down: k.flags & win::LLKHF_UP == 0,
        };
        see(What::Hook(Injected::of_key(k.flags), act), k.dwExtraInfo);
    }
    // SAFETY: the event goes on unchanged.
    unsafe { win::CallNextHookEx(null_mut(), code, message, data) }
}

/// In front: the hooks are set and the pointer stays inside, so that no click of the pad lands in
/// another program. Else neither.
fn front(window: HWND, on: bool) {
    let old = shared(|s| {
        s.front = on;
        std::mem::take(&mut s.hooks)
    });
    // SAFETY: the handles are those of the hooks set below; the rectangle is a valid local.
    unsafe {
        for h in old {
            win::UnhookWindowsHookEx(h as _);
        }
        if !on {
            win::ClipCursor(null());
            return;
        }
        let mut r = RECT::default();
        if win::GetWindowRect(window, &mut r) != 0 {
            win::ClipCursor(&r);
        }
        let module = GetModuleHandleW(null());
        let hooks = [
            win::SetWindowsHookExW(win::WH_MOUSE_LL, Some(on_mouse), module, 0),
            win::SetWindowsHookExW(win::WH_KEYBOARD_LL, Some(on_key), module, 0),
        ];
        shared(|s| {
            s.hooks = hooks
                .iter()
                .filter(|h| !h.is_null())
                .map(|h| *h as usize)
                .collect()
        });
    }
}

fn raw_input(handle: LPARAM) {
    // SAFETY: a message's extra information; no preconditions.
    let extra = unsafe { win::GetMessageExtraInfo() } as usize;
    let mut raw = input::RAWINPUT::default();
    let mut size = size_of::<input::RAWINPUT>() as u32;
    // SAFETY: `raw` has room for a mouse or keyboard event, and no other kind is registered.
    let n = unsafe {
        input::GetRawInputData(
            handle as _,
            input::RID_INPUT,
            (&raw mut raw).cast(),
            &mut size,
            size_of::<input::RAWINPUTHEADER>() as u32,
        )
    };
    if n == u32::MAX || n == 0 {
        return;
    }
    let device = raw.header.hDevice as usize;
    if raw.header.dwType == input::RIM_TYPEKEYBOARD {
        // SAFETY: the type says which field is there.
        let k = unsafe { raw.data.keyboard };
        let act = Act::Key {
            vk: k.VKey.into(),
            scan: k.MakeCode.into(),
            down: u32::from(k.Flags) & win::RI_KEY_BREAK == 0,
        };
        see(What::Raw(device, k.ExtraInformation, act), extra);
    } else if raw.header.dwType == input::RIM_TYPEMOUSE {
        // SAFETY: as above.
        let (m, buttons) = unsafe { (raw.data.mouse, raw.data.mouse.Anonymous.Anonymous) };
        let own = m.ulExtraInformation;
        let flags = u32::from(buttons.usButtonFlags);
        if m.lLastX != 0 || m.lLastY != 0 || flags == 0 {
            see(What::Raw(device, own, Act::Move(m.lLastX, m.lLastY)), extra);
        }
        if flags & win::RI_MOUSE_WHEEL != 0 {
            let wheel = Act::Wheel(buttons.usButtonData as i16);
            see(What::Raw(device, own, wheel), extra);
        } else if flags != 0 {
            see(What::Raw(device, own, Act::Button(flags)), extra);
        }
    }
}

fn paint(window: HWND) {
    let mut text: Vec<u16> = shared(|s| s.text.encode_utf16().collect());
    // SAFETY: all handles are made and freed here; the text's length is passed with it.
    unsafe {
        let mut ps = gdi::PAINTSTRUCT::default();
        let dc = gdi::BeginPaint(window, &mut ps);
        let mut all = RECT::default();
        win::GetClientRect(window, &mut all);
        gdi::FillRect(dc, &all, gdi::GetStockObject(gdi::WHITE_BRUSH) as _);
        let size = all.bottom / 13;
        let face = wide("Segoe UI");
        let font = gdi::CreateFontW(size, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, face.as_ptr());
        let old = gdi::SelectObject(dc, font as _);
        let mut inside = RECT {
            left: size,
            top: size,
            right: all.right - size,
            bottom: all.bottom,
        };
        let how = gdi::DT_CENTER | gdi::DT_WORDBREAK | gdi::DT_NOPREFIX;
        // An empty text has no address, and Windows reads it all the same.
        if !text.is_empty() {
            gdi::DrawTextW(dc, text.as_mut_ptr(), text.len() as i32, &mut inside, how);
        }
        gdi::SelectObject(dc, old);
        gdi::DeleteObject(font as _);
        gdi::EndPaint(window, &ps);
    }
}

unsafe extern "system" fn on_message(window: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        win::WM_ACTIVATE => front(window, w & 0xFFFF != 0),
        win::WM_INPUT => raw_input(l),
        win::WM_PAINT => {
            paint(window);
            return 0;
        }
        win::WM_CLOSE => {
            shared(|s| s.closed = true);
            return 0;
        }
        // Alt or F10 alone would wait for a menu, and the probe with it.
        win::WM_SYSCOMMAND if w as u32 & 0xFFF0 == win::SC_KEYMENU => return 0,
        _ => {}
    }
    // SAFETY: the message as it came.
    unsafe { win::DefWindowProcW(window, m, w, l) }
}

fn device_path(handle: usize) -> String {
    let mut len = 0;
    // SAFETY: the first call asks for the length, the second fills a buffer of that length.
    unsafe {
        input::GetRawInputDeviceInfoW(handle as _, input::RIDI_DEVICENAME, null_mut(), &mut len);
        let mut name = vec![0u16; len as usize];
        let p = name.as_mut_ptr().cast();
        input::GetRawInputDeviceInfoW(handle as _, input::RIDI_DEVICENAME, p, &mut len);
        String::from_utf16_lossy(&name)
            .trim_end_matches('\0')
            .to_string()
    }
}

fn steam_runs() -> bool {
    let mut found = false;
    // SAFETY: `e` has its size set, as the calls ask for; the snapshot is closed.
    unsafe {
        let all = tool::CreateToolhelp32Snapshot(tool::TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut e = tool::PROCESSENTRY32W {
            dwSize: size_of::<tool::PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = tool::Process32FirstW(all, &mut e);
        while more != 0 && !found {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            found = String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("steam.exe");
            more = tool::Process32NextW(all, &mut e);
        }
        CloseHandle(all);
    }
    found
}

/// Whether Steam runs and is in this program, and the mice, keyboards and pads that Windows has.
pub fn describe(log: &mut Log) {
    log.line(&format!("Steam is running: {}", steam_runs()));
    // SAFETY: plain query by name.
    let overlay =
        unsafe { !GetModuleHandleW(wide("GameOverlayRenderer64.dll").as_ptr()).is_null() };
    log.line(&format!("Steam's overlay is in this program: {overlay}"));
    let one = size_of::<input::RAWINPUTDEVICELIST>() as u32;
    let mut n = 0;
    // SAFETY: the first call asks for the number, the second fills a list of that length.
    let list = unsafe {
        input::GetRawInputDeviceList(null_mut(), &mut n, one);
        let mut list = vec![input::RAWINPUTDEVICELIST::default(); n as usize];
        let got = input::GetRawInputDeviceList(list.as_mut_ptr(), &mut n, one);
        list.truncate(if got == u32::MAX { 0 } else { got as usize });
        list
    };
    log.line(&format!("Windows lists {} input devices", list.len()));
    for d in list {
        let kind = match d.dwType {
            input::RIM_TYPEMOUSE => "mouse",
            input::RIM_TYPEKEYBOARD => "keyboard",
            _ => "other",
        };
        let handle = d.hDevice as usize;
        log.line(&format!("  {kind} {handle:#x} {}", device_path(handle)));
    }
}

fn open_window() -> Result<HWND, String> {
    let class = wide("pads-probe");
    let title = wide("Pads probe");
    // SAFETY: the class and its strings live through both calls; the rectangle is a valid local.
    let window = unsafe {
        let module = GetModuleHandleW(null());
        let c = win::WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            hCursor: win::LoadCursorW(null_mut(), win::IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        win::RegisterClassW(&c);
        let (w, h) = (
            win::GetSystemMetrics(win::SM_CXSCREEN),
            win::GetSystemMetrics(win::SM_CYSCREEN),
        );
        win::CreateWindowExW(
            win::WS_EX_TOPMOST | win::WS_EX_APPWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            win::WS_POPUP | win::WS_BORDER,
            w / 6,
            h / 6,
            w * 2 / 3,
            h * 2 / 3,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    if window.is_null() {
        return Err(format!("no window: {}", std::io::Error::last_os_error()));
    }
    shared(|s| s.window = window as usize);
    // Usage page 1: 2 is a mouse, 6 a keyboard. Without RIDEV_INPUTSINK they come to this window
    // only while it is in front.
    let devices = [2, 6].map(|usage| input::RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: usage,
        dwFlags: 0,
        hwndTarget: window,
    });
    // SAFETY: two valid entries; the window is ours.
    unsafe {
        let one = size_of::<input::RAWINPUTDEVICE>() as u32;
        if input::RegisterRawInputDevices(devices.as_ptr(), 2, one) == 0 {
            return Err(format!("no raw input: {}", std::io::Error::last_os_error()));
        }
        win::ShowWindow(window, win::SW_SHOW);
        win::SetForegroundWindow(window);
    }
    Ok(window)
}

/// Handles the window's messages, or waits 2 ms for one.
fn pump() {
    // SAFETY: `m` is a valid out pointer.
    unsafe {
        win::MsgWaitForMultipleObjectsEx(0, null(), 2, win::QS_ALLINPUT, win::MWMO_INPUTAVAILABLE);
        let mut m = win::MSG::default();
        while win::PeekMessageW(&mut m, null_mut(), 0, 0, win::PM_REMOVE) != 0 {
            win::DispatchMessageW(&m);
        }
    }
}

fn show(window: HWND, text: String) {
    if shared(|s| std::mem::replace(&mut s.text, text.clone()) != text) {
        // SAFETY: our window.
        unsafe { gdi::InvalidateRect(window, null(), 0) };
    }
}

/// What was seen, by step: who made it and how often.
#[derive(Default)]
struct Tally {
    paths: HashMap<usize, String>,
    counts: BTreeMap<(usize, String), u32>,
}

impl Tally {
    /// Writes the event down and counts it.
    fn add(&mut self, step: usize, e: Seen, now: f32, log: &mut Log) {
        let (act, who) = match e.what {
            What::Raw(device, own, act) => {
                let path = self.paths.entry(device).or_insert_with(|| {
                    let path = if device == 0 {
                        String::new()
                    } else {
                        device_path(device)
                    };
                    log.line_at(now, &format!("device {device:#x} is {path:?}"));
                    path
                });
                let origin = Origin::of(device, path).label();
                (
                    act,
                    format!("raw input, {origin}, device {device:#x}, extra {own:#x}"),
                )
            }
            What::Hook(injected, act) => (act, format!("hook, injected {injected:?}")),
        };
        let who = format!("{who}, message extra {:#x}", e.extra);
        let (kind, detail) = match act {
            Act::Move(x, y) => ("move", format!("{x},{y}")),
            Act::Button(b) => ("button", format!("{b:#x}")),
            Act::Wheel(d) => ("wheel", d.to_string()),
            Act::Key { vk, scan, down } => (
                "key",
                format!("{vk:#04x} scan {scan:#04x} {}", updown(down)),
            ),
        };
        log.line_at(now, &format!("{kind} {detail}: {who}"));
        *self
            .counts
            .entry((step, format!("{kind}: {who}")))
            .or_default() += 1;
    }
}

/// The `--steam` probe: the steps share `secs` seconds, counted only while the window is in front.
pub fn run(secs: f32, real: bool, name: &str) {
    let steps: &[Step] = if real { &WITH_MOUSE } else { &WITH_PAD };
    // Beside the program, one file a run.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name(format!("{name}-{stamp}.log"));
    let file = match std::fs::File::create(&path) {
        Ok(f) => f,
        Err(e) => return println!("{} cannot be written: {e}", path.display()),
    };
    println!("The log is {}", path.display());
    let mut log = Log::new(Box::new(std::io::BufWriter::new(file)));
    if let Err(e) = steps_with_window(secs, steps, &mut log) {
        println!("{e}");
        log.line(&e);
    }
    log.flush();
}

fn steps_with_window(secs: f32, steps: &[Step], log: &mut Log) -> Result<(), String> {
    describe(log);
    let mut pads = Pads::start(log, true)?;
    let window = open_window()?;
    let scale = steps.iter().map(|s| s.secs).sum::<f32>() / secs.max(1.0);
    let begin = log.now();
    let (mut t, mut last, mut at) = (0.0, begin, usize::MAX);
    let mut flushed = begin;
    let mut tally = Tally::default();
    let mut was_front = None;
    loop {
        pump();
        pads.poll(log);
        let now = log.now();
        let (seen, front, closed) = shared(|s| (std::mem::take(&mut s.seen), s.front, s.closed));
        for e in seen {
            let ago = e.at.elapsed().as_secs_f32();
            tally.add(at, e, now - ago, log);
        }
        if was_front.replace(front) != Some(front) {
            log.line(&format!("window in front: {front}"));
        }
        // What is in the log stays there if the program is ended from outside.
        if now - flushed >= 1.0 {
            flushed = now;
            log.flush();
        }
        if front {
            t += (now - last) * scale;
        }
        last = now;
        // Nobody there: it ends all the same.
        if closed || now - begin > secs * 2.0 + 60.0 {
            log.line("stopped before the last step");
            break;
        }
        let Some((i, left)) = step_at(steps, t) else {
            break;
        };
        if i != at {
            at = i;
            log.line(&format!(
                "STEP {}: {}",
                i + 1,
                steps[i].say.replace('\n', " ")
            ));
            if steps[i].open {
                pads.open_all(log);
            }
        }
        show(
            window,
            if front {
                format!(
                    "Step {} of {}\n\n{}\n\n{:.0}",
                    i + 1,
                    steps.len(),
                    steps[i].say,
                    (left / scale).ceil()
                )
            } else {
                "This window is not in front.\n\nClick on it once with the mouse to go on.".into()
            },
        );
    }
    shared(|s| s.done = true);
    log.line("SUMMARY: events by step (0: before the first) and by who made them");
    for ((step, what), n) in &tally.counts {
        log.line(&format!("step {}: {n} x {what}", step.wrapping_add(1)));
    }
    log.flush();
    show(
        window,
        "Done. Thank you!\n\nThis window closes by itself.".into(),
    );
    let end = log.now() + 4.0;
    while log.now() < end {
        pump();
    }
    self::front(window, false);
    // SAFETY: our window, on its own thread.
    unsafe { win::DestroyWindow(window) };
    Ok(())
}
