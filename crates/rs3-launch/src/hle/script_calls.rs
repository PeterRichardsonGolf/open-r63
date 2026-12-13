//! Counting call-outs on 1.60 Core.dll's script call path, for the script profiler
//! (`devenv::script_prof`, `docs/re/script-call-path-1.60.md`). Installed only while the profiler
//! is on, and only over build 412's `Core.dll` (its header) with the instructions it expects
//! where the call-outs go (decoded, no bytes kept here).
//!
//! - `UObject::CallFunction`'s entry: counts the `UFunction` (its third argument), then runs a
//!   copy of the 5 entry bytes and jumps back.
//! - `UObject::ProcessEvent`'s call through `UFunction::Func`: counts the `UFunction` (in ESI),
//!   then makes the call itself.
//!
//! Both replace the return address with a host thunk that pops a shadow stack, so the top of
//! that stack is the innermost script function (read by the CPU sampler).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::sampler;

/// RVAs in 1.60 build 412 `Core.dll` (image base 0x10100000).
pub const CALL_FUNCTION_RVA: u32 = 0x228c0;
pub const PROCESS_EVENT_RVA: u32 = 0x22ab0;
/// `ProcessEvent`'s call of the function's `Func`, from its entry.
pub const EVENT_SITE: u32 = 0x14c;

/// Where `ProcessEvent` loads the function (its first argument) into ESI, from its entry.
pub const EVENT_ESI: u32 = 0x3f;
/// `UFunction::Func`.
const FUNC: u32 = 0x84;
/// The deepest shadow stack kept; deeper calls are counted but not followed (script stops
/// recursing at 250).
pub const MAX_DEPTH: usize = 4096;
/// Bytes the trampoline needs: the copied entry bytes and a `jmp rel32`.
pub const TRAMPOLINE_LEN: u32 = 10;

/// A multiplicative hash for guest pointers (the per-call map increment).
#[derive(Default)]
pub struct PtrHash(u64);

impl Hasher for PtrHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_u32(&mut self, v: u32) {
        let h = u64::from(v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 32);
    }
}

/// Calls per `UFunction` pointer.
pub type Counts = HashMap<u32, u32, BuildHasherDefault<PtrHash>>;

/// What the call-outs saw since they were made.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CallStats {
    /// Calls counted.
    pub calls: u64,
    /// The deepest shadow stack.
    pub deepest: usize,
    /// Shadow frames dropped without their own return (an unwound guest exception).
    pub unwound: u64,
    /// Calls past [`MAX_DEPTH`]: counted, not followed.
    pub untracked: u64,
    /// Returns found only in another guest thread's shadow stack: the profiler turns off.
    pub mismatches: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    /// Where the return address was (the stack pointer at the function's entry).
    pub slot: u32,
    /// The stack pointer once the function has returned (its `ret n` popped its arguments).
    pub after: u32,
    pub ret: u32,
    pub func: u32,
}

/// The call-outs' state (the machine's ext slot).
pub struct ScriptCalls {
    counts: Counts,
    /// The shadow stacks, by guest thread id.
    stacks: Vec<(u32, Vec<Frame>)>,
    call_entry: u32,
    event_site: u32,
    trampoline: u32,
    ret_thunk: u32,
    /// The original bytes while installed.
    saved: Option<([u8; 5], [u8; 6])>,
    stats: CallStats,
}

/// Installs the call-outs on the `Core.dll` at `base` when it is build 412's and has the
/// instructions build 412 has where they go. False (nothing written) otherwise.
pub fn install(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    if is_installed(m) {
        return Ok(true);
    }
    let event = base + PROCESS_EVENT_RVA;
    if !crate::hle::identity::image_is_412(m, base, "Core.dll") || !event_head(m, event) {
        return Ok(false);
    }
    let trampoline = match m.ext::<ScriptCalls>() {
        Some(s) => s.trampoline,
        None => win_api::alloc_guest(m, &[0xCC; TRAMPOLINE_LEN as usize])?,
    };
    install_at(m, base + CALL_FUNCTION_RVA, event + EVENT_SITE, trampoline)
}

