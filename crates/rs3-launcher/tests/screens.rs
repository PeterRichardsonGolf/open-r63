//! Draws the screens on the processor, with no display and no game files, and looks at them.
//!
//! With `OPEN_R63_SHOTS` set to a folder every state is also written there as a `.ppm` picture,
//! with the art and the font of `RS3_GAME_DIR` when that is set too. Such pictures show the
//! game's art, so they never go into the repository.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::launcher::Ended;
use rs3_launch::launcher::profiles::RepairError;
use rs3_launch::launcher::report::{Report, Run};
use rs3_launch::setup::run::{Amount, Have, PlannedProfile, Preview};
use rs3_launcher::app::{Pictures, Screen, View};
use rs3_launcher::facts::{Facts, Layer, NewRelease, Profile, Trouble, VANILLA};
use rs3_launcher::setup_flow::Stage;
use rs3_launcher::state::{Act, Effect, Input, PadKind, PadNow, State};
use rs3_launcher::ui;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError, Rgb8Pixel};
use ue_package::Rgba;

mod page_states;
mod setup_states;
use page_states::{KEYS, MODS, NEWS, SETTINGS, page_state};
use setup_states::{SETUP, setup_state};

struct NoDisplay(Rc<MinimalSoftwareWindow>);

impl Platform for NoDisplay {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(CLOCK.get())
    }
}

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    view: View,
}

thread_local! {
    /// The time that the animations see, in milliseconds.
    static CLOCK: Cell<u64> = const { Cell::new(0) };
    /// A test runs on a thread of its own, and a thread has one window.
    static BENCH: RefCell<Option<Rc<Bench>>> = const { RefCell::new(None) };
}

fn bench() -> Rc<Bench> {
    BENCH.with_borrow_mut(|b| {
        b.get_or_insert_with(|| {
            let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            slint::platform::set_platform(Box::new(NoDisplay(window.clone()))).unwrap();
            let view = View::new().unwrap();
            view.app.show().unwrap();
            Rc::new(Bench { window, view })
        })
        .clone()
    })
}

/// The window of `w` by `h` with this on it, when nothing on it moves any more.
fn shot(screen: Screen, state: &mut State, w: u32, h: u32) -> Rgba {
    // Only the end of Setup has something that moves.
    if screen == Screen::Setup && state.setup().stage() == Stage::Done {
        draw(screen, state, w, h);
        CLOCK.set(CLOCK.get() + 1000);
    }
    draw(screen, state, w, h)
}

fn setup_shot(name: &str, from: Input, w: u32, h: u32) -> Rgba {
    shot(Screen::Setup, &mut setup_state(name, from).state, w, h)
}

/// Every state of the Mods, Settings and News pages.
fn pages() -> impl Iterator<Item = &'static str> {
    MODS.into_iter().chain(SETTINGS).chain(KEYS).chain(NEWS)
}

fn page_shot(name: &str, w: u32, h: u32) -> Rgba {
    page_opened(&mut page_state(name, Input::Pad), w, h)
}

/// A page as it is a moment after it opened.
fn page_opened(d: &mut page_states::Desk, w: u32, h: u32) -> Rgba {
    bench().view.app.invoke_scroll_page(0.0);
    draw(d.state.screen, &mut d.state, w, h);
    draw(d.state.screen, &mut d.state, w, h)
}

fn draw(screen: Screen, state: &mut State, w: u32, h: u32) -> Rgba {
    let b = bench();
    state.screen = screen;
    state.set_stacked(rs3_launcher::scale::stacked(w as f32, h as f32));
    b.window.set_size(PhysicalSize::new(w, h));
    b.view.show(state);
    slint::platform::update_timers_and_animations();
    let mut px = vec![Rgb8Pixel::default(); (w * h) as usize];
    b.window.request_redraw();
    assert!(b.window.draw_if_needed(|r| {
        r.render(&mut px, w as usize);
    }));
    Rgba {
        w,
        h,
        px: px.iter().flat_map(|p| [p.r, p.g, p.b, 255]).collect(),
    }
}

/// Noon of a day in December 2026.
fn december(day: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_787 + day) * 86_400 + 43_200)
}

/// The profiles of the design's pictures.
fn facts() -> Facts {
    let profile = |name: &str, what: &str, plans, last: Option<u64>| Profile {
        name: name.into(),
        what: what.into(),
        made: Some("Your Steam folder, 14 Dec 2026".into()),
        source: "your Steam folder".into(),
        plans,
        key_binds: true,
        last_played: last.map(december),
        ..Profile::default()
    };
    let base = "Community Edition base";
    let mut profiles = vec![
        profile(
            VANILLA,
            "Raven Shield 1.60 (build 412) as shipped",
            31,
            Some(16),
        ),
        profile(
            "Community Edition",
            &format!("{base} + Overhaul"),
            34,
            Some(16),
        ),
        profile("Elite Counter-Terror", "Elite Counter-Terror", 31, Some(15)),
        profile("Iron Wrath", "Iron Wrath", 31, None),
        profile("Zombies", &format!("{base} + Zombies"), 31, None),
        profile("SupplyDrop", &format!("{base} + SupplyDrop"), 33, Some(15)),
    ];
    profiles[0].made = Some("Your Steam folder (read in place)".into());
    let layer = |title: &str, files| Layer {
        title: title.into(),
        files,
        ..Layer::default()
    };
    profiles[1].layers = vec![layer(base, 316), layer("Overhaul", 96)];
    Facts {
        set_up: true,
        game_dir: "/mnt/games/SteamLibrary/steamapps/common/Rainbow Six 3 Gold".into(),
        profiles,
        last_profile: Some("Community Edition".into()),
        vanilla_ready: true,
        release: Some(NewRelease {
            version: "0.5.0".into(),
            date: "15 Dec 2026".into(),
        }),
        ..Facts::default()
    }
}

/// Every state of Home, by the name of its picture.
const HOME: [&str; 30] = [
    "home",
    "home-pack",
    "home-reading",
    "home-tidying",
    "home-mouse",
    "home-vanilla-only",
    "home-vanilla-blocked",
    "home-folder-changed",
    "home-quit-confirm",
    "error-folder-gone-home",
    "error-folder-gone-check",
    "error-folder-gone-play",
    "error-profile-wont-start",
    "error-repair-source-gone",
    "crashed",
    "crashed-looking",
    "already-running",
    "could-not-start",
    "no-graphics-driver",
    "graphics-lost",
    "changed-files",
    "pad-not-in-game",
    "pad-not-in-game-shapes",
    "report",
    "report-first",
    "report-making",
    "report-ready",
    "report-ready-left-out",
    "report-form",
    "report-failed",
];

/// The player writes a name, over the Mods page.
const WRITING: [&str; 7] = [
    "keyboard",
    "keyboard-shapes",
    "keyboard-done",
    "keyboard-empty",
    "keyboard-keys",
    "keyboard-mouse",
    "name-without-keyboard",
];

fn state(name: &str) -> State {
    let mut f = facts();
    let blocked = |f: &mut Facts| {
        f.vanilla_ready = false;
        f.last_profile = Some(VANILLA.into());
        f.changed_files = (1..=18)
            .map(|i| format!("Textures/Changed_{i:02}.utx"))
            .collect();
    };
    match name {
        "home-reading" => {
            f.release = None;
            f = page_states::unread(f);
        }
        "home-pack" => f = page_states::pack_facts(),
        "home-vanilla-only" => {
            f.profiles.truncate(1);
            f.last_profile = None;
        }
        "home-vanilla-blocked" | "changed-files" => blocked(&mut f),
        "home-folder-changed" => {
            f.folder_changed = true;
            f.new_mods = vec!["Zombies 2".into(), "Merc2".into()];
        }
        "error-folder-gone-home" | "error-folder-gone-check" | "error-folder-gone-play" => {
            f.game_missing = true
        }
        "error-profile-wont-start" | "error-repair-source-gone" => {
            f.last_profile = Some("Iron Wrath".into());
            let t = Trouble {
                damaged: vec!["System/IronWrath.u".into()],
                report: Some("crash.txt".into()),
                ..Trouble::default()
            };
            f.trouble = Some(("Iron Wrath".into(), t));
        }
        _ => {}
    }
    let mut s = State::new(f.clone());
    s.input = Input::Pad;
    let crash = Ended::Crashed {
        report: Some("crash.txt".into()),
        session: None,
        reached_menu: true,
    };
    let name_of = "Community Edition";
    match name {
        "home-mouse" => s.input = Input::Mouse,
        "home-quit-confirm" => drop(s.act(Act::AskQuit, Input::Pad)),
        "error-folder-gone-check" => {
            s.act(Act::Right, Input::Pad);
            s.act(Act::Right, Input::Pad);
        }
        "error-folder-gone-play" => {
            s.click(ui::Area::Play, 0);
            s.input = Input::Pad;
        }
        "error-repair-source-gone" => s.repaired("Iron Wrath", f, Err(RepairError::SourceGone)),
        "crashed" => s.ended(name_of, crash),
        "crashed-looking" => {
            let crash = Ended::Crashed {
                report: Some("crash.txt".into()),
                session: None,
                reached_menu: false,
            };
            s.ended("Iron Wrath", crash);
            s.act(Act::Back, Input::Pad);
        }
        "home-tidying" => s.set_tidying(true),
        "already-running" => {
            // The pads are the game's while it runs.
            s.pad_unplugged();
            s.ended(name_of, Ended::AlreadyRunning);
        }
        "could-not-start" => {
            let why = "The program that runs the game is missing: /opt/open-r63/rs3. Unpack the \
                       whole download again.";
            s.ended(name_of, Ended::CouldNotStart(why.into()));
        }
        // As long as they get.
        "no-graphics-driver" => {
            let why = "The game cannot start: your graphics card (AMD Radeon RX 7900 XTX (RADV \
                       NAVI31), driver radv Mesa 26.3.1-arch1.3) or its driver lacks something \
                       that the game needs. Install or update the driver of your graphics card \
                       together with its Vulkan package, then restart the computer. If that does \
                       not help, the card is too old for the game.";
            s.ended(name_of, Ended::CouldNotStart(why.into()));
        }
        "graphics-lost" => {
            let why = "The game had to stop: your graphics card (AMD Radeon RX 7900 XTX (RADV \
                       NAVI31), driver radv Mesa 26.3.1-arch1.3) stopped responding. This can \
                       happen when its driver is updated, when the computer wakes from sleep, or \
                       when the card gets too hot. Start the game again. If it happens often, \
                       install the newest driver.";
            s.ended(name_of, Ended::GraphicsLost(why.into()));
        }
        "changed-files" => drop(s.act(Act::Secondary, Input::Pad)),
        _ if name.starts_with("report") => reported(&mut s, name),
        "pad-not-in-game" | "pad-not-in-game-shapes" => {
            s.pad_used(PadNow {
                kind: if name.ends_with("shapes") {
                    PadKind::PlayStation
                } else {
                    PadKind::Other
                },
                game_supports: false,
            });
            s.act(Act::Activate, Input::Pad);
        }
        _ if WRITING.contains(&name) => {
            if name == "keyboard-shapes" {
                s.pad_used(PadNow {
                    kind: PadKind::PlayStation,
                    game_supports: true,
                });
            }
            if name == "name-without-keyboard" {
                s.input = Input::Keys;
            }
            s.screen = Screen::Mods;
            s.act(Act::Secondary, s.input);
            s.typed("Community Edition De");
            if name != "keyboard-keys" && name != "name-without-keyboard" {
                s.input = Input::Pad;
            }
            if name == "keyboard-done" {
                // On DONE, in either layout. With no text it does nothing there.
                let text = s.typed("").to_string() + "Community Edition De";
                let keys = s.entry_view().keys;
                let done = keys.iter().position(|k| k.label == "DONE");
                s.click(ui::Area::Key, done.expect("DONE"));
                s.typed(&text);
                s.input = Input::Pad;
            } else if name == "keyboard-empty" {
                s.click(ui::Area::Clear, 0);
                s.input = Input::Pad;
            } else if name == "keyboard-keys" {
                s.typed("Community Edition De");
            } else if name == "keyboard-mouse" {
                s.pointer();
            }
        }
        _ => {}
    }
    s
}

