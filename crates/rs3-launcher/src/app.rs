//! The window: it draws what [`State`] says, gives it the player's input and does what it answers.

use std::cell::{Cell, RefCell};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use rs3_launch::devenv::{choose_data_dir, native_marker};
use rs3_launch::keys::choices::{self, Change};
use rs3_launch::keys::view::{self, KeysView};
use rs3_launch::launcher::profiles::{RenameError, RepairError, RepairReport};
use rs3_launch::launcher::report::{self, Asked, Report};
use rs3_launch::launcher::{self, Ended, PlayRequest, log, profiles, settings_edit};
use rs3_launch::settings;
use rs3_launch::setup::check::CheckError;
use rs3_launch::setup::releases::{LastCheck, fetch_releases};
use rs3_launch::setup::run::{SetupError, check_again, resolve_game};
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::stocklist::StockList;
use rs3_launch::update::previous::{self, Previous};
use rs3_launch::update::{self, Back, Failure, Placed, Source, Step, Stop, Update};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor as _};
use slint::{CloseRequestResponse, ComponentHandle, Image, Model, Timer, TimerMode};

use crate::art::{self, Art, Ground};
use crate::caps::{self, Caps, Strikes};
use crate::facts::{Facts, Trouble, trouble};
use crate::fallback::Renderer;
use crate::folder_pick::{Listing, Picked};
use crate::input::{self, Act, Chosen, Heard, PadReader, Pads, act_of_key};
use crate::keys_page::{KeySave, KeysSaved, Pressed};
use crate::mods;
use crate::mods_work::{self, check_releases};
use crate::news::{self, Before};
use crate::setup_flow::{Did, Job, NoFolder, PageAt, Stage};
use crate::setup_work::{self, Worker};
use crate::single::{self, First};
use crate::speed::{self, Speed};
use crate::state::{DialogLie, Effect, Input, Lie, State};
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

    /// The size of the screen that the window is on.
    pub fn screen_size(&self) -> Option<(u32, u32)> {
        let of = |w: &slint::winit_030::winit::window::Window| {
            let on = w.current_monitor().into_iter().chain(w.primary_monitor());
            on.chain(w.available_monitors())
                .map(|m| (m.size().width, m.size().height))
                .find(|s| s.0 > 0 && s.1 > 0)
        };
        self.app.window().with_winit_window(of).flatten()
    }

    /// Where Setup's page is and what is where on it.
    pub fn setup_page(&self) -> PageAt {
        let all: Vec<f32> = self.app.get_setup_page().iter().collect();
        let at = |i: usize| all.get(i).copied().unwrap_or_default();
        PageAt {
            at: at(0),
            beyond: at(1),
            seen: at(2),
            places: std::array::from_fn(|i| (at(3 + 2 * i), at(4 + 2 * i))),
        }
    }

    /// How the open dialog lies in the window.
    pub fn dialog_lie(&self) -> DialogLie {
        let room = self.app.global::<ui::DialogRoom>();
        DialogLie {
            at: -room.get_y(),
            beyond: room.get_beyond(),
            step: room.get_step(),
            whole_list: room.get_whole_list(),
        }
    }

    pub fn scroll_dialog(&self, to: f32) {
        self.app.global::<ui::DialogRoom>().set_y(-to);
    }

    /// How the open page lies in its window.
    pub fn lie(&self) -> Lie {
        let all: Vec<f32> = self.app.get_lie().iter().collect();
        let at = |i: usize| all.get(i).copied().unwrap_or_default();
        Lie {
            at: at(0),
            beyond: at(1),
            seen: at(2),
            detail: at(3),
            buttons: at(4),
        }
    }

    pub fn show(&self, state: &State) {
        let shown = self.app.global::<ui::Shown>();
        let has_art = self.pictures.borrow().art.is_some();
        let done = state.setup().stage() == Stage::Done;
        shown.set_ground(match state.screen {
            _ if !has_art => ui::GroundKind::Neutral,
            // The game's art is Setup's last screen's.
            Screen::Setup if !done => ui::GroundKind::Neutral,
            Screen::Home | Screen::Setup => ui::GroundKind::Home,
            _ => ui::GroundKind::Page,
        });
        let look = self.app.global::<ui::PadLook>();
        look.set_shapes(state.shapes());
        state.show(&shown);
        if !shown.get_dialog().open {
            // How the last one lay is nothing to the next.
            let room = self.app.global::<ui::DialogRoom>();
            room.set_y(0.0);
            room.set_beyond(0.0);
            room.set_whole_list(false);
        }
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

/// Work that is left for later.
type Rest = Box<dyn FnOnce() + Send>;

/// Starts the new launcher, whose files are in place, and waits that long for its window.
type HandOver = Box<dyn FnOnce(Duration) -> Result<(), Failure> + Send>;
type Install = fn(&Wanted, &Stop, &mut dyn FnMut(Step)) -> Result<HandOver, Failure>;

/// The version that is to take the place of this one.
#[derive(Debug, Clone)]
enum Wanted {
    Release(Update),
    Kept(Back),
}

/// What the launcher has done outside its window. The tests put failures in its place.
#[derive(Clone, Copy)]
struct Work {
    play: fn(&PlayRequest) -> Ended,
    trouble: fn(&Path, &str, Option<PathBuf>) -> Trouble,
    facts: fn(&Path) -> Facts,
    /// Finishes what was cut short. What is left to do only deletes files.
    tidy: fn(&Path) -> Option<Rest>,
    check: fn(&Path) -> Result<(), String>,
    repair: fn(&Path, &str) -> Result<RepairReport, RepairError>,
    setup: fn(&Worker, Job, &mut dyn FnMut(Did)),
    mods: fn(&mods_work::Worker, mods::Job, &mut dyn FnMut(mods::Did)),
    /// The one request that the launcher makes.
    releases: fn(Duration) -> Result<String, String>,
    /// Whether the launcher can update itself, or why not.
    may_update: fn() -> Result<(), String>,
    /// The same for the way back.
    may_go_back: fn() -> Result<(), String>,
    install: Install,
    previous: fn() -> Previous,
    keys: fn(&Path) -> KeysView,
    save_keys: fn(&Path, &[Change]) -> Result<(), String>,
    report: fn(&Path, &Asked) -> Result<Report, String>,
    /// On the window's thread, as SDL needs it.
    pads: fn() -> Option<Box<dyn PadReader>>,
}

const WORK: Work = Work {
    play: launcher::play,
    trouble,
    facts: Facts::load,
    tidy: |data| {
        let purge = profiles::start_purge(data, SystemTime::now())?;
        Some(Box::new(move || purge.finish()))
    },
    check: check_folder,
    repair: repair_profile,
    setup: |worker, job, tell| worker.work(job, tell),
    mods: |worker, job, tell| worker.work(job, tell),
    releases: fetch_releases,
    may_update,
    may_go_back,
    install: |wanted, stop, tell| {
        let placed: Placed = match wanted {
            Wanted::Release(u) => update::install(u, stop, tell)?,
            Wanted::Kept(b) => update::go_back(b, stop, tell)?,
        };
        Ok(Box::new(move |patience| placed.hand_over(patience)))
    },
    previous,
    keys: read_keys,
    save_keys: choices::save,
    report: report::make,
    pads: input::open_pads,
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

/// The keys of all profiles, as the next start of each gives them.
fn read_keys(data: &Path) -> KeysView {
    let text = settings_edit::read(data).unwrap_or_default();
    let squad_orders = settings::parse(&text).0.squad_orders;
    let game = resolve_game(None, data).ok();
    let game = game
        .as_ref()
        .map(|g| (g.game_dir.as_path(), &g.hidden_game_paths));
    view::all(data, game, squad_orders)
}

/// The tag of the release that this build was made for: `.github/workflows/release.yml` sets it when it
/// compiles. No other build updates itself.
pub const RELEASED: Option<&str> = option_env!("OPEN_R63_RELEASE");

fn may_update() -> Result<(), String> {
    let exe = own_program().ok_or("The launcher does not know its own folder.")?;
    update::place::may_update(&Source::project(), exe, RELEASED, news::VERSION)
}

fn may_go_back() -> Result<(), String> {
    let exe = own_program().ok_or("The launcher does not know its own folder.")?;
    update::place::may_change(exe)
}

fn previous() -> Previous {
    own_folder().map_or_else(Previous::default, |f| previous::look(f, news::VERSION))
}

/// What this program says to `--version`. An update asks a new one before it puts it in place.
pub fn about() -> String {
    let keys = Source::project().keys().len();
    let release = match RELEASED.filter(|tag| !tag.is_empty()) {
        Some(tag) => format!("release {tag}, {keys} update key(s)"),
        None => "development build".into(),
    };
    format!(
        "{} {} ({})\n{release}",
        update::LAUNCHER,
        news::VERSION,
        env!("RS3_GIT")
    )
}

fn set_update_check(data: &Path, on: bool) -> Result<(), String> {
    SetupState::update(data, |s| s.update_check = on)
}

fn repair_profile(data: &Path, name: &str) -> Result<RepairReport, RepairError> {
    let report = profiles::repair(data, name)?;
    // The last run said that the profile does not start. That is over.
    let _ = launcher::LastRun::forget(data);
    Ok(report)
}

/// The launcher while it runs.
struct Launcher {
    view: View,
    state: RefCell<State>,
    /// Setup can choose another one.
    data: RefCell<PathBuf>,
    /// The right to be its launcher. Another process has it while an update waits for that one's window.
    claimed: RefCell<Option<First>>,
    /// Set to stop the update that runs, and its thread.
    stop_update: RefCell<Arc<Stop>>,
    updating: RefCell<Option<JoinHandle<()>>>,
    setup: RefCell<Worker>,
    /// Set to stop the import that runs.
    stop_import: RefCell<Arc<AtomicBool>>,
    work: Work,
    /// The game is running and the window waits for it.
    playing: Cell<bool>,
    pointer: Cell<Pointer>,
    pads: RefCell<Pads>,
    /// The open pads. They are closed while the game runs: they are the game's then. So a pad
    /// alone cannot answer a dialog that this window shows during a game; that takes the mouse or
    /// the keyboard, and the hints show keys.
    reader: RefCell<Option<Box<dyn PadReader>>>,
    pad_timer: Timer,
    /// The pads' clock.
    since: Instant,
    /// Finishes what was cut short and deletes what is not needed any more. It holds the lock that
    /// the game needs.
    tidying: RefCell<Option<JoinHandle<()>>>,
    /// The number of the newest read of the disk that is shown.
    read: Cell<u64>,
    /// The same for the keys.
    keys_read: Cell<u64>,
}

/// How often the pads are read, and how often it is looked for one when there is none.
const PAD_IN_USE: Duration = Duration::from_millis(8);
const PAD_AWAITED: Duration = Duration::from_millis(500);
/// The same while another window is in front, or this one is hidden: nothing is done then with
/// what they say.
const PAD_IN_BACKGROUND: Duration = Duration::from_millis(250);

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
/// `before`: what an update did before this start.
pub fn run(
    data: &Path,
    renderer: Renderer,
    mut first: First,
    before: Option<Before>,
) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer.name().into())
        .select()?;
    let _ = slint::set_xdg_app_id("open-r63");
    first.on_second(|| on_window(|l| l.second_start()));
    let awaited = matches!(before, Some(Before::Updated { .. }));
    let mut state = State::new(Facts::quick(data));
    state.set_before(before);
    state.set_previous(guarded(WORK.previous).unwrap_or_default());
    let launcher = Rc::new(Launcher {
        view: View::new()?,
        state: RefCell::new(state),
        data: RefCell::new(data.to_path_buf()),
        claimed: RefCell::new(Some(first)),
        stop_update: RefCell::default(),
        updating: RefCell::new(None),
        setup: RefCell::new(Worker::new(data)),
        stop_import: RefCell::default(),
        work: WORK,
        playing: Cell::new(false),
        pointer: Cell::default(),
        pads: RefCell::default(),
        reader: RefCell::new(None),
        pad_timer: Timer::default(),
        since: Instant::now(),
        tidying: RefCell::new(None),
        read: Cell::new(0),
        keys_read: Cell::new(0),
    });
    LAUNCHER.set(Some(launcher.clone()));
    launcher.listen();
    launcher.refresh();
    launcher.view.app.show().inspect_err(|_| {
        launcher.claimed.take();
    })?;
    launcher
        .state
        .borrow_mut()
        .set_last_check(LastCheck::load(data));
    launcher.input(State::begin);

    // The rest needs the disk, so it comes when the window is up.
    let game = launcher.state.borrow().facts().game_dir.clone();
    slint::Timer::single_shot(Duration::ZERO, move || {
        log::note("[launcher] the window is open");
        on_window(|l| {
            l.read_disk();
            l.open_pads();
        });
        std::thread::spawn(|| {
            if system::less_motion() {
                on_window(|l| l.view.app.global::<ui::Shown>().set_less_motion(true));
            }
        });
        std::thread::spawn(move || {
            let pictures = Pictures::load(&game);
            on_window(move |l| {
                l.view.set_pictures(pictures);
                l.refresh();
            });
        });
    });
    if awaited {
        slint::Timer::single_shot(OPEN, || {
            log::note("[launcher] the update is done");
            std::thread::spawn(after_update);
        });
    }
    let ended = slint::run_event_loop_until_quit();
    // The player closed it before that second was over. The window was open, so the update is good.
    if awaited && ended.is_ok() {
        tell_opened();
    }
    launcher.end_update();
    LAUNCHER.set(None);
    // The next process can be the launcher now, whoever still has a part of this one.
    launcher.claimed.take();
    ended
}

