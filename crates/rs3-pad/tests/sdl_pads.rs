//! The game's SDL reader against virtual pads: one pad drives the game at a time. Needs the `sdl`
//! feature and libSDL3 at run time. It has no test harness, so it is the only thread and may set
//! the environment. It tests nothing, and says so, while a wired Steam Controller is plugged in.

#[cfg(not(feature = "sdl"))]
fn main() {}

#[cfg(feature = "sdl")]
fn main() {
    // Set for a second run of this program, which finds a Steam Controller.
    const PLUGGED: &str = "RS3_TEST_PLUGGED";
    let plugged = std::env::var_os(PLUGGED).is_some();
    if !plugged {
        let again = std::process::Command::new(std::env::current_exe().unwrap())
            .env(PLUGGED, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(again.status.success(), "{:?} {said}", again.status);
        assert!(said.contains("skipped: "), "{said}");
        assert!(!said.contains("... ok"), "{said}");
    }
    // SAFETY: this is the only thread.
    unsafe { std::env::set_var(rs3_pad::sdl::ALLOW_STEAM_COPY, "1") };
    rs3_pad::virtual_pad::hide_real_pads();
    let mut pads = rs3_pad::sdl::Pads::start().expect("SDL");
    if plugged {
        rs3_pad::virtual_pad::VirtualPad::plug(rs3_pad::virtual_pad::STEAM);
    }
    if pads.any(rs3_pad::choose::PadPin::Auto) {
        println!("skipped: a pad is plugged in that these tests cannot tell from their own ones,");
        println!(
            "such as a wired Steam Controller. NOTHING WAS TESTED: unplug it and run them again."
        );
        return;
    }
    tests::before_the_first_frame_nothing_opens_a_steam_controller(&mut pads);
    // As with the usual harness, an argument picks the tests by name.
    let wanted = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let mut passed = 0;
    for (name, test) in tests::ALL {
        if wanted.as_ref().is_none_or(|w| name.contains(w)) {
            test(&mut pads);
            println!("test {name} ... ok");
            passed += 1;
        }
    }
    tests::an_error_gives_the_pad_back(pads);
    println!("test result: ok. {passed} passed, and the end by an error");
}

#[cfg(feature = "sdl")]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use rs3_pad::choose::{ECHO_SECS, PadPin};
    use rs3_pad::detect::Kind;
    use rs3_pad::layout::Btn;
    use rs3_pad::mapper::{Mapper, MapperCfg, Move};
    use rs3_pad::sdl::{Pads, Polled};
    use rs3_pad::virtual_pad::{COPY, SONY, STEAM, VirtualPad, XBOX, XBOX_2, gyro_is_on};
    use rs3_pad::{Out, PadState};

    type Test = fn(&mut Pads);
    pub const ALL: [(&str, Test); 18] = [
        ("one_pad_at_a_time", one_pad_at_a_time),
        ("the_pin_and_steams_copy", the_pin_and_steams_copy),
        (
            "a_copy_that_tells_late_is_dropped",
            a_copy_that_tells_late_is_dropped,
        ),
        (
            "a_copy_that_tells_nothing_adds_no_shot",
            a_copy_that_tells_nothing_adds_no_shot,
        ),
        (
            "a_late_frame_lets_no_copy_through",
            a_late_frame_lets_no_copy_through,
        ),
        (
            "a_refused_press_is_not_replayed",
            a_refused_press_is_not_replayed,
        ),
        (
            "a_pad_that_is_no_copy_takes_over_at_once",
            a_pad_that_is_no_copy_takes_over_at_once,
        ),
        (
            "a_press_wins_over_a_held_button",
            a_press_wins_over_a_held_button,
        ),
        (
            "the_press_that_takes_over_works_once",
            the_press_that_takes_over_works_once,
        ),
        ("moves_come_with_their_times", moves_come_with_their_times),
        (
            "without_focus_a_steam_controller_is_the_desktops",
            without_focus_a_steam_controller_is_the_desktops,
        ),
        (
            "what_was_pressed_without_focus_is_nothing",
            what_was_pressed_without_focus_is_nothing,
        ),
        (
            "a_steam_controller_that_comes_without_focus_is_taken_as_one_that_was_there",
            a_steam_controller_that_comes_without_focus_is_taken_as_one_that_was_there,
        ),
        (
            "nothing_opens_a_steam_controller_without_focus",
            nothing_opens_a_steam_controller_without_focus,
        ),
        (
            "a_steam_controller_that_is_wanted_again_waits_for_its_key_to_go_up",
            a_steam_controller_that_is_wanted_again_waits_for_its_key_to_go_up,
        ),
        (
            "a_copy_beside_an_excluded_pad_gives_advice_when_it_tells",
            a_copy_beside_an_excluded_pad_gives_advice_when_it_tells,
        ),
        (
            "time_without_focus_gives_no_advice",
            time_without_focus_gives_no_advice,
        ),
        (
            "a_pad_that_cannot_be_had_gives_one_advice",
            a_pad_that_cannot_be_had_gives_one_advice,
        ),
    ];

    const AUTO: PadPin = PadPin::Auto;

    fn kind(pads: &Pads) -> Option<Kind> {
        pads.current().map(|p| p.kind)
    }

    fn state(polled: Polled) -> PadState {
        match polled {
            Polled::State(s) => s,
            other => panic!("no state: {other:?}"),
        }
    }

    /// The first state of the pad that takes over, if there is one.
    fn changed(polled: Polled) -> Option<PadState> {
        match polled {
            Polled::Changed(first) => first,
            other => panic!("no change: {other:?}"),
        }
    }

    /// Past the time in which a second pad may repeat the first.
    fn pause() {
        std::thread::sleep(Duration::from_secs_f64(ECHO_SECS + 0.05));
    }

    /// Unplugs all, so that the next test starts with nothing.
    fn clear(pads: &mut Pads, plugged: &[VirtualPad]) {
        plugged.iter().for_each(|p| p.unplug());
        pads.poll(AUTO);
        assert!(matches!(pads.poll(AUTO), Polled::None));
        assert!(!pads.any(AUTO));
    }

    /// Polls until the pad says something again.
    fn wake(pads: &mut Pads) -> PadState {
        for _ in 0..100 {
            if let Polled::State(s) = pads.poll(AUTO) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no pad after a second");
    }

    fn without_focus_a_steam_controller_is_the_desktops(pads: &mut Pads) {
        let xbox = VirtualPad::plug(XBOX);
        let copy = VirtualPad::plug(COPY);
        let steam = VirtualPad::with_gyro(STEAM);
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::Wired));
        assert!(steam.is_open() && gyro_is_on());
        for _ in 0..3 {
            pads.rest();
            assert!(!steam.is_open(), "SDL holds no mode of a closed pad");
            assert!(!gyro_is_on());
            assert!(!copy.is_open(), "it does not come in its place");
            assert_eq!(pads.lizard.held(), 0);
        }
        let looks = pads.lizard.looks;
        assert!(pads.any(AUTO), "it is still there");
        assert!(!steam.is_open(), "and still the desktop's");
        // Back. It stays the pad that drives the game.
        wake(pads);
        assert!(
            pads.lizard.looks > looks,
            "its desktop devices are taken again"
        );
        assert_eq!(kind(pads), Some(Kind::Wired));
        assert!(steam.is_open() && gyro_is_on() && !copy.is_open());
        steam.press(0, true);
        assert_eq!(state(pads.poll(AUTO)).edges.len(), 1, "it works");
        steam.press(0, false);
        // Held while it is opened again, and the next frame is a late one.
        pads.rest();
        assert!(matches!(pads.poll(AUTO), Polled::None));
        assert!(steam.is_open());
        steam.press(0, true);
        std::thread::sleep(Duration::from_millis(150));
        assert!(matches!(pads.poll(AUTO), Polled::None));
        let s = state(pads.poll(AUTO));
        assert_eq!((s.edges.len(), s.buttons), (0, Btn::South.bit()));
        // Unplugged meanwhile.
        pads.rest();
        steam.unplug();
        pads.rest();
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::Gamepad));
        clear(pads, &[xbox, copy]);
    }

    fn what_was_pressed_without_focus_is_nothing(pads: &mut Pads) {
        let first = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        let second = VirtualPad::plug(SONY);
        state(pads.poll(AUTO));
        pads.rest();
        first.press(0, true);
        first.press(0, false);
        pads.rest();
        first.press(1, true);
        second.press(0, true);
        second.axis(5, 1.0);
        // These two come after the last frame without focus.
        let s = state(pads.poll(AUTO));
        assert_eq!((s.edges.len(), s.moves.len()), (0, 0));
        assert_eq!(s.buttons, Btn::East.bit(), "still down, for the mapper");
        assert_eq!(kind(pads), Some(Kind::Gamepad));
        assert!(pads.current().is_some_and(|p| p.name == "virtual pad"));
        first.press(1, false);
        assert_eq!(state(pads.poll(AUTO)).edges.len(), 1);
        // A new press takes over as ever.
        second.press(0, false);
        second.press(0, true);
        changed(pads.poll(AUTO));
        clear(pads, &[first, second]);
    }

    fn a_steam_controller_that_comes_without_focus_is_taken_as_one_that_was_there(pads: &mut Pads) {
        // A is held: that brought the window to the front.
        for (rests, down) in [(true, false), (false, true)] {
            if rests {
                pads.rest();
            }
            let was = pads.own_key_down;
            if down {
                pads.own_key_down = || true;
            }
            let steam = VirtualPad::plug(STEAM);
            let looks = pads.lizard.looks;
            if down {
                // The desktop has to see the key go up first.
                for _ in 0..20 {
                    assert!(matches!(pads.poll(AUTO), Polled::None));
                    assert!(!steam.is_open(), "its key is still down");
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert_eq!(pads.lizard.looks, looks, "and its devices are the desktop's");
                pads.own_key_down = || false;
                std::thread::sleep(Duration::from_millis(60));
            }
            assert!(matches!(pads.poll(AUTO), Polled::None), "not in this frame");
            assert!(pads.lizard.looks > looks, "its devices come first");
            assert!(steam.is_open());
            steam.press(0, true);
            std::thread::sleep(Duration::from_millis(150));
            assert!(matches!(pads.poll(AUTO), Polled::None));
            let s = changed(pads.poll(AUTO)).expect("its first state");
            assert_eq!((s.edges.len(), s.buttons), (0, Btn::South.bit()));
            assert_eq!((kind(pads), pads.taken_with()), (Some(Kind::Wired), 0));
            pads.own_key_down = was;
            clear(pads, &[steam]);
        }
    }

    /// The game asks for pads before its window is there. The focus comes with the first frame.
    pub fn before_the_first_frame_nothing_opens_a_steam_controller(pads: &mut Pads) {
        let steam = VirtualPad::plug(STEAM);
        assert!(pads.any(AUTO), "it is there");
        assert!(!steam.is_open(), "for the desktop");
        wake(pads);
        assert!(steam.is_open());
        clear(pads, &[steam]);
    }

    /// The first poll with the focus takes the pad, and its desktop devices before that.
    fn wakes(pads: &mut Pads, steam: &VirtualPad) {
        let looks = pads.lizard.looks;
        assert!(matches!(pads.poll(AUTO), Polled::None));
        assert!(steam.is_open() && pads.lizard.looks > looks);
        wake(pads);
        pads.rest();
        assert!(!steam.is_open());
    }

    fn nothing_opens_a_steam_controller_without_focus(pads: &mut Pads) {
        pads.rest();
        let steam = VirtualPad::plug(STEAM);
        assert!(pads.any(AUTO), "it is there");
        assert!(!steam.is_open(), "it came without focus");
        wakes(pads, &steam);
        // It was excluded for a moment.
        assert!(!pads.any(PadPin::Gamepad));
        assert!(pads.any(AUTO));
        assert!(!steam.is_open(), "it is allowed again");
        wakes(pads, &steam);
        clear(pads, &[steam]);
        // It could not be opened, and is tried again.
        let was = pads.refuses;
        pads.refuses = |id| id == REFUSES.load(Ordering::Relaxed);
        let steam = VirtualPad::plug(STEAM);
        REFUSES.store(steam.id(), Ordering::Relaxed);
        pads.poll(AUTO);
        pads.refuses = was;
        pads.rest();
        std::thread::sleep(rs3_pad::sdl::RETRY);
        assert!(pads.any(AUTO));
        assert!(!steam.is_open(), "it is tried again");
        wakes(pads, &steam);
        clear(pads, &[steam]);
    }

    /// With the focus: after a try that failed, and after it was excluded.
    fn a_steam_controller_that_is_wanted_again_waits_for_its_key_to_go_up(pads: &mut Pads) {
        let (refuses, key) = (pads.refuses, pads.own_key_down);
        for failed in [true, false] {
            let steam = VirtualPad::plug(STEAM);
            if failed {
                pads.refuses = |id| id == REFUSES.load(Ordering::Relaxed);
                REFUSES.store(steam.id(), Ordering::Relaxed);
                pads.poll(AUTO);
                pads.refuses = refuses;
            } else {
                pads.poll(PadPin::Gamepad);
            }
            assert!(!steam.is_open());
            pads.own_key_down = || true;
            if failed {
                std::thread::sleep(rs3_pad::sdl::RETRY);
            }
            for _ in 0..20 {
                pads.poll(AUTO);
                assert!(!steam.is_open(), "its key is still down (failed: {failed})");
                std::thread::sleep(Duration::from_millis(10));
            }
            pads.own_key_down = || false;
            std::thread::sleep(Duration::from_millis(60));
            pads.poll(AUTO);
            assert!(steam.is_open());
            pads.own_key_down = key;
            wake(pads);
            clear(pads, &[steam]);
        }
    }

    /// Whether there is advice in the next 3.5 s; it takes 3.
    fn advises(pads: &mut Pads, pin: PadPin) -> bool {
        pads.advised = false;
        let mut heard = false;
        for _ in 0..35 {
            pads.poll(pin);
            heard |= pads.take_advice().is_some();
            std::thread::sleep(Duration::from_millis(100));
        }
        pads.advised = false;
        heard
    }

    fn a_copy_beside_an_excluded_pad_gives_advice_when_it_tells(pads: &mut Pads) {
        let real = pads.steam_handle;
        pads.steam_handle = |id| u64::from(id == MARKED.load(Ordering::Relaxed));
        let xbox = VirtualPad::plug(XBOX);
        // Steam's copy with the ids of the Steam Controller that it hides.
        let copy = VirtualPad::plug(STEAM);
        MARKED.store(copy.id(), Ordering::Relaxed);
        pads.poll(PadPin::Steam);
        pads.poll(PadPin::Steam);
        assert_eq!(kind(pads), Some(Kind::SteamVirtual));
        assert!(advises(pads, PadPin::Steam));
        pads.steam_handle = real;
        copy.unplug();
        // One that does not tell may be the copy of the pad that was excluded.
        xbox.unplug();
        let (steam, copy) = (VirtualPad::plug(STEAM), VirtualPad::plug(COPY));
        assert!(!advises(pads, PadPin::Gamepad));
        assert_eq!(kind(pads), Some(Kind::SteamVirtual));
        clear(pads, &[steam, copy]);
        // A pad that does not open is no trouble any more once it is excluded.
        let was = pads.refuses;
        pads.refuses = |id| id == REFUSES.load(Ordering::Relaxed);
        // It is tried now, after 2 s and after 4 s. The advice would come after 3 s.
        std::thread::sleep(rs3_pad::sdl::RETRY);
        let (xbox, steam) = (VirtualPad::plug(XBOX), VirtualPad::plug(STEAM));
        REFUSES.store(steam.id(), Ordering::Relaxed);
        let first = std::time::Instant::now();
        while first.elapsed() < Duration::from_millis(2500) {
            pads.poll(AUTO);
            assert_eq!(pads.take_advice(), None, "not yet");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!advises(pads, PadPin::Gamepad));
        pads.refuses = was;
        clear(pads, &[xbox, steam]);
    }

    fn time_without_focus_gives_no_advice(pads: &mut Pads) {
        pads.advised = false;
        let copy = VirtualPad::plug(COPY);
        pads.poll(AUTO);
        assert_eq!(pads.take_advice(), None, "not at once");
        for _ in 0..35 {
            pads.rest();
            std::thread::sleep(Duration::from_millis(100));
        }
        pads.poll(AUTO);
        assert_eq!(pads.take_advice(), None, "it may be back in a moment");
        assert!(advises(pads, AUTO), "it is not");
        clear(pads, &[copy]);
    }

    /// The pads that do not let themselves be opened.
    static REFUSES: AtomicU32 = AtomicU32::new(0);

    fn a_pad_that_cannot_be_had_gives_one_advice(pads: &mut Pads) {
        let was = pads.refuses;
        pads.refuses = |id| id == REFUSES.load(Ordering::Relaxed);
        // Longer than it takes to try again.
        let after = |pads: &mut Pads| {
            let mut heard = Vec::new();
            for _ in 0..50 {
                pads.poll(AUTO);
                heard.extend(pads.take_advice());
                std::thread::sleep(Duration::from_millis(100));
            }
            heard
        };
        let xbox = VirtualPad::plug(XBOX);
        assert_eq!(after(pads), Vec::<&str>::new());
        let steam = VirtualPad::plug(STEAM);
        REFUSES.store(steam.id(), Ordering::Relaxed);
        let advice = after(pads);
        assert_eq!(advice.len(), 1, "{advice:?}");
        assert!(advice[0].contains("Disable Steam Input"), "{advice:?}");
        assert!(!advice[0].contains('\n'));
        // Only Steam's copy is left, and the same again: it was said.
        steam.unplug();
        xbox.unplug();
        let copy = VirtualPad::plug(COPY);
        assert_eq!(after(pads), Vec::<&str>::new());
        assert!(advises(pads, AUTO), "the copy alone is a reason");
        pads.refuses = was;
        clear(pads, &[copy]);
    }

    /// The end of the program by an error: the pad is given back all the same.
    pub fn an_error_gives_the_pad_back(mut pads: Pads) {
        let steam = VirtualPad::with_gyro(STEAM);
        changed(pads.poll(AUTO));
        assert!(steam.is_open() && gyro_is_on());
        let end = std::panic::AssertUnwindSafe(move || {
            let _pads = pads;
            std::panic::resume_unwind(Box::new(()));
        });
        assert!(std::panic::catch_unwind(end).is_err());
        assert!(!gyro_is_on());
    }

    fn one_pad_at_a_time(pads: &mut Pads) {
        assert!(matches!(pads.poll(AUTO), Polled::None));
        let copy = VirtualPad::plug(COPY);
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::SteamVirtual));
        assert_eq!(state(pads.poll(AUTO)).buttons, 0);

        // A real pad that is plugged in later. The copy is closed.
        let xbox = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::Gamepad));
        assert!(xbox.is_open() && !copy.is_open());

        // A second one changes nothing until it is used, and its first press is not lost.
        let steam = VirtualPad::plug(STEAM);
        for _ in 0..3 {
            state(pads.poll(AUTO));
        }
        xbox.press(0, true);
        let s = state(pads.poll(AUTO));
        assert_eq!((s.edges.len(), s.buttons.count_ones()), (1, 1));
        xbox.press(0, false);
        assert_eq!(state(pads.poll(AUTO)).edges.len(), 1, "only its own");
        pause();
        steam.press(9, true);
        steam.press(9, false);
        let s = changed(pads.poll(AUTO)).expect("its first state");
        assert_eq!(kind(pads), Some(Kind::Wired));
        assert_eq!(pads.taken_with(), Btn::LShoulder.bit());
        let tap: Vec<bool> = s.edges.iter().map(|e| e.1).collect();
        assert_eq!(tap, [true, false]);
        assert!(state(pads.poll(AUTO)).edges.is_empty());

        // The numbers of a Steam Controller's own buttons mean nothing on another pad.
        let click = Btn::LPadClick.bit();
        steam.press(17, true);
        assert_ne!(state(pads.poll(AUTO)).buttons & click, 0);
        steam.press(17, false);
        state(pads.poll(AUTO));
        pause();
        xbox.press(17, true);
        xbox.press(0, true);
        changed(pads.poll(AUTO));
        assert_eq!(state(pads.poll(AUTO)).buttons & click, 0);

        // Unplugged: the next one, and at last nothing. Steam's copy only then.
        xbox.unplug();
        changed(pads.poll(AUTO));
        assert_eq!((kind(pads), pads.taken_with()), (Some(Kind::Wired), 0));
        steam.unplug();
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::SteamVirtual));
        copy.unplug();
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), None);
        assert!(matches!(pads.poll(AUTO), Polled::None));
        // It is found again without a new start.
        let again = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        clear(pads, &[again]);
    }

    fn the_pin_and_steams_copy(pads: &mut Pads) {
        let xbox = VirtualPad::plug(XBOX);
        let steam = VirtualPad::plug(STEAM);
        let copy = VirtualPad::plug(COPY);
        // The other kind is not even opened, so it stays the desktop's.
        changed(pads.poll(PadPin::Steam));
        assert_eq!(kind(pads), Some(Kind::Wired));
        assert!(!xbox.is_open() && !copy.is_open());
        changed(pads.poll(PadPin::Gamepad));
        assert!(xbox.is_open() && !steam.is_open() && !copy.is_open());
        // The excluded pad is no real one here, so the copy is not kept away by it.
        xbox.unplug();
        changed(pads.poll(PadPin::Gamepad));
        assert_eq!(kind(pads), Some(Kind::SteamVirtual));
        // It does not say that a Steam Controller is behind it.
        steam.unplug();
        changed(pads.poll(PadPin::Steam));
        assert_eq!(kind(pads), None);
        assert!(!copy.is_open());
        clear(pads, &[copy]);
    }

    /// The pad that has a number of Steam's.
    static MARKED: AtomicU32 = AtomicU32::new(0);

    fn a_copy_that_tells_late_is_dropped(pads: &mut Pads) {
        let real = pads.steam_handle;
        pads.steam_handle = |id| u64::from(id == MARKED.load(Ordering::Relaxed));
        // Alone, with a Steam Controller's ids. It drives the game, and then the number comes.
        let steam = VirtualPad::plug(STEAM);
        changed(pads.poll(PadPin::Steam));
        assert_eq!(kind(pads), Some(Kind::Wired));
        MARKED.store(steam.id(), Ordering::Relaxed);
        changed(pads.poll(PadPin::Steam));
        assert_eq!(
            kind(pads),
            Some(Kind::SteamVirtual),
            "with an Xbox pad's layout now"
        );
        state(pads.poll(PadPin::Steam));
        // Next to a real one it goes at once, and its press is nothing.
        let xbox = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::Gamepad));
        assert!(!steam.is_open());
        let second = VirtualPad::plug(XBOX_2);
        state(pads.poll(AUTO));
        second.press(0, true);
        MARKED.store(second.id(), Ordering::Relaxed);
        state(pads.poll(AUTO));
        assert!(!second.is_open() && xbox.is_open());
        // A copy of an Xbox pad is no Steam Controller.
        xbox.unplug();
        steam.unplug();
        assert!(!matches!(pads.poll(PadPin::Steam), Polled::State(_)));
        assert_eq!(kind(pads), None);
        pads.steam_handle = real;
        clear(pads, &[second]);
    }

    fn a_copy_that_tells_nothing_adds_no_shot(pads: &mut Pads) {
        let xbox = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        let copy = VirtualPad::plug(XBOX_2);
        state(pads.poll(AUTO));
        assert!(copy.is_open());
        let first = pads.current().map(|p| p.name.clone());
        for _ in 0..3 {
            // RT is over on the pad before the copy tells of it.
            xbox.axis(5, 1.0);
            assert!(state(pads.poll(AUTO)).rt > 0.9);
            xbox.axis(5, 0.0);
            assert!(state(pads.poll(AUTO)).rt < 0.1);
            copy.axis(5, 1.0);
            assert!(state(pads.poll(AUTO)).rt < 0.1, "no second shot");
            copy.axis(5, 0.0);
            state(pads.poll(AUTO));
        }
        assert_eq!(pads.current().map(|p| p.name.clone()), first);
        clear(pads, &[xbox, copy]);
    }

    fn a_late_frame_lets_no_copy_through(pads: &mut Pads) {
        let xbox = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        let copy = VirtualPad::plug(XBOX_2);
        state(pads.poll(AUTO));
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        // The copy's press comes in time to be known for one, and the frame that reads it is late.
        xbox.press(0, true);
        state(pads.poll(AUTO));
        wait(50);
        copy.press(0, true);
        wait(400);
        state(pads.poll(AUTO));
        copy.press(0, false);
        xbox.press(0, false);
        state(pads.poll(AUTO));
        // Both in the late frame.
        xbox.press(0, true);
        wait(50);
        copy.press(0, true);
        wait(400);
        state(pads.poll(AUTO));
        copy.press(0, false);
        // A press of its own is one also when the frame is late.
        copy.press(0, true);
        wait(100);
        changed(pads.poll(AUTO));
        clear(pads, &[xbox, copy]);
    }

    /// RT and A on the second pad come too soon after a press on the first. In the same late frame
    /// its X, or a later RT, takes over. Only that one counts.
    fn a_refused_press_is_not_replayed(pads: &mut Pads) {
        for own_rt in [false, true] {
            let first = VirtualPad::plug(XBOX);
            changed(pads.poll(AUTO));
            let second = VirtualPad::plug(XBOX_2);
            state(pads.poll(AUTO));
            first.press(2, true);
            first.press(2, false);
            state(pads.poll(AUTO));
            std::thread::sleep(Duration::from_millis(20));
            for to in [1.0, 0.0] {
                second.axis(5, to);
                second.press(0, to > 0.5);
            }
            pause();
            if own_rt {
                second.axis(5, 1.0);
                second.axis(5, 0.0);
            } else {
                second.press(2, true);
            }
            let s = changed(pads.poll(AUTO)).expect("its first state");
            let own = if own_rt { Btn::RTrigger } else { Btn::West };
            assert_eq!(pads.taken_with(), own.bit());
            let mut mapper = Mapper::new(MapperCfg::default());
            mapper.take_over(pads.taken_with());
            let mut outs = mapper.update(&s, 0.016);
            for _ in 0..20 {
                outs.extend(mapper.update(&state(pads.poll(AUTO)), 0.016));
            }
            let shots = |o: &&Out| {
                matches!(
                    o,
                    Out::MouseButton {
                        button: 0,
                        down: true
                    }
                )
            };
            let keys = |o: &&Out| matches!(o, Out::Key { down: true, .. });
            let count = (
                outs.iter().filter(shots).count(),
                outs.iter().filter(keys).count(),
            );
            assert_eq!(count, (usize::from(own_rt), 0), "{outs:?}");
            clear(pads, &[first, second]);
        }
    }

    fn a_pad_that_is_no_copy_takes_over_at_once(pads: &mut Pads) {
        for (ids, is) in [(STEAM, Kind::Wired), (SONY, Kind::Gamepad)] {
            let xbox = VirtualPad::plug(XBOX);
            changed(pads.poll(AUTO));
            let real = VirtualPad::plug(ids);
            state(pads.poll(AUTO));
            xbox.press(0, true);
            xbox.axis(5, 1.0);
            state(pads.poll(AUTO));
            std::thread::sleep(Duration::from_millis(60));
            real.press(2, true);
            changed(pads.poll(AUTO));
            assert_eq!(kind(pads), Some(is));
            assert_eq!(pads.taken_with(), Btn::West.bit());
            clear(pads, &[xbox, real]);
        }
    }

    fn a_press_wins_over_a_held_button(pads: &mut Pads) {
        let lies = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        let other = VirtualPad::plug(STEAM);
        lies.press(9, true);
        state(pads.poll(AUTO));
        pause();
        state(pads.poll(AUTO));
        other.press(0, true);
        changed(pads.poll(AUTO));
        assert_eq!(kind(pads), Some(Kind::Wired));
        // And it stays there: the button that is held does not win it back.
        pause();
        state(pads.poll(AUTO));
        clear(pads, &[lies, other]);
    }

    /// A on the second pad: its key or click goes down once, in play and in a menu.
    fn the_press_that_takes_over_works_once(pads: &mut Pads) {
        for (menu, tap) in [(false, false), (true, false), (false, true), (true, true)] {
            let first = VirtualPad::plug(XBOX);
            changed(pads.poll(AUTO));
            let second = VirtualPad::plug(XBOX_2);
            state(pads.poll(AUTO));
            // Something lies on the second pad: that is no press.
            second.press(3, true);
            let mut polled = pads.poll(AUTO);
            if matches!(polled, Polled::Changed(_)) {
                // It counted as one when it came. Back to the first.
                pause();
                first.press(0, true);
                changed(pads.poll(AUTO));
                first.press(0, false);
                polled = pads.poll(AUTO);
            }
            state(polled);
            pause();
            second.press(0, true);
            if tap {
                second.press(0, false);
            }
            let mut first_state = changed(pads.poll(AUTO));
            assert!(first_state.is_some());
            assert_eq!(pads.taken_with(), Btn::South.bit());
            let mut mapper = Mapper::new(MapperCfg::default());
            mapper.take_over(pads.taken_with());
            let mut downs = Vec::new();
            for frame in 0..60 {
                if frame == 20 && !tap {
                    second.press(0, false);
                }
                let next = first_state.take();
                let mut s = next.unwrap_or_else(|| state(pads.poll(AUTO)));
                s.menu_up = Some(menu);
                let outs = mapper.update(&s, 0.016);
                let is_down = |o: &Out| {
                    matches!(
                        o,
                        Out::Key { down: true, .. } | Out::MouseButton { down: true, .. }
                    )
                };
                downs.extend(outs.into_iter().filter(is_down));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(downs.len(), 1, "menu {menu}, tap {tap}: {downs:?}");
            assert_eq!(matches!(downs[0], Out::MouseButton { button: 0, .. }), menu);
            clear(pads, &[first, second]);
        }
    }

    fn moves_come_with_their_times(pads: &mut Pads) {
        let xbox = VirtualPad::plug(XBOX);
        changed(pads.poll(AUTO));
        state(pads.poll(AUTO));
        let wait = || std::thread::sleep(Duration::from_millis(3));
        // All within one frame: LT, Y, LT back, then B and the stick.
        xbox.axis(4, 1.0);
        wait();
        xbox.press(3, true);
        wait();
        xbox.axis(4, 0.0);
        wait();
        xbox.press(1, true);
        wait();
        xbox.axis(2, 0.8);
        let s = state(pads.poll(AUTO));
        // SDL says at first where the other axes are.
        let when = |is: &dyn Fn(Move) -> bool| s.moves.iter().find(|m| is(m.1)).expect("told").0;
        let pulled = when(&|m| matches!(m, Move::Lt(v) if v > 0.9));
        let back = when(&|m| matches!(m, Move::Lt(v) if v < 0.1));
        let stick = when(&|m| matches!(m, Move::RStick(x, _) if x > 0.7));
        let presses: Vec<Btn> = s.edges.iter().map(|e| e.0).collect();
        assert_eq!(presses, [Btn::North, Btn::East]);
        let (y, b) = (s.edges[0].2, s.edges[1].2);
        assert!(pulled < y && y < back && back < b && b < stick, "{s:?}");
        // The whole way to the keys: the sight's second function and the fluid posture.
        let mut cfg = MapperCfg::default();
        cfg.chords.on = true;
        let mut mapper = Mapper::new(cfg);
        let first = PadState {
            now: s.now - 1.0,
            ..PadState::default()
        };
        mapper.update(&first, 0.016);
        let outs = mapper.update(&s, 0.016);
        for key in [rs3_pad::Key::Alt, rs3_pad::Key::Ctrl] {
            let (vk, scan) = key.codes();
            assert!(
                outs.contains(&Out::Key {
                    vk,
                    scan,
                    down: true
                }),
                "{outs:?}"
            );
        }
        clear(pads, &[xbox]);
    }
}
