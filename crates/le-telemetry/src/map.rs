use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Axis {
    pub name: String,
    pub unit: String,
    pub values: Vec<f64>,
}
/// Identity only. A definition can suggest a channel, never select it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelHint {
    pub source: String,
    pub channel_id: String,
    pub symbol: String,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MapSnapshot {
    pub key: String,
    pub name: String,
    pub project: String,
    pub version: String,
    /// The same definition in the direct parent, when the editor knows one.
    #[serde(default)]
    pub parent_key: Option<String>,
    /// Definition symbol IDs for X, Y and output, independent of captions.
    #[serde(default)]
    pub quantity_ids: [Option<String>; 3],
    /// X, Y and measured output, respectively.
    #[serde(default)]
    pub hints: [Option<ChannelHint>; 3],
    pub revision: String,
    pub x: Axis,
    pub y: Axis,
    pub unit: String,
    pub values: Vec<f64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub col: f64,
    pub row: f64,
    pub value: f64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    pub key: String,
    pub revision: String,
    pub point: Option<Point>,
    pub trail: Vec<Point>,
    /// Independent sensor at the same X/Y, expressed in the table's units.
    #[serde(default)]
    pub measured: Option<Point>,
    #[serde(default)]
    pub measured_trail: Vec<Point>,
    pub dwell: Vec<f64>,
    pub status: String,
}

impl Overlay {
    /// Signed deviation from the calibration, independent of a logged target.
    pub fn signed_error(&self) -> Option<f64> {
        let difference = self.measured?.value - self.point?.value;
        difference.is_finite().then_some(difference)
    }
}

impl Axis {
    pub fn valid(&self) -> bool {
        !self.values.is_empty()
            && self.values.iter().all(|v| v.is_finite())
            && (self.values.windows(2).all(|p| p[0] < p[1]) || self.values.windows(2).all(|p| p[0] > p[1]))
    }
    fn index(&self, value: f64) -> Option<f64> {
        let a = &self.values;
        if a.len() == 1 {
            return Some(0.);
        }
        if !value.is_finite() || a.is_empty() {
            return None;
        }
        let hi = *a.last()?;
        if value < a[0].min(hi) || value > a[0].max(hi) {
            return None;
        }
        let n = a.partition_point(|v| if a[0] < hi { *v < value } else { *v > value });
        if n == 0 {
            return Some(0.);
        }
        let part = (value - a[n - 1]) / (a[n] - a[n - 1]);
        part.is_finite().then_some((n - 1) as f64 + part)
    }
}
impl MapSnapshot {
    pub fn valid(&self) -> bool {
        self.x.values.len().checked_mul(self.y.values.len()) == Some(self.values.len())
            && self.x.valid()
            && self.y.valid()
            && self.values.iter().all(|v| v.is_finite())
    }
    /// Physical inputs, fractional displayed indices. Outside readings never become edge hits.
    pub fn locate(&self, x: f64, y: f64) -> Option<Point> {
        if !self.valid() {
            return None;
        }
        self.locate_validated(x, y)
    }
    pub fn locate_validated(&self, x: f64, y: f64) -> Option<Point> {
        let col = self.x.index(x)?;
        let row = self.y.index(y)?;
        let c = col.floor() as usize;
        let r = row.floor() as usize;
        let width = self.x.values.len();
        let along = |j: usize| -> Option<f64> {
            let a = self.values.get(j * width + c)?;
            let b = self.values.get(j * width + (c + 1).min(width - 1))?;
            Some(a + (b - a) * col.fract())
        };
        let top = along(r)?;
        let bottom = along((r + 1).min(self.y.values.len() - 1))?;
        let value = top + (bottom - top) * row.fract();
        value.is_finite().then_some(Point { col, row, value })
    }
}
