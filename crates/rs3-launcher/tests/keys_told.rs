//! What the dialogs of the keys say, against what the next start of every profile does: every function on
//! every key, for all profiles and for each of them, and the way back to the standard keys.
//!
//! The dialog's text is taken apart into claims. A sentence that this test does not know fails it. How many
//! keys there are to compare is counted beforehand, for each set of choices, profile and page: a key that is
//! passed over fails it too.

mod page_states;

use std::collections::BTreeSet;

use rs3_launch::keys::choices::{Change, Scope, Want};
use rs3_launch::keys::functions::FUNCTIONS;
use rs3_launch::keys::ini::Name;
use rs3_launch::keys::view::{KeysView, Loaded};
use rs3_launch::keys::{Function, Page, Section, names};
use rs3_launch::modprofile::ModProfile;
use rs3_launcher::keys_page::KeysSaved;
use rs3_launcher::state::{Act, Effect, Input, Screen};

use page_states::{CE, Desk, KeyFolders, PLAIN, keys_for, keys_page};

/// Something that a dialog says, or that a change does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Fact {
    /// In this profile the function has this key now, or none.
    Moves(String, &'static str, String),
    /// In this profile the use has the key no more. The last one: the window has it.
    Loses(String, String, String, bool),
    /// A press takes a picture too.
    Shares(String, String, String),
    Back(String, String, String),
    /// The function has the key in this profile, and keeps it.
    Stays(String, &'static str),
    /// Where nothing is in the way: what a choice for all profiles gives.
    ForAll(&'static str, String),
}

impl Fact {
    /// The same in another profile.
    fn at(&self, p: &str) -> Self {
        let mut one = self.clone();
        match &mut one {
            Self::Moves(at, ..)
            | Self::Loses(at, ..)
            | Self::Shares(at, ..)
            | Self::Back(at, ..)
            | Self::Stays(at, ..) => *at = p.into(),
            Self::ForAll(..) => {}
        }
        one
    }
}

/// What became of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Compared,
    /// The function has it already.
    Has,
    /// It is not one for this function.
    Refused,
    /// The profile does not have the function.
    Off,
}

const NONE: &str = "no key";

fn key_name(k: &Name) -> String {
    let input = rs3_pad::Input::from_ini_name(k.as_str());
    input.map_or(k.to_string(), |i| i.shown().into())
}

fn use_name(action: &str) -> String {
    match names::of(action) {
        _ if action == "Cover_EX" => "Cover".into(),
        _ if action == "Hold_EX" => "Hold".into(),
        Some((name, _)) => name.into(),
        None => format!("`{action}`"),
    }
}

fn the(f: &Function) -> String {
    let name = f.sentence_name;
    let bare = name.starts_with("point") || name.starts_with("radio");
    if bare {
        name.into()
    } else {
        format!("the {name}")
    }
}

fn complete(v: &KeysView) -> impl Iterator<Item = (&str, &Loaded)> {
    v.profiles
        .iter()
        .filter_map(|p| Some((p.shown.as_str(), p.keys.as_ref().ok()?)))
}

fn exists(k: &Loaded, f: &Function) -> bool {
    f.section == Section::Window || k.row(f).is_some_and(|r| r.exists)
}

fn holder(k: &Loaded, key: &Name) -> Option<&'static Function> {
    k.rows
        .iter()
        .find(|r| r.key.as_ref() == Some(key))
        .map(|r| r.function)
}

/// The use of the game's that gets the key, and the function of the window that has it.
fn gets(v: &KeysView, k: &Loaded, key: &Name) -> (Option<String>, Option<&'static str>) {
    let of = |w: Option<rs3_pad::Key>| w.map(|w| Name::from(rs3_pad::Input::Key(w)));
    let window = v
        .window
        .iter()
        .find(|(_, w)| of(*w).as_ref() == Some(key))
        .map(|w| w.0.action);
    let hears = window.is_none_or(|w| w == "screenshot") && holder(k, key).is_none();
    (
        k.base
            .get(key)
            .filter(|_| hears)
            .map(|a| use_name(a.as_str())),
        window,
    )
}

/// All that is different, but for the key that `f` was given.
fn truth(was: &KeysView, is: &KeysView, given: Option<(&Function, &str)>) -> BTreeSet<Fact> {
    let mut out = BTreeSet::new();
    let name = |k: Option<&Name>| k.map_or(NONE.into(), key_name);
    for ((f, a), (_, b)) in was
        .window
        .iter()
        .zip(&is.window)
        .filter(|(a, b)| a.1 != b.1)
    {
        let _ = a;
        let to = b.map_or(NONE.into(), |k| k.shown().to_string());
        if given != Some((f, &to)) {
            out.insert(Fact::Moves(String::new(), f.action, to));
        }
    }
    for ((p, a), (_, b)) in complete(was).zip(complete(is)) {
        for (x, y) in a.rows.iter().zip(&b.rows).filter(|(x, y)| x.key != y.key) {
            let to = name(y.key.as_ref());
            if given != Some((x.function, &to)) {
                out.insert(Fact::Moves(p.into(), x.function.action, to));
            }
        }
        for (key, action) in a.base.iter() {
            let (p, k, u) = (p.to_string(), key_name(key), use_name(action.as_str()));
            let ((had, by), (has, now)) = (gets(was, a, key), gets(is, b, key));
            if had.is_some() && has.is_none() {
                out.insert(Fact::Loses(p, k, u, now.is_some()));
            } else if had.is_none() && has.is_some() {
                // That a press does both says that the use is back.
                out.insert(if now.is_some() {
                    Fact::Shares(p, k, u)
                } else {
                    Fact::Back(p, k, u)
                });
            } else if has.is_some() && now.is_some() && by.is_none() {
                out.insert(Fact::Shares(p, k, u));
            }
        }
    }
    out
}

/// The dot is a key too, and ends no sentence.
fn sentences(text: &str) -> Vec<String> {
    let dot = '\u{1}';
    let mut text = text
        .replace("Keypad .", &format!("Keypad {dot}"))
        .replace(" . ", &format!(" {dot} "));
    for before in ["gets", "get", "sees", "loses"] {
        text = text.replace(&format!(" {before} .."), &format!(" {before} {dot}."));
    }
    if let Some(rest) = text.strip_prefix(". ") {
        text = format!("{dot} {rest}");
    }
    let text = text.replace("? ", "?\n").replace(". ", ".\n");
    let one = |l: &str| l.trim_end_matches('.').replace(dot, ".");
    text.lines().map(one).filter(|l| !l.is_empty()).collect()
}

