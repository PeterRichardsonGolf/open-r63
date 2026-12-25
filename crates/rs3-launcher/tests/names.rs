//! Each page says the names that players know, and each job gets the name of the file.

mod page_states;
mod setup_states;

use rs3_launch::devenv::local_date;
use rs3_launch::launcher::profiles::{Answer, ModHave, Newer, Saves};
use rs3_launch::modimport::{ImportReport, NotMade};
use rs3_launch::setup::run::{Amount, Have, PlannedProfile, Preview, SetupError, SetupReport};
use rs3_launcher::mods::{Did, Job};
use rs3_launcher::setup_flow;
use rs3_launcher::state::{Act, Effect, Input, Screen};
use rs3_launcher::ui;
use rs3_launcher::ui::Area;
use slint::{Model, ModelRc};

use page_states::{Desk, PACK, looked, pack_facts, pack_look, removed};
use setup_states::setup_state;

const CE: &str = "RvS: Community Edition";
/// All but Vanilla, in the order of the list.
const SHOWN: [&str; 8] = [
    "Athena Sword",
    "Iron Wrath",
    "Iron Wrath 2",
    "Mercenaries 2",
    "Unlock Mods",
    CE,
    "Random Ops",
    "Zombies",
];

fn pair(m: &ModelRc<ui::Pair>, key: &str) -> String {
    let found = m.iter().find(|p| p.key == key);
    found.map_or(String::new(), |p| p.value.to_string())
}

fn first_column(v: &ui::SheetView) -> Vec<String> {
    v.rows.iter().map(|r| r.name.to_string()).collect()
}

fn on_mods() -> Desk {
    let mut d = Desk::new(pack_facts(), Input::Pad);
    d.page(Screen::Mods);
    d.asks();
    d
}

#[test]
fn home_says_the_names_that_players_know() {
    let mut d = Desk::new(pack_facts(), Input::Pad);
    let v = d.state.home();
    assert_eq!(v.rows.row_data(0).unwrap().what, "a mod");
    let names: Vec<String> = v.rows.iter().map(|r| r.name.to_string()).collect();
    assert_eq!(
        (&*names[0], &names[1..]),
        ("Vanilla", &SHOWN.map(String::from)[..])
    );
    assert_eq!(v.preview.name, CE);
    assert_eq!(v.preview.author, "by blueq");
    let authors: Vec<String> = v.rows.iter().map(|r| r.author.to_string()).collect();
    assert_eq!(authors.concat(), "by blueq", "of one row");
    let what = "Community Edition base + Supply Drops";
    assert_eq!(pair(&v.preview.pairs, "WHAT IT IS"), what);
    assert_eq!(v.rows.row_data(6).unwrap().what, what);
    d.asks();
    d.act(Act::Activate);
    assert_eq!(d.asks(), [Effect::Play("overhaul".into())]);
}

#[test]
fn the_mods_page_says_them_too() {
    let mut d = on_mods();
    let v = d.state.mods_view();
    let names: Vec<String> = v.rows.iter().map(|r| r.name.to_string()).collect();
    assert_eq!(names, SHOWN);
    d.click(Area::List, 5);
    let v = d.state.mods_view();
    assert_eq!(v.detail.heading, CE);
    assert!(v.detail.text.starts_with("by blueq\n"), "{}", v.detail.text);
    d.click(Area::Preview, 2);
    assert_eq!(
        d.state.dialog_view().title,
        "REMOVE RVS: COMMUNITY EDITION?"
    );
    d.answer("REMOVE");
    let name = "overhaul".to_string();
    let keep_plans = true;
    assert_eq!(d.jobs(), [Job::Remove { name, keep_plans }]);
    d.did(Did::Removed(Ok(Vec::new())));
    let said = format!("{CE} is in Removed profiles for 30 days.");
    assert_eq!(d.state.mods_view().said, said);
}

