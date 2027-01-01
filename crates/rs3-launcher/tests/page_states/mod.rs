//! Every state of the Mods, Settings and News pages by name, from made-up answers: no window, no
//! request. The numbers are the ones of the design's pictures.

#![allow(dead_code)] // Each test file uses a part of it.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::backend::Choice;
use rs3_launch::devenv::native_marker::Deaths;
use rs3_launch::keys::choices::{Change, Scope, Want, save};
use rs3_launch::keys::functions::FUNCTIONS;
use rs3_launch::keys::view::{self, KeysView};
use rs3_launch::launcher::profiles::{self, ModHave, PackLook, PackMod, Removed};
use rs3_launch::modimport::{ImportReport, Renamed};
use rs3_launch::modprofile::ModProfile;
use rs3_launch::original_hud::GameFile;
use rs3_launch::setup::releases::{LastCheck, Look, Release};
use rs3_launch::setup::run::{Amount, SetupError};
use rs3_launch::update::previous::Previous;
use rs3_launch::update::{Failure, Step};
use rs3_launcher::facts::{Facts, Layer, Profile, Source, VANILLA};
use rs3_launcher::folder_pick::{Folder, Listing};
use rs3_launcher::keys_page::{KeysSaved, Pressed};
use rs3_launcher::mods::{Did, Job};
use rs3_launcher::news::Before;
use rs3_launcher::setup_flow::Copied;
use rs3_launcher::speed::{Last, Speed};
use rs3_launcher::state::{Act, Effect, Input, Screen, State};
use rs3_launcher::ui::Area;

pub const MODS: [&str; 46] = [
    "mods",
    "mods-pack",
    "mods-pack-remove",
    "import-pack-newer",
    "mods-reading",
    "mods-unused",
    "mods-tidying",
    "mods-mouse",
    "mods-button",
    "mods-made-again",
    "mods-only-copy",
    "mods-own-build",
    "mods-hud",
    "mods-hud-on",
    "mods-hud-none",
    "mods-hud-changed",
    "mods-hud-changed-on",
    "mods-empty",
    "mods-rename",
    "mods-rename-taken",
    "mods-rename-taken-mouse",
    "mods-remove",
    "mods-remove-only-copy",
    "mods-removed",
    "mods-delete-now",
    "mods-plans-left",
    "mods-not-renamed",
    "import-folders",
    "import-folders-denied",
    "import-system-window",
    "import-looking",
    "import-cannot",
    "import-preview",
    "import-short",
    "import-nothing-new",
    "import-newer",
    "import-newer-only",
    "import-copying",
    "import-stop",
    "import-stop-quit",
    "import-stopping",
    "import-done",
    "import-done-renamed",
    "import-done-left-out",
    "import-stopped",
    "import-full",
];

pub const SETTINGS: [&str; 24] = [
    "settings",
    "settings-no-file",
    "settings-mouse",
    "settings-list",
    "settings-list-mouse",
    "settings-list-up",
    "settings-row",
    "settings-saved",
    "settings-gameplay",
    "settings-speed",
    "settings-speed-list",
    "settings-speed-refused",
    "settings-speed-crashed",
    "settings-speed-no-fast",
    "settings-speed-forced",
    "settings-speed-forced-crashed",
    "settings-controller",
    "settings-mouse-page",
    "settings-snap",
    "settings-launcher",
    "settings-restore",
    "settings-unreadable",
    "settings-unreadable-dialog",
    "settings-not-saved",
];

pub const NEWS: [&str; 26] = [
    "news-checking",
    "news-newer",
    "news-update",
    "news-update-cannot",
    "news-update-folder",
    "news-update-waits",
    "news-update-downloads",
    "news-update-stopping",
    "news-update-restarts",
    "news-update-stays",
    "news-update-failed",
    "news-update-halfway",
    "news-updated",
    "news-by-hand",
    "news-back",
    "news-back-focus",
    "news-back-runs",
    "news-back-failed",
    "news-back-halfway",
    "news-went-back",
    "news-back-off",
    "news-uptodate",
    "news-uptodate-unknown",
    "news-check-off",
    "news-offline",
    "news-not-saved",
];

pub const DATA: &str = "/data/player/open-r63";
pub const PACK: &str = "/data/player/Games/Rainbow Six 3 Community Edition 2.6";
const MB: u64 = 1_000_000;
const MINE: &str = env!("CARGO_PKG_VERSION");

/// A state, and the number that the next answer for the Mods page needs.
pub struct Desk {
    pub state: State,
    turn: u64,
    /// All that was asked of the launcher and not looked at.
    pub asked: Vec<Effect>,
    pub from: Input,
}

impl Desk {
    pub fn new(facts: Facts, from: Input) -> Self {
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

    pub fn hear(&mut self, effects: Vec<Effect>) {
        for e in effects {
            if let Effect::Mods(turn, _) = &e {
                self.turn = *turn;
            }
            self.asked.push(e);
        }
    }

    /// What was asked since the last call, and only that.
    pub fn asks(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.asked)
    }

    /// The jobs of the Mods page in that.
    pub fn jobs(&mut self) -> Vec<Job> {
        let job = |e| match e {
            Effect::Mods(_, job) => job,
            e => panic!("{e:?}"),
        };
        self.asks().into_iter().map(job).collect()
    }

    pub fn act(&mut self, act: Act) {
        let next = self.state.act(act, self.from);
        self.hear(next);
    }

    pub fn acts(&mut self, acts: &[Act]) {
        for a in acts {
            self.act(*a);
        }
    }

    /// Presses a key or a button, by its name in the game, while a function waits for one.
    pub fn press(&mut self, key: &str) {
        let key = rs3_pad::Input::from_ini_name(key).unwrap_or_else(|| panic!("{key}"));
        let next = self.state.pressed(Pressed::Input(key), false);
        self.hear(next);
    }

