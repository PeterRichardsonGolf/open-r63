//! Menu mode end to end, headless: a scripted pad (`PlayConfig::pad_script`) in the real menus.
//! Game-gated (skipped with `RS3_SKIP_GAME_TESTS=1`).

use std::path::PathBuf;

use rs3_launch::{Backend, PlayConfig, RendererKind, play};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> Option<PathBuf> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let g = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("game"));
    g.join("system").is_dir().then_some(g)
}

fn events(dir: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The pad's script: click Custom Mission with A, scroll with the left stick, Escape with B,
/// Enter with X, and push every control the game layout would turn into gameplay keys.
const PAD: &str = "\
110 btn a down
114 btn a up
130 stick l 0 -1
170 stick l 0 0
175 stick l 1 0
185 stick l 0 0
190 btn l3 down
195 btn l3 up
200 btn up down
203 btn up up
210 btn lb down
213 btn lb up
250 btn b down
253 btn b up
270 btn x down
273 btn x up
300 stick r 1 0
330 stick r 0 0
340 btn y down
345 btn y up
350 btn lpad down
355 btn lpad up
";

#[test]
fn the_pad_drives_the_real_menus_and_no_gameplay_key_leaks() {
    let Some(game) = game() else { return };
    let base = root().join(".run/tests/menu-pad");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("pad.txt"), PAD).unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Null;
    cfg.audio = false;
    cfg.max_frames = Some(420);
    cfg.data_dir = Some(base.join("data"));
    cfg.pad_script = Some(base.join("pad.txt"));
    // The cursor goes over CUSTOM MISSION by the host (the pad's A is the click).
    cfg.add_script(&rs3_launch::Script::parse("100 move 540 218\n").unwrap());
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    let dir = out.session.expect("a session");
    let ev = events(&dir);
    let kinds = |k: &str| ev.iter().filter(|e| e["kind"] == k).collect::<Vec<_>>();
    assert!(kinds("menu_mode").iter().any(|e| e["on"] == true), "the main menu raised the flag: {ev:?}");
    assert!(kinds("menu_latch").iter().any(|e| e["on"] == true), "the pad entered menu mode: {ev:?}");
    let rec = std::fs::read_to_string(dir.join("input.txt")).unwrap();
    let lines: Vec<&str> = rec.lines().collect();
    let has = |needle: &str| lines.iter().any(|l| l.contains(needle));
    // A clicked, the stick scrolled, B was Escape, X was Enter, the right stick moved the cursor.
    assert!(has(" button 0 down"), "A is a left click: {rec}");
    assert!(has(" wheel 120"), "the left stick scrolls: {rec}");
    assert!(has(" key 0x1b down"), "B is Escape: {rec}");
    assert!(has(" key 0x0d down"), "X is Enter: {rec}");
    assert!(has(" key 0x26 down"), "D-pad up is the Up arrow: {rec}");
    assert!(has(" key 0x21 down"), "LB is Page Up: {rec}");
    assert!(has(" button 1 down"), "Y is a right click: {rec}");
    assert!(lines.iter().filter(|l| l.contains(" delta ")).count() > 5, "the right stick moves the cursor");
    // And nothing from the game's layout: no Space (A), WASD (left stick), Shift, Ctrl, no Run
    // right click from L3 (the only right clicks are the two on Y and the left pad click).
    for (name, vk) in [("Space", "0x20"), ("W", "0x57"), ("A", "0x41"), ("S", "0x53"), ("D", "0x44"), ("Shift", "0x10"), ("Ctrl", "0x11")] {
        assert!(!lines.iter().any(|l| l.contains(&format!(" key {vk} "))), "{name} leaked into the menu: {rec}");
    }
    let rights = lines.iter().filter(|l| l.contains(" button 1 down")).count();
    assert_eq!(rights, 2, "right clicks: Y and the left pad click only: {rec}");
}

fn gpu() -> bool {
    std::env::var_os("RS3_SKIP_GPU_TESTS").is_none() && d3d8::gpu_available()
}

/// Fraction of pixels that differ by more than 30 in some channel.
fn changed(a: &d3d8::Image, b: &d3d8::Image) -> f64 {
    let n = a.rgba.len() / 4;
    let c = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 30))
        .count();
    c as f64 / n as f64
}

