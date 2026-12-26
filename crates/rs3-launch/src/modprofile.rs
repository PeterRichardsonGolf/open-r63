//! Launch profiles: a named set of mod layers, a mod keyword and a private overlay.
//! Profile files are JSON at `<data>/mod-profiles/<name>.json`.

use std::path::{Path, PathBuf};

use crate::keys::choices::OwnKeys;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModProfile {
    pub name: String,
    /// `[Core.System] CurrentMod` value, the `.mod` file's m_szKeyword (e.g. "SupplyDrop").
    pub mod_keyword: String,
    /// Layer names under `<data>/mods/`, lowest priority first.
    pub layers: Vec<String>,
    /// Weapon attachment description classes the gear menus must not offer (see
    /// `crate::gadget_hide`), with or without their package: `LegacyDescHolo`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_gadgets: Vec<String>,
    /// The feature list the session's feature log follows (see `crate::devenv::features`):
    /// `ce-2.6`. None: no feature log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<String>,
    /// First-start setup made this profile, so a later setup run may refresh its layers (after
    /// the player agrees). Setup never changes a profile without it.
    #[serde(default)]
    pub made_by_setup: bool,
    /// The name to show: what the mod calls itself, or what the player typed, also when that is
    /// `name`. None: the one that [`crate::names`] has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The game's own HUD pictures in place of the mod's (see [`crate::original_hud`]). The player's
    /// choice; off in every new profile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub original_hud: bool,
    /// The player's own keys for this profile (see [`crate::keys::choices`]).
    #[serde(default, skip_serializing_if = "OwnKeys::is_empty")]
    pub keys: OwnKeys,
}

pub struct Resolved {
    pub layers: Vec<PathBuf>,
    pub overlay: PathBuf,
    pub mod_keyword: String,
    pub hidden_gadgets: Vec<String>,
    pub features: Option<String>,
}

/// Accepts a name that is exactly one normal path component: no separators, no `.` or `..`,
/// not absolute, not empty. Profile and layer names become path components under the data
/// folder, so anything else could reach outside it.
pub(crate) fn valid_name(name: &str) -> Result<(), String> {
    use std::path::Component;
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(n)), None) if n == name && !name.contains('\\') => Ok(()),
        _ => Err(format!("invalid name {name:?}")),
    }
}

fn profile_path(data: &Path, name: &str) -> PathBuf {
    data.join("mod-profiles").join(format!("{name}.json"))
}

impl ModProfile {
    /// The name to show for it, where no other profile is shown beside it.
    pub fn shown(&self) -> String {
        crate::names::shown(&self.name, self.title.as_deref())
    }

    /// For one that takes the place of `old`: what the player chose for that one stays. It is called
    /// what the player knows it by; only a profile that never had a title gets the mod's own.
    pub(crate) fn keep_choices_of(&mut self, old: &Self) {
        if old.title.is_some() || self.name != old.name {
            self.title.clone_from(&old.title);
        }
        self.original_hud = old.original_hud;
        self.keys.clone_from(&old.keys);
    }

