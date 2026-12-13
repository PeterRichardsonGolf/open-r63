//! Media hosting. Bink video runs the game's own `binkw32.dll` translated like every other
//! game DLL, so nothing here hosts it. `eax.dll` is the one DLL still hidden: its
//! `EAXDirectSoundCreate8` is hosted by the `dsound` crate.

use std::path::Path;

use win_api::{GUEST_ROOT, Origin, Vfs};
use x86_jit::{Machine, ModuleSource};

/// The DLLs hosted instead of loaded from the game.
pub const HIDDEN: &[&str] = &["eax.dll"];

/// A module source that hides some DLLs (case-insensitive), so their imports bind to hosted
/// functions instead.
pub struct HidingSource {
    inner: Box<dyn ModuleSource>,
    hidden: Vec<String>,
}

impl HidingSource {
    pub fn new(inner: Box<dyn ModuleSource>, hidden: &[&str]) -> Self {
        Self {
            inner,
            hidden: hidden.iter().map(|h| h.to_ascii_lowercase()).collect(),
        }
    }
}

impl ModuleSource for HidingSource {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>> {
        if self.hidden.contains(&dll.to_ascii_lowercase()) {
            return None;
        }
        self.inner.bytes(dll)
    }
}

/// The DARE audio chain. The pack's `SNDDSound3DDLL_ret.dll` replaces Steam's under the same
/// name (a proxy that forwards to `R6MenuSong_DARE.dll`, then `R6DeathCam_DARE.dll`).
pub const LAYERED: &[&str] = &["snddsound3ddll_ret.dll", "r6menusong_dare.dll", "r6deathcam_dare.dll"];

/// A module source that serves the [`LAYERED`] DLLs from the overlay or a mod layer first, so a
/// mod's copy replaces the game's. Everything else, and these names when no layer or overlay
/// has one, comes from `inner` (the game's `System/`): other game DLLs stay the game's own.
pub struct LayeredSource {
    inner: Box<dyn ModuleSource>,
    vfs: Vfs,
}

impl LayeredSource {
    pub fn new(inner: Box<dyn ModuleSource>, game: &Path, layers: &[std::path::PathBuf], overlay: &Path) -> Self {
        Self { inner, vfs: Vfs::with_layers(game, layers, overlay) }
    }
}

impl ModuleSource for LayeredSource {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>> {
        if LAYERED.contains(&dll.to_ascii_lowercase().as_str())
            && let Some((path, Origin::Overlay | Origin::Layer(_))) =
                self.vfs.resolve_read_origin(&format!(r"{GUEST_ROOT}\System\{dll}"))
            && let Ok(bytes) = std::fs::read(path)
        {
            return Some(bytes);
        }
        self.inner.bytes(dll)
    }
}

/// Registers hosted media DLLs. None are left (Bink runs from the game's own DLL).
pub fn install_media_stubs(_m: &mut Machine) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;

    fn tree(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let b = std::env::temp_dir().join(format!("rs3-layered-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&b);
        let (game, layer) = (b.join("game"), b.join("layer"));
        fs::create_dir_all(game.join("System")).unwrap();
        fs::create_dir_all(layer.join("system")).unwrap();
        fs::create_dir_all(b.join("overlay")).unwrap();
        (game, layer)
    }

    fn game_source(files: &[(&str, &str)]) -> Box<dyn ModuleSource> {
        let m: HashMap<String, Vec<u8>> =
            files.iter().map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect();
        Box::new(m)
    }

    #[test]
    fn a_layer_copy_of_a_dare_chain_dll_replaces_the_games() {
        let (game, layer) = tree("chain");
        fs::write(layer.join("system/SNDDSound3DDLL_ret.dll"), "proxy").unwrap();
        fs::write(layer.join("system/R6MenuSong_DARE.dll"), "menu").unwrap();
        let overlay = game.parent().unwrap().join("overlay");
        let src = LayeredSource::new(
            game_source(&[("SNDDSound3DDLL_ret.dll", "steam"), ("r6game.dll", "game")]),
            &game,
            &[layer],
            &overlay,
        );
        assert_eq!(src.bytes("snddsound3ddll_ret.dll").unwrap(), b"proxy");
        assert_eq!(src.bytes("R6MENUSONG_DARE.dll").unwrap(), b"menu", "only in the layer");
        assert_eq!(src.bytes("r6game.dll").unwrap(), b"game");
        assert_eq!(src.bytes("r6deathcam_dare.dll"), None, "nowhere");
    }

    #[test]
    fn other_game_dlls_stay_the_games_even_with_a_layer_copy() {
        let (game, layer) = tree("other");
        fs::write(layer.join("system/R6GameService.dll"), "patched").unwrap();
        let overlay = game.parent().unwrap().join("overlay");
        let src = LayeredSource::new(game_source(&[("R6GameService.dll", "steam")]), &game, &[layer], &overlay);
        assert_eq!(src.bytes("r6gameservice.dll").unwrap(), b"steam");
    }

    #[test]
    fn the_games_copy_serves_when_no_layer_has_one() {
        let (game, layer) = tree("none");
        let overlay = game.parent().unwrap().join("overlay");
        let src = LayeredSource::new(
            game_source(&[("SNDDSound3DDLL_ret.dll", "steam")]),
            &game,
            &[layer],
            &overlay,
        );
        assert_eq!(src.bytes("snddsound3ddll_ret.dll").unwrap(), b"steam");
    }
}
