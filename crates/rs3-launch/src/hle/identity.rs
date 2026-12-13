//! The three gates of a host port (par+ spec 2.4), none of which keeps a hash of game bytes in
//! git:
//! 1. **Module identity:** the module's PE header (`TimeDateStamp`, `SizeOfImage`, `CheckSum`)
//!    equals build 412's, recorded as numbers in `data/pe-identity-1.60.csv` (a `CheckSum` only
//!    when it is 0; see `x86_jit::pe_id`).
//! 2. **Structural facts:** the function decodes to the length it should, every branch stays
//!    inside it (or goes to a named exit), and it calls, reads and jumps through only the RVAs
//!    it should ([`Facts`]).
//! 3. **Verified on first use:** on the player's machine a port that passes 1 and 2 runs in check
//!    mode (the translated original on the same inputs, everything the port affects compared)
//!    for its first [`VERIFY_CALLS`] calls, and turns on only when all of them matched. A
//!    fingerprint of the code it checked is then kept in the player's local cache
//!    (`~/.local/share/rs3/cache/hle-verified.json`, see [`FirstUse`]); later launches with the
//!    same code skip the check, and any change (of the guest code or of our host code) checks
//!    again. A mismatch gives that call the original's result, turns the port off, says why,
//!    and is kept too, so later launches with the same code run the original from the start.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use x86_jit::{ExecError, Machine};

pub use x86_jit::pe_id::{PeIdentity, build_412};

/// The header numbers of the PE32 image mapped at `base` (None when there is no PE header).
pub fn pe_identity(m: &Machine, base: u32) -> Option<PeIdentity> {
    x86_jit::pe_id::pe_identity(m.mem(), base)
}

/// Whether the image at `base` has build 412's header numbers for `module`.
pub fn image_is_412(m: &Machine, base: u32, module: &str) -> bool {
    x86_jit::pe_id::image_is_412(m.mem(), base, module)
}

/// Whether the loaded module `module` has build 412's header numbers.
pub fn module_is_412(m: &Machine, module: &str) -> bool {
    m.module_handle(Some(module))
        .is_some_and(|base| image_is_412(m, base, module))
}

/// What a function may reach. RVAs are in the function's own module.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    /// Direct call targets.
    pub calls: &'a [u32],
    /// Import slots of `call [abs]`.
    pub imports: &'a [u32],
    /// Displacements of `call [reg+off]` (vtable calls).
    pub vt_offsets: &'a [u32],
    /// Whether `call reg` may occur.
    pub reg_calls: bool,
    /// Absolute data operands.
    pub data: &'a [u32],
    /// Branch targets outside the code (a tail jump, a loop's exit).
    pub exits: &'a [u32],
    /// Jump tables of `jmp [table+reg*4]`.
    pub tables: &'a [u32],
    /// Whether `jmp reg` may occur (a computed jump into the code).
    pub reg_jumps: bool,
    /// Whether the code must end in a return.
    pub ret: bool,
}

impl Facts<'static> {
    /// Nothing outside the code; ends in a return.
    pub const NONE: Facts<'static> = Facts {
        calls: &[],
        imports: &[],
        vt_offsets: &[],
        reg_calls: false,
        data: &[],
        exits: &[],
        tables: &[],
        reg_jumps: false,
        ret: true,
    };
}

/// What [`scan`] found in code that has the facts.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    /// Each direct call: its offset in the code and its target RVA.
    pub calls: Vec<(usize, u32)>,
}

