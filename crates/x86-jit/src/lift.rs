//! Decodes a guest basic block and lifts it to a Cranelift function
//! `extern "C" fn(cpu: *mut Cpu) -> u32` that returns the next guest EIP (or an exit code).

use cranelift_codegen::Context;
use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I8, I16, I32, I64};
use cranelift_codegen::ir::{
    AbiParam, InstBuilder, MemFlagsData, Signature, SourceLoc, Type, Value,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use guest_mem::GuestMemory;
use iced_x86::{
    ConditionCode, Decoder, DecoderOptions, FlowControl, Instruction, MemorySize, Mnemonic, OpKind,
    Register,
};

use crate::ExecError;
use crate::alu::{self, md, op, st};
use crate::cpu::{EAX, EBP, EDI, EDX, ESI, ESP, flag, off};

/// Translated block entry point.
/// A translated block's code: `extern "C" fn(*mut Cpu) -> u32` returning the next guest EIP
/// (or an exit code). Rust runs blocks through [`Translator::enter`].
pub type BlockFn = *const u8;

/// The native dispatch loop: `(cpu, first block) -> next EIP or exit code`. It runs the
/// block, then, while `cpu.chain_left` lasts, the next one straight from the dispatcher's
/// table; it returns on a miss, an exit code or an exhausted allowance.
pub type EnterFn = unsafe extern "C" fn(*mut crate::cpu::Cpu, usize) -> u32;

/// Most guest instructions in one region translation (`RS3_REGION_INSNS` overrides).
fn region_insns() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("RS3_REGION_INSNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(512)
    })
}

/// The dispatcher's block-table slot mask (`Machine`'s `FAST_SLOTS - 1`).
pub(crate) const FAST_MASK: u32 = (1 << 16) - 1;

/// Block exit: page fault (`cpu.eip` = faulting instruction, `fault_addr`/`fault_write` set).
pub const EXIT_FAULT: u32 = 0xFFFF_FFFE;
/// Block exit: divide error (`cpu.eip` = the DIV/IDIV instruction).
pub const EXIT_DIVIDE: u32 = 0xFFFF_FFFC;
/// Block exit: an x87/helper reported an unsupported operation (`cpu.eip` set).
pub const EXIT_HELPER: u32 = 0xFFFF_FFFA;
/// Block exit: an x87 instruction whose inline form did not apply (a rounding mode or an operand
/// the inline arithmetic is not exact for): `cpu.eip` = that instruction. The dispatcher has it
/// translated for the exact helper ([`Translator::force_slow`]) and goes on from there.
pub const EXIT_REDO: u32 = 0xFFFF_FFF2;
/// Block exit: an instruction the translator cannot run (`cpu.eip` = it). Raised to the guest
/// as `STATUS_ILLEGAL_INSTRUCTION`, as hardware raises #UD.
pub const EXIT_ILLEGAL: u32 = 0xFFFF_FFF8;
/// Not returned by blocks: the hardware-check trampoline's return after a guest access faulted
/// in hardware (the dispatcher finds the guest instruction from the host one).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // hardware checks are for Linux
pub const EXIT_HWFAULT: u32 = 0xFFFF_FFF6;
/// Not returned by blocks: a hosted call run from the dispatch loop failed or panicked; the
/// error (or panic) waits in the `Machine` for `run` to return (or resume).
pub const EXIT_HOST_ERROR: u32 = 0xFFFF_FFF4;
/// Block exit (`RS3_X87_FUSE=check`): a fused x87 compare-and-branch chose another way than the
/// status word does (`cpu.eip` = the jcc). The dispatcher counts it and stops with an error.
pub const EXIT_FUSE_MISMATCH: u32 = 0xFFFF_FFEE;

/// x87 compare-and-branch fusion (`RS3_X87_FUSE`): an `fcom`-family compare, `fnstsw ax`, then
/// `test ah, imm` (condition bits only) or `sahf`, then a `jcc`, all in one block. The jcc
/// branches on a float compare of the compare's operands; the four instructions are still
/// lifted as before (status word stored, AX written, EFLAGS as the tail leaves them), so all
/// state is as unfused and only the branch's dependency chain is shorter.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum X87Fuse {
    /// Not fused (`0`, the default).
    #[default]
    Off,
    /// Fused (`1`).
    On,
    /// Fused, and the unfused condition computed too: a difference leaves the block with
    /// [`EXIT_FUSE_MISMATCH`] (`check`).
    Check,
}

impl X87Fuse {
    /// `RS3_X87_FUSE`: `1` is `On`, `check` is `Check`, unset or anything else `Off`.
    pub fn from_env() -> X87Fuse {
        match std::env::var("RS3_X87_FUSE").as_deref() {
            Ok("1") => X87Fuse::On,
            Ok("check") => X87Fuse::Check,
            _ => X87Fuse::Off,
        }
    }

    /// `"off"`, `"on"` or `"check"`.
    pub fn name(self) -> &'static str {
        match self {
            X87Fuse::Off => "off",
            X87Fuse::On => "on",
            X87Fuse::Check => "check",
        }
    }
}

/// Fused compares whose branch differed from the status word's ([`X87Fuse::Check`]).
static X87_FUSE_MISMATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Fused x87 compares that took another branch than the status word in check mode, so far.
pub fn x87_fuse_mismatches() -> u64 {
    X87_FUSE_MISMATCHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Counts one [`EXIT_FUSE_MISMATCH`].
pub(crate) fn count_x87_fuse_mismatch() {
    X87_FUSE_MISMATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The control word x87 code is specialised for ([`X87Spec`]): 53-bit precision, round to
/// nearest, every exception masked (the Windows default).
pub const SPEC_CW: u16 = 0x027F;
/// The control-word bits that make it [`SPEC_CW`]: precision and rounding control and the six
/// exception masks. The rest change nothing an instruction does (reserved bits 6 and 7: MSVC's
/// `_controlfp` leaves bit 6 clear, so the game runs with 0x023F, and bit 7 was the 8087's
/// interrupt-enable mask; the infinity control bit 12, ignored since the 387; reserved bits
/// 13-15), so the guard ignores them.
pub const SPEC_CW_MASK: u16 = 0x0F3F;

/// Whether control word `cw` is [`SPEC_CW`] in every bit that matters ([`SPEC_CW_MASK`]).
pub fn is_spec_cw(cw: u16) -> bool {
    cw & SPEC_CW_MASK == SPEC_CW & SPEC_CW_MASK
}
/// Block exit ([`X87Spec`]): a specialised translation was entered (or one of its region blocks
/// reached) with another control word than [`SPEC_CW`] (`cpu.eip` = that address; nothing of it
/// ran). The dispatcher has that address translated generically from now on
/// ([`Translator::force_generic`]) and goes on there.
pub const EXIT_SPEC: u32 = 0xFFFF_FFEC;
/// Block exit (`RS3_X87_SPEC=check`): a specialised x87 instruction ran under another control
/// word than [`SPEC_CW`] (`cpu.eip` = it). The dispatcher counts it and stops with an error.
pub const EXIT_SPEC_MISMATCH: u32 = 0xFFFF_FFEA;

/// x87 code specialised for the control word [`SPEC_CW`] (`RS3_X87_SPEC`). A translation with
/// arithmetic, `fsqrt`, `fst m32`, `fist(p)` or `frndint` compares the control word with
/// [`SPEC_CW`] where it is entered (or, in a region that can change it, at each such block's
/// top) and leaves with [`EXIT_SPEC`] when it differs. Past the guard, until an instruction that
/// may change the control word (`fldcw`, `fninit`, `fnsave`, `fnstenv`, `frstor`, `fldenv`),
/// those instructions are lifted without their rounding- and precision-control conditions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum X87Spec {
    /// Not specialised (`0`).
    Off,
    /// Specialised (`cw`, the default since the bench verdict).
    #[default]
    Cw,
    /// Specialised, and every specialised instruction checks the control word too: another
    /// one leaves the block with [`EXIT_SPEC_MISMATCH`] (`check`).
    Check,
}

impl X87Spec {
    /// `RS3_X87_SPEC` ([`X87Spec::parse`]); an unrecognised value warns once and gives the
    /// default, `Cw`.
    pub fn from_env() -> X87Spec {
        let v = std::env::var("RS3_X87_SPEC").ok();
        X87Spec::parse(v.as_deref()).unwrap_or_else(|| {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                eprintln!(
                    "[x86-jit] RS3_X87_SPEC={:?} is not 0/off/false/no, cw/1/on/true/yes or \
                     check: using cw",
                    v.as_deref().unwrap_or_default()
                );
            });
            X87Spec::Cw
        })
    }

    /// A value of `RS3_X87_SPEC` (any case): unset, `cw`, `1`, `on`, `true` or `yes` is `Cw`;
    /// `0`, `off`, `false` or `no` is `Off`; `check` is `Check`; anything else `None`.
    pub fn parse(v: Option<&str>) -> Option<X87Spec> {
        let Some(v) = v else {
            return Some(X87Spec::Cw);
        };
        match v.to_ascii_lowercase().as_str() {
            "cw" | "1" | "on" | "true" | "yes" => Some(X87Spec::Cw),
            "0" | "off" | "false" | "no" => Some(X87Spec::Off),
            "check" => Some(X87Spec::Check),
            _ => None,
        }
    }

    /// `"off"`, `"cw"` or `"check"`.
    pub fn name(self) -> &'static str {
        match self {
            X87Spec::Off => "off",
            X87Spec::Cw => "cw",
            X87Spec::Check => "check",
        }
    }
}

