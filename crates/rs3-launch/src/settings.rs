//! Client settings: `settings.toml` in the player's data folder (the root that also holds
//! `mods/`, `sessions/` and `mod-profiles/`).
//!
//! The file is flat `key = value` lines (a TOML subset: `#` comments, integers, booleans).
//! Missing keys take their defaults, an unknown key or a bad value warns and is skipped, and an
//! environment variable (`RS3_<KEY>`, upper case) overrides the file. The effective settings
//! are logged at start and sit in the session's `start` event.
//!
//! The principle: faithful by default. Visual-only options (anisotropic filtering) default on;
//! anything that changes the game's behaviour or look defaults off or neutral. The exception is
//! `hud_fit_weapon_name`, on by default by our choice (2026-11-27): it only changes a
//! weapon name the original would wrap onto the ammo count. `squad_orders` is on by default too, in
//! mod profiles only. A profile's pack can also set a
//! default (`pack_grade`, `pack_smaa`, `pack_widescreen_reticle`): what the pack's own install runs.

use std::collections::HashSet;
use std::path::Path;

use rs3_pad::choose::PadPin;
use rs3_pad::gyro::GyroMode;
use serde_json::{Value, json};

use crate::PadMode;

/// File name inside the data folder.
pub const FILE: &str = "settings.toml";

/// How the host window opens (`display_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// Borderless fullscreen on the monitor (F11 / Alt+Enter toggles).
    Borderless,
    /// A window as large as the mission's picture, or smaller in its shape when it does not fit.
    Windowed,
}

/// What size a mission is rendered at (`render_size`). The menus and the debriefing are 640x480
/// with each of them, scaled into the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderSize {
    /// The game's own resolution (its ini and menu).
    Game,
    /// The host window's size, whatever the game has set (EnhancedRS3's borderless mode).
    Native,
    /// This size, whatever the game has set: [`RENDER_MIN`] to [`RENDER_MAX`].
    Size(u32, u32),
}

/// The least and the most of a `render_size` of its own. The game's menus need 640x480, and every
/// graphics card draws up to 8192x8192.
pub const RENDER_MIN: (u32, u32) = (640, 480);
pub const RENDER_MAX: (u32, u32) = (8192, 8192);

impl DisplayMode {
    pub fn name(self) -> &'static str {
        match self {
            DisplayMode::Borderless => "borderless",
            DisplayMode::Windowed => "windowed",
        }
    }
}

impl RenderSize {
    /// As the settings file has it.
    pub fn name(self) -> String {
        match self {
            RenderSize::Game => "game".into(),
            RenderSize::Native => "native".into(),
            RenderSize::Size(w, h) => format!("{w}x{h}"),
        }
    }
}

