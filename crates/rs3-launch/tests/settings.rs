//! The client settings file (`settings.toml` in the player's data folder).

use std::collections::HashMap;

use rs3_launch::settings::{ExecSetting, Settings, load, parse};

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| m.get(k).cloned()
}

#[test]
fn missing_keys_take_defaults() {
    let (s, warnings) = parse("");
    assert_eq!(s, Settings::default());
    assert!(warnings.is_empty());
    assert_eq!(s.anisotropy, 16);
    assert_eq!(s.fps_limit, 0);
    assert!(!s.skip_intros);
    assert_eq!((s.brightness, s.contrast, s.saturation), (100, 100, 100));
}

#[test]
fn squad_orders_default_on_and_parse_off() {
    assert!(Settings::default().squad_orders && parse("").0.squad_orders);
    for (text, on) in [("off", false), ("false", false), ("on", true)] {
        let (s, w) = parse(&format!("squad_orders = {text}\n"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.squad_orders, on, "{text}");
        assert_eq!(s.to_json()["squad_orders"], on);
        assert!(s.summary().contains(&format!("squad_orders={on}")));
    }
    let (s, w) = parse("squad_orders = maybe\n");
    assert!(s.squad_orders && w.len() == 1, "{w:?}");
    let dir = std::env::temp_dir().join("rs3-settings-none");
    assert!(!load(&dir, env(&[("RS3_SQUAD_ORDERS", "off")])).settings.squad_orders);
}

#[test]
fn exec_is_auto_unless_the_file_says_safe() {
    assert_eq!(parse("").0.exec, ExecSetting::Auto);
    for (text, want) in [("safe", ExecSetting::Safe), ("Safe", ExecSetting::Safe), ("auto", ExecSetting::Auto)] {
        let (s, w) = parse(&format!("exec = {text}\n"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.exec, want, "{text}");
        assert_eq!(s.to_json()["exec"], want.name());
        assert!(s.summary().ends_with(&format!("exec={}", want.name())), "{}", s.summary());
    }
    let (s, w) = parse("exec = safe\nexec = native\n");
    assert!(s.exec == ExecSetting::Safe && w.len() == 1, "{w:?}");
    // `RS3_EXEC` has other values and is read by the backend, not here.
    let (s, w) = s.with_env(env(&[("RS3_EXEC", "native")]));
    assert!(s.exec == ExecSetting::Safe && w.is_empty(), "{w:?}");
}

#[test]
fn keys_parse_with_comments_and_blank_lines() {
    let (s, w) = parse(
        "# my settings\n\nanisotropy = 4\nfps_limit = 60  # cap\nskip_intros = true\nbrightness = 110\n",
    );
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.anisotropy, 4);
    assert_eq!(s.fps_limit, 60);
    assert!(s.skip_intros);
    assert_eq!(s.brightness, 110);
    assert_eq!(s.contrast, 100);
}

#[test]
fn an_unknown_key_warns_and_a_bad_value_keeps_the_default() {
    let (s, w) = parse("zoom = 3\nfps_limit = fast\nanisotropy = 8\n");
    assert_eq!(s.fps_limit, 0);
    assert_eq!(s.anisotropy, 8);
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].contains("zoom"), "{w:?}");
    assert!(w[1].contains("fps_limit"), "{w:?}");
}

#[test]
fn values_are_clamped_to_their_ranges() {
    let (s, w) = parse("anisotropy = 99\nfps_limit = 5\nbrightness = 900\nsaturation = 0\n");
    assert_eq!(s.anisotropy, 16);
    // A limit below 10 fps is a typo, not a wish: it is raised, with a warning.
    assert_eq!(s.fps_limit, 10);
    assert_eq!(s.brightness, 300);
    assert_eq!(s.saturation, 0);
    assert_eq!(w.len(), 3, "{w:?}");
}

#[test]
fn a_line_without_equals_warns() {
    let (_, w) = parse("fps_limit 60\n");
    assert_eq!(w.len(), 1);
}

#[test]
fn the_environment_overrides_the_file() {
    let (s, _) = parse("anisotropy = 4\nfps_limit = 60\nskip_intros = true\ncontrast = 120\n");
    let (s, w) = s.with_env(env(&[
        ("RS3_ANISOTROPY", "2"),
        ("RS3_FPS_LIMIT", "144"),
        ("RS3_SKIP_INTROS", "0"),
        ("RS3_SATURATION", "130"),
    ]));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.anisotropy, 2);
    assert_eq!(s.fps_limit, 144);
    assert!(!s.skip_intros);
    assert_eq!(s.saturation, 130);
    // Untouched settings keep the file's value.
    assert_eq!(s.contrast, 120);
}

#[test]
fn a_bad_environment_value_warns_and_is_ignored() {
    let (s, w) = Settings::default().with_env(env(&[("RS3_FPS_LIMIT", "lots")]));
    assert_eq!(s.fps_limit, 0);
    assert_eq!(w.len(), 1, "{w:?}");
}

