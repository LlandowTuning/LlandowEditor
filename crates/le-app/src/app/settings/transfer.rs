//! Settings carried to another PC: "Export settings…" and "Import settings…"
//! in Preferences. An export is one marked JSON file with the preferences and
//! the shortcuts. An import is read and checked whole before anything changes,
//! and the settings as they were go to a backup file first.
//!
//! What travels is decided the other way round from a list of fields to take:
//! every setting is exported unless [`STAYS`] names it. A setting added later
//! is therefore exported and imported with no change here. One that belongs
//! to this PC (a folder, a recent file, an account, update state, a place on
//! the screen) must be added to [`STAYS`]. As a second line, a value that
//! holds a full path is never written and never taken, whatever its name.
//!
//! A file is not trusted on the way in. Its size is bounded, a newer format is
//! refused, a value of the wrong kind or out of range refuses the whole file,
//! and what [`STAYS`] names is skipped even when a file holds it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use le_core::project::fsio;
use serde_json::{Map, Value};

use super::Settings;
use crate::keymap::{ACTIONS, Keymap, Skipped};

/// What marks an exported file, and the newest version this build reads.
pub const FORMAT: &str = "llandoweditor-settings";
pub const VERSION: u32 = 1;
/// Far above any real export, which is a few kilobytes.
pub const MAX_BYTES: u64 = 1 << 20;

/// The settings that stay on this PC, by their name in the settings file.
const STAYS: &[&str] = &[
    // Folders and files on this PC, and where the last session stood.
    "projectsRoot",
    "definitionsFolder",
    // The backup folder, its identity and how its last runs went belong to this PC and its backup disk.
    "backup",
    "lastProject",
    "lastVersion",
    "lastElement",
    "lastCursor",
    "recent",
    // Update state: the version last started here.
    "lastSeenVersion",
    // Leave to send reports is given on each PC, never by a file.
    "sendCrashReportsWithFingerprint",
    "shareUsage",
    // Where windows stand on this PC's screens, and what its hardware needs.
    "window",
    "mapWindowPos",
    "lowPerformance",
    // The proxy is how this PC's network reaches the internet.
    "proxy",
    // The filters in use now and the tags on this PC's projects are work in
    // hand: a filter left on would hide projects or maps on the other PC, and
    // importing the tags would replace the ones made there.
    "listFilters",
    "mapFilter",
    "mapPreferences",
];

/// The shortcuts, which have their own part of the file.
const KEYS: &str = "keys";

/// Whether a setting is written to an export and taken from one.
fn travels(name: &str, value: &Value) -> bool {
    name != KEYS && !STAYS.contains(&name) && !holds_path(value)
}

/// A text anywhere in `value` is a full path, as a folder or file on one PC is.
fn holds_path(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let b = text.as_bytes();
            let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
            drive || text.starts_with("\\\\") || text.starts_with('/')
        }
        Value::Array(items) => items.iter().any(holds_path),
        Value::Object(map) => map.values().any(holds_path),
        _ => false,
    }
}

/// Counted as colours when an import is reviewed: the theme, and any setting named for colours.
fn is_colour(name: &str) -> bool {
    name == "theme" || name.to_ascii_lowercase().contains("colour")
}

/// The settings as the fields of their file.
fn fields(settings: &Settings) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err("The settings in use could not be written out.".into()),
    }
}

/// The fields of `b` that `a` does not hold with the same value.
fn differing(a: &Map<String, Value>, b: &Map<String, Value>) -> Vec<String> {
    b.iter().filter(|(name, value)| a.get(*name) != Some(*value)).map(|(name, _)| name.clone()).collect()
}

/// The export file for `settings`.
pub fn export(settings: &Settings) -> Result<Vec<u8>, String> {
    let preferences: Map<String, Value> = fields(settings)?.into_iter().filter(|(name, value)| travels(name, value)).collect();
    let file = serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "editor": env!("CARGO_PKG_VERSION"),
        "preferences": preferences,
        // The keys in use that differ from the defaults, as the settings file keeps them.
        "shortcuts": settings.keymap().overrides(),
    });
    serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())
}

pub fn export_to(path: &Path, settings: &Settings) -> Result<(), String> {
    fsio::atomic_write(path, &export(settings)?).map_err(|e| e.to_string())
}

/// An export file that has been read and checked, before it is applied.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    preferences: Map<String, Value>,
    /// `None` when the file has no shortcuts part: the keys in use then stay.
    shortcuts: Option<BTreeMap<String, Vec<String>>>,
}

