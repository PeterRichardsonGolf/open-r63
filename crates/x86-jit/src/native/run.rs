//! The native run loop: resume the guest on the CPU until it leaves through a thunk slot (or
//! the return sentinel), then let the ordinary host-call path ([`Machine::run_thunk`]) handle
//! the crossing, exactly as it does for translated code.
//!
//! Each resume is a fresh call of the `enter` stub from the current Rust frame, so a host
//! function that calls back into the guest (`Machine::call`) nests naturally: the inner call's
//! `enter` saves its own host RSP and returns to its own frame.

use guest_mem::Prot;

use super::fault::{self, FAULT_EXIT};
use super::os;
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

/// Native-mode state owned by a [`Machine`].
#[derive(Debug)]
pub(crate) struct Native {
    stubs: Stubs,
    /// Guest-to-host crossings so far.
    pub(crate) crossings: u64,
    /// The FS of each guest thread, by its TEB address (`Cpu::fs_base`).
    thread_blocks: os::ThreadBlocks,
    /// How the guest's `cpuid` is answered.
    cpuid: super::CpuidMode,
    /// Whether the guest's `rdtsc` reads the guest clock (see [`super::NativeOptions`]).
    virtual_tsc: bool,
    /// The hang watchdog, when on.
    watchdog: Option<os::Watchdog>,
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
        os::cpuid_teardown(self.cpuid);
        os::tsc_teardown(self.virtual_tsc);
        #[cfg(windows)]
        os::forget_guards();
        // SAFETY: moving the clock's cells home before the context page goes away.
        unsafe { crate::x87::relocate_virtual_clock(None) };
    }
}

/// A fault in guest code, as the fault handler recorded it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NativeFault {
    sig: i32,
    trap: u32,
    err: u32,
    addr: u32,
}

impl Native {
    /// No fault has happened yet, as far as a crash bundle is concerned.
    #[cfg(windows)]
    pub(crate) fn forget_context(&mut self) {
        self.last_ctx = None;
    }

