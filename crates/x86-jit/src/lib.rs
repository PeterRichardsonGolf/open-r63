//! Translates 32-bit x86 guest code (the Raven Shield 1.60 DLLs) to native host code with
//! Cranelift and runs it against a [`GuestMemory`].
//!
//! Execution model: every guest basic block becomes a host function that returns the next guest
//! EIP. [`Machine`] runs a dispatcher loop over a block cache. Imports resolve to *thunk*
//! addresses (`0xFFFF_0000 + 16*n`) that the dispatcher routes to Rust host functions.

mod alu;
mod cpu;
pub mod crt;
pub mod ftol;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod hwfault;
mod lift;
pub mod link;
pub mod native;
pub mod pe_id;
mod mmx;
pub mod seh;
mod sse;
mod sse2;
mod sse2d;
mod x87;

use std::any::{Any, TypeId};
use std::collections::HashMap;

use guest_mem::{GuestMemory, MemError, Prot};
use thiserror::Error;

pub use cpu::{Cpu, X87Fixup, X87State, flag};
pub use lift::{
    BlockFn, CodeStats, SPEC_CW, SPEC_CW_MASK, X87Fuse, X87Spec, is_spec_cw, x87_fuse_mismatches,
    x87_spec_mismatches,
};
pub use link::{DirSource, ModuleSource, TlsHook, UnresolvedImport, module_key};
pub use pe_loader::StaticTls;
pub use seh::SehStack;
/// The guest clock: nanoseconds, what `rdtsc` returns to the guest.
pub use x87::{
    cpuid_table, guest_ns, guest_ns_peek, set_virtual_clock, set_virtual_clock_cap, set_virtual_clock_monotonic, virtual_clock_behind,
    virtual_clock_now, virtual_clock_overruns,
};
/// The MMX integer ops the lifter supports, and their reference semantics (for tests).
#[doc(hidden)]
pub use mmx::{
    helper_lowered as mmx_helper_lowered, int_ops as mmx_int_ops, reference as mmx_reference,
};
/// With `RS3_EXIT_STATS=1`: how many SSE instructions ran, by operation and form.
pub use sse::counts as sse_counts;
/// With `RS3_EXIT_STATS=1`: guest string-op helper calls by op, size, REP form, direction and count.
pub use alu::string_counts;
pub use sse::{
    Fast as SseFast, fast_mismatches as sse_fast_mismatches, host_mxcsr, mxcsr_repairs as sse_mxcsr_repairs,
    pin_host_mxcsr,
};
/// The SSE instructions the lifter supports (for tests).
#[doc(hidden)]
pub use sse::mnemonics as sse_mnemonics;
/// The SSE2 integer instructions the lifter supports, and their reference semantics (for tests).
#[doc(hidden)]
pub use sse2::{mnemonics as sse2_mnemonics, reference as sse2_reference};
#[doc(hidden)]
pub use sse2d::mnemonics as sse2d_mnemonics;

const STACK_BASE: u32 = 0x0010_0000;
const STACK_SIZE: u32 = 0x0010_0000;
const TEB: u32 = 0x7FFD_E000;
pub(crate) const THUNK_BASE: u32 = 0xFFFF_0000;
pub(crate) const THUNK_END: u32 = 0xFFFF_F000;
/// Return address pushed by [`Machine::call`]; reaching it ends the call.
const SENTINEL_RET: u32 = 0xFFFF_FFF0;
const DEFAULT_BUDGET: u64 = 10_000_000;
/// Entries in the ring of recently entered blocks (crash diagnostics).
const RECENT: usize = 32;

/// The last guest access violation: where, what it touched, and the registers (EAX, ECX, EDX,
/// EBX, ESP, EBP, ESI, EDI) at that instruction. Kept for crash reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub eip: u32,
    pub addr: u32,
    pub write: bool,
    pub gpr: [u32; 8],
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecError {
    #[error("guest page fault at eip 0x{eip:08x}: {} 0x{addr:08x}", if *write { "write to" } else { "read from" })]
    PageFault { eip: u32, addr: u32, write: bool },
    #[error("{dll}!{name} not implemented")]
    UnimplementedImport { dll: String, name: String },
    #[error("unsupported instruction {mnemonic} at 0x{eip:08x}")]
    Unsupported { eip: u32, mnemonic: String },
    #[error("block budget exceeded")]
    BudgetExceeded,
    #[error("cannot decode instruction at 0x{eip:08x}")]
    Decode { eip: u32 },
    #[error("guest process exited with code {0}")]
    Exit(u32),
    #[error("unhandled guest exception 0x{code:08x} at 0x{eip:08x}")]
    UnhandledException { code: u32, eip: u32 },
    #[error("{0}")]
    Host(String),
}

impl From<MemError> for ExecError {
    fn from(e: MemError) -> Self {
        match e {
            MemError::Unmapped { addr } => ExecError::PageFault {
                eip: 0,
                addr,
                write: false,
            },
            other => ExecError::Host(other.to_string()),
        }
    }
}

pub use native::ExecMode;

/// How a host function returns to the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRet {
    /// cdecl: pop the return address only.
    Ret,
    /// stdcall: pop the return address and `n` bytes of arguments.
    RetN(u32),
    /// Continue at the guest EIP (and ESP) the host function already set; pop nothing.
    Jump,
}

pub type HostFn = fn(&mut Machine) -> Result<HostRet, ExecError>;

/// Hasher for `TypeId` keys, which are already hashes: the hosted layers look their state up
/// on nearly every call, and SipHash there was 1.5% of an in-mission frame.
#[derive(Default)]
struct IdHash(u64);

impl std::hash::Hasher for IdHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 ^= v;
    }
    fn write_u128(&mut self, v: u128) {
        self.0 ^= (v as u64) ^ ((v >> 64) as u64);
    }
}

struct Thunk {
    dll: String,
    name: String,
    f: Option<HostFn>,
    hits: u64,
    /// Time inside the host function over the timed calls (inclusive: guest callbacks it makes
    /// count too), and how many calls were timed (one in [`TIME_EVERY`]).
    time: std::time::Duration,
    timed: u64,
}

/// With call timing on, the first call of each hosted function and every this-many-th after it
/// is timed; [`Machine::import_times`] scales the sum by calls over timed calls.
const TIME_EVERY: u64 = 16;

/// Slots in the dispatcher's direct-mapped block table (translated code computes the same
/// slot: `lift::FAST_MASK`).
const FAST_SLOTS: usize = 1 << 16;
/// Most blocks the native dispatch loop runs before control comes back here.
const CHAIN_HOPS: u64 = 4096;

fn fast_slot(eip: u32) -> usize {
    ((eip ^ (eip >> 16)) as usize) & (FAST_SLOTS - 1)
}

/// `RS3_X87_SPEC_LOG=1`: one stderr line per control-word guard exit.
fn spec_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_X87_SPEC_LOG").as_deref() == Ok("1"))
}

