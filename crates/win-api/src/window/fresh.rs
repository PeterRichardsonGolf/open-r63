//! Which key events of the host window count: the window system also makes up releases and presses
//! when the focus changes, and repeats a key that is held.

use super::{VK_F10, VK_F12};

/// Where a key of the host (F10, F12) is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Held {
    #[default]
    No,
    /// Pressed in this window.
    Here,
    /// Held since before the window got the focus: it is no press until it was released.
    Before,
}

/// The filter between the window system's key events and [`HostEvent`](super::HostEvent)s.
///
/// A window that loses the focus is told of made-up releases on X11 and Windows, and of none on
/// Wayland. `WindowSys` releases what is held itself on every system, so they are dropped. (They
/// are the only made-up releases winit has.) When the focus comes back, X11 and Windows make up a
/// press of each key still held, and its repeats follow; on X11 the first one is not marked as a
/// repeat. None of that is a press of F10 or F12, but a real one is, even if the last release went
/// to another window.
#[derive(Debug, Default)]
pub struct FreshKeys {
    f10: Held,
    f12: Held,
}

impl FreshKeys {
    /// The window lost the focus: the releases from now on go elsewhere.
    pub fn focus_lost(&mut self) {
        *self = Self::default();
    }

    /// Whether the event is to be passed on. `made_up`: winit's `is_synthetic`.
    pub fn pass(&mut self, vk: u8, down: bool, made_up: bool, repeat: bool) -> bool {
        if made_up && !down {
            return false;
        }
        let held = match vk {
            VK_F10 => &mut self.f10,
            VK_F12 => &mut self.f12,
            _ => return true,
        };
        if !down {
            return std::mem::take(held) != Held::Before;
        }
        if *held == Held::No {
            *held = if made_up || repeat {
                Held::Before
            } else {
                Held::Here
            };
        }
        *held == Held::Here && !made_up
    }
}