/// What applying a file to the settings in use would change, for the user to confirm.
#[derive(Clone, Debug, PartialEq)]
pub struct Changes {
    /// The settings after the import.
    settings: Settings,
    /// Preferences whose value changes, colours and shortcuts apart.
    pub preferences: usize,
    /// The theme or a colour changes.
    pub colours: bool,
    /// Commands whose keys change.
    pub shortcuts: usize,
    /// Entries of the file's preferences that this build does not take from a
    /// file: ones it does not know, and ones that stay on each PC.
    pub not_taken: usize,
    /// What the shortcuts part held that could not be used as it stood.
    pub skipped: Skipped,
}

impl Changes {
    pub fn any(&self) -> bool {
        self.preferences > 0 || self.colours || self.shortcuts > 0
    }
}

impl File {
    pub fn read(path: &Path) -> Result<Self, String> {
        let bytes = fsio::read_bounded(path, MAX_BYTES).map_err(|e| format!("That file cannot be read as a settings file ({e})."))?;
        Self::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        const NOT_ONE: &str = "That file is not a settings file exported from LlandowEditor, or it is damaged.";
        const DAMAGED: &str = "That settings file is damaged.";
        if bytes.len() as u64 > MAX_BYTES {
            return Err("That file is too large to be a settings file.".into());
        }
        let Ok(Value::Object(mut file)) = serde_json::from_slice::<Value>(bytes) else { return Err(NOT_ONE.into()) };
        if file.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err(NOT_ONE.into());
        }
        match file.get("version").and_then(Value::as_u64) {
            Some(v) if v > u64::from(VERSION) => {
                return Err("That settings file was written by a newer version of LlandowEditor. Update the editor to import it.".into());
            }
            Some(1..) => {}
            _ => return Err(NOT_ONE.into()),
        }
        let preferences = match file.remove("preferences") {
            None => Map::new(),
            Some(Value::Object(map)) => map,
            Some(_) => return Err(DAMAGED.into()),
        };
        let shortcuts = match file.remove("shortcuts") {
            None => None,
            Some(part) => Some(serde_json::from_value(part).map_err(|_| DAMAGED)?),
        };
        Ok(File { preferences, shortcuts })
    }

    /// What applying the file to `now` would change. An error means the file
    /// cannot be applied at all.
    pub fn review(&self, now: &Settings) -> Result<Changes, String> {
        let before = fields(now)?;
        let mut merged = before.clone();
        let mut not_taken = 0;
        for (name, value) in &self.preferences {
            if merged.contains_key(name) && travels(name, value) {
                merged.insert(name.clone(), value.clone());
            } else {
                not_taken += 1;
            }
        }
        let mut settings: Settings = serde_json::from_value(Value::Object(merged))
            .map_err(|e| format!("That settings file has a preference this version cannot read ({e})."))?;
        // The settings file itself brings such values back to a default when
        // it is loaded. Here nobody asked for the default, so the file is refused.
        let mut tidied = settings.clone();
        tidied.tidy();
        let odd: Vec<String> =
            differing(&fields(&settings)?, &fields(&tidied)?).into_iter().filter(|name| self.preferences.contains_key(name)).collect();
        if !odd.is_empty() {
            return Err(format!("That settings file has a value that is out of range ({}).", odd.join(", ")));
        }
        // What a settings file does not hold is carried over as it is.
        settings.unreadable_now = now.unreadable_now;
        settings.map_preferences = now.map_preferences.clone();
        let mut skipped = Skipped::default();
        if let Some(file) = &self.shortcuts {
            let (keys, found) = Keymap::from_file(file);
            settings.keys = keys.overrides();
            skipped = found;
        }
        let changed = differing(&before, &fields(&settings)?);
        let (old, new) = (now.keymap(), settings.keymap());
        Ok(Changes {
            preferences: changed.iter().filter(|name| *name != KEYS && !is_colour(name)).count(),
            colours: changed.iter().any(|name| is_colour(name)),
            shortcuts: ACTIONS.iter().filter(|a| old.bindings(**a) != new.bindings(**a)).count(),
            not_taken,
            skipped,
            settings,
        })
    }

    /// Apply the file to `settings`. The settings as they are go to a backup
    /// file in `folder` first, the folder of the settings file; when that
    /// cannot be written, nothing changes. Returns the backup's path.
    pub fn apply(&self, settings: &mut Settings, folder: Option<&Path>) -> Result<Option<PathBuf>, String> {
        // Reviewed again: the settings can have moved on since the user was shown the changes.
        let changes = self.review(settings)?;
        let backup = folder
            .map(|folder| back_up(settings, folder))
            .transpose()
            .map_err(|e| format!("The settings as they are could not be backed up first ({e})."))?;
        *settings = changes.settings;
        Ok(backup)
    }
}

