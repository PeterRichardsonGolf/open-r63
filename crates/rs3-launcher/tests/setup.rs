//! Setup from an empty data folder to its end, on made-up game folders: the screens' own logic with
//! its real work behind it, but no window.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use rs3_launch::devenv::{choose_data_dir_from, chosen_data_dir};
use rs3_launch::setup::check::CheckError;
use rs3_launch::setup::run::SetupError;
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::stocklist::StockList;
use rs3_launcher::facts::Facts;
use rs3_launcher::folder_pick::Picked;
use rs3_launcher::setup_flow::{Did, Job, NoFolder, Stage};
use rs3_launcher::setup_work::{Worker, use_data};
use rs3_launcher::state::{Act, Effect, Input, Screen, State};
use rs3_launcher::ui;
use slint::Model;
use x86_jit::pe_id::build_412;

mod setup_states;
#[allow(dead_code)]
#[path = "../../rs3-launch/src/test_fs.rs"]
mod test_fs;
use setup_states::{SETUP, setup_state};

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// The first bytes of a package that this build saved.
fn package(guid: u8, build: u32, len: usize) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(0x9E2A_83C1u32.to_le_bytes());
    b.extend(118u16.to_le_bytes());
    b.extend(14u16.to_le_bytes());
    for v in [0u32, 2, 100, 5, 100, 0, 100] {
        b.extend(v.to_le_bytes());
    }
    b.extend([guid; 16]);
    for v in [1u32, 5, 2, build] {
        b.extend(v.to_le_bytes());
    }
    b.resize(len, 0);
    b
}

/// The first bytes of the game's `Core.dll`.
fn core_dll() -> Vec<u8> {
    let id = build_412("Core.dll").unwrap();
    let mut b = vec![0u8; 0x400];
    b[0..2].copy_from_slice(b"MZ");
    b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    b[0x80..0x84].copy_from_slice(b"PE\0\0");
    b[0x88..0x8c].copy_from_slice(&id.time_date_stamp.to_le_bytes());
    b[0x98..0x9a].copy_from_slice(&0x10bu16.to_le_bytes());
    b[0x98 + 56..0x98 + 60].copy_from_slice(&id.size_of_image.to_le_bytes());
    b
}

const STOCK_MAP: &str = "Maps/Peaks.rsm";

/// What is done while a job goes on: it sees each answer after the screens did.
type During = Box<dyn FnMut(&mut State, &Worker, &Did)>;

/// A player at a computer with Steam and the game.
struct Player {
    _dir: tempfile::TempDir,
    root: PathBuf,
    game: PathBuf,
    worker: Worker,
    state: State,
    from: Input,
    /// The free space that the drive says it has.
    free: Option<u64>,
    during: Option<During>,
    /// What left Setup: Steam, a folder, the end of the program.
    outside: Vec<String>,
    /// What the system's window for folders answers.
    system: Option<Picked>,
    /// The player's settings folder.
    config: PathBuf,
}

impl Player {
    fn new(from: Input) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // Windows puts this before the path, and the launcher's list does not.
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let steam = root.join("Steam");
        let game = steam.join("steamapps/common/Rainbow Six 3 Gold");
        for (path, bytes) in [
            ("System/Core.u", package(1, 412, 300)),
            ("System/Engine.u", package(2, 412, 400)),
            ("System/Core.dll", core_dll()),
            ("System/Default.ini", b"[Engine.Engine]\r\n".to_vec()),
            (STOCK_MAP, package(3, 277, 500)),
            ("Mods/RavenShield.mod", b"[Engine.R6Mod]\r\n".to_vec()),
        ] {
            put(&game, path, &bytes);
        }
        let stock = StockList::parse(&StockList::generate(&game).unwrap()).unwrap();
        put(
            &steam,
            "steamapps/appmanifest_19830.acf",
            b"\"AppState\" { \"installdir\" \"Rainbow Six 3 Gold\" }",
        );
        put(&game, "Save/Profiles/user.ini", b"theirs");
        put(&game, "Save/Plan/Peaks/Mission/Mine.pln", b"plan");
        // The usual one: see `env`.
        let data = root.join("rs3");
        let worker = Worker {
            data: data.clone(),
            stock: Arc::new(stock),
            roots: vec![steam],
            stop: Arc::default(),
        };
        let state = State::new(Facts::default());
        let mut new = Self {
            config: root.join("config"),
            _dir: dir,
            root,
            game,
            worker,
            state,
            from,
            free: None,
            during: None,
            outside: Vec::new(),
            system: None,
        };
        new.state = State::new(Facts::quick_in(new.data(), new.env()));
        new.state.input = from;
        new
    }

    fn add_mod(&self, name: &str, body: &str) {
        let keyword = format!("m_szKeyword={name}\n");
        put(&self.game, &format!("Mods/{name}.mod"), keyword.as_bytes());
        let file = format!("Mods/{name}/System/{name}.u");
        put(&self.game, &file, body.as_bytes());
    }

    fn change_stock(&self) {
        put(&self.game, STOCK_MAP, &package(9, 277, 700));
    }

    /// Steam's Verify.
    fn verify(&self) {
        put(&self.game, STOCK_MAP, &package(3, 277, 500));
    }

    fn data(&self) -> &Path {
        &self.worker.data
    }

    /// Starts the launcher.
    fn start(&mut self) {
        self.state = State::new(Facts::quick_in(self.data(), self.env()));
        self.state.input = self.from;
        let begun = self.state.begin();
        self.do_all(begun);
    }

    /// What the window does with the effects, one after the other.
    fn do_all(&mut self, effects: Vec<Effect>) {
        let mut todo = std::collections::VecDeque::from(effects);
        while let Some(e) = todo.pop_front() {
            let (turn, job) = match e {
                Effect::Setup(turn, job) => (turn, job),
                e => {
                    self.outside.push(format!("{e:?}"));
                    continue;
                }
            };
            match job {
                Job::Open(dir) => self.outside.push(format!("Open {}", dir.display())),
                Job::StopCopy => self.worker.stop.store(true, Relaxed),
                Job::AskSystem { .. } => {
                    if let Some(p) = self.system.take() {
                        todo.extend(self.state.setup_did(turn, Did::Picked(p)));
                    }
                }
                Job::UseData(dir) => {
                    let used = use_data(&dir, |d| choose_data_dir_from(d, self.env()))
                        .map(|(data, _)| data);
                    if let Ok(data) = &used {
                        self.worker.data.clone_from(data);
                        self.state.set_facts(Facts::load_in(data, self.env()));
                    }
                    todo.extend(self.state.setup_did(turn, Did::Data(used)));
                }
                job => {
                    let mut worker = self.worker.clone();
                    if matches!(job, Job::Copy { .. }) {
                        worker.stop = Arc::new(AtomicBool::new(false));
                        self.worker.stop = worker.stop.clone();
                    }
                    let env = self.env();
                    let (state, during) = (&mut self.state, &mut self.during);
                    worker.work(job, |mut did| {
                        if let (Did::Checked { look: Ok(l), .. }, Some(free)) =
                            (&mut did, self.free)
                        {
                            l.free = Some(free);
                        }
                        if let Did::Space(free) = &mut did {
                            *free = self.free.or(*free);
                        }
                        if matches!(did, Did::Copied(_) | Did::CheckedAgain(_)) {
                            state.set_facts(Facts::load_in(&worker.data, &env));
                        }
                        todo.extend(state.setup_did(turn, did.clone()));
                        if let Some(f) = during {
                            f(state, &worker, &did);
                        }
                    });
                }
            }
        }
    }

    fn act(&mut self, act: Act) {
        let effects = self.state.act(act, self.from);
        self.do_all(effects);
    }

    /// The environment of a player whose usual data folder is the one that the test began with.
    fn env(&self) -> impl Fn(&str) -> Option<OsString> + use<> {
        let (home, config) = (self.root.clone(), self.config.clone());
        move |k: &str| match k {
            "XDG_DATA_HOME" => Some(home.clone().into()),
            "XDG_CONFIG_HOME" => Some(config.clone().into()),
            _ => None,
        }
    }

    /// Picks a folder: in the system's window, or with a pad in the launcher's own list.
    fn pick(&mut self, dir: &Path) {
        self.system = Some(Picked::Folder(dir.into()));
        self.act(Act::Activate);
        if self.from == Input::Pad {
            self.system = None;
            go_to(self, dir);
            self.act(Act::Secondary);
        }
    }

    fn view(&self) -> ui::SetupView {
        self.state.setup().view()
    }

    fn stage(&self) -> Stage {
        assert_eq!(self.state.screen, Screen::Setup);
        self.state.setup().stage()
    }

    fn dialog(&self) -> String {
        self.state.dialog_view().title.into()
    }

    /// Goes to a button with the arrows alone, and presses it with A or Enter.
    fn press(&mut self, label: &str) {
        for act in [Act::Up, Act::Down] {
            for _ in 0..12 {
                if focused(&self.state) == label {
                    return self.act(Act::Activate);
                }
                self.act(act);
            }
        }
        panic!("{label} is not among {:?}", labels(&self.state));
    }
}

