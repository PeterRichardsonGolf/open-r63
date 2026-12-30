//! The keys that a script reads itself, whatever the profile binds. A function on such a key works, and
//! the key does its other work too. From `docs/re/keys-in-use.md`.

use rs3_pad::Input;

/// Whose script reads the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// One of these script packages: a profile that has it has the reader.
    Pack(&'static [&'static str]),
    /// Our squad orders.
    Orders,
    /// Our card of a test run.
    TestRun,
    /// The game's own menus.
    Game,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    /// The names in `[Engine.Input]`.
    pub keys: &'static [&'static str],
    pub by: By,
    /// When the key is read, for the log and the documents.
    pub when: &'static str,
    /// What the player is told, with `{}` for the key.
    says: &'static str,
    /// It is read during play, so the key does two things at once.
    pub amber: bool,
}

impl Reader {
    pub fn says(&self, input: Input) -> String {
        self.says.replace("{}", input.shown())
    }
}

/// A pack's reader during play.
const fn play(keys: &'static [&'static str], packages: &'static [&'static str], says: &'static str) -> Reader {
    Reader { keys, by: By::Pack(packages), when: "during play", says, amber: true }
}

/// A reader that has the key only for a time.
const fn only(keys: &'static [&'static str], by: By, when: &'static str, says: &'static str) -> Reader {
    Reader { keys, by, when, says, amber: false }
}

const HANDLING: &[&str] = &["R6ModernHandling"];
const ALIGNMENT: &[&str] = &["R6AKM", "R6AKSU", "R6DEagle", "R6M1911", "R6WeaponAlignment"];

