//! Time. The guest's clock is the host's, and its local time zone is UTC.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use x86_jit::{ExecError, HostRet, Machine};

use crate::set_last_error;

/// 100 ns intervals from 1601-01-01 to 1970-01-01.
const UNIX_EPOCH_FT: u64 = 116_444_736_000_000_000;
/// The guest pretends the machine booted this long before the process started.
const UPTIME_MS: u64 = 10_000_000;
const QPC_FREQUENCY: u64 = 3_579_545;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The date a virtual-clock run reads as its wall time at virtual time 0 (2026-01-01 00:00 UTC).
const VIRTUAL_START_FT: u64 = UNIX_EPOCH_FT + 1_767_225_600 * 10_000_000;

fn real_ft() -> u64 {
    if let Some(ns) = x86_jit::virtual_clock_now() {
        return VIRTUAL_START_FT + ns / 100;
    }
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_EPOCH_FT + d.as_secs() * 10_000_000 + u64::from(d.subsec_nanos()) / 100
}

/// The wall clock a recorded run is replayed under: the first time the guest reads it, the
/// FILETIME the recorded run read (the engine seeds its random numbers from the clock, so the
/// same start gives the same sequence); later reads advance with the real clock. 0: not pinned.
static WALL_PIN: AtomicU64 = AtomicU64::new(0);
/// The first FILETIME the guest read this run (0: none yet); what a recording keeps.
static WALL_FIRST: AtomicU64 = AtomicU64::new(0);
/// The real FILETIME of the first read, the anchor a pinned clock counts from.
static WALL_ANCHOR: AtomicU64 = AtomicU64::new(0);

/// Starts a run's wall clock: `pin` is the first FILETIME the guest should read (a replay), or
/// `None` for the real clock. Forgets the previous run's first read.
pub fn reset_wall_clock(pin: Option<u64>) {
    WALL_PIN.store(pin.unwrap_or(0), Ordering::Relaxed);
    WALL_FIRST.store(0, Ordering::Relaxed);
    WALL_ANCHOR.store(0, Ordering::Relaxed);
}

/// The first FILETIME the guest read this run, once it has read the clock.
pub fn first_wall_read() -> Option<u64> {
    Some(WALL_FIRST.load(Ordering::Relaxed)).filter(|&v| v != 0)
}

fn now_ft() -> u64 {
    let real = real_ft();
    let pin = WALL_PIN.load(Ordering::Relaxed);
    let v = if pin == 0 {
        real
    } else {
        // The first read fixes the anchor; a racing second reader sees it set.
        let _ = WALL_ANCHOR.compare_exchange(0, real, Ordering::Relaxed, Ordering::Relaxed);
        pin + real.saturating_sub(WALL_ANCHOR.load(Ordering::Relaxed))
    };
    let _ = WALL_FIRST.compare_exchange(0, v, Ordering::Relaxed, Ordering::Relaxed);
    v
}

/// Guest clock time: what the guest reads with `rdtsc` (nanoseconds), so the guest-code
/// `GetTickCount`/`timeGetTime` and the host's `QueryPerformanceCounter` agree.
fn since_start(_m: &Machine) -> std::time::Duration {
    std::time::Duration::from_nanos(x86_jit::guest_ns_peek())
}

/// [`since_start`] for the clock thunks the guest calls: a read counts as the guest's (it moves a
/// virtual clock on, as `rdtsc` does), so a guest that spins on `QueryPerformanceCounter` or
/// `GetTickCount` sees time pass.
fn since_start_guest(_m: &Machine) -> std::time::Duration {
    std::time::Duration::from_nanos(x86_jit::guest_ns())
}

pub(crate) fn tick_ms(m: &Machine) -> u32 {
    (UPTIME_MS + since_start(m).as_millis() as u64) as u32
}

/// `GetTickCount`/`timeGetTime` as guest code: `rdtsc` (the guest clock in ns, EDX:EAX)
/// divided by 10^6 in two steps (no overflow), plus [`UPTIME_MS`]; as [`tick_ms`].
pub(crate) const TICK_STUB: [u8; 25] = [
    0x0F, 0x31, // rdtsc
    0xB9, 0x40, 0x42, 0x0F, 0x00, // mov ecx, 1000000
    0x50, // push eax
    0x8B, 0xC2, // mov eax, edx
    0x33, 0xD2, // xor edx, edx
    0xF7, 0xF1, // div ecx: EDX = high % 10^6
    0x58, // pop eax
    0xF7, 0xF1, // div ecx: EAX = low 32 bits of ns / 10^6
    0x05, 0x80, 0x96, 0x98, 0x00, // add eax, 10000000 (UPTIME_MS)
    0xC3, // ret
    0xCC, 0xCC,
];