/// The buttons that can be pressed, in Setup or in its dialog.
fn labels(s: &State) -> Vec<String> {
    let d = s.dialog_view();
    if d.open {
        return d.buttons.iter().map(String::from).collect();
    }
    all_buttons(&s.setup().view())
        .into_iter()
        .filter(|b| b.1)
        .map(|b| b.0)
        .collect()
}

fn all_buttons(v: &ui::SetupView) -> Vec<(String, bool)> {
    let mut groups = vec![v.foot.clone(), v.boxed.clone(), v.under_table.clone()];
    groups.extend(v.tasks.iter().map(|t| t.buttons));
    groups.retain(|g| g.labels.row_count() > 0);
    groups.sort_by_key(|g| g.first);
    let of = |g: ui::ButtonGroup| -> Vec<(String, bool)> {
        let on = g.off.iter().map(|off| !off);
        g.labels.iter().map(String::from).zip(on).collect()
    };
    groups.into_iter().flat_map(of).collect()
}

/// The words on what has the focus.
fn focused(s: &State) -> String {
    let (f, d, v) = (s.focus(), s.dialog_view(), s.setup().view());
    let i = f.index as usize;
    match f.area {
        ui::Area::Dialog => d.buttons.iter().nth(i).unwrap().into(),
        ui::Area::Preview => all_buttons(&v)[i].0.clone(),
        ui::Area::Quit => v.back.into(),
        ui::Area::Add => "the page".into(),
        _ => {
            let row = v.rows.iter().find(|r| r.selected);
            row.map_or(String::new(), |r| r.name.into())
        }
    }
}

fn both(test: impl Fn(Player)) {
    for from in [Input::Pad, Input::Keys] {
        test(Player::new(from));
    }
}

#[test]
fn a_stock_game_is_found_checked_and_done() {
    both(|mut p| {
        p.start();
        assert_eq!(p.stage(), Stage::Find);
        let v = p.view();
        assert_eq!(v.lead, "Found Raven Shield in Steam");
        let row = v.rows.row_data(0).unwrap();
        assert_eq!(
            (row.right.as_str(), row.tick),
            ("Raven Shield 1.60 (build 412)", true)
        );
        assert_eq!(labels(&p.state), ["USE THIS FOLDER", "PICK ANOTHER FOLDER"]);
        assert_eq!(v.back, "QUIT");
        let before = tree(&p.game);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
        assert_eq!(labels(&p.state), ["OPEN FOLDER", "GO TO PROFILES"]);
        assert_eq!(focused(&p.state), "GO TO PROFILES");
        let v = p.view();
        assert_eq!((v.back.as_str(), v.done), ("", true));
        let notes: Vec<_> = v
            .steps
            .iter()
            .map(|s| (s.tick, s.note.to_string()))
            .collect();
        let not = |s: &str| (false, s.to_string());
        let yes = (true, String::new());
        assert_eq!(
            notes,
            [
                yes.clone(),
                yes.clone(),
                not("not needed"),
                not("not needed"),
                not("skipped"),
                yes
            ]
        );
        // B does nothing here.
        p.act(Act::Back);
        assert_eq!(p.stage(), Stage::Done);
        p.act(Act::Activate);
        assert_eq!(p.state.screen, Screen::Home);
        assert!(p.state.facts().set_up && p.state.facts().vanilla_ready);
        assert_eq!(p.state.facts().profiles[0].plans, 1, "the saves are there");
        assert_eq!(tree(&p.game), before, "the game folder was only read");
        // The next start is Home.
        p.start();
        assert_eq!(p.state.screen, Screen::Home);
    });
}

#[test]
fn the_game_folder_that_setup_knows_is_found_once() {
    both(|mut p| {
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
        // With a new mod in it Setup goes on from the folder, and B leads to the list.
        p.add_mod("Zombies", "zombies");
        p.act(Act::Activate);
        assert_eq!(p.state.screen, Screen::Home);
        p.state.set_facts(Facts::load_in(p.data(), p.env()));
        assert!(p.state.facts().folder_changed);
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Ready);
        p.act(Act::Back);
        assert_eq!(p.stage(), Stage::Find);
        let found: Vec<_> = p.view().rows.iter().map(|r| r.name).collect();
        assert_eq!(found.len(), 1, "{found:?}");
    });
}

