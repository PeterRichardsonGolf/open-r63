//! The translator's x87 arithmetic on the host (`x86-jit`'s `x87.rs`). It keeps x87 values as
//! f64. Under 24-bit precision an inline operation runs only when both operands are exact in
//! f32 and rounds its result to f32; otherwise the exact helper rounds it correctly to f32,
//! which for +, - and x of f32 operands is the same value as f32 arithmetic (double rounding
//! through 53 bits is harmless for them). Under 53- or 64-bit precision it is plain f64.
//! `fst m32` rounds to nearest. Directed rounding is left to the original code.

/// The translator's x87 arithmetic at one precision.
pub(super) trait Prec {
    type V: Copy;
    fn v(x: f32) -> Self::V;
    fn add(a: Self::V, b: Self::V) -> Self::V;
    fn sub(a: Self::V, b: Self::V) -> Self::V;
    fn mul(a: Self::V, b: Self::V) -> Self::V;
    /// `fchs`
    fn neg(a: Self::V) -> Self::V;
    /// `fabs`
    fn abs(a: Self::V) -> Self::V;
    /// `fst m32` (round to nearest).
    fn f32(a: Self::V) -> f32;
    fn f64(a: Self::V) -> f64;
    /// `fild m32` of `i`, then `fmul m32` by `k`.
    fn weight(i: u32, k: f32) -> Self::V;
}

/// 24-bit precision: each result rounded to f32.
pub(super) struct P24;
/// 53- or 64-bit precision: plain f64.
pub(super) struct P53;

impl Prec for P24 {
    type V = f32;
    #[inline(always)]
    fn v(x: f32) -> f32 {
        x
    }
    #[inline(always)]
    fn add(a: f32, b: f32) -> f32 {
        a + b
    }
    #[inline(always)]
    fn sub(a: f32, b: f32) -> f32 {
        // A NaN result leaves the inline path for the exact helper, which subtracts as the
        // hardware does: a NaN subtrahend comes out unchanged, as here.
        a - b
    }
    #[inline(always)]
    fn mul(a: f32, b: f32) -> f32 {
        a * b
    }
    #[inline(always)]
    fn neg(a: f32) -> f32 {
        -a
    }
    #[inline(always)]
    fn abs(a: f32) -> f32 {
        a.abs()
    }
    #[inline(always)]
    fn f32(a: f32) -> f32 {
        a
    }
    #[inline(always)]
    fn f64(a: f32) -> f64 {
        f64::from(a)
    }
    #[inline(always)]
    fn weight(i: u32, k: f32) -> f32 {
        // The integer is up to 28 bits, so the f64 product is exact and rounds once.
        (f64::from(i) * f64::from(k)) as f32
    }
}

impl Prec for P53 {
    type V = f64;
    #[inline(always)]
    fn v(x: f32) -> f64 {
        f64::from(x)
    }
    #[inline(always)]
    fn add(a: f64, b: f64) -> f64 {
        a + b
    }
    #[inline(always)]
    fn sub(a: f64, b: f64) -> f64 {
        a - b
    }
    #[inline(always)]
    fn mul(a: f64, b: f64) -> f64 {
        a * b
    }
    #[inline(always)]
    fn neg(a: f64) -> f64 {
        -a
    }
    #[inline(always)]
    fn abs(a: f64) -> f64 {
        a.abs()
    }
    #[inline(always)]
    fn f32(a: f64) -> f32 {
        a as f32
    }
    #[inline(always)]
    fn f64(a: f64) -> f64 {
        a
    }
    #[inline(always)]
    fn weight(i: u32, k: f32) -> f64 {
        f64::from(i) * f64::from(k)
    }
}