/// The code at `base + rva` (`len` bytes) decoded, if it has the facts `ok`.
pub fn scan(
    m: &Machine,
    base: u32,
    rva: u32,
    len: usize,
    ok: &Facts,
) -> Result<Option<Scan>, ExecError> {
    use iced_x86::{Decoder, DecoderOptions, FlowControl, OpKind, Register};
    let entry = base + rva;
    let mut code = vec![0u8; len];
    m.mem().read_bytes(entry, &mut code)?;
    let mut d = Decoder::with_ip(32, &code, u64::from(entry), DecoderOptions::NONE);
    let mut found = Scan::default();
    let mut ends_in_ret = false;
    // `int3` padding after a return, up to the end.
    let mut padding = false;
    let has = |list: &[u32], a: u32| list.iter().any(|&r| base.wrapping_add(r) == a);
    while d.can_decode() {
        let i = d.decode();
        if i.is_invalid() {
            return Ok(None);
        }
        if i.code() == iced_x86::Code::Int3 && (ends_in_ret || padding) {
            padding = true;
            continue;
        }
        if padding {
            return Ok(None);
        }
        ends_in_ret = i.flow_control() == FlowControl::Return;
        match i.flow_control() {
            FlowControl::Call if i.op0_kind() == OpKind::NearBranch32 => {
                let t = i.near_branch32();
                if !has(ok.calls, t) {
                    return Ok(None);
                }
                found.calls.push(((i.ip32() - entry) as usize, t.wrapping_sub(base)));
            }
            FlowControl::Call => return Ok(None),
            FlowControl::IndirectCall => {
                let fine = if i.op0_kind() == OpKind::Register {
                    ok.reg_calls
                } else if i.memory_base() == Register::None && i.memory_index() == Register::None {
                    has(ok.imports, i.memory_displacement32())
                } else {
                    i.memory_base() != Register::None && ok.vt_offsets.contains(&i.memory_displacement32())
                };
                if !fine {
                    return Ok(None);
                }
            }
            FlowControl::IndirectBranch => {
                let fine = if i.op0_kind() == OpKind::Register {
                    ok.reg_jumps
                } else {
                    i.op0_kind() == OpKind::Memory && has(ok.tables, i.memory_displacement32())
                };
                if !fine {
                    return Ok(None);
                }
            }
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                if !matches!(i.op0_kind(), OpKind::NearBranch32 | OpKind::NearBranch16) {
                    return Ok(None);
                }
                let t = i.near_branch_target();
                let inside = t >= u64::from(entry) && t < u64::from(entry) + len as u64;
                if !inside && !has(ok.exits, t as u32) {
                    return Ok(None);
                }
            }
            // A port's original never traps.
            FlowControl::Exception | FlowControl::Interrupt | FlowControl::XbeginXabortXend => {
                return Ok(None);
            }
            _ => {}
        }
        for k in 0..i.op_count() {
            if i.op_kind(k) == OpKind::Memory
                && i.memory_base() == Register::None
                && i.memory_index() == Register::None
                && i.segment_prefix() != Register::FS
                && i.flow_control() == FlowControl::Next
                && !has(ok.data, i.memory_displacement32())
            {
                return Ok(None);
            }
        }
    }
    Ok((ends_in_ret || padding || !ok.ret).then_some(found))
}

/// The instruction that starts at `base + at` in the code at `base + rva` (`len` bytes),
/// decoding from `rva` (None when no instruction starts there).
pub fn instruction_in(
    m: &Machine,
    base: u32,
    rva: u32,
    len: usize,
    at: u32,
) -> Result<Option<iced_x86::Instruction>, ExecError> {
    use iced_x86::{Decoder, DecoderOptions};
    let code = code_at(m, base + rva, len)?;
    let mut d = Decoder::with_ip(32, &code, u64::from(base + rva), DecoderOptions::NONE);
    while d.can_decode() {
        let i = d.decode();
        if i.ip32() == base + at {
            return Ok(Some(i));
        }
        if i.ip32() > base + at {
            break;
        }
    }
    Ok(None)
}

/// The first `count` instructions at `at` (None when they cannot be read or decoded).
pub fn instructions(m: &Machine, at: u32, count: usize) -> Option<Vec<iced_x86::Instruction>> {
    use iced_x86::{Decoder, DecoderOptions};
    let code = code_at(m, at, 15 * count).ok()?;
    let mut d = Decoder::with_ip(32, &code, u64::from(at), DecoderOptions::NONE);
    let v: Vec<_> = (0..count).map(|_| d.decode()).collect();
    v.iter().all(|i| !i.is_invalid()).then_some(v)
}

/// Whether the code at `base + rva` (`len` bytes) has the facts `ok`.
pub fn facts(m: &Machine, base: u32, rva: u32, len: usize, ok: &Facts) -> Result<bool, ExecError> {
    Ok(scan(m, base, rva, len, ok)?.is_some())
}

/// A function's instructions decoded in a line from its entry, for the hook sites in it: a site
/// is checked as decoded instructions (their kind, registers, displacements, immediates and
/// targets), never as bytes.
pub struct Span(Vec<iced_x86::Instruction>);

