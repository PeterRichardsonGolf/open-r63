//! Slim reader/writer locks, condition variables and one-time initialisation. Their state is the
//! guest's own word (a zeroed one is ready to use, as on Windows); who waits is in the thread
//! scheduler ([`crate::thread::Wait`]), so nothing has to be created or destroyed.
//!
//! Windows XP, the version the guest is told it runs on, has none of these: programs that import
//! them get them, but `GetProcAddress` does not find them (see `module::NOT_IN_XP`).

use std::time::Duration;

use x86_jit::{ExecError, HostRet, Machine};

use crate::clock::Instant;
use crate::thread::{Wait, block};
use crate::{set_last_error, state_mut};

/// A lock word: 0 when free, [`EXCLUSIVE`] when held alone, `readers * ONE_READER + 1` when shared.
const EXCLUSIVE: u32 = 1;
const ONE_READER: u32 = 0x10;

const ERROR_TIMEOUT: u32 = 1460;
const INFINITE: u32 = 0xFFFF_FFFF;
const CONDITION_VARIABLE_LOCKMODE_SHARED: u32 = 1;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// Whether a lock with this word can be taken now. A reader gets in beside other readers even
/// when a writer waits: a thread that already reads can then never block itself.
pub(crate) fn can_take(word: u32, shared: bool) -> bool {
    word == 0 || (shared && word != EXCLUSIVE)
}

fn try_take(m: &mut Machine, lock: u32, shared: bool) -> Result<bool, ExecError> {
    let word = m.mem().read_u32(lock)?;
    if !can_take(word, shared) {
        return Ok(false);
    }
    let next = if shared {
        word.max(1) + ONE_READER
    } else {
        EXCLUSIVE
    };
    m.mem_mut().write_u32(lock, next)?;
    Ok(true)
}

fn acquire(m: &mut Machine, shared: bool) -> Result<HostRet, ExecError> {
    let lock = m.arg(0)?;
    while !try_take(m, lock, shared)? {
        if block(
            m,
            Wait::Srw { lock, shared },
            &format!("the slim lock 0x{lock:08x}"),
        )? {
            return Ok(HostRet::Jump);
        }
    }
    state_mut(m).threads.set_wait(None);
    Ok(HostRet::RetN(4))
}

/// `void AcquireSRWLockExclusive(PSRWLOCK)`
pub(crate) fn acquire_exclusive(m: &mut Machine) -> Result<HostRet, ExecError> {
    acquire(m, false)
}

/// `void AcquireSRWLockShared(PSRWLOCK)`
pub(crate) fn acquire_shared(m: &mut Machine) -> Result<HostRet, ExecError> {
    acquire(m, true)
}

/// `BOOLEAN TryAcquireSRWLockExclusive(PSRWLOCK)`
pub(crate) fn try_acquire_exclusive(m: &mut Machine) -> Result<HostRet, ExecError> {
    let taken = try_take(m, m.arg(0)?, false)?;
    ret(m, u32::from(taken), 1)
}

/// Gives the lock up. Windows raises an exception when it is not held that way; here the run ends
/// with the reason.
fn release(m: &mut Machine, lock: u32, shared: bool) -> Result<(), ExecError> {
    let word = m.mem().read_u32(lock)?;
    let next = match (word, shared) {
        (EXCLUSIVE, false) => 0,
        (w, true) if w > ONE_READER => {
            if w - ONE_READER == 1 {
                0
            } else {
                w - ONE_READER
            }
        }
        _ => {
            let how = if shared { "shared" } else { "exclusive" };
            return Err(ExecError::Host(format!(
                "the slim lock 0x{lock:08x} was released but is not held {how}"
            )));
        }
    };
    m.mem_mut().write_u32(lock, next)?;
    Ok(())
}

/// `void ReleaseSRWLockExclusive(PSRWLOCK)`
pub(crate) fn release_exclusive(m: &mut Machine) -> Result<HostRet, ExecError> {
    release(m, m.arg(0)?, false)?;
    Ok(HostRet::RetN(4))
}

/// `void ReleaseSRWLockShared(PSRWLOCK)`
pub(crate) fn release_shared(m: &mut Machine) -> Result<HostRet, ExecError> {
    release(m, m.arg(0)?, true)?;
    Ok(HostRet::RetN(4))
}