/// Every file under `root` with what is in it.
fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let (mut out, mut todo) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.path() {
                p if p.is_dir() => todo.push(p),
                p => out.push((p.clone(), std::fs::read(&p).unwrap())),
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_modded_game_goes_through_every_step() {
    both(|mut p| {
        p.add_mod("Merc", "merc");
        p.add_mod("Zombies", "zombies");
        p.change_stock();
        put(&p.game, "System/addon.dll", b"MZ");
        let before = tree(&p.game);
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Ready);
        let v = p.view();
        assert_eq!(v.title, "MODS FOUND IN YOUR GAME FOLDER");
        assert_eq!(focused(&p.state), "MAKE MOD PROFILES");
        assert_eq!(
            labels(&p.state),
            ["SHOW THE CHANGED FILE", "MAKE MOD PROFILES"]
        );
        let check = ("CHECK AGAIN".to_string(), false);
        assert!(all_buttons(&v).contains(&check), "it is there, but grey");
        let names: Vec<_> = v.table.rows.iter().map(|r| r.name.to_string()).collect();
        assert_eq!(
            names,
            [
                "merc",
                "Zombies",
                "Shared by all profiles",
                "Saves and key binds",
                "Total"
            ]
        );
        // The changed files.
        p.press("SHOW THE CHANGED FILE");
        assert_eq!(p.dialog(), "1 STOCK FILE CHANGED BY MODS");
        let lines = p.state.dialog_view().lines;
        assert_eq!(lines.iter().collect::<Vec<_>>(), [STOCK_MAP]);
        p.act(Act::Back);
        assert_eq!(
            (p.stage(), focused(&p.state)),
            (Stage::Ready, "SHOW THE CHANGED FILE".into())
        );
        // The copy.
        p.during = Some(Box::new(|s, _, did| {
            if let Did::Progress(c) = did {
                assert_eq!(s.setup().stage(), Stage::Copying);
                assert_eq!(focused(s), "CANCEL COPY");
                assert!(c.bytes_done <= c.bytes && c.files_done <= c.files);
                assert!(s.setup().is_copying());
            }
        }));
        p.press("MAKE MOD PROFILES");
        assert_eq!(p.stage(), Stage::Made);
        assert_eq!(focused(&p.state), "OPEN IN STEAM");
        let all = [
            "OPEN FOLDER",
            "OPEN IN STEAM",
            "CHECK AGAIN",
            "PLAY MOD PROFILES NOW",
        ];
        assert_eq!(labels(&p.state)[1..], all);
        assert!(p.view().table.rows.iter().take(4).all(|r| r.tick));
        assert_eq!(tree(&p.game), before, "the game folder was only read");
        p.act(Act::Activate);
        assert_eq!(p.outside.pop().unwrap(), "OpenSteam");
        // Verify did not run yet.
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::StillChanged);
        let all = ["OPEN IN STEAM", "CHECK AGAIN", "PLAY MOD PROFILES NOW"];
        assert_eq!(labels(&p.state), all);
        assert!(
            p.view()
                .box_text
                .starts_with("1 stock file is still changed.")
        );
        p.act(Act::Back);
        assert_eq!(p.stage(), Stage::Made);
        p.verify();
        p.press("CHECK AGAIN");
        assert_eq!(p.stage(), Stage::Clean);
        assert_eq!(labels(&p.state), ["NEXT"]);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
        p.act(Act::Activate);
        assert!(p.state.facts().vanilla_ready);
        assert_eq!(p.state.facts().profiles.len(), 3);
    });
}

#[test]
fn the_mod_profiles_can_be_played_before_verify() {
    both(|mut p| {
        p.add_mod("Zombies", "zombies");
        p.change_stock();
        p.start();
        p.act(Act::Activate);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Made);
        p.act(Act::Secondary);
        assert_eq!(p.state.screen, Screen::Home);
        let home = p.state.home();
        let row = home.rows.row_data(home.selected as usize).unwrap();
        assert_eq!(row.name, "Zombies");
        p.act(Act::Activate);
        assert_eq!(p.outside, ["Play(\"zombies\")"]);
    });
}

#[test]
fn a_folder_that_is_not_the_game_says_what_is_wrong() {
    type Break = Box<dyn Fn(&Path)>;
    let gone = |f: &'static str| move |g: &Path| std::fs::remove_file(g.join(f)).unwrap();
    let old = |g: &Path| put(g, "System/Core.u", &package(1, 380, 300));
    let cases: Vec<(Break, &str, &str)> = vec![
        (
            Box::new(old),
            "not 1.60",
            "This is another version; Open-R63 needs 1.60 (build 412).",
        ),
        (
            Box::new(gone(STOCK_MAP)),
            "files missing",
            "A game file is missing.",
        ),
        (
            Box::new(gone("System/Core.u")),
            "not the game",
            "This folder is not a Rainbow Six 3 install.",
        ),
    ];
    for (breaks, step, lead) in cases {
        both(|mut p| {
            breaks(&p.game);
            p.start();
            assert!(p.view().rows.row_data(0).unwrap().warn, "{step}");
            p.act(Act::Activate);
            assert_eq!(p.stage(), Stage::Wrong, "{step}");
            let v = p.view();
            assert_eq!(
                (
                    v.lead.as_str(),
                    v.steps.row_data(1).unwrap().warning.as_str()
                ),
                (lead, step)
            );
            assert_eq!(labels(&p.state), ["PICK ANOTHER FOLDER", "CHECK AGAIN"]);
            assert_eq!(focused(&p.state), "PICK ANOTHER FOLDER");
            assert!(!p.data().exists(), "nothing was written");
            // Steam brought it up to date.
            put(&p.game, "System/Core.u", &package(1, 412, 300));
            put(&p.game, STOCK_MAP, &package(3, 277, 500));
            p.act(Act::Refresh);
            assert_eq!(p.stage(), Stage::Done, "{step}");
        });
    }
}

#[test]
fn without_steam_the_folder_is_picked_from_the_list() {
    both(|mut p| {
        p.worker.roots.clear();
        p.start();
        assert_eq!(p.stage(), Stage::Find);
        assert_eq!(labels(&p.state), ["PICK THE FOLDER", "CHECK AGAIN"]);
        // A keyboard gets the system's window first; there is none here.
        p.system = Some(Picked::NoWindow);
        p.act(Act::Activate);
        assert!(matches!(p.stage(), Stage::Folders(_)));
        assert!(!p.state.dialog_view().open);
        // From the drives down to the game, with the arrows alone.
        let game = p.game.clone();
        go_to(&mut p, &game);
        assert_eq!(p.view().box_text, "This folder holds System and Maps.");
        p.act(Act::Secondary);
        assert_eq!(p.stage(), Stage::Done);
        assert_eq!(p.state.facts().game_dir, p.game);
    });
}

