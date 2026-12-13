//! Tags with a per-team cap: a team can hold as many tags as it has
//! living members, each tag claims one member, so the tags still free are members less tags placed.
//! Numbered markers show each tag. One Banking House run: `DebugTagAll_EX` (K) tags every live
//! terrorist in turn, the first `cap` are placed and the rest refused; a second press takes them off.
//! Game-gated.

mod common;

const BINDS: &[(&str, &str)] = &[("K", "DebugTagAll_EX"), ("B", "Debug_EX")];

#[test]
fn a_team_holds_as_many_tags_as_it_has_living_members_and_refuses_the_rest() {
    if let Some(why) = common::skip_reason(false) {
        common::skipped("a_team_holds_as_many_tags_as_it_has_living_members", &why);
        return;
    }
    let r = common::run_with("smart-tags-cap", include_str!("scripts/smart_tags_cap.txt"), false, (640, 480), BINDS);
    let all = r.lines("[SmartTarget]");
    let cap_line = r.lines("tag cap ");
    assert!(!cap_line.is_empty(), "no cap logged:\n{}", all.iter().filter(|l| l.contains("tag")).cloned().collect::<Vec<_>>().join("\n"));
    let cap: usize = cap_line[0].split("tag cap ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(cap >= 2, "the team has members: {cap_line:?}");
    let placed = r.lines("tag placed ");
    assert_eq!(placed.len(), cap, "exactly the cap is placed: {placed:?}");
    for (i, l) in placed.iter().enumerate() {
        assert!(l.contains(&format!("tag placed {} of {cap}", i + 1)), "numbered in order: {l}");
    }
    assert!(!r.lines("tag refused: tags full").is_empty(), "the tag after the cap is refused");
    // A tag whose terrorist has died (the snipers shoot the tagged one) goes by itself, so the
    // second press removes at least one by hand and leaves none, and never tags a dead man.
    assert!(!r.lines("tag removed ").is_empty(), "a second press takes tags off");
    assert!(!r.lines("tags now 0").is_empty(), "and leaves none: {:?}", r.lines("tags now"));
    assert_eq!(r.lines("tag placed ").len(), cap, "the second press places nothing");
    assert!(!r.lines("tags free ").is_empty(), "the free count is logged");
}
