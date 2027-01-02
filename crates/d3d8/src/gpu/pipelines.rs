//! The pipelines draws use: each is built once, and the ones a run used are remembered in a file
//! and built ahead by the next run, on a thread of their own from the first frame on.
//!
//! Building one at the first draw that needs it holds the render thread for 1 to 30 ms (the
//! shader's translation and the driver's compiler), and the game with it once it is a frame
//! ahead; a new view can need 25 at once.
//!
//! The file holds state keys ([`StateKey`]): the shader is generated from the key as at a draw, so a
//! pipeline built ahead is the one the draw would have built. A key can hold a pixel shader of the
//! game or a mod, so the file is the player's own and goes nowhere else. A file that is broken,
//! from another version or not ours is ignored, and written anew. While its pipelines are built a
//! mark lies beside it ([`Mark`]): one that brings the game down is not tried at every start.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::pipeline::{self, Shape};
use super::{Blur, COLOR, DEPTH, StageLayout, shader, stage_layout};
use crate::state::{RS_KEY, StateKey, TSS_KEY};

/// All that a pipeline is made of. State keys that differ only in what the samplers use (filters,
/// addressing) give the same one.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Recipe {
    src: String,
    cube: u8,
    shape: Shape,
    samples: u32,
}

/// A pipeline as the file keeps it: a state key that leads to it, the topology code, and whether
/// it draws to a render-target texture (never multisampled) and not to the back buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Remembered {
    key: StateKey,
    topo: u32,
    target: bool,
}

impl Remembered {
    fn recipe(&self, samples: u32) -> Recipe {
        Recipe {
            src: shader::generate_wgsl(&self.key),
            cube: self.key.cube,
            shape: Shape::of(&self.key, self.topo),
            samples: if self.target { 1 } else { samples },
        }
    }
}

enum Made {
    /// A thread is building it.
    Building,
    Ready(wgpu::RenderPipeline),
}

#[derive(Default)]
struct State {
    made: HashMap<Arc<Recipe>, Made>,
    layouts: HashMap<u8, StageLayout>,
    /// Shader modules by source, while the list is built: pipelines that differ only in blending or
    /// depth share one. Afterwards none is kept.
    modules: HashMap<String, wgpu::ShaderModule>,
    building_list: bool,
    /// What the file held, and what draws used since, in that order.
    loaded: Vec<(Remembered, Arc<Recipe>)>,
    used: Vec<Remembered>,
    used_recipes: HashSet<Arc<Recipe>>,
    /// The file lacks something that was used.
    dirty: bool,
    /// The renderer is going.
    stop: bool,
}

