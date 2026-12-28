//! Windows and messages over the headless backend, plus the COM object helper.

mod common;

use win_api::testing::{guest_wstr, scratch, stdcall};
use win_api::window::{Fate, HeadlessBackend, HostEvent, WindowKeys};
use x86_jit::{ExecError, HostRet, Machine};

const WM_CREATE: u32 = 0x01;
const WM_DESTROY: u32 = 0x02;
const WM_SIZE: u32 = 0x05;
const WM_CLOSE: u32 = 0x10;
const WM_NCCREATE: u32 = 0x81;
const WM_KEYDOWN: u32 = 0x100;
const WM_CHAR: u32 = 0x102;
const WM_MOUSEMOVE: u32 = 0x200;
const PM_REMOVE: u32 = 1;

fn u32c(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "user32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Messages a recording window procedure received: (hwnd, msg, wparam, lparam).
type Log = Vec<(u32, u32, u32, u32)>;

/// `LRESULT CALLBACK WndProc(HWND, UINT, WPARAM, LPARAM)` that records each message.
/// Answers TRUE to WM_NCCREATE (creation proceeds) and 0 otherwise.
fn recording_wndproc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let msg = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    m.ext_mut::<Log>().expect("log installed").push(msg);
    m.set_eax(u32::from(msg.1 == WM_NCCREATE));
    Ok(HostRet::RetN(16))
}

/// A machine with the headless 800x600 backend and a registered class "RS3Test".
fn setup() -> (common::Dirs, Machine, u32) {
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(800, 600)));
    m.set_ext::<Log>(Vec::new());
    let wndproc = m.register_host("test.dll", "WndProc", recording_wndproc);
    let class = guest_wstr(&mut m, "RS3Test");
    // WNDCLASSEXW: cbSize, style, lpfnWndProc, cbClsExtra, cbWndExtra, hInstance, hIcon,
    // hCursor, hbrBackground, lpszMenuName, lpszClassName, hIconSm.
    let mut wc = [0u32; 12];
    wc[0] = 48;
    wc[2] = wndproc;
    wc[10] = class;
    let bytes: Vec<u8> = wc.iter().flat_map(|v| v.to_le_bytes()).collect();
    let pwc = scratch(&mut m, &bytes);
    assert_ne!(u32c(&mut m, "RegisterClassExW", &[pwc]), 0, "atom");
    (d, m, class)
}

fn create(m: &mut Machine, class: u32) -> u32 {
    let title = guest_wstr(m, "Raven Shield");
    let hwnd = u32c(
        m,
        "CreateWindowExW",
        &[
            0,
            class,
            title,
            0x10CF_0000,
            0,
            0,
            800,
            600,
            0,
            0,
            0x40_0000,
            0,
        ],
    );
    assert_ne!(hwnd, 0);
    hwnd
}

fn log(m: &Machine) -> Log {
    m.ext::<Log>().unwrap().clone()
}

fn peek(m: &mut Machine) -> Option<(u32, u32, u32, u32)> {
    let msg = scratch(m, &[0u8; 28]);
    if u32c(m, "PeekMessageW", &[msg, 0, 0, 0, PM_REMOVE]) == 0 {
        return None;
    }
    let r = |o| m.mem().read_u32(msg + o).unwrap();
    Some((r(0), r(4), r(8), r(12)))
}

#[test]
fn register_create_show_sends_wm_create_and_size() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    let msgs: Vec<u32> = log(&m).iter().map(|l| l.1).collect();
    let nc = msgs
        .iter()
        .position(|&x| x == WM_NCCREATE)
        .expect("WM_NCCREATE");
    let cr = msgs
        .iter()
        .position(|&x| x == WM_CREATE)
        .expect("WM_CREATE");
    assert!(nc < cr);
    u32c(&mut m, "ShowWindow", &[hwnd, 1]);
    let size = log(&m)
        .into_iter()
        .rfind(|l| l.1 == WM_SIZE)
        .expect("WM_SIZE after ShowWindow");
    assert_eq!(size.3, (600 << 16) | 800);
    let rect = scratch(&mut m, &[0u8; 16]);
    assert_eq!(u32c(&mut m, "GetClientRect", &[hwnd, rect]), 1);
    let r: Vec<u32> = (0..4)
        .map(|i| m.mem().read_u32(rect + 4 * i).unwrap())
        .collect();
    assert_eq!(r, [0, 0, 800, 600]);
}

#[test]
fn peek_get_dispatch_round_trip() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    win_api::window::push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: true,
        },
    );
    let msg = scratch(&mut m, &[0u8; 28]);
    assert_eq!(u32c(&mut m, "PeekMessageW", &[msg, 0, 0, 0, PM_REMOVE]), 1);
    assert_eq!(m.mem().read_u32(msg).unwrap(), hwnd);
    assert_eq!(m.mem().read_u32(msg + 4).unwrap(), WM_KEYDOWN);
    assert_eq!(m.mem().read_u32(msg + 8).unwrap(), 0x41);
    u32c(&mut m, "TranslateMessage", &[msg]);
    u32c(&mut m, "DispatchMessageW", &[msg]);
    assert!(log(&m).iter().any(|l| l.1 == WM_KEYDOWN && l.2 == 0x41));
    let ch = peek(&mut m).expect("WM_CHAR queued by TranslateMessage");
    assert_eq!((ch.1, ch.2), (WM_CHAR, u32::from(b'a')));
    assert_eq!(peek(&mut m), None, "queue empty");
    u32c(&mut m, "PostQuitMessage", &[7]);
    assert_eq!(
        u32c(&mut m, "GetMessageW", &[msg, 0, 0, 0]),
        0,
        "WM_QUIT ends the loop"
    );
    assert_eq!(m.mem().read_u32(msg + 8).unwrap(), 7, "exit code in wParam");
}

#[test]
fn mouse_messages_carry_client_coords() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::push_event(&mut m, HostEvent::MouseMove { x: 100, y: 50 });
    let mv = peek(&mut m).expect("mouse move");
    assert_eq!((mv.1, mv.3), (WM_MOUSEMOVE, (50 << 16) | 100));
    let pt = scratch(&mut m, &[0u8; 8]);
    assert_eq!(u32c(&mut m, "GetCursorPos", &[pt]), 1);
    assert_eq!(
        (
            m.mem().read_u32(pt).unwrap(),
            m.mem().read_u32(pt + 4).unwrap()
        ),
        (100, 50)
    );
}

/// The side buttons (4 and 5) are `WM_XBUTTONDOWN`/`UP` with the button in the high word of
/// wParam and `MK_XBUTTON1`/`2` among the key flags; they are not the middle button.
#[test]
fn side_buttons_are_xbutton_messages() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let btn = |m: &mut Machine, button, down| {
        win_api::window::push_event(m, HostEvent::MouseButton { button, down });
        let r = peek(m).expect("a mouse message");
        if button >= 3 {
            // The game reads them as the keys 5 and 6.
            let k = peek(m).expect("a key message");
            let vk = u32::from(button) + 2;
            assert_eq!((k.1, k.2), (if down { 0x100 } else { 0x101 }, vk));
            assert_eq!(u32c(m, "GetKeyState", &[vk]) & 0x8000 != 0, down);
        }
        (r.1, r.2)
    };
    // 0 left, 1 right, 2 middle, 3 and 4 the side buttons.
    assert_eq!(btn(&mut m, 3, true), (0x20B, (1 << 16) | 0x20));
    assert_eq!(btn(&mut m, 3, false), (0x20C, 1 << 16));
    assert_eq!(btn(&mut m, 4, true), (0x20B, (2 << 16) | 0x40));
    assert_eq!(btn(&mut m, 4, false), (0x20C, 2 << 16));
    // Held together with the left button: both flags show.
    btn(&mut m, 0, true);
    assert_eq!(btn(&mut m, 3, true), (0x20B, (1 << 16) | 0x21));
    // The middle button is still its own.
    assert_eq!(btn(&mut m, 2, true), (0x207, 0x21 | 0x10));
}

#[test]
fn close_becomes_wm_close_then_destroy() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    win_api::window::push_event(&mut m, HostEvent::Close);
    let c = peek(&mut m).expect("WM_CLOSE");
    assert_eq!((c.0, c.1), (hwnd, WM_CLOSE));
    assert_eq!(u32c(&mut m, "DefWindowProcW", &[hwnd, WM_CLOSE, 0, 0]), 0);
    assert!(log(&m).iter().any(|l| l.1 == WM_DESTROY));
    assert_eq!(u32c(&mut m, "IsWindow", &[hwnd]), 0, "destroyed");
}

/// The game's movies end at any key and look at nothing else, so a window that is to be closed looks
/// like a key that no keyboard has, until the message is taken.
#[test]
fn a_wish_to_close_ends_a_movie_as_a_key_does() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let call = |m: &mut Machine, dll: &str, name: &str, args: &[u32]| {
        assert_eq!(stdcall(m, dll, name, args).unwrap(), 0, "{name}");
    };
    let out = scratch(&mut m, &[0u8; 4]);
    call(&mut m, "dinput8.dll", "DirectInput8Create", &[0x40_0000, 0x0800, 0, out, 0]);
    let di = m.mem().read_u32(out).unwrap();
    // GUID_SysKeyboard
    let id: Vec<u8> = [0x6F1D_2B61u32, 0x11CF_D5A0, 0x4544_C7BF, 0x5453].iter().flat_map(|w| w.to_le_bytes()).collect();
    let id = scratch(&mut m, &id);
    call(&mut m, "com:IDirectInput8", "CreateDevice", &[di, id, out, 0]);
    let keyboard = m.mem().read_u32(out).unwrap();
    call(&mut m, "com:IDirectInputDevice8", "Acquire", &[keyboard]);
    let keys = scratch(&mut m, &[0u8; 256]);
    // The numbers of the keys that are down.
    let down = |m: &mut Machine| -> Vec<u32> {
        call(m, "com:IDirectInputDevice8", "GetDeviceState", &[keyboard, 256, keys]);
        (0..256).filter(|i| m.mem().read_u8(keys + i).unwrap() & 0x80 != 0).collect()
    };
    while peek(&mut m).is_some() {}
    assert_eq!(down(&mut m), []);
    win_api::window::push_event(&mut m, HostEvent::Close);
    for _ in 0..3 {
        assert_eq!(down(&mut m), [0], "each movie looks for itself");
    }
    assert_eq!(peek(&mut m).expect("the message is still there").1, WM_CLOSE);
    assert_eq!(down(&mut m), []);
}

