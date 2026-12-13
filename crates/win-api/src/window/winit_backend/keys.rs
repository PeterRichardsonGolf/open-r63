//! winit physical key codes to Win32 virtual-key codes and PC/AT set-1 scan codes (US layout).

use winit::keyboard::{Key, KeyCode as K, NamedKey, PhysicalKey};

/// Numpad 0..9 with their set-1 scan codes (VK_NUMPAD0 + index).
const NUMPAD_DIGITS: [(K, u16); 10] = [
    (K::Numpad0, 0x52),
    (K::Numpad1, 0x4F),
    (K::Numpad2, 0x50),
    (K::Numpad3, 0x51),
    (K::Numpad4, 0x4B),
    (K::Numpad5, 0x4C),
    (K::Numpad6, 0x4D),
    (K::Numpad7, 0x47),
    (K::Numpad8, 0x48),
    (K::Numpad9, 0x49),
];

/// `(virtual key, scan code)`; extended keys carry 0x100 in the scan code.
pub(super) fn win32(code: K) -> Option<(u8, u16)> {
    let letters = [
        (K::KeyA, 0x1E),
        (K::KeyB, 0x30),
        (K::KeyC, 0x2E),
        (K::KeyD, 0x20),
        (K::KeyE, 0x12),
        (K::KeyF, 0x21),
        (K::KeyG, 0x22),
        (K::KeyH, 0x23),
        (K::KeyI, 0x17),
        (K::KeyJ, 0x24),
        (K::KeyK, 0x25),
        (K::KeyL, 0x26),
        (K::KeyM, 0x32),
        (K::KeyN, 0x31),
        (K::KeyO, 0x18),
        (K::KeyP, 0x19),
        (K::KeyQ, 0x10),
        (K::KeyR, 0x13),
        (K::KeyS, 0x1F),
        (K::KeyT, 0x14),
        (K::KeyU, 0x16),
        (K::KeyV, 0x2F),
        (K::KeyW, 0x11),
        (K::KeyX, 0x2D),
        (K::KeyY, 0x15),
        (K::KeyZ, 0x2C),
    ];
    if let Some(i) = letters.iter().position(|&(k, _)| k == code) {
        return Some((b'A' + i as u8, letters[i].1));
    }
    let digits = [
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
    ];
    if let Some(i) = digits.iter().position(|&k| k == code) {
        // Scan codes: 1..9 are 0x02..0x0A, 0 is 0x0B.
        let scan = if i == 0 { 0x0B } else { 0x01 + i as u16 };
        return Some((b'0' + i as u8, scan));
    }
    if let Some(i) = NUMPAD_DIGITS.iter().position(|&(k, _)| k == code) {
        return Some((0x60 + i as u8, NUMPAD_DIGITS[i].1));
    }
    Some(match code {
        K::Escape => (0x1B, 0x01),
        K::Enter => (0x0D, 0x1C),
        K::Space => (0x20, 0x39),
        K::Tab => (0x09, 0x0F),
        K::Backspace => (0x08, 0x0E),
        K::ShiftLeft => (0x10, 0x2A),
        K::ShiftRight => (0x10, 0x36),
        K::ControlLeft => (0x11, 0x1D),
        K::ControlRight => (0x11, 0x11D),
        K::AltLeft => (0x12, 0x38),
        K::AltRight => (0x12, 0x138),
        K::ArrowUp => (0x26, 0x148),
        K::ArrowDown => (0x28, 0x150),
        K::ArrowLeft => (0x25, 0x14B),
        K::ArrowRight => (0x27, 0x14D),
        K::Home => (0x24, 0x147),
        K::End => (0x23, 0x14F),
        K::PageUp => (0x21, 0x149),
        K::PageDown => (0x22, 0x151),
        K::Insert => (0x2D, 0x152),
        K::Delete => (0x2E, 0x153),
        K::Minus => (0xBD, 0x0C),
        K::Equal => (0xBB, 0x0D),
        K::BracketLeft => (0xDB, 0x1A),
        K::BracketRight => (0xDD, 0x1B),
        K::Semicolon => (0xBA, 0x27),
        K::Quote => (0xDE, 0x28),
        K::Backquote => (0xC0, 0x29),
        K::Backslash => (0xDC, 0x2B),
        K::Comma => (0xBC, 0x33),
        K::Period => (0xBE, 0x34),
        K::Slash => (0xBF, 0x35),
        K::F1 => (0x70, 0x3B),
        K::F2 => (0x71, 0x3C),
        K::F3 => (0x72, 0x3D),
        K::F4 => (0x73, 0x3E),
        K::F5 => (0x74, 0x3F),
        K::F6 => (0x75, 0x40),
        K::F7 => (0x76, 0x41),
        K::F8 => (0x77, 0x42),
        K::F9 => (0x78, 0x43),
        K::F10 => (0x79, 0x44),
        K::F11 => (0x7A, 0x57),
        K::F12 => (0x7B, 0x58),
        K::NumpadSubtract => (0x6D, 0x4A),
        K::NumpadAdd => (0x6B, 0x4E),
        K::NumpadMultiply => (0x6A, 0x37),
        K::NumpadDivide => (0x6F, 0x135),
        K::NumpadDecimal => (0x6E, 0x53),
        K::NumpadEnter => (0x0D, 0x11C),
        K::NumLock => (0x90, 0x145),
        K::CapsLock => (0x14, 0x3A),
        K::ScrollLock => (0x91, 0x46),
        K::Pause => (0x13, 0x45),
        K::PrintScreen => (0x2C, 0x137),
        K::ContextMenu => (0x5D, 0x15D),
        K::IntlBackslash => (0xE2, 0x56),
        _ => return None,
    })
}

