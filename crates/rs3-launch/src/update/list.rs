//! The signed list of a release: `updates.json`. Nothing in it is read before its signature is right.

use std::collections::BTreeMap;

use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;

use super::{Failure, kept};
use crate::setup::releases::{Version, parse_tag};

/// The most bytes that a list has.
pub const LONGEST: u64 = 64 * 1024;
/// The most bytes that an archive has, whatever the list says.
pub const LARGEST: u64 = 400 * 1024 * 1024;

/// How the list is written. Another number is for a launcher that knows it.
const FORMAT: u32 = 1;

/// The name of this system in a release, and how its archive ends.
pub const PLATFORM: Option<(&str, &str)> = if cfg!(all(target_os = "linux", target_arch = "x86_64"))
{
    Some(("linux-x64", ".tar.gz"))
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some(("windows-x64", ".zip"))
} else {
    None
};

/// The download for this system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Without a `v`.
    pub version: String,
    pub archive: String,
    /// The one folder in the archive.
    pub top: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// The launcher's file.
    pub program: String,
}

#[derive(Deserialize)]
struct Format {
    format: u32,
}

#[derive(Deserialize)]
struct List {
    version: String,
    tag: String,
    platforms: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    archive: String,
    size: u64,
    sha256: String,
    program: String,
}

/// The public keys in the text of `release-keys.txt`. A line that is no key is left out; a test keeps
/// such a line out of the file.
pub fn keys(text: &str) -> Vec<[u8; 32]> {
    let lines = text.lines().map(|l| l.split('#').next().unwrap_or(l));
    lines.filter_map(|l| hex(l.trim())).collect()
}

fn hex(text: &str) -> Option<[u8; 32]> {
    let b = text.as_bytes();
    if b.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16);
    let mut out = [0; 32];
    for (o, pair) in out.iter_mut().zip(b.as_chunks::<2>().0) {
        *o = (digit(pair[0])? * 16 + digit(pair[1])?) as u8;
    }
    Some(out)
}

