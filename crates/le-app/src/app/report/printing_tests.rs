//! The pages made for a map and for the hex view, read back from the PDF.
use super::hex_page::{self, MAX_ROWS, Scope};
use super::map_page::{Cell, Head, MAX_CELLS, MapSheet};
use crate::grid::HexGrid;
use eframe::egui::Color32;
use le_core::Image;
use std::collections::HashMap;

/// Every page of a PDF made here as its printed lines: texts at the same height
/// joined left to right with spaces, top line first.
pub(crate) fn pages(pdf: &[u8]) -> Vec<Vec<String>> {
    assert!(pdf.starts_with(b"%PDF-1.7") && pdf.ends_with(b"%%EOF\n"));
    let find = |from: usize, what: &[u8]| pdf[from..].windows(what.len()).position(|w| w == what).map(|p| p + from);
    let mut streams = vec![];
    let mut at = 0;
    while let Some(start) = find(at, b">>\nstream\n") {
        let start = start + 10;
        let end = find(start, b"\nendstream").unwrap();
        streams.push(&pdf[start..end]);
        at = end;
    }
    let text: Vec<&str> = streams.iter().filter_map(|s| std::str::from_utf8(s).ok()).collect();
    let code = |s: &str| u32::from_str_radix(s, 16).unwrap();
    let mut glyphs = HashMap::new();
    for line in text.iter().filter(|s| s.contains("beginbfchar")).flat_map(|s| s.lines()) {
        if let Some((glyph, ch)) = line.strip_prefix('<').and_then(|l| l.strip_suffix('>')).and_then(|l| l.split_once("> <")) {
            glyphs.insert(code(glyph), char::from_u32(code(ch)).unwrap());
        }
    }
    text.iter()
        .filter(|s| s.contains("BT /F1"))
        .map(|page| {
            let mut found: Vec<(i32, i32, String)> = page
                .lines()
                .filter(|l| l.starts_with("BT /F1"))
                .map(|l| {
                    let part: Vec<&str> = l.split(' ').collect();
                    let hex = part[11].trim_matches(['<', '>']);
                    let s = (0..hex.len()).step_by(4).map(|i| glyphs[&code(&hex[i..i + 4])]).collect();
                    (part[9].parse().unwrap(), part[8].parse().unwrap(), s)
                })
                .collect();
            found.sort_by_key(|&(y, x, _)| (-y, x));
            found.chunk_by(|a, b| a.0 == b.0).map(|line| line.iter().map(|t| t.2.as_str()).collect::<Vec<_>>().join(" ")).collect()
        })
        .collect()
}

fn has(page: &[String], line: &str) -> bool {
    page.iter().any(|l| l == line)
}

fn sheet(rows: usize, columns: usize) -> MapSheet {
    let head = |i: usize| Head { text: format!("{}", i * 100), changed: false };
    MapSheet {
        name: "Boost target".into(),
        facts: vec![("Address".into(), "1A40".into()), ("Unit".into(), "mbar".into()), ("Version".into(), "Stage 1".into())],
        columns,
        x: (0..columns).map(head).collect(),
        y: (0..rows).map(|r| Head { text: format!("y{r}"), changed: false }).collect(),
        cells: (0..rows * columns).map(|i| Cell { text: format!("c{i}"), ..Default::default() }).collect(),
        changed: Color32::RED,
    }
}

#[test]
fn a_small_map_is_one_page_with_its_name_facts_axes_and_cells() {
    let mut s = sheet(2, 3);
    s.cells[4] = Cell { text: "999".into(), changed: true, fill: Some(Color32::from_rgb(200, 220, 255)), ink: None };
    let pdf = s.pdf().unwrap();
    let p = pages(&pdf);
    assert_eq!(p.len(), 1);
    for line in ["Boost target", "Address 1A40", "Unit mbar", "Version Stage 1", "0 100 200", "y0 c0 c1 c2", "y1 c3 999 c5"] {
        assert!(has(&p[0], line), "{line}: {:?}", p[0]);
    }
    assert!(has(&p[0], "A changed value has a bar under it."));
    assert!(p[0].iter().any(|l| l.starts_with("Map     /     Boost target")), "{:?}", p[0]);
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("1.00 0.00 0.00 rg"), "the changed value and its bar");
    assert!(raw.contains("0.78 0.86 1.00 rg"), "the colour behind it");
    assert!(!p[0].iter().any(|l| l.starts_with("Columns ")));
}

