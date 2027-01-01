//! Compatibility of engineering quantities, shared by comparison and transfer.
//! Never infer a physical conversion from a map's binary representation.

use super::{AxisDir, AxisSource, MapDef, SkipReason};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Conversion {
    scale: f64,
    offset: f64,
}

impl Conversion {
    const IDENTITY: Self = Self { scale: 1., offset: 0. };

    fn apply(self, value: f64) -> f64 {
        value * self.scale + self.offset
    }
}

/// Changes needed to express A's engineering values in B's units.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitReview {
    pub conversions: Vec<String>,
    /// No conversion inferred. The operator must check these quantities.
    pub unknown: Vec<String>,
    /// Both sides lack a physical label. Review is still required.
    pub unlabelled: Vec<String>,
    pub ratio_refusal: Option<String>,
    states: Option<std::collections::BTreeMap<u64, f64>>,
    values: Conversion,
    axes: [Conversion; 2],
}

impl UnitReview {
    pub fn needs_review(&self) -> bool {
        !self.conversions.is_empty() || !self.unknown.is_empty() || !self.unlabelled.is_empty()
    }

    pub fn convert_value(&self, value: f64) -> f64 {
        match &self.states {
            Some(codes) => codes.get(&value.to_bits()).copied().unwrap_or(f64::NAN),
            None => self.values.apply(value),
        }
    }

    pub fn discrete(&self) -> bool {
        self.states.is_some()
    }

    pub fn convert_axis(&self, dir: AxisDir, value: f64) -> f64 {
        self.axes[usize::from(dir == AxisDir::Y)].apply(value)
    }

    fn pair(&mut self, what: &str, from: &str, to: &str) -> Result<Conversion, String> {
        let (a, b) = (from.trim(), to.trim());
        if a.is_empty() && b.is_empty() {
            self.unlabelled.push(what.to_owned());
            return Ok(Conversion::IDENTITY);
        }
        if a.is_empty() || b.is_empty() {
            let name = |u: &str| if u.is_empty() { "unspecified".to_string() } else { u.to_string() };
            self.unknown.push(format!("{what} units: A {}, B {}. Check the numbers use the same scale", name(a), name(b)));
            return Ok(Conversion::IDENTITY);
        }
        let (Some((qa, sa, oa)), Some((qb, sb, ob))) = (unit(a), unit(b)) else {
            if a == b {
                self.unknown.push(format!("{what}: unrecognised unit {a} on both sides. Check the scale"));
                return Ok(Conversion::IDENTITY);
            }
            return Err(format!("{what} units cannot be matched: A {a}, B {b}"));
        };
        if qa != qb {
            return Err(format!("incompatible {what} units: A {a}, B {b}"));
        }
        let conversion = Conversion { scale: sa / sb, offset: (oa - ob) / sb };
        if conversion != Conversion::IDENTITY {
            self.conversions.push(format!("{what}: convert A from {a} to {b}"));
        }
        Ok(conversion)
    }
}

use le_units::unit;

pub(crate) fn ratio_refusal(map: &MapDef) -> Option<String> {
    let label = map.unit.trim();
    if !map.value_texts.is_empty() || map.value_table.is_some() {
        return Some(format!("{} uses named states", map.name));
    }
    if map.offset != 0. || map.pre_offset != 0. || map.formula.is_some() || map.reciprocal {
        return Some(format!("{} uses an offset or a non-linear scale", map.name));
    }
    if map.signed {
        return Some(format!("{} uses signed values", map.name));
    }
    if label.is_empty() {
        return Some("label both outputs with a verified ratio quantity, or use ‘ratio’ for a dimensionless ratio".into());
    }
    match unit(label) {
        Some(("temp", ..)) if label.eq_ignore_ascii_case("k") || label.eq_ignore_ascii_case("kelvin") => {}
        Some(("temp" | "angle" | "raw", ..)) | None => return Some(format!("{label} is not a verified ratio scale")),
        _ => {}
    }
    None
}