impl Span {
    /// The code from `entry` decoded in a line up to `end`. None when an instruction there is
    /// invalid or unreadable, or the last one does not end exactly at `end`.
    pub fn decode(m: &Machine, entry: u32, end: u32) -> Option<Span> {
        use iced_x86::{Decoder, DecoderOptions};
        let len = end.checked_sub(entry)? as usize;
        let code = code_at(m, entry, len).ok()?;
        let mut d = Decoder::with_ip(32, &code, u64::from(entry), DecoderOptions::NONE);
        let mut v = Vec::new();
        while d.can_decode() {
            let i = d.decode();
            if i.is_invalid() {
                return None;
            }
            v.push(i);
        }
        (v.last()?.next_ip32() == end).then_some(Span(v))
    }

    /// The `n` instructions from the one that starts at `at` (None when no instruction starts
    /// there or fewer follow).
    pub fn at(&self, at: u32, n: usize) -> Option<&[iced_x86::Instruction]> {
        let k = self.0.iter().position(|i| i.ip32() == at)?;
        self.0.get(k..k + n)
    }

    /// The instructions that start in `from..to`.
    pub fn range(&self, from: u32, to: u32) -> &[iced_x86::Instruction] {
        let lo = self.0.iter().position(|i| i.ip32() >= from).unwrap_or(self.0.len());
        let hi = self.0.iter().position(|i| i.ip32() >= to).unwrap_or(self.0.len());
        &self.0[lo..hi.max(lo)]
    }

    /// The `n` instructions that end where the one at `at` starts.
    pub fn before(&self, at: u32, n: usize) -> Option<&[iced_x86::Instruction]> {
        let k = self.0.iter().position(|i| i.ip32() == at)?;
        self.0.get(k.checked_sub(n)?..k)
    }
}

/// Instruction shapes for the hook sites.
pub mod shape {
    use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

    /// `[base + disp]`, no index.
    pub fn mem(i: &Instruction, base: Register, disp: i32) -> bool {
        i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement32() == disp as u32
    }

    /// `mov dst, dword [base + disp]`.
    pub fn load(i: &Instruction, dst: Register, base: Register, disp: i32) -> bool {
        i.code() == Code::Mov_r32_rm32 && i.op0_register() == dst && i.op1_kind() == OpKind::Memory && mem(i, base, disp)
    }

    /// `mov dst, src` (registers).
    pub fn mov_reg(i: &Instruction, dst: Register, src: Register) -> bool {
        i.mnemonic() == Mnemonic::Mov && i.op0_register() == dst && i.op1_kind() == OpKind::Register && i.op1_register() == src
    }

    /// `push reg`.
    pub fn push_reg(i: &Instruction, r: Register) -> bool {
        i.code() == Code::Push_r32 && i.op0_register() == r
    }

    /// `push imm` (either width) of the dword `v`.
    pub fn push_imm(i: &Instruction, v: u32) -> bool {
        matches!(i.code(), Code::Pushd_imm8 | Code::Pushd_imm32) && i.immediate(0) as u32 == v
    }

    /// `call rel32` to `target`.
    pub fn call(i: &Instruction, target: u32) -> bool {
        i.code() == Code::Call_rel32_32 && i.near_branch32() == target
    }

    /// `call dword [reg + off]` (a virtual call).
    pub fn call_vt(i: &Instruction, off: u32) -> bool {
        i.code() == Code::Call_rm32
            && i.op0_kind() == OpKind::Memory
            && i.memory_base() != Register::None
            && i.memory_index() == Register::None
            && i.memory_displacement32() == off
    }

    /// `call dword [abs]` (an import).
    pub fn call_import(i: &Instruction) -> bool {
        i.code() == Code::Call_rm32
            && i.op0_kind() == OpKind::Memory
            && i.memory_base() == Register::None
            && i.memory_index() == Register::None
    }

    /// A conditional jump `mnemonic` to `target`.
    pub fn jcc(i: &Instruction, mnemonic: Mnemonic, target: u32) -> bool {
        i.mnemonic() == mnemonic && i.op0_kind() == OpKind::NearBranch32 && i.near_branch32() == target
    }
}

