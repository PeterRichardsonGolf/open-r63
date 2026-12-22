//! The menus' SDL reader against virtual pads. Needs the `sdl` feature and libSDL3 at run time; no
//! real pad is touched, but one that is connected is opened as well.
#![cfg(feature = "sdl")]

use rs3_pad::menu::{Act, PadKind, PadMenu};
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

// One test: SDL is initialised from one thread.
#[test]
fn any_pad_is_read_plugged_and_unplugged() {
    for round in 0..2 {
        let mut pads = MenuPads::open().expect("SDL");
        let strangers = pads.poll().len();
        let first = plug(0x045E, 0x028E);
        let polled = pads.poll();
        assert_eq!(
            polled.len(),
            strangers + 1,
            "round {round}: a pad plugged in later"
        );
        let (_, now, state) = polled.iter().find(|p| p.0 == first.0).unwrap();
        assert_eq!((now.kind, now.game_supports), (PadKind::Other, false));

        let mut menu = PadMenu::default();
        assert_eq!(menu.update(0.0, state), []);
        let second = plug(0x28DE, 0x1302);
        pads.poll();
        // A tap that is over before the next look.
        press(first, 0, true);
        press(first, 0, false);
        press(second, 1, true);
        let polled = pads.poll();
        let of = |id: joy::SDL_JoystickID| polled.iter().find(|p| p.0 == id.0).unwrap();
        assert_eq!(menu.update(0.1, &of(first).2), [Act::Activate]);
        assert_eq!(of(second).1.kind, PadKind::SteamController);
        assert!(of(second).1.game_supports);
        assert_eq!(of(second).2.edges.len(), 1, "only its own");
        // Another Steam Controller: its keys and mouse are looked for too.
        let looks = pads.lizard.looks;
        assert!(looks > 0);
        let third = plug(0x28DE, 0x1302);
        pads.poll();
        assert_eq!(pads.lizard.looks, looks + 1);
        // SAFETY: a virtual pad of ours.
        unsafe {
            joy::SDL_DetachVirtualJoystick(third);
        }

        // SAFETY: both ids are virtual pads of ours.
        unsafe {
            joy::SDL_DetachVirtualJoystick(first);
        }
        assert!(pads.poll().iter().all(|p| p.0 != first.0), "unplugged");
        unsafe {
            joy::SDL_DetachVirtualJoystick(second);
        }
        assert_eq!(pads.poll().len(), strangers);
    }
}
