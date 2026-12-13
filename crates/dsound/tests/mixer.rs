//! The mixer: PCM voices into 48 kHz stereo f32.

use dsound::mixer::{Format, Voice, gain_db, mix_voice, pan_gains};

fn pcm16_mono(rate: u32, samples: &[i16]) -> (Format, Vec<u8>) {
    let f = Format {
        channels: 1,
        bits: 16,
        rate,
    };
    (f, samples.iter().flat_map(|s| s.to_le_bytes()).collect())
}

#[test]
fn a_constant_voice_mixes_at_unity_gain() {
    let (fmt, data) = pcm16_mono(48_000, &[16384; 100]);
    let mut v = Voice {
        fmt,
        pos: 0.0,
        looping: false,
        playing: true,
        gains: (1.0, 1.0),
        rate: 48_000,
    };
    let mut out = vec![0f32; 2 * 10];
    mix_voice(&mut out, &data, &mut v);
    assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-4), "{out:?}");
    assert_eq!(v.pos as u32, 10);
}

#[test]
fn volume_and_pan_follow_directsound_units() {
    assert!((gain_db(-600) - 0.501).abs() < 0.01, "-6 dB");
    assert_eq!(gain_db(-10000), 0.0, "silence");
    let (l, r) = pan_gains(10000);
    assert_eq!((l, r), (0.0, 1.0), "full right");
    let (l, r) = pan_gains(-600);
    assert!((l - 1.0).abs() < 1e-6 && (r - 0.501).abs() < 0.01);
}

#[test]
fn a_half_rate_voice_advances_half_a_sample_per_frame() {
    let (fmt, data) = pcm16_mono(24_000, &[0, 1000, 2000, 3000, 4000]);
    let mut v = Voice {
        fmt,
        pos: 0.0,
        looping: false,
        playing: true,
        gains: (1.0, 1.0),
        rate: 24_000,
    };
    let mut out = vec![0f32; 2 * 4];
    mix_voice(&mut out, &data, &mut v);
    assert!((v.pos - 2.0).abs() < 1e-9);
    assert!(
        out[2] > out[0] && out[4] > out[2],
        "interpolated ramp: {out:?}"
    );
}

#[test]
fn a_one_shot_voice_stops_at_its_end_and_a_looping_one_wraps() {
    let (fmt, data) = pcm16_mono(48_000, &[8192; 4]);
    let mut v = Voice {
        fmt,
        pos: 0.0,
        looping: false,
        playing: true,
        gains: (1.0, 1.0),
        rate: 48_000,
    };
    let mut out = vec![0f32; 2 * 8];
    mix_voice(&mut out, &data, &mut v);
    assert!(!v.playing);
    assert_eq!(out[2 * 6], 0.0, "silence after the end");
    let mut v = Voice {
        fmt,
        pos: 0.0,
        looping: true,
        playing: true,
        gains: (1.0, 1.0),
        rate: 48_000,
    };
    let mut out = vec![0f32; 2 * 8];
    mix_voice(&mut out, &data, &mut v);
    assert!(v.playing && out[2 * 6] > 0.0);
    assert_eq!(
        v.pos as u32, 0,
        "8 frames over a 4-sample loop end where they started"
    );
}

#[test]
fn eight_bit_stereo_is_unsigned_and_interleaved() {
    let fmt = Format {
        channels: 2,
        bits: 8,
        rate: 48_000,
    };
    let data = [255u8, 128, 255, 128];
    let mut v = Voice {
        fmt,
        pos: 0.0,
        looping: false,
        playing: true,
        gains: (1.0, 1.0),
        rate: 48_000,
    };
    let mut out = vec![0f32; 2 * 2];
    mix_voice(&mut out, &data, &mut v);
    assert!(out[0] > 0.98 && out[1].abs() < 0.01, "{out:?}");
}

#[test]
fn the_host_output_opens_or_reports_why_not() {
    use dsound::Sink;
    match dsound::CpalSink::open() {
        Ok(mut s) => {
            s.push(&[0.0; 960]);
            let _ = s.underruns();
        }
        Err(e) => assert!(!e.is_empty()),
    }
}

#[test]
fn the_output_queue_keeps_latency_bounded_after_a_hitch() {
    use std::collections::VecDeque;
    let ms = |q: &VecDeque<f32>| q.len() as f64 / 2.0 / 48.0;
    let mut q: VecDeque<f32> = VecDeque::new();
    // A 250 ms burst (a map load's catch-up): latency comes back down to the 50 ms target.
    dsound::sink::enqueue(&mut q, &vec![0.1; 2 * 12_000]);
    assert!(ms(&q) <= 50.5, "queued {:.0} ms after a hitch", ms(&q));
    // Steady 15 fps: 66 ms pushed and 66 ms played per frame, nothing dropped.
    for _ in 0..10 {
        let before = q.len();
        dsound::sink::enqueue(&mut q, &vec![0.1; 2 * 3_200]);
        assert_eq!(
            q.len(),
            before + 2 * 3_200,
            "no audio dropped at a steady 15 fps"
        );
        q.drain(..2 * 3_200);
    }
}