/// Days since 1970-01-01 to (year, month, day) (proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(mo <= 2), mo, d)
}

fn days_from_civil(y: i64, mo: u32, d: u32) -> i64 {
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((mo + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// FILETIME to SYSTEMTIME fields: year, month, weekday (0 = Sunday), day, h, m, s, ms.
fn system_time(ft: u64) -> [u16; 8] {
    let ms_total = (ft as i64 - UNIX_EPOCH_FT as i64).div_euclid(10_000);
    let days = ms_total.div_euclid(86_400_000);
    let ms_day = ms_total.rem_euclid(86_400_000);
    let (y, mo, d) = civil_from_days(days);
    let weekday = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    [
        y as u16,
        mo as u16,
        weekday as u16,
        d as u16,
        (ms_day / 3_600_000) as u16,
        (ms_day / 60_000 % 60) as u16,
        (ms_day / 1000 % 60) as u16,
        (ms_day % 1000) as u16,
    ]
}

fn write_system_time(m: &mut Machine, p: u32, ft: u64) -> Result<(), ExecError> {
    for (i, v) in system_time(ft).into_iter().enumerate() {
        m.mem_mut().write_u16(p + 2 * i as u32, v)?;
    }
    Ok(())
}

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// `void GetSystemTimeAsFileTime(LPFILETIME)`
pub(crate) fn get_system_time_as_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    m.mem_mut().write_u64(p, now_ft())?;
    Ok(HostRet::RetN(4))
}

/// `void GetLocalTime(LPSYSTEMTIME)` / `GetSystemTime`: the same, local time being UTC.
pub(crate) fn get_local_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    write_system_time(m, p, now_ft())?;
    Ok(HostRet::RetN(4))
}

/// `BOOL FileTimeToSystemTime(const FILETIME*, LPSYSTEMTIME)`
pub(crate) fn file_time_to_system_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (ft, st) = (m.arg(0)?, m.arg(1)?);
    let v = m.mem().read_u64(ft)?;
    if v >= 0x8000_0000_0000_0000 {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        return ret(m, 0, 2);
    }
    write_system_time(m, st, v)?;
    ret(m, 1, 2)
}

/// `BOOL SystemTimeToFileTime(const SYSTEMTIME*, LPFILETIME)`
pub(crate) fn system_time_to_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (st, ft) = (m.arg(0)?, m.arg(1)?);
    let f: Vec<u16> = (0..8)
        .map(|i| m.mem().read_u16(st + 2 * i))
        .collect::<Result<_, _>>()?;
    let valid = (1601..=30827).contains(&f[0])
        && (1..=12).contains(&f[1])
        && (1..=31).contains(&f[3])
        && f[4] < 24
        && f[5] < 60
        && f[6] < 60
        && f[7] < 1000;
    if !valid {
        set_last_error(m, ERROR_INVALID_PARAMETER)?;
        return ret(m, 0, 2);
    }
    let days = days_from_civil(i64::from(f[0]), u32::from(f[1]), u32::from(f[3]));
    let ms = days * 86_400_000
        + i64::from(f[4]) * 3_600_000
        + i64::from(f[5]) * 60_000
        + i64::from(f[6]) * 1000
        + i64::from(f[7]);
    let v = (UNIX_EPOCH_FT as i64 + ms * 10_000) as u64;
    m.mem_mut().write_u64(ft, v)?;
    ret(m, 1, 2)
}

/// `BOOL FileTimeToLocalFileTime(const FILETIME*, LPFILETIME)` and its inverse: UTC, so a copy.
pub(crate) fn copy_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (m.arg(0)?, m.arg(1)?);
    let v = m.mem().read_u64(a)?;
    m.mem_mut().write_u64(b, v)?;
    ret(m, 1, 2)
}

/// `DWORD GetTimeZoneInformation(LPTIME_ZONE_INFORMATION)`: UTC, no daylight saving.
pub(crate) fn get_time_zone_information(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    m.mem_mut().write_bytes(p, &[0u8; 172])?;
    m.mem_mut()
        .write_bytes(p + 4, &crate::utf16z("Coordinated Universal Time"))?;
    ret(m, 0, 1)
}

/// `DWORD GetTickCount(void)`
/// `ULONGLONG GetTickCount64(void)` (Vista): the tick count without the 49.7-day wrap, in
/// EDX:EAX. Imported by the pack's R6HitMarker and R6ArcadeAudio.
pub(crate) fn get_tick_count_64(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = UPTIME_MS + since_start_guest(m).as_millis() as u64;
    m.cpu_mut().gpr[2] = (t >> 32) as u32;
    ret(m, t as u32, 0)
}