/// The effective client settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Forced anisotropic filtering, 0 to 16. 0 and 1 leave the game's own request alone.
    pub anisotropy: u32,
    /// Frame-rate cap in frames per second (0: off, at least 10 otherwise).
    pub fps_limit: u32,
    /// Frame-rate cap while a menu is up (0: off, at least 10 otherwise; none, or `auto` in the file: as fast as the
    /// monitor refreshes, see `resolve_menu_fps_limit`). The lower of this and `fps_limit` applies there. Uncapped menus
    /// run at hundreds of frames a second and only heat the machine.
    pub menu_fps_limit: Option<u32>,
    /// Frames wait for the screen's refresh, so the picture does not tear. `rs3 play --vsync` wins.
    pub vsync: bool,
    /// Skip the startup logos and the intro movie.
    pub skip_intros: bool,
    /// Image brightness as a percentage (100: neutral), 0 to 300.
    pub brightness: u32,
    /// Image contrast as a percentage (100: neutral), 0 to 300.
    pub contrast: u32,
    /// Colour saturation as a percentage (100: neutral, 0: grayscale), 0 to 300.
    pub saturation: u32,
    /// Horizontal field of view in degrees (0: the game's or the mod's own value, otherwise
    /// 65 to 140; 1, or `auto` in the file: from the screen's shape, as EnhancedRS3's 1; 2, or `auto-unless-mod`: the
    /// same where no mod sets one, see `fov_for`). Zoom and scopes stay relative to it.
    pub fov: u32,
    /// How the pad's command roses are held: `hold` (open while the button is held, release
    /// fires) or `toggle` (opens on the hold and stays open; confirm, cancel or press again).
    pub rose_mode: rs3_pad::mapper::RoseMode,
    /// SMAA antialiasing of each finished frame (luma edges, EnhancedRS3's settings). Off for
    /// vanilla; a profile whose pack's `EnhancedRS3.ini` turns it on takes that as the default.
    pub smaa: bool,
    /// Draw a weapon name too wide for the HUD's weapon panel in the 12pt HUD font instead of
    /// wrapping it onto the ammo count (`RS3_HUD_FIT_NAME` also overrides it).
    pub hud_fit_weapon_name: bool,
    /// Scale the hip reticle with the HUD (viewport height / 480), as the Community Edition's
    /// EnhancedRS3 does. Off for vanilla; a profile whose pack ships `EnhancedRS3.ini` takes
    /// it on as the default.
    pub widescreen_reticle: bool,
    /// Draw the optic overlays (scope, thermal, device) and the night-vision cone on the screen
    /// centre, as the Community Edition's EnhancedRS3 does with `CenterOptics = 1`. Off for
    /// vanilla; a profile whose pack ships `EnhancedRS3.ini` takes the ini's value as the default.
    pub center_optics: bool,
    /// The widescreen HUD (`hudwide`, a port of EnhancedRS3's): the in-mission HUD keeps its
    /// 640x480 proportions at any aspect ratio, with scaled sharp text and clean tile edges.
    pub widescreen_hud: bool,
    /// The menus of a running mission (Escape, Options, operative selector) at the screen's size
    /// (`menu_size = "screen"`) or as large as the game draws them (`"original"`). Needs the widescreen HUD.
    pub menu_screen: bool,
    /// Stretch the main menus, the debriefing and the loading screen to the screen's edges (EnhancedRS3's
    /// `StretchMenus`); the menus over a mission keep their 4:3 shape. Needs `menu_size = "screen"`. Off for
    /// the plain game; a pack's `StretchMenus` is the default with that pack.
    pub menu_fill: bool,
    /// The HUD's size in percent of the 640x480 proportion (`hud_scale = 1.0` in the file is
    /// 100), 50 to 150.
    pub hud_scale_pct: u32,
    /// The widest aspect the HUD's left and right blocks spread to, in thousandths
    /// (`hud_max_aspect = 1.778` in the file is 1778); 0: the whole screen.
    pub hud_max_aspect_milli: u32,
    /// The small FPS counter at the top right, from the start of the run (Shift+F10 shows or
    /// hides it while playing).
    pub fps_counter: bool,
    /// Twi's Tango AI (a Community Edition mod): the chance, in percent, that a terrorist of
    /// that difficulty tries to suicide bomb the team. `None` leaves the pack's own value (8,
    /// 26 and 44). A profile whose layers have no `system/TangoAI.ini` ignores it.
    pub tango_suicide: [Option<u8>; 3],
    /// The multiplier on physical mouse motion while playing, in thousandths
    /// (`look_sensitivity = 1.0` in the file is 1000), 100 to 10000. EnhancedRS3's
    /// `LookSensitivity`; on top of the game's own slider. The pad has its own.
    pub look_sensitivity_milli: u32,
    /// The same for the pad's look stick and right trackpad. The game's slider has no part in it.
    pub pad_look_sensitivity_milli: u32,
    /// The same while a menu is up (EnhancedRS3's `CursorSensitivity`).
    pub cursor_sensitivity_milli: u32,
    /// The weapon zoom ramps at `zoom_rate` degrees a second at any frame rate above 30 fps
    /// (EnhancedRS3's ZoomRamp); off is the stock ramp, which snaps at high frame rates.
    pub zoom_ramp: bool,
    /// Degrees a second for `zoom_ramp`, 60 to 2000 (210: EnhancedRS3's, the stock feel at 30 fps).
    pub zoom_rate: u32,
    /// The crosshair while zoomed: 0 stock (drawn over the optic), 1 without the centre dot,
    /// 2 hidden (EnhancedRS3's `HideCrosshairWhenZoomed`).
    pub hide_crosshair_zoomed: u8,
    /// The player's own pawn has a shadow, as the others have (EnhancedRS3's OwnShadow).
    pub own_shadow: bool,
    /// Multisample antialiasing of the 3D scene: 0 (off), 2, 4 or 8 samples, the most the GPU
    /// has up to that (EnhancedRS3's `MSAA`).
    pub msaa: u8,
    /// Pawn shadow texture size: 128 (stock), 256, 512, 1024 or 2048 (EnhancedRS3's `ShadowResolution`).
    pub shadow_resolution: u32,
    /// A larger shadow is also sharper (true), or keeps the stock softness (EnhancedRS3's
    /// `ShadowDetail`).
    pub shadow_detail: bool,
    /// We offer EAX to the game (the EAX 3 reverb in our audio layer); the game's own EAX box
    /// still decides. False greys the box, as a card without EAX would.
    pub eax: bool,
    /// Room-aware echo: a sound in another of the map's sound zones than the listener sends less
    /// to the reverb. Acts only while the game's EAX is on.
    pub eax_rooms: bool,
    /// `display_mode`: borderless (default) or windowed.
    pub display_mode: DisplayMode,
    /// `render_size`: game (default), native or a size.
    pub render_size: RenderSize,
    /// `fps_limit = auto` (or EnhancedRS3's -1): the monitor's refresh rate minus 3.
    pub fps_limit_auto: bool,
    /// `pad`: `auto` (use a pad if one is found), `on` (also say when none is) or `off`.
    /// `rs3 play --pad` wins.
    pub pad: PadMode,
    /// `pad_device`: which pads may drive the game, `auto` (the one that is used), `steam` (Steam
    /// Controllers) or `gamepad` (all others). `rs3 play --pad-device` wins.
    pub pad_device: PadPin,
    /// `gyro`: aim with the pad's gyro, `off`, `zoomed` or `always`. `rs3 play --gyro` wins.
    pub gyro: GyroMode,
    /// `aim_assist`: the game's own auto-aim level while the pad aims, 0 (off) to 3.
    /// `rs3 play --aim-assist` wins.
    pub aim_assist: u8,
    /// `mouse_aim_snap`: the same while the mouse aims; none (`game`): as set in the game.
    pub mouse_aim_snap: Option<u8>,
    /// Our squad orders (the SmartTarget script mod, and ECTFix where the profile runs Elite
    /// Counter-Terror's squad AI) in every mod profile; see [`crate::builtin_layers`]. Off wins
    /// over a profile that lists the layers. Vanilla never has them.
    pub squad_orders: bool,
    /// `exec`: how the game's code runs. `RS3_EXEC` has values of its own and wins; see
    /// [`crate::backend::choice`].
    pub exec: ExecSetting,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            anisotropy: 16,
            fps_limit: 0,
            menu_fps_limit: None,
            vsync: true,
            skip_intros: false,
            brightness: 100,
            contrast: 100,
            saturation: 100,
            fov: 0,
            rose_mode: rs3_pad::mapper::RoseMode::Hold,
            smaa: false,
            hud_fit_weapon_name: true,
            // On with the widescreen HUD (as EnhancedRS3 does).
            widescreen_reticle: true,
            center_optics: false,
            widescreen_hud: true,
            menu_screen: true,
            menu_fill: false,
            hud_scale_pct: 100,
            hud_max_aspect_milli: 1778,
            fps_counter: false,
            // Our choice (2026-11-28): the pack's 26% and 44% are too lethal for a stack.
            tango_suicide: [Some(3), Some(5), Some(10)],
            look_sensitivity_milli: 1000,
            pad_look_sensitivity_milli: 1000,
            cursor_sensitivity_milli: 1000,
            zoom_ramp: true,
            zoom_rate: 210,
            hide_crosshair_zoomed: 0,
            // On, as EnhancedRS3 has it. The game itself never draws it.
            own_shadow: true,
            msaa: 0,
            shadow_resolution: 128,
            shadow_detail: true,
            eax: true,
            eax_rooms: true,
            display_mode: DisplayMode::Borderless,
            render_size: RenderSize::Game,
            fps_limit_auto: false,
            pad: PadMode::Auto,
            pad_device: PadPin::Auto,
            gyro: GyroMode::Off,
            aim_assist: 1,
            mouse_aim_snap: None,
            squad_orders: true,
            exec: ExecSetting::Auto,
        }
    }
}

/// `exec`: how the game's code runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecSetting {
    /// Directly on the processor where that is this system's default and the machine allows it.
    #[default]
    Auto,
    /// Always through the translator.
    Safe,
}

impl ExecSetting {
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Safe => "safe",
        }
    }
}

/// `hud_scale` in percent and `hud_max_aspect` in thousandths: the least and the most.
const HUD_SCALE_PCT: (u32, u32) = (50, 150);
const HUD_ASPECT_MILLI: (u32, u32) = (1333, 4000);

/// The highest `aim_assist` and `mouse_aim_snap` level (the game's own auto-aim has 0 to 3).
pub const MAX_AIM_ASSIST: u8 = 3;

/// The lowest frame-rate cap taken as meant.
const MIN_FPS_LIMIT: u32 = 10;
/// The most that `menu_fps_limit = auto` gives.
const MENU_FPS_MAX: u32 = 165;

