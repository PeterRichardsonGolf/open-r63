//! One launcher at a time: a second start brings the first one's window to the front and ends.
//!
//! The first holds an operating-system lock on `<data>/launcher.lock` and listens on a port of
//! this computer only (`127.0.0.1`), which `<data>/launcher.port` names. A crash frees both.

use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use rs3_launch::launcher::log;

/// What the second start says, and the answer.
const SHOW: &[u8; 14] = b"open-r63 show\n";
const SHOWN: &[u8; 15] = b"open-r63 shown\n";
const WAIT: Duration = Duration::from_secs(2);

/// What [`claim`] writes in the data folder.
pub const FILES: [&str; 2] = ["launcher.lock", "launcher.port"];

/// The right to be the launcher of a data folder.
pub struct First {
    _lock: Option<File>,
    listener: Option<TcpListener>,
}

/// Becomes the launcher of the data folder, or asks the one that is to show itself (`None`).
pub fn claim(data: &Path) -> Option<First> {
    let open = || {
        std::fs::create_dir_all(data)?;
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join("launcher.lock"))
    };
    let lock = match open() {
        Ok(file) => match file.try_lock() {
            Ok(()) => Some(file),
            Err(TryLockError::WouldBlock) => {
                if !ask_to_show(data) {
                    log::say(format_args!(
                        "[launcher] Another Open-R63 launcher is open, but it does not answer."
                    ));
                }
                return None;
            }
            Err(TryLockError::Error(e)) => {
                log::say(format_args!("[launcher] launcher.lock: {e}"));
                None
            }
        },
        Err(e) => {
            log::say(format_args!("[launcher] {}: {e}", data.display()));
            None
        }
    };
    let listener = listen(data)
        .inspect_err(|e| {
            log::say(format_args!(
                "[launcher] a second start cannot show this window: {e}"
            ))
        })
        .ok();
    Some(First {
        _lock: lock,
        listener,
    })
}

fn listen(data: &Path) -> std::io::Result<TcpListener> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    // Whole or not at all: a second start may be reading it.
    let part = data.join(".launcher.port.writing");
    std::fs::write(&part, port.to_string())?;
    std::fs::rename(&part, data.join("launcher.port"))?;
    Ok(listener)
}

impl First {
    /// Calls `show`, on a thread of its own, each time a second launcher is started.
    pub fn on_second(&mut self, show: impl Fn() + Send + 'static) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut said = [0; SHOW.len()];
                let _ = s.set_read_timeout(Some(WAIT));
                if s.read_exact(&mut said).is_ok() && said == *SHOW {
                    show();
                    let _ = s.write_all(SHOWN);
                }
            }
        });
    }
}

/// Whether the launcher that is open answered. It may only just have started, so more than one try.
fn ask_to_show(data: &Path) -> bool {
    let ask = || -> Option<bool> {
        let port = std::fs::read_to_string(data.join("launcher.port")).ok()?;
        let port = port.trim().parse().ok()?;
        let at = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into();
        let mut s = TcpStream::connect_timeout(&at, WAIT).ok()?;
        s.set_read_timeout(Some(WAIT)).ok()?;
        s.write_all(SHOW).ok()?;
        let mut answer = [0; SHOWN.len()];
        s.read_exact(&mut answer).ok()?;
        Some(answer == *SHOWN)
    };
    for _ in 0..10 {
        if ask() == Some(true) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_second_launcher_shows_the_first_and_a_later_one_starts() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("not/yet");
        let mut first = claim(&data).expect("the first");
        let (said, shown) = channel();
        first.on_second(move || said.send(()).unwrap());
        assert!(claim(&data).is_none());
        shown.recv_timeout(Duration::from_secs(10)).expect("shown");
        drop(first);
        assert!(claim(&data).is_some());
    }

    #[test]
    fn a_port_of_another_program_is_no_answer() {
        let d = tempfile::tempdir().unwrap();
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        std::fs::write(d.path().join("launcher.port"), port.to_string()).unwrap();
        std::thread::spawn(move || {
            for mut s in other.incoming().flatten() {
                let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
            }
        });
        assert!(!ask_to_show(d.path()));
    }
}
