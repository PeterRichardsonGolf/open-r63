//! The one version that is kept after an update: the files that it replaced, in [`DIR`] beside the programs,
//! with a list of what they are. Going back to it is a swap like an update, from here and not from the network.
//! What the swap replaces is kept in turn, so there is always one, and the way is open in both directions.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};

use super::swap::{self, Disk, is_good, is_there};
use super::{Failure, GAME, LAUNCHER, Stop, file_trouble, kept, program, stopped, unpack};
use crate::setup::copy::write_whole;
use crate::setup::releases::parse_tag;

/// The folder of the version that is kept, in the program folder.
pub const DIR: &str = "open-r63-previous";
/// In it: the files by their names, and the list of them.
pub const FILES: &str = "files";
const LIST: &str = "previous.json";

/// An older version reads what a newer one wrote, so this stays. More fields can be added.
const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    format: u32,
    version: String,
    /// The version that replaced it: only beside that one do these files make a whole version.
    beside: String,
    files: Vec<KeptFile>,
    /// What that version added: files, and folders for them.
    added: Vec<String>,
    made: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeptFile {
    name: String,
    size: u64,
    sha256: String,
}

/// What a swap replaced.
pub(super) struct Replaced {
    pub version: String,
    pub beside: String,
    pub files: Vec<String>,
    pub added: Vec<String>,
    pub made: Vec<String>,
}

fn read(folder: &Path) -> Option<Kept> {
    let text = fs::read(folder.join(DIR).join(LIST)).ok()?;
    let k: Kept = serde_json::from_slice(&text).ok()?;
    // The file could be anybody's: no name in it leads out of the folder.
    let names = k.files.iter().map(|f| &f.name);
    let good = names.chain(&k.added).chain(&k.made).all(|n| is_good(n));
    let programs = [LAUNCHER, GAME].map(program);
    let both = programs
        .iter()
        .all(|p| k.files.iter().any(|f| f.name == *p));
    (k.format == FORMAT && good && both).then_some(k)
}

fn is_whole(folder: &Path, k: &Kept) -> bool {
    let files = folder.join(DIR).join(FILES);
    k.files.iter().all(|f| {
        let there = files.join(&f.name).symlink_metadata();
        there.is_ok_and(|m| m.is_file() && m.len() == f.size)
    })
}

/// What is known of other versions in the program folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Previous {
    /// The version that is kept and whole.
    pub kept: Option<String>,
    /// A newer version, from which the player went back to this one.
    pub left: Option<String>,
}

/// Looks for the version that is kept beside `running`.
pub fn look(folder: &Path, running: &str) -> Previous {
    let none = Previous::default();
    let Some(k) = read(folder) else { return none };
    let newer = |v: &str| parse_tag(v) > parse_tag(running);
    if k.beside == running {
        Previous {
            left: Some(k.version.clone()).filter(|v| newer(v)),
            kept: is_whole(folder, &k).then_some(k.version),
        }
    } else if k.version == running {
        // The player copied the files back by hand.
        Previous {
            left: Some(k.beside).filter(|v| newer(v)),
            ..none
        }
    } else {
        none
    }
}

/// Keeps the files that a swap replaced, in the place of the version that was kept before. It can be cut short at
/// any point and called again; a swap that did not keep whole files leaves nothing.
pub(super) fn keep(disk: &Disk, folder: &Path, r: &Replaced) -> io::Result<()> {
    let (work, dir) = (folder.join(swap::DIR), folder.join(DIR));
    let (old, list) = (work.join(swap::OLD), work.join(LIST));
    if is_there(&old) {
        let mut files = Vec::new();
        for name in &r.files {
            // A file that is gone, or a link of the player's to somewhere else.
            let from = old.join(name);
            if !from.symlink_metadata().is_ok_and(|m| m.is_file()) {
                return Ok(());
            }
            let (size, sha256) = sum(&mut File::open(&from)?, &mut io::sink())?;
            files.push(KeptFile {
                name: name.clone(),
                size,
                sha256,
            });
        }
        let k = Kept {
            format: FORMAT,
            version: r.version.clone(),
            beside: r.beside.clone(),
            files,
            added: r.added.clone(),
            made: r.made.clone(),
        };
        disk.step()?;
        write_whole(
            &list,
            &serde_json::to_vec_pretty(&k).map_err(io::Error::other)?,
        )?;
        // Without its list the version before is none any more.
        disk.step()?;
        unless_gone(fs::remove_file(dir.join(LIST)))?;
        disk.step()?;
        unless_gone(fs::remove_dir_all(&dir))?;
        fs::create_dir(&dir)?;
        swap::write_note(&dir, FILES, &r.version, &r.beside);
        disk.rename(&old, &dir.join(FILES))?;
    }
    if is_there(&list) {
        disk.rename(&list, &dir.join(LIST))?;
        swap::flush_dir(&dir);
        swap::flush_dir(folder);
    }
    Ok(())
}

