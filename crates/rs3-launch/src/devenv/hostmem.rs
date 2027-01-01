//! Host memory, scheduling and thermal counters: why a frame waited. A hitch whose wall time is
//! far above the game thread's CPU time was blocked, not busy; these counters say on what
//! (page faults and swap-in, the disk, a preempted thread, thermal throttling).
//!
//! Per frame (cheap): the game thread's `getrusage` (page faults, context switches) and the
//! system pressure-stall totals (`/proc/pressure/*`, about 20 us for the three files).
//! Per second (on the telemetry's own thread, see [`HostThread`]) and on a `slow_frame`: `/proc/self/{stat,status}`, `/proc/meminfo`, the CPU
//! throttle counters and the CPU frequency. Every source is optional (non-Linux hosts, kernels
//! without PSI): a missing one reads as zero and `available` says so.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The game thread's page-fault and context-switch counts (`getrusage(RUSAGE_THREAD)`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThreadUsage {
    pub minflt: u64,
    pub majflt: u64,
    /// Voluntary context switches: the thread blocked.
    pub nvcsw: u64,
    /// Involuntary context switches: the thread was preempted.
    pub nivcsw: u64,
    /// CPU time in user and in kernel mode, microseconds. A frame whose time is mostly kernel
    /// is paging (page faults, swap-cache churn), not running the game.
    pub utime_us: u64,
    pub stime_us: u64,
}

impl ThreadUsage {
    pub fn now() -> Self {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: a zeroed rusage is a valid out-value; getrusage fills it for this thread.
            let mut r: libc::rusage = unsafe { std::mem::zeroed() };
            if unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut r) } == 0 {
                let u = |v: libc::c_long| u64::try_from(v).unwrap_or(0);
                return Self {
                    minflt: u(r.ru_minflt),
                    majflt: u(r.ru_majflt),
                    nvcsw: u(r.ru_nvcsw),
                    nivcsw: u(r.ru_nivcsw),
                    utime_us: u(r.ru_utime.tv_sec) * 1_000_000 + u(r.ru_utime.tv_usec),
                    stime_us: u(r.ru_stime.tv_sec) * 1_000_000 + u(r.ru_stime.tv_usec),
                };
            }
        }
        Self::default()
    }
}

/// System-wide pressure-stall totals in microseconds: the time some task stalled on memory,
/// CPU or IO (`some` lines).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Psi {
    pub mem_us: u64,
    pub cpu_us: u64,
    pub io_us: u64,
    /// False when `/proc/pressure` could not be read.
    pub ok: bool,
}

impl Psi {
    /// The totals now. Read every frame, so a host without them (another system than Linux, a
    /// kernel built without PSI) is not asked again and again.
    pub fn now() -> Self {
        static MISSING: AtomicBool = AtomicBool::new(false);
        if !cfg!(target_os = "linux") {
            return Self::default();
        }
        Self::read(Path::new("/proc/pressure"), &MISSING)
    }

    /// As [`Psi::now`] from the files in `dir`; `missing` is set when none of them is there, and
    /// no file is opened while it is set.
    fn read(dir: &Path, missing: &AtomicBool) -> Self {
        if missing.load(Ordering::Relaxed) {
            return Self::default();
        }
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
        let (m, c, i) = (read("memory"), read("cpu"), read("io"));
        if m.is_none() && c.is_none() && i.is_none() {
            missing.store(true, Ordering::Relaxed);
        }
        Self {
            mem_us: m.as_deref().and_then(parse_psi_some).unwrap_or(0),
            cpu_us: c.as_deref().and_then(parse_psi_some).unwrap_or(0),
            io_us: i.as_deref().and_then(parse_psi_some).unwrap_or(0),
            ok: m.is_some() || c.is_some() || i.is_some(),
        }
    }
}

/// The counters sampled at a frame's start and end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameSample {
    pub usage: ThreadUsage,
    pub psi: Psi,
}

impl FrameSample {
    pub fn now() -> Self {
        Self { usage: ThreadUsage::now(), psi: Psi::now() }
    }

