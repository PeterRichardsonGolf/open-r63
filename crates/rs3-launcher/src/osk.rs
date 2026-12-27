//! A line of text that the player writes, and the on-screen keyboard for those who have a pad.
//! No window here: `ui/osk.slint` draws it.

use rs3_launch::launcher::profiles::check_name;
use rs3_pad::menu::Act;

/// What the player is asked to write.
#[derive(Debug, Clone)]
pub struct TextAsk {
    pub title: String,
    /// Under the field.
    pub note: String,
    /// What is in the field at first.
    pub text: String,
    /// The most characters of a new text.
    pub limit: usize,
    /// The names that others have: the ones of their files, and what is shown for them.
    pub taken: Vec<(String, String)>,
}

impl Default for TextAsk {
    fn default() -> Self {
        Self {
            title: String::new(),
            note: String::new(),
            text: String::new(),
            // Enough for a name. With none it would take no letter at all.
            limit: 40,
            taken: Vec::new(),
        }
    }
}

/// What a key of the on-screen keyboard does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Writes the first, or with SHIFT the second.
    Type(char, char),
    Shift,
    Space,
    Delete,
    Cancel,
    Done,
}

/// A key and its place in the grid, which is ten columns wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridKey {
    pub does: Does,
    pub row: usize,
    pub col: usize,
    pub span: usize,
}

const LETTERS: [(&str, &str); 4] = [
    ("1234567890", "1234567890"),
    ("qwertyuiop", "QWERTYUIOP"),
    ("asdfghjkl'", "ASDFGHJKL&"),
    ("zxcvbnm-.)", "ZXCVBNM_,("),
];

/// Where the focus starts: G, in the middle of the letters.
const START: usize = 24;

/// The keys, always in the same order. In the one-column layout the wide ones need two rows.
pub fn keys(stacked: bool) -> Vec<GridKey> {
    let mut out = Vec::new();
    for (row, (plain, shifted)) in LETTERS.iter().enumerate() {
        for (col, (a, b)) in plain.chars().zip(shifted.chars()).enumerate() {
            out.push(GridKey {
                does: Does::Type(a, b),
                row,
                col,
                span: 1,
            });
        }
    }
    let places = if stacked {
        [(4, 0, 2), (4, 2, 4), (4, 6, 4), (5, 0, 5), (5, 5, 5)]
    } else {
        [(4, 0, 2), (4, 2, 2), (4, 4, 2), (4, 6, 2), (4, 8, 2)]
    };
    let wide = [
        Does::Shift,
        Does::Space,
        Does::Delete,
        Does::Cancel,
        Does::Done,
    ];
    out.extend(
        wide.into_iter()
            .zip(places)
            .map(|(does, (row, col, span))| GridKey {
                does,
                row,
                col,
                span,
            }),
    );
    out
}

/// What has the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Field,
    Clear,
    Save,
    Cancel,
    /// A key of the grid.
    Key(usize),
}

/// How it goes on after an input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Cancelled,
    Written(String),
}

/// The text while it is written.
#[derive(Debug, Clone)]
pub struct Entry {
    pub title: String,
    pub note: String,
    pub text: String,
    /// What was in the field at first.
    first: String,
    /// The player changed it, though it may say the same by now.
    edited: bool,
    limit: usize,
    taken: Vec<(String, String)>,
    /// The on-screen keyboard is there. It comes with the first input of a pad and stays.
    pub grid: bool,
    pub at: Place,
    /// The next letter is a capital.
    pub shift: bool,
}

impl Entry {
    pub fn new(ask: TextAsk, pad: bool) -> Self {
        let mut e = Self {
            title: ask.title,
            note: ask.note,
            first: ask.text.clone(),
            text: ask.text,
            edited: false,
            limit: ask.limit,
            taken: ask.taken,
            grid: false,
            at: Place::Field,
            shift: false,
        };
        e.changed();
        if pad {
            e.open_grid();
        }
        e
    }

    fn open_grid(&mut self) {
        self.grid = true;
        self.at = Place::Key(START);
    }

    /// Every word starts with a capital. SHIFT turns that round for one letter.
    fn changed(&mut self) {
        self.shift = self.text.is_empty() || self.text.ends_with(' ');
    }

