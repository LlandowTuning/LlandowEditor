//! Project fields of the user's own, such as "Paid" or "Dyno date".
//!
//! What the fields are called and what kind of value each holds is a per-user
//! list ([`OwnFields`], one small file in the settings folder). The values are
//! in each project's `properties`, under [`PREFIX`] and the field's name. No
//! key of the editor starts that way, so a field can never take the place of
//! one of them, whatever it is called. A project that goes to another computer
//! still shows what was filled in, under the name it was given.
//!
//! The file fails closed: one that cannot be read as what it should be, or
//! that a newer build wrote, is reported and never written over.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::Column;
use crate::limits::MAX_SMALL_FILE_BYTES;
use crate::project::fsio;
use crate::userfile::{Stamp, stamp};

/// What every key of an own field starts with in `properties`.
pub const PREFIX: &str = "own.";

/// The format number of the per-user list of fields.
pub const FIELDS_VERSION: u32 = 1;

/// How many fields a user can define.
pub const MAX_FIELDS: usize = 64;

/// The longest name a field can be given, in characters.
pub const MAX_NAME_CHARS: usize = 40;

/// The longest name read from a project, which another program may have written.
const MAX_READ_NAME_CHARS: usize = 120;

/// How many different keys are remembered while the editor runs. Each is a few
/// bytes that are never given back, so a library of made-up keys cannot grow
/// the memory without end.
const MAX_KEYS: usize = 4096;

static KEYS: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// The key of an own field in a project's `properties`, as a small value that
/// can be copied: a column of the project list is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OwnKey(&'static str);

impl OwnKey {
    /// The key of the field called `name`; `None` when it cannot be a name.
    pub fn of_name(name: &str) -> Option<OwnKey> {
        let name = tidy_name(name);
        readable_name(&name).then(|| remember(&format!("{PREFIX}{name}"))).flatten()
    }

    /// The key `property` when it is the key of an own field.
    pub fn of_property(property: &str) -> Option<OwnKey> {
        let name = property.strip_prefix(PREFIX)?;
        (readable_name(name) && tidy_name(name) == name).then(|| remember(property)).flatten()
    }

    /// The whole key, as it is in `properties`.
    pub fn property(self) -> &'static str {
        self.0
    }

    /// The field's name, as the user typed it.
    pub fn name(self) -> &'static str {
        &self.0[PREFIX.len()..]
    }
}

impl Serialize for OwnKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for OwnKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        OwnKey::of_name(&name).ok_or_else(|| serde::de::Error::custom("not the name of a field"))
    }
}

fn remember(property: &str) -> Option<OwnKey> {
    // Nothing can be left half done in there, so a poisoned lock is still good.
    let mut keys = KEYS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = keys.get(property) {
        return Some(OwnKey(known));
    }
    if keys.len() >= MAX_KEYS {
        return None;
    }
    let kept: &'static str = Box::leak(property.to_owned().into_boxed_str());
    keys.insert(kept);
    Some(OwnKey(kept))
}

/// `name` without spaces around it and with one space between its words.
fn tidy_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn readable_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_READ_NAME_CHARS && !name.chars().any(char::is_control)
}

/// The own fields `properties` holds, by name.
pub fn keys_in<'a>(properties: impl IntoIterator<Item = &'a String>) -> Vec<OwnKey> {
    let mut keys: Vec<OwnKey> = properties.into_iter().filter_map(|k| OwnKey::of_property(k)).collect();
    keys.sort_by_key(|k| k.name().to_lowercase());
    keys
}

/// What a field holds. A kind this build does not know reads as text.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Number,
    Date,
    YesNo,
    #[default]
    #[serde(other)]
    Text,
}

/// The two values of a yes/no field, as stored and as shown.
pub const YES: &str = "Yes";
pub const NO: &str = "No";

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Text, Kind::Number, Kind::Date, Kind::YesNo];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Number => "Number",
            Kind::Date => "Date",
            Kind::YesNo => "Yes / no",
        }
    }

    /// `typed` as it is stored for a field of this kind, or what is wrong with
    /// it. Nothing typed is always right: the field is then not stored.
    pub fn check(self, typed: &str) -> Result<String, String> {
        let text = typed.trim();
        if text.is_empty() {
            return Ok(String::new());
        }
        match self {
            Kind::Text => Ok(text.to_string()),
            Kind::Number => {
                // A decimal comma is taken as a point, so the list can sort the values as numbers.
                let point = if text.contains('.') { text.to_string() } else { text.replacen(',', ".", 1) };
                let plain = point.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'));
                if plain && point.parse::<f64>().is_ok_and(f64::is_finite) {
                    Ok(point)
                } else {
                    Err("enter a number, such as 12 or 3.5".into())
                }
            }
            Kind::Date => iso_date(text).ok_or_else(|| "enter a date as year-month-day, such as 2026-03-09".into()),
            Kind::YesNo => match text.to_lowercase().as_str() {
                "yes" | "y" | "true" | "1" => Ok(YES.into()),
                "no" | "n" | "false" | "0" => Ok(NO.into()),
                _ => Err("choose Yes or No".into()),
            },
        }
    }
}

