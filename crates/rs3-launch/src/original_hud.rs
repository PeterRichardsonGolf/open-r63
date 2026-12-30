//! The original HUD in a mod profile ([`ModProfile::original_hud`]): the HUD pictures come from the
//! player's own game folder, also when the mod brings others. That is one file, [`FILE`]. Fonts,
//! crosshairs and menus stay the mod's. Nothing is copied: the run's file lookup takes the game's
//! file ahead of the layers' (`Vfs::with_game_first`), and one in the player's overlay still wins.

use std::collections::HashSet;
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

/// What the run's file lookup takes from the game folder ahead of the layers (`Vfs::with_game_first`): the file,
/// when it is there.
pub fn game_first(original_hud: bool, game: &Path) -> HashSet<String> {
    (original_hud && find(game).is_some()).then(|| FILE.to_string()).into_iter().collect()
}

/// What a start with the original HUD on says about it. Without the game's file the lookup takes the mod's.
pub fn said_at_the_start(game: &Path) -> String {
    if !game_first(true, game).is_empty() {
        format!("original HUD: {FILE} comes from the game folder")
    } else {
        format!("original HUD: the game folder has no {FILE}, so the mod's own HUD is used")
    }
}

/// Whether the game folder still has the file that Steam ships.
pub fn game_file(game: &Path, stock: &StockList) -> GameFile {
    if !game.is_dir() {
        return GameFile::NoFolder;
    }
    let all = spellings(game).unwrap_or_default();
    let is_original = |rel: &String| proven_stock_or_player(game, rel, stock);
    if !all.is_empty() && all.iter().all(is_original) {
        GameFile::Original
    } else {
        GameFile::Changed
    }
}

/// [`FILE`] in every spelling that is below `game`. Linux can have several beside each other, such as
/// a mod's `Textures/` and Steam's `textures/`, and which one the game opens goes by how it spells the
/// name.
fn spellings(game: &Path) -> std::io::Result<Vec<String>> {
    let (dir, file) = FILE.split_once('/').unwrap_or_default();
    let named = |at: &Path, want: &str| -> std::io::Result<Vec<String>> {
        let names = std::fs::read_dir(at)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned()));
        let names: Vec<String> = names.collect::<std::io::Result<_>>()?;
        Ok(names.into_iter().filter(|n| n.eq_ignore_ascii_case(want)).collect())
    };
    let mut out = Vec::new();
    for dir in named(game, dir)? {
        let at = game.join(&dir);
        if at.is_dir() {
            let files = named(&at, file)?.into_iter().filter(|f| at.join(f).is_file());
            out.extend(files.map(|f| format!("{dir}/{f}")));
        }
    }
    Ok(out)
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
    fn the_start_says_whose_pictures_are_used() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            said_at_the_start(d.path()),
            "original HUD: the game folder has no textures/R6HUD.utx, so the mod's own HUD is used"
        );
        put(d.path(), "Textures/r6hud.utx", b"x");
        assert_eq!(said_at_the_start(d.path()), "original HUD: textures/R6HUD.utx comes from the game folder");
    }

    /// Without the game's file the mod's is found, as the start says.
    #[test]
    fn the_game_goes_first_only_when_it_has_the_file() {
        let d = tempfile::tempdir().unwrap();
        let [game, layer, overlay] = ["game", "layer", "overlay"].map(|n| d.path().join(n));
        put(&layer, "Textures/R6HUD.utx", b"mod");
        put(&game, "Textures/Other.utx", b"x");
        std::fs::create_dir(&overlay).unwrap();
        let read = || {
            let first = game_first(true, &game);
            let vfs = Vfs::with_layers(&game, std::slice::from_ref(&layer), &overlay).with_game_first(first.clone());
            (first.len(), std::fs::read(vfs.resolve_read(&format!("{GUEST_ROOT}/{FILE}")).unwrap()).unwrap())
        };
        assert_eq!(read(), (0, b"mod".to_vec()));
        put(&game, "Textures/r6hud.utx", b"game");
        assert_eq!(read(), (1, b"game".to_vec()));
        assert!(game_first(false, &game).is_empty());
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

    /// A mod that was copied into the folder, then Steam's Verify. The game asks for `Textures/`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_changed_file_in_another_spelling_beside_the_original_counts() {
        let d = tempfile::tempdir().unwrap();
        let (hud, other) = (package(7, 28, 412, 900), package(8, 28, 412, 900));
        put(d.path(), "stock/textures/R6HUD.utx", &hud);
        let stock = StockList::parse(&StockList::generate(&d.path().join("stock")).unwrap()).unwrap();
        for (i, second) in ["Textures/R6HUD.utx", "textures/r6hud.utx", "TEXTURES/R6Hud.UTX"].iter().enumerate() {
            for (bytes, want) in [(&hud, GameFile::Original), (&other, GameFile::Changed)] {
                let game = d.path().join(format!("{i}-{want:?}"));
                put(&game, FILE, &hud);
                put(&game, second, bytes);
                assert_eq!(game_file(&game, &stock), want, "{second}");
            }
        }
    }

    /// The list that is built in has it, as a package with an id.
    #[test]
    fn the_stock_list_knows_the_file() {
        let list = StockList::load_builtin();
        let e = list.get(FILE).unwrap();
        assert!(e.guid.is_some() && !e.localised && !e.player_written);
    }
}
