//! The pages of the keys in Settings, on made-up folders: what they show, and what the player does.

mod page_states;

use rs3_launch::keys::choices::{self, Change, Want};
use rs3_launch::keys::view::KeysView;
use rs3_launch::modprofile::ModProfile;
use rs3_launcher::facts::VANILLA;
use rs3_launcher::keys_page::{KeysSaved, Pressed};
use rs3_launcher::state::{Act, Effect, Input, Screen};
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

/// The pad calls the team back with the button for quick orders, and vanilla has none.
#[test]
fn vanilla_has_no_pad_button_for_the_regroup_order() {
    let f = KeyFolders::default();
    for (profile, button) in [(CE, Some("Tap LB twice")), (VANILLA, None)] {
        let mut d = keys_for(f.view(), profile, Input::Keys);
        let does = pair(&mut d, "Regroup on me", "ON A CONTROLLER");
        assert_eq!(does.as_deref(), button, "{profile}");
    }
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

/// The next key would go to all profiles.
#[test]
fn a_wait_ends_when_its_profile_is_gone() {
    let f = KeyFolders::default();
    let without = |f: &KeyFolders| {
        let mut view = f.view();
        view.profiles.retain(|p| p.name != CE);
        view
    };
    let mut d = keys_for(f.view(), CE, Input::Keys);
    to(&mut d, "Weapon menu");
    d.act(Act::Activate);
    d.state.keys_read(f.view());
    assert!(d.state.waits_for_key(), "the profile is still there");
    d.asks();
    d.state.keys_read(without(&f));
    assert!(!d.state.waits_for_key());
    d.press("B");
    assert_eq!(d.asks(), []);

    // The question about a key in use, too: neither of its answers is for all profiles.
    for button in [0, 1] {
        let mut d = keys_for(f.view(), CE, Input::Keys);
        give(&mut d, "Weapon menu", "R");
        assert!(d.state.dialog_view().open);
        d.asks();
        d.state.keys_read(without(&f));
        for _ in 0..button {
            d.act(Act::Right);
        }
        d.act(Act::Activate);
        assert!(!d.state.waits_for_key(), "{button}");
        assert_eq!(d.asks(), [], "{button}");
    }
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

/// Does what the page asked for, as the launcher does it.
fn save(d: &mut Desk, f: &KeyFolders) {
    for e in d.asks() {
        let Effect::SaveKeys(save) = e else {
            panic!("{e:?}");
        };
        let how = match choices::save(&f.data(), &save.changes) {
            Ok(()) => KeysSaved::Yes,
            Err(why) => KeysSaved::No(why),
        };
        let next = d.state.keys_saved(how, f.view());
        d.hear(next);
    }
}

/// Asks for a key for this function, and presses it.
fn give(d: &mut Desk, label: &str, key: &str) {
    to(d, label);
    d.act(Act::Activate);
    assert!(d.state.waits_for_key(), "{label}");
    d.press(key);
}

fn hints(d: &Desk) -> Vec<String> {
    let all = d.state.hints();
    all.iter().map(|h| h.text.to_string()).collect()
}

/// The title, the text, the list and the buttons of the dialog.
fn dialog(d: &Desk) -> (String, String, Vec<String>, Vec<String>) {
    let v = d.state.dialog_view();
    let all = |m: slint::ModelRc<slint::SharedString>| m.iter().map(String::from).collect();
    (v.title.into(), v.text.into(), all(v.lines), all(v.buttons))
}

#[test]
fn a_function_waits_for_its_key() {
    let f = KeyFolders::default();
    for from in [Input::Keys, Input::Pad, Input::Mouse] {
        let mut d = keys_page(f.view(), from);
        d.asks();
        to(&mut d, "Weapon menu");
        if from == Input::Mouse {
            d.click(Area::Table, 2);
        } else {
            d.act(Act::Activate);
        }
        assert!(d.state.waits_for_key());
        assert_eq!(
            shown(&d, "Weapon menu"),
            is("Press a key...", KeyState::Wait, "")
        );
        let v = view(&d);
        assert_eq!(v.help, "Waiting for a key: weapon menu.");
        assert!(!v.amber);
        assert_eq!(hints(&d), ["Keep Keypad *"]);
        let pad = from == Input::Pad;
        let text = "Press the key or mouse button you want for this menu.";
        assert_eq!(v.about.text == text, !pad, "{}", v.about.text);
        let for_pad = "Press the key on the keyboard, or a mouse button.";
        assert_eq!(v.about.text.starts_with(for_pad), pad);
        let pairs: Vec<String> = v.about.pairs.iter().map(|p| p.value.into()).collect();
        let esc = if pad { "B" } else { "Esc" };
        assert_eq!(
            pairs,
            ["Keypad *", &format!("{esc} keeps the key you have.")]
        );
        // Nothing else happens meanwhile.
        d.acts(&[
            Act::Down,
            Act::Left,
            Act::Activate,
            Act::Secondary,
            Act::Refresh,
            Act::Delete,
            Act::NextArea,
            Act::AskQuit,
            Act::Tab(0),
        ]);
        assert!(d.state.waits_for_key());
        // The key that started it is still down.
        let enter = Pressed::Input(rs3_pad::Input::Key(rs3_pad::Key::Enter));
        assert!(d.state.pressed(enter, true).is_empty());
        assert!(d.state.waits_for_key());
        assert_eq!(d.asks(), []);
        d.press("B");
        assert!(!d.state.waits_for_key());
        assert_eq!(d.asked.len(), 1, "once: {:?}", d.asked);
        assert_eq!(view(&d).help, "Saving...");
        save(&mut d, &f);
        assert_eq!(view(&d).help, "Saved: weapon menu B.");
        assert_eq!(shown(&d, "Weapon menu"), is("B", KeyState::Usual, ""));
        f.choose(None, "SmartGunRose", "GreyStar");
    }
    // Of no menu, and without a key now.
    f.choose(None, "SmartRoe", "none");
    let mut d = keys_page(f.view(), Input::Keys);
    to(&mut d, "Rules of engagement");
    d.act(Act::Activate);
    assert_eq!(hints(&d), ["Keep no key"]);
    assert_eq!(
        view(&d).about.text,
        "Press the key or mouse button you want for this."
    );
}

#[test]
fn the_wait_ends_with_nothing_changed() {
    let f = KeyFolders::default();
    let ends: [fn(&mut Desk); 6] = [
        |d| d.press("Escape"),
        |d| d.press("LeftMouse"),
        |d| d.act(Act::Back),
        |d| d.state.left(),
        |d| d.click(Area::Table, 4),
        // The key that it has.
        |d| d.press("GreyStar"),
    ];
    for (i, end) in ends.iter().enumerate() {
        let mut d = keys_page(f.view(), Input::Keys);
        d.asks();
        to(&mut d, "Weapon menu");
        d.act(Act::Activate);
        end(&mut d);
        assert!(!d.state.waits_for_key(), "{i}");
        assert_eq!(d.asks(), [], "{i}");
        assert!(!d.state.dialog_view().open, "{i}");
        assert_eq!(
            shown(&d, "Weapon menu"),
            is("Keypad *", KeyState::Usual, "")
        );
        assert_eq!(d.focus(), (Area::Table, 2), "{i}");
    }
}

#[test]
fn a_key_that_cannot_be_used_says_why_and_the_wait_goes_on() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    to(&mut d, "Weapon menu");
    d.act(Act::Activate);
    let pad = "for the controller. Press another key.";
    for (key, why) in [
        (
            "MouseWheelUp",
            "The wheel turns the entries of our menus. Press another key.".to_string(),
        ),
        ("F4", format!("Open-R63 needs F4 {pad}")),
        ("NumPad3", format!("Open-R63 needs Keypad 3 {pad}")),
        (
            "RightMouse",
            "The right mouse button picks in our menus. Press another key.".into(),
        ),
    ] {
        d.press(key);
        assert!(d.state.waits_for_key(), "{key}");
        assert_eq!((view(&d).help.as_str(), view(&d).amber), (&*why, true));
    }
    for (p, why) in [
        (
            Pressed::Windows,
            "The Windows key belongs to your system. Press another key.",
        ),
        (
            Pressed::Unknown,
            "The game does not know this key. Press another key.",
        ),
    ] {
        assert!(d.state.pressed(p, false).is_empty());
        assert!(d.state.waits_for_key());
        assert_eq!(view(&d).help, why);
    }
    // Where it opens no menu, the right button is a key like others.
    d.act(Act::Back);
    give(&mut d, "Quick order", "RightMouse");
    assert!(!d.state.waits_for_key());
}

#[test]
fn a_key_of_the_game_is_asked_about() {
    let f = KeyFolders::default();
    for from in [Input::Keys, Input::Pad, Input::Mouse] {
        let mut d = keys_for(f.view(), PLAIN, from);
        d.asks();
        give(&mut d, "Weapon menu", "R");
        let (title, text, lines, buttons) = dialog(&d);
        assert_eq!(title, "R IS IN USE");
        assert_eq!(
            text,
            "R is the game's key for Team Hold: your team stops or goes on.\n\nUse R for the \
             weapon menu? Team Hold then has no key until you give it one in the game's Options."
        );
        assert!(lines.is_empty());
        assert_eq!(buttons, ["USE R HERE", "ANOTHER KEY", "CANCEL"]);
        assert_eq!(d.focus(), (Area::Dialog, 1));
        assert_eq!(view(&d).help, "Nothing is changed yet.");
        assert_eq!(hints(&d), ["Choose", "Cancel"]);
        assert_eq!(d.asks(), []);
        // The middle one asks again.
        d.act(Act::Activate);
        assert!(d.state.waits_for_key());
        d.press("R");
        d.act(Act::Back);
        assert!(!d.state.waits_for_key() && !d.state.dialog_view().open);
        assert_eq!(shown(&d, "Weapon menu").0, "Keypad *");
        assert_eq!(d.asks(), []);
        give(&mut d, "Weapon menu", "R");
        d.answer("USE R HERE");
        let [Effect::SaveKeys(asked)] = &d.asked[..] else {
            panic!("{:?}", d.asked);
        };
        let over = vec!["ToggleTeamHold".to_string()];
        let key = rs3_pad::Input::Key(rs3_pad::Key::R);
        assert_eq!(asked.changes[0].want, Some(Want::Key { key, over }));
        save(&mut d, &f);
        assert_eq!(view(&d).help, "Saved: weapon menu R.");
        assert_eq!(shown(&d, "Weapon menu"), is("R", KeyState::Usual, ""));
        f.choose(Some(PLAIN), "SmartGunRose", "as all");
    }
}

#[test]
fn a_key_with_other_uses_in_other_profiles_names_them() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    give(&mut d, "Weapon menu", "R");
    let (_, text, lines, _) = dialog(&d);
    assert_eq!(
        text,
        "R has another use in 2 of your 4 profiles.\n\nUse R for the weapon menu? Those uses then \
         lose the key."
    );
    assert_eq!(
        lines,
        ["Iron Wrath: Team Hold", &format!("{PACK}: `rmr`")],
        "vanilla has no weapon menu"
    );
    d.answer("USE R HERE");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Weapon menu"), is("R", KeyState::Usual, ""));
    // The key it has already, but not everywhere.
    give(&mut d, "Gear menu", "NumPad0");
    let (title, text, ..) = dialog(&d);
    assert_eq!(title, "KEYPAD 0 IS IN USE");
    let other = "Keypad 0 has another use in 1 of your 4 profiles.";
    assert!(text.contains(other), "{text}");
    d.answer("USE KEYPAD 0 HERE");
    save(&mut d, &f);
    assert_eq!(
        shown(&d, "Gear menu"),
        is("Keypad 0", KeyState::Usual, ""),
        "it has it in the pack too"
    );
}

