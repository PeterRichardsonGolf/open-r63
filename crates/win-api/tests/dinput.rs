//! DirectInput 8 keyboard and mouse from the window's event stream.

mod common;

use win_api::testing::{scratch, stdcall};
use win_api::window::{HeadlessBackend, HostEvent, push_event};
use x86_jit::Machine;

const DEV: &str = "com:IDirectInputDevice8";
const DI: &str = "com:IDirectInput8";
const DIERR_DEVICENOTREG: u32 = 0x8004_0154;

fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Vec<u8> {
    let mut g = d1.to_le_bytes().to_vec();
    g.extend(d2.to_le_bytes());
    g.extend(d3.to_le_bytes());
    g.extend(d4);
    g
}

const SYS_D4: [u8; 8] = [0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00];

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// DirectInput8Create, then CreateDevice for keyboard (d1 = 0x6F1D2B61) or mouse (…60).
fn device(m: &mut Machine, d1: u32) -> u32 {
    let out = scratch(m, &[0u8; 4]);
    assert_eq!(
        call(
            m,
            "dinput8.dll",
            "DirectInput8Create",
            &[0x40_0000, 0x0800, 0, out, 0]
        ),
        0
    );
    let di = m.mem().read_u32(out).unwrap();
    let g = guid(d1, 0xD5A0, 0x11CF, SYS_D4);
    let pg = scratch(m, &g);
    let pdev = scratch(m, &[0u8; 4]);
    assert_eq!(call(m, DI, "CreateDevice", &[di, pg, pdev, 0]), 0);
    let dev = m.mem().read_u32(pdev).unwrap();
    assert_eq!(
        call(m, DEV, "SetCooperativeLevel", &[dev, 0x0001_0060, 0x6]),
        0
    );
    assert_eq!(call(m, DEV, "Acquire", &[dev]), 0);
    dev
}

fn setup() -> (common::Dirs, Machine) {
    let d = common::dirs();
    let mut m = common::machine(&d);
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(640, 480)));
    (d, m)
}

#[test]
fn keyboard_state_follows_events() {
    let (_d, mut m) = setup();
    let kb = device(&mut m, 0x6F1D_2B61);
    let buf = scratch(&mut m, &[0u8; 256]);
    push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: true,
        },
    );
    assert_eq!(call(&mut m, DEV, "GetDeviceState", &[kb, 256, buf]), 0);
    assert_eq!(m.mem().read_u8(buf + 0x1E).unwrap(), 0x80);
    push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: false,
        },
    );
    call(&mut m, DEV, "GetDeviceState", &[kb, 256, buf]);
    assert_eq!(m.mem().read_u8(buf + 0x1E).unwrap(), 0);
}

#[test]
fn the_host_windows_focus_can_be_asked_for() {
    let (_d, mut m) = setup();
    let take_focus = win_api::window::take_focus;
    assert!(take_focus(&mut m), "until told otherwise");
    for on in [false, true] {
        push_event(&mut m, HostEvent::Focus(on));
        win_api::window::pump_input(&mut m);
        assert_eq!(take_focus(&mut m), on);
    }
    // Lost and back between two questions: it was lost, once.
    push_event(&mut m, HostEvent::Focus(false));
    push_event(&mut m, HostEvent::Focus(true));
    win_api::window::pump_input(&mut m);
    assert!(!take_focus(&mut m));
    assert!(take_focus(&mut m));
}

#[test]
fn mouse_deltas_and_buttons() {
    let (_d, mut m) = setup();
    let mouse = device(&mut m, 0x6F1D_2B60);
    let st = scratch(&mut m, &[0u8; 16]);
    call(&mut m, DEV, "GetDeviceState", &[mouse, 16, st]); // clears initial deltas
    push_event(&mut m, HostEvent::MouseMove { x: 10, y: -4 });
    push_event(
        &mut m,
        HostEvent::MouseButton {
            button: 0,
            down: true,
        },
    );
    assert_eq!(call(&mut m, DEV, "GetDeviceState", &[mouse, 16, st]), 0);
    assert_eq!(m.mem().read_u32(st).unwrap() as i32, 10, "lX");
    assert_eq!(m.mem().read_u32(st + 4).unwrap() as i32, -4, "lY");
    assert_eq!(m.mem().read_u8(st + 12).unwrap(), 0x80, "button 0");
    call(&mut m, DEV, "GetDeviceState", &[mouse, 16, st]);
    assert_eq!(m.mem().read_u32(st).unwrap(), 0, "deltas consumed");
}

