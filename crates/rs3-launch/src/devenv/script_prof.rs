//! The script profiler (`RS3_SCRIPT_PROF=1`, or `prof on` in the session's `control` file):
//! UnrealScript function calls counted by function, class, package and mod layer, and their
//! time from the 1 kHz CPU sampler, credited to the innermost script function.
//!
//! The counting is in `hle::script_calls` (call-outs on `UObject::CallFunction` and
//! `ProcessEvent`, installed only while the profiler is on). Here, once a second, the counted
//! `UFunction` pointers are named (`Package.Class[.State].Function`) through the guest's
//! reflection data and added to the current level's totals. A level change (the engine's
//! `GLevel` changes) starts a new level and drops the counts of the second it happened in, so
//! a pointer freed with the old level is never named. At exit the session gets
//! `script-prof.txt`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use win_api::Origin;
use x86_jit::Machine;

use super::guest_reflect::{NotReady, Reflect, layout};
use super::sampler::script::Taken;
use crate::hle::script_calls::{self, Counts};

/// How often the counts are named and added up.
const SECOND: Duration = Duration::from_secs(1);
/// Rows per table in `script-prof.txt`.
const REPORT_ROWS: usize = 200;
/// Functions in `live.json` `script.top`.
const LIVE_TOP: usize = 10;
/// Package file extensions (a package's name is its file's stem).
const PACKAGE_EXTS: [&str; 8] = ["u", "utx", "usx", "ukx", "uax", "umx", "rsm", "unr"];
/// `Core.dll`'s `GSecondsPerCycle` (a double).
const GSECONDS_PER_CYCLE: &str = "?GSecondsPerCycle@@3NA";

/// The mod layer a package file belongs to:
/// - under `Mods\<x>\`: `<x>`;
/// - from the stock game folder: `game`;
/// - from a profile layer: that layer's name (a mod's replacement of a stock file);
/// - from the overlay: `overlay`.
pub fn mod_layer(guest_path: &str, origin: Origin, layers: &[String]) -> String {
    let path = guest_path.replace('/', "\\");
    let mut parts = path.split('\\').filter(|c| !c.is_empty());
    while let Some(c) = parts.next() {
        if c.eq_ignore_ascii_case("mods")
            && let Some(m) = parts.next()
        {
            return m.to_string();
        }
    }
    match origin {
        Origin::Game => "game".into(),
        Origin::Layer(i) => layers.get(i).cloned().unwrap_or_else(|| format!("layer {i}")),
        Origin::Overlay => "overlay".into(),
    }
}

/// Package name (lower case) to the file it was opened from, out of the guest's file opens.
/// When several files have one name, a `Mods\` one wins, then the overlay, then the highest
/// layer, then the game's.
pub fn package_files<'a>(opens: impl IntoIterator<Item = (&'a str, Origin)>) -> HashMap<String, (String, Origin)> {
    let rank = |path: &str, o: Origin| -> (u8, usize) {
        let in_mods = path.to_ascii_lowercase().replace('/', "\\").split('\\').any(|c| c == "mods");
        match (in_mods, o) {
            (true, _) => (3, 0),
            (false, Origin::Overlay) => (2, 0),
            (false, Origin::Layer(i)) => (1, i),
            (false, Origin::Game) => (0, 0),
        }
    };
    let mut out: HashMap<String, (String, Origin)> = HashMap::new();
    for (path, origin) in opens {
        let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
        let Some((stem, ext)) = file.rsplit_once('.') else { continue };
        if !PACKAGE_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            continue;
        }
        let key = stem.to_ascii_lowercase();
        let better = out.get(&key).is_none_or(|(p, o)| rank(path, origin) > rank(p, *o));
        if better {
            out.insert(key, (path.to_string(), origin));
        }
    }
    out
}

/// A named `UFunction`, valid while the object is still the same (same table slot, class, name
/// and outer).
#[derive(Debug, Clone)]
struct Named {
    class_ptr: u32,
    name_index: u32,
    outer: u32,
    /// `Package.Class[.State].Function`, `Package.Class` and `Package`.
    function: String,
    class: String,
    package: String,
}

/// Calls and samples.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub calls: u64,
    pub samples: u64,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        self.calls += o.calls;
        self.samples += o.samples;
    }
}

