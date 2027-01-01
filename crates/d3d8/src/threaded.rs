//! A renderer on its own thread, as DXVK records and submits off the game's thread: every
//! [`Renderer`] call becomes a command, sent in order (in batches) to a render thread that owns
//! the real renderer. Calls that return data wait for the reply, but for `read_back_later`, whose
//! reply comes with a later present. `present` lets the game run at most one frame ahead of the frame
//! being rendered (a two-deep swap chain).

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

use crate::renderer::{DrawCall, Image, LateImage, Rect, Renderer, TexDesc};

/// Commands per batch: one wake of the render thread per batch, not per call.
const BATCH: usize = 128;
/// Presents sent but not yet finished on the render thread before `present` waits: the frame
/// being rendered and one queued behind it.
const FRAMES_AHEAD: u64 = 2;

/// Window handles for a renderer without [`Renderer::surface_instance`].
struct Handles(RawWindowHandle, Option<RawDisplayHandle>);

// SAFETY: the handles are identifiers of the game's window, which the window backend keeps
// alive for the renderer's lifetime; only renderers that accept `attach_window` on any thread
// (no `surface_instance`) get them on the render thread.
unsafe impl Send for Handles {}

// Draws are nearly all the commands: kept inline (batches are reused), not boxed (an
// allocation per draw on the game thread, freed on the render thread).
#[allow(clippy::large_enum_variant)]
enum Cmd {
    Resize(u32, u32),
    OutputSize(u32, u32),
    Attach(Handles, Sender<Result<(), String>>),
    AttachSurface(wgpu::Surface<'static>, Sender<Result<(), String>>),
    CreateTexture(u32, TexDesc),
    CreateCube(u32, TexDesc),
    Upload {
        id: u32,
        level: u32,
        rect: Rect,
        pitch: u32,
        bytes: Vec<u8>,
    },
    /// [`Renderer::write_back_buffer`]: format, rect, pitch, pixels.
    BackWrite(u32, Rect, u32, Vec<u8>),
    /// [`Renderer::video_frame`]: format, size, pixels, place, alone.
    VideoFrame(u32, (u32, u32), Vec<u8>, Rect, bool),
    Destroy(u32),
    Clear(u32, u32, f32, u32),
    Draw(DrawCall),
    Present(bool),
    ReadBack(Sender<Option<Image>>),
    ReadBackLater(Sender<LateImage>),
    ReadBackRect(Rect, Sender<Option<Image>>),
    Overlay(Option<Image>),
    Wheel(Option<Image>, u32, u32),
    Card(Option<Image>, u32, u32),
    Counter(Option<Image>, u32, u32),
    Target(Option<(u32, u32)>),
    /// [`Renderer::blur_target`]: target, temporary, pairs, falloff.
    Blur((u32, u32), u32, u32, f32),
    Gamma(Option<Box<[u16; 768]>>),
    CacheBuffer(u64, u64, bool),
    CacheWrite(u64, u64, Vec<u8>),
    CacheDrop(u64),
    CacheRead(u64, Sender<Option<Vec<u8>>>),
    HitSave(Rect),
    HitRestore(Rect),
    HitTile(u32, Rect),
    HitTiles(u32, Sender<Option<Vec<u8>>>),
}

/// What the render thread reports back outside replies.
struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
    /// Set (after `Progress::failed`) once the render thread has panicked.
    dead: AtomicBool,
}

struct Progress {
    /// Presents the inner renderer has finished.
    presented: u64,
    /// The render thread's panic message.
    failed: Option<String>,
}

pub struct ThreadedRenderer {
    batch: Vec<Cmd>,
    tx: Option<Sender<Vec<Cmd>>>,
    /// Emptied batches coming back for reuse.
    spare: Receiver<Vec<Cmd>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Presents sent so far.
    presents: u64,
    caches_geometry: bool,
    hit_batching: bool,
    reads_back_later: bool,
    /// The inner renderer's [`Renderer::surface_instance`]: surfaces are made on this thread.
    instance: Option<wgpu::Instance>,
    attached: bool,
}

fn panic_message(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<String>()
        .cloned()
        .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_else(|| "(no message)".into())
}