#[test]
fn wndproc_exception_stays_inside_dispatch() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    // A window procedure that faults: xor eax,eax; mov eax,[eax]; ret 16.
    let faulty = scratch(&mut m, &[0x31, 0xC0, 0x8B, 0x00, 0xC2, 0x10, 0x00]);
    u32c(&mut m, "SetWindowLongW", &[hwnd, (-4i32) as u32, faulty]);
    win_api::window::push_event(&mut m, HostEvent::MouseMove { x: 1, y: 1 });
    let msg = scratch(&mut m, &[0u8; 28]);
    assert_eq!(u32c(&mut m, "PeekMessageW", &[msg, 0, 0, 0, PM_REMOVE]), 1);
    assert_eq!(
        u32c(&mut m, "DispatchMessageW", &[msg]),
        0,
        "fault contained"
    );
    win_api::window::push_event(&mut m, HostEvent::MouseMove { x: 2, y: 2 });
    assert!(peek(&mut m).is_some(), "the message loop still works");
}

#[test]
fn window_long_round_trips() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    assert_eq!(
        u32c(&mut m, "SetWindowLongW", &[hwnd, (-21i32) as u32, 0x1234]),
        0
    );
    assert_eq!(
        u32c(&mut m, "GetWindowLongW", &[hwnd, (-21i32) as u32]),
        0x1234
    );
    assert_eq!(
        u32c(&mut m, "GetWindowLongW", &[hwnd, (-16i32) as u32]),
        0x10CF_0000,
        "style"
    );
}

/// `HRESULT STDMETHODCALLTYPE Twice(this, x)`: returns 2*x and records `this`.
fn twice(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (this, x) = (m.arg(0)?, m.arg(1)?);
    m.set_ext::<u32>(this);
    m.set_eax(2 * x);
    Ok(HostRet::RetN(8))
}

#[test]
fn com_object_vtable_calls_reach_host() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let obj = win_api::com::new_object(
        &mut m,
        "ITest",
        &[
            ("QueryInterface", Some(win_api::com::no_interface)),
            ("AddRef", Some(win_api::com::add_ref)),
            ("Release", Some(win_api::com::release)),
            ("Twice", Some(twice)),
        ],
        16,
    )
    .unwrap();
    assert_ne!(win_api::com::object_data(obj), 0);
    // push 21; push obj; mov eax, obj; mov eax, [eax]; call [eax+12]; ret
    let mut code = vec![0x6A, 21, 0x68];
    code.extend(obj.to_le_bytes());
    code.push(0xB8);
    code.extend(obj.to_le_bytes());
    code.extend([0x8B, 0x00, 0xFF, 0x50, 0x0C, 0xC3]);
    let stub = scratch(&mut m, &code);
    assert_eq!(m.call(stub, &[]), Ok(42));
    assert_eq!(m.ext::<u32>(), Some(&obj), "this passed through");
    // AddRef/Release through the vtable: refcount starts at 1.
    let call_slot = |m: &mut Machine, slot: u8| {
        let mut c = vec![0x68];
        c.extend(obj.to_le_bytes());
        c.push(0xB8);
        c.extend(obj.to_le_bytes());
        c.extend([0x8B, 0x00, 0xFF, 0x50, slot, 0xC3]);
        let s = scratch(m, &c);
        m.call(s, &[]).unwrap()
    };
    assert_eq!(call_slot(&mut m, 4), 2, "AddRef");
    assert_eq!(call_slot(&mut m, 8), 1, "Release");
    assert_eq!(call_slot(&mut m, 8), 0, "Release to zero frees");
}

#[test]
fn get_class_info_reports_registered_classes() {
    let (_d, mut m, class) = setup();
    let wc = scratch(&mut m, &[0u8; 48]);
    let atom = u32c(&mut m, "GetClassInfoExW", &[0, class, wc]);
    assert_ne!(atom, 0);
    assert_ne!(m.mem().read_u32(wc + 8).unwrap(), 0, "lpfnWndProc");
    let other = guest_wstr(&mut m, "NoSuchClass");
    assert_eq!(u32c(&mut m, "GetClassInfoExW", &[0, other, wc]), 0);
    assert_eq!(win_api::last_error(&m), 1411, "ERROR_CLASS_DOES_NOT_EXIST");
}

#[test]
fn system_control_classes_exist() {
    let (_d, mut m, _) = setup();
    let wc = scratch(&mut m, &[0u8; 48]);
    for name in [
        "BUTTON",
        "Edit",
        "ListBox",
        "ComboBox",
        "Static",
        "SysListView32",
        "RICHEDIT",
    ] {
        let p = guest_wstr(&mut m, name);
        assert_ne!(u32c(&mut m, "GetClassInfoExW", &[0, p, wc]), 0, "{name}");
        assert_ne!(
            m.mem().read_u32(wc + 8).unwrap(),
            0,
            "{name} has a window procedure"
        );
    }
}

#[test]
fn window_messages_props_text_and_key_state() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    let a = guest_wstr(&mut m, "RS3_Message");
    let b = guest_wstr(&mut m, "rs3_message");
    let id = u32c(&mut m, "RegisterWindowMessageW", &[a]);
    assert!(id >= 0xC000);
    assert_eq!(
        u32c(&mut m, "RegisterWindowMessageW", &[b]),
        id,
        "case-insensitive, stable"
    );

    let prop = guest_wstr(&mut m, "IsBrowser");
    assert_eq!(u32c(&mut m, "SetPropW", &[hwnd, prop, 1]), 1);
    assert_eq!(u32c(&mut m, "GetPropW", &[hwnd, prop]), 1);
    assert_eq!(u32c(&mut m, "RemovePropW", &[hwnd, prop]), 1);
    assert_eq!(u32c(&mut m, "GetPropW", &[hwnd, prop]), 0);

    let buf = scratch(&mut m, &[0u8; 64]);
    assert_eq!(u32c(&mut m, "GetWindowTextW", &[hwnd, buf, 32]), 12);
    assert_eq!(u32c(&mut m, "GetWindowTextLengthW", &[hwnd]), 12);

    assert_eq!(u32c(&mut m, "SetTimer", &[hwnd, 7, 100, 0]), 7);
    assert_eq!(u32c(&mut m, "KillTimer", &[hwnd, 7]), 1);

    win_api::window::push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x10,
            scan: 0x2A,
            down: true,
        },
    );
    peek(&mut m);
    assert_eq!(
        u32c(&mut m, "GetKeyState", &[0x10]) & 0x8000,
        0x8000,
        "shift down"
    );
    assert_eq!(u32c(&mut m, "GetKeyState", &[0x41]) & 0x8000, 0);
    let rect = scratch(&mut m, &[0u8; 16]);
    assert_eq!(
        u32c(&mut m, "SystemParametersInfoW", &[0x30, 0, rect, 0]),
        1,
        "SPI_GETWORKAREA"
    );
    assert_eq!(m.mem().read_u32(rect + 8).unwrap(), 1920);
    assert_eq!(u32c(&mut m, "GetParent", &[hwnd]), 0);
    let menu = u32c(&mut m, "CreatePopupMenu", &[]);
    assert_ne!(menu, 0);
    assert_eq!(u32c(&mut m, "DestroyMenu", &[menu]), 1);
}

#[test]
fn keyboard_state_arrays_round_trip() {
    let (_d, mut m, _) = setup();
    let mut keys = [0u8; 256];
    keys[0x41] = 0x80;
    let p = scratch(&mut m, &keys);
    assert_eq!(u32c(&mut m, "SetKeyboardState", &[p]), 1);
    assert_eq!(u32c(&mut m, "GetKeyState", &[0x41]) & 0x8000, 0x8000);
    let out = scratch(&mut m, &[0u8; 256]);
    assert_eq!(u32c(&mut m, "GetKeyboardState", &[out]), 1);
    assert_eq!(m.mem().read_u8(out + 0x41).unwrap(), 0x80);
    assert_eq!(m.mem().read_u8(out + 0x42).unwrap(), 0);
}

#[test]
fn window_tree_threads_and_point_mapping() {
    let (_d, mut m, class) = setup();
    let top = create(&mut m, class);
    let title = guest_wstr(&mut m, "child");
    // WS_CHILD | WS_VISIBLE at (10, 20) in `top`, control id 42.
    let child = u32c(
        &mut m,
        "CreateWindowExW",
        &[
            0,
            class,
            title,
            0x5000_0000,
            10,
            20,
            100,
            50,
            top,
            42,
            0x40_0000,
            0,
        ],
    );
    assert_ne!(child, 0);
    assert_eq!(u32c(&mut m, "GetWindow", &[top, 5]), child, "GW_CHILD");
    assert_eq!(
        u32c(&mut m, "GetWindow", &[child, 4]),
        0,
        "GW_OWNER of a child"
    );
    assert_eq!(
        u32c(&mut m, "GetWindow", &[child, 2]),
        0,
        "GW_HWNDNEXT: no sibling"
    );
    assert_eq!(u32c(&mut m, "GetDlgCtrlID", &[child]), 42);
    assert_eq!(u32c(&mut m, "GetDlgItem", &[top, 42]), child);

    let pid = scratch(&mut m, &[0u8; 4]);
    let tid = u32c(&mut m, "GetWindowThreadProcessId", &[top, pid]);
    assert_eq!(
        tid,
        stdcall(&mut m, "kernel32.dll", "GetCurrentThreadId", &[]).unwrap()
    );
    assert_eq!(
        m.mem().read_u32(pid).unwrap(),
        stdcall(&mut m, "kernel32.dll", "GetCurrentProcessId", &[]).unwrap()
    );

    // MapWindowPoints(child, NULL, pt, 1): child-client to screen.
    let pt = scratch(&mut m, &[1, 0, 0, 0, 2, 0, 0, 0]);
    u32c(&mut m, "MapWindowPoints", &[child, 0, pt, 1]);
    assert_eq!(m.mem().read_u32(pt).unwrap(), 11);
    assert_eq!(m.mem().read_u32(pt + 4).unwrap(), 22);
    assert_eq!(u32c(&mut m, "BringWindowToTop", &[top]), 1);
    assert_ne!(u32c(&mut m, "GetCursor", &[]), 0);
}

#[test]
fn showing_a_top_level_window_activates_it() {
    let (_d, mut m, class) = setup();
    // Created hidden, then shown: activation happens at ShowWindow.
    let title = guest_wstr(&mut m, "hidden");
    let hidden = |m: &mut Machine| {
        u32c(
            m,
            "CreateWindowExW",
            &[
                0,
                class,
                title,
                0x00CF_0000,
                0,
                0,
                640,
                480,
                0,
                0,
                0x40_0000,
                0,
            ],
        )
    };
    let hwnd = hidden(&mut m);
    m.ext_mut::<Log>().unwrap().clear();
    u32c(&mut m, "ShowWindow", &[hwnd, 5]); // SW_SHOW
    let msgs: Vec<(u32, u32)> = log(&m).iter().map(|&(_, msg, wp, _)| (msg, wp)).collect();
    let pos = |msg: u32| msgs.iter().position(|&(x, _)| x == msg);
    let (app, act, focus) = (
        pos(0x1C).expect("WM_ACTIVATEAPP"),
        pos(0x06).expect("WM_ACTIVATE"),
        pos(0x07).expect("WM_SETFOCUS"),
    );
    assert!(app < act && act < focus, "{msgs:x?}");
    assert_eq!(msgs[act].1, 1, "WA_ACTIVE");
    assert_eq!(u32c(&mut m, "GetActiveWindow", &[]), hwnd);
    assert_eq!(u32c(&mut m, "GetFocus", &[]), hwnd);

    // SW_SHOWNA shows without activating.
    let other = hidden(&mut m);
    m.ext_mut::<Log>().unwrap().clear();
    u32c(&mut m, "ShowWindow", &[other, 8]);
    assert!(
        !log(&m).iter().any(|&(_, msg, _, _)| msg == 0x06),
        "no WM_ACTIVATE"
    );
    assert_eq!(u32c(&mut m, "GetActiveWindow", &[]), hwnd);

    // Created visible (WS_VISIBLE): activated during CreateWindowEx.
    m.ext_mut::<Log>().unwrap().clear();
    let visible = create(&mut m, class);
    assert!(
        log(&m)
            .iter()
            .any(|&(h, msg, wp, _)| h == visible && msg == 0x06 && wp == 1)
    );
}

