//! Tests against your local game install (`RS3_GAME_DIR`, see CONTRIBUTING.md).

use std::collections::HashMap;
use std::path::PathBuf;

use rs3_re::{NativeEntry, extract_natives};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

fn natives(dir: &std::path::Path, dll: &str) -> Vec<NativeEntry> {
    extract_natives(dll, &std::fs::read(dir.join("system").join(dll)).unwrap()).unwrap()
}

fn find<'a>(list: &'a [NativeEntry], class: &str, function: &str) -> &'a NativeEntry {
    list.iter()
        .find(|e| e.class == class && e.function == function)
        .unwrap_or_else(|| panic!("{class}::{function} missing"))
}

#[test]
fn game_core_exec_abs_is_186() {
    let Some(dir) = game_dir() else { return };
    assert_eq!(
        find(&natives(&dir, "Core.dll"), "UObject", "execAbs").index,
        Some(186)
    );
}

#[test]
fn game_engine_exec_trace_is_277() {
    let Some(dir) = game_dir() else { return };
    assert_eq!(
        find(&natives(&dir, "Engine.dll"), "AActor", "execTrace").index,
        Some(277)
    );
}

#[test]
fn game_core_tokens_present() {
    let Some(dir) = game_dir() else { return };
    let core = natives(&dir, "Core.dll");
    // UE2 EExprToken values: EX_LocalVariable=0x00, EX_InstanceVariable=0x01,
    // EX_Jump=0x06, EX_Stop=0x08, EX_Nothing=0x0B, EX_EndFunctionParms=0x16.
    // (execReturn is not exported by the 1.60 Core.dll.)
    for (f, token) in [
        ("execLocalVariable", 0x00),
        ("execInstanceVariable", 0x01),
        ("execJump", 0x06),
        ("execStop", 0x08),
        ("execNothing", 0x0B),
        ("execEndFunctionParms", 0x16),
    ] {
        assert_eq!(find(&core, "UObject", f).index, Some(token), "{f}");
    }
}

#[test]
fn game_export_counts() {
    let Some(dir) = game_dir() else { return };
    let want = [
        ("Core.dll", 280),
        ("Engine.dll", 360),
        ("R6Engine.dll", 90),
        ("R6Game.dll", 24),
        ("R6GameService.dll", 39),
        ("IpDrv.dll", 26),
    ];
    for (dll, n) in want {
        let list = natives(&dir, dll);
        let registered = list.iter().filter(|e| e.index.is_some()).count();
        eprintln!("{dll}: exec exports {} registered {registered}", list.len());
        assert_eq!(list.len(), n, "{dll}");
    }
}

/// Every `native(N)` declared in the 1.60 `Object.uc` (as UELib decompiles it) maps to a Core exec with
/// index N.
#[test]
fn game_cross_check_script() {
    let Some(dir) = game_dir() else { return };
    let uc = workspace_root().join("reference/decompiled-1.60/Core/Object.uc");
    let Ok(src) = std::fs::read_to_string(&uc)
        .or_else(|_| std::fs::read(&uc).map(|b| String::from_utf8_lossy(&b).into_owned()))
    else {
        eprintln!("skipping: {} not found", uc.display());
        return;
    };
    let by_index: HashMap<u16, &NativeEntry> = {
        let core = Box::leak(Box::new(natives(&dir, "Core.dll")));
        core.iter()
            .filter_map(|e| e.index.map(|i| (i, e)))
            .collect()
    };
    let mut declared = 0;
    let mut missing = Vec::new();
    for line in src.lines() {
        let Some(rest) = line.split("native(").nth(1) else {
            continue;
        };
        let Some((n, _)) = rest.split_once(')') else {
            continue;
        };
        let Ok(n) = n.trim().parse::<u16>() else {
            continue;
        };
        declared += 1;
        if !by_index.contains_key(&n) {
            missing.push(format!("{n}: {}", line.trim()));
        }
    }
    eprintln!(
        "1.60 Object.uc declares {declared} indexed natives; missing in 1.60 Core.dll: {}",
        missing.len()
    );
    for m in &missing {
        eprintln!("  {m}");
    }
    assert!(declared > 150, "parsed too few declarations: {declared}");
    assert!(
        missing.is_empty(),
        "{} indexed natives missing",
        missing.len()
    );
}