#[test]
fn two_functions_of_ours_swap_their_keys() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    give(&mut d, "Weapon menu", "F6");
    let (title, text, _, buttons) = dialog(&d);
    assert_eq!(title, "F6 IS IN USE");
    assert_eq!(
        text,
        "F6 is the key of the go-code menu. Swap them? The go-code menu then gets Keypad *."
    );
    assert_eq!(buttons, ["SWAP THEM", "ANOTHER KEY", "CANCEL"]);
    d.answer("SWAP THEM");
    assert!(matches!(&d.asked[..], [Effect::SaveKeys(s)] if s.changes.len() == 2));
    save(&mut d, &f);
    assert_eq!(
        view(&d).help,
        "Saved: weapon menu F6, go-code menu Keypad *."
    );
    assert_eq!(shown(&d, "Weapon menu").0, "F6");
    assert_eq!(shown(&d, "Go-code menu").0, "Keypad *");

    // Without a key there is nothing to swap.
    f.choose(None, "SmartRoe", "none");
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    give(&mut d, "Rules of engagement", "F6");
    let (_, text, _, buttons) = dialog(&d);
    assert_eq!(
        text,
        "F6 is the key of the weapon menu. Use F6 for the rules of engagement? The weapon menu \
         then has no key."
    );
    assert_eq!(buttons[0], "USE F6 HERE");
    d.answer("USE F6 HERE");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Rules of engagement").0, "F6");
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("No key", KeyState::None, ""),
        "it does not take another one by itself"
    );
}

