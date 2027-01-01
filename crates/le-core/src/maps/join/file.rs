//! `map-joins.json`: the joins a user saved with a project (LTPROJ.md
//! section 13).
//!
//! The file is optional. A project without it has no joins, which is how every
//! project made before the file existed reads. It is read whole or not at all:
//! a file with a key this build does not know, another schema number, a join
//! that breaks a rule of the format, or more than [`LIMIT`] bytes is an error
//! to the caller, and such a file is never written over. A save is refused
//! when the file is no longer the one the caller read, so two windows cannot
//! undo each other's joins.
//!
//! Nothing here looks at a map. Whether the parts of a saved join still fit
//! together is found out each time it is built ([`super::Joined::from_record`]).

use std::collections::HashSet;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Kind, MAX_PARTS, Record};
use crate::project::{Project, SCHEMA_VERSION, fsio, is_safe_id, schema};

pub const FILE: &str = "map-joins.json";
/// The most bytes the file may have.
pub const LIMIT: u64 = 1 << 20;
/// The most joins a project may have.
pub const MAX_JOINS: usize = 256;
/// The most characters a join's name may have.
pub const MAX_NAME_CHARS: usize = 100;
/// The most characters the unit of a join of high and low bytes may have.
pub const MAX_UNIT_CHARS: usize = 32;
/// The most digits after the point such a join may ask for, as for a map.
pub const MAX_PRECISION: u8 = 8;

/// What a save is refused with when the file changed after it was read.
pub const CHANGED: &str = "The joined maps changed elsewhere. Open the list again.";

/// The joins of a project, as the file holds them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Joins {
    pub schema_version: u32,
    pub joins: Vec<Record>,
}

impl Default for Joins {
    fn default() -> Self {
        Joins { schema_version: SCHEMA_VERSION, joins: Vec::new() }
    }
}

impl Joins {
    /// The joins of `project`. No file is no joins.
    pub fn read(project: &Project) -> Result<Joins, String> {
        Self::load(project.root())
    }

    /// Write the joins of `project`. `prior` is what the caller read before it
    /// made its change.
    pub fn save(&self, project: &Project, prior: &Joins) -> Result<(), String> {
        if !project.is_writable() {
            return Err("Read-only project.".into());
        }
        self.store(project.root(), prior)
    }

    /// [`Joins::read`] for the project folder `root`.
    pub fn load(root: &Path) -> Result<Joins, String> {
        let path = root.join(FILE);
        let bytes = match fsio::read_confined(root, &path, LIMIT) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Joins::default()),
            Err(e) => return Err(format!("{FILE}: {e}")),
        };
        let raw: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{FILE}: {e}"))?;
        // First, so that a file of a newer build is named as one and not as a file with a wrong key.
        schema::check(&path, &raw).map_err(|e| e.to_string())?;
        let joins: Joins = serde_json::from_value(raw).map_err(|e| format!("{FILE}: {e}"))?;
        joins.check().map_err(|e| format!("{FILE}: {e}"))?;
        Ok(joins)
    }

    /// [`Joins::save`] for the project folder `root`. Nothing is written when
    /// the file there cannot be read, was written by a newer build, or is not
    /// `prior`.
    pub fn store(&self, root: &Path, prior: &Joins) -> Result<(), String> {
        self.check()?;
        if Self::load(root)? != *prior {
            return Err(CHANGED.into());
        }
        let mut bytes =
            serde_json::to_vec_pretty(&Joins { schema_version: SCHEMA_VERSION, joins: self.joins.clone() }).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        if bytes.len() as u64 > LIMIT {
            return Err("The joined maps exceed 1 MiB.".into());
        }
        fsio::atomic_write(&root.join(FILE), &bytes).map_err(|e| format!("{FILE}: {e}"))
    }

    /// The join called `name`, without regard to case or to spaces around it.
    pub fn named(&self, name: &str) -> Option<&Record> {
        let wanted = key(name);
        self.joins.iter().find(|join| key(&join.name) == wanted)
    }

    /// The rules of the format that a schema number alone does not give: what
    /// a reader refuses a file for, and what is never written.
    pub fn check(&self) -> Result<(), String> {
        if self.joins.len() > MAX_JOINS {
            return Err(format!("A project takes at most {MAX_JOINS} joins."));
        }
        let mut names = HashSet::new();
        for join in &self.joins {
            let name = join.name.trim();
            if name.is_empty() || join.name.chars().count() > MAX_NAME_CHARS {
                return Err(format!("A join's name has 1 to {MAX_NAME_CHARS} characters."));
            }
            if !names.insert(key(name)) {
                return Err(format!("Two joins are called {name}."));
            }
            check_record(join).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }
}

