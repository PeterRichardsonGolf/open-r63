//! What the pad's buttons and the keys do on the screens: the design's tables, row by row, with
//! made-up pads. No device, no display and no waiting.

use rs3_launch::launcher::Ended;
use rs3_launcher::facts::{Facts, Profile, Trouble, VANILLA};
use rs3_launcher::input::{Act, Heard, PadKind, PadNow, Pads, Polled, act_of_key};
use rs3_launcher::mods::{Did, Job};
use rs3_launcher::state::{Effect, Input, Screen, State};
use rs3_launcher::ui::Area;
use rs3_pad::PadState;
use rs3_pad::layout::Btn;
use slint::platform::Key;
use slint::{Model, SharedString};

mod setup_states;
use setup_states::setup_state;
mod page_states;
use page_states::page_state;

/// A whole path on this system.
const GAME: &str = if cfg!(windows) {
    "C:/games/rs3"
} else {
    "/games/rs3"
};
const XBOX: PadNow = PadNow {
    kind: PadKind::Other,
    game_supports: true,
};
const STEAM: PadNow = PadNow {
    kind: PadKind::SteamController,
    game_supports: true,
};
const DUALSENSE: PadNow = PadNow {
    kind: PadKind::PlayStation,
    game_supports: true,
};
/// A pad that works here and not in the game. [`PadNow::new`] makes none.
const LAUNCHER_ONLY: PadNow = PadNow {
    kind: PadKind::Other,
    game_supports: false,
};

fn facts() -> Facts {
    let profile = |name: &str| Profile {
        name: name.into(),
        what: "a mod".into(),
        source: "your Steam folder".into(),
        ..Profile::default()
    };
    Facts {
        set_up: true,
        game_dir: GAME.into(),
        profiles: [VANILLA, "Iron Wrath", "Zombies"].map(profile).into(),
        last_profile: Some("Iron Wrath".into()),
        vanilla_ready: true,
        ..Facts::default()
    }
}

/// The launcher in a player's hands: pads, a keyboard and the state of the screens.
struct Desk {
    state: State,
    pads: Pads,
    connected: Vec<(u32, PadNow, PadState)>,
    now: f64,
    active: bool,
    /// The pads are open.
    opened: bool,
}

impl Desk {
    fn new(state: State, pads: &[PadNow]) -> Self {
        let connected = (1..).zip(pads).map(|(id, p)| (id, *p, PadState::default()));
        let mut d = Self {
            state,
            pads: Pads::default(),
            connected: connected.collect(),
            now: 0.0,
            active: true,
            opened: true,
        };
        assert_eq!(d.look(), []);
        d
    }

    /// One look at the pads, 8 ms after the last.
    fn look(&mut self) -> Vec<Effect> {
        self.now += 0.008;
        let mut out = Vec::new();
        let polled = self.connected.iter();
        let polled: Vec<Polled> = polled
            .map(|(id, what, state)| (*id, *what, self.opened.then(|| state.clone())))
            .collect();
        for h in self.pads.hear(self.now, &polled, self.active) {
            match h {
                Heard::Used(p) => self.state.pad_used(p),
                Heard::Unplugged => self.state.pad_unplugged(),
                Heard::Act(a) => out.extend(self.state.act(a, Input::Pad)),
            }
        }
        out
    }

    fn hold(&mut self, pad: usize, buttons: &[Btn]) -> Vec<Effect> {
        self.connected[pad].2.buttons = buttons.iter().map(|b| b.bit()).sum();
        self.look()
    }

    fn press(&mut self, b: Btn) -> Vec<Effect> {
        let out = self.hold(0, &[b]);
        assert_eq!(self.hold(0, &[]), []);
        out
    }

    fn key(&mut self, k: Keys) -> Vec<Effect> {
        let act = act_of_key(&k.0, k.1, k.2, false).expect("a key with a meaning");
        self.state.act(act, Input::Keys)
    }
}

/// A key with Ctrl and Shift.
#[derive(Clone)]
struct Keys(SharedString, bool, bool);

fn key(k: Key) -> Keys {
    Keys(k.into(), false, false)
}

