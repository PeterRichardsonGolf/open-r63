//! One folder per run: `<data>/sessions/<yyyymmdd-hhmmss>-<pid>/`, with `<data>/current`
//! pointing at the newest. Writes never fail the game: after the first error a session reports
//! once and goes quiet.
//!
//! Lines are handed to the system as they are written ([`Session::event`], [`Session::append`]), so
//! the last ones before a crash are kept. The files they go to stay open: opening and closing one
//! for each line cost the frame more than the line did. Work that may take longer and that a crash
//! does not need runs on a [`Background`] thread with [`Files`].

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct Session {
    pub dir: PathBuf,
    started: Instant,
    files: Files,
    /// The files lines are appended to, by name.
    open: RefCell<HashMap<String, File>>,
}

/// A session's folder, for another thread to write whole files in.
#[derive(Debug, Clone)]
pub struct Files {
    dir: PathBuf,
    /// A write failed (reported once); later failures are silent.
    failed: Arc<AtomicBool>,
    /// `live.json` could not be replaced (reported once).
    refused: Arc<AtomicBool>,
}

impl Files {
    fn fail(&self, what: &str) {
        if !self.failed.swap(true, Ordering::Relaxed) {
            eprintln!("[rs3] dev session: {what} (telemetry off for this run)");
        }
    }

    /// Whether writes are being skipped after an error.
    pub fn is_off(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Writes `name` whole (a temporary file, then a rename): readers never see half a file.
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) {
        if !self.is_off() {
            self.write_anyway(name, bytes);
        }
    }

    /// Writes `live.json` whole. On Windows a virus scanner or a reader that has it open refuses the
    /// rename: with `again` it is tried for half a second, so not on the game's thread. One that stays
    /// refused leaves the other files on, as the next `live.json` comes in a second.
    pub fn write_live(&self, bytes: &[u8], again: bool) {
        const NAME: &str = "live.json";
        if self.is_off() {
            return;
        }
        match self.put(NAME, bytes, again) {
            Ok(Ok(())) => {}
            Ok(Err(_)) if self.refused.swap(true, Ordering::Relaxed) => {}
            Ok(Err(e)) => eprintln!("[rs3] dev session: {NAME}: {e} (tried again with the next one)"),
            Err(e) => self.fail(&format!("{NAME}: {e}")),
        }
    }

    /// Whether `name` is there.
    pub fn has(&self, name: &str) -> bool {
        self.dir.join(name).exists()
    }