/// Every key, in the order the log and the docs list them.
pub(crate) const KEYS: [&str; 44] = [
    "anisotropy",
    "fps_limit",
    "menu_fps_limit",
    "vsync",
    "skip_intros",
    "brightness",
    "contrast",
    "saturation",
    "fov",
    "rose_mode",
    "smaa",
    "hud_fit_weapon_name",
    "widescreen_reticle",
    "center_optics",
    "widescreen_hud",
    "menu_size",
    "menu_fill",
    "hud_scale",
    "hud_max_aspect",
    "fps_counter",
    "tango_suicide_recruit",
    "tango_suicide_veteran",
    "tango_suicide_elite",
    "look_sensitivity",
    "pad_look_sensitivity",
    "cursor_sensitivity",
    "zoom_ramp",
    "zoom_rate",
    "hide_crosshair_zoomed",
    "own_shadow",
    "msaa",
    "shadow_resolution",
    "shadow_detail",
    "eax",
    "eax_rooms",
    "display_mode",
    "render_size",
    "pad",
    "pad_device",
    "gyro",
    "aim_assist",
    "mouse_aim_snap",
    "squad_orders",
    "exec",
];

/// The largest `shadow_resolution` (EnhancedRS3's).
const SHADOW_MAX: u32 = 2048;

/// A pack's `MSAA` as EnhancedRS3 takes it: the largest count of 8, 4, 2 not above it, else off.
fn msaa_count(n: u32) -> u8 {
    [8u8, 4, 2].into_iter().find(|&c| u32::from(c) <= n).unwrap_or(0)
}

/// `look_sensitivity`, `pad_look_sensitivity` and `cursor_sensitivity` in thousandths: the least and the most.
const SENSITIVITY_MILLI: (u32, u32) = (100, 10_000);
/// `zoom_rate` in degrees a second: the least and the most.
const ZOOM_RATE: (u32, u32) = (60, 2000);

/// Short environment names some keys also take (applied after the key's own `RS3_<KEY>`).
const ENV_ALIASES: [(&str, &str); 1] = [("hud_fit_weapon_name", "RS3_HUD_FIT_NAME")];

