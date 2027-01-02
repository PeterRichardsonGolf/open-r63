//! Hosted Windows OS layer for translated guest code: the kernel32, advapi32, user32, winmm,
//! shell32 and ole32 functions the game calls, written in Rust against [`Machine`].
//!
//! Policy ("first unimplemented call"): only functions the guest has been seen to call are
//! implemented; every other import stays a trap that names `dll!function`. All functions are
//! stdcall and follow their MSDN contracts; the guest's files go through the [`Vfs`].

mod advapi32;
pub mod clock;
pub mod com;
mod crt;
mod dinput8;
mod gdi32;
mod handles;
pub mod heap;
mod kernel32;
pub use kernel32::file::{Opened, failed_opens, io_stats, log_tap, take_opens, watch_opens};
pub use kernel32::sync::SyncObj;
pub use kernel32::time::{first_wall_read, reset_wall_clock};
mod oleaut32;
pub mod run;
mod steam_api;
pub mod testing;
mod thread;
mod user32;
mod vfs;
pub mod window;
mod winmm;
pub use winmm::{WaveFormat, WaveSink, WaveStats, fire_wave, set_wave_sink, wave_stats};
mod winsock;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use x86_jit::{ExecError, Machine};

pub use handles::HandleTable;
pub use vfs::ask::snapshot as disk_questions;
pub use vfs::{DirEntry, Found, GUEST_ROOT, Listing, Origin, Vfs};

/// A Win32 error code, as `GetLastError` returns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Win32Error(pub u32);

impl Win32Error {
    pub const SUCCESS: Self = Self(0);
    pub const FILE_NOT_FOUND: Self = Self(2);
    pub const PATH_NOT_FOUND: Self = Self(3);
    pub const ACCESS_DENIED: Self = Self(5);
    pub const INVALID_HANDLE: Self = Self(6);
    pub const NOT_ENOUGH_MEMORY: Self = Self(8);
    pub const NO_MORE_FILES: Self = Self(18);
    pub const NEGATIVE_SEEK: Self = Self(131);
    pub const DIR_NOT_EMPTY: Self = Self(145);
    pub const DIRECTORY: Self = Self(267);
    pub const FILE_EXISTS: Self = Self(80);
    pub const INVALID_PARAMETER: Self = Self(87);
    pub const BAD_LENGTH: Self = Self(24);
    pub const ALREADY_EXISTS: Self = Self(183);
    pub const NO_MORE_ITEMS: Self = Self(259);
    pub const INVALID_ADDRESS: Self = Self(487);
}

/// The guest process: command line, paths and environment.
#[derive(Debug, Clone)]
pub struct ProcessConfig {
    /// Guest path of the executable, e.g. `C:\RS3\System\UCC.exe`.
    pub exe_path: String,
    /// Arguments after the program name.
    pub args: Vec<String>,
    /// Pristine game install (read only).
    pub game_dir: PathBuf,
    /// Writable overlay that receives every guest write.
    pub overlay_dir: PathBuf,
    /// Read-only mod layers between the game and the overlay; later ones win.
    pub layers: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Mirror guest stdout/stderr to the host's as well as capturing them.
    pub echo_output: bool,
    /// Hide `.bik` movies from the guest (it then plays none, as with the files missing).
    pub skip_movies: bool,
    /// Hide only the startup movies (`Logos.bik` and everything in `Videos\int\`): the
    /// briefing, loading and mission movies still play.
    pub skip_startup_movies: bool,
    /// Game paths the guest must not see (see [`Vfs::with_hidden_game`]): lowercase,
    /// `/`-separated and relative to the game root, e.g. `system/d3d8.dll`. A layer's or the
    /// overlay's copy of the same path still shows. Empty by default.
    pub hidden_game_paths: std::collections::HashSet<String>,
    /// Files that come from the game folder also when a layer has them (see
    /// [`Vfs::with_game_first`]).
    pub game_first: std::collections::HashSet<String>,
}

