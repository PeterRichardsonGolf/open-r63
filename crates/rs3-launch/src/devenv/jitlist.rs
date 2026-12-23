//! The translation list: which guest blocks a run translated, saved at exit so the next run
//! can translate them early, a few milliseconds a frame while the menus show, instead of in
//! the middle of a mission (a cold block costs about 0.2 ms, and a new room or a new weapon
//! brings hundreds at once: a hitch).
//!
//! The player's list holds addresses and a hash of the guest bytes each block was made from,
//! never machine code. A block is translated early only when its bytes still hash the same, so a
//! different game build, mod set or patch makes entries stale (skipped), never wrong. A
//! missing, truncated or damaged file is an empty list: a cold start.
//!
//! The shipped seed holds addresses and lengths only, no hashes of anyone's game bytes (see
//! [`Seed`]). The player's machine fingerprints its own loaded code at run time, after a check
//! that the seed's modules are the ones loaded.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use x86_jit::{Machine, Pretranslated, TranslationRecord};

const HEADER: &str = "rs3-jit-list 1";
/// More than this many records are not kept (the file stays under a few MB).
pub const MAX_RECORDS: usize = 120_000;

/// The file text for `records`.
pub fn encode(records: &[TranslationRecord]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(records.len() * 40 + 64);
    s.push_str(HEADER);
    s.push('\n');
    for r in records.iter().take(MAX_RECORDS) {
        write!(s, "{:x} {:x} ", r.entry, r.hash).ok();
        for (i, (lo, hi)) in r.spans.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            write!(s, "{lo:x}-{hi:x}").ok();
        }
        s.push('\n');
    }
    // The count closes the file: a file cut short has no valid last line.
    writeln!(s, "end {}", records.len().min(MAX_RECORDS)).ok();
    s
}

/// The records in `text`; empty when the header, a line or the closing count is wrong.
pub fn decode(text: &str) -> Vec<TranslationRecord> {
    parse(text).unwrap_or_default()
}

fn parse(text: &str) -> Option<Vec<TranslationRecord>> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut out = Vec::new();
    let mut closed = false;
    for line in lines {
        if closed {
            return None;
        }
        if let Some(n) = line.strip_prefix("end ") {
            if n.parse::<usize>().ok()? != out.len() {
                return None;
            }
            closed = true;
            continue;
        }
        let mut f = line.split(' ');
        let entry = u32::from_str_radix(f.next()?, 16).ok()?;
        let hash = u64::from_str_radix(f.next()?, 16).ok()?;
        let mut spans = Vec::new();
        for part in f.next()?.split(',') {
            let (lo, hi) = part.split_once('-')?;
            let (lo, hi) = (u32::from_str_radix(lo, 16).ok()?, u32::from_str_radix(hi, 16).ok()?);
            if hi <= lo {
                return None;
            }
            spans.push((lo, hi));
        }
        if f.next().is_some() {
            return None;
        }
        out.push(TranslationRecord { entry, spans, hash });
    }
    closed.then_some(out)
}

const SEED_HEADER: &str = "rs3-jit-seed 1";

/// A module the seed's addresses belong to, as the seed's maker saw it: the facts a PE header
/// states (name, where it was mapped, its size, its link time stamp), not a hash of its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedModule {
    /// Lowercase base file name.
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub stamp: u32,
}

/// One block of the seed: where it starts and the guest ranges it was made from. No hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedRecord {
    pub entry: u32,
    pub spans: Vec<(u32, u32)>,
    /// Bit i set: a range sits in [`Seed::modules`]`[i]`. A block can run across modules (a call
    /// into another DLL is followed), so it needs every one of them to be the loaded build.
    pub modules: u64,
}

/// The shipped seed: blocks that fights, deaths and ragdolls translate, recorded from scripted
/// Embassy runs of game build 412 (`tools/perf/jit-seed.sh`). Entries and byte ranges plus the
/// modules they sit in; nothing derived from the game's bytes. A first run has no list of its own;
/// the seed lets it translate those blocks early too, after the module identity check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seed {
    pub modules: Vec<SeedModule>,
    pub records: Vec<SeedRecord>,
}

