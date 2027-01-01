//! A replica of `RavenShield.exe`'s `WinMain`.
//!
//! The exe's own code is SteamStub-encrypted, so it is rebuilt from:
//! - its import table (`docs/re/oracle/ravenshield_imports.txt`)
//! - UE2's public launcher structure (init core, init windowing, init engine, main loop, exit)
//! - the game's own log under Proton (`docs/re/oracle/ravenshield_log.txt`)
//!
//! The exe-side helper objects `appInit` needs (allocator, log file, error and feedback
//! devices, file manager, and the `FConfigCacheIni` factory) are header-only classes compiled
//! into the executable. They come from the translated `UCC.exe`, which carries working copies:
//! it is loaded as a module and only its static constructors are run. The addresses below are
//! facts about the Steam 1.60 build 412 `UCC.exe`.

use x86_jit::{ExecError, Machine};

/// `UCC.exe` (1.60, preferred base 0x400000): the objects its `main` passes to `appInit`.
mod ucc {
    pub const MALLOC: u32 = 0x0041_08D4;
    pub const LOG: u32 = 0x0041_00A0;
    pub const ERROR: u32 = 0x0041_08B0;
    pub const WARN: u32 = 0x0041_08BC;
    pub const FILE_MANAGER: u32 = 0x0041_08D0;
    pub const CONFIG_FACTORY: u32 = 0x0040_8090;
    /// `_initterm` ranges from `mainCRTStartup`: C initializers, then C++ constructors.
    pub const XI: (u32, u32) = (0x0041_000C, 0x0041_0010);
    pub const XC: (u32, u32) = (0x0041_0000, 0x0041_0008);
    /// `__onexitbegin`/`__onexitend`: -1 makes the exe's `atexit` use the CRT's own table.
    pub const ONEXIT: [u32; 2] = [0x0041_0984, 0x0041_0988];
}

const LOAD_NO_FAIL: u32 = 0x1;

/// Resolved exports of the game DLLs the launcher calls.
pub struct Game {
    core: u32,
    pub engine_obj: u32,
    tick: u32,
    window_manager_tick: Option<u32>,
    stats: Option<LoopStats>,
    /// The random-seed hook (see [`crate::seed`]), if Core.dll took it.
    pub seed_hook: Option<crate::seed::Hook>,
}

/// What the exe's main loop does with the engine's stats each frame (`docs/re/fstats-1.60.md`):
/// `GStats.Clear()` at the start; at the end, the frame's cycles into the `Frame` stat and
/// `GScriptCycles` into the `Game Script` stat, then `GScriptCycles` back to 0.
#[derive(Debug, Clone, Copy)]
struct LoopStats {
    clear: u32,
    gstats: u32,
    /// `GEngineStats`: its dwords are the indices `FEngineStats::Init` got from `RegisterStats`.
    engine_stats: u32,
    script_cycles: u32,
}

/// `FStats`: the DWORD stats' values (`TArray<INT>`).
const GSTATS_DWORDS: u32 = 0x1c;
/// `FEngineStats`: the index of the `Frame` stat and of the `Game Script` stat.
const STAT_FRAME: u32 = 0x04;
const STAT_SCRIPT: u32 = 0xfc;

impl LoopStats {
    fn resolve(m: &Machine) -> Option<LoopStats> {
        Some(LoopStats {
            clear: export(m, "engine.dll", "?Clear@FStats@@QAEXXZ").ok()?,
            gstats: export(m, "engine.dll", "?GStats@@3VFStats@@A").ok()?,
            engine_stats: export(m, "engine.dll", "?GEngineStats@@3VFEngineStats@@A").ok()?,
            script_cycles: export(m, "core.dll", "?GScriptCycles@@3HA").ok()?,
        })
    }

    /// The end of a frame that took `cycles`. A stat index outside the values is left alone.
    fn end_frame(&self, m: &mut Machine, cycles: u32) -> Result<(), ExecError> {
        let (data, n) = (m.mem().read_u32(self.gstats + GSTATS_DWORDS)?, m.mem().read_u32(self.gstats + GSTATS_DWORDS + 4)?);
        let script = m.mem().read_u32(self.script_cycles)?;
        for (stat, v) in [(STAT_FRAME, cycles), (STAT_SCRIPT, script)] {
            let i = m.mem().read_u32(self.engine_stats + stat)?;
            if data != 0 && i < n {
                m.mem_mut().write_u32(data.wrapping_add(4 * i), v)?;
            }
        }
        m.mem_mut().write_u32(self.script_cycles, 0)?;
        Ok(())
    }
}

