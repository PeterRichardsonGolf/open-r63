//! A pack's feature list: a data file that maps each feature to the signal that shows it was
//! used (`data/features/<name>.toml`). Entries are `[[feature]]` tables with `id`, `label`,
//! `signal` (the variant's name in lower case) and the signal's fields. Lists hold facts only:
//! class, property, package and file names.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Deserializer, de::Error};

use crate::modprofile::valid_name;

/// What shows that a feature was used. Class names are bare (no package).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "signal", rename_all = "lowercase")]
pub enum Signal {
    /// The player's weapon, of one of these classes, loses rounds.
    Fired { classes: Vec<String> },
    /// The player aims through a sight of one of these classes. With `colour`, the use is a
    /// change of its reticle colour.
    Sight {
        classes: Vec<String>,
        #[serde(default)]
        colour: bool,
    },
    /// The package file was opened.
    Package { file: String },
    /// A stand-in DLL was loaded.
    Standin { dll: String },
    /// A live object of `class` has `prop` reach `value`; with `when` (properties and their
    /// values), only objects where all of those hold too. With `at_first_sight`, an object found
    /// with the value already reached counts as well: for a property that only a use sets.
    Prop {
        class: String,
        prop: String,
        value: String,
        #[serde(default, deserialize_with = "conditions")]
        when: Vec<(String, String)>,
        #[serde(default)]
        at_first_sight: bool,
    },
    /// A log line starts with this text.
    Log { starts: String },
}

/// `when`: one `["Property", "value"]`, or a list of them.
fn conditions<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum When {
        One((String, String)),
        All(Vec<(String, String)>),
    }
    match When::deserialize(d) {
        Ok(When::One(one)) => Ok(vec![one]),
        Ok(When::All(all)) if !all.is_empty() => Ok(all),
        _ => Err(D::Error::custom(
            "`when` is [\"Property\", \"value\"] or a list of such pairs",
        )),
    }
}

/// One listed feature. Its `id` also names its picture file, so it is one path component.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Feature {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub signal: Signal,
}

impl Signal {
    /// The keys its entry may have, besides `id`, `label` and `signal`.
    fn keys(&self) -> &'static [&'static str] {
        match self {
            Signal::Fired { .. } => &["classes"],
            Signal::Sight { .. } => &["classes", "colour"],
            Signal::Package { .. } => &["file"],
            Signal::Standin { .. } => &["dll"],
            Signal::Prop { .. } => &["class", "prop", "value", "when", "at_first_sight"],
            Signal::Log { .. } => &["starts"],
        }
    }

    /// The key whose empty value would make the signal match nothing, or everything.
    fn empty_key(&self) -> Option<&'static str> {
        let (key, empty) = match self {
            Signal::Fired { classes } | Signal::Sight { classes, .. } => (
                "classes",
                classes.is_empty() || classes.iter().any(String::is_empty),
            ),
            Signal::Package { file } => ("file", file.is_empty()),
            Signal::Log { starts } => ("starts", starts.is_empty()),
            Signal::Standin { .. } | Signal::Prop { .. } => return None,
        };
        empty.then_some(key)
    }
}

/// One `[[feature]]` table as a feature: every key known to its signal, no empty value, and an
/// id that can name a file. Serde alone ignores a misspelt key, which would drop a filter.
fn entry(value: &toml::Value) -> Result<Feature, String> {
    let f = Feature::deserialize(value.clone()).map_err(|e| e.to_string().trim_end().to_owned())?;
    let unknown = value
        .as_table()
        .into_iter()
        .flat_map(|t| t.keys())
        .find(|k| {
            !["id", "label", "signal"].contains(&k.as_str())
                && !f.signal.keys().contains(&k.as_str())
        });
    if let Some(key) = unknown {
        return Err(format!("unknown key `{key}`"));
    }
    if let Some(key) = f.signal.empty_key() {
        return Err(format!("`{key}` is empty"));
    }
    // Opened files are compared by name alone, so one with a folder could never match.
    if matches!(&f.signal, Signal::Package { file } if file.contains(['/', '\\'])) {
        return Err("`file` has a folder: give the file name only".into());
    }
    valid_name(&f.id)?;
    Ok(f)
}