/// Calls each port compares with the original before it turns on. Every call compares the
/// whole result (return value, registers, the memory it writes), and in game the inputs are
/// whatever the game passes, so the calls cover the branches the game takes. The busy ports
/// reach this within seconds of play (the boxes and math thousands of times a frame, skinning
/// tens, the array constructor 16), and the cost is paid once per install: a checked call
/// costs about the original plus the host, so 1000 of them are milliseconds even for skinning.
pub const VERIFY_CALLS: u32 = 1000;

/// A port's verification state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Every call also runs the original and compares; the host's result is used while they
    /// match.
    Verifying,
    /// Verified (now, or on an earlier launch with the same code): the host runs alone.
    On,
    /// A call differed (now, or on an earlier launch with the same code): that call and every
    /// later one run the original.
    Off,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Verifying => "verifying",
            State::On => "on",
            State::Off => "off",
        }
    }
}

/// What the local cache keeps per verified port: where its code is, the version of our host
/// code that was checked, and the local fingerprint of the guest code it was checked against
/// (the function and every callee the host does itself).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verified {
    pub module: String,
    pub rva: u32,
    pub len: u32,
    /// The port's host code version (each port's `HOST_VERSION`, bumped whenever its host code
    /// changes), so a changed host function checks again.
    pub host: u32,
    pub fingerprint: String,
    /// What the check found for this code: all calls matched (on), or one differed (off, so
    /// later launches run the original without repeating the call that differed).
    pub state: Stored,
}

/// A stored port's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stored {
    On,
    Off,
}

impl Verified {
    /// Whether `o` is the same code checked with the same host version (whatever its state).
    fn same_key(&self, o: &Verified) -> bool {
        (&self.module, self.rva, self.len, self.host, &self.fingerprint)
            == (&o.module, o.rva, o.len, o.host, &o.fingerprint)
    }
}

struct Port {
    want: Verified,
    state: State,
    matched: u32,
    why: Option<String>,
}

/// First-use verification of host ports, with its local store
/// (`~/.local/share/rs3/cache/hle-verified.json`: `{port: {module, rva, len, host,
/// fingerprint, state}}`).
/// The fingerprint is computed on the player's machine from the code the port was checked
/// against; it is never committed.
pub struct FirstUse {
    calls_needed: u32,
    path: Option<PathBuf>,
    stored: BTreeMap<String, Verified>,
    ports: BTreeMap<String, Port>,
}

/// The local fingerprint of `code`.
pub fn fingerprint(code: &[u8]) -> String {
    format!("{:016x}", d3d8::drawhash::fnv64_of(code))
}

impl FirstUse {
    /// `calls_needed` matched calls turn a port on; `path` is the store (None: this run only).
    /// A missing or unreadable store is empty.
    pub fn new(calls_needed: u32, path: Option<PathBuf>) -> Self {
        let stored = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        FirstUse {
            calls_needed,
            path,
            stored,
            ports: BTreeMap::new(),
        }
    }

    pub fn calls_needed(&self) -> u32 {
        self.calls_needed
    }

    /// Starts `port` (host code version `host`) on `code` (at `rva` in `module`; the function
    /// and the callees the host does itself, joined): On when the store has this very code
    /// verified with this host version, Off when it differed from the original before, else
    /// Verifying.
    pub fn verified(&mut self, port: &str, host: u32, module: &str, rva: u32, code: &[u8]) -> State {
        let want = Verified {
            module: module.to_owned(),
            rva,
            len: code.len() as u32,
            host,
            fingerprint: fingerprint(code),
            state: Stored::On,
        };
        let before = self.stored.get(port).filter(|v| v.same_key(&want)).map(|v| v.state);
        let mut why = None;
        let state = if self.calls_needed == 0 || before == Some(Stored::On) {
            eprintln!("[hle] {port}: verified on this machine before (local cache): on");
            State::On
        } else if before == Some(Stored::Off) {
            eprintln!("[hle] {port}: differed from the original on this machine before (local cache): off");
            why = Some("differed from the original before (local cache)".to_owned());
            State::Off
        } else {
            eprintln!(
                "[hle] {port}: checking against the original for its first {} calls",
                self.calls_needed
            );
            State::Verifying
        };
        self.ports.insert(
            port.to_owned(),
            Port {
                want,
                state,
                matched: 0,
                why,
            },
        );
        state
    }

