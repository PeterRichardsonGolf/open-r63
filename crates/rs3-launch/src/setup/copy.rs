//! The copy rules of first-start setup: a copy adds files to the data folder and never replaces
//! one that is already there. Earlier runs may have left saves and key binds in an overlay; those
//! win, and the files left out are listed.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use ue_package::PackageSummary;

use super::run::canonical_lenient;
use crate::launcher::staging::has_mark;

/// What tells a file from another version of it: its size and, for a package, the GUID in its
/// header.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct FileId {
    pub(crate) size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) guid: Option<String>,
}

impl FileId {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = Vec::new();
        file.take(0x2000).read_to_end(&mut head)?;
        let guid = PackageSummary::parse_head(&head).ok().map(|s| s.guid.iter().map(|b| format!("{b:02x}")).collect());
        Ok(Self { size, guid })
    }
}

/// Reads a finished copy back: an error when it is not the file the source was (`want`).
pub(crate) fn check_copy(copy: &Path, want: &FileId) -> io::Result<()> {
    let got = FileId::read(copy)?;
    if got == *want {
        return Ok(());
    }
    Err(io::Error::other(if got.size == want.size {
        "the copy is not the same package as the source".to_string()
    } else {
        format!("the copy has {} bytes, the source {}", got.size, want.size)
    }))
}

/// How far the copy of the mod files is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress<'a> {
    /// The mod layer that is being copied.
    pub layer: &'a str,
    pub files_done: usize,
    /// All that this run is known to copy. It grows when a pack folder's files come after those
    /// of the game folder.
    pub files: usize,
    pub bytes_done: u64,
    pub bytes: u64,
}

/// How much is copied or compared before the player's Cancel is looked at again.
const PIECE: u64 = 4 << 20;

pub(crate) fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "the copy was stopped")
}

/// Asked before each file and each [`PIECE`] of one; an error ends the work.
pub(crate) type GoOn<'a> = dyn FnMut() -> io::Result<()> + 'a;

/// Copies mod files piece by piece, tells how far it is, and stops when it is told to. It also
/// remembers what went wrong, for a caller that has more to say about it than the error's text.
pub(crate) struct Meter<'a> {
    /// Says how far the copy is; `false` stops it.
    tell: &'a mut dyn FnMut(Progress<'_>) -> bool,
    layer: String,
    files_done: usize,
    files: usize,
    bytes_done: u64,
    bytes: u64,
    /// The copy was told to stop.
    pub(crate) stopped: bool,
    /// It is too late to stop.
    pub(crate) to_the_end: bool,
    /// The drive of the copies is full.
    pub(crate) full: bool,
    /// The source files that could not be read.
    pub(crate) unread: Vec<PathBuf>,
}

impl<'a> Meter<'a> {
    pub(crate) fn new(tell: &'a mut dyn FnMut(Progress<'_>) -> bool) -> Self {
        Self {
            tell,
            layer: String::new(),
            files_done: 0,
            files: 0,
            bytes_done: 0,
            bytes: 0,
            stopped: false,
            to_the_end: false,
            full: false,
            unread: Vec::new(),
        }
    }

    /// These files are going to be copied too.
    pub(crate) fn expect(&mut self, files: usize, bytes: u64) {
        self.files += files;
        self.bytes += bytes;
    }

    /// The next files are this layer's.
    pub(crate) fn layer(&mut self, name: &str) {
        self.layer = name.to_string();
    }

    /// The layer the copy is at, or was at when it failed.
    pub(crate) fn at(&self) -> &str {
        &self.layer
    }

    /// Says how far the copy is, also while files are only compared. An error when it is to stop.
    pub(crate) fn tell(&mut self) -> io::Result<()> {
        let now = Progress {
            layer: &self.layer,
            files_done: self.files_done,
            files: self.files,
            bytes_done: self.bytes_done,
            bytes: self.bytes,
        };
        if self.stopped || !(self.tell)(now) && !self.to_the_end {
            self.stopped = true;
            return Err(stopped());
        }
        Ok(())
    }

    /// A file that needs no copy, of this size, counts as done.
    pub(crate) fn skip(&mut self, bytes: u64) {
        self.files_done += 1;
        self.bytes_done += bytes;
    }

    /// Copies `src` over `dst`.
    pub(crate) fn copy(&mut self, src: &Path, dst: &Path) -> io::Result<()> {
        self.tell()?;
        let from = std::fs::File::open(src).inspect_err(|_| self.not_read(src))?;
        let mut to = std::fs::File::create(dst).inspect_err(|e| self.write_failed(e))?;
        loop {
            use std::io::Read;
            match io::copy(&mut (&from).take(PIECE), &mut to) {
                Ok(0) => break,
                Ok(n) => {
                    self.bytes_done += n;
                    self.tell()?;
                }
                Err(e) => {
                    self.write_failed(&e);
                    // Which side it was, the error does not say.
                    if !self.full && !readable(src) {
                        self.not_read(src);
                    }
                    return Err(e);
                }
            }
        }
        self.files_done += 1;
        self.tell()
    }

    /// Something could not be written.
    pub(crate) fn write_failed(&mut self, e: &io::Error) {
        self.full |= matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded);
    }

    fn not_read(&mut self, src: &Path) {
        if !self.unread.iter().any(|p| p == src) {
            self.unread.push(src.to_path_buf());
        }
    }

    /// After a failure: which of these files cannot be opened, so that the player sees all of them
    /// at once.
    pub(crate) fn look_at<'p>(&mut self, files: impl Iterator<Item = &'p Path>) {
        if self.stopped || self.full {
            return;
        }
        for f in files {
            if std::fs::File::open(f).is_err() {
                self.not_read(f);
            }
        }
    }
}

