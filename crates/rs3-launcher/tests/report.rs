//! "Report a problem" from the player's side: how it is reached with the keyboard, the mouse and a
//! pad, what its windows say, and what the launcher is asked to do.

use rs3_launch::launcher::Ended;
use rs3_launch::launcher::report::{Report, Run};
use rs3_launcher::facts::{Facts, Profile, VANILLA};
use rs3_launcher::input::act_of_key;
use rs3_launcher::state::{Act, Effect, Input, Screen, State};
use rs3_launcher::ui;
use slint::Model as _;
use slint::platform::Key;

fn home() -> State {
    let profile = |name: &str| Profile {
        name: name.into(),
        ..Profile::default()
    };
    State::new(Facts {
        set_up: true,
        vanilla_ready: true,
        profiles: vec![profile(VANILLA), profile("Zombies")],
        ..Facts::default()
    })
}

fn runs() -> Vec<Run> {
    let run = |name: &str, when: &str, crashed| Run {
        name: name.into(),
        when: when.into(),
        crashed,
    };
    vec![
        run("20261231-062027-3", "31 Dec 2026, 06:20", false),
        run("20261230-180000-2", "30 Dec 2026, 18:00", true),
        run("20261230-120000-1", "30 Dec 2026, 12:00", false),
    ]
}

fn report() -> Report {
    Report {
        zip: "/data/rs3/reports/open-r63-report-20261231-063000.zip".into(),
        size: 700_000,
        files: vec![
            ("report.txt".into(), 900),
            ("launcher.log".into(), 20_000),
        ],
        left_out: vec![("session/live.json".into(), "it is damaged".into())],
        form: format!("https://github.com/x/y/issues/new?template=bug_report.yml&version=1&platform-details={}", "a%20/".repeat(200)),
    }
}

fn title(s: &State) -> String {
    s.dialog_view().title.into()
}

fn buttons(s: &State) -> Vec<String> {
    s.dialog_view().buttons.iter().map(Into::into).collect()
}

/// Presses the button of this name with the keyboard or a pad.
fn press(s: &mut State, label: &str, from: Input) -> Vec<Effect> {
    let at = buttons(s).iter().position(|b| b == label);
    let at = at.unwrap_or_else(|| panic!("no {label} in {:?}", buttons(s))) as i32;
    while s.focus().index != at {
        let act = if s.focus().index < at {
            Act::Right
        } else {
            Act::Left
        };
        assert_eq!(s.act(act, from), []);
    }
    s.act(Act::Activate, from)
}

fn run_in(s: &State) -> String {
    s.dialog_view().pairs.row_data(0).unwrap().value.into()
}

#[test]
fn a_report_from_the_first_press_to_the_form() {
    for from in [Input::Keys, Input::Pad] {
        let mut s = home();
        assert_eq!(s.act(Act::Report, from), [Effect::ReadRuns]);
        assert_eq!(title(&s), "REPORT A PROBLEM");
        assert!(run_in(&s).starts_with("No game has run yet."));
        assert_eq!(buttons(&s), ["MAKE THE ZIP", "CLOSE"]);
        let text = s.dialog_view().text;
        assert!(text.contains("Open-R63 sends nothing"), "{text}");
        assert!(text.contains("That page is public"), "{text}");

        s.runs_read(runs());
        assert_eq!(run_in(&s), "31 Dec 2026, 06:20, the newest.");
        assert_eq!(press(&mut s, "NEWER RUN", from), []);
        assert_eq!(press(&mut s, "OLDER RUN", from), []);
        assert_eq!(run_in(&s), "30 Dec 2026, 18:00. It crashed.");
        s.act(Act::Activate, from);
        s.act(Act::Activate, from);
        assert_eq!(run_in(&s), "30 Dec 2026, 12:00.", "there is no older one");
        press(&mut s, "NEWER RUN", from);
        let asked = press(&mut s, "MAKE THE ZIP", from);
        let run = Some("20261230-180000-2".to_string());
        assert_eq!(asked, [Effect::MakeReport(1, run)]);
        assert_eq!(title(&s), "MAKING THE ZIP");

        s.report_made(1, Ok(report()));
        let d = s.dialog_view();
        assert_eq!(d.title, "THE ZIP IS READY");
        assert!(d.text.contains("open-r63-report-20261231-063000.zip, 684 KB, 2 files."), "{}", d.text);
        let lines: Vec<String> = d.lines.iter().map(Into::into).collect();
        assert_eq!(lines, ["report.txt, 900 bytes", "launcher.log, 20 KB"]);
        assert!(d.text.contains("look into the zip before you attach it"), "{}", d.text);
        assert!(d.text.contains("cannot know every name") && d.text.contains("folder \"reports\""), "{}", d.text);
        assert_eq!(d.note, "Left out: session/live.json (it is damaged).");
        // The folder comes first, and the form only when it is asked for.
        assert_eq!(buttons(&s), ["OPEN THE FOLDER", "OPEN THE BUG FORM", "CLOSE"]);
        let folder = Effect::OpenFile("/data/rs3/reports".into());
        assert_eq!(press(&mut s, "OPEN THE FOLDER", from), std::slice::from_ref(&folder));
        assert_eq!(title(&s), "THE ZIP IS READY");
        let form = press(&mut s, "OPEN THE BUG FORM", from);
        assert_eq!(form, [Effect::OpenPage(report().form)]);

        let d = s.dialog_view();
        assert_eq!((d.title.as_str(), d.path_key.as_str()), ("THE BUG FORM", "ADDRESS"));
        // All that the browser gets is seen, to the last field.
        assert_eq!((d.path.as_str(), d.path_whole), (report().form.as_str(), true));
        assert!(d.text.contains("look into the zip") && d.text.contains("cannot know every name"), "{}", d.text);
        assert!(d.text.contains("folder \"reports\""), "{}", d.text);
        assert_eq!(press(&mut s, "COPY THE ADDRESS", from), [Effect::Copy(report().form)]);
        assert!(s.dialog_view().tail.contains("copied"));
        assert_eq!(press(&mut s, "OPEN THE FOLDER", from), [folder]);
        assert_eq!(s.act(Act::Back, from), []);
        assert!(!s.dialog_view().open);
    }
}

