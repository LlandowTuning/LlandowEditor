//! Map names and descriptions in more than one language.
//!
//! A pack says which language its maps are written in (`Pack::language`).
//! Each map keeps its text in that language in `name` and `description`, as
//! always, and its text in other languages in `translations`, keyed by a
//! language code (`de`, `en`, `pt-br`, …). Everything that shows a map reads
//! `name`, so the editor, the hex view, search, exports and comparisons show
//! whatever language the pack is switched to without knowing about languages.
//!
//! Switching a pack to another language ([`Pack::with_language`]) puts each
//! map's text in the old language into `translations` and takes the new one
//! out. A map with no text in the new language keeps the text it has and
//! says which language that is (`MapDef::text_language`), so nothing is lost
//! and switching back finds every text where it was.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::maps::{MapDef, Pack};

/// A map's name and description in one language.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MapText {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl MapText {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.description.trim().is_empty()
    }
}

/// The languages offered in the lists: code, English name, own name. Any
/// other valid code read from a pack is kept and shown by its code.
pub const LANGUAGES: [(&str, &str, &str); 20] = [
    ("en", "English", "English"),
    ("de", "German", "Deutsch"),
    ("fr", "French", "Français"),
    ("it", "Italian", "Italiano"),
    ("es", "Spanish", "Español"),
    ("pt", "Portuguese", "Português"),
    ("nl", "Dutch", "Nederlands"),
    ("sv", "Swedish", "Svenska"),
    ("da", "Danish", "Dansk"),
    ("no", "Norwegian", "Norsk"),
    ("fi", "Finnish", "Suomi"),
    ("pl", "Polish", "Polski"),
    ("cs", "Czech", "Čeština"),
    ("hu", "Hungarian", "Magyar"),
    ("ro", "Romanian", "Română"),
    ("tr", "Turkish", "Türkçe"),
    ("ru", "Russian", "Русский"),
    ("zh", "Chinese", "中文"),
    ("ja", "Japanese", "日本語"),
    ("ko", "Korean", "한국어"),
];

/// A language code as packs store it: a lower-case letter, then lower-case
/// letters, digits or `-`, 2 to 12 characters (`de`, `pt-br`, `zh-hans`).
pub fn valid_code(code: &str) -> bool {
    (2..=12).contains(&code.len())
        && code.starts_with(|c: char| c.is_ascii_lowercase())
        && code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !code.ends_with('-')
}

/// "German (Deutsch)", or the code itself for a language not in [`LANGUAGES`].
pub fn label(code: &str) -> String {
    match LANGUAGES.iter().find(|(c, ..)| *c == code) {
        Some((_, en, own)) if en == own => en.to_string(),
        Some((_, en, own)) => format!("{en} ({own})"),
        None => code.to_string(),
    }
}

impl MapDef {
    /// The language `name` and `description` are in, given the pack's.
    pub fn language_in<'a>(&'a self, pack_language: Option<&'a str>) -> Option<&'a str> {
        self.text_language.as_deref().or(pack_language)
    }

    /// The map's text in `lang`, if it has any.
    pub fn text_in(&self, lang: &str, pack_language: Option<&str>) -> Option<MapText> {
        if self.language_in(pack_language) == Some(lang) {
            Some(MapText { name: self.name.clone(), description: self.description.clone() })
        } else {
            self.translations.get(lang).cloned()
        }
    }

    /// Set the map's text in `lang`: its own name and description when that
    /// is the language they are in, otherwise a translation (an empty one is
    /// taken away). An empty name in its own language is refused.
    pub fn set_text(&mut self, lang: &str, pack_language: Option<&str>, text: MapText) -> Result<(), String> {
        if !valid_code(lang) {
            return Err(format!("\"{lang}\" is not a language code"));
        }
        let text = MapText { name: text.name.trim().to_string(), description: text.description.trim().to_string() };
        if self.language_in(pack_language) == Some(lang) {
            if text.name.is_empty() {
                return Err(format!("{} needs a name in {}", self.name, label(lang)));
            }
            self.name = text.name;
            self.description = text.description;
        } else if text.is_empty() {
            self.translations.remove(lang);
        } else {
            self.translations.insert(lang.to_string(), text);
        }
        Ok(())
    }

    /// Show the map in `to`, its pack moving from `from` to `to`. Returns
    /// whether it had text in `to` (otherwise it keeps its own, marked).
    fn switch_to(&mut self, from: Option<&str>, to: &str) -> bool {
        let current = self.language_in(from).map(str::to_string);
        if current.as_deref() == Some(to) {
            self.text_language = None;
            self.translations.remove(to);
            return true;
        }
        match (self.translations.remove(to), current) {
            (Some(text), Some(current)) => {
                let own = MapText { name: std::mem::take(&mut self.name), description: std::mem::take(&mut self.description) };
                if !own.is_empty() {
                    self.translations.insert(current, own);
                }
                self.name = text.name;
                self.description = text.description;
                self.text_language = None;
                true
            }
            // Text in an unknown language is never overwritten: put the translation back.
            (Some(text), None) => {
                self.translations.insert(to.to_string(), text);
                false
            }
            (None, current) => {
                self.text_language = current;
                false
            }
        }
    }
}

impl Pack {
    /// Every language the pack has text in, sorted, its own first.
    pub fn languages(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for m in &self.maps {
            set.extend(m.text_language.iter().cloned());
            set.extend(m.translations.keys().cloned());
        }
        let mut list: Vec<String> = self.language.iter().cloned().collect();
        list.extend(set.into_iter().filter(|l| Some(l) != self.language.as_ref()));
        list
    }

    /// How many maps have a name in `lang`.
    pub fn coverage(&self, lang: &str) -> usize {
        self.maps.iter().filter(|m| m.text_in(lang, self.language.as_deref()).is_some_and(|t| !t.name.trim().is_empty())).count()
    }

