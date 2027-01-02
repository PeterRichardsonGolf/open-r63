//! The horizontal field-of-view setting (`fov` in `settings.toml`).
//!
//! How 1.60 sets the view (read from the 1.60 script, checked against 1.60 `Engine.dll` and
//! `R6Engine.dll`, see `docs/re/fov-notes.md`):
//!
//! - `AController::FovAngle` (+0x3b0) is the horizontal FOV the camera renders with.
//!   `APlayerController::DesiredFOV` (+0x560) and `DefaultFOV` (+0x564) are what it eases toward.
//!   The stock value is 90 in `R6PlayerController`'s default properties.
//! - Scopes and the helmet camera zoom as `DefaultFOV = default.DesiredFOV / zoom`, so the zoom
//!   ratio follows whatever the *class default* holds.
//! - `Canvas.DrawActor` draws the first-person weapon at `Viewport.Actor.FovAngle` unless the
//!   caller passes a display FOV, so the weapon follows the view.
//!
//! Mechanism: the player controller's per-tick hook (`aim.rs`) writes the setting into the
//! local controller's class defaults (`UClass::Defaults`, data at +0x4dc, size at +0x4e0) and,
//! on the tick it does so, into the three instance fields that still hold the old default.
//! Zoom then works out of the box. The weapon's default display FOV is scaled by
//! `vanilla / setting`, so the view model keeps the size it has at the game's own FOV.
//!
//! `fov = auto` keeps the vertical view of 4:3 and widens the horizontal one with the screen, the rule EnhancedRS3's
//! `FieldOfView = 1` follows: the target comes from the viewport's size at every tick, and the weapon follows the view.
//! Nothing but the local player's controller class is touched: AI and other players have
//! their own classes.

use x86_jit::{ExecError, HostRet, Machine};

use crate::devenv::guest_reflect::{PropKind, Reflect};
use crate::hle::identity::{Span, shape};

/// `UObject::Class`, and in a `UClass` the default properties buffer's data pointer and size.
const OBJ_CLASS: u32 = 0x24;
const CLASS_DEFAULTS: u32 = 0x4dc;
const CLASS_DEFAULTS_NUM: u32 = 0x4e0;
/// The instance and default-property offsets (the same layout in the class's defaults).
const FOV_ANGLE: u32 = 0x3b0;
const DESIRED_FOV: u32 = 0x560;
const DEFAULT_FOV: u32 = 0x564;
/// `UCanvas::execDrawActor` (Engine.dll build 412), and in it the load of the viewport actor's
/// FOV angle that is the default display FOV: the code follows `UCanvas::Viewport`, then
/// `UViewport::Actor`, and at `DRAW_SITE` reads the actor's FOV angle into EAX (a 6-byte
/// instruction, replaced). One more pointer load follows it.
const EXEC_DRAW_ACTOR: u32 = 0x88c50;
const DRAW_SITE: u32 = 0x88cdb;
const CANVAS_VIEWPORT: i32 = 0x7c;
const VIEWPORT_ACTOR: i32 = 0x34;

/// The range the setting is taken in (the one OpenRVS takes).
pub const MIN_DEGREES: u32 = 65;
pub const MAX_DEGREES: u32 = 140;

/// The setting's value for `auto`: from the screen's shape (EnhancedRS3's 1).
pub const AUTO: u32 = 1;
/// The setting's value for `auto-unless-mod`, a new player's: [`AUTO`], but a mod that sets a field of view keeps its own
/// (`Settings::fov_for` for OpenRVS's, [`on_controller_tick`] for one that is in the controller's class).
pub const AUTO_UNLESS_MOD: u32 = 2;
/// `DesiredFOV` and `DefaultFOV` in `R6PlayerController`'s default properties.
const STOCK_DEGREES: f32 = 90.0;
/// `UViewport::SizeX`; `SizeY` follows.
const VIEWPORT_SIZE: u32 = 0xa4;
/// Controller ticks before a failed lookup of `PlayerController.Player` is tried again.
const RETRY: u32 = 60;