fn export(m: &Machine, module: &str, name: &str) -> Result<u32, ExecError> {
    let base = m
        .module_handle(Some(module))
        .ok_or_else(|| ExecError::Host(format!("{module} is not loaded")))?;
    m.get_proc_address(base, name)
        .ok_or_else(|| ExecError::Host(format!("{module} does not export {name}")))
}

fn set_global(m: &mut Machine, name: &str, v: u32) -> Result<(), ExecError> {
    let p = export(m, "core.dll", name)?;
    m.mem_mut().write_u32(p, v)?;
    Ok(())
}

fn global(m: &Machine, name: &str) -> Result<u32, ExecError> {
    Ok(m.mem().read_u32(export(m, "core.dll", name)?)?)
}

/// The slot of `method` (exported by `module`) in the live object's vtable.
fn vtable_slot(m: &Machine, obj: u32, module: &str, method: &str) -> Result<u32, ExecError> {
    let table = m.mem().read_u32(obj)?;
    let target = export(m, module, method)?;
    for slot in 0..512 {
        if m.mem().read_u32(table + 4 * slot)? == target {
            return Ok(slot);
        }
    }
    Err(ExecError::Host(format!(
        "{method} is not in the object's vtable"
    )))
}

fn virtual_fn(m: &Machine, obj: u32, slot: u32) -> Result<u32, ExecError> {
    let vtbl = m.mem().read_u32(obj)?;
    Ok(m.mem().read_u32(vtbl + 4 * slot)?)
}

fn guest_wstr(m: &mut Machine, s: &str) -> Result<u32, ExecError> {
    win_api::alloc_guest(m, &win_api::utf16z(s))
}

