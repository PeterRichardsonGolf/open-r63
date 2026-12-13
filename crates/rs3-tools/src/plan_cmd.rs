//! `rs3 plan`: read, list, check and write Raven Shield planning files (`.pln`).
//!
//! With `--json` (always for `write`) every command prints one JSON object on stdout:
//! `{"ok":true,...}` on success, `{"ok":false,"error":{"code","message"}}` and exit status 1 on
//! failure. Nothing is ever prompted. Schema: `docs/plan-tool.md`.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use rs3_plan::{Plan, PlanError, PlanFile, PlanSummary, Source, scan_dir, summarise};
use serde_json::{Value, json};

#[derive(Subcommand)]
pub enum PlanCommand {
    /// Print everything in a plan file (`-` reads stdin).
    Show {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Summarise the plans in the game folder and any mod packs.
    List {
        /// Map name (case-insensitive, substring of the folder or header name).
        #[arg(long)]
        map: Option<String>,
        /// Mode name, e.g. "Terrorist Hunt" (case-insensitive, exact).
        #[arg(long)]
        mode: Option<String>,
        /// Only plans that use no go codes.
        #[arg(long)]
        no_go_codes: bool,
        /// Only plans with at least this many teams that have waypoints.
        #[arg(long, default_value_t = 0)]
        min_teams: usize,
        /// `path` (default), `length` (longest first), `waypoints` (most first) or `teams`.
        #[arg(long, default_value = "path")]
        sort: String,
        /// Keep only the first N after sorting.
        #[arg(long)]
        limit: Option<usize>,
        /// Vanilla game folder (its `Save/Plan` is scanned). Default: `RS3_GAME_DIR`, else `game`.
        #[arg(long)]
        game: Option<PathBuf>,
        /// A `Save/Plan` folder of a mod pack (repeatable). Default: `RS3_PLAN_PACK_DIR`, the
        /// Community Edition folder under `mods/`, and the imported `ce-base` layer when present.
        #[arg(long)]
        pack: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Validate a plan file: structure, enums, counts, go codes used (`-` reads stdin).
    Check {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Copy a plan with a different game mode (and optionally map) in its header; the body is
    /// untouched. Prints JSON.
    Convert {
        file: PathBuf,
        /// New game mode, e.g. "Terrorist Hunt", "Mission", "Hostage Rescue", "Lone Wolf".
        #[arg(long)]
        mode: String,
        /// New header map name too.
        #[arg(long)]
        map: Option<String>,
        out: PathBuf,
        /// Replace an existing output file.
        #[arg(long)]
        overwrite: bool,
    },
    /// Build a plan file from a JSON spec (`-` reads stdin). Prints JSON.
    Write {
        /// The spec: a file, or `-` for stdin. Accepts `show --json` output.
        #[arg(long = "json", value_name = "SPEC")]
        spec: PathBuf,
        out: PathBuf,
        /// Write even when the check finds errors.
        #[arg(long)]
        force: bool,
        /// Replace an existing output file.
        #[arg(long)]
        overwrite: bool,
    },
}

pub fn run(cmd: PlanCommand) -> ExitCode {
    let (json_out, result) = match cmd {
        PlanCommand::Show { file, json } => (json, show(&file)),
        PlanCommand::List {
            map,
            mode,
            no_go_codes,
            min_teams,
            sort,
            limit,
            game,
            pack,
            json,
        } => (
            json,
            list(
                &Filter {
                    map,
                    mode,
                    no_go_codes,
                    min_teams,
                    sort,
                    limit,
                },
                game,
                pack,
            ),
        ),
        PlanCommand::Check { file, json } => (json, check(&file)),
        PlanCommand::Convert {
            file,
            mode,
            map,
            out,
            overwrite,
        } => (true, convert(&file, &mode, map, &out, overwrite)),
        PlanCommand::Write {
            spec,
            out,
            force,
            overwrite,
        } => (true, write(&spec, &out, force, overwrite)),
    };
    match result {
        Ok(v) => {
            let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(true);
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v).unwrap());
            } else {
                print_text(&v);
            }
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            if json_out {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &json!({"ok": false, "error": {"code": code(&e), "message": e.to_string()}})
                    )
                    .unwrap()
                );
            } else {
                eprintln!("error: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn code(e: &PlanError) -> &'static str {
    match e {
        PlanError::Truncated { .. } => "truncated",
        PlanError::Malformed { .. } => "malformed",
        PlanError::TrailingBytes { .. } => "trailing_bytes",
        PlanError::UnsupportedVersion(_) => "unsupported_version",
        PlanError::Spec(_) => "bad_spec",
        PlanError::Unwritable(_) => "unwritable",
        PlanError::Io { .. } => "io",
    }
}

fn io_err(path: &Path, source: std::io::Error) -> PlanError {
    PlanError::Io {
        path: path.display().to_string(),
        source,
    }
}

fn read_input(path: &Path) -> Result<Vec<u8>, PlanError> {
    if path == Path::new("-") {
        let mut v = Vec::new();
        std::io::stdin()
            .read_to_end(&mut v)
            .map_err(|e| io_err(path, e))?;
        Ok(v)
    } else {
        std::fs::read(path).map_err(|e| io_err(path, e))
    }
}

fn load(path: &Path) -> Result<(Plan, usize), PlanError> {
    let data = read_input(path)?;
    let plan = Plan::parse(&data)?;
    Ok((plan, data.len()))
}

fn show(file: &Path) -> Result<Value, PlanError> {
    let (plan, bytes) = load(file)?;
    let summary = summarise(
        &PlanFile {
            path: file.into(),
            source: Source::Other,
            map: None,
            mode: None,
        },
        &plan,
    );
    Ok(
        json!({"ok": true, "file": file.display().to_string(), "bytes": bytes, "plan": plan, "summary": summary}),
    )
}

fn check(file: &Path) -> Result<Value, PlanError> {
    let (plan, _) = load(file)?;
    let report = plan.check();
    Ok(json!({
        "ok": report.ok(),
        "file": file.display().to_string(),
        "errors": report.errors,
        "warnings": report.warnings,
        "go_codes": report.go_codes,
        "go_codes_used": report.go_codes.total() > 0,
        "waypoints": plan.waypoint_count(),
        "not_checked": report.not_checked,
    }))
}

fn write(spec: &Path, out: &Path, force: bool, overwrite: bool) -> Result<Value, PlanError> {
    let text = String::from_utf8(read_input(spec)?)
        .map_err(|_| PlanError::Spec("spec is not UTF-8".into()))?;
    let mut v: Value =
        serde_json::from_str(&text).map_err(|e| PlanError::Spec(format!("not valid JSON: {e}")))?;
    // Accept the envelope `show --json` prints.
    if v.get("ok").is_some() && v.get("plan").is_some() {
        v = v["plan"].take();
    }
    let plan = Plan::from_value(&v)?;
    let report = plan.check();
    if !report.ok() && !force {
        return Ok(json!({
            "ok": false,
            "written": false,
            "error": {"code": "check_failed", "message": "the plan has errors; fix them or pass --force"},
            "errors": report.errors,
            "warnings": report.warnings,
        }));
    }
    if out.exists() && !overwrite {
        return Err(PlanError::Unwritable(format!(
            "{} exists (pass --overwrite)",
            out.display()
        )));
    }
    let bytes = plan.to_bytes()?;
    // The output must read back as the same plan.
    debug_assert_eq!(Plan::parse(&bytes)?.to_bytes()?, bytes);
    std::fs::write(out, &bytes).map_err(|e| io_err(out, e))?;
    Ok(json!({
        "ok": true,
        "written": true,
        "file": out.display().to_string(),
        "bytes": bytes.len(),
        "waypoints": plan.waypoint_count(),
        "errors": report.errors,
        "warnings": report.warnings,
        "go_codes": report.go_codes,
        "not_checked": report.not_checked,
    }))
}

fn convert(
    file: &Path,
    mode: &str,
    map: Option<String>,
    out: &Path,
    overwrite: bool,
) -> Result<Value, PlanError> {
    let (mut plan, _) = load(file)?;
    let (old_mode, old_map) = (plan.game_type.clone(), plan.map.clone());
    plan.game_type = mode.to_string();
    if let Some(m) = map {
        plan.map = m;
    }
    if out.exists() && !overwrite {
        return Err(PlanError::Unwritable(format!(
            "{} exists (pass --overwrite)",
            out.display()
        )));
    }
    let bytes = plan.to_bytes()?;
    std::fs::write(out, &bytes).map_err(|e| io_err(out, e))?;
    Ok(json!({
        "ok": true,
        "file": out.display().to_string(),
        "bytes": bytes.len(),
        "from": {"map": old_map, "game_type": old_mode},
        "to": {"map": plan.map, "game_type": plan.game_type},
    }))
}

struct Filter {
    map: Option<String>,
    mode: Option<String>,
    no_go_codes: bool,
    min_teams: usize,
    sort: String,
    limit: Option<usize>,
}

fn default_roots(game: Option<PathBuf>, pack: Vec<PathBuf>) -> Vec<(PathBuf, Source)> {
    let game = game
        .or_else(|| std::env::var_os("RS3_GAME_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("game"));
    let mut roots = vec![(game.join("Save/Plan"), Source::Vanilla)];
    let mut packs = pack;
    if packs.is_empty() {
        if let Some(p) = std::env::var_os("RS3_PLAN_PACK_DIR") {
            packs.push(p.into());
        }
        packs.push("mods/community-edition/Rainbow Six 3 Community Edition/Save/Plan".into());
        if let Some(h) = std::env::var_os("HOME") {
            packs.push(Path::new(&h).join(".local/share/rs3/mods/ce-base/Save/Plan"));
        }
    }
    roots.extend(packs.into_iter().map(|p| (p, Source::Pack)));
    roots.retain(|(p, _)| p.is_dir());
    roots
}

fn list(f: &Filter, game: Option<PathBuf>, pack: Vec<PathBuf>) -> Result<Value, PlanError> {
    let roots = default_roots(game, pack);
    if roots.is_empty() {
        return Err(PlanError::Spec(
            "no plan folders found (set --game / --pack or RS3_GAME_DIR / RS3_PLAN_PACK_DIR)"
                .into(),
        ));
    }
    let want_map = f.map.as_ref().map(|m| m.to_lowercase());
    let want_mode = f.mode.as_ref().map(|m| m.to_lowercase());
    let mut plans: Vec<PlanSummary> = vec![];
    let mut skipped = vec![];
    // The same file can sit in a pack and its imported copy: keep one.
    let mut seen: HashSet<(String, String, String, Vec<u8>)> = HashSet::new();
    for (root, source) in &roots {
        for file in scan_dir(root, *source)? {
            let data = std::fs::read(&file.path).map_err(|e| io_err(&file.path, e))?;
            let key = (
                file.map.clone().unwrap_or_default().to_lowercase(),
                file.mode.clone().unwrap_or_default().to_lowercase(),
                file.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default(),
                data.clone(),
            );
            if !seen.insert(key) {
                continue;
            }
            let plan = match Plan::parse(&data) {
                Ok(p) => p,
                Err(e) => {
                    skipped.push(
                        json!({"path": file.path.display().to_string(), "error": e.to_string()}),
                    );
                    continue;
                }
            };
            let s = summarise(&file, &plan);
            if let Some(m) = &want_map
                && !s.map.to_lowercase().contains(m)
                && !s.header_map.to_lowercase().contains(m)
            {
                continue;
            }
            if let Some(m) = &want_mode
                && s.mode.to_lowercase() != *m
            {
                continue;
            }
            if f.no_go_codes && s.go_codes > 0 {
                continue;
            }
            if s.teams < f.min_teams {
                continue;
            }
            plans.push(s);
        }
    }
    match f.sort.as_str() {
        "path" => {}
        "length" => plans.sort_by(|a, b| b.path_length.total_cmp(&a.path_length)),
        "waypoints" => plans.sort_by_key(|a| std::cmp::Reverse(a.waypoints)),
        "teams" => plans.sort_by(|a, b| {
            b.teams
                .cmp(&a.teams)
                .then(b.path_length.total_cmp(&a.path_length))
        }),
        other => {
            return Err(PlanError::Spec(format!(
                "unknown --sort {other:?} (path, length, waypoints, teams)"
            )));
        }
    }
    let total = plans.len();
    if let Some(n) = f.limit {
        plans.truncate(n);
    }
    Ok(json!({
        "ok": true,
        "roots": roots.iter().map(|(p, _)| p.display().to_string()).collect::<Vec<_>>(),
        "matched": total,
        "count": plans.len(),
        "plans": plans,
        "skipped": skipped,
    }))
}

fn print_text(v: &Value) {
    if let Some(plans) = v
        .get("plans")
        .and_then(Value::as_array)
        .filter(|_| v.get("roots").is_some())
    {
        println!(
            "{:<9} {:<24} {:<18} {:>5} {:>4} {:>4} {:>10}  file",
            "source", "map", "mode", "teams", "wps", "go", "length"
        );
        for p in plans {
            println!(
                "{:<9} {:<24} {:<18} {:>5} {:>4} {:>4} {:>10.0}  {}",
                p["source"].as_str().unwrap_or(""),
                p["map"].as_str().unwrap_or(""),
                p["mode"].as_str().unwrap_or(""),
                p["teams"].as_u64().unwrap_or(0),
                p["waypoints"].as_u64().unwrap_or(0),
                p["go_codes"].as_u64().unwrap_or(0),
                p["path_length"].as_f64().unwrap_or(0.0),
                p["path"].as_str().unwrap_or("")
            );
        }
        println!("{} of {} matching plans", v["count"], v["matched"]);
    } else if let Some(plan) = v.get("plan") {
        println!(
            "{}  map={} game_type={} version={} current_team={}",
            v["file"].as_str().unwrap_or(""),
            plan["map"],
            plan["game_type"],
            plan["version"],
            plan["current_team"]
        );
        for (i, t) in plan["teams"].as_array().into_iter().flatten().enumerate() {
            let wps = t["waypoints"].as_array().map_or(0, Vec::len);
            let ops = t["operatives"].as_array().map_or(0, Vec::len);
            println!(
                "team {i} {}: {ops} operatives, start point {}, {wps} waypoints",
                t["name"].as_str().unwrap_or(""),
                t["start_point"]
            );
            for o in t["operatives"].as_array().into_iter().flatten() {
                println!(
                    "  operative {} {} {} {}",
                    o["id"], o["speciality"], o["weapons"], o["gadgets"]
                );
            }
            for w in t["waypoints"].as_array().into_iter().flatten() {
                let p = &w["position"];
                let code = w["go_code"]
                    .as_str()
                    .map(|c| format!(" go={c}"))
                    .unwrap_or_default();
                println!(
                    "  {:>3} ({:.1}, {:.1}, {:.1}) {} {} action={} type={}{code}",
                    w["index"],
                    p["x"].as_f64().unwrap_or(0.0),
                    p["y"].as_f64().unwrap_or(0.0),
                    p["z"].as_f64().unwrap_or(0.0),
                    w["mode"].as_str().unwrap_or("?"),
                    w["speed"].as_str().unwrap_or("?"),
                    w["action"].as_str().unwrap_or("?"),
                    w["action_type"].as_str().unwrap_or("?"),
                );
            }
        }
    } else if v.get("written").is_some() {
        println!("{}", serde_json::to_string_pretty(v).unwrap());
    } else {
        println!(
            "{}: {}",
            v["file"].as_str().unwrap_or(""),
            if v["ok"].as_bool() == Some(true) {
                "ok"
            } else {
                "errors"
            }
        );
        for key in ["errors", "warnings"] {
            for d in v[key].as_array().into_iter().flatten() {
                println!(
                    "  {key}: [{}] {}",
                    d["code"].as_str().unwrap_or(""),
                    d["message"].as_str().unwrap_or("")
                );
            }
        }
        println!("  go codes: {}", v["go_codes"]);
        for n in v["not_checked"].as_array().into_iter().flatten() {
            println!("  not checked: {}", n.as_str().unwrap_or(""));
        }
    }
}
