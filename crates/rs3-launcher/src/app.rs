//! The window: it draws what [`State`] says, gives it the player's input and does what it answers.

use std::cell::{Cell, RefCell};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread::JoinHandle;
use std::time::SystemTime;

use rs3_launch::launcher::profiles::{RepairError, RepairReport};
use rs3_launch::launcher::{self, Ended, PlayRequest, profiles};
use rs3_launch::setup::run::check_again;
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::stocklist::StockList;
use slint::platform::Key;
use slint::{CloseRequestResponse, ComponentHandle, Image};

use crate::art::{self, Art, Ground};
use crate::caps::{self, Caps, Strikes};
use crate::facts::{Facts, Trouble, trouble};
use crate::fallback::Renderer;
use crate::single::First;
use crate::state::{Act, Effect, Input, State};
use crate::{scale, system, ui};

pub use crate::state::Screen;

/// What is drawn from the game's own files.
#[derive(Default)]
pub struct Pictures {
    pub art: Option<Art>,
    pub font: Strikes,
}

impl Pictures {
    pub fn load(game: &Path) -> Self {
        Self {
            art: Art::load(game),
            font: Strikes::load(game),
        }
    }
}

/// The pictures, and what was drawn from them.
#[derive(Default)]
struct Drawn {
    art: Option<Art>,
    caps: Caps,
}

/// The screens, without anything behind them: [`Self::show`] says what is on them.
pub struct View {
    pub app: ui::App,
    pictures: Rc<RefCell<Drawn>>,
    /// Goes up when the pictures change, so that all is drawn again.
    serial: Cell<i32>,
}

impl View {
    pub fn new() -> Result<Self, slint::PlatformError> {
        let app = ui::App::new()?;
        let pictures = Rc::new(RefCell::new(Drawn::default()));
        answer(&app.global::<ui::Native>(), &pictures);
        app.global::<ui::Shown>()
            .set_version(concat!("Open-R63 ", env!("CARGO_PKG_VERSION")).into());
        let view = Self {
            app,
            pictures,
            serial: Cell::new(0),
        };
        view.set_pictures(Pictures::default());
        Ok(view)
    }

    pub fn set_pictures(&self, pictures: Pictures) {
        *self.pictures.borrow_mut() = Drawn {
            art: pictures.art,
            caps: Caps::new(pictures.font),
        };
        self.serial.set(self.serial.get() + 1);
        self.app
            .global::<ui::Native>()
            .set_serial(self.serial.get());
    }

    /// The one-column layout.
    pub fn stacked(&self) -> bool {
        let window = self.app.window();
        let size = window.size().to_logical(window.scale_factor());
        scale::stacked(size.width, size.height)
    }

    pub fn show(&self, state: &State) {
        let shown = self.app.global::<ui::Shown>();
        let has_art = self.pictures.borrow().art.is_some();
        shown.set_ground(match state.screen {
            Screen::Setup => ui::GroundKind::Neutral,
            _ if !has_art => ui::GroundKind::Neutral,
            Screen::Home => ui::GroundKind::Home,
            _ => ui::GroundKind::Page,
        });
        state.show(&shown);
    }
}

/// Answers what the screens ask of the program.
fn answer(native: &ui::Native<'_>, pictures: &Rc<RefCell<Drawn>>) {
    native.on_unit(scale::unit);
    native.on_stacked(scale::stacked);
    let p = pictures.clone();
    native.on_caps(move |text, size, k, _| p.borrow_mut().caps.image(&text, size, k));
    let p = pictures.clone();
    native.on_caps_shadow(move |text, size, k, edge, _| {
        p.borrow_mut()
            .caps
            .shadow(&text, size, k, edge.max(0) as u32)
    });
    let p = pictures.clone();
    native.on_ground(move |kind, w, h, k, stacked, _| {
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        let kind = match kind {
            ui::GroundKind::Home => Ground::Home,
            ui::GroundKind::Page => Ground::Page,
            ui::GroundKind::Neutral => Ground::Neutral,
        };
        match &p.borrow().art {
            Some(art) => art.ground(kind, w, h, k, stacked),
            None => art::neutral(w, h),
        }
    });
    let p = pictures.clone();
    native.on_emblem(move |side, _| emblem(p.borrow().art.as_ref(), side));
    native.on_strip(|w, k, notch, solid| caps::strip(w.max(1) as usize, k, notch, solid));
}

fn emblem(art: Option<&Art>, side: i32) -> Image {
    match art {
        Some(art) => art.emblem(side.max(1) as usize),
        None => Image::default(),
    }
}