    pub fn click(&mut self, area: Area, i: usize) {
        let next = self.state.click(area, i);
        self.hear(next);
    }

    pub fn did(&mut self, did: Did) {
        let next = self.state.mods_did(self.turn, did);
        self.hear(next);
    }

    /// To this page, with its tab.
    pub fn page(&mut self, page: Screen) {
        let i = [Screen::Home, Screen::Mods, Screen::Settings, Screen::News];
        let i = i.iter().position(|p| *p == page).unwrap();
        self.act(Act::Tab(i));
    }

    pub fn focus(&self) -> (Area, usize) {
        let f = self.state.focus();
        (f.area, f.index.max(0) as usize)
    }

    /// Presses the button with this label in the dialog.
    pub fn answer(&mut self, label: &str) {
        use slint::Model;
        let buttons = self.state.dialog_view().buttons;
        let i = buttons.iter().position(|b| b == label);
        let i = i.unwrap_or_else(|| panic!("no {label} in {:?}", self.state.dialog_view().title));
        self.click(Area::Dialog, i);
        self.state.input = self.from;
    }
}

/// Noon of a day in December 2026.
fn december(day: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_787 + day) * 86_400 + 43_200)
}

pub fn facts() -> Facts {
    let layer = |title: &str, files, mb: u64, from| Layer {
        title: title.into(),
        files,
        bytes: mb * MB,
        from,
        shared: false,
    };
    let base = || layer("Community Edition base", 1180, 2100, Source::Game);
    let profile = |name: &str, plans, layers: Vec<Layer>| Profile {
        name: name.into(),
        what: "a mod".into(),
        source: "your Steam folder".into(),
        plans,
        key_binds: true,
        // The pictures are in the pack's base.
        own_hud: layers.iter().any(|l| l.title == "Community Edition base"),
        layers,
        saves: Amount {
            files: 41,
            bytes: 3 * MB,
        },
        from: Source::Game,
        made_on: Some(december(14)),
        folder: format!("{DATA}/overlays/{}", name.to_lowercase()).into(),
        ..Profile::default()
    };
    let game = |title: &str, files, mb| layer(title, files, mb, Source::Game);
    let pack = |title: &str, files, mb| layer(title, files, mb, Source::Pack);
    let mut profiles = vec![
        profile(VANILLA, 31, Vec::new()),
        profile(
            "Community Edition",
            34,
            vec![base(), game("Overhaul", 96, 300)],
        ),
        profile(
            "Elite Counter-Terror",
            31,
            vec![game("Elite Counter-Terror", 38, 61)],
        ),
        profile("Iron Wrath", 31, vec![game("Iron Wrath", 230, 1100)]),
        profile("SupplyDrop", 33, vec![base(), pack("SupplyDrop", 22, 40)]),
        profile("Zombies", 31, vec![base(), pack("Zombies", 57, 180)]),
    ];
    profiles[4].from = Source::Pack;
    profiles[5].from = Source::Pack;
    Facts {
        set_up: true,
        data: DATA.into(),
        game_dir: "/data/player/Steam/steamapps/common/Rainbow Six 3 Gold".into(),
        profiles,
        last_profile: Some("Community Edition".into()),
        vanilla_ready: true,
        update_check: true,
        used: 4_600 * MB,
        free: Some(212_000 * MB),
        ..Facts::default()
    }
}

/// The name of the Community Edition's profile, of a plain mod's, and of one whose files are gone.
pub const CE: &str = "overhaul";
pub const PLAIN: &str = "ironwrath";
pub const BROKEN: &str = "zombies";

/// Made-up folders with a few profiles, and the keys that the launcher reads there.
pub struct KeyFolders(tempfile::TempDir);

impl Default for KeyFolders {
    fn default() -> Self {
        let me = Self(tempfile::tempdir().unwrap());
        me.put("game/System/Core.u", "");
        let stock = "[Engine.Input]\r\nR=ToggleTeamHold\r\nF12=Shot\r\nJ=Talk\r\n0=\r\n";
        me.put("game/Save/Profiles/user.ini", stock);
        let ect = "[Engine.R6Mod]\r\nm_szKeyword=SupplyDrop\r\n\
                   m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\n";
        me.put("data/mods/ce/Mods/SupplyDrop.mod", ect);
        let pack = "[Engine.Input]\r\nR=rmr\r\nNumPad0=fov\r\nK=ToggleRadioSilence\r\n\
                    J=ToggleTeamHold\r\nF7=\r\n";
        me.put("data/mods/ce/Save/Profiles/user.ini", pack);
        me.put("data/mods/ce/System/R6ModernHandling.u", "");
        let plain = "[Engine.R6Mod]\r\nm_szKeyword=IronWrath\r\n";
        me.put("data/mods/iw/Mods/IronWrath.mod", plain);
        for (name, keyword, layer) in [
            (CE, "SupplyDrop", "ce"),
            (PLAIN, "IronWrath", "iw"),
            (BROKEN, "Zombies", "gone"),
        ] {
            let p = ModProfile {
                name: name.into(),
                mod_keyword: keyword.into(),
                layers: vec![layer.into()],
                ..ModProfile::vanilla()
            };
            p.save(&me.data()).unwrap();
        }
        me
    }
}

impl KeyFolders {
    pub fn data(&self) -> PathBuf {
        self.0.path().join("data")
    }