/// A window that breaks does so at once. After this time it is there to stay.
const OPEN: Duration = Duration::from_secs(1);

/// Tells the old launcher, which waits, that this one's window is open.
fn tell_opened() {
    let Some(folder) = own_folder() else { return };
    if let Err(e) = update::opened(folder, news::VERSION) {
        log::say(format_args!(
            "[launcher] the end of the update cannot be written: {e}"
        ));
    }
}

/// The same, and keeps the old files when that one has ended.
fn after_update() {
    tell_opened();
    let Some(folder) = own_folder() else { return };
    if !update::tidy(folder, Duration::from_secs(60)) {
        log::note("[launcher] the old files are still in use; the next start keeps them");
    }
    let known = previous();
    on_window(|l| l.change(|s| s.set_previous(known)));
}

/// How long the new launcher has to open its window. Security software may look at it first.
const PATIENCE: Duration = Duration::from_secs(120);

impl Launcher {
    fn listen(self: &Rc<Self>) {
        let logic = self.view.app.global::<ui::Logic>();
        let l = Rc::downgrade(self);
        logic.on_key(move |text, ctrl, shift, repeat| {
            let Some(l) = l.upgrade() else { return false };
            let Some(act) = act_of_key(&text, ctrl, shift, repeat) else {
                let used = !ctrl && l.state.borrow_mut().letter(&text);
                if used {
                    l.refresh();
                }
                return used;
            };
            l.input(|s| s.act(act, Input::Keys));
            true
        });
        // While a function waits for its key, the page hears of no key and no button that goes down.
        // What comes up it hears: it may have gone down before.
        let l = Rc::downgrade(self);
        let mut chosen = Chosen::default();
        self.view.app.window().on_winit_window_event(move |_, e| {
            let Some(l) = l.upgrade() else {
                return EventResult::Propagate;
            };
            // Another part of the launcher may be at work with it, below a call into the window.
            let waits = l.state.try_borrow().is_ok_and(|s| s.waits_for_key());
            if chosen.takes(e) {
                return EventResult::PreventDefault;
            }
            if !waits {
                return EventResult::Propagate;
            }
            if matches!(e, WindowEvent::Focused(false)) {
                l.change(State::left);
                return EventResult::Propagate;
            }
            let Some((p, repeat)) = input::pressed(e) else {
                return EventResult::Propagate;
            };
            // A button of the mouse is a key like others here: the brackets stay for those who steer without a
            // pointer. One that is still held from before says nothing about the player's hands.
            let mouse = matches!(
                p,
                Pressed::Input(rs3_pad::Input::Mouse(_) | rs3_pad::Input::Wheel(_))
            );
            if !repeat && !mouse {
                l.state.borrow_mut().input = Input::Keys;
            }
            l.input(|s| s.pressed(p, repeat));
            if !repeat && l.state.try_borrow().is_ok_and(|s| !s.waits_for_key()) {
                chosen.ends(e);
            }
            EventResult::PreventDefault
        });
        let l = Rc::downgrade(self);
        logic.on_in_front(move || {
            if let Some(l) = l.upgrade() {
                l.hear_pads();
            }
        });
        let l = Rc::downgrade(self);
        logic.on_typed(move |text| {
            let Some(l) = l.upgrade() else { return text };
            let text = l.state.borrow_mut().typed(&text);
            l.refresh();
            text.into()
        });
        let l = Rc::downgrade(self);
        logic.on_written(move || {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.act(Act::Done, Input::Keys));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_click(move |area, i| {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.click(area, i.max(0) as usize));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_slide(move |i, share| match l.upgrade() {
            Some(l) => l.state.borrow().slide(i.max(0) as usize, share),
            None => ui::Slide::default(),
        });
        let l = Rc::downgrade(self);
        logic.on_slid(move |i, share| {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.slid(i.max(0) as usize, share));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_page(move |i| {
            if let Some(l) = l.upgrade() {
                l.input(|s| s.act(Act::Tab(i.max(0) as usize), Input::Mouse));
            }
        });
        let l = Rc::downgrade(self);
        logic.on_scroll(move |rows| {
            if let Some(l) = l.upgrade() {
                l.change(|s| s.scroll(rows as isize));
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
        let l = Rc::downgrade(self);
        self.view.app.window().on_close_requested(move || {
            if let Some(l) = l.upgrade()
                && !l.may_close()
            {
                return CloseRequestResponse::KeepWindowShown;
            }
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        });
    }

    /// Not in the middle of a copy: that asks the player first, and stops it cleanly.
    fn may_close(&self) -> bool {
        let may = self.state.borrow_mut().may_close();
        self.refresh();
        may && self.stops()
    }

    /// Ends an update that has not begun to swap the files, if there is one. `false`: it has, and the launcher
    /// stays until the new one is open or the old files are back.
    fn stops(&self) -> bool {
        let stops = self.stop_update.borrow().ask();
        if !stops {
            self.change(|s| s.update_swaps(true));
        }
        stops
    }

    /// Does a part of Setup's work on a thread of its own.
    fn setup_job(self: &Rc<Self>, turn: u64, job: Job) {
        let (worker, work) = (self.setup.borrow().clone(), self.work);
        match job {
            Job::StopCopy => worker.stop.store(true, Relaxed),
            Job::Open(dir) => system::open(dir.as_os_str()),
            Job::UseData(dir) => {
                std::thread::spawn(move || {
                    let used = guarded(|| setup_work::use_data(&dir, choose_data_dir))
                        .unwrap_or_else(|| Err(NoFolder::Present(FAULT.into())));
                    let facts = used.as_ref().ok().map(|(data, _)| Facts::load(data));
                    on_window(move |l| {
                        let used = used.map(|(data, first)| l.use_data(data, first));
                        // All reads that have begun by now are of the folder before.
                        let facts = facts.map(|f| (next_read(), f));
                        l.setup_did(turn, facts, Did::Data(used));
                    });
                });
            }
            job => {
                let copies = matches!(job, Job::Copy { .. });
                // The old one stays set for a copy that was told to stop.
                let worker = if copies {
                    let stop = Arc::default();
                    self.setup.borrow_mut().stop = Arc::clone(&stop);
                    Worker { stop, ..worker }
                } else {
                    worker
                };
                let failed = failure_of(&job);
                let tidying = copies.then(|| self.tidying.take()).flatten();
                std::thread::spawn(move || {
                    // It holds the lock that the copy needs.
                    if let Some(t) = tidying {
                        let _ = t.join();
                    }
                    let tell = |did: Did| {
                        // The profiles are other ones now.
                        let changes = matches!(did, Did::Copied(_) | Did::CheckedAgain(_));
                        let facts = changes.then(|| {
                            let at = next_read();
                            guarded(|| (work.facts)(&worker.data)).map(|f| (at, f))
                        });
                        let facts = facts.flatten();
                        on_window(move |l| l.setup_did(turn, facts, did));
                    };
                    if guarded(|| (work.setup)(&worker, job, &mut |did| tell(did))).is_none()
                        && let Some(did) = failed
                    {
                        tell(did);
                    }
                });
            }
        }
    }

    /// `facts` with the number of the read that found them.
    fn setup_did(self: &Rc<Self>, turn: u64, facts: Option<(u64, Facts)>, did: Did) {
        // Verify may have put the game's own pictures back.
        let new_files = matches!(did, Did::Copied(Ok(_)) | Did::CheckedAgain(Ok(_)));
        self.input(|s| {
            if let Some((_, facts)) = facts.filter(|(at, _)| is_newest(&self.read, *at)) {
                s.set_facts(facts);
            }
            s.setup_did(turn, did)
        });
        // Setup ends with the game's own art, and Home needs it.
        if new_files {
            let game = self.state.borrow().facts().game_dir.clone();
            std::thread::spawn(move || {
                let pictures = Pictures::load(&game);
                on_window(move |l| {
                    l.view.set_pictures(pictures);
                    l.refresh();
                });
            });
        }
    }

    /// The player's data is here from now on.
    fn use_data(self: &Rc<Self>, data: PathBuf, mut first: First) -> PathBuf {
        first.on_second(|| on_window(|l| l.second_start()));
        log::open(&data);
        self.claimed.replace(Some(first));
        self.setup.borrow_mut().data.clone_from(&data);
        self.data.replace(data.clone());
        self.state
            .borrow_mut()
            .set_last_check(LastCheck::load(&data));
        data
    }

    /// Does a part of the Mods page's work on a thread of its own.
    fn mods_job(self: &Rc<Self>, turn: u64, job: mods::Job) {
        use mods::Job;
        if matches!(job, Job::StopImport) {
            return self.stop_import.borrow().store(true, Relaxed);
        }
        if matches!(job, Job::Import { .. }) {
            self.stop_import.take();
        }
        let worker = mods_work::Worker {
            data: self.data.borrow().clone(),
            stock: self.setup.borrow().stock.clone(),
            stop: self.stop_import.borrow().clone(),
        };
        let (work, failed) = (self.work, mods_failure(&job));
        // It holds the lock that a change of the profiles needs.
        let changes = !matches!(
            job,
            Job::Look(_) | Job::Space | Job::AskSystem { .. } | Job::List(_)
        );
        let tidying = changes.then(|| self.tidying.take()).flatten();
        std::thread::spawn(move || {
            if let Some(t) = tidying {
                let _ = t.join();
            }
            let tell = |did: mods::Did| {
                let ended = changes && !matches!(did, mods::Did::Progress(_));
                let at = ended.then(next_read);
                on_window(move |l| {
                    // A read from before the change does not know of it.
                    if let Some(at) = at {
                        is_newest(&l.read, at);
                    }
                    l.input(|s| s.mods_did(turn, did));
                });
            };
            if guarded(|| (work.mods)(&worker, job, &mut |did| tell(did))).is_none()
                && let Some(did) = failed
            {
                tell(did);
            }
            // The answer does not wait for this: the drive can be slow.
            if changes {
                read_facts(work, &worker.data);
            }
        });
    }

    /// Saves keys on a thread of its own, and shows what the keys are then.
    fn save_keys(&self, save: KeySave) {
        let (data, work) = (self.data.borrow().clone(), self.work);
        // It holds the lock that the save needs.
        let tidying = self.tidying.take();
        let saving = std::thread::spawn(move || {
            if let Some(t) = tidying {
                let _ = t.join();
            }
            let begun = next_read();
            let (how, view) = guarded(|| save_keys(work, &data, &save)).unwrap_or_else(|| {
                let view = guarded(|| (work.keys)(&data)).unwrap_or_else(no_keys);
                (KeysSaved::No(FAULT.into()), view)
            });
            // After a save it has what was saved: a read that began before that is older.
            let at = match how {
                KeysSaved::Yes => next_read(),
                _ => begun,
            };
            on_window(move |l| {
                let view = is_newest(&l.keys_read, at).then_some(view);
                l.input(|s| s.keys_saved(how, view));
            });
        });
        // What needs the lock next waits for this too.
        self.tidying.replace(Some(saving));
    }

    /// Reads what is in the profiles, and deletes what is not needed any more. The first does not
    /// wait for the second, but PLAY does.
    fn read_disk(&self) {
        let (data, work) = (self.data.borrow().clone(), self.work);
        // Each time that the disk is another one: when the profiles are settled, and at the end.
        let (tell, changed) = std::sync::mpsc::channel::<()>();
        let from = data.clone();
        self.change(State::set_looking);
        let tidy = std::thread::spawn(move || {
            let rest = guarded(|| (work.tidy)(&from)).flatten();
            let more = rest.is_some();
            on_window(move |l| l.change(|s| s.set_tidying(more)));
            let _ = tell.send(());
            if let Some(rest) = rest {
                let _ = guarded(rest);
                on_window(|l| l.change(|s| s.set_tidying(false)));
                let _ = tell.send(());
            }
        });
        self.tidying.replace(Some(tidy));
        std::thread::spawn(move || {
            for () in changed {
                read_facts(work, &data);
            }
        });
    }

    fn open_pads(self: &Rc<Self>) {
        self.reader.replace((self.work.pads)());
        if self.reader.borrow().is_none() {
            return;
        }
        let l = Rc::downgrade(self);
        self.pad_timer
            .start(TimerMode::Repeated, PAD_IN_USE, move || {
                if let Some(l) = l.upgrade() {
                    l.hear_pads();
                }
            });
    }

    fn close_pads(&self) {
        self.pad_timer.stop();
        self.reader.replace(None);
        self.pads.borrow_mut().closed();
        self.change(State::pad_unplugged);
    }

    fn hear_pads(self: &Rc<Self>) {
        // Hidden is no case of its own: the window is hidden for the game only, and then no pad is
        // open.
        let active = self.view.app.get_active() && !self.view.app.window().is_minimized();
        let Some(polled) = self.reader.borrow_mut().as_mut().map(|r| r.poll(active)) else {
            return;
        };
        let every = if polled.is_empty() {
            PAD_AWAITED
        } else if !active {
            PAD_IN_BACKGROUND
        } else {
            PAD_IN_USE
        };
        if self.pad_timer.interval() != every {
            self.pad_timer.set_interval(every);
        }
        let now = self.since.elapsed().as_secs_f64();
        let heard = self.pads.borrow_mut().hear(now, &polled, active);
        for h in heard {
            match h {
                Heard::Used(pad) => self.state.borrow_mut().pad_used(pad),
                Heard::Unplugged => self.change(State::pad_unplugged),
                Heard::Act(act) => self.input(|s| s.act(act, Input::Pad)),
            }
            if self.playing.get() {
                break;
            }
        }
    }

    fn refresh(&self) {
        let mut state = self.state.borrow_mut();
        state.set_stacked(self.view.stacked());
        state.set_screen_size(self.view.screen_size());
        state.set_dialog_lie(self.view.dialog_lie());
        self.view.show(&state);
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.borrow_mut());
        self.refresh();
    }

    fn input(self: &Rc<Self>, f: impl FnOnce(&mut State) -> Vec<Effect>) {
        let effects = {
            let mut s = self.state.borrow_mut();
            s.set_setup_page(self.view.setup_page());
            s.set_lie(self.view.lie());
            s.set_dialog_lie(self.view.dialog_lie());
            f(&mut s)
        };
        self.refresh();
        for e in effects {
            self.do_it(e);
        }
    }

    fn do_it(self: &Rc<Self>, effect: Effect) {
        let (data, work) = (self.data.borrow().clone(), self.work);
        match effect {
            Effect::Quit => {
                if self.stops() {
                    let _ = slint::quit_event_loop();
                }
            }
            Effect::OpenSteam => system::open(system::STEAM_PAGE.as_ref()),
            Effect::OpenFile(p) => system::open(p.as_os_str()),
            Effect::Play(profile) => self.play(profile),
            Effect::Mods(turn, job) => self.mods_job(turn, job),
            // These are small files, and here one press cannot overtake another.
            Effect::ReadSettings => {
                self.change(|s| {
                    s.settings_read(settings_edit::read(&data));
                    s.speed_read(Speed::read(&data));
                });
                show_keys(work, data);
            }
            Effect::SaveSettings(changes) => {
                let changes: Vec<_> = changes.iter().map(|(k, v)| (*k, v.as_deref())).collect();
                let saved = settings_edit::change(&data, &changes);
                // Automatic is also its default.
                let automatic = |v: &Option<&str>| v.is_none_or(|v| v == speed::AUTO);
                let mut all = changes.iter();
                let chosen = all.any(|(k, v)| *k == speed::KEY && automatic(v));
                if chosen && saved.is_ok() {
                    native_marker::forget(&data);
                }
                self.change(|s| {
                    s.settings_saved(saved);
                    s.speed_read(Speed::read(&data));
                });
                // Without squad orders the profiles have other functions.
                if changes.iter().any(|(k, _)| *k == "squad_orders") {
                    show_keys(work, data.clone());
                }
            }
            Effect::SaveKeys(save) => self.save_keys(save),
            Effect::SetUpdateCheck(on) => {
                let saved = set_update_check(&data, on);
                self.input(|s| s.update_check_saved(on, saved));
            }
            Effect::CheckReleases => {
                std::thread::spawn(move || {
                    let (result, last) = guarded(|| check_releases(&data, work.releases))
                        .unwrap_or_else(|| (Err(FAULT.into()), LastCheck::load(&data)));
                    let newer = matches!(&result, Ok(l) if l.newer.is_some());
                    let can = newer
                        .then(|| guarded(work.may_update).unwrap_or_else(|| Err(FAULT.into())));
                    on_window(|l| {
                        l.change(|s| {
                            s.releases_checked(result, last);
                            if let Some(can) = can {
                                s.update_looked(can);
                            }
                        });
                    });
                });
            }
            Effect::OpenPage(url) => system::open_page(&url),
            Effect::ReadRuns => self.change(|s| s.runs_read(report::runs(&data))),
            Effect::MakeReport(turn, run) => {
                let asked = Asked {
                    run,
                    build: rs3_launch::build_text!().into(),
                    screen: self.view.screen_size(),
                };
                std::thread::spawn(move || {
                    let how = guarded(|| (work.report)(&data, &asked))
                        .unwrap_or_else(|| Err(FAULT.into()));
                    on_window(move |l| l.change(|s| s.report_made(turn, how)));
                });
            }
            Effect::Copy(text) => self.view.app.invoke_copy(text.into()),
            Effect::ScrollDialog(to) => self.view.scroll_dialog(to),
            Effect::LookAtUpdate => {
                std::thread::spawn(move || {
                    let can = guarded(work.may_update).unwrap_or_else(|| Err(FAULT.into()));
                    on_window(|l| l.change(|s| s.update_looked(can)));
                });
            }
            Effect::Update(tag) => self.update(Ok(tag)),
            Effect::GoBack(to) => self.update(Err(to)),
            Effect::StopUpdate => {
                if !self.stop_update.borrow().ask() {
                    self.change(|s| s.update_swaps(false));
                }
            }
            Effect::ScrollPage(to) => self.view.app.invoke_scroll_page(to),
            Effect::Setup(turn, job) => self.setup_job(turn, job),
            Effect::Scroll(to) => self.view.app.invoke_scroll_setup(to),
            Effect::CheckAgain => {
                std::thread::spawn(move || {
                    let result =
                        guarded(|| (work.check)(&data)).unwrap_or_else(|| Err(FAULT.into()));
                    let (at, facts) = (next_read(), guarded(|| (work.facts)(&data)));
                    on_window(move |l| {
                        let facts = facts.filter(|_| is_newest(&l.read, at));
                        l.change(|s| s.checked(facts, result));
                    });
                });
            }
            Effect::Repair(name) => {
                std::thread::spawn(move || {
                    let result = guarded(|| (work.repair)(&data, &name))
                        .unwrap_or_else(|| Err(RepairError::Io(FAULT.into())));
                    let (at, facts) = (next_read(), guarded(|| (work.facts)(&data)));
                    on_window(move |l| {
                        let facts = facts.filter(|_| is_newest(&l.read, at));
                        l.change(|s| s.repaired(&name, facts, result));
                    });
                });
            }
        }
    }

    /// Installs the release with this tag, or the kept version that `Err` names, on a thread of its own, starts
    /// the new launcher and ends this one.
    fn update(self: &Rc<Self>, to: Result<String, String>) {
        let work = self.work;
        let Some(folder) = own_folder().map(Path::to_path_buf) else {
            return self.input(|s| s.update_failed(Failure::Kept(FAULT.into())));
        };
        let (running, data) = (news::VERSION.into(), self.data.borrow().clone());
        let wanted = match to {
            Ok(tag) => Wanted::Release(Update {
                source: Source::project(),
                folder,
                running,
                tag,
                data: data.clone(),
            }),
            Err(to) => Wanted::Kept(Back {
                folder,
                running,
                data: data.clone(),
                to,
            }),
        };
        let stop: Arc<Stop> = Arc::default();
        self.stop_update.replace(stop.clone());
        // It holds the lock that keeps games away.
        let tidying = self.tidying.take();
        let updating = std::thread::spawn(move || {
            if let Some(t) = tidying {
                let _ = t.join();
            }
            log::say(match &wanted {
                Wanted::Release(u) => format!("[launcher] updating to {}", u.tag),
                Wanted::Kept(b) => format!("[launcher] going back to {}", b.to),
            });
            let failed = guarded(|| install(work, &wanted, &data, &stop));
            // After a panic nobody knows how the files are. The next start looks at them.
            let failed = failed.unwrap_or_else(|| Err(Failure::NotBack(FAULT.into())));
            match failed {
                Ok(()) => {
                    log::say("[launcher] the new version is open, so this one ends");
                    let _ = slint::invoke_from_event_loop(|| {
                        let _ = slint::quit_event_loop();
                    });
                }
                Err(why) => {
                    log::say(format_args!("[launcher] no update: {why:?}"));
                    on_window(move |l| {
                        // The launcher may end again.
                        l.stop_update.take();
                        l.input(|s| s.update_failed(why));
                    });
                }
            }
        });
        self.updating.replace(Some(updating));
    }

    /// The launcher ends: a download stops, and what it wrote is deleted.
    fn end_update(&self) {
        self.stop_update.borrow().ask();
        let Some(updating) = self.updating.take() else {
            return;
        };
        let begun = Instant::now();
        while !updating.is_finished() && begun.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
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
        let data = self.data.borrow().clone();
        let last = Some(req.profile.clone());
        if let Err(e) = SetupState::update(&data, |s| s.last_profile = last) {
            log::say(format_args!(
                "[launcher] the last played profile is not remembered: {e}"
            ));
        }
        self.close_pads();
        if let Err(e) = self.view.app.hide() {
            log::say(format_args!("[launcher] the window stays: {e}"));
        }
        let work = self.work;
        let tidying = self.tidying.take();
        std::thread::spawn(move || {
            if let Some(t) = tidying {
                let _ = t.join();
            }
            let how = guarded(|| play_until_it_ends(|| (work.play)(&req)))
                .unwrap_or_else(|| Ended::CouldNotStart(FAULT.into()));
            let (at, profile, end) = (next_read(), req.profile.clone(), how.clone());
            on_window(move |l| {
                // A read from before the end does not know of it.
                is_newest(&l.read, at);
                l.playing.set(false);
                l.change(|s| s.ended(&profile, end));
                l.to_front();
                l.open_pads();
            });
            // The window does not wait for these: the drive can be slow.
            let report = match &how {
                Ended::Crashed {
                    report,
                    reached_menu: false,
                    ..
                } => Some(report.clone()),
                Ended::CouldNotStart(_) => Some(None),
                _ => None,
            };
            if let Some(report) = report {
                let found = guarded(|| (work.trouble)(&data, &req.profile, report));
                on_window(move |l| l.change(|s| s.files_checked(&req.profile, &how, found)));
            }
            read_facts(work, &data);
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
            log::say(format_args!(
                "[launcher] the window does not come back: {e}"
            ));
            let _ = slint::quit_event_loop();
        }
    }
}

/// So long an update waits for a report that is being made.
const REPORT: Duration = Duration::from_secs(60);

/// The whole update. `Ok`: the new launcher is open.
fn install(work: Work, wanted: &Wanted, data: &Path, stop: &Stop) -> Result<(), Failure> {
    let may = match wanted {
        Wanted::Release(_) => work.may_update,
        Wanted::Kept(_) => work.may_go_back,
    };
    may().map_err(Failure::Kept)?;
    let mut told: Option<(Step, Instant)> = None;
    let mut tell = |step: Step| {
        // A download says each piece.
        let again = |(last, at): &(Step, Instant)| {
            std::mem::discriminant(last) == std::mem::discriminant(&step)
                && at.elapsed() < Duration::from_millis(60)
        };
        let whole = matches!(step, Step::Download { done, total } if done == total);
        if told.as_ref().is_none_or(|t| whole || !again(t)) {
            told = Some((step, Instant::now()));
            on_window(move |l| l.change(|s| s.update_step(step)));
        }
    };
    let hand_over = (work.install)(wanted, stop, &mut tell)?;
    tell(Step::Restart);
    // The new launcher needs the right to this data folder. A report that is being made is finished first.
    let begun = Instant::now();
    loop {
        let late = begun.elapsed() >= REPORT;
        let (tell, given) = std::sync::mpsc::channel();
        on_window(move |l| {
            let waits = !late && l.state.borrow().is_making_report();
            if !waits {
                l.claimed.take();
            }
            let _ = tell.send(waits);
        });
        match given.recv() {
            Ok(true) => std::thread::sleep(Duration::from_millis(200)),
            Ok(false) => break,
            // Without a window this launcher ends, and the next start is the new one.
            Err(_) => return Ok(()),
        }
    }
    hand_over(PATIENCE).inspect_err(|_| {
        let first = single::claim(data);
        on_window(move |l| {
            if let Some(mut first) = first {
                first.on_second(|| on_window(|l| l.second_start()));
                l.claimed.replace(Some(first));
            }
        });
    })
}

/// What a job says when it broke off with a panic.
fn failure_of(job: &Job) -> Option<Did> {
    let broken = || CheckError::Unreadable(FAULT.into());
    Some(match job {
        Job::Find => Did::Found(Vec::new()),
        Job::Check(_) => Did::Checked {
            look: Err(broken()),
            no_data: None,
        },
        Job::Space => Did::Space(None),
        Job::Copy { .. } => Did::Copied(Err(FAULT.to_string().into())),
        Job::CheckAgain(_) => Did::CheckedAgain(Err(FAULT.into())),
        Job::LookAtPack { .. } => Did::Pack(Err(FAULT.into())),
        Job::AskSystem { .. } => Did::Picked(Picked::NoWindow),
        Job::List(dir) => Did::Listed(Listing {
            dir: dir.clone(),
            error: Some(FAULT.into()),
            ..Listing::default()
        }),
        Job::StopCopy | Job::Decline(_) | Job::UseData { .. } | Job::Open(_) => return None,
    })
}

/// The same for the Mods page's.
fn mods_failure(job: &mods::Job) -> Option<mods::Did> {
    use mods::{Did, Job};
    let fault = || FAULT.to_string();
    Some(match job {
        Job::Rename { .. } => Did::Renamed(Err(RenameError::Io(fault()))),
        Job::Remove { .. } => Did::Removed(Err(fault())),
        Job::Restore(_) => Did::Restored(Err(fault())),
        Job::DeleteNow(_) => Did::Deleted(Err(fault())),
        Job::OriginalHud { .. } => Did::HudSet(Err(fault())),
        Job::Look(_) => Did::Looked(Err(fault())),
        Job::Space => Did::Space(None),
        Job::Import { .. } => Did::Imported(Err(SetupError {
            text: fault(),
            lost: true,
            ..SetupError::default()
        })),
        Job::AskSystem { .. } => Did::Picked(Picked::NoWindow),
        Job::List(dir) => Did::Listed(Listing {
            dir: dir.clone(),
            error: Some(fault()),
            ..Listing::default()
        }),
        Job::StopImport => return None,
    })
}

/// The reads of the disk are numbered as they begin, and so are the changes to it as they end: one
/// that took long never hides what came after it began.
static READS_BEGUN: AtomicU64 = AtomicU64::new(0);

fn next_read() -> u64 {
    READS_BEGUN.fetch_add(1, Relaxed) + 1
}

/// Whether nothing newer is shown yet. Then this is the newest.
fn is_newest(shown: &Cell<u64>, at: u64) -> bool {
    let newest = at > shown.get();
    shown.set(at.max(shown.get()));
    newest
}

/// Reads the facts, and shows them when that is done.
fn read_facts(work: Work, data: &Path) {
    let at = next_read();
    if let Some(facts) = guarded(|| (work.facts)(data)) {
        on_window(move |l| {
            if is_newest(&l.read, at) {
                l.change(|s| s.set_facts(facts));
            }
        });
    }
}

/// The keys after a panic.
fn no_keys() -> KeysView {
    KeysView::unreadable(FAULT.trim_end_matches('.').into())
}

/// Saves the keys, unless that would do something else than what the player was told. And the keys then:
/// all profiles are read once, and once more after a save that failed.
fn save_keys(work: Work, data: &Path, save: &KeySave) -> (KeysSaved, KeysView) {
    let read = || (work.keys)(data);
    let now = save.told.as_ref().map(|told| (told, read()));
    if let Some((told, now)) = &now
        && now.unreadable.is_none()
        && now.difference(&now.after(&save.changes)) != **told
    {
        return (KeysSaved::Changed, now.clone());
    }
    let now = now.map(|(_, now)| now);
    match (work.save_keys)(data, &save.changes) {
        Ok(()) => {
            // One that could not be read is read again: something was saved.
            let now = now.filter(|v| v.unreadable.is_none());
            let after = now.map(|v| v.after(&save.changes));
            (KeysSaved::Yes, after.unwrap_or_else(read))
        }
        // A part may be saved: what is on the disk now is shown.
        Err(why) => (KeysSaved::No(why), read()),
    }
}

/// Reads the keys on a thread of its own, and shows them when that is done.
fn show_keys(work: Work, data: PathBuf) {
    let at = next_read();
    std::thread::spawn(move || {
        let view = guarded(|| (work.keys)(&data)).unwrap_or_else(no_keys);
        on_window(move |l| {
            if is_newest(&l.keys_read, at) {
                l.change(|s| s.keys_read(view));
            }
        });
    });
}

fn play_until_it_ends(mut play: impl FnMut() -> Ended) -> Ended {
    loop {
        match play() {
            Ended::Restart => {}
            how => return how,
        }
    }
}

/// This program's file, as it was at the first call: an update moves the file of a program that runs, and
/// the system may name its new place then. `main` calls it before anything else.
pub fn own_program() -> Option<&'static Path> {
    static OWN: OnceLock<Option<PathBuf>> = OnceLock::new();
    OWN.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// The folder with our programs.
pub fn own_folder() -> Option<&'static Path> {
    own_program()?.parent()
}

/// A program of the download, which is in the launcher's own folder.
pub fn beside(name: &str) -> PathBuf {
    let file = update::program(name);
    own_folder().map_or_else(|| file.clone().into(), |f| f.join(&file))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, AtomicUsize};
    use std::sync::mpsc::{Receiver, Sender, channel};

    use rs3_pad::PadState;
    use rs3_pad::layout::Btn;
    use slint::platform::WindowEvent;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{EventLoopProxy, Key, Platform, WindowAdapter};
    use slint::{EventLoopError, PlatformError, SharedString};

    use super::*;
    use crate::facts::{Profile, VANILLA};
    use crate::input::{PadNow, Polled};
    use crate::setup_flow::{Copied, Found};
    use rs3_launch::devenv::native_marker::{Deaths, Key as Build, Marker, Verdict};
    use rs3_launch::launcher::LastRun;
    use rs3_launch::setup::run::{Amount, Have, PlannedProfile, Preview};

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

    /// How many times the launcher has ended.
    static QUITS: AtomicU32 = AtomicU32::new(0);

    impl EventLoopProxy for Proxy {
        fn quit_event_loop(&self) -> Result<(), EventLoopError> {
            QUITS.fetch_add(1, Relaxed);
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
        tidy: |_| None,
        check: |_| panic!("check"),
        repair: |_, _| panic!("repair"),
        setup: |_, _, _| panic!("setup"),
        mods: |_, _, _| panic!("mods"),
        releases: |_| panic!("a request"),
        may_update: || panic!("a look"),
        may_go_back: || panic!("a look for the way back"),
        install: |_, _, _| panic!("install"),
        previous: || panic!("a look for the version before"),
        keys: |_| panic!("keys"),
        save_keys: |_, _| panic!("save keys"),
        report: |_, _| panic!("a report"),
        pads: || None,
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
            data: RefCell::new(data.to_path_buf()),
            claimed: RefCell::new(None),
            stop_update: RefCell::default(),
            updating: RefCell::new(None),
            setup: RefCell::new(Worker::new(data)),
            stop_import: RefCell::default(),
            work,
            playing: Cell::new(false),
            pointer: Cell::default(),
            pads: RefCell::default(),
            reader: RefCell::new(None),
            pad_timer: Timer::default(),
            since: Instant::now(),
            tidying: RefCell::new(None),
            read: Cell::new(0),
            keys_read: Cell::new(0),
        });
        LAUNCHER.set(Some(l.clone()));
        l.view.app.show().unwrap();
        l
    }

    /// How many times the made-up pads were opened and closed.
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    static CLOSED: AtomicUsize = AtomicUsize::new(0);
    /// Their buttons.
    static HELD: AtomicU32 = AtomicU32::new(0);
    /// Whether they were asked for the window in front.
    static IN_FRONT: AtomicBool = AtomicBool::new(false);

    struct MadeUp;

    impl PadReader for MadeUp {
        fn poll(&mut self, active: bool) -> Vec<Polled> {
            IN_FRONT.store(active, Relaxed);
            let state = PadState {
                buttons: HELD.load(Relaxed),
                ..PadState::default()
            };
            vec![(1, PadNow::new(0x28DE, 0x1302, false), Some(state))]
        }
    }

    impl Drop for MadeUp {
        fn drop(&mut self) {
            CLOSED.fetch_add(1, Relaxed);
        }
    }

    fn made_up_pads() -> Option<Box<dyn PadReader>> {
        OPENED.fetch_add(1, Relaxed);
        Some(Box::new(MadeUp))
    }

    fn opened_and_closed() -> (usize, usize) {
        (OPENED.load(Relaxed), CLOSED.load(Relaxed))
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
        answer_of(&events, "its files");
        assert!(!l.playing.get() && open(&l));
        assert_eq!(l.state.borrow().dialog_view().title, "ZOMBIES CAN'T START");
        l.input(|s| s.act(Act::Back, Input::Pad));
        l.input(|s| s.act(Act::Activate, Input::Pad));
        assert!(l.playing.get(), "PLAY works again");
        answer_of(&events, "play again");
        answer_of(&events, "its files again");

        // How the game ended is kept when what comes after it fails.
        let crashes = Work {
            play: |_| Ended::Crashed {
                report: None,
                session: None,
                reached_menu: false,
            },
            ..FAILS
        };
        let l = launcher(crashes, d.path());
        l.input(|s| s.act(Act::Activate, Input::Pad));
        answer_of(&events, "a crash");
        assert!(!l.playing.get() && open(&l));
        assert_eq!(l.state.borrow().dialog_view().title, "THE GAME CRASHED");
        answer_of(&events, "a look at its files that broke off");
        let to_do = l.state.borrow().home().preview.pairs;
        let to_do = slint::Model::row_data(&to_do, 1).unwrap().value;
        assert!(to_do.contains("could not be checked"), "{to_do}");

        let l = launcher(FAILS, d.path());
        l.input(|s| s.act(Act::Secondary, Input::Pad));
        assert!(l.state.borrow().is_busy());
        answer_of(&events, "repair");
        assert!(!l.state.borrow().is_busy());
        assert_eq!(l.state.borrow().dialog_view().title, "THE REPAIR STOPPED");
        l.input(|s| s.act(Act::Back, Input::Pad));

        // A report about a problem that cannot be made.
        l.input(|s| s.act(Act::Report, Input::Pad));
        l.input(|s| s.act(Act::Activate, Input::Pad));
        assert_eq!(l.state.borrow().dialog_view().title, "MAKING THE ZIP");
        answer_of(&events, "a report");
        let says = l.state.borrow().dialog_view();
        assert_eq!(says.title, "THE ZIP WAS NOT MADE");
        assert_eq!(says.text, FAULT);
        l.input(|s| s.act(Act::Back, Input::Pad));

        // Vanilla is blocked.
        l.input(|s| s.act(Act::Up, Input::Pad));
        l.input(|s| s.act(Act::Refresh, Input::Pad));
        assert!(l.state.borrow().is_busy());
        answer_of(&events, "check");
        assert!(!l.state.borrow().is_busy());
        let help = l.state.borrow().home().help.head;
        assert_eq!(help, "The game folder could not be checked.");

        // The pads are closed while the game runs.
        let quits = Work {
            play: |_| {
                assert_eq!(opened_and_closed(), (1, 1));
                Ended::Quit
            },
            pads: made_up_pads,
            facts: |_| Facts::default(),
            ..FAILS
        };
        let l = launcher(quits, d.path());
        l.listen();
        l.view
            .app
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        l.open_pads();
        l.hear_pads();
        HELD.store(Btn::South.bit(), Relaxed);
        assert!(!l.playing.get());
        l.hear_pads();
        assert!(l.playing.get() && l.reader.borrow().is_none());
        l.hear_pads();
        // No pad can answer what is shown now, so nothing says it could.
        l.second_start();
        let title = l.state.borrow().dialog_view().title;
        assert_eq!(title, "THE GAME IS ALREADY RUNNING");
        assert_eq!(l.state.borrow().input, Input::Keys);
        l.input(|s| s.act(Act::Back, Input::Keys));
        answer_of(&events, "a game");
        assert!(!l.playing.get() && !l.state.borrow().dialog_view().open);
        assert_eq!(opened_and_closed(), (2, 1), "opened again");
        answer_of(&events, "the facts after it");
        l.hear_pads();
        assert!(!l.playing.get(), "A is still held from the game");
        // In the background they are not listened to.
        HELD.store(0, Relaxed);
        l.hear_pads();
        assert_eq!(l.state.borrow().input, Input::Keys, "until it is pressed");
        HELD.store(Btn::DRight.bit(), Relaxed);
        l.hear_pads();
        assert_eq!(l.state.borrow().input, Input::Pad);
        assert_eq!(l.pad_timer.interval(), PAD_IN_USE);
        assert!(IN_FRONT.load(Relaxed));
        let window_active = |on| {
            let w = l.view.app.window();
            w.dispatch_event(WindowEvent::WindowActiveChanged(on));
        };
        window_active(false);
        slint::platform::update_timers_and_animations();
        HELD.store(Btn::RShoulder.bit(), Relaxed);
        l.hear_pads();
        assert_eq!(l.state.borrow().screen, Screen::Home);
        assert_eq!(l.pad_timer.interval(), Duration::from_millis(250));
        assert!(!IN_FRONT.load(Relaxed), "the desktop has its mouse");
        // In front again they are looked at at once.
        window_active(true);
        slint::platform::update_timers_and_animations();
        assert_eq!(l.pad_timer.interval(), PAD_IN_USE);
        assert!(IN_FRONT.load(Relaxed));
        l.hear_pads();
        assert_eq!(l.state.borrow().screen, Screen::Home, "held from before");
        setup_works_beside_the_window(&events, &d);
        an_old_read_does_not_undo_setup(&events, &d);
        the_saves_are_read_before_the_tidying_ends(&events, &d);
        a_change_waits_for_the_keys_and_an_old_read_replaces_nothing(&events, &d);
        the_keys_are_read_once_for_a_save(d.path());
        the_window_does_not_wait_for_the_disk(&events, &d);
        automatic_again_forgets_the_crashes();
    }

    /// The page shows what the files say, and choosing Automatic is the player's way to try the
    /// fast mode again. A file of the last run that cannot be read is no reason to fail.
    fn automatic_again_forgets_the_crashes() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path();
        let own = "# mine\nfov = 90\nnew_thing = 7\n";
        std::fs::write(data.join(rs3_launch::settings::FILE), own).unwrap();
        let l = launcher(FAILS, data);
        let speed = || l.state.borrow().facts().speed.clone();
        let save = |key, value: Option<&str>| {
            l.do_it(Effect::SaveSettings(vec![(key, value.map(String::from))]));
        };
        let die = |n: u32| {
            for _ in 0..n {
                let key = speed::game();
                drop(Marker::write(data, &key).unwrap());
                native_marker::check(data, &key);
            }
            l.do_it(Effect::ReadSettings);
            assert_eq!(speed().deaths.counted, n);
        };
        // The crashes of another build are not this one's: an update brings the fast mode back.
        let old = Build::here("0.0.1 before");
        for _ in 0..2 {
            drop(Marker::write(data, &old).unwrap());
            native_marker::check(data, &old);
        }
        l.do_it(Effect::ReadSettings);
        assert_eq!(speed().deaths, Deaths::default());
        assert_eq!(native_marker::check(data, &speed::game()), Verdict::Go);
        let last = LastRun::path(data);
        for (text, want) in [
            (
                r#"{"ok": true, "restart": false, "reached_menu": true}"#,
                None,
            ),
            (r#"{"ok": true, "exec": 7}"#, None),
            ("{", None),
            ("", None),
            (
                r#"{"ok": true, "restart": false, "reached_menu": true, "exec": "warp"}"#,
                None,
            ),
            (
                r#"{"ok": true, "restart": false, "reached_menu": true, "exec": "native"}"#,
                Some(true),
            ),
            (
                r#"{"ok": true, "restart": false, "reached_menu": true, "exec": "jit"}"#,
                Some(false),
            ),
        ] {
            std::fs::write(&last, text).unwrap();
            l.do_it(Effect::ReadSettings);
            assert_eq!(speed().last.map(|l| l.fast), want, "{text}");
        }
        die(2);
        // Another setting, and Safe, are no such choice.
        save("fov", Some("95"));
        save("exec", Some("safe"));
        assert_eq!(speed().deaths.counted, 2);
        save("exec", Some("auto"));
        assert_eq!(speed().deaths, Deaths::default());
        let key = speed::game();
        assert_eq!(native_marker::check(data, &key), Verdict::Go);
        // Its default is Automatic too.
        die(2);
        save("exec", None);
        assert_eq!(speed().deaths, Deaths::default());
        let text = settings_edit::read(data).unwrap();
        assert_eq!(text, own.replace("90", "95"));
        // What is not saved was not chosen.
        die(2);
        let file = data.join(rs3_launch::settings::FILE);
        std::fs::write(&file, [0xFF, 0xFE, 0x00]).unwrap();
        save("exec", Some("auto"));
        assert_eq!(speed().deaths.counted, 2);
        assert_eq!(std::fs::read(&file).unwrap(), [0xFF, 0xFE, 0x00]);
    }

    /// How far the made-up disk answers: a read with a higher number hangs.
    static READS: AtomicUsize = AtomicUsize::new(0);

    fn hangs(at: usize) {
        while READS.load(Relaxed) < at {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// What became of the game or of a profile is shown at once, also when the drive is slow.
    fn the_window_does_not_wait_for_the_disk(events: &Receiver<Event>, d: &tempfile::TempDir) {
        let named = |names: &[&str]| -> Vec<Profile> {
            let profile = |n: &&str| Profile {
                name: n.to_string(),
                ..Profile::default()
            };
            names.iter().map(profile).collect()
        };
        let crashes = Work {
            play: |_| Ended::Crashed {
                report: None,
                session: None,
                reached_menu: false,
            },
            trouble: |_, _, _| {
                hangs(1);
                Trouble {
                    damaged: vec!["System/Zombies.u".into()],
                    ..Trouble::default()
                }
            },
            facts: |_| {
                hangs(2);
                Facts {
                    used: 2,
                    ..Facts::default()
                }
            },
            ..FAILS
        };
        let l = launcher(crashes, d.path());
        let mut f = l.state.borrow().facts().clone();
        f.trouble = None;
        l.state.replace(State::new(f));
        l.input(|s| s.act(Act::Activate, Input::Pad));
        answer_of(events, "the end of the game, with a disk that hangs");
        assert!(!l.playing.get() && l.view.app.window().is_visible());
        assert_eq!(l.state.borrow().dialog_view().title, "THE GAME CRASHED");
        let happened = |l: &Launcher| {
            let pairs = l.state.borrow().home().preview.pairs;
            slint::Model::iter(&pairs)
                .map(|p| p.value.to_string() + " ")
                .collect::<String>()
        };
        let said = happened(&l);
        assert!(said.contains("Looking at its mod files"), "{said}");
        assert!(!said.contains("as they were copied"), "not known: {said}");
        READS.store(1, Relaxed);
        answer_of(events, "what is known of its files");
        assert!(happened(&l).contains("Zombies.u is missing"));
        assert_eq!(l.state.borrow().facts().used, 0);
        READS.store(2, Relaxed);
        answer_of(events, "the facts");
        assert_eq!(l.state.borrow().facts().used, 2);

        // A rename and an import.
        let changes = Work {
            facts: |_| {
                hangs(3);
                let profile = |n: &str| Profile {
                    name: n.into(),
                    plans: 7,
                    ..Profile::default()
                };
                Facts {
                    set_up: true,
                    profiles: [VANILLA, "Merc2", "Undead"].map(profile).into(),
                    ..Facts::default()
                }
            },
            mods: |_, job, tell| match job {
                mods::Job::Rename { to, .. } => tell(mods::Did::Renamed(Ok(to))),
                mods::Job::Look(_) => tell(mods::Did::Looked(Ok((
                    rs3_launch::launcher::profiles::PackLook {
                        mods: vec![rs3_launch::launcher::profiles::PackMod {
                            name: "Merc2".into(),
                            layers: vec!["merc2".into()],
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    None,
                )))),
                mods::Job::AskSystem { .. } => {
                    tell(mods::Did::Picked(Picked::Folder("/pack".into())))
                }
                mods::Job::Import { .. } => tell(mods::Did::Imported(Ok(
                    rs3_launch::modimport::ImportReport {
                        profiles: vec!["Merc2".into()],
                        ..Default::default()
                    },
                ))),
                job => panic!("{job:?}"),
            },
            ..FAILS
        };
        let l = launcher(changes, d.path());
        l.state.replace(State::new(Facts {
            set_up: true,
            vanilla_ready: true,
            profiles: named(&[VANILLA, "Zombies"]),
            last_profile: Some("Zombies".into()),
            ..Facts::default()
        }));
        l.listen();
        let act = |acts: &[Act]| {
            for a in acts {
                l.input(|s| s.act(*a, Input::Keys));
            }
        };
        let names = || -> Vec<String> {
            let s = l.state.borrow();
            s.facts().profiles.iter().map(|p| p.name.clone()).collect()
        };
        act(&[Act::Tab(1), Act::Secondary]);
        l.input(|s| {
            s.typed("Undead");
            s.act(Act::Done, Input::Keys)
        });
        assert!(l.state.borrow().waits_for().is_some());
        answer_of(events, "a rename, with a disk that hangs");
        assert_eq!(l.state.borrow().waits_for(), None);
        assert_eq!(names(), [VANILLA, "Undead"]);
        assert_eq!(l.state.borrow().mods_view().detail.heading, "Undead");
        act(&[Act::NextArea, Act::Activate]);
        answer_of(events, "the folder");
        answer_of(events, "the look");
        act(&[Act::Activate]);
        answer_of(events, "an import, with a disk that hangs");
        assert_eq!(l.state.borrow().waits_for(), None);
        let heading = l.state.borrow().mods_view().detail.heading;
        assert_eq!(heading, "1 mod profile made");
        act(&[Act::Activate]);
        let v = l.state.borrow().mods_view().detail;
        assert_eq!(v.heading, "Merc2", "SHOW IN THE LIST knows it");
        assert_eq!(v.text, "Reading the profile...", "and nothing more yet");
        READS.store(3, Relaxed);
        // The first of these reads began before the import ended: it must not take Merc2 away.
        for _ in 0..2 {
            answer_of(events, "the facts");
        }
        assert_eq!(names(), [VANILLA, "Merc2", "Undead"]);
        assert_eq!(l.state.borrow().mods_view().detail.heading, "Merc2");
        assert!(!l.state.borrow().facts().unread);
    }

    /// A read of the disk that is older than what is shown changes nothing.
    #[test]
    fn an_older_read_is_not_shown() {
        let shown = Cell::new(0);
        let (old, new) = (next_read(), next_read());
        assert!(is_newest(&shown, new));
        assert!(!is_newest(&shown, old));
        assert!(is_newest(&shown, next_read()));
    }

    /// Set to end the made-up tidying.
    static TIDIED: AtomicBool = AtomicBool::new(false);

    fn the_saves_are_read_before_the_tidying_ends(events: &Receiver<Event>, d: &tempfile::TempDir) {
        let tidies = Work {
            tidy: |_| {
                Some(Box::new(|| {
                    while !TIDIED.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }))
            },
            facts: |_| Facts {
                set_up: true,
                vanilla_ready: true,
                used: 1 + u64::from(TIDIED.load(Relaxed)),
                ..Facts::default()
            },
            ..FAILS
        };
        let l = launcher(tidies, d.path());
        l.read_disk();
        // Before anything is known of it: a game now would wait with no window.
        assert!(l.state.borrow().waits_for().is_some(), "PLAY waits at once");
        answer_of(events, "the tidying");
        answer_of(events, "the facts");
        assert_eq!(
            l.state.borrow().facts().used,
            1,
            "read before the end of it"
        );
        assert!(l.state.borrow().waits_for().is_some(), "PLAY waits");
        TIDIED.store(true, Relaxed);
        answer_of(events, "the end of the tidying");
        assert!(l.state.borrow().waits_for().is_none());
        answer_of(events, "the facts again");
        assert_eq!(l.state.borrow().facts().used, 2);
    }

    /// The save of keys has the lock that a change of the profiles needs.
    fn a_change_waits_for_the_keys_and_an_old_read_replaces_nothing(
        events: &Receiver<Event>,
        d: &tempfile::TempDir,
    ) {
        static SAVING: AtomicBool = AtomicBool::new(true);
        static CHANGED_AFTER: AtomicBool = AtomicBool::new(false);
        let work = Work {
            save_keys: |_, _| {
                while SAVING.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(())
            },
            keys: |_| KeysView::unreadable("an old read".into()),
            mods: |_, _, tell| {
                CHANGED_AFTER.store(!SAVING.load(Relaxed), Relaxed);
                tell(mods::Did::HudSet(Ok(())));
            },
            facts: |_| Facts::default(),
            ..FAILS
        };
        let l = launcher(work, d.path());
        l.do_it(Effect::SaveKeys(KeySave {
            changes: Vec::new(),
            told: None,
        }));
        let hud = mods::Job::OriginalHud {
            name: "Zombies".into(),
            on: true,
        };
        l.mods_job(0, hud);
        let early = events.recv_timeout(Duration::from_millis(100));
        assert!(early.is_err(), "the change did not wait");
        SAVING.store(false, Relaxed);
        // A newer read is there before the answer of the save is heard.
        let newer = events.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(is_newest(&l.keys_read, next_read()));
        l.change(|s| s.keys_read(KeysView::default()));
        newer();
        for a in [
            Act::Tab(2),
            Act::Down,
            Act::Down,
            Act::Down,
            Act::Right,
            Act::Down,
        ] {
            l.input(|s| s.act(a, Input::Keys));
        }
        let v = l.state.borrow().settings_view();
        assert!(v.keys && !v.help.contains("cannot be read"), "{}", v.help);
        for what in ["the change", "the facts after it", "the keys of the page"] {
            answer_of(events, what);
        }
        assert!(CHANGED_AFTER.load(Relaxed));
    }

    /// PLAY waits for it, and each read opens every profile.
    fn the_keys_are_read_once_for_a_save(data: &Path) {
        static READS: AtomicU64 = AtomicU64::new(0);
        let work = Work {
            keys: |_| {
                READS.fetch_add(1, Relaxed);
                KeysView::default()
            },
            save_keys: |_, _| Ok(()),
            ..FAILS
        };
        let fails = Work {
            save_keys: |_, _| Err("made up".into()),
            ..work
        };
        let same = Some(Default::default());
        let mut other = same.clone();
        let one = rs3_launch::keys::view::Moved {
            profile: None,
            function: &rs3_launch::keys::functions::FUNCTIONS[0],
            from: None,
            to: None,
        };
        if let Some(o) = &mut other {
            let o: &mut rs3_launch::keys::view::Difference = o;
            o.moved.push(one);
        }
        for (work, told, how) in [
            (work, same.clone(), KeysSaved::Yes),
            (work, None, KeysSaved::Yes),
            (work, other, KeysSaved::Changed),
            (fails, same, KeysSaved::No("made up".into())),
        ] {
            let save = KeySave {
                changes: Vec::new(),
                told,
            };
            READS.store(0, Relaxed);
            assert_eq!(save_keys(work, data, &save).0, how);
            // After a save that failed the disk is asked again: a part may be saved.
            let failed = matches!(how, KeysSaved::No(_));
            assert_eq!(READS.load(Relaxed), 1 + u64::from(failed), "{how:?}");
        }
    }

    /// Setup has a newer look at the disk than a slow read that began before it ended.
    fn an_old_read_does_not_undo_setup(events: &Receiver<Event>, d: &tempfile::TempDir) {
        static BEGUN: AtomicBool = AtomicBool::new(false);
        static GO_ON: AtomicBool = AtomicBool::new(false);
        let work = Work {
            // The first one is slow, and has what was there when it began.
            facts: |_| {
                let slow = !BEGUN.swap(true, Relaxed);
                while slow && !GO_ON.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Facts {
                    used: if slow { 1 } else { 2 },
                    ..Facts::default()
                }
            },
            setup: |_, _, tell| tell(Did::CheckedAgain(Err("made up".into()))),
            ..FAILS
        };
        let l = launcher(work, d.path());
        let data = d.path().to_path_buf();
        std::thread::spawn(move || read_facts(work, &data));
        while !BEGUN.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        l.setup_job(0, Job::CheckAgain("/game".into()));
        answer_of(events, "the end of Setup's work");
        assert_eq!(l.state.borrow().facts().used, 2);
        GO_ON.store(true, Relaxed);
        answer_of(events, "the old read");
        assert_eq!(l.state.borrow().facts().used, 2, "it is older");
    }

    /// Setup's work is on other threads: the window goes on, asks before it closes in the middle of
    /// a copy, and hears of work that broke off.
    fn setup_works_beside_the_window(events: &Receiver<Event>, d: &tempfile::TempDir) {
        let new = |work| {
            let l = launcher(work, d.path());
            l.state.replace(State::new(Facts::default()));
            l.listen();
            l
        };
        let stage = |l: &Launcher| l.state.borrow().setup().stage();
        let l = new(FAILS);
        l.input(State::begin);
        assert_eq!(stage(&l), Stage::Finding);
        answer_of(events, "find");
        assert_eq!(
            stage(&l),
            Stage::Find,
            "it broke off, and nothing was found"
        );

        // A made-up game with a mod, and a copy that goes on until it is stopped.
        let work = Work {
            facts: |_| Facts::default(),
            setup: |worker, job, tell| match job {
                Job::Find => tell(Did::Found(vec![Found {
                    name: "here".into(),
                    dir: "/game".into(),
                }])),
                Job::Check(_) => tell(Did::Checked {
                    look: Ok(Preview {
                        profiles: vec![PlannedProfile {
                            name: "zombies".into(),
                            title: None,
                            have: Have::Nothing,
                            layers: vec!["zombies".into()],
                            amount: Amount::default(),
                        }],
                        ..Preview::default()
                    }),
                    no_data: None,
                }),
                Job::Copy { .. } => {
                    tell(Did::Progress(Copied::default()));
                    while !worker.stop.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    tell(Did::Copied(Err(SetupError {
                        stopped: true,
                        ..SetupError::default()
                    })));
                }
                job => panic!("{job:?}"),
            },
            ..FAILS
        };
        let l = new(work);
        l.input(State::begin);
        answer_of(events, "find");
        l.input(|s| s.act(Act::Activate, Input::Keys));
        answer_of(events, "check");
        assert_eq!(stage(&l), Stage::Ready);
        for close in [false, true] {
            l.input(|s| s.act(Act::Activate, Input::Keys));
            answer_of(events, "progress");
            assert_eq!(stage(&l), Stage::Copying);
            if close {
                l.view
                    .app
                    .window()
                    .dispatch_event(WindowEvent::CloseRequested);
                assert!(l.view.app.window().is_visible(), "it asks first");
            } else {
                l.input(|s| s.act(Act::Back, Input::Keys));
            }
            assert!(l.state.borrow().dialog_view().open);
            assert!(events.try_recv().is_err(), "the copy goes on");
            l.input(|s| s.act(Act::Left, Input::Keys));
            l.input(|s| s.act(Act::Activate, Input::Keys));
            answer_of(events, "the end of the copy");
            assert_eq!(stage(&l), Stage::Checking);
            answer_of(events, "check again");
            assert_eq!(stage(&l), Stage::Ready);
        }
        l.view
            .app
            .window()
            .dispatch_event(WindowEvent::CloseRequested);
        assert!(!l.view.app.window().is_visible());
        the_pages_work_beside_the_window(events, d);
        an_update_gives_the_place_to_the_new_launcher(events, d);
        LAUNCHER.set(None);
    }

    #[test]
    fn a_panic_of_an_import_is_known_to_be_one() {
        let job = mods::Job::Import {
            pack: "/pack".into(),
            answers: Vec::new(),
        };
        let Some(mods::Did::Imported(Err(e))) = mods_failure(&job) else {
            panic!("no answer");
        };
        assert_eq!((e.lost, e.text.as_str()), (true, FAULT));
    }

    /// The new launcher can only open when this one has given up the right to the data folder. It takes it back
    /// when the new one does not open.
    fn an_update_gives_the_place_to_the_new_launcher(
        events: &Receiver<Event>,
        d: &tempfile::TempDir,
    ) {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        static FREE: AtomicBool = AtomicBool::new(false);
        let work = Work {
            releases: |_| {
                let url = format!("https://github.com/{}/releases/tag/v99.0.0", "x/y");
                let file =
                    |name: &str| format!(r#"{{"name":"{name}","state":"uploaded","size":9}}"#);
                Ok(format!(
                    r#"[{{"tag_name":"v99.0.0","html_url":"{url}","draft":false,"prerelease":true,
                    "published_at":"2026-12-30T00:00:00Z","body":"","name":"","assets":[{},{}]}}]"#,
                    file(update::LIST),
                    file(update::SIGNATURE)
                ))
            },
            may_update: || Ok(()),
            may_go_back: || Ok(()),
            install: |wanted, stop, tell| {
                let data = match wanted {
                    Wanted::Release(u) => {
                        assert_eq!(u.tag, "v99.0.0");
                        u.data.clone()
                    }
                    Wanted::Kept(b) => {
                        assert_eq!(b.to, "0.0.9");
                        b.data.clone()
                    }
                };
                stop.swap()?;
                tell(Step::Swap);
                Ok(Box::new(move |_| {
                    let free = single::claim(&data).is_some();
                    FREE.store(free, Relaxed);
                    match ASKED.fetch_add(1, Relaxed) {
                        0 => Err(Failure::Kept("made up".into())),
                        _ => Ok(()),
                    }
                }))
            },
            ..FAILS
        };
        let l = launcher(work, d.path());
        let mut f = l.state.borrow().facts().clone();
        (f.trouble, f.update_check) = (None, true);
        l.state.replace(State::new(f));
        l.listen();
        l.claimed.replace(single::claim(d.path()));
        assert!(l.claimed.borrow().is_some());
        l.input(State::begin);
        answer_of(events, "the release check");
        l.input(|s| s.act(Act::Tab(3), Input::Pad));
        answer_of(events, "whether it can");
        let update = |l: &Rc<Launcher>| {
            l.input(|s| s.act(Act::Activate, Input::Pad));
            answer_of(events, "the swap");
            assert!(!l.may_close(), "in the middle of the swap");
            answer_of(events, "the restart");
            answer_of(events, "the right to the folder");
        };
        update(&l);
        assert!(l.claimed.borrow().is_none());
        answer_of(events, "the right comes back");
        answer_of(events, "the failure");
        assert!(FREE.load(Relaxed), "the new launcher could take it");
        assert!(l.claimed.borrow().is_some());
        assert_eq!(l.state.borrow().news_view().main.notes, "made up");
        assert!(l.may_close());
        // The second time it opens, and this launcher ends; but not while a report is being made.
        l.input(|s| s.act(Act::Activate, Input::Pad));
        answer_of(events, "the swap");
        answer_of(events, "the restart");
        l.change(|s| s.hold_report(true));
        answer_of(events, "the wait for the report");
        assert!(l.claimed.borrow().is_some(), "the report is not done");
        l.change(|s| s.hold_report(false));
        answer_of(events, "the right to the folder");
        assert!(l.claimed.borrow().is_none());
        l.end_update();
        answer_of(events, "the end of this launcher");
        assert!(l.claimed.borrow().is_none() && ASKED.load(Relaxed) == 2);
        // The way back is the same, with the version that is kept.
        l.claimed.replace(single::claim(d.path()));
        let kept = Some("0.0.9".into());
        l.change(|s| {
            drop(s.update_failed(Failure::Stopped));
            s.set_previous(Previous { kept, left: None });
        });
        l.input(|s| s.act(Act::Right, Input::Pad));
        l.input(|s| s.act(Act::Right, Input::Pad));
        update(&l);
        l.end_update();
        answer_of(events, "the end of this launcher");
        assert!(l.claimed.borrow().is_none() && ASKED.load(Relaxed) == 3);
        // The window has not heard of the swap yet, and it stays all the same.
        let lost_race = |cancels: bool| {
            l.change(|s| {
                drop(s.update_failed(Failure::Stopped));
                drop(s.act(Act::Right, Input::Pad));
                assert!(
                    s.act(Act::Activate, Input::Pad)
                        .contains(&Effect::GoBack("0.0.9".into()))
                );
                if cancels {
                    assert_eq!(s.act(Act::Activate, Input::Pad), [Effect::StopUpdate]);
                }
                assert!(s.may_close(), "it has not heard of it");
            });
            l.stop_update.take();
            l.stop_update.borrow().swap().unwrap();
        };
        let says_why = || l.state.borrow().help().head.contains("has to stay open");
        let quits = QUITS.load(Relaxed);
        let stops = || l.state.borrow().news_view().main.status == "Stopping...";
        lost_race(false);
        assert!(!l.may_close() && says_why(), "the X");
        lost_race(false);
        assert!(!says_why());
        l.do_it(Effect::Quit);
        assert!(says_why() && !l.state.borrow_mut().may_close(), "QUIT");
        lost_race(true);
        assert!(stops());
        l.do_it(Effect::StopUpdate);
        assert!(!stops() && !says_why(), "Cancel");
        assert!(!l.state.borrow_mut().may_close());
        assert!(events.try_recv().is_err());
        assert_eq!(QUITS.load(Relaxed), quits, "it has not ended");
        // Before the swap it ends.
        l.change(|s| drop(s.update_failed(Failure::Stopped)));
        l.stop_update.take();
        l.do_it(Effect::Quit);
        assert_eq!(QUITS.load(Relaxed), quits + 1);
        l.stop_update.take();
        assert!(l.may_close());
    }

    /// The same for the Mods page and the release check.
    fn the_pages_work_beside_the_window(events: &Receiver<Event>, d: &tempfile::TempDir) {
        use rs3_launch::launcher::profiles::{ModHave, PackLook, PackMod};
        let new = |work: Work, update_check: bool| {
            let l = launcher(work, d.path());
            let mut f = l.state.borrow().facts().clone();
            f.trouble = None;
            f.update_check = update_check;
            l.state.replace(State::new(f));
            l.listen();
            l
        };
        let act = |l: &Rc<Launcher>, acts: &[Act]| {
            for a in acts {
                l.input(|s| s.act(*a, Input::Keys));
            }
        };
        let title = |l: &Launcher| l.state.borrow().dialog_view().title;

        // Off: nothing asks. A request would be an answer here, as it breaks off.
        let l = new(FAILS, false);
        l.input(State::begin);
        act(&l, &[Act::Tab(3), Act::Refresh]);
        let heard = events.recv_timeout(Duration::from_millis(200));
        assert!(heard.is_err(), "a request with the check off");
        // It cannot be saved before Setup.
        act(&l, &[Act::Activate]);
        assert_eq!(title(&l), "NOT SAVED");
        assert!(events.try_recv().is_err());

        let offline = Work {
            releases: |_| Err("offline".into()),
            ..FAILS
        };
        let l = new(offline, true);
        l.input(State::begin);
        answer_of(events, "the release check");
        act(&l, &[Act::Tab(3)]);
        let v = l.state.borrow().news_view();
        assert_eq!(v.main.heading, "Could not check for new releases");
        assert!(LastCheck::load(d.path()).failed);
        let l = new(FAILS, true);
        l.input(State::begin);
        answer_of(events, "a check that broke off");
        act(&l, &[Act::Tab(3)]);
        assert_eq!(l.state.borrow().news_view().main.notes, FAULT);

        // A setting is in the file when the next key comes.
        act(&l, &[Act::Tab(2), Act::Right, Act::Activate]);
        answer_of(events, "the keys");
        act(&l, &[Act::Down, Act::Activate]);
        let text = std::fs::read_to_string(d.path().join("settings.toml")).unwrap();
        assert!(text.contains("display_mode = windowed"), "{text}");
        let help = l.state.borrow().settings_view().help;
        assert!(help.starts_with("Saved: display mode Window."), "{help}");

        // A change that broke off.
        act(
            &l,
            &[
                Act::Tab(1),
                Act::Right,
                Act::Right,
                Act::Right,
                Act::Activate,
            ],
        );
        act(&l, &[Act::Left, Act::Activate]);
        assert!(l.state.borrow().waits_for().is_some());
        answer_of(events, "a removal");
        assert!(l.state.borrow().waits_for().is_none());
        assert_eq!(title(&l), "THE PROFILE WAS NOT REMOVED");

        // An import that goes on until it is stopped.
        let imports = Work {
            facts: |_| Facts {
                set_up: true,
                profiles: [VANILLA, "Zombies"]
                    .map(|name| Profile {
                        name: name.into(),
                        ..Profile::default()
                    })
                    .into(),
                ..Facts::default()
            },
            mods: |worker, job, tell| match job {
                mods::Job::AskSystem { .. } => {
                    tell(mods::Did::Picked(Picked::Folder("/pack".into())));
                }
                mods::Job::Look(_) => tell(mods::Did::Looked(Ok((
                    PackLook {
                        mods: vec![PackMod {
                            name: "Merc2".into(),
                            have: ModHave::Nothing,
                            layers: vec!["merc2".into()],
                            ..PackMod::default()
                        }],
                        ..PackLook::default()
                    },
                    None,
                )))),
                mods::Job::Import { .. } => {
                    tell(mods::Did::Progress(Copied::default()));
                    while !worker.stop.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    tell(mods::Did::Imported(Err(SetupError {
                        stopped: true,
                        ..SetupError::default()
                    })));
                }
                job => panic!("{job:?}"),
            },
            ..FAILS
        };
        let l = new(imports, false);
        for _ in 0..2 {
            act(&l, &[Act::Tab(1), Act::NextArea, Act::Activate]);
            answer_of(events, "the folder");
            answer_of(events, "the look");
            act(&l, &[Act::Activate]);
            answer_of(events, "progress");
            assert!(l.state.borrow().waits_for().is_some(), "PLAY waits");
            let window = l.view.app.window();
            window.dispatch_event(WindowEvent::CloseRequested);
            assert!(window.is_visible() && l.state.borrow().dialog_view().open);
            assert!(events.try_recv().is_err(), "it goes on");
            act(&l, &[Act::Left, Act::Activate]);
            answer_of(events, "the end of the import");
            let v = l.state.borrow().mods_view().detail;
            assert_eq!(v.heading, "The import was stopped");
            answer_of(events, "the facts after it");
            act(&l, &[Act::Back]);
        }
        let l = new(FAILS, false);
        act(&l, &[Act::Tab(1), Act::NextArea, Act::Activate]);
        answer_of(events, "no window of the system");
        answer_of(events, "no list");
        let v = l.state.borrow().mods_view().detail;
        assert_eq!(v.text, FAULT);
    }

    /// The keys of a real keyboard, or Steam's, go to the field, and back to the screens after it.
    #[test]
    fn a_name_is_written_with_the_keyboard() {
        struct Quiet(Rc<MinimalSoftwareWindow>);
        impl Platform for Quiet {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
                Ok(self.0.clone())
            }
        }
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        window.set_size(slint::PhysicalSize::new(1280, 720));
        slint::platform::set_platform(Box::new(Quiet(window.clone()))).unwrap();
        let d = tempfile::tempdir().unwrap();
        // 40 characters are the most: this leaves room for 3 more.
        let named = |end: &str| "Z".repeat(30) + end;
        let new_state = || {
            let profile = |name: &str| Profile {
                name: name.into(),
                ..Profile::default()
            };
            State::new(Facts {
                set_up: true,
                profiles: vec![profile(VANILLA), profile(&named("Zombies"))],
                last_profile: Some(named("Zombies")),
                ..Facts::default()
            })
        };
        // The new name goes nowhere: an answer would reach the window of the other test.
        let quiet = Work {
            mods: |_, _, _| {},
            ..FAILS
        };
        let l = launcher(quiet, d.path());
        l.listen();
        let settle = || {
            slint::platform::update_timers_and_animations();
            let mut px = vec![slint::Rgb8Pixel::default(); 1280 * 720];
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut px, 1280);
            });
        };
        let press = |text: SharedString| {
            let w = l.view.app.window();
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text });
            settle();
        };
        let ask = |pad: bool| {
            let from = if pad { Input::Pad } else { Input::Keys };
            l.state.replace(new_state());
            l.input(|s| s.act(Act::Tab(1), from));
            l.input(|s| s.act(Act::Secondary, from));
            settle();
        };
        let view = || l.state.borrow().entry_view();
        let window_active = |on| {
            let w = l.view.app.window();
            w.dispatch_event(WindowEvent::WindowActiveChanged(on));
        };
        window_active(true);
        for pad in [false, true] {
            ask(pad);
            assert!(l.view.app.get_active());
            window_active(false);
            settle();
            assert!(!l.view.app.get_active(), "another window is in front");
            window_active(true);
            settle();
            for c in [" ", "2", "3"] {
                press(c.into());
            }
            assert_eq!(view().text, named("Zombies 23"));
            press("4".into());
            assert_eq!(view().text, named("Zombies 234"), "nothing is cut");
            assert!(!view().can_save, "40 are the most");
            for _ in 0..2 {
                press(Key::Backspace.into());
            }
            assert_eq!(view().text, named("Zombies 2"));
            assert!(view().can_save);
            // In the middle.
            for _ in 0..2 {
                press(Key::LeftArrow.into());
            }
            press("X".into());
            assert_eq!(view().text, named("ZombiesX 2"));
            if pad {
                l.input(|s| s.act(Act::Secondary, Input::Pad));
                l.input(|s| s.act(Act::Refresh, Input::Pad));
                settle();
                press("Y".into());
                assert_eq!(view().text, named("ZombiesX  Y"));
                for _ in 0..2 {
                    press(Key::Backspace.into());
                }
                press("Y".into());
                assert_eq!(
                    view().text,
                    named("ZombiesX Y"),
                    "the caret is behind the pad's text"
                );
            } else {
                // CLEAR, back in the field.
                press(Key::Tab.into());
                press(Key::Return.into());
                assert_eq!((view().text.as_str(), view().open), ("", true));
                press("\u{416}".into());
                assert_eq!(view().text, "\u{416}");
            }
            press(Key::Return.into());
            assert!(!view().open, "Enter saves");
            press(Key::DownArrow.into());
            press(Key::UpArrow.into());
            assert!(l.view.app.get_active());
        }
        // A key that is held since before the field was there.
        let event = |e: WindowEvent| {
            l.view.app.window().dispatch_event(e);
            settle();
        };
        for pad in [false, true] {
            for text in [Key::Return.into(), SharedString::from(" ")] {
                // It answered a dialog.
                l.input(|s| s.act(Act::AskQuit, Input::Keys));
                settle();
                event(WindowEvent::KeyPressed { text: text.clone() });
                assert!(!l.state.borrow().dialog_view().open);
                ask(pad);
                for _ in 0..3 {
                    event(WindowEvent::KeyPressRepeated { text: text.clone() });
                }
                assert_eq!((view().open, view().text), (true, named("Zombies").into()));
                event(WindowEvent::KeyReleased { text });
                // One that is pressed in the field repeats there.
                let text = SharedString::from(" ");
                event(WindowEvent::KeyPressed { text: text.clone() });
                event(WindowEvent::KeyPressRepeated { text: text.clone() });
                event(WindowEvent::KeyReleased { text });
                assert_eq!(view().text, named("Zombies  "));
                press(Key::Return.into());
                assert!(!view().open);
            }
        }
        // CLEAR with a held Space gives the field back, and nothing is written in it.
        ask(false);
        press(Key::Tab.into());
        event(WindowEvent::KeyPressed { text: " ".into() });
        event(WindowEvent::KeyPressRepeated { text: " ".into() });
        assert_eq!((view().typing, view().text.as_str()), (true, ""));
        event(WindowEvent::KeyReleased { text: " ".into() });
        press(Key::Escape.into());

        ask(false);
        press(Key::Escape.into());
        assert!(!view().open);
        // It is selected on Home, and Up is for the list.
        l.input(|s| s.act(Act::Tab(0), Input::Keys));
        press(Key::UpArrow.into());
        assert_eq!(
            l.state.borrow().home().selected,
            0,
            "the screens have the keys"
        );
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
    fn a_restart_plays_again_and_a_crash_does_not() {
        let crash = Ended::Crashed {
            report: None,
            session: None,
            reached_menu: true,
        };
        let mut runs = vec![Ended::Quit, crash.clone(), Ended::Restart, Ended::Restart];
        assert_eq!(play_until_it_ends(|| runs.pop().unwrap()), crash);
        assert_eq!(runs, [Ended::Quit]);
    }
}