/// The example of the spec: the use under a key does not come back in a swap.
#[test]
fn a_swap_in_one_profile_names_what_stays_without_a_key() {
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "R over ToggleTeamHold,rmr");
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    d.asks();
    give(&mut d, "Team menu", "R");
    let (_, text, ..) = dialog(&d);
    assert_eq!(
        text,
        "R is the key of the weapon menu. Swap them? The weapon menu then gets '.\n\nTeam Hold \
         stays without a key."
    );
    d.answer("SWAP THEM");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Team menu"), is("R", KeyState::Usual, ""));
    assert_eq!(shown(&d, "Weapon menu"), is("'", KeyState::Usual, ""));
    let d = keys_page(f.view(), Input::Keys);
    assert_eq!(shown(&d, "Team menu").0, "'");
    assert_eq!(shown(&d, "Weapon menu").0, "R");
}

#[test]
fn a_key_that_another_function_has_only_in_one_profile_stays_it_there() {
    let f = KeyFolders::default();
    f.choose(Some(PLAIN), "SmartGearRose", "B");
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    give(&mut d, "Weapon menu", "B");
    let (_, text, _, buttons) = dialog(&d);
    assert_eq!(
        text,
        "B is the key of the gear menu in Iron Wrath, and stays it there.\n\nUse B for the weapon \
         menu in the other profiles?"
    );
    assert_eq!(buttons[0], "USE B HERE");
    d.answer("USE B HERE");
    save(&mut d, &f);
    let d = keys_for(f.view(), PLAIN, Input::Keys);
    assert_eq!(shown(&d, "Gear menu").0, "B");
    assert_eq!(
        shown(&d, "Weapon menu"),
        is("Keypad *", KeyState::Usual, "B is in use")
    );
}

#[test]
fn a_key_of_the_window_is_not_given_away() {
    let mut d = keys_page(KeyFolders::default().view(), Input::Keys);
    give(&mut d, "Weapon menu", "F10");
    let (title, text, _, buttons) = dialog(&d);
    assert_eq!(title, "F10 IS IN USE");
    assert_eq!(
        text,
        "F10 is the key of the info panel, in every profile. Change that on the page Window first."
    );
    assert_eq!(buttons, ["ANOTHER KEY", "CANCEL"]);
    assert_eq!(d.focus(), (Area::Dialog, 0));
}

/// Gives a profile a `user.ini` of its own.
fn own_ini(f: &KeyFolders, profile: &str, lines: &str) {
    let p = ModProfile::load(&f.data(), profile).unwrap();
    let file = p.overlay_dir(&f.data()).join("Save/Profiles/user.ini");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("[Engine.Input]\r\n{lines}\r\n")).unwrap();
}

#[test]
fn an_order_of_the_controller_is_named() {
    let f = KeyFolders::default();
    own_ini(&f, PLAIN, "O=Cover_EX");
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    give(&mut d, "Weapon menu", "O");
    let (_, text, _, buttons) = dialog(&d);
    assert_eq!(
        text,
        "O carries an order of the controller: Cover.\n\nUse O for the weapon menu? That order \
         then no longer works on the controller."
    );
    assert_eq!(buttons[0], "USE O HERE");
}

/// Between the question and the yes, something else changed the files.
#[test]
fn other_uses_than_the_player_was_told_are_asked_about_again() {
    let f = KeyFolders::default();
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    give(&mut d, "Weapon menu", "B");
    d.asks();
    own_ini(&f, PLAIN, "B=Talk");
    let next = d.state.keys_saved(KeysSaved::Changed, f.view());
    d.hear(next);
    assert_eq!(dialog(&d).0, "B IS IN USE");
    d.answer("USE B HERE");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Weapon menu").0, "B");
}

#[test]
fn a_save_that_fails_keeps_the_key_and_says_why() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    give(&mut d, "Weapon menu", "B");
    d.asks();
    let why = "The game is running, or its files are being changed. Try again when that is done.";
    let next = d.state.keys_saved(KeysSaved::No(why.into()), f.view());
    d.hear(next);
    let v = view(&d);
    assert_eq!(
        (v.help, v.amber),
        (format!("Not saved. {why}").into(), true)
    );
    assert_eq!(shown(&d, "Weapon menu").0, "Keypad *");
}

#[test]
fn a_function_can_be_without_a_key() {
    let f = KeyFolders::default();
    for (from, act) in [(Input::Keys, Act::Delete), (Input::Pad, Act::Refresh)] {
        let mut d = keys_page(f.view(), from);
        d.asks();
        to(&mut d, "Weapon menu");
        d.act(act);
        save(&mut d, &f);
        assert_eq!(view(&d).help, "Saved: weapon menu has no key.");
        assert_eq!(shown(&d, "Weapon menu"), is("No key", KeyState::None, ""));
        // It has none already.
        d.act(act);
        assert_eq!(d.asks(), []);
        f.choose(None, "SmartGunRose", "GreyStar");
    }
    // F5 is the same action as the pad's Y, and is not meant.
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    d.act(Act::Refresh);
    assert_eq!(d.asks(), []);
    // What is not there cannot be changed.
    for profile in ["vanilla", BROKEN] {
        let mut d = keys_for(f.view(), profile, Input::Keys);
        d.asks();
        d.acts(&[Act::Delete, Act::Activate]);
        assert!(!d.state.waits_for_key());
        assert_eq!(d.asks(), [], "{profile}");
    }
}

#[test]
fn keys_that_cannot_be_read_are_not_changed() {
    for act in [Act::Activate, Act::Delete, Act::Secondary] {
        let mut d = page_state("keys-unreadable", Input::Keys);
        d.asks();
        d.act(act);
        let (title, _, _, buttons) = dialog(&d);
        assert_eq!(title, "YOUR KEYS CANNOT BE READ");
        assert_eq!(buttons, ["OPEN FOLDER", "CLOSE"]);
        assert!(!d.state.waits_for_key());
        d.answer("OPEN FOLDER");
        assert_eq!(d.asks(), [Effect::OpenFile(page_states::DATA.into())]);
    }
}

