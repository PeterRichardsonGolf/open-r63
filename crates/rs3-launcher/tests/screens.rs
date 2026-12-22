//! Draws the screens on the processor, with no display and no game files, and looks at them.
//!
//! With `OPEN_R63_SHOTS` set to a folder every state is also written there as a `.ppm` picture,
//! with the art and the font of `RS3_GAME_DIR` when that is set too. Such pictures show the
//! game's art, so they never go into the repository.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rs3_launch::launcher::Ended;
use rs3_launch::launcher::profiles::RepairError;
use rs3_launcher::app::{Pictures, Screen, View};
use rs3_launcher::facts::{Facts, NewRelease, Profile, Trouble, VANILLA};
use rs3_launcher::state::{Act, Input, State};
use rs3_launcher::ui;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError, Rgb8Pixel};
use ue_package::Rgba;

struct NoDisplay(Rc<MinimalSoftwareWindow>);

impl Platform for NoDisplay {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        Duration::ZERO
    }
}

struct Bench {
    window: Rc<MinimalSoftwareWindow>,
    view: View,
}

thread_local! {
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

/// The window of `w` by `h` with this on it.
fn shot(screen: Screen, state: &mut State, w: u32, h: u32) -> Rgba {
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
        layers: Vec::new(),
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
    profiles[1].layers = vec![
        (base.into(), 316),
        ("Overhaul".into(), 96),
        ("Squad orders".into(), 1),
    ];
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
const HOME: [&str; 15] = [
    "home",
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
    "already-running",
    "could-not-start",
    "changed-files",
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
        "crashed" => s.ended(name_of, crash, None),
        "already-running" => s.ended(name_of, Ended::AlreadyRunning, None),
        "could-not-start" => {
            let why = "The program that runs the game is missing: /opt/open-r63/rs3. Unpack the \
                       whole download again.";
            s.ended(name_of, Ended::CouldNotStart(why.into()), None);
        }
        "changed-files" => drop(s.act(Act::Edit, Input::Pad)),
        _ => {}
    }
    s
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
    let stripes = tga(&|_, y| if y < 52 { [90, 90, 110] } else { [20, 24, 40] });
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
    }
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
        assert!(title.1 > 1240, "{screen:?} {title:?}");
        assert!(!seen.contains(&p.px));
        seen.push(p.px);
    }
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
    let write = |name: String, p: Rgba| {
        let mut ppm = format!("P6 {} {} 255\n", p.w, p.h).into_bytes();
        ppm.extend(
            p.px.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| [c[0], c[1], c[2]]),
        );
        std::fs::write(out.join(name + ".ppm"), ppm).unwrap();
    };
    for (w, h) in [
        (1280, 720),
        (390, 844),
        (1920, 1080),
        (3440, 1440),
        (1280, 800),
    ] {
        for name in HOME {
            write(
                format!("{name}-{w}x{h}"),
                shot(Screen::Home, &mut state(name), w, h),
            );
        }
        for screen in [Screen::Setup, Screen::Mods, Screen::Settings, Screen::News] {
            write(
                format!("{screen:?}-{w}x{h}"),
                shot(screen, &mut state("home"), w, h),
            );
        }
    }
}