#[test]
fn the_systems_window_for_folders() {
    let mut p = Player::new(Input::Keys);
    p.start();
    // It is open, and the launcher says so.
    p.act(Act::Secondary);
    assert_eq!(p.dialog(), "PICK THE FOLDER");
    assert_eq!(labels(&p.state), ["PICK FROM A LIST", "CANCEL"]);
    p.act(Act::Back);
    assert_eq!(
        (p.stage(), p.state.dialog_view().open),
        (Stage::Find, false)
    );
    // A list all the same.
    p.act(Act::Secondary);
    p.press("PICK FROM A LIST");
    assert!(matches!(p.stage(), Stage::Folders(_)));
    p.act(Act::Back);
    assert_eq!(p.stage(), Stage::Find);
    // Closed.
    p.system = Some(Picked::Cancelled);
    p.act(Act::Secondary);
    assert_eq!(
        (p.stage(), p.state.dialog_view().open),
        (Stage::Find, false)
    );
    assert!(p.view().rows.row_data(0).unwrap().tick, "still checked");
    // Picked.
    p.system = Some(Picked::Folder(p.game.clone()));
    p.act(Act::Secondary);
    assert_eq!(p.stage(), Stage::Done);
}

#[test]
fn an_answer_that_comes_too_late_changes_nothing() {
    let mut p = Player::new(Input::Keys);
    p.start();
    let asked = p.state.act(Act::Secondary, Input::Keys);
    let [Effect::Setup(turn, Job::AskSystem { .. })] = asked[..] else {
        panic!("{asked:?}")
    };
    p.act(Act::Back);
    let late = Did::Picked(Picked::Folder(p.game.clone()));
    assert_eq!(p.state.setup_did(turn, late), []);
    assert_eq!(p.stage(), Stage::Find);
    // The player left the check before it ended.
    let asked = p.state.act(Act::Activate, Input::Keys);
    let [Effect::Setup(turn, Job::Check(_))] = asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!(p.stage(), Stage::Checking);
    p.act(Act::Back);
    let late = Did::Checked {
        look: Err(CheckError::NotAGameFolder),
        no_data: None,
    };
    assert_eq!(p.state.setup_did(turn, late), []);
    assert_eq!(p.stage(), Stage::Find);
}

#[test]
fn a_copy_that_is_stopped_keeps_what_is_finished_and_goes_on_later() {
    both(|mut p| {
        for m in ["Merc", "Ops", "Zombies"] {
            p.add_mod(m, m);
        }
        let before = tree(&p.game);
        p.start();
        p.act(Act::Activate);
        let from = p.from;
        let mut asked = false;
        p.during = Some(Box::new(move |s, w, did| {
            let Did::Progress(c) = did else { return };
            if asked || !c.layer.ends_with("ops") {
                return;
            }
            asked = true;
            assert_eq!(s.act(Act::Back, from), []);
            assert_eq!(s.dialog_view().title, "STOP COPYING?");
            assert!(s.dialog_view().text.contains("merc is finished and kept."));
            // The safe button has the focus, and B is the same.
            assert_eq!(focused(s), "KEEP COPYING");
            assert_eq!(s.act(Act::Back, from), []);
            assert!(!s.dialog_view().open && s.setup().is_copying());
            s.act(Act::Activate, from);
            s.act(Act::Left, from);
            let stop = s.act(Act::Activate, from);
            assert!(
                matches!(stop[..], [Effect::Setup(_, Job::StopCopy)]),
                "{stop:?}"
            );
            w.stop.store(true, Relaxed);
        }));
        p.act(Act::Activate);
        p.during = None;
        assert_eq!(p.stage(), Stage::Ready);
        assert_eq!(
            p.view().help,
            "The copy was stopped. Finished profiles are kept."
        );
        let states: Vec<_> = p
            .view()
            .table
            .rows
            .iter()
            .map(|r| r.state.to_string())
            .collect();
        assert_eq!(states[..3], ["you have it", "", ""]);
        assert_eq!(tree(&p.game), before);
        // It goes on, also after the launcher was closed.
        p.start();
        assert_eq!(p.stage(), Stage::Ready, "Setup is not finished");
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Made);
        assert_eq!(p.state.facts().profiles.len(), 4);
    });
}

#[test]
fn the_window_does_not_close_in_the_middle_of_a_copy() {
    let mut p = Player::new(Input::Mouse);
    p.add_mod("Merc", "merc");
    p.add_mod("Zombies", "zombies");
    assert!(p.state.may_close());
    p.from = Input::Keys;
    p.start();
    p.act(Act::Activate);
    let mut asked = false;
    p.during = Some(Box::new(move |s, w, did| {
        if !asked && matches!(did, Did::Progress(_)) {
            asked = true;
            assert!(!s.may_close());
            assert_eq!(s.dialog_view().title, "STOP COPYING AND QUIT?");
            s.act(Act::Left, Input::Keys);
            s.act(Act::Activate, Input::Keys);
            assert!(!s.may_close(), "it is on its way");
            assert!(!s.dialog_view().open);
            w.stop.store(true, Relaxed);
        }
    }));
    p.act(Act::Activate);
    assert_eq!(p.outside, ["Quit"]);
    assert!(p.state.may_close());
    assert!(SetupState::load(p.data()).unwrap().unfinished);
}

#[test]
fn a_source_that_goes_away_in_the_middle() {
    both(|mut p| {
        p.add_mod("Merc", "merc");
        p.add_mod("Zombies", "zombies");
        p.start();
        p.act(Act::Activate);
        let (game, away) = (p.game.clone(), p.root.join("away"));
        let (from, to) = (game.clone(), away.clone());
        p.during = Some(Box::new(move |_, _, did| {
            let zombies = matches!(did, Did::Progress(c) if c.layer.ends_with("zombies"));
            if zombies && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        }));
        p.act(Act::Activate);
        p.during = None;
        assert_eq!(p.stage(), Stage::Failed);
        let v = p.view();
        assert_eq!(
            v.box_text,
            "Copy stopped at Zombies: the folder it copies from can't be found any more. merc is \
             copied and kept."
        );
        assert_eq!(v.table.rows.row_data(1).unwrap().tag, "stopped");
        assert_eq!(labels(&p.state)[0], "TRY AGAIN");
        p.act(Act::Secondary);
        assert!(p.dialog().ends_with("COULD NOT BE READ"), "{}", p.dialog());
        p.act(Act::Back);
        std::fs::rename(&away, &game).unwrap();
        p.press("TRY AGAIN");
        assert_eq!(p.stage(), Stage::Made);
    });
}

