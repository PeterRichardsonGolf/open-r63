//! Starting a single-player mission without the menus (`rs3 play --map`, the script's `map`
//! step). How 1.60 does it is in `docs/re/mission-start-1.60.md`; in short:
//!
//! - Before boot, the chosen plan (by default the map's own) goes into the overlay as
//!   `Save/Plan/Backup/Backup.pln`.
//! - From the main menu, the console's `Master.m_StartGameInfo` gets the map, the game class
//!   and the mission description, the root window the flags its "reload the plan" path uses,
//!   and `R6Console.PreloadMapForPlanning` runs: the map loads for planning and the root loads
//!   `Backup.pln` into the planning and the gear room, as after an in-game retry.
//! - Once the planning screen is up, `R6MenuRootWindow.LeaveForGame`: the Go button. The gear
//!   room turns the plan's kit into the start info and the mission starts.
//!
//! Script functions run through `UObject::ProcessEvent`, called from the host between frames.

use std::path::{Path, PathBuf};

use x86_jit::Machine;

use crate::devenv::guest_reflect::{Prop, PropKind, Reflect};

/// A `map` request: the frame from which to start, the map (its package name, `Embassy`), the
/// game type (an alias or a class name) and the plan file; `observer` starts the mission as the
/// planning screen's Observer button does (no operative to play: the player watches the teams).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapStep {
    pub frame: u64,
    pub map: String,
    pub game: Option<String>,
    pub plan: Option<String>,
    pub observer: bool,
    /// `stay`: stop on the planning screen (no Go), for planning tests.
    pub stay: bool,
}

impl MapStep {
    /// The script step's arguments after `map`:
    /// `<Map> [observer] [stay] [game <type>] [plan <file to end of line>]`.
    pub fn parse(frame: u64, args: &str) -> Result<MapStep, String> {
        let mut rest = args.trim();
        let (map, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if map.is_empty() {
            return Err("missing map name".into());
        }
        let mut step = MapStep { frame, map: map.to_owned(), game: None, plan: None, observer: false, stay: false };
        rest = after.trim_start();
        while !rest.is_empty() {
            let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            match word {
                "observer" => {
                    step.observer = true;
                    rest = after.trim_start();
                }
                "stay" => {
                    step.stay = true;
                    rest = after.trim_start();
                }
                "game" => {
                    let (g, after) = after.trim_start().split_once(char::is_whitespace).unwrap_or((after.trim(), ""));
                    if g.is_empty() {
                        return Err("missing game type".into());
                    }
                    step.game = Some(g.to_owned());
                    rest = after.trim_start();
                }
                "plan" => {
                    let p = after.trim();
                    if p.is_empty() {
                        return Err("missing plan file".into());
                    }
                    step.plan = Some(p.to_owned());
                    rest = "";
                }
                w => return Err(format!("unexpected {w:?} (expected observer, stay, game or plan)")),
            }
        }
        Ok(step)
    }
}

/// What follows a script's first `map` step, in script order: a mission left through the menus'
/// own path, then the next one started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chain {
    /// `<frame> leave [step]`: `R6Console.LeaveR6Game(step)` from `frame`, as the debriefing's
    /// "continue" and the pause menu's "abort" do. `to` is an `eLeaveGame`: 1 next level, 2
    /// training, 3 multiplayer menu, 4/6 retry planning, 5 custom mission menu (the default), 7
    /// quit. It runs the cleanup the game does between missions (`CleanPlanning`, the server
    /// info's game), which `open <map>` skips.
    Leave { frame: u64, to: u8 },
    Map(MapStep),
}

/// `R6Console.LeaveR6Game(to)`: the game goes back to the menus (`Entry`).
pub fn leave(m: &mut Machine, to: u8) -> Result<String, String> {
    let console = crate::modstate::find_console(m).ok_or("no console")?;
    let r = Reflect::probe(m).map_err(|e| format!("{e:?}"))?;
    call(m, &r, console, "LeaveR6Game", &[("_bwhatToDo", u32::from(to))])?;
    Ok(format!("LeaveR6Game({to})"))
}

