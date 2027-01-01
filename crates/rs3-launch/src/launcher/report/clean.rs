//! Takes what is personal out of the text of a bug report: folders, the names of the user, the
//! computer and the player, addresses, passwords.
//!
//! In doubt a text goes. After the cleaning other code looks for the names again
//! ([`Private::finish`]): a file that still has one is not sent.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

/// What stands in the place of something personal, while the text is worked on. A name that is
/// also a word of a placeholder does no harm then.
mod mark {
    pub const USER: char = '\u{E000}';
    pub const HOST: char = '\u{E001}';
    pub const PLAYER: char = '\u{E002}';
    pub const HOME: char = '\u{E003}';
    pub const DATA: char = '\u{E004}';
    pub const GAME: char = '\u{E005}';
    pub const FOLDER: char = '\u{E006}';
    pub const FILE: char = '\u{E007}';
    pub const REMOVED: char = '\u{E008}';
    pub const ADDRESS: char = '\u{E009}';
    /// The dot between two numbers of a version of ours: with it they are no address.
    pub const DOT: char = '\u{E00A}';
    pub const ALL: [(char, &str); 11] = [
        (USER, "<user>"),
        (HOST, "<host>"),
        (PLAYER, "<player>"),
        (HOME, "<home>"),
        (DATA, "<data>"),
        (GAME, "<game>"),
        (FOLDER, "<folder>"),
        (FILE, "<file>"),
        (REMOVED, "<removed>"),
        (ADDRESS, "<address>"),
        (DOT, "."),
    ];
}
/// What stands for a value that is taken out.
pub(super) const REMOVED_WORD: &str = "<removed>";
use mark::{ADDRESS, DATA, DOT, FILE, FOLDER, GAME, HOME, HOST, PLAYER, REMOVED, USER};

/// What the cleaning knows beforehand.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub homes: Vec<String>,
    pub users: Vec<String>,
    pub computers: Vec<String>,
    pub players: Vec<String>,
    /// The player folder and the game folder.
    pub data: Vec<String>,
    pub game: Vec<String>,
}

impl Known {
    pub fn here(data: &Path, game: Option<&Path>) -> Self {
        let env = |keys: &[&str]| -> Vec<String> {
            let set = keys.iter().filter_map(std::env::var_os);
            set.map(|v| v.to_string_lossy().trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let mut known = Self {
            homes: env(&["HOME", "USERPROFILE"]),
            users: env(&["USER", "LOGNAME", "USERNAME"]),
            computers: env(&["COMPUTERNAME", "HOSTNAME", "USERDOMAIN"]),
            players: Vec::new(),
            data: ways_to(data),
            game: game.map(ways_to).unwrap_or_default(),
        };
        if let Ok(name) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
            known.computers.push(name.trim().to_string());
        }
        let (home, full) = account();
        known.homes.extend(home);
        known.users.extend(full);
        let real: Vec<String> = known.homes.iter().flat_map(|h| ways_to(Path::new(h))).collect();
        known.homes = real;
        let last = |h: &String| h.trim_end_matches(is_sep).rsplit(is_sep).next().map(str::to_string);
        let of_homes: Vec<String> = known.homes.iter().filter_map(last).collect();
        known.users.extend(of_homes);
        known
    }
}

/// A path as it was given and as the system resolves it.
fn ways_to(p: &Path) -> Vec<String> {
    let real = std::fs::canonicalize(p).ok();
    let all = std::iter::once(p.to_path_buf()).chain(real);
    let mut out: Vec<String> = all.map(|p| p.to_string_lossy().into_owned()).collect();
    for p in &mut out {
        // Windows resolves to `\\?\D:\x`.
        if let Some(plain) = p.strip_prefix(r"\\?\") {
            *p = plain.to_string();
        }
    }
    out.dedup();
    out
}

/// The home folder and the full name that the system has for the user.
#[cfg(unix)]
fn account() -> (Option<String>, Option<String>) {
    let text = |p: *const libc::c_char| {
        // SAFETY: `getpwuid_r` gives strings that end with a zero, or none. They are in `room`.
        (!p.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned())
    };
    let mut room: Vec<libc::c_char> = vec![0; 4096];
    let (home, full) = loop {
        // SAFETY: all zero is a record without strings.
        let mut user: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        // SAFETY: the record and the room are our own, and the room is as long as it says. No other
        // thread writes to them.
        let how = unsafe { libc::getpwuid_r(libc::getuid(), &mut user, room.as_mut_ptr(), room.len(), &mut found) };
        if how == libc::ERANGE && room.len() < 1 << 20 {
            room.resize(room.len() * 4, 0);
            continue;
        }
        break if how == 0 && !found.is_null() { (text(user.pw_dir), text(user.pw_gecos)) } else { (None, None) };
    };
    // Room and telephone follow after commas.
    (home, full.and_then(|f| f.split(',').next().map(str::to_string)))
}

/// The full name on Windows: of an account of a network or of Microsoft, else of one of this computer.
#[cfg(windows)]
fn account() -> (Option<String>, Option<String>) {
    #[link(name = "secur32")]
    unsafe extern "system" {
        fn GetUserNameExW(format: i32, name: *mut u16, len: *mut u32) -> u8;
    }
    #[link(name = "netapi32")]
    unsafe extern "system" {
        fn NetUserGetInfo(server: *const u16, user: *const u16, level: u32, out: *mut *mut UserInfo) -> u32;
        fn NetApiBufferFree(at: *mut UserInfo) -> u32;
    }
    /// `USER_INFO_10`.
    #[repr(C)]
    struct UserInfo {
        name: *const u16,
        comment: *const u16,
        user_comment: *const u16,
        full_name: *const u16,
    }
    const DISPLAY: i32 = 3;
    let mut name = [0u16; 512];
    let mut len = name.len() as u32;
    // SAFETY: the buffer is as long as `len` says; `len` is then the letters written.
    if unsafe { GetUserNameExW(DISPLAY, name.as_mut_ptr(), &mut len) } != 0 {
        return (None, Some(String::from_utf16_lossy(&name[..(len as usize).min(name.len())])));
    }
    let user: Vec<u16> = std::env::var("USERNAME").unwrap_or_default().encode_utf16().chain(Some(0)).collect();
    let mut info: *mut UserInfo = std::ptr::null_mut();
    // SAFETY: the name ends with a zero, no server is this computer, and `info` takes the address of a
    // record of level 10, which is read before it is given back. Its strings end with a zero.
    let full = unsafe {
        if NetUserGetInfo(std::ptr::null(), user.as_ptr(), 10, &mut info) != 0 || info.is_null() {
            return (None, None);
        }
        let at = (*info).full_name;
        let long = if at.is_null() { 0 } else { (0..512).take_while(|n| *at.add(*n) != 0).count() };
        let full = if long == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(at, long)) };
        NetApiBufferFree(info);
        full
    };
    (None, Some(full))
}

