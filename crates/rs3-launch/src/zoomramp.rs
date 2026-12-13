//! The zoom ramp (`zoom_ramp`, `zoom_rate` in `settings.toml`): EnhancedRS3's ZoomRamp
//! (`zoom_ramp.cpp`, MIT, Joshhhuaaa), ported. See `docs/re/mouse-zoom-shadow-ers3.md` section 2.
//!
//! 1.60 `PlayerController.AdjustView` moves `FovAngle` toward `DesiredFOV` by at least 7 degrees a
//! frame (`FMax(7, 0.9 * DeltaTime * delta)`, zoom out `FMin(-7, ...)`), so at a high frame rate a
//! zoom is over in a few milliseconds. Each ramp is one run of script tokens; the rewrite keeps the
//! length and swaps two natives and one constant, so the step becomes
//! `min(7, rate * DeltaTime, delta)` (zoom out: the same, negated): `rate` degrees a second above
//! 30 fps at 210, the stock step at or below. The final 10-degree snap stays.
//!
//! The function is found through the guest's own reflection data (a live `PlayerController`'s
//! class, its `AdjustView`), and its `Script` is changed in guest memory only when both runs are
//! exactly 1.60's, once each.

use x86_jit::{ExecError, Machine};

use crate::devenv::guest_reflect::{Prop, Reflect};

/// Script tokens: the float constant (`EX_FloatConst`, then four bytes) and the natives by their
/// 1.60 numbers: `FMin` 244, `FMax` 245, `float * float` 171.
pub const EX_FLOAT_CONST: u8 = 0x1e;
pub const NATIVE_FMIN: u8 = 244;
pub const NATIVE_FMAX: u8 = 245;
pub const NATIVE_MUL_FF: u8 = 171;
/// A ramp run's length: native, constant (5), two multiplies, constant (5).
const RUN: usize = 13;
/// `UStruct::Script` (`TArray<BYTE>`: data, count) in the 1.60 `Core.dll` layout.
const STRUCT_SCRIPT: u32 = 0x4c;
/// The most bytes a sane `AdjustView` has (1.60's is a few hundred).
const MAX_SCRIPT: u32 = 4096;

/// Why the function was left as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Not exactly one stock zoom-in and one stock zoom-out ramp.
    NotStock,
    /// Already rewritten (both runs in their patched form).
    AlreadyPatched,
}

/// The shape of a run at the start of `w`: `(first native, first constant, last constant, second
/// native)`, when it is a native, a float constant, a native, a multiply and a float constant.
fn shape(w: &[u8]) -> Option<(u8, f32, f32, u8)> {
    let f = |at: usize| f32::from_le_bytes([w[at], w[at + 1], w[at + 2], w[at + 3]]);
    (w.len() >= RUN && w[1] == EX_FLOAT_CONST && w[7] == NATIVE_MUL_FF && w[8] == EX_FLOAT_CONST)
        .then(|| (w[0], f(2), f(9), w[6]))
}

/// Rewrites `AdjustView`'s two ramps in `code` to step at most `rate` degrees a second (see the
/// module notes). Nothing is written unless both stock runs are there exactly once.
pub fn patch_ramps(code: &mut [u8], rate: f32) -> Result<(), Skip> {
    let (mut stock_in, mut stock_out, mut done_in, mut done_out) = (vec![], vec![], 0, 0);
    for i in 0..code.len().saturating_sub(RUN - 1) {
        match shape(&code[i..]) {
            Some((NATIVE_FMAX, c, k, NATIVE_MUL_FF)) if c == 7.0 && k == 0.9 => stock_in.push(i),
            Some((NATIVE_FMIN, c, k, NATIVE_MUL_FF)) if c == -7.0 && k == 0.9 => stock_out.push(i),
            Some((NATIVE_FMIN, c, k, NATIVE_FMIN)) if c == 7.0 && k > 0.0 => done_in += 1,
            Some((NATIVE_FMAX, c, k, NATIVE_FMAX)) if c == -7.0 && k < 0.0 => done_out += 1,
            _ => {}
        }
    }
    match (stock_in.as_slice(), stock_out.as_slice()) {
        (&[i], &[o]) => {
            for (at, native, k) in [(i, NATIVE_FMIN, rate), (o, NATIVE_FMAX, -rate)] {
                code[at] = native;
                code[at + 6] = native;
                code[at + 9..at + 13].copy_from_slice(&k.to_le_bytes());
            }
            Ok(())
        }
        ([], []) if done_in == 1 && done_out == 1 => Err(Skip::AlreadyPatched),
        _ => Err(Skip::NotStock),
    }
}

