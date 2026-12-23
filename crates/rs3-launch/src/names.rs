//! What a mod profile is called on the screen. Its file, its layers, `--profile` and what is saved
//! keep the name that the import gave it.

use std::collections::BTreeSet;
use std::path::Path;

use crate::modimport::OVERHAUL;
use crate::modprofile::ModProfile;

/// The profiles of the mods that players know by another name than the one of the file.
const KNOWN: [(&str, &str); 9] = [
    ("vanilla", "Vanilla"),
    (OVERHAUL, "RvS: Community Edition"),
    ("ironwrath", "Iron Wrath"),
    ("ironwrath2", "Iron Wrath 2"),
    ("athenasword", "Athena Sword"),
    ("merc2", "Mercenaries 2"),
    ("zombies", "Zombies"),
    ("modu", "Unlock Mods"),
    ("modded", "Modded game"),
];

/// The name to show for the profile `name`. `title` is the one in its file
/// ([`crate::modprofile::ModProfile::title`]).
pub fn shown(name: &str, title: Option<&str>) -> String {
    let title = title.and_then(clean);
    title.or_else(|| known(name)).unwrap_or_else(|| name.into())
}

/// The title as it can stand in a list and in a terminal: on one line, with nothing that is not
/// seen or that turns the text round. `None` when nothing is left.
pub fn clean(title: &str) -> Option<String> {
    let hidden = |c: &char| {
        matches!(
            c,
            '\u{ad}' | '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
        ) || ('\u{202a}'..='\u{202e}').contains(c)
            || ('\u{2060}'..='\u{2069}').contains(c)
    };
    let seen = title.chars().filter(|c| !hidden(c));
    // The separators of lines and paragraphs count as white space.
    let seen: String = seen.map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = seen.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The names to show for these profiles (name and title) in one list, no two of them the same:
/// where they would be, each has the name of its file in brackets. Two removed profiles can have
/// one file name too; those are numbered.
pub fn shown_in_list(profiles: &[(&str, Option<&str>)]) -> Vec<String> {
    let own: Vec<String> = profiles.iter().map(|(n, t)| shown(n, *t)).collect();
    let mut out = own.clone();
    let all = 0..profiles.len();
    let mut with_file = vec![false; profiles.len()];
    // One that got its file's name can look like another one now, so it is looked at again.
    loop {
        let is_twice = |i: &usize| {
            let mut others = all.clone().filter(|j| profiles[*j].0 != profiles[*i].0);
            !with_file[*i] && others.any(|j| same(&out[j], &out[*i]))
        };
        let twice: Vec<usize> = all.clone().filter(is_twice).collect();
        // One that is called like its file keeps that name when the others can give way.
        let titled = |i: &&usize| own[**i] != profiles[**i].0;
        let mut change: Vec<usize> = twice.iter().filter(titled).copied().collect();
        if change.is_empty() {
            change = twice;
        }
        if change.is_empty() {
            break;
        }
        for i in change {
            out[i] = format!("{} ({})", own[i], profiles[i].0);
            with_file[i] = true;
        }
    }
    let mut taken: BTreeSet<String> = out.iter().map(|s| s.to_lowercase()).collect();
    let named = out.clone();
    for i in all {
        if named.iter().filter(|s| same(s, &named[i])).count() > 1 {
            let mut numbered = (1..).map(|n| format!("{} #{n}", named[i]));
            let free = numbered.find(|s| taken.insert(s.to_lowercase()));
            out[i] = free.unwrap_or_default();
        }
    }
    out
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A shown name in two parts, for a place that may be too narrow for it: what can be cut, and the
/// brackets at its end, which tell it from another one.
pub fn in_two(shown: &str) -> (&str, &str) {
    let number = |(_, n): &(&str, &str)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let named = shown.rsplit_once(" #").filter(number);
    let named = named.map_or(shown, |(named, _)| named);
    let mut open = 0;
    let start = named.char_indices().rev().find_map(|(i, c)| {
        match c {
            ')' => open += 1,
            '(' => open -= 1,
            _ => {}
        }
        (open <= 0).then_some(i)
    });
    let at = match start {
        Some(i) if i > 0 && named.ends_with(')') => named[..i].trim_end().len(),
        _ => named.len(),
    };
    shown.split_at(at)
}

/// The names of the profiles in a data folder, as [`shown_in_list`] gives them, for messages.
pub struct Names {
    /// The name of the file and the one to show.
    there: Vec<(String, String)>,
}

impl Names {
    pub fn of(data: &Path) -> Self {
        let names = ModProfile::list(data);
        let own = names.iter().map(|n| ModProfile::load(data, n).ok()?.title);
        let own: Vec<Option<String>> = own.collect();
        let all = names.iter().map(String::as_str);
        let all: Vec<_> = all.zip(own.iter().map(Option::as_deref)).collect();
        let shown = shown_in_list(&all);
        Self {
            there: names.into_iter().zip(shown).collect(),
        }
    }

    pub fn shown(&self, name: &str) -> String {
        self.shown_or(name, None)
    }

    /// The same, with the title that the mod has when the profile is not there.
    pub fn shown_or(&self, name: &str, title: Option<&str>) -> String {
        let there = |same: &dyn Fn(&str) -> bool| self.there.iter().find(|(n, _)| same(n));
        let found = there(&|n| n == name).or_else(|| there(&|n| same(n, name)));
        found.map_or_else(|| shown(name, title), |(_, shown)| shown.clone())
    }

    /// The names after each other, with commas.
    pub fn all(&self, names: &[String]) -> String {
        let shown: Vec<String> = names.iter().map(|n| self.shown(n)).collect();
        shown.join(", ")
    }
}

/// The small line under the name: who made the mod.
pub fn author(name: &str, title: Option<&str>) -> Option<&'static str> {
    let mut base = name;
    while let Some((b, _)) = split_tag(base) {
        base = b;
    }
    (title.is_none() && base == OVERHAUL).then_some("by blueq")
}

/// The name to show for the mod files in the layer `name`, when they have one.
pub fn layer(name: &str) -> Option<String> {
    match name {
        "supplydrop" => Some("Supply Drops".into()),
        _ => known(name),
    }
}

/// The name to show for the mod of `Mods/<stem>.mod`: the one of the profile that an import makes
/// of it.
pub fn of_mod(stem: &str) -> String {
    let profile = match stem.to_lowercase() {
        s if s == "supplydrop" => OVERHAUL.into(),
        s => s,
    };
    known(&profile).unwrap_or_else(|| stem.into())
}

/// Whether the profile `name` has its own name to show.
pub(crate) fn is_known(name: &str) -> bool {
    known(name).is_some()
}

/// The title of a copy of the profile `from` that we named `to`, such as `from (pack)`.
pub fn copied(title: Option<&str>, from: &str, to: &str) -> Option<String> {
    let tag = to.strip_prefix(from)?;
    title.map(|t| format!("{t}{tag}"))
}

fn known(name: &str) -> Option<String> {
    if let Some((_, shown)) = KNOWN.iter().find(|(file, _)| *file == name) {
        return Some(shown.to_string());
    }
    let (base, tag) = split_tag(name)?;
    Some(format!("{} {tag}", known(base)?))
}

/// `zombies` and `(pack 2)` of `zombies (pack 2)`: the brackets that we add ourselves.
fn split_tag(name: &str) -> Option<(&str, &str)> {
    let (base, tag) = name.rsplit_once(" (")?;
    let inner = tag.strip_suffix(')')?;
    let (word, n) = inner.split_once(' ').unwrap_or((inner, "1"));
    let ours = matches!(word, "pack" | "restored") && n.bytes().all(|b| b.is_ascii_digit());
    ours.then(|| (base, &name[base.len() + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packs_mods_have_the_names_that_players_know() {
        for (name, want) in [
            ("vanilla", "Vanilla"),
            ("overhaul", "RvS: Community Edition"),
            ("ironwrath", "Iron Wrath"),
            ("ironwrath2", "Iron Wrath 2"),
            ("athenasword", "Athena Sword"),
            ("merc2", "Mercenaries 2"),
            ("zombies", "Zombies"),
            ("modu", "Unlock Mods"),
            ("modded", "Modded game"),
            // Copies that we named.
            ("zombies (pack)", "Zombies (pack)"),
            ("overhaul (pack 2)", "RvS: Community Edition (pack 2)"),
            ("merc2 (pack) (restored)", "Mercenaries 2 (pack) (restored)"),
            // The player's.
            ("Merc2", "Merc2"),
            ("overhaul (mine)", "overhaul (mine)"),
            ("overhaul (pack a)", "overhaul (pack a)"),
            ("My mods", "My mods"),
        ] {
            assert_eq!(shown(name, None), want);
        }
        assert_eq!(shown("randomops", Some("Random Ops")), "Random Ops");
        assert_eq!(
            shown("overhaul", Some("overhaul")),
            "overhaul",
            "typed by the player"
        );
    }

    #[test]
    fn two_profiles_with_one_name_have_their_files_name_too() {
        let all = [
            ("ironwrath", None),
            ("iron wrath", None),
            ("x", Some("Iron Wrath")),
            ("merc2", None),
        ];
        let want = [
            "Iron Wrath (ironwrath)",
            "iron wrath",
            "Iron Wrath (x)",
            "Mercenaries 2",
        ];
        assert_eq!(shown_in_list(&all), want);
    }

    /// A name in brackets can be the title of another one, and removed profiles can have the same
    /// file name.
    #[test]
    fn no_two_names_of_a_list_are_the_same() {
        let patrol = [
            ("alpha", Some("Patrol")),
            ("beta", Some("patrol")),
            ("gamma", Some("Patrol (alpha)")),
        ];
        let want = ["Patrol (alpha)", "patrol (beta)", "Patrol (alpha) (gamma)"];
        assert_eq!(shown_in_list(&patrol), want);
        let file = [
            ("alpha", Some("Patrol")),
            ("beta", Some("Patrol")),
            ("Patrol (alpha)", None),
        ];
        let got = shown_in_list(&file);
        assert!(
            got[0] != got[2] && got[2].contains("Patrol (alpha)"),
            "{got:?}"
        );
        let twice = [("zombies", None), ("merc2", None), ("zombies", None)];
        let want = ["Zombies #1", "Mercenaries 2", "Zombies #2"];
        assert_eq!(shown_in_list(&twice), want);
        let odd = [("a", Some("X")), ("a", Some("X")), ("b", Some("X (a) #1"))];
        let mut got = shown_in_list(&odd);
        got.sort();
        got.dedup();
        assert_eq!(got.len(), 3, "{got:?}");
    }

    /// Titles come from other people's files, and a profile file can be edited.
    #[test]
    fn a_title_is_one_line_of_plain_letters() {
        for (title, want) in [
            ("Night\u{2028}Patrol\u{2029}", "Night Patrol"),
            (" Night\r\n\tPatrol\u{85}\u{0} ", "Night Patrol"),
            (
                "\u{202e}Night\u{202c} \u{2066}Patrol\u{2069}\u{200f}\u{61c}",
                "Night Patrol",
            ),
            ("Op\u{e9}ration \u{416}", "Op\u{e9}ration \u{416}"),
            ("\u{202e}\u{2028}", "randomops"),
            ("", "randomops"),
        ] {
            assert_eq!(shown("randomops", Some(title)), want, "{title:?}");
        }
        let two = [("a", Some("Patrol")), ("b", Some("Patrol\u{200e}"))];
        assert_eq!(shown_in_list(&two), ["Patrol (a)", "Patrol (b)"]);
    }

    #[test]
    fn the_brackets_at_the_end_of_a_name_are_a_part_of_their_own() {
        for (name, want) in [
            ("Patrol (alpha)", ("Patrol", " (alpha)")),
            ("Patrol (alpha (pack))", ("Patrol", " (alpha (pack))")),
            ("Patrol (alpha) #2", ("Patrol", " (alpha) #2")),
            ("Zombies #1", ("Zombies", " #1")),
            ("Zombies", ("Zombies", "")),
            ("(Patrol)", ("(Patrol)", "")),
            ("Patrol)", ("Patrol)", "")),
            ("Patrol (a) b", ("Patrol (a) b", "")),
            ("", ("", "")),
        ] {
            assert_eq!(in_two(name), want);
        }
    }

    #[test]
    fn only_the_community_edition_names_its_author() {
        assert_eq!(author("overhaul", None), Some("by blueq"));
        assert_eq!(author("overhaul (pack)", None), Some("by blueq"));
        assert_eq!(author("overhaul", Some("overhaul")), None);
        assert_eq!(author("zombies", None), None);
    }

    #[test]
    fn the_title_of_a_copy() {
        let copy = |to| copied(Some("Random Ops"), "randomops", to);
        assert_eq!(
            copy("randomops (pack)").as_deref(),
            Some("Random Ops (pack)")
        );
        assert_eq!(copy("randomops").as_deref(), Some("Random Ops"));
        assert_eq!(copy("Mine (pack)"), None);
        assert_eq!(copied(None, "zombies", "zombies (pack)"), None);
    }

    #[test]
    fn layers_and_mod_files_have_the_same_names() {
        assert_eq!(layer("supplydrop").as_deref(), Some("Supply Drops"));
        assert_eq!(
            layer("merc2 (pack)").as_deref(),
            Some("Mercenaries 2 (pack)")
        );
        assert_eq!(layer("ce-base"), None);
        assert_eq!(of_mod("SupplyDrop"), "RvS: Community Edition");
        assert_eq!(of_mod("Merc2"), "Mercenaries 2");
        assert_eq!(of_mod("RandomOps"), "RandomOps");
    }
}