/// One level's profile.
#[derive(Debug, Clone, Default)]
pub struct LevelProf {
    /// The level's package (the map), `?` before the engine's level could be read.
    pub name: String,
    pub first_frame: u64,
    pub frames: u64,
    /// By `Package.Class[.State].Function`: (class, package, tally).
    pub functions: HashMap<String, (String, String, Tally)>,
    /// Calls of pointers that could not be named (not a live function any more).
    pub unnamed: Tally,
    /// Samples outside any script function.
    pub outside: u64,
    /// `GScriptCycles` over the level's frames, in seconds.
    pub script_seconds: f64,
}

/// A table row: name and tally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub tally: Tally,
}

/// A level's totals rolled up.
#[derive(Debug, Clone, Default)]
pub struct Rollup {
    pub functions: Vec<Row>,
    pub classes: Vec<Row>,
    pub packages: Vec<Row>,
    pub mods: Vec<Row>,
}

impl LevelProf {
    fn new(name: &str, frame: u64) -> LevelProf {
        LevelProf { name: name.to_string(), first_frame: frame, ..Default::default() }
    }

    fn calls(&self) -> u64 {
        self.functions.values().map(|f| f.2.calls).sum::<u64>() + self.unnamed.calls
    }

    /// Functions, classes, packages and mods, most calls first. `files` maps a package (lower
    /// case) to its file; `layers` are the profile's layer names.
    pub fn rollup(&self, files: &HashMap<String, (String, Origin)>, layers: &[String]) -> Rollup {
        let mut functions = Vec::with_capacity(self.functions.len());
        let mut classes: HashMap<&str, Tally> = HashMap::new();
        let mut packages: HashMap<&str, Tally> = HashMap::new();
        for (name, (class, package, t)) in &self.functions {
            functions.push(Row { name: name.clone(), tally: *t });
            classes.entry(class).or_default().add(*t);
            packages.entry(package).or_default().add(*t);
        }
        let mut mods: HashMap<String, Tally> = HashMap::new();
        for (package, t) in &packages {
            let layer = files
                .get(&package.to_ascii_lowercase())
                .map_or_else(|| "?".to_string(), |(path, o)| mod_layer(path, *o, layers));
            mods.entry(layer).or_default().add(*t);
        }
        let rows = |m: HashMap<&str, Tally>| m.into_iter().map(|(n, t)| Row { name: n.to_string(), tally: t }).collect();
        let mut r = Rollup {
            functions,
            classes: rows(classes),
            packages: rows(packages),
            mods: mods.into_iter().map(|(name, tally)| Row { name, tally }).collect(),
        };
        for v in [&mut r.functions, &mut r.classes, &mut r.packages, &mut r.mods] {
            sort_rows(v);
        }
        r
    }
}

/// Most calls first, then most samples, then by name.
fn sort_rows(v: &mut [Row]) {
    v.sort_by(|a, b| {
        b.tally.calls.cmp(&a.tally.calls).then(b.tally.samples.cmp(&a.tally.samples)).then_with(|| a.name.cmp(&b.name))
    });
}

enum Reader {
    Waiting(Option<Instant>),
    Ready(Box<Reflect>),
    Off,
}

/// The profiler.
pub struct ScriptProf {
    on: bool,
    reader: Reader,
    layers: Vec<String>,
    names: HashMap<u32, Named>,
    /// Class pointer to whether it is `Function`.
    function_classes: HashMap<u32, bool>,
    level: LevelProf,
    done: Vec<LevelProf>,
    /// The engine's `GLevel` when last read, and the offset of that property.
    glevel: Option<u32>,
    glevel_offset: Option<Option<u32>>,
    last_second: Option<Instant>,
    /// The last second: calls, samples, and the top functions.
    second: (u64, u64, Vec<Row>),
    seconds_per_cycle: Option<f64>,
    /// Whether this profiler started the CPU sampler (and so stops it).
    started_sampler: bool,
    object_count: u32,
    /// The engine object (`UGameEngine`), for its `GLevel`.
    engine: u32,
    /// The call-outs' shadow-stack mismatches when last turned on.
    mismatches: u64,
}

impl ScriptProf {
    /// An idle profiler; `layers` are the profile's layer names, lowest first.
    pub fn new(layers: Vec<String>) -> ScriptProf {
        ScriptProf {
            on: false,
            reader: Reader::Waiting(None),
            layers,
            names: HashMap::new(),
            function_classes: HashMap::new(),
            level: LevelProf::new("?", 0),
            done: Vec::new(),
            glevel: None,
            glevel_offset: None,
            last_second: None,
            second: (0, 0, Vec::new()),
            seconds_per_cycle: None,
            started_sampler: false,
            object_count: 0,
            engine: 0,
            mismatches: 0,
        }
    }

