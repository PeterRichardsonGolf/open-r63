//! The game's own log, read as it is written. The guest writes its `*.log` file through
//! `WriteFile`; `win-api` hands those bytes to a hook the launcher installs ([`install`]), and
//! the tap counts lines, `ScriptWarning:` lines, `Accessed None` lines and the script functions
//! the warnings come from. It is always on: the cost is one scan of bytes the game already wrote.
//! A run that spams the log (each line is a file write, and a script warning also builds a
//! string) shows it in `live.json` as `log`, in the overlay, and in each `slow_frame`'s
//! `log_lines`.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

/// A partial line longer than this is dropped (a log without newlines is not text).
const MAX_PARTIAL: usize = 64 * 1024;
/// Distinct warning sources kept for one second.
const MAX_SOURCES: usize = 256;
/// Sources reported per second.
const TOP: usize = 5;
/// `[ECTFix]` lines kept between two takes (a trace flood is cut, the cut is reported).
const MAX_ECT: usize = 64;
/// Lines kept between two takes that start with a text asked for ([`set_log_starts`]). Each text
/// is kept once past it.
const MAX_HITS: usize = 256;
/// The marker of the ECT patch's own log lines.
const ECT_TAG: &str = "[ECTFix] ";

/// An event made from an `[ECTFix]` log line: `ect_fix` (the text) or `ect_path` (one
/// `FindPathToward` with the host time between its begin and end lines).
#[derive(Debug, Clone, PartialEq)]
pub struct EctEvent {
    pub kind: &'static str,
    pub fields: Value,
}

/// One second of the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogSecond {
    pub lines: u32,
    /// Lines with `ScriptWarning:`.
    pub warnings: u32,
    /// Lines saying `Accessed None`.
    pub accessed_none: u32,
    /// The script functions warnings came from, most first, with their counts.
    pub top: Vec<(String, u32)>,
}

impl LogSecond {
    /// The `log` object of `live.json`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "lines": self.lines,
            "warnings": self.warnings,
            "accessed_none": self.accessed_none,
            "top": self.top.iter().map(|(f, n)| serde_json::json!({"fn": f, "n": n})).collect::<Vec<_>>(),
        })
    }

    /// The overlay's lines: the counts, and the source with the most warnings.
    pub fn overlay_lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "log/s: {} lines  {} warn  {} none",
            self.lines, self.warnings, self.accessed_none
        )];
        if let Some((f, n)) = self.top.first() {
            out.push(format!("  {f} x{n}"));
        }
        out
    }
}

/// The scanner: bytes in, counts out.
#[derive(Debug, Default)]
pub struct LogTap {
    partial: Vec<u8>,
    now: LogSecond,
    sources: BTreeMap<String, u32>,
    ect: Vec<EctEvent>,
    ect_dropped: u32,
    path_begun: BTreeMap<String, Instant>,
    /// `[Search]` lines (the Search order's telemetry) not yet taken as events.
    search: Vec<(String, serde_json::Value)>,
    /// The last `search_state` line, as `live.json`'s `search` field.
    search_state: Option<serde_json::Value>,
    /// The command wheel's `[Cmd]` lines, counted (live.json's `commands`).
    commands: Option<CmdCounts>,
    /// The breach orders' `[Breach]` lines, counted (live.json's `breach`).
    breach: Option<BreachCounts>,
    /// The texts of [`set_log_starts`], and which of them lines started with since the last take.
    starts: Vec<String>,
    hits: Vec<usize>,
}

/// Counts of the breach orders' `[Breach]` lines (SmartTarget, breach slice A): orders by method,
/// outcomes by `method:outcome`, stalls by step, refusals by reason.
#[derive(Debug, Default)]
struct BreachCounts {
    ordered: BTreeMap<String, u64>,
    outcomes: BTreeMap<String, u64>,
    stalls: BTreeMap<String, u64>,
    refused: BTreeMap<String, u64>,
}

/// The value of ` key=` in a log line (up to the next space).
fn kv<'a>(msg: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let rest = &msg[msg.find(&pat)? + pat.len()..];
    rest.split(' ').next()
}

/// Counts of the command wheel's `[Cmd]` lines (SmartTarget's modern commands).
#[derive(Debug, Default)]
struct CmdCounts {
    wheel_opens: u64,
    list_opens: u64,
    list_backs: u64,
    cancels: u64,
    team_opens: u64,
    team_fires: u64,
    team_queued: u64,
    greys: u64,
    /// The last `cascade fit ... ok=<b>`: the cascade's labels fit their columns at this canvas.
    fit_ok: Option<bool>,
    orders: BTreeMap<String, u64>,
    refusals: BTreeMap<String, u64>,
    checks: BTreeMap<String, u64>,
}

