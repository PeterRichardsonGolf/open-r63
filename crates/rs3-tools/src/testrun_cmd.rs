//! `rs3 testrun`: play test lists in the game as a TEST RUN, or lint them
//!.
//!
//! - `rs3 testrun <list.toml>... [--profile <name>]`: play these lists.
//! - `rs3 testrun --pending [--profile <name>]`: every list in `test-runs/` with a test not done.
//! - `rs3 testrun lint [<list.toml>...]`: check lists (all of `test-runs/` when none is named).
//! - `rs3 testrun preflight [<list.toml>...]`: the preflight gate's static pass (playing a list runs it too).
//! - `rs3 testrun preflight-log <list.toml> <test-id> <game-log>`: the gate's scene pass on a headless run's log.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rs3_launch::modprofile::ModProfile;
use rs3_launch::testrun::drive::TestRunConfig;
use rs3_launch::testrun::list::{LintFacts, TestList};
use rs3_launch::testrun::preflight::{preflight, scene_findings};
use rs3_launch::testrun::results::{Results, results_path};

pub struct Options {
    /// List files, or `lint` and list files.
    pub args: Vec<String>,
    pub pending: bool,
    pub profile: Option<String>,
    pub window: Option<String>,
    /// `--game`; without it, the folder `rs3 setup` remembered (see `resolve_game`).
    pub game: Option<PathBuf>,
}

/// The lists' folder, from the repository root (the wrapper script runs from there).
const LISTS: &str = "test-runs";

pub fn run(o: Options) -> Result<ExitCode, String> {
    if o.args.first().map(String::as_str) == Some("lint") {
        let game = rs3_launch::setup::run::resolve_game(o.game.as_deref(), &rs3_launch::devenv::data_dir())?;
        return lint(&game.game_dir, &o.args[1..]);
    }
    match o.args.first().map(String::as_str) {
        Some("preflight") => return gate(&o.args[1..]),
        Some("preflight-log") => return scene(&o.args[1..]),
        _ => {}
    }
    let data = rs3_launch::devenv::data_dir();
    let mut lists = Vec::new();
    if o.pending {
        if !o.args.is_empty() {
            return Err("--pending takes no list files".into());
        }
        for f in list_files(Path::new(LISTS))? {
            let l = read_list(&f)?;
            if !Results::load(&results_path(&data, &l.id)).pending(&l).is_empty() {
                lists.push(l);
            }
        }
    } else {
        if o.args.is_empty() {
            return Err("name the lists to play, or use --pending (see `rs3 testrun --help`)".into());
        }
        for f in &o.args {
            lists.push(read_list(Path::new(f))?);
        }
    }
    let faults: Vec<String> = lists.iter().flat_map(|l| preflight(l).into_iter().map(move |m| format!("{}: {m}", l.id))).collect();
    if !faults.is_empty() {
        return Err(format!("the preflight gate is closed:\n  {}", faults.join("\n  ")));
    }
    let profile_of = |l: &TestList| l.profile.clone().unwrap_or_else(|| "vanilla".into());
    let Some(first) = lists.first() else {
        println!("testrun: no list has a pending test");
        return Ok(ExitCode::SUCCESS);
    };
    // Layers are fixed for the life of the process: one profile per run.
    let profile = o.profile.clone().unwrap_or_else(|| profile_of(first));
    let (play, other): (Vec<TestList>, Vec<TestList>) =
        lists.into_iter().partition(|l| o.profile.is_some() || profile_of(l) == profile);
    let names: Vec<&str> = play.iter().map(|l| l.id.as_str()).collect();
    eprintln!("testrun: profile {profile}, lists {}", names.join(", "));
    let opts = crate::play_cmd::Options {
        game: o.game,
        overlay: None,
        headless: false,
        frames: None,
        d3d_trace: None,
        stats: false,
        renderer: "wgpu".into(),
        script: None,
        no_audio: false,
        window: o.window,
        record_audio: None,
        screenshot_after_frames: Vec::new(),
        pad: None,
        pad_device: None,
        gyro: None,
        aim_assist: None,
        vsync: "on".into(),
        cpu_profile: false,
        profile: (profile != "vanilla").then(|| profile.clone()),
        map: None,
        game_type: None,
        plan: None,
        replay: None,
        layers_dir: None,
        start_overlay: None,
        args: Vec::new(),
        test_run: Some(TestRunConfig { lists: play, profile }),
    };
    let r = crate::play_cmd::run(opts);
    if !other.is_empty() {
        let names: Vec<String> = other.iter().map(|l| format!("{} ({})", l.id, profile_of(l))).collect();
        println!("testrun: lists of other profiles are still pending: {}", names.join(", "));
    }
    println!("testrun: results in {}", data.join("test-runs/results").display());
    r
}

