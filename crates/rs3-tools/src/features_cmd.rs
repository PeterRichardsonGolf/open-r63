//! `rs3 features`: which of a pack's listed features the player used, from the `features.json`
//! of one session or of several joined (see "Feature log" in `docs/devenv.md`).
//!
//! It says seen, not seen or problem, and never judges whether a feature did what it should.

use std::collections::HashSet;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

/// The widest line printed.
const WIDTH: usize = 100;
/// The widest feature column.
const LABEL_WIDTH: usize = 40;

/// In the order they win when sessions are joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    NotSeen,
    Seen,
    Problem,
}

impl State {
    fn parse(name: &str) -> Option<State> {
        match name {
            "not_seen" => Some(State::NotSeen),
            "seen" => Some(State::Seen),
            "problem" => Some(State::Problem),
            _ => None,
        }
    }

    /// The name in JSON.
    fn name(self) -> &'static str {
        match self {
            State::NotSeen => "not_seen",
            State::Seen => "seen",
            State::Problem => "problem",
        }
    }

    fn words(self) -> &'static str {
        match self {
            State::NotSeen => "not seen",
            State::Seen => "seen",
            State::Problem => "problem",
        }
    }
}

struct Feature {
    id: String,
    label: String,
    state: State,
    count: u64,
    /// `{frame, time, detail}` or null.
    first: Value,
    /// The session (its place in the joined ones) that `first` is from.
    session: usize,
}

struct Missing {
    name: String,
    /// The sessions that called it, oldest first.
    called: Vec<usize>,
}

/// What one session's `features.json` holds, or several joined.
#[derive(Default)]
struct Log {
    features: Vec<Feature>,
    missing: Vec<Missing>,
}

/// A session that can be shown.
struct Session {
    name: String,
    crashed: bool,
    log: Log,
}

/// One that cannot, and why.
struct Skipped {
    name: String,
    crashed: bool,
    why: String,
}

/// Prints the features of `sessions` (names or folders), or of the newest session.
pub fn run(sessions: &[String], as_json: bool) -> Result<ExitCode, String> {
    let root = rs3_launch::devenv::data_dir().join("sessions");
    let mut skipped = Vec::new();
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    if sessions.is_empty() {
        let newest = newest(&root)?;
        dirs.push((newest.clone(), root.join(newest)));
    }
    for arg in sessions {
        match find(&root, arg) {
            // The same session named twice must not count twice.
            Ok(found) if dirs.iter().any(|d| d.1 == found.1) => {}
            Ok(found) => dirs.push(found),
            Err(why) => skipped.push(Skipped {
                name: last_part(arg),
                crashed: false,
                why,
            }),
        }
    }
    // A session's name starts with its UTC start time: this is oldest first.
    dirs.sort();
    let mut shown = Vec::new();
    for (name, dir) in dirs {
        let crashed = dir.join("crash.txt").exists();
        match read(&dir) {
            Ok(log) => shown.push(Session { name, crashed, log }),
            Err(mut why) => {
                if crashed {
                    why.push_str("; the session ended in a crash, see its crash.txt");
                }
                skipped.push(Skipped { name, crashed, why });
            }
        }
    }
    for s in &skipped {
        let line = format!("rs3: {}: {}\n", clean(&s.name), clean(&s.why));
        put(std::io::stderr(), &line)?;
    }
    let differ = lists_differ(&shown);
    let joined = join(&shown);
    if as_json {
        let json = to_json(&shown, &skipped, &joined, differ);
        put(std::io::stdout(), &format!("{json}\n"))?;
    } else if !shown.is_empty() {
        put(std::io::stdout(), &table(&shown, &joined, differ))?;
    }
    Ok(if shown.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Writes `text`. A reader that has gone (`| head`) is no error.
fn put(mut to: impl Write, text: &str) -> Result<(), String> {
    match to.write_all(text.as_bytes()).and_then(|()| to.flush()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(format!("cannot write: {e}")),
        _ => Ok(()),
    }
}

/// The newest session's name: the last one by start time.
fn newest(root: &Path) -> Result<String, String> {
    let none = "no session in the player folder yet";
    let failed = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound => none.to_owned(),
        _ => format!("the player folder's `sessions` cannot be read: {e}"),
    };
    let mut newest = None;
    for entry in std::fs::read_dir(root).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if entry.path().is_dir() {
            newest = newest.max(Some(entry.file_name().to_string_lossy().into_owned()));
        }
    }
    newest.ok_or_else(|| none.into())
}