/// What a key means.
fn act_of(text: &str, ctrl: bool, shift: bool) -> Option<Act> {
    let is = |k: Key| text == slint::SharedString::from(k).as_str();
    if ctrl {
        return match text {
            "1" | "2" | "3" | "4" => Some(Act::Page(text.parse::<usize>().ok()? - 1)),
            "q" | "Q" => Some(Act::AskQuit),
            _ if is(Key::Backtab) || is(Key::Tab) && shift => Some(Act::PrevPage),
            _ if is(Key::Tab) => Some(Act::NextPage),
            _ => None,
        };
    }
    [
        (Key::UpArrow, Act::Up),
        (Key::DownArrow, Act::Down),
        (Key::LeftArrow, Act::Left),
        (Key::RightArrow, Act::Right),
        (Key::Return, Act::Activate),
        (Key::Space, Act::Activate),
        (Key::Escape, Act::Back),
        (Key::F2, Act::Edit),
        (Key::F5, Act::Check),
        (Key::Backtab, Act::PrevArea),
        (Key::Tab, if shift { Act::PrevArea } else { Act::NextArea }),
    ]
    .into_iter()
    .find_map(|(k, act)| is(k).then_some(act))
}

/// What the launcher has done on other threads. The tests put failures in its place.
#[derive(Clone, Copy)]
struct Work {
    play: fn(&PlayRequest) -> Ended,
    trouble: fn(&Path, &str, Option<PathBuf>) -> Trouble,
    facts: fn(&Path) -> Facts,
    check: fn(&Path) -> Result<(), String>,
    repair: fn(&Path, &str) -> Result<RepairReport, RepairError>,
}

const WORK: Work = Work {
    play: launcher::play,
    trouble,
    facts: Facts::load,
    check: check_folder,
    repair: repair_profile,
};

/// Does a part of a thread's work. A panic in it must not end the thread: the window, which may be
/// hidden, waits for the answer. The panic itself is in the log.
fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(AssertUnwindSafe(work)).ok()
}

/// What the player reads after a panic.
const FAULT: &str = "The launcher made an error of its own. Nothing is known about how it ended. \
                     The launcher's log says more.";

fn check_folder(data: &Path) -> Result<(), String> {
    // A folder that is still gone shows itself.
    if SetupState::load(data).is_none_or(|s| !s.game_dir.is_dir()) {
        return Ok(());
    }
    check_again(data, &StockList::load_builtin()).map(drop)
}

fn repair_profile(data: &Path, name: &str) -> Result<RepairReport, RepairError> {
    let report = profiles::repair(data, name)?;
    // The last run said that the profile does not start. That is over.
    let _ = std::fs::remove_file(launcher::LastRun::path(data));
    Ok(report)
}

/// The launcher while it runs.
struct Launcher {
    view: View,
    state: RefCell<State>,
    data: PathBuf,
    work: Work,
    /// The game is running and the window waits for it.
    playing: Cell<bool>,
    pointer: Cell<Pointer>,
    /// Deletes profiles that were removed long ago. It holds the lock that the game needs.
    tidying: RefCell<Option<JoinHandle<()>>>,
}

/// Where the pointer was last seen since the window opened.
#[derive(Clone, Copy, Default)]
struct Pointer(Option<(f32, f32)>);

impl Pointer {
    /// Whether the player moved it. A window that opens under a pointer hears of it as well, and
    /// that must not take the brackets from someone who has a pad or the keyboard in hand.
    fn moved(&mut self, x: f32, y: f32) -> bool {
        let before = self.0.replace((x, y));
        before.is_some_and(|b| b != (x, y))
    }
}

thread_local! {
    /// For what other threads ask of the window's.
    static LAUNCHER: RefCell<Option<Rc<Launcher>>> = const { RefCell::new(None) };
}

/// Does something with the launcher on the window's thread.
fn on_window(f: impl FnOnce(&Rc<Launcher>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let launcher = LAUNCHER.with_borrow(|l| l.clone());
        if let Some(l) = launcher {
            f(&l);
        }
    });
}

