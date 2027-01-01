//! What goes in of `crash.txt`: the parts that `devenv::crash` and `cpu_section` write, line by line.
//!
//! The file has words of the game's memory in it, and a word can be four letters of anything. Of the
//! registers only where the code was (`eip`) and where its stack was (`esp`, `ebp`) stay. Any other
//! word stays only as a place in a library (`core.dll+0x1234`).

use serde_json::Value;

use super::clean::{Private, arguments, plain, versions};

struct Library {
    base: u32,
    size: u32,
    name: String,
}

/// Where the libraries were, to say in which one a word points.
#[derive(Default)]
pub(super) struct Libraries(Vec<Library>);

impl Libraries {
    /// From lines like `10100000 00100000 core.dll`: the session's `modules.txt`, or the part of a
    /// crash report. Other lines are no library.
    pub fn read(text: &str) -> Self {
        let library = |l: &str| {
            let [base, size, name] = l.split_whitespace().collect::<Vec<_>>()[..] else { return None };
            let plain = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
            let known = name.len() < 64 && name.chars().all(plain) && name.contains('.');
            known.then_some(Library { base: word(base)?, size: word(size)?, name: name.into() })
        };
        Self(text.lines().filter_map(library).collect())
    }

    fn place(&self, v: u32) -> Option<String> {
        let l = self.0.iter().find(|l| v >= l.base && v - l.base < l.size)?;
        Some(format!("{}+{:#x}", l.name, v - l.base))
    }
}

/// Eight digits of a word of memory.
fn word(w: &str) -> Option<u32> {
    let w = w.strip_prefix("0x").unwrap_or(w);
    (w.len() == 8).then(|| u32::from_str_radix(w, 16).ok()).flatten()
}

const REGISTERS: [&str; 8] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
const NOWHERE: &str = "not in a library";

/// A part of the report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Sentences, cleaned like any other text.
    Text,
    Blocks,
    Threads,
    Calls,
    Config,
    Fault,
    Context,
    Run,
    Cpu,
    Objects,
    Unknown,
}

/// The parts in the order that they are written, by how their first line begins after `== `.
const PARTS: [(&str, Part); 16] = [
    ("error ==", Part::Text),
    ("recent blocks ==", Part::Blocks),
    ("threads ==", Part::Threads),
    ("hosted calls (", Part::Calls),
    ("audio ==", Part::Text),
    ("game log (", Part::Text),
    (CONFIG, Part::Config),
    ("build ==", Part::Text),
    ("fault ==", Part::Fault),
    ("native context ==", Part::Context),
    ("native run ==", Part::Run),
    ("script stack (", Part::Objects),
    ("objects in registers ==", Part::Objects),
    ("cpu at the end ==", Part::Cpu),
    ("interactions told of the last level change ==", Part::Text),
    // Only names of libraries and of what they ask for.
    ("unresolved imports ==", Part::Text),
];
const CONFIG: &str = "config ==";
/// The places of the error and of the game's log in [`PARTS`]: what stands there is not ours, and a
/// line of it can look like the first one of a part.
const ERROR: usize = 0;
const LOG: usize = 5;

/// What a line says that begins a part.
fn title(line: &str) -> Option<&str> {
    line.strip_prefix("== ").filter(|t| t.ends_with(" =="))
}

/// The number of the line that begins our config part: the last of its name, for the error and the
/// game's log come before it. Its next line begins with the backend.
fn config_at(text: &str) -> Option<usize> {
    let lines = text.lines().zip(text.lines().skip(1)).enumerate();
    let ours = lines.filter(|(_, (l, next))| title(l) == Some(CONFIG) && next.starts_with("backend "));
    ours.last().map(|(n, _)| n)
}

/// The report's line with the graphics card, as JSON.
pub(super) fn graphics(text: &str) -> Option<Value> {
    let config = text.lines().skip(config_at(text)? + 1).take_while(|l| title(l).is_none());
    config.filter_map(|l| l.strip_prefix("graphics ")).find_map(|l| serde_json::from_str(l).ok())
}

/// Whether the end of the game's log is in it.
pub(super) fn has_log(text: &str) -> bool {
    text.lines().filter_map(title).any(|t| t.starts_with(PARTS[LOG].0))
}