    pub fn put(&self, rel: &str, text: &str) {
        let file = self.0.path().join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A choice of the player's: `K over a,b`, `none`, or `as all`.
    pub fn choose(&self, profile: Option<&str>, action: &str, what: &str) -> &Self {
        let want = match what {
            "none" => Want::NoKey,
            "as all" => Want::AsForAll,
            _ => {
                let (key, over) = what.split_once(" over ").unwrap_or((what, ""));
                Want::Key {
                    key: rs3_pad::Input::from_ini_name(key).unwrap(),
                    over: over
                        .split(',')
                        .filter(|o| !o.is_empty())
                        .map(String::from)
                        .collect(),
                }
            }
        };
        let scope = profile.map_or(Scope::All, |p| Scope::Profile(p.into()));
        let function = FUNCTIONS.iter().find(|f| f.action == action).unwrap();
        let change = Change {
            scope,
            function,
            want: Some(want),
        };
        save(&self.data(), &[change]).unwrap();
        self
    }

    pub fn view(&self) -> KeysView {
        let game = self.0.path().join("game");
        view::all(&self.data(), Some((&game, &Default::default())), true)
    }
}

/// The page Menus & orders with these keys, at rest on its first function.
pub fn keys_page(view: KeysView, from: Input) -> Desk {
    let mut d = Desk::new(facts(), from);
    d.page(Screen::Settings);
    d.state.keys_read(view);
    d.acts(&[Act::Down; 3]);
    d.acts(&[Act::Right, Act::Down]);
    d
}

/// The page Menus & orders for this profile.
pub fn keys_for(view: KeysView, profile: &str, from: Input) -> Desk {
    let i = view
        .profiles
        .iter()
        .position(|p| p.name == profile)
        .unwrap();
    let mut d = keys_page(view, from);
    d.act(Act::Up);
    d.acts(&vec![Act::Right; i + 1]);
    d.act(Act::Down);
    d
}

/// The profiles that an import of the Community Edition pack makes, by the names of their files.
pub fn pack_facts() -> Facts {
    let mut f = facts();
    let like = f.profiles.remove(1);
    f.profiles.truncate(1);
    let base = &like.layers[0];
    for (name, plans, mods) in [
        ("athenasword", 31, vec![("Athena Sword", 210, 800)]),
        ("ironwrath", 31, vec![("Iron Wrath", 230, 1100)]),
        (
            "ironwrath2",
            31,
            vec![("Iron Wrath", 230, 1100), ("Iron Wrath 2", 40, 260)],
        ),
        ("merc2", 31, vec![("Mercenaries 2", 140, 420)]),
        ("modu", 31, vec![("Unlock Mods", 9, 12)]),
        ("overhaul", 34, vec![("Supply Drops", 412, 2400)]),
        ("randomops", 31, vec![("Randomops", 18, 25)]),
        ("zombies", 33, vec![("Zombies", 57, 180)]),
    ] {
        let own = mods.into_iter().map(|(title, files, mb)| Layer {
            title: title.into(),
            files,
            bytes: mb * MB,
            ..base.clone()
        });
        let layers: Vec<Layer> = [base.clone()].into_iter().chain(own).collect();
        let titles: Vec<&str> = layers.iter().map(|l| l.title.as_str()).collect();
        f.profiles.push(Profile {
            name: name.into(),
            own_title: (name == "randomops").then(|| "Random Ops".into()),
            what: titles.join(" + "),
            made: Some("Rainbow Six 3 Community Edition, 14 Dec 2026".into()),
            source: "its pack folder".into(),
            from: Source::Pack,
            plans,
            layers,
            folder: format!("{DATA}/overlays/{name}").into(),
            ..like.clone()
        });
    }
    f.last_profile = Some("overhaul".into());
    f
}

/// What is known before the disk was read: the names.
pub fn unread(f: Facts) -> Facts {
    let name = |p: Profile| Profile {
        name: p.name,
        ..Profile::default()
    };
    Facts {
        unread: true,
        profiles: f.profiles.into_iter().map(name).collect(),
        used: 0,
        free: None,
        ..f
    }
}

/// A profile that was removed a week ago. Only the library can make one.
pub fn removed(names: &[&str]) -> Vec<Removed> {
    let d = tempfile::tempdir().unwrap();
    let data = d.path();
    let week = Duration::from_secs(7 * 86_400);
    for name in names {
        let layer = format!("steam-{}", name.to_lowercase().replace(' ', "-"));
        let put = |rel: String, len: usize| {
            let p = data.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![b'x'; len]).unwrap();
        };
        put(format!("mods/{layer}/System/A.u"), 40_000);
        let p = ModProfile {
            name: (*name).into(),
            layers: vec![layer],
            ..ModProfile::vanilla()
        };
        p.save(data).unwrap();
        let overlay = p.overlay_dir(data).strip_prefix(data).unwrap().to_owned();
        for i in 0..3 {
            put(format!("{}/Save/Plan/A/{i}.pln", overlay.display()), 100);
        }
        profiles::remove(data, name, false, SystemTime::now() - week).unwrap();
    }
    let all = profiles::removed(data);
    assert_eq!(all.len(), names.len());
    all
}

/// A pack with three new mods, one that the player has and one with other files.
pub fn look() -> PackLook {
    let one = |name: &str, have, files, mb: u64| PackMod {
        name: name.into(),
        title: None,
        beside: match &have {
            ModHave::Other(n) => Some(format!("{n} (pack)")),
            _ => None,
        },
        have,
        layers: vec![name.to_lowercase()],
        amount: Amount {
            files,
            bytes: mb * MB,
        },
        saves: Amount {
            files: 3,
            bytes: 4000,
        },
        there: false,
    };
    PackLook {
        mods: vec![
            one("Merc2", ModHave::Nothing, 120, 420),
            one("PMCCommand", ModHave::Nothing, 88, 310),
            one("RandomOps", ModHave::Nothing, 64, 95),
            one("SupplyDrop", ModHave::Same("SupplyDrop".into()), 22, 40),
            one("Zombies", ModHave::Other("Zombies".into()), 61, 190),
        ],
        to_copy: Amount {
            files: 401,
            bytes: 1315 * MB,
        },
        parts: Vec::new(),
    }
}

