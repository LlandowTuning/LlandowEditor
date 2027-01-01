//! A map as printed pages: what it is, then its table. A table wider than the
//! page is split into blocks of columns, each with the row axis again, and one
//! longer than a page repeats the column axis.
use super::pdf::{GREY, INK, Pdf, TEAL};
use eframe::egui::Color32;
use le_core::project::fsio;

/// A breakpoint over a column or beside a row.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Head {
    pub text: String,
    pub changed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Cell {
    pub text: String,
    pub changed: bool,
    /// The colour behind the value, as it shows on white.
    pub fill: Option<Color32>,
    /// The value's colour, where the fill asks for another than plain text.
    pub ink: Option<Color32>,
}

/// A map as its window shows it.
#[derive(Default)]
pub(crate) struct MapSheet {
    pub name: String,
    /// Label and value, in the order printed.
    pub facts: Vec<(String, String)>,
    pub columns: usize,
    /// One per column, or none where the axis says nothing.
    pub x: Vec<Head>,
    /// One per row, or none.
    pub y: Vec<Head>,
    /// Row by row.
    pub cells: Vec<Cell>,
    /// The colour of a changed value and of the bar under it.
    pub changed: Color32,
}

/// The most cells one document holds.
pub(crate) const MAX_CELLS: usize = 65_536;

const SIZE: i32 = 8;
const ROW: i32 = 12;
const LEFT: i32 = 40;
const WIDTH: i32 = 515;
const BOTTOM: i32 = 59;
const HEAD: &str = "0.90 0.93 0.95";

pub(super) fn rgb(c: Color32) -> String {
    let part = |v: u8| f32::from(v) / 255.0;
    format!("{:.2} {:.2} {:.2}", part(c.r()), part(c.g()), part(c.b()))
}

impl MapSheet {
    pub(crate) fn pdf(&self) -> Result<Vec<u8>, String> {
        let columns = self.columns;
        if columns == 0 || self.cells.is_empty() {
            return Err("This map has no cells to print.".into());
        }
        if self.cells.len() > MAX_CELLS {
            return Err(format!("This map has {} cells; at most {MAX_CELLS} can be printed.", self.cells.len()));
        }
        let rows = self.cells.len().div_ceil(columns);
        let changed = rgb(self.changed);
        let mut pdf = Pdf::titled(fsio::now_utc(), &format!("Map     /     {}", self.name));
        pdf.line(&self.name, 18, INK);
        for (label, value) in &self.facts {
            pdf.pair(label, value);
        }
        if self.cells.iter().any(|c| c.changed) || self.x.iter().chain(&self.y).any(|h| h.changed) {
            pdf.line("A changed value has a bar under it.", 9, GREY);
        }
        pdf.y -= 6;

        let widest = |pdf: &Pdf, texts: &mut dyn Iterator<Item = &str>| texts.map(|t| pdf.width(SIZE, t)).max().unwrap_or(0);
        let head = if self.y.is_empty() { 0 } else { (widest(&pdf, &mut self.y.iter().map(|h| h.text.as_str())) + 10).min(120) };
        let mut texts = self.cells.iter().map(|c| c.text.as_str()).chain(self.x.iter().map(|h| h.text.as_str()));
        let cell = (widest(&pdf, &mut texts) + 8).clamp(22, WIDTH - head);
        let per_block = ((WIDTH - head) / cell).max(1) as usize;

        for first in (0..columns).step_by(per_block) {
            let last = (first + per_block).min(columns);
            let caption = (per_block < columns).then(|| format!("Columns {} to {last} of {columns}", first + 1));
            let header = ROW * (i32::from(caption.is_some()) + i32::from(!self.x.is_empty()));
            // Keep a block in one piece where a page can hold it.
            let whole = header + ROW * rows as i32;
            if pdf.y - whole < BOTTOM && whole <= 760 - BOTTOM {
                pdf.page();
            }
            let mut row = 0;
            while row < rows {
                if pdf.y - header - ROW < BOTTOM {
                    pdf.page();
                }
                if let Some(caption) = &caption {
                    pdf.text(LEFT, pdf.y, SIZE, GREY, caption, WIDTH);
                    pdf.y -= ROW;
                }
                if !self.x.is_empty() {
                    for (n, h) in self.x[first..last].iter().enumerate() {
                        let x = LEFT + head + n as i32 * cell;
                        self.head_cell(&mut pdf, x, cell, h, &changed);
                    }
                    pdf.y -= ROW;
                }
                while row < rows && pdf.y >= BOTTOM {
                    if let Some(h) = self.y.get(row) {
                        self.head_cell(&mut pdf, LEFT, head, h, &changed);
                    }
                    for column in first..last {
                        let Some(value) = self.cells.get(row * columns + column) else { continue };
                        let x = LEFT + head + (column - first) as i32 * cell;
                        if let Some(fill) = value.fill {
                            pdf.rect(x, pdf.y - 3, cell - 1, ROW - 1, &rgb(fill));
                        }
                        let ink = match value.ink {
                            Some(ink) => rgb(ink),
                            None if value.changed => changed.clone(),
                            None => INK.to_string(),
                        };
                        pdf.text_right(x + cell - 3, pdf.y, SIZE, &ink, &value.text, cell - 4);
                        if value.changed {
                            pdf.rect(x + 2, pdf.y - 3, cell - 5, 1, &changed);
                        }
                    }
                    pdf.y -= ROW;
                    row += 1;
                }
            }
            pdf.y -= 8;
        }
        Ok(pdf.finish())
    }

    fn head_cell(&self, pdf: &mut Pdf, x: i32, width: i32, head: &Head, changed: &str) {
        pdf.rect(x, pdf.y - 3, width, ROW, HEAD);
        let ink = if head.changed { changed } else { TEAL };
        pdf.text_right(x + width - 3, pdf.y, SIZE, ink, &head.text, width - 4);
        if head.changed {
            pdf.rect(x + 2, pdf.y - 3, width - 5, 1, changed);
        }
    }
}
