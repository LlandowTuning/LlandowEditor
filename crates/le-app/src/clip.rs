//! Copy and paste of cells (SPEC3 HEX-14): tab-separated values
//! in the view's units (Excel and Calc read them), a C array, or hex bytes.
//!
//! - **TSV** keeps the hex view's rows and columns: one line per row, one field
//!   per cell from the leftmost selected column, empty fields for cells not
//!   selected. Pasting puts the block at the cursor, row under row; an empty
//!   field leaves its cell as it is. Values are typed as the view shows them
//!   (base, sign, factor), so they read back exactly.
//! - **C array** is the cells in order, as `uint8_t`/`uint16_t`/`uint32_t`
//!   (signed: `int…_t`) or `float`, eight to a line. Pasting writes the values
//!   one cell after another from the cursor.
//! - **Hex** is the selected bytes in file order, sixteen to a line. Pasting
//!   writes the bytes from the cursor.

use std::ops::Range;

use le_core::edit::{Patch, Proposal};
use le_core::maps::paste::Mode;
use le_core::selection::Layout;
use le_core::view::{DataView, Show};
use le_core::{DataMode, Image};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClipFormat {
    #[default]
    Tsv,
    CArray,
    Hex,
}

impl ClipFormat {
    pub const ALL: [ClipFormat; 3] = [ClipFormat::Tsv, ClipFormat::CArray, ClipFormat::Hex];

    pub fn label(self) -> &'static str {
        match self {
            ClipFormat::Tsv => "Tab-separated values",
            ClipFormat::CArray => "C array",
            ClipFormat::Hex => "Hex bytes",
        }
    }
}

/// Every cell start in `ranges` (which hold whole cells).
fn cells(ranges: &[Range<usize>], w: usize) -> impl Iterator<Item = usize> + '_ {
    ranges.iter().flat_map(move |r| (r.start..r.end).step_by(w).filter(move |&o| o + w <= r.end))
}

/// The selected cells as text.
pub fn copy(data: &[u8], ranges: &[Range<usize>], layout: &Layout, view: &DataView, format: ClipFormat) -> String {
    let w = view.mode.width();
    match format {
        ClipFormat::Tsv => {
            // (row, column, text), in offset order, so rows come out in order.
            let all: Vec<(usize, usize, String)> = cells(ranges, w)
                .filter_map(|o| {
                    let raw = le_core::decode(data, o, view.mode)?;
                    let (r, c) = layout.row_col(o);
                    Some((r, c, tsv_value(raw, view)))
                })
                .collect();
            let Some(c_min) = all.iter().map(|(_, c, _)| *c).min() else { return String::new() };
            tsv(c_min, &all)
        }
        ClipFormat::CArray => {
            let values: Vec<String> =
                cells(ranges, w).filter_map(|o| le_core::decode(data, o, view.mode)).map(|raw| c_value(raw, view)).collect();
            let ty = c_type(view);
            let mut out = format!("const {ty} data[{}] = {{\n", values.len());
            for line in values.chunks(8) {
                out.push_str("    ");
                out.push_str(&line.join(", "));
                out.push_str(",\n");
            }
            out.push_str("};\n");
            out
        }
        ClipFormat::Hex => {
            let bytes: Vec<u8> = ranges.iter().flat_map(|r| data[r.start.min(data.len())..r.end.min(data.len())].iter().copied()).collect();
            bytes.chunks(16).map(|l| l.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
        }
    }
}

/// One line per row from the first selected row, fields from column `c_min`,
/// empty where nothing is selected.
fn tsv(c_min: usize, all: &[(usize, usize, String)]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let first = all[0].0;
    let mut i = 0;
    while i < all.len() {
        let r = all[i].0;
        while lines.len() < r - first {
            lines.push(String::new());
        }
        let mut fields: Vec<&str> = Vec::new();
        while i < all.len() && all[i].0 == r {
            let (_, c, text) = &all[i];
            while fields.len() < c - c_min {
                fields.push("");
            }
            fields.push(text);
            i += 1;
        }
        lines.push(fields.join("\t"));
    }
    lines.join("\n")
}

/// Use display precision when it preserves the number. Otherwise supply
/// enough digits for the clipboard value to survive a round trip.
fn tsv_value(raw: u32, view: &DataView) -> String {
    if view.scaled() {
        let value = view.value(raw);
        let shown = view.format_value(raw);
        if shown.parse::<f64>().ok() == Some(value) { shown } else { value.to_string() }
    } else if view.mode.is_float() && view.base == le_core::view::Base::Decimal {
        format!("{}", f32::from_bits(raw))
    } else {
        view.format_value(raw)
    }
}

fn c_type(view: &DataView) -> &'static str {
    match (view.mode.width(), view.mode.is_float(), view.signed) {
        (_, true, _) => "float",
        (1, _, false) => "uint8_t",
        (1, _, true) => "int8_t",
        (2, _, false) => "uint16_t",
        (2, _, true) => "int16_t",
        (_, _, false) => "uint32_t",
        (_, _, true) => "int32_t",
    }
}

