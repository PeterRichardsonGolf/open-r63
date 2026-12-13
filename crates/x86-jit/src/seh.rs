//! Guest structured exception handling (x86 `fs:[0]` frame chain).
//!
//! Dispatch is a state machine driven by thunks: no Rust stack frame is held while a guest
//! handler runs, because handlers may never return (a C++ `catch` resumes via
//! `_JumpToContinuation`). To call a handler, the host pushes its four arguments and the
//! return address [`Machine`]'s SEH return thunk, then jumps to it ([`HostRet::Jump`]). When
//! the handler returns, the thunk reads its disposition and continues the dispatch.
//!
//! - `RaiseException` and guest faults (access violation, integer divide) start a dispatch with
//!   an `EXCEPTION_RECORD` and a `CONTEXT` built on the guest stack below ESP.
//! - `RtlUnwind` calls every handler from `fs:[0]` up to the target frame with
//!   `EXCEPTION_UNWINDING`, unlinking each, then returns to its caller.
//! - A dispatch whose record lies below the guest ESP is dead (the stack moved past it, e.g.
//!   after a C++ catch); dead dispatches are dropped whenever one starts or a call ends.

use crate::cpu::{EAX, EBP, ESP};
use crate::{ExecError, HostRet, Machine};

/// End of the `fs:[0]` chain.
pub const CHAIN_END: u32 = 0xFFFF_FFFF;
pub const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub const EXCEPTION_INT_DIVIDE_BY_ZERO: u32 = 0xC000_0094;
pub const EXCEPTION_ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
pub const STATUS_NONCONTINUABLE_EXCEPTION: u32 = 0xC000_0025;
pub const STATUS_INVALID_DISPOSITION: u32 = 0xC000_0026;
pub const STATUS_UNWIND: u32 = 0xC000_0027;
const EXCEPTION_NONCONTINUABLE: u32 = 1;
const EXCEPTION_UNWINDING: u32 = 2;
const EXCEPTION_EXIT_UNWIND: u32 = 4;
const EXCEPTION_MAXIMUM_PARAMETERS: u32 = 15;

const RECORD_SIZE: u32 = 0x50;
const CONTEXT_SIZE: u32 = 0x2CC;
/// `CONTEXT_i386 | CONTROL | INTEGER | SEGMENTS`
const CONTEXT_FULL: u32 = 0x0001_0007;

/// `CONTEXT` field offsets (x86).
mod ctx {
    pub const FLAGS: u32 = 0x00;
    pub const FLOAT_CW: u32 = 0x1C;
    pub const FLOAT_SW: u32 = 0x20;
    pub const FLOAT_TW: u32 = 0x24;
    pub const SEG_FS: u32 = 0x90;
    /// EDI, ESI, EBX, EDX, ECX, EAX in this order from 0x9C.
    pub const EDI: u32 = 0x9C;
    pub const EBP: u32 = 0xB4;
    pub const EIP: u32 = 0xB8;
    pub const SEG_CS: u32 = 0xBC;
    pub const EFLAGS: u32 = 0xC0;
    pub const ESP: u32 = 0xC4;
    pub const SEG_SS: u32 = 0xC8;
}

/// `gpr` indices in `CONTEXT` order from `ctx::EDI`: EDI, ESI, EBX, EDX, ECX, EAX.
const CTX_GPRS: [usize; 6] = [7, 6, 3, 2, 1, 0];

#[derive(Debug, Clone, Copy)]
struct Unwind {
    target: u32,
    ret_eip: u32,
    ret_esp: u32,
    retval: u32,
    /// EBX, EBP, ESI, EDI at the `RtlUnwind` call (callee-saved for its caller).
    saved: [u32; 4],
}

#[derive(Debug, Clone, Copy)]
struct Dispatch {
    record: u32,
    context: u32,
    /// The frame whose handler is running (or runs next).
    frame: u32,
    /// ESP from which each handler call pushes its arguments.
    base_esp: u32,
    unwind: Option<Unwind>,
    /// A guest access fault being dispatched (counted in [`FaultStats`]).
    access: bool,
}

/// Guest access faults by outcome (`Machine::fault_stats`, live telemetry). A handler that
/// resumes at the faulting instruction reads the registers there, so these counts say whether
/// exact registers at a fault matter in play (translator-v2 spec section 11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaultStats {
    /// Access faults in translated code.
    pub access: u64,
    /// Of those, the ones dispatched to a guest handler (the rest end the run).
    pub to_seh: u64,
    /// Handlers that resumed execution at the faulting instruction.
    pub resumed: u64,
    /// Catches that unwound past the faulting frame (`RtlUnwind` with its record).
    pub caught: u64,
}