fn run(r: &mut dyn Renderer, cmd: Cmd, shared: &Shared) {
    match cmd {
        Cmd::Resize(w, h) => r.resize(w, h),
        Cmd::OutputSize(w, h) => r.set_output_size(w, h),
        Cmd::Attach(Handles(w, d), reply) => {
            reply.send(r.attach_window(w, d)).ok();
        }
        Cmd::AttachSurface(s, reply) => {
            reply.send(r.attach_surface(s)).ok();
        }
        Cmd::CreateTexture(id, desc) => r.create_texture(id, desc),
        Cmd::CreateCube(id, desc) => r.create_cube_texture(id, desc),
        Cmd::Upload {
            id,
            level,
            rect,
            pitch,
            bytes,
        } => r.upload(id, level, rect, pitch, &bytes),
        Cmd::BackWrite(format, rect, pitch, bytes) => {
            r.write_back_buffer(format, rect, pitch, &bytes)
        }
        Cmd::VideoFrame(format, size, bytes, to, alone) => r.video_frame(format, size, &bytes, to, alone),
        Cmd::Destroy(id) => r.destroy(id),
        Cmd::Clear(f, c, z, s) => r.clear(f, c, z, s),
        Cmd::Draw(call) => r.draw(call),
        Cmd::Present(visible) => {
            r.present(visible);
            let mut p = shared.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.presented += 1;
            shared.changed.notify_all();
        }
        Cmd::ReadBack(reply) => {
            reply.send(r.read_back()).ok();
        }
        Cmd::ReadBackLater(reply) => r.read_back_later(reply),
        Cmd::ReadBackRect(rect, reply) => {
            reply.send(r.read_back_rect(rect)).ok();
        }
        Cmd::Overlay(img) => r.set_overlay(img.as_ref()),
        Cmd::Wheel(img, x, y) => r.set_wheel(img.as_ref(), x, y),
        Cmd::Card(img, x, y) => r.set_card(img.as_ref(), x, y),
        Cmd::Counter(img, x, y) => r.set_counter(img.as_ref(), x, y),
        Cmd::Target(t) => r.set_target(t),
        Cmd::Blur(dst, tmp, pairs, falloff) => r.blur_target(dst, tmp, pairs, falloff),
        Cmd::Gamma(g) => r.set_gamma_ramp(g),
        Cmd::CacheBuffer(k, size, index) => r.cache_buffer(k, size, index),
        Cmd::CacheWrite(k, off, bytes) => r.cache_write(k, off, &bytes),
        Cmd::CacheDrop(k) => r.cache_drop(k),
        Cmd::CacheRead(k, reply) => {
            reply.send(r.cache_read(k)).ok();
        }
        Cmd::HitSave(rect) => r.hit_save(rect),
        Cmd::HitRestore(rect) => r.hit_restore(rect),
        Cmd::HitTile(tile, rect) => r.hit_tile(tile, rect),
        Cmd::HitTiles(n, reply) => {
            reply.send(r.hit_tiles(n)).ok();
        }
    }
}

