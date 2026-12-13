//! The runner refuses an overlay that would put guest writes inside the game directory.

mod common;

use win_api::ProcessConfig;

fn run_with(game: &std::path::Path, overlay: &std::path::Path) -> String {
    let (_, r) = win_api::run::run_program(ProcessConfig::new(game, overlay));
    r.expect_err("must refuse").to_string()
}

#[test]
fn overlay_inside_game_dir_is_refused() {
    let d = common::dirs();
    let before = common::snapshot(&d.game);
    let inside = d.game.join("System/.run/overlay");
    let e = run_with(&d.game, &inside);
    assert!(e.contains("overlay"), "{e}");
    assert!(
        !d.game.join("System/.run").exists(),
        "nothing created inside game/"
    );
    // Through `..` and a relative spelling too.
    let sneaky = d.overlay.join("../game/System/x");
    assert!(run_with(&d.game, &sneaky).contains("overlay"));
    assert_eq!(common::snapshot(&d.game), before);
}

#[test]
fn game_dir_inside_overlay_is_refused() {
    let d = common::dirs();
    let e = run_with(&d.game, &d.root);
    assert!(e.contains("overlay"), "{e}");
}

#[test]
fn separate_overlay_passes_the_check() {
    let d = common::dirs();
    // No UCC.exe in the fake game dir: the run fails later, not on the overlay check.
    let e = run_with(&d.game, &d.overlay);
    assert!(!e.contains("overlay"), "{e}");
    assert!(e.contains("not found"), "{e}");
}