struct Shared {
    device: wgpu::Device,
    uniform: wgpu::BindGroupLayout,
    samples: u32,
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(s).unwrap_or_else(|e| e.into_inner())
    }

    fn layout(&self, cube: u8) -> StageLayout {
        self.lock().layouts.entry(cube).or_insert_with(|| stage_layout(&self.device, &self.uniform, cube)).clone()
    }

    /// The pipeline of `recipe`, built here unless it is there or on its way; and whether it was
    /// built here.
    fn get(&self, recipe: &Arc<Recipe>) -> (wgpu::RenderPipeline, bool) {
        let mut s = self.lock();
        loop {
            match s.made.get(recipe) {
                Some(Made::Ready(p)) => return (p.clone(), false),
                Some(Made::Building) => s = self.wait(s),
                None => break,
            }
        }
        s.made.insert(recipe.clone(), Made::Building);
        let module = s.modules.get(&recipe.src).cloned();
        drop(s);
        // Whatever happens, the other thread must not wait for ever.
        let unmark = Unmark(self, recipe);
        let layout = self.layout(recipe.cube).1;
        let module = module.unwrap_or_else(|| {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("fixed function"),
                source: wgpu::ShaderSource::Wgsl(recipe.src.as_str().into()),
            });
            let mut s = self.lock();
            if s.building_list {
                s.modules.insert(recipe.src.clone(), module.clone());
            }
            module
        });
        let p = pipeline::build(&self.device, &layout, &module, &recipe.shape, COLOR, DEPTH, recipe.samples);
        self.lock().made.insert(recipe.clone(), Made::Ready(p.clone()));
        drop(unmark);
        (p, true)
    }

    /// The thread: builds what `file` remembers, then keeps the file up to date.
    fn run(&self, file: &Path) {
        let started = Instant::now();
        let (list, mark) = to_build(file);
        let mut built = 0;
        self.lock().building_list = true;
        for r in list {
            let recipe = Arc::new(r.recipe(self.samples));
            {
                let mut s = self.lock();
                if s.stop {
                    // What was not reached is still remembered.
                    s.dirty = false;
                    mark.done();
                    return;
                }
                s.loaded.push((r, recipe.clone()));
            }
            built += u32::from(self.get(&recipe).1);
        }
        mark.done();
        let took = started.elapsed();
        crate::perf::pipelines_built_ahead(built, took);
        if built > 0 {
            eprintln!("[d3d8] {built} pipelines built ahead in {:.0} ms", took.as_secs_f64() * 1000.0);
        }
        {
            // Draws came first with some: those are in the file already.
            let mut s = self.lock();
            let known: HashSet<&Arc<Recipe>> = s.loaded.iter().map(|(_, r)| r).collect();
            let dirty = s.used_recipes.iter().any(|r| !known.contains(r));
            s.dirty = dirty;
            s.building_list = false;
            s.modules = HashMap::new();
        }
        // Writes that failed, one after the other.
        let mut failed = 0;
        loop {
            let mut s = self.lock();
            while !s.dirty && !s.stop {
                s = self.wait(s);
            }
            // New ones come in bunches: written once none came for a while, at the latest after
            // LONGEST, or at the end.
            let mut n = s.used.len();
            let by = Instant::now() + LONGEST;
            while !s.stop && Instant::now() < by {
                let (again, t) = self.changed.wait_timeout(s, QUIET).unwrap_or_else(|e| e.into_inner());
                s = again;
                if t.timed_out() && s.used.len() == n {
                    break;
                }
                n = s.used.len();
            }
            let (stop, dirty) = (s.stop, std::mem::take(&mut s.dirty));
            let bytes = (dirty || failed > 0).then(|| write(&s.to_remember()));
            drop(s);
            if let Some(b) = bytes {
                match replace(file, &b) {
                    Ok(()) => failed = 0,
                    // Tried again with the next new pipeline, or at the end.
                    Err(e) => {
                        failed += 1;
                        eprintln!("[d3d8] {}: {e} (pipelines are not remembered; try {failed} of {GIVE_UP})", file.display());
                        if failed == GIVE_UP {
                            return;
                        }
                    }
                }
            }
            if stop {
                return;
            }
        }
    }
}

struct Unmark<'a>(&'a Shared, &'a Arc<Recipe>);

impl Drop for Unmark<'_> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        if matches!(s.made.get(self.1), Some(Made::Building)) {
            s.made.remove(self.1);
        }
        drop(s);
        self.0.changed.notify_all();
    }
}

impl State {
    /// This run's first, then what only earlier runs used.
    fn to_remember(&self) -> Vec<Remembered> {
        let old = self.loaded.iter().filter(|(_, r)| !self.used_recipes.contains(r)).map(|(k, _)| k);
        self.used.iter().chain(old).take(MOST).cloned().collect()
    }
}

/// How a draw uses a state key: the topology code, and whether it draws to a render-target texture.
type Use = (u32, bool);

