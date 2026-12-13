//! The player's own shadow (`own_shadow` in `settings.toml`): EnhancedRS3's OwnShadow
//! (`own_shadow.cpp`, MIT, Joshhhuaaa), ported. See `docs/re/mouse-zoom-shadow-ers3.md` section 4.
//!
//! Build 412 Engine.dll's level render updates the shadows of the pawns queued in the level's
//! shadow list (+0x101c0) after its pause check, then empties the list every frame. A pawn is
//! queued when its skeletal mesh renders; the player's own pawn is never drawn in the first-person
//! view. A mid detour after the pause check (RVA 0x11a7fb, EBX the scene node, ESI the level)
//! watches whether the local pawn is queued (always, for telemetry) and, with the fix on, queues
//! it and gives its projector the light the renderer would.

use x86_jit::{ExecError, HostRet, Machine};

use crate::hle::identity::{self, shape};

/// Engine.dll (build 412): the level render's pause check (a virtual call on the level, then a
/// branch on its result), the detour site after it (the store of the loop's start index and
/// padding, five bytes) and the shadow loop's head (the address of the level's shadow list).
const PAUSE_CHECK: u32 = 0x11_a7ed;
const SITE: u32 = 0x11_a7fb;
const LOOP_HEAD: u32 = 0x11_a800;
/// `ULevel`'s shadow list (`TArray<APawn*>`: data, count, max) and sun (`ASunlight*`).
const LEVEL_SHADOW_PAWNS: u32 = 0x1_01c0;
const LEVEL_SUN: u32 = 0x1_0198;
/// `FLevelSceneNode`: viewport, level, model. `UViewport::Actor`. `AController::Pawn`.
const NODE_VIEWPORT: u32 = 0x4;
const NODE_LEVEL: u32 = 0x1b8;
const NODE_MODEL: u32 = 0x1bc;
const VIEWPORT_ACTOR: u32 = 0x34;
const CONTROLLER_PAWN: u32 = 0x3d8;
/// `AActor`: shadow projector, zone, location, rotation.
const ACTOR_SHADOW: u32 = 0x194;
const ACTOR_ZONE: u32 = 0x228;
const ACTOR_LOCATION: u32 = 0x234;
const ACTOR_ROTATION: u32 = 0x240;
/// `AProjector`'s flags (`bLightInfluenced`) and `AZoneInfo`'s (zone actors light shadows).
const PROJECTOR_FLAGS: u32 = 0x3a0;
const LIGHT_INFLUENCED: u32 = 0x4_0000;
const ZONE_FLAGS: u32 = 0x398;
const ZONE_LIGHTS: u32 = 0x10;
/// `UModel`'s 256 zones (`FZoneProperties`, 0x48 bytes, the zone actor first).
const MODEL_ZONES: u32 = 0x120;
const ZONE_STRIDE: u32 = 0x48;

/// Observe only (telemetry, the reproduce step) or also queue the own pawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Observe,
    Fix,
}

/// What the call-out saw and did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Level renders past the pause check.
    pub frames: u64,
    /// Of those, with a local pawn that has a shadow.
    pub own_frames: u64,
    /// Of those, the pawn was already queued by the renderer.
    pub own_queued_frames: u64,
    /// Times the fix queued it.
    pub own_added: u64,
    /// Light updates given to its projector.
    pub light_updates: u64,
}

struct Hook {
    mode: Mode,
    farray_add: u32,
    light_update: u32,
    stats: Stats,
}

/// Whether `pawn` (with a shadow projector `shadow`) is to be added to `queue`.
pub fn needs_add(queue: &[u32], pawn: u32, shadow: u32) -> bool {
    pawn != 0 && shadow != 0 && !queue.contains(&pawn)
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n > 1e-8 { [v[0] / n, v[1] / n, v[2] / n] } else { v }
}

/// `FRotator::Vector` for (pitch, yaw) in Unreal units (65536 a turn).
pub fn rotator_vector(pitch: i32, yaw: i32) -> [f32; 3] {
    let k = std::f32::consts::TAU / 65536.0;
    let (p, y) = (pitch as f32 * k, yaw as f32 * k);
    [p.cos() * y.cos(), p.cos() * y.sin(), p.sin()]
}

/// The light `FDynamicActor::Render` gives a pawn at `at` (EnhancedRS3's `UpdateShadowLight`):
/// with `zone_lights`, each zone actor within 1000 units of the pawn (measured flat, 256 up) at
/// weight 1 - d/1000; else the sun, opposite `sun_dir`, at 0.5. Each direction is lifted by 0.8
/// in Z. The direction and the strongest weight as a byte; `None` when nothing lights it.
pub fn shadow_light(at: [f32; 3], zone_lights: Option<&[[f32; 3]]>, sun_dir: Option<[f32; 3]>) -> Option<([f32; 3], u8)> {
    let mut sum = [0.0f32; 3];
    let mut strongest = 0.0f32;
    let mut lit = false;
    let mut add = |dir: [f32; 3], w: f32| {
        let mut d = normalize(dir);
        d[2] += 0.8;
        let d = normalize(d);
        for i in 0..3 {
            sum[i] += d[i] * w;
        }
        strongest = strongest.max(w);
        lit = true;
    };
    if let Some(lights) = zone_lights {
        for l in lights {
            let dir = [l[0] - at[0], l[1] - at[1], 256.0];
            let d = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
            if d < 1000.0 {
                add(dir, 1.0 - d * 0.001);
            }
        }
    } else if let Some(s) = sun_dir {
        add([-s[0], -s[1], -s[2]], 0.5);
    }
    lit.then(|| (normalize(sum), (strongest * 255.0).clamp(0.0, 255.0) as u8))
}