fn c_value(raw: u32, view: &DataView) -> String {
    let mode = view.mode;
    if mode.is_float() {
        let f = f32::from_bits(raw);
        return if f.is_nan() {
            "NAN".into()
        } else if f.is_infinite() {
            if f > 0.0 { "INFINITY".into() } else { "-INFINITY".into() }
        } else {
            // `{:?}` keeps enough digits to read back the same float.
            format!("{f:?}f")
        };
    }
    if view.signed { format!("{}", mode.number(raw, true) as i64) } else { format!("0x{raw:0w$X}", w = mode.hex_digits()) }
}

/// Guess what a clipboard text is.
pub fn detect(text: &str) -> ClipFormat {
    if text.contains('{') {
        return ClipFormat::CArray;
    }
    if text.contains('\t') {
        return ClipFormat::Tsv;
    }
    // A copied column has no tabs. Even "10\n20" is two rows of cells
    // unless the user explicitly asks to read it as consecutive hex bytes.
    let hex_pairs = |t: &str| {
        let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
        !t.is_empty() && t.len().is_multiple_of(2) && t.bytes().all(|b| b.is_ascii_hexdigit())
    };
    let mut multiple = false;
    for line in text.lines() {
        let tokens = line.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty());
        for (i, token) in tokens.enumerate() {
            if !hex_pairs(token) {
                return ClipFormat::Tsv;
            }
            multiple |= i > 0;
        }
    }
    if multiple { ClipFormat::Hex } else { ClipFormat::Tsv }
}

/// What a paste would write: whole cells, in offset order.
#[derive(Clone, Debug, PartialEq)]
pub struct Pasted {
    pub format: ClipFormat,
    /// (offset, bytes) for each cell (hex: each byte).
    pub writes: Vec<(usize, Vec<u8>)>,
    /// Rows and columns of a TSV block (1 × n otherwise).
    pub rows: usize,
    pub columns: usize,
}

impl Pasted {
    /// The bytes from the first to the last written.
    pub fn span(&self) -> Option<Range<usize>> {
        let first = self.writes.first()?.0;
        let last = self.writes.iter().map(|(o, b)| o + b.len()).max()?;
        Some(first..last)
    }

    pub fn bytes(&self) -> usize {
        self.writes.iter().map(|(_, b)| b.len()).sum()
    }

    /// As one undoable change: the runs whose bytes differ.
    pub fn proposal(&self, image: &Image) -> Proposal {
        let data = image.data();
        let mut patches: Vec<Patch> = Vec::new();
        let mut cells = 0;
        for (o, after) in &self.writes {
            let before = &data[*o..*o + after.len()];
            if before == after.as_slice() {
                continue;
            }
            cells += 1;
            match patches.last_mut() {
                Some(p) if p.offset + p.after.len() == *o => {
                    p.before.extend_from_slice(before);
                    p.after.extend_from_slice(after);
                }
                _ => patches.push(Patch { offset: *o, before: before.to_vec(), after: after.clone() }),
            }
        }
        Proposal { label: format!("Paste ({})", self.format.label().to_lowercase()), patches, cells, clamped: 0, merge_key: None }
    }
}