/// A backend that records cursor-grab requests.
struct GrabSpy(std::rc::Rc<std::cell::RefCell<Vec<bool>>>);

impl win_api::window::WindowBackend for GrabSpy {
    fn create(&mut self, _: &str, _: u32, _: u32, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn pump(&mut self) -> Vec<HostEvent> {
        Vec::new()
    }
    fn client_size(&self) -> (u32, u32) {
        (640, 480)
    }
    fn set_size(&mut self, _: u32, _: u32) {}
    fn set_title(&mut self, _: &str) {}
    fn window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        None
    }
    fn display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        None
    }
    fn set_cursor_grab(&mut self, grab: bool) {
        self.0.borrow_mut().push(grab);
    }
}

#[test]
fn clip_cursor_grabs_and_releases_the_host_pointer() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    win_api::install_window(&mut m, Box::new(GrabSpy(log.clone())));
    let rect = scratch(
        &mut m,
        &[0, 0, 0, 0, 0, 0, 0, 0, 128, 2, 0, 0, 224, 1, 0, 0],
    );
    assert_eq!(u32c(&mut m, "ClipCursor", &[rect]), 1);
    assert_eq!(
        u32c(&mut m, "ClipCursor", &[rect]),
        1,
        "already grabbed: no second request"
    );
    assert_eq!(u32c(&mut m, "ClipCursor", &[0]), 1);
    assert_eq!(*log.borrow(), vec![true, false]);
}

#[test]
fn wndproc_fault_restores_callee_saved_registers_and_seh_head() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    // Exception handler: mov eax, 1 (ExceptionContinueSearch); ret.
    let handler = scratch(&mut m, &[0xB8, 1, 0, 0, 0, 0xC3]);
    let mut code = vec![0x68];
    code.extend(handler.to_le_bytes()); // push handler
    code.extend([0x64, 0xFF, 0x35, 0, 0, 0, 0]); // push dword fs:[0]
    code.extend([0x64, 0x89, 0x25, 0, 0, 0, 0]); // mov fs:[0], esp
    code.extend([0xBB, 0x22, 0x22, 0x22, 0x22]); // mov ebx, 0x22222222
    code.extend([0xBE, 0x33, 0x33, 0x33, 0x33]); // mov esi, 0x33333333
    code.extend([0x31, 0xC0, 0x8B, 0x00, 0xC2, 0x10, 0x00]); // fault
    let faulty = scratch(&mut m, &code);
    u32c(&mut m, "SetWindowLongW", &[hwnd, (-4i32) as u32, faulty]);
    let seh_before = m.mem().read_u32(m.cpu().fs_base).unwrap();
    m.cpu_mut().gpr[3] = 0x1111_1111;
    m.cpu_mut().gpr[6] = 0x4444_4444;
    win_api::window::push_event(&mut m, HostEvent::MouseMove { x: 1, y: 1 });
    let msg = scratch(&mut m, &[0u8; 28]);
    assert_eq!(u32c(&mut m, "PeekMessageW", &[msg, 0, 0, 0, PM_REMOVE]), 1);
    assert_eq!(
        u32c(&mut m, "DispatchMessageW", &[msg]),
        0,
        "fault contained"
    );
    assert_eq!(
        m.mem().read_u32(m.cpu().fs_base).unwrap(),
        seh_before,
        "fs:[0]"
    );
    assert_eq!(
        (m.cpu().gpr[3], m.cpu().gpr[6]),
        (0x1111_1111, 0x4444_4444),
        "EBX, ESI"
    );
}

#[test]
fn thread_messages_are_accepted() {
    let (_d, mut m, _) = setup();
    let tid = stdcall(&mut m, "kernel32.dll", "GetCurrentThreadId", &[]).unwrap();
    assert_eq!(u32c(&mut m, "PostThreadMessageA", &[tid, 0x12, 0, 0]), 1);
    assert_eq!(u32c(&mut m, "PostThreadMessageW", &[tid, 0x400, 1, 2]), 1);
}

#[test]
fn f12_requests_a_screenshot_and_still_reaches_the_game() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    assert!(!win_api::window::take_screenshot_request(&mut m));
    let f12 = |down| HostEvent::Key {
        vk: 0x7B,
        scan: 0x58,
        down,
    };
    win_api::window::push_event(&mut m, f12(true));
    win_api::window::push_event(&mut m, f12(false));
    win_api::window::pump_input(&mut m);
    assert!(win_api::window::take_screenshot_request(&mut m));
    assert!(
        !win_api::window::take_screenshot_request(&mut m),
        "taken once"
    );
    assert!(
        std::iter::from_fn(|| peek(&mut m)).any(|(_, msg, vk, _)| msg == WM_KEYDOWN && vk == 0x7B),
        "the game sees F12 too"
    );
}

#[test]
fn the_host_window_fits_the_screen_and_the_game_scales_into_it() {
    use win_api::window::{default_host_size, fit_rect, host_to_client};
    // 4:3 at 85% of the monitor's height, even sizes.
    assert_eq!(default_host_size(Some((1920, 1080))), (1224, 918));
    assert_eq!(default_host_size(Some((2560, 1600))), (1812, 1360));
    assert_eq!(default_host_size(None), (1280, 960));
    // Same aspect: the whole window. Wider content: letterboxed top and bottom.
    assert_eq!(fit_rect((640, 480), (1280, 960)), (0, 0, 1280, 960));
    assert_eq!(fit_rect((800, 600), (1224, 918)), (0, 0, 1224, 918));
    assert_eq!(fit_rect((1280, 720), (1280, 960)), (0, 120, 1280, 720));
    // The cursor maps back into the game's client area, clamped to it.
    assert_eq!(
        host_to_client((640.0, 480.0), (640, 480), (1280, 960)),
        (320, 240)
    );
    assert_eq!(
        host_to_client((1279.0, 959.0), (640, 480), (1280, 960)),
        (639, 479)
    );
    assert_eq!(
        host_to_client((10.0, 50.0), (1280, 720), (1280, 960)),
        (10, 0)
    );
}

#[test]
fn a_window_has_the_chosen_size_when_it_fits_on_the_screen() {
    use win_api::window::chosen_host_size as size;
    assert_eq!(size((1280, 720), Some((1920, 1080))), (1280, 720));
    assert_eq!(size((640, 480), Some((1280, 800))), (640, 480));
    assert_eq!(size((1280, 720), None), (1280, 720));
    // As large as the screen or larger: smaller, in the same shape, with room for the title bar.
    assert_eq!(size((1920, 1080), Some((1920, 1080))), (1632, 918));
    assert_eq!(size((3840, 2160), Some((1920, 1080))), (1632, 918));
    assert_eq!(size((3440, 1440), Some((1920, 1080))), (1728, 722));
    assert_eq!(size((1024, 768), Some((1280, 800))), (906, 680));
    // Never nothing at all.
    assert_eq!(size((640, 480), Some((1, 1))), (2, 2));
}

#[test]
fn a_screen_without_a_size_is_passed_over() {
    use win_api::window::{chosen_host_size, default_host_size, screen_size};
    assert_eq!(
        screen_size([(0, 0), (1920, 1080), (800, 600)]),
        Some((1920, 1080))
    );
    assert_eq!(screen_size([(1920, 0)]), None);
    assert_eq!(screen_size([]), None);
    // Such a one is as good as none.
    assert_eq!(chosen_host_size((1280, 720), Some((0, 0))), (1280, 720));
    assert_eq!(default_host_size(Some((0, 1080))), (1280, 960));
    for tiny in [(1, 1), (2, 2), (1, 4000)] {
        let (w, h) = default_host_size(Some(tiny));
        assert!(w > 0 && h > 0, "{tiny:?}");
    }
}

#[test]
fn a_window_is_as_large_as_the_missions_picture() {
    use win_api::window::Picture;
    let full_hd = Some((1920, 1080));
    assert_eq!(Picture::Size(1280, 720).window(full_hd), (1280, 720));
    // The size of the screen: its shape, with room for the title bar.
    assert_eq!(Picture::Screen.window(full_hd), (1632, 918));
    assert_eq!(Picture::Screen.window(Some((1280, 800))), (1088, 680));
    // The game's own size is not known here: a comfortable 4:3 window.
    assert_eq!(Picture::Game.window(full_hd), (1224, 918));
    for monitor in [None, Some((0, 0))] {
        assert_eq!(Picture::Size(1280, 720).window(monitor), (1280, 720));
        assert_eq!(Picture::Screen.window(monitor), (1280, 960));
    }
}

/// The window system says nothing to a window that keeps its size on the way to fullscreen.
#[test]
fn a_window_of_the_screens_size_covers_it_without_an_event() {
    use win_api::window::covered_size;
    let (deck, full_hd) = ((1280, 800), (1920, 1080));
    assert_eq!(covered_size(false, deck, Some(deck)), Some(deck));
    // The size is still the one from before.
    assert_eq!(covered_size(false, deck, Some(full_hd)), None);
    assert_eq!(covered_size(false, deck, None), None);
    for screen in [None, Some(full_hd)] {
        assert_eq!(covered_size(true, deck, screen), Some(deck), "the event counts");
    }
}

/// A monitor that wakes up says 0x0 for a moment.
#[test]
fn a_screen_of_0x0_is_never_the_desktop() {
    use win_api::window::{DEFAULT_DESKTOP, desktop};
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mut here = screen(0, 0);
    here.holds_window = true;
    let only = HeadlessBackend::new(800, 600).with_screens(vec![here.clone()], 0);
    win_api::install_window(&mut m, Box::new(only));
    assert_eq!(desktop(&m), DEFAULT_DESKTOP);
    let two = HeadlessBackend::new(800, 600).with_screens(vec![here, screen(1280, 800)], 0);
    win_api::install_window(&mut m, Box::new(two));
    assert_eq!(desktop(&m), (1280, 800));
}

