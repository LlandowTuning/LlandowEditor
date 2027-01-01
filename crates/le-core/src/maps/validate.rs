use super::*;

impl MapDef {
    /// The sizes of the map's texts and lists, against [`crate::limits`]. A map
    /// over one is left out of an import and is an error in a pack.
    fn check_text_sizes(&self) -> Result<(), String> {
        use crate::limits::*;
        let long = |what: &str, s: &str, max: usize| -> Result<(), String> {
            if s.len() > max { Err(format!("the {what} is {} bytes, more than the {max} allowed", s.len())) } else { Ok(()) }
        };
        long("name", &self.name, MAX_NAME_BYTES)?;
        long("symbol", &self.symbol, MAX_NAME_BYTES)?;
        long("unit", &self.unit, MAX_NAME_BYTES)?;
        long("map ID", &self.map_id, MAX_NAME_BYTES)?;
        long("element ID", &self.element_id, MAX_NAME_BYTES)?;
        long("description", &self.description, MAX_TEXT_BYTES)?;
        long("comment", &self.comment, MAX_TEXT_BYTES)?;
        if let Some(info) = &self.evidence {
            long("detector", &info.detector, MAX_NAME_BYTES)?;
            long("detection method", &info.method, MAX_NAME_BYTES)?;
            long("bank", info.bank.as_deref().unwrap_or_default(), MAX_NAME_BYTES)?;
            long("role", info.role.as_deref().unwrap_or_default(), MAX_NAME_BYTES)?;
            long("evidence note", info.note.as_deref().unwrap_or_default(), MAX_TEXT_BYTES)?;
            let sha = &info.source_sha256;
            if info.confidence.is_some_and(|n| n > 100)
                || (!sha.is_empty() && (sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit())))
            {
                return Err("invalid detector confidence or image hash".into());
            }
        }
        if self.source_metadata.as_ref().is_some_and(|s| !s.labels.is_empty()) {
            return Err("breakpoint labels belong on an index axis".into());
        }
        for dir in [AxisDir::X, AxisDir::Y] {
            let axis = self.axis(dir);
            if let Some(info) = axis.source_metadata.as_deref().filter(|s| !s.labels.is_empty()) {
                if !matches!(axis.source, AxisSource::Index) || info.labels.len() != self.axis_len(dir) || info.labels.len() > MAX_CELLS {
                    return Err(format!("the {} axis needs one label per index and an index source", dir.label()));
                }
                for label in &info.labels {
                    long("axis label", label, MAX_NAME_BYTES)?;
                    if label.chars().any(char::is_control) {
                        return Err(format!("the {} axis label contains a control character", dir.label()));
                    }
                }
            }
        }
        for info in [&self.source_metadata, &self.x_axis.source_metadata, &self.y_axis.source_metadata].into_iter().flatten() {
            long("channel source", &info.source, MAX_NAME_BYTES)?;
            long("channel ID", &info.channel_id, MAX_NAME_BYTES)?;
            long("source symbol", &info.symbol, MAX_NAME_BYTES)?;
            if info.scales.len() > 32 {
                return Err("too many source scales".into());
            }
            for scale in &info.scales {
                for s in [&scale.name, &scale.category, &scale.unit, &scale.format] {
                    long("scale label", s, MAX_NAME_BYTES)?;
                }
                long("source expression", &scale.expression, crate::expr::MAX_LEN)?;
                long("source inverse", &scale.inverse, crate::expr::MAX_LEN)?;
            }
        }
        long("folder", &self.folder, MAX_PATH_TEXT_BYTES)?;
        if self.value_texts.len() > MAX_VALUE_TEXTS {
            return Err(format!("{} value texts is more than the {MAX_VALUE_TEXTS} a map may have", self.value_texts.len()));
        }
        for t in &self.value_texts {
            long("text of a number", &t.text, MAX_NAME_BYTES)?;
        }
        if self.translations.len() > MAX_TRANSLATIONS {
            return Err(format!("{} translations is more than the {MAX_TRANSLATIONS} a map may have", self.translations.len()));
        }
        for (code, t) in &self.translations {
            long("language code", code, MAX_NAME_BYTES)?;
            long("translated name", &t.name, MAX_NAME_BYTES)?;
            long("translated description", &t.description, MAX_TEXT_BYTES)?;
        }
        Ok(())
    }

    /// Whether the map fits an image of `len` bytes and makes sense.
    pub fn validate(&self, len: usize) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("the map needs a name".into());
        }
        self.check_text_sizes()?;
        self.validate_scales()?;
        if self.columns == 0 || self.rows == 0 {
            return Err("a map has at least one column and one row".into());
        }
        let cells = u64::from(self.columns) * u64::from(self.rows);
        if cells > MAX_CELLS as u64 {
            return Err(format!("{cells} cells is more than the {MAX_CELLS} a map may have"));
        }
        if self.formula.is_none()
            && (!self.factor.is_finite() || self.factor == 0.0 || !self.offset.is_finite() || !self.pre_offset.is_finite())
        {
            return Err("the factor must be a number other than 0, and the offsets numbers".into());
        }
        if let Some(f) = &self.formula {
            f.check()?;
        }
        for axis in [&self.x_axis, &self.y_axis] {
            if axis.cumulative() {
                axis.check_writable()?;
            }
            if let Some(f) = axis.formula() {
                f.check().map_err(|e| format!("an axis's formula: {e}"))?;
            }
        }
        if let Some(id) = &self.value_table {
            if !crate::project::is_safe_id(id) {
                return Err(format!("\"{id}\" is not a valid value table ID"));
            }
            if !self.value_texts.is_empty() {
                return Err("a map names its numbers with its own texts or with a value table, not both".into());
            }
        }
        if let (Some(a), Some(b)) = (self.bounds.min, self.bounds.max)
            && a > b
        {
            return Err(format!("the lowest bound {a} is above the highest {b}"));
        }
        if [self.bounds.min, self.bounds.max].into_iter().flatten().any(|v| !v.is_finite()) {
            return Err("the bounds must be numbers".into());
        }
        if self.value_texts.iter().any(|t| t.text.trim().is_empty()) {
            return Err("every named number needs a text".into());
        }
        if self.reorganised() && [&self.x_axis, &self.y_axis].iter().any(|a| matches!(a.source, AxisSource::EmbeddedInRow { .. })) {
            return Err("a map with an axis inside its rows cannot be transposed, mirrored or stored with reversed rows".into());
        }
        if self.cell_stride > 0xFFFF || self.row_stride > 0xFFFF {
            return Err("a stride may be at most FFFF bytes".into());
        }
        if let Some(b) = self.bits {
            let bits = self.width() * 8;
            if self.storage.is_float() {
                return Err("bit fields need a whole-number data type".into());
            }
            if b.width == 0 {
                return Err("a bit field needs at least one bit".into());
            }
            if b.offset as usize + b.width as usize > bits {
                return Err(format!("{} do not fit in a {bits}-bit cell", b.label()));
            }
        }
        for dir in [AxisDir::X, AxisDir::Y] {
            let AxisSource::EmbeddedInRow { storage, .. } = &self.axis(dir).source else { continue };
            let w = storage.width();
            let lines_match = match dir {
                AxisDir::Y => !self.column_major,
                AxisDir::X => self.column_major,
            };
            if !lines_match {
                return Err(match dir {
                    AxisDir::Y => "a Y axis inside the rows needs the map stored row after row",
                    AxisDir::X => "an X axis inside the columns needs the map stored column after column",
                }
                .into());
            }
            if (self.address as usize) < w {
                return Err(format!("the {} axis would start before the file", dir.label()));
            }
            if self.axis_len(dir) > 1 && ((self.cell_stride + self.row_stride) as usize) < w {
                return Err(format!(
                    "the {} axis needs {w} spare byte{} between lines for its breakpoints: set the row stride",
                    dir.label(),
                    if w == 1 { "" } else { "s" }
                ));
            }
        }
        // A fixed axis lists one number for every column (or row): no more, no
        // fewer (a missing one used to read as not-a-number).
        for dir in [AxisDir::X, AxisDir::Y] {
            if let AxisSource::Fixed { values } = &self.axis(dir).source {
                if values.len() != self.axis_len(dir) {
                    return Err(format!(
                        "the {} axis lists {} fixed value{} but the map has {} {}",
                        dir.label(),
                        values.len(),
                        if values.len() == 1 { "" } else { "s" },
                        self.axis_len(dir),
                        if dir == AxisDir::X { "columns" } else { "rows" }
                    ));
                }
                if values.iter().any(|v| !v.is_finite()) {
                    return Err(format!("the {} axis lists a fixed value that is not a number", dir.label()));
                }
            }
        }
        // The farthest byte the map could reach, worked out with checked
        // arithmetic from the largest figures a file can carry, so the walks
        // below (which add and multiply in usize) cannot wrap on any platform.
        let reach = |a: &Axis| -> u64 {
            match &a.source {
                AxisSource::EmbeddedInRow { storage, .. } => storage.width() as u64,
                _ => 0,
            }
        };
        let per_cell =
            (self.width() as u64) + u64::from(self.cell_stride) + u64::from(self.row_stride) + reach(&self.x_axis) + reach(&self.y_axis);
        let bound = cells
            .checked_mul(per_cell)
            .and_then(|b| b.checked_add(self.address))
            .and_then(|b| b.checked_add(0x1_0000))
            .ok_or_else(|| "its size and address are too large".to_string())?;
        usize::try_from(bound).map_err(|_| "its size and address are too large".to_string())?;
        // Addresses first, without overflow, so the walk below cannot wrap.
        let check_range = |address: u64, size: u64| {
            if address.checked_add(size).is_none_or(|end| end > len as u64) {
                Err(format!("it runs past the end of the file (address {address:X}, {size} bytes, file {len:X})"))
            } else {
                Ok(())
            }
        };
        check_range(self.address, cells.saturating_mul(self.width() as u64))?;
        for (axis, count) in [(&self.x_axis, self.columns), (&self.y_axis, self.rows)] {
            if let AxisSource::Memory { address, storage, .. } = &axis.source {
                if axis.stride > 0xffff {
                    return Err("an axis stride may be at most FFFF bytes".into());
                }
                let gaps = u64::from(count - 1) * u64::from(axis.stride);
                check_range(*address, u64::from(count) * storage.width() as u64 + gaps)?;
            } else if axis.has_layout() {
                return Err("only memory axes can have a stride or backwards storage".into());
            }
        }
        for r in self.occupied() {
            if r.end > len {
                return Err(format!("it runs past the end of the file ({:X} > {len:X})", r.end));
            }
        }
        Ok(())
    }
}

