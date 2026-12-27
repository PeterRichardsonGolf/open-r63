//! The note beside a `user.ini`: which lines in it are ours and what stood there before, what the player
//! changed in the game, and how far that start knew the player's choices.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::ini::{Name, binds, decoded};
use crate::ini_seed::fingerprint;

const VERSION: u64 = 1;

/// A line of ours.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The action of our function.
    pub function: Name,
    /// What the key did before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<Name>,
    /// The other keys that did the same then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Name>,
    /// The number of the choice that put it there. `None`: a standard key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u64>,
}

/// A key that the player gave one of our functions in the game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InGame {
    pub key: Name,
    /// What it may stand on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub over: Vec<Name>,
    pub n: u64,
}

/// What one start leaves for the next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// By their keys.
    pub lines: BTreeMap<Name, Line>,
    /// By our function.
    pub game: BTreeMap<Name, InGame>,
    /// The choices of a function that lost their leave, because the player gave their key to something
    /// else in the game.
    pub lost: BTreeMap<Name, BTreeSet<u64>>,
    /// The highest number that the start knew.
    pub seen: u64,
    /// Functions that had a key which we did not write.
    pub found: BTreeSet<Name>,
}

/// The state from before a change of `user.ini`, and which file that was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Back {
    ini: String,
    /// The file that the change makes.
    #[serde(default)]
    new: String,
    /// `None`: there was no note.
    state: Option<State>,
}

/// The file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    version: u64,
    cur: State,
    /// While `user.ini` is being changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    back: Option<Back>,
}

/// One write of a start. They are done in this order; when they stop in the middle, the next start ends
/// the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Note(Box<Note>),
    /// The new `user.ini`.
    Ini(Vec<u8>),
}

/// Why a note was not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// It must stay as it is.
    Newer,
    Broken(String),
}

fn print(ini: &[u8]) -> String {
    format!("{:016x}", fingerprint(ini))
}

impl Note {
    pub fn read(bytes: &[u8]) -> Result<Note, Unusable> {
        let broken = |e: serde_json::Error| Unusable::Broken(e.to_string());
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(broken)?;
        if v["version"].as_u64().is_some_and(|n| n > VERSION) {
            return Err(Unusable::Newer);
        }
        serde_json::from_value(v).map_err(broken)
    }

    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("names and numbers")
    }

    /// The state that belongs to this `user.ini`. If a change was cut short and the game wrote the file since,
    /// it is neither the old nor the new one. Then the lines of ours that stand in it tell which it was.
    pub fn state(&self, ini: &[u8]) -> Option<&State> {
        let Some(back) = &self.back else { return Some(&self.cur) };
        let this = print(ini);
        let is_old = if this == back.ini {
            true
        } else if this == back.new {
            false
        } else {
            let (none, now) = (State::default(), binds(&decoded(ini).0));
            let old = back.state.as_ref().unwrap_or(&none);
            // Lines that only one of the two has. Where such a line is not there, its key does what it did
            // without it, which speaks for the other one.
            let votes = |of: &State, other: &State| {
                let own = of.lines.iter().filter(|(k, l)| other.lines.get(k) != Some(l));
                own.fold((0, 0), |(yes, no), (key, line)| match now.get(key) {
                    Some(a) if *a == line.function => (yes + 1, no),
                    a if a == line.under.as_ref() => (yes, no + 1),
                    _ => (yes, no),
                })
            };
            let (old, new) = (votes(old, &self.cur), votes(&self.cur, old));
            // One that stands counts more: a player clears a key, but seldom sets one of ours just there.
            (old.0, new.1) > (new.0, old.1)
        };
        if is_old { back.state.as_ref() } else { Some(&self.cur) }
    }
}

/// What a start has to write to come from the file `ini` and `note` to `new_ini` and `new`.
pub fn writes(ini: &[u8], note: Option<&Note>, new_ini: Vec<u8>, new: State) -> Vec<Write> {
    let done = Note { version: VERSION, cur: new, back: None };
    if new_ini == ini {
        return if note == Some(&done) { Vec::new() } else { vec![Write::Note(done.into())] };
    }
    let back = Back { ini: print(ini), new: print(&new_ini), state: note.and_then(|n| n.state(ini)).cloned() };
    let first = Note { back: Some(back), ..done.clone() };
    vec![Write::Note(first.into()), Write::Ini(new_ini), Write::Note(done.into())]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(lines: &[(&str, &str, &str)]) -> State {
        let line = |&(key, function, under): &(&str, &str, &str)| {
            let under = (!under.is_empty()).then(|| under.into());
            (key.into(), Line { function: function.into(), under, also: vec![], n: None })
        };
        State { lines: lines.iter().map(line).collect(), ..State::default() }
    }

    fn ini(lines: &str) -> Vec<u8> {
        format!("[Engine.Input]\r\n{}\r\n", lines.replace(' ', "\r\n")).into_bytes()
    }

    /// The power went off in the middle of a start, and the game wrote the file before the next one that sets
    /// keys: with the standard keys asked for, say.
    #[test]
    fn a_file_written_after_a_cut_still_has_its_state() {
        let old = state(&[("F6", "SmartGoRose", ""), ("R", "SmartGunRose", "ToggleTeamHold")]);
        let new = state(&[("F6", "SmartGoRose", ""), ("K", "SmartGunRose", "GoCodeAlpha")]);
        let files = [ini("F6=SmartGoRose R=SmartGunRose K=GoCodeAlpha"), ini("F6=SmartGoRose R=ToggleTeamHold K=SmartGunRose")];
        let before = Note { version: VERSION, cur: old.clone(), back: None };
        let of = |note: Option<&Note>, new: &State| {
            let Write::Note(n) = writes(&files[0], note, files[1].clone(), new.clone()).remove(0) else { panic!() };
            Note::read(&n.bytes()).unwrap()
        };
        let half = of(Some(&before), &new);
        assert_eq!([half.state(&files[0]), half.state(&files[1])], [Some(&old), Some(&new)]);
        for (lines, want) in [
            ("F6=SmartGoRose R=SmartGunRose K=GoCodeAlpha J=Talk", &old),
            ("F6=SmartGoRose R=ToggleTeamHold K=SmartGunRose J=Talk", &new),
            // The player changed one of the two keys as well.
            ("F6=SmartGoRose R=Talk K=GoCodeAlpha", &old),
            ("F6=SmartGoRose R=SmartGunRose K=Talk", &old),
            ("F6=SmartGoRose R=Talk K=SmartGunRose", &new),
            ("F6= R=ToggleTeamHold K=Talk", &new),
        ] {
            assert_eq!(half.state(&ini(lines)), Some(want), "{lines}");
        }
        // The first start of all had no note before it.
        let first = of(None, &new);
        assert_eq!(first.state(&ini("R=ToggleTeamHold K=GoCodeAlpha J=Talk")), None);
        assert_eq!(first.state(&ini("R=ToggleTeamHold K=SmartGunRose J=Talk")), Some(&new));
        // All lines went, by a turn of squad orders: what stood under them is back, or not yet.
        let off = of(Some(&before), &State::default());
        assert_eq!(off.state(&ini("R=SmartGunRose J=Talk")), Some(&old));
        assert_eq!(off.state(&ini("R=ToggleTeamHold J=Talk")), Some(&State::default()));
    }
}
