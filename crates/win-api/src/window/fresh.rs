//! Which key events of the host window count, and which keys are the window's own: the window system
//! also makes up releases and presses when the focus changes, and repeats a key that is held.

use std::collections::HashMap;

/// A key as the window sends it: `(virtual key, scan code)`.
pub type KeyCodes = (u8, u16);

const VK_RETURN: u8 = 0x0D;

/// The keys of the window's own functions. `None`: the function has no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowKeys {
    /// Between the full screen and a window. Alt+Enter always does the same.
    pub fullscreen: Option<KeyCodes>,
    /// A screenshot and a mark. The game gets this key too.
    pub screenshot: Option<KeyCodes>,
    /// The info panel; with Shift the FPS counter.
    pub panel: Option<KeyCodes>,
}

impl Default for WindowKeys {
    /// F11, F12 and F10.
    fn default() -> Self {
        Self { fullscreen: Some((0x7A, 0x57)), screenshot: Some((0x7B, 0x58)), panel: Some((0x79, 0x44)) }
    }
}

/// Whether the event `(vk, scan)` is of `key`. The scan code tells Insert from a numpad 0 without Num
/// Lock; a script may leave it out.
pub(super) fn is(key: Option<KeyCodes>, vk: u8, scan: u16) -> bool {
    key.is_some_and(|k| k.0 == vk && (scan == k.1 || scan == 0))
}

/// Where a key that the window watches is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Held {
    #[default]
    No,
    /// Pressed in this window.
    Here,
    /// Held since before the window got the focus: it is no press until it was released.
    Before,
    /// The window's own: pressed for the full screen, or with Alt and Enter. The game sees nothing of it.
    Taken,
}

/// What becomes of a key event of the window system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// It is passed on as a [`HostEvent`](super::HostEvent).
    Pass,
    Drop,
    /// The window changes between the full screen and a window. The event is not passed on.
    Fullscreen,
}

/// The filter between the window system's key events and [`HostEvent`](super::HostEvent)s.
///
/// A window that loses the focus is told of made-up releases on X11 and Windows, and of none on
/// Wayland. `WindowSys` releases what is held itself on every system, so they are dropped. (They
/// are the only made-up releases winit has.) When the focus comes back, X11 and Windows make up a
/// press of each key still held, and its repeats follow; on X11 the first one is not marked as a
/// repeat. None of that is a press of a key of the window, but a real one is, even if the last release
/// went to another window.
#[derive(Debug, Default)]
pub struct FreshKeys {
    keys: WindowKeys,
    held: HashMap<KeyCodes, Held>,
}

impl FreshKeys {
    pub fn new(keys: WindowKeys) -> Self {
        Self { keys, held: HashMap::new() }
    }

    /// The window lost the focus: the releases from now on go elsewhere.
    pub fn focus_lost(&mut self) {
        self.held.clear();
    }