/// The same pack with the names that the files of a real one have.
pub fn pack_look() -> PackLook {
    let mut l = look();
    l.mods.remove(1);
    let name = |m: &mut PackMod, name: &str, layer: &str| {
        m.name = name.into();
        m.layers = vec![layer.into()];
    };
    name(&mut l.mods[0], "merc2", "merc2");
    name(&mut l.mods[1], "randomops", "randomops");
    l.mods[1].title = Some("Random Ops".into());
    name(&mut l.mods[2], "overhaul", "supplydrop");
    l.mods[2].have = ModHave::Other("overhaul".into());
    l.mods[2].beside = Some("overhaul (pack)".into());
    name(&mut l.mods[3], "zombies", "zombies");
    l.mods[3].have = ModHave::Same("zombies".into());
    l
}

pub fn releases(newer: bool, own: bool) -> Look {
    let one = |tag: String, notes: &str| Release {
        url: format!(
            "https://github.com/{}/releases/tag/{tag}",
            rs3_launch::setup::releases::REPO
        ),
        name: tag.clone(),
        tag,
        published: "2026-12-15T08:00:00Z".into(),
        notes: notes.into(),
        prerelease: false,
        has_list: true,
    };
    Look {
        newer: newer.then(|| {
            let notes = "Faster loading:\r\n- Maps start in about half the time.\r\n- The first \
                         start of a mod no longer waits for its sounds.\r\n\r\nFixed:\r\n- The team \
                         stays behind you on stairs.\r\n- A pack folder on another drive is found \
                         again.";
            one("v99.5.0".into(), notes)
        }),
        own: own.then(|| {
            let notes = "The launcher:\n- Makes a mod profile of each mod in your Steam folder.\n- \
                         Vanilla stays as shipped.\n\nIn the game:\n- Smoother frame rates in \
                         large rooms.";
            one(format!("v{MINE}"), notes)
        }),
    }
}

pub fn last(failed: bool) -> LastCheck {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = now.as_secs();
    LastCheck {
        tried: Some(now),
        failed,
        answered: Some(now - if failed { 86_400 } else { 0 }),
        newest: MINE.into(),
    }
}

pub const OFFLINE: &str = "Could not reach the server: failed to look up address information";

pub fn on(layer: &str, mb: u64) -> Did {
    Did::Progress(Copied {
        layer: layer.into(),
        files_done: 150,
        files: 401,
        bytes_done: mb * MB,
        bytes: 1315 * MB,
        elapsed: Duration::from_secs(20),
    })
}

pub fn folder(names: &[&str]) -> Listing {
    let folder = |n: &&str| Folder {
        name: n.to_string(),
        path: format!("/data/player/Games/{n}").into(),
    };
    Listing {
        dir: Some("/data/player/Games".into()),
        folders: names.iter().map(folder).collect(),
        ..Listing::default()
    }
}

/// The places to start from; one of them is the folder that [`folder`] lists.
pub fn drives() -> Listing {
    let folders = ["Games", "Media"].map(|n| Folder {
        name: n.into(),
        path: format!("/data/player/{n}").into(),
    });
    Listing {
        folders: folders.into(),
        ..Listing::default()
    }
}

/// To the import of the pack, looked at already.
pub fn looked(d: &mut Desk, look: PackLook, free: u64) {
    d.click(Area::Add, 0);
    d.did(Did::Picked(rs3_launcher::folder_pick::Picked::Folder(
        PACK.into(),
    )));
    d.did(Did::Looked(Ok((look, Some(free * MB)))));
    d.state.input = d.from;
}

pub const KEYS: [&str; 28] = [
    "keys-reading",
    "keys-unreadable",
    "keys",
    "keys-mouse",
    "keys-list",
    "keys-amber",
    "keys-for-one",
    "keys-in-use",
    "keys-none",
    "keys-vanilla",
    "keys-not-complete",
    "keys-wait",
    "keys-refused",
    "keys-dialog",
    "keys-dialog-list",
    "keys-dialog-swap",
    "keys-dialog-window",
    "keys-saved",
    "keys-dialog-long",
    "keys-restore",
    "keys-restore-many",
    "keys-restore-many-ticked",
    "keys-restore-many-end",
    "window-restore-many",
    "keys-unreadable-dialog",
    "window",
    "window-free",
    "window-dialog",
];

