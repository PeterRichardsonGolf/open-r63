//! The lines of `[Engine.Input]` in a `user.ini`, and the bytes of that file. Everything that reads or
//! writes a `user.ini` goes through this, because the game writes the file in two forms.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use rs3_pad::Input;

const SECTION: &str = "Engine.Input";

/// The text of a `user.ini`, and whether it is UTF-16: the game writes that when a name has letters
/// that its code page lacks. Any other file is read byte for byte.
pub fn decoded(bytes: &[u8]) -> (String, bool) {
    if bytes.starts_with(&[0xff, 0xfe]) {
        (crate::setup::check::ini_text(bytes), true)
    } else {
        (bytes.iter().copied().map(char::from).collect(), false)
    }
}

/// The bytes of the file, as [`decoded`] found it.
pub fn encoded(text: &str, utf16: bool) -> Vec<u8> {
    if utf16 {
        [0xfe_ff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect()
    } else {
        text.chars().map(|c| c as u8).collect() // each of them was a byte
    }
}

/// The name of a key or of what it does. The game does not look at the case, so neither does this.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Name(String);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Self(s.trim().into())
    }
}

impl From<Input> for Name {
    fn from(i: Input) -> Self {
        Self(i.ini_name().into())
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Ord for Name {
    fn cmp(&self, other: &Self) -> Ordering {
        let lower = |s: &'_ Name| s.0.bytes().map(|b| b.to_ascii_lowercase()).collect::<Vec<_>>();
        if self.0 == other.0 { Ordering::Equal } else { lower(self).cmp(&lower(other)) }
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for Name {}

/// What each key does. A key that does nothing is not in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Binds(BTreeMap<Name, Name>);

impl Binds {
    pub fn get(&self, key: &Name) -> Option<&Name> {
        self.0.get(key)
    }

    pub fn set(&mut self, key: Name, action: Option<Name>) {
        match action.filter(|a| !a.0.is_empty()) {
            Some(a) => {
                self.0.insert(key, a);
            }
            None => {
                self.0.remove(&key);
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Name)> {
        self.0.iter()
    }

    /// The keys that do `action`, in the order of the game's numbers: the game itself uses the first.
    pub fn keys_of(&self, action: &Name) -> Vec<&Name> {
        let mut keys: Vec<&Name> = self.0.iter().filter(|(_, a)| *a == action).map(|(k, _)| k).collect();
        keys.sort_by_key(|k| number(k));
        keys
    }
}

/// The game's number of a key. One that we do not know comes last.
fn number(key: &Name) -> u16 {
    match Input::from_ini_name(&key.0) {
        Some(Input::Key(k)) => u16::from(k.codes().0),
        Some(Input::Mouse(n)) => [1, 2, 4, 5, 6][usize::from(n).min(4)],
        Some(Input::Wheel(up)) => if up { 0xEC } else { 0xED },
        None => u16::MAX,
    }
}

/// The key and what it does, for a line that binds a key.
fn bind(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with(';') || line.get(..8).is_some_and(|l| l.eq_ignore_ascii_case("Aliases[")) {
        return None;
    }
    line.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
}

/// Goes through `text` line by line, with each line's number and whether it is in the section.
fn lines(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut inside = false;
    text.split_inclusive('\n').map(move |raw| {
        if let Some(name) = raw.trim().strip_prefix('[') {
            inside = name.strip_suffix(']').is_some_and(|n| n.trim().eq_ignore_ascii_case(SECTION));
            return (raw, false);
        }
        (raw, inside)
    })
}

/// The binds in the text. When a key is there twice, the last line counts, as for the game.
pub fn binds(text: &str) -> Binds {
    let mut out = Binds::default();
    for (raw, inside) in lines(text) {
        if inside && let Some((k, v)) = bind(raw) {
            out.set(k.into(), Some(v.into()));
        }
    }
    out
}

/// The keys that do something else in `now` than in `then`, with what they do now.
pub fn changed_since(then: &Binds, now: &Binds) -> Vec<(Name, Option<Name>)> {
    let keys: std::collections::BTreeSet<&Name> = then.0.keys().chain(now.0.keys()).collect();
    keys.into_iter().filter(|k| then.get(k) != now.get(k)).map(|k| (k.clone(), now.get(k).cloned())).collect()
}

/// `text` with the binds `new`. Only the lines of keys that change are other ones; a key without a line
/// gets one at the end of the section, and a file without the section gets that.
pub fn with_binds(text: &str, new: &Binds) -> String {
    let old = binds(text);
    let changed = |k: &Name| old.get(k) != new.get(k);
    let value = |k: &Name| new.get(k).map_or("", Name::as_str);
    let mut out: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let mut at: BTreeMap<Name, usize> = BTreeMap::new();
    let mut end = None;
    for (i, (raw, inside)) in lines(text).enumerate() {
        let header = raw.trim().strip_prefix('[').and_then(|n| n.strip_suffix(']'));
        if header.is_some_and(|n| n.trim().eq_ignore_ascii_case(SECTION)) || (inside && !raw.trim().is_empty()) {
            end = Some(i);
        }
        if inside && let Some((k, _)) = bind(raw) {
            at.insert(k.into(), i);
        }
    }
    for (k, &i) in at.iter().filter(|(k, _)| changed(k)) {
        let raw = &out[i];
        let eol = &raw[raw.trim_end_matches(['\r', '\n']).len()..];
        out[i] = format!("{k}={}{eol}", value(k));
    }
    let eol = if text.split_inclusive('\n').next().is_some_and(|l| l.ends_with("\r\n")) { "\r\n" } else { "\n" };
    let added: String =
        new.iter().filter(|(k, _)| !at.contains_key(*k)).map(|(k, v)| format!("{k}={v}{eol}")).collect();
    if added.is_empty() {
        return out.concat();
    }
    let end = end.unwrap_or_else(|| {
        out.push(format!("[{SECTION}]{eol}"));
        out.len() - 1
    });
    // The line before may be the last of the file, without an ending.
    for line in &mut out[end.saturating_sub(1)..=end] {
        if !line.ends_with('\n') {
            line.push_str(eol);
        }
    }
    out.insert(end + 1, added);
    out.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Name {
        s.into()
    }

    const TEXT: &str = "[Engine.Player]\r\nR=x\r\n\r\n[Engine.Input]\r\nAliases[0]=(Command=\"a\",Alias=\"R\")\r\n\
                        R=Reload\r\nf5=\r\nT = Talk \r\n\r\n[Other]\r\nR=y\r\n";

    #[test]
    fn only_the_lines_of_the_section_are_binds() {
        let b = binds(TEXT);
        let all: Vec<(&str, &str)> = b.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(all, [("R", "Reload"), ("T", "Talk")]);
        assert_eq!(b.get(&n("r")), Some(&n("RELOAD")), "the case does not count");
        assert_eq!(binds("[Engine.Input]\nR=A\nR=B\nT=A\nT=\n"), binds("[Engine.Input]\nR=B\n"), "the last line counts");
        assert_eq!(binds("x=1\n"), Binds::default());
    }

    #[test]
    fn the_game_uses_the_lowest_number() {
        let b = binds("[Engine.Input]\nT=A\nJoy1=A\nMiddleMouse=A\nR=A\n");
        assert_eq!(b.keys_of(&n("a")), [&n("MiddleMouse"), &n("R"), &n("T"), &n("Joy1")]);
    }

    #[test]
    fn only_the_lines_that_change_are_written() {
        assert_eq!(with_binds(TEXT, &binds(TEXT)), TEXT);
        let mut b = binds(TEXT);
        b.set(n("R"), None);
        b.set(n("F5"), Some(n("Reload")));
        b.set(n("GreyStar"), Some(n("Talk")));
        assert_eq!(
            with_binds(TEXT, &b),
            TEXT.replace("R=Reload", "R=").replace("f5=", "f5=Reload").replace(" Talk \r\n", " Talk \r\nGreyStar=Talk\r\n")
        );
        // With two lines of a key the last is the one that counts.
        b = binds("[Engine.Input]\nR=A\nR=B\n");
        b.set(n("R"), Some(n("C")));
        assert_eq!(with_binds("[Engine.Input]\nR=A\nR=B\n", &b), "[Engine.Input]\nR=A\nR=C\n");
    }

    #[test]
    fn a_file_without_the_section_gets_one() {
        let mut b = Binds::default();
        assert_eq!(with_binds("a=1", &b), "a=1");
        b.set(n("R"), Some(n("Reload")));
        assert_eq!(with_binds("a=1", &b), "a=1\n[Engine.Input]\nR=Reload\n");
        assert_eq!(with_binds("[A]\r\na=1\r\n", &b), "[A]\r\na=1\r\n[Engine.Input]\r\nR=Reload\r\n");
        assert_eq!(with_binds("[A]\n[Engine.Input]", &b), "[A]\n[Engine.Input]\nR=Reload\n");
        assert_eq!(with_binds("", &b), "[Engine.Input]\nR=Reload\n");
    }

    #[test]
    fn both_forms_of_the_file_stay_what_they_are() {
        let mut b = binds(TEXT);
        b.set(n("R"), None);
        let wide = TEXT.replace("Talk", "Say \u{39b}\u{3ad}\u{3c9}");
        let bytes = encoded(&wide, true);
        assert_eq!(decoded(&bytes), (wide.clone(), true));
        assert_eq!(encoded(&with_binds(&wide, &b), true)[..2], [0xff, 0xfe]);
        let one_byte: Vec<u8> = b"[Engine.Input]\r\nR=Reload\r\n[A]\r\nName=Ren\xe9\r\n".to_vec();
        let (text, utf16) = decoded(&one_byte);
        assert!(!utf16);
        assert_eq!(encoded(&text, utf16), one_byte);
        let new = encoded(&with_binds(&text, &Binds::default()), utf16);
        assert_eq!(new, b"[Engine.Input]\r\nR=\r\n[A]\r\nName=Ren\xe9\r\n");
    }
}
