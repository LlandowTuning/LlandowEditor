use super::*;

/// Where an axis's breakpoints come from (DEF-7).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum AxisSource {
    /// 0, 1, 2, … (also used for a map with no axis in that direction).
    Index,
    /// Typed in.
    Fixed { values: Vec<f64> },
    /// Read from the image, one value per column (or row). With a `formula`
    /// the shown value is its result and `factor` and `offset` are only the
    /// nearest line, for readers without formulas.
    #[serde(rename_all = "camelCase")]
    Memory {
        address: u64,
        storage: DataMode,
        signed: bool,
        factor: f64,
        offset: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formula: Option<Formula>,
    },
    /// Inside the map: each row's breakpoint is stored just before that row's
    /// first value, in the bytes the row stride leaves (a Y axis on a map stored
    /// row after row; for an X axis, a map stored column after column). Read it
    /// through [`MapDef::axis_values`], since where it is depends on the map.
    #[serde(rename_all = "camelCase")]
    EmbeddedInRow {
        storage: DataMode,
        signed: bool,
        factor: f64,
        offset: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formula: Option<Formula>,
    },
}

/// Breakpoint encoding in ascending memory order, before scaling and reversal.
#[derive(Serialize, Deserialize, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AxisEncoding {
    #[default]
    Direct,
    Add,
    Subtract,
}

impl AxisEncoding {
    fn direct(&self) -> bool {
        *self == Self::Direct
    }

    fn sign(self) -> f64 {
        if self == Self::Subtract { -1. } else { 1. }
    }
}

/// A checked breakpoint edit. Physical values follow displayed order.
/// Raw words include neighbours whose deltas must be compensated.
pub struct AxisPlan {
    pub values: Vec<f64>,
    pub words: Vec<u32>,
    pub proposal: crate::edit::Proposal,
}

impl AxisPlan {
    /// Decode an overlapping definition through the pending byte patches.
    /// Shared users may use a different word width, byte order or encoding.
    pub fn shared_values(&self, map: &MapDef, dir: AxisDir, image: &Image) -> Vec<f64> {
        map.read_axis(dir, |at, mode| {
            let mut word = [0; 4];
            let end = at.checked_add(mode.width())?;
            word[..mode.width()].copy_from_slice(image.data().get(at..end)?);
            for patch in &self.proposal.patches {
                let first = patch.offset.max(at);
                let last = (patch.offset + patch.after.len()).min(end);
                if first < last {
                    word[first - at..last - at].copy_from_slice(&patch.after[first - patch.offset..last - patch.offset]);
                }
            }
            crate::decode(&word, 0, mode)
        })
    }

