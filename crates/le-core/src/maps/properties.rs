//! Properties of one map copied onto others.
//!
//! A [`Property`] is a group of fields that only make sense together. Pasting
//! one changes those fields of a definition and nothing else: never its bytes,
//! its address, size, name or ID. [`Overlaps`] then tells which maps the
//! changed definitions newly share bytes with.

use super::*;

/// What can be copied from one map to others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Property {
    /// Cell type, byte order and sign.
    Storage,
    /// Factor and offset (leading offset and reciprocal too), or the formula.
    Scaling,
    Unit,
    Precision,
    /// The shared value table, or the map's own number-to-text lines.
    ValueTable,
    Folder,
    /// The axis's name and where its breakpoints come from.
    AxisSource(AxisDir),
    /// The axis's factor and offset or formula, unit and decimals.
    AxisScaling(AxisDir),
}

impl Property {
    pub const ALL: [Property; 10] = [
        Property::Storage,
        Property::Scaling,
        Property::Unit,
        Property::Precision,
        Property::ValueTable,
        Property::Folder,
        Property::AxisSource(AxisDir::X),
        Property::AxisScaling(AxisDir::X),
        Property::AxisSource(AxisDir::Y),
        Property::AxisScaling(AxisDir::Y),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Property::Storage => "Storage",
            Property::Scaling => "Scaling",
            Property::Unit => "Unit",
            Property::Precision => "Precision",
            Property::ValueTable => "Value table",
            Property::Folder => "Folder",
            Property::AxisSource(AxisDir::X) => "X axis source",
            Property::AxisSource(AxisDir::Y) => "Y axis source",
            Property::AxisScaling(AxisDir::X) => "X axis scaling",
            Property::AxisScaling(AxisDir::Y) => "Y axis scaling",
        }
    }

    /// The property of `map` in a few words, for a preview.
    pub fn describe(self, map: &MapDef) -> String {
        let or = |text: &str, none: &str| if text.trim().is_empty() { none.to_string() } else { text.to_string() };
        match self {
            Property::Storage => stored_text(map.storage, map.signed),
            Property::Scaling => map.formula_text(),
            Property::Unit => or(&map.unit, "none"),
            Property::Precision => digits_text(map.precision),
            Property::ValueTable => match (&map.value_table, &map.table.0) {
                (Some(_), Some(t)) => or(&t.name, &t.id),
                (Some(id), None) => id.clone(),
                (None, _) if map.value_texts.is_empty() => "none".into(),
                (None, _) => {
                    let first: Vec<_> = map.value_texts.iter().take(3).map(|v| format!("{} = {}", v.stored, v.text)).collect();
                    let more = if map.value_texts.len() > 3 { ", …" } else { "" };
                    format!("{}{more}", first.join(", "))
                }
            },
            Property::Folder => or(&map.folder, "top level"),
            Property::AxisSource(dir) => source_text(map.axis(dir)),
            Property::AxisScaling(dir) => scaling_text(map.axis(dir)),
        }
    }

    /// Give `to` this property of `from`. Value tables are named by their ID:
    /// bring the table into the other pack with [`Pack::adopt_tables`].
    pub fn paste(self, from: &MapDef, to: &mut MapDef) {
        match self {
            Property::Storage => (to.storage, to.signed) = (from.storage, from.signed && !from.storage.is_float()),
            Property::Scaling => {
                (to.factor, to.offset, to.pre_offset, to.reciprocal) = (from.factor, from.offset, from.pre_offset, from.reciprocal);
                to.formula.clone_from(&from.formula);
            }
            Property::Unit => to.unit.clone_from(&from.unit),
            Property::Precision => to.precision = from.precision,
            Property::ValueTable => {
                to.value_texts.clone_from(&from.value_texts);
                to.value_table.clone_from(&from.value_table);
                to.table = from.table.clone();
            }
            Property::Folder => to.folder.clone_from(&from.folder),
            Property::AxisSource(dir) => {
                let len = to.axis_len(dir);
                paste_source(from.axis(dir), to.axis_mut(dir), len);
            }
            Property::AxisScaling(dir) => paste_scaling(from.axis(dir), to.axis_mut(dir)),
        }
    }
}

fn digits_text(precision: Option<u8>) -> String {
    match precision {
        None => "automatic".into(),
        Some(1) => "1 decimal".into(),
        Some(n) => format!("{n} decimals"),
    }
}

