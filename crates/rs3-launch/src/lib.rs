//! Launches Raven Shield translated: the game's DLLs from the player's install, our hosted
//! Windows layer, `d3d8` on a renderer, and a replica of `RavenShield.exe`'s `WinMain`
//! driving the engine's main loop.

pub mod devenv;
pub mod backend;
pub mod bodykeep;
pub mod aim;
mod lean;
pub mod aimdevice;
pub mod crouchtest;
pub mod interactions;
pub mod pickadjust;
pub mod visible_terrorist;
pub mod hle;
pub mod hudwide;
pub mod ini_seed;
pub mod malloczero;
pub mod mapstart;
mod modstate;
mod obscam;
mod media;
pub mod keys;
pub mod launcher;
pub mod modimport;
pub mod modprofile;
pub mod names;
pub mod original_hud;
mod pad;
mod parity;
mod pack_ini;
mod profile_ini;
pub mod smarttarget;
pub mod ectfix;
pub mod builtin_layers;
pub mod script;
pub mod fov;
pub mod hudfit;
pub mod center_optics;
pub mod reticle;
pub mod reticle_watch;
pub mod runaway;
pub mod class_default_fix;
pub mod gadget_hide;
pub mod settings;
pub mod tango;
pub mod testrun;
mod winmain;
pub mod seed;
pub mod ers3;
pub mod zoomramp;
pub mod ownshadow;
pub mod shadowres;
pub mod soundzones;
pub mod nativesize;
pub mod hitbatch;
pub mod keynames;
pub mod sparks;
pub mod projlist;
mod voicebank;
pub mod staticbatch;
pub mod setup;
pub mod update;
#[cfg(test)]
mod test_fs;

pub use media::{HIDDEN, HidingSource, host_exports, install_media_stubs};
pub use parity::{Parity, parity, parity_excluding};
pub use script::Script;

/// The program's version and commit, as crash bundles and the count of native crashes know a build.
/// The game and the launcher both use it, and the launcher shows what the game will do: so both must
/// have the same version, and get `RS3_GIT` from the same build script code.
#[macro_export]
macro_rules! build_text {
    () => {
        concat!(env!("CARGO_PKG_VERSION"), " ", env!("RS3_GIT"))
    };
}

use std::path::{Path, PathBuf};
use std::time::Instant;

use builtin_layers::read_file;
use devenv::features::recorder::Recorder;
use x86_jit::{DirSource, ExecError, Machine, ModuleSource};

pub use d3d8::Image;
pub use pad::{PadMode, aim_lock_now, out_to_host, set_rose_mask};

/// Where the game window lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// In memory, with this client size (tests, scripted runs).
    Headless(u32, u32),
    /// A real window (winit).
    Winit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererKind {
    /// Records draws, renders nothing.
    Null,
    /// The GPU, through wgpu (offscreen until the game's window exists).
    Wgpu,
}

#[derive(Debug, Clone)]
pub struct PlayConfig {
    pub game_dir: PathBuf,
    pub overlay_dir: PathBuf,
    /// Shown to the player on the game's picture for a short time after the start.
    pub notice: Option<String>,
    /// Read-only mod layers between the game and the overlay; later ones win.
    pub layers: Vec<PathBuf>,
    /// The profile's mod keyword (`m_szKeyword`). The game starts in it through OpenRVS's
    /// `ForceStartMod` (see [`seed_start_mod`]); `None` or `RavenShield` is the vanilla game.
    pub start_mod: Option<String>,
    /// Weapon attachment descriptions the gear menus must not offer (class names, see
    /// [`gadget_hide`]): the profile's `hidden_gadgets`; `RS3_HIDE_GADGETS` replaces them.
    pub hidden_gadgets: Vec<String>,
    /// The game folder's HUD pictures come ahead of a layer's (see [`original_hud`]): the profile's
    /// `original_hud`.
    pub original_hud: bool,
    /// The feature list the session records the use of (see `devenv::features`): the profile's
    /// `features`. `RS3_FEATURES=0` turns it off, and it needs [`PlayConfig::data_dir`].
    pub features: Option<String>,
    /// The data folder the profile came from, whose `features/` can hold the list. None:
    /// [`PlayConfig::data_dir`].
    pub features_from: Option<PathBuf>,
    /// Whose keys our functions and the window have.
    pub keys: keys::Keys,
    pub backend: Backend,
    pub renderer: RendererKind,
    /// Stop after this many frames (None: until the game exits).
    pub max_frames: Option<u64>,
    pub d3d_trace: Option<PathBuf>,
    /// Extra command-line arguments for the game.
    pub args: Vec<String>,
    pub stats: bool,
    /// Sound: DareAudio over our DirectSound/EAX (`cpal` output in a window, a null sink
    /// headless). Off: the game runs with `-nosound`.
    pub audio: bool,
    /// Play no `.bik` movies (startup logos, intro, briefings). On by default so game tests
    /// don't sit through minutes of video; a test that wants movies sets it false. `rs3 play`
    /// turns it off for real play (see `rs3-tools`).
    pub skip_movies: bool,
    /// Hide only the startup movies (logos, intro); the briefing and loading movies play.
    pub skip_startup_movies: bool,
    /// Game paths this run must not see, in the guest's files and among the DLLs it loads
    /// (lowercase, `/`-separated, relative to the game root, e.g. `system/d3d8.dll`). A mod
    /// layer's copy of the same path still shows. Empty by default.
    pub hidden_game_paths: std::collections::HashSet<String>,
    /// wgpu backends to use (e.g. `"vulkan"`; `"none"` forces the no-adapter path).
    pub gpu_backends: Option<String>,
    /// Window events to deliver before the given frame (scripted runs).
    pub events: Vec<(u64, win_api::window::HostEvent)>,
    /// Frames after which the back buffer is captured.
    pub screenshot_frames: Vec<u64>,
    /// Also write the mixed audio to this WAV file.
    pub record_audio: Option<PathBuf>,
    /// The host window's size (`None`: fitted to the monitor); the game is scaled into it.
    pub window_size: Option<(u32, u32)>,
    /// Pad input (needs the `steam-controller` feature).
    pub pad: PadMode,
    /// Which pads may drive the game.
    pub pad_device: rs3_pad::choose::PadPin,
    /// A scripted pad (see `rs3_pad::script`) instead of a real one, for headless runs; the
    /// `RS3_PAD_SCRIPT` environment variable sets it when this is `None`.
    pub pad_script: Option<PathBuf>,
    pub pad_gyro: rs3_pad::gyro::GyroMode,
    /// The game's auto-aim level (0 to 3) while the player looks around with the pad.
    pub pad_aim_assist: u8,
    /// The player's data folder: each run gets a session there (telemetry, marks, crash
    /// bundles, recorded input). None: no session (tests).
    pub data_dir: Option<PathBuf>,
    /// The build, for crash bundles (e.g. `0.1.0 1a2b3c4`).
    pub build: String,
    /// The client settings (`settings.toml`): anisotropic filtering, the frame-rate limit and
    /// the colour grade apply in [`play`]; `skip_intros` is applied by the caller, which also
    /// sets `skip_startup_movies` (see [`settings::Settings::movie_skip`]).
    pub settings: settings::Settings,
    /// The desktop size the game sees and may pick display modes up to (`None`: the largest
    /// real monitor when it is at least 1920x1080, else 1920x1080; `RS3_DESKTOP=WxH` also
    /// sets it). Headless runs have no monitor, so tests of larger modes set this.
    pub desktop: Option<(u32, u32)>,
    /// Called after every engine frame with the frame number (tests that inspect guest state
    /// mid-run).
    pub frame_probe: Option<FrameProbe>,
    /// The script watcher's spec (`Class.prop,prop;Class2.prop`, see `devenv::watch`): from
    /// `RS3_WATCH` by default; the session's `control` file can set it during a run.
    pub watch: Option<String>,
    /// The engine's own stats (`GStats`, see `devenv::engine_stats`) to `live.json`,
    /// `stats.jsonl` and the overlay: from `RS3_STATS=1` by default; the session's `control`
    /// file can turn them on or off (`stats on|off`).
    pub engine_stats: bool,
    /// The script profiler (see `devenv::script_prof`): from `RS3_SCRIPT_PROF=1` by default;
    /// the session's `control` file can turn it on or off (`prof on|off`).
    pub script_prof: bool,
    /// Start a single-player mission without the menus (`--map`, the script's `map` step).
    pub map_start: Option<mapstart::MapStep>,
    /// The `leave` and `map` steps after the first map, in order (see `script`).
    pub map_chain: Vec<mapstart::Chain>,
    /// Replay: the delta each frame tells the engine, frame 0 first (a `None`, or a frame past
    /// the list, is measured as usual). See `devenv::replay`.
    pub replay_dt: Vec<Option<f32>>,
    /// Replay: the first wall-clock FILETIME the game reads, as recorded.
    pub replay_wall: Option<u64>,
    /// Replay: the engine's random seed, as recorded (`seed.txt`).
    pub replay_seed: Option<u32>,
    /// Play these test lists as a TEST RUN (`rs3 testrun`, see [`testrun`]). `None`: no key is
    /// claimed, no card is drawn and no results are written.
    pub test_run: Option<testrun::drive::TestRunConfig>,
}

/// The callback a [`FrameProbe`] runs.
pub type FrameProbeFn = dyn FnMut(u64, &mut Machine) + Send;

/// A callback run after each engine frame, with the frame number and the machine.
#[derive(Clone)]
pub struct FrameProbe(pub std::sync::Arc<std::sync::Mutex<FrameProbeFn>>);

impl FrameProbe {
    pub fn new(f: impl FnMut(u64, &mut Machine) + Send + 'static) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(f)))
    }
}

impl std::fmt::Debug for FrameProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FrameProbe")
    }
}

/// Host pixels to menu-cursor pixels: measured under the default profile (`MouseScale` and
/// smoothing as shipped), the game's own cursor moves half a pixel per host pixel.
pub const MENU_CURSOR_GAIN: f32 = 0.5;
/// Where the game's menu cursor starts: the middle of the menus' 640x480.
pub const MENU_CENTRE: (i32, i32) = (320, 240);

impl PlayConfig {
    /// Adds a script's events (mouse targets in game-cursor coordinates) and screenshot frames.
    ///
    /// Host mouse positions are in the game window's own units, whatever size the host window
    /// is: the game warps its cursor to the middle of its 640x480 menus (`SetCursorPos`), which
    /// is where the pointer starts. So the centre is always [`MENU_CENTRE`]; the host window's
    /// size must not enter (a 1920x1080 headless run used to aim every click far off).
    pub fn add_script(&mut self, script: &Script) {
        self.events
            .extend(script.host_events(MENU_CENTRE, MENU_CURSOR_GAIN));
        self.screenshot_frames
            .extend(script.shots.iter().map(|(f, _)| *f));
        self.events.extend(script.raw.iter().copied());
        self.events.sort_by_key(|(f, _)| *f);
        if script.map.is_some() {
            self.map_start = script.map.clone();
        }
        self.map_chain.extend(script.chain.iter().cloned());
        if self.window_size.is_none() && self.backend == Backend::Winit {
            self.window_size = script.window;
        }
    }

    pub fn new(game_dir: impl AsRef<Path>, overlay_dir: impl AsRef<Path>) -> Self {
        Self {
            game_dir: game_dir.as_ref().to_path_buf(),
            overlay_dir: overlay_dir.as_ref().to_path_buf(),
            notice: None,
            layers: Vec::new(),
            start_mod: None,
            hidden_gadgets: Vec::new(),
            original_hud: false,
            features: None,
            features_from: None,
            keys: keys::Keys::Standard,
            backend: Backend::Winit,
            renderer: RendererKind::Null,
            max_frames: None,
            d3d_trace: None,
            args: Vec::new(),
            stats: false,
            audio: true,
            skip_movies: true,
            skip_startup_movies: false,
            hidden_game_paths: Default::default(),
            gpu_backends: None,
            events: Vec::new(),
            screenshot_frames: Vec::new(),
            window_size: None,
            record_audio: None,
            pad: PadMode::Off,
            pad_device: Default::default(),
            pad_script: None,
            pad_gyro: rs3_pad::gyro::GyroMode::default(),
            pad_aim_assist: 1,
            data_dir: None,
            build: env!("CARGO_PKG_VERSION").into(),
            settings: settings::Settings::default(),
            desktop: None,
            frame_probe: None,
            watch: std::env::var("RS3_WATCH").ok().filter(|s| !s.trim().is_empty()),
            engine_stats: std::env::var("RS3_STATS").as_deref() == Ok("1"),
            script_prof: std::env::var("RS3_SCRIPT_PROF").as_deref() == Ok("1"),
            map_start: None,
            map_chain: Vec::new(),
            replay_dt: Vec::new(),
            replay_wall: None,
            replay_seed: None,
            test_run: None,
        }
    }
}

#[derive(Debug)]
pub struct PlayOutcome {
    pub exit: Result<u32, ExecError>,
    pub frames: u64,
    pub presents: u64,
    pub draws: u64,
    /// Back buffer rectangles the game wrote: Bink video frames shown.
    pub movie_frames: u64,
    pub screenshots: Vec<(u64, Image)>,
    /// Guest blocks most recently entered (crash diagnostics).
    pub recent_blocks: Vec<u32>,
    /// Guest threads at the end: state and where each is (diagnostics).
    pub threads: Vec<String>,
    /// Calls into hosted OS functions, most frequent first (telemetry).
    pub host_calls: Vec<(String, u64)>,
    /// Loaded guest modules as (name, base, size): where each DLL landed (profiling, crash
    /// diagnostics).
    pub modules: Vec<(String, u32, u32)>,
    /// Guest blocks executed in the whole run (telemetry: dispatch volume).
    pub blocks_run: u64,
    /// Hosted calls by time spent inside them (inclusive), most first (telemetry).
    pub host_times: Vec<(String, u64, std::time::Duration)>,
    /// Sound telemetry (buffers, voices, mixed frames, level, underruns).
    pub audio: dsound::Stats,
    /// EAX properties the game set (telemetry).
    pub eax: Vec<String>,
    /// Time from start to the main loop, and spent in the main loop.
    pub boot_time: std::time::Duration,
    /// The game's windows at the end of the run (telemetry).
    pub windows: Vec<String>,
    pub loop_time: std::time::Duration,
    /// This run's session folder (with `data_dir`).
    pub session: Option<PathBuf>,
    /// The crash bundle (`crash.txt`) when the run ended in an error.
    pub crash: Option<PathBuf>,
    /// The error is the graphics card's: none could be opened, or it was lost in play.
    pub gpu_trouble: Option<d3d8::GpuTrouble>,
    /// What the TEST RUN did (with `PlayConfig::test_run`).
    pub test_run: Option<testrun::drive::TestRunOutcome>,
    /// The game asked the system to start it again (a mod's Save & Restart). Nothing was started.
    pub restart: bool,
    /// What ran the game's code, `native` or `jit`, and why not natively when that was wanted.
    pub exec: &'static str,
    pub exec_reason: Option<String>,
    /// The main menu came up, in the profile's mod (only looked for with `data_dir`, or when the
    /// run reads the menu signal for something else).
    pub reached_menu: bool,
}

/// Makes the game start in the profile's mod. Stock 1.60 ignores `[Core.System] CurrentMod` at
/// boot, so this uses the community mechanism: `ForceStartMod` in `[OpenRVS.OpenMods]` of
/// `system/openrvs.ini`, which OpenRVS's menus apply after they are built. The value is the
/// mod's keyword, which is what the Custom Game list items carry. The file is read from the
/// overlay, else the top layer that has it, else the game, and the result goes to the overlay.
/// The switch ends on the Options page, as the game's own does; [`modstate::MenuReturn`] sends
/// the game on to the main menu.
///
/// Errors when the profile's mod has no `.mod` file in any tree. When no tree has an
/// `openrvs.ini` the profile has no OpenRVS menus: a non-vanilla mod is then not auto-started
/// (a warning is logged and the run goes on), and vanilla never creates the file.
fn seed_start_mod(cfg: &PlayConfig) -> Result<(), ExecError> {
    let Some(kw) = cfg.start_mod.as_deref() else {
        return Ok(());
    };
    let vanilla = kw.eq_ignore_ascii_case("RavenShield");
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    let own = if vanilla {
        None
    } else {
        Some(mod_file_keyword(&vfs, kw).ok_or_else(|| {
            ExecError::Host(format!("profile mod {kw}: Mods/{kw}.mod not found"))
        })?)
    };
    let system = win_api::run::system_dir(&cfg.game_dir);
    let name = system.file_name().map_or_else(|| "system".into(), |n| n.to_string_lossy());
    let guest = format!(r"C:\RS3\{name}\openrvs.ini");
    let Some(src) = vfs.resolve_read(&guest) else {
        if !vanilla {
            eprintln!(
                "warning: profile mod {kw}: no system/openrvs.ini in any tree (no OpenRVS menus), so the mod is not started automatically"
            );
        }
        return Ok(());
    };
    let io = |e: std::io::Error| ExecError::Host(format!("overlay openrvs.ini: {e}"));
    let old = ectfix::GameText::read(&src).map_err(io)?;
    let value = own.as_deref().unwrap_or("");
    let new = profile_ini::with_ini_value(&old.text, "OpenRVS.OpenMods", "ForceStartMod", value);
    if new != old.text {
        let out = vfs
            .resolve_write(&guest)
            .map_err(|e| ExecError::Host(format!("overlay openrvs.ini: {e:?}")))?;
        old.write(&out, &new).map_err(io)?;
    }
    Ok(())
}

/// Writes the suicide-bomber chances of Twi's Tango AI (the `tango_suicide_*` settings, see
/// [`tango`]) into the overlay's `system/TangoAI.ini`. Does nothing when no layer ships that
/// file. The layer's own file is the pack's and is never written.
fn seed_tango_ai(cfg: &PlayConfig) -> Result<(), ExecError> {
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    let system = win_api::run::system_dir(&cfg.game_dir);
    let name = system.file_name().map_or_else(|| "system".into(), |n| n.to_string_lossy());
    let guest = format!(r"C:\RS3\{name}\TangoAI.ini");
    let Some(shipped) = cfg.layers.iter().rev().find_map(|l| ini_in(l, "TangoAI.ini")) else {
        return Ok(());
    };
    let shipped_bytes = shipped;
    let shipped = ectfix::GameText::of(&shipped_bytes).text;
    let io = |e: std::io::Error| ExecError::Host(format!("overlay TangoAI.ini: {e}"));
    let old = match vfs.resolve_read(&guest) {
        Some(p) => ectfix::GameText::read(&p).map_err(io)?,
        None => ectfix::GameText::of(&shipped_bytes),
    };
    if let Some(new) = tango::with_suicide(&old.text, &shipped, cfg.settings.tango_suicide) {
        let out = vfs
            .resolve_write(&guest)
            .map_err(|e| ExecError::Host(format!("overlay TangoAI.ini: {e:?}")))?;
        old.write(&out, &new).map_err(io)?;
        eprintln!("launch: Tango AI suicide chances {:?} written to the overlay's TangoAI.ini", cfg.settings.tango_suicide);
    }
    Ok(())
}

/// Turns the ECT-fix layer on (see [`ectfix`]): points `m_DefaultRainbowAI` at `ECTFix.ECTFixAI`
/// in the overlay's copy of the active mod's `.mod`. Does nothing when no layer is an ECT-fix
/// layer, or when the `.mod` is not ECT's Supply Drops one (warned).
fn seed_ect_fix(cfg: &PlayConfig) -> Result<(), ExecError> {
    let kw = cfg.start_mod.as_deref().unwrap_or("RavenShield");
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    if !ectfix::enabled(&cfg.layers) {
        return unseed_ect_fix(&vfs, kw);
    }
    let Some(file) = mod_file_name(&vfs, kw) else {
        eprintln!("warning: ect-fix: no .mod for {kw}; the patch is not started");
        return Ok(());
    };
    let guest = format!(r"C:\RS3\Mods\{file}");
    let Some(src) = vfs.resolve_read(&guest) else { return Ok(()) };
    let io = |e: std::io::Error| ExecError::Host(format!("overlay {guest}: {e}"));
    let old = ectfix::GameText::read(&src).map_err(io)?;
    match ectfix::with_ai_class(&old.text) {
        Ok(None) => {}
        Ok(Some(new)) => {
            let out = vfs
                .resolve_write(&guest)
                .map_err(|e| ExecError::Host(format!("overlay {guest}: {e:?}")))?;
            old.write(&out, &new).map_err(io)?;
            eprintln!("launch: ect-fix: {kw}.mod now builds the team AI from {}", ectfix::FIX_AI);
        }
        Err(other) => eprintln!(
            "warning: ect-fix: {file} sets m_DefaultRainbowAI={other:?}, not {}; the patch is not started",
            ectfix::ECT_AI
        ),
    }
    Ok(())
}

/// Before the squads' part of the start: an overlay copy of the active `.mod` that an older pack left behind takes
/// the squad AI the pack names now (see [`ectfix::squad_ai`]). Its other lines stay.
fn follow_pack_squad_ai(cfg: &PlayConfig) -> Result<(), ExecError> {
    let host = |e: String| ExecError::Host(format!("overlay .mod: {e}"));
    let Some(ai) = active_squad_ai(cfg)? else { return Ok(()) };
    if ectfix::follow_pack(&ai).map_err(|e| host(e.to_string()))? {
        let class = ai.wanted.as_deref().unwrap_or("the game's own");
        eprintln!("launch: the pack's .mod has another squad AI now, and the overlay's copy too: {class}");
    }
    Ok(())
}

/// After it: notes the pack's squad AI for the next start.
fn note_pack_squad_ai(cfg: &PlayConfig) -> Result<(), ExecError> {
    let Some(ai) = active_squad_ai(cfg)? else { return Ok(()) };
    ectfix::note_pack(&ai).map_err(|e| ExecError::Host(format!("overlay .mod note: {e}")))
}

fn active_squad_ai(cfg: &PlayConfig) -> Result<Option<ectfix::SquadAi>, ExecError> {
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    ectfix::squad_ai(&vfs, cfg.start_mod.as_deref().unwrap_or("RavenShield")).map_err(ExecError::Host)
}

/// The ECT-fix layer is off: a launch with it on rewrote the overlay's copy of the `.mod`, and the
/// overlay outlives the layer, so the line would still name `ECTFix.ECTFixAI` (a package that is
/// no longer on the path: the squads would get no AI class). Puts ECT's class back, in the overlay's
/// own copy only (a `.mod` that was never rewritten is the player's, and is not touched).
fn unseed_ect_fix(vfs: &win_api::Vfs, kw: &str) -> Result<(), ExecError> {
    let Some(file) = mod_file_name(vfs, kw) else { return Ok(()) };
    let guest = format!(r"C:\RS3\Mods\{file}");
    let Some((src, win_api::Origin::Overlay)) = vfs.resolve_read_origin(&guest) else { return Ok(()) };
    let io = |e: std::io::Error| ExecError::Host(format!("overlay {guest}: {e}"));
    let old = ectfix::GameText::read(&src).map_err(io)?;
    if let Some(new) = ectfix::without_fix_ai(&old.text) {
        old.write(&src, &new).map_err(io)?;
        eprintln!("launch: ect-fix layer is off: {file} in the overlay builds the team AI from {} again", ectfix::ECT_AI);
    }
    Ok(())
}

/// `system/<name>` (any case) under a layer folder.
fn ini_in(layer: &Path, name: &str) -> Option<Vec<u8>> {
    let sys = std::fs::read_dir(layer)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("system"))?;
    std::fs::read_dir(sys.path())
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .and_then(|e| read_file(&e.path()).ok())
}