    /// A profiler over an already-made reader (tests on synthetic memory).
    pub fn with_reflect(r: Reflect, layers: Vec<String>) -> ScriptProf {
        ScriptProf { reader: Reader::Ready(Box::new(r)), ..ScriptProf::new(layers) }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// The level being profiled now.
    pub fn level(&self) -> &LevelProf {
        &self.level
    }

    /// The levels finished so far, in order.
    pub fn finished(&self) -> &[LevelProf] {
        &self.done
    }

    /// Adds one second's counts and samples. `level` is the engine's level now (its `GLevel`
    /// and the level's package name), `None` when it can't be read. A different level than
    /// before finishes the current one and drops these counts.
    pub fn absorb(&mut self, m: &mut Machine, frame: u64, level: Option<(u32, String)>, counts: Counts, samples: Taken) {
        let Reader::Ready(r) = &self.reader else { return };
        if let Some((glevel, name)) = level
            && self.glevel != Some(glevel)
        {
            // A new level: the old one is done, and this second's counts may hold pointers the
            // level change freed. Names and class verdicts may be stale too.
            self.glevel = Some(glevel);
            let mut old = std::mem::replace(&mut self.level, LevelProf::new(&name, frame));
            old.frames = frame.saturating_sub(old.first_frame);
            if old.calls() > 0 || old.name != "?" {
                self.done.push(old);
            }
            self.names.clear();
            self.function_classes.clear();
            r.forget();
            self.second = (0, 0, Vec::new());
            return;
        }
        // A garbage collection (the object table shrank): names may have been freed.
        let count = r.object_count(m);
        if count < self.object_count {
            r.forget();
            self.function_classes.clear();
        }
        self.object_count = count;
        self.level.frames = frame.saturating_sub(self.level.first_frame);
        self.level.outside += u64::from(samples.outside);
        let mut by_ptr: HashMap<u32, Tally> = HashMap::with_capacity(counts.len());
        for (f, n) in counts {
            by_ptr.entry(f).or_default().calls += u64::from(n);
        }
        for (f, n) in samples.by_fn {
            by_ptr.entry(f).or_default().samples += u64::from(n);
        }
        self.level.unnamed.samples += u64::from(samples.dropped);
        let (mut calls, mut sampled) = (0, u64::from(samples.dropped));
        let mut second: HashMap<String, Tally> = HashMap::new();
        for (f, t) in by_ptr {
            calls += t.calls;
            sampled += t.samples;
            match name_of(r, m, &mut self.names, &mut self.function_classes, f) {
                Some(n) => {
                    let e = self.level.functions.entry(n.function.clone()).or_insert_with(|| (n.class.clone(), n.package.clone(), Tally::default()));
                    e.2.add(t);
                    second.entry(n.function.clone()).or_default().add(t);
                }
                None => self.level.unnamed.add(t),
            }
        }
        let mut top: Vec<Row> = second.into_iter().map(|(name, tally)| Row { name, tally }).collect();
        sort_rows(&mut top);
        top.truncate(LIVE_TOP);
        self.second = (calls, sampled, top);
    }

    /// Turns the profiler on or off; returns the events to log.
    pub fn set_on(&mut self, m: &mut Machine, on: bool, frame: u64) -> Vec<(&'static str, Value)> {
        let mut events = Vec::new();
        if on == self.on {
            return events;
        }
        if on {
            let Some(core) = m.module_handle(Some("core.dll")) else {
                events.push(("warn", json!({"frame": frame, "what": "script_prof", "error": "Core.dll is not loaded"})));
                return events;
            };
            match script_calls::install(m, core) {
                Ok(true) => {}
                Ok(false) => {
                    events.push(("warn", json!({"frame": frame, "what": "script_prof", "error": "Core.dll is not 1.60 build 412: no call-outs"})));
                    return events;
                }
                Err(e) => {
                    events.push(("warn", json!({"frame": frame, "what": "script_prof", "error": e.to_string()})));
                    return events;
                }
            }
            // Start from now: nothing counted or sampled before belongs to this run.
            script_calls::take_counts(m);
            self.mismatches = script_calls::stats(m).map_or(0, |s| s.mismatches);
            if !super::sampler::active() {
                self.started_sampler = super::sampler::start(1000);
            }
            super::sampler::script::take();
            self.last_second = None;
        } else {
            // The last part-second: counted, so kept, unless it straddles a level change.
            let (counts, samples) = (script_calls::take_counts(m), super::sampler::script::take());
            if let Err(e) = script_calls::uninstall(m) {
                events.push(("warn", json!({"frame": frame, "what": "script_prof", "error": e.to_string()})));
            }
            let level = self.level_now(m);
            self.absorb(m, frame, level, counts, samples);
            // `RS3_SAMPLE` may have wanted the sampler too: it keeps running then.
            if std::mem::take(&mut self.started_sampler) && std::env::var_os("RS3_SAMPLE").is_none() {
                super::sampler::stop();
            }
        }
        self.on = on;
        events.push(("script_prof", json!({"frame": frame, "on": on})));
        events
    }

    /// After each frame: adds the frame's script cycles, and once a second the counts. One
    /// branch when off.
    pub fn frame(&mut self, m: &mut Machine, frame: u64, now: Instant, engine: u32, script_cycles: Option<u32>) -> Vec<(&'static str, Value)> {
        let mut events = Vec::new();
        if !self.on {
            return events;
        }
        // A return was found only in another guest thread's shadow stack: the stacks no longer
        // describe the guest, so stop (the guest's own returns are unaffected).
        if script_calls::stats(m).is_some_and(|s| s.mismatches > self.mismatches) {
            events.push((
                "warn",
                json!({"frame": frame, "what": "script_prof", "error": "a script return matched another guest thread's shadow stack: profiler off"}),
            ));
            events.extend(self.set_on(m, false, frame));
            return events;
        }
        if let Reader::Waiting(last) = self.reader
            && last.is_none_or(|t| now.saturating_duration_since(t) >= SECOND)
        {
            match Reflect::probe(m) {
                Ok(r) => self.reader = Reader::Ready(Box::new(r)),
                Err(NotReady::Later) => self.reader = Reader::Waiting(Some(now)),
                Err(NotReady::Mismatch(why)) => {
                    self.reader = Reader::Off;
                    events.push(("warn", json!({"frame": frame, "what": "script_prof", "error": why})));
                }
            }
        }
        if let Some(c) = script_cycles {
            let spc = *self.seconds_per_cycle.get_or_insert_with(|| seconds_per_cycle(m).unwrap_or(1e-9));
            self.level.script_seconds += f64::from(c) * spc;
        }
        if self.last_second.is_none_or(|t| now.saturating_duration_since(t) >= SECOND) {
            self.last_second = Some(now);
            self.engine = engine;
            let level = self.level_now(m);
            let (counts, samples) = (script_calls::take_counts(m), super::sampler::script::take());
            match self.reader {
                Reader::Ready(_) => self.absorb(m, frame, level, counts, samples),
                // Not named yet (the game is still booting), or never (a layout mismatch).
                _ => {
                    let calls: u64 = counts.values().map(|&n| u64::from(n)).sum();
                    self.level.unnamed.add(Tally { calls, samples: samples.script() });
                    self.level.outside += u64::from(samples.outside);
                }
            }
        }
        events
    }

    /// The engine's level now: its `GLevel` and the level's package name.
    fn level_now(&mut self, m: &mut Machine) -> Option<(u32, String)> {
        let Reader::Ready(r) = &self.reader else { return None };
        let engine = self.engine;
        if engine == 0 {
            return None;
        }
        let offset = match self.glevel_offset {
            Some(o) => o,
            None => {
                let class = m.mem().read_u32(engine.wrapping_add(layout::OBJ_CLASS)).ok()?;
                let o = r.find_property(m, class, "GLevel").map(|p| p.offset);
                self.glevel_offset = Some(o);
                o
            }
        }?;
        let glevel = m.mem().read_u32(engine.wrapping_add(offset)).ok().filter(|&l| l != 0)?;
        let package = m.mem().read_u32(glevel.wrapping_add(0x18)).ok().filter(|&p| p != 0)?;
        Some((glevel, r.object_name(m, package)?))
    }

    /// `live.json`'s `script`.
    pub fn telemetry(&self, m: &Machine) -> Value {
        let st = script_calls::stats(m).unwrap_or_default();
        json!({
            "on": self.on,
            "level": self.level.name,
            "calls_per_s": self.second.0,
            "samples_per_s": self.second.1,
            "top": self.second.2.iter().map(|r| json!({"fn": r.name, "calls": r.tally.calls, "samples": r.tally.samples})).collect::<Vec<_>>(),
            "calls": st.calls,
            "deepest": st.deepest,
            "unwound": st.unwound,
            "untracked": st.untracked,
            "mismatches": st.mismatches,
        })
    }

    /// The overlay's lines, at most `max`.
    pub fn lines(&self, max: usize) -> Vec<String> {
        if max == 0 || !self.on {
            return Vec::new();
        }
        let mut out = vec![format!(
            "script: {} calls/s, {} samples/s ({})",
            self.second.0, self.second.1, self.level.name
        )];
        for r in self.second.2.iter().take(max - 1) {
            out.push(format!("{:>7} {:>4} {}", r.tally.calls, r.tally.samples, r.name));
        }
        out
    }

    /// Whether there is anything to report.
    pub fn has_data(&self) -> bool {
        self.level.calls() > 0 || !self.done.is_empty()
    }

    /// `script-prof.txt`: each level's functions, classes, packages and mods.
    pub fn report(&self, m: &Machine) -> String {
        use std::fmt::Write;
        let files = m
            .ext::<win_api::WinState>()
            .map(|st| package_files(st.vfs_opens.iter().map(|(p, o)| (p.as_str(), *o))))
            .unwrap_or_default();
        let st = script_calls::stats(m).unwrap_or_default();
        let mut out = String::new();
        let _ = writeln!(out, "# Script profile (RS3_SCRIPT_PROF). Calls: counted at UObject::CallFunction and at");
        let _ = writeln!(out, "# ProcessEvent's call of the function (natives called by opcode are not counted).");
        let _ = writeln!(out, "# Samples: the 1 kHz game-thread CPU sampler, credited to the innermost script");
        let _ = writeln!(out, "# function (1 sample = 1 ms, natives called from it included). See docs/devenv.md.");
        let _ = writeln!(
            out,
            "# call-outs: {} calls, deepest shadow stack {}, unwound frames {}, untracked calls {}, thread mismatches {}",
            st.calls, st.deepest, st.unwound, st.untracked, st.mismatches
        );
        for l in self.done.iter().chain(std::iter::once(&self.level)) {
            if l.calls() == 0 && l.frames == 0 {
                continue;
            }
            let frames = l.frames.max(1) as f64;
            let r = l.rollup(&files, &self.layers);
            let script: u64 = l.functions.values().map(|f| f.2.samples).sum::<u64>() + l.unnamed.samples;
            let _ = writeln!(out, "\n== level {}: frames {}..{} ({} frames)", l.name, l.first_frame, l.first_frame + l.frames, l.frames);
            let _ = writeln!(
                out,
                "calls {} ({:.0}/frame), functions {}, unnamed calls {}",
                l.calls(),
                l.calls() as f64 / frames,
                l.functions.len(),
                l.unnamed.calls
            );
            let _ = writeln!(
                out,
                "samples: in script {} ({:.3} ms/frame), outside script {}; Game Script (GScriptCycles) {:.3} ms/frame",
                script,
                script as f64 / frames,
                l.outside,
                l.script_seconds * 1000.0 / frames
            );
            let by_samples = |rows: &[Row]| {
                let mut v = rows.to_vec();
                v.sort_by(|a, b| b.tally.samples.cmp(&a.tally.samples).then(b.tally.calls.cmp(&a.tally.calls)).then_with(|| a.name.cmp(&b.name)));
                v
            };
            let (fn_time, class_time) = (by_samples(&r.functions), by_samples(&r.classes));
            for (title, order, rows) in [
                ("functions", "most calls", &r.functions),
                ("functions", "most samples", &fn_time),
                ("classes", "most calls", &r.classes),
                ("classes", "most samples", &class_time),
                ("packages", "most calls", &r.packages),
                ("mods", "most calls", &r.mods),
            ] {
                let _ = writeln!(out, "\n{title} (top {} of {}, {order} first)", REPORT_ROWS.min(rows.len()), rows.len());
                let _ = writeln!(out, "{:>12} {:>10} {:>8} {:>9}  name", "calls", "per frame", "samples", "ms/frame");
                for row in rows.iter().take(REPORT_ROWS) {
                    let t = row.tally;
                    let _ = writeln!(
                        out,
                        "{:>12} {:>10.1} {:>8} {:>9.3}  {}",
                        t.calls,
                        t.calls as f64 / frames,
                        t.samples,
                        t.samples as f64 / frames,
                        row.name
                    );
                }
            }
        }
        out
    }
}

/// `GSecondsPerCycle` from `Core.dll`.
fn seconds_per_cycle(m: &Machine) -> Option<f64> {
    let at = m.get_proc_address(m.module_handle(Some("core.dll"))?, GSECONDS_PER_CYCLE)?;
    let mut b = [0u8; 8];
    m.mem().read_bytes(at, &mut b).ok()?;
    Some(f64::from_le_bytes(b)).filter(|s| s.is_finite() && *s > 0.0)
}

/// The name of the `UFunction` at `f`, from the cache while the object is unchanged, else read
/// afresh. None when `f` is not a live function object.
fn name_of(
    r: &Reflect,
    m: &mut Machine,
    names: &mut HashMap<u32, Named>,
    function_classes: &mut HashMap<u32, bool>,
    f: u32,
) -> Option<Named> {
    let read = |m: &Machine, a: u32| m.mem().read_u32(a).ok();
    let class = read(m, f.wrapping_add(layout::OBJ_CLASS))?;
    let name_index = read(m, f.wrapping_add(layout::OBJ_NAME))?;
    let outer = read(m, f.wrapping_add(OBJ_OUTER))?;
    if !r.is_live(m, f, class) {
        names.remove(&f);
        return None;
    }
    if let Some(n) = names.get(&f)
        && (n.class_ptr, n.name_index, n.outer) == (class, name_index, outer)
    {
        return Some(n.clone());
    }
    let is_function = match function_classes.get(&class) {
        Some(&v) => v,
        None => {
            let v = r.object_name(m, class).as_deref() == Some("Function");
            function_classes.insert(class, v);
            v
        }
    };
    if !is_function {
        return None;
    }
    // Outers: the class (or a state, then the class), then the package.
    let mut chain = Vec::new();
    let mut o = outer;
    while o != 0 && chain.len() < 8 {
        let kind = read(m, o.wrapping_add(layout::OBJ_CLASS)).and_then(|c| r.object_name(m, c))?;
        chain.push((r.object_name(m, o)?, kind));
        o = read(m, o.wrapping_add(OBJ_OUTER))?;
    }
    let (package, _) = chain.last()?.clone();
    let class_at = chain.iter().position(|(_, k)| k == "Class")?;
    let class_name = format!("{package}.{}", chain[class_at].0);
    let mut function = class_name.clone();
    for (n, _) in chain[..class_at].iter().rev() {
        function.push('.');
        function.push_str(n);
    }
    function.push('.');
    function.push_str(&r.object_name(m, f)?);
    let n = Named { class_ptr: class, name_index, outer, function, class: class_name, package };
    names.insert(f, n.clone());
    Some(n)
}

/// `UObject::Outer`.
const OBJ_OUTER: u32 = 0x18;

#[cfg(test)]
mod tests {
    use super::super::guest_reflect::world::{self, World};
    use super::*;

