//! Where the launcher does not update itself, and why, in the player's words.

use std::fs;
use std::path::Path;

use super::{GAME, LAUNCHER, Source, list, previous, program, programs, swap};

/// Folders of Linux that belong to the system or its package manager, also when they can be written.
const SYSTEM: [&str; 9] = [
    "/usr", "/bin", "/sbin", "/lib", "/nix", "/gnu", "/app", "/snap", "/var/lib",
];

/// Whether the launcher `exe` may offer to update itself. `released`: the tag that the build was made for,
/// `running`: its version.
pub fn may_update(
    source: &Source,
    exe: &Path,
    released: Option<&str>,
    running: &str,
) -> Result<(), String> {
    if list::PLATFORM.is_none() {
        return Err("There are no downloads for this system.".into());
    }
    if released != Some(&format!("v{running}")) {
        return Err("This is a development build, and the launcher updates releases only.".into());
    }
    if source.keys().is_empty() {
        return Err("This build has no key to check a new release with.".into());
    }
    may_change(exe)
}

/// The same for the way back, which needs no release and no key.
pub fn may_change(exe: &Path) -> Result<(), String> {
    let Some(folder) = exe.parent().filter(|_| exe.is_absolute()) else {
        return Err("The launcher does not know its own folder.".into());
    };
    let own = program(LAUNCHER);
    if !exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(&*own))
    {
        return Err(format!("The launcher's file has another name than {own}."));
    }
    let ours = |name: &std::ffi::OsStr| [previous::DIR, swap::DIR].iter().any(|d| name == *d);
    if folder.iter().any(ours) {
        return Err(
            "This is the version that was kept beside another one. Copy its files into the folder \
             above, as the README says, and start it there."
                .into(),
        );
    }
    if cfg!(target_os = "linux") && SYSTEM.iter().any(|s| folder.starts_with(s)) {
        return Err(
            "Open-R63 is in a system folder. What installed it there also updates it.".into(),
        );
    }
    if !can_write(folder) {
        return Err(format!(
            "The launcher cannot write in its own folder, {}.",
            folder.display()
        ));
    }
    in_use(&programs::others(folder)).map_or(Ok(()), Err)
}

/// Makes a file, renames it and deletes it: a swap needs all three. Nothing that is there already is touched.
fn can_write(folder: &Path) -> bool {
    let pid = std::process::id();
    let mut names = (0..100).map(|i| folder.join(format!("{}-{pid}-{i}.tmp", swap::DIR)));
    let made = names.find_map(|p| match fs::File::create_new(&p) {
        Ok(_) => Some(Some(p)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
        Err(_) => Some(None),
    });
    let (Some(one), Some(two)) = (made.flatten(), names.find(|p| !swap::is_there(p))) else {
        return false;
    };
    let renamed = fs::rename(&one, &two).is_ok();
    fs::remove_file(if renamed { two } else { one }).is_ok() && renamed
}

/// Why the files cannot be swapped while these programs run.
pub(super) fn in_use(others: &[String]) -> Option<String> {
    let runs = |name: &str| {
        let name = program(name);
        others.iter().any(|o| o.eq_ignore_ascii_case(&name))
    };
    if runs(GAME) {
        Some("A game that was started from this folder is running. Quit it first.".into())
    } else if runs(LAUNCHER) {
        Some("A second launcher from this folder is open. Close it first.".into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(exe: &Path, released: Option<&str>) -> Result<(), String> {
        may_update(
            &Source::of_a_test(1, &[[1; 32]]),
            exe,
            released,
            "1.0.0-pre.2",
        )
    }

    #[test]
    fn each_reason_is_said() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join(program(LAUNCHER));
        let good = Some("v1.0.0-pre.2");
        assert_eq!(ask(&exe, good), Ok(()));
        assert_eq!(
            d.path().read_dir().unwrap().count(),
            0,
            "nothing is left of the try"
        );
        // Files that have the names of the try are the player's.
        let taken = [0, 1, 3].map(|i| {
            let name = format!("{}-{}-{i}.tmp", swap::DIR, std::process::id());
            d.path().join(name)
        });
        for p in &taken {
            fs::write(p, "the player's").unwrap();
        }
        assert_eq!(ask(&exe, good), Ok(()));
        for p in &taken {
            assert_eq!(fs::read_to_string(p).unwrap(), "the player's");
            fs::remove_file(p).unwrap();
        }
        assert_eq!(d.path().read_dir().unwrap().count(), 0);
        for other in [None, Some(""), Some("v1.0.0-pre.1"), Some("1.0.0-pre.2")] {
            assert!(ask(&exe, other).unwrap_err().contains("development build"));
        }
        assert!(
            ask(&d.path().join("Game Launcher"), good)
                .unwrap_err()
                .contains("another name")
        );
        assert!(
            ask(Path::new(&program(LAUNCHER)), good)
                .unwrap_err()
                .contains("own folder")
        );
        for dir in ["open-r63-previous/files", "open-r63-update/old"] {
            let said = ask(&d.path().join(dir).join(program(LAUNCHER)), good);
            assert!(said.unwrap_err().contains("was kept"), "{dir}");
        }
        assert_eq!(may_change(&exe), Ok(()), "without a release");
        let gone = d.path().join("gone").join(program(LAUNCHER));
        assert!(ask(&gone, good).unwrap_err().contains("cannot write"));
        let mut none = Source::of_a_test(1, &[[1; 32]]);
        none.forget_keys();
        let said = may_update(&none, &exe, good, "1.0.0-pre.2");
        assert!(said.unwrap_err().contains("no key"));
        assert!(in_use(&[program(GAME)]).unwrap().contains("A game"));
        assert!(
            in_use(&[program(LAUNCHER)])
                .unwrap()
                .contains("second launcher")
        );
        assert_eq!(in_use(&[]), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_folders_and_folders_without_the_right_to_write() {
        use std::os::unix::fs::PermissionsExt;
        let good = Some("v1.0.0-pre.2");
        for dir in ["/usr/bin", "/usr/local/games", "/app/bin", "/nix/store/x"] {
            let said = ask(&Path::new(dir).join(LAUNCHER), good).unwrap_err();
            assert!(said.contains("system folder"), "{dir}: {said}");
        }
        let d = tempfile::tempdir().unwrap();
        let mode = |m| fs::set_permissions(d.path(), fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        // Root may write everywhere.
        let writes = fs::write(d.path().join("x"), "").is_ok();
        let said = ask(&d.path().join(LAUNCHER), good);
        mode(0o755);
        if !writes {
            assert!(said.unwrap_err().contains("cannot write"));
        }
    }
}