impl ProcessConfig {
    /// `UCC.exe` with no arguments and an empty environment.
    pub fn new(game_dir: impl AsRef<Path>, overlay_dir: impl AsRef<Path>) -> Self {
        Self {
            exe_path: format!(r"{GUEST_ROOT}\System\UCC.exe"),
            args: Vec::new(),
            game_dir: game_dir.as_ref().to_path_buf(),
            overlay_dir: overlay_dir.as_ref().to_path_buf(),
            layers: Vec::new(),
            env: Vec::new(),
            echo_output: false,
            skip_movies: false,
            skip_startup_movies: false,
            hidden_game_paths: Default::default(),
            game_first: Default::default(),
        }
    }
}

/// A kernel object behind a handle.
#[derive(Debug)]
pub enum Object {
    File(FileObj),
    Find(FindObj),
    /// An open registry key: its uppercase path, e.g. `HKCU\SOFTWARE\RS3`.
    RegKey(String),
    /// A guest thread that was created but, in R2, never runs.
    Thread {
        start: u32,
        param: u32,
        tid: u32,
    },
    /// A mutex, event or semaphore: its state is `WinState::syncs[id]`. Named ones are found
    /// again by name while any handle is open, and share one state.
    Sync {
        name: Option<String>,
        id: u32,
    },
    /// A `HCRYPTPROV`: its provider type.
    CryptProvider(u32),
    CryptHash(advapi32::Hash),
}

/// A `FindFirstFile` enumeration: the matching entries and the next one to return.
#[derive(Debug)]
pub struct FindObj {
    pub entries: Vec<FindEntry>,
    pub next: usize,
}

#[derive(Debug, Clone)]
pub struct FindEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Last write time as a FILETIME.
    pub mtime: u64,
}

#[derive(Debug)]
pub struct FileObj {
    pub file: std::fs::File,
    pub guest_path: String,
    pub host_path: PathBuf,
    /// The buffer address of the last `WriteFile` (0: none yet). The engine's file writer
    /// (`FArchiveFileWriter`) keeps its handle, position, count and 4096-byte buffer together
    /// and flushes from the buffer, so this finds the bytes it has not flushed
    /// ([`unflushed_writes`]).
    pub last_write_buf: u32,
}

/// Everything the hosted OS layer keeps per guest process (stored in the machine's `ext` slot).
#[derive(Debug)]
pub struct WinState {
    pub cfg: ProcessConfig,
    pub vfs: Vfs,
    pub handles: HandleTable<Object>,
    /// Telemetry: every guest path opened, and the tree it resolved to.
    pub vfs_opens: BTreeMap<String, Origin>,
    /// Libraries that failed to load (lowercased name) and the file-system generation they
    /// failed in: asked again in the same generation, the answer is the same failure.
    pub failed_loads: std::collections::HashMap<String, u64>,
    /// Read-only opens of missing files (lowercased absolute guest path): the generation and
    /// the error. Answered from here until the file system changes.
    pub missing_opens: std::collections::HashMap<String, (u64, Win32Error)>,
    /// File names whose opens are kept ([`watch_opens`]), those opens until taken, and the
    /// names with a failed one.
    pub watched_opens: Vec<String>,
    pub opens: Vec<Opened>,
    pub failed_opens: Vec<String>,
    pub heaps: heap::Heaps,
    /// Captured guest console output.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Current environment (starts as `cfg.env`).
    pub env: Vec<(String, String)>,
    /// Lazily allocated guest copies of the command line (ANSI, UTF-16).
    pub cmdline: Option<(u32, u32)>,
    pub unhandled_filter: u32,
    pub error_mode: u32,
    /// `GetStdHandle` values for input, output, error.
    pub std_handles: [u32; 3],
    /// Allocated TLS indices.
    pub tls_used: u64,
    /// Fiber-local storage.
    pub fls: kernel32::sync::Fls,
    /// The static TLS of each loaded module that has some, by its TLS index.
    pub static_tls: Vec<x86_jit::StaticTls>,
    /// What `CryptGenRandom` draws from.
    pub random: advapi32::Random,
    /// When the process started (tick counts and performance counters).
    pub start: std::time::Instant,
    pub registry: advapi32::Registry,
    pub guid_counter: u64,
    /// See [`restart_requested`].
    pub restart_requested: bool,
    pub threads_created: u32,
    /// `WSAGetLastError`.
    pub wsa_error: u32,
    /// `inet_ntoa`'s result buffer.
    pub ntoa_buf: u32,
    /// Multimedia timers: id -> (period ms, next due tick, callback, user data, periodic).
    pub timers: std::collections::BTreeMap<u32, (u32, u32, u32, u32, bool)>,
    /// Telemetry: each timer callback's calls and the time they took, by callback address.
    pub timer_stats: std::collections::BTreeMap<u32, (u64, std::time::Duration)>,
    /// Stall slicing ([`enable_stall_slicing`]): when the main thread last gave the others a turn.
    pub last_turn: Option<clock::Instant>,
    /// Run before a stall slice switches threads (the launcher mixes audio here).
    pub slice_service: Option<fn(&mut Machine)>,
    /// How many stall slices gave the other threads a turn (telemetry).
    pub stall_slices: u64,
    pub next_timer: u32,
    /// GDI: last handle handed out, the object selected per DC, DIB sections (w, h, bpp, bits).
    pub gdi_next: u32,
    /// Global atom table: atom -> name (original case).
    pub atoms: std::collections::BTreeMap<u32, String>,
    pub gdi_selected: std::collections::HashMap<u32, u32>,
    pub gdi_dibs: std::collections::HashMap<u32, (u32, u32, u32, u32)>,
    /// `SetPixel` values by (dc, x, y), for programs that probe the display by reading back.
    pub gdi_pixels: std::collections::HashMap<(u32, u32, u32), u32>,
    pub threads: thread::Threads,
    pub window: window::WindowSys,
    /// COM vtables by interface name.
    pub com_vtables: std::collections::HashMap<&'static str, u32>,
    /// `VirtualAlloc` reservations: base -> length.
    pub virt: BTreeMap<u32, u32>,
    /// Events, mutexes and semaphores by id.
    pub syncs: std::collections::HashMap<u32, SyncObj>,
}