    /// A package with a class (and a state of it) holding functions, as Core lays them out:
    /// the function's outer is its class or state, the state's the class, the class's the
    /// package.
    struct Script {
        w: World,
        tick: u32,
        begin_state: u32,
        touch: u32,
    }

    fn script() -> Script {
        let mut w = World::new();
        let class_class = w.m.mem().read_u32(w.base + layout::OBJ_CLASS).unwrap();
        let package = w.class("Package", 0);
        let function = w.class("Function", 0);
        let state = w.class("State", 0);
        for c in [package, function, state] {
            w.set(c + layout::OBJ_CLASS, class_class);
        }
        let outer = |w: &mut World, name: &str, class: u32, outer: u32| {
            let o = w.object(name, class);
            w.set(o + 0x18, outer);
            o
        };
        let r6engine = outer(&mut w, "R6Engine", package, 0);
        let engine = outer(&mut w, "Engine", package, 0);
        let pawn = outer(&mut w, "R6Pawn", class_class, r6engine);
        let actor = outer(&mut w, "Actor", class_class, engine);
        let dying = outer(&mut w, "Dying", state, pawn);
        let tick = outer(&mut w, "Tick", function, pawn);
        let begin_state = outer(&mut w, "BeginState", function, dying);
        let touch = outer(&mut w, "Touch", function, actor);
        Script { w, tick, begin_state, touch }
    }