#[test]
fn load_reads_the_data_folder_and_a_missing_file_is_all_defaults() {
    let dir = std::env::temp_dir().join(format!("rs3-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let none = load(&dir, env(&[]));
    assert_eq!(none.settings, Settings::default());
    assert!(none.warnings.is_empty());
    assert!(!none.from_file);
    std::fs::write(dir.join("settings.toml"), "fps_limit = 30\nbogus = 1\n").unwrap();
    let got = load(&dir, env(&[("RS3_FPS_LIMIT", "75")]));
    assert!(got.from_file);
    assert_eq!(got.settings.fps_limit, 75);
    assert_eq!(got.warnings.len(), 1);
    assert!(got.warnings[0].contains("bogus"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn skip_intros_maps_onto_the_startup_movie_skip() {
    let on = Settings { skip_intros: true, ..Settings::default() };
    let off = Settings::default();
    // (skip all movies, skip only the startup ones)
    assert_eq!(on.movie_skip(None, false, false), (false, true));
    assert_eq!(off.movie_skip(None, false, false), (false, false));
    // RS3_SKIP_MOVIES wins over the setting, either way.
    assert_eq!(on.movie_skip(Some("1"), false, false), (true, false));
    assert_eq!(off.movie_skip(Some("startup"), false, false), (false, true));
    // Headless runs skip every movie unless asked otherwise (RS3_MOVIES).
    assert_eq!(off.movie_skip(None, true, false), (true, false));
    assert_eq!(off.movie_skip(None, true, true), (false, false));
    assert_eq!(on.movie_skip(None, true, true), (false, true));
}

#[test]
fn the_json_lists_every_effective_setting() {
    let j = Settings::default().to_json();
    for k in ["anisotropy", "fps_limit", "skip_intros", "brightness", "contrast", "saturation"] {
        assert!(j.get(k).is_some(), "{k} missing in {j}");
    }
    assert_eq!(j["anisotropy"], 16);
    assert!(Settings::default().summary().contains("fps_limit=0"));
}

#[test]
fn fov_is_off_by_default_and_clamped_to_a_sane_range() {
    assert_eq!(Settings::default().fov, 0);
    let (s, w) = parse("fov = 106\n");
    assert_eq!(s.fov, 106);
    assert!(w.is_empty(), "{w:?}");
    // Below 65 and above 140 are typos (the same range OpenRVS takes), clamped with a warning.
    let (s, w) = parse("fov = 30\n");
    assert_eq!(s.fov, 65);
    assert_eq!(w.len(), 1, "{w:?}");
    let (s, w) = parse("fov = 400\n");
    assert_eq!(s.fov, 140);
    assert_eq!(w.len(), 1, "{w:?}");
    // From the screen's shape, by name or as EnhancedRS3's 1.
    for text in ["fov = auto\n", "fov = \"auto\"\n", "fov = 1\n"] {
        let (s, w) = parse(text);
        assert_eq!((s.fov, w.len()), (rs3_launch::fov::AUTO, 0), "{text}: {w:?}");
    }
    // 0 is not a typo: it means the game's own value.
    let (s, w) = parse("fov = 0\n");
    assert_eq!(s.fov, 0);
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn fov_has_an_environment_override_and_shows_in_the_summary_and_json() {
    let (s, w) = Settings::default().with_env(env(&[("RS3_FOV", "100")]));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.fov, 100);
    assert!(s.summary().contains("fov=100"));
    assert_eq!(s.to_json()["fov"], 100);
}

#[test]
fn rose_mode_is_hold_by_default_toggle_from_the_file_or_the_environment() {
    use rs3_pad::mapper::RoseMode;
    assert_eq!(Settings::default().rose_mode, RoseMode::Hold);
    let (s, w) = parse("rose_mode = toggle\n");
    assert_eq!(s.rose_mode, RoseMode::Toggle);
    assert!(w.is_empty(), "{w:?}");
    let (s, w) = parse("rose_mode = \"Hold\"\n");
    assert_eq!(s.rose_mode, RoseMode::Hold);
    assert!(w.is_empty());
    // Anything else warns and keeps the default.
    let (s, w) = parse("rose_mode = sticky\n");
    assert_eq!(s.rose_mode, RoseMode::Hold);
    assert!(w[0].contains("rose_mode"), "{w:?}");
    // RS3_ROSE_MODE wins over the file.
    let dir = std::env::temp_dir().join(format!("rs3-rosemode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.toml"), "rose_mode = hold\n").unwrap();
    let l = load(&dir, env(&[("RS3_ROSE_MODE", "toggle")]));
    assert_eq!(l.settings.rose_mode, RoseMode::Toggle);
    assert!(Settings::default().summary().contains("rose_mode=hold"));
    assert_eq!(Settings::default().to_json()["rose_mode"], "hold");
}

/// A layer folder holding the pack's plugin ini with the given `[Color]` body.
fn layer_with_ini(dir: &std::path::Path, name: &str, ini: &str) -> std::path::PathBuf {
    let p = dir.join(name).join("system").join("plugins");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("EnhancedRS3.ini"), ini).unwrap();
    dir.join(name)
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs3-grade-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_layers_pack_ini_gives_the_default_grade() {
    use rs3_launch::settings::pack_grade;
    let d = scratch("ini");
    let ini = "[Display]\nBrightness = 1 // not this\n[Color]\nBrightness = 104   // note\nContrast = 107\nSaturation = 145\n[HUD]\nSaturation = 9\n";
    let a = layer_with_ini(&d, "ce-base", ini);
    let b = d.join("plain");
    std::fs::create_dir_all(&b).unwrap();
    assert_eq!(pack_grade(&[a.clone(), b.clone()]), Some((104, 107, 145)));
    assert_eq!(pack_grade(&[b]), None, "no ini, neutral");
    assert_eq!(pack_grade(&[]), None, "vanilla has no layers");
    // A later layer's ini wins.
    let c = layer_with_ini(&d, "late", "[Color]\nBrightness = 90\nContrast = 100\nSaturation = 100\n");
    assert_eq!(pack_grade(&[a, c]), Some((90, 100, 100)));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_pack_grade_is_only_a_default_the_player_overrides() {
    use rs3_launch::settings::{load_over, parse_over};
    let base = Settings { brightness: 104, contrast: 107, saturation: 145, ..Settings::default() };
    // No file: the pack's grade stands.
    let (s, _) = parse_over(base, "");
    assert_eq!((s.brightness, s.contrast, s.saturation), (104, 107, 145));
    // A key the player set wins; the others keep the pack's value.
    let (s, _) = parse_over(base, "saturation = 100\n");
    assert_eq!((s.brightness, s.contrast, s.saturation), (104, 107, 100));
    // The environment wins over both.
    let d = scratch("over");
    let env: HashMap<&str, &str> = HashMap::from([("RS3_BRIGHTNESS", "90")]);
    let l = load_over(&d, base, |k| env.get(k).map(|v| v.to_string()));
    assert_eq!((l.settings.brightness, l.settings.contrast), (90, 107));
    // Plain `load` stays neutral (vanilla).
    let l = load(&d, |_| None);
    assert_eq!((l.settings.brightness, l.settings.contrast, l.settings.saturation), (100, 100, 100));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_packs_stretched_menus_are_a_default_the_player_overrides() {
    use rs3_launch::settings::{pack_menu_fill, parse_over};
    let d = scratch("stretch");
    let one = |name: &str, ini: &str| pack_menu_fill(&[layer_with_ini(&d, name, ini)]);
    assert_eq!(one("on", "[Graphics]\nStretchMenus = 1      // fills the screen\n"), Some(true));
    assert_eq!(one("off", "[Graphics]\nStretchMenus = 0\n"), Some(false));
    assert_eq!(one("missing", "[Graphics]\nSMAA = 1\n[HUD]\nStretchMenus = 1\n"), Some(false));
    assert_eq!(pack_menu_fill(&[]), None, "the plain game stays 4:3");
    let base = Settings { menu_fill: true, ..Settings::default() };
    assert!(parse_over(base, "").0.menu_fill);
    assert!(!parse_over(base, "menu_fill = false\n").0.menu_fill);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pack_grade_survives_odd_ini_text() {
    use rs3_launch::settings::pack_grade;
    let d = scratch("odd");
    let one = |name: &str, ini: &str| pack_grade(&[layer_with_ini(&d, name, ini)]);
    // A malformed number keeps that key at 100; the others still read.
    assert_eq!(one("bad", "[Color]\nBrightness = abc\nContrast = 107\nSaturation = 145\n"), Some((100, 107, 145)));
    // A trailing `;` is not a comment here: the number does not parse, so the key stays 100.
    assert_eq!(one("semi", "[Color]\nBrightness = 104 ; x\nContrast = 107\n"), Some((100, 107, 100)));
    // A negative number does not parse as unsigned: ignored.
    assert_eq!(one("neg", "[Color]\nBrightness = -5\nSaturation = 145\n"), Some((100, 100, 145)));
    // A UTF-8 BOM before the first section is skipped.
    assert_eq!(one("bom", "\u{feff}[Color]\nBrightness = 104\nContrast = 107\nSaturation = 145\n"), Some((104, 107, 145)));
    // Section and key names are case-insensitive.
    assert_eq!(one("lower", "[color]\nbrightness = 104\ncontrast = 107\nsaturation = 145\n"), Some((104, 107, 145)));
    // Over 300 is capped, like the setting.
    assert_eq!(one("big", "[Color]\nSaturation = 900\n"), Some((100, 100, 300)));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_layers_pack_ini_turns_smaa_on_as_the_pack_would() {
    use rs3_launch::settings::pack_smaa;
    let d = scratch("smaa");
    let one = |name: &str, ini: &str| pack_smaa(&[layer_with_ini(&d, name, ini)]);
    // The pack's own line, trailing comment and all.
    assert_eq!(one("on", "[Graphics]\nMSAA = 0      // x\nSMAA = 1     // Enables SMAA.\n"), Some(true));
    assert_eq!(one("off", "[Graphics]\nSMAA = 0\n"), Some(false));
    // The pack's d3d8 reads a missing key as on, and a value that is not a number as 0 (off).
    assert_eq!(one("missing", "[Color]\nBrightness = 104\n"), Some(true));
    // An empty value is no value to the pack's reader: its default (on) stands.
    assert_eq!(one("empty", "[Graphics]\nSMAA =\n"), Some(true));
    assert_eq!(one("blank", "[Graphics]\nSMAA =    \n"), Some(true));
    assert_eq!(one("junk", "[Graphics]\nSMAA = yes\n"), Some(false));
    // Any non-zero number is on; names are case-insensitive; another section's key is not it.
    assert_eq!(one("two", "[graphics]\nsmaa = 2\n"), Some(true));
    assert_eq!(one("other", "[HUD]\nSMAA = 0\n[Graphics]\nSMAA = 1\n"), Some(true));
    // No layer with the ini: vanilla and plain mods get no pack default.
    let plain = d.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(pack_smaa(std::slice::from_ref(&plain)), None);
    assert_eq!(pack_smaa(&[]), None);
    // A later layer's ini wins.
    let a = layer_with_ini(&d, "first", "[Graphics]\nSMAA = 1\n");
    let b = layer_with_ini(&d, "later", "[Graphics]\nSMAA = 0\n");
    assert_eq!(pack_smaa(&[a.clone(), plain, b]), Some(false));
    assert_eq!(pack_smaa(&[a]), Some(true));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn smaa_is_off_by_default_and_the_player_wins_over_the_pack() {
    use rs3_launch::settings::{load_over, parse_over};
    // Vanilla: off.
    assert!(!Settings::default().smaa);
    let d = scratch("smaa-over");
    assert!(!load(&d, |_| None).settings.smaa);
    // The pack turns it on as the default.
    let base = Settings { smaa: true, ..Settings::default() };
    assert!(parse_over(base, "").0.smaa);
    // The player's file wins over the pack, both ways.
    let (s, w) = parse_over(base, "smaa = false\n");
    assert!(!s.smaa && w.is_empty(), "{w:?}");
    assert!(parse_over(Settings::default(), "smaa = on\n").0.smaa);
    // A bad value warns and leaves the pack's default.
    let (s, w) = parse_over(base, "smaa = maybe\n");
    assert!(s.smaa && w.len() == 1, "{w:?}");
    // The environment wins over the file and the pack.
    std::fs::write(d.join("settings.toml"), "smaa = true\n").unwrap();
    let l = load_over(&d, Settings::default(), env(&[("RS3_SMAA", "0")]));
    assert!(!l.settings.smaa);
    let l = load_over(&d, base, env(&[]));
    assert!(l.settings.smaa);
    std::fs::write(d.join("settings.toml"), "smaa = false\n").unwrap();
    assert!(load_over(&d, base, env(&[("RS3_SMAA", "1")])).settings.smaa);
    assert!(!load_over(&d, base, env(&[])).settings.smaa);
    // It shows in the log line and the session's start event.
    let on = Settings { smaa: true, ..Settings::default() };
    assert!(on.summary().contains("smaa=true"));
    assert_eq!(on.to_json()["smaa"], true);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_weapon_name_fit_is_on_by_default_and_the_file_or_the_environment_turns_it_off() {
    // Our QoL choice (2026-11-27): on unless the player turns it off.
    assert!(Settings::default().hud_fit_weapon_name);
    let (s, w) = parse("hud_fit_weapon_name = false\n");
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.hud_fit_weapon_name);
    let (s, w) = parse("hud_fit_weapon_name = maybe\n");
    assert!(s.hud_fit_weapon_name, "a bad value keeps the default");
    assert!(w[0].contains("hud_fit_weapon_name"), "{w:?}");
    // The key's own variable and the short RS3_HUD_FIT_NAME both override the file.
    let (s, w) = Settings::default().with_env(env(&[("RS3_HUD_FIT_WEAPON_NAME", "0")]));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.hud_fit_weapon_name);
    let (off, _) = parse("hud_fit_weapon_name = false\n");
    let (s, w) = off.with_env(env(&[("RS3_HUD_FIT_NAME", "1")]));
    assert!(w.is_empty(), "{w:?}");
    assert!(s.hud_fit_weapon_name);
    let (s, w) = Settings::default().with_env(env(&[("RS3_HUD_FIT_NAME", "off")]));
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.hud_fit_weapon_name);
    assert!(Settings::default().summary().contains("hud_fit_weapon_name=true"));
    assert_eq!(Settings::default().to_json()["hud_fit_weapon_name"], true);
}

#[test]
fn the_widescreen_reticle_is_off_for_vanilla_and_on_where_the_pack_ships_enhancedrs3() {
    use rs3_launch::settings::{load_over, pack_widescreen_reticle, parse_over};
    // On by default, with the widescreen HUD (as EnhancedRS3 does).
    assert!(Settings::default().widescreen_reticle);
    assert!(Settings::default().reticle_scales());
    // A layer with the pack's EnhancedRS3.ini (its WidescreenReticle has no key: always on).
    let d = scratch("reticle");
    let ce = layer_with_ini(&d, "ce-base", "[HUD]\nCenterOptics = 1\nHideCrosshairWhenZoomed = 0\n");
    let plain = d.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(pack_widescreen_reticle(&[ce.clone(), plain.clone()]), Some(true));
    assert_eq!(pack_widescreen_reticle(std::slice::from_ref(&plain)), None);
    assert_eq!(pack_widescreen_reticle(&[]), None);
    // Only a default: the file and the environment win.
    let base = Settings { widescreen_reticle: true, ..Settings::default() };
    let (s, w) = parse_over(base, "widescreen_reticle = false\n");
    assert!(!s.widescreen_reticle && w.is_empty(), "{w:?}");
    let (s, w) = parse_over(base, "widescreen_reticle = maybe\n");
    assert!(s.widescreen_reticle && w.len() == 1, "{w:?}");
    let l = load_over(&d, base, env(&[("RS3_WIDESCREEN_RETICLE", "0")]));
    assert!(!l.settings.widescreen_reticle);
    let off = Settings { widescreen_reticle: false, ..Settings::default() };
    let l = load_over(&d, off, env(&[("RS3_WIDESCREEN_RETICLE", "on")]));
    assert!(l.settings.widescreen_reticle);
    assert!(base.summary().contains("widescreen_reticle=true"));
    assert_eq!(base.to_json()["widescreen_reticle"], true);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn center_optics_is_off_for_vanilla_and_follows_the_packs_enhancedrs3_ini() {
    use rs3_launch::settings::{load_over, pack_center_optics, parse_over};
    assert!(!Settings::default().center_optics);
    let d = scratch("optics");
    let plain = d.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    // The pack's own ini: `CenterOptics = 1` in [HUD], a trailing comment as the pack writes it.
    let on = layer_with_ini(&d, "ce-on", "[Graphics]\nSMAA = 1\n\n[HUD]\nCenterOptics = 1   // centres\nHideCrosshairWhenZoomed = 0\n");
    let off = layer_with_ini(&d, "ce-off", "[HUD]\nCenterOptics = 0\n");
    // No key: EnhancedRS3's own default is on. A key in another section does not count.
    let missing = layer_with_ini(&d, "ce-missing", "[HUD]\nHideCrosshairWhenZoomed = 0\n");
    let elsewhere = layer_with_ini(&d, "ce-elsewhere", "[General]\nCenterOptics = 0\n");
    let empty = layer_with_ini(&d, "ce-empty", "[HUD]\nCenterOptics =\n");
    // The pack's reader takes `1`/`true` and `0`/`false` only; anything else keeps its default (on).
    let word = layer_with_ini(&d, "ce-word", "[hud]\ncenteroptics = False // off\n");
    let other = layer_with_ini(&d, "ce-other", "[HUD]\nCenterOptics = 2\n");
    assert_eq!(pack_center_optics(std::slice::from_ref(&on)), Some(true));
    assert_eq!(pack_center_optics(std::slice::from_ref(&off)), Some(false));
    assert_eq!(pack_center_optics(std::slice::from_ref(&missing)), Some(true));
    assert_eq!(pack_center_optics(std::slice::from_ref(&elsewhere)), Some(true));
    assert_eq!(pack_center_optics(std::slice::from_ref(&empty)), Some(true));
    assert_eq!(pack_center_optics(std::slice::from_ref(&word)), Some(false));
    assert_eq!(pack_center_optics(std::slice::from_ref(&other)), Some(true));
    // The last layer with the ini decides; layers without one do not count.
    assert_eq!(pack_center_optics(&[on.clone(), off.clone(), plain.clone()]), Some(false));
    assert_eq!(pack_center_optics(&[off, on.clone()]), Some(true));
    assert_eq!(pack_center_optics(std::slice::from_ref(&plain)), None);
    assert_eq!(pack_center_optics(&[]), None);
    // Only a default: the file and the environment win.
    let base = Settings { center_optics: true, ..Settings::default() };
    let (s, w) = parse_over(base, "center_optics = false\n");
    assert!(!s.center_optics && w.is_empty(), "{w:?}");
    let (s, w) = parse_over(Settings::default(), "center_optics = maybe\n");
    assert!(!s.center_optics && w.len() == 1, "{w:?}");
    let l = load_over(&d, base, env(&[("RS3_CENTER_OPTICS", "0")]));
    assert!(!l.settings.center_optics);
    let l = load_over(&d, Settings::default(), env(&[("RS3_CENTER_OPTICS", "on")]));
    assert!(l.settings.center_optics);
    assert!(base.summary().contains("center_optics=true"));
    assert_eq!(base.to_json()["center_optics"], true);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn tango_suicide_defaults_low_and_each_tier_can_be_raised_or_left_as_shipped() {
    assert_eq!(Settings::default().tango_suicide, [Some(3), Some(5), Some(10)]);
    let (s, w) = parse("tango_suicide_elite = 25\ntango_suicide_veteran = shipped\ntango_suicide_recruit = 250\n");
    assert_eq!(s.tango_suicide, [Some(100), None, Some(25)]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(Settings::default().summary().contains("tango_suicide=[Some(3), Some(5), Some(10)]"));
    let (s, _) = Settings::default().with_env(|k| (k == "RS3_TANGO_SUICIDE_ELITE").then(|| "40".to_string()));
    assert_eq!(s.tango_suicide[2], Some(40));
}

#[test]
fn the_menus_go_as_fast_as_the_monitor_unless_the_player_says_otherwise() {
    let d = Settings::default();
    // Without a line in the file, and by name.
    for s in [d, parse("menu_fps_limit = auto\n").0, parse("menu_fps_limit = 30\nmenu_fps_limit = \"auto\"\n").0] {
        assert_eq!(s, d);
        for (refresh, want) in [
            (Some(60_000), 60),
            (Some(59_940), 60),
            (Some(120_000), 120),
            (Some(143_981), 144),
            (Some(144_404), 145),
            (Some(165_000), 165),
            (Some(240_000), 165),
            (Some(50_000), 50),
            (Some(1_000), 10),
            (Some(0), 60),
            (None, 60),
        ] {
            assert_eq!(s.resolve_menu_fps_limit(refresh), want, "{refresh:?}");
        }
    }
    assert_eq!(d.to_json()["menu_fps_limit"], "auto");
    assert!(d.summary().contains("menu_fps_limit=auto"));
    // A number is the player's own, the old default too: no version of ours writes it into a file.
    for (text, want) in [("60", 60), ("30", 30), ("240", 240), ("0", 0)] {
        let (s, w) = parse(&format!("menu_fps_limit = {text}\n"));
        assert!(w.is_empty(), "{w:?}");
        for refresh in [None, Some(144_000), Some(60_000)] {
            assert_eq!(s.resolve_menu_fps_limit(refresh), want, "{text}, {refresh:?}");
        }
        assert_eq!(s.to_json()["menu_fps_limit"], want);
        assert!(s.summary().contains(&format!(" menu_fps_limit={text} ")));
    }
    let (s, w) = parse("menu_fps_limit = 5\n");
    assert_eq!(s.menu_fps_limit, Some(10));
    assert!(w[0].contains("menu_fps_limit"), "{w:?}");
    let (s, w) = parse("menu_fps_limit = fast\n");
    assert_eq!((s.menu_fps_limit, w.len()), (None, 1), "{w:?}");
    let (s, _) = parse("").0.with_env(env(&[("RS3_MENU_FPS_LIMIT", "30")]));
    assert_eq!(s.menu_fps_limit, Some(30));
}

/// `fps_limit` still wins in a menu where it is the lower one.
#[test]
fn a_lower_frame_rate_cap_counts_in_the_menus_too() {
    use rs3_launch::devenv::limiter::effective_limit;
    let menu = Settings::default().resolve_menu_fps_limit(Some(144_000));
    assert_eq!(effective_limit(90, menu, true), 90);
    assert_eq!(effective_limit(0, menu, true), 144);
    assert_eq!(effective_limit(200, menu, true), 144);
    assert_eq!(effective_limit(200, menu, false), 200);
}

#[test]
fn the_hud_keys_parse_clamp_and_show() {
    let (s, w) = parse("widescreen_hud = false\nhud_scale = 0.75\nhud_max_aspect = 2.37\n");
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.widescreen_hud);
    assert_eq!((s.hud_scale_pct, s.hud_max_aspect_milli), (75, 2370));
    assert_eq!((s.hud_scale(), s.hud_max_aspect()), (0.75, 2.37));
    let d = Settings::default();
    assert!(d.widescreen_hud);
    assert_eq!((d.hud_scale(), d.hud_max_aspect()), (1.0, 1.778));
    // Out of range: clamped, with a warning; 0 turns the ultrawide rule off.
    let (s, w) = parse("hud_scale = 3\nhud_max_aspect = 0\n");
    assert_eq!((s.hud_scale_pct, s.hud_max_aspect_milli), (150, 0));
    assert_eq!(w.len(), 1, "{w:?}");
    let (s, w) = parse("hud_scale = 0.1\nhud_max_aspect = 1.0\n");
    assert_eq!((s.hud_scale_pct, s.hud_max_aspect_milli), (50, 1333));
    assert_eq!(w.len(), 2, "{w:?}");
    let (s, w) = parse("hud_scale = big\n");
    assert_eq!(s.hud_scale_pct, 100);
    assert_eq!(w.len(), 1);
    assert!(d.summary().contains("widescreen_hud=true hud_scale=1 hud_max_aspect=1.778"), "{}", d.summary());
    assert_eq!(d.to_json()["hud_scale"], 1.0);
}

#[test]
fn the_reticle_scales_only_with_the_widescreen_hud() {
    use rs3_launch::settings::parse_over;
    let (s, _) = parse("widescreen_hud = false\n");
    assert!(s.widescreen_reticle && !s.reticle_scales(), "no reticle scaling without the HUD (EnhancedRS3)");
    let (s, _) = parse("widescreen_reticle = false\n");
    assert!(s.widescreen_hud && !s.reticle_scales());
    let (s, _) = parse_over(Settings::default(), "");
    assert!(s.reticle_scales());
}

#[test]
fn sensitivity_keys_parse_and_clamp() {
    let d = Settings::default();
    assert_eq!((d.look_sensitivity_milli, d.cursor_sensitivity_milli), (1000, 1000));
    assert_eq!((d.look_sensitivity(), d.cursor_sensitivity()), (1.0, 1.0));
    let (s, w) = parse("look_sensitivity = 1.25\ncursor_sensitivity = 0.5\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((s.look_sensitivity_milli, s.cursor_sensitivity_milli), (1250, 500));
    assert!((s.look_sensitivity() - 1.25).abs() < 1e-9);
    let (s, w) = parse("look_sensitivity = 0.01\ncursor_sensitivity = 12\n");
    assert_eq!((s.look_sensitivity_milli, s.cursor_sensitivity_milli), (100, 10000));
    assert_eq!(w.len(), 2, "both clamp with a warning: {w:?}");
    let (s, w) = parse("look_sensitivity = fast\n");
    assert_eq!((s.look_sensitivity_milli, w.len()), (1000, 1));
    let l = load(&scratch("sens"), env(&[("RS3_LOOK_SENSITIVITY", "2")]));
    assert_eq!(l.settings.look_sensitivity_milli, 2000);
    assert!(d.summary().contains("look_sensitivity=1"));
    assert_eq!(d.to_json()["cursor_sensitivity"], 1.0);
}

#[test]
fn zoom_crosshair_and_shadow_keys_have_their_defaults() {
    let d = Settings::default();
    assert!(d.zoom_ramp && d.own_shadow);
    assert_eq!((d.zoom_rate, d.hide_crosshair_zoomed), (210, 0));
    let (s, w) = parse("zoom_ramp = false\nzoom_rate = 420\nhide_crosshair_zoomed = 2\nown_shadow = off\n");
    assert!(w.is_empty(), "{w:?}");
    assert!(!s.zoom_ramp && !s.own_shadow);
    assert_eq!((s.zoom_rate, s.hide_crosshair_zoomed), (420, 2));
    let (s, w) = parse("zoom_rate = 5000\n");
    assert_eq!((s.zoom_rate, w.len()), (2000, 1));
    let (s, w) = parse("zoom_rate = 10\n");
    assert_eq!((s.zoom_rate, w.len()), (60, 1));
    let (s, w) = parse("hide_crosshair_zoomed = 3\n");
    assert_eq!((s.hide_crosshair_zoomed, w.len()), (0, 1), "3 is not a mode");
    assert_eq!(d.to_json()["zoom_rate"], 210);
    assert!(d.summary().contains("hide_crosshair_zoomed=0"));
}

#[test]
fn the_packs_ini_gives_sensitivity_and_crosshair_defaults() {
    use rs3_launch::settings::{pack_hide_crosshair, pack_sensitivity};
    let d = scratch("ers3-input");
    let ce = layer_with_ini(
        &d,
        "ce",
        "\u{feff}[HUD]\nHideCrosshairWhenZoomed = 2   // c\n[Input]\nLookSensitivity = 1.5 // look\nCursorSensitivity = 0.5\n",
    );
    assert_eq!(pack_sensitivity(std::slice::from_ref(&ce)), Some((1500, 500)));
    assert_eq!(pack_hide_crosshair(std::slice::from_ref(&ce)), Some(2));
    // Missing keys read EnhancedRS3's defaults; junk too.
    let bare = layer_with_ini(&d, "bare", "[HUD]\nCenterOptics = 1\n[Input]\nLookSensitivity = x\n");
    assert_eq!(pack_sensitivity(std::slice::from_ref(&bare)), Some((1000, 1000)));
    assert_eq!(pack_hide_crosshair(std::slice::from_ref(&bare)), Some(0));
    let plain = d.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(pack_sensitivity(std::slice::from_ref(&plain)), None);
    assert_eq!(pack_hide_crosshair(&[]), None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn msaa_and_shadow_keys_parse() {
    let d = Settings::default();
    assert_eq!((d.msaa, d.shadow_resolution, d.shadow_detail), (0, 128, true));
    let (s, w) = parse("msaa = 4\nshadow_resolution = 512\nshadow_detail = false\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((s.msaa, s.shadow_resolution, s.shadow_detail), (4, 512, false));
    let (s, w) = parse("msaa = 3\n");
    assert_eq!((s.msaa, w.len()), (0, 1), "3 samples is not a count");
    let (s, w) = parse("msaa = 1\n");
    assert_eq!((s.msaa, w.len()), (0, 0), "1 is off");
    let (s, w) = parse("shadow_resolution = 300\n");
    assert_eq!((s.shadow_resolution, w.len()), (128, 1), "not a power of two");
    let (s, w) = parse("shadow_resolution = 2048\n");
    assert_eq!((s.shadow_resolution, w.len()), (2048, 0), "EnhancedRS3's largest: {w:?}");
    let (s, w) = parse("shadow_resolution = 4096\n");
    assert_eq!((s.shadow_resolution, w.len()), (128, 1), "above it");
    assert_eq!(d.to_json()["msaa"], 0);
    assert!(d.summary().contains("shadow_resolution=128"));
}

#[test]
fn the_packs_graphics_section_gives_defaults() {
    use rs3_launch::settings::pack_graphics;
    let d = scratch("ers3-graphics");
    let ce = layer_with_ini(&d, "ce", "[Graphics]\nMSAA = 8    // c\nShadowResolution = 512\nShadowDetail = 0\n");
    assert_eq!(pack_graphics(std::slice::from_ref(&ce)), Some((8, 512, false)));
    let bare = layer_with_ini(&d, "bare", "[Graphics]\nSMAA = 1\n");
    assert_eq!(pack_graphics(std::slice::from_ref(&bare)), Some((0, 128, true)));
    let odd = layer_with_ini(&d, "odd", "[Graphics]\nMSAA = 6\nShadowResolution = 2048\n");
    assert_eq!(pack_graphics(std::slice::from_ref(&odd)), Some((4, 2048, true)), "the nearest count below");
    assert_eq!(pack_graphics(&[]), None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn eax_is_offered_by_default() {
    assert!(Settings::default().eax);
    let (s, w) = parse("eax = false\n");
    assert!(!s.eax && w.is_empty());
    assert_eq!(Settings::default().to_json()["eax"], true);
}

#[test]
fn room_aware_echo_is_on_by_default() {
    assert!(Settings::default().eax_rooms);
    let (s, w) = parse("eax_rooms = off\n");
    assert!(!s.eax_rooms && s.eax && w.is_empty());
    let (s, w) = parse("eax_rooms = near\n");
    assert!(s.eax_rooms, "a wrong value changes nothing");
    assert!(w.len() == 1 && w[0].contains("eax_rooms"), "{w:?}");
    let off = Settings::default()
        .with_env(|k| (k == "RS3_EAX_ROOMS").then(|| "0".to_owned()))
        .0;
    assert!(
        !off.eax_rooms && off.summary().contains(" eax_rooms=false"),
        "{}",
        off.summary()
    );
    assert_eq!(Settings::default().to_json()["eax_rooms"], true);
    assert_eq!(off.to_json()["eax_rooms"], false);
}

#[test]
fn display_and_render_size_parse() {
    use rs3_launch::settings::{DisplayMode, RenderSize};
    let d = Settings::default();
    assert_eq!((d.display_mode, d.render_size), (DisplayMode::Borderless, RenderSize::Game));
    let (s, w) = parse("display_mode = windowed\nrender_size = native\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!((s.display_mode, s.render_size), (DisplayMode::Windowed, RenderSize::Native));
    // A size of its own.
    for (text, want) in [
        ("1920x1080", (1920, 1080)),
        ("\"640X480\"", (640, 480)),
        ("8192x8192", (8192, 8192)),
    ] {
        let (s, w) = parse(&format!("render_size = {text}\n"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.render_size, RenderSize::Size(want.0, want.1));
        assert_eq!(s.to_json()["render_size"], format!("{}x{}", want.0, want.1));
        assert!(
            s.summary()
                .contains(&format!("render_size={}x{}", want.0, want.1))
        );
    }
    for bad in [
        "639x480",
        "640x479",
        "8193x1080",
        "1920",
        "x",
        "1920x",
        "1920 x 1080 x 2",
        "-1920x1080",
        "wide",
    ] {
        let (s, w) = parse(&format!("render_size = {bad}\n"));
        assert_eq!((s.render_size, w.len()), (RenderSize::Game, 1), "{bad}");
        assert!(w[0].contains("640x480 to 8192x8192"), "{w:?}");
    }
    let (s, w) = parse("display_mode = fullscreen\n");
    assert_eq!((s.display_mode, w.len()), (DisplayMode::Borderless, 1), "no exclusive fullscreen");
    assert_eq!(d.to_json()["render_size"], "game");
    assert!(d.summary().contains("display_mode=borderless"));
}

#[test]
fn fps_limit_takes_auto() {
    let (s, w) = parse("fps_limit = auto\n");
    assert!(w.is_empty() && s.fps_limit_auto && s.fps_limit == 0, "{w:?}");
    let (s, w) = parse("fps_limit = -1\n");
    assert!(w.is_empty() && s.fps_limit_auto, "EnhancedRS3's -1");
    let (s, _) = parse("fps_limit = 60\n");
    assert!(!s.fps_limit_auto && s.fps_limit == 60);
    assert!(!Settings::default().fps_limit_auto);
}

#[test]
fn auto_resolves_to_refresh_minus_3() {
    let (s, _) = parse("fps_limit = auto\n");
    assert_eq!(s.resolve_fps_limit(Some(143_856)), (141, None), "143.856 Hz rounds to 144");
    assert_eq!(s.resolve_fps_limit(Some(60_000)), (57, None));
    let (s, _) = parse("fps_limit = 90\n");
    assert_eq!(s.resolve_fps_limit(Some(144_000)), (90, None), "a number stays a number");
}

#[test]
fn auto_without_a_rate_is_off() {
    let (s, _) = parse("fps_limit = auto\n");
    let (cap, warning) = s.resolve_fps_limit(None);
    assert_eq!(cap, 0);
    assert!(warning.is_some_and(|w| w.contains("refresh")));
}

#[test]
fn the_pad_keys_parse_and_default_to_the_play_flags_defaults() {
    use rs3_launch::PadMode;
    use rs3_pad::gyro::GyroMode;
    let pad = |s: &Settings| (s.pad, s.gyro, s.aim_assist);
    let d = (PadMode::Auto, GyroMode::Off, 1);
    assert_eq!(pad(&Settings::default()), d);
    let (s, w) = parse("pad = on\ngyro = zoomed\naim_assist = 3\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(pad(&s), (PadMode::On, GyroMode::OnlyZoomed, 3));
    assert!(s.summary().contains("pad=on gyro=zoomed aim_assist=3"), "{}", s.summary());
    let j = s.to_json();
    assert_eq!((&j["pad"], &j["gyro"], &j["aim_assist"]), (&"on".into(), &"zoomed".into(), &3.into()));
    let (s, w) = parse("pad = \"Off\"\ngyro = always\naim_assist = 0\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(pad(&s), (PadMode::Off, GyroMode::Always, 0));
    // Wrong words leave the default, a level above the highest is the highest: both warn.
    let (s, w) = parse("pad = yes\ngyro = sometimes\naim_assist = high\n");
    assert_eq!((pad(&s), w.len()), (d, 3), "{w:?}");
    let (s, w) = parse("aim_assist = 9\n");
    assert_eq!((s.aim_assist, w.len()), (3, 1), "{w:?}");
    let (s, w) = s.with_env(env(&[("RS3_PAD", "off"), ("RS3_GYRO", "always"), ("RS3_AIM_ASSIST", "2")]));
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(pad(&s), (PadMode::Off, GyroMode::Always, 2));
}

#[test]
fn the_mouse_aim_snap_is_the_games_own_or_a_level() {
    assert_eq!(Settings::default().mouse_aim_snap, None);
    for (text, level) in [("game", None), ("Game", None), ("0", Some(0)), ("3", Some(3))] {
        let (s, w) = parse(&format!("mouse_aim_snap = {text}\n"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((s.mouse_aim_snap, s.aim_assist), (level, 1), "{text}: the pad keeps its own");
        let name = level.map_or("game".to_owned(), |n: u8| n.to_string());
        assert_eq!(s.to_json()["mouse_aim_snap"], name);
        assert!(s.summary().contains(&format!("mouse_aim_snap={name}")));
    }
    let (s, w) = parse("mouse_aim_snap = 7\n");
    assert_eq!((s.mouse_aim_snap, w.len()), (Some(3), 1), "{w:?}");
    let (s, w) = parse("mouse_aim_snap = strong\n");
    assert_eq!((s.mouse_aim_snap, w.len()), (None, 1), "{w:?}");
    let (s, _) = parse("mouse_aim_snap = 2\n").0.with_env(env(&[("RS3_MOUSE_AIM_SNAP", "game")]));
    assert_eq!(s.mouse_aim_snap, None);
}

#[test]
fn vsync_is_on_unless_the_file_or_the_variable_says_off() {
    assert!(Settings::default().vsync);
    let (s, w) = parse("vsync = false\n");
    assert!(w.is_empty() && !s.vsync, "{w:?}");
    assert_eq!(s.to_json()["vsync"], false);
    assert!(s.summary().contains("vsync=false"));
    for (var, on) in [("0", false), ("1", true), ("", false)] {
        assert_eq!(s.with_env(env(&[("RS3_VSYNC", var)])).0.vsync, on, "{var:?}");
    }
}

#[test]
fn the_fps_counter_is_off_unless_asked_for() {
    assert!(!Settings::default().fps_counter);
    let (s, w) = parse("fps_counter = on\n");
    assert!(s.fps_counter && w.is_empty(), "{w:?}");
    let (s, w) = parse("fps_counter = off\n");
    assert!(!s.fps_counter && w.is_empty(), "{w:?}");
    let (s, w) = parse("fps_counter = small\n");
    assert!(!s.fps_counter && w.len() == 1, "{w:?}");
    let on = Settings::default()
        .with_env(|k| (k == "RS3_FPS_COUNTER").then(|| "1".to_owned()))
        .0;
    assert!(on.fps_counter);
    assert!(
        on.summary().contains("fps_counter=true"),
        "{}",
        on.summary()
    );
    assert_eq!(on.to_json()["fps_counter"], true);
}

#[test]
fn the_pad_device_is_a_setting() {
    use rs3_pad::choose::PadPin;
    assert_eq!(Settings::default().pad_device, PadPin::Auto);
    let (s, w) = parse("pad_device = \"Gamepad\"\n");
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(s.pad_device, PadPin::Gamepad);
    assert!(
        s.summary().contains("pad_device=gamepad"),
        "{}",
        s.summary()
    );
    assert_eq!(s.to_json()["pad_device"], "gamepad");
    let (s, w) = s.with_env(env(&[("RS3_PAD_DEVICE", "steam")]));
    assert_eq!((s.pad_device, w.len()), (PadPin::Steam, 0));
    let (s, w) = parse("pad_device = xbox\n");
    assert_eq!((s.pad_device, w.len()), (PadPin::Auto, 1), "{w:?}");
}

/// Only a player nothing is there of starts at the screen's size, and keeps it at the second start.
#[test]
fn a_new_player_starts_at_the_size_of_the_screen() {
    use rs3_launch::settings::{RenderSize, first_start, load};
    let user = |x: u32, y: u32| format!("[Engine.PlayerController]\r\nR6ScreenSizeX={x}\r\nR6ScreenSizeY={y}\r\n");
    let put = |file: std::path::PathBuf, text: &str| {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    // What is there before the start, and the size missions get.
    type Case<'a> = (&'a str, &'a [(&'a str, String)], RenderSize);
    let cases: [Case<'_>; 9] = [
        ("nothing", &[], RenderSize::Native),
        ("the game's own profile as shipped", &[("game/Save/Profiles/user.ini", user(800, 600))], RenderSize::Native),
        ("a size picked in the original game", &[("game/Save/Profiles/user.ini", user(1280, 1024))], RenderSize::Game),
        ("a profile of the original game without a size", &[("game/Save/Profiles/user.ini", "[Engine.Input]\r\n".into())], RenderSize::Game),
        ("an empty settings file", &[("data/settings.toml", String::new())], RenderSize::Game),
        ("a settings file without the key", &[("data/settings.toml", "fov = 90\n".into())], RenderSize::Game),
        ("a profile of the plain game", &[("data/overlay/Save/Profiles/User.ini", user(800, 600))], RenderSize::Game),
        ("a profile of a mod", &[("data/overlays/overhaul/Save/Profiles/user.ini", user(800, 600))], RenderSize::Game),
        ("a profile in an overlay elsewhere", &[("elsewhere/Save/Profiles/user.ini", user(800, 600))], RenderSize::Game),
    ];
    for (what, files, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let at = |p: &str| d.path().join(p);
        put(at("game/system/DefUser.ini"), &user(800, 600));
        for (f, text) in files {
            put(at(f), text);
        }
        let before = std::fs::read_to_string(at("data/settings.toml")).ok();
        let made = first_start(&at("data"), &at("elsewhere"), &at("game")).unwrap();
        assert_eq!(made, want == RenderSize::Native, "{what}");
        let s = load(&at("data"), |_| None).settings;
        assert_eq!(s.render_size, want, "{what}");
        assert_eq!(s.fov == rs3_launch::fov::AUTO_UNLESS_MOD, made, "{what}: the field of view");
        if !made {
            assert_eq!(std::fs::read_to_string(at("data/settings.toml")).ok(), before, "{what}: nothing is written");
        }
        // The game has written its profile since.
        put(at("data/overlay/Save/Profiles/user.ini"), &user(800, 600));
        assert!(!first_start(&at("data"), &at("elsewhere"), &at("game")).unwrap(), "{what}: the second start");
        assert_eq!(load(&at("data"), |_| None).settings.render_size, want, "{what}: the second start");
    }
}

/// A profile that is there and cannot be read for its size is a player's: the game writes its ini files in the system's
/// own encoding, and in UTF-16 when a text in them needs it.
#[test]
fn a_profile_that_cannot_be_read_is_a_players() {
    use rs3_launch::settings::played_before;
    let d = tempfile::tempdir().unwrap();
    let game = d.path();
    let shipped = "[Engine.R6GameOptions]\r\nR6ScreenSizeX=800\r\nR6ScreenSizeY=600\r\n";
    std::fs::create_dir_all(game.join("system")).unwrap();
    std::fs::write(game.join("system/DefUser.ini"), shipped).unwrap();
    assert!(!played_before(game), "no profile");
    std::fs::create_dir_all(game.join("Save/Profiles")).unwrap();
    let own = game.join("Save/Profiles/User.ini");
    std::fs::write(&own, shipped).unwrap();
    assert!(!played_before(game), "the shipped one");
    let wide: Vec<u8> = std::iter::once(0xFEFF).chain(shipped.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&own, wide).unwrap();
    assert!(played_before(game), "UTF-16");
    std::fs::remove_file(&own).unwrap();
    std::fs::create_dir(&own).unwrap();
    assert!(played_before(game), "nothing to read");
}

/// The Community Edition's field of view (OpenRVS, 106) stays a new player's there; one who asks for a value gets it anywhere.
#[test]
fn a_new_players_field_of_view_leaves_a_mods_own_alone() {
    let d = tempfile::tempdir().unwrap();
    let at = |p: &str| d.path().join(p);
    let ini = |tree: &str, text: &str| {
        std::fs::create_dir_all(at(tree).join("System")).unwrap();
        std::fs::write(at(tree).join("System/OpenRVS.ini"), text).unwrap();
    };
    std::fs::create_dir_all(at("plain/system")).unwrap();
    ini("pack", "[OpenRVS.OpenMods]\r\nForceStartMod=\r\n\r\n[OpenRVS.OpenFOV]\r\nFieldOfView=106\r\n");
    ini("other", "[OpenRVS.OpenMods]\r\nFieldOfView=1\r\n");
    let without = |hidden: &[&str], text: &str, overlay: &str, layers: &[&str], game: &str| {
        let (s, w) = parse(text);
        assert!(w.is_empty(), "{w:?}");
        let hidden = hidden.iter().map(|h| h.to_string()).collect();
        s.fov_for(&at(overlay), &layers.iter().map(|l| at(l)).collect::<Vec<_>>(), &at(game), &hidden)
    };
    let get = |text: &str, overlay: &str, layers: &[&str], game: &str| without(&[], text, overlay, layers, game);
    let new = "fov = auto-unless-mod\n";
    let auto = rs3_launch::fov::AUTO_UNLESS_MOD;
    assert_eq!(get(new, "none", &[], "plain"), auto);
    assert_eq!(get(new, "none", &["other"], "plain"), auto, "another section's key is not a field of view");
    assert_eq!(get(new, "none", &["other", "pack"], "plain"), 0, "a layer of the profile");
    assert_eq!(get(new, "pack", &[], "plain"), 0, "changed in the game: the overlay has it");
    assert_eq!(get(new, "none", &[], "pack"), 0, "the pack's own folder as the game");
    for hidden in ["system/openrvs.ini", "SYSTEM\\OpenRVS.ini", "system"] {
        assert_eq!(without(&[hidden], new, "none", &["other"], "pack"), auto, "{hidden}: the game does not see it");
        assert_eq!(without(&[hidden], new, "none", &["pack"], "pack"), 0, "{hidden}: only the game folder's is hidden");
    }
    assert_eq!(without(&["system/d3d8.dll"], new, "none", &[], "pack"), 0, "another file is hidden");
    assert_eq!(get("fov = auto\n", "none", &["pack"], "plain"), 1, "asked for");
    assert_eq!(get("fov = 100\n", "none", &["pack"], "plain"), 100);
    assert_eq!(get("", "none", &[], "plain"), 0, "who has a settings file keeps the game's own");
}

#[test]
fn the_menus_have_the_screens_size_unless_asked_for_the_original() {
    let (d, _) = parse("");
    assert!(d.menu_screen && d.summary().contains("menu_size=screen"), "{}", d.summary());
    let (s, w) = parse("menu_size = \"original\"\n");
    assert!(w.is_empty() && !s.menu_screen, "{w:?}");
    let (s, w) = parse("menu_size = \"big\"\n");
    assert!(s.menu_screen && w.len() == 1, "{w:?}");
}

#[test]
fn the_menus_keep_their_shape_unless_asked_to_fill_the_screen() {
    let (d, _) = parse("");
    assert!(!d.menu_fill && d.summary().contains("menu_fill=false"), "{}", d.summary());
    let (s, w) = parse("menu_fill = true\n");
    assert!(w.is_empty() && s.menu_fill && s.to_json()["menu_fill"] == true, "{w:?}");
}