struct Case<'a> {
    was: &'a KeysView,
    is: &'a KeysView,
    /// `None`: all profiles.
    scope: Option<&'a str>,
    f: &'static Function,
    key: String,
}

impl Case<'_> {
    /// The profiles that a sentence names. Without a name: all with the function, or the chosen one.
    fn at(&self, text: &str, f: Option<&Function>) -> Vec<String> {
        let all = complete(self.was).filter(|(p, k)| match self.scope {
            Some(one) => *p == one,
            None => f.is_none_or(|f| exists(k, f)),
        });
        let all: Vec<String> = all.map(|(p, _)| p.to_string()).collect();
        let named: Vec<String> = complete(self.was)
            .map(|(p, _)| p.to_string())
            .filter(|p| text.contains(p.as_str()))
            .collect();
        if named.is_empty() { all } else { named }
    }

    fn function(text: &str) -> Option<&'static Function> {
        let text = text.to_lowercase();
        FUNCTIONS.iter().find(|f| text == the(f).to_lowercase())
    }

    /// `X then ... KEY in A and B`: the part before ` in `.
    fn without_place<'a>(&self, text: &'a str) -> &'a str {
        text.split(" in ").next().unwrap()
    }

    /// `the gear menu in A and of the team menu in B`.
    fn stay(&self, text: &str, out: &mut BTreeSet<Fact>) {
        for f in FUNCTIONS.iter().filter(|f| text.contains(&the(f))) {
            let place = text
                .split(&the(f))
                .nth(1)
                .unwrap()
                .split(" of ")
                .next()
                .unwrap();
            out.extend(
                self.at(place, None)
                    .into_iter()
                    .map(|p| Fact::Stays(p, f.action)),
            );
        }
    }

    /// What the dialog says. The last: the uses that stay without the key.
    fn claims(
        &self,
        text: &str,
        lines: &[String],
    ) -> Result<(BTreeSet<Fact>, BTreeSet<String>), String> {
        let (mut out, mut under) = (BTreeSet::new(), BTreeSet::new());
        let is_window = self.f.section == Section::Window;
        // The uses that the lines above the question name.
        let mut uses: Vec<(String, String)> = Vec::new();
        for l in lines {
            let (p, name) = l.rsplit_once(": ").ok_or(l.clone())?;
            uses.push((p.into(), name.into()));
        }
        for s in text.split("\n\n").flat_map(sentences) {
            let one_use = [
                " is the game's key for ",
                " is the pack's key for ",
                " carries an order of the controller: ",
            ];
            if let Some(rest) = one_use.iter().find_map(|t| s.split_once(t)) {
                let name = rest.1.split(": ").next().unwrap();
                uses.extend(
                    self.at("", Some(self.f))
                        .into_iter()
                        .map(|p| (p, name.to_string())),
                );
            } else if s.contains(" has another use in ") {
                let n: usize = s
                    .split(" has another use in ")
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                if n != lines.len() {
                    return Err(format!("{n} are not {lines:?}"));
                }
            } else if let Some((_, rest)) = s.split_once(" stays the key of ") {
                self.stay(rest, &mut out);
            } else if let Some((_, rest)) = s.split_once(" is the key of ") {
                let stays = rest.contains(", and stays it there");
                if let Some(rest) = rest.strip_suffix(", and stays it there") {
                    self.stay(rest, &mut out);
                }
                let known = FUNCTIONS.iter().any(|f| rest.starts_with(&the(f)));
                if !known {
                    return Err(format!("{s} (stays: {stays})"));
                }
            } else if let Some((who, to)) = s.split_once(" then ") {
                let head = self.without_place(to);
                let gets = ["gets ", "get "].iter().find_map(|v| to.strip_prefix(v));
                let has_none = ["has no key", "have no key"]
                    .iter()
                    .any(|v| to.starts_with(v));
                if let Some(f) = Self::function(who) {
                    let all = to.contains(" for all profiles; ")
                        || to.ends_with(" for all other profiles");
                    let to = match gets {
                        Some(k) => {
                            let k = k.split(" for all profiles; ").next().unwrap();
                            let k = k.strip_suffix(" for all other profiles").unwrap_or(k);
                            self.without_place(k).to_string()
                        }
                        None if has_none => NONE.into(),
                        None => return Err(s),
                    };
                    if all {
                        out.insert(Fact::ForAll(f.action, to));
                        continue;
                    }
                    let at = if f.section == Section::Window {
                        vec![String::new()]
                    } else {
                        self.at(&s, Some(f))
                    };
                    out.extend(at.into_iter().map(|p| Fact::Moves(p, f.action, to.clone())));
                } else if s.starts_with("The game then no longer sees ") {
                    if let Some((key, rest)) = head["no longer sees ".len()..].split_once(" for ") {
                        let at = self.at(&s, None);
                        out.extend(
                            at.into_iter()
                                .map(|p| Fact::Loses(p, key.into(), rest.into(), true)),
                        );
                    }
                } else if let Some(key) = head.strip_prefix("loses ").filter(|k| *k != "the key") {
                    let at = self.at(&s, None);
                    out.extend(
                        at.into_iter()
                            .map(|p| Fact::Loses(p, key.into(), who.into(), false)),
                    );
                } else if !has_none
                    && ![
                        "loses the key",
                        "keeps only its other key",
                        "no longer works on the controller",
                        "lose the key",
                    ]
                    .iter()
                    .any(|e| to.starts_with(e))
                {
                    return Err(s);
                }
            } else if let Some(rest) = s.strip_prefix("The game sees ") {
                // Of the pressed key, whose uses are named above, or of another one.
                let (key, rest) = rest
                    .split_once(" too: each press takes a picture and does ")
                    .or(rest.split_once(" too, for "))
                    .ok_or(s.clone())?;
                if key != self.key {
                    let at = self.at(rest, None);
                    let name = self.without_place(rest);
                    out.extend(
                        at.into_iter()
                            .map(|p| Fact::Shares(p, key.into(), name.into())),
                    );
                }
            } else if let Some((key, rest)) = s.split_once(" is free for ") {
                let (name, at) = rest.split_once(" again").ok_or(s.clone())?;
                out.extend(
                    self.at(at, None)
                        .into_iter()
                        .map(|p| Fact::Back(p, key.into(), name.into())),
                );
            } else if s == "Its own key setting stays as it is" {
                continue;
            } else if let Some((names, _)) = s
                .split_once(" without ")
                .and_then(|(a, _)| a.split_once(" stay"))
            {
                under.extend(names.replace(" and ", ", ").split(", ").map(String::from));
            } else if !(s.starts_with("Use ") || s == "Swap them?") {
                return Err(s);
            }
        }
        let shares = self.f.action == "screenshot";
        out.extend(uses.into_iter().map(|(p, u)| match shares {
            true => Fact::Shares(p, self.key.clone(), u),
            false => Fact::Loses(p, self.key.clone(), u, is_window),
        }));
        Ok((out, under))
    }

    /// The profiles where another function has the key, and keeps it.
    fn stays(&self) -> BTreeSet<Fact> {
        let key = Name::from(
            rs3_pad::Input::all()
                .find(|i| i.shown() == self.key)
                .unwrap(),
        );
        let both = complete(self.was).zip(complete(self.is));
        both.filter(|((p, k), _)| self.scope.is_none_or(|o| o == *p) && exists(k, self.f))
            .filter_map(|((p, a), (_, b))| {
                let o = holder(a, &key).filter(|o| *o != self.f && holder(b, &key) == Some(*o))?;
                Some(Fact::Stays(p.into(), o.action))
            })
            .collect()
    }

    /// The uses that the choices have leave for, by name.
    fn leave(changes: &[Change]) -> BTreeSet<String> {
        let of = |c: &Change| match &c.want {
            Some(Want::Key { over, .. }) => over.iter().map(|o| use_name(o)).collect(),
            _ => Vec::new(),
        };
        changes.iter().flat_map(of).collect()
    }
}

