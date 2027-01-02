//! `ThreadedRenderer`: every call reaches the inner renderer on its own thread, in order;
//! replies come back; presents are bounded; a render-thread panic reaches the caller.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use d3d8::ThreadedRenderer;
use d3d8::renderer::{DrawCall, Image, LateImage, Rect, Renderer, TexDesc, Transforms, Viewport};
use d3d8::state::{StateKey, default_render_states, default_stage_states};

fn call(prim: u32, vertices: Vec<u8>) -> DrawCall {
    let state = StateKey::from_state(&default_render_states(), &default_stage_states(), 0x44, 0);
    DrawCall {
        fvf: state.fvf,
        state,
        prim,
        stride: 4,
        vertices,
        indices: Some(vec![0, 1, 2]),
        cached: None,
        textures: [None; 8],
        transforms: Transforms::default(),
        lighting: Default::default(),
        viewport: Viewport::default(),
        tfactor: 0,
        alpha_ref: 0,
    }
}

/// Records every call (with its data) in a log shared with the test.
struct Rec {
    log: Arc<Mutex<Vec<String>>>,
    draws: u8,
}

impl Rec {
    fn new() -> (Self, Arc<Mutex<Vec<String>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                log: log.clone(),
                draws: 0,
            },
            log,
        )
    }
    fn push(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
}

impl Renderer for Rec {
    fn resize(&mut self, w: u32, h: u32) {
        self.push(format!("resize {w}x{h}"));
    }
    fn set_output_size(&mut self, w: u32, h: u32) {
        self.push(format!("output {w}x{h}"));
    }
    fn create_texture(&mut self, id: u32, desc: TexDesc) {
        self.push(format!("texture {id} {}x{}", desc.width, desc.height));
    }
    fn upload(&mut self, id: u32, level: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        self.push(format!("upload {id} {level} {rect:?} {pitch} {bytes:?}"));
    }
    fn write_back_buffer(&mut self, format: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        self.push(format!("back {format} {rect:?} {pitch} {bytes:?}"));
    }
    fn destroy(&mut self, id: u32) {
        self.push(format!("destroy {id}"));
    }
    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) {
        self.push(format!("clear {flags} {color:#x} {z} {stencil}"));
    }
    fn draw(&mut self, call: DrawCall) {
        self.draws += 1;
        self.push(format!(
            "draw {} {:?} {:?}",
            call.prim, call.vertices, call.indices
        ));
    }
    fn present(&mut self, visible: bool) {
        self.push(format!("present {visible}"));
    }
    /// A 1x1 image whose red channel is the number of draws seen so far.
    fn read_back(&mut self) -> Option<Image> {
        self.push("read_back".into());
        Some(Image {
            w: 1,
            h: 1,
            rgba: vec![self.draws, 0, 0, 255],
        })
    }
    fn reads_back_later(&self) -> bool {
        true
    }
    fn read_back_later(&mut self, reply: mpsc::Sender<LateImage>) {
        let img = self.read_back();
        reply.send(Box::new(move || img)).ok();
    }
    fn set_overlay(&mut self, img: Option<&Image>) {
        self.push(format!(
            "overlay {:?}",
            img.map(|i| (i.w, i.h, i.rgba.clone()))
        ));
    }
    fn set_counter(&mut self, img: Option<&Image>, x: u32, y: u32) {
        self.push(format!(
            "counter {:?} at {x},{y}",
            img.map(|i| (i.w, i.h, i.rgba.clone()))
        ));
    }
    fn set_target(&mut self, target: Option<(u32, u32)>) {
        self.push(format!("target {target:?}"));
    }
    fn blur_target(&mut self, dst: (u32, u32), tmp: u32, pairs: u32, falloff: f32) {
        self.push(format!("blur {dst:?} {tmp} {pairs} {falloff}"));
    }
    fn caches_geometry(&self) -> bool {
        true
    }
    fn cache_buffer(&mut self, key: u64, size: u64, index: bool) {
        self.push(format!("cache_buffer {key} {size} {index}"));
    }
    fn cache_write(&mut self, key: u64, offset: u64, bytes: &[u8]) {
        self.push(format!("cache_write {key} {offset} {bytes:?}"));
    }
    fn cache_drop(&mut self, key: u64) {
        self.push(format!("cache_drop {key}"));
    }
    fn cache_read(&mut self, key: u64) -> Option<Vec<u8>> {
        self.push(format!("cache_read {key}"));
        Some(vec![key as u8; 4])
    }
}

