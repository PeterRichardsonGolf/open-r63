//! kernel32 and winmm time functions. The guest's local time is UTC.

mod common;

use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    call(m, "kernel32.dll", name, args)
}

/// 2003-03-04 05:06:07.089 UTC (a Tuesday).
const FT_2003: u64 = 126_912_279_670_890_000;

#[test]
fn system_time_round_trips() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let ft = scratch(&mut m, &FT_2003.to_le_bytes());
    let st = scratch(&mut m, &[0u8; 16]);
    assert_eq!(k32(&mut m, "FileTimeToSystemTime", &[ft, st]), 1);
    let f: Vec<u16> = (0..8)
        .map(|i| m.mem().read_u16(st + 2 * i).unwrap())
        .collect();
    assert_eq!(f, [2003, 3, 2, 4, 5, 6, 7, 89]);
    let back = scratch(&mut m, &[0u8; 8]);
    assert_eq!(k32(&mut m, "SystemTimeToFileTime", &[st, back]), 1);
    assert_eq!(m.mem().read_u64(back).unwrap(), FT_2003);
    let local = scratch(&mut m, &[0u8; 8]);
    assert_eq!(k32(&mut m, "FileTimeToLocalFileTime", &[ft, local]), 1);
    assert_eq!(m.mem().read_u64(local).unwrap(), FT_2003);
    assert_eq!(k32(&mut m, "LocalFileTimeToFileTime", &[local, back]), 1);
    assert_eq!(m.mem().read_u64(back).unwrap(), FT_2003);
}

#[test]
fn clocks() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let ft = scratch(&mut m, &[0u8; 8]);
    k32(&mut m, "GetSystemTimeAsFileTime", &[ft]);
    let now = m.mem().read_u64(ft).unwrap();
    assert!(now > 132_223_104_000_000_000, "after 2020");
    let st = scratch(&mut m, &[0u8; 16]);
    k32(&mut m, "GetLocalTime", &[st]);
    assert!(m.mem().read_u16(st).unwrap() >= 2024);
    k32(&mut m, "GetSystemTime", &[st]);
    assert!(m.mem().read_u16(st).unwrap() >= 2024);

    let t0 = k32(&mut m, "GetTickCount", &[]);
    k32(&mut m, "Sleep", &[2]);
    assert!(k32(&mut m, "GetTickCount", &[]) >= t0 + 2);
    let li = scratch(&mut m, &[0u8; 8]);
    assert_eq!(k32(&mut m, "QueryPerformanceFrequency", &[li]), 1);
    assert_eq!(m.mem().read_u64(li).unwrap(), 3_579_545);
    assert_eq!(k32(&mut m, "QueryPerformanceCounter", &[li]), 1);
    let c0 = m.mem().read_u64(li).unwrap();
    k32(&mut m, "QueryPerformanceCounter", &[li]);
    assert!(m.mem().read_u64(li).unwrap() >= c0);

    let tz = scratch(&mut m, &[0xEEu8; 172]);
    assert_eq!(
        k32(&mut m, "GetTimeZoneInformation", &[tz]),
        0,
        "TIME_ZONE_ID_UNKNOWN"
    );
    assert_eq!(m.mem().read_u32(tz).unwrap(), 0, "Bias");

    assert_ne!(call(&mut m, "winmm.dll", "timeGetTime", &[]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeBeginPeriod", &[1]), 0);
    assert_eq!(call(&mut m, "winmm.dll", "timeEndPeriod", &[1]), 0);
}

/// `void CALLBACK TimeProc(UINT id, UINT msg, DWORD_PTR user, DWORD_PTR, DWORD_PTR)`: counts.
fn count_tick(m: &mut x86_jit::Machine) -> Result<x86_jit::HostRet, x86_jit::ExecError> {
    let user = m.arg(2)?;
    *m.ext_mut::<Vec<u32>>().unwrap() = {
        let mut v = m.ext::<Vec<u32>>().unwrap().clone();
        v.push(user);
        v
    };
    Ok(x86_jit::HostRet::RetN(20))
}

#[test]
fn multimedia_timers_fire_from_the_frame_loop() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    m.set_ext::<Vec<u32>>(Vec::new());
    let cb = m.register_host("test.dll", "TimeProc", count_tick);
    // Periodic every 10 ms, user data 0x77.
    let id = win_api::testing::stdcall(&mut m, "winmm.dll", "timeSetEvent", &[10, 1, cb, 0x77, 1])
        .unwrap();
    assert_ne!(id, 0);
    std::thread::sleep(std::time::Duration::from_millis(35));
    win_api::fire_timers(&mut m).unwrap();
    let n = m.ext::<Vec<u32>>().unwrap().len();
    assert!(
        (1..=4).contains(&n),
        "fired {n} times, catching up at most a few"
    );
    assert!(m.ext::<Vec<u32>>().unwrap().iter().all(|&u| u == 0x77));
    assert_eq!(
        win_api::testing::stdcall(&mut m, "winmm.dll", "timeKillEvent", &[id]).unwrap(),
        0
    );
    std::thread::sleep(std::time::Duration::from_millis(15));
    win_api::fire_timers(&mut m).unwrap();
    assert_eq!(
        m.ext::<Vec<u32>>().unwrap().len(),
        n,
        "killed timers stay quiet"
    );
}

#[test]
fn tick_clocks_are_guest_code_on_one_clock() {
    // timeGetTime and GetTickCount run as guest code (rdtsc, no trip out of translated code),
    // reading the same clock as the host's QueryPerformanceCounter.
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert!(m.guest_stub("winmm.dll", "timeGetTime").is_some());
    assert!(m.guest_stub("kernel32.dll", "GetTickCount").is_some());
    let li = scratch(&mut m, &[0u8; 8]);
    let qpc_ms = |m: &mut Machine| {
        k32(m, "QueryPerformanceCounter", &[li]);
        (m.mem().read_u64(li).unwrap() * 1000 / 3_579_545) as u32
    };
    for _ in 0..3 {
        let a = qpc_ms(&mut m);
        let t = call(&mut m, "winmm.dll", "timeGetTime", &[]);
        let g = k32(&mut m, "GetTickCount", &[]);
        let b = qpc_ms(&mut m);
        assert!(a <= t && t <= g && g <= b + 1, "{a} {t} {g} {b}");
        assert!(b - a < 50);
        assert!(t >= 10_000_000, "the pretend uptime");
        k32(&mut m, "Sleep", &[3]);
    }
}

#[test]
fn get_tick_count_64_is_the_tick_count_without_wrapping() {
    // Vista's GetTickCount64 (EDX:EAX), imported by the pack's R6HitMarker and R6ArcadeAudio.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let a = k32(&mut m, "GetTickCount", &[]);
    let lo = k32(&mut m, "GetTickCount64", &[]);
    let hi = m.cpu().gpr[2];
    let b = k32(&mut m, "GetTickCount", &[]);
    let t = (u64::from(hi) << 32) | u64::from(lo);
    assert!(u64::from(a) <= t && t <= u64::from(b), "{a} {t} {b}");
    assert_eq!(hi, 0, "the pretend uptime is well under 2^32 ms");
}
