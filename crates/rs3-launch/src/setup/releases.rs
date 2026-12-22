//! Release check: parse release tags, compare them with the running build and read the list of
//! published releases. Read only: nothing is downloaded or installed here.

use std::time::Duration;

/// The project's home on GitHub (`owner/name`). The one place a rename changes.
pub const REPO: &str = "PeterRichardsonGolf/open-r63";

/// A release number: `major.minor.patch`, plus the pre-release counter of a `-pre.N` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub pre: Option<u32>,
}

impl Version {
    /// Sort key: a release sorts after every pre-release of the same number.
    fn key(&self) -> (u32, u32, u32, bool, u32) {
        (self.major, self.minor, self.patch, self.pre.is_none(), self.pre.unwrap_or(0))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

/// Parse `v0.1.0`, `0.1.0` or `v0.1.0-pre.3`. Anything else is `None`.
pub fn parse_tag(tag: &str) -> Option<Version> {
    let t = tag.trim();
    let t = t.strip_prefix('v').unwrap_or(t);
    let (num, pre) = match t.split_once('-') {
        Some((n, p)) => (n, Some(p.strip_prefix("pre.")?.parse::<u32>().ok()?)),
        None => (t, None),
    };
    let mut parts = num.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version { major, minor, patch, pre })
}

/// The version of the running program from its own `CARGO_PKG_VERSION`: the program passes it,
/// since this library has a version of its own. One that does not parse is 0.0.0.
pub fn running_from(version: &str) -> Version {
    parse_tag(version).unwrap_or(Version { major: 0, minor: 0, patch: 0, pre: None })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub published: String,
    pub notes: String,
    pub url: String,
    pub prerelease: bool,
}

/// The newest published release that is newer than `current`, from the JSON list GitHub returns.
/// A pre-release build sees newer pre-releases and releases; a release build sees only newer
/// releases. Drafts and tags that do not parse are ignored. Bad JSON gives `None`.
pub fn newest_for(current: &Version, releases_json: &str) -> Option<Release> {
    let list: serde_json::Value = serde_json::from_str(releases_json).ok()?;
    let text = |o: &serde_json::Value, k: &str| o.get(k).and_then(|v| v.as_str()).unwrap_or("").to_owned();
    let flag = |o: &serde_json::Value, k: &str| o.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let mut best: Option<(Version, Release)> = None;
    for item in list.as_array()? {
        if flag(item, "draft") {
            continue;
        }
        let tag = text(item, "tag_name");
        let Some(v) = parse_tag(&tag) else { continue };
        let prerelease = flag(item, "prerelease") || v.pre.is_some();
        if prerelease && current.pre.is_none() {
            continue;
        }
        if v <= *current || best.as_ref().is_some_and(|(b, _)| v <= *b) {
            continue;
        }
        let name = match text(item, "name") {
            n if n.is_empty() => tag.clone(),
            n => n,
        };
        let rel = Release {
            tag,
            name,
            published: text(item, "published_at"),
            notes: text(item, "body"),
            url: text(item, "html_url"),
            prerelease,
        };
        best = Some((v, rel));
    }
    best.map(|(_, r)| r)
}

/// One GET of the releases list. Sends only a fixed `User-Agent` and `Accept`; no retries, the
/// caller sets the timeout. Returns the JSON text, or a short reason.
pub fn fetch_releases(timeout: Duration) -> Result<String, String> {
    fetch_releases_from("https://api.github.com", timeout, true)
}

/// [`fetch_releases`] from another server (`base`, scheme and host): tests use a local one,
/// without the proxy the environment may name (`env_proxy: false`).
fn fetch_releases_from(base: &str, timeout: Duration, env_proxy: bool) -> Result<String, String> {
    let url = format!("{base}/repos/{REPO}/releases");
    // The ring provider has no post-quantum key exchange; that is fine for one public GET.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(provider))
        .build();
    let mut config = ureq::Agent::config_builder();
    if !env_proxy {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .build()
        .into();
    let mut resp = agent
        .get(&url)
        .header("User-Agent", "open-r63")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    resp.body_mut().read_to_string().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u32, minor: u32, patch: u32, pre: Option<u32>) -> Version {
        Version { major, minor, patch, pre }
    }

    const LIST: &str = r#"[
      {"tag_name":"v0.2.0-pre.1","name":"Pre one","published_at":"2026-12-01T00:00:00Z","body":"n1","html_url":"https://example.invalid/a","prerelease":true,"draft":false},
      {"tag_name":"v0.1.0","name":"First","published_at":"2026-11-01T00:00:00Z","body":"n0","html_url":"https://example.invalid/b","prerelease":false,"draft":false},
      {"tag_name":"v0.3.0","name":"Draft","published_at":null,"body":"","html_url":"x","prerelease":false,"draft":true},
      {"tag_name":"nightly","name":"junk","prerelease":false,"draft":false}
    ]"#;