#[test]
fn too_little_space_and_another_folder() {
    both(|mut p| {
        p.add_mod("Zombies", "zombies");
        p.free = Some(3);
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Ready);
        assert_eq!(
            labels(&p.state),
            ["CHOOSE ANOTHER FOLDER", "CHECK SPACE AGAIN"]
        );
        assert_eq!(focused(&p.state), "CHOOSE ANOTHER FOLDER");
        assert!(p.view().space_amber);
        p.act(Act::Refresh);
        assert_eq!(p.view().help, "There is still not enough space.");
        // Not in the game folder.
        let game = p.game.clone();
        p.pick(&game);
        assert_eq!(p.stage(), Stage::NoData);
        assert!(!game.join("Open-R63").exists());
        assert_eq!(labels(&p.state), ["CHOOSE ANOTHER FOLDER", "CHECK AGAIN"]);
        // One with room, that has other things in it.
        p.free = None;
        let big = p.root.join("big");
        put(&big, "something else", b"");
        p.pick(&big);
        assert_eq!(p.stage(), Stage::Ready);
        assert_eq!(p.data(), big.join("Open-R63"));
        assert_eq!(chosen_data_dir(p.env()), p.data(), "the next start uses it");
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Made);
        assert!(big.join("Open-R63/mods/steam-zombies").is_dir());
    });
}

/// In the launcher's own list, from the drives down to a folder, with the arrows alone.
fn go_to(p: &mut Player, dir: &Path) {
    while p.view().pairs.row_data(0).unwrap().value != "Your drives" {
        p.act(Act::Left);
    }
    let mut parts = dir.components().peekable();
    match parts.next_if(|c| matches!(c, Component::Prefix(_))) {
        Some(drive) => p.press(&format!("Drive {}", drive.as_os_str().to_string_lossy())),
        None => p.press("The whole system"),
    }
    for part in parts.skip(1) {
        let part = part.as_os_str().to_string_lossy();
        while focused(&p.state) != part {
            p.act(Act::Down);
            let at = p.state.focus().area;
            assert_eq!(at, ui::Area::List, "{part} is not in the list");
        }
        p.act(Act::Activate);
    }
}

#[test]
fn a_data_folder_that_cannot_be_written() {
    both(|mut p| {
        // A file is in its way: that stops an administrator as well.
        put(&p.root, "rs3", b"a file");
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::NoData);
        assert_eq!(labels(&p.state), ["CHOOSE ANOTHER FOLDER", "CHECK AGAIN"]);
        assert_eq!(p.view().steps.row_data(2).unwrap().warning, "no folder");
        // Another one, with the first still as it is.
        let other = p.root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        p.pick(&other);
        assert_eq!(p.stage(), Stage::Done);
        assert_eq!(
            (p.data(), chosen_data_dir(p.env())),
            (&*other, other.clone())
        );
        assert!(SetupState::load(&other).is_some());
        assert_eq!(std::fs::read(p.root.join("rs3")).unwrap(), b"a file");
    });
    // The page names the folder that is in the way.
    both(|mut p| {
        put(&p.root, "rs3", b"a file");
        p.start();
        p.act(Act::Activate);
        let folder = |p: &Player| p.view().pairs.row_data(0).unwrap().value.to_string();
        assert!(folder(&p).ends_with("rs3"), "{}", folder(&p));
        let other = p.root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        put(&p.root, "config", b"");
        p.pick(&other);
        assert_eq!(p.stage(), Stage::NoData);
        assert!(
            p.view().lead.contains("settings folder"),
            "{}",
            p.view().lead
        );
        assert!(folder(&p).contains("config"), "{}", folder(&p));
        // The picked one itself cannot be used: it is in the game.
        let inside = p.game.join("mine");
        std::fs::create_dir_all(&inside).unwrap();
        p.pick(&inside);
        assert_eq!(p.stage(), Stage::NoData);
        assert!(
            p.view().lead.contains("folder you picked"),
            "{}",
            p.view().lead
        );
        assert!(folder(&p).contains("mine"), "{}", folder(&p));
    });
    both(|mut p| {
        put(&p.root, "rs3", b"a file");
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::NoData);
        std::fs::remove_file(p.root.join("rs3")).unwrap();
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Done);
    });
}

/// The test whether a folder can be written in writes over nothing of the player's.
#[test]
fn a_file_of_the_player_stays_when_the_folder_is_tried() {
    let mut p = Player::new(Input::Keys);
    let dir = p.root.join("Open-R63");
    put(&dir, ".can-write", b"mine");
    let (data, first) = use_data(&dir, |d| choose_data_dir_from(d, p.env())).unwrap();
    assert_eq!(std::fs::read(data.join(".can-write")).unwrap(), b"mine");
    drop(first);
    p.worker.data = data.clone();
    p.start();
    p.act(Act::Activate);
    assert_ne!(p.stage(), Stage::NoData);
    assert_eq!(std::fs::read(data.join(".can-write")).unwrap(), b"mine");
    let hidden = |p: &PathBuf| {
        p.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".can-write")
    };
    let left = std::fs::read_dir(&data).unwrap().map(|e| e.unwrap().path());
    assert_eq!(left.filter(hidden).count(), 1);
}

#[test]
fn a_choice_that_fails_leaves_nothing_behind() {
    let p = Player::new(Input::Keys);
    let (big, empty) = (p.root.join("big"), p.root.join("empty"));
    put(&big, "something else", b"");
    std::fs::create_dir_all(&empty).unwrap();
    // It cannot be written down: a file is where the folder of settings would be.
    put(&p.root, "config", b"");
    let before = tree(&p.root);
    let choose = |dir: &Path| use_data(dir, |d| choose_data_dir_from(d, p.env())).map(drop);
    for dir in [&big, &empty, &big.join("not/yet")] {
        let e = choose(dir).unwrap_err();
        assert!(matches!(&e, NoFolder::Settings(at, _) if at.starts_with(p.root.join("config"))));
        assert_eq!(tree(&p.root), before);
        assert!(!big.join("Open-R63").exists() && !big.join("not").exists());
        assert!(empty.is_dir(), "it was the player's");
    }
    // Another launcher has it: its files stay.
    let theirs = rs3_launcher::single::claim(&empty).unwrap();
    assert!(choose(&empty).is_err());
    assert!(empty.join("launcher.lock").exists() && empty.join("launcher.port").exists());
    drop(theirs);
}

/// The drive that a link of the player's leads to is not connected.
#[test]
fn a_choice_that_fails_leaves_a_link_that_leads_nowhere() {
    let p = Player::new(Input::Keys);
    let link = p.root.join("big drive");
    test_fs::link_dir(&p.root.join("not connected"), &link);
    for dir in [link.clone(), link.join("Open-R63")] {
        use_data(&dir, |d| choose_data_dir_from(d, p.env()))
            .map(drop)
            .unwrap_err();
        assert!(link.symlink_metadata().is_ok(), "{}", dir.display());
    }
}

