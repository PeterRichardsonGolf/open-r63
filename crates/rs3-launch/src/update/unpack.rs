//! Unpacks a release into an empty folder: a `.tar.gz` or a `.zip` as `tools/release/package.sh` writes
//! them, and nothing else that such a file can hold. Every name is checked before its file is made.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::Crc;
use flate2::read::{DeflateDecoder, GzDecoder};

use super::{Failure, Stop, blocked, file_trouble, kept, stopped};

/// The most files and folders, and the most bytes of all files.
const MOST_FILES: usize = 1000;
const MOST_BYTES: u64 = 1536 * 1024 * 1024;

/// An unpacked file: its place in the program folder, with `/`, and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub size: u64,
}

/// Unpacks what is in the folder `top` of the archive into the new folder `into`.
pub fn unpack(archive: &Path, top: &str, into: &Path, stop: &Stop) -> Result<Vec<File>, Failure> {
    unpack_with(archive, top, into, stop, (MOST_FILES, MOST_BYTES))
}

fn unpack_with(
    archive: &Path,
    top: &str,
    into: &Path,
    stop: &Stop,
    (most_files, most_bytes): (usize, u64),
) -> Result<Vec<File>, Failure> {
    let trouble = |e| Failure::Kept(file_trouble("The download", &e));
    let mut file = fs::File::open(archive).map_err(trouble)?;
    fs::create_dir(into)
        .map_err(|e| Failure::Kept(file_trouble("The folder for the new files", &e)))?;
    let mut out = Out {
        into,
        names: Names::new(top),
        left: most_bytes,
        most_files,
        files: Vec::new(),
        stop,
    };
    let mut start = [0; 2];
    file.read_exact(&mut start).map_err(trouble)?;
    file.rewind().map_err(trouble)?;
    match &start {
        [0x1f, 0x8b] => tar(GzDecoder::new(io::BufReader::new(file)), &mut out)?,
        b"PK" => zip(file, &mut out)?,
        _ => return Err(kept("The download is no archive.")),
    }
    Ok(out.files)
}

/// Whether all of the files are in `folder` with their size.
pub fn all_there(folder: &Path, files: &[File]) -> Result<(), Failure> {
    for f in files {
        let size = fs::metadata(folder.join(&f.name))
            .ok()
            .filter(|m| m.is_file());
        if size.map(|m| m.len()) != Some(f.size) {
            return Err(Failure::Kept(gone(&f.name)));
        }
    }
    Ok(())
}

/// A new file is not there any more, or is another one.
fn gone(name: &str) -> String {
    if cfg!(windows) {
        blocked(name, "took away")
    } else {
        format!("{name}, a file of Open-R63, disappeared.")
    }
}

/// A name of an archive's file as its parts, when it can only mean a place inside the folder, on every
/// system.
pub(super) fn parts(name: &str) -> Option<Vec<&str>> {
    const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    let good = |part: &&str| {
        let base = part.split('.').next().unwrap_or_default().trim_end();
        let base = base.to_ascii_lowercase();
        let numbered = ["com", "lpt"].iter().any(|d| {
            let number = base.strip_prefix(d);
            number.is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        });
        !part.is_empty()
            // Also "." and "..". Windows leaves out these ends.
            && !part.ends_with(['.', ' '])
            && !DEVICES.contains(&&*base)
            && !numbered
            && part.bytes().all(|b| (b' '..0x7f).contains(&b) && !br#"\:*?"<>|"#.contains(&b))
    };
    let parts: Vec<&str> = name.split('/').collect();
    (name.len() <= 200 && parts.iter().all(good)).then_some(parts)
}

/// The names in an archive so far.
struct Names<'a> {
    top: &'a str,
    /// In small letters: as it was written, and whether it is a file.
    seen: HashMap<String, (String, bool)>,
}

impl<'a> Names<'a> {
    fn new(top: &'a str) -> Self {
        let seen = HashMap::new();
        Self { top, seen }
    }

