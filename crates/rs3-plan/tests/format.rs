//! Format tests on bytes built by hand (no game files).

use rs3_plan::{Plan, PlanError};

/// Compact index as the engine writes it (enough for lengths below 64).
fn s(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return vec![0];
    }
    let mut v = vec![(text.len() + 1) as u8];
    v.extend(text.bytes());
    v.push(0);
    v
}

fn i(n: i32) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}

fn f(n: f32) -> Vec<u8> {
    n.to_le_bytes().to_vec()
}

/// One hand-built plan: Alpha has one operative and two waypoints, the others are empty.
fn sample() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(i(7));
    b.extend(s("Embassy"));
    b.extend(s("Terrorist Hunt"));
    b.extend(i(0)); // current team
    // team 0: one operative
    b.extend(i(1));
    b.extend(i(25)); // operative id
    for name in [
        "R6Description.R6DescMediumWinterCamo",
        "R6Description.R6DescAssaultFAL",
        "R6Description.R6DescPistol92FS",
        "FMJ",
        "FMJ",
        "",
        "",
        "R6Description.R6DescFlashBangGadget",
        "",
        "ID_ASSAULT",
    ] {
        b.extend(s(name));
    }
    // planning: start point 0, 2 nodes, current node 1
    b.extend(i(0));
    b.extend(i(2));
    b.extend(i(1));
    for (x, mode, action_type) in [(10.0f32, 0u8, 0u8), (20.5, 2, 2)] {
        b.extend(f(x));
        b.extend(f(-3.0));
        b.extend(f(4.25));
        b.extend([mode, 1, 0, action_type]); // mode, speed, action, action type
        b.extend(i(0)); // milestone number
        b.extend([0u8; 24]); // direction + rotation
        b.extend(i(100));
        b.extend(i(100));
        b.extend([0xd7, 0x40, 0x33, 0xff]);
    }
    // teams 1 and 2: empty
    for start in [1, 2] {
        b.extend(i(0));
        b.extend(i(start));
        b.extend(i(0));
        b.extend(i(-1));
    }
    b
}

#[test]
fn parses_hand_built_plan() {
    let plan = Plan::parse(&sample()).unwrap();
    assert_eq!(plan.version, 7);
    assert_eq!(plan.map, "Embassy");
    assert_eq!(plan.game_type, "Terrorist Hunt");
    assert_eq!(plan.teams[0].operatives.len(), 1);
    assert_eq!(plan.teams[0].operatives[0].id, 25);
    assert_eq!(plan.teams[0].operatives[0].speciality, "ID_ASSAULT");
    let wp = &plan.teams[0].waypoints;
    assert_eq!(wp.len(), 2);
    assert_eq!(wp[1].position.x, 20.5);
    assert_eq!(wp[1].mode.name(), Some("recon"));
    assert_eq!(wp[1].go_code(), Some("alpha"));
    assert_eq!(plan.teams[0].current_node, 1);
    assert_eq!(plan.teams[2].current_node, -1);
}

#[test]
fn round_trips_bytes() {
    let bytes = sample();
    assert_eq!(Plan::parse(&bytes).unwrap().to_bytes().unwrap(), bytes);
}

#[test]
fn round_trips_through_json() {
    let bytes = sample();
    let plan = Plan::parse(&bytes).unwrap();
    let json = serde_json::to_string(&plan).unwrap();
    let back: Plan = serde_json::from_str(&json).unwrap();
    assert_eq!(back.to_bytes().unwrap(), bytes);
}

#[test]
fn rejects_truncated_and_trailing() {
    let bytes = sample();
    assert!(matches!(
        Plan::parse(&bytes[..bytes.len() - 1]),
        Err(PlanError::Truncated { .. })
    ));
    let mut more = bytes.clone();
    more.push(0);
    assert!(matches!(
        Plan::parse(&more),
        Err(PlanError::TrailingBytes { .. })
    ));
}