/// Loads the executable-side support (`UCC.exe`), the DLLs `RavenShield.exe` links against
/// (Window, Core, Engine, in its import order) and runs `appInit` and the engine's `Init`.
pub fn boot(m: &mut Machine, ucc_bytes: &[u8], cmdline: &str, seed: Option<u32>) -> Result<Game, ExecError> {
    // The exe's static imports load first, as the Windows loader would.
    m.load_module("UCC.exe", ucc_bytes)?;
    // Before any of its code runs: its allocator must take a request for 0 bytes, as the original's does.
    eprintln!("{}", crate::malloczero::apply(m));
    for dll in ["Window.dll", "Core.dll", "Engine.dll"] {
        m.load_library(dll)?;
    }
    // Before any script runs: a big map's squad start must not count as an endless loop.
    if let Some(core) = m.module_handle(Some("core.dll")) {
        let limit = std::env::var("RS3_RUNAWAY_LIMIT").ok();
        eprintln!("{}", crate::runaway::apply(m, core, limit.as_deref()));
    }
    // Before the engine's `Init` seeds the random numbers: note the seed, or give it the replay's.
    let seed_hook = crate::seed::install(m, seed)?;
    // UCC's CRT start-up minus `main`: the exit table, C initializers, then C++ static
    // constructors.
    for p in ucc::ONEXIT {
        m.mem_mut().write_u32(p, u32::MAX)?;
    }
    let initterm = export(m, "msvcr71.dll", "_initterm")?;
    m.call(initterm, &[ucc::XI.0, ucc::XI.1])?;
    m.call(initterm, &[ucc::XC.0, ucc::XC.1])?;

    // Init core.
    set_global(m, "?GIsStarted@@3HA", 1)?;
    set_global(m, "?GIsClient@@3HA", 1)?;
    set_global(m, "?GIsGuarded@@3HA", 1)?;
    let package = guest_wstr(m, "RavenShield")?;
    let cmd = guest_wstr(m, cmdline)?;
    let app_init = export(
        m,
        "core.dll",
        "?appInit@@YAXPBG0PAVFMalloc@@PAVFOutputDevice@@PAVFOutputDeviceError@@PAVFFeedbackContext@@PAVFFileManager@@P6APAVFConfigCache@@XZH@Z",
    )?;
    m.call(
        app_init,
        &[
            package,
            cmd,
            ucc::MALLOC,
            ucc::LOG,
            ucc::ERROR,
            ucc::WARN,
            ucc::FILE_MANAGER,
            ucc::CONFIG_FACTORY,
            1,
        ],
    )?;
    // Init mode: a game client (server, scriptable, not the editor).
    set_global(m, "?GIsServer@@3HA", 1)?;
    set_global(m, "?GIsClient@@3HA", 1)?;
    set_global(m, "?GIsEditor@@3HA", 0)?;
    set_global(m, "?GIsScriptable@@3HA", 1)?;
    set_global(m, "?GLazyLoad@@3HA", 0)?;

    // Init windowing.
    let init_windowing = export(m, "window.dll", "?InitWindowing@@YAXXZ")?;
    m.call(init_windowing, &[])?;

    // Init engine: the class named by [Engine.Engine] GameEngine, constructed and initialised.
    let game_engine_class = export(m, "engine.dll", "?StaticClass@UGameEngine@@SAPAVUClass@@XZ")?;
    let base_class = m.call(game_engine_class, &[])?;
    let load_class = export(
        m,
        "core.dll",
        "?StaticLoadClass@UObject@@SAPAVUClass@@PAV2@PAV1@PBG2KPAVUPackageMap@@@Z",
    )?;
    let ini_name = guest_wstr(m, "ini:Engine.Engine.GameEngine")?;
    let engine_class = m.call(load_class, &[base_class, 0, ini_name, 0, LOAD_NO_FAIL, 0])?;
    let transient = m.call(
        export(
            m,
            "core.dll",
            "?GetTransientPackage@UObject@@SAPAVUPackage@@XZ",
        )?,
        &[],
    )?;
    let construct = export(
        m,
        "core.dll",
        "?StaticConstructObject@UObject@@SAPAV1@PAVUClass@@PAV1@VFName@@K1PAVFOutputDevice@@H@Z",
    )?;
    let error = global(m, "?GError@@3PAVFOutputDeviceError@@A")?;
    let engine_obj = m.call(construct, &[engine_class, transient, 0, 0, 0, error, 0])?;
    if engine_obj == 0 {
        return Err(ExecError::Host(
            "could not construct the game engine".into(),
        ));
    }
    let init_slot = vtable_slot(m, engine_obj, "engine.dll", "?Init@UGameEngine@@UAEXXZ")?;
    let init = virtual_fn(m, engine_obj, init_slot)?;
    m.call_this(init, engine_obj, &[])?;

    // Main loop entry: the engine is now running.
    set_global(m, "?GIsRunning@@3HA", 1)?;
    let tick_slot = vtable_slot(m, engine_obj, "engine.dll", "?Tick@UGameEngine@@UAEXM@Z")?;
    let tick = virtual_fn(m, engine_obj, tick_slot)?;
    let core = m.module_handle(Some("core.dll")).unwrap_or(0);
    let wm = global(m, "?GWindowManager@@3PAVUSubsystem@@A")?;
    let window_manager_tick = if wm == 0 {
        None
    } else {
        vtable_slot(m, wm, "window.dll", "?Tick@UWindowManager@@UAEXM@Z").ok()
    };
    let stats = LoopStats::resolve(m);
    Ok(Game {
        core,
        engine_obj,
        tick,
        window_manager_tick,
        stats,
        seed_hook,
    })
}

impl Game {
    /// The last frame's script cycles: `GScriptCycles` as the frame's end stored it in the
    /// `Game Script` stat (`docs/re/fstats-1.60.md`). None without the stats.
    pub fn script_cycles(&self, m: &Machine) -> Option<u32> {
        let s = self.stats.as_ref()?;
        let mem = m.mem();
        let (data, n) = (mem.read_u32(s.gstats + GSTATS_DWORDS).ok()?, mem.read_u32(s.gstats + GSTATS_DWORDS + 4).ok()?);
        let i = mem.read_u32(s.engine_stats + STAT_SCRIPT).ok()?;
        if data == 0 || i >= n {
            return None;
        }
        mem.read_u32(data.wrapping_add(4 * i)).ok()
    }