/// Whether Engine.dll at `engine` is build 412's with its pause check, site and loop head.
fn site_is_412(m: &Machine, engine: u32) -> bool {
    use iced_x86::Mnemonic::{Jne, Lea, Mov, Test};
    use iced_x86::Register::{EAX, EBP, EDI, ESI};
    identity::image_is_412(m, engine, "Engine.dll")
        && identity::instructions(m, engine + PAUSE_CHECK, 8).is_some_and(|i| {
            i[0].mnemonic() == Mov
                && shape::mov_reg(&i[1], iced_x86::Register::ECX, ESI)
                && shape::call_vt(&i[2], 0xec)
                && i[3].mnemonic() == Test
                && i[4].mnemonic() == Jne
                && i[5].ip32() == engine + SITE
                && i[5].mnemonic() == Mov
                && shape::mem(&i[5], EBP, -0x18)
                && i[5].op1_register() == EAX
                && shape::mov_reg(&i[6], EDI, EDI)
                && i[7].ip32() == engine + LOOP_HEAD
                && i[7].mnemonic() == Lea
                && shape::mem(&i[7], ESI, LEVEL_SHADOW_PAWNS as i32)
        })
}

/// Installs the call-out on Engine.dll at `engine`. `farray_add` is Core's `FArray::Add`,
/// `light_update` Engine's `AProjector::eventLightUpdateDirect`. False, with nothing changed,
/// unless the code is build 412's.
pub fn install(m: &mut Machine, engine: u32, farray_add: u32, light_update: u32, mode: Mode) -> Result<bool, ExecError> {
    if !site_is_412(m, engine) {
        return Ok(false);
    }
    m.set_ext(Hook { mode, farray_add, light_update, stats: Stats::default() });
    crate::hle::detour::mid(m, engine + SITE, "OwnShadow", own_shadow)?;
    Ok(true)
}

fn f32_at(m: &Machine, a: u32) -> Result<f32, ExecError> {
    Ok(f32::from_bits(m.mem().read_u32(a)?))
}

fn vec_at(m: &Machine, a: u32) -> Result<[f32; 3], ExecError> {
    Ok([f32_at(m, a)?, f32_at(m, a + 4)?, f32_at(m, a + 8)?])
}

/// Runs `f` and gives the guest its registers back: the displaced instruction after the
/// call-out stores EAX as the shadow loop's start index, and the calls `f` makes
/// (`FArray::Add`, `eventLightUpdateDirect`) leave their results in EAX, ECX and EDX.
pub fn preserving(m: &mut Machine, f: impl FnOnce(&mut Machine) -> Result<(), ExecError>) -> Result<(), ExecError> {
    let saved = m.cpu().gpr;
    let r = f(m);
    m.cpu_mut().gpr = saved;
    r
}

/// The mid detour: EBX the scene node, ESI the level.
fn own_shadow(m: &mut Machine) -> Result<HostRet, ExecError> {
    preserving(m, own_shadow_body)?;
    Ok(HostRet::Ret)
}

fn own_shadow_body(m: &mut Machine) -> Result<(), ExecError> {
    let (node, level) = (m.cpu().gpr[3], m.cpu().gpr[6]);
    let Some((mode, farray_add, light_update)) = m.ext_mut::<Hook>().map(|h| {
        h.stats.frames += 1;
        (h.mode, h.farray_add, h.light_update)
    }) else {
        return Ok(());
    };
    let read = |m: &Machine, a: u32| m.mem().read_u32(a);
    let viewport = read(m, node + NODE_VIEWPORT)?;
    let controller = if viewport != 0 { read(m, viewport + VIEWPORT_ACTOR)? } else { 0 };
    let pawn = if controller != 0 { read(m, controller + CONTROLLER_PAWN)? } else { 0 };
    let shadow = if pawn != 0 { read(m, pawn + ACTOR_SHADOW)? } else { 0 };
    if pawn == 0 || shadow == 0 {
        return Ok(());
    }
    let list = level + LEVEL_SHADOW_PAWNS;
    let (data, num) = (read(m, list)?, read(m, list + 4)?);
    let mut queue = Vec::with_capacity(num.min(4096) as usize);
    for i in 0..num.min(4096) {
        queue.push(read(m, data + 4 * i)?);
    }
    let add = needs_add(&queue, pawn, shadow);
    {
        let h = m.ext_mut::<Hook>().expect("checked above");
        h.stats.own_frames += 1;
        h.stats.own_queued_frames += u64::from(!add);
    }
    if mode == Mode::Observe {
        return Ok(());
    }
    if read(m, shadow + PROJECTOR_FLAGS)? & LIGHT_INFLUENCED != 0
        && let Some((dir, b)) = light_for(m, node, pawn)?
    {
        let args = [dir[0].to_bits(), dir[1].to_bits(), dir[2].to_bits(), 256.0f32.to_bits(), u32::from(b)];
        m.call_this(light_update, shadow, &args)?;
        m.ext_mut::<Hook>().expect("checked above").stats.light_updates += 1;
    }
    if add {
        let index = m.call_this(farray_add, list, &[1, 4])?;
        let data = read(m, list)?;
        m.mem_mut().write_u32(data + 4 * index, pawn)?;
        m.ext_mut::<Hook>().expect("checked above").stats.own_added += 1;
    }
    Ok(())
}

