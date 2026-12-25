//! Steam hides the real pads from the programs that it starts, through the environment. The game's
//! reader empties that list for its own SDL and changes the list for nobody else. It has no test harness, so
//! it is the only thread and may set the environment.

#[cfg(not(feature = "sdl"))]
fn main() {}

#[cfg(feature = "sdl")]
fn main() {
    use rs3_pad::virtual_pad::{SONY, STEAM, XBOX};

    let list = |ids: &[(u16, u16)]| {
        let one = |(v, p): &(u16, u16)| format!("{v:#06x}/{p:#06x}");
        ids.iter().map(one).collect::<Vec<_>>().join(",")
    };
    let set = [
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES", list(&[XBOX, STEAM])),
        ("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", list(&[SONY])),
    ];
    for (name, value) in &set {
        // SAFETY: this is the only thread.
        unsafe { std::env::set_var(name, value) };
    }
    let _pads = rs3_pad::sdl::Pads::start().expect("SDL");
    // SDL asks this list for the devices of the system, and not for virtual pads.
    for (name, _) in &set {
        assert_eq!(sdl3::hint::get(name).unwrap_or_default(), "", "{name}");
    }
    for (name, value) in &set {
        assert_eq!(std::env::var(name).as_ref(), Ok(value), "a child's list");
    }
    println!("test the_ignore_list_is_cleared_for_our_process_only ... ok");
}
