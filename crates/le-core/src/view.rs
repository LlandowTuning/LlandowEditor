//! How cells are shown: the state behind the shared data-view controls
//! (SPEC3 HEX-2, HEX-5). The hex view and, later, every map view hold one
//! `DataView` each and use the same formatting and parsing, so a value reads
//! and is typed the same way everywhere.
//!
//! Everything here is display. Bytes are only ever changed through
//! [`DataView::parse`], and typing back the text a cell already shows gives
//! back exactly the bytes it had.

use std::fmt::Write;

use crate::DataMode;

/// Number base for integer cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Binary,
    Decimal,
    Hex,
}

impl Base {
    pub fn label(self) -> &'static str {
        match self {
            Base::Binary => "Bin",
            Base::Decimal => "Dec",
            Base::Hex => "Hex",
        }
    }
}

/// What a cell shows instead of its current value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Show {
    #[default]
    Current,
    /// The baseline's value.
    Original,
    /// Current minus original.
    Difference,
    /// Change from the original, in percent.
    Percent,
}

impl Show {
    pub(crate) fn is_current(&self) -> bool {
        *self == Self::Current
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataView {
    pub mode: DataMode,
    pub signed: bool,
    pub base: Base,
    pub show: Show,
    /// Shown value = number × factor + offset (decimal only).
    pub factor: f64,
    pub offset: f64,
    /// Digits after the point; `None` chooses from the factor and offset.
    pub precision: Option<u8>,
    pub unit: String,
    /// Show the stored number even when a factor or offset is set.
    pub ignore_factor: bool,
    /// When the width changes, change the column count so a row keeps its bytes.
    pub rescale_columns: bool,
    /// The byte order last chosen, kept while 8-bit (which has none) is shown, so
    /// going back to 16 or 32 bits comes back in it.
    pub prefer_hilo: bool,
}

impl Default for DataView {
    fn default() -> Self {
        Self {
            mode: DataMode::U8,
            signed: false,
            base: Base::Hex,
            show: Show::Current,
            factor: 1.0,
            offset: 0.0,
            precision: None,
            unit: String::new(),
            ignore_factor: false,
            rescale_columns: false,
            prefer_hilo: true,
        }
    }
}

/// Digits after the point that write `x` out, up to six.
fn decimals(x: f64) -> usize {
    let x = x.abs();
    let mut d = 0;
    while d < 6 && ((x * 10f64.powi(d)).round() - x * 10f64.powi(d)).abs() > 1e-9 {
        d += 1;
    }
    d as usize
}

impl DataView {
    /// The byte order to use for a cell width: the mode's own, or the remembered one in 8-bit.
    pub fn hilo(&self) -> bool {
        if self.mode.width() > 1 { self.mode.is_hilo() } else { self.prefer_hilo }
    }

    /// A factor or offset other than 1 and 0 is set and not ignored.
    pub fn scaled(&self) -> bool {
        !self.ignore_factor && (self.factor != 1.0 || self.offset != 0.0)
    }

    /// Cells are shown as decimal numbers: always for floats in decimal base,
    /// and whenever a factor or offset applies.
    fn decimal(&self) -> bool {
        self.base == Base::Decimal || self.scaled()
    }

    /// Hex digit typing is meaningful: 8-bit hex showing the current bytes.
    pub fn is_plain_hex8(&self) -> bool {
        self.mode == DataMode::U8 && self.base == Base::Hex && self.show == Show::Current && !self.scaled() && !self.signed
    }

    /// Digits after the point when shown in decimal.
    pub fn digits(&self) -> usize {
        if let Some(p) = self.precision {
            return p as usize;
        }
        if self.scaled() {
            // Enough to show one step of the factor (0.01 → 2, 0.75 → 2, 2 → 0)
            // from where the offset puts zero (0.5 → 1).
            return decimals(self.factor).max(decimals(self.offset));
        }
        if self.mode.is_float() { 3 } else { 0 }
    }

    /// The value a raw cell stands for, with the factor and offset applied.
    pub fn value(&self, raw: u32) -> f64 {
        let n = self.mode.number(raw, self.signed);
        if self.scaled() { n * self.factor + self.offset } else { n }
    }

    /// The cell's text for the current `show` setting, into `out` (cleared first).
    pub fn format_cell(&self, raw: u32, original: u32, out: &mut String) {
        out.clear();
        match self.show {
            Show::Current => self.write_value(raw, out),
            Show::Original => self.write_value(original, out),
            Show::Difference => {
                let d = self.value(raw) - self.value(original);
                if self.decimal() || self.mode.is_float() {
                    write_decimal(out, d, self.digits(), true);
                } else {
                    let d = d as i64;
                    let sign = if d < 0 {
                        "-"
                    } else if d > 0 {
                        "+"
                    } else {
                        ""
                    };
                    out.push_str(sign);
                    write_int(out, d.unsigned_abs(), self.base, 0);
                }
            }
            Show::Percent => {
                let (now, was) = (self.value(raw), self.value(original));
                if now == was {
                    out.push_str("0%");
                } else if was == 0.0 || !now.is_finite() || !was.is_finite() {
                    out.push_str("new");
                } else {
                    let p = ((now - was) / was.abs() * 100.0).clamp(-99_999.0, 99_999.0);
                    write_decimal(out, p, if p.abs() < 100.0 { 1 } else { 0 }, true);
                    out.push('%');
                }
            }
        }
    }

    /// The text for a value as it would be typed: no difference or percent.
    pub fn format_value(&self, raw: u32) -> String {
        let mut s = String::new();
        self.write_value(raw, &mut s);
        s
    }

    fn write_value(&self, raw: u32, out: &mut String) {
        if self.decimal() {
            let v = self.value(raw);
            if !self.mode.is_float() && !self.scaled() {
                let _ = write!(out, "{}", v as i64);
            } else {
                write_decimal(out, v, self.digits(), false);
            }
            return;
        }
        // Hex and binary show the stored number; a signed one gets a minus sign.
        let pad = match self.base {
            Base::Hex => self.mode.hex_digits(),
            _ => self.mode.width() * 8,
        };
        let n = self.mode.number(raw, self.signed && !self.mode.is_float());
        if self.mode.is_float() || n >= 0.0 {
            write_int(out, if self.mode.is_float() { raw as u64 } else { n as u64 }, self.base, pad);
        } else {
            out.push('-');
            write_int(out, (-n) as u64, self.base, pad);
        }
    }

    /// Characters a cell needs, so columns line up. Longer texts (a huge
    /// percentage, an unusual float) are drawn clipped to this width.
    pub fn cell_chars(&self) -> usize {
        let minus = usize::from(self.signed);
        let value_chars = if self.decimal() {
            if self.mode.is_float() {
                12
            } else {
                let (lo, hi) = self.mode.int_range(self.signed);
                let lo = self.format_value(lo as u32 & mask(self.mode));
                let hi = self.format_value(hi as u32);
                lo.len().max(hi.len())
            }
        } else {
            match self.base {
                Base::Hex => self.mode.hex_digits() + minus,
                _ => self.mode.width() * 8 + minus,
            }
        };
        match self.show {
            Show::Current | Show::Original => value_chars,
            Show::Difference => value_chars + 1,
            Show::Percent => 7,
        }
    }

    /// Read a typed value and return the raw cell for it.
    ///
    /// `current` is the cell's raw value now: typing back exactly what the cell
    /// shows returns it unchanged, even where rounding would pick a neighbour.
    pub fn parse(&self, text: &str, current: u32) -> Result<u32, String> {
        self.parse_value(text, Some(current))
    }

    /// Clipboard values specify a number independently of the destination's
    /// current value, even if both round to the same display text.
    pub fn parse_exact(&self, text: &str) -> Result<u32, String> {
        self.parse_value(text, None)
    }

    /// A number typed as this view shows them (base, sign, factor), whether or
    /// not a cell could hold it: an amount to add can be negative.
    pub fn parse_number(&self, text: &str) -> Result<f64, String> {
        let t = text.trim();
        let bad = |kind: &str| format!("\"{t}\" is not a {kind}number");
        if self.decimal() {
            return t.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| bad(""));
        }
        if self.mode.is_float() {
            return Err("show floats as decimal to calculate with them".into());
        }
        let (sign, digits) = match t.strip_prefix('-') {
            Some(rest) => (-1.0, rest.trim_start()),
            None => (1.0, t.strip_prefix('+').unwrap_or(t)),
        };
        let (radix, kind, digits) = match self.base {
            Base::Hex => {
                let digits = ["0x", "0X", "$"].iter().find_map(|p| digits.strip_prefix(p)).unwrap_or(digits);
                (16, "hex ", digits)
            }
            _ => (2, "binary ", digits.strip_prefix("0b").unwrap_or(digits)),
        };
        // from_str_radix takes a sign of its own, which would allow two.
        if digits.starts_with(['+', '-']) {
            return Err(bad(kind));
        }
        u32::from_str_radix(digits, radix).map(|n| sign * f64::from(n)).map_err(|_| bad(kind))
    }

    fn parse_value(&self, text: &str, current: Option<u32>) -> Result<u32, String> {
        let t = text.trim();
        if t.is_empty() {
            return Err("type a value".into());
        }
        if self.show == Show::Difference || self.show == Show::Percent {
            return Err("turn off difference or percent to type a value".into());
        }
        if let Some(current) = current
            && t == self.format_value(current)
        {
            return Ok(current);
        }
        if self.decimal() {
            let v: f64 = t.replace(',', ".").parse().map_err(|_| format!("\"{t}\" is not a number"))?;
            let n = if self.scaled() {
                if self.factor == 0.0 {
                    return Err("the factor is 0, so no value can be typed".into());
                }
                (v - self.offset) / self.factor
            } else {
                v
            };
            if self.mode.is_float() {
                let f = n as f32;
                if n.is_finite() && !f.is_finite() {
                    return Err("too large for a float".into());
                }
                return Ok(f.to_bits());
            }
            return self.int_to_raw(n.round(), t);
        }
        let (neg, digits) = match t.strip_prefix('-') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, t),
        };
        let digits = match self.base {
            Base::Hex => {
                digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")).or_else(|| digits.strip_prefix('$')).unwrap_or(digits)
            }
            _ => digits.strip_prefix("0b").unwrap_or(digits),
        };
        let radix = if self.base == Base::Hex { 16 } else { 2 };
        let n = u64::from_str_radix(digits, radix)
            .map_err(|_| format!("\"{t}\" is not a {} number", if radix == 16 { "hex" } else { "binary" }))?;
        if self.mode.is_float() {
            if neg || n > u32::MAX as u64 {
                return Err("a float's bits are 8 hex digits".into());
            }
            return Ok(n as u32);
        }
        self.int_to_raw(if neg { -(n as f64) } else { n as f64 }, t)
    }

    fn int_to_raw(&self, n: f64, typed: &str) -> Result<u32, String> {
        let (lo, hi) = self.mode.int_range(self.signed);
        if !(lo as f64..=hi as f64).contains(&n) {
            // A limit rounded to the number just refused would contradict the
            // message, so that one is written with the decimals it needs.
            let number = typed.replace(',', ".").parse::<f64>().ok();
            let limit = |raw: u32| {
                let shown = self.format_value(raw);
                if self.decimal() && number.is_some() && shown.parse().ok() == number {
                    let exact = self.value(raw);
                    // Twelve figures drop the noise of the factor's arithmetic.
                    format!("{exact:.11e}").parse().unwrap_or(exact).to_string()
                } else {
                    shown
                }
            };
            return Err(format!("{typed} is outside {} to {}", limit(lo as u32 & mask(self.mode)), limit(hi as u32)));
        }
        Ok((n as i64) as u32 & mask(self.mode))
    }
}

