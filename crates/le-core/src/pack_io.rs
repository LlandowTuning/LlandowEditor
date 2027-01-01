//! LlandowEditor's CSV map export (SPEC3 import/export table). The native
//! definition file, `.ltdef`, is in [`crate::ltdef`].
//!
//! # CSV
//!
//! One header line and one line per map, `;`-separated, CRLF line ends, UTF-8
//! with a byte order mark so Excel reads the names right. A field holding `;`,
//! `"`, or a line break is put in double quotes, with `"` doubled. Numbers use
//! `.` for the decimal point; addresses are `0x` hex. The columns, in order:
//!
//! | Column | What |
//! |---|---|
//! | `Pack` | Pack name |
//! | `MapId` | The map's stable ID |
//! | `Name`, `Symbol`, `Folder`, `Description` | As in the map's properties; folder is `/`-separated |
//! | `Shape` | `value`, `curve` or `table` |
//! | `Columns`, `Rows` | Size |
//! | `Address` | File offset of the first cell, `0x` hex |
//! | `Storage` | `u8`, `u16HiLo`, `u16LoHi`, `u32HiLo`, `u32LoHi`, `f32HiLo`, `f32LoHi` |
//! | `Signed`, `ColumnMajor` | `1` or `0` |
//! | `CellStride`, `RowStride` | Spare bytes after each cell and after each row; `0` for none |
//! | `BitOffset`, `BitWidth` | For values that are bit fields of the storage word; empty otherwise |
//! | `Factor`, `Offset` | Shown value = stored × factor + offset |
//! | `Precision` | Decimals shown; empty for automatic |
//! | `Unit` | |
//! | `XName`, `XUnit` | The X axis (across the columns) |
//! | `XSource` | `index`, `fixed`, `memory`, or `row` (each row's breakpoint stored just before the row; Y only) |
//! | `XAddress`, `XStorage`, `XSigned`, `XFactor`, `XOffset` | For a `memory` axis (a `row` axis has no address); empty otherwise |
//! | `XPrecision` | |
//! | `XValues` | The breakpoints, space-separated: typed ones for `fixed`, read from the file for `memory` |
//! | `YName` … `YValues` | The same for the Y axis (down the rows) |
//! | `Comment` | |
//! | `Values` | The map's values from the file, row after row, space-separated |
//!
//! `XValues`/`YValues` for a `memory` axis and `Values` need the file; they are
//! empty when exported without one. The CSV is for reading; it is not imported.

use crate::Image;
use crate::maps::{Axis, AxisSource, Pack, Shape};

/// The pack, or only the maps named in `only`, with the folders they use.
pub fn subset(pack: &Pack, only: Option<&[String]>) -> Pack {
    let Some(only) = only else { return pack.clone() };
    let mut p = pack.clone();
    p.maps.retain(|m| only.contains(&m.map_id));
    // Chosen maps only: the pack's patches stay behind.
    p.patches.clear();
    let used: Vec<&str> = p.maps.iter().map(|m| m.folder.as_str()).filter(|f| !f.is_empty()).collect();
    let mut folders: Vec<String> =
        pack.folders.iter().filter(|f| used.iter().any(|u| *u == f.as_str() || u.starts_with(&format!("{f}/")))).cloned().collect();
    for u in &used {
        if !folders.iter().any(|f| f == u) {
            folders.push(u.to_string());
        }
    }
    p.folders = folders;
    // Chosen maps only: the symbols they name as inputs go with them (and the
    // value tables of those symbols); the pack's other symbols and all its
    // fault tables stay behind, for a whole-pack export.
    let named = p.symbols_used(None);
    p.symbols.retain(|s| named.contains(&s.id));
    p.fault_tables.clear();
    // Only the value tables the chosen maps and those symbols use go with them.
    let mut used = p.tables_used(None);
    used.extend(p.symbols.iter().filter_map(|s| s.value_table.clone()));
    p.value_tables.retain(|t| used.contains(&t.id));
    p
}

// --- CSV -------------------------------------------------------------------

/// The CSV header, in column order (documented in the module header).
pub const CSV_COLUMNS: &[&str] = &[
    "Pack",
    "MapId",
    "Name",
    "Symbol",
    "Folder",
    "Description",
    "Shape",
    "Columns",
    "Rows",
    "Address",
    "Storage",
    "Signed",
    "ColumnMajor",
    "CellStride",
    "RowStride",
    "BitOffset",
    "BitWidth",
    "Factor",
    "Offset",
    "Precision",
    "Unit",
    "XName",
    "XUnit",
    "XSource",
    "XAddress",
    "XStorage",
    "XSigned",
    "XFactor",
    "XOffset",
    "XPrecision",
    "XValues",
    "YName",
    "YUnit",
    "YSource",
    "YAddress",
    "YStorage",
    "YSigned",
    "YFactor",
    "YOffset",
    "YPrecision",
    "YValues",
    "Comment",
    "Values",
];

