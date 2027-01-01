//! A zip file, as small as a bug report needs it: files with fixed names, deflated, in memory.

use std::io::Write as _;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};

/// UTF-8 names.
const FLAGS: u16 = 0x0800;
const DEFLATED: u16 = 8;
const VERSION: u16 = 20;

/// The bytes of a zip with these files. Every file has the same time: `date` is year, month, day
/// and `time` hour, minute, second.
pub fn pack(
    files: &[(&str, &[u8])],
    date: (u16, u16, u16),
    time: (u16, u16, u16),
) -> std::io::Result<Vec<u8>> {
    let day = (date.0.clamp(1980, 2107) - 1980) << 9 | date.1 << 5 | date.2;
    let clock = time.0 << 11 | time.1 << 5 | (time.2 / 2);
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let mut crc = Crc::new();
        crc.update(bytes);
        let mut packer = DeflateEncoder::new(Vec::new(), Compression::best());
        packer.write_all(bytes)?;
        let packed = packer.finish()?;
        // The part that stands before the file and in the list at the end.
        let mut head = Vec::new();
        for v in [VERSION, FLAGS, DEFLATED, clock, day] {
            head.extend(v.to_le_bytes());
        }
        for v in [crc.sum(), size(&packed)?, size(bytes)?] {
            head.extend(v.to_le_bytes());
        }
        head.extend(count(name.len())?.to_le_bytes());
        head.extend([0, 0]);

        let at = size(&out)?;
        list.extend(b"PK\x01\x02");
        list.extend(VERSION.to_le_bytes());
        list.extend(&head);
        // No comment, the first disk, no attributes.
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());

        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(packed);
    }
    let (at, long, n) = (size(&out)?, size(&list)?, count(files.len())?);
    out.extend(list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(long.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    Ok(out)
}

fn size(bytes: &[u8]) -> std::io::Result<u32> {
    u32::try_from(bytes.len()).map_err(std::io::Error::other)
}

fn count(n: usize) -> std::io::Result<u16> {
    u16::try_from(n).map_err(std::io::Error::other)
}

/// The files of a zip that [`pack`] made, checked against its list and its sums.
#[cfg(test)]
pub(crate) fn unpack(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read as _;
    let u16_at = |at: usize| u16::from_le_bytes([zip[at], zip[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap());
    let end = zip.len() - 22;
    assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
    let mut at = u32_at(end + 16) as usize;
    let mut out = Vec::new();
    for _ in 0..u16_at(end + 10) {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        let (crc, packed) = (u32_at(at + 16), u32_at(at + 20) as usize);
        let (long, name) = (u32_at(at + 24) as usize, u16_at(at + 28));
        let file = u32_at(at + 42) as usize;
        let named = &zip[at + 46..at + 46 + name];
        assert_eq!(&zip[file..file + 4], b"PK\x03\x04");
        assert_eq!(zip[file + 4..file + 30], zip[at + 6..at + 32]);
        assert_eq!(&zip[file + 30..file + 30 + name], named);
        let data = &zip[file + 30 + name..file + 30 + name + packed];
        let mut bytes = Vec::new();
        flate2::read::DeflateDecoder::new(data)
            .read_to_end(&mut bytes)
            .unwrap();
        let mut sum = Crc::new();
        sum.update(&bytes);
        assert_eq!((sum.sum(), bytes.len()), (crc, long));
        out.push((String::from_utf8(named.to_vec()).unwrap(), bytes));
        at += 46 + name;
    }
    assert_eq!(at, end);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zip_gives_back_its_files() {
        let long = "the same line\n".repeat(5000);
        let files: [(&str, &[u8]); 3] = [
            ("report.txt", b"one"),
            ("session/empty", b""),
            ("session/long.txt", long.as_bytes()),
        ];
        let zip = pack(&files, (2026, 12, 31), (6, 20, 27)).unwrap();
        assert!(zip.len() < 1500, "{}", zip.len());
        let back = unpack(&zip);
        let back: Vec<(&str, &[u8])> = back.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        assert_eq!(back, files);
        assert!(unpack(&pack(&[], (2026, 12, 31), (0, 0, 0)).unwrap()).is_empty());
    }

    /// Other programs read it too.
    #[test]
    fn the_unzip_program_takes_it() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("x.zip");
        let zip = pack(&[("a/b.txt", b"text")], (2026, 12, 31), (6, 20, 27)).unwrap();
        std::fs::write(&file, zip).unwrap();
        let test = std::process::Command::new("python3")
            .args(["-I", "-c"])
            .arg("import sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; i=z.infolist()[0]; print(i.filename, i.date_time, z.read(i).decode())")
            .arg(&file)
            .output();
        // Not every computer has Python.
        let Ok(out) = test else { return };
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(said.trim(), "a/b.txt (2026, 12, 31, 6, 20, 26) text");
    }
}