impl Seed {
    /// The file text: header, `mod name base size stamp` lines, one `entry ranges` line per
    /// record, closing count.
    pub fn encode(&self) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(self.records.len() * 24 + 256);
        s.push_str(SEED_HEADER);
        s.push('\n');
        for m in &self.modules {
            writeln!(s, "mod {} {:x} {:x} {:x}", m.name, m.base, m.size, m.stamp).ok();
        }
        for r in &self.records {
            write!(s, "{:x} ", r.entry).ok();
            for (i, (lo, hi)) in r.spans.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write!(s, "{lo:x}-{hi:x}").ok();
            }
            s.push('\n');
        }
        writeln!(s, "end {}", self.records.len()).ok();
        s
    }

    /// The seed in `text`; empty when the header, a line, a closing count is wrong, a record has a
    /// range outside every module, or there are more than 64 modules.
    pub fn decode(text: &str) -> Seed {
        Self::parse(text).unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Seed> {
        let mut lines = text.lines();
        if lines.next()? != SEED_HEADER {
            return None;
        }
        let mut seed = Seed::default();
        let mut closed = false;
        for line in lines {
            if closed {
                return None;
            }
            if let Some(n) = line.strip_prefix("end ") {
                if n.parse::<usize>().ok()? != seed.records.len() {
                    return None;
                }
                closed = true;
                continue;
            }
            if let Some(rest) = line.strip_prefix("mod ") {
                if !seed.records.is_empty() {
                    return None;
                }
                let mut f = rest.split(' ');
                let name = f.next()?.to_string();
                let mut hex = || u32::from_str_radix(f.next()?, 16).ok();
                let (base, size, stamp) = (hex()?, hex()?, hex()?);
                if f.next().is_some() || name.is_empty() || size == 0 || base.checked_add(size).is_none() {
                    return None;
                }
                if seed.modules.len() == 64 {
                    return None;
                }
                seed.modules.push(SeedModule { name, base, size, stamp });
                continue;
            }
            let mut f = line.split(' ');
            let entry = u32::from_str_radix(f.next()?, 16).ok()?;
            let mut spans = Vec::new();
            for part in f.next()?.split(',') {
                let (lo, hi) = part.split_once('-')?;
                let (lo, hi) = (u32::from_str_radix(lo, 16).ok()?, u32::from_str_radix(hi, 16).ok()?);
                if hi <= lo {
                    return None;
                }
                spans.push((lo, hi));
            }
            if f.next().is_some() {
                return None;
            }
            // Every range inside some module (a range outside every module cannot be checked).
            let mut modules = 0u64;
            for &(lo, hi) in &spans {
                let i = seed.modules.iter().position(|m| lo >= m.base && hi <= m.base + m.size)?;
                modules |= 1 << i;
            }
            seed.records.push(SeedRecord { entry, spans, modules });
        }
        closed.then_some(seed)
    }
}

/// The shipped seed, gzipped (`data/jit-seed-1.60.gz`, embedded in the binary).
static SEED_GZ: &[u8] = include_bytes!("../../../../data/jit-seed-1.60.gz");

/// The shipped seed.
pub fn shipped_seed() -> Seed {
    decode_seed(SEED_GZ)
}

/// The seed of a gzipped file; empty when it is damaged.
pub fn decode_seed(gz: &[u8]) -> Seed {
    use std::io::Read;
    let mut text = String::new();
    match flate2::read::GzDecoder::new(gz).read_to_string(&mut text) {
        Ok(_) => Seed::decode(&text),
        Err(_) => Seed::default(),
    }
}

/// A seed as a gzipped file.
pub fn encode_seed(seed: &Seed) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(seed.encode().as_bytes()).ok();
    z.finish().unwrap_or_default()
}

/// A module as this run loaded it: where, how big, and the link time stamp of its PE header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub base: u32,
    pub size: u32,
    pub stamp: u32,
}

/// Whether a seed module is the one this run has loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModState {
    /// Same name, base, size and stamp: its records are fair game.
    Match,
    /// Loaded, but another build or another place: its records are skipped.
    Mismatch,
    /// Not loaded (yet): its records wait.
    NotLoaded,
}

/// Compares a seed module with what the run has loaded under that name.
pub fn module_state(want: &SeedModule, have: Option<Identity>) -> ModState {
    match have {
        None => ModState::NotLoaded,
        Some(i) if i.base == want.base && i.size == want.size && i.stamp == want.stamp => ModState::Match,
        Some(_) => ModState::Mismatch,
    }
}

/// The run's loaded module `name`, with the stamp read from its PE header in guest memory.
pub fn loaded_identity(m: &Machine, name: &str) -> Option<Identity> {
    let base = m.module_handle(Some(name))?;
    let size = m.module(base)?.size;
    let mem = m.mem();
    let nt = mem.read_u32(base.checked_add(0x3c)?).ok()?;
    let stamp = mem.read_u32(base.checked_add(nt)?.checked_add(8)?).ok()?;
    Some(Identity { base, size, stamp })
}

/// Every module this run has loaded as seed-file `mod` lines (for the seed's maker:
/// `RS3_JIT_MODULES=<file>` writes them at exit).
pub fn modules_text(m: &Machine) -> String {
    let mut s = String::new();
    for img in m.modules() {
        if let Some(id) = loaded_identity(m, &img.name) {
            s.push_str(&format!("mod {} {:x} {:x} {:x}\n", img.name.to_ascii_lowercase(), id.base, id.size, id.stamp));
        }
    }
    s
}

/// The list file for a set of mod layers inside the player's data folder.
pub fn path_for(data_dir: &Path, layers: &[PathBuf], start_mod: Option<&str>) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for &x in b.iter().chain(&[0]) {
            h = (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for l in layers {
        eat(l.file_name().unwrap_or_default().as_encoded_bytes());
    }
    eat(start_mod.unwrap_or("").as_bytes());
    data_dir.join("cache").join(format!("jit-{h:016x}.txt"))
}

/// Reads a list; a missing or unreadable file is an empty list.
pub fn load(path: &Path) -> Vec<TranslationRecord> {
    std::fs::read_to_string(path).map(|t| decode(&t)).unwrap_or_default()
}

/// Writes a list through a temporary file, so a crash never leaves half of one.
pub fn save(path: &Path, records: &[TranslationRecord]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, encode(records))?;
    std::fs::rename(&tmp, path)
}

