//! Unreal's own per-frame stats (`GStats`, an `FStats` in `Engine.dll`) read from the host:
//! the engine's cycle counters (frame, render, script, actor tick, physics, collision...) and
//! counts (triangles, sections, packets...), each with the label the engine registered for it.
//! Read-only. The layout is the 1.60 one in `docs/re/fstats-1.60.md`, checked on every read:
//! a mismatch turns the reader off (one warning) instead of reading garbage.
//!
//! The main loop clears the stats at the start of each frame (`FStats::Clear`) and stores the
//! frame's total and script cycles at its end, so a sample taken after `game.frame` and before
//! the next one holds the whole frame.

use std::collections::HashMap;

use serde_json::{Value, json};
use x86_jit::Machine;

/// `Engine.dll` and `Core.dll` exports.
pub const GSTATS: &str = "?GStats@@3VFStats@@A";
pub const GSECONDS_PER_CYCLE: &str = "?GSecondsPerCycle@@3NA";

/// Offsets in the 1.60 `FStats` (`docs/re/fstats-1.60.md`). Every array is a `TArray`
/// (data, count, capacity).
pub mod layout {
    /// The values of the stats registered as `DWORD` (data type 0): `TArray<INT>`.
    pub const DWORD_VALUES: u32 = 0x1c;
    /// Their labels, "<section> <description>": `TArray<FString>`.
    pub const DWORD_LABELS: u32 = 0x40;
    /// The values of the stats registered as `FLOAT` (data type 1): `TArray<FLOAT>`.
    pub const FLOAT_VALUES: u32 = 0x4c;
    pub const FLOAT_LABELS: u32 = 0x70;
    /// One `TArray` per stats type (render, game, ..., net), of 12-byte entries:
    /// (index in its data type's values, data type, unit).
    pub const BY_TYPE: u32 = 0xac;
    pub const TYPES: u32 = 7;
    pub const ENTRY: u32 = 12;
    /// The unit of a cycle counter: shown in milliseconds through `GSecondsPerCycle`.
    pub const UNIT_CYCLES: u32 = 6;
    /// Data type 2 (strings) is not sampled.
    pub const DATA_STRING: u32 = 2;
}

/// Upper bounds a sane `FStats` stays under (1.60 registers under 100 stats).
const MAX_STATS: u32 = 1024;
const MAX_LABEL: u32 = 256;

/// One registered stat: where its value is and what it is.
#[derive(Debug, Clone, PartialEq)]
struct Stat {
    label: String,
    float: bool,
    index: u32,
    cycles: bool,
}

/// The reader.
pub struct EngineStats {
    gstats: u32,
    seconds_per_cycle: u32,
    /// The registered stats, read again when the registration counts change.
    stats: Vec<Stat>,
    counts: Vec<u32>,
    /// Set once on a layout mismatch: the reader is off from then on.
    off: Option<String>,
    warned: bool,
    /// `GSecondsPerCycle` at the last sample.
    spc: Option<f64>,
}

impl EngineStats {
    /// The reader over the game's `GStats` (`Engine.dll`) and `GSecondsPerCycle` (`Core.dll`),
    /// or None while either module or export is missing.
    pub fn new(m: &mut Machine) -> Option<EngineStats> {
        let export = |m: &Machine, module, name| m.get_proc_address(m.module_handle(Some(module))?, name);
        let gstats = export(m, "engine.dll", GSTATS)?;
        let spc = export(m, "core.dll", GSECONDS_PER_CYCLE)?;
        Some(Self::at(gstats, spc))
    }

    /// The reader over an `FStats` at `gstats` and a `GSecondsPerCycle` (a double) at `spc`.
    pub fn at(gstats: u32, seconds_per_cycle: u32) -> EngineStats {
        EngineStats { gstats, seconds_per_cycle, stats: Vec::new(), counts: Vec::new(), off: None, warned: false, spc: None }
    }

