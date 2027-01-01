//! What the Mods, Settings and News pages do and say, from made-up answers: no window, no files
//! and no request.

use rs3_launch::backend::Choice;
use rs3_launch::devenv::native_marker::Deaths;
use rs3_launch::launcher::profiles::{Answer, ModHave, Newer, RenameError};
use rs3_launch::modimport::{ImportReport, NotMade};
use rs3_launch::original_hud::GameFile;
use rs3_launch::setup::run::SetupError;
use rs3_launch::update::{Failure, Step};
use rs3_launcher::facts::Facts;
use rs3_launcher::folder_pick::{Listing, Picked};
use rs3_launcher::input::act_of_key;
use rs3_launcher::mods::{Did, Job};
use rs3_launcher::news::Before;
use rs3_launcher::speed::{Last, Speed};
use rs3_launcher::state::{Act, Effect, Input, Lie, Screen};
use rs3_launcher::ui::{self, Area};
use slint::{Model, ModelRc, SharedString};

mod page_states;
use page_states::{
    Desk, PACK, facts, last, look, looked, on, page_state, releases, removed, unread,
};

fn texts(m: &ModelRc<SharedString>) -> Vec<String> {
    m.iter().map(|t| t.to_string()).collect()
}

fn pair(m: &ModelRc<ui::Pair>, key: &str) -> String {
    let found = m.iter().find(|p| p.key == key);
    found.map_or(String::new(), |p| p.value.to_string())
}

fn mods(d: &Desk) -> ui::ModsView {
    d.state.mods_view()
}

fn settings(d: &Desk) -> ui::SettingsView {
    d.state.settings_view()
}

fn news(d: &Desk) -> ui::NewsView {
    d.state.news_view()
}

/// The words of a table: each row's name and its last cell.
fn table(v: &ui::SheetView) -> Vec<(String, String)> {
    let last = |r: &ui::SheetRow| r.cells.iter().last().unwrap_or_default().to_string();
    v.rows
        .iter()
        .map(|r| (r.name.to_string(), last(&r)))
        .collect()
}

fn hints(d: &Desk) -> Vec<String> {
    d.state.hints().iter().map(|h| h.text.to_string()).collect()
}

/// On the page, with nothing asked yet.
fn on_page(page: Screen, from: Input) -> Desk {
    let mut d = Desk::new(facts(), from);
    d.page(page);
    d.asks();
    d
}

// ---- Mods

#[test]
fn a_profile_shows_its_layers_and_three_buttons() {
    for from in [Input::Pad, Input::Keys, Input::Mouse] {
        let v = mods(&page_state("mods", from));
        let names: Vec<_> = v.rows.iter().map(|r| r.name.to_string()).collect();
        let want = [
            "Community Edition",
            "Elite Counter-Terror",
            "Iron Wrath",
            "SupplyDrop",
            "Zombies",
        ];
        assert_eq!(names, want, "all but Vanilla");
        assert_eq!((v.selected, v.removed.as_str()), (0, ""));
        let buttons = ["RENAME", "OPEN FOLDER", "REMOVE PROFILE"];
        assert_eq!(texts(&v.detail.buttons), buttons);
        assert_eq!(v.detail.heading, "Community Edition");
        let layers = [
            "Community Edition base",
            "Overhaul",
            "Your saves and key binds",
        ];
        let rows: Vec<_> = table(&v.detail).into_iter().map(|r| r.0).collect();
        assert_eq!(rows, layers);
        assert_eq!(pair(&v.detail.pairs, "ONLY COPY"), "");
        assert!(v.help.contains("files that the mod no longer has stay"));
    }
}

/// Before the disk was read nobody knows how many saves there are, and nothing says that there are
/// none.
#[test]
fn nothing_is_said_of_saves_before_they_are_read() {
    let mut d = Desk::new(unread(facts()), Input::Keys);
    d.asks();
    for stacked in [false, true] {
        d.state.set_stacked(stacked);
        let v = d.state.home();
        assert!(v.preview.reading && v.preview.pairs.row_count() == 0);
        for r in v.rows.iter() {
            assert!(r.reading);
            assert_eq!((&*r.tag, &*r.saves, &*r.what), ("", "", ""));
        }
        assert_eq!(v.help.head, "Reading your profiles and saves...");
    }
    d.page(Screen::Mods);
    let v = mods(&d);
    assert!(v.rows.iter().all(|r| r.tag.is_empty()));
    assert_eq!(v.detail.rows.row_count(), 0);
    assert_eq!(v.detail.text, "Reading the profile...");
    assert_eq!(v.detail.switches.row_count(), 0);
    // A removal now would not ask about the plans.
    assert_eq!(v.detail.off.iter().collect::<Vec<_>>(), [false, true, true]);
    d.page(Screen::Settings);
    let v = settings(&d);
    assert_eq!((&*v.uses, &*v.free), ("Reading...", "Reading..."));
    d.state.set_facts(facts());
    let v = d.state.home();
    assert!(!v.preview.reading);
    assert_eq!(pair(&v.preview.pairs, "LAST PLAYED"), "Never");
}

/// Files are deleted that an import or a removal left: the game needs the lock that this holds.
#[test]
fn play_and_changes_wait_for_the_tidying() {
    let mut d = Desk::new(facts(), Input::Pad);
    d.asks();
    d.state.set_tidying(true);
    d.act(Act::Activate);
    assert_eq!(d.asks(), []);
    let v = d.state.home();
    assert!(v.waits);
    assert!(v.help.head.starts_with("Deleting files"), "{}", v.help.head);
    let text = &v.help.text;
    assert!(!text.contains("same files"), "nobody needs them: {text}");
    d.page(Screen::Mods);
    let off: Vec<_> = mods(&d).detail.off.iter().collect();
    assert_eq!(off, [true, false, true]);
    // Beside buttons that are off the page says why.
    let v = mods(&d);
    assert!(v.help.starts_with("Deleting files"), "{}", v.help);
    assert!(v.said.starts_with("Deleting files"), "{}", v.said);
    d.state.set_tidying(false);
    d.page(Screen::Home);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::Play("Community Edition".into())]);
}

#[test]
fn mod_files_that_no_profile_uses_are_named() {
    let mut d = page_state("mods-unused", Input::Pad);
    let v = mods(&d);
    assert!(
        v.help.contains("3 layers of mod files, 9.8 GB"),
        "{}",
        v.help
    );
    let ways = "Importing their pack or running Setup again may use them.";
    assert!(v.help.ends_with(ways), "{}", v.help);
    let short = "No profile uses 3 layers of mod files, 9.8 GB. An import or Setup may use them.";
    assert_eq!(v.said, short, "for the one-column layout");
    d.act(Act::Right);
    assert!(mods(&d).help.starts_with("Remove asks first"));
    let mut f = facts();
    f.profiles.truncate(1);
    f.unused = (1, 4_000_000);
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    assert!(mods(&d).help.contains("1 layer of mod files, 4 MB"));
    assert!(
        !mods(&on_page(Screen::Mods, Input::Pad))
            .help
            .contains("No profile")
    );
}

#[test]
fn a_file_that_blocks_the_clean_up_is_named() {
    let mut f = facts();
    f.unused = (3, 9_800_000_000);
    f.data = "/data".into();
    f.blocked = Some("/data/mod-profiles/broken.json".into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    let v = mods(&d);
    for text in [&v.help, &v.said] {
        assert!(text.contains("mod-profiles/broken.json"), "{text}");
        assert!(text.contains("cannot be read"), "{text}");
    }
}

/// The input table's rows for Mods, with the pad's and the keys' way to each.
#[test]
fn the_ways_through_the_mods_page() {
    use Act::{Activate, Back, Down, Left, NextArea, PrevArea, Right, Up};
    let button = |i| (Area::Preview, i);
    for from in [Input::Pad, Input::Keys] {
        let ways: [(&[Act], (Area, usize)); 24] = [
            (&[], (Area::List, 0)),
            (&[Up], (Area::List, 0)),
            (&[Down], (Area::List, 1)),
            (&[Down; 4], (Area::List, 4)),
            (&[Down; 5], (Area::Add, 0)),
            (&[Down; 6], (Area::Quit, 0)),
            (&[Right], button(0)),
            (&[Activate], button(0)),
            (&[Down, Right, Right, Right, Right], button(2)),
            (&[Down, Right, Right, Left, Left], (Area::List, 1)),
            (&[Down, Right, Back], (Area::List, 1)),
            (&[NextArea], (Area::Add, 0)),
            (&[NextArea, NextArea], (Area::Switch, 0)),
            (&[NextArea; 4], (Area::Quit, 0)),
            (&[PrevArea, PrevArea], button(0)),
            (&[PrevArea, PrevArea, PrevArea], (Area::Switch, 0)),
            (&[Right, Right, Up], (Area::Switch, 0)),
            (&[Right, Up, Up], (Area::Switch, 0)),
            (&[Right, Up, Down], button(0)),
            (&[Right, Up, Right], button(0)),
            (&[Right, Up, Left], (Area::List, 0)),
            (&[Down, Down, Down, Right, Up, Back], (Area::List, 3)),
            // This one's mod has no HUD of its own.
            (&[Down, Right, Up], button(0)),
            (&[Down, NextArea, NextArea], button(0)),
        ];
        for (way, want) in ways {
            let mut d = on_page(Screen::Mods, from);
            d.acts(way);
            assert_eq!(d.focus(), want, "{way:?}");
            assert_eq!(d.state.screen, Screen::Mods);
            assert_eq!(d.asks(), []);
        }
        let mut d = on_page(Screen::Mods, from);
        d.act(Back);
        assert_eq!(d.state.screen, Screen::Home);
        let mut d = on_page(Screen::Mods, from);
        d.acts(&[PrevArea, Activate]);
        assert_eq!(d.state.screen, Screen::Home, "RETURN");
    }
}

#[test]
fn the_hints_of_the_mods_page() {
    let all = [
        ("mods", &["Select", "Rename", "Move", "Pages", "Back"][..]),
        (
            "mods-button",
            &["Select", "Rename", "Move", "Pages", "Back to list"],
        ),
        (
            "mods-hud",
            &["Turn on/off", "Rename", "Move", "Pages", "Back to list"],
        ),
        ("mods-remove", &["Select", "Keep plans on/off", "Cancel"]),
        ("mods-removed", &["Select", "Move", "Pages", "Back to list"]),
        (
            "import-folders",
            &[
                "Open the folder",
                "Use this folder",
                "Page",
                "Close the import",
            ],
        ),
        ("import-newer", &["Select", "Skip"]),
        ("import-copying", &["Stop import (asks first)"]),
    ];
    for (name, want) in all {
        assert_eq!(hints(&page_state(name, Input::Pad)), want, "{name}");
    }
    let keys = hints(&page_state("import-newer", Input::Keys));
    assert_eq!(keys, ["Select", "Cancel"], "Escape");
}

/// Two mods of the pack with other files than the player's.
fn asked_twice(from: Input) -> Desk {
    let mut d = on_page(Screen::Mods, from);
    let mut l = look();
    l.mods[0].have = ModHave::Other("Merc2".into());
    l.mods[0].beside = Some("Merc2 (pack)".into());
    looked(&mut d, l, 212_000);
    d.asks();
    d.act(Act::Activate);
    assert!(d.state.dialog_view().title.starts_with("MERC2"));
    d
}

/// Escape leaves the import, on every question of it. The pad's B is SKIP.
#[test]
fn escape_on_a_question_cancels_the_import() {
    for answered in [0, 1] {
        let mut d = asked_twice(Input::Keys);
        for _ in 0..answered {
            d.answer("KEEP BOTH");
        }
        d.act(Act::Back);
        assert_eq!(d.asks(), [], "nothing is copied");
        assert!(!d.state.dialog_view().open);
        let v = mods(&d);
        assert_eq!(v.detail.heading, "Community Edition", "back in the list");
        let said = "The import was cancelled. Nothing was copied or changed.";
        assert_eq!(v.said, said);
    }
    let mut d = asked_twice(Input::Pad);
    d.act(Act::Back);
    assert!(d.state.dialog_view().title.starts_with("ZOMBIES"));
    d.act(Act::Back);
    let [Job::Import { answers, .. }] = &d.jobs()[..] else {
        panic!("no import");
    };
    assert!(answers.len() == 2 && answers.iter().all(|a| a.1 == Newer::Skip.into()));
}

/// The folder of a profile has its name.
#[test]
fn after_a_rename_the_folder_waits_for_the_new_facts() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.act(Act::Secondary);
    d.state.typed("Overhaul");
    d.act(Act::Done);
    d.did(Did::Renamed(Ok("Overhaul".into())));
    d.asks();
    let open = |d: &Desk| {
        let v = mods(d).detail;
        let i = v.buttons.iter().position(|b| b == "OPEN FOLDER").unwrap();
        !v.off.row_data(i).unwrap()
    };
    assert!(!open(&d));
    d.click(Area::Preview, 1);
    assert_eq!(d.asks(), []);
    let mut f = facts();
    f.profiles[1].name = "Overhaul".into();
    d.state.set_facts(f);
    assert!(open(&d));
}

#[test]
fn home_leads_to_the_mods_page() {
    let mut d = Desk::new(facts(), Input::Pad);
    d.asks();
    d.click(Area::List, 3);
    d.click(Area::Preview, 0);
    assert_eq!(d.asks(), []);
    assert_eq!(d.state.screen, Screen::Mods);
    assert_eq!(d.focus(), (Area::List, 2), "Iron Wrath");
}

#[test]
fn a_new_name_is_checked_while_it_is_written() {
    for from in [Input::Pad, Input::Keys] {
        let mut d = on_page(Screen::Mods, from);
        d.act(Act::Secondary);
        let v = d.state.entry_view();
        assert_eq!(v.title, "RENAME MOD PROFILE");
        assert_eq!(
            (v.text.as_str(), v.problem.as_str()),
            ("Community Edition", "")
        );
        assert_eq!(
            v.keys.row_count() > 0,
            from == Input::Pad,
            "the pad's own keyboard"
        );
        for (name, problem) in [
            ("zombies ", "Zombies already uses that name."),
            ("vanilla", "Vanilla already uses that name."),
            ("a/b", "/"),
            ("CON", "Windows"),
        ] {
            d.state.typed(name);
            let v = d.state.entry_view();
            assert!(v.problem.contains(problem), "{name}: {}", v.problem);
            assert!(!v.can_save, "{name}");
            d.act(Act::Done);
            assert!(d.state.entry_view().open, "{name} is not saved");
            assert_eq!(d.asks(), []);
        }
        // Nothing is said of no name, but there is nothing to save.
        d.state.typed("  ");
        let v = d.state.entry_view();
        assert_eq!((v.problem.as_str(), v.can_save), ("", false));
        // Its own name in other letters is free.
        d.state.typed("community EDITION");
        let v = d.state.entry_view();
        assert_eq!((v.problem.as_str(), v.can_save), ("", true));
        d.act(Act::Done);
        let want = Job::Rename {
            from: "Community Edition".into(),
            to: "community EDITION".into(),
        };
        assert_eq!(d.jobs(), [want]);
        assert_eq!(d.state.waits_for(), Some("Renaming a profile..."));
        let mut f = facts();
        f.profiles[1].name = "community EDITION".into();
        d.state.set_facts(f);
        d.did(Did::Renamed(Ok("community EDITION".into())));
        assert_eq!(d.state.waits_for(), None);
        assert_eq!(mods(&d).detail.heading, "community EDITION");
        assert_eq!(
            mods(&d).help,
            "The profile is called community EDITION now."
        );
    }
}

#[test]
fn the_same_name_and_a_cancelled_one_change_nothing() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.acts(&[Act::Secondary, Act::Done]);
    assert!(!d.state.entry_view().open);
    d.act(Act::Secondary);
    d.state.typed("Other");
    d.act(Act::Back);
    assert!(!d.state.entry_view().open);
    assert_eq!(d.state.screen, Screen::Mods, "one level");
    assert_eq!(d.asks(), []);
    // A name that was taken meanwhile.
    d.act(Act::Secondary);
    d.state.typed("Other");
    d.act(Act::Done);
    d.did(Did::Renamed(Err(RenameError::NameTaken)));
    let v = d.state.dialog_view();
    assert_eq!(v.title, "THE PROFILE WAS NOT RENAMED");
    assert_eq!(v.text, "Another profile already uses that name.");
}