/// The windows of a bug report.
fn reported(s: &mut State, name: &str) {
    s.act(Act::Report, Input::Pad);
    if name == "report-first" {
        return;
    }
    let run = |name: &str, when: &str, crashed| Run {
        name: name.into(),
        when: when.into(),
        crashed,
    };
    s.runs_read(vec![
        run("20261231-062027-2", "31 Dec 2026, 06:20", true),
        run("20261230-180000-1", "30 Dec 2026, 18:00", false),
    ]);
    if name == "report" {
        return;
    }
    s.act(Act::Activate, Input::Pad);
    if name == "report-making" {
        return;
    }
    if name == "report-failed" {
        let why = "The zip could not be written to /data/player/rs3/reports: No space left on device.";
        return s.report_made(1, Err(why.into()));
    }
    let files = [
        ("report.txt", 2_100),
        ("launcher.log", 41_000),
        ("launcher.log.old", 262_000),
        ("settings.toml", 700),
        ("session/crash.txt", 38_000),
        ("session/game-log.txt", 2_400_000),
        ("session/events.jsonl", 4_700_000),
        ("session/live.json", 61_000),
        ("session/mem.csv", 190_000),
        ("session/dt.txt", 1_100_000),
        ("session/RavenShield.log", 553_000),
    ];
    let mut files: Vec<(String, u64)> = files.map(|(n, size)| (n.into(), size)).into();
    let mut left_out = Vec::new();
    if name == "report-ready-many" {
        let why = "something personal may still be in it";
        left_out.extend((1..17).map(|n| (format!("session/part-{n}.txt"), why.into())));
    }
    if name == "report-ready-left-out" {
        left_out.push((files.remove(7).0, "it is damaged".to_string()));
        left_out.push((files.remove(5).0, "something personal may still be in it".into()));
        left_out.push((files.remove(1).0, "it is no text".into()));
    }
    let made = Report {
        zip: "/data/player/rs3/reports/open-r63-report-20261231-063000.zip".into(),
        size: 1_310_000,
        files,
        left_out,
        // As long as one of a real computer.
        form: "https://github.com/x/y/issues/new?template=bug_report.yml&version=0.1.0-pre.2%20%28abc1234%29\
            &platform=Linux%20%28x86-64%20PC%29&platform-details=Linux%20%28x86-64%20PC%29%3A%20Example%20Linux%204%2C\
            %20Example%205%20Processor%2C%208%20threads%2C%20Example%20Graphics%206000%2C%20driver%20Example%2032.0.1%2C\
            %20over%20Vulkan%2C%20screen%202560%20x%201440"
            .into(),
    };
    s.report_made(1, Ok(made));
    if name == "report-form" {
        s.act(Act::Right, Input::Pad);
        s.act(Act::Activate, Input::Pad);
    }
}

/// A game folder with a made-up menu picture: a red band, a grey disc and a dark ground.
fn made_up_game() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let folder = d.path().join("Backgrounds/option");
    std::fs::create_dir_all(&folder).unwrap();
    let tga = |colour: &dyn Fn(i32, i32) -> [u8; 3]| {
        let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        out.extend([640u16, 480].iter().flat_map(|v| v.to_le_bytes()));
        out.extend([24, 0x20]);
        for y in 0..480 {
            for x in 0..640 {
                let [r, g, b] = colour(x, y);
                out.extend([b, g, r]);
            }
        }
        out
    };
    let menu = tga(&|x, y| {
        let r = f64::from((x - 176).pow(2) + (y - 172).pow(2)).sqrt();
        match () {
            _ if r < 130.0 => [150, 150, 150],
            _ if (19..119).contains(&y) => [120, 10, 20],
            _ => [20, 24, 40],
        }
    });
    std::fs::write(d.path().join("Backgrounds/main_menu_02.tga"), menu).unwrap();
    // Two white lines, and the map that goes on below them.
    let stripes = tga(&|_, y| match y - 3 {
        12 | 44 => [255, 255, 255],
        0..49 => [90, 90, 110],
        _ => [20, 24, 40],
    });
    std::fs::write(folder.join("option_bg.tga"), stripes).unwrap();
    d
}

fn at(p: &Rgba, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * p.w + x) * 4) as usize;
    [p.px[i], p.px[i + 1], p.px[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], by: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by)
}

const CYAN: [u8; 3] = [0x81, 0xD1, 0xEF];
const AMBER: [u8; 3] = [0xF0, 0xB8, 0x5C];

/// Columns of the rows `y` with a pixel of about this colour, first and last.
fn columns(
    p: &Rgba,
    x: std::ops::Range<u32>,
    y: std::ops::Range<u32>,
    c: [u8; 3],
) -> Option<(u32, u32)> {
    let has = |x: &u32| y.clone().any(|y| near(at(p, *x, y), c, 12));
    let first = x.clone().find(has)?;
    Some((first, x.rev().find(has)?))
}

#[test]
fn the_boxes_of_home_are_the_ones_of_the_design() {
    // The design's table at u = 1, for a window of W by H design pixels: list, preview, help, PLAY.
    let wide = |w: f32, h: f32| {
        let list = [40.0, 172.0, 392.0, h - 124.0 - 172.0];
        let play = [w - 40.0 - 232.0, h - 106.0, 232.0, 54.0];
        (list, 452.0, [190.0, w - 40.0 - 254.0 - 190.0], play)
    };
    for (w, h) in [
        (1280, 720),
        (1280, 800),
        (1920, 1080),
        (2560, 1440),
        (3440, 1440),
    ] {
        shot(Screen::Home, &mut state("home"), w, h);
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let (list, preview, help, play) = wide(w as f32 / u, h as f32 / u);
        let want: Vec<f32> = [&list[..], &[preview], &help, &play].concat();
        let got: Vec<f32> = bench().view.app.get_boxes().iter().collect();
        for (i, (g, v)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g.fract(), 0.0, "{w}x{h}: box {i} is not on a whole pixel");
            assert!(
                (g - v * u).abs() <= 1.0,
                "{w}x{h}: box {i} is {g}, not {}",
                v * u
            );
        }
    }
    shot(Screen::Home, &mut state("home"), 390, 844);
    let got: Vec<f32> = bench().view.app.get_boxes().iter().collect();
    // Six rows, one of them open: 30 + 5 * 50 + 139 + 16.
    assert_eq!(got[..4], [14.0, 134.0, 362.0, 435.0]);
    assert_eq!(got[7..], [14.0, 752.0, 362.0, 58.0]);
}

#[test]
fn the_brackets_are_around_what_has_the_focus() {
    let p = shot(Screen::Home, &mut state("home"), 1280, 720);
    // The second row: 172 + 30 + 8 + 46 + 3, 8 in from the panel; the brackets 4 outside.
    let (x, y) = (48 - 4, 259 - 4);
    for (dx, dy) in [(0, 0), (11, 2), (2, 11)] {
        assert_eq!(at(&p, x + dx, y + dy), CYAN);
    }
    assert!(!near(at(&p, x + 12, y), CYAN, 40) && !near(at(&p, x + 3, y + 3), CYAN, 40));
    let right = 40 + 392 - 8 + 4 - 1;
    assert_eq!(at(&p, right, y + 40 + 8 - 1), CYAN);

    let p = shot(Screen::Home, &mut state("home-mouse"), 1280, 720);
    assert!(!near(at(&p, x, y), CYAN, 40), "none for the pointer");
    let p = shot(Screen::Home, &mut state("home-quit-confirm"), 1280, 720);
    assert!(!near(at(&p, x, y), CYAN, 40), "none under a dialog");
    // The list's selected row, on the Mods page.
    let has_brackets = |name: &str| {
        let p = shot(Screen::Mods, &mut state(name), 1280, 720);
        (0..720 - 44).any(|y| (40..59).any(|x| near(at(&p, x, y), CYAN, 12)))
    };
    let open = |name: &str| (has_brackets(name), name.to_string());
    assert_eq!(open("home"), (true, "home".into()));
    for name in ["home-quit-confirm", "keyboard"] {
        assert_eq!(open(name), (false, name.into()));
    }
}