/// DLLs implemented by this crate. Imports from them are never translated.
pub const HOSTED_DLLS: &[&str] = &[
    "kernel32.dll",
    "advapi32.dll",
    "user32.dll",
    "winmm.dll",
    "shell32.dll",
    "ole32.dll",
    "oleaut32.dll",
    "ws2_32.dll",
    "wsock32.dll",
    "dinput8.dll",
    "comctl32.dll",
    "gdi32.dll",
    "imm32.dll",
    "avifil32.dll",
    "comdlg32.dll",
    "iphlpapi.dll",
    "api-ms-win-crt-runtime-l1-1-0.dll",
    "api-ms-win-crt-stdio-l1-1-0.dll",
    "api-ms-win-crt-private-l1-1-0.dll",
    "api-ms-win-crt-string-l1-1-0.dll",
    "api-ms-win-crt-convert-l1-1-0.dll",
    "api-ms-win-crt-heap-l1-1-0.dll",
    "api-ms-win-crt-utility-l1-1-0.dll",
    "api-ms-win-crt-locale-l1-1-0.dll",
    "api-ms-win-crt-math-l1-1-0.dll",
    "api-ms-win-crt-environment-l1-1-0.dll",
    "api-ms-win-crt-filesystem-l1-1-0.dll",
    "steam_api.dll",
];

type Entry = (&'static str, &'static str, x86_jit::HostFn);