/// The renderer's pipelines (see the module's text).
pub(super) struct Pipelines {
    shared: Arc<Shared>,
    /// Those used, in the order of their first use, and where each recipe is in it.
    list: Vec<wgpu::RenderPipeline>,
    by_recipe: HashMap<Arc<Recipe>, usize>,
    /// The place in `list` by state key, then by use.
    by_key: crate::geocache::FxMap<StateKey, Vec<(Use, usize)>>,
    file: Option<PathBuf>,
    /// A software driver: it has better things to do than what no draw waits for.
    software: bool,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Pipelines {
    pub(super) fn new(device: &wgpu::Device, uniform: &wgpu::BindGroupLayout, samples: u32, software: bool) -> Self {
        let shared = Shared {
            device: device.clone(),
            uniform: uniform.clone(),
            samples,
            state: Mutex::default(),
            changed: Condvar::new(),
        };
        Self { shared: Arc::new(shared), list: Vec::new(), by_recipe: HashMap::new(), by_key: Default::default(), file: None, software, thread: None }
    }

    /// Builds what `file` holds, and remembers there what draws use, from [`Self::start`] on.
    pub(super) fn remember(&mut self, file: PathBuf) {
        self.file = Some(file);
    }

    /// As if a graphics card drew.
    pub(super) fn build_on_any_driver(&mut self) {
        self.software = false;
    }

    /// The file, for the renderer that takes over.
    pub(super) fn forget_file(&mut self) -> Option<PathBuf> {
        self.file.take()
    }

    /// Called at each present: the device a game makes first, with no window yet, shows nothing
    /// and is thrown away, so nothing is built for it.
    pub(super) fn start(&mut self, blur: &Arc<OnceLock<Blur>>) {
        if self.thread.is_some() || self.software {
            return;
        }
        let Some(file) = self.file.clone() else { return };
        let (shared, blur) = (self.shared.clone(), blur.clone());
        let run = move || {
            // The first shadow above 128 pixels needs it, whatever the file holds.
            blur.get_or_init(|| super::make_blur(&shared.device));
            shared.run(&file);
        };
        self.thread = std::thread::Builder::new().name("rs3-pipelines".into()).spawn(run).ok();
    }

    pub(super) fn len(&self) -> usize {
        self.list.len()
    }

    pub(super) fn at(&self, i: usize) -> &wgpu::RenderPipeline {
        &self.list[i]
    }

    pub(super) fn layout(&self, cube: u8) -> StageLayout {
        self.shared.layout(cube)
    }

    /// The place of the pipeline for `key` and a primitive type, drawing to a render-target
    /// texture (`target`) or to the back buffer.
    pub(super) fn find(&mut self, key: &StateKey, prim: u32, target: bool) -> usize {
        let topo = pipeline::topology_code(prim);
        let known = self.by_key.get(key).and_then(|v| v.iter().find(|(t, _)| *t == (topo, target)));
        if let Some(&(_, i)) = known {
            return i;
        }
        let started = Instant::now();
        let new = Remembered { key: key.clone(), topo, target };
        let recipe = Arc::new(new.recipe(self.shared.samples));
        let i = match self.by_recipe.get(&recipe) {
            Some(&i) => i,
            None => {
                let (p, built) = self.shared.get(&recipe);
                if built {
                    crate::perf::pipeline_built(started.elapsed());
                }
                self.list.push(p);
                self.by_recipe.insert(recipe.clone(), self.list.len() - 1);
                let mut s = self.shared.lock();
                s.used.push(new);
                s.used_recipes.insert(recipe);
                s.dirty |= built;
                drop(s);
                self.shared.changed.notify_all();
                self.list.len() - 1
            }
        };
        self.by_key.entry(key.clone()).or_default().push(((topo, target), i));
        i
    }
}

impl Drop for Pipelines {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How long no new pipeline must have been needed before the file is written.
const QUIET: Duration = Duration::from_secs(2);
/// How long the file may lack a pipeline that was used: what a crash loses.
const LONGEST: Duration = Duration::from_secs(20);
/// The most the file keeps (a mission uses about 500).
const MOST: usize = 1000;
/// So many writes that fail in a row end it.
const GIVE_UP: u32 = 5;
/// To be raised when a state key, or what a pipeline depends on beside it, changes its meaning.
const VERSION: u32 = 1;
const MAGIC: &[u8; 8] = b"RS3PIPE\0";
/// The longest pixel shader (in tokens) a key can hold.
const PS_MOST: u32 = 4096;
/// The longest file that can be ours: the head, the number of entries and the checksum, and each
/// entry with a pixel shader of that length.
const LENGTH_MOST: u64 = 32 + MOST as u64 * 4 * (1 + RS_KEY.len() as u64 + 8 * TSS_KEY.len() as u64 + 4 + PS_MOST as u64);

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

/// The file's head: ours, the version, and which states the keys list.
fn head() -> Vec<u8> {
    let states = RS_KEY.iter().chain(&TSS_KEY).flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>();
    [&MAGIC[..], &VERSION.to_le_bytes(), &checksum(&states).to_le_bytes()].concat()
}

/// The file for `list`: the head, each entry, and a checksum of all of it.
fn write(list: &[Remembered]) -> Vec<u8> {
    let mut b = head();
    let mut put = |v: u32| b.extend(v.to_le_bytes());
    put(list.len() as u32);
    for r in list {
        put(r.topo | u32::from(r.target) << 8);
        r.key.rs.iter().chain(r.key.tss.iter().flatten()).for_each(|&v| put(v));
        put(r.key.fvf);
        put(u32::from(r.key.bound) | u32::from(r.key.cube) << 8);
        put(r.key.lights);
        // The length plus one; 0: no pixel shader.
        put(r.key.ps.as_ref().map_or(0, |p| p.len() as u32 + 1));
        r.key.ps.iter().flat_map(|p| p.iter()).for_each(|&v| put(v));
    }
    let sum = checksum(&b);
    b.extend(sum.to_le_bytes());
    b
}

/// What a file holds; `None` when it is not one [`write`] made, whole and in this version.
fn read(bytes: &[u8]) -> Option<Vec<Remembered>> {
    let (body, sum) = bytes.split_last_chunk::<8>()?;
    if checksum(body) != u64::from_le_bytes(*sum) {
        return None;
    }
    let mut rest = body.strip_prefix(&head()[..])?;
    let mut next = || {
        let (v, after) = rest.split_first_chunk::<4>()?;
        rest = after;
        Some(u32::from_le_bytes(*v))
    };
    let n = next()?;
    if n > MOST as u32 {
        return None;
    }
    let mut list = Vec::new();
    for _ in 0..n {
        let how = next()?;
        let topo = how & 0xFF;
        if !(1..=5).contains(&topo) || how > 0x1FF {
            return None;
        }
        let mut key = StateKey::from_state(&[0; 256], &[[0; 32]; 8], 0, 0);
        for v in key.rs.iter_mut().chain(key.tss.iter_mut().flatten()) {
            *v = next()?;
        }
        key.fvf = next()?;
        let stages = next()?;
        // A vertex without a position has no layout.
        if key.fvf & 0x00E == 0 || stages > 0xFFFF {
            return None;
        }
        (key.bound, key.cube) = (stages as u8, (stages >> 8) as u8);
        key.lights = next()?;
        let ps = next()?;
        if ps > PS_MOST + 1 {
            return None;
        }
        if ps > 0 {
            key.ps = Some((1..ps).map(|_| next()).collect::<Option<Vec<u32>>>()?.into());
        }
        list.push(Remembered { key, topo, target: how & 0x100 != 0 });
    }
    rest.is_empty().then_some(list)
}

/// The mark beside the file that its list is being built. A start that finds one knows that the last
/// one did not live to the end of the list (a driver that crashed, a panic here).
struct Mark(PathBuf);

impl Mark {
    fn of(file: &Path) -> Self {
        Mark(file.with_extension("building"))
    }