/// The end of a path, to name it without telling the folders above.
fn last_part(arg: &str) -> String {
    let last = Path::new(arg).components().next_back();
    last.map_or_else(String::new, |c| {
        c.as_os_str().to_string_lossy().into_owned()
    })
}

/// The name and folder of the session `arg`: one in `root`, or any folder.
fn find(root: &Path, arg: &str) -> Result<(String, PathBuf), String> {
    let path = Path::new(arg);
    let mut parts = path.components();
    let plain = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    let in_root = root.join(path);
    let dir = if plain && in_root.is_dir() {
        in_root
    } else {
        path.to_path_buf()
    };
    // Follows the player folder's `current` link to the session's own name.
    let dir = dir.canonicalize().map_err(|e| match e.kind() {
        ErrorKind::NotFound => {
            "no such session (give a name from the player folder's `sessions`, or a folder)".into()
        }
        _ => format!("cannot be read: {e}"),
    })?;
    match dir.file_name() {
        Some(name) if dir.is_dir() => Ok((name.to_string_lossy().into_owned(), dir)),
        _ => Err("not a session folder".into()),
    }
}

fn read(dir: &Path) -> Result<Log, String> {
    let text = std::fs::read_to_string(dir.join("features.json")).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            "no features.json (no feature list in its profile, the log was off, the run was killed early, or it has only just started)".into()
        } else {
            format!("features.json cannot be read: {e}")
        }
    })?;
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("features.json cannot be read: {e}"))?;
    let log = parse(&v).ok_or_else(|| {
        "features.json has a format this rs3 does not know (from a newer build?)".to_owned()
    })?;
    check(&log).map_err(|e| format!("features.json is damaged: {e}"))?;
    Ok(log)
}

/// What the log never writes: an id twice, or a use or problem without its evidence.
fn check(log: &Log) -> Result<(), String> {
    let mut ids = HashSet::new();
    for f in &log.features {
        if !ids.insert(&f.id) {
            return Err(format!("the id {:?} is there twice", f.id));
        }
        let whole = f.first["frame"].is_u64()
            && f.first["time"].is_number()
            && f.first.get("detail").is_some();
        if f.state != State::NotSeen && !whole {
            return Err(format!("{:?} is without its first use", f.id));
        }
    }
    Ok(())
}

/// None for anything but version 1 (a file without a version is from before it was written). An
/// added key is no hindrance; an unknown state is.
fn parse(v: &Value) -> Option<Log> {
    if v.get("version").is_some_and(|n| n.as_u64() != Some(1)) {
        return None;
    }
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let mut log = Log::default();
    for f in v.get("features")?.as_array()? {
        log.features.push(Feature {
            id: text(&f["id"])?,
            label: text(&f["label"])?,
            state: State::parse(f["state"].as_str()?)?,
            count: f["count"].as_u64()?,
            first: f["first"].clone(),
            session: 0,
        });
    }
    for m in v.get("missing")?.as_array()? {
        log.missing.push(Missing {
            name: text(&m["name"])?,
            called: if m["called"].as_bool()? {
                vec![0]
            } else {
                Vec::new()
            },
        });
    }
    Some(log)
}

fn lists_differ(sessions: &[Session]) -> bool {
    let ids = |s: &Session| {
        let mut ids: Vec<String> = s.log.features.iter().map(|f| f.id.clone()).collect();
        ids.sort();
        ids
    };
    sessions.windows(2).any(|w| ids(&w[0]) != ids(&w[1]))
}

/// Joins sessions given oldest first, by feature id. The highest state wins, with its evidence
/// from the oldest session that has that state; counts add up.
fn join(sessions: &[Session]) -> Log {
    let mut all = Log::default();
    for (session, s) in sessions.iter().enumerate() {
        for f in &s.log.features {
            let i = all.features.iter().position(|a| a.id == f.id);
            let i = i.unwrap_or_else(|| {
                all.features.push(Feature {
                    id: f.id.clone(),
                    label: f.label.clone(),
                    state: State::NotSeen,
                    count: 0,
                    first: Value::Null,
                    session,
                });
                all.features.len() - 1
            });
            let a = &mut all.features[i];
            a.count = a.count.saturating_add(f.count);
            // A feature not seen can still have a note: any note beats none.
            if f.state > a.state || (f.state == a.state && a.first.is_null()) {
                a.state = f.state;
                a.first = f.first.clone();
                a.session = session;
            }
        }
        for m in &s.log.missing {
            let i = all.missing.iter().position(|a| a.name == m.name);
            let i = i.unwrap_or_else(|| {
                all.missing.push(Missing {
                    name: m.name.clone(),
                    called: Vec::new(),
                });
                all.missing.len() - 1
            });
            if !m.called.is_empty() {
                all.missing[i].called.push(session);
            }
        }
    }
    all
}

