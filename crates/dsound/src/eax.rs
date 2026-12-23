//! EAX 3.0 as 1.60's sound DLL uses it (`docs/re/eax-sound-dll.md`): the listener's whole reverb
//! block (`ALLPARAMETERS`, 28 dwords) and each buffer's `Room` send. Decoded from the guest's
//! words and clamped to the EAX 3 ranges.

/// The first dwords of the EAX 3 listener and buffer property-set GUIDs.
pub const LISTENER3: u32 = 0xA8FA_6882;
pub const BUFFER3: u32 = 0xA8FA_6881;
/// `DSPROPERTY_EAXLISTENER_ALLPARAMETERS` and `DSPROPERTY_EAXBUFFER_ROOM` (EAX 3; the high bit
/// is the deferred flag).
pub const LISTENER_ALL: u32 = 1;
pub const BUFFER_ROOM: u32 = 7;

/// The EAX 3 listener block (`EAXLISTENERPROPERTIES`), clamped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener3 {
    pub environment: u32,
    pub environment_size: f32,
    pub environment_diffusion: f32,
    pub room: i32,
    pub room_hf: i32,
    pub room_lf: i32,
    pub decay_time: f32,
    pub decay_hf_ratio: f32,
    pub decay_lf_ratio: f32,
    pub reflections: i32,
    pub reflections_delay: f32,
    pub reflections_pan: [f32; 3],
    pub reverb: i32,
    pub reverb_delay: f32,
    pub reverb_pan: [f32; 3],
    pub echo_time: f32,
    pub echo_depth: f32,
    pub modulation_time: f32,
    pub modulation_depth: f32,
    pub air_absorption_hf: f32,
    pub hf_reference: f32,
    pub lf_reference: f32,
    pub room_rolloff: f32,
    pub flags: u32,
}

/// `v` within `lo..=hi`; not a number reads as `lo`.
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() { lo } else { v.clamp(lo, hi) }
}

impl Listener3 {
    /// The block from the guest's 28 dwords, each field clamped to its EAX 3 range.
    pub fn from_words(w: &[u32; 28]) -> Self {
        let f = |i: usize| f32::from_bits(w[i]);
        let l = |i: usize| w[i] as i32;
        Self {
            environment: w[0],
            environment_size: f(1),
            environment_diffusion: f(2),
            room: l(3),
            room_hf: l(4),
            room_lf: l(5),
            decay_time: f(6),
            decay_hf_ratio: f(7),
            decay_lf_ratio: f(8),
            reflections: l(9),
            reflections_delay: f(10),
            reflections_pan: [f(11), f(12), f(13)],
            reverb: l(14),
            reverb_delay: f(15),
            reverb_pan: [f(16), f(17), f(18)],
            echo_time: f(19),
            echo_depth: f(20),
            modulation_time: f(21),
            modulation_depth: f(22),
            air_absorption_hf: f(23),
            hf_reference: f(24),
            lf_reference: f(25),
            room_rolloff: f(26),
            flags: w[27],
        }
        .limited()
    }

    /// The block with each field clamped to its EAX 3 range.
    pub fn limited(self) -> Self {
        let pan = |p: [f32; 3]| p.map(|x| clampf(x, -1.0, 1.0));
        Self {
            environment: self.environment,
            environment_size: clampf(self.environment_size, 1.0, 100.0),
            environment_diffusion: clampf(self.environment_diffusion, 0.0, 1.0),
            room: self.room.clamp(-10_000, 0),
            room_hf: self.room_hf.clamp(-10_000, 0),
            room_lf: self.room_lf.clamp(-10_000, 0),
            decay_time: clampf(self.decay_time, 0.1, 20.0),
            decay_hf_ratio: clampf(self.decay_hf_ratio, 0.1, 2.0),
            decay_lf_ratio: clampf(self.decay_lf_ratio, 0.1, 2.0),
            reflections: self.reflections.clamp(-10_000, 1000),
            reflections_delay: clampf(self.reflections_delay, 0.0, 0.3),
            reflections_pan: pan(self.reflections_pan),
            reverb: self.reverb.clamp(-10_000, 2000),
            reverb_delay: clampf(self.reverb_delay, 0.0, 0.1),
            reverb_pan: pan(self.reverb_pan),
            echo_time: clampf(self.echo_time, 0.075, 0.25),
            echo_depth: clampf(self.echo_depth, 0.0, 1.0),
            modulation_time: clampf(self.modulation_time, 0.04, 4.0),
            modulation_depth: clampf(self.modulation_depth, 0.0, 1.0),
            air_absorption_hf: clampf(self.air_absorption_hf, -100.0, 0.0),
            hf_reference: clampf(self.hf_reference, 1000.0, 20_000.0),
            lf_reference: clampf(self.lf_reference, 20.0, 1000.0),
            room_rolloff: clampf(self.room_rolloff, 0.0, 10.0),
            flags: self.flags,
        }
    }
}

/// A level in millibels as a linear gain (0 at -10000, the EAX "off").
pub fn mb_to_gain(mb: i32) -> f32 {
    if mb <= -10_000 { 0.0 } else { 10f32.powf(mb as f32 / 2000.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: f32) -> u32 {
        v.to_bits()
    }

    /// EAX 3's "generic" environment, as the game would send it.
    fn generic() -> [u32; 28] {
        [
            0, f(7.5), f(1.0), (-1000i32) as u32, (-100i32) as u32, 0, f(1.49), f(0.83), f(1.0),
            (-2602i32) as u32, f(0.007), f(0.0), f(0.0), f(0.0), 200, f(0.011), f(0.0), f(0.0), f(0.0),
            f(0.25), f(0.0), f(0.25), f(0.0), f(-5.0), f(5000.0), f(250.0), f(0.0), 0x3f,
        ]
    }

    #[test]
    fn a_listener_block_decodes() {
        let l = Listener3::from_words(&generic());
        assert_eq!((l.environment, l.room, l.room_hf, l.room_lf), (0, -1000, -100, 0));
        assert_eq!((l.decay_time, l.decay_hf_ratio, l.decay_lf_ratio), (1.49, 0.83, 1.0));
        assert_eq!((l.reflections, l.reflections_delay), (-2602, 0.007));
        assert_eq!((l.reverb, l.reverb_delay), (200, 0.011));
        assert_eq!((l.hf_reference, l.lf_reference, l.air_absorption_hf), (5000.0, 250.0, -5.0));
        assert_eq!((l.environment_size, l.flags), (7.5, 0x3f));
    }

    #[test]
    fn out_of_range_fields_clamp() {
        let mut w = generic();
        w[3] = 500; // room above 0
        w[6] = f(99.0); // decay above 20 s
        w[7] = f(0.0); // HF ratio below 0.1
        w[10] = f(f32::NAN); // reflections delay
        w[24] = f(100.0); // HF reference below 1000
        let l = Listener3::from_words(&w);
        assert_eq!(l.room, 0);
        assert_eq!(l.decay_time, 20.0);
        assert_eq!(l.decay_hf_ratio, 0.1);
        assert_eq!(l.reflections_delay, 0.0, "not a number reads as the least");
        assert_eq!(l.hf_reference, 1000.0);
    }

    #[test]
    fn millibels_to_gain() {
        assert_eq!(mb_to_gain(0), 1.0);
        assert!((mb_to_gain(-2000) - 0.1).abs() < 1e-6);
        assert_eq!(mb_to_gain(-10000), 0.0);
        assert!((mb_to_gain(600) - 10f32.powf(0.3)).abs() < 1e-5);
    }
}
