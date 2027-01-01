//! Rules that name maps: a map's size, storage, range of stored numbers and
//! axis ends, and the name and scaling to give a definition that has them all.
//!
//! A rule only labels definitions that already exist: nothing here looks for
//! maps in an image. It compares stored numbers, never shown values, so it does
//! not depend on the scaling a definition happens to have. A rule never settles
//! anything by itself: a map that fits two rules is left alone, and a map that
//! was potential stays potential.

use serde::{Deserialize, Serialize};

use super::*;
use crate::limits::MAX_NAME_BYTES;

/// How much wider than the captured range a new rule is, as a share of it.
const MARGIN: f64 = 0.1;

/// The first and last stored breakpoint of an axis, as numbers.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AxisEnds {
    pub first: f64,
    pub last: f64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuleScaling {
    pub factor: f64,
    pub offset: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamingRule {
    /// What the rule is called in the list of rules; unique there.
    pub name: String,
    // What a map must be.
    pub columns: u32,
    pub rows: u32,
    pub storage: DataMode,
    pub signed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bits: Option<BitField>,
    /// Every stored number of the map lies from `low` to `high`.
    pub low: f64,
    pub high: f64,
    /// `None`: the rule does not look at this axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_ends: Option<AxisEnds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_ends: Option<AxisEnds>,
    // What it is then given.
    pub map_name: String,
    /// Empty: the map's unit is left as it is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// `None`: the map's conversion is left as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling: Option<RuleScaling>,
    /// Empty: the map stays in its folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

/// What the rules say about one map.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    NoRule,
    /// More than one rule fits (their names): nothing is changed.
    Ambiguous(Vec<String>),
    /// The one rule that fits changes nothing.
    Unchanged(String),
    /// The one rule that fits cannot be applied, and why.
    Refused(String, String),
    Named {
        rule: String,
        after: Box<MapDef>,
    },
}

/// The stored numbers of an axis read from the image, in the axis's own order
/// (display mirroring does not turn them round). `None` for any other axis, or
/// if a breakpoint cannot be read.
pub(super) fn axis_words(map: &MapDef, dir: AxisDir, image: &Image) -> Option<Vec<u32>> {
    let storage = match &map.axis(dir).source {
        AxisSource::Memory { storage, .. } | AxisSource::EmbeddedInRow { storage, .. } => *storage,
        _ => return None,
    };
    let len = map.axis_len(dir);
    (0..len)
        .map(|i| {
            let shown = if map.axis_mirrored(dir) { len - 1 - i } else { i };
            image.read(map.axis_offset(dir, shown)?, storage)
        })
        .collect()
}

fn axis_ends(map: &MapDef, dir: AxisDir, image: &Image) -> Option<AxisEnds> {
    let (storage, signed) = match &map.axis(dir).source {
        AxisSource::Memory { storage, signed, .. } | AxisSource::EmbeddedInRow { storage, signed, .. } => (*storage, *signed),
        _ => return None,
    };
    let words = axis_words(map, dir, image)?;
    Some(AxisEnds { first: storage.number(*words.first()?, signed), last: storage.number(*words.last()?, signed) })
}

/// The lowest and highest stored number of a map; `None` if any cell cannot be
/// read or is not a number.
fn stored_span(map: &MapDef, image: &Image) -> Option<(f64, f64)> {
    let mut span: Option<(f64, f64)> = None;
    for r in 0..map.rows as usize {
        for c in 0..map.columns as usize {
            let n = map.storage.number(map.raw_at(image, r, c)?, map.signed);
            if !n.is_finite() {
                return None;
            }
            span = Some(span.map_or((n, n), |(lo, hi)| (lo.min(n), hi.max(n))));
        }
    }
    span
}

/// The captured range with a margin of a tenth of it on each side: at least
/// one count for whole numbers, and a tenth of the value for a flat float map.
fn widened(map: &MapDef, low: f64, high: f64) -> (f64, f64) {
    let span = high - low;
    if map.storage.is_float() {
        let by = if span > 0.0 { span } else { low.abs() } * MARGIN;
        return (low - by, high + by);
    }
    let by = (span * MARGIN).ceil().max(1.0);
    let (min, max) = match map.bits {
        Some(b) => b.int_range(map.signed),
        None => map.storage.int_range(map.signed),
    };
    ((low - by).max(min as f64), (high + by).min(max as f64))
}

/// The conversion of `map` as a factor and offset, when it is a straight line
/// that says something (not the plain stored number).
fn line_of(map: &MapDef) -> Option<RuleScaling> {
    if map.formula.is_some() || map.reciprocal {
        return None;
    }
    let line = RuleScaling { factor: map.factor, offset: map.offset + map.pre_offset * map.factor };
    (line != RuleScaling { factor: 1.0, offset: 0.0 }).then_some(line)
}

impl NamingRule {
    /// A rule for maps like `map`, ready to be looked over before it is saved.
    /// A formula or reciprocal conversion cannot be carried by a rule, so the
    /// rule then leaves scaling alone.
    pub fn capture(map: &MapDef, image: &Image) -> Result<NamingRule, String> {
        let (low, high) = stored_span(map, image).ok_or("Some of this map's values cannot be read, so no rule can be made from it.")?;
        let (low, high) = widened(map, low, high);
        let ends = |dir: AxisDir| -> Result<Option<AxisEnds>, String> {
            if !map.axis(dir).is_stored() {
                return Ok(None);
            }
            let ends = axis_ends(map, dir, image).filter(|e| e.first.is_finite() && e.last.is_finite());
            ends.map(Some).ok_or(format!("The {} axis cannot be read, so no rule can be made from this map.", dir.label()))
        };
        Ok(NamingRule {
            name: map.name.trim().to_string(),
            columns: map.columns,
            rows: map.rows,
            storage: map.storage,
            signed: map.signed && !map.storage.is_float(),
            bits: map.bits,
            low,
            high,
            x_ends: ends(AxisDir::X)?,
            y_ends: ends(AxisDir::Y)?,
            map_name: map.name.trim().to_string(),
            unit: map.unit.trim().to_string(),
            scaling: line_of(map),
            folder: map.folder.trim_matches('/').to_string(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("the rule needs a name".into());
        }
        if self.map_name.trim().is_empty() {
            return Err("the rule needs a name to give the map".into());
        }
        if [&self.name, &self.map_name, &self.unit, &self.folder].iter().any(|t| t.len() > MAX_NAME_BYTES) {
            return Err(format!("a name, unit or folder is longer than {MAX_NAME_BYTES} bytes"));
        }
        let cells = u64::from(self.columns) * u64::from(self.rows);
        if cells == 0 || cells > MAX_CELLS as u64 {
            return Err(format!("columns × rows must be from 1 to {MAX_CELLS}"));
        }
        if !self.low.is_finite() || !self.high.is_finite() || self.low > self.high {
            return Err("the lowest stored number must be a number no higher than the highest".into());
        }
        if [self.x_ends, self.y_ends].iter().flatten().any(|e| !e.first.is_finite() || !e.last.is_finite()) {
            return Err("the axis ends must be numbers".into());
        }
        if self.scaling.is_some_and(|s| !s.factor.is_finite() || s.factor == 0.0 || !s.offset.is_finite()) {
            return Err("the factor must be a number other than 0, and the offset a number".into());
        }
        Ok(())
    }

    /// Whether `map` is what the rule describes.
    pub fn matches(&self, map: &MapDef, image: &Image) -> bool {
        // The definition first: reading a large map's cells costs more.
        (self.columns, self.rows, self.storage, self.bits) == (map.columns, map.rows, map.storage, map.bits)
            && self.signed == (map.signed && !map.storage.is_float())
            && [(AxisDir::X, self.x_ends), (AxisDir::Y, self.y_ends)]
                .into_iter()
                .all(|(dir, want)| want.is_none_or(|w| axis_ends(map, dir, image) == Some(w)))
            && stored_span(map, image).is_some_and(|(lo, hi)| lo >= self.low && hi <= self.high)
    }

    /// `map` with the rule's name, unit, scaling and folder.
    fn labelled(&self, map: &MapDef) -> MapDef {
        let mut m = map.clone();
        m.name = self.map_name.trim().to_string();
        if !self.unit.trim().is_empty() {
            m.unit = self.unit.trim().to_string();
        }
        if !self.folder.trim().is_empty() {
            m.folder = self.folder.trim().trim_matches('/').to_string();
        }
        if let Some(s) = self.scaling {
            (m.factor, m.offset, m.pre_offset, m.reciprocal, m.formula) = (s.factor, s.offset, 0.0, false, None);
        }
        m
    }
}

/// `comment` with `line` added on its own line, once.
pub(super) fn noted(comment: &str, line: &str) -> String {
    if comment.lines().any(|l| l == line) {
        comment.to_string()
    } else if comment.trim().is_empty() {
        line.to_string()
    } else {
        format!("{}\n{line}", comment.trim_end())
    }
}

/// What `rules` say about `map`, read from `image`. A named map keeps whether
/// it is potential, and its comment records the rule.
pub fn name_map(rules: &[NamingRule], map: &MapDef, image: &Image) -> Verdict {
    let fit: Vec<&NamingRule> = rules.iter().filter(|r| r.matches(map, image)).collect();
    let rule = match fit[..] {
        [] => return Verdict::NoRule,
        [rule] => rule,
        _ => return Verdict::Ambiguous(fit.iter().map(|r| r.name.clone()).collect()),
    };
    let mut after = rule.labelled(map);
    if after == *map {
        return Verdict::Unchanged(rule.name.clone());
    }
    if map.read_only {
        return Verdict::Refused(rule.name.clone(), "Read-only definition".into());
    }
    after.comment = noted(&after.comment, &format!("Named by rule “{}”.", rule.name));
    match after.validate(image.len()) {
        Ok(()) => Verdict::Named { rule: rule.name.clone(), after: Box::new(after) },
        Err(e) => Verdict::Refused(rule.name.clone(), e),
    }
}

#[cfg(test)]
mod tests;