fn stored_text(storage: DataMode, signed: bool) -> String {
    format!("{}{}", storage.label(), if signed && !storage.is_float() { " signed" } else { "" })
}

fn source_text(axis: &Axis) -> String {
    let place = match &axis.source {
        AxisSource::Index => "counted".to_string(),
        AxisSource::Fixed { values } => {
            let first: Vec<_> = values.iter().take(4).map(f64::to_string).collect();
            format!("typed in: {}{}", first.join(" "), if values.len() > 4 { " …" } else { "" })
        }
        AxisSource::Memory { address, storage, signed, .. } => {
            let mut text = format!("from {address:X}, {}", stored_text(*storage, *signed));
            if axis.stride > 0 {
                text.push_str(&format!(", {} spare bytes", axis.stride));
            }
            if axis.backwards {
                text.push_str(", backwards");
            }
            match axis.encoding {
                AxisEncoding::Direct => {}
                AxisEncoding::Add => text.push_str(", add deltas"),
                AxisEncoding::Subtract => text.push_str(", subtract deltas"),
            }
            text
        }
        AxisSource::EmbeddedInRow { storage, signed, .. } => format!("inside the map, {}", stored_text(*storage, *signed)),
    };
    if axis.name.trim().is_empty() { place } else { format!("{} · {place}", axis.name.trim()) }
}

fn scaling_text(axis: &Axis) -> String {
    let mut parts = Vec::new();
    match (axis.formula(), &axis.source) {
        (Some(f), _) => parts.push(f.to_shown().to_string()),
        (None, AxisSource::Memory { factor, offset, .. } | AxisSource::EmbeddedInRow { factor, offset, .. }) => {
            parts.push(match offset {
                0.0 => format!("x × {factor}"),
                o => format!("x × {factor} {} {}", if *o < 0.0 { "−" } else { "+" }, o.abs()),
            });
        }
        _ => parts.push("no factor".into()),
    }
    parts.push(if axis.unit.trim().is_empty() { "no unit".into() } else { axis.unit.trim().to_string() });
    parts.push(digits_text(axis.precision));
    parts.join(" · ")
}

/// The factor, offset and formula of an axis read from the image.
fn conversion(source: &AxisSource) -> Option<(f64, f64, Option<Formula>)> {
    match source {
        AxisSource::Memory { factor, offset, formula, .. } | AxisSource::EmbeddedInRow { factor, offset, formula, .. } => {
            Some((*factor, *offset, formula.clone()))
        }
        _ => None,
    }
}

fn set_conversion(source: &mut AxisSource, with: (f64, f64, Option<Formula>)) {
    if let AxisSource::Memory { factor, offset, formula, .. } | AxisSource::EmbeddedInRow { factor, offset, formula, .. } = source {
        (*factor, *offset, *formula) = with;
    }
}

/// The name, place and layout of the breakpoints. The scaling stays the
/// target's own (none, for an axis that had no stored breakpoints).
fn paste_source(from: &Axis, to: &mut Axis, len: usize) {
    let own = conversion(&to.source).unwrap_or((1.0, 0.0, None));
    to.source = from.source.clone();
    set_conversion(&mut to.source, own);
    to.name.clone_from(&from.name);
    (to.stride, to.backwards, to.encoding) = (from.stride, from.backwards, from.encoding);
    to.source_metadata.clone_from(&from.source_metadata);
    // Captions name the points of an index axis one by one.
    if let Some(info) = &mut to.source_metadata
        && (!matches!(to.source, AxisSource::Index) || info.labels.len() != len)
    {
        info.labels.clear();
    }
}

fn paste_scaling(from: &Axis, to: &mut Axis) {
    if let Some(with) = conversion(&from.source) {
        set_conversion(&mut to.source, with);
    }
    to.unit.clone_from(&from.unit);
    to.precision = from.precision;
}

/// The definition with `properties` of `from`, ready to check and save.
/// Refuses what cannot mean the same in the other map.
pub fn paste_properties(from: &MapDef, to: &MapDef, properties: &[Property]) -> Result<MapDef, String> {
    let mut m = to.clone();
    // Sources first: an axis can only take a factor once it is read from the file.
    let mut order = properties.to_vec();
    order.sort_unstable();
    for p in order {
        if let Property::AxisSource(dir) = p
            && from.element_id != to.element_id
            && matches!(from.axis(dir).source, AxisSource::Memory { .. })
        {
            return Err(format!("the copied {} axis is read from another memory", dir.label()));
        }
        p.paste(from, &mut m);
    }
    // A formula's nearest line follows its storage and the formula itself.
    if properties.iter().any(|p| !matches!(p, Property::Unit | Property::Precision | Property::ValueTable | Property::Folder)) {
        m.sync_linear_fit();
    }
    Ok(m)
}