fn ctrl(text: &str) -> Keys {
    Keys(text.into(), true, false)
}

/// What the player sees of it, in short.
fn seen(s: &State, effects: &[Effect]) -> String {
    let f = s.focus();
    let mut out = format!("{:?}", s.screen);
    if s.dialog_view().open {
        out += &format!(" [{}]", s.dialog_view().title);
    }
    if s.screen == Screen::Home {
        let home = s.home();
        let name = home.rows.row_data(home.selected as usize).unwrap().name;
        out += &format!(" {name} {:?}{}", f.area, f.index);
    } else if s.entry_view().open {
        out += &format!(" [{}]", s.entry_view().title);
    } else if [Screen::Mods, Screen::Settings, Screen::News].contains(&s.screen) {
        out += &format!(" {:?}{}", f.area, f.index);
    }
    for e in effects {
        out += &format!(" {e:?}");
    }
    out
}

fn home() -> State {
    State::new(facts())
}

fn blocked() -> State {
    State::new(Facts {
        vanilla_ready: false,
        changed_files: vec!["Maps/A.rsm".into()],
        last_profile: Some(VANILLA.into()),
        ..facts()
    })
}

fn missing() -> State {
    State::new(Facts {
        game_missing: true,
        ..facts()
    })
}

fn changed() -> State {
    State::new(Facts {
        folder_changed: true,
        ..facts()
    })
}

fn broken() -> State {
    let t = Trouble {
        damaged: vec!["System/IronWrath.u".into()],
        ..Trouble::default()
    };
    State::new(Facts {
        trouble: Some(("Iron Wrath".into(), t)),
        ..facts()
    })
}

fn quitting() -> State {
    let mut s = home();
    s.act(Act::AskQuit, Input::Keys);
    s
}

fn at(screen: Screen) -> State {
    let mut s = home();
    s.screen = screen;
    s
}

fn not_set_up() -> State {
    State::new(Facts::default())
}