/// Everything, for a program: also the functions only linked, and a package's opens as `count`.
fn to_json(sessions: &[Session], skipped: &[Skipped], log: &Log, differ: bool) -> Value {
    let shown = sessions
        .iter()
        .map(|s| json!({"name": s.name, "crashed": s.crashed, "error": null}));
    let not_shown = skipped
        .iter()
        .map(|s| json!({"name": s.name, "crashed": s.crashed, "error": s.why}));
    let features = log.features.iter().map(|f| {
        let mut first = f.first.clone();
        if let Some(first) = first.as_object_mut() {
            first.insert("session".into(), json!(sessions[f.session].name));
        }
        json!({"id": f.id, "label": f.label, "state": f.state.name(), "count": f.count, "first": first})
    });
    let missing = log.missing.iter().map(|m| {
        let by: Vec<&str> = m
            .called
            .iter()
            .map(|&s| sessions[s].name.as_str())
            .collect();
        json!({"name": m.name, "called": !by.is_empty(), "sessions": by})
    });
    json!({
        "sessions": shown.chain(not_shown).collect::<Vec<_>>(),
        "lists_differ": differ,
        "features": features.collect::<Vec<_>>(),
        "missing": missing.collect::<Vec<_>>(),
    })
}

/// A table row: feature, state, uses, first, detail.
type Row = [String; 5];

fn table(sessions: &[Session], log: &Log, differ: bool) -> String {
    let joined = sessions.len() > 1;
    let mut lines = Vec::new();
    for (i, s) in sessions.iter().enumerate() {
        let number = if joined {
            format!("#{}", i + 1)
        } else {
            "session".into()
        };
        let crash = if s.crashed {
            " (ended in a crash, see its crash.txt)"
        } else {
            ""
        };
        let name = fit(&clean(&s.name), WIDTH - number.len() - 1 - crash.len());
        lines.push(format!("{number} {name}{crash}"));
    }
    if differ {
        lines.push("The feature lists differ: joined by id, so a session may not have looked for every row.".into());
    }
    let count = |state| log.features.iter().filter(|f| f.state == state).count();
    let (listed, problems) = (log.features.len(), count(State::Problem));
    let called = log.missing.iter().filter(|m| !m.called.is_empty()).count();
    let linked = log.missing.len() - called;
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut totals = format!(
        "{listed} feature{} listed: {} seen, {} not seen, {problems} problem{}",
        s(listed),
        count(State::Seen),
        count(State::NotSeen),
        s(problems),
    );
    if called > 0 {
        totals += &format!(", {called} missing function{} called", s(called));
    }
    lines.push(totals);
    if linked > 0 {
        let more = if called > 0 { "more " } else { "" };
        let (were, them) = if linked == 1 {
            ("was", "it")
        } else {
            ("were", "them")
        };
        lines.push(format!(
            "{linked} {more}missing Windows function{} {were} linked, never called (--json names {them})",
            s(linked),
        ));
    }
    lines.push(String::new());

    let from = |session: usize| {
        if joined {
            format!("#{} ", session + 1)
        } else {
            String::new()
        }
    };
    let mut rows: Vec<Row> =
        vec![["feature", "state", "uses", "first", "detail"].map(String::from)];
    // A call of a missing function ended its run: before everything else.
    for m in &log.missing {
        if let Some(&session) = m.called.first() {
            let ended = if joined {
                let by: Vec<String> = m.called.iter().map(|s| format!("#{}", s + 1)).collect();
                by.join(", ")
            } else {
                "the run".into()
            };
            rows.push([
                clean(&m.name),
                State::Problem.words().into(),
                "-".into(),
                format!("{}-", from(session)),
                format!("called, which ended {ended}"),
            ]);
        }
    }
    let mut features: Vec<&Feature> = log.features.iter().collect();
    features.sort_by_key(|f| std::cmp::Reverse(f.state));
    for f in features {
        let detail = &f.first["detail"];
        let seen = f.state != State::NotSeen;
        // A package's count is how often its file was opened, not a number of uses.
        let uses = seen && detail.get("file").is_none();
        rows.push([
            clean(&f.label),
            f.state.words().into(),
            if uses { uses_text(f.count) } else { "-".into() },
            if seen {
                format!("{}{}", from(f.session), clock(&f.first["time"]))
            } else {
                "-".into()
            },
            clean(&describe(detail)),
        ]);
    }
    for r in &mut rows {
        r[0] = fit(&r[0], LABEL_WIDTH);
    }
    let width = |c: usize| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0);
    let (label, state, uses, first) = (width(0), width(1), width(2), width(3));
    let rest = WIDTH.saturating_sub(label + state + uses + first + 8);
    for [a, b, c, d, detail] in &rows {
        let detail = fit(detail, rest);
        let line = format!("{a:label$}  {b:state$}  {c:>uses$}  {d:first$}  {detail}");
        lines.push(line.trim_end().into());
    }
    lines.join("\n") + "\n"
}