/// In the one-column layout the list scrolls to what has the focus, its buttons too.
#[test]
fn what_has_the_focus_in_the_list_is_all_in_view() {
    for (w, h) in [(390, 844), (390, 640), (1000, 700)] {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let mut seen = Vec::new();
        for name in HOME {
            let mut s = state(name);
            s.input = Input::Pad;
            use Act::{Back, NextArea, Right, Up};
            let walk = [
                Right, Right, Right, Back, NextArea, NextArea, NextArea, Up, Up, Up, Up,
            ];
            for act in walk {
                let p = shot(Screen::Home, &mut s, w, h);
                let f = s.focus();
                // From the brackets' first row to their last.
                let high = match f.area {
                    ui::Area::List => 133.0 + 8.0,
                    ui::Area::Add | ui::Area::Preview => 38.0 + 10.0,
                    _ => 0.0,
                };
                if high > 0.0 {
                    seen.push((f.area, f.index));
                    let list: Vec<f32> = bench().view.app.get_boxes().iter().collect();
                    let (x, y, right) =
                        (list[0] as u32, list[1] as u32, (list[0] + list[2]) as u32);
                    let has = |y: &u32| (x + 1..right - 1).any(|x| near(at(&p, x, *y), CYAN, 12));
                    let mut rows = (y + (30.0 * u) as u32..y + list[3] as u32 - 1).filter(has);
                    let first = rows.next().unwrap_or(0);
                    let last = rows.next_back().unwrap_or(0);
                    let drawn = (last + 1).saturating_sub(first) as f32;
                    assert!(
                        (drawn - high * u).abs() <= if u == 1.0 { 0.0 } else { 2.0 },
                        "{name} at {w}x{h}: {:?} {} is at {first}..={last}",
                        f.area,
                        f.index
                    );
                }
                s.act(act, Input::Pad);
            }
        }
        for want in [
            (ui::Area::List, 0),
            (ui::Area::Add, 0),
            (ui::Area::Preview, 0),
            (ui::Area::Preview, 1),
            (ui::Area::Preview, 2),
        ] {
            assert!(
                seen.contains(&want),
                "{w}x{h}: {want:?} never had the focus"
            );
        }
    }
}

/// The whole of the text dialog is on the screen, and the brackets are around the key.
#[test]
fn the_keyboard_fits_every_window() {
    // The left and right edge of the box and the height of the keys, in design pixels.
    for (w, h, side) in [
        (1280, 720, 320.0),
        (1280, 800, 320.0),
        (3440, 1440, 540.0),
        (390, 844, 14.0),
        (390, 640, 14.0),
        (1000, 700, 0.0),
    ] {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let p = shot(Screen::Mods, &mut state("keyboard-done"), w, h);
        // DONE is the last key: its brackets are 4 outside of the box's content.
        let (first, last) = columns(&p, w / 4..w, h / 2..h, CYAN).expect("brackets");
        if side > 0.0 {
            let right = w as f32 - (side + 24.0 - 4.0) * u;
            assert!(
                (last as f32 + 1.0 - right).abs() <= 1.0,
                "{w}x{h}: {last}, not {right}"
            );
        }
        assert!(first > w / 4 && last < w - 1, "{w}x{h}");
        // Under the keys there is room for one more line, above the hint row.
        let rows: Vec<u32> = (h / 2..h)
            .filter(|y| near(at(&p, last, *y), CYAN, 12))
            .collect();
        let bottom = *rows.last().unwrap() as f32;
        assert!(
            bottom + (24.0 + 21.0) * u < h as f32 - 44.0 * u,
            "{w}x{h}: {bottom}"
        );
    }
    // DONE is grey without a name.
    for (w, h) in [(1280, 720), (390, 844)] {
        let brightest = |name: &str| {
            let u = rs3_launcher::scale::unit(w as f32, h as f32);
            let p = shot(Screen::Mods, &mut state("keyboard-done"), w, h);
            let (left, right) = columns(&p, w / 4..w, h / 2..h, CYAN).expect("brackets");
            let last = (h / 2..h).rev().find(|y| near(at(&p, right, *y), CYAN, 12));
            let (last, inside) = (last.expect("brackets"), (8.0 * u) as u32);
            let p = shot(Screen::Mods, &mut state(name), w, h);
            // The word, left of the button's sign.
            let xs = left + inside..left + (right - left) / 2;
            xs.flat_map(|x| (last - 3 * inside..last - inside).map(move |y| (x, y)))
                .map(|(x, y)| at(&p, x, y)[0])
                .max()
        };
        assert!(brightest("keyboard") > Some(220), "{w}x{h}");
        assert!(brightest("keyboard-empty") < Some(170), "{w}x{h}");
    }
    // The caret is behind the name, also when the name is longer than the field.
    for (w, h, field) in [(1280, 720, 346..832), (390, 844, 40..249)] {
        // It blinks: half a second on, half a second off.
        let seen = (0..15).any(|_| {
            let p = shot(Screen::Mods, &mut state("keyboard"), w, h);
            let y = (0..h).find(|y| near(at(&p, field.start + 40, *y), CYAN, 12));
            let y = y.expect("the field's frame") + 22;
            let white = |x: u32| (y - 9..y + 9).all(|y| at(&p, x, y)[0] > 150);
            let seen = field.clone().any(white);
            if !seen {
                std::thread::sleep(Duration::from_millis(100));
            }
            seen
        });
        assert!(seen, "{w}x{h}: no caret");
    }
}

#[test]
fn a_long_name_is_cut_and_its_tag_gets_short() {
    // The amber frame of the row's tag, first and last column.
    let tag = |name: &str, profiles: usize| {
        let mut s = state("home-vanilla-blocked");
        let mut f = s.facts().clone();
        f.profiles.truncate(profiles);
        f.trouble = Some((name.into(), Trouble::default()));
        f.last_profile = Some(name.into());
        f.profiles[1].name = name.into();
        s = State::new(f);
        s.input = Input::Mouse;
        let p = shot(Screen::Home, &mut s, 1280, 720);
        let y = 256..302;
        let (first, last) = columns(&p, 41..430, y.clone(), AMBER).expect("a tag");
        // The name ends 14 before the tag, and nothing is drawn between them.
        let quiet = at(&p, first - 4, y.start + 10);
        for x in first - 12..first - 1 {
            for y in y.start + 8..y.end - 8 {
                assert!(
                    near(at(&p, x, y), quiet, 25),
                    "{name}: something at {x},{y}"
                );
            }
        }
        (first, last)
    };
    let long = tag("Zombies", 6);
    let short = tag("A profile with quite a long name", 6);
    let longest = tag(
        "A profile with a name that no list has the room for at all",
        6,
    );
    assert_eq!(long.1, 424 - 10 - 1, "it ends 10 inside the row");
    assert!(
        short.0 > long.0 + 20 && short.1 == long.1,
        "{long:?} {short:?}"
    );
    assert_eq!(longest, short, "the name gives way, the tag stays");
}

#[test]
fn every_state_is_drawn_at_every_size() {
    let art = Pictures::load(made_up_game().path());
    assert!(art.art.is_some());
    bench().view.set_pictures(art);
    for (w, h) in [
        (1280, 720),
        (1280, 800),
        (390, 844),
        (1000, 700),
        (3440, 1440),
    ] {
        let plain = shot(Screen::Home, &mut state("home"), w, h);
        // The ground has the made-up band's red at the left of the logo.
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let red = at(&plain, 8, (50.0 * u) as u32);
        assert!(red[0] > 80 && red[1] < 50, "{w}x{h}: {red:?}");
        for name in &HOME[1..] {
            let p = shot(Screen::Home, &mut state(name), w, h);
            assert_ne!(p.px, plain.px, "{name} at {w}x{h} looks like Home");
        }
        let mut seen = vec![shot(Screen::Mods, &mut state("home"), w, h).px];
        for name in WRITING {
            let p = shot(Screen::Mods, &mut state(name), w, h).px;
            assert!(!seen.contains(&p), "{name} at {w}x{h} looks like another");
            seen.push(p);
        }
        for name in SETUP {
            let p = setup_shot(name, Input::Pad, w, h).px;
            let same = seen.contains(&p);
            assert!(!same, "{name} at {w}x{h} looks like another");
            seen.push(p);
        }
        let mut same = Vec::new();
        for name in pages() {
            // What is told apart by a line further down the one column.
            let lines = [
                "mods-only-copy",
                "mods-own-build",
                "mods-hud-changed",
                "news-back",
                "news-back-off",
            ];
            let below = lines.contains(&name) || name.starts_with("settings-speed-");
            if below && rs3_launcher::scale::stacked(w as f32, h as f32) {
                continue;
            }
            let p = page_shot(name, w, h).px;
            if seen.contains(&p) {
                same.push(format!("{name} at {w}x{h}"));
            }
            seen.push(p);
        }
        assert_eq!(same, [""; 0], "they look like others");
    }
}

/// What has the focus in Setup is all in view, in every state and at every size, wherever the
/// player goes.
#[test]
fn what_has_the_focus_in_setup_is_all_in_view() {
    for (w, h) in [(1280, 720), (390, 640), (1000, 700)] {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        for name in SETUP {
            let mut d = setup_state(name, Input::Pad);
            if d.state.dialog_view().open {
                continue;
            }
            for act in [
                Act::Up,
                Act::Up,
                Act::Up,
                Act::Down,
                Act::Down,
                Act::Down,
                Act::Down,
                Act::Down,
                Act::Down,
            ] {
                let p = shot(Screen::Setup, &mut d.state, w, h);
                let f = d.state.focus();
                if f.area != ui::Area::Add {
                    // The brackets: as many of their corners' pixels as they have.
                    let n = p.px.as_chunks::<4>().0.iter();
                    let n = n.filter(|c| near([c[0], c[1], c[2]], CYAN, 6)).count() as f32;
                    let want = 4.0 * (12.0 * 3.0 * 2.0 - 9.0) * u * u;
                    assert!(
                        n > want * 0.93,
                        "{name} at {w}x{h}: {:?} {} shows {n} of {want}",
                        f.area,
                        f.index
                    );
                }
                d.state.set_setup_page(bench().view.setup_page());
                if let Some(to) = d.scrolls(act) {
                    bench().view.app.invoke_scroll_setup(to);
                }
            }
        }
    }
}