    pub fn ordered(&self) -> bool {
        self.values.windows(2).all(|w| w[0] < w[1]) || self.values.windows(2).all(|w| w[0] > w[1])
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Axis {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub unit: String,
    pub source: AxisSource,
    #[serde(default)]
    pub precision: Option<u8>,
    /// Spare bytes after each memory breakpoint.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stride: u32,
    /// Reverse the breakpoint order without reversing any cells.
    #[serde(default, skip_serializing_if = "is_false")]
    pub backwards: bool,
    #[serde(default, skip_serializing_if = "AxisEncoding::direct")]
    pub encoding: AxisEncoding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_metadata: Option<Box<SourceMetadata>>,
}

impl Default for Axis {
    fn default() -> Self {
        Axis {
            name: String::new(),
            unit: String::new(),
            source: AxisSource::Index,
            precision: None,
            stride: 0,
            backwards: false,
            encoding: AxisEncoding::Direct,
            source_metadata: None,
        }
    }
}

impl Axis {
    pub fn has_layout(&self) -> bool {
        self.stride != 0 || self.backwards
    }

    fn memory_offset(&self, len: usize, i: usize) -> Option<usize> {
        let AxisSource::Memory { address, storage, .. } = &self.source else { return None };
        if i >= len {
            return None;
        }
        let index = if self.backwards { len - 1 - i } else { i };
        let step = storage.width().checked_add(self.stride as usize)?;
        usize::try_from(*address).ok()?.checked_add(index.checked_mul(step)?)
    }

    /// The breakpoints, `len` of them. Missing fixed values and bytes past the
    /// end of the image read as NaN, and so does an axis inside the map, whose
    /// place only the map knows: read axes with [`MapDef::axis_values`].
    pub fn values(&self, len: usize, image: &Image) -> Vec<f64> {
        self.values_from(len, |at, mode| image.read(at, mode))
    }

    pub fn cumulative(&self) -> bool {
        !self.encoding.direct()
    }

    fn values_from(&self, len: usize, read: impl Fn(usize, DataMode) -> Option<u32>) -> Vec<f64> {
        match &self.source {
            AxisSource::Index => (0..len).map(|i| i as f64).collect(),
            AxisSource::EmbeddedInRow { .. } => vec![f64::NAN; len],
            AxisSource::Fixed { values } => (0..len).map(|i| values.get(i).copied().unwrap_or(f64::NAN)).collect(),
            AxisSource::Memory { storage, signed, factor, offset, .. } => {
                let mut count = 0.;
                let mut values: Vec<_> = (0..len)
                    .map(|n| {
                        let i = if self.backwards { len - n - 1 } else { n };
                        let raw = self.memory_offset(len, i).and_then(|at| read(at, *storage));
                        if !self.cumulative() {
                            return raw.map_or(f64::NAN, |raw| self.shown(raw));
                        }
                        let word = raw.map_or(f64::NAN, |raw| storage.number(raw, *signed));
                        count = if n == 0 { word } else { count + self.encoding.sign() * word };
                        count * factor + offset
                    })
                    .collect();
                if self.backwards {
                    values.reverse();
                }
                values
            }
        }
    }

    /// How a stored breakpoint is read, if the axis is read from the image:
    /// its storage, whether it is signed, and its formula if it has one.
    fn stored_as(&self) -> Option<(DataMode, bool, Option<&Formula>)> {
        match &self.source {
            AxisSource::Memory { storage, signed, formula, .. } | AxisSource::EmbeddedInRow { storage, signed, formula, .. } => {
                Some((*storage, *signed, formula.as_ref()))
            }
            _ => None,
        }
    }

    /// Whether the axis is read from the image.
    pub fn is_stored(&self) -> bool {
        self.stored_as().is_some()
    }

    /// The axis's formula, if it has one.
    pub fn formula(&self) -> Option<&Formula> {
        self.stored_as().and_then(|(_, _, f)| f)
    }

    /// The shown value of a raw breakpoint, through the axis's whole conversion
    /// (NaN where the formula has no number, or the axis is not read from the image).
    pub fn shown(&self, raw: u32) -> f64 {
        match &self.source {
            AxisSource::Memory { storage, signed, factor, offset, formula, .. }
            | AxisSource::EmbeddedInRow { storage, signed, factor, offset, formula } => {
                let n = storage.number(raw, *signed);
                match formula {
                    Some(f) => f.shown(n),
                    None => n * factor + offset,
                }
            }
            _ => f64::NAN,
        }
    }

    /// The stored numbers a breakpoint can hold.
    pub fn domain(&self) -> Option<Domain> {
        self.stored_as().map(|(storage, signed, _)| domain_of(storage, signed, None))
    }

    /// How the axis can be edited, when it has a formula.
    pub fn editing(&self) -> Option<Editing> {
        let (_, _, f) = self.stored_as()?;
        Some(f?.editing(self.domain()?))
    }

    /// Refuse a write to an axis whose formula has no way back.
    pub fn check_writable(&self) -> Result<(), String> {
        if self.cumulative()
            && !matches!(&self.source, AxisSource::Memory { storage, formula: None, factor, offset, .. }
            if !storage.is_float() && factor.is_finite() && *factor != 0. && offset.is_finite())
        {
            return Err("Cumulative axes require integer memory storage and linear scaling with a non-zero factor.".into());
        }
        match self.editing() {
            Some(Editing::ReadOnly(why)) => Err(format!("this axis cannot be edited: {why}")),
            _ => Ok(()),
        }
    }

    /// The raw breakpoint for a shown value, rounded and clamped to what the
    /// axis holds (true when clamped); an error where the formula gives none.
    pub fn raw_for(&self, value: f64) -> Result<(u32, bool), String> {
        if self.cumulative() {
            return Err("Use a breakpoint plan for cumulative axes.".into());
        }
        let (storage, signed, formula) = self.stored_as().ok_or("this axis is not read from the file")?;
        match formula {
            None => Ok(crate::edit::raw_for(&self.view().ok_or("this axis is not read from the file")?, value)),
            Some(f) => {
                let (n, out) = f.stored_for(value, domain_of(storage, signed, None))?;
                let (raw, clamped) = crate::edit::raw_for_number(storage, signed, n);
                if !self.shown(raw).is_finite() {
                    return Err(format!("{value} would be stored as a number the formula shows as an error"));
                }
                Ok((raw, clamped || out))
            }
        }
    }

    /// Set breakpoints, by byte offset, to shown values (as
    /// [`crate::edit::propose_values`] does for a plain axis, and through the
    /// formula for one that has it). Refused for a formula with no way back.
    pub fn propose_values(&self, image: &Image, cells: &[(usize, f64)], label: impl Into<String>) -> Result<crate::edit::Proposal, String> {
        if self.cumulative() {
            return Err("Use a breakpoint plan for cumulative axes.".into());
        }
        let (storage, _, formula) = self.stored_as().ok_or("this axis is not read from the file")?;
        let Some(_) = formula else {
            return crate::edit::propose_values(image, &self.view().ok_or("this axis is not read from the file")?, cells, label);
        };
        self.check_writable()?;
        let mut raws = Vec::with_capacity(cells.len());
        let mut clamped = 0;
        for &(at, v) in cells {
            let (raw, clip) = self.raw_for(v)?;
            clamped += clip as usize;
            raws.push((at, raw));
        }
        let mut p = crate::edit::propose_fields(image, storage, None, &raws, label)?;
        p.clamped = clamped;
        Ok(p)
    }

    /// The bytes the axis occupies in the image, if it is read from memory in
    /// one run (an axis inside the map: [`MapDef::axis_ranges`]).
    pub fn extent(&self, len: usize) -> Option<Range<usize>> {
        match &self.source {
            AxisSource::Memory { address, storage, .. } if self.stride == 0 => {
                let start = usize::try_from(*address).ok()?;
                Some(start..start.checked_add(len.checked_mul(storage.width())?)?)
            }
            _ => None,
        }
    }

    /// How a breakpoint read from the image is stored and scaled, as a plain
    /// factor and offset (the nearest line, for an axis with a formula: use
    /// [`Axis::shown`] and [`Axis::raw_for`] for values). `None` for axes not
    /// read from the image.
    pub fn view(&self) -> Option<DataView> {
        match &self.source {
            AxisSource::Memory { storage, signed, factor, offset, .. }
            | AxisSource::EmbeddedInRow { storage, signed, factor, offset, .. } => Some(DataView {
                mode: *storage,
                signed: *signed,
                base: Base::Decimal,
                factor: *factor,
                offset: *offset,
                precision: self.precision,
                ..DataView::default()
            }),
            _ => None,
        }
    }

    /// The digits a breakpoint is shown with.
    pub fn digits(&self) -> usize {
        if let Some(p) = self.precision {
            return p as usize;
        }
        match &self.source {
            AxisSource::Index => 0,
            AxisSource::Fixed { values } => values.iter().map(|v| decimals_of(*v)).max().unwrap_or(0),
            AxisSource::Memory { formula: Some(_), .. } | AxisSource::EmbeddedInRow { formula: Some(_), .. } => 3,
            AxisSource::Memory { storage, factor, .. } | AxisSource::EmbeddedInRow { storage, factor, .. } => {
                let view = DataView { mode: *storage, factor: *factor, base: Base::Decimal, ..DataView::default() };
                view.digits()
            }
        }
    }

    /// With a formula, `factor` and `offset` the nearest line over the storage
    /// range (what a reader without formulas gets).
    pub fn sync_linear_fit(&mut self) {
        let Some(domain) = self.domain() else { return };
        let fit = self.formula().map(|f| f.linear_fit(domain).unwrap_or((1.0, 0.0)));
        if let (Some((a, b)), AxisSource::Memory { factor, offset, .. } | AxisSource::EmbeddedInRow { factor, offset, .. }) =
            (fit, &mut self.source)
        {
            (*factor, *offset) = (a, b);
        }
    }
}

/// The stored numbers a cell of `storage` holds (or its bit field).
pub(super) fn domain_of(storage: DataMode, signed: bool, bits: Option<BitField>) -> Domain {
    if storage.is_float() {
        return Domain::F32;
    }
    let (lo, hi) = match bits {
        Some(b) if (1..=32).contains(&b.width) => b.int_range(signed),
        _ => storage.int_range(signed),
    };
    Domain::Int { lo, hi }
}

/// Digits needed to show `v` exactly, up to 4.
fn decimals_of(v: f64) -> usize {
    (0..=4).find(|&d| ((v * 10f64.powi(d as i32)).round() - v * 10f64.powi(d as i32)).abs() < 1e-6).unwrap_or(4)
}

/// Which axis of a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AxisDir {
    X,
    Y,
}

impl AxisDir {
    pub fn label(self) -> &'static str {
        match self {
            AxisDir::X => "X",
            AxisDir::Y => "Y",
        }
    }
}

