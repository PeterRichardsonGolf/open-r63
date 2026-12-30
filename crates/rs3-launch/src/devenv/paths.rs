//! Where a player's files live: one folder per user, outside the repo and the game.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use crate::launcher::staging::{self, Staging};
use crate::setup::copy::{GoOn, Links, child_ci, copy_missing_while, dead_link, in_file, write_whole};

/// The player's data folder: `RS3_DATA_DIR`, else the one the player chose in the launcher (see
/// [`choose_data_dir`]), else the usual one: `XDG_DATA_HOME/rs3`, else `APPDATA/rs3` (Windows),
/// else `HOME/.local/share/rs3` (else `.rs3` here, with no home at all).
pub fn data_dir() -> PathBuf {
    chosen_data_dir(|k| std::env::var_os(k))
}

/// The file that names the folder used in place of the usual data folder. It is not in the usual
/// one, which may be one that cannot be written: `XDG_CONFIG_HOME/rs3`, else `LOCALAPPDATA/rs3`
/// (Windows, where the usual one is in `APPDATA`), else `HOME/.config/rs3`.
fn choice_file(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| env(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let config = set("XDG_CONFIG_HOME")
        .or_else(|| set("LOCALAPPDATA"))
        .or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(config.join("rs3").join("data-folder.txt"))
}

/// [`data_dir`] of an environment.
pub fn chosen_data_dir(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let usual = data_dir_from(&env);
    if is_set_by_hand(&env) {
        return usual;
    }
    let chosen = choice_file(&env).and_then(|f| std::fs::read_to_string(f).ok());
    // Only the end of the line, which an editor adds: a folder's name can end in a space.
    let line = |t: String| {
        PathBuf::from(
            t.strip_suffix('\n')
                .map_or(&*t, |t| t.strip_suffix('\r').unwrap_or(t)),
        )
    };
    chosen
        .map(line)
        .filter(|p| p.is_absolute())
        .unwrap_or(usual)
}

/// The player's chosen data folder is not there.
#[derive(Debug, PartialEq, Eq)]
pub struct Absent {
    pub folder: PathBuf,
    /// The file that names it.
    pub choice: PathBuf,
}

/// The message for the player.
impl std::fmt::Display for Absent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Your Open-R63 folder is not there, or it is empty:\n{}\n\nIts drive may not be connected. \
             Nothing was made or changed. Connect the drive and start again. To begin anew with the usual \
             folder, delete this file:\n{}",
            self.folder.display(),
            self.choice.display()
        )
    }
}

/// The data folder that the player chose, when it is not there or has nothing in it (an empty folder
/// can be the place of a drive). A new one in its place would look as if all saves were gone, so
/// ask this before anything is written.
pub fn absent_data_dir() -> Option<Absent> {
    absent_data_dir_from(|k| std::env::var_os(k))
}

/// [`absent_data_dir`] of an environment.
pub fn absent_data_dir_from(env: impl Fn(&str) -> Option<OsString>) -> Option<Absent> {
    let folder = chosen_data_dir(&env);
    if is_set_by_hand(&env) || folder == data_dir_from(&env) {
        return None;
    }
    let there = match std::fs::read_dir(&folder) {
        Ok(mut files) => files.next().is_some(),
        // Another message is for that.
        Err(e) => e.kind() == io::ErrorKind::PermissionDenied,
    };
    let choice = choice_file(&env)?;
    (!there).then_some(Absent { folder, choice })
}

fn is_set_by_hand(env: impl Fn(&str) -> Option<OsString>) -> bool {
    env("RS3_DATA_DIR").is_some_and(|v| !v.is_empty())
}

/// From now on the data folder is `dir`, for the launcher and for `rs3`. What is in the old one
/// stays there. `RS3_DATA_DIR` has the last word, so with it this is refused.
pub fn choose_data_dir(dir: &Path) -> Result<(), NotChosen> {
    choose_data_dir_from(dir, |k| std::env::var_os(k))
}

/// Why another data folder could not be chosen.
#[derive(Debug)]
pub struct NotChosen {
    /// The folder of settings that the choice is kept in, when that is what could not be written.
    pub settings: Option<PathBuf>,
    pub error: io::Error,
}

