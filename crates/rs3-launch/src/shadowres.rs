//! Pawn shadow resolution (`shadow_resolution`, `shadow_detail` in `settings.toml`):
//! EnhancedRS3's ShadowResolution (`shadow_resolution.cpp`, MIT, Joshhhuaaa), ported. See
//! `docs/re/shadow-resolution-msaa-ers3.md`.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity::{self, shape};

/// Engine.dll (build 412): `UShadowBitmapMaterial::UShadowBitmapMaterial()` (exported; class
/// defaults are copied in before it runs, so values written after it stick), and the stock
/// blur's end in `UShadowBitmapMaterial::Get` (RVA 0x12e6e0): the call of the blur's `Flush`,
/// then at `BLUR_DONE` the blur's address again and the step of the exception state.
const CONSTRUCTOR: &str = "??0UShadowBitmapMaterial@@QAE@XZ";
const BLUR_FLUSH: u32 = 0x12_ef03;
const BLUR_DONE: u32 = 0x12_ef0e;
/// `UBitmapMaterial`: `UBits`, `VBits` (bytes), `USize`, `VSize`, `UClamp`, `VClamp` (ints).
const U_BITS: u32 = 0x5b;
const SIZES: u32 = 0x60;

/// The extra blur for a `size` shadow (EnhancedRS3's numbers): `(pairs, falloff)`, `None` when
/// the stock blur is already as soft (128). Softness on the ground stays stock up to 256 with
/// `detail` and shrinks to a quarter by 2048; without it the stock softness at any size.
pub fn blur_params(size: u32, detail: bool) -> Option<(u32, f32)> {
    const STOCK_VARIANCE: f32 = 1.25;
    let softness = if detail { (256.0 / size as f32).powf(2.0 / 3.0).min(1.0) } else { 1.0 };
    let scale = size as f32 / 128.0 * softness;
    let variance = STOCK_VARIANCE * (scale * scale - 1.0);
    if variance <= 0.0 {
        return None;
    }
    let pairs = ((1.5 * variance.sqrt()).ceil() as u32).min(255);
    Some((pairs, -std::f32::consts::LOG2_E / (2.0 * variance)))
}

/// log2 of a power-of-two size.
pub fn bits(size: u32) -> u8 {
    size.trailing_zeros() as u8
}

/// What the hooks did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub size: u32,
    pub pairs: u32,
    /// Shadow materials sized.
    pub materials: u64,
    /// Extra blurs recorded.
    pub blurs: u64,
}

struct Hook {
    constructor: u32,
    falloff: f32,
    stats: Stats,
}

/// Whether Engine.dll at `engine` is build 412's with the blur's end as described.
fn sites_are_412(m: &Machine, engine: u32) -> bool {
    use iced_x86::Mnemonic::{Call, Lea, Mov};
    use iced_x86::Register::{EBP, ECX};
    let lea = |i: &iced_x86::Instruction| i.mnemonic() == Lea && i.op0_register() == ECX && shape::mem(i, EBP, -0xf68);
    identity::image_is_412(m, engine, "Engine.dll")
        && identity::instructions(m, engine + BLUR_FLUSH, 4).is_some_and(|i| {
            lea(&i[0])
                && i[1].mnemonic() == Call
                && i[2].ip32() == engine + BLUR_DONE
                && lea(&i[2])
                && i[3].mnemonic() == Mov
                && shape::mem(&i[3], EBP, -4)
                && i[3].immediate8() == 2
        })
}

/// Sizes pawn shadows at `size` and adds the extra blur after the stock one. False, with
/// nothing changed, at 128, or unless Engine.dll at `engine` is build 412's.
pub fn install(m: &mut Machine, engine: u32, size: u32, detail: bool) -> Result<bool, ExecError> {
    if size <= 128 || !size.is_power_of_two() || !sites_are_412(m, engine) {
        return Ok(false);
    }
    let Some(ctor) = m.get_proc_address(engine, CONSTRUCTOR) else { return Ok(false) };
    let (pairs, falloff) = blur_params(size, detail).unwrap_or((0, 0.0));
    let d = crate::hle::detour::entry(m, ctor, "ShadowResolutionSize", constructed)?;
    m.set_ext(Hook { constructor: d.original, falloff, stats: Stats { size, pairs, ..Stats::default() } });
    crate::hle::detour::mid(m, engine + BLUR_DONE, "ShadowResolutionBlur", blurred)?;
    Ok(true)
}

/// The constructor (thiscall, no arguments): run it, then write the six size fields.
fn constructed(m: &mut Machine) -> Result<HostRet, ExecError> {
    let this = m.cpu().gpr[1];
    let (original, size) = {
        let h = m.ext::<Hook>().expect("installed with the detour");
        (h.constructor, h.stats.size)
    };
    let obj = m.call_this(original, this, &[])?;
    let b = bits(size);
    m.mem_mut().write_bytes(obj + U_BITS, &[b, b])?;
    for k in 0..4 {
        m.mem_mut().write_u32(obj + SIZES + 4 * k, size)?;
    }
    m.ext_mut::<Hook>().expect("installed").stats.materials += 1;
    m.cpu_mut().gpr[0] = obj;
    Ok(HostRet::Ret)
}

/// After the stock blur: the extra Gaussian and the white border on the bound shadow target.
fn blurred(m: &mut Machine) -> Result<HostRet, ExecError> {
    let Some((pairs, falloff)) = m.ext::<Hook>().map(|h| (h.stats.pairs, h.falloff)) else {
        return Ok(HostRet::Ret);
    };
    if d3d8::blur_bound_target(m, pairs, falloff) {
        m.ext_mut::<Hook>().expect("checked").stats.blurs += 1;
    }
    Ok(HostRet::Ret)
}

/// What the hooks did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_params_match_enhancedrs3() {
        assert_eq!(blur_params(128, true), None, "stock: no extra blur");
        assert!(blur_params(256, true).is_some(), "256 is softened back to stock");
        // 512 with detail: softness (1/2)^(2/3) = 0.63, scale 2.52, variance 6.69, sigma 2.59.
        let (pairs, falloff) = blur_params(512, true).unwrap();
        assert_eq!(pairs, 4);
        assert!((falloff - -std::f32::consts::LOG2_E / (2.0 * 6.687)).abs() < 1e-3, "{falloff}");
        // 1024 without detail: scale 8, variance 78.75, sigma 8.87.
        let (pairs, falloff) = blur_params(1024, false).unwrap();
        assert_eq!(pairs, 14);
        assert!((falloff - -std::f32::consts::LOG2_E / (2.0 * 78.75)).abs() < 1e-5, "{falloff}");
    }

    #[test]
    fn bits_for_a_size() {
        assert_eq!(bits(128), 7);
        assert_eq!(bits(1024), 10);
    }
}
