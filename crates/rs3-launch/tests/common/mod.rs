//! Shared harness for the smart-target mission tests: runs a script in the game with the
//! compiled smart-target layer and hands back the game's log, the session's events and shots.
//!
//! The layer is a folder with `rs3-smart-target.txt` and `system/SmartTarget.u`, named by
//! `RS3_SMART_TARGET_LAYER`. Without it (or with `RS3_SKIP_GAME_TESTS=1`) a test is skipped with a
//! loud `SKIPPED:` line on stderr; set `RS3_REQUIRE_SMARTTARGET=1` to make a missing layer a
//! failure, or `RS3_REQUIRE_GAME=1` for anything missing, so a green run can be told from a silent skip.
#![allow(dead_code)]

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Why a game test cannot run, or `None` when it can. A missing layer is a failure when
/// `RS3_REQUIRE_SMARTTARGET=1`.
pub fn skip_reason(gpu: bool) -> Option<String> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return Some("RS3_SKIP_GAME_TESTS=1".into());
    }
    if gpu && (std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available()) {
        return Some("no GPU".into());
    }
    if std::env::var_os("RS3_SMART_TARGET_LAYER").is_none() {
        if std::env::var("RS3_REQUIRE_SMARTTARGET").as_deref() == Ok("1") {
            panic!("RS3_REQUIRE_SMARTTARGET=1 but RS3_SMART_TARGET_LAYER is not set");
        }
        return Some("RS3_SMART_TARGET_LAYER is not set (a folder with rs3-smart-target.txt and system/SmartTarget.u)".into());
    }
    None
}

/// Prints the skip line a reader of the test output can grep for. With `RS3_REQUIRE_GAME=1` the test
/// fails instead, and says what is missing. Every test that skips should do it through here.
pub fn skipped(test: &str, why: &str) {
    if std::env::var("RS3_REQUIRE_GAME").as_deref() == Ok("1") {
        panic!("RS3_REQUIRE_GAME=1 but {test} cannot run: {why}");
    }
    eprintln!("SKIPPED: {test}: {why}");
}

/// Gives the engine a fixed delta of 1/`fps` s every frame (`RS3_FIXED_FPS`), so a script's frame
/// numbers mean the same game time on a loaded machine as on an idle one. Call it before the run starts,
/// from the one thread that starts it.
pub fn fixed_fps(fps: u32) {
    // Tests of one file run at once, each with a run of its own. The first writes, the others find it written.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let fps = fps.to_string();
    if std::env::var("RS3_FIXED_FPS").is_ok_and(|v| v == fps) {
        return;
    }
    // SAFETY: each run asks for its rate before it starts, so with one rate in a file no game is running yet.
    unsafe { std::env::set_var("RS3_FIXED_FPS", fps) };
}

pub struct Run {
    pub log: String,
    pub events: Vec<serde_json::Value>,
    pub shots: Vec<(String, d3d8::Image)>,
    pub overlay: PathBuf,
    /// The run's session folder (`events.jsonl`, `script-prof.txt` with the script profiler on).
    pub session: PathBuf,
}

impl Run {
    /// The game log's lines that contain `needle`.
    pub fn lines(&self, needle: &str) -> Vec<&str> {
        self.log.lines().filter(|l| l.contains(needle)).collect()
    }

    pub fn events_of(&self, kind: &str) -> Vec<&serde_json::Value> {
        self.events.iter().filter(|e| e["kind"] == kind).collect()
    }
}

/// Runs `script` in a mission with the smart-target layer. `size` is the headless window; with
/// `gpu` the frames are really rendered and the script's shots come back in `Run::shots`.
pub fn run(name: &str, script: &str, gpu: bool, size: (u32, u32)) -> Run {
    run_with(name, script, gpu, size, &[])
}