    fn reflect(w: &mut World) -> Reflect {
        let ge = w.get_entry;
        Reflect::probe_at(&mut w.m, world::OBJECTS, ge).expect("the layout checks out")
    }

    fn counts(v: &[(u32, u32)]) -> Counts {
        v.iter().copied().collect()
    }

    fn row(name: &str, calls: u64, samples: u64) -> Row {
        Row { name: name.into(), tally: Tally { calls, samples } }
    }

    #[test]
    fn counts_roll_up_to_class_and_package() {
        let mut s = script();
        let r = reflect(&mut s.w);
        let mut p = ScriptProf::with_reflect(r, Vec::new());
        let level = Some((0x5000, "Training".to_string()));
        p.absorb(&mut s.w.m, 10, level.clone(), counts(&[]), Taken::default());
        p.absorb(
            &mut s.w.m,
            70,
            level.clone(),
            counts(&[(s.tick, 5), (s.begin_state, 2), (s.touch, 3)]),
            Taken { by_fn: vec![(s.tick, 4)], outside: 6, dropped: 0 },
        );
        p.absorb(&mut s.w.m, 130, level, counts(&[(s.tick, 1)]), Taken::default());
        let l = p.level();
        assert_eq!((l.name.as_str(), l.outside, l.unnamed), ("Training", 6, Tally::default()));
        let r = l.rollup(&HashMap::new(), &[]);
        assert_eq!(
            r.functions,
            [row("R6Engine.R6Pawn.Tick", 6, 4), row("Engine.Actor.Touch", 3, 0), row("R6Engine.R6Pawn.Dying.BeginState", 2, 0)]
        );
        assert_eq!(r.classes, [row("R6Engine.R6Pawn", 8, 4), row("Engine.Actor", 3, 0)]);
        assert_eq!(r.packages, [row("R6Engine", 8, 4), row("Engine", 3, 0)]);
        assert_eq!(r.mods, [row("?", 11, 4)], "no file was opened for either package");
    }