/// Read `text` as `format` and place it at `at`. Nothing is written past the
/// file's end or past the end of a row: such a paste is refused whole.
pub fn parse(text: &str, format: ClipFormat, at: usize, layout: &Layout, view: &DataView, data: &[u8]) -> Result<Pasted, String> {
    let w = view.mode.width();
    let len = data.len();
    let mut writes = Vec::new();
    let mut rows = 1;
    let columns;
    let encode = |raw: u32| {
        let mut b = [0u8; 4];
        view.mode.encode(raw, &mut b[..w]);
        b[..w].to_vec()
    };
    match format {
        ClipFormat::Tsv => {
            (rows, columns) = place_tsv(text, at, layout, w, len, |o, f| {
                writes.push((o, encode(view.parse_exact(f)?)));
                Ok(())
            })?;
        }
        ClipFormat::CArray => {
            let body = match (text.find('{'), text.rfind('}')) {
                (Some(a), Some(b)) if a < b => &text[a + 1..b],
                (Some(a), None) => &text[a + 1..],
                _ => text,
            };
            let body = strip_comments(body);
            let tokens: Vec<&str> = body.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).collect();
            if tokens.is_empty() {
                return Err("no values between { and }".into());
            }
            if at + tokens.len() * w > len {
                return Err(format!(
                    "{} values of {w} byte{} from {at:X} run past the end of the file",
                    tokens.len(),
                    if w == 1 { "" } else { "s" }
                ));
            }
            for (i, t) in tokens.iter().enumerate() {
                let raw = c_literal(t, view.mode).map_err(|e| format!("value {} (\"{t}\"): {e}", i + 1))?;
                writes.push((at + i * w, encode(raw)));
            }
            columns = tokens.len();
        }
        ClipFormat::Hex => {
            let mut bytes = Vec::new();
            for t in text.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()) {
                let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
                if t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("\"{t}\" is not whole hex bytes"));
                }
                for i in (0..t.len()).step_by(2) {
                    bytes.push(u8::from_str_radix(&t[i..i + 2], 16).expect("checked"));
                }
            }
            if bytes.is_empty() {
                return Err("no hex bytes to paste".into());
            }
            if at + bytes.len() > len {
                return Err(format!("{} bytes from {at:X} run past the end of the file", bytes.len()));
            }
            columns = bytes.len();
            writes = bytes.into_iter().enumerate().map(|(i, b)| (at + i, vec![b])).collect();
        }
    }
    if writes.is_empty() {
        return Err("nothing to paste".into());
    }
    writes.sort_by_key(|(o, _)| *o);
    Ok(Pasted { format, writes, rows, columns })
}

/// Hand each filled field of a tab-separated block, with the offset of the cell
/// it lands on, to `cell`. Gives the rows and columns of the block.
fn place_tsv(
    text: &str,
    at: usize,
    layout: &Layout,
    w: usize,
    len: usize,
    mut cell: impl FnMut(usize, &str) -> Result<(), String>,
) -> Result<(usize, usize), String> {
    let text = text.trim_end_matches(['\n', '\r']);
    let (r0, c0) = layout.row_col(at);
    let cols = layout.columns();
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let mut columns = 0;
    for (i, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        columns = columns.max(fields.len());
        if c0 + fields.len() > cols {
            return Err(format!(
                "row {} has {} values but only {} fit from the cursor to the end of the row; move the cursor left or show more columns (M)",
                i + 1,
                fields.len(),
                cols - c0
            ));
        }
        for (j, f) in fields.iter().enumerate() {
            if f.trim().is_empty() {
                continue;
            }
            let o = ((r0 + i) * layout.bytes_per_row + (c0 + j) * w) as i64 - layout.pad as i64;
            if o < 0 || o as usize + w > len {
                return Err(format!("row {}, value {} would land outside the file", i + 1, j + 1));
            }
            cell(o as usize, f).map_err(|e| format!("row {}, value {} (\"{}\"): {e}", i + 1, j + 1, f.trim()))?;
        }
    }
    Ok((lines.len(), columns))
}