/// The report's known parts, for [`Private::mark_plain`]: only the lines on the driver and the system
/// have marks in them. `modules` is the session's `modules.txt`, or nothing. With `others`, other people
/// can be named in the game's log, and its part stays out.
pub(super) fn known(text: &str, modules: &str, private: &Private, others: bool) -> String {
    let text = &plain(text);
    let mut libraries = Libraries::read(modules);
    if libraries.0.is_empty() {
        libraries = Libraries::read(text);
    }
    let mut out = String::new();
    let mut left = 0;
    let mut part = Part::Unknown;
    // The place of the part in `PARTS`. The parts keep their order: one that was is not opened again,
    // and none that comes after the config part is opened before that.
    let mut at = None;
    let config = config_at(text);
    for (n, line) in text.lines().enumerate() {
        let opens = title(line).map(|t| (t, PARTS.iter().position(|(p, _)| t.starts_with(p)))).filter(|(_, place)| {
            let ours = config.is_some_and(|c| n > c);
            match (at, *place) {
                _ if config == Some(n) || ours => true,
                (_, Some(p)) if p > LOG => false,
                // It is not to go in, so any line that may begin it does.
                (_, Some(LOG)) if others => true,
                (Some(ERROR), p) => p == Some(ERROR + 1),
                (Some(LOG), _) => false,
                _ => true,
            }
        });
        if let Some((_, place)) = opens {
            let known = place.filter(|p| at.is_none_or(|at| *p > at));
            at = known.or(at);
            part = known.map_or(Part::Unknown, |p| PARTS[p].1);
            out += if part == Part::Unknown { "== a part that is not known ==" } else { line };
            out.push('\n');
            if others && place == Some(LOG) {
                out += &format!("(left out: {})\n\n", super::others::WHY);
            }
            continue;
        }
        if others && at == Some(LOG) {
            continue;
        }
        if line.is_empty() {
            out.push('\n');
            continue;
        }
        match of_line(part, line, &libraries, private) {
            Some(line) => {
                out += &line;
                out.push('\n');
            }
            None => left += 1,
        }
    }
    if left > 0 {
        out += &format!("\n(left out, for words of the game's memory can be personal: {left} lines)\n");
    }
    out
}