fn read_list(f: &Path) -> Result<TestList, String> {
    let text = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
    TestList::parse(&text).map_err(|e| format!("{}: {e}", f.display()))
}

/// The `.toml` files in `dir`, sorted.
fn list_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    v.sort();
    Ok(v)
}

/// `rs3 testrun preflight`: the static gate over lists, one line per fault, exit 1 if any.
fn gate(files: &[String]) -> Result<ExitCode, String> {
    let files: Vec<PathBuf> = if files.is_empty() { list_files(Path::new(LISTS))? } else { files.iter().map(PathBuf::from).collect() };
    let mut faults = 0;
    for f in &files {
        let l = read_list(f)?;
        let msgs = preflight(&l);
        for m in &msgs {
            println!("{}: {m}", f.display());
        }
        faults += msgs.len();
        if msgs.is_empty() {
            println!("{}: gate open", f.display());
        }
    }
    Ok(if faults == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `rs3 testrun preflight-log <list> <test-id> <game-log>`: the scene pass over a headless run's log.
fn scene(args: &[String]) -> Result<ExitCode, String> {
    let [list, id, log] = args else {
        return Err("usage: rs3 testrun preflight-log <list.toml> <test-id> <game-log>".into());
    };
    let l = read_list(Path::new(list))?;
    let t = l.tests.iter().find(|t| &t.id == id).ok_or_else(|| format!("{list}: no test '{id}'"))?;
    let text = std::fs::read_to_string(log).map_err(|e| format!("{log}: {e}"))?;
    let msgs = scene_findings(t, &text);
    for m in &msgs {
        println!("{m}");
    }
    if msgs.is_empty() {
        println!("test '{id}': the setup showed what it should");
    }
    Ok(if msgs.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `rs3 testrun lint`: one line per fault, exit 1 if there is any.
pub fn lint(game: &Path, files: &[String]) -> Result<ExitCode, String> {
    let files: Vec<PathBuf> = if files.is_empty() { list_files(Path::new(LISTS))? } else { files.iter().map(PathBuf::from).collect() };
    let facts = facts(game);
    let mut faults = 0;
    for f in &files {
        let msgs = match read_list(f) {
            Ok(l) => l.lint(&facts),
            Err(e) => vec![e],
        };
        for m in &msgs {
            println!("{}: {m}", f.display());
        }
        faults += msgs.len();
        if msgs.is_empty() {
            println!("{}: ok", f.display());
        }
    }
    Ok(if faults == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// What the lint checks names against; a fact not at hand is not checked (and said so).
fn facts(game: &Path) -> LintFacts {
    let maps_dir = game.join("maps");
    let maps = maps_dir.is_dir().then(|| {
        std::fs::read_dir(&maps_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension()?.to_str()?.eq_ignore_ascii_case("rsm")).then(|| p.file_stem()?.to_str().map(String::from))?
            })
            .collect::<Vec<_>>()
    });
    let plans = maps.is_some().then(|| {
        let root = game.join("Save/Plan");
        let mut out = Vec::new();
        walk(&root, &root, &mut out);
        out
    });
    if maps.is_none() {
        eprintln!("lint: no game folder at {}: maps and plans are not checked", game.display());
    }
    let all = ModProfile::list(&rs3_launch::devenv::data_dir());
    let profiles = (all.len() > 1).then_some(all);
    if profiles.is_none() {
        eprintln!("lint: the player folder has no launch profiles: profile names are not checked");
    }
    let src = Path::new("mods-src/smart-target");
    let aids = src.is_dir().then(|| rs3_launch::testrun::aid::aid_names(src));
    if aids.is_none() {
        eprintln!("lint: no mod source here (run from the repository root): aid names are not checked");
    }
    LintFacts { maps, plans, profiles, aids }
}

/// Every `.pln` under `dir`, as a path relative to `root` with `/`.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pln"))
            && let Ok(rel) = p.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}