#[test]
fn a_map_wider_than_a_page_is_split_and_every_part_has_the_row_axis() {
    let p = pages(&sheet(60, 40).pdf().unwrap());
    assert!(p.len() > 1);
    let lines: Vec<&String> = p.iter().flatten().collect();
    let captions: Vec<&&String> = lines.iter().filter(|l| l.starts_with("Columns ")).collect();
    assert!(captions.len() > 1, "{captions:?}");
    assert!(captions[0].starts_with("Columns 1 to ") && captions.last().unwrap().ends_with("to 40 of 40"), "{captions:?}");
    // The first row's axis value leads one line of each block of columns (a
    // block over two pages has its caption twice), and no cell is lost.
    let mut blocks = captions.clone();
    blocks.dedup();
    assert_eq!(lines.iter().filter(|l| l.starts_with("y0 ")).count(), blocks.len());
    let cells = lines.iter().flat_map(|l| l.split(' ')).filter(|w| w.starts_with('c')).count();
    assert_eq!(cells, 2400);
}

#[test]
fn a_long_table_repeats_its_column_axis_on_every_page() {
    let p = pages(&sheet(200, 3).pdf().unwrap());
    assert!(p.len() > 2);
    assert!(p.iter().all(|page| has(page, "0 100 200")), "{p:?}");
    assert_eq!(p.iter().flatten().filter(|l| l.starts_with('y')).count(), 200);
}

#[test]
fn a_map_with_nothing_or_too_much_is_refused() {
    assert_eq!(MapSheet::default().pdf().unwrap_err(), "This map has no cells to print.");
    let mut s = sheet(1, 1);
    s.cells = vec![Cell::default(); MAX_CELLS + 1];
    assert!(s.pdf().unwrap_err().contains("at most 65536 can be printed"));
}

/// A painted view four rows high, 16 bytes a row.
fn grid(data: Vec<u8>) -> HexGrid {
    let mut g = HexGrid::new(Image::new(data));
    g.show_rows_for_test(4);
    g
}

#[test]
fn the_rows_in_view_print_their_addresses_bytes_and_text() {
    let mut data = vec![0u8; 1024];
    data[0x20..0x25].copy_from_slice(b"Hello");
    let mut g = grid(data);
    g.scroll_px = f64::from(g.row_height()) * 2.0;
    let pdf = hex_page::pdf(None, &g, Scope::View).unwrap();
    let p = pages(&pdf);
    assert_eq!(p.len(), 1);
    assert!(p[0].iter().any(|l| l.starts_with("Address +0 +1 +2") && l.ends_with("+F Text")), "{:?}", p[0]);
    assert!(p[0].iter().any(|l| l.starts_with("00000020 48 65 6C 6C 6F 00") && l.contains(" H e l l o . ")), "{:?}", p[0]);
    let rows: Vec<&String> = p[0].iter().filter(|l| l.starts_with("000000")).collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(rows[0].starts_with("00000020") && rows[3].starts_with("00000050"));
}

#[test]
fn only_the_selected_bytes_of_the_selection_are_printed() {
    let mut g = grid((0..=255).collect());
    g.select_ranges(vec![0x12..0x14, 0x80..0x90]);
    let p = pages(&hex_page::pdf(None, &g, Scope::Selection).unwrap());
    assert!(has(&p[0], "Printed The selection"));
    let rows: Vec<&String> = p[0].iter().filter(|l| l.starts_with("000000")).collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0], "00000010 12 13 . .");
    assert!(rows[1].starts_with("00000080 80 81"));
}

#[test]
fn an_empty_or_too_large_selection_is_refused() {
    let mut g = grid(vec![0; 16 * (MAX_ROWS + 1)]);
    assert_eq!(hex_page::pdf(None, &g, Scope::Selection).unwrap_err(), "Select bytes in the hex editor first.");
    g.select_ranges(std::iter::once(0..16 * (MAX_ROWS + 1)).collect());
    assert_eq!(hex_page::pdf(None, &g, Scope::Selection).unwrap_err(), "That is more than 4096 rows. Select fewer bytes.");
    g.select_ranges(std::iter::once(0..16 * MAX_ROWS).collect());
    let p = pages(&hex_page::pdf(None, &g, Scope::Selection).unwrap());
    assert!(p.len() > 1 && p.iter().all(|page| page.iter().any(|l| l.starts_with("Address +0"))));
    assert_eq!(p.iter().flatten().filter(|l| l.starts_with("0000")).count(), MAX_ROWS);
}

#[test]
fn a_row_too_wide_for_the_page_goes_on_over_further_lines() {
    let mut g = grid(vec![0x41; 256]);
    g.set_columns(64);
    let p = pages(&hex_page::pdf(None, &g, Scope::View).unwrap());
    let rows: Vec<&String> = p[0].iter().filter(|l| l.starts_with("000000")).collect();
    assert!(rows[0].starts_with("00000000 41") && rows[1].starts_with("00000010 41"), "{rows:?}");
    assert_eq!(rows.iter().flat_map(|l| l.split(' ')).filter(|w| *w == "41").count(), 256);
}
