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
    // Before the lock: a panic in here would wait for it in its own message.
    let message = message.to_string();
    if let Some(log) = &*LOG.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = log.write(&message);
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
            // Emptied when it cannot be put aside: old lines matter less than the next ones.
            std::fs::rename(&file, self.data.join(OLD)).or_else(|_| std::fs::write(&file, ""))?;
        }
        let mut file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(file)?;
        file.write_all(line.as_bytes())
    }
}

/// The text of another file that players send in, without the home folder and the user's name.
pub fn without_names(text: &str) -> String {
    Private::of(|k| std::env::var(k).ok()).hide(text)
}

/// What must not be in the log.
#[derive(Default)]
struct Private {
    homes: Vec<String>,
    users: Vec<String>,
    /// What Windows makes of a user's name as a short folder name, up to its `~`: `SAMFOX`.
    short: Vec<String>,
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
        let short = |name: &String| -> String {
            let kept = name.chars().filter(|c| !" .".contains(*c));
            kept.take(6).collect()
        };
        let short = users.iter().map(short).filter(|s| !s.is_empty()).collect();
        Self {
            homes,
            users,
            short,
        }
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
        for short in &self.short {
            out = without_short(&out, short);
        }
        // The computers of network folders: \\<host>\share, and as desktops write them.
        out = after(&out, &["server=", "host="], "<host>");
        out = after(&out, &[",user="], "<user>");
        without_unc_host(&out)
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

/// Replaces a part of a path that is `short`, `~` and a number.
fn without_short(text: &str, short: &str) -> String {
    let low = format!("{}~", short.to_ascii_lowercase());
    let mut out = String::new();
    for part in text.split_inclusive(['/', '\\']) {
        let digits = match part.get(..low.len()) {
            Some(start) if !out.is_empty() && start.to_ascii_lowercase() == low => part
                [low.len()..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count(),
            _ => 0,
        };
        let rest = &part[if digits > 0 { low.len() + digits } else { 0 }..];
        if digits > 0 && !rest.starts_with(|c: char| c.is_alphanumeric() || "_-~".contains(c)) {
            out.push_str("<user>");
            out.push_str(rest);
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Replaces what follows each of `keys`, up to the end of that value.
fn after(text: &str, keys: &[&str], with: &str) -> String {
    let mut out = text.to_string();
    for key in keys {
        let mut parts = out.split(key);
        let mut new = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let ends = |c: char| c.is_whitespace() || ",/\\\"';)".contains(c);
            let end = part.find(ends).unwrap_or(part.len());
            new.push_str(key);
            new.push_str(if end > 0 { with } else { "" });
            new.push_str(&part[end..]);
        }
        out = new;
    }
    out
}

/// Replaces the first name of every path that starts with two backslashes (four in a quoted one).
/// Those of `\\?\` and `\\.\` are on this computer, but for `\\?\UNC\`.
fn without_unc_host(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\\\") {
        let (before, path) = rest.split_at(at);
        out.push_str(before);
        let name = path.trim_start_matches('\\');
        let slashes = path.len() - name.len();
        out.push_str(&path[..slashes]);
        rest = name;
        // In the middle of a path it only parts two folders.
        let starts = |c: char| c.is_whitespace() || "\"'(=<[".contains(c);
        if !(out.len() == slashes || out[..out.len() - slashes].ends_with(starts)) {
            continue;
        }
        let long = name.strip_prefix('?').map(|n| n.trim_start_matches('\\'));
        let host = match long {
            Some(long) => match long.get(..4) {
                Some(unc) if unc.eq_ignore_ascii_case("UNC\\") => {
                    long[4..].trim_start_matches('\\')
                }
                _ => continue,
            },
            None if name.starts_with('.') => continue,
            None => name,
        };
        let end = host
            .find(|c: char| c == '\\' || c.is_whitespace())
            .unwrap_or(host.len());
        out.push_str(&name[..name.len() - host.len()]);
        out.push_str(if end > 0 { "<host>" } else { "" });
        rest = &host[end..];
    }
    out + rest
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
    fn the_log_has_no_short_name_of_the_user() {
        let long = private(&[("USERPROFILE", r"D:\People\Sam Foxworth")]);
        for (said, want) in [
            (
                r"D:\People\SAMFOX~1\AppData: full",
                r"D:\People\<user>\AppData: full",
            ),
            (r"D:\People\samfox~12", r"D:\People\<user>"),
            (r"D:\People\SAMFOX~1x\y", r"D:\People\SAMFOX~1x\y"),
            (r"D:\People\SAMFOX~", r"D:\People\SAMFOX~"),
            ("SAMFOX~1 is no path", "SAMFOX~1 is no path"),
        ] {
            assert_eq!(long.hide(said), want);
        }
        let short = private(&[("USERNAME", "J. Fox")]);
        assert_eq!(short.hide(r"D:\JFOX~1\x"), r"D:\<user>\x");
    }

    #[test]
    fn the_log_has_no_host_of_a_network_folder() {
        for (said, want) in [
            (r"\\TOWER\games\x.tga: gone", r"\\<host>\games\x.tga: gone"),
            (r#"open "\\\\TOWER\\games""#, r#"open "\\\\<host>\\games""#),
            (r"\\?\UNC\TOWER\games", r"\\?\UNC\<host>\games"),
            (r"\\?\D:\games", r"\\?\D:\games"),
            (r"\\.\pipe\x", r"\\.\pipe\x"),
            (r#""D:\\Games\\x""#, r#""D:\\Games\\x""#),
            (
                "/run/user/1000/gvfs/smb-share:server=tower.lan,share=games/x",
                "/run/user/1000/gvfs/smb-share:server=<host>,share=games/x",
            ),
            (
                "/run/user/1000/gvfs/sftp:host=tower,user=fox/x: gone",
                "/run/user/1000/gvfs/sftp:host=<host>,user=<user>/x: gone",
            ),
            ("https://example.org/x", "https://example.org/x"),
        ] {
            assert_eq!(Private::default().hide(said), want);
        }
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

    #[test]
    fn a_log_that_cannot_be_put_aside_goes_on() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(OLD).join("in the way")).unwrap();
        let log = Log {
            data: d.path().into(),
            private: Private::default(),
        };
        let long = "x".repeat(LONGEST);
        for i in 0..200 {
            log.write(&format!("message {i}\n{long}")).unwrap();
        }
        let log = std::fs::read_to_string(d.path().join(FILE)).unwrap();
        assert!(log.len() as u64 <= FULL && log.contains("message 199\n"));
    }

    /// The panic hook writes in the log too, on the same thread. If this fails, its thread keeps the
    /// lock, and other tests that log may wait for ever.
    #[test]
    fn a_message_that_logs_does_not_wait_for_itself() {
        struct Says(std::sync::mpsc::Sender<()>);
        impl Display for Says {
            fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                note("in between");
                let _ = self.0.send(());
                Ok(())
            }
        }
        let d = tempfile::tempdir().unwrap();
        open(d.path());
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || note(Says(done)));
        let long = std::time::Duration::from_secs(20);
        assert!(wait.recv_timeout(long).is_ok(), "it waits for itself");
        // Its folder goes now. The other tests write no log.
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}
