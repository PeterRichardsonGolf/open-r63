//! The launcher's window: Home, where a mod profile is picked and played, and the pages around it.

pub mod app;
pub mod art;
pub mod caps;
pub mod facts;
pub mod fallback;
pub mod folder_pick;
pub mod input;
pub mod osk;
pub mod scale;
pub mod setup_flow;
pub mod setup_work;
pub mod single;
pub mod state;
pub mod system;

/// The screens, made from `ui/`.
#[allow(clippy::all)]
pub mod ui {
    slint::include_modules!();
}
