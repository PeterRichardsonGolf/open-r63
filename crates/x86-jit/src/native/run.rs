//! The native run loop: resume the guest on the CPU until it leaves through a thunk slot (or
//! the return sentinel), then let the ordinary host-call path ([`Machine::run_thunk`]) handle
//! the crossing, exactly as it does for translated code.
//!
//! Each resume is a fresh call of the `enter` stub from the current Rust frame, so a host
//! function that calls back into the guest (`Machine::call`) nests naturally: the inner call's
//! `enter` saves its own host RSP and returns to its own frame.

use guest_mem::Prot;

use super::signals::{self, FAULT_EXIT};
use super::stubs::{self, Ctx, Stubs};
use crate::{ExecError, Machine, SENTINEL_RET, THUNK_BASE, THUNK_END, cpu, seh};

/// The context block's page: the last page of the thunk range is given up for it, so thunk
/// slots end at `CTX_PAGE` in native mode (3,584 slots; the game registers about 300).
pub(crate) const CTX_PAGE: u32 = 0xFFFF_E000;
/// The stub routines' page (the sentinel's slot sits in its last 16 bytes).
pub(crate) const STUB_PAGE: u32 = 0xFFFF_F000;
/// The EFLAGS bits a resume carries over: CF, PF, AF, ZF, SF, DF and OF. IF is always set; TF,
/// AC and the rest never are.
const FLAGS_KEPT: u32 = 0x0CD5;

/// Native machines made so far in the process (each one's thread preparation is keyed by it).
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    /// The native machine this thread was last prepared for (DS/ES, CPUID faulting, TSC).
    static PREPARED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Loads DS and ES with `__USER_DS` on the calling thread: 64-bit code ignores them and the
/// kernel keeps them, while every 32-bit memory access uses them.
fn load_data_segments() {
    // SAFETY: loading the user data selector, which is always valid.
    unsafe {
        std::arch::asm!("mov ds, {0:x}", "mov es, {0:x}", in(reg) 0x2Bu32);
    }
}

/// Native-mode state owned by a [`Machine`].
#[derive(Debug)]
pub(crate) struct Native {
    stubs: Stubs,
    /// Guest-to-host crossings so far.
    pub(crate) crossings: u64,
    /// FS selector per guest thread, keyed by its TEB address (`Cpu::fs_base`): one LDT entry
    /// each, made the first time that thread runs.
    fs_sels: super::fs_sels::FsSels,
    /// How the guest's `cpuid` is answered.
    cpuid: super::CpuidMode,
    /// Whether the guest's `rdtsc` reads the guest clock (see [`super::NativeOptions`]).
    virtual_tsc: bool,
    /// The hang watchdog, when on.
    watchdog: Option<super::watchdog::Watchdog>,
    /// Nesting of `run_native` (the watchdog arms for the outermost).
    depth: u32,
    /// The guest registers at the last fault.
    last_ctx: Option<super::NativeContext>,
    /// This machine's [`GENERATION`].
    generation: u64,
    /// Exits where the guest's x87 stack was not empty (TOP not 0) at a call to the host.
    pub(crate) x87_top_nonzero: u64,
}

impl Drop for Native {
    fn drop(&mut self) {
        super::cpuid::teardown(self.cpuid);
        super::tsc::teardown(self.virtual_tsc);
        // SAFETY: moving the clock's cells home before the context page goes away.
        unsafe { crate::x87::relocate_virtual_clock(None) };
    }
}

/// A fault in guest code, as the signal handler recorded it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NativeFault {
    sig: i32,
    trap: u32,
    err: u32,
    addr: u32,
}