#[test]
fn input_log_records_pushed_events() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let evs = [
        HostEvent::MouseDelta { dx: 3, dy: -2 },
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: true,
        },
        HostEvent::Wheel(120),
    ];
    win_api::window::push_event(&mut m, evs[0]);
    win_api::window::pump_input(&mut m);
    assert!(
        win_api::window::take_input_log(&mut m).is_empty(),
        "off by default"
    );
    win_api::window::set_input_log(&mut m, true);
    for e in evs {
        win_api::window::push_event(&mut m, e);
    }
    win_api::window::pump_input(&mut m);
    assert_eq!(win_api::window::take_input_log(&mut m), evs.to_vec());
    assert!(win_api::window::take_input_log(&mut m).is_empty());
}

#[test]
fn f10_is_swallowed_and_toggles_the_overlay() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let key = |vk, scan, down| HostEvent::Key { vk, scan, down };
    win_api::window::push_event(&mut m, key(0x79, 0x44, true));
    win_api::window::push_event(&mut m, key(0x79, 0x44, false));
    win_api::window::push_event(&mut m, key(0x78, 0x43, true));
    win_api::window::pump_input(&mut m);
    assert!(win_api::window::take_overlay_toggle(&mut m));
    assert!(!win_api::window::take_overlay_toggle(&mut m), "taken once");
    let keys: Vec<u32> = std::iter::from_fn(|| peek(&mut m))
        .filter(|&(_, msg, _, _)| msg == WM_KEYDOWN || msg == 0x101)
        .map(|(_, _, vk, _)| vk)
        .collect();
    assert_eq!(keys, vec![0x78], "F10 never reaches the game; F9 does");
}

#[test]
fn held_f12_and_f10_count_once_per_press() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let key = |vk, scan, down| HostEvent::Key { vk, scan, down };
    let frame = |m: &mut Machine, evs: &[HostEvent]| {
        for e in evs {
            win_api::window::push_event(m, *e);
        }
        win_api::window::pump_input(m);
        (
            win_api::window::take_screenshot_request(m),
            win_api::window::take_overlay_toggle(m),
        )
    };
    let (f12, f10) = (key(0x7B, 0x58, true), key(0x79, 0x44, true));
    assert_eq!(frame(&mut m, &[f12, f10]), (true, true));
    // Auto-repeat: more key-downs with no key-up in between, over later frames.
    assert_eq!(frame(&mut m, &[f12, f10]), (false, false));
    assert_eq!(frame(&mut m, &[f12, f10]), (false, false));
    let (f12u, f10u) = (key(0x7B, 0x58, false), key(0x79, 0x44, false));
    assert_eq!(frame(&mut m, &[f12u, f10u, f12, f10]), (true, true), "a new press");
}

const LSHIFT: u16 = 0x2A;
const RSHIFT: u16 = 0x36;

/// (the F10 panel's toggle, the FPS counter's toggle) after one pump of `evs`.
fn f10_toggles(m: &mut Machine, evs: &[HostEvent]) -> (bool, bool) {
    for e in evs {
        win_api::window::push_event(m, *e);
    }
    win_api::window::pump_input(m);
    (
        win_api::window::take_overlay_toggle(m),
        win_api::window::take_counter_toggle(m),
    )
}

#[test]
fn shift_f10_toggles_the_fps_counter_and_not_the_panel() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let (f10, f10_up) = (key(0x79, 0x44, true), key(0x79, 0x44, false));
    for shift in [LSHIFT, RSHIFT] {
        let (down, up) = (key(0x10, shift, true), key(0x10, shift, false));
        assert_eq!(
            f10_toggles(&mut m, &[down, f10]),
            (false, true),
            "Shift {shift:#x}"
        );
        assert_eq!(
            f10_toggles(&mut m, &[f10, down, f10]),
            (false, false),
            "held: one toggle"
        );
        assert_eq!(
            f10_toggles(&mut m, &[f10_up, f10]),
            (false, true),
            "Shift kept down, F10 again"
        );
        // Shift goes up first: F10 is still held, so it is no press of the panel's key.
        assert_eq!(f10_toggles(&mut m, &[up, f10]), (false, false));
        assert_eq!(f10_toggles(&mut m, &[f10_up]), (false, false));
        assert_eq!(
            f10_toggles(&mut m, &[f10, f10_up]),
            (true, false),
            "F10 alone is the panel's"
        );
    }
    // The game got each Shift press and release, and no F10.
    let want: Vec<(u32, u32)> = [LSHIFT, RSHIFT]
        .iter()
        .flat_map(|_| [(WM_KEYDOWN, 0x10), (WM_KEYDOWN, 0x10), (0x101, 0x10)])
        .collect();
    assert_eq!(guest_keys(&mut m), want);
    assert_eq!(
        u32c(&mut m, "GetAsyncKeyState", &[0x10]) & 0x8000,
        0,
        "Shift is not stuck"
    );
    assert_eq!(u32c(&mut m, "GetAsyncKeyState", &[0x79]) & 0x8000, 0);
}

#[test]
fn either_shift_counts_while_the_other_is_released() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let f10 = key(0x79, 0x44, true);
    let evs = [
        key(0x10, LSHIFT, true),
        key(0x10, RSHIFT, true),
        key(0x10, LSHIFT, false),
        f10,
    ];
    assert_eq!(f10_toggles(&mut m, &evs), (false, true));
}

/// The window system may keep the releases of keys held while another window takes the focus.
#[test]
fn a_shift_held_when_the_focus_went_does_not_count_afterwards() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let (f10, f10_up) = (key(0x79, 0x44, true), key(0x79, 0x44, false));
    assert_eq!(
        f10_toggles(&mut m, &[key(0x10, LSHIFT, true), f10, f10_up]),
        (false, true)
    );
    let evs = [HostEvent::Focus(false), HostEvent::Focus(true), f10];
    assert_eq!(
        f10_toggles(&mut m, &evs),
        (true, false),
        "a new press, without Shift"
    );
}

/// A host window whose events the test gives.
struct Typed(
    std::rc::Rc<std::cell::RefCell<Vec<HostEvent>>>,
    HeadlessBackend,
);

impl win_api::window::WindowBackend for Typed {
    fn create(&mut self, title: &str, w: u32, h: u32, borderless: bool) -> Result<(), String> {
        self.1.create(title, w, h, borderless)
    }
    fn pump(&mut self) -> Vec<HostEvent> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
    fn client_size(&self) -> (u32, u32) {
        self.1.client_size()
    }
    fn set_size(&mut self, w: u32, h: u32) {
        self.1.set_size(w, h);
    }
    fn set_title(&mut self, title: &str) {
        self.1.set_title(title);
    }
    fn window_handle(&self) -> Option<raw_window_handle::RawWindowHandle> {
        None
    }
    fn display_handle(&self) -> Option<raw_window_handle::RawDisplayHandle> {
        None
    }
}

/// What the window system says, before the filter of the real window's backend.
#[derive(Clone, Copy)]
enum Told {
    Key(HostEvent),
    /// A key that is held, marked as a repeat.
    Repeat(HostEvent),
    /// Made up at a change of focus.
    MadeUp(HostEvent),
    Focus(bool),
}

/// A game window fed through that filter, with the input recorded.
struct HostWindow {
    _d: common::Dirs,
    m: Machine,
    typed: std::rc::Rc<std::cell::RefCell<Vec<HostEvent>>>,
    fresh: win_api::window::FreshKeys,
    keys: WindowKeys,
    /// How often the window went to the full screen or back.
    fullscreen: u32,
}

impl HostWindow {
    fn new() -> Self {
        Self::with(WindowKeys::default())
    }

    fn with(keys: WindowKeys) -> Self {
        let (_d, mut m, class) = setup();
        let typed = std::rc::Rc::default();
        win_api::install_window(
            &mut m,
            Box::new(Typed(
                std::rc::Rc::clone(&typed),
                HeadlessBackend::new(800, 600),
            )),
        );
        win_api::window::set_window_keys(&mut m, keys);
        create(&mut m, class);
        win_api::window::set_input_log(&mut m, true);
        while peek(&mut m).is_some() {}
        Self {
            _d,
            m,
            typed,
            fresh: win_api::window::FreshKeys::new(keys),
            keys,
            fullscreen: 0,
        }
    }

    /// The presses of the panel's key, that key with Shift, and the screenshot's that counted, and what the
    /// game got of the screenshot's.
    fn tell(&mut self, told: &[Told]) -> ((bool, bool, bool), Vec<u32>) {
        for &t in told {
            let (e, made_up, repeat) = match t {
                Told::Key(e) => (e, false, false),
                Told::Repeat(e) => (e, false, true),
                Told::MadeUp(e) => (e, true, false),
                Told::Focus(on) => {
                    if !on {
                        self.fresh.focus_lost();
                    }
                    self.typed.borrow_mut().push(HostEvent::Focus(on));
                    continue;
                }
            };
            let HostEvent::Key { vk, scan, down } = e else {
                unreachable!()
            };
            match self.fresh.key((vk, scan), down, false, made_up, repeat) {
                Fate::Pass => self.typed.borrow_mut().push(e),
                Fate::Drop => {}
                Fate::Fullscreen => self.fullscreen += 1,
            }
        }
        let shot = self.keys.screenshot.map(|k| u32::from(k.0));
        let f12 = guest_keys(&mut self.m)
            .into_iter()
            .filter(|k| Some(k.1) == shot)
            .map(|k| k.0)
            .collect();
        (
            (
                win_api::window::take_overlay_toggle(&mut self.m),
                win_api::window::take_counter_toggle(&mut self.m),
                win_api::window::take_screenshot_request(&mut self.m),
            ),
            f12,
        )
    }
}

/// The presses that count when the recorded input is replayed: the panel's key, with Shift, the
/// screenshot's.
fn replayed(log: &[HostEvent]) -> [u32; 3] {
    replayed_with(log, WindowKeys::default()).0
}

/// The same with these keys, and what the game got.
fn replayed_with(log: &[HostEvent], keys: WindowKeys) -> ([u32; 3], Vec<(u32, u32)>) {
    let (_d, mut m, class) = setup();
    win_api::window::set_window_keys(&mut m, keys);
    create(&mut m, class);
    let mut n = [0; 3];
    for e in log {
        let (panel, counter) = f10_toggles(&mut m, &[*e]);
        let shot = win_api::window::take_screenshot_request(&mut m);
        for (n, on) in n.iter_mut().zip([panel, counter, shot]) {
            *n += u32::from(on);
        }
    }
    (n, guest_keys(&mut m))
}

const F10: (u8, u16) = (0x79, 0x44);
const F12: (u8, u16) = (0x7B, 0x58);
const F11: (u8, u16) = (0x7A, 0x57);
const F9: (u8, u16) = (0x78, 0x43);
const SCROLL_LOCK: (u8, u16) = (0x91, 0x46);
const INSERT: (u8, u16) = (0x2D, 0x152);

fn down(k: (u8, u16)) -> Told {
    Told::Key(key(k.0, k.1, true))
}

fn up(k: (u8, u16)) -> Told {
    Told::Key(key(k.0, k.1, false))
}

