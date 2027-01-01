//! One map across several images: how each other side differs from the first.
//!
//! Each side reads the map through its own definition, so another project may
//! hold it at another address or in another unit. Which definition of a side is
//! the same map is the caller's question; nothing here looks for one.

use std::borrow::Cow;

use super::{map_values, physical_delta};
use crate::maps::{AxisDir, MapDef};
use crate::transfer::{self, UnitReview};

/// How one side's map compares with the first side's.
#[derive(Clone, Debug, PartialEq)]
pub enum Across {
    Same,
    /// `cells` values differ, and `axes` says whether the breakpoints do.
    /// `max_delta` is the largest cell difference in the first side's units.
    Differs {
        cells: usize,
        axes: bool,
        max_delta: Option<f64>,
    },
    /// The side has no such map.
    Missing,
    /// The side's map has another size.
    OtherSize {
        columns: u32,
        rows: u32,
    },
    /// The two cannot be read against each other, with the reason.
    Incomparable(String),
}

/// A side's values and breakpoints, in the first side's units.
#[derive(Clone, Debug, PartialEq)]
pub struct AcrossValues {
    /// Row after row (`row * columns + column`).
    pub values: Vec<Option<f64>>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
}

const PAST_END: &str = "The map runs past the end of the file.";

fn fits(map: &MapDef, bytes: &[u8]) -> bool {
    map.cell_ranges().iter().chain(&map.axis_ranges(AxisDir::X)).chain(&map.axis_ranges(AxisDir::Y)).all(|r| r.end <= bytes.len())
}

/// Whether the two definitions show the same quantities, so that no number
/// needs converting. Deliberately does not depend on the unit being one the
/// converter knows.
fn same_quantities(a: &MapDef, b: &MapDef) -> bool {
    a.unit.trim() == b.unit.trim()
        && a.value_texts == b.value_texts
        && a.value_table == b.value_table
        && a.table == b.table
        && [AxisDir::X, AxisDir::Y].into_iter().all(|d| {
            let (x, y) = (a.axis(d), b.axis(d));
            x == y || (x.unit.trim() == y.unit.trim() && std::mem::discriminant(&x.source) == std::mem::discriminant(&y.source))
        })
}

/// How to bring `other`'s numbers into `first`'s units; `None` when they
/// already are.
fn units_of(first: &MapDef, other: &MapDef) -> Result<Option<UnitReview>, String> {
    if same_quantities(first, other) {
        return Ok(None);
    }
    let review = transfer::unit_review(other, first).map_err(|e| e.to_string())?;
    if review.unknown.is_empty() { Ok(Some(review)) } else { Err(review.unknown.join(" · ")) }
}

fn convert(units: Option<&UnitReview>, values: Vec<Option<f64>>) -> Vec<Option<f64>> {
    match units {
        None => values,
        Some(u) => values.into_iter().map(|v| v.map(|x| u.convert_value(x)).filter(|x| x.is_finite())).collect(),
    }
}

/// The breakpoints of `map`, in the units of the map `units` converts into.
fn axis_in<'a>(units: Option<&UnitReview>, map: &MapDef, bytes: &[u8], dir: AxisDir) -> Cow<'a, [f64]> {
    let values = map.axis_values_in(dir, bytes);
    match units {
        None => values.into(),
        Some(u) => values.into_iter().map(|v| u.convert_axis(dir, v)).collect::<Vec<_>>().into(),
    }
}

/// The size and bounds checks both functions start with.
fn check(first: &MapDef, first_bytes: &[u8], other: &MapDef, other_bytes: &[u8]) -> Result<Option<UnitReview>, Across> {
    if (first.columns, first.rows) != (other.columns, other.rows) {
        return Err(Across::OtherSize { columns: other.columns, rows: other.rows });
    }
    if !fits(first, first_bytes) || !fits(other, other_bytes) {
        return Err(Across::Incomparable(PAST_END.into()));
    }
    units_of(first, other).map_err(Across::Incomparable)
}

/// Compare `other` (a side's definition of the map and its bytes, or `None` when
/// that side has no such map) with the first side's.
pub fn compare_across(first: &MapDef, first_bytes: &[u8], other: Option<(&MapDef, &[u8])>) -> Across {
    let Some((map, bytes)) = other else { return Across::Missing };
    let units = match check(first, first_bytes, map, bytes) {
        Ok(units) => units,
        Err(across) => return across,
    };
    let base = map_values(first, first_bytes, 0);
    let raw = map_values(map, bytes, 0);
    let theirs = convert(units.as_ref(), raw.clone());
    if raw.iter().zip(&theirs).any(|(r, c)| r.is_some() && c.is_none()) {
        return Across::Incomparable("A value here has no counterpart in the first side's units.".into());
    }
    let mut cells = 0;
    let mut max_delta: Option<f64> = None;
    for (&a, &b) in base.iter().zip(&theirs) {
        match (a, b) {
            (Some(a), Some(b)) => {
                let d = physical_delta(a, b).abs();
                if d != 0.0 {
                    cells += 1;
                    max_delta = Some(max_delta.unwrap_or(0.0).max(d));
                }
            }
            (None, None) => {}
            _ => cells += 1,
        }
    }
    let axes = [AxisDir::X, AxisDir::Y].into_iter().any(|dir| {
        let a = first.axis_values_in(dir, first_bytes);
        let b = axis_in(units.as_ref(), map, bytes, dir);
        a.len() != b.len() || a.iter().zip(b.iter()).any(|(&a, &b)| !(a.is_nan() && b.is_nan()) && physical_delta(a, b) != 0.0)
    });
    if cells == 0 && !axes { Across::Same } else { Across::Differs { cells, axes, max_delta } }
}