#[test]
fn the_standard_keys_come_back() {
    let f = KeyFolders::default();
    // The pack has a key of its own for one of them.
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Secondary);
    assert_eq!(
        dialog(&d).1,
        "For all profiles these are the standard keys. Some profiles have keys of their own."
    );

    f.choose(None, "SmartGunRose", "B");
    f.choose(None, "SmartGoRose", "none");
    f.choose(None, "SmartGearRose", "NumPad0 over fov");
    f.choose(Some(CE), "SmartRoe", "H");
    let mut d = keys_page(f.view(), Input::Pad);
    d.asks();
    assert_eq!(view(&d).restore, "RESTORE STANDARD KEYS");
    assert!(hints(&d).contains(&"Restore standard keys".to_string()));
    d.act(Act::Secondary);
    let (title, text, lines, buttons) = dialog(&d);
    assert_eq!(title, "RESTORE STANDARD KEYS?");
    assert_eq!(
        text,
        "These 10 keys go back to the standard for all profiles."
    );
    assert_eq!(
        lines,
        [
            "Weapon menu: B, back to Keypad *",
            &format!("Gear menu in {PACK}: Keypad 0, then Keypad +"),
            "Go-code menu: no key, back to F6",
            &format!("Keypad 0 is free for `fov` again in {PACK}"),
        ]
    );
    assert_eq!(buttons, ["RESTORE", "CANCEL"]);
    assert_eq!(d.focus(), (Area::Dialog, 1));
    let v = d.state.dialog_view();
    assert_eq!(v.check, "Also in profiles with keys of their own");
    assert!(!v.checked);
    assert_eq!(
        v.tail,
        "The game's own keys and the window's keys are not changed."
    );
    // Without the box, the profile keeps its own.
    d.answer("RESTORE");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: the standard keys.");
    assert_eq!(shown(&d, "Weapon menu").0, "Keypad *");
    assert_eq!(shown(&d, "Go-code menu").0, "F6");
    assert_eq!(shown(&d, "Gear menu").1, KeyState::Amber, "`fov` has it");
    let roe = |f: &KeyFolders| {
        let d = keys_for(f.view(), CE, Input::Keys);
        shown(&d, "Rules of engagement").0
    };
    assert_eq!(roe(&f), "H");
    // Only that is left now.
    d.act(Act::Secondary);
    assert!(dialog(&d).2.is_empty());
    d.answer("RESTORE");
    assert_eq!(d.asks(), []);
    assert_eq!(view(&d).help, "Nothing is changed.");
    d.acts(&[Act::Secondary, Act::Secondary]);
    assert!(d.state.dialog_view().checked);
    d.answer("RESTORE");
    save(&mut d, &f);
    assert_eq!(roe(&f), "Keypad 4");
    d.act(Act::Secondary);
    assert_eq!(view(&d).help, "These are the standard keys.");
    assert!(!d.state.dialog_view().open);

    // One profile.
    f.choose(None, "SmartGunRose", "B");
    f.choose(Some(CE), "SmartGunRose", "H");
    let mut d = keys_for(f.view(), CE, Input::Keys);
    d.asks();
    d.act(Act::Secondary);
    let (_, text, lines, _) = dialog(&d);
    assert_eq!(
        text,
        format!("{PACK} uses the keys for all profiles again.")
    );
    assert_eq!(lines, ["Weapon menu: H, back to B"]);
    assert_eq!(d.state.dialog_view().check, "");
    d.answer("RESTORE");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: the keys for all profiles.");
    assert_eq!(shown(&d, "Weapon menu").0, "B");
    d.act(Act::Secondary);
    assert_eq!(view(&d).help, format!("{PACK} has no keys of its own."));
}

#[test]
fn a_key_that_a_mod_reads_too_is_said_once() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    give(&mut d, "Gear menu", "F7");
    save(&mut d, &f);
    assert_eq!(
        view(&d).help,
        format!("Saved: gear menu F7. In {PACK}, F7 does two things.")
    );
    assert_eq!(shown(&d, "Gear menu"), is("F7", KeyState::Amber, "2 uses"));
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    d.asks();
    give(&mut d, "Weapon menu", "Insert");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: weapon menu Insert.");
}

/// The page Window, on its first row.
fn window(f: &KeyFolders) -> Desk {
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    d.acts(&[Act::Back, Act::Down, Act::Right]);
    d
}

#[test]
fn the_window_has_three_keys_for_all_profiles() {
    let f = KeyFolders::default();
    f.put("data/mods/ce/System/R6SupplyHub.u", "");
    let mut d = window(&f);
    let v = view(&d);
    assert_eq!(v.title, "WINDOW");
    let rows: Vec<String> = v
        .rows
        .iter()
        .map(|r| format!("{}: {}", r.label, r.value))
        .collect();
    assert_eq!(
        rows,
        [
            "Full screen or window: F11",
            "Screenshot: F12",
            "Info panel: F10"
        ]
    );
    // A key that types is refused, and a mouse button too.
    to(&mut d, "Info panel");
    d.act(Act::Activate);
    for key in ["N", "Unknown05", "F4"] {
        d.press(key);
        assert_eq!(
            view(&d).help,
            "Pick a key that types nothing, such as F8 or Scroll Lock.",
            "{key}"
        );
    }
    d.press("ScrollLock");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: info panel Scroll Lock.");
    let free = pair(&mut d, "Info panel", "SET FREE").unwrap();
    let game = "F10 goes to the game again. In Community Edition, F10 opens";
    assert!(free.starts_with(game), "{free}");
    // Two of them swap.
    give(&mut d, "Info panel", "F12");
    assert_eq!(
        dialog(&d).1,
        "F12 is the key of the screenshot. Swap them? The screenshot then gets Scroll Lock.\n\nF12 \
         has another use in 2 of your 4 profiles.\n\nThe game then no longer sees F12. Its own key \
         setting stays as it is."
    );
    d.answer("SWAP THEM");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Screenshot").0, "Scroll Lock");
    d.act(Act::Delete);
    save(&mut d, &f);
    d.act(Act::Secondary);
    let (_, text, lines, _) = dialog(&d);
    assert_eq!(text, "These 3 keys go back to the standard.");
    assert_eq!(
        lines,
        [
            "Screenshot: Scroll Lock, back to F12",
            "Info panel: no key, back to F10",
            "The game sees F12 too, for Game Screenshot in Vanilla \
             and Iron Wrath"
        ]
    );
    d.answer("RESTORE");
    save(&mut d, &f);
    assert_eq!(shown(&d, "Info panel").0, "F10");
    assert_eq!(shown(&d, "Screenshot"), is("F12", KeyState::Usual, ""));
}