/// What the player reads before a removal depends on where the mod files came from.
#[test]
fn a_removal_says_when_it_is_the_only_copy() {
    use rs3_launcher::facts::Source;
    let ask = |from, only_copy, ready| {
        let mut f = facts();
        f.vanilla_ready = ready;
        f.profiles[1].from = from;
        f.profiles[1].only_copy = only_copy;
        let mut d = Desk::new(f, Input::Pad);
        d.page(Screen::Mods);
        d.asks();
        d.acts(&[Act::Right, Act::Right, Act::Right, Act::Activate]);
        d
    };
    let d = ask(Source::Game, false, true);
    let v = d.state.dialog_view();
    assert_eq!(v.title, "REMOVE COMMUNITY EDITION?");
    assert!(v.text.contains("2 layers, 2.4 GB"), "{}", v.text);
    assert!(v.text.contains("for 30 days"));
    assert_eq!(v.note, "");
    assert_eq!(texts(&v.buttons), ["REMOVE", "CANCEL"]);
    assert_eq!(d.focus(), (Area::Dialog, 1), "CANCEL");
    let only = "This is the only copy of these mod files.";
    for (from, ready, why) in [
        (Source::Game, true, "Your Steam folder no longer has them."),
        (
            Source::Game,
            false,
            "Steam's Verify takes them out of your Steam folder.",
        ),
        (
            Source::Pack,
            true,
            "The folder they came from is not there any more.",
        ),
        (
            Source::Unknown,
            true,
            "It is not known where they came from.",
        ),
    ] {
        let v = ask(from, true, ready).state.dialog_view();
        assert_eq!(v.note, format!("{only} {why}"));
    }
}

/// Files that another profile uses stay, so they are not counted.
#[test]
fn a_removal_counts_only_what_it_moves() {
    let ask = |shared: [bool; 2]| {
        let mut f = facts();
        for (l, s) in f.profiles[1].layers.iter_mut().zip(shared) {
            l.shared = s;
        }
        let mut d = Desk::new(f, Input::Pad);
        d.page(Screen::Mods);
        d.click(Area::Preview, 2);
        d.state.dialog_view().text.to_string()
    };
    let some = ask([true, false]);
    assert!(some.contains("in Mods: 1 layer, 303 MB."), "{some}");
    assert!(
        some.contains("1 layer stays: another profile uses it."),
        "{some}"
    );
    let none = ask([true, true]);
    assert!(none.contains("in Mods: its saves, 3 MB."), "{none}");
    assert!(
        none.contains("2 layers stay: other profiles use them."),
        "{none}"
    );
    assert!(!ask([false, false]).contains("stay"));
}

#[test]
fn a_removal_keeps_the_plans_when_the_box_is_ticked() {
    for (by, keep_plans) in [("nothing", true), ("X", false), ("a click", false)] {
        let mut d = page_state("mods-remove", Input::Pad);
        d.asks();
        let v = d.state.dialog_view();
        assert_eq!(v.check, "Keep its 34 plans: copy them into Vanilla");
        assert!(v.checked);
        match by {
            "X" => d.act(Act::Secondary),
            "a click" => d.click(Area::Field, 0),
            _ => {}
        }
        assert_eq!(d.state.dialog_view().checked, keep_plans, "{by}");
        d.answer("REMOVE");
        let name = "Community Edition".to_string();
        assert_eq!(d.jobs(), [Job::Remove { name, keep_plans }]);
        let mut f = facts();
        f.profiles.remove(1);
        f.removed = removed(&["Community Edition"]);
        d.state.set_facts(f);
        d.did(Did::Removed(Ok(Vec::new())));
        let v = mods(&d);
        assert_eq!(v.removed, "1, kept 30 days");
        assert!(
            v.help
                .starts_with("Community Edition is in Removed profiles")
        );
        assert_eq!(v.rows.row_count(), 4);
        assert!(!d.state.dialog_view().open);
    }
    let mut d = page_state("mods-remove", Input::Pad);
    d.asks();
    d.act(Act::Back);
    assert_eq!(d.asks(), [], "CANCEL");
    assert_eq!(d.focus(), (Area::Preview, 2), "the button that asked");
}

#[test]
fn a_removed_profile_is_restored_or_deleted() {
    let mut d = page_state("mods-removed", Input::Pad);
    d.asks();
    let gone = d.state.facts().removed.clone();
    let v = mods(&d);
    assert_eq!(texts(&v.detail.buttons), ["RESTORE", "DELETE NOW"]);
    let rows = table(&v.detail);
    assert_eq!(rows.len(), 2);
    assert_eq!(d.focus(), (Area::Table, 0));
    assert_eq!(pair(&v.detail.pairs, "ITS SAVES"), "3 plans");
    assert!(pair(&v.detail.pairs, "USES").ends_with("for 23 more days"));
    d.acts(&[Act::Down, Act::Right, Act::Activate]);
    assert_eq!(d.jobs(), [Job::Restore(gone[1].clone())]);
    let mut f = facts();
    f.removed = vec![gone[0].clone()];
    f.profiles[2].name = gone[1].name.clone();
    d.state.set_facts(f);
    d.did(Did::Restored(Ok(gone[1].name.clone())));
    assert_eq!(mods(&d).detail.heading, gone[1].name, "it is selected");

    let mut d = page_state("mods-delete-now", Input::Pad);
    d.asks();
    assert_eq!(d.focus(), (Area::Dialog, 1), "CANCEL");
    assert!(d.state.dialog_view().text.contains("cannot be undone"));
    d.act(Act::Back);
    assert_eq!(d.asks(), []);
    d.acts(&[Act::Activate, Act::Left, Act::Activate]);
    assert_eq!(
        d.jobs(),
        [Job::DeleteNow(d.state.facts().removed[0].clone())]
    );
    let mut f = facts();
    f.removed.clear();
    d.state.set_facts(f);
    d.did(Did::Deleted(Ok(())));
    assert_eq!(mods(&d).removed, "");
}

#[test]
fn open_folder_opens_the_profiles_own_folder() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.click(Area::Preview, 1);
    let dir = page_states::in_data("overlays/community edition");
    assert_eq!(d.asks(), [Effect::OpenFile(dir)]);
}

/// A build of the squad orders that the player put in is said to be in use, where it is.
#[test]
fn the_players_own_build_of_the_squad_orders_is_named() {
    const LINE: &str = "Your own build of the squad orders is in use.";
    assert_eq!(
        mods(&page_state("mods-own-build", Input::Pad)).detail.foot,
        LINE
    );
    assert_eq!(mods(&page_state("mods", Input::Pad)).detail.foot, "");
    let mut f = facts();
    f.own_build = true;
    f.settings = Ok("squad_orders = false\n".into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    assert_eq!(mods(&d).detail.foot, "", "they are off");
}

#[test]
fn a_pad_picks_the_pack_from_a_list_and_the_mouse_from_the_systems_window() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.acts(&[Act::NextArea, Act::Activate]);
    assert_eq!(d.jobs(), [Job::List(None)]);
    let dir = std::path::PathBuf::from("/data/player/Games");
    d.did(Did::Listed(page_states::drives()));
    d.act(Act::Secondary);
    assert_eq!(d.jobs(), [], "the drives are no pack");
    d.act(Act::Activate);
    assert_eq!(d.jobs(), [Job::List(Some(dir.clone()))]);
    d.did(Did::Listed(page_states::folder(&["Packs"])));
    d.act(Act::Secondary);
    assert_eq!(d.jobs(), [Job::Look(dir)], "X");

    let mut d = on_page(Screen::Mods, Input::Mouse);
    d.click(Area::Add, 0);
    assert_eq!(d.jobs(), [Job::AskSystem { start: None }]);
    assert!(d.state.dialog_view().open);
    d.did(Did::Picked(Picked::NoWindow));
    assert_eq!(d.jobs(), [Job::List(None)], "without such a window");
    assert!(!d.state.dialog_view().open);

    let mut d = on_page(Screen::Mods, Input::Mouse);
    d.click(Area::Add, 0);
    d.asks();
    d.did(Did::Picked(Picked::Cancelled));
    assert_eq!(d.focus(), (Area::List, 0));
    // From Home too, which asks for a pack when there is only Vanilla.
    let mut f = facts();
    f.profiles.truncate(1);
    let mut d = Desk::new(f, Input::Pad);
    d.asks();
    d.click(Area::Add, 0);
    assert_eq!(d.state.screen, Screen::Mods);
    assert_eq!(d.jobs(), [Job::AskSystem { start: None }]);
}

/// The folder list has the letters and the shoulder buttons, and comes back from a folder that
/// cannot be read.
#[test]
fn the_list_of_folders_works_with_every_input() {
    let mut d = page_state("import-folders", Input::Pad);
    d.act(Act::NextTab);
    assert_eq!(d.state.screen, Screen::Mods, "RB is a page of the list");
    assert!(d.state.letter("b"));
    let v = mods(&d).detail;
    assert_eq!(
        v.rows.row_data(v.selected as usize).unwrap().name,
        "Backups"
    );
    d.asks();
    d.act(Act::Right);
    assert_eq!(
        d.jobs(),
        [Job::List(Some("/data/player/Games/Backups".into()))]
    );
    d.did(Did::Listed(Listing {
        dir: Some("/data/player/Games/Backups".into()),
        error: Some("no".into()),
        ..Listing::default()
    }));
    let v = mods(&d).detail;
    assert_eq!(v.text, "no");
    assert_eq!(v.off.row_data(0), Some(true), "USE THIS FOLDER");
    d.act(Act::Back);
    assert_eq!(d.focus().0, Area::List, "one level");
    assert_eq!(d.state.screen, Screen::Mods);
}

#[test]
fn an_import_shows_what_is_new_and_what_the_player_has() {
    let d = page_state("import-preview", Input::Pad);
    let v = mods(&d).detail;
    assert_eq!(v.heading, "3 new mods in this pack");
    assert!(v.text.contains("the pack's key binds"), "{}", v.text);
    let want = [
        ("Merc2", "new"),
        ("PMCCommand", "new"),
        ("RandomOps", "new"),
        ("SupplyDrop", "you have it"),
        ("Zombies", "other files in this pack"),
    ];
    let want: Vec<_> = want.map(|(a, b)| (a.to_string(), b.to_string())).into();
    assert_eq!(table(&v), want);
    let buttons = ["MAKE 4 PROFILES", "PICK ANOTHER FOLDER", "CANCEL"];
    assert_eq!(texts(&v.buttons), buttons);
    assert!(v.foot.starts_with("Copies up to 1.3 GB"), "{}", v.foot);
    let v = mods(&page_state("import-short", Input::Pad)).detail;
    assert!(v.foot_amber && v.foot.ends_with("That is not enough."));
    assert_eq!(v.off.row_data(0), Some(true));
    let v = mods(&page_state("import-nothing-new", Input::Pad)).detail;
    assert_eq!(v.heading, "You have every mod of this pack");
    assert_eq!(texts(&v.buttons), ["PICK ANOTHER FOLDER", "CLOSE"]);
}

/// Every mod with other files is asked about, the safe answer has the focus, and nothing says which
/// is newer: that is not known.
#[test]
fn a_mod_with_other_files_is_asked_about() {
    let two = || {
        let mut l = look();
        l.mods[3].have = ModHave::Other("SupplyDrop".into());
        l.mods[3].beside = Some("SupplyDrop (pack 2)".into());
        let mut d = on_page(Screen::Mods, Input::Pad);
        looked(&mut d, l, 9000);
        d.asks();
        d.act(Act::Activate);
        d
    };
    let mut d = two();
    let v = d.state.dialog_view();
    assert_eq!(v.title, "SUPPLYDROP HAS OTHER FILES");
    let all = format!("{} {}", v.title, v.text) + &pair(&v.pairs, "KEEP BOTH");
    assert!(!all.to_lowercase().contains("newer"));
    assert!(pair(&v.pairs, "KEEP BOTH").contains("Makes \"SupplyDrop (pack 2)\""));
    assert_eq!(
        texts(&v.buttons),
        ["REPLACE", "SKIP", "KEEP BOTH", "CANCEL"]
    );
    assert_eq!(v.tail, "", "one more comes");
    assert_eq!(d.focus(), (Area::Dialog, 2), "KEEP BOTH");
    d.act(Act::Activate);
    assert_eq!(d.asks(), [], "the other one is asked first");
    assert_eq!(d.state.dialog_view().title, "ZOMBIES HAS OTHER FILES");
    let starts = "The import starts after this answer.";
    assert_eq!(d.state.dialog_view().tail, starts);
    d.answer("REPLACE");
    let answers = vec![
        (
            "SupplyDrop".to_string(),
            Answer {
                newer: Newer::KeepBoth,
                name: Some("SupplyDrop (pack 2)".into()),
            },
        ),
        ("Zombies".to_string(), Newer::Replace.into()),
    ];
    let pack = PACK.into();
    assert_eq!(d.jobs(), [Job::Import { pack, answers }]);

    // B skips.
    let mut d = two();
    d.acts(&[Act::Back, Act::Back]);
    let [Job::Import { answers, .. }] = &d.jobs()[..] else {
        panic!("no import");
    };
    assert!(answers.iter().all(|a| a.1 == Newer::Skip.into()));

    // CANCEL leaves the import, at the first question and at the last one, with every input.
    for answered in [0, 1] {
        for click in [false, true] {
            let mut d = two();
            d.acts(&[Act::Activate].repeat(answered));
            if click {
                d.answer("CANCEL");
            } else {
                d.acts(&[Act::Right, Act::Activate]);
            }
            assert_eq!(d.asks(), [], "nothing is imported");
            assert!(!d.state.dialog_view().open);
            assert_eq!(d.state.waits_for(), None);
            let v = mods(&d);
            assert!(!v.importing);
            assert_eq!(
                v.said,
                "The import was cancelled. Nothing was copied or changed."
            );
            assert_eq!(d.focus().0, Area::List);
            // The answers are not kept for the next time.
            looked(&mut d, look(), 9000);
            d.asks();
            d.act(Act::Activate);
            assert_eq!(d.state.dialog_view().tail, starts, "also with one question");
            assert_eq!(d.state.dialog_view().title, "ZOMBIES HAS OTHER FILES");
        }
    }

    // With nothing left to do, nothing is started.
    let mut l = look();
    l.mods.retain(|m| m.name == "Zombies");
    let mut d = on_page(Screen::Mods, Input::Pad);
    looked(&mut d, l, 9000);
    d.asks();
    d.act(Act::Activate);
    let tail = d.state.dialog_view().tail;
    assert_eq!(tail, "KEEP BOTH or REPLACE starts the import.");
    d.act(Act::Back);
    assert_eq!(d.asks(), []);
    assert!(mods(&d).help.contains("every mod was skipped"));
}

#[test]
fn an_import_goes_on_behind_the_other_pages_and_holds_the_game_back() {
    let mut d = page_state("import-copying", Input::Pad);
    d.asks();
    let v = mods(&d).detail;
    assert!(v.status.contains("420 MB of 1.3 GB"), "{}", v.status);
    let marks: Vec<_> = v.rows.iter().map(|r| r.mark).collect();
    assert_eq!(marks[..2], [ui::Mark::Tick, ui::Mark::None]);
    assert_eq!(table(&v)[1].1, "copying");
    assert_eq!(table(&v)[3].1, "skipped");
    assert_eq!(d.state.waits_for(), Some("Mods is importing a pack..."));
    d.page(Screen::Home);
    d.asks();
    d.click(Area::Play, 0);
    assert_eq!(d.asks(), [], "PLAY waits");
    d.page(Screen::Mods);
    d.did(on("randomops", 900));
    assert_eq!(table(&mods(&d).detail)[1].1, "", "ticked");
    // IMPORT and another profile do not lose it.
    d.click(Area::List, 2);
    assert_eq!(mods(&d).detail.heading, "Iron Wrath");
    let off = mods(&d).detail.off;
    assert_eq!(off.row_data(0), Some(true), "RENAME waits as well");
    d.click(Area::Add, 0);
    assert_eq!(d.asks(), []);
    assert!(mods(&d).detail.bar > 0.0);
}

#[test]
fn an_import_is_stopped_only_after_a_question() {
    // By B, by the button and by closing the window.
    for way in 0..3 {
        let mut d = page_state("import-copying", Input::Pad);
        d.asks();
        let ask = |d: &mut Desk| match way {
            0 => d.act(Act::Back),
            1 => d.act(Act::Activate),
            _ => assert!(!d.state.may_close()),
        };
        ask(&mut d);
        assert!(d.state.dialog_view().open);
        assert_eq!(d.focus(), (Area::Dialog, 1), "KEEP IMPORTING");
        d.act(Act::Back);
        assert_eq!(d.asks(), [], "it goes on");
        ask(&mut d);
        d.answer(if way == 2 { "STOP AND QUIT" } else { "STOP" });
        assert_eq!(d.jobs(), [Job::StopImport]);
        d.did(Did::Imported(Err(SetupError {
            stopped: true,
            made: vec!["Merc2".into()],
            ..SetupError::default()
        })));
        let quits: &[Effect] = if way == 2 { &[Effect::Quit] } else { &[] };
        assert_eq!(d.asks(), quits, "when it has stopped");
        let v = mods(&d).detail;
        assert_eq!(v.heading, "The import was stopped");
        assert!(pair(&v.pairs, "FINISHED").starts_with("Merc2."));
        assert!(d.state.may_close());
    }
}

