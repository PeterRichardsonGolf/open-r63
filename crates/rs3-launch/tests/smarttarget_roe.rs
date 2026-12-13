//! ROE in the team rose's left sector (rose UX standard, "Team rose: ROE"): a new id in
//! `SmartTargetAdv`, slot 3 filled in `SmartTargetCA.AddAdvEntries` in place of Hold / Follow, and
//! the pick calling the game's own `RulesOfEngagement()`. Source-level checks of the wiring; the
//! scripted rose test (`game_smart_roe.rs`) checks it running.

const ADV: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetAdv.uc");
const CA: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");

/// The text of `function <...> <name>(` up to its closing brace in column 0.
fn function_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = ["", "bool ", "string ", "int "]
        .iter()
        .find_map(|ty| src.find(&format!("function {ty}{name}(")))
        .unwrap_or_else(|| panic!("no {name} in the source"));
    let rest = &src[start..];
    &rest[..rest.find("\n}").expect("function end")]
}

#[test]
fn roe_has_its_own_id_that_is_ours_and_labelled_with_the_live_mode() {
    assert!(ADV.contains("const ROE_ID"), "ROE_ID missing");
    let decl = ADV.lines().find(|l| l.starts_with("const ROE_ID")).expect("const line");
    assert_eq!(decl.split(['=', ';']).nth(1).map(str::trim), Some("242"), "the id is 242: {decl}");
    assert!(function_body(ADV, "IsOurId").contains("ROE_ID"), "IsOurId must accept the ROE id");
    let label = function_body(ADV, "Label");
    assert!(label.contains("case ROE_ID"), "Label has a case for ROE:\n{label}");
    assert!(label.contains("\"ROE: \""), "the label is `ROE: <value>`:\n{label}");
    let text = function_body(ADV, "RoeText");
    assert!(text.contains("m_eMovementMode"), "the value is read live:\n{text}");
    for v in ["Assault", "Infiltrate", "Recon"] {
        assert!(text.contains(v), "{v} missing:\n{text}");
    }
    assert!(text.contains("m_TeamManager"), "guards a missing team manager:\n{text}");
}

#[test]
fn roe_takes_slot_three_from_hold_follow_and_is_hidden_without_a_team() {
    let add = function_body(CA, "AddAdvEntries");
    assert!(add.contains("RoeId()"), "slot 3 is ROE:\n{add}");
    assert!(add.contains("m_TeamManager"), "no ROE without a team manager:\n{add}");
    let guard = add.find("iTeamActionIDList[3] == 0").unwrap_or_else(|| panic!("only when slot 3 is empty (never on doors):\n{add}"));
    let assign = add[guard..].find("iTeamActionIDList[3] = ").expect("slot 3 is filled") + guard;
    assert!(add[assign..].contains("RoeId()"), "slot 3 gets the ROE id:\n{add}");
}

#[test]
fn the_pick_runs_the_games_rules_of_engagement() {
    let perform = function_body(CA, "PerformCircumstantialAction");
    let at = perform.find("RoeId()").expect("the pick handles the ROE id");
    assert!(perform[at..].contains("m_Player.RulesOfEngagement()"), "calls the game's exec:\n{perform}");
}

#[test]
fn the_rose_draws_the_live_label() {
    let draw = function_body(CA, "DrawTeamActionMnu");
    assert!(draw.contains("Label(Id, m_Player)"), "the label gets the player for the live value:\n{draw}");
}

/// A flick picks a sector only when the game's `IsValidMenuChoice` accepts it, and it reads the
/// query's slots at that moment (before the draw that adds our entries): without this the flick to
/// ROE (or Cover Here) falls back to the sector next to it.
#[test]
fn a_flick_to_our_sector_is_accepted_because_our_entries_are_present_at_the_pick() {
    let valid = function_body(CA, "IsValidMenuChoice");
    assert!(valid.contains("AddAdvEntries("), "our entries are added before the game checks the slot:\n{valid}");
    assert!(valid.contains("Super.IsValidMenuChoice("), "the game's own check still decides:\n{valid}");
}

/// ROE is in every rose whose left sector is free, not only the floor's (the spec's ladder, hostage,
/// bomb, device, window and Rainbow roses). Doors are excluded by what the target is: a rotating door
/// treated as a window has an empty slot 3 too. Cover Here stays on the floor.
#[test]
fn roe_reaches_every_free_left_sector_except_a_doors_and_cover_stays_on_the_floor() {
    let add = function_body(CA, "AddAdvEntries");
    assert!(!add.contains("aQueryTarget != m_Player"), "the floor-only early return is gone:\n{add}");
    assert!(add.contains("R6IORotatingDoor"), "doors are excluded by class:\n{add}");
    let roe = add.lines().position(|l| l.contains("iTeamActionIDList[3] = ")).expect("ROE assignment");
    let lines: Vec<&str> = add.lines().collect();
    let guard = lines[..roe].iter().rev().find(|l| l.contains("if (")).expect("ROE guard");
    assert!(guard.contains("iTeamActionIDList[3] == 0") && guard.contains("m_TeamManager != None"), "no team, no ROE: {guard}");
    assert!(add.contains("R6IORotatingDoor") && add.find("R6IORotatingDoor") < add.find("iTeamActionIDList[3] = "), "door check before ROE:\n{add}");
    let cover = lines.iter().position(|l| l.contains("iTeamActionIDList[2] = ")).expect("cover");
    assert!(lines[..cover].iter().rev().take(2).any(|l| l.contains("m_Player")), "Cover Here stays floor-only:\n{add}");
}

/// The Hold / Follow rose entry is gone (id 241); `Hold_EX` stays in the commands and on the pad.
#[test]
fn the_hold_follow_rose_entry_is_gone() {
    assert!(!ADV.contains("HOLDEX") && !ADV.contains("HoldExId") && !ADV.contains("Hold / Follow"), "Adv still has the entry");
    assert!(!CA.contains("HoldExId"), "the pick handler is gone");
    assert!(include_str!("../../../mods-src/smart-target/Classes/SmartTargetCmds.uc").contains("function Hold("), "Hold stays");
}
