//! Prints the facts about a stock install that first-start setup rests on: the saved build
//! version of every package, the language files and folders, and the `Save/` tree. It asserts
//! only what must hold (the walk found packages and parsed them). The numbers it prints are
//! recorded in `docs/re/stock-install-facts.md`. Needs the game (`RS3_GAME_DIR`, default
//! `./game`); skipped with `RS3_SKIP_GAME_TESTS=1` or when the folder is missing.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use ue_package::{MAGIC, PackageSummary};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    if !dir.is_dir() {
        eprintln!(
            "skipped: no game folder at {} (set RS3_GAME_DIR)",
            dir.display()
        );
        return None;
    }
    Some(dir)
}

/// Every file and folder under `dir`, sorted, as paths relative to `base`.
fn walk(base: &Path, dir: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("readable folder")
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let rel = path.strip_prefix(base).expect("under base").to_path_buf();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            dirs.push(rel);
            walk(base, &path, files, dirs);
        } else if kind.is_file() {
            files.push(rel);
        }
    }
}

/// Folder names that name a language, in full or as a UE2 language code.
const LANGUAGE_WORDS: &[&str] = &[
    "english",
    "french",
    "german",
    "italian",
    "spanish",
    "russian",
    "polish",
    "czech",
    "hungarian",
    "korean",
    "japanese",
    "chinese",
    "dutch",
    "portuguese",
    "brazilian",
    "deutsch",
    "francais",
    "espanol",
    "italiano",
    "int",
    "fra",
    "frt",
    "deu",
    "det",
    "ita",
    "itt",
    "esp",
    "est",
    "rus",
    "pol",
    "cze",
    "hun",
    "kor",
    "jpn",
];

fn names_language(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| LANGUAGE_WORDS.contains(&word))
}

fn starts_with_magic(path: &Path) -> bool {
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && u32::from_le_bytes(head) == MAGIC
}

#[test]
fn stock_facts() {
    let Some(game) = game_dir() else { return };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    walk(&game, &game, &mut files, &mut dirs);
    println!("install: {} files, {} folders", files.len(), dirs.len());

    // Saved build version of every package (any file that starts with the package magic).
    let mut builds: BTreeMap<String, Vec<&PathBuf>> = BTreeMap::new();
    let mut saved: Vec<(u32, &PathBuf)> = Vec::new();
    let mut failed = Vec::new();
    for rel in &files {
        let path = game.join(rel);
        if !starts_with_magic(&path) {
            continue;
        }
        let data = std::fs::read(&path).expect("readable package");
        match PackageSummary::parse(&data) {
            Ok(s) => {
                let key = format!(
                    "version {} licensee {} saved_build {:?}",
                    s.version, s.licensee, s.saved_build
                );
                builds.entry(key).or_default().push(rel);
                saved.extend(s.saved_build.map(|b| (b, rel)));
            }
            Err(e) => failed.push(format!("{}: {e}", rel.display())),
        }
    }
    let parsed: usize = builds.values().map(Vec::len).sum();
    println!("packages parsed: {parsed}, failed: {}", failed.len());
    for (key, paths) in &builds {
        let examples: Vec<_> = paths
            .iter()
            .take(3)
            .map(|p| p.display().to_string())
            .collect();
        println!(
            "  {key}: {} packages, e.g. {}",
            paths.len(),
            examples.join(", ")
        );
    }
    for f in &failed {
        println!("  parse failed: {f}");
    }
    // The packages saved by the shipped build itself (the highest build value seen).
    if let Some(top) = saved.iter().map(|(b, _)| *b).max() {
        println!("packages saved with build {top}:");
        for (_, rel) in saved.iter().filter(|(b, _)| *b == top) {
            println!("  {}", rel.display());
        }
    }

    // Language-dependent files and folders.
    println!("localisation files (.int and other language extensions):");
    for rel in &files {
        let ext = rel
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if LANGUAGE_WORDS.contains(&ext.as_str()) {
            let len = std::fs::metadata(game.join(rel))
                .map(|m| m.len())
                .unwrap_or(0);
            println!("  {} ({len} bytes)", rel.display());
        }
    }
    println!("folders with a language name:");
    for rel in &dirs {
        // The folder's own name only, so a language folder's subfolders are not listed again.
        if rel.file_name().is_some_and(|c| names_language(&c.to_string_lossy())) {
            println!("  {}/", rel.display());
        }
    }

    // The Save/ tree.
    let save: Vec<_> = dirs.iter().filter(|d| d.starts_with("Save")).collect();
    let save_files: Vec<_> = files.iter().filter(|f| f.starts_with("Save")).collect();
    println!("Save/: {} folders, {} files", save.len(), save_files.len());
    for d in &save {
        println!("  {}/", d.display());
    }
    for f in &save_files {
        let len = std::fs::metadata(game.join(f))
            .map(|m| m.len())
            .unwrap_or(0);
        println!("  {} ({len} bytes)", f.display());
    }

    assert!(parsed > 0, "no package parsed under {}", game.display());
}

/// A stock install passes the version check and classifies as clean against the committed
/// stock list.
#[test]
fn stock_install_checks_clean() {
    use rs3_launch::setup::check::{check_game, classify};
    use rs3_launch::setup::stocklist::StockList;

    let Some(game) = game_dir() else { return };
    let stock = StockList::load_builtin();
    assert_eq!(check_game(&game, &stock), Ok(()));
    let report = classify(&game, &stock).expect("the game folder is readable");
    println!(
        "changed {}, added {}, player {}, mods {:?}, unused natives {:?}",
        report.changed.len(),
        report.added.len(),
        report.player.len(),
        report.mods,
        report.unused_natives
    );
    assert!(report.is_clean(), "changed {:?}, added {:?}", report.changed, report.added);
}

/// How long the scan behind `rs3 play`'s "the game folder changed" check takes (warm cache).
#[test]
fn folder_scan_time() {
    use rs3_launch::setup::state::scan_folder;
    let Some(game) = game_dir() else { return };
    scan_folder(&game).expect("the game folder is readable");
    let runs = 5;
    let start = std::time::Instant::now();
    let mut files = 0;
    for _ in 0..runs {
        files = scan_folder(&game).unwrap().len();
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0 / runs as f64;
    println!("folder scan: {files} files, {ms:.1} ms per scan (mean of {runs}, warm)");
}
