//! Tests against your local game install. See CONTRIBUTING.md for env vars.

use std::path::PathBuf;
use ue_package::PackageSummary;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `None` means "skip": only when RS3_SKIP_GAME_TESTS=1. A missing dir otherwise panics.
fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("game"));
    assert!(
        dir.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    Some(dir)
}

#[test]
fn game_core_u_summary() {
    let Some(dir) = game_dir() else { return };
    let s = PackageSummary::parse(&std::fs::read(dir.join("system/Core.u")).unwrap()).unwrap();
    assert_eq!(
        (s.licensee, s.name_count, s.import_count, s.export_count),
        (14, 428, 17, 775)
    );
    assert_eq!(
        (
            s.generations[0].export_count,
            s.generations[0].name_count,
            s.saved_build
        ),
        (775, 428, Some(412))
    );
}

#[test]
fn game_color_utx_is_v100() {
    let Some(dir) = game_dir() else { return };
    let s = PackageSummary::parse(&std::fs::read(dir.join("textures/Color.utx")).unwrap()).unwrap();
    assert_eq!(
        (s.version, s.licensee, s.name_offset, s.saved_build),
        (100, 4, 64, None)
    );
}

fn env_dir(var: &str, default_rel: &str) -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join(default_rel));
    if !dir.is_dir() {
        eprintln!("skipping: {} not found (set {var})", dir.display());
        return None;
    }
    Some(dir)
}

/// Every file under `dir` whose first 4 bytes are the package magic.
fn packages_under(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let mut head = [0u8; 4];
                use std::io::Read;
                if std::fs::File::open(&p)
                    .and_then(|mut f| f.read_exact(&mut head))
                    .is_ok()
                    && u32::from_le_bytes(head) == ue_package::MAGIC
                {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

fn assert_all_load(dir: &std::path::Path, expected: usize) {
    let files = packages_under(dir);
    let failures: Vec<String> = files
        .iter()
        .filter_map(|f| {
            ue_package::Package::open(f)
                .err()
                .map(|e| format!("{}: {e}", f.display()))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} failures, first: {:?}",
        failures.len(),
        &failures[..failures.len().min(10)]
    );
    assert_eq!(files.len(), expected);
}

#[test]
fn game_core_u_tables() {
    let Some(dir) = game_dir() else { return };
    let p = ue_package::Package::open(&dir.join("system/Core.u")).unwrap();
    assert_eq!(p.names[0].name, "None");
    assert_eq!(p.exports.len(), 775);
    let object = p.find_export("Object").unwrap();
    assert_eq!(p.class_name(ue_package::ObjRef::Export(object)), "Class");
}

#[test]
fn game_all_packages_load() {
    let Some(dir) = game_dir() else { return };
    assert_all_load(&dir, 551);
}

#[test]
fn game_iron_wrath_packages_load() {
    let Some(dir) = env_dir("RS3_DLC_DIR", "dlc/iron-wrath") else {
        return;
    };
    assert_all_load(&dir, 230);
    let (mut l13, mut l14) = (0, 0);
    for f in packages_under(&dir) {
        match ue_package::PackageSummary::parse(&std::fs::read(&f).unwrap())
            .unwrap()
            .licensee
        {
            13 => l13 += 1,
            14 => l14 += 1,
            other => panic!("unexpected licensee {other} in {}", f.display()),
        }
    }
    assert_eq!((l13, l14), (119, 111));
}

#[test]
fn game_community_edition_packages_load() {
    let Some(dir) = env_dir(
        "RS3_CE_DIR",
        "mods/community-edition/Rainbow Six 3 Community Edition",
    ) else {
        return;
    };
    assert_all_load(&dir, 2294);
}

fn assert_props_parse(dir: &std::path::Path) {
    let mut ok = 0usize;
    let mut failures = Vec::new();
    for f in packages_under(dir) {
        let pkg = ue_package::Package::open(&f).unwrap();
        for i in 0..pkg.exports.len() {
            match ue_package::read_leading_block(&pkg, i) {
                Ok(_) => ok += 1,
                Err(e) => failures.push(format!(
                    "{} / {} / {} / {e}",
                    f.display(),
                    pkg.object_path(ue_package::ObjRef::Export(i)),
                    pkg.class_name(ue_package::ObjRef::Export(i))
                )),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures (ok={ok}); first 20:\n{}",
        failures.len(),
        failures[..failures.len().min(20)].join("\n")
    );
}

#[test]
fn game_props_parse_everywhere() {
    let Some(dir) = game_dir() else { return };
    assert_props_parse(&dir);
}

#[test]
fn game_iron_wrath_props_parse() {
    let Some(dir) = env_dir("RS3_DLC_DIR", "dlc/iron-wrath") else {
        return;
    };
    assert_props_parse(&dir);
}

#[test]
fn game_community_edition_props_parse() {
    let Some(dir) = env_dir(
        "RS3_CE_DIR",
        "mods/community-edition/Rainbow Six 3 Community Edition",
    ) else {
        return;
    };
    assert_props_parse(&dir);
}