/// Installs the call-outs at a `CallFunction` entry and a `ProcessEvent` call site, with the
/// trampoline at `trampoline` ([`TRAMPOLINE_LEN`] writable, executable bytes). False when the
/// instructions there are not build 412's.
pub fn install_at(m: &mut Machine, call_entry: u32, event_site: u32, trampoline: u32) -> Result<bool, ExecError> {
    if is_installed(m) {
        return Ok(true);
    }
    if !call_head(m, call_entry) || !event_call(m, event_site) {
        return Ok(false);
    }
    let mut call_bytes = [0u8; 5];
    let mut event_bytes = [0u8; 6];
    m.mem().read_bytes(call_entry, &mut call_bytes)?;
    m.mem().read_bytes(event_site, &mut event_bytes)?;
    // The trampoline: the entry's first two instructions, then back to the third.
    let mut t = call_bytes.to_vec();
    t.extend(jmp(trampoline + 5, call_entry + 5));
    m.mem_mut().write_bytes(trampoline, &t)?;
    let on_call = m.register_host("rs3", "ScriptProf CallFunction", on_call);
    let on_event = m.register_host("rs3", "ScriptProf ProcessEvent", on_event);
    let ret_thunk = m.register_host("rs3", "ScriptProf return", on_return);
    if m.ext::<ScriptCalls>().is_none() {
        m.set_ext(ScriptCalls { call_entry, event_site, trampoline, ret_thunk, ..ScriptCalls::empty() });
    }
    {
        let s = m.ext_mut::<ScriptCalls>().expect("just set");
        s.call_entry = call_entry;
        s.event_site = event_site;
        s.trampoline = trampoline;
        s.ret_thunk = ret_thunk;
        s.saved = Some((call_bytes, event_bytes));
    }
    m.mem_mut().write_bytes(call_entry, &jmp(call_entry, on_call))?;
    let mut site = jmp(event_site, on_event).to_vec();
    site.push(0x90);
    m.mem_mut().write_bytes(event_site, &site)?;
    m.forget_translations_in(trampoline, TRAMPOLINE_LEN);
    m.forget_translations_in(call_entry, 5);
    m.forget_translations_in(event_site, 6);
    Ok(true)
}

/// Puts the original bytes back. Frames still running keep returning through the thunk.
pub fn uninstall(m: &mut Machine) -> Result<(), ExecError> {
    let Some((call_entry, event_site, Some((call_bytes, event_bytes)))) =
        m.ext_mut::<ScriptCalls>().map(|s| (s.call_entry, s.event_site, s.saved.take()))
    else {
        return Ok(());
    };
    m.mem_mut().write_bytes(call_entry, &call_bytes)?;
    m.mem_mut().write_bytes(event_site, &event_bytes)?;
    m.forget_translations_in(call_entry, 5);
    m.forget_translations_in(event_site, 6);
    // The counts stay for the profiler's last take.
    Ok(())
}

/// The running guest thread (0 without the OS layer).
fn guest_thread(m: &Machine) -> u32 {
    m.ext::<win_api::WinState>().map_or(0, |st| st.threads.current_tid())
}

use iced_x86::{Code, Instruction, Register};

/// Whether `i` reads or writes `[base+disp]` (no index).
fn mem_at(i: &Instruction, base: Register, disp: i32) -> bool {
    i.memory_base() == base && i.memory_index() == Register::None && i.memory_displacement32() == disp as u32
}

/// `CallFunction`'s first instructions: they save EBP, point it into the new frame and reserve
/// the locals. The first two are 5 bytes with nothing PC-relative, so they can be copied to the
/// trampoline.
fn call_head(m: &Machine, at: u32) -> bool {
    crate::hle::identity::instructions(m, at, 3).is_some_and(|i| {
        i[0].code() == Code::Push_r32
            && i[0].op0_register() == Register::EBP
            && i[1].code() == Code::Lea_r32_m
            && i[1].op0_register() == Register::EBP
            && mem_at(&i[1], Register::ESP, -0x6c)
            && i[0].len() + i[1].len() == 5
            && i[2].code() == Code::Sub_rm32_imm32
            && i[2].op0_register() == Register::ESP
            && i[2].immediate32() == 0x4a4
    })
}

/// `ProcessEvent`'s entry (a frame, then the start of an exception record), and its load of the
/// function, its first argument, into ESI at [`EVENT_ESI`].
fn event_head(m: &Machine, at: u32) -> bool {
    let head = crate::hle::identity::instructions(m, at, 4).is_some_and(|i| {
        i[0].code() == Code::Push_r32
            && i[0].op0_register() == Register::EBP
            && i[1].code() == Code::Mov_r32_rm32
            && i[1].op0_register() == Register::EBP
            && i[1].op1_register() == Register::ESP
            && i[2].code() == Code::Pushd_imm8
            && i[2].immediate8to32() == -1
            && i[3].code() == Code::Pushd_imm32
    });
    let esi = crate::hle::identity::instructions(m, at + EVENT_ESI, 1).is_some_and(|i| {
        i[0].code() == Code::Mov_r32_rm32 && i[0].op0_register() == Register::ESI && mem_at(&i[0], Register::EBP, 8)
    });
    head && esi
}

