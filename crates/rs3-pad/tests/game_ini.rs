//! The default layout must hit the game's real default bindings. Reads `DefUser.ini` from the
//! game folder (read only). Skipped with `RS3_SKIP_GAME_TESTS=1` or when the folder is absent.

use std::collections::HashMap;
use std::path::PathBuf;

use rs3_pad::layout::Layout;

fn def_user() -> Option<String> {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        return None;
    }
    let dir = std::env::var_os("RS3_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game"));
    std::fs::read_to_string(dir.join("system/DefUser.ini")).ok()
}

/// The `[Engine.Input]` key to action table.
fn input_section(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        } else if inside
            && !line.starts_with("Aliases[")
            && let Some((k, v)) = line.split_once('=')
        {
            map.insert(k.to_ascii_lowercase(), v.to_owned());
        }
    }
    map
}

#[test]
fn default_layout_keys_are_bound_to_the_actions_it_names() {
    let Some(text) = def_user() else {
        eprintln!("skipped: no game folder");
        return;
    };
    let ini = input_section(&text);
    assert!(ini.len() > 40, "parsed the [Engine.Input] section");
    let layout = Layout::default_rs3();
    let mut checked = 0;
    // Fall in has no default key (the launcher binds one: see the test below).
    for b in layout.all().filter(|b| b.action != "RegroupOnMe") {
        let name = b.target.name();
        let got = ini.get(&name.to_ascii_lowercase());
        assert_eq!(got.map(String::as_str), Some(b.action), "{name}");
        checked += 1;
    }
    // + 3: the View shift actions (ROE, gadget one, gadget two), whose default keys the game binds.
    assert_eq!(checked, 13 + 4 + 7 + 2 + 2 + 2 + 4 + 3 + 1 + 2 + 1 + 3);
}

/// Regroup has no default key: the launcher binds `RegroupOnMe` to a key the profile leaves empty.
#[test]
fn the_regroup_key_is_free_in_the_default_profile() {
    let Some(text) = def_user() else {
        eprintln!("skipped: no game folder");
        return;
    };
    let ini = input_section(&text);
    let key = rs3_pad::layout::REGROUP_KEY.ini_name().to_ascii_lowercase();
    assert_eq!(ini.get(&key).map(String::as_str), Some(""), "key {key} is unbound");
    assert!(
        !ini.values().any(|v| v == "RegroupOnMe"),
        "no default key does Regroup"
    );
}

/// Menu-mode keys: the pad sends them only while a menu is up, so no layout button may name them
/// (the check above reads the layout's bindings against `DefUser.ini`, where they are not game
/// actions, and the profile resolver must not hand them to a gameplay action).
const MENU_ONLY: [rs3_pad::Key; 5] = [
    rs3_pad::Key::Enter,
    rs3_pad::Key::Up,
    rs3_pad::Key::Down,
    rs3_pad::Key::Left,
    rs3_pad::Key::Right,
];

#[test]
fn menu_only_keys_are_not_layout_bindings() {
    use rs3_pad::layout::Target;
    let layout = Layout::default_rs3();
    for b in layout.all() {
        for k in MENU_ONLY {
            assert_ne!(b.target, Target::Key(k), "{} is bound to a menu-only key", b.action);
        }
    }
}
