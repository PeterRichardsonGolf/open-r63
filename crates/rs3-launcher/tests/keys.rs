//! The pages of the keys in Settings, on made-up folders: what they show, and what the player does.

mod page_states;

use rs3_launcher::state::{Act, Input};
use rs3_launcher::ui::{self, Area, KeyState};
use slint::Model;

use page_states::{BROKEN, CE, Desk, KeyFolders, PLAIN, keys_for, keys_page, page_state};

const PACK: &str = "RvS: Community Edition";

fn view(d: &Desk) -> ui::SettingsView {
    d.state.settings_view()
}

fn row(d: &Desk, label: &str) -> ui::SettingRow {
    let row = view(d).rows.iter().find(|r| r.label == label);
    row.unwrap_or_else(|| panic!("no {label}"))
}

/// The box of a function, how it looks, and what is left of it.
fn shown(d: &Desk, label: &str) -> (String, KeyState, String) {
    let r = row(d, label);
    (r.value.into(), r.key, r.note.into())
}

fn is(key: &str, state: KeyState, note: &str) -> (String, KeyState, String) {
    (key.into(), state, note.into())
}

/// Puts the focus on this function.
fn to(d: &mut Desk, label: &str) {
    let i = view(d).rows.iter().position(|r| r.label == label).unwrap();
    while d.focus().1 != i {
        let act = if d.focus().1 < i { Act::Down } else { Act::Up };
        d.act(act);
    }
}

/// The small heads and values in the help of this function.
fn pairs(d: &mut Desk, label: &str) -> Vec<(String, String)> {
    to(d, label);
    let all = view(d).about.pairs;
    all.iter().map(|p| (p.key.into(), p.value.into())).collect()
}

fn pair(d: &mut Desk, label: &str, head: &str) -> Option<String> {
    let all = pairs(d, label);
    all.into_iter().find(|(k, _)| k == head).map(|(_, v)| v)
}

#[test]
fn the_page_has_the_ten_functions_with_their_standard_keys() {
    let d = keys_page(KeyFolders::default().view(), Input::Keys);
    let v = view(&d);
    assert_eq!((v.title.as_str(), v.keys), ("MENUS & ORDERS", true));
    let rows: Vec<String> = v
        .rows
        .iter()
        .map(|r| format!("{}: {}", r.label, r.value))
        .collect();
    assert_eq!(
        rows,
        [
            "Keys for: All profiles",
            "Team menu: '",
            "Weapon menu: Keypad *",
            "Gear menu: Keypad 0",
            "Go-code menu: F6",
            "Quick order: F5",
            "Close menu: F9",
            "Point aiming: Keypad /",
            "Rules of engagement: Keypad 4",
            "Regroup on me: 0",
            "Radio silence: Keypad 8",
        ]
    );
    assert!(v.rows.row_data(0).unwrap().ruled);
    assert_eq!(
        v.help,
        "Saved at once. Counts the next time a profile starts."
    );
    assert_eq!(view(&d).about.panel, "TEAM MENU");
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("Keypad *", KeyState::Usual, "")
    );
    assert_eq!(
        shown(&d, "Regroup on me").1,
        KeyState::Usual,
        "our own list is no second use"
    );
}