#[test]
fn the_window_does_not_take_a_key_of_ours() {
    let f = KeyFolders::default();
    let mut d = window(&f);
    give(&mut d, "Info panel", "F6");
    let (_, text, _, buttons) = dialog(&d);
    assert_eq!(
        text,
        "F6 is the key of the go-code menu. Change that first."
    );
    assert_eq!(buttons, ["ANOTHER KEY", "CANCEL"]);
    f.choose(Some(CE), "SmartGunRose", "Home");
    let mut d = window(&f);
    give(&mut d, "Info panel", "Home");
    assert_eq!(
        dialog(&d).1,
        format!("Home is the key of the weapon menu in {PACK}. Change that first.")
    );
}

#[test]
fn the_window_takes_a_key_from_the_game_or_shares_it() {
    let f = KeyFolders::default();
    for p in ["vanilla", PLAIN, CE] {
        own_ini(&f, p, "Home=ToggleTeamHold");
    }
    let mut d = window(&f);
    give(&mut d, "Info panel", "Home");
    let text = dialog(&d).1;
    let end = "Use Home for the info panel? The game then no longer sees Home. Its own key setting \
               stays as it is.";
    assert!(text.ends_with(end), "{text}");
    d.act(Act::Back);
    give(&mut d, "Screenshot", "Home");
    let text = dialog(&d).1;
    let end = "The game sees Home too: each press takes a picture and does Team Hold.";
    assert!(text.ends_with(end), "{text}");
    d.answer("USE HOME HERE");
    let [Effect::SaveKeys(asked)] = &d.asked[..] else {
        panic!("{:?}", d.asked);
    };
    let key = rs3_pad::Input::Key(rs3_pad::Key::Home);
    let over = Vec::new();
    assert_eq!(asked.changes[0].want, Some(Want::Key { key, over }));
}

#[test]
fn display_mode_names_the_key_in_use() {
    let help = |f: &KeyFolders| {
        let mut d = keys_page(f.view(), Input::Keys);
        d.act(Act::Back);
        d.acts(&[Act::Up; 6]);
        d.act(Act::Right);
        assert_eq!(view(&d).about.panel, "DISPLAY MODE");
        view(&d).about.text.to_string()
    };
    let f = KeyFolders::default();
    let end = "changes between the two while you play.";
    assert!(help(&f).ends_with(&format!("F11 or Alt+Enter {end}")));
    f.choose(None, "fullscreen", "F8");
    assert!(help(&f).ends_with(&format!("F8 or Alt+Enter {end}")));
    f.choose(None, "fullscreen", "none");
    let help = help(&f);
    assert!(help.ends_with(&format!(". Alt+Enter {end}")), "{help}");
}

/// Without a mod there is only vanilla, and it has no menus of ours. Their keys can be chosen already.
#[test]
fn without_a_mod_two_functions_do_not_get_one_key() {
    let mut view = KeyFolders::default().view();
    view.profiles.retain(|p| p.name == "vanilla");
    let mut d = keys_page(view, Input::Keys);
    give(&mut d, "Weapon menu", "NumPad0");
    assert_eq!(
        dialog(&d).1,
        "Keypad 0 is the key of the gear menu. Swap them? The gear menu then gets Keypad *."
    );
}

// ---- What the dialog says is what the next start does. Cases that once were not so; every function on
// every key is in `keys_told.rs`.

/// What is asked when this function gets this key.
fn asked(view: KeysView, label: &str, key: &str) -> (Desk, String, Vec<String>) {
    let mut d = keys_page(view, Input::Keys);
    d.asks();
    give(&mut d, label, key);
    let (_, text, lines, _) = dialog(&d);
    (d, text, lines)
}

/// The changes that are saved, after a yes.
fn saved(d: &mut Desk, yes: &str) -> Vec<Change> {
    d.answer(yes);
    let all = d.asks();
    let [Effect::SaveKeys(save)] = &all[..] else {
        panic!("{all:?}");
    };
    save.changes.clone()
}

fn leave(changes: &[Change]) -> Vec<String> {
    let of = |c: &Change| match &c.want {
        Some(Want::Key { over, .. }) => over.clone(),
        _ => Vec::new(),
    };
    changes.iter().flat_map(of).collect()
}

#[test]
fn a_swap_takes_no_key_of_the_game_unasked() {
    // The pack has a use for Keypad 0, and its gear menu is on Keypad + because of that.
    let f = KeyFolders::default();
    let (mut d, text, _) = asked(f.view(), "Gear menu", "F6");
    assert_eq!(
        text,
        format!(
            "F6 is the key of the go-code menu. Swap them? The go-code menu then gets Keypad 0.\n\n\
             `fov` then loses Keypad 0 in {PACK}."
        )
    );
    assert_eq!(leave(&saved(&mut d, "SWAP THEM")), ["fov"]);

    // Vanilla has a use for B, and only one of the two functions.
    let f = KeyFolders::default();
    own_ini(&f, PLAIN, "R=ToggleTeamHold");
    own_ini(&f, CE, "R=rmr");
    own_ini(&f, "vanilla", "B=Talk");
    f.choose(None, "SmartGunRose", "B");
    let (mut d, text, _) = asked(f.view(), "Weapon menu", "0");
    assert!(
        text.ends_with("\n\nTalk then loses B in Vanilla."),
        "{text}"
    );
    assert_eq!(leave(&saved(&mut d, "SWAP THEM")), ["Talk"]);

    // The pack's profile has a key of its own, so its use of R never lost it.
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "R over ToggleTeamHold");
    f.choose(Some(CE), "SmartGunRose", "K");
    let (mut d, text, _) = asked(f.view(), "Weapon menu", "SingleQuote");
    assert!(
        text.contains(&format!("`rmr` then loses R in {PACK}.")),
        "{text}"
    );
    assert!(text.contains("Team Hold stays without a key."), "{text}");
    let mut over = leave(&saved(&mut d, "SWAP THEM"));
    over.sort();
    assert_eq!(over, ["ToggleTeamHold", "rmr"]);
}

#[test]
fn a_swap_of_window_keys_says_what_the_game_sees() {
    let f = KeyFolders::default();
    let mut d = window(&f);
    give(&mut d, "Screenshot", "F10");
    let text = dialog(&d).1;
    assert_eq!(
        text,
        "F10 is the key of the info panel. Swap them? The info panel then gets F12.\n\nThe game then \
         no longer sees F12 for Game Screenshot in Vanilla and Iron Wrath."
    );
}

#[test]
fn a_swap_names_a_third_function_that_is_in_the_way() {
    let f = KeyFolders::default();
    f.choose(Some(PLAIN), "SmartRoe", "GreyStar");
    let (_, text, _) = asked(f.view(), "Weapon menu", "F6");
    assert!(
        text.starts_with(&format!(
            "F6 is the key of the go-code menu. Swap them? The go-code menu then has no key in Iron \
             Wrath. The go-code menu then gets Keypad * in {PACK}."
        )),
        "{text}"
    );
}

