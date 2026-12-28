//! The keys of the keyboard that the game has a name for, with that name, the name a player is shown,
//! and their Win32 virtual-key and set-1 scan codes (the same pairs the winit backend produces;
//! extended keys carry 0x100 in the scan code).

/// Makes [`Key`] and everything that is known of each key from one table.
macro_rules! keys {
    ($($key:ident $ini:literal $shown:literal $vk:literal $scan:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Key {
            $($key,)*
        }

        impl Key {
            /// Every key that the window can send and the game has a name for (1.60 `EInputKey`).
            pub const ALL: [Key; [$($ini),*].len()] = [$(Key::$key,)*];

            /// `(virtual key, scan code)`.
            pub fn codes(self) -> (u8, u16) {
                match self {
                    $(Key::$key => ($vk, $scan),)*
                }
            }

            /// The key's name in the game's `[Engine.Input]` section.
            pub fn ini_name(self) -> &'static str {
                match self {
                    $(Key::$key => $ini,)*
                }
            }

            /// The name a player is shown: what is printed on a US keyboard.
            pub fn shown(self) -> &'static str {
                match self {
                    $(Key::$key => $shown,)*
                }
            }
        }
    };
}

// Enter and the arrows are sent by the pad in menu mode only (see `menu.rs`).
keys! {
    W "W" "W" 0x57 0x11,
    A "A" "A" 0x41 0x1E,
    S "S" "S" 0x53 0x1F,
    D "D" "D" 0x44 0x20,
    Q "Q" "Q" 0x51 0x10,
    E "E" "E" 0x45 0x12,
    Z "Z" "Z" 0x5A 0x2C,
    X "X" "X" 0x58 0x2D,
    C "C" "C" 0x43 0x2E,
    R "R" "R" 0x52 0x13,
    F "F" "F" 0x46 0x21,
    Y "Y" "Y" 0x59 0x15,
    U "U" "U" 0x55 0x16,
    G "G" "G" 0x47 0x22,
    H "H" "H" 0x48 0x23,
    J "J" "J" 0x4A 0x24,
    K "K" "K" 0x4B 0x25,
    L "L" "L" 0x4C 0x26,
    B "B" "B" 0x42 0x30,
    T "T" "T" 0x54 0x14,
    Num1 "1" "1" 0x31 0x02,
    Num2 "2" "2" 0x32 0x03,
    Num3 "3" "3" 0x33 0x04,
    Num4 "4" "4" 0x34 0x05,
    Num5 "5" "5" 0x35 0x06,
    Num6 "6" "6" 0x36 0x07,
    Num7 "7" "7" 0x37 0x08,
    Num8 "8" "8" 0x38 0x09,
    Num0 "0" "0" 0x30 0x0B,
    Num9 "9" "9" 0x39 0x0A,
    N "N" "N" 0x4E 0x31,
    Insert "Insert" "Insert" 0x2D 0x152,
    I "I" "I" 0x49 0x17,
    M "M" "M" 0x4D 0x32,
    O "O" "O" 0x4F 0x18,
    P "P" "P" 0x50 0x19,
    Period "Period" "." 0xBE 0x34,
    Semicolon "Semicolon" ";" 0xBA 0x27,
    SingleQuote "SingleQuote" "'" 0xDE 0x28,
    Backslash "Backslash" "\\" 0xDC 0x2B,
    F5 "F5" "F5" 0x74 0x3F,
    F6 "F6" "F6" 0x75 0x40,
    F7 "F7" "F7" 0x76 0x41,
    F8 "F8" "F8" 0x77 0x42,
    F4 "F4" "F4" 0x73 0x3E,
    F9 "F9" "F9" 0x78 0x43,
    F11 "F11" "F11" 0x7A 0x57,
    Slash "Slash" "/" 0xBF 0x35,
    Equals "Equals" "=" 0xBB 0x0D,
    Minus "Minus" "-" 0xBD 0x0C,
    NumPad0 "NumPad0" "Keypad 0" 0x60 0x52,
    Space "Space" "Space" 0x20 0x39,
    Shift "Shift" "Shift" 0x10 0x2A,
    Ctrl "Ctrl" "Ctrl" 0x11 0x1D,
    Tab "Tab" "Tab" 0x09 0x0F,
    Escape "Escape" "Esc" 0x1B 0x01,
    Comma "Comma" "," 0xBC 0x33,
    PageUp "PageUp" "Page Up" 0x21 0x149,
    PageDown "PageDown" "Page Down" 0x22 0x151,
    Alt "Alt" "Alt" 0x12 0x38,
    Home "Home" "Home" 0x24 0x147,
    End "End" "End" 0x23 0x14F,
    LeftBracket "LeftBracket" "[" 0xDB 0x1A,
    RightBracket "RightBracket" "]" 0xDD 0x1B,
    NumPad1 "NumPad1" "Keypad 1" 0x61 0x4F,
    NumPad2 "NumPad2" "Keypad 2" 0x62 0x50,
    NumPad3 "NumPad3" "Keypad 3" 0x63 0x51,
    NumPad4 "NumPad4" "Keypad 4" 0x64 0x4B,
    GreyStar "GreyStar" "Keypad *" 0x6A 0x37,
    V "V" "V" 0x56 0x2F,
    NumPad8 "NumPad8" "Keypad 8" 0x68 0x48,
    Enter "Enter" "Enter" 0x0D 0x1C,
    Up "Up" "Up Arrow" 0x26 0x148,
    Down "Down" "Down Arrow" 0x28 0x150,
    Left "Left" "Left Arrow" 0x25 0x14B,
    Right "Right" "Right Arrow" 0x27 0x14D,
    F1 "F1" "F1" 0x70 0x3B,
    F2 "F2" "F2" 0x71 0x3C,
    F3 "F3" "F3" 0x72 0x3D,
    F10 "F10" "F10" 0x79 0x44,
    F12 "F12" "F12" 0x7B 0x58,
    GreySlash "GreySlash" "Keypad /" 0x6F 0x135,
    GreyPlus "GreyPlus" "Keypad +" 0x6B 0x4E,
    GreyMinus "GreyMinus" "Keypad -" 0x6D 0x4A,
    NumPad5 "NumPad5" "Keypad 5" 0x65 0x4C,
    NumPad6 "NumPad6" "Keypad 6" 0x66 0x4D,
    NumPad7 "NumPad7" "Keypad 7" 0x67 0x47,
    NumPad9 "NumPad9" "Keypad 9" 0x69 0x49,
    NumPadPeriod "NumPadPeriod" "Keypad ." 0x6E 0x53,
    Backspace "Backspace" "Backspace" 0x08 0x0E,
    Delete "Delete" "Delete" 0x2E 0x153,
    Pause "Pause" "Pause" 0x13 0x45,
    CapsLock "CapsLock" "Caps Lock" 0x14 0x3A,
    NumLock "NumLock" "Num Lock" 0x90 0x145,
    ScrollLock "ScrollLock" "Scroll Lock" 0x91 0x46,
    Tilde "Tilde" "~" 0xC0 0x29,
    PrintScrn "PrintScrn" "Print Screen" 0x2C 0x137,
}

