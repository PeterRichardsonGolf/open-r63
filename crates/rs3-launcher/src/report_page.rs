//! "Report a problem": the windows that make the zip and open the bug form. They lie over any page
//! and any other window. Nothing is sent from here: the player attaches the zip in the web browser.

use rs3_launch::launcher::report::{Report, Run, size_text};

use crate::state::{Action, Dialog, Effect};

/// What a button of these windows does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Do {
    /// Opens them, about the run that crashed when there is one.
    Open,
    Make,
    Older,
    Newer,
    Folder,
    Form,
    Copy,
    Close,
}

impl Do {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "REPORT A PROBLEM",
            Self::Make => "MAKE THE ZIP",
            Self::Older => "OLDER RUN",
            Self::Newer => "NEWER RUN",
            Self::Folder => "OPEN THE FOLDER",
            Self::Form => "OPEN THE BUG FORM",
            Self::Copy => "COPY THE ADDRESS",
            Self::Close => "CLOSE",
        }
    }
}

enum Step {
    Ask,
    Making,
    Ready(Report),
    Form(Report),
}

pub(crate) struct ReportPage {
    /// An answer to an older question does not count.
    turn: u64,
    /// The newest first.
    runs: Vec<Run>,
    /// The one that goes in.
    at: usize,
    /// It crashed just now, so it is the one.
    wanted: Option<String>,
    step: Step,
    pub dialog: Dialog,
}

const CLOSE: Action = Action::Report(Do::Close);

impl ReportPage {
    pub fn new(turn: u64, wanted: Option<String>) -> Self {
        let mut p = Self {
            turn,
            runs: Vec::new(),
            at: 0,
            wanted,
            step: Step::Ask,
            dialog: Dialog::default(),
        };
        p.ask();
        p
    }

    pub fn runs_read(&mut self, runs: Vec<Run>) {
        if !matches!(self.step, Step::Ask) {
            return;
        }
        let wanted = self.wanted.as_deref();
        let at = runs.iter().position(|r| Some(r.name.as_str()) == wanted);
        self.at = at.unwrap_or(0);
        self.runs = runs;
        self.ask();
    }

    fn show(&mut self, dialog: Dialog) {
        self.dialog = Dialog {
            back: Some(CLOSE),
            ..dialog
        };
    }

    fn ask(&mut self) {
        let mut buttons = vec![Action::Report(Do::Make)];
        if self.runs.len() > 1 {
            buttons.extend([Do::Older, Do::Newer].map(Action::Report));
        }
        buttons.push(CLOSE);
        let run = match self.runs.get(self.at) {
            None => "No game has run yet. The launcher's log goes in.".into(),
            Some(r) => {
                let newest = if self.at == 0 { ", the newest" } else { "" };
                let crashed = if r.crashed { ". It crashed." } else { "." };
                format!("{}{newest}{crashed}", r.when)
            }
        };
        self.show(Dialog {
            title: "REPORT A PROBLEM".into(),
            text: "This packs the logs, your settings and facts about this computer into one zip. \
                   Your name and your folders are taken out. Open-R63 sends nothing: you attach the \
                   zip to a bug report on GitHub yourself. That page is public, so everybody can \
                   read it."
                .into(),
            pairs: vec![("GAME RUN".into(), run)],
            focus: self.dialog.focus.min(buttons.len() - 1),
            buttons,
            primary: true,
            width: 700.0,
            ..Dialog::default()
        });
    }

    /// The zip is being written: a launcher that ends now would leave half of one.
    pub fn is_making(&self) -> bool {
        matches!(self.step, Step::Making)
    }

    pub fn making(&mut self) {
        self.step = Step::Making;
        self.show(Dialog {
            title: "MAKING THE ZIP".into(),
            text: "The files are read and cleaned. This takes a few seconds.".into(),
            buttons: vec![CLOSE],
            width: 700.0,
            ..Dialog::default()
        });
    }