impl ThreadedRenderer {
    /// Starts the render thread, which owns `inner` from now on.
    pub fn new<R: Renderer + Send + 'static>(inner: R) -> Self {
        let caches_geometry = inner.caches_geometry();
        let hit_batching = inner.hit_batching();
        let reads_back_later = inner.reads_back_later();
        let instance = inner.surface_instance();
        let (tx, rx) = channel::<Vec<Cmd>>();
        let (spare_tx, spare) = channel();
        let shared = Arc::new(Shared {
            progress: Mutex::new(Progress {
                presented: 0,
                failed: None,
            }),
            changed: Condvar::new(),
            dead: AtomicBool::new(false),
        });
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("rs3-render".into())
            .spawn(move || {
                let mut inner = inner;
                let served = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    while let Ok(mut batch) = rx.recv() {
                        for cmd in batch.drain(..) {
                            run(&mut inner, cmd, &sh);
                        }
                        spare_tx.send(batch).ok();
                    }
                }));
                if let Err(e) = served {
                    let mut p = sh.progress.lock().unwrap_or_else(|e| e.into_inner());
                    p.failed = Some(panic_message(&*e));
                    sh.dead.store(true, Ordering::Release);
                    sh.changed.notify_all();
                }
                // The commands still queued (and their reply channels) go with `rx`, then the
                // renderer and its window surface.
                drop(rx);
                drop(inner);
            })
            .expect("render thread");
        Self {
            batch: Vec::with_capacity(BATCH),
            tx: Some(tx),
            spare,
            shared,
            thread: Some(thread),
            presents: 0,
            caches_geometry,
            hit_batching,
            reads_back_later,
            instance,
            attached: false,
        }
    }

    /// The render thread has died: wait for it to finish, then panic with its message.
    #[cold]
    fn fail(&mut self) -> ! {
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
        let msg = self
            .shared
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .failed
            .clone()
            .unwrap_or_else(|| "it stopped".into());
        panic!("render thread panicked: {msg}");
    }

    fn push(&mut self, cmd: Cmd) {
        self.room();
        self.put(cmd);
    }

    /// Checks the render thread is alive and makes room for one more command. Called before
    /// the command is built, so [`put`](Self::put) can write it straight into the batch: a
    /// `Vec::push` of a built command took a second, stack copy of the whole command (1.7 KB,
    /// the size of a draw) first.
    #[inline(always)]
    fn room(&mut self) {
        if self.shared.dead.load(Ordering::Relaxed) {
            self.fail();
        }
        self.batch.reserve(1);
    }

    /// Adds a command after [`room`](Self::room), and sends a full batch.
    #[inline(always)]
    fn put(&mut self, cmd: Cmd) {
        let len = self.batch.len();
        // No panic path between building the command and writing it (a panic here would make
        // the compiler keep a stack copy to drop): `room`'s `reserve(1)` guarantees the space.
        debug_assert!(len < self.batch.capacity());
        // SAFETY: `room` reserved space for one more element at `len`, and nothing has been
        // added since; it is written, then counted.
        unsafe {
            self.batch.as_mut_ptr().add(len).write(cmd);
            self.batch.set_len(len + 1);
        }
        if self.batch.len() >= BATCH {
            self.send();
        }
    }

    /// Sends the batch so far to the render thread.
    fn send(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let next = self
            .spare
            .try_recv()
            .unwrap_or_else(|_| Vec::with_capacity(BATCH));
        let batch = std::mem::replace(&mut self.batch, next);
        let sent = self.tx.as_ref().is_some_and(|tx| tx.send(batch).is_ok());
        if !sent {
            self.fail();
        }
    }

    /// A call that returns data: sends everything so far and waits for the reply.
    fn ask<T>(&mut self, cmd: impl FnOnce(Sender<T>) -> Cmd) -> T {
        let (reply, answer) = channel();
        self.push(cmd(reply));
        self.send();
        match answer.recv() {
            Ok(v) => v,
            Err(_) => self.fail(),
        }
    }
}

impl Drop for ThreadedRenderer {
    /// Finishes the queued work and drops the inner renderer (and its window surface) before
    /// returning.
    fn drop(&mut self) {
        if !self.shared.dead.load(Ordering::Relaxed)
            && !self.batch.is_empty()
            && let Some(tx) = &self.tx
        {
            tx.send(std::mem::take(&mut self.batch)).ok();
        }
        self.tx = None;
        if let Some(t) = self.thread.take() {
            t.join().ok();
        }
    }
}

// A method that is not here gets the trait's empty default without a word: `tests/render_thread.rs`
// compares the two lists. `surface_instance` and `attach_surface` are left out on purpose: `attach_window`
// does the inner renderer's part of both, so whoever holds this renderer has no surface to make for it.
impl Renderer for ThreadedRenderer {
    fn resize(&mut self, w: u32, h: u32) {
        self.push(Cmd::Resize(w, h));
    }

    fn set_output_size(&mut self, w: u32, h: u32) {
        self.push(Cmd::OutputSize(w, h));
    }

    fn attach_window(
        &mut self,
        window: RawWindowHandle,
        display: Option<RawDisplayHandle>,
    ) -> Result<(), String> {
        let Some(instance) = &self.instance else {
            return self.ask(|r| Cmd::Attach(Handles(window, display), r));
        };
        if self.attached {
            return Ok(()); // as the inner renderer: a re-created device keeps the surface
        }
        // Made here, on the window's thread; used from the render thread.
        let surface = crate::gpu::make_surface(instance, window, display)?;
        self.ask(|r| Cmd::AttachSurface(surface, r))?;
        self.attached = true;
        Ok(())
    }

    fn create_texture(&mut self, id: u32, desc: TexDesc) {
        self.push(Cmd::CreateTexture(id, desc));
    }

