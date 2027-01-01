use super::*;

impl MapDef {
    /// The stored numbers a cell of the map (or its bit field) holds.
    pub fn domain(&self) -> Domain {
        domain_of(self.storage, self.signed, self.bits)
    }

    /// How a map with a formula can be edited ([`Editing`]); `None` without one.
    /// Decided once for the map's storage, then remembered.
    pub fn formula_editing(&self) -> Option<Editing> {
        self.formula.as_ref().map(|f| f.editing(self.domain()))
    }

    /// Put a formula on the map (or take it off) and bring `factor`, `offset`,
    /// `pre_offset` and `reciprocal` to the nearest line.
    pub fn set_formula(&mut self, formula: Option<Formula>) {
        self.formula = formula;
        self.sync_linear_fit();
    }

    /// With a formula, set `factor`, `offset`, `pre_offset` and `reciprocal`
    /// to the straight line nearest it over the storage range, for a reader
    /// without formulas (`ltdef` 6.1). Nothing without a formula.
    pub fn sync_linear_fit(&mut self) {
        if let Some(f) = &self.formula {
            let (factor, offset) = f.linear_fit(self.domain()).unwrap_or((1.0, 0.0));
            (self.factor, self.offset, self.pre_offset, self.reciprocal) = (factor, offset, 0.0, false);
        }
        self.x_axis.sync_linear_fit();
        self.y_axis.sync_linear_fit();
    }

    /// A cell's stored number as a [`DataView`] of the map reads it: the whole
    /// word, or for a bit field the field shifted down (sign-extended if signed).
    pub fn field(&self, word: u32) -> u32 {
        match self.bits {
            Some(b) => b.extract(word, self.storage, self.signed),
            None => word,
        }
    }

    /// The cell's raw number (see [`MapDef::field`]) in the image.
    pub fn raw_at(&self, image: &Image, row: usize, col: usize) -> Option<u32> {
        image.read(self.cell_offset(row, col), self.storage).map(|w| self.field(w))
    }

    /// The same in the original.
    pub fn original_raw_at(&self, image: &Image, row: usize, col: usize) -> Option<u32> {
        image.read_baseline(self.cell_offset(row, col), self.storage).map(|w| self.field(w))
    }

    /// The raw number a shown value is stored as (as [`MapDef::field`] gives it),
    /// rounded and clamped to what the cell (or bit field) holds; true if clamped.
    /// For a formula with no stored number for the value this is `(0, true)`:
    /// use [`MapDef::try_raw_for`], which says so.
    pub fn raw_for(&self, value: f64) -> (u32, bool) {
        self.try_raw_for(value).unwrap_or((0, true))
    }

    /// [`MapDef::raw_for`], refusing (with a reason) a value no stored number
    /// can show: not a number, or a formula that has no stored number for it, or
    /// one that would be stored as a number the formula itself shows as an
    /// error. After a write, [`MapDef::value_of`] of the raw number is what the
    /// cell shows.
    pub fn try_raw_for(&self, value: f64) -> Result<(u32, bool), String> {
        if !value.is_finite() {
            return Err(format!("{}: {value} is not a number that can be stored", self.name));
        }
        let (n, out) = match &self.formula {
            Some(f) => f.stored_for(value, self.domain()).map_err(|e| format!("{}: {e}", self.name))?,
            None => (self.stored_for(value), false),
        };
        if !n.is_finite() {
            return Err(format!("{}: {value} has no stored number", self.name));
        }
        // Rounding can land on a pole even when the inverse itself was finite.
        let (raw, clamped) = self.raw_for_stored(n);
        if !self.value_of(raw).is_finite() {
            return Err(format!("{}: {value} would be stored as a number the formula shows as an error", self.name));
        }
        Ok((raw, clamped || out))
    }

