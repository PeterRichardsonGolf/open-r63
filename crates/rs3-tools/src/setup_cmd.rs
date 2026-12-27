//! `rs3 setup`: first-start setup from the command line. It finds the game folder, runs the
//! setup (see `rs3_launch::setup::run`), asks its questions on the terminal and says what it did.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rs3_launch::names::Names;
use rs3_launch::setup::run::{Ask, Part, Progress, SetupReport, run_setup};
use rs3_launch::setup::size_text;
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::steam::{find_installs, steam_roots};
use rs3_launch::setup::stocklist::StockList;

/// How the questions are answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    /// `--yes`: every question is answered yes, except a refresh of a mod profile setup made
    /// earlier (that one needs an answer typed in).
    Yes,
    /// No terminal to ask in and no `--yes`: every question is answered no.
    No,
    /// The player answers on the terminal.
    Ask,
}

/// Asks the player questions and shows each with its answer.
struct Prompt<'a> {
    answers: Answers,
    /// A terminal to type answers in.
    terminal: bool,
    input: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
}

impl Prompt<'_> {
    /// A line typed by the player, trimmed; `None` at the end of the input.
    fn line(&mut self) -> Option<String> {
        let _ = self.out.flush();
        let mut s = String::new();
        match self.input.read_line(&mut s) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(s.trim().to_string()),
        }
    }

    fn yes_no(&mut self, question: &str) -> bool {
        match self.answers {
            Answers::Yes => {
                let _ = writeln!(self.out, "{question} [y/n] yes (--yes)");
                true
            }
            Answers::No => {
                let _ = writeln!(self.out, "{question} [y/n] no (no terminal to answer in; --yes answers yes)");
                false
            }
            Answers::Ask => self.typed_yes_no(question),
        }
    }

    /// A yes that must be typed in: `--yes` does not give it. Without a terminal it is no.
    fn explicit_yes_no(&mut self, question: &str) -> bool {
        if self.answers == Answers::Ask || self.terminal {
            return self.typed_yes_no(question);
        }
        let _ = writeln!(self.out, "{question} [y/n] no (this needs an answer typed in; --yes does not give it)");
        false
    }

    fn typed_yes_no(&mut self, question: &str) -> bool {
        loop {
            let _ = write!(self.out, "{question} [y/n] ");
            match self.line().map(|l| l.to_ascii_lowercase()).as_deref() {
                None => {
                    let _ = writeln!(self.out);
                    return false;
                }
                Some("y" | "yes") => return true,
                Some("n" | "no") => return false,
                Some(_) => {
                    let _ = writeln!(self.out, "Please answer y or n.");
                }
            }
        }
    }

    /// The answer to a setup question: a refresh of a mod profile needs a typed yes (it copies
    /// the mod files again, up to about a gigabyte); the rest take `--yes`.
    fn answer(&mut self, a: &Ask, data: &Path) -> bool {
        match a {
            Ask::RefreshMod(_) => self.explicit_yes_no(&ask_text(a, data)),
            _ => self.yes_no(&ask_text(a, data)),
        }
    }

    /// One of `options` (by index). Without a terminal (or with `--yes`) it is the first one.
    fn choose(&mut self, question: &str, options: &[String]) -> Option<usize> {
        let _ = writeln!(self.out, "{question}");
        for (i, o) in options.iter().enumerate() {
            let _ = writeln!(self.out, "  {}. {o}", i + 1);
        }
        if self.answers != Answers::Ask {
            let _ = writeln!(self.out, "Using the first one (give --game to choose another).");
            return options.first().map(|_| 0);
        }
        loop {
            let _ = write!(self.out, "Number (1-{}): ", options.len());
            let line = self.line()?;
            match line.parse::<usize>() {
                Ok(n) if (1..=options.len()).contains(&n) => return Some(n - 1),
                _ => {
                    let _ = writeln!(self.out, "Please type a number from 1 to {}.", options.len());
                }
            }
        }
    }

    /// A folder typed by the player; `None` without a terminal, at the end of the input, or for
    /// an empty line.
    fn path(&mut self, question: &str) -> Option<PathBuf> {
        if self.answers != Answers::Ask {
            return None;
        }
        let _ = write!(self.out, "{question} ");
        let line = self.line()?;
        let line = line.trim_matches(|c| c == '"' || c == '\'');
        (!line.is_empty()).then(|| PathBuf::from(line))
    }
}