#[test]
fn an_import_ends_with_the_names_and_shows_the_new_profile() {
    let mut d = page_state("import-done", Input::Pad);
    let v = mods(&d).detail;
    assert_eq!(v.heading, "4 mod profiles made");
    assert_eq!(pair(&v.pairs, "AS THEY WERE"), "SupplyDrop");
    let mut f = facts();
    f.profiles[2].name = "Merc2".into();
    d.state.set_facts(f);
    d.act(Act::Activate);
    assert_eq!(mods(&d).detail.heading, "Merc2");
    let v = mods(&page_state("import-done-renamed", Input::Pad)).detail;
    let lines = pair(&v.pairs, "OTHER NAME");
    assert!(lines.contains("smart-target-2") && lines.contains("ect-fix-2"));
    let v = mods(&page_state("import-done-left-out", Input::Pad)).detail;
    let lines = pair(&v.pairs, "LEFT OUT");
    assert!(
        lines.contains("Plan/my link 4 and 2 more. The old profile"),
        "{lines}"
    );
    // An import that found nothing to do.
    let mut d = page_state("import-copying", Input::Pad);
    d.did(Did::Imported(Ok(ImportReport::default())));
    assert_eq!(mods(&d).detail.heading, "Nothing was imported");
}

/// The answer to a folder that is not looked at any more counts for nothing.
#[test]
fn a_late_answer_does_not_bring_the_import_back() {
    let mut d = page_state("import-looking", Input::Pad);
    d.act(Act::Back);
    assert_eq!(mods(&d).selected, 0);
    d.did(Did::Looked(Ok((look(), None))));
    assert_eq!(mods(&d).selected, 0);
    assert_eq!(mods(&d).detail.heading, "Community Edition");
}

/// A pack that is looked at, from this input, and the number that the answer comes with.
fn looking(from: Input) -> (Desk, u64) {
    let mut d = on_page(Screen::Mods, from);
    d.click(Area::Add, 0);
    d.did(Did::Picked(Picked::Folder(PACK.into())));
    d.state.input = from;
    match d.asks().last() {
        Some(Effect::Mods(turn, Job::Look(_))) => (d, *turn),
        e => panic!("{e:?}"),
    }
}

/// Another job with the profiles does not take the look's answer away.
#[test]
fn a_look_at_a_pack_goes_on_while_a_profile_is_renamed() {
    let (mut d, turn) = looking(Input::Pad);
    d.click(Area::List, 0);
    d.act(Act::Secondary);
    d.state.typed("Overhaul");
    d.act(Act::Done);
    assert_eq!(d.jobs().len(), 1);
    d.state.mods_did(turn, Did::Looked(Ok((look(), None))));
    assert_eq!(mods(&d).detail.heading, "Community Edition", "it waits");
    d.click(Area::Add, 0);
    assert_eq!(mods(&d).detail.heading, "3 new mods in this pack");
    assert_eq!(d.jobs(), [Job::Space], "the folder is picked already");
    let mut f = facts();
    f.profiles[1].name = "Overhaul".into();
    d.state.set_facts(f);
    d.did(Did::Renamed(Ok("Overhaul".into())));
    // What the player has is not what the look saw.
    d.click(Area::Preview, 0);
    assert_eq!(d.jobs(), [Job::Look(PACK.into())]);
    d.did(Did::Looked(Ok((look(), None))));
    d.click(Area::Preview, 0);
    assert!(d.state.dialog_view().title.starts_with("ZOMBIES HAS"));
}

#[test]
fn a_look_at_a_pack_can_be_cancelled_with_every_input() {
    for from in [Input::Mouse, Input::Keys, Input::Pad] {
        let (mut d, turn) = looking(from);
        assert_eq!(texts(&mods(&d).detail.buttons), ["CANCEL"]);
        assert_eq!(d.focus(), (Area::Add, 0));
        match from {
            Input::Mouse => d.click(Area::Preview, 0),
            Input::Keys => d.acts(&[Act::NextArea, Act::Activate]),
            Input::Pad => d.acts(&[Act::Right, Act::Activate]),
        }
        assert_eq!(mods(&d).selected, 0, "{from:?}");
        d.state.mods_did(turn, Did::Looked(Ok((look(), None))));
        assert_eq!(mods(&d).detail.heading, "Community Edition");
    }
    // The answer comes when the player is about to press CANCEL.
    let (mut d, _) = looking(Input::Pad);
    d.act(Act::Right);
    d.did(Did::Looked(Ok((look(), None))));
    assert_eq!(d.focus(), (Area::Preview, 2), "CANCEL, not MAKE");
}

/// The player left a pack that was looked at, and comes back to it.
#[test]
fn a_pack_that_was_seen_is_not_the_only_one_that_import_offers() {
    let mut d = page_state("import-short", Input::Pad);
    d.click(Area::List, 2);
    d.asks();
    d.click(Area::Add, 0);
    assert_eq!(mods(&d).detail.heading, "3 new mods in this pack");
    assert_eq!(d.jobs(), [Job::Space], "the drive may have more room now");
    d.did(Did::Space(Some(9_000_000_000)));
    let v = mods(&d).detail;
    assert!(v.foot.contains("Free on that drive: 9.0 GB"), "{}", v.foot);
    assert_eq!((v.foot_amber, v.off.row_data(0)), (false, Some(false)));
    d.state.input = Input::Mouse;
    d.click(Area::Preview, 1);
    assert_eq!(d.jobs(), [Job::AskSystem { start: None }]);
    d.did(Did::Picked(Picked::Folder("/other/pack".into())));
    assert_eq!(d.jobs(), [Job::Look("/other/pack".into())]);
}

/// The name in the question is the one that is made, and the table has it too.
#[test]
fn keep_both_says_the_name_that_is_made() {
    let mut l = look();
    l.mods[4].beside = Some("Zombies (pack 2)".into());
    let mut d = on_page(Screen::Mods, Input::Pad);
    looked(&mut d, l, 9000);
    d.act(Act::Activate);
    let text = pair(&d.state.dialog_view().pairs, "KEEP BOTH");
    assert!(text.contains("Makes \"Zombies (pack 2)\""), "{text}");
    d.asks();
    d.answer("KEEP BOTH");
    let answer = Answer {
        newer: Newer::KeepBoth,
        name: Some("Zombies (pack 2)".into()),
    };
    let answers = vec![("Zombies".to_string(), answer)];
    let pack = PACK.into();
    assert_eq!(d.jobs(), [Job::Import { pack, answers }]);
    assert_eq!(table(&mods(&d).detail)[4].0, "Zombies (pack 2)");
    d.did(Did::Imported(Ok(ImportReport {
        profiles: vec!["Merc2".into()],
        not_made: vec![NotMade {
            name: "Zombies".into(),
            title: None,
            why: "The name is taken.".into(),
        }],
        ..ImportReport::default()
    })));
    let v = mods(&d).detail;
    assert_eq!(pair(&v.pairs, "NOT MADE"), "Zombies: The name is taken.");
}

/// The list changes under an open question.
#[test]
fn a_question_is_about_the_profile_it_names() {
    let name = "Community Edition".to_string();
    let with_new = |mut f: Facts| {
        let mut new = f.profiles[1].clone();
        new.name = "Athena Sword".into();
        f.profiles.insert(1, new);
        f
    };
    let mut d = page_state("mods-remove", Input::Pad);
    d.asks();
    d.state.set_facts(with_new(facts()));
    assert_eq!(mods(&d).detail.heading, name, "it stays selected");
    d.answer("REMOVE");
    let keep_plans = true;
    assert_eq!(d.jobs(), [Job::Remove { name, keep_plans }]);

    let mut d = page_state("mods-remove", Input::Pad);
    d.asks();
    let mut f = facts();
    f.profiles.remove(1);
    d.state.set_facts(f);
    d.answer("REMOVE");
    assert_eq!(d.jobs(), []);
    assert_eq!(
        mods(&d).said,
        "Community Edition is not there any more. Nothing was removed."
    );

    let mut d = page_state("mods-delete-now", Input::Pad);
    d.asks();
    let gone = d.state.facts().removed.clone();
    let mut f = with_new(facts());
    f.removed = vec![gone[1].clone(), gone[0].clone()];
    d.state.set_facts(f.clone());
    assert_eq!(mods(&d).detail.selected, 1, "it stays selected");
    d.answer("DELETE NOW");
    assert_eq!(d.jobs(), [Job::DeleteNow(gone[0].clone())]);

    let mut d = page_state("mods-delete-now", Input::Pad);
    d.asks();
    let gone = d.state.facts().removed.clone();
    f.removed = vec![gone[1].clone()];
    d.state.set_facts(f);
    d.answer("DELETE NOW");
    assert_eq!(d.jobs(), []);
    let said = format!(
        "{} is not in Removed profiles any more. Nothing was deleted.",
        gone[0].name
    );
    assert_eq!(mods(&d).said, said);
}

#[test]
fn nothing_is_said_of_an_import_that_nobody_knows_the_end_of() {
    let mut d = page_state("import-copying", Input::Pad);
    d.did(Did::Imported(Err(SetupError {
        text: "An error of the launcher's own.".into(),
        lost: true,
        ..SetupError::default()
    })));
    let v = mods(&d).detail;
    let made = pair(&v.pairs, "FINISHED");
    assert!(!made.contains("Nothing half made"), "{made}");
    assert!(made.starts_with("Not known."), "{made}");
}

/// A pack that only fits without the mods that are asked about can still be imported.
#[test]
fn a_mod_that_is_skipped_needs_no_room() {
    let start = || {
        let mut l = look();
        let part = l.mods[4].amount;
        l.parts = vec![(vec!["Zombies".into()], part)];
        let mut d = on_page(Screen::Mods, Input::Pad);
        looked(&mut d, l, 1200);
        d.asks();
        d
    };
    let mut d = start();
    let v = mods(&d).detail;
    assert_eq!(v.off.row_data(0), Some(false));
    assert!(v.foot_amber && v.foot.contains("not enough for all"));
    d.act(Act::Activate);
    d.answer("SKIP");
    assert_eq!(d.jobs().len(), 1);
    let mut d = start();
    d.act(Act::Activate);
    d.answer("KEEP BOTH");
    assert_eq!(d.jobs(), [], "that does not fit");
    let said = mods(&d).said.to_string();
    assert!(said.contains("1.3 GB") && said.contains("1.2 GB"), "{said}");
    assert_eq!(mods(&d).detail.heading, "3 new mods in this pack");
}

/// A profile that takes the place of an old one keeps the old one's saves: the pack's are not copied.
#[test]
fn a_replaced_mod_needs_no_room_for_the_packs_saves() {
    for (answer, jobs) in [("REPLACE", 1), ("KEEP BOTH", 0)] {
        let mut l = look();
        l.parts = vec![(vec!["Zombies".into()], l.mods[4].amount)];
        l.mods[4].saves.bytes = 200_000_000;
        let mut d = on_page(Screen::Mods, Input::Pad);
        looked(&mut d, l, 1200);
        d.asks();
        d.act(Act::Activate);
        d.answer(answer);
        assert_eq!(d.jobs().len(), jobs, "{answer}: {}", mods(&d).said);
    }
}

#[test]
fn the_end_of_an_import_closes_only_its_own_question() {
    let mut d = page_state("import-stop", Input::Pad);
    d.did(Did::Imported(Ok(ImportReport::default())));
    assert!(!d.state.dialog_view().open);
    let mut d = page_state("import-copying", Input::Pad);
    d.page(Screen::Settings);
    d.click(Area::Add, 0);
    let title = d.state.dialog_view().title;
    assert!(d.state.dialog_view().open);
    d.did(Did::Imported(Ok(ImportReport::default())));
    assert_eq!(d.state.dialog_view().title, title);
}

#[test]
fn a_renamed_profile_stays_selected_on_home() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    let on_home = |d: &Desk| {
        let v = d.state.home();
        v.rows.row_data(v.selected as usize).unwrap().name
    };
    assert_eq!(on_home(&d), "Community Edition");
    d.act(Act::Secondary);
    d.state.typed("Overhaul");
    d.act(Act::Done);
    let mut f = facts();
    f.profiles[1].name = "Overhaul".into();
    d.state.set_facts(f);
    d.did(Did::Renamed(Ok("Overhaul".into())));
    assert_eq!(on_home(&d), "Overhaul");
}

/// Files that are there already are not copied, and the mod is not left without a word.
#[test]
fn a_mod_whose_files_are_there_is_ticked() {
    let mut l = look();
    l.mods[2].there = true;
    l.mods.truncate(4);
    let mut d = on_page(Screen::Mods, Input::Pad);
    looked(&mut d, l, 9000);
    d.act(Act::Activate);
    d.did(on("merc2", 0));
    let marks: Vec<_> = mods(&d).detail.rows.iter().map(|r| r.mark).collect();
    use ui::Mark::{None, Tick};
    assert_eq!(marks, [None, None, Tick, None]);
}

/// Setup and an import need the same files.
#[test]
fn setup_waits_for_an_import() {
    let mut d = page_state("import-copying", Input::Pad);
    let mut f = facts();
    f.game_missing = true;
    d.state.set_facts(f);
    d.page(Screen::Home);
    d.asks();
    d.act(Act::Activate);
    assert_eq!(
        (d.state.screen, d.asks()),
        (Screen::Home, vec![]),
        "the row"
    );
    d.click(Area::Preview, 0);
    assert_eq!((d.state.screen, d.asks()), (Screen::Home, vec![]));
    let help = d.state.home().help;
    assert!(help.head.contains("importing"), "{}", help.head);
}

/// In the one-column layout the text between the list and the buttons is read on the way.
/// The switch of the original HUD: whether it is on, whether it can be pressed, and its text.
fn hud(d: &Desk) -> (bool, bool, String) {
    let rows: Vec<_> = mods(d).detail.switches.iter().collect();
    let [row] = &rows[..] else { panic!("{rows:?}") };
    assert_eq!(row.label, "Original HUD");
    (row.on, !row.off, row.note.to_string())
}

const HUD_NOTE: &str = "The game's own HUD pictures in place of the mod's.";
const HUD_ABOUT: &str = "The game's own HUD pictures in place of the mod's. They come from your \
                         game folder. Takes effect at the next start.";

fn hud_job(name: &str, on: bool) -> Job {
    Job::OriginalHud {
        name: name.into(),
        on,
    }
}

#[test]
fn the_original_hud_is_turned_on_and_off_with_every_input() {
    for from in [Input::Pad, Input::Keys, Input::Mouse] {
        let mut d = on_page(Screen::Mods, from);
        assert_eq!(hud(&d), (false, true, HUD_NOTE.into()));
        for on in [true, false] {
            if from == Input::Mouse {
                d.click(Area::Switch, 0);
            } else {
                d.page(Screen::Home);
                d.page(Screen::Mods);
                d.acts(&[Act::Right, Act::Up, Act::Activate]);
            }
            assert_eq!(d.jobs(), [hud_job("Community Edition", on)]);
            assert_eq!(d.focus(), (Area::Switch, 0));
            // Until it is saved a second press does nothing, and the game waits.
            d.act(Act::Activate);
            d.click(Area::Switch, 0);
            assert_eq!(d.jobs(), []);
            assert_eq!(hud(&d).0, !on);
            assert_eq!(mods(&d).help, "Saving...");
            d.did(Did::HudSet(Ok(())));
            assert_eq!(hud(&d), (on, true, HUD_NOTE.into()));
            assert_eq!(d.focus(), (Area::Switch, 0), "it stays there");
            let word = if on { "on" } else { "off" };
            let said = format!("Original HUD is {word} for Community Edition from its next start.");
            assert_eq!(mods(&d).help, said);
        }
        d.click(Area::List, 3);
        assert!(!hud(&d).0, "each profile has its own");
    }
}

/// All of its text is in the help box while it has the focus, and in the row where there is none.
#[test]
fn what_the_original_hud_is_can_be_read_everywhere() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    assert_ne!(mods(&d).help, HUD_ABOUT);
    d.acts(&[Act::Right, Act::Up]);
    assert_eq!((&*mods(&d).help, &*hud(&d).2), (HUD_ABOUT, HUD_NOTE));
    d.state.set_stacked(true);
    assert_eq!(hud(&d).2, HUD_ABOUT);
}

#[test]
fn a_choice_of_hud_that_is_not_saved_says_why_and_stays_as_it_was() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.acts(&[Act::Right, Act::Up, Act::Activate]);
    d.did(Did::HudSet(Err("The game is running.".into())));
    let v = d.state.dialog_view();
    assert_eq!((&*v.title, &*v.text), ("NOT SAVED", "The game is running."));
    d.act(Act::Activate);
    assert!(!hud(&d).0);
    assert_eq!(d.focus(), (Area::Switch, 0));
}

