//! The keys of our own functions and of the window: which there are, what the player chose, and how a
//! choice reaches the game's `user.ini` (`docs/superpowers/specs/2026-12-26-launcher-key-settings-design.md`).

pub mod choices;
pub mod functions;
pub mod ini;
pub mod names;
pub mod note;
pub mod plan;
pub mod pressed;
pub mod readers;
pub mod start;
pub mod view;

pub use functions::{Function, Needs, Page, Section};
pub use start::Keys;

/// The note of a start beside each `user.ini`: what stood under our lines, and what the player changed in
/// the game.
pub const NOTE: &str = "user.ini.rs3-keys";
