//! The game's own "look for update" (Options, and the setting `AutoPatchDownload`) starts Ubisoft's old
//! update program, which no longer has a server. No program is started, and the
//! game goes on. Game-gated.

use std::path::{Path, PathBuf};

use rs3_launch::{Backend, PlayConfig, RendererKind, Script, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    let off = std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1")
        || std::env::var_os("RS3_SKIP_GPU_TESTS").is_some()
        || !d3d8::gpu_available();
    let game = std::env::var_os("RS3_GAME_DIR").map(PathBuf::from);
    (!off).then(|| game.unwrap_or_else(|| root().join("game")))
}

/// The pictures of `script` by name, with `AutoPatchDownload` set to `auto`.
fn run(game: &Path, name: &str, auto: bool, script: &str) -> Vec<(String, d3d8::Image)> {
    let overlay = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&overlay);
    let user = std::fs::read(game.join("system/DefUser.ini")).unwrap();
    let user = String::from_utf8_lossy(&user).into_owned();
    assert!(user.contains("AutoPatchDownload=False"));
    std::fs::create_dir_all(overlay.join("Save/Profiles")).unwrap();
    let user = user.replace("AutoPatchDownload=False", &format!("AutoPatchDownload={}", if auto { "True" } else { "False" }));
    std::fs::write(overlay.join("Save/Profiles/user.ini"), user).unwrap();

    let script = Script::parse(script).unwrap();
    let mut cfg = PlayConfig::new(game, &overlay);
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.settings.fps_limit = 60;
    cfg.max_frames = Some(script.last_frame() + 5);
    cfg.add_script(&script);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{name}: {:?}", out.exit);
    let named = |(frame, img)| {
        let name = script.shots.iter().find(|s| s.0 == frame).unwrap().1.clone();
        rs3_launch::save_png(&overlay.join(format!("{name}.png")), &img).unwrap();
        (name, img)
    };
    out.screenshots.into_iter().map(named).collect()
}

/// The pointer goes to the first corner before, by way of the last, as the game moves its own.
fn click(frame: u64, x: u32, y: u32) -> String {
    format!("{frame} move 9000 9000\n{} move 0 0\n{} click {x} {y}\n", frame + 5, frame + 10)
}

/// How many pixels differ in `w` x `h` at `(x, y)`.
fn changed(a: &d3d8::Image, b: &d3d8::Image, (x, y, w, h): (u32, u32, u32, u32)) -> usize {
    (y..y + h)
        .flat_map(|y| (x..x + w).map(move |x| ((y * a.w + x) * 4) as usize))
        .filter(|&i| (0..3).any(|c| a.rgba[i + c].abs_diff(b.rgba[i + c]) > 24))
        .count()
}

#[test]
fn looking_for_an_update_starts_nothing_and_the_game_goes_on() {
    let Some(game) = game() else { return };
    let script = [
        &click(420, 550, 323), // OPTIONS
        &click(520, 60, 258),  // the page of the update service
        "600 shot page\n",
        &click(620, 260, 140), // its button
        "800 shot told\n",
        &click(820, 260, 140), // and once more
        "1000 shot again\n1010 quit\n",
    ]
    .concat();
    let shots = run(&game, "look-for-update", false, &script);
    assert_eq!(shots.len(), 3);
    // The button is lit under the pointer, so the click was on it. (The page says NOT CONNECTED, as before.)
    for told in &shots[1..] {
        let n = changed(&shots[0].1, &told.1, (205, 134, 135, 13));
        assert!(n > 100, "{}: the button is lit: {n}", told.0);
    }
}

#[test]
fn the_setting_that_looks_for_updates_at_the_start_does_no_harm() {
    let Some(game) = game() else { return };
    let shots = run(&game, "look-for-update-start", true, "400 shot menu\n800 shot later\n810 quit\n");
    assert_eq!(shots.len(), 2);
}
