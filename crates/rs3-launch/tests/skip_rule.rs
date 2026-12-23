//! `RS3_REQUIRE_GAME=1` turns a skipped game test into a failure that says what is missing. Alone in this
//! file: it sets the variable.

mod common;

#[test]
fn a_skip_is_a_failure_when_the_game_is_required() {
    // SAFETY: the only test of this process.
    unsafe { std::env::remove_var("RS3_REQUIRE_GAME") };
    common::skipped("a test", "no game");
    // SAFETY: as above.
    unsafe { std::env::set_var("RS3_REQUIRE_GAME", "1") };
    let e = std::panic::catch_unwind(|| common::skipped("a test", "no game")).unwrap_err();
    let why = e.downcast_ref::<String>().expect("a message");
    assert_eq!(why, "RS3_REQUIRE_GAME=1 but a test cannot run: no game");
}