    /// The why of a layout mismatch, once (the reader is off after it).
    pub fn take_warning(&mut self) -> Option<String> {
        if self.warned {
            return None;
        }
        let w = self.off.clone()?;
        self.warned = true;
        Some(w)
    }

    /// The labels of the stats that are times (cycle counters, sampled in milliseconds).
    pub fn times(&self) -> Vec<String> {
        self.stats.iter().filter(|s| s.cycles).map(|s| s.label.clone()).collect()
    }

    /// The guest's `GSecondsPerCycle` at the last sample that read values.
    pub fn seconds_per_cycle(&self) -> Option<f64> {
        self.spc
    }

    /// Whether a layout mismatch turned the reader off.
    pub fn is_off(&self) -> bool {
        self.off.is_some()
    }

    /// Every numeric stat now: (label, value). Cycle counters are in milliseconds; counts are
    /// as the engine keeps them. Empty before the engine registered its stats, and after a
    /// layout mismatch.
    pub fn sample(&mut self, m: &mut Machine) -> Vec<(String, f64)> {
        if self.off.is_some() {
            return Vec::new();
        }
        match self.read(m) {
            Ok(v) => v,
            Err(why) => {
                self.off = Some(why);
                self.stats.clear();
                Vec::new()
            }
        }
    }

    fn read(&mut self, m: &Machine) -> Result<Vec<(String, f64)>, String> {
        let g = self.gstats;
        let dwords = array(m, g + layout::DWORD_VALUES)?;
        let floats = array(m, g + layout::FLOAT_VALUES)?;
        let mut counts = vec![dwords.1, floats.1];
        let mut types = Vec::new();
        for t in 0..layout::TYPES {
            let a = array(m, g + layout::BY_TYPE + layout::ENTRY * t)?;
            counts.push(a.1);
            types.push(a);
        }
        if counts != self.counts {
            self.stats = self.register(m, dwords.1, floats.1, &types)?;
            self.counts = counts;
        }
        if self.stats.is_empty() {
            return Ok(Vec::new());
        }
        let spc = read_f64(m, self.seconds_per_cycle)?;
        // Our translator's time-stamp counter counts nanoseconds; real CPUs count 0.2-1 ns.
        if !(1e-11..1e-6).contains(&spc) {
            return Err(format!("GSecondsPerCycle is {spc}"));
        }
        self.spc = Some(spc);
        let mut out = Vec::with_capacity(self.stats.len());
        for s in &self.stats {
            let (data, _) = if s.float { floats } else { dwords };
            let raw = read_u32(m, data.wrapping_add(4 * s.index))?;
            let v = if s.float { f64::from(f32::from_bits(raw)) } else { f64::from(raw) };
            out.push((s.label.clone(), if s.cycles { v * spc * 1000.0 } else { v }));
        }
        Ok(out)
    }

