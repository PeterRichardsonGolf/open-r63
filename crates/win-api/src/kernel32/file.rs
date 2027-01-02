//! Files: `CreateFile`, `CloseHandle`, and the thread's last error.

use std::fs::OpenOptions;

use x86_jit::{ExecError, HostRet, Machine};

use crate::vfs::ask::{self, Ask};
use crate::{FileObj, Object, Origin, Win32Error, WinState, read_cstr, read_wstr};

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const FILE_WRITE_DATA: u32 = 0x2;
const FILE_APPEND_DATA: u32 = 0x4;
const CREATE_NEW: u32 = 1;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const OPEN_ALWAYS: u32 = 4;
const TRUNCATE_EXISTING: u32 = 5;
pub(crate) const INVALID_HANDLE_VALUE: u32 = 0xFFFF_FFFF;

/// `HANDLE CreateFileA(LPCSTR, DWORD access, DWORD share, LPSECURITY_ATTRIBUTES,
/// DWORD disposition, DWORD flags, HANDLE template)`
pub(crate) fn create_file_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let path = read_cstr(m, m.arg(0)?)?;
    create_file(m, &path)
}

pub(crate) fn create_file_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let path = read_wstr(m, m.arg(0)?)?;
    create_file(m, &path)
}

/// Whether the guest must not see this movie: every `.bik` when `all`, else (`startup`) only
/// the startup movies (`Logos*`, `RS_Intro*`) in any folder, so mod layers' copies hide too, and
/// the files under `int\`.
fn is_hidden_movie(path: &str, all: bool, startup: bool) -> bool {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    if !p.ends_with(".bik") {
        return false;
    }
    if all {
        return true;
    }
    let name = p.rsplit('\\').next().unwrap_or(&p);
    startup && (name.starts_with("logos") || name.starts_with("rs_intro") || p.contains("\\int\\"))
}

fn create_file(m: &mut Machine, path: &str) -> Result<HostRet, ExecError> {
    let started = std::time::Instant::now();
    let r = ask::timed(Ask::Open, || create_file_inner(m, path));
    io_stats::add(&io_stats::OPENS, started.elapsed());
    r
}

fn create_file_inner(m: &mut Machine, path: &str) -> Result<HostRet, ExecError> {
    let (access, disposition) = (m.arg(1)?, m.arg(4)?);
    // `RS3_TRACE_OPEN=<text>` logs every open whose path contains the text (diagnosis).
    static TRACE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let trace = TRACE.get_or_init(|| {
        std::env::var("RS3_TRACE_OPEN")
            .ok()
            .map(|t| t.to_ascii_lowercase())
    });
    if let Some(t) = trace
        && path.to_ascii_lowercase().contains(t.as_str())
    {
        eprintln!("[open] {path} access={access:#x} disposition={disposition}");
    }
    let r = m.with_ext::<WinState, _>(|_, st| {
        if is_hidden_movie(path, st.cfg.skip_movies, st.cfg.skip_startup_movies) {
            return Err(Win32Error::FILE_NOT_FOUND);
        }
        let r = open(st, path, access, disposition);
        if r.is_err()
            && let Some(name) = watched(&st.watched_opens, path)
            && !st.failed_opens.contains(name)
        {
            st.failed_opens.push(name.clone());
        }
        r
    });
    match r {
        Ok((h, existed)) => {
            if matches!(disposition, CREATE_ALWAYS | OPEN_ALWAYS) {
                let code = if existed {
                    Win32Error::ALREADY_EXISTS
                } else {
                    Win32Error::SUCCESS
                };
                crate::set_last_error(m, code.0)?;
            }
            m.set_eax(h);
        }
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            m.set_eax(INVALID_HANDLE_VALUE);
        }
    }
    Ok(HostRet::RetN(28))
}

/// A successful open of a watched file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// The file name, as it was given to [`watch_opens`].
    pub name: String,
    pub host: std::path::PathBuf,
    pub bytes: u64,
}

/// Keeps every later open of a file with one of these names (lower case, no folder) for
/// [`take_opens`], and the names whose open failed for [`failed_opens`]. Replaces the names
/// watched before; none turns it off.
pub fn watch_opens(m: &mut Machine, names: Vec<String>) {
    if let Some(st) = m.ext_mut::<WinState>() {
        st.watched_opens = names;
    }
}

/// The watched name `path` ends in, if any. With nothing watched it costs one test.
fn watched<'a>(names: &'a [String], path: &str) -> Option<&'a String> {
    if names.is_empty() {
        return None;
    }
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    names.iter().find(|w| w.eq_ignore_ascii_case(name))
}