/// Turns the smart-target layer on (see [`smarttarget`]): points `InGameSingleRoot` at its root
/// window in the overlay's copy of the active mod's menu defines file (`m_szMenuDefinesFile` of
/// its `.mod`, default `R6ClassDefines`). Does nothing when no
/// layer is a smart-target layer. An entry another mod already owns is left alone, with a
/// warning.
fn seed_smart_target(cfg: &PlayConfig) -> Result<(), ExecError> {
    if !smarttarget::enabled(&cfg.layers) {
        return unseed_smart_target(cfg);
    }
    let kw = cfg.start_mod.as_deref().unwrap_or("RavenShield");
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    let mod_text = mod_file_name(&vfs, kw)
        .and_then(|f| vfs.resolve_read(&format!(r"C:\RS3\Mods\{f}")))
        .and_then(|p| read_file(&p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let defines = menu_defines_name(&mod_text);
    let system = win_api::run::system_dir(&cfg.game_dir);
    let dir = system.file_name().map_or_else(|| "system".into(), |n| n.to_string_lossy());
    // Preferred route: OpenRVS spawns the active mod's `ServerActors` in single player (its
    // `bUseMPModsInSinglePlayer`), so listing our actor in the overlay's copy of the mod's `.mod`
    // starts the mod without touching any menu class. It reads `Mods/<keyword>.mod`.
    let openrvs = vfs
        .resolve_read(&format!(r"C:\RS3\{dir}\openrvs.ini"))
        .and_then(|p| read_file(&p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .is_some_and(|t| smarttarget::openrvs_runs_server_actors(&t));
    let mod_guest = format!(r"C:\RS3\Mods\{kw}.mod");
    let mut started = false;
    if openrvs && let Some(src) = vfs.resolve_read(&mod_guest) {
        let io = |e: std::io::Error| ExecError::Host(format!("overlay {mod_guest}: {e}"));
        let old = ectfix::GameText::read(&src).map_err(io)?;
        match smarttarget::with_server_actor(&old.text) {
            None => started = true,
            Some(new) => {
                let out = vfs
                    .resolve_write(&mod_guest)
                    .map_err(|e| ExecError::Host(format!("overlay {mod_guest}: {e:?}")))?;
                old.write(&out, &new).map_err(io)?;
                eprintln!("launch: smart-target started as a ServerActor of {kw}.mod (OpenRVS runs it in single player)");
                started = true;
            }
        }
    }
    // The breaching shotgun (SmartTarget.SmartTargetDescBreachGun) is a gear item: the gear menus list the
    // `R6GadgetDescription` classes of the active mod's description packages, so `SmartTarget` goes into the
    // overlay's copy of the active `.mod` (`m_aDescriptionPackage`, and `m_ALocFile` for its name). The player's
    // own files are never written.
    let desc_guest = mod_file_name(&vfs, kw).map_or_else(|| mod_guest.clone(), |f| format!(r"C:\RS3\Mods\{f}"));
    if let Some(src) = vfs.resolve_read(&desc_guest) {
        let io = |e: std::io::Error| ExecError::Host(format!("overlay {desc_guest}: {e}"));
        let old = ectfix::GameText::read(&src).map_err(io)?;
        if let Some(new) = smarttarget::with_desc_package(&old.text) {
            let out = vfs
                .resolve_write(&desc_guest)
                .map_err(|e| ExecError::Host(format!("overlay {desc_guest}: {e:?}")))?;
            old.write(&out, &new).map_err(io)?;
            eprintln!("launch: smart-target: SmartTarget added to {kw}.mod description packages and loc files");
        }
    }
    // `Localize` looks for a mod's `m_ALocFile` files in `..\Mods\<mod>\System\` only (Core
    // `UObject::execLocalize`), so the layer's `SmartTarget.int` gets a copy there, in the overlay.
    if let Some(src) = vfs.resolve_read(&format!(r"C:\RS3\{dir}\SmartTarget.int")) {
        let guest = format!(r"C:\RS3\Mods\{kw}\System\SmartTarget.int");
        match copy_strings(&vfs, &src, &guest, &cfg.overlay_dir.join("Mods").join(kw).join("System")) {
            Ok(Some(out)) => eprintln!("launch: smart-target: SmartTarget.int copied to {}", out.display()),
            Ok(None) => {}
            Err(e) => eprintln!("warning: smart-target: SmartTarget.int to {guest}: {e}"),
        }
    }
    // Fallback: the in-game menu root, in the first copy of the defines file on the mod's path
    // list (system folder, `m_szIniFilesDir`, `m_aExtraPaths` folders). Only when the entry is
    // still the game's own, so a mod's own root (PMC Command's, say) is never replaced.
    if !started {
        let guest = mod_ini_dirs(&mod_text, &dir)
            .into_iter()
            .map(|d| format!(r"C:\RS3\{d}\{defines}.ini"))
            .find(|g| vfs.resolve_read(g).is_some());
        match guest {
            None => eprintln!("warning: smart-target: no {defines}.ini in any tree; the mod is not started"),
            Some(guest) => {
                let src = vfs.resolve_read(&guest).expect("found above");
                let io = |e: std::io::Error| ExecError::Host(format!("overlay {guest}: {e}"));
                let old = ectfix::GameText::read(&src).map_err(io)?;
                match smarttarget::with_root(&old.text) {
                    Ok(None) => {}
                    Ok(Some(new)) => {
                        let out = vfs
                            .resolve_write(&guest)
                            .map_err(|e| ExecError::Host(format!("overlay {guest}: {e:?}")))?;
                        old.write(&out, &new).map_err(io)?;
                        eprintln!("launch: smart-target started through {guest}");
                    }
                    Err(other) => eprintln!(
                        "warning: smart-target: {guest} sets InGameSingleRoot={other} and OpenRVS does not run ServerActors for {kw}; the mod is not started"
                    ),
                }
            }
        }
    }
    Ok(())
}

/// Gives our functions their keys in the overlay's `user.ini` (see [`keys`]), and then fills in the keys that
/// only the program itself uses. What cannot be written is reported, and the start goes on.
fn seed_keys(cfg: &PlayConfig) -> keys::start::Outcome {
    let place =
        keys::start::Place { game: &cfg.game_dir, layers: &cfg.layers, overlay: &cfg.overlay_dir, vanilla: None };
    let parts = keys::start::Parts::of(&cfg.game_dir, &cfg.hidden_game_paths, &cfg.layers);
    let mut done = keys::start::apply(&place, &cfg.keys, parts);
    if !done.untouched
        && let Err(e) = seed_internal_keys(cfg)
    {
        done.errors.push(format!("{}: {e}", cfg.overlay_dir.display()));
    }
    done.lines().iter().for_each(|l| eprintln!("[keys] {l}"));
    done
}

/// The keys that no player presses: they carry what the pad does to the mods. Only on keys that do nothing.
fn seed_internal_keys(cfg: &PlayConfig) -> std::io::Result<()> {
    use rs3_pad::layout::{AIM_KEY, OUTER_ACTIONS, OUTER_KEYS, PAD_HINT_KEY};
    let bind = |key: rs3_pad::Key, action: &str, over: &[&str]| {
        profile_ini::seed_bindings(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir, key.ini_name(), action, over)
    };
    let aim = AIM_KEY.ini_name();
    if smarttarget::enabled(&cfg.layers) {
        // The aim sample an LB tap sends before its command (the Community Edition's F4 is a
        // multiplayer drawing tool: free for this).
        bind(AIM_KEY, smarttarget::AIM_ALIAS, &[smarttarget::AIM_KEY_STOCK])?;
        bind(PAD_HINT_KEY, smarttarget::PAD_HINT_ALIAS, &[])?;
        // Dynamic Ops' Compliance takes V: Pre-Recorded Messages, multiplayer only, moves
        // to I when V still holds it and I is free; anything else is the player's and stays.
        if profile_ini::seed_move_binding(
            &cfg.game_dir,
            &cfg.layers,
            &cfg.overlay_dir,
            smarttarget::COMPLY_KEY.ini_name(),
            smarttarget::PRE_REC_KEY.ini_name(),
            smarttarget::PRE_REC_ACTION,
        )? {
            eprintln!("launch: smart-target: PreRecMessages moved from V to I (Dynamic Ops Comply uses V)");
        }
    } else if !smarttarget::in_pack(&cfg.game_dir, &cfg.hidden_game_paths, &cfg.layers)
        && profile_ini::seed_give_back(&cfg.game_dir, &cfg.overlay_dir, aim, smarttarget::AIM_ALIAS, smarttarget::AIM_KEY_STOCK)?
    {
        eprintln!("launch: smart-target layer is off: {aim} is {} again", smarttarget::AIM_KEY_STOCK);
    }
    // The squad commands need keys for the pad: spare ones.
    if cfg.pad != PadMode::Off && squad_commands(cfg) {
        for (&key, action) in OUTER_KEYS.iter().zip(OUTER_ACTIONS) {
            bind(key, action, &[])?;
        }
    }
    Ok(())
}

/// The suffix of the note beside the overlay's `SmartTarget.int`: the fingerprints of the texts we wrote there.
const STRINGS_NOTE: &str = ".rs3-seed";

/// Puts the strings of `src` at `guest` in the overlay (in `folder` when no tree has that folder yet). Only our own
/// unchanged copy is replaced: one that the note beside it names or, from before the note, one that we shipped.
/// Anything else is the player's and stays, and so does a link, also one to nothing. The note comes first, so a
/// write that is cut short is still known as ours; then it names the new text only. Returns the file when it wrote it.
fn copy_strings(vfs: &win_api::Vfs, src: &Path, guest: &str, folder: &Path) -> std::io::Result<Option<PathBuf>> {
    use builtin_layers::replace_file;
    let new = read_file(src)?;
    let print = |text: &[u8]| format!("{:016x}\n", ini_seed::fingerprint(text));
    let note_of = |file: &Path| file.with_file_name(format!("SmartTarget.int{STRINGS_NOTE}"));
    if let Some((file, win_api::Origin::Overlay)) = vfs.resolve_read_origin(guest) {
        if file.is_symlink() {
            return Ok(None);
        }
        let have = read_file(&file)?;
        let ours = match read_file(&note_of(&file)) {
            Ok(note) => String::from_utf8_lossy(&note).contains(&print(&have)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => have == new || builtin_layers::is_shipped_int(&have),
            Err(e) => return Err(e),
        };
        let last = print(&new);
        if !ours {
            return Ok(None);
        }
        if have == new {
            if read_file(&note_of(&file)).is_ok_and(|n| n != last.as_bytes()) {
                replace_file(&note_of(&file), last.as_bytes())?;
            }
            return Ok(None);
        }
        replace_file(&note_of(&file), format!("{}{last}", print(&have)).as_bytes())?;
        replace_file(&file, &new)?;
        replace_file(&note_of(&file), last.as_bytes())?;
        return Ok(Some(file));
    }
    // A link to nothing does not resolve. Looked for first: `resolve_write` could write through it.
    let rel: Vec<&str> = guest.trim_start_matches(r"C:\RS3\").split('\\').collect();
    if let Some((name, folders)) = rel.split_last()
        && let Some(dir) = ini_seed::find_ci(vfs.overlay_dir(), folders)
        && std::fs::read_dir(&dir)?.flatten().any(|e| e.file_name().eq_ignore_ascii_case(name))
    {
        return Ok(None);
    }
    let out = match vfs.resolve_write(guest) {
        Ok(out) => out,
        Err(_) => {
            std::fs::create_dir_all(folder)?;
            folder.join("SmartTarget.int")
        }
    };
    replace_file(&note_of(&out), print(&new).as_bytes())?;
    replace_file(&out, &new)?;
    Ok(Some(out))
}

/// The menu defines file a `.mod` names (`m_szMenuDefinesFile`, default `R6ClassDefines`), without
/// its extension.
fn menu_defines_name(mod_text: &str) -> String {
    ini_value(mod_text, "m_szMenuDefinesFile")
        .filter(|n| !n.is_empty() && !n.contains(['/', '\\']) && !n.contains(".."))
        .unwrap_or_else(|| "R6ClassDefines".into())
}

/// The smart-target layer is off: an earlier start with it left its entries in the overlay's copies
/// of the `.mod` and the menu defines file, and those name classes that are no longer on the path
/// (the in-game menu would have no window class). Takes them out, in the overlay's own copies only. A pack that has
/// the package itself keeps what its own files name.
fn unseed_smart_target(cfg: &PlayConfig) -> Result<(), ExecError> {
    let theirs = smarttarget::in_pack(&cfg.game_dir, &cfg.hidden_game_paths, &cfg.layers);
    let kw = cfg.start_mod.as_deref().unwrap_or("RavenShield");
    let vfs = win_api::Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone());
    let undo = |guest: &str, without: fn(&str) -> Option<String>| -> Result<(), ExecError> {
        let Some((file, win_api::Origin::Overlay)) = vfs.resolve_read_origin(guest) else { return Ok(()) };
        let io = |e: std::io::Error| ExecError::Host(format!("overlay {guest}: {e}"));
        let old = ectfix::GameText::read(&file).map_err(io)?;
        let packs_own = || {
            let rel: Vec<&str> = guest.trim_start_matches(r"C:\RS3\").split('\\').collect();
            ini_seed::seed_source(&cfg.game_dir, &cfg.layers, &rel)
                .and_then(|(p, _)| read_file(&p).ok())
                .is_none_or(|b| without(&String::from_utf8_lossy(&b)).is_some())
        };
        if let Some(new) = without(&old.text)
            && !(theirs && packs_own())
        {
            old.write(&file, &new).map_err(io)?;
            eprintln!("launch: smart-target layer is off: its entries are out of the overlay's {guest}");
        }
        Ok(())
    };
    let Some(file) = mod_file_name(&vfs, kw) else { return Ok(()) };
    let mod_guest = format!(r"C:\RS3\Mods\{file}");
    undo(&mod_guest, smarttarget::without_mod_entries)?;
    let mod_text = vfs
        .resolve_read(&mod_guest)
        .and_then(|p| read_file(&p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let system = win_api::run::system_dir(&cfg.game_dir);
    let dir = system.file_name().map_or_else(|| "system".into(), |n| n.to_string_lossy());
    let defines = menu_defines_name(&mod_text);
    for d in mod_ini_dirs(&mod_text, &dir) {
        undo(&format!(r"C:\RS3\{d}\{defines}.ini"), smarttarget::without_root)?;
    }
    Ok(())
}

/// Dynamic Ops (the Community Edition's game type) yells Compliance on `ComplianceKey`, H by default,
/// which is also stock All Teams Hold. With the smart-target layer the overlay's copy of
/// `system/DynamicOps.ini` gets V instead; a copy with any key other than H is the
/// player's and is left alone. No DynamicOps.ini anywhere: nothing is written.
fn seed_dynamic_ops(cfg: &PlayConfig) -> Result<(), ExecError> {
    if !smarttarget::enabled(&cfg.layers) {
        return Ok(());
    }
    let system = win_api::run::system_dir(&cfg.game_dir);
    let dir = system.file_name().map_or_else(|| "system".to_string(), |n| n.to_string_lossy().into_owned());
    let want = format!("IK_{}", smarttarget::COMPLY_KEY.ini_name());
    let key_of = |text: &str| -> Option<String> {
        let mut inside = false;
        for l in text.lines() {
            let l = l.trim();
            if l.starts_with('[') {
                inside = l.eq_ignore_ascii_case("[R6DynamicOps.DynamicSettings]");
            } else if inside && let Some((k, v)) = l.split_once('=') && k.trim().eq_ignore_ascii_case("ComplianceKey") {
                return Some(v.trim().to_string());
            }
        }
        None
    };
    let overlay_copy = ini_seed::find_ci(&cfg.overlay_dir, &[&dir, "DynamicOps.ini"]).filter(|p| p.is_file());
    let source = match &overlay_copy {
        Some(p) => p.clone(),
        None => match ini_seed::seed_source(&cfg.game_dir, &cfg.layers, &[&dir, "DynamicOps.ini"]) {
            Some((p, _)) => p,
            None => return Ok(()),
        },
    };
    let io = |e: std::io::Error| ExecError::Host(format!("overlay DynamicOps.ini: {e}"));
    let old = ectfix::GameText::read(&source).map_err(io)?;
    if !key_of(&old.text).is_some_and(|k| k.eq_ignore_ascii_case("IK_H")) {
        return Ok(());
    }
    let new = profile_ini::with_ini_value(&old.text, "R6DynamicOps.DynamicSettings", "ComplianceKey", &want);
    let out = overlay_copy.unwrap_or_else(|| cfg.overlay_dir.join(&dir).join("DynamicOps.ini"));
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(io)?;
    }
    old.write(&out, &new).map_err(io)?;
    eprintln!("launch: Dynamic Ops Compliance moved from H to V in the overlay (H stays All Teams Hold)");
    Ok(())
}

/// The folders, relative to the game root and in the order the game would look, that can hold a
/// mod's ini files: `system_dir` first, then `m_szIniFilesDir`, then the folder part of each
/// `m_aExtraPaths` pattern (`..\mods\X\system\*.u` is `mods\X\system`).
fn mod_ini_dirs(mod_text: &str, system_dir: &str) -> Vec<String> {
    let rel = |v: &str| -> Option<String> {
        let v = v.trim().trim_matches('"').replace('/', "\\");
        let v = v.trim_start_matches("..\\").trim_matches('\\');
        (!v.is_empty() && !v.contains("..") && !v.contains(':')).then(|| v.to_string())
    };
    let mut out = vec![system_dir.to_string()];
    let mut add = |d: Option<String>| {
        if let Some(d) = d
            && !out.iter().any(|o| o.eq_ignore_ascii_case(&d))
        {
            out.push(d);
        }
    };
    for l in mod_text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        if k.trim().eq_ignore_ascii_case("m_szIniFilesDir") {
            add(rel(v));
        }
    }
    for l in mod_text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        if k.trim().eq_ignore_ascii_case("m_aExtraPaths") {
            add(v.trim().trim_matches('"').rsplit_once(['\\', '/']).and_then(|(d, _)| rel(d)));
        }
    }
    out
}

/// The file name (as on disk) of the visible `Mods/*.mod` for the keyword `kw`: `Mods/<kw>.mod`,
/// else the first `.mod` whose `m_szKeyword` is `kw` (case-insensitive).
fn mod_file_name(vfs: &win_api::Vfs, kw: &str) -> Option<String> {
    if kw.is_empty() || kw.contains(['/', '\\']) || kw.contains("..") {
        return None;
    }
    let keyword_of = |path: &Path| -> Option<String> {
        let text = String::from_utf8_lossy(&read_file(path).ok()?).into_owned();
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case("m_szKeyword").then(|| v.trim().to_string())
        })
    };
    let own = format!(r"C:\RS3\Mods\{kw}.mod");
    if vfs.resolve_read(&own).is_some() {
        return Some(format!("{kw}.mod"));
    }
    vfs.read_dir(r"C:\RS3\Mods")?.iter().find_map(|e| {
        if e.is_dir || !e.name.to_ascii_lowercase().ends_with(".mod") {
            return None;
        }
        keyword_of(&e.host_path).filter(|k| k.eq_ignore_ascii_case(kw)).map(|_| e.name.clone())
    })
}

/// The keyword, in the `.mod` file's own spelling, of the visible `Mods/*.mod` that is `kw`: the
/// file `Mods/<kw>.mod`, or any `.mod` whose `m_szKeyword` is `kw` (the game selects by keyword,
/// and a pack may ship `IronWrath2.mod` with the keyword `IronWrath`). Case-insensitive match;
/// the game's menu compares the keyword case-sensitively, so the file's spelling is what
/// `ForceStartMod` needs. A file without `m_szKeyword` gives its file stem.
fn mod_file_keyword(vfs: &win_api::Vfs, kw: &str) -> Option<String> {
    if kw.is_empty() || kw.contains(['/', '\\']) || kw.contains("..") {
        return None;
    }
    let keyword_of = |path: &Path| -> Option<String> {
        let text = String::from_utf8_lossy(&read_file(path).ok()?).into_owned();
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case("m_szKeyword").then(|| v.trim().to_string())
        })
    };
    if let Some(p) = vfs.resolve_read(&format!(r"C:\RS3\Mods\{kw}.mod")) {
        return Some(keyword_of(&p).unwrap_or_else(|| {
            p.file_stem().map_or_else(|| kw.into(), |s| s.to_string_lossy().into_owned())
        }));
    }
    vfs.read_dir(r"C:\RS3\Mods")?.iter().find_map(|e| {
        if e.is_dir || !e.name.to_ascii_lowercase().ends_with(".mod") {
            return None;
        }
        keyword_of(&e.host_path).filter(|k| k.eq_ignore_ascii_case(kw))
    })
}

/// The pad layout on the keys the player's profile really binds (the overlay's `user.ini`, else
/// each layer's, last first, else the game's own), so a profile with Reload on R or Zoom on the right mouse button still
/// works. The differences from the defaults are logged.
fn pad_layout(cfg: &PlayConfig) -> rs3_pad::layout::Layout {
    use rs3_pad::layout::{Layout, input_section};
    let text = std::iter::once(&cfg.overlay_dir)
        .chain(cfg.layers.iter().rev())
        .chain(std::iter::once(&cfg.game_dir))
        .find_map(|d| read_file(&keys::start::user_ini(d).ok()?).ok())
        .map(|b| keys::ini::decoded(&b).0)
        .unwrap_or_default();
    let default = Layout::default_rs3();
    let mut layout = default.resolve(&input_section(&text));
    layout.hold_aim = hold_aim(cfg);
    if layout.hold_aim {
        eprintln!("[pad] the profile aims while Zoom is held (R6InputModes bHoldAim)");
    }
    layout.toggle_peek = toggle_peek(cfg);
    if layout.toggle_peek {
        eprintln!("[pad] a press of a lean key toggles the lean (R6InputModes bTogglePeek)");
    }
    layout.tactical_sprint = layer_ini(cfg, "R6ModernHandling.ini").and_then(|t| tactical_sprint_in(&t));
    if let Some(w) = layout.tactical_sprint {
        eprintln!(
            "[pad] Tactical Sprint (R6ModernHandling): an L3 double-click double-taps Run {} (script window {w:.2} s)",
            layout.run.target.name()
        );
    }
    for line in layout.door_report() {
        eprintln!("[pad] door: {line}");
    }
    let changes = layout.rebinds_from(&default);
    if !changes.is_empty() {
        eprintln!("[pad] the profile rebinds: {}", changes.join(", "));
    }
    // What the mods add: the profile's keys for the mod commands, the point-aim key included
    // (the squad commands only when the smart-target layer or Twi's console is the one running them).
    let advanced = squad_commands(cfg);
    let mut layout = layout.with_mods(&text);
    if !(smarttarget::enabled(&cfg.layers) || smarttarget::in_pack(&cfg.game_dir, &cfg.hidden_game_paths, &cfg.layers)) {
        // The profile keeps the mod's keys for the next start with it, but nothing listens to them
        // now, so the pad's holds stay the game's own.
        layout.clear_smart_target();
    }
    if advanced {
        layout.use_advanced_member_swap();
    } else {
        layout.regions_outer = [None; 8];
    }
    // The script's command rose: a profile binding of its action turns it on, and so does
    // RS3_PAD_ROSE_KEY (an `[Engine.Input]` key name, or `default` for the placeholder key).
    if let Ok(v) = std::env::var("RS3_PAD_ROSE_KEY") {
        match rose_key_from(&v) {
            Some(k) => {
                layout.rose = Some(rs3_pad::layout::Binding {
                    target: rs3_pad::layout::Target::Key(k),
                    action: rs3_pad::layout::ROSE_ACTION,
                })
            }
            None => eprintln!("[pad] RS3_PAD_ROSE_KEY={v:?} is not a key the pad can send"),
        }
    }
    if let Some(r) = layout.rose {
        eprintln!(
            "[pad] go-code rose on {}: RB held (or a finger on the left pad) holds it; the stick, pad or D-pad picks, A or RT confirms, B cancels",
            r.target.name()
        );
    }
    if let Some(r) = layout.gear_rose {
        eprintln!("[pad] gear rose on {}: Y held presses it (a tap swaps weapons)", r.target.name());
    }
    if let Some(r) = layout.smart_command {
        eprintln!("[pad] smart command on {}: an LB tap sends it", r.target.name());
    }
    if let Some(r) = layout.rose_cancel {
        eprintln!("[pad] rose cancel on {}: B while a rose is open taps it", r.target.name());
    }
    if let Some(r) = layout.gun_rose {
        eprintln!("[pad] gun rose on {}: X held presses it (a tap reloads)", r.target.name());
    }
    if let Some(r) = layout.team_rose {
        eprintln!("[pad] team rose on {}: LB held presses it (without it, LB holds Action)", r.target.name());
    }
    if let Some(c) = layout.cant {
        eprintln!("[pad] R3 (not aiming) taps the point-aim key {}", c.target.name());
    }
    if layout.has_outer() {
        let on: Vec<_> = layout
            .regions_outer
            .iter()
            .flatten()
            .map(|b| format!("{} on {}", b.action, b.target.name()))
            .collect();
        eprintln!("[pad] AdvancedCommands on the wheel's outer ring: {}", on.join(", "));
    }
    layout
}

/// The rose key an `RS3_PAD_ROSE_KEY` value names.
fn rose_key_from(v: &str) -> Option<rs3_pad::Key> {
    if v.trim().eq_ignore_ascii_case("default") {
        return Some(keys::functions::standard(smarttarget::GO_ROSE_ALIAS));
    }
    rs3_pad::Key::from_mod_name(v)
}

/// The first copy of `system/<name>` among the overlay, the mod layers (last first) and the game
/// (the folder and file names match ignoring case), as text.
fn layer_ini(cfg: &PlayConfig, name: &str) -> Option<String> {
    let find = |d: &Path| -> Option<Vec<u8>> {
        let sys = std::fs::read_dir(d)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("system"))?;
        std::fs::read_dir(sys.path())
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
            .and_then(|e| read_file(&e.path()).ok())
    };
    std::iter::once(&cfg.overlay_dir)
        .chain(cfg.layers.iter().rev())
        .chain(std::iter::once(&cfg.game_dir))
        .find_map(|d| find(d))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The value of `key` in an ini text (the first one, in any section).
fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_owned())
    })
}

/// The fields of an `lb_tap` event. `events.jsonl` records carry their own `kind` (the event's name), so
/// the tap's kind, `single` or `double`, is `tap_kind`: a field named `kind` here would replace
/// the event's name and the event could not be found by it.
fn lb_tap_fields(frame: u64, n: &rs3_pad::mapper::LbNote) -> serde_json::Value {
    let tap_kind = if n.double { "double" } else { "single" };
    serde_json::json!({"frame": frame, "tap_kind": tap_kind, "gap_ms": n.gap_secs * 1000.0})
}

/// Whether the squad commands (Twi's names: `Action_EX`, `Hold_EX`...) are available: the
/// smart-target layer carries its own, and a profile that still has Twi's console has his.
fn squad_commands(cfg: &PlayConfig) -> bool {
    smarttarget::enabled(&cfg.layers) || advanced_console(cfg)
}

/// Whether the active `RavenShield.ini` plays with the AdvancedCommands console.
fn advanced_console(cfg: &PlayConfig) -> bool {
    layer_ini(cfg, "RavenShield.ini")
        .and_then(|t| ini_value(&t, "PlayerConsole"))
        .is_some_and(|v| v.to_ascii_lowercase().contains("advancedconsole"))
}

/// Whether a hold-to-aim mod is active: the Community Edition's `R6InputModes.ini`
/// (`[R6InputModes.R6InputSettings] bHoldAim=True`), the overlay's copy first (the game saves
/// the menu's choice there), then each layer's, last first.
fn hold_aim(cfg: &PlayConfig) -> bool {
    layer_ini(cfg, "R6InputModes.ini").is_some_and(|t| hold_aim_in(&t))
}

/// Whether the pack's lean keys toggle (`bTogglePeek=True` in the same file and section), found the same way.
fn toggle_peek(cfg: &PlayConfig) -> bool {
    layer_ini(cfg, "R6InputModes.ini").is_some_and(|t| toggle_peek_in(&t))
}

/// `bHoldAim` in an `R6InputModes.ini`.
fn hold_aim_in(ini: &str) -> bool {
    switched_on(ini, "bHoldAim")
}

/// `bTogglePeek` in an `R6InputModes.ini`.
fn toggle_peek_in(ini: &str) -> bool {
    switched_on(ini, "bTogglePeek")
}

/// Whether a line of an ini text says `key=True`.
fn switched_on(ini: &str, key: &str) -> bool {
    ini.lines().any(|l| {
        let l = l.trim();
        l.split_once('=').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case(key) && v.trim().eq_ignore_ascii_case("true")
        })
    })
}

/// The Tactical Sprint double-tap window an `R6ModernHandling.ini` sets: `None` when
/// `bTacticalSprint=False`, else `RunDoubleTapSeconds` (0.30 when missing or unreadable, the
/// pack's value) clamped to 0.15-0.5 as the script clamps it.
fn tactical_sprint_in(ini: &str) -> Option<f64> {
    let value = |key: &str| {
        ini.lines().find_map(|l| {
            let (k, v) = l.trim().split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_owned())
        })
    };
    if value("bTacticalSprint").is_some_and(|v| v.eq_ignore_ascii_case("false")) {
        return None;
    }
    let w = value("RunDoubleTapSeconds")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|w| w.is_finite())
        .unwrap_or(0.30);
    Some(w.clamp(0.15, 0.5))
}

/// `RS3_FIXED_FPS=<n>`: every frame hands the engine a delta of 1/n s whatever the frame cost, so
/// a run's game time per frame does not depend on the machine's speed (AI timing A/Bs). 4 to 1000.
fn fixed_dt_from(text: &str) -> Option<f32> {
    let n: f32 = text.trim().parse().ok()?;
    (4.0..=1000.0).contains(&n).then(|| 1.0 / n)
}

/// The seed `UEngine::Init`'s `appRandInit` is given instead of the cycle counter: a replay's
/// recorded seed, else `RS3_SEED=<n>` (a non-zero `u32`: 0 is the hook's "no override"). Without
/// either the run's random numbers (spawns, AI choices) differ from run to run, so two runs of
/// one binary do different work.
fn start_seed(replayed: Option<u32>, env: Option<&str>) -> Option<u32> {
    replayed.or_else(|| env.and_then(|v| v.trim().parse::<u32>().ok()).filter(|&n| n != 0))
}

/// Whether the audio mixer steps with the frame delta instead of the host clock. Frame-mode
/// audio (no device) mixes up to "now" in host time, so block sizes and play cursors follow how
/// fast the host runs; with a fixed (`RS3_FIXED_FPS`) delta each frame mixes exactly
/// that delta, so the mixed audio, and what the game reads back from it, repeat.
fn stepped_audio(device: bool, fixed_dt: Option<f32>) -> bool {
    !device && fixed_dt.is_some()
}

/// The first-use verification store: `RS3_HLE_VERIFIED`, else `cache/hle-verified.json` in the
/// data folder (none: this run only). Native execution keeps its own (`.native` added), so a
/// verdict reached under the JIT never stands in for a native one, nor the other way round.
pub fn hle_verified_store(env: Option<&std::ffi::OsStr>, data_dir: Option<&Path>, native: bool) -> Option<PathBuf> {
    let p = env
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| data_dir.map(|d| d.join("cache").join("hle-verified.json")))?;
    if !native {
        return Some(p);
    }
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".native");
    Some(p.with_file_name(name))
}

/// Runs the game until it exits or `max_frames` have run.
/// Keeps freed memory at the top of glibc's heap instead of giving it back to the OS (and
/// taking it again) every frame: `sbrk` was 2-3% of the game thread in our Safe House
/// profile, under the draw list's per-frame drop. The heap's peak stays resident, which the game
/// reaches anyway. True when glibc took the settings (always true elsewhere: nothing to do).
pub fn keep_heap() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // 512 MB: more than a frame's churn, so the top is trimmed only after a real drop.
        const KEEP: libc::c_int = 512 << 20;
        // SAFETY: mallopt only changes glibc's tunables; it is safe to call at any time.
        unsafe { libc::mallopt(libc::M_TRIM_THRESHOLD, KEEP) == 1 && libc::mallopt(libc::M_TOP_PAD, 16 << 20) == 1 }
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        true
    }
}

pub fn play(cfg: PlayConfig) -> PlayOutcome {
    // One game per process at a time: each boots a whole engine (a 2 GB guest space, its GPU
    // device), and test harnesses run tests in parallel on machines with limited memory.
    static ONE_GAME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_GAME.lock().unwrap_or_else(|p| p.into_inner());
    if !keep_heap() {
        eprintln!("[rs3] glibc refused the heap settings: freed heap is given back every frame");
    }
    // A fixed frame delta runs the guest on a virtual clock (see `run_frames`): natively, its
    // `rdtsc` must read that clock too, from the first guest instruction.
    let virtual_clock = std::env::var("RS3_FIXED_FPS").ok().and_then(|v| fixed_dt_from(&v)).is_some();
    let virtual_tsc = backend::virtual_tsc(std::env::var("RS3_NATIVE_TSC").ok().as_deref(), virtual_clock);
    let opts = backend::native_options(std::env::var("RS3_NATIVE_CPUID").ok().as_deref(), virtual_tsc);
    let choice = backend::choice_from_env(cfg.settings.exec);
    if let Some(data) = cfg.data_dir.as_deref().filter(|_| backend::marks_native())
        && cfg.settings.exec == settings::ExecSetting::Safe
        && choice == backend::Choice::Jit
    {
        // Who goes back to `auto` later starts with a clean record.
        devenv::native_marker::forget(data);
    }
    // Before anything of native mode runs: its first steps count too.
    let (mut m, exec_fallback, marker) = backend::marked_machine(
        choice,
        opts,
        cfg.data_dir.as_deref(),
        &cfg.build,
        backend::marks_native(),
    );
    win_api::reset_wall_clock(cfg.replay_wall);
    let mut frames = 0;
    let mut screenshots = Vec::new();
    let mut times = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    let mut windows = Vec::new();
    let mut test_out = None;
    let mut reached_menu = false;
    let started = Instant::now();
    let session = cfg
        .data_dir
        .as_deref()
        .map(|d| devenv::Session::create(d, SESSIONS_KEPT));
    if let Some(s) = &session {
        s.event(
            "start",
            serde_json::json!({
                "backend": format!("{:?}", cfg.backend),
                "renderer": format!("{:?}", cfg.renderer),
                "audio": cfg.audio,
                "args": cfg.args,
                "layers": cfg.layers,
                "notice": cfg.notice,
                "start_mod": cfg.start_mod,
                "original_hud": cfg.original_hud,
                "settings": cfg.settings.to_json(),
                "jit_chain": m.chain_mode(),
                "exec": format!("{:?}", m.exec_mode()),
                "exec_fallback": exec_fallback,
            }),
        );
    }
    eprintln!("settings: {}", cfg.settings.summary());
    // The renderer reads these as it draws; set before it exists.
    d3d8::tuning::set_anisotropy(cfg.settings.anisotropy);
    d3d8::tuning::set_smaa(cfg.settings.smaa);
    d3d8::tuning::set_vsync(cfg.settings.vsync);
    d3d8::tuning::set_msaa(u32::from(cfg.settings.msaa));
    d3d8::tuning::set_grade(d3d8::tuning::Grade {
        brightness: cfg.settings.brightness,
        contrast: cfg.settings.contrast,
        saturation: cfg.settings.saturation,
    });
    // Owned here, so an error or a panic in `run` leaves what was recorded.
    let lists = cfg.features_from.as_deref().or(cfg.data_dir.as_deref());
    let mut feature_log = Recorder::open(cfg.features.as_deref(), lists, session.as_ref());
    devenv::crash::install_panic_capture();
    let _ = devenv::crash::take_panic_info();
    let _ = d3d8::take_gpu_trouble();
    let exit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(
            &mut m,
            &cfg,
            session.as_ref(),
            &mut frames,
            &mut screenshots,
            &mut times,
            &mut windows,
            &mut test_out,
            &mut reached_menu,
            &mut feature_log,
        )
    }))
    .unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let detail = devenv::crash::take_panic_info().unwrap_or(msg);
        Err(ExecError::Host(format!("host panic: {detail}")))
    });
    let (exit, gpu_trouble) = with_gpu_trouble(exit, d3d8::take_gpu_trouble());
    // What the engine's log writer still buffers (a crash, a panic, a close on a busy game never
    // gives it the chance to flush) goes into the file first, so every reader sees the true end.
    if let Some(log) = &feature_log {
        features_guard("the last log lines", || log.log_tail(&m));
    }
    let flushed = win_api::flush_unflushed(&mut m);
    if flushed > 0 {
        eprintln!("[rs3] flushed {flushed} bytes the game's log writer had not written");
    }
    if let Some(s) = &session {
        // The game's own log goes with the session however the run ended (quit, window close,
        // Alt+F4, a guest error): the overlay's copy is overwritten by the next run.
        if let Some(log) = game_log(&cfg.overlay_dir) {
            s.write_atomic("game-log.txt", bound_log(&log, GAME_LOG_KEEP, GAME_LOG_HEAD).as_bytes());
        }
        let list: String = m
            .modules()
            .iter()
            .map(|i| format!("{:08x} {:08x} {}\n", i.base, i.size, i.name))
            .collect();
        s.write_atomic("modules.txt", list.as_bytes());
        if devenv::sampler::active() {
            let samples = devenv::sampler::stop();
            s.write_atomic("samples.txt", devenv::sampler::format(&samples).as_bytes());
            let stacks = devenv::sampler::stacks();
            if cfg!(target_os = "linux") {
                s.write_atomic("stacks.txt", devenv::sampler::format_stacks(&stacks).as_bytes());
            }
            let guest = devenv::sampler::guest_stacks();
            if !guest.is_empty() {
                s.write_atomic("guest-stacks.txt", devenv::sampler::format_guest_stacks(&guest).as_bytes());
            }
            if let Ok(maps) = std::fs::read("/proc/self/maps") {
                s.write_atomic("maps.txt", &maps);
            }
        }
        if exit.is_ok() {
            finish_features(&mut m, &mut feature_log, None, s, frames);
        }
        s.event(
            "exit",
            serde_json::json!({
                "frames": frames,
                "ok": exit.is_ok(),
                "error": exit.as_ref().err().map(|e| e.to_string()),
            }),
        );
    }
    if times.1.is_zero() && !times.0.is_zero() {
        // The run stopped inside the main loop: the loop lasted until now.
        times.1 = started.elapsed().saturating_sub(times.0);
    }
    let mut host_calls = win_api::calls(&m);
    host_calls.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let crash = match (&exit, &session) {
        (Err(e), Some(s)) => {
            // A second panic while gathering the bundle (the renderer may be broken) must not
            // escape `play`; whatever was written stays.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                write_crash(&mut m, &cfg, s, &e.to_string(), &host_calls, frames)
            }));
            // After the bundle: a failed write turns the session's writing off.
            finish_features(&mut m, &mut feature_log, Some(e), s, frames);
            Some(r.unwrap_or_else(|_| s.path("crash.txt")))
        }
        _ => None,
    };
    // An error without a bundle on the disk is as good as no word at all.
    if let Some(marker) = marker
        // The game's own `ExitProcess` is an end in order too.
        && (matches!(exit, Ok(_) | Err(ExecError::Exit(_))) || crash.as_ref().is_some_and(|c| c.is_file()))
    {
        marker.finish();
    }
    let (presents, draws) = d3d8::counters(&m);
    let movie_frames = d3d8::back_writes(&m);
    d3d8::flush_trace(&mut m);
    d3d8::shutdown(&mut m);
    PlayOutcome {
        exit,
        frames,
        presents,
        draws,
        movie_frames,
        screenshots,
        recent_blocks: m.recent_blocks(),
        threads: win_api::thread_report(&m),
        host_calls,
        host_times: win_api::call_times(&m),
        blocks_run: m.blocks_run,
        modules: m
            .modules()
            .iter()
            .map(|i| (i.name.clone(), i.base, i.size))
            .collect(),
        audio: dsound::stats(&m),
        eax: dsound::eax_summary(&m),
        boot_time: times.0,
        windows,
        loop_time: times.1,
        session: session.map(|s| s.dir),
        crash,
        gpu_trouble,
        test_run: test_out,
        restart: win_api::restart_requested(&m),
        exec: backend::name(m.exec_mode()),
        exec_reason: exec_fallback,
        reached_menu,
    }
}

