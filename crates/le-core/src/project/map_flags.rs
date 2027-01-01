//! `map-flags.json`: the flag a tuner puts on a map while working through a
//! file, "to check" or "done" (LTPROJ.md section 13).
//!
//! The file is optional and goes with the project. A project without it has
//! no flags, which is how every project made before the file existed reads.
//! It carries the project's `schemaVersion` ([`super::schema`]): a file with
//! none, or one a newer build wrote, is an error to the caller and is never
//! written over. What this build does not know in a file it can read (other
//! keys, another flag) is kept when the file is written again.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::fsio::{atomic_write, read_confined};
use super::{SCHEMA_VERSION, schema};

pub const FILE: &str = "map-flags.json";

/// What a map is flagged as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flag {
    /// Still to look at.
    ToCheck,
    Done,
}

impl Flag {
    pub const ALL: [Flag; 2] = [Flag::ToCheck, Flag::Done];

    /// As stored in the file.
    fn text(self) -> &'static str {
        match self {
            Flag::ToCheck => "toCheck",
            Flag::Done => "done",
        }
    }

    fn of_text(text: &str) -> Option<Flag> {
        Flag::ALL.into_iter().find(|f| f.text() == text)
    }

    /// As the user reads it.
    pub fn label(self) -> &'static str {
        match self {
            Flag::ToCheck => "To check",
            Flag::Done => "Done",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    pack_id: String,
    map_id: String,
    flag: String,
    #[serde(flatten)]
    more: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    schema_version: u32,
    #[serde(default)]
    flags: Vec<Entry>,
    #[serde(flatten)]
    more: BTreeMap<String, Value>,
}

/// One map's entry: the flag as the file has it, which may be one a later
/// build knows, and the keys this build does not know.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    flag: String,
    more: BTreeMap<String, Value>,
}

/// The flags of a project's maps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapFlags {
    /// By pack ID, then map ID: a list looks one up for every row it draws.
    maps: BTreeMap<String, BTreeMap<String, Kept>>,
    /// Keys of the file this build does not know.
    more: BTreeMap<String, Value>,
}