/// The game class for a game type: a class name (`R6Game.R6TerroristHuntGame`, also a mod's)
/// as it is, or a name the menus or plans use: `Terrorist Hunt`, `RGM_MissionMode`, `hunt`,
/// `practice`, `training`... (case, spaces, `-` and `_` ignored).
pub fn game_class(name: &str) -> Result<String, String> {
    if name.contains('.') {
        return Ok(name.to_owned());
    }
    let mut k: String =
        name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    if let Some(s) = k.strip_prefix("rgm") {
        k = s.strip_suffix("mode").unwrap_or(s).to_owned();
    }
    let class = match k.as_str() {
        "terroristhunt" | "hunt" | "th" => "TerroristHuntGame",
        "mission" => "MissionGame",
        "hostagerescue" | "hostage" | "hr" => "HostageRescueGame",
        "lonewolf" | "lw" => "LoneWolfGame",
        "practice" => "PracticeModeGame",
        "training" => "TrainingMgr",
        "story" | "campaign" => "StoryModeGame",
        _ => {
            return Err(format!(
                "unknown game type {name:?}: use a class name (R6Game.R6TerroristHuntGame) or one of \
                 hunt, mission, hostage, lonewolf, practice, training, story"
            ));
        }
    };
    Ok(format!("R6Game.R6{class}"))
}

/// The plan file `name`: a path that exists, else `Save/Plan/<name>` in the first tree that has
/// it (`roots` in priority order: the overlay, the top layer first, then the game).
pub fn resolve_plan(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    roots.iter().map(|r| r.join("Save").join("Plan").join(name)).find(|p| p.is_file())
}

/// Where `PostLogin` loads the plan from (`..\Save\Plan\Backup\Backup.pln`).
pub const BACKUP: &str = "Save/Plan/Backup/Backup.pln";

/// What the start will set, decided before boot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub map: String,
    pub game_class: String,
    /// `m_iTeamStart`: the first team of the plan with operatives.
    pub team_start: i32,
    /// `m_ReloadPlanning`: a plan is there for `PostLogin` to load.
    pub reload_plan: bool,
    /// Where the plan came from (for the log).
    pub plan: Option<PathBuf>,
    /// The Go is the Observer button's (`LeaveForGame(_ObserverMode = true)`).
    pub observer: bool,
}