/// The call site: the call through the function's [`FUNC`] (6 bytes, replaced by the call-out),
/// then a load of one of the function's 16-bit fields.
fn event_call(m: &Machine, at: u32) -> bool {
    crate::hle::identity::instructions(m, at, 2).is_some_and(|i| {
        i[0].code() == Code::Call_rm32
            && i[0].len() == 6
            && mem_at(&i[0], Register::ESI, 0x84)
            && i[1].code() == Code::Movzx_r32_rm16
            && i[1].op0_register() == Register::ECX
            && mem_at(&i[1], Register::ESI, 0x7e)
    })
}

/// `jmp rel32` at `from` to `to`.
fn jmp(from: u32, to: u32) -> [u8; 5] {
    let rel = to.wrapping_sub(from.wrapping_add(5)).to_le_bytes();
    [0xE9, rel[0], rel[1], rel[2], rel[3]]
}

impl ScriptCalls {
    pub(crate) fn empty() -> ScriptCalls {
        ScriptCalls {
            counts: Counts::default(),
            stacks: Vec::new(),
            call_entry: 0,
            event_site: 0,
            trampoline: 0,
            ret_thunk: 0,
            saved: None,
            stats: CallStats::default(),
        }
    }

    fn stack(&mut self, tid: u32) -> &mut Vec<Frame> {
        let i = match self.stacks.iter().position(|(t, _)| *t == tid) {
            Some(i) => i,
            None => {
                self.stacks.push((tid, Vec::new()));
                self.stacks.len() - 1
            }
        };
        &mut self.stacks[i].1
    }

    /// Counts a call of `frame.func` on guest thread `tid` and follows it when the shadow stack
    /// has room.
    pub(crate) fn enter(&mut self, tid: u32, frame: Frame) -> bool {
        self.stats.calls += 1;
        *self.counts.entry(frame.func).or_insert(0) += 1;
        let stack = self.stack(tid);
        // A live caller's return slot is above this one: frames at or below it are dead (a
        // guest exception unwound past them without their return).
        let mut dead = 0;
        while stack.last().is_some_and(|f| f.slot <= frame.slot) {
            stack.pop();
            dead += 1;
        }
        let tracked = stack.len() < MAX_DEPTH;
        if tracked {
            stack.push(frame);
        }
        let depth = stack.len();
        self.stats.unwound += dead;
        if !tracked {
            self.stats.untracked += 1;
            return false;
        }
        self.stats.deepest = self.stats.deepest.max(depth);
        sampler::script::set_current(frame.func);
        true
    }