/// At most this many distinct order labels, refusal reasons or check methods are kept.
const MAX_CMD_KEYS: usize = 64;

fn bump(m: &mut BTreeMap<String, u64>, k: &str) {
    if m.len() < MAX_CMD_KEYS || m.contains_key(k) {
        *m.entry(k.to_owned()).or_insert(0) += 1;
    }
}

impl LogTap {
    pub const fn new() -> Self {
        Self {
            partial: Vec::new(),
            now: LogSecond { lines: 0, warnings: 0, accessed_none: 0, top: Vec::new() },
            sources: BTreeMap::new(),
            ect: Vec::new(),
            ect_dropped: 0,
            path_begun: BTreeMap::new(),
            search: Vec::new(),
            search_state: None,
            commands: None,
            breach: None,
            starts: Vec::new(),
            hits: Vec::new(),
        }
    }

    /// Adds bytes the game wrote; a line split across two writes is joined. NULs are dropped
    /// (a log in UTF-16 reads as its ASCII).
    pub fn feed(&mut self, bytes: &[u8]) {
        self.feed_at(bytes, Instant::now());
    }

    /// [`LogTap::feed`] with the host time the bytes arrived (the game writes each line as it logs it).
    pub fn feed_at(&mut self, bytes: &[u8], at: Instant) {
        let mut rest = bytes;
        while let Some(i) = rest.iter().position(|&b| b == b'\n') {
            self.partial.extend(rest[..i].iter().copied().filter(|&b| b != 0 && b != b'\r'));
            rest = &rest[i + 1..];
            let line = std::mem::take(&mut self.partial);
            self.line(&String::from_utf8_lossy(&line), at);
        }
        self.partial.extend(rest.iter().copied().filter(|&b| b != 0 && b != b'\r'));
        if self.partial.len() > MAX_PARTIAL {
            self.partial.clear();
        }
    }

