//! The gun rose's sight flip (Switch Sight / Flip Magnifier) only holds Alt past the sight's
//! hold delay. It must never call AltFire: the pack's laser guns toggle their laser in AltFire
//! whenever the player is not aimed, so a flip from the hip would flip the laser too.
//!
//! Two checks. The source check always runs. The bytecode check reads a compiled package named by
//! `RS3_SMARTTARGET_PKG` (built with `mods-src/smart-target/build.sh`) and is skipped without it.

use std::path::PathBuf;

use ue_package::{ObjRef, Package};

const SOURCE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetGunRose.uc");

/// The text of `function <name>(` up to its closing brace in column 0.
fn function_body<'a>(src: &'a str, name: &str) -> &'a str {
    // `function Name(` or with a return type: `function bool Name(`.
    let start = ["", "bool ", "string ", "int "]
        .iter()
        .find_map(|ty| src.find(&format!("function {ty}{name}(")))
        .unwrap_or_else(|| panic!("no {name} in the rose source"));
    let rest = &src[start..];
    &rest[..rest.find("\n}").expect("function end")]
}

#[test]
fn the_sight_flip_source_does_not_call_alt_fire() {
    let flip = function_body(SOURCE, "AltHold");
    assert!(flip.contains("bAltFire = 1"), "the flip must hold Alt:\n{flip}");
    assert!(!flip.contains("AltFire("), "the flip must not call AltFire:\n{flip}");
    // Control: the laser entry does call it, so the check above can fail.
    assert!(function_body(SOURCE, "ToggleLaser").contains("AltFire("));
}

/// An Alt tap is let go by a time deadline, not a tick count: the optics add each tick's Delta to
/// the press time and call a hold at `AltHoldDelay` (0.2 s), so four ticks at 25 fps or one slow
/// frame would turn a tap (Zoom Level, Cycle Reticle, Thermal) into Switch Sight.
#[test]
fn an_alt_tap_is_released_by_a_time_deadline_below_the_hold_delay() {
    let press = function_body(SOURCE, "AltPressRelease");
    let tick = function_body(SOURCE, "Tick");
    let deadline = press
        .lines()
        .find(|l| l.contains("m_fAltTapAt =") && l.contains("TimeSeconds"))
        .unwrap_or_else(|| panic!("the tap needs a TimeSeconds deadline:\n{press}"));
    let secs: f32 = deadline.rsplit('+').next().unwrap().trim().trim_end_matches(';').parse().expect("deadline seconds");
    assert!((0.03..=0.12).contains(&secs), "deadline {secs} s must be under the 0.2 s hold delay, over a tick");
    assert!(!press.contains("m_iAltRelease = 4"), "no tick count:\n{press}");
    // The release is gated on the clock and waits at least one tick for the press to register.
    assert!(tick.contains("m_fAltTapAt") && tick.contains("TimeSeconds >= m_fAltTapAt"), "{tick}");
    assert!(press.contains("m_iAltRelease = 1"), "one tick for the press:\n{press}");
}

/// UE compact index bytes of `v` (negative values set the sign bit).
fn compact(v: i32) -> Vec<u8> {
    let mut m = v.unsigned_abs();
    let sign = if v < 0 { 0x80 } else { 0 };
    let mut out = Vec::new();
    if m < 0x40 {
        out.push(sign | m as u8);
        return out;
    }
    out.push(sign | 0x40 | (m & 0x3F) as u8);
    m >>= 6;
    while m >= 0x80 {
        out.push(0x80 | (m & 0x7F) as u8);
        m >>= 7;
    }
    out.push(m as u8);
    out
}

/// Whether the function's bytecode calls `AltFire`: a virtual call (0x1B, name index) or a final
/// call (0x1C, import reference to a function of that name).
fn calls_alt_fire(pkg: &Package, func: &str) -> bool {
    let idx = pkg.find_export(func).unwrap_or_else(|| panic!("no export {func}"));
    let data = pkg.export_data(idx);
    let mut needles: Vec<Vec<u8>> = Vec::new();
    for (n, e) in pkg.names.iter().enumerate() {
        if e.name.eq_ignore_ascii_case("AltFire") {
            needles.push([vec![0x1B], compact(n as i32)].concat());
        }
    }
    for i in 0..pkg.imports.len() {
        if pkg.object_name(ObjRef::Import(i)).eq_ignore_ascii_case("AltFire") {
            needles.push([vec![0x1C], compact(-(i as i32 + 1))].concat());
        }
    }
    needles.iter().any(|n| data.windows(n.len()).any(|w| w == n.as_slice()))
}