    pub fn can_save(&self) -> bool {
        !self.text.trim().is_empty() && self.problem().is_none()
    }

    /// The text is no new name: it was not touched, or it is the first one again and no file can
    /// have that.
    fn is_as_it_was(&self) -> bool {
        let name = self.text.trim();
        !self.edited || name == self.first && self.of_its_own(name).is_some()
    }

    /// Why no file can have this name, whatever the others are called.
    fn of_its_own(&self, name: &str) -> Option<String> {
        let long = name.chars().count();
        if long > self.limit {
            let limit = self.limit;
            return Some(format!(
                "The name is too long: {long} of {limit} characters."
            ));
        }
        check_name(name).err()
    }

    /// Why the text cannot be a name. Nothing is said while there is none.
    pub fn problem(&self) -> Option<String> {
        let name = self.text.trim();
        if name.is_empty() || self.is_as_it_was() {
            return None;
        }
        let same = |t: &String| t.to_lowercase() == name.to_lowercase();
        match self
            .taken
            .iter()
            .find(|(file, shown)| same(file) || same(shown))
        {
            Some((_, t)) => Some(format!("{t} already uses that name.")),
            None => self.of_its_own(name),
        }
    }

    fn write(&mut self, c: char) {
        if self.text.chars().count() < self.limit {
            self.text.push(c);
            self.edited = true;
            self.changed();
        }
    }

    fn delete(&mut self) {
        self.text.pop();
        self.edited = true;
        self.changed();
    }

    /// The field was changed with a real keyboard, or with Steam's.
    pub fn typed(&mut self, text: &str) {
        let good: String = text.chars().filter(|c| !c.is_control()).collect();
        self.edited |= good != self.text;
        self.text = good;
        self.changed();
        if !self.grid {
            self.at = Place::Field;
        }
    }

    fn done(&self) -> Outcome {
        if self.can_save() && self.is_as_it_was() {
            Outcome::Cancelled
        } else if self.can_save() {
            Outcome::Written(self.text.trim().to_string())
        } else {
            Outcome::Open
        }
    }

    pub fn act(&mut self, act: Act, pad: bool, stacked: bool) -> Outcome {
        if pad && !self.grid {
            self.open_grid();
            if !matches!(act, Act::Back | Act::Done) {
                return Outcome::Open;
            }
        }
        match act {
            Act::Back => return Outcome::Cancelled,
            Act::Done => return self.done(),
            Act::Activate => return self.press(self.at),
            Act::Secondary if self.grid => self.delete(),
            Act::Refresh if self.grid => self.write(' '),
            Act::Up | Act::Down | Act::Left | Act::Right => self.step(act, stacked),
            Act::NextArea | Act::PrevArea if !self.grid => {
                const ALL: [Place; 4] = [Place::Field, Place::Clear, Place::Save, Place::Cancel];
                let at = ALL.iter().position(|p| *p == self.at).unwrap_or(0);
                let by = if act == Act::NextArea {
                    1
                } else {
                    ALL.len() - 1
                };
                self.at = ALL[(at + by) % ALL.len()];
            }
            _ => {}
        }
        Outcome::Open
    }

    /// A button or a key, by the pad or by a click.
    pub fn press(&mut self, place: Place) -> Outcome {
        self.at = place;
        match place {
            Place::Field | Place::Save => return self.done(),
            Place::Cancel => return Outcome::Cancelled,
            Place::Clear => {
                self.text.clear();
                self.edited = true;
                self.changed();
                if !self.grid {
                    self.at = Place::Field;
                }
            }
            // The order does not depend on the layout.
            Place::Key(i) => match keys(false).get(i).map(|k| k.does) {
                Some(Does::Type(a, b)) => self.write(if self.shift { b } else { a }),
                Some(Does::Shift) => self.shift = !self.shift,
                Some(Does::Space) => self.write(' '),
                Some(Does::Delete) => self.delete(),
                Some(Does::Cancel) => return Outcome::Cancelled,
                Some(Does::Done) => return self.done(),
                None => {}
            },
        }
        Outcome::Open
    }