fn unless_gone(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Copies one file into another, and says how large it is and its SHA-256.
fn sum(from: &mut File, to: &mut dyn io::Write) -> io::Result<(u64, String)> {
    let (mut sum, mut size) = (Context::new(&SHA256), 0);
    let mut bytes = vec![0; 256 * 1024];
    loop {
        let n = match from.read(&mut bytes) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        size += n as u64;
        sum.update(&bytes[..n]);
        to.write_all(&bytes[..n])?;
    }
    let hex = |b: &u8| format!("{b:02x}");
    Ok((size, sum.finish().as_ref().iter().map(hex).collect()))
}

/// A copy of the version that is kept, to be swapped in.
#[derive(Debug)]
pub(super) struct Ready {
    pub files: Vec<unpack::File>,
    /// Files of the running version that the kept one does not have.
    pub removes: Vec<String>,
    /// Folders that are empty without them.
    pub leaves: Vec<String>,
}

/// How many bytes are kept of the version `to`, when it is kept beside `running`.
pub(super) fn size(folder: &Path, running: &str, to: &str) -> Result<u64, Failure> {
    Ok(find(folder, running, to)?
        .files
        .iter()
        .map(|f| f.size)
        .sum())
}

fn find(folder: &Path, running: &str, to: &str) -> Result<Kept, Failure> {
    read(folder)
        .filter(|k| k.beside == running && k.version == to)
        .ok_or_else(|| kept(format!("{to} is not kept here any more.")))
}

/// Copies the version `to` into the new folder `into`. Every file must be as it was when it was kept.
pub(super) fn take_out(
    folder: &Path,
    running: &str,
    to: &str,
    into: &Path,
    stop: &Stop,
) -> Result<Ready, Failure> {
    let k = find(folder, running, to)?;
    let from = folder.join(DIR).join(FILES);
    let mut files = Vec::new();
    for f in k.files {
        stopped(stop)?;
        let (from, new) = (from.join(&f.name), into.join(&f.name));
        let trouble = |e: io::Error| Failure::Kept(file_trouble(&f.name, &e));
        let mut source = File::open(&from).map_err(trouble)?;
        if let Some(dir) = new.parent() {
            fs::create_dir_all(dir).map_err(trouble)?;
        }
        let mut target = File::create_new(&new).map_err(trouble)?;
        let found = sum(&mut source, &mut target).map_err(trouble)?;
        if found != (f.size, f.sha256) {
            return Err(kept(format!(
                "{}, a file of {to}, is not as it was, so nothing was changed. You can download {to} from \
                 the releases page.",
                f.name
            )));
        }
        // With the right to run it.
        #[cfg(unix)]
        source
            .metadata()
            .and_then(|m| target.set_permissions(m.permissions()))
            .map_err(trouble)?;
        // It is on the drive before the files are swapped.
        target.sync_all().map_err(trouble)?;
        files.push(unpack::File {
            name: f.name,
            size: f.size,
        });
    }
    Ok(Ready {
        files,
        removes: k.added,
        leaves: k.made,
    })
}

#[cfg(test)]
mod tests {
    use super::super::swap::tests::{FROM, TO, disk, folder, old_and_new, put_file, tree};
    use super::super::swap::{Change, NEW, Settled, opened, settle, swap, tidy};
    use super::*;
    use std::time::Duration;

    /// A folder after an update from [`FROM`] to [`TO`] whose window is open.
    fn updated() -> tempfile::TempDir {
        let (d, change) = folder();
        swap(&Disk::real(), d.path(), &change).unwrap();
        opened(d.path(), TO).unwrap();
        d
    }

    fn after_it() -> tempfile::TempDir {
        let d = updated();
        assert!(tidy(d.path(), Duration::ZERO));
        d
    }

    fn known(kept: Option<&str>, left: Option<&str>) -> Previous {
        let own = |v: Option<&str>| v.map(String::from);
        Previous {
            kept: own(kept),
            left: own(left),
        }
    }

    /// Everything of a going back but for the start of the programs, which are made up here.
    fn back(disk: &Disk, root: &Path, from: &str, to: &str) -> Result<(), Failure> {
        let stop = Stop::default();
        let _lock = swap::Lock::make(root)?;
        let ready = take_out(root, from, to, &root.join(swap::DIR).join(NEW), &stop)?;
        let change = Change {
            from: from.into(),
            to: to.into(),
            files: ready.files.into_iter().map(|f| f.name).collect(),
            removes: ready.removes,
            leaves: ready.leaves,
        };
        swap(disk, root, &change)
    }

    fn open(root: &Path, from: &str, to: &str) {
        let new = Settled::New {
            from: from.into(),
            to: to.into(),
        };
        assert_eq!(settle(root, to, true), new);
        opened(root, to).unwrap();
        assert!(tidy(root, Duration::ZERO));
        assert!(!root.join(swap::DIR).exists());
    }

    #[test]
    fn the_version_before_is_kept_and_the_way_is_open_in_both_directions() {
        let d = after_it();
        let root = d.path();
        let new = tree(root);
        assert_eq!(look(root, TO), known(Some(FROM), None));
        for _ in 0..2 {
            back(&Disk::real(), root, TO, FROM).unwrap();
            open(root, TO, FROM);
            // As before the update: without the files and folders that it added.
            assert_eq!(tree(root), old_and_new().0);
            assert_eq!(look(root, FROM), known(Some(TO), Some(TO)));
            back(&Disk::real(), root, FROM, TO).unwrap();
            open(root, FROM, TO);
            assert_eq!(tree(root), new);
            assert_eq!(look(root, TO), known(Some(FROM), None));
        }
    }

    #[test]
    fn a_file_of_the_players_in_a_folder_of_the_update_stays() {
        let d = after_it();
        put_file(d.path(), "more/deep/Mine.txt", "the player's");
        back(&Disk::real(), d.path(), TO, FROM).unwrap();
        open(d.path(), TO, FROM);
        let now = tree(d.path());
        assert_eq!(now["more/deep/Mine.txt"], "the player's");
        assert!(!now.contains_key("more/deep/C.txt"));
    }

    #[test]
    fn only_one_version_is_kept() {
        let d = after_it();
        let root = d.path();
        let files = [program(LAUNCHER), program(GAME)];
        for f in &files {
            put_file(&root.join(swap::DIR).join(NEW), f, "newest");
        }
        let change = Change {
            from: TO.into(),
            to: "1.2.0".into(),
            files: files.to_vec(),
            ..Change::default()
        };
        swap(&Disk::real(), root, &change).unwrap();
        assert_eq!(
            look(root, TO).kept.as_deref(),
            Some(FROM),
            "until it is open"
        );
        open(root, TO, "1.2.0");
        assert_eq!(look(root, "1.2.0"), known(Some(TO), None));
        assert!(!root.join(DIR).join(FILES).join("mods/A.u").exists());
    }

    #[test]
    fn a_stop_at_any_step_of_the_keeping_goes_on_at_the_next_start() {
        let want = tree(&after_it().path().join(DIR));
        for at in 0.. {
            // One is kept already, and it has other files.
            let d = updated();
            put_file(d.path(), &format!("{DIR}/{FILES}/mods/Older.u"), "older");
            put_file(d.path(), &format!("{DIR}/{LIST}"), "{}");
            let stops = disk(false, Some(at), true);
            settle_with(&stops, d.path());
            let done = stops.steps() <= at;
            assert_eq!(settle(d.path(), TO, true), Settled::Nothing);
            assert_eq!(look(d.path(), TO), known(Some(FROM), None), "step {at}");
            assert_eq!(tree(&d.path().join(DIR)), want, "step {at}");
            assert!(!d.path().join(swap::DIR).exists());
            if done {
                assert!(at >= 5, "{at} steps");
                break;
            }
        }
    }

    fn settle_with(disk: &Disk, root: &Path) {
        assert_eq!(swap::settle_with(disk, root, TO, true), Settled::Nothing);
    }

    #[test]
    fn a_failure_at_any_step_of_going_back_leaves_the_version_that_ran() {
        let (old, new) = (old_and_new().0, tree(after_it().path()));
        for links in [cfg!(unix), false] {
            for at in 0.. {
                let d = after_it();
                let fails = disk(links, Some(at), false);
                let result = back(&fails, d.path(), TO, FROM);
                if fails.steps() <= at {
                    result.unwrap();
                    break;
                }
                match result {
                    // A link that cannot be made is a rename.
                    Ok(()) if links => {}
                    Err(Failure::Kept(_)) => {
                        assert_eq!(tree(d.path()), new, "step {at}");
                    }
                    r => panic!("step {at}: {r:?}"),
                }
                assert_eq!(look(d.path(), TO).kept.as_deref(), Some(FROM), "step {at}");
            }
            for at in 0.. {
                let d = after_it();
                let stops = disk(links, Some(at), true);
                let result = back(&stops, d.path(), TO, FROM);
                if stops.steps() <= at {
                    result.unwrap();
                    break;
                }
                let launcher = d.path().join(program(LAUNCHER));
                let launcher = fs::read_to_string(launcher);
                // Without a launcher it is the game program that repairs it.
                let running = if launcher.as_deref().unwrap_or("old") == "old" {
                    FROM
                } else {
                    TO
                };
                let running = if launcher.is_err() {
                    let game = fs::read_to_string(d.path().join(program(GAME))).unwrap();
                    if game == "old" { FROM } else { TO }
                } else {
                    running
                };
                settle(d.path(), running, launcher.is_ok());
                let mut now = tree(d.path());
                // Empty folders go when the other version is open.
                now.retain(|f, _| f != "more/" && f != "more/deep/");
                let mut new = new.clone();
                new.retain(|f, _| f != "more/" && f != "more/deep/");
                let mut old = old.clone();
                old.retain(|f, _| !matches!(&**f, "gone/" | "gone/deep/"));
                now.retain(|f, _| !matches!(&**f, "gone/" | "gone/deep/"));
                assert!(now == old || now == new, "step {at}: {now:?}");
            }
        }
    }

    #[test]
    fn kept_files_that_are_not_as_they_were_are_refused() {
        let damage = |how: &dyn Fn(&Path)| {
            let d = after_it();
            how(&d.path().join(DIR));
            let before = tree(d.path());
            let result = back(&Disk::real(), d.path(), TO, FROM);
            assert_eq!(tree(d.path()), before);
            let Err(Failure::Kept(why)) = result else {
                panic!("{result:?}");
            };
            (look(d.path(), TO).kept.is_some(), why)
        };
        // Another content with the same size shows only when it is read.
        let (shown, why) = damage(&|k| fs::write(k.join(FILES).join("mods/A.u"), "bad").unwrap());
        assert!(
            shown && why.contains("mods/A.u") && why.contains("not as it was"),
            "{why}"
        );
        let (shown, _) = damage(&|k| fs::remove_file(k.join(FILES).join("mods/A.u")).unwrap());
        assert!(!shown);
        let edit = |k: &Path, from: &str, to: &str| {
            let list = k.join(LIST);
            let text = fs::read_to_string(&list).unwrap();
            assert!(text.contains(from));
            fs::write(list, text.replace(from, to)).unwrap();
        };
        for (from, to) in [
            ("mods/A.u", "../outside"),
            ("mods/B.u", "../outside"),
            ("\"more/deep\"", "\"../more\""),
            ("\"format\": 1", "\"format\": 2"),
            (&*format!("\"{}\"", program(LAUNCHER)), "\"other\""),
            (TO, "1.0.5"),
            ("{", ""),
        ] {
            let (shown, why) = damage(&|k| edit(k, from, to));
            assert!(!shown && why.contains("not kept here"), "{from}: {why}");
        }
    }

    #[test]
    fn a_version_that_the_player_left_is_known_without_its_files() {
        // The old files were copied back by hand.
        let d = after_it();
        assert_eq!(look(d.path(), FROM), known(None, Some(TO)));
        // Another download was unpacked over the folder.
        assert_eq!(look(d.path(), "1.3.0"), Previous::default());
        back(&Disk::real(), d.path(), TO, FROM).unwrap();
        open(d.path(), TO, FROM);
        fs::remove_dir_all(d.path().join(DIR).join(FILES)).unwrap();
        assert_eq!(look(d.path(), FROM), known(None, Some(TO)));
        assert_eq!(
            look(tempfile::tempdir().unwrap().path(), TO),
            Previous::default()
        );
    }

    /// The programs that are out there read these. An older one has to finish what a newer one wrote.
    #[test]
    fn the_first_form_of_the_list_can_still_be_read() {
        let d = tempfile::tempdir().unwrap();
        let (l, g) = (program(LAUNCHER), program(GAME));
        for f in [&l, &g] {
            put_file(d.path(), &format!("{DIR}/{FILES}/{f}"), "old");
        }
        let sum = sum_of("old");
        let list = format!(
            r#"{{"format":1,"version":"1.0.0","beside":"1.1.0","files":[
            {{"name":"{l}","size":3,"sha256":"{sum}"}},{{"name":"{g}","size":3,"sha256":"{sum}"}}],
            "added":["SOURCES.txt"],"made":[],"a later field":1}}"#
        );
        put_file(d.path(), &format!("{DIR}/{LIST}"), &list);
        assert_eq!(look(d.path(), "1.1.0"), known(Some("1.0.0"), None));
        back(&Disk::real(), d.path(), "1.1.0", "1.0.0").unwrap();
    }

    fn sum_of(text: &str) -> String {
        let d = tempfile::tempdir().unwrap();
        put_file(d.path(), "x", text);
        let mut file = File::open(d.path().join("x")).unwrap();
        sum(&mut file, &mut io::sink()).unwrap().1
    }
}