#[test]
fn the_original_hud_is_grey_with_the_reason_where_it_makes_no_difference() {
    const CHANGED: &str = "Your game folder has a changed HUD file. Verify the game in Steam.";
    let none = page_state("mods-hud-none", Input::Pad);
    let same = "This mod already uses the original HUD.";
    assert_eq!(hud(&none), (false, false, same.into()));
    let changed = page_state("mods-hud-changed", Input::Pad);
    assert_eq!(hud(&changed), (false, false, CHANGED.into()));
    for mut d in [none, changed] {
        d.asks();
        d.click(Area::Switch, 0);
        d.acts(&[Act::Right, Act::Up, Act::Activate]);
        assert!(
            !d.jobs()
                .iter()
                .any(|j| matches!(j, Job::OriginalHud { .. }))
        );
    }
    let mut f = facts();
    f.game_hud = GameFile::NoFolder;
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    let gone = "Your game folder is not there.";
    assert_eq!(hud(&d), (false, false, gone.into()));
    // What is on can be turned off all the same.
    let mut d = page_state("mods-hud-changed-on", Input::Pad);
    assert_eq!(hud(&d), (true, true, CHANGED.into()));
    d.asks();
    d.act(Act::Activate);
    assert_eq!(d.jobs(), [hud_job("Community Edition", false)]);
}

/// Neither Vanilla, which is not in the list, nor a removed profile or an import has the switch.
#[test]
fn only_a_mod_profile_has_the_switch() {
    let states = ["mods-removed", "mods-empty", "import-preview"];
    for name in states.into_iter().chain(["mods-reading"]) {
        let mut d = page_state(name, Input::Pad);
        assert_eq!(mods(&d).detail.switches.row_count(), 0, "{name}");
        d.asks();
        d.click(Area::Switch, 0);
        assert_eq!(d.asks(), [], "{name}");
    }
}

#[test]
fn the_switch_waits_for_other_work() {
    let mut d = on_page(Screen::Mods, Input::Mouse);
    d.state.set_tidying(true);
    assert_eq!(hud(&d), (false, false, HUD_NOTE.into()));
    d.click(Area::Switch, 0);
    assert_eq!(d.asks(), []);
}

/// Beside the list it reads a text that is longer than the panel, then Down is the way on.
#[test]
fn the_switch_beside_the_list_reads_the_text() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    let lie = |at: f32| Lie {
        at,
        beyond: 300.0,
        seen: 358.0,
        ..Lie::default()
    };
    d.acts(&[Act::Right, Act::Up]);
    for (at, act, reads) in [
        (300.0, Act::Up, true),
        (0.0, Act::Up, false),
        (0.0, Act::Down, true),
    ] {
        d.state.set_lie(lie(at));
        d.act(act);
        assert_eq!(d.focus(), (Area::Switch, 0), "{at} {act:?}");
        let asked = d.asks();
        let read = matches!(asked[..], [Effect::ScrollPage(_)]);
        assert_eq!(read, reads, "{at} {act:?} {asked:?}");
    }
    d.state.set_lie(lie(300.0));
    d.act(Act::Down);
    assert_eq!(d.focus(), (Area::Preview, 0));
}

/// In the one column it stands between the text and the buttons.
#[test]
fn the_switch_is_on_the_way_through_the_one_column() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.state.set_stacked(true);
    d.acts(&[Act::Down; 5]);
    let switch = (Area::Switch, 0);
    let button = |i| (Area::Preview, i);
    for (act, want) in [
        (Act::Down, switch),
        (Act::Down, button(0)),
        (Act::Down, button(1)),
        (Act::Down, button(2)),
        (Act::Down, (Area::Quit, 0)),
        (Act::Up, button(2)),
        (Act::Up, button(1)),
        (Act::Up, button(0)),
        (Act::Up, switch),
        (Act::Up, (Area::Add, 0)),
    ] {
        d.act(act);
        assert_eq!(d.focus(), want, "{act:?}");
    }
}

#[test]
fn down_scrolls_the_text_before_it_goes_to_the_buttons() {
    let mut d = on_page(Screen::Mods, Input::Pad);
    d.state.set_stacked(true);
    d.acts(&[Act::Down; 5]);
    assert_eq!(d.focus(), (Area::Add, 0));
    d.state.set_lie(Lie {
        at: 0.0,
        beyond: 500.0,
        seen: 400.0,
        detail: 300.0,
        buttons: 850.0,
    });
    d.act(Act::Down);
    assert_eq!(d.asks(), [Effect::ScrollPage(280.0)]);
    assert_eq!(d.focus(), (Area::Text, 0), "what is read");
    d.state.set_lie(Lie {
        at: 500.0,
        beyond: 500.0,
        seen: 400.0,
        detail: 300.0,
        buttons: 850.0,
    });
    d.act(Act::Down);
    assert_eq!((d.asks(), d.focus()), (vec![], (Area::Switch, 0)));
}

/// There the buttons stand one below the other.
#[test]
fn down_goes_through_the_buttons_of_the_one_column() {
    let mut d = page_state("import-preview", Input::Keys);
    d.state.set_stacked(true);
    let button = |i| (Area::Preview, i);
    assert_eq!(d.focus(), button(0));
    for (act, want) in [
        (Act::Down, button(1)),
        (Act::Down, button(2)),
        (Act::Down, (Area::Quit, 0)),
        (Act::Up, button(2)),
        (Act::Up, button(1)),
        (Act::Up, button(0)),
        (Act::Up, (Area::Add, 0)),
    ] {
        d.act(act);
        assert_eq!(d.focus(), want, "{act:?}");
    }
    // One that is off is passed.
    let mut d = page_state("import-short", Input::Keys);
    d.state.set_stacked(true);
    assert_eq!(d.focus(), button(1));
    d.act(Act::Up);
    assert_eq!(d.focus(), (Area::Add, 0));
}

// ---- Settings

/// The page, the label, the default, a line of the file, and what is shown then. In the order of the
/// pages.
const ROWS: [(&str, &str, &str, &str, &str); 26] = [
    (
        "Display",
        "Display mode",
        "Borderless",
        "display_mode = \"windowed\"",
        "Window",
    ),
    (
        "Display",
        "Resolution",
        "Set in game",
        "render_size = 1600x900",
        "1600x900",
    ),
    (
        "Display",
        "Frame-rate cap",
        "Off",
        "fps_limit = 60",
        "60 fps",
    ),
    ("Display", "VSync", "On", "vsync = false", "Off"),
    (
        "Display",
        "Field of view",
        "Game or mod default",
        "fov = 95",
        "95\u{b0}",
    ),
    (
        "Display",
        "Skip intro videos",
        "Off",
        "skip_intros = true",
        "On",
    ),
    ("Display", "Brightness", "100%", "brightness = 120", "120%"),
    ("Display", "Contrast", "100%", "contrast = 90", "90%"),
    ("Display", "Saturation", "100%", "saturation = 50", "50%"),
    (
        "Display",
        "Edge smoothing (SMAA)",
        "Off",
        "smaa = true",
        "On",
    ),
    ("Display", "Multisampling (MSAA)", "Off", "msaa = 4", "4x"),
    (
        "Display",
        "Shadow detail",
        "Original",
        "shadow_resolution = 512",
        "512 x 512",
    ),
    ("Display", "HUD size", "100%", "hud_scale = 1.25", "125%"),
    (
        "Display",
        "Menu size",
        "Size of the screen",
        "menu_size = \"original\"",
        "Original",
    ),
    (
        "Display",
        "Menus fill the screen",
        "Game or mod default",
        "menu_fill = false",
        "Off",
    ),
    (
        "Display",
        "Menu frame-rate cap",
        "Automatic",
        "menu_fps_limit = 144",
        "144 fps",
    ),
    (
        "Gameplay",
        "Squad orders",
        "On",
        "squad_orders = false",
        "Off",
    ),
    (
        "Gameplay",
        "Game speed mode",
        "Automatic",
        "exec = \"safe\"",
        "Safe",
    ),
    (
        "Mouse",
        "Mouse look speed",
        "100%",
        "look_sensitivity = 2.5",
        "250%",
    ),
    (
        "Mouse",
        "Mouse aim snap (classic)",
        "Set in game",
        "mouse_aim_snap = 0",
        "Off",
    ),
    ("Controller", "Game pad", "Auto", "pad = \"off\"", "Off"),
    (
        "Controller",
        "Look speed",
        "100%",
        "pad_look_sensitivity = 0.75",
        "75%",
    ),
    (
        "Controller",
        "Aim assist",
        "Low",
        "aim_assist = 2",
        "Medium",
    ),
    (
        "Controller",
        "Gyro aiming",
        "Off",
        "gyro = \"always\"",
        "Always",
    ),
    (
        "Controller",
        "Menus open",
        "While held",
        "rose_mode = \"toggle\"",
        "After a press",
    ),
    (
        "Launcher",
        "Check for a new release when the launcher starts",
        "On",
        "",
        "",
    ),
];

const PAGES: [&str; 5] = ["Display", "Gameplay", "Mouse", "Controller", "Launcher"];

/// The left list: `> ` before a page of the open section, `*` before the selected one.
fn listed(d: &Desk) -> Vec<String> {
    let mark = |e: ui::SectionRow| {
        let (page, selected) = (
            if e.page { "> " } else { "" },
            if e.selected { "*" } else { "" },
        );
        format!("{page}{selected}{}", e.label)
    };
    settings(d).sections.iter().map(mark).collect()
}

/// Clicks this page in the left list, and its section before it.
fn open_page(d: &mut Desk, page: &str) {
    let at = |d: &Desk, name: &str| settings(d).sections.iter().position(|e| e.label == name);
    if at(d, page).is_none() {
        let section = at(d, "Keyboard & Mouse").unwrap();
        d.click(Area::List, section);
    }
    let i = at(d, page).unwrap_or_else(|| panic!("no page {page}"));
    d.click(Area::List, i);
    assert_eq!(settings(d).title, page.to_uppercase());
}

fn shown(d: &Desk, label: &str) -> (usize, String) {
    let v = settings(d);
    let i = v.rows.iter().position(|r| r.label == label);
    let i = i.unwrap_or_else(|| panic!("no {label}"));
    (i, v.rows.row_data(i).unwrap().value.to_string())
}

#[test]
fn each_setting_shows_the_files_value_or_the_default() {
    let mut seen = 0;
    for (section, label, default, line, set) in ROWS {
        for (text, want) in [("", default), (line, set)] {
            if want.is_empty() {
                continue;
            }
            let mut f = facts();
            f.settings = Ok(text.into());
            let mut d = Desk::new(f, Input::Pad);
            d.page(Screen::Settings);
            open_page(&mut d, section);
            assert_eq!(shown(&d, label).1, want, "{label} with {text:?}");
        }
        seen += 1;
    }
    let mut d = on_page(Screen::Settings, Input::Pad);
    let mut rows = 0;
    for page in PAGES {
        open_page(&mut d, page);
        rows += settings(&d).rows.row_count();
    }
    assert_eq!(rows, seen, "every row of the page is in the table");
}

/// What is saved is what the game reads: after each step the page shows the new value of the file.
#[test]
fn every_step_of_every_setting_is_saved_and_read_back() {
    for (section, label, default, ..) in ROWS {
        if section == "Launcher" {
            continue;
        }
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        let mut f = facts();
        f.data = data.into();
        let mut d = Desk::new(f, Input::Pad);
        d.page(Screen::Settings);
        open_page(&mut d, section);
        let row = shown(&d, label).0;
        d.act(Act::Right);
        d.acts(&vec![Act::Down; row]);
        d.asks();
        let save = |d: &mut Desk| {
            let mut done = false;
            for e in d.asks() {
                let Effect::SaveSettings(all) = e else {
                    panic!("{e:?}");
                };
                let all: Vec<_> = all.iter().map(|(k, v)| (*k, v.as_deref())).collect();
                let saved = rs3_launch::launcher::settings_edit::change(data, &all);
                let text = saved.clone().unwrap();
                let bad = rs3_launch::settings::parse(&text).1;
                assert!(bad.is_empty(), "{label}: {text} {bad:?}");
                d.state.settings_saved(saved);
                done = true;
            }
            done
        };
        // To the first, then through all of them.
        let is_check = matches!(shown(&d, label).1.as_str(), "On" | "Off") && {
            let v = settings(&d);
            v.rows.row_data(row).unwrap().kind == ui::SettingKind::Check
        };
        if is_check {
            for _ in 0..2 {
                let before = shown(&d, label).1;
                d.act(Act::Activate);
                assert!(save(&mut d));
                assert_ne!(shown(&d, label).1, before, "{label}");
            }
        } else {
            for _ in 0..60 {
                d.act(Act::Left);
                if !save(&mut d) {
                    break;
                }
            }
            let mut all = vec![shown(&d, label).1];
            loop {
                d.act(Act::Right);
                if !save(&mut d) {
                    break;
                }
                let now = shown(&d, label).1;
                assert!(!all.contains(&now), "{label}: {now} twice");
                all.push(now);
            }
            assert!(all.len() >= 2, "{label}: {all:?}");
            assert!(all.iter().any(|a| a == default), "{label}: {all:?}");
        }
        assert_eq!(settings(&d).help, settings(&d).said);
        assert!(settings(&d).help.starts_with("Saved: "));
    }
}

/// The open section lists its pages. Down and Up go through all of it, one page at a time.
#[test]
fn the_pages_of_the_open_section_are_listed_under_it() {
    for from in [Input::Pad, Input::Keys] {
        let mut d = on_page(Screen::Settings, from);
        let ways = [
            (
                Act::Down,
                [
                    "*Display,Gameplay,Keyboard & Mouse,Controller,Launcher",
                    "Display,*Gameplay,Keyboard & Mouse,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> *Mouse,> Menus & orders,> Window,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> Mouse,> *Menus & orders,> Window,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> Mouse,> Menus & orders,> *Window,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,*Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,Controller,*Launcher",
                ],
            ),
            (
                Act::Up,
                [
                    "Display,Gameplay,Keyboard & Mouse,Controller,*Launcher",
                    "Display,Gameplay,Keyboard & Mouse,*Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> Mouse,> Menus & orders,> *Window,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> Mouse,> *Menus & orders,> Window,Controller,Launcher",
                    "Display,Gameplay,Keyboard & Mouse,> *Mouse,> Menus & orders,> Window,Controller,Launcher",
                    "Display,*Gameplay,Keyboard & Mouse,Controller,Launcher",
                    "*Display,Gameplay,Keyboard & Mouse,Controller,Launcher",
                ],
            ),
        ];
        for (act, lists) in ways {
            for (i, want) in lists.into_iter().enumerate() {
                assert_eq!(listed(&d).join(","), want);
                let at = settings(&d).section as usize;
                assert_eq!(d.focus(), (Area::List, at));
                assert!(settings(&d).sections.row_data(at).unwrap().selected);
                if i + 1 < lists.len() {
                    d.act(act);
                }
            }
        }
        // One more goes nowhere.
        d.act(Act::Up);
        assert_eq!(d.focus(), (Area::List, 0));
    }
}

#[test]
fn a_click_on_a_section_opens_its_first_page() {
    let mut d = on_page(Screen::Settings, Input::Mouse);
    d.click(Area::List, 2);
    assert_eq!(settings(&d).title, "MOUSE");
    assert_eq!(d.focus(), (Area::List, 3));
    // Its own page, and the section again: they stay.
    for i in [3, 2] {
        d.click(Area::List, i);
        assert_eq!(
            (settings(&d).title.as_str(), d.focus()),
            ("MOUSE", (Area::List, 3))
        );
    }
    d.click(Area::List, 6);
    assert_eq!(settings(&d).title, "CONTROLLER");
    assert_eq!(d.focus(), (Area::List, 3));
    // There is nothing.
    d.click(Area::List, 6);
    assert_eq!(settings(&d).title, "CONTROLLER");
}

#[test]
fn mouse_and_controller_are_restored_each_alone() {
    for (page, others, keys) in [
        (
            "Mouse",
            "Display, Gameplay, Menus & orders, Window, Controller and Launcher are not changed",
            vec!["look_sensitivity", "mouse_aim_snap"],
        ),
        (
            "Controller",
            "Display, Gameplay, Mouse, Menus & orders, Window and Launcher are not changed",
            vec![
                "pad",
                "pad_look_sensitivity",
                "aim_assist",
                "gyro",
                "rose_mode",
            ],
        ),
    ] {
        let mut d = on_page(Screen::Settings, Input::Keys);
        open_page(&mut d, page);
        assert_eq!(
            settings(&d).restore,
            format!("RESTORE {} DEFAULTS", page.to_uppercase())
        );
        d.asks();
        assert!(d.state.letter("r"), "R as well as F2");
        let v = d.state.dialog_view();
        assert_eq!(
            v.title,
            format!("RESTORE {} DEFAULTS?", page.to_uppercase())
        );
        assert!(v.tail.starts_with(others), "{}", v.tail);
        assert!(!d.state.letter("r"), "the question is open");
        d.answer("RESTORE");
        let [Effect::SaveSettings(saved)] = &d.asks()[..] else {
            panic!("nothing is saved");
        };
        let saved: Vec<&str> = saved.iter().map(|(k, _)| *k).collect();
        assert_eq!(saved, keys);
    }
    let mut d = on_page(Screen::Settings, Input::Keys);
    assert!(!d.state.letter("t"));
    open_page(&mut d, "Launcher");
    assert!(!d.state.letter("r"), "it has no defaults to restore");
}

