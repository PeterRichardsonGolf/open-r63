//! Every state of Setup by name, from made-up answers: no disk, no window. The numbers are the
//! ones of the design's pictures.

#![allow(dead_code)] // Each test file uses a part of it.

use std::path::PathBuf;
use std::time::Duration;

use rs3_launch::modimport::Renamed;
use rs3_launch::setup::check::{CheckError, FolderReport};
use rs3_launch::setup::copy::CopyReport;
use rs3_launch::setup::run::{Amount, Have, PlannedProfile, Preview, SetupError, SetupReport};
use rs3_launcher::facts::{Facts, Profile, VANILLA};
use rs3_launcher::folder_pick::{Folder, Listing};
use rs3_launcher::setup_flow::{Copied, Did, Do, Found, Job};
use rs3_launcher::state::{Act, Effect, Input, State};

/// Every state and dialog of Setup.
pub const SETUP: [&str; 41] = [
    "setup-finding",
    "setup-find",
    "setup-find-none",
    "setup-find-one",
    "setup-folders",
    "setup-folders-game",
    "setup-folders-denied",
    "setup-folders-drives",
    "setup-system-window",
    "setup-checking",
    "setup-wrong-version",
    "setup-not-the-game",
    "setup-files-missing",
    "setup-unreadable",
    "setup-no-data-folder",
    "setup-modded",
    "setup-changed-files",
    "setup-short-space",
    "setup-short-space-fixed",
    "setup-refresh",
    "setup-refresh-only",
    "setup-copying",
    "setup-stop",
    "setup-stop-quit",
    "setup-stopping",
    "setup-copy-error",
    "setup-copy-error-files",
    "setup-copy-full",
    "setup-made",
    "setup-made-files",
    "setup-checking-again",
    "setup-clean-again",
    "setup-still-changed",
    "setup-pack",
    "setup-pack-short",
    "setup-pack-copying",
    "setup-pack-error",
    "setup-done",
    "setup-done-vanilla-only",
    "setup-done-renamed",
    "setup-done-old-saves",
];

const GAME: &str = "/data/player/Steam/steamapps/common/Rainbow Six 3 Gold";
const SECOND: &str = "/run/media/player/Games/SteamLibrary/steamapps/common/Rainbow Six 3 Gold";
const DATA: &str = "/data/player/open-r63";
const PACK: &str = "/data/player/Games/Rainbow Six 3 Community Edition";
const MB: u64 = 1_000_000;

/// A state and the number that Setup's next answer needs.
pub struct Desk {
    pub state: State,
    turn: u64,
    pub asked: Vec<Job>,
    from: Input,
}

impl Desk {
    fn new(facts: Facts, from: Input) -> Self {
        let mut state = State::new(facts);
        state.input = from;
        let mut d = Self {
            state,
            turn: 0,
            asked: Vec::new(),
            from,
        };
        let begun = d.state.begin();
        d.hear(begun);
        d
    }

    fn hear(&mut self, effects: Vec<Effect>) {
        for e in effects {
            if let Effect::Setup(turn, job) = e {
                self.turn = turn;
                self.asked.push(job);
            }
        }
    }

    pub fn did(&mut self, did: Did) {
        let next = self.state.setup_did(self.turn, did);
        self.hear(next);
    }

    pub fn act(&mut self, act: Act) {
        let next = self.state.act(act, self.from);
        self.hear(next);
    }

    /// The same, and where the page scrolls to then.
    pub fn scrolls(&mut self, act: Act) -> Option<f32> {
        let next = self.state.act(act, self.from);
        let to = next.iter().find_map(|e| match e {
            Effect::Scroll(to) => Some(*to),
            _ => None,
        });
        self.hear(next);
        to
    }

    /// Presses a button wherever it is.
    pub fn press(&mut self, d: Do) {
        let next = self.state.press_in_setup(d);
        self.hear(next);
    }
}

fn found() -> Vec<Found> {
    let at = |name: &str, dir: &str| Found {
        name: name.into(),
        dir: dir.into(),
    };
    vec![
        at("Steam library on this drive", GAME),
        at("Steam library on Games", SECOND),
    ]
}

fn plan(name: &str, have: Have, files: usize, mb: u64) -> PlannedProfile {
    PlannedProfile {
        name: name.into(),
        title: None,
        have,
        layers: vec![format!("steam-{}", name.to_lowercase())],
        amount: Amount {
            files,
            bytes: mb * MB,
        },
    }
}