/// The lists that come with the engine.
fn built_in(name: &str) -> Option<&'static str> {
    match name {
        "ce-2.6" => Some(include_str!("../../../../../data/features/ce-2.6.toml")),
        _ => None,
    }
}

/// The good entries of a list, and one error for each bad one (a repeated id is bad) and for
/// each top-level name other than `feature`.
pub fn parse(text: &str) -> (Vec<Feature>, Vec<String>) {
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return (Vec::new(), vec![format!("feature list: {e}")]),
    };
    let (mut list, mut errors, mut ids) = (Vec::new(), Vec::new(), HashSet::new());
    for key in table.keys().filter(|k| *k != "feature") {
        errors.push(format!("feature list: unknown table or key `{key}`"));
    }
    let Some(entries) = table.get("feature").and_then(|v| v.as_array()) else {
        errors.push("feature list: no [[feature]] entries".into());
        return (list, errors);
    };
    for (n, value) in entries.iter().enumerate() {
        let id = value.get("id").and_then(|v| v.as_str());
        let name = id.map_or_else(|| format!("entry {}", n + 1), |id| format!("{id:?}"));
        match entry(value) {
            Err(e) => errors.push(format!("feature {name}: {e}")),
            Ok(f) if !ids.insert(f.id.clone()) => {
                errors.push(format!("feature {name}: the id is used twice"));
            }
            Ok(f) => list.push(f),
        }
    }
    (list, errors)
}

