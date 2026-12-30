//! One folder per run: `<data>/sessions/<yyyymmdd-hhmmss>-<pid>/`, with `<data>/current`
//! pointing at the newest. Writes never fail the game: after the first error a session reports
//! once and goes quiet.

use std::cell::Cell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct Session {
    pub dir: PathBuf,
    started: Instant,
    /// A write failed (reported once); later failures are silent.
    failed: Cell<bool>,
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
            dir,
            started: Instant::now(),
            failed: Cell::new(false),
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
        if !self.failed.replace(true) {
            eprintln!("[rs3] dev session: {what} (telemetry off for this run)");
        }
    }

    /// Whether writes are being skipped after an error.
    pub fn is_off(&self) -> bool {
        self.failed.get()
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
        let line = serde_json::Value::Object(obj).to_string();
        let r = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("events.jsonl"))
            .and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = r {
            self.fail(&format!("events.jsonl: {e}"));
        }
    }

    /// Appends `text` to `name`.
    pub fn append(&self, name: &str, text: &str) {
        if self.is_off() || text.is_empty() {
            return;
        }
        let r = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path(name))
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if let Err(e) = r {
            self.fail(&format!("{name}: {e}"));
        }
    }

    /// Writes `name` whole (a temporary file, then a rename): readers never see half a file.
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) {
        if !self.is_off() {
            self.write_anyway(name, bytes);
        }
    }

    /// [`Session::write_atomic`], tried whatever failed before: for the crash report, which must
    /// not be lost to an earlier failure of something smaller.
    pub fn write_anyway(&self, name: &str, bytes: &[u8]) {
        let path = self.path(name);
        let tmp = self.path(&format!(".{name}.tmp"));
        let r = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path));
        if let Err(e) = r {
            let _ = std::fs::remove_file(&tmp);
            self.fail(&format!("{name}: {e}"));
        }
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
