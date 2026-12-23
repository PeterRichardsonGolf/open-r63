//! Keeps the player's profile `user.ini` (in the overlay, never in the game folder) carrying the
//! key bindings the pad layout relies on and the default profile lacks.

use std::path::{Path, PathBuf};

use crate::builtin_layers::read_file;

/// Binds `action` to `key` in the `[Engine.Input]` section, unless the action is already bound
/// to some key or the key is already taken: the player's own choices win. Returns the new text,
/// or `None` when nothing needs to change (no section, action bound, key taken). Line endings
/// are kept.
#[cfg(test)]
pub fn bind_if_free(text: &str, key: &str, action: &str) -> Option<String> {
    bind_if_free_or(text, key, action, &[])
}

/// [`bind_if_free`], where a key bound to one of `replaceable` counts as free too (a binding that does
/// nothing in single player, such as the multiplayer drawing tool).
pub fn bind_if_free_or(text: &str, key: &str, action: &str, replaceable: &[&str]) -> Option<String> {
    let mut inside = false;
    let mut target: Option<usize> = None;
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        } else if inside
            && !line.starts_with("Aliases[")
            && let Some((k, v)) = line.split_once('=')
        {
            if v.trim().eq_ignore_ascii_case(action) {
                return None;
            }
            if k.trim().eq_ignore_ascii_case(key) {
                if !v.trim().is_empty() && !replaceable.iter().any(|r| v.trim().eq_ignore_ascii_case(r)) {
                    return None;
                }
                target = Some(i);
            }
        }
    }
    let i = target?;
    let eol = &lines[i][lines[i].trim_end_matches(['\r', '\n']).len()..];
    let new = format!("{key}={action}{eol}");
    lines[i] = &new;
    Some(lines.concat())
}

/// Moves `action` from key `from` to key `to` in `[Engine.Input]`: only when `from` still holds it and
/// `to` is empty (the player's own binds win). `None` when nothing changes. Line endings are kept.
pub fn move_binding(text: &str, from: &str, to: &str, action: &str) -> Option<String> {
    let mut inside = false;
    let (mut at_from, mut at_to) = (None, None);
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        } else if inside
            && !line.starts_with("Aliases[")
            && let Some((k, v)) = line.split_once('=')
        {
            if k.trim().eq_ignore_ascii_case(from) && v.trim().eq_ignore_ascii_case(action) {
                at_from = Some(i);
            }
            if k.trim().eq_ignore_ascii_case(to) {
                if !v.trim().is_empty() {
                    return None;
                }
                at_to = Some(i);
            }
        }
    }
    let (f, t) = (at_from?, at_to?);
    let eol = |l: &str| l[l.trim_end_matches(['\r', '\n']).len()..].to_string();
    let (nf, nt) = (format!("{from}={}", eol(lines[f])), format!("{to}={action}{}", eol(lines[t])));
    lines[f] = &nf;
    lines[t] = &nt;
    Some(lines.concat())
}

/// [`move_binding`] on the overlay's profile. True when it moved.
pub fn seed_move_binding(game: &Path, layers: &[PathBuf], overlay: &Path, from: &str, to: &str, action: &str) -> std::io::Result<bool> {
    let out = overlay.join("Save").join("Profiles").join("user.ini");
    let source = profile_source(game, layers, overlay, &out);
    let Ok(bytes) = read_file(&source) else {
        return Ok(false);
    };
    let Some(new) = move_binding(&String::from_utf8_lossy(&bytes), from, to, action) else {
        return Ok(false);
    };
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(out, new)?;
    Ok(true)
}

/// Gives `key` in `[Engine.Input]` its game action `to` back where it still holds `from`, an action of
/// ours. `None` when it holds anything else. Line endings are kept.
fn give_back(text: &str, key: &str, from: &str, to: &str) -> Option<String> {
    let mut inside = false;
    let mut changed = false;
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        if line.starts_with('[') {
            inside = line.eq_ignore_ascii_case("[Engine.Input]");
        }
        let held = line
            .split_once('=')
            .is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case(key) && v.trim().eq_ignore_ascii_case(from));
        if inside && held {
            changed = true;
            out.push_str(&format!("{key}={to}{}", &raw[raw.trim_end_matches(['\r', '\n']).len()..]));
        } else {
            out.push_str(raw);
        }
    }
    changed.then_some(out)
}

