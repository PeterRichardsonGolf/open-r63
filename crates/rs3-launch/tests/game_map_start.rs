//! A mission started without the menus: the script's `map` step, no clicks (the menus' own
//! functions run from the host). Vanilla game,
//! headless, no renderer. Game-gated.

use std::path::PathBuf;

use rs3_launch::script::Script;
use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

/// The Training map (the multiplayer one, `Training.rsm`) as Terrorist Hunt, with the plan the
/// game ships for it. The game type comes from the plan's header.
const SCRIPT: &str = "\
10 map Training plan (MP) Training/Terrorist Hunt/TRN_TERRORIST_ACTION.pln
1500 quit
";

#[test]
fn mission_starts_without_menus() {
    let Some(game) = game() else { return };
    let overlay = root().join(".run/tests/map_start");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(SCRIPT).unwrap();
    assert!(script.events.iter().all(|(_, e)| !matches!(e, win_api::window::HostEvent::MouseButton { .. })));
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);

    let log = std::fs::read(overlay.join("system/RavenShield.log")).unwrap();
    let log = String::from_utf8_lossy(&log);
    let at = |s: &str| log.find(s).unwrap_or_else(|| panic!("the log has {s:?}"));
    let game_class = at("Game class is 'R6TerroristHuntGame'");
    let level = at("Level is Level Training.MyLevel");
    let started = at("R6Console CreateInGameMenus bLaunchMultiPlayer False");
    assert!(game_class < level && level < started, "loaded as Terrorist Hunt, then the mission started");
    // The plan's kit went through the gear room: the operatives get their armour classes (a
    // plan holds descriptions, which spawn mesh-less pawns when used as classes).
    let after = &log[started..];
    assert!(!after.contains("CreateTeamMember"), "no team member failed to spawn properly");
    assert!(!after.contains("playanim with no mesh"), "every operative has a mesh");
}

/// Banking House as its campaign mission. It has a briefing movie (`Videos/Bank.bik`), which the
/// planning screen's first page plays.
const BANK: &str = "\
10 map Bank plan Banking House/Mission/BNK_MISSION.pln
1500 quit
";

/// A direct start must stop the briefing movie, as the game's own quick-play button does
/// (`R6MenuRootWindow.LaunchQuickPlay` calls `StopWidgetSound` before `LeaveForGame`). Left open,
/// the renderer shows one movie frame on top of every mission frame.
#[test]
fn map_start_stops_the_briefing_movie() {
    let Some(game) = game() else { return };
    let overlay = root().join(".run/tests/map_start_movie");
    let _ = std::fs::remove_dir_all(&overlay);
    let script = Script::parse(BANK).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.skip_movies = false;
    cfg.skip_startup_movies = true;
    cfg.max_frames = Some(script.last_frame() + 10);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);

    let log = std::fs::read(overlay.join("system/RavenShield.log")).unwrap();
    let log = String::from_utf8_lossy(&log);
    assert!(log.contains("R6Console CreateInGameMenus bLaunchMultiPlayer False"), "the mission started");
    eprintln!("movie frames shown: {}", out.movie_frames);
    assert!(out.movie_frames > 0, "the briefing movie played on the planning screen (else this test proves nothing)");
    // More than a thousand mission frames follow the start; the movie must not run through them.
    assert!(out.movie_frames < 300, "{} movie frames: the briefing movie ran on through the mission", out.movie_frames);
}