/// Installs the OS layer into `m`: its state, and every implemented function as a host
/// function under its DLL.
pub fn install(m: &mut Machine, cfg: ProcessConfig) {
    let vfs = Vfs::with_layers(&cfg.game_dir, &cfg.layers, &cfg.overlay_dir)
        .with_hidden_game(cfg.hidden_game_paths.clone())
        .with_game_first(cfg.game_first.clone())
        .keep_trees();
    let env = cfg.env.clone();
    m.set_ext(WinState {
        cfg,
        stdout: Vec::new(),
        stderr: Vec::new(),
        env,
        cmdline: None,
        unhandled_filter: 0,
        error_mode: 0,
        std_handles: kernel32::console::STD_HANDLES,
        tls_used: 0,
        fls: kernel32::sync::Fls::default(),
        static_tls: Vec::new(),
        random: advapi32::Random::default(),
        start: std::time::Instant::now(),
        registry: advapi32::Registry::default(),
        guid_counter: 0,
        restart_requested: false,
        threads_created: 0,
        wsa_error: 0,
        ntoa_buf: 0,
        gdi_next: 0x0400_0010,
        timers: std::collections::BTreeMap::new(),
        timer_stats: std::collections::BTreeMap::new(),
        last_turn: None,
        slice_service: None,
        stall_slices: 0,
        next_timer: 1,
        atoms: std::collections::BTreeMap::new(),
        gdi_selected: std::collections::HashMap::new(),
        gdi_dibs: std::collections::HashMap::new(),
        gdi_pixels: std::collections::HashMap::new(),
        threads: thread::Threads::new(kernel32::proc::THREAD_ID, 0),
        window: window::WindowSys::new(Box::new(window::HeadlessBackend::new(640, 480))),
        com_vtables: std::collections::HashMap::new(),
        vfs,
        handles: HandleTable::default(),
        vfs_opens: BTreeMap::new(),
        failed_loads: std::collections::HashMap::new(),
        missing_opens: std::collections::HashMap::new(),
        watched_opens: Vec::new(),
        opens: Vec::new(),
        failed_opens: Vec::new(),
        syncs: std::collections::HashMap::new(),
        heaps: heap::Heaps::default(),
        virt: BTreeMap::new(),
    });
    let process_heap = heap::create(m, 0, 0).expect("room for the process heap");
    m.ext_mut::<WinState>()
        .expect("just installed")
        .heaps
        .process = process_heap;
    // New heap memory reads as zero unless `RS3_HEAP_ZERO=0` (see `heap::Heaps`).
    if std::env::var("RS3_HEAP_ZERO").as_deref() == Ok("0") {
        heap::set_zero_new(m, false);
    }
    for table in [
        kernel32::FUNCTIONS,
        kernel32::FUNCTIONS2,
        advapi32::FUNCTIONS,
        user32::FUNCTIONS,
        user32::WINDOW_FUNCTIONS,
        oleaut32::FUNCTIONS,
        winsock::FUNCTIONS,
        winsock::ADDRESS_FUNCTIONS,
        dinput8::FUNCTIONS,
        gdi32::FUNCTIONS,
        crt::FUNCTIONS,
        winmm::FUNCTIONS,
        steam_api::FUNCTIONS,
    ] {
        for &(dll, name, f) in table {
            m.register_host(dll, name, f);
        }
    }
    m.register_host(
        "kernel32.dll",
        "RaiseException",
        x86_jit::seh::raise_exception,
    );
    m.register_host("kernel32.dll", "RtlUnwind", x86_jit::seh::rtl_unwind);
    if std::env::var("RS3_GUEST_STUBS").as_deref() != Ok("0") {
        install_guest_stubs(m);
    }
    user32::register_system_classes(m);
    m.set_tls_hook(thread::load_static_tls);
    let exit_thunk = m.register_host("rs3", "thread_exit", thread::thread_exit);
    state_mut(m).threads = thread::Threads::new(kernel32::proc::THREAD_ID, exit_thunk);
}