/// The whole file can be read.
pub(crate) fn readable(p: &Path) -> bool {
    std::fs::File::open(p).and_then(|mut f| io::copy(&mut f, &mut io::sink())).is_ok()
}

/// The free space of the drive that holds `dir`, or that will hold it: `None` when it cannot be
/// told.
pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = std::path::absolute(dir).ok()?;
    let there = dir.ancestors().find(|p| p.is_dir())?;
    space_at(there)
}

#[cfg(unix)]
fn space_at(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero byte and `s` is a statvfs to fill in.
    if unsafe { libc::statvfs(path.as_ptr(), s.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs filled it in.
    let s = unsafe { s.assume_init() };
    #[allow(clippy::unnecessary_cast)] // The fields are narrower on some systems.
    Some((s.f_bavail as u64).saturating_mul(s.f_frsize as u64))
}

#[cfg(windows)]
fn space_at(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
    }
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let none = std::ptr::null_mut();
    // SAFETY: the path ends with a zero, `free` takes the answer, and null asks for nothing.
    (unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, none, none) } != 0).then_some(free)
}

/// Writes a file whole: whoever reads it, and a write that fails, finds the old file or the new one.
/// The new one can be read and written by the same people as the old one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new(""));
    let (part, mut f) = new_part(dir, path.file_name().unwrap_or_default(), "writing")?;
    // Before anything is in it. Some drives have no permissions.
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(path) {
        let _ = f.set_permissions(old.permissions());
    }
    let written = f.write_all(bytes).and_then(|()| f.sync_all());
    drop(f);
    written
        .and_then(|()| patiently(cfg!(windows), || std::fs::rename(&part, path)))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
}

thread_local! {
    static FAIL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// For tests, also those outside the crate: `run` while files with this name cannot be written on this thread,
/// as on a drive that is full.
#[doc(hidden)]
pub fn fail_writes_of<T>(name: &str, run: impl FnOnce() -> T) -> T {
    FAIL.set(Some(name.into()));
    let done = run();
    FAIL.set(None);
    done
}

/// How often [`patiently`] tries again, and how long it waits before each time: half a second in all.
const AGAIN: u32 = 10;
const WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// `rename`, tried again for a short time while access is denied, if `again`. On Windows a file that
/// another program has open cannot be replaced, and a virus scanner opens a file that was written a
/// moment ago.
pub(crate) fn patiently(again: bool, mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    // Another program has it open: "sharing violation", which is no `PermissionDenied`.
    let busy = |e: &io::Error| {
        e.kind() == io::ErrorKind::PermissionDenied || (cfg!(windows) && e.raw_os_error() == Some(32))
    };
    for _ in 0..if again { AGAIN } else { 0 } {
        match rename() {
            Err(e) if busy(&e) => std::thread::sleep(WAIT),
            done => return done,
        }
    }
    rename()
}

/// Writes a new file whole, and never over one that is there: whoever finds the file finds all of
/// it, also after a power cut. Returns whether it wrote.
pub(crate) fn write_new_whole(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    use std::io::Write;
    write_new_with(path, |f| f.write_all(bytes))
}

/// [`write_new_whole`], with `fill` to write what is in it.
fn write_new_with(path: &Path, fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>) -> io::Result<bool> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let (part, mut file) = new_part(dir, path.file_name().unwrap_or_default(), "writing")?;
    let filled = fill(&mut file).and_then(|()| file.sync_all());
    drop(file);
    filled.inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    let wrote = publish(&part, path)?;
    if let Some(dir) = path.parent() {
        sync_names(dir);
    }
    Ok(wrote)
}