/// The game's `user.ini` with the `[Engine.Input]` keys in `binds` (key name, command) set, as the
/// player would with `set input <key> <command>`.
pub fn bound_user_ini(game: &std::path::Path, binds: &[(&str, &str)], screen: Option<(u32, u32)>) -> String {
    let text = String::from_utf8_lossy(&std::fs::read(game.join("Save/Profiles/user.ini")).expect("the game's user.ini")).into_owned();
    let mut done = vec![false; binds.len()];
    let mut out = Vec::new();
    let mut inside = false;
    for raw in text.lines() {
        let mut line = raw.to_string();
        if let Some((w, h)) = screen {
            if raw.starts_with("R6ScreenSizeX=") {
                line = format!("R6ScreenSizeX={w}");
            } else if raw.starts_with("R6ScreenSizeY=") {
                line = format!("R6ScreenSizeY={h}");
            }
        }
        if raw.starts_with('[') {
            inside = raw.trim().eq_ignore_ascii_case("[Engine.Input]");
        } else if inside && let Some((k, _)) = raw.split_once('=') {
            for (i, (key, cmd)) in binds.iter().enumerate() {
                if !done[i] && k.trim().eq_ignore_ascii_case(key) {
                    line = format!("{key}={cmd}");
                    done[i] = true;
                }
            }
        }
        out.push(line);
    }
    assert!(done.iter().all(|d| *d), "keys not found in user.ini: {binds:?}");
    out.join("\r\n")
}

/// [`run`] with keys bound in the overlay's profile first.
pub fn run_with(name: &str, script: &str, gpu: bool, size: (u32, u32), binds: &[(&str, &str)]) -> Run {
    run_full(name, script, gpu, size, binds, None)
}

/// [`run_with`] and the mission's screen size (`R6ScreenSizeX/Y`; the menus stay at `size`).
pub fn run_full(name: &str, script: &str, gpu: bool, size: (u32, u32), binds: &[(&str, &str)], screen: Option<(u32, u32)>) -> Run {
    run_core(name, script, gpu, size, binds, screen, Vec::new(), None, None, None, None)
}

/// [`run_with`] with the script profiler on (`PlayConfig::script_prof`): the session's `script-prof.txt`.
pub fn run_prof(name: &str, script: &str, gpu: bool, binds: &[(&str, &str)]) -> Run {
    run_any(name, script, gpu, (640, 480), binds, None, Vec::new(), None, None, None, true, None)
}

/// [`run_mod`] with the script profiler on.
pub fn run_mod_prof(name: &str, script: &str, binds: &[(&str, &str)], layers: Vec<PathBuf>, start_mod: &str) -> Run {
    run_any(name, script, false, (640, 480), binds, None, layers, None, Some(start_mod), None, true, None)
}

/// [`run_mod`] drawn on the GPU when `gpu` (the player's first-person weapon only animates when drawn).
pub fn run_mod_gpu(name: &str, script: &str, gpu: bool, binds: &[(&str, &str)], layers: Vec<PathBuf>, start_mod: &str) -> Run {
    run_any(name, script, gpu, (640, 480), binds, None, layers, None, Some(start_mod), None, false, None)
}

/// [`run_mod_prof`] without the smart-target layer (the profile as it is without our mod).
pub fn run_mod_prof_without_ours(name: &str, script: &str, layers: Vec<PathBuf>, start_mod: &str) -> Run {
    NO_OURS.with(|c| c.set(true));
    let r = run_any(name, script, false, (640, 480), &[], None, layers, None, Some(start_mod), None, true, None);
    NO_OURS.with(|c| c.set(false));
    r
}

