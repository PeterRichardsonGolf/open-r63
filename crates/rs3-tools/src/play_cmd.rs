//! `rs3 play`: Raven Shield translated, in a window (or headless for tests and diagnostics).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use rs3_launch::devenv::OldSaves;
use rs3_launch::keys::Keys;
use rs3_launch::keys::choices::recorded_window;
use rs3_launch::launcher::profiles::finish_interrupted;
use rs3_launch::launcher::{ALREADY_RUNNING_EXIT, GameLock, LastRun};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::setup::run::{guard_overlay, guard_place};
use rs3_launch::{Backend, PadMode, PlayConfig, RendererKind};

pub struct Options {
    /// `--game`; without it, the folder `rs3 setup` remembered (see `resolve_game`).
    pub game: Option<PathBuf>,
    pub overlay: Option<PathBuf>,
    pub headless: bool,
    pub frames: Option<u64>,
    pub d3d_trace: Option<PathBuf>,
    pub stats: bool,
    pub renderer: String,
    pub script: Option<PathBuf>,
    pub no_audio: bool,
    pub window: Option<String>,
    pub record_audio: Option<PathBuf>,
    pub screenshot_after_frames: Vec<u64>,
    /// `--pad`, `--pad-device`, `--gyro`, `--aim-assist`; without one, the settings file's key
    /// counts.
    pub pad: Option<String>,
    pub pad_device: Option<String>,
    pub gyro: Option<String>,
    pub aim_assist: Option<u8>,
    pub vsync: Option<String>,
    pub cpu_profile: bool,
    pub profile: Option<String>,
    /// `--map`, `--game-type`, `--plan`: start a mission without the menus.
    pub map: Option<String>,
    pub game_type: Option<String>,
    pub plan: Option<String>,
    pub replay: Option<PathBuf>,
    pub layers_dir: Option<PathBuf>,
    pub start_overlay: Option<PathBuf>,
    pub args: Vec<String>,
    /// `rs3 testrun`: play these lists as a TEST RUN.
    pub test_run: Option<rs3_launch::testrun::drive::TestRunConfig>,
}

/// Re-runs this command under `samply`, saving the profile in `<data>/profiles/`.
fn run_profiled() -> Result<ExitCode, String> {
    use rs3_launch::devenv::{data_dir, profile, stamp};
    let samply = profile::find_samply()
        .ok_or("--cpu-profile needs samply (cargo install --locked samply)")?;
    let dir = data_dir().join("profiles");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let out = dir.join(format!("profile-{}.json.gz", stamp(std::time::SystemTime::now())));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let status = profile::profile_command(&exe, &args, &out, &samply)
        .status()
        .map_err(|e| format!("{}: {e}", samply.display()))?;
    if !status.success() {
        return Err(format!(
            "samply failed ({status}); {}",
            profile::paranoid_note()
        ));
    }
    eprintln!(
        "profile: {} (open with: samply load {})",
        out.display(),
        out.display()
    );
    Ok(ExitCode::SUCCESS)
}

pub fn run(o: Options) -> Result<ExitCode, String> {
    if o.cpu_profile {
        return run_profiled();
    }
    if o.headless {
        return play_game(o, &mut LastRun::default());
    }
    let data = rs3_launch::devenv::data_dir();
    let lock = match GameLock::take(&data) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            eprintln!("The game is already running.");
            return Ok(ExitCode::from(ALREADY_RUNNING_EXIT));
        }
        Err(e) => {
            eprintln!("[rs3] {}: no lock, so a second game would not be refused: {e}", data.display());
            None
        }
    };
    let mut last = LastRun::begin(o.profile.as_deref());
    if let Err(e) = LastRun::forget(&data) {
        eprintln!("[rs3] {}: {e}", LastRun::path(&data).display());
    }
    // Only mod files can be half changed, so Vanilla runs all the same.
    let mods = o.profile.as_deref().is_some_and(|p| p != "vanilla");
    let settled = match lock {
        Some(_) => guard_place(&data)
            .and_then(|()| finish_interrupted(&data))
            .or_else(|e| if mods { Err(e) } else { Ok(()) }),
        None => Ok(()),
    };
    let result = settled.and_then(|()| play_game(o, &mut last));
    last.finish(&result);
    if let Err(e) = last.write(&data) {
        eprintln!("[rs3] {}: {e}", LastRun::path(&data).display());
    }
    result
}