    fn line(&mut self, line: &str, at: Instant) {
        if line.trim().is_empty() {
            return;
        }
        self.now.lines += 1;
        if !self.starts.is_empty() {
            self.look_for_starts(line);
        }
        if line.contains("Garbage: objects:") {
            GARBAGE.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(i) = line.find(ECT_TAG) {
            self.ect_line(line[i + ECT_TAG.len()..].trim(), at);
        }
        if let Some((kind, fields)) = parse_search(line).or_else(|| parse_fast(line)) {
            if kind == "search_state" {
                self.search_state = Some(fields);
            } else if self.search.len() < MAX_SEARCH {
                self.search.push((kind, fields));
            }
        }
        if let Some(i) = line.find("[Cmd] ") {
            self.cmd_line(&line[i + "[Cmd] ".len()..]);
        }
        if let Some(i) = line.find("[Breach] ") {
            self.breach_line(&line[i + "[Breach] ".len()..]);
        }
        if line.contains("Accessed None") {
            self.now.accessed_none += 1;
        }
        if line.contains("ScriptWarning:") {
            self.now.warnings += 1;
            if let Some(src) = warning_source(line)
                && (self.sources.len() < MAX_SOURCES || self.sources.contains_key(src))
            {
                *self.sources.entry(src.to_owned()).or_insert(0) += 1;
            }
        }
    }

    /// Notes each text asked for that `line` starts with, with or without its `<tag>: `.
    fn look_for_starts(&mut self, line: &str) {
        let msg = line
            .split_once(": ")
            .filter(|(tag, _)| !tag.contains(char::is_whitespace))
            .map_or(line, |(_, msg)| msg);
        for (i, s) in self.starts.iter().enumerate() {
            if (msg.starts_with(s) || line.starts_with(s))
                && (self.hits.len() < MAX_HITS || !self.hits.contains(&i))
            {
                self.hits.push(i);
            }
        }
    }

    /// A `[Cmd]` line: `wheel open ...`, `wheel cancel`, the command list's `list open ...`,
    /// `list back` and `list close <why>` (a close with no order, counted as a cancel),
    /// `order ... order=<label> action=...`, `refused: <why>`, `stack_check ... method=<m> ...`.
    /// Other `[Cmd]` lines are not counted.
    fn cmd_line(&mut self, msg: &str) {
        let c = self.commands.get_or_insert_with(CmdCounts::default);
        if msg.starts_with("wheel open") {
            c.wheel_opens += 1;
        } else if msg.starts_with("list close switch") {
            // A page switch (the cascade to the TEAM page or back) is not a cancel.
        } else if msg.starts_with("wheel cancel") || msg.starts_with("list close") {
            c.cancels += 1;
        } else if msg.starts_with("team open") {
            c.team_opens += 1;
        } else if msg.starts_with("team fire ") {
            c.team_fires += 1;
        } else if msg.starts_with("team queued ") {
            c.team_queued += 1;
        } else if msg.starts_with("list grey ") {
            c.greys += 1;
        } else if msg.starts_with("cascade fit ") {
            c.fit_ok = msg.split(" ok=").nth(1).map(|v| v.trim() == "True");
        } else if msg.starts_with("list open") {
            c.list_opens += 1;
        } else if msg.starts_with("list back") {
            c.list_backs += 1;
        } else if msg.starts_with("order ") {
            if let Some(rest) = msg.split(" order=").nth(1) {
                let label = rest.split(" action=").next().unwrap_or(rest);
                bump(&mut c.orders, label);
            }
        } else if let Some(why) = msg.strip_prefix("refused: ") {
            bump(&mut c.refusals, why.trim());
        } else if msg.starts_with("stack_check ")
            && let Some(m) = msg.split(" method=").nth(1).and_then(|r| r.split(' ').next())
        {
            bump(&mut c.checks, m);
        }
    }

    /// A `[Breach]` line: `order ... method=<m>`, `outcome ... method=<m> ... outcome=<o>`,
    /// `stall ... what=<step>`, `refused ... reason=<why>`. Other steps are not counted.
    fn breach_line(&mut self, msg: &str) {
        let c = self.breach.get_or_insert_with(BreachCounts::default);
        let method = kv(msg, "method").unwrap_or("?");
        if msg.starts_with("order ") {
            bump(&mut c.ordered, method);
        } else if msg.starts_with("outcome ") {
            bump(&mut c.outcomes, &format!("{method}:{}", kv(msg, "outcome").unwrap_or("?")));
        } else if msg.starts_with("stall ") {
            bump(&mut c.stalls, kv(msg, "what").unwrap_or("?"));
        } else if msg.starts_with("refused ") {
            bump(&mut c.refused, kv(msg, "reason").unwrap_or("?"));
        }
    }

    /// live.json's `breach` block, or `None` before the first `[Breach]` line.
    pub fn breach_json(&self) -> Option<serde_json::Value> {
        self.breach.as_ref().map(|c| {
            json!({
                "ordered": c.ordered,
                "outcomes": c.outcomes,
                "stalls": c.stalls,
                "refused": c.refused,
            })
        })
    }

    /// live.json's `commands` block, or `None` before the first `[Cmd]` line.
    pub fn commands_json(&self) -> Option<serde_json::Value> {
        self.commands.as_ref().map(|c| {
            json!({
                "wheel_opens": c.wheel_opens,
                "list_opens": c.list_opens,
                "list_backs": c.list_backs,
                "cancels": c.cancels,
                "team_opens": c.team_opens,
                "team_fires": c.team_fires,
                "team_queued": c.team_queued,
                "greys": c.greys,
                "fit_ok": c.fit_ok,
                "orders": c.orders,
                "refusals": c.refusals,
                "checks": c.checks,
            })
        })
    }

    /// An `[ECTFix]` line: `path-begin <pawn>` and `path-end <pawn> found <bool> ...` make one
    /// `ect_path` event with the host milliseconds between them; any other line is an `ect_fix`.
    fn ect_line(&mut self, msg: &str, at: Instant) {
        let mut words = msg.split_whitespace();
        let first = words.next().unwrap_or("");
        let ev = match first {
            "path-begin" => {
                if let Some(p) = words.next() {
                    self.path_begun.insert(p.to_owned(), at);
                }
                return;
            }
            "path-end" => {
                let pawn = words.next().unwrap_or("").to_owned();
                let found = words.skip_while(|w| *w != "found").nth(1).map(|w| w.eq_ignore_ascii_case("true"));
                let ms = self.path_begun.remove(&pawn).map(|b| at.saturating_duration_since(b).as_secs_f64() * 1000.0);
                EctEvent { kind: "ect_path", fields: json!({"pawn": pawn, "found": found, "host_ms": ms, "line": msg}) }
            }
            _ => EctEvent { kind: "ect_fix", fields: json!({"msg": msg}) },
        };
        if self.ect.len() < MAX_ECT {
            self.ect.push(ev);
        } else {
            self.ect_dropped += 1;
        }
        if self.path_begun.len() > 64 {
            self.path_begun.clear();
        }
    }

    /// The `[ECTFix]` events since the last call (and, once, how many a flood cut off).
    pub fn take_ect(&mut self) -> Vec<EctEvent> {
        let mut out = std::mem::take(&mut self.ect);
        if std::mem::take(&mut self.ect_dropped) > 0 {
            out.push(EctEvent { kind: "ect_fix", fields: json!({"msg": "more [ECTFix] lines than the session keeps a second were dropped"}) });
        }
        out
    }

    /// The lines seen since the last call, and a new second started.
    pub fn second(&mut self) -> LogSecond {
        let mut s = std::mem::take(&mut self.now);
        let mut top: Vec<(String, u32)> = std::mem::take(&mut self.sources).into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(TOP);
        s.top = top;
        s
    }
}

/// `[Search] <kind> key=value ...` (the Search order's script writes these) as an event: the kind and
/// an object of the fields. Numbers become numbers, `true`/`false` booleans, the rest strings. A value
/// with spaces is quoted with double quotes.
pub fn parse_search(line: &str) -> Option<(String, serde_json::Value)> {
    let rest = &line[line.find("[Search] ")? + "[Search] ".len()..];
    let mut it = rest.trim().splitn(2, ' ');
    let kind = it.next()?.trim();
    if !kind.starts_with("search_") {
        return None;
    }
    Some((kind.to_owned(), serde_json::Value::Object(parse_fields(it.next().unwrap_or("")))))
}

/// `[Fast] token ...` / `[Fast] end ...` (the Fast orders' token, SmartTarget) as a `fast_token` event: the fields of
/// the line plus `phase` (`token` or `end`). Other `[Fast]` lines (unsupported controller, go) are not events.
pub fn parse_fast(line: &str) -> Option<(String, serde_json::Value)> {
    let rest = &line[line.find("[Fast] ")? + "[Fast] ".len()..];
    let mut it = rest.trim().splitn(2, ' ');
    let phase = it.next()?.trim();
    if phase != "token" && phase != "end" {
        return None;
    }
    let mut map = parse_fields(it.next().unwrap_or(""));
    map.insert("phase".to_owned(), serde_json::json!(phase));
    Some(("fast_token".to_owned(), serde_json::Value::Object(map)))
}

/// `key=value key="a b" ...` as an object (numbers, booleans and strings).
fn parse_fields(text: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    let mut s = text.trim();
    while !s.is_empty() {
        let Some(eq) = s.find('=') else { break };
        let key = s[..eq].trim();
        let after = &s[eq + 1..];
        let (val, rest) = if let Some(q) = after.strip_prefix('"') {
            match q.find('"') {
                Some(e) => (&q[..e], q[e + 1..].trim_start()),
                None => (q, ""),
            }
        } else {
            match after.find(' ') {
                Some(e) => (&after[..e], after[e + 1..].trim_start()),
                None => (after, ""),
            }
        };
        let v = if let Ok(i) = val.parse::<i64>() {
            serde_json::json!(i)
        } else if let Ok(f) = val.parse::<f64>() {
            serde_json::json!(f)
        } else if val == "true" || val == "false" {
            serde_json::json!(val == "true")
        } else {
            serde_json::json!(val)
        };
        map.insert(key.to_owned(), v);
        s = rest;
    }
    map
}

/// The F10 overlay line for a `search_state`: `search: teams 2, sectors 41 (cleared 17, hot 1), left 3`.
pub fn search_overlay_line(st: &serde_json::Value) -> String {
    let n = |k: &str| st[k].as_i64().unwrap_or(0);
    format!("search: teams {}, sectors {} (cleared {}, hot {}), left {}", n("teams"), n("sectors"), n("cleared"), n("hot"), n("left"))
}

/// `[Search]` events kept between two takes.
const MAX_SEARCH: usize = 512;

/// `Pkg.Class.Func` from a `ScriptWarning: <obj> (Function <Pkg.Class.Func>:<off>) <msg>` line.
fn warning_source(line: &str) -> Option<&str> {
    let after = &line[line.find("(Function ")? + "(Function ".len()..];
    let inner = &after[..after.find(')')?];
    let (func, _off) = inner.rsplit_once(':')?;
    (!func.is_empty()).then_some(func)
}

static TAP: Mutex<LogTap> = Mutex::new(LogTap::new());
static LINES: AtomicU64 = AtomicU64::new(0);
static GARBAGE: AtomicU64 = AtomicU64::new(0);

/// Garbage collections the game has logged (`Garbage: objects: a->b`), since the tap started.
pub fn gc_runs() -> u64 {
    GARBAGE.load(Ordering::Relaxed)
}

/// Starts a run's tap: forgets the previous run's counts, open line and sources, and makes the
/// guest's `*.log` writes feed it. [`uninstall`] ends it.
pub fn install() {
    *TAP.lock().unwrap_or_else(|e| e.into_inner()) = LogTap::new();
    LINES.store(0, Ordering::Relaxed);
    GARBAGE.store(0, Ordering::Relaxed);
    win_api::log_tap::set(Some(std::sync::Arc::new(|bytes: &[u8]| {
        let mut t = TAP.lock().unwrap_or_else(|e| e.into_inner());
        let before = t.now.lines;
        t.feed(bytes);
        LINES.fetch_add(u64::from(t.now.lines - before), Ordering::Relaxed);
    })));
}

/// Removes the hook: a `*.log` write is no longer counted.
pub fn uninstall() {
    win_api::log_tap::set(None);
}

/// The last second of the log (the caller asks once a second).
pub fn take_second() -> LogSecond {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).second()
}

