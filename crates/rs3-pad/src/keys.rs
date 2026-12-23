//! The keys the default layout uses, with their Win32 virtual-key and set-1 scan codes (the
//! same pairs the winit backend produces; extended keys carry 0x100 in the scan code).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    W,
    A,
    S,
    D,
    Q,
    E,
    Z,
    X,
    C,
    R,
    F,
    G,
    H,
    J,
    K,
    L,
    B,
    T,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num0,
    Num9,
    N,
    Insert,
    I,
    Y,
    U,
    M,
    O,
    P,
    Period,
    Semicolon,
    SingleQuote,
    Backslash,
    F5,
    F6,
    F7,
    F8,
    F4,
    F9,
    F11,
    Slash,
    Equals,
    Minus,
    NumPad0,
    Space,
    Shift,
    Ctrl,
    Tab,
    Escape,
    Comma,
    PageUp,
    PageDown,
    Alt,
    Home,
    End,
    LeftBracket,
    RightBracket,
    NumPad1,
    NumPad2,
    NumPad3,
    NumPad4,
    /// The keypad's `*`.
    GreyStar,
    /// Bound by the launcher only: Dynamic Ops' Compliance key and ECT's radio silence (no pad
    /// output sends them).
    V,
    NumPad8,
    /// Menu keys: the pad sends them only in menu mode (see `menu.rs`); no layout binds them.
    Enter,
    Up,
    Down,
    Left,
    Right,
}

impl Key {
    /// Every key the layout can use.
    pub const ALL: [Key; 76] = [
        Key::W,
        Key::A,
        Key::S,
        Key::D,
        Key::Q,
        Key::E,
        Key::Z,
        Key::X,
        Key::C,
        Key::R,
        Key::F,
        Key::Y,
        Key::U,
        Key::G,
        Key::H,
        Key::J,
        Key::K,
        Key::L,
        Key::B,
        Key::T,
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num0,
        Key::Num9,
        Key::N,
        Key::Insert,
        Key::I,
        Key::M,
        Key::O,
        Key::P,
        Key::Period,
        Key::Semicolon,
        Key::SingleQuote,
        Key::Backslash,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F4,
        Key::F9,
        Key::F11,
        Key::Slash,
        Key::Equals,
        Key::Minus,
        Key::NumPad0,
        Key::Space,
        Key::Shift,
        Key::Ctrl,
        Key::Tab,
        Key::Escape,
        Key::Comma,
        Key::PageUp,
        Key::PageDown,
        Key::Alt,
        Key::Home,
        Key::End,
        Key::LeftBracket,
        Key::RightBracket,
        Key::NumPad1,
        Key::NumPad2,
        Key::NumPad3,
        Key::NumPad4,
        Key::GreyStar,
        Key::V,
        Key::NumPad8,
        Key::Enter,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
    ];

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