#[test]
fn calls_reach_the_inner_renderer_in_order_with_their_data() {
    let (rec, log) = Rec::new();
    let mut r = ThreadedRenderer::new(rec);
    assert!(r.caches_geometry(), "asked of the inner renderer");
    r.resize(320, 240);
    r.create_texture(
        7,
        TexDesc {
            width: 4,
            height: 2,
            levels: 1,
            format: 21,
        },
    );
    let mut bytes = vec![1, 2, 3, 4];
    r.upload(
        7,
        0,
        Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        },
        4,
        &bytes,
    );
    bytes[0] = 99; // the caller's buffer is its own again once the call returns
    r.write_back_buffer(
        22,
        Rect {
            x: 2,
            y: 1,
            w: 1,
            h: 1,
        },
        4,
        &[5, 6, 7, 8],
    );
    r.set_target(Some((7, 0)));
    r.clear(3, 0xFF00_00FF, 1.0, 0);
    r.draw(call(4, vec![9, 8, 7, 6]));
    r.blur_target((7, 0), 8, 3, -0.5);
    r.cache_buffer(5, 64, false);
    r.cache_write(5, 8, &[4, 3, 2, 1]);
    assert_eq!(
        r.cache_read(5),
        Some(vec![5; 4]),
        "a reply from the inner renderer"
    );
    r.cache_drop(5);
    r.set_target(None);
    r.set_overlay(Some(&Image {
        w: 1,
        h: 1,
        rgba: vec![1, 2, 3, 4],
    }));
    r.set_overlay(None);
    r.set_counter(
        Some(&Image {
            w: 1,
            h: 1,
            rgba: vec![5, 6, 7, 8],
        }),
        30,
        4,
    );
    r.set_counter(None, 0, 0);
    r.destroy(7);
    r.set_output_size(640, 480);
    r.present(false);
    r.read_back();
    let want = [
        "resize 320x240",
        "texture 7 4x2",
        "upload 7 0 Rect { x: 0, y: 0, w: 1, h: 1 } 4 [1, 2, 3, 4]",
        "back 22 Rect { x: 2, y: 1, w: 1, h: 1 } 4 [5, 6, 7, 8]",
        "target Some((7, 0))",
        "clear 3 0xff0000ff 1 0",
        "draw 4 [9, 8, 7, 6] Some([0, 1, 2])",
        "blur (7, 0) 8 3 -0.5",
        "cache_buffer 5 64 false",
        "cache_write 5 8 [4, 3, 2, 1]",
        "cache_read 5",
        "cache_drop 5",
        "target None",
        "overlay Some((1, 1, [1, 2, 3, 4]))",
        "overlay None",
        "counter Some((1, 1, [5, 6, 7, 8])) at 30,4",
        "counter None at 0,0",
        "destroy 7",
        "output 640x480",
        "present false",
        "read_back",
    ];
    assert_eq!(*log.lock().unwrap(), want);
}

/// The trait's empty defaults are for renderers that have no use for a call. The threaded one has to hand on every
/// one of them: one that is forgotten does nothing in play, and nothing says so.
#[test]
fn every_method_of_a_renderer_is_handed_on() {
    // The names of the functions between `from` and the brace that closes it.
    let methods = |text: &str, from: &str| -> Vec<String> {
        let at = text.find(from).unwrap_or_else(|| panic!("no {from}"));
        let block = text[at..].lines().skip(1).take_while(|l| *l != "}");
        let name = |l: &str| Some(l.strip_prefix("    fn ")?.split(['(', '<']).next()?.to_owned());
        block.filter_map(name).collect()
    };
    let all = methods(include_str!("../src/renderer.rs"), "pub trait Renderer {");
    let here = methods(include_str!("../src/threaded.rs"), "impl Renderer for ThreadedRenderer {");
    assert!(all.len() > 30 && all.iter().any(|m| m == "blur_target"), "{all:?}");
    // `attach_window` does what these two are for.
    let left_out = ["surface_instance", "attach_surface"];
    let forgotten: Vec<_> = all.iter().filter(|m| !here.contains(m) && !left_out.contains(&m.as_str())).collect();
    assert!(forgotten.is_empty(), "ThreadedRenderer does not hand on {forgotten:?}");
}

#[test]
fn read_back_after_draws_shows_those_draws() {
    let (rec, _log) = Rec::new();
    let mut r = ThreadedRenderer::new(rec);
    for _ in 0..3 {
        r.draw(call(4, vec![0; 4]));
    }
    assert_eq!(r.read_back().map(|i| i.rgba[0]), Some(3));
    r.present(true);
    r.draw(call(4, vec![0; 4]));
    assert_eq!(r.read_back().map(|i| i.rgba[0]), Some(4));
}