    fn create_cube_texture(&mut self, id: u32, desc: TexDesc) {
        self.push(Cmd::CreateCube(id, desc));
    }

    fn upload(&mut self, id: u32, level: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        self.push(Cmd::Upload {
            id,
            level,
            rect,
            pitch,
            bytes: bytes.to_vec(),
        });
    }

    fn write_back_buffer(&mut self, format: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        self.push(Cmd::BackWrite(format, rect, pitch, bytes.to_vec()));
    }

    fn video_frame(&mut self, format: u32, size: (u32, u32), bytes: &[u8], to: Rect, alone: bool) {
        self.push(Cmd::VideoFrame(format, size, bytes.to_vec(), to, alone));
    }

    fn destroy(&mut self, id: u32) {
        self.push(Cmd::Destroy(id));
    }

    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) {
        self.push(Cmd::Clear(flags, color, z, stencil));
    }

    fn draw(&mut self, call: DrawCall) {
        self.room();
        self.put(Cmd::Draw(call));
    }

    fn present(&mut self, visible: bool) {
        self.push(Cmd::Present(visible));
        self.send();
        self.presents += 1;
        let mut p = self
            .shared
            .progress
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while self.presents - p.presented > FRAMES_AHEAD && p.failed.is_none() {
            p = self
                .shared
                .changed
                .wait(p)
                .unwrap_or_else(|e| e.into_inner());
        }
        let failed = p.failed.is_some();
        drop(p);
        if failed {
            self.fail();
        }
    }

    fn read_back(&mut self) -> Option<Image> {
        self.ask(Cmd::ReadBack)
    }

    fn reads_back_later(&self) -> bool {
        self.reads_back_later
    }

    fn read_back_later(&mut self, reply: Sender<LateImage>) {
        self.push(Cmd::ReadBackLater(reply));
    }

    fn read_back_rect(&mut self, rect: Rect) -> Option<Image> {
        self.ask(|reply| Cmd::ReadBackRect(rect, reply))
    }

    fn set_overlay(&mut self, img: Option<&Image>) {
        self.push(Cmd::Overlay(img.cloned()));
    }

    fn set_wheel(&mut self, img: Option<&Image>, x: u32, y: u32) {
        self.push(Cmd::Wheel(img.cloned(), x, y));
    }

    fn set_card(&mut self, img: Option<&Image>, x: u32, y: u32) {
        self.push(Cmd::Card(img.cloned(), x, y));
    }

    fn set_counter(&mut self, img: Option<&Image>, x: u32, y: u32) {
        self.push(Cmd::Counter(img.cloned(), x, y));
    }

    fn set_target(&mut self, target: Option<(u32, u32)>) {
        self.push(Cmd::Target(target));
    }

    fn blur_target(&mut self, dst: (u32, u32), tmp: u32, pairs: u32, falloff: f32) {
        self.push(Cmd::Blur(dst, tmp, pairs, falloff));
    }

    fn set_gamma_ramp(&mut self, ramp: Option<Box<[u16; 768]>>) {
        self.push(Cmd::Gamma(ramp));
    }

    fn caches_geometry(&self) -> bool {
        self.caches_geometry
    }

    fn hit_batching(&self) -> bool {
        self.hit_batching
    }

    fn hit_save(&mut self, rect: Rect) {
        self.push(Cmd::HitSave(rect));
    }

    fn hit_restore(&mut self, rect: Rect) {
        self.push(Cmd::HitRestore(rect));
    }

    fn hit_tile(&mut self, tile: u32, rect: Rect) {
        self.push(Cmd::HitTile(tile, rect));
    }

    fn hit_tiles(&mut self, n: u32) -> Option<Vec<u8>> {
        self.ask(|reply| Cmd::HitTiles(n, reply))
    }

    fn cache_buffer(&mut self, key: u64, size: u64, index: bool) {
        self.push(Cmd::CacheBuffer(key, size, index));
    }

    fn cache_write(&mut self, key: u64, offset: u64, bytes: &[u8]) {
        self.push(Cmd::CacheWrite(key, offset, bytes.to_vec()));
    }

    fn cache_drop(&mut self, key: u64) {
        self.push(Cmd::CacheDrop(key));
    }

    fn cache_read(&mut self, key: u64) -> Option<Vec<u8>> {
        self.ask(|r| Cmd::CacheRead(key, r))
    }
}