#[cfg(not(any(unix, windows)))]
fn account() -> (Option<String>, Option<String>) {
    (None, None)
}

/// Names that say nothing about a person or a computer. They stay outside of paths.
const COMMON: [&str; 34] = [
    "user", "users", "root", "deck", "admin", "administrator", "player", "game", "games", "guest", "home", "owner",
    "default", "public", "localhost", "localdomain", "steamdeck", "steam", "desktop", "laptop", "pc", "linux",
    "windows", "fedora", "ubuntu", "debian", "arch", "archlinux", "bazzite", "nobara", "johndoe", "unnamed", "none",
    "rs3",
];

/// A name to look for.
#[derive(Debug, Clone)]
struct Name {
    /// Small letters.
    words: Vec<Vec<char>>,
    /// A sign or a space stands between two of them: then any signs can.
    signs: bool,
    /// How many can: as many as it has itself there, and always a few.
    most: usize,
    /// Signs at its ends: `[`, `]`.
    before: Vec<char>,
    after: Vec<char>,
    /// All of it, without what is between the words.
    squeezed: String,
    mark: char,
    /// It counts inside a longer word too.
    inside: bool,
}

impl Name {
    fn new(text: &str, mark: char) -> Option<Self> {
        let text = composed(text);
        let sign = |c: &char| !c.is_alphanumeric() && !c.is_whitespace();
        let text: Vec<char> = text.trim().chars().filter(|c| !is_hidden(*c)).collect();
        let ahead: Vec<char> = text.iter().copied().take_while(sign).take(8).collect();
        let mut after: Vec<char> = text.iter().rev().copied().take_while(sign).take(8).collect();
        after.reverse();
        let within = &text[ahead.len()..text.len().saturating_sub(after.len()).max(ahead.len())];
        let gaps = within.split(|c| c.is_alphanumeric()).map(<[char]>::len);
        let gap = gaps.max().unwrap_or(0);
        let mut words: Vec<Vec<char>> = vec![Vec::new()];
        let mut before = ' ';
        for c in text {
            let next = c.is_uppercase() && before.is_lowercase()
                || c.is_ascii_digit() != before.is_ascii_digit() && before.is_alphanumeric();
            if next || !c.is_alphanumeric() {
                words.push(Vec::new());
            }
            if c.is_alphanumeric() {
                words.last_mut()?.push(small(c));
            }
            before = c;
        }
        words.retain(|w| !w.is_empty());
        let squeezed: String = words.iter().flatten().collect();
        let long = squeezed.chars().count();
        let foreign = !squeezed.is_ascii();
        let digits = squeezed.chars().all(|c| c.is_ascii_digit());
        if long == 0 || long < 2 && !foreign || COMMON.contains(&squeezed.as_str()) {
            return None;
        }
        Some(Self {
            words,
            signs: gap > 0,
            most: gap.clamp(FEW, MOST_SIGNS),
            before: ahead,
            after,
            squeezed,
            mark,
            inside: foreign || long >= 4 && !digits,
        })
    }

    /// Where the name ends that starts at `i`.
    fn at(&self, line: &[char], i: usize) -> Option<usize> {
        let mut at = i;
        for (n, word) in self.words.iter().enumerate() {
            if n > 0 {
                at = between(line, at, self.signs, self.most);
            }
            for c in word {
                at = same(line, at, *c)?;
            }
        }
        let alone = |c: Option<&char>| !c.is_some_and(|c| c.is_alphanumeric());
        let fits = self.inside || alone(i.checked_sub(1).and_then(|b| line.get(b))) && alone(line.get(at));
        fits.then_some(at)
    }
}

/// So many signs can stand between two words of any name.
const FEW: usize = 3;
/// And no more than so many, also when the name has more.
const MOST_SIGNS: usize = 16;

/// Past what may stand between two words of a name: up to `most` signs, with `any` of any kind.
fn between(line: &[char], mut at: usize, any: bool, most: usize) -> usize {
    for _ in 0..most {
        if line.get(at..at + 3) == Some(&['%', '2', '0']) {
            at += 3;
        } else if line.get(at).is_some_and(|c| parts(*c, any)) {
            at += 1;
        }
    }
    at
}

/// Past `c` in any case, or past what a wrong character set made of it.
fn same(line: &[char], at: usize, c: char) -> Option<usize> {
    let have = *line.get(at)?;
    if small(have) == c {
        return Some(at + 1);
    }
    if c.is_ascii() {
        return None;
    }
    if have == '\u{FFFD}' {
        // No more of them than the letter has bytes: a long run is not counted at each of its signs.
        return Some(at + line[at..].iter().take(c.len_utf8()).take_while(|c| **c == '\u{FFFD}').count());
    }
    if have == '?' || have == '_' {
        return Some(at + 1);
    }
    // Its bytes, each taken for a letter.
    for c in std::iter::once(c).chain(c.to_uppercase()) {
        let mut bytes = [0; 4];
        let bytes = c.encode_utf8(&mut bytes).as_bytes();
        if line.get(at..at + bytes.len()).is_some_and(|l| l.iter().zip(bytes).all(|(l, b)| *l == char::from(*b))) {
            return Some(at + bytes.len());
        }
    }
    None
}

/// Whether `c` can stand between two words of a name.
fn parts(c: char, any: bool) -> bool {
    " _-.+\u{a0}'".contains(c) || any && is_sign(c)
}

fn small(c: char) -> char {
    match c {
        // At the end of a word this letter has a look of its own.
        'ς' => 'σ',
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

/// The text in small letters, each accent with its letter.
fn folded(text: &str) -> String {
    // Some letters become two signs: a letter and its accent.
    composed(&text.chars().flat_map(char::to_lowercase).map(small).collect::<String>())
}

fn is_sign(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_control() && !is_mark(c)
}

/// Letters and what they are with an accent that is written as a sign of its own after them.
const ACCENTS: [(char, &str); 12] = [
    ('\u{300}', "aàeèiìnǹoòuù"),
    ('\u{301}', "aácćeéiílĺnńoórŕsśuúyýzź"),
    ('\u{302}', "aâcĉeêgĝhĥiîjĵoôsŝuûwŵyŷ"),
    ('\u{303}', "aãiĩnñoõuũ"),
    ('\u{304}', "aāeēiīoōuū"),
    ('\u{306}', "aăeĕgğiĭoŏuŭий"),
    ('\u{307}', "cċeėgġzż"),
    ('\u{308}', "aäeëiïoöuüyÿеё"),
    ('\u{30a}', "aåuů"),
    ('\u{30b}', "oőuű"),
    ('\u{30c}', "cčdďeěgǧnňrřsštťzž"),
    ('\u{328}', "aąeęiįuų"),
];
const CEDILLA: (char, &str) = ('\u{327}', "cçgģkķlļnņrŗsştţ");

fn is_accent(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// The text with each letter and its accent as one letter. An accent that is not known goes.
fn composed(text: &str) -> String {
    if !text.contains(is_accent) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !is_accent(c) {
            out.push(c);
            continue;
        }
        let all = ACCENTS.iter().chain([&CEDILLA]).find(|(a, _)| *a == c).map_or("", |(_, all)| all);
        let Some(last) = out.chars().last() else { continue };
        let mut pairs = all.chars();
        while let (Some(plain), Some(with)) = (pairs.next(), pairs.next()) {
            if plain == small(last) {
                out.pop();
                if last == plain { out.push(with) } else { out.extend(with.to_uppercase()) }
                break;
            }
        }
    }
    out
}

fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

/// Signs that are not seen and that would hide a name.
fn is_hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}')
}