/// Reads the list of the release `offered`, which one of `keys` must have signed. `running` is the version
/// of this program: an older release, or the same one, is refused.
pub fn read(
    text: &[u8],
    signature: &[u8],
    keys: &[[u8; 32]],
    offered: &str,
    running: &Version,
) -> Result<Package, Failure> {
    let signed = |key: &[u8; 32]| {
        UnparsedPublicKey::new(&ED25519, key)
            .verify(text, signature)
            .is_ok()
    };
    if !keys.iter().any(signed) {
        return Err(kept(
            "The release is not signed with this project's key, so nothing of it was used.",
        ));
    }

    let broken = || kept("The list of the release cannot be read.");
    let format: Format = serde_json::from_slice(text).map_err(|_| broken())?;
    if format.format != FORMAT {
        return Err(kept(
            "This release needs another way to update than this version knows. Please download it \
             from the release page.",
        ));
    }
    let list: List = serde_json::from_slice(text).map_err(|_| broken())?;
    let version = parse_tag(&list.version).ok_or_else(broken)?;
    if list.tag != offered
        || list.tag != format!("v{}", list.version)
        || parse_tag(offered) != Some(version)
    {
        return Err(kept("The list belongs to another release."));
    }
    if version <= *running {
        return Err(kept("The release is not newer than the version you have."));
    }
    let none = || kept("The release has no download for this system.");
    let (platform, ending) = PLATFORM.ok_or_else(none)?;
    let entry = list.platforms.get(platform).ok_or_else(none)?;
    let top = format!("open-r63-{}-{platform}", list.tag);
    let sha256 = hex(&entry.sha256).ok_or_else(broken)?;
    if entry.archive != format!("{top}{ending}") {
        return Err(broken());
    }
    if entry.size == 0 || entry.size > LARGEST {
        return Err(kept("The download has a size that cannot be right."));
    }
    Ok(Package {
        version: list.version,
        archive: entry.archive.clone(),
        top,
        size: entry.size,
        sha256,
        program: entry.program.clone(),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::update::{LAUNCHER, program};
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// A key that signs nothing else than these tests' lists.
    pub fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    pub fn public(pair: &Ed25519KeyPair) -> [u8; 32] {
        pair.public_key().as_ref().try_into().unwrap()
    }

    const TAG: &str = "v0.2.0-pre.3";

    fn text(tag: &str) -> String {
        let (platform, ending) = PLATFORM.unwrap();
        format!(
            r#"{{"format":1,"version":"{}","tag":"{tag}","platforms":{{"{platform}":{{
            "archive":"open-r63-{tag}-{platform}{ending}","size":1000,"sha256":"{}","program":"open-r63"}}}}}}"#,
            tag.trim_start_matches('v'),
            "ab".repeat(32)
        )
    }

    /// Reads a list that is signed with the right key.
    fn read_signed(text: &str, offered: &str, running: &str) -> Result<Package, Failure> {
        let key = pair(1);
        let signature = key.sign(text.as_bytes());
        read(
            text.as_bytes(),
            signature.as_ref(),
            &[public(&key)],
            offered,
            &parse_tag(running).unwrap(),
        )
    }

    fn why(r: Result<Package, Failure>) -> String {
        match r {
            Err(Failure::Kept(why)) => why,
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn a_signed_list_names_the_download_of_this_system() {
        let p = read_signed(&text(TAG), TAG, "0.2.0-pre.2").unwrap();
        assert_eq!((&*p.version, p.size), ("0.2.0-pre.3", 1000));
        assert_eq!(p.sha256, [0xab; 32]);
        assert!(p.archive.starts_with(&p.top) && p.top.starts_with("open-r63-v0.2.0-pre.3-"));
    }

    /// `tools/release/sign-update.sh` made it.
    #[test]
    fn a_list_of_the_release_scripts_is_read() {
        let made = include_bytes!("../../tests/made_up_release/updates.json");
        let signature = include_bytes!("../../tests/made_up_release/updates.json.sig");
        let keys = keys(include_str!("../../tests/made_up_release/key.txt"));
        assert_eq!(keys.len(), 1);
        let running = parse_tag("0.1.0").unwrap();
        let p = read(made, signature, &keys, "v0.2.0-pre.1", &running).unwrap();
        assert_eq!(
            (&*p.version, &*p.program),
            ("0.2.0-pre.1", &*program(LAUNCHER))
        );
    }

    #[test]
    fn the_main_key_or_the_spare_one_must_have_signed_it() {
        let (text, main, spare, other) = (text(TAG), pair(1), pair(2), pair(3));
        let running = parse_tag("0.1.0").unwrap();
        let both = [public(&main), public(&spare)];
        let check = |text: &str, signature: &[u8], keys: &[[u8; 32]]| {
            read(text.as_bytes(), signature, keys, TAG, &running)
        };
        for key in [&main, &spare] {
            check(&text, key.sign(text.as_bytes()).as_ref(), &both).unwrap();
        }
        let good = main.sign(text.as_bytes());
        let flipped = |key: &Ed25519KeyPair| {
            let mut bad = key.sign(text.as_bytes()).as_ref().to_vec();
            bad[10] ^= 1;
            bad
        };
        let (bad, bad_spare) = (flipped(&main), flipped(&spare));
        for (text, signature, keys) in [
            (&*text, other.sign(text.as_bytes()).as_ref(), &both[..]),
            (&text, &bad, &both),
            (&text, &bad_spare, &both),
            // A list of the spare key for a launcher that does not know it.
            (&text, spare.sign(text.as_bytes()).as_ref(), &both[..1]),
            (&text, b"", &both),
            (&text, &good.as_ref()[..63], &both),
            (&text.replace("1000", "1001"), good.as_ref(), &both),
            (&format!("{text} "), good.as_ref(), &both),
            // A build without a key.
            (&text, good.as_ref(), &[]),
        ] {
            assert!(why(check(text, signature, keys)).contains("not signed"));
        }
    }

    #[test]
    fn it_is_the_release_that_was_offered_and_a_newer_one() {
        for running in ["0.2.0-pre.3", "0.2.0-pre.4", "0.2.0", "1.0.0"] {
            assert!(why(read_signed(&text(TAG), TAG, running)).contains("not newer"));
        }
        // An old list of the project's own, with its good signature, in the place of the new one.
        assert!(
            why(read_signed(&text("v0.1.5"), TAG, "0.1.0")).contains("another release"),
            "the tag is another one"
        );
        let two = text(TAG).replace(r#""version":"0.2.0-pre.3""#, r#""version":"0.2.0""#);
        assert!(why(read_signed(&two, TAG, "0.1.0")).contains("another release"));
    }

    #[test]
    fn a_list_that_is_not_right_is_refused() {
        let good = text(TAG);
        let platform = PLATFORM.unwrap().0;
        for (from, to, says) in [
            (r#""format":1"#, r#""format":2"#, "another way"),
            (r#""format":1,"#, "", "cannot be read"),
            (platform, "other-system", "no download for this system"),
            (r#""size":1000"#, r#""size":0"#, "size"),
            (r#""size":1000"#, r#""size":419430401"#, "size"),
            (r#""size":1000"#, r#""size":-1"#, "cannot be read"),
            ("abab", "xbab", "cannot be read"),
            ("abab", "ab", "cannot be read"),
            (
                r#""archive":"open"#,
                r#""archive":"../open"#,
                "cannot be read",
            ),
        ] {
            // Only the entry's own name of the system.
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            let said = why(read_signed(&bad, TAG, "0.1.0"));
            assert!(said.contains(says), "{from}: {said}");
        }
        assert!(why(read_signed("not a list", TAG, "0.1.0")).contains("cannot be read"));
    }

    /// The file holds keys and comments only, each key once.
    #[test]
    fn the_projects_own_keys_can_be_read() {
        let text = include_str!("../../release-keys.txt");
        let lines = text.lines().map(str::trim);
        let lines = lines.filter(|l| !l.is_empty() && !l.starts_with('#'));
        let mut all = keys(text);
        assert_eq!(all.len(), lines.count());
        all.sort();
        all.dedup();
        assert_eq!(all.len(), keys(text).len());
        for key in all {
            assert_ne!(key, public(&pair(1)));
        }
    }
}