/// The design's pad table and its keyboard table. Each row: where, the button, the keys that do
/// the same, and what comes of it.
#[test]
fn every_row_of_the_pad_and_keyboard_tables() {
    let check = format!("Setup Setup(1, Check({GAME:?}))").leak();
    use Btn::{DDown, DLeft, DRight, DUp, East, LShoulder, North, RShoulder, South, Start, West};
    let backtab = || Keys(Key::Backtab.into(), true, true);
    let tab = || Keys(Key::Tab.into(), true, false);
    let (enter, space, esc) = (key(Key::Return), key(Key::Space), key(Key::Escape));
    type Row = (&'static str, fn() -> State, Btn, Vec<Keys>, &'static str);
    let import: &str = format!(
        r#"Mods Preview0 Mods(3, Import {{ pack: {:?}, answers: [("Zombies", Answer {{ newer: KeepBoth, name: Some("Zombies (pack)") }})] }})"#,
        page_states::PACK
    )
    .leak();
    let rows: Vec<Row> = vec![
        // A
        (
            "Home",
            home,
            South,
            vec![enter.clone(), space.clone()],
            r#"Home Iron Wrath List0 Play("Iron Wrath")"#,
        ),
        (
            "Vanilla is blocked",
            blocked,
            South,
            vec![enter.clone()],
            "Home Vanilla List0 OpenSteam",
        ),
        (
            "the folder is missing",
            missing,
            South,
            vec![enter.clone()],
            "Setup Setup(1, Find)",
        ),
        (
            "a dialog",
            quitting,
            South,
            vec![enter.clone(), space.clone()],
            "Home Iron Wrath List0",
        ),
        // B
        (
            "a page",
            || at(Screen::Mods),
            East,
            vec![esc.clone()],
            "Home Iron Wrath List0",
        ),
        (
            "a dialog",
            quitting,
            East,
            vec![esc.clone()],
            "Home Iron Wrath List0",
        ),
        (
            "Home",
            home,
            East,
            vec![ctrl("q")],
            "Home [QUIT OPEN-R63?] Iron Wrath Dialog1",
        ),
        // X
        (
            "a profile to repair",
            broken,
            West,
            vec![key(Key::F2)],
            r#"Home Iron Wrath List0 Repair("Iron Wrath")"#,
        ),
        (
            "Vanilla is blocked",
            blocked,
            West,
            vec![key(Key::F2)],
            "Home [CHANGED FILES] Vanilla Dialog0",
        ),
        (
            "Home",
            home,
            West,
            vec![key(Key::F2)],
            "Home Iron Wrath List0",
        ),
        // Y
        (
            "Vanilla is blocked",
            blocked,
            North,
            vec![key(Key::F5)],
            "Home Vanilla List0 CheckAgain",
        ),
        (
            "the folder is missing",
            missing,
            North,
            vec![key(Key::F5)],
            "Home Iron Wrath List0 CheckAgain",
        ),
        (
            "the folder changed",
            changed,
            North,
            vec![key(Key::F5)],
            check,
        ),
        // Setup
        (
            "Setup, a folder is found",
            || setup_state("setup-find", Input::Keys).state,
            South,
            vec![enter.clone(), space.clone()],
            r#"Setup Setup(2, Check("/data/player/Steam/steamapps/common/Rainbow Six 3 Gold"))"#,
        ),
        (
            "Setup, no folder is found",
            || setup_state("setup-find-none", Input::Keys).state,
            North,
            vec![key(Key::F5)],
            "Setup Setup(2, Find)",
        ),
        (
            "Setup, the pack is offered",
            || setup_state("setup-pack", Input::Keys).state,
            West,
            vec![key(Key::F2)],
            r#"Setup Setup(5, Decline("/data/player/Games/Rainbow Six 3 Community Edition"))"#,
        ),
        (
            "Setup, copying",
            || setup_state("setup-copying", Input::Keys).state,
            East,
            vec![esc.clone()],
            "Setup [STOP COPYING?]",
        ),
        // The pages
        (
            "a mod profile",
            || at(Screen::Mods),
            West,
            vec![key(Key::F2)],
            "Mods [RENAME MOD PROFILE]",
        ),
        (
            "Mods, a button",
            || page_state("mods-button", Input::Keys).state,
            East,
            vec![esc.clone()],
            "Mods List1",
        ),
        (
            "Mods, importing",
            || page_state("import-copying", Input::Keys).state,
            East,
            vec![esc.clone()],
            "Mods [STOP THE IMPORT?] Dialog1",
        ),
        (
            "Mods, a question about a mod",
            || page_state("import-newer", Input::Keys).state,
            South,
            vec![enter.clone(), space.clone()],
            import,
        ),
        (
            "Settings, a row",
            || page_state("settings-row", Input::Keys).state,
            East,
            vec![esc.clone()],
            "Settings List0",
        ),
        (
            "Settings, a number",
            || page_state("settings-row", Input::Keys).state,
            Btn::DRight,
            vec![key(Key::RightArrow)],
            r#"Settings Table4 SaveSettings([("fov", Some("95"))])"#,
        ),
        (
            "Settings",
            || page_state("settings", Input::Keys).state,
            West,
            vec![key(Key::F2)],
            "Settings [RESTORE DISPLAY DEFAULTS?] Dialog1",
        ),
        (
            "News, offline",
            || page_state("news-offline", Input::Keys).state,
            North,
            vec![key(Key::F5)],
            "News Preview0 CheckReleases",
        ),
        // F1 and the View button
        (
            "Home",
            home,
            Btn::Back,
            vec![key(Key::F1)],
            "Home [REPORT A PROBLEM] Iron Wrath Dialog0 ReadRuns",
        ),
        // LB and RB
        (
            "Home",
            home,
            RShoulder,
            vec![tab(), ctrl("2")],
            "Mods List0",
        ),
        (
            "Mods",
            || at(Screen::Mods),
            RShoulder,
            vec![tab(), ctrl("3")],
            "Settings List0 ReadSettings",
        ),
        (
            "Home",
            home,
            LShoulder,
            vec![backtab(), ctrl("4")],
            "News Preview0",
        ),
        (
            "Mods",
            || at(Screen::Mods),
            LShoulder,
            vec![backtab(), ctrl("1")],
            "Home Iron Wrath List0",
        ),
        (
            "not in a dialog",
            quitting,
            RShoulder,
            vec![tab(), ctrl("2")],
            "Home [QUIT OPEN-R63?] Iron Wrath Dialog1",
        ),
        (
            "not in Setup",
            not_set_up,
            RShoulder,
            vec![tab(), ctrl("2")],
            "Setup",
        ),
        (
            "not in Setup again",
            || at(Screen::Setup),
            LShoulder,
            vec![backtab()],
            "Setup",
        ),
        // The D-pad
        (
            "Home",
            home,
            DUp,
            vec![key(Key::UpArrow)],
            "Home Vanilla List0",
        ),
        (
            "Home",
            home,
            DDown,
            vec![key(Key::DownArrow)],
            "Home Zombies List0",
        ),
        (
            "Home",
            home,
            DRight,
            vec![key(Key::RightArrow)],
            "Home Iron Wrath Preview0",
        ),
        (
            "a dialog",
            quitting,
            DLeft,
            vec![key(Key::LeftArrow)],
            "Home [QUIT OPEN-R63?] Iron Wrath Dialog0",
        ),
        // Menu is for the on-screen keyboard only.
        ("Home", home, Start, vec![], "Home Iron Wrath List0"),
    ];
    for (place, start, button, keys, wanted) in rows {
        let mut d = Desk::new(start(), &[STEAM]);
        let effects = d.press(button);
        assert_eq!(seen(&d.state, &effects), wanted, "{place}: {button:?}");
        for k in keys {
            let mut d = Desk::new(start(), &[]);
            let name = k.0.clone();
            let effects = d.key(k);
            assert_eq!(seen(&d.state, &effects), wanted, "{place}: key {name:?}");
        }
    }
    // The rows that are the keyboard's alone.
    let mut d = Desk::new(home(), &[]);
    d.key(esc);
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath List0", "Esc on Home");
    // List, preview, PLAY, QUIT.
    for wanted in ["Preview0", "Play0", "Quit0", "List0"] {
        d.key(key(Key::Tab));
        assert_eq!(seen(&d.state, &[]), format!("Home Iron Wrath {wanted}"));
    }
    d.key(Keys(Key::Backtab.into(), false, true));
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath Quit0");
}