#[test]
fn rejects_other_versions() {
    let mut bytes = sample();
    bytes[0] = 9;
    assert!(matches!(
        Plan::parse(&bytes),
        Err(PlanError::UnsupportedVersion(9))
    ));
}

#[test]
fn unicode_strings_round_trip() {
    let mut plan = Plan::parse(&sample()).unwrap();
    plan.map = "Caf\u{e9} \u{4e2d}".into();
    let again = Plan::parse(&plan.to_bytes().unwrap()).unwrap();
    assert_eq!(again.map, plan.map);
}

#[test]
fn check_flags_problems() {
    let mut plan = Plan::parse(&sample()).unwrap();
    plan.teams[0].waypoints[0].position.x = f32::NAN;
    let wp = plan.teams[0].waypoints[1].clone();
    plan.teams[1].waypoints.push(wp);
    plan.teams[0].current_node = 9;
    let report = plan.check();
    let codes: Vec<_> = report.errors.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"position_not_finite"), "{codes:?}");
    assert!(codes.contains(&"current_node_out_of_range"), "{codes:?}");
    let warn: Vec<_> = report.warnings.iter().map(|d| d.code.as_str()).collect();
    assert!(warn.contains(&"team_without_operatives"), "{warn:?}");
    assert!(!report.ok());
    assert_eq!(report.go_codes.alpha, 2);
}

#[test]
fn spec_with_defaults_builds_a_valid_plan() {
    let spec = r#"{
        "map": "Embassy", "game_type": "Terrorist Hunt",
        "teams": [ { "operatives": [ { "armor": "A", "weapons": ["W", "P"] } ],
            "waypoints": [
              { "position": [1, 2, 3] },
              { "position": {"x": 4, "y": 5, "z": 6}, "mode": "infiltrate", "speed": "cautious",
                "action": "breach", "go_code": "bravo" } ] } ]
    }"#;
    let plan = Plan::from_spec(spec).unwrap();
    assert_eq!(plan.teams.len(), 3);
    let wp = &plan.teams[0].waypoints;
    assert_eq!(wp[1].mode.name(), Some("infiltrate"));
    assert_eq!(wp[1].action_type.name(), Some("go_code_b"));
    assert_eq!(wp[0].position.z, 3.0);
    assert_eq!(wp[0].color, [0xd7, 0x40, 0x33, 0xff]);
    assert!(plan.check().ok(), "{:?}", plan.check());
    Plan::parse(&plan.to_bytes().unwrap()).unwrap();
}

#[test]
fn spec_errors_are_specific() {
    let err = Plan::from_spec(r#"{"map":"M","game_type":"G","teams":[{"waypoints":[{"position":[1,2,3],"mode":"sprint"}]}]}"#)
        .unwrap_err();
    assert!(err.to_string().contains("sprint"), "{err}");
    let err = Plan::from_spec(
        r#"{"map":"M","game_type":"G","teams":[{"waypoints":[{"mode":"assault"}]}]}"#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("position"), "{err}");
    let err = Plan::from_spec(
        r#"{"map":"M","game_type":"G","teams":[{"waypoints":[{"position":[0,0,0],"go_code":"alpha","action_type":"milestone"}]}]}"#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("go_code"), "{err}");
}

#[test]
fn milestones_are_numbered_in_path_order() {
    let plan = Plan::from_spec(
        r#"{"map":"M","game_type":"G","teams":[{"waypoints":[
            {"position":[0,0,0],"action_type":"milestone"},
            {"position":[1,0,0]},
            {"position":[2,0,0],"action_type":"milestone"}]}]}"#,
    )
    .unwrap();
    let m: Vec<i32> = plan.teams[0]
        .waypoints
        .iter()
        .map(|w| w.milestone)
        .collect();
    assert_eq!(m, [1, 0, 2]);
}

#[test]
fn unknown_spec_fields_are_rejected() {
    let err = Plan::from_spec(
        r#"{"map":"M","game_type":"G","teams":[{"waypoints":[{"position":[0,0,0],"modee":"x"}]}]}"#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("modee"), "{err}");
}