    /// The name below the top folder; `None` for that folder itself.
    fn take(&mut self, name: &str, is_file: bool) -> Result<Option<String>, Failure> {
        let bad = |why: &str| kept(format!("The download has a file that {why}: {name:?}."));
        let plain = if is_file {
            name
        } else {
            name.strip_suffix('/').unwrap_or(name)
        };
        let parts = parts(plain).ok_or_else(|| bad("must not be in it"))?;
        if parts[0] != self.top || (is_file && parts.len() == 1) {
            return Err(bad("is outside its folder"));
        }
        let below = &parts[1..];
        for n in 1..=below.len() {
            let path = below[..n].join("/");
            let file = is_file && n == below.len();
            let old = self
                .seen
                .insert(path.to_ascii_lowercase(), (path.clone(), file));
            match old {
                None => {}
                Some((old, was_file)) if old == path && !was_file && !file => {}
                Some(_) => return Err(bad("is in it twice")),
            }
        }
        Ok((!below.is_empty()).then(|| below.join("/")))
    }
}

/// Where the files go.
struct Out<'a> {
    into: &'a Path,
    names: Names<'a>,
    /// The bytes that may still come.
    left: u64,
    most_files: usize,
    files: Vec<File>,
    stop: &'a Stop,
}

impl Out<'_> {
    fn dir(&mut self, name: &str) -> Result<(), Failure> {
        let name = self.names.take(name, false)?;
        self.count()?;
        let dir = self.into.join(name.unwrap_or_default());
        fs::create_dir_all(dir).map_err(|e| Failure::Kept(file_trouble("A new folder", &e)))
    }

    fn count(&self) -> Result<(), Failure> {
        if self.names.seen.len() > self.most_files {
            return Err(kept("The download has too many files."));
        }
        Ok(())
    }

    /// Writes a file of `size` bytes, no more and no less.
    fn file(
        &mut self,
        name: &str,
        size: u64,
        runs: bool,
        from: &mut dyn Read,
        crc: Option<u32>,
    ) -> Result<(), Failure> {
        let name = self.names.take(name, true)?;
        let name = name.expect("a file has a name below the top folder");
        self.count()?;
        self.left = self
            .left
            .checked_sub(size)
            .ok_or_else(|| kept("The download is too large when it is unpacked."))?;
        let trouble = |e: io::Error| Failure::Kept(file_trouble(&name, &e));
        let to = self.into.join(&name);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(trouble)?;
        }
        let mut options = fs::File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if runs { 0o755 } else { 0o644 });
        }
        #[cfg(not(unix))]
        let _ = runs;
        let mut file = options.open(&to).map_err(trouble)?;
        let mut sum = Crc::new();
        let mut done = 0;
        let mut bytes = vec![0; 64 * 1024];
        loop {
            stopped(self.stop)?;
            let n = match from.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(damaged()),
            };
            done += n as u64;
            if done > size {
                return Err(damaged());
            }
            sum.update(&bytes[..n]);
            file.write_all(&bytes[..n]).map_err(trouble)?;
        }
        if done != size || crc.is_some_and(|c| c != sum.sum()) {
            return Err(damaged());
        }
        // It is on the drive before the files are swapped.
        file.sync_all().map_err(trouble)?;
        self.files.push(File { name, size });
        Ok(())
    }
}

fn damaged() -> Failure {
    kept("The download is damaged.")
}

/// Something that no release has: a link, a device, a file in several parts...
fn strange(name: &str) -> Failure {
    kept(format!(
        "The download has something in it that is no plain file: {name:?}."
    ))
}

/// More than any tar has after its end.
const REST: u64 = 1 << 20;

