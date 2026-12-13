use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};
use ue_package::{MAGIC, ObjRef, Package, read_leading_block};

/// Failure lines printed in text mode before the totals line.
const MAX_PRINTED: usize = 50;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_dir() {
            walk(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

fn is_package(path: &Path) -> bool {
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && u32::from_le_bytes(head) == MAGIC
}

#[derive(Default)]
struct Totals {
    packages: usize,
    ok: usize,
    failed: usize,
    exports: usize,
    props_ok: usize,
    props_failed: usize,
    skipped: usize,
}

pub fn run(dir: &Path, as_json: bool) -> Result<ExitCode, Box<dyn std::error::Error>> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()).into());
    }
    let mut files = Vec::new();
    walk(dir, &mut files)?;
    files.sort();

    let mut t = Totals::default();
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    for f in &files {
        if !is_package(f) {
            t.skipped += 1;
            continue;
        }
        t.packages += 1;
        let rel = f.strip_prefix(dir).unwrap_or(f).display().to_string();
        let pkg = match Package::open(f) {
            Ok(p) => p,
            Err(e) => {
                t.failed += 1;
                lines.push(format!("FAIL {rel}: {e}"));
                rows.push(json!({ "path": rel, "status": "failed", "error": e.to_string() }));
                continue;
            }
        };
        t.ok += 1;
        t.exports += pkg.exports.len();
        let mut prop_errors = Vec::new();
        for i in 0..pkg.exports.len() {
            match read_leading_block(&pkg, i) {
                Ok(_) => t.props_ok += 1,
                Err(e) => {
                    t.props_failed += 1;
                    let what = format!(
                        "{} ({})",
                        pkg.object_path(ObjRef::Export(i)),
                        pkg.class_name(ObjRef::Export(i))
                    );
                    lines.push(format!("PROPS {rel} / {what}: {e}"));
                    prop_errors.push(json!({ "export": what, "error": e.to_string() }));
                }
            }
        }
        rows.push(json!({
            "path": rel, "status": "ok", "exports": pkg.exports.len(),
            "props_failed": prop_errors.len(), "prop_errors": prop_errors,
        }));
    }

    let totals = format!(
        "packages={} ok={} failed={} exports={} props_ok={} props_failed={} skipped={}",
        t.packages, t.ok, t.failed, t.exports, t.props_ok, t.props_failed, t.skipped
    );
    if as_json {
        let doc = json!({
            "dir": dir.display().to_string(),
            "files": Value::Array(rows),
            "totals": {
                "packages": t.packages, "ok": t.ok, "failed": t.failed, "exports": t.exports,
                "props_ok": t.props_ok, "props_failed": t.props_failed, "skipped": t.skipped,
            },
        });
        println!("{}", serde_json::to_string(&doc)?);
    } else {
        let hidden = lines.len().saturating_sub(MAX_PRINTED);
        for l in lines.iter().take(MAX_PRINTED) {
            println!("{l}");
        }
        if hidden > 0 {
            println!("... {hidden} more failures (use --json for all)");
        }
        println!("{totals}");
    }
    Ok(if t.failed == 0 && t.props_failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