/// Resolves the step: writes the plan (its header set to `Backup` as the game writes it) to the
/// overlay's `Backup.pln` and picks the game class (the step's, else the plan's game type, else
/// Training for a `Training_*` map, else Terrorist Hunt). Without a plan, the map's own plan is
/// used (one under a tree's `Save/Plan` whose header names the map; of the game class if one has
/// it); a mission needs one, training does not.
///
/// A plan whose header names another map is refused, and the last `Backup.pln` is used only when
/// it is named: the game writes `Backup` as its map, so it can be any map's plan. Another map's
/// plan starts the player's team at that map's coordinates; when none of it can spawn there, the
/// game keeps the destroyed planning controller as the viewport's actor and its next frame
/// faults at `0x00550065` (`docs/re/mission-start-1.60.md`).
pub fn prepare(step: &MapStep, roots: &[PathBuf], overlay: &Path) -> Result<Prepared, String> {
    let read_plan = |p: &Path| -> Result<rs3_plan::Plan, String> {
        let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        rs3_plan::Plan::parse(&bytes).map_err(|e| format!("{}: {e}", p.display()))
    };
    let (source, plan) = match &step.plan {
        Some(name) => {
            let p = resolve_plan(name, roots).ok_or_else(|| format!("plan not found: {name}"))?;
            let plan = read_plan(&p)?;
            if !plan.map.eq_ignore_ascii_case("Backup") && !plan.map.eq_ignore_ascii_case(&step.map) {
                return Err(format!("{name} is a plan made for {}, not {}", plan.map, step.map));
            }
            (Some(p), Some(plan))
        }
        None => (None, None),
    };
    let game_class = match (&step.game, &plan) {
        (Some(g), _) => game_class(g)?,
        (None, Some(p)) if !p.map.eq_ignore_ascii_case("Backup") => game_class(&p.game_type)
            .map_err(|e| format!("the plan's game type: {e}; give one with game <type>"))?,
        _ if step.map.to_ascii_lowercase().starts_with("training_") => game_class("training")?,
        _ => game_class("hunt")?,
    };
    let training = game_class.eq_ignore_ascii_case("R6Game.R6TrainingMgr");
    let (source, plan) = match (source, plan) {
        (Some(s), Some(p)) => (Some(s), Some(p)),
        _ if training => (None, None),
        _ => match own_plan(&step.map, &game_class, roots) {
            Some((s, p)) => (Some(s), Some(p)),
            None => {
                return Err(format!(
                    "no plan for {}: give one (plan <file>, --plan); the last Backup.pln is used only when named \
                     (plan Backup/Backup.pln), as it holds no map name",
                    step.map
                ));
            }
        },
    };
    let team_start = plan
        .as_ref()
        .and_then(|p| p.teams.iter().position(|t| !t.operatives.is_empty()))
        .unwrap_or(0) as i32;
    if let Some(mut p) = plan {
        p.map = "Backup".into();
        p.game_type = "Backup".into();
        let bytes = p.to_bytes().map_err(|e| format!("plan: {e}"))?;
        let out = overlay.join(BACKUP);
        std::fs::create_dir_all(out.parent().expect("a parent"))
            .and_then(|()| std::fs::write(&out, bytes))
            .map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(Prepared { map: step.map.clone(), game_class, team_start, reload_plan: source.is_some() && !training, plan: source, observer: step.observer })
}

/// The map's own plan: the first `.pln` under the trees' `Save/Plan` (in `roots` order, then by
/// path) whose header names `map`, preferring one whose game type is `class`. Unreadable files
/// and the map-less `Backup.pln` are skipped.
fn own_plan(map: &str, class: &str, roots: &[PathBuf]) -> Option<(PathBuf, rs3_plan::Plan)> {
    let mut first = None;
    for root in roots {
        let Ok(files) = rs3_plan::scan_dir(&root.join("Save").join("Plan"), rs3_plan::Source::Other) else { continue };
        for f in files {
            let Some(plan) = std::fs::read(&f.path).ok().and_then(|b| rs3_plan::Plan::parse(&b).ok()) else { continue };
            if !plan.map.eq_ignore_ascii_case(map) {
                continue;
            }
            if game_class(&plan.game_type).is_ok_and(|c| c.eq_ignore_ascii_case(class)) {
                return Some((f.path, plan));
            }
            first.get_or_insert((f.path, plan));
        }
    }
    first
}

/// Export names used.
pub(crate) const FSTRING_ASSIGN: &str = "??4FString@@QAEAAV0@PBG@Z";
pub(crate) const PROCESS_EVENT: &str = "?ProcessEvent@UObject@@UAEXPAVUFunction@@PAX1@Z";
/// `UStruct::PropertiesSize` (`docs/re/guest-reflection.md`): a function's frame size, which
/// covers its parameters.
pub(crate) const STRUCT_SIZE: u32 = 0x44;
/// The console, menus and start info must be there this many frames before the start.
const SETTLE: u64 = 30;
/// While waiting, look every this many frames (the object scan is slow).
const PROBE_EVERY: u64 = 15;
/// The planning screen must be up within this many frames of the map load request.
const PLANNING_TIMEOUT: u64 = 6000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Waiting for the main menu.
    Menu { ready_since: Option<u64> },
    /// The map is loading for planning (asked at that frame); waiting for the planning screen.
    Loading { asked: u64, ready_since: Option<u64> },
    Done,
}

/// Drives one start through the menus' own functions: from the main menu, what the Custom
/// Mission page's "planning" button does (with the plan reloaded as after a retry); once the
/// planning screen is up with the plan's teams in the gear room, what its Go button does.
pub struct MapStart {
    step_frame: u64,
    stay: bool,
    prep: Prepared,
    phase: Phase,
}

impl MapStart {
    pub fn new(step: &MapStep, prep: Prepared) -> Self {
        Self { step_frame: step.frame, stay: step.stay, prep, phase: Phase::Menu { ready_since: None } }
    }