/// Opens the window and runs until the player quits. An error means that there is no window (any
/// more).
pub fn run(data: &Path, renderer: Renderer, first: &mut First) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.name().into())
        .select()?;
    let _ = slint::set_xdg_app_id("open-r63");
    let launcher = Rc::new(Launcher {
        view: View::new()?,
        state: RefCell::new(State::new(Facts::quick(data))),
        data: data.to_path_buf(),
        work: WORK,
        playing: Cell::new(false),
        pointer: Cell::default(),
        tidying: RefCell::new(None),
    });
    LAUNCHER.set(Some(launcher.clone()));
    launcher.listen();
    first.on_second(|| on_window(|l| l.second_start()));
    launcher.refresh();
    launcher.view.app.show()?;

    // The rest needs the disk, so it comes when the window is up.
    let (data, game) = (
        data.to_path_buf(),
        launcher.state.borrow().facts().game_dir.clone(),
    );
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        on_window(|l| {
            let data = l.data.clone();
            let tidy = std::thread::spawn(move || profiles::purge_old(&data, SystemTime::now()));
            l.tidying.replace(Some(tidy));
        });
        std::thread::spawn(move || {
            let facts = Facts::load(&data);
            on_window(|l| l.change(|s| s.set_facts(facts)));
        });
        std::thread::spawn(move || {
            let pictures = Pictures::load(&game);
            on_window(move |l| {
                l.view.set_pictures(pictures);
                l.refresh();
            });
        });
    });
    let ended = slint::run_event_loop_until_quit();
    LAUNCHER.set(None);
    ended
}