#[test]
fn the_new_pages_say_what_their_settings_do() {
    let at = |page: &str, row: usize, from: Input| {
        let mut d = on_page(Screen::Settings, from);
        open_page(&mut d, page);
        d.state.input = from;
        d.act(Act::Right);
        d.acts(&vec![Act::Down; row]);
        d
    };
    let pairs = |d: &Desk| -> Vec<String> {
        let all = settings(d).about.pairs;
        all.iter()
            .map(|p| format!("{}: {}", p.key, p.value))
            .collect()
    };
    let d = at("Mouse", 0, Input::Keys);
    assert_eq!(settings(&d).about.panel, "MOUSE LOOK SPEED");
    assert_eq!(pairs(&d), ["STANDARD: 100%"]);
    assert_eq!(
        hints(&d),
        ["Slower", "Faster", "Restore Mouse defaults", "Sections"]
    );
    let d = at("Mouse", 0, Input::Pad);
    assert_eq!(
        hints(&d),
        [
            "Change",
            "Move",
            "Restore Mouse defaults",
            "Pages",
            "Sections"
        ]
    );
    let d = at("Controller", 4, Input::Pad);
    let v = settings(&d);
    assert_eq!(v.about.panel, "MENUS OPEN");
    assert_eq!(
        v.about.text,
        "While held: a menu shows while you hold its button. After a press: it stays until you \
         pick, cancel or press again."
    );
    assert_eq!(
        pairs(&d),
        ["COUNTS FOR: Team, weapon, gear and go-code menus"]
    );
    // Our keys are set in the launcher now.
    for (page, n) in [("Mouse", 2), ("Controller", 5)] {
        for row in 0..n {
            assert!(!pairs(&at(page, row, Input::Keys)).concat().contains("KEYS"));
        }
    }
}

#[test]
fn squad_orders_are_under_gameplay() {
    let mut d = on_page(Screen::Settings, Input::Pad);
    d.acts(&[Act::Down, Act::Activate]);
    let v = settings(&d);
    assert_eq!((v.title.as_str(), v.rows.row_count()), ("GAMEPLAY", 2));
    assert_eq!(v.restore, "RESTORE GAMEPLAY DEFAULTS");
    d.act(Act::Activate);
    let off = Effect::SaveSettings(vec![("squad_orders", Some("false".into()))]);
    assert_eq!(d.asks(), [off]);
    d.state.settings_saved(Ok("squad_orders = false\n".into()));
    assert!(!settings(&d).rows.row_data(0).unwrap().on);
    assert!(settings(&d).help.starts_with("Saved: squad orders off."));
}

/// On the row of Game speed mode, with this known about it and this in the file.
fn speed(known: Speed, file: &str, from: Input) -> Desk {
    let mut f = facts();
    f.speed = known;
    f.settings = Ok(file.into());
    let mut d = Desk::new(f, from);
    d.page(Screen::Settings);
    d.acts(&[Act::Down, Act::Right, Act::Down]);
    d.asks();
    assert_eq!(settings(&d).about.panel, "GAME SPEED MODE");
    d
}

/// What `last-run.json` can say: how it ran, and why not in the fast mode.
fn ran(fast: bool, why: Option<&str>) -> Option<Last> {
    let why = why.map(String::from);
    Some(Last { fast, why })
}

const ONE_DEATH: &str = "the last run in direct mode ended without a report";
const TWO_DEATHS: &str = "direct mode ended 2 times without a report on this computer";
const STAYS: &str = "Safe mode, because the fast mode ended more than once without a report. Pick \
                     Automatic again, or update Open-R63, to try the fast mode.";

#[test]
fn game_speed_mode_says_what_each_choice_does_here() {
    let v = settings(&speed(Speed::default(), "", Input::Pad)).about;
    assert_eq!(pair(&v.pairs, "LAST RUN"), "Not known");
    assert_eq!(pair(&v.pairs, "NEXT START"), "");
    let start = "Automatic, the default, uses the fast mode when it can";
    assert!(v.text.starts_with(start), "{}", v.text);
    assert!(!v.text.contains("Windows"), "{}", v.text);
}

/// The page says of this computer what the game does on it.
#[test]
fn game_speed_mode_knows_where_the_fast_mode_is_the_default() {
    let empty = tempfile::tempdir().unwrap();
    let known = Speed::read(empty.path());
    let fast = cfg!(all(
        target_arch = "x86_64",
        any(target_os = "linux", windows)
    ));
    assert_eq!(known.no_fast, !fast);
}

/// A computer that is neither, as a Mac or one with an ARM processor.
#[test]
fn game_speed_mode_does_not_speak_of_windows_elsewhere() {
    let known = Speed {
        no_fast: true,
        last: ran(false, None),
        ..Speed::default()
    };
    let v = settings(&speed(known, "", Input::Pad)).about;
    let start =
        "Both choices use the safe mode on this computer: a translator runs the game's code.";
    assert!(v.text.starts_with(start), "{}", v.text);
    let last = pair(&v.pairs, "LAST RUN");
    assert_eq!(last, "Safe mode, as always on this computer.");
    assert_eq!(pair(&v.pairs, "NEXT START"), "");
}

#[test]
fn game_speed_mode_says_how_the_last_run_ran_and_why() {
    let no_room = Some("the low 4 GiB of the address space is already in use");
    for (last, want) in [
        (ran(true, None), "Fast mode"),
        (ran(false, None), "Safe mode, as it was chosen."),
        (
            ran(false, no_room),
            "Safe mode, because the fast mode could not start: the low 4 GiB of the address space \
             is already in use.",
        ),
    ] {
        let known = Speed {
            last,
            ..Speed::default()
        };
        let v = settings(&speed(known, "", Input::Pad)).about;
        assert_eq!(pair(&v.pairs, "LAST RUN"), want);
        assert_eq!(pair(&v.pairs, "NEXT START"), "", "{want}");
    }
}

/// `RS3_EXEC` wins, so the page says so.
#[test]
fn game_speed_mode_says_when_it_does_not_count() {
    for (forced, want) in [
        (
            Choice::Jit,
            "to jit on this computer, and it wins: every start uses the safe mode",
        ),
        (
            Choice::Native,
            "to native on this computer, and it wins: a start uses the fast mode",
        ),
        (
            Choice::Auto,
            "to auto on this computer, and it wins: a start uses the fast mode",
        ),
    ] {
        let known = Speed {
            forced: Some(forced),
            ..crashed(1, 1, None)
        };
        // On every computer.
        let elsewhere = Speed {
            no_fast: true,
            ..known.clone()
        };
        let text = |known| settings(&speed(known, "", Input::Pad)).about.text;
        assert_eq!(text(elsewhere), text(known.clone()));
        let v = settings(&speed(known, "", Input::Pad)).about;
        let start = format!("This setting does not count now. RS3_EXEC is set {want}");
        assert!(v.text.starts_with(&start), "{}", v.text);
        // Only `auto` looks at how the last runs ended.
        let next = if forced == Choice::Auto { STAYS } else { "" };
        assert_eq!(pair(&v.pairs, "NEXT START"), next, "{forced:?}");
    }
}

/// After the fast mode ended without a word: so many runs that were counted, and new ones.
fn crashed(counted: u32, new: u32, why: Option<&str>) -> Speed {
    Speed {
        last: why.and_then(|w| ran(false, Some(w))),
        deaths: Deaths {
            counted,
            new,
            unsure: false,
        },
        ..Speed::default()
    }
}

#[test]
fn after_a_crash_game_speed_mode_says_what_the_next_start_does() {
    let ended = "Fast mode. It ended without a report.";
    let because = "Safe mode, because the fast mode had ended without a report.";
    let again = "It tries the fast mode again.";
    let once = "Safe mode, this one time. Pick Automatic again to try the fast mode at once.";
    for (known, last, next) in [
        (crashed(0, 1, None), ended, once),
        (crashed(1, 0, Some(ONE_DEATH)), because, again),
        (crashed(1, 1, None), ended, STAYS),
        (crashed(2, 0, Some(TWO_DEATHS)), because, STAYS),
        // Its report could not be written, but how it ran could.
        (
            Speed {
                last: ran(true, None),
                ..crashed(0, 1, None)
            },
            ended,
            once,
        ),
        // The count is damaged: the next run is careful, whatever the last one was.
        (
            Speed {
                last: ran(true, None),
                deaths: Deaths {
                    unsure: true,
                    ..Deaths::default()
                },
                ..crashed(0, 0, None)
            },
            "Fast mode",
            once,
        ),
        // Chosen again: the last run stays what it was.
        (crashed(0, 0, Some(TWO_DEATHS)), because, again),
    ] {
        for (file, next) in [("", next), ("exec = safe\n", "")] {
            let v = settings(&speed(known.clone(), file, Input::Pad)).about;
            assert_eq!(pair(&v.pairs, "LAST RUN"), last, "{known:?}");
            assert_eq!(pair(&v.pairs, "NEXT START"), next, "{known:?} {file:?}");
        }
        // Without the fast mode there is nothing to try again.
        let elsewhere = Speed {
            no_fast: true,
            ..known
        };
        let v = settings(&speed(elsewhere, "", Input::Pad)).about;
        assert_eq!(pair(&v.pairs, "NEXT START"), "");
    }
}

/// Automatic is set all the time, but choosing it again is the way back to the fast mode.
#[test]
fn automatic_can_be_chosen_again_after_a_crash() {
    let auto = || Effect::SaveSettings(vec![("exec", Some("auto".into()))]);
    let choose = |known: Speed, from| {
        let mut d = speed(known, "", from);
        if from == Input::Mouse {
            d.click(Area::More, 1);
            d.click(Area::Choice, 0);
        } else {
            d.acts(&[Act::Activate, Act::Activate]);
        }
        assert_eq!(settings(&d).open, -1);
        d
    };
    for from in [Input::Mouse, Input::Keys, Input::Pad] {
        let mut d = choose(crashed(2, 0, Some(TWO_DEATHS)), from);
        assert_eq!(d.asks(), [auto()], "{from:?}");
        d.state.settings_saved(Ok("exec = auto\n".into()));
        d.state.speed_read(crashed(0, 0, Some(TWO_DEATHS)));
        let v = settings(&d);
        assert_eq!(
            v.help,
            "Saved: game speed mode Automatic. The next start tries the fast mode again."
        );
        let next = pair(&v.about.pairs, "NEXT START");
        assert_eq!(next, "It tries the fast mode again.");
        // Now it is only what is set already.
        d.acts(&[Act::Activate, Act::Activate]);
        assert_eq!(d.asks(), [], "{from:?}");
        // As it is without a crash.
        assert_eq!(choose(crashed(0, 0, None), from).asks(), []);
    }
    // Where there is no fast mode, nothing else is promised.
    let mut elsewhere = crashed(2, 0, Some(TWO_DEATHS));
    elsewhere.no_fast = true;
    let mut d = choose(elsewhere, Input::Pad);
    assert_eq!(d.asks(), [auto()]);
    d.state.settings_saved(Ok("exec = auto\n".into()));
    let applies = "Saved: game speed mode Automatic. It applies the next time a profile starts.";
    assert_eq!(settings(&d).help, applies);
    // Safe is not chosen twice.
    let mut d = speed(crashed(2, 0, None), "exec = safe\n", Input::Pad);
    d.acts(&[Act::Activate, Act::Activate]);
    assert_eq!(d.asks(), []);
}

/// A word that the game does not know counts as Automatic for it, and here.
#[test]
fn an_unknown_game_speed_mode_harms_nothing() {
    let file = "# mine\nexec = turbo\nfov = 90\nnew_thing = 7\n";
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("settings.toml"), file).unwrap();
    let mut d = speed(Speed::default(), file, Input::Pad);
    assert_eq!(shown(&d, "Game speed mode").1, "Automatic");
    d.act(Act::Right);
    let asks = d.asks();
    let [Effect::SaveSettings(all)] = &asks[..] else {
        panic!("{asks:?}");
    };
    let all: Vec<_> = all.iter().map(|(k, v)| (*k, v.as_deref())).collect();
    let saved = rs3_launch::launcher::settings_edit::change(folder.path(), &all).unwrap();
    assert!(saved.starts_with("# mine\n") && saved.contains("fov = 90\nnew_thing = 7\n"));
    assert!(!saved.contains("turbo"), "{saved}");
    d.state.settings_saved(Ok(saved));
    assert_eq!(shown(&d, "Game speed mode").1, "Safe");
}

/// What the page knows is read when it is opened; facts that were read before do not undo it.
#[test]
fn older_facts_do_not_bring_the_crash_back() {
    let mut d = speed(crashed(2, 0, Some(TWO_DEATHS)), "", Input::Pad);
    let old = d.state.facts().clone();
    d.state.speed_read(crashed(0, 0, None));
    d.state.set_facts(old);
    assert_eq!(d.state.facts().speed, crashed(0, 0, None));
}

/// A number that the player wrote into the file stays among the choices until another is picked.
#[test]
fn a_value_of_the_players_own_is_shown_and_can_be_left() {
    let mut f = facts();
    f.settings = Ok("fps_limit = 75\n".into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Settings);
    assert_eq!(shown(&d, "Frame-rate cap").1, "75 fps");
    d.asks();
    d.acts(&[Act::Right, Act::Down, Act::Down, Act::Left]);
    let to = |v: &str| Effect::SaveSettings(vec![("fps_limit", Some(v.into()))]);
    assert_eq!(d.asks(), [to("60")]);
    d.act(Act::Right);
    assert_eq!(d.asks(), [to("90")]);
}

/// The menus' cap: the monitor's rate, four usual ones, and a number of the player's own between them.
#[test]
fn the_menu_cap_has_the_monitors_rate_and_the_players_own() {
    for (text, now, next) in [
        ("", "Automatic", "60"),
        ("menu_fps_limit = 90\n", "90 fps", "120"),
        ("menu_fps_limit = 0\n", "Off", "60"),
        ("menu_fps_limit = 144\n", "144 fps", "165"),
    ] {
        let mut f = facts();
        f.settings = Ok(text.into());
        let mut d = Desk::new(f, Input::Pad);
        d.page(Screen::Settings);
        let (row, shows) = shown(&d, "Menu frame-rate cap");
        assert_eq!(shows, now, "{text}");
        d.asks();
        d.act(Act::Right);
        d.acts(&vec![Act::Down; row]);
        d.act(Act::Right);
        assert_eq!(d.asks(), [Effect::SaveSettings(vec![("menu_fps_limit", Some(next.into()))])], "{text}");
    }
}

/// Without a line in the file a mod pack decides, and the player can go back to that.
#[test]
fn the_filled_menus_are_the_packs_until_the_player_chooses() {
    let mut f = facts();
    f.settings = Ok("# mine\nmenu_fill = true\n".into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Settings);
    let (row, now) = shown(&d, "Menus fill the screen");
    assert_eq!(now, "On");
    d.asks();
    let to = |v: Option<&str>| Effect::SaveSettings(vec![("menu_fill", v.map(String::from))]);
    d.act(Act::Right);
    d.acts(&vec![Act::Down; row]);
    d.act(Act::Left);
    assert_eq!(d.asks(), [to(Some("false"))]);
    d.state.settings_saved(Ok("# mine\nmenu_fill = false\n".into()));
    d.act(Act::Left);
    assert_eq!(d.asks(), [to(None)]);
    d.state.settings_saved(Ok("# mine\n".into()));
    assert_eq!(shown(&d, "Menus fill the screen").1, "Game or mod default");
}

/// The file of the first pre-release, with what Setup and its Settings page wrote: nothing is lost, and the new
/// settings have their defaults.
#[test]
fn a_settings_file_of_the_first_pre_release_still_loads() {
    let old = "render_size = native\nfov = 95\nsmaa = true\nhud_scale = 1.25\nexec = \"safe\"\n\
               pad_look_sensitivity = 0.75\nmouse_aim_snap = 0\nvsync = false\n";
    let (s, bad) = rs3_launch::settings::parse(old);
    assert_eq!(bad, Vec::<String>::new());
    assert!(s.menu_screen && !s.menu_fill && s.smaa && s.fov == 95 && s.hud_scale_pct == 125);
    let mut f = facts();
    f.settings = Ok(old.into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Settings);
    let now = |label| shown(&d, label).1;
    assert_eq!(now("HUD size"), "125%");
    assert_eq!(now("Menu size"), "Size of the screen");
    assert_eq!(now("Menus fill the screen"), "Game or mod default");
}