/// Whether [`choose_data_dir`] can be used.
pub fn can_choose_data_dir() -> bool {
    can_choose_data_dir_from(|k| std::env::var_os(k))
}

/// [`can_choose_data_dir`] of an environment.
pub fn can_choose_data_dir_from(env: impl Fn(&str) -> Option<OsString>) -> bool {
    !is_set_by_hand(&env) && choice_file(env).is_some()
}

/// How the player goes on with a copy of the data folder in another place, when no launcher can be
/// opened to choose it: what to change, as the end of a sentence.
pub fn how_to_use_a_copy() -> String {
    how_to_use_a_copy_from(|k| std::env::var_os(k))
}

/// [`how_to_use_a_copy`] of an environment.
fn how_to_use_a_copy_from(env: impl Fn(&str) -> Option<OsString>) -> String {
    match choice_file(&env).filter(|_| !is_set_by_hand(&env)) {
        Some(file) => format!(
            "write the full path of the copy, and nothing else, into the file {} (make the file if \
             it is not there)",
            file.display()
        ),
        None => "set RS3_DATA_DIR to the full path of the copy".into(),
    }
}

/// [`choose_data_dir`] of an environment.
pub fn choose_data_dir_from(dir: &Path, env: impl Fn(&str) -> Option<OsString>) -> Result<(), NotChosen> {
    let no = |why: &str| NotChosen { settings: None, error: io::Error::other(why) };
    if is_set_by_hand(&env) {
        return Err(no("RS3_DATA_DIR names the folder"));
    }
    let name = dir.to_str().filter(|n| dir.is_absolute() && !n.contains('\n'));
    let name = name.ok_or_else(|| no("the folder's name cannot be written down"))?;
    let file = choice_file(&env).ok_or_else(|| no("there is no home folder to write it down in"))?;
    let folder = file.parent().unwrap_or(&file);
    std::fs::create_dir_all(folder)
        .and_then(|()| write_whole(&file, name.as_bytes()))
        .map_err(|error| NotChosen { settings: Some(folder.to_path_buf()), error })
}

/// The data folder of an environment, without what the player chose.
pub fn data_dir_from(env: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = set("RS3_DATA_DIR") {
        return d;
    }
    if let Some(x) = set("XDG_DATA_HOME") {
        return x.join("rs3");
    }
    if let Some(a) = set("APPDATA") {
        return a.join("rs3");
    }
    match set("HOME") {
        Some(h) => h.join(".local/share/rs3"),
        None => PathBuf::from(".rs3"),
    }
}

/// The folders a player keeps (saved plans and profiles, screenshots).
const KEPT: [&str; 2] = ["Save", "ScreenShots"];

/// In an overlay: the old folders whose saves it has got, one on each line.
const MOVED: &str = ".old-saves-moved";

/// What [`migrate_legacy`] did. Paths as they are in both folders, such as `Save/Profiles/user.ini`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OldSaves {
    pub moved: Vec<PathBuf>,
    /// They stay where they were: the overlay has files of its own by these names, and those win.
    pub kept: Vec<PathBuf>,
}

impl OldSaves {
    /// So many files are named in [`Self::notice`].
    pub const NAMED: usize = 5;

    /// What to tell the player about the files that stayed in the old folder `old`.
    pub fn notice(&self, old: &Path) -> Option<String> {
        if self.kept.is_empty() {
            return None;
        }
        let old = std::path::absolute(old).unwrap_or_else(|_| old.to_path_buf());
        let named: Vec<_> = self.kept.iter().take(Self::NAMED).map(|p| p.display().to_string()).collect();
        let more = match self.kept.len() - named.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        Some(format!(
            "Some of your old files were not moved, because Open-R63 has files of yours by the same names \
             already, and uses those: {}{more}. The old ones are still in {}",
            named.join(", "),
            old.display()
        ))
    }
}

