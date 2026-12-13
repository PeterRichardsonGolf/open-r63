//! The Search order when every sector a team could pick is on cool-down (play bug 2026-12-05:
//! green team is holding on search and there is 3 terrorists left; the team re-picked its last,
//! stalled sector every 60 s and stood still in between). It must start the revisit pass instead of
//! standing idle. Game-gated: needs `RS3_SMART_TARGET_LAYER`, see `common/mod.rs`.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("I", "Search_EX"), ("K", "SearchCoolAll_EX")];

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_search_cooled", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_with("search-cooled", include_str!("scripts/search_cooled.txt"), false, (640, 480), BINDS))
    })
    .as_ref()
}

#[test]
fn a_team_with_every_sector_cooled_starts_the_revisit_pass() {
    let Some(r) = mission() else { return };
    let after: Vec<&str> = r.log.lines().skip_while(|l| !l.contains("[SearchTest] cool_all")).collect();
    assert!(!after.is_empty(), "the aid never ran:\n{}", r.log.lines().filter(|l| l.contains("[Search")).collect::<Vec<_>>().join("\n"));
    let search: Vec<&&str> = after.iter().filter(|l| l.contains("[Search] search_")).collect();
    assert!(
        search.iter().any(|l| l.contains("search_revisit")),
        "no revisit pass after every sector cooled down:\n{}",
        search.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n")
    );
}