/// The watched opens since the last take, oldest first (none before this crate is installed).
pub fn take_opens(m: &mut Machine) -> Vec<Opened> {
    m.ext_mut::<WinState>()
        .map(|st| std::mem::take(&mut st.opens))
        .unwrap_or_default()
}

/// The watched names with at least one failed open, each once. The game looks for a package by
/// opening its name in one folder after another, so one that opened later may be here too.
pub fn failed_opens(m: &Machine) -> &[String] {
    m.ext::<WinState>().map_or(&[], |st| &st.failed_opens)
}

/// Opens `path` per `CreateFile` semantics; returns the handle and whether the file existed.
fn open(
    st: &mut WinState,
    path: &str,
    access: u32,
    disposition: u32,
) -> Result<(u32, bool), Win32Error> {
    let write = access & (GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA | FILE_APPEND_DATA) != 0;
    let read = access & (GENERIC_READ | GENERIC_ALL) != 0 || !write;
    // The game probes some files every frame (PunkBuster's updates): a missing read-only open
    // is remembered until the guest changes the file system.
    let probe = (disposition == OPEN_EXISTING && !write)
        .then(|| (st.vfs.absolute(path).to_ascii_lowercase(), st.vfs.generation()));
    if let Some((key, generation)) = &probe
        && let Some(&(g, e)) = st.missing_opens.get(key)
        && g == *generation
    {
        return Err(e);
    }
    let existing = st.vfs.find(path);
    if existing.as_ref().is_some_and(|f| f.is_dir()) {
        return Err(Win32Error::ACCESS_DENIED);
    }
    let existed = existing.is_some();
    let mut opts = OpenOptions::new();
    opts.read(read);
    let (host, origin) = match disposition {
        OPEN_EXISTING if !write => match existing {
            Some(f) => (f.path, f.origin),
            None => {
                let e = st.vfs.missing_error(path);
                if let Some((key, generation)) = probe {
                    st.missing_opens.insert(key, (generation, e));
                }
                return Err(e);
            }
        },
        OPEN_EXISTING | TRUNCATE_EXISTING => {
            if !existed {
                return Err(st.vfs.missing_error(path));
            }
            opts.write(true).truncate(disposition == TRUNCATE_EXISTING);
            (st.vfs.resolve_write(path)?, Origin::Overlay)
        }
        CREATE_NEW => {
            if existed {
                return Err(Win32Error::FILE_EXISTS);
            }
            opts.write(true).create_new(true);
            (st.vfs.resolve_write(path)?, Origin::Overlay)
        }
        CREATE_ALWAYS => {
            opts.write(true).create(true).truncate(true);
            (st.vfs.resolve_write(path)?, Origin::Overlay)
        }
        OPEN_ALWAYS => {
            opts.write(true).create(true);
            (st.vfs.resolve_write(path)?, Origin::Overlay)
        }
        _ => return Err(Win32Error::INVALID_PARAMETER),
    };
    let file = opts.open(&host).map_err(|_| Win32Error::ACCESS_DENIED)?;
    st.vfs_opens.insert(path.to_owned(), origin);
    if let Some(name) = watched(&st.watched_opens, path) {
        st.opens.push(Opened {
            name: name.clone(),
            host: host.clone(),
            bytes: file.metadata().map_or(0, |md| md.len()),
        });
    }
    let h = st.handles.insert(Object::File(FileObj {
        file,
        guest_path: path.to_owned(),
        host_path: host,
        last_write_buf: 0,
    }));
    Ok((h, existed))
}

/// How the C runtime opens a stream.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StreamMode {
    /// `r`, and `r+` with `update`: the file must exist.
    Read { update: bool },
    /// `w`: a new or emptied file.
    Create,
    /// `a`: a new file, or writes at the end.
    Append,
}

/// Opens a file for the C runtime by the same rules as `CreateFile`; the caller owns it, there is
/// no handle.
pub(crate) fn open_stream(
    m: &mut Machine,
    path: &str,
    mode: StreamMode,
) -> Result<std::fs::File, Win32Error> {
    use std::io::Seek;
    let (access, disposition) = match mode {
        StreamMode::Read { update: false } => (GENERIC_READ, OPEN_EXISTING),
        StreamMode::Read { update: true } => (GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING),
        StreamMode::Create => (GENERIC_READ | GENERIC_WRITE, CREATE_ALWAYS),
        StreamMode::Append => (GENERIC_READ | GENERIC_WRITE, OPEN_ALWAYS),
    };
    let st = crate::state_mut(m);
    let (h, _) = open(st, path, access, disposition)?;
    let Some(Object::File(mut f)) = st.handles.close(h) else {
        return Err(Win32Error::INVALID_HANDLE);
    };
    if matches!(mode, StreamMode::Append) {
        let _ = f.file.seek(std::io::SeekFrom::End(0));
    }
    Ok(f.file)
}