impl MapDef {
    /// From the first to the last byte of the values and the stored axes
    /// together. Bytes in between need not be the map's.
    pub fn span(&self) -> Range<usize> {
        let mut s = self.extent();
        for r in self.axis_ranges(AxisDir::X).into_iter().chain(self.axis_ranges(AxisDir::Y)) {
            s = s.start.min(r.start)..s.end.max(r.end);
        }
        s
    }

    /// Common bits of two fields in the same word, with file byte 0 in the
    /// low byte of the result. Only Some(0) permits sharing that word.
    pub(crate) fn shared_field_mask(&self, other: &Self) -> Option<u32> {
        if self.width() != other.width() {
            return None;
        }
        let file_mask = |map: &MapDef, field: BitField| {
            let mut bytes = [0; 4];
            map.storage.encode(field.mask(), &mut bytes[..map.width()]);
            u32::from_le_bytes(bytes)
        };
        Some(file_mask(self, self.bits?) & file_mask(other, other.bits?))
    }
}

/// Byte ranges that two maps both use (values or axes). An axis both maps read
/// over exactly the same bytes is a shared axis (DEF-7), not an overlap; nor are
/// bit fields of the same words that use different bits (DEF-8). The bytes a
/// stride skips are not the map's, so maps may interleave.
pub fn overlap(a: &MapDef, b: &MapDef) -> Option<Range<usize>> {
    if a.element_id != b.element_id {
        return None;
    }
    // Quick way out: nothing of one lies within the other's span.
    let (sa, sb) = (a.span(), b.span());
    if sa.end <= sb.start || sb.end <= sa.start {
        return None;
    }
    // Same words, different bits: compare cell by cell.
    let fields = a.shared_field_mask(b) == Some(0);
    let values = |m: &MapDef| {
        if fields {
            let w = m.width();
            let mut v: Vec<Range<usize>> = (0..m.rows as usize)
                .flat_map(|r| (0..m.columns as usize).map(move |c| (r, c)))
                .map(|(r, c)| m.cell_offset(r, c))
                .map(|s| s..s + w)
                .collect();
            v.sort_by_key(|r| r.start);
            v.dedup();
            v
        } else {
            m.cell_ranges()
        }
    };
    let parts = |m: &MapDef| vec![(values(m), false), (m.axis_ranges(AxisDir::X), true), (m.axis_ranges(AxisDir::Y), true)];
    let (pa, pb) = (parts(a), parts(b));
    for (x, x_axis) in &pa {
        for (y, y_axis) in &pb {
            if *x_axis && *y_axis && x == y {
                continue;
            }
            let both_values = !*x_axis && !*y_axis;
            if let Some(r) = first_meeting(x, y, |p, q| both_values && fields && p == q) {
                return Some(r);
            }
        }
    }
    None
}

/// The first bytes two sorted lists of ranges both cover, leaving out the pairs
/// `allowed` lets through.
fn first_meeting(xs: &[Range<usize>], ys: &[Range<usize>], allowed: impl Fn(&Range<usize>, &Range<usize>) -> bool) -> Option<Range<usize>> {
    let (mut i, mut j) = (0, 0);
    while i < xs.len() && j < ys.len() {
        let (x, y) = (&xs[i], &ys[j]);
        let (s, e) = (x.start.max(y.start), x.end.min(y.end));
        if s < e && !allowed(x, y) {
            return Some(s..e);
        }
        if x.end <= y.end {
            i += 1;
        } else {
            j += 1;
        }
    }
    None
}
