//! Whole updates, from a server on this computer with made-up releases. The programs in them are copies of this
//! test, which acts as the launcher or the game program when its file has that name. So a program that
//! runs is really replaced, on Linux and on Windows.
//!
//! The server and the key of a test do not exist in a release build, so neither does this test.

#[cfg(debug_assertions)]
mod made_up_release;

#[cfg(not(debug_assertions))]
fn main() {
    println!("This test needs a build with debug assertions.");
}

#[cfg(debug_assertions)]
fn main() -> std::process::ExitCode {
    tests::main()
}

#[cfg(debug_assertions)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode, Stdio};
    use std::time::{Duration, Instant};

    use ring::digest::{SHA256, digest};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use rs3_launch::update::list::PLATFORM;
    use rs3_launch::update::{
        self, Back, Failure, GAME, LAUNCHER, Placed, Settled, Source, Step, Update, previous,
        program,
    };

    use crate::made_up_release::{Entry, Says, serve, tar_of, zip_of};

    const OLD: &str = "1.0.0-pre.2";
    const NEW: &str = "1.0.0-pre.3";
    /// Files of the made-up releases: the version, and what its programs do wrong.
    const VERSION: &str = "version.txt";
    const FAULT: &str = "fault.txt";
    /// A file of the player's, in which the new launcher writes what it found.
    const SAID: &str = "said.txt";

    pub fn main() -> ExitCode {
        let exe = std::env::current_exe().unwrap();
        let folder = exe.parent().unwrap().to_path_buf();
        let args: Vec<String> = std::env::args().skip(1).collect();
        for name in [LAUNCHER, GAME] {
            if exe.file_name().unwrap().to_str() == Some(&program(name)) {
                return act_as(name, &folder, &args);
            }
        }
        let tests: [(&str, fn()); 14] = [
            (
                "a_newer_release_takes_the_place_of_the_old_one",
                a_newer_release_takes_the_place_of_the_old_one,
            ),
            (
                "a_new_launcher_that_does_not_open_is_undone",
                a_new_launcher_that_does_not_open_is_undone,
            ),
            (
                "a_program_that_is_not_what_the_list_says",
                a_program_that_is_not_what_the_list_says,
            ),
            (
                "nothing_is_unpacked_without_the_right_signature",
                nothing_is_unpacked_without_the_right_signature,
            ),
            (
                "not_while_a_program_of_the_folder_runs",
                not_while_a_program_of_the_folder_runs,
            ),
            (
                "not_while_the_game_lock_is_held",
                not_while_the_game_lock_is_held,
            ),
            (
                "without_a_player_folder_none_is_made",
                without_a_player_folder_none_is_made,
            ),
            (
                "a_player_folder_that_goes_away_stops_the_update",
                a_player_folder_that_goes_away_stops_the_update,
            ),
            (
                "a_new_launcher_that_is_closed_at_once_stays",
                a_new_launcher_that_is_closed_at_once_stays,
            ),
            ("a_stop_leaves_nothing", a_stop_leaves_nothing),
            (
                "the_spare_key_is_as_good_as_the_main_one",
                the_spare_key_is_as_good_as_the_main_one,
            ),
            (
                "the_player_goes_back_and_forward_again",
                the_player_goes_back_and_forward_again,
            ),
            (
                "a_version_that_does_not_open_any_more_is_undone",
                a_version_that_does_not_open_any_more_is_undone,
            ),
            (
                "going_back_waits_for_the_programs_of_the_folder",
                going_back_waits_for_the_programs_of_the_folder,
            ),
        ];
        let filter = args.iter().find(|a| !a.starts_with('-'));
        let wanted = tests
            .iter()
            .filter(|(n, _)| filter.is_none_or(|f| n.contains(f)));
        let wanted: Vec<_> = wanted.collect();
        if args.iter().any(|a| a == "--list") {
            wanted.iter().for_each(|(name, _)| println!("{name}: test"));
            return ExitCode::SUCCESS;
        }
        println!("\nrunning {} tests", wanted.len());
        let mut failed = 0;
        for (name, test) in &wanted {
            let ok = std::panic::catch_unwind(test).is_ok();
            println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
            failed += u32::from(!ok);
        }
        let how = if failed == 0 { "ok" } else { "FAILED" };
        let passed = wanted.len() as u32 - failed;
        println!("\ntest result: {how}. {passed} passed; {failed} failed; 0 ignored\n");
        ExitCode::from(u8::from(failed > 0))
    }

    // ---- The made-up programs

    fn act_as(name: &str, folder: &Path, args: &[String]) -> ExitCode {
        let text = |file: &str| fs::read_to_string(folder.join(file)).unwrap_or_default();
        let (version, fault) = (text(VERSION), text(FAULT));
        let args: Vec<&str> = args.iter().map(|a| &**a).collect();
        match args[..] {
            ["--version"] => {
                if fault == format!("{name} fails") {
                    return ExitCode::FAILURE;
                }
                let other = fault == format!("{name} is another version");
                println!(
                    "{name} {} (made up)",
                    if other { "9.9.9" } else { &version }
                );
            }
            ["wait"] => {
                println!("waiting");
                std::thread::sleep(Duration::from_secs(60));
            }
            ["update", port, key, data, patience] => {
                let keys: Vec<u8> = key.split(',').map(|b| b.parse().unwrap()).collect();
                let keys = keys.as_chunks::<32>().0;
                let u = Update {
                    source: Source::of_a_test(port.parse().unwrap(), keys),
                    folder: folder.into(),
                    running: version,
                    tag: format!("v{NEW}"),
                    data: data.into(),
                };
                act(patience, |tell| {
                    update::install(&u, &update::Stop::default(), tell)
                });
            }
            ["back", to, data, patience] => {
                let b = Back {
                    folder: folder.into(),
                    running: version,
                    data: data.into(),
                    to: to.into(),
                };
                act(patience, |tell| {
                    update::go_back(&b, &update::Stop::default(), tell)
                });
            }
            // The start of the new launcher.
            [] => {
                let settled = update::settle(folder, &version, true);
                let mut said = fs::File::options()
                    .create(true)
                    .append(true)
                    .open(folder.join(SAID))
                    .unwrap();
                let there = std::env::current_dir().unwrap();
                let data = std::env::var("RS3_DATA_DIR").unwrap();
                writeln!(said, "{settled:?} in {} with {data}", there.display()).unwrap();
                match &*fault {
                    "ends" => return ExitCode::from(3),
                    "hangs" => std::thread::sleep(Duration::from_secs(60)),
                    // The old one may look between the two.
                    "is closed" => {
                        std::thread::sleep(Duration::from_millis(u64::from(
                            std::process::id() % 60,
                        )));
                        update::opened(folder, &version).unwrap();
                        return ExitCode::SUCCESS;
                    }
                    _ => {}
                }
                update::opened(folder, &version).unwrap();
                let tidied = update::tidy(folder, Duration::from_secs(20));
                writeln!(said, "tidied: {tidied}").unwrap();
            }
            _ => panic!("{args:?}"),
        }
        ExitCode::SUCCESS
    }

    /// The old launcher from the press to its end, and what it says of that.
    fn act(
        patience: &str,
        work: impl FnOnce(&mut dyn FnMut(update::Step)) -> Result<Placed, Failure>,
    ) {
        let mut steps = Vec::new();
        let placed = work(&mut |step| {
            let step = format!("{step:?}");
            let step = step.split(' ').next().unwrap().to_string();
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        });
        println!("steps: {}", steps.join(" "));
        let patience = Duration::from_millis(patience.parse().unwrap());
        match placed.and_then(|p| p.hand_over(patience)) {
            Ok(()) => println!("handed over"),
            Err(e) => println!("{e:?}"),
        }
    }

    // ---- The tests

    struct Desk {
        dir: tempfile::TempDir,
        /// It signs the releases. The programs know a second one.
        key: Ed25519KeyPair,
        spare: Ed25519KeyPair,
        /// The files of the player's folder before the update.
        before: BTreeMap<String, Vec<u8>>,
    }

    impl Desk {
        fn folder(&self) -> PathBuf {
            self.dir.path().join("Open R63 (old)")
        }

        fn data(&self) -> PathBuf {
            self.dir.path().join("data")
        }

        fn new() -> Self {
            let d = Self {
                dir: tempfile::tempdir().unwrap(),
                key: Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap(),
                spare: Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap(),
                before: BTreeMap::new(),
            };
            let me = std::env::current_exe().unwrap();
            fs::create_dir_all(d.folder().join("mods")).unwrap();
            fs::create_dir_all(d.data()).unwrap();
            for name in [LAUNCHER, GAME] {
                fs::copy(&me, d.folder().join(program(name))).unwrap();
            }
            for (name, text) in [
                (VERSION, OLD),
                ("mods/SmartTarget.u", "old"),
                ("mods/Mine.u", "mine"),
                (FAULT, ""),
            ] {
                fs::write(d.folder().join(name), text).unwrap();
            }
            let before = d.now();
            Self { before, ..d }
        }

        /// The files of the folder by name, but for what the new launcher said and the version that is kept.
        fn now(&self) -> BTreeMap<String, Vec<u8>> {
            fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
                for e in fs::read_dir(dir).unwrap() {
                    let p = e.unwrap().path();
                    if p.is_dir() {
                        walk(root, &p, out);
                    } else {
                        let name = p.strip_prefix(root).unwrap().to_str().unwrap();
                        out.insert(name.replace('\\', "/"), fs::read(&p).unwrap());
                    }
                }
            }
            let mut out = BTreeMap::new();
            walk(&self.folder(), &self.folder(), &mut out);
            out.remove(SAID);
            out.retain(|name, _| !name.starts_with(previous::DIR));
            out
        }

        /// A release that is signed and served. `spoil` changes what the server has.
        fn publish(&self, fault: &str, spoil: impl FnOnce(&mut HashMap<String, Says>)) -> u16 {
            let (platform, ending) = PLATFORM.unwrap();
            let me = fs::read(std::env::current_exe().unwrap()).unwrap();
            let top = format!("open-r63-v{NEW}-{platform}");
            let files: Vec<(String, u32, &[u8])> = vec![
                (format!("{top}/{}", program(LAUNCHER)), 0o100_755, &me),
                (format!("{top}/{}", program(GAME)), 0o100_755, &me),
                (format!("{top}/{VERSION}"), 0o100_644, NEW.as_bytes()),
                (format!("{top}/{FAULT}"), 0o100_644, fault.as_bytes()),
                (format!("{top}/mods/SmartTarget.u"), 0o100_644, b"new"),
                (format!("{top}/SOURCES.txt"), 0o100_644, b"a new file"),
            ];
            let entries: Vec<_> = files
                .iter()
                .map(|(n, m, b)| Entry(n, b'0', *m, b))
                .collect();
            let archive = if ending == ".zip" {
                zip_of(&entries)
            } else {
                tar_of(&entries)
            };
            let sum: String = digest(&SHA256, &archive)
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let list = format!(
                r#"{{"format":1,"version":"{NEW}","tag":"v{NEW}","platforms":{{"{platform}":{{
                "archive":"{top}{ending}","size":{},"sha256":"{sum}","program":"{}"}}}}}}"#,
                archive.len(),
                program(LAUNCHER)
            );
            let signature = self.key.sign(list.as_bytes()).as_ref().to_vec();
            let host = serve([("/file".to_string(), Says::File(archive))].into());
            let at = |name: &str| format!("/v{NEW}/{name}");
            let mut served = HashMap::from([
                (at(update::LIST), Says::File(list.into_bytes())),
                (at(update::SIGNATURE), Says::File(signature)),
                // As GitHub does it.
                (
                    at(&format!("{top}{ending}")),
                    Says::GoTo(format!("http://127.0.0.1:{host}/file")),
                ),
            ]);
            spoil(&mut served);
            serve(served)
        }

        /// Runs the old launcher until it ends, and returns what it said. `exe`: how it is started.
        fn update(&self, exe: &Path, port: u16, patience: u32) -> String {
            let keys = [&self.key, &self.spare].map(|k| *k.public_key());
            let bytes = keys.iter().flat_map(|k| k.as_ref()).map(u8::to_string);
            let key = bytes.collect::<Vec<_>>().join(",");
            self.run(exe, &["update", &port.to_string(), &key], patience)
        }

        fn back(&self, to: &str, patience: u32) -> String {
            self.run(&self.launcher(), &["back", to], patience)
        }

        fn run(&self, exe: &Path, args: &[&str], patience: u32) -> String {
            let out = Command::new(exe)
                .args(args)
                .arg(self.data())
                .arg(patience.to_string())
                .env("RS3_DATA_DIR", "the/player's")
                .current_dir(self.dir.path())
                .stderr(Stdio::inherit())
                .output()
                .unwrap();
            assert!(out.status.success(), "{:?}", out.status);
            String::from_utf8(out.stdout).unwrap()
        }

        fn launcher(&self) -> PathBuf {
            self.folder().join(program(LAUNCHER))
        }

        /// Waits until the launcher that is open now has ended what it does, and returns what it said.
        fn tidied(&self) -> String {
            let begun = Instant::now();
            while !self.said().contains("tidied") && begun.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let said = self.said();
            assert!(said.contains("tidied: true"), "{said}");
            fs::remove_file(self.folder().join(SAID)).unwrap();
            said
        }

        fn known(&self, running: &str) -> (Option<String>, Option<String>) {
            let p = previous::look(&self.folder(), running);
            (p.kept, p.left)
        }

        fn said(&self) -> String {
            fs::read_to_string(self.folder().join(SAID)).unwrap_or_default()
        }
    }

    const PATIENCE: u32 = 60_000;
    const ALL: &str = "steps: List Download Unpack Check Swap";

    fn a_newer_release_takes_the_place_of_the_old_one() {
        let d = Desk::new();
        // A desktop's shortcut can be a link.
        #[cfg(unix)]
        let exe = {
            let link = d.dir.path().join("shortcut");
            std::os::unix::fs::symlink(d.launcher(), &link).unwrap();
            link
        };
        #[cfg(not(unix))]
        let exe = d.launcher();
        let said = d.update(&exe, d.publish("", |_| ()), PATIENCE);
        assert!(said.contains(ALL) && said.contains("handed over"), "{said}");
        // The new launcher does the rest when the old one has ended.
        let all = d.tidied();
        let new = Settled::New {
            from: OLD.into(),
            to: NEW.into(),
        };
        let here = d.dir.path().canonicalize().unwrap();
        let first = all.lines().next().unwrap();
        assert!(first.starts_with(&format!("{new:?} in ")), "{first}");
        assert!(first.ends_with(" with the/player's"), "{first}");
        if cfg!(unix) {
            assert!(
                first.contains(&format!(" in {} ", here.display())),
                "{first}"
            );
        }
        assert!(!d.folder().join(update::swap::DIR).exists());
        assert_eq!(d.known(NEW), (Some(OLD.into()), None));

        let now = d.now();
        let text = |name: &str| String::from_utf8(now[name].clone()).unwrap();
        assert_eq!(
            (text(VERSION), text("SOURCES.txt")),
            (NEW.into(), "a new file".into())
        );
        assert_eq!(
            (text("mods/SmartTarget.u"), text("mods/Mine.u")),
            ("new".into(), "mine".into())
        );
        assert_eq!(now.len(), d.before.len() + 1, "{:?}", now.keys());
        // It runs from the same place as before.
        let out = Command::new(&exe).arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).starts_with(&format!("open-r63 {NEW} (")));
    }

    /// Nothing of the update is left, and everything is as before.
    fn unchanged(d: &Desk, said: &str) {
        let now = d.now();
        assert!(now == d.before, "{:?} after {said}", now.keys());
        assert!(!d.folder().join(update::swap::DIR).exists());
    }

    fn a_new_launcher_that_does_not_open_is_undone() {
        for (fault, patience, why) in [
            ("ends", PATIENCE, "ended before its window opened"),
            ("hangs", 3000, "did not open its window"),
        ] {
            let d = Desk::new();
            let said = d.update(&d.launcher(), d.publish(fault, |_| ()), patience);
            assert!(
                said.contains(ALL) && said.contains("Kept(") && said.contains(why),
                "{said}"
            );
            unchanged(&d, &said);
            assert_eq!(d.said().lines().count(), 1, "the new one was started once");
            // The old one can do it again.
            let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
            assert!(said.contains("handed over"), "{said}");
        }
    }

    fn a_program_that_is_not_what_the_list_says() {
        for (fault, why) in [
            ("rs3 is another version", "says that it is another version"),
            (
                "open-r63 is another version",
                "says that it is another version",
            ),
            ("rs3 fails", "does not run on this system"),
        ] {
            let d = Desk::new();
            let said = d.update(&d.launcher(), d.publish(fault, |_| ()), PATIENCE);
            assert!(said.contains(why) && !said.contains("Swap"), "{said}");
            unchanged(&d, &said);
            assert_eq!(d.said(), "");
        }
    }

    fn nothing_is_unpacked_without_the_right_signature() {
        let other = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
        let sign_again = |served: &mut HashMap<String, Says>| {
            let at = |name: &str| format!("/v{NEW}/{name}");
            let Says::File(list) = served[&at(update::LIST)].clone() else {
                panic!()
            };
            let signature = other.sign(&list).as_ref().to_vec();
            served.insert(at(update::SIGNATURE), Says::File(signature));
        };
        let no_signature = |served: &mut HashMap<String, Says>| {
            served.remove(&format!("/v{NEW}/{}", update::SIGNATURE));
        };
        let changed = |served: &mut HashMap<String, Says>| {
            let archive = served
                .keys()
                .find(|k| k.contains("open-r63-"))
                .unwrap()
                .clone();
            served.insert(archive, Says::File(vec![0; 1000]));
        };
        type Spoil<'a> = &'a dyn Fn(&mut HashMap<String, Says>);
        let all: [(Spoil<'_>, &str); 3] = [
            (&sign_again, "not signed"),
            (&no_signature, "404"),
            (&changed, "not whole"),
        ];
        for (spoil, why) in all {
            let d = Desk::new();
            let said = d.update(&d.launcher(), d.publish("", spoil), PATIENCE);
            assert!(said.contains(why) && !said.contains("Unpack"), "{said}");
            unchanged(&d, &said);
        }
    }

    fn not_while_a_program_of_the_folder_runs() {
        for (name, why) in [
            (GAME, "A game that was started"),
            (LAUNCHER, "A second launcher"),
        ] {
            let d = Desk::new();
            let port = d.publish("", |_| ());
            let mut other = Command::new(d.folder().join(program(name)));
            let mut other = other.arg("wait").stdout(Stdio::piped()).spawn().unwrap();
            let mut said = String::new();
            let out = other.stdout.take().unwrap();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut said).unwrap();
            let said = d.update(&d.launcher(), port, PATIENCE);
            other.kill().unwrap();
            other.wait().unwrap();
            assert!(said.contains(why), "{said}");
            unchanged(&d, &said);
        }
    }

    fn not_while_the_game_lock_is_held() {
        let d = Desk::new();
        let _game = rs3_launch::launcher::GameLock::take(&d.data())
            .unwrap()
            .unwrap();
        let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
        assert!(said.contains("A game is running"), "{said}");
        unchanged(&d, &said);
    }

    /// Its drive is not there, or the player has not played yet.
    fn without_a_player_folder_none_is_made() {
        for empty in [false, true] {
            let d = Desk::new();
            if !empty {
                fs::remove_dir(d.data()).unwrap();
            }
            let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
            assert!(said.contains("handed over"), "{said}");
            d.tidied();
            assert_eq!(d.data().exists(), empty);
            assert!(!d.data().join("game.lock").exists());
        }
    }

    fn a_player_folder_that_goes_away_stops_the_update() {
        for empty in [false, true] {
            let d = Desk::new();
            fs::write(d.data().join("setup.json"), "{}").unwrap();
            let result = update::install(&here(&d), &update::Stop::default(), &mut |step| {
                if step == Step::Check {
                    fs::remove_dir_all(d.data()).unwrap();
                    if empty {
                        fs::create_dir(d.data()).unwrap();
                    }
                }
            });
            let Err(Failure::Kept(why)) = result else {
                panic!("{result:?}");
            };
            assert!(why.contains("not there any more"), "{why}");
            assert_eq!(d.data().exists(), empty);
            assert!(!d.data().join("game.lock").exists());
            unchanged(&d, &why);
        }
    }

    /// The player closes the new window before the second is over that it needs to be sure of itself.
    fn a_new_launcher_that_is_closed_at_once_stays() {
        let d = Desk::new();
        let said = d.update(&d.launcher(), d.publish("is closed", |_| ()), PATIENCE);
        assert!(said.contains("handed over"), "{said}");
        assert_eq!(d.known(NEW).0, None, "the next start does that");
        fs::write(d.folder().join(FAULT), "").unwrap();
        assert!(
            Command::new(d.launcher())
                .env("RS3_DATA_DIR", "d")
                .status()
                .unwrap()
                .success()
        );
        assert!(!d.folder().join(update::swap::DIR).exists());
        assert_eq!(d.known(NEW).0, Some(OLD.into()));
    }

    /// The update to the new release, in this process.
    fn here(d: &Desk) -> Update {
        Update {
            source: Source::of_a_test(
                d.publish("", |_| ()),
                &[d.key.public_key().as_ref().try_into().unwrap()],
            ),
            folder: d.folder(),
            running: OLD.into(),
            tag: format!("v{NEW}"),
            data: d.data(),
        }
    }

    fn a_stop_leaves_nothing() {
        let d = Desk::new();
        let u = here(&d);
        for at in ["Download", "Unpack", "Check"] {
            let stop = update::Stop::default();
            let result = update::install(&u, &stop, &mut |step| {
                if format!("{step:?}").starts_with(at) {
                    assert!(stop.ask());
                }
            });
            assert_eq!(result.map(drop), Err(Failure::Stopped), "at {at}");
            unchanged(&d, at);
        }
        // From the swap on it is too late: the launcher is told so, and stays.
        let stop = update::Stop::default();
        let mut heard = Vec::new();
        let result = update::install(&u, &stop, &mut |step| {
            if step == Step::Swap {
                heard.push(stop.ask());
            }
        });
        assert!(result.is_ok() && !stop.ask());
        assert_eq!(heard, [false]);
    }

    fn the_spare_key_is_as_good_as_the_main_one() {
        let mut d = Desk::new();
        std::mem::swap(&mut d.key, &mut d.spare);
        let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
        assert!(said.contains("handed over"), "{said}");
        d.tidied();
    }

    /// A folder that was updated a moment ago. `fault`: what the version before does wrong.
    fn updated(fault: &str) -> Desk {
        let d = Desk::new();
        fs::write(d.folder().join(FAULT), fault).unwrap();
        let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
        assert!(said.contains("handed over"), "{said}");
        d.tidied();
        assert_eq!(d.known(NEW), (Some(OLD.into()), None));
        d
    }

    const BACK: &str = "steps: Check Swap";

    fn the_player_goes_back_and_forward_again() {
        let d = updated("");
        let new = d.now();
        for _ in 0..2 {
            let said = d.back(OLD, PATIENCE);
            assert!(
                said.contains(BACK) && said.contains("handed over"),
                "{said}"
            );
            let open = Settled::New {
                from: NEW.into(),
                to: OLD.into(),
            };
            assert!(d.tidied().starts_with(&format!("{open:?} in ")));
            let now = d.now();
            assert!(now == d.before, "{:?}", now.keys());
            assert!(!d.folder().join(update::swap::DIR).exists());
            // The newer one is kept now, and it is known that the player left it.
            assert_eq!(d.known(OLD), (Some(NEW.into()), Some(NEW.into())));
            let said = d.back(NEW, PATIENCE);
            assert!(said.contains("handed over"), "{said}");
            d.tidied();
            assert!(d.now() == new);
            assert_eq!(d.known(NEW), (Some(OLD.into()), None));
        }
        // The same version from the network, after going back from it.
        assert!(d.back(OLD, PATIENCE).contains("handed over"));
        d.tidied();
        let said = d.update(&d.launcher(), d.publish("", |_| ()), PATIENCE);
        assert!(said.contains("handed over"), "{said}");
        d.tidied();
        assert!(d.now() == new);
    }

    fn a_version_that_does_not_open_any_more_is_undone() {
        for (fault, patience, why) in [
            ("ends", PATIENCE, "ended before its window opened"),
            ("hangs", 3000, "did not open its window"),
            ("rs3 fails", PATIENCE, "does not run on this system"),
        ] {
            let d = updated(fault);
            let new = d.now();
            let said = d.back(OLD, patience);
            assert!(said.contains("Kept(") && said.contains(why), "{said}");
            assert!(d.now() == new);
            assert!(!d.folder().join(update::swap::DIR).exists());
            assert_eq!(d.known(NEW), (Some(OLD.into()), None), "it is still kept");
        }
    }

    fn going_back_waits_for_the_programs_of_the_folder() {
        let d = updated("");
        let new = d.now();
        let mut game = Command::new(d.folder().join(program(GAME)));
        let mut game = game.arg("wait").stdout(Stdio::piped()).spawn().unwrap();
        let mut said = String::new();
        let out = game.stdout.take().unwrap();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut said).unwrap();
        let said = d.back(OLD, PATIENCE);
        game.kill().unwrap();
        game.wait().unwrap();
        assert!(said.contains("A game that was started"), "{said}");
        assert!(d.now() == new);
        let said = d.back("0.0.1", PATIENCE);
        assert!(said.contains("not kept here"), "{said}");
    }
}