/// Endings of the game's files, of libraries and of source files: people do not name those after
/// themselves. A path outside of the known folders keeps the name of such a file.
const KEPT: [&str; 19] = [
    "u", "utx", "uax", "usx", "ukx", "umx", "rsm", "int", "mod", "dll", "exe", "so", "rs", "tga", "dds", "bik",
    "tpt", "tph", "asi",
];
/// Endings below a `Save` folder. The names there are the player's.
const SAVED: [&str; 8] = ["ini", "pln", "cmp", "prf", "sav", "txt", "bak", "tmp"];

/// What must not be in a report.
pub struct Private {
    names: Vec<Name>,
    /// For the second look: the names that only count as a word of their own, and by the start of
    /// each name of more than one word, up to one of them, what comes after that.
    alone: HashSet<String>,
    parted: HashMap<String, Vec<Parted>>,
    /// Known folders, the longest first.
    roots: Vec<(Vec<char>, char)>,
    /// Home folders as the second look wants them.
    homes: Vec<String>,
    /// The player folder and the game folder, the same way.
    others: Vec<String>,
    /// One of all these has a letter that is not in ASCII.
    other_letters: bool,
}

/// What comes after the start of a name, and after how many bytes of it signs can stand: of any kind
/// or not, and how many.
#[derive(Debug)]
struct Parted {
    rest: String,
    ends: Vec<usize>,
    any: bool,
    most: usize,
}

impl Private {
    pub fn new(known: &Known) -> Self {
        let mut names: Vec<Name> = Vec::new();
        for (all, mark) in [(&known.users, USER), (&known.computers, HOST), (&known.players, PLAYER)] {
            for text in all {
                names.extend(Name::new(text, mark));
                if mark == HOST {
                    // `tower.lan`
                    names.extend(text.split('.').next().and_then(|t| Name::new(t, mark)));
                }
                if mark == USER {
                    let parts = text.split([' ', '.', '_', '-']).filter(|p| p.chars().count() > 2 || !p.is_ascii());
                    names.extend(parts.filter_map(|p| Name::new(p, mark)));
                }
            }
        }
        names.sort_by_key(|n| std::cmp::Reverse(n.squeezed.chars().count()));
        names.dedup_by(|a, b| a.squeezed == b.squeezed && a.words == b.words);

        let trimmed = |p: &String| p.trim_end_matches(is_sep).to_string();
        // Of a folder like `/` or `D:\` nothing is known.
        let deep = |p: &String| p.split(is_sep).filter(|c| !c.is_empty() && !c.ends_with(':')).count() > 0;
        let homes: Vec<String> = known.homes.iter().map(trimmed).filter(deep).collect();
        let mut roots: Vec<(Vec<char>, char)> = Vec::new();
        for (all, mark) in [(&known.data, DATA), (&known.game, GAME)] {
            for root in all.iter().map(trimmed).filter(deep) {
                for home in &homes {
                    // As the launcher's log and the crash report have it.
                    if let Some(rest) = root.get(home.len()..).filter(|r| r.starts_with(is_sep) && root.starts_with(home.as_str())) {
                        roots.push((std::iter::once(HOME).chain(rest.chars()).collect(), mark));
                    }
                }
                roots.push((root.chars().collect(), mark));
            }
        }
        let others = known.data.iter().chain(&known.game).map(trimmed).filter(deep).map(|r| one_slash(&folded(&r))).collect();
        // Where the game believes to be.
        roots.push((r"C:\RS3".chars().collect(), GAME));
        roots.extend(homes.iter().map(|h| (h.chars().collect(), HOME)));
        roots.sort_by_key(|(r, _)| std::cmp::Reverse(r.len()));
        let homes = homes.iter().map(|h| one_slash(&folded(h))).collect();

        let alone = names.iter().filter(|n| !n.inside).map(|n| n.squeezed.clone()).collect();
        let mut parted: HashMap<String, Vec<Parted>> = HashMap::new();
        for n in &names {
            let ends = n.words.iter().scan(0, |at, w| {
                *at += w.iter().map(|c| c.len_utf8()).sum::<usize>();
                Some(*at)
            });
            let ends: Vec<usize> = ends.collect();
            for (i, end) in ends[..ends.len() - 1].iter().enumerate() {
                let (start, rest) = n.squeezed.split_at(*end);
                let ends = ends[i + 1..].iter().map(|e| e - end).collect();
                parted.entry(start.into()).or_default().push(Parted { rest: rest.into(), ends, any: n.signs, most: n.most });
            }
        }
        let all = [&known.homes, &known.users, &known.computers, &known.players, &known.data, &known.game];
        let other_letters = all.into_iter().flatten().any(|n| !n.is_ascii());
        Self { names, alone, parted, roots, homes, others, other_letters }
    }

    /// Whether a known name or folder has a letter that each character set writes in its own way.
    pub fn has_other_letters(&self) -> bool {
        self.other_letters
    }

    /// The text without what is personal; `None` when some of it may still be there.
    pub fn text(&self, text: &str) -> Option<String> {
        self.finish(&self.mark(text))
    }

    /// [`Self::text`] for what this program writes about the driver and the system. Four numbers in it
    /// are a version there; in any other text they are an address.
    pub fn ours(&self, text: &str) -> Option<String> {
        self.finish(&self.mark_ours(text))
    }

    /// A JSON document that this program wrote: the fields that are known, cleaned.
    pub fn json(&self, v: &Value) -> Option<String> {
        self.finish(&super::known::known(v, self).to_string())
    }