#[test]
fn defaults_are_restored_after_a_question_and_for_one_section() {
    let mut d = page_state("settings-restore", Input::Pad);
    d.asks();
    let v = d.state.dialog_view();
    assert_eq!(v.title, "RESTORE DISPLAY DEFAULTS?");
    assert!(v.text.contains("16 Display settings"), "{}", v.text);
    assert!(
        v.tail.starts_with(
            "Gameplay, Mouse, Menus & orders, Window, Controller and Launcher are not changed"
        )
    );
    assert_eq!(d.focus(), (Area::Dialog, 1), "CANCEL");
    d.act(Act::Back);
    assert_eq!(d.asks(), []);
    d.act(Act::Secondary);
    d.answer("RESTORE");
    let [Effect::SaveSettings(keys)] = &d.asks()[..] else {
        panic!("nothing is saved");
    };
    assert_eq!(keys.len(), 16);
    // The lines go, and the picture has the screen's size and shape, as Setup makes it for a new player.
    for (key, value) in keys {
        let want = match *key {
            "render_size" => Some("native"),
            "fov" => Some("auto-unless-mod"),
            _ => None,
        };
        assert_eq!(value.as_deref(), want, "{key}");
    }
    // Launcher has no such strip.
    open_page(&mut d, "Launcher");
    assert_eq!(settings(&d).restore, "");
    d.act(Act::Secondary);
    assert!(!d.state.dialog_view().open);
}

#[test]
fn a_file_that_cannot_be_read_is_never_written() {
    let mut d = page_state("settings-unreadable", Input::Pad);
    d.asks();
    assert!(settings(&d).amber && settings(&d).help.contains("cannot be read"));
    for act in [Act::Right, Act::Activate, Act::Left, Act::Secondary] {
        d.act(act);
        if act == Act::Right {
            continue;
        }
        assert_eq!(d.state.dialog_view().title, "YOUR SETTINGS CANNOT BE READ");
        d.act(Act::Back);
        assert_eq!(d.asks(), [], "{act:?}");
    }
    // The page reads it again when it is opened.
    d.page(Screen::Home);
    d.asks();
    d.page(Screen::Settings);
    assert_eq!(d.asks(), [Effect::ReadSettings]);
}

#[test]
fn a_change_that_is_not_saved_says_why() {
    let v = settings(&page_state("settings-not-saved", Input::Pad));
    assert!(v.amber && v.help.starts_with("Not saved. "), "{}", v.help);
    let row = v.rows.row_data(4).unwrap();
    assert_eq!(row.value, "90\u{b0}", "as it is in the file");
}

#[test]
fn the_ways_through_settings() {
    use Act::{Activate, Back, Down, NextArea, PrevArea, Right, Up};
    for from in [Input::Pad, Input::Keys] {
        let ways: [(&[Act], (Area, usize)); 9] = [
            (&[], (Area::List, 0)),
            (&[Down, Down], (Area::List, 3)),
            (&[Right], (Area::Table, 0)),
            (&[Activate, Down], (Area::Table, 1)),
            (&[Right, Up], (Area::Table, 0)),
            (&[Right, Down, Back], (Area::List, 0)),
            (&[NextArea, NextArea], (Area::Add, 0)),
            (&[PrevArea], (Area::Quit, 0)),
            (
                &[Down, Down, Down, Down, Down, Down, Right, Down],
                (Area::Preview, 0),
            ),
        ];
        for (way, want) in ways {
            let mut d = on_page(Screen::Settings, from);
            d.acts(way);
            assert_eq!(d.focus(), want, "{way:?}");
            assert_eq!(d.asks(), [], "{way:?}");
        }
        let mut d = on_page(Screen::Settings, from);
        d.act(Back);
        assert_eq!(d.state.screen, Screen::Home);
        // The folder of the player's data, in the last section.
        let mut d = page_state("settings-launcher", from);
        d.asks();
        d.acts(&[Down, Activate]);
        assert_eq!(d.asks(), [Effect::OpenFile(page_states::DATA.into())]);
    }
}

/// The mouse has an arrow at each side of a number and the whole of the others.
#[test]
fn settings_are_changed_with_the_mouse() {
    let mut d = on_page(Screen::Settings, Input::Mouse);
    let one = |d: &mut Desk| match &d.asks()[..] {
        [Effect::SaveSettings(all)] => all[0].clone(),
        e => panic!("{e:?}"),
    };
    d.click(Area::Less, 6);
    assert_eq!(one(&mut d), ("brightness", Some("95".into())));
    d.click(Area::More, 6);
    assert_eq!(one(&mut d), ("brightness", Some("105".into())));
    // A choice opens its list; its arrow does the same.
    d.click(Area::More, 0);
    assert_eq!((d.asks(), settings(&d).open), (vec![], 0));
    d.click(Area::Choice, 1);
    assert_eq!(one(&mut d), ("display_mode", Some("windowed".into())));
    assert_eq!(settings(&d).open, -1);
    // Beside the list it only closes, and so does the choice that is set already.
    for (area, i) in [(Area::Aside, 0), (Area::Choice, 0)] {
        d.click(Area::More, 0);
        assert_eq!(settings(&d).open, 0);
        d.click(area, i);
        assert_eq!((d.asks(), settings(&d).open), (vec![], -1), "{area:?}");
    }
    d.click(Area::More, 5);
    assert_eq!(one(&mut d), ("skip_intros", Some("true".into())));
    d.click(Area::Table, 2);
    assert_eq!(
        (d.asks(), d.focus()),
        (vec![], (Area::Table, 2)),
        "it is only selected"
    );
}

/// On the Settings page with the list of this row open.
fn open_list(label: &str, from: Input) -> Desk {
    let mut d = on_page(Screen::Settings, from);
    let (section, ..) = ROWS.iter().find(|r| r.1 == label).unwrap();
    open_page(&mut d, section);
    d.state.input = from;
    let row = shown(&d, label).0;
    d.act(Act::Right);
    d.acts(&vec![Act::Down; row]);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [], "{label}: nothing is saved yet");
    d
}

#[test]
fn a_list_shows_every_choice_and_saves_the_one_that_is_picked() {
    let mut lists = 0;
    for (_, label, default, ..) in ROWS {
        let mut d = on_page(Screen::Settings, Input::Keys);
        let (section, ..) = ROWS.iter().find(|r| r.1 == label).unwrap();
        open_page(&mut d, section);
        let (row, _) = shown(&d, label);
        if settings(&d).rows.row_data(row).unwrap().kind != ui::SettingKind::Choice {
            continue;
        }
        lists += 1;
        let d = open_list(label, Input::Keys);
        let v = settings(&d);
        assert_eq!(v.open, row as i32, "{label}");
        let all = texts(&v.choices);
        let set = v.chosen as usize;
        assert!(all[set].starts_with(default), "{label}: {all:?}");
        assert_eq!(v.at, v.chosen, "it begins there");
        for to in (0..all.len()).filter(|i| *i != set) {
            let mut d = open_list(label, Input::Keys);
            let act = if to > set { Act::Down } else { Act::Up };
            for _ in 0..to.abs_diff(set) {
                d.act(act);
                assert_eq!(d.asks(), [], "{label}: saved while moving");
            }
            assert_eq!(settings(&d).at, to as i32);
            assert_eq!(settings(&d).chosen, set as i32);
            d.act(Act::Activate);
            let asks = d.asks();
            let [Effect::SaveSettings(saved)] = &asks[..] else {
                panic!("{label}: {asks:?}");
            };
            assert_eq!(saved.len(), 1);
            assert_eq!(settings(&d).open, -1);
            assert_eq!(d.focus(), (Area::Table, row));
        }
    }
    assert_eq!(lists, 14);
}

#[test]
fn an_open_list_keeps_the_page_behind_it_still() {
    for from in [Input::Keys, Input::Pad] {
        let mut d = open_list("Shadow detail", from);
        let n = settings(&d).choices.row_count();
        let look = |d: &Desk| {
            let v = settings(d);
            (v.section, v.open, v.at, v.chosen)
        };
        let before = look(&d);
        for act in [
            Act::Left,
            Act::Right,
            Act::Secondary,
            Act::Refresh,
            Act::NextArea,
            Act::PrevArea,
            Act::NextTab,
            Act::PrevTab,
            Act::Tab(0),
        ] {
            d.act(act);
            assert_eq!((d.asks(), d.state.screen), (vec![], Screen::Settings));
            assert_eq!(look(&d), before, "{act:?}");
        }
        // It ends at both ends.
        d.act(Act::Up);
        assert_eq!(settings(&d).at, 0);
        d.acts(&vec![Act::Down; n + 3]);
        assert_eq!(settings(&d).at as usize, n - 1);
        assert_eq!(hints(&d), ["Pick", "Move", "Close"]);
        d.act(Act::Back);
        assert_eq!((d.asks(), settings(&d).open), (vec![], -1));
        let row = shown(&d, "Shadow detail").0;
        assert_eq!(d.focus(), (Area::Table, row));
        // The next B is the page's again.
        d.act(Act::Back);
        assert_eq!(d.focus(), (Area::List, 0));
        // Ctrl+Q still asks, and the list is gone.
        let mut d = open_list("Shadow detail", from);
        d.act(Act::AskQuit);
        assert!(d.state.dialog_view().open);
        assert_eq!(settings(&d).open, -1);
    }
}

#[test]
fn the_resolutions_are_the_ones_of_the_screen() {
    let list = |screen, text: &str| {
        let mut f = facts();
        f.settings = Ok(text.into());
        let mut d = Desk::new(f, Input::Mouse);
        d.state.set_screen_size(screen);
        d.page(Screen::Settings);
        d.click(Area::More, 1);
        let v = settings(&d);
        let row = v.rows.row_data(1).unwrap().value.to_string();
        let all = texts(&v.choices);
        (row, all[v.chosen as usize].clone(), all)
    };
    let (row, chosen, all) = list(Some((1920, 1080)), "render_size = native\n");
    assert_eq!(chosen, "Size of the screen (1920x1080)");
    assert_eq!(row, "Size of the screen");
    let sizes = [
        "1280x720",
        "1280x800",
        "1600x900",
        "1920x1080",
        "1024x768",
        "1280x960",
    ];
    assert_eq!(all[1..7], sizes);
    assert_eq!(all[7..], ["Set in game"]);
    // The very wide ones only on such a screen; nothing larger than the screen.
    let (.., all) = list(Some((3840, 2160)), "");
    assert_eq!(all.len(), 2 + 11);
    assert!(!all.contains(&"3440x1440".into()));
    let (.., all) = list(Some((3440, 1440)), "");
    assert!(all.contains(&"3440x1440".into()) && !all.contains(&"3840x2160".into()));
    // Without a known screen: all of them.
    let (_, chosen, all) = list(None, "");
    assert_eq!((all.len(), all[0].as_str()), (2 + 12, "Size of the screen"));
    assert_eq!(chosen, "Set in game");
    // One that was written by hand.
    let (row, chosen, all) = list(Some((1280, 800)), "render_size = 1000x700\n");
    assert_eq!((row.as_str(), chosen.as_str()), ("1000x700", "1000x700"));
    assert_eq!(all.last().unwrap(), "Set in game");
}

/// The player's own value is in the list, and settings that cannot be read are not written over.
#[test]
fn a_list_of_the_players_own_settings() {
    let mut f = facts();
    f.settings = Ok("fps_limit = 75\n".into());
    let mut d = Desk::new(f.clone(), Input::Pad);
    d.page(Screen::Settings);
    d.asks();
    d.click(Area::More, 2);
    let v = settings(&d);
    assert_eq!(texts(&v.choices)[v.chosen as usize], "75 fps");
    f.settings = Err("no".into());
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Settings);
    d.asks();
    d.click(Area::More, 2);
    assert_eq!(d.state.dialog_view().title, "YOUR SETTINGS CANNOT BE READ");
    assert_eq!((d.asks(), settings(&d).open), (vec![], -1));
}

/// Where a number's knob is.
fn share(d: &Desk, label: &str) -> f32 {
    let v = settings(d);
    v.rows.iter().find(|r| r.label == label).unwrap().share
}

const PERCENTS: [(&str, &str, u32, u32); 4] = [
    ("Brightness", "brightness", 50, 200),
    ("Contrast", "contrast", 50, 200),
    ("Saturation", "saturation", 0, 200),
    ("HUD size", "hud_scale", 50, 150),
];

#[test]
fn a_hundred_percent_is_in_the_middle_of_its_slider() {
    for (label, key, low, high) in PERCENTS {
        let at = |n: u32| {
            let mut f = facts();
            let n = match key {
                "hud_scale" => format!("{}.{:02}", n / 100, n % 100),
                _ => n.to_string(),
            };
            f.settings = Ok(format!("{key} = {n}\n"));
            let mut d = Desk::new(f, Input::Pad);
            d.page(Screen::Settings);
            let v = settings(&d);
            assert!(v.rows.iter().find(|r| r.label == label).unwrap().middle);
            share(&d, label)
        };
        assert_eq!([at(low), at(100), at(high)], [0.0, 0.5, 1.0], "{label}");
        assert!((at(100 - (100 - low) / 2) - 0.25).abs() < 0.03, "{label}");
        // One written by hand stands between its neighbours.
        assert!(at(105) < at(107) && at(107) < at(110), "{label}");
    }
    let d = on_page(Screen::Settings, Input::Pad);
    let v = settings(&d);
    let fov = v.rows.iter().find(|r| r.label == "Field of view").unwrap();
    assert_eq!((fov.share, fov.middle), (0.0, false));
}

#[test]
fn a_knob_goes_to_the_nearest_step_and_is_saved_when_it_is_let_go() {
    for (label, key, low, high) in PERCENTS {
        let mut d = on_page(Screen::Settings, Input::Mouse);
        let (row, _) = shown(&d, label);
        for (to, want) in [(0.0, low), (1.0, high), (0.51, 100)] {
            let s = d.state.slide(row, to);
            assert_eq!(s.value, format!("{want}%"), "{label}");
            assert_eq!(d.asks(), [], "not while it is held");
        }
        for (to, want) in [(-3.0, low), (9.0, high)] {
            let asks = d.state.slid(row, to);
            let want = match key {
                "hud_scale" => format!("{}.{:02}", want / 100, want % 100),
                _ => want.to_string(),
            };
            assert_eq!(asks, [Effect::SaveSettings(vec![(key, Some(want))])]);
            assert_eq!(d.focus(), (Area::Table, row));
        }
        assert_eq!(d.state.slid(row, 0.5), [], "{label}: as it was");
    }
    // The field of view goes by its steps, and the first of them is no angle.
    let d = on_page(Screen::Settings, Input::Mouse);
    let fov = shown(&d, "Field of view");
    assert_eq!(d.state.slide(fov.0, 0.0).value, fov.1);
    assert_eq!(d.state.slide(fov.0, 1.0).value, "140\u{b0}");
    // The automatic ones are words too, and what Setup writes is the default that is named.
    for (text, name) in [("auto", "Auto"), ("auto-unless-mod", "Auto, or the mod's"), ("1", "Auto")] {
        let mut f = facts();
        f.settings = Ok(format!("fov = {text}\n"));
        let mut d = Desk::new(f, Input::Mouse);
        d.page(Screen::Settings);
        let row = shown(&d, "Field of view");
        assert_eq!(row.1, name);
        let slid = d.state.slid(row.0, 1.0);
        assert_eq!(slid, [Effect::SaveSettings(vec![("fov", Some("140".into()))])]);
    }
    // A row that is no slider, or none at all.
    for row in [0, 5, 99] {
        let mut d = on_page(Screen::Settings, Input::Mouse);
        assert_eq!(d.state.slid(row, 0.0), []);
    }
}

/// A tenth to ten times: half as fast and twice as fast are as far from the middle.
#[test]
fn a_look_speed_has_100_percent_in_the_middle() {
    for (label, key) in [
        ("Look speed", "pad_look_sensitivity"),
        ("Mouse look speed", "look_sensitivity"),
    ] {
        let page = if label == "Look speed" {
            "Controller"
        } else {
            "Mouse"
        };
        let at = |v: &str| {
            let mut f = facts();
            f.settings = Ok(format!("{key} = {v}\n"));
            let mut d = Desk::new(f, Input::Pad);
            d.page(Screen::Settings);
            open_page(&mut d, page);
            share(&d, label)
        };
        for (v, want) in [("0.1", 0.0), ("1", 0.5), ("10", 1.0)] {
            assert!((at(v) - want).abs() < 0.001, "{label} {v}: {}", at(v));
        }
        assert!((at("0.5") + at("2.0") - 1.0).abs() < 0.001, "{label}");
        let mut d = on_page(Screen::Settings, Input::Mouse);
        open_page(&mut d, page);
        d.asks();
        let row = shown(&d, label).0;
        assert_eq!(d.state.slide(row, 0.505).value, "100%");
        let saved = Effect::SaveSettings(vec![(key, Some("10.00".into()))]);
        assert_eq!(d.state.slid(row, 1.0), [saved]);
    }
}