/// The horizontal FOV on a `w` x `h` screen that shows as much from top to bottom as the game's 90 degrees do at 4:3.
/// `None` for a size that is none.
pub fn auto_degrees(w: u32, h: u32) -> Option<f32> {
    if w == 0 || h == 0 {
        return None;
    }
    let half = (f64::from(w) / f64::from(h) * 0.75).atan();
    let degrees = ((2.0 * half).to_degrees() * 100.0).round() / 100.0;
    Some(degrees.clamp(f64::from(MIN_DEGREES), f64::from(MAX_DEGREES)) as f32)
}

/// The horizontal FOV the setting asks for; `None` for 0 (the game's own) and for the two of `auto`.
pub fn target_degrees(fov: u32) -> Option<f32> {
    (fov != 0 && fov != AUTO && fov != AUTO_UNLESS_MOD).then(|| fov.clamp(MIN_DEGREES, MAX_DEGREES) as f32)
}

/// The FOV the first-person weapon is drawn at: the view's, scaled by the game's own value over
/// the setting. At the game's base FOV (view == target) that is the vanilla value, and a zoom
/// scales it by the same ratio as the view.
pub fn weapon_fov(view: f32, vanilla: f32, target: f32) -> f32 {
    view * vanilla / target
}

struct Fov {
    /// The FOV to write (0: `auto`, and no screen size is known yet).
    target: f32,
    /// The target follows the screen's shape.
    auto: bool,
    /// A class default that a mod set stays (`auto-unless-mod`).
    yields: bool,
    /// The mod's value that the last tick left alone, and whether the log has one.
    of_mod: Option<f32>,
    mod_logged: bool,
    /// Every target written so far, one for each shape of the screen: a class default that holds one is no mod's.
    written: Vec<f32>,
    /// Where `PlayerController.Player` sits, and the ticks until a failed lookup is tried again.
    player_at: Option<u32>,
    retry: u32,
    /// The class defaults seen before the setting replaced them: (class, value).
    classes: Vec<(u32, f32)>,
    /// The game's own base FOV (the latest class default replaced).
    vanilla: Option<f32>,
    /// The view FOV read at the last controller tick.
    view: f32,
    patches: u64,
    /// Patches in the log, for each class.
    logged: Vec<(u32, u32)>,
    weapon_draws: u64,
}

/// A script can write its number at each frame (an in-game menu of the pack does): the log has
/// the first few for each class, and `live.json` counts them all.
const LOGGED: u32 = 3;

/// What the setting did, for `live.json`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// The horizontal FOV asked for, degrees (0: `auto`, and no screen size is known yet).
    pub target: f32,
    /// It follows the screen's shape.
    pub auto: bool,
    /// The game's own value the setting replaced (none until a controller ticked).
    pub vanilla: Option<f32>,
    /// A mod's own value that `auto-unless-mod` leaves alone.
    pub of_mod: Option<f32>,
    /// The view FOV at the last controller tick (zoomed values show here).
    pub view: f32,
    /// Times a controller class was patched.
    pub patches: u64,
    /// Weapon draws that used the scaled display FOV.
    pub weapon_draws: u64,
}

/// The log's line for the `n`-th patch of a class, from 1 on.
fn patch_line(n: u32, class: u32, old: f32, target: f32) -> Option<String> {
    match n {
        ..=LOGGED => Some(format!("[fov] class {class:#x}: default FOV {old} -> {target}")),
        _ if n == LOGGED + 1 => {
            Some(format!("[fov] class {class:#x}: a script writes {old} again and again; not logged any more"))
        }
        _ => None,
    }
}

/// Turns the setting on for this run (`fov` as in `settings.toml`; 0 does nothing).
pub fn init(m: &mut Machine, fov: u32) {
    let auto = fov == AUTO || fov == AUTO_UNLESS_MOD;
    if let Some(target) = target_degrees(fov).or(auto.then_some(0.0)) {
        m.set_ext(Fov {
            target,
            auto,
            yields: fov == AUTO_UNLESS_MOD,
            of_mod: None,
            mod_logged: false,
            written: Vec::new(),
            player_at: None,
            retry: 0,
            classes: Vec::new(),
            vanilla: None,
            view: 0.0,
            patches: 0,
            logged: Vec::new(),
            weapon_draws: 0,
        });
    }
}

