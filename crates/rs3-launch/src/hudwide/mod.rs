//! The widescreen HUD (`widescreen_hud` in `settings.toml`, on by default): at any aspect ratio
//! the in-mission HUD keeps the proportions it has at 640x480, piece and text by one factor.
//! This is a port of the widescreen HUD of **EnhancedRS3** by Joshhhuaaa
//! (<https://github.com/Joshhhuaaa/EnhancedRS3>, MIT licence, `src/features/hud_widescreen.cpp`;
//! see `CREDITS.md`). The anchor regions, the HUD scale formula, the edge split and the font
//! pick in [`rules`] are EnhancedRS3's; the generalisations (a HUD size setting, the ultrawide
//! area, aspects narrower than 4:3, labels that break only at spaces) are ours.

pub mod hooks;
pub mod rules;

pub use hooks::menus::{fill as menu_fill, install as install_menus, install_videos, installed as menus_scaled, scale as menu_scale};
pub use hooks::{BLOCK, Config, Fonts, Sharp, Stats, install, install_at, stats, status_line};