/// `text` as `YYYY-MM-DD` when it is a day of the calendar written that way
/// (one-digit months and days are filled out).
fn iso_date(text: &str) -> Option<String> {
    let mut parts = text.split('-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || y.len() != 4 || m.is_empty() || m.len() > 2 || d.is_empty() || d.len() > 2 {
        return None;
    }
    let number = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
    let (year, month, day) = (number(y)?, number(m)?, number(d)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (year >= 1 && (1..=days).contains(&day)).then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// One field the user defined.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OwnField {
    /// As the user typed it. It is also the end of the key in `properties`,
    /// so it does not change once projects hold values under it.
    pub name: String,
    #[serde(default)]
    pub kind: Kind,
}

impl OwnField {
    /// Its key in a project's `properties`.
    pub fn key(&self) -> Option<OwnKey> {
        OwnKey::of_name(&self.name)
    }
}

/// The fields the user defined, in the order the forms show them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnFields {
    pub fields: Vec<OwnField>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    schema_version: u32,
    #[serde(default)]
    fields: Vec<OwnField>,
}

impl OwnFields {
    pub fn from_bytes(bytes: &[u8]) -> Result<OwnFields, String> {
        match stamp(bytes) {
            Stamp::Version(v) if v > FIELDS_VERSION => {
                return Err(format!("It was written by a newer version of LlandowEditor (format {v})."));
            }
            Stamp::Version(_) => {}
            Stamp::Unversioned | Stamp::Unreadable => return Err("It is not a list of project fields.".into()),
        }
        let stored: Stored = serde_json::from_slice(bytes).map_err(|e| format!("It is damaged: {e}."))?;
        let mut fields = OwnFields::default();
        for field in stored.fields {
            fields.add(&field.name, field.kind).map_err(|e| format!("The field “{}” is not valid: {e}", field.name))?;
        }
        Ok(fields)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let stored = Stored { schema_version: FIELDS_VERSION, fields: self.fields.clone() };
        serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())
    }

    /// The file at `path`; no fields if there is none yet.
    pub fn read(path: &Path) -> Result<OwnFields, String> {
        let failed = |why: String| format!("Cannot use {}. {why} It has been left as it is.", path.display());
        match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
            Ok(bytes) => OwnFields::from_bytes(&bytes).map_err(failed),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(OwnFields::default()),
            Err(e) => Err(failed(format!("{e}."))),
        }
    }

    /// Change the file at `path` as it is now (another window may have saved
    /// since it was last read). Nothing is written if it cannot be read or
    /// `change` refuses.
    pub fn update(path: &Path, change: impl FnOnce(&mut OwnFields) -> Result<(), String>) -> Result<OwnFields, String> {
        let mut fields = OwnFields::read(path)?;
        change(&mut fields)?;
        let bytes = fields.to_bytes()?;
        let save = || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            fsio::atomic_write(path, &bytes)
        };
        save().map_err(|e| format!("Could not save {}. {e}", path.display()))?;
        Ok(fields)
    }

    fn at(&self, name: &str) -> Option<usize> {
        let name = tidy_name(name).to_lowercase();
        self.fields.iter().position(|f| f.name.to_lowercase() == name)
    }

    /// The field with this key, when the user defined one.
    pub fn field(&self, key: OwnKey) -> Option<&OwnField> {
        self.at(key.name()).map(|i| &self.fields[i])
    }

    /// The keys of the fields, in their order.
    pub fn keys(&self) -> Vec<OwnKey> {
        self.fields.iter().filter_map(OwnField::key).collect()
    }

    /// Define a field. Two fields never share a name, whatever the case, and
    /// none is called as a column the project list already has.
    pub fn add(&mut self, name: &str, kind: Kind) -> Result<(), String> {
        let name = tidy_name(name);
        if name.is_empty() {
            return Err("Give the field a name.".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("A field name can be {MAX_NAME_CHARS} characters at most."));
        }
        if name.chars().any(char::is_control) {
            return Err("A field name cannot hold control characters.".into());
        }
        let lower = name.to_lowercase();
        if self.at(&name).is_some() || Column::ALL.iter().any(|c| c.label().to_lowercase() == lower) || lower == "problem" {
            return Err(format!("There is already a field named “{name}”. Choose another name."));
        }
        if self.fields.len() >= MAX_FIELDS {
            return Err(format!("No more than {MAX_FIELDS} fields can be defined."));
        }
        if OwnKey::of_name(&name).is_none() {
            return Err("Too many different fields are in use. Restart the editor and try again.".into());
        }
        self.fields.push(OwnField { name, kind });
        Ok(())
    }

    /// Take a field off the list. Projects keep what was filled in under it.
    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        let at = self.at(name).ok_or(format!("The field “{name}” is no longer there."))?;
        self.fields.remove(at);
        Ok(())
    }

    pub fn set_kind(&mut self, name: &str, kind: Kind) -> Result<(), String> {
        let at = self.at(name).ok_or(format!("The field “{name}” is no longer there."))?;
        self.fields[at].kind = kind;
        Ok(())
    }

    /// Move a field one place up or down the forms.
    pub fn move_by(&mut self, name: &str, up: bool) -> Result<(), String> {
        let at = self.at(name).ok_or(format!("The field “{name}” is no longer there."))?;
        let to = if up { at.checked_sub(1) } else { (at + 1 < self.fields.len()).then_some(at + 1) };
        if let Some(to) = to {
            self.fields.swap(at, to);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::keys;

    #[test]
    fn an_own_field_never_has_the_key_of_an_editor_field() {
        // Named as the editor's own keys, and as the keys imports and conversions write.
        let names: Vec<String> = keys::all()
            .map(|(key, _)| key.to_string())
            .chain(
                ["importSource", "importedBy", "importSha256", "sourcePropertiesMapped", "twoChipLayout", "source.make"].map(String::from),
            )
            .collect();
        for name in &names {
            let key = OwnKey::of_name(name).unwrap();
            assert_eq!(key.property(), format!("own.{name}"));
            assert_eq!(key.name(), name);
            assert!(!names.iter().any(|editor| editor == key.property()));
            assert_eq!(OwnKey::of_property(key.property()), Some(key));
            // An editor key is never read as an own field.
            assert_eq!(OwnKey::of_property(name), None, "{name}");
        }
        assert_eq!(OwnKey::of_property("own."), None);
        assert_eq!(OwnKey::of_name(" \t"), None);
        let held = ["make", "own.Paid", "own.Dyno date", "source.own.x"].map(String::from);
        assert_eq!(keys_in(&held).iter().map(|k| k.name()).collect::<Vec<_>>(), ["Dyno date", "Paid"]);
    }

    #[test]
    fn values_are_checked_by_kind() {
        for (kind, typed, stored) in [
            (Kind::Text, "  as typed ", Ok("as typed")),
            (Kind::Number, "3,5", Ok("3.5")),
            (Kind::Number, "-12", Ok("-12")),
            (Kind::Number, "1e3", Err(())),
            (Kind::Number, "12 Nm", Err(())),
            (Kind::Date, "2026-3-9", Ok("2026-03-09")),
            (Kind::Date, "2024-02-29", Ok("2024-02-29")),
            (Kind::Date, "2026-02-29", Err(())),
            (Kind::Date, "09.03.2026", Err(())),
            (Kind::YesNo, "yes", Ok("Yes")),
            (Kind::YesNo, "N", Ok("No")),
            (Kind::YesNo, "maybe", Err(())),
        ] {
            assert_eq!(kind.check(typed).map_err(|_| ()), stored.map(String::from), "{kind:?} {typed}");
        }
        for kind in Kind::ALL {
            assert_eq!(kind.check("  "), Ok(String::new()), "nothing typed is not stored");
        }
    }

    #[test]
    fn the_file_round_trips_and_a_damaged_or_newer_one_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("le-own-fields-{}", crate::maps::new_id()));
        let path = dir.join("sub").join("project-fields.json");
        assert_eq!(OwnFields::read(&path).unwrap(), OwnFields::default());
        let saved = OwnFields::update(&path, |f| {
            f.add("Paid", Kind::YesNo)?;
            f.add("Dyno date", Kind::Date)
        })
        .unwrap();
        assert_eq!(OwnFields::read(&path).unwrap(), saved);
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"schemaVersion\": 1"));
        // A kind of a later build reads as text; a key of a later build is passed over.
        std::fs::write(&path, r#"{"schemaVersion":1,"fields":[{"name":"Colour","kind":"choice","choices":["Red"]}],"more":1}"#).unwrap();
        assert_eq!(OwnFields::read(&path).unwrap().fields, [OwnField { name: "Colour".into(), kind: Kind::Text }]);
        for (bytes, why) in [
            ("{\"schemaVersion\":1,\"fields\":[{", "not a list of project fields"),
            ("{\"fields\":[]}", "not a list of project fields"),
            ("{\"schemaVersion\":1,\"fields\":7}", "damaged"),
            ("{\"schemaVersion\":1,\"fields\":[{\"name\":\"A\"},{\"name\":\"a\"}]}", "is not valid"),
            ("{\"schemaVersion\":2,\"fields\":[]}", "newer version"),
        ] {
            std::fs::write(&path, bytes).unwrap();
            let e = OwnFields::read(&path).unwrap_err();
            assert!(e.contains(why) && e.contains("left as it is"), "{bytes}: {e}");
            assert!(OwnFields::update(&path, |f| f.add("B", Kind::Text)).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