thread_local! {
    static NO_OURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The ini section that has the command list check at each open that its labels fit (`[Cmd] cascade fit`, `caption fit`,
/// `text fit`): off in play, it takes a quarter of a second.
pub const FIT_CHECK: &str = "[SmartTarget.SmartTargetCA]\r\nbFitCheck=True\r\n";

/// [`run_full`] with extra text for the overlay's `system/RavenShield.ini` (the game's own config file: a
/// `config` class reads its section there, e.g. `[SmartTarget.SmartTargetCA]`).
pub fn run_full_ini(name: &str, script: &str, gpu: bool, size: (u32, u32), binds: &[(&str, &str)], screen: Option<(u32, u32)>, system_ini: Option<&str>) -> Run {
    run_core(name, script, gpu, size, binds, screen, Vec::new(), system_ini, None, None, None)
}

/// [`run_with`] with a scripted pad (`PlayConfig::pad_script`, rs3-pad's script format) driving the mapper.
pub fn run_pad(name: &str, script: &str, binds: &[(&str, &str)], pad: &str) -> Run {
    run_core(name, script, false, (640, 480), binds, None, Vec::new(), None, None, Some(pad), None)
}

/// [`run_full`] with more layers under the smart-target one (a mod's own, for example ECT's).
pub fn run_layers(
    name: &str,
    script: &str,
    gpu: bool,
    size: (u32, u32),
    binds: &[(&str, &str)],
    screen: Option<(u32, u32)>,
    layers: Vec<PathBuf>,
) -> Run {
    run_core(name, script, gpu, size, binds, screen, layers, None, None, None, None)
}

/// A run on a launch profile's layers and mod keyword (`layers` in load order, the smart-target layer among
/// them where the profile has it), for a mod's own maps and AI (ECT, Athena Sword's Embassy).
pub fn run_mod(name: &str, script: &str, binds: &[(&str, &str)], layers: Vec<PathBuf>, start_mod: &str) -> Run {
    run_core(name, script, false, (640, 480), binds, None, layers, None, Some(start_mod), None, None)
}

#[allow(clippy::too_many_arguments)]
fn run_core(
    name: &str,
    script: &str,
    gpu: bool,
    size: (u32, u32),
    binds: &[(&str, &str)],
    screen: Option<(u32, u32)>,
    layers: Vec<PathBuf>,
    system_ini: Option<&str>,
    start_mod: Option<&str>,
    pad: Option<&str>,
    probe: Option<rs3_launch::FrameProbe>,
) -> Run {
    run_any(name, script, gpu, size, binds, screen, layers, system_ini, start_mod, pad, false, probe)
}

#[allow(clippy::too_many_arguments)]
fn run_any(
    name: &str,
    script: &str,
    gpu: bool,
    size: (u32, u32),
    binds: &[(&str, &str)],
    screen: Option<(u32, u32)>,
    mut layers: Vec<PathBuf>,
    system_ini: Option<&str>,
    start_mod: Option<&str>,
    pad: Option<&str>,
    prof: bool,
    probe: Option<rs3_launch::FrameProbe>,
) -> Run {
    let layer = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("layer"));
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    let script = Script::parse(script).unwrap();
    let overlay = base.join("overlay");
    if !binds.is_empty() || screen.is_some() {
        std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
        std::fs::write(overlay.join("Save/Profiles/user.ini"), bound_user_ini(&game, binds, screen)).unwrap();
    }
    if let Some(text) = system_ini {
        std::fs::create_dir_all(overlay.join("system")).unwrap();
        // The game's own ini with the section added (a lone section would hide every class the engine loads).
        let base = std::fs::read_to_string(game.join("system/RavenShield.ini"))
            .or_else(|_| std::fs::read_to_string(game.join("system/Default.ini")))
            .unwrap_or_default();
        std::fs::write(overlay.join("system/RavenShield.ini"), format!("{base}\r\n{text}")).unwrap();
    }
    let mut cfg = PlayConfig::new(&game, &overlay);
    if NO_OURS.with(|c| c.get()) {
        layers.retain(|l| l != &layer);
    } else if !layers.contains(&layer) {
        layers.push(layer);
    }
    cfg.layers = layers;
    cfg.start_mod = Some(start_mod.unwrap_or("RavenShield").into());
    cfg.backend = Backend::Headless(size.0, size.1);
    cfg.renderer = if gpu { RendererKind::Wgpu } else { RendererKind::Null };
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 30);
    cfg.data_dir = Some(base.join("data"));
    if let Some(text) = pad {
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("pad.txt");
        std::fs::write(&file, text).unwrap();
        cfg.pad_script = Some(file);
    }
    cfg.script_prof |= prof;
    cfg.frame_probe = probe;
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.clone().expect("a session");
    let events = std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let log = String::from_utf8_lossy(&std::fs::read(overlay.join("system/RavenShield.log")).unwrap_or_default()).into_owned();
    let mut shots = Vec::new();
    for (frame, name) in &script.shots {
        if let Some((_, img)) = out.screenshots.iter().find(|(f, _)| f == frame) {
            let _ = rs3_launch::save_png(&base.join(format!("{name}.png")), img);
            shots.push((name.clone(), img.clone()));
        }
    }
    Run { log, events, shots, overlay, session: dir }
}

/// [`run_full`] with a frame probe (called every frame with the frame number and the machine).
pub fn run_probe(name: &str, script: &str, gpu: bool, size: (u32, u32), binds: &[(&str, &str)], screen: Option<(u32, u32)>, probe: rs3_launch::FrameProbe) -> Run {
    run_core(name, script, gpu, size, binds, screen, Vec::new(), None, None, None, Some(probe))
}

/// [`run_mod_gpu`] with a frame probe.
pub fn run_mod_probe(name: &str, script: &str, gpu: bool, layers: Vec<PathBuf>, start_mod: &str, probe: rs3_launch::FrameProbe) -> Run {
    run_core(name, script, gpu, (640, 480), &[], None, layers, None, Some(start_mod), None, Some(probe))
}

