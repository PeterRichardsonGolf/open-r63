//! `--steam`: what reaches a window of ours when a pad, Steam, or a real mouse and keyboard is used,
//! and how each event is marked. Windows only.
//!
//! Raw input is registered for this window alone. The low-level hooks see the input of the whole
//! desktop, so they are only there while this window is in front, and only key numbers are written.
//! They have a thread of their own: neither opening a pad nor writing the log holds them up, or
//! Windows would drop them without a word.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc;
use std::time::Instant;

use rs3_pad::probe::{
    self, Act, Injected, Origin, PadIs, Step, StepSeen, WITH_MOUSE, WITH_PAD, pad_note, step_at,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NO_MORE_FILES, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::Diagnostics::ToolHelp as tool;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input as input;
use windows_sys::Win32::UI::WindowsAndMessaging as win;

use super::pads::{Log, Pads};

/// One event, as Windows gave it.
struct Seen {
    /// Counts the raw events and those of the hooks together, in the order they came.
    number: u64,
    at: Instant,
    /// Windows' own time of the event in ms: the same clock for raw input and for the hooks.
    time: u32,
    what: What,
    extra: usize,
}

enum What {
    /// Raw input: the device, its own extra information, the event's flags, and the event.
    Raw(usize, u32, u16, Act),
    Hook(Injected, Act),
}

/// What the window's thread keeps for its messages.
#[derive(Default)]
struct Shared {
    text: String,
    closed: bool,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

/// The probe's window, for both threads.
static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// After the last step nothing is taken down any more, and the hooks go.
static DONE: AtomicBool = AtomicBool::new(false);
/// Raw events that came and could not be read.
static UNREAD: AtomicU32 = AtomicU32::new(0);
/// The next event's number, and the events that are not in the log yet.
static SEEN: Mutex<(u64, Vec<Seen>)> = Mutex::new((1, Vec::new()));

fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    SHARED.with_borrow_mut(f)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn last_error() -> std::io::Error {
    std::io::Error::last_os_error()
}

/// Whether the events are for this window now. The clock, the text, the raw events and the hooks all
/// ask this.
fn in_front() -> bool {
    // SAFETY: plain call.
    let front = unsafe { win::GetForegroundWindow() } as usize;
    front != 0 && front == WINDOW.load(SeqCst) && !DONE.load(SeqCst)
}

/// Takes the event down. Only called while [`in_front`].
fn see(what: What, extra: usize, time: u32) {
    let at = Instant::now();
    let mut seen = SEEN.lock().unwrap();
    let number = seen.0;
    seen.0 += 1;
    seen.1.push(Seen {
        number,
        at,
        time,
        what,
        extra,
    });
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == win::HC_ACTION as i32 && in_front() {
        // SAFETY: for HC_ACTION `data` points to this struct.
        let m = unsafe { *(data as *const win::MSLLHOOKSTRUCT) };
        let turned = (m.mouseData >> 16) as i16;
        let act = match message as u32 {
            win::WM_MOUSEMOVE => Act::Move(m.pt.x, m.pt.y),
            win::WM_MOUSEWHEEL => Act::Wheel(turned),
            win::WM_MOUSEHWHEEL => Act::SideWheel(turned),
            other => Act::Button(other),
        };
        let what = What::Hook(Injected::of_mouse(m.flags), act);
        see(what, m.dwExtraInfo, m.time);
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
        let what = What::Hook(Injected::of_key(k.flags), act);
        see(what, k.dwExtraInfo, k.time);
    }
    // SAFETY: the event goes on unchanged.
    unsafe { win::CallNextHookEx(null_mut(), code, message, data) }
}

/// What the hooks' thread tells the log: when, the line, and which hooks are there now (mouse, keys).
type HookNews = (Instant, String, (bool, bool));

/// The hooks' thread: they are there while the window is in front, and gone when it ends.
fn hooks(news: mpsc::Sender<HookNews>) {
    let install = |kind, call: win::HOOKPROC| {
        // SAFETY: the function lives as long as the program; 0 means every thread of the desktop.
        let hook = unsafe { win::SetWindowsHookExW(kind, call, GetModuleHandleW(null()), 0) };
        if hook.is_null() {
            return (hook, format!("FAILED: {}", last_error()));
        }
        (hook, "set".to_string())
    };
    let remove = |hook: win::HHOOK| {
        if hook.is_null() {
            return "was not there".to_string();
        }
        // SAFETY: a hook that was set above and is removed once.
        if unsafe { win::UnhookWindowsHookEx(hook) } == 0 {
            return format!("NOT removed: {}", last_error());
        }
        "removed".to_string()
    };
    let mut there: Option<[win::HHOOK; 2]> = None;
    while !DONE.load(SeqCst) || there.is_some() {
        let front = in_front();
        if front != there.is_some() {
            let (line, now) = if let Some([mouse, key]) = there.take() {
                let (mouse, key) = (remove(mouse), remove(key));
                (
                    format!("mouse hook {mouse}, key hook {key}"),
                    (false, false),
                )
            } else {
                let (mouse, m) = install(win::WH_MOUSE_LL, Some(on_mouse));
                let (key, k) = install(win::WH_KEYBOARD_LL, Some(on_key));
                there = Some([mouse, key]);
                let now = (!mouse.is_null(), !key.is_null());
                (format!("mouse hook {m}, key hook {k}"), now)
            };
            // Nobody listens any more when the run is over.
            let _ = news.send((Instant::now(), line, now));
        }
        // Windows calls the hooks while this thread looks for messages.
        pump(20);
    }
}

/// Keeps the pointer inside the window, so that no click of the pad lands in another program, or
/// lets it go.
fn hold_pointer(window: HWND, on: bool) -> String {
    let mut r = RECT::default();
    // SAFETY: the rectangle is a valid local.
    let done = unsafe {
        if on {
            win::GetWindowRect(window, &mut r) != 0 && win::ClipCursor(&r) != 0
        } else {
            win::ClipCursor(null()) != 0
        }
    };
    let what = if on { "held in the window" } else { "let go" };
    if done {
        // What Windows says now, not what was asked for.
        // SAFETY: as above.
        let known = unsafe { win::GetClipCursor(&mut r) } != 0;
        let area = if known {
            format!("{},{} to {},{}", r.left, r.top, r.right, r.bottom)
        } else {
            "unknown".into()
        };
        format!("pointer {what}, it can be in {area}")
    } else {
        format!("pointer NOT {what}: {}", last_error())
    }
}

fn raw_input(handle: LPARAM) {
    if !in_front() {
        return;
    }
    // SAFETY: about the message that is being handled; no preconditions.
    let (extra, time) = unsafe { (win::GetMessageExtraInfo(), win::GetMessageTime()) };
    let (extra, time) = (extra as usize, time as u32);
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
    let device = raw.header.hDevice as usize;
    if n == u32::MAX || n == 0 {
        UNREAD.fetch_add(1, SeqCst);
    } else if raw.header.dwType == input::RIM_TYPEKEYBOARD {
        // SAFETY: the type says which field is there.
        let k = unsafe { raw.data.keyboard };
        let act = Act::Key {
            vk: k.VKey.into(),
            scan: k.MakeCode.into(),
            down: u32::from(k.Flags) & win::RI_KEY_BREAK == 0,
        };
        let what = What::Raw(device, k.ExtraInformation, k.Flags, act);
        see(what, extra, time);
    } else if raw.header.dwType == input::RIM_TYPEMOUSE {
        // SAFETY: as above.
        let (m, b) = unsafe { (raw.data.mouse, raw.data.mouse.Anonymous.Anonymous) };
        for act in Act::of_raw_mouse(m.lLastX, m.lLastY, b.usButtonFlags, b.usButtonData) {
            let what = What::Raw(device, m.ulExtraInformation, m.usFlags, act);
            see(what, extra, time);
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

/// The device's path, or why it cannot be read.
fn device_path(handle: usize) -> Result<String, String> {
    let mut len = 0;
    // SAFETY: the first call asks for the length, the second fills a buffer of that length.
    unsafe {
        let ask = |p, len: &mut u32| {
            input::GetRawInputDeviceInfoW(handle as _, input::RIDI_DEVICENAME, p, len)
        };
        if ask(null_mut(), &mut len) == u32::MAX {
            return Err(last_error().to_string());
        }
        let mut name = vec![0u16; len as usize];
        let n = ask(name.as_mut_ptr().cast(), &mut len);
        if n == u32::MAX {
            return Err(last_error().to_string());
        }
        let name = String::from_utf16_lossy(&name);
        let name = name.trim_end_matches('\0');
        if name.is_empty() {
            return Err("it is empty".into());
        }
        Ok(name.to_string())
    }
}

/// Whether Steam runs, or why that cannot be told.
fn steam_runs() -> Result<bool, String> {
    // SAFETY: `e` has its size set, as the calls ask for; the snapshot is closed.
    unsafe {
        let all = tool::CreateToolhelp32Snapshot(tool::TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return Err(last_error().to_string());
        }
        let mut e = tool::PROCESSENTRY32W {
            dwSize: size_of::<tool::PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = tool::Process32FirstW(all, &mut e);
        let mut found = false;
        while more != 0 && !found {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            found = String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("steam.exe");
            more = tool::Process32NextW(all, &mut e);
        }
        let why = last_error();
        CloseHandle(all);
        // The list has to end by itself, or Steam may be in the rest of it.
        if !found && why.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(why.to_string());
        }
        Ok(found)
    }
}

/// Whether Steam runs and is in this program, and the mice, keyboards and pads that Windows has.
pub fn describe(log: &mut Log) {
    log.line(&match steam_runs() {
        Ok(yes) => format!("Steam is running: {yes}"),
        Err(e) => format!("Steam is running: unknown ({e})"),
    });
    // SAFETY: plain query by name.
    let overlay =
        unsafe { !GetModuleHandleW(wide("GameOverlayRenderer64.dll").as_ptr()).is_null() };
    log.line(&format!("Steam's overlay is in this program: {overlay}"));
    let one = size_of::<input::RAWINPUTDEVICELIST>() as u32;
    let mut n = 0;
    // SAFETY: the first call asks for the number, the second fills a list of that length.
    let list = unsafe {
        let mut got = input::GetRawInputDeviceList(null_mut(), &mut n, one);
        let mut list = vec![input::RAWINPUTDEVICELIST::default(); n as usize];
        if got != u32::MAX && n > 0 {
            got = input::GetRawInputDeviceList(list.as_mut_ptr(), &mut n, one);
        }
        if got == u32::MAX {
            let e = last_error();
            return log.line(&format!("Windows' input devices: unknown ({e})"));
        }
        list.truncate(got as usize);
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
        let path = device_path(handle).unwrap_or_else(|e| format!("unknown ({e})"));
        log.line(&format!("  {kind} {handle:#x} {path}"));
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
        return Err(format!("no window: {}", last_error()));
    }
    WINDOW.store(window as usize, SeqCst);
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
            return Err(format!("no raw input: {}", last_error()));
        }
        win::ShowWindow(window, win::SW_SHOW);
        win::SetForegroundWindow(window);
    }
    Ok(window)
}

/// Handles this thread's messages, or waits so many ms for one.
fn pump(wait: u32) {
    // SAFETY: `m` is a valid out pointer.
    unsafe {
        win::MsgWaitForMultipleObjectsEx(
            0,
            null(),
            wait,
            win::QS_ALLINPUT,
            win::MWMO_INPUTAVAILABLE,
        );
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

/// Writes the event down and counts it for its step.
fn count(e: Seen, paths: &mut HashMap<usize, Option<String>>, step: &mut StepSeen, log: &mut Log) {
    let at = log.at(e.at);
    let (act, who, flags) = match e.what {
        What::Raw(device, own, flags, act) => {
            step.raw.add(act);
            let path = paths.entry(device).or_insert_with(|| {
                if device == 0 {
                    return None;
                }
                let path = device_path(device);
                log.line_at(at, &format!("device {device:#x} is {path:?}"));
                path.ok()
            });
            let origin = Origin::of(device, path.as_deref()).label();
            let who = format!("raw input, {origin}, device {device:#x}, extra {own:#x}");
            (act, who, format!(", flags {flags:#x}"))
        }
        What::Hook(injected, act) => {
            step.hook.add(act);
            let who = format!("hook, injected {injected:?}");
            (act, who, String::new())
        }
    };
    let (kind, detail) = act.text();
    let who = format!("{who}, message extra {:#x}", e.extra);
    let (number, time) = (e.number, e.time);
    let line = format!("#{number} time {time} {kind} {detail}: {who}{flags}");
    log.line_at(at, &line);
    *step.who.entry(format!("{kind}: {who}")).or_default() += 1;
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
    let (send, news) = mpsc::channel();
    let hooks = std::thread::spawn(move || hooks(send));
    let scale = steps.iter().map(|s| s.secs).sum::<f32>() / secs.max(1.0);
    let begin = log.now();
    let (mut t, mut last, mut flushed) = (0.0, begin, begin);
    let mut at = None;
    let mut seen = vec![StepSeen::default(); steps.len()];
    let mut paths = HashMap::new();
    let mut hooked = (false, false);
    let mut was_front = false;
    let mut pumped = Instant::now();
    let closed = loop {
        let gap = pumped.elapsed();
        if gap.as_millis() > 200 {
            log.line(&format!(
                "GAP: {} ms between two looks at the window's messages",
                gap.as_millis()
            ));
        }
        pumped = Instant::now();
        pump(2);
        pads.poll(log);
        let front = in_front();
        let now = log.now();
        if front != was_front {
            was_front = front;
            let pointer = hold_pointer(window, front);
            log.line(&format!("window in front: {front}, {pointer}"));
        }
        let pads_now = pads.take();
        // What came belongs to the step that was on the screen, before the clock goes on.
        let i = at.unwrap_or(0);
        let step: &mut StepSeen = &mut seen[i];
        for (when, line, there) in news.try_iter() {
            log.line_at(log.at(when), &line);
            hooked = there;
        }
        if front {
            t += (now - last) * scale;
            step.front += now - last;
            step.hooked.0 |= hooked.0;
            step.hooked.1 |= hooked.1;
        }
        last = now;
        for (id, is, reports) in &pads_now {
            step.pad(*id, *is, *reports);
        }
        let events = std::mem::take(&mut SEEN.lock().unwrap().1);
        for e in events {
            count(e, &mut paths, step, log);
        }
        let unread = UNREAD.swap(0, SeqCst);
        if unread > 0 {
            step.unread += unread;
            log.line(&format!("{unread} raw event(s) could not be read"));
        }
        // What is in the log stays there if the program is ended from outside.
        if now - flushed >= 1.0 {
            flushed = now;
            log.flush();
        }
        let closed = shared(|s| s.closed);
        // Nobody there: it ends all the same.
        if closed || now - begin > secs * 2.0 + 60.0 {
            log.line(if closed {
                "stopped early: the window was closed"
            } else {
                "stopped early: the time is up"
            });
            break closed;
        }
        let Some((i, left)) = step_at(steps, t) else {
            break false;
        };
        if at != Some(i) {
            at = Some(i);
            seen[i].reached = true;
            if steps[i].open {
                pads.open_all(log);
            }
            let is: Vec<PadIs> = pads.take().iter().map(|p| p.1).collect();
            log.line(&format!(
                "STEP {} ({}): {}",
                i + 1,
                pad_note(steps[i].open, &is),
                steps[i].say.replace('\n', " ")
            ));
        }
        let text = if front {
            format!(
                "Step {} of {}\n\n{}\n\n{:.0}",
                i + 1,
                steps.len(),
                steps[i].say,
                (left / scale).ceil()
            )
        } else {
            "This window is not in front.\n\nClick on it once with the mouse to go on.".into()
        };
        show(window, format!("{text}\n\nAlt+F4 stops early."));
    };
    DONE.store(true, SeqCst);
    let pointer = hold_pointer(window, false);
    log.line(&pointer);
    if hooks.join().is_err() {
        log.line("the hooks' thread ended with an error");
    }
    for (when, line, _) in news.try_iter() {
        log.line_at(log.at(when), &line);
    }
    log.line("SUMMARY");
    for line in probe::summary(steps, &seen) {
        log.line(&line);
    }
    log.flush();
    let text = if closed {
        "Stopped."
    } else {
        "Done. Thank you!"
    };
    show(window, format!("{text}\n\nThis window closes by itself."));
    let end = log.now() + 4.0;
    while log.now() < end {
        pump(2);
    }
    // SAFETY: our window, on its own thread.
    unsafe { win::DestroyWindow(window) };
    Ok(())
}