/// F9 for the full screen, Scroll Lock for the screenshot, Insert for the panel.
fn other_keys() -> WindowKeys {
    WindowKeys { fullscreen: Some(F9), screenshot: Some(SCROLL_LOCK), panel: Some(INSERT) }
}

#[test]
fn other_keys_do_the_work_of_the_window_and_the_old_ones_are_the_games() {
    let mut w = HostWindow::with(other_keys());
    assert_eq!(w.tell(&[down(F9), down(F9), up(F9), down(SCROLL_LOCK), down(INSERT)]).0, (true, false, true));
    assert_eq!(w.fullscreen, 1);
    assert_eq!(w.tell(&[down(SCROLL_LOCK), down(INSERT)]).0, (false, false, false), "repeats");
    w.tell(&[up(SCROLL_LOCK), up(INSERT)]);
    assert_eq!(w.tell(&[down((0x10, LSHIFT)), down(INSERT)]).0, (false, true, false), "with Shift");
    for k in [F9, INSERT] {
        assert_eq!(u32c(&mut w.m, "GetAsyncKeyState", &[u32::from(k.0)]) & 0x8001, 0, "the game never saw {k:?}");
    }
    // The three standard keys do nothing here.
    for k in [F10, F11, F12] {
        assert_eq!(w.tell(&[down(k)]).0, (false, false, false));
        assert_ne!(u32c(&mut w.m, "GetAsyncKeyState", &[u32::from(k.0)]) & 0x8000, 0, "{k:?} is the game's");
    }
    assert_eq!(w.fullscreen, 1);
}

#[test]
fn the_game_gets_the_screenshots_key_and_not_the_other_two() {
    let mut w = HostWindow::with(other_keys());
    let mut got = Vec::new();
    for k in [SCROLL_LOCK, INSERT, F9, F10] {
        w.tell(&[]);
        for t in [down(k), up(k)] {
            let Told::Key(e) = t else { unreachable!() };
            let HostEvent::Key { vk, scan, down } = e else { unreachable!() };
            if w.fresh.key((vk, scan), down, false, false, false) == Fate::Pass {
                w.typed.borrow_mut().push(e);
            }
        }
        got.extend(guest_keys(&mut w.m));
    }
    let both = |k: (u8, u16)| [(WM_KEYDOWN, u32::from(k.0)), (0x101, u32::from(k.0))];
    assert_eq!(got, [both(SCROLL_LOCK), both(F10)].concat());
}

#[test]
fn a_function_without_a_key_has_none() {
    let mut w = HostWindow::with(WindowKeys { fullscreen: None, screenshot: None, panel: None });
    for k in [F10, F11, F12] {
        assert_eq!(w.tell(&[down(k), up(k)]).0, (false, false, false));
    }
    assert_eq!(w.fullscreen, 0);
    let log = win_api::window::take_input_log(&mut w.m);
    assert_eq!(log.len(), 6, "all of it is the game's: {log:?}");
}

/// The numpad 0 without Num Lock has Insert's number, with the scan code of its own place.
#[test]
fn the_panel_on_insert_does_not_open_with_the_numpad_0() {
    let mut w = HostWindow::with(other_keys());
    let numpad_0 = (0x2D, 0x52);
    assert_eq!(w.tell(&[down(numpad_0), up(numpad_0)]).0, (false, false, false));
    assert_eq!(win_api::window::take_input_log(&mut w.m).len(), 2, "the game's");
    assert_eq!(w.tell(&[down(INSERT)]).0, (true, false, false));
}

/// A recording plays with the keys that its session had.
#[test]
fn a_recording_with_other_keys_gives_the_game_its_f10() {
    let keys = WindowKeys { panel: Some(F9), ..WindowKeys::default() };
    let mut w = HostWindow::with(keys);
    w.tell(&[down(F9), up(F9), down(F10), up(F10)]);
    let log = win_api::window::take_input_log(&mut w.m);
    let f10 = vec![(WM_KEYDOWN, 0x79), (0x101, 0x79)];
    assert_eq!(replayed_with(&log, keys), ([1, 0, 0], f10));
    assert_eq!(replayed(&log)[0], 1, "with the standard keys F10 would open the panel");
}

/// A script that gives only a key's number.
#[test]
fn a_script_can_leave_out_the_place_of_a_window_key() {
    assert_eq!(replayed(&[key(0x79, 0, true), key(0x79, 0, false), key(0x7B, 0, true)]), [1, 0, 1]);
}

/// What each window system tells when the focus goes, and when it comes back, with `held` down.
fn focus_events(held: &[(u8, u16)]) -> [(&'static str, Vec<Told>, Vec<Told>); 3] {
    use Told::{Focus, Key, MadeUp, Repeat};
    let all = |f: fn(HostEvent) -> Told, down| held.iter().map(move |k| f(key(k.0, k.1, down)));
    let list = |parts: [Vec<Told>; 3]| parts.concat();
    let one = |t| vec![t];
    [
        (
            "X11",
            list([all(MadeUp, false).collect(), one(Focus(false)), vec![]]),
            // Its first repeat is not marked as one.
            list([
                one(Focus(true)),
                all(MadeUp, true).collect(),
                all(Key, true).chain(all(Repeat, true)).collect(),
            ]),
        ),
        (
            "Windows",
            list([one(Focus(false)), all(MadeUp, false).collect(), vec![]]),
            list([
                all(MadeUp, true).collect(),
                one(Focus(true)),
                all(Repeat, true).collect(),
            ]),
        ),
        ("Wayland", one(Focus(false)), one(Focus(true))),
    ]
}

/// F10 and F12 kept down while the focus goes and comes back repeat; that is no new press, neither
/// in play nor when the input is replayed, and the game gets one release of F12.
#[test]
fn a_key_held_over_a_change_of_focus_is_no_new_press() {
    let standard = WindowKeys::default();
    let runs = [(standard, [F10, F12]), (other_keys(), [INSERT, SCROLL_LOCK])];
    for (keys, two) in runs {
        focus_with(keys, two);
    }
}

fn focus_with(keys: WindowKeys, two: [(u8, u16); 2]) {
    let (down, up) = (WM_KEYDOWN, 0x101);
    for (system, go, back) in focus_events(&two) {
        let mut w = HostWindow::with(keys);
        let press = two.map(|k| Told::Key(key(k.0, k.1, true)));
        let release = two.map(|k| Told::Key(key(k.0, k.1, false)));
        assert_eq!(
            w.tell(&press),
            ((true, false, true), vec![down]),
            "{system}"
        );
        assert_eq!(
            w.tell(&go),
            ((false, false, false), vec![up]),
            "{system}: gone"
        );
        assert_eq!(
            w.tell(&back),
            ((false, false, false), vec![]),
            "{system}: back"
        );
        assert_eq!(
            w.tell(&release),
            ((false, false, false), vec![]),
            "{system}: up"
        );
        let log = win_api::window::take_input_log(&mut w.m);
        assert_eq!(replayed_with(&log, keys).0, [1, 0, 1], "{system}: {log:?}");
        assert_eq!(
            w.tell(&press),
            ((true, false, true), vec![down]),
            "{system}"
        );
        assert_eq!(
            w.tell(&release),
            ((false, false, false), vec![up]),
            "{system}"
        );
    }
}

/// F10, Shift+F10 and F12 released in another window: the next press in this one counts.
#[test]
fn a_press_after_a_release_in_another_window_counts() {
    for shift in [false, true] {
        let mut keys = vec![F10, F12];
        if shift {
            keys.insert(0, (0x10, LSHIFT));
        }
        let press: Vec<Told> = keys
            .iter()
            .map(|k| Told::Key(key(k.0, k.1, true)))
            .collect();
        let want = (!shift, shift, true);
        let systems = focus_events(&keys).into_iter().zip(focus_events(&[]));
        for ((system, go, _), (_, _, back)) in systems {
            let mut w = HostWindow::new();
            assert_eq!(w.tell(&press).0, want, "{system}");
            w.tell(&go);
            assert_eq!(w.tell(&back).0, (false, false, false), "{system}");
            assert_eq!(w.tell(&press).0, want, "{system}: pressed again");
            let log = win_api::window::take_input_log(&mut w.m);
            let n = |on: bool| 2 * u32::from(on);
            assert_eq!(
                replayed(&log),
                [n(!shift), n(shift), 2],
                "{system}: {log:?}"
            );
        }
    }
}

/// A key held over the change of focus works on for the game, and ends with its real release.
#[test]
fn a_game_key_held_over_a_change_of_focus_is_held_again() {
    let w_key = (0x57, 0x11);
    for (system, go, back) in focus_events(&[w_key]) {
        let mut w = HostWindow::new();
        w.tell(&[Told::Key(key(0x57, 0x11, true))]);
        w.tell(&go);
        w.tell(&back);
        let held = |w: &mut HostWindow| u32c(&mut w.m, "GetAsyncKeyState", &[0x57]) & 0x8000 != 0;
        assert_eq!(held(&mut w), system != "Wayland", "{system}");
        w.tell(&[Told::Key(key(0x57, 0x11, false))]);
        assert!(!held(&mut w), "{system}");
    }
}

/// The two Shifts are one key code: each release goes where the press of that Shift went.
#[test]
fn one_shift_of_the_game_and_one_of_the_host_do_not_mix() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::push_event(&mut m, key(0x10, LSHIFT, true));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x10)]);
    win_api::window::set_text_capture(&mut m, true);
    let right = [key(0x10, RSHIFT, true), key(0x10, RSHIFT, false)];
    for e in right {
        win_api::window::push_event(&mut m, e);
    }
    assert!(guest_keys(&mut m).is_empty(), "the right one is the host's");
    assert_eq!(win_api::window::take_claimed(&mut m), right);
    let held = |m: &mut Machine| u32c(m, "GetAsyncKeyState", &[0x10]) & 0x8000 != 0;
    assert!(held(&mut m), "the game holds the left one");
    win_api::window::push_event(&mut m, key(0x10, LSHIFT, false));
    assert_eq!(guest_keys(&mut m), [(0x101, 0x10)]);
    assert!(!held(&mut m) && win_api::window::take_claimed(&mut m).is_empty());
}

/// Both held in the game, one released, then the host captures the text: the other's release is still the game's.
#[test]
fn the_second_shift_of_the_game_is_released_in_the_game() {
    for (first, second) in [(LSHIFT, RSHIFT), (RSHIFT, LSHIFT)] {
        let (_d, mut m, class) = setup();
        create(&mut m, class);
        let held = |m: &mut Machine| u32c(m, "GetAsyncKeyState", &[0x10]) & 0x8000 != 0;
        for (scan, down) in [(LSHIFT, true), (RSHIFT, true), (first, false)] {
            win_api::window::push_event(&mut m, key(0x10, scan, down));
        }
        assert!(held(&mut m), "one of them is still down");
        guest_keys(&mut m);
        win_api::window::set_text_capture(&mut m, true);
        win_api::window::push_event(&mut m, key(0x10, second, false));
        assert_eq!(guest_keys(&mut m), [(0x101, 0x10)]);
        assert!(!held(&mut m) && win_api::window::take_claimed(&mut m).is_empty());
    }
}

