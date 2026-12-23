//! What the Mods, Settings and News pages share.

use rs3_launch::names;
use slint::ModelRc;

use crate::osk::TextAsk;
use crate::state::{Dialog, Effect, model, strings};
use crate::ui;

/// How a page lies in its window, in the same lengths: how far its long part is scrolled, how far
/// it can be, how much of it is seen, and where in it the part beside the list begins and that
/// part's buttons.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Lie {
    pub at: f32,
    pub beyond: f32,
    pub seen: f32,
    pub detail: f32,
    pub buttons: f32,
}

impl Lie {
    /// Down or up where the text goes on: it scrolls first, and the focus stays.
    pub(crate) fn read(&self, down: bool) -> Option<Effect> {
        let by = self.seen * 0.7;
        let to = if down {
            (self.at + by).min(self.beyond)
        } else {
            (self.at - by).max(0.0)
        };
        ((to - self.at).abs() >= 1.0).then_some(Effect::ScrollPage(to))
    }

    /// The same on the way from the list down to the buttons, or back, in the one-column layout:
    /// there the text is between the two.
    pub(crate) fn read_past(&self, down: bool) -> Option<Effect> {
        let skips = if down {
            self.buttons > self.at + self.seen
        } else {
            self.detail < self.at
        };
        skips.then(|| self.read(down)).flatten()
    }
}

/// What a page wants from the rest of the launcher after an input.
#[derive(Default)]
pub(crate) struct Out {
    pub effects: Vec<Effect>,
    pub dialog: Option<Dialog>,
    /// Closes the dialog, if it is the one with this button.
    pub close_dialog: Option<crate::state::Action>,
    pub ask: Option<TextAsk>,
    /// Back to Home.
    pub leave: bool,
}

/// The place `i` moved by one in a row of `n`.
pub(crate) fn round(i: usize, n: usize, forward: bool) -> usize {
    (i + if forward { 1 } else { n - 1 }) % n
}

pub(crate) fn pairs<'a>(all: impl IntoIterator<Item = (&'a str, String)>) -> ModelRc<ui::Pair> {
    let pair = |(key, value): (&str, String)| ui::Pair {
        key: key.into(),
        value: value.into(),
    };
    model(all.into_iter().map(pair).collect())
}

/// A table's column at the right of the names. Without a width it is left out.
pub(crate) fn column(title: &str, width: f32) -> ui::Column {
    ui::Column {
        title: title.into(),
        width,
        left: false,
    }
}

/// A name for a row that may be too narrow for it, see [`names::in_two`].
pub(crate) fn parts(name: &str) -> ui::NameParts {
    let (start, end) = names::in_two(name);
    ui::NameParts {
        start: start.into(),
        end: end.into(),
    }
}

pub(crate) fn row(lead: &str, name: &str, cells: &[&str]) -> ui::SheetRow {
    ui::SheetRow {
        lead: lead.into(),
        name: name.into(),
        parts: parts(name),
        cells: strings(cells.iter().copied()),
        ..ui::SheetRow::default()
    }
}

/// The parts of the page that are always there.
pub(crate) fn sheet(panel: &str, heading: &str) -> ui::SheetView {
    ui::SheetView {
        panel: panel.into(),
        heading: heading.into(),
        heading_size: 30.0,
        text_size: 17.0,
        bar: -1.0,
        row_height: 30.0,
        primary: -1,
        selected: -1,
        ..ui::SheetView::default()
    }
}