    /// [`Self::mark`] for the value of this field.
    pub(super) fn mark_field(&self, field: &str, text: &str) -> String {
        if field == "driver" { self.mark_ours(text) } else { self.mark(text) }
    }

    /// The text with marks in the places of what is personal.
    pub(super) fn mark(&self, text: &str) -> String {
        self.mark_plain(&plain(text))
    }

    pub(super) fn mark_ours(&self, text: &str) -> String {
        self.mark_plain(&versions(&plain(text)))
    }

    /// [`Self::mark`] for a text that can have marks of ours in it: it was made of [`plain`] ones.
    pub(super) fn mark_plain(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let line: Vec<char> = without_command_line(&plain_signs(line)).chars().collect();
            let line = without_saves(&self.without_paths(&line));
            let line = without_addresses(&without_values(&line));
            out.extend(self.without_names(line));
        }
        out
    }

    /// The end of a known folder that starts at `i`, and its mark.
    fn root_at(&self, line: &[char], i: usize) -> Option<(usize, char)> {
        // Not in the middle of a run of slashes: each would be counted again and again.
        if is_sep(*line.get(i)?) && i > 0 && is_sep(line[i - 1]) {
            return None;
        }
        self.roots.iter().find_map(|(root, mark)| {
            let mut at = i;
            let mut parts = root.iter().peekable();
            while let Some(c) = parts.next() {
                if is_sep(*c) {
                    while parts.next_if(|c| is_sep(**c)).is_some() {}
                    let run = seps(line, at);
                    if run == 0 {
                        return None;
                    }
                    at += run;
                } else if line.get(at).is_some_and(|have| small(*have) == small(*c)) {
                    at += 1;
                } else {
                    return None;
                }
            }
            // Not the start of a longer name. After a space the name can go on.
            let ends = match line.get(at) {
                Some(c) => !(c.is_alphanumeric() || "_-. ~+&".contains(*c)),
                None => true,
            };
            ends.then_some((at, *mark))
        })
    }

    fn without_paths(&self, line: &[char]) -> Vec<char> {
        let mut out: Vec<char> = Vec::with_capacity(line.len());
        let mut i = 0;
        while i < line.len() {
            if let Some((end, kept)) = web_address(line, i) {
                out.extend(kept);
                i = end;
                continue;
            }
            match self.root_at(line, i) {
                Some((end, HOME)) if seps(line, end) == 0 => {
                    out.push(HOME);
                    i = end;
                    continue;
                }
                Some((end, mark)) if mark != HOME => {
                    out.push(mark);
                    // What is below stays, up to where another path can start.
                    let more = line[end..].iter().take_while(|c| !c.is_whitespace() && !"\"'`?".contains(**c)).count();
                    i = end;
                    while i < end + more {
                        let (next, kept) = short_name(line, i).unwrap_or_else(|| (i + 1, vec![line[i]]));
                        out.extend(kept);
                        i = next;
                    }
                    continue;
                }
                None if !path_starts(line, i) => {
                    if let Some((end, kept)) = short_name(line, i) {
                        out.extend(kept);
                        i = end;
                        continue;
                    }
                    out.push(line[i]);
                    i += 1;
                    continue;
                }
                _ => {}
            }
            let end = self.path_end(line, i);
            let (short, used) = shortened(&line[i..end]);
            out.extend(short);
            i += used;
        }
        out
    }

    /// Where a path that starts at `i` ends at the latest. In a text without quotes that is not to
    /// be seen: folders can have spaces.
    fn path_end(&self, line: &[char], i: usize) -> usize {
        let quote = i.checked_sub(1).map(|b| line[b]).filter(|c| "\"'`".contains(*c));
        for at in i..line.len() {
            let next = line.get(at + 1);
            let ends = match (line[at], quote) {
                (c, Some(q)) => c == q && (q == '"' || !next.is_some_and(|n| n.is_alphanumeric())),
                ('"', None) => true,
                (':', None) => next.is_none_or(|n| n.is_whitespace()),
                (c, None) if c.is_whitespace() => {
                    path_starts(line, at + 1) || self.root_at(line, at + 1).is_some() || web_address(line, at + 1).is_some()
                }
                _ => false,
            };
            if ends && at > i {
                return at;
            }
        }
        line.len()
    }

    fn without_names(&self, mut line: Vec<char>) -> Vec<char> {
        let mut low: Vec<char> = line.iter().map(|c| small(*c)).collect();
        for name in &self.names {
            let first = name.words[0][0];
            // Most places are no start, and most names are in no line: a quick look first.
            let next = |from: usize| {
                let mut may = (from..line.len()).filter(|i| !first.is_ascii() || low[*i] == first);
                may.find_map(|i| Some((i, name.at(&line, i)?)))
            };
            let Some(mut found) = next(0) else { continue };
            let mut out: Vec<char> = Vec::with_capacity(line.len());
            let mut from = 0;
            loop {
                let (at, end) = found;
                out.extend(&line[from..at]);
                // The signs at its ends are a part of it.
                if out.ends_with(&name.before) {
                    out.truncate(out.len() - name.before.len());
                }
                out.push(name.mark);
                from = end + if line[end..].starts_with(&name.after) { name.after.len() } else { 0 };
                match next(from) {
                    Some(f) => found = f,
                    None => break,
                }
            }
            out.extend(&line[from..]);
            line = out;
            low = line.iter().map(|c| small(*c)).collect();
        }
        line
    }

    /// Looks again, another way, and puts words in the places of the marks.
    pub(super) fn finish(&self, marked: &str) -> Option<String> {
        if !self.is_clean(marked) || marked.contains('%') && !self.is_clean(&decoded_between_marks(marked)) {
            return None;
        }
        let mut out = marked.to_string();
        for (m, word) in mark::ALL {
            if out.contains(m) {
                out = out.replace(m, word);
            }
        }
        Some(out)
    }

    fn is_clean(&self, marked: &str) -> bool {
        let low = folded(marked).replace(is_hidden, "");
        let paths = one_slash(&low);
        if self.homes.iter().any(|h| paths.contains(h.as_str())) {
            return false;
        }
        // Only as a whole path: `/games` can also be the end of another one.
        let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || "_-.~".contains(c) || is_mark(c));
        let mut others = self.others.iter().flat_map(|o| paths.match_indices(o.as_str()));
        if others.any(|(at, o)| edge(paths[..at].chars().last()) && edge(paths[at + o.len()..].chars().next())) {
            return false;
        }
        for folder in ["home", "users", "documents and settings", "run/media", "run/user"] {
            let folder = format!("/{folder}/");
            let mut found = paths.match_indices(&folder);
            if found.any(|(at, f)| paths[at + f.len()..].starts_with(char::is_alphanumeric) && !is_below(&paths[..at])) {
                return false;
            }
        }
        // Without what is between words: a long name is not there by chance.
        let squeezed: String = low.chars().filter(|c| c.is_alphanumeric() || *c == '\n' || is_mark(*c)).collect();
        let long = |n: &Name| {
            let name = n.squeezed.as_str();
            n.inside && (low.contains(name) || name.chars().count() >= 7 && squeezed.contains(name))
        };
        !self.names.iter().any(long) && !self.has_words(&low)
    }

    /// Whether a name stands there as words of their own, with signs between them or not.
    fn has_words(&self, low: &str) -> bool {
        let mut at = 0;
        while let Some(start) = low[at..].find(char::is_alphanumeric).map(|n| at + n) {
            let long = |from: usize| low[from..].find(|c: char| !c.is_alphanumeric()).unwrap_or(low.len() - from);
            let end = start + long(start);
            let word = &low[start..end];
            if self.alone.contains(word) {
                return true;
            }
            for name in self.parted.get(word).into_iter().flatten() {
                // How much of the rest was found, and up to where.
                let (mut found, mut from) = (0, end);
                loop {
                    let signs = low[from..].chars().take(name.most + 1).take_while(|c| parts(*c, name.any));
                    let (n, bytes) = signs.fold((0, 0), |(n, bytes), c| (n + 1, bytes + c.len_utf8()));
                    let next = &low[from + bytes..][..long(from + bytes)];
                    if n > name.most || next.is_empty() || !name.rest[found..].starts_with(next) {
                        break;
                    }
                    found += next.len();
                    from += bytes + next.len();
                    if found == name.rest.len() {
                        return true;
                    }
                    if !name.ends.contains(&found) {
                        break;
                    }
                }
            }
            at = end;
        }
        false
    }
}