    #[test]
    fn parses_tags() {
        assert_eq!(parse_tag("v0.1.0"), Some(v(0, 1, 0, None)));
        assert_eq!(parse_tag("v0.1.0-pre.3"), Some(v(0, 1, 0, Some(3))));
        assert_eq!(parse_tag("1.2.3"), Some(v(1, 2, 3, None)));
        assert_eq!(parse_tag("v1.2"), None);
        assert_eq!(parse_tag("v1.2.3.4"), None);
        assert_eq!(parse_tag("v1.2.3-rc1"), None);
        assert_eq!(parse_tag("nightly"), None);
        assert!(v(0, 1, 0, Some(9)) < v(0, 1, 0, None));
    }

    #[test]
    fn prerelease_build_sees_newer_prerelease() {
        let r = newest_for(&v(0, 1, 0, Some(2)), LIST).expect("newer");
        assert_eq!(r.tag, "v0.2.0-pre.1");
        assert!(r.prerelease);
        assert_eq!(r.name, "Pre one");
        assert_eq!(r.notes, "n1");
        assert_eq!(r.url, "https://example.invalid/a");
        assert_eq!(r.published, "2026-12-01T00:00:00Z");
        // The release of the same number is newer than the pre-release build.
        let r = newest_for(&v(0, 0, 9, Some(1)), LIST).expect("newer");
        assert_eq!(r.tag, "v0.2.0-pre.1");
        let only_rel = r#"[{"tag_name":"v0.1.0","prerelease":false,"draft":false}]"#;
        assert_eq!(newest_for(&v(0, 1, 0, Some(5)), only_rel).unwrap().tag, "v0.1.0");
    }

    #[test]
    fn release_build_ignores_prereleases() {
        assert_eq!(newest_for(&v(0, 0, 9, None), LIST).unwrap().tag, "v0.1.0");
        assert!(newest_for(&v(0, 1, 0, None), LIST).is_none());
    }

    #[test]
    fn older_or_equal_is_not_newer() {
        assert!(newest_for(&v(0, 2, 0, Some(1)), LIST).is_none());
        assert!(newest_for(&v(5, 0, 0, None), LIST).is_none());
    }

    #[test]
    fn the_running_version_compares_with_release_tags() {
        let pre = running_from("0.1.0-pre.1");
        assert_eq!(pre, v(0, 1, 0, Some(1)));
        assert!(pre < parse_tag("v0.1.0").unwrap());
        assert!(running_from("0.1.0-pre.2") < parse_tag("v0.1.0-pre.10").unwrap());
        assert_eq!(running_from("0.1.0"), parse_tag("v0.1.0").unwrap());
        // A version that is not one of ours is older than every release.
        assert_eq!(running_from("nightly"), v(0, 0, 0, None));
    }

    #[test]
    fn numeric_order() {
        assert!(parse_tag("v1.2.10").unwrap() > parse_tag("v1.2.9").unwrap());
        assert!(parse_tag("v0.1.0-pre.10").unwrap() > parse_tag("v0.1.0-pre.9").unwrap());
    }

    #[test]
    fn the_highest_pre_release_counter_still_sorts_before_the_release() {
        assert!(v(1, 0, 0, Some(u32::MAX)) < v(1, 0, 0, None));
        assert!(v(1, 0, 0, Some(u32::MAX)) > v(1, 0, 0, Some(u32::MAX - 1)));
    }

    #[test]
    fn a_clean_tag_marked_prerelease_is_a_prerelease() {
        let list = r#"[{"tag_name":"v0.2.0","prerelease":true,"draft":false}]"#;
        assert!(newest_for(&v(0, 1, 0, None), list).is_none(), "a release build skips it");
        let r = newest_for(&v(0, 1, 0, Some(1)), list).expect("a pre-release build sees it");
        assert!(r.prerelease);
    }

    #[test]
    fn bad_json_is_none() {
        assert!(newest_for(&v(0, 0, 1, None), "not json").is_none());
        assert!(newest_for(&v(0, 0, 1, None), "{}").is_none());
        assert!(newest_for(&v(0, 0, 1, None), "[]").is_none());
    }

    /// A one-request HTTP server on the loopback address: answers `status` with `body` and
    /// hands back the request it read.
    fn serve_once(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_string();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                request.push_str(&line);
            }
            let mut out = stream;
            write!(
                out,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            request
        });
        (base, handle)
    }

    #[test]
    fn fetch_asks_for_the_release_list_and_returns_it() {
        let (base, server) = serve_once("200 OK", LIST);
        let got = fetch_releases_from(&base, Duration::from_secs(10), false).unwrap();
        assert_eq!(got, LIST);
        let request = server.join().unwrap();
        let lower = request.to_ascii_lowercase();
        assert!(request.starts_with(&format!("GET /repos/{REPO}/releases HTTP/1.1\r\n")), "{request}");
        assert!(lower.contains("\r\nuser-agent: open-r63\r\n"), "{request}");
        assert!(lower.contains("\r\naccept: application/vnd.github+json\r\n"), "{request}");
        assert!(!lower.contains("cookie") && !lower.contains("authorization"), "{request}");
    }

    #[test]
    fn a_failed_fetch_is_an_error() {
        let (base, server) = serve_once("404 Not Found", "{}");
        assert!(fetch_releases_from(&base, Duration::from_secs(10), false).is_err());
        server.join().unwrap();
    }
}