fn tar(mut from: impl Read, out: &mut Out<'_>) -> Result<(), Failure> {
    loop {
        let mut head = [0; 512];
        from.read_exact(&mut head).map_err(|_| damaged())?;
        // The end. The checksum of the whole comes after some more zeros.
        if head == [0; 512] {
            let rest = io::copy(&mut from.by_ref().take(REST), &mut io::sink());
            return match rest {
                Ok(n) if n < REST => Ok(()),
                _ => Err(damaged()),
            };
        }
        let sum: u32 = head
            .iter()
            .enumerate()
            // The checksum counts itself as spaces.
            .map(|(i, b)| u32::from(if (148..156).contains(&i) { b' ' } else { *b }))
            .sum();
        if octal(&head[148..156]) != Some(sum.into()) || &head[257..262] != b"ustar" {
            return Err(damaged());
        }
        let name = text(&head[..100])?;
        // POSIX archives keep the start of a long name here; others have times in the same place.
        if head[257..263] == *b"ustar\0" && head[345] != 0 {
            return Err(strange(&name));
        }
        let mode = octal(&head[100..108]).ok_or_else(damaged)?;
        let size = octal(&head[124..136]).ok_or_else(damaged)?;
        match head[156] {
            b'0' | 0 => {
                let mut body = from.by_ref().take(size);
                out.file(&name, size, mode & 0o111 != 0, &mut body, None)?;
                let rest = size.next_multiple_of(512) - size;
                let skipped = io::copy(&mut from.by_ref().take(rest), &mut io::sink());
                if skipped.ok() != Some(rest) {
                    return Err(damaged());
                }
            }
            b'5' if size == 0 => out.dir(&name)?,
            _ => return Err(strange(&name)),
        }
    }
}

/// A field of a tar header up to its zero.
fn text(field: &[u8]) -> Result<String, Failure> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    let text = std::str::from_utf8(&field[..end]);
    text.map(str::to_string).map_err(|_| damaged())
}

fn octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    u64::from_str_radix(text.trim_matches([' ', '\0']), 8).ok()
}