    /// The raw number for a stored number (no conversion), rounded and clamped.
    pub fn raw_for_stored(&self, n: f64) -> (u32, bool) {
        let plain = DataView { mode: self.storage, signed: self.signed, base: Base::Decimal, ..DataView::default() };
        match self.bits {
            Some(b) => {
                let (f, clamped) = crate::edit::raw_for_bits(&plain, Some(b), n);
                (b.extract(b.insert(0, f), self.storage, self.signed), clamped)
            }
            None => crate::edit::raw_for(&plain, n),
        }
    }

    /// The shown value of a raw number (as [`MapDef::field`] gives it), through
    /// the whole conversion: leading offset, factor (or reciprocal) and offset.
    pub fn value_of(&self, raw: u32) -> f64 {
        if let Some(f) = &self.formula {
            return f.shown(self.storage.number(raw, self.signed));
        }
        let n = self.storage.number(raw, self.signed) + self.pre_offset;
        if self.reciprocal { self.factor / n + self.offset } else { n * self.factor + self.offset }
    }

    /// The stored number (before rounding) that shows as `value`: the inverse
    /// of [`MapDef::value_of`]. Not finite where there is none (a reciprocal's
    /// own offset, or a formula with no way back).
    pub fn stored_for(&self, value: f64) -> f64 {
        if let Some(f) = &self.formula {
            return f.stored_for(value, self.domain()).map_or(f64::NAN, |(n, _)| n);
        }
        let n = if self.reciprocal { self.factor / (value - self.offset) } else { (value - self.offset) / self.factor };
        n - self.pre_offset
    }

    /// Whether the conversion is a plain factor and offset (no reciprocal, no
    /// formula): then [`MapDef::view`] is exact.
    pub fn is_linear(&self) -> bool {
        !self.reciprocal && self.formula.is_none()
    }

    /// The conversion as a formula of the stored number `x`.
    pub fn formula_text(&self) -> String {
        if let Some(f) = &self.formula {
            return f.to_shown().to_string();
        }
        let x = if self.pre_offset == 0.0 {
            "x".to_string()
        } else {
            format!("(x {} {})", if self.pre_offset < 0.0 { "−" } else { "+" }, self.pre_offset.abs())
        };
        let core = if self.reciprocal { format!("{} / {x}", self.factor) } else { format!("{x} × {}", self.factor) };
        if self.offset == 0.0 { core } else { format!("{core} {} {}", if self.offset < 0.0 { "−" } else { "+" }, self.offset.abs()) }
    }

    /// The shared table the map was given, when it names one.
    fn given_table(&self) -> Option<&ValueTable> {
        self.value_table.as_ref().and(self.table.0.as_deref())
    }