    /// `(virtual key, scan code)`.
    pub fn codes(self) -> (u8, u16) {
        use Key::*;
        match self {
            W => (b'W', 0x11),
            A => (b'A', 0x1E),
            S => (b'S', 0x1F),
            D => (b'D', 0x20),
            Q => (b'Q', 0x10),
            E => (b'E', 0x12),
            Z => (b'Z', 0x2C),
            X => (b'X', 0x2D),
            C => (b'C', 0x2E),
            R => (b'R', 0x13),
            F => (b'F', 0x21),
            Y => (b'Y', 0x15),
            U => (b'U', 0x16),
            G => (b'G', 0x22),
            H => (b'H', 0x23),
            J => (b'J', 0x24),
            K => (b'K', 0x25),
            L => (b'L', 0x26),
            B => (b'B', 0x30),
            T => (b'T', 0x14),
            Num1 => (b'1', 0x02),
            Num2 => (b'2', 0x03),
            Num3 => (b'3', 0x04),
            Num4 => (b'4', 0x05),
            Num5 => (b'5', 0x06),
            Num6 => (b'6', 0x07),
            Num7 => (b'7', 0x08),
            Num8 => (b'8', 0x09),
            Num0 => (b'0', 0x0B),
            Num9 => (b'9', 0x0A),
            N => (b'N', 0x31),
            Insert => (0x2D, 0x152),
            I => (b'I', 0x17),
            M => (b'M', 0x32),
            O => (b'O', 0x18),
            P => (b'P', 0x19),
            Period => (0xBE, 0x34),
            Semicolon => (0xBA, 0x27),
            SingleQuote => (0xDE, 0x28),
            Backslash => (0xDC, 0x2B),
            F5 => (0x74, 0x3F),
            F6 => (0x75, 0x40),
            F7 => (0x76, 0x41),
            F8 => (0x77, 0x42),
            F4 => (0x73, 0x3E),
            F9 => (0x78, 0x43),
            F11 => (0x7A, 0x57),
            Slash => (0xBF, 0x35),
            Equals => (0xBB, 0x0D),
            Minus => (0xBD, 0x0C),
            NumPad0 => (0x60, 0x52),
            Space => (0x20, 0x39),
            Shift => (0x10, 0x2A),
            Ctrl => (0x11, 0x1D),
            Tab => (0x09, 0x0F),
            Escape => (0x1B, 0x01),
            Comma => (0xBC, 0x33),
            PageUp => (0x21, 0x149),
            PageDown => (0x22, 0x151),
            Alt => (0x12, 0x38),
            Home => (0x24, 0x147),
            End => (0x23, 0x14F),
            LeftBracket => (0xDB, 0x1A),
            RightBracket => (0xDD, 0x1B),
            NumPad1 => (0x61, 0x4F),
            NumPad2 => (0x62, 0x50),
            NumPad3 => (0x63, 0x51),
            NumPad4 => (0x64, 0x4B),
            GreyStar => (0x6A, 0x37),
            V => (b'V', 0x2F),
            NumPad8 => (0x68, 0x48),
            Enter => (0x0D, 0x1C),
            Up => (0x26, 0x148),
            Down => (0x28, 0x150),
            Left => (0x25, 0x14B),
            Right => (0x27, 0x14D),
        }
    }

    /// The key's name in the game's `[Engine.Input]` section.
    pub fn ini_name(self) -> &'static str {
        use Key::*;
        match self {
            W => "W",
            A => "A",
            S => "S",
            D => "D",
            Q => "Q",
            E => "E",
            Z => "Z",
            X => "X",
            C => "C",
            R => "R",
            F => "F",
            Y => "Y",
            U => "U",
            G => "G",
            H => "H",
            J => "J",
            K => "K",
            L => "L",
            B => "B",
            T => "T",
            Num1 => "1",
            Num2 => "2",
            Num3 => "3",
            Num4 => "4",
            Num5 => "5",
            Num6 => "6",
            Num7 => "7",
            Num8 => "8",
            Num0 => "0",
            Num9 => "9",
            N => "N",
            Insert => "Insert",
            I => "I",
            M => "M",
            O => "O",
            P => "P",
            Period => "Period",
            Semicolon => "Semicolon",
            SingleQuote => "SingleQuote",
            Backslash => "Backslash",
            F5 => "F5",
            F6 => "F6",
            F7 => "F7",
            F8 => "F8",
            F4 => "F4",
            F9 => "F9",
            F11 => "F11",
            Slash => "Slash",
            Equals => "Equals",
            Minus => "Minus",
            NumPad0 => "NumPad0",
            Space => "Space",
            Shift => "Shift",
            Ctrl => "Ctrl",
            Tab => "Tab",
            Escape => "Escape",
            Comma => "Comma",
            PageUp => "PageUp",
            PageDown => "PageDown",
            Alt => "Alt",
            Home => "Home",
            End => "End",
            LeftBracket => "LeftBracket",
            RightBracket => "RightBracket",
            NumPad1 => "NumPad1",
            NumPad2 => "NumPad2",
            NumPad3 => "NumPad3",
            NumPad4 => "NumPad4",
            GreyStar => "GreyStar",
            V => "V",
            NumPad8 => "NumPad8",
            Enter => "Enter",
            Up => "Up",
            Down => "Down",
            Left => "Left",
            Right => "Right",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(Key::ALL.len(), 76);
        assert_eq!(Key::from_ini_name("Enter"), Some(Key::Enter));
        assert_eq!(Key::from_ini_name("up"), Some(Key::Up));
    }

    #[test]
    fn page_keys_are_extended() {
        assert_eq!(Key::PageUp.codes().1 & 0x100, 0x100);
        assert_eq!(Key::PageDown.codes().1 & 0x100, 0x100);
    }
}