#[test]
fn a_second_standard_key_is_not_said_to_stay() {
    let f = KeyFolders::default();
    let (mut d, text, _) = asked(f.view(), "Weapon menu", "GreyPlus");
    assert_eq!(
        text,
        format!(
            "Keypad + is the key of the gear menu in {PACK}.\n\nUse Keypad + for the weapon menu?\n\n\
             The gear menu then has no key in {PACK}."
        )
    );
    let changes = saved(&mut d, "USE KEYPAD + HERE");
    choices::save(&f.data(), &changes).unwrap();
    let d = keys_for(f.view(), CE, Input::Keys);
    assert_eq!(shown(&d, "Weapon menu").0, "Keypad +");
    assert_eq!(shown(&d, "Gear menu").0, "No key");
}

#[test]
fn a_choice_has_leave_only_for_what_was_named() {
    let f = KeyFolders::default();
    f.choose(Some(PLAIN), "SmartGearRose", "R over ToggleTeamHold");
    let (mut d, text, _) = asked(f.view(), "Weapon menu", "R");
    assert_eq!(text.matches("Use R for").count(), 1, "{text}");
    assert!(
        text.contains("R is the key of the gear menu in Iron Wrath, and stays it there."),
        "{text}"
    );
    assert!(!text.contains("Team Hold"), "{text}");
    assert_eq!(leave(&saved(&mut d, "USE R HERE")), ["rmr"]);
}

#[test]
fn a_restore_names_the_functions_of_the_other_page() {
    // A menu has the standard key of the window.
    let f = KeyFolders::default();
    f.choose(None, "panel", "ScrollLock");
    f.choose(None, "SmartGunRose", "F10");
    let mut d = window(&f);
    d.act(Act::Secondary);
    assert_eq!(
        dialog(&d).2,
        [
            "Weapon menu: F10, then Keypad *, because F10 is a key of the window",
            "Info panel: Scroll Lock, back to F10"
        ]
    );
    assert_eq!(
        d.state.dialog_view().tail,
        "The game's own key settings stay as they are."
    );

    // The window has the standard key of a menu.
    let f = KeyFolders::default();
    f.choose(None, "SmartGoRose", "B");
    f.choose(None, "panel", "F6");
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Secondary);
    assert_eq!(
        dialog(&d).2,
        ["Go-code menu: B, then no key, because F6 is a key of the window"]
    );
}

#[test]
fn no_key_in_a_profile_and_for_all_comes_back_too() {
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "none");
    f.choose(Some(CE), "SmartGunRose", "none");
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    d.acts(&[Act::Secondary, Act::Secondary]);
    assert!(d.state.dialog_view().checked);
    d.answer("RESTORE");
    save(&mut d, &f);
    let gun = |f: &KeyFolders, p| shown(&keys_for(f.view(), p, Input::Keys), "Weapon menu").0;
    assert_eq!(
        (gun(&f, CE), gun(&f, PLAIN)),
        ("Keypad *".into(), "Keypad *".into())
    );

    // The profile alone: it has a choice of its own, though it changes nothing yet.
    f.choose(None, "SmartGunRose", "none");
    f.choose(Some(CE), "SmartGunRose", "none");
    let mut d = keys_for(f.view(), CE, Input::Keys);
    d.asks();
    d.act(Act::Secondary);
    assert_eq!(dialog(&d).2, ["Weapon menu: the same key as now"]);
    d.answer("RESTORE");
    save(&mut d, &f);
    f.choose(None, "SmartGunRose", "B");
    assert_eq!(gun(&f, CE), "B");
}

#[test]
fn a_restore_in_one_profile_names_the_key_that_it_gets() {
    for (key, line) in [
        ("NumPad0 over fov", "Gear menu: Keypad 0, back to Keypad +"),
        ("B", "Gear menu: B, back to Keypad +"),
    ] {
        let f = KeyFolders::default();
        f.choose(Some(CE), "SmartGearRose", key);
        let mut d = keys_for(f.view(), CE, Input::Keys);
        d.act(Act::Secondary);
        let lines = dialog(&d).2;
        assert_eq!(lines[0], line);
        if key.starts_with("Num") {
            assert!(
                lines.contains(&"Keypad 0 is free for `fov` again".to_string()),
                "{lines:?}"
            );
        }
    }
}

#[test]
fn the_window_names_every_function_with_its_profiles() {
    let f = KeyFolders::default();
    f.choose(Some(CE), "SmartGunRose", "Home");
    f.choose(Some(PLAIN), "SmartGearRose", "Home");
    let mut d = window(&f);
    give(&mut d, "Info panel", "Home");
    let text = dialog(&d).1;
    assert!(
        text.contains(&format!("of the weapon menu in {PACK}"))
            && text.contains("of the gear menu in Iron Wrath"),
        "{text}"
    );
}

#[test]
fn keys_that_cannot_be_read_show_the_standard_window_keys() {
    let mut d = page_state("keys-unreadable", Input::Keys);
    d.acts(&[Act::Back, Act::Down, Act::Right]);
    let v = view(&d);
    assert_eq!(v.title, "WINDOW");
    let rows: Vec<String> = v.rows.iter().map(|r| r.value.into()).collect();
    assert_eq!(rows, ["F11", "F12", "F10"]);
    assert_eq!(pair(&mut d, "Info panel", "SET FREE"), None);
}

/// The answer of a slow disk, when the player is somewhere else by then.
#[test]
fn a_late_save_opens_nothing_on_another_page() {
    let f = KeyFolders::default();
    let start = || {
        own_ini(&f, PLAIN, "");
        let mut d = keys_for(f.view(), PLAIN, Input::Keys);
        give(&mut d, "Weapon menu", "B");
        d.asks();
        own_ini(&f, PLAIN, "B=Talk");
        d
    };
    let why = "The key of the weapon menu: other keys changed meanwhile. Choose again.";
    let changed = |d: &mut Desk| {
        let next = d.state.keys_saved(KeysSaved::Changed, f.view());
        d.hear(next);
        assert!(!d.state.dialog_view().open && !d.state.waits_for_key());
        assert_eq!(d.asks(), []);
    };
    let mut d = start();
    d.acts(&[Act::Back, Act::Down, Act::Right]);
    assert_eq!(view(&d).title, "WINDOW");
    changed(&mut d);
    assert_eq!(view(&d).help, format!("Not saved. {why}"));

    let mut d = start();
    d.page(Screen::Home);
    changed(&mut d);
    let help = d.state.home().help;
    assert_eq!(
        (help.head.as_str(), help.text.as_str()),
        ("Your key was not saved.", why)
    );
}