/// The pack (or the maps in `only`) as CSV, one line per map. With `image`,
/// axis breakpoints read from memory and the map values are filled in.
pub fn export_csv(pack: &Pack, only: Option<&[String]>, image: Option<&Image>) -> Result<String, String> {
    let pack = subset(pack, only);
    if let Some(map) = pack.maps.iter().find(|m| m.has_axis_layout()) {
        return Err(format!("CSV cannot represent the breakpoint layout of \"{}\". Export a .ltdef file to preserve it.", map.name));
    }
    if let Some(map) = pack.maps.iter().find(|m| m.rows_reversed) {
        return Err(format!(
            "CSV cannot represent the reversed stored rows of \"{}\". Export a .ltdef file to preserve the layout.",
            map.name
        ));
    }
    let mut out = String::from('\u{feff}');
    line(&mut out, CSV_COLUMNS.iter().map(|c| c.to_string()));
    for m in &pack.maps {
        let mut f: Vec<String> = vec![
            pack.name.clone(),
            m.map_id.clone(),
            m.name.clone(),
            m.symbol.clone(),
            m.folder.clone(),
            m.description.clone(),
            match m.shape() {
                Shape::Value => "value",
                Shape::Curve => "curve",
                Shape::Table => "table",
            }
            .into(),
            m.columns.to_string(),
            m.rows.to_string(),
            format!("0x{:X}", m.address),
            storage_name(m.storage),
            flag(m.signed),
            flag(m.column_major),
            m.cell_stride.to_string(),
            m.row_stride.to_string(),
            m.bits.map(|b| b.offset.to_string()).unwrap_or_default(),
            m.bits.map(|b| b.width.to_string()).unwrap_or_default(),
            num(m.factor),
            num(m.offset),
            m.precision.map(|p| p.to_string()).unwrap_or_default(),
            m.unit.clone(),
        ];
        axis_fields(&mut f, m, crate::maps::AxisDir::X, image);
        axis_fields(&mut f, m, crate::maps::AxisDir::Y, image);
        f.push(m.comment.clone());
        f.push(match image {
            Some(img) => (0..m.rows as usize)
                .flat_map(|r| (0..m.columns as usize).map(move |c| (r, c)))
                .map(|(r, c)| m.value_at(img, r, c).map(num).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" "),
            None => String::new(),
        });
        line(&mut out, f.into_iter());
    }
    Ok(out)
}

fn axis_fields(f: &mut Vec<String>, m: &crate::maps::MapDef, dir: crate::maps::AxisDir, image: Option<&Image>) {
    let a: &Axis = m.axis(dir);
    f.push(a.name.clone());
    f.push(a.unit.clone());
    let values =
        |vals: Vec<f64>| vals.into_iter().map(|v| if v.is_finite() { num(v) } else { String::new() }).collect::<Vec<_>>().join(" ");
    match &a.source {
        AxisSource::Index => f.extend(["index".into(), String::new(), String::new(), String::new(), String::new(), String::new()]),
        AxisSource::Fixed { .. } => f.extend(["fixed".into(), String::new(), String::new(), String::new(), String::new(), String::new()]),
        AxisSource::Memory { address, storage, signed, factor, offset, .. } => {
            f.extend(["memory".into(), format!("0x{address:X}"), storage_name(*storage), flag(*signed), num(*factor), num(*offset)]);
        }
        AxisSource::EmbeddedInRow { storage, signed, factor, offset, .. } => {
            f.extend(["row".into(), String::new(), storage_name(*storage), flag(*signed), num(*factor), num(*offset)]);
        }
    }
    f.push(a.precision.map(|p| p.to_string()).unwrap_or_default());
    f.push(match (&a.source, image) {
        (AxisSource::Index, _) => String::new(),
        (AxisSource::Fixed { values: v }, _) => values(v.clone()),
        (AxisSource::Memory { .. } | AxisSource::EmbeddedInRow { .. }, Some(img)) => values(m.axis_values(dir, img)),
        (AxisSource::Memory { .. } | AxisSource::EmbeddedInRow { .. }, None) => String::new(),
    });
}