    /// Maps the context block and the stub pages into identity memory and writes the stubs and
    /// every thunk slot. Sets DS and ES to `__USER_DS` for the 32-bit side.
    pub(crate) fn install(m: &mut Machine, opts: super::NativeOptions) -> Result<Native, ExecError> {
        let mem = m.mem_mut();
        mem.map(CTX_PAGE, 0x1000, Prot::RW)?;
        mem.map(THUNK_BASE, CTX_PAGE - THUNK_BASE, Prot::RX)?;
        mem.map(STUB_PAGE, 0x1000, Prot::RX)?;
        let (mut page, stubs) = stubs::page(STUB_PAGE, CTX_PAGE, os::STUB_KIND);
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
        os::load_data_segments();
        let thread_blocks = os::ThreadBlocks::new(m.cpu.fs_base)?;
        os::install_faults(&stubs)?;
        if !os::ensure_fault_stack() {
            eprintln!("[native] no roomy signal stack on this thread: the fault handler keeps the small one");
        }
        // The virtual clock's cells into guest memory, where the native clock stub reaches them.
        // SAFETY: the context page stays mapped while this machine lives; `Drop` moves them home.
        unsafe {
            crate::x87::relocate_virtual_clock(Some(super::clock::CLOCK_CELLS as usize as *mut _));
        }
        let cpuid = os::cpuid_setup(opts.cpuid);
        if let Err(e) = os::tsc_setup(opts.virtual_tsc) {
            os::cpuid_teardown(cpuid);
            // SAFETY: the page is still mapped; the cells go home before the machine fails.
            unsafe { crate::x87::relocate_virtual_clock(None) };
            return Err(e);
        }
        Ok(Native {
            stubs,
            crossings: 0,
            thread_blocks,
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
        let ctx = CTX_PAGE as usize as *mut Ctx;
        // SAFETY: the context block is a mapped read/write page at its real address; nothing
        // else touches it while the guest is not running.
        n.thread_blocks.select(teb, unsafe { &mut *ctx })?;
        if PREPARED.with(std::cell::Cell::get) != n.generation {
            // The machine moved to another host thread: its data segments and its per-thread
            // CPUID and TSC trapping, as `install` set them on the first.
            os::load_data_segments();
            os::cpuid_thread(n.cpuid);
            os::tsc_thread(n.virtual_tsc);
            PREPARED.with(|p| p.set(n.generation));
        }
        let enter = n.stubs.enter;
        // SAFETY: as above.
        unsafe {
            let c = &mut *ctx;
            c.gpr = self.cpu.gpr;
            c.eflags = (self.cpu.flags & FLAGS_KEPT) | 0x202;
            c.eip = self.cpu.eip;
            c.guest_cw = self.cpu.fpu.cw;
            c.guest_mxcsr = self.cpu.mxcsr;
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
        if f.sig == fault::WATCHDOG {
            return Err(self.watchdog_error(eip));
        }
        // Not for the guest's own handlers: they would need stack to work.
        self.check_stack(eip, esp)?;
        let unhandled = self.seh_chain_head() == seh::CHAIN_END;
        match f.sig {
            fault::ACCESS | fault::BUS => {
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
            fault::ARITHMETIC if f.trap == TRAP_DE => {
                if unhandled {
                    return Err(ExecError::Host(format!("divide error at 0x{eip:08x}")));
                }
                self.raise(seh::EXCEPTION_INT_DIVIDE_BY_ZERO, 0, eip, &[], eip, esp)
            }
            fault::ILLEGAL => {
                if unhandled {
                    return Err(ExecError::Unsupported {
                        eip,
                        mnemonic: "native".into(),
                    });
                }
                eprintln!("[native] illegal instruction at 0x{eip:08x}: raising it to the guest");
                self.raise(seh::EXCEPTION_ILLEGAL_INSTRUCTION, 0, eip, &[], eip, esp)
            }
            // The CPU's trap numbers are below 256; what is above is a Windows exception code.
            sig => Err(ExecError::Host(match f.trap {
                trap @ 0..256 => format!(
                    "native: signal {sig} (trap {trap}) in guest code at 0x{eip:08x} is not handled yet"
                ),
                code => format!(
                    "native: exception 0x{code:08x} in guest code at 0x{eip:08x} is not handled yet"
                ),
            })),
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
            os::ensure_fault_stack();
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

    /// An error when the guest has run off its stack (see `os/windows/stack_guard.rs`).
    #[cfg(windows)]
    fn check_stack(&self, eip: u32, esp: u32) -> Result<(), ExecError> {
        let Some((eip, esp)) = os::stack_overflowed(eip, esp) else { return Ok(()) };
        Err(ExecError::Host(format!("stack overflow in the game's code at 0x{eip:08x} (esp 0x{esp:08x})")))
    }

    /// Elsewhere the page below a stack is not mapped, and faults with a stack of its own for the handler.
    #[cfg(not(windows))]
    #[inline]
    #[expect(clippy::unnecessary_wraps, clippy::unused_self, reason = "the same on every system")]
    fn check_stack(&self, _: u32, _: u32) -> Result<(), ExecError> {
        Ok(())
    }

    /// Whether the armed watchdog has fired.
    fn watchdog_fired(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.watchdog.is_some()) && os::watchdog_fired()
    }

    fn run_native_loop(&mut self) -> Result<(), ExecError> {
        // The host has just written the arguments of this call on the guest's stack.
        self.check_stack(self.cpu.eip, self.cpu.gpr[cpu::ESP])?;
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
                self.check_stack(eip, self.cpu.gpr[cpu::ESP])?;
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
        self.thread_blocks.len()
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
        self.watchdog = limit.map(os::Watchdog::new).transpose()?;
        Ok(())
    }

    /// Native work for a module just loaded at `base`, before any of its code runs: its
    /// `cpuid` and `rdtsc` sites on the patched paths.
    pub(crate) fn module_loaded(m: &mut Machine, base: u32) -> Result<(), ExecError> {
        if m.native.is_none() {
            return Ok(());
        }
        // `perf` is a Linux tool.
        #[cfg(target_os = "linux")]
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
        super::cpuid::module_loaded(m, base)?;
        super::tsc::module_loaded(m, base)
    }
}
