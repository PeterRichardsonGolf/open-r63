//! What a mod profile is called on the screen. Its file, its layers, `--profile` and what is saved
//! keep the name that the import gave it.

use crate::modimport::OVERHAUL;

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
    let title = title.map(str::to_string);
    title.or_else(|| known(name)).unwrap_or_else(|| name.into())
}

/// The names to show for these profiles (name and title) in one list: where two would look the
/// same, each has the name of its file in brackets.
pub fn shown_in_list(profiles: &[(&str, Option<&str>)]) -> Vec<String> {
    let all: Vec<String> = profiles.iter().map(|(n, t)| shown(n, *t)).collect();
    let is_twice = |s: &String| {
        let same = all.iter().filter(|o| o.to_lowercase() == s.to_lowercase());
        same.count() > 1
    };
    let out = all.iter().zip(profiles).map(|(s, (name, _))| {
        if is_twice(s) && s != name {
            format!("{s} ({name})")
        } else {
            s.clone()
        }
    });
    out.collect()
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

/// The title of a profile that got its name from the player: that name is shown as it is.
pub fn typed(name: &str) -> Option<String> {
    let other = known(name).filter(|s| s != name);
    other.map(|_| name.into())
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

    #[test]
    fn only_the_community_edition_names_its_author() {
        assert_eq!(author("overhaul", None), Some("by blueq"));
        assert_eq!(author("overhaul (pack)", None), Some("by blueq"));
        assert_eq!(author("overhaul", Some("overhaul")), None);
        assert_eq!(author("zombies", None), None);
    }

    #[test]
    fn the_title_of_a_copy_and_of_a_typed_name() {
        let copy = |to| copied(Some("Random Ops"), "randomops", to);
        assert_eq!(
            copy("randomops (pack)").as_deref(),
            Some("Random Ops (pack)")
        );
        assert_eq!(copy("randomops").as_deref(), Some("Random Ops"));
        assert_eq!(copy("Mine (pack)"), None);
        assert_eq!(copied(None, "zombies", "zombies (pack)"), None);
        assert_eq!(typed("overhaul").as_deref(), Some("overhaul"));
        assert_eq!(typed("Overhaul"), None, "nothing else is shown for it");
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