/// Specialised instructions that ran under another control word in check mode.
static X87_SPEC_MISMATCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Specialised x87 instructions that ran under another control word than [`SPEC_CW`] in check
/// mode, so far.
pub fn x87_spec_mismatches() -> u64 {
    X87_SPEC_MISMATCHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Counts one [`EXIT_SPEC_MISMATCH`].
pub(crate) fn count_x87_spec_mismatch() {
    X87_SPEC_MISMATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Guard passes, counted by translated code (a plain load and store, so threads may lose a
/// count): every 64th samples TOP into the guard's histogram ([`Translator::spec_top_at_entry`]).
static SPEC_TICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Most guest calls running as host calls from their call sites at once (`RS3_CHAIN=nest`;
/// `RS3_CALL_DEPTH` overrides). Past it, calls chain like jumps: the host stack stays bounded
/// whatever the guest's recursion, and the returns come back through the frames that wait for
/// other addresses (each passes the address on), as with any return elsewhere.
pub(crate) const CALL_DEPTH: u32 = 64;

/// Whether block exits chain straight to the next block (`RS3_CHAIN=0`: every exit goes back to
/// the dispatch loop, as before).
fn chain_default() -> bool {
    std::env::var("RS3_CHAIN").as_deref() != Ok("0")
}

/// With chaining, whether guest calls run as host calls from their call sites, so that
/// returns come back to them (`RS3_CHAIN=nest`). Off by default: calls and returns then chain
/// like jumps (a return through the block table), which measured faster on the Embassy frame.
fn nest_default() -> bool {
    std::env::var("RS3_CHAIN").as_deref() == Ok("nest")
}

fn call_depth_default() -> u32 {
    std::env::var("RS3_CALL_DEPTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(CALL_DEPTH)
}

const MAX_BLOCK_INSNS: usize = 128;
/// Address space reserved for translated code (committed on demand).
const JIT_ARENA: usize = 1 << 30;
const FETCH: u32 = 2048;

/// What translation has produced so far: host code bytes (the length Cranelift reports for each
/// compiled block, `CompiledCode::code_buffer`), the guest instructions they came from, and the
/// blocks. `host_bytes / guest_insns` is the code expansion.
///
/// The totals are cumulative over every translation, not a measure of live code: they include
/// blocks translated again after `forget_translations` / `forget_translations_in` and blocks
/// seeded by pretranslation, and a region block counts the leaf copies spliced into it again.
/// `forgotten` is the number of translations dropped so far, so a gate can tell re-translation
/// from new code (`blocks - forgotten` is the cache's size). Chain stubs, the enter loop and the
/// shared exits are not blocks and are excluded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeStats {
    pub host_bytes: u64,
    pub guest_insns: u64,
    pub blocks: u64,
    pub forgotten: u64,
    /// x87 compare-and-branch sites fused ([`X87Fuse`]) in the translations made so far.
    pub x87_fused: u64,
    /// x87 instructions lifted specialised for [`SPEC_CW`] ([`X87Spec`]) so far.
    pub x87_spec_sites: u64,
    /// Control-word guards emitted ([`X87Spec`]) so far.
    pub x87_spec_guards: u64,
}

pub struct Translator {
    isa: OwnedTargetIsa,
    /// `isa` with the `preserve_frame_pointers` flag, for chaining blocks and stubs: Cranelift's
    /// x64 `return_call` refuses to build without it. `RS3_CHAIN=0` blocks keep `isa`, so they
    /// compile exactly as before chaining existed.
    isa_chain: OwnedTargetIsa,
    ctx: Context,
    fctx: FunctionBuilderContext,
    arena: CodeArena,
    /// Instructions the lifter refused, by address, named (for the error and the log).
    illegal: std::collections::HashMap<u32, String>,
    /// The guest bytes the last translation was made from, as `[start, end)` ranges (a region
    /// can hold callees far from its entry, in other modules).
    spans: Vec<(u32, u32)>,
    /// With `RS3_PERF_MAP=1`: `/tmp/perf-<pid>.map`, one line per translated block (host
    /// address, size, `g<guest eip>`), so host profilers (perf, samply) can name JIT code.
    perf_map: Option<std::io::BufWriter<std::fs::File>>,
    /// Totals over every block translated (one add per translation, not per run).
    code: CodeStats,
    /// The native dispatch loop into blocks of the platform's calling convention, and into
    /// `tail`-convention blocks (chaining: their exits tail-call the next block).
    enter: Option<EnterFn>,
    enter_tail: Option<EnterFn>,
    /// Calls and returns without the dispatch loop ([`chain_default`]).
    chain: bool,
    /// With `chain`, calls run as host calls ([`nest_default`]).
    nest: bool,
    /// Blocks count their exits by kind ([`exit_stats`]).
    exit_stats: bool,
    /// [`CALL_DEPTH`] for the blocks translated from now on.
    call_depth: u32,
    /// [`host_inline`], read when the translator is made.
    host_inline: bool,
    /// [`Translator::build_stub`]'s two stubs.
    stubs: (usize, usize),
    /// Guest memory checks by the host MMU (Linux x86-64 with 4 KiB host pages, unless
    /// `RS3_HWCHECK=0`):
    /// guest accesses are unchecked and their faults are recovered by `hwfault`.
    hw: bool,
    /// With `hw`: every guest access's host instruction address and guest instruction, in
    /// address order (the arena only grows).
    trap_sites: Vec<(usize, u32, crate::cpu::X87Fixup)>,
    /// x87 instructions (by address) whose inline form was left for [`EXIT_REDO`]: translated
    /// with the helper call from now on.
    slow_sites: std::collections::HashSet<u32>,
    /// Calls to the CRT's `_ftol` become an inline truncation ([`ftol_leaf`]).
    ftol_inline: bool,
    /// The copies of `_ftol` whose calls are replaced ([`crate::ftol`]).
    ftol_at: std::collections::HashSet<u32>,
    /// MMX integer ops go through the old `Cpu` helper (`RS3_MMX_LEGACY=1`; see `mmx`).
    mmx_legacy: bool,
    /// SSE instructions go through the old `Cpu` helper (`RS3_SSE_LEGACY=1`; see `sse`).
    sse_legacy: bool,
    /// Short `rep movs`/`rep stos` runs are lowered inline (`RS3_STRING_INLINE=0` turns it off).
    string_inline: bool,
    /// With `hw`: guest registers other than ESP and EBP are stored to `Cpu` only at exits and
    /// helper calls, not on every write (`RS3_FAST_REGS=0` turns it off; [`Lifter::fast_regs`]).
    fast_regs: bool,
    /// Guard-light SSE arithmetic ([`crate::sse::Fast`]; `RS3_SSE_FAST`).
    sse_fast: crate::sse::Fast,
    /// x87 compare-and-branch fusion ([`X87Fuse`]; `RS3_X87_FUSE`).
    x87_fuse: X87Fuse,
    /// Test hook: the fusion's mapping drops C0 from AH for `test ah` tails, so check mode
    /// has a mismatch to find ([`Translator::set_x87_fuse_plant`]).
    x87_fuse_plant: bool,
    /// x87 specialisation for [`SPEC_CW`] ([`X87Spec`]; `RS3_X87_SPEC`).
    x87_spec: X87Spec,
    /// Test hook: `fldcw` does not end a specialised run ([`Translator::set_x87_spec_plant`]).
    x87_spec_plant: bool,
    /// Addresses translated without specialisation (a guard there left with [`EXIT_SPEC`]).
    spec_off: std::collections::HashSet<u32>,
    /// Sampled TOP at each guard's address ([`SPEC_TICK`]), counted by the translated code.
    spec_top: std::collections::HashMap<u32, Box<[std::sync::atomic::AtomicU64; 8]>>,
}

/// Executable memory for translated blocks: one reservation, bump-allocated.
/// Blocks are position-independent (no relocations), so their bytes are copied in as-is.
struct CodeArena {
    base: *mut u8,
    size: usize,
    used: usize,
    /// Bytes committed so far (Windows commits as the arena fills; Unix maps it all).
    committed: usize,
}

/// The JIT arena commits in steps of this many bytes.
const ARENA_COMMIT: usize = 1 << 20;

impl CodeArena {
    fn new(size: usize) -> Result<Self, ExecError> {
        let base = guest_mem::vm::reserve_exec(size)
            .map_err(|e| ExecError::Host(format!("JIT arena: {e}")))?;
        Ok(Self {
            base,
            size,
            used: 0,
            committed: 0,
        })
    }

    fn install(&mut self, code: &[u8]) -> Result<*const u8, ExecError> {
        let at = self.used.next_multiple_of(16);
        if at + code.len() > self.size {
            return Err(ExecError::Host("JIT arena exhausted".into()));
        }
        if at + code.len() > self.committed {
            let upto = (at + code.len()).next_multiple_of(ARENA_COMMIT).min(self.size);
            // SAFETY: [committed, upto) lies inside the arena's reservation.
            unsafe {
                guest_mem::vm::commit_exec(self.base.add(self.committed), upto - self.committed)
            }
            .map_err(|e| ExecError::Host(format!("JIT arena: {e}")))?;
            self.committed = upto;
        }
        // SAFETY: [at, at+len) lies inside the mapping and is not yet handed out.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), self.base.add(at), code.len()) };
        self.used = at + code.len();
        // SAFETY: as above.
        Ok(unsafe { self.base.add(at) })
    }
}

impl Drop for CodeArena {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly our reservation. Block pointers die with the Translator.
        unsafe { guest_mem::vm::release(self.base, self.size) };
    }
}

impl Translator {
    pub fn new() -> Result<Self, ExecError> {
        let mut flags = settings::builder();
        flags
            .set("opt_level", "speed")
            .map_err(|e| ExecError::Host(e.to_string()))?;
        // The IR verifier checks every block we build: on in debug builds (the tests catch
        // lifter bugs there), off in release, where it was ~2% of a profiled run.
        flags
            .set(
                "enable_verifier",
                if cfg!(debug_assertions) { "true" } else { "false" },
            )
            .map_err(|e| ExecError::Host(e.to_string()))?;
        let isa: OwnedTargetIsa = cranelift_native::builder()
            .map_err(|e| ExecError::Host(e.to_string()))?
            .finish(settings::Flags::new(flags.clone()))
            .map_err(|e| ExecError::Host(e.to_string()))?;
        // Cranelift's x64 tail calls require `preserve_frame_pointers` (it panics at emission
        // without it), even though its blocks already set up a frame pointer.
        flags
            .set("preserve_frame_pointers", "true")
            .map_err(|e| ExecError::Host(e.to_string()))?;
        let isa_chain: OwnedTargetIsa = cranelift_native::builder()
            .map_err(|e| ExecError::Host(e.to_string()))?
            .finish(settings::Flags::new(flags))
            .map_err(|e| ExecError::Host(e.to_string()))?;
        Ok(Self {
            isa,
            isa_chain,
            ctx: Context::new(),
            fctx: FunctionBuilderContext::new(),
            arena: CodeArena::new(JIT_ARENA)?,
            illegal: std::collections::HashMap::new(),
            spans: Vec::new(),
            code: CodeStats::default(),
            perf_map: (std::env::var("RS3_PERF_MAP").as_deref() == Ok("1"))
                .then(|| {
                    let path = format!("/tmp/perf-{}.map", std::process::id());
                    std::fs::File::create(path)
                        .ok()
                        .map(std::io::BufWriter::new)
                })
                .flatten(),
            enter: None,
            enter_tail: None,
            chain: chain_default(),
            nest: nest_default(),
            exit_stats: exit_stats(),
            call_depth: call_depth_default(),
            host_inline: host_inline(),
            stubs: (0, 0),
            hw: cfg!(all(target_os = "linux", target_arch = "x86_64"))
                && guest_mem::host_page_size() == 0x1000
                && std::env::var("RS3_HWCHECK").as_deref() != Ok("0"),
            trap_sites: Vec::new(),
            slow_sites: std::collections::HashSet::new(),
            ftol_inline: std::env::var("RS3_FTOL").as_deref() != Ok("0"),
            ftol_at: std::collections::HashSet::new(),
            mmx_legacy: std::env::var("RS3_MMX_LEGACY").as_deref() == Ok("1"),
            sse_legacy: std::env::var("RS3_SSE_LEGACY").as_deref() == Ok("1"),
            string_inline: std::env::var("RS3_STRING_INLINE").as_deref() != Ok("0"),
            fast_regs: std::env::var("RS3_FAST_REGS").as_deref() != Ok("0"),
            sse_fast: crate::sse::Fast::from_env(),
            x87_fuse: X87Fuse::from_env(),
            x87_fuse_plant: false,
            x87_spec: X87Spec::from_env(),
            x87_spec_plant: false,
            spec_off: std::collections::HashSet::new(),
            spec_top: std::collections::HashMap::new(),
        })
        .and_then(|mut t| {
            let cc = t.isa.default_call_conv();
            t.enter = Some(t.build_enter(cc)?);
            t.enter_tail = Some(t.build_enter(CallConv::Tail)?);
            t.stubs = (t.build_stub(false)?, t.build_stub(true)?);
            Ok(t)
        })
    }

    /// Whether calls to the CRT's `_ftol` are replaced by an inline truncation (on by default;
    /// `RS3_FTOL=0` starts a run with it off). Translations made before the change are dropped by
    /// the caller ([`crate::Machine::set_ftol_inline`]).
    pub fn set_ftol_inline(&mut self, on: bool) {
        self.ftol_inline = on;
    }

    /// Names `at` as a copy of the CRT's `_ftol` ([`crate::ftol`]).
    pub fn add_ftol(&mut self, at: u32) {
        self.ftol_at.insert(at);
    }

    /// The copies of `_ftol` named so far, in address order.
    pub fn ftol_sites(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.ftol_at.iter().copied().collect();
        v.sort_unstable();
        v
    }

    /// Whether MMX integer ops are lifted to the old `Cpu` helper call (`RS3_MMX_LEGACY=1` starts
    /// a run with it on) instead of inline IR and pure-value helpers. Translations made before
    /// the change are dropped by the caller ([`crate::Machine::set_mmx_legacy`]).
    pub fn set_mmx_legacy(&mut self, on: bool) {
        self.mmx_legacy = on;
    }

    /// Whether SSE instructions are lifted to the old `Cpu` helper call (`RS3_SSE_LEGACY=1`
    /// starts a run with it on) instead of inline IR and pure-value helpers. Translations made
    /// before the change are dropped by the caller ([`crate::Machine::set_sse_legacy`]).
    pub fn set_sse_legacy(&mut self, on: bool) {
        self.sse_legacy = on;
    }

    /// Whether short `rep movs`/`rep stos` runs are lowered inline. Translations made before the
    /// change are dropped by the caller ([`crate::Machine::set_string_inline`]).
    pub fn set_string_inline(&mut self, on: bool) {
        self.string_inline = on;
    }

    /// Fast registers on or off (see the field); the caller drops the translations made before.
    pub fn set_fast_regs(&mut self, on: bool) {
        self.fast_regs = on;
    }

    /// Whether translations keep registers other than ESP and EBP out of `Cpu` between exits
    /// (MMU checks and fast registers both on).
    pub fn fast_regs(&self) -> bool {
        self.hw && self.fast_regs
    }

    /// The guard-light SSE arithmetic (`RS3_SSE_FAST`), see [`crate::sse::Fast`]. Translations
    /// made before the change are dropped by the caller ([`crate::Machine::set_sse_fast`]).
    pub fn set_sse_fast(&mut self, fast: crate::sse::Fast) {
        self.sse_fast = fast;
    }

    /// x87 compare-and-branch fusion ([`X87Fuse`]). Translations made before the change are
    /// dropped by the caller ([`crate::Machine::set_x87_fuse`]).
    pub fn set_x87_fuse(&mut self, mode: X87Fuse) {
        self.x87_fuse = mode;
    }

    /// The fusion mode translations are made with.
    pub fn x87_fuse(&self) -> X87Fuse {
        self.x87_fuse
    }

    /// Test hook: plants a wrong mapping in the fusion (C0 dropped from AH for `test ah`
    /// tails), for check mode to catch. The caller drops the translations made before.
    pub fn set_x87_fuse_plant(&mut self, on: bool) {
        self.x87_fuse_plant = on;
    }

    /// x87 specialisation for [`SPEC_CW`] ([`X87Spec`]). Translations made before the change
    /// are dropped by the caller ([`crate::Machine::set_x87_spec`]).
    pub fn set_x87_spec(&mut self, mode: X87Spec) {
        self.x87_spec = mode;
    }

    /// The specialisation translations are made with.
    pub fn x87_spec(&self) -> X87Spec {
        self.x87_spec
    }

    /// Test hook: `fldcw` no longer ends a specialised run, so check mode has a mismatch to
    /// find. The caller drops the translations made before.
    pub fn set_x87_spec_plant(&mut self, on: bool) {
        self.x87_spec_plant = on;
    }

    /// Translates `eip` without specialisation from now on (a guard there left with
    /// [`EXIT_SPEC`]); the caller drops every translation holding `eip` (the one at `eip`, and
    /// regions with it as an inner block), so they are made anew without that guard. Returns
    /// whether `eip` is newly marked.
    pub fn force_generic(&mut self, eip: u32) -> bool {
        self.spec_off.insert(eip)
    }

    /// The addresses translated without specialisation ([`Translator::force_generic`]), sorted.
    pub fn spec_generic_eips(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.spec_off.iter().copied().collect();
        v.sort_unstable();
        v
    }

    /// Sampled TOP at each guarded address (about 1 in 64 guard passes): `(eip, count by TOP)`.
    pub fn spec_top_at_entry(&self) -> Vec<(u32, [u64; 8])> {
        let mut v: Vec<(u32, [u64; 8])> = self
            .spec_top
            .iter()
            .map(|(&e, a)| {
                let c: [u64; 8] =
                    std::array::from_fn(|k| a[k].load(std::sync::atomic::Ordering::Relaxed));
                (e, c)
            })
            .filter(|(_, c)| c.iter().any(|&n| n != 0))
            .collect();
        v.sort_unstable_by_key(|e| e.0);
        v
    }

    /// The host address of the TOP histogram for a guard at `eip` (made on first use; kept
    /// across re-translations of `eip`).
    fn spec_top_addr(&mut self, eip: u32) -> usize {
        let a = self
            .spec_top
            .entry(eip)
            .or_insert_with(|| {
                Box::new(std::array::from_fn(|_| std::sync::atomic::AtomicU64::new(0)))
            });
        a.as_ptr() as usize
    }

    /// Where the translation of `region` (one block, or a region's guest blocks with the entry
    /// first) guards the control word, each with its TOP histogram's address: the entry alone
    /// when nothing in it can change the control word, else the top of every block that has a
    /// specialised instruction and is not [`Translator::force_generic`]. Empty when off, when
    /// the entry is forced generic, or when nothing would be specialised. The bool: whether
    /// every guard is at the entry (no instruction in the translation changes the control word).
    fn spec_guards(&mut self, region: &[(u32, &[Instruction])]) -> (Vec<(u32, usize)>, bool) {
        if self.x87_spec == X87Spec::Off || self.spec_off.contains(&region[0].0) {
            return (Vec::new(), true);
        }
        let plant = self.x87_spec_plant;
        let changer = |i: &Instruction| {
            crate::x87::changes_cw(i) && !(plant && i.mnemonic() == Mnemonic::Fldcw)
        };
        let any = |b: &[Instruction], f: &dyn Fn(&Instruction) -> bool| b.iter().any(f);
        let clean = !region.iter().any(|(_, b)| any(b, &changer));
        let spec = |i: &Instruction| crate::x87::specialises(i);
        let at: Vec<u32> = if clean {
            if region.iter().any(|(_, b)| any(b, &spec)) {
                vec![region[0].0]
            } else {
                Vec::new()
            }
        } else {
            region
                .iter()
                .filter(|(a, b)| {
                    (*a == region[0].0 || !self.spec_off.contains(a)) && any(b, &spec)
                })
                .map(|(a, _)| *a)
                .collect()
        };
        (at.into_iter().map(|e| (e, self.spec_top_addr(e))).collect(), clean)
    }

    /// Chaining on or off ([`chain_default`]); the caller drops the translations made before.
    pub fn set_chain(&mut self, on: bool) {
        self.chain = on;
    }

    /// With chaining, whether calls run as host calls ([`nest_default`]); the caller drops
    /// the translations made before.
    pub fn set_nest(&mut self, on: bool) {
        self.nest = on;
    }

    /// Whether blocks translated from now on count their exits ([`exit_stats`]).
    pub fn set_exit_stats(&mut self, on: bool) {
        self.exit_stats = on;
    }

    /// [`CALL_DEPTH`] for the blocks translated from now on.
    pub fn set_call_depth(&mut self, n: u32) {
        self.call_depth = n;
    }

    /// `"off"`, `"flat"` or `"nest"`: how blocks translated now leave
    /// ([`crate::Machine::chain_mode`]).
    pub fn chain_mode(&self) -> &'static str {
        match (self.chain, self.nest) {
            (false, _) => "off",
            (true, false) => "flat",
            (true, true) => "nest",
        }
    }

    /// The calling convention of translated blocks: `tail` when they chain.
    fn block_cc(&self) -> CallConv {
        if self.chain {
            CallConv::Tail
        } else {
            self.isa.default_call_conv()
        }
    }

    /// Whether guest memory is checked by the host MMU instead of the page bitmap.
    pub fn hw_checks(&self) -> bool {
        self.hw
    }

    /// The JIT arena's host address range.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // hardware checks are for Linux
    pub fn arena_range(&self) -> (usize, usize) {
        let b = self.arena.base as usize;
        (b, b + self.arena.size)
    }

    /// Translates the x87 instruction at `eip` with the helper call from now on (it left a
    /// block with [`EXIT_REDO`]). Blocks already translated keep the inline form and leave
    /// again; the block at `eip` itself must be translated anew.
    /// Returns whether `eip` is newly marked.
    pub fn force_slow(&mut self, eip: u32) -> bool {
        self.slow_sites.insert(eip)
    }

    /// The guest instruction whose memory access is the host instruction at `pc`, and the x87
    /// state the block had not yet written back there.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // hardware checks are for Linux
    pub fn trap_site(&self, pc: usize) -> Option<(u32, crate::cpu::X87Fixup)> {
        self.trap_sites
            .binary_search_by_key(&pc, |&(at, _, _)| at)
            .ok()
            .map(|k| (self.trap_sites[k].1, self.trap_sites[k].2))
    }

    /// The trampoline [`EnterFn`] for the blocks translated now.
    pub fn enter(&self) -> EnterFn {
        if self.chain {
            self.enter_tail.expect("built in new")
        } else {
            self.enter.expect("built in new")
        }
    }

    /// The native dispatch loop ([`EnterFn`]): blocks are plain C functions, so the hop from
    /// one to the next costs a table lookup and an indirect call, not a trip through Rust.
    /// `block_cc` is the blocks' calling convention.
    fn build_enter(&mut self, block_cc: CallConv) -> Result<EnterFn, ExecError> {
        let ptr = self.isa.frontend_config().pointer_type();
        let cc = self.isa.default_call_conv();
        self.ctx.clear();
        let ctx = &mut self.ctx;
        ctx.func.signature = Signature::new(cc);
        ctx.func.signature.params.push(AbiParam::new(ptr));
        ctx.func.signature.params.push(AbiParam::new(ptr));
        ctx.func.signature.returns.push(AbiParam::new(I32));
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut self.fctx);
            let entry = b.create_block();
            let run = b.create_block();
            let step = b.create_block();
            let look = b.create_block();
            let go = b.create_block();
            let out = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.append_block_param(run, ptr);
            b.append_block_param(step, I32);
            b.append_block_param(look, I32);
            b.append_block_param(look, I32);
            b.append_block_param(go, ptr);
            b.append_block_param(go, I32);
            b.append_block_param(out, I32);
            b.switch_to_block(entry);
            let (cpu, first) = (b.block_params(entry)[0], b.block_params(entry)[1]);
            // The block table only changes between entries: load its address once.
            let table = b.ins().load(ptr, MemFlagsData::trusted(), cpu, off::FAST_TABLE);
            b.ins().jump(run, &[first.into()]);
            b.seal_block(entry);
            // run(code): next = code(cpu)
            b.switch_to_block(run);
            let code = b.block_params(run)[0];
            let mut sig = Signature::new(block_cc);
            sig.params.push(AbiParam::new(ptr));
            sig.returns.push(AbiParam::new(I32));
            if block_cc == CallConv::Tail {
                sig.returns.push(AbiParam::new(ptr));
            }
            let sigref = b.import_signature(sig);
            let call = b.ins().call_indirect(sigref, code, &[cpu]);
            let next = b.inst_results(call)[0];
            b.ins().jump(step, &[next.into()]);
            // step(next): go on while hops are left.
            b.switch_to_block(step);
            let next = b.block_params(step)[0];
            let left = b.ins().load(I32, MemFlagsData::trusted(), cpu, off::CHAIN_LEFT);
            b.ins().brif(left, look, &[next.into(), left.into()], out, &[next.into()]);
            // look(next, left): the next block in the table?
            b.switch_to_block(look);
            b.seal_block(look);
            let (next, left) = (b.block_params(look)[0], b.block_params(look)[1]);
            let hi = b.ins().ushr_imm_u(next, 16);
            let x = b.ins().bxor(next, hi);
            let idx = b.ins().band_imm_s(x, i64::from(FAST_MASK));
            let idx = b.ins().uextend(ptr, idx);
            let at = b.ins().ishl_imm_u(idx, 4); // 16-byte slots
            let slot = b.ins().iadd(table, at);
            let tag = b.ins().load(I32, MemFlagsData::trusted(), slot, 0);
            let found = b.ins().load(ptr, MemFlagsData::trusted(), slot, 8);
            let same = b.ins().icmp(IntCC::Equal, tag, next);
            let some = b.ins().icmp_imm_s(IntCC::NotEqual, found, 0);
            let hit = b.ins().band(same, some);
            if self.host_inline {
                // A miss on a hosted function's thunk: run it from here (no trip through
                // `Machine::run`), then go on from where it returns.
                let miss = b.create_block();
                let host = b.create_block();
                b.ins().brif(hit, go, &[found.into(), left.into()], miss, &[]);
                b.switch_to_block(miss);
                b.seal_block(miss);
                let rel = b.ins().iadd_imm_s(next, -i64::from(crate::THUNK_BASE));
                let thunk = b.ins().icmp_imm_u(
                    IntCC::UnsignedLessThan,
                    rel,
                    i64::from(crate::THUNK_END - crate::THUNK_BASE),
                );
                b.ins().brif(thunk, host, &[], out, &[next.into()]);
                b.switch_to_block(host);
                b.seal_block(host);
                let mut hs = Signature::new(cc);
                hs.params.push(AbiParam::new(ptr));
                hs.params.push(AbiParam::new(I32));
                hs.returns.push(AbiParam::new(I32));
                let hsref = b.import_signature(hs);
                let f = b.ins().iconst(ptr, crate::rs3_host_call as *const () as i64);
                let c = b.ins().call_indirect(hsref, f, &[cpu, next]);
                let after = b.inst_results(c)[0];
                b.ins().jump(step, &[after.into()]);
            } else {
                b.ins().brif(hit, go, &[found.into(), left.into()], out, &[next.into()]);
            }
            b.seal_block(step);
            // go(found, left): one hop less, run it.
            b.switch_to_block(go);
            b.seal_block(go);
            let (found, left) = (b.block_params(go)[0], b.block_params(go)[1]);
            let dec = b.ins().iadd_imm_s(left, -1);
            b.ins().store(MemFlagsData::trusted(), dec, cpu, off::CHAIN_LEFT);
            b.ins().jump(run, &[found.into()]);
            b.seal_block(run);
            // out(next): back to Rust.
            b.switch_to_block(out);
            b.seal_block(out);
            let r = b.block_params(out)[0];
            b.ins().return_(&[r]);
            b.finalize(self.isa.frontend_config());
        }
        let compiled = ctx
            .compile(&*self.isa, &mut ControlPlane::default())
            .map_err(|e| ExecError::Host(format!("codegen (enter): {:?}", e.inner)))?;
        let code = self.arena.install(compiled.code_buffer())?;
        // SAFETY: a complete function with exactly the `EnterFn` signature.
        Ok(unsafe { std::mem::transmute::<*const u8, EnterFn>(code) })
    }

    /// A chaining stub, `(cpu, next) -> (next, cpu)` in the `tail` convention, for a `next`
    /// missing from the block table, with a hop left. A hosted function's thunk is run
    /// (`rs3_host_call`) and where it went on returned, as its `ret` would. Otherwise the
    /// dispatcher finds or translates the block (`rs3_resolve`); without one, `next` is returned
    /// to the caller. The block, one hop spent, is tail-called (`nested` false: a block exit
    /// going on), or called one host call deeper and its result returned (`nested`: a call
    /// site's callee; the call site compares what comes back with its return address).
    fn build_stub(&mut self, nested: bool) -> Result<usize, ExecError> {
        let ptr = self.isa.frontend_config().pointer_type();
        let sysv = self.isa.default_call_conv();
        let mf = MemFlagsData::trusted();
        self.ctx.clear();
        let ctx = &mut self.ctx;
        ctx.func.signature = chained_sig(ptr, true);
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut self.fctx);
            let entry = b.create_block();
            let resolve = b.create_block();
            let go = b.create_block();
            let out = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.append_block_param(go, ptr);
            b.switch_to_block(entry);
            let (cpu, next) = (b.block_params(entry)[0], b.block_params(entry)[1]);
            let helper = |b: &mut FunctionBuilder, f: usize, ret: Type| {
                let mut sig = Signature::new(sysv);
                sig.params.push(AbiParam::new(ptr));
                sig.params.push(AbiParam::new(I32));
                sig.returns.push(AbiParam::new(ret));
                let sigref = b.import_signature(sig);
                let callee = b.ins().iconst(ptr, f as i64);
                let c = b.ins().call_indirect(sigref, callee, &[cpu, next]);
                b.inst_results(c)[0]
            };
            if self.host_inline {
                let host = b.create_block();
                let rel = b.ins().iadd_imm_s(next, -i64::from(crate::THUNK_BASE));
                let thunk = b.ins().icmp_imm_u(
                    IntCC::UnsignedLessThan,
                    rel,
                    i64::from(crate::THUNK_END - crate::THUNK_BASE),
                );
                b.ins().brif(thunk, host, &[], resolve, &[]);
                b.switch_to_block(host);
                let v = helper(&mut b, crate::rs3_host_call as *const () as usize, I32);
                b.ins().return_(&[v, cpu]);
            } else {
                b.ins().jump(resolve, &[]);
            }
            b.switch_to_block(resolve);
            let code = helper(&mut b, crate::rs3_resolve as *const () as usize, ptr);
            b.ins().brif(code, go, &[code.into()], out, &[]);
            b.switch_to_block(out);
            b.ins().return_(&[next, cpu]);
            b.switch_to_block(go);
            let code = b.block_params(go)[0];
            let left = b.ins().load(I32, mf, cpu, off::CHAIN_LEFT);
            let left = b.ins().iadd_imm_s(left, -1);
            b.ins().store(mf, left, cpu, off::CHAIN_LEFT);
            let sigref = b.import_signature(chained_sig(ptr, false));
            if nested {
                let depth = b.ins().load(I32, mf, cpu, off::CALL_DEPTH);
                let depth = b.ins().iadd_imm_s(depth, 1);
                b.ins().store(mf, depth, cpu, off::CALL_DEPTH);
                let c = b.ins().call_indirect(sigref, code, &[cpu]);
                let r = b.inst_results(c).to_vec();
                let depth = b.ins().load(I32, mf, r[1], off::CALL_DEPTH);
                let depth = b.ins().iadd_imm_s(depth, -1);
                b.ins().store(mf, depth, r[1], off::CALL_DEPTH);
                b.ins().return_(&[r[0], r[1]]);
            } else {
                b.ins().return_call_indirect(sigref, code, &[cpu]);
            }
            b.seal_all_blocks();
            b.finalize(self.isa_chain.frontend_config());
        }
        let compiled = ctx
            .compile(&*self.isa_chain, &mut ControlPlane::default())
            .map_err(|e| ExecError::Host(format!("codegen (stub): {:?}", e.inner)))?;
        Ok(self.arena.install(compiled.code_buffer())? as usize)
    }

    /// Fetches up to `FETCH` mapped bytes at `eip` (stops at the first unmapped page).
    fn fetch(mem: &GuestMemory, eip: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = eip;
        while (out.len() as u32) < FETCH {
            let page_end = (at | 0xFFF).wrapping_add(1);
            let n = (page_end.wrapping_sub(at)).min(FETCH - out.len() as u32);
            if n == 0 || !mem.is_mapped(at, n) {
                break;
            }
            let mut buf = vec![0u8; n as usize];
            if mem.read_bytes(at, &mut buf).is_err() {
                break;
            }
            out.extend_from_slice(&buf);
            at = at.wrapping_add(n);
            if at == 0 {
                break;
            }
        }
        out
    }

    /// Guest basic blocks reachable from `entry` through direct conditional and unconditional
    /// branches and fall-through, entry first, at most [`region_insns`] instructions in all.
    /// Each ends at its first control-flow instruction (or at the block size limit).
    fn decode_region(
        mem: &GuestMemory,
        entry: u32,
        ftol: Option<&std::collections::HashSet<u32>>,
    ) -> Result<Vec<(u32, Vec<Instruction>)>, ExecError> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut work = std::collections::VecDeque::from([entry]);
        let mut total = 0;
        while let Some(at) = work.pop_front() {
            if total >= region_insns() || !seen.insert(at) {
                continue;
            }
            let mut insns = match Self::decode_basic(mem, at) {
                Ok(i) => i,
                Err(e) if at == entry => return Err(e),
                Err(_) => continue, // left as an exit from the region
            };
            // A call into a small straight-line leaf: the leaf and the code after the call
            // join this block (lifted with guards on the target and the return address).
            while leaf_calls() && insns.len() < 2 * MAX_BLOCK_INSNS {
                let call = *insns.last().expect("a decoded block has instructions");
                if call.mnemonic() != Mnemonic::Call {
                    break;
                }
                let Some(leaf) = ftol.and_then(|sites| ftol_leaf(mem, &call, sites))
                    .or_else(|| leaf_callee(mem, &call))
                else {
                    break;
                };
                let Ok(rest) = Self::decode_basic(mem, call.next_ip32()) else { break };
                insns.extend(leaf);
                insns.extend(rest);
            }
            total += insns.len();
            let last = insns.last().expect("a decoded block has instructions");
            match last.flow_control() {
                FlowControl::ConditionalBranch if continues_past(last) => {
                    work.push_back(last.near_branch32());
                    work.push_back(last.next_ip32());
                }
                FlowControl::UnconditionalBranch if last.op_kind(0) == OpKind::NearBranch32 => {
                    work.push_back(last.near_branch32());
                }
                FlowControl::Next => work.push_back(last.next_ip32()),
                // Callees join the region, and so do their return sites: small leaf
                // functions always (`RS3_LEAF_CALLS=0`: no), any callee with
                // RS3_REGION_CALLS=1 (measured slower in-mission, so opt-in).
                FlowControl::Call | FlowControl::IndirectCall
                    if region_calls()
                        || (leaf_calls()
                            && call_target(mem, last).is_some_and(|t| small_leaf_fn(mem, t))) =>
                {
                    if let Some(t) = call_target(mem, last) {
                        work.push_back(t);
                    }
                    work.push_back(last.next_ip32());
                }
                _ => {}
            }
            out.push((at, insns));
        }
        Ok(out)
    }

    /// One guest basic block: up to the first control-flow instruction (included).
    fn decode_basic(mem: &GuestMemory, eip: u32) -> Result<Vec<Instruction>, ExecError> {
        let bytes = Self::fetch(mem, eip);
        if bytes.is_empty() {
            return Err(ExecError::PageFault {
                eip,
                addr: eip,
                write: false,
            });
        }
        let mut d = Decoder::with_ip(32, &bytes, u64::from(eip), DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() && out.len() < MAX_BLOCK_INSNS {
            let i = d.decode();
            if i.is_invalid() {
                break;
            }
            let ends = i.flow_control() != FlowControl::Next;
            out.push(i);
            if ends {
                break;
            }
        }
        if out.is_empty() {
            return Err(ExecError::Decode { eip });
        }
        Ok(out)
    }

    /// Translates a region: each guest block is a Cranelift block, direct branches between
    /// them are jumps (backward ones spend one hop of `cpu.chain_left`), everything else leaves.
    fn build_region(
        &mut self,
        mem: &GuestMemory,
        region: &[(u32, Vec<Instruction>)],
    ) -> Result<BlockFn, ExecError> {
        let eip = region[0].0;
        let all: Vec<Instruction> = region.iter().flat_map(|(_, b)| b.iter().copied()).collect();
        let frontend_config = self.isa.frontend_config();
        let ptr = frontend_config.pointer_type();
        let call_conv = self.isa.default_call_conv();
        let block_cc = self.block_cc();
        let (chain, exit_stats, call_depth) = (self.chain, self.exit_stats, self.call_depth);
        let nest = self.nest;
        let stubs = self.stubs;
        let hw = self.hw;
        let mmx_legacy = self.mmx_legacy;
        let sse_legacy = self.sse_legacy;
        let string_inline = self.string_inline;
        let fast_regs = self.hw && self.fast_regs;
        let sse_fast = self.sse_fast;
        let x87_fuse = (self.x87_fuse, self.x87_fuse_plant);
        let (x87_spec, x87_spec_plant) = (self.x87_spec, self.x87_spec_plant);
        let blocks_of: Vec<(u32, &[Instruction])> =
            region.iter().map(|(a, b)| (*a, b.as_slice())).collect();
        let (guards, clean) = self.spec_guards(&blocks_of);
        let locs;
        let x87_fused;
        let spec_counts;
        let slow_sites = &self.slow_sites;
        self.ctx.clear();
        let ctx = &mut self.ctx;
        ctx.func.signature = Signature::new(block_cc);
        ctx.func.signature.params.push(AbiParam::new(ptr));
        ctx.func.signature.returns.push(AbiParam::new(I32));
        if chain {
            // The `Cpu` pointer comes back too, so no value lives across a nested call.
            ctx.func.signature.returns.push(AbiParam::new(ptr));
        }
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut self.fctx);
            let entry = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            let cpu = b.block_params(entry)[0];
            let mf = MemFlagsData::trusted();
            let mem_base = b.ins().load(ptr, mf, cpu, off::MEM_BASE);
            let page_map = b.ins().load(ptr, mf, cpu, off::PAGE_MAP);
            let mut l = Lifter {
                exit_kind: 7,
                exit_stats,
                chain,
                call_depth,
                stubs,
                exit_how: How::Chain,
                nest,
                chain_exits: [None; 3],
                edge_kind: 7,
                edge_kinds: std::collections::HashMap::new(),
                b,
                cpu,
                ptr,
                mem_base,
                page_map,
                call_conv,
                flags_dead: false,
                flags_live: flag::ARITH,
                fuse_next: false,
                fused: None,
                more_follows: false,
                regs: Vec::new(),
                used: [false; 9],
                written: [false; 9],
                fault_exit: None,
                hw,
                x87: crate::x87::Cache::default(),
                slow_sites,
                locs: Vec::new(),
                cur_eip: 0,
                mmx_legacy,
                sse_legacy,
                string_inline,
                fast_regs,
                sse_fast,
                x87_fuse: x87_fuse.0,
                x87_next: None,
                x87_branch: None,
                x87_fused: 0,
                spec: false,
                spec_check: x87_spec == X87Spec::Check,
                spec_plant: x87_spec_plant,
                x87_spec_sites: 0,
                spec_guards: 0,
            };
            (l.used, l.written) = reg_sets(&all);
            l.init_regs();
            if clean && let Some(&(g, top)) = guards.first() {
                l.spec_guard(g, top);
            }
            let blocks: std::collections::HashMap<u32, cranelift_codegen::ir::Block> = region
                .iter()
                .map(|(a, _)| (*a, l.b.create_block()))
                .collect();
            l.b.ins().jump(blocks[&eip], &[]);
            let live_outs = region_live_out(mem, region);
            // Return sites of the region's calls that are themselves in the region.
            let ret_sites: Vec<u32> = region
                .iter()
                .filter_map(|(_, b)| b.last())
                .filter(|i| i.mnemonic() == Mnemonic::Call)
                .map(|i| i.next_ip32())
                .filter(|a| blocks.contains_key(a))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            for (at, insns) in region {
                l.b.switch_to_block(blocks[at]);
                // Reached from several places: nothing is known about the x87 state.
                l.x87 = crate::x87::Cache::default();
                l.x87_branch = None;
                // The control word: as guarded at the entry when nothing here changes it, else
                // guarded again at this block's top (when it has something to specialise).
                l.spec = if clean {
                    !guards.is_empty()
                } else if let Some(&(g, top)) = guards.iter().find(|g| g.0 == *at) {
                    l.spec_guard(g, top);
                    true
                } else {
                    false
                };
                let live = flag_liveness_out(insns, live_outs[at], Some(mem));
                let dead: Vec<bool> = live
                    .iter()
                    .zip(insns)
                    .map(|(&lv, i)| {
                        let w = i.rflags_modified() & ARITH_FLAGS;
                        w != 0 && w & lv == 0
                    })
                    .collect();
                let (body, last) = insns.split_at(insns.len() - 1);
                let last = &last[0];
                // The return address of the leaf call being lifted (see `decode_region`).
                let mut back = None;
                for (k, (insn, &d)) in body.iter().zip(&dead).enumerate() {
                    l.mark(insn.ip32());
                    l.flags_dead = d;
                    l.flags_live = eflags_of(live[k]);
                    l.fuse_next = fuses_with_next(insns, &live, k);
                    l.fused = None;
                    l.more_follows = false;
                    l.x87_next = x87_fuse_at(insns, k, x87_fuse);
                    if insn.mnemonic() == Mnemonic::Call {
                        let t = call_target(mem, insn).ok_or_else(|| {
                            ExecError::Host("a spliced call lost its target".into())
                        })?;
                        l.leaf_call(insn, t)?;
                        back = Some(insn.next_ip32());
                        continue;
                    }
                    if insn.mnemonic() == Mnemonic::Ret {
                        let b = back.take().ok_or_else(|| {
                            ExecError::Host("a spliced ret without its call".into())
                        })?;
                        l.leaf_ret(insn, b);
                        continue;
                    }
                    if l.lift(insn)? {
                        return Err(ExecError::Host("block ended early in a region".into()));
                    }
                }
                l.mark(last.ip32());
                l.flags_dead = dead[insns.len() - 1];
                l.flags_live = eflags_of(live[insns.len() - 1]);
                l.fuse_next = false;
                l.more_follows = false;
                l.x87_next = None;
                let mut pending = Vec::new();
                // Every way out of this block assumes `Cpu` exact.
                crate::x87::commit(&mut l);
                if continues_past(last) {
                    l.edge_kind = 2;
                    let c = l.cond(last.condition_code());
                    let t = l.edge(&blocks, &mut pending, *at, last.near_branch32());
                    let f = l.edge(&blocks, &mut pending, *at, last.next_ip32());
                    l.b.ins().brif(c, t, &[], f, &[]);
                } else if last.mnemonic() == Mnemonic::Jmp
                    && last.op_kind(0) == OpKind::NearBranch32
                {
                    l.edge_kind = 0;
                    let t = l.edge(&blocks, &mut pending, *at, last.near_branch32());
                    l.b.ins().jump(t, &[]);
                } else if last.mnemonic() == Mnemonic::Call
                    && let Some(spec) = call_target(mem, last).filter(|t| blocks.contains_key(t))
                {
                    // Into a callee in this region: push the return address, then jump (an
                    // indirect call checks that the pointer still holds the target).
                    let t = if last.op_kind(0) == OpKind::NearBranch32 {
                        None
                    } else {
                        Some(l.read_op(last, 0)?)
                    };
                    let n = l.iconst(last.next_ip32());
                    l.push(n, last.ip32());
                    l.edge_kind = 1;
                    let into = l.edge(&blocks, &mut pending, *at, spec);
                    match t {
                        None => {
                            l.b.ins().jump(into, &[]);
                        }
                        Some(t) => {
                            let same = l.b.ins().icmp_imm_s(IntCC::Equal, t, i64::from(spec as i32));
                            let other = l.b.create_block();
                            l.b.ins().brif(same, into, &[], other, &[]);
                            l.b.switch_to_block(other);
                            l.b.seal_block(other);
                            l.exit_kind = 4;
                            l.exit_how = How::Call(last.next_ip32());
                            l.leave(t);
                        }
                    }
                } else if last.mnemonic() == Mnemonic::Ret && !ret_sites.is_empty() {
                    // Back to a call site in this region when the popped address is one.
                    let t = l.pop(last.ip32());
                    if last.op_count() == 1 {
                        let sp = l.gpr(ESP);
                        let sp = l.b.ins().iadd_imm_s(sp, i64::from(last.immediate16()));
                        l.set_gpr(ESP, sp);
                    }
                    l.edge_kind = 5;
                    for &site in &ret_sites {
                        let here = l.b.ins().icmp_imm_s(IntCC::Equal, t, i64::from(site as i32));
                        let back = l.edge(&blocks, &mut pending, *at, site);
                        let other = l.b.create_block();
                        l.b.ins().brif(here, back, &[], other, &[]);
                        l.b.switch_to_block(other);
                        l.b.seal_block(other);
                    }
                    l.exit_kind = 5;
                    l.exit_how = How::Return;
                    l.leave(t);
                } else if !l.lift(last)? {
                    // Cut by the block size limit: on to the next instruction. That one may
                    // have left x87 state pending.
                    crate::x87::commit(&mut l);
                    l.edge_kind = 6;
                    let n = l.edge(&blocks, &mut pending, *at, last.next_ip32());
                    l.b.ins().jump(n, &[]);
                }
                l.emit_edges(&mut pending);
            }
            l.finish_faults();
            l.finish_chain();
            l.b.seal_all_blocks();
            locs = std::mem::take(&mut l.locs);
            x87_fused = l.x87_fused;
            spec_counts = (l.x87_spec_sites, l.spec_guards);
            l.b.finalize(frontend_config);
        }
        let f = self.compile_install(eip, &all, locs)?;
        self.code.x87_fused += x87_fused;
        self.code.x87_spec_sites += spec_counts.0;
        self.code.x87_spec_guards += spec_counts.1;
        Ok(f)
    }

    fn decode_block(mem: &GuestMemory, eip: u32) -> Result<Vec<Instruction>, ExecError> {
        let bytes = Self::fetch(mem, eip);
        if bytes.is_empty() {
            return Err(ExecError::PageFault {
                eip,
                addr: eip,
                write: false,
            });
        }
        let mut d = Decoder::with_ip(32, &bytes, u64::from(eip), DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() && out.len() < MAX_BLOCK_INSNS {
            let i = d.decode();
            if i.is_invalid() {
                if out.is_empty() {
                    return Err(ExecError::Decode { eip });
                }
                break;
            }
            // A conditional branch doesn't end the block: taken, it leaves; not taken, the
            // block carries on (fewer, longer blocks, fewer trips through dispatch).
            let ends = i.flow_control() != FlowControl::Next && !continues_past(&i);
            out.push(i);
            if ends {
                break;
            }
        }
        if out.is_empty() {
            return Err(ExecError::Decode { eip });
        }
        Ok(out)
    }

    /// The name of the refused instruction at `eip`, if any.
    /// The guest byte ranges the last [`Translator::translate`] read.
    pub fn last_spans(&self) -> &[(u32, u32)] {
        &self.spans
    }

    pub fn illegal_name(&self, eip: u32) -> Option<&str> {
        self.illegal.get(&eip).map(String::as_str)
    }

    pub fn code_stats(&self) -> CodeStats {
        self.code
    }

    pub fn translate(&mut self, mem: &GuestMemory, eip: u32) -> Result<BlockFn, ExecError> {
        // A region (several guest blocks joined by direct branches, so loops run inside one
        // translation) when there is one; anything it can't handle falls back to one block.
        // On by default (RS3_REGIONS=0 turns them off): with MMU memory checks they measured
        // about 8% faster in-mission.
        static REGIONS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let regions = *REGIONS.get_or_init(|| std::env::var("RS3_REGIONS").as_deref() != Ok("0"));
        static SPLICE1: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let splice1 = *SPLICE1.get_or_init(|| std::env::var("RS3_SPLICE1").as_deref() == Ok("1"));
        if regions
            && let Ok(region) = Self::decode_region(mem, eip, self.ftol_inline.then_some(&self.ftol_at))
            && (region.len() > 1
                || (splice1
                    && region[0].1[..region[0].1.len() - 1]
                        .iter()
                        .any(|i| i.mnemonic() == Mnemonic::Call)))
        {
            match self.build_region(mem, &region) {
                Ok(f) => {
                    // One span per contiguous run (a block with a spliced leaf has several).
                    let mut spans: Vec<(u32, u32)> = Vec::new();
                    for i in region.iter().flat_map(|(_, b)| b) {
                        match spans.last_mut() {
                            Some(s) if s.1 == i.ip32() => s.1 = i.next_ip32(),
                            _ => spans.push((i.ip32(), i.next_ip32())),
                        }
                    }
                    self.spans = spans;
                    return Ok(f);
                }
                Err(_) => self.fctx = FunctionBuilderContext::new(),
            }
        }
        let insns = Self::decode_block(mem, eip)?;
        self.spans = vec![(eip, insns.last().map_or(eip + 1, |i| i.next_ip32()))];
        // An instruction the lifter refuses ends the block: it is translated again up to that
        // instruction, which becomes an `EXIT_ILLEGAL` exit.
        match self.build(mem, &insns, None) {
            Err(ExecError::Unsupported { eip: bad, mnemonic }) => {
                let k = insns
                    .iter()
                    .position(|i| i.ip32() == bad)
                    .unwrap_or(insns.len());
                self.illegal.insert(bad, mnemonic);
                // The abandoned build left the builder context mid-function.
                self.fctx = FunctionBuilderContext::new();
                self.build(mem, &insns[..k], Some(bad))
            }
            r => r,
        }
    }

    fn build(
        &mut self,
        mem: &GuestMemory,
        insns: &[Instruction],
        illegal_at: Option<u32>,
    ) -> Result<BlockFn, ExecError> {
        let eip = insns
            .first()
            .map_or_else(|| illegal_at.unwrap_or(0), Instruction::ip32);
        let frontend_config = self.isa.frontend_config();
        let ptr = frontend_config.pointer_type();
        let call_conv = self.isa.default_call_conv();
        let block_cc = self.block_cc();
        let (chain, exit_stats, call_depth) = (self.chain, self.exit_stats, self.call_depth);
        let nest = self.nest;
        let stubs = self.stubs;
        let hw = self.hw;
        let mmx_legacy = self.mmx_legacy;
        let sse_legacy = self.sse_legacy;
        let string_inline = self.string_inline;
        let fast_regs = self.hw && self.fast_regs;
        let sse_fast = self.sse_fast;
        let x87_fuse = (self.x87_fuse, self.x87_fuse_plant);
        let (x87_spec, x87_spec_plant) = (self.x87_spec, self.x87_spec_plant);
        let (guards, _) = if insns.is_empty() {
            (Vec::new(), true)
        } else {
            self.spec_guards(&[(eip, insns)])
        };
        let locs;
        let x87_fused;
        let spec_counts;
        let slow_sites = &self.slow_sites;
        self.ctx.clear();
        let ctx = &mut self.ctx;
        ctx.func.signature = Signature::new(block_cc);
        ctx.func.signature.params.push(AbiParam::new(ptr));
        ctx.func.signature.returns.push(AbiParam::new(I32));
        if chain {
            // The `Cpu` pointer comes back too, so no value lives across a nested call.
            ctx.func.signature.returns.push(AbiParam::new(ptr));
        }
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut self.fctx);
            let entry = b.create_block();
            b.append_block_params_for_function_params(entry);
            b.switch_to_block(entry);
            b.seal_block(entry);
            let cpu = b.block_params(entry)[0];
            let mf = MemFlagsData::trusted();
            let mem_base = b.ins().load(ptr, mf, cpu, off::MEM_BASE);
            let page_map = b.ins().load(ptr, mf, cpu, off::PAGE_MAP);
            let mut l = Lifter {
                exit_kind: 7,
                exit_stats,
                chain,
                call_depth,
                stubs,
                exit_how: How::Chain,
                nest,
                chain_exits: [None; 3],
                edge_kind: 7,
                edge_kinds: std::collections::HashMap::new(),
                b,
                cpu,
                ptr,
                mem_base,
                page_map,
                call_conv,
                flags_dead: false,
                flags_live: flag::ARITH,
                fuse_next: false,
                fused: None,
                more_follows: false,
                regs: Vec::new(),
                used: [false; 9],
                written: [false; 9],
                fault_exit: None,
                hw,
                x87: crate::x87::Cache::default(),
                slow_sites,
                locs: Vec::new(),
                cur_eip: 0,
                mmx_legacy,
                sse_legacy,
                string_inline,
                fast_regs,
                sse_fast,
                x87_fuse: x87_fuse.0,
                x87_next: None,
                x87_branch: None,
                x87_fused: 0,
                spec: false,
                spec_check: x87_spec == X87Spec::Check,
                spec_plant: x87_spec_plant,
                x87_spec_sites: 0,
                spec_guards: 0,
            };
            (l.used, l.written) = reg_sets(insns);
            l.init_regs();
            // Straight-line: specialised from the guard until anything changes the control word.
            if let Some(&(g, top)) = guards.first() {
                l.spec_guard(g, top);
                l.spec = true;
            }
            // Before a refused instruction every flag stays exact (its exit may read any).
            let live = match illegal_at {
                Some(_) => flag_liveness_out(insns, ARITH_FLAGS, None),
                None => flag_liveness_in(mem, insns),
            };
            let dead: Vec<bool> = live
                .iter()
                .zip(insns)
                .map(|(&lv, i)| {
                    let w = i.rflags_modified() & ARITH_FLAGS;
                    w != 0 && w & lv == 0
                })
                .collect();
            let mut ended = false;
            for (k, (insn, &dead)) in insns.iter().zip(&dead).enumerate() {
                l.mark(insn.ip32());
                l.flags_dead = dead;
                l.flags_live = eflags_of(live[k]);
                // A fused compare's jcc takes `fused`; anything else must not see a stale one.
                if !std::mem::take(&mut l.fuse_next) {
                    l.fused = None;
                }
                l.fuse_next = fuses_with_next(insns, &live, k);
                l.more_follows = k + 1 < insns.len();
                l.x87_next = x87_fuse_at(insns, k, x87_fuse);
                if l.lift(insn)? {
                    ended = true;
                    break;
                }
            }
            if !ended {
                match (illegal_at, insns.last()) {
                    (Some(bad), _) => l.exit_at(bad, EXIT_ILLEGAL),
                    (None, Some(last)) => {
                        let next = l.b.ins().iconst(I32, i64::from(last.next_ip32()));
                        l.exit_kind = 6;
                        l.leave(next);
                    }
                    (None, None) => return Err(ExecError::Host("empty block".into())),
                }
            }
            l.finish_faults();
            l.finish_chain();
            locs = std::mem::take(&mut l.locs);
            x87_fused = l.x87_fused;
            spec_counts = (l.x87_spec_sites, l.spec_guards);
            l.b.finalize(frontend_config);
        }
        let f = self.compile_install(eip, insns, locs)?;
        self.code.x87_fused += x87_fused;
        self.code.x87_spec_sites += spec_counts.0;
        self.code.x87_spec_guards += spec_counts.1;
        Ok(f)
    }

    /// Compiles the function in `self.ctx` (the translation of guest `eip`) and installs it.
    fn compile_install(
        &mut self,
        eip: u32,
        insns: &[Instruction],
        locs_of: Vec<(u32, crate::cpu::X87Fixup)>,
    ) -> Result<BlockFn, ExecError> {
        let isa = if self.chain { &*self.isa_chain } else { &*self.isa };
        let ctx = &mut self.ctx;
        // RS3_JIT_DUMP=<hex eip>: print that block's guest code and the host code it became
        // (developer aid for judging code quality).
        let dump = std::env::var("RS3_JIT_DUMP")
            .ok()
            .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
            == Some(eip);
        ctx.set_disasm(dump);
        let compiled = ctx
            .compile(isa, &mut ControlPlane::default())
            .map_err(|e| ExecError::Host(format!("codegen at 0x{eip:08x}: {:?}", e.inner)))?;
        if dump {
            eprintln!("=== guest block 0x{eip:08x}: {} instructions", insns.len());
            for i in insns {
                eprintln!("  {:08x}  {:?}", i.ip32(), i.code());
            }
            eprintln!(
                "=== host code: {} bytes\n{}",
                compiled.code_buffer().len(),
                compiled.vcode.as_deref().unwrap_or("(no disassembly)")
            );
        }
        // RS3_JIT_DUMP_COUNTS=<hex eip>[,<hex eip>...]: print host instruction counts for those
        // blocks, per guest instruction (counts only, no code). A guest address that occurs more
        // than once in a block (spliced leaf copies, repeated code) gets its host instructions
        // shared equally between its occurrences.
        if std::env::var("RS3_JIT_DUMP_COUNTS").is_ok_and(|v| {
            v.split(',')
                .any(|w| u32::from_str_radix(w.trim().trim_start_matches("0x"), 16) == Ok(eip))
        }) {
            let ranges: Vec<(u32, u32, Option<u32>)> = compiled
                .buffer
                .get_srclocs_sorted()
                .iter()
                .map(|l| (l.start, l.end, (!l.loc.is_default()).then(|| l.loc.bits())))
                .collect();
            let (per, unattr, total) = count_host_insns(compiled.code_buffer(), &ranges, |k| {
                locs_of.get(k as usize).map(|x| x.0)
            });
            eprintln!(
                "COUNTS block {eip:08x} host_insns {total} bytes {}",
                compiled.code_buffer().len()
            );
            let mut seen: std::collections::HashMap<u32, u32> = Default::default();
            for i in insns {
                *seen.entry(i.ip32()).or_default() += 1;
            }
            for i in insns {
                let n = per.get(&i.ip32()).copied().unwrap_or(0) as f64 / seen[&i.ip32()] as f64;
                eprintln!("COUNTS g {:08x} {:?} {n:.2}", i.ip32(), i.code());
            }
            eprintln!("COUNTS unattributed {unattr}");
        }
        if !compiled.buffer.relocs().is_empty() {
            return Err(ExecError::Host(format!(
                "block at 0x{eip:08x} needs relocations"
            )));
        }
        let code = self.arena.install(compiled.code_buffer())?;
        self.code.host_bytes += compiled.code_buffer().len() as u64;
        self.code.guest_insns += insns.len() as u64;
        self.code.blocks += 1;
        if self.hw {
            let locs = compiled.buffer.get_srclocs_sorted();
            let mut sites: Vec<(usize, u32, crate::cpu::X87Fixup)> = compiled
                .buffer
                .traps()
                .iter()
                .filter_map(|t| {
                    let k = locs.partition_point(|l| l.end <= t.offset);
                    let l = locs.get(k).filter(|l| l.start <= t.offset && !l.loc.is_default())?;
                    let (eip, fx) = *locs_of.get(l.loc.bits() as usize)?;
                    Some((code as usize + t.offset as usize, eip, fx))
                })
                .collect();
            sites.sort_unstable_by_key(|s| s.0);
            self.trap_sites.extend(sites);
        }
        if let Some(f) = &mut self.perf_map {
            use std::io::Write;
            let len = compiled.code_buffer().len();
            let _ = writeln!(f, "{:x} {len:x} g{eip:08x}", code as usize);
            let _ = f.flush();
        }
        Ok(code)
    }
}