/// A count, capped so that a damaged file cannot widen the table.
fn uses_text(count: u64) -> String {
    const MOST: u64 = 9_999_999;
    if count > MOST {
        format!("{MOST}+")
    } else {
        count.to_string()
    }
}

/// Seconds into the session as `m:ss`, capped like a count.
fn clock(time: &Value) -> String {
    const MOST: u64 = 99_999 * 60;
    match time.as_f64().map(|t| t as u64) {
        None => "-".into(),
        Some(t) if t > MOST => format!("{}:00+", MOST / 60),
        Some(t) => format!("{}:{:02}", t / 60, t % 60),
    }
}

/// The evidence in words, the part that matters first: a long one is cut. One this build does
/// not know is shown as its keys and values.
fn describe(detail: &Value) -> String {
    let text = |key: &str| detail[key].as_str();
    if let Some(file) = text("file") {
        return match (text("problem"), text("layer")) {
            // "asked for, never opened": the file's name and the end of it must fit.
            (Some(problem), _) => {
                let problem = problem.strip_prefix("asked for, ").unwrap_or(problem);
                format!("{file}: {problem}")
            }
            (None, Some(layer)) => format!("from {layer}: {file}"),
            (None, None) => file.into(),
        };
    }
    if let (Some(dll), Some(standin)) = (text("dll"), detail["standin"].as_bool()) {
        let not = if standin { "" } else { "not " };
        return format!("{not}our stand-in: {dll}");
    }
    if let (Some(class), Some(prop)) = (text("class"), text("prop")) {
        return format!("{class}.{prop} = {}", plain(&detail["value"]));
    }
    if let Some(class) = text("class") {
        if detail["tap"] == true {
            return format!("key tapped, no change: {class}");
        }
        return match detail["sight"].as_i64() {
            Some(sight) => format!("{class}, sight {sight}"),
            None => class.into(),
        };
    }
    if let Some(starts) = text("starts") {
        return format!("log line: {starts}");
    }
    match detail {
        Value::Null => String::new(),
        Value::Object(o) => {
            let pairs: Vec<String> = o.iter().map(|(k, v)| format!("{k} {}", plain(v))).collect();
            pairs.join(", ")
        }
        other => plain(other),
    }
}

/// A string without its quotes, anything else as JSON.
fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// `text` on one line, with nothing that can steer a terminal: no control characters and no
/// Unicode format characters.
fn clean(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|&c| !is_format(c))
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    text.trim().into()
}

/// Unicode's format characters (category Cf): bidi overrides, zero-width characters, tags and
/// the like. The standard library cannot tell them.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// `text` in at most `width` characters, cut after a word if it can be.
fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.into();
    }
    let room = width.saturating_sub(3);
    let head: String = text.chars().take(room).collect();
    let at_word = text.chars().nth(room) == Some(' ');
    let cut = match head.rfind(' ') {
        Some(i) if !at_word => &head[..i],
        _ => &head,
    };
    format!("{}...", cut.trim_end_matches([' ', ',', ':']))
}