#[test]
fn the_sight_flip_bytecode_does_not_call_alt_fire() {
    let Some(path) = std::env::var_os("RS3_SMARTTARGET_PKG").map(PathBuf::from) else { return };
    let pkg = Package::open(&path).expect("open the compiled SmartTarget.u");
    assert!(calls_alt_fire(&pkg, "ToggleLaser"), "control: the laser entry calls AltFire");
    assert!(!calls_alt_fire(&pkg, "AltHold"), "the sight flip calls AltFire");
}

/// Canted sights are off (too buggy; the pack's guide itself calls them
/// glitchy). The rose must never send the pack's `modweapon` command, which bolts a canted red dot
/// (`modweapon 1`) or canted irons (`modweapon 0`) onto the sight.
#[test]
fn the_gun_rose_never_adds_a_canted_sight() {
    let code: String = SOURCE
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!code.to_ascii_lowercase().contains("modweapon"), "the rose still sends modweapon");
    assert!(!code.contains("\"Backup Red Dot\""), "the rose still offers Backup Red Dot");
    // Control: the other optics entries are still there, so the stripping above kept the code.
    assert!(code.contains("AltTapLabel()") && code.contains("SwitchLabel()"));
}

const DOOR_ROSE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetDoorRose.uc");

/// The door rose's Ease runs for a duration, not for a number of frames: `Tick` banks `Delta` in
/// an accumulator and takes one step per `1 / m_fEaseRate` seconds banked, a few at most per tick
/// (a hitch must not burst the door), with the same 12 steps in total (0.2 s at 60 fps).
#[test]
fn the_door_rose_ease_is_paced_by_elapsed_time() {
    let tick = function_body(DOOR_ROSE, "Tick");
    assert!(tick.contains("m_fEaseAcc += Delta"), "Tick must bank the elapsed time:\n{tick}");
    assert!(tick.contains("while"), "Tick must catch up on a slow frame:\n{tick}");
    assert!(tick.contains("m_iEaseCatchUp"), "the catch-up must be bounded:\n{tick}");
    assert!(DOOR_ROSE.contains("m_fEaseRate=60"), "steps per second, 12 steps = 0.2 s at 60 fps");
    let fire = function_body(DOOR_ROSE, "Fire");
    assert!(fire.contains("m_iEaseSteps = 12"), "the total step count is unchanged:\n{fire}");
    assert!(fire.contains("m_fEaseAcc = "), "each Ease starts with an empty bank:\n{fire}");
    // The bank is checked against the step time before each step: no step per tick as before.
    let steps_per_tick = tick.matches("GraduallyOpenDoor").count();
    assert_eq!(steps_per_tick, 1, "{tick}");
}

const GEAR_ROSE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetGearRose.uc");