    /// The text a raw number is named by, if any (number-to-text): from the
    /// pack's table when the map names one (and was given it), otherwise from
    /// the map's own list. One lookup for both.
    pub fn text_of(&self, raw: u32) -> Option<std::borrow::Cow<'_, str>> {
        let n = self.storage.number(raw, self.signed);
        if let Some(t) = self.given_table() {
            return t.text_for(n).map(std::borrow::Cow::Owned);
        }
        if self.value_texts.is_empty() {
            return None;
        }
        self.value_texts.iter().find(|t| t.stored as f64 == n).map(|t| std::borrow::Cow::Borrowed(t.text.as_str()))
    }

    fn named_entry(&self, raw: u32) -> Option<&ValueEntry> {
        self.given_table()?.entry_for(self.storage.number(raw, self.signed))
    }

    /// The colour (red, green, blue) the map's shared table gives a raw number.
    pub fn colour_of(&self, raw: u32) -> Option<[u8; 3]> {
        self.named_entry(raw).and_then(ValueEntry::rgb)
    }

    /// What the map's shared table says about a raw number beyond its name.
    pub fn tooltip_of(&self, raw: u32) -> Option<String> {
        self.given_table()?.tooltip_for(self.storage.number(raw, self.signed))
    }

    /// The raw number a text names (case ignored), for typing it back.
    pub fn raw_for_text(&self, text: &str) -> Option<u32> {
        let t = text.trim();
        let stored = match self.given_table() {
            Some(table) => table.number_for(t)?,
            None => self.value_texts.iter().find(|v| v.text.trim().eq_ignore_ascii_case(t))?.stored as f64,
        };
        let (raw, clamped) = self.raw_for_stored(stored);
        (!clamped).then_some(raw)
    }

    /// Digits after the point a value is shown with.
    pub fn digits(&self) -> usize {
        match self.precision {
            Some(p) => p as usize,
            None if self.reciprocal || self.formula.is_some() => 3,
            None => self.view(Show::Current).digits(),
        }
    }

    /// The text for a raw value as it would be typed: its name if it has one.
    pub fn format_value(&self, raw: u32) -> String {
        if let Some(t) = self.text_of(raw) {
            return t.to_string();
        }
        self.format_number(raw)
    }

    /// The shown value as a number, never its name, through the whole
    /// conversion: what the map's own text for a copy or a typed entry is.
    pub fn format_number(&self, raw: u32) -> String {
        if self.is_linear() {
            return self.view(Show::Current).format_value(raw);
        }
        let v = self.value_of(raw);
        if v.is_finite() { format!("{v:.*}", self.digits()) } else { "–".into() }
    }

    /// A saved percentage view can display relative changes to unsigned
    /// counts without a unit. Edits and transfers still require a ratio unit.
    pub fn check_percentage_display(&self) -> Result<(), String> {
        if self.initial_show == Show::Percent
            && matches!(self.unit.trim(), "" | "-")
            && !self.signed
            && !self.storage.is_float()
            && self.is_linear()
            && self.pre_offset == 0.0
            && self.offset == 0.0
            && self.factor.is_finite()
            && self.factor > 0.0
            && self.value_texts.is_empty()
            && self.value_table.is_none()
        {
            return Ok(());
        }
        self.check_percentage()
    }

    /// A cell's text for `show`, into `out` (cleared first): as the map's
    /// [`DataView`] gives it, with names for named numbers and the reciprocal
    /// conversion applied.
    pub fn format_cell(&self, show: Show, raw: u32, original: u32, out: &mut String) {
        if show == Show::Percent && self.check_percentage_display().is_err() {
            out.clear();
            out.push('–');
            return;
        }
        let named =
            matches!(show, Show::Current | Show::Original) && self.text_of(if show == Show::Original { original } else { raw }).is_some();
        if self.is_linear() && !named {
            self.view(show).format_cell(raw, original, out);
            return;
        }
        out.clear();
        let (now, was) = (self.value_of(raw), self.value_of(original));
        match show {
            Show::Current => out.push_str(&self.format_value(raw)),
            Show::Original => out.push_str(&self.format_value(original)),
            Show::Difference => {
                let d = now - was;
                if d.is_finite() {
                    out.push_str(&format!("{d:+.*}", self.digits()));
                } else {
                    out.push('–');
                }
            }
            Show::Percent => {
                if now == was {
                    out.push_str("0%");
                } else if was == 0.0 || !now.is_finite() || !was.is_finite() {
                    out.push_str("new");
                } else {
                    let p = ((now - was) / was.abs() * 100.0).clamp(-99_999.0, 99_999.0);
                    out.push_str(&format!("{p:+.*}%", if p.abs() < 100.0 { 1 } else { 0 }));
                }
            }
        }
    }

    /// [`MapDef::format_cell`] as a map window's table writes it: a percentage
    /// change from nothing is "undef".
    pub fn shown_cell(&self, show: Show, raw: u32, original: u32, out: &mut String) {
        self.format_cell(show, raw, original, out);
        if show == Show::Percent && out == "new" {
            out.clear();
            out.push_str("undef");
        }
    }

    /// Characters a cell needs for `show`.
    pub fn cell_chars(&self, show: Show) -> usize {
        let mut n = self.view(show).cell_chars();
        if !self.is_linear() {
            n = n.max(8 + self.digits());
        }
        if matches!(show, Show::Current | Show::Original) {
            n = n.max(self.value_texts.iter().map(|t| t.text.chars().count()).max().unwrap_or(0));
            if let Some(t) = self.given_table() {
                n = n.max(t.max_chars());
            }
        }
        n
    }

    /// The number a cell shows for `show`, for colouring and plotting; `None`
    /// for NaN or an undefined percent.
    pub fn shown(&self, show: Show, raw: u32, original: u32) -> Option<f64> {
        let (now, was) = (self.value_of(raw), self.value_of(original));
        let v = match show {
            Show::Current => now,
            Show::Original => was,
            Show::Difference => now - was,
            Show::Percent if self.check_percentage_display().is_err() => return None,
            Show::Percent if was == 0.0 => return (now == 0.0).then_some(0.0),
            Show::Percent => (now - was) / was.abs() * 100.0,
        };
        v.is_finite().then_some(v)
    }
}