/// Guest-code versions of kernel32 functions that only read or write the TEB, so the
/// msvcr71 per-thread data lookups (~1,000 calls a frame) never leave translated code. Same
/// results and last-error behaviour as the host versions; they may change flags (callers of
/// a stdcall function never rely on them), and `TlsGetValue` uses EAX only.
fn install_guest_stubs(m: &mut Machine) {
    const STUBS: [(&str, &[u8]); 3] = [
        // mov eax, fs:[0x34]; ret
        ("GetLastError", &[0x64, 0xA1, 0x34, 0, 0, 0, 0xC3]),
        // push dword [esp+4]; pop dword fs:[0x34]; ret 4 (no register or flag changes)
        (
            "SetLastError",
            &[0xFF, 0x74, 0x24, 0x04, 0x64, 0x8F, 0x05, 0x34, 0, 0, 0, 0xC2, 0x04, 0x00],
        ),
        // mov eax, [esp+4]; cmp eax, 64; jae bad
        // mov eax, fs:[0xE10 + eax*4]; mov dword fs:[0x34], 0; ret 4
        // bad: mov dword fs:[0x34], 87 (ERROR_INVALID_PARAMETER); xor eax, eax; ret 4
        (
            "TlsGetValue",
            &[
                0x8B, 0x44, 0x24, 0x04, 0x83, 0xF8, 0x40, 0x73, 0x16, //
                0x64, 0x8B, 0x04, 0x85, 0x10, 0x0E, 0, 0, //
                0x64, 0xC7, 0x05, 0x34, 0, 0, 0, 0, 0, 0, 0, 0xC2, 0x04, 0x00, //
                0x64, 0xC7, 0x05, 0x34, 0, 0, 0, 0x57, 0, 0, 0, 0x33, 0xC0, 0xC2, 0x04, 0x00,
            ],
        ),
    ];
    let tick: &[u8] = &kernel32::time::TICK_STUB;
    // The tick stub's `rdtsc` is the guest clock in nanoseconds only under the translator.
    // Natively it would read the real TSC (or trap, a signal per read, under a virtual clock,
    // which Core's start-up calibration spins on): native mode has its own stub, which reads the
    // virtual clock natively and leaves the host's clock to the host function.
    let native = m.exec_mode() == x86_jit::ExecMode::Native;
    if native {
        for (dll, name) in [("kernel32.dll", "GetTickCount"), ("winmm.dll", "timeGetTime")] {
            let host = m.thunk_for(dll, name);
            let Some(len) = x86_jit::native::tick_stub(0, host).map(|b| b.len()) else { continue };
            let placed = alloc_guest(m, &vec![0xCC; len + 16]).and_then(|at| {
                let code = x86_jit::native::tick_stub(at, host).expect("native");
                m.mem_mut().write_bytes(at, &code)?;
                Ok(at)
            });
            match placed {
                Ok(at) => m.set_guest_stub(dll, name, at),
                Err(e) => eprintln!("[win-api] native clock stub {name}: {e}"),
            }
        }
    }
    let ticks: &[(&str, &str, &[u8])] = if native {
        &[]
    } else {
        &[("kernel32.dll", "GetTickCount", tick), ("winmm.dll", "timeGetTime", tick)]
    };
    let all = STUBS
        .iter()
        .map(|&(name, code)| ("kernel32.dll", name, code))
        // The game reads the millisecond clock ~1500 times a frame (stat timers).
        .chain(ticks.iter().copied());
    for (dll, name, code) in all {
        match alloc_guest(m, code) {
            Ok(at) => m.set_guest_stub(dll, name, at),
            Err(e) => eprintln!("[win-api] guest stub {name}: {e}"),
        }
    }
}

/// Everything the guest wrote to stdout so far.
pub fn stdout(m: &Machine) -> &[u8] {
    &state(m).stdout
}

/// Everything the guest wrote to stderr so far.
pub fn stderr(m: &Machine) -> &[u8] {
    &state(m).stderr
}

/// Telemetry: the guest's memory as the emulated process holds it, in bytes: live heap blocks
/// (all guest heaps), the most heap ever live, and `VirtualAlloc` reservations.
pub fn guest_memory(m: &Machine) -> GuestMemory {
    m.ext::<WinState>().map_or_else(GuestMemory::default, |s| GuestMemory {
        heap_bytes: s.heaps.bytes_in_use,
        heap_high_water: s.heaps.high_water,
        heap_zeroed: s.heaps.zeroed,
        virtual_bytes: s.virt.values().map(|&l| u64::from(l)).sum(),
    })
}

/// See [`guest_memory`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuestMemory {
    pub heap_bytes: u64,
    pub heap_high_water: u64,
    /// Bytes zeroed for the guest so far (new heap memory reads as zero).
    pub heap_zeroed: u64,
    pub virtual_bytes: u64,
}

pub(crate) fn state(m: &Machine) -> &WinState {
    m.ext::<WinState>().expect("win-api installed")
}

pub(crate) fn state_mut(m: &mut Machine) -> &mut WinState {
    m.ext_mut::<WinState>().expect("win-api installed")
}

/// Unicode to Windows-1252; unmappable characters become `?`. Returns the bytes and whether
/// any character was replaced.
pub fn encode_cp1252(s: &str) -> (Vec<u8>, bool) {
    let mut lossy = false;
    let bytes = s
        .chars()
        .map(|c| {
            cp1252_byte(c).unwrap_or_else(|| {
                lossy = true;
                b'?'
            })
        })
        .collect();
    (bytes, lossy)
}

pub fn cp1252_byte(c: char) -> Option<u8> {
    let u = c as u32;
    if u < 0x80 || (0xA0..=0xFF).contains(&u) {
        return Some(u as u8);
    }
    (0x80..=0x9Fu8).find(|&b| cp1252_char(b) == c)
}