impl Native {
    /// Maps the context block and the stub pages into identity memory and writes the stubs and
    /// every thunk slot. Sets DS and ES to `__USER_DS` for the 32-bit side.
    pub(crate) fn install(m: &mut Machine, opts: super::NativeOptions) -> Result<Native, ExecError> {
        let mem = m.mem_mut();
        mem.map(CTX_PAGE, 0x1000, Prot::RW)?;
        mem.map(THUNK_BASE, CTX_PAGE - THUNK_BASE, Prot::RX)?;
        mem.map(STUB_PAGE, 0x1000, Prot::RX)?;
        let (mut page, stubs) = stubs::page(STUB_PAGE, CTX_PAGE);
        let sentinel = stubs::slot(SENTINEL_RET, CTX_PAGE, stubs.common_exit);
        let at = (SENTINEL_RET - STUB_PAGE) as usize;
        page[at..at + sentinel.len()].copy_from_slice(&sentinel);
        mem.write_bytes(STUB_PAGE, &page)?;
        let mut slots = vec![0xCCu8; (CTX_PAGE - THUNK_BASE) as usize];
        for i in 0..(CTX_PAGE - THUNK_BASE) / 16 {
            let addr = THUNK_BASE + 16 * i;
            let s = raw_slot(addr, CTX_PAGE + stubs::off::EXIT_EIP, stubs.common_exit);
            slots[(16 * i) as usize..(16 * i) as usize + s.len()].copy_from_slice(&s);
        }
        mem.write_bytes(THUNK_BASE, &slots)?;
        load_data_segments();
        // The main guest thread's FS: LDT entry 0 for its TEB.
        let main = m.cpu.fs_base;
        let fs_sels = super::fs_sels::FsSels::new((main, signals::ldt_set(0, main)?));
        signals::install(stubs.landing);
        if !super::altstack::ensure() {
            eprintln!("[native] no roomy signal stack on this thread: the fault handler keeps the small one");
        }
        // The virtual clock's cells into guest memory, where the native clock stub reaches them.
        // SAFETY: the context page stays mapped while this machine lives; `Drop` moves them home.
        unsafe {
            crate::x87::relocate_virtual_clock(Some(super::clock::CLOCK_CELLS as usize as *mut _));
        }
        let cpuid = super::cpuid::setup(opts.cpuid);
        if let Err(e) = super::tsc::setup(opts.virtual_tsc) {
            super::cpuid::teardown(cpuid);
            // SAFETY: the page is still mapped; the cells go home before the machine fails.
            unsafe { crate::x87::relocate_virtual_clock(None) };
            return Err(e);
        }
        Ok(Native {
            stubs,
            crossings: 0,
            fs_sels,
            cpuid,
            virtual_tsc: opts.virtual_tsc,
            watchdog: None,
            depth: 0,
            last_ctx: None,
            generation: {
                let g = GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                PREPARED.with(|p| p.set(g));
                g
            },
            x87_top_nonzero: 0,
        })
    }
}

/// `mov dword [exit_eip], slot; jmp common_exit` as raw bytes (15): `C7 05 disp32 imm32`, then
/// `E9 rel32`. Assembling 3,584 slots one by one costs too much at start-up.
fn raw_slot(slot: u32, exit_eip: u32, common_exit: u32) -> [u8; 15] {
    let mut b = [0u8; 15];
    b[0] = 0xC7;
    b[1] = 0x05;
    b[2..6].copy_from_slice(&exit_eip.to_le_bytes());
    b[6..10].copy_from_slice(&slot.to_le_bytes());
    b[10] = 0xE9;
    b[11..15].copy_from_slice(&common_exit.wrapping_sub(slot + 15).to_le_bytes());
    b
}

impl Machine {
    /// One resume: guest state from `Cpu` to the context block, run until the next crossing,
    /// and back. On return `cpu.eip` is the slot (or sentinel) the guest left through.
    pub(crate) fn native_resume(&mut self) -> Result<Option<NativeFault>, ExecError> {
        let teb = self.cpu.fs_base;
        let n = self.native.as_mut().expect("native mode");
        // A guest thread running for the first time gets the next LDT entry.
        let fs_sel = n.fs_sels.get_or_add(teb, |entry| signals::ldt_set(entry, teb))?;
        if PREPARED.with(std::cell::Cell::get) != n.generation {
            // The machine moved to another host thread: its data segments and its per-thread
            // CPUID and TSC trapping, as `install` set them on the first.
            load_data_segments();
            if n.cpuid == super::CpuidMode::Faulting {
                super::cpuid::set_faulting(true);
            }
            if n.virtual_tsc {
                super::tsc::set_trapping(true);
            }
            PREPARED.with(|p| p.set(n.generation));
        }
        let enter = n.stubs.enter;
        let ctx = CTX_PAGE as usize as *mut Ctx;
        // SAFETY: the context block is a mapped read/write page at its real address; nothing
        // else touches it while the guest is not running.
        unsafe {
            let c = &mut *ctx;
            c.gpr = self.cpu.gpr;
            c.eflags = (self.cpu.flags & FLAGS_KEPT) | 0x202;
            c.eip = self.cpu.eip;
            c.guest_cw = self.cpu.fpu.cw;
            c.guest_mxcsr = self.cpu.mxcsr;
            c.fs_sel = u32::from(fs_sel);
            let f: extern "C" fn() = std::mem::transmute(enter as usize);
            f();
            let c = &*ctx;
            self.cpu.gpr = c.gpr;
            self.cpu.flags = c.eflags;
            self.cpu.eip = c.exit_eip;
            self.cpu.fpu.cw = c.guest_cw;
            self.cpu.mxcsr = c.guest_mxcsr;
            if c.exit_eip != FAULT_EXIT && (c.guest_sw >> 11) & 7 != 0 {
                // The guest called out with values on its x87 stack (MSVC code never does). The
                // host leaves the x87 registers alone, so it is harmless, but counted.
                let n = self.native.as_mut().expect("native mode");
                if n.x87_top_nonzero == 0 {
                    eprintln!(
                        "[native] x87 stack not empty at a call out (to 0x{:08x}); counted in exec.x87_top_nonzero",
                        c.exit_eip
                    );
                }
                n.x87_top_nonzero += 1;
            }
            if c.exit_eip == FAULT_EXIT {
                self.cpu.eip = c.eip;
                return Ok(Some(NativeFault {
                    sig: c.fault_sig as i32,
                    trap: c.fault_trap,
                    err: c.fault_err,
                    addr: c.fault_addr,
                }));
            }
        }
        Ok(None)
    }