/// [`Machine::x87_spec_stats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct X87SpecStats {
    /// Guards that found another control word than [`SPEC_CW`] and left.
    pub guard_exits: u64,
    /// Guard exits by the control word they found (sorted by control word).
    pub exit_cws: Vec<(u16, u64)>,
    /// Addresses translated without specialisation since (sorted).
    pub generic_eips: Vec<u32>,
    /// Per guarded address (sorted), how often each TOP value was sampled there (about 1 in 64
    /// guard passes, counted by translated code; for the constant-TOP decision, spec 1.3).
    pub top_at_entry: Vec<(u32, [u64; 8])>,
}

/// [`Machine::stats`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineStats {
    pub code: CodeStats,
}

pub struct Machine {
    mem: GuestMemory,
    cpu: Box<Cpu>,
    tr: lift::Translator,
    /// Time hosted calls ([`Machine::import_times`]); off by default. Sampled (one call in
    /// [`TIME_EVERY`]): reading the clock twice per call was over 3% of an in-mission frame.
    time_calls: bool,
    cache: HashMap<u32, BlockFn>,
    /// Translations dropped by `forget_translations*` (for [`CodeStats::forgotten`]).
    forgotten: u64,
    /// Entries in the order they were first translated (may hold entries since forgotten).
    order: Vec<u32>,
    /// Imports bound to guest code instead of a host thunk ([`Machine::set_guest_stub`]).
    guest_stubs: HashMap<(String, String), u32>,
    /// The guest byte ranges each cached translation was made from.
    spans: HashMap<u32, Vec<(u32, u32)>>,
    /// A direct-mapped table in front of `cache` (the dispatcher looks a block up for every
    /// one it runs, ~1.5 million times a game frame): slot [`fast_slot`], tagged by EIP.
    fast: Box<[cpu::FastSlot]>,
    thunks: Vec<Thunk>,
    thunk_index: HashMap<(String, String), u32>,
    budget: u64,
    pub(crate) crt: crt::CrtState,
    linker: link::Linker,
    ext: HashMap<TypeId, Box<dyn Any>, std::hash::BuildHasherDefault<IdHash>>,
    pub(crate) seh: seh::SehState,
    recent: [u32; RECENT],
    recent_pos: usize,
    last_fault: Option<Fault>,
    /// For each active [`Machine::call`], innermost last: the thread (`fs_base`) and the head
    /// of its `fs:[0]` chain when the call began. Exceptions raised inside the call do not
    /// search past that frame (it belongs to guest code outside the host call).
    pub(crate) call_bounds: Vec<(u32, u32)>,
    /// Telemetry: blocks executed (all calls).
    pub blocks_run: u64,
    /// Telemetry: entries into translated code from the dispatcher, and how many of those
    /// left for a guest address rather than a hosted function (a block-table miss, the hop
    /// allowance running out, or an exit the native loop can't chain).
    pub enters: u64,
    pub guest_exits: u64,
    /// Telemetry: x87 instructions that left a block because their inline form did not apply
    /// ([`lift::EXIT_REDO`]).
    pub x87_redos: u64,
    /// Control-word guards that left ([`X87Spec`], `lift::EXIT_SPEC`).
    pub x87_spec_guard_exits: u64,
    /// Guard exits by the control word found.
    x87_spec_exit_cws: std::collections::BTreeMap<u16, u64>,
    /// Telemetry: time spent translating new blocks (all calls).
    translate_time: std::time::Duration,
    /// A hosted call run from the dispatch loop failed or panicked: what `run` returns or
    /// resumes when the loop leaves with [`lift::EXIT_HOST_ERROR`].
    pending: Option<HostPending>,
    /// Entries into translated code running now (nested ones from hosted functions included).
    active: u32,
    /// A [`Machine::set_chain`] made while translated code ran, applied once none does.
    pending_chain: Option<bool>,
    /// Native execution ([`Machine::new_native`]); `None` runs the translator.
    native: Option<native::NativeState>,
    /// Called every [`SLICE_EVERY`] hosted calls from the outermost guest call; see
    /// [`Machine::set_slice_hook`].
    slice_hook: Option<SliceHook>,
    slice_count: u32,
}

/// A time-slice hook: runs just before a hosted function (the guest is about to call it, with the
/// call's arguments still on the stack). It may switch guest threads exactly as a blocking host
/// function does, resuming this one with the call retried; it returns whether it switched, in
/// which case the hosted function is not run now.
pub type SliceHook = fn(&mut Machine) -> bool;

/// Hosted calls between two runs of the slice hook.
pub const SLICE_EVERY: u32 = 1024;

/// A translation a run made: where it starts, which guest bytes it came from and their hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationRecord {
    pub entry: u32,
    pub spans: Vec<(u32, u32)>,
    pub hash: u64,
}

/// What [`Machine::pretranslate`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pretranslated {
    /// Translated now.
    Done,
    /// Already translated.
    Present,
    /// The guest bytes differ from the record: left alone.
    Stale,
    /// The guest bytes are not mapped (yet): left alone.
    Unmapped,
    /// The translator refused the block.
    Failed,
}

/// FNV-1a over the bytes of the ranges; `None` when one is not readable.
fn hash_spans(mem: &GuestMemory, spans: &[(u32, u32)]) -> Option<u64> {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = Vec::new();
    for &(lo, hi) in spans {
        let len = hi.checked_sub(lo)? as usize;
        if len == 0 || len > 1 << 16 {
            return None;
        }
        buf.resize(len, 0);
        mem.read_bytes(lo, &mut buf).ok()?;
        for b in &buf {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        // Range edges count, so moving a byte between ranges changes the hash.
        h = (h ^ 0xff).wrapping_mul(0x0100_0000_01b3);
    }
    Some(h)
}

enum HostPending {
    Err(ExecError),
    Panic(Box<dyn Any + Send>),
}

/// A hosted call from the native dispatch loop (its `eip` is a thunk): runs it as
/// [`Machine::run`] would and returns where the guest goes on, or
/// [`lift::EXIT_HOST_ERROR`] with the error or panic left in the `Machine`. Rust must not
/// unwind through translated frames, so panics are caught here.
///
/// # Safety
/// `cpu` is the `Cpu` of the `Machine` that `cpu.machine` names, inside
/// `Machine::enter_translated` (which sets it and outlives the call).
pub(crate) unsafe extern "C" fn rs3_host_call(cpu: *mut Cpu, eip: u32) -> u32 {
    // SAFETY: caller contract.
    let m = unsafe { &mut *((*cpu).machine as *mut Machine) };
    // A host function that runs guest code enters again, setting the hop allowance for that
    // entry; this entry goes on with its own.
    let left = m.cpu.chain_left;
    m.cpu.eip = eip;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.run_thunk(eip)));
    m.cpu.chain_left = left;
    match r {
        Ok(Ok(())) => m.cpu.eip,
        Ok(Err(e)) => {
            m.pending = Some(HostPending::Err(e));
            lift::EXIT_HOST_ERROR
        }
        Err(p) => {
            m.pending = Some(HostPending::Panic(p));
            lift::EXIT_HOST_ERROR
        }
    }
}