/// A true-or-false setting as the file and the environment write it.
pub fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" => Some(true),
        "false" | "0" | "off" | "no" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// Sets `key` from text. `Err` is the warning to show (the setting is left as it was).
    fn set(&mut self, key: &str, value: &str) -> Result<Option<String>, String> {
        let num = |max: u32| -> Result<(u32, Option<String>), String> {
            let n: u32 = value
                .parse()
                .map_err(|_| format!("{key} = {value:?} is not a whole number; ignored"))?;
            Ok(if n > max {
                (max, Some(format!("{key} = {n} is above {max}; using {max}")))
            } else {
                (n, None)
            })
        };
        match key {
            "anisotropy" => {
                let (n, w) = num(16)?;
                self.anisotropy = n;
                Ok(w)
            }
            "fps_limit" if value.eq_ignore_ascii_case("auto") || value.trim() == "-1" => {
                self.fps_limit = 0;
                self.fps_limit_auto = true;
                Ok(None)
            }
            "display_mode" => {
                self.display_mode = match value.to_ascii_lowercase().as_str() {
                    "borderless" => DisplayMode::Borderless,
                    "windowed" => DisplayMode::Windowed,
                    _ => return Err(format!("{key} = {value:?} is not borderless or windowed; ignored")),
                };
                Ok(None)
            }
            "menu_size" => {
                self.menu_screen = match value.to_ascii_lowercase().as_str() {
                    "screen" => true,
                    "original" => false,
                    _ => return Err(format!("{key} = {value:?} is not screen or original; ignored")),
                };
                Ok(None)
            }
            "exec" => {
                self.exec = match value.to_ascii_lowercase().as_str() {
                    "auto" => ExecSetting::Auto,
                    "safe" => ExecSetting::Safe,
                    _ => return Err(format!("{key} = {value:?} is not auto or safe; ignored")),
                };
                Ok(None)
            }
            "render_size" => {
                self.render_size = match value.to_ascii_lowercase().as_str() {
                    "game" => RenderSize::Game,
                    "native" => RenderSize::Native,
                    text => {
                        let (min, max) = (RENDER_MIN, RENDER_MAX);
                        let size = text
                            .split_once('x')
                            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                        let fits = |s: &(u32, u32)| {
                            (min.0..=max.0).contains(&s.0) && (min.1..=max.1).contains(&s.1)
                        };
                        let Some((w, h)) = size.filter(fits) else {
                            return Err(format!(
                                "{key} = {value:?} is not game, native or a size from {}x{} to {}x{}; ignored",
                                min.0, min.1, max.0, max.1
                            ));
                        };
                        RenderSize::Size(w, h)
                    }
                };
                Ok(None)
            }
            "menu_fps_limit" if value.eq_ignore_ascii_case("auto") => {
                self.menu_fps_limit = None;
                Ok(None)
            }
            "fps_limit" | "menu_fps_limit" => {
                let (n, w) = num(1000)?;
                let slot = if key == "fps_limit" {
                    self.fps_limit_auto = false;
                    &mut self.fps_limit
                } else {
                    self.menu_fps_limit.insert(n)
                };
                if n != 0 && n < MIN_FPS_LIMIT {
                    *slot = MIN_FPS_LIMIT;
                    return Ok(Some(format!(
                        "{key} = {n} is below {MIN_FPS_LIMIT}; using {MIN_FPS_LIMIT} (0 turns the limit off)"
                    )));
                }
                *slot = n;
                Ok(w)
            }
            "vsync" | "skip_intros" | "smaa" | "hud_fit_weapon_name" | "widescreen_reticle" | "center_optics" | "widescreen_hud" | "menu_fill"
            | "zoom_ramp" | "own_shadow" | "shadow_detail" | "eax" | "eax_rooms" | "squad_orders" | "fps_counter" => {
                let on = parse_bool(value)
                    .ok_or_else(|| format!("{key} = {value:?} is not true or false; ignored"))?;
                match key {
                    "vsync" => self.vsync = on,
                    "smaa" => self.smaa = on,
                    "skip_intros" => self.skip_intros = on,
                    "widescreen_reticle" => self.widescreen_reticle = on,
                    "center_optics" => self.center_optics = on,
                    "widescreen_hud" => self.widescreen_hud = on,
                    "menu_fill" => self.menu_fill = on,
                    "fps_counter" => self.fps_counter = on,
                    "zoom_ramp" => self.zoom_ramp = on,
                    "own_shadow" => self.own_shadow = on,
                    "shadow_detail" => self.shadow_detail = on,
                    "eax" => self.eax = on,
                    "eax_rooms" => self.eax_rooms = on,
                    "squad_orders" => self.squad_orders = on,
                    _ => self.hud_fit_weapon_name = on,
                }
                Ok(None)
            }
            "brightness" | "contrast" | "saturation" => {
                let (n, w) = num(300)?;
                match key {
                    "brightness" => self.brightness = n,
                    "contrast" => self.contrast = n,
                    _ => self.saturation = n,
                }
                Ok(w)
            }
            "hud_scale" | "hud_max_aspect" => {
                let v: f32 = value
                    .parse()
                    .ok()
                    .filter(|v: &f32| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| format!("{key} = {value:?} is not a number; ignored"))?;
                if key == "hud_scale" {
                    let pct = (v * 100.0).round() as u32;
                    self.hud_scale_pct = pct.clamp(HUD_SCALE_PCT.0, HUD_SCALE_PCT.1);
                    return Ok((self.hud_scale_pct != pct).then(|| {
                        format!("{key} = {value} is outside 0.5 to 1.5; using {}", self.hud_scale())
                    }));
                }
                // 0 turns the ultrawide rule off; otherwise no narrower than 4:3.
                let milli = (v * 1000.0).round() as u32;
                self.hud_max_aspect_milli = if milli == 0 { 0 } else { milli.clamp(HUD_ASPECT_MILLI.0, HUD_ASPECT_MILLI.1) };
                Ok((self.hud_max_aspect_milli != milli)
                    .then(|| format!("{key} = {value} is outside 1.333 to 4; using {}", self.hud_max_aspect())))
            }
            "look_sensitivity" | "pad_look_sensitivity" | "cursor_sensitivity" => {
                let v: f64 = value
                    .parse()
                    .ok()
                    .filter(|v: &f64| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| format!("{key} = {value:?} is not a number; ignored"))?;
                let milli = (v * 1000.0).round().min(f64::from(u32::MAX)) as u32;
                let got = milli.clamp(SENSITIVITY_MILLI.0, SENSITIVITY_MILLI.1);
                *match key {
                    "look_sensitivity" => &mut self.look_sensitivity_milli,
                    "pad_look_sensitivity" => &mut self.pad_look_sensitivity_milli,
                    _ => &mut self.cursor_sensitivity_milli,
                } = got;
                Ok((got != milli).then(|| format!("{key} = {value} is outside 0.1 to 10; using {}", f64::from(got) / 1000.0)))
            }
            "msaa" => {
                let (n, _) = num(u32::MAX)?;
                self.msaa = match n {
                    0 | 1 => 0,
                    2 | 4 | 8 => n as u8,
                    _ => return Err(format!("{key} = {n} is not 0, 2, 4 or 8; ignored")),
                };
                Ok(None)
            }
            "shadow_resolution" => {
                let (n, _) = num(u32::MAX)?;
                if !(128..=SHADOW_MAX).contains(&n) || !n.is_power_of_two() {
                    return Err(format!("{key} = {n} is not 128, 256, 512, 1024 or 2048; ignored"));
                }
                self.shadow_resolution = n;
                Ok(None)
            }
            "zoom_rate" => {
                let (n, _) = num(u32::MAX)?;
                self.zoom_rate = n.clamp(ZOOM_RATE.0, ZOOM_RATE.1);
                Ok((self.zoom_rate != n)
                    .then(|| format!("{key} = {n} is outside {} to {}; using {}", ZOOM_RATE.0, ZOOM_RATE.1, self.zoom_rate)))
            }
            "hide_crosshair_zoomed" => {
                let (n, _) = num(u32::MAX)?;
                if n > 2 {
                    return Err(format!("{key} = {n} is not 0, 1 or 2; ignored"));
                }
                self.hide_crosshair_zoomed = n as u8;
                Ok(None)
            }
            "fov" => {
                if value.eq_ignore_ascii_case("auto") {
                    self.fov = crate::fov::AUTO;
                    return Ok(None);
                }
                if value.eq_ignore_ascii_case("auto-unless-mod") {
                    self.fov = crate::fov::AUTO_UNLESS_MOD;
                    return Ok(None);
                }
                let (n, _) = num(u32::MAX)?;
                let (lo, hi) = (crate::fov::MIN_DEGREES, crate::fov::MAX_DEGREES);
                self.fov = if n == 0 || n == crate::fov::AUTO { n } else { n.clamp(lo, hi) };
                Ok((n != 0 && self.fov != n)
                    .then(|| format!("{key} = {n} is outside {lo} to {hi}; using {}", self.fov)))
            }
            "tango_suicide_recruit" | "tango_suicide_veteran" | "tango_suicide_elite" => {
                let tier = ["recruit", "veteran", "elite"].iter().position(|t| key.ends_with(t)).unwrap_or(0);
                if value.eq_ignore_ascii_case("shipped") {
                    self.tango_suicide[tier] = None;
                    return Ok(None);
                }
                let (n, w) = num(100)?;
                self.tango_suicide[tier] = Some(n as u8);
                Ok(w)
            }
            "rose_mode" => {
                self.rose_mode = rs3_pad::mapper::RoseMode::parse(value)
                    .ok_or_else(|| format!("{key} = {value:?} is not hold or toggle; ignored"))?;
                Ok(None)
            }
            "pad" => {
                self.pad = PadMode::parse(&value.to_ascii_lowercase())
                    .ok_or_else(|| format!("{key} = {value:?} is not auto, on or off; ignored"))?;
                Ok(None)
            }
            "pad_device" => {
                self.pad_device = PadPin::parse(&value.to_ascii_lowercase()).ok_or_else(|| {
                    format!("{key} = {value:?} is not auto, steam or gamepad; ignored")
                })?;
                Ok(None)
            }
            "gyro" => {
                self.gyro = GyroMode::parse(&value.to_ascii_lowercase())
                    .ok_or_else(|| format!("{key} = {value:?} is not off, zoomed or always; ignored"))?;
                Ok(None)
            }
            "aim_assist" => {
                let (n, w) = num(u32::from(MAX_AIM_ASSIST))?;
                self.aim_assist = n as u8;
                Ok(w)
            }
            "mouse_aim_snap" if value.eq_ignore_ascii_case("game") => {
                self.mouse_aim_snap = None;
                Ok(None)
            }
            "mouse_aim_snap" => {
                let (n, w) = num(u32::from(MAX_AIM_ASSIST))?;
                self.mouse_aim_snap = Some(n as u8);
                Ok(w)
            }
            _ => Err(format!("unknown setting {key:?}; ignored")),
        }
    }

    /// The settings with `RS3_<KEY>` environment variables applied over them, and the warnings.
    pub fn with_env(mut self, env: impl Fn(&str) -> Option<String>) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let vars = KEYS
            .iter()
            .filter(|key| **key != "exec") // `RS3_EXEC` is the backend's own
            .map(|key| (*key, format!("RS3_{}", key.to_ascii_uppercase())))
            .chain(ENV_ALIASES.iter().map(|(key, var)| (*key, (*var).to_owned())));
        for (key, var) in vars {
            if let Some(v) = env(&var).filter(|v| !v.is_empty()) {
                match self.set(key, &v) {
                    Ok(Some(w)) | Err(w) => warnings.push(format!("{var}: {w}")),
                    Ok(None) => {}
                }
            }
        }
        (self, warnings)
    }

    /// `hud_scale` as a factor (1.0: the 640x480 proportion).
    pub fn hud_scale(&self) -> f32 {
        self.hud_scale_pct as f32 / 100.0
    }

    /// The frame cap in force: `fps_limit`, or with `fps_limit = auto` the monitor's refresh rate
    /// (`refresh_millihz`) less 3 fps (EnhancedRS3's -1), at least the lowest cap. No rate known:
    /// no cap, and the warning to log.
    pub fn resolve_fps_limit(&self, refresh_millihz: Option<u32>) -> (u32, Option<String>) {
        if !self.fps_limit_auto {
            return (self.fps_limit, None);
        }
        match refresh_millihz.filter(|&r| r > 0) {
            Some(r) => (((r + 500) / 1000).saturating_sub(3).max(MIN_FPS_LIMIT), None),
            None => (0, Some("fps_limit = auto: the monitor's refresh rate is not known; no cap".into())),
        }
    }

    /// The menus' frame cap in force: `menu_fps_limit`, or with `auto` the monitor's refresh rate (`refresh_millihz`),
    /// at most [`MENU_FPS_MAX`]. A rate between two numbers is rounded up, since a cap just below it would drop a frame
    /// now and then. No rate known: 60.
    pub fn resolve_menu_fps_limit(&self, refresh_millihz: Option<u32>) -> u32 {
        self.menu_fps_limit.unwrap_or_else(|| match refresh_millihz.filter(|&r| r > 0) {
            Some(r) => r.div_ceil(1000).clamp(MIN_FPS_LIMIT, MENU_FPS_MAX),
            None => 60,
        })
    }

    /// `menu_fps_limit` as the file has it.
    fn menu_fps_limit_name(&self) -> String {
        self.menu_fps_limit.map_or_else(|| "auto".into(), |n| n.to_string())
    }

    /// `look_sensitivity` as a factor.
    pub fn look_sensitivity(&self) -> f64 {
        f64::from(self.look_sensitivity_milli) / 1000.0
    }

    /// `pad_look_sensitivity` as a factor.
    pub fn pad_look_sensitivity(&self) -> f64 {
        f64::from(self.pad_look_sensitivity_milli) / 1000.0
    }

    /// `cursor_sensitivity` as a factor.
    pub fn cursor_sensitivity(&self) -> f64 {
        f64::from(self.cursor_sensitivity_milli) / 1000.0
    }

    /// `mouse_aim_snap` as the settings file has it.
    pub fn mouse_aim_snap_name(&self) -> String {
        self.mouse_aim_snap.map_or_else(|| "game".into(), |n| n.to_string())
    }

    /// Whether the hip reticle is scaled: `widescreen_reticle`, and only with the widescreen
    /// HUD (EnhancedRS3 has no reticle scaling without its widescreen HUD).
    pub fn reticle_scales(&self) -> bool {
        self.widescreen_reticle && self.widescreen_hud
    }

    /// `menu_size` by its name in the file.
    pub fn menu_size(&self) -> &'static str {
        if self.menu_screen { "screen" } else { "original" }
    }

    /// `hud_max_aspect` as a ratio (0: the whole screen).
    pub fn hud_max_aspect(&self) -> f32 {
        self.hud_max_aspect_milli as f32 / 1000.0
    }

    /// Which movies to skip: `(all, only the startup ones)`. `env_skip` is `RS3_SKIP_MOVIES`
    /// (`1` skips every movie, `startup` only the logos and intro) and wins over the file;
    /// `movies_env` is whether `RS3_MOVIES` is set. Headless runs skip every movie unless
    /// asked not to.
    pub fn movie_skip(
        &self,
        env_skip: Option<&str>,
        headless: bool,
        movies_env: bool,
    ) -> (bool, bool) {
        let startup = env_skip == Some("startup") || (env_skip.is_none() && self.skip_intros);
        let all = (env_skip.is_some() && env_skip != Some("startup"))
            || (headless && env_skip.is_none() && !movies_env);
        (all, startup)
    }

    /// The settings as the session's `start` event holds them.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "anisotropy": self.anisotropy,
            "fps_limit": self.fps_limit,
            "menu_fps_limit": self.menu_fps_limit.map_or_else(|| json!("auto"), |n| json!(n)),
            "vsync": self.vsync,
            "skip_intros": self.skip_intros,
            "brightness": self.brightness,
            "contrast": self.contrast,
            "saturation": self.saturation,
            "fov": self.fov,
            "rose_mode": self.rose_mode.name(),
            "smaa": self.smaa,
            "hud_fit_weapon_name": self.hud_fit_weapon_name,
            "widescreen_reticle": self.widescreen_reticle,
            "center_optics": self.center_optics,
            "widescreen_hud": self.widescreen_hud,
            "hud_scale": self.hud_scale(),
            "hud_max_aspect": self.hud_max_aspect(),
            "fps_counter": self.fps_counter,
            "tango_suicide": self.tango_suicide,
            "look_sensitivity": self.look_sensitivity(),
            "pad_look_sensitivity": self.pad_look_sensitivity(),
            "cursor_sensitivity": self.cursor_sensitivity(),
            "zoom_ramp": self.zoom_ramp,
            "zoom_rate": self.zoom_rate,
            "hide_crosshair_zoomed": self.hide_crosshair_zoomed,
            "own_shadow": self.own_shadow,
            "msaa": self.msaa,
            "shadow_resolution": self.shadow_resolution,
            "shadow_detail": self.shadow_detail,
            "eax": self.eax,
            "eax_rooms": self.eax_rooms,
            "display_mode": self.display_mode.name(),
            "render_size": self.render_size.name(),
            "fps_limit_auto": self.fps_limit_auto,
            "pad": self.pad.name(),
            "pad_device": self.pad_device.name(),
            "gyro": self.gyro.name(),
            "aim_assist": self.aim_assist,
            "mouse_aim_snap": self.mouse_aim_snap_name(),
            "squad_orders": self.squad_orders,
            "exec": self.exec.name(),
        });
        // Apart from the rest: `json!` takes no more than this many keys at once.
        v["menu_size"] = self.menu_size().into();
        v["menu_fill"] = self.menu_fill.into();
        v
    }

    /// One log line: `anisotropy=16 fps_limit=0 ...`.
    pub fn summary(&self) -> String {
        format!(
            "anisotropy={} fps_limit={} menu_fps_limit={} vsync={} skip_intros={} brightness={} contrast={} saturation={} fov={} rose_mode={} smaa={} hud_fit_weapon_name={} widescreen_reticle={} center_optics={} widescreen_hud={} hud_scale={} hud_max_aspect={} menu_size={} menu_fill={} fps_counter={} tango_suicide={:?} look_sensitivity={} pad_look_sensitivity={} cursor_sensitivity={} zoom_ramp={} zoom_rate={} hide_crosshair_zoomed={} own_shadow={} msaa={} shadow_resolution={} shadow_detail={} eax={} eax_rooms={} display_mode={} render_size={} fps_limit_auto={} pad={} gyro={} aim_assist={} pad_device={} mouse_aim_snap={} squad_orders={} exec={}",
            self.anisotropy,
            self.fps_limit,
            self.menu_fps_limit_name(),
            self.vsync,
            self.skip_intros,
            self.brightness,
            self.contrast,
            self.saturation,
            self.fov,
            self.rose_mode.name(),
            self.smaa,
            self.hud_fit_weapon_name,
            self.widescreen_reticle,
            self.center_optics,
            self.widescreen_hud,
            self.hud_scale(),
            self.hud_max_aspect(),
            self.menu_size(),
            self.menu_fill,
            self.fps_counter,
            self.tango_suicide,
            self.look_sensitivity(),
            self.pad_look_sensitivity(),
            self.cursor_sensitivity(),
            self.zoom_ramp,
            self.zoom_rate,
            self.hide_crosshair_zoomed,
            self.own_shadow,
            self.msaa,
            self.shadow_resolution,
            self.shadow_detail,
            self.eax,
            self.eax_rooms,
            self.display_mode.name(),
            self.render_size.name(),
            self.fps_limit_auto,
            self.pad.name(),
            self.gyro.name(),
            self.aim_assist,
            self.pad_device.name(),
            self.mouse_aim_snap_name(),
            self.squad_orders,
            self.exec.name()
        )
    }
}

