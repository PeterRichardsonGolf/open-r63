//! The menus' SDL reader against virtual pads. Needs the `sdl` feature and libSDL3 at run time; no
//! real pad is touched, but one that is connected is opened as well.
#![cfg(feature = "sdl")]

use rs3_pad::PadState;
use rs3_pad::menu::{Act, PadKind, PadMenu, PadNow};
use rs3_pad::sdl::MenuPads;
use sdl3_sys::joystick as joy;

fn plug(vendor: u16, product: u16) -> joy::SDL_JoystickID {
    let desc = joy::SDL_VirtualJoystickDesc {
        r#type: joy::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
        vendor_id: vendor,
        product_id: product,
        naxes: 6,
        nbuttons: 15,
        name: c"virtual pad".as_ptr(),
        ..Default::default()
    };
    // SAFETY: `desc` outlives the call; SDL copies it.
    let id = unsafe { joy::SDL_AttachVirtualJoystick(&desc) };
    assert_ne!(id.0, 0, "virtual pad attached");
    id
}

fn press(id: joy::SDL_JoystickID, button: i32, down: bool) {
    // SAFETY: the pad is open in the reader, so SDL has a live handle for its id.
    unsafe {
        let handle = joy::SDL_GetJoystickFromID(id);
        assert!(!handle.is_null());
        assert!(joy::SDL_SetJoystickVirtualButton(handle, button, down));
        joy::SDL_UpdateJoysticks();
    }
}

fn is_open(id: joy::SDL_JoystickID) -> bool {
    // SAFETY: SDL is running; it has a handle only for a pad that is open.
    unsafe { !joy::SDL_GetJoystickFromID(id).is_null() }
}

/// Until a pad that was just opened is listened to.
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(120));
}

// One test: SDL is initialised from one thread.
#[test]
fn any_pad_is_read_plugged_and_unplugged() {
    for round in 0..2 {
        let mut pads = MenuPads::open().expect("SDL");
        let strangers = pads.poll(true).len();
        let first = plug(0x045E, 0x028E);
        let polled = pads.poll(true);
        assert_eq!(
            polled.len(),
            strangers + 1,
            "round {round}: a pad plugged in later"
        );
        let (_, now, state) = polled.iter().find(|p| p.0 == first.0).unwrap();
        assert_eq!((now.kind, now.game_supports), (PadKind::Other, false));
        assert!(state.is_none(), "it has reported nothing yet");

        let second = plug(0x28DE, 0x1302);
        pads.poll(true);
        settle();
        let of = |polled: &[(u32, PadNow, Option<PadState>)], id: joy::SDL_JoystickID| {
            polled.iter().find(|p| p.0 == id.0).cloned().unwrap()
        };
        let mut menu = PadMenu::default();
        let polled = pads.poll(true);
        assert_eq!(menu.update(0.0, &of(&polled, first).2.unwrap()), []);
        // A tap that is over before the next look.
        press(first, 0, true);
        press(first, 0, false);
        press(second, 1, true);
        let polled = pads.poll(true);
        let state = of(&polled, first).2.unwrap();
        assert_eq!(menu.update(0.1, &state), [Act::Activate]);
        let (_, now, state) = of(&polled, second);
        assert_eq!(now.kind, PadKind::SteamController);
        assert!(now.game_supports);
        assert_eq!(state.unwrap().edges.len(), 1, "only its own");

        // Another window is in front: a Steam Controller is the desktop's mouse again.
        let looks = pads.lizard.looks;
        assert!(looks > 0);
        let polled = pads.poll(false);
        assert!(!is_open(second) && is_open(first));
        assert!(of(&polled, second).2.is_none() && of(&polled, first).2.is_none());
        // One that is plugged in there is not taken, and none is taken back.
        let third = plug(0x28DE, 0x1302);
        for _ in 0..3 {
            let polled = pads.poll(false);
            assert_eq!(polled.len(), strangers + 3);
            settle();
        }
        assert!(!is_open(second) && !is_open(third));
        assert_eq!(pads.lizard.looks, looks);
        // One that is not open is missed when it goes.
        // SAFETY: a virtual pad of ours.
        unsafe {
            joy::SDL_DetachVirtualJoystick(third);
        }
        assert_eq!(pads.poll(false).len(), strangers + 2);

        // In front again. What is held then is no press.
        let polled = pads.poll(true);
        assert!(is_open(second));
        assert_eq!(pads.lizard.looks, looks + 1);
        assert!(of(&polled, second).2.is_none());
        press(second, 0, true);
        settle();
        let mut menu = PadMenu::default();
        let state = of(&pads.poll(true), second).2.unwrap();
        assert_ne!(state.buttons, 0);
        assert_eq!(menu.update(0.0, &state), []);

        // Another Steam Controller: its keys and mouse are looked for too.
        let looks = pads.lizard.looks;
        let third = plug(0x28DE, 0x1302);
        pads.poll(true);
        assert_eq!(pads.lizard.looks, looks + 1);
        assert!(is_open(third));
        // SAFETY: virtual pads of ours.
        unsafe {
            joy::SDL_DetachVirtualJoystick(third);
            joy::SDL_DetachVirtualJoystick(first);
        }
        assert!(pads.poll(true).iter().all(|p| p.0 != first.0), "unplugged");
        // SAFETY: as above.
        unsafe {
            joy::SDL_DetachVirtualJoystick(second);
        }
        assert_eq!(pads.poll(true).len(), strangers);
    }
}