/// A run that failed for the graphics card's sake has that as its error, in the player's words: not
/// the call or the panic that brought it up.
fn with_gpu_trouble(
    exit: Result<u32, ExecError>,
    trouble: Option<d3d8::GpuTrouble>,
) -> (Result<u32, ExecError>, Option<d3d8::GpuTrouble>) {
    match (exit, trouble) {
        (Err(_), Some(t)) => (Err(ExecError::Host(t.to_string())), Some(t)),
        (exit, _) => (exit, None),
    }
}

/// The graphics card in the crash bundle's configuration line and in the session's `gpu` event.
fn gpu_json(cfg: &PlayConfig) -> serde_json::Value {
    let used = d3d8::gpu_in_use().filter(|_| cfg.renderer == RendererKind::Wgpu);
    used.map_or(serde_json::Value::Null, |g| {
        serde_json::json!({ "card": g.card, "driver": g.driver, "backend": g.backend, "software": g.software })
    })
}

/// How long a notice for the player stays on the game's picture.
const NOTICE_TIME: std::time::Duration = std::time::Duration::from_secs(20);

/// Runs a step of the feature log after the run. A panic in it must not escape `play`, which
/// still has the crash bundle to write.
fn features_guard(what: &str, f: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        eprintln!("[features] {what}: failed");
    }
}

/// Ends the feature log.
fn finish_features(
    m: &mut Machine,
    log: &mut Option<Recorder>,
    error: Option<&ExecError>,
    s: &devenv::Session,
    frame: u64,
) {
    let Some(log) = log else { return };
    features_guard("the end", || log.finish(m, error, s, frame));
}

/// Engine.dll's base, `UObject::StaticFindObject` and `UFont`'s class: how the HUD hooks find a
/// font by name.
fn font_lookup(m: &mut Machine) -> Result<(u32, u32, u32), ExecError> {
    let export = |m: &Machine, dll: &str, name: &str| {
        m.module_handle(Some(dll))
            .and_then(|b| m.get_proc_address(b, name).map(|f| (b, f)))
            .ok_or_else(|| ExecError::Host(format!("{dll} does not export {name}")))
    };
    let (_, find) = export(m, "core.dll", "?StaticFindObject@UObject@@SAPAV1@PAVUClass@@PAV1@PBGH@Z")?;
    let (engine, static_class) = export(m, "engine.dll", "?StaticClass@UFont@@SAPAVUClass@@XZ")?;
    let class = m.call(static_class, &[])?;
    Ok((engine, find, class))
}

/// Installs the weapon-name fit on R6Game.dll at `r6game` (see [`hudfit`]).
fn install_hud_fit(m: &mut Machine, r6game: u32) -> Result<bool, ExecError> {
    let (engine, find, class) = font_lookup(m)?;
    hudfit::install(m, r6game, engine, find, class)
}

/// Installs the widescreen reticle on Engine.dll and R6Weapons.dll (see [`reticle`]).
fn install_widescreen_reticle(m: &mut Machine, opts: reticle::Opts) -> Result<bool, ExecError> {
    let base = |m: &Machine, dll: &str| {
        m.module_handle(Some(dll)).ok_or_else(|| ExecError::Host(format!("{dll} is not loaded")))
    };
    let (engine, r6weapons, core) = (base(m, "engine.dll")?, base(m, "r6weapons.dll")?, base(m, "core.dll")?);
    let get_entry = m
        .get_proc_address(core, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z")
        .ok_or_else(|| ExecError::Host("core.dll does not export FName::GetEntry".into()))?;
    reticle::install_with(m, engine, r6weapons, get_entry, opts)
}

/// Installs CenterOptics on Engine.dll and D3DDrv.dll (see [`center_optics`]).
fn install_center_optics(m: &mut Machine, mode: center_optics::Mode) -> Result<bool, ExecError> {
    let base = |m: &Machine, dll: &str| {
        m.module_handle(Some(dll)).ok_or_else(|| ExecError::Host(format!("{dll} is not loaded")))
    };
    let (engine, d3ddrv, core) = (base(m, "engine.dll")?, base(m, "d3ddrv.dll")?, base(m, "core.dll")?);
    let get_entry = m
        .get_proc_address(core, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z")
        .ok_or_else(|| ExecError::Host("core.dll does not export FName::GetEntry".into()))?;
    center_optics::install(m, engine, d3ddrv, get_entry, mode)
}

/// The `display` event for the display report the window system made since the last call: the
/// start read, or a screen found later (the log line is written by the window system).
fn display_event(m: &mut Machine, session: Option<&devenv::Session>) {
    let Some(r) = win_api::window::take_display_report(m) else { return };
    let Some(s) = session else { return };
    let screens: Vec<_> = r
        .screens
        .iter()
        .map(|x| serde_json::json!({"name": x.name, "w": x.size.0, "h": x.size.1, "modes": x.modes.len(), "window": x.holds_window}))
        .collect();
    s.event(
        "display",
        serde_json::json!({
            "desktop": [r.desktop.0, r.desktop.1],
            "source": r.source.label(),
            "modes": r.modes,
            "late": r.late,
            "screens": screens,
        }),
    );
}

/// A watcher for `spec`; a spec that does not parse is reported (a `warn` event) and none is made.
fn watch_from(spec: &str, session: Option<&devenv::Session>, frame: u64) -> Option<devenv::watch::Watch> {
    match devenv::watch::Spec::parse(spec) {
        Ok(parsed) => {
            eprintln!("[watch] {} properties of {} classes: {spec}", parsed.props(), parsed.classes.len());
            if let Some(s) = session {
                s.event("watch_spec", serde_json::json!({"frame": frame, "spec": spec}));
            }
            Some(devenv::watch::Watch::new(parsed))
        }
        Err(e) => {
            eprintln!("[watch] {e}");
            if let Some(s) = session {
                s.event("warn", serde_json::json!({"frame": frame, "what": "watch", "error": e}));
            }
            None
        }
    }
}

/// The live telemetry now.
#[allow(clippy::too_many_arguments)]
fn live_now(
    m: &Machine,
    frame: u64,
    log: &devenv::frames::FrameLog,
    pad: &pad::PadDriver,
    jitlist: Option<&devenv::jitlist::JitList>,
    watch: Option<&devenv::watch::Watch>,
    stats: Option<&serde_json::Value>,
    script: &devenv::script_prof::ScriptProf,
    log_second: &devenv::logtap::LogSecond,
    host: &devenv::hostmem::Second,
    pawns: Option<&devenv::pawn_count::Counts>,
    objects: Option<&serde_json::Value>,
    features: Option<(usize, usize)>,
    keys: &serde_json::Value,
) -> serde_json::Value {
    let mut v = devenv::live::snapshot(
        frame,
        &log.stats(std::time::Duration::from_secs(1)),
        &dsound::stats(m),
        dsound::latency_target(m),
        &win_api::thread_report(m),
        &pad.status(),
        pad.input_stats(),
    );
    v["keys"] = keys.clone();
    v["audio"]["waveout"] = devenv::live::waveout(&win_api::wave_stats(m));
    let eax = dsound::eax_status(m);
    v["audio"]["eax"] = serde_json::json!({
        "offered": eax.offered, "enabled": eax.enabled, "environment": eax.environment,
        "decay_time": eax.decay_time, "room": eax.room, "voices_sending": eax.voices_sending,
        "playing_sending_3d": eax.playing_sending_3d, "playing_sending_2d": eax.playing_sending_2d,
        // Room-aware echo (`eax_rooms`): the listener's sound zone, and the playing voices in the
        // same one, in another, and where it is not known.
        "rooms": eax.rooms, "listener_sound_zone": eax.listener_room,
        "playing_same_room": eax.playing_same_room, "playing_other_room": eax.playing_other_room,
        "playing_unknown_room": eax.playing_unknown_room,
        "room_lookups": eax.room_lookups, "room_us": eax.room_us,
        "room_frame_us_max": eax.room_frame_us_max,
        "listener_sets": eax.listener_sets, "reverb_us": eax.reverb_us,
        "reverb_cpu_us": eax.reverb_cpu_us,
    });
    // The menu signal the pad sees now: true (a menu is up), false, or null (unknown: the game).
    v["pad_menu"] = pad::menu_up_now().into();
    v["start_disk"] = devenv::start_disk::json();
    // The aim-assist lock the pad acted on at its last frame: true (a live hostile is under the
    // crosshair, in the game, no rose open), false, or null (no pad mapped).
    v["pad_aim_lock"] = pad::aim_lock_now().into();
    // Translator activity: blocks translated so far (rising in a static scene means code
    // keeps being translated) and blocks run.
    v["jit"] = serde_json::json!({
        "blocks_translated": m.blocks_translated(),
        "blocks_run": m.blocks_run,
        "enters": m.enters,
        "guest_exits": m.guest_exits,
        "x87_redos": m.x87_redos,
        // Guest clock reads in a virtual-clock run that went past the frame's allowance.
        "virtual_clock_overrun": x86_jit::virtual_clock_overruns(),
        "virtual_clock_behind": x86_jit::virtual_clock_behind(),
        "stall_slices": win_api::stall_slices(m),
        "chain": m.chain_mode(),
        // Registers other than ESP and EBP stored only at exits (x86-jit `set_fast_regs`).
        "fast_regs": m.fast_regs(),
    });
    // Host code size: `host_bytes / guest_insns` is the expansion of translated code.
    let code = m.stats().code;
    v["jit"]["code"] = serde_json::json!({
        "host_bytes": code.host_bytes, "guest_insns": code.guest_insns, "blocks": code.blocks,
        "forgotten": code.forgotten,
    });
    // x87 compare-and-branch fusion (`RS3_X87_FUSE`): its mode, the sites fused in the
    // translations made so far, and (check mode) fused branches that disagreed with the status
    // word (0 is the goal; the first one stops the run).
    v["jit"]["x87_fuse"] = m.x87_fuse().name().into();
    v["jit"]["x87_fused"] = code.x87_fused.into();
    v["jit"]["x87_fuse_mismatch"] = x86_jit::x87_fuse_mismatches().into();
    // x87 code specialised for CW 0x027F (`RS3_X87_SPEC`): its mode, the sites specialised and
    // guards emitted in the translations made so far (cumulative), guards that found another
    // control word (each makes its address generic: `generic_eips`), check-mode mismatches (0 is
    // the goal; the first stops the run), and TOP sampled at the guards (about 1 in 64 passes)
    // for the 128 most-sampled addresses, `{eip: {top: count}}` (the constant-TOP data).
    let s = m.x87_spec_stats();
    let mut tops = s.top_at_entry;
    tops.sort_unstable_by_key(|e| std::cmp::Reverse(e.1.iter().sum::<u64>()));
    let top_samples: u64 = tops.iter().flat_map(|e| e.1).sum();
    let top_at_entry: serde_json::Map<String, serde_json::Value> = tops
        .iter()
        .take(128)
        .map(|(eip, c)| {
            let by: serde_json::Map<String, serde_json::Value> = c
                .iter()
                .enumerate()
                .filter(|e| *e.1 != 0)
                .map(|(t, n)| (t.to_string(), (*n).into()))
                .collect();
            (format!("{eip:08x}"), by.into())
        })
        .collect();
    v["jit"]["x87_spec"] = serde_json::json!({
        "mode": m.x87_spec().name(),
        "sites": code.x87_spec_sites,
        "guards": code.x87_spec_guards,
        "guard_exits": s.guard_exits,
        "exit_cws": s
            .exit_cws
            .iter()
            .map(|(c, n)| (format!("{c:04x}"), serde_json::Value::from(*n)))
            .collect::<serde_json::Map<_, _>>(),
        "generic_eips": s.generic_eips.iter().map(|e| format!("{e:08x}")).collect::<Vec<_>>(),
        "mismatch": x86_jit::x87_spec_mismatches(),
        "top_samples": top_samples,
        "top_eips": tops.len(),
        "top_at_entry": top_at_entry,
    });
    // Guest access faults by outcome: `resumed` (a handler continued at the faulting
    // instruction) is the case that needs exact registers there (translator-v2 spec section 11).
    v["exec"] = backend::exec_json(m, frame);
    let f = m.fault_stats();
    v["jit"]["faults"] = serde_json::json!({
        "access": f.access,
        "to_seh": f.to_seh,
        "resumed": f.resumed,
        "caught": f.caught,
    });
    if let Some(j) = jitlist {
        v["jit"]["pre"] = j.stats();
    }
    // The script watcher's current values, `obj.prop` to value (`RS3_WATCH`).
    if let Some(w) = watch {
        v["watch"] = w.telemetry();
    }
    // The engine's own stats over the last second (`RS3_STATS=1`): mean and max per stat.
    if let Some(st) = stats {
        v["stats"] = st.clone();
    }
    // The script profiler's last second (`RS3_SCRIPT_PROF=1`): top functions by calls.
    if script.is_on() || script.has_data() {
        v["script"] = script.telemetry(m);
    }
    // Pawns alive by side, from the host's health reads (once a second, with a session).
    if let Some(c) = pawns {
        v["pawns"] = c.to_json();
    }
    // The object table by class and the `Level` objects kept (see `devenv::objects`).
    if let Some(o) = objects {
        v["objects"] = o.clone();
    }
    // The game's log over the last second: lines, script warnings and where they come from.
    v["log"] = log_second.to_json();
    v["log"]["total"] = devenv::logtap::total_lines().into();
    // The Search order's progress (the script's `search_state` line): teams, sectors, cleared, left.
    if let Some(c) = devenv::logtap::commands() {
        v["commands"] = c;
    }
    // The breach orders' counts (`[Breach]` lines): orders by method, outcomes, stalls, refusals.
    if let Some(b) = devenv::logtap::breach() {
        v["breach"] = b;
    }
    if let Some(st) = devenv::logtap::search_state() {
        v["search"] = st;
    }
    // Process memory and the host's stalls and throttling (see `devenv::hostmem`).
    host.put_in(&mut v);
    // Guest timer callbacks (the frame's `timers` phase): which fired, how often, how long.
    v["timers"] = win_api::timer_report(m)
        .into_iter()
        .take(8)
        .map(|(at, n, t)| serde_json::json!({"cb": at, "calls": n, "ms": t.as_secs_f64() * 1000.0}))
        .collect();
    let exits = m.exit_counts();
    if exits.iter().any(|e| e.1 != 0) {
        // `RS3_EXIT_STATS=1`: how the translated blocks ended, by kind.
        v["jit"]["exits"] = exits.into_iter().map(|(k, n)| (k.to_owned(), n.into())).collect::<serde_json::Map<_, _>>().into();
        // And how many SSE instructions ran, by operation and form (`_m`: a memory operand).
        v["jit"]["strings"] = x86_jit::string_counts().into_iter().map(|(k, n)| (k, n.into())).collect::<serde_json::Map<_, _>>().into();
        v["jit"]["sse"] = x86_jit::sse_counts().into_iter().map(|(k, n)| (k, n.into())).collect::<serde_json::Map<_, _>>().into();
    }
    // Times the host thread's MXCSR was found in another mode and put back at 0x1F80 (0 expected).
    v["jit"]["mxcsr_repairs"] = x86_jit::sse_mxcsr_repairs().into();
    // `RS3_SSE_FAST=check`: inline SSE results that differed from the helper's (0 is the goal).
    if std::env::var("RS3_SSE_FAST").as_deref() == Ok("check") {
        v["jit"]["sse_fast_mismatches"] = x86_jit::sse_fast_mismatches().into();
    }
    // Frames presented and draws submitted since the device was made: a bench reads the draws
    // per frame from two samples.
    let (presented, draws) = d3d8::counters(m);
    v["d3d"] = serde_json::json!({ "presented": presented, "draws": draws, "index_range_fixes": d3d8::index_range_fixes(), "offscreen_draws": d3d8::offscreen_draws(m), "video_calls": d3d8::video_calls(m) });
    // The picture settings that reached the GPU: the forced anisotropy level, and how many
    // texture samplers exist and filter anisotropically.
    let (samplers, aniso) = d3d8::tuning::sampler_counts();
    // SMAA: whether it is on, the frames it ran on, and with RS3_SMAA_TIMING=1 its GPU time.
    let (timed, gpu_ns, gpu_max_ns) = d3d8::tuning::smaa_gpu_ns();
    let (built, ahead) = (d3d8::perf::snapshot(), d3d8::perf::built_ahead());
    v["gpu"] = serde_json::json!({
        "anisotropy_forced": d3d8::tuning::anisotropy(),
        "samplers": samplers,
        "anisotropic_samplers": aniso,
        "pipelines": {
            "at_a_draw": built.pipelines,
            "at_a_draw_ms": (built.pipeline_ns / 10_000) as f64 / 100.0,
            "ahead": ahead.0,
            "ahead_ready_ms": ahead.1.as_millis() as u64,
        },
        "msaa": { "asked": d3d8::tuning::msaa(), "taken": d3d8::tuning::msaa_taken() },
        "smaa": {
            "on": d3d8::tuning::smaa(),
            "frames": d3d8::tuning::smaa_frames(),
            "timed_frames": timed,
            "gpu_ms_mean": if timed > 0 { gpu_ns as f64 / timed as f64 / 1e6 } else { 0.0 },
            "gpu_ms_max": gpu_max_ns as f64 / 1e6,
        },
    });
    // The reticle hook: ticks it ran, and ticks it held the reticle centred on a target.
    // Host BoxCheck/SphereCheck: calls, calls handed to the original (directed rounding), and with
    // RS3_HLE_CHECK=1 the calls compared with the original and how many differed.
    let (bx, sp) = hle::plane_test_stats(m);
    for (key, st) in [("box_check", bx), ("sphere_check", sp)] {
        if let Some(b) = st {
            v["hle"][key] = serde_json::json!({
                "calls": b.calls, "original": b.original,
                "checked": b.checked, "mismatches": b.mismatches,
            });
        }
    }
    // Host array constructor: calls, and those with the trivial constructor.
    if let Some(c) = hle::vector_ctor_stats(m) {
        v["hle"]["vector_ctor"] = serde_json::json!({
            "calls": c.calls, "trivial": c.trivial,
            "checked": c.checked, "mismatches": c.mismatches,
        });
    }
    // Host skinning loop: calls, those handed to the original (directed rounding), vertices,
    // calls under 24-bit precision, and the RS3_HLE_CHECK=1 comparison.
    if let Some(s) = hle::skin_stats(m) {
        v["hle"]["skin"] = serde_json::json!({
            "calls": s.calls, "original": s.original, "verts": s.verts, "pc24": s.pc24,
            "checked": s.checked, "mismatches": s.mismatches, "unchecked": s.unchecked,
        });
    }
    // Host triangle sort: calls, those handed to the original, records sorted, and the
    // RS3_HLE_CHECK=1 comparison.
    if let Some(s) = hle::tri_sort_stats(m) {
        v["hle"]["tri_sort"] = serde_json::json!({
            "calls": s.calls, "original": s.original, "records": s.records,
            "checked": s.checked, "mismatches": s.mismatches,
        });
    }
    // Host octree walk (zero-extent line checks): line checks, those handed to the original
    // (directed rounding, a walk inside a walk), ShouldTrace calls and those on the host,
    // primitive checks, hits, and the RS3_HLE_CHECK=1 comparison.
    if let Some(s) = hle::octree_stats(m) {
        v["hle"]["octree"] = serde_json::json!({
            "calls": s.calls, "original": s.original,
            "should_trace": s.should_trace, "should_trace_host": s.should_trace_host,
            "prim_checks": s.prim_checks, "hits": s.hits,
            "checked": s.checked, "mismatches": s.mismatches,
        });
        // The ShouldTrace classes still called in the guest, as module+RVA, most calls first.
        let guest: Vec<_> = hle::octree_guest_should_trace(m)
            .into_iter()
            .take(8)
            .map(|(fun, n)| {
                let at = m
                    .modules()
                    .iter()
                    .find(|i| (i.base..i.base.wrapping_add(i.size)).contains(&fun))
                    .map_or(format!("{fun:#x}"), |i| format!("{}+{:#x}", i.name, fun - i.base));
                serde_json::json!({ "fn": at, "calls": n })
            })
            .collect();
        v["hle"]["octree"]["guest_should_trace"] = serde_json::json!(guest);
    }
    // Host math natives: per function, calls, those handed to the original (directed
    // rounding, a fault, overlapping boxes), calls under 24-bit precision, and the
    // RS3_HLE_CHECK=1 comparison.
    for (f, s) in hle::math_stats(m) {
        v["hle"]["math"][f.key()] = serde_json::json!({
            "calls": s.calls, "original": s.original, "pc24": s.pc24,
            "checked": s.checked, "mismatches": s.mismatches,
        });
    }
    // First-use verification per port: state (verifying, on, off), the calls matched so far,
    // those needed, and why a port is off. No `calls`/`checked` keys: those are compared between runs, and verification is once per install.
    if let Some(r) = hle::first_use_report(m) {
        v["hle_verify"] = r;
    }
    // Host entries from guest code per port: each port counts its calls where its entry thunk
    // runs (`calls`, which includes those handed back to the original), so entries are that
    // number. Octree counts walk entries only; its ShouldTrace calls come from inside the walk.
    if let Some(ports) = v["hle"].as_object() {
        let mut entries = serde_json::Map::new();
        for (k, p) in ports {
            if let Some(n) = p.get("calls").and_then(|c| c.as_u64()) {
                entries.insert(k.clone(), n.into());
            } else if let Some(fs) = p.as_object() {
                // A group of ports (math): one entry per function.
                for (f, q) in fs {
                    if let Some(n) = q.get("calls").and_then(|c| c.as_u64()) {
                        entries.insert(format!("{k}.{f}"), n.into());
                    }
                }
            }
        }
        v["hle"]["entries"] = entries.into();
    }
    // Reachable's crouch test: tests the fix had to put back (crouchtest.rs).
    v["crouch_test"] = serde_json::json!({ "restored": crouchtest::restored() });
    // The script loop limit set in Core.dll; null: 1.60's (runaway.rs).
    v["runaway_limit"] = runaway::limit(m).into();
    // Pawnless terrorist AIs CallVisibleTerrorist skipped instead of crashing (visible_terrorist.rs).
    v["visible_terrorist_skipped"] = visible_terrorist::skipped(m).into();
    let (changes, delivered) = interactions::stats();
    v["interactions"] = serde_json::json!({ "level_changes": changes, "notified": delivered, "scan_ms": interactions::scan_ms() });
    if let Some((ticks, held)) = aim::reticle_stats(m) {
        let (lock, locked_ticks) = aim::lock_stats(m).unwrap_or_default();
        v["aim"] = serde_json::json!({
            "reticle_ticks": ticks, "reticle_held": held,
            "hostile_lock": lock, "hostile_lock_ticks": locked_ticks,
        });
        if let Some((device, level)) = aim::level_stats(m) {
            v["aim"]["device"] = device.name().into();
            v["aim"]["level"] = level.map(|l| l.0).into();
            v["aim"]["own_level"] = level.map(|l| l.1).into();
        }
    }
    // The weapon-name fit: whether it runs, its draws, those drawn in 12pt, and too-wide
    // names left in 14pt because the 12pt font was missing.
    v["input"] = ers3::input_json(m);
    // The pad's own: its speed, the game's mouse speed (null: not known) and what takes it out.
    let game_speed = aim::game_speed_now();
    v["input"]["game_mouse_speed"] = game_speed.into();
    v["input"]["pad_factor"] = rs3_pad::mapper::slider_factor(game_speed).into();
    v["key_names_supplied"] = keynames::supplied(m).into();
    v["spark_timer_resets"] = sparks::resets(m).into();
    v["voice_banks_kept"] = voicebank::kept(m).into();
    // Actors whose stale render batches were emptied (staticbatch.rs).
    if let Some(b) = staticbatch::stats(m) {
        v["static_batch"] = serde_json::json!({ "mesh_swaps": b.mesh_swaps, "lost_materials": b.lost_materials, "collections": b.collections });
    }
    // Projector draw lists whose triangle count was too low (projlist.rs).
    if let Some(p) = projlist::stats(m) {
        v["projector_lists"] = serde_json::json!({ "drawn": p.drawn, "corrected": p.lists, "triangles": p.triangles });
    }
    v["hit_test"] = hitbatch::json(m);
    let host = win_api::window::host_size(m);
    let ns = nativesize::stats(m);
    v["display"] = nativesize::json(host, ns);
    v["display"]["vsync"] = d3d8::tuning::vsync().into();
    v["display"]["present_mode"] = d3d8::tuning::present_mode().into();
    if let Some(r) = shadowres::stats(m) {
        v["shadow"]["resolution"] = serde_json::json!({
            "size": r.size, "pairs": r.pairs, "materials": r.materials, "blurs": r.blurs,
        });
    }
    if let Some(o) = ownshadow::stats(m) {
        v["shadow"]["own"] = serde_json::json!({
            "frames": o.frames, "own_frames": o.own_frames, "own_queued_frames": o.own_queued_frames,
            "own_added": o.own_added, "light_updates": o.light_updates,
        });
    }
    if let Some(n) = bodykeep::kept(m) {
        v["bodies_kept"] = n.into();
    }
    if let Some(z) = zoomramp::stats(m) {
        v["zoom"] = serde_json::json!({
            "ramp": z.state, "rate": z.rate, "fov_angle": z.fov_angle, "desired_fov": z.desired_fov,
        });
    }
    if let Some((seen, listed)) = features {
        v["features"] = serde_json::json!({"seen": seen, "listed": listed});
    }
    let (missing, cleared) = reticle_watch::counters();
    v["hud"]["reticle_watch"] = serde_json::json!({"missing_episodes": missing, "guard_clears": cleared});
    let fit = hudfit::stats(m);
    let s = fit.unwrap_or_default();
    v["hud"]["fit_name"] = serde_json::json!({
        "on": fit.is_some(), "draws": s.draws, "swaps": s.swaps, "no_font": s.no_font,
    });
    // The widescreen reticle: whether it runs, the scale of its last draw, scaled draws and
    // offset rewrites.
    let ret = reticle::stats(m);
    let r = ret.unwrap_or_default();
    v["hud"]["widescreen_reticle"] = serde_json::json!({
        "on": ret.is_some(), "scale": r.scale, "draws": r.draws, "updates": r.updates, "holo_draws": r.holo_draws,
        "zoomed_tiles": r.zoomed_tiles, "collapsed": r.collapsed,
    });
    // The widescreen HUD: whether it runs, native HUD draws, tiles and texts moved.
    let wide = hudwide::stats(m);
    let w = wide.unwrap_or_default();
    v["hud"]["wide"] = serde_json::json!({
        "on": wide.is_some(), "huds": w.huds, "tiles": w.tiles, "texts": w.texts,
        "wraps": w.wraps, "refits": w.refits, "forced": w.forced, "engine_texts": w.engine_texts,
        "sharp_draws": w.sharp_draws, "splits": w.splits,
        "widened": w.widened, "rose_tiles": w.rose_tiles, "rose_texts": w.rose_texts, "overlays": w.overlays,
        "menu_scale": hudwide::menu_scale(m), "menu_fill": hudwide::menu_fill(m), "menu_frames": w.menu_frames, "menu_draws": w.menu_draws,
    });
    // CenterOptics: whether it runs, overlay tiles drawn with the corrected source rect, and
    // night-vision frames drawn with the half-pixel shift.
    let optics = center_optics::stats(m);
    let o = optics.unwrap_or_default();
    v["hud"]["center_optics"] = serde_json::json!({
        "on": optics.is_some(), "tiles": o.tiles, "cones": o.cones, "strips": o.strips,
    });
    if let Some(f) = fov::stats(m) {
        v["fov"] = serde_json::json!({
            "setting": f.target,
            "auto": f.auto,
            "vanilla": f.vanilla,
            "of_mod": f.of_mod,
            "view": f.view,
            "patches": f.patches,
            "weapon_draws": f.weapon_draws,
        });
    }
    v
}

/// The guest's registers and the top of its stack at the end of the run, each dword that points
/// into a module as `module+rva` (a call into a bad pointer leaves its return address on top),
/// and the interactions the last level change was delivered to.
fn cpu_section(m: &mut Machine) -> String {
    // A fault the run ended on has the registers at the fault; otherwise the machine's own.
    let (eip, gpr) = m.last_fault().map_or((m.cpu().eip, m.cpu().gpr), |f| (f.eip, f.gpr));
    let reflect = devenv::guest_reflect::Reflect::probe(m).ok();
    let mut objects = String::new();
    if let Some(r) = &reflect {
        // Registers and the first stack words that are objects: class, name, flags (a destroyed
        // object's vtable is `UObject`'s, in Core.dll).
        let mut words: Vec<u32> = gpr.to_vec();
        words.extend((0..8u32).filter_map(|i| m.mem().read_u32(gpr[4].wrapping_add(4 * i)).ok()));
        for v in words {
            if v < 0x10000 || m.modules().iter().any(|i| v >= i.base && v < i.base.saturating_add(i.size)) {
                continue;
            }
            if let (Some(class), Some(name)) = (r.class_name(m, v), r.object_name(m, v)) {
                let vt = m.mem().read_u32(v).unwrap_or(0);
                objects.push_str(&format!("{v:08x} {class} {name} flags {:#x} vtable {vt:08x}\n", r.flags(m, v).unwrap_or(0)));
            }
        }
    }
    let at = |v: u32| {
        m.modules()
            .iter()
            .find(|i| v >= i.base && v < i.base.saturating_add(i.size))
            .map_or(String::new(), |i| format!(" {}+{:#x}", i.name, v - i.base))
    };
    let mut s = format!("\n== cpu at the end ==\neip {:08x}{}\n", eip, at(eip));
    for (n, r) in ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"].iter().zip(gpr) {
        s.push_str(&format!("{n} {r:08x}{}\n", at(r)));
    }
    // Registers that point into a guest heap: the block, its capacity and requested size, or
    // freed heap memory (a use after free reads it).
    // A live block's first 0x80 bytes are shown once.
    let mut dumped: Vec<u32> = Vec::new();
    for (n, r) in ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"].iter().zip(gpr) {
        if let Some(b) = win_api::heap::block_at(m, r) {
            let what = if b.live { format!("live block, requested {:#x}", b.req) } else { "freed heap memory".into() };
            s.push_str(&format!("{n} in heap {:08x}: block {:08x}+{:#x}, capacity {:#x}, {what}\n", b.heap, b.base, r - b.base, b.cap));
            if b.live && !dumped.contains(&b.base) {
                dumped.push(b.base);
                for row in (0..b.req.min(0x80)).step_by(16) {
                    let words: Vec<String> = (0..4)
                        .filter(|w| row + 4 * w < b.req)
                        .map(|w| m.mem().read_u32(b.base + row + 4 * w).map_or("????????".into(), |v| format!("{v:08x}")))
                        .collect();
                    s.push_str(&format!("  {:08x}: {}\n", b.base + row, words.join(" ")));
                }
            }
        }
    }
    s.push_str("stack:\n");
    for i in 0..48u32 {
        let a = gpr[4].wrapping_add(4 * i);
        if let Ok(v) = m.mem().read_u32(a) {
            s.push_str(&format!("  esp+{:02x} {v:08x}{}\n", 4 * i, at(v)));
        }
    }
    s.push_str(&format!("objects among them:\n{objects}"));
    s.push_str(&format!("\n== interactions told of the last level change ==\n{}\n", interactions::last_delivery().join("\n")));
    s
}

