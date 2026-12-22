//! Thread-local storage, critical sections, interlocked operations, and the waitable objects:
//! events, mutexes and semaphores with real state, and waits that block the calling guest
//! thread (see [`crate::thread`]).

use x86_jit::{ExecError, HostRet, Machine};

use std::time::Duration;

use crate::clock::Instant;

use crate::thread::Wait;
use crate::{WinState, set_last_error, state_mut};

/// `TEB.TlsSlots[64]`.
const TEB_TLS_SLOTS: u32 = 0xE10;
const TLS_MINIMUM_AVAILABLE: u32 = 64;
const TLS_OUT_OF_INDEXES: u32 = 0xFFFF_FFFF;
const ERROR_INVALID_PARAMETER: u32 = 87;

fn slot(m: &Machine, i: u32) -> Option<u32> {
    (i < TLS_MINIMUM_AVAILABLE).then(|| m.cpu().fs_base + TEB_TLS_SLOTS + 4 * i)
}

/// `DWORD TlsAlloc(void)`
pub(crate) fn tls_alloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let used = &mut state_mut(m).tls_used;
    let i = (0..TLS_MINIMUM_AVAILABLE).find(|&i| *used & (1 << i) == 0);
    if let Some(i) = i {
        *used |= 1 << i;
        let at = slot(m, i).expect("in range");
        m.mem_mut().write_u32(at, 0)?;
    }
    m.set_eax(i.unwrap_or(TLS_OUT_OF_INDEXES));
    Ok(HostRet::RetN(0))
}

/// `BOOL TlsFree(DWORD)`
pub(crate) fn tls_free(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)?;
    let ok = i < TLS_MINIMUM_AVAILABLE && state_mut(m).tls_used & (1 << i) != 0;
    if ok {
        state_mut(m).tls_used &= !(1 << i);
    } else {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
    }
    m.set_eax(u32::from(ok));
    Ok(HostRet::RetN(4))
}

/// `LPVOID TlsGetValue(DWORD)`: clears the last error on success, as documented.
pub(crate) fn tls_get_value(m: &mut Machine) -> Result<HostRet, ExecError> {
    match slot(m, m.arg(0)?) {
        Some(at) => {
            let v = m.mem().read_u32(at)?;
            set_last_error(m, 0)?;
            m.set_eax(v);
        }
        None => {
            set_last_error(m, ERROR_INVALID_PARAMETER)?;
            m.set_eax(0);
        }
    }
    Ok(HostRet::RetN(4))
}

/// `BOOL TlsSetValue(DWORD, LPVOID)`
pub(crate) fn tls_set_value(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (i, v) = (m.arg(0)?, m.arg(1)?);
    match slot(m, i) {
        Some(at) => {
            m.mem_mut().write_u32(at, v)?;
            m.set_eax(1);
        }
        None => {
            set_last_error(m, ERROR_INVALID_PARAMETER)?;
            m.set_eax(0);
        }
    }
    Ok(HostRet::RetN(8))
}

/// `FLS_MAXIMUM_AVAILABLE`.
const FLS_SLOTS: u32 = 128;

/// Fiber-local storage. No program here makes fibers, so a value belongs to its thread.
#[derive(Debug, Default)]
pub struct Fls {
    /// Allocated index -> the callback a thread's value is handed to when the thread ends (0: none).
    callbacks: std::collections::BTreeMap<u32, u32>,
    /// By (thread id, index).
    values: std::collections::HashMap<(u32, u32), u32>,
}

impl Fls {
    /// Drops the values of the ending thread `tid` from index `from` up to the first one with a
    /// callback: that index, its callback and the value.
    pub(crate) fn take_from(&mut self, tid: u32, from: u32) -> Option<(u32, u32, u32)> {
        let values = &mut self.values;
        self.callbacks.range(from..).find_map(|(&i, &callback)| {
            let v = values.remove(&(tid, i))?;
            (callback != 0 && v != 0).then_some((i, callback, v))
        })
    }
}

/// `DWORD FlsAlloc(PFLS_CALLBACK_FUNCTION)`
pub(crate) fn fls_alloc(m: &mut Machine) -> Result<HostRet, ExecError> {
    let callback = m.arg(0)?;
    let callbacks = &mut state_mut(m).fls.callbacks;
    match (1..FLS_SLOTS).find(|i| !callbacks.contains_key(i)) {
        Some(i) => {
            callbacks.insert(i, callback);
            m.set_eax(i);
        }
        None => {
            set_last_error(m, crate::Win32Error::NOT_ENOUGH_MEMORY.0)?;
            m.set_eax(TLS_OUT_OF_INDEXES);
        }
    }
    Ok(HostRet::RetN(4))
}