/// Read tab-separated `text` and combine each value with the cell it lands on
/// as `mode` says. Percentages are decimal whatever the view's base. A result
/// the cell cannot hold refuses the paste, as a pasted value would. No writes
/// at all is a result here: no cell may be higher, or lower.
pub fn parse_special(text: &str, mode: Mode, at: usize, layout: &Layout, view: &DataView, image: &Image) -> Result<Pasted, String> {
    if mode == Mode::Replace {
        return parse(text, ClipFormat::Tsv, at, layout, view, image.data());
    }
    if matches!(view.show, Show::Difference | Show::Percent) {
        return Err("turn off difference or percent to change values".into());
    }
    // Every shown value is the offset then, and none can be worked back to a stored number.
    if view.scaled() && view.factor == 0.0 {
        return Err("the factor is 0, so no value can be pasted".into());
    }
    let w = view.mode.width();
    let mut writes = Vec::new();
    let mut read = 0;
    let (rows, columns) = place_tsv(text, at, layout, w, image.data().len(), |o, f| {
        read += 1;
        let pasted = match mode {
            Mode::Percent => {
                let number = f.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite());
                number.ok_or("not a percentage")?
            }
            _ => view.parse_number(f)?,
        };
        let raw = image.read(o, view.mode).ok_or("outside the file")?;
        let current = view.value(raw);
        let original = image.read_original(o, view.mode).map(|raw| view.value(raw)).ok_or("the Original has no value there")?;
        let Some(value) = mode.result(pasted, current, original) else { return Ok(()) };
        if !value.is_finite() {
            return Err("the result is not a number".into());
        }
        // An unchanged value keeps its own bytes.
        let new = if value == current {
            raw
        } else {
            let (new, clipped) = le_core::edit::raw_for(view, value);
            if clipped {
                return Err(format!("the result {value} does not fit in the cell"));
            }
            new
        };
        let mut b = [0u8; 4];
        view.mode.encode(new, &mut b[..w]);
        writes.push((o, b[..w].to_vec()));
        Ok(())
    })?;
    if read == 0 {
        return Err("nothing to paste".into());
    }
    writes.sort_by_key(|(o, _)| *o);
    Ok(Pasted { format: ClipFormat::Tsv, writes, rows, columns })
}