/// The table of the spec, section 4.
#[test]
fn each_state_of_a_box() {
    // Not read yet.
    let d = page_state("keys-reading", Input::Keys);
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("Reading...", KeyState::Off, "")
    );
    // No key.
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "none");
    let d = keys_page(f.view(), Input::Keys);
    assert_eq!(shown(&d, "Weapon menu"), is("No key", KeyState::None, ""));
    // Also read by a mod: for all profiles, and in the one that has it.
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "F7");
    let twice = is("F7", KeyState::Amber, "2 uses");
    assert_eq!(
        shown(&keys_page(f.view(), Input::Keys), "Weapon menu"),
        twice
    );
    assert_eq!(
        shown(&keys_for(f.view(), CE, Input::Keys), "Weapon menu"),
        twice
    );
    let plain = keys_for(f.view(), PLAIN, Input::Keys);
    assert_eq!(shown(&plain, "Weapon menu"), is("F7", KeyState::Usual, ""));
    // The chosen one is in use: the standard key, or none.
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "R");
    let d = keys_for(f.view(), CE, Input::Keys);
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("Keypad *", KeyState::Usual, "R is in use")
    );
    f.choose(None, "SmartGoRose", "GreyStar");
    let d = keys_for(f.view(), CE, Input::Keys);
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("No key", KeyState::None, "R is in use")
    );
    // Keypad + is no other key than the one that was chosen: nobody chose.
    let d = keys_for(KeyFolders::default().view(), CE, Input::Keys);
    assert_eq!(shown(&d, "Gear menu"), is("Keypad +", KeyState::Usual, ""));
    // It is not there, or nothing is.
    let d = keys_for(f.view(), "vanilla", Input::Keys);
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("No key", KeyState::Off, "Not in this profile")
    );
    assert_eq!(shown(&d, "Regroup on me"), is("0", KeyState::Usual, ""));
    let d = keys_for(f.view(), BROKEN, Input::Keys);
    for label in ["Weapon menu", "Regroup on me"] {
        assert_eq!(
            shown(&d, label),
            is("No key", KeyState::Off, "Profile not complete")
        );
    }
    // For all profiles: the key for all, whatever some have.
    let f = KeyFolders::default();
    f.choose(Some(CE), "SmartGunRose", "K");
    let d = keys_page(f.view(), Input::Keys);
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("Keypad *", KeyState::Usual, "")
    );
    // One where it is in use by something else.
    assert_eq!(shown(&d, "Gear menu"), is("Keypad 0", KeyState::Amber, ""));
}

#[test]
fn the_help_has_its_pairs_in_order() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    let pair_of = |k: &str, v: &str| (k.to_string(), v.to_string());
    assert_eq!(
        pairs(&mut d, "Team menu"),
        [
            pair_of("STANDARD KEY", "'"),
            pair_of("ON A CONTROLLER", "Hold LB")
        ]
    );
    assert_eq!(pairs(&mut d, "Gear menu"), {
        let not_in = format!("{PACK}: Keypad 0 is `fov` there; the gear menu is on Keypad +.");
        [
            pair_of("STANDARD KEY", "Keypad 0, else Keypad +"),
            pair_of("ON A CONTROLLER", "Hold Y"),
            pair_of("NEEDS", "Num Lock on"),
            pair_of("NOT IN", &not_in),
        ]
    });
    assert_eq!(pair(&mut d, "Radio silence", "ON A CONTROLLER"), None);
    let menu = pair(&mut d, "Regroup on me", "ALSO DOES");
    assert_eq!(
        menu.as_deref(),
        Some("While the team menu is open, 0 picks an entry.")
    );

    f.choose(None, "SmartGunRose", "F7");
    f.choose(Some(PLAIN), "SmartGunRose", "K");
    f.choose(Some(CE), "SmartGunRose", "none");
    let mut d = keys_page(f.view(), Input::Keys);
    assert_eq!(
        pairs(&mut d, "Weapon menu")
            .iter()
            .map(|p| p.0.as_str())
            .collect::<Vec<_>>(),
        ["STANDARD KEY", "ON A CONTROLLER", "ALSO DOES", "OWN KEYS"]
    );
    let own = format!("Iron Wrath: K\n{PACK}: no key");
    assert_eq!(pair(&mut d, "Weapon menu", "OWN KEYS"), Some(own));
}