/// Copies `bytes` into a new block of the process heap.
pub fn alloc_guest(m: &mut Machine, bytes: &[u8]) -> Result<u32, ExecError> {
    let h = state(m).heaps.process;
    let p = heap::alloc(m, h, bytes.len().max(1) as u32, false)
        .map_err(|e| ExecError::Host(format!("process heap: error {}", e.0)))?;
    m.mem_mut().write_bytes(p, bytes)?;
    Ok(p)
}

/// Frees memory from [`alloc_guest`].
pub fn free_guest(m: &mut Machine, p: u32) -> Result<(), ExecError> {
    let h = state(m).heaps.process;
    heap::free(m, h, p).map_err(|e| ExecError::Host(format!("process heap: error {}", e.0)))
}

/// UTF-16LE bytes of `s` plus a NUL terminator.
pub fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Hides (or shows again) the game's `.bik` movies: opening one then fails as not found.
pub fn set_skip_movies(m: &mut Machine, skip: bool) {
    state_mut(m).cfg.skip_movies = skip;
}

/// Hides only the startup movies (the studio logos and the intro) from the guest.
pub fn set_skip_startup_movies(m: &mut Machine, skip: bool) {
    state_mut(m).cfg.skip_startup_movies = skip;
}

/// Puts the game window on `backend` (headless by default).
pub fn install_window(m: &mut Machine, backend: Box<dyn window::WindowBackend>) {
    state_mut(m).window.set_backend(backend);
}

/// Gives every other guest thread that can run a turn, from the main thread between frames:
/// the game's main loop never blocks, so without this its worker threads (the sound engine's
/// stream reader and mixer) would only run when it happened to wait.
pub fn run_other_threads(m: &mut Machine) -> Result<(), ExecError> {
    state_mut(m).last_turn = Some(clock::Instant::now());
    if m.ext::<WinState>()
        .is_none_or(|s| s.threads.len() < 2 || !s.threads.on_main())
    {
        return Ok(());
    }
    let yield_ = m.thunk_for("kernel32.dll", "SwitchToThread");
    m.call(yield_, &[])?;
    Ok(())
}

/// How long the main thread may go without giving the others a turn before a hosted call hands
/// them one (a stall: a map load is one long call that never returns to the frame loop).
const STALL: std::time::Duration = std::time::Duration::from_millis(30);

/// Lets the other guest threads run during a long main-thread call. Every ~1000 hosted calls the
/// machine asks (see `Machine::set_slice_hook`); when the main thread has not had a turn
/// boundary for [`STALL`], `service` runs (the launcher mixes audio there: a stalled frame loop
/// pumps nothing) and the other threads get a turn, so the music stream thread keeps its buffer
/// fed through a load. The main thread's call is retried afterwards. Both execution modes.
/// Under a virtual clock (`RS3_FIXED_FPS`) time does not pass inside a frame, so this never fires
/// and replays stay deterministic.
pub fn enable_stall_slicing(m: &mut Machine, service: Option<fn(&mut Machine)>) {
    state_mut(m).slice_service = service;
    m.set_slice_hook(Some(stall_slice));
}

/// Turns the stall slicing off.
pub fn disable_stall_slicing(m: &mut Machine) {
    m.set_slice_hook(None);
}

/// How many stall slices gave the other threads a turn.
pub fn stall_slices(m: &Machine) -> u64 {
    m.ext::<WinState>().map_or(0, |s| s.stall_slices)
}

fn stall_slice(m: &mut Machine) -> bool {
    let now = clock::Instant::now();
    if m.ext::<WinState>().is_none_or(|s| s.threads.len() < 2 || !s.threads.on_main()) {
        return false;
    }
    let s = state_mut(m);
    let last = *s.last_turn.get_or_insert(now);
    if now.saturating_duration_since(last) < STALL {
        return false;
    }
    let service = s.slice_service;
    if let Some(f) = service {
        f(m);
    }
    let switched = thread::switch(m, thread::retry_call(m));
    let s = state_mut(m);
    s.last_turn = Some(clock::Instant::now());
    if switched {
        s.stall_slices += 1;
    }
    switched
}