#[test]
fn the_left_stick_moves_the_focus() {
    let mut d = Desk::new(home(), &[XBOX]);
    d.connected[0].2.ly = 0.9;
    d.look();
    assert_eq!(seen(&d.state, &[]), "Home Zombies List0");
}

/// 400 ms, then every 100 ms.
#[test]
fn a_held_direction_goes_on() {
    let mut f = facts();
    let one = f.profiles[2].clone();
    f.profiles.extend((0..20).map(|_| one.clone()));
    f.last_profile = Some(VANILLA.into());
    let mut d = Desk::new(State::new(f), &[XBOX]);
    let start = d.now + 0.008;
    d.hold(0, &[Btn::DDown]);
    let mut moves = vec![0.0];
    let mut row = 1;
    while d.now < start + 0.85 {
        d.look();
        let selected = d.state.home().selected;
        if selected != row {
            assert_eq!(selected, row + 1);
            row = selected;
            moves.push(d.now - start);
        }
    }
    assert_eq!(moves.len(), 6, "{moves:?}");
    for (at, wanted) in moves.iter().zip([0.0, 0.4, 0.5, 0.6, 0.7, 0.8]) {
        assert!((0.0..0.009).contains(&(at - wanted + 1e-6)), "{moves:?}");
    }
    // A key repeats by itself, as the system is set up; one that presses something does not.
    let held = |k: Key| act_of_key(&SharedString::from(k), false, false, true);
    assert_eq!(held(Key::DownArrow), Some(Act::Down));
    for k in [Key::Return, Key::Space, Key::Escape, Key::F2, Key::F5] {
        assert_eq!(held(k), None);
    }
    assert_eq!(act_of_key("q", true, false, true), None);
}