fn own_ini(f: &KeyFolders, profile: &str, lines: &str) {
    let p = ModProfile::load(&f.data(), profile).unwrap();
    let file = p.overlay_dir(&f.data()).join("Save/Profiles/user.ini");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("[Engine.Input]\r\n{lines}\r\n")).unwrap();
}

/// The standard keys, and choices of all sorts on top of them.
fn mixes() -> Vec<(&'static str, KeyFolders)> {
    let mut out: Vec<(&'static str, KeyFolders)> = vec![("standard", KeyFolders::default())];
    let f = KeyFolders::default();
    f.choose(None, "SmartGunRose", "R over ToggleTeamHold,rmr");
    f.choose(Some(CE), "SmartGearRose", "NumPad0 over fov");
    f.choose(Some(PLAIN), "SmartGoRose", "B");
    f.choose(Some(CE), "SmartRoe", "none");
    out.push(("keys of their own", f));
    let f = KeyFolders::default();
    f.choose(None, "panel", "ScrollLock");
    f.choose(None, "SmartGunRose", "F10");
    f.choose(None, "SmartTeamRose", "J");
    f.choose(None, "SmartRoe", "none");
    f.choose(Some(CE), "SmartRoe", "none");
    f.choose(Some(CE), "SmartCommand", "R over rmr");
    out.push(("the window moved", f));
    let f = KeyFolders::default();
    own_ini(
        &f,
        PLAIN,
        "B=SmartTeamRose\r\nO=Cover_EX\r\nH=ToggleTeamHold\r\nR=ToggleTeamHold\r\nHome=Talk\r\nF10=Shot",
    );
    own_ini(
        &f,
        "vanilla",
        "B=Talk\r\nHome=Talk\r\nK=RegroupOnMe\r\nR=ToggleTeamHold",
    );
    f.choose(None, "SmartGunRose", "NumPad0");
    f.choose(None, "SmartGearRose", "NumPad0");
    f.choose(None, "RegroupOnMe", "R over ToggleTeamHold");
    out.push(("changed in the game", f));
    let f = KeyFolders::default();
    f.choose(None, "screenshot", "F10");
    f.choose(None, "panel", "F12");
    f.choose(None, "SmartPointAim", "Home");
    f.choose(Some(PLAIN), "SmartPointAim", "Period");
    f.choose(Some(CE), "SmartGearRose", "Home");
    out.push(("a window that swapped", f));
    // The leave of a choice that no profile follows now.
    let f = KeyFolders::default();
    f.choose(None, "SmartGearRose", "NumPad0 over fov");
    f.choose(Some(CE), "SmartGearRose", "K");
    out.push(("leave that waits", f));
    // Chosen while the window had another key.
    let f = KeyFolders::default();
    f.choose(None, "SmartGoRose", "F10");
    f.choose(None, "SmartGunRose", "SingleQuote");
    f.choose(None, "SmartTeamRose", "SingleQuote");
    out.push(("choices without their key", f));
    // An order of the controller is under a function, and a profile has a use that is free in another.
    let f = KeyFolders::default();
    own_ini(&f, PLAIN, "O=Cover_EX\r\nR=ToggleTeamHold");
    own_ini(&f, CE, "O=Cover_EX\r\nJ=ToggleTeamHold\r\nR=rmr");
    f.choose(None, "SmartGunRose", "O over Cover_EX");
    f.choose(Some(CE), "SmartCommand", "J over ToggleTeamHold");
    out.push(("orders of the controller", f));
    // Many profiles where the same is done: a restore on both pages names some, and how many more.
    let f = KeyFolders::default();
    add_more(&f);
    for p in [PLAIN].iter().chain(&MORE) {
        own_ini(&f, p, "R=ToggleTeamHold\r\nF6=Talk\r\nF10=Shot\r\nF12=Talk");
    }
    f.choose(None, "SmartGunRose", "R over ToggleTeamHold");
    f.choose(None, "SmartGoRose", "F6 over Talk");
    f.choose(None, "panel", "F7");
    f.choose(None, "screenshot", "F6");
    out.push(("many profiles", f));
    // `KEYS_TOLD_CHANCE=100-400` tries others. The number is in the name of what is wrong.
    let more = std::env::var("KEYS_TOLD_CHANCE").unwrap_or("1-12".into());
    let (first, last) = more.split_once('-').unwrap();
    for seed in first.parse().unwrap()..=last.parse().unwrap() {
        out.push((format!("chance {seed}").leak(), by_chance(seed)));
    }
    out
}

/// More profiles of one mod.
const MORE: [&str; 4] = [
    "Alpha",
    "Bravo",
    "Delta with a longer name",
    "Echo with a longer name",
];

fn add_more(f: &KeyFolders) {
    for name in MORE {
        let p = ModProfile {
            name: name.into(),
            mod_keyword: "IronWrath".into(),
            layers: vec!["iw".into()],
            ..ModProfile::vanilla()
        };
        p.save(&f.data()).unwrap();
    }
}

/// Choices and key settings by chance, the same ones for the same number. Few keys and many wishes, so that
/// they are in each other's way.
fn by_chance(seed: u64) -> KeyFolders {
    const KEYS: [&str; 18] = [
        "R",
        "B",
        "J",
        "O",
        "Home",
        "0",
        "SingleQuote",
        "GreyStar",
        "GreyPlus",
        "GreySlash",
        "NumPad0",
        "NumPad4",
        "NumPad8",
        "F5",
        "F6",
        "F9",
        "F10",
        "F12",
    ];
    const WINDOW: [&str; 7] = ["F6", "F7", "F9", "F10", "F11", "F12", "ScrollLock"];
    const USES: [&str; 11] = [
        "ToggleTeamHold",
        "rmr",
        "fov",
        "Talk",
        "Shot",
        "Cover_EX",
        "Hold_EX",
        "RegroupOnMe",
        "SmartGunRose",
        "SmartTeamRose",
        "SmartRoseCancel",
    ];
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut chance = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as usize % n
    };
    let f = KeyFolders::default();
    let mut profiles = vec!["vanilla", PLAIN, CE];
    // In every third set there are many.
    if seed.is_multiple_of(3) {
        profiles.extend(MORE);
        add_more(&f);
    }
    for p in &profiles {
        if chance(3) > 0 {
            let mut binds = Vec::new();
            for k in KEYS {
                if chance(3) == 0 {
                    binds.push(format!("{k}={}", USES[chance(USES.len())]));
                }
            }
            own_ini(&f, p, &binds.join("\r\n"));
        }
    }
    let first = chance(WINDOW.len());
    for (i, w) in FUNCTIONS
        .iter()
        .filter(|f| f.section == Section::Window)
        .enumerate()
    {
        let key = match chance(4) {
            0 => continue,
            1 => "none",
            // No two of them on one key.
            _ => WINDOW[(first + i) % WINDOW.len()],
        };
        f.choose(None, w.action, key);
    }
    let mut orders: Vec<&Function> = FUNCTIONS
        .iter()
        .filter(|f| f.section == Section::Input)
        .collect();
    let scopes = profiles.iter().map(|p| Some(*p));
    for scope in [None].into_iter().chain(scopes) {
        // The later choice is before the earlier one.
        let turn = chance(orders.len());
        orders.rotate_left(turn);
        for o in &orders {
            let mut key = KEYS[chance(KEYS.len())].to_string();
            match chance(6) {
                0 => key = "none".into(),
                1 => key += &format!(" over {}", USES[chance(USES.len())]),
                2 => {
                    key += &format!(
                        " over {},{}",
                        USES[chance(USES.len())],
                        USES[chance(USES.len())]
                    )
                }
                3 => {}
                _ => continue,
            }
            f.choose(scope, o.action, &key);
        }
    }
    f
}