#[test]
fn no_game_folder_and_no_pack_gets_the_players_data() {
    let p = Player::new(Input::Keys);
    let pack = add_pack(&p);
    // Setup does not know of this one: the player said not to offer it, or it is elsewhere.
    let other = p.root.join("elsewhere/Raven Shield");
    put(&other, "system/Core.u", &package(1, 380, 300));
    let before = tree(&p.root);
    for game in [&p.game, &pack, &other] {
        for dir in [game.clone(), game.join("Maps/deep"), game.join("Open-R63")] {
            let e = use_data(&dir, |d| choose_data_dir_from(d, p.env()))
                .map(drop)
                .unwrap_err();
            let NoFolder::Picked(_, e) = e else {
                panic!("{e:?}")
            };
            assert!(e.contains("inside a game folder"), "{e}");
            assert!(
                !e.contains("RS3_DATA_DIR"),
                "a player with a window has no use for that: {e}"
            );
        }
    }
    assert_eq!(tree(&p.root), before);
    assert!(!pack.join("Open-R63").exists() && !pack.join("Maps/deep").exists());
    // Nor when the folder was there first.
    let mut p = Player::new(Input::Keys);
    p.worker.data = p.game.join("rs3");
    p.start();
    p.act(Act::Activate);
    assert_eq!(p.stage(), Stage::NoData);
    assert!(!p.game.join("rs3").exists());
}

/// No mod profile is there yet, but the saves are.
#[test]
fn another_folder_can_be_chosen_after_a_first_copy_that_stopped() {
    both(|mut p| {
        p.add_mod("Zombies", "zombies");
        p.start();
        p.act(Act::Activate);
        p.during = Some(Box::new(|_, w, _| w.stop.store(true, Relaxed)));
        p.act(Act::Activate);
        p.during = None;
        assert_eq!(p.stage(), Stage::Ready);
        assert!(SetupState::load(p.data()).unwrap().unfinished);
        put(p.data(), "settings.toml", b"fov = 90\n");
        p.free = Some(3);
        p.start();
        assert!(p.state.facts().has_files);
        assert_eq!(focused(&p.state), "CHOOSE ANOTHER FOLDER");
        let old = p.data().to_path_buf();
        let other = p.root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        p.pick(&other);
        assert_eq!(p.data(), other);
        let help = p.view().help;
        assert!(
            help.contains("saves and settings") && help.contains("stay there"),
            "{help}"
        );
        assert!(old.join("settings.toml").is_file());
        // Not once there is a profile.
        p.free = None;
        p.act(Act::Refresh);
        p.press("MAKE MOD PROFILES");
        assert!(!p.state.facts().can_move_data);
    });
}

#[test]
fn a_refresh_that_has_no_room_is_not_offered() {
    both(|mut p| {
        p.add_mod("Zombies", "zombies");
        p.start();
        p.act(Act::Activate);
        p.act(Act::Activate);
        p.act(Act::Secondary);
        // Room for the new profile alone, and then not even that is needed.
        p.add_mod("Zombies", "zombies, and a great many more of them");
        p.add_mod("Ops", "o");
        p.free = Some(60);
        p.state.set_facts(Facts::load_in(p.data(), p.env()));
        p.act(Act::Down);
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Ready);
        p.press("MAKE MOD PROFILES");
        assert_eq!(p.dialog(), "REFRESH YOUR MOD PROFILES TOO?");
        assert_eq!(labels(&p.state), ["KEEP AS THEY ARE", "CANCEL"]);
        assert_eq!(focused(&p.state), "KEEP AS THEY ARE");
        let text = p.state.dialog_view().text;
        assert!(text.contains("not enough space to refresh them"), "{text}");
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Made);
        p.free = Some(3);
        p.act(Act::Back);
        p.act(Act::Activate);
        assert_eq!(
            labels(&p.state),
            ["KEEP THEM AS THEY ARE", "CHECK SPACE AGAIN"]
        );
        assert!(!p.view().space.contains("Enough"), "{}", p.view().space);
        p.free = None;
        p.act(Act::Refresh);
        assert_eq!(p.view().help, "There is enough space now.");
        assert_eq!(labels(&p.state), ["KEEP THEM AS THEY ARE", "REFRESH THEM"]);
    });
}

#[test]
fn a_refresh_that_is_stopped_changes_nothing() {
    both(|mut p| {
        p.add_mod("Zombies", "zombies");
        p.start();
        p.act(Act::Activate);
        p.act(Act::Activate);
        p.act(Act::Secondary);
        p.add_mod("Zombies", "zombies, version 2");
        let mods = p.data().join("mods");
        let before = tree(&mods);
        p.state.set_facts(Facts::load_in(p.data(), p.env()));
        p.act(Act::Down);
        p.act(Act::Refresh);
        let from = p.from;
        let mut asked = false;
        p.during = Some(Box::new(move |s, w, did| {
            if asked || !matches!(did, Did::Progress(c) if c.layer.ends_with("zombies")) {
                return;
            }
            asked = true;
            s.act(Act::Back, from);
            let text = s.dialog_view().text;
            assert!(
                text.contains("A refresh that did not finish changes nothing."),
                "{text}"
            );
            w.stop.store(true, Relaxed);
        }));
        p.press("REFRESH THEM");
        p.during = None;
        assert_eq!(p.stage(), Stage::Ready);
        assert!(
            p.view().help.contains("did not finish changed nothing"),
            "{}",
            p.view().help
        );
        assert_eq!(tree(&mods), before);
    });
}

#[test]
fn a_second_run_asks_before_it_refreshes_and_leaves_removed_profiles_out() {
    both(|mut p| {
        for m in ["Merc", "Zombies"] {
            p.add_mod(m, m);
        }
        p.start();
        p.act(Act::Activate);
        p.act(Act::Activate);
        p.act(Act::Secondary);
        std::fs::remove_file(p.data().join("mod-profiles/merc.json")).unwrap();
        p.add_mod("Zombies", "zombies, version 2");
        p.add_mod("Ops", "ops");
        p.state.set_facts(Facts::load_in(p.data(), p.env()));
        assert!(p.state.facts().folder_changed);
        // Vanilla waits for Verify; on a mod profile Y is Setup.
        p.act(Act::Down);
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Ready);
        assert_eq!(p.view().back, "BACK");
        let states: Vec<_> = p
            .view()
            .table
            .rows
            .iter()
            .map(|r| r.state.to_string())
            .collect();
        assert_eq!(states[..3], ["left out", "", "other files"]);
        p.press("MAKE MOD PROFILES");
        assert_eq!(p.dialog(), "REFRESH YOUR MOD PROFILES TOO?");
        assert_eq!(
            labels(&p.state),
            ["REFRESH THEM", "KEEP AS THEY ARE", "CANCEL"]
        );
        assert_eq!(focused(&p.state), "KEEP AS THEY ARE");
        p.act(Act::Back);
        assert_eq!(p.stage(), Stage::Ready);
        let file = p
            .data()
            .join("mods/steam-zombies/Mods/Zombies/System/Zombies.u");
        p.press("MAKE MOD PROFILES");
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Made);
        assert_eq!(std::fs::read(&file).unwrap(), b"Zombies");
        let names = |p: &Player| -> Vec<String> {
            let all = &p.state.facts().profiles;
            all.iter().map(|p| p.name.clone()).collect()
        };
        assert_eq!(names(&p), ["vanilla", "ops", "zombies"]);
        // Only the refresh is left to ask.
        p.act(Act::Back);
        p.act(Act::Activate);
        assert_eq!(labels(&p.state), ["KEEP THEM AS THEY ARE", "REFRESH THEM"]);
        p.press("REFRESH THEM");
        assert_eq!(std::fs::read(&file).unwrap(), b"zombies, version 2");
        assert_eq!(names(&p), ["vanilla", "ops", "zombies"]);
    });
}