/// The drive has all of these files, which are under `dir`, before anything is written that counts
/// on them. One request for all of them where there is such a thing.
#[cfg(target_os = "linux")]
pub(crate) fn sync_files(dir: &Path, _: impl Iterator<Item = PathBuf>) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let dir = std::fs::File::open(dir)?;
    // SAFETY: the descriptor is open until the end of the function.
    match unsafe { libc::syncfs(dir.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn sync_files(_: &Path, mut files: impl Iterator<Item = PathBuf>) -> io::Result<()> {
    files.try_for_each(|f| std::fs::File::options().write(true).open(f)?.sync_all())
}

/// The same for the names in a folder, where that can be asked for.
pub(crate) fn sync_names(dir: &Path) {
    if cfg!(unix) {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
}

/// What one or more copies did. Paths are the destination files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopyReport {
    pub copied: Vec<PathBuf>,
    /// Files (or links) at the destination that differ from the source and were left as they
    /// are: the player's own versions.
    pub skipped_existing: Vec<PathBuf>,
    /// Files at the destination with the same bytes as the source: already there.
    pub already_there: Vec<PathBuf>,
}

impl CopyReport {
    pub fn extend(&mut self, mut other: CopyReport) {
        // The file of an earlier folder won, in the same run: nothing of the player's was kept there.
        other.skipped_existing.retain(|p| !self.copied.contains(p));
        self.copied.extend(other.copied);
        self.skipped_existing.extend(other.skipped_existing);
        self.already_there.extend(other.already_there);
    }
}

/// The entry of `dir` named `name` in any case (the game reads its files in any case): the exact
/// name first, else the first entry whose name matches ignoring ASCII case.
pub fn child_ci(dir: &Path, name: impl AsRef<OsStr>) -> Option<PathBuf> {
    let name = name.as_ref();
    let exact = dir.join(name);
    if exact.symlink_metadata().is_ok() {
        return Some(exact);
    }
    let want = name.to_string_lossy().to_ascii_lowercase();
    let mut hits: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase() == want)
        .map(|e| e.path())
        .collect();
    hits.sort();
    hits.into_iter().next()
}

/// The `Save` folder in `root`, or a link in its place, also one that leads nowhere: the copy of it
/// says so.
pub(crate) fn save_in(root: &Path) -> Option<PathBuf> {
    child_ci(root, "Save").filter(|s| s.is_dir() || s.is_symlink())
}

/// What a copy does with the links (and Windows junctions) in its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Links {
    /// What they lead to is copied, files and folders. One that leads nowhere is an error (the
    /// player's files may be behind it, on a drive that is not connected), and so is one that leads
    /// round in a circle.
    Follow,
    /// They are passed over. Only for a caller that names them.
    Leave,
}

/// Copies every file under `from` into `to` at the same relative path, making folders as needed.
/// A file that already exists at the destination (its name in any case) is left as it is and
/// listed in [`CopyReport::already_there`] when its bytes are the source's, else in
/// [`CopyReport::skipped_existing`]. What links in `from` lead to is copied too, see
/// [`Links::Follow`]. A link on the destination path below `base` (the folder the copy writes into,
/// such as the data folder) is never followed: it is left as it is and listed as skipped.
/// A missing `from` copies nothing.
pub fn copy_missing(from: &Path, to: &Path, base: &Path) -> io::Result<CopyReport> {
    copy_missing_while(from, to, base, Links::Follow, &mut || Ok(()))
}

/// [`copy_missing`] that can be stopped. What it copied before that stays.
pub(crate) fn copy_missing_while(
    from: &Path,
    to: &Path,
    base: &Path,
    links: Links,
    go_on: &mut GoOn<'_>,
) -> io::Result<CopyReport> {
    let mut walk = Walk { links, around: Vec::new(), report: CopyReport::default(), go_on };
    match links {
        Links::Leave if !std::fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) => return Ok(walk.report),
        Links::Leave => {}
        Links::Follow => {
            if let Some(dead) = dead_link(from, true) {
                return Err(dead);
            }
            // The same folder by another way has nothing to copy.
            if !from.is_dir() || canonical_lenient(from) == canonical_lenient(to) {
                return Ok(walk.report);
            }
        }
    }
    // Every folder from `base` down to `to` that exists must be a real folder.
    if let Ok(below) = to.strip_prefix(base) {
        let mut at = base.to_path_buf();
        for c in below.components() {
            at.push(c);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                    walk.report.skipped_existing.push(at);
                    return Ok(walk.report);
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    } else if std::fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink()) {
        walk.report.skipped_existing.push(to.to_path_buf());
        return Ok(walk.report);
    }
    walk.copy_dir(from, to)?;
    Ok(walk.report)
}

/// A [`copy_missing_while`] on its way.
struct Walk<'a, 'g> {
    links: Links,
    /// The real names of the folders that the present one was reached through.
    around: Vec<PathBuf>,
    report: CopyReport,
    go_on: &'a mut GoOn<'g>,
}