/// [`give_back`] on the overlay's profile, when there is one. True when it changed.
pub fn seed_give_back(overlay: &Path, key: &str, from: &str, to: &str) -> std::io::Result<bool> {
    let file = overlay.join("Save").join("Profiles").join("user.ini");
    let bytes = match read_file(&file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let Some(new) = give_back(&String::from_utf8_lossy(&bytes), key, from, to) else { return Ok(false) };
    std::fs::write(file, new)?;
    Ok(true)
}

/// Raises the integer option `key` in `[section]` to at least `min`. `None` when it is already
/// there or higher, or the section or key is missing. Line endings are kept.
pub fn raise_int(text: &str, section: &str, key: &str, min: u8) -> Option<String> {
    let mut inside = false;
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut found = None;
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name.eq_ignore_ascii_case(section);
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            let now: u8 = v.trim().parse().ok()?;
            if now >= min {
                return None;
            }
            found = Some(i);
        }
    }
    let i = found?;
    let eol = &lines[i][lines[i].trim_end_matches(['\r', '\n']).len()..];
    let new = format!("{key}={min}{eol}");
    lines[i] = &new;
    Some(lines.concat())
}

/// Sets `key=value` inside `[section]` (names match ignoring case). Only that line changes; the
/// key is added at the end of the section, or the section at the end of the file, when missing.
/// Line endings are kept (a new line uses the file's first line ending, else `\n`).
pub fn with_ini_value(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let eol = match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    };
    let ending = |l: &str| l[l.trim_end_matches(['\r', '\n']).len()..].to_string();
    // Line index of the section's header, the matching key line, and the section's last
    // non-blank line.
    let (mut header, mut found, mut last) = (None, Vec::new(), None);
    let mut inside = false;
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if inside {
                break;
            }
            inside = name.trim().eq_ignore_ascii_case(section);
            if inside {
                header = Some(i);
                last = Some(i);
            }
        } else if inside && !line.is_empty() {
            last = Some(i);
            if let Some((k, _)) = line.split_once('=')
                && k.trim().eq_ignore_ascii_case(key)
            {
                found.push(i);
            }
        }
    }
    if !found.is_empty() {
        for i in found {
            let e = ending(&lines[i]);
            lines[i] = format!("{key}={value}{e}");
        }
    } else if header.is_some() {
        let at = last.unwrap_or(0);
        if !lines[at].ends_with('\n') {
            lines[at].push_str(eol);
        }
        lines.insert(at + 1, format!("{key}={value}{eol}"));
    } else {
        if let Some(l) = lines.last_mut()
            && !l.ends_with('\n')
        {
            l.push_str(eol);
        }
        lines.push(format!("[{section}]{eol}"));
        lines.push(format!("{key}={value}{eol}"));
    }
    lines.concat()
}

/// The file a profile edit starts from: the overlay's own, else the top layer's, else the game's.
fn profile_source(game: &Path, layers: &[PathBuf], _overlay: &Path, out: &Path) -> PathBuf {
    if out.exists() {
        return out.to_path_buf();
    }
    crate::ini_seed::seed_source(game, layers, &["Save", "Profiles", "user.ini"])
        .map_or_else(|| game.join("Save").join("Profiles").join("user.ini"), |(p, _)| p)
}

/// Applies [`raise_int`] to the overlay's profile (started from the game's copy on a first run).
pub fn seed_option_at_least(
    game: &Path,
    layers: &[PathBuf],
    overlay: &Path,
    section: &str,
    key: &str,
    min: u8,
) -> std::io::Result<()> {
    let rel = Path::new("Save").join("Profiles").join("user.ini");
    let out = overlay.join(&rel);
    let source = profile_source(game, layers, overlay, &out);
    let Ok(bytes) = read_file(&source) else {
        return Ok(());
    };
    if let Some(new) = raise_int(&String::from_utf8_lossy(&bytes), section, key, min) {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(out, new)?;
    }
    Ok(())
}