/// The design's focus table, as far as its screens are there.
#[test]
fn every_row_of_the_focus_table() {
    // Home starts on the last-played profile, and without one on the first that can play.
    assert_eq!(seen(&home(), &[]), "Home Iron Wrath List0");
    let first = |vanilla_ready| {
        State::new(Facts {
            last_profile: None,
            vanilla_ready,
            ..facts()
        })
    };
    assert_eq!(seen(&first(true), &[]), "Home Vanilla List0");
    assert_eq!(seen(&first(false), &[]), "Home Iron Wrath List0");

    // A dialog starts on the safe button, holds the focus, and gives it back.
    let mut d = Desk::new(home(), &[XBOX]);
    for b in [Btn::DRight, Btn::DDown, Btn::DLeft] {
        d.press(b);
    }
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath Quit0");
    d.press(Btn::South);
    let open = "Home [QUIT OPEN-R63?] Iron Wrath Dialog";
    assert_eq!(seen(&d.state, &[]), format!("{open}1"));
    use Btn::{DDown, DLeft, DRight, DUp, LShoulder, North, RShoulder, Start, West};
    for b in [
        DUp, DUp, DLeft, DDown, DRight, DRight, LShoulder, RShoulder, North, West, Start,
    ] {
        d.press(b);
        let now = seen(&d.state, &[]);
        assert!(now.starts_with(open), "{b:?}: {now}");
    }
    d.key(key(Key::Tab));
    assert_eq!(seen(&d.state, &[]), format!("{open}0"));
    d.press(Btn::East);
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath Quit0");

    // A click selects and shows no brackets.
    d.state.click(Area::List, 2);
    assert_eq!(seen(&d.state, &[]), "Home Zombies List0");
    assert!(!d.state.focus().shown);
}

#[test]
fn the_brackets_go_with_the_mouse_and_come_back() {
    let mut d = Desk::new(home(), &[XBOX]);
    for back in [Btn::DDown, Btn::DUp] {
        d.press(back);
        assert!(d.state.focus().shown);
        assert!(d.state.pointer());
        assert!(!d.state.focus().shown);
    }
    d.key(key(Key::DownArrow));
    assert!(d.state.focus().shown);
}

/// The first hint's button or key.
fn first_hint(d: &Desk) -> String {
    let hint = d.state.hints().remove(0);
    hint.keys.row_data(0).unwrap().label.into()
}

#[test]
fn unplugging_keeps_the_focus_and_the_dialog() {
    let mut d = Desk::new(home(), &[XBOX]);
    d.press(Btn::DRight);
    d.press(Btn::East);
    d.press(Btn::East);
    d.press(Btn::DLeft);
    assert_eq!(first_hint(&d), "A");
    let before = seen(&d.state, &[]);
    assert!(before.contains("QUIT OPEN-R63?"), "{before}");
    let pad = d.connected.remove(0);
    d.look();
    assert_eq!(seen(&d.state, &[]), before);
    assert_eq!(first_hint(&d), "Enter", "keys, as there is no pad");
    assert!(d.state.focus().shown);
    // It comes back, under another number.
    d.connected.push((7, pad.1, PadState::default()));
    d.look();
    assert_eq!(first_hint(&d), "Enter", "not before it is used");
    d.press(Btn::DRight);
    assert_eq!(first_hint(&d), "A");
}

#[test]
fn a_second_pad_changes_nothing_until_it_is_used() {
    let mut d = Desk::new(home(), &[XBOX]);
    d.press(Btn::DDown);
    d.connected.push((2, DUALSENSE, PadState::default()));
    let before = seen(&d.state, &[]);
    d.look();
    assert_eq!((seen(&d.state, &[]), d.state.shapes()), (before, false));
    d.hold(1, &[Btn::DUp]);
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath List0");
    assert!(d.state.shapes(), "the shapes of the pad in use");
    d.hold(1, &[]);
    // The other one goes: nothing to say.
    d.connected.remove(0);
    d.look();
    assert_eq!(first_hint(&d), "A");
}