/// Both Shifts taken by the host and one released: the other still makes a Shift+F10 in the record.
#[test]
fn a_recorded_shift_f10_replays_as_one_with_two_shifts_taken() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_text_capture(&mut m, true);
    win_api::window::set_input_log(&mut m, true);
    let evs = [
        key(0x10, LSHIFT, true),
        key(0x10, RSHIFT, true),
        key(0x10, LSHIFT, false),
        key(F10.0, F10.1, true),
        key(F10.0, F10.1, false),
    ];
    assert_eq!(f10_toggles(&mut m, &evs), (false, true));
    let log = win_api::window::take_input_log(&mut m);
    assert_eq!(replayed(&log), [0, 1, 0], "{log:?}");
}

/// Windows tells of a minimised window by a size of 0 x 0, and of a restored one by its size alone.
#[test]
fn a_restored_window_is_not_minimised() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    let mut after = |e| {
        win_api::window::push_event(&mut m, e);
        win_api::window::pump_input(&mut m);
        win_api::window::is_minimized(&m)
    };
    assert!(after(HostEvent::Minimized(true)));
    assert!(!after(HostEvent::Resize { w: 800, h: 600 }));
}

/// All the game holds of the window's keys and buttons is released before the game hears that the
/// focus is gone, each once; what a pad or a script holds stays held.
#[test]
fn keys_held_when_the_focus_goes_are_released_for_the_game() {
    let (_d, mut m, class) = setup();
    let typed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    win_api::install_window(
        &mut m,
        Box::new(Typed(typed.clone(), HeadlessBackend::new(800, 600))),
    );
    create(&mut m, class);
    win_api::window::set_input_log(&mut m, true);
    let button = |button, down| HostEvent::MouseButton { button, down };
    let pressed = [
        key(0x10, LSHIFT, true),
        key(0x10, RSHIFT, true),
        key(0x57, 0x11, true),
        key(0x57, 0x11, true),
        key(0x41, 0x1E, true),
        key(0x41, 0x1E, false),
        button(1, true),
    ];
    typed.borrow_mut().extend(pressed);
    // The pad holds S.
    win_api::window::push_event(&mut m, key(0x53, 0x1F, true));
    win_api::window::pump_input(&mut m);
    while peek(&mut m).is_some() {}
    win_api::window::take_input_log(&mut m);
    assert_ne!(u32c(&mut m, "GetAsyncKeyState", &[0x10]) & 0x8000, 0);

    typed.borrow_mut().push(HostEvent::Focus(false));
    win_api::window::pump_input(&mut m);
    let got: Vec<(u32, u32)> = std::iter::from_fn(|| peek(&mut m))
        .map(|g| (g.1, g.2))
        .filter(|g| g.0 >= 0x100 || g.0 == 0x08)
        .collect();
    let (up, r_up) = (0x101, 0x205);
    assert_eq!(
        got,
        [(up, 0x10), (up, 0x10), (up, 0x57), (r_up, 0), (0x08, 0)],
        "Shift twice, W, the right button, then the focus"
    );
    for vk in [0x10, 0x57, 0x41] {
        assert_eq!(
            u32c(&mut m, "GetAsyncKeyState", &[vk]) & 0x8000,
            0,
            "{vk:#x} is stuck"
        );
    }
    assert_ne!(
        u32c(&mut m, "GetAsyncKeyState", &[0x53]) & 0x8000,
        0,
        "the pad still holds S"
    );
    // The record has what the game got, so a replay releases them too.
    assert_eq!(
        win_api::window::take_input_log(&mut m),
        [
            key(0x10, LSHIFT, false),
            key(0x10, RSHIFT, false),
            key(0x57, 0x11, false),
            button(1, false),
            HostEvent::Focus(false)
        ]
    );
    typed
        .borrow_mut()
        .extend([HostEvent::Focus(true), HostEvent::Focus(false)]);
    win_api::window::pump_input(&mut m);
    assert_eq!(
        win_api::window::take_input_log(&mut m),
        [HostEvent::Focus(true), HostEvent::Focus(false)],
        "released once"
    );
}

/// The game's menu gives the highlighted order when its key goes up, so its cancel key comes first.
#[test]
fn a_menu_is_cancelled_before_its_key_goes_up_with_the_focus() {
    let (_d, mut m, class) = setup();
    let typed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    win_api::install_window(
        &mut m,
        Box::new(Typed(typed.clone(), HeadlessBackend::new(800, 600))),
    );
    create(&mut m, class);
    win_api::window::set_input_log(&mut m, true);
    win_api::window::set_menu_cancel(&mut m, Some((0x87, 0x76)));
    typed.borrow_mut().push(key(0x20, 0x39, true));
    win_api::window::pump_input(&mut m);
    win_api::window::take_input_log(&mut m);
    typed.borrow_mut().push(HostEvent::Focus(false));
    win_api::window::pump_input(&mut m);
    let cancel = [key(0x87, 0x76, true), key(0x87, 0x76, false)];
    let [a, b] = cancel.clone();
    assert_eq!(
        win_api::window::take_input_log(&mut m),
        [a, b, key(0x20, 0x39, false), HostEvent::Focus(false)]
    );
    // A menu that stays open with nothing held is closed too: the click that brings the focus back would pick in it.
    typed.borrow_mut().extend([HostEvent::Focus(true), HostEvent::Focus(false)]);
    win_api::window::pump_input(&mut m);
    let [a, b] = cancel;
    assert_eq!(
        win_api::window::take_input_log(&mut m),
        [HostEvent::Focus(true), a, b, HostEvent::Focus(false)]
    );
}

/// A side button is a key to the game: held when the focus goes it comes up as one, and the release
/// that some window systems still tell of later is not a second one.
#[test]
fn a_side_button_held_when_the_focus_goes_comes_up_once() {
    let (_d, mut m, class) = setup();
    let typed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    win_api::install_window(
        &mut m,
        Box::new(Typed(typed.clone(), HeadlessBackend::new(800, 600))),
    );
    create(&mut m, class);
    let button = |button, down| HostEvent::MouseButton { button, down };
    let mut keys_after = |evs: &[HostEvent]| {
        typed.borrow_mut().extend(evs.iter().cloned());
        win_api::window::pump_input(&mut m);
        let got: Vec<(u32, u32)> = std::iter::from_fn(|| peek(&mut m))
            .map(|g| (g.1, g.2))
            .filter(|g| g.0 == 0x100 || g.0 == 0x101)
            .collect();
        let held = [5, 6].map(|vk| u32c(&mut m, "GetKeyState", &[vk]) & 0x8000 != 0);
        (got, held)
    };
    let (down, up) = (0x100, 0x101);
    assert_eq!(
        keys_after(&[button(3, true), button(4, true)]),
        (vec![(down, 5), (down, 6)], [true, true])
    );
    assert_eq!(keys_after(&[HostEvent::Focus(false)]), (vec![(up, 5), (up, 6)], [false, false]));
    assert_eq!(
        keys_after(&[button(3, false), HostEvent::Focus(true), button(4, false)]),
        (vec![], [false, false])
    );
    assert_eq!(
        keys_after(&[button(3, true), button(3, false)]),
        (vec![(down, 5), (up, 5)], [false, false])
    );
}

/// A key the host took is released for the host when the focus goes, and stays unknown to the game.
#[test]
fn claimed_keys_held_when_the_focus_goes_are_released_for_the_host() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_claimed_keys(&mut m, &[0x67]);
    for e in [key(0x67, 0x47, true), HostEvent::Focus(false)] {
        win_api::window::push_event(&mut m, e);
    }
    assert!(guest_keys(&mut m).is_empty());
    assert_eq!(
        win_api::window::take_claimed(&mut m),
        [key(0x67, 0x47, true), key(0x67, 0x47, false)]
    );
}

/// A text box of the host takes Shift, but Shift+F10 still works.
#[test]
fn shift_f10_works_while_the_host_takes_the_keys() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_text_capture(&mut m, true);
    let evs = [key(0x10, LSHIFT, true), key(0x79, 0x44, true)];
    assert_eq!(f10_toggles(&mut m, &evs), (false, true));
    assert!(guest_keys(&mut m).is_empty());
}

/// The recorded input leaves out what the host took, but a Shift+F10 must replay as one.
#[test]
fn a_recorded_shift_f10_replays_as_one_when_the_host_took_the_shift() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_text_capture(&mut m, true);
    win_api::window::set_input_log(&mut m, true);
    let (f10, f10_up) = (key(0x79, 0x44, true), key(0x79, 0x44, false));
    let evs = [
        key(0x10, RSHIFT, true),
        key(0x41, 0x1E, true),
        key(0x41, 0x1E, false),
        f10,
        f10_up,
        key(0x10, RSHIFT, false),
        f10,
        f10_up,
    ];
    assert_eq!(f10_toggles(&mut m, &evs), (true, true));
    let log = win_api::window::take_input_log(&mut m);
    assert_eq!(
        log,
        [
            key(0x10, RSHIFT, true),
            f10,
            key(0x10, RSHIFT, false),
            f10_up,
            f10,
            f10_up
        ],
        "no text"
    );
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    assert_eq!(
        f10_toggles(&mut m, &log[..4]),
        (false, true),
        "the counter, not the panel"
    );
    assert_eq!(f10_toggles(&mut m, &log[4..]), (true, false));
}

#[test]
fn class_long_and_top_window_for_a_video_player() {
    let (_d, mut m, class) = setup();
    let hwnd = create(&mut m, class);
    // GCL_WNDPROC (-24) is the class's window procedure, GCL_STYLE (-26) is 0 here.
    let wp = u32c(&mut m, "GetClassLongA", &[hwnd, (-24i32) as u32]);
    assert_eq!(wp, u32c(&mut m, "GetWindowLongW", &[hwnd, (-4i32) as u32]));
    assert_eq!(u32c(&mut m, "GetClassLongA", &[0xDEAD, (-24i32) as u32]), 0);
    // A top-level window is the desktop's top child; a window with no children has none.
    assert_eq!(u32c(&mut m, "GetTopWindow", &[hwnd]), 0);
    assert_ne!(u32c(&mut m, "GetTopWindow", &[0]), 0);
}

fn screen(w: u32, h: u32) -> win_api::window::Screen {
    win_api::window::Screen::new("test", (w, h))
}

