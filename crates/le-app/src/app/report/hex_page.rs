//! The hex view as printed pages: an address, the cells as the view writes
//! them and their bytes as text, under headings repeated on every page.
use super::map_page::rgb;
use super::output::{self, belongs_to};
use super::pdf::{GREY, INK, Pdf, TEAL};
use crate::grid::HexGrid;
use crate::theme::{Colours, ThemeKind};
use eframe::egui;
use le_core::project::{Project, fsio};
use std::ops::Range;

/// The most rows of the view one document holds.
pub(crate) const MAX_ROWS: usize = 4096;

const SIZE: i32 = 8;
const ROW: i32 = 11;
const LEFT: i32 = 40;
const WIDTH: i32 = 515;
/// The room of one byte in the text column.
const LETTER: i32 = 5;

/// Which rows are printed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    #[default]
    View,
    Selection,
}

/// The window behind "Print hex view…".
#[derive(Default)]
pub(crate) struct HexPrint {
    pub open: bool,
    scope: Scope,
    message: String,
}

impl HexPrint {
    pub(crate) fn show(&mut self, ctx: &egui::Context, project: Option<&Project>, g: &HexGrid) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Print hex view").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.radio_value(&mut self.scope, Scope::View, "The rows in view");
            ui.radio_value(&mut self.scope, Scope::Selection, "The selection");
            ui.weak(format!("At most {MAX_ROWS} rows. Changed cells are marked."));
            let ok = self.scope == Scope::View || g.has_selection();
            if !ok {
                ui.label(NO_SELECTION);
            }
            let scope = self.scope;
            output::buttons(ui, ok, "hex-view", &mut self.message, || pdf(project, g, scope));
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
        });
        if !open {
            *self = Self::default();
        }
    }
}

const NO_SELECTION: &str = "Select bytes in the hex editor first.";

struct Line {
    /// Offset of the first column; negative for the padding on the first row.
    start: i64,
    /// One per column; empty where there is no cell to print.
    cells: Vec<Option<(String, bool)>>,
}

/// The rows of the view that `scope` takes, top to bottom.
fn rows(g: &HexGrid, scope: Scope, selected: &[Range<usize>]) -> Result<Vec<usize>, String> {
    let too_many = || format!("That is more than {MAX_ROWS} rows. Select fewer bytes.");
    let mut rows: Vec<usize> = vec![];
    match scope {
        Scope::View => rows.extend(g.rows_in_view().take(MAX_ROWS + 1)),
        Scope::Selection => {
            for r in selected {
                let from = g.row_of(r.start);
                let from = rows.last().map_or(from, |&done| from.max(done + 1));
                let to = g.row_of(r.end - 1);
                if to >= from && to - from >= MAX_ROWS - rows.len().min(MAX_ROWS) {
                    return Err(too_many());
                }
                rows.extend(from..=to);
            }
        }
    }
    if rows.len() > MAX_ROWS {
        return Err(too_many());
    }
    Ok(rows)
}

pub(crate) fn pdf(project: Option<&Project>, g: &HexGrid, scope: Scope) -> Result<Vec<u8>, String> {
    if project.is_some_and(|p| p.active_index() != g.element_index) {
        return Err("Memory changed. Open Print hex view again.".into());
    }
    let data = g.image.data();
    let selected = match scope {
        Scope::Selection if !g.has_selection() => return Err(NO_SELECTION.into()),
        Scope::Selection => g.selected_ranges(),
        Scope::View => std::iter::once(0..data.len()).collect(),
    };
    let chosen = |at: usize| selected.get(selected.partition_point(|r| r.end <= at)).is_some_and(|r| r.contains(&at));
    let (w, view) = (g.view.mode.width(), &g.view);
    let mut lines = vec![];
    for row in rows(g, scope, &selected)? {
        let start = g.row_start(row);
        let cells: Vec<_> = (0..g.columns)
            .map(|c| {
                let at = usize::try_from(start + (c * w) as i64).ok().filter(|&at| chosen(at))?;
                let value = g.image.read(at, view.mode)?;
                let mut text = String::new();
                if view.is_plain_hex8() {
                    text = format!("{value:02X}");
                } else {
                    view.format_cell(value, g.image.read_baseline(at, view.mode).unwrap_or(value), &mut text);
                }
                Some((text, g.image.is_changed(at, w)))
            })
            .collect();
        if cells.iter().any(Option::is_some) {
            lines.push(Line { start, cells });
        }
    }
    if lines.is_empty() {
        return Err("Nothing to print here.".into());
    }
    Ok(layout(project, g, scope, &lines))
}

