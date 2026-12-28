//! The mixing engine on its own: shared between the guest API (the game's frame thread) and
//! the audio device's callback thread.

use dsound::engine::{Engine, VoiceParams};
use dsound::mixer::Format;

mod blocks;

fn mono16(rate: u32) -> Format {
    Format {
        channels: 1,
        bits: 16,
        rate,
    }
}

fn samples(value: i16, n: usize) -> Vec<u8> {
    (0..n).flat_map(|_| value.to_le_bytes()).collect()
}

fn unity(rate: u32, looping: bool) -> VoiceParams {
    VoiceParams {
        gains: (1.0, 1.0),
        rate,
        looping,
        send: 0.0,
        elsewhere: None,
    }
}

#[test]
fn render_mixes_written_data_and_advances_the_cursor() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 200);
    e.write(1, 0, &samples(16384, 100));
    e.set_params(1, unity(48_000, false));
    e.play(1);
    let mut out = vec![0f32; 2 * 10];
    e.render(&mut out);
    assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-3), "{out:?}");
    assert_eq!(e.pos(1) as u32, 10);
    assert!(e.playing(1));
    let s = e.stats();
    assert_eq!(s.mixed_frames, 10);
    assert!(s.peak > 0.49 && s.audible_frames == 10, "{s:?}");
}

#[test]
fn one_shots_stop_at_the_end_and_loops_wrap() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 20); // 10 frames
    e.write(1, 0, &samples(1000, 10));
    e.set_params(1, unity(48_000, false));
    e.play(1);
    e.add_voice(2, mono16(48_000), 20);
    e.write(2, 0, &samples(1000, 10));
    e.set_params(2, unity(48_000, true));
    e.play(2);
    let mut out = vec![0f32; 2 * 25];
    e.render(&mut out);
    assert!(!e.playing(1), "the one-shot ended");
    assert!(e.playing(2), "the loop keeps going");
    assert_eq!(e.pos(2) as u32, 5, "25 frames into a 10-frame loop");
}

#[test]
fn writes_land_at_their_offset_and_duplicates_share_data() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 8);
    e.share_voice(2, 1);
    e.write(1, 4, &samples(16384, 2)); // frames 2 and 3
    e.set_params(2, unity(48_000, false));
    e.play(2);
    let mut out = vec![0f32; 2 * 4];
    e.render(&mut out);
    let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
    assert!(left[0].abs() < 1e-3 && left[1].abs() < 1e-3, "{left:?}");
    assert!((left[2] - 0.5).abs() < 1e-3 && (left[3] - 0.5).abs() < 1e-3, "{left:?}");
    e.remove_voice(1);
    e.set_pos(2, 0.0);
    e.play(2);
    e.render(&mut out);
    assert!(
        (out[4] - 0.5).abs() < 1e-3,
        "removing the parent leaves the duplicate's data: {out:?}"
    );
}

#[test]
fn stop_and_set_position_take_effect_at_once() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 200);
    e.set_params(1, unity(48_000, true));
    e.play(1);
    e.set_pos(1, 40.0);
    assert_eq!(e.pos(1) as u32, 40);
    e.stop(1);
    let mut out = vec![0f32; 2 * 10];
    e.render(&mut out);
    assert_eq!(e.pos(1) as u32, 40, "a stopped voice does not move");
    assert!(!e.playing(1));
}

#[test]
fn renders_from_another_thread_while_the_owner_writes() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 192_000); // 2 s: 1 s of rendering does not wrap
    e.set_params(1, unity(48_000, true));
    e.play(1);
    let device = {
        let e = e.clone();
        std::thread::spawn(move || {
            let mut out = vec![0f32; 2 * 480];
            for _ in 0..100 {
                e.render(&mut out);
            }
        })
    };
    for i in 0..100 {
        e.write(1, (i * 960) % 96_000, &samples(100, 480));
    }
    device.join().unwrap();
    assert_eq!(e.stats().mixed_frames, 48_000);
    assert_eq!(e.pos(1) as u32, 48_000);
}

#[test]
fn the_ring_keeps_what_was_rendered() {
    let e = Engine::new();
    let mut out = vec![0f32; 2 * 100];
    e.render(&mut out);
    assert_eq!(e.recent().len(), 200);
}

#[test]
fn a_starved_stream_goes_quiet_instead_of_replaying_stale_data() {
    let e = Engine::new();
    // A 100-frame looping stream, filled before it plays.
    e.add_voice(1, mono16(48_000), 200);
    e.write(1, 0, &samples(16384, 100));
    e.set_params(1, unity(48_000, true));
    e.play(1);
    let mut half = vec![0f32; 2 * 50];
    e.render(&mut half);
    // The game refills the half just played (behind the cursor): fresh up to frame 150.
    e.write(1, 0, &samples(16384, 50));
    let mut out = vec![0f32; 2 * 100];
    e.render(&mut out); // frames 50..150
    assert!((out[2 * 99] - 0.5).abs() < 1e-3, "fresh data plays");
    // No more refills (the game is stuck loading): stale data is not replayed.
    e.render(&mut out); // frames 150..250
    assert!(out.iter().all(|s| s.abs() < 1e-6), "stale data is not replayed");
    assert_eq!(e.pos(1) as u32, 50, "the cursor keeps moving");
    // A refill brings it back.
    e.write(1, 0, &samples(16384, 100));
    e.render(&mut out);
    assert!((out[0] - 0.5).abs() < 1e-3, "fresh again");
}

