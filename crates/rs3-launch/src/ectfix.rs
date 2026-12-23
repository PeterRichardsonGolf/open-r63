//! The ECT squad-AI companion patch layer: a compiled `ECTFix.u` (source in `mods-src/ect-fix/`).
//!
//! `ECTFixAI` extends Elite Counter-Terror's `ECTPerformance.ECTOptimizedAI`. The game builds
//! each Rainbow team's AI from the active mod's `m_DefaultRainbowAI` (`R6ModMgr.
//! GetDefaultRainbowAI`, read by `R6RainbowTeam` and `R6GameInfo`), which is also how ECT itself
//! replaces the stock AI. So the launcher rewrites that one line in the overlay's copy of the
//! active `.mod`; nothing of the player's mod files is touched. A `.mod` that names any other AI
//! class is left alone, with a warning.

use std::path::{Path, PathBuf};

use crate::modprofile::{ModProfile, valid_name};

/// The layer folder under `<data>/mods/`.
pub const LAYER: &str = "ect-fix";
/// A layer with this file at its root is an ECT-fix layer.
pub const MARKER_FILE: &str = "rs3-ect-fix.txt";
pub(crate) const MARKER_TEXT: &[u8] =
    b"ect-fix layer: the launcher points m_DefaultRainbowAI at ECTFix.ECTFixAI\n";
/// The AI class ECT's Supply Drops `.mod` names, and the one the patch replaces it with.
pub const ECT_AI: &str = "ECTPerformance.ECTOptimizedAI";
pub const FIX_AI: &str = "ECTFix.ECTFixAI";
const KEY: &str = "m_DefaultRainbowAI";

/// The settings file the package reads (`config(ECTFix)`); written once, never over the player's.
pub const INI_FILE: &str = "ECTFix.ini";
pub const INI_DEFAULT: &str = "[ECTFix.ECTFixAI]\r\n\
; bEnabled=False turns every fix off: the squads then run ECT's own AI.\r\n\
bEnabled=True\r\n\
; bTrace logs the AI's state changes, ladder waits and door traces; bSelfTest logs a few checks.\r\n\
bTrace=False\r\n\
bSelfTest=False\r\n\
bFixHostageWait=True\r\n\
bFixTeamWaitWatchdog=True\r\n\
; The wait ends after fTeamWaitLimit seconds with no progress at the ladder, over iIdleSamples samples (0.5 s) in a row.\r\n\
fTeamWaitLimit=30.0\r\n\
iIdleSamples=4\r\n\
bFixPathRetry=True\r\n\
fStuckWindow=5.0\r\n\
iStuckLimit=3\r\n\
bFixClimbFlag=True\r\n\
bFixClimbCombat=True\r\n\
; Samples (0.5 s) off the ladder before a hit or sight met on it is acted on.\r\n\
iFreeSamples=2\r\n\
bFixReturnFire=True\r\n\
fHitMemory=8.0\r\n\
bFixDoorTrace=True\r\n\
; bFixLadderTop gives a pawn about to climb down a ladder back the climb its top node's touch gave, when leaving the ladder's volume took it away.\r\n\
bFixLadderTop=True\r\n\
; bFixFast makes every move of a team with a Fast order run (SmartTarget's Fast token), except on ladders, when wounded, in an action, or aiming or firing.\r\n\
bFixFast=True\r\n\
; bFastLog logs every movement call made under a Fast token (pace in, exemption, pace and walking flag after the call's start).\r\n\
bFastLog=False\r\n\
; bPathLog logs the begin and end of each follower path search (the session stamps them with host time); bHitLog logs who hit an operator.\r\n\
bPathLog=True\r\n\
bHitLog=True\r\n\
; fHitLogGap is the least time between two logged hits on one operator (0 logs every hit); each line has the body part (0 head) and the shooter's distance.\r\n\
fHitLogGap=1.0\r\n\
; bSquadLog logs, for fSquadWindow seconds after a team's leader goes down, what each living member is doing and whether it sees the killer.\r\n\
bSquadLog=True\r\n\
fSquadWindow=10.0\r\n\
fDoorLeafReach=250.0\r\n";

/// The suffix of the note beside the overlay's copy of a `.mod`: the squad AI the pack named at the last
/// start. A copy that still names it follows the pack; any other class there is the player's choice.
const NOTE: &str = ".rs3-squad-ai";

/// Whether any layer is an ECT-fix layer that can play: with its marker and its package.
pub fn enabled(layers: &[PathBuf]) -> bool {
    crate::builtin_layers::has_ect_fix(layers)
}