    /// A guest fault, raised to guest SEH as the translator raises the same fault (same codes,
    /// same parameters, the same error when no handler is installed).
    fn native_fault(&mut self, f: NativeFault) -> Result<(), ExecError> {
        const TRAP_DE: u32 = 0;
        const TRAP_PF: u32 = 14;
        let eip = self.cpu.eip;
        let esp = self.cpu.gpr[cpu::ESP];
        let ctx = super::NativeContext {
            eip,
            eflags: self.cpu.flags,
            gpr: self.cpu.gpr,
            signal: f.sig,
        };
        if let Some(n) = self.native.as_mut() {
            n.last_ctx = Some(ctx);
        }
        if f.sig == libc::SIGXCPU {
            return Err(self.watchdog_error(eip));
        }
        let unhandled = self.seh_chain_head() == seh::CHAIN_END;
        match f.sig {
            libc::SIGSEGV | libc::SIGBUS => {
                // A page fault names its address; a general-protection fault (a bad selector, a
                // non-canonical access) has none, as on Windows.
                let (addr, write) = if f.trap == TRAP_PF {
                    (f.addr, f.err & 2 != 0)
                } else {
                    (0xFFFF_FFFF, false)
                };
                self.last_fault = Some(crate::Fault {
                    eip,
                    addr,
                    write,
                    gpr: self.cpu.gpr,
                });
                self.count_access_fault();
                if unhandled {
                    return Err(ExecError::PageFault { eip, addr, write });
                }
                let params = [u32::from(write), addr];
                self.raise(seh::EXCEPTION_ACCESS_VIOLATION, 0, eip, &params, eip, esp)?;
                self.mark_access_dispatch();
                Ok(())
            }
            libc::SIGFPE if f.trap == TRAP_DE => {
                if unhandled {
                    return Err(ExecError::Host(format!("divide error at 0x{eip:08x}")));
                }
                self.raise(seh::EXCEPTION_INT_DIVIDE_BY_ZERO, 0, eip, &[], eip, esp)
            }
            libc::SIGILL => {
                if unhandled {
                    return Err(ExecError::Unsupported {
                        eip,
                        mnemonic: "native".into(),
                    });
                }
                eprintln!("[native] illegal instruction at 0x{eip:08x}: raising it to the guest");
                self.raise(seh::EXCEPTION_ILLEGAL_INSTRUCTION, 0, eip, &[], eip, esp)
            }
            sig => Err(ExecError::Host(format!(
                "native: signal {sig} (trap {}) in guest code at 0x{eip:08x} is not handled yet",
                f.trap
            ))),
        }
    }

    /// The native counterpart of the translator's dispatch loop: resume the guest, and handle
    /// each crossing with the ordinary host-call path. Returns when the guest returns to the
    /// call sentinel.
    pub(crate) fn run_native(&mut self) -> Result<(), ExecError> {
        let n = self.native.as_mut().expect("native mode");
        n.depth += 1;
        let outer = n.depth == 1;
        if outer {
            // One thread-local read once this thread has it (a machine may run on another thread
            // than the one that made it).
            super::altstack::ensure();
        }
        if outer && let Some(w) = &n.watchdog {
            w.arm();
        }
        let r = self.run_native_loop();
        let n = self.native.as_mut().expect("native mode");
        n.depth -= 1;
        if outer && let Some(w) = &n.watchdog {
            w.disarm();
        }
        r
    }