fn keys_state(name: &str, from: Input) -> Desk {
    let folders = KeyFolders::default();
    let from = if name.ends_with("mouse") {
        Input::Mouse
    } else {
        from
    };
    let mut d = match name {
        "keys-reading" => {
            let mut d = Desk::new(facts(), from);
            d.page(Screen::Settings);
            d.acts(&[Act::Down; 3]);
            d.acts(&[Act::Right, Act::Down, Act::Down]);
            d
        }
        "keys-unreadable" => {
            folders.put("data/keys.json", "{");
            let mut view = folders.view();
            view.unreadable = Some(format!("{DATA}/keys.json: it is not complete"));
            keys_page(view, from)
        }
        "keys" | "keys-mouse" => {
            let mut d = keys_page(folders.view(), from);
            d.act(Act::Down);
            d
        }
        "keys-list" => {
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Up, Act::Activate, Act::Down]);
            d
        }
        // The gear menu's standard key has a use in the pack.
        "keys-amber" => {
            folders
                .choose(None, "SmartGunRose", "F7")
                .choose(Some(PLAIN), "SmartGunRose", "K");
            let mut d = keys_page(folders.view(), from);
            d.act(Act::Down);
            d
        }
        "keys-for-one" => {
            folders.choose(Some(CE), "SmartGunRose", "R over rmr");
            let mut d = keys_for(folders.view(), CE, from);
            d.act(Act::Down);
            d
        }
        "keys-in-use" => {
            folders.choose(None, "SmartGunRose", "J");
            let mut d = keys_for(folders.view(), CE, from);
            d.act(Act::Down);
            d
        }
        "keys-none" => {
            folders.choose(None, "SmartGunRose", "none");
            let mut d = keys_page(folders.view(), from);
            d.act(Act::Down);
            d
        }
        "keys-wait" | "keys-refused" => {
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Down, Act::Activate]);
            if name == "keys-refused" {
                d.press("RightMouse");
            }
            d
        }
        "keys-dialog" => {
            let mut d = keys_for(folders.view(), PLAIN, from);
            d.acts(&[Act::Down, Act::Activate]);
            d.press("R");
            d
        }
        "keys-dialog-list" | "keys-dialog-swap" | "keys-dialog-window" => {
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Down, Act::Activate]);
            d.press(match name {
                "keys-dialog-list" => "R",
                "keys-dialog-swap" => "F6",
                _ => "F10",
            });
            d
        }
        // The most that a question has to say.
        "keys-dialog-long" => {
            folders.put(
                "data/overlays/overhaul/Save/Profiles/user.ini",
                "[Engine.Input]\r\nB=Talk\r\nHome=Talk\r\nR=ToggleTeamHold\r\n",
            );
            folders.choose(Some(PLAIN), "SmartTeamRose", "B").choose(
                None,
                "RegroupOnMe",
                "R over ToggleTeamHold",
            );
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Down; 8]);
            d.act(Act::Activate);
            d.press("B");
            let text = d.state.dialog_view().text;
            assert!(text.ends_with("R is free for Team Hold again."), "{text}");
            d
        }
        "keys-saved" => {
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Down, Act::Activate]);
            d.press("F7");
            folders.choose(None, "SmartGunRose", "F7");
            let next = d.state.keys_saved(KeysSaved::Yes, folders.view());
            d.hear(next);
            d
        }
        "keys-restore" => {
            for (action, key) in [
                ("SmartGunRose", "B"),
                ("SmartGoRose", "none"),
                ("SmartGearRose", "NumPad0 over fov"),
                ("SmartRoe", "RightMouse"),
            ] {
                folders.choose(None, action, key);
            }
            folders.choose(Some(CE), "SmartRoe", "H");
            let mut d = keys_page(folders.view(), from);
            d.act(Act::Secondary);
            d
        }
        "keys-restore-many"
        | "keys-restore-many-ticked"
        | "keys-restore-many-end"
        | "window-restore-many" => {
            // Seven profiles, some with long names.
            for (name, title) in [
                ("iw2", "Iron Wrath with the new maps"),
                ("iw3", "Night missions without aim help"),
                ("iw4", "Training for new players"),
                ("iw5", "Zombies in the old harbour"),
            ] {
                let mut p = ModProfile::load(&folders.data(), PLAIN).unwrap();
                (p.name, p.title) = (name.into(), Some(title.into()));
                p.save(&folders.data()).unwrap();
                folders.put(
                    &format!("data/overlays/{name}/Save/Profiles/user.ini"),
                    "[Engine.Input]\r\nR=ToggleTeamHold\r\nNumPad4=Talk\r\nF6=Talk\r\nF10=Shot\r\n",
                );
                folders.choose(Some(name), "SmartTeamRose", "J over Talk");
            }
            folders.choose(None, "SmartGunRose", "R over ToggleTeamHold");
            if name == "window-restore-many" {
                folders.choose(None, "SmartGoRose", "F6 over Talk");
                folders.choose(None, "screenshot", "F6");
                folders.choose(None, "panel", "ScrollLock");
            } else {
                folders.choose(None, "SmartRoe", "none");
            }
            if name == "keys-restore-many-end" {
                for action in [
                    "SmartGearRose",
                    "SmartGoRose",
                    "SmartCommand",
                    "SmartRoseCancel",
                ] {
                    folders.choose(None, action, "none");
                }
            }
            let mut d = keys_page(folders.view(), from);
            if name == "window-restore-many" {
                d.acts(&[Act::Back, Act::Down, Act::Right]);
            }
            d.act(Act::Secondary);
            if name.ends_with("ticked") || name.ends_with("end") {
                d.act(Act::Secondary);
            }
            if name.ends_with("end") {
                // More lines than are shown at once, and the last of them in view.
                let lines = slint::Model::row_count(&d.state.dialog_view().lines);
                assert!(lines > 8, "{lines}");
                d.acts(&[Act::Down; 12]);
                assert_eq!(d.state.dialog_view().scroll as usize, lines - 8);
            }
            d
        }
        "keys-unreadable-dialog" => {
            let mut view = folders.view();
            view.unreadable = Some(format!("{DATA}/keys.json: it is not complete"));
            let mut d = keys_page(view, from);
            d.act(Act::Activate);
            d
        }
        "window" | "window-free" | "window-dialog" => {
            if name == "window-free" {
                folders.choose(None, "panel", "ScrollLock");
            }
            let mut d = keys_page(folders.view(), from);
            d.acts(&[Act::Back, Act::Down, Act::Right, Act::Down, Act::Down]);
            if name == "window-dialog" {
                d.act(Act::Activate);
                d.press("F6");
            }
            d
        }
        "keys-vanilla" => keys_for(folders.view(), VANILLA, from),
        "keys-not-complete" => keys_for(folders.view(), BROKEN, from),
        _ => panic!("no state {name}"),
    };
    d.state.input = from;
    d
}