/// What two names are the same join by.
fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn check_record(join: &Record) -> Result<(), String> {
    let count = join.members.len();
    if join.kind == Kind::Bytes && count != 2 {
        return Err("Choose one map of high bytes and one of low bytes.".into());
    }
    if count < 2 {
        return Err("Select at least two maps.".into());
    }
    if count > MAX_PARTS {
        return Err(format!("A join takes at most {MAX_PARTS} maps."));
    }
    let mut seen = HashSet::new();
    for member in &join.members {
        if !is_safe_id(&member.0) || !is_safe_id(&member.1) {
            return Err("A pack or map ID is not valid.".into());
        }
        if !seen.insert(member) {
            return Err("A map is in the join twice.".into());
        }
    }
    match (join.kind, &join.value) {
        (Kind::Bytes, None) => Err("A join of high and low bytes needs its value settings.".into()),
        (Kind::Bytes, Some(value)) => {
            if !value.factor.is_finite() || value.factor == 0.0 || !value.offset.is_finite() {
                return Err("The factor must be a number other than 0, and the offset a number.".into());
            }
            if value.unit.chars().count() > MAX_UNIT_CHARS {
                return Err(format!("The unit has at most {MAX_UNIT_CHARS} characters."));
            }
            if value.precision.is_some_and(|digits| digits > MAX_PRECISION) {
                return Err(format!("The precision is at most {MAX_PRECISION} digits."));
            }
            Ok(())
        }
        (Kind::Rows | Kind::Columns, Some(_)) => Err("Only a join of high and low bytes has value settings.".into()),
        (Kind::Rows | Kind::Columns, None) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::ValueSpec;
    use super::*;

    fn folder() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lt-map-joins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn member(map: &str) -> (String, String) {
        ("p".to_string(), map.to_string())
    }

    fn two() -> Joins {
        let rows = Record { name: "Ignition, both halves".into(), kind: Kind::Rows, members: vec![member("b"), member("a")], value: None };
        let value = ValueSpec { signed: false, factor: 0.1, offset: 0.0, unit: "mbar".into(), precision: Some(1) };
        let bytes = Record { name: "Boost limit".into(), kind: Kind::Bytes, members: vec![member("hi"), member("lo")], value: Some(value) };
        Joins { joins: vec![rows, bytes], ..Joins::default() }
    }

    #[test]
    fn joins_are_saved_and_read_back() {
        let dir = folder();
        // A project from before the file existed has no joins, and that is no error.
        let none = Joins::load(&dir).unwrap();
        assert_eq!(none, Joins::default());
        let joins = two();
        joins.store(&dir, &none).unwrap();
        assert_eq!(Joins::load(&dir).unwrap(), joins, "in the order they were saved, members in join order");
        assert_eq!(joins.named(" boost LIMIT ").map(|join| join.kind), Some(Kind::Bytes));
        // The file is the shape the specification gives.
        let written: Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        let expected = serde_json::json!({ "schemaVersion": 1, "joins": [
            { "name": "Ignition, both halves", "kind": "rows", "members": [["p", "b"], ["p", "a"]] },
            { "name": "Boost limit", "kind": "bytes", "members": [["p", "hi"], ["p", "lo"]],
              "value": { "signed": false, "factor": 0.1, "offset": 0.0, "unit": "mbar", "precision": 1 } },
        ] });
        assert_eq!(written, expected);
        // A save that started from a list the file no longer holds is refused, and the file stays.
        let fewer = Joins { joins: joins.joins[..1].to_vec(), ..Joins::default() };
        assert_eq!(fewer.store(&dir, &none).unwrap_err(), CHANGED);
        assert_eq!(Joins::load(&dir).unwrap(), joins);
        fewer.store(&dir, &joins).unwrap();
        assert_eq!(Joins::load(&dir).unwrap(), fewer);
        // What breaks a rule of the format is not written.
        let broken = |change: &dyn Fn(&mut Joins)| {
            let mut joins = two();
            change(&mut joins);
            let refused = joins.store(&dir, &fewer).unwrap_err();
            assert_eq!(Joins::load(&dir).unwrap(), fewer, "{refused}");
            refused
        };
        assert_eq!(broken(&|j| j.joins[1].name = "IGNITION, both halves ".into()), "Two joins are called IGNITION, both halves.");
        assert_eq!(broken(&|j| j.joins[0].name = " ".into()), "A join's name has 1 to 100 characters.");
        assert_eq!(broken(&|j| j.joins[0].members[1] = member("b")), "Ignition, both halves: A map is in the join twice.");
        assert_eq!(broken(&|j| j.joins[0].members[1] = member("a/b")), "Ignition, both halves: A pack or map ID is not valid.");
        assert_eq!(broken(&|j| j.joins[0].members.truncate(1)), "Ignition, both halves: Select at least two maps.");
        assert_eq!(broken(&|j| j.joins[1].value = None), "Boost limit: A join of high and low bytes needs its value settings.");
        assert_eq!(
            broken(&|j| j.joins[0].value = Some(ValueSpec::default())),
            "Ignition, both halves: Only a join of high and low bytes has value settings."
        );
        assert!(broken(&|j| j.joins[1].value.as_mut().unwrap().factor = 0.0).starts_with("Boost limit: The factor must be"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unknown_key_another_schema_number_or_an_oversize_file_is_refused() {
        let dir = folder();
        let path = dir.join(FILE);
        let join = r#"{"name":"A","kind":"rows","members":[["p","a"],["p","b"]]}"#;
        let oversize = format!(r#"{{"schemaVersion":1,"joins":[{join}]{}}}"#, " ".repeat(LIMIT as usize));
        let files = [
            (format!(r#"{{"schemaVersion":1,"joins":[{join}],"tool":"x"}}"#), "unknown field"),
            (format!(r#"{{"schemaVersion":1,"joins":[{}]}}"#, join.replace("\"kind\"", "\"note\":\"\",\"kind\"")), "unknown field"),
            (format!(r#"{{"schemaVersion":2,"joins":[{join}]}}"#), "newer LlandowEditor"),
            (format!(r#"{{"joins":[{join}]}}"#), "no schemaVersion"),
            (format!(r#"{{"schemaVersion":1,"joins":[{}]}}"#, join.replace("rows", "planes")), "unknown variant"),
            (format!(r#"{{"schemaVersion":1,"joins":[{join},{join}]}}"#), "Two joins are called A."),
            (oversize, ""),
            ("{".to_string(), ""),
        ];
        for (text, why) in &files {
            std::fs::write(&path, text).unwrap();
            let refused = Joins::load(&dir).unwrap_err();
            assert!(refused.contains(why), "{refused}");
            // Such a file is never written over, whatever the caller thinks it read.
            for prior in [Joins::default(), two()] {
                assert!(two().store(&dir, &prior).is_err());
            }
            assert_eq!(std::fs::read(&path).unwrap(), text.as_bytes());
        }
        // The same join in a file that is not refused, so each refusal above is for its own reason.
        std::fs::write(&path, format!(r#"{{"schemaVersion":1,"joins":[{join}]}}"#)).unwrap();
        assert_eq!(Joins::load(&dir).unwrap().joins.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
