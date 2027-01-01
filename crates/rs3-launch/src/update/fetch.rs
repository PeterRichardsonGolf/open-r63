//! The downloads of an update: only from this project's releases, only as large as they may be, and
//! stopped when the player says so.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use ring::digest::{Context, SHA256};
use ureq::http::{Response, Uri};

use super::list::{self, Package};
use super::{Failure, Stop, file_trouble, kept, stopped};
use crate::setup::releases::{REPO, tls};

/// How long the other side may say nothing.
const QUIET: Duration = Duration::from_secs(30);
/// How often it is looked whether the player stopped it.
const LOOK: Duration = Duration::from_millis(100);
/// From GitHub to its file host is one.
const REDIRECTS: u32 = 5;

/// For the rehearsal of an update (`docs/releasing.md`): the port of a server on this computer that is asked
/// in the place of GitHub, and one more public key. A release build does not know them.
#[cfg(debug_assertions)]
const TEST_SERVER: &str = "OPEN_R63_TEST_SERVER";
#[cfg(debug_assertions)]
const TEST_KEY: &str = "OPEN_R63_TEST_KEY";

#[cfg(debug_assertions)]
pub(crate) fn test_server() -> Option<u16> {
    std::env::var(TEST_SERVER).ok()?.parse().ok()
}

/// Where releases come from, and the keys that sign them. In a release build there is one:
/// [`Source::project`]. No setting and no environment variable changes it.
#[derive(Debug, Clone)]
pub struct Source {
    /// Without the tag and the file.
    base: String,
    keys: Vec<[u8; 32]>,
    /// A server on this computer, without HTTPS.
    #[cfg(debug_assertions)]
    test: bool,
}

impl Source {
    pub fn project() -> Self {
        #[cfg(debug_assertions)]
        if let Some(port) = test_server() {
            let more = std::env::var(TEST_KEY).unwrap_or_default();
            let mut keys = list::keys(include_str!("../../release-keys.txt"));
            keys.extend(list::keys(&more));
            return Self::of_a_test(port, &keys);
        }
        Self {
            base: format!("https://github.com/{REPO}/releases/download"),
            keys: list::keys(include_str!("../../release-keys.txt")),
            #[cfg(debug_assertions)]
            test: false,
        }
    }

    /// A server of a test on this computer, with keys of the test. A release build does not have this.
    #[cfg(debug_assertions)]
    pub fn of_a_test(port: u16, keys: &[[u8; 32]]) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}"),
            keys: keys.to_vec(),
            test: true,
        }
    }

    #[cfg(test)]
    pub(super) fn forget_keys(&mut self) {
        self.keys.clear();
    }

    pub fn keys(&self) -> &[[u8; 32]] {
        &self.keys
    }

    fn is_test(&self) -> bool {
        #[cfg(debug_assertions)]
        return self.test;
        #[cfg(not(debug_assertions))]
        false
    }

    /// Whether a redirect may lead here: to GitHub's host for files.
    fn follows(&self, to: &Uri) -> bool {
        if self.is_test() {
            return to.host() == Some("127.0.0.1");
        }
        let host = to.host().unwrap_or_default().to_ascii_lowercase();
        to.scheme_str() == Some("https")
            && matches!(to.port_u16(), None | Some(443))
            && !to.authority().is_some_and(|a| a.as_str().contains('@'))
            && host.ends_with(".githubusercontent.com")
    }

    fn agent(&self) -> ureq::Agent {
        let mut config = ureq::Agent::config_builder();
        if self.is_test() {
            config = config.proxy(None);
        }
        config
            .tls_config(tls())
            .https_only(!self.is_test())
            // Each is looked at first.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(QUIET))
            .timeout_per_read(Some(QUIET))
            .build()
            .into()
    }

    fn open(&self, tag: &str, name: &str) -> Result<Response<ureq::Body>, String> {
        let agent = self.agent();
        let mut at = format!("{}/{tag}/{name}", self.base);
        for _ in 0..=REDIRECTS {
            let answer = agent.get(&at).header("User-Agent", "open-r63").call();
            let answer = answer.map_err(|e| format!("The download did not work: {e}."))?;
            let status = answer.status();
            if status.is_success() {
                return Ok(answer);
            }
            if !status.is_redirection() {
                return Err(format!(
                    "The download did not work: GitHub answered {} for {name}.",
                    status.as_u16()
                ));
            }
            let to = answer.headers().get("location");
            let to: Option<Uri> = to.and_then(|v| v.to_str().ok()?.parse().ok());
            at = to
                .filter(|to| self.follows(to))
                .ok_or(
                    "The download was sent on to another place than GitHub's, so it was stopped.",
                )?
                .to_string();
        }
        Err("The download was sent on too often.".into())
    }
}