/// All of a page is seen with the arrows alone, its text too, on every screen and at every size.
#[test]
fn all_of_a_page_of_setup_is_read_with_the_arrows_alone() {
    let b = bench();
    for (w, h) in [(390, 844), (390, 640), (1280, 720), (1000, 700)] {
        for name in SETUP {
            let what = format!("{name} at {w}x{h}");
            let mut d = setup_state(name, Input::Pad);
            if d.state.dialog_view().open {
                continue;
            }
            shot(Screen::Setup, &mut d.state, w, h);
            let mut seen = Vec::new();
            for act in [Act::Up, Act::Down] {
                loop {
                    // The rows of a list have the arrows first.
                    let rows = |d: &setup_states::Desk| {
                        let total = d.state.setup().view().total;
                        let f = d.state.focus();
                        f.area == ui::Area::List && act == Act::Down && f.index + 1 < total
                    };
                    while rows(&d) {
                        d.scrolls(act);
                    }
                    let (page, focus) = (b.view.setup_page(), d.state.focus());
                    seen.push((page.at, page.at + page.seen));
                    d.state.set_setup_page(page);
                    if let Some(to) = d.scrolls(act) {
                        b.view.app.invoke_scroll_setup(to);
                    }
                    shot(Screen::Setup, &mut d.state, w, h);
                    if b.view.setup_page().at == page.at && d.state.focus() == focus {
                        break;
                    }
                }
            }
            let page = b.view.setup_page();
            seen.sort_by(|a, b| a.0.total_cmp(&b.0));
            let slack = page.seen * 0.02 + 1.0;
            let mut to = slack;
            for (a, z) in seen {
                assert!(a <= to + 1.0, "{what}: {to} to {a} is never seen");
                to = z.max(to);
            }
            let end = page.beyond + page.seen;
            assert!(to + slack >= end, "{what}: {to} to {end} is never seen");
        }
    }
}

/// Gives a page an input, and scrolls it as the launcher does. The picture, when that changed
/// something.
fn go(d: &mut page_states::Desk, act: Act, w: u32, h: u32) -> Option<Rgba> {
    let b = bench();
    d.state.set_lie(b.view.lie());
    d.asks();
    let before = d.focus();
    d.act(act);
    let mut changed = d.focus() != before;
    for e in d.asks() {
        if let rs3_launcher::state::Effect::ScrollPage(to) = e {
            b.view.app.invoke_scroll_page(to);
            changed = true;
        }
    }
    changed.then(|| shot(d.state.screen, &mut d.state, w, h))
}

/// What has the focus on the other pages is all in view, wherever the player goes.
#[test]
fn what_has_the_focus_on_a_page_is_all_in_view() {
    for (w, h) in [(1280, 720), (390, 844), (390, 640), (1000, 700)] {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        for name in pages() {
            let mut d = page_state(name, Input::Pad);
            if d.state.dialog_view().open || d.state.entry_view().open {
                continue;
            }
            d.from = Input::Pad;
            d.state.input = Input::Pad;
            let first = page_opened(&mut d, w, h);
            // Down the page and up again, then through its areas.
            let walk = [Act::Down; 24].into_iter().chain([Act::Up; 24]);
            let walk = walk.chain([Act::NextArea; 5]).chain([Act::Right; 4]);
            // The News page opens with its text, and its button may be below that.
            let opened = (d.state.screen != Screen::News).then_some((None, Some(first)));
            let mut walk = walk.map(|act| (Some(act), None));
            for (act, p) in opened.into_iter().chain(&mut walk) {
                let p = match act {
                    Some(act) => go(&mut d, act, w, h),
                    None => p,
                };
                let Some(p) = p else {
                    continue;
                };
                let f = d.state.focus();
                let page = lie();
                // Text that is read can take what has the focus out of view, but not in the one
                // column of these pages.
                let stacked = rs3_launcher::scale::stacked(w as f32, h as f32);
                let all = stacked && matches!(d.state.screen, Screen::Settings | Screen::Mods);
                let reads = matches!(act, Some(Act::Down | Act::Up)) && page.beyond > 1.0 && !all;
                if f.area == ui::Area::Quit || reads {
                    continue;
                }
                let n = p.px.as_chunks::<4>().0.iter();
                let n = n.filter(|c| near([c[0], c[1], c[2]], CYAN, 6)).count() as f32;
                let want = 4.0 * (12.0 * 3.0 * 2.0 - 9.0) * u * u;
                assert!(
                    n > want * 0.93,
                    "{name} at {w}x{h} after {act:?}: {:?} {} shows {n} of {want}",
                    f.area,
                    f.index
                );
            }
        }
    }
}

fn lie() -> rs3_launcher::state::Lie {
    bench().view.lie()
}

/// All of the one column is seen with the arrows alone, and in the wide layout the text beside a
/// list with the arrows from its buttons.
#[test]
fn all_of_a_page_is_read_with_the_arrows_alone() {
    for (w, h) in [(390, 844), (390, 640), (1280, 720), (1000, 700)] {
        for name in pages() {
            let what = format!("{name} at {w}x{h}");
            let mut d = page_state(name, Input::Pad);
            // In an open list the arrows are the list's.
            let list = d.state.settings_view().open >= 0;
            if list || d.state.dialog_view().open || d.state.entry_view().open {
                continue;
            }
            // The page stays with the row that waits for a key.
            if d.state.waits_for_key() {
                continue;
            }
            d.from = Input::Pad;
            d.state.input = Input::Pad;
            shot(d.state.screen, &mut d.state, w, h);
            let stacked = rs3_launcher::scale::stacked(w as f32, h as f32);
            if !stacked && lie().beyond < 1.0 {
                continue;
            }
            if !stacked && d.state.screen == Screen::Mods {
                go(&mut d, Act::Right, w, h);
            }
            // Up to the top first.
            for _ in 0..40 {
                go(&mut d, Act::Up, w, h);
            }
            let first = lie();
            assert!(first.at < 40.0, "{what}: {first:?}");
            let mut to = first.at + first.seen;
            for _ in 0..60 {
                go(&mut d, Act::Down, w, h);
                let l = lie();
                assert!(l.at <= to + 1.0, "{what}: {to} to {} is never seen", l.at);
                to = to.max(l.at + l.seen);
            }
            // The way down goes through the list, so this is the last profile's text.
            let last = lie();
            let end = last.beyond + last.seen;
            assert!(
                to + end * 0.03 >= end,
                "{what}: {to} to {end} is never seen"
            );
        }
    }
}

/// The whole of the last step is on the smallest wide screen without scrolling.
#[test]
fn what_to_do_after_the_copy_fits_on_a_small_screen() {
    setup_shot("setup-made", Input::Pad, 1280, 720);
    let page = bench().view.setup_page();
    assert_eq!(page.at, 0.0);
    let play = page.places[6];
    assert!(play.0 < play.1 && play.1 <= page.seen, "{page:?}");
}

/// The game's art comes up at the end of Setup in 250 ms.
#[test]
fn setup_ends_with_a_fade_to_the_games_art() {
    let b = bench();
    let ground = |p: &Rgba| at(p, 8, 50);
    // Without the art it stays as it is.
    let plain = setup_shot("setup-done", Input::Pad, 1280, 720);
    b.view.set_pictures(Pictures::load(made_up_game().path()));
    let red = |p: &Rgba| ground(p)[0] > 80 && ground(p)[1] < 50;
    let before = setup_shot("setup-made", Input::Pad, 1280, 720);
    assert!(!red(&before) && !red(&plain), "no art before the end");
    let mut done = setup_state("setup-done", Input::Pad).state;
    let start = ground(&draw(Screen::Setup, &mut done, 1280, 720));
    assert!(near(start, ground(&before), 3), "{start:?}");
    CLOCK.set(CLOCK.get() + 125);
    let half = ground(&draw(Screen::Setup, &mut done, 1280, 720));
    CLOCK.set(CLOCK.get() + 130);
    let end = draw(Screen::Setup, &mut done, 1280, 720);
    assert!(red(&end), "{:?}", ground(&end));
    assert!(
        half[0] > start[0] + 10 && half[0] + 10 < ground(&end)[0],
        "{half:?}"
    );
}

#[test]
fn nothing_fades_when_the_desktop_asks_for_less_motion() {
    let b = bench();
    b.view.set_pictures(Pictures::load(made_up_game().path()));
    b.view.app.global::<ui::Shown>().set_less_motion(true);
    setup_shot("setup-made", Input::Pad, 1280, 720);
    let mut done = setup_state("setup-done", Input::Pad).state;
    let first = draw(Screen::Setup, &mut done, 1280, 720);
    CLOCK.set(CLOCK.get() + 1000);
    assert_eq!(first.px, draw(Screen::Setup, &mut done, 1280, 720).px);
}

#[test]
fn the_other_pages_have_their_title() {
    bench()
        .view
        .set_pictures(Pictures::load(made_up_game().path()));
    let home = shot(Screen::Home, &mut state("home"), 1280, 720);
    let mut seen = vec![home.px];
    for screen in [Screen::Setup, Screen::Mods, Screen::Settings, Screen::News] {
        let p = shot(screen, &mut state("home"), 1280, 720);
        let title = columns(&p, 700..1270, 15..60, [0xF0, 0xF3, 0xF6]).expect("a title");
        assert!(title.1 > 1230, "{screen:?} {title:?}");
        assert!(!seen.contains(&p.px));
        seen.push(p.px);
    }
}

/// The title is in the middle between the two white lines and ends where the panels end. The band
/// ends with its lower line.
#[test]
fn a_title_is_in_the_middle_of_its_band() {
    bench()
        .view
        .set_pictures(Pictures::load(made_up_game().path()));
    for (w, h) in WINDOWS {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let p = shot(Screen::News, &mut state("home"), w, h);
        let what = format!("{w}x{h}");
        // Beside the title there is only the ground.
        let light = |x: u32, y: u32| at(&p, x, y).iter().all(|c| *c > 200);
        let band = h / 8;
        let lines: Vec<u32> = (0..band).filter(|y| light(w / 2, *y)).collect();
        let lower = *lines.last().unwrap();
        let upper = *lines.iter().rfind(|y| **y < lower - h / 40).unwrap();
        let first_lower = *lines.iter().find(|y| **y > upper + h / 40).unwrap();
        let has = |x: &u32| (upper + 3..first_lower - 2).any(|y| light(*x, y));
        let (left, right) = (
            (w / 2..w).find(has).unwrap(),
            (w / 2..w).rfind(has).unwrap(),
        );
        let ink = |y: &u32| (left..=right).filter(|x| light(*x, *y)).count() > 2;
        let top = (upper + 3..first_lower - 2).find(ink).unwrap();
        let bottom = (upper + 3..first_lower - 2).rfind(ink).unwrap();
        let (above, below) = ((top - upper) as f32, (first_lower - bottom) as f32);
        assert!(
            (above - below).abs() <= 2.0 + 2.0 * u,
            "{above} {below}, {what}"
        );
        assert!(
            above > 3.0 * u && below > 3.0 * u,
            "{above} {below}, {what}"
        );
        // The panels' right edge.
        let y = h / 2;
        let edge = (w / 2..w - 4).rfind(|x| near(at(&p, *x, y), [0xE2, 0xE8, 0xEE], 6));
        let edge = edge.unwrap();
        assert!(
            right.abs_diff(edge) as f32 <= 1.0 + 3.0 * u,
            "{right} {edge}, {what}"
        );
        // Nothing of the band below its line.
        let below = at(&p, w / 2, lower + 3 + h / 474);
        assert!(!near(below, [90, 90, 110], 30), "{below:?}, {what}");
    }
}

