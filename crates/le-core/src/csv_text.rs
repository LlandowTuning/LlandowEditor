//! CSV text for a spreadsheet: comma separated, CRLF lines and a byte order
//! mark so Excel reads it as UTF-8. Numbers are written bare and use a point;
//! everything else is quoted, and text that a spreadsheet would run as a
//! formula is led by an apostrophe.

use crate::Image;
use crate::index::own::OwnKey;
use crate::index::{Column, Entry, keys};
use crate::maps::{AxisDir, AxisSource, MapDef};
use crate::view::Show;

const BOM: char = '\u{feff}';

/// `value` as a quoted cell, never read as a formula.
pub fn quoted(value: &str) -> String {
    let prefix = if value.trim_start().starts_with(['=', '+', '-', '@']) || value.starts_with(['\t', '\r', '\n']) { "'" } else { "" };
    format!("\"{prefix}{}\"", value.replace('"', "\"\""))
}

/// `value` as a cell: a number (or a percentage) stays bare, so that a
/// negative one is not taken for a formula; anything else is [`quoted`].
pub fn cell(value: &str) -> String {
    let number = value.strip_suffix('%').unwrap_or(value).parse::<f64>().is_ok_and(f64::is_finite);
    if number { value.to_string() } else { quoted(value) }
}

fn line<S: AsRef<str>>(out: &mut String, fields: impl IntoIterator<Item = S>) {
    let cells: Vec<String> = fields.into_iter().map(|f| cell(f.as_ref())).collect();
    out.push_str(&cells.join(","));
    out.push_str("\r\n");
}

/// The projects at `rows` of `entries`, in that order: every column the list
/// can show (sizes in decimal bytes, notes as typed), then why a project
/// could not be read, if it could not.
pub fn project_list(entries: &[Entry], rows: &[usize]) -> String {
    project_list_with(entries, rows, &[])
}

/// As [`project_list`], with a column for each of the user's `own` fields
/// after the editor's columns.
pub fn project_list_with(entries: &[Entry], rows: &[usize], own: &[OwnKey]) -> String {
    let mut out = String::from(BOM);
    let header = Column::ALL.map(|c| if c.is_size() { format!("{} (bytes)", c.label()) } else { c.label().to_string() });
    let own_names = own.iter().map(|k| k.name().to_string());
    line(&mut out, header.into_iter().chain(own_names).chain(["Problem".to_string()]));
    for e in rows.iter().filter_map(|&i| entries.get(i)) {
        let cells = Column::ALL.map(|c| if c == Column::Notes { e.property(keys::NOTES).to_string() } else { c.text(e) });
        let own_cells = own.iter().map(|k| e.property(k.property()).to_string());
        line(&mut out, cells.into_iter().chain(own_cells).chain([e.problem.clone().unwrap_or_default()]));
    }
    out
}

/// One map to write, and how its window shows it.
pub struct MapSheet<'a> {
    pub map: &'a MapDef,
    pub show: Show,
    /// The scale's name, for a map that has a choice of them.
    pub scale: Option<&'a str>,
}