fn zip(mut from: fs::File, out: &mut Out<'_>) -> Result<(), Failure> {
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let bad = |_: io::Error| damaged();

    // The end of the archive, which has no comment.
    let size = from.metadata().map_err(bad)?.len();
    let end_at = size.checked_sub(22).ok_or_else(damaged)?;
    let mut end = [0; 22];
    from.seek(SeekFrom::Start(end_at)).map_err(bad)?;
    from.read_exact(&mut end).map_err(bad)?;
    let (count, dir_size, dir_at) = (u16_at(&end, 10), u32_at(&end, 12), u32_at(&end, 16));
    if end[..4] != *b"PK\x05\x06"
        || end[4..8] != [0; 4]
        || u16_at(&end, 8) != count
        || u16_at(&end, 20) != 0
        || u64::from(dir_at) + u64::from(dir_size) != end_at
    {
        return Err(damaged());
    }
    let mut dir = vec![0; dir_size as usize];
    from.seek(SeekFrom::Start(dir_at.into())).map_err(bad)?;
    from.read_exact(&mut dir).map_err(bad)?;

    let mut rest = &dir[..];
    for _ in 0..count {
        let head = rest.get(..46).filter(|h| h[..4] == *b"PK\x01\x02");
        let head = head.ok_or_else(damaged)?;
        let lengths = [28, 30, 32].map(|i| usize::from(u16_at(head, i)));
        let name = rest.get(46..46 + lengths[0]).ok_or_else(damaged)?;
        rest = rest
            .get(46 + lengths.iter().sum::<usize>()..)
            .ok_or_else(damaged)?;
        let name = std::str::from_utf8(name).map_err(|_| damaged())?;
        let (flags, method, crc) = (u16_at(head, 8), u16_at(head, 10), u32_at(head, 16));
        let (packed, size, at) = (u32_at(head, 20), u32_at(head, 24), u32_at(head, 42));
        let mode = u32_at(head, 38) >> 16;
        let is_dir = name.ends_with('/');
        let kind = mode & 0o170_000;
        // Encrypted, on another disk, or a link or device.
        if flags & 1 != 0
            || u16_at(head, 34) != 0
            || !(kind == 0 || kind == if is_dir { 0o040_000 } else { 0o100_000 })
        {
            return Err(strange(name));
        }
        if is_dir {
            if size != 0 {
                return Err(strange(name));
            }
            out.dir(name)?;
            continue;
        }

        let mut local = [0; 30];
        from.seek(SeekFrom::Start(at.into())).map_err(bad)?;
        from.read_exact(&mut local).map_err(bad)?;
        let mut own = vec![0; u16_at(&local, 26).into()];
        from.read_exact(&mut own).map_err(bad)?;
        let begin = u64::from(at) + 30 + own.len() as u64 + u64::from(u16_at(&local, 28));
        if local[..4] != *b"PK\x03\x04"
            || own != name.as_bytes()
            || begin + u64::from(packed) > dir_at.into()
        {
            return Err(damaged());
        }
        from.seek(SeekFrom::Start(begin)).map_err(bad)?;
        let body = (&from).take(packed.into());
        let runs = mode & 0o111 != 0;
        match method {
            0 => out.file(name, size.into(), runs, &mut { body }, Some(crc))?,
            8 => out.file(
                name,
                size.into(),
                runs,
                &mut DeflateDecoder::new(body),
                Some(crc),
            )?,
            _ => return Err(strange(name)),
        }
    }
    if rest.is_empty() {
        Ok(())
    } else {
        Err(damaged())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::made_up_release::{Entry, tar_of, zip_of};

    const TOP: &str = "open-r63-v1.0.0-any";

    /// A made-up file.
    fn file(name: &str) -> Entry<'_> {
        Entry(name, b'0', 0o100_644, b"what is in it")
    }

    type Unpacked = (Result<Vec<File>, Failure>, tempfile::TempDir);

    fn unpacked_with(archive: &[u8], most: (usize, u64)) -> Unpacked {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), archive).unwrap();
        let into = d.path().join("into");
        let go = Stop::default();
        (unpack_with(&d.path().join("a"), TOP, &into, &go, most), d)
    }

    fn unpacked(archive: &[u8]) -> Unpacked {
        unpacked_with(archive, (MOST_FILES, MOST_BYTES))
    }

    fn why(u: Unpacked) -> String {
        match u.0 {
            Err(Failure::Kept(why)) => why,
            r => panic!("{r:?}"),
        }
    }

    fn both(entries: &[Entry<'_>]) -> [Vec<u8>; 2] {
        [tar_of(entries), zip_of(entries)]
    }

    #[test]
    fn both_kinds_are_unpacked_below_their_folder() {
        for archive in both(&[
            Entry("open-r63-v1.0.0-any/", b'5', 0o040_755, b""),
            Entry("open-r63-v1.0.0-any/rs3", b'0', 0o100_755, &[7; 70_000]),
            Entry("open-r63-v1.0.0-any/mods/", b'5', 0o040_755, b""),
            file("open-r63-v1.0.0-any/mods/A.u"),
            Entry("open-r63-v1.0.0-any/empty.txt", b'0', 0o100_644, b""),
        ]) {
            let (files, d) = unpacked(&archive);
            let files = files.unwrap();
            let names: Vec<_> = files.iter().map(|f| (&*f.name, f.size)).collect();
            assert_eq!(names, [("rs3", 70_000), ("mods/A.u", 13), ("empty.txt", 0)]);
            let into = d.path().join("into");
            assert_eq!(fs::read(into.join("rs3")).unwrap(), [7; 70_000]);
            assert_eq!(fs::read(into.join("mods/A.u")).unwrap(), b"what is in it");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let runs =
                    |n: &str| into.join(n).metadata().unwrap().permissions().mode() & 0o100 != 0;
                assert!(runs("rs3") && !runs("mods/A.u"));
            }
            all_there(&into, &files).unwrap();
            fs::write(into.join("mods/A.u"), "short").unwrap();
            assert!(all_there(&into, &files).is_err());
            fs::remove_file(into.join("mods/A.u")).unwrap();
            assert!(all_there(&into, &files).is_err());
        }
    }

    #[test]
    fn a_name_that_leads_elsewhere_is_refused() {
        for name in [
            "/etc/passwd",
            "../x",
            "other/x",
            "x",
            "open-r63-v1.0.0-any",
            "open-r63-v1.0.0-any/../x",
            "open-r63-v1.0.0-any/mods/../../x",
            "open-r63-v1.0.0-any/./x",
            "open-r63-v1.0.0-any//x",
            "open-r63-v1.0.0-any/C:/x",
            "open-r63-v1.0.0-any/C:x",
            "C:/x",
            "open-r63-v1.0.0-any\\x",
            "open-r63-v1.0.0-any/..\\..\\x",
            "open-r63-v1.0.0-any/rs3:stream",
            "open-r63-v1.0.0-any/x.",
            "open-r63-v1.0.0-any/x ",
            "open-r63-v1.0.0-any/NUL",
            "open-r63-v1.0.0-any/com1.txt",
            "open-r63-v1.0.0-any/a\nb",
            "open-r63-v1.0.0-any/\u{e9}",
        ] {
            for (kind, archive) in ["tar", "zip"].iter().zip(both(&[file(name)])) {
                let u = unpacked(&archive);
                let into = u.1.path().join("into");
                assert_eq!(into.read_dir().unwrap().count(), 0, "{kind}: {name}");
                assert_eq!(u.1.path().read_dir().unwrap().count(), 2, "{kind}: {name}");
                let said = why(u);
                assert!(said.contains("a file that"), "{kind}: {name}: {said}");
            }
        }
    }

    #[test]
    fn one_file_in_two_ways_is_refused() {
        for two in [
            ["open-r63-v1.0.0-any/a", "open-r63-v1.0.0-any/a"],
            ["open-r63-v1.0.0-any/rs3", "open-r63-v1.0.0-any/RS3"],
            ["open-r63-v1.0.0-any/mods/a", "open-r63-v1.0.0-any/Mods/b"],
            ["open-r63-v1.0.0-any/mods", "open-r63-v1.0.0-any/mods/b"],
            ["open-r63-v1.0.0-any/mods/b", "open-r63-v1.0.0-any/mods"],
        ] {
            for archive in both(&two.map(file)) {
                assert!(why(unpacked(&archive)).contains("twice"), "{two:?}");
            }
        }
    }

    #[test]
    fn links_and_devices_are_refused() {
        // In a tar: a hard link, a symbolic one, a device, a pipe, a long name, and one with more fields.
        for kind in *b"123467LKxg" {
            let entry = Entry("open-r63-v1.0.0-any/x", kind, 0o100_644, b"");
            assert!(why(unpacked(&tar_of(&[entry]))).contains("no plain file"));
        }
        for mode in [0o120_777, 0o060_644, 0o010_644, 0o040_755] {
            let entry = Entry("open-r63-v1.0.0-any/x", b'0', mode, b"/etc");
            assert!(why(unpacked(&zip_of(&[entry]))).contains("no plain file"));
        }
    }

    #[test]
    fn there_are_limits() {
        let files = [
            file("open-r63-v1.0.0-any/a"),
            file("open-r63-v1.0.0-any/b"),
            file("open-r63-v1.0.0-any/c"),
        ];
        for archive in both(&files) {
            assert_eq!(unpacked_with(&archive, (3, 39)).0.unwrap().len(), 3);
            assert!(why(unpacked_with(&archive, (2, 39))).contains("too many"));
            assert!(why(unpacked_with(&archive, (3, 38))).contains("too large"));
        }
    }

    #[test]
    fn a_damaged_archive_is_refused() {
        let [tar, zip] = both(&[file("open-r63-v1.0.0-any/a")]);
        for n in [3, tar.len() / 2, tar.len() - 9] {
            assert!(unpacked(&tar[..n]).0.is_err(), "tar cut at {n}");
        }
        for n in [3, 40, zip.len() - 1] {
            assert!(unpacked(&zip[..n]).0.is_err(), "zip cut at {n}");
        }
        // Each byte of the zip that means something here; its version fields and times do not.
        for i in 0..zip.len() {
            let mut bad = zip.clone();
            bad[i] ^= 0x15;
            let (result, d) = unpacked(&bad);
            if let Ok(files) = result {
                assert_eq!(files.len(), 1, "byte {i}");
                let there = fs::read(d.path().join("into").join(&files[0].name)).unwrap();
                assert_eq!(there, b"what is in it", "byte {i}");
            }
        }
        assert!(why(unpacked(b"no archive at all")).contains("no archive"));
        let stop = Stop::default();
        assert!(stop.ask());
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a"), &tar).unwrap();
        let stopped = unpack(&d.path().join("a"), TOP, &d.path().join("into"), &stop);
        assert_eq!(stopped, Err(Failure::Stopped));
    }

    /// The names that `package.sh` gives to a release.
    #[test]
    fn the_names_of_a_release_are_good_ones() {
        for name in [
            "LICENSE-fonts.txt",
            "70-rs3-steam-controller.rules",
            "mods/SmartTarget.int",
        ] {
            assert!(parts(name).is_some(), "{name}");
        }
        assert!(parts(&"x".repeat(201)).is_none());
    }
}
