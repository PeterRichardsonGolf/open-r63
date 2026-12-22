//! Changes to one key of the player's `settings.toml` that leave the rest of the file as it is.
//! Lines are read as `crate::settings` reads them: `key = value`, with `#` starting a comment.

/// `text` with the top-level `key` set to `value` (written as given), or with `None` taken out.
/// Every other byte stays, a comment behind the value included.
///
/// The settings reader takes the last line of a key written twice, so that is the one that
/// changes; taking the key out removes every line of it. A key that is not there yet goes to the
/// end, or before the first `[table]`, since behind that header it would belong to the table.
pub fn set_key(text: &str, key: &str, value: Option<&str>) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let (top, tables) = lines.split_at(
        lines
            .iter()
            .position(|l| is_table(l))
            .unwrap_or(lines.len()),
    );
    let is_key = |line: &str| {
        code(line)
            .split_once('=')
            .is_some_and(|(k, _)| k.trim() == key)
    };
    let Some(value) = value else {
        return top
            .iter()
            .filter(|l| !is_key(l))
            .chain(tables)
            .copied()
            .collect();
    };
    let mut out = String::with_capacity(text.len() + key.len() + value.len() + 5);
    if let Some(at) = top.iter().rposition(|l| is_key(l)) {
        out.extend(top[..at].iter().copied());
        out.push_str(&with_value(top[at], value));
        out.extend(top[at + 1..].iter().copied());
    } else {
        let eol = if lines.first().is_some_and(|l| l.ends_with("\r\n")) {
            "\r\n"
        } else {
            "\n"
        };
        out.extend(top.iter().copied());
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(eol);
        }
        out.push_str(&format!("{key} = {value}{eol}"));
    }
    out.extend(tables.iter().copied());
    out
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
    use super::set_key;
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
    fn a_table_is_left_alone_and_new_keys_go_before_it() {
        let text = "msaa = 4\n[mine] # notes\nfov = 90\n[more]\nfov = 80\n";
        assert_eq!(
            set_key(text, "fov", Some("75")),
            "msaa = 4\nfov = 75\n[mine] # notes\nfov = 90\n[more]\nfov = 80\n"
        );
        assert_eq!(set_key(text, "fov", None), text);
        assert_eq!(set_key("[mine]\n", "fov", Some("75")), "fov = 75\n[mine]\n");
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
}