#[test]
fn an_old_read_does_not_replace_a_newer_one() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    give(&mut d, "Weapon menu", "B");
    d.asks();
    f.choose(None, "SmartTeamRose", "J");
    d.state.keys_read(f.view());
    let next = d.state.keys_saved(KeysSaved::Yes, None);
    d.hear(next);
    assert_eq!(view(&d).help, "Saved: weapon menu B.");
    assert_eq!(shown(&d, "Team menu").0, "J");
}

#[test]
fn a_game_and_the_other_pages_wait_for_the_keys() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    assert_eq!(d.state.waits_for(), None);
    give(&mut d, "Weapon menu", "B");
    assert_eq!(d.state.waits_for(), Some("Saving your keys..."));
    d.asks();
    d.page(Screen::Home);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [], "no game");
    let next = d.state.keys_saved(KeysSaved::Yes, f.view());
    d.hear(next);
    assert_eq!(d.state.waits_for(), None);
}

#[test]
fn a_waiting_window_function_does_not_ask_for_the_mouse() {
    let f = KeyFolders::default();
    for from in [Input::Keys, Input::Pad] {
        let mut d = window(&f);
        d.from = from;
        d.act(Act::Activate);
        let help = view(&d).about.text;
        assert!(
            help.contains("types nothing") && !help.contains("mouse"),
            "{help}"
        );
    }
}

#[test]
fn the_letter_of_restore_does_nothing_while_a_function_waits() {
    let f = KeyFolders::default();
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Activate);
    assert!(d.state.waits_for_key());
    assert!(!d.state.letter("r"));
    assert!(d.state.waits_for_key() && !d.state.dialog_view().open);
}

/// The uses under a key are those of the profile that the change is for.
#[test]
fn a_choice_for_one_profile_names_nothing_of_another() {
    let f = KeyFolders::default();
    own_ini(&f, PLAIN, "R=ToggleTeamHold");
    own_ini(&f, CE, "R=rmr");
    f.choose(Some(CE), "SmartCommand", "R over rmr");
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    d.asks();
    give(&mut d, "Quick order", "R");
    let text = dialog(&d).1;
    assert!(text.contains("Team Hold"), "{text}");
    assert!(!text.contains("rmr"), "{text}");
}

#[test]
fn an_order_of_the_controller_under_a_function_has_its_name() {
    let f = KeyFolders::default();
    own_ini(&f, PLAIN, "O=Cover_EX");
    f.choose(Some(PLAIN), "SmartGunRose", "O over Cover_EX");
    let mut d = keys_for(f.view(), PLAIN, Input::Keys);
    d.asks();
    give(&mut d, "Team menu", "O");
    let text = dialog(&d).1;
    assert!(text.ends_with("Cover stays without a key."), "{text}");
}

/// The other function gets the key that this one really has, not the one that it only wants.
#[test]
fn a_swap_gives_the_key_that_the_function_has() {
    // The info panel took F10 and leaves it: the go-code menu is on F6.
    let f = KeyFolders::default();
    f.choose(None, "SmartGoRose", "F10");
    let (mut d, text, _) = asked(f.view(), "Go-code menu", "SingleQuote");
    assert_eq!(
        text,
        "' is the key of the team menu. Swap them? The team menu then gets F6."
    );
    d.answer("SWAP THEM");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: go-code menu ', team menu F6.");
    assert_eq!(shown(&d, "Team menu").0, "F6");

    // Both want one key, and the later choice has it.
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "SingleQuote");
    f.choose(None, "SmartTeamRose", "SingleQuote");
    let (mut d, _, _) = asked(f.view(), "Weapon menu", "SingleQuote");
    d.answer("SWAP THEM");
    save(&mut d, &f);
    assert_eq!(view(&d).help, "Saved: weapon menu ', team menu Keypad *.");
    assert_eq!(shown(&d, "Weapon menu").0, "'");
    assert_eq!(shown(&d, "Team menu").0, "Keypad *");
}

/// A choice for all profiles that no profile follows: it goes back too, or the profile would follow it then.
#[test]
fn a_restore_with_the_box_leaves_no_choice_that_waits() {
    let f = KeyFolders::default();
    f.choose(None, "SmartGearRose", "NumPad0 over fov");
    f.choose(Some(CE), "SmartGearRose", "K");
    let mut d = keys_page(f.view(), Input::Keys);
    d.asks();
    d.acts(&[Act::Secondary, Act::Secondary]);
    assert!(d.state.dialog_view().checked);
    let lines = dialog(&d).2;
    assert_eq!(lines, [format!("Gear menu in {PACK}: K, then Keypad +")]);
    d.answer("RESTORE");
    save(&mut d, &f);
    let d = keys_for(f.view(), CE, Input::Keys);
    assert_eq!(shown(&d, "Gear menu").0, "Keypad +");
}

/// What the player read is what is checked before the save, also when the page has newer keys by then.
#[test]
fn a_restore_saves_what_its_dialog_said() {
    for tick in [false, true] {
        let f = KeyFolders::default();
        own_ini(&f, PLAIN, "");
        f.choose(None, "SmartGunRose", "B");
        f.choose(Some(CE), "SmartRoe", "H");
        let was = f.view();
        let mut d = keys_page(f.view(), Input::Keys);
        d.asks();
        d.act(Act::Secondary);
        if tick {
            d.act(Act::Secondary);
        }
        // Now the weapon menu cannot have its standard key in one of the profiles.
        own_ini(&f, PLAIN, "GreyStar=Talk");
        d.state.keys_read(f.view());
        d.answer("RESTORE");
        let all = d.asks();
        let [Effect::SaveKeys(save)] = &all[..] else {
            panic!("{all:?}");
        };
        let told = save.told.as_ref().unwrap();
        assert_eq!(*told, was.difference(&was.after(&save.changes)));
        let now = f.view();
        assert_ne!(*told, now.difference(&now.after(&save.changes)));
    }
}