#[test]
fn the_mouse_snap_says_that_the_games_own_keys_do_nothing_then() {
    let mut d = on_page(Screen::Settings, Input::Pad);
    d.click(Area::List, 2);
    let row = shown(&d, "Mouse aim snap (classic)").0;
    d.act(Act::Right);
    d.acts(&vec![Act::Down; row]);
    let v = settings(&d).about;
    assert_eq!(v.panel, "MOUSE AIM SNAP");
    assert!(v.text.contains("F2") && v.text.contains("do nothing"));
}

// ---- News

#[test]
fn nothing_is_asked_with_the_check_off() {
    let mut f = facts();
    f.update_check = false;
    let mut d = Desk::new(f, Input::Pad);
    assert_eq!(d.asks(), [], "at the start");
    d.page(Screen::News);
    assert_eq!(d.asks(), [], "on the page");
    d.act(Act::Refresh);
    assert_eq!(d.asks(), [], "Y");
    let v = news(&d);
    assert_eq!(v.main.heading, "The release check is off");
    assert_eq!(
        texts(&v.main.buttons),
        ["TURN THE CHECK ON", "OPEN RELEASES PAGE"]
    );
    assert_eq!(
        (v.side.heading.as_str(), v.side.buttons.row_count()),
        ("Off", 0)
    );
    // On again, it looks at once, when that is saved.
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::SetUpdateCheck(true)]);
    let next = d.state.update_check_saved(true, Ok(()));
    assert_eq!(next, [Effect::CheckReleases]);
    // Before Setup nothing is asked either.
    let mut f = facts();
    f.set_up = false;
    let mut d = Desk::new(f, Input::Pad);
    assert!(!d.asks().contains(&Effect::CheckReleases));
}

#[test]
fn the_check_is_made_once_at_the_start() {
    let mut d = Desk::new(facts(), Input::Pad);
    assert_eq!(d.asks(), [Effect::CheckReleases]);
    d.page(Screen::News);
    assert_eq!(d.asks(), [], "it is under way");
    assert_eq!(news(&d).main.heading, "Looking for new releases...");
    d.state
        .releases_checked(Ok(releases(true, true)), last(false));
    d.page(Screen::Home);
    let note = d.state.facts().release.clone().expect("Home's note");
    assert_eq!(
        (note.version.as_str(), note.date.as_str()),
        ("99.5.0", "15 Dec 2026")
    );
    d.page(Screen::News);
    // No request: only whether a game runs here.
    assert_eq!(d.asks(), [Effect::LookAtUpdate]);
    // The facts are read again after a game; the note stays.
    d.state.set_facts(facts());
    assert!(d.state.facts().release.is_some());
}

#[test]
fn offline_says_could_not_check() {
    let mut d = page_state("news-offline", Input::Pad);
    d.asks();
    let v = news(&d);
    assert_eq!(v.main.heading, "Could not check for new releases");
    assert!(v.main.tag.starts_with("NO ANSWER AT ") && v.main.tag_amber);
    assert_eq!(v.main.notes, page_states::OFFLINE);
    assert_eq!(texts(&v.main.buttons), ["TRY AGAIN", "OPEN RELEASES PAGE"]);
    assert!(pair(&v.side.pairs, "LAST TRY").contains("no answer"));
    assert!(pair(&v.side.pairs, "LAST ANSWER").contains("was the newest"));
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::CheckReleases]);
    d.acts(&[Act::Activate, Act::Refresh]);
    assert!(!d.asks().contains(&Effect::CheckReleases), "one at a time");
}

#[test]
fn the_release_page_opens_when_a_release_is_shown() {
    let page = |name: &str| {
        let mut d = page_state(name, Input::Pad);
        d.asks();
        let label = texts(&news(&d).main.buttons)[0].clone();
        d.act(Act::Activate);
        match &d.asks()[..] {
            [Effect::OpenPage(url)] => (label, url.clone()),
            e => panic!("{e:?}"),
        }
    };
    let (label, url) = page("news-newer");
    assert_eq!(label, "OPEN RELEASE PAGE");
    assert!(url.ends_with("/releases/tag/v99.5.0"), "{url}");
    let (label, url) = page("news-uptodate");
    assert_eq!(label, "OPEN RELEASE PAGE");
    assert!(url.contains("/releases/tag/v"), "{url}");
    let (label, url) = page("news-uptodate-unknown");
    assert_eq!(label, "OPEN RELEASES PAGE");
    assert!(url.ends_with("/releases"), "{url}");
    // An answer that names another place opens the project's own page.
    let mut d = page_state("news-newer", Input::Pad);
    let mut other = releases(true, true);
    other.newer.as_mut().unwrap().url = "https://example.org/x".into();
    d.state.releases_checked(Ok(other), last(false));
    d.asks();
    d.act(Act::Activate);
    let [Effect::OpenPage(url)] = &d.asks()[..] else {
        panic!("nothing opens");
    };
    assert!(url.starts_with("https://github.com/"), "{url}");
}

#[test]
fn the_notes_are_plain_text() {
    let v = news(&page_state("news-newer", Input::Pad)).main;
    assert!(v.heading.ends_with("99.5.0"));
    assert_eq!(v.tag, "NEW");
    assert!(
        v.tag_text.contains("Released 15 Dec 2026."),
        "{}",
        v.tag_text
    );
    assert!(v.notes.starts_with("Faster loading:\n- Maps start"));
    let v = news(&page_state("news-uptodate", Input::Pad)).main;
    assert_eq!(v.tag, "NEWEST BUILD");
    assert_eq!(v.heading, concat!("Open-R63 ", env!("CARGO_PKG_VERSION")));
}

#[test]
fn turning_the_check_off_ends_the_note_and_the_page_says_so() {
    let mut d = page_state("news-newer", Input::Pad);
    d.asks();
    d.acts(&[Act::Right, Act::Activate]);
    assert_eq!(d.asks(), [Effect::SetUpdateCheck(false)]);
    assert_eq!(d.state.update_check_saved(false, Ok(())), []);
    assert!(d.state.facts().release.is_none());
    assert_eq!(news(&d).main.heading, "The release check is off");
    // From Settings it is the same check, and it asks nothing there.
    d.page(Screen::Settings);
    d.asks();
    open_page(&mut d, "Launcher");
    assert_eq!(
        pair(&settings(&d).about.pairs, "LAST CHECKED"),
        "Not checked (off)"
    );
    d.click(Area::More, 0);
    assert_eq!(d.asks(), [Effect::SetUpdateCheck(true)]);
    assert_eq!(d.state.update_check_saved(true, Ok(())), []);
    assert!(settings(&d).rows.row_data(0).unwrap().on);
}

#[test]
fn update_now_is_the_first_button_and_nothing_is_installed_without_it() {
    let mut d = page_state("news-newer", Input::Pad);
    d.asks();
    d.page(Screen::Home);
    d.page(Screen::News);
    assert_eq!(d.asks(), [Effect::LookAtUpdate], "a game may run now");
    d.state.update_looked(Ok(()));
    let v = news(&d);
    let both = ["UPDATE NOW", "OPEN RELEASE PAGE"];
    assert_eq!(
        (texts(&v.main.buttons), v.main.primary),
        (both.map(String::from).to_vec(), 0)
    );
    assert!(
        v.help.contains("Your saves and settings stay"),
        "{}",
        v.help
    );
    assert_eq!(d.asks(), []);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::Update("v99.5.0".into())]);
    // The keyboard and the mouse do the same.
    let mut d = page_state("news-update", Input::Keys);
    d.asks();
    d.act(
        act_of_key(
            &SharedString::from(slint::platform::Key::Return),
            false,
            false,
            false,
        )
        .unwrap(),
    );
    assert_eq!(d.asks(), [Effect::Update("v99.5.0".into())]);
    let mut d = page_state("news-update", Input::Mouse);
    d.asks();
    d.click(Area::Preview, 0);
    assert_eq!(d.asks(), [Effect::Update("v99.5.0".into())]);
    let mut d = page_state("news-update", Input::Mouse);
    d.asks();
    d.click(Area::Preview, 1);
    assert!(matches!(&d.asks()[..], [Effect::OpenPage(_)]));
}

#[test]
fn a_launcher_that_cannot_update_itself_says_why_and_offers_the_page() {
    let mut d = page_state("news-update-cannot", Input::Pad);
    d.asks();
    let v = news(&d).main;
    assert!(v.foot.contains(page_states::IN_USE), "{}", v.foot);
    assert_eq!(texts(&v.buttons), ["OPEN RELEASE PAGE"]);
    // A release that nobody signed is only shown.
    let mut old = releases(true, true);
    old.newer.as_mut().unwrap().has_list = false;
    let mut e = page_state("news-newer", Input::Pad);
    e.state.releases_checked(Ok(old), last(false));
    e.state.update_looked(Ok(()));
    let v = news(&e).main;
    assert!(v.foot.contains("no signed list"), "{}", v.foot);
    assert_eq!(texts(&v.buttons), ["OPEN RELEASE PAGE"]);
    // When the page opens again, it looks again.
    d.page(Screen::Home);
    d.page(Screen::News);
    assert_eq!(d.asks(), [Effect::LookAtUpdate]);
    d.state.update_looked(Ok(()));
    assert_eq!(texts(&news(&d).main.buttons)[0], "UPDATE NOW");
    // The answer does not move the brackets to another button.
    let mut d = page_state("news-newer", Input::Pad);
    d.asks();
    d.acts(&[Act::Right, Act::Left]);
    d.state.update_looked(Ok(()));
    d.act(Act::Activate);
    assert!(matches!(&d.asks()[..], [Effect::OpenPage(_)]));
}

#[test]
fn an_update_shows_how_far_it_is_and_can_be_stopped() {
    let mut d = page_state("news-update-downloads", Input::Pad);
    d.asks();
    let v = news(&d);
    assert!(v.main.bar > 0.3 && v.main.bar < 0.4, "{}", v.main.bar);
    assert!(
        v.main.status.contains("61 MB of 148 MB"),
        "{}",
        v.main.status
    );
    assert_eq!(texts(&v.main.buttons), ["CANCEL"]);
    // The game and the Mods page have to wait, and no other check is made.
    d.act(Act::Refresh);
    assert_eq!(d.asks(), []);
    d.page(Screen::Home);
    d.act(Act::Activate);
    assert!(d.asks().iter().all(|e| !matches!(e, Effect::Play(_))));
    d.page(Screen::News);
    assert_eq!(d.asks(), []);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::StopUpdate]);
    let v = news(&d).main;
    assert_eq!(
        (v.status.as_str(), v.off.row_data(0)),
        ("Stopping...", Some(true))
    );
    d.act(Act::Activate);
    assert_eq!(d.asks(), [], "once");
    d.state.update_failed(Failure::Stopped);
    let v = news(&d).main;
    assert_eq!((texts(&v.buttons)[0].as_str(), v.bar), ("UPDATE NOW", -1.0));
}

#[test]
fn the_window_stays_while_files_are_swapped() {
    for step in [Step::Swap, Step::Restart] {
        let mut d = page_state("news-update-downloads", Input::Pad);
        d.asks();
        d.state.update_step(step);
        d.act(Act::Activate);
        assert_eq!(d.asks(), [], "too late to stop");
        assert!(!d.state.may_close());
        assert_eq!(news(&d).main.off.row_data(0), Some(true));
    }
    let mut d = page_state("news-update-downloads", Input::Pad);
    assert!(d.state.may_close(), "a download only stops");
}

/// QUIT on Home, B on a pad there, Ctrl+Q, and a question that was open before the swap began.
#[test]
fn no_way_out_ends_the_launcher_in_the_middle_of_a_swap() {
    type Way = (&'static str, fn(&mut Desk));
    let swaps = |d: &mut Desk| {
        d.state.update_step(Step::Swap);
        d.asks();
    };
    let ways: [Way; 3] = [
        ("QUIT", |d| d.click(Area::Quit, 0)),
        ("B", |d| d.act(Act::Back)),
        ("Ctrl+Q", |d| d.act(Act::AskQuit)),
    ];
    for (what, way) in ways {
        let mut d = page_state("news-update-downloads", Input::Pad);
        d.page(Screen::Home);
        way(&mut d);
        assert!(
            d.state.dialog_view().open,
            "{what}: a download does not hold it"
        );
        // The question is open, and the swap begins.
        swaps(&mut d);
        d.click(Area::Dialog, 0);
        assert_eq!(d.asks(), [], "{what}");
        assert!(!d.state.dialog_view().open);
        assert!(d.state.help().head.contains("has to stay open"), "{what}");
        way(&mut d);
        assert!(!d.state.dialog_view().open, "{what}");
        assert_eq!(d.asks(), [], "{what}");
        d.state.update_failed(Failure::Kept("made up".into()));
        way(&mut d);
        d.click(Area::Dialog, 0);
        assert_eq!(d.asks(), [Effect::Quit], "{what}: it is over");
    }
}

/// A Cancel that comes after the swap began is not one, and it is no try to quit.
#[test]
fn a_late_cancel_is_forgotten() {
    for step in [Step::Swap, Step::Restart] {
        let mut d = page_state("news-update-downloads", Input::Pad);
        d.act(Act::Activate);
        assert_eq!(news(&d).main.status, "Stopping...");
        d.state.update_step(step);
        let now = news(&d).main;
        assert_ne!(now.status, "Stopping...", "{step:?}");
        // The window can hear of an earlier step after that one.
        for late in [
            Step::Download { done: 1, total: 2 },
            Step::Unpack,
            Step::Check,
        ] {
            d.state.update_step(late);
            assert_eq!(news(&d).main.status, now.status, "{step:?}, {late:?}");
            assert!(!d.state.may_close(), "{step:?}, {late:?}");
        }
        let mut d = page_state("news-update-downloads", Input::Pad);
        d.act(Act::Activate);
        d.state.update_step(step);
        d.page(Screen::Home);
        assert!(!d.state.help().head.contains("has to stay open"));
    }
}

/// The pages say why the launcher stays, as long as it has to and only when the player tried to quit.
#[test]
fn each_page_says_why_the_launcher_stays() {
    let said = |d: &Desk| {
        let (mods, settings) = (d.state.mods_view(), d.state.settings_view());
        let (home, news) = (d.state.help().head, news(d));
        // One column shows only what is `said`.
        let all = [
            home,
            mods.help,
            mods.said,
            settings.help,
            settings.said,
            news.help,
            news.said,
        ];
        all.map(|t| t.contains("has to stay open"))
    };
    for screen in [Screen::Home, Screen::News, Screen::Mods, Screen::Settings] {
        let mut d = page_state("news-update-failed", Input::Pad);
        // An old note on Home, of an update that failed.
        d.act(Act::Activate);
        d.page(Screen::Home);
        d.state.update_failed(Failure::Kept("made up".into()));
        assert_eq!(d.state.help().head, "The update did not work.");
        d.page(Screen::News);
        d.act(Act::Activate);
        d.page(screen);
        d.state.update_step(Step::Swap);
        assert_eq!(d.state.help().head, "Updating Open-R63...", "{screen:?}");
        assert_eq!(said(&d), [false; 7], "{screen:?}");
        d.act(Act::AskQuit);
        assert!(!d.state.dialog_view().open);
        assert_eq!(said(&d), [true; 7], "{screen:?}");
        d.state.update_failed(Failure::Kept("made up".into()));
        assert_eq!(said(&d), [false; 7], "{screen:?}");
    }
}

#[test]
fn an_update_that_failed_says_what_works() {
    let mut d = page_state("news-update-failed", Input::Pad);
    d.asks();
    let v = news(&d).main;
    assert_eq!(v.heading, "The update did not work");
    assert!(v.tag_text.contains("is still here and works"));
    assert!(v.notes.contains("security software blocked"));
    assert_eq!(texts(&v.buttons), ["TRY AGAIN", "OPEN RELEASE PAGE"]);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::Update("v99.5.0".into())]);
    // Files are missing: no second try, only what helps.
    let v = news(&page_state("news-update-halfway", Input::Pad)).main;
    assert_eq!(texts(&v.buttons), ["OPEN RELEASES PAGE"]);
    assert!(v.notes.contains("start it again") && v.notes.contains("releases page"));
}

/// With files of two versions no game starts, and Home says why. What only needs a hand does not stop it.
#[test]
fn no_game_starts_from_a_folder_that_is_not_whole() {
    let why = "rs3 could not be put back: Permission denied";
    let at_start = |b: Before| {
        let mut d = page_state("news-uptodate", Input::Pad);
        d.state.set_before(Some(b));
        d
    };
    let mut now = page_state("news-update-downloads", Input::Pad);
    now.state.update_failed(Failure::NotBack(why.into()));
    for mut d in [now, at_start(Before::NotBack(why.into()))] {
        d.page(Screen::Home);
        d.asks();
        assert!(d.state.home().waits, "PLAY is off");
        let help = d.state.help();
        assert!(help.head.contains("not whole") && help.text.contains(why));
        assert!(help.amber);
        d.act(Act::Activate);
        assert_eq!(d.asks(), []);
        assert!(!d.state.dialog_view().open);
    }
    let mut d = at_start(Before::ByHand(page_states::BY_HAND.into()));
    d.page(Screen::Home);
    d.asks();
    assert!(!d.state.home().waits);
    d.act(Act::Activate);
    assert!(matches!(d.asks()[..], [Effect::Play(_)]));
}

