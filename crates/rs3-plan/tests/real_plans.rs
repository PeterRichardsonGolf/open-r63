//! Round trip over the player's own plans: the game's `Save/Plan` and, when present, a mod
//! pack's. Reads `RS3_GAME_DIR` (default `./game`) and `RS3_PLAN_PACK_DIR` (default
//! `$HOME/.local/share/rs3/mods/ce-base/Save/Plan`); skips when neither exists or
//! `RS3_SKIP_GAME_TESTS=1`.

use std::path::{Path, PathBuf};

use rs3_plan::{Plan, Source, scan_dir};

fn plan_dirs() -> Vec<(PathBuf, Source)> {
    let game = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game"));
    let pack = std::env::var_os("RS3_PLAN_PACK_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| Path::new(&h).join(".local/share/rs3/mods/ce-base/Save/Plan"))
        });
    let mut v = vec![(game.join("Save/Plan"), Source::Vanilla)];
    if let Some(p) = pack {
        v.push((p, Source::Pack));
    }
    v.into_iter().filter(|(p, _)| p.is_dir()).collect()
}

#[test]
fn every_real_plan_round_trips_byte_identical() {
    if std::env::var_os("RS3_SKIP_GAME_TESTS").is_some() {
        return;
    }
    let dirs = plan_dirs();
    if dirs.is_empty() {
        eprintln!("no plan folders found; skipping");
        return;
    }
    let (mut total, mut bytes_ok, mut json_ok) = (0, 0, 0);
    let mut failures = vec![];
    for (dir, source) in &dirs {
        let files = scan_dir(dir, *source).unwrap();
        eprintln!("{}: {} plans", dir.display(), files.len());
        for f in files {
            total += 1;
            let data = std::fs::read(&f.path).unwrap();
            let plan = match Plan::parse(&data) {
                Ok(p) => p,
                Err(e) => {
                    failures.push(format!("{}: parse: {e}", f.path.display()));
                    continue;
                }
            };
            // The game's own plans must pass our structural check.
            for d in plan.check().errors {
                failures.push(format!(
                    "{}: check error [{}] {}",
                    f.path.display(),
                    d.code,
                    d.message
                ));
            }
            if plan.to_bytes().unwrap() == data {
                bytes_ok += 1;
            } else {
                failures.push(format!(
                    "{}: bytes differ after parse+write",
                    f.path.display()
                ));
                continue;
            }
            // show --json then write must give the same bytes too.
            let json = serde_json::to_string(&plan).unwrap();
            match Plan::from_spec(&json).and_then(|p| p.to_bytes()) {
                Ok(b) if b == data => json_ok += 1,
                Ok(_) => failures.push(format!("{}: JSON round trip differs", f.path.display())),
                Err(e) => failures.push(format!("{}: JSON round trip: {e}", f.path.display())),
            }
        }
    }
    eprintln!("{total} plans: {bytes_ok} byte-identical, {json_ok} identical through JSON");
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
