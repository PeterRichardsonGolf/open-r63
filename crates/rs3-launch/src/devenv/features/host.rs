//! What the host side of the engine shows for the feature log: the listed packages the game
//! opened and the layer each came from, stand-in DLLs, and Windows functions nothing
//! implements. Those are imports only: a function that `GetProcAddress` did not find is not
//! recorded (the game gets null and goes on). Events and `features.json` get layer and file
//! names, never a path. Read-only.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use win_api::Opened;
use x86_jit::{ExecError, Machine, module_key};

use super::{Features, Signal, State};
use crate::devenv::Session;

/// The export that marks a DLL as our stand-in for one we do not have.
pub const STANDIN_EXPORT: &str = "OpenR63StandIn";

/// The name of the layer `host` is in (its folder's name), `overlay` or `game`.
pub fn layer_of(host: &Path, layers: &[PathBuf], overlay: &Path) -> String {
    if host.starts_with(overlay) {
        return "overlay".into();
    }
    // The last layer wins, as when the file was looked up.
    let layer = layers.iter().rev().find(|l| host.starts_with(l));
    layer.map_or_else(
        || "game".into(),
        |l| {
            let name = l.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        },
    )
}

/// Feeds a [`Features`] from the machine: opens, loaded modules and unresolved imports.
#[derive(Debug)]
pub struct HostWatch {
    layers: Vec<PathBuf>,
    overlay: PathBuf,
    /// How many modules and unresolved imports were looked at: both lists only grow.
    modules: usize,
    unresolved: usize,
}

impl HostWatch {
    /// Starts watching for the listed packages. Call it after `win_api::install` and before the
    /// game boots, which opens packages and loads DLLs.
    pub fn new(
        m: &mut Machine,
        features: &Features,
        layers: &[PathBuf],
        overlay: &Path,
    ) -> HostWatch {
        let files = features.list().iter().filter_map(|f| match &f.signal {
            Signal::Package { file } => Some(file.to_ascii_lowercase()),
            _ => None,
        });
        win_api::watch_opens(m, files.collect());
        HostWatch {
            layers: layers.to_vec(),
            overlay: overlay.to_path_buf(),
            modules: 0,
            unresolved: 0,
        }
    }

    /// Records what happened since the last step; returns the `feature` events' fields.
    pub fn step(
        &mut self,
        m: &mut Machine,
        features: &mut Features,
        frame: u64,
        t: f64,
    ) -> Vec<Value> {
        let mut events = Vec::new();
        for open in win_api::take_opens(m) {
            events.extend(self.package(&open, features, frame, t));
        }
        for img in &m.modules()[self.modules..] {
            let marked = img.exports.contains_key(STANDIN_EXPORT);
            events.extend(module(&img.name, marked, features, frame, t));
        }
        self.modules = m.modules().len();
        for u in &m.unresolved_imports()[self.unresolved..] {
            features.missing_linked(&u.dll, &u.name);
        }
        self.unresolved = m.unresolved_imports().len();
        events
    }

    fn package(&self, open: &Opened, features: &mut Features, frame: u64, t: f64) -> Vec<Value> {
        let detail = json!({
            "file": open.name,
            "layer": layer_of(&open.host, &self.layers, &self.overlay),
            "bytes": open.bytes,
        });
        let ids = ids_of(
            features,
            |s| matches!(s, Signal::Package { file } if file.to_ascii_lowercase() == open.name),
        );
        ids.iter()
            .filter_map(|id| features.seen(id, frame, t, detail.clone()))
            .collect()
    }

    /// The end of the run, however it ended: the last step, the packages asked for but never
    /// opened, the missing function that `error` names, the events and `features.json`. It
    /// returns nothing, so it cannot change the run's result; [`Session`] reports a failed write
    /// itself. Call it after the crash bundle is written: once a write has failed, a session
    /// writes nothing more but its `crash.txt`.
    pub fn finish(
        &mut self,
        m: &mut Machine,
        features: &mut Features,
        error: Option<&ExecError>,
        session: &Session,
        frame: u64,
    ) {
        let t = session.elapsed();
        let mut events = self.step(m, features, frame, t);
        events.extend(never_opened(win_api::failed_opens(m), features, frame, t));
        // Both execution modes stop with this error: they share the host-call path.
        if let Some(ExecError::UnimplementedImport { dll, name }) = error {
            events.extend(features.missing_called(dll, name, frame, t));
        }
        for event in events {
            session.event("feature", event);
        }
        features.write(session);
    }
}

