//! The keys of our own functions and of the window: which there are, what the player chose, and how a
//! choice reaches the game's `user.ini` (`docs/superpowers/specs/2026-12-26-launcher-key-settings-design.md`).

pub mod functions;
pub mod names;
pub mod readers;

pub use functions::{Function, Needs, Page, Section};