/// `PVOID FlsGetValue(DWORD)`: 0 in a thread that has set none; clears the last error on success.
pub(crate) fn fls_get_value(m: &mut Machine) -> Result<HostRet, ExecError> {
    let i = m.arg(0)?;
    let st = state_mut(m);
    let known = st.fls.callbacks.contains_key(&i);
    let v = st
        .fls
        .values
        .get(&(st.threads.current_tid(), i))
        .copied()
        .unwrap_or(0);
    set_last_error(m, if known { 0 } else { ERROR_INVALID_PARAMETER })?;
    m.set_eax(v);
    Ok(HostRet::RetN(4))
}

/// `BOOL FlsSetValue(DWORD, PVOID)`
pub(crate) fn fls_set_value(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (i, v) = (m.arg(0)?, m.arg(1)?);
    let st = state_mut(m);
    let known = st.fls.callbacks.contains_key(&i);
    if known {
        st.fls.values.insert((st.threads.current_tid(), i), v);
    } else {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
    }
    m.set_eax(u32::from(known));
    Ok(HostRet::RetN(8))
}

// CRITICAL_SECTION: DebugInfo, LockCount, RecursionCount, OwningThread, LockSemaphore, SpinCount.

fn init_cs(m: &mut Machine, cs: u32, spin: u32) -> Result<(), ExecError> {
    let mem = m.mem_mut();
    mem.write_bytes(cs, &[0u8; 24])?;
    mem.write_u32(cs + 4, 0xFFFF_FFFF)?;
    mem.write_u32(cs + 20, spin)?;
    Ok(())
}

/// `void InitializeCriticalSection(LPCRITICAL_SECTION)`
pub(crate) fn initialize_critical_section(m: &mut Machine) -> Result<HostRet, ExecError> {
    init_cs(m, m.arg(0)?, 0)?;
    Ok(HostRet::RetN(4))
}

/// `BOOL InitializeCriticalSectionAndSpinCount(LPCRITICAL_SECTION, DWORD)`
pub(crate) fn initialize_critical_section_and_spin_count(
    m: &mut Machine,
) -> Result<HostRet, ExecError> {
    init_cs(m, m.arg(0)?, m.arg(1)?)?;
    m.set_eax(1);
    Ok(HostRet::RetN(8))
}

/// Takes `cs` for the current thread unless another thread holds it. Returns whether it was
/// taken.
fn try_take(m: &mut Machine, cs: u32) -> Result<bool, ExecError> {
    let me = crate::state(m).threads.current_tid();
    let rec = m.mem().read_u32(cs + 8)?;
    let owner = m.mem().read_u32(cs + 12)?;
    if rec > 0 && owner != me {
        return Ok(false);
    }
    let lock = m.mem().read_u32(cs + 4)?.wrapping_add(1);
    let mem = m.mem_mut();
    mem.write_u32(cs + 4, lock)?;
    mem.write_u32(cs + 8, rec + 1)?;
    mem.write_u32(cs + 12, me)?;
    Ok(true)
}

/// `void EnterCriticalSection(LPCRITICAL_SECTION)`: recursive for its owner; another thread
/// yields and retries until the owner leaves.
pub(crate) fn enter_critical_section(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cs = m.arg(0)?;
    while !try_take(m, cs)? {
        let resume = crate::thread::retry_call(m);
        if crate::thread::switch(m, resume) {
            return Ok(HostRet::Jump);
        }
        // The owner may be in a timed wait: the host sleeps until something can run again.
        let Some(d) = crate::state(m).threads.earliest_deadline() else {
            return Err(ExecError::Host(format!(
                "deadlock: critical section 0x{cs:08x} is held by thread 0x{:x}, nothing else can run",
                m.mem().read_u32(cs + 12)?
            )));
        };
        crate::thread::sleep_until(d);
    }
    Ok(HostRet::RetN(4))
}

/// `BOOL TryEnterCriticalSection(LPCRITICAL_SECTION)`
pub(crate) fn try_enter_critical_section(m: &mut Machine) -> Result<HostRet, ExecError> {
    let taken = try_take(m, m.arg(0)?)?;
    m.set_eax(u32::from(taken));
    Ok(HostRet::RetN(4))
}