#[test]
fn the_latency_target_follows_slow_frames_and_decays_back() {
    use dsound::sink::{TARGET_FRAMES, next_target};
    // 60 fps: the 50 ms floor.
    let mut t = TARGET_FRAMES;
    for _ in 0..100 {
        t = next_target(t, 800);
    }
    assert_eq!(t, TARGET_FRAMES);
    // One 120 ms frame: room for 1.5x that at once.
    t = next_target(t, 5_760);
    assert_eq!(t, 8_640);
    // Back at 60 fps it shrinks slowly (no step back into gaps), down to the floor.
    let after = next_target(t, 800);
    assert!(after < t && after > t * 9 / 10, "{after}");
    for _ in 0..1_000 {
        t = next_target(t, 800);
    }
    assert_eq!(t, TARGET_FRAMES);
    // Capped at 400 ms (a map load is not a frame).
    assert_eq!(next_target(TARGET_FRAMES, 48_000), 19_200);
}

#[test]
fn a_larger_target_keeps_a_larger_queue() {
    use std::collections::VecDeque;
    let mut q: VecDeque<f32> = VecDeque::new();
    // 200 ms queued against a 150 ms target: within slack, nothing dropped.
    dsound::sink::enqueue_to(&mut q, &vec![0.1; 2 * 9_600], 7_200);
    assert_eq!(q.len(), 2 * 9_600);
    // 600 ms against it: back down to the target.
    dsound::sink::enqueue_to(&mut q, &vec![0.1; 2 * 19_200], 7_200);
    assert_eq!(q.len(), 2 * 7_200);
}

#[test]
fn the_limiter_keeps_loud_mixes_in_range_and_leaves_normal_levels_alone() {
    let mut out = vec![0.0, 0.25, -0.5, 0.85, -0.85, 1.0, -1.3, 2.79, -40.0];
    dsound::mixer::limit(&mut out);
    assert_eq!(
        &out[..5],
        &[0.0, 0.25, -0.5, 0.85, -0.85],
        "below the knee: untouched"
    );
    for &x in &out[5..] {
        assert!(x.abs() <= 1.0, "{x} stays within full scale");
    }
    assert!(out[5] > 0.85 && out[7] > out[5], "monotonic above the knee");
    assert!(out[6] < -0.85 && out[8] < out[6]);
}

#[test]
fn the_output_counts_gaps_only_after_audio_has_started() {
    use dsound::sink::Output;
    use std::collections::VecDeque;
    let mut o = Output::default();
    let mut q = VecDeque::new();
    let mut buf = [1.0f32; 8]; // 4 stereo frames per callback
    o.drain(&mut q, &mut buf);
    assert_eq!(buf, [0.0; 8], "silence before any audio");
    assert_eq!(
        (o.underrun_frames, o.dropouts),
        (0, 0),
        "boot is not an underrun"
    );
    q.extend([0.5; 4]);
    o.drain(&mut q, &mut buf);
    assert_eq!(&buf[..4], &[0.5, 0.5, 0.5, 0.5]);
    assert!(buf[4..].iter().all(|&x| x < 0.5), "then fading out");
    assert_eq!((o.underrun_frames, o.dropouts), (2, 1), "ran dry: one gap");
    o.drain(&mut q, &mut buf);
    assert_eq!(
        (o.underrun_frames, o.dropouts),
        (6, 1),
        "still the same gap"
    );
    q.extend([0.5; 8]);
    o.drain(&mut q, &mut buf);
    assert_eq!(o.dropouts, 1, "playing again");
    o.drain(&mut q, &mut buf);
    assert_eq!(o.dropouts, 2, "a second gap");
}

#[test]
fn the_recorder_writes_what_it_passes_on_as_a_wav() {
    use dsound::sink::{NullSink, Sink, WavRecorder};
    let path = std::env::temp_dir().join(format!("rs3-rec-{}.wav", std::process::id()));
    {
        let mut r = WavRecorder::new(Box::new(NullSink::default()), &path).unwrap();
        r.push(&[0.5, -0.5, 1.5, -2.0]); // two stereo frames; out-of-range samples clamp
    }
    let b = std::fs::read(&path).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..16], b"WAVEfmt ");
    assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 48_000);
    assert_eq!(
        u16::from_le_bytes(b[22..24].try_into().unwrap()),
        2,
        "stereo"
    );
    assert_eq!(&b[36..40], b"data");
    assert_eq!(
        u32::from_le_bytes(b[40..44].try_into().unwrap()),
        8,
        "4 samples of 16 bits"
    );
    let s = |i: usize| i16::from_le_bytes(b[44 + 2 * i..46 + 2 * i].try_into().unwrap());
    assert_eq!((s(0), s(1), s(2), s(3)), (16383, -16383, 32767, -32767));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn gaps_fade_out_and_back_in_instead_of_clicking() {
    use dsound::sink::Output;
    use std::collections::VecDeque;
    let mut o = Output::default();
    let mut q: VecDeque<f32> = VecDeque::from(vec![1.0; 2 * 8]);
    let mut out = vec![0.0f32; 2 * 200];
    o.drain(&mut q, &mut out);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    assert!(left[..8].iter().all(|&x| x == 1.0), "audio as queued");
    let steps = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(steps < 0.05, "no step larger than a smooth fade: {steps}");
    assert_eq!(*left.last().unwrap(), 0.0, "silent once faded");
    // Audio returns: it fades in from silence rather than jumping to full level.
    q.extend(vec![1.0; 2 * 200]);
    o.drain(&mut q, &mut out);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    assert!(left[0] < 0.05, "starts near silence: {}", left[0]);
    assert!(left.windows(2).all(|w| w[1] >= w[0]), "rises");
    assert_eq!(left[199], 1.0, "full level after the fade");
}