/// How a loaded record fared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fate {
    Pending,
    /// Translated, or already there.
    Handled,
    /// The guest bytes changed: dropped at the next save.
    Stale,
    /// Not mapped (a module that loads later): tried again, kept in the file.
    Unmapped,
}

/// Feeds a loaded list, then the seed, to the translator in slices.
pub struct Pretranslator {
    list: Vec<TranslationRecord>,
    seed: Seed,
    /// One per record: the list's first, the seed's after.
    fate: Vec<Fate>,
    mods: Vec<ModState>,
    /// Reads a seed module's identity from the machine (a test swaps it).
    identity: fn(&Machine, &str) -> Option<Identity>,
    next: usize,
    retries: u8,
    retry_at: Option<Instant>,
    pub done: usize,
    pub stale: usize,
    /// Seed blocks skipped because their module is another build or place.
    pub module_skipped: usize,
    /// The seed's fingerprints taken from this run's own guest bytes, and the time they took.
    pub fingerprints: usize,
    pub fingerprint_time: Duration,
    pub spent: Duration,
}

const RETRY_EVERY: Duration = Duration::from_secs(10);
const MAX_RETRIES: u8 = 3;

impl Pretranslator {
    pub fn new(list: Vec<TranslationRecord>) -> Self {
        Self::with_seed(list, Seed::default())
    }

    /// The player's `list` first, then the `seed`'s blocks.
    pub fn with_seed(list: Vec<TranslationRecord>, seed: Seed) -> Self {
        Self {
            fate: vec![Fate::Pending; list.len() + seed.records.len()],
            mods: vec![ModState::NotLoaded; seed.modules.len()],
            identity: loaded_identity,
            list,
            seed,
            next: 0,
            retries: 0,
            retry_at: None,
            done: 0,
            stale: 0,
            module_skipped: 0,
            fingerprints: 0,
            fingerprint_time: Duration::ZERO,
            spent: Duration::ZERO,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.next >= self.total() && (self.retries >= MAX_RETRIES || !self.fate.contains(&Fate::Unmapped))
    }

    /// Records to go through: the player's and the seed's.
    pub fn total(&self) -> usize {
        self.list.len() + self.seed.records.len()
    }

    /// Records from the seed.
    pub fn seed_len(&self) -> usize {
        self.seed.records.len()
    }

    /// Translates entries until `budget` is spent (checked after each one, so a slice runs
    /// over by at most one block). When the list is through, entries whose code was not
    /// mapped are tried again every 10 s, a few times.
    pub fn step(&mut self, m: &mut Machine, budget: Duration) {
        let t0 = Instant::now();
        if self.next >= self.total() && self.retries < MAX_RETRIES {
            let due = self.retry_at.is_none_or(|t| t0 >= t);
            if due && self.fate.contains(&Fate::Unmapped) {
                self.retries += 1;
                self.retry_at = Some(t0 + RETRY_EVERY);
                self.next = 0;
            }
        }
        // Module identity first: one look per seed module a slice, not one per record.
        if self.next < self.total() {
            for (st, sm) in self.mods.iter_mut().zip(&self.seed.modules) {
                if *st != ModState::Match {
                    *st = module_state(sm, (self.identity)(m, &sm.name));
                }
            }
        }
        while self.next < self.total() && t0.elapsed() < budget {
            let i = self.next;
            self.next += 1;
            if matches!(self.fate[i], Fate::Handled | Fate::Stale) {
                continue;
            }
            self.fate[i] = if i < self.list.len() {
                match m.pretranslate(&self.list[i]) {
                    Pretranslated::Done => {
                        self.done += 1;
                        Fate::Handled
                    }
                    Pretranslated::Present | Pretranslated::Failed => Fate::Handled,
                    Pretranslated::Stale => {
                        self.stale += 1;
                        Fate::Stale
                    }
                    Pretranslated::Unmapped => Fate::Unmapped,
                }
            } else {
                self.seed_step(m, i - self.list.len())
            };
        }
        self.spent += t0.elapsed();
    }

    /// The state of the modules a block needs: a mismatch in any one skips it, any one not
    /// loaded yet makes it wait, else all match.
    fn need(&self, mask: u64) -> ModState {
        let mut state = ModState::Match;
        for (i, st) in self.mods.iter().enumerate() {
            if (mask >> i) & 1 == 0 {
                continue;
            }
            match st {
                ModState::Mismatch => return ModState::Mismatch,
                ModState::NotLoaded => state = ModState::NotLoaded,
                ModState::Match => {}
            }
        }
        state
    }

    /// One seed block: its modules must be the loaded build; then its ranges are fingerprinted from
    /// this run's own guest bytes (the hash the player's list would hold: unmapped means nothing
    /// to translate) and the block is translated from those bytes.
    fn seed_step(&mut self, m: &mut Machine, k: usize) -> Fate {
        let r = &self.seed.records[k];
        match self.need(r.modules) {
            ModState::NotLoaded => return Fate::Unmapped,
            ModState::Mismatch => {
                self.module_skipped += 1;
                return Fate::Stale;
            }
            ModState::Match => {}
        }
        if m.is_translated(r.entry) {
            return Fate::Handled;
        }
        let t = Instant::now();
        let fingerprint = m.fingerprint(&r.spans);
        self.fingerprint_time += t.elapsed();
        self.fingerprints += 1;
        if fingerprint.is_none() {
            // A range outside what is mapped: nothing to translate.
            self.stale += 1;
            return Fate::Stale;
        }
        if m.pretranslate_here(r.entry) == Pretranslated::Done {
            self.done += 1;
        }
        Fate::Handled
    }

    /// The records to save: what this run translated, then the loaded entries it did not get
    /// to or could not place yet (a short run does not forget the rest), without the stale
    /// ones. The seed is not saved: it ships with the binary.
    pub fn merged(&self, m: &Machine) -> Vec<TranslationRecord> {
        let mut out = m.translation_log();
        let mut seen: std::collections::HashSet<u32> = out.iter().map(|r| r.entry).collect();
        for (r, f) in self.list.iter().zip(&self.fate) {
            if matches!(f, Fate::Pending | Fate::Unmapped) && seen.insert(r.entry) {
                out.push(r.clone());
            }
        }
        out.truncate(MAX_RECORDS);
        out
    }
}

/// The list wired into a run: loaded at the start, fed to the translator a slice a frame,
/// saved every couple of minutes and at exit.
pub struct JitList {
    path: PathBuf,
    pre: Pretranslator,
    budget: Duration,
    last_save: Instant,
    saved_blocks: usize,
    frames: FrameMedian,
}

/// A frame that took longer than this gets no slice, unless frames here are always that long
/// (see [`slice_allowed`]).
const BUSY_FRAME: Duration = Duration::from_millis(12);

/// Whether a frame that took `took` gets a pretranslation slice, given the median of the recent
/// frames. A frame is skipped when it is a spike: over twice the median, and over the fixed
/// [`BUSY_FRAME`]. A fixed gate alone starved the list on slow machines: a slower machine whose mission
/// frames are 15-16 ms never got a slice, and the blocks a firefight needs were translated
/// mid-fight (stalls of 200-1000 ms) although the list held them.
fn slice_allowed(took: Duration, median: Option<Duration>) -> bool {
    let limit = median.map_or(BUSY_FRAME, |m| (m * 2).max(BUSY_FRAME));
    took < limit
}

/// The median of the last [`FrameMedian::LEN`] frame times.
#[derive(Default)]
struct FrameMedian {
    ring: Vec<Duration>,
    next: usize,
}

impl FrameMedian {
    const LEN: usize = 64;
    /// Fewer frames than this and there is no median yet.
    const MIN: usize = 16;