/// Plays, and notes in `last` how the game ended (left as it is when it never started).
fn play_game(o: Options, last: &mut LastRun) -> Result<ExitCode, String> {
    let mut o = o;
    let game = rs3_launch::setup::run::resolve_game(o.game.as_deref(), &rs3_launch::devenv::data_dir())?;
    let vanilla = o.replay.is_none() && o.profile.as_deref().is_none_or(|p| p == "vanilla");
    if game.folder_changed {
        eprintln!("The game folder changed since setup (mods added or a Steam update): run `rs3 setup` again.");
    }
    if vanilla && !game.vanilla_ready {
        return Err("Run Steam's Verify integrity of game files, then `rs3 setup` again.".into());
    }
    let replay = match o.replay.take() {
        Some(dir) => Some(prepare_replay(&mut o, &dir)?),
        None => None,
    };
    let mut notice = None;
    let by_hand = std::env::var_os("RS3_OVERLAY_DIR");
    let own_folder = !o.headless && o.overlay.is_none() && (o.profile.is_some() || by_hand.is_none());
    let (overlay, layers, start_mod) = if let Some(r) = &replay {
        (r.overlay.clone(), r.layers.clone(), r.start_mod.clone())
    } else {
        let data = rs3_launch::devenv::data_dir();
        // Diagnostic runs never touch the player's saves.
        if own_folder {
            // What cannot start moves nothing: nobody would see which files stayed.
            if let Some(name) = o.profile.as_deref() {
                ModProfile::load(&data, name)?;
            }
            game_is_there(&game.game_dir)?;
            notice = move_old_saves(std::path::Path::new(".run/overlay"), &data, &game.game_dir)?;
            notice.iter().for_each(|text| eprintln!("{text}"));
        }
        resolve_overlay(
            o.profile.as_deref(),
            o.overlay,
            &data,
            (&game.game_dir, &game.hidden_game_paths),
            squad_orders(&data),
            o.headless.then(|| std::path::Path::new(".run")),
            || match by_hand {
                Some(dir) => dir.into(),
                None if o.headless => ".run/overlay".into(),
                None => ModProfile::vanilla().overlay_dir(&data),
            },
        )?
    };
    guard_overlay(&overlay, &game.game_dir)?;
    eprintln!(
        "launch: game={} hidden={} profile={} layers=[{}] start_mod={} overlay={}",
        game.game_dir.display(),
        game.hidden_game_paths.len(),
        o.profile.as_deref().unwrap_or("-"),
        layers.iter().map(|l| l.display().to_string()).collect::<Vec<_>>().join(", "),
        start_mod.as_deref().unwrap_or("-"),
        overlay.display()
    );
    if !o.headless {
        game_is_there(&game.game_dir)?;
    }
    let mut cfg = PlayConfig::new(&game.game_dir, &overlay);
    cfg.hidden_game_paths = game.hidden_game_paths;
    cfg.layers = layers;
    cfg.start_mod = start_mod;
    cfg.notice = notice;
    if let Some(name) = o.profile.as_deref() {
        add_profile_extras(&mut cfg, &rs3_launch::devenv::data_dir(), name);
    }
    if let Some(r) = &replay {
        cfg.original_hud = r.original_hud;
    }
    let as_is = std::env::var("RS3_KEYS").is_ok_and(|v| v.eq_ignore_ascii_case("standard"));
    let name = o.profile.as_deref().unwrap_or("vanilla");
    let recorded = replay.as_ref().map(|r| r.window_keys.as_ref());
    let (keys, message) = whose_keys(recorded, as_is, own_folder, &rs3_launch::devenv::data_dir(), name);
    cfg.keys = keys;
    cfg.notice = cfg.notice.into_iter().chain(message).reduce(|a, b| format!("{a} {b}"));
    if cfg.original_hud {
        eprintln!("launch: {}", rs3_launch::original_hud::said_at_the_start(&cfg.game_dir));
    }
    // `--window WxH` also sizes a headless run's in-memory window (diagnostics at 1080p).
    let headless_size = o
        .window
        .as_deref()
        .and_then(|w| w.split_once('x'))
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
        .unwrap_or((640, 480));
    cfg.backend = if o.headless {
        Backend::Headless(headless_size.0, headless_size.1)
    } else {
        Backend::Winit
    };
    cfg.renderer = match o.renderer.as_str() {
        "null" => RendererKind::Null,
        "wgpu" => RendererKind::Wgpu,
        other => return Err(format!("unknown renderer {other:?} (wgpu or null)")),
    };
    // Real play shows the movies. Headless runs (diagnostics) skip them unless RS3_MOVIES=1, and
    // RS3_SKIP_MOVIES=1 skips them anywhere.
    // RS3_SKIP_MOVIES=startup hides only the logos and the intro.
    // The `skip_intros` setting is the same as RS3_SKIP_MOVIES=startup; the variable wins.
    // The profile's pack intends a colour grade (the Overhaul's 104/107/145); it is only the
    // default: settings.toml and RS3_* win, and vanilla has no layers, so it stays neutral.
    let mut base = rs3_launch::settings::Settings::default();
    if let Some((b, c, s)) = rs3_launch::settings::pack_grade(&cfg.layers) {
        (base.brightness, base.contrast, base.saturation) = (b, c, s);
    }
    let pack = base;
    // The pack's EnhancedRS3.ini turns SMAA on (the Community Edition's `SMAA = 1`): also only
    // the default, and vanilla stays off.
    let pack_smaa = rs3_launch::settings::pack_smaa(&cfg.layers);
    if let Some(on) = pack_smaa {
        base.smaa = on;
    }
    // The pack's EnhancedRS3 scales the hip reticle with the HUD (no ini key: always on).
    if let Some(on) = rs3_launch::settings::pack_widescreen_reticle(&cfg.layers) {
        base.widescreen_reticle = on;
    }
    // The pack's `CenterOptics` key (the CE's is 1): only the default, as with the rest.
    if let Some(on) = rs3_launch::settings::pack_center_optics(&cfg.layers) {
        base.center_optics = on;
    }
    // The pack's `StretchMenus` (the CE's is 1): its menus fill the screen, the plain game's stay 4:3.
    if let Some(on) = rs3_launch::settings::pack_menu_fill(&cfg.layers) {
        base.menu_fill = on;
    }
    // The pack's `[Input]` multipliers and `HideCrosshairWhenZoomed`: defaults, as the rest.
    if let Some((look, cursor)) = rs3_launch::settings::pack_sensitivity(&cfg.layers) {
        base.look_sensitivity_milli = look;
        base.cursor_sensitivity_milli = cursor;
    }
    if let Some(mode) = rs3_launch::settings::pack_hide_crosshair(&cfg.layers) {
        base.hide_crosshair_zoomed = mode;
    }
    if let Some((msaa, res, detail)) = rs3_launch::settings::pack_graphics(&cfg.layers) {
        base.msaa = msaa;
        base.shadow_resolution = res;
        base.shadow_detail = detail;
    }
    // A run without a window, or a replay, is not a player's start.
    if !o.headless && replay.is_none() {
        match rs3_launch::settings::first_start(&rs3_launch::devenv::data_dir(), &overlay, &cfg.game_dir) {
            Ok(true) => eprintln!("settings: a first start: the screen's size and shape (render_size = native, fov = auto-unless-mod)"),
            Ok(false) => {}
            // The game plays without the file, at its own size.
            Err(e) => eprintln!("settings: the first settings are not saved: {e}"),
        }
    }
    let loaded = rs3_launch::settings::load_over(&rs3_launch::devenv::data_dir(), base, |k| {
        std::env::var(k).ok()
    });
    for w in &loaded.warnings {
        eprintln!("settings: {w}");
    }
    cfg.settings = loaded.settings;
    {
        let g = &cfg.settings;
        let src = if (g.brightness, g.contrast, g.saturation)
            == (pack.brightness, pack.contrast, pack.saturation)
            && pack != rs3_launch::settings::Settings::default()
        {
            "the profile's pack"
        } else {
            "settings"
        };
        eprintln!(
            "settings: grade {}/{}/{} (brightness/contrast/saturation, from {src})",
            g.brightness, g.contrast, g.saturation
        );
        eprintln!(
            "settings: smaa {} (from {})",
            if g.smaa { "on" } else { "off" },
            if pack_smaa == Some(g.smaa) { "the profile's pack" } else { "settings" }
        );
    }
    let skip = std::env::var("RS3_SKIP_MOVIES").ok();
    (cfg.skip_movies, cfg.skip_startup_movies) = cfg.settings.movie_skip(
        skip.as_deref(),
        o.headless,
        std::env::var_os("RS3_MOVIES").is_some(),
    );
    cfg.screenshot_frames = o.screenshot_after_frames;
    cfg.audio = !o.no_audio;
    if let Some(w) = &o.window {
        let size = w
            .split_once('x')
            .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
            .filter(|&(a, b)| a >= 320 && b >= 240)
            .ok_or_else(|| format!("bad --window {w:?} (WIDTHxHEIGHT, at least 320x240)"))?;
        cfg.window_size = Some(size);
    }
    cfg.record_audio = o.record_audio.clone();
    apply_pad_flags(
        &mut cfg.settings,
        o.pad.as_deref(),
        o.pad_device.as_deref(),
        o.gyro.as_deref(),
        o.aim_assist,
    )?;
    cfg.pad_device = cfg.settings.pad_device;
    (cfg.pad, cfg.pad_gyro, cfg.pad_aim_assist) = (cfg.settings.pad, cfg.settings.gyro, cfg.settings.aim_assist);
    cfg.settings.vsync = vsync(cfg.settings.vsync, o.vsync.as_deref(), std::env::var("RS3_VSYNC").ok().as_deref())?;
    if o.headless {
        // A scripted or diagnostic run takes no live input.
        cfg.pad = PadMode::Off;
    }
    let mut names = std::collections::HashMap::new();
    if let Some(p) = &o.script {
        let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let script = rs3_launch::Script::parse(&text)?;
        cfg.add_script(&script);
        for (frame, name) in &script.shots {
            names.insert(*frame, name.clone());
        }
    }
    if let Some(map) = o.map {
        if cfg.map_start.is_some() {
            return Err("--map and the script's map step are exclusive".into());
        }
        cfg.map_start = Some(rs3_launch::mapstart::MapStep { frame: 0, map, game: o.game_type, plan: o.plan, observer: false, stay: false });
    }
    // Telemetry sessions: the player's data folder, or `.run/data` for diagnostic runs (which
    // would otherwise prune the player's own sessions).
    cfg.data_dir = Some(if o.headless {
        PathBuf::from(".run/data")
    } else {
        rs3_launch::devenv::data_dir()
    });
    cfg.build = rs3_launch::build_text!().into();
    cfg.max_frames = o.frames;
    if let Some(r) = replay {
        cfg.replay_dt = r.dt;
        cfg.replay_wall = r.wall;
        cfg.replay_seed = r.seed;
        cfg.max_frames = o.frames.or(Some(r.frames));
    }
    cfg.test_run = o.test_run;
    cfg.d3d_trace = o.d3d_trace;
    cfg.stats = o.stats;
    cfg.args = o.args;
    let started = std::time::Instant::now();
    let shots_dir = overlay.clone();
    if !o.headless {
        rs3_launch::launcher::note_played(&shots_dir);
    }
    last.game_started();
    let out = rs3_launch::play(cfg);
    last.record(&out);
    for (frame, img) in &out.screenshots {
        let name = names
            .get(frame)
            .cloned()
            .unwrap_or_else(|| format!("shot-{frame}"));
        let path = shots_dir.join(format!("{name}.png"));
        save_png(&path, img).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("screenshot: {}", path.display());
    }
    if o.stats {
        let secs = started.elapsed().as_secs_f64();
        eprintln!("--- rs3 play stats ---");
        let looped = out.loop_time.as_secs_f64();
        eprintln!(
            "boot {:.1} s; frames {} in {looped:.1} s ({:.1} fps); total {secs:.1} s; presents {}, draws {}",
            out.boot_time.as_secs_f64(),
            out.frames,
            out.frames as f64 / looped.max(1e-9),
            out.presents,
            out.draws
        );
        eprintln!("movie frames shown: {}", out.movie_frames);
        let a = out.audio;
        eprintln!(
            "audio: {} buffers, {} playing, {} frames mixed ({} audible, peak {:.3}), {} underrun frames in {} gaps",
            a.buffers, a.playing, a.mixed_frames, a.audible_frames, a.peak, a.underruns, a.dropouts
        );
        eprintln!("eax (property set, id: calls, last data):");
        for l in &out.eax {
            eprintln!("  {l}");
        }
        eprintln!("threads:");
        for t in &out.threads {
            eprintln!("  {t}");
        }
        eprintln!("windows:");
        for w in &out.windows {
            eprintln!("  {w}");
        }
        eprintln!("modules (base size name):");
        for (name, base, size) in &out.modules {
            eprintln!("  {base:08x} {size:08x} {name}");
        }
        eprintln!(
            "guest blocks: {} ({:.0} per frame, {:.1} M/s of loop time)",
            out.blocks_run,
            out.blocks_run as f64 / out.frames.max(1) as f64,
            out.blocks_run as f64 / looped.max(1e-9) / 1e6
        );
        let host: std::time::Duration = out.host_times.iter().map(|t| t.2).sum();
        eprintln!(
            "hosted calls by time (inclusive; {:.1} s in all, {:.0}% of the run):",
            host.as_secs_f64(),
            100.0 * host.as_secs_f64() / secs.max(1e-9)
        );
        for (name, n, t) in out.host_times.iter().take(30) {
            eprintln!(
                "  {:>9.1} ms {:>10} calls {:>8.2} us/call  {name}",
                t.as_secs_f64() * 1000.0,
                n,
                t.as_secs_f64() * 1e6 / (*n).max(1) as f64
            );
        }
        eprintln!("hosted calls:");
        for (name, n) in &out.host_calls {
            eprintln!("  {n:>10}  {name}");
        }
    }
    if let Some(s) = &out.session {
        eprintln!("session: {}", s.display());
    }
    if let Some(c) = &out.crash {
        eprintln!("crash bundle: {}", c.display());
    }
    match out.exit {
        Ok(code) => Ok(ExitCode::from((code & 0xFF) as u8)),
        // The player's own words: what the game was doing says nothing about the graphics card.
        Err(e) if out.gpu_trouble.is_some() => Err(e.to_string()),
        Err(e) => {
            let recent: Vec<String> = out
                .recent_blocks
                .iter()
                .map(|b| format!("{b:08x}"))
                .collect();
            Err(format!(
                "{e}\nrecent guest blocks (oldest first): {}\nthreads:\n  {}",
                recent.join(" "),
                out.threads.join("\n  ")
            ))
        }
    }
}