/// Every number that Steam can give to a person's account.
const STEAM_IDS: std::ops::RangeInclusive<u64> = 76_561_197_960_265_728..=76_561_202_255_233_023;

/// So far back [`is_below`] looks for the start of a path.
const FAR: usize = 1000;

/// Whether a path goes on here that is no home folder's: one in a web address, or below the player
/// folder or the game folder. `before` is what stands before the slash, with one `/` for each run. Of a
/// path that is very long nothing is said: to go back to its start from each of its folders takes long.
fn is_below(before: &str) -> bool {
    let near = before.char_indices().rev().nth(FAR).map_or(0, |(at, _)| at);
    let (far, before) = (near > 0, &before[near..]);
    let start = before.rfind(|c: char| c.is_whitespace() || "\"'`,;()[]{}<>|=?&#".contains(c));
    if far && start.is_none() {
        return false;
    }
    let path = start.map_or(before, |at| &before[at..]).trim_start_matches(|c| !char::is_alphanumeric(c) && !is_mark(c) && !is_sep(c));
    let web = ["https:/", "http:/"].iter().find_map(|s| path.strip_prefix(s));
    if let Some(rest) = web {
        let (host, port) = rest.split_once(':').unwrap_or((rest, "1"));
        let port = port.split('/').next().unwrap_or_default();
        return host.starts_with(char::is_alphanumeric)
            && rest.matches(':').count() < 2
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit());
    }
    let below = path.strip_prefix([DATA, GAME]);
    below.is_some_and(|rest| (rest.is_empty() || rest.starts_with('/')) && !rest.contains(':'))
}

/// The text without our marks and without what would hide a name.
fn without_marks(text: &str) -> String {
    composed(text).chars().filter(|c| !is_hidden(*c) && !is_mark(*c)).collect()
}

/// [`without_marks`], and the words that stand for marks become those.
pub(super) fn plain(text: &str) -> String {
    let mut text = without_marks(text);
    if text.contains('<') {
        for (m, word) in mark::ALL {
            if word.starts_with('<') {
                text = text.replace(word, m.encode_utf8(&mut [0; 4]));
            }
        }
    }
    text
}

/// The text with the dots between its numbers as those of versions.
pub(super) fn versions(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| all.get(i)).is_some_and(char::is_ascii_digit);
    let one = |(i, c): (usize, &char)| if *c == '.' && digit(i.checked_sub(1)) && digit(Some(i + 1)) { DOT } else { *c };
    all.iter().enumerate().map(one).collect()
}

fn is_mark(c: char) -> bool {
    mark::ALL.iter().any(|(m, _)| *m == c)
}

/// In small letters, with one `/` for each run of slashes.
fn one_slash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match is_sep(c) {
            true if out.ends_with('/') => {}
            true => out.push('/'),
            false => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// `%41` and the like as what they stand for.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let two = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match two.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) if bytes[i] == b'%' => {
                out.push(b);
                i += 3;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// [`decoded`], but no mark comes out of it that was not in the text.
fn decoded_between_marks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(is_mark) {
        let own = piece.chars().last().filter(|c| is_mark(*c));
        out += &without_marks(&decoded(piece));
        out.extend(own);
    }
    out
}

/// The line with what is written as `%2F` as the sign itself, when a path or a mail address can be in it.
fn plain_signs(line: &str) -> std::borrow::Cow<'_, str> {
    let low = |w: &[u8]| matches!(w, [b'%', b'2', b'f' | b'F'] | [b'%', b'5', b'c' | b'C'] | [b'%', b'4', b'0']);
    if !line.as_bytes().windows(3).any(low) {
        return line.into();
    }
    decoded_between_marks(line).chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().into()
}

/// The options of the game that can go in; of the others nobody knows what is in them.
const OPTIONS: [&str; 8] = ["-nosound", "-log", "-window", "-windowed", "-fullscreen", "-nointro", "-nosplash", "-safe"];
/// These have a number as their value.
const WITH_NUMBER: [&str; 4] = ["-resx", "-resy", "resx", "resy"];

/// A command line of the game with only what is known.
pub(super) fn arguments(all: &[&str]) -> Vec<String> {
    let known = |a: &&str| {
        let low = a.to_ascii_lowercase();
        let number = |v: &str| v.len() < 6 && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
        OPTIONS.contains(&low.as_str()) || low.split_once('=').is_some_and(|(k, v)| WITH_NUMBER.contains(&k) && number(v))
    };
    all.iter().map(|a| if known(a) { a.to_string() } else { REMOVED_WORD.to_string() }).collect()
}

/// `Init: Command line: -nosound`, as the game writes it.
fn without_command_line(line: &str) -> std::borrow::Cow<'_, str> {
    const START: &str = "command line:";
    let Some(at) = line.to_ascii_lowercase().find(START) else {
        return line.into();
    };
    let (head, rest) = line.split_at(at + START.len());
    let args: Vec<&str> = rest.split_whitespace().collect();
    if args.is_empty() { line.into() } else { format!("{head} {}", arguments(&args).join(" ")).into() }
}