/// The signature of a chaining block (`tail` convention: `cpu -> (next, cpu)`), or of a
/// chaining stub (`(cpu, next) -> (next, cpu)`).
fn chained_sig(ptr: Type, stub: bool) -> Signature {
    let mut sig = Signature::new(CallConv::Tail);
    sig.params.push(AbiParam::new(ptr));
    if stub {
        sig.params.push(AbiParam::new(I32));
    }
    sig.returns.push(AbiParam::new(I32));
    sig.returns.push(AbiParam::new(ptr));
    sig
}

/// [`Lifter::shared_exit`]: return `next`; the slow way to `next` (hosted function, or found by
/// the dispatcher); chain to a `next` known at run time.
const EXIT_OUT: usize = 0;
const EXIT_SLOW: usize = 1;
const EXIT_DYN: usize = 2;

/// How a block exit being emitted goes on, with chaining ([`Lifter::leave`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// To the next block straight from the block table (a tail call; no host frame).
    Chain,
    /// Back to the host caller: a guest `ret`, whose address the call site that ran this
    /// callee as a host call (if any) compares with its own return address.
    Return,
    /// A guest call that pushed this return address: the callee runs as a host call.
    Call(u32),
}

pub(crate) struct Lifter<'a> {
    /// What the block's exit being emitted is (`cpu::EXIT_KINDS`), counted when `exit_stats`.
    exit_kind: u8,
    pub(crate) exit_stats: bool,
    /// Exits chain to the next block ([`chain_default`]); with `nest`, calls also run as host
    /// calls, at most `call_depth` deep.
    chain: bool,
    call_depth: u32,
    /// The chaining stubs' code ([`Translator::build_stub`]): the slow way on, and the slow way
    /// into a nested call.
    stubs: (usize, usize),
    /// How the next [`Lifter::leave`] goes on.
    exit_how: How,
    /// Calls run as host calls from their call sites (`RS3_CHAIN=nest`; else they, and
    /// returns, chain like jumps).
    nest: bool,
    /// The shared chaining exits made so far ([`Lifter::shared_exit`]).
    chain_exits: [Option<cranelift_codegen::ir::Block>; 3],
    /// The kind of the region edges [`Lifter::edge`] hands out next, and the kind of each.
    edge_kind: u8,
    edge_kinds: std::collections::HashMap<cranelift_codegen::ir::Block, u8>,
    pub(crate) b: FunctionBuilder<'a>,
    pub(crate) cpu: Value,
    pub(crate) ptr: Type,
    mem_base: Value,
    page_map: Value,
    pub(crate) call_conv: CallConv,
    /// The instruction being lifted writes only arithmetic flags that nothing reads before
    /// they are overwritten ([`dead_flags`]): `alu` may skip computing them.
    flags_dead: bool,
    /// The arithmetic flags (EFLAGS bits) read after this instruction before being written
    /// again: inline flag code computes only these.
    flags_live: u32,
    /// The next instruction is a `jcc` that is the only reader of this instruction's flags
    /// ([`fuses_with_next`]): a compare may leave them uncomputed for [`Lifter::cond`].
    fuse_next: bool,
    /// The compare the next `jcc` tests, when [`Lifter::fuse_next`] let it skip its flags.
    fused: Option<Fused>,
    /// The instruction being lifted is not the block's last (a `jcc` then falls through
    /// inside the block).
    more_follows: bool,
    /// The guest GPRs (0..8) and EFLAGS (8) as Cranelift variables: those the block uses
    /// ([`reg_sets`]) are loaded at entry, kept in host registers, and the ones it writes are
    /// stored back before every exit and every helper call that gets the `Cpu` pointer
    /// ([`Lifter::flush_regs`]), and reloaded after such a call. Registers the block doesn't use
    /// are accessed in memory as before.
    regs: Vec<Variable>,
    /// Which of the 9 the block reads or writes (has a variable), and writes.
    used: [bool; 9],
    written: [bool; 9],
    /// The block's one page-fault exit (params: guest EIP, address, write), shared by every
    /// memory access so the register write-back exists once ([`Lifter::finish_faults`]).
    fault_exit: Option<cranelift_codegen::ir::Block>,
    /// Guest accesses unchecked (the MMU checks them; see `hwfault`). Then register variables
    /// are write-through (phase 5): every write also stores to `Cpu`, so its state is exact at
    /// any fault, while reads come from the variables instead of reloading.
    hw: bool,
    /// What this point of the translation knows about the x87 state (`x87::Cache`).
    pub(crate) x87: crate::x87::Cache,
    /// The instructions to lift with the helper call ([`Translator::force_slow`]).
    slow_sites: &'a std::collections::HashSet<u32>,
    /// With MMU checks: the source locations handed to Cranelift are indices into this, each
    /// a guest instruction and the x87 state still pending there ([`Lifter::refresh_loc`]).
    locs: Vec<(u32, crate::cpu::X87Fixup)>,
    /// The guest instruction being lifted.
    cur_eip: u32,
    /// MMX integer ops use the old `Cpu` helper ([`Translator::set_mmx_legacy`]).
    pub(crate) mmx_legacy: bool,
    /// SSE instructions use the old `Cpu` helper ([`Translator::set_sse_legacy`]).
    pub(crate) sse_legacy: bool,
    /// Short `rep movs`/`rep stos` runs are lowered inline ([`Translator::set_string_inline`]).
    pub(crate) string_inline: bool,
    /// With `hw`: only ESP and EBP are write-through; the other registers are stored at exits
    /// and helper calls as without MMU checks, so at a fault they hold the value of the last
    /// such store. ESP stays exact so an exception record lands below the live stack, and EBP
    /// so a handler unwinding to its frame finds it ([`Translator::set_fast_regs`]).
    pub(crate) fast_regs: bool,
    /// Guard-light SSE arithmetic ([`Translator::set_sse_fast`]).
    pub(crate) sse_fast: crate::sse::Fast,
    /// x87 compare-and-branch fusion ([`X87Fuse`]).
    x87_fuse: X87Fuse,
    /// The instruction being lifted is a compare that fuses ([`x87_fuse_at`]): the address of
    /// its jcc, and the outcomes (a [`X87Outcomes`] mask) for which that jcc is taken.
    pub(crate) x87_next: Option<(u32, u8)>,
    /// The fused compare's branch condition (an `I8`), for the jcc at that address.
    pub(crate) x87_branch: Option<(u32, Value)>,
    /// Sites fused in this translation (for [`CodeStats::x87_fused`]).
    pub(crate) x87_fused: u64,
    /// The control word is [`SPEC_CW`] here (guarded, and nothing since changed it): x87
    /// instructions are lifted specialised ([`X87Spec`]).
    pub(crate) spec: bool,
    /// Check mode: each specialised instruction checks the control word too.
    pub(crate) spec_check: bool,
    /// Test hook: `fldcw` does not end a specialised run.
    pub(crate) spec_plant: bool,
    /// Instructions specialised and guards emitted in this translation (for [`CodeStats`]).
    pub(crate) x87_spec_sites: u64,
    spec_guards: u64,
}