pub fn run(game: Option<PathBuf>, yes: bool) -> Result<ExitCode, String> {
    let terminal = std::io::stdin().is_terminal();
    let answers = if yes {
        Answers::Yes
    } else if terminal {
        Answers::Ask
    } else {
        Answers::No
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    let mut prompt = Prompt { answers, terminal, input: &mut input, out: &mut out };
    let data = rs3_launch::devenv::data_dir();
    let game = match game {
        Some(g) => g,
        None => find_game(&data, &mut prompt)?,
    };
    println!("Checking {} ...", game.display());
    let stock = StockList::load_builtin();
    // A line that is written over, so only for a terminal.
    let mut copying = Copying::default();
    let mut progress = |p: Progress<'_>| {
        if let Some(line) = copying.line(p).filter(|_| std::io::stdout().is_terminal()) {
            print!("\r{line}");
            let _ = std::io::stdout().flush();
        }
        true
    };
    let result = run_setup(
        &game,
        &data,
        &stock,
        Part::All,
        &mut |a| prompt.answer(a, &data),
        &mut progress,
    );
    if copying.shown.is_some() && std::io::stdout().is_terminal() {
        println!();
    }
    let report = result.map_err(|e| e.to_string())?;
    let shown = SetupState::load(&data).map(|s| s.game_dir).unwrap_or(game);
    for line in report_lines(&shown, &data, &report) {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
}

/// How far the copy of the mod files is, for a line of the terminal.
#[derive(Default)]
struct Copying {
    /// The percentage said last.
    shown: Option<u64>,
}

impl Copying {
    /// The line, when it says something new.
    fn line(&mut self, p: Progress<'_>) -> Option<String> {
        let percent = p.bytes_done.min(p.bytes) * 100 / p.bytes.max(1);
        if self.shown.replace(percent) == Some(percent) {
            return None;
        }
        Some(format!("Copying mod files: {percent}% of {}   ", size_text(p.bytes)))
    }
}

/// The game folder when `--game` is not given: the last setup's, else Steam's install (a choice
/// when there are several), else one the player types.
fn find_game(data: &Path, prompt: &mut Prompt) -> Result<PathBuf, String> {
    if let Some(s) = SetupState::load(data)
        && s.game_dir.is_dir()
    {
        println!("Using the game folder of the last setup: {} (give --game to use another).", s.game_dir.display());
        return Ok(s.game_dir);
    }
    let installs = find_installs(&steam_roots(|k| std::env::var_os(k)));
    match installs.as_slice() {
        [one] => {
            println!("Found Rainbow Six 3 in Steam: {}", shown_path(&one.game_dir).display());
            Ok(one.game_dir.clone())
        }
        [] => {
            println!("No Steam install of Rainbow Six 3 was found.");
            prompt
                .path("Type the game folder (the one that holds System and Maps), or press Enter to stop:")
                .ok_or_else(|| "No game folder: run `rs3 setup --game <folder>`.".to_string())
        }
        several => {
            let names: Vec<String> = several.iter().map(|i| shown_path(&i.game_dir).display().to_string()).collect();
            let i = prompt
                .choose("Rainbow Six 3 is installed in more than one Steam library:", &names)
                .ok_or_else(|| "No game folder chosen: run `rs3 setup --game <folder>`.".to_string())?;
            Ok(several[i].game_dir.clone())
        }
    }
}

/// A path as the player knows it (without a Windows `\\?\` prefix).
fn shown_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// At most this many paths are named in a list; the rest are counted.
const NAMED: usize = 20;

/// A setup question in plain words, about the profiles in the data folder `data`.
fn ask_text(a: &Ask, data: &Path) -> String {
    match a {
        Ask::ImportPack(p) => format!(
            "A Community Edition pack is at {}. Make mod profiles from it? (Its files are copied; the pack folder is not changed.)",
            p.display()
        ),
        Ask::VerifyInSteam => "Stock game files were changed, or mods were copied into the game folder. \
             The mod profiles keep their own copy of the mods. To play vanilla, run Steam's Verify integrity \
             of game files for Rainbow Six 3 (the game's Properties, Installed Files) now. Did it finish?"
            .into(),
        Ask::RefreshMod(name) => format!(
            "Setup made the mod profile \"{}\" before. Copy its mod files from the folder again? \
             Its saves and key binds are kept either way.",
            Names::of(data).shown(name)
        ),
    }
}

/// `n` with its noun, `1 file` or `3 files`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What setup did, in plain words. Paths in the data folder `data` are shown relative to it.
fn report_lines(game: &Path, data: &Path, r: &SetupReport) -> Vec<String> {
    let f = &r.folder;
    let names = Names::of(data);
    let mut out = vec![format!("Game folder: {}", game.display())];
    if f.is_clean() {
        out.push("It holds the stock 1.60 game, unchanged.".into());
    } else {
        if !f.changed.is_empty() {
            out.push(format!("{} of the stock game changed.", count(f.changed.len(), "file", "files")));
        }
        if !f.added.is_empty() {
            out.push(format!("{} added to the stock game.", count(f.added.len(), "file", "files")));
        }
        if !f.mods.is_empty() {
            out.push(format!("Mods found in the folder: {}.", f.mods.join(", ")));
        }
    }
    if !f.unused_natives.is_empty() {
        out.push(format!(
            "Turned off for Open-R63 (they would replace parts of it): {}.",
            f.unused_natives.join(", ")
        ));
    }
    if !r.profiles_made.is_empty() {
        out.push(format!(
            "Mod profiles made: {}.",
            names.all(&r.profiles_made)
        ));
    }
    if !r.left_out.is_empty() {
        let left = r.left_out.iter();
        let left = left.map(|n| names.shown_or(n, r.titles.get(n).map(String::as_str)));
        out.push(format!(
            "Not made again, because you renamed or removed them: {}. An import brings them back.",
            left.collect::<Vec<_>>().join(", ")
        ));
    }
    if !r.profiles_refreshed.is_empty() {
        out.push(format!(
            "Mod profiles copied again: {}.",
            names.all(&r.profiles_refreshed)
        ));
    }
    for (profile, layers) in &r.on_kept_layers {
        out.push(format!(
            "Mod profile {} uses {} already in the data folder, left as {} (not copied again): {}.",
            names.shown(profile),
            if layers.len() == 1 { "a layer" } else { "layers" },
            if layers.len() == 1 { "it was" } else { "they were" },
            layers.join(", ")
        ));
    }
    out.extend(r.renamed.iter().map(ToString::to_string));
    if r.layer_bytes > 0 {
        out.push(format!("Mod files copied: {}.", size_text(r.layer_bytes)));
    }
    if r.legacy_moved {
        out.push("Saves of the old .run/overlay folder moved into the vanilla profile.".into());
    }
    if !r.copies.copied.is_empty() {
        out.push(format!(
            "Saves and key binds copied into the profiles: {}.",
            count(r.copies.copied.len(), "file", "files")
        ));
    }
    if !r.copies.already_there.is_empty() {
        out.push(format!(
            "Saves and key binds already in the profiles: {}.",
            count(r.copies.already_there.len(), "file", "files")
        ));
    }
    if !r.copies.skipped_existing.is_empty() {
        out.push(format!(
            "Saves and key binds in the profiles that differ from the folder's, kept as they were: {}:",
            count(r.copies.skipped_existing.len(), "file", "files")
        ));
        for p in r.copies.skipped_existing.iter().take(NAMED) {
            out.push(format!("  {}", p.strip_prefix(data).unwrap_or(p).display()));
        }
        if r.copies.skipped_existing.len() > NAMED {
            out.push(format!("  ... and {} more", r.copies.skipped_existing.len() - NAMED));
        }
    }
    for f in &r.folder.unreadable {
        out.push(format!("Could not read {f}, so it counts as changed."));
    }
    for (pack, e) in &r.pack_errors {
        out.push(format!("Could not make mod profiles from the pack at {}: {e}", pack.display()));
    }
    for f in &r.verify_left {
        if f.eq_ignore_ascii_case("system/ravenshield.ini") {
            out.push(format!("Steam's Verify did not restore {f}: remove its mod lines or delete it, then `rs3 setup` again."));
        } else {
            out.push(format!("Steam's Verify did not restore {f}."));
        }
    }
    if r.vanilla_ready {
        out.push("Vanilla is ready: start it with `rs3 play`.".into());
    } else {
        out.push("Vanilla cannot start yet. Run Steam's Verify integrity of game files, then `rs3 setup` again.".into());
    }
    if !r.pack_profiles_unverified.is_empty() {
        out.push(format!(
            "Mod profiles from the pack ({}) run on top of the game folder, which Steam has not verified yet: \
             some stock files may still be changed until Verify is done.",
            names.all(&r.pack_profiles_unverified)
        ));
    }
    if !r.profiles_made.is_empty() || !r.profiles_refreshed.is_empty() {
        out.push("Start a mod profile with `rs3 play --profile <name>` (`rs3 mods list` shows them all).".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs3_launch::modimport::Renamed;

    fn ask<T>(answers: Answers, typed: &str, f: impl FnOnce(&mut Prompt) -> T) -> (T, String) {
        let mut input = typed.as_bytes();
        let mut out = Vec::new();
        let t = f(&mut Prompt { answers, terminal: false, input: &mut input, out: &mut out });
        (t, String::from_utf8(out).unwrap())
    }

    #[test]
    fn yes_no_reads_until_an_answer() {
        let (a, shown) = ask(Answers::Ask, "maybe\nY\n", |p| p.yes_no("Go?"));
        assert!(a);
        assert!(shown.contains("Please answer y or n."), "{shown}");
        assert!(!ask(Answers::Ask, "no\n", |p| p.yes_no("Go?")).0);
        assert!(!ask(Answers::Ask, "", |p| p.yes_no("Go?")).0, "the end of the input is no");
    }

    #[test]
    fn yes_and_no_terminal_never_read_and_say_so() {
        let (a, shown) = ask(Answers::Yes, "n\n", |p| p.yes_no("Go?"));
        assert!(a && shown.contains("yes (--yes)"), "{shown}");
        let (a, shown) = ask(Answers::No, "y\n", |p| p.yes_no("Go?"));
        assert!(!a && shown.contains("no (no terminal"), "{shown}");
        assert_eq!(ask(Answers::Yes, "/typed\n", |p| p.path("Where?")).0, None);
    }

    #[test]
    fn choose_takes_a_number_in_range() {
        let opts = vec!["a".to_string(), "b".to_string()];
        assert_eq!(ask(Answers::Ask, "3\nx\n2\n", |p| p.choose("Which?", &opts)).0, Some(1));
        assert_eq!(ask(Answers::Ask, "", |p| p.choose("Which?", &opts)).0, None);
        assert_eq!(ask(Answers::No, "2\n", |p| p.choose("Which?", &opts)).0, Some(0));
    }

    #[test]
    fn a_typed_path_loses_its_quotes() {
        let typed = "\"/games/Rainbow Six 3 Gold\"\n";
        assert_eq!(ask(Answers::Ask, typed, |p| p.path("Where?")).0, Some(PathBuf::from("/games/Rainbow Six 3 Gold")));
        assert_eq!(ask(Answers::Ask, "\n", |p| p.path("Where?")).0, None);
    }

    #[test]
    fn the_report_names_turned_off_natives_and_the_verify_step() {
        let mut r = SetupReport::default();
        r.folder.added = vec!["System/d3d8.dll".into(), "Mods/Zombies.mod".into()];
        r.folder.mods = vec!["Zombies".into()];
        r.folder.unused_natives = vec!["System/d3d8.dll".into()];
        r.profiles_made = vec!["zombies".into()];
        r.layer_bytes = 2_400_000;
        let text = report_lines(Path::new("/g"), Path::new("/d"), &r).join("\n");
        assert!(text.contains("2 files added to the stock game."), "{text}");
        assert!(text.contains("Mods found in the folder: Zombies."), "{text}");
        assert!(text.contains("Turned off for Open-R63 (they would replace parts of it): System/d3d8.dll."), "{text}");
        assert!(text.contains("Mod files copied: 2 MB."), "{text}");
        assert!(text.contains("Run Steam's Verify integrity of game files, then `rs3 setup` again."), "{text}");
        r.vanilla_ready = true;
        assert!(report_lines(Path::new("/g"), Path::new("/d"), &r).join("\n").contains("Vanilla is ready"));
    }

    #[test]
    fn a_refresh_needs_a_typed_yes() {
        let (q, data) = (Ask::RefreshMod("zombies".into()), Path::new("/d"));
        assert!(ask_text(&q, data).contains("the mod profile \"Zombies\" before"));
        let (a, shown) = ask(Answers::Yes, "y\n", |p| p.answer(&q, data));
        assert!(!a, "--yes without a terminal does not refresh");
        assert!(shown.contains("needs an answer typed in"), "{shown}");
        assert!(
            ask(Answers::Yes, "", |p| p.answer(&Ask::VerifyInSteam, data)).0,
            "other questions take --yes"
        );
        // --yes with a terminal: the refresh is asked there.
        let mut input = "y\n".as_bytes();
        let mut out = Vec::new();
        let mut p = Prompt { answers: Answers::Yes, terminal: true, input: &mut input, out: &mut out };
        assert!(p.answer(&q, data));
        assert!(ask(Answers::Ask, "y\n", |p| p.answer(&q, data)).0);
    }

    #[test]
    fn the_report_names_skipped_saves_kept_layers_and_verify_leftovers() {
        let mut r = SetupReport::default();
        r.copies.skipped_existing = vec![PathBuf::from("/d/overlay/Save/Profiles/user.ini")];
        r.copies.already_there = vec![PathBuf::from("/d/overlay/Save/Plan/a.pln"); 3];
        r.on_kept_layers = vec![("zombies".into(), vec!["zombies".into()])];
        r.verify_left = vec!["System/RavenShield.ini".into()];
        r.pack_profiles_unverified = vec!["overhaul".into()];
        let text = report_lines(Path::new("/g"), Path::new("/d"), &r).join("\n");
        assert!(text.contains("  overlay/Save/Profiles/user.ini"), "{text}");
        assert!(
            text.contains("Saves and key binds already in the profiles: 3 files."),
            "{text}"
        );
        assert!(
            !text.contains("a.pln"),
            "identical files are counted, not named: {text}"
        );
        assert!(
            text.contains("Mod profile Zombies uses a layer already in the data folder"),
            "{text}"
        );
        assert!(text.contains("Steam's Verify did not restore System/RavenShield.ini: remove its mod lines or delete it"), "{text}");
        assert!(
            text.contains(
                "Mod profiles from the pack (RvS: Community Edition) run on top of the game folder"
            ),
            "{text}"
        );
        r.copies.skipped_existing = (0..25)
            .map(|i| PathBuf::from(format!("/d/overlay/Save/{i}")))
            .collect();
        let text = report_lines(Path::new("/g"), Path::new("/d"), &r).join("\n");
        assert!(text.contains("... and 5 more"), "{text}");
    }

    #[test]
    fn the_copy_says_each_percentage_once() {
        let mut c = Copying::default();
        let at = |bytes_done| Progress { bytes_done, bytes: 4_000_000_000, ..Progress::default() };
        assert_eq!(c.line(at(0)).unwrap().trim(), "Copying mod files: 0% of 4.0 GB");
        assert_eq!(c.line(at(1_000)), None);
        assert_eq!(c.line(at(1_800_000_000)).unwrap().trim(), "Copying mod files: 45% of 4.0 GB");
        // A file that grew since it was planned.
        assert!(c.line(at(5_000_000_000)).unwrap().contains("100%"));
        assert_eq!(c.line(Progress::default()).unwrap().trim(), "Copying mod files: 0% of under 1 MB");
    }

    #[test]
    fn the_report_names_what_was_left_out() {
        let r = SetupReport { left_out: vec!["zombies".into()], ..SetupReport::default() };
        let text = report_lines(Path::new("/g"), Path::new("/d"), &r).join("\n");
        assert!(
            text.contains("you renamed or removed them: Zombies."),
            "{text}"
        );
    }

    #[test]
    fn the_report_says_the_names_that_players_know() {
        let d = tempfile::tempdir().unwrap();
        rs3_launch::modprofile::ModProfile {
            name: "randomops".into(),
            title: Some("Random Ops".into()),
            ..rs3_launch::modprofile::ModProfile::vanilla()
        }
        .save(d.path())
        .unwrap();
        let r = SetupReport {
            profiles_made: vec!["overhaul".into(), "randomops".into()],
            profiles_refreshed: vec!["merc2".into()],
            left_out: vec!["ironwrath".into(), "patrol".into()],
            titles: [("patrol".into(), "Night Patrol".into())].into(),
            on_kept_layers: vec![("randomops".into(), vec!["randomops".into()])],
            pack_profiles_unverified: vec!["overhaul".into()],
            ..SetupReport::default()
        };
        let text = report_lines(Path::new("/g"), d.path(), &r).join("\n");
        for want in [
            "Mod profiles made: RvS: Community Edition, Random Ops.",
            "Mod profiles copied again: Mercenaries 2.",
            "removed them: Iron Wrath, Night Patrol. An import",
            "Mod profile Random Ops uses a layer",
            "from the pack (RvS: Community Edition) run",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
    }

    #[test]
    fn the_report_says_which_mod_got_another_layer_name() {
        let renamed = Renamed { from: "smart-target".into(), to: "smart-target-2".into() };
        let r = SetupReport { renamed: vec![renamed.clone()], ..SetupReport::default() };
        let lines = report_lines(Path::new("/g"), Path::new("/d"), &r);
        assert_eq!(lines.iter().filter(|l| **l == renamed.to_string()).count(), 1, "{lines:?}");
        assert!(renamed.to_string().contains("smart-target-2"));
    }

    #[test]
    fn a_verbatim_prefix_is_not_shown() {
        assert_eq!(shown_path(Path::new(r"\\?\C:\Games\RS3")), PathBuf::from(r"C:\Games\RS3"));
        assert_eq!(shown_path(Path::new("/games/rs3")), PathBuf::from("/games/rs3"));
    }
}
