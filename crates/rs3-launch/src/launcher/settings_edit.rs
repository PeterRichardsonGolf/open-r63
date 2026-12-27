//! Changes to one key of the player's `settings.toml` that leave the rest of the file as it is.
//! Lines are read as `crate::settings` reads them: `key = value`, with `#` starting a comment.

use std::io::ErrorKind;
use std::path::Path;

use crate::settings::FILE;
use crate::setup::copy::write_whole;

/// `text` with `key` set to `value` (written as given), or with `None` taken out. Every other
/// byte stays, a comment behind the value included.
///
/// The settings reader skips a `[table]` header and takes the keys below it as any other, and
/// of a key written twice the last line counts. So the last line of the key changes, wherever it
/// stands, and taking the key out removes every line of it. A key that is not there yet goes to
/// the end, or before the first header.
pub fn set_key(text: &str, key: &str, value: Option<&str>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let is_key = |line: &str| {
        code(line)
            .split_once('=')
            .is_some_and(|(k, _)| k.trim() == key)
    };
    let Some(value) = value else {
        return lines.into_iter().filter(|l| !is_key(l)).collect();
    };
    if let Some(at) = lines.iter().rposition(|l| is_key(l)) {
        let changed = with_value(lines[at], value);
        return [&lines[..at], &[changed.as_str()], &lines[at + 1..]]
            .concat()
            .concat();
    }
    let eol = if lines.first().is_some_and(|l| l.ends_with("\r\n")) {
        "\r\n"
    } else {
        "\n"
    };
    let header = lines.iter().position(|l| is_table(l));
    let (top, tables) = lines.split_at(header.unwrap_or(lines.len()));
    let mut out = top.concat();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(&format!("{key} = {value}{eol}"));
    out.push_str(&tables.concat());
    out
}

/// The text of the player's `settings.toml` in the data folder; empty when there is none yet. A
/// file that is there and cannot be read is an error: it must not be taken for an empty one.
pub fn read(data: &Path) -> Result<String, String> {
    read_file(&data.join(FILE))
}

fn read_file(file: &Path) -> Result<String, String> {
    let say = |why: String| format!("{}: {why}", file.display());
    match std::fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| say("the file is not UTF-8 text".into())),
        Err(e) if e.kind() == ErrorKind::NotFound => match std::fs::read_link(file) {
            // The file is somewhere, on a drive that is not there now, say.
            Ok(to) => Err(say(format!("it leads to {}, which is not there", to.display()))),
            Err(_) => Ok(String::new()),
        },
        Err(e) => Err(say(e.to_string())),
    }
}

/// Writes these keys ([`set_key`]) into the player's `settings.toml` as it is now. Returns its new
/// text. A file that cannot be read is left alone.
pub fn change(data: &Path, keys: &[(&str, Option<&str>)]) -> Result<String, String> {
    let file = data.join(FILE);
    let mut text = read_file(&file)?;
    for (key, value) in keys {
        text = set_key(&text, key, *value);
    }
    std::fs::create_dir_all(data)
        .and_then(|()| {
            // A link stays, and the file that it leads to changes.
            let to = std::fs::canonicalize(&file).unwrap_or_else(|_| file.clone());
            write_whole(&to, text.as_bytes())
        })
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(text)
}

/// The part of a line before its comment.
fn code(line: &str) -> &str {
    line.split('#').next().unwrap_or("")
}

fn is_table(line: &str) -> bool {
    let code = code(line).trim();
    code.starts_with('[') && code.ends_with(']')
}