/// The GPRs (index 0..8, x86 order) and EFLAGS (8) a block's instructions read or write, and
/// those they write (explicit and implicit operands, memory address registers, flags).
pub(crate) fn reg_sets(insns: &[Instruction]) -> ([bool; 9], [bool; 9]) {
    use iced_x86::{InstructionInfoFactory, OpAccess};
    let mut used = [false; 9];
    let mut written = [false; 9];
    let mut f = InstructionInfoFactory::new();
    for i in insns {
        let info = f.info(i);
        for r in info.used_registers() {
            let full = r.register().full_register32();
            let k = match full {
                Register::EAX => 0,
                Register::ECX => 1,
                Register::EDX => 2,
                Register::EBX => 3,
                Register::ESP => 4,
                Register::EBP => 5,
                Register::ESI => 6,
                Register::EDI => 7,
                _ => continue,
            };
            used[k] = true;
            if !matches!(r.access(), OpAccess::Read | OpAccess::CondRead | OpAccess::NoMemAccess) {
                written[k] = true;
            }
        }
        if i.rflags_read() != 0 || i.rflags_modified() != 0 {
            used[8] = true;
        }
        if i.rflags_modified() != 0 {
            written[8] = true;
        }
    }
    (used, written)
}

/// x86's arithmetic flags in iced's `RflagsBits`.
const ARITH_FLAGS: u32 = iced_x86::RflagsBits::OF
    | iced_x86::RflagsBits::SF
    | iced_x86::RflagsBits::ZF
    | iced_x86::RflagsBits::AF
    | iced_x86::RflagsBits::CF
    | iced_x86::RflagsBits::PF;

/// Shifts and rotates leave the flags alone when their (masked) count is 0, so one whose
/// count is in a register, or an immediate that masks to 0, may not overwrite them. So do
/// REP CMPS/SCAS when ECX is 0 (code that clears a register, compares and branches relies on it).
fn may_keep_flags(i: &Instruction) -> bool {
    use Mnemonic as M;
    if (i.has_rep_prefix() || i.has_repe_prefix() || i.has_repne_prefix())
        && matches!(
            i.mnemonic(),
            M::Cmpsb | M::Cmpsw | M::Cmpsd | M::Scasb | M::Scasw | M::Scasd
        )
    {
        return true;
    }
    if !matches!(
        i.mnemonic(),
        M::Shl | M::Sal | M::Shr | M::Sar | M::Rol | M::Ror | M::Rcl | M::Rcr | M::Shld | M::Shrd
    ) {
        return false;
    }
    let last = i.op_count() - 1;
    match i.op_kind(last) {
        OpKind::Immediate8 => i.immediate8() & 31 == 0,
        _ => true,
    }
}

/// A `jcc` (not `jecxz`/`loop`) with a direct target: the block goes on after it.
fn continues_past(i: &Instruction) -> bool {
    i.flow_control() == FlowControl::ConditionalBranch
        && i.op_kind(0) == OpKind::NearBranch32
        && i.condition_code() != ConditionCode::None
}

/// A `cmp`, `sub` or logic op whose flags only the next instruction, a `jcc`, reads:
/// [`Lifter::cond`] tests its operands directly instead of the flags word.
#[derive(Clone, Copy)]
pub(crate) struct Fused {
    o: u32,
    /// The operands and result, zero-extended `bits`-wide.
    x: Value,
    y: Value,
    r: Value,
    bits: u32,
}

/// Whether instruction `k` of `insns` may fuse with the `jcc` after it: no flag it writes is
/// read after that `jcc` (`live`: [`flag_liveness_out`] of `insns`). `RS3_FUSE_JCC=0`: never.
fn fuses_with_next(insns: &[Instruction], live: &[u32], k: usize) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("RS3_FUSE_JCC").as_deref() != Ok("0")) {
        return false;
    }
    let (Some(i), Some(next)) = (insns.get(k), insns.get(k + 1)) else {
        return false;
    };
    matches!(
        i.mnemonic(),
        Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Sub | Mnemonic::And | Mnemonic::Or | Mnemonic::Xor
    ) && next.is_jcc_short_or_near()
        && live[k + 1] & i.rflags_modified() & ARITH_FLAGS == 0
}

/// The outcomes of an x87 compare as bits of a mask: ST0 > operand, <, =, unordered.
pub(crate) struct X87Outcomes;

impl X87Outcomes {
    pub(crate) const GT: u8 = 1;
    pub(crate) const LT: u8 = 2;
    pub(crate) const EQ: u8 = 4;
    pub(crate) const UN: u8 = 8;
}

/// How a fused compare's operands decide its jcc: always, never, or a float compare
/// (`ST0 cc operand`) taken exactly for the outcomes in `mask`.
pub(crate) fn x87_outcome_cc(
    mask: u8,
) -> Result<cranelift_codegen::ir::condcodes::FloatCC, bool> {
    use X87Outcomes as O;
    use cranelift_codegen::ir::condcodes::FloatCC as F;
    const GT: u8 = O::GT;
    const LT: u8 = O::LT;
    const EQ: u8 = O::EQ;
    const UN: u8 = O::UN;
    Ok(match mask & 15 {
        0 => return Err(false),
        15 => return Err(true),
        GT => F::GreaterThan,
        LT => F::LessThan,
        EQ => F::Equal,
        UN => F::Unordered,
        m if m == GT | LT => F::OrderedNotEqual,
        m if m == GT | EQ => F::GreaterThanOrEqual,
        m if m == GT | UN => F::UnorderedOrGreaterThan,
        m if m == LT | EQ => F::LessThanOrEqual,
        m if m == LT | UN => F::UnorderedOrLessThan,
        m if m == EQ | UN => F::UnorderedOrEqual,
        m if m == GT | LT | EQ => F::Ordered,
        m if m == GT | LT | UN => F::NotEqual,
        m if m == GT | EQ | UN => F::UnorderedOrGreaterThanOrEqual,
        _ => F::UnorderedOrLessThanOrEqual, // LT | EQ | UN
    })
}

/// The tail of a fusable x87 compare: `test ah, imm` (condition bits only) or `sahf`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum X87Tail {
    Test(u8),
    Sahf,
}

/// The outcomes for which `jcc cc` after `fnstsw ax` and `tail` is taken (an [`X87Outcomes`]
/// mask), or `None` when the condition reads a flag the tail leaves unknown (`sahf` copies
/// AH's busy and TOP bits into SF and AF). With `plant` (a test hook) C0 is dropped from AH
/// for a `test` tail.
pub(crate) fn x87_taken_mask(tail: X87Tail, cc: ConditionCode, plant: bool) -> Option<u8> {
    use ConditionCode as C;
    // C3 C2 C0 per outcome, as AH holds them (C0 bit 0, C2 bit 2, C3 bit 6).
    let ah_of = [
        (X87Outcomes::GT, 0x00u8),
        (X87Outcomes::LT, 0x01),
        (X87Outcomes::EQ, 0x40),
        (X87Outcomes::UN, 0x45),
    ];
    if let X87Tail::Sahf = tail
        && !matches!(cc, C::e | C::ne | C::b | C::ae | C::be | C::a | C::p | C::np)
    {
        return None;
    }
    let mut mask = 0;
    for (o, ah) in ah_of {
        // (CF, ZF, SF, OF, PF) after the tail.
        let (cf, zf, sf, of, pf) = match tail {
            X87Tail::Test(imm) => {
                let ah = if plant { ah & !0x01 } else { ah };
                let r = ah & imm;
                (false, r == 0, r & 0x80 != 0, false, r.count_ones() % 2 == 0)
            }
            X87Tail::Sahf => (ah & 0x01 != 0, ah & 0x40 != 0, false, false, ah & 0x04 != 0),
        };
        let taken = match cc {
            C::o => of,
            C::no => !of,
            C::b => cf,
            C::ae => !cf,
            C::e => zf,
            C::ne => !zf,
            C::be => cf || zf,
            C::a => !cf && !zf,
            C::s => sf,
            C::ns => !sf,
            C::p => pf,
            C::np => !pf,
            C::l => sf != of,
            C::ge => sf == of,
            C::le => zf || sf != of,
            C::g => !zf && sf == of,
            C::None => return None,
        };
        if taken {
            mask |= o;
        }
    }
    Some(mask)
}

/// Whether instruction `k` of `insns` starts the exact x87 pattern [`X87Fuse`] fuses: an
/// `fcom`/`fcomp`/`fcompp`/`fucom`/`fucomp`/`fucompp`/`ftst`, `fnstsw ax` (or `fstsw ax`, which
/// decodes as `wait` then `fnstsw ax`; `wait` is a no-op here), `test ah, imm` with only
/// condition bits in `imm`, or `sahf`, then a `jcc` with a direct target, all in `insns`. Gives the jcc's address and its taken mask
/// ([`x87_taken_mask`]). `mode`: the fusion mode and the test hook.
pub(crate) fn x87_fuse_at(insns: &[Instruction], k: usize, mode: (X87Fuse, bool)) -> Option<(u32, u8)> {
    use Mnemonic as M;
    if mode.0 == X87Fuse::Off {
        return None;
    }
    // `fstsw ax` is `wait` + `fnstsw ax`.
    let waits = usize::from(insns.get(k + 1)?.mnemonic() == M::Wait);
    let c = insns.get(k)?;
    let [s, t, j] = insns.get(k + 1 + waits..k + 4 + waits)? else {
        return None;
    };
    if !matches!(
        c.mnemonic(),
        M::Fcom | M::Fcomp | M::Fcompp | M::Fucom | M::Fucomp | M::Fucompp | M::Ftst
    ) {
        return None;
    }
    if !matches!(s.mnemonic(), M::Fnstsw | M::Fstsw)
        || s.op_kind(0) != OpKind::Register
        || s.op0_register() != Register::AX
    {
        return None;
    }
    let tail = match t.mnemonic() {
        M::Sahf => X87Tail::Sahf,
        M::Test
            if t.op_kind(0) == OpKind::Register
                && t.op0_register() == Register::AH
                && t.op_kind(1) == OpKind::Immediate8
                && t.immediate8() != 0
                && t.immediate8() & !0x45 == 0 =>
        {
            X87Tail::Test(t.immediate8())
        }
        _ => return None,
    };
    if !continues_past(j) {
        return None;
    }
    let mask = x87_taken_mask(tail, j.condition_code(), mode.1)?;
    Some((j.ip32(), mask))
}

/// For each instruction of a block: true when none of the arithmetic flags it writes is read
/// before being overwritten. Flags are live at the end of the block and at every instruction
/// that is not a plain fall-through (the block may end there).
#[cfg(test)]
pub(crate) fn dead_flags(insns: &[Instruction]) -> Vec<bool> {
    flag_liveness(insns)
        .into_iter()
        .zip(insns)
        .map(|(live, i)| {
            let w = i.rflags_modified() & ARITH_FLAGS;
            w != 0 && w & live == 0
        })
        .collect()
}

/// For each instruction, the arithmetic flags (iced bits) read after it before being written
/// again; everything is live at the block's end.
#[cfg(test)]
pub(crate) fn flag_liveness(insns: &[Instruction]) -> Vec<u32> {
    let last = insns.last().map_or(ARITH_FLAGS, exit_live);
    flag_liveness_out(insns, last, None)
}

/// [`flag_liveness`] for a translation of `insns` read from `mem`: flags live where it leaves
/// for a known address are those that code reads first ([`entry_live`]).
fn flag_liveness_in(mem: &GuestMemory, insns: &[Instruction]) -> Vec<u32> {
    let last = insns.last().map_or(ARITH_FLAGS, |i| leaves_live(Some(mem), i, true));
    flag_liveness_out(insns, last, Some(mem))
}

/// The flags live where `i` leaves the translation: [`exit_live`], or with `mem`, for a
/// branch (or, when `last`, a fall-through) to a known address, the flags the code there reads
/// before writing them.
fn leaves_live(mem: Option<&GuestMemory>, i: &Instruction, last: bool) -> u32 {
    let abi = exit_live(i);
    let Some(mem) = mem.filter(|_| abi != 0 && entry_liveness()) else {
        return abi;
    };
    let targets: &[u32] = match i.flow_control() {
        FlowControl::ConditionalBranch if continues_past(i) && last => {
            &[i.near_branch32(), i.next_ip32()]
        }
        FlowControl::ConditionalBranch if continues_past(i) => &[i.near_branch32()],
        FlowControl::UnconditionalBranch if i.op_kind(0) == OpKind::NearBranch32 => {
            &[i.near_branch32()]
        }
        FlowControl::Next if last => &[i.next_ip32()],
        _ => return abi,
    };
    targets.iter().fold(0, |a, &t| a | entry_live(mem, t))
}

/// Whether exits to known code use [`entry_live`] (`RS3_ENTRY_LIVENESS=0`: all flags live).
fn entry_liveness() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_ENTRY_LIVENESS").as_deref() != Ok("0"))
}

/// The arithmetic flags (iced bits) the block at `t` may read before writing them: those its
/// instructions read first, plus every one it does not write before it ends (its successors
/// may read them). All of them if it can't be decoded.
pub(crate) fn entry_live(mem: &GuestMemory, t: u32) -> u32 {
    let Ok(insns) = Translator::decode_basic(mem, t) else {
        return ARITH_FLAGS;
    };
    let (mut need, mut open) = (0, ARITH_FLAGS);
    for i in &insns {
        need |= i.rflags_read() & open;
        if exit_live(i) == 0 {
            // A call or ret: nothing after it reads them (the calling conventions).
            return need;
        }
        if !may_keep_flags(i) {
            open &= !(i.rflags_modified() & ARITH_FLAGS);
        }
        if open == 0 || i.flow_control() != FlowControl::Next {
            break;
        }
    }
    need | open
}

/// The arithmetic flags (iced bits) live where `i` leaves the translation: none at a `call` or
/// `ret`, where the calling conventions leave them undefined (no callee reads them on entry
/// and no caller after the call), and all of them elsewhere. `RS3_FLAGS_ABI=0`: all of them
/// everywhere (exact flags in `Cpu` after any call or return).
fn exit_live(i: &Instruction) -> u32 {
    static ABI: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let abi = *ABI.get_or_init(|| std::env::var("RS3_FLAGS_ABI").as_deref() != Ok("0"));
    if abi && matches!(i.mnemonic(), Mnemonic::Call | Mnemonic::Ret) {
        0
    } else {
        ARITH_FLAGS
    }
}

/// [`flag_liveness`] with `live_out` (iced bits) live after the block's last instruction
/// instead of every flag (its successors in a region read only those).
fn flag_liveness_out(insns: &[Instruction], live_out: u32, mem: Option<&GuestMemory>) -> Vec<u32> {
    let mut live = ARITH_FLAGS;
    let mut out = vec![0; insns.len()];
    let last = insns.len().saturating_sub(1);
    for (k, i) in insns.iter().enumerate().rev() {
        if k == last {
            live = live_out;
        } else if i.flow_control() != FlowControl::Next {
            live |= leaves_live(mem, i, false);
        }
        out[k] = live;
        let w = i.rflags_modified() & ARITH_FLAGS;
        let kills = if may_keep_flags(i) { 0 } else { w };
        live = (live & !kills) | (i.rflags_read() & ARITH_FLAGS);
    }
    out
}

/// The most elements a `rep movs`/`rep stos` may have for its inline element loop; longer
/// runs go to the helper, which copies a page at a time.
const REP_INLINE_MAX: i64 = 16;

/// Whether blocks count their exits by kind (`RS3_EXIT_STATS=1`; a diagnosis, off by default).
fn exit_stats() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_EXIT_STATS").as_deref() == Ok("1"))
}

/// Whether the dispatch loop runs hosted calls itself (`RS3_HOST_INLINE=0`: they go back
/// through `Machine::run`, as before).
fn host_inline() -> bool {
    std::env::var("RS3_HOST_INLINE").as_deref() != Ok("0")
}

/// Whether calls into small leaves are spliced into their callers (`RS3_LEAF_CALLS=0`: no).
fn leaf_calls() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_LEAF_CALLS").as_deref() != Ok("0"))
}

/// The most instructions a leaf callee spliced into its caller may have.
const LEAF_INSNS: usize = 16;

/// The instructions of `call`'s target when it is a small straight-line leaf: at most
/// [`LEAF_INSNS`], ending in a near `ret`, with no other control flow (accessors such as
/// `FArray::Num`, small math such as `FPlane::PlaneDot`).
fn leaf_callee(mem: &GuestMemory, call: &Instruction) -> Option<Vec<Instruction>> {
    let t = call_target(mem, call)?;
    let insns = Translator::decode_basic(mem, t).ok()?;
    let last = insns.last()?;
    (insns.len() <= LEAF_INSNS && last.mnemonic() == Mnemonic::Ret).then_some(insns)
}