#[test]
fn one_profile_says_what_it_wanted_and_what_the_others_have() {
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "J");
    f.choose(Some(CE), "SmartRoe", "NumPad9");
    let mut d = keys_for(f.view(), CE, Input::Keys);
    let wanted = pair(&mut d, "Weapon menu", "WANTED");
    assert_eq!(
        wanted.as_deref(),
        Some("J. Team Hold has it. Press J here again to take it.")
    );
    assert_eq!(
        pair(&mut d, "Weapon menu", "ALL PROFILES"),
        None,
        "it has no key of its own"
    );
    assert_eq!(
        pair(&mut d, "Rules of engagement", "ALL PROFILES").as_deref(),
        Some("Keypad 4")
    );
    // It chose no key.
    f.choose(Some(CE), "SmartGoRose", "none");
    let mut d = keys_for(f.view(), CE, Input::Keys);
    assert_eq!(
        pair(&mut d, "Go-code menu", "ALL PROFILES").as_deref(),
        Some("F6")
    );
}

#[test]
fn the_player_picks_whom_the_keys_are_for() {
    let f = KeyFolders::default();
    f.choose(Some(CE), "SmartGunRose", "K");
    for from in [Input::Keys, Input::Pad] {
        let mut d = keys_page(f.view(), from);
        d.act(Act::Up);
        assert_eq!(view(&d).about.panel, "KEYS FOR");
        d.act(Act::Activate);
        let v = view(&d);
        let all: Vec<String> = v.choices.iter().map(String::from).collect();
        assert_eq!(all[..2], ["All profiles", "Vanilla"]);
        assert_eq!((v.open, v.chosen, v.at, all.len()), (0, 0, 0, 5));
        let at = all.iter().position(|n| n == PACK).unwrap();
        d.acts(&vec![Act::Down; at]);
        d.act(Act::Activate);
        assert_eq!(
            (row(&d, "Keys for").value.as_str(), view(&d).open),
            (PACK, -1)
        );
        assert_eq!(shown(&d, "Weapon menu").0, "K");
        assert_eq!(d.focus(), (Area::Table, 0));
        // Left and Right go through them, and stop at the ends.
        d.acts(&[Act::Left; 9]);
        assert_eq!(row(&d, "Keys for").value, "All profiles");
        d.acts(&[Act::Right; 9]);
        assert_eq!(row(&d, "Keys for").value, *all.last().unwrap());
    }
    // The mouse.
    let mut d = keys_page(f.view(), Input::Mouse);
    d.click(Area::More, 0);
    d.click(Area::Choice, 1);
    assert_eq!(row(&d, "Keys for").value, "Vanilla");
    d.asks();
}

#[test]
fn a_profile_that_is_gone_is_not_chosen_any_more() {
    let f = KeyFolders::default();
    let mut d = keys_for(f.view(), CE, Input::Keys);
    // The same profile, with another name.
    let mut view = f.view();
    view.profiles
        .iter_mut()
        .find(|p| p.name == CE)
        .unwrap()
        .shown = "My pack".into();
    d.state.keys_read(view);
    assert_eq!(row(&d, "Keys for").value, "My pack");
    let mut view = f.view();
    view.profiles.retain(|p| p.name != CE);
    d.state.keys_read(view);
    assert_eq!(row(&d, "Keys for").value, "All profiles");
}

#[test]
fn the_ways_through_the_page() {
    let mut d = keys_page(KeyFolders::default().view(), Input::Keys);
    assert_eq!(d.focus(), (Area::Table, 1));
    // Left has nothing to change here.
    d.act(Act::Left);
    assert_eq!(d.focus(), (Area::List, 4));
    d.acts(&[Act::Right, Act::Down, Act::Back]);
    assert_eq!(d.focus(), (Area::List, 4));
    d.asks();
}

#[test]
fn keys_that_cannot_be_read_say_why() {
    let d = page_state("keys-unreadable", Input::Keys);
    let v = view(&d);
    assert!(
        v.amber
            && v.help
                .starts_with("Your keys cannot be read, so the standard keys")
    );
    assert_eq!(shown(&d, "Weapon menu").0, "Keypad *");
}