/// [`run_mod_probe`] at another size, with keys bound first.
#[allow(clippy::too_many_arguments)]
pub fn run_mod_probe_at(name: &str, script: &str, gpu: bool, size: (u32, u32), binds: &[(&str, &str)], layers: Vec<PathBuf>, start_mod: &str, probe: rs3_launch::FrameProbe) -> Run {
    run_core(name, script, gpu, size, binds, Some(size), layers, None, Some(start_mod), None, Some(probe))
}

/// [`run_mod_probe`] without the GPU, with keys bound first and a scripted pad (see [`run_pad`]).
pub fn run_mod_pad(name: &str, script: &str, binds: &[(&str, &str)], layers: Vec<PathBuf>, start_mod: &str, pad: &str, probe: rs3_launch::FrameProbe) -> Run {
    run_core(name, script, false, (640, 480), binds, None, layers, None, Some(start_mod), Some(pad), Some(probe))
}

/// The overhaul profile's layers under `RS3_OVERHAUL_DATA` (ECT and the ect-fix through the OpenRVS install
/// path), the smart-target layer replaced by the one under test, and its mod keyword; `None` without them.
pub fn overhaul_layers() -> Option<(Vec<std::path::PathBuf>, String)> {
    let data = std::path::PathBuf::from(std::env::var_os("RS3_OVERHAUL_DATA")?);
    let st = std::path::PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER")?);
    let p: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("mod-profiles/overhaul.json")).ok()?).ok()?;
    let layers = p["layers"]
        .as_array()?
        .iter()
        .filter_map(|l| l.as_str())
        .map(|l| if l == "smart-target" { st.clone() } else { data.join("mods").join(l) })
        .collect::<Vec<_>>();
    if !layers.iter().any(|l| l.ends_with("ect-fix")) {
        return None;
    }
    Some((layers, p["mod_keyword"].as_str()?.to_string()))
}

/// The Bank mission plan with `edit` applied, written under `.run/tests/<name>-plan/`; a script names it with
/// `map Bank plan <path>`. The player leads team 0 as its operative 0.
pub fn plan_with(name: &str, edit: impl FnOnce(&mut rs3_plan::Plan)) -> PathBuf {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let src = game.join("Save/Plan/Banking House/Mission/BNK_MISSION.pln");
    let mut p = rs3_plan::Plan::parse(&std::fs::read(&src).expect("the Bank plan")).expect("parse the Bank plan");
    edit(&mut p);
    let dir = root().join(".run/tests").join(format!("{name}-plan"));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("BNK_TEST.pln");
    std::fs::write(&out, p.to_bytes().expect("plan bytes")).unwrap();
    out
}

/// Another game plan (`rel` under `Save/Plan`, e.g. the Island_Dawn Terrorist Hunt plan) with `edit` applied, written under
/// `.run/tests/<name>-plan/`; the script's `map <Map> plan <path>`.
pub fn plan_of(name: &str, rel: &str, edit: impl FnOnce(&mut rs3_plan::Plan)) -> PathBuf {
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("game"));
    let src = game.join("Save/Plan").join(rel);
    let mut p = rs3_plan::Plan::parse(&std::fs::read(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()))).expect("parse the plan");
    edit(&mut p);
    let dir = root().join(".run/tests").join(format!("{name}-plan"));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("TEST.pln");
    std::fs::write(&out, p.to_bytes().expect("plan bytes")).unwrap();
    out
}

/// The player's primary weapon in `plan_with` terms: a stock pump shotgun (M1, buckshot, no weapon gadget).
pub fn player_m1(p: &mut rs3_plan::Plan) {
    let o = &mut p.teams[0].operatives[0];
    o.weapons[0] = "R6Description.R6DescShotgunM1".into();
    o.bullets[0] = "BUCK".into();
    o.weapon_gadgets[0] = String::new();
}

/// `script` with every frame from 1000 on moved `by` frames later (the map line stays): a modded load is slower.
pub fn shifted(script: &str, by: u32) -> String {
    script
        .lines()
        .map(|l| match l.split_once(' ') {
            Some((f, rest)) if f.parse::<u32>().is_ok_and(|n| n >= 1000) => format!("{} {rest}", f.parse::<u32>().unwrap() + by),
            _ => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