/// With another window in front the pad is for that one.
#[test]
fn a_pad_does_nothing_while_the_window_is_in_the_background() {
    let mut d = Desk::new(home(), &[XBOX]);
    d.active = false;
    assert_eq!(d.press(Btn::South), []);
    d.hold(0, &[Btn::South, Btn::DDown]);
    d.active = true;
    for _ in 0..100 {
        assert_eq!(d.look(), [], "still held from before");
    }
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath List0");
    d.hold(0, &[]);
    assert_eq!(d.press(Btn::DDown), []);
    assert_eq!(seen(&d.state, &[]), "Home Zombies List0");
}

/// A pad is listened to a moment after the window comes to the front. What is held by then is no
/// press, and the pad is still the one in use.
#[test]
fn a_button_held_while_its_pad_is_opened_is_no_press() {
    let mut d = Desk::new(home(), &[STEAM]);
    d.press(Btn::DDown);
    d.opened = false;
    assert_eq!(d.look(), []);
    assert_eq!(d.hold(0, &[Btn::South]), []);
    d.opened = true;
    for _ in 0..100 {
        assert_eq!(d.look(), []);
    }
    d.hold(0, &[]);
    assert_eq!(first_hint(&d), "A");
    assert_eq!(d.press(Btn::South), [Effect::Play("Zombies".into())]);
}

/// The pads are closed for the game and opened again after it. Until then there are only keys.
#[test]
fn after_the_game_the_next_press_brings_the_pad_back() {
    let mut d = Desk::new(home(), &[DUALSENSE]);
    d.press(Btn::DDown);
    d.pads.closed();
    d.state.pad_unplugged();
    assert_eq!(first_hint(&d), "Enter");
    d.connected[0].0 = 9;
    // The button that left the game is still down.
    assert_eq!(d.hold(0, &[Btn::South]), []);
    assert_eq!(d.look(), []);
    d.hold(0, &[]);
    assert_eq!(first_hint(&d), "Enter", "not before it is pressed");
    d.press(Btn::DUp);
    assert_eq!(first_hint(&d), "A");
    assert!(d.state.shapes());
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath List0");
}

// ---- A pad that the game cannot use

const TOLD: &str = "This controller works in the launcher, but not in the game yet. You will need \
                    mouse and keyboard to play.";

#[test]
fn a_pad_that_the_game_cannot_use_is_told_once() {
    let mut d = Desk::new(home(), &[LAUNCHER_ONLY]);
    assert_eq!(d.press(Btn::South), []);
    let v = d.state.dialog_view();
    assert_eq!(v.text, TOLD);
    let buttons: Vec<_> = v.buttons.iter().collect();
    assert_eq!(buttons, ["PLAY ANYWAY", "CANCEL"]);
    assert_eq!(d.state.focus().index, 1, "on the safe one");
    // CANCEL
    assert_eq!(d.press(Btn::South), []);
    assert_eq!(seen(&d.state, &[]), "Home Iron Wrath List0");
    let play = [Effect::Play("Iron Wrath".into())];
    assert_eq!(d.press(Btn::South), play, "it is known now");
    d.state.ended("Iron Wrath", Ended::Quit);
    assert_eq!(d.press(Btn::South), play, "after a game too");

    // PLAY ANYWAY
    let mut d = Desk::new(home(), &[LAUNCHER_ONLY]);
    d.press(Btn::South);
    d.press(Btn::DLeft);
    assert_eq!(d.press(Btn::South), play);
    assert!(!d.state.dialog_view().open);
}