struct Scoped<'a> {
    view: &'a KeysView,
    desk: Desk,
    scope: Option<&'a str>,
    page: Page,
}

impl Scoped<'_> {
    /// The keys of the scope: of the profile, or those for all.
    fn known<'v>(&self, v: &'v KeysView) -> &'v Loaded {
        let one = self.scope.and_then(|s| complete(v).find(|(p, _)| *p == s));
        one.map_or(&v.for_all, |(_, k)| k)
    }

    /// The key of a function in the scope, as the pages write it.
    fn key(&self, v: &KeysView, f: &Function) -> String {
        match f.section {
            Section::Window => v.for_all(f).map(Name::from),
            Section::Input => self.known(v).row(f).and_then(|r| r.key.clone()),
        }
        .map_or(NONE.into(), |k| key_name(&k))
    }

    /// The player is on this page, and on the row of `f`.
    fn is_there(&self, f: Option<&Function>) -> Result<(), String> {
        let state = &self.desk.state;
        let v = state.settings_view();
        let title = match self.page {
            Page::Orders => "MENUS & ORDERS",
            Page::Window => "WINDOW",
        };
        let row = slint::Model::row_data(&v.rows, self.desk.focus().1);
        let label = row.map(|r| r.label.to_string()).unwrap_or_default();
        let on_row = f.is_none_or(|f| f.label == label);
        let open = state.dialog_view().open || state.waits_for_key();
        if state.screen == Screen::Settings && v.title == title && on_row && !open {
            return Ok(());
        }
        Err(format!(
            "not there: {:?}, {}, on {label}, open: {open}",
            state.screen, v.title
        ))
    }
}

/// What was said and what is done are the same.
fn same(
    said: &BTreeSet<Fact>,
    does: &BTreeSet<Fact>,
    for_all: &BTreeSet<Fact>,
) -> Result<(), String> {
    let (general, said): (BTreeSet<Fact>, BTreeSet<Fact>) = said
        .iter()
        .cloned()
        .partition(|f| matches!(f, Fact::ForAll(..)));
    let more: Vec<_> = said
        .difference(does)
        .chain(general.difference(for_all))
        .collect();
    let mut less: Vec<_> = does.difference(&said).collect();
    // What changes for all is said, or it is what a profile does that is named.
    less.extend(for_all.difference(&general).filter(|f| {
        let Fact::ForAll(o, to) = f else { return true };
        !said
            .iter()
            .any(|s| matches!(s, Fact::Moves(_, f, k) if f == o && k == to))
    }));
    if more.is_empty() && less.is_empty() {
        return Ok(());
    }
    Err(format!(
        "said and not done: {more:?}\ndone and not said: {less:?}"
    ))
}