/// A key event's `(virtual key, scan code)`: the physical key first, then what the key types
/// (a laptop's Fn+arrow Page Up can come with no physical code). A numpad key with Num Lock off
/// types a navigation key; Windows then sends that key's virtual key with the numpad's own
/// (non-extended) scan code, and so does this.
pub(super) fn win32_key(physical: PhysicalKey, logical: &Key) -> Option<(u8, u16)> {
    if let PhysicalKey::Code(code) = physical {
        let numpad = NUMPAD_DIGITS
            .iter()
            .chain(std::iter::once(&(K::NumpadDecimal, 0x53)))
            .find(|&&(k, _)| k == code);
        let nav = match logical {
            Key::Named(n) => navigation_vk(*n),
            _ => None,
        };
        if let (Some(&(_, scan)), Some(vk)) = (numpad, nav) {
            return Some((vk, scan));
        }
        if let Some(k) = win32(code) {
            return Some(k);
        }
    }
    match logical {
        Key::Named(n) => navigation_code(*n).and_then(win32),
        _ => None,
    }
}

/// The navigation keys a key can type without a physical code of its own (Fn layers, numpad).
fn navigation_code(n: NamedKey) -> Option<K> {
    Some(match n {
        NamedKey::PageUp => K::PageUp,
        NamedKey::PageDown => K::PageDown,
        NamedKey::Home => K::Home,
        NamedKey::End => K::End,
        NamedKey::Insert => K::Insert,
        NamedKey::Delete => K::Delete,
        NamedKey::ArrowUp => K::ArrowUp,
        NamedKey::ArrowDown => K::ArrowDown,
        NamedKey::ArrowLeft => K::ArrowLeft,
        NamedKey::ArrowRight => K::ArrowRight,
        _ => return None,
    })
}