/// The values of `other` in the first side's units, for showing them under the
/// first side's. Says why when [`compare_across`] could not compare them.
pub fn values_across(first: &MapDef, first_bytes: &[u8], other: &MapDef, other_bytes: &[u8]) -> Result<AcrossValues, Across> {
    let units = check(first, first_bytes, other, other_bytes)?;
    Ok(AcrossValues {
        values: convert(units.as_ref(), map_values(other, other_bytes, 0)),
        x: axis_in(units.as_ref(), other, other_bytes, AxisDir::X).into_owned(),
        y: axis_in(units.as_ref(), other, other_bytes, AxisDir::Y).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;
    use crate::maps::{Axis, AxisSource};

    fn map(columns: u32, rows: u32, unit: &str) -> MapDef {
        MapDef { unit: unit.into(), ..MapDef::new("Boost", "main", 0, columns, rows, DataMode::U8) }
    }

    #[test]
    fn equal_bytes_are_the_same_even_in_a_unit_the_converter_does_not_know() {
        let m = map(2, 2, "widgets");
        assert_eq!(compare_across(&m, &[1, 2, 3, 4], Some((&m, &[1, 2, 3, 4]))), Across::Same);
    }

    #[test]
    fn differences_are_counted_with_the_largest_in_the_first_sides_unit() {
        let m = map(2, 2, "kPa");
        let got = compare_across(&m, &[10, 20, 30, 40], Some((&m, &[10, 25, 30, 33])));
        assert_eq!(got, Across::Differs { cells: 2, axes: false, max_delta: Some(7.0) });
        let one = compare_across(&m, &[10, 20, 30, 40], Some((&m, &[11, 20, 30, 40])));
        assert_eq!(one, Across::Differs { cells: 1, axes: false, max_delta: Some(1.0) });
    }

    #[test]
    fn another_side_reads_through_its_own_address() {
        let first = map(2, 1, "");
        let moved = MapDef { address: 2, ..first.clone() };
        assert_eq!(compare_across(&first, &[5, 6, 0, 0], Some((&moved, &[0, 0, 5, 6]))), Across::Same);
    }

    #[test]
    fn a_missing_map_and_another_size_say_so() {
        let m = map(2, 2, "");
        assert_eq!(compare_across(&m, &[0; 4], None), Across::Missing);
        let wide = map(4, 1, "");
        assert_eq!(compare_across(&m, &[0; 4], Some((&wide, &[0; 4]))), Across::OtherSize { columns: 4, rows: 1 });
    }

    #[test]
    fn a_map_past_the_end_of_either_file_cannot_be_compared() {
        let m = map(2, 2, "");
        for (a, b) in [(&[0u8; 3][..], &[0u8; 4][..]), (&[0; 4], &[0; 3])] {
            assert_eq!(compare_across(&m, a, Some((&m, b))), Across::Incomparable(PAST_END.into()));
        }
    }

    #[test]
    fn another_unit_is_converted_and_an_unrelated_one_refused() {
        let kpa = map(1, 1, "kPa");
        let bar = MapDef { factor: 0.5, ..map(1, 1, "bar") };
        // 2 counts of 0.5 bar are 100 kPa.
        assert_eq!(compare_across(&kpa, &[100], Some((&bar, &[2]))), Across::Same);
        assert_eq!(compare_across(&kpa, &[90], Some((&bar, &[2]))), Across::Differs { cells: 1, axes: false, max_delta: Some(10.0) });
        assert_eq!(values_across(&kpa, &[90], &bar, &[2]).unwrap().values, [Some(100.0)]);
        let rpm = map(1, 1, "rpm");
        assert!(matches!(compare_across(&kpa, &[1], Some((&rpm, &[1]))), Across::Incomparable(_)));
    }

    #[test]
    fn changed_breakpoints_differ_even_with_equal_cells() {
        let x_axis = Axis {
            source: AxisSource::Memory { address: 2, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None },
            ..Axis::default()
        };
        let m = MapDef { x_axis, ..map(2, 1, "") };
        let got = compare_across(&m, &[1, 2, 10, 20], Some((&m, &[1, 2, 10, 30])));
        assert_eq!(got, Across::Differs { cells: 0, axes: true, max_delta: None });
        assert_eq!(values_across(&m, &[1, 2, 10, 20], &m, &[1, 2, 10, 30]).unwrap().x, [10.0, 30.0]);
    }
}