/// `void LeaveCriticalSection(LPCRITICAL_SECTION)`
pub(crate) fn leave_critical_section(m: &mut Machine) -> Result<HostRet, ExecError> {
    let cs = m.arg(0)?;
    let rec = m.mem().read_u32(cs + 8)?.saturating_sub(1);
    let lock = m.mem().read_u32(cs + 4)?.wrapping_sub(1);
    let mem = m.mem_mut();
    mem.write_u32(cs + 8, rec)?;
    mem.write_u32(cs + 4, lock)?;
    if rec == 0 {
        mem.write_u32(cs + 12, 0)?;
    }
    Ok(HostRet::RetN(4))
}

/// `void DeleteCriticalSection(LPCRITICAL_SECTION)`
pub(crate) fn delete_critical_section(_m: &mut Machine) -> Result<HostRet, ExecError> {
    Ok(HostRet::RetN(4))
}

/// `LONG InterlockedExchange(LONG volatile*, LONG)`: returns the old value.
pub(crate) fn interlocked_exchange(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, v) = (m.arg(0)?, m.arg(1)?);
    let old = m.mem().read_u32(p)?;
    m.mem_mut().write_u32(p, v)?;
    m.set_eax(old);
    Ok(HostRet::RetN(8))
}

fn interlocked_add(m: &mut Machine, d: u32) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let v = m.mem().read_u32(p)?.wrapping_add(d);
    m.mem_mut().write_u32(p, v)?;
    m.set_eax(v);
    Ok(HostRet::RetN(4))
}

/// `LONG InterlockedIncrement(LONG volatile*)`: returns the new value.
pub(crate) fn interlocked_increment(m: &mut Machine) -> Result<HostRet, ExecError> {
    interlocked_add(m, 1)
}

pub(crate) fn interlocked_decrement(m: &mut Machine) -> Result<HostRet, ExecError> {
    interlocked_add(m, u32::MAX)
}

/// `LONG InterlockedCompareExchange(LONG volatile* dest, LONG exchange, LONG comparand)`
pub(crate) fn interlocked_compare_exchange(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (p, x, c) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let old = m.mem().read_u32(p)?;
    if old == c {
        m.mem_mut().write_u32(p, x)?;
    }
    m.set_eax(old);
    Ok(HostRet::RetN(12))
}

const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 0x102;
const WAIT_FAILED: u32 = 0xFFFF_FFFF;
const INFINITE: u32 = 0xFFFF_FFFF;
const ERROR_NOT_OWNER: u32 = 288;
const ERROR_TOO_MANY_POSTS: u32 = 298;
const ERROR_INVALID_HANDLE: u32 = 6;

/// The state of an event, mutex or semaphore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncObj {
    Event {
        manual: bool,
        set: bool,
    },
    /// `owner` is a thread id (0: free); `count` its recursion.
    Mutex {
        owner: u32,
        count: u32,
    },
    Semaphore {
        count: u32,
        max: u32,
    },
}

fn sync_id(st: &WinState, h: u32) -> Option<u32> {
    match st.handles.get(h) {
        Some(crate::Object::Sync { id, .. }) => Some(*id),
        _ => None,
    }
}

/// Whether `h` is signalled for thread `tid`. A thread handle is signalled once the thread has
/// finished; handles that are not waitable objects here (processes, files) always are.
fn signalled(st: &WinState, h: u32, tid: u32) -> bool {
    match st.handles.get(h) {
        Some(crate::Object::Thread { tid: t, .. }) => st.threads.finished(*t).is_some(),
        Some(crate::Object::Sync { id, .. }) => match st.syncs.get(id) {
            Some(SyncObj::Event { set, .. }) => *set,
            Some(SyncObj::Mutex { owner, .. }) => {
                // An owner that finished abandoned it.
                *owner == 0 || *owner == tid || st.threads.finished(*owner).is_some()
            }
            Some(SyncObj::Semaphore { count, .. }) => *count > 0,
            None => true,
        },
        _ => true,
    }
}

/// The wait result if the wait on `handles` is satisfied for `tid` now: the lowest signalled
/// index (any), or 0 (all).
pub(crate) fn ready(st: &WinState, handles: &[u32], all: bool, tid: u32) -> Option<u32> {
    if all {
        handles.iter().all(|&h| signalled(st, h, tid)).then_some(0)
    } else {
        handles
            .iter()
            .position(|&h| signalled(st, h, tid))
            .map(|i| i as u32)
    }
}