/// A word like `SAMFOX~1` or `SAMFOX~1.DOM` at `i`, which Windows makes of a longer name: its end, and
/// what is kept. An ending stays only when it is that of a file: else it is a piece of the name.
fn short_name(line: &[char], i: usize) -> Option<(usize, Vec<char>)> {
    let part = |c: char| c.is_alphanumeric() || "_-$~".contains(c);
    if !line[i].is_alphanumeric() || i > 0 && part(line[i - 1]) {
        return None;
    }
    let long = line[i..].iter().take_while(|c| part(**c)).count();
    let word = &line[i..i + long];
    let tilde = word.iter().rposition(|c| *c == '~')?;
    let short = tilde > 0 && tilde + 1 < word.len() && word[tilde + 1..].iter().all(char::is_ascii_digit);
    if !short {
        return None;
    }
    let mut end = i + long;
    if line.get(end) == Some(&'.') {
        let ending = line[end + 1..].iter().take_while(|c| part(**c)).count();
        let word: String = line[end + 1..end + 1 + ending].iter().map(char::to_ascii_lowercase).collect();
        let of_file = [&KEPT[..], &SAVED, &["log", "dmp", "csv", "png", "zip"]].concat().contains(&word.as_str());
        if (1..=3).contains(&ending) && !of_file {
            end += 1 + ending;
        }
    }
    Some((end, vec![FILE]))
}

/// How many slashes stand at `i`.
fn seps(line: &[char], i: usize) -> usize {
    line.get(i..).map_or(0, |l| l.iter().take_while(|c| is_sep(**c)).count())
}

/// Whether a path from a root starts at `i`.
fn path_starts(line: &[char], i: usize) -> bool {
    let Some(&c) = line.get(i) else { return false };
    let before = i.checked_sub(1).map(|b| line[b]);
    if is_sep(c) && before.is_some_and(is_sep) {
        return false;
    }
    // In the middle of a word or of a path a slash only parts two names.
    let inside = |b: char| b.is_alphanumeric() || "_-.)]}~".contains(b) || is_sep(b) || is_mark(b);
    let starts = !before.is_some_and(inside);
    let run = seps(line, i);
    let after = line.get(i + run);
    match c {
        HOME => run_after(line, i + 1),
        '~' if starts => {
            let name = line[i + 1..].iter().take_while(|c| c.is_alphanumeric() || "_-.".contains(**c)).count();
            line.get(i + 1).is_some_and(|c| c.is_alphabetic() || is_sep(*c)) && run_after(line, i + 1 + name)
        }
        '\\' if starts && run == 1 => {
            // `\n` is no folder.
            let name = line[i + 1..].iter().take_while(|c| !is_sep(**c) && !"\"':".contains(**c)).count();
            name > 1 && run_after(line, i + 1 + name)
        }
        _ if run > 0 => starts && after.is_some_and(|a| !a.is_whitespace()),
        _ if c.is_ascii_alphabetic() => {
            line.get(i + 1) == Some(&':') && run_after(line, i + 2) && !before.is_some_and(char::is_alphanumeric)
        }
        _ => false,
    }
}

fn run_after(line: &[char], i: usize) -> bool {
    seps(line, i) > 0
}

/// A web address at `i`: its end, and what is kept of it.
fn web_address(line: &[char], i: usize) -> Option<(usize, Vec<char>)> {
    if !matches!(line.get(i), Some('h' | 'H')) || i > 0 && line[i - 1].is_alphanumeric() {
        return None;
    }
    let start = ["https://", "http://"].into_iter().find(|s| {
        let have = line[i..].iter().map(|c| c.to_ascii_lowercase());
        have.take(s.len()).eq(s.chars())
    })?;
    let rest = &line[i..];
    let end = rest.iter().position(|c| c.is_whitespace() || "\"'<>`)".contains(*c)).unwrap_or(rest.len());
    let query = rest[..end].iter().position(|c| *c == '?').unwrap_or(end);
    let host = rest[start.len()..query].iter().position(|c| is_sep(*c)).map_or(query, |h| start.len() + h);
    let mut kept: Vec<char> = start.chars().collect();
    match rest[start.len()..host].contains(&'@') {
        true => kept.push(ADDRESS),
        false => kept.extend(&rest[start.len()..query]),
    }
    Some((i + end, kept))
}

/// Where a word ends in which a file's name is.
fn word_end(text: &[char]) -> usize {
    text.iter().position(|c| c.is_whitespace() || "?\"'`<>|*,;:()[]{}".contains(*c)).unwrap_or(text.len())
}

/// A path as `<folder>/name.ext`, and how much of the text that takes the place of.
fn shortened(path: &[char]) -> (Vec<char>, usize) {
    let last = path.iter().rposition(|c| is_sep(*c)).map_or(0, |at| at + 1);
    let name = &path[last..];
    let word = &name[..word_end(name)];
    let ending = |w: &[char]| -> Option<String> {
        let dot = w.iter().rposition(|c| *c == '.')?;
        let e: String = w[dot + 1..].iter().map(|c| c.to_ascii_lowercase()).collect();
        (e == "ini" || KEPT.contains(&e.as_str())).then_some(e)
    };
    let mut out = vec![FOLDER];
    // The player can name an `.ini`, and a short name with `~` is made of a long one.
    if let Some(e) = ending(word).filter(|e| e != "ini" && word[0] != '.' && !word.contains(&'~')) {
        out.extend(if e == "rs" { of_source(&path[..last]) } else { vec!['/'] });
        out.extend(word);
        return (out, last + word.len());
    }
    // A name with spaces: only its ending stays.
    let mut from = 0;
    while let Some(dot) = name[from..].iter().position(|c| *c == '.') {
        let at = from + dot;
        let end = at + 1 + name[at + 1..].iter().take_while(|c| c.is_alphanumeric()).count();
        if let Some(e) = ending(&name[at..end]) {
            out.extend(['/', FILE, '.']);
            out.extend(e.chars());
            return (out, last + end);
        }
        from = at + 1;
    }
    (out, path.len())
}

/// The folders of a source file that a panic names: those from our tree or a library's on.
fn of_source(folders: &[char]) -> Vec<char> {
    let folders: String = folders.iter().collect();
    let parts: Vec<&str> = folders.split(is_sep).filter(|p| !p.is_empty()).collect();
    let from = parts.iter().rposition(|p| ["crates", "library"].contains(p));
    // `registry/src/<index>/<crate>/src/`
    let registry = parts.windows(2).rposition(|p| p == ["registry", "src"]).map(|at| at + 3);
    let mut out = vec!['/'];
    for part in from.or(registry).and_then(|at| parts.get(at..)).unwrap_or_default() {
        out.extend(part.chars());
        out.push('/');
    }
    out
}