#[test]
fn read_back_later_does_not_wait_for_the_render_thread() {
    let (tx, release) = mpsc::channel();
    let started = Arc::new(AtomicUsize::new(0));
    let mut r = ThreadedRenderer::new(Gate { release, started });
    assert!(r.reads_back_later());
    r.present(true); // rendering until released
    let (reply, image) = mpsc::channel();
    r.read_back_later(reply);
    r.present(true);
    assert_eq!(image.try_recv().err(), Some(mpsc::TryRecvError::Empty));
    tx.send(()).unwrap();
    assert!(image.recv().is_ok_and(|image| image().is_none()));
    tx.send(()).unwrap();
}

#[test]
fn read_back_later_shows_the_draws_before_it() {
    let (rec, _log) = Rec::new();
    let mut r = ThreadedRenderer::new(rec);
    r.draw(call(4, vec![0; 4]));
    let (reply, image) = mpsc::channel();
    r.read_back_later(reply);
    r.draw(call(4, vec![0; 4]));
    r.present(true);
    assert_eq!(image.recv().unwrap()().map(|i| i.rgba[0]), Some(1));
}

#[test]
fn a_renderer_that_cannot_read_back_later_says_so() {
    assert!(!ThreadedRenderer::new(Boom).reads_back_later());
}

/// The GPU path: a clear on the render thread is in the image read back.
#[test]
fn read_back_through_the_thread_on_the_gpu() {
    if std::env::var_os("RS3_SKIP_GPU_TESTS").is_some() || !d3d8::gpu_available() {
        eprintln!("skipping: no GPU");
        return;
    }
    let gpu = d3d8::WgpuRenderer::new_offscreen(16, 16).expect("GPU");
    let mut r = ThreadedRenderer::new(gpu);
    r.clear(1, 0xFF00_FF00, 1.0, 0); // D3DCLEAR_TARGET, green
    r.present(true);
    r.clear(1, 0xFFFF_0000, 1.0, 0); // red, after the present
    let img = r.read_back().expect("read back");
    assert_eq!((img.w, img.h), (16, 16));
    assert_eq!(&img.rgba[..4], &[255, 0, 0, 255]);
}

/// Each present waits until the test releases it.
struct Gate {
    release: mpsc::Receiver<()>,
    started: Arc<AtomicUsize>,
}

impl Renderer for Gate {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: DrawCall) {}
    fn present(&mut self, _: bool) {
        self.started.fetch_add(1, Ordering::SeqCst);
        self.release.recv().ok();
    }
    fn read_back(&mut self) -> Option<Image> {
        None
    }
    fn reads_back_later(&self) -> bool {
        true
    }
    fn read_back_later(&mut self, reply: mpsc::Sender<LateImage>) {
        reply.send(Box::new(|| None)).ok();
    }
}

#[test]
fn present_blocks_when_a_frame_is_already_queued() {
    let (tx, release) = mpsc::channel();
    let started = Arc::new(AtomicUsize::new(0));
    let mut r = ThreadedRenderer::new(Gate {
        release,
        started: started.clone(),
    });
    let t = Instant::now();
    r.present(true); // rendering
    r.present(true); // queued
    assert!(
        t.elapsed() < Duration::from_millis(150),
        "two presents return at once"
    );
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        tx.send(()).unwrap(); // the first frame is done
        tx
    });
    let t = Instant::now();
    r.present(true); // waits for the first
    let waited = t.elapsed();
    assert!(
        waited >= Duration::from_millis(200),
        "the third present waited for the first ({waited:?})"
    );
    assert!(started.load(Ordering::SeqCst) >= 1);
    let tx = releaser.join().unwrap();
    tx.send(()).unwrap();
    tx.send(()).unwrap();
    drop(r);
    assert_eq!(
        started.load(Ordering::SeqCst),
        3,
        "every present reached it"
    );
}

/// Panics on its first draw.
struct Boom;

impl Renderer for Boom {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: DrawCall) {
        panic!("inner renderer exploded");
    }
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        None
    }
}