enum Part {
    Bytes(Vec<u8>),
    End,
    Failed(String),
}

/// Reads on a thread of its own, which ends when nobody listens any more: a connection that hangs
/// does not keep the player waiting.
fn read_on(source: Source, tag: String, name: String, to: &SyncSender<Part>) {
    let mut answer = match source.open(&tag, &name) {
        Ok(answer) => answer,
        Err(why) => return drop(to.send(Part::Failed(why))),
    };
    let mut body = answer.body_mut().as_reader();
    loop {
        let mut bytes = vec![0; 64 * 1024];
        let part = match body.read(&mut bytes) {
            Ok(0) => Part::End,
            Ok(n) => {
                bytes.truncate(n);
                Part::Bytes(bytes)
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => Part::Failed(format!("The download broke off: {e}.")),
        };
        let more = matches!(part, Part::Bytes(_));
        if to.send(part).is_err() || !more {
            return;
        }
    }
}

/// Gives all of a file to `take`, piece by piece, and no more than `most` bytes of it.
fn get(
    source: &Source,
    tag: &str,
    name: &str,
    most: u64,
    stop: &Stop,
    take: &mut dyn FnMut(&[u8]) -> Result<(), Failure>,
) -> Result<u64, Failure> {
    let (to, parts) = sync_channel(4);
    let (s, t, n) = (source.clone(), tag.to_string(), name.to_string());
    std::thread::spawn(move || read_on(s, t, n, &to));
    let mut done = 0;
    let mut last = Instant::now();
    loop {
        stopped(stop)?;
        match parts.recv_timeout(LOOK) {
            Ok(Part::Bytes(bytes)) => {
                done += bytes.len() as u64;
                if done > most {
                    return Err(kept(format!("{name} is larger than it should be.")));
                }
                take(&bytes)?;
                last = Instant::now();
            }
            Ok(Part::End) => return Ok(done),
            Ok(Part::Failed(why)) => return Err(Failure::Kept(why)),
            // It may still be looking for the server.
            Err(RecvTimeoutError::Timeout) if last.elapsed() < 2 * QUIET => {}
            Err(RecvTimeoutError::Timeout) => {
                return Err(kept("The download stood still for a minute."));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(kept(
                    "The launcher made an error of its own in the download.",
                ));
            }
        }
    }
}

/// A small file of a release, whole.
pub fn small(
    source: &Source,
    tag: &str,
    name: &str,
    most: u64,
    stop: &Stop,
) -> Result<Vec<u8>, Failure> {
    let mut all = Vec::new();
    get(source, tag, name, most, stop, &mut |bytes| {
        all.extend_from_slice(bytes);
        Ok(())
    })?;
    Ok(all)
}

/// The archive, into the file `to`. It is there afterwards only when its size and checksum are the ones
/// of the signed list.
pub fn archive(
    source: &Source,
    tag: &str,
    package: &Package,
    to: &Path,
    stop: &Stop,
    tell: &mut dyn FnMut(u64),
) -> Result<(), Failure> {
    let result = write_archive(source, tag, package, to, stop, tell);
    if result.is_err() {
        let _ = std::fs::remove_file(to);
    }
    result
}

fn write_archive(
    source: &Source,
    tag: &str,
    package: &Package,
    to: &Path,
    stop: &Stop,
    tell: &mut dyn FnMut(u64),
) -> Result<(), Failure> {
    let trouble = |e: std::io::Error| Failure::Kept(file_trouble(&package.archive, &e));
    let mut file = std::fs::File::create(to).map_err(trouble)?;
    let mut sum = Context::new(&SHA256);
    let mut done = 0;
    tell(0);
    let size = get(
        source,
        tag,
        &package.archive,
        package.size,
        stop,
        &mut |bytes| {
            file.write_all(bytes).map_err(trouble)?;
            sum.update(bytes);
            done += bytes.len() as u64;
            tell(done);
            Ok(())
        },
    )?;
    if size != package.size {
        return Err(kept("The download is not whole. Please try again."));
    }
    if sum.finish().as_ref() != package.sha256 {
        return Err(kept(
            "The download is not the file that was published, so it was not used.",
        ));
    }
    file.sync_all().map_err(trouble)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::made_up_release::{Says, serve};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn package(bytes: &[u8]) -> Package {
        Package {
            version: "0.2.0".into(),
            archive: "a.zip".into(),
            top: "a".into(),
            size: bytes.len() as u64,
            sha256: ring::digest::digest(&SHA256, bytes)
                .as_ref()
                .try_into()
                .unwrap(),
            program: "open-r63".into(),
        }
    }

    fn download(says: Says, p: &Package) -> (Result<(), Failure>, Option<Vec<u8>>) {
        let port = serve([("/v0.2.0/a.zip".to_string(), says)].into());
        download_from(port, p, &Stop::default())
    }

    fn download_from(
        port: u16,
        p: &Package,
        stop: &Stop,
    ) -> (Result<(), Failure>, Option<Vec<u8>>) {
        let d = tempfile::tempdir().unwrap();
        let to = d.path().join("download");
        let source = Source::of_a_test(port, &[[0; 32]]);
        let mut told = Vec::new();
        let result = archive(&source, "v0.2.0", p, &to, stop, &mut |n| told.push(n));
        assert!(told.is_sorted());
        (result, std::fs::read(&to).ok())
    }

    fn why(r: Result<(), Failure>) -> String {
        match r {
            Err(Failure::Kept(why)) => why,
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn a_download_is_the_published_file_or_it_is_not_there() {
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
        let p = package(&bytes);
        let (result, file) = download(Says::File(bytes.clone()), &p);
        assert_eq!((result, file.as_deref()), (Ok(()), Some(&bytes[..])));

        let mut other = bytes.clone();
        other[100_000] ^= 1;
        let longer = [&bytes[..], b"x"].concat();
        for (says, text) in [
            (Says::File(other), "not the file that was published"),
            (Says::File(longer), "larger"),
            (Says::File(bytes[..9].to_vec()), "not whole"),
            (Says::Cut(bytes[..9].to_vec(), bytes.len()), "broke off"),
            (Says::Status(404), "answered 404"),
            (Says::Status(500), "answered 500"),
        ] {
            let (result, file) = download(says, &p);
            let said = why(result);
            assert!(said.contains(text), "{said}");
            assert_eq!(file, None, "{text}");
        }
    }

    #[test]
    fn a_small_file_has_a_limit_too() {
        let port = serve([("/v1.0.0/x".to_string(), Says::File(vec![1; 65]))].into());
        let source = Source::of_a_test(port, &[[0; 32]]);
        let get = |most| small(&source, "v1.0.0", "x", most, &Stop::default());
        assert_eq!(get(65).unwrap().len(), 65);
        assert!(why(get(64).map(drop)).contains("larger"));
    }

    #[test]
    fn a_redirect_is_followed_to_the_file_host_only() {
        let bytes = b"the archive".to_vec();
        let p = package(&bytes);
        let host = serve([("/file".to_string(), Says::File(bytes.clone()))].into());
        let (result, file) = download(Says::GoTo(format!("http://127.0.0.1:{host}/file")), &p);
        assert_eq!((result, file), (Ok(()), Some(bytes)));
        for to in [
            "http://localhost/file",
            "https://example.org/file",
            "/file",
            "",
        ] {
            let said = why(download(Says::GoTo(to.into()), &p).0);
            assert!(said.contains("another place"), "{to}: {said}");
        }
        // More than one is followed, and not for ever.
        let mut port = serve(HashMap::new());
        for hops in 1..=REDIRECTS + 1 {
            let next = Says::GoTo(format!("http://127.0.0.1:{port}/v0.2.0/a.zip"));
            port = serve([("/v0.2.0/a.zip".to_string(), next)].into());
            let said = why(download_from(port, &p, &Stop::default()).0);
            let text = if hops <= REDIRECTS {
                "404"
            } else {
                "too often"
            };
            assert!(said.contains(text), "{hops}: {said}");
        }

        let project = Source::project();
        for (to, may) in [
            ("https://objects.githubusercontent.com/a?b=c", true),
            ("https://release-assets.githubusercontent.com:443/a", true),
            ("http://objects.githubusercontent.com/a", false),
            ("https://objects.githubusercontent.com:8443/a", false),
            ("https://githubusercontent.com.example.org/a", false),
            ("https://xgithubusercontent.com/a", false),
            ("https://a.githubusercontent.com@localhost/a", false),
            (
                "https://github.com/other/project/releases/download/v1/a",
                false,
            ),
            ("https://127.0.0.1/a", false),
        ] {
            assert_eq!(project.follows(&to.parse().unwrap()), may, "{to}");
        }
        assert!(project.base.starts_with("https://github.com/") && !project.is_test());
    }

    #[test]
    fn a_stop_is_heard_while_the_server_says_nothing() {
        let port = serve([("/v0.2.0/a.zip".to_string(), Says::Hangs(vec![1; 5]))].into());
        let p = package(&[1; 14]);
        let stop = Arc::new(Stop::default());
        let s = stop.clone();
        let begun = Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            assert!(s.ask());
        });
        let (result, file) = download_from(port, &p, &stop);
        assert_eq!((result, file), (Err(Failure::Stopped), None));
        assert!(begun.elapsed() < Duration::from_secs(5));
    }
}