    /// Appends `text` to `name`.
    pub fn append(&self, name: &str, text: &str) {
        if self.is_off() {
            return;
        }
        let file = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(name));
        if let Err(e) = file.and_then(|mut f| f.write_all(text.as_bytes())) {
            self.fail(&format!("{name}: {e}"));
        }
    }

    fn write_anyway(&self, name: &str, bytes: &[u8]) {
        if let Err(e) = self.put(name, bytes, false).and_then(|placed| placed) {
            self.fail(&format!("{name}: {e}"));
        }
    }

    /// The outer error: the bytes could not be written (a full disk). The inner one: they could not take
    /// the place of the file before.
    fn put(&self, name: &str, bytes: &[u8], again: bool) -> std::io::Result<std::io::Result<()>> {
        let tmp = self.dir.join(format!(".{name}.tmp"));
        let r = std::fs::write(&tmp, bytes)
            .map(|()| crate::setup::copy::patiently(again, || std::fs::rename(&tmp, self.dir.join(name))));
        if !matches!(r, Ok(Ok(()))) {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    /// Work not begun, each with what it is about.
    jobs: VecDeque<(&'static str, Job)>,
    busy: bool,
    closed: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

/// A thread that does the telemetry's slow work (reading the system's counters, writing
/// `live.json`) in the order it was given. Dropping it gives that 2 s to be done.
pub struct Background {
    queue: Shared,
    /// Without a thread [`Background::run`] does the work itself.
    here: bool,
}

/// How long the game waits for this thread at the most: a disk may be stuck.
const PATIENCE: Duration = Duration::from_secs(2);

impl Default for Background {
    fn default() -> Self {
        let queue = Shared::default();
        let todo = queue.clone();
        let thread = std::thread::Builder::new().name("rs3-telemetry".into()).spawn(move || work(&todo));
        Background { queue, here: thread.is_err() }
    }
}

fn lock(queue: &Shared) -> MutexGuard<'_, Queue> {
    queue.0.lock().unwrap_or_else(|e| e.into_inner())
}

fn work(queue: &Shared) {
    let mut q = lock(queue);
    loop {
        if let Some((_, job)) = q.jobs.pop_front() {
            q.busy = true;
            drop(q);
            // One that panics (it said why) must not leave the others undone.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            q = lock(queue);
            q.busy = false;
            queue.1.notify_all();
        } else if q.closed {
            return;
        } else {
            q = queue.1.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Background {
    /// The work is done on a thread of its own, not on the caller's.
    pub fn is_apart(&self) -> bool {
        !self.here
    }

    /// Does `job` after the ones before it, on the thread; here when there is none. One about the
    /// same thing (`what`) that has not begun is dropped for it, so a slow disk piles up nothing.
    pub fn run(&self, what: &'static str, job: impl FnOnce() + Send + 'static) {
        if self.here {
            return job();
        }
        let mut q = lock(&self.queue);
        q.jobs.retain(|(w, _)| *w != what);
        q.jobs.push_back((what, Box::new(job)));
        self.queue.1.notify_all();
    }

    /// Waits until everything given so far is done, but not for a stuck disk: 2 s at most.
    /// Whether it is done.
    pub fn wait(&self) -> bool {
        self.wait_for(PATIENCE)
    }

    fn wait_for(&self, limit: Duration) -> bool {
        let q = lock(&self.queue);
        let left = self.queue.1.wait_timeout_while(q, limit, |q| q.busy || !q.jobs.is_empty());
        !left.unwrap_or_else(|e| e.into_inner()).1.timed_out()
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        lock(&self.queue).closed = true;
        self.queue.1.notify_all();
        // The thread is left alone after that: the crash report must not wait for it.
        self.wait();
    }
}

/// Days since 1970-01-01 to a civil (year, month, day) date (proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// `yyyymmdd-hhmmss` (UTC) of a time.
pub fn stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}{mo:02}{d:02}-{:02}{:02}{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// `14 Dec 2026`: the day of a time, for the player, so on the computer's own clock.
pub fn local_date(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (y, m, d) = civil_from_days((secs + utc_offset(secs)).div_euclid(86_400));
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{d} {} {y}", MONTHS[m as usize - 1])
}

/// `21:40`: the time of the day, on the computer's own clock.
pub fn local_time(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let of_day = (secs + utc_offset(secs)).rem_euclid(86_400);
    format!("{:02}:{:02}", of_day / 3600, of_day / 60 % 60)
}

/// How far the computer's clock was ahead of UTC at a time, in seconds; 0 when it cannot be told.
fn utc_offset(secs: i64) -> i64 {
    let at = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // Both only write to `tm`.
    #[cfg(unix)]
    let known = unsafe { !libc::localtime_r(&at, &mut tm).is_null() };
    #[cfg(windows)]
    let known = unsafe { libc::localtime_s(&mut tm, &at) == 0 };
    if !known {
        return 0;
    }
    let days = days_from_civil(tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64);
    let clock = tm.tm_hour as i64 * 3600 + tm.tm_min as i64 * 60 + tm.tm_sec as i64;
    days * 86_400 + clock - secs
}

/// The other way round than [`civil_from_days`].
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Whether the process that named a session folder (`...-<pid>`) is still running.
fn alive(name: &str) -> bool {
    let Some(pid) = name.rsplit('-').next().and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    if pid == std::process::id() {
        return true;
    }
    if cfg!(target_os = "linux") {
        Path::new("/proc").join(pid.to_string()).exists()
    } else {
        false
    }
}

/// Removes the oldest dead sessions so that at most `keep` remain (the new one included).
fn prune(sessions: &Path, keep: usize, new: &Path) {
    let Ok(rd) = std::fs::read_dir(sessions) else {
        return;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut excess = names.len().saturating_sub(keep);
    for n in names {
        if excess == 0 {
            break;
        }
        let p = sessions.join(&n);
        if p == new || alive(&n) {
            continue;
        }
        if std::fs::remove_dir_all(&p).is_ok() {
            excess -= 1;
        }
    }
}

impl Session {
    /// A new session under `data/sessions/`, pruned to the newest `keep`. Never fails: on an
    /// I/O error the session still exists in name and its writes are skipped.
    pub fn create(data: &Path, keep: usize) -> Session {
        let sessions = data.join("sessions");
        let base = format!("{}-{}", stamp(SystemTime::now()), std::process::id());
        let mut dir = sessions.join(&base);
        let mut n = 1;
        while dir.exists() {
            n += 1;
            dir = sessions.join(format!("{base}.{n}"));
        }
        let s = Session {
            files: Files { dir: dir.clone(), failed: Arc::default(), refused: Arc::default() },
            dir,
            started: Instant::now(),
            open: RefCell::default(),
        };
        match std::fs::create_dir_all(&s.dir) {
            Ok(()) => {
                prune(&sessions, keep, &s.dir);
                s.link_current(data);
            }
            Err(e) => s.fail(&format!("{}: {e}", s.dir.display())),
        }
        s
    }

    fn link_current(&self, data: &Path) {
        let current = data.join("current");
        #[cfg(unix)]
        {
            let rel = self.dir.strip_prefix(data).unwrap_or(&self.dir);
            // A temporary link renamed over `current`: the swap is atomic, so two runs starting
            // together can't trip over each other. A failure (a filesystem without links,
            // `current` being a folder) costs only the link, never the session.
            let tmp = data.join(format!(".current.{}", std::process::id()));
            let _ = std::fs::remove_file(&tmp);
            let r = std::os::unix::fs::symlink(rel, &tmp).and_then(|()| std::fs::rename(&tmp, &current));
            if let Err(e) = r {
                let _ = std::fs::remove_file(&tmp);
                eprintln!("[rs3] dev session: no `current` link ({}: {e})", current.display());
            }
        }
        #[cfg(not(unix))]
        {
            let txt = current.with_extension("txt");
            let r = std::fs::write(&txt, self.dir.to_string_lossy().as_bytes());
            if let Err(e) = r {
                eprintln!("[rs3] dev session: no `current` pointer ({}: {e})", txt.display());
            }
        }
    }

    fn fail(&self, what: &str) {
        self.files.fail(what);
    }

    /// Whether writes are being skipped after an error.
    pub fn is_off(&self) -> bool {
        self.files.is_off()
    }

    /// What another thread needs to write files here.
    pub fn files(&self) -> Files {
        self.files.clone()
    }

    /// When it began: the zero of every `t`.
    pub fn started(&self) -> Instant {
        self.started
    }

    /// A file in the session.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Seconds since the session started.
    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Appends `{"t":..,"kind":..,<fields>}` to `events.jsonl`.
    pub fn event(&self, kind: &str, fields: serde_json::Value) {
        if self.is_off() {
            return;
        }
        let mut obj = serde_json::Map::new();
        obj.insert("t".into(), serde_json::json!(self.elapsed()));
        obj.insert("kind".into(), kind.into());
        if let serde_json::Value::Object(f) = fields {
            obj.extend(f);
        }
        self.append("events.jsonl", &format!("{}\n", serde_json::Value::Object(obj)));
    }

    /// Appends `text` to `name`.
    pub fn append(&self, name: &str, text: &str) {
        if self.is_off() || text.is_empty() {
            return;
        }
        let mut open = self.open.borrow_mut();
        let file = match open.get_mut(name) {
            Some(f) => Ok(f),
            None => std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path(name))
                .map(|f| open.entry(name.to_owned()).or_insert(f)),
        };
        // One write, not a buffer: a line is with the system before the frame goes on.
        if let Err(e) = file.and_then(|f| f.write_all(text.as_bytes())) {
            self.fail(&format!("{name}: {e}"));
        }
    }

    /// Writes `name` whole (a temporary file, then a rename): readers never see half a file.
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) {
        self.files.write_atomic(name, bytes);
    }

    /// [`Session::write_atomic`], tried whatever failed before: for the crash report, which must
    /// not be lost to an earlier failure of something smaller.
    pub fn write_anyway(&self, name: &str, bytes: &[u8]) {
        self.files.write_anyway(name, bytes);
    }
}

/// The session's recorded input (`input.txt`), buffered and written about once a second. Any
/// lines still buffered are written when it is dropped, so the input that led to a crash (an
/// early return or a panic out of the frame loop) is kept.
pub struct InputRecorder<'a> {
    session: Option<&'a Session>,
    file: &'static str,
    buf: String,
}

impl<'a> InputRecorder<'a> {
    pub fn new(session: Option<&'a Session>) -> Self {
        Self::named(session, "input.txt")
    }

    /// A recorder of lines for another session file (`dt.txt`).
    pub fn named(session: Option<&'a Session>, file: &'static str) -> Self {
        Self {
            session,
            file,
            buf: String::new(),
        }
    }

    pub fn is_on(&self) -> bool {
        self.session.is_some()
    }

    /// One script line (no newline).
    pub fn push(&mut self, line: &str) {
        if self.session.is_some() {
            self.buf.push_str(line);
            self.buf.push('\n');
        }
    }

    pub fn flush(&mut self) {
        if let Some(s) = self.session {
            s.append(self.file, &std::mem::take(&mut self.buf));
        }
    }
}

impl Drop for InputRecorder<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn a_line_is_in_the_file_at_once_and_the_file_is_opened_once() {
        let d = tempfile::tempdir().unwrap();
        let s = Session::create(d.path(), 5);
        s.event("a", serde_json::json!({"n": 1}));
        let text = std::fs::read_to_string(s.path("events.jsonl")).unwrap();
        assert!(text.ends_with("\n") && text.contains("\"n\":1"), "{text}");
        // Moved away: a file opened anew for the next line would come back under the old name.
        std::fs::rename(s.path("events.jsonl"), s.path("moved.jsonl")).unwrap();
        s.event("b", serde_json::json!({}));
        assert_eq!(std::fs::read_to_string(s.path("moved.jsonl")).unwrap().lines().count(), 2);
        assert!(!s.path("events.jsonl").exists() && !s.is_off());
    }

    /// Work that does not end before `go` is sent, begun by the time this returns.
    fn held(b: &Background) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (begun, is_begun) = std::sync::mpsc::channel();
        b.run("gate", move || {
            begun.send(()).unwrap();
            let _ = gate.recv();
        });
        is_begun.recv_timeout(Duration::from_secs(20)).expect("begun on another thread");
        go
    }

    #[test]
    fn work_in_the_background_is_not_waited_for_and_only_the_newest_of_a_kind_is_done() {
        let d = tempfile::tempdir().unwrap();
        let s = Session::create(d.path(), 5);
        let b = Background::default();
        let go = held(&b);
        for n in 0..50 {
            let files = s.files();
            b.run("reading", move || files.append("mem.csv", &format!("{n}\n")));
            let files = s.files();
            b.run("live", move || {
                files.append("order.txt", "live\n");
                files.write_atomic("live.json", n.to_string().as_bytes());
            });
        }
        assert!(!s.path("live.json").exists() && !s.path("mem.csv").exists(), "the thread is held");
        go.send(()).unwrap();
        assert!(b.wait());
        let text = |n: &str| std::fs::read_to_string(s.path(n)).unwrap();
        assert_eq!((text("live.json").as_str(), text("mem.csv").as_str(), text("order.txt").as_str()), ("49", "49\n", "live\n"));
        let files = s.files();
        b.run("live", move || {
            std::thread::sleep(Duration::from_millis(50));
            files.write_atomic("live.json", b"last");
        });
        drop(b);
        assert_eq!(text("live.json"), "last", "dropping it waits");
    }

    #[test]
    fn work_that_is_stuck_is_waited_for_only_so_long_and_a_panic_does_not_stop_the_rest() {
        let b = Background::default();
        let go = held(&b);
        assert!(!b.wait_for(Duration::from_millis(30)), "not done");
        let from = Instant::now();
        drop(b);
        let took = from.elapsed();
        assert!(took >= PATIENCE && took < PATIENCE + Duration::from_secs(5), "{took:?}");
        drop(go);
        let b = Background::default();
        b.run("a", || panic!("on purpose, in a test"));
        let done = Arc::new(AtomicBool::new(false));
        let set = done.clone();
        b.run("b", move || set.store(true, Ordering::Relaxed));
        assert!(b.wait() && done.load(Ordering::Relaxed));
    }

    #[test]
    fn a_write_that_fails_in_the_background_turns_the_session_off() {
        let d = tempfile::tempdir().unwrap();
        let s = Session::create(d.path(), 5);
        // As with a full disk, the bytes cannot be written.
        std::fs::create_dir_all(s.path(".live.json.tmp")).unwrap();
        let (b, files) = (Background::default(), s.files());
        b.run("live", move || files.write_live(b"{}", false));
        assert!(b.wait());
        assert!(s.is_off());
    }

    #[test]
    fn a_live_json_that_cannot_be_replaced_leaves_the_other_files_on() {
        let d = tempfile::tempdir().unwrap();
        let s = Session::create(d.path(), 5);
        // A folder in its place: the rename onto it is refused.
        std::fs::create_dir_all(s.path("live.json/x")).unwrap();
        s.files().write_live(b"1", false);
        assert!(!s.is_off() && !s.path(".live.json.tmp").exists());
        s.write_atomic("modules.txt", b"a.dll");
        s.append("mem.csv", "1\n");
        assert_eq!(std::fs::read_to_string(s.path("modules.txt")).unwrap(), "a.dll");
        assert_eq!(std::fs::read_to_string(s.path("mem.csv")).unwrap(), "1\n");
        std::fs::remove_dir_all(s.path("live.json")).unwrap();
        s.files().write_live(b"2", false);
        assert_eq!(std::fs::read_to_string(s.path("live.json")).unwrap(), "2", "the next one is written");
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn what_a_link_in_an_old_session_leads_to_is_not_deleted() {
        let (d, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(outside.path().join("mine.txt"), "mine").unwrap();
        let old = d.path().join("sessions/20000101-000001-99999901");
        std::fs::create_dir_all(&old).unwrap();
        crate::test_fs::link_dir(outside.path(), &old.join("link"));
        Session::create(d.path(), 1);
        assert!(!old.exists() && outside.path().join("mine.txt").is_file());
        // A session that is itself a link is none.
        crate::test_fs::link_dir(outside.path(), &old);
        Session::create(d.path(), 1);
        assert!(old.exists() && outside.path().join("mine.txt").is_file());
    }
}