    pub fn vanilla() -> Self {
        Self {
            name: "vanilla".into(),
            mod_keyword: "RavenShield".into(),
            layers: Vec::new(),
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
    }

    pub fn load(data: &Path, name: &str) -> Result<Self, String> {
        if name == "vanilla" {
            return Ok(Self::vanilla());
        }
        valid_name(name).map_err(|e| format!("profile {e}"))?;
        let path = profile_path(data, name);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read profile {}: {e}", path.display()))?;
        let p: Self = serde_json::from_str(&text)
            .map_err(|e| format!("bad profile {}: {e}", path.display()))?;
        if p.name != name {
            return Err(format!(
                "profile {name}: file {} says its name is {:?}",
                path.display(),
                p.name
            ));
        }
        Ok(p)
    }

    /// Each name in the profile that is used as a file or folder name.
    fn check_names(&self) -> std::io::Result<()> {
        valid_name(&self.name)
            .and_then(|()| self.layers.iter().try_for_each(|l| valid_name(l)))
            .and_then(|()| self.features.iter().try_for_each(|f| valid_name(f)))
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
    }

    /// Writes the profile; a write that fails leaves the old file as it was.
    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        self.check_names()?;
        let path = profile_path(data, &self.name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::setup::copy::write_whole(&path, text.as_bytes())
    }

    /// Writes the profile only when no file of that name exists yet (created exclusively, so
    /// another profile's file is never replaced). Returns whether it wrote.
    pub fn save_new(&self, data: &Path) -> std::io::Result<bool> {
        self.check_names()?;
        let path = profile_path(data, &self.name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::setup::copy::write_new_whole(&path, text.as_bytes())
    }

    pub fn list(data: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(data.join("mod-profiles"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()? != "json" {
                    return None;
                }
                let n = p.file_stem()?.to_str()?.to_string();
                (n != "vanilla").then_some(n)
            })
            .collect();
        names.sort();
        names.insert(0, "vanilla".into());
        names
    }

    /// The layer folders under `<data>/mods/`, checked to exist. Touches nothing.
    pub fn resolve_layers(&self, data: &Path) -> Result<Vec<PathBuf>, String> {
        valid_name(&self.name).map_err(|e| format!("profile {e}"))?;
        let mut layers = Vec::new();
        for l in &self.layers {
            valid_name(l).map_err(|e| format!("profile {}: layer {e}", self.name))?;
            let p = data.join("mods").join(l);
            if !p.is_dir() {
                return Err(format!("profile {}: layer {l} missing at {}", self.name, p.display()));
            }
            layers.push(p);
        }
        Ok(layers)
    }

    /// This profile's private overlay folder under `data` (vanilla keeps the plain `overlay`).
    pub fn overlay_dir(&self, data: &Path) -> PathBuf {
        if self.name == "vanilla" {
            data.join("overlay")
        } else {
            data.join("overlays").join(&self.name)
        }
    }

    pub fn resolve(&self, data: &Path) -> Result<Resolved, String> {
        self.resolve_with(data, self.resolve_layers(data)?)
    }

    /// [`ModProfile::resolve`] with the layers the caller worked out (see
    /// [`crate::builtin_layers::play_layers`]).
    pub fn resolve_with(&self, data: &Path, layers: Vec<PathBuf>) -> Result<Resolved, String> {
        valid_name(&self.name).map_err(|e| format!("profile {e}"))?;
        if let Some(f) = &self.features {
            valid_name(f).map_err(|e| format!("profile {}: features {e}", self.name))?;
        }
        let vanilla_overlay = data.join("overlay");
        let overlay = if self.name == "vanilla" {
            vanilla_overlay
        } else {
            let own = data.join("overlays").join(&self.name);
            let rel = Path::new("Save").join("Profiles").join("user.ini");
            let (src, dst) = (vanilla_overlay.join(&rel), own.join(&rel));
            if src.is_file() && !dst.exists() {
                let io = |e: std::io::Error| format!("seeding {}: {e}", dst.display());
                std::fs::create_dir_all(dst.parent().unwrap()).map_err(io)?;
                // Whole or not at all: the next start takes a file that is there for the player's.
                std::fs::read(&src)
                    .and_then(|binds| crate::setup::copy::write_new_whole(&dst, &binds))
                    .map_err(io)?;
            }
            own
        };
        Ok(Resolved { layers, overlay, mod_keyword: self.mod_keyword.clone(), hidden_gadgets: self.hidden_gadgets.clone(), features: self.features.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs3-modprofile-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The first start of a mod profile gives it a copy of the player's key binds.
    #[test]
    fn a_profile_gets_all_of_the_key_binds_and_can_change_them() {
        let d = tmp("binds");
        let binds = d.join("overlay/Save/Profiles/user.ini");
        fs::create_dir_all(binds.parent().unwrap()).unwrap();
        fs::write(&binds, "R=Reload").unwrap();
        let mut kept = fs::metadata(&binds).unwrap().permissions();
        let usual = kept.clone();
        kept.set_readonly(true);
        fs::set_permissions(&binds, kept).unwrap();
        let p = ModProfile { name: "zombies".into(), ..ModProfile::vanilla() };
        let own = d.join("overlays/zombies/Save/Profiles/user.ini");
        // Nothing can be written there. (A device that is full half-way: `write_new_whole`.)
        #[cfg(unix)]
        {
            let dir = own.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            if let Some(blocked) = crate::test_fs::Block::FolderMode.set(dir) {
                assert!(p.resolve(&d).is_err());
                drop(blocked);
                assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
            }
        }
        p.resolve(&d).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "R=Reload");
        assert!(!fs::metadata(&own).unwrap().permissions().readonly());
        fs::set_permissions(&binds, usual).unwrap();
    }

    #[test]
    fn vanilla_needs_no_file_and_uses_the_player_overlay() {
        let d = tmp("vanilla");
        let r = ModProfile::load(&d, "vanilla").unwrap().resolve(&d).unwrap();
        assert_eq!(r.overlay, d.join("overlay"));
        assert!(r.layers.is_empty());
        assert_eq!(r.mod_keyword, "RavenShield");
    }

    #[test]
    fn a_saved_profile_round_trips() {
        let d = tmp("roundtrip");
        let p = ModProfile {
            name: "supplydrop".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec!["ce-base".into(), "supplydrop".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        p.save(&d).unwrap();
        assert_eq!(ModProfile::load(&d, "supplydrop").unwrap(), p);
        assert_eq!(ModProfile::list(&d), vec!["vanilla", "supplydrop"]);
    }

    #[test]
    fn hidden_gadgets_round_trip_and_an_old_profile_without_them_still_loads() {
        let d = tmp("hidden");
        let mut p = prof("pack", &[]);
        p.hidden_gadgets = vec!["optics20_d.LegacyDescHolo".into(), "LegacyDescHoloS".into()];
        p.save(&d).unwrap();
        assert_eq!(ModProfile::load(&d, "pack").unwrap(), p);
        assert_eq!(p.resolve(&d).unwrap().hidden_gadgets, p.hidden_gadgets);
        let old = r#"{"name": "old", "mod_keyword": "X", "layers": []}"#;
        fs::write(d.join("mod-profiles/old.json"), old).unwrap();
        assert!(ModProfile::load(&d, "old").unwrap().hidden_gadgets.is_empty());
    }

    #[test]
    fn the_original_hud_is_off_unless_the_profile_says_so() {
        let d = tmp("hud");
        let mut p = prof("pack", &[]);
        p.save(&d).unwrap();
        let file = d.join("mod-profiles/pack.json");
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("original_hud"), "{text}");
        assert!(!ModProfile::load(&d, "pack").unwrap().original_hud);
        p.original_hud = true;
        p.save(&d).unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains("\"original_hud\": true"));
        assert_eq!(ModProfile::load(&d, "pack").unwrap(), p);
        assert!(!ModProfile::vanilla().original_hud);
    }

    #[test]
    fn a_file_from_before_the_keys_loads_and_is_written_without_them() {
        let d = tmp("keys");
        let mut p = prof("pack", &[]);
        p.save(&d).unwrap();
        let file = d.join("mod-profiles/pack.json");
        let text = fs::read_to_string(&file).unwrap();
        assert!(!text.contains("keys"), "{text}");
        let old = ModProfile::load(&d, "pack").unwrap();
        assert!(old.keys.is_empty());
        old.save(&d).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        let keys = r#"{"input":{"SmartRoe":{"key":"K","n":3}}}"#;
        p.keys = serde_json::from_str(keys).unwrap();
        p.save(&d).unwrap();
        assert_eq!(ModProfile::load(&d, "pack").unwrap(), p);
    }

    #[test]
    fn a_missing_layer_is_an_error() {
        let d = tmp("missing");
        let p = ModProfile {
            name: "x".into(),
            mod_keyword: "X".into(),
            layers: vec!["ce-base".into()],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        let e = p.resolve(&d).err().unwrap();
        assert!(e.contains("ce-base"), "{e}");
        assert!(e.contains(&d.join("mods").join("ce-base").display().to_string()), "{e}");
    }

    #[test]
    fn a_new_profile_starts_with_the_vanilla_user_ini_once() {
        let d = tmp("userini");
        let van = d.join("overlay/Save/Profiles");
        fs::create_dir_all(&van).unwrap();
        fs::write(van.join("user.ini"), "A").unwrap();
        let p = ModProfile {
            name: "supplydrop".into(),
            mod_keyword: "SupplyDrop".into(),
            layers: vec![],
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        };
        let r = p.resolve(&d).unwrap();
        let own = r.overlay.join("Save/Profiles/user.ini");
        assert_eq!(r.overlay, d.join("overlays/supplydrop"));
        assert_eq!(fs::read_to_string(&own).unwrap(), "A");
        fs::write(&own, "B").unwrap();
        fs::write(van.join("user.ini"), "C").unwrap();
        p.resolve(&d).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "B");
    }

    fn prof(name: &str, layers: &[&str]) -> ModProfile {
        ModProfile {
            name: name.into(),
            mod_keyword: "X".into(),
            layers: layers.iter().map(|l| l.to_string()).collect(),
            hidden_gadgets: Vec::new(),
            features: None,
            made_by_setup: false,
            title: None,
            original_hud: false,
            keys: Default::default(),
        }
    }

    #[test]
    fn a_name_with_a_separator_or_dotdot_is_rejected_everywhere() {
        let d = tmp("badname");
        for bad in ["a/b", "a\\b", "..", "../x", "/abs", "", "."] {
            assert!(ModProfile::load(&d, bad).is_err(), "load {bad:?}");
            assert!(prof(bad, &[]).save(&d).is_err(), "save {bad:?}");
            assert!(prof(bad, &[]).resolve(&d).is_err(), "resolve {bad:?}");
        }
        assert!(!d.join("mod-profiles").exists(), "nothing written");
        let ok = prof("v1..2", &[]);
        ok.save(&d).unwrap();
        assert_eq!(ModProfile::load(&d, "v1..2").unwrap(), ok);
        assert!(ok.resolve(&d).is_ok());
    }

    #[test]
    fn a_new_profile_with_a_bad_feature_list_name_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let mut p = prof("x", &[]);
        p.features = Some("../../x".into());
        assert_eq!(p.save_new(d.path()).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert!(!d.path().join("mod-profiles").exists());
        p.features = Some("ce-2.6".into());
        assert!(p.save_new(d.path()).unwrap());
    }

    #[test]
    fn save_rejects_a_bad_layer_name() {
        let d = tmp("savelayer");
        assert!(prof("p", &["../x"]).save(&d).is_err());
        assert!(!d.join("mod-profiles").exists());
    }

    #[test]
    fn an_absolute_or_dotted_layer_is_rejected() {
        let d = tmp("badlayer");
        for bad in ["/etc", "..", "../x", "a/b", ""] {
            let e = prof("p", &[bad]).resolve(&d).err().expect(bad);
            assert!(e.contains("invalid"), "{bad:?}: {e}");
        }
    }

    #[test]
    fn a_file_whose_name_field_differs_is_rejected() {
        let d = tmp("mismatch");
        fs::create_dir_all(d.join("mod-profiles")).unwrap();
        let other = serde_json::to_string(&prof("other", &[])).unwrap();
        fs::write(d.join("mod-profiles/p.json"), other).unwrap();
        let e = ModProfile::load(&d, "p").err().unwrap();
        assert!(e.contains("other"), "{e}");
    }

    #[test]
    fn an_old_profile_without_features_loads() {
        let d = tmp("features");
        fs::create_dir_all(d.join("mod-profiles")).unwrap();
        let old = r#"{"name": "old", "mod_keyword": "X", "layers": []}"#;
        fs::write(d.join("mod-profiles/old.json"), old).unwrap();
        assert_eq!(ModProfile::load(&d, "old").unwrap().features, None);

        let mut p = prof("pack", &[]);
        p.features = Some("ce-2.6".into());
        p.save(&d).unwrap();
        assert_eq!(ModProfile::load(&d, "pack").unwrap(), p);
        assert_eq!(p.resolve(&d).unwrap().features, p.features);
        p.features = Some("../x".into());
        assert!(p.save(&d).is_err() && p.resolve(&d).is_err());
    }
}
