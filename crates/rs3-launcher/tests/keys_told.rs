//! What the dialogs of the keys say, against what the next start of every profile does: every function on
//! every key, for all profiles and for each of them, and the way back to the standard keys.
//!
//! The dialog's text is taken apart into claims. A sentence that this test does not know fails it.

mod page_states;

use std::collections::BTreeSet;

use rs3_launch::keys::choices::{Change, Want};
use rs3_launch::keys::functions::FUNCTIONS;
use rs3_launch::keys::ini::Name;
use rs3_launch::keys::view::{KeysView, Loaded};
use rs3_launch::keys::{Function, Page, Section, names};
use rs3_launch::modprofile::ModProfile;
use rs3_launcher::keys_page::KeysSaved;
use rs3_launcher::state::{Act, Effect, Input};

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
}

const NONE: &str = "no key";

fn key_name(k: &Name) -> String {
    let input = rs3_pad::Input::from_ini_name(k.as_str());
    input.map_or(k.to_string(), |i| i.shown().into())
}

fn use_name(action: &str) -> String {
    match names::of(action) {
        _ if action == "Cover_EX" => "Cover".into(),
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
                        Some(_) if all => continue,
                        Some(k) => self.without_place(k).to_string(),
                        None if has_none && all => continue,
                        None if has_none => NONE.into(),
                        None => return Err(s),
                    };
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
    let mut out = vec![("standard", KeyFolders::default())];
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
    out
}

struct Scoped<'a> {
    view: &'a KeysView,
    desk: Desk,
    scope: Option<&'a str>,
}

