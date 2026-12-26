//! The table of keys against the keys that the window sends.

use rs3_pad::Key;

/// The game has no name for the menu key and for the extra key of a European keyboard.
const NO_NAME: [u8; 2] = [0x5D, 0xE2];

#[test]
fn every_key_the_window_sends_is_in_the_table_unless_the_game_has_no_name_for_it() {
    let sent: Vec<(u8, u16)> = win_api::window::sendable_keys().collect();
    for &(vk, _) in &sent {
        assert_eq!(Key::from_vk(vk).is_none(), NO_NAME.contains(&vk), "{vk:#x}");
    }
    for key in Key::ALL {
        assert!(sent.contains(&key.codes()), "{key:?}: the window never sends {:?}", key.codes());
    }
}
