//! The fallback for a profile that still has Twi's console as the player console: the mod's commands
//! still work (a key bound to one of his names reaches the mod first), the mod never writes his
//! selection, and his selection icon is turned off (`NoHUDOverlays`) so it cannot draw over the mod's tags.
//!
//! Needs a layer folder `RS3_SMART_TARGET_LAYER_TWI`: the smart-target layer plus the pack's
//! `textures/AdvancedCommands.utx` and a `system/RavenShield.ini` with
//! `PlayerConsole=AdvancedCommands.AdvancedConsole`. `RS3_KEEP_TWI_CONSOLE=1` is set for the run so the
//! launcher does not retire that console. Skipped (loudly) without the folder.

mod common;

#[test]
fn twis_console_is_tamed_and_the_mods_commands_still_run() {
    if std::env::var("RS3_SKIP_GAME_TESTS").as_deref() == Ok("1") {
        common::skipped("twis_console_is_tamed", "RS3_SKIP_GAME_TESTS=1");
        return;
    }
    let Some(layer) = std::env::var_os("RS3_SMART_TARGET_LAYER_TWI") else {
        if std::env::var("RS3_REQUIRE_SMARTTARGET").as_deref() == Ok("1") {
            panic!("RS3_REQUIRE_SMARTTARGET=1 but RS3_SMART_TARGET_LAYER_TWI is not set");
        }
        common::skipped("twis_console_is_tamed", "RS3_SMART_TARGET_LAYER_TWI is not set (smart-target layer + AdvancedCommands.utx + a RavenShield.ini naming his console)");
        return;
    };
    // SAFETY: set before the run starts, in a test binary that runs this one test.
    unsafe {
        std::env::set_var("RS3_SMART_TARGET_LAYER", layer);
        std::env::set_var("RS3_KEEP_TWI_CONSOLE", "1");
    }
    let r = common::run_with(
        "smart-cmds-twi",
        include_str!("scripts/smart_cmds_twi.txt"),
        false,
        (640, 480),
        &[("J", "SelectTeam2_EX"), ("B", "Debug_EX"), ("K", "Hold_EX")],
    );
    assert!(
        !r.lines("selection icon is turned off").is_empty(),
        "Twi's console was not found active or not tamed:\n{}",
        r.lines("[SmartTarget]").join("\n")
    );
    assert!(!r.lines("] command SelectTeam2_EX ").is_empty() && !r.lines("group: selected team 2").is_empty(), "the mod's own command ran");
    assert!(!r.lines("group: hold toggled, now holding").is_empty(), "Hold_EX held the whole group");
    // The log line above is written only when the player's console `IsA('AdvancedConsole')`, so his console ran.
}