    fn push(&mut self, d: Duration) {
        if self.ring.len() < Self::LEN {
            self.ring.push(d);
        } else {
            self.ring[self.next] = d;
            self.next = (self.next + 1) % Self::LEN;
        }
    }

    fn median(&self) -> Option<Duration> {
        if self.ring.len() < Self::MIN {
            return None;
        }
        let mut v = self.ring.clone();
        v.sort_unstable();
        Some(v[v.len() / 2])
    }
}
const SAVE_EVERY: Duration = Duration::from_secs(120);

impl JitList {
    /// `None` in native mode (nothing is translated, so the file is neither read nor written),
    /// without a data folder, or with `RS3_JIT_PRE=0`. `RS3_JIT_PRE_MS` sets the slice (default 3 ms).
    pub fn open(
        data_dir: Option<&Path>,
        layers: &[PathBuf],
        start_mod: Option<&str>,
        exec: x86_jit::ExecMode,
    ) -> Option<Self> {
        if exec == x86_jit::ExecMode::Native {
            eprintln!("[jit] translation list: not used, the game's code runs natively");
            return None;
        }
        let dir = data_dir?;
        if std::env::var("RS3_JIT_PRE").as_deref() == Ok("0") {
            return None;
        }
        let ms = std::env::var("RS3_JIT_PRE_MS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(3.0);
        let path = path_for(dir, layers, start_mod);
        let own = load(&path);
        // RS3_JIT_SEED=0: no seed. RS3_JIT_SEED=<file>: that gzipped list instead of the shipped one.
        let seed = match std::env::var("RS3_JIT_SEED").as_deref() {
            Ok("0") => Seed::default(),
            Ok(f) if !f.is_empty() && f != "1" => std::fs::read(f).map(|b| decode_seed(&b)).unwrap_or_default(),
            _ => shipped_seed(),
        };
        let pre = Pretranslator::with_seed(own, seed);
        eprintln!(
            "[jit] translation list: {} blocks, {} from the seed ({})",
            pre.total(),
            pre.seed_len(),
            path.display()
        );
        Some(Self {
            path,
            pre,
            budget: Duration::from_secs_f64(ms.max(0.0) / 1000.0),
            last_save: Instant::now(),
            saved_blocks: 0,
            frames: FrameMedian::default(),
        })
    }

    /// Once a frame, after the game's work. `frame` is the frame just run, `took` its time.
    pub fn tick(&mut self, m: &mut Machine, frame: u64, took: Duration) {
        // Frame 0 loads the engine and its modules; entries of modules not yet there wait.
        let median = self.frames.median();
        self.frames.push(took);
        if frame > 0 && slice_allowed(took, median) && !self.pre.is_finished() {
            self.pre.step(m, self.budget);
            if self.pre.is_finished() {
                eprintln!(
                    "[jit] pretranslated {} of {} blocks ({} stale, {} in another build's module) in {:.0} ms \
                     ({} seed fingerprints, {:.2} ms)",
                    self.pre.done,
                    self.pre.total(),
                    self.pre.stale,
                    self.pre.module_skipped,
                    self.pre.spent.as_secs_f64() * 1000.0,
                    self.pre.fingerprints,
                    self.pre.fingerprint_time.as_secs_f64() * 1000.0
                );
            }
        }
        if self.last_save.elapsed() >= SAVE_EVERY {
            self.save(m);
        }
    }

    /// Writes the list (this run's translations and the loaded entries still to come) unless
    /// nothing new was translated since the last write.
    pub fn save(&mut self, m: &Machine) {
        self.last_save = Instant::now();
        // For the seed's maker: the modules this run loaded (tools/perf/jit-seed.sh).
        if let Some(f) = std::env::var_os("RS3_JIT_MODULES") {
            std::fs::write(f, modules_text(m)).ok();
        }
        let n = m.blocks_translated();
        if n == self.saved_blocks {
            return;
        }
        self.saved_blocks = n;
        let records = self.pre.merged(m);
        if let Err(e) = save(&self.path, &records) {
            eprintln!("[jit] translation list not saved: {e}");
        }
    }

    /// Blocks translated early so far and the time that took in ms (the frame trace's
    /// `pre_blocks` and `pre_ms`, so a frame's own translation can be told from the list's).
    pub fn progress(&self) -> (usize, f64) {
        (self.pre.done, self.pre.spent.as_secs_f64() * 1000.0)
    }

    pub fn stats(&self) -> serde_json::Value {
        serde_json::json!({
            "list": self.pre.total(),
            "pretranslated": self.pre.done,
            "stale": self.pre.stale,
            "module_skipped": self.pre.module_skipped,
            "seed_fingerprints": self.pre.fingerprints,
            "seed_fingerprint_ms": self.pre.fingerprint_time.as_secs_f64() * 1000.0,
            "pretranslate_ms": self.pre.spent.as_secs_f64() * 1000.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(entry: u32, spans: &[(u32, u32)], hash: u64) -> TranslationRecord {
        TranslationRecord {
            entry,
            spans: spans.to_vec(),
            hash,
        }
    }


    fn module(name: &str, base: u32, size: u32, stamp: u32) -> SeedModule {
        SeedModule {
            name: name.into(),
            base,
            size,
            stamp,
        }
    }

    /// A record; `modules` as the bit mask of the modules its ranges sit in.
    fn srec(entry: u32, spans: &[(u32, u32)], modules: u64) -> SeedRecord {
        SeedRecord {
            entry,
            spans: spans.to_vec(),
            modules,
        }
    }

    fn small_seed() -> Seed {
        Seed {
            modules: vec![module("core.dll", 0x10_0000, 0x8000, 0x4a_bc00), module("engine.dll", 0x20_0000, 0x4000, 7)],
            records: vec![
                srec(0x10_0100, &[(0x10_0100, 0x10_0140), (0x10_0200, 0x10_0210)], 1),
                srec(0x20_0010, &[(0x20_0010, 0x20_0020)], 2),
                // A block that runs from one module into another.
                srec(0x10_0300, &[(0x10_0300, 0x10_0310), (0x20_0100, 0x20_0110)], 3),
            ],
        }
    }

    #[test]
    fn a_seed_record_has_no_hash() {
        let text = small_seed().encode();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "rs3-jit-seed 1");
        assert_eq!(lines[1], "mod core.dll 100000 8000 4abc00");
        // A record is an entry and its ranges: two fields, nothing derived from the bytes.
        assert_eq!(lines[3], "100100 100100-100140,100200-100210");
        assert!(lines[3..6].iter().all(|l| l.split(' ').count() == 2));
        assert_eq!(Seed::decode(&text), small_seed());
        // A record that still carries a hash (the old shape) is damage, not a seed.
        let hashed = text.replace("100100 100100-100140", "100100 0123456789abcdef 100100-100140");
        assert_eq!(Seed::decode(&hashed), Seed::default());
    }

    #[test]
    fn a_damaged_seed_is_empty() {
        let text = small_seed().encode();
        assert!(Seed::decode(&text[..text.len() - 6]).records.is_empty(), "no closing count");
        assert!(Seed::decode(&text.replace("end 3", "end 4")).records.is_empty());
        assert!(Seed::decode(&text.replace("rs3-jit-seed 1", "rs3-jit-list 1")).records.is_empty());
        // A range that leaves its module (or sits in none) cannot be checked: the seed is refused.
        assert!(Seed::decode(&text.replace("200010-200020", "203ff0-204010")).records.is_empty());
        assert!(Seed::decode(&text.replace("200010-200020", "300000-300010")).records.is_empty());
        assert!(Seed::decode(&text.replace("200010-200020", "200020-200020")).records.is_empty());
        assert!(Seed::decode("").records.is_empty());
    }

    #[test]
    fn a_seed_file_is_gzipped() {
        let v = small_seed();
        assert_eq!(decode_seed(&encode_seed(&v)), v);
        assert!(decode_seed(b"not gzip").records.is_empty(), "damage: no seed, no panic");
        assert!(decode_seed(&encode_seed(&v)[..10]).records.is_empty(), "cut short");
    }

    #[test]
    fn the_shipped_seed_is_a_real_seed_without_hashes() {
        let seed = shipped_seed();
        assert!(seed.records.len() > 10_000, "{} records", seed.records.len());
        assert!(!seed.modules.is_empty());
        assert!(seed.records.iter().all(|r| !r.spans.is_empty() && r.spans[0].0 <= r.entry));
        // The file as committed: every record line is an entry and its ranges, nothing else.
        use std::io::Read;
        let mut text = String::new();
        flate2::read::GzDecoder::new(SEED_GZ).read_to_string(&mut text).unwrap();
        for l in text.lines().filter(|l| !l.starts_with("mod ") && !l.starts_with("end ") && !l.starts_with("rs3-")) {
            assert_eq!(l.split(' ').count(), 2, "{l}");
        }
    }

    #[test]
    fn a_module_is_checked_by_name_place_size_and_stamp() {
        let want = module("core.dll", 0x10_0000, 0x8000, 0x4a_bc00);
        let same = Identity {
            base: 0x10_0000,
            size: 0x8000,
            stamp: 0x4a_bc00,
        };
        assert_eq!(module_state(&want, None), ModState::NotLoaded);
        assert_eq!(module_state(&want, Some(same)), ModState::Match);
        assert_eq!(module_state(&want, Some(Identity { stamp: 1, ..same })), ModState::Mismatch);
        assert_eq!(module_state(&want, Some(Identity { size: 0x9000, ..same })), ModState::Mismatch);
        assert_eq!(module_state(&want, Some(Identity { base: 0x30_0000, ..same })), ModState::Mismatch);
    }

    const CODE: u32 = 0x0040_0000;

    /// A machine whose "core.dll" range holds `mov eax, 5; ret` at CODE and `xor eax, eax; ret` at +0x100.
    fn machine() -> Machine {
        let mut mem = guest_mem::GuestMemory::new().unwrap();
        mem.map(CODE, 0x8000, guest_mem::Prot::RX).unwrap();
        mem.write_bytes(CODE, &[0xb8, 5, 0, 0, 0, 0xc3]).unwrap();
        mem.write_bytes(CODE + 0x100, &[0x31, 0xc0, 0xc3]).unwrap();
        Machine::new(mem).unwrap()
    }

    fn seed_of_machine() -> Seed {
        Seed {
            modules: vec![module("core.dll", CODE, 0x8000, 0x4a_bc00)],
            records: vec![
                srec(CODE, &[(CODE, CODE + 6)], 1),
                srec(CODE + 0x100, &[(CODE + 0x100, CODE + 0x103)], 1),
            ],
        }
    }

    fn id_match(_: &Machine, _: &str) -> Option<Identity> {
        Some(Identity {
            base: CODE,
            size: 0x8000,
            stamp: 0x4a_bc00,
        })
    }
    fn id_other_build(_: &Machine, _: &str) -> Option<Identity> {
        Some(Identity {
            base: CODE,
            size: 0x8000,
            stamp: 0x4a_bc01,
        })
    }
    fn id_absent(_: &Machine, _: &str) -> Option<Identity> {
        None
    }

    fn run_seed(m: &mut Machine, id: fn(&Machine, &str) -> Option<Identity>) -> Pretranslator {
        let mut p = Pretranslator::with_seed(Vec::new(), seed_of_machine());
        p.identity = id;
        p.step(m, Duration::from_secs(5));
        p
    }

    /// core.dll is the loaded build; engine.dll is another build (or not there).
    fn id_by_name(_: &Machine, name: &str) -> Option<Identity> {
        match name {
            "core.dll" => id_match(&machine(), name),
            "engine.dll" => id_other_build(&machine(), name),
            _ => None,
        }
    }

    #[test]
    fn a_block_across_two_modules_needs_both_to_be_the_loaded_build() {
        let mut m = machine();
        let mut seed = seed_of_machine();
        seed.modules.push(module("engine.dll", 0x20_0000, 0x4000, 7));
        // The second block starts in core.dll (the one that matches) and runs on into engine.dll.
        seed.records.remove(1);
        seed.records.push(srec(CODE + 0x100, &[(CODE + 0x100, CODE + 0x103), (0x20_0100, 0x20_0110)], 3));
        let mut p = Pretranslator::with_seed(Vec::new(), seed);
        p.identity = id_by_name;
        p.step(&mut m, Duration::from_secs(5));
        assert_eq!(p.done, 1, "the core.dll block only");
        assert_eq!(p.module_skipped, 1, "the block that runs into the other build's engine.dll");
        assert!(m.is_translated(CODE) && !m.is_translated(CODE + 0x100));
    }

    #[test]
    fn a_seed_translates_the_players_own_loaded_bytes() {
        let mut m = machine();
        let p = run_seed(&mut m, id_match);
        assert_eq!((p.done, p.stale, p.module_skipped), (2, 0, 0));
        assert!(m.is_translated(CODE) && m.is_translated(CODE + 0x100));
        // The fingerprints are the player's own, taken from the loaded bytes: they are the ones
        // the saved list would hold for the same blocks.
        assert_eq!(p.fingerprints, 2);
        let log = m.translation_log();
        assert_eq!(log.iter().find(|r| r.entry == CODE).unwrap().hash, m.fingerprint(&[(CODE, CODE + 6)]).unwrap());
        assert!(p.is_finished());
    }

    #[test]
    fn another_builds_module_is_skipped_and_nothing_is_translated() {
        let mut m = machine();
        let p = run_seed(&mut m, id_other_build);
        assert_eq!((p.done, p.module_skipped, p.fingerprints), (0, 2, 0), "no hashing, no translating");
        assert!(!m.is_translated(CODE));
        assert!(p.is_finished(), "a mismatch is final: no retries");
    }

    #[test]
    fn a_module_not_loaded_yet_waits_and_is_then_done() {
        let mut m = machine();
        let mut p = Pretranslator::with_seed(Vec::new(), seed_of_machine());
        p.identity = id_absent;
        p.step(&mut m, Duration::from_secs(5));
        assert_eq!(p.done, 0);
        assert!(!p.is_finished(), "waits for the module");
        p.identity = id_match;
        p.next = 0;
        p.step(&mut m, Duration::from_secs(5));
        assert_eq!(p.done, 2);
    }

    #[test]
    fn a_range_that_is_not_mapped_is_skipped() {
        let mut m = machine();
        let mut seed = seed_of_machine();
        // The module claims more than the machine mapped (another layout): the range is not there.
        seed.modules[0].size = 0x2_0000;
        seed.records.push(srec(CODE + 0x1_0000, &[(CODE + 0x1_0000, CODE + 0x1_0010)], 1));
        let mut p = Pretranslator::with_seed(Vec::new(), seed);
        p.identity = |_, _| {
            Some(Identity {
                base: CODE,
                size: 0x2_0000,
                stamp: 0x4a_bc00,
            })
        };
        p.step(&mut m, Duration::from_secs(5));
        assert_eq!(p.done, 2);
        assert_eq!(p.stale, 1, "the unmapped range");
        assert!(!m.is_translated(CODE + 0x1_0000));
    }

    #[test]
    fn a_seed_block_the_players_list_holds_is_done_once() {
        let mut m = machine();
        let hash = m.fingerprint(&[(CODE, CODE + 6)]).unwrap();
        let own = vec![rec(CODE, &[(CODE, CODE + 6)], hash)];
        let mut p = Pretranslator::with_seed(own, seed_of_machine());
        p.identity = id_match;
        p.step(&mut m, Duration::from_secs(5));
        assert_eq!(p.done, 2, "the list's block once, the seed's other block once");
        assert_eq!(p.fingerprints, 1, "the seed's duplicate was already there: no hashing");
    }

    #[test]
    fn a_fresh_list_has_made_no_progress() {
        let j = JitList {
            path: PathBuf::new(),
            pre: Pretranslator::new(vec![rec(0x401000, &[(0x401000, 0x401004)], 1)]),
            budget: Duration::from_millis(3),
            last_save: Instant::now(),
            saved_blocks: 0,
            frames: FrameMedian::default(),
        };
        assert_eq!(j.progress(), (0, 0.0));
    }

    #[test]
    fn steady_slow_frames_still_get_slices() {
        // A slower machine whose mission frames are 16 ms: the old fixed 12 ms gate starved the list.
        let ms = Duration::from_millis;
        let mut f = FrameMedian::default();
        for _ in 0..40 {
            f.push(ms(16));
        }
        assert_eq!(f.median(), Some(ms(16)));
        assert!(slice_allowed(ms(16), f.median()), "a steady 16 ms frame");
        assert!(slice_allowed(ms(30), f.median()), "within twice the median");
    }

    #[test]
    fn a_spike_gets_no_slice() {
        let ms = Duration::from_millis;
        let mut f = FrameMedian::default();
        for _ in 0..40 {
            f.push(ms(16));
        }
        assert!(!slice_allowed(ms(40), f.median()), "over twice the median");
        assert!(!slice_allowed(ms(250), f.median()), "a hitch");
    }

    #[test]
    fn fast_machines_keep_the_old_gate() {
        let ms = Duration::from_millis;
        // No history yet: the fixed gate.
        assert!(slice_allowed(ms(8), None));
        assert!(!slice_allowed(ms(13), None));
        // 3 ms frames: twice the median is under the floor, so the floor holds.
        assert!(slice_allowed(ms(11), Some(ms(3))));
        assert!(!slice_allowed(ms(13), Some(ms(3))));
    }

    #[test]
    fn the_median_follows_the_recent_frames_only() {
        let ms = Duration::from_millis;
        let mut f = FrameMedian::default();
        assert_eq!(f.median(), None, "too few frames");
        for _ in 0..200 {
            f.push(ms(5));
        }
        for _ in 0..FrameMedian::LEN {
            f.push(ms(16));
        }
        assert_eq!(f.median(), Some(ms(16)));
    }

    #[test]
    fn a_list_round_trips() {
        let v = vec![
            rec(0x401000, &[(0x401000, 0x401020)], 0xdead_beef_0123),
            rec(0x10_0000, &[(0x10_0000, 0x10_0008), (0x10_0100, 0x10_0110)], 1),
        ];
        assert_eq!(decode(&encode(&v)), v);
        assert_eq!(decode(&encode(&[])), Vec::<TranslationRecord>::new());
    }

    #[test]
    fn a_damaged_list_is_a_cold_start() {
        let text = encode(&[
            rec(0x401000, &[(0x401000, 0x401020)], 7),
            rec(0x402000, &[(0x402000, 0x402010)], 8),
        ]);
        // Cut short: no closing count.
        assert!(decode(&text[..text.len() - 8]).is_empty());
        // Wrong version.
        assert!(decode(&text.replace("rs3-jit-list 1", "rs3-jit-list 2")).is_empty());
        // Count that disagrees.
        assert!(decode(&text.replace("end 2", "end 3")).is_empty());
        // A garbled line, an empty range, binary noise, an empty file.
        assert!(decode(&text.replace("402000 8 ", "zz 8 ")).is_empty());
        assert!(decode(&text.replace("402000-402010", "402010-402010")).is_empty());
        assert!(decode("\u{0}\u{1}\u{2}not a list").is_empty());
        assert!(decode("").is_empty());
    }

    #[test]
    fn files_load_save_and_survive_garbage() {
        let dir = std::env::temp_dir().join(format!("rs3-jitlist-{}", std::process::id()));
        let p = path_for(&dir, &[PathBuf::from("mods/ce-base")], Some("SupplyDrop"));
        assert!(load(&p).is_empty(), "no file: cold start");
        let v = vec![rec(0x401000, &[(0x401000, 0x401004)], 9)];
        save(&p, &v).unwrap();
        assert_eq!(load(&p), v);
        std::fs::write(&p, b"\xff\xfe garbage").unwrap();
        assert!(load(&p).is_empty(), "garbage: cold start, no panic");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A data folder with a saved list of two blocks; the file is dated a day back, so any write shows.
    fn saved_folder(name: &str) -> (PathBuf, PathBuf, Vec<TranslationRecord>) {
        let dir = std::env::temp_dir().join(format!("rs3-jitlist-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let p = path_for(&dir, &[], None);
        let v = vec![rec(0x401000, &[(0x401000, 0x401004)], 9), rec(0x402000, &[(0x402000, 0x402010)], 8)];
        save(&p, &v).unwrap();
        let day_ago = std::time::SystemTime::now() - Duration::from_secs(86_400);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(day_ago).unwrap();
        (dir, p, v)
    }

    #[test]
    fn a_native_run_opens_no_list() {
        let (dir, p, _) = saved_folder("native");
        let state = || (std::fs::read(&p).unwrap(), std::fs::metadata(&p).unwrap().modified().unwrap());
        let before = state();
        let list = JitList::open(Some(&dir), &[], None, x86_jit::ExecMode::Native);
        assert!(list.is_none(), "native execution translates nothing: there is no list to use");
        assert!(state() == before, "the translator's saved list stays as it was");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_translator_still_opens_the_saved_list() {
        let (dir, p, v) = saved_folder("jit");
        let list = JitList::open(Some(&dir), &[], None, x86_jit::ExecMode::Jit).expect("a list");
        assert_eq!(list.pre.list, v);
        assert_eq!(list.path, p);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_file_name_follows_the_mod_set() {
        let d = Path::new("/d");
        let a = path_for(d, &[PathBuf::from("m/ce-base")], Some("X"));
        assert_eq!(a, path_for(d, &[PathBuf::from("other/ce-base")], Some("X")));
        assert_ne!(a, path_for(d, &[PathBuf::from("m/ce-base"), PathBuf::from("m/iw")], Some("X")));
        assert_ne!(a, path_for(d, &[PathBuf::from("m/ce-base")], None));
    }
}