/// Records the listed packages the game asked for (`failed`: names with a failed open) that no
/// open found by the end of the run. One it never asked for stays not seen.
fn never_opened(failed: &[String], features: &mut Features, frame: u64, t: f64) -> Vec<Value> {
    let mut events = Vec::new();
    for name in failed {
        let ids = ids_of(
            features,
            |s| matches!(s, Signal::Package { file } if file.eq_ignore_ascii_case(name)),
        );
        for id in ids {
            if features.state(&id) == Some(State::NotSeen) {
                let detail = json!({"file": name, "problem": "asked for, never opened"});
                events.extend(features.problem(&id, frame, t, detail));
            }
        }
    }
    events
}

/// Records a loaded module: a listed one is a problem when it is `marked` as a stand-in.
fn module(name: &str, marked: bool, features: &mut Features, frame: u64, t: f64) -> Vec<Value> {
    let ids = ids_of(
        features,
        |s| matches!(s, Signal::Standin { dll } if module_key(dll) == name),
    );
    let detail = json!({"dll": name, "standin": marked});
    ids.iter()
        .filter_map(|id| {
            if marked {
                features.problem(id, frame, t, detail.clone())
            } else {
                features.seen(id, frame, t, detail.clone())
            }
        })
        .collect()
}

fn ids_of(features: &Features, matches: impl Fn(&Signal) -> bool) -> Vec<String> {
    let listed = features.list().iter().filter(|f| matches(&f.signal));
    listed.map(|f| f.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devenv::features::Feature;
    use guest_mem::GuestMemory;

    fn features(signals: Vec<(&str, Signal)>) -> Features {
        let feature = |(id, signal): (&str, Signal)| Feature {
            id: id.into(),
            label: id.into(),
            signal,
        };
        Features::new(signals.into_iter().map(feature).collect())
    }

    fn machine() -> Machine {
        Machine::new(GuestMemory::new().unwrap()).unwrap()
    }

    /// The linker's own test DLLs (built from the C files next to them).
    /// In the test program, which also runs on machines without the repository.
    fn fixture(name: &str) -> Vec<u8> {
        macro_rules! link {
            ($name:literal) => {
                include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../x86-jit/tests/fixtures/link/", $name)).to_vec()
            };
        }
        match name {
            "a.dll" => link!("a.dll"),
            "b_v1.dll" => link!("b_v1.dll"),
            _ => panic!("no fixture {name}"),
        }
    }

    /// A DLL with one export and nothing else.
    fn dll_exporting(export: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        let u16s = |v: u16| v.to_le_bytes();
        let u32s = |v: u32| v.to_le_bytes();
        put(0, b"MZ");
        put(0x3c, &u32s(0x40));
        put(0x40, b"PE\0\0");
        put(0x44, &u16s(0x14c)); // i386
        put(0x46, &u16s(1)); // sections
        put(0x54, &u16s(0xe0)); // optional header size
        put(0x56, &u16s(0x2102)); // DLL, 32-bit, executable image
        let opt = 0x58;
        put(opt, &u16s(0x10b));
        put(opt + 28, &u32s(0x1000_0000)); // image base
        put(opt + 32, &u32s(0x1000)); // section alignment
        put(opt + 36, &u32s(0x200)); // file alignment
        put(opt + 56, &u32s(0x2000)); // image size
        put(opt + 60, &u32s(0x200)); // headers size
        put(opt + 92, &u32s(16)); // data directories
        put(opt + 96, &u32s(0x1000)); // the export directory
        put(opt + 100, &u32s(0x100));
        let section = opt + 0xe0;
        put(section, b".edata");
        put(section + 8, &u32s(0x200)); // virtual size
        put(section + 12, &u32s(0x1000)); // address
        put(section + 16, &u32s(0x200)); // file size
        put(section + 20, &u32s(0x200)); // file offset
        put(section + 36, &u32s(0x4000_0040)); // readable data
        let dir = 0x200;
        put(dir + 12, &u32s(0x1060)); // DLL name
        put(dir + 16, &u32s(1)); // ordinal base
        put(dir + 20, &u32s(1)); // functions
        put(dir + 24, &u32s(1)); // names
        put(dir + 28, &u32s(0x1040)); // function addresses
        put(dir + 32, &u32s(0x1044)); // name addresses
        put(dir + 36, &u32s(0x1048)); // name ordinals
        put(dir + 0x40, &u32s(0x1100)); // outside the directory: not a forwarder
        put(dir + 0x44, &u32s(0x1070));
        put(dir + 0x60, b"x.dll");
        put(dir + 0x70, export.as_bytes());
        b
    }

    fn standins() -> Features {
        features(vec![(
            "coop",
            Signal::Standin {
                dll: "R6CommunityCoop.dll".into(),
            },
        )])
    }

    /// Loads `bytes` as the listed DLL and takes a step.
    fn load(bytes: &[u8]) -> (Features, Vec<Value>) {
        let mut m = machine();
        let mut f = standins();
        let mut w = HostWatch::new(&mut m, &f, &[], Path::new("/none"));
        assert!(w.step(&mut m, &mut f, 1, 0.1).is_empty());
        m.load_module("R6CommunityCoop.dll", bytes).unwrap();
        let events = w.step(&mut m, &mut f, 2, 0.2);
        assert!(
            w.step(&mut m, &mut f, 3, 0.3).is_empty(),
            "each module once"
        );
        (f, events)
    }

    #[test]
    fn a_dll_with_the_marker_is_a_problem() {
        let (f, events) = load(&dll_exporting(STANDIN_EXPORT));
        assert_eq!(
            events,
            [
                json!({"id": "coop", "state": "problem", "frame": 2, "time": 0.2,
                    "detail": {"dll": "r6communitycoop.dll", "standin": true}})
            ]
        );
        assert_eq!(f.summary()["features"][0]["count"], 1);
    }

    #[test]
    fn one_without_it_is_seen() {
        let (_, events) = load(&dll_exporting("SomethingElse"));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["state"], "seen");
        assert_eq!(events[0]["detail"]["standin"], false);
    }

    #[test]
    fn the_layer_is_named_not_its_path() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().join("private/someone");
        let (game, overlay) = (base.join("game"), base.join("overlay"));
        let layers = [base.join("mods/ce-base"), base.join("mods/more")];
        let file = "Animations/R61stHands_UKX.ukx";
        assert_eq!(
            layer_of(&layers[0].join(file), &layers, &overlay),
            "ce-base"
        );
        assert_eq!(layer_of(&layers[1].join(file), &layers, &overlay), "more");
        assert_eq!(layer_of(&overlay.join(file), &layers, &overlay), "overlay");
        assert_eq!(layer_of(&game.join(file), &layers, &overlay), "game");

        // The whole way: the game opens a listed file that a layer has.
        for dir in [
            &game.join("System"),
            &overlay,
            &layers[0].join("Animations"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(layers[0].join(file), b"12345").unwrap();
        let mut m = machine();
        let mut pc = win_api::ProcessConfig::new(&game, &overlay);
        pc.layers = layers.to_vec();
        win_api::install(&mut m, pc);
        let mut f = features(vec![(
            "hands",
            Signal::Package {
                file: "R61stHands_UKX.ukx".into(),
            },
        )]);
        let mut w = HostWatch::new(&mut m, &f, &layers, &overlay);
        let path = win_api::testing::guest_str(&mut m, r"..\Animations\R61STHANDS_UKX.ukx");
        let args = [path, 0x8000_0000, 1, 0, 3, 0x80, 0];
        win_api::testing::stdcall(&mut m, "kernel32.dll", "CreateFileA", &args).unwrap();
        let events = w.step(&mut m, &mut f, 4, 0.5);
        assert_eq!(
            events,
            [
                json!({"id": "hands", "state": "seen", "frame": 4, "time": 0.5,
                    "detail": {"file": "r61sthands_ukx.ukx", "layer": "ce-base", "bytes": 5}})
            ]
        );
        let text = f.summary().to_string();
        assert!(!text.contains("someone") && !text.contains('/'), "{text}");
    }

    /// Opens `paths` in turn with `hands.ukx` listed (it is in the game's `Animations`), ends the
    /// run and returns the feature's entry and the events.
    fn after_opening(paths: &[&str]) -> (Value, Vec<Value>) {
        let d = tempfile::tempdir().unwrap();
        let (game, overlay) = (d.path().join("game"), d.path().join("overlay"));
        for dir in [&game.join("System"), &game.join("Animations"), &overlay] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(game.join("Animations/Hands.ukx"), b"12345").unwrap();
        let session = Session::create(&d.path().join("data"), 5);
        let mut m = machine();
        win_api::install(&mut m, win_api::ProcessConfig::new(&game, &overlay));
        let file = "Hands.ukx".into();
        let mut f = features(vec![("hands", Signal::Package { file })]);
        let mut w = HostWatch::new(&mut m, &f, &[], &overlay);
        for (frame, path) in paths.iter().enumerate() {
            let path = win_api::testing::guest_str(&mut m, path);
            let args = [path, 0x8000_0000, 1, 0, 3, 0x80, 0];
            win_api::testing::stdcall(&mut m, "kernel32.dll", "CreateFileA", &args).unwrap();
            for event in w.step(&mut m, &mut f, frame as u64, 0.0) {
                session.event("feature", event);
            }
        }
        w.finish(&mut m, &mut f, None, &session, 9);
        let events = std::fs::read_to_string(session.path("events.jsonl")).unwrap_or_default();
        let events = events.lines().map(|l| serde_json::from_str(l).unwrap());
        (f.summary()["features"][0].clone(), events.collect())
    }

    const FOUND: &str = r"..\Animations\hands.ukx";
    const ABSENT: &str = r"..\Textures\hands.ukx";

    #[test]
    fn a_package_tried_and_never_opened_is_a_problem() {
        let (entry, events) = after_opening(&[ABSENT, ABSENT]);
        assert_eq!(entry["state"], "problem");
        assert_eq!(entry["count"], 1);
        assert_eq!(
            entry["first"]["detail"],
            json!({"file": "hands.ukx", "problem": "asked for, never opened"})
        );
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0]["state"], "problem");
    }

    #[test]
    fn a_failed_try_and_an_open_in_any_order_are_seen() {
        for paths in [[ABSENT, FOUND], [FOUND, ABSENT]] {
            let (entry, events) = after_opening(&paths);
            assert_eq!(entry["state"], "seen", "{paths:?}");
            assert_eq!(entry["count"], 1);
            assert_eq!(events.len(), 1, "{events:?}");
        }
    }

    #[test]
    fn a_package_never_asked_for_is_not_seen() {
        let (entry, events) = after_opening(&[r"..\Animations\other.ukx"]);
        assert_eq!(entry["state"], "not_seen");
        assert!(events.is_empty(), "{events:?}");
    }

    /// A machine with two missing functions linked (`b.dll!ghost`, `host.dll!hostfn`), and the
    /// error of calling the first.
    fn ghost_called() -> (Machine, ExecError) {
        let mut m = machine();
        let files = [("a.dll", "a.dll"), ("b.dll", "b_v1.dll")];
        let source: std::collections::HashMap<String, Vec<u8>> =
            files.map(|(k, f)| (k.to_owned(), fixture(f))).into();
        m.set_module_source(Box::new(source));
        let a = m.load_library("a.dll").unwrap();
        let call_ghost = m.get_proc_address(a, "call_ghost").unwrap();
        let error = m.call(call_ghost, &[]).unwrap_err();
        (m, error)
    }

    #[test]
    fn a_missing_function_that_was_called_is_a_problem() {
        let d = tempfile::tempdir().unwrap();
        let session = Session::create(d.path(), 5);
        let (mut m, error) = ghost_called();
        let mut f = standins();
        let mut w = HostWatch::new(&mut m, &f, &[], Path::new("/none"));
        assert!(
            w.step(&mut m, &mut f, 1, 0.1).is_empty(),
            "a function only linked is no event"
        );
        w.finish(&mut m, &mut f, Some(&error), &session, 9);
        // Only read: the error is still the run's own.
        assert_eq!(error.to_string(), "b.dll!ghost not implemented");

        let text = std::fs::read_to_string(session.path("features.json")).unwrap();
        let json: Value = serde_json::from_str(&text).unwrap();
        let entry = |name: &str| {
            let missing = json["missing"].as_array().unwrap();
            let mut found = missing.iter().filter(|e| e["name"] == name);
            let entry = found.next().unwrap().clone();
            assert!(found.next().is_none(), "one entry for {name}");
            entry
        };
        assert_eq!(
            entry("b.dll!ghost"),
            json!({"name": "b.dll!ghost", "called": true})
        );
        assert_eq!(
            entry("host.dll!hostfn"),
            json!({"name": "host.dll!hostfn", "called": false})
        );
        let events = std::fs::read_to_string(session.path("events.jsonl")).unwrap();
        let events: Vec<Value> = events
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0]["kind"], "feature");
        assert_eq!(events[0]["missing"], "b.dll!ghost");
        assert_eq!(events[0]["state"], "problem");
        assert_eq!(events[0]["frame"], 9);
    }

    #[test]
    fn a_good_end_and_an_early_error_are_written_too() {
        // `win_api` is not installed: the run ended before the game was set up.
        for error in [
            None,
            Some(ExecError::Host("/private/someone: broken".into())),
        ] {
            let d = tempfile::tempdir().unwrap();
            let session = Session::create(d.path(), 5);
            let (mut m, mut f) = (machine(), standins());
            let mut w = HostWatch::new(&mut m, &f, &[], Path::new("/none"));
            w.finish(&mut m, &mut f, error.as_ref(), &session, 0);
            let text = std::fs::read_to_string(session.path("features.json")).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), f.summary());
            assert!(!text.contains("someone"), "{text}");
        }
    }

    #[test]
    fn a_features_file_that_cannot_be_written_stops_nothing() {
        let d = tempfile::tempdir().unwrap();
        let session = Session::create(d.path(), 5);
        // A folder in its place: the rename onto it fails.
        std::fs::create_dir_all(session.path("features.json/x")).unwrap();
        let (mut m, error) = ghost_called();
        let mut f = standins();
        let mut w = HostWatch::new(&mut m, &f, &[], Path::new("/none"));
        w.finish(&mut m, &mut f, Some(&error), &session, 1);
        assert!(session.is_off());
        assert_eq!(f.summary()["missing"][0]["called"], true);
    }
}
