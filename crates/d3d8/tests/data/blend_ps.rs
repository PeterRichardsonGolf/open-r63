// A synthetic ps.1.4 shader for the translator's unit test and the render test; each includes
// this file. It is written here from the public Direct3D 8 token format and stands for no
// shipped shader. Two layers and one constant tint are weighted by a map, then lit by the
// vertex colour and doubled:
//
//   ps.1.4
//   def    c0, 0.25, 0.5, 1.0, 1.0
//   texld  r2, t2                  ; the weights
//   texld  r0, t0                  ; layer A
//   texld  r1, t1                  ; layer B
//   mul    r3, r1, r2.b
//   mad    r3, r0, r2.g, r3
//   mad    r3, c0, r2.r, r3
//   mul_x2 r0, v0, r3

/// The constant tint `c0`.
const TINT: [f32; 4] = [0.25, 0.5, 1.0, 1.0];

/// A destination token: temporary `rN`, all four channels, times `1 << shift`.
const fn dst(n: u32, shift: u32) -> u32 {
    1 << 31 | shift << 24 | 0xF << 16 | n
}

/// A source token: register `n` of type `ty` (0 temporary, 1 vertex colour, 2 constant,
/// 3 texture coordinate) with no modifier and a swizzle byte.
const fn src(ty: u32, n: u32, swizzle: u32) -> u32 {
    1 << 31 | ty << 28 | swizzle << 16 | n
}

/// The swizzle that keeps x, y, z, w in place.
const XYZW: u32 = 0b11_10_01_00;

/// The swizzle that repeats channel `c` four times.
const fn all(c: u32) -> u32 {
    c * 0b01_01_01_01
}

const DEF: u32 = 81;
const TEXLD: u32 = 66;
const MUL: u32 = 5;
const MAD: u32 = 4;

const BLEND_PS: [u32; 35] = {
    let [x, y, z, w] = TINT;
    [
        0xFFFF_0104, // ps.1.4
        DEF, dst(0, 0) | 2 << 28, x.to_bits(), y.to_bits(), z.to_bits(), w.to_bits(),
        TEXLD, dst(2, 0), src(3, 2, XYZW),
        TEXLD, dst(0, 0), src(3, 0, XYZW),
        TEXLD, dst(1, 0), src(3, 1, XYZW),
        MUL, dst(3, 0), src(0, 1, XYZW), src(0, 2, all(2)),
        MAD, dst(3, 0), src(0, 0, XYZW), src(0, 2, all(1)), src(0, 3, XYZW),
        MAD, dst(3, 0), src(2, 0, XYZW), src(0, 2, all(0)), src(0, 3, XYZW),
        MUL, dst(0, 1), src(1, 0, XYZW), src(0, 3, XYZW),
        0x0000_FFFF, // end
    ]
};