#[test]
fn removed_profiles_have_their_names() {
    let mut f = pack_facts();
    f.removed = removed(&["merc2", "overhaul"]);
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    d.click(Area::List, 8);
    let mut rows = first_column(&d.state.mods_view().detail);
    rows.sort();
    assert_eq!(rows, ["Mercenaries 2", CE]);
    let at = d.state.facts().removed.iter();
    let at = at.clone().position(|r| r.name == "merc2").unwrap();
    d.click(Area::Table, at);
    assert!(d.state.mods_view().help.contains("puts Mercenaries 2 back"));
    d.click(Area::Preview, 1);
    assert_eq!(d.state.dialog_view().title, "DELETE MERCENARIES 2 NOW?");
    d.act(Act::Back);
    d.asks();
    d.click(Area::Preview, 0);
    assert_eq!(d.jobs().len(), 1);
    d.did(Did::Restored(Ok("merc2 (restored)".into())));
    let v = d.state.mods_view();
    assert_eq!(v.said, "Mercenaries 2 (restored) is back, with its saves.");
}

/// The box starts with the shown name, and what the player types is the name of the file.
#[test]
fn a_rename_starts_with_the_shown_name() {
    let mut d = on_mods();
    d.click(Area::List, 5);
    d.act(Act::Secondary);
    let v = d.state.entry_view();
    assert_eq!(
        (v.text.as_str(), v.problem.as_str(), v.can_save),
        (CE, "", true)
    );
    // As it is, that is no new name, though no file can have it.
    d.act(Act::Done);
    assert!(!d.state.entry_view().open);
    assert_eq!(d.asks(), []);

    d.act(Act::Secondary);
    for (text, problem) in [
        ("RvS: Mine", "The character : cannot be in a name."),
        ("merc2", "Mercenaries 2 already uses that name."),
        ("mercenaries 2", "Mercenaries 2 already uses that name."),
        ("overhaul", ""),
        ("Mine", ""),
    ] {
        d.state.typed(text);
        assert_eq!(d.state.entry_view().problem, problem, "{text}");
    }
    d.act(Act::Done);
    let (from, to) = ("overhaul".to_string(), "Mine".to_string());
    assert_eq!(d.jobs(), [Job::Rename { from, to }]);
    d.did(Did::Renamed(Ok("Mine".into())));
    let v = d.state.mods_view();
    assert_eq!(
        (&*v.detail.heading, &*v.said),
        ("Mine", "The profile is called Mine now.")
    );
    assert!(!v.detail.text.contains("blueq"));
}

/// Also when it is the name that the import gives to a mod.
#[test]
fn a_typed_name_is_shown_as_it_is() {
    let mut d = on_mods();
    d.click(Area::List, 5);
    d.act(Act::Secondary);
    d.state.typed("overhaul");
    d.act(Act::Done);
    assert_eq!(d.jobs().len(), 1);
    d.did(Did::Renamed(Ok("overhaul".into())));
    assert_eq!(d.state.mods_view().detail.heading, "overhaul");
}

#[test]
fn two_profiles_with_one_name_can_be_told_apart() {
    let mut f = pack_facts();
    f.profiles[7].name = "Iron Wrath".into();
    f.profiles[7].own_title = None;
    let d = Desk::new(f, Input::Pad);
    let names: Vec<String> = d
        .state
        .home()
        .rows
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert_eq!(
        (&*names[2], &*names[7]),
        ("Iron Wrath (ironwrath)", "Iron Wrath")
    );
}

