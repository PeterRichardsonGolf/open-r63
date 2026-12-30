//! Pad support, the Steam Controller (2026) first: the pad becomes a host-side keyboard and mouse.
//!
//! Everything except [`sdl`] is pure arithmetic with no device access, so it is unit-tested
//! without hardware. [`mapper::Mapper`] turns one frame of [`mapper::PadState`] into [`Out`]
//! events, which the launcher converts to the window layer's host events.

pub mod choose;
pub mod chords;
pub mod detect;
pub mod dpad;
pub mod ds5;
pub mod gestures;
pub mod gyro;
pub mod keys;
pub mod layout;
pub mod lizard;
pub mod mapper;
pub mod menu;
pub mod probe;
pub mod rose;
pub mod script;
pub mod swipe;
pub mod math;
pub mod telemetry;
pub mod trackpad;

#[cfg(feature = "sdl")]
pub mod sdl;
#[cfg(feature = "sdl")]
#[doc(hidden)]
pub mod virtual_pad;

pub use keys::{Input, Key};
pub use mapper::{Mapper, PadState};

/// One input event for the game, in the same terms as the window layer's host events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Out {
    Key {
        vk: u8,
        scan: u16,
        down: bool,
    },
    /// 0 left, 1 right, 2 middle, 3 and 4 the side buttons.
    MouseButton {
        button: u8,
        down: bool,
    },
    /// Relative mouse counts.
    MouseDelta {
        dx: i32,
        dy: i32,
    },
    /// Mouse wheel, in Windows units (120 per notch; positive is up).
    Wheel {
        delta: i32,
    },
}