#[test]
fn buffered_keyboard_data_in_order() {
    let (_d, mut m) = setup();
    let kb = device(&mut m, 0x6F1D_2B61);
    push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: true,
        },
    );
    push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x41,
            scan: 0x1E,
            down: false,
        },
    );
    let data = scratch(&mut m, &[0u8; 20 * 8]);
    let n = scratch(&mut m, &8u32.to_le_bytes());
    assert_eq!(call(&mut m, DEV, "GetDeviceData", &[kb, 20, data, n, 0]), 0);
    assert_eq!(m.mem().read_u32(n).unwrap(), 2);
    assert_eq!(m.mem().read_u32(data).unwrap(), 0x1E, "dwOfs");
    assert_eq!(m.mem().read_u32(data + 4).unwrap(), 0x80, "dwData down");
    assert_eq!(m.mem().read_u32(data + 20).unwrap(), 0x1E);
    assert_eq!(m.mem().read_u32(data + 24).unwrap(), 0, "dwData up");
}

#[test]
fn create_device_unknown_guid_fails() {
    let (_d, mut m) = setup();
    let out = scratch(&mut m, &[0u8; 4]);
    call(
        &mut m,
        "dinput8.dll",
        "DirectInput8Create",
        &[0x40_0000, 0x0800, 0, out, 0],
    );
    let di = m.mem().read_u32(out).unwrap();
    let g = guid(0x1234_5678, 1, 2, [0; 8]);
    let pg = scratch(&mut m, &g);
    let pdev = scratch(&mut m, &[0u8; 4]);
    assert_eq!(
        call(&mut m, DI, "CreateDevice", &[di, pg, pdev, 0]),
        DIERR_DEVICENOTREG
    );
}

/// `GetDeviceData` into a 20-byte-record buffer: (offset, data) pairs.
fn device_data(m: &mut Machine, dev: u32) -> Vec<(u32, u32)> {
    let buf = scratch(m, &[0u8; 20 * 16]);
    let n = scratch(m, &16u32.to_le_bytes());
    assert_eq!(
        call(m, DEV, "GetDeviceData", &[dev, 20, buf, n, 0]) & 0x7FFF_FFFF,
        0
    );
    let count = m.mem().read_u32(n).unwrap();
    (0..count)
        .map(|i| {
            let r = |o| m.mem().read_u32(buf + 20 * i + o).unwrap();
            (r(0), r(4))
        })
        .collect()
}

#[test]
fn mouse_buffered_data_reports_moves_buttons_and_wheel() {
    let (_d, mut m) = setup();
    let mouse = device(&mut m, 0x6F1D_2B60);
    push_event(&mut m, HostEvent::MouseMove { x: 10, y: 0 });
    push_event(&mut m, HostEvent::MouseMove { x: 7, y: 5 });
    push_event(
        &mut m,
        HostEvent::MouseButton {
            button: 0,
            down: true,
        },
    );
    push_event(&mut m, HostEvent::Wheel(120));
    push_event(
        &mut m,
        HostEvent::MouseButton {
            button: 0,
            down: false,
        },
    );
    // DIMOFS_X 0, DIMOFS_Y 4, DIMOFS_Z 8, DIMOFS_BUTTON0 12.
    assert_eq!(
        device_data(&mut m, mouse),
        vec![
            (0, 10),
            (0, (-3i32) as u32),
            (4, 5),
            (12, 0x80),
            (8, 120),
            (12, 0)
        ]
    );
    assert_eq!(device_data(&mut m, mouse), vec![], "drained");
}