/// Runs the multimedia timer callbacks that are due (Windows runs them on a timer thread; here
/// the launcher calls this between frames, on the main thread). A late periodic timer catches up
/// at most 4 times.
pub fn fire_timers(m: &mut Machine) -> Result<(), ExecError> {
    let now = kernel32::time::tick_ms(m);
    let due: Vec<u32> = state(m)
        .timers
        .iter()
        .filter(|(_, t)| now.wrapping_sub(t.1) as i32 >= 0)
        .map(|(&id, _)| id)
        .collect();
    for id in due {
        for _ in 0..4 {
            let Some(&(period, next, cb, user, periodic)) = state(m).timers.get(&id) else {
                break;
            };
            if (now.wrapping_sub(next) as i32) < 0 {
                break;
            }
            if periodic {
                if let Some(t) = state_mut(m).timers.get_mut(&id) {
                    t.1 = next.wrapping_add(period.max(1));
                }
            } else {
                state_mut(m).timers.remove(&id);
            }
            let started = std::time::Instant::now();
            m.call(cb, &[id, 0, user, 0, 0])?;
            let e = state_mut(m).timer_stats.entry(cb).or_default();
            e.0 += 1;
            e.1 += started.elapsed();
            if !periodic {
                break;
            }
        }
        // Far behind (a long frame): resume from now rather than firing a backlog.
        if let Some(t) = state_mut(m).timers.get_mut(&id)
            && (now.wrapping_sub(t.1) as i32) > 0
        {
            t.1 = now.wrapping_add(t.0.max(1));
        }
    }
    Ok(())
}

/// Telemetry: the guest timer callbacks that have fired, as `(module+offset, calls, total time)`,
/// most time first (`fire_timers` runs them on the game thread, in the frame's `timers` phase).
pub fn timer_report(m: &Machine) -> Vec<(String, u64, std::time::Duration)> {
    let Some(s) = m.ext::<WinState>() else { return Vec::new() };
    let mut v: Vec<_> = s
        .timer_stats
        .iter()
        .map(|(&cb, &(n, t))| {
            let at = m
                .modules()
                .iter()
                .find(|i| cb >= i.base && cb - i.base < i.size)
                .map_or_else(|| format!("{cb:#x}"), |i| format!("{}+{:#x}", i.name, cb - i.base));
            (at, n, t)
        })
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.2));
    v
}

/// Telemetry: every guest thread, its state and where it is (or resumes).
/// Bytes the guest holds in file-writer buffers it has not flushed, per file (host path, bytes).
///
/// The engine's log (`RavenShield.log`) goes through an `FArchiveFileWriter`: `Handle`, `Error`,
/// `Pos`, `BufferCount` and `Buffer[4096]` in that order, flushed only when the buffer is full
/// or the archive closes. A crash or a host exit leaves up to 4095 bytes in guest memory, which
/// this reads: for each written file the buffer its last `WriteFile` came from is the one at
/// `buf`, and it is a writer's buffer only when the dword 16 bytes before it is the file's own
/// handle and the count 4 bytes before it is at most 4096. A buffer that fails the check (a
/// write that did not come from an archive) reports nothing.
pub fn unflushed_writes(m: &Machine) -> Vec<(PathBuf, Vec<u8>)> {
    pending_writes(m)
        .into_iter()
        .map(|(_, _, path, bytes)| (path, bytes))
        .collect()
}

/// (handle, buffer address, host path, unflushed bytes) of each writer with bytes pending.
fn pending_writes(m: &Machine) -> Vec<(u32, u32, PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    // A run that failed before the OS layer was installed has no files.
    let Some(st) = m.ext::<WinState>() else { return out };
    for (h, obj) in st.handles.iter() {
        let Object::File(f) = obj else { continue };
        let buf = f.last_write_buf;
        if buf < 16 {
            continue;
        }
        let (Ok(handle), Ok(count)) = (m.mem().read_u32(buf - 16), m.mem().read_u32(buf - 4)) else {
            continue;
        };
        if handle != h || count == 0 || count > 4096 {
            continue;
        }
        let mut bytes = vec![0u8; count as usize];
        if m.mem().read_bytes(buf, &mut bytes).is_ok() {
            out.push((h, buf, f.host_path.clone(), bytes));
        }
    }
    out
}