/// The functions whose key for all profiles is another one, but for the key that `f` was given.
fn for_all(was: &KeysView, is: &KeysView, given: Option<(&Function, &str)>) -> BTreeSet<Fact> {
    let rows = was.for_all.rows.iter().zip(&is.for_all.rows);
    rows.filter(|(a, b)| a.key != b.key)
        .map(|(a, b)| (a.function, b.key.as_ref().map_or(NONE.into(), key_name)))
        .filter(|(f, to)| given != Some((f, to)))
        .map(|(f, to)| Fact::ForAll(f.action, to))
        .collect()
}

/// Two views give every profile the same keys.
fn alike(a: &KeysView, b: &KeysView) -> bool {
    type Keys = (Vec<Option<Name>>, Vec<(Name, Name)>);
    let keys = |v: &KeysView| -> Vec<Keys> {
        complete(v)
            .map(|(_, k)| {
                let binds = k.binds.iter().map(|(k, a)| (k.clone(), a.clone()));
                (
                    k.rows.iter().map(|r| r.key.clone()).collect(),
                    binds.collect(),
                )
            })
            .chain([(
                v.for_all.rows.iter().map(|r| r.key.clone()).collect(),
                Vec::new(),
            )])
            .collect()
    };
    a.window == b.window && keys(a) == keys(b)
}

/// The keys when nothing is chosen on this page any more. `own`: also not by the profiles themselves.
fn restored(v: &KeysView, page: Page, scope: Option<&str>, own: bool) -> KeysView {
    let functions = || FUNCTIONS.iter().filter(move |f| f.page == page);
    let mut all = Vec::new();
    if scope.is_none() {
        all.extend(functions().map(|function| Change {
            scope: Scope::All,
            function,
            want: None,
        }));
    }
    let whose = v
        .profiles
        .iter()
        .filter(|p| p.keys.is_ok() && scope.is_none_or(|s| s == p.shown));
    for p in whose.filter(|_| page == Page::Orders && (own || scope.is_some())) {
        all.extend(functions().map(|function| Change {
            scope: Scope::Profile(p.name.clone()),
            function,
            want: Some(Want::AsForAll),
        }));
    }
    v.after(&all)
}

/// Whether the player can press this key for the function at all.
fn can_be_chosen(f: &'static Function, key: rs3_pad::Input) -> bool {
    use rs3_pad::{Input, Key};
    !matches!(key, Input::Key(Key::Escape) | Input::Mouse(0)) && f.refusal(key).is_none()
}

/// Nothing that the choice could do is left to do.
fn has_it(s: &Scoped, f: &'static Function, want: Want) -> Result<Done, String> {
    let scope = match s.scope {
        Some(shown) => {
            let p = s.view.profiles.iter().find(|p| p.shown == shown).unwrap();
            Scope::Profile(p.name.clone())
        }
        None => Scope::All,
    };
    let is = s.view.after(&[Change {
        scope,
        function: f,
        want: Some(want),
    }]);
    if alike(s.view, &is) {
        return Ok(Done::Has);
    }
    let does = truth(s.view, &is, None);
    Err(format!(
        "nothing was saved, but it would do something: {does:?}"
    ))
}

/// The line under the page once it is saved: the first sentence, and what else it says.
fn message(s: &Scoped, is: &KeysView, f: &'static Function, swap: bool) -> Result<String, String> {
    let help = s.desk.state.settings_view().help.to_string();
    let one = |f: &Function| match s.key(is, f).as_str() {
        NONE => format!("{} has no key", f.sentence_name),
        k => format!("{} {k}", f.sentence_name),
    };
    let mine = format!("Saved: {}", one(f));
    let rest = help
        .strip_prefix(&mine)
        .ok_or_else(|| format!("not {mine}: {help}"))?;
    if let Some(rest) = rest.strip_prefix('.').filter(|_| !swap) {
        return Ok(rest.trim().into());
    }
    let with = FUNCTIONS.iter().filter(|o| *o != f);
    let rest = with
        .filter_map(|o| rest.strip_prefix(&format!(", {}.", one(o))))
        .next();
    rest.map(|r| r.trim().into())
        .ok_or(format!("the other one is not right: {help}"))
}

/// What the message says of others.
fn claims_after(case: &Case, rest: &str) -> Result<BTreeSet<Fact>, String> {
    let said: Vec<String> = sentences(rest)
        .into_iter()
        .filter(|s| !s.ends_with(" does two things"))
        .map(|s| format!("{s}."))
        .collect();
    Ok(case.claims(&said.join(" "), &[])?.0)
}

/// What it says and does when `f` is to have no key.
fn check_none(s: &mut Scoped, f: &'static Function) -> Result<Done, String> {
    s.is_there(Some(f))?;
    s.desk.act(Act::Delete);
    if s.scope.is_some() && !exists(s.known(s.view), f) {
        return if s.desk.asks().is_empty() {
            Ok(Done::Off)
        } else {
            Err("it is not there".into())
        };
    }
    let Some(Effect::SaveKeys(save)) = s.desk.asks().into_iter().next() else {
        return has_it(s, f, Want::NoKey);
    };
    let is = s.view.after(&save.changes);
    let next = s.desk.state.keys_saved(KeysSaved::Yes, s.view.clone());
    s.desk.hear(next);
    let case = Case {
        was: s.view,
        is: &is,
        scope: s.scope,
        f,
        key: String::new(),
    };
    let rest = message(s, &is, f, false)?;
    let given = Some((f, NONE));
    let said = claims_after(&case, &rest)?;
    same(
        &said,
        &truth(s.view, &is, given),
        &for_all(s.view, &is, given),
    )
    .map_err(|e| format!("{rest}\n{e}"))?;
    Ok(Done::Compared)
}