pub fn page_state(name: &str, from: Input) -> Desk {
    match name {
        _ if KEYS.contains(&name) => keys_state(name, from),
        _ if MODS.contains(&name) => mods_state(name, from),
        _ if SETTINGS.contains(&name) => settings_state(name, from),
        _ => news_state(name, from),
    }
}

fn mods_state(name: &str, from: Input) -> Desk {
    let mut f = facts();
    match name {
        "mods-pack" | "mods-pack-remove" | "import-pack-newer" => f = pack_facts(),
        "mods-only-copy" | "mods-remove-only-copy" => f.profiles[1].only_copy = true,
        "mods-reading" => f = unread(f),
        "mods-unused" => f.unused = (3, 9_800 * MB),
        "mods-own-build" => f.own_build = true,
        "mods-hud-changed" => f.game_hud = GameFile::Changed,
        "mods-hud-changed-on" => {
            f.game_hud = GameFile::Changed;
            f.profiles[1].original_hud = true;
        }
        "mods-empty" => f.profiles.truncate(1),
        "mods-removed" | "mods-delete-now" => {
            f.removed = removed(&["Merc2", "Athena Sword"]);
        }
        _ => {}
    }
    let mouse = name.ends_with("mouse") || name == "import-system-window";
    let from = if mouse { Input::Mouse } else { from };
    let mut d = Desk::new(f.clone(), from);
    d.page(Screen::Mods);
    d.state.input = from;
    let copying = |d: &mut Desk| {
        looked(d, look(), 212_000);
        d.act(Act::Activate);
        d.answer("KEEP BOTH");
        d.did(on("merc2", 0));
        d.did(on("pmccommand", 420));
    };
    match name {
        "mods" | "mods-reading" | "mods-unused" | "mods-mouse" | "mods-only-copy"
        | "mods-own-build" | "mods-empty" | "mods-hud-changed" => {}
        "mods-hud" | "mods-hud-changed-on" => d.acts(&[Act::Right, Act::Up]),
        "mods-hud-on" => {
            d.acts(&[Act::Right, Act::Up, Act::Activate]);
            d.did(Did::HudSet(Ok(())));
        }
        "mods-hud-none" => d.click(Area::List, 1),
        "mods-pack" | "mods-pack-remove" => {
            d.click(Area::List, 5);
            if name == "mods-pack-remove" {
                d.click(Area::Preview, 2);
            }
        }
        "import-pack-newer" => {
            looked(&mut d, pack_look(), 212_000);
            d.act(Act::Activate);
        }
        "mods-tidying" => d.state.set_tidying(true),
        "mods-button" => d.acts(&[Act::Down, Act::Right, Act::Right]),
        "mods-made-again" => {
            d.act(Act::Secondary);
            d.state.typed("Overhaul");
            d.act(Act::Done);
            f.profiles[1].name = "Overhaul".into();
            d.state.set_facts(f);
            d.did(Did::Renamed(Ok("Overhaul".into())));
        }
        "mods-rename" => {
            d.act(Act::Secondary);
            d.state.typed("Community Edition De");
        }
        "mods-rename-taken" | "mods-rename-taken-mouse" => {
            d.act(Act::Secondary);
            d.state.typed("zombies");
        }
        "mods-remove" | "mods-remove-only-copy" => {
            d.click(Area::Preview, 2);
        }
        "mods-removed" | "mods-delete-now" => {
            d.click(Area::List, 5);
            d.click(Area::Table, 0);
            if name == "mods-delete-now" {
                d.click(Area::Preview, 1);
            }
        }
        "mods-plans-left" => {
            d.click(Area::Preview, 2);
            d.answer("REMOVE");
            d.did(Did::Removed(Ok(vec!["Peaks/Mine.pln".into()])));
        }
        "mods-not-renamed" => {
            d.act(Act::Secondary);
            d.state.typed("Overhaul");
            d.act(Act::Done);
            let why = format!("{DATA}/mod-profiles: Permission denied");
            d.did(Did::Renamed(Err(profiles::RenameError::Io(why))));
        }
        "import-folders" | "import-folders-denied" => {
            d.from = Input::Pad;
            d.state.input = Input::Pad;
            d.act(Act::Up);
            d.acts(&[Act::NextArea, Act::Activate]);
            d.did(Did::Listed(drives()));
            d.act(Act::Activate);
            let mut l = folder(&[
                "Backups",
                "Rainbow Six 3 Community Edition 2.6",
                "Screenshots",
            ]);
            if name == "import-folders-denied" {
                l.folders.clear();
                l.error = Some("This folder cannot be opened: Permission denied".into());
            }
            d.did(Did::Listed(l));
            d.act(Act::Down);
        }
        "import-system-window" => d.click(Area::Add, 0),
        "import-looking" | "import-cannot" => {
            d.click(Area::Add, 0);
            d.did(Did::Picked(rs3_launcher::folder_pick::Picked::Folder(
                PACK.into(),
            )));
            if name == "import-cannot" {
                let why = "There is no Mods folder with mods in it, and no System folder.";
                d.did(Did::Looked(Err(why.into())));
            }
        }
        "import-preview" => looked(&mut d, look(), 212_000),
        "import-short" => looked(&mut d, look(), 600),
        "import-nothing-new" => {
            let mut l = look();
            l.mods.retain(|m| matches!(m.have, ModHave::Same(_)));
            l.to_copy = Amount::default();
            looked(&mut d, l, 212_000);
        }
        "import-newer" => {
            looked(&mut d, look(), 212_000);
            d.act(Act::Activate);
        }
        "import-newer-only" => {
            let mut l = look();
            l.mods.retain(|m| m.name == "Zombies");
            looked(&mut d, l, 212_000);
            d.act(Act::Activate);
        }
        "import-copying" => copying(&mut d),
        "import-stop" => {
            copying(&mut d);
            d.act(Act::Back);
        }
        "import-stop-quit" => {
            copying(&mut d);
            assert!(!d.state.may_close());
        }
        "import-stopping" => {
            copying(&mut d);
            d.act(Act::Back);
            d.answer("STOP");
        }
        "import-done" | "import-done-renamed" | "import-done-left-out" => {
            copying(&mut d);
            let renamed = ["smart-target", "ect-fix"].map(|from| Renamed {
                from: from.into(),
                to: format!("{from}-2"),
            });
            d.did(Did::Imported(Ok(ImportReport {
                profiles: ["Merc2", "PMCCommand", "RandomOps", "Zombies (pack)"]
                    .map(String::from)
                    .into(),
                kept_profiles: vec!["SupplyDrop".into()],
                bytes_copied: 1315 * MB,
                renamed: if name == "import-done-renamed" {
                    renamed.into()
                } else {
                    Vec::new()
                },
                left_out: if name == "import-done-left-out" {
                    let links = (0..7).map(|i| format!("Plan/my link {i}")).collect();
                    vec![("Zombies (pack)".into(), links)]
                } else {
                    Vec::new()
                },
                ..ImportReport::default()
            })));
        }
        "import-stopped" | "import-full" => {
            copying(&mut d);
            let full = name == "import-full";
            d.did(Did::Imported(Err(SetupError {
                text: format!("writing {DATA}/mods/pmccommand/Maps/A.rsm: No space left on device"),
                stopped: !full,
                full,
                layer: Some("pmccommand".into()),
                made: vec!["Merc2".into()],
                ..SetupError::default()
            })));
        }
        _ => panic!("no state {name}"),
    }
    d.state.input = d.from;
    d
}