    /// The registered stats, from the per-type lists, checked against the value arrays.
    fn register(&self, m: &Machine, dwords: u32, floats: u32, types: &[(u32, u32)]) -> Result<Vec<Stat>, String> {
        let g = self.gstats;
        let labels = [array(m, g + layout::DWORD_LABELS)?, array(m, g + layout::FLOAT_LABELS)?];
        if labels[0].1 != dwords || labels[1].1 != floats {
            return Err(format!(
                "{} labels for {dwords} DWORD stats, {} for {floats} FLOAT stats",
                labels[0].1, labels[1].1
            ));
        }
        let mut out = Vec::new();
        for &(data, n) in types {
            for i in 0..n {
                let e = data.wrapping_add(layout::ENTRY * i);
                let (index, kind, unit) = (read_u32(m, e)?, read_u32(m, e + 4)?, read_u32(m, e + 8)?);
                if kind == layout::DATA_STRING {
                    continue;
                }
                let (count, labels) = match kind {
                    0 => (dwords, labels[0]),
                    1 => (floats, labels[1]),
                    _ => return Err(format!("a stat of data type {kind}")),
                };
                if index >= count || unit > layout::UNIT_CYCLES {
                    return Err(format!("a stat at index {index} of {count}, unit {unit}"));
                }
                let label = fstring(m, labels.0.wrapping_add(12 * index))?;
                out.push(Stat { label, float: kind == 1, index, cycles: unit == layout::UNIT_CYCLES });
            }
        }
        // Stats sharing a label: a call count and its time (`Hardware DrawPrimitive`), or in
        // and out counts (`Net Packets`). The times get " ms"; the rest are numbered from #2.
        let mut uses = HashMap::<String, u32>::new();
        for s in &out {
            *uses.entry(s.label.clone()).or_default() += 1;
        }
        for s in out.iter_mut().filter(|s| s.cycles && uses[&s.label] > 1) {
            s.label.push_str(" ms");
        }
        let mut seen = HashMap::<String, u32>::new();
        for s in &mut out {
            let n = seen.entry(s.label.clone()).or_default();
            *n += 1;
            if *n > 1 {
                s.label = format!("{} #{n}", s.label);
            }
        }
        Ok(out)
    }
}

fn read_u32(m: &Machine, addr: u32) -> Result<u32, String> {
    m.mem().read_u32(addr).map_err(|_| format!("unreadable at {addr:#x}"))
}

fn read_f64(m: &Machine, addr: u32) -> Result<f64, String> {
    m.mem().read_f64(addr).map_err(|_| format!("unreadable at {addr:#x}"))
}

/// A `TArray` (data, count), checked: the count fits the capacity and a sane bound.
fn array(m: &Machine, at: u32) -> Result<(u32, u32), String> {
    let (data, n, max) = (read_u32(m, at)?, read_u32(m, at + 4)?, read_u32(m, at + 8)?);
    if n > max || n > MAX_STATS || (n > 0 && data == 0) {
        return Err(format!("the array at {at:#x} holds {n} of {max} at {data:#x}"));
    }
    Ok((data, n))
}

/// An `FString` (a `TArray<TCHAR>` whose count includes the NUL).
fn fstring(m: &Machine, at: u32) -> Result<String, String> {
    let (data, n) = array(m, at)?;
    if n > MAX_LABEL {
        return Err(format!("a label of {n} characters"));
    }
    let mut units = Vec::with_capacity(n as usize);
    for i in 0..n {
        match m.mem().read_u16(data.wrapping_add(2 * i)).map_err(|_| format!("unreadable at {data:#x}"))? {
            0 => break,
            u => units.push(u),
        }
    }
    Ok(String::from_utf16_lossy(&units))
}

/// A second of samples: each stat's mean and maximum, for `live.json` and `stats.jsonl`.
#[derive(Default)]
pub struct Second {
    frames: u32,
    /// Label to (sum, max), in the engine's order.
    sums: Vec<(String, f64, f64)>,
    at: HashMap<String, usize>,
    last: Value,
}

impl Second {
    /// Adds one frame's sample.
    pub fn push(&mut self, sample: &[(String, f64)]) {
        if sample.is_empty() {
            return;
        }
        self.frames += 1;
        for (label, v) in sample {
            let i = *self.at.entry(label.clone()).or_insert_with(|| {
                self.sums.push((label.clone(), 0.0, f64::MIN));
                self.sums.len() - 1
            });
            let s = &mut self.sums[i];
            s.1 += v;
            s.2 = s.2.max(*v);
        }
    }