const MODS: [(&str, usize, u64); 5] = [
    ("Community Edition", 412, 2400),
    ("Elite Counter-Terror", 38, 61),
    ("Iron Wrath", 230, 1100),
    ("Zombies", 57, 180),
    ("SupplyDrop", 22, 40),
];

fn modded(have: [Have; 5]) -> Preview {
    let changed: Vec<String> = (1..=18)
        .map(|i| format!("Textures/Changed_{i:02}.utx"))
        .collect();
    let all = MODS.iter().zip(have);
    let bytes = 3994 * MB;
    let some = have.contains(&Have::Nothing);
    Preview {
        folder: FolderReport {
            changed,
            added: (0..12).map(|i| format!("Mods/Added{i}.mod")).collect(),
            mods: MODS.iter().map(|m| m.0.to_string()).collect(),
            unused_natives: (0..7).map(|i| format!("System/Add-on{i}.dll")).collect(),
            ..FolderReport::default()
        },
        profiles: all.map(|((n, f, mb), h)| plan(n, h, *f, *mb)).collect(),
        shared: Amount {
            files: 64,
            bytes: 210 * MB,
        },
        saves: Amount {
            files: 41,
            bytes: 3 * MB,
        },
        to_copy: if some {
            Amount { files: 864, bytes }
        } else {
            Amount::default()
        },
        refresh: Amount {
            files: 57,
            bytes: 180 * MB,
        },
        free: Some(212_000 * MB),
        ..Preview::default()
    }
}

fn clean() -> Preview {
    Preview {
        free: Some(212_000 * MB),
        vanilla_ready: true,
        ..Preview::default()
    }
}

fn pack() -> Preview {
    let mut p = clean();
    p.profiles = vec![
        plan("overhaul", Have::Same, 96, 300),
        plan("ironwrath", Have::Same, 22, 40),
        plan("zombies", Have::Other, 61, 190),
        plan("merc2", Have::Nothing, 140, 420),
        plan("modu", Have::Nothing, 18, 25),
        plan("ironwrath2", Have::Nothing, 33, 70),
        plan("athenasword", Have::Nothing, 210, 800),
    ];
    p.to_copy = Amount {
        files: 401,
        bytes: 1315 * MB,
    };
    p.pack_binds = true;
    p
}

fn facts(profiles: &[&str], set_up: bool) -> Facts {
    let profile = |n: &&str| Profile {
        name: n.to_string(),
        plans: 31,
        key_binds: true,
        ..Profile::default()
    };
    Facts {
        set_up,
        data: DATA.into(),
        can_move_data: profiles.is_empty(),
        game_dir: if set_up { GAME.into() } else { PathBuf::new() },
        profiles: profiles.iter().map(profile).collect(),
        vanilla_ready: set_up,
        ..Facts::default()
    }
}

fn progress(layer: &str, files: usize, done: u64) -> Did {
    Did::Progress(Copied {
        layer: layer.into(),
        files_done: files,
        files: 864,
        bytes_done: done * MB,
        bytes: 3994 * MB,
        elapsed: Duration::from_secs(80),
    })
}

/// The layers of the two first profiles, then the third up to 45%.
fn copy_some(d: &mut Desk) {
    d.did(progress("steam-shared", 0, 0));
    d.did(progress("steam-community edition", 64, 210));
    d.did(progress("steam-elite counter-terror", 476, 2610));
    d.did(progress("steam-iron wrath", 514, 2671));
    d.did(progress("steam-iron wrath", 610, 2671 + 495));
}

fn all_of(set_up: bool) -> Facts {
    let names: Vec<&str> = [VANILLA]
        .into_iter()
        .chain(MODS.iter().map(|m| m.0))
        .collect();
    facts(&names, set_up)
}

