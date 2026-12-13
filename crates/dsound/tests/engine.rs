//! The mixing engine on its own: shared between the guest API (the game's frame thread) and
//! the audio device's callback thread.

use dsound::engine::{Engine, VoiceParams};
use dsound::mixer::Format;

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