/// A scripted-pad run with GPU shots; the shots are also saved as PNGs under `base/shots` for a
/// human to look at.
fn shots_run(name: &str, frames: u64, host: &str, pad: &str, shots: &[u64]) -> Option<(rs3_launch::PlayOutcome, PathBuf)> {
    let game = game()?;
    if !gpu() {
        return None;
    }
    let base = root().join(".run/tests").join(name);
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("shots")).unwrap();
    std::fs::write(base.join("pad.txt"), pad).unwrap();
    let mut cfg = PlayConfig::new(&game, base.join("overlay"));
    cfg.backend = Backend::Headless(640, 480);
    cfg.renderer = RendererKind::Wgpu;
    cfg.audio = false;
    cfg.max_frames = Some(frames);
    cfg.data_dir = Some(base.join("data"));
    cfg.pad_script = Some(base.join("pad.txt"));
    cfg.add_script(&rs3_launch::Script::parse(host).unwrap());
    cfg.screenshot_frames.extend(shots);
    let out = play(cfg);
    assert!(out.exit.is_ok(), "{:?}", out.exit);
    for (f, img) in &out.screenshots {
        rs3_launch::save_png(&base.join(format!("shots/{f:05}.png")), img).unwrap();
    }
    Some((out, base))
}

fn shot(o: &rs3_launch::PlayOutcome, f: u64) -> d3d8::Image {
    o.screenshots.iter().find(|(n, _)| *n == f).unwrap_or_else(|| panic!("no shot at {f}")).1.clone()
}

/// Custom Mission with the pad alone (after the host puts the cursor on each target): A opens
/// the screen, A clicks the map list, the D-pad sends the arrow keys, B (Escape) drops the list's focus and a second B goes back
/// (the list box handles the first Escape itself). On a
/// stock install every map but the first is locked, so the arrows show no highlight move here:
/// the test checks the keys arrive and the screens change, not a selection.
#[test]
fn custom_mission_list_with_a_dpad_and_b() {
    let host = "100 move 540 218\n190 move 235 108\n";
    let pad = "\
110 btn a down
114 btn a up
200 btn a down
204 btn a up
230 btn down down
233 btn down up
260 btn down down
263 btn down up
350 btn b down
353 btn b up
370 btn b down
373 btn b up
";
    let Some((out, base)) = shots_run("menu-pad-custom", 430, host, pad, &[90, 180, 290, 410]) else { return };
    let (main, custom, moved, back) = (shot(&out, 90), shot(&out, 180), shot(&out, 290), shot(&out, 410));
    assert!(changed(&main, &custom) > 0.3, "A on CUSTOM MISSION opened it");
    assert!(changed(&moved, &custom) < 0.01, "still the same screen after the arrows");
    assert!(changed(&back, &moved) > 0.3, "B went back");
    // (The main menu picks a random backdrop, so it is not compared with the first shot.)
    let rec = std::fs::read_to_string(out.session.unwrap().join("input.txt")).unwrap();
    assert!(!rec.contains(" key 0x20 "), "no Space: {rec}");
    assert_eq!(rec.lines().filter(|l| l.contains(" key 0x28 down")).count(), 2, "two Down arrows: {rec}");
    eprintln!("shots in {}", base.join("shots").display());
}

/// In a Training lesson: Start opens the ESC menu (the game raises its menu flag, the pad
/// switches to menu mode), Start closes it again.
#[test]
fn start_opens_and_closes_the_esc_menu() {
    let host = include_str!("scripts/training.txt")
        .lines()
        .filter(|l| {
            let f: u64 = l.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
            !l.trim_start().starts_with('#') && f < 1210
        })
        .collect::<Vec<_>>()
        .join("\n");
    let pad = "\
1250 btn start down
1254 btn start up
1350 btn start down
1354 btn start up
";
    let Some((out, base)) = shots_run("menu-pad-esc", 1480, &format!("{host}\n"), pad, &[1200, 1320, 1440]) else { return };
    let (spawn, esc, resumed) = (shot(&out, 1200), shot(&out, 1320), shot(&out, 1440));
    assert!(changed(&spawn, &esc) > 0.03, "Start opened the ESC menu");
    assert!(changed(&esc, &resumed) > 0.03, "and Start closed it");
    let dir = out.session.unwrap();
    let ev = events(&dir);
    let modes: Vec<(u64, bool)> = ev
        .iter()
        .filter(|e| e["kind"] == "menu_mode")
        .map(|e| (e["frame"].as_u64().unwrap(), e["on"].as_bool().unwrap()))
        .collect();
    assert!(
        modes.iter().any(|&(f, on)| on && (1250..1262).contains(&f)),
        "menu mode on when the ESC menu opened: {modes:?}"
    );
    assert!(
        modes.iter().any(|&(f, on)| !on && (1350..1362).contains(&f)),
        "and off when it closed: {modes:?}"
    );
    let rec = std::fs::read_to_string(dir.join("input.txt")).unwrap();
    // Start is Escape in the game and in the menu alike: two presses, nothing else from the pad.
    assert_eq!(rec.lines().filter(|l| l.contains(" key 0x1b down")).count(), 2, "{rec}");
    eprintln!("shots in {}", base.join("shots").display());
}
