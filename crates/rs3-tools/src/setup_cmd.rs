//! `rs3 setup`: first-start setup from the command line. It finds the game folder, runs the
//! setup (see `rs3_launch::setup::run`), asks its questions on the terminal and says what it did.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rs3_launch::setup::run::{Ask, SetupReport, run_setup};
use rs3_launch::setup::state::SetupState;
use rs3_launch::setup::steam::{find_installs, steam_roots};
use rs3_launch::setup::stocklist::StockList;

/// How the questions are answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    /// `--yes`: every question is answered yes.
    Yes,
    /// No terminal to ask in and no `--yes`: every question is answered no.
    No,
    /// The player answers on the terminal.
    Ask,
}

/// Asks the player questions and shows each with its answer.
struct Prompt<'a> {
    answers: Answers,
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
            Answers::Ask => loop {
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
            },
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
    let answers = if yes {
        Answers::Yes
    } else if std::io::stdin().is_terminal() {
        Answers::Ask
    } else {
        Answers::No
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    let mut prompt = Prompt { answers, input: &mut input, out: &mut out };
    let data = rs3_launch::devenv::data_dir();
    let game = match game {
        Some(g) => g,
        None => find_game(&data, &mut prompt)?,
    };
    println!("Checking {} ...", game.display());
    let stock = StockList::load_builtin();
    let report = run_setup(&game, &data, &stock, &mut |a| prompt.yes_no(&ask_text(a)))?;
    let shown = SetupState::load(&data).map(|s| s.game_dir).unwrap_or(game);
    for line in report_lines(&shown, &report) {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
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
            println!("Found Rainbow Six 3 in Steam: {}", one.game_dir.display());
            Ok(one.game_dir.clone())
        }
        [] => {
            println!("No Steam install of Rainbow Six 3 was found.");
            prompt
                .path("Type the game folder (the one that holds System and Maps), or press Enter to stop:")
                .ok_or_else(|| "No game folder: run `rs3 setup --game <folder>`.".to_string())
        }
        several => {
            let names: Vec<String> = several.iter().map(|i| i.game_dir.display().to_string()).collect();
            let i = prompt
                .choose("Rainbow Six 3 is installed in more than one Steam library:", &names)
                .ok_or_else(|| "No game folder chosen: run `rs3 setup --game <folder>`.".to_string())?;
            Ok(several[i].game_dir.clone())
        }
    }
}

/// A setup question in plain words.
fn ask_text(a: &Ask) -> String {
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
            "Setup made the mod profile \"{name}\" before. Copy its mod files from the folder again? \
             Its saves and key binds are kept either way."
        ),
    }
}

/// `n` with its noun, `1 file` or `3 files`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A size for the player: `under 1 MB`, `640 MB`, `1.1 GB`.
fn size_text(bytes: u64) -> String {
    const MB: f64 = 1_000_000.0;
    let b = bytes as f64;
    if b < MB {
        "under 1 MB".into()
    } else if b < 1000.0 * MB {
        format!("{:.0} MB", b / MB)
    } else {
        format!("{:.1} GB", b / (1000.0 * MB))
    }
}

/// What setup did, in plain words.
fn report_lines(game: &Path, r: &SetupReport) -> Vec<String> {
    let f = &r.folder;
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
        out.push(format!("Mod profiles made: {}.", r.profiles_made.join(", ")));
    }
    if !r.profiles_refreshed.is_empty() {
        out.push(format!("Mod profiles copied again: {}.", r.profiles_refreshed.join(", ")));
    }
    if r.layer_bytes > 0 {
        out.push(format!("Copied into mod layers: {}.", size_text(r.layer_bytes)));
    }
    if !r.copies.copied.is_empty() {
        out.push(format!(
            "Saves and key binds copied into the profiles: {}.",
            count(r.copies.copied.len(), "file", "files")
        ));
    }
    if !r.copies.skipped_existing.is_empty() {
        out.push(format!(
            "Saves and key binds already in the profiles, kept as they were: {}.",
            count(r.copies.skipped_existing.len(), "file", "files")
        ));
    }
    for (pack, e) in &r.pack_errors {
        out.push(format!("Could not make mod profiles from the pack at {}: {e}", pack.display()));
    }
    if r.vanilla_ready {
        out.push("Vanilla is ready: start it with `rs3 play`.".into());
    } else {
        out.push("Vanilla cannot start yet. Run Steam's Verify integrity of game files, then `rs3 setup` again.".into());
    }
    if !r.profiles_made.is_empty() || !r.profiles_refreshed.is_empty() {
        out.push("Start a mod profile with `rs3 play --profile <name>` (`rs3 mods list` shows them all).".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask<T>(answers: Answers, typed: &str, f: impl FnOnce(&mut Prompt) -> T) -> (T, String) {
        let mut input = typed.as_bytes();
        let mut out = Vec::new();
        let t = f(&mut Prompt { answers, input: &mut input, out: &mut out });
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
    fn sizes_read_in_mb_and_gb() {
        assert_eq!(size_text(1), "under 1 MB");
        assert_eq!(size_text(640_400_000), "640 MB");
        assert_eq!(size_text(1_120_000_000), "1.1 GB");
    }

    #[test]
    fn the_report_names_turned_off_natives_and_the_verify_step() {
        let mut r = SetupReport::default();
        r.folder.added = vec!["System/d3d8.dll".into(), "Mods/Zombies.mod".into()];
        r.folder.mods = vec!["Zombies".into()];
        r.folder.unused_natives = vec!["System/d3d8.dll".into()];
        r.profiles_made = vec!["zombies".into()];
        r.layer_bytes = 2_400_000;
        let text = report_lines(Path::new("/g"), &r).join("\n");
        assert!(text.contains("2 files added to the stock game."), "{text}");
        assert!(text.contains("Mods found in the folder: Zombies."), "{text}");
        assert!(text.contains("Turned off for Open-R63 (they would replace parts of it): System/d3d8.dll."), "{text}");
        assert!(text.contains("Copied into mod layers: 2 MB."), "{text}");
        assert!(text.contains("Run Steam's Verify integrity of game files, then `rs3 setup` again."), "{text}");
        r.vanilla_ready = true;
        assert!(report_lines(Path::new("/g"), &r).join("\n").contains("Vanilla is ready"));
    }
}