/// The list `name`: `<data>/features/<name>.toml` if there is one, else the built-in copy.
pub fn load(data: &Path, name: &str) -> (Vec<Feature>, Vec<String>) {
    let fail = |e: String| (Vec::new(), vec![e]);
    if let Err(e) = valid_name(name) {
        return fail(format!("feature list: {e}"));
    }
    let path = data.join("features").join(format!("{name}.toml"));
    match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == ErrorKind::NotFound => match built_in(name) {
            Some(text) => parse(text),
            None => fail(format!("feature list {name:?}: not found")),
        },
        Err(e) => fail(format!("feature list {name:?}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_entry_is_reported_and_the_rest_kept() {
        let good = r#"
[[feature]]
id = "a"
label = "A"
signal = "fired"
classes = ["X"]

[[feature]]
id = "b"
label = "B"
signal = "prop"
class = "C"
prop = "P"
value = "True"
when = ["Q", "True"]
"#;
        let bad = "\n[[feature]]\nid = \"oops\"\nlabel = \"O\"\nsignal = \"nope\"\n";
        let (list, errors) = parse(&format!("{good}{bad}"));
        assert_eq!(
            list.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("oops"), "{errors:?}");
        assert!(
            matches!(&list[1].signal, Signal::Prop { when, at_first_sight: false, .. }
                if *when == [("Q".to_string(), "True".to_string())])
        );
        let two = good.replace(
            r#"["Q", "True"]"#,
            "[[\"Q\", \"True\"], [\"R\", \"1\"]]\nat_first_sight = true",
        );
        let (list, errors) = parse(&two);
        assert_eq!(errors, Vec::<String>::new());
        assert!(
            matches!(&list[1].signal, Signal::Prop { when, at_first_sight: true, .. }
                if when.len() == 2 && when[1].0 == "R")
        );

        let again = "\n[[feature]]\nid = \"a\"\nlabel = \"A2\"\nsignal = \"log\"\nstarts = \"x\"\n";
        let (list, errors) = parse(&format!("{good}{again}"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].label, "A", "the first one is kept");
        assert!(
            errors.len() == 1 && errors[0].contains("\"a\""),
            "{errors:?}"
        );

        // An id names a picture file, so it cannot be a path.
        let (list, errors) = parse(&format!("{good}{}", again.replace("\"a\"", "\"../a\"")));
        assert_eq!((list.len(), errors.len()), (2, 1), "{errors:?}");
    }

    const GOOD: &str =
        "[[feature]]\nid = \"good\"\nlabel = \"G\"\nsignal = \"log\"\nstarts = \"x\"\n";

    /// Parses [`GOOD`] and one more entry, `bad`: only the good one is kept and the error names
    /// the bad one.
    fn refused(fields: &str) -> String {
        let (list, errors) = parse(&format!(
            "{GOOD}\n[[feature]]\nid = \"bad\"\nlabel = \"B\"\n{fields}\n"
        ));
        assert_eq!(
            list.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["good"],
            "{fields}"
        );
        assert!(
            errors.len() == 1 && errors[0].contains("\"bad\""),
            "{fields}: {errors:?}"
        );
        errors[0].clone()
    }

    #[test]
    fn a_misspelt_key_is_reported_and_the_entry_skipped() {
        let prop = "signal = \"prop\"\nclass = \"C\"\nprop = \"P\"\nvalue = \"True\"";
        assert!(refused(&format!("{prop}\nwhne = [\"Kind\", \"intel\"]")).contains("whne"));
        assert!(refused("signal = \"sight\"\nclasses = [\"X\"]\ncolur = true").contains("colur"));
        for bad in ["[]", "[\"Kind\"]", "[[\"Kind\"]]", "\"Kind\""] {
            assert!(refused(&format!("{prop}\nwhen = {bad}")).contains("`when`"));
        }
        // A key of another signal is unknown too.
        assert!(refused("signal = \"fired\"\nclasses = [\"X\"]\ncolour = true").contains("colour"));
    }

    #[test]
    fn an_empty_value_is_reported_and_the_entry_skipped() {
        assert!(refused("signal = \"fired\"\nclasses = []").contains("classes"));
        assert!(refused("signal = \"sight\"\nclasses = [\"\"]").contains("classes"));
        assert!(refused("signal = \"log\"\nstarts = \"\"").contains("starts"));
        assert!(refused("signal = \"package\"\nfile = \"\"").contains("file"));
    }

    #[test]
    fn a_package_file_with_a_folder_is_refused() {
        // TOML's single quotes keep a backslash as it is.
        assert!(refused("signal = \"package\"\nfile = 'animations/x.ukx'").contains("file"));
        assert!(refused("signal = \"package\"\nfile = '..\\system\\x.u'").contains("file"));
    }

    #[test]
    fn an_unknown_top_level_table_is_reported() {
        let (list, errors) = parse(&format!("{GOOD}\n[[feture]]\nid = \"lost\"\n"));
        assert_eq!(list.len(), 1);
        assert!(
            errors.len() == 1 && errors[0].contains("feture"),
            "{errors:?}"
        );
    }

    #[test]
    fn the_built_in_list_parses() {
        let (list, errors) = parse(built_in("ce-2.6").unwrap());
        assert_eq!(errors, Vec::<String>::new());
        assert!(list.len() >= 25, "{}", list.len());
    }

    #[test]
    fn a_list_file_in_the_data_folder_replaces_the_built_in_one() {
        let d = tempfile::tempdir().unwrap();
        assert!(load(d.path(), "ce-2.6").0.len() >= 25);
        std::fs::create_dir_all(d.path().join("features")).unwrap();
        let own = "[[feature]]\nid = \"a\"\nlabel = \"A\"\nsignal = \"log\"\nstarts = \"x\"\n";
        std::fs::write(d.path().join("features/ce-2.6.toml"), own).unwrap();
        let (list, errors) = load(d.path(), "ce-2.6");
        assert_eq!((list.len(), errors.len()), (1, 0), "{errors:?}");
        let (list, errors) = load(d.path(), "nothing");
        assert!(list.is_empty() && errors.len() == 1, "{errors:?}");
        assert_eq!(load(d.path(), "../x").1.len(), 1);
        // One that is there and cannot be read is named, without its path.
        std::fs::create_dir_all(d.path().join("features/odd.toml")).unwrap();
        let (list, errors) = load(d.path(), "odd");
        assert!(list.is_empty() && errors.len() == 1, "{errors:?}");
        assert!(errors[0].contains("\"odd\""), "{errors:?}");
        assert!(
            !errors[0].contains(d.path().to_str().unwrap()),
            "{errors:?}"
        );
    }
}