fn of_line(part: Part, line: &str, libraries: &Libraries, private: &Private) -> Option<String> {
    let place = |v: u32| libraries.place(v).unwrap_or_else(|| NOWHERE.into());
    let register = |name: &str, v: u32| match name {
        "esp" | "ebp" => format!("{name} {v:08x}"),
        _ => format!("{name} {}", place(v)),
    };
    let words: Vec<&str> = line.split_whitespace().collect();
    let is_register = |w: &str| REGISTERS.contains(&w);
    match part {
        Part::Text => Some(line.into()),
        Part::Unknown => None,
        Part::Blocks => {
            let rest = line.strip_prefix("(oldest first)")?;
            let all: Vec<String> = rest.split_whitespace().filter_map(word).map(place).collect();
            Some(format!("(oldest first) {}", all.join(", ")))
        }
        // `*0xd14 Runnable runs=5830 eip=0x00000000 (kernel32.dll!Sleep)`
        Part::Threads => {
            let id = words.first()?.trim_start_matches('*').strip_prefix("0x")?;
            (id.len() < 9 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| line.into())
        }
        Part::Calls => {
            let [n, name] = words[..] else { return None };
            (n.parse::<u64>().is_ok() && name.contains('!')).then(|| line.into())
        }
        Part::Config => match line.strip_prefix("graphics ") {
            Some(json) => {
                let v: Value = serde_json::from_str(json).ok()?;
                let marked = super::known::known(&v, private).to_string();
                private.finish(&marked).map(|_| format!("graphics {marked}"))
            }
            None => {
                let (before, args) = line.strip_prefix("backend ")?.split_once("args ")?;
                let args: Vec<String> = serde_json::from_str(args).unwrap_or_else(|_| vec![String::new()]);
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                Some(format!("backend {before}args {:?}", arguments(&args)))
            }
        },
        // `read of 0x00000010 at eip 0x10101010`
        Part::Fault => match words[..] {
            ["read" | "write", "of", at, "at", "eip", eip] => {
                Some(format!("{} of 0x{:08x} at eip 0x{:08x} ({})", words[0], word(at)?, word(eip)?, place(word(eip)?)))
            }
            // `eax 11111111  [eax] 22222222`
            [name, v, _, behind] if is_register(name) => {
                let behind = if behind == "unmapped" { ", it points to nothing" } else { "" };
                Some(register(name, word(v)?) + behind)
            }
            _ => line.starts_with("(fast registers: ").then(|| line.into()),
        },
        Part::Context => match words[..] {
            ["signal", n, "at", "eip", eip, ..] => {
                let eip = word(eip.trim_end_matches(','))?;
                Some(format!("signal {} at eip 0x{eip:08x} ({})", n.parse::<i32>().ok()?, place(eip)))
            }
            ["ebp", "chain", ..] => Some("ebp chain (innermost first):".into()),
            // `#0  ebp 0012ff00  ret 10101010`
            [n, "ebp", ebp, "ret", back] => {
                let n: u32 = n.strip_prefix('#')?.parse().ok()?;
                Some(format!("  #{n:<2} ebp {:08x}  ret {}", word(ebp)?, place(word(back)?)))
            }
            _ if words.len() == 16 => {
                let two = words.as_chunks::<2>().0;
                let all: Option<Vec<String>> =
                    two.iter().map(|[name, v]| Some(register(is_register(name).then_some(*name)?, word(v)?))).collect();
                Some(all?.join("  "))
            }
            _ => None,
        },
        Part::Run => {
            // `system Windows 10.0.1, FS repairs 7`
            if let Some((build, repairs)) = line.strip_prefix("system Windows ").and_then(|l| l.split_once(", FS repairs ")) {
                let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b'.');
                return (number(build) && number(repairs)).then(|| versions(line));
            }
            let library = !Libraries::read(line).0.is_empty();
            (library || line == "libraries:").then(|| line.into())
        }
        Part::Cpu => match words[..] {
            ["eip", eip, ..] => Some(format!("eip {eip:0>8} {}", place(word(eip)?))),
            ["stack:"] | ["objects", "among", "them:"] => Some(line.into()),
            // `  esp+04 10101010 core.dll+0x10`
            [at, v, ..] if at.starts_with("esp+") => {
                u32::from_str_radix(&at[4..], 16).ok()?;
                Some(format!("  {at} {}", libraries.place(word(v)?)?))
            }
            // `eax in heap 0a000000: block 0a1b2c3d+0x10, capacity 0x40, live block, requested 0x40`
            [name, "in", "heap", ..] if is_register(name) => {
                let hex = |w: &str| u32::from_str_radix(w.trim_end_matches(',').strip_prefix("0x")?, 16).ok();
                let after = |key: &str| words.iter().position(|w| *w == key).and_then(|i| hex(words.get(i + 1)?));
                let into = words.iter().position(|w| *w == "block").and_then(|i| hex(words.get(i + 1)?.split_once('+')?.1));
                let size = match after("requested") {
                    Some(n) => format!("live, {n:#x} bytes asked for"),
                    None => "freed".into(),
                };
                Some(format!("{name} in a block of the heap: +{:#x}, room {:#x}, {size}", into?, after("capacity")?))
            }
            [name, v, ..] if is_register(name) => Some(register(name, word(v)?)),
            // `0a1b2c3d Class Object flags 0x1 vtable 10101010`
            [v, class, name, "flags", flags, "vtable", table] if word(v).is_some() => {
                Some(format!("{class} {name} flags {flags} vtable {}", place(word(table)?)))
            }
            _ => None,
        },
        Part::Objects => match words[..] {
            [name, v, ..] if is_register(name) => {
                word(v)?;
                Some(format!("{name} {}", words[2..].join(" ")))
            }
            ["(none)"] | ["(no", "script", "frames)"] => Some(line.into()),
            // `Pkg.Class.Func (Function) +0x0012 on Level.Object0 (Class)  (frame at 0x0012ff00)`
            _ => {
                let line = line.split("  (frame at 0x").next()?;
                let known = |w: &&str| !w.strip_prefix("0x").is_some_and(|h| h.len() == 8);
                Some(line.split(' ').filter(known).collect::<Vec<_>>().join(" "))
            }
        },
    }
}