/// Reads settings text over the defaults. Returns the settings and the warnings (unknown keys,
/// bad values, out-of-range values).
pub fn parse(text: &str) -> (Settings, Vec<String>) {
    parse_over(Settings::default(), text)
}

/// [`parse`] over `base` instead of the defaults: keys the text does not set keep `base`.
pub fn parse_over(base: Settings, text: &str) -> (Settings, Vec<String>) {
    let mut s = base;
    let mut warnings = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            warnings.push(format!("line {}: {line:?} is not key = value; ignored", n + 1));
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        match s.set(k, v) {
            Ok(Some(w)) | Err(w) => warnings.push(format!("line {}: {w}", n + 1)),
            Ok(None) => {}
        }
    }
    (s, warnings)
}

/// What [`load`] found.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub settings: Settings,
    pub warnings: Vec<String>,
    /// A `settings.toml` was there (else all defaults and the environment).
    pub from_file: bool,
}

/// The effective settings: `<data_dir>/settings.toml` (missing: defaults), then the
/// environment over it.
pub fn load(data_dir: &Path, env: impl Fn(&str) -> Option<String>) -> Loaded {
    load_over(data_dir, Settings::default(), env)
}

/// Someone has played the original game: its folder has a profile with another picture size than the shipped one's, or
/// one that has no size to be read (another encoding, no rights to it). The shipped one is no player's.
pub fn played_before(game_dir: &Path) -> bool {
    let size = |f: &Path| {
        let text = String::from_utf8_lossy(&std::fs::read(f).ok()?).into_owned();
        let of = |key: &str| {
            text.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_owned())
            })
        };
        Some((of("R6ScreenSizeX")?, of("R6ScreenSizeY")?))
    };
    let Some(profile) = find_ci(game_dir, &["Save", "Profiles", "user.ini"]) else { return false };
    let own = size(&profile);
    own.is_none() || own != find_ci(game_dir, &["system", "DefUser.ini"]).and_then(|f| size(&f))
}

