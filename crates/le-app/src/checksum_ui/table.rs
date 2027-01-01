//! Checksum blocks read from a multipoint table: the user says where the table
//! is, the form lists what the reader makes of every entry, and the readable
//! ones are added as ordinary blocks. Nothing is searched for and no byte of
//! the file is written: where a table sits is particular to the ECU.

use super::*;
use crate::app::document::DocumentStamp;
use crate::maps_ui::props::parse_hex;

/// Entries read at once: more than any real table holds, and few enough to list.
const MAX_ENTRIES: usize = 1024;

/// The three fields as typed.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Fields {
    /// Where the table starts in the file, hex.
    pub(super) table: String,
    /// Decimal.
    pub(super) count: String,
    /// What the table's addresses count from, hex.
    pub(super) base: String,
}

/// One entry: the block it makes, or why the reader refuses it.
pub(super) type Entry = Result<Block, String>;

#[derive(Default)]
pub(super) struct TableBlocks {
    open: bool,
    pub(super) fields: Fields,
    /// What was last read, and what for, so the file is not walked every frame.
    preview: Option<(Fields, DocumentStamp, Result<Vec<Entry>, String>)>,
    /// The blocks the last Add put in, so that it can be taken back.
    added: Vec<Block>,
}

/// Hex as the other address fields take it, with or without the trailing h of the block form.
fn address(text: &str, what: &str) -> Result<u64, String> {
    parse_hex(text.trim().trim_end_matches(['h', 'H'])).map_err(|_| format!("The {what} is a hex number."))
}

/// Every entry the fields ask for. An entry past the end of the file ends the
/// list, as every later one is past it too.
pub(super) fn read(fields: &Fields, bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let table = usize::try_from(address(&fields.table, "table address")?).map_err(|_| "The table address is too large.")?;
    let base = u32::try_from(address(&fields.base, "base address")?).map_err(|_| "The base address is at most FFFFFFFF.")?;
    let count: usize = fields.count.trim().parse().ok().filter(|n| *n > 0).ok_or("The number of entries is a whole number from 1.")?;
    let mut out = Vec::new();
    for i in 0..count {
        if i == MAX_ENTRIES {
            return Err(format!("At most {MAX_ENTRIES} entries are read at once."));
        }
        out.push(checksum::read_multipoint_entry(bytes, table, i, base));
        let inside = i.checked_mul(16).and_then(|skip| table.checked_add(skip)?.checked_add(16)).is_some_and(|end| end <= bytes.len());
        if !inside {
            break;
        }
    }
    Ok(out)
}

fn blocks_word(n: usize) -> String {
    if n == 1 { "1 block".into() } else { format!("{n} blocks") }
}

impl TableBlocks {
    /// Another memory or project: the preview and the last Add are not about it.
    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    pub(super) fn open(&mut self) {
        self.open = true;
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// How many blocks Undo would take out. None once any of them was edited or removed.
    pub(super) fn can_undo(&self, file: &ChecksumsFile) -> Option<usize> {
        (!self.added.is_empty() && self.added.iter().all(|b| file.blocks.contains(b))).then_some(self.added.len())
    }

    pub(super) fn undo_label(n: usize) -> String {
        format!("Undo adding {}", blocks_word(n))
    }

    fn refresh(&mut self, grid: &HexGrid, project: Option<&Project>) {
        let current = self.preview.as_ref().is_some_and(|(asked, stamp, _)| asked == &self.fields && stamp.matches(grid, project));
        if !current {
            let found = read(&self.fields, grid.image.data());
            self.preview = Some((self.fields.clone(), DocumentStamp::capture(grid, project), found));
        }
    }
}

impl ChecksumWindow {
    /// Add the blocks as one change to the settings, in the state a block made
    /// by hand starts in: unchecked, and nothing written to the file.
    pub(super) fn add_table_blocks(&mut self, found: &[Entry], project: Option<&Project>) -> bool {
        let blocks: Vec<Block> = found
            .iter()
            .flatten()
            .map(|read| {
                // An id of its own: the reader's depends only on the address, so
                // adding a table twice or in two memories would repeat it.
                let ranges = read.ranges.iter().map(|s| s.range()).collect();
                let mut block = Block::new(read.name.clone(), read.algorithm.clone(), ranges, read.storage.clone());
                block.element_id = self.element.clone();
                block
            })
            .collect();
        if blocks.is_empty() {
            return false;
        }
        let previous = self.file.clone();
        self.file.blocks.extend(blocks.iter().cloned());
        if !self.save(previous, project) {
            return false;
        }
        self.job = None;
        self.checked = None;
        self.problem = None;
        self.table.added = blocks;
        true
    }