fn add_pack(p: &Player) -> PathBuf {
    let pack = p.game.with_file_name("Rainbow Six 3 Community Edition");
    for (path, bytes) in tree(&p.game) {
        let rel = path.strip_prefix(&p.game).unwrap();
        put(&pack, rel.to_str().unwrap(), &bytes);
    }
    put(&pack, "System/R6ModernMenus.u", b"menus");
    put(&pack, "Mods/Athena.mod", b"m_szKeyword=Athena\n");
    put(&pack, "Mods/Athena/System/Athena.u", b"athena");
    pack
}

#[test]
fn a_community_edition_folder_is_offered() {
    both(|mut p| {
        let pack = add_pack(&p);
        p.start();
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Pack);
        assert_eq!(labels(&p.state), ["MAKE 1 PROFILE", "NOT NOW"]);
        let row = p.view().table.rows.row_data(0).unwrap();
        assert_eq!((row.name.as_str(), row.state.as_str()), ("athena", "new"));
        let before = tree(&pack);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
        assert_eq!(p.state.facts().profiles.len(), 2);
        assert!(p.view().steps.row_data(4).unwrap().tick);
        assert_eq!(tree(&pack), before);
    });
    both(|mut p| {
        add_pack(&p);
        p.start();
        p.act(Act::Activate);
        p.act(Act::Secondary);
        assert_eq!(p.stage(), Stage::Done);
        assert_eq!(p.view().steps.row_data(4).unwrap().note, "skipped");
        // It is not offered again.
        let again = p.state.act(Act::Activate, p.from);
        p.do_all(again);
        p.add_mod("New", "new");
        p.state.set_facts(Facts::load_in(p.data(), p.env()));
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Ready);
        p.act(Act::Activate);
        p.act(Act::Refresh);
        assert_eq!(p.stage(), Stage::Clean);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
    });
}

#[test]
fn a_mod_named_like_one_of_ours_is_named_at_the_end() {
    both(|mut p| {
        let pack = add_pack(&p);
        put(&pack, "Mods/Smart-Target.mod", b"m_szKeyword=Smart\n");
        put(&pack, "Mods/Smart/System/Smart.u", b"smart");
        p.start();
        p.act(Act::Activate);
        p.act(Act::Activate);
        assert_eq!(p.stage(), Stage::Done);
        let line = rs3_launch::modimport::Renamed {
            from: "smart-target".into(),
            to: "smart-target-2".into(),
        };
        let shown: Vec<_> = p.view().pairs.iter().map(|p| p.value.to_string()).collect();
        assert!(shown.contains(&line.to_string()), "{shown:?}");
    });
}

/// Every state: all that can be pressed is reached with the arrows alone and with Tab, nothing is
/// a trap, and B leads on.
#[test]
fn everything_is_reached_and_left_with_a_pad_alone_and_with_a_keyboard_alone() {
    for name in SETUP {
        for from in [Input::Pad, Input::Keys] {
            for stacked in [false, true] {
                let what = format!("{name} {from:?} {stacked}");
                let mut d = setup_state(name, from);
                d.state.set_stacked(stacked);
                let mut want = labels(&d.state);
                let back = String::from(d.state.setup().view().back);
                if !d.state.dialog_view().open && !back.is_empty() {
                    want.push(back.clone());
                }
                let start = focused(&d.state);
                let seen = |d: &mut setup_states::Desk, acts: &[Act], n: usize| {
                    let mut seen = vec![focused(&d.state)];
                    for act in acts {
                        for _ in 0..n {
                            d.act(*act);
                            seen.push(focused(&d.state));
                        }
                    }
                    seen
                };
                // The long lists have their own keys for that.
                let long = d.state.setup().view().total > 20;
                if long {
                    d.act(Act::NextArea);
                }
                let arrows = if d.state.dialog_view().open {
                    [Act::Right, Act::Left]
                } else {
                    [Act::Up, Act::Down]
                };
                let mut reached = seen(&mut d, &arrows, 12);
                if long {
                    while !matches!(d.state.focus().area, ui::Area::Preview) {
                        d.act(Act::NextArea);
                    }
                    reached.extend(seen(&mut d, &[Act::Right], 3));
                }
                for w in &want {
                    assert!(reached.contains(w), "{what}: {w} not in {reached:?}");
                }
                // Back to the start; the walk may have moved the selection of a list.
                for _ in 0..12 {
                    if focused(&d.state) != start {
                        d.act(Act::Up);
                    }
                    if d.state.dialog_view().open && focused(&d.state) != start {
                        d.act(Act::NextArea);
                    }
                }
                assert!(
                    long || focused(&d.state) == start,
                    "{what}: no way back to {start}"
                );
                // B leads somewhere, except at the end.
                let before = (
                    d.state.setup().stage(),
                    d.state.dialog_view().title,
                    d.state.screen,
                    d.state.setup().view().pairs.row_data(0).map(|p| p.value),
                );
                d.act(Act::Back);
                let after = (
                    d.state.setup().stage(),
                    d.state.dialog_view().title,
                    d.state.screen,
                    d.state.setup().view().pairs.row_data(0).map(|p| p.value),
                );
                assert_eq!(before == after, back.is_empty(), "{what}: B");
            }
        }
    }
}