    pub fn since(&self, earlier: &Self) -> FrameDelta {
        FrameDelta {
            minflt: self.usage.minflt.saturating_sub(earlier.usage.minflt),
            majflt: self.usage.majflt.saturating_sub(earlier.usage.majflt),
            nvcsw: self.usage.nvcsw.saturating_sub(earlier.usage.nvcsw),
            nivcsw: self.usage.nivcsw.saturating_sub(earlier.usage.nivcsw),
            user: Duration::from_micros(self.usage.utime_us.saturating_sub(earlier.usage.utime_us)),
            sys: Duration::from_micros(self.usage.stime_us.saturating_sub(earlier.usage.stime_us)),
            mem_stall: Duration::from_micros(self.psi.mem_us.saturating_sub(earlier.psi.mem_us)),
            cpu_stall: Duration::from_micros(self.psi.cpu_us.saturating_sub(earlier.psi.cpu_us)),
            io_stall: Duration::from_micros(self.psi.io_us.saturating_sub(earlier.psi.io_us)),
        }
    }
}

/// What happened between two samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameDelta {
    pub minflt: u64,
    pub majflt: u64,
    pub nvcsw: u64,
    pub nivcsw: u64,
    pub user: Duration,
    pub sys: Duration,
    pub mem_stall: Duration,
    pub cpu_stall: Duration,
    pub io_stall: Duration,
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 100_000.0).round() / 100.0
}

impl FrameDelta {
    /// The `slow_frame` fields for the game thread's own counters and the system stalls.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "minor_faults": self.minflt,
            "major_faults": self.majflt,
            "vol_switches": self.nvcsw,
            "invol_switches": self.nivcsw,
            "user_ms": ms(self.user),
            "sys_ms": ms(self.sys),
            "psi_mem_ms": ms(self.mem_stall),
            "psi_cpu_ms": ms(self.cpu_stall),
            "psi_io_ms": ms(self.io_stall),
        })
    }
}

/// Why a frame took long, in one word: `cpu` (the thread was running), else it waited and the
/// counters name the cause: `fault` (major page faults with memory stalls: swap-in or paging
/// mapped files), `io` (file reads or disk stalls), or `blocked` (waited, no memory or disk
/// cause: preemption, a lock, a sleep).
pub fn classify(wall: Duration, cpu: Duration, files: Duration, d: &FrameDelta) -> &'static str {
    if cpu.as_secs_f64() >= 0.6 * wall.as_secs_f64() {
        return "cpu";
    }
    let wait = wall.saturating_sub(cpu).as_secs_f64();
    if d.majflt > 0 && (d.majflt >= 4 || d.mem_stall.as_secs_f64() >= 0.25 * wait) {
        return "fault";
    }
    if (files + d.io_stall).as_secs_f64() >= 0.25 * wait {
        return "io";
    }
    "blocked"
}

/// A one-line reading of `classify`: the numbers behind the word.
pub fn class_line(wall: Duration, cpu: Duration, files: Duration, d: &FrameDelta) -> String {
    let w = |d: Duration| d.as_secs_f64() * 1000.0;
    format!(
        "{}: {:.0} ms wall, {:.0} cpu, waited {:.0}; {} major faults, files {:.0} ms, stalls mem {:.0} io {:.0} cpu {:.0} ms, {} preempted",
        classify(wall, cpu, files, d),
        w(wall),
        w(cpu),
        w(wall.saturating_sub(cpu)),
        d.majflt,
        w(files),
        w(d.mem_stall),
        w(d.io_stall),
        w(d.cpu_stall),
        d.nivcsw,
    )
}

/// `some avg10=0.00 avg60=0.00 avg300=0.00 total=53087268`: the `some` line's total, in us.
pub fn parse_psi_some(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace().find_map(|f| f.strip_prefix("total=")?.parse().ok())
}