    #[test]
    fn package_maps_to_mod_layer() {
        let layers = ["ce-base".to_string(), "ect".to_string()];
        assert_eq!(mod_layer(r"..\Mods\SupplyDrop\System\x.u", Origin::Layer(0), &layers), "SupplyDrop");
        assert_eq!(mod_layer("C:/RS3/mods/IronWrath/System/IW.u", Origin::Game, &layers), "IronWrath");
        assert_eq!(mod_layer(r"..\System\Engine.u", Origin::Game, &layers), "game");
        assert_eq!(mod_layer(r"..\System\ECT_Main.u", Origin::Layer(1), &layers), "ect");
        assert_eq!(mod_layer(r"..\System\R6Game.u", Origin::Overlay, &layers), "overlay");
        // A package's file comes from the guest's opens: `.int` files and other names are not
        // packages, and a mod's copy beats the stock one.
        let files = package_files([
            (r"..\System\R6Game.int", Origin::Game),
            (r"..\System\R6Game.u", Origin::Game),
            (r"..\System\x.u", Origin::Game),
            (r"..\Mods\SupplyDrop\System\x.u", Origin::Layer(0)),
            (r"..\Maps\Embassy.rsm", Origin::Game),
        ]);
        assert_eq!(files["r6game"], (r"..\System\R6Game.u".to_string(), Origin::Game));
        assert_eq!(files["x"].0, r"..\Mods\SupplyDrop\System\x.u");
        assert!(files.contains_key("embassy"));
        // Rolled up: the package's layer.
        let mut s = script();
        let r = reflect(&mut s.w);
        let mut p = ScriptProf::with_reflect(r, layers.to_vec());
        let level = Some((0x5000, "Training".to_string()));
        p.absorb(&mut s.w.m, 0, level.clone(), counts(&[]), Taken::default());
        p.absorb(&mut s.w.m, 60, level, counts(&[(s.tick, 5), (s.touch, 3)]), Taken::default());
        let files = package_files([
            (r"..\System\Engine.u", Origin::Game),
            (r"..\Mods\SupplyDrop\System\R6Engine.u", Origin::Layer(0)),
        ]);
        let r = p.level().rollup(&files, &layers);
        assert_eq!(r.mods, [row("SupplyDrop", 5, 0), row("game", 3, 0)]);
    }