/// A file of the player's, with some settings of their own.
pub const TOML: &str = "# mine\nfov = 90\nsmaa = true\nfps_limit = 75\n";

/// What is known for Game speed mode.
fn speed_state(name: &str) -> Speed {
    let known = Speed {
        no_fast: name == "settings-speed-no-fast",
        ..Speed::default()
    };
    let last = |fast, why: Option<&str>| {
        let why = why.map(String::from);
        Some(Last { fast, why })
    };
    let twice = "direct mode ended 2 times without a report on this computer";
    let deaths = Deaths {
        counted: 2,
        ..Deaths::default()
    };
    match name {
        "settings-speed-refused" => Speed {
            // The longest one that the game writes, about.
            last: last(
                false,
                Some(
                    "the memory at 0x7c3a0000, which is for msvcp71.dll, is taken by \
                     C:\\Windows\\System32\\DriverStore\\FileRepository\\display.inf_amd64\\driver.dll",
                ),
            ),
            ..known
        },
        "settings-speed-crashed" => Speed {
            last: last(false, Some(twice)),
            deaths,
            ..known
        },
        "settings-speed-no-fast" => Speed {
            last: last(false, None),
            ..known
        },
        "settings-speed-forced-crashed" => Speed {
            last: last(false, Some(twice)),
            deaths,
            forced: Some(Choice::Auto),
            ..known
        },
        "settings-speed-forced" => Speed {
            last: last(false, None),
            forced: Some(Choice::Jit),
            ..known
        },
        _ => Speed {
            last: last(true, None),
            ..known
        },
    }
}

fn settings_state(name: &str, from: Input) -> Desk {
    let mut f = facts();
    f.settings = Ok(match name {
        "settings-no-file" => String::new(),
        _ => TOML.into(),
    });
    if name.starts_with("settings-unreadable") {
        f.settings = Err(format!("{DATA}/settings.toml is not UTF-8 text"));
    }
    f.speed = speed_state(name);
    let from = if name.ends_with("mouse") {
        Input::Mouse
    } else {
        from
    };
    let mut d = Desk::new(f, from);
    d.state.set_last_check(last(false));
    d.state.set_screen_size(Some((3840, 2160)));
    d.page(Screen::Settings);
    match name {
        "settings" | "settings-no-file" | "settings-mouse" | "settings-unreadable" => {}
        "settings-list" | "settings-list-mouse" => d.click(Area::More, 1),
        "settings-list-up" => {
            d.act(Act::Right);
            d.acts(&[Act::Down; 11]);
            d.act(Act::Activate);
        }
        "settings-row" => {
            d.act(Act::Right);
            d.acts(&[Act::Down; 4]);
        }
        "settings-saved" | "settings-not-saved" => {
            d.act(Act::Right);
            d.acts(&[Act::Down; 4]);
            d.act(Act::Right);
            d.state.settings_saved(if name == "settings-saved" {
                Ok(TOML.replace("90", "95"))
            } else {
                Err(format!("{DATA}/settings.toml: Permission denied"))
            });
        }
        "settings-gameplay" => d.acts(&[Act::Down, Act::Right]),
        "settings-speed-list" => d.acts(&[Act::Down, Act::Right, Act::Down, Act::Activate]),
        _ if name.starts_with("settings-speed") => d.acts(&[Act::Down, Act::Right, Act::Down]),
        "settings-mouse-page" => d.acts(&[Act::Down, Act::Down, Act::Right]),
        "settings-snap" => d.acts(&[Act::Down, Act::Down, Act::Right, Act::Down]),
        "settings-controller" => {
            d.acts(&[Act::Down; 5]);
            d.act(Act::Right);
            d.acts(&[Act::Down; 4]);
        }
        "settings-launcher" => {
            d.acts(&[Act::Down; 6]);
            d.act(Act::Right);
        }
        "settings-restore" => d.act(Act::Secondary),
        "settings-unreadable-dialog" => d.acts(&[Act::Right, Act::Right]),
        _ => panic!("no state {name}"),
    }
    d.state.input = from;
    d
}