    /// The watchdog's error for a call stopped at `eip`.
    fn watchdog_error(&self, eip: u32) -> ExecError {
        let limit = self
            .native
            .as_ref()
            .and_then(|n| n.watchdog.as_ref())
            .map_or(std::time::Duration::ZERO, |w| w.limit);
        ExecError::Host(format!(
            "native watchdog: one guest call used more than {limit:?} of CPU time (stopped at eip 0x{eip:08x})"
        ))
    }

    /// Whether the armed watchdog has fired.
    fn watchdog_fired(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.watchdog.is_some())
            && super::watchdog::FIRED.load(std::sync::atomic::Ordering::Acquire)
    }

    fn run_native_loop(&mut self) -> Result<(), ExecError> {
        loop {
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
                // The guest reached the slot with `call` (or `jmp` through an import): ESP points
                // at the return address, exactly as the host-call path expects.
                let top = self.cpu.fpu.top;
                self.run_thunk(eip)?;
                let now = self.cpu.fpu.top;
                if now == top.wrapping_sub(1) & 7 && self.cpu.eip != SENTINEL_RET {
                    // A float return (`fpu_push`) to guest code: the CPU's ST(0) gets it at the
                    // next resume. (Returned straight to a host caller, it stays where the host
                    // reads it.)
                    let v = self.cpu.fpu.st[usize::from(now)];
                    self.cpu.fpu.tag |= 1 << now;
                    self.cpu.fpu.top = top;
                    // SAFETY: the context block is mapped; the guest is not running.
                    unsafe {
                        let c = &mut *(CTX_PAGE as usize as *mut Ctx);
                        c.fret = v;
                        c.fret_pending = 1;
                    }
                } else if now != top {
                    return Err(ExecError::Host(format!(
                        "native: the host function at 0x{eip:08x} changed the x87 stack other \
                         than by one float return"
                    )));
                }
                if let Some(n) = self.native.as_mut() {
                    n.crossings += 1;
                }
                if self.watchdog_fired() {
                    return Err(self.watchdog_error(eip));
                }
                continue;
            }
            if let Some(f) = self.native_resume()? {
                self.native_fault(f)?;
            }
            if self.watchdog_fired() {
                return Err(self.watchdog_error(self.cpu.eip));
            }
        }
    }
}

impl Native {
    pub(crate) fn crossings(&self) -> u64 {
        self.crossings
    }

    pub(crate) fn teb_selectors(&self) -> usize {
        self.fs_sels.len()
    }

    pub(crate) fn cpuid_mode(&self) -> super::CpuidMode {
        self.cpuid
    }

    pub(crate) fn virtual_tsc(&self) -> bool {
        self.virtual_tsc
    }

    pub(crate) fn x87_top_nonzero(&self) -> u64 {
        self.x87_top_nonzero
    }

    pub(crate) fn last_context(&self) -> Option<super::NativeContext> {
        self.last_ctx
    }

    /// Restarts the allowance of the running call (see [`Machine::native_watchdog_kick`]).
    pub(crate) fn watchdog_kick(&mut self) {
        if self.depth > 0
            && let Some(w) = &self.watchdog
        {
            w.arm();
        }
    }

    pub(crate) fn set_watchdog(&mut self, limit: Option<std::time::Duration>) -> Result<(), ExecError> {
        self.watchdog = limit.map(super::watchdog::Watchdog::new).transpose()?;
        Ok(())
    }

    /// Native work for a module just loaded at `base`, before any of its code runs: its
    /// `cpuid` sites on the patched path.
    pub(crate) fn module_loaded(m: &mut Machine, base: u32) -> Result<(), ExecError> {
        if m.native.is_none() {
            return Ok(());
        }
        if std::env::var("RS3_PERF_MAP").as_deref() == Ok("1")
            && let Some(img) = m.module(base)
        {
            let exports: Vec<(String, u32)> = img.exports.iter().map(|(k, &v)| (k.clone(), v)).collect();
            let lines = super::perf_map_lines(&img.name, img.base, img.size, &exports);
            let path = format!("/tmp/perf-{}.map", std::process::id());
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                use std::io::Write;
                let _ = f.write_all(lines.as_bytes());
            }
        }
        super::cpuid::module_loaded(m, base)
    }
}
