use std::path::{Path, PathBuf};

use assert_cmd::Command;
use ue_package::testing::PackageBuilder;

fn sample_package() -> Vec<u8> {
    let mut payload = vec![1, 0x22]; // Health = Int 100
    payload.extend_from_slice(&100i32.to_le_bytes());
    payload.push(0); // None
    PackageBuilder::new(14)
        .name("None", 0)
        .name("Health", 0)
        .import("Core", "Class", 0, "Actor")
        .export(-1, 0, 0, "Thing", 0, &payload)
        .build()
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn rs3() -> Command {
    Command::cargo_bin("rs3").unwrap()
}

#[test]
fn version_names_the_release_and_the_commit() {
    let out = rs3().arg("--version").assert().success().get_output().stdout.clone();
    let s = String::from_utf8(out).unwrap();
    let commit = s
        .trim_end()
        .strip_prefix(concat!("rs3 ", env!("CARGO_PKG_VERSION"), " ("))
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(
        commit == "unknown" || (commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit())),
        "{s}"
    );
}

/// A copy of a program that can be started at once. Another process writes it. If this one did, a
/// program that another test starts at that moment would inherit the open file for a short time, and
/// the system does not start a file that somebody can still write ("Text file busy").
#[cfg(unix)]
fn copy_program(from: &Path, to: &Path) {
    let done = std::process::Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(done.success(), "{done}");
}

/// A copy of `rs3` alone in a folder.
#[cfg(unix)]
fn rs3_in(dir: &Path) -> Command {
    let to = dir.join("rs3");
    copy_program(&assert_cmd::cargo::cargo_bin("rs3"), &to);
    Command::new(to)
}

#[cfg(unix)]
#[test]
fn no_command_without_the_launcher_prints_the_help() {
    let dir = tempfile::tempdir().unwrap();
    let out = rs3_in(dir.path()).assert().code(2).get_output().clone();
    let help = String::from_utf8(out.stderr).unwrap();
    assert!(help.contains("Usage: rs3") && help.contains("inspect"), "{help}");
}

/// An update was cut short, and a file of the old version is gone.
#[cfg(unix)]
#[test]
fn no_game_and_no_setup_with_files_of_two_versions() {
    let dir = tempfile::tempdir().unwrap();
    let journal = format!(
        r#"{{"format":1,"from":"{}","to":"99.0.0","phase":"swapping","starts":0,"made":[],
            "files":[{{"name":"README.txt","replaces":true}},{{"name":"LICENSE","replaces":true}}]}}"#,
        env!("CARGO_PKG_VERSION")
    );
    for args in [&["play"][..], &["setup"]] {
        let work = dir.path().join("open-r63-update");
        std::fs::create_dir_all(work.join("new")).unwrap();
        write(&work, "journal.json", journal.as_bytes());
        write(dir.path(), "LICENSE", b"new");
        let data = dir.path().join("data");
        let out = rs3_in(dir.path()).args(args).env("RS3_DATA_DIR", &data).assert().code(1).get_output().clone();
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains("README.txt is missing") && said.contains("nothing was started"), "{said}");
        assert!(work.join("journal.json").exists(), "the next start tries again");
        assert!(!data.exists());
    }
}

#[cfg(unix)]
#[test]
fn no_command_starts_the_launcher_beside_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let ran = dir.path().join("ran");
    let launcher = write(
        dir.path(),
        "launcher.sh",
        b"#!/bin/sh\necho \"$#\" > \"$(dirname \"$0\")/ran.new\"\nmv \"$(dirname \"$0\")/ran.new\" \"$(dirname \"$0\")/ran\"\n",
    );
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    copy_program(&launcher, &dir.path().join("open-r63"));
    rs3_in(dir.path()).assert().success().stderr("");
    // `rs3` does not wait for the launcher.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !ran.exists() {
        assert!(std::time::Instant::now() < end, "the launcher did not start");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "0\n");
}

#[test]
fn inspect_summary_line() {
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "a.u", &sample_package());
    let out = rs3()
        .arg("inspect")
        .arg(&f)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    assert!(s.starts_with("version=118 licensee=14 names="), "{s}");
}

