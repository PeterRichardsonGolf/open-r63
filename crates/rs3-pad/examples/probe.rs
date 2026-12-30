//! Reads the pad for a few seconds and prints what SDL reports. Needs `--features sdl`.
//!
//! `cargo run -p rs3-pad --features sdl --example probe -- [seconds]`
//!
//! `--ds5` probes a DualSense instead: what SDL gives for gyro, touchpad, touchpad click and
//! mute, to decide which features need our own hidraw parser.
//!
//! `--pads` lists every pad that SDL knows: its ids, whether it opens and how often it reports.
//!
//! `--steam` (Windows) opens a window that asks for a few moves and writes down, with their times,
//! the mouse and key events that reach it, who made them, and the pads' own state. `--real` asks for
//! the real mouse and keyboard instead of the pad. `--log <name>` is the start of the log's name.
//! The results are in `docs/re/pads-on-windows.md`.
//!
//! Without arguments they are read from `<program>.args` beside the program, if there is one: Steam
//! then starts the probe with nothing to type.

#[cfg(feature = "sdl")]
#[path = "probe/pads.rs"]
mod pads;
#[cfg(all(feature = "sdl", windows))]
#[path = "probe/steam.rs"]
mod steam;

#[cfg(feature = "sdl")]
fn arguments() -> Vec<String> {
    let given: Vec<String> = std::env::args().skip(1).collect();
    if !given.is_empty() {
        return given;
    }
    let file = std::env::current_exe().map(|p| p.with_extension("args"));
    let text = file.and_then(std::fs::read_to_string).unwrap_or_default();
    text.split_whitespace().map(str::to_string).collect()
}