    /// Take out the blocks the last Add put in, in one change.
    pub(super) fn undo_table_blocks(&mut self, project: Option<&Project>) {
        if self.table.can_undo(&self.file).is_none() {
            return;
        }
        let previous = self.file.clone();
        self.file.blocks.retain(|b| !self.table.added.contains(b));
        if self.save(previous, project) {
            self.job = None;
            self.checked = None;
            self.problem = None;
            self.reports.retain(|r| !self.table.added.iter().any(|b| b.id == r.block_id));
            self.table.added.clear();
        }
    }

    /// Draw the form and its preview.
    pub(super) fn show_table(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        if !self.table.open {
            return;
        }
        let writable = self.can_save(project);
        let mut open = true;
        let mut add = false;
        let table = &mut self.table;
        let problem = self.problem.as_deref();
        dialog::window(ctx, "Blocks from a table").open(&mut open).resizable(true).default_size([520., 440.]).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.label("The editor does not look for the table: where it is and its base address depend on the ECU.");
            egui::Grid::new("multipoint table form").num_columns(2).spacing([14., 7.]).show(ui, |ui| {
                let fields = &mut table.fields;
                for (name, value, hint) in [
                    ("Table starts at (hex, in the file)", &mut fields.table, ""),
                    ("Number of entries", &mut fields.count, ""),
                    ("Base address (hex)", &mut fields.base, "0 if addresses are file offsets"),
                ] {
                    let label = ui.label(name);
                    let edit = egui::TextEdit::singleline(value).hint_text(hint).font(egui::TextStyle::Monospace);
                    ui.add(edit.desired_width(ui.available_width().clamp(110., 220.))).labelled_by(label.id);
                    ui.end_row();
                }
            });
            ui.weak(
                "Each entry is 16 bytes: start, end (inclusive), sum and inverted sum, 32-bit LoHi. \
                 Each becomes a multipoint block, which Edit can change. No byte of the file is written.",
            );
            if table.fields == Fields::default() {
                return;
            }
            table.refresh(grid, project);
            let Some((.., found)) = &table.preview else { return };
            let found = match found {
                Ok(found) => found,
                Err(why) => {
                    kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why);
                    return;
                }
            };
            let readable = found.iter().filter(|e| e.is_ok()).count();
            let refused = found.len() - readable;
            let row = ui.text_style_height(&egui::TextStyle::Monospace);
            let height = (ui.available_height() - ui.spacing().interact_size.y * 3.).max(row * 4.);
            egui::ScrollArea::both().id_salt("multipoint preview").max_height(height).auto_shrink([false, true]).show_rows(
                ui,
                row,
                found.len(),
                |ui, rows| {
                    for entry in &found[rows] {
                        match entry {
                            Ok(b) => {
                                let ranges = b.ranges.iter().map(|s| s.range()).collect::<Vec<_>>();
                                let covers = ranges.iter().map(|r| format!("{:X}–{:X}", r.start, r.end - 1)).collect::<Vec<_>>();
                                let line = format!("{} · {} · {} bytes", b.name, covers.join(", "), b.covered_len());
                                ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                            }
                            Err(why) => {
                                let line = egui::RichText::new(format!("refused · {why}")).monospace().color(pal().warning());
                                ui.add(egui::Label::new(line).extend());
                            }
                        }
                    }
                },
            );
            if refused > 0 {
                let left = if refused == 1 { "1 refused entry is".into() } else { format!("{refused} refused entries are") };
                ui.colored_label(pal().warning(), format!("{left} left out. Check the address, count and base."));
            }
            if let Some(problem) = problem {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
            }
            dialog::actions(ui, |ui| {
                let what = match readable {
                    0 => "Add blocks".into(),
                    n => format!("Add {}", blocks_word(n)),
                };
                let why = if writable { "No entry can be read." } else { "Read-only project" };
                add = dialog::primary(ui, &what, writable && readable > 0).on_disabled_hover_text(why).clicked();
            });
        });
        self.table.open = open;
        // A refused save says why above the button, and the preview is read again.
        if add
            && let Some((_, _, Ok(found))) = self.table.preview.take()
            && self.add_table_blocks(&found, project)
        {
            self.table.open = false;
        }
    }
}