/// `BOOL CloseHandle(HANDLE)`
pub(crate) fn close_handle(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let closed = match m.ext_mut::<WinState>().expect("win-api installed").handles.close(h) {
        Some(Object::File(f)) => ask::timed(Ask::Close, || {
            drop(f);
            true
        }),
        other => other.is_some(),
    };
    if !closed {
        crate::set_last_error(m, Win32Error::INVALID_HANDLE.0)?;
    }
    m.set_eax(u32::from(closed));
    Ok(HostRet::RetN(4))
}

/// `DWORD GetLastError(void)`
pub(crate) fn get_last_error(m: &mut Machine) -> Result<HostRet, ExecError> {
    let e = crate::last_error(m);
    m.set_eax(e);
    Ok(HostRet::RetN(0))
}

/// `void SetLastError(DWORD)`
pub(crate) fn set_last_error(m: &mut Machine) -> Result<HostRet, ExecError> {
    let e = m.arg(0)?;
    crate::set_last_error(m, e)?;
    Ok(HostRet::RetN(4))
}

/// `BOOL WriteFile(HANDLE, LPCVOID, DWORD, LPDWORD written, LPOVERLAPPED)`
pub(crate) fn write_file(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, buf, n, written) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let mut bytes = vec![0u8; n as usize];
    m.mem().read_bytes(buf, &mut bytes)?;
    let r = if super::console::is_console(h) {
        super::console::write_console(m, h, &bytes);
        Ok(())
    } else {
        match crate::state_mut(m).handles.get_mut(h) {
            Some(Object::File(f)) => {
                use std::io::Write;
                f.last_write_buf = buf;
                let r = f
                    .file
                    .write_all(&bytes)
                    .map_err(|_| Win32Error::ACCESS_DENIED);
                if r.is_ok() && log_tap::is_log(&f.guest_path) {
                    log_tap::feed(&bytes);
                }
                r
            }
            _ => Err(Win32Error::INVALID_HANDLE),
        }
    };
    finish_io(m, r.map(|()| n), written)
}

/// `BOOL ReadFile(HANDLE, LPVOID, DWORD, LPDWORD read, LPOVERLAPPED)`; stdin is empty.
pub(crate) fn read_file(m: &mut Machine) -> Result<HostRet, ExecError> {
    let started = std::time::Instant::now();
    let r = read_file_inner(m);
    io_stats::add(&io_stats::READS, started.elapsed());
    r
}

fn read_file_inner(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, buf, n, read) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let r = if super::console::is_console(h) {
        Ok(Vec::new())
    } else {
        match crate::state_mut(m).handles.get_mut(h) {
            Some(Object::File(f)) => {
                use std::io::Read;
                let mut b = vec![0u8; n as usize];
                let mut got = 0;
                loop {
                    match f.file.read(&mut b[got..]) {
                        Ok(0) => break,
                        Ok(k) => {
                            got += k;
                            if got == b.len() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                b.truncate(got);
                Ok(b)
            }
            _ => Err(Win32Error::INVALID_HANDLE),
        }
    };
    let r = match r {
        Ok(b) => {
            m.mem_mut().write_bytes(buf, &b)?;
            io_stats::BYTES.fetch_add(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
            Ok(b.len() as u32)
        }
        Err(e) => Err(e),
    };
    finish_io(m, r, read)
}

/// Stores the byte count (0 on failure) and returns TRUE/FALSE with the last error.
fn finish_io(
    m: &mut Machine,
    r: Result<u32, Win32Error>,
    count: u32,
) -> Result<HostRet, ExecError> {
    let (ok, n) = match r {
        Ok(n) => (1, n),
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            (0, 0)
        }
    };
    if count != 0 {
        m.mem_mut().write_u32(count, n)?;
    }
    m.set_eax(ok);
    Ok(HostRet::RetN(20))
}

/// Runs `f` on the open file behind `h`.
fn with_file<R>(
    m: &mut Machine,
    h: u32,
    f: impl FnOnce(&mut FileObj) -> Result<R, Win32Error>,
) -> Result<R, Win32Error> {
    match crate::state_mut(m).handles.get_mut(h) {
        Some(Object::File(file)) => f(file),
        _ => Err(Win32Error::INVALID_HANDLE),
    }
}

fn bool_result(
    m: &mut Machine,
    r: Result<(), Win32Error>,
    args: u32,
) -> Result<HostRet, ExecError> {
    let ok = match r {
        Ok(()) => 1,
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            0
        }
    };
    m.set_eax(ok);
    Ok(HostRet::RetN(4 * args))
}

/// `DWORD SetFilePointer(HANDLE, LONG low, PLONG high, DWORD method)`
pub(crate) fn set_file_pointer(m: &mut Machine) -> Result<HostRet, ExecError> {
    use std::io::{Seek, SeekFrom};
    let (h, low, high_p, method) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let dist = if high_p != 0 {
        (i64::from(m.mem().read_u32(high_p)? as i32) << 32) | i64::from(low)
    } else {
        i64::from(low as i32)
    };
    let r = with_file(m, h, |f| {
        let base = match method {
            0 => 0,
            1 => f
                .file
                .stream_position()
                .map_err(|_| Win32Error::INVALID_HANDLE)? as i64,
            2 => f
                .file
                .metadata()
                .map_err(|_| Win32Error::INVALID_HANDLE)?
                .len() as i64,
            _ => return Err(Win32Error::INVALID_PARAMETER),
        };
        let pos = base + dist;
        if pos < 0 {
            return Err(Win32Error::NEGATIVE_SEEK);
        }
        f.file
            .seek(SeekFrom::Start(pos as u64))
            .map_err(|_| Win32Error::INVALID_HANDLE)
    });
    match r {
        Ok(pos) => {
            if high_p != 0 {
                m.mem_mut().write_u32(high_p, (pos >> 32) as u32)?;
            }
            crate::set_last_error(m, 0)?;
            m.set_eax(pos as u32);
        }
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            m.set_eax(INVALID_HANDLE_VALUE);
        }
    }
    Ok(HostRet::RetN(16))
}