fn invalid(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

impl MapFlags {
    /// The flags of the project at `root`. A missing file is no flags; one
    /// that cannot be read, or that a newer build wrote, is an error naming it.
    pub fn load(root: &Path) -> io::Result<MapFlags> {
        let path = root.join(FILE);
        let bytes = match read_confined(root, &path, crate::limits::MAX_PROJECT_JSON_BYTES) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(MapFlags::default()),
            Err(e) => return Err(e),
        };
        let raw: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(format!("{FILE}: {e}")))?;
        schema::check(&path, &raw).map_err(|e| invalid(e.to_string()))?;
        let stored: Stored = serde_json::from_value(raw).map_err(|e| invalid(format!("{FILE}: {e}")))?;
        let mut flags = MapFlags { maps: BTreeMap::new(), more: stored.more };
        // Where a pair is there twice, the last one counts.
        for e in stored.flags {
            flags.maps.entry(e.pack_id).or_default().insert(e.map_id, Kept { flag: e.flag, more: e.more });
        }
        Ok(flags)
    }

    fn save(&self, root: &Path) -> io::Result<()> {
        let path = root.join(FILE);
        schema::refuse_if_newer(&path).map_err(|e| invalid(e.to_string()))?;
        let flags = self
            .maps
            .iter()
            .flat_map(|(pack, maps)| {
                maps.iter().map(move |(map, kept)| Entry {
                    pack_id: pack.clone(),
                    map_id: map.clone(),
                    flag: kept.flag.clone(),
                    more: kept.more.clone(),
                })
            })
            .collect();
        let stored = Stored { schema_version: SCHEMA_VERSION, flags, more: self.more.clone() };
        atomic_write(&path, &super::json_bytes(FILE, &stored)?)
    }

    /// Change the flags of the project at `root` as they are on disk now
    /// (another window may have saved since they were last read), and write
    /// them. Nothing is written when the file there cannot be read.
    pub fn update(root: &Path, change: impl FnOnce(&mut MapFlags)) -> io::Result<MapFlags> {
        let mut flags = MapFlags::load(root)?;
        change(&mut flags);
        flags.save(root)?;
        Ok(flags)
    }

    /// The flag on a map, when it has one this build knows.
    pub fn get(&self, pack_id: &str, map_id: &str) -> Option<Flag> {
        Flag::of_text(&self.maps.get(pack_id)?.get(map_id)?.flag)
    }

    /// Flag a map, or take its flag off. A flag this build does not know is
    /// left on the map when asked to take its flag off: it shows none here.
    pub fn set(&mut self, pack_id: &str, map_id: &str, flag: Option<Flag>) {
        match flag {
            Some(flag) => {
                let kept = self
                    .maps
                    .entry(pack_id.to_owned())
                    .or_default()
                    .entry(map_id.to_owned())
                    .or_insert_with(|| Kept { flag: String::new(), more: BTreeMap::new() });
                kept.flag = flag.text().to_owned();
            }
            None => {
                let Some(maps) = self.maps.get_mut(pack_id) else { return };
                if maps.get(map_id).is_some_and(|kept| Flag::of_text(&kept.flag).is_some()) {
                    maps.remove(map_id);
                }
                if maps.is_empty() {
                    self.maps.remove(pack_id);
                }
            }
        }
    }

    /// No map has a flag this build knows.
    pub fn is_empty(&self) -> bool {
        !self.maps.values().flatten().any(|(_, kept)| Flag::of_text(&kept.flag).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_another_writer_is_read_and_what_is_not_known_is_kept() {
        let dir = std::env::temp_dir().join(format!("lt-map-flags-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        // A project from before the file existed has no flags, and that is no error.
        assert!(MapFlags::load(&dir).unwrap().is_empty());
        // The least a writer may write.
        std::fs::write(&path, br#"{"schemaVersion":1}"#).unwrap();
        assert!(MapFlags::load(&dir).unwrap().is_empty());
        // A later build's flag and keys, and a pair that is there twice.
        let other = br#"{"schemaVersion":1,"tool":"x","flags":[
            {"packId":"p","mapId":"a","flag":"toCheck"},
            {"packId":"p","mapId":"a","flag":"done","by":"Sam"},
            {"packId":"p","mapId":"b","flag":"later"}]}"#;
        std::fs::write(&path, other).unwrap();
        let read = MapFlags::load(&dir).unwrap();
        assert_eq!((read.get("p", "a"), read.get("p", "b")), (Some(Flag::Done), None));
        MapFlags::update(&dir, |f| {
            f.set("p", "a", Some(Flag::ToCheck));
            f.set("p", "b", None);
            f.set("p", "c", Some(Flag::Done));
        })
        .unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let expected = serde_json::json!({ "schemaVersion": 1, "tool": "x", "flags": [
            { "packId": "p", "mapId": "a", "flag": "toCheck", "by": "Sam" },
            { "packId": "p", "mapId": "b", "flag": "later" },
            { "packId": "p", "mapId": "c", "flag": "done" },
        ] });
        assert_eq!(written, expected);
        // Taking a flag off takes its entry out; the one this build does not know stays.
        let cleared = MapFlags::update(&dir, |f| ["a", "b", "c"].iter().for_each(|map| f.set("p", map, None))).unwrap();
        assert!(cleared.is_empty() && cleared.get("p", "a").is_none());
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["flags"], serde_json::json!([{ "packId": "p", "mapId": "b", "flag": "later" }]));
        // A file that cannot be used is reported and left as it is.
        for bytes in [&br#"{"schemaVersion":99,"flags":[]}"#[..], br#"{"flags":[]}"#, b"{"] {
            std::fs::write(&path, bytes).unwrap();
            assert!(MapFlags::load(&dir).is_err());
            assert!(MapFlags::update(&dir, |f| f.set("p", "a", Some(Flag::Done))).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