/// What replaces a call to the CRT's `_ftol` (see [`crate::ftol`]): `fisttp qword [esp-8];
/// mov eax, [esp-8]; mov edx, [esp-4]; ret` (a spliced leaf; the lifter does `fisttp` inline).
/// Our own code.
const FTOL_LEAF: [u8; 17] = [
    0xdd, 0x4c, 0x24, 0xf8, // fisttp qword ptr [esp-8]
    0x8b, 0x44, 0x24, 0xf8, // mov eax, [esp-8]
    0x8b, 0x54, 0x24, 0xfc, // mov edx, [esp-4]
    0xc3, // ret
    0x90, 0x90, 0x90, 0x90, // (decoding stops at the ret)
];

/// The inline truncation to splice for `call`, when its target is a copy of the CRT's `_ftol`
/// named in `sites` ([`crate::ftol`]).
fn ftol_leaf(
    mem: &GuestMemory,
    call: &Instruction,
    sites: &std::collections::HashSet<u32>,
) -> Option<Vec<Instruction>> {
    let t = call_target(mem, call)?;
    if !sites.contains(&t) {
        return None;
    }
    let mut d = Decoder::with_ip(32, &FTOL_LEAF, u64::from(t), DecoderOptions::NONE);
    let mut out = Vec::new();
    while d.can_decode() {
        let i = d.decode();
        let ret = i.mnemonic() == Mnemonic::Ret;
        out.push(i);
        if ret {
            break;
        }
    }
    Some(out)
}

/// Whether the function at `t` is a small leaf that may join its callers' regions: at most
/// 32 instructions in at most 8 blocks reached through direct branches, no calls, and every
/// way out a near `ret` (accessors with a test or two, such as `UViewport::IsLit`).
fn small_leaf_fn(mem: &GuestMemory, t: u32) -> bool {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let limit = *LIMIT.get_or_init(|| {
        std::env::var("RS3_LEAF_FN_INSNS").ok().and_then(|v| v.parse().ok()).unwrap_or(32)
    });
    let mut seen = std::collections::HashSet::new();
    let mut work = vec![t];
    let mut total = 0;
    while let Some(at) = work.pop() {
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > 8 {
            return false;
        }
        let Ok(insns) = Translator::decode_basic(mem, at) else { return false };
        total += insns.len();
        if total > limit {
            return false;
        }
        let last = insns.last().expect("a decoded block has instructions");
        match last.flow_control() {
            FlowControl::ConditionalBranch if continues_past(last) => {
                work.push(last.near_branch32());
                work.push(last.next_ip32());
            }
            FlowControl::UnconditionalBranch if last.op_kind(0) == OpKind::NearBranch32 => {
                work.push(last.near_branch32());
            }
            FlowControl::Next => work.push(last.next_ip32()),
            FlowControl::Return if last.mnemonic() == Mnemonic::Ret => {}
            _ => return false,
        }
    }
    true
}

/// Whether regions follow calls (`RS3_REGION_CALLS=1`).
fn region_calls() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("RS3_REGION_CALLS").as_deref() == Ok("1"))
}

/// Where a `call` goes, when known at translate time: a direct target, or the pointer an
/// absolute memory operand holds now (an import table entry; checked again when the call
/// runs). Host-function thunks are never translated, so they are not a target.
fn call_target(mem: &GuestMemory, i: &Instruction) -> Option<u32> {
    let t = match i.op_kind(0) {
        OpKind::NearBranch32 => i.near_branch32(),
        OpKind::Memory
            if i.memory_base() == Register::None
                && i.memory_index() == Register::None
                && matches!(i.memory_size(), MemorySize::UInt32 | MemorySize::DwordOffset) =>
        {
            let mut b = [0u8; 4];
            mem.read_bytes(i.memory_displacement32(), &mut b).ok()?;
            u32::from_le_bytes(b)
        }
        _ => return None,
    };
    (!(crate::THUNK_BASE..crate::THUNK_END).contains(&t)).then_some(t)
}

/// The arithmetic flags (iced bits) each block of a region must leave in place: those its
/// successors inside the region read before writing, and all of them where it can leave the
/// region (calls, returns, indirect jumps, branches out).
fn region_live_out(
    mem: &GuestMemory,
    region: &[(u32, Vec<Instruction>)],
) -> std::collections::HashMap<u32, u32> {
    use std::collections::HashMap;
    let succs: HashMap<u32, (Vec<u32>, u32)> = region
        .iter()
        .map(|(at, insns)| {
            let last = insns.last().expect("a decoded block has instructions");
            // Successors in the region, and the flags live where the block leaves it.
            let (s, leaves) = match last.flow_control() {
                FlowControl::ConditionalBranch if continues_past(last) => {
                    (vec![last.near_branch32(), last.next_ip32()], 0)
                }
                FlowControl::UnconditionalBranch if last.op_kind(0) == OpKind::NearBranch32 => {
                    (vec![last.near_branch32()], 0)
                }
                FlowControl::Next => (vec![last.next_ip32()], 0),
                _ => (Vec::new(), exit_live(last)),
            };
            (*at, (s, leaves))
        })
        .collect();
    let blocks: HashMap<u32, &Vec<Instruction>> = region.iter().map(|(a, b)| (*a, b)).collect();
    let mut live_in: HashMap<u32, u32> = region.iter().map(|(a, _)| (*a, 0)).collect();
    let mut live_out: HashMap<u32, u32> = HashMap::new();
    loop {
        let mut changed = false;
        for (at, insns) in region {
            let (s, leaves) = &succs[at];
            let mut out = *leaves;
            for t in s {
                out |= match live_in.get(t) {
                    Some(&v) => v,
                    None if entry_liveness() => entry_live(mem, *t),
                    None => ARITH_FLAGS,
                };
            }
            live_out.insert(*at, out);
            let first = flag_liveness_out(blocks[at], out, Some(mem));
            // Live before the first instruction: what it reads, plus what lives past it.
            let i0 = &insns[0];
            let w = i0.rflags_modified() & ARITH_FLAGS;
            let kills = if may_keep_flags(i0) { 0 } else { w };
            let inn = (first[0] & !kills) | (i0.rflags_read() & ARITH_FLAGS);
            if live_in[at] != inn {
                live_in.insert(*at, inn);
                changed = true;
            }
        }
        if !changed {
            return live_out;
        }
    }
}

/// iced `RflagsBits` (arithmetic flags) as EFLAGS bits.
fn eflags_of(iced: u32) -> u32 {
    use iced_x86::RflagsBits as R;
    [
        (R::OF, flag::OF),
        (R::SF, flag::SF),
        (R::ZF, flag::ZF),
        (R::AF, flag::AF),
        (R::CF, flag::CF),
        (R::PF, flag::PF),
    ]
    .iter()
    .filter(|(r, _)| iced & r != 0)
    .fold(0, |m, (_, e)| m | e)
}

/// (byte offset of the register in `Cpu`, width in bits)
fn gpr_loc(r: Register) -> Option<(i32, u32)> {
    use Register::*;
    let idx = |x: Register| -> i32 {
        match x {
            EAX | AX | AL => 0,
            ECX | CX | CL => 1,
            EDX | DX | DL => 2,
            EBX | BX | BL => 3,
            ESP | SP => 4,
            EBP | BP => 5,
            ESI | SI => 6,
            EDI | DI => 7,
            _ => -1,
        }
    };
    let (base, bits) = match r {
        AH => return Some((off::GPR + 1, 8)),
        CH => return Some((off::GPR + 4 + 1, 8)),
        DH => return Some((off::GPR + 8 + 1, 8)),
        BH => return Some((off::GPR + 12 + 1, 8)),
        AL | CL | DL | BL => (idx(r), 8),
        AX | CX | DX | BX | SP | BP | SI | DI => (idx(r), 16),
        EAX | ECX | EDX | EBX | ESP | EBP | ESI | EDI => (idx(r), 32),
        _ => return Option::None,
    };
    Some((off::GPR + 4 * base, bits))
}

fn ty(bits: u32) -> Type {
    match bits {
        8 => I8,
        16 => I16,
        _ => I32,
    }
}