/// The player named what is below a `Save` folder: only the ending of a file stays.
fn without_saves(line: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        let save = line.get(i..i + 4).is_some_and(|w| w.iter().map(|c| small(*c)).eq("save".chars()));
        let starts = i == 0 || !line[i - 1].is_alphanumeric();
        out.push(line[i]);
        i += 1;
        if !save || !starts {
            continue;
        }
        // Only here: counted at every sign, the time for a run of slashes would grow with its square.
        let run = seps(line, i + 3);
        if run == 0 {
            continue;
        }
        out.extend(&line[i..i + 3 + run]);
        i += 3 + run;
        let end = line[i..].iter().position(|c| "\"?:\t".contains(*c)).map_or(line.len(), |e| i + e);
        if end == i {
            continue;
        }
        let name = line[i..end].iter().rposition(|c| is_sep(*c)).map_or(i, |at| i + at + 1);
        out.push(FILE);
        if let Some(dot) = line[name..end].iter().position(|c| *c == '.') {
            let e = &line[name + dot + 1..end];
            let e = e.iter().take_while(|c| c.is_ascii_alphanumeric());
            let e: String = e.map(char::to_ascii_lowercase).collect();
            if SAVED.contains(&e.as_str()) {
                out.push('.');
                out.extend(e.chars());
            }
        }
        i = end;
    }
    out
}

/// A key whose value goes.
struct Says {
    /// At `|` a `-`, a `_` or a space can stand.
    key: &'static str,
    /// Also when it ends a longer word.
    inside: bool,
    /// Also with `:` after it.
    colon: bool,
    /// The value goes on to the end of the line.
    all: bool,
    mark: char,
}

const fn says(key: &'static str, inside: bool, colon: bool, mark: char) -> Says {
    Says { key, inside, colon, all: false, mark }
}

const VALUES: [Says; 18] = [
    says("name", false, false, PLAYER),
    says("character|name", false, true, PLAYER),
    says("player|name", false, true, PLAYER),
    says("login", false, true, PLAYER),
    says("user", false, false, USER),
    says("user|name", false, true, USER),
    says("host", false, false, HOST),
    says("host|name", true, true, HOST),
    says("computer|name", true, true, HOST),
    says("server", false, false, HOST),
    says("server|name", true, true, HOST),
    says("game|name", true, false, REMOVED),
    Says { key: "password", inside: true, colon: true, all: true, mark: REMOVED },
    Says { key: "passwd", inside: true, colon: true, all: true, mark: REMOVED },
    says("cd|key", true, true, REMOVED),
    says("serial|number", true, true, REMOVED),
    says("token", true, true, REMOVED),
    says("e|mail", false, true, ADDRESS),
];

impl Says {
    /// Where the key ends that starts at `i`.
    fn at(&self, line: &[char], i: usize) -> Option<usize> {
        let mut at = i;
        for c in self.key.chars() {
            let have = line.get(at);
            if c == '|' {
                at += usize::from(have.is_some_and(|c| "-_ ".contains(*c)));
            } else if have.is_some_and(|h| small(*h) == c) {
                at += 1;
            } else {
                return None;
            }
        }
        Some(at)
    }
}

/// A key at `i`, and where its value is.
fn value_at(line: &[char], i: usize) -> Option<(std::ops::Range<usize>, &'static Says)> {
    let starts = i == 0 || !line[i - 1].is_alphanumeric() && line[i - 1] != '_';
    for key in &VALUES {
        if !starts && !key.inside {
            continue;
        }
        let Some(mut at) = key.at(line, i) else { continue };
        let spaces = |at: usize| line[at..].iter().take_while(|c| **c == ' ').count();
        at += spaces(at);
        match line.get(at) {
            Some('=') => {}
            Some(':') if key.colon => {}
            _ => continue,
        }
        at += 1;
        at += spaces(at);
        if key.all {
            return Some((at..line.len(), key));
        }
        let quote = line.get(at).copied().filter(|c| "\"'".contains(*c));
        at += usize::from(quote.is_some());
        let rest = &line[at..];
        let ends = |n: usize| match (rest[n], quote) {
            (c, Some(q)) => c == q,
            ('?' | '&' | '"' | '\t', None) => true,
            // The next `key=`.
            (' ' | ',', None) => {
                let word = rest[n + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').count();
                word > 0 && rest.get(n + 1 + word) == Some(&'=')
            }
            _ => false,
        };
        let long = (0..rest.len()).find(|n| ends(*n)).unwrap_or(rest.len());
        return Some((at..at + long, key));
    }
    None
}

fn without_values(line: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        match value_at(line, i) {
            Some((value, key)) => {
                out.extend(&line[i..value.start]);
                if !value.is_empty() {
                    out.push(key.mark);
                }
                i = value.end;
            }
            None => {
                out.push(line[i]);
                i += 1;
            }
        }
    }
    out
}

/// So many names of players are looked for. Each takes its time in every line of every file.
pub const MOST_PLAYERS: usize = 200;

/// Adds the player names that a game log or, with `ini`, a `user.ini` has. When `out` has more than
/// [`MOST_PLAYERS`] after that, not all of them are known.
pub fn players_in(text: &str, ini: bool, out: &mut BTreeSet<String>) {
    for line in text.lines() {
        let low = line.to_lowercase();
        if !low.contains("name") && !low.contains("login") {
            continue;
        }
        let line: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < line.len() {
            match value_at(&line, i) {
                Some((value, key)) if key.mark == PLAYER => {
                    let name: String = line[value.clone()].iter().collect();
                    let name = name.trim().to_string();
                    let number = name.chars().all(|c| c.is_ascii_digit()) && name.len() < 5;
                    // In small letters it is a word of our own log's lines.
                    let theirs = ini || line[i].is_uppercase() || i > 0 && line[i - 1] == '?';
                    if theirs && !number && name.chars().count() <= 64 {
                        if name.contains('%') {
                            // `Old%20Tom`: in other lines it stands as it is.
                            out.insert(without_marks(&decoded(&name)).trim().to_string());
                        }
                        out.insert(name);
                        if out.len() > MOST_PLAYERS {
                            return;
                        }
                    }
                    i = value.end;
                }
                // A name can still stand behind a password: that one has no end of its own.
                Some((value, key)) => i = if key.all { value.start } else { value.end },
                None => i += 1,
            }
        }
    }
}

/// Where runs of signs of one kind end. Each run is counted once, not again from each of its signs:
/// else the time for a long one would grow with its square.
struct Runs<'a> {
    line: &'a [char],
    ends: [usize; KINDS.len()],
    /// The last `@` that was looked at, and where the mail address with it ends.
    host: Option<(usize, Option<usize>)>,
}