/// Review output first, then each varying axis. Index axes are coordinates,
/// not physical inputs. A confirmed unit conversion must not scale indices.
pub fn unit_review(donor: &MapDef, recipient: &MapDef) -> Result<UnitReview, SkipReason> {
    let mut review = UnitReview {
        conversions: Vec::new(),
        unknown: Vec::new(),
        unlabelled: Vec::new(),
        ratio_refusal: ratio_refusal(donor).or_else(|| ratio_refusal(recipient)),
        states: None,
        values: Conversion::IDENTITY,
        axes: [Conversion::IDENTITY; 2],
    };
    review.values = review.pair("Values", &donor.unit, &recipient.unit).map_err(SkipReason::IncompatibleStorage)?;
    if named(donor) || named(recipient) {
        let source = codebook(donor).map_err(SkipReason::IncompatibleStorage)?;
        let mut target = codebook(recipient).map_err(SkipReason::IncompatibleStorage)?;
        let mut codes = std::collections::BTreeMap::new();
        for (label, (raw, shown)) in source {
            let (to, output) =
                target.remove(&label).ok_or_else(|| SkipReason::IncompatibleStorage(format!("No matching state for {label}")))?;
            if raw != to || shown != output {
                review.conversions.push(format!("State {label} · A code {raw} → B code {to}"));
            }
            codes.insert(shown.to_bits(), output);
        }
        if !target.is_empty() {
            return Err(SkipReason::IncompatibleStorage("The sets of named states differ".into()));
        }
        review.states = Some(codes);
    }
    if !review.unknown.is_empty() {
        review.ratio_refusal.get_or_insert_with(|| "the output units are unverified".into());
    }
    for (i, dir) in [AxisDir::X, AxisDir::Y].into_iter().enumerate() {
        if donor.axis_len(dir) <= 1 && recipient.axis_len(dir) <= 1 {
            continue;
        }
        let (a, b) = (donor.axis(dir), recipient.axis(dir));
        let index_a = matches!(a.source, AxisSource::Index);
        let index_b = matches!(b.source, AxisSource::Index);
        let what = format!("{} axis", dir.label());
        if index_a != index_b {
            return Err(SkipReason::Axes(format!("{what}: an index cannot be matched to physical breakpoints")));
        }
        if index_a && a.unit.trim().is_empty() && b.unit.trim().is_empty() {
            continue;
        }
        let conversion = review.pair(&what, &a.unit, &b.unit).map_err(SkipReason::Axes)?;
        if index_a && conversion != Conversion::IDENTITY {
            return Err(SkipReason::Axes(format!("{what}: indices have no physical conversion")));
        }
        review.axes[i] = conversion;
    }
    Ok(review)
}

fn named(map: &MapDef) -> bool {
    !map.value_texts.is_empty() || map.value_table.is_some()
}

// Only exact, invertible state sets have a safe correspondence. Never guess
// which member of a range, fallback label or duplicate name the user meant.
fn codebook(map: &MapDef) -> Result<std::collections::BTreeMap<String, (i64, f64)>, String> {
    let reason = || format!("{} needs a complete, unambiguous one-to-one state table", map.name);
    let mut out = std::collections::BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut add = |code: i64, text: &str| -> Result<(), String> {
        let label = text.trim().to_lowercase();
        let (raw, clip) = map.raw_for_stored(code as f64);
        let value = map.value_of(raw);
        if label.is_empty()
            || label.contains("{value}")
            || clip
            || !value.is_finite()
            || map.storage.number(raw, map.signed) != code as f64
            || map.raw_for(value) != (raw, false)
            || !seen.insert(value.to_bits())
            || out.insert(label, (code, value)).is_some()
        {
            return Err(reason());
        }
        Ok(())
    };
    if let Some(id) = &map.value_table {
        let t = map.table.0.as_deref().filter(|t| t.id == *id && t.default.is_none()).ok_or_else(reason)?;
        for e in &t.entries {
            if e.to.is_some_and(|end| end != e.from) {
                return Err(reason());
            }
            add(e.from, &e.text)?;
        }
    } else {
        for e in &map.value_texts {
            add(e.stored, &e.text)?;
        }
    }
    if out.is_empty() {
        return Err(reason());
    }
    Ok(out)
}
