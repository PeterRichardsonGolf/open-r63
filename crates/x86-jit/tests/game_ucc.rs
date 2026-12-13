//! The Steam 1.60 UCC.exe, translated, against the Wine oracle transcripts.

use std::path::PathBuf;

use win_api::ProcessConfig;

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

/// Runs UCC.exe with `args` on a fresh overlay; returns (exit code, stdout).
fn ucc(name: &str, args: &[&str]) -> Option<(u32, String)> {
    let dir = game_dir()?;
    let overlay = workspace_root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(&overlay).unwrap();
    let mut cfg = ProcessConfig::new(&dir, &overlay);
    cfg.args = args.iter().map(|s| s.to_string()).collect();
    let (m, r) = win_api::run::run_program(cfg);
    let code = r.unwrap_or_else(|e| {
        let recent: Vec<String> = m
            .recent_blocks()
            .iter()
            .map(|e| format!("{e:08x}"))
            .collect();
        panic!(
            "UCC {args:?} failed: {e}\nrecent blocks: {}\nstdout so far:\n{}",
            recent.join(" "),
            String::from_utf8_lossy(win_api::stdout(&m))
        )
    });
    Some((
        code,
        String::from_utf8_lossy(win_api::stdout(&m)).into_owned(),
    ))
}

#[test]
fn game_ucc_boots_to_main() {
    let Some((_, out)) = ucc("boots_to_main", &[]) else {
        return;
    };
    assert!(
        out.contains("ucc.exe: UnrealOS execution environment"),
        "stdout:\n{out}"
    );
}

/// Wine's stdout for the same command. The only normalisation, on
/// both sides, is dropping CR: UCC writes CRLF in text mode and the oracle script strips it.
fn assert_matches_wine(name: &str, args: &[&str], golden: &str) {
    let Some((_, out)) = ucc(name, args) else {
        return;
    };
    let ours = out.replace('\r', "");
    let wine = golden.replace('\r', "");
    if ours != wine {
        let first = ours
            .lines()
            .zip(wine.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(ours.lines().count().min(wine.lines().count()));
        panic!(
            "UCC {args:?} differs from Wine at line {}:\n--- ours ---\n{ours}\n--- wine ---\n{wine}",
            first + 1
        );
    }
}

#[test]
fn game_ucc_noargs_matches_wine() {
    assert_matches_wine("noargs", &[], include_str!("golden/ucc_noargs.txt"));
}

/// `Help`, not `help`: Wine's launcher swallows a lone lowercase `help` argument (it never
/// reaches UCC), while UCC matches the commandlet name case-insensitively.
#[test]
fn game_ucc_help_matches_wine() {
    assert_matches_wine("help", &["Help"], include_str!("golden/ucc_help.txt"));
}

/// Loads Core.u through the original linker and fails an assertion; the message and the
/// guard/unguard history come from C++ exceptions caught and rethrown through every frame.
#[test]
fn game_ucc_hello_world_matches_wine() {
    assert_matches_wine(
        "hello",
        &["Core.HelloWorldCommandlet"],
        include_str!("golden/ucc_hello.txt"),
    );
}

#[test]
fn game_ucc_unknown_commandlet_matches_wine() {
    assert_matches_wine(
        "nosuch",
        &["nosuchcmd"],
        include_str!("golden/ucc_nosuch.txt"),
    );
}

/// FNV-1a over every file under `dir`, with its relative path, in sorted order.
fn tree_hash(dir: &std::path::Path) -> u64 {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3);
        }
    };
    for f in files {
        eat(f.strip_prefix(dir).unwrap().to_string_lossy().as_bytes());
        eat(&std::fs::read(&f).unwrap());
    }
    h
}

#[test]
fn game_dir_unchanged_after_ucc() {
    let Some(dir) = game_dir() else { return };
    let system = win_api::run::system_dir(&dir);
    let before = tree_hash(&system);
    ucc("unchanged", &["Help"]);
    assert_eq!(tree_hash(&system), before, "UCC wrote into game/System");
}
