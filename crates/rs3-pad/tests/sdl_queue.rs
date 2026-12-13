//! The SDL reader against a virtual Steam Controller: its reports keep arriving however long the
//! pad is used. Needs the `sdl` feature and libSDL3 at run time; no real pad is touched.
#![cfg(feature = "sdl")]

use rs3_pad::sdl::SdlPad;
use sdl3_sys::events as ev;
use sdl3_sys::joystick as joy;
use sdl3_sys::sensor::SDL_SENSOR_GYRO;

/// Events of any type sitting in SDL's queue.
fn queued() -> i32 {
    // SAFETY: a null buffer with PEEK only counts.
    unsafe {
        ev::SDL_PeepEvents(
            std::ptr::null_mut(),
            0,
            ev::SDL_PEEKEVENT,
            ev::SDL_EVENT_FIRST.into(),
            ev::SDL_EVENT_LAST.into(),
        )
    }
}

// One test: SDL is initialised once, from one thread.
#[test]
fn a_pad_in_use_for_a_long_session_still_reports_every_frame() {
    let sdl = sdl3::init().expect("SDL init");
    let _gamepads = sdl.gamepad().expect("gamepad subsystem");

    let sensors = [joy::SDL_VirtualJoystickSensorDesc {
        r#type: SDL_SENSOR_GYRO,
        rate: 250.0,
    }];
    let name = c"virtual Steam Controller";
    let desc = joy::SDL_VirtualJoystickDesc {
        r#type: joy::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
        vendor_id: 0x28DE,
        product_id: 0x1302,
        naxes: 6,
        nbuttons: 18,
        nsensors: 1,
        sensors: sensors.as_ptr(),
        name: name.as_ptr(),
        ..Default::default()
    };
    // SAFETY: `desc` and what it points to outlive the call; SDL copies them.
    let id = unsafe { joy::SDL_AttachVirtualJoystick(&desc) };
    assert_ne!(id.0, 0, "virtual pad attached");

    let mut pad = SdlPad::open().expect("SDL").expect("the virtual Steam Controller is found");
    assert!(pad.has_gyro, "the virtual pad has a gyro");
    // SAFETY: `id` is the attached virtual joystick; this handle only feeds it values.
    let handle = unsafe { joy::SDL_OpenJoystick(id) };
    assert!(!handle.is_null());

    // A pad in use: the sticks and triggers move every frame and the gyro reports. Each frame
    // leaves SDL joystick-level events (axis motion, update complete) besides the gamepad ones;
    // 12 000 frames make well over the queue's 65 535 if nothing removes them.
    const FRAMES: u32 = 12_000;
    let mut late_frames_without_heartbeat = 0;
    let mut max_queued = 0;
    for k in 0..FRAMES {
        let v: i16 = if k % 2 == 0 { 9000 } else { -9000 };
        // SAFETY: `handle` is the open virtual joystick; `g` holds the three gyro values.
        unsafe {
            for axis in 0..6 {
                joy::SDL_SetJoystickVirtualAxis(handle, axis, v);
            }
            let g = [0.01_f32 * v as f32, 0.0, 0.0];
            joy::SDL_SendJoystickVirtualSensorData(
                handle,
                SDL_SENSOR_GYRO,
                u64::from(k) * 4_000_000,
                g.as_ptr(),
                3,
            );
        }
        assert!(pad.poll().is_some(), "the virtual pad stays connected");
        let hearts = pad.take_reports().iter().filter(|r| r.1).count();
        if k >= FRAMES - 1000 && hearts == 0 {
            late_frames_without_heartbeat += 1;
        }
        max_queued = max_queued.max(queued());
    }
    assert_eq!(
        late_frames_without_heartbeat, 0,
        "gyro reports still arrive late in the session (queue at most {max_queued} events)"
    );
    assert!(max_queued < 1000, "SDL's queue stays small: at most {max_queued} events");

    // SAFETY: the handle is ours; detaching removes the virtual pad.
    unsafe {
        joy::SDL_CloseJoystick(handle);
        joy::SDL_DetachVirtualJoystick(id);
    }
}