#[test]
fn inspect_exports_and_props() {
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "a.u", &sample_package());
    let out = rs3()
        .arg("inspect")
        .arg(&f)
        .args(["--exports", "--props", "Thing"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    assert!(
        s.contains("0\tActor\tThing\tflags=0x00000000\tsize=7\toffset="),
        "{s}"
    );
    assert!(s.contains("Health Int[0] 4"), "{s}");
}

#[test]
fn inspect_json_is_valid() {
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "a.u", &sample_package());
    let out = rs3()
        .arg("inspect")
        .arg(&f)
        .args(["--exports", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert!(v["exports"].is_array());
    assert_eq!(v["summary"]["version"], 118);
}

#[test]
fn inspect_bad_file_fails() {
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "bad.u", b"not a package");
    rs3().arg("inspect").arg(&f).assert().failure();
}

#[test]
fn conformance_skips_non_packages() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.u", &sample_package());
    write(dir.path(), "X.SB0", &[0x0b, 0, 0, 0, 1, 2, 3]);
    write(dir.path(), "a.pln", &[7, 0, 0, 0]);
    write(dir.path(), "b.ini", b"[Engine]\n");
    let out = rs3()
        .arg("conformance")
        .arg("--game")
        .arg(dir.path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    let last = s.lines().last().unwrap();
    assert!(last.starts_with("packages=1 ok=1 failed=0"), "{last}");
    assert!(last.contains("skipped=3"), "{last}");
}

#[test]
fn conformance_fails_on_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let mut bad = sample_package();
    bad.truncate(bad.len() - 3);
    write(dir.path(), "bad.u", &bad);
    let out = rs3()
        .arg("conformance")
        .arg("--game")
        .arg(dir.path())
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    assert!(s.lines().last().unwrap().contains("failed=1"), "{s}");
}

#[test]
fn conformance_json() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.u", &sample_package());
    let out = rs3()
        .args(["conformance", "--json", "--game"])
        .arg(dir.path())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["totals"]["packages"], 1);
    assert!(v["files"].is_array());
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `Some(dir)` when the named content directory exists and game tests are enabled.
fn content_dir(var: &str, default_rel: &str, required: bool) -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join(default_rel));
    if !dir.is_dir() {
        assert!(
            !required,
            "game files not found: set {var} or RS3_SKIP_GAME_TESTS=1"
        );
        eprintln!("skipping: {} not found", dir.display());
        return None;
    }
    Some(dir)
}

fn assert_conformance(dir: &Path, packages: usize) {
    let out = rs3()
        .arg("conformance")
        .arg("--game")
        .arg(dir)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    let last = s.lines().last().unwrap();
    assert!(
        last.starts_with(&format!("packages={packages} ok={packages} failed=0")),
        "{last}"
    );
    assert!(last.contains(" props_failed=0 "), "{last}");
}

#[test]
fn game_conformance_full() {
    let Some(dir) = content_dir("RS3_GAME_DIR", "game", true) else {
        return;
    };
    assert_conformance(&dir, 551);
}

#[test]
fn game_conformance_iron_wrath() {
    let Some(dir) = content_dir("RS3_DLC_DIR", "dlc/iron-wrath", false) else {
        return;
    };
    assert_conformance(&dir, 230);
}

#[test]
fn game_conformance_community_edition() {
    let Some(dir) = content_dir(
        "RS3_CE_DIR",
        "mods/community-edition/Rainbow Six 3 Community Edition",
        false,
    ) else {
        return;
    };
    assert_conformance(&dir, 2294);
}

#[test]
fn game_natives_csv() {
    let Some(dir) = content_dir("RS3_GAME_DIR", "game", true) else {
        return;
    };
    let out = rs3()
        .arg("natives")
        .arg(dir.join("system/Core.dll"))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let s = String::from_utf8(out).unwrap();
    assert_eq!(s.lines().next().unwrap(), "dll,class,function,index,rva");
    assert!(
        s.lines()
            .any(|l| l.starts_with("Core.dll,UObject,execAbs,186,0x")),
        "execAbs row missing"
    );
}

/// The repository's test lists lint clean (maps and plans are checked where the game folder is).
#[test]
fn testrun_lint_passes_on_the_repositorys_lists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = tempfile::tempdir().unwrap();
    let out = rs3()
        .current_dir(&root)
        .env("RS3_DATA_DIR", data.path())
        .args(["testrun", "lint"])
        .assert()
        .get_output()
        .clone();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    assert!(text.contains("breach-slice-a"), "the lint named the lists it read: {text}");
}

/// A list with a fault: exit 1 and the message.
#[test]
fn testrun_lint_fails_on_a_duplicate_test_id() {
    let dir = tempfile::tempdir().unwrap();
    let one = "[[test]]\nid = \"same\"\ntitle = \"T\"\ncheck = [\"C\"]\nmap = \"Bank\"\n";
    let f = write(dir.path(), "dup.toml", format!("id = \"dup\"\nfeature = \"F\"\n{one}{one}").as_bytes());
    let out = rs3().current_dir(dir.path()).env("RS3_DATA_DIR", dir.path()).args(["testrun", "lint"]).arg(&f).assert().code(1).get_output().clone();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("duplicate test id"), "{text}");
}

#[test]
fn host_exports_lists_what_a_mod_dll_can_import() {
    let out = Command::cargo_bin("rs3")
        .unwrap()
        .arg("host-exports")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for want in [
        "kernel32.dll AcquireSRWLockShared",
        "steam_api.dll SteamInternal_SteamAPI_Init",
        "d3d8.dll Direct3DCreate8",
        "dsound.dll DirectSoundCreate8",
    ] {
        assert!(lines.contains(&want), "{want}");
    }
    assert!(
        !lines.iter().any(|l| l.starts_with("rs3 ")),
        "our own hooks are not listed"
    );
}