/// Whether `class` is ECT's squad AI or our patch of it.
pub(crate) fn is_ect(class: &str) -> bool {
    class.eq_ignore_ascii_case(ECT_AI) || class.eq_ignore_ascii_case(FIX_AI)
}

/// The value of a line that sets `m_DefaultRainbowAI`. Commented lines (`//`) set nothing.
fn ai_value(line: &str) -> Option<&str> {
    let (k, v) = line.split_once('=')?;
    (!line.trim_start().starts_with("//") && k.trim().eq_ignore_ascii_case(KEY)).then(|| v.trim())
}

/// The squad AI class a `.mod` text sets: the last line counts.
fn ai_class(text: &str) -> Option<String> {
    text.lines().filter_map(ai_value).next_back().map(str::to_string)
}

/// The `.mod` text with every active `m_DefaultRainbowAI` set to `class`, keeping line endings.
fn with_class(text: &str, class: &str) -> String {
    let set = |line: &str| match ai_value(line) {
        Some(_) => format!("{KEY}={class}{}", &line[line.trim_end_matches(['\r', '\n']).len()..]),
        None => line.to_string(),
    };
    text.split_inclusive('\n').map(set).collect()
}

/// The squad AI of the active mod.
pub(crate) struct SquadAi {
    /// The class that counts: the overlay's, or the pack's when the overlay's copy only repeats what an older pack
    /// said.
    pub wanted: Option<String>,
    /// The overlay's copy of the `.mod` and its text.
    copy: Option<(PathBuf, String)>,
    /// The class of the `.mod` below the overlay.
    pack: Option<String>,
}

/// Which class counts when the overlay's copy of a `.mod` names `copy`, the pack's own file names `pack`, and
/// the pack's named `noted` at the last start.
fn class_that_counts<'a>(copy: &'a str, pack: &'a str, noted: Option<&str>) -> &'a str {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let players = match noted {
        // From before the note: our own class, or the one we put back, came from the pack.
        None => !is_ect(copy),
        // Our patch stands for ECT's class, which came from the pack or was the player's.
        Some(n) if same(copy, FIX_AI) => !is_ect(n),
        Some(n) => !same(copy, n),
    };
    if players { copy } else { pack }
}

fn note_file(copy: &Path) -> PathBuf {
    let mut name = copy.file_name().unwrap_or_default().to_os_string();
    name.push(NOTE);
    copy.with_file_name(name)
}

/// Looks up the squad AI of the mod `kw` as the game will read it. `None` without a `.mod` for it.
pub(crate) fn squad_ai(vfs: &win_api::Vfs, kw: &str) -> Result<Option<SquadAi>, String> {
    use crate::builtin_layers::read_file;
    use crate::ini_seed::find_ci;
    let Some(name) = crate::mod_file_name(vfs, kw) else { return Ok(None) };
    let text = |p: &Path| {
        read_file(p)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let below = |dir: &Path| find_ci(dir, &["Mods", &name]).filter(|p| p.is_file());
    let own = vfs.layers().iter().rev().find_map(|l| below(l)).or_else(|| {
        (!vfs.hides_game(&format!("mods/{name}"))).then(|| below(vfs.game_dir())).flatten()
    });
    let pack = own.map(|p| text(&p)).transpose()?.and_then(|t| ai_class(&t));
    let copy = match vfs.resolve_read_origin(&format!(r"C:\RS3\Mods\{name}")) {
        Some((p, win_api::Origin::Overlay)) => Some((p.clone(), text(&p)?)),
        _ => None,
    };
    let wanted = match &copy {
        None => pack.clone(),
        Some((file, t)) => ai_class(t).map(|class| match &pack {
            Some(pack) => {
                let noted = read_file(&note_file(file)).ok().map(|b| String::from_utf8_lossy(&b).trim().to_string());
                class_that_counts(&class, pack, noted.as_deref()).to_string()
            }
            None => class,
        }),
    };
    Ok(Some(SquadAi { wanted, copy, pack }))
}

/// Brings an overlay copy that an older pack left behind up to the pack's squad AI; the rest of the copy, which
/// may be the player's, stays. Returns the class it wrote.
pub(crate) fn follow_pack(ai: &SquadAi) -> std::io::Result<Option<&str>> {
    let (Some((file, text)), Some(wanted)) = (&ai.copy, &ai.wanted) else { return Ok(None) };
    let now = ai_class(text).unwrap_or_default();
    // ECT's class and our patch of it are the ECT-fix layer's to switch.
    if now.eq_ignore_ascii_case(wanted) || (is_ect(&now) && is_ect(wanted)) {
        return Ok(None);
    }
    std::fs::write(file, with_class(text, wanted))?;
    Ok(Some(wanted))
}

/// Notes the pack's squad AI beside the overlay's copy of the `.mod`, for [`squad_ai`] at the next start.
pub(crate) fn note_pack(ai: &SquadAi) -> std::io::Result<()> {
    let (Some((file, _)), Some(pack)) = (&ai.copy, &ai.pack) else { return Ok(()) };
    let note = note_file(file);
    if crate::builtin_layers::read_file(&note).is_ok_and(|b| b == pack.as_bytes()) {
        return Ok(());
    }
    std::fs::write(note, pack)
}

/// The `.mod` text with its active `m_DefaultRainbowAI` pointing at [`FIX_AI`], keeping line
/// endings. `Ok(None)` when it already does; `Err(current)` when the active value is neither
/// ECT's nor ours (or there is none), which is left alone. Commented lines (`//`) do not count.
pub fn with_ai_class(text: &str) -> Result<Option<String>, String> {
    let mut current = None;
    let mut out = String::with_capacity(text.len() + 16);
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let eol = &line[body.len()..];
        match body.split_once('=') {
            Some((k, v)) if !body.trim_start().starts_with("//") && k.trim().eq_ignore_ascii_case(KEY) => {
                current = Some(v.trim().to_string());
                if v.trim().eq_ignore_ascii_case(ECT_AI) {
                    out.push_str(&format!("{KEY}={FIX_AI}{eol}"));
                    changed = true;
                    continue;
                }
            }
            _ => {}
        }
        out.push_str(line);
    }
    match current.as_deref() {
        Some(v) if v.eq_ignore_ascii_case(FIX_AI) => Ok(None),
        Some(v) if v.eq_ignore_ascii_case(ECT_AI) && changed => Ok(Some(out)),
        other => Err(other.unwrap_or("").to_string()),
    }
}