/// Takes a signalled object for `tid`: resets an auto-reset event, owns a mutex, decrements a
/// semaphore.
fn acquire(st: &mut WinState, h: u32, tid: u32) {
    let Some(id) = sync_id(st, h) else { return };
    let abandoned = |st: &WinState, o: u32| o != 0 && o != tid && st.threads.finished(o).is_some();
    let obj = st.syncs.get(&id).copied();
    let next = match obj {
        Some(SyncObj::Event { manual: false, .. }) => SyncObj::Event {
            manual: false,
            set: false,
        },
        Some(SyncObj::Mutex { owner, count }) => SyncObj::Mutex {
            owner: tid,
            count: if owner == tid && !abandoned(st, owner) {
                count + 1
            } else {
                1
            },
        },
        Some(SyncObj::Semaphore { count, max }) => SyncObj::Semaphore {
            count: count.saturating_sub(1),
            max,
        },
        _ => return,
    };
    st.syncs.insert(id, next);
}

/// A wait on `handles` (any, or all) for up to `ms`, from a host function taking `args`
/// arguments. Not ready: the thread blocks (its wait is recorded and another thread runs);
/// the call is retried when it is resumed. With no other thread able to run, the host sleeps
/// to the first deadline.
fn wait_on(
    m: &mut Machine,
    handles: Vec<u32>,
    all: bool,
    ms: u32,
    args: u32,
) -> Result<HostRet, ExecError> {
    loop {
        let st = crate::state_mut(m);
        let tid = st.threads.current_tid();
        if let Some(i) = ready(st, &handles, all, tid) {
            if all {
                for &h in &handles {
                    acquire(st, h, tid);
                }
            } else {
                acquire(st, handles[i as usize], tid);
            }
            st.threads.set_wait(None);
            m.set_eax(WAIT_OBJECT_0 + i);
            return Ok(HostRet::RetN(4 * args));
        }
        let now = Instant::now();
        let deadline = match st.threads.wait() {
            Some(Wait::Objects { deadline, .. }) => *deadline,
            _ if ms == INFINITE => None,
            _ => Some(now + Duration::from_millis(u64::from(ms))),
        };
        if deadline.is_some_and(|d| now >= d) {
            st.threads.set_wait(None);
            // A worker polling with a zero timeout gives the others a turn, as a time slice
            // ending would.
            if ms == 0 && !st.threads.on_main() {
                let resume = crate::thread::after_call(m, args, WAIT_TIMEOUT);
                if crate::thread::switch(m, resume) {
                    return Ok(HostRet::Jump);
                }
            }
            m.set_eax(WAIT_TIMEOUT);
            return Ok(HostRet::RetN(4 * args));
        }
        st.threads.set_wait(Some(Wait::Objects {
            handles: handles.clone(),
            all,
            deadline,
        }));
        let resume = crate::thread::retry_call(m);
        if crate::thread::switch(m, resume) {
            return Ok(HostRet::Jump);
        }
        let Some(d) = crate::state(m).threads.earliest_deadline() else {
            crate::state_mut(m).threads.set_wait(None);
            return Err(ExecError::Host(format!(
                "deadlock: waiting forever on {handles:x?}, nothing else can run"
            )));
        };
        crate::thread::sleep_until(d);
    }
}

/// `DWORD WaitForSingleObject(HANDLE, DWORD ms)`
pub(crate) fn wait_for_single_object(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, ms) = (m.arg(0)?, m.arg(1)?);
    wait_on(m, vec![h], false, ms, 2)
}

/// `DWORD WaitForSingleObjectEx(HANDLE, DWORD ms, BOOL alertable)`: nothing queues an APC here, so an
/// alertable wait is a plain one.
pub(crate) fn wait_for_single_object_ex(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, ms) = (m.arg(0)?, m.arg(1)?);
    wait_on(m, vec![h], false, ms, 3)
}

/// `DWORD WaitForMultipleObjects(DWORD n, const HANDLE*, BOOL all, DWORD ms)`
pub(crate) fn wait_for_multiple_objects(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (n, p, all, ms) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    if n == 0 || n > 64 {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        m.set_eax(WAIT_FAILED);
        return Ok(HostRet::RetN(16));
    }
    let handles = (0..n)
        .map(|i| m.mem().read_u32(p + 4 * i))
        .collect::<Result<Vec<_>, _>>()?;
    wait_on(m, handles, all != 0, ms, 4)
}