/// What `f` on `key` says and does. An error: the two are not the same.
fn check(s: &mut Scoped, f: &'static Function, key: rs3_pad::Input) -> Result<bool, String> {
    let d = &mut s.desk;
    d.act(Act::Activate);
    if !d.state.waits_for_key() {
        return Ok(false);
    }
    d.press(key.ini_name());
    if d.state.waits_for_key() {
        d.act(Act::Back);
        return Ok(false);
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
            let here = s.view.for_all(o) == Some(key) || with(o);
            if !here {
                return Err(format!("{} does not have it: {text}", o.action));
            }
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
        return Ok(true);
    }
    if asked {
        d.act(Act::Left);
        d.act(Act::Activate);
    }
    let effects = d.asks();
    let Some(Effect::SaveKeys(save)) = effects.into_iter().next() else {
        return Ok(false); // the key it has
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
    let mut does = truth(s.view, &is, Some((f, key.shown())));
    does.extend(case.stays());
    let same = |said: &BTreeSet<Fact>| {
        if *said == does {
            return Ok(());
        }
        let (more, less): (Vec<_>, Vec<_>) = (
            said.difference(&does).collect(),
            does.difference(said).collect(),
        );
        Err(format!(
            "said and not done: {more:?}\ndone and not said: {less:?}"
        ))
    };
    if !asked {
        // Only a use that is back needs no question, and the message says it.
        let help = d.state.settings_view().help.to_string();
        let said: Vec<String> = sentences(&help)
            .into_iter()
            .skip(1)
            .filter(|s| !s.ends_with(" does two things"))
            .collect();
        let said = said
            .iter()
            .map(|s| format!("{s}."))
            .collect::<Vec<_>>()
            .join(" ");
        let (said, _) = case.claims(&said, &[])?;
        same(&said).map_err(|e| format!("{help}\n{e}"))?;
        return if Case::leave(&changes).is_empty() {
            Ok(true)
        } else {
            Err(format!("unasked: {changes:?}"))
        };
    }
    let (said, under) = case
        .claims(&text, &lines)
        .map_err(|s| format!("unknown: {s}\n{text}"))?;
    same(&said).map_err(|e| format!("{text}\n{lines:?}\n{e}"))?;
    // The choices have leave for what was named, and for no more.
    let lost = said.iter().filter_map(|f| match f {
        Fact::Loses(_, _, u, false) => Some(u.clone()),
        _ => None,
    });
    let named: BTreeSet<String> = lost.chain(under).collect();
    let leave = Case::leave(&changes);
    if named != leave {
        return Err(format!("{text}\nleave for {leave:?}, named {named:?}"));
    }
    Ok(true)
}

/// The dialog of a restore, a line for each thing that it does.
fn check_restore(s: &mut Scoped, page: Page, tick: bool) -> Result<bool, String> {
    let d = &mut s.desk;
    d.act(Act::Secondary);
    let v = d.state.dialog_view();
    if !v.open || (tick && v.check.is_empty()) {
        d.act(Act::Back);
        return Ok(false);
    }
    if tick {
        d.act(Act::Secondary);
    }
    let v = d.state.dialog_view();
    let lines: Vec<String> = slint::Model::iter(&v.lines).map(String::from).collect();
    d.act(Act::Left);
    d.act(Act::Activate);
    let Some(Effect::SaveKeys(save)) = d.asks().into_iter().next() else {
        return if lines.is_empty() {
            Ok(true)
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
    let f = FUNCTIONS.iter().find(|f| f.page == page).unwrap();
    let case = Case {
        was: s.view,
        is: &is,
        scope: s.scope,
        f,
        key: String::new(),
    };
    let mut said = BTreeSet::new();
    // What a line for all profiles says of each of them.
    let mut general = BTreeSet::new();
    for l in &lines {
        let Some((head, rest)) = l
            .rsplit_once(": ")
            .filter(|(h, _)| FUNCTIONS.iter().any(|f| h.starts_with(f.label)))
        else {
            let (more, _) = case.claims(l, &[])?;
            said.extend(more);
            continue;
        };
        if rest == "the same key as now" {
            continue;
        }
        let f = FUNCTIONS
            .iter()
            .find(|f| head.starts_with(f.label))
            .unwrap();
        let (from, to) = rest
            .split_once(", back to ")
            .or(rest.split_once(", then "))
            .ok_or(l.clone())?;
        let to = to.split(", ").next().unwrap();
        for (p, k) in
            complete(s.view).filter(|(p, k)| case.scope.is_none_or(|o| o == *p) && exists(k, f))
        {
            let had = k
                .row(f)
                .and_then(|r| r.key.as_ref())
                .map_or(NONE.into(), key_name);
            if head != f.label && head.contains(p) || case.scope.is_some() {
                if had != from {
                    return Err(format!("{p} has {had}: {l}"));
                }
                said.insert(Fact::Moves(p.into(), f.action, to.into()));
            } else if head == f.label && had == from {
                general.insert(Fact::Moves(p.into(), f.action, to.into()));
            }
        }
        if f.section == Section::Window {
            said.insert(Fact::Moves(String::new(), f.action, to.into()));
        }
    }
    // A profile with keys of its own is not one of all.
    said.extend(general.intersection(&does).cloned());
    if said == does {
        return Ok(true);
    }
    let (more, less): (Vec<_>, Vec<_>) = (
        said.difference(&does).collect(),
        does.difference(&said).collect(),
    );
    Err(format!(
        "{lines:#?}\nsaid and not done: {more:?}\ndone and not said: {less:?}"
    ))
}

#[test]
fn the_dialogs_say_what_the_next_start_does() {
    let threads: Vec<_> = mixes()
        .into_iter()
        .map(|(name, folders)| {
            std::thread::spawn(move || {
                let view = folders.view();
                let (mut n, mut wrong) = (0, Vec::new());
                let mut count = |what: String, r: Result<bool, String>| match r {
                    Ok(done) => n += usize::from(done),
                    Err(e) => wrong.push(format!("{name}, {what}:\n{e}\n")),
                };
                for profile in [None, Some("vanilla"), Some(PLAIN), Some(CE)] {
                    let shown = profile.map(|p| {
                        view.profiles
                            .iter()
                            .find(|v| v.name == p)
                            .unwrap()
                            .shown
                            .as_str()
                    });
                    let whose = shown.unwrap_or("all profiles");
                    for page in [Page::Orders, Page::Window] {
                        if page == Page::Window && profile.is_some() {
                            continue;
                        }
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
                            scope: shown,
                        };
                        for tick in [false, true] {
                            count(
                                format!("restore for {whose}, {page:?}, {tick}"),
                                check_restore(&mut s, page, tick),
                            );
                        }
                        for f in FUNCTIONS.iter().filter(|f| f.page == page) {
                            for key in rs3_pad::Input::all() {
                                let what = format!("{} on {} for {whose}", f.label, key.shown());
                                count(what, check(&mut s, f, key));
                            }
                            s.desk.act(Act::Down);
                        }
                    }
                }
                (n, wrong)
            })
        })
        .collect();
    let all: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let n: usize = all.iter().map(|a| a.0).sum();
    let wrong: Vec<String> = all.into_iter().flat_map(|a| a.1).collect();
    if let Some(file) = std::env::var_os("KEYS_TOLD_WRONG") {
        std::fs::write(file, wrong.join("\n")).unwrap();
    }
    let some = wrong[..wrong.len().min(12)].join("\n");
    assert!(
        wrong.is_empty(),
        "{} of {} are wrong:\n{some}",
        wrong.len(),
        n + wrong.len()
    );
    assert!(n > 5000, "only {n} were compared");
    println!("{n} changes compared");
}