#[test]
fn the_import_says_the_names() {
    let mut d = on_mods();
    looked(&mut d, pack_look(), 212_000);
    d.asks();
    let v = d.state.mods_view().detail;
    assert_eq!(
        first_column(&v),
        ["Mercenaries 2", "Random Ops", CE, "Zombies"]
    );
    d.act(Act::Activate);
    let v = d.state.dialog_view();
    assert_eq!(v.title, "RVS: COMMUNITY EDITION HAS OTHER FILES");
    assert_eq!(
        v.text,
        format!("You have {CE} already, and the files of this pack are not the same as yours.")
    );
    let both = pair(&v.pairs, "KEEP BOTH");
    assert!(
        both.starts_with(&format!("Makes \"{CE} (pack)\"")),
        "{both}"
    );
    d.answer("KEEP BOTH");
    let answer = Answer {
        newer: Newer::KeepBoth,
        name: Some("overhaul (pack)".into()),
    };
    let answers = vec![("overhaul".to_string(), answer)];
    let pack = PACK.into();
    assert_eq!(d.jobs(), [Job::Import { pack, answers }]);
    let rows = first_column(&d.state.mods_view().detail);
    assert_eq!(rows[2], format!("{CE} (pack)"));
    for (layer, name) in [
        ("merc2", "Mercenaries 2"),
        ("randomops", "Random Ops"),
        ("supplydrop (pack)", "RvS: Community Edition (pack)"),
        ("ce-base", "Community Edition base"),
    ] {
        d.did(page_states::on(layer, 10));
        let status = d.state.mods_view().detail.status;
        assert!(status.starts_with(&format!("Copying {name}: ")), "{status}");
    }
    let made = ["merc2", "randomops", "overhaul (pack)"].map(String::from);
    let mut stopped = on_mods();
    looked(&mut stopped, pack_look(), 212_000);
    stopped.act(Act::Activate);
    stopped.answer("SKIP");
    stopped.did(Did::Imported(Err(SetupError {
        layer: Some("merc2".into()),
        made: made[1..2].into(),
        ..SetupError::default()
    })));
    let v = stopped.state.mods_view().detail;
    let finished = pair(&v.pairs, "FINISHED");
    assert_eq!(finished, "Random Ops. The rest was not made.");
    assert_eq!(pair(&v.pairs, "STOPPED AT"), "Mercenaries 2");

    d.did(Did::Imported(Ok(ImportReport {
        profiles: made.into(),
        kept_profiles: vec!["zombies".into()],
        not_made: [("modu", None), ("night", Some("Night Patrol"))]
            .map(|(name, title)| NotMade {
                name: name.into(),
                title: title.map(String::from),
                why: "The name is taken.".into(),
            })
            .into(),
        ..ImportReport::default()
    })));
    let v = d.state.mods_view().detail;
    let new = format!("Mercenaries 2, Random Ops and {CE} (pack)");
    assert_eq!(pair(&v.pairs, "NEW"), new);
    assert_eq!(pair(&v.pairs, "AS THEY WERE"), "Zombies");
    assert_eq!(
        pair(&v.pairs, "NOT MADE"),
        "Unlock Mods: The name is taken.\nNight Patrol: The name is taken."
    );
}

/// The player has the mod under a name of their own.
#[test]
fn the_import_names_the_players_own_profile() {
    let mut d = on_mods();
    let mut l = pack_look();
    l.mods[0].have = ModHave::Same("ironwrath2".into());
    looked(&mut d, l, 212_000);
    let v = d.state.mods_view().detail;
    let cells = v.rows.row_data(0).unwrap().cells;
    assert_eq!(cells.iter().last().unwrap(), "you have it: Iron Wrath 2");
}

fn planned(name: &str, have: Have) -> PlannedProfile {
    PlannedProfile {
        name: name.into(),
        title: (name == "randomops").then(|| "Random Ops".into()),
        have,
        layers: vec![format!("steam-{name}")],
        amount: Amount {
            files: 5,
            bytes: 5_000_000,
        },
    }
}

#[test]
fn setups_lists_say_the_names() {
    let mut d = setup_state("setup-checking", Input::Pad);
    d.did(setup_flow::Did::Checked {
        look: Ok(Preview {
            profiles: vec![
                planned("overhaul", Have::Other),
                planned("randomops", Have::Nothing),
                planned("modded", Have::Nothing),
            ],
            to_copy: Amount {
                files: 10,
                bytes: 10_000_000,
            },
            free: Some(1 << 40),
            ..Preview::default()
        }),
        no_data: None,
    });
    let rows = |d: &setup_states::Desk| -> Vec<String> {
        let rows = d.state.setup().view().table.rows;
        rows.iter().map(|r| r.name.to_string()).collect()
    };
    assert_eq!(rows(&d)[..3], [CE, "Random Ops", "Modded game"]);
    d.press(setup_flow::Do::Make);
    let text = d.state.dialog_view().text;
    assert!(
        text.starts_with(&format!("You have {CE} already")),
        "{text}"
    );
    d.press(setup_flow::Do::MakeNew);
    d.did(setup_flow::Did::Progress(setup_flow::Copied {
        layer: "steam-modded".into(),
        files: 10,
        bytes: 10_000_000,
        ..Default::default()
    }));
    let tasks = d.state.setup().view().tasks;
    assert!(
        tasks
            .iter()
            .any(|t| t.text.starts_with("Copying Modded game"))
    );
    d.did(setup_flow::Did::Copied(Err(SetupError {
        layer: Some("steam-modded".into()),
        made: vec!["randomops".into()],
        full: true,
        ..SetupError::default()
    })));
    let text = d.state.setup().view().box_text;
    assert!(text.contains("Copy stopped at Modded game"), "{text}");
    assert!(text.contains("Random Ops is copied and kept"), "{text}");

    let mut d = setup_state("setup-pack", Input::Pad);
    let names = rows(&d);
    assert_eq!(names[..4], [CE, "Iron Wrath", "Zombies", "Mercenaries 2"]);
    d.state.set_facts(pack_facts());
    let mut d = setup_state("setup-done", Input::Pad);
    d.state.set_facts(pack_facts());
    let mods = pair(&d.state.setup().view().pairs, "MOD PROFILES");
    assert_eq!(mods, SHOWN.join(", "));
}