#[test]
fn the_desktop_follows_the_screen_and_lists_its_modes() {
    use win_api::window::{DEFAULT_DESKTOP, DesktopSource, COMMON_MODES, desktop_for, modes_for};
    // No screen: the default desktop, the default list (every common size up to 1920x1080).
    assert_eq!(desktop_for(&[], true), (DEFAULT_DESKTOP, DesktopSource::Default("no screen reported")));
    assert_eq!(desktop_for(&[], false).1, DesktopSource::Default("backend has no screens"));
    let none = modes_for(&[]);
    assert!(none.contains(&(1920, 1080)) && none.contains(&(1280, 800)) && none.contains(&(640, 480)));
    assert!(none.iter().all(|m| m.0 <= 1920 && m.1 <= 1080), "{none:?}");
    // A small screen reports its own size now (a handheld at 1280x800), and still gets the modes
    // up to 1920x1080.
    assert_eq!(desktop_for(&[screen(1280, 800)], true), ((1280, 800), DesktopSource::LargestScreen));
    let small = modes_for(&[screen(1280, 800)]);
    assert!(small.contains(&(1280, 800)) && small.contains(&(1920, 1080)));
    assert!(small.iter().all(|m| m.0 <= 1920 && m.1 <= 1080), "{small:?}");
    // The screen the window is on wins; else the largest by area.
    let mut here = screen(1920, 1080);
    here.holds_window = true;
    let big = screen(3440, 1440);
    assert_eq!(desktop_for(&[big.clone(), here.clone()], true), ((1920, 1080), DesktopSource::WindowScreen));
    assert_eq!(desktop_for(&[here, big.clone()].map(|mut s| { s.holds_window = false; s }), true), ((3440, 1440), DesktopSource::LargestScreen));
    // A 3440x1440 screen: wide and common sizes, nothing wider or taller.
    let wide = modes_for(&[big]);
    for m in [(3440, 1440), (2560, 1440), (2560, 1080), (1920, 1080), (1280, 1024), (800, 600)] {
        assert!(wide.contains(&m), "{m:?} missing from {wide:?}");
    }
    assert!(wide.iter().all(|m| m.0 <= 3440 && m.1 <= 1440), "{wide:?}");
    assert!(!wide.contains(&(3840, 2160)) && !wide.contains(&(3840, 1600)));
    // Unique and sorted by width, then height.
    let mut sorted = wide.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(wide, sorted);
    // The table has the common families.
    for m in [(1152, 864), (1366, 768), (1680, 1050), (5120, 2160), (3840, 1080), (7680, 4320)] {
        assert!(COMMON_MODES.contains(&m), "{m:?}");
    }
    // An odd native size and the modes a screen reports are added; reported ones under 640x480
    // or over the cap are not.
    let mut mac = screen(2560, 1664);
    mac.modes = vec![(1710, 1107), (320, 200), (2560, 1664), (4000, 4000)];
    let odd = modes_for(&[mac]);
    assert!(odd.contains(&(2560, 1664)) && odd.contains(&(1710, 1107)), "{odd:?}");
    assert!(!odd.contains(&(320, 200)) && !odd.contains(&(4000, 4000)));
    assert_eq!(odd.iter().filter(|m| **m == (2560, 1664)).count(), 1);
    // Nothing over the renderer's texture limit (8192) is offered, not even a screen's own size.
    let huge = modes_for(&[screen(10240, 4320)]);
    assert!(huge.iter().all(|m| m.0 <= 8192 && m.1 <= 8192), "{huge:?}");
    assert!(huge.contains(&(7680, 4320)));
    // The cap is the largest screen in each direction across screens.
    let two = modes_for(&[screen(3840, 1080), screen(1920, 2400)]);
    assert!(two.contains(&(3840, 1080)) && two.contains(&(1920, 1200)));
    assert!(two.iter().all(|m| m.0 <= 3840 && m.1 <= 2400));
}

#[test]
fn installing_a_backend_reads_its_screens() {
    use win_api::window::{DesktopSource, desktop, display_modes, take_display_report};
    let d = common::dirs();
    let mut m = common::machine(&d);
    let mut here = screen(3440, 1440);
    here.holds_window = true;
    let backend = HeadlessBackend::new(800, 600).with_screens(vec![screen(1920, 1080), here], 0);
    win_api::install_window(&mut m, Box::new(backend));
    assert_eq!(desktop(&m), (3440, 1440));
    assert!(display_modes(&m).contains(&(3440, 1440)));
    let r = take_display_report(&mut m).expect("a start report");
    assert!(!r.late);
    assert_eq!((r.desktop, r.source, r.screens.len()), ((3440, 1440), DesktopSource::WindowScreen, 2));
    assert!(r.line().contains("3440x1440") && r.line().contains("window screen"), "{}", r.line());
    assert!(take_display_report(&mut m).is_none(), "taken once");
}

#[test]
fn a_screen_found_late_gives_the_large_modes_on_the_first_ask() {
    use win_api::window::{DEFAULT_DESKTOP, DesktopSource, desktop, take_display_report};
    let d = common::dirs();
    let mut m = common::machine(&d);
    // The start read finds no screen; the second read does.
    let mut late_screen = screen(3440, 1440);
    late_screen.holds_window = true;
    let backend = HeadlessBackend::new(800, 600).with_screens(vec![late_screen], 1);
    win_api::install_window(&mut m, Box::new(backend));
    assert_eq!(desktop(&m), DEFAULT_DESKTOP);
    let start = take_display_report(&mut m).expect("a start report");
    assert_eq!((start.late, start.source), (false, DesktopSource::Default("no screen reported")));
    assert!(start.line().contains("default (no screen reported)"), "{}", start.line());
    // The first EnumDisplaySettings finds it.
    let dm = scratch(&mut m, &[0u8; 256]);
    assert_eq!(u32c(&mut m, "EnumDisplaySettingsA", &[0, u32::MAX, dm]), 1);
    assert_eq!((m.mem().read_u32(dm + 108).unwrap(), m.mem().read_u32(dm + 112).unwrap()), (3440, 1440));
    assert!(win_api::window::display_modes(&m).contains(&(3440, 1440)));
    let late = take_display_report(&mut m).expect("a late report");
    assert_eq!((late.late, late.source), (true, DesktopSource::WindowScreen));
    // Kept for the run: asking again makes no new report.
    assert_eq!(u32c(&mut m, "EnumDisplaySettingsA", &[0, 0, dm]), 1);
    assert!(take_display_report(&mut m).is_none());
}

#[test]
fn creating_the_window_reads_the_screens_again() {
    use win_api::window::desktop;
    // The start read finds nothing; the window's creation is when the host knows its screens.
    let (_d, mut m, class) = setup();
    let mut here = screen(2560, 1440);
    here.holds_window = true;
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(800, 600).with_screens(vec![here], 1)));
    assert_eq!(desktop(&m), (1920, 1080));
    create(&mut m, class);
    assert_eq!(desktop(&m), (2560, 1440));
}

#[test]
fn a_headless_backend_says_it_has_no_screens() {
    use win_api::window::{DesktopSource, take_display_report};
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(800, 600)));
    let r = take_display_report(&mut m).unwrap();
    assert_eq!(r.source, DesktopSource::Default("backend has no screens"));
    assert!(r.line().contains("default (backend has no screens)"), "{}", r.line());
    // An asked-for desktop is reported as such.
    win_api::window::set_desktop(&mut m, (2560, 1440));
    let r = take_display_report(&mut m).unwrap();
    assert_eq!((r.desktop, r.source), ((2560, 1440), DesktopSource::Asked));
}

#[test]
fn the_guest_sees_the_desktop_it_was_given() {
    const SM_CXSCREEN: u32 = 0;
    const SM_CYSCREEN: u32 = 1;
    let (_d, mut m, _class) = setup();
    assert_eq!((u32c(&mut m, "GetSystemMetrics", &[SM_CXSCREEN]), u32c(&mut m, "GetSystemMetrics", &[SM_CYSCREEN])), (1920, 1080));
    win_api::window::set_desktop(&mut m, (3440, 1440));
    assert_eq!((u32c(&mut m, "GetSystemMetrics", &[SM_CXSCREEN]), u32c(&mut m, "GetSystemMetrics", &[SM_CYSCREEN])), (3440, 1440));
    // EnumDisplaySettingsA: every mode of the list, then FALSE; ENUM_CURRENT_SETTINGS is the desktop.
    let dm = scratch(&mut m, &[0u8; 256]);
    let mut seen = Vec::new();
    for i in 0..64 {
        if u32c(&mut m, "EnumDisplaySettingsA", &[0, i, dm]) == 0 {
            break;
        }
        seen.push((m.mem().read_u32(dm + 108).unwrap(), m.mem().read_u32(dm + 112).unwrap()));
    }
    assert_eq!(seen, win_api::window::display_modes(&m));
    assert!(seen.contains(&(3440, 1440)) && seen.iter().all(|m| m.0 <= 3440 && m.1 <= 1440));
    assert_eq!(u32c(&mut m, "EnumDisplaySettingsA", &[0, u32::MAX, dm]), 1);
    assert_eq!((m.mem().read_u32(dm + 108).unwrap(), m.mem().read_u32(dm + 112).unwrap()), (3440, 1440));
}

fn key(vk: u8, scan: u16, down: bool) -> HostEvent {
    HostEvent::Key { vk, scan, down }
}

/// The key messages (message, vk) the guest's queue holds now.
fn guest_keys(m: &mut Machine) -> Vec<(u32, u32)> {
    win_api::window::pump_input(m);
    std::iter::from_fn(|| peek(m)).filter(|g| (0x100..=0x102).contains(&g.1)).map(|g| (g.1, g.2)).collect()
}

#[test]
fn claimed_keys_go_to_the_host_and_not_to_the_game() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    assert!(win_api::window::take_claimed(&mut m).is_empty());
    win_api::window::set_claimed_keys(&mut m, &[0x67, 0x2E]);
    win_api::window::set_input_log(&mut m, true);
    for e in [key(0x67, 0x47, true), key(0x57, 0x11, true), key(0x67, 0x47, false), key(0x57, 0x11, false)] {
        win_api::window::push_event(&mut m, e);
    }
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x57), (0x101, 0x57)], "only W reaches the game");
    assert_eq!(win_api::window::take_claimed(&mut m), [key(0x67, 0x47, true), key(0x67, 0x47, false)]);
    assert!(win_api::window::take_claimed(&mut m).is_empty(), "taken once");
    assert_eq!(
        win_api::window::take_input_log(&mut m),
        [key(0x57, 0x11, true), key(0x57, 0x11, false)],
        "a claimed key is not in the recorded input"
    );
    assert_eq!(u32c(&mut m, "GetAsyncKeyState", &[0x67]) & 0x8000, 0, "the game never saw the key down");
    // Cleared: delivery is back to normal.
    win_api::window::set_claimed_keys(&mut m, &[]);
    win_api::window::push_event(&mut m, key(0x67, 0x47, true));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x67)]);
    assert!(win_api::window::take_claimed(&mut m).is_empty());
}

#[test]
fn claimed_text_capture_takes_every_key_and_character() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_text_capture(&mut m, true);
    for e in [key(0x57, 0x11, true), HostEvent::Char('w'), key(0x57, 0x11, false), key(0x1B, 0x01, true), key(0x1B, 0x01, false)] {
        win_api::window::push_event(&mut m, e);
    }
    win_api::window::push_event(&mut m, HostEvent::MouseMove { x: 10, y: 20 });
    assert!(guest_keys(&mut m).is_empty(), "no key and no character reaches the game");
    assert_eq!(
        win_api::window::take_claimed(&mut m),
        [key(0x57, 0x11, true), HostEvent::Char('w'), key(0x57, 0x11, false), key(0x1B, 0x01, true), key(0x1B, 0x01, false)]
    );
    win_api::window::set_text_capture(&mut m, false);
    win_api::window::push_event(&mut m, key(0x57, 0x11, true));
    win_api::window::push_event(&mut m, HostEvent::Char('w'));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x57), (WM_CHAR, u32::from(b'w'))]);
}

