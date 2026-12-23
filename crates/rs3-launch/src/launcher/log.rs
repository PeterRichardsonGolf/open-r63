//! The launcher's log: `<data>/launcher.log`. On Windows a window program has no terminal, so its
//! messages would be lost without it.
//!
//! Players put the file in bug reports: the home folder and the user's name in a path are replaced
//! before a line is written. A full file becomes `launcher.log.old`, in the place of the one before.

use std::fmt::Display;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

pub const FILE: &str = "launcher.log";
pub const OLD: &str = "launcher.log.old";

/// The most that a file holds, and one message.
const FULL: u64 = 256 * 1024;
const LONGEST: usize = 4 * 1024;

static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// From now on [`say`] and [`note`] write in this data folder's log.
pub fn open(data: &Path) {
    let log = Log {
        data: data.into(),
        private: Private::of(|k| std::env::var(k).ok()),
    };
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(log);
}

/// Says it on the terminal and in the log.
pub fn say(message: impl Display) {
    eprintln!("{message}");
    note(message);
}

/// Writes it in the log only. A log that cannot be written changes nothing for the player.
pub fn note(message: impl Display) {
    if let Some(log) = &*LOG.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = log.write(&message.to_string());
    }
}

struct Log {
    data: PathBuf,
    private: Private,
}

impl Log {
    fn write(&self, message: &str) -> std::io::Result<()> {
        let mut text = self
            .private
            .hide(message.trim_end())
            .replace('\n', "\n    ");
        if text.len() > LONGEST {
            let end = (0..=LONGEST).rev().find(|i| text.is_char_boundary(*i));
            text.truncate(end.unwrap_or(0));
            text.push_str(" ...");
        }
        let line = format!("{} {text}\n", crate::devenv::stamp(SystemTime::now()));
        let file = self.data.join(FILE);
        if file
            .metadata()
            .is_ok_and(|m| m.len() + line.len() as u64 > FULL)
        {
            std::fs::rename(&file, self.data.join(OLD))?;
        }
        let mut file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(file)?;
        file.write_all(line.as_bytes())
    }
}

/// What must not be in the log.
#[derive(Default)]
struct Private {
    homes: Vec<String>,
    users: Vec<String>,
}

impl Private {
    fn of(env: impl Fn(&str) -> Option<String>) -> Self {
        let all = |keys: &[&str]| -> Vec<String> {
            let set = keys.iter().filter_map(|k| env(k));
            set.map(|v| v.trim_end_matches(['/', '\\']).to_string())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let homes = all(&["HOME", "USERPROFILE"]);
        let mut users = all(&["USER", "LOGNAME", "USERNAME"]);
        let of_home = homes.iter().filter_map(|h| h.rsplit(['/', '\\']).next());
        users.extend(of_home.map(str::to_string));
        Self { homes, users }
    }

    fn hide(&self, text: &str) -> String {
        let mut out = text.to_string();
        for home in &self.homes {
            out = replace(&out, home, "<home>", |_| true);
        }
        // Also in other places: /mnt/<user>/Games.
        for user in &self.users {
            out = replace(&out, user, "<user>", |before| before.ends_with(['/', '\\']));
        }
        out
    }
}

/// Replaces `what`, in capitals or not, where the text before it is right and it is not only the
/// start of a longer name.
fn replace(text: &str, what: &str, with: &str, right: impl Fn(&str) -> bool) -> String {
    // Of the same length as `text`, byte for byte.
    let (low, what) = (text.to_ascii_lowercase(), what.to_ascii_lowercase());
    let mut out = String::new();
    let mut done = 0;
    for (at, _) in low.match_indices(&what) {
        let end = at + what.len();
        let longer = text[end..].starts_with(|c: char| c.is_alphanumeric() || "_-".contains(c));
        if !longer && right(&text[..at]) {
            out.push_str(&text[done..at]);
            out.push_str(with);
            done = end;
        }
    }
    out.push_str(&text[done..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private(pairs: &'static [(&str, &str)]) -> Private {
        Private::of(|k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn the_log_has_no_home_folder_and_no_user_name() {
        let linux = private(&[("HOME", "/homes/sam/"), ("USER", "sam")]);
        for (said, want) in [
            ("no pads: no such device", "no pads: no such device"),
            (
                "/homes/sam/.local/share/rs3: full",
                "<home>/.local/share/rs3: full",
            ),
            ("in /homes/sam", "in <home>"),
            ("/mnt/sam/Games/x.tga", "/mnt/<user>/Games/x.tga"),
            ("/homes/samuel/x and sam", "/homes/samuel/x and sam"),
            ("/data/same/Ärger/sam", "/data/same/Ärger/<user>"),
        ] {
            assert_eq!(linux.hide(said), want);
        }
        let windows = private(&[
            ("USERPROFILE", r"D:\People\Sam Fox"),
            ("USERNAME", "Sam Fox"),
        ]);
        for (said, want) in [
            (
                r"d:\people\sam fox\AppData\Roaming\rs3",
                r"<home>\AppData\Roaming\rs3",
            ),
            (r#""D:\\People\\Sam Fox\\x""#, r#""D:\\People\\<user>\\x""#),
        ] {
            assert_eq!(windows.hide(said), want);
        }
        assert_eq!(private(&[("HOME", "/")]).hide("/a/b"), "/a/b");
    }

    #[test]
    fn a_full_log_makes_room_and_keeps_the_newest_lines() {
        let d = tempfile::tempdir().unwrap();
        let log = Log {
            data: d.path().into(),
            private: Private::default(),
        };
        let long = "ä".repeat(LONGEST);
        for i in 0..200 {
            log.write(&format!("message {i}\n{long}")).unwrap();
        }
        let size = |name: &str| d.path().join(name).metadata().unwrap().len();
        assert!(
            size(FILE) <= FULL && size(OLD) <= FULL,
            "{} {}",
            size(FILE),
            size(OLD)
        );
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2);
        let newest = std::fs::read_to_string(d.path().join(FILE)).unwrap();
        assert!(
            newest.contains("message 199\n    ä"),
            "a later line of a message stands apart"
        );
        assert!(size(OLD) > FULL / 2);
    }
}