    /// The second so far as `{"frames", "mean": {label: v}, "max": {label: v}, "ms": [label]}`
    /// (None when no frame was sampled), and a new second started. `times` are the labels that
    /// are times in milliseconds ([`EngineStats::times`]); the rest are counts. The result is
    /// also kept for [`Second::last`].
    pub fn take(&mut self, times: &[String]) -> Option<Value> {
        if self.frames == 0 {
            return None;
        }
        let n = f64::from(self.frames);
        let round = |v: f64| (v * 1000.0).round() / 1000.0;
        let mean: serde_json::Map<String, Value> =
            self.sums.iter().map(|(l, s, _)| (l.clone(), round(s / n).into())).collect();
        let max: serde_json::Map<String, Value> =
            self.sums.iter().map(|(l, _, m)| (l.clone(), round(*m).into())).collect();
        let v = json!({"frames": self.frames, "mean": mean, "max": max, "ms": times});
        *self = Second { last: v.clone(), ..Second::default() };
        Some(v)
    }

    /// The last second taken (`null` before the first).
    pub fn last(&self) -> &Value {
        &self.last
    }

    /// The overlay's lines from the last second: the frame, script and actor-tick times, then
    /// the other most expensive stats in milliseconds, at most `max` lines.
    pub fn lines(&self, max: usize) -> Vec<String> {
        let Some(mean) = self.last["mean"].as_object() else {
            return if max == 0 { Vec::new() } else { vec!["stats: waiting for the engine".into()] };
        };
        let ms = |k: &str| mean.get(k).and_then(Value::as_f64);
        let mut out = Vec::new();
        let head: Vec<String> = [("Frame Frame", "frame"), ("Game Script", "script"), ("Game Actor", "actor")]
            .iter()
            .filter_map(|(k, short)| ms(k).map(|v| format!("{short} {v:.2}")))
            .collect();
        out.push(format!("stats ms: {}", head.join("  ")));
        let mut rest: Vec<(&String, f64)> = mean
            .iter()
            .filter(|(k, _)| !["Frame Frame", "Game Script", "Game Actor"].contains(&k.as_str()))
            .filter(|(k, _)| self.cycles(k))
            .filter_map(|(k, v)| v.as_f64().map(|v| (k, v)))
            .collect();
        rest.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.extend(rest.iter().map(|(k, v)| format!("  {k} {v:.2}")));
        out.truncate(max);
        out
    }

    /// Whether a stat of the last second is a time.
    fn cycles(&self, label: &str) -> bool {
        self.last["ms"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(label)))
    }
}

#[cfg(test)]
mod tests {
    use guest_mem::{GuestMemory, Prot};

    use super::*;

    const DATA: u32 = 0x3100_0000;
    const GSTATS: u32 = DATA;
    const SPC: u32 = DATA + 0x200;

    /// A synthetic `FStats` laid out as 1.60's, with `GSecondsPerCycle` = 1 ns.
    struct World {
        m: Machine,
        heap: u32,
    }

    impl World {
        fn new() -> World {
            let mut mem = GuestMemory::new().unwrap();
            mem.map(DATA, 0x10_0000, Prot::RW).unwrap();
            mem.write_f64(SPC, 1e-9).unwrap();
            World { m: Machine::new(mem).unwrap(), heap: DATA + 0x1000 }
        }

        fn alloc(&mut self, size: u32) -> u32 {
            let p = self.heap;
            self.heap += size.next_multiple_of(16);
            p
        }

        fn set(&mut self, addr: u32, v: u32) {
            self.m.mem_mut().write_u32(addr, v).unwrap();
        }

        /// Appends a 12-byte element to the `TArray` at `at`; returns the element's address.
        fn push(&mut self, at: u32, elem: u32) -> u32 {
            let mem = self.m.mem();
            let (mut data, n) = (mem.read_u32(at).unwrap(), mem.read_u32(at + 4).unwrap());
            if data == 0 {
                data = self.alloc(64 * elem);
                self.set(at, data);
                self.set(at + 8, 64);
            }
            self.set(at + 4, n + 1);
            data + elem * n
        }