/// F24, `(virtual key, scan code)`: closes a menu of the smart-target mod without an order, whatever the player
/// has bound to "Close menu" (`IK_F24` in the scripts' `MenuDisplayed` states). No keyboard has it, and no player can choose it.
pub const MENU_CANCEL: (u8, u16) = (0x87, 0x76);

impl Key {
    /// The key with this name in the game's `[Engine.Input]` section (any case).
    pub fn from_ini_name(name: &str) -> Option<Key> {
        Key::ALL
            .into_iter()
            .find(|k| k.ini_name().eq_ignore_ascii_case(name.trim()))
    }

    /// The key a mod's ini names by its printed character ("/" for Slash, "=" and "-"), else by
    /// its `[Engine.Input]` name.
    pub fn from_mod_name(name: &str) -> Option<Key> {
        match name.trim() {
            "/" => Some(Key::Slash),
            "=" => Some(Key::Equals),
            "-" => Some(Key::Minus),
            n => Key::from_ini_name(n),
        }
    }

    /// The key with this virtual-key number.
    pub fn from_vk(vk: u8) -> Option<Key> {
        Key::ALL.into_iter().find(|k| k.codes().0 == vk)
    }

    /// Whether the key sends another number when Num Lock is off.
    pub fn needs_num_lock(self) -> bool {
        matches!(self.codes().0, 0x60..=0x69 | 0x6E)
    }
}