/// `BOOL SleepConditionVariableSRW(PCONDITION_VARIABLE, PSRWLOCK, DWORD ms, ULONG flags)`: gives
/// the lock up and waits as one step, and holds the lock again when it returns, woken or not.
///
/// The call is retried each time its thread resumes; the thread's wait says how far it got:
/// none (just called), `Condition` (not woken) and `Relock` (woken or timed out, wants the lock).
pub(crate) fn sleep_condition_variable_srw(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (cv, lock, ms, flags) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let shared = flags & CONDITION_VARIABLE_LOCKMODE_SHARED != 0;
    let what = format!("the condition variable 0x{cv:08x} (slim lock 0x{lock:08x})");
    if !matches!(
        state_mut(m).threads.wait(),
        Some(Wait::Condition { .. } | Wait::Relock { .. })
    ) {
        release(m, lock, shared)?;
        let deadline =
            (ms != INFINITE).then(|| Instant::now() + Duration::from_millis(u64::from(ms)));
        let ticket = state_mut(m).threads.next_ticket();
        // Blocked even for 0 ms: a thread that polls gives the others their turn.
        if block(
            m,
            Wait::Condition {
                cv,
                lock,
                shared,
                deadline,
                ticket,
            },
            &what,
        )? {
            return Ok(HostRet::Jump);
        }
    }
    loop {
        let wait = state_mut(m)
            .threads
            .wait()
            .cloned()
            .expect("set above, and only replaced");
        match wait {
            Wait::Relock { timed_out, .. } if try_take(m, lock, shared)? => {
                state_mut(m).threads.set_wait(None);
                if timed_out {
                    set_last_error(m, ERROR_TIMEOUT)?;
                }
                return ret(m, u32::from(!timed_out), 4);
            }
            Wait::Condition {
                deadline: Some(d), ..
            } if Instant::now() >= d => {
                let relock = Wait::Relock {
                    lock,
                    shared,
                    timed_out: true,
                };
                state_mut(m).threads.set_wait(Some(relock));
            }
            other => {
                if block(m, other, &what)? {
                    return Ok(HostRet::Jump);
                }
            }
        }
    }
}

/// `void WakeConditionVariable(PCONDITION_VARIABLE)`: the thread that has waited longest.
pub(crate) fn wake_condition_variable(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cv = m.arg(0)?;
    state_mut(m).threads.wake_condition(cv, false);
    Ok(HostRet::RetN(4))
}

/// `void WakeAllConditionVariable(PCONDITION_VARIABLE)`
pub(crate) fn wake_all_condition_variable(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cv = m.arg(0)?;
    state_mut(m).threads.wake_condition(cv, true);
    Ok(HostRet::RetN(4))
}

// An `INIT_ONCE` word: 0 before, `ONCE_RUNNING` while a thread runs the function, then the context
// it left with `ONCE_DONE` in the two bits Windows keeps for itself.
const ONCE_RUNNING: u32 = 1;
const ONCE_DONE: u32 = 2;

/// Whether no thread is inside the one-time function of this word.
pub(crate) fn once_settled(word: u32) -> bool {
    word != ONCE_RUNNING
}

/// `BOOL InitOnceExecuteOnce(PINIT_ONCE, PINIT_ONCE_FN, PVOID parameter, LPVOID* context)`: the
/// first caller runs the function, the others wait until it has finished.
///
/// The function runs as guest code that returns to [`init_once_done`], not as a nested call, so it
/// may block like any other guest code.
pub(crate) fn init_once_execute_once(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (once, f, param, context) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    loop {
        let word = m.mem().read_u32(once)?;
        if once_settled(word) {
            state_mut(m).threads.set_wait(None);
            if word & 3 == ONCE_DONE {
                if context != 0 {
                    m.mem_mut().write_u32(context, word & !3)?;
                }
                return ret(m, 1, 4);
            }
            break;
        }
        if block(
            m,
            Wait::InitOnce(once),
            &format!("the one-time initialisation 0x{once:08x}"),
        )? {
            return Ok(HostRet::Jump);
        }
    }
    m.mem_mut().write_u32(once, ONCE_RUNNING)?;
    // Below this call's frame: the slot for the function's context, then its arguments
    // (once, parameter, &slot) and its return address.
    let done = m.thunk_for("rs3", "init_once_done");
    let slot = m.cpu().gpr[4] - 4;
    let sp = slot - 16;
    for (i, v) in [done, once, param, slot, 0].into_iter().enumerate() {
        m.mem_mut().write_u32(sp + 4 * i as u32, v)?;
    }
    let cpu = m.cpu_mut();
    cpu.gpr[4] = sp;
    cpu.eip = f;
    Ok(HostRet::Jump)
}

/// Where the function of [`init_once_execute_once`] returns to: its arguments are popped, the
/// context slot is on top, and the original call's frame is above that.
pub(crate) fn init_once_done(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ok = m.cpu().gpr[0] != 0;
    let slot = m.cpu().gpr[4];
    let value = m.mem().read_u32(slot)?;
    m.cpu_mut().gpr[4] = slot + 4;
    let (once, context) = (m.arg(0)?, m.arg(3)?);
    m.mem_mut()
        .write_u32(once, if ok { value & !3 | ONCE_DONE } else { 0 })?;
    if ok && context != 0 {
        m.mem_mut().write_u32(context, value & !3)?;
    }
    ret(m, u32::from(ok), 4)
}
