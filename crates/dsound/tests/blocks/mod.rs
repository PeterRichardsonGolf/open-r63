//! EAX 3 listener blocks from real zones, shared by the reverb and engine tests. The values are
//! the zones' reverb parameters (EAX 3 `ALLPARAMETERS` order), written out as numbers.
#![allow(dead_code)]

use dsound::eax::Listener3;

fn f(v: f32) -> u32 {
    v.to_bits()
}

fn i(v: i32) -> u32 {
    v as u32
}

/// Oil Refinery's small-room block (`FX_AirportFireHangar`): 1.8 m, diffusion 1, Room -1000,
/// RoomHF -3600, decay 1.49 s, Reverb +441. The block that rang in play (2026-12-11).
pub fn fire_hangar() -> Listener3 {
    Listener3::from_words(&fire_hangar_words())
}

/// [`fire_hangar`] as the game's 28 dwords.
pub fn fire_hangar_words() -> [u32; 28] {
    [
        26,
        f(1.8),
        f(1.0),
        i(-1000),
        i(-3600),
        0,
        f(1.49),
        f(0.59),
        f(1.0),
        i(-1219),
        f(0.007),
        0,
        0,
        0,
        i(441),
        f(0.011),
        0,
        0,
        0,
        f(0.25),
        f(0.0),
        f(0.25),
        f(0.0),
        f(-5.0),
        f(5000.0),
        f(250.0),
        f(0.0),
        0x3f,
    ]
}

/// Oil Refinery's rail-track exterior block (`FX_Meat_Exterior`): 42.5 m, diffusion 0.21,
/// decay 1.792 s, Reverb -1926.
pub fn meat_exterior() -> Listener3 {
    Listener3::from_words(&[
        26,
        f(42.5),
        f(0.21),
        i(-1000),
        i(-1000),
        0,
        f(1.792),
        f(0.5),
        f(1.0),
        i(-2466),
        f(0.179),
        0,
        0,
        0,
        i(-1926),
        f(0.1),
        0,
        0,
        0,
        f(0.25),
        f(1.0),
        f(0.25),
        f(0.0),
        f(-5.0),
        f(5000.0),
        f(250.0),
        f(0.0),
        0x3f,
    ])
}

/// A deterministic generator in -1..1 (a 64-bit LCG's top bits).
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}