/// The `some` line's `avg10` percentage.
pub fn parse_psi_avg10(text: &str) -> Option<f64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    line.split_whitespace().find_map(|f| f.strip_prefix("avg10=")?.parse().ok())
}

/// Minor and major page faults of the process from `/proc/<pid>/stat`: the fields after the
/// `)` that ends the command name (which may hold spaces and parentheses) are state, ppid,
/// pgrp, session, tty, tpgid, flags, minflt, cminflt, majflt, cmajflt.
pub fn parse_proc_stat(text: &str) -> Option<(u64, u64)> {
    let rest = &text[text.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    Some((f.get(7)?.parse().ok()?, f.get(9)?.parse().ok()?))
}

/// `/proc/<pid>/status` values the telemetry reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub rss_kb: u64,
    pub swap_kb: u64,
    pub vol_switches: u64,
    pub invol_switches: u64,
}

pub fn parse_status(text: &str) -> Status {
    let mut s = Status::default();
    for l in text.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let n = v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        match k {
            "VmRSS" => s.rss_kb = n,
            "VmSwap" => s.swap_kb = n,
            "voluntary_ctxt_switches" => s.vol_switches = n,
            "nonvoluntary_ctxt_switches" => s.invol_switches = n,
            _ => {}
        }
    }
    s
}

/// `/proc/meminfo` values the telemetry reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemInfo {
    pub available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

pub fn parse_meminfo(text: &str) -> MemInfo {
    let mut m = MemInfo::default();
    for l in text.lines() {
        let Some((k, v)) = l.split_once(':') else { continue };
        let n = v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        match k {
            "MemAvailable" => m.available_kb = n,
            "SwapTotal" => m.swap_total_kb = n,
            "SwapFree" => m.swap_free_kb = n,
            _ => {}
        }
    }
    m
}

/// The CPU throttle counters: events (core plus package, summed over the CPUs) and the longest
/// time any CPU has spent throttled, in ms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Throttle {
    pub events: u64,
    pub time_ms: u64,
    /// The ASUS `throttle_thermal_policy` (0 balanced, 1 turbo, 2 silent), if present.
    pub policy: Option<u8>,
    /// Current CPU frequency in kHz: the lowest and the highest of the CPUs.
    pub khz_min: u64,
    pub khz_max: u64,
}

impl Throttle {
    pub fn now() -> Self {
        let num = |p: std::path::PathBuf| std::fs::read_to_string(p).ok().and_then(|t| t.trim().parse::<u64>().ok());
        if !cfg!(target_os = "linux") {
            return Self::default();
        }
        let mut t = Self { khz_min: u64::MAX, ..Self::default() };
        let cpus = std::path::Path::new("/sys/devices/system/cpu");
        let Ok(dir) = std::fs::read_dir(cpus) else { return Self::default() };
        for e in dir.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if !name.strip_prefix("cpu").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
                continue;
            }
            let (tt, cf) = (e.path().join("thermal_throttle"), e.path().join("cpufreq"));
            for k in ["core", "package"] {
                t.events += num(tt.join(format!("{k}_throttle_count"))).unwrap_or(0);
                t.time_ms = t.time_ms.max(num(tt.join(format!("{k}_throttle_total_time_ms"))).unwrap_or(0));
            }
            if let Some(f) = num(cf.join("scaling_cur_freq")) {
                t.khz_min = t.khz_min.min(f);
                t.khz_max = t.khz_max.max(f);
            }
        }
        if t.khz_min == u64::MAX {
            t.khz_min = 0;
        }
        t.policy = std::fs::read_to_string("/sys/devices/platform/asus-nb-wmi/throttle_thermal_policy")
            .ok()
            .and_then(|s| s.trim().parse().ok());
        t
    }
}

/// Guest memory as the emulated process sees it, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuestMem {
    pub heap: u64,
    pub heap_high: u64,
    pub virt: u64,
    /// Bytes zeroed for the guest so far (new heap memory reads as zero).
    pub heap_zeroed: u64,
}