/// What `f` on `key` says and does. An error: the two are not the same.
fn check(s: &mut Scoped, f: &'static Function, key: rs3_pad::Input) -> Result<Done, String> {
    s.is_there(Some(f))?;
    let there = s.scope.is_none() || exists(s.known(s.view), f);
    let d = &mut s.desk;
    d.act(Act::Activate);
    if d.state.waits_for_key() != there {
        d.act(Act::Back);
        return Err(format!("it waits: {}", !there));
    }
    if !there {
        return Ok(Done::Off);
    }
    d.press(key.ini_name());
    let waits = d.state.waits_for_key();
    if waits {
        d.act(Act::Back);
    }
    if !can_be_chosen(f, key) {
        let nothing = d.asks().is_empty() && !d.state.dialog_view().open;
        return if nothing {
            Ok(Done::Refused)
        } else {
            Err("this key cannot be used".into())
        };
    }
    if waits {
        return Err("it was refused for no reason".into());
    }
    let v = d.state.dialog_view();
    let (text, first) = (v.text.to_string(), slint::Model::row_data(&v.buttons, 0));
    let lines: Vec<String> = slint::Model::iter(&v.lines).map(String::from).collect();
    let asked = v.open;
    let refused = first.is_none_or(|b| b == "ANOTHER KEY") && asked;
    if refused {
        d.act(Act::Back);
        // It is true that the key is one of the window, or of the functions and profiles that it names.
        let name = Name::from(key);
        let with = |o: &Function| complete(s.view).any(|(_, k)| holder(k, &name) == Some(o));
        for o in FUNCTIONS.iter().filter(|o| text.contains(&the(o))) {
            let for_all = holder(&s.view.for_all, &name) == Some(o);
            let here = s.view.for_all(o) == Some(key) || for_all || with(o);
            if !here {
                return Err(format!("{} does not have it: {text}", o.action));
            }
        }
        if !FUNCTIONS.iter().any(|o| text.contains(&the(o))) {
            return Err(format!("nobody has it: {text}"));
        }
        let missing = FUNCTIONS
            .iter()
            .find(|o| with(o) && !text.contains(&the(o)));
        if let Some(o) = missing.filter(|_| f.section == Section::Window) {
            return Err(format!("{} is not named: {text}", o.action));
        }
        if let Some((_, parts)) = text
            .split_once(" is the key of ")
            .filter(|_| f.section == Section::Window)
        {
            for part in parts.split(" of ") {
                let Some(o) = FUNCTIONS.iter().find(|o| part.starts_with(&the(o))) else {
                    continue;
                };
                let wrong =
                    complete(s.view).find(|(p, k)| part.contains(p) && holder(k, &name) != Some(o));
                if let Some((p, _)) = wrong {
                    return Err(format!("not in {p}: {text}"));
                }
            }
        }
        return Ok(Done::Compared);
    }
    let swap = slint::Model::iter(&v.buttons).any(|b| b == "SWAP THEM");
    if asked {
        d.act(Act::Left);
        d.act(Act::Activate);
    }
    let effects = d.asks();
    let Some(Effect::SaveKeys(save)) = effects.into_iter().next() else {
        // The key it has. With leave for everything, so that nothing is in the way of it.
        let name = Name::from(key);
        let used = complete(s.view).filter_map(|(_, k)| k.base.get(&name));
        let over = used.map(|u| u.to_string()).collect();
        return if asked {
            Err("a yes that saves nothing".into())
        } else {
            has_it(s, f, Want::Key { key, over })
        };
    };
    let changes = save.changes;
    let is = s.view.after(&changes);
    // The save is not made.
    let next = d.state.keys_saved(KeysSaved::Yes, s.view.clone());
    d.hear(next);
    let case = Case {
        was: s.view,
        is: &is,
        scope: s.scope,
        f,
        key: key.shown().into(),
    };
    let given = Some((f, key.shown()));
    let mut does = truth(s.view, &is, given);
    does.extend(case.stays());
    let same = |said| same(said, &does, &for_all(s.view, &is, given));
    let rest = message(s, &is, f, swap)?;
    if !asked {
        // Only a use that is back needs no question, and the message says it.
        let said = claims_after(&case, &rest)?;
        same(&said).map_err(|e| format!("{rest}\n{e}"))?;
        return if Case::leave(&changes).is_empty() {
            Ok(Done::Compared)
        } else {
            Err(format!("unasked: {changes:?}"))
        };
    }
    let (said, under) = case
        .claims(&text, &lines)
        .map_err(|s| format!("unknown: {s}\n{text}"))?;
    same(&said).map_err(|e| format!("{text}\n{lines:?}\n{e}"))?;
    // The choices have leave for what was named, and for no more.
    // A function that nothing is chosen for now can take a key by a choice from before, which has its leave.
    let before = |p: &str, k: &str| {
        let taken = complete(&is).find(|(q, _)| *q == p).and_then(|(_, l)| {
            let row = l
                .rows
                .iter()
                .find(|r| r.key.as_ref().is_some_and(|r| key_name(r) == k));
            row.map(|r| r.function)
        });
        taken.is_some_and(|f| !changes.iter().any(|c| c.function == f))
    };
    let lost = said.iter().filter_map(|f| match f {
        Fact::Loses(p, k, u, false) if !before(p, k) => Some(u.clone()),
        _ => None,
    });
    let named: BTreeSet<String> = lost.chain(under).collect();
    let leave = Case::leave(&changes);
    if named != leave {
        return Err(format!("{text}\nleave for {leave:?}, named {named:?}"));
    }
    Ok(Done::Compared)
}