/// What the ramp did, for `live.json` and the F10 panel.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    /// `"patched"`, `"skipped"` (not 1.60's), or `"off"` / not yet.
    pub state: &'static str,
    pub rate: f32,
    /// The local controller's `FovAngle` and `DesiredFOV` this frame (0 without one).
    pub fov_angle: f32,
    pub desired_fov: f32,
}

/// The ramp's state (a machine extension).
struct Ramp {
    stats: Stats,
    reflect: Option<Reflect>,
    /// The cached controller and its `FovAngle`, `DesiredFOV` properties.
    pc: Option<(u32, u32, Prop, Prop)>,
    /// Frames until the next controller search.
    rescan: u32,
}

/// Starts the ramp's bookkeeping: `rate` degrees a second, `on` false is the stock ramp (the
/// telemetry still reads the FOV).
pub fn install(m: &mut Machine, on: bool, rate: f32) {
    m.set_ext(Ramp {
        stats: Stats { state: if on { "pending" } else { "off" }, rate, ..Stats::default() },
        reflect: None,
        pc: None,
        rescan: 0,
    });
}

/// Once a frame: finds the local `PlayerController` (rescanned at most every 60 frames when it
/// is gone), rewrites `AdjustView` the first time one exists, and reads the FOV.
pub fn frame(m: &mut Machine) -> Result<(), ExecError> {
    let Some(mut ramp) = m.ext_mut::<Ramp>().map(|r| Ramp {
        stats: r.stats,
        reflect: r.reflect.take(),
        pc: r.pc,
        rescan: r.rescan,
    }) else {
        return Ok(());
    };
    let res = frame_with(m, &mut ramp);
    if let Some(r) = m.ext_mut::<Ramp>() {
        *r = ramp;
    }
    res
}

fn frame_with(m: &mut Machine, ramp: &mut Ramp) -> Result<(), ExecError> {
    if ramp.reflect.is_none() {
        ramp.reflect = Reflect::new(m);
    }
    let Some(r) = ramp.reflect.as_ref() else { return Ok(()) };
    let live = ramp.pc.is_some_and(|(pc, class, _, _)| r.is_live(m, pc, class));
    if !live {
        ramp.pc = None;
        ramp.stats.fov_angle = 0.0;
        ramp.stats.desired_fov = 0.0;
        if ramp.rescan > 0 {
            ramp.rescan -= 1;
            return Ok(());
        }
        ramp.rescan = 60;
        let Some(&(pc, class)) = r.objects_of_class(m, "PlayerController").first() else { return Ok(()) };
        let (Some(fov), Some(desired)) = (r.find_property(m, class, "FovAngle"), r.find_property(m, class, "DesiredFOV"))
        else {
            return Ok(());
        };
        ramp.pc = Some((pc, class, fov, desired));
        if ramp.stats.state == "pending" {
            ramp.stats.state = match r.find_function(m, class, "AdjustView") {
                Some(f) => match patch_function(m, f, ramp.stats.rate)? {
                    Ok(()) | Err(Skip::AlreadyPatched) => "patched",
                    Err(Skip::NotStock) => "skipped",
                },
                None => "skipped",
            };
            match ramp.stats.state {
                "patched" => eprintln!("[zoom] AdjustView's ramp held to {} degrees a second", ramp.stats.rate),
                _ => eprintln!("[zoom] AdjustView is not 1.60's: the stock zoom ramp stays"),
            }
        }
    }
    if let Some((pc, _, fov, desired)) = &ramp.pc {
        ramp.stats.fov_angle = r.read_f32(m, *pc, fov).unwrap_or(0.0);
        ramp.stats.desired_fov = r.read_f32(m, *pc, desired).unwrap_or(0.0);
    }
    Ok(())
}