/// One guest thread's in-flight exception dispatches. Each thread has its own stack, so
/// the running thread's lives in the [`Machine`] and the others' are parked by the thread
/// scheduler ([`Machine::swap_seh_stack`]).
#[derive(Debug, Default)]
pub struct SehStack(Vec<Dispatch>);

#[derive(Debug, Default)]
pub struct SehState {
    stack: SehStack,
    /// Thunk address handlers return to.
    pub(crate) ret_thunk: u32,
    /// Handler of the dispatcher's own frame (see [`Machine::call_handler`]).
    pub(crate) nested_thunk: u32,
    /// Telemetry: exceptions dispatched and handler calls made.
    pub dispatches: u64,
    pub handler_calls: u64,
    pub(crate) faults: FaultStats,
    /// `RS3_TRACE_SEH=1`: log every dispatch, handler call and disposition to stderr.
    pub(crate) trace: bool,
}

impl Machine {
    /// Guest access faults so far, by outcome.
    pub fn fault_stats(&self) -> FaultStats {
        self.seh.faults
    }

    /// Marks the dispatch just raised as a guest access fault ([`FaultStats`]).
    pub(crate) fn mark_access_dispatch(&mut self) {
        if let Some(d) = self.seh.stack.0.last_mut() {
            d.access = true;
        }
        self.seh.faults.to_seh += 1;
    }

    /// Counts a guest access fault in translated code ([`FaultStats::access`]).
    pub(crate) fn count_access_fault(&mut self) {
        self.seh.faults.access += 1;
    }

    /// Installs `stack` as the running thread's dispatch stack and returns the previous one
    /// (the thread scheduler calls this on every switch).
    pub fn swap_seh_stack(&mut self, stack: SehStack) -> SehStack {
        std::mem::replace(&mut self.seh.stack, stack)
    }

    /// Dispatches still waiting for a handler to return (telemetry/tests).
    pub fn seh_pending(&self) -> usize {
        let esp = self.cpu().gpr[ESP];
        self.seh
            .stack
            .0
            .iter()
            .filter(|d| d.base_esp >= esp)
            .count()
    }

    /// Drops dispatches the stack has moved past: their handler-call area (`base_esp`, below
    /// which each handler's arguments sit) is below `esp`. Such a dispatch was abandoned by a
    /// catch, and its handler will never return.
    pub(crate) fn seh_prune(&mut self, esp: u32) {
        while self.seh.stack.0.last().is_some_and(|d| d.base_esp < esp) {
            self.seh.stack.0.pop();
        }
    }

    /// The frame where searches started on this thread stop: the chain head when the
    /// innermost active [`Machine::call`] on this thread began, or the end of the chain.
    fn seh_boundary(&self) -> u32 {
        let fs = self.cpu().fs_base;
        self.call_bounds
            .iter()
            .rev()
            .find(|b| b.0 == fs)
            .map_or(CHAIN_END, |b| b.1)
    }

    pub(crate) fn seh_chain_head(&self) -> u32 {
        self.mem().read_u32(self.cpu().fs_base).unwrap_or(CHAIN_END)
    }

    fn write_context(&mut self, at: u32, eip: u32, esp: u32) -> Result<(), ExecError> {
        self.mem_mut()
            .write_bytes(at, &[0u8; CONTEXT_SIZE as usize])?;
        let cpu = self.cpu();
        let gprs = CTX_GPRS.map(|i| cpu.gpr[i]);
        let (ebp, flags, fpu) = (cpu.gpr[EBP], cpu.flags, cpu.fpu);
        let mem = self.mem_mut();
        mem.write_u32(at + ctx::FLAGS, CONTEXT_FULL)?;
        mem.write_u32(at + ctx::FLOAT_CW, u32::from(fpu.cw))?;
        mem.write_u32(
            at + ctx::FLOAT_SW,
            u32::from(fpu.sw & !0x3800) | (u32::from(fpu.top & 7) << 11),
        )?;
        mem.write_u32(at + ctx::FLOAT_TW, u32::from(fpu.tag))?;
        mem.write_u32(at + ctx::SEG_FS, 0x3B)?;
        for (k, v) in gprs.into_iter().enumerate() {
            mem.write_u32(at + ctx::EDI + 4 * k as u32, v)?;
        }
        mem.write_u32(at + ctx::EBP, ebp)?;
        mem.write_u32(at + ctx::EIP, eip)?;
        mem.write_u32(at + ctx::SEG_CS, 0x1B)?;
        mem.write_u32(at + ctx::EFLAGS, flags)?;
        mem.write_u32(at + ctx::ESP, esp)?;
        mem.write_u32(at + ctx::SEG_SS, 0x23)?;
        Ok(())
    }

