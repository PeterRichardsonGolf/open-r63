//! What the audio device's callback thread must not do: allocate, or wait for a thread that does.
//! The allocator of this test program counts per thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use dsound::engine::{Engine, VoiceParams};
use dsound::mixer::{Format, RATE};

mod blocks;

thread_local! {
    static COUNTED: Cell<u32> = const { Cell::new(0) };
    /// A large allocation of this thread waits until the other one has had the engine.
    static MEETS: Cell<bool> = const { Cell::new(false) };
}
static INSIDE: AtomicBool = AtomicBool::new(false);
static SERVED: AtomicBool = AtomicBool::new(false);
static STARVED: AtomicBool = AtomicBool::new(false);

struct Watched;

fn note(size: usize) {
    COUNTED.with(|c| c.set(c.get() + 1));
    if size >= 16 << 10 && MEETS.with(|m| m.replace(false)) {
        INSIDE.store(true, SeqCst);
        let start = Instant::now();
        while !SERVED.load(SeqCst) {
            if start.elapsed() > Duration::from_secs(5) {
                STARVED.store(true, SeqCst);
                break;
            }
            std::hint::spin_loop();
        }
    }
}

// SAFETY: every call goes to the system allocator as it came; `note` does not allocate.
unsafe impl GlobalAlloc for Watched {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        note(size);
        unsafe { System.realloc(p, l, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        COUNTED.with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOCATOR: Watched = Watched;

/// Nothing is allocated or freed while mixing: with the first change of room, a block longer than the
/// ones before, and the ring of recent sound running full (10 s).
#[test]
fn mixing_never_allocates() {
    let e = Engine::new();
    e.set_reverb(Some(blocks::fire_hangar()));
    let fmt = Format {
        channels: 1,
        bits: 16,
        rate: RATE,
    };
    let here = VoiceParams {
        gains: (0.5, 0.5),
        rate: RATE,
        looping: true,
        send: 0.5,
        elsewhere: None,
    };
    e.add_voice(1, fmt, 9600);
    e.set_params(1, here);
    e.play(1);
    let mut out = vec![0f32; 2 * RATE as usize];
    let mut mix = |frames: usize| {
        let before = COUNTED.with(Cell::get);
        e.render(&mut out[..2 * frames]);
        COUNTED.with(Cell::get) - before
    };
    assert_eq!(mix(480), 0, "the first block");
    e.set_params(
        1,
        VoiceParams {
            elsewhere: Some(0.1),
            ..here
        },
    );
    assert_eq!(mix(480), 0, "a sound changes rooms");
    assert_eq!(mix(9600), 0, "200 ms at once");
    assert_eq!(mix(RATE as usize), 0, "a second at once");
    for s in 0..11 {
        assert_eq!(mix(RATE as usize), 0, "second {s}");
    }
}

/// The reverb's delay lines are made while the audio thread can still have the engine.
#[test]
fn the_audio_thread_does_not_wait_while_the_reverb_is_made() {
    let e = Engine::new();
    let audio = e.clone();
    let thread = std::thread::spawn(move || {
        while !INSIDE.load(SeqCst) {
            std::hint::spin_loop();
        }
        audio.render(&mut [0.0; 128]);
        SERVED.store(true, SeqCst);
    });
    MEETS.with(|m| m.set(true));
    e.set_reverb(Some(blocks::fire_hangar()));
    assert!(!MEETS.with(Cell::get), "the reverb was made here");
    thread.join().unwrap();
    assert!(!STARVED.load(SeqCst), "it waited for the delay lines");
}