impl Lifter<'_> {
    pub(crate) fn unsupported(i: &Instruction) -> ExecError {
        ExecError::Unsupported {
            eip: i.ip32(),
            mnemonic: format!("{:?}", i.mnemonic()),
        }
    }

    pub(crate) fn iconst(&mut self, v: u32) -> Value {
        self.b.ins().iconst(I32, i64::from(v as i32))
    }

    /// The register variable holding the `Cpu` byte at `offset`, and the byte's position in
    /// it: GPRs (including AL/AH/AX views) and EFLAGS live in variables.
    fn reg_at(offset: i32) -> Option<(usize, i32)> {
        if (off::GPR..off::GPR + 32).contains(&offset) {
            let rel = offset - off::GPR;
            Some(((rel / 4) as usize, rel % 4))
        } else if (off::FLAGS..off::FLAGS + 4).contains(&offset) {
            Some((8, offset - off::FLAGS))
        } else {
            None
        }
    }

    fn reg_offset(k: usize) -> i32 {
        if k < 8 { off::GPR + 4 * k as i32 } else { off::FLAGS }
    }

    fn init_regs(&mut self) {
        for _ in 0..9 {
            let v = self.b.declare_var(I32);
            self.regs.push(v);
        }
        self.reload_regs();
    }

    /// Loads the block's register variables from `Cpu` (block entry, after a helper call).
    fn reload_regs(&mut self) {
        for k in 0..9 {
            if !self.used[k] {
                continue;
            }
            let v = self
                .b
                .ins()
                .load(I32, MemFlagsData::trusted(), self.cpu, Self::reg_offset(k));
            self.b.def_var(self.regs[k], v);
        }
    }

    /// Stores the registers the block writes back to `Cpu` (before an exit or a helper call).
    /// Write-through variables are always stored already.
    pub(crate) fn flush_regs(&mut self) {
        if self.hw && !self.fast_regs {
            return;
        }
        for k in 0..9 {
            if !self.written[k] || self.write_through(k) {
                continue;
            }
            let v = self.b.use_var(self.regs[k]);
            self.b
                .ins()
                .store(MemFlagsData::trusted(), v, self.cpu, Self::reg_offset(k));
        }
    }

    /// Whether a write to register variable `k` also stores to `Cpu` at once: every register
    /// with MMU checks, or only ESP (4) and EBP (5) with fast registers.
    fn write_through(&self, k: usize) -> bool {
        self.hw && (!self.fast_regs || k == 4 || k == 5)
    }

    pub(crate) fn load_cpu(&mut self, t: Type, offset: i32) -> Value {
        if let Some((k, byte)) = Self::reg_at(offset).filter(|&(k, _)| self.used[k]) {
            let v = self.b.use_var(self.regs[k]);
            let v = if byte == 0 {
                v
            } else {
                self.b.ins().ushr_imm_u(v, i64::from(byte * 8))
            };
            return if t == I32 { v } else { self.b.ins().ireduce(t, v) };
        }
        self.b
            .ins()
            .load(t, MemFlagsData::trusted(), self.cpu, offset)
    }

    pub(crate) fn store_cpu(&mut self, v: Value, offset: i32) {
        if let Some((k, byte)) = Self::reg_at(offset).filter(|&(k, _)| self.used[k]) {
            // A register written outside what iced reported would be lost at the flush.
            debug_assert!(self.written[k], "write to register {k} not in the block's write set");
            let t = self.b.func.dfg.value_type(v);
            let new = if t == I32 && byte == 0 {
                v
            } else {
                let bits = t.bits();
                let old = self.b.use_var(self.regs[k]);
                let mask = (((1u64 << bits) - 1) as u32) << (byte * 8);
                let kept = self.b.ins().band_imm_s(old, i64::from(!mask));
                let wide = self.b.ins().uextend(I32, v);
                let moved = if byte == 0 {
                    wide
                } else {
                    self.b.ins().ishl_imm_u(wide, i64::from(byte * 8))
                };
                self.b.ins().bor(kept, moved)
            };
            self.b.def_var(self.regs[k], new);
            if self.write_through(k) {
                self.b
                    .ins()
                    .store(MemFlagsData::trusted(), new, self.cpu, Self::reg_offset(k));
            }
            return;
        }
        self.b
            .ins()
            .store(MemFlagsData::trusted(), v, self.cpu, offset);
    }

    /// Starts guest instruction `eip`: guest accesses lifted from here on are attributed to it.
    /// The guest instruction being lifted.
    pub(crate) fn eip(&self) -> u32 {
        self.cur_eip
    }

    /// Whether the instruction being lifted is one the dispatcher found the inline form
    /// unfit for ([`EXIT_REDO`]).
    pub(crate) fn slow_site(&self) -> bool {
        self.slow_sites.contains(&self.cur_eip)
    }

    pub(crate) fn mark(&mut self, eip: u32) {
        self.cur_eip = eip;
        self.refresh_loc();
    }

    /// Re-attributes what is emitted next to the current guest instruction with the x87 state
    /// pending now: with MMU checks the dispatcher learns both from the faulting host
    /// instruction's source location.
    pub(crate) fn refresh_loc(&mut self) {
        if !self.hw {
            return;
        }
        let here = (self.cur_eip, crate::x87::fixup(self));
        let k = match self.locs.iter().rposition(|l| *l == here) {
            Some(k) if k + 4 >= self.locs.len() => k,
            _ => {
                self.locs.push(here);
                self.locs.len() - 1
            }
        };
        self.b.set_srcloc(SourceLoc::new(k as u32));
    }

    pub(crate) fn gpr(&mut self, i: usize) -> Value {
        self.load_cpu(I32, off::GPR + 4 * i as i32)
    }

    pub(crate) fn set_gpr(&mut self, i: usize, v: Value) {
        self.store_cpu(v, off::GPR + 4 * i as i32);
    }

    pub(crate) fn read_reg(&mut self, r: Register, i: &Instruction) -> Result<Value, ExecError> {
        let (o, bits) = gpr_loc(r).ok_or_else(|| Self::unsupported(i))?;
        let v = self.load_cpu(ty(bits), o);
        Ok(if bits == 32 {
            v
        } else {
            self.b.ins().uextend(I32, v)
        })
    }

    pub(crate) fn write_reg(
        &mut self,
        r: Register,
        v: Value,
        i: &Instruction,
    ) -> Result<(), ExecError> {
        let (o, bits) = gpr_loc(r).ok_or_else(|| Self::unsupported(i))?;
        let v = if bits == 32 {
            v
        } else {
            self.b.ins().ireduce(ty(bits), v)
        };
        self.store_cpu(v, o);
        Ok(())
    }

    /// Effective address of the instruction's memory operand (including the FS base).
    pub(crate) fn ea(&mut self, i: &Instruction, with_segment: bool) -> Result<Value, ExecError> {
        let mut a = self.iconst(i.memory_displacement32());
        if i.memory_base() != Register::None {
            let base = self.read_reg(i.memory_base(), i)?;
            a = self.b.ins().iadd(a, base);
        }
        if i.memory_index() != Register::None {
            let idx = self.read_reg(i.memory_index(), i)?;
            let scaled = self
                .b
                .ins()
                .imul_imm_s(idx, i64::from(i.memory_index_scale()));
            a = self.b.ins().iadd(a, scaled);
        }
        if with_segment {
            match i.memory_segment() {
                Register::FS => {
                    let fs = self.load_cpu(I32, off::FS_BASE);
                    a = self.b.ins().iadd(a, fs);
                }
                Register::DS | Register::SS | Register::ES | Register::CS | Register::None => {}
                _ => return Err(Self::unsupported(i)),
            }
        }
        Ok(a)
    }

    /// Branches to a fault exit unless the page holding `addr` is mapped.
    fn check_page(&mut self, addr: Value, eip: u32, write: bool) {
        let page = self.b.ins().ushr_imm_u(addr, 12);
        let byte_idx = self.b.ins().ushr_imm_u(page, 3);
        let byte_idx = self.b.ins().uextend(self.ptr, byte_idx);
        let at = self.b.ins().iadd(self.page_map, byte_idx);
        let byte = self.b.ins().load(I8, MemFlagsData::trusted(), at, 0);
        let byte = self.b.ins().uextend(I32, byte);
        let bit = self.b.ins().band_imm_s(page, 7);
        let one = self.iconst(1);
        let m = self.b.ins().ishl(one, bit);
        let hit = self.b.ins().band(byte, m);
        let ok = self.b.create_block();
        let fault = match self.fault_exit {
            Some(f) => f,
            None => {
                let f = self.b.create_block();
                self.b.append_block_param(f, I32);
                self.b.append_block_param(f, I32);
                self.b.append_block_param(f, I32);
                self.b.append_block_param(f, I32);
                self.fault_exit = Some(f);
                f
            }
        };
        let e = self.iconst(eip);
        let w = self.iconst(write as u32);
        let fx = self.iconst(crate::x87::fixup(self).pack());
        self.b
            .ins()
            .brif(hit, ok, &[], fault, &[e.into(), addr.into(), w.into(), fx.into()]);
        self.b.switch_to_block(ok);
        self.b.seal_block(ok);
    }

    /// The block a branch from guest block `from` to guest `to` goes to: `to`'s block in the
    /// region (a backward branch first spends one hop of `cpu.chain_left`, leaving for the
    /// dispatcher when none are left), or an exit block that leaves for `to`.
    fn edge(
        &mut self,
        blocks: &std::collections::HashMap<u32, cranelift_codegen::ir::Block>,
        pending: &mut Vec<(cranelift_codegen::ir::Block, u32, Option<cranelift_codegen::ir::Block>)>,
        from: u32,
        to: u32,
    ) -> cranelift_codegen::ir::Block {
        let target = blocks.get(&to).copied();
        if let Some(t) = target
            && to > from
        {
            return t;
        }
        // Built after the current block is terminated ([`Lifter::emit_edges`]).
        let via = self.b.create_block();
        self.edge_kinds.insert(via, self.edge_kind);
        pending.push((via, to, target));
        via
    }

    /// Emits the exit and back-edge blocks [`Lifter::edge`] handed out.
    fn emit_edges(
        &mut self,
        pending: &mut Vec<(cranelift_codegen::ir::Block, u32, Option<cranelift_codegen::ir::Block>)>,
    ) {
        for (via, to, target) in pending.drain(..) {
            self.b.switch_to_block(via);
            self.exit_kind = self.edge_kinds.get(&via).copied().unwrap_or(7);
            let next = self.iconst(to);
            match target {
                Some(t) => {
                    let go = self.b.create_block();
                    let out = self.b.create_block();
                    let left = self.load_cpu(I32, off::CHAIN_LEFT);
                    self.b.ins().brif(left, go, &[], out, &[]);
                    self.b.switch_to_block(go);
                    let dec = self.b.ins().iadd_imm_s(left, -1);
                    self.store_cpu(dec, off::CHAIN_LEFT);
                    self.b.ins().jump(t, &[]);
                    self.b.switch_to_block(out);
                    self.leave(next);
                }
                None => self.leave(next),
            }
        }
    }

    /// Emits the shared page-fault exit, now that every access that jumps to it is lifted.
    fn finish_faults(&mut self) {
        let Some(f) = self.fault_exit.take() else {
            return;
        };
        self.b.switch_to_block(f);
        self.b.seal_block(f);
        let p = self.b.block_params(f).to_vec();
        self.store_cpu(p[1], off::FAULT_ADDR);
        self.store_cpu(p[2], off::FAULT_WRITE);
        self.store_cpu(p[3], off::FAULT_FIXUP);
        self.flush_regs();
        self.store_cpu(p[0], off::EIP);
        let c = self.iconst(EXIT_FAULT);
        self.ret(c);
    }

    /// The control-word guard at guest `eip`, where nothing of it has run yet: unless the
    /// control word is [`SPEC_CW`] ([`is_spec_cw`]), leaves with [`EXIT_SPEC`]. Past it, every
    /// 64th pass (by [`SPEC_TICK`]) counts TOP in the histogram at host address `top`.
    fn spec_guard(&mut self, eip: u32, top: usize) {
        let mf = MemFlagsData::trusted();
        let cw = self.b.ins().load(I16, mf, self.cpu, off::FPU_CW);
        let cw = self.b.ins().uextend(I32, cw);
        let cw = self.b.ins().band_imm_s(cw, i64::from(SPEC_CW_MASK));
        let ok = self.b.ins().icmp_imm_s(IntCC::Equal, cw, i64::from(SPEC_CW & SPEC_CW_MASK));
        let on = self.b.create_block();
        let leave = self.b.create_block();
        self.b.set_cold_block(leave);
        self.b.ins().brif(ok, on, &[], leave, &[]);
        self.b.switch_to_block(leave);
        self.b.seal_block(leave);
        self.exit_at(eip, EXIT_SPEC);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
        let tick = self
            .b
            .ins()
            .iconst(self.ptr, std::ptr::from_ref(&SPEC_TICK) as i64);
        let n = self.b.ins().load(I32, mf, tick, 0);
        let n = self.b.ins().iadd_imm_s(n, 1);
        self.b.ins().store(mf, n, tick, 0);
        let k = self.b.ins().band_imm_s(n, 63);
        let sample = self.b.create_block();
        let go = self.b.create_block();
        self.b.set_cold_block(sample);
        self.b.ins().brif(k, go, &[], sample, &[]);
        self.b.switch_to_block(sample);
        self.b.seal_block(sample);
        let t = self.b.ins().load(I8, mf, self.cpu, off::FPU_TOP);
        let t = self.b.ins().band_imm_s(t, 7);
        let t = self.b.ins().uextend(self.ptr, t);
        let t8 = self.b.ins().ishl_imm_u(t, 3);
        let base = self.b.ins().iconst(self.ptr, top as i64);
        let at = self.b.ins().iadd(base, t8);
        let c = self.b.ins().load(I64, mf, at, 0);
        let c = self.b.ins().iadd_imm_s(c, 1);
        self.b.ins().store(mf, c, at, 0);
        self.b.ins().jump(go, &[]);
        self.b.switch_to_block(go);
        self.b.seal_block(go);
        self.spec_guards += 1;
    }

    /// Stores `eip` into `cpu.eip` and returns `code` from the block.
    pub(crate) fn exit_at(&mut self, eip: u32, code: u32) {
        self.flush_regs();
        crate::x87::commit_exit(self);
        let e = self.iconst(eip);
        self.store_cpu(e, off::EIP);
        let c = self.iconst(code);
        self.ret(c);
    }

    /// Returns `next` from the block (with the `Cpu` pointer when chaining).
    fn ret(&mut self, next: Value) {
        if self.chain {
            self.b.ins().return_(&[next, self.cpu]);
        } else {
            self.b.ins().return_(&[next]);
        }
    }

    /// The host address of a guest access by translated code: checked against the page map,
    /// or (hardware checks) left to fault.
    pub(crate) fn host_addr(&mut self, addr: Value, bytes: u32, eip: u32, write: bool) -> Value {
        if self.hw {
            let a = self.b.ins().uextend(self.ptr, addr);
            return self.b.ins().iadd(self.mem_base, a);
        }
        self.host_addr_checked(addr, bytes, eip, write)
    }

    /// The host address of a guest range a helper will touch: always checked, since a fault
    /// in a helper is outside translated code and can't be recovered.
    pub(crate) fn host_addr_checked(
        &mut self,
        addr: Value,
        bytes: u32,
        eip: u32,
        write: bool,
    ) -> Value {
        self.check_page(addr, eip, write);
        if bytes > 1 {
            // The last byte's page only needs its own check when the access crosses into it.
            let low = self.b.ins().band_imm_s(addr, 0xFFF);
            let crosses =
                self.b
                    .ins()
                    .icmp_imm_s(IntCC::UnsignedGreaterThan, low, i64::from(0x1000 - bytes));
            let second = self.b.create_block();
            let done = self.b.create_block();
            self.b.ins().brif(crosses, second, &[], done, &[]);
            self.b.switch_to_block(second);
            self.b.seal_block(second);
            let last = self.b.ins().iadd_imm_s(addr, i64::from(bytes - 1));
            self.check_page(last, eip, write);
            self.b.ins().jump(done, &[]);
            self.b.switch_to_block(done);
            self.b.seal_block(done);
        }
        let a = self.b.ins().uextend(self.ptr, addr);
        self.b.ins().iadd(self.mem_base, a)
    }

    pub(crate) fn load_mem(&mut self, addr: Value, bits: u32, eip: u32) -> Value {
        let p = self.host_addr(addr, bits / 8, eip, false);
        let v = self.b.ins().load(ty(bits), MemFlagsData::new(), p, 0);
        if bits == 32 {
            v
        } else {
            self.b.ins().uextend(I32, v)
        }
    }

    /// Loads a value of type `t` (x87 float operands).
    pub(crate) fn load_mem_ty(&mut self, addr: Value, t: Type, eip: u32) -> Value {
        let p = self.host_addr(addr, t.bytes(), eip, false);
        self.b.ins().load(t, MemFlagsData::new(), p, 0)
    }

    /// Loads a 64-bit value (x87 m64 operands).
    pub(crate) fn load_mem64(&mut self, addr: Value, eip: u32) -> Value {
        let p = self.host_addr(addr, 8, eip, false);
        self.b.ins().load(I64, MemFlagsData::new(), p, 0)
    }

    pub(crate) fn store_mem64(&mut self, addr: Value, v: Value, eip: u32) {
        let p = self.host_addr(addr, 8, eip, true);
        self.b.ins().store(MemFlagsData::new(), v, p, 0);
    }

    pub(crate) fn store_mem(&mut self, addr: Value, v: Value, bits: u32, eip: u32) {
        let p = self.host_addr(addr, bits / 8, eip, true);
        let v = if bits == 32 {
            v
        } else {
            self.b.ins().ireduce(ty(bits), v)
        };
        self.b.ins().store(MemFlagsData::new(), v, p, 0);
    }

    fn op_bits(i: &Instruction, n: u32) -> u32 {
        match i.op_kind(n) {
            OpKind::Register => gpr_loc(i.op_register(n)).map_or(32, |l| l.1),
            OpKind::Memory => (i.memory_size().size() * 8) as u32,
            OpKind::Immediate8 => 8,
            OpKind::Immediate16 | OpKind::Immediate8to16 => 16,
            _ => 32,
        }
    }

    fn read_op(&mut self, i: &Instruction, n: u32) -> Result<Value, ExecError> {
        match i.op_kind(n) {
            OpKind::Register => self.read_reg(i.op_register(n), i),
            OpKind::Memory => {
                let a = self.ea(i, true)?;
                let bits = Self::op_bits(i, n);
                Ok(self.load_mem(a, bits, i.ip32()))
            }
            OpKind::Immediate8
            | OpKind::Immediate16
            | OpKind::Immediate32
            | OpKind::Immediate8to16
            | OpKind::Immediate8to32 => Ok(self.iconst(i.immediate(n) as u32)),
            _ => Err(Self::unsupported(i)),
        }
    }

    fn write_op(&mut self, i: &Instruction, n: u32, v: Value) -> Result<(), ExecError> {
        match i.op_kind(n) {
            OpKind::Register => self.write_reg(i.op_register(n), v, i),
            OpKind::Memory => {
                let a = self.ea(i, true)?;
                let bits = Self::op_bits(i, n);
                self.store_mem(a, v, bits, i.ip32());
                Ok(())
            }
            _ => Err(Self::unsupported(i)),
        }
    }

    pub(crate) fn sig(&self, params: &[Type], rets: &[Type]) -> Signature {
        let mut s = Signature::new(self.call_conv);
        s.params.extend(params.iter().map(|&t| AbiParam::new(t)));
        s.returns.extend(rets.iter().map(|&t| AbiParam::new(t)));
        s
    }

    pub(crate) fn call_helper(
        &mut self,
        f: usize,
        params: &[Type],
        rets: &[Type],
        args: &[Value],
    ) -> Option<Value> {
        // Helpers given the `Cpu` pointer read and write it directly: registers go back
        // before, and come back after. Others only see their arguments.
        let touches = args.contains(&self.cpu);
        if touches {
            // A helper reading `Cpu` sees the x87 state only if nothing is pending: the
            // instruction was preceded by `x87::commit` (see `x87::keeps_pending`), and the
            // x87 helper's callers commit themselves.
            assert!(
                !crate::x87::dirty(self),
                "x87 state pending across a helper call at {:#x}",
                self.cur_eip
            );
            self.flush_regs();
        }
        let sig = self.sig(params, rets);
        let sigref = self.b.import_signature(sig);
        let callee = self.b.ins().iconst(self.ptr, f as i64);
        let call = self.b.ins().call_indirect(sigref, callee, args);
        let r = self.b.inst_results(call).first().copied();
        if touches {
            self.reload_regs();
        }
        r
    }

    /// The result of a flag-writing op computed inline, for when its flags are dead; `None`
    /// for ops that still need the helper. Inputs are zero-extended `bits`-wide values.
    fn alu_result(&mut self, o: u32, a: Value, bv: Value, bits: u32) -> Option<Value> {
        let ins = self.b.ins();
        let r = match o {
            op::ADD => ins.iadd(a, bv),
            op::SUB => ins.isub(a, bv),
            op::AND => ins.band(a, bv),
            op::OR => ins.bor(a, bv),
            op::XOR => ins.bxor(a, bv),
            op::INC => ins.iadd_imm_s(a, 1),
            op::DEC => ins.iadd_imm_s(a, -1),
            op::NEG => ins.ineg(a),
            // The low half of a product is the same signed or unsigned.
            op::IMUL2 => ins.imul(a, bv),
            op::SHL | op::SHR | op::SAR => {
                // x86 masks the count to 5 bits whatever the width; shifting the widened value
                // by up to 31 and cutting it back gives the narrow result.
                let c = ins.band_imm_s(bv, 31);
                match o {
                    op::SHL => self.b.ins().ishl(a, c),
                    op::SHR => self.b.ins().ushr(a, c),
                    _ => {
                        let wide = if bits == 32 {
                            a
                        } else {
                            let n = self.b.ins().ireduce(ty(bits), a);
                            self.b.ins().sextend(I32, n)
                        };
                        self.b.ins().sshr(wide, c)
                    }
                }
            }
            _ => return None,
        };
        Some(if bits == 32 {
            r
        } else {
            self.b.ins().band_imm_s(r, i64::from((1u32 << bits) - 1))
        })
    }

    /// `bit` (0 or 1, I32) shifted to `pos`.
    fn flag_bit(&mut self, bit: Value, pos: u32) -> Value {
        if pos == 0 {
            bit
        } else {
            self.b.ins().ishl_imm_u(bit, i64::from(pos))
        }
    }

    /// A condition (I8 0/1) as an I32 flag at `mask`'s bit.
    fn flag_of(&mut self, c: Value, mask: u32) -> Value {
        let v = self.b.ins().uextend(I32, c);
        self.flag_bit(v, mask.trailing_zeros())
    }

    /// Add/sub/logic/inc/dec/neg with every arithmetic flag computed inline (as `alu::alu`
    /// does: logic ops clear CF, OF and AF; inc and dec keep CF). Stores the flags and returns
    /// the result; `None` for ops left to the helper.
    fn alu_inline(&mut self, o: u32, a: Value, bv: Value, bits: u32) -> Option<Value> {
        let m = if bits == 32 { u32::MAX } else { (1u32 << bits) - 1 };
        let mask = |l: &mut Self, v: Value| {
            if bits == 32 {
                v
            } else {
                l.b.ins().band_imm_s(v, i64::from(m))
            }
        };
        // (x, y) as the arithmetic sees them, and whether it adds or subtracts.
        let (x, y, add) = match o {
            op::ADD | op::ADC => (a, bv, Some(true)),
            op::SUB | op::SBB => (a, bv, Some(false)),
            op::INC => (a, self.iconst(1), Some(true)),
            op::DEC => (a, self.iconst(1), Some(false)),
            op::NEG => (self.iconst(0), a, Some(false)),
            op::AND | op::OR | op::XOR => (a, bv, None),
            _ => return None,
        };
        let x = mask(self, x);
        let y = mask(self, y);
        let old = self.load_cpu(I32, off::FLAGS);
        // adc/sbb: the incoming carry (0 or 1).
        let cin = matches!(o, op::ADC | op::SBB).then(|| self.b.ins().band_imm_s(old, 1));
        let raw = match (o, add) {
            (_, Some(true)) => {
                let t = self.b.ins().iadd(x, y);
                match cin {
                    Some(c) => self.b.ins().iadd(t, c),
                    None => t,
                }
            }
            (_, Some(false)) => {
                let t = self.b.ins().isub(x, y);
                match cin {
                    Some(c) => self.b.ins().isub(t, c),
                    None => t,
                }
            }
            (op::AND, _) => self.b.ins().band(x, y),
            (op::OR, _) => self.b.ins().bor(x, y),
            _ => self.b.ins().bxor(x, y),
        };
        let r = mask(self, raw);
        // Only the flags read later are computed; the others keep their old (dead) values.
        let need = self.flags_live & flag::ARITH;
        let mut f = self.iconst(0);
        if need & flag::ZF != 0 {
            let z = self.b.ins().icmp_imm_s(IntCC::Equal, r, 0);
            let zf = self.flag_of(z, flag::ZF);
            f = self.b.ins().bor(f, zf);
        }
        if need & flag::SF != 0 {
            let top = self.b.ins().ushr_imm_u(r, i64::from(bits - 1));
            let top = self.b.ins().band_imm_s(top, 1);
            let sf = self.flag_bit(top, flag::SF.trailing_zeros());
            f = self.b.ins().bor(f, sf);
        }
        if need & flag::PF != 0 {
            let low = self.b.ins().ireduce(I8, r);
            let ones = self.b.ins().popcnt(low);
            let ones = self.b.ins().uextend(I32, ones);
            let odd = self.b.ins().band_imm_s(ones, 1);
            let even = self.b.ins().bxor_imm_s(odd, 1);
            let pf = self.flag_bit(even, flag::PF.trailing_zeros());
            f = self.b.ins().bor(f, pf);
        }
        let mut keep = !need;
        if let Some(add) = add {
            // AF: carry out of bit 3.
            if need & flag::AF != 0 {
                let t = self.b.ins().bxor(x, y);
                let t = self.b.ins().bxor(t, r);
                let af = self.b.ins().band_imm_s(t, i64::from(flag::AF));
                f = self.b.ins().bor(f, af);
            }
            // OF: the sign went wrong.
            let s = if add {
                let p = self.b.ins().bxor(x, r);
                let q = self.b.ins().bxor(y, r);
                self.b.ins().band(p, q)
            } else {
                let p = self.b.ins().bxor(x, y);
                let q = self.b.ins().bxor(x, r);
                self.b.ins().band(p, q)
            };
            if need & flag::OF != 0 {
                let s = self.b.ins().ushr_imm_u(s, i64::from(bits - 1));
                let s = self.b.ins().band_imm_s(s, 1);
                let of = self.flag_bit(s, flag::OF.trailing_zeros());
                f = self.b.ins().bor(f, of);
            }
            if matches!(o, op::INC | op::DEC) {
                keep |= flag::CF;
            } else if need & flag::CF != 0 {
                // CF: an unsigned carry (the sum wrapped) or borrow; with a carry in, an equal
                // result also carried (x + y + 1 wrapped to x) / borrowed (x - y - 1 with x == y).
                let c = if add {
                    self.b.ins().icmp(IntCC::UnsignedLessThan, r, x)
                } else {
                    self.b.ins().icmp(IntCC::UnsignedLessThan, x, y)
                };
                let c = match cin {
                    Some(ci) => {
                        let eq = if add {
                            self.b.ins().icmp(IntCC::Equal, r, x)
                        } else {
                            self.b.ins().icmp(IntCC::Equal, x, y)
                        };
                        let ci = self.b.ins().icmp_imm_s(IntCC::NotEqual, ci, 0);
                        let extra = self.b.ins().band(eq, ci);
                        self.b.ins().bor(c, extra)
                    }
                    None => c,
                };
                let cf = self.flag_of(c, flag::CF);
                f = self.b.ins().bor(f, cf);
            }
        }
        let kept = self.b.ins().band_imm_s(old, i64::from(keep));
        let nf = self.b.ins().bor(kept, f);
        self.store_cpu(nf, off::FLAGS);
        Some(r)
    }

    /// The constant `v` was made from, if it is one.
    fn const_of(&self, v: Value) -> Option<i64> {
        let inst = self.b.func.dfg.value_def(v).inst()?;
        match self.b.func.dfg.insts[inst] {
            cranelift_codegen::ir::InstructionData::UnaryImm { imm, .. } => Some(imm.bits()),
            _ => None,
        }
    }

    /// A 32-bit `shl`/`shr`/`sar` by a constant count of 1 to 31 with its flags inline (as
    /// `alu::alu`: CF the last bit out, OF for a count of 1, AF clear; only the flags read
    /// later are computed). `None` for anything else.
    fn shift_inline(&mut self, o: u32, a: Value, bv: Value, bits: u32) -> Option<Value> {
        if bits != 32 || !matches!(o, op::SHL | op::SHR | op::SAR) {
            return None;
        }
        let n = self.const_of(bv)? & 31;
        if n == 0 {
            return None;
        }
        let (r, out) = match o {
            op::SHL => (self.b.ins().ishl_imm_u(a, n), self.b.ins().ushr_imm_u(a, 32 - n)),
            op::SHR => (self.b.ins().ushr_imm_u(a, n), self.b.ins().ushr_imm_u(a, n - 1)),
            _ => (self.b.ins().sshr_imm_u(a, n), self.b.ins().sshr_imm_u(a, n - 1)),
        };
        let need = self.flags_live & flag::ARITH;
        let old = self.load_cpu(I32, off::FLAGS);
        let mut f = self.iconst(0);
        if need & flag::CF != 0 {
            let cf = self.b.ins().band_imm_s(out, 1);
            f = self.b.ins().bor(f, cf);
        }
        if need & flag::ZF != 0 {
            let z = self.b.ins().icmp_imm_s(IntCC::Equal, r, 0);
            let zf = self.flag_of(z, flag::ZF);
            f = self.b.ins().bor(f, zf);
        }
        if need & flag::SF != 0 {
            let top = self.b.ins().ushr_imm_u(r, 31);
            let sf = self.flag_bit(top, flag::SF.trailing_zeros());
            f = self.b.ins().bor(f, sf);
        }
        if need & flag::PF != 0 {
            let low = self.b.ins().ireduce(I8, r);
            let ones = self.b.ins().popcnt(low);
            let ones = self.b.ins().uextend(I32, ones);
            let odd = self.b.ins().band_imm_s(ones, 1);
            let even = self.b.ins().bxor_imm_s(odd, 1);
            let pf = self.flag_bit(even, flag::PF.trailing_zeros());
            f = self.b.ins().bor(f, pf);
        }
        if need & flag::OF != 0 {
            let of = match o {
                op::SHL => {
                    let top = self.b.ins().ushr_imm_u(r, 31);
                    let cf = self.b.ins().band_imm_s(out, 1);
                    Some(self.b.ins().bxor(top, cf))
                }
                op::SHR => Some(self.b.ins().ushr_imm_u(a, 31)),
                _ => None,
            };
            if let Some(of) = of {
                let of = self.flag_bit(of, flag::OF.trailing_zeros());
                f = self.b.ins().bor(f, of);
            }
        }
        // Flags not read later keep their old (dead) values; AF is cleared when live.
        let keep = !need;
        let kept = self.b.ins().band_imm_s(old, i64::from(keep));
        let nf = self.b.ins().bor(kept, f);
        self.store_cpu(nf, off::FLAGS);
        Some(r)
    }

    /// Runs `alu::alu`, stores the new flags and returns the result (or, when the flags are
    /// dead, just the result computed inline).
    fn alu(&mut self, o: u32, a: Value, bv: Value, bits: u32) -> Value {
        if self.fuse_next
            && matches!(o, op::SUB | op::AND | op::OR | op::XOR)
            && let Some(r) = self.alu_result(o, a, bv, bits)
        {
            // Only the next jcc reads these flags: it tests the operands (see `cond`).
            self.fused = Some(Fused {
                o,
                x: a,
                y: bv,
                r,
                bits,
            });
            return r;
        }
        if self.flags_dead
            && let Some(r) = self.alu_result(o, a, bv, bits)
        {
            return r;
        }
        if let Some(r) = self.alu_inline(o, a, bv, bits) {
            return r;
        }
        if let Some(r) = self.shift_inline(o, a, bv, bits) {
            return r;
        }
        let flags = self.load_cpu(I32, off::FLAGS);
        let ov = self.iconst(o);
        let bitsv = self.iconst(bits);
        let r = self
            .call_helper(
                alu::alu as *const () as usize,
                &[I32, I32, I32, I32, I32],
                &[I64],
                &[ov, a, bv, bitsv, flags],
            )
            .expect("alu returns");
        let hi = self.b.ins().ushr_imm_u(r, 32);
        let nf = self.b.ins().ireduce(I32, hi);
        self.store_cpu(nf, off::FLAGS);
        self.b.ins().ireduce(I32, r)
    }

    /// Whether condition `cc` holds, from the stored flags (inline; as `alu::cond`).
    pub(crate) fn cond(&mut self, cc: ConditionCode) -> Value {
        if let Some((at, fc)) = self.x87_branch.take()
            && at == self.cur_eip
        {
            return self.x87_fused_cond(fc, cc);
        }
        self.flags_cond(cc)
    }

    /// The jcc of a fused x87 compare ([`X87Fuse`]): its condition `fc` from the operands. In
    /// check mode the condition from the flags is computed too, and a difference leaves the
    /// block with [`EXIT_FUSE_MISMATCH`].
    fn x87_fused_cond(&mut self, fc: Value, cc: ConditionCode) -> Value {
        if self.x87_fuse != X87Fuse::Check {
            // The tail's own compare (a fused `test`) is not needed.
            self.fused = None;
            return fc;
        }
        let old = self.flags_cond(cc);
        let differs = self.b.ins().bxor(old, fc);
        let bad = self.b.create_block();
        let on = self.b.create_block();
        self.b.ins().brif(differs, bad, &[], on, &[]);
        self.b.switch_to_block(bad);
        self.b.seal_block(bad);
        let eip = self.cur_eip;
        self.exit_at(eip, EXIT_FUSE_MISMATCH);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
        old
    }

    /// Whether condition `cc` holds after the last flag-writing instruction (inline; as
    /// `alu::cond`), or the compare fused with this jcc ([`Lifter::fused`]).
    fn flags_cond(&mut self, cc: ConditionCode) -> Value {
        use ConditionCode as C;
        if let Some(fu) = self.fused.take() {
            return self.fused_cond(fu, cc);
        }
        let f = self.load_cpu(I32, off::FLAGS);
        let set = |l: &mut Self, bits: u32| {
            let v = l.b.ins().band_imm_s(f, i64::from(bits));
            l.b.ins().icmp_imm_s(IntCC::NotEqual, v, 0)
        };
        // SF != OF.
        let less = |l: &mut Self| {
            let s = l.b.ins().ushr_imm_u(f, i64::from(flag::SF.trailing_zeros()));
            let o = l.b.ins().ushr_imm_u(f, i64::from(flag::OF.trailing_zeros()));
            let d = l.b.ins().bxor(s, o);
            let d = l.b.ins().band_imm_s(d, 1);
            l.b.ins().icmp_imm_s(IntCC::NotEqual, d, 0)
        };
        let (c, negate) = match cc {
            C::o | C::no => (set(self, flag::OF), cc == C::no),
            C::b | C::ae => (set(self, flag::CF), cc == C::ae),
            C::e | C::ne => (set(self, flag::ZF), cc == C::ne),
            C::be | C::a => (set(self, flag::CF | flag::ZF), cc == C::a),
            C::s | C::ns => (set(self, flag::SF), cc == C::ns),
            C::p | C::np => (set(self, flag::PF), cc == C::np),
            C::l | C::ge => (less(self), cc == C::ge),
            C::le | C::g => {
                let z = set(self, flag::ZF);
                let l = less(self);
                (self.b.ins().bor(z, l), cc == C::g)
            }
            C::None => (self.b.ins().iconst(I8, 1), false),
        };
        if negate {
            self.b.ins().bxor_imm_s(c, 1)
        } else {
            c
        }
    }

    /// `cc` after the compare `fu`, from its operands (the flags it would set: `sub` as `cmp`;
    /// logic ops clear CF and OF).
    fn fused_cond(&mut self, fu: Fused, cc: ConditionCode) -> Value {
        use ConditionCode as C;
        let narrow = |l: &mut Self, v: Value| {
            if fu.bits == 32 {
                v
            } else {
                l.b.ins().ireduce(ty(fu.bits), v)
            }
        };
        let (x, y, r) = (narrow(self, fu.x), narrow(self, fu.y), narrow(self, fu.r));
        let parity_even = |l: &mut Self| {
            let low = if fu.bits == 8 { r } else { l.b.ins().ireduce(I8, r) };
            let ones = l.b.ins().popcnt(low);
            let odd = l.b.ins().band_imm_s(ones, 1);
            l.b.ins().icmp_imm_s(IntCC::Equal, odd, 0)
        };
        let k = |l: &mut Self, v: bool| l.b.ins().iconst(I8, i64::from(v));
        if fu.o == op::SUB {
            let cmp = |l: &mut Self, c: IntCC| l.b.ins().icmp(c, x, y);
            return match cc {
                C::e => cmp(self, IntCC::Equal),
                C::ne => cmp(self, IntCC::NotEqual),
                C::b => cmp(self, IntCC::UnsignedLessThan),
                C::ae => cmp(self, IntCC::UnsignedGreaterThanOrEqual),
                C::be => cmp(self, IntCC::UnsignedLessThanOrEqual),
                C::a => cmp(self, IntCC::UnsignedGreaterThan),
                C::l => cmp(self, IntCC::SignedLessThan),
                C::ge => cmp(self, IntCC::SignedGreaterThanOrEqual),
                C::le => cmp(self, IntCC::SignedLessThanOrEqual),
                C::g => cmp(self, IntCC::SignedGreaterThan),
                C::s | C::ns => {
                    let c = if cc == C::s { IntCC::SignedLessThan } else { IntCC::SignedGreaterThanOrEqual };
                    self.b.ins().icmp_imm_s(c, r, 0)
                }
                C::o | C::no => {
                    // The sign went wrong: x and y differ in sign and r's differs from x's.
                    let p = self.b.ins().bxor(x, y);
                    let q = self.b.ins().bxor(x, r);
                    let s = self.b.ins().band(p, q);
                    let c = if cc == C::o { IntCC::SignedLessThan } else { IntCC::SignedGreaterThanOrEqual };
                    self.b.ins().icmp_imm_s(c, s, 0)
                }
                C::p => parity_even(self),
                C::np => {
                    let e = parity_even(self);
                    self.b.ins().bxor_imm_s(e, 1)
                }
                C::None => k(self, true),
            };
        }
        let rc = |l: &mut Self, c: IntCC| l.b.ins().icmp_imm_s(c, r, 0);
        match cc {
            C::e | C::be => rc(self, IntCC::Equal),
            C::ne | C::a => rc(self, IntCC::NotEqual),
            C::s | C::l => rc(self, IntCC::SignedLessThan),
            C::ns | C::ge => rc(self, IntCC::SignedGreaterThanOrEqual),
            C::le => rc(self, IntCC::SignedLessThanOrEqual),
            C::g => rc(self, IntCC::SignedGreaterThan),
            C::b | C::o => k(self, false),
            C::ae | C::no | C::None => k(self, true),
            C::p => parity_even(self),
            C::np => {
                let e = parity_even(self);
                self.b.ins().bxor_imm_s(e, 1)
            }
        }
    }

    fn push(&mut self, v: Value, eip: u32) {
        let sp = self.gpr(ESP);
        let sp = self.b.ins().iadd_imm_s(sp, -4);
        self.store_mem(sp, v, 32, eip);
        self.set_gpr(ESP, sp);
    }

    fn pop(&mut self, eip: u32) -> Value {
        let sp = self.gpr(ESP);
        let v = self.load_mem(sp, 32, eip);
        let sp = self.b.ins().iadd_imm_s(sp, 4);
        self.set_gpr(ESP, sp);
        v
    }

    /// `jecxz`, `loop`, `loope`, `loopne` (32-bit ECX forms; flags untouched).
    fn loop_family(&mut self, i: &Instruction, next: u32) -> Result<bool, ExecError> {
        let ecx = self.gpr(1);
        let c = match i.mnemonic() {
            Mnemonic::Jecxz => self.b.ins().icmp_imm_s(IntCC::Equal, ecx, 0),
            Mnemonic::Loop | Mnemonic::Loope | Mnemonic::Loopne => {
                let dec = self.b.ins().iadd_imm_s(ecx, -1);
                self.set_gpr(1, dec);
                let nz = self.b.ins().icmp_imm_s(IntCC::NotEqual, dec, 0);
                match i.mnemonic() {
                    Mnemonic::Loop => nz,
                    m => {
                        let zf = self.cond(ConditionCode::e);
                        let want = if m == Mnemonic::Loope {
                            zf
                        } else {
                            self.b.ins().bnot(zf)
                        };
                        self.b.ins().band(nz, want)
                    }
                }
            }
            _ => return Err(Self::unsupported(i)),
        };
        let t = self.iconst(i.near_branch32());
        let n = self.iconst(next);
        let v = self.b.ins().select(c, t, n);
        self.ret_val(v);
        Ok(true)
    }

    fn ret_val(&mut self, v: Value) {
        self.leave(v);
    }

    /// Ends the block going to guest `next` (the dispatch loop picks it up).
    /// A call into a leaf spliced into this block: pushes the return address and, for a call
    /// through memory, leaves for the pointer unless it still holds `target`.
    fn leaf_call(&mut self, i: &Instruction, target: u32) -> Result<(), ExecError> {
        let t = if i.op_kind(0) == OpKind::NearBranch32 {
            None
        } else {
            Some(self.read_op(i, 0)?)
        };
        let n = self.iconst(i.next_ip32());
        self.push(n, i.ip32());
        if let Some(t) = t {
            self.exit_how = How::Call(i.next_ip32());
            self.unless_leave(t, target);
        }
        Ok(())
    }

    /// The spliced leaf's `ret`: pops (and releases `ret n`'s bytes), then carries on in this
    /// block if the popped address is the call's `back`, else leaves for it.
    fn leaf_ret(&mut self, i: &Instruction, back: u32) {
        let t = self.pop(i.ip32());
        if i.op_count() == 1 {
            let sp = self.gpr(ESP);
            let sp = self.b.ins().iadd_imm_s(sp, i64::from(i.immediate16()));
            self.set_gpr(ESP, sp);
        }
        self.exit_how = How::Return;
        self.unless_leave(t, back);
    }

    /// Carries on in this block when `t == want`, else leaves for `t`.
    fn unless_leave(&mut self, t: Value, want: u32) {
        let same = self.b.ins().icmp_imm_s(IntCC::Equal, t, i64::from(want as i32));
        let other = self.b.create_block();
        let on = self.b.create_block();
        self.b.ins().brif(same, on, &[], other, &[]);
        self.b.switch_to_block(other);
        self.b.seal_block(other);
        self.leave(t);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
    }

    pub(crate) fn leave(&mut self, next: Value) {
        self.count(self.exit_kind);
        self.exit_kind = 7;
        let how = std::mem::replace(&mut self.exit_how, How::Chain);
        self.flush_regs();
        crate::x87::commit_exit(self);
        if !self.chain {
            self.ret(next);
            return;
        }
        match how {
            How::Return if self.nest => self.ret(next),
            How::Return => self.chain_to(next),
            How::Call(back) => self.call_out(next, back),
            How::Chain => self.chain_to(next),
        }
    }

    /// Counts one event in `cpu.exit_counts[k]` (with exit stats on).
    fn count(&mut self, k: u8) {
        if self.exit_stats {
            let at = off::EXIT_COUNTS + 8 * i32::from(k);
            let n = self.b.ins().load(I64, MemFlagsData::trusted(), self.cpu, at);
            let n = self.b.ins().iadd_imm_s(n, 1);
            self.b.ins().store(MemFlagsData::trusted(), n, self.cpu, at);
        }
    }

    /// Looks guest `next` up in the dispatcher's block table: whether its slot holds it, and
    /// the slot's code. A constant `next` has a fixed slot.
    fn table_lookup(&mut self, next: Value) -> (Value, Value) {
        let mf = MemFlagsData::trusted();
        let table = self.b.ins().load(self.ptr, mf, self.cpu, off::FAST_TABLE);
        let known = self.const_of(next).map(|c| c as u32);
        let slot = match known {
            Some(c) => {
                let idx = (c ^ (c >> 16)) & FAST_MASK;
                self.b.ins().iadd_imm_s(table, i64::from(idx) * 16)
            }
            None => {
                let hi = self.b.ins().ushr_imm_u(next, 16);
                let x = self.b.ins().bxor(next, hi);
                let idx = self.b.ins().band_imm_s(x, i64::from(FAST_MASK));
                let idx = self.b.ins().uextend(self.ptr, idx);
                let at = self.b.ins().ishl_imm_u(idx, 4); // 16-byte slots
                self.b.ins().iadd(table, at)
            }
        };
        let tag = self.b.ins().load(I32, mf, slot, 0);
        let code = self.b.ins().load(self.ptr, mf, slot, 8);
        let same = self.b.ins().icmp(IntCC::Equal, tag, next);
        // An empty slot is (0, null): a nonzero constant that matches its tag has code.
        let hit = match known {
            Some(c) if c != 0 => same,
            _ => {
                let some = self.b.ins().icmp_imm_s(IntCC::NotEqual, code, 0);
                self.b.ins().band(same, some)
            }
        };
        (hit, code)
    }

    /// The signature of a translated block (`tail` convention when chaining).
    fn block_sig(&mut self) -> cranelift_codegen::ir::SigRef {
        let sig = chained_sig(self.ptr, false);
        self.b.import_signature(sig)
    }

    /// The signature of the chaining stubs ([`Translator::build_stub`]).
    fn stub_sig(&mut self) -> cranelift_codegen::ir::SigRef {
        let sig = chained_sig(self.ptr, true);
        self.b.import_signature(sig)
    }

    /// One of the function's shared chaining exits ([`EXIT_OUT`], [`EXIT_SLOW`], [`EXIT_DYN`]),
    /// each taking the guest `next` and the `Cpu` pointer: made on first use, filled in by
    /// [`Lifter::finish_chain`]. Shared so the uncommon paths exist once per translation, out of
    /// the hot code's way.
    fn shared_exit(&mut self, k: usize) -> cranelift_codegen::ir::Block {
        if let Some(b) = self.chain_exits[k] {
            return b;
        }
        let b = self.b.create_block();
        self.b.append_block_param(b, I32);
        self.b.append_block_param(b, self.ptr);
        if k != EXIT_DYN {
            self.b.set_cold_block(b);
        }
        self.chain_exits[k] = Some(b);
        b
    }

    /// Jumps to shared exit `k` with `next`.
    fn jump_shared(&mut self, k: usize, next: Value) {
        let b = self.shared_exit(k);
        self.b.ins().jump(b, &[next.into(), self.cpu.into()]);
    }

    /// Spends one hop of `cpu.chain_left` (`left`, already known nonzero) and tail-calls `code`.
    fn hop(&mut self, left: Value, code: Value) {
        let dec = self.b.ins().iadd_imm_s(left, -1);
        self.store_cpu(dec, off::CHAIN_LEFT);
        self.count(crate::cpu::STAT_CHAINED);
        let sig = self.block_sig();
        self.b.ins().return_call_indirect(sig, code, &[self.cpu]);
    }

    /// `next` from the block table: its code tail-called while hops are left, else the slow way
    /// ([`EXIT_SLOW`]); back to the caller when none are left.
    fn chain_via_table(&mut self, next: Value) {
        let look = self.b.create_block();
        let go = self.b.create_block();
        let slow = self.b.create_block();
        let out = self.b.create_block();
        self.b.set_cold_block(slow);
        self.b.set_cold_block(out);
        self.b.append_block_param(go, self.ptr);
        let left = self.load_cpu(I32, off::CHAIN_LEFT);
        self.b.ins().brif(left, look, &[], out, &[]);
        self.b.switch_to_block(look);
        self.b.seal_block(look);
        let (hit, code) = self.table_lookup(next);
        self.b.ins().brif(hit, go, &[code.into()], slow, &[]);
        self.b.switch_to_block(go);
        self.b.seal_block(go);
        let code = self.b.block_params(go)[0];
        self.hop(left, code);
        self.b.switch_to_block(slow);
        self.b.seal_block(slow);
        self.jump_shared(EXIT_SLOW, next);
        self.b.switch_to_block(out);
        self.b.seal_block(out);
        self.jump_shared(EXIT_OUT, next);
    }

    /// Emits the shared chaining exits used ([`Lifter::shared_exit`]).
    fn finish_chain(&mut self) {
        let cpu = self.cpu;
        // dynamic(next): chain to a target known at run time.
        if let Some(d) = self.chain_exits[EXIT_DYN] {
            self.b.switch_to_block(d);
            let p = self.b.block_params(d).to_vec();
            self.cpu = p[1];
            self.chain_via_table(p[0]);
        }
        // slow(next): missing from the table, a hop left: the stub runs a hosted function, or
        // finds or translates the block and tail-calls it, or returns `next`.
        if let Some(sl) = self.chain_exits[EXIT_SLOW] {
            self.b.switch_to_block(sl);
            let p = self.b.block_params(sl).to_vec();
            let sig = self.stub_sig();
            let stub = self.b.ins().iconst(self.ptr, self.stubs.0 as i64);
            self.b.ins().return_call_indirect(sig, stub, &[p[1], p[0]]);
        }
        // out(next): back to the caller (the dispatch loop, or a call site).
        if let Some(o) = self.chain_exits[EXIT_OUT] {
            self.b.switch_to_block(o);
            let p = self.b.block_params(o).to_vec();
            self.b.ins().return_(&[p[0], p[1]]);
        }
        for b in self.chain_exits.into_iter().flatten() {
            self.b.seal_block(b);
        }
        self.chain_exits = [None; 3];
        self.cpu = cpu;
    }

    /// Ends the block going on at guest `next` (registers and x87 state already in `Cpu`): while
    /// `cpu.chain_left` lasts, a tail call to its block from the table (a constant target has a
    /// fixed slot and its own branch; others share [`EXIT_DYN`]); otherwise back to the caller.
    fn chain_to(&mut self, next: Value) {
        if self.const_of(next).is_none() {
            self.jump_shared(EXIT_DYN, next);
        } else {
            self.chain_via_table(next);
        }
    }

    /// A guest call to `target` that pushed `back`: the callee runs as a host call from here,
    /// and when it returns `back` (its `ret` popped this call's return address), the return site
    /// runs next ([`Lifter::chain_to`]). Anything else it returns (a return elsewhere, an exit
    /// code, an address the dispatcher must handle) is returned from this block in turn, so
    /// the guest goes on where it really went: the return address is a prediction, checked.
    /// At the depth limit (or with nesting off) the call chains like a jump. Nothing lives
    /// across the host call: the callee hands the `Cpu` pointer back.
    fn call_out(&mut self, target: Value, back: u32) {
        if back >= crate::THUNK_BASE || !self.nest {
            self.chain_to(target);
            return;
        }
        let mf = MemFlagsData::trusted();
        let deep = self.b.create_block();
        let look = self.b.create_block();
        let call = self.b.create_block();
        let miss = self.b.create_block();
        let after = self.b.create_block();
        let hit = self.b.create_block();
        let other = self.b.create_block();
        let out = self.b.create_block();
        let limit = self.b.create_block();
        for c in [miss, other, out, limit] {
            self.b.set_cold_block(c);
        }
        self.b.append_block_param(call, self.ptr);
        self.b.append_block_param(after, I32);
        self.b.append_block_param(after, self.ptr);
        let left = self.load_cpu(I32, off::CHAIN_LEFT);
        self.b.ins().brif(left, deep, &[], out, &[]);
        self.b.switch_to_block(out);
        self.b.seal_block(out);
        self.jump_shared(EXIT_OUT, target);
        // deep: below the depth limit?
        self.b.switch_to_block(deep);
        self.b.seal_block(deep);
        let depth = self.b.ins().load(I32, mf, self.cpu, off::CALL_DEPTH);
        let full = self.b.ins().icmp_imm_u(
            IntCC::UnsignedGreaterThanOrEqual,
            depth,
            i64::from(self.call_depth),
        );
        self.b.ins().brif(full, limit, &[], look, &[]);
        self.b.switch_to_block(limit);
        self.b.seal_block(limit);
        self.jump_shared(EXIT_DYN, target);
        // look: the callee's block.
        self.b.switch_to_block(look);
        self.b.seal_block(look);
        let (found, code) = self.table_lookup(target);
        self.b.ins().brif(found, call, &[code.into()], miss, &[]);
        // miss: the stub runs a hosted function (it pops the return address itself), or finds
        // or translates the callee and runs it as here.
        self.b.switch_to_block(miss);
        self.b.seal_block(miss);
        let sig = self.stub_sig();
        let stub = self.b.ins().iconst(self.ptr, self.stubs.1 as i64);
        let c = self.b.ins().call_indirect(sig, stub, &[self.cpu, target]);
        let r = self.b.inst_results(c).to_vec();
        self.b.ins().jump(after, &[r[0].into(), r[1].into()]);
        // call(code): one hop, one level deeper, run the callee.
        self.b.switch_to_block(call);
        self.b.seal_block(call);
        let code = self.b.block_params(call)[0];
        let dec = self.b.ins().iadd_imm_s(left, -1);
        self.store_cpu(dec, off::CHAIN_LEFT);
        let deeper = self.b.ins().iadd_imm_s(depth, 1);
        self.b.ins().store(mf, deeper, self.cpu, off::CALL_DEPTH);
        self.count(crate::cpu::STAT_NESTED);
        let sig = self.block_sig();
        let c = self.b.ins().call_indirect(sig, code, &[self.cpu]);
        let r = self.b.inst_results(c).to_vec();
        let d = self.b.ins().load(I32, mf, r[1], off::CALL_DEPTH);
        let d = self.b.ins().iadd_imm_s(d, -1);
        self.b.ins().store(mf, d, r[1], off::CALL_DEPTH);
        self.b.ins().jump(after, &[r[0].into(), r[1].into()]);
        // after(v, cpu): back at this call's return address?
        self.b.switch_to_block(after);
        self.b.seal_block(after);
        let p = self.b.block_params(after).to_vec();
        let (v, saved) = (p[0], std::mem::replace(&mut self.cpu, p[1]));
        let same = self.b.ins().icmp_imm_s(IntCC::Equal, v, i64::from(back as i32));
        self.b.ins().brif(same, hit, &[], other, &[]);
        self.b.switch_to_block(hit);
        self.b.seal_block(hit);
        self.count(crate::cpu::STAT_RET_HIT);
        let b = self.iconst(back);
        self.chain_to(b);
        self.b.switch_to_block(other);
        self.b.seal_block(other);
        self.count(crate::cpu::STAT_RET_MISS);
        self.jump_shared(EXIT_OUT, v);
        self.cpu = saved;
    }

    /// Encodings the lifter would otherwise run wrong silently.
    fn reject_unsupported_forms(i: &Instruction) -> Result<(), ExecError> {
        let reg16 =
            |r: Register| matches!(r, Register::BX | Register::BP | Register::SI | Register::DI);
        let addr16 = reg16(i.memory_base())
            || reg16(i.memory_index())
            || (0..i.op_count()).any(|n| {
                matches!(
                    i.op_kind(n),
                    OpKind::MemorySegSI | OpKind::MemorySegDI | OpKind::MemoryESDI
                )
            });
        let push16 = matches!(i.mnemonic(), Mnemonic::Push | Mnemonic::Pop)
            && i.stack_pointer_increment().abs() == 2;
        let string_seg = (0..i.op_count())
            .any(|n| matches!(i.op_kind(n), OpKind::MemorySegESI | OpKind::MemorySegSI))
            && !matches!(i.segment_prefix(), Register::None | Register::DS);
        if addr16 || push16 || string_seg {
            let what = if addr16 {
                "16-bit addressing"
            } else if push16 {
                "16-bit push/pop"
            } else {
                "string op segment override"
            };
            return Err(ExecError::Unsupported {
                eip: i.ip32(),
                mnemonic: format!("{:?} ({what})", i.mnemonic()),
            });
        }
        Ok(())
    }

    /// Lifts one instruction. Returns `true` if it ended the block (emitted a return).
    fn lift(&mut self, i: &Instruction) -> Result<bool, ExecError> {
        use Mnemonic as M;
        Self::reject_unsupported_forms(i)?;
        if !crate::x87::keeps_pending(i) {
            crate::x87::commit(self);
        }
        let eip = i.ip32();
        let next = i.next_ip32();
        match i.mnemonic() {
            M::Nop | M::Wait => {}
            M::Mov => {
                let v = self.read_op(i, 1)?;
                self.write_op(i, 0, v)?;
            }
            M::Movzx => {
                let v = self.read_op(i, 1)?;
                self.write_op(i, 0, v)?;
            }
            M::Movsx => {
                let v = self.read_op(i, 1)?;
                let bits = Self::op_bits(i, 1);
                let small = self.b.ins().ireduce(ty(bits), v);
                let v = self.b.ins().sextend(I32, small);
                self.write_op(i, 0, v)?;
            }
            M::Lea => {
                let a = self.ea(i, false)?;
                self.write_op(i, 0, a)?;
            }
            M::Push => {
                let v = self.read_op(i, 0)?;
                self.push(v, eip);
            }
            M::Pop => {
                let v = self.pop(eip);
                self.write_op(i, 0, v)?;
            }
            M::Xchg => {
                let a = self.read_op(i, 0)?;
                let b = self.read_op(i, 1)?;
                self.write_op(i, 0, b)?;
                self.write_op(i, 1, a)?;
            }
            M::Cmpxchg => {
                // Guest threads are cooperative, so `lock` needs nothing more. Flags are those
                // of `cmp accumulator, dest`; dest = src when equal, else accumulator = dest.
                let bits = Self::op_bits(i, 0);
                let accr = match bits {
                    8 => Register::AL,
                    16 => Register::AX,
                    _ => Register::EAX,
                };
                let dest = self.read_op(i, 0)?;
                let src = self.read_op(i, 1)?;
                let acc = self.read_reg(accr, i)?;
                self.alu(op::SUB, acc, dest, bits);
                let eq = self.b.ins().icmp(IntCC::Equal, acc, dest);
                let new_dest = self.b.ins().select(eq, src, dest);
                let new_acc = self.b.ins().select(eq, acc, dest);
                self.write_op(i, 0, new_dest)?;
                self.write_reg(accr, new_acc, i)?;
            }
            M::Xadd => {
                let bits = Self::op_bits(i, 0);
                let dest = self.read_op(i, 0)?;
                let src = self.read_op(i, 1)?;
                let sum = self.alu(op::ADD, dest, src, bits);
                self.write_op(i, 1, dest)?;
                self.write_op(i, 0, sum)?;
            }
            M::Cdq => {
                let a = self.gpr(EAX);
                let s = self.b.ins().sshr_imm_u(a, 31);
                self.set_gpr(EDX, s);
            }
            M::Xlatb => {
                // AL = [EBX + AL]; the rest of EAX is kept.
                let a = self.gpr(EAX);
                let al = self.b.ins().band_imm_u(a, 0xFF);
                let base = self.gpr(3); // EBX
                let addr = self.b.ins().iadd(base, al);
                let v = self.load_mem(addr, 8, eip);
                let hi = self.b.ins().band_imm_s(a, !0xFF_i64);
                let r = self.b.ins().bor(hi, v);
                self.set_gpr(EAX, r);
            }
            M::Cwde => {
                let a = self.gpr(EAX);
                let a16 = self.b.ins().ireduce(I16, a);
                let v = self.b.ins().sextend(I32, a16);
                self.set_gpr(EAX, v);
            }
            M::Add | M::Adc | M::Sub | M::Sbb | M::And | M::Or | M::Xor | M::Cmp | M::Test => {
                let bits = Self::op_bits(i, 0);
                let a = self.read_op(i, 0)?;
                let bv = self.read_op(i, 1)?;
                let o = match i.mnemonic() {
                    M::Add => op::ADD,
                    M::Adc => op::ADC,
                    M::Sub | M::Cmp => op::SUB,
                    M::Sbb => op::SBB,
                    M::And | M::Test => op::AND,
                    M::Or => op::OR,
                    _ => op::XOR,
                };
                let r = self.alu(o, a, bv, bits);
                if !matches!(i.mnemonic(), M::Cmp | M::Test) {
                    self.write_op(i, 0, r)?;
                }
            }
            M::Inc | M::Dec | M::Neg => {
                let bits = Self::op_bits(i, 0);
                let a = self.read_op(i, 0)?;
                let zero = self.iconst(0);
                let o = match i.mnemonic() {
                    M::Inc => op::INC,
                    M::Dec => op::DEC,
                    _ => op::NEG,
                };
                let r = self.alu(o, a, zero, bits);
                self.write_op(i, 0, r)?;
            }
            M::Not => {
                let a = self.read_op(i, 0)?;
                let r = self.b.ins().bnot(a);
                self.write_op(i, 0, r)?;
            }
            M::Shl | M::Sal | M::Shr | M::Sar | M::Rol | M::Ror => {
                let bits = Self::op_bits(i, 0);
                let a = self.read_op(i, 0)?;
                let count = if i.op_count() > 1 {
                    self.read_op(i, 1)?
                } else {
                    self.iconst(1)
                };
                let o = match i.mnemonic() {
                    M::Shl | M::Sal => op::SHL,
                    M::Shr => op::SHR,
                    M::Sar => op::SAR,
                    M::Rol => op::ROL,
                    _ => op::ROR,
                };
                let r = self.alu(o, a, count, bits);
                self.write_op(i, 0, r)?;
            }
            M::Shld | M::Shrd => {
                let bits = Self::op_bits(i, 0);
                let a = self.read_op(i, 0)?;
                let src = self.read_op(i, 1)?;
                let count = self.read_op(i, 2)?;
                let flags = self.load_cpu(I32, off::FLAGS);
                let left = self.iconst(u32::from(i.mnemonic() == M::Shld));
                let bitsv = self.iconst(bits);
                let r = self
                    .call_helper(
                        alu::shxd as *const () as usize,
                        &[I32, I32, I32, I32, I32, I32],
                        &[I64],
                        &[left, a, src, count, bitsv, flags],
                    )
                    .expect("shxd returns");
                let hi = self.b.ins().ushr_imm_u(r, 32);
                let nf = self.b.ins().ireduce(I32, hi);
                self.store_cpu(nf, off::FLAGS);
                let r = self.b.ins().ireduce(I32, r);
                self.write_op(i, 0, r)?;
            }
            M::Bsr | M::Bsf => {
                let bits = Self::op_bits(i, 0);
                let a = self.read_op(i, 0)?;
                let src = self.read_op(i, 1)?;
                let o = if i.mnemonic() == M::Bsr {
                    op::BSR
                } else {
                    op::BSF
                };
                let r = self.alu(o, a, src, bits);
                self.write_op(i, 0, r)?;
            }
            M::Imul if i.op_count() >= 2 => {
                let bits = Self::op_bits(i, 0);
                let (a, bv) = if i.op_count() == 3 {
                    (self.read_op(i, 1)?, self.read_op(i, 2)?)
                } else {
                    (self.read_op(i, 0)?, self.read_op(i, 1)?)
                };
                let r = self.alu(op::IMUL2, a, bv, bits);
                self.write_op(i, 0, r)?;
            }
            M::Mul | M::Imul | M::Div | M::Idiv => {
                let bits = Self::op_bits(i, 0);
                let src = self.read_op(i, 0)?;
                let kind = match i.mnemonic() {
                    M::Mul => md::MUL,
                    M::Imul => md::IMUL1,
                    M::Div => md::DIV,
                    _ => md::IDIV,
                };
                let k = self.iconst(kind);
                let bv = self.iconst(bits);
                let cpu = self.cpu;
                let status = self
                    .call_helper(
                        alu::muldiv as *const () as usize,
                        &[self.ptr, I32, I32, I32],
                        &[I32],
                        &[cpu, k, src, bv],
                    )
                    .expect("muldiv returns");
                self.exit_if(status, eip, EXIT_DIVIDE);
            }
            // The string move has two implicit memory operands; SSE2 `movsd [m64], xmm` has a register.
            M::Movsb | M::Movsw | M::Movsd
                if i.op_count() == 2
                    && i.op_kind(0) != OpKind::Register
                    && i.op_kind(1) != OpKind::Register =>
            {
                self.string(i, st::MOVS)?;
            }
            M::Stosb | M::Stosw | M::Stosd => self.string(i, st::STOS)?,
            M::Lodsb | M::Lodsw | M::Lodsd => self.string(i, st::LODS)?,
            M::Scasb | M::Scasw | M::Scasd => self.string(i, st::SCAS)?,
            M::Cmpsb | M::Cmpsw | M::Cmpsd
                if i.op_count() == 2 && i.op_kind(0) != OpKind::Register =>
            {
                self.string(i, st::CMPS)?;
            }
            M::Cld | M::Std => {
                let f = self.load_cpu(I32, off::FLAGS);
                let f = if i.mnemonic() == M::Cld {
                    self.b.ins().band_imm_s(f, i64::from(!flag::DF))
                } else {
                    self.b.ins().bor_imm_s(f, i64::from(flag::DF))
                };
                self.store_cpu(f, off::FLAGS);
            }
            M::Pushfd => {
                // Reserved bit 1 and IF always read as set.
                let f = self.load_cpu(I32, off::FLAGS);
                let f = self.b.ins().bor_imm_s(f, 0x202);
                self.push(f, eip);
            }
            M::Popfd => {
                // Writable from user mode: the status flags, DF, AC and ID (ID toggles, so
                // CPUID is detected). TF is not emulated.
                let v = self.pop(eip);
                let keep = flag::ARITH | flag::DF | flag::AC | flag::ID;
                let v = self.b.ins().band_imm_s(v, i64::from(keep));
                let v = self.b.ins().bor_imm_s(v, 0x202);
                self.store_cpu(v, off::FLAGS);
            }
            M::Pushad => {
                // EAX, ECX, EDX, EBX, the ESP before the first push, EBP, ESI, EDI.
                let sp = self.gpr(ESP);
                for r in 0..8usize {
                    let v = if r == ESP { sp } else { self.gpr(r) };
                    self.push(v, eip);
                }
            }
            M::Popad => {
                // The reverse; the saved ESP is skipped.
                for r in (0..8usize).rev() {
                    let v = self.pop(eip);
                    if r != ESP {
                        self.set_gpr(r, v);
                    }
                }
            }
            M::Leave => {
                let bp = self.gpr(EBP);
                self.set_gpr(ESP, bp);
                let v = self.pop(eip);
                self.set_gpr(EBP, v);
            }
            M::Sete
            | M::Setne
            | M::Setb
            | M::Setae
            | M::Setbe
            | M::Seta
            | M::Setl
            | M::Setge
            | M::Setle
            | M::Setg
            | M::Sets
            | M::Setns
            | M::Seto
            | M::Setno
            | M::Setp
            | M::Setnp => {
                let c = self.cond(i.condition_code());
                let one = self.iconst(1);
                let zero = self.iconst(0);
                let v = self.b.ins().select(c, one, zero);
                self.write_op(i, 0, v)?;
            }
            M::Cmove
            | M::Cmovne
            | M::Cmovb
            | M::Cmovae
            | M::Cmovbe
            | M::Cmova
            | M::Cmovl
            | M::Cmovge
            | M::Cmovle
            | M::Cmovg
            | M::Cmovs
            | M::Cmovns
            | M::Cmovo
            | M::Cmovno
            | M::Cmovp
            | M::Cmovnp => {
                let src = self.read_op(i, 1)?;
                let dst = self.read_op(i, 0)?;
                let c = self.cond(i.condition_code());
                let v = self.b.ins().select(c, src, dst);
                self.write_op(i, 0, v)?;
            }
            M::Jmp => {
                let t = if i.op_kind(0) == OpKind::NearBranch32 {
                    self.iconst(i.near_branch32())
                } else {
                    self.read_op(i, 0)?
                };
                self.exit_kind = if i.op_kind(0) == OpKind::NearBranch32 { 0 } else { 3 };
                self.ret_val(t);
                return Ok(true);
            }
            M::Call => {
                let t = if i.op_kind(0) == OpKind::NearBranch32 {
                    self.iconst(i.near_branch32())
                } else {
                    self.read_op(i, 0)?
                };
                let n = self.iconst(next);
                self.push(n, eip);
                self.exit_kind = if i.op_kind(0) == OpKind::NearBranch32 { 1 } else { 4 };
                self.exit_how = How::Call(next);
                self.ret_val(t);
                return Ok(true);
            }
            M::Ret => {
                let t = self.pop(eip);
                if i.op_count() == 1 {
                    let sp = self.gpr(ESP);
                    let sp = self.b.ins().iadd_imm_s(sp, i64::from(i.immediate16()));
                    self.set_gpr(ESP, sp);
                }
                self.exit_kind = 5;
                self.exit_how = How::Return;
                self.ret_val(t);
                return Ok(true);
            }
            _ if i.flow_control() == FlowControl::ConditionalBranch
                && i.op_kind(0) == OpKind::NearBranch32 =>
            {
                if i.condition_code() == ConditionCode::None {
                    return self.loop_family(i, next);
                }
                let c = self.cond(i.condition_code());
                if self.more_follows {
                    // Taken: leave for the target. Not taken: carry on in this block.
                    let taken = self.b.create_block();
                    let on = self.b.create_block();
                    self.b.ins().brif(c, taken, &[], on, &[]);
                    self.b.switch_to_block(taken);
                    self.b.seal_block(taken);
                    let t = self.iconst(i.near_branch32());
                    self.exit_kind = 2;
                    self.leave(t);
                    self.b.switch_to_block(on);
                    self.b.seal_block(on);
                    return Ok(false);
                }
                let t = self.iconst(i.near_branch32());
                let n = self.iconst(next);
                let v = self.b.ins().select(c, t, n);
                self.exit_kind = 2;
                self.ret_val(v);
                return Ok(true);
            }
            _ => {
                if crate::x87::lift(self, i)?
                    || crate::mmx::lift(self, i)?
                    || crate::sse::lift(self, i)?
                    || crate::sse2::lift(self, i)?
                    || crate::sse2d::lift(self, i)?
                {
                    return Ok(false);
                }
                return Err(Self::unsupported(i));
            }
        }
        Ok(false)
    }

    /// If `status != 0`, leave the block at `eip` with `code`.
    pub(crate) fn exit_if(&mut self, status: Value, eip: u32, code: u32) {
        let bad = self.b.create_block();
        let ok = self.b.create_block();
        self.b.ins().brif(status, bad, &[], ok, &[]);
        self.b.switch_to_block(bad);
        self.b.seal_block(bad);
        self.exit_at(eip, code);
        self.b.switch_to_block(ok);
        self.b.seal_block(ok);
    }

    /// One MOVS/STOS/LODS without REP, translated inline (unrolled copies run these by the
    /// tens of thousands per frame): the access first, then ESI/EDI step by the element size,
    /// down when DF is set. False (nothing emitted) for forms left to the helper: a segment
    /// override or 16-bit addressing.
    /// Whether a MOVS/STOS/LODS addresses plain ESI/EDI (no segment override, no 16-bit
    /// addressing): the forms translated inline.
    fn string_plain(i: &Instruction, kind: u32) -> bool {
        let esi = (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::MemorySegESI);
        let edi = (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::MemoryESEDI);
        let ok = match kind {
            st::MOVS => esi && edi,
            st::STOS => edi,
            st::LODS => esi,
            _ => false,
        };
        ok && i.segment_prefix() == Register::None
    }

    /// The body of a short `rep movs`/`rep stos` (DF clear, `ECX <= REP_INLINE_MAX`, not
    /// zero) as an element loop, entered from the block that checked those; control continues
    /// at `done`. Each element's access comes first and ESI/EDI/ECX are stored after it, so a
    /// fault leaves them as after the completed elements, and an overlapping forward copy
    /// reads and writes in the same order as the helper (and the hardware).
    fn rep_inline_loop(&mut self, eip: u32, kind: u32, bits: u32, done: cranelift_codegen::ir::Block) {
        let n = i64::from(bits / 8);
        let esi_at = off::GPR + 4 * ESI as i32;
        let edi_at = off::GPR + 4 * EDI as i32;
        let ecx_at = off::GPR + 4;
        let lp = self.b.create_block();
        self.b.ins().jump(lp, &[]);
        self.b.switch_to_block(lp);
        let di = self.load_cpu(I32, edi_at);
        if kind == st::MOVS {
            let si = self.load_cpu(I32, esi_at);
            let v = self.load_mem(si, bits, eip);
            self.store_mem(di, v, bits, eip);
            let si = self.b.ins().iadd_imm_s(si, n);
            self.store_cpu(si, esi_at);
        } else {
            let v = self.load_cpu(I32, off::GPR);
            self.store_mem(di, v, bits, eip);
        }
        let di = self.b.ins().iadd_imm_s(di, n);
        self.store_cpu(di, edi_at);
        let ecx = self.load_cpu(I32, ecx_at);
        let ecx = self.b.ins().iadd_imm_s(ecx, -1);
        self.store_cpu(ecx, ecx_at);
        self.b.ins().brif(ecx, lp, &[], done, &[]);
        self.b.seal_block(lp);
    }

    fn string_inline(&mut self, i: &Instruction, kind: u32, bits: u32) -> bool {
        if !Self::string_plain(i, kind) {
            return false;
        }
        let eip = i.ip32();
        let n = i64::from(bits / 8);
        let flags = self.load_cpu(I32, off::FLAGS);
        let df = self.b.ins().band_imm_s(flags, i64::from(flag::DF));
        let up = self.iconst(n as u32);
        let down = self.iconst((-n) as u32);
        let step = self.b.ins().select(df, down, up);
        let esi_at = off::GPR + 4 * ESI as i32;
        let edi_at = off::GPR + 4 * EDI as i32;
        match kind {
            st::MOVS => {
                let si = self.load_cpu(I32, esi_at);
                let di = self.load_cpu(I32, edi_at);
                let v = self.load_mem(si, bits, eip);
                self.store_mem(di, v, bits, eip);
                let si = self.b.ins().iadd(si, step);
                let di = self.b.ins().iadd(di, step);
                self.store_cpu(si, esi_at);
                self.store_cpu(di, edi_at);
            }
            st::STOS => {
                let di = self.load_cpu(I32, edi_at);
                let v = self.load_cpu(I32, off::GPR);
                self.store_mem(di, v, bits, eip);
                let di = self.b.ins().iadd(di, step);
                self.store_cpu(di, edi_at);
            }
            _ => {
                let si = self.load_cpu(I32, esi_at);
                let v = self.load_mem(si, bits, eip);
                let v = if bits == 32 { v } else { self.b.ins().ireduce(ty(bits), v) };
                self.store_cpu(v, off::GPR);
                let si = self.b.ins().iadd(si, step);
                self.store_cpu(si, esi_at);
            }
        }
        true
    }

    fn string(&mut self, i: &Instruction, kind: u32) -> Result<(), ExecError> {
        let bits = match i.mnemonic() {
            Mnemonic::Movsb
            | Mnemonic::Stosb
            | Mnemonic::Lodsb
            | Mnemonic::Scasb
            | Mnemonic::Cmpsb => 8,
            Mnemonic::Movsw
            | Mnemonic::Stosw
            | Mnemonic::Lodsw
            | Mnemonic::Scasw
            | Mnemonic::Cmpsw => 16,
            _ => 32,
        };
        let rep = if i.has_repne_prefix() {
            st::REP_NE
        } else if i.has_rep_prefix() || i.has_repe_prefix() {
            st::REP_E
        } else {
            st::REP_NONE
        };
        if rep == st::REP_NONE && self.string_inline(i, kind, bits) {
            return Ok(());
        }
        let inline_loop = self.hw
            && self.string_inline
            && rep == st::REP_E
            && matches!(kind, st::MOVS | st::STOS)
            && Self::string_plain(i, kind);
        // REP with ECX = 0 does nothing (no access, flags kept): skip the helper call. Block
        // copies end with a byte copy of the 0 to 3 bytes left over, so this is most of their tails.
        let done = (rep != st::REP_NONE).then(|| {
            let ecx = self.load_cpu(I32, off::GPR + 4);
            let work = self.b.create_block();
            let done = self.b.create_block();
            self.b.ins().brif(ecx, work, &[], done, &[]);
            self.b.switch_to_block(work);
            self.b.seal_block(work);
            done
        });
        if self.exit_stats {
            alu::enable_string_stats();
        }
        if let (true, Some(done)) = (inline_loop, done) {
            // Short forward runs (here ECX is not zero): the element loop. The rest (a long
            // run, DF set) goes to the helper, which block-copies a page at a time.
            let ecx = self.load_cpu(I32, off::GPR + 4);
            let short = self.b.ins().icmp_imm_s(IntCC::UnsignedLessThanOrEqual, ecx, REP_INLINE_MAX);
            let flags = self.load_cpu(I32, off::FLAGS);
            let df = self.b.ins().band_imm_s(flags, i64::from(flag::DF));
            let up = self.b.ins().icmp_imm_s(IntCC::Equal, df, 0);
            let go = self.b.ins().band(short, up);
            let lp = self.b.create_block();
            let slow = self.b.create_block();
            self.b.ins().brif(go, lp, &[], slow, &[]);
            self.b.switch_to_block(lp);
            self.b.seal_block(lp);
            self.rep_inline_loop(i.ip32(), kind, bits, done);
            self.b.switch_to_block(slow);
            self.b.seal_block(slow);
        }
        let k = self.iconst(kind);
        let bv = self.iconst(bits);
        let r = self.iconst(rep);
        let cpu = self.cpu;
        let status = self
            .call_helper(
                alu::string_op as *const () as usize,
                &[self.ptr, I32, I32, I32],
                &[I32],
                &[cpu, k, bv, r],
            )
            .expect("string_op returns");
        self.exit_if(status, i.ip32(), EXIT_FAULT);
        if let Some(done) = done {
            self.b.ins().jump(done, &[]);
            self.b.switch_to_block(done);
            self.b.seal_block(done);
        }
        Ok(())
    }
}