/// Whatever becomes of the release check, the page says that files are missing, and also why an update failed.
#[test]
fn a_failure_is_shown_before_anything_of_the_check() {
    for state in ["news-update-halfway", "news-back-halfway"] {
        let mut d = page_state(state, Input::Pad);
        d.asks();
        let says = |d: &Desk| {
            let v = news(d);
            assert_eq!(v.main.tag, "NOT WHOLE", "{state}");
            assert_eq!(texts(&v.main.buttons), ["OPEN RELEASES PAGE"], "{state}");
            assert!(v.help.contains("releases page"));
            assert!(hints(d).iter().all(|h| h != "Check now"));
        };
        says(&d);
        d.act(Act::Refresh);
        assert_eq!(d.asks(), []);
        d.state
            .releases_checked(Ok(releases(false, true)), last(false));
        says(&d);
        d.state.releases_checked(Err("offline".into()), last(true));
        says(&d);
        d.state.update_check_saved(false, Ok(()));
        says(&d);
        d.page(Screen::Home);
        d.page(Screen::News);
        says(&d);
        d.act(Act::Activate);
        assert!(matches!(&d.asks()[..], [Effect::OpenPage(url)] if url.ends_with("/releases")));
    }
    // What a start found: the reason and the steps stand on the page itself.
    let whys = [
        (
            Before::ByHand(page_states::BY_HAND.into()),
            "BY HAND",
            page_states::BY_HAND,
        ),
        (
            Before::NotBack("rs3 is missing.".into()),
            "NOT WHOLE",
            "rs3 is missing.",
        ),
    ];
    for (before, tag, why) in whys {
        let mut d = page_state("news-by-hand", Input::Pad);
        d.state.set_before(Some(before));
        d.asks();
        for off in [false, true] {
            if off {
                d.state.update_check_saved(false, Ok(()));
            }
            let v = news(&d);
            assert_eq!(v.main.tag, tag);
            assert!(v.main.notes.contains(why), "{}", v.main.notes);
            assert_eq!(texts(&v.main.buttons), ["OPEN RELEASES PAGE"]);
            assert!(
                texts(&v.side.buttons)
                    .iter()
                    .all(|b| !b.starts_with("GO BACK"))
            );
        }
        d.act(Act::Refresh);
        assert_eq!(d.asks(), []);
    }
    let mut d = page_state("news-update-failed", Input::Pad);
    d.state.update_check_saved(false, Ok(()));
    d.asks();
    let v = news(&d).main;
    assert_eq!(v.tag, "NOT UPDATED");
    assert!(v.notes.contains("security software blocked"));
    assert_eq!(texts(&v.buttons), ["TRY AGAIN", "OPEN RELEASES PAGE"]);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::Update("v99.5.0".into())]);
}

#[test]
fn an_update_waits_for_other_work() {
    let mut d = page_state("news-update-waits", Input::Pad);
    d.asks();
    let v = news(&d);
    assert_eq!(
        (texts(&v.main.buttons)[0].as_str(), v.main.off.row_data(0)),
        ("UPDATE NOW", Some(true))
    );
    assert!(v.help.contains("has to wait"), "{}", v.help);
    d.act(Act::Activate);
    assert_eq!(d.asks(), []);
}

#[test]
fn home_says_what_an_update_did() {
    let head = |before| {
        let mut d = Desk::new(facts(), Input::Pad);
        d.state.set_before(Some(before));
        let help = d.state.help();
        (help.head.to_string(), help.amber)
    };
    let mine = env!("CARGO_PKG_VERSION");
    let done = head(Before::Updated {
        from: page_states::BEFORE.into(),
    });
    assert_eq!(done, (format!("Open-R63 is updated to {mine}."), false));
    let undone = head(Before::Undone {
        to: "99.5.0".into(),
    });
    assert_eq!(undone, ("The update to 99.5.0 was undone.".into(), false));
    assert!(head(Before::NotBack("rs3 is missing.".into())).1);
    let by_hand = head(Before::ByHand(page_states::BY_HAND.into()));
    assert!(by_hand.0.contains("cannot finish") && by_hand.1);
    // The same two after going back.
    let went = head(Before::Updated {
        from: "99.5.0".into(),
    });
    assert_eq!(went, (format!("Open-R63 is back at {mine}."), false));
    let undone = head(Before::Undone {
        to: page_states::BEFORE.into(),
    });
    let what = format!("Going back to {} did not work.", page_states::BEFORE);
    assert_eq!(undone, (what, false));
}

#[test]
fn the_version_before_is_a_press_away_by_pad_keys_and_mouse() {
    let before = page_states::BEFORE;
    let button = format!("GO BACK TO {before}");
    let mut d = page_state("news-back", Input::Pad);
    d.asks();
    let v = news(&d);
    assert_eq!(texts(&v.side.buttons), [&*button, "TURN THE CHECK OFF"]);
    assert_eq!(texts(&v.main.buttons), ["OPEN RELEASE PAGE"]);
    // Down the side and up again, and back to the main panel.
    d.act(Act::Right);
    assert_eq!(d.focus(), (Area::Preview, 1));
    let v = news(&d);
    assert!(v.help.contains(before) && v.help.contains("nothing is downloaded"));
    d.act(Act::Down);
    assert_eq!(d.focus(), (Area::Preview, 2));
    d.act(Act::Right);
    assert_eq!(d.focus(), (Area::Preview, 2));
    d.act(Act::Up);
    d.act(Act::Up);
    assert_eq!(d.focus(), (Area::Preview, 1));
    d.act(Act::Left);
    assert_eq!(d.focus(), (Area::Preview, 0));
    d.acts(&[Act::Right, Act::Down, Act::Down]);
    assert_eq!(d.focus(), (Area::Quit, 0));
    d.acts(&[Act::NextArea, Act::NextArea]);
    assert_eq!(d.focus(), (Area::Preview, 1));
    assert_eq!(d.asks(), []);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::GoBack(before.into())]);
    let mut d = page_state("news-back", Input::Mouse);
    d.asks();
    d.click(Area::Preview, 1);
    assert_eq!(d.asks(), [Effect::GoBack(before.into())]);
    // Tab goes from any button of the side to the next area.
    let mut d = page_state("news-back", Input::Keys);
    d.acts(&[Act::NextArea, Act::Down, Act::NextArea]);
    assert_eq!(d.focus(), (Area::Quit, 0));
    d.acts(&[Act::PrevArea, Act::Down, Act::PrevArea]);
    assert_eq!(d.focus(), (Area::Preview, 0));
    // Without the check too, and without an answer.
    let mut d = page_state("news-back-off", Input::Keys);
    assert_eq!(texts(&news(&d).side.buttons), [&*button]);
    d.asks();
    d.acts(&[Act::NextArea, Act::Activate]);
    assert_eq!(d.asks(), [Effect::GoBack(before.into())]);
    let mut d = page_state("news-offline", Input::Pad);
    d.state.set_previous(page_states::previous(before));
    assert_eq!(texts(&news(&d).side.buttons)[0], button);
}

#[test]
fn going_back_shows_how_far_it_is_and_what_went_wrong() {
    let before = page_states::BEFORE;
    let mut d = page_state("news-back-runs", Input::Pad);
    d.asks();
    let v = news(&d);
    assert_eq!(v.main.heading, format!("Going back to Open-R63 {before}"));
    assert!(v.main.text.contains("READ ME.txt") && v.main.bar > 0.9);
    assert_eq!(texts(&v.main.buttons), ["CANCEL"]);
    assert_eq!(texts(&v.side.buttons), [""; 0]);
    assert!(!d.state.may_close());
    assert!(d.state.waits_for().is_some(), "the game waits");
    // It did not work: this version is here, and there is a second try.
    let mut d = page_state("news-back-failed", Input::Pad);
    d.asks();
    let v = news(&d);
    assert_eq!(v.main.tag, "NOT CHANGED");
    assert!(v.main.notes.contains("did not open its window"));
    assert_eq!(texts(&v.main.buttons), ["TRY AGAIN", "OPEN RELEASES PAGE"]);
    assert_eq!(texts(&v.side.buttons), ["TURN THE CHECK OFF"]);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::GoBack(before.into())]);
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::StopUpdate]);
    d.state.update_failed(Failure::Stopped);
    assert_eq!(texts(&news(&d).side.buttons).len(), 2);
    // A stop of the second try does not lose the update either.
    let mut d = page_state("news-update", Input::Pad);
    d.state.set_previous(page_states::previous(before));
    d.click(Area::Preview, 2);
    d.state.update_failed(Failure::Kept("made up".into()));
    d.act(Act::Activate);
    let next = d.state.update_failed(Failure::Stopped);
    assert_eq!(next, [Effect::LookAtUpdate]);
    d.state.update_looked(Ok(()));
    assert_eq!(texts(&news(&d).main.buttons)[0], "UPDATE NOW");
    assert_eq!(d.focus(), (Area::Preview, 0));
    // The page forgets it when it opens again.
    let mut d = page_state("news-back-failed", Input::Pad);
    d.page(Screen::Home);
    d.page(Screen::News);
    assert_eq!(texts(&news(&d).main.buttons), ["OPEN RELEASE PAGE"]);
    // The update is offered as before when the player stopped the way back.
    let mut d = page_state("news-update", Input::Pad);
    d.state.set_previous(page_states::previous(before));
    d.click(Area::Preview, 2);
    d.asks();
    assert_eq!(
        d.state.update_failed(Failure::Stopped),
        [Effect::LookAtUpdate]
    );
    d.state.update_looked(Ok(()));
    assert_eq!(texts(&news(&d).main.buttons)[0], "UPDATE NOW");
    // Only one thing at a time.
    d.state.set_tidying(true);
    assert_eq!(news(&d).side.off.row_data(0), Some(true));
    d.click(Area::Preview, 2);
    assert_eq!(d.asks(), []);
}

#[test]
fn a_version_that_the_player_left_is_not_offered_by_itself() {
    let newest = page_states::NEWEST;
    let mut d = page_state("news-went-back", Input::Pad);
    assert!(d.state.facts().release.is_none(), "Home says nothing of it");
    let v = news(&d);
    assert_eq!(v.main.tag, "NOT IN USE");
    assert_eq!(
        texts(&v.main.buttons),
        ["OPEN RELEASE PAGE", "UPDATE NOW"],
        "it can be chosen"
    );
    assert_eq!(v.main.primary, -1);
    assert_eq!(texts(&v.side.buttons)[0], format!("USE {newest} AGAIN"));
    // The line below says what the button with the focus does.
    assert!(v.help.contains("release page"), "{}", v.help);
    d.act(Act::Right);
    let help = news(&d).help;
    assert!(help.starts_with(&format!("Downloads {newest}")), "{help}");
    d.asks();
    d.click(Area::Preview, 2);
    assert_eq!(d.asks(), [Effect::GoBack(newest.into())]);
    d.state.update_failed(Failure::Stopped);
    d.state.update_looked(Ok(()));
    d.click(Area::Preview, 1);
    assert_eq!(d.asks(), [Effect::Update(format!("v{newest}"))]);
    // Once the player asked for it, trying again is the first choice.
    d.state.update_failed(Failure::Kept("made up".into()));
    let v = news(&d);
    assert_eq!(texts(&v.main.buttons), ["TRY AGAIN", "OPEN RELEASE PAGE"]);
    assert!(v.main.primary == 0 && v.help.starts_with("Tries the update"));
    // One that is newer than that is offered as always, in whatever order the launcher learns of the two.
    for known_first in [true, false] {
        let mut d = Desk::new(facts(), Input::Pad);
        let left = page_states::previous("99.4.0");
        let left = rs3_launch::update::previous::Previous {
            left: left.kept.clone(),
            ..left
        };
        if known_first {
            d.state.set_previous(left.clone());
        }
        d.state
            .releases_checked(Ok(releases(true, true)), last(false));
        d.state.set_previous(left);
        assert_eq!(d.state.facts().release.as_ref().unwrap().version, newest);
        d.state.set_previous(page_states::previous(newest));
        assert!(d.state.facts().release.is_none());
    }
}

/// After going back, this version finds files that a newer one wrote. It starts, and leaves them as they are.
#[test]
fn settings_of_a_later_version_do_not_keep_the_launcher_from_starting() {
    use rs3_launch::keys::view;
    use rs3_launch::modprofile::ModProfile;
    use rs3_launch::setup::releases::LastCheck;
    use rs3_launch::setup::state::SetupState;

    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    std::fs::create_dir(&game).unwrap();
    let mut setup = SetupState::new(game);
    setup.vanilla_ready = true;
    setup.save(dir.path()).unwrap();
    let names = [
        "setup.json",
        "settings.toml",
        "keys.json",
        "last-run.json",
        "release-check.json",
        "mod-profiles/later.json",
    ];
    // More in each file; another kind of value in each; another form altogether.
    let with_more = [
        std::fs::read_to_string(SetupState::path(dir.path()))
            .unwrap()
            .replacen('{', r#"{"a later field":{"x":[1]},"#, 1),
        "a_later_setting = \"x\"\nfov = 100\n[later]\nx = 1\n".into(),
        r#"{"version":2,"all":{},"later":[1]}"#.into(),
        r#"{"exec":"a later way","later":1}"#.into(),
        r#"{"tried":1,"failed":false,"answered":1,"newest":"9.0.0","later":[]}"#.into(),
        r#"{"name":"later","layers":[],"features":[],"later":{}}"#.into(),
    ];
    let other_kinds = [
        r#"{"game_dir":["a","b"],"update_check":"sometimes"}"#,
        "fov = [1, 2]\nexec = 7\nsquad_orders = \"later\"\n",
        r#"{"version":1,"all":7,"vanilla":"x","window":[]}"#,
        r#"{"exec":{"way":1}}"#,
        r#"{"tried":"today","newest":7}"#,
        r#"{"name":7,"layers":"later"}"#,
    ]
    .map(String::from);
    let other_form = ["\u{1}later"; 6].map(String::from);
    for (what, texts) in [with_more, other_kinds, other_form].iter().enumerate() {
        let data = dir.path().join(format!("data {what}"));
        std::fs::create_dir_all(data.join("mod-profiles")).unwrap();
        for (name, text) in names.iter().zip(texts) {
            std::fs::write(data.join(name), text).unwrap();
        }
        // What the launcher reads when it starts, and each page of it.
        let mut state = rs3_launcher::state::State::new(Facts::quick(&data));
        assert_eq!(state.facts().set_up, what == 0, "{what}");
        state.set_facts(Facts::load(&data));
        let last = LastCheck::load(&data);
        assert_eq!(last.newest, if what == 0 { "9.0.0" } else { "" });
        state.keys_read(view::all(&data, None, true));
        let _ = ModProfile::load(&data, "later");
        state.releases_checked(Ok(releases(true, true)), last);
        state.begin();
        for tab in 0..4 {
            state.act(Act::Tab(tab), Input::Keys);
            state.help();
            state.news_view();
            state.settings_view();
            state.mods_view();
        }
        for (name, text) in names.iter().zip(texts) {
            let now = std::fs::read_to_string(data.join(name)).unwrap();
            assert_eq!(&now, text, "{name} is as it was");
        }
    }
}

/// Every page is left with the same keys, by pad and by keyboard.
#[test]
fn escape_and_the_tabs_work_on_every_page() {
    for page in [Screen::Mods, Screen::Settings, Screen::News] {
        let mut d = on_page(page, Input::Keys);
        let esc = act_of_key(
            &SharedString::from(slint::platform::Key::Escape),
            false,
            false,
            false,
        );
        d.act(esc.expect("Esc"));
        assert_eq!(d.state.screen, Screen::Home, "{page:?}");
        let mut d = on_page(page, Input::Pad);
        d.act(Act::NextTab);
        assert_ne!(d.state.screen, page);
        d.act(Act::PrevTab);
        assert_eq!(d.state.screen, page);
        d.click(Area::Quit, 0);
        assert_eq!(d.state.screen, Screen::Home);
    }
}

/// "No plans" is only for a profile with nothing of the player's.
#[test]
fn a_list_says_what_a_profile_without_plans_has() {
    let mut f = page_states::facts();
    let has = [(2, true, 5), (0, true, 5), (0, false, 5), (0, false, 0)];
    for (p, (campaigns, key_binds, files)) in f.profiles[1..].iter_mut().zip(has) {
        (p.plans, p.campaigns, p.key_binds) = (0, campaigns, key_binds);
        p.saves.files = files;
    }
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    let rows = d.state.mods_view().rows;
    let tags: Vec<String> = rows.iter().map(|r| r.tag.to_string()).collect();
    assert_eq!(tags[..4], ["2 saves", "Key binds", "Settings", "No plans"]);
}
