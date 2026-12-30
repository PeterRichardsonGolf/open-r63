//! What the player calls the functions in the game's own Options, and what each does, for the question
//! before a key is taken from one.

use rs3_pad::Input;

/// `(action, name, what it does)`: the ones for a mission, in the order of the game's list.
const NAMES: [(&str, &str, &str); 53] = [
    ("MoveForward", "Move Forward", "you walk forward"),
    ("MoveBackward", "Move Backward", "you walk backward"),
    ("StrafeLeft", "Step Left", "you step to the left"),
    ("StrafeRight", "Step Right", "you step to the right"),
    ("PeekLeft", "Lean Left", "you lean to the left"),
    ("PeekRight", "Lean Right", "you lean to the right"),
    ("RaisePosture", "Stand Up", "you stand up one step"),
    ("LowerPosture", "Crouch or Lie Down", "you go down one step"),
    ("Run", "Run", "you run"),
    ("FluidPosture", "Smooth Crouch", "you set your height and lean with the mouse"),
    ("Reload", "Reload", "you load a new magazine"),
    ("PrimaryWeapon", "Primary Weapon", "you take your main gun"),
    ("SecondaryWeapon", "Secondary Weapon", "you take your side arm"),
    ("GadgetOne", "First Gadget", "you take your first gadget"),
    ("GadgetTwo", "Second Gadget", "you take your second gadget"),
    ("ChangeRateOfFire", "Fire Mode", "your gun changes between single shots and bursts"),
    ("PrimaryFire", "Fire", "you shoot"),
    ("SecondaryFire", "Second Fire", "your gun or gadget does its second function"),
    ("Zoom", "Aim", "you look through the sight"),
    ("InventoryMenu", "Inventory", "the wheel of what you carry opens"),
    ("GoCodeAlpha", "Go Code Alpha", "you give the go code Alpha"),
    ("GoCodeBravo", "Go Code Bravo", "you give the go code Bravo"),
    ("GoCodeCharlie", "Go Code Charlie", "you give the go code Charlie"),
    ("GoCodeZulu", "Go Code Zulu", "you give the go code Zulu"),
    ("RulesOfEngagement", "Rules of Engagement", "your team changes when it may shoot"),
    ("SkipDestination", "Skip Waypoint", "your team goes on to its next waypoint"),
    ("ToggleAllTeamsHold", "All Teams Hold", "all teams stop or go on"),
    ("ToggleTeamHold", "Team Hold", "your team stops or goes on"),
    ("ToggleSniperControl", "Sniper Control", "your sniper may shoot, or not"),
    ("GraduallyOpenDoor", "Open Door Slowly", "a door opens a little"),
    ("GraduallyCloseDoor", "Close Door Slowly", "a door closes a little"),
    ("SpeedUpDoor", "Faster Door", "a door moves faster"),
    ("Action", "Action", "you open, climb, defuse and give orders"),
    ("ToggleNightVision", "Night Vision", "your goggles go on or off"),
    ("NextTeam", "Next Team", "you change to the next team"),
    ("PreviousTeam", "Previous Team", "you change to the team before"),
    ("NextMember", "Next Member", "you change to the next one of your team"),
    ("PreviousMember", "Previous Member", "you change to the one before in your team"),
    ("ToggleMap", "Map", "the map shows or goes away"),
    ("MapZoomIn", "Map Zoom In", "the map gets larger"),
    ("MapZoomOut", "Map Zoom Out", "the map gets smaller"),
    ("OperativeSelector", "Operative Selector", "you pick whom you play"),
    ("ToggleGameStats", "Game Statistics", "the table of players shows"),
    ("Talk", "Talk", "you write to all players"),
    ("TeamTalk", "Team Talk", "you write to your team"),
    ("DrawingTool", "Drawing Tool", "you draw on the map in multiplayer"),
    ("PreRecMessages", "Recorded Messages", "the menu of spoken messages opens in multiplayer"),
    ("VotingMenu", "Voting Menu", "the menu for votes opens in multiplayer"),
    ("Console", "Console", "the game's command line opens"),
    ("ToggleAutoAim", "Auto-Aim", "the help with aiming changes"),
    ("Shot", "Game Screenshot", "the game saves a picture of its own"),
    ("ShowCompleteHud", "Full Display", "all of the display shows"),
    // Not in the Options, but in the game's own profile.
    ("TeamsStatus", "Team Status", "the state of all teams shows"),
];

/// The name of the action and what it does, for one of the game's.
pub fn of(action: &str) -> Option<(&'static str, &'static str)> {
    NAMES.iter().find(|(a, ..)| a.eq_ignore_ascii_case(action)).map(|&(_, name, does)| (name, does))
}

/// The first line of the question: whose key `input` is.
pub fn whose(input: Input, action: &str) -> String {
    let key = input.shown();
    match of(action) {
        Some((name, does)) => format!("{key} is the game's key for {name}: {does}."),
        None => format!("{key} is the pack's key for `{action}`."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1.60 `R6MenuOptionsControls`, without planning.
    const OPTIONS: &str = "MoveForward MoveBackward StrafeLeft StrafeRight PeekLeft PeekRight RaisePosture \
        LowerPosture Run FluidPosture Reload PrimaryWeapon SecondaryWeapon GadgetOne GadgetTwo ChangeRateOfFire \
        PrimaryFire SecondaryFire Zoom InventoryMenu GoCodeAlpha GoCodeBravo GoCodeCharlie GoCodeZulu \
        RulesOfEngagement SkipDestination ToggleAllTeamsHold ToggleTeamHold ToggleSniperControl GraduallyOpenDoor \
        GraduallyCloseDoor SpeedUpDoor Action ToggleNightVision NextTeam PreviousTeam NextMember PreviousMember \
        ToggleMap MapZoomIn MapZoomOut OperativeSelector ToggleGameStats Talk TeamTalk DrawingTool PreRecMessages \
        VotingMenu Console ToggleAutoAim Shot ShowCompleteHud";

    #[test]
    fn every_function_in_the_games_options_has_a_name() {
        for action in OPTIONS.split_whitespace() {
            assert!(of(action).is_some(), "{action}");
        }
        let mut names: Vec<&str> = NAMES.iter().map(|n| n.1).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), NAMES.len(), "no name twice");
    }

    #[test]
    fn the_question_names_the_use_of_the_key() {
        let r = Input::from_ini_name("R").unwrap();
        assert_eq!(whose(r, "toggleteamhold"), "R is the game's key for Team Hold: your team stops or goes on.");
        assert_eq!(whose(r, "rmr"), "R is the pack's key for `rmr`.");
    }
}