/// A new player's settings file: missions use the screen's size (`render_size = native`), not the 800x600 of the game's
/// own profile, and the field of view follows its shape where no mod sets one (`fov = auto-unless-mod`). Only when nothing of a player is there: no settings file, no profile of the game in an overlay under
/// `data_dir` or in `overlay` (the one of this start), and none of theirs in the game folder ([`played_before`]).
/// Anyone else keeps what they have. It is written down, because the game writes a profile in this very run and the next
/// start would not be a new player's. Returns whether the file was made.
pub fn first_start(data_dir: &Path, overlay: &Path, game_dir: &Path) -> std::io::Result<bool> {
    let file = data_dir.join(FILE);
    let profile = |tree: &Path| find_ci(tree, &["Save", "Profiles", "user.ini"]);
    let overlays = std::fs::read_dir(data_dir.join("overlays")).into_iter().flatten().flatten().map(|e| e.path());
    let mut trees = overlays.chain([data_dir.join("overlay"), overlay.to_path_buf()]);
    if std::fs::symlink_metadata(&file).is_ok() || trees.any(|t| profile(&t).is_some()) || played_before(game_dir) {
        return Ok(false);
    }
    std::fs::create_dir_all(data_dir)?;
    let text: String = crate::setup::run::FIRST_SETTINGS.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
    std::fs::write(&file, text)?;
    Ok(true)
}

impl Settings {
    /// The `fov` this start uses. `auto-unless-mod` is 0 (nothing is touched) where OpenRVS has a field of view of its own,
    /// as in the Community Edition. Else it stays: a mod's controller class can still have one, which `fov.rs` sees.
    /// The game folder's file does not count when the game does not see it (`hidden`).
    pub fn fov_for(&self, overlay: &Path, layers: &[std::path::PathBuf], game_dir: &Path, hidden: &HashSet<String>) -> u32 {
        if self.fov != crate::fov::AUTO_UNLESS_MOD {
            return self.fov;
        }
        const INI: [&str; 2] = ["system", "openrvs.ini"];
        let of_mod = |tree: &Path| {
            let Some(text) = find_ci(tree, &INI).and_then(|f| std::fs::read(f).ok()) else {
                return false;
            };
            let mut inside = false;
            String::from_utf8_lossy(&text).lines().any(|l| {
                let l = l.trim();
                if l.starts_with('[') {
                    inside = l.eq_ignore_ascii_case("[OpenRVS.OpenFOV]");
                }
                inside && l.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("FieldOfView"))
            })
        };
        let shown = || !win_api::Vfs::new(game_dir, game_dir).with_hidden_game(hidden.clone()).hides_game(&INI.join("/"));
        let mods = of_mod(overlay) || layers.iter().any(|t| of_mod(t)) || (of_mod(game_dir) && shown());
        if mods { 0 } else { self.fov }
    }
}