/// What to look at before saving `after` in place of `before`: consequences a
/// property has beyond the fields it changes.
pub fn paste_warnings(from: &MapDef, before: &MapDef, after: &MapDef) -> Vec<String> {
    let mut out = Vec::new();
    let (was, now) = (before.extent().len(), after.extent().len());
    if was != now {
        out.push(format!("covers {now} bytes instead of {was}"));
    }
    let converted = |a: &MapDef, b: &MapDef| {
        (a.factor, a.offset, a.pre_offset, a.reciprocal, &a.formula) != (b.factor, b.offset, b.pre_offset, b.reciprocal, &b.formula)
    };
    if converted(before, after) && !after.bounds.is_none() {
        out.push(format!("its limits ({}) stay as they are", after.bounds.label()));
    }
    if converted(before, after) && after.step.is_some() {
        out.push("its editing step stays as it is".into());
    }
    for dir in [AxisDir::X, AxisDir::Y] {
        let (len, copied) = (after.axis_len(dir), from.axis_len(dir));
        if before.axis(dir).source != after.axis(dir).source
            && matches!(after.axis(dir).source, AxisSource::Memory { .. })
            && matches!(from.axis(dir).source, AxisSource::Memory { .. })
            && before.axis_ranges(dir) != after.axis_ranges(dir)
            && len != copied
        {
            out.push(format!("reads {len} {} breakpoints where the copied map has {copied}", dir.label()));
        }
    }
    out
}

/// Finds the maps a map shares bytes with, among many.
pub struct Overlaps<'a> {
    maps: Vec<(Range<usize>, &'a MapDef)>,
}

impl<'a> Overlaps<'a> {
    pub fn new(maps: impl IntoIterator<Item = &'a MapDef>) -> Self {
        Overlaps { maps: maps.into_iter().map(|m| (m.span(), m)).collect() }
    }