/// Decodes `code` (x86-64) and counts its instructions per guest address. `ranges` are the
/// block's source-location ranges `(start, end, location id)` sorted by offset; `eip_of` maps a
/// location id to its guest address. Returns (host instructions per guest address, those with no
/// location, all).
fn count_host_insns(
    code: &[u8],
    ranges: &[(u32, u32, Option<u32>)],
    eip_of: impl Fn(u32) -> Option<u32>,
) -> (std::collections::BTreeMap<u32, u32>, u32, u32) {
    let mut dec = iced_x86::Decoder::new(64, code, iced_x86::DecoderOptions::NONE);
    let mut per = std::collections::BTreeMap::new();
    let (mut unattr, mut total) = (0, 0);
    while dec.can_decode() {
        let off = dec.ip() as u32;
        let _ = dec.decode();
        total += 1;
        let k = ranges.partition_point(|r| r.1 <= off);
        match ranges.get(k).filter(|r| r.0 <= off).and_then(|r| r.2).and_then(&eip_of) {
            Some(e) => *per.entry(e).or_default() += 1,
            None => unattr += 1,
        }
    }
    (per, unattr, total)
}

#[cfg(test)]
mod tests {
    #[test]
    fn count_host_insns_by_location() {
        // Four one-byte nops for location 0, two for location 1, one with none.
        let code = [0x90u8; 7];
        let ranges = [(0, 4, Some(0)), (4, 6, Some(1)), (6, 7, None)];
        let (per, unattr, total) = super::count_host_insns(&code, &ranges, |k| Some(0x1000 + k));
        assert_eq!((total, unattr), (7, 1));
        assert_eq!(per.get(&0x1000), Some(&4));
        assert_eq!(per.get(&0x1001), Some(&2));
    }