/// [`load`] with `base` as the defaults (a profile's own defaults, such as its pack's colour
/// grade). The file, then the environment, win over `base`.
pub fn load_over(
    data_dir: &Path,
    base: Settings,
    env: impl Fn(&str) -> Option<String>,
) -> Loaded {
    let path = data_dir.join(FILE);
    let (base, mut warnings, from_file) = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let (s, w) = parse_over(base, &text);
            (s, w, true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (base, vec![], false),
        Err(e) => (
            base,
            vec![format!("{}: {e}; using defaults", path.display())],
            false,
        ),
    };
    let (settings, env_warnings) = base.with_env(env);
    warnings.extend(env_warnings);
    Loaded {
        settings,
        warnings,
        from_file,
    }
}

/// The colour grade a profile's layers intend: the `[Color]` section (`Brightness`, `Contrast`,
/// `Saturation`, percentages) of the pack's `system/plugins/EnhancedRS3.ini`, as
/// `(brightness, contrast, saturation)`. A later layer's ini wins; `None` when no layer has one
/// (vanilla and plain mods stay neutral). Missing keys read 100, as the pack's own loader does.
/// The last layer that has an ini decides the whole grade: its missing keys read 100 and the
/// earlier layers' values are not merged in.
pub fn pack_grade(layers: &[std::path::PathBuf]) -> Option<(u32, u32, u32)> {
    layers.iter().rev().find_map(|l| {
        let ini = find_ci(l, &["system", "plugins", "enhancedrs3.ini"])?;
        let text = std::fs::read(ini).ok()?;
        let text = String::from_utf8_lossy(&text);
        let mut inside = false;
        let mut seen = false;
        let mut g = (100, 100, 100);
        for raw in text.lines() {
            let line = raw.split("//").next().unwrap_or("").trim().trim_start_matches('\u{feff}');
            if line.starts_with('[') {
                inside = line.eq_ignore_ascii_case("[Color]");
                seen |= inside;
            } else if inside && let Some((k, v)) = line.split_once('=') {
                let Ok(n) = v.trim().parse::<u32>() else { continue };
                let n = n.min(300);
                match k.trim().to_ascii_lowercase().as_str() {
                    "brightness" => g.0 = n,
                    "contrast" => g.1 = n,
                    "saturation" => g.2 = n,
                    _ => {}
                }
            }
        }
        seen.then_some(g)
    })
}

/// Whether a profile's layers intend SMAA: `SMAA` in the `[Graphics]` section of the pack's
/// `system/plugins/EnhancedRS3.ini`, read the way the pack's `d3d8.dll` reads it (a missing key
/// or an empty value is on, a non-zero number is on, text that is not a number is 0). The last
/// layer that has the ini decides; `None` when no layer has one (vanilla and plain mods).
pub fn pack_smaa(layers: &[std::path::PathBuf]) -> Option<bool> {
    let ini = layers
        .iter()
        .rev()
        .find_map(|l| find_ci(l, &["system", "plugins", "enhancedrs3.ini"]))?;
    let text = std::fs::read(ini).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut inside = false;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            inside = line.split(']').next().is_some_and(|s| s[1..].trim().eq_ignore_ascii_case("graphics"));
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("smaa")
        {
            // An empty value reads as missing (the pack's GetPrivateProfileString returns
            // nothing and its default, 1, stands). Otherwise the leading integer, as `wcstol`
            // takes it: optional sign, then digits.
            let v = v.trim();
            if v.is_empty() {
                return Some(true);
            }
            let digits: String = v
                .char_indices()
                .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
                .map(|(_, c)| c)
                .collect();
            return Some(digits.trim_start_matches(['-', '+']).chars().any(|c| c != '0'));
        }
    }
    Some(true)
}

/// The widescreen reticle's default from the profile's layers: on when a layer ships the pack's
/// `system/plugins/EnhancedRS3.ini` (EnhancedRS3 1.5 has no key for it: it is always on), `None`
/// when no layer does (vanilla and plain mods).
pub fn pack_widescreen_reticle(layers: &[std::path::PathBuf]) -> Option<bool> {
    layers
        .iter()
        .any(|l| find_ci(l, &["system", "plugins", "enhancedrs3.ini"]).is_some())
        .then_some(true)
}

/// Whether a profile's layers intend CenterOptics: `CenterOptics` in the `[HUD]` section of the
/// pack's `system/plugins/EnhancedRS3.ini`, read as EnhancedRS3's own loader does (text after
/// `//` is a comment; `1` or `true` is on, `0` or `false` is off, anything else, and a missing
/// key, keeps its default, which is on). The last layer that has the ini decides; `None` when no
/// layer has one (vanilla and plain mods).
pub fn pack_center_optics(layers: &[std::path::PathBuf]) -> Option<bool> {
    let ini = layers
        .iter()
        .rev()
        .find_map(|l| find_ci(l, &["system", "plugins", "enhancedrs3.ini"]))?;
    let text = std::fs::read(ini).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut inside = false;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            inside = line.split(']').next().is_some_and(|s| s[1..].trim().eq_ignore_ascii_case("hud"));
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("centeroptics")
        {
            let v = v.split("//").next().unwrap_or("").trim().to_ascii_lowercase();
            return Some(!matches!(v.as_str(), "0" | "false"));
        }
    }
    Some(true)
}

/// The value of `key` in `[section]` of the last layer's pack `system/plugins/EnhancedRS3.ini`,
/// read as EnhancedRS3's loader does (a BOM and text after `//` ignored, names case-insensitive):
/// `Some(None)` when that ini has no such key, `None` when no layer has the ini.
fn pack_ini_value(layers: &[std::path::PathBuf], section: &str, key: &str) -> Option<Option<String>> {
    let ini = layers
        .iter()
        .rev()
        .find_map(|l| find_ci(l, &["system", "plugins", "enhancedrs3.ini"]))?;
    let text = std::fs::read(ini).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut inside = false;
    for raw in text.lines() {
        let line = raw.split("//").next().unwrap_or("").trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            inside = line.split(']').next().is_some_and(|s| s[1..].trim().eq_ignore_ascii_case(section));
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(Some(v.trim().to_owned()));
        }
    }
    Some(None)
}