    pub fn done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// Call after each frame. `mod_ready`: the profile's mod switch (if any) has returned to the
    /// main menu. Returns a step's outcome when one fires (the map load, then the Go); an error
    /// ends the start.
    pub fn after_frame(&mut self, m: &mut Machine, frame: u64, mod_ready: bool) -> Option<Result<String, String>> {
        if frame < self.step_frame || !mod_ready {
            return None;
        }
        let probe = frame.is_multiple_of(PROBE_EVERY);
        let r = match self.phase {
            Phase::Done => return None,
            Phase::Menu { ready_since: None } => {
                if probe && Menus::find(m).is_some() {
                    self.phase = Phase::Menu { ready_since: Some(frame) };
                }
                return None;
            }
            Phase::Menu { ready_since: Some(at) } if frame < at + SETTLE => return None,
            Phase::Menu { .. } => {
                let r = self.load(m, frame);
                self.phase = if r.is_ok() && !self.training() {
                    Phase::Loading { asked: frame, ready_since: None }
                } else {
                    Phase::Done
                };
                r
            }
            Phase::Loading { asked, ready_since } => {
                if frame > asked + PLANNING_TIMEOUT {
                    self.phase = Phase::Done;
                    Err(format!("no planning screen within {PLANNING_TIMEOUT} frames of the map load"))
                } else if let Some(at) = ready_since {
                    if frame < at + SETTLE {
                        return None;
                    }
                    self.phase = Phase::Done;
                    if self.stay {
                        Ok(format!("frame {frame}: planning screen up, staying (no Go)"))
                    } else {
                        self.go(m, frame)
                    }
                } else {
                    if probe && Menus::find(m).is_some_and(|k| k.planning_up(m)) {
                        self.phase = Phase::Loading { asked, ready_since: Some(frame) };
                    }
                    return None;
                }
            }
        };
        Some(r)
    }

    fn training(&self) -> bool {
        self.prep.game_class.eq_ignore_ascii_case("R6Game.R6TrainingMgr")
    }

    /// The start info, then the map load: `LaunchTraining`, or the roster, `ResetMenus` and
    /// `PreloadMapForPlanning` with the root's planning flags set.
    fn load(&self, m: &mut Machine, frame: u64) -> Result<String, String> {
        let k = Menus::find(m).ok_or("the menus are gone")?;
        let r = &k.r;
        let sgi = k.sgi;
        let class = read(m, sgi + 0x24)?;
        let p = &self.prep;
        let at = sgi + prop(m, r, class, "m_MapName", PropKind::Str)?.offset;
        set_str(m, at, &p.map)?;
        let at = sgi + prop(m, r, class, "m_GameMode", PropKind::Str)?.offset;
        set_str(m, at, &p.game_class)?;
        let mission = find_mission(m, r, &p.map);
        let at = sgi + prop(m, r, class, "m_CurrentMission", PropKind::Object)?.offset;
        write(m, at, mission.unwrap_or(0))?;
        for name in ["m_SkipPlanningPhase", "m_ReloadPlanning", "m_ReloadActionPointOnly"] {
            set_bool(m, r, sgi, name, false)?;
        }
        let diff = sgi + prop(m, r, class, "m_DifficultyLevel", PropKind::Int)?.offset;
        if !(1..=3).contains(&read(m, diff)?) {
            write(m, diff, 1)?;
        }
        let terro = sgi + prop(m, r, class, "m_iNbTerro", PropKind::Int)?.offset;
        if read(m, terro)? as i32 <= 0 {
            write(m, terro, 35)?;
        }
        let what = if self.training() {
            call(m, r, k.console, "LaunchTraining", &[])?;
            "LaunchTraining"
        } else {
            set_bool(m, r, k.root, "m_bLoadingPlanning", true)?;
            set_bool(m, r, k.root, "m_bReloadPlan", p.reload_plan)?;
            // The Custom Mission page's roster (the gear room picks the plan's operatives
            // from it), then its reset of the intel and planning pages.
            call(m, r, k.root, "ResetCustomMissionOperatives", &[])?;
            call(m, r, k.root, "ResetMenus", &[])?;
            call(m, r, k.console, "PreloadMapForPlanning", &[])?;
            "PreloadMapForPlanning"
        };
        Ok(format!(
            "frame {frame}: {what} {} as {} (plan {}, mission {})",
            p.map,
            p.game_class,
            p.plan.as_deref().map_or_else(|| "none".into(), |p| p.display().to_string()),
            if mission.is_some() { "found" } else { "none" }
        ))
    }