    /// The zip was made, or not: why.
    pub fn made(&mut self, turn: u64, how: Result<Report, String>) {
        if turn != self.turn || !matches!(self.step, Step::Making) {
            return;
        }
        match how {
            Ok(report) => {
                self.step = Step::Ready(report);
                self.ready();
            }
            Err(why) => {
                self.step = Step::Ask;
                self.show(Dialog {
                    title: "THE ZIP WAS NOT MADE".into(),
                    text: why,
                    buttons: vec![Action::Report(Do::Make), CLOSE],
                    focus: 1,
                    width: 700.0,
                    ..Dialog::default()
                });
            }
        }
    }

    fn ready(&mut self) {
        let Step::Ready(r) = &self.step else { return };
        let name = r.zip.file_name().unwrap_or_default().to_string_lossy();
        // The list may be longer than the window shows at once.
        let files = match r.files.len() {
            1 => "1 file".to_string(),
            n => format!("{n} files"),
        };
        let left: Vec<String> = r
            .left_out
            .iter()
            .map(|(name, why)| format!("{name} ({why})"))
            .collect();
        let dialog = Dialog {
            title: "THE ZIP IS READY".into(),
            text: format!(
                "{name}, {}, {files}. It is in the folder \"reports\" of your player folder. The \
                 cleaning cannot know every name: open the folder and look into the zip before you \
                 attach it. Then open the bug form, and drag the zip into it.",
                size_text(r.size)
            ),
            lines: r
                .files
                .iter()
                .map(|(name, size)| format!("{name}, {}", size_text(*size)))
                .collect(),
            note: if left.is_empty() {
                String::new()
            } else {
                format!("Left out: {}.", left.join(", "))
            },
            buttons: [Do::Folder, Do::Form, Do::Close]
                .map(Action::Report)
                .into(),
            width: 700.0,
            ..Dialog::default()
        };
        self.show(dialog);
    }

    fn form(&mut self, copied: bool) {
        let Step::Form(r) = &self.step else { return };
        let address = r.form.clone();
        self.show(Dialog {
            title: "THE BUG FORM".into(),
            text: "The form opens in your web browser. The address below has your version and \
                   system in it, and nothing else. Say what happened, and drag the zip into it: it \
                   is in the folder \"reports\" of your player folder. The cleaning cannot know every \
                   name, so look into the zip first. If no page came up, copy the address and open \
                   it yourself."
                .into(),
            path_key: "ADDRESS",
            path: Some(address),
            path_whole: true,
            tail: if copied {
                "The address is copied, with your version and system in it.".into()
            } else {
                String::new()
            },
            buttons: [Do::Copy, Do::Folder, Do::Close]
                .map(Action::Report)
                .into(),
            focus: if copied { 0 } else { 2 },
            width: 700.0,
            ..Dialog::default()
        });
    }

    /// Does what a button says, but for [`Do::Open`] and [`Do::Close`].
    pub fn run(&mut self, d: Do) -> Vec<Effect> {
        match (d, &self.step) {
            (Do::Make, Step::Ask) => {
                let run = self.runs.get(self.at).map(|r| r.name.clone());
                self.making();
                return vec![Effect::MakeReport(self.turn, run)];
            }
            (Do::Older, Step::Ask) if self.at + 1 < self.runs.len() => {
                self.at += 1;
                self.ask();
            }
            (Do::Newer, Step::Ask) if self.at > 0 => {
                self.at -= 1;
                self.ask();
            }
            (Do::Folder, Step::Ready(r) | Step::Form(r)) => {
                let dir = r.zip.parent().map(Into::into);
                return dir.map(Effect::OpenFile).into_iter().collect();
            }
            (Do::Form, Step::Ready(r)) => {
                let r = r.clone();
                let open = Effect::OpenPage(r.form.clone());
                self.step = Step::Form(r);
                self.form(false);
                return vec![open];
            }
            (Do::Copy, Step::Form(r)) => {
                let copy = Effect::Copy(r.form.clone());
                self.form(true);
                return vec![copy];
            }
            _ => {}
        }
        Vec::new()
    }
}