/// A conversion as the map stores it (see [`MapDef::value_of`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scaling {
    pub factor: f64,
    pub offset: f64,
    pub pre_offset: f64,
    pub reciprocal: bool,
}

/// Evaluate a formula of the stored number `x`, in the language of
/// `crate::expr` (the one expression implementation). The multiplication,
/// division and minus signs of a text editor are taken as `* / -`. The result
/// may not be finite.
pub fn eval_formula(expr: &str, x: f64) -> Result<f64, String> {
    crate::expr::Expr::parse(&crate::expr::typed(expr), crate::expr::Var::X).map(|e| e.eval(x))
}

/// The conversion a formula of the stored number `x` comes to (the f(x)
/// tool): a straight line `x × factor + offset`, or a reciprocal
/// `factor / (x + leading offset) + offset`. Any other formula is refused, as
/// it could not be typed back into a cell.
pub fn scaling_from_formula(expr: &str) -> Result<Scaling, String> {
    let parsed = crate::expr::Expr::parse(&crate::expr::typed(expr), crate::expr::Var::X)?;
    let Some(s) = parsed.scaling() else {
        return Err("only a straight line (x × a + b) or a reciprocal (a / (x + b) + c) can be used here".into());
    };
    if s.factor == 0.0 {
        return Err("the formula does not depend on x".into());
    }
    Ok(s)
}

/// `v` to 12 significant digits, so a fitted 0.7500000000000001 is 0.75.
pub(crate) fn tidy(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let t: f64 = format!("{v:.11e}").parse().unwrap_or(v);
    if t.abs() < 1e-9 { 0.0 } else { t }
}

/// Fit factor / (stored + pre_offset) + offset. Require a single finite
/// branch over the supplied interval and check the inverse as well as the fit.
pub fn reciprocal_from_points(mut examples: [(f64, f64); 3]) -> Result<Scaling, String> {
    if examples.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err("All three pairs must be finite numbers.".into());
    }
    examples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [(a, u), (b, v), (c, w)] = examples;
    if a == b || b == c || !((u < v && v < w) || (u > v && v > w)) {
        return Err("Use distinct stored numbers and values that consistently rise or fall.".into());
    }
    // The adjacent secant slopes have ratio (c + p) / (a + p).
    let left = (v - u) / (b - a);
    let right = (w - v) / (c - b);
    if (left - right).abs() <= 64.0 * f64::EPSILON * left.abs().max(right.abs()) {
        return Err("The points lie on a straight line. Use the two-point scale.".into());
    }
    let pre_offset = right * (c - a) / (left - right) - a;
    let factor = -left * (a + pre_offset) * (b + pre_offset);
    let offset = u - factor / (a + pre_offset);
    let close = |got: f64, expected: f64| got.is_finite() && (got - expected).abs() <= 1e-9 * expected.abs().max(1.);
    if factor == 0.0
        || ![factor, pre_offset, offset].iter().all(|n| n.is_finite())
        || (a..=c).contains(&-pre_offset)
        || examples.iter().any(|&(x, y)| !close(factor / (x + pre_offset) + offset, y) || !close(factor / (y - offset) - pre_offset, x))
    {
        return Err("These points do not give a stable, reversible reciprocal conversion.".into());
    }
    Ok(Scaling { factor, offset, pre_offset, reciprocal: true })
}