/// Whatever became of the keys: a save that did not happen is told, and nothing else is saved for it.
#[test]
fn a_refused_save_always_says_so() {
    let why = "Not saved. The key of the weapon menu: other keys changed meanwhile. Choose again.";
    let gone = |f: &KeyFolders| {
        let mut v = f.view();
        v.profiles.retain(|p| p.name != CE);
        v
    };
    let broken = |f: &KeyFolders| {
        let mut v = f.view();
        let p = v.profiles.iter_mut().find(|p| p.name == CE);
        p.unwrap().keys = Err("made up".into());
        v
    };
    let has_it = |f: &KeyFolders| {
        f.choose(Some(CE), "SmartGunRose", "B");
        f.view()
    };
    let unreadable = |_: &KeyFolders| KeysView::unreadable("made up".into());
    type Now<'a> = &'a dyn Fn(&KeyFolders) -> KeysView;
    let all: [(&str, Now); 4] = [
        ("the profile is gone", &gone),
        ("it is not complete", &broken),
        ("it has the key now", &has_it),
        ("the keys cannot be read", &unreadable),
    ];
    for (what, now) in all {
        let f = KeyFolders::default();
        let mut d = keys_for(f.view(), CE, Input::Keys);
        give(&mut d, "Weapon menu", "B");
        d.asks();
        let next = d.state.keys_saved(KeysSaved::Changed, now(&f));
        d.hear(next);
        assert_eq!(d.asks(), [], "{what}");
        assert!(!d.state.dialog_view().open && !d.state.waits_for_key());
        assert!(d.state.waits_for().is_none(), "{what}");
        let help = view(&d).help;
        assert!(help == why, "{what}: {help}");
    }
}

/// The keys of the window are for all profiles, whichever is chosen on the other page.
#[test]
fn a_window_function_without_a_key_names_the_profiles() {
    let f = KeyFolders::default();
    own_ini(&f, CE, "F10=Shot");
    own_ini(&f, PLAIN, "");
    let mut d = keys_for(f.view(), CE, Input::Keys);
    d.asks();
    d.acts(&[Act::Back, Act::Down, Act::Right]);
    to(&mut d, "Info panel");
    d.act(Act::Delete);
    let rest = format!(" F10 is free for Game Screenshot again in {PACK}.");
    save(&mut d, &f);
    let help = view(&d).help;
    assert_eq!(help, format!("Saved: info panel has no key.{rest}"));
}

/// The row shows the key that is chosen. Where it is not to be had, pressing it once more asks for it.
#[test]
fn the_shown_key_is_asked_for_again_where_it_is_missing() {
    // Another function has it.
    let f = KeyFolders::default();
    f.choose(None, "ToggleRadioSilence", "B");
    f.choose(None, "SmartTeamRose", "B");
    let (_, text, _) = asked(f.view(), "Radio silence", "B");
    assert!(text.starts_with("B is the key of the team menu."), "{text}");

    // A profile cannot have its own choice, and the game has a use on this one there.
    let f = KeyFolders::default();
    own_ini(&f, CE, "B=Talk\r\nF5=rmr");
    f.choose(Some(CE), "SmartCommand", "B");
    let (_, text, lines) = asked(f.view(), "Quick order", "F5");
    assert!(
        format!("{text}{lines:?}").contains("rmr"),
        "{text} {lines:?}"
    );

    // Nothing would change: nothing is asked or saved.
    let mut d = keys_page(KeyFolders::default().view(), Input::Keys);
    d.asks();
    give(&mut d, "Quick order", "F5");
    assert!(!d.state.dialog_view().open);
    assert_eq!(d.asks(), []);
}

#[test]
fn a_restore_names_a_profile_with_a_choice_of_its_own_that_changes_too() {
    let f = KeyFolders::default();
    own_ini(&f, CE, "B=Talk");
    f.choose(None, "SmartTeamRose", "none");
    f.choose(Some(CE), "SmartTeamRose", "B");
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Secondary);
    assert_eq!(
        dialog(&d).2,
        [
            "Team menu: no key, back to '",
            &format!("Team menu in {PACK}: no key, then '")
        ]
    );
}

#[test]
fn a_restore_names_the_profiles_that_stay_as_they_are() {
    let f = KeyFolders::default();
    f.choose(None, "SmartRoe", "none");
    let lines = |f: &KeyFolders| {
        let mut d = keys_page(f.view(), Input::Keys);
        d.act(Act::Secondary);
        dialog(&d).2
    };
    let all = "Rules of engagement: no key, back to Keypad 4";
    own_ini(&f, PLAIN, "NumPad4=Talk");
    let one = "Rules of engagement in Iron Wrath: stay without a key";
    assert_eq!(lines(&f), [all, one]);

    // A line has room for two names.
    for name in ["Alpha", "Bravo", "Delta"] {
        let mut p = ModProfile::load(&f.data(), PLAIN).unwrap();
        p.name = name.into();
        p.save(&f.data()).unwrap();
        own_ini(&f, name, "NumPad4=Talk");
    }
    let lines = lines(&f);
    assert_eq!(lines[0], all);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[1].ends_with(" and 2 more: stay without a key"),
        "{lines:?}"
    );
}

/// The end of a line is cut when it is too long, and there is the key.
#[test]
fn a_line_of_a_restore_has_one_long_name() {
    let f = KeyFolders::default();
    f.choose(None, "SmartRoe", "none");
    for name in ["A longer name of mine", "B longer name of mine"] {
        let mut p = ModProfile::load(&f.data(), PLAIN).unwrap();
        p.name = name.into();
        p.save(&f.data()).unwrap();
        own_ini(&f, name, "NumPad4=Talk");
    }
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Secondary);
    let line = &dialog(&d).2[1];
    assert!(line.ends_with(" and 1 more: stay without a key"), "{line}");
    assert!(line.chars().count() <= 76, "{line}");

    // A name that is too long alone is cut, not the end of the line.
    let mut p = ModProfile::load(&f.data(), "A longer name of mine").unwrap();
    p.title = Some("A name that somebody typed for as long as there was room".into());
    p.save(&f.data()).unwrap();
    let mut d = keys_page(f.view(), Input::Keys);
    d.act(Act::Secondary);
    let line = &dialog(&d).2[1];
    assert!(
        line.contains("\u{2026} and 1 more: stay without a key"),
        "{line}"
    );
    assert!(line.chars().count() <= 76, "{line}");
}

/// Another function of the window gets its key back, and the game sees that one.
#[test]
fn no_key_says_what_the_game_sees_then() {
    let f = KeyFolders::default();
    own_ini(&f, CE, "F12=Talk");
    f.choose(None, "panel", "F12");
    let mut d = window(&f);
    to(&mut d, "Info panel");
    d.act(Act::Delete);
    save(&mut d, &f);
    let help = view(&d).help;
    let sees = "The game sees F12 too: each press takes a picture and does ";
    assert!(help.contains("The screenshot then gets F12."), "{help}");
    assert!(help.contains(sees), "{help}");
}