    /// Loads the integer and control registers from a guest `CONTEXT`.
    fn restore_context(&mut self, at: u32) -> Result<(), ExecError> {
        let mem = self.mem();
        let mut vals = [0u32; 6];
        for (k, v) in vals.iter_mut().enumerate() {
            *v = mem.read_u32(at + ctx::EDI + 4 * k as u32)?;
        }
        let ebp = mem.read_u32(at + ctx::EBP)?;
        let eip = mem.read_u32(at + ctx::EIP)?;
        let flags = mem.read_u32(at + ctx::EFLAGS)?;
        let esp = mem.read_u32(at + ctx::ESP)?;
        let cpu = self.cpu_mut();
        for (k, &i) in CTX_GPRS.iter().enumerate() {
            cpu.gpr[i] = vals[k];
        }
        cpu.gpr[EBP] = ebp;
        cpu.gpr[ESP] = esp;
        cpu.eip = eip;
        cpu.flags = flags;
        Ok(())
    }

    /// Reserves an `EXCEPTION_RECORD` + `CONTEXT` below the guest ESP; returns
    /// `(record, context)`. Handler arguments are pushed below `record`.
    fn exception_area(&self) -> (u32, u32) {
        let esp = self.cpu().gpr[ESP];
        let record = (esp - RECORD_SIZE - CONTEXT_SIZE - 64) & !15;
        (record, record + RECORD_SIZE)
    }

    /// Starts dispatching an exception: builds the record and context and calls the first
    /// handler on the chain. `ctx_eip`/`ctx_esp` are the state execution would resume at.
    pub(crate) fn raise(
        &mut self,
        code: u32,
        flags: u32,
        address: u32,
        params: &[u32],
        ctx_eip: u32,
        ctx_esp: u32,
    ) -> Result<(), ExecError> {
        self.seh_prune(self.cpu().gpr[ESP]);
        let frame = self.seh_chain_head();
        if frame == CHAIN_END || frame == self.seh_boundary() {
            return Err(ExecError::UnhandledException { code, eip: address });
        }
        let (record, context) = self.exception_area();
        let n = (params.len() as u32).min(EXCEPTION_MAXIMUM_PARAMETERS);
        let mem = self.mem_mut();
        mem.write_bytes(record, &[0u8; RECORD_SIZE as usize])?;
        mem.write_u32(record, code)?;
        mem.write_u32(record + 4, flags)?;
        mem.write_u32(record + 0xC, address)?;
        mem.write_u32(record + 0x10, n)?;
        for (i, &p) in params.iter().take(n as usize).enumerate() {
            mem.write_u32(record + 0x14 + 4 * i as u32, p)?;
        }
        self.write_context(context, ctx_eip, ctx_esp)?;
        self.seh.dispatches += 1;
        if self.seh.trace {
            eprintln!(
                "[seh] raise 0x{code:08x} at 0x{address:08x} esp=0x{:08x} head=0x{frame:08x} params={params:x?}",
                self.cpu().gpr[ESP]
            );
        }
        self.seh.stack.0.push(Dispatch {
            record,
            context,
            frame,
            base_esp: record,
            unwind: None,
            access: false,
        });
        self.call_handler()
    }

    /// Address of the dispatcher frame pushed around each handler call of dispatch `d`.
    fn dispatcher_frame(d: &Dispatch) -> u32 {
        d.base_esp - 12
    }

