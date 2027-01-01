//! The per-user file that holds naming rules and learned axes, and the same
//! layout for a file of rules that is exported.
//!
//! It fails closed: a file that cannot be read as what it should be, or that a
//! newer build wrote, is reported and never written over.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::axis_profiles::LearnedAxis;
use super::rules::NamingRule;
use crate::limits::MAX_SMALL_FILE_BYTES;
use crate::project::fsio;
use crate::userfile::{Stamp, stamp};

pub const LABELS_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Labels {
    #[serde(default)]
    pub rules: Vec<NamingRule>,
    #[serde(default)]
    pub axes: Vec<LearnedAxis>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    schema_version: u32,
    #[serde(default)]
    rules: Vec<NamingRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    axes: Vec<LearnedAxis>,
}

/// What an import added to the rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub added: usize,
    /// Already there, word for word.
    pub known: usize,
    /// Added under another name, because a different rule had the name.
    pub renamed: usize,
}

impl Labels {
    pub fn from_bytes(bytes: &[u8]) -> Result<Labels, String> {
        match stamp(bytes) {
            Stamp::Version(v) if v > LABELS_VERSION => {
                return Err(format!("It was written by a newer version of LlandowEditor (format {v})."));
            }
            Stamp::Version(_) => {}
            Stamp::Unversioned | Stamp::Unreadable => return Err("It is not a file of naming rules.".into()),
        }
        let stored: Stored = serde_json::from_slice(bytes).map_err(|e| format!("It is damaged: {e}."))?;
        for rule in &stored.rules {
            rule.validate().map_err(|e| format!("The rule “{}” is not valid: {e}.", rule.name))?;
        }
        for axis in &stored.axes {
            axis.validate().map_err(|e| format!("A learned axis is not valid: {e}."))?;
        }
        Ok(Labels { rules: stored.rules, axes: stored.axes })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let stored = Stored { schema_version: LABELS_VERSION, rules: self.rules.clone(), axes: self.axes.clone() };
        let bytes = serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
            return Err("The rules and learned axes are too large to save.".into());
        }
        Ok(bytes)
    }

    /// The file at `path`; empty if there is none yet.
    pub fn read(path: &Path) -> Result<Labels, String> {
        let failed = |why: String| format!("Cannot use {}. {why} It has been left as it is.", path.display());
        match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => Labels::from_bytes(&bytes).map_err(failed),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Labels::default()),
            Err(e) => Err(failed(format!("{e}."))),
        }
    }

    /// Change the file at `path` as it is now (another window may have saved
    /// since it was last read). Nothing is written if it cannot be read or
    /// `change` refuses.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Labels) -> Result<T, String>) -> Result<(Labels, T), String> {
        let mut labels = Labels::read(path)?;
        let out = change(&mut labels)?;
        let bytes = labels.to_bytes()?;
        let save = || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            fsio::atomic_write(path, &bytes)
        };
        save().map_err(|e| format!("Could not save {}. {e}", path.display()))?;
        Ok((labels, out))
    }

    fn rule_at(&self, name: &str) -> Option<usize> {
        self.rules.iter().position(|r| r.name == name)
    }

    /// Save `rule`: a new one (`replacing` is `None`) or in place of the rule
    /// of that name. Two rules never share a name.
    pub fn put_rule(&mut self, replacing: Option<&str>, mut rule: NamingRule) -> Result<(), String> {
        rule.name = rule.name.trim().to_string();
        rule.validate().map_err(|e| format!("Not saved: {e}."))?;
        let at = match replacing {
            Some(old) => Some(self.rule_at(old).ok_or(format!("The rule “{old}” is no longer there."))?),
            None => None,
        };
        if self.rule_at(&rule.name).is_some_and(|other| Some(other) != at) {
            return Err(format!("There is already a rule named “{}”. Choose another name.", rule.name));
        }
        match at {
            Some(i) => self.rules[i] = rule,
            None => self.rules.push(rule),
        }
        Ok(())
    }

    pub fn remove_rule(&mut self, name: &str) -> Result<(), String> {
        let at = self.rule_at(name).ok_or(format!("The rule “{name}” is no longer there."))?;
        self.rules.remove(at);
        Ok(())
    }

    pub fn remove_axis(&mut self, entry: &LearnedAxis) -> Result<(), String> {
        let at = self.axes.iter().position(|a| a == entry).ok_or("That entry is no longer there.")?;
        self.axes.remove(at);
        Ok(())
    }

    /// Add another file's rules, never changing one that is already there.
    pub fn import_rules(&mut self, from: &[NamingRule]) -> Imported {
        let mut out = Imported::default();
        for rule in from {
            if self.rules.iter().any(|r| same_but_for_name(r, rule)) {
                out.known += 1;
                continue;
            }
            let mut rule = rule.clone();
            if self.rule_at(&rule.name).is_some() {
                let base = rule.name.clone();
                let mut n = 2;
                while self.rule_at(&rule.name).is_some() {
                    rule.name = format!("{base} {n}");
                    n += 1;
                }
                out.renamed += 1;
            }
            out.added += 1;
            self.rules.push(rule);
        }
        out
    }
}