/// A numpad key's virtual key with Num Lock off: the navigation key it types, or VK_CLEAR (5).
fn navigation_vk(n: NamedKey) -> Option<u8> {
    if n == NamedKey::Clear {
        return Some(0x0C);
    }
    navigation_code(n).and_then(win32).map(|(vk, _)| vk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{NativeKey, NativeKeyCode};

    fn code(k: K, logical: Key) -> Option<(u8, u16)> {
        win32_key(PhysicalKey::Code(k), &logical)
    }

    fn ch(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn numpad_digits_with_num_lock_on_are_the_numpad_keys() {
        assert_eq!(code(K::Numpad9, ch("9")), Some((0x69, 0x49)));
        assert_eq!(code(K::Numpad0, ch("0")), Some((0x60, 0x52)));
        assert_eq!(code(K::Numpad5, ch("5")), Some((0x65, 0x4C)));
        assert_eq!(code(K::NumpadDecimal, ch(".")), Some((0x6E, 0x53)));
    }

    #[test]
    fn numpad_keys_with_num_lock_off_are_navigation_keys_with_the_numpad_scan_code() {
        assert_eq!(code(K::Numpad9, Key::Named(NamedKey::PageUp)), Some((0x21, 0x49)));
        assert_eq!(code(K::Numpad3, Key::Named(NamedKey::PageDown)), Some((0x22, 0x51)));
        assert_eq!(code(K::Numpad7, Key::Named(NamedKey::Home)), Some((0x24, 0x47)));
        assert_eq!(code(K::Numpad8, Key::Named(NamedKey::ArrowUp)), Some((0x26, 0x48)));
        assert_eq!(code(K::Numpad5, Key::Named(NamedKey::Clear)), Some((0x0C, 0x4C)));
        assert_eq!(code(K::NumpadDecimal, Key::Named(NamedKey::Delete)), Some((0x2E, 0x53)));
    }

    #[test]
    fn the_other_numpad_and_lock_keys_are_mapped() {
        let none = || Key::Unidentified(NativeKey::Unidentified);
        // GreyMinus / GreyPlus: the game's default map zoom keys.
        assert_eq!(code(K::NumpadSubtract, ch("-")), Some((0x6D, 0x4A)));
        assert_eq!(code(K::NumpadAdd, ch("+")), Some((0x6B, 0x4E)));
        assert_eq!(code(K::NumpadMultiply, ch("*")), Some((0x6A, 0x37)));
        assert_eq!(code(K::NumpadDivide, ch("/")), Some((0x6F, 0x135)));
        assert_eq!(code(K::NumpadEnter, Key::Named(NamedKey::Enter)), Some((0x0D, 0x11C)));
        assert_eq!(code(K::NumLock, none()), Some((0x90, 0x145)));
        assert_eq!(code(K::CapsLock, none()), Some((0x14, 0x3A)));
        assert_eq!(code(K::ScrollLock, none()), Some((0x91, 0x46)));
        assert_eq!(code(K::Pause, none()), Some((0x13, 0x45)));
        assert_eq!(code(K::PrintScreen, none()), Some((0x2C, 0x137)));
        assert_eq!(code(K::ContextMenu, none()), Some((0x5D, 0x15D)));
        assert_eq!(code(K::IntlBackslash, ch("\\")), Some((0xE2, 0x56)));
    }

    #[test]
    fn a_key_with_no_physical_code_is_mapped_from_what_it_types() {
        let fn_key = PhysicalKey::Unidentified(NativeKeyCode::Xkb(0));
        assert_eq!(win32_key(fn_key, &Key::Named(NamedKey::PageUp)), Some((0x21, 0x149)));
        assert_eq!(win32_key(fn_key, &Key::Named(NamedKey::End)), Some((0x23, 0x14F)));
        assert_eq!(win32_key(fn_key, &ch("q")), None);
    }

    /// What this backend sends for the numpad with Num Lock off (Windows: Clear for 5; X11 and
    /// Wayland: no named key for 5, so NumPad5 itself) goes through the claim of a TEST RUN as the
    /// numpad key, and the real navigation keys keep their meaning.
    #[test]
    fn the_numpad_with_num_lock_off_is_claimed_as_the_numpad() {
        use crate::window::{HeadlessBackend, HostEvent, WindowSys};
        use winit::keyboard::NativeKey;
        let named = Key::Named;
        let keys = [
            (K::Numpad7, named(NamedKey::Home), Some(0x67)),
            (K::Numpad8, named(NamedKey::ArrowUp), Some(0x68)),
            (K::Numpad9, named(NamedKey::PageUp), Some(0x69)),
            (K::Numpad5, named(NamedKey::Clear), Some(0x65)),
            (K::Numpad5, Key::Unidentified(NativeKey::Xkb(0xFF9D)), Some(0x65)),
            (K::Numpad6, named(NamedKey::ArrowRight), Some(0x66)),
            (K::NumpadDecimal, named(NamedKey::Delete), Some(0x6E)),
            (K::Delete, named(NamedKey::Delete), Some(0x2E)),
            (K::Home, named(NamedKey::Home), None),
            (K::ArrowUp, named(NamedKey::ArrowUp), None),
            (K::PageUp, named(NamedKey::PageUp), None),
            (K::ArrowRight, named(NamedKey::ArrowRight), None),
        ];
        let mut backend = HeadlessBackend::new(640, 480);
        for (k, logical, _) in &keys {
            let (vk, scan) = win32_key(PhysicalKey::Code(*k), logical).unwrap_or_else(|| panic!("{k:?}"));
            backend.push(HostEvent::Key { vk, scan, down: true });
        }
        let mut w = WindowSys::new(Box::new(backend));
        for vk in [0x67, 0x68, 0x69, 0x65, 0x66, 0x2E, 0x6E] {
            w.claimed_keys[vk] = true;
        }
        w.pump();
        let claimed: Vec<u8> = w.claimed.iter().filter_map(|e| if let HostEvent::Key { vk, .. } = e { Some(*vk) } else { None }).collect();
        let want: Vec<u8> = keys.iter().filter_map(|(_, _, v)| *v).collect();
        assert_eq!(claimed, want);
        for (vk, held) in [(0x24, true), (0x26, true), (0x21, true), (0x27, true), (0x0C, false), (0x2E, false)] {
            assert_eq!(w.input.vk[vk], held, "{vk:#x}: only the real navigation keys reach the game");
        }
    }

    #[test]
    fn mapped_keys_keep_their_physical_meaning() {
        // A key the map knows is the physical key whatever it types (layout-independent binds).
        assert_eq!(code(K::KeyQ, ch("a")), Some((b'Q', 0x10)));
        assert_eq!(code(K::PageUp, Key::Named(NamedKey::PageUp)), Some((0x21, 0x149)));
    }
}
