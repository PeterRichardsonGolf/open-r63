//! The gear rose under the rose UX standard, opened in Banking House with the key a player has
//! (F8 bound to `SmartGearRose`). The rose logs its labels when it opens
//! (`[SmartTarget] gear rose labels: ...`), so the test reads the log. Game-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("F8", "SmartGearRose")];

#[test]
fn the_gear_rose_opens_with_primary_and_secondary_labels() {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("the_gear_rose_opens_with_primary_and_secondary_labels", &why);
        return;
    }
    let r = common::run_with("smart-gear-rose", include_str!("scripts/smart_gear_rose.txt"), false, (640, 480), BINDS);
    let lines = r.lines("[SmartTarget] gear rose labels:");
    assert_eq!(lines.len(), 1, "the rose opened once and logged its labels:\n{}", r.lines("[SmartTarget]").join("\n"));
    let l = lines[0];
    // Main level: top | right | bottom | left, then the Equipment submenu (left | right).
    let main = l.split_once("gear rose labels:").expect("labels").1.split("||").next().unwrap();
    let parts: Vec<&str> = main.split('|').map(str::trim).collect();
    assert_eq!(parts.len(), 4, "four main entries: {l}");
    assert!(parts[0].starts_with("Primary: ") && parts[0].len() > 9, "top is Primary: <name>: {l}");
    assert!(parts[2].starts_with("Secondary: ") && parts[2].len() > 11, "bottom is Secondary: <name>: {l}");
    assert!(parts[3].starts_with("Night Vision: "), "left is Night Vision: {l}");
    assert!(!parts[1].is_empty(), "right is Equipment > or a gadget: {l}");
    assert!(!l.contains("Gadget / NV"), "the old left submenu is gone: {l}");
}