fn write_ppm(to: &Path, p: &Rgba) {
    let mut ppm = format!("P6 {} {} 255\n", p.w, p.h).into_bytes();
    let px = p.px.as_chunks::<4>().0;
    ppm.extend(px.iter().flat_map(|c| [c[0], c[1], c[2]]));
    std::fs::write(to, ppm).unwrap();
}

#[test]
fn write_the_pictures() {
    let Some(out) = std::env::var_os("OPEN_R63_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    if let Some(game) = std::env::var_os("RS3_GAME_DIR") {
        bench().view.set_pictures(Pictures::load(Path::new(&game)));
    }
    let write = |name: String, p: Rgba| write_ppm(&out.join(name + ".ppm"), &p);
    for (w, h) in [
        (1280, 720),
        (390, 844),
        (1920, 1080),
        (3440, 1440),
        (1280, 800),
        (1277, 716),
        (1916, 1007),
        (3840, 2040),
        (3840, 2160),
    ] {
        for (what, profiles, chosen) in [("home-long", 8, 6), ("home-longer", 12, 10)] {
            let mut s = State::new(long_facts(profiles, chosen));
            s.input = Input::Keys;
            let p = shot(Screen::Home, &mut s, w, h);
            write(format!("{what}-{w}x{h}"), p);
            let mut d = page_states::Desk::new(long_facts(profiles, chosen), Input::Keys);
            d.page(Screen::Mods);
            d.click(ui::Area::List, chosen - 1);
            let p = page_opened(&mut d, w, h);
            write(format!("{what}-mods-{w}x{h}"), p);
        }
        for name in [
            "settings",
            "settings-no-file",
            "settings-list",
            "settings-list-up",
            "settings-controller",
            "settings-mouse-page",
            "keys-amber",
            "keys-restore-many",
            "keys-restore-many-ticked",
            "keys-restore-many-end",
            "window-restore-many",
            "news-checking",
            // Home after an update.
            "news-home-updated",
            "news-home-by-hand",
        ] {
            write(format!("{name}-{w}x{h}"), page_shot(name, w, h));
        }
        // The rest only at the sizes of the design.
        if [(1277, 716), (1916, 1007), (3840, 2040), (3840, 2160)].contains(&(w, h)) {
            continue;
        }
        for name in HOME {
            write(
                format!("{name}-{w}x{h}"),
                shot(Screen::Home, &mut state(name), w, h),
            );
        }
        for name in WRITING {
            write(
                format!("{name}-{w}x{h}"),
                shot(Screen::Mods, &mut state(name), w, h),
            );
        }
        for name in SETUP {
            write(
                format!("{name}-{w}x{h}"),
                setup_shot(name, Input::Pad, w, h),
            );
        }
        for name in pages() {
            write(format!("{name}-{w}x{h}"), page_shot(name, w, h));
        }
    }
}

/// Two mods have one long title, so the name of the file stands after it in brackets. That part is
/// there also when the row is too narrow for all of it: another file name makes another picture.
#[test]
fn the_brackets_of_a_name_stay_when_a_row_is_too_narrow() {
    let long = "The mod with a name of exactly forty let";
    type Draw = fn(&str, [&str; 2], u32, u32) -> Rgba;
    type AnyDraw = dyn Fn(&str, [&str; 2], u32, u32) -> Rgba;
    let list = |screen: Screen| {
        move |long: &str, files: [&str; 2], w: u32, h: u32| {
            let mut d = page_state("mods-pack", Input::Pad);
            let mut f = d.state.facts().clone();
            for (p, file) in f.profiles[3..].iter_mut().zip(files) {
                p.name = file.into();
                p.own_title = Some(long.into());
            }
            d.state.set_facts(f);
            shot(screen, &mut d.state, w, h)
        }
    };
    let removed: Draw = |long, files, w, h| {
        let mut d = page_state("mods-pack", Input::Pad);
        let mut f = d.state.facts().clone();
        // The first one has the selection.
        f.removed = page_states::removed(&[files[0], files[1], "zombies"]);
        for r in &mut f.removed[1..] {
            r.title = Some(long.into());
        }
        d.state.set_facts(f);
        d.click(ui::Area::List, 8);
        page_opened(&mut d, w, h)
    };
    let pack: Draw = |long, files, w, h| {
        let mut d = page_state("mods-pack", Input::Pad);
        let mut l = page_states::pack_look();
        for (m, file) in l.mods.iter_mut().zip(files) {
            m.name = file.into();
            m.title = Some(long.into());
        }
        page_states::looked(&mut d, l, 212_000);
        page_opened(&mut d, w, h)
    };
    let setup: Draw = |long, files, w, h| {
        let mut d = setup_state("setup-checking", Input::Pad);
        let profiles = files.map(|file| PlannedProfile {
            name: file.into(),
            title: Some(long.into()),
            have: Have::Nothing,
            layers: vec!["steam-x".into()],
            amount: Amount {
                files: 5,
                bytes: 5_000_000,
            },
        });
        d.did(rs3_launcher::setup_flow::Did::Checked {
            look: Ok(Preview {
                profiles: profiles.into(),
                ..Preview::default()
            }),
            no_data: None,
        });
        shot(Screen::Setup, &mut d.state, w, h)
    };
    let (home, mods) = (list(Screen::Home), list(Screen::Mods));
    let all: [(&str, &AnyDraw); 5] = [
        ("home", &home),
        ("mods", &mods),
        ("removed", &removed),
        ("pack", &pack),
        ("setup", &setup),
    ];
    let mut same = Vec::new();
    for (what, draw) in all {
        // High enough for the table under the list.
        for (w, h) in [(390, 1800), (1280, 720)] {
            draw(long, ["alpha", "bravo"], w, h);
            let a = draw(long, ["alpha", "bravo"], w, h);
            let again = draw(long, ["alpha", "bravo"], w, h);
            assert!(
                a.px == again.px,
                "{what} {w}x{h} is drawn the same each time"
            );
            if a.px == draw(long, ["other", "third"], w, h).px {
                same.push(format!("{what} {w}x{h}"));
            }
        }
    }
    assert!(same.is_empty(), "the same picture: {same:?}");
}

/// The windows that the layout is measured in: whole screens, a maximised window between a title
/// bar and a task bar on three of them, and the one column.
const WINDOWS: [(u32, u32); 10] = [
    (1280, 720),
    (1280, 800),
    (1600, 900),
    (1916, 1007),
    (1920, 1080),
    (2560, 1370),
    (2560, 1440),
    (3840, 2040),
    (3840, 2160),
    (390, 844),
];

/// The boxes are drawn as long as this is there: another test may follow on the same thread.
struct Measure;

impl Measure {
    fn on() -> Self {
        bench().view.app.global::<ui::Theme>().set_measure(true);
        Self
    }
}

impl Drop for Measure {
    fn drop(&mut self) {
        bench().view.app.global::<ui::Theme>().set_measure(false);
    }
}

/// With `OPEN_R63_FAULTS` set to a folder, a picture of each size with a fault is written there.
/// What is wrong in a picture with the boxes of its texts and buttons: two in one place, or one
/// that is cut where a list ends.
fn faults(p: &Rgba) -> Vec<String> {
    let out = faults_in(p);
    if let (false, Some(to)) = (out.is_empty(), std::env::var_os("OPEN_R63_FAULTS")) {
        write_ppm(&Path::new(&to).join(format!("{}x{}.ppm", p.w, p.h)), p);
    }
    out
}

fn faults_in(p: &Rgba) -> Vec<String> {
    let px = p.px.as_chunks::<4>().0;
    let w = p.w as usize;
    let mut out = Vec::new();
    let twice = |[r, g, b, _]: [u8; 4]| r <= 70 && g >= 185 && b <= 110;
    // The boxes of two lines may share a row or two of pixels.
    let mut found = (0..px.len() - 4 * w).filter(|i| {
        twice(px[*i]) && i % w < w - 4 && (0..9).all(|n| twice(px[i + n % 3 * 2 + n / 3 * 2 * w]))
    });
    if let Some(i) = found.next() {
        out.push(format!("two in one place at {},{}", i % w, i / w));
    }
    // The first and the last row of what scrolls are blue under the boxes.
    let cut = |[r, g, b, _]: &[u8; 4]| *r <= 70 && *g >= 110 && *b >= 110 && g.abs_diff(*b) < 40;
    for (y, row) in px.chunks(w).enumerate() {
        if row.iter().filter(|c| cut(c)).count() > 8 {
            let x = row.iter().position(cut).unwrap_or(0);
            out.push(format!("cut at {x},{y}"));
        }
    }
    out
}

/// What a player has after an import: long texts, many plans, a day for everything.
fn long_facts(profiles: usize, chosen: usize) -> Facts {
    let mut f = page_states::pack_facts();
    while f.profiles.len() < profiles {
        let mut p = f.profiles[f.profiles.len() - 5].clone();
        p.name = format!("{} (pack)", p.name);
        f.profiles.push(p);
    }
    f.profiles.truncate(profiles);
    for (i, p) in f.profiles.iter_mut().enumerate() {
        p.plans = 409;
        p.last_played = Some(december(23));
        if i > 0 {
            p.what = "Community Edition base + Iron Wrath + Athena Sword + Supply Drops".into();
        }
    }
    f.last_profile = Some(f.profiles[chosen].name.clone());
    f
}