#[test]
fn it_is_reached_from_every_page_with_everything() {
    let key = |k: Key| act_of_key(&slint::SharedString::from(k), false, false, false);
    assert_eq!(key(Key::F1), Some(Act::Report));
    for screen in [Screen::Setup, Screen::Home, Screen::Mods, Screen::Settings, Screen::News] {
        let mut s = home();
        s.screen = screen;
        assert_eq!(s.click(ui::Area::Report, 0), [Effect::ReadRuns], "{screen:?}");
        assert_eq!(s.click(ui::Area::Report, 0), [], "it is open");
        assert_eq!(s.act(Act::Report, Input::Pad), []);
        // Its last button.
        assert_eq!(s.click(ui::Area::Dialog, 1), []);
        assert_eq!((s.screen, s.dialog_view().open), (screen, false));
        assert_eq!(s.act(Act::Report, Input::Pad), [Effect::ReadRuns], "{screen:?}");
    }
    // Without a setup, too.
    let mut s = State::new(Facts::default());
    s.begin();
    assert_eq!(s.act(Act::Report, Input::Keys), [Effect::ReadRuns]);
}

#[test]
fn after_a_crash_it_is_about_the_run_that_crashed() {
    let mut s = home();
    let crash = Ended::Crashed {
        report: Some("/data/rs3/sessions/20261230-180000-2/crash.txt".into()),
        session: Some("/data/rs3/sessions/20261230-180000-2".into()),
        reached_menu: true,
    };
    s.ended("Zombies", crash);
    assert_eq!(press(&mut s, "REPORT A PROBLEM", Input::Pad), [Effect::ReadRuns]);
    s.runs_read(runs());
    assert_eq!(run_in(&s), "30 Dec 2026, 18:00. It crashed.");
    s.act(Act::Back, Input::Pad);
    assert_eq!(title(&s), "THE GAME CRASHED", "it is still there, to play again");
    for how in [
        Ended::GraphicsLost("The card is gone.".into()),
        Ended::CouldNotStart("No program.".into()),
    ] {
        s.ended("Zombies", how);
        assert_eq!(press(&mut s, "REPORT A PROBLEM", Input::Keys), [Effect::ReadRuns]);
        s.act(Act::Back, Input::Keys);
        assert!(s.dialog_view().open);
    }
}

/// The game died without a word: no crash report, but the launcher knows that it crashed.
#[test]
fn a_run_that_died_without_a_report_is_marked_too() {
    let mut s = home();
    let crash = Ended::Crashed {
        report: None,
        session: Some("/data/rs3/sessions/20261230-120000-1".into()),
        reached_menu: true,
    };
    s.ended("Zombies", crash);
    press(&mut s, "REPORT A PROBLEM", Input::Pad);
    s.runs_read(runs());
    assert_eq!(run_in(&s), "30 Dec 2026, 12:00. It crashed.");
    assert_eq!(
        press(&mut s, "MAKE THE ZIP", Input::Pad),
        [Effect::MakeReport(1, Some("20261230-120000-1".into()))]
    );
    // Later, too, when that window is closed.
    s.act(Act::Back, Input::Pad);
    s.act(Act::Back, Input::Pad);
    assert_eq!(s.act(Act::Report, Input::Pad), [Effect::ReadRuns]);
    s.runs_read(runs());
    press(&mut s, "OLDER RUN", Input::Pad);
    press(&mut s, "OLDER RUN", Input::Pad);
    assert_eq!(run_in(&s), "30 Dec 2026, 12:00. It crashed.");
}

#[test]
fn a_zip_that_was_not_made_says_why_and_an_old_answer_does_not_count() {
    let mut s = home();
    s.act(Act::Report, Input::Keys);
    s.act(Act::Activate, Input::Keys);
    s.act(Act::Back, Input::Keys);
    assert!(!s.dialog_view().open);
    s.report_made(1, Ok(report()));
    assert!(!s.dialog_view().open, "the player went on");
    s.act(Act::Report, Input::Keys);
    assert_eq!(s.act(Act::Activate, Input::Keys), [Effect::MakeReport(2, None)]);
    s.report_made(1, Ok(report()));
    assert_eq!(title(&s), "MAKING THE ZIP");
    s.report_made(2, Err("The disk is full.".into()));
    assert_eq!(title(&s), "THE ZIP WAS NOT MADE");
    assert_eq!(s.dialog_view().text, "The disk is full.");
    let again = press(&mut s, "MAKE THE ZIP", Input::Keys);
    assert_eq!(again, [Effect::MakeReport(2, None)]);
}

/// The player writes a name: F1 does not get in the way.
#[test]
fn not_while_a_name_is_written() {
    let mut s = home();
    s.screen = Screen::Mods;
    s.act(Act::Down, Input::Pad);
    s.act(Act::Secondary, Input::Pad);
    if s.entry_view().open {
        assert_eq!(s.act(Act::Report, Input::Pad), []);
        assert!(s.entry_view().open && !s.dialog_view().open);
    }
}
