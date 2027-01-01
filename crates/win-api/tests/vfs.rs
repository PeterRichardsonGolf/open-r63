//! VFS: guest Windows paths onto `game/` (read) and the overlay (all writes).

mod common;

use win_api::{Origin, Vfs, Win32Error};

#[test]
fn vfs_case_and_separators() {
    let d = common::dirs();
    let vfs = Vfs::new(&d.game, &d.overlay);
    let want = d.game.join("System/Core.u");
    for p in [
        r"C:\RS3\System\Core.u",
        "C:/rs3/SYSTEM/Core.u",
        r"c:\Rs3\system\core.U",
        r"..\System\core.U",
        r"\RS3\System\Core.u",
        r"Core.u",
        r".\Core.u",
        r"C:\RS3\Maps\..\System\Core.u",
        r"C:\RS3\System\\Core.u",
    ] {
        assert_eq!(vfs.resolve_read(p).map(common::on_disk), Some(common::on_disk(want.clone())), "{p}");
    }
    assert_eq!(vfs.resolve_read(r"C:\RS3\System\Nope.u"), None);
    assert_eq!(vfs.resolve_read(r"D:\RS3\System\Core.u"), None);
    assert_eq!(vfs.resolve_read(r"C:\Windows\win.ini"), None);
}

#[test]
fn dotdot_cannot_escape_the_root() {
    let d = common::dirs();
    std::fs::write(d.root.join("secret.txt"), b"x").unwrap();
    let vfs = Vfs::new(&d.game, &d.overlay);
    assert_eq!(vfs.resolve_read(r"..\..\..\..\secret.txt"), None);
    assert_eq!(vfs.resolve_read(r"C:\RS3\..\..\secret.txt"), None);
    assert!(vfs.resolve_write(r"..\..\..\secret.txt").is_err());
}

#[test]
fn relative_to_cwd() {
    let d = common::dirs();
    let mut vfs = Vfs::new(&d.game, &d.overlay);
    assert_eq!(vfs.cwd(), r"C:\RS3\System");
    vfs.set_cwd(r"..\maps").unwrap();
    assert_eq!(common::spelled(&vfs.cwd()), common::spelled(r"C:\RS3\Maps"), "cwd takes the on-disk case");
    assert_eq!(
        vfs.resolve_read("M01.RSM").map(common::on_disk),
        Some(common::on_disk(d.game.join("Maps/m01.rsm")))
    );
    assert_eq!(
        vfs.set_cwd(r"C:\RS3\Missing"),
        Err(Win32Error::PATH_NOT_FOUND)
    );
    assert_eq!(common::spelled(&vfs.cwd()), common::spelled(r"C:\RS3\Maps"));
}

#[test]
fn writes_never_touch_game_dir() {
    let d = common::dirs();
    let before = common::snapshot(&d.game);
    let vfs = Vfs::new(&d.game, &d.overlay);

    // Existing game file: the overlay gets a copy, the write lands there.
    let ini = vfs.resolve_write(r"c:\rs3\system\ravenshield.INI").unwrap();
    assert!(ini.starts_with(&d.overlay), "{}", ini.display());
    assert_eq!(std::fs::read(&ini).unwrap(), b"[Engine]\n", "copy-on-write");
    std::fs::write(&ini, b"changed").unwrap();
    assert_eq!(
        vfs.resolve_read(r"\RS3\System\RavenShield.ini").map(common::on_disk),
        Some(common::on_disk(ini.clone()))
    );

    // New file in an existing game dir.
    let log = vfs.resolve_write(r"C:\RS3\System\UCC.log").unwrap();
    assert!(log.starts_with(&d.overlay));
    std::fs::write(&log, b"log").unwrap();

    // Missing parent directory.
    assert_eq!(
        vfs.resolve_write(r"C:\RS3\NoDir\x.txt"),
        Err(Win32Error::PATH_NOT_FOUND)
    );
    // Outside the install.
    assert_eq!(
        vfs.resolve_write(r"C:\Windows\x.ini"),
        Err(Win32Error::PATH_NOT_FOUND)
    );
    assert_eq!(common::snapshot(&d.game), before);
}

