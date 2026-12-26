//! The original HUD in a mod profile ([`ModProfile::original_hud`]): the HUD pictures come from the
//! player's own game folder, also when the mod brings others. That is one file, [`FILE`]. Fonts,
//! crosshairs and menus stay the mod's. Nothing is copied: the run's file lookup takes the game's
//! file ahead of the layers' (`Vfs::with_game_first`), and one in the player's overlay still wins.

use std::path::Path;

use win_api::{GUEST_ROOT, Vfs};

use crate::modprofile::ModProfile;
use crate::setup::check::proven_stock_or_player;
use crate::setup::stocklist::StockList;

/// The package with the HUD's pictures, below the game folder.
pub const FILE: &str = "textures/R6HUD.utx";

/// What the game folder has there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GameFile {
    #[default]
    Original,
    /// Another one, or none.
    Changed,
    /// The game folder itself is not there.
    NoFolder,
}

/// The file as the game finds it below `root`: folders and names in any case.
fn find(root: &Path) -> Option<std::path::PathBuf> {
    let found = Vfs::new(root, root).resolve_read(&format!("{GUEST_ROOT}/{FILE}"));
    found.filter(|p| p.is_file())
}

/// Whether a layer of the profile has HUD pictures of its own.
pub fn mod_has_own(data: &Path, p: &ModProfile) -> bool {
    let mods = data.join("mods");
    p.layers.iter().any(|l| find(&mods.join(l)).is_some())
}

/// Whether the game folder still has the file that Steam ships.
pub fn game_file(game: &Path, stock: &StockList) -> GameFile {
    if !game.is_dir() {
        return GameFile::NoFolder;
    }
    let found = find(game);
    let rel = found.as_deref().and_then(|p| p.strip_prefix(game).ok());
    match rel {
        Some(rel) if proven_stock_or_player(game, &rel.to_string_lossy(), stock) => {
            GameFile::Original
        }
        _ => GameFile::Changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::check::tests::package;

    fn put(root: &Path, rel: &str, bytes: &[u8]) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    #[test]
    fn a_layer_with_the_file_is_found_in_any_case() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        put(data, "mods/fonts/textures/R6HudFonts.utx", b"x");
        put(data, "mods/lower/textures/r6hud.utx", b"x");
        put(data, "mods/upper/TEXTURES/R6HUD.UTX", b"x");
        std::fs::create_dir_all(data.join("mods/folder/textures/R6HUD.utx")).unwrap();
        // The game does not read it there.
        put(data, "mods/elsewhere/Mods/X/textures/R6HUD.utx", b"x");
        let has = |layers: &[&str]| {
            let layers = layers.iter().map(|l| l.to_string()).collect();
            mod_has_own(data, &ModProfile { layers, ..ModProfile::vanilla() })
        };
        for with in [&["lower"][..], &["upper"], &["lower", "fonts"], &["fonts", "upper"]] {
            assert!(has(with), "{with:?}");
        }
        for without in [&[][..], &["fonts"], &["folder"], &["elsewhere"], &["not-there"]] {
            assert!(!has(without), "{without:?}");
        }
    }

    #[test]
    fn the_games_file_is_compared_with_the_stock_list() {
        let d = tempfile::tempdir().unwrap();
        let hud = package(7, 28, 412, 900);
        put(d.path(), "stock/textures/R6HUD.utx", &hud);
        let stock = StockList::parse(&StockList::generate(&d.path().join("stock")).unwrap()).unwrap();
        let look = |game: &str| game_file(&d.path().join(game), &stock);
        assert_eq!(look("stock"), GameFile::Original);
        put(d.path(), "other-case/Textures/r6hud.UTX", &hud);
        assert_eq!(look("other-case"), GameFile::Original);
        for (game, bytes) in [
            ("other-id", package(8, 28, 412, 900)),
            ("other-size", package(7, 28, 412, 901)),
            ("no-package", vec![0; hud.len()]),
        ] {
            put(d.path(), &format!("{game}/textures/R6HUD.utx"), &bytes);
            assert_eq!(look(game), GameFile::Changed, "{game}");
        }
        put(d.path(), "without/textures/Other.utx", &hud);
        assert_eq!(look("without"), GameFile::Changed);
        assert_eq!(look("not-there"), GameFile::NoFolder);
    }

    /// The list that is built in has it, as a package with an id.
    #[test]
    fn the_stock_list_knows_the_file() {
        let list = StockList::load_builtin();
        let e = list.get(FILE).unwrap();
        assert!(e.guid.is_some() && !e.localised && !e.player_written);
    }
}