#[test]
fn who_is_not_told() {
    let play = [Effect::Play("Iron Wrath".into())];
    for pad in [STEAM, XBOX, DUALSENSE] {
        let mut d = Desk::new(home(), &[pad]);
        assert_eq!(d.press(Btn::South), play, "{:?}", pad.kind);
    }
    let mut d = Desk::new(home(), &[]);
    assert_eq!(d.key(key(Key::Return)), play, "no pad");
    let mut d = Desk::new(home(), &[LAUNCHER_ONLY]);
    assert_eq!(d.key(key(Key::Return)), play, "a pad that lies on the desk");
    let mut d = Desk::new(home(), &[LAUNCHER_ONLY]);
    d.press(Btn::DDown);
    d.connected.clear();
    d.look();
    let zombies = [Effect::Play("Zombies".into())];
    assert_eq!(d.key(key(Key::Return)), zombies, "unplugged");
    let mut d = Desk::new(home(), &[LAUNCHER_ONLY, STEAM]);
    d.press(Btn::DDown);
    d.hold(1, &[Btn::DUp]);
    d.hold(1, &[]);
    assert_eq!(d.hold(1, &[Btn::South]), play, "the other one is in use");

    // A game that cannot start says that first, and the pad's turn comes later.
    let mut d = Desk::new(blocked(), &[LAUNCHER_ONLY]);
    d.press(Btn::DRight);
    d.state.click(Area::Play, 0);
    assert_eq!(d.state.dialog_view().title, "VANILLA NEEDS STEAM VERIFY");
    d.press(Btn::East);
    d.state.click(Area::List, 1);
    d.state.click(Area::Play, 0);
    assert_eq!(d.state.dialog_view().text, TOLD, "with the mouse too");
}

// ---- The on-screen keyboard

/// The Mods page of a player with the profile Community Edition.
fn mods(pads: &[PadNow]) -> Desk {
    let mut f = facts();
    f.profiles[1].name = "Community Edition".into();
    let mut s = State::new(f);
    s.screen = Screen::Mods;
    Desk::new(s, pads)
}

/// Asks for another name for it, with what the player has in hand.
fn rename(d: &mut Desk) {
    let from = d.state.input;
    d.state.click(Area::List, 0);
    assert_eq!(d.state.act(Act::Secondary, from), []);
    assert!(d.state.entry_view().open);
}

/// The number of a wide key of the on-screen keyboard.
fn wide(d: &Desk, label: &str) -> usize {
    let keys = d.state.entry_view().keys;
    keys.iter()
        .position(|k| k.label == label)
        .unwrap_or_else(|| panic!("no {label}"))
}

/// The new name is asked for, and the profile gets it.
fn written(d: &mut Desk, effects: &[Effect], text: &str) {
    let [Effect::Mods(turn, Job::Rename { from, to })] = effects else {
        panic!("{effects:?}");
    };
    assert_eq!((from.as_str(), to.as_str()), ("Community Edition", text));
    assert!(!d.state.entry_view().open);
    d.state
        .mods_did(*turn, Did::Renamed(Ok("Community Edition".into())));
}

#[test]
fn the_on_screen_keyboard_with_a_pad() {
    let mut d = mods(&[XBOX]);
    d.press(Btn::DDown);
    rename(&mut d);
    let text = |d: &Desk| d.state.entry_view().text.to_string();
    let v = d.state.entry_view();
    assert_eq!(v.keys.row_count(), 45);
    assert_eq!(v.text, "Community Edition", "the name it has");
    let hints: Vec<String> = d.state.hints().iter().map(|h| h.text.to_string()).collect();
    assert_eq!(hints, ["Type", "Delete", "Space", "Done", "Cancel"]);

    d.press(Btn::North);
    assert_eq!(text(&d), "Community Edition ", "Y");
    // From G two to the left: D. Then E above it, and C under D.
    let typed = |d: &mut Desk, moves: &[Btn]| {
        for m in moves {
            d.press(*m);
        }
        d.press(Btn::South);
    };
    typed(&mut d, &[Btn::DLeft, Btn::DLeft]);
    typed(&mut d, &[Btn::DUp]);
    typed(&mut d, &[Btn::DDown, Btn::DDown]);
    assert_eq!(text(&d), "Community Edition Dec", "A");
    d.press(Btn::West);
    assert_eq!(text(&d), "Community Edition De", "X");
    for b in [Btn::LShoulder, Btn::RShoulder] {
        d.press(b);
    }
    assert_eq!(d.state.screen, Screen::Mods);
    let next = d.press(Btn::Start);
    written(&mut d, &next, "Community Edition De");
    assert!(!d.state.entry_view().open);

    rename(&mut d);
    d.press(Btn::North);
    assert_eq!(d.press(Btn::East), [], "B");
    assert!(!d.state.entry_view().open);
    assert_eq!(d.state.screen, Screen::Mods, "one level");
}