const ERROR_ALREADY_EXISTS: u32 = 183;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// The state behind a sync handle, or `ERROR_INVALID_HANDLE`.
fn sync_of(m: &mut Machine, h: u32) -> Result<Option<(u32, SyncObj)>, ExecError> {
    let st = crate::state(m);
    let found = sync_id(st, h).and_then(|id| Some((id, *st.syncs.get(&id)?)));
    if found.is_none() {
        set_last_error(m, ERROR_INVALID_HANDLE)?;
    }
    Ok(found)
}

fn set_event_to(m: &mut Machine, set: bool) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    match sync_of(m, h)? {
        Some((id, SyncObj::Event { manual, .. })) => {
            crate::state_mut(m)
                .syncs
                .insert(id, SyncObj::Event { manual, set });
            ret(m, 1, 1)
        }
        _ => ret(m, 0, 1),
    }
}

/// `BOOL SetEvent(HANDLE)`
pub(crate) fn set_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_event_to(m, true)
}

/// `BOOL ResetEvent(HANDLE)`
pub(crate) fn reset_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_event_to(m, false)
}

/// `BOOL PulseEvent(HANDLE)`: wakes nothing that is not already running (deprecated, and
/// unreliable on Windows too); leaves the event reset.
pub(crate) fn pulse_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_event_to(m, false)
}

/// `BOOL ReleaseMutex(HANDLE)`: only its owner may release it.
pub(crate) fn release_mutex(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let tid = crate::state(m).threads.current_tid();
    match sync_of(m, h)? {
        Some((id, SyncObj::Mutex { owner, count })) if owner == tid && count > 0 => {
            let next = if count == 1 {
                SyncObj::Mutex { owner: 0, count: 0 }
            } else {
                SyncObj::Mutex {
                    owner,
                    count: count - 1,
                }
            };
            crate::state_mut(m).syncs.insert(id, next);
            ret(m, 1, 1)
        }
        Some(_) => {
            set_last_error(m, ERROR_NOT_OWNER)?;
            ret(m, 0, 1)
        }
        None => ret(m, 0, 1),
    }
}

/// `BOOL ReleaseSemaphore(HANDLE, LONG n, LPLONG previous)`
pub(crate) fn release_semaphore(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, n, prev) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    match sync_of(m, h)? {
        Some((id, SyncObj::Semaphore { count, max })) => {
            if n == 0 || n > max || count > max - n {
                set_last_error(m, ERROR_TOO_MANY_POSTS)?;
                return ret(m, 0, 3);
            }
            if prev != 0 {
                m.mem_mut().write_u32(prev, count)?;
            }
            crate::state_mut(m).syncs.insert(
                id,
                SyncObj::Semaphore {
                    count: count + n,
                    max,
                },
            );
            ret(m, 1, 3)
        }
        _ => ret(m, 0, 3),
    }
}

/// A sync object handle; `ERROR_ALREADY_EXISTS` (and the existing object) when the name is
/// already open.
fn create_sync(
    m: &mut Machine,
    name_arg: u32,
    wide: bool,
    args: u32,
    obj: SyncObj,
) -> Result<HostRet, ExecError> {
    let name = match (m.arg(name_arg)?, wide) {
        (0, _) => None,
        (p, true) => Some(crate::read_wstr(m, p)?),
        (p, false) => Some(crate::read_cstr(m, p)?),
    };
    let st = crate::state_mut(m);
    let existing = name.as_ref().and_then(|n| {
        st.handles.iter().find_map(|(_, o)| match o {
            crate::Object::Sync { name: Some(x), id } if x == n => Some(*id),
            _ => None,
        })
    });
    let id = existing.unwrap_or_else(|| {
        let id = st.syncs.keys().max().map_or(1, |k| k + 1);
        st.syncs.insert(id, obj);
        id
    });
    let h = st.handles.insert(crate::Object::Sync { name, id });
    crate::set_last_error(
        m,
        if existing.is_some() {
            ERROR_ALREADY_EXISTS
        } else {
            0
        },
    )?;
    m.set_eax(h);
    Ok(HostRet::RetN(4 * args))
}

const ERROR_FILE_NOT_FOUND: u32 = 2;