#[test]
fn nothing_on_home_overlaps_or_is_cut() {
    let _measure = Measure::on();
    let mut bad = Vec::new();
    for (w, h) in WINDOWS {
        for profiles in [6, 8, 9, 12] {
            for chosen in [0, profiles / 2, profiles - 2, profiles - 1] {
                let mut s = State::new(long_facts(profiles, chosen));
                s.input = Input::Keys;
                let found = faults(&shot(Screen::Home, &mut s, w, h));
                let what = format!("{profiles} profiles, {chosen} at {w}x{h}: ");
                bad.extend(found.into_iter().map(|f| what.clone() + &f));
            }
        }
        for name in HOME.into_iter().filter(|_| w < 1950) {
            let found = faults(&shot(Screen::Home, &mut state(name), w, h));
            bad.extend(found.into_iter().map(|f| format!("{name} at {w}x{h}: {f}")));
        }
    }
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

/// The facts beside the list are the same ones on every wide window.
#[test]
fn home_says_the_same_on_every_screen() {
    let _measure = Measure::on();
    for (w, h) in WINDOWS.into_iter().filter(|(w, h)| w > h) {
        let p = shot(Screen::Home, &mut State::new(long_facts(9, 6)), w, h);
        let boxes: Vec<f32> = bench().view.app.get_boxes().iter().collect();
        // Just right of where the texts begin, from the panel's top to its end.
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let art = (boxes[3] - 70.0 * u).min((w as f32 - 40.0 * u - boxes[4]) * 0.46);
        let x = (boxes[4] + 20.0 * u + art + 26.0 * u + 4.0) as u32;
        let is = |y: &u32| at(&p, x, *y)[1] >= 110;
        let ys = (boxes[1] + 40.0 * u) as u32..(boxes[1] + boxes[3]) as u32 - 4;
        let starts = ys.clone().filter(|y| is(y) && !is(&(y - 1))).count();
        if let (true, Some(to)) = (starts != 7, std::env::var_os("OPEN_R63_FAULTS")) {
            write_ppm(&Path::new(&to).join("facts.ppm"), &p);
        }
        // Its name, its author, four facts and a button.
        assert_eq!(starts, 7, "at {w}x{h}");
    }
}

#[test]
fn nothing_on_the_other_pages_overlaps_or_is_cut() {
    let _measure = Measure::on();
    let mut bad = Vec::new();
    for (w, h) in WINDOWS {
        let mut look = |what: String, p: &Rgba| {
            // What is longer than its panel here scrolls, and fades out at the panel's edge.
            let longer = [
                "mods-only-copy",
                "mods-own-build",
                "news-update-cannot",
                "news-update-folder",
                "setup-done-renamed",
                "setup-done-old-saves",
                "setup-short-space",
                "setup-refresh-only",
            ];
            let fades = longer.contains(&what.as_str());
            let found = faults(p).into_iter();
            let found = found.filter(|f| !(fades && f.starts_with("cut")));
            bad.extend(found.map(|f| format!("{what} at {w}x{h}: {f}")));
        };
        // Every state in the sizes that differ in shape; the larger ones differ in rounding only.
        let all = w < 1950 && (w, h) != (1600, 900);
        let some = [
            "import-preview",
            "import-pack-newer",
            "settings-controller",
            "settings-speed-forced-crashed",
            "settings-launcher",
            "news-newer",
            "news-update-folder",
            "news-update-downloads",
            "news-update-failed",
            "news-update-halfway",
            "setup-checking",
            "setup-changed-files",
            "setup-pack",
        ];
        let wanted = |name: &&str| all || some.contains(name);
        for name in pages().filter(wanted) {
            look(name.into(), &page_shot(name, w, h));
        }
        for profiles in [8, 12] {
            // The last one is the removed profiles.
            for chosen in [0, profiles - 2, profiles - 1] {
                let mut f = long_facts(profiles, 1);
                f.removed = page_states::removed(&["Merc2", "Athena Sword"]);
                let mut d = page_states::Desk::new(f, Input::Keys);
                d.page(Screen::Mods);
                d.click(ui::Area::List, chosen);
                look(
                    format!("mods, {chosen} of {profiles}"),
                    &page_opened(&mut d, w, h),
                );
            }
        }
        for name in SETUP.into_iter().filter(wanted) {
            look(name.into(), &setup_shot(name, Input::Pad, w, h));
        }
        for name in WRITING.into_iter().filter(|_| all) {
            look(name.into(), &shot(Screen::Mods, &mut state(name), w, h));
        }
        for name in ["news-home-updated", "news-home-by-hand"] {
            look(name.into(), &page_shot(name, w, h));
        }
    }
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

/// The wheel goes through a long list to its end, and the list shows whole rows wherever it stops.
#[test]
fn the_wheel_moves_a_long_list_by_whole_rows() {
    let _measure = Measure::on();
    let mut s = State::new(long_facts(12, 0));
    s.input = Input::Mouse;
    let first = shot(Screen::Home, &mut s, 1280, 720);
    let mut seen = vec![first.px];
    for _ in 0..12 {
        wheel(200.0, 400.0, -30.0);
        let p = shot(Screen::Home, &mut s, 1280, 720);
        assert_eq!(faults(&p), [""; 0]);
        if !seen.contains(&p.px) {
            seen.push(p.px);
        }
    }
    // Eight of the twelve rows are seen at a time.
    assert_eq!(seen.len(), 5);
}

fn wheel(x: f32, y: f32, by: f32) {
    use slint::platform::WindowEvent;
    bench().window.dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(x, y),
        delta_x: 0.0,
        delta_y: by,
    });
    CLOCK.set(CLOCK.get() + 1000);
}

/// Windows for the lists: also two that are hardly higher than wide, where a list has room for a
/// row or two.
const LISTS: [(u32, u32); 6] = [
    (1280, 720),
    (1916, 1007),
    (3840, 2040),
    (390, 844),
    (800, 830),
    (800, 980),
];

/// Rows of pixels in this part of the picture that have a pixel like this.
fn rows_with(
    p: &Rgba,
    xs: std::ops::Range<f32>,
    ys: std::ops::Range<f32>,
    is: impl Fn([u8; 3]) -> bool,
) -> Vec<u32> {
    let xs = xs.start as u32..(xs.end as u32).min(p.w);
    let some = |y: &u32| xs.clone().any(|x| is(at(p, x, *y)));
    (ys.start as u32..(ys.end as u32).min(p.h))
        .filter(some)
        .collect()
}

/// The brackets around what has the focus.
fn is_bracket([r, g, b]: [u8; 3]) -> bool {
    [r, g, b] == [0x81, 0xD1, 0xEF]
}

#[test]
fn a_list_is_never_blank_and_shows_the_chosen_row() {
    let mut bad = Vec::new();
    for (w, h) in LISTS {
        for profiles in [0, 1, 8, 12] {
            for chosen in [0, profiles / 2, profiles.max(1) - 1] {
                let mut f = if profiles == 0 {
                    Facts::default()
                } else {
                    long_facts(profiles, chosen)
                };
                f.set_up = true;
                f.folder_changed = false;
                let mut s = State::new(f.clone());
                s.input = Input::Keys;
                let what = format!("{chosen} of {profiles} at {w}x{h}");
                let mut look = |s: &mut State, when: &str, bracket: bool| {
                    let p = shot(Screen::Home, s, w, h);
                    let b: Vec<f32> = bench().view.app.get_boxes().iter().collect();
                    let u = rs3_launcher::scale::unit(w as f32, h as f32);
                    // Under the title, and the notice.
                    let top = b[1] + if when.is_empty() { 31.0 } else { 71.0 } * u;
                    let (xs, ys) = (b[0]..b[0] + b[2], top..b[1] + b[3] - 3.0 * u);
                    let text = |[_, g, b]: [u8; 3]| g > 150 && b > 150;
                    if rows_with(&p, xs.start + 20.0 * u..xs.end - 20.0 * u, ys.clone(), text)
                        .is_empty()
                    {
                        bad.push(format!("blank, {what}{when}"));
                        if let Some(to) = std::env::var_os("OPEN_R63_FAULTS") {
                            write_ppm(&Path::new(&to).join("blank.ppm"), &p);
                        }
                    }
                    if bracket && rows_with(&p, xs, ys, is_bracket).is_empty() {
                        bad.push(format!("no chosen row, {what}{when}"));
                    }
                };
                look(&mut s, "", profiles > 0);
                // The disk was read, and the list gets lower.
                f.folder_changed = true;
                f.new_mods = vec!["Zombies 2".into()];
                s.set_facts(f);
                look(&mut s, ", with a notice", profiles > 0);
                s.input = Input::Mouse;
                let b: Vec<f32> = bench().view.app.get_boxes().iter().collect();
                for _ in 0..4 {
                    wheel(b[0] + b[2] / 2.0, b[1] + b[3] - 12.0, -2000.0);
                }
                look(&mut s, ", scrolled to the end", false);
            }
        }
    }
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn the_settings_scroll_by_whole_rows() {
    for (w, h) in [(1280, 720), (1916, 1007), (3840, 2040)] {
        let _measure = Measure::on();
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let mut d = page_states::Desk::new(facts(), Input::Mouse);
        d.page(Screen::Settings);
        page_opened(&mut d, w, h);
        wheel(500.0 * u, 400.0 * u, 2000.0);
        let mut ends = Vec::new();
        for step in 0..12 {
            let p = shot(Screen::Settings, &mut d.state, w, h);
            assert_eq!(faults(&p), [""; 0], "after {step} at {w}x{h}");
            let (top, end) = (163.0 * u, h as f32 - 157.0 * u);
            let green = |[r, g, b]: [u8; 3]| r <= 70 && g >= 110 && b <= 110;
            let ys = rows_with(&p, 295.0 * u..340.0 * u, top..end, green);
            let gap = (ys[0] as f32 - top) / u;
            assert!(gap < 20.0, "{gap} above the rows after {step} at {w}x{h}");
            ends.push(p.px);
            wheel(500.0 * u, 400.0 * u, -12.0 * u);
        }
        ends.dedup();
        assert_eq!(ends.len(), 4, "12 rows, 9 at a time, at {w}x{h}");
    }
}

#[test]
fn the_focused_setting_is_seen_in_every_window() {
    let mut d = page_states::Desk::new(facts(), Input::Keys);
    d.page(Screen::Settings);
    d.act(Act::Activate);
    for i in 0..12 {
        // The window gets another size under it.
        for (w, h) in LISTS {
            let p = shot(Screen::Settings, &mut d.state, w, h);
            let xs = if w < h {
                0.0..w as f32
            } else {
                w as f32 * 0.21..w as f32 * 0.7
            };
            let ys = rows_with(&p, xs, 0.0..h as f32, is_bracket);
            assert!(!ys.is_empty(), "row {i} at {w}x{h}");
        }
        d.act(Act::Down);
    }
}

/// The list of each choice is beside its control and inside the window, wherever the control is,
/// and shows whole rows with the chosen one.
#[test]
fn the_list_of_a_setting_fits_every_window() {
    let _measure = Measure::on();
    let choices = [
        (0, 0),
        (0, 1),
        (0, 2),
        (0, 10),
        (0, 11),
        (1, 1),
        // The section above has two more pages, which are in between.
        (5, 0),
        (5, 4),
    ];
    let mut ups = 0;
    for (w, h) in WINDOWS.into_iter().chain(LISTS) {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        for (section, row) in choices {
            let mut d = page_states::Desk::new(facts(), Input::Keys);
            d.page(Screen::Settings);
            d.acts(&vec![Act::Down; section]);
            d.act(Act::Right);
            d.acts(&vec![Act::Down; row]);
            page_opened(&mut d, w, h);
            d.act(Act::Activate);
            draw(Screen::Settings, &mut d.state, w, h);
            let p = draw(Screen::Settings, &mut d.state, w, h);
            let what = format!("{section}, {row} at {w}x{h}");
            let of: Vec<f32> = bench().view.app.get_choices().iter().collect();
            let [x, y, bw, bh] = of[..] else {
                panic!("no list, {what}");
            };
            assert!(x >= 0.0 && y >= 0.0 && bh > 40.0 * u, "{of:?}, {what}");
            assert!(x + bw <= w as f32 && y + bh <= h as f32, "{of:?}, {what}");
            let cuts: Vec<String> = faults(&p)
                .into_iter()
                .filter(|f| f.starts_with("cut"))
                .collect();
            assert_eq!(cuts, [""; 0], "{what}");
            let ys = rows_with(&p, x..x + bw, y..y + bh, is_bracket);
            assert!(!ys.is_empty(), "no chosen one, {what}");
            // The control has a cyan frame, seen between its text and its arrow. It ends where the list begins, or the other way round.
            let side = |ys| rows_with(&p, x + bw - 34.0 * u..x + bw - 28.0 * u, ys, is_bracket);
            let above = side(y - 27.0 * u..y - 1.0);
            let below = side(y + bh + 1.0..y + bh + 27.0 * u);
            assert!(
                above.is_empty() != below.is_empty(),
                "{above:?} {below:?}, {what}"
            );
            ups += usize::from(above.is_empty());
        }
    }
    assert!(ups > 4, "some of them open upwards: {ups}");
}

/// Where the white knobs are: the left edge and the middle row of each.
fn knobs(p: &Rgba, u: f32) -> Vec<(u32, u32)> {
    let white = |x, y| near(at(p, x, y), [0xF0, 0xF3, 0xF6], 2);
    let mut found: Vec<(u32, u32, u32)> = Vec::new();
    for y in 0..p.h {
        let mut run = 0;
        for x in 0..p.w {
            run = if white(x, y) { run + 1 } else { 0 };
            if (run as f32 - 22.0 * u).abs() < 1.0 && (x + 1 == p.w || !white(x + 1, y)) {
                let left = x + 1 - run;
                match found.iter_mut().find(|f| f.0 == left && f.2 + 1 == y) {
                    Some(f) => f.2 = y,
                    None => found.push((left, y, y)),
                }
            }
        }
    }
    found.retain(|f| (f.2 - f.1) as f32 > 14.0 * u);
    found.iter().map(|f| (f.0, (f.1 + f.2) / 2)).collect()
}

/// The pointer is pressed at the first place, goes on to the others and is let go.
fn drag(places: &[(f32, f32)]) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = |(x, y): (f32, f32)| slint::LogicalPosition::new(x, y);
    let send = |e| {
        bench().window.dispatch_event(e);
        CLOCK.set(CLOCK.get() + 200);
        slint::platform::update_timers_and_animations();
    };
    let button = PointerEventButton::Left;
    let (first, last) = (position(places[0]), position(places[places.len() - 1]));
    send(WindowEvent::PointerMoved { position: first });
    send(WindowEvent::PointerPressed {
        position: first,
        button,
    });
    for to in &places[1..] {
        send(WindowEvent::PointerMoved {
            position: position(*to),
        });
    }
    send(WindowEvent::PointerReleased {
        position: last,
        button,
    });
}