#[test]
fn set_cursor_pos_warps_without_movement() {
    let (_d, mut m) = setup();
    let mouse = device(&mut m, 0x6F1D_2B60);
    assert_eq!(call(&mut m, "user32.dll", "SetCursorPos", &[320, 240]), 1);
    let p = scratch(&mut m, &[0u8; 8]);
    call(&mut m, "user32.dll", "GetCursorPos", &[p]);
    assert_eq!(
        (
            m.mem().read_u32(p).unwrap(),
            m.mem().read_u32(p + 4).unwrap()
        ),
        (320, 240)
    );
    assert_eq!(device_data(&mut m, mouse), vec![], "a warp is not movement");
    push_event(&mut m, HostEvent::MouseMove { x: 330, y: 240 });
    assert_eq!(device_data(&mut m, mouse), vec![(0, 10)]);
}

#[test]
fn relative_motion_moves_from_the_warped_position() {
    let (_d, mut m) = setup();
    let mouse = device(&mut m, 0x6F1D_2B60);
    call(&mut m, "user32.dll", "SetCursorPos", &[320, 240]);
    push_event(&mut m, HostEvent::MouseDelta { dx: 5, dy: -3 });
    assert_eq!(
        device_data(&mut m, mouse),
        vec![(0, 5), (4, (-3i32) as u32)]
    );
    let p = scratch(&mut m, &[0u8; 8]);
    call(&mut m, "user32.dll", "GetCursorPos", &[p]);
    assert_eq!(
        (
            m.mem().read_u32(p).unwrap(),
            m.mem().read_u32(p + 4).unwrap()
        ),
        (325, 237)
    );
}

#[test]
fn extended_keys_use_their_own_dik_codes() {
    let (_d, mut m) = setup();
    let kb = device(&mut m, 0x6F1D_2B61);
    // Up arrow: scan 0x48 with the extended flag; DIK_UP = 0xC8 (DIK_NUMPAD8 is 0x48).
    push_event(
        &mut m,
        HostEvent::Key {
            vk: 0x26,
            scan: 0x148,
            down: true,
        },
    );
    let st = scratch(&mut m, &[0u8; 256]);
    assert_eq!(call(&mut m, DEV, "GetDeviceState", &[kb, 256, st]), 0);
    assert_eq!(m.mem().read_u8(st + 0xC8).unwrap(), 0x80);
    assert_eq!(m.mem().read_u8(st + 0x48).unwrap(), 0);
    assert_eq!(device_data(&mut m, kb), vec![(0xC8, 0x80)]);
}

/// The side buttons are DirectInput buttons 3 and 4 (`DIMOFS_BUTTON3`/`4`), in the polled
/// `DIMOUSESTATE2` and in buffered data; the middle button stays button 2.
#[test]
fn side_buttons_reach_directinput() {
    let (_d, mut m) = setup();
    let mouse = device(&mut m, 0x6F1D_2B60);
    let st = scratch(&mut m, &[0u8; 20]);
    call(&mut m, DEV, "GetDeviceState", &[mouse, 20, st]);
    for button in [3u8, 4] {
        push_event(&mut m, HostEvent::MouseButton { button, down: true });
    }
    assert_eq!(call(&mut m, DEV, "GetDeviceState", &[mouse, 20, st]), 0);
    let b = |m: &Machine, i: u32| m.mem().read_u8(st + 12 + i).unwrap();
    assert_eq!([b(&m, 0), b(&m, 1), b(&m, 2), b(&m, 3), b(&m, 4)], [0, 0, 0, 0x80, 0x80]);
    push_event(&mut m, HostEvent::MouseButton { button: 4, down: false });
    call(&mut m, DEV, "GetDeviceState", &[mouse, 20, st]);
    assert_eq!([b(&m, 3), b(&m, 4)], [0x80, 0]);
    // Buffered: offsets 12 + button (the first two events are the presses above).
    assert_eq!(
        device_data(&mut m, mouse),
        vec![(15, 0x80), (16, 0x80), (16, 0)]
    );
}