fn news_state(name: &str, from: Input) -> Desk {
    let mut f = facts();
    f.update_check = name != "news-check-off" && name != "news-not-saved";
    let mut d = Desk::new(f, from);
    d.state.set_last_check(last(false));
    d.page(Screen::News);
    match name {
        "news-checking" | "news-check-off" => {}
        "news-newer" => d
            .state
            .releases_checked(Ok(releases(true, true)), last(false)),
        "news-uptodate" => d
            .state
            .releases_checked(Ok(releases(false, true)), last(false)),
        "news-uptodate-unknown" => {
            d.state
                .releases_checked(Ok(releases(false, false)), last(false));
        }
        "news-updated" | "news-home-updated" => {
            let from = "0.9.0-pre.1".into();
            d.state.set_before(Some(Before::Updated { from }));
            d.state
                .releases_checked(Ok(releases(false, true)), last(false));
            if name == "news-home-updated" {
                d.page(Screen::Home);
            }
        }
        "news-by-hand" | "news-home-by-hand" => {
            d.state.set_before(Some(Before::ByHand(BY_HAND.into())));
            d.state.set_previous(previous(BEFORE));
            d.state
                .releases_checked(Ok(releases(true, true)), last(false));
            if name == "news-home-by-hand" {
                d.page(Screen::Home);
            }
        }
        _ if name.contains("-back") => back_state(&mut d, name),
        _ if name.starts_with("news-update") => {
            d.state
                .releases_checked(Ok(releases(true, true)), last(false));
            d.state.update_looked(match name {
                "news-update-cannot" => Err(IN_USE.into()),
                "news-update-folder" => Err(format!(
                    "The launcher cannot write in its own folder, {PACK}/Tools/Open-R63 of the \
                     whole family/open-r63-v1.0.0-pre.2-linux-x86_64."
                )),
                _ => Ok(()),
            });
            update_state(&mut d, name);
        }
        "news-offline" => d.state.releases_checked(Err(OFFLINE.into()), last(true)),
        "news-not-saved" => {
            let why = format!("{DATA}/setup.json could not be written: Permission denied");
            let next = d.state.update_check_saved(true, Err(why));
            d.hear(next);
        }
        _ => panic!("no state {name}"),
    }
    d.state.input = from;
    d
}

/// What `rs3-launch` says of a journal that cannot be read.
pub const BY_HAND: &str = "The journal of an update cannot be read. The files that it replaced are kept in \
    open-r63-update/old, beside the launcher. Download Open-R63 again, unpack the whole of it into a new \
    folder and start that one. Keep the folder open-r63-update until it runs. As long as it is there, this launcher does \
    not update.";

pub const IN_USE: &str = "A game that was started from this folder is running. Quit it first.";

/// The version before the running one, and the newest one of [`releases`].
pub const BEFORE: &str = "0.0.9-pre.12";
pub const NEWEST: &str = "99.5.0";

pub fn previous(kept: &str) -> Previous {
    let left = Some(kept.to_string()).filter(|v| v == NEWEST);
    let kept = Some(kept.into());
    Previous { kept, left }
}

fn back_state(d: &mut Desk, name: &str) {
    let went = name == "news-went-back";
    d.state
        .releases_checked(Ok(releases(went, true)), last(false));
    if went {
        d.state.set_previous(previous(NEWEST));
        d.state.update_looked(Ok(()));
        return;
    }
    d.state.set_previous(previous(BEFORE));
    if name == "news-back-off" {
        d.act(Act::Right);
        d.act(Act::Down);
        d.act(Act::Activate);
        d.state.update_check_saved(false, Ok(()));
        d.act(Act::PrevArea);
        return;
    }
    if name == "news-back" {
        return;
    }
    d.act(Act::Right);
    if name == "news-back-focus" {
        return;
    }
    d.act(Act::Activate);
    if name == "news-back-runs" {
        d.state.update_step(Step::Swap);
    } else if name == "news-back-halfway" {
        let why = "rs3 is missing.".into();
        d.state.update_failed(Failure::NotBack(why));
    } else {
        let why = format!("{BEFORE} did not open its window.");
        d.state.update_failed(Failure::Kept(why));
    }
}

fn update_state(d: &mut Desk, name: &str) {
    if matches!(
        name,
        "news-update" | "news-update-cannot" | "news-update-folder"
    ) {
        return;
    }
    if name == "news-update-waits" {
        d.state.set_tidying(true);
        return;
    }
    d.act(Act::Activate);
    let (done, total) = (61 * MB, 148 * MB);
    d.state.update_step(match name {
        "news-update-restarts" | "news-update-stays" => Step::Restart,
        _ => Step::Download { done, total },
    });
    match name {
        "news-update-stopping" => d.act(Act::Activate),
        "news-update-stays" => d.act(Act::AskQuit),
        "news-update-failed" => {
            let why = "The update has stopped: security software blocked open-r63.exe. \
                       Look at what it says about the file, or tell the project about it.";
            d.state.update_failed(Failure::Kept(why.into()));
        }
        "news-update-halfway" => {
            let why = "open-r63.exe could not be put back: Permission denied";
            d.state.update_failed(Failure::NotBack(why.into()));
        }
        _ => {}
    }
}

/// The folder of a file in the player's data.
pub fn in_data(rel: &str) -> PathBuf {
    PathBuf::from(DATA).join(rel)
}