/// Each map's name, unit, what the cells are and its axis names, then a table:
/// the X breakpoints over the columns and a Y breakpoint before each row. A
/// single row that only counts has no Y breakpoint, as in its window. A cell
/// outside the file is empty. Maps are separated by an empty line.
pub fn map_values(sheets: &[MapSheet<'_>], image: &Image) -> String {
    let mut out = String::from(BOM);
    for (n, sheet) in sheets.iter().enumerate() {
        if n > 0 {
            out.push_str("\r\n");
        }
        one_map(&mut out, sheet, image);
    }
    out
}

fn one_map(out: &mut String, sheet: &MapSheet<'_>, image: &Image) {
    let &MapSheet { map, show, scale } = sheet;
    let (values, unit) = match show {
        Show::Current => ("Current", map.unit.as_str()),
        Show::Original => ("Original", map.unit.as_str()),
        Show::Difference => ("Difference", map.unit.as_str()),
        Show::Percent => ("Percent change", "%"),
    };
    line(out, ["Map", &map.name]);
    line(out, ["Unit", unit]);
    line(out, ["Values", values]);
    if let Some(scale) = scale {
        line(out, ["Scale", scale]);
    }
    line(out, ["X axis", &map.x_axis.name, &map.x_axis.unit]);
    line(out, ["Y axis", &map.y_axis.name, &map.y_axis.unit]);
    let heads = |dir| {
        let values = map.axis_values(dir, image);
        let digits = map.axis(dir).digits();
        values.into_iter().enumerate().map(|(i, v)| map.axis_text(dir, i, v, digits)).collect::<Vec<_>>()
    };
    let row_heads = map.rows > 1 || !matches!(map.y_axis.source, AxisSource::Index) || map.axis_label(AxisDir::Y, 0).is_some();
    let ys = heads(AxisDir::Y);
    line(out, std::iter::once(String::new()).chain(heads(AxisDir::X)));
    let mut text = String::new();
    for r in 0..map.rows as usize {
        let mut cells = vec![if row_heads { ys.get(r).cloned().unwrap_or_default() } else { String::new() }];
        for c in 0..map.columns as usize {
            text.clear();
            if let Some(raw) = map.raw_at(image, r, c) {
                map.shown_cell(show, raw, map.original_raw_at(image, r, c).unwrap_or(raw), &mut text);
            }
            cells.push(text.clone());
        }
        line(out, cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataMode;
    use crate::project::Summary;

    fn project(name: &str, notes: &str) -> Entry {
        let summary: Summary = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "projectId": name, "name": name,
            "createdAt": "2026-01-02T03:04:05Z", "modifiedAt": "2026-02-03T04:05:06Z",
            "properties": { "notes": notes, "clientName": "Jones, A \"Bert\"", "vin": "=HYPERLINK(1)" },
            "elements": [{ "elementId": "e", "name": "Flash", "length": 4096 }],
            "versionCount": 2, "originalVersionId": "v",
        }))
        .unwrap();
        Entry::for_open_project(format!("cars/{name}"), summary)
    }

    #[test]
    fn a_cell_is_quoted_and_never_a_formula_while_numbers_stay_numbers() {
        for (value, written) in [
            ("", "\"\""),
            ("plain", "\"plain\""),
            ("a,\"b\"\nc", "\"a,\"\"b\"\"\nc\""),
            ("=1+1", "\"'=1+1\""),
            (" @x", "\"' @x\""),
            ("+44 1234", "\"'+44 1234\""),
            ("-inf", "\"'-inf\""),
            ("\t1", "\"'\t1\""),
            ("-12.5", "-12.5"),
            ("+3", "+3"),
            ("-3.2%", "-3.2%"),
        ] {
            assert_eq!(cell(value), written, "{value:?}");
        }
        assert_eq!(quoted("-5"), "\"'-5\"");
    }

    #[test]
    fn the_project_list_has_a_header_and_the_asked_rows_in_their_order() {
        let entries = [project("Golf", "one\ntwo"), project("-A4", "")];
        let empty = project_list(&entries, &[]);
        assert!(empty.starts_with("\u{feff}\"Name\",\"Created\",\"Modified\",\"Versions\",\"Size (bytes)\","));
        assert!(empty.ends_with("\"Client / job number\",\"Problem\"\r\n"));
        assert_eq!(empty.matches("\r\n").count(), 1);

        let text = project_list(&entries, &[1, 0]);
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("\"'-A4\",\"2026-01-02 03:04:05\",\"2026-02-03 04:05:06\",2,4096,1,"), "{}", lines[1]);
        assert!(lines[2].contains("\"one\ntwo\""), "{}", lines[2]);
        assert!(lines[2].contains("\"Jones, A \"\"Bert\"\"\""));
        assert!(lines[2].contains("\"'=HYPERLINK(1)\""));
        assert!(lines[2].contains("\"cars/Golf\""));
    }

    fn tiny() -> (MapDef, Image) {
        let mut map = MapDef::new("=Boost", "e", 0, 2, 2, DataMode::U8);
        map.factor = 0.5;
        map.offset = -1.0;
        map.precision = Some(1);
        map.unit = "bar".into();
        map.x_axis.name = "Speed".into();
        map.x_axis.unit = "rpm".into();
        let mut image = Image::new(vec![0, 2, 4, 6]);
        assert!(image.write(3, &[8]));
        (map, image)
    }

    fn sheet(map: &MapDef, show: Show) -> MapSheet<'_> {
        MapSheet { map, show, scale: None }
    }

    #[test]
    fn a_map_is_written_with_its_names_and_the_values_as_shown() {
        let (map, image) = tiny();
        let text = map_values(&[sheet(&map, Show::Current)], &image);
        assert_eq!(
            text,
            "\u{feff}\"Map\",\"'=Boost\"\r\n\"Unit\",\"bar\"\r\n\"Values\",\"Current\"\r\n\
             \"X axis\",\"Speed\",\"rpm\"\r\n\"Y axis\",\"\",\"\"\r\n\
             \"\",0,1\r\n0,-1.0,0.0\r\n1,1.0,3.0\r\n"
        );
        // A percentage needs a conversion from nought.
        let mut ratio = map.clone();
        ratio.offset = 0.0;
        let two = map_values(&[sheet(&map, Show::Difference), MapSheet { scale: Some("Raw"), ..sheet(&ratio, Show::Percent) }], &image);
        assert!(two.contains("\"Values\",\"Difference\""));
        assert!(two.contains("1,0.0,+1.0\r\n\r\n\"Map\""), "{two}");
        assert!(two.contains("\"Unit\",\"%\"\r\n\"Values\",\"Percent change\"\r\n\"Scale\",\"Raw\"\r\n"));
        assert!(two.ends_with("1,0%,+33.3%\r\n"), "{two}");
    }

    #[test]
    fn a_single_row_has_no_row_breakpoint_and_a_cell_outside_the_file_is_empty() {
        let map = MapDef::new("Curve", "e", 2, 3, 1, DataMode::U8);
        let text = map_values(&[sheet(&map, Show::Current)], &Image::new(vec![1, 2, 3, 4]));
        assert!(text.ends_with("\"\",0,1,2\r\n\"\",3,4,\"\"\r\n"), "{text}");
    }
}