    /// The planning screen's Go (or its Observer button): `LeaveForGame(observer, team)`.
    fn go(&self, m: &mut Machine, frame: u64) -> Result<String, String> {
        let k = Menus::find(m).ok_or("the menus are gone")?;
        let team = self.prep.team_start as u32;
        // The planning screen opens on its briefing page, which plays the mission's movie. The
        // game's own quick-play button stops it before its Go (`R6MenuRootWindow.LaunchQuickPlay`);
        // left playing, the movie is drawn over every mission frame.
        call(m, &k.r, k.root, "StopWidgetSound", &[])?;
        call(m, &k.r, k.root, "LeaveForGame", &[("_ObserverMode", u32::from(self.prep.observer)), ("_iTeamStart", team)])?;
        Ok(format!("frame {frame}: LeaveForGame (team {team}{})", if self.prep.observer { ", observer" } else { "" }))
    }
}

/// The console, its root window and its `Master.m_StartGameInfo`.
struct Menus {
    r: Reflect,
    console: u32,
    root: u32,
    sgi: u32,
}

impl Menus {
    fn find(m: &mut Machine) -> Option<Menus> {
        let r = Reflect::probe(m).ok()?;
        let console = crate::modstate::find_console(m)?;
        let obj = |m: &mut Machine, obj: u32, name: &str| -> Option<u32> {
            let class = m.mem().read_u32(obj + 0x24).ok()?;
            let p = r.find_property(m, class, name).filter(|p| p.kind == PropKind::Object)?;
            m.mem().read_u32(obj + p.offset).ok().filter(|&v| v != 0)
        };
        let root = obj(m, console, "Root")?;
        let master = obj(m, console, "Master")?;
        let sgi = obj(m, master, "m_StartGameInfo")?;
        Some(Menus { r, console, root, sgi })
    }

    /// The root has run its `GotoPlanning` after the level change (it clears
    /// `m_bLoadingPlanning` there), and the player is a planning controller.
    fn planning_up(&self, m: &mut Machine) -> bool {
        let Ok(class) = read(m, self.root + 0x24) else { return false };
        let Some(p) = self.r.find_property(m, class, "m_bLoadingPlanning") else { return false };
        let loading = read(m, self.root + p.offset).is_ok_and(|v| v & p.bitmask != 0);
        let viewport = read(m, self.console + 0x30).unwrap_or(0);
        let Ok(class) = read(m, viewport + 0x24) else { return false };
        let actor = self
            .r
            .find_property(m, class, "Actor")
            .and_then(|p| read(m, viewport + p.offset).ok())
            .unwrap_or(0);
        let planning = actor != 0
            && read(m, actor + 0x24)
                .ok()
                .and_then(|c| self.r.object_name(m, c))
                .is_some_and(|n| n.eq_ignore_ascii_case("R6PlanningCtrl"));
        !loading && planning
    }
}

/// A left click on the planning map at viewport pixel (`x`, `y`), as the planning widget hands
/// one on: `R6PlanningCtrl.LMouseDown(X, Y)`, whose `GetClickResult` renders a hit-test pass.
/// An error unless the planning screen is up.
pub fn planning_click(m: &mut Machine, x: f32, y: f32) -> Result<(), String> {
    let k = Menus::find(m).ok_or("the menus are not up")?;
    if !k.planning_up(m) {
        return Err("the planning screen is not up".into());
    }
    let viewport = read(m, k.console + 0x30)?;
    let class = read(m, viewport + 0x24)?;
    let p = k.r.find_property(m, class, "Actor").ok_or("no viewport Actor")?;
    let actor = read(m, viewport + p.offset)?;
    call(m, &k.r, actor, "LMouseDown", &[("X", x.to_bits()), ("Y", y.to_bits())])
}

/// Opens the planning screen's map page, as its tab does: `R6MenuRootWindow.ChangeCurrentWidget`
/// with the planning widget's id (9). The page's `ShowWindow` turns the level's 3D rendering on
/// (`m_bAllow3DRendering`); on the briefing page the map is not drawn, so a click hits nothing.
pub fn show_planning_map(m: &mut Machine) -> Result<(), String> {
    let k = Menus::find(m).ok_or("the menus are not up")?;
    call(m, &k.r, k.root, "ChangeCurrentWidget", &[("widgetID", 9)])
}

