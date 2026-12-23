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

/// Whether any layer is an ECT-fix layer.
pub fn enabled(layers: &[PathBuf]) -> bool {
    layers.iter().any(|l| l.join(MARKER_FILE).is_file())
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
    use crate::builtin_layers::replace_file;
    let layer = data.join("mods").join(LAYER);
    let system = layer.join("system");
    std::fs::create_dir_all(&system)?;
    replace_file(&system.join("ECTFix.u"), package)?;
    let ini = system.join(INI_FILE);
    if !ini.exists() {
        replace_file(&ini, INI_DEFAULT.as_bytes())?;
    }
    replace_file(
        &layer.join(MARKER_FILE),
        b"ect-fix layer: the launcher points m_DefaultRainbowAI at ECTFix.ECTFixAI\n",
    )
}

/// Installs the layer from a compiled package and adds it to a profile (as
/// [`crate::smarttarget::install`] does for its layer). Returns the profile written.
/// Refused while the game runs.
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
    let _lock = crate::launcher::profiles::begin(data)?;
    let mut profile = ModProfile::load(data, base)?;
    if !ModProfile::list(data).iter().any(|n| n == name) {
        crate::launcher::profiles::check_new_name(data, name)
            .map_err(|e| format!("{name:?}: {e}"))?;
    }
    let layer = data.join("mods").join(LAYER);
    let io = |e: std::io::Error| format!("installing {}: {e}", layer.display());
    write_layer(data, &std::fs::read(package).map_err(io)?).map_err(io)?;
    crate::builtin_layers::stamp_installed(data, LAYER).map_err(io)?;
    if name != base {
        profile.title = crate::names::typed(name);
    }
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

    /// The rules of the launcher's RENAME: the file and the folder must work on every system.
    #[test]
    fn a_new_profile_has_a_name_that_no_other_has() {
        let d = tempfile::tempdir().unwrap();
        let package = d.path().join("ECTFix.u");
        std::fs::write(&package, "x").unwrap();
        let data = d.path().join("data");
        for name in ["Campaign", "old."] {
            let p = ModProfile {
                name: name.into(),
                ..ModProfile::vanilla()
            };
            p.save(&data).unwrap();
        }
        for bad in ["Campaign.", "new ", "con", "a:b", "CAMPAIGN", "old"] {
            let e = install(&data, &package, "vanilla", Some(bad));
            assert!(e.is_err(), "{bad}: {e:?}");
        }
        assert_eq!(ModProfile::list(&data), ["vanilla", "Campaign", "old."]);
        assert!(!data.join("mods").exists(), "nothing is installed");
        // Its own name is no new one.
        assert_eq!(install(&data, &package, "old.", None).unwrap(), "old.");
        assert_eq!(
            install(&data, &package, "vanilla", Some("Campaign")).unwrap(),
            "Campaign"
        );
        assert_eq!(
            install(&data, &package, "vanilla", Some("new")).unwrap(),
            "new"
        );
    }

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
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec![],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
        }
        .save(&d)
        .unwrap();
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
        ModProfile {
            name: "sd".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec![],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
        }
        .save(&d)
        .unwrap();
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
