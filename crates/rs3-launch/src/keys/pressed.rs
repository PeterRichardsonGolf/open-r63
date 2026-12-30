//! Which key, mouse button or wheel an event of the window system is, for a page that waits for one.

use rs3_pad::{Input, Key};
use win_api::window::key_codes;
use win_api::window::winit_event::{MouseButton, MouseScrollDelta, WindowEvent};

/// The input of an event, whether it goes down or up. `None`: it is of something else, or of a key that the
/// game has no name for.
pub fn input_of(e: &WindowEvent) -> Option<Input> {
    match e {
        WindowEvent::KeyboardInput { event, .. } => {
            let (vk, scan) = key_codes(event.physical_key, &event.logical_key)?;
            key_at(vk, scan).map(Input::Key)
        }
        WindowEvent::MouseInput { button, .. } => {
            let n = match button {
                MouseButton::Left => 0,
                MouseButton::Right => 1,
                MouseButton::Middle => 2,
                MouseButton::Back => 3,
                MouseButton::Forward => 4,
                MouseButton::Other(_) => return None,
            };
            Some(Input::Mouse(n))
        }
        WindowEvent::MouseWheel { delta, .. } => {
            let y = match delta {
                MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                MouseScrollDelta::PixelDelta(p) => p.y,
            };
            (y != 0.0).then_some(Input::Wheel(y > 0.0))
        }
        _ => None,
    }
}

/// The key at a place of the keyboard: a numpad key is itself with Num Lock off too, when it has another
/// number. The second Shift, Ctrl, Alt and Enter have a place of their own, and count by their number.
fn key_at(vk: u8, scan: u16) -> Option<Key> {
    Key::ALL.into_iter().find(|k| k.codes().1 == scan).or_else(|| Key::from_vk(vk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use win_api::window::winit_event::{DeviceId, ElementState, TouchPhase};

    #[test]
    fn every_key_the_window_sends_is_found_by_its_place() {
        for (vk, scan) in win_api::window::sendable_keys() {
            assert_eq!(key_at(vk, scan), Key::from_vk(vk), "{vk:#x} {scan:#x}");
            // 0x5D and 0xE2 have no name in the game.
            assert_eq!(key_at(vk, scan).is_some(), !matches!(vk, 0x5D | 0xE2), "{vk:#x} {scan:#x}");
        }
        assert_eq!((key_at(0x5D, 0x15D), key_at(0xE2, 0x56)), (None, None));
    }

    #[test]
    fn a_numpad_key_without_num_lock_is_itself() {
        assert_eq!(key_at(0x2D, 0x52), Some(Key::NumPad0));
        assert_eq!(key_at(0x26, 0x48), Some(Key::NumPad8));
        assert_eq!(key_at(0x0C, 0x4C), Some(Key::NumPad5));
        assert_eq!(key_at(0x2D, 0x152), Some(Key::Insert));
        assert_eq!(key_at(0x26, 0x148), Some(Key::Up));
    }

    #[test]
    fn mouse_buttons_and_the_wheel() {
        let device_id = DeviceId::dummy();
        let button = |button| input_of(&WindowEvent::MouseInput { device_id, state: ElementState::Pressed, button });
        let names = |i: Option<Input>| i.map(Input::shown);
        assert_eq!(names(button(MouseButton::Left)), Some("Left Mouse Button"));
        assert_eq!(names(button(MouseButton::Right)), Some("Right Mouse Button"));
        assert_eq!(names(button(MouseButton::Middle)), Some("Middle Mouse Button"));
        assert_eq!(names(button(MouseButton::Back)), Some("Mouse Button 4"));
        assert_eq!(names(button(MouseButton::Forward)), Some("Mouse Button 5"));
        assert_eq!(button(MouseButton::Other(9)), None);
        let wheel = |y| {
            let delta = MouseScrollDelta::LineDelta(1.0, y);
            input_of(&WindowEvent::MouseWheel { device_id, delta, phase: TouchPhase::Moved })
        };
        assert_eq!([wheel(1.0), wheel(-1.0), wheel(0.0)], [Some(Input::Wheel(true)), Some(Input::Wheel(false)), None]);
        assert_eq!(input_of(&WindowEvent::CloseRequested), None);
    }
}