/// Copies the saves (and screenshots) of the old in-repo overlay `legacy` into `overlay`, with all that
/// links in them lead to. No file of `overlay` is replaced, and `legacy` is left as it was. It is done
/// once for each `legacy`: what the player deletes later does not come back. After an error the next
/// call is another try. A new `overlay` is only there when all of it is, so the caller makes none
/// after an error either.
pub fn migrate_legacy(legacy: &Path, overlay: &Path) -> io::Result<OldSaves> {
    migrate_legacy_while(legacy, overlay, &mut || Ok(()))
}

/// [`migrate_legacy`] that can be stopped.
pub(crate) fn migrate_legacy_while(
    legacy: &Path,
    overlay: &Path,
    go_on: &mut GoOn<'_>,
) -> io::Result<OldSaves> {
    if legacy.symlink_metadata().is_err() {
        return Ok(OldSaves::default());
    }
    let done = overlay.join(MOVED);
    let mut from = match std::fs::read_to_string(&done) {
        // Any other error does not mean that nothing was moved.
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(in_file(&done, e)),
        text => text.unwrap_or_default(),
    };
    let name = std::path::absolute(legacy)?.to_string_lossy().into_owned();
    if from.lines().any(|line| line == name) {
        return Ok(OldSaves::default());
    }
    if !from.is_empty() && !from.ends_with('\n') {
        from.push('\n');
    }
    from.push_str(&name);
    from.push('\n');
    let folders = kept_in(legacy)?;
    if folders.is_empty() {
        return Ok(OldSaves::default());
    }
    if overlay.exists() {
        if overlay.canonicalize()? == legacy.canonicalize()? {
            return Ok(OldSaves::default());
        }
        let moved = move_into(&folders, overlay, go_on)?;
        write_whole(&done, from.as_bytes())?;
        return Ok(moved);
    }
    // Under another name until all of it is there.
    let parent = overlay.parent().unwrap_or(Path::new("."));
    let name = overlay.file_name().unwrap_or_default().to_string_lossy();
    let name = format!(".{name}.moving");
    for left in staging::left_in(parent) {
        if left.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&name)) {
            let _ = staging::delete(&left);
        }
    }
    let part = Staging::make(parent, &name)?;
    let moved = move_into(&folders, part.path(), go_on)?;
    write_whole(&part.path().join(MOVED), from.as_bytes())?;
    part.publish(overlay)?;
    Ok(moved)
}

/// The [`KEPT`] folders in `legacy`, in any case: the game makes them as the game folder has them. Linux
/// can have two that differ in nothing else; the usual name comes first, and so its files win.
fn kept_in(legacy: &Path) -> io::Result<Vec<(&'static str, PathBuf)>> {
    // A link that leads nowhere is not the same as no saves.
    if let Some(dead) = dead_link(legacy, true) {
        return Err(dead);
    }
    let mut out = Vec::new();
    if !legacy.is_dir() {
        return Ok(out);
    }
    let mut items = std::fs::read_dir(legacy)
        .and_then(|items| items.map(|e| Ok(e?.path())).collect::<io::Result<Vec<_>>>())
        .map_err(|e| in_file(legacy, e))?;
    items.sort();
    for name in KEPT {
        let is_it = |p: &&PathBuf| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name));
        let mut found: Vec<_> = items.iter().filter(is_it).collect();
        found.sort_by_key(|p| **p != legacy.join(name));
        for at in found {
            if let Some(dead) = dead_link(at, true) {
                return Err(dead);
            }
            if at.is_dir() {
                out.push((name, at.clone()));
            }
        }
    }
    Ok(out)
}