/// The `.mod` text with its active `m_DefaultRainbowAI` put back to [`ECT_AI`] when it is exactly
/// [`FIX_AI`] (what an earlier launch with the ECT-fix layer wrote into the profile's overlay);
/// every other value, and every commented line, stays. `None` when there is nothing to undo.
pub fn without_fix_ai(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let eol = &line[body.len()..];
        if let Some((k, v)) = body.split_once('=')
            && !body.trim_start().starts_with("//")
            && k.trim().eq_ignore_ascii_case(KEY)
            && v.trim().eq_ignore_ascii_case(FIX_AI)
        {
            out.push_str(&format!("{KEY}={ECT_AI}{eol}"));
            changed = true;
            continue;
        }
        out.push_str(line);
    }
    changed.then_some(out)
}

/// Writes the layer's files: the compiled package, its settings file when there is none yet, and the
/// marker, last.
pub(crate) fn write_layer(data: &Path, package: &[u8]) -> std::io::Result<()> {
    use crate::builtin_layers::{place, replace_file};
    let layer = data.join("mods").join(LAYER);
    let (file, ini) = (place(&layer, "ECTFix.u")?, place(&layer, INI_FILE)?);
    std::fs::create_dir_all(file.parent().unwrap_or(&layer))?;
    replace_file(&file, package)?;
    // In any letter case, and a link to nothing too: the settings file is the player's.
    if std::fs::symlink_metadata(&ini).is_err() {
        replace_file(&ini, INI_DEFAULT.as_bytes())?;
    }
    replace_file(&layer.join(MARKER_FILE), MARKER_TEXT)
}