/// Adds the Regroup binding to the overlay's `Save/Profiles/user.ini`. On a first run the file
/// does not exist yet and is started from the game's own copy (read only).
pub fn seed_bindings(
    game: &Path,
    layers: &[PathBuf],
    overlay: &Path,
    key: &str,
    action: &str,
) -> std::io::Result<()> {
    seed_bindings_over(game, layers, overlay, key, action, &[])
}

/// [`seed_bindings`] that also takes a key bound to one of `replaceable`.
pub fn seed_bindings_over(
    game: &Path,
    layers: &[PathBuf],
    overlay: &Path,
    key: &str,
    action: &str,
    replaceable: &[&str],
) -> std::io::Result<()> {
    let rel = Path::new("Save").join("Profiles").join("user.ini");
    let out = overlay.join(&rel);
    let source = profile_source(game, layers, overlay, &out);
    let Ok(bytes) = read_file(&source) else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(&bytes);
    if let Some(new) = bind_if_free_or(&text, key, action, replaceable) {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(out, new)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[DefaultPlayer]\r\n0=ignored\r\n[Engine.Input]\r\nAliases[0]=(Command=\"x\",Alias=\"0\")\r\nW=MoveForward\r\n9=\r\n0=\r\nY=Talk\r\n[Other]\r\n0=\r\n";

    #[test]
    fn binds_the_empty_key_inside_engine_input_only() {
        let out = bind_if_free(INI, "0", "RegroupOnMe").expect("changed");
        assert!(out.contains("\r\n0=RegroupOnMe\r\nY=Talk"));
        assert!(out.contains("[DefaultPlayer]\r\n0=ignored\r\n"), "other sections untouched");
        assert!(out.ends_with("[Other]\r\n0=\r\n"));
        assert_eq!(out.len(), INI.len() + "RegroupOnMe".len());
    }

    #[test]
    fn a_replaceable_binding_counts_as_free() {
        let t = "[Engine.Input]\r\nF4=DrawingTool\r\nF3=VotingMenu\r\n";
        assert_eq!(bind_if_free(t, "F4", "SmartAim"), None, "taken");
        let out = bind_if_free_or(t, "F4", "SmartAim", &["DrawingTool"]).unwrap();
        assert!(out.contains("F4=SmartAim\r\nF3=VotingMenu"), "{out}");
        assert_eq!(bind_if_free_or(t, "F3", "SmartAim", &["DrawingTool"]), None, "another binding is kept");
    }

    const OPTS: &str = "[Other]\r\nAutoTargetSlider=0\r\n[Engine.R6GameOptions]\r\nFoo=1\r\nAutoTargetSlider=0\r\nBar=2\r\n";

    #[test]
    fn raises_the_auto_aim_level_in_its_section_only() {
        let out = raise_int(OPTS, "Engine.R6GameOptions", "AutoTargetSlider", 1).expect("changed");
        assert!(out.contains("[Other]\r\nAutoTargetSlider=0\r\n"), "other section kept");
        assert!(out.contains("AutoTargetSlider=1\r\nBar=2\r\n"));
        assert_eq!(out.len(), OPTS.len());
    }

    #[test]
    fn never_lowers_a_level_or_touches_a_missing_option() {
        let high = OPTS.replace("Slider=0\r\nBar", "Slider=3\r\nBar");
        assert_eq!(raise_int(&high, "Engine.R6GameOptions", "AutoTargetSlider", 1), None);
        assert_eq!(raise_int(OPTS, "Engine.R6GameOptions", "Nope", 1), None);
        assert_eq!(raise_int(OPTS, "Missing", "AutoTargetSlider", 1), None);
        let done = raise_int(OPTS, "Engine.R6GameOptions", "AutoTargetSlider", 2).unwrap();
        assert_eq!(raise_int(&done, "Engine.R6GameOptions", "AutoTargetSlider", 2), None);
    }

    #[test]
    fn leaves_the_player_s_choices_alone() {
        let bound = INI.replace("9=\r\n", "9=RegroupOnMe\r\n");
        assert_eq!(bind_if_free(&bound, "0", "RegroupOnMe"), None, "already on another key");
        let taken = INI.replace("0=\r\nY=", "0=Talk\r\nY=");
        assert_eq!(bind_if_free(&taken, "0", "RegroupOnMe"), None, "key in use");
        let done = bind_if_free(INI, "0", "RegroupOnMe").unwrap();
        assert_eq!(bind_if_free(&done, "0", "RegroupOnMe"), None, "idempotent");
    }

    #[test]
    fn a_profile_without_the_key_or_section_is_not_touched() {
        assert_eq!(bind_if_free("[Engine.Input]\r\nW=MoveForward\r\n", "0", "RegroupOnMe"), None);
        assert_eq!(bind_if_free("[A]\r\nx=1\r\n", "0", "RegroupOnMe"), None);
    }

    #[test]
    fn seeds_from_the_game_copy_and_never_writes_there() {
        let base = std::env::temp_dir().join(format!("rs3-profile-ini-{}", std::process::id()));
        let (game, overlay) = (base.join("game"), base.join("overlay"));
        let prof = game.join("Save").join("Profiles");
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(prof.join("user.ini"), INI).unwrap();
        seed_bindings(&game, &[], &overlay, "0", "RegroupOnMe").unwrap();
        let got = std::fs::read_to_string(overlay.join("Save/Profiles/user.ini")).unwrap();
        assert!(got.contains("0=RegroupOnMe"));
        assert_eq!(std::fs::read_to_string(prof.join("user.ini")).unwrap(), INI);
        // A second start edits nothing.
        seed_bindings(&game, &[], &overlay, "0", "RegroupOnMe").unwrap();
        assert_eq!(
            std::fs::read_to_string(overlay.join("Save/Profiles/user.ini")).unwrap(),
            got
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ini_value_replaces_only_its_line() {
        let t = "[OpenRVS.OpenMods]\r\nForceStartMod=\r\n\r\n[OpenRVS.OpenFOV]\r\nFieldOfView=106\r\n";
        assert_eq!(
            with_ini_value(t, "OpenRVS.OpenMods", "ForceStartMod", "SupplyDrop"),
            "[OpenRVS.OpenMods]\r\nForceStartMod=SupplyDrop\r\n\r\n[OpenRVS.OpenFOV]\r\nFieldOfView=106\r\n"
        );
    }

    #[test]
    fn ini_value_does_not_touch_the_same_key_in_another_section() {
        let t = "[A]\r\nK=1\r\n[b]\r\nk=2\r\n[C]\r\nK=3\r\n";
        assert_eq!(with_ini_value(t, "B", "K", "9"), "[A]\r\nK=1\r\n[b]\r\nK=9\r\n[C]\r\nK=3\r\n");
    }

    #[test]
    fn ini_value_is_added_when_missing() {
        assert_eq!(
            with_ini_value("[OpenRVS.OpenMods]\nA=1\n", "OpenRVS.OpenMods", "ForceStartMod", "SupplyDrop"),
            "[OpenRVS.OpenMods]\nA=1\nForceStartMod=SupplyDrop\n"
        );
        assert_eq!(
            with_ini_value("[X]\nA=1\n[Y]\nB=2\n", "X", "K", "v"),
            "[X]\nA=1\nK=v\n[Y]\nB=2\n"
        );
        assert_eq!(
            with_ini_value("[X]\r\nA=1\r\n", "OpenRVS.OpenMods", "ForceStartMod", "S"),
            "[X]\r\nA=1\r\n[OpenRVS.OpenMods]\r\nForceStartMod=S\r\n"
        );
        assert_eq!(with_ini_value("", "S", "K", "v"), "[S]\nK=v\n");
    }

    #[test]
    fn ini_value_replaces_every_duplicate_in_the_section() {
        let t = "[S]\nK=1\nK=2\n[T]\nK=3\n";
        assert_eq!(with_ini_value(t, "S", "K", "9"), "[S]\nK=9\nK=9\n[T]\nK=3\n");
    }
}