    /// The profiler on over the synthetic call-outs (no `Core.dll`): `CallFunction` at
    /// `code.call`.
    fn hooked(s: &mut Script) -> (ScriptProf, crate::hle::script_calls::synth::Synth) {
        let r = reflect(&mut s.w);
        let mut p = ScriptProf::with_reflect(r, Vec::new());
        let code = crate::hle::script_calls::synth::write(&mut s.w.m, world::CODE + 0x400, world::DATA + 0xF_0000);
        assert!(script_calls::install_at(&mut s.w.m, code.call, code.site, code.trampoline).unwrap());
        p.on = true;
        (p, code)
    }

    #[test]
    fn prof_off_keeps_the_last_part_second() {
        let mut s = script();
        let (mut p, code) = hooked(&mut s);
        for _ in 0..3 {
            s.w.m.call_this(code.call, 0x55, &[0, 0, s.tick]).unwrap();
        }
        let ev = p.set_on(&mut s.w.m, false, 60);
        assert!(!p.is_on() && !script_calls::is_installed(&s.w.m));
        assert!(ev.iter().any(|(k, v)| *k == "script_prof" && v["on"] == false), "{ev:?}");
        let tick = p.level().functions.get("R6Engine.R6Pawn.Tick").map(|f| f.2.calls);
        assert_eq!(tick, Some(3), "calls since the last second are kept: {:?}", p.level().functions);
    }