/// Whether the planning screen is up (the root has run its `GotoPlanning`; the player is a
/// planning controller).
pub fn planning_is_up(m: &mut Machine) -> bool {
    Menus::find(m).is_some_and(|k| k.planning_up(m))
}

pub(crate) fn prop(m: &mut Machine, r: &Reflect, class: u32, name: &str, kind: PropKind) -> Result<Prop, String> {
    r.find_property(m, class, name)
        .filter(|p| p.kind == kind)
        .ok_or_else(|| format!("{name} not found as {kind:?}"))
}

fn set_bool(m: &mut Machine, r: &Reflect, obj: u32, name: &str, on: bool) -> Result<(), String> {
    let class = read(m, obj + 0x24)?;
    let b = prop(m, r, class, name, PropKind::Bool)?;
    let at = obj + b.offset;
    let v = read(m, at)?;
    write(m, at, if on { v | b.bitmask } else { v & !b.bitmask })
}

/// Calls the script function `name` of `obj` through `UObject::ProcessEvent`, with these
/// parameters (by name; ints, or bools as 0/1) and the rest zero.
pub fn call(m: &mut Machine, r: &Reflect, obj: u32, name: &str, args: &[(&str, u32)]) -> Result<(), String> {
    let class = read(m, obj + 0x24)?;
    let f = r.find_function(m, class, name).ok_or_else(|| format!("no function {name}"))?;
    let size = read(m, f + STRUCT_SIZE)?.clamp(4, 0x1000);
    let parms = win_api::alloc_guest(m, &vec![0u8; size as usize]).map_err(|e| e.to_string())?;
    let r2 = (|| {
        for &(arg, v) in args {
            let p = r.find_property(m, f, arg).ok_or_else(|| format!("{name} has no parameter {arg}"))?;
            let v = if p.kind == PropKind::Bool { if v != 0 { p.bitmask } else { 0 } } else { v };
            write(m, parms + p.offset, v)?;
        }
        let pe = export(m, "core.dll", PROCESS_EVENT)?;
        m.call_this(pe, obj, &[f, parms, 0]).map(|_| ()).map_err(|e| e.to_string())
    })();
    let _ = win_api::free_guest(m, parms);
    r2
}

pub(crate) fn read(m: &Machine, at: u32) -> Result<u32, String> {
    m.mem().read_u32(at).map_err(|e| e.to_string())
}

pub(crate) fn write(m: &mut Machine, at: u32, v: u32) -> Result<(), String> {
    m.mem_mut().write_u32(at, v).map_err(|e| e.to_string())
}

pub(crate) fn export(m: &Machine, module: &str, name: &str) -> Result<u32, String> {
    let base = m.module_handle(Some(module)).ok_or_else(|| format!("{module} is not loaded"))?;
    m.get_proc_address(base, name).ok_or_else(|| format!("{module} lacks {name}"))
}

/// Assigns `s` to the guest `FString` at `at` with Core's own `operator=`, so the guest's
/// allocator owns the text.
pub(crate) fn set_str(m: &mut Machine, at: u32, s: &str) -> Result<(), String> {
    let f = export(m, "core.dll", FSTRING_ASSIGN)?;
    let text = win_api::alloc_guest(m, &win_api::utf16z(s)).map_err(|e| e.to_string())?;
    let r = m.call_this(f, at, &[text]).map_err(|e| e.to_string());
    let _ = win_api::free_guest(m, text);
    r.map(|_| ())
}