/// The code of the translated block at `eip` for chaining translated code (`RS3_CHAIN`) that
/// missed it in the block table: found in the cache or translated now, and put in the table.
/// 0 when the dispatcher must handle `eip` itself: a hosted function's thunk, the end of a
/// [`Machine::call`], an exit code, or a translation that failed or panicked. A failed one is
/// translated twice: the block returns `eip`, and `Machine::run` translates it again to report
/// the error (or resume the panic) where it can. Only code that can't be translated pays this,
/// once per run into it.
///
/// # Safety
/// As [`rs3_host_call`].
pub(crate) unsafe extern "C" fn rs3_resolve(cpu: *mut Cpu, eip: u32) -> usize {
    if eip >= THUNK_BASE {
        return 0;
    }
    // SAFETY: caller contract.
    let m = unsafe { &mut *((*cpu).machine as *mut Machine) };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.block_for(eip))) {
        Ok(Ok(f)) => f,
        _ => 0,
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        // Native state first, while guest memory (its stub and context pages, the clock's cells)
        // is still mapped.
        drop(self.native.take());
    }
}

impl Machine {
    /// Maps a 1 MiB stack at `0x0010_0000` and a TEB at `0x7FFD_E000` (fs base).
    pub fn new(mut mem: GuestMemory) -> Result<Self, ExecError> {
        mem.map(STACK_BASE, STACK_SIZE, Prot::RW)?;
        mem.map(TEB, 0x1000, Prot::RW)?;
        mem.write_u32(TEB, 0xFFFF_FFFF)?; // SEH chain head: end of list
        mem.write_u32(TEB + 4, STACK_BASE + STACK_SIZE)?; // stack base (top)
        mem.write_u32(TEB + 8, STACK_BASE)?; // stack limit
        mem.write_u32(TEB + 0x18, TEB)?; // self
        let cpu = Box::new(Cpu {
            gpr: [0, 0, 0, 0, STACK_BASE + STACK_SIZE - 16, 0, 0, 0],
            eip: 0,
            flags: 0x202,
            fs_base: TEB,
            fault_addr: 0,
            fault_write: 0,
            fault_fixup: 0,
            mem_base: mem.base(),
            page_map: mem.page_map_ptr(),
            fast_table: std::ptr::null(),
            chain_left: 0,
            call_depth: 0,
            exit_counts: [0; 12],
            fpu: X87State::default(),
            xmm: [[0; 4]; 8],
            mxcsr: 0x1F80,
            sse_tmp: [0; 4],
            machine: 0,
        });
        let mut m = Self {
            mem,
            cpu,
            tr: lift::Translator::new()?,
            time_calls: false,
            cache: HashMap::new(),
            forgotten: 0,
            order: Vec::new(),
            guest_stubs: HashMap::new(),
            spans: HashMap::new(),
            fast: vec![cpu::FastSlot::default(); FAST_SLOTS].into_boxed_slice(),
            thunks: Vec::new(),
            thunk_index: HashMap::new(),
            budget: DEFAULT_BUDGET,
            crt: crt::CrtState::default(),
            linker: link::Linker::default(),
            ext: HashMap::default(),
            seh: seh::SehState::default(),
            recent: [0; RECENT],
            recent_pos: 0,
            last_fault: None,
            call_bounds: Vec::new(),
            slice_hook: None,
            slice_count: 0,
            blocks_run: 0,
            enters: 0,
            guest_exits: 0,
            x87_redos: 0,
            x87_spec_guard_exits: 0,
            x87_spec_exit_cws: std::collections::BTreeMap::new(),
            translate_time: std::time::Duration::ZERO,
            pending: None,
            active: 0,
            pending_chain: None,
            native: None,
        };
        m.seh.ret_thunk = m.thunk("rs3", "seh_handler_return", Some(seh::handler_return));
        m.seh.trace = std::env::var_os("RS3_TRACE_SEH").is_some();
        m.seh.nested_thunk = m.thunk("rs3", "seh_nested_handler", Some(seh::nested_handler));
        Ok(m)
    }

    /// Stores the state of a hosted layer (one value per type), replacing any previous one.
    pub fn set_ext<T: Any>(&mut self, value: T) {
        self.ext.insert(TypeId::of::<T>(), Box::new(value));
    }

    pub fn ext<T: Any>(&self) -> Option<&T> {
        self.ext.get(&TypeId::of::<T>())?.downcast_ref()
    }

    pub fn ext_mut<T: Any>(&mut self) -> Option<&mut T> {
        self.ext.get_mut(&TypeId::of::<T>())?.downcast_mut()
    }

    /// Lends the `T` state and the machine together. The state is out of the slot while `f`
    /// runs, so `f` must not look it up again. Panics when no `T` is installed.
    pub fn with_ext<T: Any, R>(&mut self, f: impl FnOnce(&mut Machine, &mut T) -> R) -> R {
        let mut state = self
            .ext
            .remove(&TypeId::of::<T>())
            .unwrap_or_else(|| panic!("no {} installed", std::any::type_name::<T>()));
        let r = f(self, state.downcast_mut().expect("keyed by TypeId"));
        self.ext.insert(TypeId::of::<T>(), state);
        r
    }

    #[inline]
    /// A machine that runs guest code natively, in 32-bit compatibility mode (x86-64
    /// Linux and Windows).
    /// `mem` must be identity memory ([`GuestMemory::new_identity`]) and [`native::probe`] must
    /// pass. Host functions, SEH and everything else work as for [`Machine::new`].
    pub fn new_native(mem: GuestMemory) -> Result<Self, ExecError> {
        Self::new_native_with(mem, native::NativeOptions::default())
    }

    /// [`Machine::new_native`] with the CPUID path and the time-stamp counter chosen by `opts`.
    pub fn new_native_with(mem: GuestMemory, opts: native::NativeOptions) -> Result<Self, ExecError> {
        if !mem.is_identity() {
            return Err(ExecError::Host("native execution needs identity guest memory".into()));
        }
        native::check_available()?;
        let mut m = Self::new(mem)?;
        m.native = Some(native::NativeState::install(&mut m, opts)?);
        let spare = m.stack_spare();
        if spare != 0 {
            m.mem.map(STACK_BASE - spare, spare, Prot::RW)?;
            m.guard_guest_stack(STACK_BASE)?;
        }
        Ok(m)
    }

    /// Bytes a guest stack needs below the limit the guest sees, mapped as the stack is: only for native
    /// mode on Windows, whose reports of faults go on the guest's stack. No other mode's memory changes.
    pub fn stack_spare(&self) -> u32 {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.native.is_some() {
            return native::STACK_SPARE;
        }
        0
    }