impl Walk<'_, '_> {
    fn copy_dir(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if self.links == Links::Follow {
            let (real, new) = (canonical_lenient(from), canonical_lenient(to));
            if real == new {
                return Ok(());
            }
            if new.starts_with(&real) || self.around.iter().any(|dir| dir.starts_with(&real)) {
                return Err(no_end(from, &real, &new, self.around.is_empty()));
            }
            self.around.push(real);
        }
        let mut items = std::fs::read_dir(from)
            .and_then(|items| items.collect::<io::Result<Vec<_>>>())
            .map_err(|e| in_file(from, e))?;
        items.sort_by_key(|e| e.file_name());
        for item in items {
            self.copy_item(&item.path(), &item.file_name(), to)?;
        }
        if self.links == Links::Follow {
            self.around.pop();
        }
        Ok(())
    }

    fn copy_item(&mut self, src: &Path, name: &OsStr, to: &Path) -> io::Result<()> {
        let meta = match self.links {
            Links::Follow => std::fs::metadata(src).map_err(|e| dead_link(src, false).unwrap_or_else(|| in_file(src, e)))?,
            Links::Leave => std::fs::symlink_metadata(src)?,
        };
        if meta.is_file() && has_mark(Path::new(name)) {
            // The launcher's own, nobody's save.
            return Ok(());
        }
        let dst = child_ci(to, name).unwrap_or_else(|| to.join(name));
        let there = std::fs::symlink_metadata(&dst).ok();
        if meta.is_dir() {
            if there.is_some_and(|m| m.file_type().is_symlink() || !m.is_dir()) {
                // A file or a link where the folder would go: the player's, left as it is.
                self.report.skipped_existing.push(dst);
                return Ok(());
            }
            self.copy_dir(src, &dst)?;
        } else if meta.is_file() {
            if let Some(m) = there {
                if m.is_file() && same_bytes(src, &dst, self.go_on)? {
                    self.report.already_there.push(dst);
                } else {
                    self.report.skipped_existing.push(dst);
                }
                return Ok(());
            }
            std::fs::create_dir_all(to)?;
            let copied = copy_new(src, to, name, &dst, self.go_on).map_err(|e| in_file(src, e))?;
            if copied {
                self.report.copied.push(dst);
            } else {
                self.report.skipped_existing.push(dst);
            }
        }
        Ok(())
    }
}

/// Why the folder `from`, by its real name `real`, is not copied to `new`: that has no end. `top`: it is
/// the whole folder of saves, and nobody is told to delete that, also when it is a link.
fn no_end(from: &Path, real: &Path, new: &Path, top: bool) -> io::Error {
    io::Error::other(if from.is_symlink() && !top {
        format!(
            "{} is a link to {}, and a copy of that would never end, because it leads back to \
             where it began. Delete the link (not what it leads to) and try again.",
            from.display(),
            real.display()
        )
    } else {
        format!("the new folder {} lies inside the old one, {}", new.display(), real.display())
    })
}

/// What to say when `at` is a link that leads nowhere, or where nobody can look. `top`: it is in the
/// place of a whole folder of saves, and nobody is told to delete that.
pub(crate) fn dead_link(at: &Path, top: bool) -> Option<io::Error> {
    let to = std::fs::read_link(at).ok()?;
    let e = std::fs::metadata(at).err()?;
    let (at, to) = (at.display(), to.display());
    let text = if e.kind() == io::ErrorKind::NotFound {
        let or = if top {
            "If it is gone for good, give the link another name and try again."
        } else {
            "If you do not need what the link led to, delete the link and try again."
        };
        format!(
            "{at} is a link to {to}, which is not there. If that is on a drive that is not connected, \
             connect it and try again. {or}"
        )
    } else {
        format!("{at} is a link to {to}, which cannot be opened: {e}")
    };
    Some(io::Error::new(e.kind(), text))
}

/// Both files hold the same bytes. It reads them piece by piece. An error, with the path, when one
/// cannot be read: that says nothing about its bytes. Also one when `go_on` says so.
pub(crate) fn same_bytes(a: &Path, b: &Path, go_on: &mut GoOn<'_>) -> io::Result<bool> {
    use std::io::Read;
    go_on()?;
    let open = |p: &Path| {
        let file = std::fs::File::open(p)?;
        let size = file.metadata()?.len();
        Ok((file, size))
    };
    let (file_a, size) = open(a).map_err(|e| in_file(a, e))?;
    let (file_b, other) = open(b).map_err(|e| in_file(b, e))?;
    if size != other {
        return Ok(false);
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        x.clear();
        y.clear();
        (&file_a)
            .take(PIECE)
            .read_to_end(&mut x)
            .map_err(|e| in_file(a, e))?;
        (&file_b)
            .take(PIECE)
            .read_to_end(&mut y)
            .map_err(|e| in_file(b, e))?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
        go_on()?;
    }
}

/// The error with the file that it is about.
pub(crate) fn in_file(p: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", p.display()))
}

