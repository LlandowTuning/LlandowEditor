//! Repeat only a reviewed numeric operation at known map coordinates. Addresses
//! are deliberately absent. A compatible definition and the expected old field
//! value must both be present to propose a change.
use super::batch::{Difference, Preview};
use super::{AxisDir, MapDef};
use crate::Image;
use crate::edit::Op;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
enum Operation {
    Set(f64),
    Add(f64),
    Percent(f64),
    Round(u8),
    Limit(Option<f64>, Option<f64>),
}

impl Operation {
    fn op(&self) -> Result<Op, String> {
        Ok(match *self {
            Self::Set(v) if v.is_finite() => Op::Set(v),
            Self::Add(v) if v.is_finite() => Op::Add(v),
            Self::Percent(v) if v.is_finite() => Op::Percent(v),
            Self::Round(d) if d <= 8 => Op::Round(d),
            Self::Limit(min, max)
                if (min.is_some() || max.is_some())
                    && min.is_none_or(f64::is_finite)
                    && max.is_none_or(f64::is_finite)
                    && !matches!((min,max),(Some(a),Some(b)) if a>b) =>
            {
                Op::Limit { min, max }
            }
            _ => return Err("Invalid saved operation.".into()),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedEdit {
    symbol: String,
    name: String,
    unit: String,
    rows: u32,
    columns: u32,
    definition: String,
    operation: Operation,
    // Logical row and column, expected before and reviewed after (raw fields).
    cells: Vec<(usize, usize, u32, u32)>,
}

pub struct Review {
    pub preview: Preview,
    pub already_applied: usize,
}

fn signature(m: &MapDef, image: &Image) -> Result<String, String> {
    m.validate(image.len())?;
    if m.potential || m.evidence.as_ref().is_some_and(|e| e.conflict) {
        return Err("Confirm the map and resolve conflicting evidence first.".into());
    }
    if m.name.trim().is_empty() && m.symbol.trim().is_empty() {
        return Err("A saved edit needs a map name or ID.".into());
    }
    m.check_writable()?;
    let axis = |dir| -> Result<Vec<u64>, String> {
        m.axis_values(dir, image)
            .into_iter()
            .map(|v| if v.is_finite() { Ok(v.to_bits()) } else { Err("Non-finite breakpoint.".into()) })
            .collect()
    };
    let data = serde_json::to_vec(&(
        (m.storage, m.signed, m.bits, m.factor, m.offset, m.pre_offset, m.reciprocal, &m.formula, m.bounds),
        (&m.value_texts, &m.value_table, m.table.0.as_deref()),
        (&m.x_axis.unit, axis(AxisDir::X)?),
        (&m.y_axis.unit, axis(AxisDir::Y)?),
    ))
    .map_err(|e| e.to_string())?;
    Ok(crate::project::fsio::sha256_hex(&data))
}

impl SavedEdit {
    pub fn capture<'a>(m: &MapDef, image: &Image, op: &Op, changes: impl Iterator<Item = &'a Difference>) -> Result<Self, String> {
        let operation = match *op {
            Op::Add(v) => Operation::Add(v),
            Op::Set(v) => Operation::Set(v),
            Op::Percent(v) => Operation::Percent(v),
            Op::Round(d) => Operation::Round(d),
            Op::Limit { min, max } => Operation::Limit(min, max),
            _ => return Err("Only numeric edits can be saved.".into()),
        };
        let step = Self {
            symbol: m.symbol.trim().into(),
            name: m.name.trim().into(),
            unit: m.unit.trim().into(),
            rows: m.rows,
            columns: m.columns,
            definition: signature(m, image)?,
            operation,
            cells: changes.map(|c| (c.row, c.col, c.before, c.after)).collect(),
        };
        if step.review(m, image)?.already_applied > 0 {
            return Err("The source changed. Preview the edit again.".into());
        }
        Ok(step)
    }

    pub fn label(&self) -> String {
        let op = self.operation.op().map_or_else(|_| "invalid operation".to_owned(), |op| op.label());
        let id = if self.symbol.is_empty() { &self.name } else { &self.symbol };
        format!("{} · {}×{} · {} · {} · {} cells", id, self.columns, self.rows, self.unit, op, self.cells.len())
    }

    pub fn matches(&self, map: &MapDef) -> bool {
        if self.symbol.is_empty() {
            !self.name.is_empty() && map.symbol.trim().is_empty() && map.name.trim() == self.name
        } else {
            map.symbol.trim() == self.symbol
        }
    }

    /// No mutation, raw-address search or external definition lookup.
    pub fn review(&self, m: &MapDef, image: &Image) -> Result<Review, String> {
        if !self.matches(m) || self.unit != m.unit.trim() || self.rows != m.rows || self.columns != m.columns {
            return Err("Map identity, unit or dimensions differ.".into());
        }
        if self.definition != signature(m, image)? {
            return Err("Storage, conversion, limits or breakpoints differ.".into());
        }
        if self.cells.is_empty() || self.cells.len() > m.cells() {
            return Err("Invalid number of saved cells.".into());
        }
        let op = self.operation.op()?;
        let mut changes = Vec::new();
        let mut visited = std::collections::BTreeSet::new();
        for &(row, col, before, after) in &self.cells {
            if row >= m.rows as usize || col >= m.columns as usize || !visited.insert((row, col)) || before == after {
                return Err("Invalid or repeated coordinate in the saved edit.".into());
            }
            let current = m.raw_at(image, row, col).ok_or("Cell outside the file.")?;
            if current == after {
                continue;
            }
            if current != before {
                return Err(format!("R{} C{} differs from both reviewed values.", row + 1, col + 1));
            }
            changes.push(Difference { row, col, before, after });
        }
        let already_applied = self.cells.len() - changes.len();
        let preview = Preview { changes };
        if !preview.changes.is_empty() {
            // Rerun the typed operation, including storage rounding and bounds.
            // Never trust a saved 'after' field as the authority for a write.
            let expected = m.propose(image, preview.changes.iter().map(|c| (c.row, c.col)), &op)?;
            let actual = preview.proposal(m, image, |_| true)?;
            if expected.clamped != 0 || expected.patches != actual.patches {
                return Err("The operation no longer produces the reviewed bytes.".into());
            }
        }
        Ok(Review { preview, already_applied })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataMode, maps::AxisSource};

    #[test]
    fn moving_known_definition_keeps_cells_and_does_not_repeat_or_override_changes() {
        let image = Image::new(vec![10, 20, 30, 0, 10, 22, 30]);
        let mut map = MapDef::new("Torque", "a", 0, 3, 1, DataMode::U8);
        map.symbol = "K1".into();
        map.unit = "Nm".into();
        let op = Op::Add(2.);
        let preview = Preview::edit(&map, &image, &op).unwrap();
        let step = SavedEdit::capture(&map, &image, &op, preview.changes[..2].iter()).unwrap();
        let mut step: SavedEdit = serde_json::from_slice(&serde_json::to_vec(&step).unwrap()).unwrap();
        map.address = 4;
        map.name = "Moved".into();
        let result = step.review(&map, &image).unwrap();
        assert_eq!(result.already_applied, 1);
        assert_eq!(result.preview.changes.len(), 1);
        let patch = result.preview.proposal(&map, &image, |_| true).unwrap();
        assert_eq!(patch.patches[0].offset, 4);
        assert_eq!(patch.patches[0].after, [12]);
        assert_eq!(image.data()[4], 10);
        assert!(step.review(&map, &Image::new(vec![0, 0, 0, 0, 11, 20, 30])).is_err());
        let all = step.review(&map, &Image::new(vec![0, 0, 0, 0, 12, 22, 30])).unwrap();
        assert_eq!(all.already_applied, 2);
        assert!(all.preview.changes.is_empty());
        map.unit = "bar".into();
        assert!(step.review(&map, &image).is_err());
        map.unit = "Nm".into();
        map.x_axis.source = AxisSource::Fixed { values: vec![1., 2., 3.] };
        assert!(step.review(&map, &image).is_err());
        map.x_axis.source = AxisSource::Index;
        step.cells[0].3 = 100;
        assert!(step.review(&map, &image).is_err());
        step.cells[0].0 = usize::MAX;
        assert!(step.review(&map, &image).is_err());
    }
}