    /// What to do with the event. `alt`: Alt is held. `made_up`: winit's `is_synthetic`.
    pub fn key(&mut self, key: KeyCodes, down: bool, alt: bool, made_up: bool, repeat: bool) -> Fate {
        if made_up && !down {
            return Fate::Drop;
        }
        let is = |k| is(k, key.0, key.1);
        let is_enter = key.0 == VK_RETURN;
        let is_fullscreen = is(self.keys.fullscreen);
        if !is_enter && !is_fullscreen && !is(self.keys.screenshot) && !is(self.keys.panel) {
            return Fate::Pass;
        }
        let is_own = is_fullscreen || (is_enter && alt);
        let held = self.held.entry(key).or_default();
        if down && *held == Held::No {
            let is_press = !made_up && !repeat;
            *held = if is_own {
                Held::Taken
            } else if is_press || is_enter {
                // Enter alone is the game's, so it is held there as every other key.
                Held::Here
            } else {
                Held::Before
            };
            if is_own && is_press {
                return Fate::Fullscreen;
            }
        }
        // What follows a press goes where the press went, whatever Alt does meanwhile.
        let was = if down { *held } else { std::mem::take(held) };
        let counts = match was {
            Held::Here => is_enter || !made_up,
            Held::Before | Held::Taken => false,
            Held::No => !is_enter && !is_own,
        };
        if counts { Fate::Pass } else { Fate::Drop }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTER: KeyCodes = (0x0D, 0x1C);
    const F9: KeyCodes = (0x78, 0x43);
    const F11: KeyCodes = (0x7A, 0x57);

    fn press(f: &mut FreshKeys, key: KeyCodes, alt: bool) -> Fate {
        f.key(key, true, alt, false, false)
    }

    #[test]
    fn the_full_screen_key_works_once_for_a_press() {
        let mut f = FreshKeys::new(WindowKeys { fullscreen: Some(F9), ..WindowKeys::default() });
        assert_eq!(press(&mut f, F9, false), Fate::Fullscreen);
        assert_eq!(f.key(F9, true, false, false, true), Fate::Drop, "a repeat");
        assert_eq!(press(&mut f, F9, false), Fate::Drop, "a repeat that is not marked");
        assert_eq!(f.key(F9, false, false, false, false), Fate::Drop, "the game sees no release either");
        assert_eq!(press(&mut f, F9, false), Fate::Fullscreen);
        assert_eq!(press(&mut f, F11, false), Fate::Pass, "F11 is the game's now");
    }

    #[test]
    fn a_full_screen_key_that_is_held_when_the_focus_comes_back_is_no_press() {
        let mut f = FreshKeys::default();
        assert_eq!(press(&mut f, F11, false), Fate::Fullscreen);
        f.focus_lost();
        assert_eq!(f.key(F11, true, false, true, false), Fate::Drop, "made up");
        assert_eq!(press(&mut f, F11, false), Fate::Drop, "the first repeat of X11");
        assert_eq!(f.key(F11, false, false, false, false), Fate::Drop);
        assert_eq!(press(&mut f, F11, false), Fate::Fullscreen);
    }

    #[test]
    fn alt_and_enter_always_change_the_full_screen_and_enter_alone_never() {
        let none = WindowKeys { fullscreen: None, screenshot: None, panel: None };
        for keys in [WindowKeys::default(), none] {
            let mut f = FreshKeys::new(keys);
            assert_eq!(press(&mut f, ENTER, true), Fate::Fullscreen);
            assert_eq!(f.key(ENTER, true, true, false, true), Fate::Drop);
            assert_eq!(f.key(ENTER, false, true, false, false), Fate::Drop);
            assert_eq!(press(&mut f, ENTER, false), Fate::Pass);
            assert_eq!(f.key(ENTER, true, false, false, true), Fate::Pass, "a repeat");
            assert_eq!(f.key(ENTER, false, false, false, false), Fate::Pass);
            assert_eq!(press(&mut f, (0x0D, 0x11C), true), Fate::Fullscreen, "the numpad's");
        }
        let mut f = FreshKeys::new(none);
        for key in [F11, (0x7B, 0x58), (0x79, 0x44)] {
            assert_eq!(press(&mut f, key, true), Fate::Pass);
        }
    }

    /// The release of Enter goes where its press went, whatever Alt does meanwhile.
    #[test]
    fn the_release_of_enter_follows_its_press() {
        for fullscreen in [Some(F11), Some(F9), None] {
            let new = || FreshKeys::new(WindowKeys { fullscreen, ..WindowKeys::default() });
            // Enter, then Alt.
            let mut f = new();
            assert_eq!(press(&mut f, ENTER, false), Fate::Pass);
            assert_eq!(f.key(ENTER, true, true, false, true), Fate::Pass, "a repeat");
            assert_eq!(f.key(ENTER, false, true, false, false), Fate::Pass);
            // Alt and Enter, and Alt is up first.
            assert_eq!(press(&mut f, ENTER, true), Fate::Fullscreen);
            assert_eq!(f.key(ENTER, true, false, false, true), Fate::Drop, "a repeat");
            assert_eq!(f.key(ENTER, false, false, false, false), Fate::Drop);
            assert_eq!(press(&mut f, ENTER, false), Fate::Pass, "the next press is a new one");
            // Both held when the focus comes back.
            let mut f = new();
            assert_eq!(f.key(ENTER, true, true, true, false), Fate::Drop);
            assert_eq!(f.key(ENTER, true, true, false, false), Fate::Drop, "the first repeat of X11");
            assert_eq!(f.key(ENTER, false, false, false, false), Fate::Drop);
            // Enter alone held then: the game gets the press, as of every key of its own.
            assert_eq!(f.key(ENTER, true, false, true, false), Fate::Pass);
            assert_eq!(f.key(ENTER, false, true, false, false), Fate::Pass);
            // Pressed while another window had the focus, and nothing told of it.
            assert_eq!(f.key(ENTER, false, false, false, false), Fate::Drop);
        }
    }

    #[test]
    fn insert_is_not_the_numpad_0_without_num_lock() {
        let insert = Some((0x2D, 0x152));
        let mut f = FreshKeys::new(WindowKeys { fullscreen: insert, ..WindowKeys::default() });
        assert_eq!(press(&mut f, (0x2D, 0x52), false), Fate::Pass);
        assert_eq!(press(&mut f, (0x2D, 0x152), false), Fate::Fullscreen);
    }
}