/// The gear rose's code with its comments cut.
fn gear_code() -> String {
    GEAR_ROSE.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// Night Vision is equipment, so it sits on the gear rose. It is the same call
/// the key makes (the pawn's `ToggleNightVision` exec), shown as "Night Vision: On/Off", and hidden
/// while the game would refuse it (the heartbeat sensor is up: `m_bHeartBeatOn`).
#[test]
fn the_gear_rose_toggles_night_vision_like_the_key_and_hides_it_when_refused() {
    let code = gear_code();
    assert!(code.contains("m_pawn.ToggleNightVision()"), "the rose must call the key's exec");
    assert!(code.contains("\"Night Vision: On\"") && code.contains("\"Night Vision: Off\""), "label shows state");
    assert!(code.contains("m_bActivateNightVision"), "the state label reads the pawn's flag");
    let ok = function_body(&code, "NightVisionOk");
    assert!(ok.contains("m_bHeartBeatOn"), "refused while the heartbeat sensor is up:\n{ok}");
}

/// Layout (rose UX standard, 2026-12-01): top "Primary: <name>", bottom "Secondary: <name>", left
/// Night Vision (a direct toggle, no submenu), right "Equipment >" (a submenu).
#[test]
fn the_gear_rose_labels_the_weapons_primary_and_secondary() {
    let code = gear_code();
    assert!(code.contains("\"Primary: \"") && code.contains("\"Secondary: \""), "weapon labels");
    assert!(!code.contains("Gadget / NV"), "the old left-slot submenu is gone");
    let text = function_body(&code, "ItemText");
    assert!(text.contains("m_WeaponShortName"), "the weapons show their short name:\n{text}");
}

#[test]
fn the_gear_rose_night_vision_is_a_direct_left_entry_with_no_submenu() {
    let code = gear_code();
    let has_sub = function_body(&code, "HasSub");
    assert!(!has_sub.contains("NightVision"), "Night Vision opens no submenu:\n{has_sub}");
    assert!(!has_sub.contains("iItem == 3"), "nothing on the left opens a submenu:\n{has_sub}");
    let text = function_body(&code, "ItemText");
    assert!(text.contains("iItem == 3") && text.contains("NightVisionText()") && text.contains("NightVisionOk()"), "{text}");
    let fire = function_body(&code, "Fire");
    assert!(fire.contains("iItem == 3") && fire.contains("ToggleNV()"), "left fires the toggle:\n{fire}");
}

#[test]
fn the_gear_rose_equipment_submenu_is_on_the_right_gadget_one_left_gadget_two_right() {
    let code = gear_code();
    assert!(code.contains("\"Equipment >\""), "the submenu label");
    let has_sub = function_body(&code, "HasSub");
    assert!(has_sub.contains("iItem == 1") && has_sub.contains("SlotOk(2)") && has_sub.contains("SlotOk(3)"), "{has_sub}");
    let text = function_body(&code, "ItemText");
    assert!(text.contains("iSub == 1"), "the right slot's submenu entries:\n{text}");
    let sub = &text[text.find("iSub == 1").unwrap()..];
    let sub = &sub[..sub.find("if (iSub != -1)").expect("main level follows the submenu")];
    let left = sub.find("iItem == 3").expect("submenu left");
    let right = sub.find("iItem == 1").expect("submenu right");
    assert!(sub[left..right].contains("GadgetText(2)"), "left is gadget one:\n{sub}");
    assert!(sub[right..].contains("GadgetText(3)"), "right is gadget two:\n{sub}");
    let fire = function_body(&code, "Fire");
    assert!(fire.contains("SwitchWeapon(3)") && fire.contains("SwitchWeapon(4)"), "gadgets are SwitchWeapon 3 and 4:\n{fire}");
}

#[test]
fn the_gear_rose_shows_a_single_gadget_directly_on_the_right() {
    let code = gear_code();
    let text = function_body(&code, "ItemText");
    let main = &text[text.find("if (iSub != -1)").expect("main level")..];
    // With no submenu, the right slot is gadget one, else gadget two, else empty.
    let one = main.find("GadgetText(2)").expect("gadget one directly");
    let two = main.find("GadgetText(3)").expect("gadget two directly");
    assert!(one < two, "gadget one is preferred when only one is usable:\n{main}");
    let fire = function_body(&code, "Fire");
    assert!(fire.contains("HasSub(1)"), "a submenu entry is not fired as a gadget:\n{fire}");
}

/// The compiled rose names "Equipment >" and still calls the pawn's `ToggleNightVision` (names the
/// package only holds if they are used).
#[test]
fn the_gear_rose_bytecode_names_toggle_night_vision() {
    let Some(path) = std::env::var_os("RS3_SMARTTARGET_PKG").map(PathBuf::from) else { return };
    let pkg = Package::open(&path).expect("open the compiled SmartTarget.u");
    assert!(
        pkg.names.iter().any(|e| e.name.eq_ignore_ascii_case("ToggleNightVision")),
        "SmartTarget.u never mentions ToggleNightVision"
    );
    let bytes = std::fs::read(&path).expect("read the package");
    // A string literal is stored as its bytes in the script's export data.
    assert!(bytes.windows(11).any(|w| w == b"Equipment >"), "SmartTarget.u has no \"Equipment >\" literal");
}

const ROSE_BASE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetRoseBase.uc");

/// The controls redesign's wheel rule (the HK416A5 + optics bug): a wheel only
/// offers entries that are valid for the gun and the moment, and an empty sub-wheel never opens
/// (and one that somehow opened closes). The gun rose offered "Optics" whenever the gun had an
/// optics-mod sight, but its submenu holds only the entries that sight allows in the current aim
/// state: on a LegacyHybrid from the hip, none. Picking it left an empty circle on screen.
#[test]
fn a_sub_wheel_with_no_entries_is_never_offered_and_never_opens() {
    let has_entries = function_body(ROSE_BASE, "SubHasEntries");
    assert!(has_entries.contains("ItemText(iItem, i)"), "an entry counts when its label is not empty:\n{has_entries}");
    // Every way into a submenu asks it.
    assert!(
        function_body(ROSE_BASE, "ItemHasSubMenu").contains("SubHasEntries(iItem)"),
        "a submenu entry with no entries is a plain, empty entry"
    );
    // The gun rose's Optics label is only shown when its submenu has something in it.
    let text = function_body(SOURCE, "ItemText");
    assert!(
        text.contains("HasOptics() && SubHasEntries(0)"),
        "Optics must not be offered when its submenu is empty:\n{text}"
    );
    // An empty submenu that is somehow open closes the rose instead of drawing an empty wheel.
    let reopen = function_body(ROSE_BASE, "Tick");
    assert!(reopen.contains("SubHasEntries(m_iReopenSub)"), "the reopen must check the submenu:\n{reopen}");
    // So does a rose with nothing at all to show (the aimed pistol).
    let display = function_body(ROSE_BASE, "DisplayMenu");
    assert!(display.contains("!AnyEntry()"), "an open with no entries closes at once:\n{display}");
    // Control: the label function the check reads still exists and still names Optics.
    assert!(text.contains("\"Optics\""));
}

const CA_SOURCE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");

/// The View shift layer and the team chips at the left edge are gone: the HUD draws neither, and no
/// key asks for them. The teams' state is still logged when it changes.
#[test]
fn the_hud_draws_no_shift_legend_and_no_team_chips() {
    for gone in ["DrawShiftLegend", "LegendGadget", "DrawChips", "ShiftHeld", "m_fChipUntil", "m_bChipsLogged", "[SmartTarget] chip\""] {
        assert!(!CA_SOURCE.contains(gone), "{gone} is still there");
    }
    let post = function_body(CA_SOURCE, "PostRender");
    assert!(post.contains("LogTeams();"), "the log line stays:\n{post}");
    let log = function_body(CA_SOURCE, "LogTeams");
    assert!(log.contains("log(\"[SmartTarget] chips:\" @ sSig)"), "{log}");
    assert!(!log.contains("Canvas") && !log.contains("C.Style"), "it draws nothing:\n{log}");
}

/// A hidden entry highlights nothing and fires nothing: no fall back to the entry before it (a left
/// flick with Night Vision hidden used to fire the bottom entry).
#[test]
fn a_hidden_entry_is_no_choice_and_never_falls_back_to_its_neighbour() {
    let f = function_body(ROSE_BASE, "SetMenuChoice");
    let code: String = f.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    assert!(!code.contains("SetMenuChoice(iChoice"), "no recursion to the neighbour:\n{f}");
    let tail = code.split("ItemExists(").nth(1).expect("the existence check");
    assert!(tail.contains("else") && tail.matches("m_iCurrentMnuChoice = -1").count() == 1, "a hidden entry sets -1:\n{f}");
}

/// The gear rose's label log lists the Equipment entries left then right, as the docs and the game
/// test read them (left is item 3 of the sub-wheel, right is item 1).
#[test]
fn the_gear_rose_logs_the_equipment_entries_left_then_right() {
    let f = function_body(GEAR_ROSE, "Opened");
    let l = f.find("ItemText(1, 3)").expect("left entry logged");
    let r = f.find("ItemText(1, 1)").expect("right entry logged");
    assert!(l < r, "left before right:\n{f}");
}

/// The mouse wheel steps through the entries that exist, skipping hidden ones (the stock rose steps
/// `SetMenuChoice(cur +- 1)`, which stops on a hidden entry now that a hidden entry is no choice).
#[test]
fn the_mouse_wheel_skips_hidden_entries_and_wraps() {
    let code = |f: &str| -> String { f.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n") };
    let step = code(function_body(ROSE_BASE, "WheelStep"));
    assert!(step.contains("ItemExists(m_iCurrentSubMnuChoice"), "only existing entries:\n{step}");
    assert!(step.contains("m_iCurrentMnuChoice = ") && step.contains("> 3") && step.contains("< 0"), "wraps:\n{step}");
    assert!(step.contains("= 4") && step.contains("= -1"), "no choice starts from the end it enters:\n{step}");
    let state = ROSE_BASE.split("state MenuDisplayed").nth(1).expect("the MenuDisplayed state");
    let key = code(function_body(state, "KeyEvent"));
    for k in ["IK_MouseWheelUp", "IK_MouseWheelDown"] {
        assert!(key.contains(k), "{k} is handled in the state:\n{key}");
    }
    assert!(key.contains("WheelStep(1)") && key.contains("WheelStep(-1)") && key.contains("IST_Press"), "{key}");
    // The wheel is handled before the stock key handling.
    assert!(key.find("WheelStep").unwrap() < key.find("Super.KeyEvent").unwrap(), "{key}");
}