/// The dialog of a restore, a line for each thing that it does. And it leaves nothing of the choices behind.
fn check_restore(s: &mut Scoped, page: Page, tick: bool) -> Result<Done, String> {
    s.is_there(None)?;
    let whole = restored(s.view, page, s.scope, tick);
    let d = &mut s.desk;
    d.act(Act::Secondary);
    let v = d.state.dialog_view();
    if !v.open || (tick && v.check.is_empty()) {
        if v.open {
            d.act(Act::Back);
        }
        let without = restored(s.view, page, s.scope, false);
        let left = if v.open { &without } else { s.view };
        return if alike(left, &whole) {
            Ok(Done::Compared)
        } else {
            let does = truth(left, &whole, None);
            Err(format!("not offered: {does:?}"))
        };
    }
    if tick {
        d.act(Act::Secondary);
    }
    let v = d.state.dialog_view();
    let lines: Vec<String> = slint::Model::iter(&v.lines).map(String::from).collect();
    d.act(Act::Left);
    d.act(Act::Activate);
    let Some(Effect::SaveKeys(save)) = d.asks().into_iter().next() else {
        return if lines.is_empty() && alike(s.view, &whole) {
            Ok(Done::Compared)
        } else {
            Err(format!("{lines:?} and nothing is done"))
        };
    };
    let next = d
        .state
        .keys_saved(KeysSaved::No("no".into()), s.view.clone());
    d.hear(next);
    let is = s.view.after(&save.changes);
    let does = truth(s.view, &is, None);
    if !alike(&is, &whole) {
        let left = truth(&is, &whole, None);
        return Err(format!("{lines:#?}\nit leaves something undone: {left:?}"));
    }
    let f = FUNCTIONS.iter().find(|f| f.page == page).unwrap();
    let case = Case {
        was: s.view,
        is: &is,
        scope: s.scope,
        f,
        key: String::new(),
    };
    // A long name is cut: it has to be the beginning of one profile's, and of no other's.
    let mut whole = Vec::new();
    for l in lines {
        let Some((head, rest)) = l.split_once('\u{2026}') else {
            whole.push(l);
            continue;
        };
        let begins = |p: &str| {
            let starts = head.rmatch_indices(" in ").map(|(i, _)| &head[i + 4..]);
            starts
                .into_iter()
                .any(|n| p.starts_with(n) && p.len() > n.len())
        };
        let all: Vec<&str> = complete(s.view)
            .map(|(p, _)| p)
            .filter(|p| begins(p))
            .collect();
        let [one] = all[..] else {
            return Err(format!("{l}: it can be {all:?}"));
        };
        let start = head.rfind(" in ").unwrap() + 4;
        whole.push(format!("{}{one}{rest}", &head[..start]));
    }
    let lines = whole;
    let is_label = |head: &str, f: &Function| {
        head.strip_prefix(f.label)
            .is_some_and(|r| r.is_empty() || r.starts_with(" in "))
    };
    let line = |l: &str| {
        let (head, rest) = l.rsplit_once(": ")?;
        let f = FUNCTIONS.iter().find(|f| is_label(head, f))?;
        Some((f, head.to_string(), rest.to_string()))
    };
    // `had, back to KEY` and `had, then KEY`.
    let from_to = |rest: &str| {
        let (from, to) = rest
            .split_once(", back to ")
            .or(rest.split_once(", then "))?;
        Some((from.to_string(), to.split(", ").next()?.to_string()))
    };
    let key = |k: &Loaded, f: &Function| {
        let row = k.row(f).and_then(|r| r.key.as_ref());
        row.map_or(NONE.into(), key_name)
    };
    let both: Vec<(&str, &Loaded, &Loaded)> = complete(s.view)
        .zip(complete(&is))
        .map(|((p, a), (_, b))| (p, a, b))
        .collect();
    // The line for all profiles is about those without a choice of their own, unless the box is ticked.
    let of_all = |f: &Function, k: &Loaded| tick || !k.chose(f);
    let general = |f: &Function| {
        let all = lines.iter().filter_map(|l| line(l));
        all.filter(|(o, head, _)| o == &f && head == f.label)
            .find_map(|(_, _, rest)| from_to(&rest))
            .filter(|_| s.scope.is_none())
    };
    // The profiles of each line that is about some only. `and N more` has to be the right number.
    let mut some: Vec<(&str, &Function, Vec<&str>)> = Vec::new();
    for l in &lines {
        let Some((f, head, rest)) = line(l) else {
            continue;
        };
        let Some((_, place)) = head.split_once(" in ") else {
            continue;
        };
        let stays = ["stays ", "stay "]
            .iter()
            .find_map(|v| rest.strip_prefix(v));
        let stays = stays.map(|k| if k == "without a key" { NONE } else { k });
        let (from, to) = match stays {
            Some(k) => (k.to_string(), k.to_string()),
            None => from_to(&rest).ok_or(l.clone())?,
        };
        let fit = |(_, a, b): &&(&str, &Loaded, &Loaded)| {
            exists(a, f) && key(a, f) == from && key(b, f) == to
        };
        // Those that the line for all profiles does not speak for already, or that are not as it says.
        let all: Vec<&str> = both
            .iter()
            .filter(fit)
            .filter(|(_, a, _)| match general(f) {
                Some(g) if stays.is_some() => g.0 == from && of_all(f, a),
                Some(g) => g != (from.clone(), to.clone()) || !of_all(f, a),
                None => stays.is_none(),
            })
            .map(|(p, ..)| *p)
            .collect();
        let (names, more) = match place.rsplit_once(" and ") {
            Some((names, n)) if n.ends_with(" more") => {
                (names, n[..n.len() - 5].parse::<usize>().unwrap())
            }
            _ => (place, 0),
        };
        let names: Vec<&str> = names.split(", ").flat_map(|n| n.split(" and ")).collect();
        if names.len() + more != all.len() || !names.iter().all(|n| all.contains(n)) {
            return Err(format!("{l}: it is so in {all:?}"));
        }
        some.push((l, f, all));
    }
    let named = |f: &Function, p: &str| some.iter().any(|(_, o, all)| *o == f && all.contains(&p));
    let mut said = BTreeSet::new();
    for l in &lines {
        // Then nothing may move.
        if l.ends_with(": the same key as now") {
            continue;
        }
        let Some((f, head, rest)) = line(l) else {
            // `in A, B and N more`: the same is done in N others, not more and not fewer.
            let more = l.strip_suffix(" more").and_then(|l| l.rsplit_once(" and "));
            let more = more.and_then(|(l, n)| Some((l, n.parse::<usize>().ok()?)));
            let (named, _) = case.claims(more.map_or(l, |m| m.0), &[])?;
            if let (Some((_, n)), Some(one)) = (more, named.first()) {
                let same = |d: &&Fact| one.at("") == d.at("");
                let all: BTreeSet<Fact> = does.iter().filter(same).cloned().collect();
                if named.len() + n != all.len() || !named.is_subset(&all) {
                    return Err(format!("{l}: it is {all:?}"));
                }
                said.extend(all);
            }
            said.extend(named);
            continue;
        };
        if head.contains(" in ") {
            // They are right, and that they are all of them is seen below.
            if let Some((_, to)) = from_to(&rest) {
                let all = some.iter().find(|(line, ..)| line == l).unwrap();
                let moves = |p: &&str| Fact::Moves(p.to_string(), f.action, to.clone());
                said.extend(all.2.iter().map(moves));
            }
            continue;
        }
        let (from, to) = from_to(&rest).ok_or(l.clone())?;
        let (from, to) = (from.as_str(), to.as_str());
        if f.section == Section::Window {
            let was = s.view.for_all(f).map_or(NONE, |k| k.shown());
            if was != from {
                return Err(format!("it has {was}: {l}"));
            }
            said.insert(Fact::Moves(String::new(), f.action, to.into()));
            continue;
        }
        let general = s.scope.is_none();
        if general {
            // The page shows the choice, and the line says what comes of it.
            let was = s.view.for_all(f).map_or(NONE, |k| k.shown());
            let now = is
                .for_all
                .row(f)
                .and_then(|r| r.key.as_ref())
                .map_or(NONE.into(), key_name);
            if was != from || now != to {
                return Err(format!("for all it is {was}, then {now}: {l}"));
            }
        }
        for (p, k) in complete(s.view).filter(|(_, k)| exists(k, f)) {
            let had = k
                .row(f)
                .and_then(|r| r.key.as_ref())
                .map_or(NONE.into(), key_name);
            let its = match s.scope {
                Some(one) => one == p,
                // A profile with a key of its own is not one of all, unless the box is ticked.
                None => had == from && !named(f, p) && of_all(f, k),
            };
            if its && had != from {
                return Err(format!("{p} has {had}: {l}"));
            }
            if its {
                said.insert(Fact::Moves(p.into(), f.action, to.into()));
            }
        }
    }
    let moves = |section| {
        does.iter().any(|d| match d {
            Fact::Moves(_, a, _) => FUNCTIONS
                .iter()
                .any(|f| f.action == *a && f.section == section),
            _ => false,
        })
    };
    let loses = does.iter().any(|d| matches!(d, Fact::Loses(..)));
    let tail = v.tail.as_str();
    let untrue = tail.contains("own keys and") && loses
        || tail.contains("the window's keys are not") && moves(Section::Window)
        || tail.contains("menus and orders are not") && moves(Section::Input);
    if untrue {
        return Err(format!("{tail}\n{does:?}"));
    }
    // What changes for all alone is said by the general lines, which are looked at above.
    same(&said, &does, &BTreeSet::new()).map_err(|e| format!("{lines:#?}\n{e}"))?;
    Ok(Done::Compared)
}