/// Two mods with one title, removed on the same day, with as much in them.
#[test]
fn nothing_is_deleted_under_a_name_that_another_one_has() {
    let mut f = pack_facts();
    f.removed = removed(&["alpha", "beta", "zombies", "zombies"]);
    f.removed[0].saves = Saves {
        campaigns: 2,
        key_binds: true,
        other: 9,
        ..Saves::default()
    };
    for r in &mut f.removed {
        if r.name != "zombies" {
            r.title = Some("Patrol".into());
        }
    }
    let mut d = Desk::new(f, Input::Pad);
    d.page(Screen::Mods);
    d.click(Area::List, 8);
    let rows = first_column(&d.state.mods_view().detail);
    let mut seen = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(rows.iter().filter(|r| *r == row).count(), 1, "{rows:?}");
        d.click(Area::Table, i);
        let help = d.state.mods_view().help;
        assert!(help.contains(&format!("puts {row} back")), "{help}");
        d.click(Area::Preview, 1);
        let v = d.state.dialog_view();
        assert_eq!(v.title, format!("DELETE {} NOW?", row.to_uppercase()));
        // The title has one line only, so what is below it says which one it is.
        let r = &d.state.facts().removed[i];
        assert_eq!(pair(&v.pairs, "PROFILE"), *row);
        assert_eq!(pair(&v.pairs, "FILE NAME"), r.name);
        assert_eq!(pair(&v.pairs, "REMOVED"), local_date(r.when));
        let plans = if i == 0 {
            "2 campaign saves, your key binds and other files of yours"
        } else {
            "3 plans"
        };
        assert_eq!(pair(&v.pairs, "SAVES"), plans);
        seen.push(row.clone());
        d.act(Act::Back);
    }
    seen.sort();
    let want = [
        "Patrol (alpha)",
        "Patrol (beta)",
        "Zombies #1",
        "Zombies #2",
    ];
    assert_eq!(seen, want);
    d.asks();
    d.click(Area::Table, 0);
    d.click(Area::Preview, 1);
    d.answer("DELETE NOW");
    assert_eq!(d.jobs().len(), 1);
    d.did(Did::Deleted(Ok(())));
    let said = d.state.mods_view().said;
    assert_eq!(said, format!("{} is deleted.", rows[0]));
}

#[test]
fn the_mods_of_a_pack_can_be_told_apart() {
    let mut d = on_mods();
    let mut l = pack_look();
    for i in [0, 1] {
        l.mods[i].title = Some("Patrol".into());
    }
    looked(&mut d, l, 212_000);
    let rows = first_column(&d.state.mods_view().detail);
    assert_eq!(rows[..2], ["Patrol (merc2)", "Patrol (randomops)"]);
}