#[test]
fn the_on_screen_keyboard_opens_after_pad_input_only() {
    let mut d = mods(&[XBOX]);
    d.key(key(Key::Tab));
    rename(&mut d);
    let v = d.state.entry_view();
    assert_eq!((v.keys.row_count(), v.typing), (0, true));
    assert_eq!(d.state.typed("CE 2.6"), "CE 2.6");
    // To SAVE and back.
    d.key(key(Key::Tab));
    d.key(key(Key::Tab));
    assert_eq!(
        (d.state.focus().area, d.state.focus().index),
        (Area::Dialog, 0)
    );
    assert!(!d.state.entry_view().typing, "Enter is for the button");
    let next = d.key(key(Key::Return));
    written(&mut d, &next, "CE 2.6");

    rename(&mut d);
    d.state.pointer();
    assert_eq!(d.state.entry_view().keys.row_count(), 0);
    d.press(Btn::South);
    let v = d.state.entry_view();
    assert_eq!(v.keys.row_count(), 45, "now it does");
    assert_eq!(v.text, "Community Edition", "and types nothing yet");
    // Its keys can be clicked, and it stays for that.
    d.state.pointer();
    d.state.click(Area::Key, 0);
    assert_eq!(d.state.entry_view().text, "Community Edition1");
    d.state.click(Area::Clear, 0);
    let done = wide(&d, "DONE");
    assert_eq!(d.state.click(Area::Key, done), [], "no empty name");
    d.state.typed("Z");
    let next = d.state.click(Area::Key, done);
    written(&mut d, &next, "Z");
}

#[test]
fn done_is_off_while_there_is_no_name() {
    for stacked in [false, true] {
        let mut d = mods(&[XBOX]);
        d.state.set_stacked(stacked);
        d.press(Btn::DDown);
        rename(&mut d);
        let off = |d: &Desk| {
            let keys = d.state.entry_view().keys;
            let off = keys.iter().filter(|k| k.off);
            off.map(|k| k.label.to_string()).collect::<Vec<_>>()
        };
        assert!(off(&d).is_empty());
        d.state.click(Area::Clear, 0);
        assert_eq!(off(&d), ["DONE"], "stacked: {stacked}");
        d.press(Btn::North);
        assert_eq!(off(&d), ["DONE"], "a space is no name");
        d.state.typed("Z");
        assert!(off(&d).is_empty());
    }
}

#[test]
fn the_on_screen_keyboard_has_a_cancel_key() {
    use Btn::{DDown, DRight};
    for (stacked, way) in [(false, [DDown, DDown, DRight]), (true, [DDown; 3])] {
        let mut d = mods(&[XBOX]);
        d.state.set_stacked(stacked);
        d.press(DDown);
        rename(&mut d);
        let cancel = wide(&d, "CANCEL");
        let shown = |d: &Desk| {
            let key = d.state.entry_view().keys.row_data(cancel).unwrap();
            key.button.label.to_string()
        };
        assert_eq!(shown(&d), "B");
        for b in way {
            d.press(b);
        }
        assert_eq!(d.state.focus().index as usize, cancel);
        assert_eq!(d.press(Btn::South), []);
        assert!(!d.state.entry_view().open, "stacked: {stacked}");

        rename(&mut d);
        d.state.typed("Z");
        assert_eq!(shown(&d), if stacked { "Esc" } else { "" });
        let hints = d.state.hints();
        let last = hints.last().unwrap().keys.row_data(0).unwrap();
        assert_eq!(last.label, "Esc");
        d.state.pointer();
        assert_eq!(shown(&d), "");
        assert_eq!(d.state.click(Area::Key, cancel), []);
        assert!(!d.state.entry_view().open);

        d.state.input = Input::Pad;
        rename(&mut d);
        assert_eq!(d.key(key(Key::Escape)), []);
        assert!(!d.state.entry_view().open);
    }
}