    use super::*;

    fn decode(bytes: &[u8]) -> Vec<Instruction> {
        Decoder::with_ip(32, bytes, 0x1000, DecoderOptions::NONE)
            .into_iter()
            .collect()
    }

    #[test]
    fn entry_liveness_is_what_the_code_there_reads_before_writing() {
        use guest_mem::Prot;
        let mut mem = GuestMemory::new().unwrap();
        mem.map(0x40_0000, 0x1000, Prot::RX).unwrap();
        let at = |mem: &mut GuestMemory, k: u32, code: &[u8]| {
            let a = 0x40_0000 + 0x40 * k;
            mem.write_bytes(a, code).unwrap();
            a
        };
        // xor eax, eax; ret: writes every flag first.
        let a = at(&mut mem, 0, &[0x31, 0xC0, 0xC3]);
        assert_eq!(entry_live(&mem, a), 0);
        // adc eax, 0; ret: reads CF.
        let a = at(&mut mem, 1, &[0x83, 0xD0, 0x00, 0xC3]);
        assert_eq!(entry_live(&mem, a), ARITH_FLAGS & iced_x86::RflagsBits::CF);
        // mov eax, 1; ret: nothing reads them (the calling conventions).
        let a = at(&mut mem, 2, &[0xB8, 1, 0, 0, 0, 0xC3]);
        assert_eq!(entry_live(&mem, a), 0);
        // mov eax, 1; jmp eax: the code after may read any.
        let a = at(&mut mem, 3, &[0xB8, 1, 0, 0, 0, 0xFF, 0xE0]);
        assert_eq!(entry_live(&mem, a), ARITH_FLAGS);
        // inc eax; jmp eax: inc keeps CF, which stays live.
        let a = at(&mut mem, 4, &[0x40, 0xFF, 0xE0]);
        assert_eq!(entry_live(&mem, a), ARITH_FLAGS & iced_x86::RflagsBits::CF);
        // Unmapped: all of them.
        assert_eq!(entry_live(&mem, 0x50_0000), ARITH_FLAGS);
    }

    #[test]
    fn flags_overwritten_before_any_read_are_dead() {
        // add eax, ebx; cmp ecx, edx; jz +0
        let i = decode(&[0x01, 0xD8, 0x39, 0xD1, 0x74, 0x00]);
        assert_eq!(dead_flags(&i), vec![true, false, false]);
    }

    #[test]
    fn a_read_keeps_them_alive() {
        // add eax, ebx; adc ecx, edx (reads CF)
        let i = decode(&[0x01, 0xD8, 0x11, 0xD1]);
        assert_eq!(dead_flags(&i), vec![false, false]);
        // cmp eax, ebx; setb al; xor eax, eax
        let i = decode(&[0x39, 0xD8, 0x0F, 0x92, 0xC0, 0x31, 0xC0]);
        assert_eq!(dead_flags(&i), vec![false, false, false]);
    }

    #[test]
    fn inc_leaves_cf_alive_for_the_op_before() {
        // add eax, ebx; inc ecx; setb al; xor eax, eax: setb reads the add's CF through the
        // inc, whose own flags nobody reads.
        let i = decode(&[0x01, 0xD8, 0x41, 0x0F, 0x92, 0xC0, 0x31, 0xC0]);
        assert_eq!(dead_flags(&i), vec![false, true, false, false]);
    }

    #[test]
    fn a_shift_by_cl_or_zero_does_not_overwrite() {
        // cmp eax, ebx; shl edx, cl; jz +0
        let i = decode(&[0x39, 0xD8, 0xD3, 0xE2, 0x74, 0x00]);
        assert_eq!(dead_flags(&i), vec![false, false, false]);
        // cmp eax, ebx; shl edx, 0x20 (masks to 0); jz +0
        let i = decode(&[0x39, 0xD8, 0xC1, 0xE2, 0x20, 0x74, 0x00]);
        assert_eq!(dead_flags(&i), vec![false, false, false]);
        // cmp eax, ebx; shl edx, 3; jz +0: the shift overwrites the cmp's flags.
        let i = decode(&[0x39, 0xD8, 0xC1, 0xE2, 0x03, 0x74, 0x00]);
        assert_eq!(dead_flags(&i), vec![true, false, false]);
    }

    #[test]
    fn control_flow_mid_block_keeps_flags_live() {
        // add eax, ebx; jmp eax; cmp ecx, edx: the jump leaves for code that may read them.
        let i = decode(&[0x01, 0xD8, 0xFF, 0xE0, 0x39, 0xD1]);
        assert!(!dead_flags(&i)[0]);
    }

    #[test]
    fn no_flags_are_live_into_a_call_or_out_of_a_ret() {
        // add eax, ebx; call +0; cmp ecx, edx: the calling conventions leave flags undefined
        // across a call, so the add's flags are dead.
        let i = decode(&[0x01, 0xD8, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x39, 0xD1]);
        assert!(dead_flags(&i)[0]);
        // add eax, ebx; ret
        let i = decode(&[0x01, 0xD8, 0xC3]);
        assert!(dead_flags(&i)[0]);
    }
}