    /// Has an overflow of the stack that ends at `limit` reported as an error, once its
    /// [`Self::stack_spare`] is mapped. Does nothing where there is no spare.
    pub fn guard_guest_stack(&mut self, limit: u32) -> Result<(), ExecError> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.native.is_some() {
            return native::guard_stack(limit);
        }
        let _ = limit;
        Ok(())
    }

    /// Runs a small guest function on a new native machine, before any module is loaded: whether it
    /// computes, keeps its thread block and gets its faults. Linux tries 32-bit code in
    /// [`native::probe`] already and does nothing here.
    pub fn native_self_test(&mut self) -> Result<(), native::NativeUnavailable> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.native.is_some() {
            return native::self_test(self);
        }
        Ok(())
    }

    /// Sets the time-slice hook: every [`SLICE_EVERY`] hosted calls made while the outermost
    /// guest call runs (not from a guest callback a host function made), the hook runs before the
    /// hosted function. It lets a host that schedules cooperative guest threads give the others a
    /// turn during one long main-thread call (a map load), in either execution mode.
    pub fn set_slice_hook(&mut self, hook: Option<SliceHook>) {
        self.slice_hook = hook;
    }

    /// How many [`Machine::call`]s are running, nested ones from hosted functions included.
    pub fn call_nesting(&self) -> usize {
        self.call_bounds.len()
    }

    /// How native mode answers the guest's `cpuid` (`None` for the translator, which always
    /// answers from [`cpuid_table`]).
    pub fn native_cpuid_mode(&self) -> Option<native::CpuidMode> {
        self.native.as_ref().map(native::NativeState::cpuid_mode)
    }

    /// Calls out of native guest code made with values on the guest's x87 stack (0 for the
    /// translator).
    pub fn native_x87_top_nonzero(&self) -> u64 {
        self.native.as_ref().map_or(0, native::NativeState::x87_top_nonzero)
    }

    /// The guest registers at the last native fault or watchdog stop (`None` for the translator).
    pub fn native_last_context(&self) -> Option<native::NativeContext> {
        self.native.as_ref().and_then(native::NativeState::last_context)
    }

    /// Native mode's hang watchdog: an outermost guest call that uses more than `limit` of the
    /// thread's CPU time ends with an error (`None`: off). Does nothing for the translator, whose
    /// block budget ([`Machine::set_budget`]) does this job.
    pub fn set_native_watchdog(&mut self, limit: Option<std::time::Duration>) -> Result<(), ExecError> {
        match self.native.as_mut() {
            Some(n) => n.set_watchdog(limit),
            None => Ok(()),
        }
    }

    /// Restarts the native watchdog's allowance (a frame boundary) when a guest call is running.
    /// Does nothing for the translator or with the watchdog off.
    pub fn native_watchdog_kick(&mut self) {
        if let Some(n) = self.native.as_mut() {
            n.watchdog_kick();
        }
    }

    /// `real` or `virtual`: what the guest's `rdtsc` reads in native mode (`None` for the
    /// translator, whose `rdtsc` always reads the guest clock).
    pub fn native_tsc(&self) -> Option<&'static str> {
        self.native
            .as_ref()
            .map(|n| if n.virtual_tsc() { "virtual" } else { "real" })
    }

    /// Which engine runs guest code.
    pub fn exec_mode(&self) -> ExecMode {
        if self.native.is_some() { ExecMode::Native } else { ExecMode::Jit }
    }

    /// LDT entries made for guest threads' TEBs in native mode (0 for the translator).
    pub fn native_teb_selectors(&self) -> usize {
        self.native.as_ref().map_or(0, native::NativeState::teb_selectors)
    }

    /// Guest-to-host crossings so far in native mode (0 for the translator).
    pub fn crossings(&self) -> u64 {
        self.native.as_ref().map_or(0, native::NativeState::crossings)
    }

    pub fn mem(&self) -> &GuestMemory {
        &self.mem
    }

    #[inline]
    pub fn mem_mut(&mut self) -> &mut GuestMemory {
        &mut self.mem
    }

    /// The `dll!name` of the host function whose thunk is at `eip`, if it is one.
    pub fn thunk_name(&self, eip: u32) -> Option<String> {
        if !(THUNK_BASE..THUNK_END).contains(&eip) {
            return None;
        }
        let t = self.thunks.get(((eip - THUNK_BASE) / 16) as usize)?;
        Some(format!("{}!{}", t.dll, t.name))
    }

    #[inline]
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    #[inline]
    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    /// Current x87 ST(0), as returned by float-returning functions.
    pub fn st0(&self) -> f64 {
        self.cpu.fpu.st[usize::from(self.cpu.fpu.top & 7)]
    }

    /// Maximum blocks one [`Machine::call`] may run (default 10,000,000).
    pub fn set_budget(&mut self, blocks: u64) {
        self.budget = blocks;
    }

    /// Every import called so far as `(dll, name, calls)`, in first-registration order.
    pub fn import_calls(&self) -> Vec<(String, String, u64)> {
        self.thunks
            .iter()
            .filter(|t| t.hits > 0)
            .map(|t| (t.dll.clone(), t.name.clone(), t.hits))
            .collect()
    }

    /// Every import called so far as `(dll, name, calls, time inside)`, in first-registration
    /// order. Time is inclusive (a host function that calls back into the guest counts it), and
    /// zero unless [`Machine::set_call_timing`] is on. The time is estimated from the timed
    /// calls ([`Machine::import_time_samples`]), scaled to all of them.
    pub fn import_times(&self) -> Vec<(String, String, u64, std::time::Duration)> {
        self.thunks
            .iter()
            .filter(|t| t.hits > 0)
            .map(|t| {
                let time = if t.timed == 0 {
                    std::time::Duration::ZERO
                } else {
                    t.time.mul_f64(t.hits as f64 / t.timed as f64)
                };
                (t.dll.clone(), t.name.clone(), t.hits, time)
            })
            .collect()
    }

    /// Every import called so far as `(dll, name, calls, timed calls)`: how many of the calls
    /// [`Machine::import_times`]'s estimate comes from.
    pub fn import_time_samples(&self) -> Vec<(String, String, u64, u64)> {
        self.thunks
            .iter()
            .filter(|t| t.hits > 0)
            .map(|t| (t.dll.clone(), t.name.clone(), t.hits, t.timed))
            .collect()
    }

    /// The guest blocks most recently entered, oldest first (crash diagnostics: a short history
    /// of the guest functions entered just before a fault).
    pub fn recent_blocks(&self) -> Vec<u32> {
        (0..RECENT)
            .map(|i| self.recent[(self.recent_pos + i) % RECENT])
            .filter(|&e| e != 0)
            .collect()
    }

    /// The most recent guest access violation, whether or not a guest handler took it.
    pub fn last_fault(&self) -> Option<Fault> {
        self.last_fault
    }

    /// Telemetry: (exceptions dispatched, handler calls).
    pub fn seh_stats(&self) -> (u64, u64) {
        (self.seh.dispatches, self.seh.handler_calls)
    }

    /// Time spent translating guest code so far.
    pub fn translate_time(&self) -> std::time::Duration {
        self.translate_time
    }

    /// Translation totals so far.
    pub fn stats(&self) -> MachineStats {
        MachineStats { code: CodeStats { forgotten: self.forgotten, ..self.tr.code_stats() } }
    }

    pub fn blocks_translated(&self) -> usize {
        self.cache.len()
    }

    fn thunk(&mut self, dll: &str, name: &str, f: Option<HostFn>) -> u32 {
        let key = (dll.to_ascii_lowercase(), name.to_owned());
        if let Some(&idx) = self.thunk_index.get(&key) {
            if f.is_some() {
                self.thunks[idx as usize].f = f;
            }
            return THUNK_BASE + 16 * idx;
        }
        let idx = self.thunks.len() as u32;
        assert!(THUNK_BASE + 16 * idx < THUNK_END, "too many thunks");
        assert!(
            self.native.is_none() || THUNK_BASE + 16 * idx < native::NATIVE_THUNK_END,
            "too many thunks for native mode"
        );
        self.thunks.push(Thunk {
            dll: key.0.clone(),
            name: key.1.clone(),
            f,
            hits: 0,
            time: std::time::Duration::ZERO,
            timed: 0,
        });
        self.thunk_index.insert(key, idx);
        THUNK_BASE + 16 * idx
    }

    /// Drops every translation, so guest code patched in memory runs as patched. Their host
    /// code stays in the arena (patching is rare).
    pub fn forget_translations(&mut self) {
        self.forgotten += self.cache.len() as u64;
        self.cache.clear();
        self.spans.clear();
        self.fast.fill(cpu::FastSlot::default());
    }

    /// Drops every translation made from a guest byte in `[start, start + len)` (guest code
    /// patched in that range).
    pub fn forget_translations_in(&mut self, start: u32, len: u32) {
        // Every translation made from a byte in the range goes, wherever its entry is (a
        // region can hold callees from other modules).
        let end = start.saturating_add(len);
        let spans = &mut self.spans;
        let before = self.cache.len();
        self.cache.retain(|eip, _| {
            let keep = spans
                .get(eip)
                .is_some_and(|v| v.iter().all(|&(lo, hi)| hi <= start || end <= lo));
            if !keep {
                spans.remove(eip);
            }
            keep
        });
        self.forgotten += (before - self.cache.len()) as u64;
        for s in self.fast.iter_mut() {
            if s.code != 0 && !self.cache.contains_key(&s.tag) {
                *s = cpu::FastSlot::default();
            }
        }
    }

    /// Every translation held now, in the order made: entry, the guest bytes it was made from
    /// and a hash of them. A later run can hand these to [`Machine::pretranslate`].
    pub fn translation_log(&self) -> Vec<TranslationRecord> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(self.cache.len());
        for &eip in &self.order {
            if !self.cache.contains_key(&eip) || !seen.insert(eip) {
                continue;
            }
            let Some(spans) = self.spans.get(&eip) else {
                continue;
            };
            if let Some(hash) = hash_spans(&self.mem, spans) {
                out.push(TranslationRecord {
                    entry: eip,
                    spans: spans.clone(),
                    hash,
                });
            }
        }
        out
    }

    /// Whether a translation of the block at `eip` is held.
    pub fn is_translated(&self, eip: u32) -> bool {
        self.cache.contains_key(&eip)
    }

    /// FNV-1a of the guest bytes in `spans` as they are now, ranges kept apart; `None` when a range
    /// is not mapped. The same fingerprint [`Machine::translation_log`] records, so a list built
    /// from the player's own loaded code (the shipped seed) matches a list this run saved.
    pub fn fingerprint(&self, spans: &[(u32, u32)]) -> Option<u64> {
        hash_spans(&self.mem, spans)
    }

    /// Translates the block a [`TranslationRecord`] names before the guest needs it, when
    /// the guest bytes are still the ones it was recorded from (same hash).
    pub fn pretranslate(&mut self, rec: &TranslationRecord) -> Pretranslated {
        if self.cache.contains_key(&rec.entry) {
            return Pretranslated::Present;
        }
        match hash_spans(&self.mem, &rec.spans) {
            None => return Pretranslated::Unmapped,
            Some(h) if h != rec.hash => return Pretranslated::Stale,
            Some(_) => {}
        }
        self.pretranslate_here(rec.entry)
    }

    /// Translates the block at `entry` from the bytes that are there now, before the guest needs
    /// it. Always right for those bytes (the translator reads them itself); the caller decides
    /// whether the entry is worth it (the shipped seed checks the module first).
    pub fn pretranslate_here(&mut self, eip: u32) -> Pretranslated {
        if self.cache.contains_key(&eip) {
            return Pretranslated::Present;
        }
        let t = std::time::Instant::now();
        let r = self.tr.translate(&self.mem, eip);
        self.translate_time += t.elapsed();
        match r {
            Ok(f) => {
                self.cache.insert(eip, f);
                self.order.push(eip);
                self.spans.insert(eip, self.tr.last_spans().to_vec());
                Pretranslated::Done
            }
            Err(_) => Pretranslated::Failed,
        }
    }

    /// With `RS3_EXIT_STATS=1`: block exits by kind, as `(name, count)` (all zero without it).
    pub fn exit_counts(&self) -> Vec<(&'static str, u64)> {
        cpu::EXIT_KINDS.iter().copied().zip(self.cpu.exit_counts).collect()
    }

    /// Turns the inline `_ftol` replacement on or off (see `lift::ftol_leaf`); translations made
    /// before the change are dropped.
    pub fn set_ftol_inline(&mut self, on: bool) {
        self.tr.set_ftol_inline(on);
        self.forget_translations();
    }

    /// Lifts MMX integer ops to the old `Cpu` helper (`true`, as with `RS3_MMX_LEGACY=1`) or to
    /// inline IR and pure-value helpers (`false`, the default); translations made before the
    /// change are dropped.
    pub fn set_mmx_legacy(&mut self, on: bool) {
        self.tr.set_mmx_legacy(on);
        self.forget_translations();
    }

    /// Lowers short `rep movs`/`rep stos` runs to an inline element loop (the default) or sends
    /// every run to the helper (`false`, as with `RS3_STRING_INLINE=0`); translations made
    /// before the change are dropped.
    pub fn set_string_inline(&mut self, on: bool) {
        self.tr.set_string_inline(on);
        self.forget_translations();
    }

    /// Fast registers (`RS3_FAST_REGS`, default on): with MMU checks, registers other than ESP
    /// and EBP are stored to `Cpu` only at a translation's exits and helper calls, so at a
    /// guest fault they may be stale. Translations made before the change are dropped.
    pub fn set_fast_regs(&mut self, on: bool) {
        self.tr.set_fast_regs(on);
        self.forget_translations();
    }

    /// Whether fast registers are in effect (MMU checks and `RS3_FAST_REGS` both on).
    pub fn fast_regs(&self) -> bool {
        self.tr.fast_regs()
    }

    /// Lifts SSE instructions to the old `Cpu` helper (`true`, as with `RS3_SSE_LEGACY=1`) or to
    /// inline IR and pure-value helpers (`false`, the default); translations made before the
    /// change are dropped.
    pub fn set_sse_legacy(&mut self, on: bool) {
        self.tr.set_sse_legacy(on);
        self.forget_translations();
    }

    /// Chooses the SSE arithmetic lowering's guards ([`sse::Fast`]; `RS3_SSE_FAST` starts a run
    /// with one); translations made before the change are dropped.
    pub fn set_sse_fast(&mut self, fast: SseFast) {
        self.tr.set_sse_fast(fast);
        self.forget_translations();
    }

    /// x87 compare-and-branch fusion (`RS3_X87_FUSE` starts a run with one; see [`X87Fuse`]);
    /// translations made before the change are dropped.
    pub fn set_x87_fuse(&mut self, mode: X87Fuse) {
        self.tr.set_x87_fuse(mode);
        self.forget_translations();
    }

    /// The x87 compare-and-branch fusion translations are made with.
    pub fn x87_fuse(&self) -> X87Fuse {
        self.tr.x87_fuse()
    }

    /// Test hook: plants a wrong mapping in the x87 fusion, for check mode to catch;
    /// translations made before the change are dropped.
    #[doc(hidden)]
    pub fn set_x87_fuse_plant(&mut self, on: bool) {
        self.tr.set_x87_fuse_plant(on);
        self.forget_translations();
    }

    /// x87 code specialised for the control word [`SPEC_CW`] (`RS3_X87_SPEC` starts a run with
    /// one; see [`X87Spec`]); translations made before the change are dropped.
    pub fn set_x87_spec(&mut self, mode: X87Spec) {
        self.tr.set_x87_spec(mode);
        self.forget_translations();
    }

    /// The x87 specialisation translations are made with.
    pub fn x87_spec(&self) -> X87Spec {
        self.tr.x87_spec()
    }

    /// Test hook: `fldcw` no longer ends a specialised run, for check mode to catch;
    /// translations made before the change are dropped.
    #[doc(hidden)]
    pub fn set_x87_spec_plant(&mut self, on: bool) {
        self.tr.set_x87_spec_plant(on);
        self.forget_translations();
    }

    /// The x87 specialisation's run-time record: guard exits, the addresses now translated
    /// generically, and the sampled TOP at each guard.
    pub fn x87_spec_stats(&self) -> X87SpecStats {
        X87SpecStats {
            guard_exits: self.x87_spec_guard_exits,
            exit_cws: self.x87_spec_exit_cws.iter().map(|(&c, &n)| (c, n)).collect(),
            generic_eips: self.tr.spec_generic_eips(),
            top_at_entry: self.tr.spec_top_at_entry(),
        }
    }

    /// Times every hosted call from now on (for [`Machine::import_times`]).
    pub fn set_call_timing(&mut self, on: bool) {
        self.time_calls = on;
    }

    /// Registers a Rust implementation of `dll!name` and returns its guest thunk address.
    pub fn register_host(&mut self, dll: &str, name: &str, f: HostFn) -> u32 {
        self.thunk(dll, name, Some(f))
    }

    /// Thunk address of `dll!name` if a host function is registered for it (unlike
    /// [`Machine::thunk_for`], never creates a trap).
    pub fn host_thunk(&self, dll: &str, name: &str) -> Option<u32> {
        let idx = *self
            .thunk_index
            .get(&(dll.to_ascii_lowercase(), name.to_owned()))?;
        self.thunks[idx as usize]
            .f
            .is_some()
            .then_some(THUNK_BASE + 16 * idx)
    }

    /// Every function a host module implements, as `(dll, name)`, sorted.
    pub fn host_functions(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self
            .thunks
            .iter()
            .filter(|t| t.f.is_some())
            .map(|t| (t.dll.clone(), t.name.clone()))
            .collect();
        v.sort();
        v
    }

    /// Makes imports of `dll!name` (and `GetProcAddress` for it) bind to guest code at `addr`
    /// instead of the host thunk: for functions small enough that a hosted call costs more
    /// than the work (they can then be spliced into their callers).
    pub fn set_guest_stub(&mut self, dll: &str, name: &str, addr: u32) {
        self.guest_stubs
            .insert((dll.to_ascii_lowercase(), name.to_owned()), addr);
    }

    /// The guest code imports of `dll!name` bind to, if [`Machine::set_guest_stub`] set one.
    pub fn guest_stub(&self, dll: &str, name: &str) -> Option<u32> {
        self.guest_stubs
            .get(&(dll.to_ascii_lowercase(), name.to_owned()))
            .copied()
    }

    /// Thunk for `dll!name`: the registered host function, or a trap reporting it unimplemented.
    pub fn thunk_for(&mut self, dll: &str, name: &str) -> u32 {
        self.thunk(dll, name, None)
    }

    /// Calls guest code at `addr` with 32-bit stack arguments (pushed right to left).
    /// Works for cdecl and stdcall callees: ESP and EIP are restored afterwards.
    pub fn call(&mut self, addr: u32, args: &[u32]) -> Result<u32, ExecError> {
        let (saved_esp, saved_eip) = (self.cpu.gpr[cpu::ESP], self.cpu.eip);
        let mut sp = saved_esp;
        for &a in args.iter().rev() {
            sp = sp.wrapping_sub(4);
            self.mem.write_u32(sp, a)?;
        }
        sp = sp.wrapping_sub(4);
        self.mem.write_u32(sp, SENTINEL_RET)?;
        self.cpu.gpr[cpu::ESP] = sp;
        self.cpu.eip = addr;
        let bound = (self.cpu.fs_base, self.seh_chain_head());
        self.call_bounds.push(bound);
        let r = self.run();
        self.call_bounds.pop();
        // Dispatches started inside this call are dead once its stack is gone.
        self.seh_prune(saved_esp);
        self.cpu.gpr[cpu::ESP] = saved_esp;
        self.cpu.eip = saved_eip;
        r.map(|()| self.cpu.gpr[cpu::EAX])
    }

    /// Calls a C++ member function (`thiscall`: `this` in ECX, arguments on the stack).
    pub fn call_this(&mut self, addr: u32, this: u32, args: &[u32]) -> Result<u32, ExecError> {
        let saved_ecx = self.cpu.gpr[1];
        self.cpu.gpr[1] = this;
        let r = self.call(addr, args);
        self.cpu.gpr[1] = saved_ecx;
        r
    }

    /// [`Machine::run_blocks`], recording an instruction-fetch fault (a jump or call to unmapped
    /// code, which no access violation reports) as the last fault with the registers at the
    /// jump: ESP then points at the return address.
    fn run(&mut self) -> Result<(), ExecError> {
        let r = self.run_blocks();
        if let Err(ExecError::PageFault { eip, addr, write }) = r
            && self.last_fault.is_none_or(|f| (f.eip, f.addr) != (eip, addr))
        {
            self.last_fault = Some(Fault { eip, addr, write, gpr: self.cpu.gpr });
        }
        r
    }

    fn run_blocks(&mut self) -> Result<(), ExecError> {
        if self.native.is_some() {
            return self.run_native();
        }
        let mut left = self.budget;
        loop {
            if self.active == 0
                && let Some(on) = self.pending_chain.take()
            {
                self.apply_chain(on);
            }
            let eip = self.cpu.eip;
            if eip == SENTINEL_RET {
                if self
                    .call_bounds
                    .last()
                    .is_some_and(|b| b.0 != self.cpu.fs_base)
                {
                    return Err(ExecError::Host(
                        "a guest call returned on a different guest thread".into(),
                    ));
                }
                return Ok(());
            }
            if (THUNK_BASE..THUNK_END).contains(&eip) {
                self.run_thunk(eip)?;
                continue;
            }
            if left == 0 {
                return Err(ExecError::BudgetExceeded);
            }
            left -= 1;
            self.blocks_run += 1;
            self.recent[self.recent_pos] = eip;
            self.recent_pos = (self.recent_pos + 1) % RECENT;
            let f = self.block_for(eip)?;
            // The native dispatch loop runs the next blocks straight from the table while the
            // allowance lasts; those count against the budget like ones dispatched here.
            let allowance = left.min(CHAIN_HOPS) as u32;
            self.cpu.chain_left = allowance;
            self.cpu.fast_table = self.fast.as_ptr();
            self.enters += 1;
            let next = self.enter_translated(f)?;
            let hops = u64::from(allowance - self.cpu.chain_left);
            left -= hops;
            self.blocks_run += hops;
            match next {
                lift::EXIT_FAULT => {
                    // The faulting block had not written back all the x87 state.
                    cpu::X87Fixup::unpack(std::mem::take(&mut self.cpu.fault_fixup))
                        .apply(&mut self.cpu.fpu);
                    let (eip, addr, write) =
                        (self.cpu.eip, self.cpu.fault_addr, self.cpu.fault_write != 0);
                    self.last_fault = Some(Fault { eip, addr, write, gpr: self.cpu.gpr });
                    self.count_access_fault();
                    if self.seh_chain_head() == seh::CHAIN_END {
                        return Err(ExecError::PageFault { eip, addr, write });
                    }
                    let esp = self.cpu.gpr[cpu::ESP];
                    let params = [u32::from(write), addr];
                    self.raise(seh::EXCEPTION_ACCESS_VIOLATION, 0, eip, &params, eip, esp)?;
                    self.mark_access_dispatch();
                }
                lift::EXIT_DIVIDE => {
                    let eip = self.cpu.eip;
                    if self.seh_chain_head() == seh::CHAIN_END {
                        return Err(ExecError::Host(format!("divide error at 0x{eip:08x}")));
                    }
                    let esp = self.cpu.gpr[cpu::ESP];
                    self.raise(seh::EXCEPTION_INT_DIVIDE_BY_ZERO, 0, eip, &[], eip, esp)?;
                }
                lift::EXIT_ILLEGAL => {
                    let eip = self.cpu.eip;
                    let name = self.tr.illegal_name(eip).unwrap_or("?").to_owned();
                    if self.seh_chain_head() == seh::CHAIN_END {
                        return Err(ExecError::Unsupported {
                            eip,
                            mnemonic: name,
                        });
                    }
                    // The guest may handle it (a CPU-feature probe), but say what happened.
                    eprintln!(
                        "[x86-jit] {name} at 0x{eip:08x}: raising STATUS_ILLEGAL_INSTRUCTION"
                    );
                    let esp = self.cpu.gpr[cpu::ESP];
                    self.raise(seh::EXCEPTION_ILLEGAL_INSTRUCTION, 0, eip, &[], eip, esp)?;
                }
                lift::EXIT_REDO => {
                    // The block at the instruction must be built again, with its helper call.
                    let eip = self.cpu.eip;
                    self.x87_redos += 1;
                    // Already marked: the block there has the helper call (this exit came from
                    // another block that still has the inline form).
                    if self.tr.force_slow(eip) {
                        if self.cache.remove(&eip).is_some() {
                            self.forgotten += 1;
                        }
                        self.spans.remove(&eip);
                        let slot = fast_slot(eip);
                        if self.fast[slot].tag == eip {
                            self.fast[slot] = cpu::FastSlot::default();
                        }
                    }
                }
                lift::EXIT_HOST_ERROR => match self.pending.take() {
                    Some(HostPending::Err(e)) => return Err(e),
                    Some(HostPending::Panic(p)) => std::panic::resume_unwind(p),
                    None => return Err(ExecError::Host("host call left no error".into())),
                },
                lift::EXIT_FUSE_MISMATCH => {
                    lift::count_x87_fuse_mismatch();
                    return Err(ExecError::Host(format!(
                        "x87 fuse mismatch: the fused compare-and-branch at 0x{:08x} disagrees with the status word",
                        self.cpu.eip
                    )));
                }
                lift::EXIT_SPEC => {
                    // A guard found another control word: that address runs its generic
                    // translation from now on.
                    let eip = self.cpu.eip;
                    self.x87_spec_guard_exits += 1;
                    *self.x87_spec_exit_cws.entry(self.cpu.fpu.cw).or_default() += 1;
                    if spec_log() {
                        eprintln!(
                            "[x87-spec] guard exit at 0x{eip:08x}: cw {:#06x}, top {}, blocks run {}",
                            self.cpu.fpu.cw, self.cpu.fpu.top, self.blocks_run
                        );
                    }
                    // Every translation holding `eip` goes too (the one entered there, and a region
                    // with it as an inner block, whose guard there would leave on every entry):
                    // translated again, `eip` lifts generically and is not guarded.
                    if self.tr.force_generic(eip) {
                        self.forget_translations_in(eip, 1);
                    }
                }
                lift::EXIT_SPEC_MISMATCH => {
                    lift::count_x87_spec_mismatch();
                    return Err(ExecError::Host(format!(
                        "x87 spec mismatch: the instruction at 0x{:08x} was specialised for control \
                         word {SPEC_CW:#06x} but ran under {:#06x}",
                        self.cpu.eip, self.cpu.fpu.cw
                    )));
                }
                lift::EXIT_HELPER => {
                    return Err(ExecError::Host(format!(
                        "unsupported x87/SSE operation (or an unmasked SSE exception) at 0x{:08x}",
                        self.cpu.eip
                    )));
                }
                n => {
                    if !(THUNK_BASE..THUNK_END).contains(&n) && n != SENTINEL_RET {
                        self.guest_exits += 1;
                    }
                    self.cpu.eip = n;
                }
            }
        }
    }

    /// The code of the translated block at `eip` (translated now if needed), also put in the
    /// block table.
    fn block_for(&mut self, eip: u32) -> Result<usize, ExecError> {
        let slot = fast_slot(eip);
        let s = self.fast[slot];
        if s.code != 0 && s.tag == eip {
            return Ok(s.code);
        }
        let f = match self.cache.get(&eip) {
            Some(&f) => f,
            None => {
                let t = std::time::Instant::now();
                let f = self.tr.translate(&self.mem, eip);
                self.translate_time += t.elapsed();
                let f = f?;
                self.cache.insert(eip, f);
                self.order.push(eip);
                self.spans.insert(eip, self.tr.last_spans().to_vec());
                f
            }
        };
        self.fast[slot] = cpu::FastSlot {
            tag: eip,
            _pad: 0,
            code: f as usize,
        };
        Ok(f as usize)
    }

    /// Turns call/return chaining on or off (`RS3_CHAIN`, on unless `0`); translations made
    /// before the change are dropped. Chaining blocks have their own calling convention, so
    /// blocks of both kinds must never run in one entry: called while translated code runs (from
    /// a hosted function), the change waits until none does, before the next block.
    pub fn set_chain(&mut self, on: bool) {
        if self.active > 0 {
            self.pending_chain = Some(on);
        } else {
            self.pending_chain = None;
            self.apply_chain(on);
        }
    }

    fn apply_chain(&mut self, on: bool) {
        self.tr.set_chain(on);
        self.forget_translations();
    }

    /// The call/return chaining blocks are translated with now: `"off"` (`RS3_CHAIN=0`),
    /// `"flat"` (the default) or `"nest"` (`RS3_CHAIN=nest`). A change waiting for translated
    /// code to stop ([`Machine::set_chain`]) shows once it applies.
    pub fn chain_mode(&self) -> &'static str {
        self.tr.chain_mode()
    }

    /// With chaining, whether guest calls run as host calls from their call sites
    /// (`RS3_CHAIN=nest`; by default calls and returns chain like jumps); translations made
    /// before the change are dropped. Safe at any time: both kinds of block share a calling
    /// convention and mix freely.
    pub fn set_call_nesting(&mut self, on: bool) {
        self.tr.set_nest(on);
        self.forget_translations();
    }

    /// Counts block exits by kind from now on, as `RS3_EXIT_STATS=1` does
    /// ([`Machine::exit_counts`]); translations made before the change are dropped.
    pub fn set_exit_stats(&mut self, on: bool) {
        self.tr.set_exit_stats(on);
        self.forget_translations();
    }

    /// The most guest calls that run as host calls at once (`RS3_CALL_DEPTH`, default 64);
    /// translations made before the change are dropped.
    pub fn set_call_depth_limit(&mut self, n: u32) {
        self.tr.set_call_depth(n);
        self.forget_translations();
    }

    /// Runs translated code from `f` until it leaves for the dispatcher. With hardware memory
    /// checks, a guest access that faulted comes back as `EXIT_FAULT` with the faulting guest
    /// instruction, address and direction in `cpu`, as a software check leaves them.
    fn enter_translated(&mut self, f: usize) -> Result<u32, ExecError> {
        // The host calls running now stay counted (an entry from a hosted function nests in
        // them); a hardware fault unwinds past the call sites that would count back down.
        let depth = self.cpu.call_depth;
        self.active += 1;
        let r = self.enter_translated_at(f);
        self.active -= 1;
        self.cpu.call_depth = depth;
        r
    }

    fn enter_translated_at(&mut self, f: usize) -> Result<u32, ExecError> {
        // The inline SSE forms run on the host's MXCSR: it is at the running state (0x1F80) on
        // every entry, whatever a hosted call (a driver, a library) left it at.
        #[cfg(target_arch = "x86_64")]
        sse::pin_host_mxcsr();
        // For hosted calls from the dispatch loop (`rs3_host_call`).
        self.cpu.machine = std::ptr::from_mut(self) as usize;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if self.tr.hw_checks() {
            let base = self.mem.base() as usize;
            let mut jb =
                hwfault::JmpBuf::new((base, base + guest_mem::RESERVATION), self.tr.arena_range());
            // SAFETY: as the direct call below; `jb` outlives the call.
            let next = unsafe { hwfault::run(&raw mut jb, self.tr.enter(), &mut *self.cpu, f) };
            if next != lift::EXIT_HWFAULT {
                return Ok(next);
            }
            let Some((eip, fixup)) = self.tr.trap_site(jb.pc) else {
                return Err(ExecError::Host(format!(
                    "hardware fault at host 0x{:x} is not a guest access",
                    jb.pc
                )));
            };
            self.cpu.eip = eip;
            self.cpu.fault_fixup = fixup.pack();
            self.cpu.fault_addr = (jb.addr - base) as u32;
            self.cpu.fault_write = u32::from(jb.write);
            return Ok(lift::EXIT_FAULT);
        }
        // SAFETY: `f` was produced by the translator for this Cpu layout; `cpu` is boxed and
        // its mem_base/page_map/fast_table point into `self`, which outlives the call.
        Ok(unsafe { (self.tr.enter())(&mut *self.cpu, f) })
    }

    /// Whether guest memory accesses are checked by the host MMU (default on Linux x86-64;
    /// `RS3_HWCHECK=0` selects the software page-bitmap checks).
    pub fn hw_checks(&self) -> bool {
        self.tr.hw_checks()
    }

    fn run_thunk(&mut self, eip: u32) -> Result<(), ExecError> {
        if let Some(hook) = self.slice_hook {
            self.slice_count += 1;
            if self.slice_count >= SLICE_EVERY && self.call_bounds.len() <= 1 {
                self.slice_count = 0;
                if hook(self) {
                    return Ok(());
                }
            }
        }
        let idx = ((eip - THUNK_BASE) / 16) as usize;
        let thunk = self.thunks.get_mut(idx).ok_or_else(|| {
            ExecError::Host(format!("jump into thunk area at 0x{eip:08x}"))
        })?;
        thunk.hits += 1;
        let Some(f) = thunk.f else {
            return Err(ExecError::UnimplementedImport {
                dll: thunk.dll.clone(),
                name: thunk.name.clone(),
            });
        };
        let how = if self.time_calls && thunk.hits % TIME_EVERY == 1 {
            let t = std::time::Instant::now();
            let how = f(self);
            let thunk = &mut self.thunks[idx];
            thunk.time += t.elapsed();
            thunk.timed += 1;
            how
        } else {
            f(self)
        };
        let how = how?;
        if how == HostRet::Jump {
            return Ok(());
        }
        let sp = self.cpu.gpr[cpu::ESP];
        let ret = self.mem.read_u32(sp)?;
        let pop = match how {
            HostRet::Ret => 4,
            HostRet::RetN(n) => 4 + n,
            HostRet::Jump => unreachable!("handled above"),
        };
        self.cpu.gpr[cpu::ESP] = sp.wrapping_add(pop);
        self.cpu.eip = ret;
        Ok(())
    }
}