/// `DWORD GetFileSize(HANDLE, LPDWORD high)`
pub(crate) fn get_file_size(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, high) = (m.arg(0)?, m.arg(1)?);
    let r = with_file(m, h, |f| {
        f.file
            .metadata()
            .map(|md| md.len())
            .map_err(|_| Win32Error::INVALID_HANDLE)
    });
    match r {
        Ok(len) => {
            if high != 0 {
                m.mem_mut().write_u32(high, (len >> 32) as u32)?;
            }
            m.set_eax(len as u32);
        }
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            m.set_eax(INVALID_HANDLE_VALUE);
        }
    }
    Ok(HostRet::RetN(8))
}

/// `BOOL FlushFileBuffers(HANDLE)`
pub(crate) fn flush_file_buffers(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = if super::console::is_console(h) {
        Ok(())
    } else {
        with_file(m, h, |f| {
            use std::io::Write;
            f.file.flush().map_err(|_| Win32Error::ACCESS_DENIED)
        })
    };
    bool_result(m, r, 1)
}

/// `BOOL SetEndOfFile(HANDLE)`: truncates or extends to the file pointer.
pub(crate) fn set_end_of_file(m: &mut Machine) -> Result<HostRet, ExecError> {
    use std::io::Seek;
    let h = m.arg(0)?;
    let r = with_file(m, h, |f| {
        let pos = f
            .file
            .stream_position()
            .map_err(|_| Win32Error::INVALID_HANDLE)?;
        f.file.set_len(pos).map_err(|_| Win32Error::ACCESS_DENIED)
    });
    bool_result(m, r, 1)
}

/// `BOOL GetFileInformationByHandle(HANDLE, LPBY_HANDLE_FILE_INFORMATION)`
pub(crate) fn get_file_information_by_handle(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, out) = (m.arg(0)?, m.arg(1)?);
    let r = with_file(m, h, |f| {
        let md = f.file.metadata().map_err(|_| Win32Error::INVALID_HANDLE)?;
        // A stable file index from the guest path.
        let index = f
            .guest_path
            .to_ascii_uppercase()
            .bytes()
            .fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
            });
        Ok((md.len(), super::fs::file_time(&md), index))
    });
    match r {
        Ok((len, ft, index)) => {
            let fields: [u32; 13] = [
                0x20,
                ft as u32,
                (ft >> 32) as u32,
                ft as u32,
                (ft >> 32) as u32,
                ft as u32,
                (ft >> 32) as u32,
                0x5253_3330,
                (len >> 32) as u32,
                len as u32,
                1,
                (index >> 32) as u32,
                index as u32,
            ];
            for (i, v) in fields.into_iter().enumerate() {
                m.mem_mut().write_u32(out + 4 * i as u32, v)?;
            }
            m.set_eax(1);
        }
        Err(e) => {
            crate::set_last_error(m, e.0)?;
            m.set_eax(0);
        }
    }
    Ok(HostRet::RetN(8))
}