/// Keep `settings` as a settings file beside the one in use. It is named by
/// its contents, so the same settings are kept once and no earlier backup is
/// replaced. To go back, close the editor and put the file in the place of
/// `settings.json`.
fn back_up(settings: &Settings, folder: &Path) -> std::io::Result<PathBuf> {
    let bytes = settings.file_bytes()?;
    let file = folder.join(format!("settings.json.before-import-{}.bak", &fsio::sha256_hex(&bytes)[..12]));
    if !file.exists() {
        std::fs::create_dir_all(folder)?;
        fsio::atomic_write(&file, &bytes)?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Action;
    use eframe::egui::{Color32, Key, Modifiers};
    use le_core::index::{Column, ColumnFilter};
    use serde_json::json;

    /// Settings with every kind of thing changed: what travels, and what stays on this PC.
    fn mine() -> Settings {
        let mut s = Settings {
            theme: crate::theme::ThemeKind::Dark,
            font_size: 16.0,
            zoom: 1.5,
            new_width: 2,
            new_hilo: false,
            step: 5,
            big_step: 50,
            restore_last: true,
            columns: vec![(Column::Name, true), (Column::Make, false)],
            sort: Some(Column::Make),
            descending: true,
            // This PC's own.
            projects_root: Some("C:/Tuning/Projects".into()),
            last_version: Some("version-secret".into()),
            last_seen_version: Some("9.8.7".into()),
            send_crash_reports: true,
            share_usage: true,
            window: Some(crate::app::settings::WindowPlace { pos: Some([4321.0, 12.0]), ..Default::default() }),
            map_window_pos: Some([5432.0, 32.0]),
            low_performance: crate::app::settings::LowPerformance::On,
            ..Default::default()
        };
        s.hex_shading.shade_values = true;
        s.compare.side_by_side = true;
        s.colours.0.insert("hit".into(), Color32::from_rgb(1, 2, 3));
        s.keys.insert("find".into(), vec!["Ctrl+H".into()]);
        s.opened(Path::new("C:/Tuning/Projects/Customer Golf.ltproj"));
        s.last_element = Some("element-secret".into());
        s.last_cursor = 0x51234;
        let mut filter = ColumnFilter::new(Column::Make);
        filter.values.insert("Audi-secret".into());
        s.list_filters = vec![filter];
        s.map_filter.a = "76543".into();
        s
    }

    fn file(value: Value) -> File {
        File::parse(value.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn an_export_then_an_import_brings_the_preferences_and_shortcuts_and_backs_up_first() {
        let mine = mine();
        let exported = File::parse(&export(&mine).unwrap()).unwrap();
        // The other PC has folders and a session of its own, which stay.
        let mut other = Settings { projects_root: Some("D:/Other".into()), recent: vec!["D:/Other/a.ltproj".into()], ..Default::default() };
        let before = other.clone();
        let changes = exported.review(&other).unwrap();
        assert_eq!((changes.preferences, changes.shortcuts, changes.colours, changes.not_taken), (12, 1, true, 0));
        assert_eq!(other, before, "a review changes nothing");

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("config");
        let backup = exported.apply(&mut other, Some(&folder)).unwrap().expect("a backup");
        assert_eq!(backup.parent(), Some(folder.as_path()));
        assert_eq!(Settings::from_bytes(&std::fs::read(&backup).unwrap()), before, "the backup is a settings file as it was");
        // Everything that travels is now as on the first PC, whatever fields there are.
        assert_eq!(export(&other).unwrap(), export(&mine).unwrap());
        assert_eq!(other.keymap().key_action(Key::H, None, Modifiers::CTRL), Some(Action::Find));
        assert!(!exported.review(&other).unwrap().any(), "nothing is left to change");
        // What belongs to a PC is still this PC's.
        let kept = Settings { projects_root: before.projects_root.clone(), recent: before.recent.clone(), ..Settings::default() };
        for name in STAYS {
            assert_eq!(fields(&other).unwrap()[*name], fields(&kept).unwrap()[*name], "{name}");
        }
        // The same settings are backed up once.
        exported.apply(&mut other, Some(&folder)).unwrap();
        exported.apply(&mut other, Some(&folder)).unwrap();
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    }

    #[test]
    fn an_export_holds_nothing_of_this_pc_and_a_file_cannot_set_it() {
        let text = String::from_utf8(export(&mine()).unwrap()).unwrap();
        for own in ["Tuning", "Customer", "ltproj", "version-secret", "element-secret", "9.8.7", "Audi-secret", "76543", "4321", "5432"] {
            assert!(!text.contains(own), "{own} in {text}");
        }
        let exported: Value = serde_json::from_str(&text).unwrap();
        let written = exported["preferences"].as_object().unwrap();
        let all = fields(&Settings::default()).unwrap();
        for name in STAYS {
            assert!(!written.contains_key(*name), "{name}");
            assert!(all.contains_key(*name), "{name} is not a setting any more: was it renamed?");
        }
        // A setting added later is exported unless it is named in STAYS. Its name must not
        // suggest that it belongs to this PC or to an account.
        for name in written.keys().map(|n| n.to_lowercase()) {
            for word in ["account", "token", "password", "signin", "login", "recent", "folder", "path", "root", "update"] {
                assert!(!name.contains(word), "{name}: add it to STAYS if it must not leave this PC");
            }
        }
        // A full path does not travel under any name.
        assert!(!travels("anythingNew", &json!({"folders": ["D:\\Maps"]})));
        assert!(!travels("anythingNew", &json!("\\\\server\\share")) && !travels("anythingNew", &json!("/home/me")));
        assert!(travels("anythingNew", &json!("{project} - {version}.bin")));

        // A file made by hand does not set what stays, and what it holds besides is counted.
        let forged = file(json!({"format": FORMAT, "version": 1, "preferences": {
            "projectsRoot": "C:/Elsewhere", "recent": ["C:/Elsewhere/x"], "shareUsage": true,
            "sendCrashReportsWithFingerprint": true, "noSuchSetting": 1, "restoreLast": true,
        }}));
        let mut s = Settings::default();
        let changes = forged.review(&s).unwrap();
        assert_eq!((changes.preferences, changes.not_taken), (1, 5));
        assert_eq!(forged.apply(&mut s, None).unwrap(), None);
        assert_eq!(s, Settings { restore_last: true, ..Default::default() });
    }

    #[test]
    fn a_damaged_newer_or_oversized_file_changes_nothing() {
        let good = String::from_utf8(export(&mine()).unwrap()).unwrap();
        let refused: [(Vec<u8>, &str); 8] = [
            (b"not json".to_vec(), "not a settings file"),
            (good.as_bytes()[..good.len() / 2].to_vec(), "not a settings file"),
            (b"[1]".to_vec(), "not a settings file"),
            (good.replace(FORMAT, "something-else").into_bytes(), "not a settings file"),
            (
                json!({"format": FORMAT, "version": VERSION + 1, "preferences": {"restoreLast": true}}).to_string().into_bytes(),
                "newer version",
            ),
            (json!({"format": FORMAT, "version": 1, "preferences": [true]}).to_string().into_bytes(), "damaged"),
            (json!({"format": FORMAT, "version": 1, "shortcuts": {"find": "Ctrl+H"}}).to_string().into_bytes(), "damaged"),
            (vec![b' '; MAX_BYTES as usize + 1], "too large"),
        ];
        for (bytes, why) in &refused {
            let error = File::parse(bytes).unwrap_err();
            assert!(error.contains(why), "{error}");
        }

        // A value of the wrong kind or out of range refuses the whole file, the good entries too.
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        for (value, why) in [(json!("big"), "cannot read"), (json!(900), "out of range (fontSize)")] {
            let odd = file(json!({"format": FORMAT, "version": 1, "preferences": {"restoreLast": true, "fontSize": value}}));
            assert!(odd.review(&s).unwrap_err().contains(why));
            assert!(odd.apply(&mut s, Some(dir.path())).is_err());
        }
        // So does a backup that cannot be written: a folder cannot be made under a file.
        let blocked = dir.path().join("a-file");
        std::fs::write(&blocked, b"x").unwrap();
        let fine = file(json!({"format": FORMAT, "version": 1, "preferences": {"restoreLast": true}}));
        assert!(fine.apply(&mut s, Some(&blocked.join("under"))).unwrap_err().contains("backed up"));
        assert_eq!(s, Settings::default());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no backup was written for an import that did not happen");
    }
}