/// The design's pad and key tables, their Setup rows.
#[test]
fn the_setup_rows_of_the_input_tables() {
    let hint = |d: &setup_states::Desk| -> Vec<(String, String)> {
        let of = |h: ui::Hint| {
            let keys: Vec<String> = h.keys.iter().map(|k| k.label.into()).collect();
            (keys.join("+"), h.text.into())
        };
        d.state.hints().iter().cloned().map(of).collect()
    };
    // Where, what is pressed, what is asked for or shown, and the hint for it.
    let rows: [(&str, Act, &str, &str, &str); 14] = [
        ("find", Act::Activate, "Check", "A", "Use this folder"),
        (
            "find",
            Act::Secondary,
            "Folders",
            "X",
            "Pick another folder",
        ),
        ("find-none", Act::Refresh, "Find", "Y", "Check again"),
        ("wrong-version", Act::Refresh, "Check", "Y", "Check again"),
        ("modded", Act::Activate, "Copy", "A", "Make mod profiles"),
        (
            "short-space",
            Act::Refresh,
            "Space",
            "Y",
            "Check space again",
        ),
        (
            "copying",
            Act::Activate,
            "STOP COPYING?",
            "A",
            "Stop copying (asks first)",
        ),
        ("copying", Act::Back, "STOP COPYING?", "B", "Stop copying"),
        ("copy-error", Act::Activate, "Copy", "A", "Try again"),
        (
            "copy-error",
            Act::Secondary,
            "3 FILES COULD NOT BE READ",
            "X",
            "Show the 3 files",
        ),
        ("made", Act::Refresh, "CheckAgain", "Y", "Check again"),
        ("made", Act::Secondary, "Home", "X", "Play mod profiles now"),
        ("pack", Act::Secondary, "Decline", "X", "Not now"),
        ("done", Act::Activate, "Home", "A", "Go to profiles"),
    ];
    for (at, act, comes, button, says) in rows {
        let mut d = setup_state(&format!("setup-{at}"), Input::Pad);
        assert!(
            hint(&d).contains(&(button.into(), says.into())),
            "{at} {act:?}: {:?}",
            hint(&d)
        );
        d.asked.clear();
        d.act(act);
        let got = format!(
            "{:?} {} {:?} {:?}",
            d.asked,
            d.state.dialog_view().title,
            d.state.setup().stage(),
            d.state.screen
        );
        assert!(got.contains(comes), "{at} {act:?}: {got}");
    }
    // The tabs are not there yet, and Ctrl+Q asks.
    let mut d = setup_state("setup-find", Input::Keys);
    for act in [Act::NextTab, Act::PrevTab, Act::Tab(2)] {
        d.act(act);
        assert_eq!(d.state.screen, Screen::Setup);
    }
    d.act(Act::AskQuit);
    assert_eq!(d.state.dialog_view().title, "QUIT OPEN-R63?");
    // In the middle of a copy that is the question whether to stop it.
    let mut d = setup_state("setup-copying", Input::Keys);
    d.act(Act::AskQuit);
    assert_eq!(d.state.dialog_view().title, "STOP COPYING AND QUIT?");
}

#[test]
fn the_folder_list_pages_with_the_shoulders_and_jumps_by_letter() {
    let mut d = setup_state("setup-folders", Input::Pad);
    assert_eq!(focused(&d.state), "Folder 0001");
    d.act(Act::NextTab);
    assert_eq!(focused(&d.state), "Folder 0009");
    d.act(Act::PrevTab);
    assert_eq!(focused(&d.state), "Folder 0001");
    assert!(d.state.letter("f"));
    assert_eq!(focused(&d.state), "Folder 0002");
    let shown = d.state.setup().view().rows.row_count();
    assert_eq!(shown, 8, "only what is seen is drawn");
    let mut d = setup_state("setup-find", Input::Keys);
    assert!(!d.state.letter("f"));
}

/// A profile has all it needs only when the part that several share is there as well.
#[test]
fn a_profile_is_ticked_when_all_of_it_is_copied() {
    use rs3_launcher::setup_flow::Copied;
    let mut d = setup_state("setup-modded", Input::Pad);
    d.act(Act::Activate);
    let mut at = |layer: &str| {
        d.did(Did::Progress(Copied {
            layer: layer.into(),
            files: 9,
            ..Copied::default()
        }));
        let rows = d.state.setup().view().table.rows;
        let done = rows.iter().filter(|r| r.tick).map(|r| r.name.to_string());
        done.collect::<Vec<_>>()
    };
    assert!(at("steam-community edition").is_empty());
    assert!(
        at("steam-elite counter-terror").is_empty(),
        "the shared part is missing"
    );
    assert!(at("steam-shared").is_empty());
    assert_eq!(
        at("steam-zombies"),
        [
            "Community Edition",
            "Elite Counter-Terror",
            "Shared by all profiles"
        ]
    );
}

#[test]
fn a_refresh_that_is_half_done_is_not_said_to_have_changed_nothing() {
    for half_refreshed in [false, true] {
        let mut d = setup_state("setup-modded", Input::Pad);
        d.act(Act::Activate);
        d.did(Did::Copied(Err(SetupError {
            text: "a file is in use".into(),
            half_refreshed,
            ..SetupError::default()
        })));
        let v = d.state.setup().view();
        assert_eq!(
            v.box_text.contains("half done"),
            half_refreshed,
            "{}",
            v.box_text
        );
        if half_refreshed {
            assert!(!v.box_text.contains("changed nothing"), "{}", v.box_text);
        }
    }
}

#[test]
fn a_full_drive_is_not_said_to_have_enough_space() {
    let d = setup_state("setup-copy-full", Input::Pad);
    let v = d.state.setup().view();
    assert!(v.box_text.contains("the drive is full"), "{}", v.box_text);
    assert_eq!(v.space, "");
}

/// PLAY waits while files are copied, and the player sees why.
#[test]
fn play_waits_for_the_copy() {
    let mut d = setup_state("setup-copying", Input::Mouse);
    d.state.screen = Screen::Home;
    let home = d.state.home();
    assert!(home.waits);
    assert_eq!(home.help.head, "Setup is copying mod files...");
    assert_eq!(
        home.help.text,
        "PLAY waits for it: the game needs the same files."
    );
    assert_eq!(d.state.click(ui::Area::Play, 0), []);
    let mut d = setup_state("setup-done", Input::Mouse);
    d.state.screen = Screen::Home;
    assert!(!d.state.home().waits);
}

/// The buttons say the same everywhere: no state has two of one name, and each has a main one.
#[test]
fn each_state_has_its_buttons() {
    for name in SETUP {
        let d = setup_state(name, Input::Pad);
        let mut all = labels(&d.state);
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n, "{name}: {all:?}");
        // At the drives there is nothing to use yet: a row leads on.
        let waits = ["finding", "checking", "checking-again", "folders-drives"]
            .map(|n| format!("setup-{n}"));
        assert_eq!(n == 0, waits.contains(&name.to_string()), "{name}");
        assert!(!d.state.setup().view().help.is_empty(), "{name}");
    }
}
