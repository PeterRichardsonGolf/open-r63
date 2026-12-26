//! The note beside a `user.ini`: which lines in it are ours and what stood there before, what the player
//! changed in the game, and how far that start knew the player's choices.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::ini::Name;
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

    /// The state that belongs to this `user.ini`.
    pub fn state(&self, ini: &[u8]) -> Option<&State> {
        match &self.back {
            Some(b) if b.ini == print(ini) => b.state.as_ref(),
            _ => Some(&self.cur),
        }
    }
}

/// What a start has to write to come from the file `ini` and `note` to `new_ini` and `new`.
pub fn writes(ini: &[u8], note: Option<&Note>, new_ini: Vec<u8>, new: State) -> Vec<Write> {
    let done = Note { version: VERSION, cur: new, back: None };
    if new_ini == ini {
        return if note == Some(&done) { Vec::new() } else { vec![Write::Note(done.into())] };
    }
    let back = Back { ini: print(ini), state: note.and_then(|n| n.state(ini)).cloned() };
    let first = Note { back: Some(back), ..done.clone() };
    vec![Write::Note(first.into()), Write::Ini(new_ini), Write::Note(done.into())]
}