/// The text without `/* */` and `//` comments.
fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let block = rest.find("/*");
        let line = rest.find("//");
        match (block, line) {
            (Some(b), l) if l.is_none_or(|l| b < l) => {
                out.push_str(&rest[..b]);
                rest = rest[b + 2..].find("*/").map_or("", |e| &rest[b + 2 + e + 2..]);
            }
            (_, Some(l)) => {
                out.push_str(&rest[..l]);
                rest = rest[l..].find('\n').map_or("", |e| &rest[l + e..]);
            }
            _ => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

/// A C number as a raw cell of `mode`.
fn c_literal(t: &str, mode: DataMode) -> Result<u32, String> {
    let (neg, body) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let upper = body.to_ascii_uppercase();
    if mode.is_float() {
        let v: f32 = match upper.as_str() {
            "NAN" => f32::NAN,
            "INFINITY" | "INF" => f32::INFINITY,
            _ if upper.starts_with("0X") => {
                i64::from_str_radix(upper[2..].trim_end_matches(['U', 'L']), 16).map_err(|_| "not a number".to_string())? as f32
            }
            _ => upper.trim_end_matches('F').parse::<f32>().map_err(|_| "not a number".to_string())?,
        };
        return Ok((if neg { -v } else { v }).to_bits());
    }
    let digits = upper.trim_end_matches(['U', 'L']);
    let n: i64 = if let Some(h) = digits.strip_prefix("0X") {
        i64::from_str_radix(h, 16)
    } else if let Some(b) = digits.strip_prefix("0B") {
        i64::from_str_radix(b, 2)
    } else {
        digits.parse::<i64>()
    }
    .map_err(|_| "not a whole number for this cell width".to_string())?;
    // `n` can carry a sign of its own, and the lowest value has no positive.
    let n = if neg { n.checked_neg().ok_or_else(|| format!("does not fit in {} bits", mode.width() * 8))? } else { n };
    let bits = mode.width() as u32 * 8;
    let (lo, hi) = (-(1i64 << (bits - 1)), (1i64 << bits) - 1);
    if n < lo || n > hi {
        return Err(format!("does not fit in {bits} bits"));
    }
    let mask = if bits == 32 { u32::MAX } else { (1u32 << bits) - 1 };
    Ok(n as u32 & mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::view::Base;

    fn layout(len: usize, bpr: usize, w: usize) -> Layout {
        Layout { pad: 0, bytes_per_row: bpr, width: w, len }
    }

    fn sample() -> Vec<u8> {
        (0..64u8).map(|b| b.wrapping_mul(37)).collect()
    }

    /// Copy `ranges`, then paste the text at `at` over zeros: the copied bytes come back.
    fn round_trip(view: &DataView, l: &Layout, ranges: &[Range<usize>], format: ClipFormat, at: usize) {
        let data = sample();
        let text = copy(&data, ranges, l, view, format);
        assert_eq!(detect(&text), format, "{text:?}");
        let zeros = vec![0u8; data.len()];
        let p = parse(&text, format, at, l, view, &zeros).unwrap();
        let mut out = zeros.clone();
        for (o, b) in &p.writes {
            out[*o..*o + b.len()].copy_from_slice(b);
        }
        for r in ranges {
            assert_eq!(out[r.clone()], data[r.clone()], "{format:?} {text:?}");
        }
        let written: usize = ranges.iter().map(|r| r.len()).sum();
        assert_eq!(p.bytes(), written);
    }

    #[test]
    fn tsv_c_array_and_hex_round_trip_in_every_width() {
        for (mode, signed, base) in [
            (DataMode::U8, false, Base::Hex),
            (DataMode::U16HiLo, true, Base::Decimal),
            (DataMode::U16LoHi, false, Base::Hex),
            (DataMode::U32HiLo, false, Base::Decimal),
            (DataMode::F32LoHi, false, Base::Decimal),
        ] {
            let view = DataView { mode, signed, base, ..DataView::default() };
            let w = mode.width();
            let l = layout(64, 4 * w, w);
            // A 2 × 2 block from column 1, rows 1 and 2.
            let block = [(l.bytes_per_row + w)..(l.bytes_per_row + 3 * w), (2 * l.bytes_per_row + w)..(2 * l.bytes_per_row + 3 * w)];
            round_trip(&view, &l, &block, ClipFormat::Tsv, block[0].start);
            let column = [w..2 * w, l.bytes_per_row + w..l.bytes_per_row + 2 * w];
            round_trip(&view, &l, &column, ClipFormat::Tsv, w);
            round_trip(&view, &l, &[8..24], ClipFormat::CArray, 8);
            round_trip(&view, &l, &[8..24], ClipFormat::Hex, 8);
        }
    }

    #[test]
    fn tsv_keeps_rows_columns_and_gaps_and_reads_the_factor() {
        let view = DataView { mode: DataMode::U8, base: Base::Decimal, factor: 0.5, ..DataView::default() };
        let l = layout(16, 4, 1);
        let data: Vec<u8> = (0..16).collect();
        // Row 0 columns 1–2, row 2 column 3: a blank row and blank fields in between.
        let text = copy(&data, &[1..3, 11..12], &l, &view, ClipFormat::Tsv);
        assert_eq!(text, "0.5\t1.0\n\n\t\t5.5");
        let p = parse(&text, ClipFormat::Tsv, 1, &l, &view, &[0u8; 16]).unwrap();
        assert_eq!(p.writes, vec![(1, vec![1]), (2, vec![2]), (11, vec![11])]);
        assert_eq!((p.rows, p.columns), (3, 3));
        assert!(parse("1\t2\t3\t4", ClipFormat::Tsv, 2, &l, &view, &[0u8; 16]).unwrap_err().contains("only 2 fit"));
        assert!(parse("1\n2\n3\n4\n5", ClipFormat::Tsv, 0, &l, &view, &[0u8; 16]).unwrap_err().contains("outside the file"));
        assert!(parse("x", ClipFormat::Tsv, 0, &l, &view, &[0u8; 16]).unwrap_err().contains("\"x\""));
        // Excel ends the last line with a line break.
        assert_eq!(parse("2\t3\r\n", ClipFormat::Tsv, 0, &l, &view, &[0u8; 16]).unwrap().writes.len(), 2);
    }

    #[test]
    fn scaled_tsv_distinguishes_cells_that_display_the_same_number() {
        let view = DataView { base: Base::Decimal, factor: 0.01, precision: Some(1), ..DataView::default() };
        let data = [123, 120, 0, 123];
        let l = layout(data.len(), 4, 1);
        assert_eq!(view.format_value(123), "1.2");
        assert_eq!(view.parse("1.2", 123), Ok(123), "retyping the display value keeps the original cell");
        let text = copy(&data, &[0..2], &l, &view, ClipFormat::Tsv);
        assert_eq!(text, "1.23\t1.2");
        let pasted = parse(&text, detect(&text), 2, &l, &view, &data).unwrap();
        assert_eq!(pasted.writes, [(2, vec![123]), (3, vec![120])]);
    }

    #[test]
    fn scaled_tsv_keeps_the_signed_word_and_float_with_an_offset() {
        for (mode, raw) in [(DataMode::U16HiLo, (-37i16) as u16 as u32), (DataMode::F32LoHi, 1.23456f32.to_bits())] {
            let view = DataView { mode, signed: true, factor: -0.25, offset: 10., precision: Some(0), ..DataView::default() };
            let w = mode.width();
            let mut data = vec![0; 2 * w];
            mode.encode(raw, &mut data[..w]);
            let l = layout(data.len(), 2 * w, w);
            let text = copy(&data, &[0..w], &l, &view, ClipFormat::Tsv);
            let pasted = parse(&text, detect(&text), w, &l, &view, &data).unwrap();
            assert_eq!(pasted.writes, [(w, data[..w].to_vec())]);
        }
    }

    #[test]
    fn special_pastes_combine_with_the_cells_in_the_views_units() {
        let l = layout(8, 4, 1);
        let mut image = Image::new(vec![100; 8]);
        image.write(1, &[120, 80]);
        let decimal = DataView { base: Base::Decimal, ..DataView::default() };
        let run = |text: &str, mode, view: &DataView| parse_special(text, mode, 0, &l, view, &image);
        let bytes = |p: Pasted| p.writes.iter().map(|(o, b)| (*o, b[0])).collect::<Vec<_>>();
        assert_eq!(bytes(run("-5\t\t5", Mode::Add, &decimal).unwrap()), [(0, 95), (2, 85)], "an empty field leaves its cell");
        assert_eq!(bytes(run("10\t2,5", Mode::Percent, &decimal).unwrap()), [(0, 110), (1, 123)]);
        assert_eq!(bytes(run("1\t1", Mode::AddToOriginal, &decimal).unwrap()), [(0, 101), (1, 101)]);
        assert_eq!(bytes(run("90\t90\t90", Mode::OnlyHigher, &decimal).unwrap()), [(2, 90)]);
        assert_eq!(bytes(run("90\t90\t90", Mode::OnlyLower, &decimal).unwrap()), [(0, 90), (1, 90)]);
        assert!(run("0", Mode::OnlyHigher, &decimal).unwrap().writes.is_empty());
        assert_eq!(run("7\t8", Mode::Replace, &decimal), parse("7\t8", ClipFormat::Tsv, 0, &l, &decimal, image.data()));
        // Hex cells add in hex. A percentage is always decimal.
        let hex = DataView::default();
        assert_eq!(bytes(run("10\t-0x10", Mode::Add, &hex).unwrap()), [(0, 116), (1, 104)]);
        assert_eq!(bytes(run("10", Mode::Percent, &hex).unwrap()), [(0, 110)]);
        let scaled = DataView { base: Base::Decimal, factor: 0.5, ..DataView::default() };
        assert_eq!(bytes(run("1.5", Mode::Add, &scaled).unwrap()), [(0, 103)]);
        assert!(run("200", Mode::Add, &decimal).unwrap_err().contains("300 does not fit"));
        assert!(run("a", Mode::Percent, &decimal).unwrap_err().contains("not a percentage"));
        assert!(run("", Mode::Add, &decimal).unwrap_err().contains("nothing"));
        let difference = DataView { show: Show::Difference, ..decimal.clone() };
        assert!(run("1", Mode::Add, &difference).is_err());
        // With a factor of 0 every cell shows the offset: no result can be stored.
        let flat = DataView { factor: 0.0, offset: 3.0, ..decimal };
        assert!(run("1", Mode::Add, &flat).unwrap_err().contains("factor is 0"));
    }

    #[test]
    fn c_arrays_have_a_type_and_read_back_literals() {
        let view = DataView { mode: DataMode::U16HiLo, ..DataView::default() };
        let l = layout(8, 8, 2);
        let text = copy(&[0x12, 0x34, 0xAB, 0xCD], &[0..4], &l, &view, ClipFormat::CArray);
        assert_eq!(text, "const uint16_t data[2] = {\n    0x1234, 0xABCD,\n};\n");
        let p = parse("int x[] = { 1, -1, /* skip */ 0b11, 0x10u, // done\n 7L };", ClipFormat::CArray, 0, &l, &view, &[0u8; 10]).unwrap();
        assert_eq!(
            p.writes.iter().map(|(_, b)| b.clone()).collect::<Vec<_>>(),
            vec![vec![0, 1], vec![0xFF, 0xFF], vec![0, 3], vec![0, 0x10], vec![0, 7]]
        );
        assert!(parse("{ 70000 }", ClipFormat::CArray, 0, &l, &view, &[0u8; 10]).unwrap_err().contains("16 bits"));
        assert!(parse("{ 1.5 }", ClipFormat::CArray, 0, &l, &view, &[0u8; 10]).is_err());
        assert!(parse("{ 1, 2, 3, 4, 5, 6 }", ClipFormat::CArray, 0, &l, &view, &[0u8; 10]).unwrap_err().contains("past the end"));
        let f = DataView { mode: DataMode::F32HiLo, ..DataView::default() };
        assert_eq!(
            copy(&1.5f32.to_be_bytes(), &[0..4], &layout(4, 4, 4), &f, ClipFormat::CArray),
            "const float data[1] = {\n    1.5f,\n};\n"
        );
        assert_eq!(
            parse("{ -2.25f, NAN }", ClipFormat::CArray, 0, &layout(8, 8, 4), &f, &[0u8; 8]).unwrap().writes[0].1,
            (-2.25f32).to_be_bytes().to_vec()
        );
    }

    #[test]
    fn hex_is_bytes_in_order_and_paste_becomes_one_change() {
        let view = DataView::default();
        let l = layout(40, 16, 1);
        let data: Vec<u8> = (0..40).collect();
        let text = copy(&data, &[2..20], &l, &view, ClipFormat::Hex);
        assert_eq!(text.lines().count(), 2);
        assert!(text.starts_with("02 03 04"));
        assert_eq!(detect("0xAB 0xCD"), ClipFormat::Hex);
        assert_eq!(detect("25.5"), ClipFormat::Tsv);
        assert_eq!(detect("12"), ClipFormat::Tsv, "one value is a value");
        assert_eq!(detect("10\r\n20\r\n"), ClipFormat::Tsv);
        assert_eq!(detect("10\n\n20"), ClipFormat::Tsv);
        assert_eq!(detect("10 20\n30"), ClipFormat::Hex);
        assert!(parse("ABC", ClipFormat::Hex, 0, &l, &view, &data).is_err());
        let image = Image::new(data.clone());
        let p = parse("02 FF FF 05", ClipFormat::Hex, 2, &l, &view, &data).unwrap();
        let prop = p.proposal(&image);
        assert_eq!(prop.cells, 2, "only the changed bytes count");
        assert_eq!(prop.patches.len(), 1);
        assert_eq!(prop.patches[0].offset, 3);
        assert_eq!(p.span(), Some(2..6));
    }

    #[test]
    fn a_pasted_number_too_large_to_negate_is_refused() {
        let view = DataView::default();
        for text in [
            "{ --9223372036854775808 }",
            "{ -0x-8000000000000000 }",
            "{ -0b-1000000000000000000000000000000000000000000000000000000000000000 }",
        ] {
            assert!(parse(text, ClipFormat::CArray, 0, &layout(8, 8, 1), &view, &[0u8; 8]).is_err(), "{text}");
        }
    }
}