        fn fstring(&mut self, at: u32, s: &str) {
            let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
            let data = self.alloc(2 * units.len() as u32);
            for (k, u) in units.iter().enumerate() {
                self.m.mem_mut().write_u16(data + 2 * k as u32, *u).unwrap();
            }
            self.set(at, data);
            self.set(at + 4, units.len() as u32);
            self.set(at + 8, units.len() as u32);
        }

        /// `FStats::RegisterStats`: a value, a label and an entry in the type's list.
        fn register(&mut self, ty: u32, float: bool, section: &str, desc: &str, unit: u32) -> u32 {
            let (values, labels) = if float {
                (layout::FLOAT_VALUES, layout::FLOAT_LABELS)
            } else {
                (layout::DWORD_VALUES, layout::DWORD_LABELS)
            };
            let v = self.push(GSTATS + values, 4);
            let index = (v - self.m.mem().read_u32(GSTATS + values).unwrap()) / 4;
            let l = self.push(GSTATS + labels, 12);
            self.fstring(l, &format!("{section} {desc}"));
            let e = self.push(GSTATS + layout::BY_TYPE + layout::ENTRY * ty, 12);
            self.set(e, index);
            self.set(e + 4, u32::from(float));
            self.set(e + 8, unit);
            v
        }
    }