/// What the setting did so far, if it is on.
pub fn stats(m: &Machine) -> Option<Stats> {
    m.ext::<Fov>().map(|f| Stats {
        target: f.target,
        auto: f.auto,
        vanilla: f.vanilla,
        of_mod: f.of_mod,
        view: f.view,
        patches: f.patches,
        weapon_draws: f.weapon_draws,
    })
}

/// Whether the setting is on.
pub fn is_on(m: &Machine) -> bool {
    m.ext::<Fov>().is_some()
}

/// `auto`: the screen is `w` x `h` now.
pub fn follow(m: &mut Machine, w: u32, h: u32) {
    let Some(target) = auto_degrees(w, h) else { return };
    if let Some(f) = m.ext_mut::<Fov>().filter(|f| f.auto && f.target != target) {
        f.target = target;
    }
}

/// The size of the viewport of controller `this`: none for a controller that has no screen here.
fn screen_of(m: &mut Machine, this: u32) -> Option<(u32, u32)> {
    let f = m.ext_mut::<Fov>()?;
    let at = match f.player_at {
        Some(at) => at,
        None if f.retry > 0 => {
            f.retry -= 1;
            return None;
        }
        None => {
            f.retry = RETRY;
            let r = Reflect::new(m)?;
            let class = m.mem().read_u32(this + OBJ_CLASS).ok()?;
            let at = r.find_property(m, class, "Player").filter(|p| p.kind == PropKind::Object)?.offset;
            m.ext_mut::<Fov>()?.player_at = Some(at);
            at
        }
    };
    let viewport = m.mem().read_u32(this.checked_add(at)?).ok().filter(|&v| v != 0)?;
    let side = |k: u32| m.mem().read_u32(viewport.checked_add(VIEWPORT_SIZE + k)?).ok().filter(|v| (1..=16384).contains(v));
    Some((side(0)?, side(4)?))
}

/// Called every tick of the local player controller `this`. Writes the setting into the class
/// defaults when they differ from it (a mod's script can write them again), and in that same
/// tick into the controller's own fields that still hold the old default: a controller born
/// before the patch. Later ticks only read the view FOV. With `auto-unless-mod` a default that is neither the
/// game's nor ours is a mod's, and stays with everything that follows from it.
pub fn on_controller_tick(m: &mut Machine, this: u32) -> Result<(), ExecError> {
    if m.ext::<Fov>().is_some_and(|f| f.auto)
        && let Some((w, h)) = screen_of(m, this)
    {
        follow(m, w, h);
    }
    let Some(target) = m.ext::<Fov>().map(|f| f.target).filter(|&t| t != 0.0) else {
        return Ok(());
    };
    let class = m.mem().read_u32(this + OBJ_CLASS)?;
    let defaults = m.mem().read_u32(class + CLASS_DEFAULTS)?;
    let num = m.mem().read_u32(class + CLASS_DEFAULTS_NUM)?;
    // A class without these fields (or no defaults) is not a player controller's.
    if class == 0 || defaults == 0 || num < DEFAULT_FOV + 4 {
        return Ok(());
    }
    let desired = m.mem().read_f32(defaults + DESIRED_FOV)?;
    let default = m.mem().read_f32(defaults + DEFAULT_FOV)?;
    let f = m.ext_mut::<Fov>().expect("checked above");
    // Not `*v != target`: ours are in `written`, and a mod's can be the same number by chance.
    let mods = |v: &f32| *v != STOCK_DEGREES && !f.written.contains(v);
    let of_mod = [desired, default].into_iter().find(mods).filter(|_| f.yields);
    f.of_mod = of_mod;
    if let Some(v) = of_mod.filter(|_| !f.mod_logged) {
        f.mod_logged = true;
        eprintln!("[fov] class {class:#x}: a mod's own default FOV {v} stays (fov = auto replaces it)");
    }
    if of_mod.is_none() && (desired != target || default != target) {
        // Normally both hold the old default; when only one does, that one is the old value.
        let old = if desired != target { desired } else { default };
        let mem = m.mem_mut();
        mem.write_u32(defaults + DESIRED_FOV, target.to_bits())?;
        mem.write_u32(defaults + DEFAULT_FOV, target.to_bits())?;
        for at in [DESIRED_FOV, DEFAULT_FOV, FOV_ANGLE] {
            if mem.read_f32(this + at)? == old {
                mem.write_u32(this + at, target.to_bits())?;
            }
        }
        let f = m.ext_mut::<Fov>().expect("checked above");
        f.patches += 1;
        // Our own value for another shape of the screen is not the game's.
        let ours = f.written.contains(&old);
        if !f.written.contains(&target) {
            f.written.push(target);
        }
        match f.classes.iter_mut().find(|(c, _)| *c == class) {
            _ if ours => {}
            Some(e) => {
                e.1 = old;
                f.vanilla = Some(old);
            }
            None => {
                f.classes.push((class, old));
                f.vanilla = Some(old);
            }
        }
        let at = f.logged.iter().position(|(c, _)| *c == class).unwrap_or_else(|| {
            f.logged.push((class, 0));
            f.logged.len() - 1
        });
        let n = &mut f.logged[at].1;
        *n += 1;
        if let Some(line) = patch_line(*n, class, old, target) {
            eprintln!("{line}");
        }
    }
    let view = m.mem().read_f32(this + FOV_ANGLE)?;
    m.ext_mut::<Fov>().expect("checked above").view = view;
    Ok(())
}