#[test]
fn setups_mods_can_be_told_apart() {
    let mut d = setup_state("setup-checking", Input::Pad);
    let all = [
        ("alpha", Have::Other),
        ("beta", Have::Other),
        ("gamma", Have::Nothing),
    ];
    let profiles = all.map(|(name, have)| PlannedProfile {
        title: Some("Patrol".into()),
        ..planned(name, have)
    });
    let amount = Amount {
        files: 5,
        bytes: 5_000_000,
    };
    d.did(setup_flow::Did::Checked {
        look: Ok(Preview {
            profiles: profiles.into(),
            to_copy: amount,
            refresh: amount,
            free: Some(1 << 40),
            ..Preview::default()
        }),
        no_data: None,
    });
    let rows = d.state.setup().view().table.rows;
    let rows: Vec<String> = rows.iter().take(3).map(|r| r.name.to_string()).collect();
    assert_eq!(rows, ["Patrol (alpha)", "Patrol (beta)", "Patrol (gamma)"]);
    d.press(setup_flow::Do::Make);
    let text = d.state.dialog_view().text;
    assert!(text.contains("Patrol (alpha) and Patrol (beta)"), "{text}");
    d.press(setup_flow::Do::MakeNew);
    d.did(setup_flow::Did::Copied(Err(SetupError {
        layer: Some("steam-gamma".into()),
        full: true,
        ..SetupError::default()
    })));
    let text = d.state.setup().view().box_text;
    assert!(text.contains("Copy stopped at Patrol (gamma)"), "{text}");
}

/// The words after a finished copy, for mods that the player renamed or removed before.
#[test]
fn setup_says_the_names_of_what_it_left_out() {
    let mut d = setup_state("setup-checking", Input::Pad);
    d.did(setup_flow::Did::Checked {
        look: Ok(Preview {
            profiles: vec![
                planned("merc2", Have::Nothing),
                planned("randomops", Have::LeftOut),
            ],
            to_copy: Amount {
                files: 5,
                bytes: 5_000_000,
            },
            free: Some(1 << 40),
            ..Preview::default()
        }),
        no_data: None,
    });
    d.press(setup_flow::Do::Make);
    d.did(setup_flow::Did::Copied(Ok(SetupReport {
        profiles_made: vec!["merc2".into()],
        left_out: vec!["randomops".into(), "overhaul".into()],
        ..SetupReport::default()
    })));
    let extra: Vec<String> = d
        .state
        .setup()
        .view()
        .extra
        .iter()
        .map(|t| t.to_string())
        .collect();
    let want = format!("Not made again, as you renamed or removed them: Random Ops, {CE}.");
    assert!(extra.contains(&want), "{extra:?}");
}

/// The shown name typed again is a name that the player chose.
#[test]
fn the_shown_name_typed_again_renames_the_profile() {
    let mut d = on_mods();
    d.click(Area::List, 1);
    d.act(Act::Secondary);
    d.act(Act::Done);
    assert_eq!(d.asks(), [], "not touched");
    d.act(Act::Secondary);
    d.state.typed("");
    d.state.typed("Iron Wrath");
    assert_eq!(d.state.entry_view().problem, "");
    d.act(Act::Done);
    let (from, to) = ("ironwrath".to_string(), "Iron Wrath".to_string());
    assert_eq!(d.jobs(), [Job::Rename { from, to }]);
    // No file can have that one, so it is still no new name.
    let mut d = on_mods();
    d.click(Area::List, 5);
    d.act(Act::Secondary);
    d.state.typed("");
    d.state.typed(CE);
    d.act(Act::Done);
    assert!(!d.state.entry_view().open);
    assert_eq!(d.asks(), []);
}

/// A name of ours can be longer than one that the player may type.
#[test]
fn a_long_name_is_not_cut_while_it_is_changed() {
    let long = "The mod with a name of exactly forty let";
    assert_eq!(long.len(), 40);
    let mut f = pack_facts();
    f.profiles[7].name = "randomops (pack)".into();
    f.profiles[7].own_title = Some(format!("{long} (pack)"));
    let mut d = Desk::new(f, Input::Keys);
    d.page(Screen::Mods);
    d.click(Area::List, 6);
    d.act(Act::Secondary);
    let v = d.state.entry_view();
    assert_eq!(
        (v.text.to_string(), v.can_save),
        (format!("{long} (pack)"), true)
    );
    let typed = format!("{long} (pack");
    assert_eq!(d.state.typed(&typed), typed);
    let v = d.state.entry_view();
    assert_eq!(v.problem, "The name is too long: 46 of 40 characters.");
    assert!(!v.can_save);
    d.state.typed(long);
    assert_eq!(d.state.entry_view().problem, "");
}