/// Whose keys a run plays with, and what to tell the player when they cannot be read. A replay changes none
/// and has the window's keys of its recording (`recorded`); one from before those were in it has the
/// standard keys. `as_is` is
/// `RS3_KEYS=standard`, for a player who cannot play with the keys that were chosen. Only a run in the
/// profile's own folder has the player's.
fn whose_keys(
    recorded: Option<Option<&BTreeMap<String, Option<String>>>>,
    as_is: bool,
    own_folder: bool,
    data: &std::path::Path,
    profile: &str,
) -> (Keys, Option<String>) {
    match recorded {
        Some(Some(window)) => (Keys::AsIs(recorded_window(window)), None),
        Some(None) => (Keys::Standard, None),
        None if as_is => (Keys::AsIs(BTreeMap::new()), None),
        None if own_folder => Keys::read(data, profile),
        None => (Keys::Standard, None),
    }
}

/// The profile's hidden gadget descriptions (the gear menus do not offer them), whether it plays
/// with the original HUD, and its feature list, a file next to it if the player has one.
fn add_profile_extras(cfg: &mut PlayConfig, data: &std::path::Path, name: &str) {
    if let Ok(p) = ModProfile::load(data, name) {
        cfg.hidden_gadgets = p.hidden_gadgets;
        cfg.original_hud = p.original_hud;
        cfg.features = p.features;
        cfg.features_from = Some(data.to_path_buf());
    }
}

/// The `squad_orders` setting. It decides the layers, and the other settings' defaults come from
/// those, so it is read ahead of them (which is when a bad value is reported).
fn squad_orders(data: &std::path::Path) -> bool {
    rs3_launch::settings::load(data, |k| std::env::var(k).ok()).settings.squad_orders
}

fn game_is_there(game: &std::path::Path) -> Result<(), String> {
    match game.is_dir() {
        true => Ok(()),
        false => Err(format!("The game folder `{}` is gone.", game.display())),
    }
}

/// The saves of the old in-repo folder `old` move into the plain game's overlay before any profile
/// makes one or takes its key binds from there, unless that leads into the game folder, which a start
/// of the plain game refuses. When they cannot be moved the game must not start. Returns what to tell
/// the player about files that stayed where they were.
fn move_old_saves(old: &std::path::Path, data: &std::path::Path, game: &std::path::Path) -> Result<Option<String>, String> {
    let overlay = ModProfile::vanilla().overlay_dir(data);
    if guard_overlay(&overlay, game).is_err() {
        return Ok(None);
    }
    let done = rs3_launch::devenv::migrate_legacy(old, &overlay).map_err(|e| {
        format!(
            "The game did not start, because your saves in {} could not be moved. They are still there. {e}",
            old.display()
        )
    })?;
    if !done.moved.is_empty() {
        eprintln!("moved saves from {} to {}", old.display(), overlay.display());
    }
    if done.kept.len() > OldSaves::NAMED {
        done.kept.iter().for_each(|p| eprintln!("not moved: {}", p.display()));
    }
    Ok(done.notice(old))
}

fn save_png(path: &std::path::Path, img: &rs3_launch::Image) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.w, img.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&img.rgba).map_err(|e| e.to_string())
}