impl MapDef {
    pub fn axis(&self, dir: AxisDir) -> &Axis {
        match dir {
            AxisDir::X => &self.x_axis,
            AxisDir::Y => &self.y_axis,
        }
    }

    pub fn axis_mut(&mut self, dir: AxisDir) -> &mut Axis {
        match dir {
            AxisDir::X => &mut self.x_axis,
            AxisDir::Y => &mut self.y_axis,
        }
    }

    /// Breakpoints along an axis: columns for X, rows for Y.
    pub fn axis_len(&self, dir: AxisDir) -> usize {
        match dir {
            AxisDir::X => self.columns as usize,
            AxisDir::Y => self.rows as usize,
        }
    }

    /// Caption at a displayed index. Keep an intentionally blank header separate
    /// from an unlabelled axis, which uses numeric breakpoints.
    pub fn axis_label(&self, dir: AxisDir, index: usize) -> Option<&str> {
        let axis = self.axis(dir);
        let labels = &axis.source_metadata.as_ref()?.labels;
        let len = self.axis_len(dir);
        if !matches!(axis.source, AxisSource::Index) || labels.len() != len || index >= len {
            return None;
        }
        Some(&labels[if self.axis_mirrored(dir) { len - 1 - index } else { index }])
    }

    /// Breakpoint `value` at `index` as a table's heading: its caption when
    /// the axis has one, a dash when it cannot be read.
    pub fn axis_text(&self, dir: AxisDir, index: usize, value: f64, digits: usize) -> String {
        if let Some(label) = self.axis_label(dir, index) {
            return label.to_owned();
        }
        if value.is_nan() { "–".to_string() } else { format!("{value:.digits$}") }
    }