/// The `R6MissionDescription` of `map` (its `m_MapName`, any case); a non-campaign one first.
fn find_mission(m: &mut Machine, r: &Reflect, map: &str) -> Option<u32> {
    let mut best: Option<(bool, u32)> = None;
    for (obj, class) in r.objects_of_class(m, "R6MissionDescription") {
        let Some(name) = r.find_property(m, class, "m_MapName").and_then(|p| r.read(m, obj, &p)) else { continue };
        if !name.eq_ignore_ascii_case(map) {
            continue;
        }
        let campaign = r
            .find_property(m, class, "m_bCampaignMission")
            .and_then(|p| r.read(m, obj, &p))
            .is_some_and(|v| v == "True");
        if best.is_none_or(|(c, _)| c && !campaign) {
            best = Some((campaign, obj));
        }
    }
    best.map(|(_, o)| o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_step_takes_a_map_a_game_and_a_plan_with_spaces() {
        let s = MapStep::parse(10, "Embassy game hunt plan (Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln").unwrap();
        assert_eq!(
            s,
            MapStep {
                frame: 10,
                map: "Embassy".into(),
                game: Some("hunt".into()),
                plan: Some("(Classic) Embassy/Terrorist Hunt/00_OBSERVE_MS.pln".into()),
                observer: false,
                stay: false,
            }
        );
        let o = MapStep::parse(0, "Embassy observer plan a b.pln").unwrap();
        assert!((o.observer, o.plan.as_deref()) == (true, Some("a b.pln")));
        assert_eq!(MapStep::parse(0, "Training").unwrap().game, None);
        assert!(MapStep::parse(0, "").is_err());
        assert!(MapStep::parse(0, "Embassy fast").is_err());
        assert!(MapStep::parse(0, "Embassy game").is_err());
    }

    #[test]
    fn game_types_name_their_classes() {
        assert_eq!(game_class("Terrorist Hunt").unwrap(), "R6Game.R6TerroristHuntGame");
        assert_eq!(game_class("RGM_MissionMode").unwrap(), "R6Game.R6MissionGame");
        assert_eq!(game_class("Hostage Rescue").unwrap(), "R6Game.R6HostageRescueGame");
        assert_eq!(game_class("lone-wolf").unwrap(), "R6Game.R6LoneWolfGame");
        assert_eq!(game_class("training").unwrap(), "R6Game.R6TrainingMgr");
        assert_eq!(game_class("SupplyDrop.SDHuntGame").unwrap(), "SupplyDrop.SDHuntGame");
        assert!(game_class("Backup").is_err());
    }

    fn plan_bytes(map: &str, game: &str, operatives_in: usize) -> Vec<u8> {
        let mut teams: Vec<rs3_plan::Team> = (0..3)
            .map(|_| rs3_plan::Team { operatives: vec![], start_point: 0, current_node: -1, waypoints: vec![] })
            .collect();
        teams[operatives_in].operatives.push(rs3_plan::Operative {
            id: 1,
            armor: "R6Description.R6DescMediumWinterCamo".into(),
            weapons: ["a".into(), "b".into()],
            bullets: ["FMJ".into(), "FMJ".into()],
            weapon_gadgets: ["".into(), "".into()],
            gadgets: ["".into(), "".into()],
            speciality: "ID_ASSAULT".into(),
        });
        rs3_plan::Plan { version: 7, map: map.into(), game_type: game.into(), current_team: 0, teams }
            .to_bytes()
            .unwrap()
    }

    #[test]
    fn a_plan_is_written_as_the_backup_and_names_the_game_and_team() {
        let dir = tempfile::tempdir().unwrap();
        let (overlay, game) = (dir.path().join("overlay"), dir.path().join("game"));
        let plans = game.join("Save/Plan/(MP) Training/Terrorist Hunt");
        std::fs::create_dir_all(&plans).unwrap();
        std::fs::write(plans.join("T.pln"), plan_bytes("Training", "Terrorist Hunt", 1)).unwrap();
        let step = MapStep::parse(0, "Training plan (MP) Training/Terrorist Hunt/T.pln").unwrap();
        let p = prepare(&step, &[overlay.clone(), game.clone()], &overlay).unwrap();
        assert_eq!(p.game_class, "R6Game.R6TerroristHuntGame");
        assert_eq!((p.team_start, p.reload_plan), (1, true));
        let backup = rs3_plan::Plan::parse(&std::fs::read(overlay.join(BACKUP)).unwrap()).unwrap();
        assert_eq!((backup.map.as_str(), backup.game_type.as_str()), ("Backup", "Backup"));
        assert_eq!(backup.teams[1].operatives.len(), 1);
        // The step's game type wins over the plan's.
        let step = MapStep::parse(0, "Training game mission plan (MP) Training/Terrorist Hunt/T.pln").unwrap();
        assert_eq!(prepare(&step, &[overlay.clone(), game.clone()], &overlay).unwrap().game_class, "R6Game.R6MissionGame");
    }

    fn put_plan(root: &Path, rel: &str, bytes: Vec<u8>) {
        let p = root.join("Save/Plan").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    #[test]
    fn training_needs_no_plan_and_a_mission_without_one_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let (overlay, game) = (dir.path().join("overlay"), dir.path().join("game"));
        let roots = [overlay.clone(), game.clone()];
        let err = prepare(&MapStep::parse(0, "Embassy").unwrap(), &roots, &overlay).unwrap_err();
        assert!(err.contains("no plan"), "{err}");
        let t = prepare(&MapStep::parse(0, "Training_basics").unwrap(), &roots, &overlay).unwrap();
        assert_eq!((t.game_class.as_str(), t.reload_plan), ("R6Game.R6TrainingMgr", false));
    }

    // Backup.pln names no map (the game writes `Backup` in its header), so it may be another
    // map's plan: the player's team then starts at another map's coordinates, fails to spawn, and
    // the game renders through the destroyed planning controller (eip 0x00550065).
    #[test]
    fn without_a_plan_the_maps_own_plan_is_used_not_the_last_backup() {
        let dir = tempfile::tempdir().unwrap();
        let (overlay, game) = (dir.path().join("overlay"), dir.path().join("game"));
        let roots = [overlay.clone(), game.clone()];
        put_plan(&overlay, "Backup/Backup.pln", plan_bytes("Backup", "Backup", 0));
        put_plan(&game, "Embassy/Terrorist Hunt/E.pln", plan_bytes("Embassy", "Terrorist Hunt", 0));
        put_plan(&game, "Garage/Mission/GM.pln", plan_bytes("Garage", "Mission", 1));
        put_plan(&game, "Garage/Terrorist Hunt/GT.pln", plan_bytes("garage", "Terrorist Hunt", 2));
        let p = prepare(&MapStep::parse(0, "Garage").unwrap(), &roots, &overlay).unwrap();
        assert_eq!(p.plan.as_deref(), Some(game.join("Save/Plan/Garage/Terrorist Hunt/GT.pln").as_path()));
        assert_eq!((p.game_class.as_str(), p.reload_plan, p.team_start), ("R6Game.R6TerroristHuntGame", true, 2));
        let backup = rs3_plan::Plan::parse(&std::fs::read(overlay.join(BACKUP)).unwrap()).unwrap();
        assert_eq!(backup.map, "Backup");
        assert_eq!(backup.teams[2].operatives.len(), 1, "the map's own plan went into the backup");
        // The step's game type picks among the map's plans.
        let p = prepare(&MapStep::parse(0, "Garage game mission").unwrap(), &roots, &overlay).unwrap();
        assert_eq!((p.game_class.as_str(), p.team_start), ("R6Game.R6MissionGame", 1));
        // A map with no plan of its own is an error, though a backup is there.
        let err = prepare(&MapStep::parse(0, "Bank").unwrap(), &roots, &overlay).unwrap_err();
        assert!(err.contains("no plan for Bank"), "{err}");
        // The backup is used when it is asked for by name (now the Mission plan's, written above).
        let p = prepare(&MapStep::parse(0, "Garage plan Backup/Backup.pln").unwrap(), &roots, &overlay).unwrap();
        assert_eq!(p.plan.as_deref(), Some(overlay.join(BACKUP).as_path()));
        assert_eq!((p.game_class.as_str(), p.reload_plan, p.team_start), ("R6Game.R6TerroristHuntGame", true, 1));
    }

    #[test]
    fn a_plan_made_for_another_map_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let overlay = dir.path().join("overlay");
        put_plan(&overlay, "Embassy/Terrorist Hunt/E.pln", plan_bytes("Embassy", "Terrorist Hunt", 0));
        let step = MapStep::parse(0, "Garage plan Embassy/Terrorist Hunt/E.pln").unwrap();
        let err = prepare(&step, std::slice::from_ref(&overlay), &overlay).unwrap_err();
        assert!(err.contains("made for Embassy"), "{err}");
        assert!(!overlay.join(BACKUP).exists());
    }

    #[test]
    fn a_missing_plan_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let e = prepare(&MapStep::parse(0, "Embassy plan nope.pln").unwrap(), &[dir.path().into()], dir.path()).unwrap_err();
        assert!(e.contains("plan not found"), "{e}");
    }
}
