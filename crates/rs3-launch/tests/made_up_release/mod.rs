//! Made-up archives and a made-up server for them, for the tests of the update inside the crate and outside.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use flate2::Compression;
use flate2::Crc;
use flate2::write::GzEncoder;

/// A made-up entry: its name, what kind it is in a tar and in a zip, and what is in it.
pub struct Entry<'a>(pub &'a str, pub u8, pub u32, pub &'a [u8]);

/// A `.tar.gz` of them.
pub fn tar_of(entries: &[Entry<'_>]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::fast());
    for Entry(name, kind, mode, bytes) in entries {
        let mut h = [0; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(format!("{:07o}\0", mode & 0o777).as_bytes());
        h[124..136].copy_from_slice(format!("{:011o}\0", bytes.len()).as_bytes());
        h[156] = *kind;
        h[257..265].copy_from_slice(b"ustar  \0");
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.write_all(&h).unwrap();
        out.write_all(bytes).unwrap();
        out.write_all(&vec![0; bytes.len().next_multiple_of(512) - bytes.len()])
            .unwrap();
    }
    out.write_all(&[0; 1024]).unwrap();
    out.finish().unwrap()
}

/// A `.zip` of them, stored and not packed.
pub fn zip_of(entries: &[Entry<'_>]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for Entry(name, _, mode, bytes) in entries {
        let mut crc = Crc::new();
        crc.update(bytes);
        let at = out.len() as u32;
        let mut middle = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        middle.extend(crc.sum().to_le_bytes());
        middle.extend((bytes.len() as u32).to_le_bytes());
        middle.extend((bytes.len() as u32).to_le_bytes());
        middle.extend((name.len() as u16).to_le_bytes());
        middle.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&middle);
        out.extend(name.as_bytes());
        out.extend(*bytes);
        dir.extend(b"PK\x01\x02\x14\x03");
        dir.extend(&middle);
        dir.extend([0; 6]);
        dir.extend((mode << 16).to_le_bytes());
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// What a made-up server answers for a path.
#[derive(Clone)]
#[allow(dead_code)] // Not every test needs each.
pub enum Says {
    File(Vec<u8>),
    /// With a length of its own in the header.
    Cut(Vec<u8>, usize),
    GoTo(String),
    Status(u16),
    /// Some bytes, and then nothing.
    Hangs(Vec<u8>),
}

/// Serves until the test ends. Returns its port.
pub fn serve(files: HashMap<String, Says>) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let files = Arc::new(files);
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let files = files.clone();
            std::thread::spawn(move || {
                let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let path = first.split(' ').nth(1).unwrap();
                let head = |status: u16, more: &str| {
                    format!("HTTP/1.1 {status} X\r\nConnection: close\r\n{more}\r\n")
                };
                let length = |n: usize| head(200, &format!("Content-Length: {n}\r\n"));
                let (head, body, hangs) = match files.get(path) {
                    None => (head(404, ""), Vec::new(), false),
                    Some(Says::File(b)) => (length(b.len()), b.clone(), false),
                    Some(Says::Cut(b, n)) => (length(*n), b.clone(), false),
                    Some(Says::Status(n)) => (head(*n, ""), Vec::new(), false),
                    Some(Says::GoTo(to)) => {
                        (head(302, &format!("Location: {to}\r\n")), Vec::new(), false)
                    }
                    Some(Says::Hangs(b)) => (length(b.len() + 9), b.clone(), true),
                };
                let _ = s
                    .write_all(head.as_bytes())
                    .and_then(|()| s.write_all(&body));
                if hangs {
                    std::thread::sleep(Duration::from_secs(20));
                }
            });
        }
    });
    port
}