type Is = fn(char) -> bool;
/// What a mail address has before its `@` and after it, digits, and what the numbers of a network have.
const KINDS: [Is; 5] = [
    |c| c.is_alphanumeric() || "._%+-".contains(c),
    |c| c.is_alphanumeric() || ".-".contains(c),
    |c| c.is_ascii_digit(),
    |c| c.is_ascii_hexdigit() || c == ':',
    |c| c.is_ascii_hexdigit() || c == '-',
];
const MAIL: usize = 0;
const HOST_OF_MAIL: usize = 1;
const DIGITS: usize = 2;
const COLONS: usize = 3;
const HYPHENS: usize = 4;

impl Runs<'_> {
    /// How many signs of this kind stand at `i`. `i` never goes back.
    fn long(&mut self, kind: usize, i: usize) -> usize {
        if self.ends[kind] <= i {
            self.ends[kind] = i + self.line[i..].iter().take_while(|c| KINDS[kind](**c)).count();
        }
        self.ends[kind] - i
    }

    /// Where a mail address whose `@` is at `at` ends: after names with dots, the last one of letters.
    fn mail_end(&mut self, at: usize) -> Option<usize> {
        if let Some((_, end)) = self.host.filter(|(of, _)| *of == at) {
            return end;
        }
        let long = self.line[at + 1..].iter().take_while(|c| KINDS[HOST_OF_MAIL](**c)).count();
        let host: String = self.line[at + 1..at + 1 + long].iter().collect();
        let host = host.trim_end_matches(['.', '-']);
        let last = host.rsplit_once('.').map(|(_, last)| last);
        let good = last.is_some_and(|l| l.len() > 1 && l.chars().all(char::is_alphabetic));
        let end = good.then(|| at + 1 + host.chars().count());
        self.host = Some((at, end));
        end
    }
}

/// Without mail and network addresses and Steam ids.
fn without_addresses(line: &[char]) -> Vec<char> {
    let mut runs = Runs { line, ends: [0; KINDS.len()], host: None };
    let mut out: Vec<char> = Vec::with_capacity(line.len());
    let mut i = 0;
    while i < line.len() {
        let starts = i == 0 || !line[i - 1].is_alphanumeric();
        match starts.then(|| address_at(line, i, &mut runs)).flatten() {
            Some(end) => {
                out.push(ADDRESS);
                i = end;
            }
            None => {
                out.push(line[i]);
                i += 1;
            }
        }
    }
    out
}

/// Where four numbers with dots between them end that start at `i`: an IPv4 address.
fn four_numbers(line: &[char], i: usize) -> Option<usize> {
    // Enough of them to see that there is a fifth.
    let text: String = line[i..].iter().take(17).take_while(|c| c.is_ascii_digit() || **c == '.').collect();
    let text = text.trim_end_matches('.');
    let parts: Vec<&str> = text.split('.').collect();
    let numbers = parts.len() == 4 && parts.iter().all(|p| p.len() < 4 && p.parse::<u8>().is_ok());
    let end = i + text.len();
    (numbers && !line.get(end).is_some_and(|c| c.is_alphanumeric())).then_some(end)
}

/// Where an IPv6 address ends of which `long` digits and colons stand at `i`.
fn ipv6(line: &[char], i: usize, long: usize) -> Option<usize> {
    let text: String = line[i..i + long].iter().collect();
    let whole = |text: &str, groups: usize| {
        let parts = text.split(':');
        parts.clone().all(|p| p.len() <= 4)
            && (parts.clone().count() >= groups || text.contains("::") && parts.count() > 2 && text.len() > 5)
    };
    let (head, last) = text.rsplit_once(':')?;
    // Its end can be written as IPv4: `::ffff:192.0.2.1`.
    if let Some(end) = four_numbers(line, i + head.len() + 1) {
        let six = head.split(':').count() >= 6 || head.contains("::") || head.ends_with(':');
        return (six && head.split(':').all(|p| p.len() <= 4)).then_some(end);
    }
    if line.get(i + long).is_some_and(|c| c.is_alphanumeric()) {
        return None;
    }
    if whole(&text, 8) {
        return Some(i + long);
    }
    // A port has five digits, or stands after all eight groups. It stays.
    let port = last.bytes().all(|b| b.is_ascii_digit()) && last.parse::<u16>().is_ok();
    (port && whole(head, 8)).then_some(i + head.len())
}

fn address_at(line: &[char], i: usize, runs: &mut Runs) -> Option<usize> {
    /// No address of a network is longer.
    const LONGEST: usize = 64;
    let word = |from: usize, to: usize| -> String { line[from..to].iter().collect() };

    let left = runs.long(MAIL, i);
    if left > 0
        && line.get(i + left) == Some(&'@')
        && let Some(end) = runs.mail_end(i + left)
    {
        return Some(end);
    }
    if !line[i].is_ascii_hexdigit() && !matches!(line[i], ':' | '[' | 'S' | 's') {
        return None;
    }
    let rest = |end: usize| line.get(end).is_some_and(|c| c.is_alphanumeric());

    let digits = runs.long(DIGITS, i);
    let steam = |id: String| id.parse::<u64>().is_ok_and(|id| STEAM_IDS.contains(&id));
    if digits == 17 && !rest(i + digits) && steam(word(i, i + digits)) {
        return Some(i + digits);
    }
    let dotted = i > 0 && line[i - 1] == '.';
    if let Some(end) = four_numbers(line, i).filter(|_| !dotted) {
        let text = word(i, end);
        return (!text.starts_with("127.") && text != "0.0.0.0").then_some(end);
    }
    let long = runs.long(COLONS, i);
    if long <= LONGEST
        && let Some(end) = ipv6(line, i, long)
    {
        return Some(end);
    }
    for (sign, kind) in [(':', COLONS), ('-', HYPHENS)] {
        let long = runs.long(kind, i);
        if long == 17 && !rest(i + long) {
            let text = word(i, i + long);
            let parts: Vec<&str> = text.split(sign).collect();
            if parts.len() == 6 && parts.iter().all(|p| p.len() == 2) {
                return Some(i + long);
            }
        }
    }
    let steam = |start: &str| {
        let has = line.get(i..i + start.len()).is_some_and(|w| w.iter().map(|c| small(*c)).eq(start.chars()));
        let after = || line[i + start.len()..].iter().take(LONGEST).take_while(|c| c.is_ascii_digit() || **c == ':').count();
        has.then(|| i + start.len() + after())
    };
    steam("steam_").or_else(|| steam("[u:")).filter(|end| line[i..*end].iter().filter(|c| **c == ':').count() == 2)
}