/// Whether the pack's menus fill the screen: `StretchMenus` (`[Graphics]`), off for a missing or unreadable key as in
/// EnhancedRS3; `None` when no layer ships the ini (vanilla and plain mods stay 4:3).
pub fn pack_menu_fill(layers: &[std::path::PathBuf]) -> Option<bool> {
    let v = pack_ini_value(layers, "graphics", "StretchMenus")?;
    Some(v.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")))
}

/// The pack's `LookSensitivity` and `CursorSensitivity` (`[Input]`), in thousandths: EnhancedRS3's
/// 1.0 for a missing or unreadable key; `None` when no layer ships the ini.
pub fn pack_sensitivity(layers: &[std::path::PathBuf]) -> Option<(u32, u32)> {
    let read = |key: &str| -> Option<u32> {
        let v = pack_ini_value(layers, "input", key)?;
        let milli = v
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map_or(1000, |v| ((v * 1000.0).round() as u32).clamp(SENSITIVITY_MILLI.0, SENSITIVITY_MILLI.1));
        Some(milli)
    };
    Some((read("LookSensitivity")?, read("CursorSensitivity")?))
}

/// The pack's `HideCrosshairWhenZoomed` (`[HUD]`): 0, 1 or 2; 0 for a missing or unreadable
/// key; `None` when no layer ships the ini.
pub fn pack_hide_crosshair(layers: &[std::path::PathBuf]) -> Option<u8> {
    let v = pack_ini_value(layers, "hud", "HideCrosshairWhenZoomed")?;
    Some(v.and_then(|v| v.parse::<u8>().ok()).filter(|&n| n <= 2).unwrap_or(0))
}

/// The pack's `[Graphics]` `MSAA`, `ShadowResolution`, `ShadowDetail`, as defaults: EnhancedRS3's
/// 0, 128 and 1 for a missing or unreadable key; a resolution that is not a power of two from 128
/// reads 128, and above the cap the cap. `None` when no layer ships the ini.
pub fn pack_graphics(layers: &[std::path::PathBuf]) -> Option<(u8, u32, bool)> {
    let num = |key: &str| -> Option<Option<u32>> {
        Some(pack_ini_value(layers, "graphics", key)?.and_then(|v| v.parse::<u32>().ok()))
    };
    let msaa = msaa_count(num("MSAA")?.unwrap_or(0));
    let res = num("ShadowResolution")?
        .filter(|n| *n >= 128 && n.is_power_of_two())
        .map_or(128, |n| n.min(SHADOW_MAX));
    let detail = num("ShadowDetail")?.is_none_or(|n| n != 0);
    Some((msaa, res, detail))
}

/// `root` joined with `parts`, each matched case-insensitively (the pack is Windows-cased).
fn find_ci(root: &Path, parts: &[&str]) -> Option<std::path::PathBuf> {
    let mut cur = root.to_path_buf();
    for part in parts {
        cur = std::fs::read_dir(&cur).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(part))
        })?;
    }
    Some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_read_printed_and_documented_once() {
        // The first cell of each row of the settings table (some rows have more than one key).
        let doc = include_str!("../../../docs/devenv.md");
        let table = &doc[doc.find("| `anisotropy` |").unwrap()..];
        let rows: Vec<&str> = table.lines().map_while(|l| l.strip_prefix("| ")?.split(" | ").next()).collect();
        let s = Settings::default();
        let line = format!(" {}", s.summary());
        let json = s.to_json();
        for k in KEYS {
            let read = Settings::default().set(k, "?");
            assert!(!read.is_err_and(|e| e.contains("unknown")), "{k} is not read");
            assert_eq!(rows.iter().filter(|r| r.contains(&format!("`{k}`"))).count(), 1, "{k} in the table");
            // The three levels are printed together.
            let shown = if k.starts_with("tango_suicide_") { "tango_suicide" } else { k };
            assert_eq!(line.matches(&format!(" {shown}=")).count(), 1, "{shown} in the log line");
            assert!(json.get(shown).is_some(), "{shown} in the session's settings");
        }
        // `fps_limit_auto` is worked out from `fps_limit`; two keys more than `tango_suicide`.
        assert_eq!(json.as_object().unwrap().len(), KEYS.len() + 1 - 2);
    }

    /// The default of each key as the settings table has it.
    fn documented_defaults() -> std::collections::HashMap<&'static str, &'static str> {
        fn cells(cell: &str) -> impl Iterator<Item = &str> {
            cell.split(", ").map(|c| c.trim_matches('`'))
        }
        let doc = include_str!("../../../docs/devenv.md");
        let table = &doc[doc.find("| `anisotropy` |").unwrap()..];
        let mut out = std::collections::HashMap::new();
        for row in table.lines().map_while(|l| l.strip_prefix("| ")) {
            let mut row = row.split(" | ");
            let (keys, defaults) = (row.next().unwrap(), row.next().unwrap());
            assert_eq!(cells(keys).count(), cells(defaults).count(), "{keys}");
            out.extend(cells(keys).zip(cells(defaults)));
        }
        out
    }

    /// The printed settings, with the three levels of `tango_suicide` apart.
    fn printed(s: &Settings) -> std::collections::BTreeMap<String, String> {
        let mut out = std::collections::BTreeMap::new();
        for (k, v) in s.to_json().as_object().unwrap() {
            match v.as_array() {
                Some(levels) => {
                    for (level, v) in ["recruit", "veteran", "elite"].iter().zip(levels) {
                        out.insert(format!("{k}_{level}"), v.to_string());
                    }
                }
                None => {
                    out.insert(k.clone(), v.to_string());
                }
            }
        }
        out
    }

    #[test]
    fn every_key_sets_its_own_setting_and_has_its_default_in_the_docs() {
        let docs = documented_defaults();
        let defaults = Settings::default();
        for k in KEYS {
            let default = docs[k];
            let other = match (k, default) {
                (_, "true") => "false",
                (_, "false") => "true",
                (_, "on") => "off",
                ("menu_size", _) => "original",
                ("pad", _) => "off",
                ("pad_device", _) => "steam",
                ("gyro", _) => "always",
                ("rose_mode", _) => "toggle",
                ("display_mode", _) => "windowed",
                ("render_size", _) => "native",
                ("exec", _) => "safe",
                ("shadow_resolution", _) => "512",
                ("fps_limit" | "menu_fps_limit" | "fov" | "zoom_rate" | "brightness" | "contrast" | "saturation", _) => "90",
                ("hud_scale" | "look_sensitivity" | "pad_look_sensitivity" | "cursor_sensitivity", _) => "1.25",
                // A small number that every other key takes.
                _ => "2",
            };
            let mut s = defaults;
            assert_eq!(s.set(k, other), Ok(None), "{k} = {other}");
            let (now, before) = (printed(&s), printed(&defaults));
            let changed: Vec<&String> = now.keys().filter(|n| now[*n] != before[*n]).collect();
            assert_eq!(changed, [k], "{k} = {other}");
            assert_eq!(s.set(k, default), Ok(None), "{k} = {default}");
            assert_eq!(s, defaults, "{k}: the docs say {default}");
        }
        assert_eq!(docs.len(), KEYS.len());
    }
}
