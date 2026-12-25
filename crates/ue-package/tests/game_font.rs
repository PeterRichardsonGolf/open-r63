//! Reads the caps font and the menu art of your local game install.
//! See CONTRIBUTING.md for env vars.

use std::path::{Path, PathBuf};
use ue_package::{Font, ObjRef, Package, Result, read_font, read_tga};

/// `None` means "skip": only when RS3_SKIP_GAME_TESTS=1. A missing dir otherwise panics.
fn game_dir() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game"));
    assert!(
        dir.is_dir(),
        "game files not found: set RS3_GAME_DIR or RS3_SKIP_GAME_TESTS=1"
    );
    Some(dir)
}

/// Package, font, line height, width of SETTINGS without tracking.
const STRIKES: &[(&str, &str, u32, u32)] = &[
    ("R6Font", "Rainbow6_12pt", 11, 49),
    ("R6Font", "Rainbow6_14pt", 14, 57),
    ("R6Font", "Rainbow6_15pt", 15, 61),
    ("R6Font", "Rainbow6_17pt", 16, 71),
    ("R6Font", "Rainbow6_22pt", 21, 89),
    ("R6Font", "Rainbow6_36pt", 35, 147),
    ("R6HudFonts", "Rainbow22", 21, 89),
    ("R6HudFonts", "Rainbow24", 23, 97),
    ("R6HudFonts", "Rainbow30", 29, 124),
    ("R6HudFonts", "Rainbow32", 31, 131),
    ("R6HudFonts", "Rainbow36", 35, 147),
    ("R6HudFonts", "Rainbow40", 38, 163),
    ("R6HudFonts", "Rainbow42", 41, 173),
];

/// Every caps label of the launcher.
const CAPS: &[&str] = &[
    // Tabs, titles, panel strips
    "PROFILES",
    "MODS",
    "SETTINGS",
    "NEWS",
    "PROFILE",
    "IN THIS PROFILE",
    "SECTIONS",
    "STEPS",
    "YOUR FILES",
    // Tags
    "NEEDS STEAM VERIFY",
    "VERIFY",
    "WON'T START",
    "FAILED",
    "FOLDER MISSING",
    "MISSING",
    "SAVED",
    // Buttons
    "PLAY",
    "PLAY ANYWAY",
    "PLAY AGAIN",
    "SHOW THE REPORT",
    "QUIT",
    "RETURN",
    "BACK",
    "NEXT",
    "DONE",
    "CANCEL",
    "SAVE",
    "CLEAR",
    "SHIFT",
    "SPACE",
    "DELETE",
    "SKIP",
    "REPLACE",
    "RENAME",
    "REPAIR",
    "RESTORE",
    "DELETE NOW",
    "NOT NOW",
    "TRY AGAIN",
    "CHECK AGAIN",
    "KEEP BOTH",
    "KEEP COPYING",
    "KEEP ITS PLANS",
    "OPEN FOLDER",
    "OPEN IN STEAM",
    "OPEN RELEASE PAGE",
    "OPEN RELEASES PAGE",
    "SHOW THE LOG",
    "SHOW CHANGED FILES",
    "FIND THE FOLDER",
    "USE THIS FOLDER",
    "PICK ANOTHER FOLDER",
    "CHOOSE ANOTHER FOLDER",
    "IMPORT A PACK FOLDER",
    "GO TO PROFILES",
    "MAKE MOD PROFILES",
    "MAKE 4 PROFILES",
    "PLAY MOD PROFILES NOW",
    "REMOVE PROFILE",
    // Every character a number, date, version or size can need
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 '()+,-./:?",
];

/// Labels with a character the font does not have.
const NOT_IN_FONT: &[&str] = &["SETTINGS…", "NEXT →", "◄ BACK", "WON’T START", "4 – 5"];

fn open(dir: &Path, package: &str) -> Package {
    Package::open(&dir.join(format!("textures/{package}.utx"))).unwrap()
}

/// By class and name: a folder in the package can have the font's name.
fn font(pkg: &Package, name: &str) -> Result<Font> {
    let export = (0..pkg.exports.len())
        .map(ObjRef::Export)
        .position(|o| pkg.class_name(o) == "Font" && pkg.object_name(o) == name)
        .unwrap_or_else(|| panic!("no font {name}"));
    read_font(pkg, export)
}

#[test]
fn game_font_renders_every_caps_label() {
    let Some(dir) = game_dir() else { return };
    for &(package, name, line_height, settings) in STRIKES {
        let f = font(&open(&dir, package), name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(f.line_height, line_height, "{name}");
        assert_eq!(f.render("SETTINGS", 0, 1).unwrap().w, settings, "{name}");
        assert_eq!(f.render("SETTINGS", 1, 2).unwrap().w, settings * 2 + 7);
        for text in CAPS {
            let p = f
                .render(text, 1, 1)
                .unwrap_or_else(|| panic!("{name}: no picture of {text:?}"));
            assert_eq!(p.h, line_height, "{name} {text:?}");
            // Solid strokes on a clear ground: a wrong page or box would give neither.
            let alpha = || p.px.iter().skip(3).step_by(4);
            assert!(alpha().any(|&a| a > 200), "{name} {text:?} has no ink");
            assert!(alpha().any(|&a| a == 0), "{name} {text:?} has no ground");
        }
        for text in NOT_IN_FONT {
            assert!(f.render(text, 1, 1).is_none(), "{name} {text:?}");
        }
    }
}

#[test]
fn game_fonts_without_a_page_texture_are_errors() {
    let Some(dir) = game_dir() else { return };
    let pkg = open(&dir, "R6HudFonts");
    for name in [
        "Rainbow44",
        "Rainbow46",
        "Rainbow48",
        "Rainbow50",
        "Rainbow60",
    ] {
        assert!(font(&pkg, name).is_err(), "{name}");
    }
}

#[test]
fn game_menu_art_decodes() {
    let Some(dir) = game_dir() else { return };
    // The main menu picture holds the logo band and the emblem; the others are grounds.
    for file in [
        "Main_menu_01.tga",
        "Option/Option_BG.tga",
        "CampNew/CampNew_BG.tga",
    ] {
        let t = read_tga(&std::fs::read(dir.join("backgrounds").join(file)).unwrap()).unwrap();
        assert_eq!((t.w, t.h), (640, 480), "{file}");
    }
    // The band is red in rows 45 to 83 from the top; the ground at the same height from the
    // bottom is blue.
    let menu = read_tga(&std::fs::read(dir.join("backgrounds/Main_menu_01.tga")).unwrap()).unwrap();
    let row = |y: usize| {
        let row = &menu.px[y * 640 * 4..(y + 1) * 640 * 4];
        let sum = |c: usize| {
            row.iter()
                .skip(c)
                .step_by(4)
                .map(|&v| u32::from(v))
                .sum::<u32>()
        };
        (sum(0), sum(1), sum(2))
    };
    let (r, g, b) = row(64);
    assert!(r > g && r > b, "band {r} {g} {b}");
    let (r, _, b) = row(479 - 64);
    assert!(r < b, "ground {r} {b}");
}