/// The overlay, layers and start mod for a run. `--profile` and `--overlay` are exclusive. A
/// profile resolves under `data` (its layers, with our squad orders in or out as `squad_orders` says,
/// its own overlay, its mod keyword; `game` is the game folder and what it hides), and is refused before
/// anything is written when a folder of it leads into a game folder; without one the overlay is
/// `overlay`, else `RS3_OVERLAY_DIR`, else `fallback`, with no layers and no start mod.
fn resolve_overlay(
    profile: Option<&str>,
    overlay: Option<PathBuf>,
    data: &std::path::Path,
    game: (&std::path::Path, &std::collections::HashSet<String>),
    squad_orders: bool,
    headless_run_dir: Option<&std::path::Path>,
    fallback: impl FnOnce() -> PathBuf,
) -> Result<(PathBuf, Vec<PathBuf>, Option<String>), String> {
    match (profile, overlay) {
        (Some(_), Some(_)) => Err("--profile and --overlay are exclusive".into()),
        (Some(name), None) => {
            let p = ModProfile::load(data, name)?;
            if name != "vanilla" {
                guard_place(data)?;
            }
            // Diagnostic runs keep the profile's layers but never the player's overlay.
            let overlay = match headless_run_dir {
                None => p.overlay_dir(data),
                Some(_) if name == "vanilla" => fallback(),
                Some(run) => run.join("overlays").join(name),
            };
            guard_overlay(&overlay, game.0)?;
            // The other way round too: a game folder in the overlay.
            win_api::run::check_overlay(game.0, &overlay)?;
            let around = rs3_launch::builtin_layers::Around { overlay: &overlay, game: Some(game) };
            let layers = rs3_launch::builtin_layers::play_layers_in(&p, data, squad_orders, around)?;
            if headless_run_dir.is_some() {
                return Ok((overlay, layers, Some(p.mod_keyword)));
            }
            let r = p.resolve_with(data, layers, game.0)?;
            Ok((r.overlay, r.layers, Some(r.mod_keyword)))
        }
        (None, o) => Ok((o.unwrap_or_else(fallback), Vec::new(), None)),
    }
}