/// Setup in the state of that name, for a player with this in hand.
pub fn setup_state(name: &str, from: Input) -> Desk {
    let name = name.strip_prefix("setup-").expect("a state of Setup");
    let mut d = Desk::new(facts(&[], false), from);
    if name == "finding" {
        return d;
    }
    if name.starts_with("find-none") {
        d.did(Did::Found(Vec::new()));
        return d;
    }
    let mut all = found();
    if name == "find-one" {
        all.truncate(1);
    }
    d.did(Did::Found(all));
    d.did(Did::Version(GAME.into(), Ok(())));
    if name.starts_with("find") {
        return d;
    }
    let checked = |d: &mut Desk, look: Result<Preview, CheckError>| {
        if !matches!(d.asked.last(), Some(Job::Check(_))) {
            d.press(Do::UseFolder);
        }
        d.did(Did::Checked {
            look,
            no_data: None,
        });
    };
    let fresh = || modded([Have::Nothing; 5]);
    match name {
        "folders" | "folders-game" | "folders-denied" | "folders-drives" => {
            d.from = Input::Pad;
            d.act(Act::Secondary);
            d.from = from;
            d.state.input = from;
            let names = (1..=2400).map(|i| format!("Folder {i:04}"));
            let dir = PathBuf::from("/data/player/Steam/steamapps/common");
            let folder = |name: String| Folder {
                path: dir.join(&name),
                name,
            };
            let mut l = Listing {
                dir: Some(dir.clone()),
                folders: names.map(folder).collect(),
                ..Listing::default()
            };
            match name {
                "folders-game" => {
                    l.folders.truncate(5);
                    l.is_game = true;
                }
                "folders-denied" => {
                    l.folders.clear();
                    l.error = Some("You are not allowed to open this folder.".into());
                }
                "folders-drives" => {
                    d.did(Did::Listed(l.clone()));
                    d.press(Do::Places);
                    l.dir = None;
                    l.folders.truncate(3);
                    for (f, n) in
                        l.folders
                            .iter_mut()
                            .zip(["Your home folder", "Games", "The whole system"])
                    {
                        f.name = n.into();
                    }
                }
                _ => {}
            }
            d.did(Did::Listed(l));
        }
        "system-window" => {
            d.from = Input::Keys;
            d.act(Act::Secondary);
            d.from = from;
            d.state.input = from;
        }
        "checking" => d.press(Do::UseFolder),
        "wrong-version" => {
            let found = "Core.u was saved by build 380".into();
            checked(&mut d, Err(CheckError::WrongVersion { found }));
        }
        "not-the-game" => checked(&mut d, Err(CheckError::NotAGameFolder)),
        "files-missing" => {
            let files = [
                "Maps/Alpines.rsm",
                "Maps/Bank.rsm",
                "Sounds/a.uax",
                "b",
                "c",
            ];
            let files = files.map(String::from).into();
            checked(&mut d, Err(CheckError::Missing(files)));
        }
        "unreadable" => {
            let why = "System: Input/output error (os error 5)".into();
            checked(&mut d, Err(CheckError::Unreadable(why)));
        }
        "no-data-folder" => {
            d.press(Do::UseFolder);
            d.did(Did::Checked {
                look: Ok(fresh()),
                no_data: Some("Read-only file system (os error 30)".into()),
            });
        }
        "modded" | "changed-files" => {
            checked(&mut d, Ok(fresh()));
            if name == "changed-files" {
                d.press(Do::ShowChanged);
            }
        }
        "short-space" | "short-space-fixed" => {
            let mut p = fresh();
            p.free = Some(2600 * MB);
            checked(&mut d, Ok(p));
            if name == "short-space-fixed" {
                d.press(Do::CheckSpace);
                d.did(Did::Space(Some(212_000 * MB)));
            }
        }
        "refresh" | "refresh-only" => {
            let new = if name == "refresh" {
                Have::Nothing
            } else {
                Have::LeftOut
            };
            let have = [Have::Same, Have::Same, Have::Theirs, Have::Other, new];
            d.state.set_facts(all_of(false));
            checked(&mut d, Ok(modded(have)));
            if name == "refresh" {
                d.press(Do::Make);
            }
        }
        "copying" | "stop" | "stop-quit" | "stopping" | "copy-error" | "copy-error-files"
        | "copy-full" => {
            checked(&mut d, Ok(fresh()));
            d.press(Do::Make);
            copy_some(&mut d);
            let error = |full, unread: usize| SetupError {
                text: "copying failed".into(),
                full,
                layer: Some("steam-iron wrath".into()),
                unread: (0..unread)
                    .map(|i| format!("{GAME}/Textures/Bad{i}.utx").into())
                    .collect(),
                made: vec!["Community Edition".into(), "Elite Counter-Terror".into()],
                ..SetupError::default()
            };
            match name {
                "stop" => d.act(Act::Back),
                "stopping" => {
                    for act in [Act::Back, Act::Left, Act::Activate] {
                        d.act(act);
                    }
                }
                "stop-quit" => assert!(!d.state.may_close()),
                "copy-error" | "copy-error-files" => {
                    d.did(Did::Copied(Err(error(false, 3))));
                    if name == "copy-error-files" {
                        d.press(Do::ShowUnread);
                    }
                }
                "copy-full" => d.did(Did::Copied(Err(error(true, 0)))),
                _ => {}
            }
        }
        "made" | "made-files" | "checking-again" | "clean-again" | "still-changed" => {
            checked(&mut d, Ok(fresh()));
            d.press(Do::Make);
            copy_some(&mut d);
            let mut f = all_of(true);
            f.vanilla_ready = false;
            d.state.set_facts(f);
            d.did(Did::Copied(Ok(SetupReport {
                profiles_made: MODS.iter().map(|m| m.0.into()).collect(),
                copies: CopyReport {
                    skipped_existing: ["overlay/Save/Profiles/user.ini", "overlay/Save/Mine.pln"]
                        .map(|f| PathBuf::from(DATA).join(f))
                        .into(),
                    ..CopyReport::default()
                },
                ..SetupReport::default()
            })));
            if name == "made-files" {
                d.press(Do::ShowLeftFiles);
            } else if name != "made" {
                d.press(Do::CheckAfterVerify);
                let mut p = fresh();
                p.folder.changed.truncate(3);
                if name == "clean-again" {
                    p.folder.changed.clear();
                    p.vanilla_ready = true;
                }
                if name != "checking-again" {
                    d.did(Did::CheckedAgain(Ok(p)));
                }
            }
        }
        "pack" | "pack-short" | "pack-copying" | "pack-error" => {
            let mut p = clean();
            p.packs = vec![PACK.into()];
            checked(&mut d, Ok(p));
            d.state.set_facts(facts(&[VANILLA, "Overhaul"], true));
            d.did(Did::Copied(Ok(SetupReport {
                vanilla_ready: true,
                ..SetupReport::default()
            })));
            let mut p = pack();
            if name == "pack-short" {
                p.free = Some(600 * MB);
            }
            d.did(Did::Pack(Ok(p)));
            if name == "pack-copying" || name == "pack-error" {
                d.press(Do::MakeFromPack);
                let on = |layer: &str, done| {
                    Did::Progress(Copied {
                        layer: layer.into(),
                        files_done: 150,
                        files: 401,
                        bytes_done: done * MB,
                        bytes: 1315 * MB,
                        elapsed: Duration::from_secs(20),
                    })
                };
                d.did(on("steam-merc2", 0));
                d.did(on("steam-randomops", 420));
                d.did(on("steam-pmccommand", 460));
            }
            if name == "pack-error" {
                d.did(Did::Copied(Err(SetupError {
                    layer: Some("steam-pmccommand".into()),
                    unread: vec![format!("{PACK}/Mods/PMC.u").into()],
                    made: vec!["Merc2".into(), "RandomOps".into()],
                    ..SetupError::default()
                })));
            }
        }
        "done" | "done-vanilla-only" | "done-renamed" | "done-old-saves" => {
            let mods = name != "done-vanilla-only";
            checked(&mut d, Ok(clean()));
            d.state.set_facts(if mods {
                all_of(true)
            } else {
                facts(&[VANILLA], true)
            });
            let renamed = ["smart-target", "ect-fix"].map(|from| Renamed {
                from: from.into(),
                to: format!("{from}-2"),
            });
            d.did(Did::Copied(Ok(SetupReport {
                vanilla_ready: true,
                renamed: if name == "done-renamed" {
                    renamed.into()
                } else {
                    Vec::new()
                },
                old_saves: (name == "done-old-saves").then(|| {
                    let kept = (0..9).map(|i| format!("Save/Plan/Mission_Name/my plan {i}.pln").into()).collect();
                    let old = rs3_launch::devenv::OldSaves { kept, ..Default::default() };
                    old.notice(&PathBuf::from(DATA).join(".run/overlay")).unwrap()
                }),
                ..SetupReport::default()
            })));
        }
        _ => panic!("no state {name}"),
    }
    d
}