/// Reads the `UFunction` `f`'s script, rewrites it with [`patch_ramps`], and writes it back.
fn patch_function(m: &mut Machine, f: u32, rate: f32) -> Result<Result<(), Skip>, ExecError> {
    let data = m.mem().read_u32(f + STRUCT_SCRIPT)?;
    let num = m.mem().read_u32(f + STRUCT_SCRIPT + 4)?;
    if data == 0 || num == 0 || num > MAX_SCRIPT {
        return Ok(Err(Skip::NotStock));
    }
    let mut code = vec![0u8; num as usize];
    m.mem().read_bytes(data, &mut code)?;
    let res = patch_ramps(&mut code, rate);
    if res.is_ok() {
        m.mem_mut().write_bytes(data, &code)?;
    }
    Ok(res)
}

/// What the ramp did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Ramp>().map(|r| r.stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ramp run as tokens: `native`, a float constant `c`, two multiplies, a float constant `k`.
    fn run(native: u8, c: f32, k: f32) -> Vec<u8> {
        let mut v = vec![native, EX_FLOAT_CONST];
        v.extend(c.to_le_bytes());
        v.extend([NATIVE_MUL_FF, NATIVE_MUL_FF, EX_FLOAT_CONST]);
        v.extend(k.to_le_bytes());
        v
    }

    fn stock() -> Vec<u8> {
        // Some leading and trailing tokens of no interest, then the two ramps.
        let mut code = vec![0x07, 0x9f, 0x00, 0x0f];
        code.extend(run(NATIVE_FMAX, 7.0, 0.9));
        code.extend([0x01, 0x02, 0x0f]);
        code.extend(run(NATIVE_FMIN, -7.0, 0.9));
        code.extend([0x04, 0x0b]);
        code
    }

    #[test]
    fn both_ramps_are_rewritten() {
        let mut code = stock();
        assert_eq!(patch_ramps(&mut code, 210.0), Ok(()));
        let mut want = vec![0x07, 0x9f, 0x00, 0x0f];
        // Zoom in: FMin(7, FMin(210 * dt, delta)).
        let mut zin = run(NATIVE_FMIN, 7.0, 210.0);
        zin[6] = NATIVE_FMIN;
        want.extend(zin);
        want.extend([0x01, 0x02, 0x0f]);
        // Zoom out: FMax(-7, FMax(-210 * dt, delta)).
        let mut zout = run(NATIVE_FMAX, -7.0, -210.0);
        zout[6] = NATIVE_FMAX;
        want.extend(zout);
        want.extend([0x04, 0x0b]);
        assert_eq!(code, want);
    }

    #[test]
    fn a_missing_or_doubled_run_writes_nothing() {
        let only_in: Vec<u8> = run(NATIVE_FMAX, 7.0, 0.9);
        let mut code = only_in.clone();
        assert_eq!(patch_ramps(&mut code, 210.0), Err(Skip::NotStock));
        assert_eq!(code, only_in);
        let mut doubled = stock();
        doubled.extend(run(NATIVE_FMAX, 7.0, 0.9));
        let before = doubled.clone();
        assert_eq!(patch_ramps(&mut doubled, 210.0), Err(Skip::NotStock));
        assert_eq!(doubled, before);
        // A different constant is not 1.60's ramp.
        let mut other = vec![];
        other.extend(run(NATIVE_FMAX, 6.0, 0.9));
        other.extend(run(NATIVE_FMIN, -7.0, 0.9));
        let before = other.clone();
        assert_eq!(patch_ramps(&mut other, 210.0), Err(Skip::NotStock));
        assert_eq!(other, before);
    }

    #[test]
    fn a_patched_function_is_recognised_and_left_alone() {
        let mut code = stock();
        patch_ramps(&mut code, 210.0).unwrap();
        let once = code.clone();
        assert_eq!(patch_ramps(&mut code, 210.0), Err(Skip::AlreadyPatched));
        assert_eq!(code, once);
    }
}