    /// Records one compared call of `port` (`why` says what differed). Returns the state now:
    /// Off when it differed, and the port must then give this very call the original's
    /// result (put the entry state back and run the original).
    pub fn record(&mut self, port: &str, same: bool, why: impl FnOnce() -> String) -> State {
        let Some(p) = self.ports.get_mut(port) else {
            return State::Off;
        };
        if p.state != State::Verifying {
            return p.state;
        }
        let state = if same {
            p.matched += 1;
            if p.matched < self.calls_needed {
                return State::Verifying;
            }
            p.state = State::On;
            eprintln!(
                "[hle] {port}: verified over {} calls: on (kept in the local cache)",
                p.matched
            );
            self.stored.insert(port.to_owned(), p.want.clone());
            State::On
        } else {
            let why = why();
            eprintln!(
                "[hle] {port}: differs from the original on checked call {} ({why}): off for this run",
                p.matched + 1
            );
            p.state = State::Off;
            p.why = Some(why);
            let off = Verified {
                state: Stored::Off,
                ..p.want.clone()
            };
            self.stored.insert(port.to_owned(), off);
            State::Off
        };
        self.save();
        state
    }

    /// `port`'s state, if it was started.
    pub fn state(&self, port: &str) -> Option<State> {
        self.ports.get(port).map(|p| p.state)
    }

    /// Telemetry: per port, its state, the calls matched so far, those needed, and why it is
    /// off.
    pub fn report(&self) -> serde_json::Value {
        let mut v = serde_json::Map::new();
        for (k, p) in &self.ports {
            v.insert(
                k.clone(),
                serde_json::json!({
                    "state": p.state.name(),
                    "matched": p.matched,
                    "needed": self.calls_needed,
                    "why": p.why,
                }),
            );
        }
        v.into()
    }

    /// Writes the store through a temporary file (a failed write only costs a check next run).
    fn save(&self) {
        let Some(path) = &self.path else { return };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = temp_path(path);
            std::fs::write(&tmp, serde_json::to_vec_pretty(&self.stored)?)?;
            std::fs::rename(&tmp, path)
        };
        if let Err(e) = write() {
            eprintln!("[hle] verified ports: {}: {e}", path.display());
        }
    }
}

/// A temporary file next to `path` that no other process or save uses (its id and the time in
/// nanoseconds), so two launches writing the store at once never write the same file.
fn temp_path(path: &std::path::Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{nanos}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// Starts `port` in the machine's [`FirstUse`] (one checking [`VERIFY_CALLS`] calls, kept for
/// this run only, when the launcher installed none).
pub fn begin(m: &mut Machine, port: &str, host: u32, module: &str, rva: u32, code: &[u8]) -> State {
    if m.ext::<FirstUse>().is_none() {
        m.set_ext(FirstUse::new(VERIFY_CALLS, None));
    }
    m.ext_mut::<FirstUse>()
        .expect("installed above")
        .verified(port, host, module, rva, code)
}

/// Records one compared call of `port` (see [`FirstUse::record`]).
pub fn record(m: &mut Machine, port: &str, same: bool, why: impl FnOnce() -> String) -> State {
    match m.ext_mut::<FirstUse>() {
        Some(f) => f.record(port, same, why),
        None => State::Off,
    }
}

/// `port`'s verification state, if it was started.
pub fn first_use_state(m: &Machine, port: &str) -> Option<State> {
    m.ext::<FirstUse>()?.state(port)
}

/// Every started port's verification telemetry (see [`FirstUse::report`]).
pub fn first_use_report(m: &Machine) -> Option<serde_json::Value> {
    Some(m.ext::<FirstUse>()?.report())
}

/// `len` bytes of guest code at `at`.
pub fn code_at(m: &Machine, at: u32, len: usize) -> Result<Vec<u8>, ExecError> {
    let mut c = vec![0u8; len];
    m.mem().read_bytes(at, &mut c)?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stores_temporary_file_is_unique_per_process_and_save() {
        let p = std::path::Path::new("/x/cache/hle-verified.json");
        let (a, b) = (temp_path(p), temp_path(p));
        assert_ne!(a, b, "two saves");
        assert_eq!(a.parent(), p.parent());
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(&format!("hle-verified.json.{}.", std::process::id())), "{name}");
        assert!(name.ends_with(".tmp"), "{name}");
    }
}