fn storage_name(s: crate::DataMode) -> String {
    serde_json::to_value(s).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn flag(b: bool) -> String {
    if b { "1" } else { "0" }.into()
}

fn num(v: f64) -> String {
    format!("{v}")
}

fn line(out: &mut String, fields: impl Iterator<Item = String>) {
    let mut first = true;
    for f in fields {
        if !first {
            out.push(';');
        }
        first = false;
        if f.contains([';', '"', '\r', '\n']) {
            out.push('"');
            out.push_str(&f.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(&f);
        }
    }
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;
    use crate::maps::{MapDef, Origin};

    /// A pack with every field set to something other than its default.
    fn full_pack() -> Pack {
        let mut p = Pack::new("Stage 1", Origin::User);
        p.folders = vec!["Boost".into(), "Boost/Targets".into(), "Empty".into()];
        let mut m = MapDef::new("Boost target", "elem1", 0x100, 4, 3, DataMode::U16HiLo);
        m.symbol = "LDRXN".into();
        m.description = "Target boost; \"max\"".into();
        m.folder = "Boost/Targets".into();
        m.signed = true;
        m.column_major = true;
        m.factor = 0.1;
        m.offset = -3.5;
        m.precision = Some(2);
        m.unit = "mbar".into();
        m.x_axis = Axis {
            name: "rpm".into(),
            unit: "1/min".into(),
            source: AxisSource::Fixed { values: vec![1000.0, 2000.0, 3000.0, 4000.0] },
            precision: Some(0),
            ..Axis::default()
        };
        m.y_axis = Axis {
            name: "load".into(),
            unit: "%".into(),
            source: AxisSource::Memory { address: 0x80, storage: DataMode::U8, signed: false, factor: 0.5, offset: 1.0, formula: None },
            precision: Some(1),
            ..Axis::default()
        };
        m.comment = "line one\nline two".into();
        let mut v = MapDef::new("Limit", "elem1", 0x200, 1, 1, DataMode::F32LoHi);
        v.folder = "Boost".into();
        p.maps = vec![m, v];
        p
    }

    #[test]
    fn csv_refuses_a_reversed_layout_even_without_an_image_but_allows_plain_selections() {
        let mut p = full_pack();
        p.maps[0].rows_reversed = true;
        let err = export_csv(&p, None, None).unwrap_err();
        assert!(err.contains("Boost target") && err.contains("reversed") && err.contains(".ltdef"), "{err}");
        assert!(export_csv(&p, Some(&[p.maps[1].map_id.clone()]), None).unwrap().contains("Limit"));
    }

    #[test]
    fn csv_has_the_published_columns_and_quotes_what_needs_it() {
        let p = full_pack();
        let bytes: Vec<u8> = (0..0x1000u32).map(|i| (i % 256) as u8).collect();
        let img = Image::new(bytes);
        let csv = export_csv(&p, None, Some(&img)).unwrap();
        assert!(csv.starts_with('\u{feff}'));
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(lines[0], CSV_COLUMNS.join(";"));
        assert_eq!(lines.len(), 4, "header, the table (its comment's LF stays inside quotes), the value, and the empty end");
        let table = lines[1];
        assert!(table.starts_with(&format!(
            "Stage 1;{};Boost target;LDRXN;Boost/Targets;\"Target boost; \"\"max\"\"\";table;4;3;0x100;u16HiLo;1;1;0;0;;;0.1;-3.5;2;mbar;",
            p.maps[0].map_id
        )));
        assert!(table.contains(";rpm;1/min;fixed;;;;;;0;1000 2000 3000 4000;"));
        // The Y axis from memory at 0x80: bytes 0x80, 0x81, 0x82 × 0.5 + 1.
        assert!(table.contains(";load;%;memory;0x80;u8;0;0.5;1;1;65 65.5 66;"));
        assert!(table.contains(";\"line one\nline two\";"));
        // Row after row as shown, whatever the storage order: 12 values.
        let values = table.rsplit(';').next().unwrap();
        assert_eq!(values.split(' ').count(), 12);
        let first = num(p.maps[0].value_at(&img, 0, 0).unwrap());
        let second = num(p.maps[0].value_at(&img, 0, 1).unwrap());
        assert!(values.starts_with(&format!("{first} {second} ")), "{values}");
        assert!(lines[2].contains(";value;1;1;0x200;f32LoHi;0;0;0;0;;;1;0;;;;;index;;;;;;;;;;index;;;;;;;;;"));
        // Without the file: no values, no memory breakpoints.
        let csv = export_csv(&p, None, None).unwrap();
        assert!(csv.contains(";load;%;memory;0x80;u8;0;0.5;1;1;;"));
    }

    #[test]
    fn csv_lists_the_values_a_formula_gives_and_the_numbers_of_a_table_map() {
        use crate::maps::{Formula, ValueTable};
        let mut p = Pack::new("F", Origin::User);
        let mut curve = MapDef::new("Curve", "elem1", 0, 3, 1, DataMode::U8);
        curve.set_formula(Some(Formula::new("x * x / 10", None)));
        let mut gear = MapDef::new("Gear", "elem1", 8, 2, 1, DataMode::U8);
        gear.value_table = Some("gear".into());
        p.maps = vec![curve, gear];
        let mut table = ValueTable::new("gear", "Gear");
        table.default = Some("Other".into());
        p.value_tables.push(table);
        p.resolve_tables();
        let img = Image::new(vec![10, 20, 30, 0, 0, 0, 0, 0, 3, 4]);
        let csv = export_csv(&p, None, Some(&img)).unwrap();
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
        // Shown through the formula, not through the line written beside it.
        assert!(lines[1].ends_with(";10 40 90"), "{}", lines[1]);
        // Numbers, not the table's texts.
        assert!(lines[2].ends_with(";3 4"), "{}", lines[2]);
        // The straight line nearest the formula is what Factor and Offset hold.
        let fit = p.maps[0].factor;
        assert!(fit > 0.0 && lines[1].contains(&format!(";{};", num(fit))), "{}", lines[1]);
    }
}
