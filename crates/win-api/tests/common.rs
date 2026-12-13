//! Shared helpers: a fake game dir + overlay in a fresh temp directory.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use guest_mem::GuestMemory;
use win_api::ProcessConfig;
use x86_jit::Machine;

pub struct Dirs {
    pub root: PathBuf,
    pub game: PathBuf,
    pub overlay: PathBuf,
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `game/` holds `System/Core.u`, `System/RavenShield.ini` and `Maps/m01.rsm`.
pub fn dirs() -> Dirs {
    static N: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "rs3-winapi-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let game = root.join("game");
    let overlay = root.join("overlay");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::create_dir_all(game.join("Maps")).unwrap();
    std::fs::create_dir_all(&overlay).unwrap();
    std::fs::write(game.join("System/Core.u"), b"core").unwrap();
    std::fs::write(game.join("System/RavenShield.ini"), b"[Engine]\n").unwrap();
    std::fs::write(game.join("Maps/m01.rsm"), b"map").unwrap();
    Dirs {
        root,
        game,
        overlay,
    }
}

pub fn machine(d: &Dirs) -> Machine {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    win_api::install(&mut m, ProcessConfig::new(&d.game, &d.overlay));
    m
}

/// Like [`machine`] with read-only mod `layers` between the game and the overlay.
pub fn machine_with_layers(d: &Dirs, layers: Vec<PathBuf>) -> Machine {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    let mut pc = ProcessConfig::new(&d.game, &d.overlay);
    pc.layers = layers;
    win_api::install(&mut m, pc);
    m
}

/// Every file under `dir` with its contents, sorted, for before/after comparisons.
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}