    /// Calls the handler of the top dispatch's current frame. Like Windows' `ExecuteHandler2`,
    /// the call is wrapped in a dispatcher frame `{next, nested handler, establisher}` linked at
    /// `fs:[0]`: msvcr71's `_UnwindNestedFrames` writes `fs:[0]->pNext`, which must land there
    /// and not in the user's frame.
    fn call_handler(&mut self) -> Result<(), ExecError> {
        let d = *self.seh.stack.0.last().expect("a dispatch is active");
        let handler = self.mem().read_u32(d.frame.wrapping_add(4))?;
        let disp = Self::dispatcher_frame(&d);
        let head = self.seh_chain_head();
        let fs = self.cpu().fs_base;
        let nested = self.seh.nested_thunk;
        let mem = self.mem_mut();
        mem.write_u32(disp, head)?;
        mem.write_u32(disp + 4, nested)?;
        mem.write_u32(disp + 8, d.frame)?;
        mem.write_u32(fs, disp)?;
        let mut sp = disp;
        for v in [0, d.context, d.frame, d.record, self.seh.ret_thunk] {
            sp = sp.wrapping_sub(4);
            self.mem_mut().write_u32(sp, v)?;
        }
        self.seh.handler_calls += 1;
        if self.seh.trace {
            eprintln!(
                "[seh]   call handler 0x{handler:08x} frame=0x{:08x}{}",
                d.frame,
                if d.unwind.is_some() {
                    " (unwinding)"
                } else {
                    ""
                }
            );
        }
        let cpu = self.cpu_mut();
        cpu.gpr[ESP] = sp;
        cpu.eip = handler;
        Ok(())
    }

    /// Continues an `RtlUnwind`: calls the next handler, or returns to `RtlUnwind`'s caller
    /// once the target frame is at the head of the chain.
    fn continue_unwind(&mut self) -> Result<(), ExecError> {
        let d = *self.seh.stack.0.last().expect("a dispatch is active");
        let u = d.unwind.expect("an unwind is active");
        let boundary = self.seh_boundary();
        if d.frame == u.target || d.frame == CHAIN_END || d.frame == boundary {
            // An exit unwind (no target) stops at the host call boundary too.
            if d.frame != u.target && u.target != CHAIN_END {
                return Err(ExecError::Host(format!(
                    "RtlUnwind: target frame 0x{:08x} is not on the chain",
                    u.target
                )));
            }
            self.seh.stack.0.pop();
            let cpu = self.cpu_mut();
            [cpu.gpr[3], cpu.gpr[EBP], cpu.gpr[6], cpu.gpr[7]] = u.saved;
            cpu.gpr[ESP] = u.ret_esp;
            cpu.gpr[EAX] = u.retval;
            cpu.eip = u.ret_eip;
            return Ok(());
        }
        self.call_handler()
    }

    /// The handler of the top dispatch returned with its disposition in EAX.
    fn handler_returned(&mut self) -> Result<(), ExecError> {
        // A handler returning above a deeper dispatch abandoned it (e.g. a rethrow caught
        // inside the handler); this return belongs to the dispatch whose area we are in.
        self.seh_prune(self.cpu().gpr[ESP]);
        let Some(d) = self.seh.stack.0.last().copied() else {
            return Err(ExecError::Host(
                "exception handler returned with no dispatch active".into(),
            ));
        };
        // Pop the dispatcher frame (Windows: `mov esp, fs:[0]; pop fs:[0]`).
        let fs = self.cpu().fs_base;
        let head = self.mem().read_u32(fs)?;
        let restored = self.mem().read_u32(head)?;
        self.mem_mut().write_u32(fs, restored)?;
        let next = self.mem().read_u32(d.frame)?;
        if self.seh.trace {
            eprintln!(
                "[seh]   handler returned {} (frame 0x{:08x}, next 0x{next:08x})",
                self.cpu().gpr[EAX],
                d.frame
            );
        }
        if d.unwind.is_some() {
            // The handler has run its cleanup; unlink its frame.
            let fs = self.cpu().fs_base;
            self.mem_mut().write_u32(fs, next)?;
            self.seh.stack.0.last_mut().expect("active").frame = next;
            return self.continue_unwind();
        }
        let code = self.mem().read_u32(d.record)?;
        let flags = self.mem().read_u32(d.record + 4)?;
        let address = self.mem().read_u32(d.record + 0xC)?;
        match self.cpu().gpr[EAX] {
            0 => {
                self.seh.stack.0.pop();
                if d.access {
                    self.seh.faults.resumed += 1;
                }
                if flags & EXCEPTION_NONCONTINUABLE != 0 {
                    let esp = self.cpu().gpr[ESP];
                    let eip = self.cpu().eip;
                    return self.raise(
                        STATUS_NONCONTINUABLE_EXCEPTION,
                        EXCEPTION_NONCONTINUABLE,
                        address,
                        &[],
                        eip,
                        esp,
                    );
                }
                self.restore_context(d.context)
            }
            // ContinueSearch; nested and collided dispositions also move on.
            1..=3 => {
                if next == CHAIN_END || next == self.seh_boundary() {
                    self.seh.stack.0.pop();
                    return Err(ExecError::UnhandledException { code, eip: address });
                }
                self.seh.stack.0.last_mut().expect("active").frame = next;
                self.call_handler()
            }
            _ => {
                self.seh.stack.0.pop();
                Err(ExecError::UnhandledException {
                    code: STATUS_INVALID_DISPOSITION,
                    eip: address,
                })
            }
        }
    }
}