/// One second's host reading: the `live.json` `mem` and `host` sections and a `mem.csv` row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Second {
    pub json: serde_json::Value,
    pub csv: String,
    /// The F10 panel line.
    pub line: String,
    /// The host fields of a `slow_frame` event.
    pub slow: serde_json::Value,
}

pub const CSV_HEADER: &str = "t,frame,rss_mb,swap_mb,guest_heap_mb,guest_virt_mb,mem_available_mb,swap_used_mb,\
major_faults_s,minor_faults_s,psi_mem_pct,psi_io_pct,psi_cpu_pct,throttle_events,throttle_ms,khz_min,khz_max,guest_heap_zeroed_mb\n";

/// The previous second's totals, for rates.
#[derive(Debug, Clone, Copy)]
struct Base {
    at: std::time::Instant,
    minflt: u64,
    majflt: u64,
    psi: Psi,
    throttle: Throttle,
}

/// Samples the host once a second.
#[derive(Debug, Default)]
pub struct HostMon {
    base: Option<Base>,
}

/// A `/proc` file's text; empty when it is missing, and never looked for on another system.
fn read(p: &str) -> String {
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    std::fs::read_to_string(p).unwrap_or_default()
}

fn mb(kb: u64) -> f64 {
    (kb as f64 / 1024.0 * 10.0).round() / 10.0
}