    /// A followed function returned on guest thread `tid` with the stack pointer at `sp`: the
    /// frame returning, None when no shadow stack holds it.
    ///
    /// In the thread's own stack, every frame whose return slot is below `sp` is gone; the
    /// shallowest of them is the one returning (frames hold strictly falling slots, see
    /// [`ScriptCalls::enter`]). When the thread has none, another thread's frame that this
    /// return fits exactly (`after == sp`) is taken and counted as a mismatch: the profiler
    /// then turns off rather than guess again.
    pub(crate) fn leave(&mut self, tid: u32, sp: u32) -> Option<Frame> {
        let stack = self.stack(tid);
        let mut last = None;
        let mut popped = 0;
        while let Some(f) = stack.last().copied()
            && f.slot < sp
        {
            stack.pop();
            last = Some(f);
            popped += 1;
        }
        let top = stack.last().map_or(0, |f| f.func);
        let f = match last {
            Some(f) => {
                self.stats.unwound += popped - 1;
                f
            }
            None => {
                let (k, j) = self.stacks.iter().enumerate().find_map(|(k, (_, st))| {
                    st.iter().rposition(|f| f.after == sp).map(|j| (k, j))
                })?;
                let st = &mut self.stacks[k].1;
                let f = st[j];
                self.stats.unwound += (st.len() - j - 1) as u64;
                st.truncate(j);
                self.stats.mismatches += 1;
                f
            }
        };
        sampler::script::set_current(top);
        Some(f)
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> CallStats {
        self.stats
    }

    /// Shadow frames held, all threads.
    pub(crate) fn depth(&self) -> usize {
        self.stacks.iter().map(|(_, s)| s.len()).sum()
    }
}

/// At `CallFunction`'s entry: `this` in ECX, then the frame, the result and the function on
/// the stack.
fn on_call(m: &mut Machine) -> Result<HostRet, ExecError> {
    let sp = m.cpu().gpr[4];
    let ret = m.mem().read_u32(sp)?;
    let func = m.mem().read_u32(sp.wrapping_add(12))?;
    let tid = guest_thread(m);
    let s = m.ext_mut::<ScriptCalls>().expect("installed with the call-out");
    let (trampoline, thunk) = (s.trampoline, s.ret_thunk);
    // `ret 0xc`.
    if s.enter(tid, Frame { slot: sp, after: sp.wrapping_add(16), ret, func }) {
        m.mem_mut().write_u32(sp, thunk)?;
    }
    m.cpu_mut().eip = trampoline;
    Ok(HostRet::Jump)
}

/// At `ProcessEvent`'s call through [`FUNC`]: makes the call, through the return thunk.
fn on_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    let func = m.cpu().gpr[6];
    let target = m.mem().read_u32(func.wrapping_add(FUNC))?;
    let sp = m.cpu().gpr[4].wrapping_sub(4);
    let tid = guest_thread(m);
    let s = m.ext_mut::<ScriptCalls>().expect("installed with the call-out");
    let (ret, thunk) = (s.event_site + 6, s.ret_thunk);
    // `Func` is `(FFrame&, void* Result)`, thiscall: `ret 8`.
    let tracked = s.enter(tid, Frame { slot: sp, after: sp.wrapping_add(12), ret, func });
    m.mem_mut().write_u32(sp, if tracked { thunk } else { ret })?;
    let c = m.cpu_mut();
    c.gpr[4] = sp;
    c.eip = target;
    Ok(HostRet::Jump)
}

/// A followed function returned (its `ret` popped the thunk's address): back to its caller.
fn on_return(m: &mut Machine) -> Result<HostRet, ExecError> {
    let sp = m.cpu().gpr[4];
    let tid = guest_thread(m);
    let s = m.ext_mut::<ScriptCalls>().expect("installed with the call-out");
    let Some(f) = s.leave(tid, sp) else {
        // No shadow stack holds a frame this return could be, so the real return address is
        // lost. Only a jump to the thunk without a call-out's frame gets here.
        return Err(ExecError::Host(format!("script profiler: a return at esp {sp:#x} with no shadow frame")));
    };
    m.cpu_mut().eip = f.ret;
    Ok(HostRet::Jump)
}

pub fn is_installed(m: &Machine) -> bool {
    m.ext::<ScriptCalls>().is_some_and(|s| s.saved.is_some())
}

/// The calls counted since the last take, by `UFunction` pointer.
pub fn take_counts(m: &mut Machine) -> Counts {
    m.ext_mut::<ScriptCalls>().map(|s| std::mem::take(&mut s.counts)).unwrap_or_default()
}

pub fn stats(m: &Machine) -> Option<CallStats> {
    m.ext::<ScriptCalls>().map(|s| s.stats)
}

/// The shadow stacks' depth now, all threads (0 between frames).
pub fn depth(m: &Machine) -> usize {
    m.ext::<ScriptCalls>().map_or(0, ScriptCalls::depth)
}

/// The call-outs' totals, writable (tests).
#[cfg(test)]
pub(crate) fn stats_mut(m: &mut Machine) -> Option<&mut CallStats> {
    m.ext_mut::<ScriptCalls>().map(|s| &mut s.stats)
}

/// Synthetic guest code with the instructions the call-outs expect where they go, for tests
/// here and in `devenv::script_prof`. Built with the assembler: no bytes copied.
#[cfg(test)]
pub(crate) mod synth {
    use iced_x86::code_asm::*;
    use x86_jit::Machine;

    use super::FUNC;

    /// The entry the call-out expects (see `call_head`).
    fn head(a: &mut CodeAssembler) {
        a.push(ebp).unwrap();
        a.lea(ebp, ptr(esp - 0x6c)).unwrap();
        a.sub(esp, 0x4a4).unwrap();
    }

    /// The entry's bytes, as [`write`] puts them at [`Synth::call`].
    pub fn head_bytes() -> Vec<u8> {
        let mut a = CodeAssembler::new(32).unwrap();
        head(&mut a);
        a.assemble(0).unwrap()
    }