/// Writes what [`unflushed_writes`] finds to the files, as the writers' own `Flush` would, and
/// zeroes their counts. For a run that is over (a crash, a panic, a window closed on a busy
/// game): the guest never gets to flush, so the host does. Returns the bytes written.
pub fn flush_unflushed(m: &mut Machine) -> usize {
    use std::io::Write;
    let mut done = 0;
    for (h, buf, _, bytes) in pending_writes(m) {
        if let Some(Object::File(f)) = state_mut(m).handles.get_mut(h)
            && f.file.write_all(&bytes).is_ok()
        {
            done += bytes.len();
            let _ = m.mem_mut().write_u32(buf - 4, 0);
        }
    }
    done
}

pub fn thread_report(m: &Machine) -> Vec<String> {
    m.ext::<WinState>().map_or_else(Vec::new, |s| {
        s.threads
            .report(m.cpu().eip)
            .into_iter()
            .map(|line| {
                let eip = line
                    .rsplit("eip=")
                    .next()
                    .and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok());
                let module = eip.and_then(|e| {
                    m.modules()
                        .iter()
                        .find(|i| e >= i.base && e - i.base < i.size)
                        .map(|i| format!("{}+{:#x}", i.name, e - i.base))
                });
                match eip.and_then(|e| m.thunk_name(e)).or(module) {
                    Some(n) => format!("{line} ({n})"),
                    None => line,
                }
            })
            .collect()
    })
}

/// Whether the game asked `ShellExecute` to start the game program again (the engine's
/// `RELAUNCH` command). It is not started: that is for whoever runs this process.
pub fn restart_requested(m: &Machine) -> bool {
    m.ext::<WinState>().is_some_and(|s| s.restart_requested)
}

/// Telemetry: calls into hosted OS functions so far, as `("dll!name", count)`.
pub fn calls(m: &Machine) -> Vec<(String, u64)> {
    m.import_calls()
        .into_iter()
        .filter(|(dll, _, _)| HOSTED_DLLS.contains(&dll.as_str()) || dll.starts_with("com:"))
        .map(|(dll, name, n)| (format!("{dll}!{name}"), n))
        .collect()
}

/// [`calls`] with the time spent inside each (inclusive of guest callbacks), most first.
pub fn call_times(m: &Machine) -> Vec<(String, u64, std::time::Duration)> {
    let mut v: Vec<_> = m
        .import_times()
        .into_iter()
        .filter(|(dll, _, _, _)| HOSTED_DLLS.contains(&dll.as_str()) || dll.starts_with("com:"))
        .map(|(dll, name, n, t)| (format!("{dll}!{name}"), n, t))
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    v
}

/// `TEB.LastErrorValue` lives at `fs:[0x34]`.
const TEB_LAST_ERROR: u32 = 0x34;

/// The guest thread's last-error value.
pub fn last_error(m: &Machine) -> u32 {
    m.mem()
        .read_u32(m.cpu().fs_base + TEB_LAST_ERROR)
        .unwrap_or(0)
}

pub fn set_last_error(m: &mut Machine, code: u32) -> Result<(), ExecError> {
    let teb = m.cpu().fs_base;
    m.mem_mut().write_u32(teb + TEB_LAST_ERROR, code)?;
    Ok(())
}

/// Reads a NUL-terminated ANSI (code page 1252) string from guest memory.
pub fn read_cstr(m: &Machine, addr: u32) -> Result<String, ExecError> {
    let mut bytes = Vec::new();
    for i in 0.. {
        match m.mem().read_u8(addr.wrapping_add(i))? {
            0 => break,
            b => bytes.push(b),
        }
    }
    Ok(bytes.iter().map(|&b| cp1252_char(b)).collect())
}

/// Reads a NUL-terminated UTF-16 string from guest memory.
pub fn read_wstr(m: &Machine, addr: u32) -> Result<String, ExecError> {
    let mut units = Vec::new();
    for i in 0.. {
        match m.mem().read_u16(addr.wrapping_add(2 * i))? {
            0 => break,
            u => units.push(u),
        }
    }
    Ok(String::from_utf16_lossy(&units))
}

/// Windows-1252 to Unicode.
pub fn cp1252_char(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    match b {
        0x80..=0x9F => char::from_u32(u32::from(HIGH[usize::from(b - 0x80)])).unwrap_or('?'),
        _ => char::from(b),
    }
}