/// The counts of one set of choices, profile and page.
#[derive(Default)]
struct Counts {
    /// What there is to compare, counted without the launcher.
    all: usize,
    compared: usize,
    has: usize,
    wrong: usize,
}

#[test]
fn the_dialogs_say_what_the_next_start_does() {
    let threads: Vec<_> = mixes()
        .into_iter()
        .map(|(name, folders)| {
            std::thread::spawn(move || {
                let view = folders.view();
                let (mut table, mut wrong) = (Vec::new(), Vec::new());
                for profile in [None, Some("vanilla"), Some(PLAIN), Some(CE)] {
                    for page in [Page::Orders, Page::Window] {
                        let shown = |p| {
                            let p = view.profiles.iter().find(|v| v.name == p);
                            p.unwrap().shown.as_str()
                        };
                        let whose = profile.map_or("all profiles", shown);
                        let mut desk = match profile {
                            None => keys_page(view.clone(), Input::Keys),
                            Some(p) => keys_for(view.clone(), p, Input::Keys),
                        };
                        if page == Page::Window {
                            desk.acts(&[Act::Back, Act::Down, Act::Right]);
                        }
                        desk.asks();
                        let mut s = Scoped {
                            view: &view,
                            desk,
                            // The keys of the window are for all profiles, whichever is chosen.
                            scope: profile.map(shown).filter(|_| page == Page::Orders),
                            page,
                        };
                        let mut c = Counts::default();
                        let mut count = |what: String, r: Result<Done, String>| match r {
                            Ok(Done::Compared) => c.compared += 1,
                            Ok(Done::Has) => c.has += 1,
                            Ok(Done::Refused | Done::Off) => {}
                            Err(e) => {
                                c.wrong += 1;
                                wrong.push(format!("{name}, {what}:\n{e}\n"));
                            }
                        };
                        let mut all = 0;
                        for tick in [false, true] {
                            all += 1;
                            let what = format!("restore for {whose}, {page:?}, {tick}");
                            count(what, check_restore(&mut s, page, tick));
                        }
                        for f in FUNCTIONS.iter().filter(|f| f.page == page) {
                            if s.scope.is_none() || exists(s.known(&view), f) {
                                let keys = rs3_pad::Input::all();
                                all += 1 + keys.filter(|k| can_be_chosen(f, *k)).count();
                            }
                            for key in rs3_pad::Input::all() {
                                let what = format!("{} on {} for {whose}", f.label, key.shown());
                                count(what, check(&mut s, f, key));
                            }
                            let what = format!("{} without a key for {whose}", f.label);
                            count(what, check_none(&mut s, f));
                            s.desk.act(Act::Down);
                        }
                        c.all = all;
                        table.push((format!("{name}, {whose}, {page:?}"), c));
                    }
                }
                (table, wrong)
            })
        })
        .collect();
    let all: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let mut wrong = Vec::new();
    let (mut sum, mut passed_over) = (0, Vec::new());
    for (table, w) in all {
        for (what, c) in table {
            println!(
                "{what}: {} to compare, {} compared, {} it has already, {} wrong",
                c.all, c.compared, c.has, c.wrong
            );
            sum += c.compared;
            // One key for each function at most, and "no key".
            if c.compared + c.has + c.wrong != c.all || c.compared == 0 || c.has > 20 {
                passed_over.push(what);
            }
        }
        wrong.extend(w);
    }
    println!("{sum} compared and right, {} wrong", wrong.len());
    if let Some(file) = std::env::var_os("KEYS_TOLD_WRONG") {
        std::fs::write(file, wrong.join("\n")).unwrap();
    }
    let some = wrong[..wrong.len().min(12)].join("\n");
    assert!(wrong.is_empty(), "{} are wrong:\n{some}", wrong.len());
    assert!(
        passed_over.is_empty(),
        "keys were passed over: {passed_over:#?}"
    );
}