fn message(e: &Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>()
        .cloned()
        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

#[test]
fn a_render_thread_panic_surfaces_on_the_caller() {
    let mut r = ThreadedRenderer::new(Boom);
    r.draw(call(4, vec![0; 4]));
    let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        r.read_back();
    }))
    .expect_err("the caller panics");
    assert!(
        message(&e).contains("inner renderer exploded"),
        "{:?}",
        message(&e)
    );
    // Later calls (presents included) panic too instead of waiting forever.
    for _ in 0..3 {
        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.present(true)))
            .expect_err("still failing");
        assert!(message(&e).contains("inner renderer exploded"));
    }
}

/// Sets a flag when dropped.
struct DropFlag(Arc<AtomicUsize>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Renderer for DropFlag {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
    fn draw(&mut self, _: DrawCall) {}
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        None
    }
}

#[test]
fn dropping_it_drops_the_inner_renderer_before_returning() {
    let n = Arc::new(AtomicUsize::new(0));
    let mut r = ThreadedRenderer::new(DropFlag(n.clone()));
    r.present(true);
    drop(r);
    assert_eq!(
        n.load(Ordering::SeqCst),
        1,
        "the window surface goes before the window"
    );
}

/// Keeps every draw it gets, whole, and counts clears in between.
struct Keep(Arc<Mutex<Vec<Result<DrawCall, u32>>>>);

impl Renderer for Keep {
    fn resize(&mut self, _: u32, _: u32) {}
    fn create_texture(&mut self, _: u32, _: TexDesc) {}
    fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
    fn destroy(&mut self, _: u32) {}
    fn clear(&mut self, _: u32, color: u32, _: f32, _: u32) {
        self.0.lock().unwrap().push(Err(color));
    }
    fn draw(&mut self, call: DrawCall) {
        self.0.lock().unwrap().push(Ok(call));
    }
    fn present(&mut self, _: bool) {}
    fn read_back(&mut self) -> Option<Image> {
        None
    }
}

/// A draw that differs from its neighbours in every part that is copied.
fn varied(i: u32) -> DrawCall {
    let mut c = call(i % 6, (0..(i % 37) as u8).collect());
    c.state.rs[3] = i;
    c.state.tss[i as usize % 8][5] = i * 3;
    c.state.lights = i & 0xFFFF;
    c.textures[i as usize % 8] = Some(i);
    c.transforms.texture[i as usize % 8][i as usize % 16] = i as f32;
    c.transforms.world[5] = -(i as f32);
    c.indices = (!i.is_multiple_of(3)).then(|| vec![i as u16; (i % 5) as usize]);
    c.tfactor = i.wrapping_mul(2654435761);
    c
}

/// Many batches' worth of draws, with other commands between them: every draw reaches the
/// inner renderer whole (all of its fields), in order.
#[test]
fn draws_across_many_batches_arrive_whole_and_in_order() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let mut r = ThreadedRenderer::new(Keep(got.clone()));
    let mut want = Vec::new();
    for i in 0..1000u32 {
        if i.is_multiple_of(7) {
            r.clear(1, i, 1.0, 0);
            want.push(Err(i));
        }
        r.draw(varied(i));
        want.push(Ok(varied(i)));
    }
    r.read_back(); // waits for everything sent so far
    assert_eq!(*got.lock().unwrap(), want);
}

/// Game-thread cost of handing 200,000 draws to the render thread (the inner renderer drops
/// them). Indicative only:
///
///     cargo test --release -p d3d8 --test render_thread draw_handoff_cost_bench -- --ignored --nocapture
#[test]
#[ignore]
fn draw_handoff_cost_bench() {
    struct Drop0;
    impl Renderer for Drop0 {
        fn resize(&mut self, _: u32, _: u32) {}
        fn create_texture(&mut self, _: u32, _: TexDesc) {}
        fn upload(&mut self, _: u32, _: u32, _: Rect, _: u32, _: &[u8]) {}
        fn destroy(&mut self, _: u32) {}
        fn clear(&mut self, _: u32, _: u32, _: f32, _: u32) {}
        fn draw(&mut self, _: DrawCall) {}
        fn present(&mut self, _: bool) {}
        fn read_back(&mut self) -> Option<Image> {
            None
        }
    }
    let mut r = ThreadedRenderer::new(Drop0);
    let template = call(4, Vec::new());
    let n = 200_000;
    let t = Instant::now();
    for i in 0..n {
        let mut c = template.clone();
        c.prim = i;
        r.draw(c);
    }
    let el = t.elapsed();
    r.read_back();
    eprintln!(
        "draw handoff: {:.0} ns a draw (clone included)",
        el.as_secs_f64() * 1e9 / f64::from(n)
    );
}