    /// One main-loop iteration: `Engine->Tick(dt)`, the window manager's tick, then the
    /// Windows message loop. Returns false once the game asked to exit.
    pub fn frame(&self, m: &mut Machine, dt: f32) -> Result<bool, ExecError> {
        // As the exe's loop: the stats start each frame empty, clocked from here.
        if let Some(s) = &self.stats {
            m.call_this(s.clear, s.gstats, &[])?;
        }
        let start = x86_jit::guest_ns_peek() as u32;
        m.call_this(self.tick, self.engine_obj, &[dt.to_bits()])?;
        let wm = global(m, "?GWindowManager@@3PAVUSubsystem@@A")?;
        if let (Some(slot), true) = (self.window_manager_tick, wm != 0) {
            let f = virtual_fn(m, wm, slot)?;
            m.call_this(f, wm, &[dt.to_bits()])?;
        }
        let quit = win_api::window::dispatch_pending(m)?;
        if let Some(s) = &self.stats {
            // The guest's `appCycles` is the low dword of our nanosecond time-stamp counter.
            s.end_frame(m, (x86_jit::guest_ns_peek() as u32).wrapping_sub(start))?;
        }
        let exit = global(m, "?GIsRequestingExit@@3HA")? != 0;
        Ok(!quit && !exit && self.core != 0)
    }

    /// Clean shutdown: `appPreExit`, then `appExit`.
    pub fn exit(&self, m: &mut Machine) -> Result<(), ExecError> {
        set_global(m, "?GIsRunning@@3HA", 0)?;
        m.call(export(m, "core.dll", "?appPreExit@@YAXXZ")?, &[])?;
        set_global(m, "?GIsGuarded@@3HA", 0)?;
        m.call(export(m, "core.dll", "?appExit@@YAXXZ")?, &[])?;
        set_global(m, "?GIsStarted@@3HA", 0)?;
        // What process exit does in the CRT: run `atexit` handlers (static destructors) and
        // flush stdio, which writes out the rest of the log.
        m.call(export(m, "msvcr71.dll", "_cexit")?, &[])?;
        Ok(())
    }
}

/// The text of `GErrorHist` (the engine's error message and guard history) after a failure.
pub fn error_history(m: &Machine) -> Option<String> {
    let p = export(m, "core.dll", "?GErrorHist@@3PAGA").ok()?;
    let s = win_api::read_wstr(m, p).ok()?;
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};
    use x86_jit::Machine;

    use super::*;

    #[test]
    fn the_frame_end_stores_frame_and_script_cycles() {
        const D: u32 = 0x3100_0000;
        let (gstats, engine_stats, script, values) = (D, D + 0x200, D + 0x600, D + 0x800);
        let mut mem = GuestMemory::new().unwrap();
        mem.map(D, 0x1000, Prot::RW).unwrap();
        // Four DWORD stats; `Frame` is stat 0 and `Game Script` stat 2.
        mem.write_u32(gstats + GSTATS_DWORDS, values).unwrap();
        mem.write_u32(gstats + GSTATS_DWORDS + 4, 4).unwrap();
        mem.write_u32(engine_stats + STAT_FRAME, 0).unwrap();
        mem.write_u32(engine_stats + STAT_SCRIPT, 2).unwrap();
        mem.write_u32(script, 1234).unwrap();
        let mut m = Machine::new(mem).unwrap();
        let s = LoopStats { clear: 0, gstats, engine_stats, script_cycles: script };
        s.end_frame(&mut m, 16_000_000).unwrap();
        let read = |m: &Machine, a| m.mem().read_u32(a).unwrap();
        assert_eq!(read(&m, values), 16_000_000);
        assert_eq!(read(&m, values + 8), 1234);
        assert_eq!(read(&m, script), 0, "the script clock starts again");
        // Before the stats are registered (indices past the values) nothing else is written.
        m.mem_mut().write_u32(engine_stats + STAT_SCRIPT, 9).unwrap();
        m.mem_mut().write_u32(script, 77).unwrap();
        s.end_frame(&mut m, 5).unwrap();
        assert_eq!(read(&m, values + 8), 1234);
        assert_eq!(read(&m, script), 0);
    }
}