/// The `[ECTFix]` events of the last second (the caller asks once a second).
pub fn take_ect() -> Vec<EctEvent> {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).take_ect()
}

/// The Search order's `[Search]` lines since the last call, as (event kind, fields), and the latest
/// `search_state` (for `live.json`).
pub fn take_search() -> (Vec<(String, serde_json::Value)>, Option<serde_json::Value>) {
    let mut t = TAP.lock().unwrap_or_else(|e| e.into_inner());
    (std::mem::take(&mut t.search), t.search_state.clone())
}

/// The latest `search_state` line (the Search order's progress), for `live.json`.
pub fn search_state() -> Option<serde_json::Value> {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).search_state.clone()
}

/// The breach orders' counts (live.json's `breach`), once any `[Breach]` line was logged.
pub fn breach() -> Option<serde_json::Value> {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).breach_json()
}

/// The command wheel's counts (live.json's `commands`), once any `[Cmd]` line was logged.
pub fn commands() -> Option<serde_json::Value> {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).commands_json()
}

/// Looks for lines that start with one of these texts, after their `ScriptLog: ` or other tag
/// ([`take_log_hits`]). [`install`] forgets them: call this after it.
pub fn set_log_starts(starts: Vec<String>) {
    let mut t = TAP.lock().unwrap_or_else(|e| e.into_inner());
    t.starts = starts;
    t.hits.clear();
}