#[cfg(feature = "sdl")]
fn main() {
    use rs3_pad::detect;
    let args = arguments();
    let has = |name: &str| args.iter().any(|a| a == name);
    let secs: f32 = args.iter().find_map(|s| s.parse().ok()).unwrap_or(5.0);
    if has("--ds5") {
        return ds5(secs);
    }
    if has("--pads") {
        return pads::run(secs);
    }
    if has("--steam") {
        #[cfg(windows)]
        {
            let name = args.iter().skip_while(|a| *a != "--log").nth(1);
            return steam::run(secs, has("--real"), name.map_or("probe", String::as_str));
        }
        #[cfg(not(windows))]
        return println!("--steam is for Windows");
    }
    let presence = detect::detect();
    println!("hidraw: {presence:?}");
    if let Some(a) = detect::advice(&presence) {
        println!("{a}");
    }
    let mut pad = match rs3_pad::sdl::SdlPad::open() {
        Ok(Some(p)) => p,
        Ok(None) => return println!("sdl: no Steam Controller opened"),
        Err(e) => return println!("sdl: error: {e}"),
    };
    println!(
        "sdl: {:?} ({}), gyro {}, touchpads {}",
        pad.name,
        pad.kind.label(),
        pad.has_gyro,
        pad.touchpads
    );
    let start = std::time::Instant::now();
    let mut last = String::new();
    let mut n = 0u32;
    let mut peak_gyro = 0.0_f32;
    while start.elapsed().as_secs_f32() < secs {
        let Some(s) = pad.poll() else {
            return println!("pad disconnected");
        };
        n += 1;
        if let Some(g) = s.gyro {
            peak_gyro = peak_gyro.max(g.iter().fold(0.0_f32, |m, v| m.max(v.abs())));
        }
        let line = format!(
            "L({:+.2},{:+.2}) R({:+.2},{:+.2}) LT {:.2} RT {:.2} btn {:#07x} lpad {:?} rpad {:?}",
            s.lx, s.ly, s.rx, s.ry, s.lt, s.rt, s.buttons, s.left_pad.down, s.right_pad.down
        );
        let (nraw, raw) = pad.raw_joystick_buttons();
        let line = format!("{line} raw({nraw}) {raw:?}");
        if line != last {
            println!("{line}");
            last = line;
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    println!("{n} polls in {secs} s, peak gyro rate {peak_gyro:.3} rad/s");
}

/// The `--ds5` probe: raw SDL calls, so nothing here depends on `SdlPad` (Valve ids only).
#[cfg(feature = "sdl")]
fn ds5(secs: f32) {
    use rs3_pad::ds5::input::{probe_summary, SdlHas};
    use sdl3_sys::gamepad as g;
    use sdl3_sys::sensor::{SDL_SENSOR_ACCEL, SDL_SENSOR_GYRO};
    use std::ffi::{c_char, CStr, CString};

    fn text(p: *const c_char) -> String {
        if p.is_null() {
            "(none)".into()
        } else {
            // SAFETY: SDL returns a NUL-terminated string that outlives this call.
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }

    // Set before init: the same hints the engine will use.
    for (k, v) in [
        ("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1"),
        ("SDL_JOYSTICK_HIDAPI_PS5", "0"),
        ("SDL_JOYSTICK_HIDAPI_PS5_PLAYER_LED", "0"),
    ] {
        let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
        // SAFETY: valid NUL-terminated strings.
        unsafe { sdl3_sys::hints::SDL_SetHint(k.as_ptr(), v.as_ptr()) };
    }
    // SAFETY: plain SDL calls; the subsystem stays initialised until the end of this function.
    unsafe {
        if !sdl3_sys::init::SDL_Init(sdl3_sys::init::SDL_INIT_GAMEPAD) {
            return println!("sdl: init failed: {}", text(sdl3_sys::error::SDL_GetError()));
        }
        println!("sdl version {}", sdl3_sys::version::SDL_GetVersion());
    }
    let mut n = 0;
    // SAFETY: `n` is a valid out pointer; the returned array is freed below.
    let ids = unsafe { g::SDL_GetGamepads(&mut n) };
    let mut raw: *mut g::SDL_Gamepad = std::ptr::null_mut();
    for i in 0..usize::try_from(n).unwrap_or(0) {
        // SAFETY: `i < n`.
        let id = unsafe { *ids.add(i) };
        // SAFETY: plain query by id.
        let vendor = unsafe { g::SDL_GetGamepadVendorForID(id) };
        println!("gamepad id {id}: vendor {vendor:#06x}");
        if vendor == 0x054C && raw.is_null() {
            // SAFETY: `id` came from SDL_GetGamepads.
            raw = unsafe { g::SDL_OpenGamepad(id) };
        }
    }
    // SAFETY: allocated by SDL.
    unsafe { sdl3_sys::stdinc::SDL_free(ids.cast()) };
    if raw.is_null() {
        return println!("sdl: no gamepad with vendor 0x054c opened ({n} gamepad(s) seen)");
    }
    // SAFETY: `raw` is the live handle opened above; every call below borrows it.
    unsafe {
        println!("name: {}", text(g::SDL_GetGamepadName(raw)));
        println!("path: {}", text(g::SDL_GetGamepadPath(raw)));
        let gyro_sensor = g::SDL_GamepadHasSensor(raw, SDL_SENSOR_GYRO);
        let accel_sensor = g::SDL_GamepadHasSensor(raw, SDL_SENSOR_ACCEL);
        println!("sensors: gyro {gyro_sensor}, accel {accel_sensor}");
        if gyro_sensor {
            g::SDL_SetGamepadSensorEnabled(raw, SDL_SENSOR_GYRO, true);
        }
        let pads = g::SDL_GetNumGamepadTouchpads(raw);
        let fingers: Vec<i32> = (0..pads).map(|p| g::SDL_GetNumGamepadTouchpadFingers(raw, p)).collect();
        println!("touchpads: {pads}, fingers per touchpad {fingers:?}");
        println!(
            "has buttons: TOUCHPAD {}, MISC1 {}",
            g::SDL_GamepadHasButton(raw, g::SDL_GAMEPAD_BUTTON_TOUCHPAD),
            g::SDL_GamepadHasButton(raw, g::SDL_GAMEPAD_BUTTON_MISC1)
        );
    }
    let label_of = |pos| {
        // SAFETY: `raw` is live.
        match unsafe { g::SDL_GetGamepadButtonLabel(raw, pos) } {
            g::SDL_GAMEPAD_BUTTON_LABEL_A => "A",
            g::SDL_GAMEPAD_BUTTON_LABEL_B => "B",
            g::SDL_GAMEPAD_BUTTON_LABEL_X => "X",
            g::SDL_GAMEPAD_BUTTON_LABEL_Y => "Y",
            g::SDL_GAMEPAD_BUTTON_LABEL_CROSS => "CROSS",
            g::SDL_GAMEPAD_BUTTON_LABEL_CIRCLE => "CIRCLE",
            g::SDL_GAMEPAD_BUTTON_LABEL_SQUARE => "SQUARE",
            g::SDL_GAMEPAD_BUTTON_LABEL_TRIANGLE => "TRIANGLE",
            _ => "UNKNOWN",
        }
    };
    let labels = [
        label_of(g::SDL_GAMEPAD_BUTTON_SOUTH),
        label_of(g::SDL_GAMEPAD_BUTTON_EAST),
        label_of(g::SDL_GAMEPAD_BUTTON_WEST),
        label_of(g::SDL_GAMEPAD_BUTTON_NORTH),
    ];
    println!("labels (south, east, west, north): {labels:?}");
    // evdev nodes of the pad (HID 054C:0CE6), by name.
    if let Ok(dir) = std::fs::read_dir("/sys/class/input") {
        let mut nodes: Vec<_> = dir.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("event")).collect();
        nodes.sort_by_key(|e| e.file_name());
        for e in nodes {
            let dev = e.path().join("device");
            let uevent = std::fs::read_to_string(dev.join("device/uevent"))
                .or_else(|_| std::fs::read_to_string(dev.join("uevent")))
                .unwrap_or_default();
            let hid = uevent.to_uppercase().contains("054C:00000CE6");
            let name = std::fs::read_to_string(dev.join("name")).unwrap_or_default();
            if hid || name.contains("DualSense") {
                println!("evdev {}: {}", e.file_name().to_string_lossy(), name.trim());
            }
        }
    }

    let (mut peak_gyro, mut saw_touch, mut saw_click, mut saw_mute) = (0.0_f32, false, false, false);
    let start = std::time::Instant::now();
    let mut last = String::new();
    while start.elapsed().as_secs_f32() < secs {
        // SAFETY: `raw` is live; all out pointers are valid locals.
        let line = unsafe {
            g::SDL_UpdateGamepads();
            let mut d = [0.0_f32; 3];
            let mut gyro = None;
            if g::SDL_GetGamepadSensorData(raw, SDL_SENSOR_GYRO, d.as_mut_ptr(), 3) {
                peak_gyro = peak_gyro.max(d.iter().fold(0.0_f32, |m, v| m.max(v.abs())));
                gyro = Some(d);
            }
            let mut fingers = String::new();
            for f in 0..2 {
                let (mut down, mut x, mut y, mut p) = (false, 0.0_f32, 0.0_f32, 0.0_f32);
                let ok = g::SDL_GetGamepadTouchpadFinger(raw, 0, f, &mut down, &mut x, &mut y, &mut p);
                saw_touch |= ok && down;
                fingers += &format!(" f{f}({} {x:.2},{y:.2})", u8::from(ok && down));
            }
            let b = |btn| g::SDL_GetGamepadButton(raw, btn);
            let (tp, m1, guide) = (
                b(g::SDL_GAMEPAD_BUTTON_TOUCHPAD),
                b(g::SDL_GAMEPAD_BUTTON_MISC1),
                b(g::SDL_GAMEPAD_BUTTON_GUIDE),
            );
            saw_click |= tp;
            saw_mute |= m1;
            let gyro = gyro.map_or("none".to_string(), |d| format!("{:+.2},{:+.2},{:+.2}", d[0], d[1], d[2]));
            format!("gyro {gyro}{fingers} TOUCHPAD {} MISC1 {} GUIDE {}", u8::from(tp), u8::from(m1), u8::from(guide))
        };
        if line != last {
            println!("{line}");
            last = line;
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    println!("peak gyro rate {peak_gyro:.3} rad/s");
    let has = SdlHas { gyro: peak_gyro > 0.05, touch: saw_touch, touch_click: saw_click, mute: saw_mute };
    println!("{}", probe_summary(has, labels));
    // SAFETY: `raw` is still live.
    unsafe { g::SDL_CloseGamepad(raw) };
}

#[cfg(not(feature = "sdl"))]
fn main() {
    eprintln!("build with --features sdl");
}
