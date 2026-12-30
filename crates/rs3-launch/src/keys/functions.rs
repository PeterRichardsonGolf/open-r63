//! The functions a player can give a key in the launcher. This table is the only place that says which
//! keys are the standard ones.

use rs3_pad::Input;
use rs3_pad::keys::Key;
use rs3_pad::layout::{AIM_KEY, PAD_HINT_KEY, REGROUP_KEY};

/// The page of the launcher's Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Menus & orders.
    Orders,
    Window,
}

/// Where the key is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// `[Engine.Input]` of the profile's `user.ini`.
    Input,
    /// `window` in the player's `keys.json`: our window reads it, the game never does.
    Window,
}

/// What a profile must play with to have the function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    SquadOrders,
    EctFixes,
}

/// Which inputs the function cannot have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refuses {
    /// What the pad needs, and the wheel.
    Usual,
    /// The right mouse button too.
    Menu,
    /// All that types something, or that the card of a test run uses.
    Window,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Function {
    /// The action in the section, and its name in the player's files.
    pub action: &'static str,
    pub page: Page,
    pub section: Section,
    pub label: &'static str,
    /// Its name inside a sentence: "weapon menu".
    pub sentence_name: &'static str,
    pub help: &'static str,
    /// The first of these that is free in the profile.
    pub standard: &'static [Key],
    refuses: Refuses,
    pub needs: Needs,
}

pub const RADIO_SILENCE: &str = "ToggleRadioSilence";
pub const FULLSCREEN: &str = "fullscreen";
pub const SCREENSHOT: &str = "screenshot";
pub const PANEL: &str = "panel";

/// All of them, in the order in which the pages show them.
pub const FUNCTIONS: [Function; 13] = [
    Function {
        action: "SmartTeamRose",
        page: Page::Orders,
        section: Section::Input,
        label: "Team menu",
        sentence_name: "team menu",
        help: "Opens the list of orders for your team. Press the key again to close it.",
        standard: &[Key::SingleQuote],
        refuses: Refuses::Menu,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartGunRose",
        page: Page::Orders,
        section: Section::Input,
        label: "Weapon menu",
        sentence_name: "weapon menu",
        help: "Opens the menu for your gun: fire mode, sights, light, laser and reload. Hold the key, look at an \
               entry, let go.",
        standard: &[Key::GreyStar],
        refuses: Refuses::Menu,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartGearRose",
        page: Page::Orders,
        section: Section::Input,
        label: "Gear menu",
        sentence_name: "gear menu",
        help: "Opens the menu for what you carry: guns, gadgets and night vision. Hold the key, look at an entry, \
               let go.",
        standard: &[Key::NumPad0, Key::GreyPlus],
        refuses: Refuses::Menu,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartGoRose",
        page: Page::Orders,
        section: Section::Input,
        label: "Go-code menu",
        sentence_name: "go-code menu",
        help: "Opens the page of all teams. Press the key again to close it. In multiplayer: the wheel of go codes, \
               while you hold the key.",
        standard: &[Key::F6],
        refuses: Refuses::Menu,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartCommand",
        page: Page::Orders,
        section: Section::Input,
        label: "Quick order",
        sentence_name: "quick order",
        help: "Gives the order that fits what you look at.",
        standard: &[Key::F5],
        refuses: Refuses::Usual,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartRoseCancel",
        page: Page::Orders,
        section: Section::Input,
        label: "Close menu",
        sentence_name: "close menu key",
        help: "Closes an open menu. Nothing is ordered.",
        standard: &[Key::F9],
        refuses: Refuses::Menu,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartPointAim",
        page: Page::Orders,
        section: Section::Input,
        label: "Point aiming",
        sentence_name: "point aiming",
        help: "Turns the gun at your side to aim past it. Press again to go back. Only in packs that have it.",
        standard: &[Key::GreySlash],
        refuses: Refuses::Usual,
        needs: Needs::SquadOrders,
    },
    Function {
        action: "SmartRoe",
        page: Page::Orders,
        section: Section::Input,
        label: "Rules of engagement",
        sentence_name: "rules of engagement",
        help: "Changes when your team may shoot.",
        standard: &[Key::NumPad4],
        refuses: Refuses::Usual,
        needs: Needs::SquadOrders,
    },
    Function {
        action: rs3_pad::layout::REGROUP_ACTION,
        page: Page::Orders,
        section: Section::Input,
        label: "Regroup on me",
        sentence_name: "regroup order",
        help: "Calls your team back to you.",
        standard: &[REGROUP_KEY],
        refuses: Refuses::Usual,
        needs: Needs::Nothing,
    },
    Function {
        action: RADIO_SILENCE,
        page: Page::Orders,
        section: Section::Input,
        label: "Radio silence",
        sentence_name: "radio silence",
        help: "Your team stops talking on the radio, or talks again.",
        standard: &[Key::NumPad8],
        refuses: Refuses::Usual,
        needs: Needs::EctFixes,
    },
    Function {
        action: FULLSCREEN,
        page: Page::Window,
        section: Section::Window,
        label: "Full screen or window",
        sentence_name: "full-screen switch",
        help: "Changes between the full screen and a window while you play. Alt+Enter always does the same.",
        standard: &[Key::F11],
        refuses: Refuses::Window,
        needs: Needs::Nothing,
    },
    Function {
        action: SCREENSHOT,
        page: Page::Window,
        section: Section::Window,
        label: "Screenshot",
        sentence_name: "screenshot",
        help: "Saves a picture, and a mark with the last seconds of the log and the sound. Use it the moment \
               something looks wrong.",
        standard: &[Key::F12],
        refuses: Refuses::Window,
        needs: Needs::Nothing,
    },
    Function {
        action: PANEL,
        page: Page::Window,
        section: Section::Window,
        label: "Info panel",
        sentence_name: "info panel",
        help: "Shows frame rate, sound and controller data over the game. Shift and this key: the small frame-rate \
               counter.",
        standard: &[Key::F10],
        refuses: Refuses::Window,
        needs: Needs::Nothing,
    },
];