/// A `key = old` line with `value` for `old`; the spaces around it, a comment and the line's
/// ending stay.
fn with_value(line: &str, value: &str) -> String {
    let code = code(line);
    let start = code.find('=').map_or(code.len(), |i| i + 1);
    let old = code[start..].trim();
    if old.is_empty() {
        // Nothing between the `=` and the comment or the line's ending.
        let rest = line[start..].trim_start_matches([' ', '\t']);
        let gap = if rest.starts_with('#') { " " } else { "" };
        return format!("{} {value}{gap}{rest}", &line[..start]);
    }
    let from = start + code[start..].find(old).unwrap_or(0);
    format!("{}{value}{}", &line[..from], &line[from + old.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::parse;

    const HAND_WRITTEN: &str = "# My settings\n\nfps_limit=60   # quiet\nmy_own_key = 3\nthis line is wrong\n\tfov = 90\n# fov = 100\nmsaa = 4\n";

    #[test]
    fn only_the_value_changes() {
        assert_eq!(
            set_key(HAND_WRITTEN, "fps_limit", Some("144")),
            HAND_WRITTEN.replace("fps_limit=60   # quiet", "fps_limit=144   # quiet")
        );
        assert_eq!(
            set_key(HAND_WRITTEN, "fov", Some("75")),
            HAND_WRITTEN.replace("\tfov = 90", "\tfov = 75")
        );
    }

    #[test]
    fn taking_a_key_out_removes_its_line_only() {
        assert_eq!(
            set_key(HAND_WRITTEN, "fov", None),
            HAND_WRITTEN.replace("\tfov = 90\n", "")
        );
        assert_eq!(set_key(HAND_WRITTEN, "gyro", None), HAND_WRITTEN);
        assert_eq!(set_key("a = 1", "a", None), "");
    }

    #[test]
    fn a_missing_key_goes_to_the_end() {
        assert_eq!(set_key("", "pad", Some("on")), "pad = on\n");
        assert_eq!(
            set_key("fov = 90\n", "pad", Some("on")),
            "fov = 90\npad = on\n"
        );
        // A last line without an ending gets one first.
        assert_eq!(
            set_key("fov = 90", "pad", Some("on")),
            "fov = 90\npad = on\n"
        );
        // A key in a comment, or a longer or shorter name, is another key.
        assert_eq!(
            set_key("# pad = off\npads = 1\npa = 1\n", "pad", Some("on")),
            "# pad = off\npads = 1\npa = 1\npad = on\n"
        );
    }

    #[test]
    fn windows_line_endings_stay() {
        let text = "fov = 90 # wide\r\nmsaa = 4\r\n";
        assert_eq!(
            set_key(text, "fov", Some("75")),
            "fov = 75 # wide\r\nmsaa = 4\r\n"
        );
        assert_eq!(set_key(text, "fov", None), "msaa = 4\r\n");
        assert_eq!(
            set_key(text, "pad", Some("on")),
            format!("{text}pad = on\r\n")
        );
        assert_eq!(
            set_key("a = 1\r\nb = 2", "pad", Some("on")),
            "a = 1\r\nb = 2\r\npad = on\r\n"
        );
    }

    #[test]
    fn a_new_key_goes_before_the_first_table() {
        assert_eq!(
            set_key("msaa = 4\n[mine] # notes\nsmaa = 1\n", "fov", Some("75")),
            "msaa = 4\nfov = 75\n[mine] # notes\nsmaa = 1\n"
        );
        assert_eq!(set_key("[mine]\n", "fov", Some("75")), "fov = 75\n[mine]\n");
    }

    #[test]
    fn the_reader_gets_the_new_value_wherever_the_key_stands() {
        let default = parse("").0.fov;
        for (text, set, out) in [
            (
                "fov = 90\n[mine]\nmsaa = 4\n",
                "fov = 75\n[mine]\nmsaa = 4\n",
                "[mine]\nmsaa = 4\n",
            ),
            (
                "msaa = 4\n[mine]\nfov = 90 # wide\n",
                "msaa = 4\n[mine]\nfov = 75 # wide\n",
                "msaa = 4\n[mine]\n",
            ),
            (
                "fov = 90\n[mine]\nfov = 100\n[more]\nmsaa = 4\n",
                "fov = 90\n[mine]\nfov = 75\n[more]\nmsaa = 4\n",
                "[mine]\n[more]\nmsaa = 4\n",
            ),
        ] {
            assert_eq!(set_key(text, "fov", Some("75")), set);
            assert_eq!(parse(set).0.fov, 75, "{set}");
            assert_eq!(set_key(text, "fov", None), out);
            assert_eq!(parse(out).0.fov, default, "{out}");
        }
    }

    #[test]
    fn of_a_key_written_twice_the_last_one_counts() {
        let text = "fov = 90\nmsaa = 4\nfov = 100\n";
        assert_eq!(parse(text).0.fov, 100, "what the reader takes");
        let set = set_key(text, "fov", Some("75"));
        assert_eq!(set, "fov = 90\nmsaa = 4\nfov = 75\n");
        assert_eq!(parse(&set).0.fov, 75);
        // Taken out, neither may be left to count.
        assert_eq!(set_key(text, "fov", None), "msaa = 4\n");
    }

    #[test]
    fn a_key_without_a_value_gets_one() {
        assert_eq!(set_key("fov =\r\n", "fov", Some("75")), "fov = 75\r\n");
        assert_eq!(
            set_key("fov =  # wide\n", "fov", Some("75")),
            "fov = 75 # wide\n"
        );
        // The old value's quotes are part of it; a second `=` is too.
        assert_eq!(set_key("pad = \"on\"\n", "pad", Some("off")), "pad = off\n");
        assert_eq!(set_key("fov = 9 = 0\n", "fov", Some("75")), "fov = 75\n");
    }

    #[test]
    fn the_file_is_changed_as_it_is_on_the_disk() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("rs3");
        let file = data.join("settings.toml");
        assert_eq!(read(&data).unwrap(), "");
        // The folder and the file come with the first change.
        change(&data, &[("fov", Some("90")), ("gyro", None)]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fov = 90\n");
        std::fs::write(&file, HAND_WRITTEN).unwrap();
        let now = change(&data, &[("fps_limit", None), ("msaa", Some("8"))]).unwrap();
        let want = HAND_WRITTEN.replace("fps_limit=60   # quiet\n", "");
        assert_eq!(now, want.replace("msaa = 4", "msaa = 8"));
        assert_eq!(read(&data).unwrap(), now);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("settings.toml");
        let latin = b"# Einstellungen f\xfcr mich\nfov = 90\n";
        std::fs::write(&file, latin).unwrap();
        for e in [read(d.path()), change(d.path(), &[("fov", Some("75"))])] {
            assert!(e.unwrap_err().contains("not UTF-8"));
        }
        assert_eq!(std::fs::read(&file).unwrap(), latin);
        // Something that is no file.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(read(d.path()).is_err());
        assert!(change(d.path(), &[("fov", Some("75"))]).is_err());
        assert!(file.is_dir());
    }

    /// A player may keep the file elsewhere.
    #[cfg(unix)]
    #[test]
    fn a_link_to_the_file_stays_a_link() {
        let d = tempfile::tempdir().unwrap();
        let (real, link) = (d.path().join("real.toml"), d.path().join("settings.toml"));
        std::fs::write(&real, "fov = 90\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        change(d.path(), &[("fov", Some("75"))]).unwrap();
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "fov = 75\n");
        assert!(link.symlink_metadata().unwrap().is_symlink());
    }

    /// The file is on a drive that is not there now, say. It is not an empty file.
    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_nowhere_is_an_error_and_stays() {
        let d = tempfile::tempdir().unwrap();
        let (gone, link) = (d.path().join("gone/real.toml"), d.path().join("settings.toml"));
        std::os::unix::fs::symlink(&gone, &link).unwrap();
        let read = read(d.path());
        let changed = change(d.path(), &[("fov", Some("75"))]);
        for e in [read, changed] {
            let e = e.unwrap_err();
            assert!(e.contains(&gone.display().to_string()), "{e}");
        }
        assert_eq!(std::fs::read_link(&link).unwrap(), gone);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "nothing is written");
    }
}