    fn step(&mut self, act: Act, stacked: bool) {
        self.at = match (self.at, act) {
            (Place::Key(i), _) => self.next_key(i, act, stacked),
            (Place::Clear, Act::Down) if self.grid => Place::Key(LETTERS[0].0.len() - 1),
            (Place::Clear, Act::Down) => Place::Save,
            (Place::Clear, Act::Left | Act::Up) if !self.grid => Place::Field,
            (Place::Field, Act::Right) => Place::Clear,
            (Place::Field, Act::Down) => Place::Save,
            (Place::Save, Act::Right) => Place::Cancel,
            (Place::Save, Act::Up) => Place::Field,
            (Place::Cancel, Act::Left) => Place::Save,
            (Place::Cancel, Act::Up) => Place::Clear,
            (p, _) => p,
        };
    }

    /// Left and right go round in a row; above the first row is CLEAR.
    fn next_key(&self, i: usize, act: Act, stacked: bool) -> Place {
        let keys = keys(stacked);
        let here = keys[i];
        let row = |r: usize| {
            (0..keys.len())
                .filter(|k| keys[*k].row == r)
                .collect::<Vec<_>>()
        };
        let to = match act {
            Act::Left | Act::Right => {
                let row = row(here.row);
                let by = if act == Act::Right { 1 } else { row.len() - 1 };
                Some(row[(i - row[0] + by) % row.len()])
            }
            Act::Up if here.row == 0 => return Place::Clear,
            Act::Up | Act::Down => {
                let to = if act == Act::Up {
                    here.row - 1
                } else {
                    here.row + 1
                };
                let middle = here.col + (here.span - 1) / 2;
                let over = |k: &GridKey| (k.col..k.col + k.span).contains(&middle);
                row(to).into_iter().find(|k| over(&keys[*k]))
            }
            _ => None,
        };
        Place::Key(to.unwrap_or(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str) -> TextAsk {
        TextAsk {
            text: text.into(),
            limit: 40,
            ..TextAsk::default()
        }
    }

    fn key(does: Does) -> usize {
        keys(false).iter().position(|k| k.does == does).unwrap()
    }

    fn letter(c: char) -> usize {
        let has = |k: &GridKey| matches!(k.does, Does::Type(a, b) if a == c || b == c);
        keys(false).iter().position(has).unwrap()
    }

    #[test]
    fn the_keys_fill_the_grid() {
        for (stacked, rows) in [(false, 5), (true, 6)] {
            let keys = keys(stacked);
            for row in 0..rows {
                let mut next = 0;
                for k in keys.iter().filter(|k| k.row == row) {
                    assert_eq!(k.col, next, "row {row}");
                    next += k.span;
                }
                assert_eq!(next, 10, "row {row}");
            }
            assert_eq!(keys[START].does, Does::Type('g', 'G'));
        }
    }

    #[test]
    fn every_key_is_reached_with_the_directions() {
        for stacked in [false, true] {
            let mut e = Entry::new(ask("A"), true);
            let mut seen = vec![e.at];
            let mut i = 0;
            while i < seen.len() {
                for act in [Act::Up, Act::Down, Act::Left, Act::Right] {
                    e.at = seen[i];
                    assert_eq!(e.act(act, true, stacked), Outcome::Open);
                    if !seen.contains(&e.at) {
                        seen.push(e.at);
                    }
                }
                i += 1;
            }
            assert_eq!(seen.len(), keys(stacked).len() + 1, "and CLEAR");
        }
    }

    #[test]
    fn words_start_with_a_capital_and_shift_turns_it_round() {
        let mut e = Entry::new(ask(""), true);
        for c in ['c', 'e'] {
            e.press(Place::Key(letter(c)));
        }
        assert_eq!(e.text, "Ce");
        e.act(Act::Secondary, true, false);
        e.press(Place::Key(key(Does::Shift)));
        e.press(Place::Key(letter('e')));
        e.act(Act::Refresh, true, false);
        e.press(Place::Key(letter('(')));
        e.press(Place::Key(letter('d')));
        e.press(Place::Key(letter(')')));
        assert_eq!(e.text, "CE (d)");
        e.press(Place::Key(key(Does::Space)));
        e.press(Place::Key(key(Does::Shift)));
        e.press(Place::Key(letter('x')));
        assert_eq!(e.text, "CE (d) x");
        assert_eq!(
            e.press(Place::Key(key(Does::Done))),
            Outcome::Written("CE (d) x".into())
        );
    }

    /// The name in the field at first may be one that no file can have.
    #[test]
    fn the_first_text_can_stay() {
        let mut e = Entry::new(ask("RvS: Community Edition"), true);
        assert_eq!((e.problem(), e.can_save()), (None, true));
        assert_eq!(e.act(Act::Done, true, false), Outcome::Cancelled);
        e.typed("RvS: Community");
        assert!(e.problem().is_some());
        e.typed("RvS: Community Edition ");
        assert_eq!(e.problem(), None);
        assert_eq!(e.act(Act::Done, true, false), Outcome::Cancelled);
    }

    #[test]
    fn a_name_is_taken_by_what_is_shown_and_by_its_file() {
        let ask = TextAsk {
            taken: vec![("merc2".into(), "Mercenaries 2".into())],
            ..ask("x")
        };
        let mut e = Entry::new(ask, true);
        for name in ["MERC2", "mercenaries 2"] {
            e.typed(name);
            let want = "Mercenaries 2 already uses that name.";
            assert_eq!(e.problem().as_deref(), Some(want));
        }
    }

    #[test]
    fn the_text_has_an_end_and_is_never_empty() {
        let mut e = Entry::new(
            TextAsk {
                limit: 3,
                ..ask("\u{416}\u{416}")
            },
            true,
        );
        for _ in 0..5 {
            e.act(Act::Refresh, true, false);
        }
        assert_eq!(e.text, "\u{416}\u{416} ");
        assert_eq!(
            e.act(Act::Done, true, false),
            Outcome::Written("\u{416}\u{416}".into()),
            "no space at the end"
        );
        e.typed("ab\ncdef");
        assert_eq!(e.text, "abcdef", "all of it, but no control characters");
        assert_eq!((e.problem().is_some(), e.can_save()), (true, false));
        e.typed("abc");
        for _ in 0..5 {
            e.act(Act::Secondary, true, false);
        }
        assert_eq!((e.text.as_str(), e.can_save()), ("", false));
        assert_eq!(e.act(Act::Done, true, false), Outcome::Open);
        assert_eq!(e.act(Act::Back, true, false), Outcome::Cancelled);
    }

    #[test]
    fn it_opens_for_a_pad_only_and_stays() {
        let mut e = Entry::new(ask("Zombies"), false);
        assert_eq!((e.grid, e.at), (false, Place::Field));
        let areas: Vec<Place> = (0..4)
            .map(|_| {
                e.act(Act::NextArea, false, false);
                e.at
            })
            .collect();
        assert_eq!(
            areas,
            [Place::Clear, Place::Save, Place::Cancel, Place::Field]
        );
        e.act(Act::Refresh, false, false);
        assert_eq!((e.text.as_str(), e.grid), ("Zombies", false), "F5");
        // The pad's first press only opens it.
        assert_eq!(e.act(Act::Activate, true, false), Outcome::Open);
        assert_eq!((e.text.as_str(), e.grid), ("Zombies", true));
        e.typed("Zombies 2");
        assert!(e.grid);
        e.act(Act::Activate, true, false);
        assert_eq!(e.text, "Zombies 2g");
        assert_eq!(
            Entry::new(ask("a"), false).act(Act::Back, true, false),
            Outcome::Cancelled
        );
    }

    #[test]
    fn without_a_limit_of_its_own_it_takes_a_name() {
        let mut e = Entry::new(TextAsk::default(), true);
        e.press(Place::Key(letter('z')));
        assert_eq!(e.text, "Z");
        e.typed("Community Edition");
        assert_eq!(e.text, "Community Edition");
    }

    #[test]
    fn save_cancel_and_clear() {
        let mut e = Entry::new(ask("Zombies"), false);
        assert_eq!(e.press(Place::Clear), Outcome::Open);
        assert_eq!((e.text.as_str(), e.at), ("", Place::Field));
        assert_eq!(e.press(Place::Save), Outcome::Open);
        e.typed("Z");
        assert_eq!(e.press(Place::Save), Outcome::Written("Z".into()));
        assert_eq!(e.press(Place::Cancel), Outcome::Cancelled);
        // Between the buttons with the arrows.
        e.at = Place::Cancel;
        e.act(Act::Left, false, false);
        assert_eq!(e.at, Place::Save);
        e.act(Act::Up, false, false);
        assert_eq!(e.at, Place::Field);
    }
}