/// What a function of the game can be given: a key, a mouse button or the wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Input {
    Key(Key),
    /// 0 left, 1 right, 2 middle, 3 and 4 the side buttons.
    Mouse(u8),
    /// The wheel, turned up (true) or down.
    Wheel(bool),
}

/// Mouse buttons by their `[Engine.Input]` names, indexed like [`Input::Mouse`], and as a player is
/// shown them.
pub const MOUSE_NAMES: [&str; 5] = ["LeftMouse", "RightMouse", "MiddleMouse", "Unknown05", "Unknown06"];
const MOUSE_SHOWN: [&str; 5] = [
    "Left Mouse Button",
    "Right Mouse Button",
    "Middle Mouse Button",
    "Mouse Button 4",
    "Mouse Button 5",
];
/// The wheel's `[Engine.Input]` names, down then up (indexed by [`Input::Wheel`]'s flag).
pub const WHEEL_NAMES: [&str; 2] = ["MouseWheelDown", "MouseWheelUp"];
const WHEEL_SHOWN: [&str; 2] = ["Mouse Wheel Down", "Mouse Wheel Up"];

/// The name of a mouse button in one of the lists. A number above the last button counts as that one.
pub(crate) fn of_mouse(names: &[&'static str; 5], n: u8) -> &'static str {
    names[usize::from(n).min(names.len() - 1)]
}

impl Input {
    /// Every key, mouse button and wheel direction.
    pub fn all() -> impl Iterator<Item = Input> {
        Key::ALL
            .into_iter()
            .map(Input::Key)
            .chain((0..MOUSE_NAMES.len() as u8).map(Input::Mouse))
            .chain([Input::Wheel(false), Input::Wheel(true)])
    }

    /// The name in the game's `[Engine.Input]` section.
    pub fn ini_name(self) -> &'static str {
        match self {
            Input::Key(k) => k.ini_name(),
            Input::Mouse(n) => of_mouse(&MOUSE_NAMES, n),
            Input::Wheel(up) => WHEEL_NAMES[usize::from(up)],
        }
    }

    /// The name a player is shown.
    pub fn shown(self) -> &'static str {
        match self {
            Input::Key(k) => k.shown(),
            Input::Mouse(n) => of_mouse(&MOUSE_SHOWN, n),
            Input::Wheel(up) => WHEEL_SHOWN[usize::from(up)],
        }
    }

    /// The input with this name in the game's `[Engine.Input]` section (any case).
    pub fn from_ini_name(name: &str) -> Option<Input> {
        Input::all().find(|i| i.ini_name().eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mouse_button_that_no_mouse_has_is_the_last_one() {
        for n in [4, 5, 255] {
            assert_eq!((Input::Mouse(n).ini_name(), Input::Mouse(n).shown()), ("Unknown06", "Mouse Button 5"));
            assert_eq!(crate::layout::Target::Mouse(n).name(), "Unknown06");
        }
    }

    #[test]
    fn letter_scan_codes_match_the_set_1_layout() {
        assert_eq!(Key::Q.codes().1, 0x10);
        assert_eq!(Key::W.codes().1, 0x11);
        assert_eq!(Key::A.codes().1, 0x1E);
        assert_eq!(Key::Z.codes().1, 0x2C);
        assert_eq!(Key::Space.codes(), (0x20, 0x39));
    }

    #[test]
    fn a_mod_names_keys_by_character() {
        assert_eq!(Key::from_mod_name("/"), Some(Key::Slash));
        assert_eq!(Key::from_mod_name(" k "), Some(Key::K));
        assert_eq!(Key::from_mod_name("-"), Some(Key::Minus));
        assert_eq!(Key::from_mod_name("F9"), Some(Key::F9));
        assert_eq!(Key::from_mod_name("F4"), Some(Key::F4));
        assert_eq!(Key::from_mod_name("F13"), None);
    }

    #[test]
    fn menu_keys_have_the_windows_codes() {
        // Enter is the main key (not extended); the arrows are extended keys, as the script's
        // `scan_of` has them.
        assert_eq!(Key::Enter.codes(), (0x0D, 0x1C));
        assert_eq!(Key::Up.codes(), (0x26, 0x148));
        assert_eq!(Key::Down.codes(), (0x28, 0x150));
        assert_eq!(Key::Left.codes(), (0x25, 0x14B));
        assert_eq!(Key::Right.codes(), (0x27, 0x14D));
        assert_eq!(Key::from_ini_name("Enter"), Some(Key::Enter));
        assert_eq!(Key::from_ini_name("up"), Some(Key::Up));
    }

    #[test]
    fn page_keys_are_extended() {
        assert_eq!(Key::PageUp.codes().1 & 0x100, 0x100);
        assert_eq!(Key::PageDown.codes().1 & 0x100, 0x100);
    }

    #[test]
    fn no_number_and_no_name_is_there_twice() {
        let mut vks = std::collections::HashSet::new();
        let mut places = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        let mut shown = std::collections::HashSet::new();
        for k in Key::ALL {
            let (vk, scan) = k.codes();
            assert!(vks.insert(vk) && places.insert(scan), "{k:?}");
            assert_eq!(Key::from_vk(vk), Some(k));
        }
        for i in Input::all() {
            assert!(names.insert(i.ini_name().to_ascii_lowercase()), "{i:?}");
            assert!(shown.insert(i.shown()), "{i:?}");
            assert_eq!(Input::from_ini_name(i.ini_name()), Some(i));
        }
    }

    #[test]
    fn the_games_numbers_and_names() {
        // 1.60 `EInputKey`: the number is the virtual key's.
        for (vk, name) in [
            (8, "Backspace"), (19, "Pause"), (20, "CapsLock"), (44, "PrintScrn"), (46, "Delete"),
            (101, "NumPad5"), (102, "NumPad6"), (103, "NumPad7"), (105, "NumPad9"), (106, "GreyStar"),
            (107, "GreyPlus"), (109, "GreyMinus"), (110, "NumPadPeriod"), (111, "GreySlash"), (112, "F1"),
            (113, "F2"), (114, "F3"), (121, "F10"), (123, "F12"), (144, "NumLock"), (145, "ScrollLock"),
            (192, "Tilde"), (222, "SingleQuote"),
        ] {
            assert_eq!(Key::from_vk(vk).map(Key::ini_name), Some(name), "{vk}");
        }
    }

    #[test]
    fn keys_and_buttons_are_shown_as_a_player_knows_them() {
        let shown = |n: &str| Input::from_ini_name(n).unwrap_or_else(|| panic!("{n}")).shown();
        assert_eq!(shown("GreyStar"), "Keypad *");
        assert_eq!(shown("GreySlash"), "Keypad /");
        assert_eq!(shown("GreyPlus"), "Keypad +");
        assert_eq!(shown("NumPadPeriod"), "Keypad .");
        assert_eq!(shown("SingleQuote"), "'");
        assert_eq!(shown("0"), "0");
        assert_eq!(shown("Unknown05"), "Mouse Button 4");
        assert_eq!(shown("mousewheelup"), "Mouse Wheel Up");
        assert_eq!(Input::from_ini_name("Unknown07"), None);
    }

    #[test]
    fn the_keypad_digits_and_its_point_need_num_lock() {
        let need: Vec<Key> = Key::ALL.into_iter().filter(|k| k.needs_num_lock()).collect();
        assert_eq!(need.len(), 11);
        assert!(need.contains(&Key::NumPad0) && need.contains(&Key::NumPadPeriod));
        assert!(!need.contains(&Key::GreyStar) && !need.contains(&Key::Num0));
    }
}