/// Installs the layer from a compiled package and adds it to a profile (as
/// [`crate::smarttarget::install`] does for its layer). Returns the profile written.
pub fn install(
    data: &Path,
    package: &Path,
    base: &str,
    as_name: Option<&str>,
) -> Result<String, String> {
    let name = as_name.unwrap_or(base);
    valid_name(name).map_err(|e| format!("profile {e}"))?;
    if name == "vanilla" {
        return Err("the built-in vanilla profile cannot take layers; use --as <new name>".into());
    }
    let is_package = package.extension().is_some_and(|e| e.eq_ignore_ascii_case("u"))
        && package.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("ECTFix"));
    if !is_package || !package.is_file() {
        return Err(format!("{} is not an ECTFix.u file", package.display()));
    }
    let mut profile = ModProfile::load(data, base)?;
    let layer = data.join("mods").join(LAYER);
    let io = |e: std::io::Error| format!("installing {}: {e}", layer.display());
    write_layer(data, &std::fs::read(package).map_err(io)?).map_err(io)?;
    crate::builtin_layers::stamp_installed(data, LAYER).map_err(io)?;
    profile.name = name.to_string();
    if !profile.layers.iter().any(|l| l == LAYER) {
        profile.layers.push(LAYER.to_string());
    }
    profile.save(data).map_err(|e| e.to_string())?;
    Ok(profile.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs3-ectfix-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ects_ai_line_is_replaced_and_commented_ones_are_not() {
        let t = "[Engine.R6Mod]\r\n//m_DefaultRainbowAI=ECT_Main.ECTRainbowAI\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\nX=1\r\n";
        let out = with_ai_class(t).unwrap().unwrap();
        assert_eq!(
            out,
            "[Engine.R6Mod]\r\n//m_DefaultRainbowAI=ECT_Main.ECTRainbowAI\r\nm_DefaultRainbowAI=ECTFix.ECTFixAI\r\nX=1\r\n"
        );
        assert_eq!(with_ai_class(&out), Ok(None));
    }

    #[test]
    fn the_rollback_restores_ects_class_and_touches_nothing_else() {
        let on = "[Engine.R6Mod]\r\n//m_DefaultRainbowAI=ECT_Main.ECTRainbowAI\r\nm_DefaultRainbowAI=ECTFix.ECTFixAI\r\nX=1\r\n";
        assert_eq!(
            without_fix_ai(on).unwrap(),
            "[Engine.R6Mod]\r\n//m_DefaultRainbowAI=ECT_Main.ECTRainbowAI\r\nm_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\r\nX=1\r\n"
        );
        assert_eq!(without_fix_ai("m_DefaultRainbowAI=Other.AI\n"), None, "another mod's class stays");
        assert_eq!(without_fix_ai("m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\n"), None);
        assert_eq!(without_fix_ai("//m_DefaultRainbowAI=ECTFix.ECTFixAI\n"), None, "a comment is not the active value");
        assert_eq!(with_ai_class(&without_fix_ai(on).unwrap()).unwrap().unwrap(), on, "and it round-trips");
    }

    #[test]
    fn another_mods_ai_class_is_left_alone() {
        assert_eq!(with_ai_class("m_DefaultRainbowAI=Other.AI\n"), Err("Other.AI".into()));
        assert_eq!(with_ai_class("//m_DefaultRainbowAI=ECTPerformance.ECTOptimizedAI\nA=1\n"), Err(String::new()));
        assert_eq!(with_ai_class("A=1\n"), Err(String::new()));
    }

    #[test]
    fn install_copies_the_package_and_adds_the_layer_once() {
        let d = tmp("install");
        let pkg = d.join("ECTFix.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        ModProfile { name: "sd".into(), mod_keyword: "SupplyDrop".into(), layers: vec![], hidden_gadgets: Vec::new(), features: None, made_by_setup: false }.save(&d).unwrap();
        assert_eq!(install(&d, &pkg, "sd", None).unwrap(), "sd");
        assert_eq!(install(&d, &pkg, "sd", None).unwrap(), "sd");
        assert_eq!(ModProfile::load(&d, "sd").unwrap().layers, [LAYER]);
        assert_eq!(std::fs::read(d.join("mods/ect-fix/system/ECTFix.u")).unwrap(), b"pkg");
        assert!(enabled(&[d.join("mods/ect-fix")]));
        assert!(!enabled(&[d]));
    }

    #[test]
    fn the_settings_file_is_written_once_and_kept() {
        let d = tmp("ini");
        let pkg = d.join("ECTFix.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        ModProfile { name: "sd".into(), mod_keyword: "SupplyDrop".into(), layers: vec![], hidden_gadgets: Vec::new(), features: None, made_by_setup: false }.save(&d).unwrap();
        install(&d, &pkg, "sd", None).unwrap();
        let ini = d.join("mods/ect-fix/system/ECTFix.ini");
        let text = std::fs::read_to_string(&ini).unwrap();
        assert!(text.starts_with("[ECTFix.ECTFixAI]") && text.contains("bEnabled=True"));
        std::fs::write(&ini, "[ECTFix.ECTFixAI]\r\nbEnabled=False\r\n").unwrap();
        install(&d, &pkg, "sd", None).unwrap();
        assert!(std::fs::read_to_string(&ini).unwrap().contains("bEnabled=False"));
    }

    #[test]
    fn vanilla_needs_a_new_name_and_a_wrong_file_is_refused() {
        let d = tmp("vanilla");
        let pkg = d.join("ECTFix.u");
        std::fs::write(&pkg, b"pkg").unwrap();
        assert!(install(&d, &pkg, "vanilla", None).is_err());
        let other = d.join("Other.u");
        std::fs::write(&other, b"x").unwrap();
        assert!(install(&d, &other, "sd", Some("v2")).is_err());
        assert!(!d.join("mods").exists());
    }
}