fn mask(mode: DataMode) -> u32 {
    if mode.width() == 4 { u32::MAX } else { (1u32 << (mode.width() * 8)) - 1 }
}

fn write_int(out: &mut String, n: u64, base: Base, pad: usize) {
    let _ = match base {
        Base::Hex => write!(out, "{n:0pad$X}"),
        Base::Binary => write!(out, "{n:0pad$b}"),
        Base::Decimal => write!(out, "{n}"),
    };
}

fn write_decimal(out: &mut String, v: f64, digits: usize, signed: bool) {
    if v.is_nan() {
        out.push_str("NaN");
    } else if v.is_infinite() {
        out.push_str(if v > 0.0 { "inf" } else { "-inf" });
    } else if v != 0.0 && (v.abs() >= 1e9 || v.abs() < 10f64.powi(-(digits as i32)) / 2.0) {
        // Too large or too small to show with fixed decimals.
        let _ = if signed && v > 0.0 { write!(out, "+{v:.2e}") } else { write!(out, "{v:.2e}") };
    } else {
        // No "-0.00" for a value that rounds to zero.
        let v = if (v * 10f64.powi(digits as i32)).round() == 0.0 { 0.0 } else { v };
        let _ = if signed && v > 0.0 { write!(out, "+{v:.digits$}") } else { write!(out, "{v:.digits$}") };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    fn view(mode: DataMode, base: Base, signed: bool) -> DataView {
        DataView { mode, base, signed, ..DataView::default() }
    }

    #[test]
    fn a_number_is_read_as_the_view_shows_them_and_may_be_negative() {
        let decimal = view(DataMode::U8, Base::Decimal, false);
        assert_eq!(decimal.parse_number(" -2,5 "), Ok(-2.5));
        assert!(decimal.parse_number("1e999").is_err() && decimal.parse_number("").is_err());
        let hex = view(DataMode::U16HiLo, Base::Hex, false);
        for (text, value) in [("10", 16.0), ("-0x10", -16.0), ("+$FF", 255.0), ("- 1", -1.0)] {
            assert_eq!(hex.parse_number(text), Ok(value), "{text}");
        }
        for text in ["--1", "-+1", "0x", "G", "1.5"] {
            assert!(hex.parse_number(text).unwrap_err().contains("not a hex number"), "{text}");
        }
        let binary = view(DataMode::U8, Base::Binary, false);
        assert_eq!(binary.parse_number("-0b101"), Ok(-5.0));
        assert!(binary.parse_number("2").unwrap_err().contains("not a binary number"));
        // A scaled view shows decimals whatever its base.
        let scaled = DataView { factor: 0.5, ..hex.clone() };
        assert_eq!(scaled.parse_number("10"), Ok(10.0));
        let float = view(DataMode::F32HiLo, Base::Hex, false);
        assert!(float.parse_number("1").unwrap_err().contains("decimal"));
    }

    fn text(v: &DataView, raw: u32) -> String {
        let mut s = String::new();
        v.format_cell(raw, raw, &mut s);
        s
    }

    const MODES: [DataMode; 7] =
        [DataMode::U8, DataMode::U16HiLo, DataMode::U16LoHi, DataMode::U32HiLo, DataMode::U32LoHi, DataMode::F32HiLo, DataMode::F32LoHi];

    #[test]
    fn the_same_bytes_read_correctly_in_every_mode() {
        let bytes = [0xFF, 0x38, 0x40, 0x49, 0x0F, 0xDB];
        let read = |mode, base, signed, at| text(&view(mode, base, signed), decode(&bytes, at, mode).unwrap());
        assert_eq!(read(DataMode::U8, Base::Hex, false, 0), "FF");
        assert_eq!(read(DataMode::U8, Base::Decimal, false, 0), "255");
        assert_eq!(read(DataMode::U8, Base::Decimal, true, 0), "-1");
        assert_eq!(read(DataMode::U8, Base::Hex, true, 0), "-01");
        assert_eq!(read(DataMode::U8, Base::Binary, false, 1), "00111000");
        assert_eq!(read(DataMode::U16HiLo, Base::Hex, false, 0), "FF38");
        assert_eq!(read(DataMode::U16LoHi, Base::Hex, false, 0), "38FF");
        assert_eq!(read(DataMode::U16HiLo, Base::Decimal, false, 0), "65336");
        assert_eq!(read(DataMode::U16HiLo, Base::Decimal, true, 0), "-200");
        assert_eq!(read(DataMode::U32HiLo, Base::Hex, false, 2), "40490FDB");
        assert_eq!(read(DataMode::U32LoHi, Base::Decimal, false, 2), "3675212096");
        assert_eq!(read(DataMode::F32HiLo, Base::Decimal, false, 2), "3.142");
        assert_eq!(read(DataMode::F32HiLo, Base::Hex, false, 2), "40490FDB", "hex shows a float's bits");
    }

    #[test]
    fn factor_offset_and_precision() {
        let mut v = view(DataMode::U16HiLo, Base::Decimal, false);
        v.factor = 0.01;
        assert_eq!(text(&v, 12345), "123.45");
        v.offset = -40.0;
        assert_eq!(text(&v, 12345), "83.45");
        v.precision = Some(0);
        assert_eq!(text(&v, 12345), "83");
        v.precision = None;
        v.factor = 0.75;
        assert_eq!(v.digits(), 2);
        v.ignore_factor = true;
        assert_eq!(text(&v, 12345), "12345");
        // A factor makes hex show the decimal value: hex of 83.45 means nothing.
        v.ignore_factor = false;
        v.offset = 0.0;
        v.base = Base::Hex;
        assert_eq!(text(&v, 4), "3.00");
    }

    #[test]
    fn an_offset_gets_the_decimals_it_needs() {
        let mut v = view(DataMode::U8, Base::Decimal, false);
        v.offset = 0.5;
        assert_eq!((text(&v, 99), text(&v, 100)), ("99.5".into(), "100.5".into()));
        v.factor = 2.0;
        assert_eq!(text(&v, 4), "8.5");
        // The finer of the two decides.
        v.factor = 0.01;
        assert_eq!(text(&v, 1), "0.51");
        v.factor = 1.0;
        v.offset = -40.0;
        assert_eq!(text(&v, 99), "59");
    }

    #[test]
    fn original_difference_and_percent() {
        let mut v = view(DataMode::U8, Base::Decimal, false);
        let mut s = String::new();
        v.show = Show::Original;
        v.format_cell(120, 100, &mut s);
        assert_eq!(s, "100");
        v.show = Show::Difference;
        v.format_cell(120, 100, &mut s);
        assert_eq!(s, "+20");
        v.format_cell(90, 100, &mut s);
        assert_eq!(s, "-10");
        v.base = Base::Hex;
        v.format_cell(0x90, 0x80, &mut s);
        assert_eq!(s, "+10");
        v.show = Show::Percent;
        v.format_cell(150, 100, &mut s);
        assert_eq!(s, "+50.0%");
        v.format_cell(100, 100, &mut s);
        assert_eq!(s, "0%");
        v.format_cell(5, 0, &mut s);
        assert_eq!(s, "new");
        v.format_cell(255, 1, &mut s);
        assert_eq!(s, "+25400%");
        assert!(s.len() <= v.cell_chars());
    }

    #[test]
    fn typing_back_what_a_cell_shows_keeps_its_bytes_in_every_mode() {
        // Every cell of a varied buffer, in every mode, base and sign, with and
        // without a factor: format, parse, and the raw value is unchanged.
        let bytes: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for mode in MODES {
            for base in [Base::Binary, Base::Decimal, Base::Hex] {
                for signed in [false, true] {
                    for factor in [1.0, 0.01, 0.75, -3.0] {
                        let v = DataView { factor, ..view(mode, base, signed) };
                        for at in (0..bytes.len() - 4).step_by(3) {
                            let raw = decode(&bytes, at, mode).unwrap();
                            let shown = v.format_value(raw);
                            assert_eq!(v.parse(&shown, raw), Ok(raw), "{mode:?} {base:?} signed={signed} factor={factor}: {shown}");
                            // And from a different cell too, where the shortcut does not apply,
                            // unless rounding to the shown precision makes two values look alike.
                            if factor == 1.0 && !mode.is_float() || base != Base::Decimal && !v.scaled() {
                                assert_eq!(v.parse(&shown, raw ^ 1), Ok(raw), "{mode:?} {base:?} signed={signed}: {shown}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn typed_values_are_checked_and_encoded() {
        let mut v = view(DataMode::U16HiLo, Base::Decimal, true);
        assert_eq!(v.parse("-2", 0), Ok(0xFFFE));
        assert!(v.parse("40000", 0).unwrap_err().contains("-32768 to 32767"));
        assert!(v.parse("abc", 0).is_err());
        v.factor = 0.1;
        assert_eq!(v.parse("12.3", 0), Ok(123));
        assert_eq!(v.parse("12,3", 0), Ok(123), "a decimal comma is accepted");
        v.factor = 0.0;
        assert!(v.parse("1", 0).is_err());
        let v = view(DataMode::U8, Base::Hex, false);
        assert_eq!(v.parse("0x7f", 0), Ok(0x7F));
        assert!(v.parse("100", 0).unwrap_err().contains("00 to FF"));
        let v = view(DataMode::F32LoHi, Base::Decimal, false);
        assert_eq!(v.parse("1.5", 0), Ok(1.5f32.to_bits()));
        assert!(v.parse("1e300", 0).is_err());
        let v = DataView { show: Show::Difference, ..view(DataMode::U8, Base::Hex, false) };
        assert!(v.parse("10", 0).is_err());
    }

    #[test]
    fn cells_fit_their_width() {
        for mode in MODES {
            for base in [Base::Binary, Base::Decimal, Base::Hex] {
                for signed in [false, true] {
                    let v = view(mode, base, signed);
                    let w = v.cell_chars();
                    for raw in [0, 1, 0x7F, 0x80, 0xFF, 0x8000, 0xFFFF, 0x8000_0000, 0xFFFF_FFFF, 0x4049_0FDB] {
                        let raw = raw & mask(mode);
                        let t = text(&v, raw);
                        if !mode.is_float() {
                            assert!(t.len() <= w, "{mode:?} {base:?} signed={signed}: {t} wider than {w}");
                        }
                    }
                }
            }
        }
    }
}
