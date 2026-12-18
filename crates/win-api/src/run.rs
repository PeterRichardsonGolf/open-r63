//! Runs a game executable translated: the exe and its DLLs from the game's `System/`
//! directory, the hosted OS layer around them.

use std::path::{Component, Path, PathBuf};

use guest_mem::GuestMemory;
use x86_jit::{DirSource, ExecError, Machine};

use crate::ProcessConfig;

/// Executables that must not be run: `RavenShield.exe` is wrapped by SteamStub DRM.
const REFUSED: &[&str] = &["ravenshield.exe"];

/// The `System/` directory of a game install (on-disk case).
pub fn system_dir(game_dir: &Path) -> PathBuf {
    std::fs::read_dir(game_dir)
        .ok()
        .and_then(|rd| {
            rd.flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("system")
                })
                .map(|e| e.path())
        })
        .unwrap_or_else(|| game_dir.join("System"))
}

/// Loads `cfg.exe_path`'s file from the game's `System/` directory and runs its entry point
/// (the CRT's `mainCRTStartup`) until it returns or calls `ExitProcess`. Returns the machine
/// (for output and telemetry) and the exit code.
pub fn run_program(cfg: ProcessConfig) -> (Machine, Result<u32, ExecError>) {
    let mut m = Machine::new(GuestMemory::new().expect("reserve guest address space"))
        .expect("create machine");
    let r = start(&mut m, cfg);
    (m, r)
}

/// `p` made absolute, `.`/`..` resolved lexically, and its longest existing prefix
/// canonicalised (symlinks resolved) without creating anything.
fn resolve(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut clean = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            c => clean.push(c),
        }
    }
    let mut existing = clean.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => break,
        }
    }
    let mut out = existing
        .canonicalize()
        .unwrap_or_else(|_| existing.to_path_buf());
    out.extend(rest.iter().rev());
    out
}

/// Refuses an overlay inside the game directory (guest writes would land in `game/`) or a
/// game directory inside the overlay.
pub fn check_overlay(game_dir: &Path, overlay_dir: &Path) -> Result<(), String> {
    let (game, overlay) = (resolve(game_dir), resolve(overlay_dir));
    if overlay.starts_with(&game) {
        return Err(format!(
            "overlay {} is inside the game directory {}: guest writes would modify the game",
            overlay.display(),
            game.display()
        ));
    }
    if game.starts_with(&overlay) {
        return Err(format!(
            "game directory {} is inside the overlay {}",
            game.display(),
            overlay.display()
        ));
    }
    Ok(())
}

fn start(m: &mut Machine, cfg: ProcessConfig) -> Result<u32, ExecError> {
    check_overlay(&cfg.game_dir, &cfg.overlay_dir).map_err(ExecError::Host)?;
    std::fs::create_dir_all(&cfg.overlay_dir)
        .map_err(|e| ExecError::Host(format!("overlay {}: {e}", cfg.overlay_dir.display())))?;
    let exe = cfg
        .exe_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&cfg.exe_path)
        .to_owned();
    if REFUSED.iter().any(|r| r.eq_ignore_ascii_case(&exe)) {
        return Err(ExecError::Host(format!(
            "{exe} is wrapped by SteamStub DRM and is not run; use UCC.exe"
        )));
    }
    let system = system_dir(&cfg.game_dir);
    let source = HidingDirSource {
        inner: DirSource::new(&system),
        vfs: crate::Vfs::new(&cfg.game_dir, &cfg.overlay_dir).with_hidden_game(cfg.hidden_game_paths.clone()),
    };
    let bytes = x86_jit::ModuleSource::bytes(&source, &exe)
        .ok_or_else(|| ExecError::Host(format!("{exe} not found in {}", system.display())))?;
    crate::install(m, cfg);
    m.set_module_source(Box::new(source));
    let base = m.load_module(&exe, &bytes)?;
    let entry = m
        .module(base)
        .and_then(|i| i.entry)
        .ok_or_else(|| ExecError::Host(format!("{exe} has no entry point")))?;
    // RS3_BLOCK_BUDGET caps the blocks run (debugging hangs); unlimited by default.
    let budget = std::env::var("RS3_BLOCK_BUDGET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(u64::MAX);
    m.set_budget(budget);
    match m.call(entry, &[]) {
        Ok(code) | Err(ExecError::Exit(code)) => Ok(code),
        Err(e) => Err(e),
    }
}

/// The game's `System/` DLLs, except those the hidden game paths hide (see
/// [`crate::Vfs::with_hidden_game`]).
struct HidingDirSource {
    inner: DirSource,
    vfs: crate::Vfs,
}

impl x86_jit::ModuleSource for HidingDirSource {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>> {
        if self.vfs.hides_game_in("system", dll) {
            return None;
        }
        x86_jit::ModuleSource::bytes(&self.inner, dll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x86_jit::ModuleSource;

    #[test]
    fn a_hidden_system_dll_is_not_served() {
        let b = std::env::temp_dir().join(format!("rs3-run-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(b.join("game/System")).unwrap();
        std::fs::write(b.join("game/System/winmm.dll"), b"proxy").unwrap();
        std::fs::write(b.join("game/System/Core.dll"), b"core").unwrap();
        let hidden = ["system/winmm.dll".to_string()].into_iter().collect();
        let source = HidingDirSource {
            inner: DirSource::new(b.join("game/System")),
            vfs: crate::Vfs::new(b.join("game"), b.join("overlay")).with_hidden_game(hidden),
        };
        assert_eq!(source.bytes("WINMM.dll"), None);
        assert_eq!(source.bytes("Core.dll"), Some(b"core".to_vec()));
        let _ = std::fs::remove_dir_all(&b);
    }
}