fn layout(project: Option<&Project>, g: &HexGrid, scope: Scope, lines: &[Line]) -> Vec<u8> {
    let (w, columns, data) = (g.view.mode.width(), g.columns, g.image.data());
    let changed = rgb(Colours::for_theme(ThemeKind::Light).changed);
    let mut pdf = Pdf::titled(fsio::now_utc(), "Hex view     /     Working image");
    pdf.line("Hex view", 18, INK);
    for (label, value) in project.map(|p| belongs_to(p, data)).unwrap_or_default() {
        pdf.pair(&label, &value);
    }
    pdf.pair("Printed", if scope == Scope::View { "The rows in view" } else { "The selection" });
    pdf.pair("Cells", &format!("{}, {columns} to a row", g.view.mode.label()));
    pdf.pair("Addresses", if g.marks.logical { "Logical (CPU)" } else { "File offsets" });
    pdf.line("A changed value has a bar under it.", 9, GREY);
    pdf.y -= 6;

    let address = |at: i64| {
        let at = at.max(0);
        if g.marks.logical { g.address_label(at) } else { format!("{at:08X}") }
    };
    let address_w = lines.iter().map(|l| pdf.width(SIZE, &address(l.start))).max().unwrap_or(0).max(pdf.width(SIZE, "Address")) + 10;
    let texts = lines.iter().flat_map(|l| l.cells.iter().flatten());
    let cell_w = texts.map(|(t, _)| pdf.width(SIZE, t)).max().unwrap_or(0).max(10) + 4;
    // A row too wide for the page goes on as further printed lines.
    let mut per = columns.max(1);
    while per > 1 && address_w + per as i32 * (cell_w + w as i32 * LETTER) + 10 > WIDTH {
        per = per.div_ceil(2);
    }
    let cells_at = LEFT + address_w;
    let text_at = cells_at + per as i32 * cell_w + 10;

    let headings = |pdf: &mut Pdf| {
        pdf.text(LEFT, pdf.y, SIZE, TEAL, "Address", address_w);
        for c in 0..per {
            pdf.text_right(cells_at + (c as i32 + 1) * cell_w - 2, pdf.y, SIZE, TEAL, &format!("+{:X}", c * w), cell_w);
        }
        pdf.text(text_at, pdf.y, SIZE, TEAL, "Text", 60);
        pdf.y -= ROW + 3;
    };
    headings(&mut pdf);
    for line in lines {
        for (part, cells) in line.cells.chunks(per).enumerate() {
            if cells.iter().all(Option::is_none) {
                continue;
            }
            if pdf.y < 59 {
                pdf.page();
                headings(&mut pdf);
            }
            let first = line.start + (part * per * w) as i64;
            pdf.text(LEFT, pdf.y, SIZE, GREY, &address(first), address_w);
            for (c, cell) in cells.iter().enumerate() {
                let Some((text, differs)) = cell else { continue };
                let right = cells_at + (c as i32 + 1) * cell_w - 2;
                pdf.text_right(right, pdf.y, SIZE, if *differs { &changed } else { INK }, text, cell_w);
                if *differs {
                    pdf.rect(right - cell_w + 4, pdf.y - 3, cell_w - 4, 1, &changed);
                }
                let off = (first + (c * w) as i64).max(0) as usize;
                for (i, &b) in data.iter().skip(off).take(w).enumerate() {
                    let letter = if (0x20..0x7F).contains(&b) { (b as char).to_string() } else { ".".into() };
                    pdf.text(text_at + ((c * w + i) as i32) * LETTER, pdf.y, SIZE, INK, &letter, 20);
                }
            }
            pdf.y -= ROW;
        }
    }
    pdf.finish()
}