/// Points `Engine.dll`'s default display FOV in `Canvas.DrawActor` (module at `base`) at the
/// weapon scaling. False, with nothing changed, unless Engine.dll is build 412's (its header)
/// with the instructions above at the site.
pub fn hook_draw_actor(m: &mut Machine, base: u32) -> Result<bool, ExecError> {
    if !draw_site_is_412(m, base) {
        return Ok(false);
    }
    let hook = m.register_host("rs3", "DrawActorDisplayFov", draw_display_fov);
    let site = base + DRAW_SITE;
    let rel = hook.wrapping_sub(site.wrapping_add(5));
    let mut patch = [0xE8, 0, 0, 0, 0, 0x90];
    patch[1..5].copy_from_slice(&rel.to_le_bytes());
    m.mem_mut().write_bytes(site, &patch)?;
    m.forget_translations();
    Ok(true)
}

/// Whether Engine.dll at `base` is build 412's with the draw site as described at [`DRAW_SITE`].
fn draw_site_is_412(m: &Machine, base: u32) -> bool {
    use iced_x86::Register::{EAX, ECX, EDI, EDX, ESI};
    if !crate::hle::identity::image_is_412(m, base, "Engine.dll") {
        return false;
    }
    let Some(span) = Span::decode(m, base + EXEC_DRAW_ACTOR, base + DRAW_SITE + 9) else {
        return false;
    };
    span.before(base + DRAW_SITE, 2).zip(span.at(base + DRAW_SITE, 2)).is_some_and(|(b, a)| {
        shape::load(&b[0], ECX, EDI, CANVAS_VIEWPORT)
            && shape::load(&b[1], EDX, ECX, VIEWPORT_ACTOR)
            && shape::load(&a[0], EAX, EDX, FOV_ANGLE as i32)
            && a[0].len() == 6
            && shape::load(&a[1], ECX, ESI, 8)
    })
}

/// Stands in for the load of the FOV angle (EDX: the viewport's actor; the result in EAX).
fn draw_display_fov(m: &mut Machine) -> Result<HostRet, ExecError> {
    let actor = m.cpu().gpr[2];
    let view = m.mem().read_f32(actor + FOV_ANGLE)?;
    let class = m.mem().read_u32(actor + OBJ_CLASS)?;
    let mut out = view;
    // With `auto` the weapon is widened like the view, so it stands as large as at 4:3.
    if let Some(f) = m.ext_mut::<Fov>().filter(|f| !f.auto)
        && let Some(vanilla) = f.classes.iter().find(|(c, _)| *c == class).map(|e| e.1)
    {
        out = weapon_fov(view, vanilla, f.target);
        f.weapon_draws += 1;
    }
    m.cpu_mut().gpr[0] = out.to_bits();
    Ok(HostRet::Ret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_that_writes_at_each_frame_does_not_fill_the_log() {
        let lines: Vec<String> = (1..=1000).filter_map(|n| patch_line(n, 0x10, 106.0, 90.0)).collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0], "[fov] class 0x10: default FOV 106 -> 90");
        assert!(lines[3].ends_with("not logged any more"), "{lines:?}");
    }
}