pub(crate) fn get_tick_count(m: &mut Machine) -> Result<HostRet, ExecError> {
    let t = (UPTIME_MS + since_start_guest(m).as_millis() as u64) as u32;
    ret(m, t, 0)
}

/// `LONG CompareFileTime(const FILETIME*, const FILETIME*)`: -1, 0 or 1.
pub(crate) fn compare_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (a, b) = (m.mem().read_u64(m.arg(0)?)?, m.mem().read_u64(m.arg(1)?)?);
    ret(m, a.cmp(&b) as i32 as u32, 2)
}

/// `BOOL QueryPerformanceFrequency(LARGE_INTEGER*)`: the ACPI PM timer's 3.579545 MHz.
pub(crate) fn query_performance_frequency(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    m.mem_mut().write_u64(p, QPC_FREQUENCY)?;
    ret(m, 1, 1)
}

/// `BOOL QueryPerformanceCounter(LARGE_INTEGER*)`
pub(crate) fn query_performance_counter(m: &mut Machine) -> Result<HostRet, ExecError> {
    let p = m.arg(0)?;
    let ns = since_start_guest(m).as_nanos() + u128::from(UPTIME_MS) * 1_000_000;
    let ticks = (ns * u128::from(QPC_FREQUENCY) / 1_000_000_000) as u64;
    m.mem_mut().write_u64(p, ticks)?;
    ret(m, 1, 1)
}

/// `void Sleep(DWORD ms)`: the thread is off the processor until `ms` have passed; other guest
/// threads run meanwhile, and the host really sleeps when none can. `Sleep(0)` gives up the
/// rest of the turn.
pub(crate) fn sleep(m: &mut Machine) -> Result<HostRet, ExecError> {
    use crate::thread::Wait;
    let ms = m.arg(0)?;
    loop {
        let now = crate::clock::Instant::now();
        let threads = &mut crate::state_mut(m).threads;
        let (first, deadline) = match threads.wait() {
            Some(Wait::Sleep(d)) => (false, *d),
            _ => (true, now + std::time::Duration::from_millis(u64::from(ms))),
        };
        if !first && now >= deadline {
            threads.set_wait(None);
            return Ok(HostRet::RetN(4));
        }
        threads.set_wait(Some(Wait::Sleep(deadline)));
        let resume = crate::thread::retry_call(m);
        if crate::thread::switch(m, resume) {
            return Ok(HostRet::Jump);
        }
        if now >= deadline {
            crate::state_mut(m).threads.set_wait(None);
            return Ok(HostRet::RetN(4));
        }
        let d = crate::state(m)
            .threads
            .earliest_deadline()
            .unwrap_or(deadline);
        crate::thread::sleep_until(d);
    }
}

/// winmm `DWORD timeGetTime(void)`: milliseconds, like `GetTickCount`.
pub(crate) fn time_get_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_tick_count(m)
}

/// winmm `MMRESULT timeBeginPeriod(UINT)` / `timeEndPeriod`: `TIMERR_NOERROR`.
pub(crate) fn time_period(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}

/// `BOOL SwitchToThread(void)`: whether another thread got to run.
pub(crate) fn switch_to_thread(m: &mut Machine) -> Result<HostRet, ExecError> {
    let resume = crate::thread::after_call(m, 0, 1);
    if crate::thread::switch(m, resume) {
        return Ok(HostRet::Jump);
    }
    ret(m, 0, 0)
}

/// `MMRESULT timeSetEvent(UINT delay, UINT resolution, LPTIMECALLBACK, DWORD_PTR user,
/// UINT flags)`: a timer id; the callback runs from [`crate::fire_timers`].
pub(crate) fn time_set_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (delay, cb, user, flags) = (m.arg(0)?, m.arg(2)?, m.arg(3)?, m.arg(4)?);
    if flags & 0x30 != 0 {
        // TIME_CALLBACK_EVENT_SET / PULSE: not supported.
        m.set_eax(0);
        return Ok(HostRet::RetN(20));
    }
    let now = tick_ms(m);
    let st = crate::state_mut(m);
    let id = st.next_timer;
    st.next_timer += 1;
    st.timers.insert(
        id,
        (
            delay.max(1),
            now.wrapping_add(delay),
            cb,
            user,
            flags & 1 != 0,
        ),
    );
    m.set_eax(id);
    Ok(HostRet::RetN(20))
}

/// `MMRESULT timeKillEvent(UINT id)`: TIMERR_NOERROR, or MMSYSERR_INVALPARAM (11).
pub(crate) fn time_kill_event(m: &mut Machine) -> Result<HostRet, ExecError> {
    let id = m.arg(0)?;
    let found = crate::state_mut(m).timers.remove(&id).is_some();
    m.set_eax(if found { 0 } else { 11 });
    Ok(HostRet::RetN(4))
}