fn put(root: &std::path::Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

#[test]
fn a_layer_shadows_the_game_and_the_overlay_shadows_the_layer() {
    let d = common::dirs();
    let (l0, l1) = (d.root.join("layer0"), d.root.join("layer1"));
    put(&d.game, "System/a.ini", "g");
    put(&l0, "System/a.ini", "l0");
    put(&l1, "System/a.ini", "l1");
    let vfs = Vfs::with_layers(&d.game, &[l0.clone(), l1.clone()], &d.overlay);
    assert_eq!(vfs.layers(), [l0, l1.clone()]);
    assert_eq!(
        vfs.resolve_read_origin(r"C:\RS3\System\a.ini"),
        Some((l1.join("System/a.ini"), Origin::Layer(1)))
    );
    let w = vfs.resolve_write(r"C:\RS3\System\a.ini").unwrap();
    std::fs::write(&w, "o").unwrap();
    assert_eq!(
        vfs.resolve_read_origin(r"C:\RS3\System\a.ini"),
        Some((d.overlay.join("System/a.ini"), Origin::Overlay))
    );
}

#[test]
fn a_directory_spelled_differently_in_two_trees_is_one_directory() {
    let d = common::dirs();
    let l = d.root.join("layer");
    put(&d.game, "Textures/t1.utx", "1");
    put(&l, "textures/t2.utx", "2");
    let vfs = Vfs::with_layers(&d.game, std::slice::from_ref(&l), &d.overlay);
    assert_eq!(
        vfs.resolve_read(r"C:\RS3\TEXTURES\T1.UTX").map(common::on_disk),
        Some(common::on_disk(d.game.join("Textures/t1.utx")))
    );
    assert_eq!(
        vfs.resolve_read(r"C:\RS3\TEXTURES\T2.UTX").map(common::on_disk),
        Some(common::on_disk(l.join("textures/t2.utx")))
    );
    let mut names: Vec<String> = vfs
        .read_dir(r"C:\RS3\Textures")
        .unwrap()
        .iter()
        .map(|e| e.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["t1.utx", "t2.utx"]);
}

#[test]
fn a_layer_file_cannot_be_deleted() {
    let d = common::dirs();
    let l = d.root.join("layer");
    put(&l, "System/only.ini", "l");
    let vfs = Vfs::with_layers(&d.game, std::slice::from_ref(&l), &d.overlay);
    assert_eq!(
        vfs.delete_file(r"C:\RS3\System\only.ini"),
        Err(Win32Error::ACCESS_DENIED)
    );
    assert!(l.join("System/only.ini").exists());
}

#[test]
fn writing_a_layer_file_copies_it_to_the_overlay() {
    let d = common::dirs();
    let l = d.root.join("layer");
    put(&l, "System/only.ini", "layer body");
    let vfs = Vfs::with_layers(&d.game, std::slice::from_ref(&l), &d.overlay);
    let w = vfs.resolve_write(r"C:\RS3\System\only.ini").unwrap();
    assert!(w.starts_with(&d.overlay), "{}", w.display());
    assert_eq!(std::fs::read_to_string(&w).unwrap(), "layer body");
    std::fs::write(&w, "changed").unwrap();
    assert_eq!(
        std::fs::read_to_string(l.join("System/only.ini")).unwrap(),
        "layer body"
    );
}

/// Per-call cost of resolving real game paths through two layers.
/// `cargo test -p win-api --release --test vfs -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_resolve_with_two_layers() {
    let d = common::dirs();
    let game = std::path::PathBuf::from(std::env::var("RS3_GAME_DIR").unwrap_or("game".into()));
    let n_layers: usize = std::env::var("RS3_BENCH_LAYERS").map_or(2, |v| v.parse().unwrap());
    let layers: Vec<_> = (0..n_layers).map(|i| d.root.join(format!("l{i}"))).collect();
    for l in &layers {
        put(l, "System/x.ini", "1");
        put(l, "Textures/y.utx", "2");
    }
    let mut paths = Vec::new();
    for dir in ["System", "Textures"] {
        for e in std::fs::read_dir(game.join(dir.to_lowercase()))
            .into_iter()
            .flatten()
            .flatten()
        {
            paths.push(format!(
                r"C:\RS3\{dir}\{}",
                e.file_name().to_string_lossy().to_uppercase()
            ));
        }
    }
    paths.truncate(2000);
    assert!(!paths.is_empty(), "no files under RS3_GAME_DIR");
    let vfs = Vfs::with_layers(&game, &layers, &d.overlay);
    for _ in 0..2 {
        let t = std::time::Instant::now();
        let n = paths
            .iter()
            .filter(|p| vfs.resolve_read(p).is_some())
            .count();
        let el = t.elapsed();
        println!(
            "{} paths, {n} found, {:?}/call",
            paths.len(),
            el / paths.len() as u32
        );
    }
}