impl Launcher {
    fn listen(self: &Rc<Self>) {
        let logic = self.view.app.global::<ui::Logic>();
        let l = Rc::downgrade(self);
        logic.on_key(move |text, ctrl, shift| {
            let (Some(l), Some(act)) = (l.upgrade(), act_of(&text, ctrl, shift)) else {
                return false;
            };
            l.input(|s| s.act(act, Input::Keys));
            true
        });
        let l = Rc::downgrade(self);
        logic.on_click(move |area, i| {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.click(area, i.max(0) as usize));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_page(move |i| {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.act(Act::Page(i.max(0) as usize), Input::Mouse));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_layout(move || {
            if let Some(l) = l.upgrade() {
                l.refresh();
            }
        });
        let l = Rc::downgrade(self);
        logic.on_pointer(move |x, y| {
            let Some(l) = l.upgrade() else { return };
            let mut at = l.pointer.get();
            let moved = at.moved(x, y);
            l.pointer.set(at);
            if moved && l.state.borrow_mut().pointer() {
                l.refresh();
            }
        });
        self.view.app.window().on_close_requested(|| {
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        });
    }

    fn refresh(&self) {
        let mut state = self.state.borrow_mut();
        state.set_stacked(self.view.stacked());
        self.view.show(&state);
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.borrow_mut());
        self.refresh();
    }

    fn input(self: &Rc<Self>, f: impl FnOnce(&mut State) -> Vec<Effect>) {
        let effects = {
            let mut s = self.state.borrow_mut();
            f(&mut s)
        };
        self.refresh();
        for e in effects {
            self.do_it(e);
        }
    }

    fn do_it(self: &Rc<Self>, effect: Effect) {
        let (data, work) = (self.data.clone(), self.work);
        match effect {
            Effect::Quit => {
                let _ = slint::quit_event_loop();
            }
            Effect::OpenSteam => system::open(system::STEAM_PAGE.as_ref()),
            Effect::OpenFile(p) => system::open(p.as_os_str()),
            Effect::Play(profile) => self.play(profile),
            Effect::CheckAgain => {
                std::thread::spawn(move || {
                    let result =
                        guarded(|| (work.check)(&data)).unwrap_or_else(|| Err(FAULT.into()));
                    let facts = guarded(|| (work.facts)(&data));
                    on_window(|l| l.change(|s| s.checked(facts, result)));
                });
            }
            Effect::Repair(name) => {
                std::thread::spawn(move || {
                    let result = guarded(|| (work.repair)(&data, &name))
                        .unwrap_or_else(|| Err(RepairError::Io(FAULT.into())));
                    let facts = guarded(|| (work.facts)(&data));
                    on_window(move |l| l.change(|s| s.repaired(&name, facts, result)));
                });
            }
        }
    }

    /// Starts the game and waits for it with the window hidden. Save & Restart starts it again
    /// without showing the window; a game that crashed is never started again by itself.
    fn play(&self, profile: String) {
        if self.playing.replace(true) {
            self.change(State::already_running);
            return;
        }
        let req = PlayRequest {
            rs3: beside("rs3"),
            profile,
            game_dir: self.state.borrow().facts().game_dir.clone(),
        };
        if let Some(mut s) = SetupState::load(&self.data) {
            s.last_profile = Some(req.profile.clone());
            if let Err(e) = s.save(&self.data) {
                eprintln!("[launcher] {}: {e}", SetupState::path(&self.data).display());
            }
        }
        if let Err(e) = self.view.app.hide() {
            eprintln!("[launcher] the window stays: {e}");
        }
        let (data, work) = (self.data.clone(), self.work);
        let tidying = self.tidying.take();
        std::thread::spawn(move || {
            if let Some(t) = tidying {
                let _ = t.join();
            }
            let how = guarded(|| play_until_it_ends(|| (work.play)(&req)))
                .unwrap_or_else(|| Ended::CouldNotStart(FAULT.into()));
            let known = guarded(|| match &how {
                Ended::Crashed {
                    report,
                    reached_menu: false,
                } => Some((work.trouble)(&data, &req.profile, report.clone())),
                Ended::CouldNotStart(_) => Some((work.trouble)(&data, &req.profile, None)),
                _ => None,
            })
            .flatten();
            let facts = guarded(|| (work.facts)(&data));
            on_window(move |l| {
                l.playing.set(false);
                l.change(|s| {
                    if let Some(facts) = facts {
                        s.set_facts(facts);
                    }
                    s.ended(&req.profile, how, known);
                });
                l.to_front();
            });
        });
    }

    /// Someone started a second launcher.
    fn second_start(&self) {
        if self.playing.get() {
            self.change(State::already_running);
        }
        self.to_front();
    }

    /// Shows the window over the others. A desktop raises a new window, not always an old one.
    fn to_front(&self) {
        let app = &self.view.app;
        self.pointer.take();
        let _ = app.hide();
        app.window().set_minimized(false);
        if let Err(e) = app.show() {
            eprintln!("[launcher] the window does not come back: {e}");
            let _ = slint::quit_event_loop();
        }
    }
}

fn play_until_it_ends(mut play: impl FnMut() -> Ended) -> Ended {
    loop {
        match play() {
            Ended::Restart => {}
            how => return how,
        }
    }
}

/// A program of the download, which is in the launcher's own folder.
pub fn beside(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(&file)))
        .unwrap_or_else(|| file.into())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{EventLoopProxy, Platform, WindowAdapter};
    use slint::{EventLoopError, PlatformError};

    use super::*;
    use crate::facts::{Profile, VANILLA};

    type Event = Box<dyn FnOnce() + Send>;

    /// A window on no display; the test does what other threads ask of its thread.
    struct NoDisplay(Rc<MinimalSoftwareWindow>, Sender<Event>);

    impl Platform for NoDisplay {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
        fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
            Some(Box::new(Proxy(self.1.clone())))
        }
    }

    struct Proxy(Sender<Event>);

    impl EventLoopProxy for Proxy {
        fn quit_event_loop(&self) -> Result<(), EventLoopError> {
            Ok(())
        }
        fn invoke_from_event_loop(&self, event: Event) -> Result<(), EventLoopError> {
            self.0
                .send(event)
                .map_err(|_| EventLoopError::EventLoopTerminated)
        }
    }

    const FAILS: Work = Work {
        play: |_| panic!("play"),
        trouble: |_, _, _| panic!("trouble"),
        facts: |_| panic!("facts"),
        check: |_| panic!("check"),
        repair: |_, _| panic!("repair"),
    };

    fn launcher(work: Work, data: &Path) -> Rc<Launcher> {
        let profile = |name: &str| Profile {
            name: name.into(),
            ..Profile::default()
        };
        let damaged = Trouble {
            damaged: vec!["System/Zombies.u".into()],
            ..Trouble::default()
        };
        let mut state = State::new(Facts {
            set_up: true,
            profiles: vec![profile(VANILLA), profile("Zombies")],
            last_profile: Some("Zombies".into()),
            trouble: Some(("Zombies".into(), damaged)),
            ..Facts::default()
        });
        state.input = Input::Pad;
        let l = Rc::new(Launcher {
            view: View::new().unwrap(),
            state: RefCell::new(state),
            data: data.to_path_buf(),
            work,
            playing: Cell::new(false),
            pointer: Cell::default(),
            tidying: RefCell::new(None),
        });
        LAUNCHER.set(Some(l.clone()));
        l.view.app.show().unwrap();
        l
    }

    /// Does what a thread asks for when its work is over.
    fn answer_of(events: &Receiver<Event>, what: &str) {
        let event = events.recv_timeout(Duration::from_secs(10));
        event.unwrap_or_else(|_| panic!("{what}: the window heard nothing"))();
    }

    /// One test, because a process has one window system.
    #[test]
    fn work_that_panics_brings_the_window_back() {
        let (send, events) = channel();
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(NoDisplay(window, send))).unwrap();
        let d = tempfile::tempdir().unwrap();
        let open = |l: &Launcher| l.view.app.window().is_visible();

        let l = launcher(FAILS, d.path());
        l.input(|s| s.act(Act::Activate, Input::Pad));
        assert!(l.playing.get() && !open(&l));
        answer_of(&events, "play");
        assert!(!l.playing.get() && open(&l));
        assert_eq!(l.state.borrow().dialog_view().title, "ZOMBIES CAN'T START");
        l.input(|s| s.act(Act::Back, Input::Pad));
        l.input(|s| s.act(Act::Activate, Input::Pad));
        assert!(l.playing.get(), "PLAY works again");
        answer_of(&events, "play again");

        // How the game ended is kept when what comes after it fails.
        let crashes = Work {
            play: |_| Ended::Crashed {
                report: None,
                reached_menu: false,
            },
            ..FAILS
        };
        let l = launcher(crashes, d.path());
        l.input(|s| s.act(Act::Activate, Input::Pad));
        answer_of(&events, "a crash");
        assert!(!l.playing.get() && open(&l));
        assert_eq!(l.state.borrow().dialog_view().title, "THE GAME CRASHED");

        let l = launcher(FAILS, d.path());
        l.input(|s| s.act(Act::Edit, Input::Pad));
        assert!(l.state.borrow().is_busy());
        answer_of(&events, "repair");
        assert!(!l.state.borrow().is_busy());
        assert_eq!(l.state.borrow().dialog_view().title, "THE REPAIR STOPPED");
        l.input(|s| s.act(Act::Back, Input::Pad));

        // Vanilla is blocked.
        l.input(|s| s.act(Act::Up, Input::Pad));
        l.input(|s| s.act(Act::Check, Input::Pad));
        assert!(l.state.borrow().is_busy());
        answer_of(&events, "check");
        assert!(!l.state.borrow().is_busy());
        let help = l.state.borrow().home().help.head;
        assert_eq!(help, "The game folder could not be checked.");
        LAUNCHER.set(None);
    }

    #[test]
    fn a_window_that_opens_under_the_pointer_is_no_move() {
        let mut p = Pointer::default();
        assert!(!p.moved(10.0, 10.0));
        assert!(!p.moved(10.0, 10.0));
        assert!(p.moved(11.0, 10.0));
        p = Pointer::default();
        assert!(!p.moved(400.0, 300.0), "it moved while the window was away");
    }

    /// The graphics card's renderer stops the program on a picture of no size.
    #[test]
    fn without_the_game_the_emblem_is_no_picture() {
        assert!(emblem(None, 300).to_rgb8().is_none());
    }

    /// The launcher shows its own version for the whole download.
    #[test]
    fn the_launcher_and_the_game_program_have_one_version() {
        let line = concat!("\nversion = \"", env!("CARGO_PKG_VERSION"), "\"");
        assert!(include_str!("../../rs3-tools/Cargo.toml").contains(line));
    }

    #[test]
    fn keys_do_what_the_buttons_do() {
        let key = |k: Key, ctrl, shift| act_of(&slint::SharedString::from(k), ctrl, shift);
        assert_eq!(act_of(" ", false, false), Some(Act::Activate));
        assert_eq!(key(Key::Return, false, false), Some(Act::Activate));
        assert_eq!(key(Key::Escape, false, false), Some(Act::Back));
        assert_eq!(key(Key::F2, false, false), Some(Act::Edit));
        assert_eq!(key(Key::F5, false, false), Some(Act::Check));
        assert_eq!(key(Key::Tab, false, false), Some(Act::NextArea));
        assert_eq!(key(Key::Backtab, false, true), Some(Act::PrevArea));
        assert_eq!(key(Key::Tab, true, false), Some(Act::NextPage));
        assert_eq!(key(Key::Backtab, true, true), Some(Act::PrevPage));
        assert_eq!(act_of("3", true, false), Some(Act::Page(2)));
        assert_eq!(act_of("q", true, false), Some(Act::AskQuit));
        assert_eq!(act_of("q", false, false), None);
        assert_eq!(act_of("5", true, false), None);
    }

    #[test]
    fn a_restart_plays_again_and_a_crash_does_not() {
        let crash = Ended::Crashed {
            report: None,
            reached_menu: true,
        };
        let mut runs = vec![Ended::Quit, crash.clone(), Ended::Restart, Ended::Restart];
        assert_eq!(play_until_it_ends(|| runs.pop().unwrap()), crash);
        assert_eq!(runs, [Ended::Quit]);
    }
}