/// Writes the session's `crash.txt` (and `crash.png`, the last frame, when there is one).
fn write_crash(
    m: &mut Machine,
    cfg: &PlayConfig,
    s: &devenv::Session,
    error: &str,
    calls: &[(String, u64)],
    frame: u64,
) -> PathBuf {
    let config = format!(
        "backend {:?}, renderer {:?}, audio {}, window {:?}, pad {:?}, frames {:?}, args {:?}\ngraphics {}",
        cfg.backend, cfg.renderer, cfg.audio, cfg.window_size, cfg.pad, cfg.max_frames, cfg.args, gpu_json(cfg)
    );
    let mut text = devenv::crash::report(
        error,
        &m.recent_blocks(),
        &win_api::thread_report(m),
        calls,
        &dsound::stats(m),
        &game_log_live(m, &cfg.overlay_dir).unwrap_or_default(),
        &config,
        &cfg.build,
    );
    if let Some(f) = m.last_fault() {
        let mem = m.mem();
        text.push_str(&devenv::crash::fault_section(f.eip, f.addr, f.write, &f.gpr, |a| {
            mem.read_u32(a).ok()
        }));
        text.push_str(devenv::crash::fault_regs_note(m.fast_regs()).unwrap_or_default());
    }
    if let Some(c) = m.native_last_context() {
        let mem = m.mem();
        text.push_str(&devenv::crash::native_context_section(c.signal, c.eip, c.eflags, &c.gpr, |a| {
            mem.read_u32(a).ok()
        }));
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if m.exec_mode() == x86_jit::native::ExecMode::Native {
        let modules: Vec<(&str, u32, u32)> =
            m.modules().iter().map(|i| (i.name.as_str(), i.base, i.size)).collect();
        text.push_str(&devenv::crash::native_run_section(
            &format!("Windows {}", devenv::native_marker::windows_build()),
            x86_jit::native::fs_repairs(),
            &modules,
        ));
    }
    // The script VM's frames and the objects the registers hold at the fault (a crash in a
    // script then names its function, bytecode position and objects).
    if let Some(f) = m.last_fault()
        && let Some(r) = devenv::guest_reflect::Reflect::new(m)
    {
        let core = m.module_handle(Some("core.dll"));
        let vtables: Vec<u32> = ["??_7FFrame@@6B@", "??_7FStateFrame@@6B@"]
            .iter()
            .filter_map(|s| core.and_then(|c| m.get_proc_address(c, s)))
            .collect();
        if !vtables.is_empty() {
            let names = std::cell::RefCell::new(std::collections::HashMap::new());
            let mm = std::cell::RefCell::new(&mut *m);
            let section = devenv::crash::script_stack_section(
                f.gpr[4],
                &vtables,
                |a| mm.borrow().mem().read_u32(a).ok(),
                |o| {
                    names
                        .borrow_mut()
                        .entry(o)
                        .or_insert_with(|| r.describe(&mut mm.borrow_mut(), o))
                        .clone()
                },
            );
            text.push_str(&section);
        }
        const REGS: [&str; 8] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
        let mut objs = String::new();
        for (n, &v) in REGS.iter().zip(&f.gpr) {
            if let Some(d) = r.describe(m, v) {
                objs.push_str(&format!("{n} {v:08x} {d}\n"));
            }
        }
        text.push_str(&format!("\n== objects in registers ==\n{}", if objs.is_empty() { "(none)\n".into() } else { objs }));
    }
    let cpu = cpu_section(m);
    text.push_str(&cpu);
    // Imports nothing implements: a crash near one of them is probably that call.
    let unresolved: Vec<String> = m
        .unresolved_imports()
        .iter()
        .map(|u| format!("{} imports {}!{}", u.module, u.dll, u.name))
        .collect();
    if !unresolved.is_empty() {
        text.push_str(&format!(
            "\n== unresolved imports ==\n{}\n",
            unresolved.join("\n")
        ));
    }
    // Players send it in.
    s.write_anyway("crash.txt", launcher::log::without_names(&text).as_bytes());
    // Input delivered since the loop's last flush (the frame that crashed).
    let mut rec = devenv::InputRecorder::new(Some(s));
    for e in win_api::window::take_input_log(m) {
        if let Some(line) = script::format_event(frame, &e) {
            rec.push(&line);
        }
    }
    rec.flush();
    s.event("crash", serde_json::json!({"error": error}));
    // Last: a renderer that is broken panics here.
    if let Some(img) = d3d8::read_back(m) {
        let _ = save_png(&s.path("crash.png"), &img);
    }
    s.path("crash.txt")
}

/// How often the F10 overlay's text is redrawn.
const OVERLAY_EVERY: std::time::Duration = std::time::Duration::from_millis(250);
/// Sessions kept in the player's data folder.
pub const SESSIONS_KEPT: usize = 20;

/// Ends the run's log tap when `run` returns, by any path.
struct LogTapGuard;

impl Drop for LogTapGuard {
    fn drop(&mut self) {
        devenv::logtap::uninstall();
    }
}

/// The first steps in the overlay. Its place is checked before anything is written there: one that overlaps the game
/// folder is refused.
fn open_overlay(cfg: &PlayConfig, session: Option<&devenv::Session>) -> Result<(), ExecError> {
    win_api::run::check_overlay(&cfg.game_dir, &cfg.overlay_dir).map_err(ExecError::Host)?;
    ini_seed::note_old_console(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .map_err(|e| ExecError::Host(format!("overlay ini: {e}")))?;
    if let Some(s) = session {
        // What the game starts from, before anything below seeds it: a replay puts it back.
        let _ = devenv::replay::snapshot_overlay(&cfg.overlay_dir, &s.path(devenv::replay::START_OVERLAY));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)] // the run's outputs, as `play` collects them
fn run(
    m: &mut Machine,
    cfg: &PlayConfig,
    session: Option<&devenv::Session>,
    frames: &mut u64,
    screenshots: &mut Vec<(u64, Image)>,
    times: &mut (std::time::Duration, std::time::Duration),
    windows: &mut Vec<String>,
    test_out: &mut Option<testrun::drive::TestRunOutcome>,
    reached_menu: &mut bool,
    feature_log: &mut Option<Recorder>,
) -> Result<u32, ExecError> {
    let started = Instant::now();
    open_overlay(cfg, session)?;
    ini_seed::log_seeded(
        &ini_seed::seed_overlay_ini(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
            .map_err(|e| ExecError::Host(format!("overlay ini: {e}")))?,
    );
    if let Some(backup) = ini_seed::retire_twi_console(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .map_err(|e| ExecError::Host(format!("overlay ini: {e}")))?
    {
        eprintln!(
            "[ini] the overlay's RavenShield.ini named Twi's console; the smart-target layer has its own squad commands, so PlayerConsole is the game's own now (old copy: {})",
            backup.display()
        );
    }
    if ini_seed::restore_twi_console(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .map_err(|e| ExecError::Host(format!("overlay ini: {e}")))?
    {
        eprintln!("[ini] the smart-target layer is off: PlayerConsole is Twi's again");
    }
    seed_start_mod(cfg)?;
    follow_pack_squad_ai(cfg)?;
    seed_smart_target(cfg)?;
    seed_dynamic_ops(cfg)?;
    seed_tango_ai(cfg)?;
    seed_ect_fix(cfg)?;
    note_pack_squad_ai(cfg)?;
    // `--map`: the plan goes into the overlay before boot (the game reads it at the start).
    let mut map_chain: std::collections::VecDeque<mapstart::Chain> = cfg.map_chain.iter().cloned().collect();
    let mut map_start = match &cfg.map_start {
        Some(step) => {
            let roots: Vec<PathBuf> = std::iter::once(cfg.overlay_dir.clone())
                .chain(cfg.layers.iter().rev().cloned())
                .chain(std::iter::once(cfg.game_dir.clone()))
                .collect();
            let prep = mapstart::prepare(step, &roots, &cfg.overlay_dir)
                .map_err(|e| ExecError::Host(format!("map {}: {e}", step.map)))?;
            eprintln!("[map] {} as {} from the main menu", prep.map, prep.game_class);
            Some(mapstart::MapStart::new(step, prep))
        }
        None => None,
    };
    let keys_done = seed_keys(cfg);
    let keys_json = keys_done.json(&cfg.keys);
    if let Some(s) = session {
        s.event("keys", keys_json.clone());
        // The keys of this start, over the copy from before: a replay changes none.
        let _ = devenv::replay::snapshot_keys(&cfg.overlay_dir, &s.path(devenv::replay::START_OVERLAY));
    }
    // SDL starts here, before the game, the renderer and the sound, and stays until the end.
    let pads = pad::Reader::start(cfg.pad, cfg.pad_device);
    let system = win_api::run::system_dir(&cfg.game_dir);
    let source = DirSource::new(&system);
    let ucc = source
        .bytes("UCC.exe")
        .ok_or_else(|| ExecError::Host(format!("UCC.exe not found in {}", system.display())))?;

    let mut args = cfg.args.clone();
    if !cfg.audio {
        args.push("-nosound".into());
    }
    let mut pc = win_api::ProcessConfig::new(&cfg.game_dir, &cfg.overlay_dir);
    pc.layers = cfg.layers.clone();
    let pc_exe = format!(r"{}\System\RavenShield.exe", win_api::GUEST_ROOT);
    pc.exe_path = pc_exe.clone();
    pc.args = args.clone();
    pc.skip_movies = cfg.skip_movies;
    pc.skip_startup_movies = cfg.skip_startup_movies;
    pc.hidden_game_paths = cfg.hidden_game_paths.clone();
    pc.game_first = original_hud::game_first(cfg.original_hud, &cfg.game_dir);
    // The game's log is scanned from its first line: the tap sees every `*.log` write.
    devenv::logtap::install();
    let _tap = LogTapGuard;
    win_api::install(m, pc);
    if let Some(log) = feature_log.as_mut() {
        log.start(m, &cfg.layers, &cfg.overlay_dir);
    }
    // Host ports turn on after their first calls matched the original; the ports verified on
    // this machine are kept in the player's cache (`RS3_HLE_VERIFIED=<file>` names another
    // store; without a data folder, this run only).
    let verified = hle_verified_store(
        std::env::var_os("RS3_HLE_VERIFIED").as_deref(),
        cfg.data_dir.as_deref(),
        m.exec_mode() == x86_jit::ExecMode::Native,
    );
    m.set_ext(hle::FirstUse::new(hle::VERIFY_CALLS, verified));
    let headless_run = matches!(cfg.backend, Backend::Headless(..));
    let window_keys = cfg.keys.of_window();
    let host_keys = keys::start::for_window(&window_keys);
    let backend: Box<dyn win_api::window::WindowBackend> = match cfg.backend {
        Backend::Headless(w, h) => Box::new(win_api::window::HeadlessBackend::new(w, h)),
        Backend::Winit => Box::new(
            win_api::window::WinitBackend::with_options(
                cfg.window_size,
                cfg.settings.display_mode == settings::DisplayMode::Windowed,
                match cfg.settings.render_size {
                    settings::RenderSize::Size(w, h) => win_api::window::Picture::Size(w, h),
                    settings::RenderSize::Native => win_api::window::Picture::Screen,
                    settings::RenderSize::Game => win_api::window::Picture::Game,
                },
                host_keys,
            )
                .map_err(ExecError::Host)?,
        ),
    };
    win_api::install_window(m, backend);
    win_api::window::set_window_keys(m, host_keys);
    let asked = cfg.desktop.or_else(|| {
        let v = std::env::var("RS3_DESKTOP").ok()?;
        let (w, h) = v.split_once(['x', 'X'])?;
        Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
    });
    if let Some(d) = asked.filter(|d| d.0 >= 640 && d.1 >= 480) {
        win_api::window::set_desktop(m, d);
    }
    // The start read logs its own `[display]` line; the telemetry event is sent here.
    display_event(m, session);
    if session.is_some() {
        win_api::window::set_input_log(m, true);
    }
    let renderer: Box<dyn d3d8::Renderer> = match cfg.renderer {
        RendererKind::Null => Box::new(d3d8::NullRenderer::new().0),
        RendererKind::Wgpu => {
            let (w, h) = win_api::window::client_size(m);
            let backends = cfg.gpu_backends.as_deref().unwrap_or("");
            let mut gpu =
                d3d8::WgpuRenderer::new_offscreen_on(w, h, backends).map_err(ExecError::Host)?;
            // RS3_PIPELINES=0: none are remembered or built ahead.
            if let Some(d) = cfg.data_dir.as_deref().filter(|_| std::env::var("RS3_PIPELINES").as_deref() != Ok("0")) {
                gpu.remember_pipelines(d.join("cache").join("pipelines.bin"));
            }
            // The renderer runs on its own thread (as DXVK does); RS3_RENDER_THREAD=0 keeps it
            // on the game thread.
            if std::env::var("RS3_RENDER_THREAD").as_deref() == Ok("0") {
                Box::new(gpu)
            } else {
                Box::new(d3d8::ThreadedRenderer::new(gpu))
            }
        }
    };
    // Per-call host timings only for `--stats` (they cost a clock read pair per call).
    m.set_call_timing(cfg.stats);
    d3d8::install(m, renderer, cfg.d3d_trace.clone());
    // With a window and sound, the audio device mixes on its own thread and clock (a slow
    // game frame can't starve it). Otherwise (headless, no device) mixing is per frame.
    let engine = dsound::engine::Engine::new();
    let device = match cfg.backend {
        Backend::Winit if cfg.audio => match dsound::CpalOutput::open(engine.clone()) {
            Ok(d) => Some(d),
            Err(e) => {
                eprintln!("[rs3] {e}: running silent");
                None
            }
        },
        _ => None,
    };
    if let Some(path) = &cfg.record_audio {
        let wav = dsound::WavFile::create(path)
            .map_err(|e| ExecError::Host(format!("{}: {e}", path.display())))?;
        engine.set_tap(Some(wav));
    }
    let fixed_dt = std::env::var("RS3_FIXED_FPS").ok().and_then(|v| fixed_dt_from(&v));
    // A fixed frame delta also fixes the guest's clock: virtual time, advanced by the delta each
    // frame, so waits, timers and clock reads do not depend on the host's speed. Back to the
    // host's clock when this function returns.
    struct VirtualClock(bool);
    impl Drop for VirtualClock {
        fn drop(&mut self) {
            if self.0 {
                x86_jit::set_virtual_clock_cap(None);
                win_api::clock::set_virtual(None);
            }
        }
    }
    let _virtual_clock = VirtualClock(fixed_dt.is_some());
    // Frame k's base is the clock when the frame loop started (the init phase, sleep jumps
    // included, is not measured against the deltas) plus the deltas through frame k.
    let mut virtual_epoch: Option<u64> = None;
    let mut virtual_sum_ns = 0u64;
    // RS3_DEBUG_EXTRA_CLOCK_READS=<n>: a test knob. Each frame starts with n extra guest-style clock
    // reads (they advance a virtual clock as the guest's own do), to show a run's work does
    // not depend on how many clock reads it makes.
    let extra_clock_reads: u64 = std::env::var("RS3_DEBUG_EXTRA_CLOCK_READS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if fixed_dt.is_some() {
        win_api::clock::set_virtual(Some(0));
    }
    let audio_stepped = stepped_audio(device.is_some(), fixed_dt);
    if device.is_some() {
        dsound::install_realtime(m, engine.clone());
    } else {
        dsound::install_engine(m, Box::new(dsound::NullSink::default()), engine.clone());
        if audio_stepped {
            dsound::freeze_clock(m);
        }
    }
    // A map load is one long main-thread call that never returns to the frame loop: without this
    // the music stream thread gets no turn in it and the music stops. Every ~1000 hosted calls,
    // once the main thread has gone 30 ms without a turn, audio is mixed up to now and the other
    // guest threads run (both execution modes). `RS3_STALL_SLICE=0` turns it off.
    if std::env::var("RS3_STALL_SLICE").as_deref() != Ok("0") {
        win_api::enable_stall_slicing(m, Some(dsound::pump_now));
    }
    // The EAX 3 reverb is offered unless `eax = false` (the game's own box still decides).
    dsound::set_eax_offered(m, cfg.settings.eax);
    media::install_media_stubs(m);
    let source = media::LayeredSource::new(
        Box::new(source),
        &cfg.game_dir,
        &cfg.layers,
        &cfg.overlay_dir,
    )
    .with_hidden_game(cfg.hidden_game_paths.clone());
    m.set_module_source(Box::new(HidingSource::new(Box::new(source), media::HIDDEN)));
    let budget = std::env::var("RS3_BLOCK_BUDGET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(u64::MAX);
    if m.exec_mode() == x86_jit::ExecMode::Native {
        // The block budget's native counterpart: a CPU-time watchdog per outermost guest call
        // (RS3_NATIVE_WATCHDOG=<seconds>; a block budget asks for one of 60 s).
        let secs = std::env::var("RS3_NATIVE_WATCHDOG")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|s| s.is_finite() && *s > 0.0)
            .or((budget != u64::MAX).then_some(60.0));
        if let Some(s) = secs {
            m.set_native_watchdog(Some(std::time::Duration::from_secs_f64(s)))?;
            eprintln!("[rs3] native watchdog: {s} s of CPU per guest call");
        }
    }
    m.set_budget(budget);

    // As `GetCommandLineW()`: the quoted exe path first (`appInit` skips it), then the args.
    let cmdline = std::iter::once(format!("\"{}\"", pc_exe))
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    let fixed_seed = start_seed(cfg.replay_seed, std::env::var("RS3_SEED").ok().as_deref());
    let game = guarded(m, |m| winmain::boot(m, &ucc, &cmdline, fixed_seed))?;
    times.0 = started.elapsed();
    if let Some(s) = session
        && let Some(seed) = game.seed_hook.and_then(|h| h.first_seed(m))
    {
        s.write_atomic(devenv::replay::SEED, format!("{seed}\n").as_bytes());
        eprintln!("[rs3] random seed {seed}{}", if cfg.replay_seed.is_some() { " (replayed)" } else if fixed_seed.is_some() { " (RS3_SEED)" } else { "" });
    }
    let layout = pad_layout(cfg);
    let wheel_labels = devenv::wheel::Labels::of(&layout);
    let mut wheel_shown: Option<rs3_pad::mapper::WheelView> = None;
    let pad_look = cfg.settings.pad_look_sensitivity() as f32;
    let mut scripted = match cfg.pad_script.clone().or_else(|| std::env::var_os("RS3_PAD_SCRIPT").map(PathBuf::from)) {
        Some(p) => match pad::ScriptedDriver::load(&p, layout.clone(), cfg.pad_aim_assist, pad_look) {
            Ok(d) => Some(d),
            Err(e) => return Err(ExecError::Host(format!("pad script: {e}"))),
        },
        None => None,
    };
    let mut pad = pad::PadDriver::start(
        pads,
        cfg.pad_gyro,
        layout,
        cfg.settings.rose_mode,
        cfg.pad_aim_assist,
        pad_look,
    );
    aim::set_levels(m, aim::Levels { pad: cfg.pad_aim_assist, mouse: cfg.settings.mouse_aim_snap });
    let mut aim_device = aimdevice::AimDevice::default();
    let mut last = Instant::now();
    let mut frame_log = devenv::frames::FrameLog::new(std::time::Duration::from_secs(10));
    // `fps_limit = auto`: the monitor's refresh rate less 3 (EnhancedRS3's -1).
    let mut refresh = win_api::window::monitor_refresh_millihz(m);
    let (mut fps_limit, fps_warning) = cfg.settings.resolve_fps_limit(refresh);
    if let Some(w) = fps_warning {
        eprintln!("settings: {w}");
    } else if cfg.settings.fps_limit_auto {
        eprintln!("settings: fps_limit auto: {fps_limit} fps (refresh {:?} mHz)", refresh);
    }
    let mut limiter = devenv::limiter::FrameLimiter::new(fps_limit);
    // The window is there by now, so this is the card that draws in it.
    let gpu = gpu_json(cfg);
    if let Some(s) = session {
        s.event("gpu", gpu.clone());
    }
    // A TEST RUN has its own card in that place.
    let software = (gpu["software"] == true).then(d3d8::software_notice);
    let texts: Vec<String> = software.into_iter().chain(cfg.notice.clone()).chain(keys_done.message()).collect();
    let mut notice = (!texts.is_empty() && cfg.test_run.is_none()).then(|| {
        let img = devenv::overlay::notice(&texts.join(" "), win_api::window::host_size(m));
        d3d8::set_card(m, Some(&img), devenv::overlay::NOTICE_AT, devenv::overlay::NOTICE_AT);
        Instant::now()
    });
    let second = std::time::Duration::from_secs(1);
    let mut last_live: Option<Instant> = None;
    // What the once-a-second telemetry costs, part by part (`live.json` `telemetry_ms`).
    let mut cost = devenv::cost::Cost::default();
    let mut slow_frames = devenv::hitch::SlowFrames::default();
    // The game's log (scanned as it is written, from `play`'s start); the last second's counts.
    let mut log_last = devenv::logtap::LogSecond::default();
    let mut last_slow_class: Option<String> = None;
    let host = devenv::hostmem::HostThread::default();
    // Reads those counters and writes `live.json`, off the game's thread.
    let background = devenv::Background::default();
    // The CE observer's helmet camera, without the operator's own helmet in it (`obscam`).
    let mut helmet_cam: Option<obscam::HelmetCam> = None;
    // Pawns alive by side (`pawns` event and `live.json`, once a second while a level has any).
    let mut pawn_count: Option<devenv::pawn_count::PawnCount> = None;
    let mut pawns_last: Option<devenv::pawn_count::Counts> = None;
    let mut object_watch: Option<devenv::objects::ObjectWatch> = None;
    // `RS3_FRAME_TRACE=<file>`: one JSON line per frame with its time and hitch counters
    // (benchmarks; the session's events keep only one slow frame a second).
    let mut frame_trace = std::env::var_os("RS3_FRAME_TRACE")
        .and_then(|p| std::fs::File::create(p).ok())
        .map(std::io::LineWriter::new);
    let mut jitlist = devenv::jitlist::JitList::open(
        cfg.data_dir.as_deref(),
        &cfg.layers,
        cfg.start_mod.as_deref(),
        m.exec_mode(),
    );
    let mut gaps = 0;
    let mut marks = 0u32;
    let mut mark_wanted = false;
    // RS3_HLE_SORT_FLIP=<frame>,...: after each listed frame the host triangle sort switches
    // off or on again, so one run can show the same paused scene both ways (pixel comparisons).
    let sort_flips: Vec<u64> = std::env::var("RS3_HLE_SORT_FLIP")
        .unwrap_or_default()
        .split(',')
        .filter_map(|f| f.trim().parse().ok())
        .collect();
    let mut sort_on = true;
    let mut debounce = devenv::mark::Debounce::new(std::time::Duration::from_millis(500));
    let mut overlay_on = false;
    let mut last_overlay: Option<Instant> = None;
    let mut fps_counter = devenv::fps_counter::FpsCounter::new(cfg.settings.fps_counter);
    let mut input = devenv::InputRecorder::new(session);
    if input.is_on() {
        let (w, h) = win_api::window::host_size(m);
        input.push("# Recorded input: rs3 play --script <this file> replays it.");
        input.push(&format!("# window {w}x{h}"));
        if let Some(s) = session {
            let manifest = devenv::replay::Manifest {
                original_hud: cfg.original_hud,
                window_keys: Some(keys::start::window_names(&window_keys)),
                ..devenv::replay::Manifest::new(
                    &cfg.layers,
                    cfg.start_mod.as_deref(),
                    &cfg.args,
                    Some((w, h)),
                    &cfg.build,
                )
            };
            if let Ok(json) = serde_json::to_string_pretty(&manifest) {
                s.write_atomic(devenv::replay::MANIFEST, json.as_bytes());
            }
        }
    }
    // Every frame's delta, so a replay hands the engine the same ones (its menus and physics
    // run on them, not on the clock).
    let mut dt_log = devenv::InputRecorder::named(session, devenv::replay::DT);
    let mut wall_saved = session.is_none();
    // RS3_SAMPLE=<frame>: sample this thread's CPU from that frame on (`samples.txt`).
    let mut reticle_tried = false;
    // A profile's mod starts through OpenRVS from the Options page; the game then ends on Options.
    let mut menu_return = cfg
        .start_mod
        .as_deref()
        .filter(|k| !k.eq_ignore_ascii_case("RavenShield"))
        .map(modstate::MenuReturn::new);
    let mut mod_seen: Option<String> = None;
    // RS3_PAWN_TRACE=<file>[@<every>]: every pawn's location, physics and base (movement bugs).
    let mut pawn_trace = devenv::pawntrace::PawnTrace::from_env();
    // RS3_ROSE_SIGNAL=1: log changes of the smart-target mod's rose-open mask (a check of the
    // read the pad uses, see `modstate::find_rose_signal`).
    let rose_debug = std::env::var_os("RS3_ROSE_SIGNAL").is_some();
    let mut rose_addr: Option<modstate::RoseSignal> = None;
    let mut rose_scan = modstate::RoseScan::default();
    let mut rose_reader = None;
    let rose_clock = Instant::now();
    let mut rose_mask = 0u32;
    let mut observing_seen = false;
    // The menu signal (viewport `bShowWindowsMouse`): read each frame when a pad or a session
    // wants it, published for the pad's menu mode and logged (`menu_probe`, `menu_mode`).
    // The menu frame cap (`menu_fps_limit`), off for scripted runs so their menus don't slow.
    let (uncapped, settings) = (scripted.is_some(), cfg.settings);
    let menu_cap_at = move |refresh| if uncapped { 0 } else { settings.resolve_menu_fps_limit(refresh) };
    let mut menu_cap = menu_cap_at(refresh);
    eprintln!("settings: the menus are drawn at up to {menu_cap} fps (0: no limit; monitor: {refresh:?} mHz)");
    let mut cap_now = fps_limit;
    // The look and menu-cursor multipliers (`look_sensitivity`, `cursor_sensitivity`).
    ers3::install_input(m, cfg.settings.look_sensitivity(), cfg.settings.cursor_sensitivity());
    match media::guard_bink_summary(m) {
        Ok(true) => {}
        Ok(false) => eprintln!("[bink] not the Bink we know: closing a video can stop the game on a fast disk"),
        Err(e) => eprintln!("[bink] {e}"),
    }
    // The zoom ramp at `zoom_rate` degrees a second (`zoom_ramp`); its FOV telemetry either way.
    zoomramp::install(m, cfg.settings.zoom_ramp, cfg.settings.zoom_rate as f32);
    let mut zoom_error_seen = false;
    // Room-aware echo (`eax_rooms`): a sound in another sound zone than the listener echoes less.
    if cfg.settings.eax
        && cfg.settings.eax_rooms
        && let Err(why) = soundzones::install(m, game.engine_obj)
    {
        eprintln!("[eax] room-aware echo is off: {why}");
        if let Some(s) = session {
            s.event(
                "warn",
                serde_json::json!({"frame": 0, "what": "eax_rooms", "error": why}),
            );
        }
    }
    // The player's own shadow: watched always (telemetry), queued with `own_shadow`.
    let mut own_shadow_tried = false;
    // `render_size` as `native` or a size: a mission is rendered at the host window's size, or at that one.
    let render_at = nativesize::RenderAt::from_settings(
        cfg.settings.render_size,
        cfg.settings.display_mode,
        cfg.window_size.filter(|_| headless_run),
    );
    let mut native_tried = render_at.is_none();
    let mut videos_tried = false;
    // "Mouse Button 4/5" in the key-binding menu (EnhancedRS3's Localization).
    let mut key_names_tried = false;
    // The wall-hit spark timer reset on every map load (EnhancedRS3's SparkThrottle).
    let mut sparks_tried = false;
    let mut voice_bank_tried = false;
    let mut static_batch_tried = false;
    let mut projector_list_tried = false;
    let mut body_keep_tried = false;
    // Pawn shadow size (`shadow_resolution`; nothing at the stock 128).
    let mut shadow_res_tried = cfg.settings.shadow_resolution <= 128;
    // A TEST RUN (`rs3 testrun`): the runner, its card and its keys. None of it exists otherwise.
    let mut test_drive = cfg.test_run.as_ref().map(|t| {
        let roots: Vec<PathBuf> = std::iter::once(cfg.overlay_dir.clone())
            .chain(cfg.layers.iter().rev().cloned())
            .chain(std::iter::once(cfg.game_dir.clone()))
            .collect();
        testrun::drive::Driver::new(
            t,
            testrun::drive::Ctx { data: cfg.data_dir.clone(), build: cfg.build.clone(), roots, overlay: cfg.overlay_dir.clone() },
        )
    });
    let mut test_mark = false;
    let sensitivity = cfg.settings.look_sensitivity_milli != 1000 || cfg.settings.cursor_sensitivity_milli != 1000;
    let menu_wanted = test_drive.is_some()
        || menu_cap != 0
        || sensitivity
        || cfg.pad != PadMode::Off
        || scripted.is_some()
        || session.is_some()
        || smarttarget::enabled(&cfg.layers)
        || std::env::var_os("RS3_MENU_SIGNAL").is_some();
    let menu_print = std::env::var_os("RS3_MENU_SIGNAL").is_some();
    let mut menu_probe = modstate::MenuProbe::default();
    let mut menu_debounce = modstate::MenuDebounce::default();
    let mut menu_seen: Option<bool> = None;
    let mut menu_raw_seen: Option<(Option<bool>, Option<bool>)> = None;
    // A scripted pad (tests, `RS3_PAD_SCRIPT`) needs the mask too: its menu mode follows the pages' bit.
    let rose_wanted = (cfg.pad != PadMode::Off || scripted.is_some()) && smarttarget::enabled(&cfg.layers);
    let mut copy_tried = false;
    let mut box_tried = false;
    let mut math_tried = false;
    let mut fov_draw_tried = false;
    let mut crouch_test_tried = std::env::var("RS3_CROUCH_TEST_FIX").as_deref() == Ok("0");
    let mut interactions_tried = false;
    let mut pick_adjust_tried = std::env::var("RS3_PICK_ADJUST_FIX").as_deref() == Ok("0");
    // The weapon-name fit: off by the setting, or tried once R6Game.dll is loaded.
    let mut hud_fit_tried = !cfg.settings.hud_fit_weapon_name;
    let mut hud_wide_tried = !cfg.settings.widescreen_hud;
    // The widescreen reticle: off by the setting, or tried once R6Weapons.dll is loaded.
    let mut reticle_scale_tried = !cfg.settings.reticle_scales() && cfg.settings.hide_crosshair_zoomed == 0;
    // CenterOptics: off by the setting, or tried once Engine.dll and D3DDrv.dll are loaded.
    // The optic hooks serve CenterOptics and the widescreen HUD's round night-vision cone.
    let optics_mode = center_optics::Mode { center: cfg.settings.center_optics, confine: cfg.settings.widescreen_hud };
    let mut center_optics_tried = !(optics_mode.center || optics_mode.confine);
    fov::init(m, cfg.settings.fov_for(&cfg.overlay_dir, &cfg.layers, &cfg.game_dir, &cfg.hidden_game_paths));
    // The script watcher (`RS3_WATCH`, or `watch <spec>` in the control file): off unless asked.
    let mut watch = cfg.watch.as_deref().and_then(|spec| watch_from(spec, session, 0));
    // Tango AI's controller default reaches the terrorist subclasses (see `class_default_fix`):
    // only for a profile that ships Tango, and not with `RS3_TANGO_PROPAGATE=0`.
    let mut tango_fix = (std::env::var("RS3_TANGO_PROPAGATE").as_deref() != Ok("0")
        && cfg.layers.iter().any(|l| ini_in(l, "TangoAI.ini").is_some()))
    .then(|| {
        let files: Vec<String> =
            cfg.layers.iter().filter_map(|l| std::fs::read_to_string(l.join(class_default_fix::KEEP_FILE)).ok()).collect();
        let keep = class_default_fix::keep_list(std::env::var("RS3_TANGO_KEEP").ok().as_deref(), &files);
        if !keep.is_empty() {
            eprintln!("launch: Tango controller propagation skips {keep:?}");
        }
        class_default_fix::DefaultPropagation::new("R6Terrorist", "ControllerClass").with_keep(keep)
    });
    // Weapon attachments the gear menus must not offer (see `gadget_hide`): the profile's list,
    // or `RS3_HIDE_GADGETS` (comma separated; empty turns it off).
    let mut gadget_hide = {
        let names = gadget_hide::names(&cfg.hidden_gadgets, std::env::var("RS3_HIDE_GADGETS").ok().as_deref());
        if !names.is_empty() {
            eprintln!("launch: hiding gadget descriptions {names:?} from the gear lists");
        }
        (!names.is_empty()).then(|| gadget_hide::GadgetHide::new(names))
    };
    // The engine's own stats (`RS3_STATS=1`, or `stats on` in the control file): off unless
    // asked. The reader is made once `Engine.dll` is loaded.
    let mut stats_on = cfg.engine_stats;
    let mut engine_stats: Option<devenv::engine_stats::EngineStats> = None;
    let mut stats_second = devenv::engine_stats::Second::default();
    // The script profiler (`RS3_SCRIPT_PROF=1`, or `prof on` in the control file): off unless
    // asked. Its call-outs go in at the first frame (Core.dll is loaded by then).
    let layer_names: Vec<String> =
        cfg.layers.iter().map(|l| l.file_name().map_or_else(|| l.display().to_string(), |n| n.to_string_lossy().into_owned())).collect();
    let mut script_prof = devenv::script_prof::ScriptProf::new(layer_names);
    let mut prof_wanted = cfg.script_prof;
    // Events the control file asked for (`console <text>`), by frame.
    let mut injected: Vec<(u64, win_api::window::HostEvent)> = Vec::new();
    let sample_at: Option<u64> = std::env::var("RS3_SAMPLE")
        .ok()
        .and_then(|v| v.parse().ok());
    // Drops (clearing the sampler's pointers into `m`) when `run` returns by any path, before
    // the caller's machine can drop.
    let mut _guest_guard: Option<devenv::sampler::GuestGuard> = None;
    let death = std::env::var("RS3_TEST_NATIVE_DEATH").ok().and_then(|v| devenv::native_death::parse(&v));
    loop {
        if cfg.max_frames.is_some_and(|n| *frames >= n) {
            break;
        }
        if let Some((how, at)) = death
            && at == *frames
        {
            devenv::native_death::die(m, how)?;
        }
        if session.is_some() && sample_at == Some(*frames) {
            // Drop any earlier guard first: its Drop would otherwise wipe the new pointers.
            drop(_guest_guard.take());
            _guest_guard = Some(devenv::sampler::set_guest(
                m.cpu().gpr.as_ptr() as usize,
                &raw const m.cpu().eip as usize,
                m.mem().base() as usize,
                m.mem().page_map_ptr() as usize,
            ));
            devenv::sampler::start(1000);
        }
        if std::mem::take(&mut prof_wanted) {
            for (kind, ev) in script_prof.set_on(m, true, *frames) {
                eprintln!("[script_prof] {ev}");
                if let Some(s) = session {
                    s.event(kind, ev);
                }
            }
        }
        // Host replacements for hot guest utility functions (RS3_HLE=0 turns them off).
        if !copy_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("d3ddrv.dll"))
                .map(|i| i.base)
        {
            copy_tried = true;
            match hle::hint_hit_test_locks(m, base) {
                Ok(true) => {
                    eprintln!("[hle] D3DDrv hit-test locks track the hit box only");
                    // Hit-test batching (RS3_HIT_BATCH=0: stock read-backs, passes still timed).
                    match hitbatch::install(m, base) {
                        Ok(true) => eprintln!("[hit] D3DDrv hit-test passes hooked (batch {})", if std::env::var("RS3_HIT_BATCH").as_deref() == Ok("0") { "off" } else { "on" }),
                        Ok(false) => eprintln!("[hit] D3DDrv hit testing differs from build 412: not hooked"),
                        Err(e) => eprintln!("[hit] D3DDrv hit-test hooks: {e}"),
                    }
                }
                Ok(false) => eprintln!("[hle] D3DDrv hit testing differs from build 412: whole locks"),
                Err(e) => eprintln!("[hle] D3DDrv hit-test locks: {e}"),
            }
            if std::env::var("RS3_HLE").as_deref() != Ok("0") {
                match hle::replace_d3ddrv_copy(m, base) {
                    Ok(true) => eprintln!("[hle] D3DDrv block copy runs on the host"),
                    Ok(false) => eprintln!("[hle] D3DDrv block copy differs from build 412: kept"),
                    Err(e) => eprintln!("[hle] D3DDrv block copy: {e}"),
                }
                match hle::replace_vector_ctor(m, base) {
                    Ok(true) => eprintln!("[hle] D3DDrv array constructor runs on the host"),
                    Ok(false) => eprintln!("[hle] D3DDrv array constructor differs: kept"),
                    Err(e) => eprintln!("[hle] D3DDrv array constructor: {e}"),
                }
            }
        }
        if !box_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("engine.dll"))
                .map(|i| i.base)
        {
            box_tried = true;
            // Native execution keeps the originals of every port that reads or writes the
            // emulated FPU (it is not the CPU's there): BoxCheck/SphereCheck (their first-use
            // check fails natively), the octree walk and the skinning loop.
            let native = m.exec_mode() == x86_jit::ExecMode::Native;
            if native {
                eprintln!("[hle] native execution: BoxCheck, SphereCheck, octree walk and skinning stay native");
            }
            if std::env::var("RS3_HLE").as_deref() != Ok("0") {
                if !native { match hle::replace_plane_tests(m, base) {
                    Ok((b, s)) => eprintln!(
                        "[hle] FConvexVolume::BoxCheck {}, SphereCheck {}",
                        if b { "runs on the host" } else { "differs from build 412: kept" },
                        if s { "runs on the host" } else { "differs from build 412: kept" },
                    ),
                    Err(e) => eprintln!("[hle] convex-volume tests: {e}"),
                } }
                // Diagnostic: RS3_SHADOW_ABLATE=attach,bsp,actor,get switches projector pieces off.
                if let Ok(list) = std::env::var("RS3_SHADOW_ABLATE") {
                    match hle::parse_shadow_ablate(&list) {
                        Ok(pieces) => match hle::ablate_shadow(m, base, &pieces) {
                            Ok(done) => eprintln!("[hle] shadow pieces switched off: {done:?} of {pieces:?}"),
                            Err(e) => eprintln!("[hle] shadow ablation: {e}"),
                        },
                        Err(e) => eprintln!("[hle] RS3_SHADOW_ABLATE: {e}"),
                    }
                }
                // The triangle sort behind sorted index buffers (RS3_HLE_SORT=0 keeps the original).
                if std::env::var("RS3_HLE_SORT").as_deref() != Ok("0") {
                    let check = std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1");
                    match hle::replace_tri_sort(m, base, check) {
                        Ok(true) => eprintln!("[hle] triangle sort runs on the host"),
                        Ok(false) => eprintln!("[hle] triangle sort differs from build 412: kept"),
                        Err(e) => eprintln!("[hle] triangle sort: {e}"),
                    }
                }
                // The zero-extent octree walk of line checks: opt-in (RS3_HLE_OCTREE=1). Exact, but
                // slower than the translated original on map-fight (2026-11-30), so off by default.
                if !native && std::env::var("RS3_HLE_OCTREE").as_deref() == Ok("1") {
                    let check = std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1");
                    match hle::replace_octree_walk(m, base, check) {
                        Ok(hle::OctreeInstall::Host) => eprintln!("[hle] octree line-check walk runs on the host"),
                        Ok(hle::OctreeInstall::Kept(why)) => eprintln!("[hle] octree line-check walk kept: {why}"),
                        Err(e) => eprintln!("[hle] octree line-check walk: {e}"),
                    }
                }
                // The CPU skinning's vertex loop (RS3_HLE_SKIN=0 keeps the original).
                if !native && std::env::var("RS3_HLE_SKIN").as_deref() != Ok("0") {
                    let check = std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1");
                    match hle::replace_skinning(m, base, check) {
                        Ok(true) => eprintln!("[hle] skinning loop runs on the host"),
                        Ok(false) => eprintln!("[hle] skinning loop differs from build 412: kept"),
                        Err(e) => eprintln!("[hle] skinning loop: {e}"),
                    }
                }
            }
        }
        // Core's hot math natives (RS3_HLE_MATH=0 keeps the originals; =all adds the two
        // vector transforms, which cost about as much on the host as translated).
        if !math_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("core.dll"))
                .map(|i| i.base)
        {
            math_tried = true;
            let mode = std::env::var("RS3_HLE_MATH").unwrap_or_default();
            // Native code runs Core's math faster than a crossing to a host port costs (step 0:
            // 5.9x on `Inverse`), so the ports are JIT-only.
            let native = m.exec_mode() == x86_jit::ExecMode::Native;
            if native {
                eprintln!("[hle] Core math stays native (native execution)");
            }
            if !native && std::env::var("RS3_HLE").as_deref() != Ok("0") && mode != "0" {
                let which: &[hle::MathFn] = if mode == "all" {
                    &hle::MathFn::ALL
                } else {
                    &hle::MathFn::DEFAULT
                };
                let check = std::env::var("RS3_HLE_CHECK").as_deref() == Ok("1");
                match hle::replace_math(m, base, which, check) {
                    Ok(done) => eprintln!(
                        "[hle] Core math on the host: {} of {}",
                        done.len(),
                        which.len()
                    ),
                    Err(e) => eprintln!("[hle] Core math: {e}"),
                }
            }
        }
        // Console-style aim assist: the reticle stays centred (RS3_RETICLE_SLIDE=1: PC slide).
        if !reticle_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("r6engine.dll"))
                .map(|i| i.base)
        {
            reticle_tried = true;
            let centre = std::env::var("RS3_RETICLE_SLIDE").as_deref() != Ok("1");
            // The per-tick hook also carries the FOV setting and the auto-aim levels, so it goes
            // in for one of them alone.
            let wanted = centre
                || fov::is_on(m)
                || cfg.settings.mouse_aim_snap.is_some()
                || cfg.pad != PadMode::Off
                || scripted.is_some();
            if wanted || feature_log.is_some() {
                let hooked = if wanted { aim::hook_controller(m, base, centre) } else { aim::hook_watch_only(m, base) };
                if !matches!(hooked, Ok(true))
                    && let Some(log) = feature_log.as_ref()
                {
                    log.no_player(session, *frames);
                }
                match hooked {
                    Ok(true) if centre => eprintln!("[aim] the reticle stays centred under auto-aim"),
                    Ok(true) => eprintln!("[aim] controller hook installed (reticle slides)"),
                    Ok(false) => eprintln!("[aim] R6Engine.dll is not 1.60 build 412: controller hook skipped"),
                    Err(e) => eprintln!("[aim] controller hook failed: {e}"),
                }
            }
        }
        // Reachable's crouch test puts the pawn back (RS3_CROUCH_TEST_FIX=0 keeps 1.60's).
        if !crouch_test_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("engine.dll"))
                .map(|i| i.base)
        {
            crouch_test_tried = true;
            match crouchtest::install(m, base) {
                Ok(true) => eprintln!("[crouch-test] Reachable's crouch test puts the pawn back"),
                Ok(false) => eprintln!("[crouch-test] Engine.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[crouch-test] fix failed: {e}"),
            }
        }
        // Mod interactions get `NotifyLevelChange` (RS3_NOTIFY_INTERACTIONS=0: 1.60's, which never does).
        if !interactions_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("engine.dll"))
                .map(|i| i.base)
        {
            interactions_tried = true;
            match interactions::install(m, base) {
                Ok(true) => eprintln!("[interactions] level changes are announced to mod interactions"),
                Ok(false) => eprintln!("[interactions] Engine.dll is not 1.60 build 412: hook skipped"),
                Err(e) => eprintln!("[interactions] delivery failed: {e}"),
            }
        }
        // An exact touch no longer trips PickActorAdjust's asserts (RS3_PICK_ADJUST_FIX=0: 1.60's).
        if !pick_adjust_tried
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("r6engine.dll"))
                .map(|i| i.base)
        {
            pick_adjust_tried = true;
            // R6Engine's ShouldTrace variants join the host octree walk.
            match hle::octree_set_r6engine(m, base) {
                Ok(true) => eprintln!("[hle] octree walk: R6Engine's ShouldTrace variants run on the host"),
                Ok(false) => {}
                Err(e) => eprintln!("[hle] octree walk, R6Engine: {e}"),
            }
            match pickadjust::install(m, base) {
                Ok(true) => eprintln!("[pick-adjust] an exact touch no longer asserts"),
                Ok(false) => eprintln!("[pick-adjust] R6Engine.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[pick-adjust] fix failed: {e}"),
            }
            // A terrorist AI without a pawn no longer crashes CallVisibleTerrorist
            // (RS3_VISIBLE_TERRORIST_FIX=0: 1.60's).
            match visible_terrorist::install(m, base) {
                Ok(true) => eprintln!("[visible-terrorist] a pawnless terrorist AI is skipped, not read"),
                Ok(false) => eprintln!("[visible-terrorist] off, or R6Engine.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[visible-terrorist] fix failed: {e}"),
            }
        }
        // The FOV setting: the first-person weapon keeps the view model's vanilla size.
        if !fov_draw_tried
            && fov::is_on(m)
            && let Some(base) = m
                .modules()
                .iter()
                .find(|i| i.name.eq_ignore_ascii_case("engine.dll"))
                .map(|i| i.base)
        {
            fov_draw_tried = true;
            match fov::hook_draw_actor(m, base) {
                Ok(true) => eprintln!("[fov] the weapon view model keeps its vanilla size"),
                Ok(false) => eprintln!("[fov] Engine.dll is not 1.60 build 412: weapon hook skipped"),
                Err(e) => eprintln!("[fov] weapon hook failed: {e}"),
            }
        }
        // A weapon name too wide for the HUD panel is drawn in 12pt (`hud_fit_weapon_name`).
        if !hud_fit_tried
            && let Some(r6game) = m.module_handle(Some("r6game.dll"))
        {
            hud_fit_tried = true;
            match install_hud_fit(m, r6game) {
                Ok(true) => eprintln!("[hud] long weapon names are drawn in 12pt"),
                Ok(false) => eprintln!("[hud] R6Game.dll or Engine.dll is not 1.60 build 412: weapon-name fit skipped"),
                Err(e) => eprintln!("[hud] weapon-name fit failed: {e}"),
            }
        }
        // The widescreen HUD: the native HUD at its 640x480 proportions (`widescreen_hud`).
        if !hud_wide_tried
            && let (Some(engine), Some(r6game)) = (m.module_handle(Some("engine.dll")), m.module_handle(Some("r6game.dll")))
        {
            hud_wide_tried = true;
            let hud_cfg = hudwide::Config {
                hud_scale: cfg.settings.hud_scale(),
                max_aspect: cfg.settings.hud_max_aspect(),
                // The stock script pieces are told by their class and package names.
                name_entry: m
                    .module_handle(Some("core.dll"))
                    .and_then(|core| m.get_proc_address(core, "?GetEntry@FName@@SAPAUFNameEntry@@H@Z"))
                    .unwrap_or(0),
            };
            // Without the font lookup the HUD is still corrected; only the label fit is off.
            let fonts = match font_lookup(m) {
                Ok((_, find_object, font_class)) => {
                    // What sharp text draws with; without all four, enlarged text stays a
                    // magnified bitmap.
                    let export = |dll: &str, name: &str| m.module_handle(Some(dll)).and_then(|b| m.get_proc_address(b, name));
                    let sharp = (|| {
                        Some(hudwide::Sharp {
                            add_to_root: export("core.dll", "?AddToRoot@UObject@@QAEXXZ")?,
                            color_from_plane: export("engine.dll", "??0FColor@@QAE@ABVFPlane@@@Z")?,
                            canvas_util: export("engine.dll", "??0FCanvasUtil@@QAE@PAVUViewport@@PAVFRenderInterface@@HH@Z")?,
                            canvas_util_end: export("engine.dll", "??1FCanvasUtil@@QAE@XZ")?,
                        })
                    })();
                    if sharp.is_none() {
                        eprintln!("[hudwide] an engine function for sharp text is missing: enlarged text stays magnified");
                    }
                    Some(hudwide::Fonts { find_object, font_class, sharp })
                }
                Err(e) => {
                    eprintln!("[hudwide] no font lookup ({e}): labels are not fitted");
                    None
                }
            };
            match hudwide::install(m, engine, r6game, hud_cfg, fonts) {
                Ok(true) => eprintln!(
                    "[hudwide] installed: the HUD keeps its 640x480 proportions (hud_scale {}, max aspect {}, label fit {}, sharp text {})",
                    hud_cfg.hud_scale,
                    hud_cfg.max_aspect,
                    if fonts.is_some() { "on" } else { "off" },
                    if fonts.is_some_and(|f| f.sharp.is_some()) { "on" } else { "off" }
                ),
                Ok(false) => eprintln!("[hudwide] Engine.dll or R6Game.dll is not 1.60 build 412: widescreen HUD skipped"),
                Err(e) => eprintln!("[hudwide] widescreen HUD failed: {e}"),
            }
            if cfg.settings.menu_screen && hudwide::stats(m).is_some() {
                match hudwide::install_menus(m, cfg.settings.menu_fill) {
                    Ok(true) => eprintln!("[menu] the menus of a mission have the screen's size"),
                    Ok(false) => eprintln!("[menu] Engine.dll is not 1.60 build 412, or has no name lookup: the menus of a mission keep their size"),
                    Err(e) => eprintln!("[menu] the menus' size failed: {e}"),
                }
            }
        }
        // The hip reticle scaled with the HUD, as the CE's EnhancedRS3 draws it.
        if !reticle_scale_tried
            && hud_wide_tried
            && m.module_handle(Some("engine.dll")).is_some()
            && m.module_handle(Some("r6weapons.dll")).is_some()
        {
            reticle_scale_tried = true;
            let opts = reticle::Opts {
                scale: cfg.settings.reticle_scales(),
                hide: cfg.settings.hide_crosshair_zoomed,
                own_rotated: reticle::own_rotated_detour(hudwide::stats(m).is_some(), cfg.settings.hide_crosshair_zoomed),
            };
            match install_widescreen_reticle(m, opts) {
                Ok(true) => eprintln!(
                    "[hud] hip reticle: {}; crosshair while zoomed: mode {}",
                    if opts.scale { "scales with the HUD (viewport height / 480)" } else { "stock size" },
                    opts.hide
                ),
                Ok(false) => eprintln!("[hud] Engine.dll or R6Weapons.dll is not 1.60 build 412: widescreen reticle skipped"),
                Err(e) => eprintln!("[hud] widescreen reticle failed: {e}"),
            }
        }
        // The player's own shadow (EnhancedRS3's OwnShadow).
        if !own_shadow_tried
            && let (Some(engine), Some(core)) = (m.module_handle(Some("engine.dll")), m.module_handle(Some("core.dll")))
        {
            own_shadow_tried = true;
            let add = m.get_proc_address(core, "?Add@FArray@@QAEHHH@Z");
            let light = m.get_proc_address(engine, "?eventLightUpdateDirect@AProjector@@QAEXVFVector@@ME@Z");
            let mode = if cfg.settings.own_shadow { ownshadow::Mode::Fix } else { ownshadow::Mode::Observe };
            match (add, light) {
                (Some(add), Some(light)) => match ownshadow::install(m, engine, add, light, mode) {
                    Ok(true) => eprintln!("[shadow] own shadow: {mode:?}"),
                    Ok(false) => eprintln!("[shadow] Engine.dll is not 1.60 build 412: own shadow skipped"),
                    Err(e) => eprintln!("[shadow] own shadow failed: {e}"),
                },
                _ => eprintln!("[shadow] FArray::Add or AProjector::eventLightUpdateDirect missing: own shadow skipped"),
            }
        }
        if !key_names_tried && let Some(core) = m.module_handle(Some("core.dll")) {
            key_names_tried = true;
            match keynames::install(m, core) {
                Ok(true) => eprintln!("[menu] side mouse buttons named in the key bindings"),
                Ok(false) => eprintln!("[menu] Core.dll is not 1.60 build 412: key names skipped"),
                Err(e) => eprintln!("[menu] key names failed: {e}"),
            }
        }
        // A shadow or decal on the level's BSP reserves the vertex space it writes.
        if !projector_list_tried && let Some(engine) = m.module_handle(Some("engine.dll")) {
            projector_list_tried = true;
            match projlist::install(m, engine) {
                Ok(true) => eprintln!("[projector-list] triangles counted before a list is drawn"),
                Ok(false) => eprintln!("[projector-list] off, or Engine.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[projector-list] fix failed: {e}"),
            }
        }
        // A static mesh actor whose mesh a script swaps is drawn from its own mesh.
        if !static_batch_tried
            && let (Some(engine), Some(core)) = (m.module_handle(Some("engine.dll")), m.module_handle(Some("core.dll")))
        {
            static_batch_tried = true;
            match staticbatch::install(m, engine, core) {
                Ok(true) => eprintln!("[static-batch] an actor given another static mesh is drawn from it, and no batch keeps a freed material"),
                Ok(false) => eprintln!("[static-batch] off, or Engine.dll or Core.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[static-batch] fix failed: {e}"),
            }
        }
        // A body whose physics fails stays in the level, and the player's team with it.
        if !body_keep_tried && let Some(engine) = m.module_handle(Some("engine.dll")) {
            body_keep_tried = true;
            if std::env::var("RS3_BODY_KEEP").as_deref() == Ok("0") {
                eprintln!("[body-keep] off: a body whose physics fails is destroyed");
            } else {
                match bodykeep::install(m, engine) {
                    Ok(true) => eprintln!("[body-keep] a body whose physics fails stays"),
                    Ok(false) => eprintln!("[body-keep] Engine.dll is not 1.60 build 412: skipped"),
                    Err(e) => eprintln!("[body-keep] failed: {e}"),
                }
            }
        }
        if !sparks_tried && let Some(engine) = m.module_handle(Some("engine.dll")) {
            sparks_tried = true;
            match sparks::install(m, engine) {
                Ok(true) => eprintln!("[sparks] wall-hit spark timer reset on every map load"),
                Ok(false) => eprintln!("[sparks] Engine.dll is not 1.60 build 412: spark timer reset skipped"),
                Err(e) => eprintln!("[sparks] spark timer reset failed: {e}"),
            }
        }
        if !voice_bank_tried
            && let (Some(dare), Some(core)) = (m.module_handle(Some("dareaudio.dll")), m.module_handle(Some("core.dll")))
        {
            voice_bank_tried = true;
            match voicebank::install(m, dare, core) {
                Ok(true) => eprintln!("[voice-bank] a briefing voice that is speaking keeps its sound bank"),
                Ok(false) => eprintln!("[voice-bank] DareAudio.dll or Core.dll is not 1.60 build 412: fix skipped"),
                Err(e) => eprintln!("[voice-bank] fix failed: {e}"),
            }
        }
        if !native_tried
            && let (Some(d3ddrv), Some(at)) = (m.module_handle(Some("d3ddrv.dll")), render_at)
        {
            native_tried = true;
            let name = cfg.settings.render_size.name();
            match nativesize::install(m, d3ddrv, at, cfg.settings.render_size == settings::RenderSize::Native) {
                Ok(true) => eprintln!("[display] render size: {name}"),
                Ok(false) => eprintln!(
                    "[display] D3DDrv.dll or Engine.dll is not 1.60 build 412: render size {name} skipped"
                ),
                Err(e) => eprintln!("[display] render size {name} failed: {e}"),
            }
        }
        if !videos_tried && let Some(d3ddrv) = m.module_handle(Some("d3ddrv.dll")) {
            videos_tried = true;
            if let Err(e) = hudwide::install_videos(m, d3ddrv) {
                eprintln!("[menu] the videos' size failed: {e}");
            }
        }
        guarded(m, nativesize::follow_window)?;
        if !shadow_res_tried && let Some(engine) = m.module_handle(Some("engine.dll")) {
            shadow_res_tried = true;
            let (size, detail) = (cfg.settings.shadow_resolution, cfg.settings.shadow_detail);
            match shadowres::install(m, engine, size, detail) {
                Ok(true) => eprintln!("[shadow] pawn shadows at {size}x{size} (detail {detail})"),
                Ok(false) => eprintln!("[shadow] Engine.dll is not 1.60 build 412: shadow resolution skipped"),
                Err(e) => eprintln!("[shadow] shadow resolution failed: {e}"),
            }
        }
        // The automatic caps follow the monitor the window is on (read once a second).
        if (cfg.settings.fps_limit_auto || cfg.settings.menu_fps_limit.is_none()) && (*frames).is_multiple_of(60) {
            let now = win_api::window::monitor_refresh_millihz(m);
            if now != refresh {
                refresh = now;
                menu_cap = menu_cap_at(now);
                if cfg.settings.fps_limit_auto {
                    fps_limit = cfg.settings.resolve_fps_limit(now).0;
                    eprintln!("settings: fps_limit auto: {fps_limit} fps (refresh {now:?} mHz)");
                    if !menu_wanted || menu_seen != Some(true) {
                        cap_now = fps_limit;
                        limiter.set_limit(fps_limit);
                    }
                }
            }
        }
        // The zoom ramp: rewritten once a player controller exists; the FOV read each frame.
        if let Err(e) = zoomramp::frame(m)
            && !zoom_error_seen
        {
            zoom_error_seen = true;
            eprintln!("[zoom] {e}");
        }
        // The optic overlays and the night-vision cone centred, as the CE's EnhancedRS3 draws them.
        if !center_optics_tried
            && m.module_handle(Some("engine.dll")).is_some()
            && m.module_handle(Some("d3ddrv.dll")).is_some()
        {
            center_optics_tried = true;
            match install_center_optics(m, optics_mode) {
                Ok(true) => eprintln!(
                    "[hud] optics: overlays and night-vision cone {}{}",
                    if optics_mode.center { "centred" } else { "as drawn" },
                    if optics_mode.confine { ", the cone round in the 4:3 middle" } else { "" }
                ),
                Ok(false) => eprintln!("[hud] Engine.dll or D3DDrv.dll is not 1.60 build 412: center optics skipped"),
                Err(e) => eprintln!("[hud] center optics failed: {e}"),
            }
        }
        // A frame boundary: the native hang watchdog's allowance starts again (the game's frames
        // may all run inside one outermost guest call).
        m.native_watchdog_kick();
        let now = Instant::now();
        let measured = now.duration_since(last).as_secs_f32().clamp(0.0001, 0.25);
        let dt = cfg
            .replay_dt
            .get(*frames as usize)
            .copied()
            .flatten()
            .or(fixed_dt)
            .unwrap_or(measured);
        last = now;
        if fixed_dt.is_some() {
            let epoch = *virtual_epoch.get_or_insert_with(x86_jit::guest_ns_peek);
            let dt_ns = (f64::from(dt) * 1e9) as u64;
            virtual_sum_ns += dt_ns;
            // A frame's clock reads are counted past base + dt - 1 ns (`virtual_clock_overrun`),
            // not clamped; a base the clock has already passed is counted in `virtual_clock_behind`.
            x86_jit::set_virtual_clock_cap(Some(dt_ns.saturating_sub(1)));
            win_api::clock::set_virtual(Some(epoch + virtual_sum_ns));
            for _ in 0..extra_clock_reads {
                std::hint::black_box(x86_jit::guest_ns());
            }
        }
        dt_log.push(&devenv::replay::dt_line(dt));
        if !wall_saved && let (Some(s), Some(ft)) = (session, win_api::first_wall_read()) {
            wall_saved = true;
            s.write_atomic(devenv::replay::WALL, format!("{ft}\n").as_bytes());
        }
        for (_, e) in cfg.events.iter().filter(|(f, _)| *f == *frames) {
            win_api::window::push_event(m, *e);
        }
        for (_, e) in injected.iter().filter(|(f, _)| *f == *frames) {
            win_api::window::push_event(m, *e);
        }
        injected.retain(|(f, _)| *f > *frames);
        // The TEST RUN's pad chords (on only while a list is being played).
        if let Some(d) = test_drive.as_mut() {
            let (on, note) = (d.active(), d.note_open());
            let mut verdicts = pad.test_run(on, note);
            if let Some(sd) = scripted.as_mut() {
                verdicts.extend(sd.test_run(on, note));
            }
            for v in verdicts {
                d.pad(testrun::drive::pad_verdict(v));
            }
        }
        let lean = if scripted.is_some() || cfg.pad != PadMode::Off { lean::now(m) } else { None };
        pad::feed(&mut pad, m, dt, lean);
        if let Some(d) = scripted.as_mut() {
            for e in d.frame(dt, lean) {
                win_api::window::push_event(m, e);
            }
        }
        // What the player looks around with, for the auto-aim level. A script's mouse is one too.
        let scripted_mouse: f64 = cfg
            .events
            .iter()
            .filter(|(f, _)| *f == *frames)
            .map(|(_, e)| match e {
                win_api::window::HostEvent::MouseDelta { dx, dy } => f64::from(dx.unsigned_abs() + dy.unsigned_abs()),
                _ => 0.0,
            })
            .sum();
        let mouse = win_api::window::take_raw_motion(m) + scripted_mouse;
        let pad_look = scripted.as_ref().map(|d| d.look()).or_else(|| pad.look());
        // As with the mouse's gain, unknown counts as a menu.
        let device = aim_device.frame(pad_look, mouse as f32, pad::menu_up_now() != Some(false), dt);
        aim::set_device(m, device);
        // A silence from the pad over 50 ms is logged, to tell a stalling pad from a hitching game.
        for ms in pad.take_gaps() {
            if let Some(s) = session {
                s.event("pad_gap", serde_json::json!({"frame": *frames, "ms": ms}));
            }
        }
        let zooms = pad.take_zoom_log();
        let roses = pad.take_rose_log();
        let doors = pad.take_door_log();
        let lbs = pad.take_lb_log();
        let fasts = pad.take_fast_log();
        let controls = pad.take_control_log();
        let mut menus = pad.take_menu_log();
        if let Some(d) = scripted.as_mut() {
            menus.extend(d.take_menu_log());
        }
        reticle_watch::set_frame(*frames);
        let pawns = aim::take_pawn_log();
        if let Some(s) = session {
            for n in roses {
                use rs3_pad::mapper::RoseEvent;
                let kind = format!("{:?}", n.kind).to_lowercase();
                let blocker = n.blocker.map(|(k, ext)| serde_json::json!({"kind": format!("{k:?}").to_lowercase(), "external": ext}));
                let (name, mut obj) = match n.event {
                    RoseEvent::Open => ("rose_open", serde_json::json!({"how": n.why})),
                    RoseEvent::Close => ("rose_close", serde_json::json!({"how": n.why})),
                    RoseEvent::Refused => ("rose_refused", serde_json::json!({"reason": n.why, "blocker": blocker})),
                };
                obj["frame"] = (*frames).into();
                obj["rose"] = kind.into();
                obj["opener"] = n.opener.into();
                obj["external"] = n.external.into();
                obj["mask"] = n.mask.into();
                s.event(name, obj);
            }
            for n in doors {
                use rs3_pad::mapper::DoorEvent;
                let (name, mut obj) = match n.event {
                    DoorEvent::Ahead { on } => ("door_ahead", serde_json::json!({"on": on})),
                    DoorEvent::Notch { open } => ("door_notch", serde_json::json!({"source": n.source, "open": open})),
                    DoorEvent::Refused => ("door_refused", serde_json::json!({"source": n.source, "reason": n.why})),
                };
                obj["frame"] = (*frames).into();
                obj["mask"] = n.mask.into();
                s.event(name, obj);
            }
            for n in controls {
                s.event(
                    "pad_control",
                    serde_json::json!({"frame": *frames, "kind": n.kind, "action": n.action, "how": n.how}),
                );
            }
            for n in lbs {
                s.event("lb_tap", lb_tap_fields(*frames, &n));
            }
            for n in fasts {
                use rs3_pad::mapper::FastEvent;
                let name = match n.event {
                    FastEvent::Armed => "fast_armed",
                    FastEvent::Disarmed => "fast_disarmed",
                    FastEvent::Used => "fast_used",
                    FastEvent::Timeout => "fast_timeout",
                };
                s.event(name, serde_json::json!({"frame": *frames, "where": n.place}));
            }
            for n in menus {
                s.event("menu_latch", serde_json::json!({"frame": *frames, "on": n.on, "dead": n.dead}));
            }
            for (_, why, down) in zooms {
                s.event("pad_zoom", serde_json::json!({"frame": *frames, "reason": format!("{why:?}"), "down": down}));
            }
            for (kind, ev) in reticle_watch::take_events() {
                s.event(kind, ev);
            }
            for (controller, old, new) in pawns {
                s.event(
                    "pawn_change",
                    serde_json::json!({"frame": *frames, "controller": controller, "old": old, "new": new}),
                );
            }
        }
        let (jit0, present0) = (m.translate_time(), d3d8::present_time(m));
        let counters0 = devenv::hitch::Counters::frame_start(m);
        let t0 = Instant::now();
        let cpu0 = devenv::frames::thread_cpu();
        let keep_going = guarded(m, |m| game.frame(m, dt))?;
        if let Some(p) = &cfg.frame_probe {
            (p.0.lock().unwrap_or_else(|e| e.into_inner()))(*frames, m);
        }
        if let Some(t) = pawn_trace.as_mut() {
            t.after_frame(m, *frames);
        }
        if let Some(mr) = menu_return.as_mut() {
            let before = mr.returned_at();
            mr.after_frame(m, *frames);
            if before.is_none()
                && let (Some(at), Some(s)) = (mr.returned_at(), &session)
            {
                s.event("menu_return", serde_json::json!({"frame": at}));
            }
        }
        if helmet_cam.is_none() && (*frames).is_multiple_of(60) {
            helmet_cam = obscam::HelmetCam::new(m);
        }
        if let Some(hc) = helmet_cam.as_mut()
            && let Some(change) = hc.after_frame(m, *frames)
        {
            eprintln!("[observer cam] frame {}: {change:?}", *frames);
            if let Some(s) = &session {
                s.event("observer_cam", serde_json::json!({"frame": *frames, "change": format!("{change:?}")}));
            }
        }
        // The steps after the first map: leave the mission through the menus' own path, then
        // start the next one, each from its frame and once the previous start is over.
        if map_start.as_ref().is_none_or(mapstart::MapStart::done)
            && let Some(next) = map_chain.front().cloned()
        {
            let f = *frames;
            match next {
                mapstart::Chain::Leave { frame, to } if f >= frame => {
                    map_chain.pop_front();
                    let r = mapstart::leave(m, to);
                    eprintln!("[map] frame {f}: leave {r:?}");
                    if let Some(s) = session {
                        s.event("map_leave", serde_json::json!({"frame": f, "to": to, "ok": r.is_ok(), "what": r.as_ref().ok(), "error": r.as_ref().err()}));
                    }
                }
                mapstart::Chain::Map(step) if f >= step.frame => {
                    map_chain.pop_front();
                    let roots: Vec<PathBuf> = std::iter::once(cfg.overlay_dir.clone())
                        .chain(cfg.layers.iter().rev().cloned())
                        .chain(std::iter::once(cfg.game_dir.clone()))
                        .collect();
                    match mapstart::prepare(&step, &roots, &cfg.overlay_dir) {
                        Ok(prep) => {
                            eprintln!("[map] frame {f}: {} as {} from the main menu", prep.map, prep.game_class);
                            map_start = Some(mapstart::MapStart::new(&step, prep));
                        }
                        Err(e) => {
                            eprintln!("[map] frame {f}: {}: {e}", step.map);
                            if let Some(s) = session {
                                s.event("map_start", serde_json::json!({"frame": f, "ok": false, "error": e}));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(ms) = map_start.as_mut().filter(|ms| !ms.done()) {
            let f = *frames;
            // With a profile's mod, after the launcher's switch is back on the main menu (or
            // the switch's window has passed without one).
            let mod_ready = menu_return.as_ref().is_none_or(|mr| {
                mr.returned_at().is_some_and(|at| f >= at + 30) || f > modstate::WINDOW + 30
            });
            if let Some(r) = ms.after_frame(m, f, mod_ready) {
                match &r {
                    Ok(msg) => eprintln!("[map] {msg}"),
                    Err(e) => eprintln!("[map] frame {f}: the start failed: {e}"),
                }
                if let Some(s) = session {
                    s.event("map_start", match r {
                        Ok(msg) => serde_json::json!({"frame": f, "ok": true, "what": msg}),
                        Err(e) => serde_json::json!({"frame": f, "ok": false, "error": e}),
                    });
                }
            }
        }
        // The smart-target mod's rose-open mask, for the pad (auto-close, the A door rose). The
        // installer object is found by a slow scan, so it is looked for every 2 s of real time
        // while missing (at once the first time, and at once after a level change drops it) and
        // re-checked every 10 s, then read every frame.
        if rose_debug || rose_wanted {
            let f = *frames;
            if rose_scan.due(rose_clock.elapsed().as_secs_f64(), rose_addr.is_some()) {
                let found = modstate::find_rose_signal(m, &mut rose_reader);
                if found != rose_addr && rose_debug {
                    eprintln!("[rose] frame {f}: signal object at {found:?}");
                }
                rose_addr = found;
            }
            let mask = rose_addr.and_then(|a| modstate::rose_open_mask(m, a));
            if mask.is_none() && rose_addr.is_some() {
                // Not the installer any more (a level change): look for the new one at once.
                rose_addr = None;
                rose_scan.invalidate();
            }
            pad::set_rose_mask(mask);
            // Observing (no pawn, a spectator controller): the pad's left pad is the host wheel,
            // with the team switch, instead of the mod's go-code rose.
            let observing = rose_addr.and_then(|a| modstate::observing(m, a));
            pad::set_observing(observing);
            if observing.unwrap_or(false) != observing_seen {
                observing_seen = !observing_seen;
                if let Some(s) = &session {
                    s.event("observing", serde_json::json!({"frame": f, "on": observing_seen}));
                }
                if rose_debug {
                    eprintln!("[rose] frame {f}: observing {observing_seen}");
                }
            }
            if rose_debug && let Some(mask) = mask && mask != rose_mask {
                eprintln!("[rose] frame {f}: open mask {rose_mask:#x} -> {mask:#x}");
                rose_mask = mask;
            }
        }
        if menu_wanted {
            let f = *frames;
            let r = menu_probe.read(m, rose_clock.elapsed().as_secs_f64());
            let up = menu_debounce.step(r.up);
            pad::set_menu_up(up);
            pad::set_menu_scale(hudwide::menu_scale(m));
            // Not in the game's own menus: "press a key" there would take it.
            let orders = up == Some(false) && smarttarget::enabled(&cfg.layers);
            win_api::window::set_menu_cancel(m, orders.then_some(rs3_pad::keys::MENU_CANCEL));
            ers3::input_frame(m, up);
            // The first menu, once a profile's mod switch (which rebuilds the menus) is behind it.
            // The start-up movies are over by then: they play inside the first frame.
            if !*reached_menu
                && up == Some(true)
                && menu_return.as_ref().is_none_or(|mr| mr.returned_at().is_some_and(|at| f > at) || f > modstate::WINDOW)
            {
                *reached_menu = true;
                if let Some(s) = &session {
                    s.event("reached_menu", serde_json::json!({"frame": f}));
                }
            }
            let cap = devenv::limiter::effective_limit(fps_limit, menu_cap, up.unwrap_or(false));
            if cap != cap_now {
                cap_now = cap;
                limiter.set_limit(cap);
                if let Some(s) = &session {
                    s.event("frame_cap", serde_json::json!({"frame": f, "fps": cap, "menu": up.unwrap_or(false)}));
                }
            }
            let raw = (r.up, modstate::uwindow_active(r.console_flags));
            if menu_raw_seen != Some(raw) {
                menu_raw_seen = Some(raw);
                if menu_print {
                    eprintln!("[menu] frame {f}: bShowWindowsMouse {:?}, bUWindowActive {:?} (flags {:?}/{:?})", raw.0, raw.1, r.player_flags, r.console_flags);
                }
                if let Some(s) = &session {
                    s.event(
                        "menu_probe",
                        serde_json::json!({"frame": f, "show_windows_mouse": raw.0, "uwindow_active": raw.1, "player_flags": r.player_flags, "console_flags": r.console_flags}),
                    );
                }
            }
            if up != menu_seen {
                menu_seen = up;
                if menu_print {
                    eprintln!("[menu] frame {f}: menu mode {up:?}");
                }
                if let Some(s) = &session {
                    s.event("menu_mode", serde_json::json!({"frame": f, "on": up.unwrap_or(false), "known": up.is_some()}));
                }
            }
        }
        // A screen found when the game first asked for its modes (see `win_api::window::refresh_display`).
        display_event(m, session);
        if let Some(d) = test_drive.as_mut() {
            let f = *frames;
            let mod_ready = menu_return.as_ref().is_none_or(|mr| {
                mr.returned_at().is_some_and(|at| f >= at + 30) || f > modstate::WINDOW + 30
            });
            let o = d.after_frame(m, f, dt, menu_seen, mod_ready, session);
            injected.extend(o.events);
            test_mark |= o.mark;
        }
        if *frames < 700 || (*frames).is_multiple_of(60) {
            // Telemetry: which mod the game is in, logged when it changes.
            if let Some((cur, all)) = modstate::mod_state(m)
                && mod_seen.as_deref() != Some(cur.as_str())
            {
                eprintln!("[mod] frame {}: current mod {cur} (registered: {})", *frames, all.join(", "));
                if let Some(s) = &session {
                    s.event("mod", serde_json::json!({"frame": *frames, "current": cur, "registered": all}));
                }
                mod_seen = Some(cur);
            }
        }
        // The mod-state finders' reflection reader met an unexpected layout (once a run).
        if let Some(why) = modstate::take_layout_warning(m) {
            eprintln!("[mod] guest layout mismatch: {why}");
            if let Some(s) = session {
                s.event("warn", serde_json::json!({"frame": *frames, "what": "modstate", "error": why}));
            }
        }
        if let Some(w) = watch.as_mut() {
            for (kind, ev) in w.frame(m, *frames, Instant::now()) {
                if kind == "warn" {
                    eprintln!("[watch] {ev}");
                }
                if let Some(s) = session {
                    s.event(kind, ev);
                }
            }
        }
        if let Some(f) = tango_fix.as_mut() {
            for (kind, ev) in f.frame(m, *frames, Instant::now()) {
                if kind == "warn" {
                    eprintln!("[class_default_fix] {ev}");
                }
                if let Some(s) = session {
                    s.event(kind, ev);
                }
            }
        }
        if let Some(h) = gadget_hide.as_mut() {
            for (kind, ev) in h.frame(m, *frames, Instant::now()) {
                if kind == "warn" {
                    eprintln!("[gadget_hide] {ev}");
                }
                if let Some(s) = session {
                    s.event(kind, ev);
                }
            }
        }
        if script_prof.is_on() {
            let cycles = game.script_cycles(m);
            for (kind, ev) in script_prof.frame(m, *frames, Instant::now(), game.engine_obj, cycles) {
                eprintln!("[script_prof] {ev}");
                if let Some(s) = session {
                    s.event(kind, ev);
                }
            }
        }
        // After the engine's tick and the main loop's end-of-frame stats, before the next
        // frame's clear: the whole frame's values.
        if stats_on {
            if engine_stats.is_none() {
                engine_stats = devenv::engine_stats::EngineStats::new(m);
            }
            if let Some(es) = engine_stats.as_mut() {
                let sample = es.sample(m);
                stats_second.push(&sample);
                if let Some(why) = es.take_warning() {
                    eprintln!("[stats] guest layout mismatch: {why}");
                    if let Some(s) = session {
                        s.event("warn", serde_json::json!({"frame": *frames, "what": "stats", "error": why}));
                    }
                }
            }
        }
        if let (Some(log), Some(s)) = (feature_log.as_mut(), session) {
            log.step(m, pawn_count.as_ref(), s, *frames);
        }
        let t1 = Instant::now();
        if input.is_on() {
            for e in win_api::window::take_input_log(m) {
                if let Some(line) = script::format_event(*frames, &e) {
                    input.push(&line);
                }
            }
        }
        guarded(m, win_api::fire_timers)?;
        // winmm waveOut: buffers that played out get WHDR_DONE and their callbacks.
        guarded(m, win_api::fire_wave)?;
        let t2 = Instant::now();
        // The game's loop never blocks: its worker threads (the sound engine's stream reader
        // and mixer) get their turn here.
        guarded(m, win_api::run_other_threads)?;
        let t3 = Instant::now();
        // Translate a slice of the last run's block list while the frame has time.
        if let Some(j) = jitlist.as_mut() {
            j.tick(m, *frames, t3 - t0);
        }
        dsound::end_frame(m);
        if audio_stepped {
            dsound::pump(m, std::time::Duration::from_secs_f32(dt));
        }
        let t4 = Instant::now();
        // The game's CPU time stops here: the limiter's spin is not the game's cost.
        let cpu = devenv::frames::thread_cpu().saturating_sub(cpu0);
        let limit = limiter.wait();
        let t5 = Instant::now();
        let phases = devenv::frames::Phases {
            game: t1 - t0,
            timers: t2 - t1,
            threads: t3 - t2,
            audio: t4 - t3,
            present: d3d8::present_time(m).saturating_sub(present0),
            jit: m.translate_time().saturating_sub(jit0),
            limit,
            cpu,
        };
        frame_log.push(t5 - started, t5 - t0, phases);
        if let Some(w) = frame_trace.as_mut() {
            use std::io::Write;
            let mut ev = devenv::hitch::Counters::now(m).since_json(&counters0);
            ev["frame"] = (*frames).into();
            ev["ms"] = ((t4 - t0).as_secs_f64() * 1000.0).into();
            ev["cpu_ms"] = (phases.cpu.as_secs_f64() * 1000.0).into();
            if let Some(j) = jitlist.as_ref() {
                // Cumulative: a frame's list work is the difference of two lines.
                let (n, ms) = j.progress();
                ev["pre_blocks"] = n.into();
                ev["pre_ms"] = ((ms * 100.0).round() / 100.0).into();
            }
            writeln!(w, "{ev}").ok();
        }
        if let Some(s) = session {
            if let Some(n) = slow_frames.note(t4, t4 - t0) {
                let now = devenv::hitch::Counters::now(m);
                let mut ev = devenv::hitch::slow_frame_event(&now, &counters0, *frames, t4 - t0, &phases, n);
                if let (Some(o), Some(h)) = (ev.as_object_mut(), host.last().slow.as_object()) {
                    o.extend(h.iter().map(|(k, x)| (k.clone(), x.clone())));
                }
                last_slow_class = ev["class_line"].as_str().map(str::to_owned);
                s.event("slow_frame", ev);
            }
            if last_live.is_none_or(|t| t4 - t >= second) {
                last_live = Some(t4);
                cost.start(Instant::now());
                let audio = dsound::stats(m);
                if audio.dropouts > gaps {
                    s.event(
                        "audio_gap",
                        serde_json::json!({"frame": *frames, "gaps": audio.dropouts, "new": audio.dropouts - gaps}),
                    );
                    gaps = audio.dropouts;
                }
                if stats_on {
                    let times = engine_stats.as_ref().map(|e| e.times()).unwrap_or_default();
                    if let Some(mut line) = stats_second.take(&times) {
                        line["t"] = s.elapsed().into();
                        line["frame"] = (*frames).into();
                        line["seconds_per_cycle"] = engine_stats.as_ref().and_then(|e| e.seconds_per_cycle()).into();
                        s.append("stats.jsonl", &format!("{line}\n"));
                    }
                }
                log_last = devenv::logtap::take_second();
                for e in devenv::logtap::take_ect() {
                    let mut f = e.fields;
                    f["frame"] = (*frames).into();
                    s.event(e.kind, f);
                }
                for (kind, fields) in devenv::logtap::take_search().0 {
                    s.event(&kind, fields);
                }
                cost.end("log", Instant::now());
                let gm = win_api::guest_memory(m);
                let guest = devenv::hostmem::GuestMem { heap: gm.heap_bytes, heap_high: gm.heap_high_water, virt: gm.virtual_bytes, heap_zeroed: gm.heap_zeroed };
                let (files, monitor, started, frame) = (s.files(), host.clone(), s.started(), *frames);
                background.run("reading", move || {
                    let head = if files.has("mem.csv") { "" } else { devenv::hostmem::CSV_HEADER };
                    files.append("mem.csv", &format!("{head}{}", monitor.tick(started, frame, guest)));
                });
                cost.end("memory", Instant::now());
                if pawn_count.is_none() {
                    pawn_count = devenv::pawn_count::PawnCount::new(m);
                    if let Some(pc) = pawn_count.as_mut() {
                        pc.casualty_on = devenv::casualty::enabled(headless_run);
                        pc.spread = Some(devenv::pawn_count::SLOTS_PER_FRAME);
                        if let Some(log) = feature_log.as_ref() {
                            pc.also_find(log.scan_classes());
                        }
                    }
                }
                if object_watch.is_none() {
                    object_watch = devenv::objects::ObjectWatch::new(m);
                }
                if let Some(ow) = object_watch.as_mut() {
                    ow.tick(m, t4);
                }
                if let Some(pc) = pawn_count.as_mut() {
                    let c = pc.counts(m, t4);
                    cost.end("pawns", Instant::now());
                    pawns_last = (!c.is_empty()).then_some(c);
                    if pawns_last.is_some() {
                        let mut ev = c.to_json();
                        ev["frame"] = (*frames).into();
                        ev["scan_ms"] = pc.scan_ms.into();
                        ev["scan_part_ms"] = pc.scan_part_ms.into();
                        let f = pc.fire(m);
                        ev["terrorist_shots"] = f.shots.into();
                        ev["terrorist_shots_by_controller"] = serde_json::to_value(&f.by_controller).unwrap_or_default();
                        s.event("pawns", ev);
                    }
                    cost.end("shots", Instant::now());
                    for mut hit in pc.hits(m) {
                        hit["frame"] = (*frames).into();
                        s.event("rainbow_hit", hit);
                    }
                    cost.end("hits", Instant::now());
                    for mut st in pc.stuck(m, t4) {
                        st["frame"] = (*frames).into();
                        s.event("rainbow_stuck", st);
                    }
                    cost.end("stuck", Instant::now());
                    for mut tr in pc.trace(m, t4) {
                        tr["frame"] = (*frames).into();
                        s.event("team_trace", tr);
                    }
                    cost.end("team_trace", Instant::now());
                }
                let stats = stats_on.then(|| stats_second.last());
                let mut live = live_now(m, *frames, &frame_log, &pad, jitlist.as_ref(), watch.as_ref(), stats, &script_prof, &log_last, &host.last(), pawns_last.as_ref(), object_watch.as_ref().and_then(|w| w.last.as_ref()), feature_log.as_ref().map(Recorder::counts), &keys_json);
                if let Some(d) = &test_drive {
                    live["test_run"] = d.live_json();
                }
                live["telemetry_ms"] = cost.json();
                cost.end("live", Instant::now());
                write_live(&background, s, &host, live);
                input.flush();
                dt_log.flush();
                cost.end("files", Instant::now());
                for c in devenv::mark::take_control(s) {
                    match c.as_str() {
                        "mark" | "shot" => mark_wanted = true,
                        "team trace on" | "team trace off" => {
                            if let Some(pc) = pawn_count.as_mut() {
                                pc.trace_on = c == "team trace on";
                            }
                            s.event("team_trace_set", serde_json::json!({"frame": *frames, "on": c == "team trace on"}));
                        }
                        "stats on" | "stats off" => {
                            stats_on = c == "stats on";
                            stats_second = devenv::engine_stats::Second::default();
                            s.event("stats", serde_json::json!({"frame": *frames, "on": stats_on}));
                        }
                        "prof on" | "prof off" | "scriptprof on" | "scriptprof off" => {
                            for (kind, ev) in script_prof.set_on(m, c.ends_with(" on"), *frames) {
                                s.event(kind, ev);
                            }
                        }
                        w if w.starts_with("console ") && !w["console ".len()..].trim().is_empty() => {
                            // Typed into the game console from the next frame, as a script's
                            // `console` step.
                            let text = w["console ".len()..].trim();
                            injected.extend(script::console_events(*frames + 1, text));
                            s.event("console", serde_json::json!({"frame": *frames, "text": text}));
                        }
                        w if w.starts_with("exec ") && !w["exec ".len()..].trim().is_empty() => {
                            // An object-subsystem command run in the guest, output to the game
                            // log: `exec obj refs class=Level name=Embassy.MyLevel` (see
                            // `devenv::objects::exec`).
                            let text = w["exec ".len()..].trim();
                            let r = devenv::objects::exec(m, text);
                            s.event(
                                "exec",
                                serde_json::json!({"frame": *frames, "text": text, "result": r.as_ref().ok(), "error": r.as_ref().err()}),
                            );
                        }
                        "watch off" => {
                            watch = None;
                            s.event("watch_spec", serde_json::json!({"frame": *frames, "spec": null}));
                        }
                        w if w.starts_with("watch ") => {
                            let spec = &w["watch ".len()..];
                            match (watch.as_mut(), devenv::watch::Spec::parse(spec)) {
                                (Some(on), Ok(parsed)) => {
                                    on.set_spec(parsed);
                                    s.event("watch_spec", serde_json::json!({"frame": *frames, "spec": spec}));
                                }
                                _ => watch = watch_from(spec, Some(s), *frames).or(watch.take()),
                            }
                        }
                        other => s.event("control_unknown", serde_json::json!({"line": other})),
                    }
                }
            }
        }
        if let (Some(s), Some(ow)) = (session, object_watch.as_mut()) {
            let from = Instant::now();
            if let Some(ev) = ow.step(m, *frames) {
                s.event("objects", ev);
            }
            cost.add("objects", from.elapsed());
        }
        // Why operators go down: `rainbow_death` and `first_contact` (see `devenv::casualty`).
        if let (Some(s), Some(pc)) = (session, pawn_count.as_mut()) {
            let from = Instant::now();
            pc.step(m);
            let scanned = Instant::now();
            cost.add("scan", scanned - from);
            for (kind, mut ev) in pc.casualty(m, t4) {
                ev["frame"] = (*frames).into();
                s.event(kind, ev);
            }
            cost.add("casualty", scanned.elapsed());
        }
        if cfg.screenshot_frames.contains(frames)
            && let Some(img) = d3d8::read_back(m)
        {
            screenshots.push((*frames, img));
        }
        if sort_flips.contains(frames) {
            sort_on = !sort_on;
            hle::set_tri_sort(m, sort_on);
            eprintln!("[hle] after frame {frames}: triangle sort {}", if sort_on { "on" } else { "off" });
        }
        if win_api::window::take_screenshot_request(m) {
            mark_wanted = true;
        }
        // A TEST RUN's verdict mark is never debounced: each fail or note needs its own.
        let test_marking = std::mem::take(&mut test_mark);
        if test_marking || (std::mem::take(&mut mark_wanted) && debounce.allow(Instant::now())) {
            let mut written: Option<PathBuf> = None;
            let img = d3d8::read_back(m);
            if let Some(img) = &img {
                let dir = cfg.overlay_dir.join("ScreenShots");
                match save_screenshot(&dir, img) {
                    Ok(p) => eprintln!("screenshot: {}", p.display()),
                    Err(e) => eprintln!("screenshot failed: {e}"),
                }
            }
            if let Some(s) = session {
                marks += 1;
                let stats = stats_on.then(|| stats_second.last());
                let live = live_now(m, *frames, &frame_log, &pad, jitlist.as_ref(), watch.as_ref(), stats, &script_prof, &log_last, &host.last(), pawns_last.as_ref(), object_watch.as_ref().and_then(|w| w.last.as_ref()), feature_log.as_ref().map(Recorder::counts), &keys_json);
                let log = game_log_live(m, &cfg.overlay_dir).unwrap_or_default();
                let lines: Vec<&str> = log.lines().collect();
                let tail = lines[lines.len().saturating_sub(200)..].join("\n");
                let dir = devenv::mark::write_mark(
                    s,
                    marks,
                    *frames,
                    img.as_ref(),
                    &dsound::recent_audio(m),
                    &frame_log.to_csv(),
                    &live,
                    &tail,
                    &d3d8::draw_list_jsonl(m),
                );
                eprintln!("mark {marks}: {}", dir.display());
                written = Some(dir);
            }
            if test_marking && let Some(d) = test_drive.as_mut() {
                d.mark_written(written.as_deref(), session);
            }
        }
        if win_api::window::take_overlay_toggle(m) {
            overlay_on = !overlay_on;
            last_overlay = None;
            if !overlay_on {
                d3d8::set_overlay(m, None);
            }
        }
        let now = Instant::now();
        if overlay_on && last_overlay.is_none_or(|t| now - t >= OVERLAY_EVERY) {
            last_overlay = Some(now);
            let mut lines = devenv::overlay::lines(
                &frame_log.stats(second),
                &dsound::stats(m),
                dsound::latency_target(m) as f64 * 1000.0 / f64::from(dsound::mixer::RATE),
                &pad.status(),
                &format!(
                    "{}  {}  {}  {}",
                    ers3::status_line(m),
                    hudfit::status_line(m),
                    reticle::status_line(m),
                    center_optics::status_line(m)
                ),
                (marks > 0).then_some(marks),
                &window_keys,
            );
            lines.push(hudwide::status_line(m));
            lines.push(backend::panel_line(m, *frames));
            if let Some(w) = &watch {
                lines.extend(w.lines(12));
            }
            if stats_on {
                lines.extend(stats_second.lines(12));
            }
            lines.extend(log_last.overlay_lines());
            let host_line = host.last().line.clone();
            if !host_line.is_empty() {
                lines.push(host_line);
            }
            if let Some(l) = &last_slow_class {
                lines.push(format!("last slow frame {l}"));
            }
            lines.extend(script_prof.lines(12));
            lines.extend(pawns_last.iter().map(devenv::pawn_count::PawnCount::line));
            if let Some((seen, listed)) = feature_log.as_ref().map(Recorder::counts) {
                lines.push(format!("features {seen}/{listed}"));
            }
            if let Some(st) = devenv::logtap::search_state().filter(|st| st["teams"].as_i64().unwrap_or(0) > 0) {
                lines.push(devenv::logtap::search_overlay_line(&st));
            }
            let scale = devenv::overlay::scale_for(&lines, win_api::window::host_size(m));
            d3d8::set_overlay(m, Some(&devenv::overlay::render(&lines, scale)));
        }
        if notice.is_some_and(|t| t.elapsed() >= NOTICE_TIME) {
            notice = None;
            d3d8::set_card(m, None, 0, 0);
        }
        if win_api::window::take_counter_toggle(m) && !fps_counter.toggle() {
            d3d8::set_counter(m, None, 0, 0);
        }
        if fps_counter.is_on()
            && let Some(back) = d3d8::back_buffer_size(m)
        {
            let screen = devenv::fps_counter::Screen {
                back,
                host: win_api::window::host_size(m),
                wide: hudwide::stats(m)
                    .map(|_| (cfg.settings.hud_scale(), cfg.settings.hud_max_aspect())),
            };
            if let Some(c) = fps_counter.frame(
                t5 - started,
                &frame_log,
                win_api::window::is_minimized(m),
                screen,
            ) {
                d3d8::set_counter(m, Some(&c.img), c.x, c.y);
            }
        }
        // The pad's command wheel, redrawn when what it shows changes.
        let view = pad.wheel_view().filter(|v| v.visible);
        if view != wheel_shown {
            wheel_shown = view;
            let host = win_api::window::host_size(m);
            match view {
                Some(v) => {
                    let size = devenv::wheel::size_for(host);
                    let (x, y) = devenv::wheel::position_for(host, size);
                    d3d8::set_wheel(m, Some(&devenv::wheel::render(&v, &wheel_labels, size)), x, y);
                }
                None => d3d8::set_wheel(m, None, 0, 0),
            }
        }
        *frames += 1;
        if let Some(ev) = devenv::start_disk::after_frame(*frames, || session.map_or(0.0, |s| s.elapsed()))
            && let Some(s) = session
        {
            s.event("start_disk", ev);
        }
        if !keep_going {
            break;
        }
    }
    for e in pad.finish() {
        win_api::window::push_event(m, e);
    }
    *test_out = test_drive.map(testrun::drive::Driver::outcome);
    // The last state, even when the run ended within a second of the previous write.
    if let Some(s) = session {
        // The run's last part-second of engine stats.
        if stats_on {
            let times = engine_stats.as_ref().map(|e| e.times()).unwrap_or_default();
            if let Some(mut line) = stats_second.take(&times) {
                line["t"] = s.elapsed().into();
                line["frame"] = (*frames).into();
                line["seconds_per_cycle"] = engine_stats.as_ref().and_then(|e| e.seconds_per_cycle()).into();
                s.append("stats.jsonl", &format!("{line}\n"));
            }
        }
        log_last = devenv::logtap::take_second();
        for (kind, fields) in devenv::logtap::take_search().0 {
            s.event(&kind, fields);
        }
        let stats = stats_on.then(|| stats_second.last());
        let mut live = live_now(m, *frames, &frame_log, &pad, jitlist.as_ref(), watch.as_ref(), stats, &script_prof, &log_last, &host.last(), pawns_last.as_ref(), object_watch.as_ref().and_then(|w| w.last.as_ref()), feature_log.as_ref().map(Recorder::counts), &keys_json);
        live["telemetry_ms"] = cost.json();
        write_live(&background, s, &host, live);
        background.wait();
        // The script profile: the last part-second, then every level's tables.
        for (kind, ev) in script_prof.set_on(m, false, *frames) {
            s.event(kind, ev);
        }
        if script_prof.has_data() {
            s.write_atomic("script-prof.txt", script_prof.report(m).as_bytes());
        }
        // Every hosted function (OS, COM, engine replacements) by calls, most first.
        let mut calls = m.import_calls();
        calls.sort_by_key(|c| std::cmp::Reverse(c.2));
        let text: String = calls
            .iter()
            .map(|(dll, name, n)| format!("{n}\t{dll}!{name}\n"))
            .collect();
        s.write_atomic("host_calls.txt", text.as_bytes());
    }
    input.flush();
    if let Some(j) = jitlist.as_mut() {
        j.save(m);
    }
    // Stop the device before the engine's recording is finished.
    drop(device);
    engine.set_tap(None);
    times.1 = started.elapsed() - times.0;
    *windows = win_api::window::window_list(m);
    guarded(m, |m| game.exit(m))?;
    d3d8::flush_trace(m);
    Ok(0)
}

/// Has `live.json` written by the telemetry's thread, the only one that writes it, with the reading
/// of the machine it took before.
fn write_live(background: &devenv::Background, s: &devenv::Session, host: &devenv::hostmem::HostThread, mut live: serde_json::Value) {
    let (files, host) = (s.files(), host.clone());
    let again = cfg!(windows) && background.is_apart();
    background.run("live", move || {
        host.put_in(&mut live);
        files.write_live(live.to_string().as_bytes(), again);
    });
}

/// Runs `f`; a guest exit becomes `Ok`-like via `ExecError::Exit` mapping by the caller, and an
/// unhandled guest exception carries the engine's own error text (`GErrorHist`).
fn guarded<T>(
    m: &mut Machine,
    f: impl FnOnce(&mut Machine) -> Result<T, ExecError>,
) -> Result<T, ExecError> {
    match f(m) {
        Err(ExecError::UnhandledException { code, eip }) => {
            let hist = winmain::error_history(m).unwrap_or_default();
            Err(ExecError::Host(format!(
                "unhandled guest exception 0x{code:08x} at 0x{eip:08x}: {hist}"
            )))
        }
        r => r,
    }
}

/// The game's own log in the overlay, for diagnostics.
pub fn game_log(overlay: &Path) -> Option<String> {
    std::fs::read(overlay.join("system").join("RavenShield.log"))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The game's log as the game has written it: the file, plus what the engine's log writer
/// still holds in its 4096-byte buffer (it flushes only when full), read from guest memory.
/// A crash or an early exit would otherwise lose up to 4 KB, the last lines before it.
pub fn game_log_live(m: &Machine, overlay: &Path) -> Option<String> {
    let mut text = game_log(overlay)?;
    for (path, pending) in win_api::unflushed_writes(m) {
        let is_log = path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("RavenShield.log"));
        if is_log {
            text.push_str(&String::from_utf8_lossy(&pending));
        }
    }
    Some(text)
}

/// The most of the game's log a session keeps in `game-log.txt`: the whole log up to this size.
pub const GAME_LOG_KEEP: usize = 16 << 20;
/// Past [`GAME_LOG_KEEP`], the part of the log's start that is kept (the boot lines: build,
/// mods, settings); the rest of the budget is the end, where a crash is.
pub const GAME_LOG_HEAD: usize = 1 << 20;

/// `log` bounded to `keep` bytes: whole if it fits, else its first `head` bytes, a line saying
/// how much was cut, and the end. Cuts fall on line breaks.
pub fn bound_log(log: &str, keep: usize, head: usize) -> std::borrow::Cow<'_, str> {
    if log.len() <= keep {
        return log.into();
    }
    let mut h = head.min(log.len());
    while !log.is_char_boundary(h) {
        h -= 1;
    }
    let h = log[..h].rfind('\n').map_or(h, |i| i + 1);
    let mut t = log.len() - keep.saturating_sub(head).min(log.len());
    while !log.is_char_boundary(t) {
        t += 1;
    }
    let t = log[t..].find('\n').map_or(t, |i| t + i + 1).max(h);
    format!(
        "{}[rs3: {} bytes of the game log cut here; kept the first {h} and the last {}]\n{}",
        &log[..h],
        t - h,
        log.len() - t,
        &log[t..]
    )
    .into()
}

/// The next free `rs3-NNNN.png` in `dir`.
pub fn next_shot_path(dir: &Path) -> PathBuf {
    (1..)
        .map(|n| dir.join(format!("rs3-{n:04}.png")))
        .find(|p| !p.exists())
        .expect("a free name")
}

/// Saves `img` as the next PNG in `dir` (created if missing); returns its path.
pub fn save_screenshot(dir: &Path, img: &Image) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = next_shot_path(dir);
    save_png(&path, img)?;
    Ok(path)
}

/// Writes `img` as a PNG.
pub fn save_png(path: &Path, img: &Image) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    write_png(std::io::BufWriter::new(file), img)
}

fn write_png(mut to: impl std::io::Write, img: &Image) -> Result<(), String> {
    let mut enc = png::Encoder::new(&mut to, img.w, img.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&img.rgba).map_err(|e| e.to_string())?;
    // Dropped instead, the writer and the buffer below it would lose the errors of their last bytes.
    w.finish().map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod session_file_tests {
    use super::*;

    /// A disk with room for this many more bytes.
    struct Full(usize);

    impl std::io::Write for Full {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            let n = b.len().min(self.0);
            self.0 -= n;
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_png_cut_short_at_any_byte_is_an_error() {
        let img = Image { w: 2, h: 2, rgba: vec![7; 16] };
        let mut whole = Vec::new();
        write_png(&mut whole, &img).unwrap();
        for room in 0..whole.len() {
            assert!(write_png(Full(room), &img).is_err(), "{room} of {} bytes", whole.len());
            // The bytes still buffered at the end count too.
            let buffered = std::io::BufWriter::new(Full(room));
            assert!(write_png(buffered, &img).is_err(), "buffered, {room} bytes");
        }
        assert!(write_png(Full(whole.len()), &img).is_ok());
    }

    #[test]
    fn a_failed_feature_write_does_not_stop_the_crash_report() {
        let d = tempfile::tempdir().unwrap();
        let session = devenv::Session::create(d.path(), 5);
        // A folder in its place: the rename onto it fails.
        std::fs::create_dir_all(session.path("features.json/x")).unwrap();
        devenv::features::Features::new(Vec::new()).write(&session);
        assert!(session.is_off());
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        let cfg = PlayConfig::new(d.path(), d.path().join("overlay"));
        // Players send it in: it does not name them.
        let home = ["HOME", "USERPROFILE"]
            .iter()
            .find_map(|k| std::env::var(k).ok())
            .expect("a home folder");
        let error = format!("guest fault in {home}/Games/Maps/Peaks.rsm");
        let crash = write_crash(&mut m, &cfg, &session, &error, &[], 7);
        let text = std::fs::read_to_string(crash).expect("crash.txt");
        assert!(text.contains("guest fault"), "{text}");
        assert!(
            !text.contains(&home) && text.contains("<home>/Games/Maps/Peaks.rsm"),
            "{text}"
        );
    }
}

#[cfg(test)]
mod start_mod_tests {
    use super::*;

    #[test]
    fn fixed_fps_gives_a_constant_engine_delta() {
        assert_eq!(fixed_dt_from("60"), Some(1.0 / 60.0));
        assert_eq!(fixed_dt_from(" 40 "), Some(0.025));
        assert_eq!(fixed_dt_from("0"), None);
        assert_eq!(fixed_dt_from("1"), None, "below 4 fps the engine's own clamp (0.25 s) would bite");
        assert_eq!(fixed_dt_from("x"), None);
        assert_eq!(fixed_dt_from(""), None);
    }

    #[test]
    fn rs3_seed_fixes_the_engines_random_seed_unless_a_replay_brings_one() {
        assert_eq!(start_seed(None, Some("12345")), Some(12345));
        assert_eq!(start_seed(None, Some(" 7 ")), Some(7));
        assert_eq!(start_seed(Some(99), Some("12345")), Some(99), "a replay's recorded seed wins");
        assert_eq!(start_seed(None, None), None);
        assert_eq!(start_seed(None, Some("x")), None);
        assert_eq!(start_seed(None, Some("0")), None, "0 is the hook's 'no override'");
        assert_eq!(start_seed(None, Some("4294967296")), None, "not a u32");
    }

    #[test]
    fn audio_steps_with_the_frame_delta_only_without_a_device_and_with_a_given_delta() {
        assert!(stepped_audio(false, Some(0.05)), "no device, a fixed delta: step the mixer");
        // A replay without RS3_FIXED_FPS has recorded deltas but keeps the host clock's audio.
        assert!(!stepped_audio(false, None), "no fixed delta: the mixer follows the host clock");
        assert!(!stepped_audio(true, Some(0.05)), "a device mixes on its own clock");
    }

    #[test]
    fn toggle_peek_reads_the_input_modes_ini() {
        assert!(toggle_peek_in("[R6InputModes.R6InputSettings]\r\nbHoldAim=False\r\nbTogglePeek=True\r\n"));
        assert!(!toggle_peek_in("[R6InputModes.R6InputSettings]\nbHoldAim=True\nbTogglePeek=False\n"));
        assert!(!toggle_peek_in("bHoldAim=True"));
    }

    #[test]
    fn hold_aim_reads_the_input_modes_ini() {
        assert!(hold_aim_in("[R6InputModes.R6InputSettings]\r\nbHoldAim=True\r\n"));
        assert!(!hold_aim_in("[R6InputModes.R6InputSettings]\nbHoldAim=False\n"));
        assert!(!hold_aim_in(""));
    }
    #[test]
    fn tactical_sprint_reads_the_handling_ini() {
        let ini = "[R6ModernHandling.R6ModernHandlingActor]\r\nbTacticalSprint=True\r\nRunDoubleTapSeconds=0.30\r\n";
        assert_eq!(tactical_sprint_in(ini), Some(0.30));
        assert_eq!(tactical_sprint_in("bTacticalSprint=False\nRunDoubleTapSeconds=0.30\n"), None);
        assert_eq!(tactical_sprint_in("RunDoubleTapSeconds=0.9\n"), Some(0.5));
        assert_eq!(tactical_sprint_in("RunDoubleTapSeconds=0.05\n"), Some(0.15));
        assert_eq!(tactical_sprint_in("RunDoubleTapSeconds=oops\n"), Some(0.30));
    }
    #[test]
    fn the_rose_key_override_names_a_key_or_the_placeholder() {
        assert_eq!(rose_key_from("default"), Some(rs3_pad::Key::F6));
        assert_eq!(rose_key_from("F7"), Some(rs3_pad::Key::F7));
        assert_eq!(rose_key_from("nope"), None);
    }


    use std::fs;

    #[test]
    fn an_lb_tap_event_keeps_its_name_and_carries_the_tap_kind_apart() {
        let single = rs3_pad::mapper::LbNote { clock: 1.0, double: false, gap_secs: 0.25 };
        let v = lb_tap_fields(12706, &single);
        assert!(v.get("kind").is_none(), "a `kind` field would replace the event's name: {v}");
        assert_eq!(v["tap_kind"], "single");
        assert_eq!(v["frame"], 12706);
        assert_eq!(v["gap_ms"], 250.0);
        let double = rs3_pad::mapper::LbNote { clock: 1.0, double: true, gap_secs: 0.1 };
        assert_eq!(lb_tap_fields(1, &double)["tap_kind"], "double");
    }

    #[test]
    fn the_squad_commands_are_there_with_the_smart_target_layer_or_twis_console() {
        let (game, overlay) = dirs("squad");
        fs::write(game.join("System/RavenShield.ini"), "[Engine.Engine]\nPlayerConsole=R6Game.R6Console\n").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        assert!(!squad_commands(&cfg));
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        cfg.layers = vec![layer];
        assert!(squad_commands(&cfg), "the smart-target layer has its own");
        assert!(!advanced_console(&cfg), "and the console is the game's");
    }

    #[test]
    fn the_advanced_console_is_active_only_when_the_profile_ini_names_it() {
        let (game, overlay) = dirs("adv");
        let cfg = PlayConfig::new(&game, &overlay);
        fs::write(game.join("System/RavenShield.ini"), "[Engine.Engine]\nPlayerConsole=R6Game.R6Console\n").unwrap();
        assert!(!advanced_console(&cfg));
        fs::create_dir_all(overlay.join("system")).unwrap();
        fs::write(
            overlay.join("system/RavenShield.ini"),
            "[Engine.Engine]\r\nPlayerConsole=AdvancedCommands.AdvancedConsole\r\n",
        )
        .unwrap();
        assert!(advanced_console(&cfg), "the overlay's copy wins");
    }

    fn dirs(tag: &str) -> (PathBuf, PathBuf) {
        let b = std::env::temp_dir().join(format!("rs3-startmod-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&b);
        let (game, overlay) = (b.join("game"), b.join("overlay"));
        fs::create_dir_all(game.join("System")).unwrap();
        fs::create_dir_all(game.join("Mods")).unwrap();
        fs::create_dir_all(&overlay).unwrap();
        (game, overlay)
    }

    const INI: &str = "[OpenRVS.OpenMods]\r\nForceStartMod=\r\n";

    #[test]
    fn a_found_mod_is_written_to_the_overlay_openrvs_ini() {
        let (game, overlay) = dirs("found");
        fs::write(game.join("System/openrvs.ini"), INI).unwrap();
        // The file is named differently from its keyword, as in the community pack.
        fs::write(game.join("Mods/IronWrath2.mod"), "[Engine.R6Mod]\r\nm_szKeyword=IronWrath\r\n").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("ironwrath".into());
        seed_start_mod(&cfg).unwrap();
        assert_eq!(
            fs::read_to_string(overlay.join("System/openrvs.ini")).unwrap(),
            "[OpenRVS.OpenMods]\r\nForceStartMod=IronWrath\r\n"
        );
        assert_eq!(fs::read_to_string(game.join("System/openrvs.ini")).unwrap(), INI);
    }

    /// What makes a folder one of our layers that can play: the marker and the package.
    fn layer_of_ours(dir: &Path, marker: &str, package: &str) {
        let system = ini_seed::find_ci(dir, &["system"]).unwrap_or_else(|| dir.join("System"));
        fs::create_dir_all(&system).unwrap();
        fs::write(system.join(package), "x").unwrap();
        fs::write(dir.join(marker), "x").unwrap();
    }

    /// A game with `SupplyDrop.mod` and a smart-target layer with `strings` as its `SmartTarget.int`.
    fn strings_cfg(tag: &str, strings: &[u8]) -> (PlayConfig, PathBuf) {
        let (game, overlay) = dirs(tag);
        fs::write(game.join("Mods/SupplyDrop.mod"), "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\n").unwrap();
        let layer = game.parent().unwrap().join("layer");
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        fs::write(layer.join("System/SmartTarget.int"), strings).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.start_mod = Some("SupplyDrop".into());
        (cfg, overlay.join("Mods/SupplyDrop/System/SmartTarget.int"))
    }

    #[test]
    fn the_strings_a_player_changed_in_the_overlay_stay() {
        let (cfg, file) = strings_cfg("int-kept", b"one");
        let strings = cfg.layers[0].join("System/SmartTarget.int");
        seed_smart_target(&cfg).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"one");
        fs::write(&strings, "two").unwrap();
        seed_smart_target(&cfg).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two", "ours and unchanged: brought up to date");
        fs::write(&file, "my words").unwrap();
        for text in ["two", "three"] {
            fs::write(&strings, text).unwrap();
            seed_smart_target(&cfg).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"my words", "the player's");
        }
        fs::remove_file(&file).unwrap();
        seed_smart_target(&cfg).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"three", "gone: written again");
    }

    #[test]
    fn strings_from_before_the_note_are_ours_only_when_we_shipped_them() {
        let shipped = include_bytes!("../../../data/prebuilt/SmartTarget.int");
        let crlf = String::from_utf8_lossy(shipped).replace('\n', "\r\n").into_bytes();
        for (old, ours) in [(shipped.to_vec(), true), (crlf, true), (b"my words".to_vec(), false)] {
            let (cfg, file) = strings_cfg("int-old", b"new");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, &old).unwrap();
            seed_smart_target(&cfg).unwrap();
            assert_eq!(fs::read(&file).unwrap() == b"new", ours, "{}", String::from_utf8_lossy(&old[..8]));
        }
    }

    /// The note names only the text we wrote last: an older one that the player puts back is his choice.
    #[test]
    fn an_older_text_that_the_player_puts_back_stays() {
        let (cfg, file) = strings_cfg("int-back", b"one");
        let strings = cfg.layers[0].join("System/SmartTarget.int");
        for text in ["one", "two"] {
            fs::write(&strings, text).unwrap();
            seed_smart_target(&cfg).unwrap();
        }
        fs::write(&file, "one").unwrap();
        fs::write(&strings, "three").unwrap();
        seed_smart_target(&cfg).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"one", "his");
    }

    /// A write that was cut short between the note and the text: the next start is done with both.
    #[test]
    fn a_note_that_names_two_texts_is_put_right() {
        let (cfg, file) = strings_cfg("int-cut", b"new");
        let print = |t: &str| format!("{:016x}\n", ini_seed::fingerprint(t.as_bytes()));
        let note = file.with_file_name("SmartTarget.int.rs3-seed");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        for there in ["old", "new"] {
            fs::write(&file, there).unwrap();
            fs::write(&note, print("old") + &print("new")).unwrap();
            seed_smart_target(&cfg).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"new");
            assert_eq!(fs::read_to_string(&note).unwrap(), print("new"), "{there}");
        }
    }

    /// A link in the place of the strings is the player's, also in another letter case and when nothing is at its end.
    #[cfg(unix)]
    #[test]
    fn a_link_for_the_strings_is_never_replaced() {
        for name in ["SmartTarget.int", "smarttarget.INT"] {
            for (there, packs_own) in [(true, false), (false, false), (false, true)] {
                let (mut cfg, file) = strings_cfg("int-link", b"one");
                if packs_own {
                    let pack = cfg.game_dir.parent().unwrap().join("pack");
                    fs::create_dir_all(pack.join("Mods/SupplyDrop/System")).unwrap();
                    fs::write(pack.join("Mods/SupplyDrop/System/SmartTarget.int"), "theirs").unwrap();
                    cfg.layers.insert(0, pack);
                }
                let target = cfg.game_dir.parent().unwrap().join("my.int");
                if there {
                    // Even with our own text at its end.
                    fs::write(&target, "one").unwrap();
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file.with_file_name("SmartTarget.int.rs3-seed"), format!("{:016x}\n", ini_seed::fingerprint(b"one"))).unwrap();
                    fs::write(cfg.layers[0].join("System/SmartTarget.int"), "two").unwrap();
                }
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                let link = file.with_file_name(name);
                std::os::unix::fs::symlink(&target, &link).unwrap();
                seed_smart_target(&cfg).unwrap();
                let case = format!("{name}, target there: {there}, a pack's own: {packs_own}");
                assert!(fs::symlink_metadata(&link).unwrap().is_symlink(), "replaced: {case}");
                assert_eq!(target.exists(), there, "written through the link: {case}");
                if name != "SmartTarget.int" {
                    assert!(fs::symlink_metadata(&file).is_err(), "a second one beside it: {case}");
                }
            }
        }
    }

    /// An overlay in the game folder, or around it, is refused before the first note or file goes there.
    #[test]
    fn nothing_is_written_to_an_overlay_that_overlaps_the_game() {
        for overlay in ["game", "game/play", "."] {
            let (game, _) = dirs("overlap");
            let base = game.parent().unwrap().to_path_buf();
            let mut cfg = PlayConfig::new(&game, base.join(overlay));
            let system = cfg.overlay_dir.join("System");
            fs::create_dir_all(&system).unwrap();
            fs::write(system.join("RavenShield.ini"), "[Engine.Engine]\r\n").unwrap();
            cfg.layers = vec![base.join("layer")];
            let before = fs::read_dir(&system).unwrap().count();
            assert!(open_overlay(&cfg, None).is_err(), "{overlay}");
            assert_eq!(fs::read_dir(&system).unwrap().count(), before, "written before the check: {overlay}");
        }
    }

    /// Opening a named pipe without a writer would wait for ever, in the layer and in the overlay.
    #[cfg(unix)]
    #[test]
    fn a_pipe_for_the_strings_does_not_hold_up_the_start() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for in_overlay in [false, true] {
                let (cfg, file) = strings_cfg("int-pipe", b"new");
                let pipe = if in_overlay { file } else { cfg.layers[0].join("System/SmartTarget.int") };
                fs::create_dir_all(pipe.parent().unwrap()).unwrap();
                let _ = fs::remove_file(&pipe);
                assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
                tx.send(seed_smart_target(&cfg).is_ok()).unwrap();
            }
        });
        for _ in 0..2 {
            assert!(rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the start waits for a pipe"));
        }
    }

    /// A pack that has a SmartTarget package itself: off takes out what our layer put into the overlay, and leaves
    /// what the pack's own files name.
    #[test]
    fn off_takes_our_entries_out_also_when_the_pack_has_the_package() {
        for own in [false, true] {
            let (game, overlay) = dirs(if own { "pack-own" } else { "pack-bare" });
            let pack = game.parent().unwrap().join("pack");
            for d in ["Mods", "System"] {
                fs::create_dir_all(pack.join(d)).unwrap();
            }
            fs::write(pack.join("System/SmartTarget.u"), "theirs").unwrap();
            let mut m = "[Engine.R6Mod]\r\nm_szKeyword=X\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n".to_string();
            if own {
                m = smarttarget::with_server_actor(&m).unwrap();
            }
            fs::write(pack.join("Mods/X.mod"), &m).unwrap();
            fs::write(game.join("System/openrvs.ini"), "bUseMPModsInSinglePlayer=True\r\n").unwrap();
            let layer = game.parent().unwrap().join("layer");
            layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
            let mut cfg = PlayConfig::new(&game, &overlay);
            cfg.start_mod = Some("X".into());
            cfg.layers = vec![pack.clone(), layer];
            seed_smart_target(&cfg).unwrap();
            cfg.layers.pop();
            seed_smart_target(&cfg).unwrap();
            let left = fs::read_to_string(overlay.join("Mods/X.mod")).unwrap();
            assert_eq!(left.contains(smarttarget::ACTOR), own, "{left}");
        }
    }

    /// The squads' part of a start, with the layers that a start would mount.
    fn squad_start(data: &Path, game: &Path, overlay: &Path) -> Vec<String> {
        let p = modprofile::ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec!["pack".into()],
            ..modprofile::ModProfile::vanilla()
        };
        let none = Default::default();
        let around = builtin_layers::Around { overlay, game: Some((game, &none)) };
        let mut cfg = PlayConfig::new(game, overlay);
        cfg.layers = builtin_layers::play_layers_in(&p, data, true, around).unwrap();
        cfg.start_mod = Some("SupplyDrop".into());
        follow_pack_squad_ai(&cfg).unwrap();
        seed_smart_target(&cfg).unwrap();
        seed_ect_fix(&cfg).unwrap();
        note_pack_squad_ai(&cfg).unwrap();
        cfg.layers.iter().map(|l| l.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_packs_new_squad_ai_is_not_hidden_by_our_old_copy_of_its_mod_file() {
        let (game, overlay) = dirs("new-ai");
        let data = game.parent().unwrap().join("data");
        let pack = data.join("mods/pack/Mods");
        fs::create_dir_all(&pack).unwrap();
        let text = |ai: &str| {
            format!("[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI={ai}\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n")
        };
        let copy = overlay.join("Mods/SupplyDrop.mod");
        let ai = || {
            let t = fs::read_to_string(&copy).unwrap();
            t.lines().find_map(|l| l.strip_prefix("m_DefaultRainbowAI=").map(str::to_string)).unwrap()
        };
        let with_fix = ["pack", "smart-target", "ect-fix"];
        fs::write(pack.join("SupplyDrop.mod"), text(ectfix::ECT_AI)).unwrap();
        assert_eq!(squad_start(&data, &game, &overlay), with_fix);
        assert_eq!(ai(), ectfix::FIX_AI);
        let mine = fs::read_to_string(&copy).unwrap().replace("X.Y\r\n", "X.Y\r\nServerActors=My.Actor\r\n");
        fs::write(&copy, mine).unwrap();
        // The pack changes its squad AI, and back.
        for (packs, wants, layers) in [
            ("NewAI.Squad", "NewAI.Squad", &with_fix[..2]),
            ("NewerAI.Squad", "NewerAI.Squad", &with_fix[..2]),
            (ectfix::ECT_AI, ectfix::FIX_AI, &with_fix[..]),
        ] {
            fs::write(pack.join("SupplyDrop.mod"), text(packs)).unwrap();
            assert_eq!(squad_start(&data, &game, &overlay), layers, "{packs}");
            assert_eq!(ai(), wants);
            assert!(fs::read_to_string(&copy).unwrap().contains("ServerActors=My.Actor"), "his other changes stay");
        }
        // Another class in the overlay is the player's own choice: the game reads it, so it decides.
        fs::write(&copy, text("Mine.Squad")).unwrap();
        for packs in [ectfix::ECT_AI, "NewAI.Squad"] {
            fs::write(pack.join("SupplyDrop.mod"), text(packs)).unwrap();
            assert_eq!(squad_start(&data, &game, &overlay), with_fix[..2], "{packs}");
            assert_eq!(ai(), "Mine.Squad");
        }
        // Also when it is Elite Counter-Terror's on a pack that has another.
        fs::write(&copy, text(ectfix::ECT_AI)).unwrap();
        for _ in 0..2 {
            assert_eq!(squad_start(&data, &game, &overlay), with_fix);
            assert_eq!(ai(), ectfix::FIX_AI);
        }
    }

    /// The game's files are in the code page of the player's Windows, and the pack may write UTF-8 too: every byte
    /// that is not in our lines stays, through starts with and without our layers.
    #[test]
    fn our_lines_in_a_mod_file_change_no_other_byte() {
        let (game, overlay) = dirs("mod-bytes");
        let data = game.parent().unwrap().join("data");
        let pack = data.join("mods/pack/Mods");
        fs::create_dir_all(&pack).unwrap();
        let text = |ai: &str| {
            let t = format!("[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_szDisplayName=Op\u{e9}ration\r\nm_DefaultRainbowAI={ai}\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n");
            keys::ini::encoded(&t, false)
        };
        let copy = overlay.join("Mods/SupplyDrop.mod");
        let has_name = |at: &str| {
            let now = fs::read(&copy).unwrap();
            assert!(now.windows(9).any(|w| w == b"Op\xe9ration"), "{at}: {}", String::from_utf8_lossy(&now));
        };
        fs::write(pack.join("SupplyDrop.mod"), text(ectfix::ECT_AI)).unwrap();
        squad_start(&data, &game, &overlay);
        has_name("our layers on");
        fs::write(pack.join("SupplyDrop.mod"), text("NewAI.Squad")).unwrap();
        // A write that fails leaves the old copy.
        let old = fs::read(&copy).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![data.join("mods/pack")];
        cfg.start_mod = Some("SupplyDrop".into());
        assert!(setup::copy::fail_writes_of("SupplyDrop.mod", || follow_pack_squad_ai(&cfg)).is_err());
        assert_eq!(fs::read(&copy).unwrap(), old);
        squad_start(&data, &game, &overlay);
        has_name("the pack has another squad AI");
        fs::write(&copy, text(ectfix::FIX_AI)).unwrap();
        seed_smart_target(&cfg).unwrap();
        seed_ect_fix(&cfg).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), text(ectfix::ECT_AI), "our layers off");
        // UTF-16, as the game writes a file with letters that the code page lacks.
        let wide = |b: Vec<u8>| keys::ini::encoded(&keys::ini::decoded(&b).0.replace('\u{e9}', "\u{3ad}"), true);
        fs::write(&copy, wide(text(ectfix::FIX_AI))).unwrap();
        seed_ect_fix(&cfg).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), wide(text(ectfix::ECT_AI)));
    }

    /// The pack drops its squad AI line, and sets one again: our copy follows, also with ECT's, whose place our patch
    /// had taken. A line that the player set or took out stays as he left it.
    #[test]
    fn a_pack_that_drops_or_newly_sets_its_squad_ai_is_followed() {
        let (game, overlay) = dirs("drop-ai");
        let data = game.parent().unwrap().join("data");
        let pack = data.join("mods/pack/Mods");
        fs::create_dir_all(&pack).unwrap();
        let text = |ai: Option<&str>| {
            let line = ai.map_or("//m_DefaultRainbowAI=Old.Squad\r\n".into(), |a| format!("m_DefaultRainbowAI={a}\r\n"));
            format!("[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\n{line}[Engine.GameEngine]\r\nServerActors=X.Y\r\n")
        };
        let packs = |ai: Option<&str>| fs::write(pack.join("SupplyDrop.mod"), text(ai)).unwrap();
        let copy = overlay.join("Mods/SupplyDrop.mod");
        let copys = || fs::read_to_string(&copy).unwrap();
        let ai = || copys().lines().find_map(|l| l.strip_prefix("m_DefaultRainbowAI=").map(str::to_string));
        let with_fix = ["pack", "smart-target", "ect-fix"];
        let start = || squad_start(&data, &game, &overlay);
        packs(None);
        assert_eq!(start(), with_fix[..2]);
        assert_eq!(ai(), None);
        fs::write(&copy, copys().replace("X.Y\r\n", "X.Y\r\nServerActors=My.Actor\r\n")).unwrap();
        for (now, wants, layers) in [
            (Some(ectfix::ECT_AI), Some(ectfix::FIX_AI), &with_fix[..]),
            (None, None, &with_fix[..2]),
            (Some("NewAI.Squad"), Some("NewAI.Squad"), &with_fix[..2]),
            (None, None, &with_fix[..2]),
        ] {
            packs(now);
            for _ in 0..2 {
                assert_eq!(start(), layers, "{now:?}");
                assert_eq!(ai().as_deref(), wants, "{now:?}");
            }
            let t = copys();
            assert!(t.contains("ServerActors=My.Actor") && t.contains("//m_DefaultRainbowAI=Old.Squad"), "{t}");
            let section = &t[..t.find("[Engine.GameEngine]").unwrap()];
            assert_eq!(section.contains("\nm_DefaultRainbowAI="), wants.is_some(), "in its section: {t}");
        }
        // He sets one himself on a pack that has none, then the pack gets one.
        for his in ["Mine.Squad", ectfix::ECT_AI] {
            packs(None);
            fs::write(&copy, text(Some(his))).unwrap();
            let set = if his == ectfix::ECT_AI { ectfix::FIX_AI } else { his };
            for now in [None, None, Some("NewAI.Squad"), None] {
                packs(now);
                start();
                assert_eq!(ai().as_deref(), Some(set), "{now:?}");
            }
        }
        // He takes the pack's out.
        packs(Some("NewAI.Squad"));
        fs::write(&copy, text(Some("NewAI.Squad"))).unwrap();
        start();
        fs::write(&copy, text(None)).unwrap();
        for now in ["NewAI.Squad", "NewerAI.Squad"] {
            packs(Some(now));
            start();
            assert_eq!(ai(), None, "{now}");
        }
    }

    /// A smart-target layer plus a layer with the Community Edition's Dynamic Ops settings.
    fn dynops_cfg(tag: &str, key: &str) -> (PathBuf, PathBuf, PathBuf, PlayConfig) {
        let (game, overlay) = dirs(tag);
        let st = game.parent().unwrap().join("st");
        fs::create_dir_all(&st).unwrap();
        layer_of_ours(&st, smarttarget::MARKER_FILE, "SmartTarget.u");
        let ce = game.parent().unwrap().join("ce");
        fs::create_dir_all(ce.join("system")).unwrap();
        fs::write(
            ce.join("system/DynamicOps.ini"),
            format!("[R6DynamicOps.DynamicSettings]\r\nDefusalBombSeparation=650.0\r\nComplianceKey={key}\r\nX=1\r\n"),
        )
        .unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![ce.clone(), st];
        (game, overlay, ce, cfg)
    }

    /// Dynamic Ops Compliance takes V; H stays All Teams Hold.
    #[test]
    fn the_dynamic_ops_compliance_key_moves_off_h_in_the_overlay_only() {
        let (_game, overlay, ce, cfg) = dynops_cfg("dynops-h", "IK_H");
        seed_dynamic_ops(&cfg).unwrap();
        let out = fs::read_to_string(overlay.join("System/DynamicOps.ini")).unwrap();
        assert_eq!(out, "[R6DynamicOps.DynamicSettings]\r\nDefusalBombSeparation=650.0\r\nComplianceKey=IK_V\r\nX=1\r\n");
        assert!(fs::read_to_string(ce.join("system/DynamicOps.ini")).unwrap().contains("ComplianceKey=IK_H"), "the layer is untouched");
        assert_eq!(smarttarget::COMPLY_KEY.ini_name(), "V");
    }

    #[test]
    fn a_players_own_compliance_key_is_left_alone() {
        let (_game, overlay, _ce, cfg) = dynops_cfg("dynops-own", "IK_J");
        seed_dynamic_ops(&cfg).unwrap();
        assert!(!overlay.join("System/DynamicOps.ini").exists(), "a key other than H is the player's");
        // The overlay's own copy with another key stays too.
        fs::create_dir_all(overlay.join("System")).unwrap();
        let mine = "[R6DynamicOps.DynamicSettings]\r\nComplianceKey=IK_K\r\n";
        fs::write(overlay.join("System/DynamicOps.ini"), mine).unwrap();
        let (_g2, _o2, ce2, mut cfg2) = dynops_cfg("dynops-own2", "IK_H");
        cfg2.overlay_dir = overlay.clone();
        let _ = ce2;
        seed_dynamic_ops(&cfg2).unwrap();
        assert_eq!(fs::read_to_string(overlay.join("System/DynamicOps.ini")).unwrap(), mine);
    }

    #[test]
    fn no_dynamic_ops_ini_writes_nothing() {
        let (game, overlay) = dirs("dynops-none");
        let st = game.parent().unwrap().join("st");
        fs::create_dir_all(&st).unwrap();
        layer_of_ours(&st, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![st];
        seed_dynamic_ops(&cfg).unwrap();
        assert!(!overlay.join("System").exists() || !overlay.join("System/DynamicOps.ini").exists());
    }

    /// A smart-target + ECT-fix profile: the overlay's user.ini (started from the layer's) gets
    /// ECT's radio silence on NumPad8, and Pre-Recorded Messages moves from V to I (Comply's key).
    #[test]
    fn ect_radio_silence_gets_numpad8_in_the_overlay_profile() {
        let (game, overlay) = dirs("radio");
        let st = game.parent().unwrap().join("st");
        fs::create_dir_all(&st).unwrap();
        layer_of_ours(&st, smarttarget::MARKER_FILE, "SmartTarget.u");
        let fix = game.parent().unwrap().join("fix");
        fs::create_dir_all(fix.join("Save/Profiles")).unwrap();
        layer_of_ours(&fix, ectfix::MARKER_FILE, "ECTFix.u");
        fs::write(fix.join("Save/Profiles/user.ini"), "[Engine.Input]\r\nI=\r\nNumPad8=\r\nV=PreRecMessages\r\n").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![fix.clone(), st];
        seed_keys(&cfg);
        let out = fs::read_to_string(overlay.join("Save/Profiles/user.ini")).unwrap();
        assert!(out.contains("NumPad8=ToggleRadioSilence\r\n"), "{out}");
        assert!(out.contains("I=PreRecMessages\r\n") && out.contains("V=\r\n"), "{out}");
        assert_eq!(keys::functions::standard(smarttarget::RADIO_SILENCE_ACTION).ini_name(), "NumPad8");
        // Without the ECT fix layer: no radio silence bind.
        let (g2, o2) = dirs("radio-off");
        fs::create_dir_all(g2.join("Save/Profiles")).unwrap();
        fs::write(g2.join("Save/Profiles/user.ini"), "[Engine.Input]\r\nI=\r\nNumPad8=\r\nV=PreRecMessages\r\n").unwrap();
        let st2 = g2.parent().unwrap().join("st");
        fs::create_dir_all(&st2).unwrap();
        layer_of_ours(&st2, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut c2 = PlayConfig::new(&g2, &o2);
        c2.layers = vec![st2];
        seed_keys(&c2);
        assert!(fs::read_to_string(o2.join("Save/Profiles/user.ini")).unwrap().contains("NumPad8=\r\n"));
    }

    /// The team and gun menu keys (F7 and F8 were the defaults) that [`seed_keys`] leaves in
    /// a profile with `input` as its `[Engine.Input]` (of its lines only), and the ones the pad then sends.
    fn menu_keys(tag: &str, input: &str) -> (String, [Option<rs3_pad::layout::Target>; 2]) {
        let (game, overlay) = dirs(tag);
        let st = game.parent().unwrap().join("st");
        fs::create_dir_all(&st).unwrap();
        layer_of_ours(&st, smarttarget::MARKER_FILE, "SmartTarget.u");
        fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        let file = overlay.join("Save/Profiles/user.ini");
        let old = format!("[Engine.Input]\r\n{input}");
        fs::write(&file, &old).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![st];
        seed_keys(&cfg);
        let text = fs::read_to_string(file).unwrap();
        let l = rs3_pad::layout::Layout::default_rs3().with_mods(&text);
        let text = text.split_inclusive('\n').filter(|l| old.contains(l.split('=').next().unwrap())).collect();
        (text, [l.team_rose, l.gun_rose].map(|b| b.map(|b| b.target)))
    }

    fn key(name: &str) -> Option<rs3_pad::layout::Target> {
        rs3_pad::Key::from_ini_name(name).map(rs3_pad::layout::Target::Key)
    }

    /// F7 and F8 open the Community Edition 2.6 pack's own editors, so a new profile gets other keys.
    #[test]
    fn a_new_profile_gets_menu_keys_the_pack_does_not_read() {
        let (text, pad) = menu_keys("menu-new", "F7=\r\nF8=\r\nSingleQuote=\r\nGreyStar=\r\n");
        assert_eq!(text, "[Engine.Input]\r\nF7=\r\nF8=\r\nSingleQuote=SmartTeamRose\r\nGreyStar=SmartGunRose\r\n");
        assert!(pad.iter().all(Option::is_some));
        assert_eq!(pad, [key("SingleQuote"), key("GreyStar")]);
    }

    /// A profile that has the menus on F7 and F8, from an earlier version or by the player's hand,
    /// stays as it is.
    #[test]
    fn a_profile_with_the_menus_on_f7_and_f8_keeps_them() {
        let old = "F7=SmartTeamRose\r\nF8=SmartGunRose\r\nSingleQuote=\r\nGreyStar=\r\n";
        let (text, pad) = menu_keys("menu-old", old);
        assert_eq!(text, format!("[Engine.Input]\r\n{old}"));
        assert_eq!(pad, [key("F7"), key("F8")]);
    }

    /// The player's own bindings on the new keys stay. The menu then has no key: the pack reads the old one.
    #[test]
    fn a_taken_menu_key_leaves_the_menu_without_one() {
        let (text, pad) = menu_keys("menu-taken", "F7=\r\nF8=Talk\r\nSingleQuote=TeamTalk\r\nGreyStar=\r\n");
        assert_eq!(text, "[Engine.Input]\r\nF7=\r\nF8=Talk\r\nSingleQuote=TeamTalk\r\nGreyStar=SmartGunRose\r\n");
        assert_eq!(pad, [None, key("GreyStar")]);
    }

    /// Pre-Recorded Messages moves off V only when V still holds it and I is free; the player's own
    /// binds stay.
    #[test]
    fn prerecorded_messages_move_to_i_only_from_a_stock_v() {
        use profile_ini::move_binding;
        let stock = "[Engine.Input]\r\nI=\r\nV=PreRecMessages\r\n";
        assert_eq!(move_binding(stock, "V", "I", "PreRecMessages").as_deref(), Some("[Engine.Input]\r\nI=PreRecMessages\r\nV=\r\n"));
        assert_eq!(move_binding("[Engine.Input]\r\nI=Inventory\r\nV=PreRecMessages\r\n", "V", "I", "PreRecMessages"), None, "I is taken");
        assert_eq!(move_binding("[Engine.Input]\r\nI=\r\nV=Talk\r\n", "V", "I", "PreRecMessages"), None, "V is the player's");
    }

    #[test]
    fn a_smart_target_layer_points_the_root_at_itself_in_the_active_mods_defines_file() {
        let (game, overlay) = dirs("smart");
        fs::write(game.join("Mods/SupplyDrop.mod"), "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_szMenuDefinesFile=SDDefines\r\n").unwrap();
        let defs = "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\n";
        fs::write(game.join("System/SDDefines.ini"), defs).unwrap();
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_smart_target(&cfg).unwrap();
        assert_eq!(
            fs::read_to_string(overlay.join("System/SDDefines.ini")).unwrap(),
            defs.replace("R6Menu.R6MenuInGameRootWindow", "SmartTarget.SmartTargetRoot")
        );
        assert_eq!(fs::read_to_string(game.join("System/SDDefines.ini")).unwrap(), defs);
        // Without the layer nothing is written.
        fs::remove_file(overlay.join("System/SDDefines.ini")).unwrap();
        seed_smart_target(&PlayConfig::new(&game, &overlay)).unwrap();
        assert!(!overlay.join("System/SDDefines.ini").exists());
    }

    /// `squad_orders = off` after a start with it on: nothing in the overlay names our classes.
    #[test]
    fn turning_the_smart_target_layer_off_takes_its_entries_out_of_the_overlay() {
        for openrvs in [false, true] {
            let (game, overlay) = dirs(if openrvs { "smart-off-rvs" } else { "smart-off" });
            let m = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_szMenuDefinesFile=SDDefines\r\n[Engine.GameEngine]\r\nServerActors=X.Y\r\n";
            fs::write(game.join("Mods/SupplyDrop.mod"), m).unwrap();
            let defs = "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\n";
            fs::write(game.join("System/SDDefines.ini"), defs).unwrap();
            fs::write(game.join("System/openrvs.ini"), format!("bUseMPModsInSinglePlayer={openrvs}\r\n")).unwrap();
            let layer = game.parent().unwrap().join("layer");
            fs::create_dir_all(&layer).unwrap();
            layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
            let mut cfg = PlayConfig::new(&game, &overlay);
            cfg.start_mod = Some("SupplyDrop".into());
            // Off from the start: nothing is written.
            seed_smart_target(&cfg).unwrap();
            assert!(!overlay.join("Mods").exists() && !overlay.join("System").exists());
            cfg.layers = vec![layer];
            seed_smart_target(&cfg).unwrap();
            assert!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap().contains("=SmartTarget"));
            assert_eq!(overlay.join("System/SDDefines.ini").exists(), !openrvs);
            cfg.layers.clear();
            seed_smart_target(&cfg).unwrap();
            assert_eq!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(), m);
            if !openrvs {
                assert_eq!(fs::read_to_string(overlay.join("System/SDDefines.ini")).unwrap(), defs);
            }
        }
    }

    #[test]
    fn turning_the_smart_target_layer_off_gives_f4_back_to_the_drawing_tool() {
        let (game, overlay) = dirs("smart-off-f4");
        fs::write(game.join("Mods/RavenShield.mod"), "[Engine.R6Mod]\r\nm_szKeyword=RavenShield\r\n[Engine.GameEngine]\r\n").unwrap();
        fs::write(game.join("System/R6ClassDefines.ini"), "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\n").unwrap();
        fs::create_dir_all(game.join("Save/Profiles")).unwrap();
        fs::write(game.join("Save/Profiles/user.ini"), "[Engine.Input]\r\nF4=DrawingTool\r\nF5=\r\n").unwrap();
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        let user = overlay.join("Save/Profiles/user.ini");
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=DrawingTool\r\n"), "off from the start");
        cfg.layers = vec![layer];
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=SmartAim\r\n"));
        let on = std::mem::take(&mut cfg.layers);
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=DrawingTool\r\n"));
        cfg.layers = on;
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=SmartAim\r\n"), "on again");
        cfg.layers.clear();
        // A pack's own package in the game folder uses the key too, but not one that the folder does not show.
        fs::write(game.join("System/SmartTarget.u"), "").unwrap();
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=SmartAim\r\n"), "the pack's");
        cfg.hidden_game_paths = ["system/smarttarget.u".to_string()].into();
        seed_keys(&cfg);
        assert!(fs::read_to_string(&user).unwrap().contains("F4=DrawingTool\r\n"), "hidden");
        fs::write(&user, "[Engine.Input]\r\nF4=Jump\r\nF6=SmartAim\r\n").unwrap();
        seed_keys(&cfg);
        let text = fs::read_to_string(&user).unwrap();
        assert!(text.starts_with("[Engine.Input]\r\nF4=Jump\r\nF6=SmartAim\r\n"), "the player's: {text}");
    }

    /// A name with other letters makes the game write the file as UTF-16; its keys count all the same.
    #[test]
    fn a_utf_16_profile_gets_the_internal_keys_and_the_pad_its_layout() {
        let (game, overlay) = dirs("keys-utf16");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        let user = overlay.join("Save/Profiles/user.ini");
        let old = "[Engine.Input]\r\nF4=DrawingTool\r\nNumPad3=\r\nI=\r\nT=Reload\r\nV=PreRecMessages\r\n\
                   [Engine.R6GameOptions]\r\nCharacterName=\u{39b}\u{3ad}\u{3c9}\r\n";
        fs::write(&user, keys::ini::encoded(old, true)).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.pad = PadMode::On;
        assert_eq!(seed_keys(&cfg).errors, Vec::<String>::new());
        let (text, utf16) = keys::ini::decoded(&fs::read(&user).unwrap());
        assert!(utf16);
        for line in ["F4=SmartAim", "NumPad3=SmartPadHint", "I=PreRecMessages", "V=", "T=Reload", "SingleQuote=SmartTeamRose"] {
            assert!(text.lines().any(|l| l == line), "{line}: {text}");
        }
        assert!(text.ends_with("CharacterName=\u{39b}\u{3ad}\u{3c9}\r\n"));
        let l = pad_layout(&cfg);
        assert_eq!(l.reload.target, rs3_pad::layout::Target::Key(rs3_pad::Key::T));
        assert!(l.gun_rose.is_some());
    }

    /// Nothing is written, and the pad's order keys come after ours.
    #[test]
    fn keys_as_they_are_and_the_pads_order_keys() {
        let (game, overlay) = dirs("keys-as-is");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        let user = overlay.join("Save/Profiles/user.ini");
        let old = "[Engine.Input]\r\nM=\r\nO=\r\nF4=DrawingTool\r\n";
        fs::write(&user, old).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.pad = PadMode::On;
        cfg.keys = keys::Keys::AsIs(Default::default());
        seed_keys(&cfg);
        assert_eq!(fs::read_to_string(&user).unwrap(), old);
        assert_eq!(fs::read_dir(user.parent().unwrap()).unwrap().count(), 1, "no note");
        // The weapon menu on O: the pad's order that has O elsewhere goes without.
        let gun = keys::choices::Word {
            want: keys::choices::Want::Key { key: rs3_pad::Input::Key(rs3_pad::Key::O), over: vec![] },
            n: 2,
        };
        let own = [("SmartGunRose", gun)].into();
        cfg.keys = keys::Keys::Player { own, all: Default::default(), window: Default::default() };
        seed_keys(&cfg);
        let text = fs::read_to_string(&user).unwrap();
        assert!(text.contains("O=SmartGunRose\r\n") && !text.contains("M=\r\n"), "{text}");
        let first = fs::read(&user).unwrap();
        seed_keys(&cfg);
        assert_eq!(fs::read(&user).unwrap(), first, "a second start changes nothing");
    }

    /// The keys of the program itself are not set either: the game's keys are as they were.
    #[test]
    fn a_start_that_cannot_write_the_note_changes_no_key() {
        let (game, overlay) = dirs("keys-no-note");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        let user = overlay.join("Save/Profiles/user.ini");
        fs::create_dir_all(user.parent().unwrap()).unwrap();
        let old = "[Engine.Input]\r\nF4=DrawingTool\r\nI=\r\nV=PreRecMessages\r\n";
        fs::write(&user, old).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        let done = setup::copy::fail_writes_of(keys::NOTE, || seed_keys(&cfg));
        assert!(done.errors.len() == 1 && done.message().is_some(), "{done:?}");
        assert_eq!(fs::read_to_string(&user).unwrap(), old);
    }

    /// The keys are set after the copy of the overlay, so they are copied once more.
    #[test]
    fn a_recording_has_the_keys_that_the_session_had() {
        let (game, overlay) = dirs("keys-recording");
        fs::create_dir_all(game.join("Save/Profiles")).unwrap();
        fs::write(game.join("Save/Profiles/user.ini"), "[Engine.Input]\r\nR=\r\n0=\r\n").unwrap();
        let snap = game.parent().unwrap().join("snap");
        let mut cfg = PlayConfig::new(&game, &overlay);
        for key in [rs3_pad::Key::Num0, rs3_pad::Key::R] {
            devenv::replay::snapshot_overlay(&overlay, &snap).unwrap();
            let word = keys::choices::Word {
                want: keys::choices::Want::Key { key: rs3_pad::Input::Key(key), over: vec![] },
                n: 2,
            };
            let own = [("RegroupOnMe", word)].into();
            cfg.keys = keys::Keys::Player { own, all: Default::default(), window: Default::default() };
            seed_keys(&cfg);
            devenv::replay::snapshot_keys(&overlay, &snap).unwrap();
            for f in ["user.ini", keys::NOTE] {
                let of = |root: &Path| fs::read(root.join("Save/Profiles").join(f)).unwrap();
                assert_eq!(of(&snap), of(&overlay));
            }
            let text = fs::read_to_string(snap.join("Save/Profiles/user.ini")).unwrap();
            assert!(text.contains(&format!("{}=RegroupOnMe\r\n", key.ini_name())), "{text}");
        }
    }

    /// Without the mod its keys in the profile do nothing, so the pad must not send them.
    #[test]
    fn the_pad_sends_no_smart_target_key_while_the_layer_is_off() {
        let (game, overlay) = dirs("pad-off");
        fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        fs::write(
            overlay.join("Save/Profiles/user.ini"),
            "[Engine.Input]\r\nF6=SmartGoRose\r\nGreyStar=SmartGunRose\r\nF5=SmartCommand\r\n",
        )
        .unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        let l = pad_layout(&cfg);
        assert!(l.rose.is_none() && l.gun_rose.is_none() && l.smart_command.is_none());
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(&layer).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        cfg.layers = vec![layer];
        let l = pad_layout(&cfg);
        assert!(l.rose.is_some() && l.gun_rose.is_some() && l.smart_command.is_some());
    }

    #[test]
    fn an_ect_fix_layer_points_the_mods_ai_class_at_the_patch_in_the_overlay_only() {
        let (game, overlay) = dirs("ectfix");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("Mods")).unwrap();
        let m = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\n//m_DefaultRainbowAI=ECT_Main.ECTRainbowAI\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\n";
        fs::write(layer.join("Mods/SupplyDrop.mod"), m).unwrap();
        layer_of_ours(&layer, ectfix::MARKER_FILE, "ECTFix.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer.clone()];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_ect_fix(&cfg).unwrap();
        assert_eq!(
            fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(),
            m.replace("m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI", "m_DefaultRainbowAI=ECTFix.ECTFixAI")
        );
        assert_eq!(fs::read_to_string(layer.join("Mods/SupplyDrop.mod")).unwrap(), m, "the player's file is untouched");
        // Without the layer (the switch is off) nothing is written.
        fs::remove_file(overlay.join("Mods/SupplyDrop.mod")).unwrap();
        let mut off = PlayConfig::new(&game, &overlay);
        off.layers = vec![];
        off.start_mod = Some("SupplyDrop".into());
        seed_ect_fix(&off).unwrap();
        assert!(!overlay.join("Mods/SupplyDrop.mod").exists());
    }

    #[test]
    fn removing_the_ect_fix_layer_puts_ects_ai_class_back_in_the_overlay() {
        let (game, overlay) = dirs("ectfix-off");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("Mods")).unwrap();
        let m = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\n";
        fs::write(layer.join("Mods/SupplyDrop.mod"), m).unwrap();
        layer_of_ours(&layer, ectfix::MARKER_FILE, "ECTFix.u");
        let mut on = PlayConfig::new(&game, &overlay);
        on.layers = vec![layer.clone()];
        on.start_mod = Some("SupplyDrop".into());
        seed_ect_fix(&on).unwrap();
        assert!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap().contains("ECTFix.ECTFixAI"));
        // The layer is removed from the profile (ECT's own layer stays): the next launch undoes it.
        let ect = game.parent().unwrap().join("ect");
        fs::create_dir_all(ect.join("Mods")).unwrap();
        fs::write(ect.join("Mods/SupplyDrop.mod"), m).unwrap();
        let mut off = PlayConfig::new(&game, &overlay);
        off.layers = vec![ect.clone()];
        off.start_mod = Some("SupplyDrop".into());
        seed_ect_fix(&off).unwrap();
        assert_eq!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(), m);
        assert_eq!(fs::read_to_string(ect.join("Mods/SupplyDrop.mod")).unwrap(), m, "the player's file is untouched");
        // A third launch changes nothing, and another mod's class in the overlay is left alone.
        seed_ect_fix(&off).unwrap();
        assert_eq!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(), m);
        let other = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI=Other.AI\r\n";
        fs::write(overlay.join("Mods/SupplyDrop.mod"), other).unwrap();
        seed_ect_fix(&off).unwrap();
        assert_eq!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(), other);
    }

    #[test]
    fn a_mod_with_another_ai_class_is_left_alone_by_the_ect_fix_layer() {
        let (game, overlay) = dirs("ectfix-other");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("Mods")).unwrap();
        fs::write(layer.join("Mods/SupplyDrop.mod"), "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_DefaultRainbowAI=Other.AI\r\n").unwrap();
        layer_of_ours(&layer, ectfix::MARKER_FILE, "ECTFix.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_ect_fix(&cfg).unwrap();
        assert!(!overlay.join("Mods/SupplyDrop.mod").exists());
    }

    #[test]
    fn the_defines_file_is_found_through_the_mods_extra_paths() {
        let (game, overlay) = dirs("extra");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("Mods/SupplyDrop/system")).unwrap();
        fs::create_dir_all(layer.join("Mods/RandomOps/System")).unwrap();
        fs::write(
            layer.join("Mods/SupplyDrop.mod"),
            "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_aExtraPaths=..\\mods\\SupplyDrop\\guns\\*.utx\r\nm_aExtraPaths=..\\mods\\SupplyDrop\\system\\*.u\r\nm_aExtraPaths=..\\mods\\RandomOps\\System\\*.u\r\nm_szMenuDefinesFile=SDClassDefines\r\n",
        )
        .unwrap();
        let defs = "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6Menu.R6MenuInGameRootWindow\r\n";
        fs::write(layer.join("Mods/SupplyDrop/system/SDClassDefines.ini"), defs).unwrap();
        fs::write(layer.join("Mods/RandomOps/System/SDClassDefines.ini"), "[x]\r\n").unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer.clone()];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_smart_target(&cfg).unwrap();
        // The first copy on the mod's path list is patched, in the overlay; the layer is untouched.
        assert_eq!(
            fs::read_to_string(overlay.join("Mods/SupplyDrop/system/SDClassDefines.ini")).unwrap(),
            defs.replace("R6Menu.R6MenuInGameRootWindow", "SmartTarget.SmartTargetRoot")
        );
        assert!(!overlay.join("Mods/RandomOps").exists(), "only the first copy on the path list");
        assert_eq!(fs::read_to_string(layer.join("Mods/SupplyDrop/system/SDClassDefines.ini")).unwrap(), defs);
    }

    #[test]
    fn with_openrvs_the_mod_file_gets_the_actor_and_no_menu_class_changes() {
        let (game, overlay) = dirs("serveractor");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("system")).unwrap();
        fs::write(layer.join("system/openrvs.ini"), "[OpenRVS.OpenMenuIntelWidget]\r\nbUseMPModsInSinglePlayer=True\r\n").unwrap();
        let m = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\nm_szMenuDefinesFile=SDClassDefines\r\n[Engine.GameEngine]\r\nServerActors=A.B\r\n";
        fs::create_dir_all(layer.join("Mods")).unwrap();
        fs::write(layer.join("Mods/SupplyDrop.mod"), m).unwrap();
        let defs = "[UWindow.UWindowMenuClassDefines]\r\nInGameSingleRoot=R6PMCCommand.PMCInGameRoot\r\n";
        fs::create_dir_all(layer.join("system")).unwrap();
        fs::write(layer.join("system/SDClassDefines.ini"), defs).unwrap();
        layer_of_ours(&layer, smarttarget::MARKER_FILE, "SmartTarget.u");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer.clone()];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_smart_target(&cfg).unwrap();
        // The actor, and (the breaching shotgun's kit row) our package in the mod's description packages and loc files.
        let want = m.replace(
            "m_szMenuDefinesFile=SDClassDefines\r\n",
            "m_szMenuDefinesFile=SDClassDefines\r\nm_aDescriptionPackage=SmartTarget\r\nm_ALocFile=SmartTarget\r\n",
        );
        assert_eq!(fs::read_to_string(overlay.join("Mods/SupplyDrop.mod")).unwrap(), format!("{want}ServerActors=SmartTarget.SmartTargetActor\r\n"));
        assert!(!overlay.join("system/SDClassDefines.ini").exists(), "PMC's root is untouched");
    }

    #[test]
    fn tango_suicide_goes_to_the_overlay_and_never_to_the_layer() {
        let (game, overlay) = dirs("tango");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("system")).unwrap();
        let pack = "[TangoAI.UpgradeTangoAI]\r\nSUICIDE_recruit=8\r\nSUICIDE_veteran=26\r\nSUICIDE_elite=44\r\nFLANKING_elite=50\r\n";
        fs::write(layer.join("system/TangoAI.ini"), pack).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer.clone()];
        cfg.settings.tango_suicide = [Some(3), Some(5), Some(10)];
        seed_tango_ai(&cfg).unwrap();
        let got = fs::read_to_string(overlay.join("System/TangoAI.ini")).or_else(|_| fs::read_to_string(overlay.join("system/TangoAI.ini"))).unwrap();
        assert_eq!(got, pack.replace("=8", "=3").replace("=26", "=5").replace("=44", "=10"));
        assert_eq!(fs::read_to_string(layer.join("system/TangoAI.ini")).unwrap(), pack, "the pack's file is untouched");
        // Raised later: the setting wins over what an earlier launch wrote.
        cfg.settings.tango_suicide = [None, Some(30), None];
        seed_tango_ai(&cfg).unwrap();
        let got = fs::read_to_string(overlay.join("System/TangoAI.ini")).or_else(|_| fs::read_to_string(overlay.join("system/TangoAI.ini"))).unwrap();
        assert_eq!(got, pack.replace("=26", "=30"));
    }

    #[test]
    fn no_tango_layer_means_nothing_is_written() {
        let (game, overlay) = dirs("tango-none");
        let cfg = PlayConfig::new(&game, &overlay);
        seed_tango_ai(&cfg).unwrap();
        assert!(!overlay.join("System/TangoAI.ini").exists() && !overlay.join("system/TangoAI.ini").exists());
    }

    #[test]
    fn ini_folders_come_from_the_mod_file_in_order() {
        let t = "m_aExtraPaths=..\\mods\\A\\system\\*.u\nm_szIniFilesDir=..\\Mods\\B\nm_aExtraPaths=..\\mods\\a\\system\\*.utx\n";
        assert_eq!(mod_ini_dirs(t, "system"), ["system", "Mods\\B", "mods\\A\\system"]);
    }

    #[test]
    fn a_mod_from_a_layer_is_found() {
        let (game, overlay) = dirs("layer");
        let layer = game.parent().unwrap().join("layer");
        fs::create_dir_all(layer.join("Mods")).unwrap();
        fs::write(layer.join("Mods/SupplyDrop.mod"), "x").unwrap();
        fs::write(game.join("System/openrvs.ini"), INI).unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.layers = vec![layer];
        cfg.start_mod = Some("SupplyDrop".into());
        seed_start_mod(&cfg).unwrap();
        let got = fs::read_to_string(overlay.join("System/openrvs.ini")).unwrap();
        assert!(got.contains("ForceStartMod=SupplyDrop"), "{got}");
    }

    #[test]
    fn another_mod_present_does_not_satisfy_the_keyword() {
        let (game, overlay) = dirs("other");
        fs::write(game.join("System/openrvs.ini"), INI).unwrap();
        fs::write(game.join("Mods/Other.mod"), "[Engine.R6Mod]\nm_szKeyword=Other\n").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("IronWrath".into());
        match seed_start_mod(&cfg) {
            Err(ExecError::Host(m)) => {
                assert_eq!(m, "profile mod IronWrath: Mods/IronWrath.mod not found")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_plain_file_uses_its_own_keyword_spelling() {
        let (game, overlay) = dirs("spelling");
        fs::write(game.join("System/openrvs.ini"), INI).unwrap();
        fs::write(game.join("Mods/supplydrop.mod"), "[Engine.R6Mod]\nm_szKeyword=SupplyDrop\n").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("SUPPLYDROP".into());
        seed_start_mod(&cfg).unwrap();
        let got = fs::read_to_string(overlay.join("System/openrvs.ini")).unwrap();
        assert!(got.contains("ForceStartMod=SupplyDrop"), "{got}");
    }

    #[test]
    fn a_missing_mod_is_an_error() {
        let (game, overlay) = dirs("missing");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("Nope".into());
        match seed_start_mod(&cfg) {
            Err(ExecError::Host(m)) => assert_eq!(m, "profile mod Nope: Mods/Nope.mod not found"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn vanilla_creates_no_openrvs_ini_and_clears_an_existing_value() {
        let (game, overlay) = dirs("vanilla");
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("RavenShield".into());
        seed_start_mod(&cfg).unwrap();
        assert!(!overlay.join("System/openrvs.ini").exists());
        assert!(!game.join("System/openrvs.ini").exists());
        fs::create_dir_all(overlay.join("System")).unwrap();
        fs::write(overlay.join("System/openrvs.ini"), "[OpenRVS.OpenMods]\nForceStartMod=SupplyDrop\n").unwrap();
        seed_start_mod(&cfg).unwrap();
        assert_eq!(
            fs::read_to_string(overlay.join("System/openrvs.ini")).unwrap(),
            "[OpenRVS.OpenMods]\nForceStartMod=\n"
        );
    }

    #[test]
    fn a_mod_without_any_openrvs_ini_is_a_warning_not_an_error() {
        let (game, overlay) = dirs("noini");
        fs::write(game.join("Mods/SupplyDrop.mod"), "x").unwrap();
        let mut cfg = PlayConfig::new(&game, &overlay);
        cfg.start_mod = Some("SupplyDrop".into());
        seed_start_mod(&cfg).unwrap();
        assert!(!overlay.join("System/openrvs.ini").exists());
    }
}