/// The functions with a key in `section`.
pub fn of(section: Section) -> impl Iterator<Item = &'static Function> {
    FUNCTIONS.iter().filter(move |f| f.section == section)
}

/// The function that a line of `[Engine.Input]` runs.
pub fn of_action(action: &str) -> Option<&'static Function> {
    of(Section::Input).find(|f| f.action.eq_ignore_ascii_case(action))
}

/// The first standard key of the function `action` in this table.
pub fn standard(action: &str) -> Key {
    let f = FUNCTIONS.iter().find(|f| f.action == action);
    f.expect("a function of the table").standard[0]
}

/// The keys the window can have: they type nothing, and the card of a test run does not use them.
/// (F4 is the pad's.)
const WINDOW_KEYS: [Key; 18] = [
    Key::F1, Key::F2, Key::F3, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12,
    Key::Insert, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Pause, Key::ScrollLock,
];

impl Function {
    /// Why the function cannot have `input`, for the player. `None`: it can.
    pub fn refusal(&self, input: Input) -> Option<String> {
        if self.refuses == Refuses::Window {
            let can = matches!(input, Input::Key(k) if WINDOW_KEYS.contains(&k));
            return (!can).then(|| "Pick a key that types nothing, such as F8 or Scroll Lock.".into());
        }
        match input {
            Input::Key(k) if k == AIM_KEY || k == PAD_HINT_KEY => {
                Some(format!("Open-R63 needs {} for the controller. Press another key.", k.shown()))
            }
            Input::Key(Key::Escape) => Some("Esc closes our menus. Press another key.".into()),
            Input::Wheel(_) => Some("The wheel turns the entries of our menus. Press another key.".into()),
            Input::Mouse(0) => Some("The left mouse button picks in our menus. Press another key.".into()),
            Input::Mouse(1) if self.refuses == Refuses::Menu => {
                Some("The right mouse button picks in our menus. Press another key.".into())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::readers;

    /// The table of the spec, section 4 and 6.
    #[test]
    fn the_standard_keys_are_the_ones_of_the_spec() {
        let want: [(&str, &[&str]); 13] = [
            ("SmartTeamRose", &["SingleQuote"]),
            ("SmartGunRose", &["GreyStar"]),
            ("SmartGearRose", &["NumPad0", "GreyPlus"]),
            ("SmartGoRose", &["F6"]),
            ("SmartCommand", &["F5"]),
            ("SmartRoseCancel", &["F9"]),
            ("SmartPointAim", &["GreySlash"]),
            ("SmartRoe", &["NumPad4"]),
            ("RegroupOnMe", &["0"]),
            ("ToggleRadioSilence", &["NumPad8"]),
            ("fullscreen", &["F11"]),
            ("screenshot", &["F12"]),
            ("panel", &["F10"]),
        ];
        let got: Vec<(&str, Vec<&str>)> =
            FUNCTIONS.iter().map(|f| (f.action, f.standard.iter().map(|k| k.ini_name()).collect())).collect();
        assert_eq!(got, want.map(|(a, k)| (a, k.to_vec())));
    }

    #[test]
    fn no_key_is_a_standard_twice_and_each_function_can_have_its_own() {
        let mut all = Vec::new();
        for f in &FUNCTIONS {
            for &k in f.standard {
                assert!(!all.contains(&k), "{k:?}");
                assert_eq!(f.refusal(Input::Key(k)), None, "{}", f.action);
                all.push(k);
            }
        }
        for k in rs3_pad::layout::OUTER_KEYS.into_iter().chain([AIM_KEY, PAD_HINT_KEY]) {
            assert!(!all.contains(&k), "{k:?} carries something of the pad");
        }
    }

    /// Our first standard keys must not do a second thing in a pack. (The panel's F10 is older.)
    #[test]
    fn no_first_standard_key_is_read_by_a_pack_in_play() {
        for f in of(Section::Input) {
            let read = readers::of(Input::Key(f.standard[0])).find(|r| r.amber);
            assert_eq!(read, None, "{}", f.action);
        }
    }

    #[test]
    fn what_only_the_pad_uses_is_not_in_the_table() {
        let internal = ["SmartAim", "SmartPadHint", "SmartShiftHeld"];
        for action in internal.into_iter().chain(rs3_pad::layout::OUTER_ACTIONS) {
            assert_eq!(of_action(action), None, "{action}");
        }
        assert_eq!(of_action("smartgunrose").map(|f| f.label), Some("Weapon menu"));
        assert_eq!(of_action("panel"), None, "no line of the game's");
    }

    #[test]
    fn every_function_with_a_button_is_in_the_table() {
        for (action, _) in rs3_pad::gestures::GESTURES {
            assert!(of_action(action).is_some(), "{action}");
        }
    }

    #[test]
    fn a_refused_key_says_why() {
        let by = |action: &str| FUNCTIONS.iter().find(|f| f.action == action).unwrap();
        let why = |action: &str, name: &str| by(action).refusal(Input::from_ini_name(name).unwrap());
        let pad = |k: &str| Some(format!("Open-R63 needs {k} for the controller. Press another key."));
        assert_eq!(why("SmartRoe", "F4"), pad("F4"));
        assert_eq!(why("SmartRoe", "NumPad3"), pad("Keypad 3"));
        assert!(why("SmartRoe", "MouseWheelUp").unwrap().starts_with("The wheel"));
        for menu in ["SmartTeamRose", "SmartGunRose", "SmartGearRose", "SmartGoRose", "SmartRoseCancel"] {
            assert!(why(menu, "RightMouse").unwrap().starts_with("The right mouse button"), "{menu}");
            assert_eq!(why(menu, "Unknown05"), None, "{menu}");
        }
        assert_eq!(why("SmartCommand", "RightMouse"), None);
        assert_eq!(why("SmartCommand", "Shift"), None, "alone it can be used");

        let window = Some("Pick a key that types nothing, such as F8 or Scroll Lock.".to_string());
        for no in ["N", "F4", "NumPad0", "Delete", "Shift", "MiddleMouse", "CapsLock", "Escape"] {
            assert_eq!(why(PANEL, no), window, "{no}");
        }
        for yes in ["F1", "F12", "Insert", "Home", "End", "PageUp", "PageDown", "Pause", "ScrollLock"] {
            assert_eq!(why(PANEL, yes), None, "{yes}");
        }
    }
}