    /// From the first to the last byte an axis reads in the image, if it is
    /// read from the image.
    pub fn axis_extent(&self, dir: AxisDir) -> Option<Range<usize>> {
        let r = self.axis_ranges(dir);
        Some(r.first()?.start..r.last()?.end)
    }

    /// Where breakpoint `i` of an axis is stored, if it is read from the image.
    pub fn axis_offset(&self, dir: AxisDir, i: usize) -> Option<usize> {
        match &self.axis(dir).source {
            AxisSource::Memory { .. } => {
                let len = self.axis_len(dir);
                let i = if self.axis_mirrored(dir) { len.checked_sub(i.checked_add(1)?)? } else { i };
                self.axis(dir).memory_offset(len, i)
            }
            AxisSource::EmbeddedInRow { storage, .. } => {
                let first = match dir {
                    AxisDir::Y => self.cell_offset(i, 0),
                    AxisDir::X => self.cell_offset(0, i),
                };
                first.checked_sub(storage.width())
            }
            _ => None,
        }
    }

    /// The bytes an axis reads, sorted (empty when it is not read from the image).
    pub fn axis_ranges(&self, dir: AxisDir) -> Vec<Range<usize>> {
        let axis = self.axis(dir);
        match &axis.source {
            AxisSource::Memory { storage, .. } if axis.stride != 0 => {
                let len = self.axis_len(dir);
                (0..len)
                    .filter_map(|i| {
                        let index = if axis.backwards { len - 1 - i } else { i };
                        let start = axis.memory_offset(len, index)?;
                        Some(start..start.checked_add(storage.width())?)
                    })
                    .collect()
            }
            AxisSource::Memory { .. } => axis.extent(self.axis_len(dir)).into_iter().collect(),
            AxisSource::EmbeddedInRow { storage, .. } => {
                let w = storage.width();
                (0..self.axis_len(dir)).filter_map(|i| self.axis_offset(dir, i)).map(|s| s..s + w).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether the coordinate moved. A cumulative axis uses each earlier
    /// increment, including those outside the visible part of the table.
    pub fn breakpoint_changed(&self, dir: AxisDir, i: usize, image: &Image) -> bool {
        if self.axis(dir).cumulative() {
            let now = self.axis_values(dir, image);
            let base = self.axis_values_in(dir, image.baseline());
            return now.get(i).zip(base.get(i)).is_some_and(|(&a, &b)| a != b && !(a.is_nan() && b.is_nan()));
        }
        self.breakpoint_storage_changed(dir, i, image)
    }

    /// Whether a displayed breakpoint's own stored bytes differ from the baseline.
    pub fn breakpoint_storage_changed(&self, dir: AxisDir, i: usize, image: &Image) -> bool {
        let Some((storage, _, _)) = self.axis(dir).stored_as() else { return false };
        i < self.axis_len(dir) && self.axis_offset(dir, i).is_some_and(|at| image.is_changed(at, storage.width()))
    }

    /// Check a contiguous axis in one go. Inside rows, only the actual
    /// breakpoints count, since the cells and padding lie between them.
    pub fn axis_changed(&self, dir: AxisDir, image: &Image) -> bool {
        let axis = self.axis(dir);
        if let Some(range) = axis.extent(self.axis_len(dir)) {
            return image.is_changed(range.start, range.len());
        }
        axis.is_stored() && (0..self.axis_len(dir)).any(|i| self.breakpoint_storage_changed(dir, i, image))
    }

    /// An axis's breakpoints, wherever they are stored. Bytes past the end of the
    /// image and missing fixed values read as NaN.
    pub fn axis_values(&self, dir: AxisDir, image: &Image) -> Vec<f64> {
        self.axis_values_in(dir, image.data())
    }

    /// The same decoder for current, original, comparison and preview bytes.
    pub fn axis_values_in(&self, dir: AxisDir, bytes: &[u8]) -> Vec<f64> {
        self.read_axis(dir, |at, mode| crate::decode(bytes, at, mode))
    }

    fn read_axis(&self, dir: AxisDir, read: impl Fn(usize, DataMode) -> Option<u32>) -> Vec<f64> {
        let axis = self.axis(dir);
        let len = self.axis_len(dir);
        match &axis.source {
            AxisSource::EmbeddedInRow { storage, .. } => (0..len)
                .map(|i| self.axis_offset(dir, i).and_then(|at| read(at, *storage)).map_or(f64::NAN, |raw| axis.shown(raw)))
                .collect(),
            AxisSource::Memory { .. } if self.axis_mirrored(dir) => {
                let mut v = axis.values_from(len, read);
                v.reverse();
                v
            }
            _ => axis.values_from(len, read),
        }
    }

    /// Plan by displayed index. Start with the exact running counts so editing
    /// one point cannot quantize unrelated words through a rounded display.
    pub fn plan_axis(&self, dir: AxisDir, image: &Image, changes: &[(usize, f64)], label: impl Into<String>) -> Result<AxisPlan, String> {
        let axis = self.axis(dir);
        let view = axis.view().ok_or("The axis is not stored in the file.")?;
        axis.check_writable()?;
        let mut values = self.axis_values(dir, image);
        let len = values.len();
        let mut targets = vec![None; len];
        for &(i, value) in changes {
            if i >= len || !value.is_finite() {
                return Err("Invalid breakpoint index or value.".into());
            }
            if value != values[i] {
                targets[i] = Some(value);
            }
        }
        let mut words = vec![0; len];
        let mut writes = Vec::new();
        let (mut before, mut after) = (0., 0.);
        let sign = axis.encoding.sign();
        for n in 0..len {
            let reversed = axis.cumulative() && (axis.backwards ^ self.axis_mirrored(dir));
            let i = if reversed { len - n - 1 } else { n };
            let at = self.axis_offset(dir, i).ok_or("Missing breakpoint address.")?;
            let raw = image.read(at, view.mode).ok_or("Missing breakpoint bytes.")?;
            let (word, clipped) = if axis.cumulative() {
                let number = view.mode.number(raw, view.signed);
                before = if n == 0 { number } else { before + sign * number };
                let target = targets[i].map_or(before, |value| ((value - view.offset) / view.factor).round_ties_even());
                let encoded = if n == 0 { target } else { (target - after) * sign };
                let (word, clip) = crate::edit::raw_for_number(view.mode, view.signed, encoded);
                after = target;
                values[i] = target * view.factor + view.offset;
                (word, clip || !target.is_finite())
            } else if let Some(value) = targets[i] {
                let (word, clip) = axis.raw_for(value)?;
                values[i] = axis.shown(word);
                (word, clip)
            } else {
                (raw, false)
            };
            if clipped || !values[i].is_finite() {
                return Err(format!("Breakpoint {} does not fit the {} axis's storage.", i + 1, dir.label()));
            }
            words[i] = word;
            if word != raw {
                writes.push((at, word));
            }
        }
        let proposal = crate::edit::propose_fields(image, view.mode, None, &writes, label)?;
        Ok(AxisPlan { values, words, proposal })
    }

    /// Whether an axis read from memory is shown in reverse, with its mirrored cells.
    /// Reversing stored rows alone never changes a breakpoint or its edit address.
    pub fn axis_mirrored(&self, dir: AxisDir) -> bool {
        match dir {
            AxisDir::X => self.mirror_x,
            AxisDir::Y => self.mirror_y,
        }
    }
}

/// Every map axis that reads any of `bytes` in `element` (MAP-8): the maps an
/// edit of those bytes changes the breakpoints of.
pub fn axis_users<'a>(maps: impl IntoIterator<Item = &'a MapDef>, element: &str, bytes: &Range<usize>) -> Vec<(&'a MapDef, AxisDir)> {
    let mut out = Vec::new();
    for m in maps {
        if m.element_id != element {
            continue;
        }
        for dir in [AxisDir::X, AxisDir::Y] {
            if m.axis_ranges(dir).iter().any(|r| r.start < bytes.end && bytes.start < r.end) {
                out.push((m, dir));
            }
        }
    }
    out
}

/// The axis bytes of one element's maps, sorted once so that asking who reads
/// some bytes does not walk every map again. Answers as [`axis_users`] does.
pub(crate) struct AxisIndex {
    /// (first byte, end, map position, direction), by first byte.
    ranges: Vec<(usize, usize, usize, AxisDir)>,
    /// The longest range: none starting further back than this can reach a query.
    longest: usize,
}

impl MapDef {
    /// An [`AxisIndex`] over the maps of `maps` that are in `element`.
    pub(crate) fn axis_index(maps: &[MapDef], element: &str) -> AxisIndex {
        let mut ranges = Vec::new();
        for (at, m) in maps.iter().enumerate().filter(|(_, m)| m.element_id == element) {
            for dir in [AxisDir::X, AxisDir::Y] {
                ranges.extend(m.axis_ranges(dir).into_iter().map(|r| (r.start, r.end, at, dir)));
            }
        }
        ranges.sort_unstable_by_key(|r| r.0);
        let longest = ranges.iter().map(|r| r.1 - r.0).max().unwrap_or(0);
        AxisIndex { ranges, longest }
    }
}

impl AxisIndex {
    /// The maps (by position) and axes that read any of `bytes`, in map order
    /// with X before Y, each once.
    pub(crate) fn users(&self, bytes: &Range<usize>) -> Vec<(usize, AxisDir)> {
        let before = self.ranges.partition_point(|r| r.0 < bytes.end);
        let mut out: Vec<(usize, AxisDir)> = self.ranges[..before]
            .iter()
            .rev()
            .take_while(|r| r.0.saturating_add(self.longest) > bytes.start)
            .filter(|r| bytes.start < r.1)
            .map(|r| (r.2, r.3))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis_map() -> MapDef {
        let mut map = MapDef::new("Line", "e", 3, 3, 1, DataMode::U8);
        map.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
        map.x_axis.encoding = AxisEncoding::Add;
        map
    }

    #[test]
    fn cumulative_edits_preserve_other_breakpoints_and_preview_the_compensating_delta() {
        let mut image = Image::new(vec![100, 10, 20, 1, 2, 3]);
        let map = axis_map();
        assert_eq!(map.axis_values(AxisDir::X, &image), [100., 110., 130.]);
        let plan = map.plan_axis(AxisDir::X, &image, &[(1, 115.)], "edit").unwrap();
        assert_eq!(plan.values, [100., 115., 130.]);
        assert_eq!(plan.words, [100, 15, 15]);
        assert_eq!(image.data(), [100, 10, 20, 1, 2, 3]);
        let mut history = crate::edit::History::default();
        history.apply(&mut image, plan.proposal);
        assert_eq!(image.data(), [100, 15, 15, 1, 2, 3]);
        assert!(map.breakpoint_changed(AxisDir::X, 1, &image));
        assert!(!map.breakpoint_changed(AxisDir::X, 2, &image));
        assert!(map.breakpoint_storage_changed(AxisDir::X, 2, &image));
        let mut downstream = Image::new(vec![100, 10, 20, 1, 2, 3]);
        downstream.set_byte(1, 15);
        assert!(map.breakpoint_changed(AxisDir::X, 2, &downstream));
        assert!(!map.breakpoint_storage_changed(AxisDir::X, 2, &downstream));
        history.undo(&mut image).unwrap();
        assert_eq!(image.data(), [100, 10, 20, 1, 2, 3]);
        assert!(map.plan_axis(AxisDir::X, &image, &[(1, 160.)], "negative delta").is_err());
        assert!(map.plan_axis(AxisDir::X, &image, &[(2, 500.)], "overflow").is_err());
        assert!(map.plan_axis(AxisDir::X, &image, &[(2, f64::NAN)], "NaN").is_err());
        let resampled = resample(&map, &image, Some(&[100., 115., 130.]), None).unwrap();
        assert_eq!(resampled.changed_axis_offsets(), [1, 2]);
        let pasted = paste::prepare(&map, &image, corners((0, 0), (0, 2)), "\t100\t115\t130\n0\t1\t2\t3").unwrap().unwrap();
        assert_eq!(pasted.changed_axis_offsets(), [1, 2]);
    }

    #[test]
    fn subtraction_precedes_scaling_and_reversal() {
        let mut map = axis_map();
        map.address = 5;
        map.x_axis.encoding = AxisEncoding::Subtract;
        map.x_axis.backwards = true;
        map.x_axis.stride = 1;
        if let AxisSource::Memory { factor, offset, .. } = &mut map.x_axis.source {
            *factor = 0.5;
            *offset = 10.;
        }
        let image = Image::new(vec![100, 255, 10, 255, 20, 1, 2, 3]);
        assert_eq!(map.axis_values(AxisDir::X, &image), [45., 55., 60.]);
        let plan = map.plan_axis(AxisDir::X, &image, &[(1, 54.)], "edit").unwrap();
        assert_eq!(plan.values, [45., 54., 60.]);
        assert_eq!(plan.words, [18, 12, 100]);
        map.mirror_x = true;
        assert_eq!(map.axis_values(AxisDir::X, &image), [60., 55., 45.]);
    }

    #[test]
    fn the_index_answers_what_a_walk_over_every_map_answers() {
        let mut seed = 7u64;
        let mut below = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for _ in 0..20 {
            let maps: Vec<MapDef> = (0..60)
                .map(|n| {
                    let element = if below(4) == 0 { "f" } else { "e" };
                    let storage = [DataMode::U8, DataMode::U16HiLo, DataMode::U32LoHi][below(3) as usize];
                    let (columns, rows) = (below(5) as u32, 1 + below(4) as u32);
                    let mut m = MapDef::new(&format!("{n}"), element, 16 + below(400), columns, rows, storage);
                    for dir in [AxisDir::X, AxisDir::Y] {
                        let (address, stride) = (below(400), below(3) as u32);
                        let axis = m.axis_mut(dir);
                        match below(4) {
                            0 => {
                                axis.source = AxisSource::Memory { address, storage, signed: false, factor: 1., offset: 0., formula: None };
                                axis.stride = stride;
                                axis.backwards = stride == 1;
                            }
                            1 => {
                                axis.source = AxisSource::EmbeddedInRow { storage, signed: false, factor: 1., offset: 0., formula: None };
                            }
                            _ => {}
                        }
                    }
                    m
                })
                .collect();
            for element in ["e", "f", "none"] {
                let index = MapDef::axis_index(&maps, element);
                for _ in 0..200 {
                    let start = below(480) as usize;
                    let bytes = start..start + below(6) as usize;
                    let walked: Vec<(&str, AxisDir)> =
                        axis_users(&maps, element, &bytes).into_iter().map(|(m, dir)| (m.name.as_str(), dir)).collect();
                    let found: Vec<(&str, AxisDir)> =
                        index.users(&bytes).into_iter().map(|(at, dir)| (maps[at].name.as_str(), dir)).collect();
                    assert_eq!(found, walked, "{element} {bytes:?}");
                }
            }
        }
    }
}