/// With 100% everywhere the four knobs stand one below the other, and each goes to its ends.
#[test]
fn the_knobs_stand_in_line_and_are_dragged() {
    let slid: Rc<RefCell<Vec<(i32, f32)>>> = Rc::default();
    let b = bench();
    let logic = b.view.app.global::<ui::Logic<'_>>();
    let to = slid.clone();
    logic.on_slid(move |i, share| to.borrow_mut().push((i, share)));
    logic.on_slide(|_, share| ui::Slide {
        share,
        word: false,
        value: "".into(),
    });
    for (w, h) in WINDOWS.into_iter().chain(LISTS) {
        let u = rs3_launcher::scale::unit(w as f32, h as f32);
        let mut at_x = Vec::new();
        for row in [6, 7, 8, 12] {
            let mut d = page_states::Desk::new(facts(), Input::Keys);
            d.page(Screen::Settings);
            page_opened(&mut d, w, h);
            d.act(Act::Right);
            d.acts(&vec![Act::Down; row]);
            draw(Screen::Settings, &mut d.state, w, h);
            let p = draw(Screen::Settings, &mut d.state, w, h);
            // The row of the focus is the one with the brackets around it.
            let all = knobs(&p, u);
            let mine = all.iter().find(|(x, y)| {
                let (from, to) = (*y as f32 - 34.0 * u, *y as f32 + 34.0 * u);
                let ys = rows_with(
                    &p,
                    *x as f32 - 0.4 * w as f32..w as f32,
                    from..to,
                    is_bracket,
                );
                let near = |a: f32| {
                    ys.iter()
                        .any(|b| (*b as f32 - *y as f32 - a).abs() < 8.0 * u)
                };
                near(18.0 * u) && (near(-18.0 * u) || near(-34.0 * u))
            });
            let what = format!("{row} at {w}x{h}: {all:?}");
            let (x, y) = *mine.unwrap_or_else(|| panic!("no knob, {what}"));
            at_x.push(x);
            let start = (x as f32 + 11.0 * u, y as f32);
            // It may drift up and down on the way: the page does not scroll then.
            for (end, want) in [(0.0, 0.0), (w as f32 - 1.0, 1.0)] {
                let between = ((start.0 + end) / 2.0, start.1 + 12.0 * u);
                drag(&[start, between, (end, start.1 + 20.0 * u)]);
                assert_eq!(slid.take(), [(row as i32, want)], "{what}");
            }
            drag(&[start]);
            let click = slid.take();
            assert!(
                click.is_empty() || (click[0].1 - 0.5).abs() < 0.02,
                "{click:?}, {what}"
            );
        }
        assert!(at_x.iter().all(|x| *x == at_x[0]), "{at_x:?} at {w}x{h}");
    }
}

/// Settings with the focus on this row of the Display section, and where its knobs are.
fn sliders(w: u32, h: u32, row: usize) -> (page_states::Desk, Vec<(f32, f32)>) {
    let mut d = page_states::Desk::new(facts(), Input::Keys);
    d.page(Screen::Settings);
    page_opened(&mut d, w, h);
    d.act(Act::Right);
    d.acts(&vec![Act::Down; row]);
    draw(Screen::Settings, &mut d.state, w, h);
    let p = draw(Screen::Settings, &mut d.state, w, h);
    let u = rs3_launcher::scale::unit(w as f32, h as f32);
    let at = |(x, y): (u32, u32)| (x as f32 + 11.0 * u, y as f32);
    let all = knobs(&p, u).into_iter().map(at).collect();
    (d, all)
}

fn pointer_at((x, y): (f32, f32)) {
    use slint::platform::WindowEvent;
    let position = slint::LogicalPosition::new(x, y);
    let b = bench();
    b.window
        .dispatch_event(WindowEvent::PointerMoved { position });
    CLOCK.set(CLOCK.get() + 1000);
    slint::platform::update_timers_and_animations();
}

/// The wheel is the list's or the page's also where a slider is.
#[test]
fn the_wheel_scrolls_with_the_pointer_on_a_slider() {
    let b = bench();
    for (w, h) in [(1280, 720), (390, 844)] {
        let (mut d, all) = sliders(w, h, 6);
        let before = draw(Screen::Settings, &mut d.state, w, h);
        pointer_at(all[0]);
        let mut moved = false;
        for by in [-60.0, 120.0] {
            wheel(all[0].0, all[0].1, by);
            let u = rs3_launcher::scale::unit(w as f32, h as f32);
            let now = draw(Screen::Settings, &mut d.state, w, h);
            moved |= knobs(&now, u) != knobs(&before, u);
        }
        assert!(moved, "{w}x{h}");
        // Another row may be there now, and nothing says that the pointer left the slider.
        let logic = b.view.app.global::<ui::Logic<'_>>();
        assert!(!logic.get_on_slider(), "{w}x{h}");
        pointer_at((0.0, 0.0));
    }
}

/// The keys scroll the list too.
#[test]
fn the_keys_move_the_list_away_from_a_resting_pointer() {
    let b = bench();
    let logic = b.view.app.global::<ui::Logic<'_>>();
    let (mut d, all) = sliders(1280, 720, 6);
    pointer_at(all[0]);
    assert!(logic.get_on_slider());
    d.acts(&[Act::Down; 6]);
    draw(Screen::Settings, &mut d.state, 1280, 720);
    draw(Screen::Settings, &mut d.state, 1280, 720);
    assert!(!logic.get_on_slider());
    pointer_at((0.0, 0.0));
}

/// Only the left button moves a knob: the others change nothing in the picture.
#[test]
fn a_slider_does_not_take_the_other_buttons() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let asked: Rc<RefCell<Vec<f32>>> = Rc::default();
    let b = bench();
    let logic = b.view.app.global::<ui::Logic<'_>>();
    let to = asked.clone();
    logic.on_slide(move |_, share| {
        to.borrow_mut().push(share);
        ui::Slide {
            share,
            word: false,
            value: "".into(),
        }
    });
    let (mut d, all) = sliders(1280, 720, 6);
    let from = all[0];
    pointer_at(from);
    let before = draw(Screen::Settings, &mut d.state, 1280, 720);
    for button in [PointerEventButton::Right, PointerEventButton::Middle] {
        let position = slint::LogicalPosition::new(from.0, from.1);
        b.window
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        let held = draw(Screen::Settings, &mut d.state, 1280, 720);
        assert!(held.px == before.px, "{button:?}");
        pointer_at((from.0 + 30.0, from.1));
        pointer_at(from);
        b.window
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        assert!(asked.take().is_empty(), "{button:?}");
    }
    pointer_at((0.0, 0.0));
}

