//! The smart command never fails silently: every refusal and every ignored key press leaves a
//! log line, so a pad press can be matched against the game log (the pad's `events.jsonl` has the
//! press, the game log has the outcome).

const SOURCE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");

fn function_body<'a>(src: &'a str, name: &str) -> &'a str {
    let head = format!("function {name}(");
    let start = src.find(&head).unwrap_or_else(|| panic!("no {name}"));
    let rest = &src[start..];
    &rest[..rest.find("\n}").expect("function end")]
}

#[test]
fn every_early_return_of_the_smart_command_logs_its_reason() {
    let body = function_body(SOURCE, "SmartCommandNow");
    let head = &body[..body.find("Q = m_Player.m_CurrentCircumstantialAction").expect("the query read")];
    assert_eq!(head.matches("return;").count(), 3, "player/pawn/team guard, orders, menu:\n{head}");
    assert!(head.contains("smart command refused: cannot issue team orders"), "{head}");
    assert!(head.contains("smart command refused: a rose or menu is open"), "{head}");
}

#[test]
fn a_press_ignored_for_a_missing_release_is_logged() {
    let start = SOURCE.find("function bool KeyEvent(").expect("KeyEvent");
    let body = &SOURCE[start..start + SOURCE[start..].find("\n}").unwrap()];
    assert!(body.contains("smart command key ignored"), "{body}");
}

#[test]
fn the_team_rose_draws_no_fast_move_badge() {
    // take the fast-move icon off the team action rose. ECT's own centre icon
    // for a plain fast move is ECT's and stays; SmartTarget draws no badge of its own.
    let code: String = SOURCE
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!code.contains("DrawFastMove"), "the badge draw is still called");
    assert!(!code.contains("TeamMoveToFast"), "the badge still loads ECT's fast-move icon");
    assert!(!code.contains("m_FastIcon"), "the badge's icon variable is still there");
}