/// A key the game holds when a claim starts is released in the game; a key whose press was claimed
/// has its release claimed too, even after the claim ends.
#[test]
fn claimed_keys_never_leave_a_key_stuck_or_half_pressed() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::push_event(&mut m, key(0x57, 0x11, true));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x57)]);
    win_api::window::set_text_capture(&mut m, true);
    win_api::window::push_event(&mut m, key(0x57, 0x11, false));
    win_api::window::push_event(&mut m, key(0x41, 0x1E, true));
    assert_eq!(guest_keys(&mut m), [(0x101, 0x57)], "the game gets the release of the key it holds");
    assert_eq!(u32c(&mut m, "GetAsyncKeyState", &[0x57]) & 0x8000, 0);
    assert_eq!(win_api::window::take_claimed(&mut m), [key(0x41, 0x1E, true)]);
    win_api::window::set_text_capture(&mut m, false);
    win_api::window::push_event(&mut m, key(0x41, 0x1E, false));
    assert!(guest_keys(&mut m).is_empty(), "no release of a key the game never saw pressed");
    assert_eq!(win_api::window::take_claimed(&mut m), [key(0x41, 0x1E, false)]);
}

#[test]
fn claimed_modes_leave_f10_and_f12_alone() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_claimed_keys(&mut m, &[0x79, 0x7B]);
    win_api::window::set_text_capture(&mut m, true);
    win_api::window::push_event(&mut m, key(0x79, 0x44, true));
    assert!(guest_keys(&mut m).is_empty());
    assert_eq!(u32c(&mut m, "GetAsyncKeyState", &[0x79]) & 0x8000, 0, "the game never sees F10 held");
    for e in [key(0x79, 0x44, false), key(0x7B, 0x58, true), key(0x7B, 0x58, false)] {
        win_api::window::push_event(&mut m, e);
    }
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x7B), (0x101, 0x7B)], "F12 still reaches the game, F10 never does");
    assert!(win_api::window::take_overlay_toggle(&mut m));
    assert!(win_api::window::take_screenshot_request(&mut m));
    assert!(win_api::window::take_claimed(&mut m).is_empty());
}

/// The verdict keys of a TEST RUN, as `rs3-launch` claims them (NumPad7/8/9/5/6, Delete, NumPad .).
const RUN_KEYS: [u8; 7] = [0x67, 0x68, 0x69, 0x65, 0x66, 0x2E, 0x6E];

/// With Num Lock off (or Shift held) the window gives a numpad key as the navigation key it types,
/// with the numpad's own non-extended scan code: NumPad8 is Up (0x26) with scan 0x48. A claimed
/// numpad key is taken in that form too, as the numpad key; the real navigation keys (extended
/// scan codes) keep their meaning.
#[test]
fn a_claimed_numpad_key_is_taken_with_num_lock_off_too() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_claimed_keys(&mut m, &RUN_KEYS);
    win_api::window::set_input_log(&mut m, true);
    // (what the window sends with Num Lock off, the scan code, the numpad key).
    let off: [(u8, u16, u8); 6] = [(0x24, 0x47, 0x67), (0x26, 0x48, 0x68), (0x21, 0x49, 0x69), (0x0C, 0x4C, 0x65), (0x27, 0x4D, 0x66), (0x2E, 0x53, 0x6E)];
    for (nav, scan, _) in off {
        win_api::window::push_event(&mut m, key(nav, scan, true));
        win_api::window::push_event(&mut m, key(nav, scan, false));
    }
    assert!(guest_keys(&mut m).is_empty(), "a numpad key reached the game as a navigation key");
    let want: Vec<HostEvent> = off.iter().flat_map(|&(_, scan, pad)| [key(pad, scan, true), key(pad, scan, false)]).collect();
    assert_eq!(win_api::window::take_claimed(&mut m), want, "taken as the numpad keys");
    assert!(win_api::window::take_input_log(&mut m).is_empty(), "nothing of it is in the game's recorded input");
    for (nav, _, _) in off {
        assert_eq!(u32c(&mut m, "GetAsyncKeyState", &[u32::from(nav)]) & 0x8000, 0, "{nav:#x}");
    }
    // The real keys: Delete (extended) is claimed as itself (BACK); Home, Up, PageUp and Right reach the game.
    let real = [(0x2E, 0x153), (0x24, 0x147), (0x26, 0x148), (0x21, 0x149), (0x27, 0x14D)];
    for (vk, scan) in real {
        win_api::window::push_event(&mut m, key(vk, scan, true));
        win_api::window::push_event(&mut m, key(vk, scan, false));
    }
    assert_eq!(
        guest_keys(&mut m),
        [(WM_KEYDOWN, 0x24), (0x101, 0x24), (WM_KEYDOWN, 0x26), (0x101, 0x26), (WM_KEYDOWN, 0x21), (0x101, 0x21), (WM_KEYDOWN, 0x27), (0x101, 0x27)]
    );
    assert_eq!(win_api::window::take_claimed(&mut m), [key(0x2E, 0x153, true), key(0x2E, 0x153, false)]);
    // With no claim the numpad's navigation form is the game's, as always.
    win_api::window::set_claimed_keys(&mut m, &[]);
    win_api::window::push_event(&mut m, key(0x26, 0x48, true));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x26)]);
    assert!(win_api::window::take_claimed(&mut m).is_empty());
}

/// A numpad key's release goes where its press went, whatever form either came in: a press taken
/// with Num Lock off is released to the host even after the claim ends; a numpad key the game
/// holds (as Up) when a claim starts is released in the game.
#[test]
fn a_numpad_key_with_num_lock_off_is_released_where_its_press_went() {
    let (_d, mut m, class) = setup();
    create(&mut m, class);
    win_api::window::set_claimed_keys(&mut m, &RUN_KEYS);
    win_api::window::push_event(&mut m, key(0x26, 0x48, true));
    assert!(guest_keys(&mut m).is_empty());
    win_api::window::set_claimed_keys(&mut m, &[]);
    win_api::window::push_event(&mut m, key(0x26, 0x48, false));
    assert!(guest_keys(&mut m).is_empty(), "no release of a key the game never saw pressed");
    assert_eq!(win_api::window::take_claimed(&mut m), [key(0x68, 0x48, true), key(0x68, 0x48, false)]);
    win_api::window::push_event(&mut m, key(0x26, 0x48, true));
    assert_eq!(guest_keys(&mut m), [(WM_KEYDOWN, 0x26)]);
    win_api::window::set_claimed_keys(&mut m, &RUN_KEYS);
    win_api::window::push_event(&mut m, key(0x26, 0x48, false));
    assert_eq!(guest_keys(&mut m), [(0x101, 0x26)], "the game gets the release of the key it holds");
    assert!(win_api::window::take_claimed(&mut m).is_empty());
}

/// The old inline accumulation of the winit backend (whole pixels, truncated toward zero, the
/// rest kept), as the reference for gain 1.
fn old_accumulate(samples: &[(f64, f64)]) -> Vec<(i32, i32)> {
    let mut rest = (0.0f64, 0.0f64);
    let mut out = Vec::new();
    for &(dx, dy) in samples {
        rest.0 += dx;
        rest.1 += dy;
        let (ix, iy) = (rest.0.trunc(), rest.1.trunc());
        if ix != 0.0 || iy != 0.0 {
            rest.0 -= ix;
            rest.1 -= iy;
            out.push((ix as i32, iy as i32));
        }
    }
    out
}

fn scaled(samples: &[(f64, f64)], gains: &[f64]) -> (i64, i64) {
    let mut rest = (0.0, 0.0);
    let mut sum = (0i64, 0i64);
    for (i, &d) in samples.iter().enumerate() {
        if let Some((x, y)) = win_api::window::scale_motion(&mut rest, d, gains[i * gains.len() / samples.len()]) {
            sum.0 += i64::from(x);
            sum.1 += i64::from(y);
        }
    }
    sum
}

#[test]
fn motion_at_gain_one_is_unchanged() {
    let samples = [(0.4, -0.2), (0.7, -0.9), (3.0, 2.5), (-1.2, 0.1), (-0.5, -0.5), (12.25, -7.75)];
    let mut rest = (0.0, 0.0);
    let got: Vec<_> = samples.iter().filter_map(|&d| win_api::window::scale_motion(&mut rest, d, 1.0)).collect();
    assert_eq!(got, old_accumulate(&samples));
}

#[test]
fn fractional_gain_has_no_drift() {
    let samples = vec![(0.3, -0.7); 10_000];
    let (x, y) = scaled(&samples, &[1.37]);
    assert!((x as f64 - 3000.0 * 1.37).abs() <= 1.0, "x {x}");
    assert!((y as f64 + 7000.0 * 1.37).abs() <= 1.0, "y {y}");
}

#[test]
fn gain_switch_keeps_the_remainder() {
    let samples = vec![(0.9, 0.3); 1000];
    let (x, y) = scaled(&samples, &[2.0, 0.5]);
    assert!((x as f64 - (500.0 * 0.9 * 2.0 + 500.0 * 0.9 * 0.5)).abs() <= 1.0, "x {x}");
    assert!((y as f64 - (500.0 * 0.3 * 2.0 + 500.0 * 0.3 * 0.5)).abs() <= 1.0, "y {y}");
}

#[test]
fn the_gain_is_stored_and_read_back() {
    let (_d, mut m, _) = setup();
    assert_eq!(win_api::window::mouse_gain(&m), 1.0);
    win_api::window::set_mouse_gain(&mut m, 1.5);
    assert_eq!(win_api::window::mouse_gain(&m), 1.5);
}

#[test]
fn focus_alone_over_the_frame_does_not_grab() {
    use win_api::window::want_grab;
    // Wanted by the game, focused, pointer on the title bar, no click: no grab.
    assert!(!want_grab(true, true, false, false, false));
}

#[test]
fn a_click_inside_grabs() {
    use win_api::window::want_grab;
    assert!(want_grab(true, true, true, true, false));
    // Pointer inside and focused: grabs (the focus came with the pointer in the window).
    assert!(want_grab(true, true, true, false, false));
}

#[test]
fn focus_loss_releases() {
    use win_api::window::want_grab;
    assert!(!want_grab(true, false, true, false, true));
    assert!(!want_grab(false, true, true, true, true), "the game released it");
}

#[test]
fn a_grab_stays_while_the_pointer_is_held() {
    use win_api::window::want_grab;
    // Once grabbed the pointer cannot leave, so `inside` no longer matters.
    assert!(want_grab(true, true, false, false, true));
}