/// Handler of the dispatcher frame: an exception raised inside a handler, or an unwind
/// passing through, moves on (cdecl, `ExceptionContinueSearch`).
pub(crate) fn nested_handler(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.set_eax(1);
    Ok(HostRet::Ret)
}

/// Return thunk for guest exception handlers.
pub(crate) fn handler_return(m: &mut Machine) -> Result<HostRet, ExecError> {
    m.handler_returned()?;
    Ok(HostRet::Jump)
}

/// `void RaiseException(DWORD code, DWORD flags, DWORD nargs, const ULONG_PTR* args)`
/// (stdcall). Continuing execution resumes after the call.
pub fn raise_exception(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (code, flags, nargs, args) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let n = nargs.min(EXCEPTION_MAXIMUM_PARAMETERS);
    let mut params = Vec::with_capacity(n as usize);
    for i in 0..n {
        params.push(m.mem().read_u32(args.wrapping_add(4 * i))?);
    }
    let esp = m.cpu().gpr[ESP];
    let ret = m.mem().read_u32(esp)?;
    m.raise(
        code,
        flags & EXCEPTION_NONCONTINUABLE,
        ret,
        &params,
        ret,
        esp + 4 + 16,
    )?;
    Ok(HostRet::Jump)
}

/// `void RtlUnwind(PVOID target_frame, PVOID target_ip, PEXCEPTION_RECORD, PVOID retval)`
/// (stdcall). Calls each handler above `target_frame` with `EXCEPTION_UNWINDING`, unlinking
/// it, then returns to the caller with EAX = `retval` and the callee-saved registers intact.
pub fn rtl_unwind(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (target, _target_ip, record_in, retval) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let esp = m.cpu().gpr[ESP];
    let ret = m.mem().read_u32(esp)?;
    let ret_esp = esp + 4 + 16;
    m.seh_prune(esp);
    let (scratch, context) = m.exception_area();
    let record = if record_in == 0 {
        let mem = m.mem_mut();
        mem.write_bytes(scratch, &[0u8; RECORD_SIZE as usize])?;
        mem.write_u32(scratch, STATUS_UNWIND)?;
        mem.write_u32(scratch + 0xC, ret)?;
        scratch
    } else {
        record_in
    };
    let mut flags = m.mem().read_u32(record + 4)? | EXCEPTION_UNWINDING;
    if target == 0 || target == CHAIN_END {
        flags |= EXCEPTION_EXIT_UNWIND;
    }
    m.mem_mut().write_u32(record + 4, flags)?;
    m.write_context(context, ret, ret_esp)?;
    let cpu = m.cpu();
    let saved = [cpu.gpr[3], cpu.gpr[EBP], cpu.gpr[6], cpu.gpr[7]];
    let frame = m.seh_chain_head();
    // A catch of a guest access fault: count it once, on its first unwind.
    if let Some(d) = m.seh.stack.0.iter_mut().rev().find(|d| d.access && d.record == record) {
        d.access = false;
        m.seh.faults.caught += 1;
    }
    if m.seh.trace {
        eprintln!("[seh] RtlUnwind to 0x{target:08x} from 0x{frame:08x}, returns to 0x{ret:08x}");
    }
    m.seh.stack.0.push(Dispatch {
        record,
        context,
        frame,
        base_esp: scratch,
        unwind: Some(Unwind {
            target: if target == 0 { CHAIN_END } else { target },
            ret_eip: ret,
            ret_esp,
            retval,
            saved,
        }),
        access: false,
    });
    m.continue_unwind()?;
    Ok(HostRet::Jump)
}