    fn set(&self) -> std::io::Result<()> {
        // On the disk before the first build: the whole system may go down with the driver.
        std::fs::File::create(&self.0)?.sync_all()
    }

    /// Takes it away. Not on drop, so a panic leaves it.
    fn done(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The bytes of a file that can be ours; one that is longer is not read.
fn load(file: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(file).ok()?.take(LENGTH_MOST + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LENGTH_MOST).then_some(bytes)
}

/// What `file` holds and may be built, marked as being built. Nothing when the last start marked it
/// and did not come to its end: this run begins a new list. Nothing either when no mark can be left.
fn to_build(file: &Path) -> (Vec<Remembered>, Mark) {
    let mark = Mark::of(file);
    if mark.0.exists() {
        eprintln!("[d3d8] {}: the last start ended while its pipelines were built; a new list is begun", file.display());
        let _ = std::fs::remove_file(file);
        mark.done();
        return (Vec::new(), mark);
    }
    let list = load(file).and_then(|b| read(&b)).unwrap_or_default();
    if !list.is_empty()
        && let Err(e) = mark.set()
    {
        eprintln!("[d3d8] {}: {e} (no pipelines are built ahead)", mark.0.display());
        return (Vec::new(), mark);
    }
    (list, mark)
}

/// Writes the file whole: a reader, or a run that ends meanwhile, never leaves half of one.
fn replace(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let into_place = || {
        // On Windows a virus scanner can hold either file for a moment.
        let mut left = 5;
        loop {
            match std::fs::rename(&tmp, file) {
                Err(_) if left > 0 => left -= 1,
                r => return r,
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    std::fs::write(&tmp, bytes).and_then(|()| into_place()).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// None only where there is no graphics card at all.
    fn renderer() -> Option<crate::WgpuRenderer> {
        match crate::WgpuRenderer::new_offscreen(16, 16) {
            Ok(r) => Some(r),
            Err(e) if e.contains("no GPU adapter") => None,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_renderer_that_starts_over_on_the_windows_device_keeps_the_file() {
        if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() {
            return;
        }
        let Some(mut r) = renderer() else { return };
        let file = std::env::temp_dir().join(format!("rs3-pipelines-over-{}", std::process::id()));
        let (rs, tss) = (crate::state::default_render_states(), crate::state::default_stage_states());
        let list = [Remembered { key: StateKey::from_state(&rs, &tss, 0x142, 1), topo: 4, target: false }];
        std::fs::write(&file, write(&list)).unwrap();
        r.remember_pipelines(file.clone());
        let opened = super::super::start::open(&r.instance, None).unwrap();
        r.start_over(opened);
        r.build_ahead_on_any_driver();
        assert!(r.pipelines.thread.is_none(), "nothing starts before a frame is shown");
        crate::Renderer::present(&mut r, false);
        let shared = r.pipelines.shared.clone();
        let until = Instant::now() + Duration::from_secs(20);
        while !shared.lock().made.values().any(|m| matches!(m, Made::Ready(_))) {
            assert!(Instant::now() < until, "not built ahead");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(r.blur.get().is_some(), "the shadow blur as well");
        while shared.lock().building_list {
            assert!(Instant::now() < until, "the list has no end");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(shared.lock().modules.is_empty(), "the shaders are held on to");
        drop(r);
        assert!(!Mark::of(&file).0.exists(), "the game ended as it should");
        // The next start finds that this one did not come to the end of the list.
        Mark::of(&file).set().unwrap();
        let mut r = renderer().expect("there was one before");
        r.build_ahead_on_any_driver();
        r.remember_pipelines(file.clone());
        crate::Renderer::present(&mut r, false);
        let shared = r.pipelines.shared.clone();
        drop(r);
        assert!(shared.lock().loaded.is_empty() && shared.lock().made.is_empty(), "built again");
        assert!(!Mark::of(&file).0.exists() && !file.exists(), "a new list next time");
        // Nothing ahead on a software driver.
        std::fs::write(&file, write(&list)).unwrap();
        let mut r = renderer().expect("there was one before");
        r.pipelines.software = true;
        r.remember_pipelines(file.clone());
        crate::Renderer::present(&mut r, false);
        assert!(r.pipelines.thread.is_none());
        drop(r);
        let _ = std::fs::remove_file(&file);
    }

    fn one(fvf: u32, ps: Option<&[u32]>) -> Remembered {
        let mut rs = [0; 256];
        (rs[7], rs[19]) = (1, 5);
        let mut tss = [[0; 32]; 8];
        tss[7][28] = 9;
        let key = StateKey::from_state(&rs, &tss, fvf, 3).with_cube(2).with_lights([1, 3]).with_ps(ps.map(Into::into));
        Remembered { key, topo: 5, target: ps.is_some() }
    }

    #[test]
    fn a_list_that_brought_the_game_down_is_not_tried_again() {
        let d = std::env::temp_dir().join(format!("rs3-pipelines-mark-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("pipelines.bin");
        let list = [one(0x112, None)];
        assert!(to_build(&file).0.is_empty() && !Mark::of(&file).0.exists(), "nothing to build, no mark");
        std::fs::write(&file, write(&list)).unwrap();
        // Built to the end, or stopped on purpose: the same list the next time.
        for _ in 0..2 {
            let (l, mark) = to_build(&file);
            assert!(l == list && mark.0.exists());
            mark.done();
        }
        let gone = std::panic::catch_unwind(|| {
            let (_list, _mark) = to_build(&file);
            panic!("on purpose, in a test");
        });
        assert!(gone.is_err() && Mark::of(&file).0.exists());
        assert!(to_build(&file).0.is_empty());
        // Once only: the new list is built the next time.
        std::fs::write(&file, write(&list)).unwrap();
        assert_eq!(to_build(&file).0, list);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_gives_back_what_was_written() {
        let list = [one(0x112, None), one(0x144, Some(&[0xFFFF_0101, 0xFFFF])), one(0x142, Some(&[]))];
        assert_eq!(read(&write(&list)).as_deref(), Some(&list[..]));
        assert_eq!(read(&write(&[])), Some(Vec::new()));
    }

    #[test]
    fn a_broken_an_old_and_a_foreign_file_are_ignored() {
        let good = write(&[one(0x112, None), one(0x144, Some(&[7]))]);
        for n in 0..good.len() {
            assert_eq!(read(&good[..n]), None, "cut at {n}");
            let mut bad = good.clone();
            bad[n] ^= 0x10;
            assert_eq!(read(&bad), None, "changed at {n}");
        }
        // Another version, whole.
        let mut old = good[..good.len() - 8].to_vec();
        old[8] += 1;
        let sum = checksum(&old);
        old.extend(sum.to_le_bytes());
        assert_eq!(read(&old), None);
        assert_eq!(read(b"[settings]\nfoo = 1\n"), None);
    }

    #[test]
    fn a_whole_file_with_what_no_draw_has_is_ignored() {
        let good = [one(0x112, None)];
        let sealed = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut b = write(&good);
            b.truncate(b.len() - 8);
            f(&mut b);
            let sum = checksum(&b);
            b.extend(sum.to_le_bytes());
            read(&b)
        };
        assert_eq!(sealed(&|_| {}).as_deref(), Some(&good[..]));
        let at = |b: &mut Vec<u8>, word: usize, v: u32| {
            let i = head().len() + 4 * word;
            b[i..i + 4].copy_from_slice(&v.to_le_bytes());
        };
        // The number of entries, how it is drawn, the states, the vertex format, the stages.
        let states = RS_KEY.len() + 8 * TSS_KEY.len();
        for (word, v) in [(1, 0), (1, 6), (1, 0x204), (2 + states, 0x110), (3 + states, 0x1_0000), (0, 0), (0, 1001)] {
            assert_eq!(sealed(&|b| at(b, word, v)), None, "word {word}: {v}");
        }
        assert_eq!(sealed(&|b| b.extend([0; 4])), None, "something after the last");
        let long = vec![one(0x112, None); MOST + 1];
        assert_eq!(read(&write(&long)), None);
        assert_eq!(read(&write(&long[1..])).map(|l| l.len()), Some(MOST));
        // The longest that can be ours, and one byte more.
        let file = std::env::temp_dir().join(format!("rs3-pipelines-long-{}", std::process::id()));
        std::fs::write(&file, []).unwrap();
        for (n, ours) in [(LENGTH_MOST, true), (LENGTH_MOST + 1, false)] {
            std::fs::File::options().write(true).open(&file).unwrap().set_len(n).unwrap();
            assert_eq!(load(&file).is_some(), ours, "{n}");
        }
        std::fs::remove_file(&file).unwrap();
        let most = Remembered { key: one(0x112, None).key.with_ps(Some(vec![7; PS_MOST as usize].into())), topo: 1, target: false };
        assert_eq!(write(&vec![most; MOST]).len() as u64, LENGTH_MOST);
    }

    #[test]
    fn a_write_that_fails_is_tried_again_with_the_next_new_pipeline() {
        let Some(r) = renderer() else { return };
        let d = std::env::temp_dir().join(format!("rs3-pipelines-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let file = d.join("pipelines.bin");
        // Something that no rename replaces.
        std::fs::create_dir_all(file.join("in the way")).unwrap();
        let shared = r.pipelines.shared.clone();
        let (there, at) = (shared.clone(), file.clone());
        let t = std::thread::spawn(move || there.run(&at));
        let used = |fvf: u32| {
            let one = one(fvf, None);
            let mut s = shared.lock();
            s.used_recipes.insert(Arc::new(one.recipe(1)));
            s.used.push(one);
            s.dirty = true;
            drop(s);
            shared.changed.notify_all();
        };
        used(0x112);
        // Written QUIET after it was used, and given up after 0.2 s.
        std::thread::sleep(QUIET + Duration::from_millis(1500));
        assert!(file.is_dir() && !t.is_finished());
        std::fs::remove_dir_all(&file).unwrap();
        shared.lock().stop = true;
        shared.changed.notify_all();
        t.join().unwrap();
        assert_eq!(read(&std::fs::read(&file).unwrap()).map(|l| l.len()), Some(1), "at the end");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_that_says_more_than_it_holds_is_ignored() {
        let mut b = head();
        b.extend(u32::MAX.to_le_bytes());
        let sum = checksum(&b);
        b.extend(sum.to_le_bytes());
        assert_eq!(read(&b), None);
    }

    #[test]
    fn keys_that_differ_only_in_what_samplers_use_share_a_pipeline() {
        let base = one(0x112, None);
        let with = |f: &dyn Fn(&mut StateKey)| {
            let mut r = base.clone();
            f(&mut r.key);
            r.recipe(4)
        };
        let at = |list: &[u32], s: u32| list.iter().position(|&x| x == s).unwrap();
        // MAGFILTER and ADDRESSU of stage 0; SRCBLEND counts only while blending is on (27).
        for s in [16, 13] {
            assert_eq!(with(&|k| k.tss[0][at(&TSS_KEY, s)] = 3), base.recipe(4));
        }
        assert_eq!(with(&|k| k.rs[at(&RS_KEY, 19)] = 2), base.recipe(4));
        assert_ne!(with(&|k| k.rs[at(&RS_KEY, 27)] = 1), base.recipe(4));
        assert_ne!(with(&|k| k.rs[at(&RS_KEY, 47)] = 3), base.recipe(4), "ZBIAS");
        assert_ne!(base.recipe(1), base.recipe(4));
        let target = Remembered { target: true, ..base.clone() };
        assert_eq!(target.recipe(4), base.recipe(1), "a render-target texture is never multisampled");
    }
}
