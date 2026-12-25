//! Running a mod test aid by name with no key binding: the host calls the smart-target mod's
//! `SmartTargetCA.RunAid(Name)` through `UObject::ProcessEvent`, as the map start calls the menus'
//! functions. Our key file is never touched.

use std::path::Path;

use x86_jit::Machine;

use crate::devenv::guest_reflect::{PropKind, Reflect};
use crate::mapstart::{PROCESS_EVENT, STRUCT_SIZE, export, prop, read, set_str};

/// The names of the mod's command table (`SmartTargetCmds.NameAt`), read from the mod source
/// (`mods-src/smart-target`); empty when the source is not there. The lint checks `aid` steps
/// against them.
pub fn aid_names(mod_source: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(mod_source.join("Classes/SmartTargetCmds.uc")) else { return Vec::new() };
    // `case 3:  return "Hold_EX";` lines, in the table's order.
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("case ")?;
            let (_, ret) = rest.split_once(':')?;
            let name = ret.trim().strip_prefix("return \"")?.strip_suffix("\";")?;
            (!name.is_empty() && !name.contains('"')).then(|| name.to_string())
        })
        .collect()
}

/// Runs the aid `name` in the player's smart-target interaction. An error names the aid and why
/// it did not run (no mission, no smart-target mod, a name the mod does not know).
pub fn run_aid(m: &mut Machine, name: &str) -> Result<(), String> {
    match call_run_aid(m, name) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("aid {name}: the smart-target mod has no command of that name")),
        Err(e) => Err(format!("aid {name}: {e}")),
    }
}

/// `FString::~FString`: frees the text the call's parameter holds.
const FSTRING_DTOR: &str = "??1FString@@QAE@XZ";

/// The player's `SmartTargetCA.RunAid(name)`: its return value.
fn call_run_aid(m: &mut Machine, name: &str) -> Result<bool, String> {
    let r = Reflect::probe(m).map_err(|_| "the game is not up".to_string())?;
    let console = crate::modstate::find_console(m).ok_or("no console (the game is not up)")?;
    let viewport = read(m, console + 0x30)?;
    let class = read(m, viewport + 0x24)?;
    let at = viewport + prop(m, &r, class, "Actor", PropKind::Object)?.offset;
    let actor = read(m, at)?;
    if actor == 0 {
        return Err("no player (no mission in play)".into());
    }
    let class = read(m, actor + 0x24)?;
    let ca = r
        .find_property(m, class, "m_InteractionCA")
        .filter(|p| p.kind == PropKind::Object)
        .map(|p| read(m, actor + p.offset))
        .transpose()?
        .unwrap_or(0);
    if ca == 0 {
        return Err("the player has no circumstantial-action interaction (no mission in play)".into());
    }
    let class = read(m, ca + 0x24)?;
    let f = r
        .find_function(m, class, "RunAid")
        .ok_or("the player's interaction has no RunAid (the smart-target mod is not loaded)")?;
    let arg = r.find_property(m, f, "N").filter(|p| p.kind == PropKind::Str).ok_or("RunAid has no string parameter N")?;
    let ret = r.find_property(m, f, "ReturnValue").filter(|p| p.kind == PropKind::Bool).ok_or("RunAid returns no bool")?;
    let size = read(m, f + STRUCT_SIZE)?.clamp(4, 0x1000);
    let parms = win_api::alloc_guest(m, &vec![0u8; size as usize]).map_err(|e| e.to_string())?;
    let out = (|| {
        set_str(m, parms + arg.offset, name)?;
        let pe = export(m, "core.dll", PROCESS_EVENT)?;
        let called = m.call_this(pe, ca, &[f, parms, 0]).map(|_| ()).map_err(|e| e.to_string());
        // The guest's allocator owns the parameter's text: its own destructor frees it.
        let dtor = export(m, "core.dll", FSTRING_DTOR)?;
        let freed = m.call_this(dtor, parms + arg.offset, &[]).map(|_| ()).map_err(|e| e.to_string());
        called?;
        freed?;
        Ok(read(m, parms + ret.offset)? & ret.bitmask != 0)
    })();
    let _ = win_api::free_guest(m, parms);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mod's command table as it is in the repository. It is in the test program, which also
    /// runs on machines without the repository.
    const COMMANDS: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../mods-src/smart-target/Classes/SmartTargetCmds.uc"
    ));

    #[test]
    fn the_names_come_from_the_mods_command_table() {
        let source = tempfile::tempdir().unwrap();
        std::fs::create_dir(source.path().join("Classes")).unwrap();
        std::fs::write(source.path().join("Classes/SmartTargetCmds.uc"), COMMANDS).unwrap();
        let names = aid_names(source.path());
        for n in ["Action_EX", "Hold_EX", "CmdBreachSetup_EX", "CmdFaceDoor_EX"] {
            assert!(names.iter().any(|x| x == n), "{n} missing from {names:?}");
        }
        assert_eq!(names.first().map(String::as_str), Some("Action_EX"), "table order is kept");
        assert!(names.iter().all(|n| !n.is_empty() && !n.contains('"')), "{names:?}");
    }

    #[test]
    fn no_source_means_no_names() {
        assert!(aid_names(Path::new("/nonexistent/smart-target")).is_empty());
    }

    #[test]
    fn an_aid_that_cannot_run_is_an_error_naming_it() {
        let mut m = Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
        let e = run_aid(&mut m, "NoSuchAid_EX").unwrap_err();
        assert!(e.contains("NoSuchAid_EX"), "{e}");
    }
}