/// The pointer rests where a slider was: the next page or section is dragged as always.
#[test]
fn nothing_is_left_of_a_slider_on_the_next_page() {
    let b = bench();
    let logic = b.view.app.global::<ui::Logic<'_>>();
    for (w, h) in [(1280, 720), (390, 844)] {
        for section in [0, 1, 2] {
            let (mut d, all) = sliders(w, h, 6);
            pointer_at(all[0]);
            assert!(logic.get_on_slider(), "{w}x{h}");
            let page = if section > 0 {
                d.click(ui::Area::List, section);
                Screen::Settings
            } else {
                d.page(Screen::News);
                Screen::News
            };
            draw(page, &mut d.state, w, h);
            draw(page, &mut d.state, w, h);
            assert!(!logic.get_on_slider(), "section {section} at {w}x{h}");
            pointer_at((0.0, 0.0));
        }
    }
}

/// A button that went down elsewhere and comes up on a slider does not set it.
#[test]
fn a_slider_wants_its_own_button_down() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let slid: Rc<RefCell<Vec<(i32, f32)>>> = Rc::default();
    let b = bench();
    let logic = b.view.app.global::<ui::Logic<'_>>();
    let to = slid.clone();
    logic.on_slid(move |i, share| to.borrow_mut().push((i, share)));
    let (_d, all) = sliders(1280, 720, 6);
    pointer_at(all[0]);
    b.window.dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(all[0].0, all[0].1),
        button: PointerEventButton::Left,
    });
    assert_eq!(slid.take(), []);
    pointer_at((0.0, 0.0));
}

/// The height of the strip at the bottom with the version and "Report a problem".
fn footer(w: u32, h: u32) -> u32 {
    let of = if rs3_launcher::scale::stacked(w as f32, h as f32) { 28.0 } else { 44.0 };
    (of * rs3_launcher::scale::unit(w as f32, h as f32)).round() as u32
}

/// Draws as the launcher does: again when the window says that something lies in another way.
fn settled(s: &mut State, w: u32, h: u32) -> Rgba {
    let again = Rc::new(Cell::new(false));
    let b = bench();
    let logic = b.view.app.global::<ui::Logic>();
    let a = again.clone();
    logic.on_layout(move || a.set(true));
    let mut p = None;
    for _ in 0..4 {
        again.set(false);
        s.set_dialog_lie(bench().view.dialog_lie());
        p = Some(shot(s.screen, s, w, h));
        if !again.get() {
            break;
        }
    }
    logic.on_layout(|| {});
    p.unwrap()
}

/// One press in an open dialog, and what it did to the window.
fn press(s: &mut State, act: Act, from: Input) {
    s.set_dialog_lie(bench().view.dialog_lie());
    for e in s.act(act, from) {
        let Effect::ScrollDialog(to) = e else { panic!("{e:?}") };
        bench().view.scroll_dialog(to);
    }
}

const REPORT_DIALOGS: [&str; 8] = [
    "crashed", "report", "report-ready", "report-ready-left-out", "report-ready-many", "report-form", "report-failed",
    "graphics-lost",
];
/// Windows that are low for a dialog, and which of [`REPORT_DIALOGS`] have to scroll there.
const LOW: [(u32, u32, [bool; 8]); 5] = [
    (390, 391, [false, true, true, true, true, true, false, true]),
    (390, 620, [false, false, true, true, true, true, false, false]),
    (800, 801, [false, true, true, true, true, true, false, true]),
    (1000, 700, [false; 8]),
    (1280, 720, [false, false, false, false, true, false, false, false]),
];

/// In every window the buttons of a dialog are seen above the footer and can be clicked, and the
/// footer cannot be clicked in their place.
#[test]
fn a_dialog_keeps_clear_of_the_footer() {
    let hits = Rc::new(RefCell::new(Vec::new()));
    let b = bench();
    let logic = b.view.app.global::<ui::Logic>();
    let c = hits.clone();
    logic.on_click(move |area, i| c.borrow_mut().push((area, i)));
    let _measure = Measure::on();
    let mut bad = Vec::new();
    for (w, h, _) in LOW {
        let foot = h - footer(w, h);
        // Under a small dialog the strip is as it is; the hints left in it are each dialog's own.
        let small = settled(&mut state("home-quit-confirm"), w, h);
        let from = if rs3_launcher::scale::stacked(w as f32, h as f32) { 0 } else { w / 2 };
        for name in REPORT_DIALOGS {
            let what = format!("{name} at {w}x{h}");
            let mut s = state(name);
            let p = settled(&mut s, w, h);
            if (foot..h).any(|y| (from..w).any(|x| at(&p, x, y) != at(&small, x, y))) {
                bad.push(format!("{what}: it lies on the footer"));
            }
            bad.extend(faults(&p).into_iter().map(|f| format!("{what}: {f}")));
            // Close together where the footer begins.
            let rows = (4..h.saturating_sub(120)).step_by(20).chain((h.saturating_sub(120)..h).step_by(3));
            let n = s.dialog_view().buttons.row_count() as i32;
            let mut buttons = std::collections::BTreeSet::new();
            let mut report = false;
            for y in rows {
                for x in (8..w).step_by(60) {
                    hits.borrow_mut().clear();
                    click(x as f32, y as f32);
                    for (area, i) in hits.take() {
                        match area {
                            ui::Area::Dialog => {
                                buttons.insert(i);
                                if y >= foot {
                                    bad.push(format!("{what}: button {i} at {x},{y} is on the footer"));
                                }
                            }
                            ui::Area::Report => {
                                report = true;
                                if y < foot {
                                    bad.push(format!("{what}: the footer takes a click at {x},{y}"));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            if buttons != (0..n).collect() || !report {
                bad.push(format!("{what}: only {buttons:?} of {n} buttons can be clicked, the footer: {report}"));
            }
        }
    }
    logic.on_click(|_, _| {});
    assert_eq!(bad, Vec::<String>::new());
}

/// What is over the buttons of a dialog scrolls when the window is too low for it: with the
/// keyboard, with a pad and with the wheel. Down goes to its end and then on to the next button, Up
/// back through the buttons and then to its start. A long list in a window that is not low scrolls by
/// itself between the two.
#[test]
fn what_is_over_the_buttons_of_a_dialog_scrolls() {
    let lie = || bench().view.dialog_lie();
    let have = LOW.map(|(w, h, _)| {
        let scrolls = REPORT_DIALOGS.map(|name| {
            settled(&mut state("home"), w, h);
            settled(&mut state(name), w, h);
            lie().beyond >= 1.0
        });
        (w, h, scrolls)
    });
    assert_eq!(have, LOW);
    for (w, h, scrolls) in LOW {
        for (name, scrolls) in REPORT_DIALOGS.into_iter().zip(scrolls) {
            for from in [Input::Keys, Input::Pad] {
                let what = format!("{name} at {w}x{h} with {from:?}");
                // The dialog before it can have the same title.
                settled(&mut state("home"), w, h);
                let mut s = state(name);
                for _ in 0..4 {
                    press(&mut s, Act::Left, from);
                }
                let mut p = settled(&mut s, w, h);
                let save = |p: &Rgba, end: &str| {
                    if let Some(to) = std::env::var_os("OPEN_R63_LOW") {
                        write_ppm(&Path::new(&to).join(format!("{name}-{w}x{h}{end}.ppm")), p);
                    }
                };
                save(&p, "-top");
                let start = lie();
                assert_eq!(start.at, 0.0, "{what}");
                let first = s.focus().index;
                assert_eq!(first, 0, "{what}");
                let mut moved = |s: &mut State, act: Act| {
                    press(s, act, from);
                    let now = settled(s, w, h);
                    assert!(now.px != p.px, "{what}: {act:?} does nothing at {:?}", lie());
                    std::mem::replace(&mut p, now)
                };
                let presses = (start.beyond / start.step).ceil() as usize;
                for _ in 0..if scrolls { presses } else { 0 } {
                    moved(&mut s, Act::Down);
                }
                assert!((lie().at - lie().beyond).abs() < 1.0, "{what}: {:?}", lie());
                assert_eq!(s.focus().index, 0, "{what}");
                let d = s.dialog_view();
                let own = if start.whole_list { 0 } else { d.lines.row_count().saturating_sub(8) };
                for _ in 0..own {
                    moved(&mut s, Act::Down);
                    assert_eq!(s.focus().index, 0, "{what}");
                }
                // Each button is drawn with the focus, over the footer.
                let n = d.buttons.row_count() as i32;
                for act in [Act::Down, Act::Up] {
                    for i in 1..n {
                        let before = moved(&mut s, act);
                        assert_eq!(s.focus().index, if act == Act::Down { i } else { n - 1 - i }, "{what}");
                        let now = settled(&mut s, w, h);
                        let mut rows = (0..h).filter(|y| (0..w).any(|x| at(&now, x, *y) != at(&before, x, *y)));
                        let last = rows.next_back().expect("the focus is seen");
                        assert!(last < h - footer(w, h), "{what}: the brackets are at {last}");
                    }
                }
                save(&settled(&mut s, w, h), "");
                for _ in 0..own + if scrolls { presses } else { 0 } {
                    moved(&mut s, Act::Up);
                }
                assert_eq!(lie().at, 0.0, "{what}");
                // The wheel over the text; over the footer it does nothing.
                wheel(w as f32 / 2.0, h as f32 - 4.0, -60.0);
                assert_eq!(lie().at, 0.0, "{what}");
                let mut places = (0..h).step_by(8);
                let wheeled = places.any(|y| {
                    wheel(w as f32 / 2.0, y as f32, -60.0);
                    lie().at > 0.0
                });
                assert_eq!(wheeled, scrolls, "{what}");
            }
        }
    }
}

/// How a dialog lay is forgotten when it closes: the hints of the next one are its own.
#[test]
fn the_next_dialog_has_its_own_hints() {
    let scroll = |s: &State| s.hints().iter().any(|h| h.text == "Scroll");
    let mut s = state("report-ready");
    settled(&mut s, 390, 391);
    bench().view.scroll_dialog(20.0);
    assert!(scroll(&s));
    settled(&mut state("home"), 390, 391);
    assert_eq!((bench().view.dialog_lie().at, bench().view.dialog_lie().beyond), (0.0, 0.0));
    let mut s = state("home-quit-confirm");
    settled(&mut s, 1280, 720);
    assert!(!scroll(&s), "a short dialog does not scroll");

    settled(&mut state("home"), 1280, 720);
    let mut s = state("crashed");
    settled(&mut s, 390, 620);
    assert!(bench().view.dialog_lie().whole_list);
    settled(&mut state("home"), 390, 620);
    let mut s = state("changed-files");
    settled(&mut s, 1280, 720);
    assert!(scroll(&s), "a long list does");
}

fn click(x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let w = &bench().window;
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}