    fn value(s: &[(String, f64)], label: &str) -> f64 {
        s.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("{label} in {s:?}")).1
    }

    #[test]
    fn stats_reads_names_and_values() {
        let mut w = World::new();
        let mut st = EngineStats::at(GSTATS, SPC);
        assert!(st.sample(&mut w.m).is_empty(), "nothing registered yet");
        let tris = w.register(0, false, "BSP", "Triangles", 0);
        let sections = w.register(0, false, "BSP", "Sections", 0);
        let speed = w.register(6, true, "Net", "Speed", 0);
        // In and out counts share a label; so do a call count and its time (`Hardware`).
        let p_in = w.register(6, false, "Net", "Packets", 2);
        let p_out = w.register(6, false, "Net", "Packets", 0);
        let draw_ms = w.register(5, false, "Hardware", "DrawPrimitive", layout::UNIT_CYCLES);
        let draws = w.register(5, false, "Hardware", "DrawPrimitive", 0);
        w.set(tris, 1234);
        w.set(sections, 7);
        w.m.mem_mut().write_u32(speed, 2.5f32.to_bits()).unwrap();
        w.set(p_in, 3);
        w.set(p_out, 4);
        w.set(draw_ms, 3_000_000);
        w.set(draws, 51);
        let s = st.sample(&mut w.m);
        let labels: Vec<&str> = s.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "BSP Triangles",
                "BSP Sections",
                "Hardware DrawPrimitive ms",
                "Hardware DrawPrimitive",
                "Net Speed",
                "Net Packets",
                "Net Packets #2"
            ]
        );
        assert_eq!(value(&s, "Hardware DrawPrimitive"), 51.0);
        assert!((value(&s, "Hardware DrawPrimitive ms") - 3.0).abs() < 1e-9);
        assert_eq!(st.seconds_per_cycle(), Some(1e-9));
        assert_eq!(value(&s, "BSP Triangles"), 1234.0);
        assert_eq!(value(&s, "BSP Sections"), 7.0);
        assert_eq!(value(&s, "Net Speed"), 2.5);
        assert_eq!((value(&s, "Net Packets"), value(&s, "Net Packets #2")), (3.0, 4.0));
        // The next frame's values.
        w.set(tris, 99);
        assert_eq!(value(&st.sample(&mut w.m), "BSP Triangles"), 99.0);
        assert!(st.take_warning().is_none());
    }

    #[test]
    fn cycles_convert_to_ms() {
        let mut w = World::new();
        let script = w.register(1, false, "Game", "Script", layout::UNIT_CYCLES);
        let count = w.register(1, false, "Game", "Count", 0);
        // 2.5 million cycles at 1 ns a cycle: 2.5 ms. A count stays a count.
        w.set(script, 2_500_000);
        w.set(count, 2_500_000);
        let mut st = EngineStats::at(GSTATS, SPC);
        let s = st.sample(&mut w.m);
        assert!((value(&s, "Game Script") - 2.5).abs() < 1e-9, "{s:?}");
        assert_eq!(value(&s, "Game Count"), 2_500_000.0);
        // A real CPU's rate: 0.25 ns a cycle.
        w.m.mem_mut().write_f64(SPC, 0.25e-9).unwrap();
        let s = st.sample(&mut w.m);
        assert!((value(&s, "Game Script") - 0.625).abs() < 1e-9, "{s:?}");
        // Unsigned: a long frame's count above 2^31 is not negative.
        w.set(script, 3_000_000_000);
        w.m.mem_mut().write_f64(SPC, 1e-9).unwrap();
        assert!((value(&st.sample(&mut w.m), "Game Script") - 3000.0).abs() < 1e-6);
    }

    #[test]
    fn layout_mismatch_disables() {
        let mut w = World::new();
        w.register(0, false, "Frame", "Frame", layout::UNIT_CYCLES);
        let mut st = EngineStats::at(GSTATS, SPC);
        assert_eq!(st.sample(&mut w.m).len(), 1);
        // The values array claims more than its capacity.
        w.set(GSTATS + layout::DWORD_VALUES + 4, 100);
        assert!(st.sample(&mut w.m).is_empty());
        assert!(st.is_off());
        let why = st.take_warning().expect("one warning");
        assert!(why.contains("100 of 64"), "{why}");
        assert!(st.take_warning().is_none(), "only once");
        // It stays off, even once the memory looks right again.
        w.set(GSTATS + layout::DWORD_VALUES + 4, 1);
        assert!(st.sample(&mut w.m).is_empty());

        // An entry past its values, a bad data type, and a bad cycle rate each disable it too.
        for case in 0..3 {
            let mut w = World::new();
            let e = w.register(0, false, "Frame", "Frame", layout::UNIT_CYCLES);
            let entry = w.m.mem().read_u32(GSTATS + layout::BY_TYPE).unwrap();
            match case {
                0 => w.set(entry, 5),
                1 => w.set(entry + 4, 7),
                _ => w.m.mem_mut().write_f64(SPC, 1.0).unwrap(),
            }
            w.set(e, 1);
            let mut st = EngineStats::at(GSTATS, SPC);
            assert!(st.sample(&mut w.m).is_empty(), "case {case}");
            assert!(st.take_warning().is_some(), "case {case}");
        }
    }

    #[test]
    fn a_second_has_means_and_maxima() {
        let mut sec = Second::default();
        let times = ["Frame Frame".to_string(), "Game Script".to_string(), "Mesh Skel".to_string()];
        assert!(sec.take(&times).is_none());
        assert_eq!(sec.lines(4), ["stats: waiting for the engine"]);
        let f = |a: f64, b: f64| {
            vec![
                ("Frame Frame".to_string(), a),
                ("Game Script".to_string(), b),
                ("Mesh Skel".to_string(), 0.5),
                ("BSP Triangles".to_string(), 900.0),
            ]
        };
        sec.push(&f(10.0, 1.0));
        sec.push(&f(20.0, 3.0));
        let v = sec.take(&times).unwrap();
        assert_eq!(v["frames"], 2);
        assert_eq!(v["mean"]["Frame Frame"], 15.0);
        assert_eq!(v["max"]["Game Script"], 3.0);
        assert_eq!(sec.last(), &v);
        assert_eq!(v["ms"][2], "Mesh Skel");
        assert!(sec.take(&times).is_none(), "a new second started");
        // The head line, then the other times, largest first; counts are left out.
        assert_eq!(sec.lines(4), ["stats ms: frame 15.00  script 2.00", "  Mesh Skel 0.50"]);
        assert!(sec.lines(0).is_empty());
    }
}