fn mb_bytes(b: u64) -> f64 {
    (b as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0
}

impl HostMon {
    /// One sample (`at` is the frame's end): the rates since the previous one.
    pub fn tick(&mut self, at: std::time::Instant, t: f64, frame: u64, guest: GuestMem) -> Second {
        let (minflt, majflt) = parse_proc_stat(&read("/proc/self/stat")).unwrap_or((0, 0));
        let st = parse_status(&read("/proc/self/status"));
        let mi = parse_meminfo(&read("/proc/meminfo"));
        let psi = Psi::now();
        let throttle = Throttle::now();
        let avg10 = |f: &str| parse_psi_avg10(&read(&format!("/proc/pressure/{f}"))).unwrap_or(0.0);
        let swap_used = mi.swap_total_kb.saturating_sub(mi.swap_free_kb);
        let prev = self.base.replace(Base { at, minflt, majflt, psi, throttle });
        let (secs, dmin, dmaj, dpsi, dthr) = match prev {
            Some(b) => (
                at.saturating_duration_since(b.at).as_secs_f64().max(1e-3),
                minflt.saturating_sub(b.minflt),
                majflt.saturating_sub(b.majflt),
                (
                    psi.mem_us.saturating_sub(b.psi.mem_us),
                    psi.io_us.saturating_sub(b.psi.io_us),
                    psi.cpu_us.saturating_sub(b.psi.cpu_us),
                ),
                (throttle.events.saturating_sub(b.throttle.events), throttle.time_ms.saturating_sub(b.throttle.time_ms)),
            ),
            None => (1.0, 0, 0, (0, 0, 0), (0, 0)),
        };
        // Percent of the interval some task stalled.
        let pct = |us: u64| (us as f64 / (secs * 1e6) * 100.0 * 10.0).round() / 10.0;
        let per_s = |n: u64| (n as f64 / secs).round() as u64;
        let json = serde_json::json!({
            "mem": {
                "rss_mb": mb(st.rss_kb),
                "swap_mb": mb(st.swap_kb),
                "guest_heap_mb": mb_bytes(guest.heap),
                "guest_heap_high_mb": mb_bytes(guest.heap_high),
                "guest_virt_mb": mb_bytes(guest.virt),
                "guest_heap_zeroed_mb": mb_bytes(guest.heap_zeroed),
                "host_available_mb": mb(mi.available_kb),
                "host_swap_used_mb": mb(swap_used),
                "major_faults_s": per_s(dmaj),
                "minor_faults_s": per_s(dmin),
                "major_faults": majflt,
            },
            "host": {
                "psi": {
                    "available": psi.ok,
                    "mem_pct": pct(dpsi.0),
                    "io_pct": pct(dpsi.1),
                    "cpu_pct": pct(dpsi.2),
                    "mem_avg10": avg10("memory"),
                },
                "throttle": {
                    "events": throttle.events,
                    "events_s": dthr.0,
                    "ms_s": dthr.1,
                    "policy": throttle.policy,
                    "khz_min": throttle.khz_min,
                    "khz_max": throttle.khz_max,
                },
            },
        });
        let csv = format!(
            "{t:.3},{frame},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            mb(st.rss_kb),
            mb(st.swap_kb),
            mb_bytes(guest.heap),
            mb_bytes(guest.virt),
            mb(mi.available_kb),
            mb(swap_used),
            per_s(dmaj),
            per_s(dmin),
            pct(dpsi.0),
            pct(dpsi.1),
            pct(dpsi.2),
            throttle.events,
            throttle.time_ms,
            throttle.khz_min,
            throttle.khz_max,
            mb_bytes(guest.heap_zeroed),
        );
        let line = format!(
            "mem: rss {:.0} MB swap {:.0} MB, faults {}/s maj, stall mem {:.0}% io {:.0}% cpu {:.0}%, throttle +{}/s, {:.1} GHz",
            mb(st.rss_kb),
            mb(st.swap_kb),
            per_s(dmaj),
            pct(dpsi.0),
            pct(dpsi.1),
            pct(dpsi.2),
            dthr.0,
            throttle.khz_max as f64 / 1e6,
        );
        let slow = serde_json::json!({
            "rss_mb": mb(st.rss_kb),
            "swap_mb": mb(st.swap_kb),
            "throttle_events": dthr.0,
            "throttle_policy": throttle.policy,
            "khz_min": throttle.khz_min,
            "khz_max": throttle.khz_max,
        });
        Second { json, csv, line, slow }
    }
}

/// [`HostMon`] for the game: the readings (dozens of small files) are taken on another thread, and
/// this holds the last one. The game never waits for one that is being taken.
#[derive(Debug, Clone, Default)]
pub struct HostThread {
    mon: Arc<Mutex<HostMon>>,
    /// Held only to change or copy the pointer.
    last: Arc<Mutex<Arc<Second>>>,
}

impl HostThread {
    /// Takes one reading ([`HostMon::tick`]) now, on the calling thread; its `mem.csv` row.
    /// `started` is the session's start, `frame` and `guest` those of the frame that asked.
    pub fn tick(&self, started: std::time::Instant, frame: u64, guest: GuestMem) -> String {
        let mut mon = lock(&self.mon);
        let now = std::time::Instant::now();
        let second = mon.tick(now, now.saturating_duration_since(started).as_secs_f64(), frame, guest);
        let csv = second.csv.clone();
        let _old = std::mem::replace(&mut *lock(&self.last), Arc::new(second));
        csv
    }

    /// The last reading that is finished.
    pub fn last(&self) -> Arc<Second> {
        lock(&self.last).clone()
    }

    /// Puts the last reading's `mem` and `host` sections into `live`.
    pub fn put_in(&self, live: &mut serde_json::Value) {
        self.last().put_in(live);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Second {
    /// Puts the `mem` and `host` sections into `live`.
    pub fn put_in(&self, live: &mut serde_json::Value) {
        if let Some(o) = self.json.as_object() {
            for (k, x) in o {
                live[k.as_str()] = x.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_taken_on_another_thread_is_the_last_one_here() {
        let h = HostThread::default();
        let mut live = serde_json::json!({"frame": 3});
        h.put_in(&mut live);
        assert_eq!(live, serde_json::json!({"frame": 3}), "nothing read yet");
        let there = h.clone();
        let csv = std::thread::spawn(move || {
            let start = std::time::Instant::now() - std::time::Duration::from_millis(1500);
            there.tick(start, 60, GuestMem { heap: 1 << 20, ..Default::default() })
        });
        let csv = csv.join().unwrap();
        let (t, rest) = csv.split_once(',').unwrap();
        assert!(t.parse::<f64>().unwrap() >= 1.5 && rest.starts_with("60,"), "{csv}");
        h.put_in(&mut live);
        assert_eq!(live["mem"]["guest_heap_mb"], 1.0);
        assert!(live["host"]["throttle"].is_object() && !h.last().line.is_empty());
    }

    #[test]
    fn what_the_game_asks_for_does_not_wait_for_a_reading_under_way() {
        let h = HostThread::default();
        h.tick(std::time::Instant::now(), 1, GuestMem::default());
        let _reading = lock(&h.mon);
        let (there, (done, is_done)) = (h.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || done.send(there.last().slow.clone()));
        let slow = is_done.recv_timeout(std::time::Duration::from_secs(20)).expect("it waited");
        for k in ["rss_mb", "swap_mb", "throttle_events", "throttle_policy", "khz_min", "khz_max"] {
            assert!(slow.get(k).is_some(), "{k}");
        }
    }

    const STAT: &str = "1234 (rs3 (game) x) S 1 1234 1234 0 -1 4194560 800 12 70 3 100 20 0 0 20 0 9 0 5000 1000000 500 18446744073709551615";

    #[test]
    fn proc_stat_faults_survive_a_command_name_with_spaces_and_parens() {
        assert_eq!(parse_proc_stat(STAT), Some((800, 70)));
        assert_eq!(parse_proc_stat("garbage"), None);
        assert_eq!(parse_proc_stat("1 (x) S 1"), None);
    }

    #[test]
    fn status_gives_rss_swap_and_switches() {
        let t = "Name:\trs3\nVmRSS:\t  2420 kB\nVmSwap:\t   512 kB\nvoluntary_ctxt_switches:\t7\nnonvoluntary_ctxt_switches:\t3\n";
        assert_eq!(parse_status(t), Status { rss_kb: 2420, swap_kb: 512, vol_switches: 7, invol_switches: 3 });
        assert_eq!(parse_status(""), Status::default(), "a kernel thread has no VmRSS");
    }

    #[test]
    fn meminfo_gives_available_and_swap() {
        let t = "MemTotal: 15000000 kB\nMemAvailable:    8582380 kB\nSwapTotal:      15976444 kB\nSwapFree:       11360676 kB\n";
        assert_eq!(
            parse_meminfo(t),
            MemInfo { available_kb: 8_582_380, swap_total_kb: 15_976_444, swap_free_kb: 11_360_676 }
        );
    }

    #[test]
    fn psi_reads_the_some_line_only() {
        let t = "some avg10=1.50 avg60=0.40 avg300=0.10 total=53087268\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=50375374\n";
        assert_eq!(parse_psi_some(t), Some(53_087_268));
        assert_eq!(parse_psi_avg10(t), Some(1.5));
        assert_eq!(parse_psi_some("full avg10=0 total=5\n"), None);
        assert_eq!(parse_psi_some(""), None);
    }

    #[test]
    fn a_host_without_pressure_files_is_asked_once() {
        let d = tempfile::tempdir().unwrap();
        let missing = AtomicBool::new(false);
        assert_eq!(Psi::read(d.path(), &missing), Psi::default());
        assert!(missing.load(Ordering::Relaxed));
        std::fs::write(d.path().join("cpu"), "some avg10=0.00 avg60=0.00 avg300=0.00 total=7\n").unwrap();
        assert!(!Psi::read(d.path(), &missing).ok, "the files were tried again");
        // One of the three is enough to go on reading.
        let there = AtomicBool::new(false);
        for _ in 0..2 {
            let p = Psi::read(d.path(), &there);
            assert_eq!((p.ok, p.cpu_us, p.mem_us), (true, 7, 0));
        }
        #[cfg(not(target_os = "linux"))]
        assert!(!Psi::now().ok);
    }

    #[test]
    fn the_delta_of_two_samples() {
        let a = FrameSample::default();
        let mut b = a;
        b.usage.majflt = 3;
        b.usage.nivcsw = 2;
        b.usage.utime_us = 30_000;
        b.usage.stime_us = 150_000;
        b.psi.mem_us = 40_000;
        let d = b.since(&a);
        assert_eq!((d.majflt, d.nivcsw), (3, 2));
        assert_eq!(d.mem_stall, Duration::from_millis(40));
        let v = d.to_json();
        assert_eq!(v["major_faults"], 3);
        assert_eq!(v["psi_mem_ms"], 40.0);
        // The thread's CPU time split: kernel time (page faults, swap-cache churn) apart from
        // the game's own.
        assert_eq!(v["user_ms"], 30.0);
        assert_eq!(v["sys_ms"], 150.0);
        // A counter that went backwards (a reset) never underflows.
        assert_eq!(a.since(&b), FrameDelta::default());
    }

    fn ms_(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_frame_that_ran_is_cpu() {
        assert_eq!(classify(ms_(100), ms_(90), ms_(0), &FrameDelta::default()), "cpu");
    }

    #[test]
    fn a_frame_that_waited_on_swap_is_a_fault() {
        // Our worst hitch: 1690 ms wall, 222 ms CPU.
        let d = FrameDelta { majflt: 40, mem_stall: ms_(1100), ..Default::default() };
        assert_eq!(classify(ms_(1690), ms_(222), ms_(2), &d), "fault");
        let line = class_line(ms_(1690), ms_(222), ms_(2), &d);
        assert!(line.starts_with("fault: 1690 ms wall, 222 cpu, waited 1468; 40 major faults"), "{line}");
    }

    #[test]
    fn a_frame_that_waited_on_files_is_io() {
        let d = FrameDelta { io_stall: ms_(10), ..Default::default() };
        assert_eq!(classify(ms_(500), ms_(50), ms_(300), &d), "io");
        let d = FrameDelta { io_stall: ms_(300), ..Default::default() };
        assert_eq!(classify(ms_(500), ms_(50), ms_(0), &d), "io", "a disk stall without a file read of ours");
    }

    #[test]
    fn a_wait_with_no_memory_or_disk_cause_is_blocked() {
        let d = FrameDelta { nivcsw: 9, cpu_stall: ms_(300), ..Default::default() };
        assert_eq!(classify(ms_(500), ms_(50), ms_(1), &d), "blocked");
        // One stray major fault with no memory stall is not a fault hitch.
        let d = FrameDelta { majflt: 1, ..Default::default() };
        assert_eq!(classify(ms_(500), ms_(50), ms_(1), &d), "blocked");
    }

    #[test]
    fn the_csv_row_matches_its_header() {
        let mut h = HostMon::default();
        let s = h.tick(std::time::Instant::now(), 1.0, 30, GuestMem { heap: 3 << 20, heap_high: 4 << 20, virt: 8 << 20, heap_zeroed: 5 << 20 });
        let cols = CSV_HEADER.trim().split(',').count();
        assert_eq!(s.csv.trim().split(',').count(), cols);
        assert_eq!(s.json["mem"]["guest_heap_mb"], 3.0);
        assert_eq!(s.json["mem"]["guest_virt_mb"], 8.0);
        assert_eq!(s.json["mem"]["guest_heap_zeroed_mb"], 5.0);
        let last_col = CSV_HEADER.trim().split(',').position(|c| c == "guest_heap_zeroed_mb").expect("a column");
        assert_eq!(s.csv.trim().split(',').nth(last_col), Some("5"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_live_host_has_a_thread_and_a_process_reading() {
        let u = ThreadUsage::now();
        // Touching fresh pages raises this thread's minor faults.
        let mut v = vec![0u8; 8 << 20];
        for i in (0..v.len()).step_by(4096) {
            v[i] = 1;
        }
        std::hint::black_box(&v);
        assert!(ThreadUsage::now().minflt > u.minflt);
        let st = parse_status(&read("/proc/self/status"));
        assert!(st.rss_kb > 0);
        assert!(parse_proc_stat(&read("/proc/self/stat")).is_some());
    }
}