pub const READERS: &[Reader] = &[
    play(&["F7"], HANDLING, "In Community Edition, {} opens the weapon tuning panel too. That key is fixed in the mod."),
    play(&["Insert"], HANDLING, "In Community Edition, {} opens the weapon tuning panel too. That key is fixed in the mod."),
    play(
        &["F8"],
        ALIGNMENT,
        "In Community Edition, {} opens the sight alignment editor instead, with some guns. That key is fixed in \
         the mod.",
    ),
    play(&["F10"], &["R6SupplyHub"], "In Community Edition, {} opens the pack's performance panel too. That key is fixed in the mod."),
    play(&["I"], HANDLING, "In Community Edition, {} shows your weapon from all sides too. That key is fixed in the mod."),
    play(&["Slash"], HANDLING, "In Community Edition, {} tilts the gun too. That key is set in the mod's own file."),
    play(&["V"], &["R6DynamicOps"], "In Dynamic Ops, {} calls on people to give up too. That key is set in the mod's own file."),
    only(
        &["F6", "Escape", "Enter", "Up", "Down", "Left", "Right", "MouseWheelUp", "MouseWheelDown", "MiddleMouse", "Backspace", "Delete"],
        By::Pack(HANDLING),
        "its tuning panel is open",
        "While the weapon tuning panel of Community Edition is open, {} works in that panel.",
    ),
    only(
        &[
            "F4", "F5", "F6", "F7", "F8", "F9", "Shift", "Ctrl", "Escape", "R", "Up", "Down", "Left", "Right", "PageUp",
            "PageDown", "End", "NumPad3", "NumPad9", "GreyPlus", "GreyMinus",
        ],
        By::Pack(ALIGNMENT),
        "the alignment editor is open",
        "While the sight alignment editor of Community Edition is open, {} works in that editor.",
    ),
    only(
        &["1", "2", "3", "4", "5", "6", "Enter", "Backspace", "Escape", "Space", "Up", "Down", "Left", "Right"],
        By::Pack(&["R6IntelTask"]),
        "an intel desktop is open",
        "While you search a computer in Community Edition, {} works on its screen.",
    ),
    only(
        &["1", "5", "NumPad1", "NumPad5", "Escape"],
        By::Pack(&["R6WireDefusal", "CEMissions"]),
        "a defusal or planting panel is open",
        "While you work on a bomb in Community Edition, {} works in that panel.",
    ),
    only(
        &["W", "A", "S", "D", "Shift", "Alt", "F6", "F7", "F8", "F9", "Backspace", "PageUp", "PageDown"],
        By::Pack(&["R6CinematicObserver"]),
        "observing after death",
        "While you watch after your death in Community Edition, {} moves the camera or changes the view.",
    ),
    only(
        &["F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "K", "L", "V", "Up", "Down", "Left", "Right", "Enter", "Tab", "Escape"],
        By::Pack(&["R6Terrorism"]),
        "its own game mode",
        "In the game mode Terrorism, {} has a use of its own.",
    ),
    only(
        &["F5", "CapsLock"],
        By::Pack(&["R6OTS"]),
        "its controller is on",
        "With the over-the-shoulder view of Community Edition, {} has a use of its own.",
    ),
    only(
        &["I"],
        By::Pack(&["R6ZombieExpedition"]),
        "its own game mode",
        "In the game mode Expedition, {} has a use of its own.",
    ),
    only(
        &["Minus", "GreyMinus"],
        By::Pack(&["R6MenuSong"]),
        "in the menus",
        "In the menus of Community Edition, {} skips the song.",
    ),
    only(
        &["F1", "F2", "F3", "F4"],
        By::Orders,
        "our team page is open",
        "While the team menu is open, {} picks a team.",
    ),
    only(
        &["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"],
        By::Orders,
        "our team menu is open",
        "While the team menu is open, {} picks an entry.",
    ),
    only(
        &["Shift", "Enter", "Backspace", "Up", "Down", "Left", "Right", "Escape"],
        By::Orders,
        "our team menu is open",
        "While the team menu is open, {} works in that menu.",
    ),
    only(
        &["NumPad5", "NumPad6", "NumPad7", "NumPad8", "NumPad9", "NumPadPeriod", "Delete"],
        By::TestRun,
        "a test run",
        "In a test run, {} works on the card.",
    ),
    only(
        &["GreyStar", "GreyPlus", "GreyMinus"],
        By::Game,
        "the credits screen",
        "While the credits run, {} stops them or changes their speed.",
    ),
];

/// Who reads `input`, those during play first.
pub fn of(input: Input) -> impl Iterator<Item = &'static Reader> {
    let name = input.ini_name();
    READERS.iter().filter(move |r| r.keys.iter().any(|k| k.eq_ignore_ascii_case(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs3_pad::layout::{AIM_KEY, OUTER_KEYS, PAD_HINT_KEY};

    fn packs(name: &str, amber: bool) -> bool {
        of(Input::from_ini_name(name).unwrap()).any(|r| matches!(r.by, By::Pack(_)) && r.amber == amber)
    }

    #[test]
    fn every_key_in_it_is_one_the_window_sends_and_every_sentence_names_it() {
        for r in READERS {
            for k in r.keys {
                let input = Input::from_ini_name(k).unwrap_or_else(|| panic!("{k}"));
                let says = r.says(input);
                assert!(says.contains(input.shown()) && !says.contains("{}"), "{says}");
            }
        }
        let f7 = Input::from_ini_name("F7").unwrap();
        assert_eq!(
            of(f7).next().unwrap().says(f7),
            "In Community Edition, F7 opens the weapon tuning panel too. That key is fixed in the mod."
        );
    }

    #[test]
    fn the_keys_read_during_play_are_the_seven_of_the_spec() {
        let mut amber: Vec<&str> = READERS.iter().filter(|r| r.amber).flat_map(|r| r.keys).copied().collect();
        amber.sort_unstable();
        assert_eq!(amber, ["F10", "F7", "F8", "I", "Insert", "Slash", "V"]);
    }

    #[test]
    fn the_table_in_the_document_is_this_one() {
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/re/keys-in-use.md")).unwrap();
        let table = doc.replace('\r', "");
        let table = table.split("| Keys | Who reads them | When | Amber |\n|---|---|---|---|\n").nth(1).expect("the table");
        let ours = READERS.iter().map(|r| {
            let by = match r.by {
                By::Pack(p) => p.join(", "),
                By::Orders => "our squad orders".into(),
                By::TestRun => "our test run".into(),
                By::Game => "the game".into(),
            };
            let amber = if r.amber { "yes" } else { "no" };
            format!("| {} | {by} | {} | {amber} |", r.keys.join(", "), r.when)
        });
        assert_eq!(table.trim_end().lines().collect::<Vec<_>>(), ours.collect::<Vec<_>>());
    }

    #[test]
    fn our_own_lists_are_no_second_use() {
        assert!(!packs("0", true) && !packs("0", false));
        assert!(of(Input::from_ini_name("0").unwrap()).any(|r| r.by == By::Orders && !r.amber));
    }

    /// What the program binds for the pad must not land on a key that a pack reads. (Insert does, as
    /// `docs/re/keys-in-use.md` says: it was there before, and the pack's panel is seldom used.)
    #[test]
    fn no_key_of_the_pads_own_is_read_by_a_pack_in_play() {
        for k in OUTER_KEYS.into_iter().chain([AIM_KEY, PAD_HINT_KEY]) {
            let read = packs(k.ini_name(), true);
            assert_eq!(read, k == rs3_pad::Key::Insert, "{k:?}");
        }
    }
}