    /// Where [`write`] put things.
    pub struct Synth {
        /// A `CallFunction` with build 412's first instructions: adds its third argument (the
        /// function) into `sum`, then for [`Synth::ufunction`]`(2)` calls itself with function
        /// 1, and returns `ret 0xc`.
        pub call: u32,
        /// A `ProcessEvent` with build 412's call site: loads the function into ESI, pushes
        /// `Func`'s two arguments and calls it. Every `UFunction`'s `Func` adds 100 to `sum` and calls
        /// `call` with function 1.
        pub event: u32,
        pub site: u32,
        pub trampoline: u32,
        pub sum: u32,
        data: u32,
    }

    impl Synth {
        /// Three `UFunction`s (only `Func` is read), k = 1..3.
        pub fn ufunction(&self, k: u32) -> u32 {
            self.data + 0x100 * k
        }
    }

    fn put(m: &mut Machine, at: u32, a: &mut CodeAssembler) {
        let bytes = a.assemble(u64::from(at)).unwrap();
        m.mem_mut().write_bytes(at, &bytes).unwrap();
    }

    /// Writes the code into 0x500 bytes at `code` (mapped RWX) and its data into 0x400 bytes at
    /// `data` (mapped RW).
    pub fn write(m: &mut Machine, code: u32, data: u32) -> Synth {
        let (call_at, event, body, trampoline) = (code, code + 0x200, code + 0x300, code + 0x400);
        let site = event + 0x10;
        let sum = data;
        let f = |k: u32| data + 0x100 * k;

        let mut a = CodeAssembler::new(32).unwrap();
        let mut done = a.create_label();
        head(&mut a);
        a.mov(eax, dword_ptr(ebp + 0x7c)).unwrap(); // the function
        a.add(dword_ptr(sum), eax).unwrap();
        a.cmp(eax, f(2)).unwrap();
        a.jne(done).unwrap();
        a.push(f(1)).unwrap();
        a.push(0).unwrap(); // result
        a.push(0).unwrap(); // frame
        a.call(u64::from(call_at)).unwrap();
        a.set_label(&mut done).unwrap();
        a.add(esp, 0x4a4).unwrap();
        a.pop(ebp).unwrap();
        a.ret_1(0xc).unwrap();
        put(m, call_at, &mut a);

        // Func's two arguments, then the call site at `site`.
        let mut a = CodeAssembler::new(32).unwrap();
        a.push(esi).unwrap();
        a.mov(esi, dword_ptr(esp + 8)).unwrap();
        a.push(0).unwrap();
        a.push(0).unwrap();
        while a.assemble(u64::from(event)).unwrap().len() < (site - event) as usize {
            a.nop().unwrap();
        }
        a.call(dword_ptr(esi + 0x84)).unwrap();
        a.movzx(ecx, word_ptr(esi + 0x7e)).unwrap();
        a.pop(esi).unwrap();
        a.ret_1(0xc).unwrap();
        put(m, event, &mut a);

        let mut a = CodeAssembler::new(32).unwrap();
        a.add(dword_ptr(sum), 100).unwrap();
        a.push(f(1)).unwrap();
        a.push(0).unwrap();
        a.push(0).unwrap();
        a.call(u64::from(call_at)).unwrap();
        a.ret_1(8).unwrap();
        put(m, body, &mut a);
        for k in 1..=3 {
            m.mem_mut().write_u32(f(k) + FUNC, body).unwrap();
        }
        Synth { call: call_at, event, site, trampoline, sum, data }
    }
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};
    use x86_jit::Machine;

    use super::synth::{self, Synth};
    use super::*;

    const CODE: u32 = 0x3000_0000;
    const DATA: u32 = 0x3100_0000;

    fn machine() -> (Machine, Synth) {
        let mut mem = GuestMemory::new().unwrap();
        mem.map(CODE, 0x1000, Prot::RWX).unwrap();
        mem.map(DATA, 0x1000, Prot::RW).unwrap();
        let mut m = Machine::new(mem).unwrap();
        let s = synth::write(&mut m, CODE, DATA);
        (m, s)
    }

    fn sum(m: &Machine, s: &Synth) -> u32 {
        m.mem().read_u32(s.sum).unwrap()
    }

    #[test]
    fn the_call_outs_count_each_function_and_return_to_the_caller() {
        let (mut m, s) = machine();
        let (f1, f2, f3) = (s.ufunction(1), s.ufunction(2), s.ufunction(3));
        // Unhooked: function 2 adds itself and function 1.
        m.call_this(s.call, 0x55, &[0, 0, f2]).unwrap();
        assert_eq!(sum(&m, &s), f2 + f1);
        assert!(install_at(&mut m, s.call, s.site, s.trampoline).unwrap(), "build 412's bytes");
        m.mem_mut().write_u32(s.sum, 0).unwrap();
        m.cpu_mut().gpr[3] = 0x1234; // ebx: kept
        m.call_this(s.call, 0x55, &[0, 0, f2]).unwrap();
        m.call_this(s.call, 0x55, &[0, 0, f1]).unwrap();
        m.call_this(s.event, 0x55, &[f3, 0, 0]).unwrap();
        assert_eq!(sum(&m, &s), f2 + 3 * f1 + 100, "the functions ran as before");
        assert_eq!(m.cpu().gpr[3], 0x1234);
        assert_eq!(depth(&m), 0, "every frame returned");
        let c = take_counts(&mut m);
        assert_eq!((c[&f1], c[&f2], c[&f3]), (3, 1, 1));
        let st = stats(&m).unwrap();
        assert_eq!((st.calls, st.deepest, st.unwound, st.mismatches), (5, 2, 0, 0));
        assert!(take_counts(&mut m).is_empty(), "taken");
        // Off: the original bytes are back and nothing is counted.
        uninstall(&mut m).unwrap();
        let mut head = [0u8; 11];
        m.mem().read_bytes(s.call, &mut head).unwrap();
        assert_eq!(head[..], synth::head_bytes()[..]);
        m.call_this(s.event, 0x55, &[f3, 0, 0]).unwrap();
        assert!(take_counts(&mut m).is_empty());
        assert!(!is_installed(&m));
    }

    #[test]
    fn counts_made_before_uninstall_are_kept_for_the_take() {
        let (mut m, s) = machine();
        assert!(install_at(&mut m, s.call, s.site, s.trampoline).unwrap());
        m.call_this(s.call, 0x55, &[0, 0, s.ufunction(1)]).unwrap();
        uninstall(&mut m).unwrap();
        assert_eq!(take_counts(&mut m).get(&s.ufunction(1)), Some(&1), "the last part-second's calls");
    }

    #[test]
    fn other_bytes_are_left_alone() {
        let (mut m, s) = machine();
        m.mem_mut().write_u8(s.site + 2, 0x88).unwrap();
        assert!(!install_at(&mut m, s.call, s.site, s.trampoline).unwrap());
        let mut head = [0u8; 5];
        m.mem().read_bytes(s.call, &mut head).unwrap();
        assert_eq!(head[..], synth::head_bytes()[..5]);
    }

    /// A `CallFunction` frame (`ret 0xc`) with its return slot at `slot`.
    fn frame(slot: u32, ret: u32) -> Frame {
        Frame { slot, after: slot + 16, ret, func: 0x10 }
    }

    #[test]
    fn a_frame_an_exception_unwound_is_dropped_at_the_next_call() {
        let mut s = ScriptCalls::empty();
        let (a, b) = (frame(0x1000, 0xa), frame(0x11fc, 0xb));
        assert!(s.enter(1, a));
        // A guest exception unwinds past A (no return), then a call higher up the stack.
        assert!(s.enter(1, b));
        assert_eq!(s.leave(1, b.after), Some(b), "B returns to its own caller");
        assert_eq!((s.stats().unwound, s.depth()), (1, 0));
    }

    #[test]
    fn script_on_a_second_thread_has_its_own_shadow_stack() {
        let mut s = ScriptCalls::empty();
        let (a, b, c) = (frame(0x5000, 0xa), frame(0x9000, 0xb), frame(0x4f00, 0xc));
        assert!(s.enter(1, a));
        assert!(s.enter(2, b));
        assert!(s.enter(1, c));
        assert_eq!(s.leave(1, c.after), Some(c));
        assert_eq!(s.leave(2, b.after), Some(b));
        assert_eq!(s.leave(1, a.after), Some(a));
        let st = s.stats();
        assert_eq!((st.unwound, st.mismatches, s.depth()), (0, 0, 0));
    }

    #[test]
    fn a_return_found_only_on_another_thread_is_a_mismatch_not_an_error() {
        let mut s = ScriptCalls::empty();
        let b = frame(0x9000, 0xb);
        assert!(s.enter(2, b));
        // The return comes in under another thread id: its frame is still found exactly.
        assert_eq!(s.leave(1, b.after), Some(b));
        assert_eq!((s.stats().mismatches, s.depth()), (1, 0));
        // No frame anywhere: none.
        assert_eq!(s.leave(1, 0x7000), None);
    }
}
