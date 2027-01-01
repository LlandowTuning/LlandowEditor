//! Axis descriptions learned from maps that are already described.
//!
//! The key is the axis as it is stored: its storage, sign, encoding and the
//! exact run of stored breakpoints. The same run can mean different quantities
//! in different maps, so two descriptions of one run are both kept and neither
//! is ever applied: the user takes one out of the list first.

use serde::{Deserialize, Serialize};

use super::rules::{axis_words, noted};
use super::*;
use crate::limits::MAX_NAME_BYTES;

/// The axis as the file has it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AxisKey {
    pub storage: DataMode,
    pub signed: bool,
    #[serde(default)]
    pub encoding: AxisEncoding,
    /// The stored breakpoints, in the axis's own order; their count is its size.
    pub words: Vec<u32>,
}

/// What a described axis says about its breakpoints.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AxisDescription {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    pub factor: f64,
    pub offset: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u8>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LearnedAxis {
    pub key: AxisKey,
    pub description: AxisDescription,
}

/// What one pass of learning found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Learned {
    /// Descriptions that were not stored before.
    pub added: usize,
    /// Described axes whose description was stored already.
    pub known: usize,
    /// Runs of breakpoints among those seen that now have two or more
    /// descriptions, and so are never applied.
    pub conflicts: usize,
}

/// What the learned axes say about one axis of a map.
#[derive(Clone, Debug, PartialEq)]
pub enum AxisVerdict {
    /// Not read from memory, described already, or nothing learned for it.
    Nothing,
    /// Two or more descriptions were learned for these breakpoints.
    Conflict(Vec<AxisDescription>),
    Refused(String),
    Described(AxisDescription),
}

impl LearnedAxis {
    pub fn validate(&self) -> Result<(), String> {
        let (k, d) = (&self.key, &self.description);
        if k.words.len() < 2 || k.words.len() > MAX_CELLS {
            return Err(format!("an axis has from 2 to {MAX_CELLS} breakpoints"));
        }
        if d.name.len() > MAX_NAME_BYTES || d.unit.len() > MAX_NAME_BYTES {
            return Err(format!("a name or unit is longer than {MAX_NAME_BYTES} bytes"));
        }
        if !d.factor.is_finite() || d.factor == 0.0 || !d.offset.is_finite() {
            return Err("the factor must be a number other than 0, and the offset a number".into());
        }
        d.formula.as_ref().map_or(Ok(()), Formula::check)
    }
}

/// The key of an axis read from memory. A run of one number, such as erased
/// bytes, says nothing about what the axis is, so it has none.
pub fn axis_key(map: &MapDef, dir: AxisDir, image: &Image) -> Option<AxisKey> {
    let axis = map.axis(dir);
    let AxisSource::Memory { storage, signed, .. } = &axis.source else { return None };
    let words = axis_words(map, dir, image)?;
    let flat = words.windows(2).all(|w| w[0] == w[1]);
    (!flat).then(|| AxisKey { storage: *storage, signed: *signed && !storage.is_float(), encoding: axis.encoding, words })
}

/// The description of an axis read from memory; `None` if it has none: factor
/// 1, offset 0, no formula and an empty name and unit.
pub fn description(axis: &Axis) -> Option<AxisDescription> {
    let AxisSource::Memory { factor, offset, formula, .. } = &axis.source else { return None };
    let d = AxisDescription {
        name: axis.name.trim().to_string(),
        unit: axis.unit.trim().to_string(),
        factor: *factor,
        offset: *offset,
        formula: formula.clone(),
        precision: axis.precision,
    };
    let undescribed = d.factor == 1.0 && d.offset == 0.0 && d.formula.is_none() && d.name.is_empty() && d.unit.is_empty();
    (!undescribed).then_some(d)
}

/// Add what the confirmed maps of `element` say about their axes to `axes`.
/// `image` is that element's bytes.
pub fn learn<'a>(maps: impl IntoIterator<Item = &'a MapDef>, element: &str, image: &Image, axes: &mut Vec<LearnedAxis>) -> Learned {
    let mut out = Learned::default();
    let mut seen: Vec<AxisKey> = Vec::new();
    for map in maps.into_iter().filter(|m| !m.potential && m.element_id == element) {
        for dir in [AxisDir::X, AxisDir::Y] {
            let Some((key, description)) = axis_key(map, dir, image).zip(description(map.axis(dir))) else { continue };
            let found = LearnedAxis { key, description };
            if found.validate().is_err() {
                continue;
            }
            if !seen.contains(&found.key) {
                seen.push(found.key.clone());
            }
            if axes.contains(&found) {
                out.known += 1;
            } else {
                out.added += 1;
                axes.push(found);
            }
        }
    }
    out.conflicts = seen.iter().filter(|key| axes.iter().filter(|a| a.key == **key).nth(1).is_some()).count();
    out
}

/// What `axes` say about the `dir` axis of `map`. Only an axis read from memory
/// that has no description yet is ever given one.
pub fn suggest(axes: &[LearnedAxis], map: &MapDef, dir: AxisDir, image: &Image) -> AxisVerdict {
    if description(map.axis(dir)).is_some() {
        return AxisVerdict::Nothing;
    }
    let Some(key) = axis_key(map, dir, image) else { return AxisVerdict::Nothing };
    let mut found: Vec<&AxisDescription> = axes.iter().filter(|a| a.key == key).map(|a| &a.description).collect();
    found.dedup();
    let one = match found[..] {
        [] => return AxisVerdict::Nothing,
        [one] => one,
        _ => return AxisVerdict::Conflict(found.into_iter().cloned().collect()),
    };
    if map.read_only {
        return AxisVerdict::Refused("Read-only definition".into());
    }
    match described(map, dir, one).validate(image.len()) {
        Ok(()) => AxisVerdict::Described(one.clone()),
        Err(e) => AxisVerdict::Refused(e),
    }
}

/// `map` with its `dir` axis described. The comment records where the
/// description came from, and a potential map stays potential.
pub fn described(map: &MapDef, dir: AxisDir, description: &AxisDescription) -> MapDef {
    let mut m = map.clone();
    let axis = m.axis_mut(dir);
    axis.name.clone_from(&description.name);
    axis.unit.clone_from(&description.unit);
    axis.precision = description.precision;
    if let AxisSource::Memory { factor, offset, formula, .. } = &mut axis.source {
        (*factor, *offset) = (description.factor, description.offset);
        formula.clone_from(&description.formula);
    }
    m.sync_linear_fit();
    m.comment = noted(&m.comment, &format!("{} axis described from learned axes.", dir.label()));
    m
}

#[cfg(test)]
mod tests;