    /// The pack switched to `to`: every map with text in `to` shows it, and
    /// its text in the old language is kept as a translation. Also returns
    /// how many maps had no text in `to` and keep their own. A pack whose
    /// language nobody has set cannot be switched (its text would be filed
    /// under no language).
    pub fn with_language(&self, to: &str) -> Result<(Pack, usize), String> {
        if !valid_code(to) {
            return Err(format!("\"{to}\" is not a language code"));
        }
        let Some(from) = self.language.clone() else {
            return Err(format!("say which language {} is written in first", self.name));
        };
        let mut after = self.clone();
        let mut missing = 0;
        for m in &mut after.maps {
            if !m.switch_to(Some(&from), to) {
                missing += 1;
            }
        }
        after.language = Some(to.to_string());
        Ok((after, missing))
    }

    /// The pack with its language set to `lang` without changing any text:
    /// for saying what the names are already written in. Maps that say their
    /// own language keep it.
    pub fn written_in(&self, lang: Option<&str>) -> Result<Pack, String> {
        if let Some(l) = lang.filter(|l| !valid_code(l)) {
            return Err(format!("\"{l}\" is not a language code"));
        }
        let mut after = self.clone();
        after.language = lang.map(str::to_string);
        for m in &mut after.maps {
            if m.text_language.is_some() && m.text_language == after.language {
                m.text_language = None;
            }
        }
        Ok(after)
    }

    /// Language codes are valid everywhere in the pack.
    pub(crate) fn check_languages(&self) -> Result<(), String> {
        let bad = self
            .language
            .iter()
            .chain(self.maps.iter().flat_map(|m| m.text_language.iter().chain(m.translations.keys())))
            .find(|l| !valid_code(l));
        match bad {
            Some(l) => Err(format!("\"{l}\" is not a language code")),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;
    use crate::maps::Origin;

    fn pack() -> Pack {
        let mut p = Pack::new("Maps", Origin::User);
        p.language = Some("de".into());
        let mut a = MapDef::new("Ladedrucksollwert", "flash", 0, 4, 4, DataMode::U16LoHi);
        a.description = "Sollwert".into();
        a.translations.insert("en".into(), MapText { name: "Boost target".into(), description: "Target".into() });
        let b = MapDef::new("Zündwinkel", "flash", 64, 4, 4, DataMode::U16LoHi);
        p.maps = vec![a, b];
        p
    }

    #[test]
    fn switching_swaps_text_and_back_again() {
        let p = pack();
        let (en, missing) = p.with_language("en").unwrap();
        assert_eq!(missing, 1);
        assert_eq!(en.maps[0].name, "Boost target");
        assert_eq!(en.maps[0].translations["de"].name, "Ladedrucksollwert");
        assert!(!en.maps[0].translations.contains_key("en"));
        assert_eq!(en.maps[1].name, "Zündwinkel");
        assert_eq!(en.maps[1].text_language.as_deref(), Some("de"));
        assert_eq!(en.coverage("en"), 1);
        assert_eq!(en.coverage("de"), 2);
        let (de, missing) = en.with_language("de").unwrap();
        assert_eq!(missing, 0);
        assert_eq!(de, p, "switching back gives the same pack");
    }

    #[test]
    fn an_edit_in_a_kept_language_is_not_lost() {
        let (mut en, _) = pack().with_language("en").unwrap();
        // The user renames the map still shown in German.
        en.maps[1].name = "Zündwinkel (neu)".into();
        let (fr, _) = en.with_language("fr").unwrap();
        let (de, _) = fr.with_language("de").unwrap();
        assert_eq!(de.maps[1].name, "Zündwinkel (neu)");
        assert_eq!(de.maps[0].translations["en"].name, "Boost target");
    }

    #[test]
    fn set_text_writes_the_right_place() {
        let mut p = pack();
        let lang = p.language.clone();
        let m = &mut p.maps[1];
        m.set_text("en", lang.as_deref(), MapText { name: " Ignition angle ".into(), description: String::new() }).unwrap();
        assert_eq!(m.translations["en"].name, "Ignition angle");
        m.set_text("de", lang.as_deref(), MapText { name: "Zündung".into(), description: "x".into() }).unwrap();
        assert_eq!((m.name.as_str(), m.description.as_str()), ("Zündung", "x"));
        assert!(m.set_text("de", lang.as_deref(), MapText::default()).is_err(), "a map keeps a name");
        m.set_text("en", lang.as_deref(), MapText::default()).unwrap();
        assert!(m.translations.is_empty());
    }

    #[test]
    fn an_unset_language_cannot_be_switched_and_codes_are_checked() {
        let mut p = pack();
        p.language = None;
        assert!(p.with_language("en").is_err());
        assert!(valid_code("pt-br") && valid_code("de") && !valid_code("DE") && !valid_code("e") && !valid_code("de-"));
        p.maps[0].translations.insert("EN".into(), MapText::default());
        assert!(p.validate().is_err());
    }

    #[test]
    fn old_packs_read_the_same_and_new_fields_are_left_out_when_empty() {
        let p = Pack::new("Maps", Origin::User);
        let text = serde_json::to_string(&p).unwrap();
        assert!(!text.contains("language") && !text.contains("translations"));
        let m = MapDef::new("A", "flash", 0, 1, 1, DataMode::U8);
        assert!(!serde_json::to_string(&m).unwrap().contains("translations"));
        let (en, _) = pack().with_language("en").unwrap();
        let back: Pack = serde_json::from_str(&serde_json::to_string(&en).unwrap()).unwrap();
        assert_eq!(back, en);
        assert_eq!(en.languages(), vec!["en".to_string(), "de".to_string()]);
    }
}
