//! The game's SDL reader against virtual pads: one pad drives the game at a time. Needs the `sdl`
//! feature and libSDL3 at run time. A real pad that is connected is opened as well: do not touch it.
#![cfg(feature = "sdl")]

use rs3_pad::PadState;
use rs3_pad::choose::PadPin;
use rs3_pad::detect::Kind;
use rs3_pad::layout::Btn;
use rs3_pad::sdl::{Pads, Polled};
use sdl3_sys::joystick as joy;

fn plug(vendor: u16, product: u16) -> joy::SDL_JoystickID {
    let desc = joy::SDL_VirtualJoystickDesc {
        r#type: joy::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16,
        vendor_id: vendor,
        product_id: product,
        naxes: 6,
        nbuttons: 18,
        name: c"virtual pad".as_ptr(),
        ..Default::default()
    };
    // SAFETY: `desc` outlives the call; SDL copies it.
    let id = unsafe { joy::SDL_AttachVirtualJoystick(&desc) };
    assert_ne!(id.0, 0, "virtual pad attached");
    id
}

fn unplug(id: joy::SDL_JoystickID) {
    // SAFETY: a virtual pad of ours.
    unsafe { joy::SDL_DetachVirtualJoystick(id) };
}

fn is_open(id: joy::SDL_JoystickID) -> bool {
    // SAFETY: SDL is running; it has a handle only for a pad that is open.
    unsafe { !joy::SDL_GetJoystickFromID(id).is_null() }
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

fn kind(pads: &Pads) -> Option<Kind> {
    pads.current().map(|p| p.kind)
}

fn state(polled: Polled) -> PadState {
    match polled {
        Polled::State(s) => s,
        other => panic!("no state: {other:?}"),
    }
}

const XBOX: (u16, u16) = (0x045E, 0x028E);
const STEAM: (u16, u16) = (0x28DE, 0x1302);
const COPY: (u16, u16) = (0x28DE, 0x11FF);

// One test: SDL is initialised from one thread.
#[test]
fn one_pad_at_a_time_drives_the_game() {
    let auto = PadPin::Auto;
    let mut pads = Pads::start().expect("SDL");
    if pads.any(auto) {
        eprintln!("a real pad is connected: nothing is tested");
        return;
    }
    assert!(matches!(pads.poll(auto), Polled::None));

    // Steam's copy, while there is nothing else.
    let copy = plug(COPY.0, COPY.1);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::SteamVirtual));
    assert_eq!(state(pads.poll(auto)).buttons, 0);

    // A real pad that is plugged in later. The copy is closed.
    let xbox = plug(XBOX.0, XBOX.1);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::Gamepad));
    assert!(is_open(xbox) && !is_open(copy));

    // A second one changes nothing until it is used, and its first press is not lost.
    let steam = plug(STEAM.0, STEAM.1);
    for _ in 0..3 {
        state(pads.poll(auto));
    }
    press(xbox, 0, true);
    let s = state(pads.poll(auto));
    assert_eq!(s.edges.len(), 1);
    assert_eq!(s.buttons.count_ones(), 1);
    press(steam, 9, true);
    state(pads.poll(auto));
    assert_eq!(
        kind(&pads),
        Some(Kind::Gamepad),
        "the first one is still held"
    );
    press(steam, 9, false);
    press(xbox, 0, false);
    assert_eq!(state(pads.poll(auto)).edges.len(), 1, "only its own");
    press(steam, 9, true);
    press(steam, 9, false);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::Wired));
    let s = state(pads.poll(auto));
    let tap: Vec<bool> = s.edges.iter().map(|e| e.1).collect();
    assert_eq!(tap, [true, false]);
    assert!(state(pads.poll(auto)).edges.is_empty());

    // The numbers of a Steam Controller's own buttons mean nothing on another pad.
    press(steam, 17, true);
    assert_ne!(state(pads.poll(auto)).buttons & Btn::LPadClick.bit(), 0);
    press(steam, 17, false);
    state(pads.poll(auto));
    press(xbox, 17, true);
    press(xbox, 0, true);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(state(pads.poll(auto)).buttons & Btn::LPadClick.bit(), 0);
    press(xbox, 17, false);
    press(xbox, 0, false);
    state(pads.poll(auto));

    // Pinned: the other kind is not even opened, so it stays the desktop's.
    assert!(matches!(pads.poll(PadPin::Steam), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::Wired));
    assert!(!is_open(xbox));
    assert!(matches!(pads.poll(PadPin::Gamepad), Polled::Changed));
    assert!(is_open(xbox) && !is_open(steam));

    // Unplugged: the next one, and at last nothing. Steam's copy only then.
    unplug(xbox);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::Wired));
    unplug(steam);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), Some(Kind::SteamVirtual));
    unplug(copy);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    assert_eq!(kind(&pads), None);
    assert!(matches!(pads.poll(auto), Polled::None));
    assert!(!pads.any(auto));
    // It is found again without a new start.
    let again = plug(XBOX.0, XBOX.1);
    assert!(matches!(pads.poll(auto), Polled::Changed));
    unplug(again);
}
