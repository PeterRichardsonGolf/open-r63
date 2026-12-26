//! Game speed mode: which way the game's own code runs, in the words of the Settings page. The game
//! decides it (`rs3_launch::backend`); here is only what it will do and what it did.

use std::path::Path;

use rs3_launch::backend::{self, Choice};
use rs3_launch::devenv::native_marker::{self, Deaths, Key};
use rs3_launch::launcher::LastRun;

/// The setting's key in `settings.toml`.
pub const KEY: &str = "exec";
/// Its value for Automatic.
pub const AUTO: &str = "auto";

/// What is said when a setting was saved.
pub(crate) const APPLIES: &str = "It applies the next time a profile starts.";

/// What is known about it beside the setting itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Speed {
    /// Automatic is the fast mode on this system.
    pub auto_is_fast: bool,
    /// This kind of computer has no fast mode at all.
    pub no_fast: bool,
    /// What `RS3_EXEC` asks for: it wins over the setting. The game gets the launcher's variables.
    pub forced: Option<Choice>,
    /// `None`: nothing is known about a last run.
    pub last: Option<Last>,
    /// The runs of this build in the fast mode that ended without a word.
    pub deaths: Deaths,
}

/// How the last run ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Last {
    pub fast: bool,
    /// Why not in the fast mode, when that was wanted.
    pub why: Option<String>,
}

/// What the next start does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Next {
    Safe,
    Fast,
    /// The same, but not after it ended without a word.
    Careful,
}

/// What the game that belongs to this launcher counts its crashes for: the two are built and
/// updated together.
pub(crate) fn game() -> Key {
    Key::here(rs3_launch::build_text!())
}

/// The fast mode needs a processor that runs the game's 32-bit code, and is written for two systems.
const HAS_FAST: bool = cfg!(all(target_arch = "x86_64", any(target_os = "linux", windows)));

impl Speed {
    /// From a few small files, and nothing is changed. What cannot be read is not known.
    pub fn read(data: &Path) -> Self {
        let last = LastRun::read(data).and_then(|run| {
            let fast = match run.exec?.as_str() {
                "native" => true,
                "jit" => false,
                _ => return None,
            };
            let why = run.exec_reason;
            Some(Last { fast, why })
        });
        Self {
            auto_is_fast: backend::DEFAULT_CHOICE != Choice::Jit,
            no_fast: !HAS_FAST,
            forced: backend::asked(std::env::var("RS3_EXEC").ok().as_deref()),
            last,
            deaths: native_marker::deaths(data, &game()),
        }
    }

    /// `auto`: Automatic is set.
    fn next(&self, auto: bool) -> Next {
        match self.forced {
            Some(Choice::Jit) => Next::Safe,
            Some(Choice::Native) => Next::Fast,
            Some(Choice::Auto) => Next::Careful,
            None if auto && self.auto_is_fast => Next::Careful,
            None => Next::Safe,
        }
    }

    /// Automatic can be chosen again although it is set: something is forgotten then.
    pub(crate) fn can_choose_again(&self) -> bool {
        self.deaths.any()
    }

    /// What is said when Automatic was chosen.
    pub(crate) fn when_chosen(&self) -> &'static str {
        if self.deaths.any() && self.next(true) == Next::Careful {
            "The next start tries the fast mode again."
        } else {
            APPLIES
        }
    }

    /// What the choices do here. It is short: with the facts below it, all of it is in view in the
    /// smallest wide window, where a pad cannot scroll it.
    pub(crate) fn help(&self) -> &'static str {
        match self.forced {
            Some(Choice::Jit) => {
                "This setting does not count now. RS3_EXEC is set to jit on this computer, and it \
                 wins: every start uses the safe mode, where a translator runs the game's code."
            }
            Some(Choice::Native) => {
                "This setting does not count now. RS3_EXEC is set to native on this computer, and \
                 it wins: a start uses the fast mode when it can, where your processor runs the \
                 game's code directly."
            }
            Some(Choice::Auto) => {
                "This setting does not count now. RS3_EXEC is set to auto on this computer, and \
                 it wins: a start uses the fast mode when it can, where your processor runs the \
                 game's code directly."
            }
            None if self.auto_is_fast => {
                "Automatic, the default, uses the fast mode when it can: your processor runs the \
                 game's code directly. Safe uses the safe mode: a translator runs it, which is \
                 slower. Try Safe when the game crashes."
            }
            None if self.no_fast => {
                "Both choices use the safe mode on this computer: a translator runs the game's code. \
                 The fast mode, where the processor runs it directly, needs Linux or Windows on an \
                 x86-64 processor."
            }
            None => {
                "On Windows both choices use the safe mode for now: a translator runs the game's \
                 code, which is slower. The fast mode is still being tested. When it is ready, \
                 Automatic, the default, will use it."
            }
        }
    }

    /// The facts below that. `auto`: Automatic is set.
    pub(crate) fn pairs(&self, auto: bool) -> Vec<(&'static str, String)> {
        let mut out = vec![("LAST RUN", self.last_text())];
        out.extend(self.next_text(auto).map(|t| ("NEXT START", t.into())));
        out
    }

    /// The last run gave way because the fast mode had ended without a word.
    fn gave_way(&self) -> bool {
        let why = self.last.as_ref().and_then(|l| l.why.as_deref());
        why.is_some_and(native_marker::is_death)
    }

    fn last_text(&self) -> String {
        match &self.last {
            // Such a run could not write how it ran.
            None if self.deaths.new > 0 => "Fast mode. It ended without a report.".into(),
            None => "Not known".into(),
            // Its report could not be written.
            Some(l) if l.fast && self.deaths.new > 0 => "Fast mode. It ended without a report.".into(),
            Some(l) if l.fast => "Fast mode".into(),
            Some(_) if self.gave_way() => {
                "Safe mode, because the fast mode had ended without a report.".into()
            }
            Some(Last { why: Some(why), .. }) => {
                format!("Safe mode, because the fast mode could not start: {why}.")
            }
            Some(_) if self.auto_is_fast => "Safe mode, as it was chosen.".into(),
            Some(_) if self.no_fast => "Safe mode, as always on this computer.".into(),
            Some(_) => "Safe mode, as always on Windows for now.".into(),
        }
    }

    /// Only after the fast mode ended without a word.
    fn next_text(&self, auto: bool) -> Option<&'static str> {
        if self.next(auto) != Next::Careful {
            None
        } else if self.deaths.stay() {
            Some(
                "Safe mode, because the fast mode ended more than once without a report. Pick \
                 Automatic again, or update Open-R63, to try the fast mode.",
            )
        } else if self.deaths.new > 0 || self.deaths.unsure {
            Some("Safe mode, this one time. Pick Automatic again to try the fast mode at once.")
        } else {
            self.gave_way().then_some("It tries the fast mode again.")
        }
    }
}