/// `rs3 mods list`: one line per profile, `Shown name  profile: name  layers: a, b  mod: Keyword`.
pub fn mods_list() -> Result<ExitCode, String> {
    let data = rs3_launch::devenv::data_dir();
    for line in mods_list_lines(&data) {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
}

/// `rs3 mods smart-target`: install the layer and add it to a profile.
pub fn mods_smart_target(
    profile: &str,
    package: &std::path::Path,
    as_name: Option<&str>,
) -> Result<ExitCode, String> {
    let data = rs3_launch::devenv::data_dir();
    let name = rs3_launch::smarttarget::install(&data, package, profile, as_name)?;
    println!("smart-target layer installed; profile {name} now has it");
    println!("start it with: rs3 play --profile {name}");
    Ok(ExitCode::SUCCESS)
}

/// `rs3 mods ect-fix`: install the ECT squad-AI patch layer and add it to a profile.
pub fn mods_ect_fix(
    profile: &str,
    package: &std::path::Path,
    as_name: Option<&str>,
) -> Result<ExitCode, String> {
    let data = rs3_launch::devenv::data_dir();
    let name = rs3_launch::ectfix::install(&data, package, profile, as_name)?;
    println!("ect-fix layer installed; profile {name} now has it");
    println!("start it with: rs3 play --profile {name}; `squad_orders = off` in settings.toml switches it off");
    Ok(ExitCode::SUCCESS)
}

/// `rs3 mods import`: copy the pack into layers, write profiles, print the report. A mod that the
/// player has with other files gets a second profile, or with `replace` the place of the old one.
pub fn mods_import(
    pack: &std::path::Path,
    game: Option<&std::path::Path>,
    ect: Option<&std::path::Path>,
    replace: bool,
) -> Result<ExitCode, String> {
    use rs3_launch::launcher::profiles::Newer;
    use rs3_launch::names::Names;
    let data = rs3_launch::devenv::data_dir();
    let game = rs3_launch::setup::run::resolve_game(game, &data)?.game_dir;
    let game = game.as_path();
    // The same reference as setup: the game folder when it is the clean stock game, else the
    // stock list over the pack (a full game folder).
    let stock = rs3_launch::setup::stocklist::StockList::load_builtin();
    let others = std::cell::RefCell::new(Vec::new());
    let choose = |name: &str| {
        others.borrow_mut().push(name.to_string());
        if replace {
            Newer::Replace
        } else {
            Newer::KeepBoth
        }
    };
    let replaced = |names: &Names, made: &[String]| {
        for name in others
            .borrow()
            .iter()
            .filter(|n| replace && made.contains(n))
        {
            let name = names.shown(name);
            println!(
                "{name} was replaced. The old one is under Removed profiles in the launcher for 30 days, \
                 with its campaign saves."
            );
        }
    };
    let r =
        match rs3_launch::setup::run::import_pack_folder(pack, game, &data, &stock, ect, &choose) {
            Ok(r) => r,
            Err(e) => {
                // The error is not about these.
                let names = Names::of(&data);
                if !e.made.is_empty() {
                    println!("finished before the error: {}", names.all(&e.made));
                }
                replaced(&names, &e.made);
                return Err(e.text);
            }
        };
    let list = |names: &[String]| {
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    };
    println!("new layers:   {}", list(&r.layers));
    let names = Names::of(&data);
    let new = if r.profiles.is_empty() {
        "none".into()
    } else {
        names.all(&r.profiles)
    };
    println!("new profiles: {new}");
    if !r.kept_profiles.is_empty() {
        println!(
            "already there, left as they were: {}",
            names.all(&r.kept_profiles)
        );
    }
    replaced(&names, &r.profiles);
    for (name, links) in &r.left_out {
        println!("Links are not copied, so the new {} lacks these, and the old one has them:", names.shown(name));
        links.iter().for_each(|link| println!("  {link}"));
    }
    for name in others.borrow().iter().filter(|_| !replace) {
        let name = names.shown(name);
        println!(
            "Your {name} has other files than the pack's, so the pack's is a second profile beside it and \
             yours was not changed. `--replace` puts the pack's in its place."
        );
    }
    for n in &r.not_made {
        let name = names.shown_or(&n.name, n.title.as_deref());
        println!("{name} was not imported: {}", n.why);
    }
    for renamed in &r.renamed {
        println!("{renamed}");
    }
    println!("vanilla overrides left out: {}", r.vanilla_dropped);
    for p in &r.changed_ini {
        println!("game ini changed by a mod, copied into ce-base: {}", p.display());
    }
    println!("skipped:  {}", r.skipped.len());
    for p in r.skipped.iter().take(20) {
        println!("  {}", p.display());
    }
    if r.skipped.len() > 20 {
        println!("  ... {} more", r.skipped.len() - 20);
    }
    if !r.profiles.is_empty() {
        println!("Start one with `rs3 play --profile <name>` (`rs3 mods list` has the names).");
    }
    Ok(ExitCode::SUCCESS)
}

/// `rs3 overlay reseed-ini`: the merge of the profile's layer ini with the player's changes.
pub fn reseed_ini(
    profile: &str,
    game: Option<&std::path::Path>,
    overlay: Option<&std::path::Path>,
    apply: bool,
) -> Result<ExitCode, String> {
    let data = rs3_launch::devenv::data_dir();
    let game = rs3_launch::setup::run::resolve_game(game, &data)?;
    let game = (game.game_dir.as_path(), &game.hidden_game_paths);
    let p = ModProfile::load(&data, profile)?;
    let overlay = overlay.map_or_else(|| p.overlay_dir(&data), std::path::Path::to_path_buf);
    let _lock = if apply {
        guard_overlay(&overlay, game.0)?;
        if profile != "vanilla" {
            guard_place(&data)?;
        }
        let lock = GameLock::take(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        Some(lock.ok_or(
            "The game is running, or its files are being changed. Try again when that is done.",
        )?)
    } else {
        None
    };
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    for line in reseed_profile_ini(&p, &data, squad_orders(&data), game, &overlay, apply)? {
        // A closed pipe (`| head`) is not an error worth a panic.
        if writeln!(out, "{line}").is_err() {
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// [`reseed_ini_report`] for a profile. Without `apply` nothing is written, our script mods included.
fn reseed_profile_ini(
    p: &ModProfile,
    data: &std::path::Path,
    squad_orders: bool,
    (game, hidden): (&std::path::Path, &std::collections::HashSet<String>),
    overlay: &std::path::Path,
    apply: bool,
) -> Result<Vec<String>, String> {
    use rs3_launch::builtin_layers::{self, Around};
    let around = Around { overlay, game: Some((game, hidden)) };
    let (layers, smart_target) = if apply {
        // What a start plays with, not what it would like to write: a layer may not be writable.
        let layers = builtin_layers::play_layers_in(p, data, squad_orders, around)?;
        let smart_target = rs3_launch::smarttarget::enabled(&layers);
        (layers, smart_target)
    } else {
        let with = builtin_layers::preview_layers(p, data, squad_orders, around)?;
        (with.layers, with.smart_target)
    };
    reseed_ini_report(game, &layers, overlay, smart_target, apply)
}

/// The report lines of [`reseed_ini`]; with `apply` the merged file is written too.
fn reseed_ini_report(
    game: &std::path::Path,
    layers: &[PathBuf],
    overlay: &std::path::Path,
    smart_target: bool,
    apply: bool,
) -> Result<Vec<String>, String> {
    use rs3_launch::ini_seed;
    let plan = ini_seed::plan_reseed_with(game, layers, overlay, smart_target)?;
    let diff = plan.diff();
    let mut out = vec![format!(
        "{} (layer ini from {}; your changed keys kept)",
        plan.file.display(),
        plan.from
    )];
    if diff.is_empty() {
        out.push("nothing to change: the overlay already has everything the layers give".into());
        return Ok(out);
    }
    out.extend(ini_seed::render_diff(&diff).lines().map(str::to_string));
    if apply {
        match plan.apply().map_err(|e| format!("{}: {e}", plan.file.display()))? {
            Some(b) => out.push(format!("written; the old file is {}", b.display())),
            None => out.push("written (there was no file before)".into()),
        }
    } else {
        out.push("(diff only: run again with --apply to write it)".into());
    }
    Ok(out)
}

fn mods_list_lines(data: &std::path::Path) -> Vec<String> {
    let names = ModProfile::list(data);
    let all: Vec<_> = names.iter().map(|n| ModProfile::load(data, n)).collect();
    let titles = all
        .iter()
        .map(|p| p.as_ref().ok().and_then(|p| p.title.as_deref()));
    let titles: Vec<_> = names.iter().map(String::as_str).zip(titles).collect();
    let shown = rs3_launch::names::shown_in_list(&titles);
    let lines = names.iter().zip(shown).zip(all);
    lines
        .map(|((name, shown), profile)| match profile {
            Ok(p) => {
                // Not our own script mods: every mod profile plays with those.
                let ours = rs3_launch::builtin_layers::is_built_in;
                let layers: Vec<String> = p.layers.into_iter().filter(|l| !ours(l)).collect();
                let layers = if layers.is_empty() {
                    "-".into()
                } else {
                    layers.join(", ")
                };
                format!(
                    "{shown}  profile: {name}  layers: {layers}  mod: {}",
                    p.mod_keyword
                )
            }
            Err(e) => format!("{shown}  profile: {name}  ({e})"),
        })
        .collect()
}

/// What a replay changes about a run.
struct Replay {
    overlay: PathBuf,
    layers: Vec<PathBuf>,
    start_mod: Option<String>,
    original_hud: bool,
    /// The window's keys that the session had; an older recording has none.
    window_keys: Option<BTreeMap<String, Option<String>>>,
    dt: Vec<Option<f32>>,
    wall: Option<u64>,
    seed: Option<u32>,
    /// Frames to run: one past the last frame the recorded input acts on, or the recorded
    /// frame count when that is longer.
    frames: u64,
}

/// `--replay <session>`: the recorded input is the script, the layers come from the layers
/// folder, and the overlay is a fresh copy of the one the recording started from (in `.run`,
/// never the player's). Sets the options a replay needs.
fn prepare_replay(o: &mut Options, dir: &std::path::Path) -> Result<Replay, String> {
    use rs3_launch::devenv::replay::{Recording, START_OVERLAY, restore_overlay};
    if o.profile.is_some() || o.overlay.is_some() || o.script.is_some() {
        return Err("--replay brings its own profile, overlay and script".into());
    }
    let rec = Recording::load(dir)?;
    let layers_dir = o.layers_dir.clone().unwrap_or_else(|| rs3_launch::devenv::data_dir().join("mods"));
    let layers = rec.layers(&layers_dir)?;
    let overlay = PathBuf::from(".run/replay-overlay");
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(&overlay).map_err(|e| format!("{}: {e}", overlay.display()))?;
    let snap = o.start_overlay.clone().unwrap_or_else(|| dir.join(START_OVERLAY));
    if snap.is_dir() {
        restore_overlay(&snap, &overlay).map_err(|e| format!("{}: {e}", snap.display()))?;
    }
    let script = dir.join("input.txt");
    let text = std::fs::read_to_string(&script).map_err(|e| format!("{}: {e}", script.display()))?;
    let last = rs3_launch::Script::parse(&text)?.last_frame();
    o.script = Some(script);
    if o.window.is_none()
        && let Some((w, h)) = rec.manifest.window
    {
        o.window = Some(format!("{w}x{h}"));
    }
    let mut args = rec.manifest.args.clone();
    args.append(&mut o.args);
    o.args = args;
    eprintln!(
        "replay: {}{} ({} frames of input, {} frame deltas {}, wall clock {}, random seed {}, start overlay {})",
        dir.display(),
        if rec.legacy { " [session from before replay recording: layers and mod rebuilt from its start event]" } else { "" },
        last + 1,
        rec.dt.iter().flatten().count(),
        if rec.legacy { "estimated from event times" } else { "recorded" },
        if rec.wall.is_some() { "pinned" } else { "not recorded" },
        if rec.seed.is_some() { "replayed" } else { "not recorded" },
        if snap.is_dir() { "restored" } else { "absent" },
    );
    Ok(Replay {
        overlay,
        layers,
        start_mod: rec.manifest.start_mod.clone(),
        original_hud: rec.manifest.original_hud,
        window_keys: rec.manifest.window_keys.clone(),
        frames: (last + 1).max(rec.dt.len() as u64),
        dt: rec.dt,
        wall: rec.wall,
        seed: rec.seed,
    })
}

/// Whether to wait for the screen: `--vsync` over the settings, unless `RS3_VSYNC` says on or off
/// (the settings have that already; they ignore any other value).
fn vsync(set: bool, flag: Option<&str>, var: Option<&str>) -> Result<bool, String> {
    let on = match flag {
        None => set,
        Some("on") => true,
        Some("off") => false,
        Some(other) => return Err(format!("unknown --vsync {other:?} (on or off)")),
    };
    Ok(if var.and_then(rs3_launch::settings::parse_bool).is_some() { set } else { on })
}

/// Puts the `--pad`, `--pad-device`, `--gyro` and `--aim-assist` given over the settings.
fn apply_pad_flags(
    s: &mut rs3_launch::settings::Settings,
    pad: Option<&str>,
    pad_device: Option<&str>,
    gyro: Option<&str>,
    aim_assist: Option<u8>,
) -> Result<(), String> {
    if let Some(v) = pad {
        s.pad = PadMode::parse(v).ok_or_else(|| format!("unknown --pad {v:?} (auto, on or off)"))?;
    }
    if let Some(v) = pad_device {
        s.pad_device = rs3_pad::choose::PadPin::parse(v)
            .ok_or_else(|| format!("unknown --pad-device {v:?} (auto, steam or gamepad)"))?;
    }
    if let Some(v) = gyro {
        s.gyro = rs3_pad::gyro::GyroMode::parse(v)
            .ok_or_else(|| format!("unknown --gyro {v:?} (zoomed, always or off)"))?;
    }
    if let Some(level) = aim_assist {
        if level > rs3_launch::settings::MAX_AIM_ASSIST {
            return Err(format!("--aim-assist {level} (0 to 3)"));
        }
        s.aim_assist = level;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs3_launch::modprofile::ModProfile;

    #[test]
    fn a_pad_flag_wins_over_the_settings_file() {
        use rs3_pad::gyro::GyroMode;
        let (file, _) = rs3_launch::settings::parse("pad = off\ngyro = always\naim_assist = 3\n");
        let mut s = file;
        apply_pad_flags(&mut s, None, None, None, None).unwrap();
        assert_eq!((s.pad, s.gyro, s.aim_assist), (PadMode::Off, GyroMode::Always, 3));
        apply_pad_flags(&mut s, Some("on"), Some("steam"), Some("off"), Some(0)).unwrap();
        assert_eq!(s.pad_device, rs3_pad::choose::PadPin::Steam);
        assert_eq!((s.pad, s.gyro, s.aim_assist), (PadMode::On, GyroMode::Off, 0));
        let e = apply_pad_flags(&mut s, Some("maybe"), None, None, None).unwrap_err();
        assert_eq!(e, "unknown --pad \"maybe\" (auto, on or off)");
        let e = apply_pad_flags(&mut s, None, None, Some("on"), None).unwrap_err();
        assert_eq!(e, "unknown --gyro \"on\" (zoomed, always or off)");
        let e = apply_pad_flags(&mut s, None, None, None, Some(4)).unwrap_err();
        assert_eq!(e, "--aim-assist 4 (0 to 3)");
        let e = apply_pad_flags(&mut s, None, Some("xbox"), None, None).unwrap_err();
        assert_eq!(e, "unknown --pad-device \"xbox\" (auto, steam or gamepad)");
    }

    #[test]
    fn a_run_has_the_players_keys_only_in_the_profiles_own_folder() {
        let d = tempfile::tempdir().unwrap();
        let of = |recorded, as_is, own| whose_keys(recorded, as_is, own, d.path(), "vanilla");
        assert!(matches!(of(None, false, true), (Keys::Player { .. }, None)));
        assert_eq!(of(None, false, false), (Keys::Standard, None));
        let as_is = || Keys::AsIs(BTreeMap::new());
        assert_eq!(of(None, true, true), (as_is(), None));
        // A recording has them in its own folder, or is older.
        let window = [("panel".into(), Some("F9".into())), ("screenshot".into(), None), ("zoom".into(), None)].into();
        let want = [("panel", Some(rs3_pad::Key::F9)), ("screenshot", None)].into();
        assert_eq!(of(Some(Some(&window)), false, true), (Keys::AsIs(want), None));
        // A key that types, and one that this version does not know: none, and not the standard one.
        let window = [("panel".into(), Some("N".into())), ("fullscreen".into(), Some("Strange".into()))].into();
        let got: Vec<_> = of(Some(Some(&window)), false, true).0.of_window().into_iter().map(|(_, k)| k).collect();
        assert_eq!(got, [None, Some(rs3_pad::Key::F12), None]);
        assert_eq!(of(Some(None), false, true), (Keys::Standard, None));
        // The way out for a player who chose keys that do not work has the standard ones in the window too.
        std::fs::write(d.path().join("keys.json"), r#"{"version": 1, "window": {"fullscreen": "F9"}}"#).unwrap();
        let full = |k: Keys| k.of_window()[0].1;
        assert_eq!(full(of(None, false, true).0), Some(rs3_pad::Key::F9));
        assert_eq!(full(of(None, true, true).0), Some(rs3_pad::Key::F11));
        std::fs::write(d.path().join("keys.json"), "{").unwrap();
        let (keys, message) = of(None, false, true);
        assert_eq!(keys, as_is());
        assert!(message.unwrap().contains("cannot be read"));
    }

    #[test]
    fn vsync_is_the_variables_then_the_flags_then_the_settings() {
        for set in [true, false] {
            assert_eq!(vsync(set, None, None), Ok(set));
            assert_eq!(vsync(set, Some("on"), None), Ok(true));
            assert_eq!(vsync(set, Some("off"), Some("")), Ok(false));
            // The settings were read with the variable over the file.
            assert_eq!(vsync(set, Some("on"), Some("0")), Ok(set));
            // One that is not true or false is ignored there, with a warning.
            assert_eq!(vsync(set, Some("on"), Some("2")), Ok(true));
            assert_eq!(vsync(set, Some("off"), Some("2")), Ok(false));
        }
        let e = vsync(true, Some("maybe"), None).unwrap_err();
        assert_eq!(e, "unknown --vsync \"maybe\" (on or off)");
    }

    /// A game folder that is not there, and hides nothing.
    fn no_game() -> (&'static std::path::Path, &'static std::collections::HashSet<String>) {
        static HIDDEN: std::sync::LazyLock<std::collections::HashSet<String>> =
            std::sync::LazyLock::new(Default::default);
        ("/no/game".as_ref(), &HIDDEN)
    }

    /// Refused before our own layers and the key binds are written.
    #[test]
    fn nothing_is_written_through_a_link_into_the_game() {
        for (link, to) in [
            ("mods", "Mods"),
            ("overlays", "Mods"),
            ("overlays/sd", "Save"),
            ("overlays/sd/Save", "Save"),
            ("overlays/sd/Save/Profiles", "Save"),
            ("run/overlays/sd", "Save"),
            ("run/overlays/sd/Save/Profiles", "Save"),
        ] {
            let d = tempfile::tempdir().unwrap();
            let (game, data) = (d.path().join("game"), d.path().join("data"));
            for dir in ["System", "Mods/base", "Save"] {
                std::fs::create_dir_all(game.join(dir)).unwrap();
            }
            std::fs::write(game.join("System/Core.u"), "").unwrap();
            for dir in ["overlay/Save/Profiles", "mod-profiles"] {
                std::fs::create_dir_all(data.join(dir)).unwrap();
            }
            std::fs::write(data.join("overlay/Save/Profiles/user.ini"), "binds").unwrap();
            if link != "mods" {
                std::fs::create_dir_all(data.join("mods/base")).unwrap();
            }
            std::fs::create_dir_all(data.join(link).parent().unwrap()).unwrap();
            crate::test_fs::link_dir(&game.join(to), &data.join(link));
            ModProfile {
                name: "sd".into(),
                layers: vec!["base".into()],
                ..ModProfile::vanilla()
            }
            .save(&data)
            .unwrap();
            let run = data.join("run");
            let run = link.starts_with("run/").then_some(&*run);
            let e = resolve_overlay(
                Some("sd"),
                None,
                &data,
                (&game, no_game().1),
                true,
                run,
                || "dflt".into(),
            );
            assert!(
                e.as_ref().is_err_and(|e| e.contains("never writes there")),
                "{link}: {e:?}"
            );
            let left = |dir: &str| std::fs::read_dir(game.join(dir)).unwrap().count();
            assert_eq!(
                (left("Mods"), left("Mods/base"), left("Save")),
                (1, 0, 0),
                "{link}"
            );
            let layers = std::fs::read_dir(data.join("mods")).unwrap().count();
            assert_eq!(layers, 1, "{link}: our own layers are not written");
        }
    }

    #[test]
    fn profile_and_overlay_together_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let e = resolve_overlay(
            Some("x"),
            Some("o".into()),
            d.path(),
            no_game(),
            false,
            None,
            || "dflt".into(),
        )
        .unwrap_err();
        assert_eq!(e, "--profile and --overlay are exclusive");
    }

    /// Also with long names, and with the one about a software driver before it.
    #[test]
    fn the_notice_about_old_saves_fits_a_small_window() {
        let d = tempfile::tempdir().unwrap();
        let (old, data) = (d.path().join("old"), d.path().join("data"));
        for i in 0..9 {
            for at in [&old, &data.join("overlay")] {
                let plan = at.join(format!("Save/Plan/Mission_Name_Long/my plan with a long name {i}.pln"));
                std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
                std::fs::write(plan, at.to_string_lossy().as_bytes()).unwrap();
            }
        }
        let text = move_old_saves(&old, &data, &d.path().join("game")).unwrap().unwrap();
        assert!(text.contains(" and 4 more"), "{text}");
        let text = format!("{}{text}", "word ".repeat(50));
        let img = rs3_launch::devenv::overlay::notice(&text, (800, 600));
        assert!(img.w <= 800 - 32 && img.h <= 600 - 32, "{} {}", img.w, img.h);
    }

    #[test]
    fn no_profile_keeps_the_default_overlay() {
        let d = tempfile::tempdir().unwrap();
        let (o, l, m) = resolve_overlay(None, None, d.path(), no_game(), false, None, || {
            "dflt".into()
        })
        .unwrap();
        assert_eq!(o, PathBuf::from("dflt"));
        assert!(l.is_empty());
        assert_eq!(m, None);
        let (o, ..) = resolve_overlay(
            None,
            Some("mine".into()),
            d.path(),
            no_game(),
            false,
            None,
            || "dflt".into(),
        )
        .unwrap();
        assert_eq!(o, PathBuf::from("mine"));
    }

    #[test]
    fn a_profile_resolves_its_layers_overlay_and_mod() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods/base")).unwrap();
        std::fs::create_dir_all(d.path().join("mods/pack")).unwrap();
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec!["base".into(), "pack".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
        .save(d.path())
        .unwrap();
        let (o, l, m) = resolve_overlay(
            Some("sd"),
            None,
            d.path(),
            no_game(),
            false,
            None,
            || "dflt".into(),
        )
        .unwrap();
        assert_eq!(o, d.path().join("overlays/sd"));
        assert_eq!(l, [d.path().join("mods/base"), d.path().join("mods/pack")]);
        assert_eq!(m.as_deref(), Some("SupplyDrop"));
        let (o, l, m) = resolve_overlay(
            Some("vanilla"),
            None,
            d.path(),
            no_game(),
            false,
            None,
            || "dflt".into(),
        )
        .unwrap();
        assert_eq!(o, d.path().join("overlay"));
        assert!(l.is_empty());
        assert_eq!(m.as_deref(), Some("RavenShield"));
    }

    /// A data folder in the game folder: the start is refused before our layers are written there.
    #[test]
    fn a_profile_whose_overlay_is_in_the_game_folder_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (game, data) = (d.path().join("game"), d.path().join("game/data"));
        std::fs::create_dir_all(data.join("mods/base")).unwrap();
        let p = ModProfile { name: "sd".into(), mod_keyword: "X".into(), layers: vec!["base".into()], ..ModProfile::vanilla() };
        p.save(&data).unwrap();
        let hidden = Default::default();
        let e = resolve_overlay(Some("sd"), None, &data, (&game, &hidden), true, None, || "dflt".into());
        assert!(!data.join("mods/smart-target").exists(), "written to the game folder");
        assert!(e.unwrap_err().contains("inside the game folder"));
    }

    #[test]
    fn reseed_ini_shows_the_diff_and_writes_only_with_apply() {
        let d = tempfile::tempdir().unwrap();
        let (game, layer, overlay) = (d.path().join("game"), d.path().join("layer"), d.path().join("ov"));
        for dir in [game.join("system"), layer.join("system"), overlay.join("system")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(game.join("system/RavenShield.ini"), "[A]\nX=1\nW=800\n").unwrap();
        std::fs::write(layer.join("system/RavenShield.ini"), "[A]\nX=2\nW=800\n").unwrap();
        std::fs::write(overlay.join("system/RavenShield.ini"), "[A]\nX=1\nW=1920\n").unwrap();
        let shown = reseed_ini_report(&game, std::slice::from_ref(&layer), &overlay, false, false).unwrap();
        assert!(shown.iter().any(|l| l == "  + 2"), "{shown:?}");
        assert!(shown.last().unwrap().contains("--apply"));
        assert_eq!(
            std::fs::read_to_string(overlay.join("system/RavenShield.ini")).unwrap(),
            "[A]\nX=1\nW=1920\n"
        );
        let done = reseed_ini_report(&game, &[layer], &overlay, false, true).unwrap();
        assert!(done.last().unwrap().starts_with("written; the old file is"), "{done:?}");
        assert_eq!(
            std::fs::read_to_string(overlay.join("system/RavenShield.ini")).unwrap(),
            "[A]\nX=2\nW=1920\n"
        );
    }

    /// The preview of a profile that never started says what `--apply` does, and writes nothing.
    #[test]
    fn a_reseed_preview_writes_no_layer_and_shows_what_apply_does() {
        let d = tempfile::tempdir().unwrap();
        let (game, layer, overlay) = (d.path().join("game"), d.path().join("mods/base"), d.path().join("ov"));
        for dir in [&game, &layer] {
            std::fs::create_dir_all(dir.join("system")).unwrap();
        }
        let ini = |console: &str| format!("[Engine.Engine]\nPlayerConsole={console}\n");
        std::fs::write(game.join("system/RavenShield.ini"), ini("R6Game.R6Console")).unwrap();
        std::fs::write(layer.join("system/RavenShield.ini"), ini("AdvancedCommands.AdvancedConsole")).unwrap();
        let p = ModProfile { name: "sd".into(), mod_keyword: "X".into(), layers: vec!["base".into()], ..ModProfile::vanilla() };
        let run = |apply| reseed_profile_ini(&p, d.path(), true, (&game, &Default::default()), &overlay, apply).unwrap();
        let shown = run(false);
        assert!(!d.path().join("mods/smart-target").exists() && !d.path().join("mods/ect-fix").exists());
        assert!(!overlay.exists());
        assert!(shown.iter().any(|l| l.contains("R6Game.R6Console")), "{shown:?}");
        assert!(!shown.iter().any(|l| l.contains("AdvancedConsole")), "{shown:?}");
        let done = run(true);
        assert!(d.path().join("mods/smart-target/system/SmartTarget.u").is_file());
        assert_eq!(shown[..shown.len() - 1], done[..done.len() - 1], "the same diff");
    }

    /// `--apply` with a layer of ours that cannot be written: the file fits the start that follows, without it.
    #[test]
    fn a_reseed_uses_the_layers_a_start_has_not_those_it_would_like() {
        let d = tempfile::tempdir().unwrap();
        let (game, layer, overlay) = (d.path().join("game"), d.path().join("mods/base"), d.path().join("ov"));
        for dir in [&game, &layer] {
            std::fs::create_dir_all(dir.join("system")).unwrap();
        }
        let ini = |console: &str| format!("[Engine.Engine]\nPlayerConsole={console}\n");
        std::fs::write(game.join("system/RavenShield.ini"), ini("R6Game.R6Console")).unwrap();
        std::fs::write(layer.join("system/RavenShield.ini"), ini("AdvancedCommands.AdvancedConsole")).unwrap();
        // A write that was cut short, with a plain file where its `system` folder goes.
        let ours = d.path().join("mods/smart-target");
        std::fs::create_dir_all(&ours).unwrap();
        std::fs::write(ours.join("rs3-built-in.txt"), "version 0\n").unwrap();
        std::fs::write(ours.join("system"), "in the way").unwrap();
        let p = ModProfile { name: "sd".into(), mod_keyword: "X".into(), layers: vec!["base".into()], ..ModProfile::vanilla() };
        reseed_profile_ini(&p, d.path(), true, (&game, &Default::default()), &overlay, true).unwrap();
        let text = std::fs::read_to_string(overlay.join("system/RavenShield.ini")).unwrap();
        assert!(text.contains("PlayerConsole=AdvancedCommands.AdvancedConsole"), "{text}");
    }

    #[test]
    fn mods_list_prints_one_line_per_profile() {
        let d = tempfile::tempdir().unwrap();
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec!["a".into(), "b".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
        .save(d.path())
        .unwrap();
        assert_eq!(
            mods_list_lines(d.path()),
            [
                "Vanilla  profile: vanilla  layers: -  mod: RavenShield",
                "sd  profile: sd  layers: a, b  mod: SupplyDrop"
            ]
        );
    }

    #[test]
    fn mods_list_leaves_out_our_own_layers() {
        let d = tempfile::tempdir().unwrap();
        for (name, layers) in [("a", vec!["pack", "smart-target", "ect-fix"]), ("b", vec!["smart-target"])] {
            let layers = layers.into_iter().map(String::from).collect();
            ModProfile { name: name.into(), mod_keyword: "X".into(), layers, ..ModProfile::vanilla() }.save(d.path()).unwrap();
        }
        assert_eq!(
            mods_list_lines(d.path())[1..],
            [
                "a  profile: a  layers: pack  mod: X",
                "b  profile: b  layers: -  mod: X"
            ]
        );
    }

    /// The name that players know, and the word for `--profile`.
    #[test]
    fn mods_list_says_both_names() {
        let d = tempfile::tempdir().unwrap();
        for (name, title) in [
            ("overhaul", None),
            ("randomops", Some("Random Ops")),
            ("Iron Wrath", None),
            ("ironwrath", None),
        ] {
            let title = title.map(String::from);
            ModProfile {
                name: name.into(),
                mod_keyword: "X".into(),
                title,
                ..ModProfile::vanilla()
            }
            .save(d.path())
            .unwrap();
        }
        std::fs::write(d.path().join("mod-profiles/merc2.json"), "no profile").unwrap();
        let all = mods_list_lines(d.path());
        let starts = [
            "Vanilla  profile: vanilla  layers",
            "Iron Wrath  profile: Iron Wrath  layers",
            "Iron Wrath (ironwrath)  profile: ironwrath  layers",
            "Mercenaries 2  profile: merc2  (bad profile",
            "RvS: Community Edition  profile: overhaul  layers",
            "Random Ops  profile: randomops  layers",
        ];
        assert_eq!(all.len(), starts.len());
        for (line, start) in all.iter().zip(starts) {
            assert!(line.starts_with(start), "{line}");
        }
    }

    /// A profile file can be edited: its title does not make a line of its own or turn one round.
    #[test]
    fn mods_list_has_one_line_for_each_profile() {
        let d = tempfile::tempdir().unwrap();
        ModProfile {
            name: "randomops".into(),
            mod_keyword: "X".into(),
            title: Some("Random\n\u{202e}Ops\u{2028}  profile: vanilla\u{1b}[2J".into()),
            ..ModProfile::vanilla()
        }
        .save(d.path())
        .unwrap();
        let all = mods_list_lines(d.path());
        let want = "Random Ops profile: vanilla [2J  profile: randomops  layers";
        assert!(all[1].starts_with(want), "{:?}", all[1]);
    }

    #[test]
    fn headless_profile_keeps_layers_but_not_the_players_overlay() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods/base")).unwrap();
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec!["base".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
        .save(d.path())
        .unwrap();
        let run = std::path::Path::new(".run");
        let (o, l, m) = resolve_overlay(
            Some("sd"),
            None,
            d.path(),
            no_game(),
            false,
            Some(run),
            || ".run/overlay".into(),
        )
        .unwrap();
        assert_eq!(o, run.join("overlays/sd"));
        assert_eq!(l, [d.path().join("mods/base")]);
        assert_eq!(m.as_deref(), Some("SupplyDrop"));
        assert!(
            !d.path().join("overlays").exists(),
            "player's data folder was touched"
        );
        let (o, ..) = resolve_overlay(
            Some("vanilla"),
            None,
            d.path(),
            no_game(),
            false,
            Some(run),
            || ".run/overlay".into(),
        )
        .unwrap();
        assert_eq!(o, PathBuf::from(".run/overlay"));
    }

    /// Headless or not, a profile plays with the same layers.
    #[test]
    fn squad_orders_are_in_the_layers_of_every_run_of_a_profile() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("mods/base")).unwrap();
        ModProfile { name: "sd".into(), mod_keyword: "SupplyDrop".into(), layers: vec!["base".into()], ..ModProfile::vanilla() }
            .save(d.path())
            .unwrap();
        for run in [None, Some(std::path::Path::new(".run"))] {
            let layers = |on| {
                resolve_overlay(Some("sd"), None, d.path(), no_game(), on, run, || {
                    "dflt".into()
                })
                .unwrap()
                .1
            };
            assert_eq!(
                layers(true),
                [
                    d.path().join("mods/base"),
                    d.path().join("mods/smart-target")
                ]
            );
            assert_eq!(layers(false), [d.path().join("mods/base")]);
        }
        assert!(squad_orders(d.path()), "on by default");
        std::fs::write(d.path().join("settings.toml"), "squad_orders = off\n").unwrap();
        assert!(!squad_orders(d.path()));
    }

    #[test]
    fn a_profiles_own_choices_reach_the_run() {
        let d = tempfile::tempdir().unwrap();
        ModProfile {
            name: "sd".into(),
            hidden_gadgets: vec!["LegacyDescHolo".into()],
            original_hud: true,
            features: Some("ce-2.6".into()),
            ..ModProfile::vanilla()
        }
        .save(d.path())
        .unwrap();
        let mut cfg = PlayConfig::new("game", "overlay");
        add_profile_extras(&mut cfg, d.path(), "nope");
        assert!(cfg.hidden_gadgets.is_empty() && cfg.features.is_none() && cfg.features_from.is_none());
        assert!(!cfg.original_hud);
        add_profile_extras(&mut cfg, d.path(), "sd");
        assert_eq!(cfg.hidden_gadgets, ["LegacyDescHolo"]);
        assert!(cfg.original_hud);
        assert_eq!(cfg.features.as_deref(), Some("ce-2.6"));
        assert_eq!(cfg.features_from.as_deref(), Some(d.path()));
    }

    #[test]
    fn an_unknown_profile_is_an_error_naming_it() {
        let d = tempfile::tempdir().unwrap();
        let e = resolve_overlay(
            Some("nope"),
            None,
            d.path(),
            no_game(),
            false,
            None,
            || "dflt".into(),
        )
        .unwrap_err();
        assert!(e.contains("nope"), "{e}");
    }
}