/// Whether two rules fit the same maps and give them the same things.
fn same_but_for_name(a: &NamingRule, b: &NamingRule) -> bool {
    NamingRule { name: b.name.clone(), ..a.clone() } == *b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataMode, Image, maps::MapDef};

    /// A new folder of this test's own, taken away again when it is dropped.
    struct Temp(std::path::PathBuf);

    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("le-labels-{}", crate::maps::new_id()));
            std::fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn rule(name: &str) -> NamingRule {
        let map = MapDef::new(name, "e", 0, 2, 1, DataMode::U8);
        NamingRule::capture(&map, &Image::new(vec![1, 2])).unwrap()
    }

    fn labels(names: &[&str]) -> Labels {
        Labels { rules: names.iter().map(|n| rule(n)).collect(), axes: Vec::new() }
    }

    #[test]
    fn the_file_round_trips_and_a_missing_one_is_empty() {
        let dir = Temp::new();
        let path = dir.0.join("sub").join("map-labels.json");
        assert_eq!(Labels::read(&path).unwrap(), Labels::default());
        let (saved, ()) = Labels::update(&path, |l| l.put_rule(None, rule("A"))).unwrap();
        assert_eq!(Labels::read(&path).unwrap(), saved);
        assert_eq!(saved, labels(&["A"]));
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"schemaVersion\": 1"));
    }

    #[test]
    fn a_damaged_or_newer_file_is_reported_and_left_alone() {
        let dir = Temp::new();
        let path = dir.0.join("map-labels.json");
        for (bytes, why) in [
            ("{\"schemaVersion\":1,\"rules\":[{", "not a file of naming rules"),
            ("{\"rules\":[]}", "not a file of naming rules"),
            ("{\"schemaVersion\":1,\"rules\":7}", "damaged"),
            ("{\"schemaVersion\":1,\"more\":[]}", "damaged"),
            ("{\"schemaVersion\":2,\"rules\":[]}", "newer version"),
        ] {
            std::fs::write(&path, bytes).unwrap();
            let e = Labels::read(&path).unwrap_err();
            assert!(e.contains(why) && e.contains("left as it is"), "{bytes}: {e}");
            assert!(Labels::update(&path, |l| l.put_rule(None, rule("A"))).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
        let mut bad = labels(&["A"]);
        bad.rules[0].columns = 0;
        std::fs::write(&path, serde_json::to_vec(&serde_json::json!({"schemaVersion": 1, "rules": bad.rules})).unwrap()).unwrap();
        assert!(Labels::read(&path).unwrap_err().contains("is not valid"));
    }

    #[test]
    fn a_file_past_the_size_limit_is_not_read() {
        let dir = Temp::new();
        let path = dir.0.join("map-labels.json");
        std::fs::File::create(&path).unwrap().set_len(MAX_SMALL_FILE_BYTES + 1).unwrap();
        assert!(Labels::read(&path).unwrap_err().contains("left as it is"));
    }

    #[test]
    fn rules_are_added_renamed_replaced_and_removed_under_unique_names() {
        let mut l = labels(&["A", "B"]);
        assert!(l.put_rule(None, rule("A")).unwrap_err().contains("already a rule"));
        assert!(l.put_rule(Some("B"), rule("A")).unwrap_err().contains("already a rule"));
        assert!(l.put_rule(Some("C"), rule("D")).unwrap_err().contains("no longer there"));
        assert!(l.put_rule(None, rule(" ")).unwrap_err().contains("needs a name"));
        l.put_rule(Some("B"), rule(" C ")).unwrap();
        l.put_rule(Some("A"), NamingRule { unit: "K".into(), ..rule("A") }).unwrap();
        assert_eq!(l.rules.iter().map(|r| (r.name.as_str(), r.unit.as_str())).collect::<Vec<_>>(), [("A", "K"), ("C", "")]);
        l.remove_rule("A").unwrap();
        assert!(l.remove_rule("A").is_err());
        assert_eq!(l.rules.len(), 1);
    }

    #[test]
    fn an_import_skips_what_is_there_and_renames_a_clash() {
        let mut l = labels(&["A", "B"]);
        let same = rule("A");
        let clash = NamingRule { unit: "K".into(), ..rule("B") };
        let fresh = NamingRule { unit: "V".into(), ..rule("C") };
        let got = l.import_rules(&[same, clash.clone(), fresh]);
        assert_eq!(got, Imported { added: 2, known: 1, renamed: 1 });
        assert_eq!(l.rules.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["A", "B", "B 2", "C"]);
        // Importing the same file again adds nothing, under any name.
        assert_eq!(l.import_rules(&[clash]), Imported { added: 0, known: 1, renamed: 0 });
    }
}