/// Adds the log bytes the game had not written yet when its run ended ([`uninstall`] is past).
pub fn feed_tail(bytes: &[u8]) {
    TAP.lock().unwrap_or_else(|e| e.into_inner()).feed(bytes);
}

/// Which of the texts lines started with since the last call: one index per line.
pub fn take_log_hits() -> Vec<usize> {
    std::mem::take(&mut TAP.lock().unwrap_or_else(|e| e.into_inner()).hits)
}

/// Lines logged so far, for the per-frame difference in `slow_frame`.
pub fn total_lines() -> u64 {
    LINES.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command wheel's `[Cmd]` lines (SmartTarget, modern commands) are counted into live.json's
    /// `commands` block: wheel opens and cancels, orders by label, refusals by reason, door checks by
    /// method.
    #[test]
    fn commands_block_counts_cmd_lines() {
        let mut t = LogTap::new();
        assert!(t.commands_json().is_none(), "no block before any [Cmd] line");
        t.feed(b"ScriptLog: [Cmd] wheel open door=R6IORotatingDoor93 closed=True gear=8 labels=0=Open\n");
        t.feed(b"ScriptLog: [Cmd] order team=0 door=R6IORotatingDoor93 order=Open & Clear action=2 sub=-1 zulu=False\n");
        t.feed(b"ScriptLog: [Cmd] wheel cancel\n");
        t.feed(b"ScriptLog: [Cmd] refused: cannot issue team orders\n");
        t.feed(b"ScriptLog: [Cmd] stack_check team=0 door=R6IORotatingDoor93 method=crack contacts=0 crack_deg=20\n");
        t.feed(b"ScriptLog: [Cmd] wheel focus 2 Open & Clear\n");
        assert_eq!(
            t.commands_json().unwrap(),
            serde_json::json!({
                "wheel_opens": 1, "list_opens": 0, "list_backs": 0, "cancels": 1,
                "team_opens": 0, "team_fires": 0, "team_queued": 0, "greys": 0, "fit_ok": null,
                "orders": {"Open & Clear": 1},
                "refusals": {"cannot issue team orders": 1},
                "checks": {"crack": 1}
            })
        );
    }

    /// The breach orders' `[Breach]` lines (SmartTarget, breach slice A) are counted into live.json's
    /// `breach` block: orders by method, outcomes by method and outcome, stalls and refusals.
    #[test]
    fn breach_block_counts_breach_lines() {
        let mut t = LogTap::new();
        assert!(t.breach_json().is_none(), "no block before any [Breach] line");
        t.feed(b"ScriptLog: [Breach] order team=1 door=R6IORotatingDoor93 method=BreachClear carrier=R6Rainbow2 label=Breach_&_Clear zulu=False t=0.0\n");
        t.feed(b"ScriptLog: [Breach] stall team=1 door=R6IORotatingDoor93 method=BreachClear carrier=R6Rainbow2 what=place t=12.0\n");
        t.feed(b"ScriptLog: [Breach] outcome team=1 door=R6IORotatingDoor93 method=BreachClear carrier=R6Rainbow2 outcome=entered deg=90 t=30.5\n");
        t.feed(b"ScriptLog: [Breach] refused team=1 door=R6IORotatingDoor93 method=ShotgunClear reason=no_shotgun\n");
        t.feed(b"ScriptLog: [Breach] status team=1 text=SETTING_BREACH src=int\n");
        assert_eq!(
            t.breach_json().unwrap(),
            serde_json::json!({
                "ordered": {"BreachClear": 1},
                "outcomes": {"BreachClear:entered": 1},
                "stalls": {"place": 1},
                "refused": {"no_shotgun": 1}
            })
        );
    }

    /// The command list's `[Cmd] list ...` lines: opens, backs and closes without an
    /// order (counted with the wheel's cancels); its fires reach `orders` through their `order` lines.
    #[test]
    fn commands_block_counts_list_lines() {
        let mut t = LogTap::new();
        t.feed(b"ScriptLog: [Cmd] list open ctx=closed-door lines=1,2,3,4,5,7,9\n");
        t.feed(b"ScriptLog: [Cmd] list sub 4 Open, Grenade & Clear lines=0,4\n");
        t.feed(b"ScriptLog: [Cmd] list back\n");
        t.feed(b"ScriptLog: [Cmd] list close escape\n");
        t.feed(b"ScriptLog: [Cmd] list open ctx=floor lines=1,2,3,4,5,6,9\n");
        t.feed(b"ScriptLog: [Cmd] list fire line=1 label=Team Move To zulu=False\n");
        t.feed(b"ScriptLog: [Cmd] order team=0 target=PC order=Team Move To action=2 sub=-1 zulu=False\n");
        let j = t.commands_json().unwrap();
        assert_eq!(j["list_opens"], 2, "{j}");
        assert_eq!(j["list_backs"], 1, "{j}");
        assert_eq!(j["cancels"], 1, "{j}");
        assert_eq!(j["orders"], serde_json::json!({"Team Move To": 1}), "{j}");
    }

    /// The command cascade and the TEAM page: opens, greyed-line
    /// focuses, page switches (no cancel), TEAM fires and Zulu-queued lines, and the last fit check.
    #[test]
    fn commands_block_counts_cascade_and_team_lines() {
        let mut t = LogTap::new();
        t.feed(b"ScriptLog: [Cmd] list open ctx=closed-door lines=0,1,2,3,4,5,6,7,8,9
");
        t.feed(b"ScriptLog: [Cmd] list grey line=5.2 reason=No breach charge carried
");
        t.feed(b"ScriptLog: [Cmd] list close switch
");
        t.feed(b"ScriptLog: [Cmd] team open ticks=0,1,2 sel=0
");
        t.feed(b"ScriptLog: [Cmd] team fire code=7001 label=Search teams=1,2 zulu=False
");
        t.feed(b"ScriptLog: [Cmd] team queued code=7005 teams=1,2
");
        t.feed(b"ScriptLog: [Cmd] cascade fit size=640x480 views=3 worst=X gap=4 ok=True
");
        let j = t.commands_json().unwrap();
        for k in ["list_opens", "greys", "team_opens", "team_fires", "team_queued"] {
            assert_eq!(j[k], 1, "{k}: {j}");
        }
        assert_eq!(j["cancels"], 0, "a page switch is no cancel: {j}");
        assert_eq!(j["fit_ok"], true, "{j}");
    }

    #[test]
    fn collections_are_counted_from_the_game_log() {
        let before = gc_runs();
        let mut t = LogTap::new();
        t.feed(b"Log: Collecting garbage\nLog: Garbage: objects: 118406->79573; refs: 1213988\nLog: Level is X\n");
        assert!(gc_runs() > before.min(gc_runs().saturating_sub(1)), "counted");
    }

    const WARN: &str = "ScriptWarning: R6Pawn Embassy.R6Pawn3 (Function R6Engine.R6Pawn.Tick:002A) Accessed None 'm_Controller'\n";

    #[test]
    fn partial_lines_join() {
        let mut t = LogTap::new();
        t.feed(b"Log: one\nLog: tw");
        t.feed(b"o\r\nLog: thr");
        assert_eq!(t.second().lines, 2, "the open line is not counted yet");
        t.feed(b"ee\n");
        assert_eq!(t.second().lines, 1, "it was joined, once");
    }

    #[test]
    fn a_warning_split_across_two_writes_keeps_its_source() {
        let mut t = LogTap::new();
        t.feed(b"ScriptWarning: R6Pawn Embassy.R6Pawn3 (Function R6Eng");
        t.feed(b"ine.R6Pawn.Tick:002A) Accessed None 'm_Con");
        assert_eq!(t.second().warnings, 0, "nothing is counted before the line ends");
        t.feed(b"troller'\n");
        let s = t.second();
        assert_eq!((s.lines, s.warnings, s.accessed_none), (1, 1, 1));
        assert_eq!(s.top, vec![("R6Engine.R6Pawn.Tick".to_owned(), 1)]);
    }

    /// The tap is process-global: this is the only test that touches it.
    #[test]
    fn a_run_starts_the_tap_from_zero_and_its_end_stops_it() {
        install();
        win_api::log_tap::feed(b"a\nb\nc");
        assert_eq!(total_lines(), 2);
        uninstall();
        win_api::log_tap::feed(b"d\n");
        assert_eq!(total_lines(), 2, "after the run, writes are not counted");
        install();
        assert_eq!(total_lines(), 0, "a new run restarts the count");
        win_api::log_tap::feed(b"e\n");
        let s = take_second();
        assert_eq!((total_lines(), s.lines), (1, 1), "nothing of the first run, not its open line");
        set_log_starts(vec!["x".into(), "e".into()]);
        win_api::log_tap::feed(b"Log: e\n");
        assert_eq!(take_log_hits(), [1]);
        assert_eq!(take_log_hits(), [0; 0], "taken once");
        win_api::log_tap::feed(b"Log: e\n");
        install();
        win_api::log_tap::feed(b"Log: e\n");
        assert_eq!(take_log_hits(), [0; 0], "a new run has no texts");
        uninstall();
    }

    #[test]
    fn a_log_line_is_matched_after_its_prefix() {
        let mut t = LogTap::new();
        t.starts = vec!["R6DeathCam 0.7 started".into(), "Takedown".into()];
        t.feed(b"ScriptLog: R6DeathCam 0.7 started R6Rainbow1 health=3\n");
        t.feed(b"R6DeathCam 0.7 started again\nLog: Takedown: x\n");
        assert_eq!(std::mem::take(&mut t.hits), [0, 0, 1]);
        t.feed(b"ScriptLog: no R6DeathCam 0.7 started\nScriptLog: R6DeathCam 0.7\nLog: two words: Takedown\n");
        assert_eq!(t.hits, Vec::<usize>::new(), "only at the start");
        for _ in 0..2 * MAX_HITS {
            t.feed(b"Log: Takedown\n");
        }
        assert_eq!(t.hits.len(), MAX_HITS, "bounded when nobody takes them");
        t.feed(b"R6DeathCam 0.7 started\nLog: Takedown\nR6DeathCam 0.7 started\n");
        assert_eq!(t.hits.len(), MAX_HITS + 1, "still bounded");
        assert_eq!(t.hits.last(), Some(&0), "a noisy text does not hide another one");
    }

    #[test]
    fn script_warning_source_is_parsed() {
        let mut t = LogTap::new();
        t.feed(WARN.as_bytes());
        t.feed(WARN.as_bytes());
        t.feed(b"ScriptWarning: Foo Bar.Foo0 (Function Pkg.Class.State.Func:0007) Divide by zero\n");
        let s = t.second();
        assert_eq!(s.warnings, 3);
        assert_eq!(
            s.top,
            vec![("R6Engine.R6Pawn.Tick".to_owned(), 2), ("Pkg.Class.State.Func".to_owned(), 1)]
        );
        assert!(t.second().top.is_empty(), "a new second starts empty");
    }

    #[test]
    fn accessed_none_counted() {
        let mut t = LogTap::new();
        t.feed(WARN.as_bytes());
        t.feed(b"Log: fine\nScriptWarning: no source here\n");
        let s = t.second();
        assert_eq!((s.lines, s.warnings, s.accessed_none), (3, 2, 1));
        assert_eq!(s.top.len(), 1, "a warning without a function is not attributed");
    }

    #[test]
    fn a_path_search_is_one_event_with_the_host_time_between_its_lines() {
        let mut t = LogTap::new();
        let t0 = Instant::now();
        t.feed_at(b"ScriptLog: [ECTFix] path-begin ECTFixAI4\n", t0);
        t.feed_at(b"ScriptLog: [ECTFix] path-end ECTFixAI4 found False t 123.5\n", t0 + std::time::Duration::from_millis(137));
        let ev = t.take_ect();
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].kind, "ect_path");
        assert_eq!(ev[0].fields["pawn"], "ECTFixAI4");
        assert_eq!(ev[0].fields["found"], false);
        let ms = ev[0].fields["host_ms"].as_f64().unwrap();
        assert!((ms - 137.0).abs() < 1.0, "{ms}");
        assert!(t.take_ect().is_empty(), "taken once");
        // An end with no begin has no time; other lines are plain events; ordinary lines are not events.
        t.feed(b"[ECTFix] path-end Other found True t 1\n");
        t.feed(b"[ECTFix] hit ECTHeavyPawn2 by R6MP1TMilitant1 class R6Terrorist kill 2 stun 0 state FollowLeader t 9\nLog: other\n");
        let ev = t.take_ect();
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert_eq!(ev[0].fields["host_ms"], Value::Null);
        assert_eq!(ev[0].fields["found"], true);
        assert_eq!(ev[1].kind, "ect_fix");
        assert!(ev[1].fields["msg"].as_str().unwrap().starts_with("hit ECTHeavyPawn2 by R6MP1TMilitant1"));
    }

    #[test]
    fn a_flood_of_ect_lines_is_cut_and_said_so() {
        let mut t = LogTap::new();
        for i in 0..(MAX_ECT + 10) {
            t.feed(format!("[ECTFix] state p{i}\n").as_bytes());
        }
        let ev = t.take_ect();
        assert_eq!(ev.len(), MAX_ECT + 1);
        assert!(ev.last().unwrap().fields["msg"].as_str().unwrap().contains("dropped"));
    }

    #[test]
    fn search_lines_become_events_with_typed_fields() {
        let (k, f) = parse_search("[Search] search_pick team=2 sector=14 cost=1203.5 reason=nearest hot=false why=\"two words\"").unwrap();
        assert_eq!(k, "search_pick");
        assert_eq!(f["team"], 2);
        assert_eq!(f["cost"], 1203.5);
        assert_eq!(f["reason"], "nearest");
        assert_eq!(f["hot"], false);
        assert_eq!(f["why"], "two words");
        assert!(parse_search("[Search] note something else").is_none(), "only search_ kinds");
        assert!(parse_search("Log: [SmartTarget] x").is_none());
        let (k, f) = parse_search("ScriptLog: [Search] search_end").unwrap();
        assert_eq!((k.as_str(), f.as_object().unwrap().len()), ("search_end", 0));
    }

    #[test]
    fn the_tap_queues_search_events_and_keeps_the_last_state() {
        let mut t = LogTap::new();
        t.feed(b"[Search] search_start left=3\n[Search] search_state teams=2 left=3\n[Search] search_state teams=2 left=2\nLog: other\n");
        assert_eq!(t.search.len(), 1, "a state line is not an event");
        assert_eq!(t.search[0].0, "search_start");
        assert_eq!(t.search_state.as_ref().unwrap()["left"], 2);
    }

    #[test]
    fn the_overlay_line_for_a_search_state() {
        let (_, st) = parse_search("[Search] search_state teams=2 sectors=41 cleared=17 hot=1 left=3 stalls=0").unwrap();
        assert_eq!(search_overlay_line(&st), "search: teams 2, sectors 41 (cleared 17, hot 1), left 3");
    }

    #[test]
    fn utf16_ascii_reads_as_text() {
        let mut t = LogTap::new();
        let wide: Vec<u8> = "Log: hi\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        t.feed(&wide);
        assert_eq!(t.second().lines, 1);
    }

    #[test]
    fn a_log_without_newlines_does_not_grow_without_bound() {
        let mut t = LogTap::new();
        t.feed(&vec![b'x'; MAX_PARTIAL + 1]);
        assert!(t.partial.is_empty());
    }

    #[test]
    fn the_overlay_line_names_the_worst_source() {
        let mut t = LogTap::new();
        t.feed(WARN.as_bytes());
        let l = t.second().overlay_lines();
        assert_eq!(l[0], "log/s: 1 lines  1 warn  1 none");
        assert_eq!(l[1], "  R6Engine.R6Pawn.Tick x1");
    }

    /// The Fast orders' `[Fast] token` and `[Fast] end` lines are `fast_token` events; its other lines are not.
    #[test]
    fn fast_lines_are_events() {
        let (k, f) = parse_fast("ScriptLog: [Fast] token team=1 gen=3 route=breach state=pending").unwrap();
        assert_eq!(k, "fast_token");
        assert_eq!((f["phase"].as_str(), f["team"].as_i64(), f["gen"].as_i64(), f["route"].as_str(), f["state"].as_str()), (Some("token"), Some(1), Some(3), Some("breach"), Some("pending")));
        let (_, f) = parse_fast("[Fast] end team=1 gen=3 why=finish route=breach promoted=12 exempt=ladder:0,wounded:0,action:2,aiming:1,prone:0 run_share=0.95 lead_moving=40 secs=21.5").unwrap();
        assert_eq!((f["phase"].as_str(), f["why"].as_str(), f["promoted"].as_i64(), f["exempt"].as_str()), (Some("end"), Some("finish"), Some(12), Some("ladder:0,wounded:0,action:2,aiming:1,prone:0")));
        assert_eq!(f["run_share"].as_f64(), Some(0.95));
        assert!(parse_fast("[Fast] unsupported controller=R6RainbowAI").is_none());
        assert!(parse_fast("[Cmd] something").is_none());
    }
}