/// `OpenEvent`/`OpenMutex`/`OpenSemaphore(DWORD access, BOOL inherit, LPCSTR name)`: a new
/// handle to the named object of that kind, or NULL with `ERROR_FILE_NOT_FOUND`.
fn open_sync(
    m: &mut Machine,
    wide: bool,
    kind: fn(&SyncObj) -> bool,
) -> Result<HostRet, ExecError> {
    let p = m.arg(2)?;
    let name = if p == 0 {
        None
    } else if wide {
        Some(crate::read_wstr(m, p)?)
    } else {
        Some(crate::read_cstr(m, p)?)
    };
    let st = crate::state_mut(m);
    let found = name.as_ref().and_then(|n| {
        st.handles.iter().find_map(|(_, o)| match o {
            crate::Object::Sync { name: Some(x), id } if x == n => Some(*id),
            _ => None,
        })
    });
    match found.filter(|id| st.syncs.get(id).is_some_and(kind)) {
        Some(id) => {
            let h = st.handles.insert(crate::Object::Sync { name, id });
            ret(m, h, 3)
        }
        None => {
            set_last_error(m, ERROR_FILE_NOT_FOUND)?;
            ret(m, 0, 3)
        }
    }
}

fn is_event(o: &SyncObj) -> bool {
    matches!(o, SyncObj::Event { .. })
}

fn is_mutex(o: &SyncObj) -> bool {
    matches!(o, SyncObj::Mutex { .. })
}

fn is_semaphore(o: &SyncObj) -> bool {
    matches!(o, SyncObj::Semaphore { .. })
}

pub(crate) fn open_event_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, false, is_event)
}

pub(crate) fn open_event_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, true, is_event)
}

pub(crate) fn open_mutex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, false, is_mutex)
}

pub(crate) fn open_mutex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, true, is_mutex)
}

pub(crate) fn open_semaphore_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, false, is_semaphore)
}

pub(crate) fn open_semaphore_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    open_sync(m, true, is_semaphore)
}

fn mutex(m: &mut Machine) -> Result<SyncObj, ExecError> {
    let owned = m.arg(1)? != 0;
    let tid = crate::state(m).threads.current_tid();
    Ok(if owned {
        SyncObj::Mutex {
            owner: tid,
            count: 1,
        }
    } else {
        SyncObj::Mutex { owner: 0, count: 0 }
    })
}

fn event(m: &mut Machine) -> Result<SyncObj, ExecError> {
    Ok(SyncObj::Event {
        manual: m.arg(1)? != 0,
        set: m.arg(2)? != 0,
    })
}

fn semaphore(m: &mut Machine) -> Result<SyncObj, ExecError> {
    let (count, max) = (m.arg(1)?, m.arg(2)?);
    Ok(SyncObj::Semaphore {
        count: count.min(max),
        max,
    })
}

/// `HANDLE CreateMutexA(LPSECURITY_ATTRIBUTES, BOOL owner, LPCSTR name)`
pub(crate) fn create_mutex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = mutex(m)?;
    create_sync(m, 2, false, 3, obj)
}

pub(crate) fn create_mutex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = mutex(m)?;
    create_sync(m, 2, true, 3, obj)
}

/// `HANDLE CreateEventA(LPSECURITY_ATTRIBUTES, BOOL manual, BOOL initial, LPCSTR name)`
pub(crate) fn create_event_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = event(m)?;
    create_sync(m, 3, false, 4, obj)
}

pub(crate) fn create_event_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = event(m)?;
    create_sync(m, 3, true, 4, obj)
}

/// `HANDLE CreateSemaphoreA(LPSECURITY_ATTRIBUTES, LONG initial, LONG max, LPCSTR name)`
pub(crate) fn create_semaphore_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = semaphore(m)?;
    create_sync(m, 3, false, 4, obj)
}

pub(crate) fn create_semaphore_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let obj = semaphore(m)?;
    create_sync(m, 3, true, 4, obj)
}

/// Signals the event `h` (what `SetEvent` does); false when `h` is not an event.
pub(crate) fn signal_event(m: &mut Machine, h: u32) -> bool {
    let st = crate::state_mut(m);
    let Some(id) = sync_id(st, h) else { return false };
    match st.syncs.get(&id) {
        Some(&SyncObj::Event { manual, .. }) => {
            st.syncs.insert(id, SyncObj::Event { manual, set: true });
            true
        }
        _ => false,
    }
}