/// Copies what `overlay` does not have.
fn move_into(folders: &[(&str, PathBuf)], overlay: &Path, go_on: &mut GoOn<'_>) -> io::Result<OldSaves> {
    let mut out = OldSaves::default();
    for (name, from) in folders {
        let to = child_ci(overlay, name).unwrap_or_else(|| overlay.join(name));
        let report = copy_missing_while(from, &to, overlay, Links::Follow, go_on)?;
        let short = |p: PathBuf| p.strip_prefix(overlay).map(Path::to_path_buf).unwrap_or(p);
        out.moved.extend(report.copied.into_iter().map(short));
        let kept: Vec<_> = report.skipped_existing.into_iter().map(short).filter(|p| !out.kept.contains(p)).collect();
        out.kept.extend(kept);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder's name can end in a space, but not on Windows. The line may have an end, from an
    /// editor.
    #[test]
    fn a_chosen_folder_is_read_back_as_it_is_named() {
        let d = tempfile::tempdir().unwrap();
        let env = |k: &str| (k == "XDG_CONFIG_HOME").then(|| d.path().as_os_str().to_owned());
        let dir = d.path().join(if cfg!(windows) { " my games" } else { " my games " });
        choose_data_dir_from(&dir, env).unwrap();
        assert_eq!(chosen_data_dir(env), dir);
        for end in ["\n", "\r\n"] {
            let file = d.path().join("rs3/data-folder.txt");
            std::fs::write(file, format!("{}{end}", dir.display())).unwrap();
            assert_eq!(chosen_data_dir(env), dir, "{end:?}");
        }
    }

    #[test]
    fn the_way_to_a_copy_names_what_decides() {
        let env = |by_hand: bool| {
            move |k: &str| match k {
                "XDG_CONFIG_HOME" => std::env::temp_dir().join("conf").into_os_string().into(),
                "RS3_DATA_DIR" if by_hand => Some("/by/hand".into()),
                _ => None,
            }
        };
        let file = std::env::temp_dir().join("conf/rs3/data-folder.txt");
        let how = how_to_use_a_copy_from(env(false));
        assert!(crate::test_fs::names(&how, &file), "{how}");
        assert!(!how.contains("RS3_DATA_DIR"), "{how}");
        for how in [
            how_to_use_a_copy_from(env(true)),
            how_to_use_a_copy_from(|_| None),
        ] {
            assert!(how.starts_with("set RS3_DATA_DIR"), "{how}");
        }
        // Doing what it says works.
        let d = tempfile::tempdir().unwrap();
        let env = |k: &str| (k == "XDG_CONFIG_HOME").then(|| d.path().as_os_str().to_owned());
        std::fs::create_dir(d.path().join("rs3")).unwrap();
        let copy = if cfg!(windows) { "C:/a/copy" } else { "/a/copy" };
        std::fs::write(choice_file(env).unwrap(), copy).unwrap();
        assert_eq!(chosen_data_dir(env), Path::new(copy));
    }

    #[test]
    fn a_migration_that_fails_half_way_is_made_again() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        for name in ["a", "b", "c"] {
            std::fs::create_dir_all(legacy.join("Save/Plan")).unwrap();
            std::fs::write(legacy.join(format!("Save/Plan/{name}.pln")), name).unwrap();
        }
        // What a link to a folder leads to is the player's too.
        std::fs::create_dir_all(d.path().join("elsewhere/deep")).unwrap();
        std::fs::write(d.path().join("elsewhere/deep/far.pln"), "far").unwrap();
        crate::test_fs::link_dir(&d.path().join("elsewhere"), &legacy.join("Save/link"));
        for name in ["a", "b", "c"] {
            // What a run that was cut short left.
            let mut left = Staging::make(&d.path().join("data"), ".overlay.moving").unwrap();
            left.keep();
            std::fs::create_dir_all(left.path().join("Save/Plan/old")).unwrap();
            crate::test_fs::unreadable(&legacy.join(format!("Save/Plan/{name}.pln")), || {
                assert!(migrate_legacy(&legacy, &overlay).is_err());
                assert!(!overlay.exists(), "or the next start takes it for done");
            });
        }
        assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
        assert_eq!(std::fs::read_dir(overlay.join("Save/Plan")).unwrap().count(), 3);
        // A folder of its own, that does not need the other place any more.
        assert!(overlay.join("Save/link").symlink_metadata().unwrap().is_dir());
        assert_eq!(std::fs::read_to_string(overlay.join("Save/link/deep/far.pln")).unwrap(), "far");
        assert!(d.path().join("elsewhere/deep/far.pln").is_file());
        assert_eq!(std::fs::read_dir(d.path().join("data")).unwrap().count(), 1);
    }

    /// It may lead to a drive that is not connected, so it is not passed over: neither one among the
    /// saves nor one in the place of a whole folder.
    #[test]
    fn a_dead_link_stops_the_migration_and_is_named() {
        for (at, connect) in [
            ("Save/link", true),
            ("Save/link", false),
            ("ScreenShots", true),
            ("ScreenShots", false),
            ("Save", true),
            ("", true),
        ] {
            let d = tempfile::tempdir().unwrap();
            let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
            let (to, link) = (d.path().join("other drive"), legacy.join(at));
            let link = if at.is_empty() { legacy.clone() } else { link };
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            if at.contains('S') && at != "Save" {
                std::fs::create_dir_all(legacy.join("Save")).unwrap();
                std::fs::write(legacy.join("Save/a.pln"), "a").unwrap();
            }
            std::fs::create_dir(&to).unwrap();
            crate::test_fs::link_dir(&to, &link);
            std::fs::remove_dir(&to).unwrap();
            let said = migrate_legacy(&legacy, &overlay).expect_err(at).to_string();
            assert!(crate::test_fs::names(&said, &link) && said.contains("other drive"), "{said}");
            // Never the whole folder of the saves.
            let (delete, rename) = (said.contains("delete the link"), said.contains("another name"));
            assert_eq!((delete, rename), (at == "Save/link", at != "Save/link"), "{said}");
            assert!(!overlay.exists() && link.symlink_metadata().is_ok());
            // Either way that it names works.
            if connect {
                let far = if at.is_empty() { "Save/far.pln" } else { "far.pln" };
                std::fs::create_dir_all(to.join(far).parent().unwrap()).unwrap();
                std::fs::write(to.join(far), "far").unwrap();
                assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
                assert_eq!(std::fs::read_to_string(overlay.join(at).join(far)).unwrap(), "far", "{at}");
            } else {
                crate::test_fs::unlink_dir(&link);
                assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
                assert!(!overlay.join(at).exists());
            }
            if legacy.join("Save/a.pln").exists() {
                assert_eq!(std::fs::read_to_string(overlay.join("Save/a.pln")).unwrap(), "a");
            }
        }
    }

    /// Links that lead back to where they are, or to a folder around the new one, have no end.
    #[test]
    fn a_link_that_leads_round_in_a_circle_stops_the_migration_and_is_named() {
        // The folder it leads to, and whether it closes the circle by itself.
        for to in ["legacy/Save/Plan", "legacy/Save", "legacy", "", "data", "round"] {
            let d = tempfile::tempdir().unwrap();
            let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
            for dir in ["legacy/Save/Plan", "data", "round"] {
                std::fs::create_dir_all(d.path().join(dir)).unwrap();
            }
            std::fs::write(legacy.join("Save/a.pln"), "a").unwrap();
            // The way back out of a folder that is no circle by itself.
            crate::test_fs::link_dir(&legacy.join("Save"), &d.path().join("round/back"));
            let link = legacy.join("Save/Plan/link");
            crate::test_fs::link_dir(&d.path().join(to), &link);
            let said = migrate_legacy(&legacy, &overlay).expect_err(to).to_string();
            let named = if to == "round" { link.join("back") } else { link.clone() };
            assert!(crate::test_fs::names(&said, &named), "{to}: {said}");
            assert!(said.contains("Delete the link"), "{to}: {said}");
            assert!(!overlay.exists());
            assert_eq!(std::fs::read_dir(d.path().join("data")).unwrap().count(), 0, "{to}");
            crate::test_fs::unlink_dir(&link);
            assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
            assert_eq!(std::fs::read_to_string(overlay.join("Save/a.pln")).unwrap(), "a");
        }
    }

    /// Two links to one folder are no circle.
    #[test]
    fn a_folder_that_two_links_lead_to_is_copied_for_each() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        std::fs::create_dir_all(legacy.join("Save/Plan")).unwrap();
        std::fs::write(legacy.join("Save/Plan/a.pln"), "a").unwrap();
        for link in ["Save/one", "Save/two"] {
            crate::test_fs::link_dir(&legacy.join("Save/Plan"), &legacy.join(link));
        }
        assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
        for dir in ["Plan", "one", "two"] {
            let copy = overlay.join("Save").join(dir).join("a.pln");
            assert_eq!(std::fs::read_to_string(copy).unwrap(), "a", "{dir}");
        }
    }

    /// The plain game or a mod was played before the old saves were seen.
    #[test]
    fn old_saves_fill_the_gaps_of_an_overlay_once_and_replace_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        let put = |root: &Path, rel: &str, text: &str| {
            std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
            std::fs::write(root.join(rel), text).unwrap();
        };
        let read = |root: &Path, rel: &str| std::fs::read_to_string(root.join(rel)).unwrap();
        for (rel, text) in [
            ("Save/Profiles/user.ini", "old"),
            ("Save/Plan/both.pln", "same"),
            ("Save/Plan/old.pln", "old"),
            ("ScreenShots/1.png", "old"),
        ] {
            put(&legacy, rel, text);
        }
        put(&overlay, ".last-played", "");
        // The game reads names in any case.
        put(&overlay, "save/profiles/USER.INI", "new");
        put(&overlay, "save/Plan/both.pln", "same");
        put(&overlay, "save/Plan/new.pln", "new");
        // A try that fails in the middle is no move.
        crate::test_fs::unreadable(&legacy.join("ScreenShots/1.png"), || {
            assert!(migrate_legacy(&legacy, &overlay).is_err());
            std::fs::remove_file(overlay.join("save/Plan/old.pln")).unwrap();
        });
        let done = migrate_legacy(&legacy, &overlay).unwrap();
        let same = |a: &[PathBuf], b: &[&str]| {
            let low = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
            assert_eq!(a.iter().map(|p| low(p)).collect::<Vec<_>>(), b);
        };
        same(&done.moved, &["save/plan/old.pln", "screenshots/1.png"]);
        same(&done.kept, &["save/profiles/user.ini"]);
        assert_eq!(read(&overlay, "save/profiles/USER.INI"), "new");
        assert_eq!(read(&legacy, "Save/Profiles/user.ini"), "old");
        for (rel, text) in [("old", "old"), ("both", "same"), ("new", "new")] {
            assert_eq!(read(&overlay, &format!("save/Plan/{rel}.pln")), text);
        }
        // Once: a plan that the player deletes stays deleted, and nothing is named again.
        std::fs::remove_file(overlay.join("save/Plan/old.pln")).unwrap();
        assert_eq!(migrate_legacy(&legacy, &overlay).unwrap(), OldSaves::default());
        assert!(!overlay.join("save/Plan/old.pln").exists());
        // Another old folder is another matter.
        let other = d.path().join("other");
        put(&other, "Save/Plan/other.pln", "other");
        same(&migrate_legacy(&other, &overlay).unwrap().moved, &["save/plan/other.pln"]);
        assert_eq!(migrate_legacy(&legacy, &overlay).unwrap(), OldSaves::default());
    }

    #[test]
    fn a_plan_deleted_after_the_first_move_stays_deleted_and_an_old_link_can_go_dead() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        std::fs::create_dir_all(legacy.join("Save")).unwrap();
        std::fs::write(legacy.join("Save/a.pln"), "a").unwrap();
        assert!(!migrate_legacy(&legacy, &overlay).unwrap().moved.is_empty());
        std::fs::remove_file(overlay.join("Save/a.pln")).unwrap();
        std::fs::create_dir(d.path().join("drive")).unwrap();
        crate::test_fs::link_dir(&d.path().join("drive"), &legacy.join("ScreenShots"));
        std::fs::remove_dir(d.path().join("drive")).unwrap();
        assert_eq!(migrate_legacy(&legacy, &overlay).unwrap(), OldSaves::default());
        assert!(!overlay.join("Save/a.pln").exists());
    }

    /// `RS3_DATA_DIR=.run` makes them one folder, and a link can.
    #[test]
    fn an_old_folder_that_is_the_overlay_itself_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let overlay = d.path().join("overlay");
        std::fs::create_dir_all(overlay.join("Save")).unwrap();
        std::fs::write(overlay.join("Save/a.pln"), "a").unwrap();
        crate::test_fs::link_dir(&overlay, &d.path().join("old"));
        for legacy in [overlay.clone(), d.path().join("old")] {
            assert_eq!(migrate_legacy(&legacy, &overlay).unwrap(), OldSaves::default());
        }
        assert_eq!(std::fs::read_dir(&overlay).unwrap().count(), 1);
    }

    /// Nobody is told to delete a folder of saves.
    #[test]
    fn a_new_folder_inside_the_saves_is_refused_without_a_word_of_deleting() {
        for linked in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let legacy = d.path().join("legacy");
            let saves = if linked { d.path().join("drive/saves") } else { legacy.join("Save") };
            std::fs::create_dir_all(&saves).unwrap();
            std::fs::write(saves.join("a.pln"), "a").unwrap();
            if linked {
                std::fs::create_dir_all(&legacy).unwrap();
                crate::test_fs::link_dir(&saves, &legacy.join("Save"));
            }
            let said = migrate_legacy(&legacy, &saves.join("data/overlay")).unwrap_err().to_string();
            assert!(said.contains("lies inside") && !said.to_lowercase().contains("delete"), "{said}");
            assert!(legacy.join("Save/a.pln").is_file());
        }
    }

    #[test]
    fn screenshots_without_saves_are_moved_too() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        std::fs::create_dir_all(legacy.join("ScreenShots")).unwrap();
        std::fs::write(legacy.join("ScreenShots/1.png"), "1").unwrap();
        assert_eq!(migrate_legacy(&legacy, &overlay).unwrap().moved, [Path::new("ScreenShots").join("1.png")]);
        assert!(overlay.join("ScreenShots/1.png").is_file());
    }

    #[test]
    fn the_player_can_choose_another_data_folder() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        // On Linux, with the folders named one by one, and on Windows.
        type System<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str);
        let systems: [System<'_>; 3] = [
            (&[("HOME", "")], ".local/share/rs3", ".config"),
            (&[("HOME", ""), ("XDG_DATA_HOME", "data"), ("XDG_CONFIG_HOME", "conf")], "data/rs3", "conf"),
            (&[("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")], "Roaming/rs3", "Local"),
        ];
        for (vars, usual, config) in systems {
            let env = |k: &str| {
                vars.iter().find(|(n, _)| *n == k).map(|(_, dir)| home.join(dir).into_os_string())
            };
            let (usual, other) = (home.join(usual), d.path().join("Big drive/Open-R63"));
            // The usual folder cannot be made: a file is in its place.
            std::fs::create_dir_all(usual.parent().unwrap()).unwrap();
            std::fs::write(&usual, "").unwrap();
            assert_eq!(chosen_data_dir(env), usual);
            choose_data_dir_from(&other, env).unwrap();
            assert_eq!(chosen_data_dir(env), other, "also when its drive is not there");
            let _ = std::fs::remove_dir_all(&other);
            let absent = absent_data_dir_from(env).expect("the folder is not there");
            assert_eq!(
                absent,
                Absent {
                    folder: other.clone(),
                    choice: home.join(config).join("rs3/data-folder.txt")
                }
            );
            std::fs::create_dir_all(&other).unwrap();
            assert!(absent_data_dir_from(env).is_some(), "the place of a drive");
            std::fs::write(other.join("launcher.lock"), "").unwrap();
            assert_eq!(absent_data_dir_from(env), None);
            std::fs::remove_dir_all(&other).unwrap();
            assert!(choose_data_dir_from(Path::new("not/absolute"), env).is_err());
            assert_eq!(chosen_data_dir(env), other);
            // RS3_DATA_DIR has the last word.
            let by_hand = |k: &str| if k == "RS3_DATA_DIR" { Some("/by/hand".into()) } else { env(k) };
            assert_eq!(chosen_data_dir(by_hand), Path::new("/by/hand"));
            assert_eq!(absent_data_dir_from(by_hand), None);
            assert!(choose_data_dir_from(&other, by_hand).is_err());
            // A file that says nothing useful is no choice.
            std::fs::write(home.join(config).join("rs3/data-folder.txt"), "\n").unwrap();
            assert_eq!(chosen_data_dir(env), usual);
            assert_eq!(
                absent_data_dir_from(env),
                None,
                "the usual one is made when it is not there"
            );
        }
        assert!(choose_data_dir_from(&home, |_| None).is_err());
    }

    /// The game makes the folders as the game folder has them.
    #[test]
    fn old_folders_are_found_in_any_case() {
        for (save, shots) in [("save", "screenshots"), ("SAVE", "ScreenShots"), ("Save", "Screenshots")] {
            let d = tempfile::tempdir().unwrap();
            let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
            for (dir, file) in [(save, "a.pln"), (shots, "1.png")] {
                std::fs::create_dir_all(legacy.join(dir)).unwrap();
                std::fs::write(legacy.join(dir).join(file), file).unwrap();
            }
            let moved = migrate_legacy(&legacy, &overlay).unwrap().moved;
            assert_eq!(moved, ["Save/a.pln", "ScreenShots/1.png"].map(PathBuf::from), "{save} {shots}");
            assert_eq!(std::fs::read_to_string(overlay.join("Save/a.pln")).unwrap(), "a.pln");
        }
    }

    #[test]
    fn a_dead_link_in_another_case_stops_the_move_too() {
        for name in ["save", "screenshots"] {
            let d = tempfile::tempdir().unwrap();
            let (legacy, gone) = (d.path().join("legacy"), d.path().join("gone"));
            std::fs::create_dir_all(&legacy).unwrap();
            std::fs::create_dir(&gone).unwrap();
            crate::test_fs::link_dir(&gone, &legacy.join(name));
            std::fs::remove_dir(&gone).unwrap();
            let e = migrate_legacy(&legacy, &d.path().join("overlay")).unwrap_err().to_string();
            assert!(crate::test_fs::names(&e, &legacy.join(name)), "{e}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn two_old_folders_that_differ_in_case_only_are_both_moved() {
        let d = tempfile::tempdir().unwrap();
        let (legacy, overlay) = (d.path().join("legacy"), d.path().join("data/overlay"));
        for (file, text) in [("SAVE/a.pln", "other"), ("SAVE/b.pln", "b"), ("Save/a.pln", "usual")] {
            std::fs::create_dir_all(legacy.join(file).parent().unwrap()).unwrap();
            std::fs::write(legacy.join(file), text).unwrap();
        }
        let old = migrate_legacy(&legacy, &overlay).unwrap();
        assert_eq!(old.kept, [Path::new("Save/a.pln")]);
        assert_eq!(std::fs::read_to_string(overlay.join("Save/a.pln")).unwrap(), "usual");
        assert_eq!(std::fs::read_to_string(overlay.join("Save/b.pln")).unwrap(), "b");
    }

    /// The list of the old folders that are done.
    #[test]
    fn a_list_that_cannot_be_read_is_no_empty_one_and_a_missing_line_end_spoils_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (one, two, overlay) = (d.path().join("one"), d.path().join("two"), d.path().join("overlay"));
        for legacy in [&one, &two] {
            std::fs::create_dir_all(legacy.join("Save")).unwrap();
            std::fs::write(legacy.join("Save/a.pln"), "a").unwrap();
        }
        assert_eq!(migrate_legacy(&one, &overlay).unwrap().moved.len(), 1);
        let (plan, list) = (overlay.join("Save/a.pln"), overlay.join(MOVED));
        std::fs::remove_file(&plan).unwrap();
        let text = std::fs::read_to_string(&list).unwrap();
        crate::test_fs::unreadable(&list, || {
            let e = migrate_legacy(&one, &overlay).unwrap_err().to_string();
            assert!(crate::test_fs::names(&e, &list), "{e}");
            assert!(!plan.exists(), "the player deleted it");
            // Somebody without old saves is not concerned.
            assert_eq!(migrate_legacy(&d.path().join("none"), &overlay).unwrap(), OldSaves::default());
        });
        assert_eq!(std::fs::read_to_string(&list).unwrap(), text);
        std::fs::write(&list, text.trim_end()).unwrap();
        assert_eq!(migrate_legacy(&two, &overlay).unwrap().moved.len(), 1);
        std::fs::remove_file(&plan).unwrap();
        for legacy in [&one, &two] {
            assert_eq!(migrate_legacy(legacy, &overlay).unwrap(), OldSaves::default(), "it is done once");
        }
    }
}