/// Makes a temporary file in `dir` for the file `name`: always a new one, so nobody else writes to it
/// and nothing that was there is touched.
pub(crate) fn new_part(dir: &Path, name: &OsStr, end: &str) -> io::Result<(PathBuf, std::fs::File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let of = |_| {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        dir.join(format!(".{}.{}-{n}.{end}", name.to_string_lossy(), std::process::id()))
    };
    first_free(name, (0..).map(of))
}

/// Makes the first of the files `names` that is not there, for the file `name`.
pub(crate) fn first_free(
    name: &OsStr,
    names: impl Iterator<Item = PathBuf>,
) -> io::Result<(PathBuf, std::fs::File)> {
    if FAIL.with_borrow(|f| f.as_ref().is_some_and(|f| name == f.as_str())) {
        return Err(io::ErrorKind::StorageFull.into());
    }
    for part in names {
        match std::fs::File::create_new(&part) {
            Ok(f) => return Ok((part, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Copies `src` to `dst` (in the folder `to`) only if `dst` does not exist: the bytes go to a
/// temporary file of its own first (so a copy cut short never looks like a finished file), which
/// is then read back ([`check_copy`]) and published without replacing anything. Returns whether it
/// copied.
fn copy_new(
    src: &Path,
    to: &Path,
    name: &OsStr,
    dst: &Path,
    go_on: &mut GoOn<'_>,
) -> io::Result<bool> {
    let (part, mut file) = new_part(to, name, "copying")?;
    let want = FileId::read(src);
    let mut fill = || {
        use std::io::Read;
        let from = std::fs::File::open(src)?;
        go_on()?;
        while io::copy(&mut (&from).take(PIECE), &mut file)? > 0 {
            go_on()?;
        }
        file.sync_all()
    };
    let filled = fill();
    drop(file);
    if let Err(e) = filled.and_then(|()| check_copy(&part, &want?)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    publish(&part, dst)
}

/// Renames `part` to `dst` unless something is there. Returns whether it did.
fn rename_if_free(part: &Path, dst: &Path) -> io::Result<bool> {
    match rename_new(part, dst) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // The drive or the system knows no such rename: we look first. Only this program writes there now.
        Err(_) if dst.symlink_metadata().is_ok() => Ok(false),
        Err(_) => std::fs::rename(part, dst).map(|()| true),
    }
}

/// A rename that fails when `to` is there.
#[cfg(target_os = "linux")]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (from, to) = (path(from)?, path(to)?);
    let here = libc::AT_FDCWD;
    // SAFETY: both paths end with a zero byte.
    match unsafe {
        libc::syscall(libc::SYS_renameat2, here, from.as_ptr(), here, to.as_ptr(), libc::RENAME_NOREPLACE)
    } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let path = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    // SAFETY: both paths end with a zero. Without a flag it never replaces a file.
    match unsafe { MoveFileExW(path(from).as_ptr(), path(to).as_ptr(), 0) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn rename_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Gives the finished temporary file `part` the name `dst` without replacing a file that is
/// already there, then removes `part`. Returns whether `dst` is the copy now.
fn publish(part: &Path, dst: &Path) -> io::Result<bool> {
    publish_with(part, dst, |a, b| std::fs::hard_link(a, b))
}

/// [`publish`] with `link` in the place of [`std::fs::hard_link`].
fn publish_with(part: &Path, dst: &Path, link: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<bool> {
    let linked = link(part, dst);
    let r = match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // A file system without hard links. Never a copy into the final name: one that is cut short would
        // pass for the player's file.
        Err(_) => rename_if_free(part, dst),
    };
    let _ = std::fs::remove_file(part);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_that_cannot_read_a_file_leaves_no_part_of_it() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        put(&from, "Plan/a.pln", "plan a");
        put(&from, "Plan/b.pln", "plan b");
        crate::test_fs::unreadable(&from.join("Plan/b.pln"), || {
            assert!(copy_missing(&from, &to, d.path()).is_err());
            let names: Vec<_> = fs::read_dir(to.join("Plan")).unwrap().map(|e| e.unwrap().file_name()).collect();
            assert_eq!(names, ["a.pln"]);
            // The player's file there is kept, and that the two cannot be compared is said.
            put(&to, "Plan/b.pln", "mine");
            assert!(copy_missing(&from, &to, d.path()).is_err());
            assert_eq!(fs::read_to_string(to.join("Plan/b.pln")).unwrap(), "mine");
            fs::remove_file(to.join("Plan/b.pln")).unwrap();
        });
        copy_missing(&from, &to, d.path()).unwrap();
        assert_eq!(fs::read_to_string(to.join("Plan/b.pln")).unwrap(), "plan b");
    }

    #[test]
    fn a_file_that_is_written_whole_is_the_old_one_or_the_new_one() {
        use crate::test_fs::blocks;
        let start = || {
            let d = tempfile::tempdir().unwrap();
            put(d.path(), "setup.json", "old");
            d
        };
        for at in ["", "setup.json"] {
            for block in blocks(&start().path().join(at)) {
                let d = start();
                let file = d.path().join("setup.json");
                let Some(blocked) = block.set(&d.path().join(at)) else { return };
                let done = write_whole(&file, b"new");
                drop(blocked);
                let want = if done.is_ok() { "new" } else { "old" };
                assert_eq!(fs::read_to_string(&file).unwrap(), want, "{block:?} at {at:?}");
                write_whole(&file, b"newer").unwrap();
                assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1, "{block:?} at {at:?}");
            }
        }
    }

    /// What a player's own program left there, a link too, is not ours to write or to delete.
    #[test]
    fn a_file_with_a_name_like_ours_is_not_touched() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "user.ini", "old");
        put(d.path(), ".user.ini.writing", "a backup");
        write_whole(&d.path().join("user.ini"), b"new").unwrap();
        assert_eq!(fs::read_to_string(d.path().join("user.ini")).unwrap(), "new");
        assert_eq!(fs::read_to_string(d.path().join(".user.ini.writing")).unwrap(), "a backup");
        #[cfg(unix)]
        {
            let link = d.path().join(".keys.json.writing");
            put(d.path(), "letter.txt", "dear");
            std::os::unix::fs::symlink(d.path().join("letter.txt"), &link).unwrap();
            write_whole(&d.path().join("keys.json"), b"{}").unwrap();
            assert_eq!(fs::read_to_string(d.path().join("letter.txt")).unwrap(), "dear");
            assert!(link.is_symlink());
        }
        let e = fail_writes_of("user.ini", || write_whole(&d.path().join("user.ini"), b"newer")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read_to_string(d.path().join("user.ini")).unwrap(), "new");
    }

    #[test]
    fn a_rename_that_is_denied_is_tried_again_for_a_short_time() {
        let tries = |again, denied, kind: io::ErrorKind| {
            let mut n = 0;
            let done = patiently(again, || {
                n += 1;
                if n <= denied { Err(kind.into()) } else { Ok(()) }
            });
            (n, done.is_ok())
        };
        let denied = io::ErrorKind::PermissionDenied;
        assert_eq!(tries(true, 0, denied), (1, true));
        assert_eq!(tries(true, 3, denied), (4, true));
        assert_eq!(tries(true, 1000, denied), (AGAIN + 1, false), "it ends");
        assert_eq!(tries(true, 1000, io::ErrorKind::NotFound), (1, false), "another error");
        assert_eq!(tries(false, 3, denied), (1, false), "not on this system");
    }

    /// As a virus scanner does with a file that was written a moment before.
    #[cfg(windows)]
    #[test]
    fn a_file_that_another_program_has_open_for_a_moment_is_replaced() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("p.json");
        fs::write(&file, "old").unwrap();
        let blocked = crate::test_fs::Block::Open(1).set(&file).unwrap();
        assert!(fs::rename(&file, d.path().join("x")).is_err(), "it is in the way");
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(WAIT * 3);
                drop(blocked);
            });
            write_whole(&file, b"new").unwrap();
        });
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        // One that stays open: an error, and the old file is whole.
        let blocked = crate::test_fs::Block::Open(1).set(&file).unwrap();
        assert!(write_whole(&file, b"newer").is_err());
        drop(blocked);
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_drive_is_told_from_a_file_that_cannot_be_read() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a.u");
        std::fs::write(&src, "a mod").unwrap();
        let mut on = |_: Progress<'_>| true;
        let mut m = Meter::new(&mut on);
        // The device that says "no space left" to every write.
        assert!(m.copy(&src, Path::new("/dev/full")).is_err());
        m.look_at([d.path().join("none").as_path()].into_iter());
        assert!(m.full && m.unread.is_empty() && !m.stopped);
        let mut m = Meter::new(&mut on);
        let none = d.path().join("none");
        assert!(m.copy(&none, &d.path().join("b.u")).is_err());
        assert!(m.copy(d.path(), &d.path().join("b.u")).is_err(), "a folder opens but cannot be read");
        assert!(!m.full && m.unread == [none, d.path().to_path_buf()], "{:?}", m.unread);
    }

    #[test]
    fn a_large_file_can_be_stopped_in_the_middle() {
        let d = tempfile::tempdir().unwrap();
        let (src, dst) = (d.path().join("a.utx"), d.path().join("b.utx"));
        std::fs::write(&src, vec![7; 3 * PIECE as usize + 5]).unwrap();
        let mut heard = Vec::new();
        let mut stop = |p: Progress<'_>| {
            heard.push(p.bytes_done);
            p.bytes_done < 2 * PIECE
        };
        let mut m = Meter::new(&mut stop);
        assert!(m.copy(&src, &dst).is_err() && m.stopped && m.unread.is_empty());
        assert!(m.copy(&src, &dst).is_err(), "it stays stopped");
        assert_eq!(heard, [0, PIECE, 2 * PIECE]);
        let mut on = |_: Progress<'_>| true;
        Meter::new(&mut on).copy(&src, &dst).unwrap();
        assert!(same_bytes(&src, &dst, &mut || Ok(())).unwrap());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_a_difference() {
        let d = tempfile::tempdir().unwrap();
        let (good, bad) = (d.path().join("good"), d.path().join("bad"));
        for file in [&good, &bad] {
            std::fs::write(file, "same").unwrap();
        }
        crate::test_fs::unreadable(&bad, || {
            for (a, b) in [(&good, &bad), (&bad, &good)] {
                let e = same_bytes(a, b, &mut || Ok(())).unwrap_err();
                assert!(e.to_string().contains(&*bad.to_string_lossy()), "{e}");
            }
        });
        assert!(same_bytes(&good, &bad, &mut || Ok(())).unwrap());
    }

    /// A folder opens like a file with a bad block: the size is known, and reading ends with an error.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_error_is_not_a_difference() {
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join("bad");
        std::fs::create_dir(&bad).unwrap();
        let good = d.path().join("good");
        let size = std::fs::metadata(&bad).unwrap().len();
        std::fs::write(&good, vec![7; size as usize]).unwrap();
        for (a, b, which) in [
            (&good, &bad, &bad),
            (&bad, &good, &bad),
            (&d.path().join("none"), &good, &d.path().join("none")),
        ] {
            let e = same_bytes(a, b, &mut || Ok(())).unwrap_err();
            assert!(e.to_string().contains(&*which.to_string_lossy()), "{e}");
        }
    }

    #[test]
    fn the_free_space_is_that_of_the_drive_a_folder_will_be_on() {
        let d = tempfile::tempdir().unwrap();
        assert!(free_space(d.path()).unwrap() > 0);
        assert!(free_space(&d.path().join("not/yet/there")).unwrap() > 0);
    }

    use std::fs;

    fn put(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn copies_missing_files_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&from, "Plan/Map/Mission/a.pln", "plan");
        put(&to, "Profiles/user.ini", "mine");
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert_eq!(fs::read_to_string(to.join("Profiles/user.ini")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(to.join("Plan/Map/Mission/a.pln")).unwrap(), "plan");
        assert_eq!(r.copied, [to.join("Plan/Map/Mission/a.pln")]);
        assert_eq!(r.skipped_existing, [to.join("Profiles/user.ini")]);
    }

    #[test]
    fn an_existing_file_in_another_case_wins() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&to, "profiles/USER.ini", "mine");
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        // The same file; a disk that ignores case may name it as the source does.
        assert_eq!(r.skipped_existing.len(), 1, "{r:?}");
        let real = |p: &Path| p.canonicalize().unwrap();
        assert_eq!(real(&r.skipped_existing[0]), real(&to.join("profiles/USER.ini")));
        assert_eq!(fs::read_to_string(to.join("profiles/USER.ini")).unwrap(), "mine");
        assert!(r.copied.is_empty() && r.already_there.is_empty(), "{r:?}");
        let names: Vec<_> = fs::read_dir(&to).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["profiles"], "no second folder in another case");
    }

    #[test]
    fn a_missing_source_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = copy_missing(&dir.path().join("none"), &dir.path().join("to"), dir.path()).unwrap();
        assert_eq!(r, CopyReport::default());
        assert!(!dir.path().join("to").exists());
    }

    #[test]
    fn a_second_copy_copies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        copy_missing(&from, &to, dir.path()).unwrap();
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert!(r.copied.is_empty() && r.skipped_existing.is_empty());
        assert_eq!(r.already_there, [to.join("Profiles/user.ini")]);
    }

    #[test]
    fn an_old_temporary_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        put(&from, "Profiles/user.ini", "theirs");
        put(&to, "Profiles/.user.ini.copying", "someone else's");
        let r = copy_missing(&from, &to, dir.path()).unwrap();
        assert_eq!(r.copied, [to.join("Profiles/user.ini")]);
        assert_eq!(fs::read_to_string(to.join("Profiles/.user.ini.copying")).unwrap(), "someone else's");
        let left: Vec<_> = fs::read_dir(to.join("Profiles")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "no temporary file of ours is left: {left:?}");
    }

    #[test]
    fn a_new_file_is_written_whole_whoever_else_writes_it() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("user.ini");
        let names = || {
            let mut names: Vec<_> = fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        // The device is full half-way.
        let full = |f: &mut std::fs::File| f.write_all(b"R=").and(Err(io::ErrorKind::StorageFull.into()));
        assert!(write_new_with(&file, full).is_err());
        assert!(names().is_empty(), "{:?}", names());
        // Another run is at the same file, and is done first.
        let wrote = write_new_with(&file, |f| {
            f.write_all(b"R=")?;
            assert!(write_new_whole(&file, b"theirs").unwrap());
            f.write_all(b"Reload")
        });
        assert!(!wrote.unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
        assert_eq!(names(), ["user.ini"]);
        // What has the name that such a file once had stays.
        fs::remove_file(&file).unwrap();
        let stray = d.path().join(".user.ini.writing");
        fs::write(&stray, "stray").unwrap();
        assert!(write_new_whole(&file, b"R=Reload").unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "R=Reload");
        assert_eq!(fs::read_to_string(&stray).unwrap(), "stray");
    }

    #[test]
    fn publishing_never_replaces_a_file_that_appeared() {
        let dir = tempfile::tempdir().unwrap();
        let (part, dst) = (dir.path().join(".a.copying"), dir.path().join("a"));
        fs::write(&part, "ours").unwrap();
        fs::write(&dst, "theirs, made after the check").unwrap();
        assert!(!publish(&part, &dst).unwrap());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "theirs, made after the check");
        assert!(!part.exists());
        fs::write(&part, "ours").unwrap();
        fs::remove_file(&dst).unwrap();
        assert!(publish(&part, &dst).unwrap());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "ours");
        assert!(!part.exists());
    }

    #[test]
    fn a_copy_that_differs_from_its_source_is_an_error() {
        use crate::setup::check::tests::package;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, package(1, 5, 412, 300)).unwrap();
        let want = FileId::read(&a).unwrap();
        assert_eq!((want.size, want.guid.as_deref()), (300, Some("01".repeat(16).as_str())));
        assert!(check_copy(&a, &want).is_ok());
        for wrong in [package(2, 5, 412, 300), package(1, 5, 412, 299), Vec::new()] {
            fs::write(&b, wrong).unwrap();
            assert!(check_copy(&b, &want).is_err());
        }
        assert!(check_copy(&dir.path().join("none"), &want).is_err());
    }

    #[test]
    fn a_linked_destination_is_not_followed() {
        use crate::test_fs::link_dir;
        let dir = tempfile::tempdir().unwrap();
        let (from, data, elsewhere) = (dir.path().join("from"), dir.path().join("data"), dir.path().join("elsewhere"));
        put(&from, "Profiles/user.ini", "theirs");
        fs::create_dir_all(data.join("overlay")).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        // The overlay's Save is a link to another folder (a game folder, say).
        link_dir(&elsewhere, &data.join("overlay/Save"));
        let r = copy_missing(&from, &data.join("overlay/Save"), &data).unwrap();
        assert!(r.copied.is_empty());
        assert_eq!(r.skipped_existing, [data.join("overlay/Save")]);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written through the link");
        // A link deeper down is left as it is too.
        fs::remove_dir_all(data.join("overlay/Save")).unwrap();
        fs::create_dir_all(data.join("overlay/Save")).unwrap();
        link_dir(&elsewhere, &data.join("overlay/Save/Profiles"));
        let r = copy_missing(&from, &data.join("overlay/Save"), &data).unwrap();
        assert_eq!(r.skipped_existing, [data.join("overlay/Save/Profiles")]);
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.toml");
        let mode = || fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        for want in [0o600, 0o664] {
            fs::write(&file, "old").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(want)).unwrap();
            write_whole(&file, b"new").unwrap();
            assert_eq!(format!("{:o}", mode()), format!("{want:o}"));
            assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        }
    }

    /// As on exFAT. A copy into the final name could be cut short there, and the next try would take the half
    /// file for the player's.
    #[test]
    fn without_hard_links_the_finished_file_gets_its_name_in_one_step() {
        let dir = tempfile::tempdir().unwrap();
        let (part, dst) = (dir.path().join(".a.copying"), dir.path().join("a"));
        let no_links = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        fs::write(&part, "ours").unwrap();
        #[cfg(unix)]
        let id = |p: &Path| std::os::unix::fs::MetadataExt::ino(&fs::metadata(p).unwrap());
        #[cfg(unix)]
        let was = id(&part);
        assert!(publish_with(&part, &dst, no_links).unwrap());
        #[cfg(unix)]
        assert_eq!(id(&dst), was, "the very file, not a copy of it");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "ours");
        assert!(!part.exists());
        fs::write(&part, "newer").unwrap();
        for by_name in [false, true] {
            let done = if by_name { publish_with(&part, &dst, no_links) } else { rename_if_free(&part, &dst) };
            assert!(!done.unwrap(), "an existing file is never replaced");
            assert_eq!(fs::read_to_string(&dst).unwrap(), "ours");
        }
        assert!(!part.exists());
        assert!(publish_with(&part, &dir.path().join("b"), no_links).is_err(), "nothing to give a name");
        fs::write(&part, "b").unwrap();
        assert!(rename_if_free(&part, &dir.path().join("b")).unwrap());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