    #[test]
    fn a_shadow_stack_mismatch_turns_the_profiler_off_with_one_warning() {
        let mut s = script();
        let (mut p, _) = hooked(&mut s);
        script_calls::stats_mut(&mut s.w.m).unwrap().mismatches = 1;
        let ev = p.frame(&mut s.w.m, 10, Instant::now(), 0, None);
        let warns = ev.iter().filter(|(k, v)| *k == "warn" && v["what"] == "script_prof").count();
        assert_eq!(warns, 1, "{ev:?}");
        assert!(!p.is_on() && !script_calls::is_installed(&s.w.m));
        assert!(p.frame(&mut s.w.m, 11, Instant::now(), 0, None).is_empty(), "off: nothing more");
    }

    #[test]
    fn level_change_resets() {
        let mut s = script();
        let r = reflect(&mut s.w);
        let mut p = ScriptProf::with_reflect(r, Vec::new());
        let a = Some((0x5000, "Entry".to_string()));
        let b = Some((0x6000, "Embassy".to_string()));
        p.absorb(&mut s.w.m, 0, a.clone(), counts(&[]), Taken::default());
        p.absorb(&mut s.w.m, 60, a, counts(&[(s.tick, 5)]), Taken { by_fn: vec![(s.tick, 2)], outside: 1, dropped: 0 });
        // The level changes: the old level's objects go (`Tick`'s table slot is emptied and
        // its memory reused), and this second's counts straddle the change.
        let index = s.w.m.mem().read_u32(s.tick + layout::OBJ_INDEX).unwrap();
        let table = s.w.m.mem().read_u32(world::OBJECTS).unwrap();
        s.w.set(table + 4 * index, 0);
        p.absorb(&mut s.w.m, 120, b.clone(), counts(&[(s.tick, 7), (s.touch, 1)]), Taken { by_fn: vec![(s.tick, 3)], outside: 0, dropped: 0 });
        assert_eq!(p.finished().len(), 1);
        let old = &p.finished()[0];
        assert_eq!((old.name.as_str(), old.first_frame, old.frames), ("Entry", 0, 120));
        assert_eq!(old.functions["R6Engine.R6Pawn.Tick"].2, Tally { calls: 5, samples: 2 });
        let new = p.level();
        assert_eq!((new.name.as_str(), new.first_frame), ("Embassy", 120));
        assert!(new.functions.is_empty() && new.unnamed == Tally::default(), "the straddling second is dropped");
        // The freed pointer is not named from the old cache: its calls are unnamed.
        p.absorb(&mut s.w.m, 180, b, counts(&[(s.tick, 4), (s.touch, 2)]), Taken::default());
        let new = p.level();
        assert_eq!(new.unnamed.calls, 4);
        assert!(!new.functions.contains_key("R6Engine.R6Pawn.Tick"), "{:?}", new.functions.keys());
        assert_eq!(new.functions["Engine.Actor.Touch"].2.calls, 2);
        assert_eq!(new.frames, 60);
    }
}