#[test]
fn a_static_loop_keeps_looping() {
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 200);
    e.write(1, 0, &samples(16384, 100)); // written once, before it plays
    e.set_params(1, unity(48_000, true));
    e.play(1);
    let mut out = vec![0f32; 2 * 1000];
    e.render(&mut out);
    assert!((out[2 * 999] - 0.5).abs() < 1e-3, "an ambient loop never starves");
}

/// Renders two 100-frame blocks of one voice and returns each block's hash.
fn block_hashes(data: &[u8]) -> Vec<u64> {
    let e = Engine::new();
    e.hash_blocks(true);
    e.add_voice(1, mono16(48_000), 800);
    e.write(1, 0, data);
    e.set_params(1, unity(48_000, true));
    e.play(1);
    let mut out = vec![0f32; 2 * 100];
    (0..2)
        .map(|_| {
            e.render(&mut out);
            e.last_block_hash()
        })
        .collect()
}

#[test]
fn audio_hash_is_stable_for_same_input_and_changes_with_one_sample() {
    let mut data: Vec<u8> = (0..400i16).flat_map(|i| (i * 40).to_le_bytes()).collect();
    let a = block_hashes(&data);
    assert_eq!(a, block_hashes(&data), "the same input hashes the same, block by block");
    assert_ne!(a[0], a[1], "the hash covers the block's samples, not only its length");
    // One sample of the second block (frame 150) changed by one step.
    data[2 * 150] ^= 1;
    let b = block_hashes(&data);
    assert_eq!(a[0], b[0], "the first block did not change");
    assert_ne!(a[1], b[1], "one sample changed the second block's hash");
}

/// An engine on the small-room block with one voice of 0.5 s of noise sending fully to the reverb.
fn noise_into_the_reverb() -> Engine {
    let e = Engine::new();
    e.set_reverb(Some(blocks::fire_hangar()));
    let mut g = blocks::Lcg(11);
    let noise: Vec<u8> = (0..24_000)
        .flat_map(|_| ((g.next() * 8000.0) as i16).to_le_bytes())
        .collect();
    e.add_voice(1, mono16(48_000), noise.len());
    e.write(1, 0, &noise);
    e.set_params(
        1,
        VoiceParams {
            gains: (1.0, 1.0),
            rate: 48_000,
            looping: false,
            send: 1.0,
            elsewhere: None,
        },
    );
    e.play(1);
    e
}

// The flush comes from the x86 MXCSR guard in `render` (a no-op on other targets).
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[test]
fn the_reverb_state_flushes_to_zero_after_silence() {
    let e = noise_into_the_reverb();
    // 0.5 s of noise, then 20 s of silence, in 10 ms device blocks.
    let mut out = vec![0f32; 2 * 480];
    let mut subnormal = 0;
    for block in 0..2050 {
        e.render(&mut out);
        if block >= 1950 {
            subnormal += out.iter().filter(|x| x.is_subnormal()).count();
        }
    }
    assert_eq!(
        subnormal, 0,
        "subnormal output samples in the last second of silence"
    );
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn mxcsr() -> u32 {
    let mut c = 0u32;
    // SAFETY: stores the control register to a local.
    unsafe { std::arch::asm!("stmxcsr [{0}]", in(reg) &mut c, options(nostack)) };
    c
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
fn set_mxcsr(c: u32) {
    // SAFETY: loads a valid MXCSR value (the test's own values, reserved bits clear).
    unsafe { std::arch::asm!("ldmxcsr [{0}]", in(reg) &c, options(nostack, readonly)) };
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[test]
fn render_keeps_the_callers_mxcsr() {
    // The game thread renders in frame mode, and its MXCSR is policed (round to nearest, no FTZ,
    // no DAZ): whatever render sets for itself must be put back. The sticky flags (0-5) are free.
    const CONTROL: u32 = 0xFFC0;
    let saved = mxcsr();
    let e = noise_into_the_reverb();
    let mut out = vec![0f32; 2 * 480];
    for start in [0x1F80, 0x5F80] {
        set_mxcsr(start);
        for _ in 0..10 {
            e.render(&mut out);
        }
        let after = mxcsr();
        set_mxcsr(saved);
        assert_eq!(
            after & CONTROL,
            start & CONTROL,
            "MXCSR {start:#x} came back as {after:#x}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_reverb_reports_its_thread_cpu_time() {
    let e = noise_into_the_reverb();
    let mut out = vec![0f32; 2 * 480];
    for _ in 0..50 {
        e.render(&mut out);
    }
    let s = e.stats();
    assert!(s.reverb_cpu_ns > 0, "{s:?}");
    assert!(
        s.reverb_cpu_ns <= s.reverb_ns + 1_000_000,
        "CPU time within wall time: {s:?}"
    );
}

#[test]
fn only_a_playing_voice_takes_parameters_to_play_on_with() {
    // The audio thread can end a voice at any time, so the engine answers and sets in one step.
    let e = Engine::new();
    e.add_voice(1, mono16(48_000), 200);
    e.write(1, 0, &samples(16384, 100));
    e.set_params(1, unity(48_000, false));
    let quiet = |looping| VoiceParams { gains: (0.5, 0.5), ..unity(48_000, looping) };
    assert!(!e.set_params_if_playing(1, quiet(true)), "not started");
    e.play(1);
    assert!(e.set_params_if_playing(1, quiet(false)));
    assert_eq!(e.params(1), Some(quiet(false)));
    let mut out = vec![0f32; 2 * 150];
    e.render(&mut out);
    assert!(!e.set_params_if_playing(1, unity(48_000, true)), "it ended");
    assert_eq!(e.params(1), Some(quiet(false)), "left as it was");
    assert!(!e.playing(1), "and not started again");
}