/// The light for `pawn` in the scene `node` (see [`shadow_light`]): its zone's actors when the
/// zone lights shadows, else the level's sun.
fn light_for(m: &Machine, node: u32, pawn: u32) -> Result<Option<([f32; 3], u8)>, ExecError> {
    let read = |a: u32| m.mem().read_u32(a);
    let at = vec_at(m, pawn + ACTOR_LOCATION)?;
    let zone = read(pawn + ACTOR_ZONE)?;
    if zone != 0 && read(zone + ZONE_FLAGS)? & ZONE_LIGHTS != 0 {
        let model = read(node + NODE_MODEL)?;
        let mut lights = Vec::new();
        for i in 0..256 {
            let actor = read(model + MODEL_ZONES + i * ZONE_STRIDE)?;
            if actor != 0 {
                lights.push(vec_at(m, actor + ACTOR_LOCATION)?);
            }
        }
        return Ok(shadow_light(at, Some(&lights), None));
    }
    let level = read(node + NODE_LEVEL)?;
    let sun = if level != 0 { read(level + LEVEL_SUN)? } else { 0 };
    if sun == 0 {
        return Ok(None);
    }
    let (pitch, yaw) = (read(sun + ACTOR_ROTATION)? as i32, read(sun + ACTOR_ROTATION + 4)? as i32);
    Ok(shadow_light(at, None, Some(rotator_vector(pitch, yaw))))
}

/// What the call-out saw and did, if installed.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Hook>().map(|h| h.stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_pawn_no_queue() {
        assert!(!needs_add(&[0x1000, 0x2000], 0, 0x3000));
        assert!(!needs_add(&[], 0x1000, 0), "a pawn without a shadow");
    }

    #[test]
    fn already_queued_is_not_added_twice() {
        assert!(!needs_add(&[0x1000, 0x2000], 0x2000, 0x3000));
        assert!(needs_add(&[0x1000], 0x2000, 0x3000));
        assert!(needs_add(&[], 0x2000, 0x3000));
    }

    #[test]
    fn light_from_zone_lights_and_sun() {
        // One zone light 100 units along X: the direction leans toward it, lifted by the z boost,
        // at weight 1 - d/1000 (d from (100, 0, 256)).
        let (dir, b) = shadow_light([0.0; 3], Some(&[[100.0, 0.0, 0.0]]), None).expect("lit");
        let d = (100.0f32 * 100.0 + 256.0 * 256.0).sqrt();
        assert_eq!(b, ((1.0 - d * 0.001) * 255.0) as u8);
        assert!(dir[0] > 0.0 && dir[2] > 0.0 && dir[1].abs() < 1e-6);
        assert!(((dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]) - 1.0).abs() < 1e-5);
        // A light 2000 units away does not count; nothing lit.
        assert_eq!(shadow_light([0.0; 3], Some(&[[2000.0, 0.0, 0.0]]), None), None);
        // No zone lights: the sun, opposite its direction, at half strength.
        let (dir, b) = shadow_light([0.0; 3], None, Some([0.0, 0.0, -1.0])).expect("sunlit");
        assert_eq!(b, 127);
        assert!(dir[2] > 0.99, "{dir:?}");
        assert_eq!(shadow_light([0.0; 3], None, None), None);
    }

    #[test]
    fn the_call_out_keeps_the_guest_registers() {
        // The displaced instruction stores EAX as the shadow loop's start index after
        // the call-out returns: whatever the call-out calls, the guest's registers come back.
        let mut m = x86_jit::Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        m.cpu_mut().gpr = [0, 1, 2, 3, 4, 5, 6, 7];
        let r = preserving(&mut m, |m| {
            m.cpu_mut().gpr[0] = 0xdead;
            m.cpu_mut().gpr[2] = 0xbeef;
            Ok(())
        });
        assert!(r.is_ok());
        assert_eq!(m.cpu().gpr, [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn a_rotator_points_where_unreal_does() {
        // Yaw 16384 (90 degrees) points along +Y; pitch -16384 straight down.
        let v = rotator_vector(0, 16384);
        assert!(v[0].abs() < 1e-4 && (v[1] - 1.0).abs() < 1e-4);
        let v = rotator_vector(-16384, 0);
        assert!((v[2] + 1.0).abs() < 1e-4);
    }
}