    /// Every other map (by ID) that uses some of the same bytes as [`overlap`]
    /// tells it, with the first bytes both use.
    pub fn with(&self, map: &MapDef) -> Vec<(&'a MapDef, Range<usize>)> {
        let span = map.span();
        self.maps
            .iter()
            .filter(|(s, m)| s.start < span.end && span.start < s.end && m.map_id != map.map_id)
            .filter_map(|(_, m)| overlap(map, m).map(|r| (*m, r)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(address: u64, storage: DataMode) -> AxisSource {
        AxisSource::Memory { address, storage, signed: false, factor: 1.0, offset: 0.0, formula: None }
    }

    fn pair() -> (MapDef, MapDef) {
        let mut from = MapDef::new("Boost", "e", 0x100, 4, 2, DataMode::U16HiLo);
        (from.factor, from.offset, from.signed) = (0.1, -5.0, true);
        (from.unit, from.folder, from.precision) = ("mbar".into(), "Boost/Limits".into(), Some(1));
        from.x_axis = Axis { name: "Speed".into(), unit: "rpm".into(), source: memory(0x80, DataMode::U16HiLo), ..Axis::default() };
        let mut to = MapDef::new("Trim", "e", 0x200, 4, 2, DataMode::U8);
        to.comment = "keep".into();
        (from, to)
    }

    #[test]
    fn only_the_chosen_properties_change() {
        let (from, to) = pair();
        let m = paste_properties(&from, &to, &[Property::Scaling, Property::Unit]).unwrap();
        let mut expected = to.clone();
        (expected.factor, expected.offset, expected.unit) = (0.1, -5.0, "mbar".into());
        assert_eq!(m, expected);
        let all = paste_properties(&from, &to, &Property::ALL).unwrap();
        for p in Property::ALL {
            assert_eq!(p.describe(&all), p.describe(&from), "{}", p.label());
        }
        assert_eq!((all.map_id, all.name, all.address, all.comment), (to.map_id, to.name, to.address, to.comment));
    }

    #[test]
    fn a_formula_replaces_the_line_and_a_line_the_formula() {
        let (mut from, mut to) = pair();
        from.set_formula(Some(Formula::new("x * x", None)));
        let m = paste_properties(&from, &to, &[Property::Scaling]).unwrap();
        assert_eq!(m.value_of(3), 9.0);
        to.set_formula(Some(Formula::new("x * x", None)));
        from.set_formula(None);
        (from.factor, from.offset) = (2.0, 1.0);
        assert_eq!(paste_properties(&from, &to, &[Property::Scaling]).unwrap().value_of(3), 7.0);
    }

    #[test]
    fn an_axis_source_leaves_the_scaling_and_the_scaling_leaves_the_source() {
        let (mut from, mut to) = pair();
        if let AxisSource::Memory { factor, .. } = &mut from.x_axis.source {
            *factor = 40.0;
        }
        let source = paste_properties(&from, &to, &[Property::AxisSource(AxisDir::X)]).unwrap();
        assert_eq!(source.x_axis.source, memory(0x80, DataMode::U16HiLo), "a counted axis had no factor of its own");
        assert_eq!((source.x_axis.name.as_str(), source.x_axis.unit.as_str()), ("Speed", ""));
        to.x_axis.source = memory(0x300, DataMode::U8);
        let scaling = paste_properties(&from, &to, &[Property::AxisScaling(AxisDir::X)]).unwrap();
        assert!(
            matches!(scaling.x_axis.source, AxisSource::Memory { address: 0x300, storage: DataMode::U8, factor, .. } if factor == 40.0),
            "{:?}",
            scaling.x_axis
        );
        assert_eq!(scaling.x_axis.unit, "rpm");
        // Both at once, whatever order they are asked for in.
        to.x_axis = Axis::default();
        let both = paste_properties(&from, &to, &[Property::AxisScaling(AxisDir::X), Property::AxisSource(AxisDir::X)]).unwrap();
        assert_eq!(both.x_axis, from.x_axis);
    }

    #[test]
    fn an_axis_in_another_memory_is_refused_and_captions_must_fit() {
        let (mut from, mut to) = pair();
        to.element_id = "other".into();
        assert!(paste_properties(&from, &to, &[Property::AxisSource(AxisDir::X)]).unwrap_err().contains("another memory"));
        assert!(paste_properties(&from, &to, &[Property::AxisSource(AxisDir::Y), Property::Unit]).is_ok());
        let labels = SourceMetadata { labels: vec!["a".into(), "b".into()], ..Default::default() };
        from.y_axis.source_metadata = Some(Box::new(labels));
        let same = paste_properties(&from, &to, &[Property::AxisSource(AxisDir::Y)]).unwrap();
        assert_eq!(same.axis_label(AxisDir::Y, 1), Some("b"));
        to.rows = 3;
        let longer = paste_properties(&from, &to, &[Property::AxisSource(AxisDir::Y)]).unwrap();
        assert!(longer.validate(0x1000).is_ok() && longer.axis_label(AxisDir::Y, 1).is_none());
    }

    #[test]
    fn warnings_name_the_new_size_the_limits_and_the_axis_length() {
        let (from, mut to) = pair();
        to.bounds.max = Some(100.0);
        to.columns = 6;
        let all = paste_properties(&from, &to, &Property::ALL).unwrap();
        let text = paste_warnings(&from, &to, &all).join("; ");
        assert!(text.contains("covers 24 bytes instead of 12"), "{text}");
        assert!(text.contains("limits (at most 100)"), "{text}");
        assert!(text.contains("reads 6 X breakpoints where the copied map has 4"), "{text}");
        let unit = paste_properties(&from, &to, &[Property::Unit]).unwrap();
        assert!(paste_warnings(&from, &to, &unit).is_empty());
    }

    #[test]
    fn overlaps_list_every_other_map_sharing_bytes() {
        let at = |name: &str, address| MapDef::new(name, "e", address, 4, 1, DataMode::U8);
        let maps = [at("a", 0), at("b", 2), at("c", 4), at("d", 3)];
        let all = Overlaps::new(&maps);
        let names = |m: &MapDef| all.with(m).into_iter().map(|(m, r)| (m.name.clone(), r)).collect::<Vec<_>>();
        assert_eq!(names(&maps[0]), [("b".to_string(), 2..4), ("d".to_string(), 3..4)]);
        assert!(names(&at("e", 8)).is_empty());
        let mut elsewhere = at("f", 0);
        elsewhere.element_id = "other".into();
        assert!(names(&elsewhere).is_empty());
    }
}