/// `BOOL GetFileTime(HANDLE, LPFILETIME creation, LPFILETIME access, LPFILETIME write)`: all
/// three are the host modification time.
pub(crate) fn get_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = with_file(m, h, |f| {
        f.file
            .metadata()
            .map(|md| super::fs::file_time(&md))
            .map_err(|_| Win32Error::INVALID_HANDLE)
    });
    let r = match r {
        Ok(ft) => {
            for i in 1..=3 {
                let p = m.arg(i)?;
                if p != 0 {
                    m.mem_mut().write_u64(p, ft)?;
                }
            }
            Ok(())
        }
        Err(e) => Err(e),
    };
    bool_result(m, r, 4)
}

/// `BOOL SetFileTime(HANDLE, …)`: accepted, not stored.
pub(crate) fn set_file_time(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = with_file(m, h, |_| Ok(()));
    bool_result(m, r, 4)
}

/// `BOOL LockFile(HANDLE, DWORD, DWORD, DWORD, DWORD)` / `UnlockFile`: one process, so always
/// granted.
pub(crate) fn lock_file(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = with_file(m, h, |_| Ok(()));
    bool_result(m, r, 5)
}

/// Process-wide file-read counters (`ReadFile`, `CreateFile`) for hitch hunting.
pub mod io_stats {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::Duration;

    /// Calls and nanoseconds.
    pub(super) struct Pair(AtomicU64, AtomicU64);
    pub(super) static READS: Pair = Pair(AtomicU64::new(0), AtomicU64::new(0));
    pub(super) static OPENS: Pair = Pair(AtomicU64::new(0), AtomicU64::new(0));
    pub(super) static BYTES: AtomicU64 = AtomicU64::new(0);

    pub(super) fn add(p: &Pair, d: Duration) {
        p.0.fetch_add(1, Relaxed);
        p.1.fetch_add(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX), Relaxed);
    }

    /// File I/O done by the guest so far.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct IoStats {
        pub reads: u64,
        pub read_bytes: u64,
        pub read_ns: u64,
        pub opens: u64,
        pub open_ns: u64,
    }

    impl IoStats {
        /// What happened between `earlier` and `self`.
        pub fn since(&self, e: &Self) -> Self {
            Self {
                reads: self.reads - e.reads,
                read_bytes: self.read_bytes - e.read_bytes,
                read_ns: self.read_ns - e.read_ns,
                opens: self.opens - e.opens,
                open_ns: self.open_ns - e.open_ns,
            }
        }
    }

    pub fn snapshot() -> IoStats {
        IoStats {
            reads: READS.0.load(Relaxed),
            read_bytes: BYTES.load(Relaxed),
            read_ns: READS.1.load(Relaxed),
            opens: OPENS.0.load(Relaxed),
            open_ns: OPENS.1.load(Relaxed),
        }
    }
}

/// A hook that sees the bytes the guest writes to a `*.log` file (the game's own log), set by
/// the launcher so this crate need not know who reads them.
pub mod log_tap {
    use std::sync::{Arc, RwLock};

    pub type Hook = Arc<dyn Fn(&[u8]) + Send + Sync>;
    static HOOK: RwLock<Option<Hook>> = RwLock::new(None);

    /// Installs the hook, or removes it with `None`.
    pub fn set(h: Option<Hook>) {
        *HOOK.write().unwrap_or_else(|e| e.into_inner()) = h;
    }

    /// Whether a guest path names a log file.
    pub(super) fn is_log(guest_path: &str) -> bool {
        guest_path.len() >= 4 && guest_path.as_bytes()[guest_path.len() - 4..].eq_ignore_ascii_case(b".log")
    }

    /// Passes bytes to the hook, if one is installed (`WriteFile` does this for `*.log` files).
    pub fn feed(bytes: &[u8]) {
        let hook = HOOK.read().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(h) = hook {
            h(bytes);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_log_files_are_tapped() {
            assert!(is_log("C:\\Game\\Save\\RavenShield.LOG"));
            assert!(is_log("ravenshield.log"));
            assert!(!is_log("R6.ini"));
            assert!(!is_log("log"));
        }

        #[test]
        fn the_hook_gets_the_bytes() {
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            let s2 = seen.clone();
            set(Some(Arc::new(move |b: &[u8]| s2.lock().unwrap().extend_from_slice(b))));
            feed(b"abc");
            set(None);
            feed(b"ignored");
            assert_eq!(*seen.lock().unwrap(), b"abc");
        }
    }
}
