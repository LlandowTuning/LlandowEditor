//! Saved changes that travel: "Save changes as a file…" and "Apply changes
//! from a file…" of the differences list.
//!
//! Saving writes the changed runs (address, the bytes from before, the new
//! bytes) as a definition file with one patch (`le_core::changes_file`).
//! Applying shows every run of such a file against the open file before
//! anything is written: it fits, is already applied, does not fit, or lies
//! outside the file. Only ticked runs that fit are written, as one undo step
//! through the hex view's ordinary commit, so checksum storage, the checksum
//! review and a read-only project all hold. Nothing looks for a moved place.

use std::ops::Range;
use std::path::Path;

use eframe::egui::{self, RichText};
use le_core::changes_file::{self, ChangesFile, Fit};
use le_core::checksum::Registry;
use le_core::project::Project;
use le_core::project::fsio::{atomic_write, read_bounded, sha256_hex};
use le_ui::dialog;

use crate::app::document::DocumentStamp;
use crate::compare::protection::{self, Location};
use crate::grid::HexGrid;

/// Bytes of a run shown in a row before "…".
const SHOWN_BYTES: usize = 6;

/// "1 run", "2 runs".
fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn hex(bytes: &[u8]) -> String {
    let mut s = bytes.iter().take(SHOWN_BYTES).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
    if bytes.len() > SHOWN_BYTES {
        s.push('…');
    }
    s
}

/// The value bytes of the confirmed maps on the project's open file, sorted by
/// where they start, with the longest of them (to bound a search backwards).
struct MapBytes {
    ranges: Vec<(Range<usize>, String)>,
    longest: usize,
}

impl MapBytes {
    fn of(project: Option<&Project>) -> Self {
        let mut ranges = Vec::new();
        if let Some(p) = project {
            let element = &p.active_element().element_id;
            for (pack, on) in p.pack_list() {
                if !on {
                    continue;
                }
                for m in pack.maps.iter().filter(|m| !m.potential && &m.element_id == element) {
                    ranges.extend(m.cell_ranges().into_iter().map(|r| (r, m.name.clone())));
                }
            }
        }
        ranges.sort_by_key(|(r, _)| r.start);
        let longest = ranges.iter().map(|(r, _)| r.len()).max().unwrap_or(0);
        Self { ranges, longest }
    }

    /// The names of the maps with a value inside `run`, each once.
    fn names(&self, run: &Range<usize>) -> Vec<&str> {
        let from = self.ranges.partition_point(|(r, _)| r.start < run.start.saturating_sub(self.longest));
        let mut names: Vec<&str> = Vec::new();
        for (r, name) in self.ranges[from..].iter().take_while(|(r, _)| r.start < run.end) {
            if r.end > run.start && !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names
    }
}

struct SaveForm {
    name: String,
    note: String,
    in_selection: bool,
    /// What the last try said, and whether it failed.
    said: Option<(String, bool)>,
}

/// The text of a changes file for what differs in `grid` from what its
/// differences are shown against, with how many runs and bytes it holds.
fn saved_text(form: &SaveForm, project: Option<&Project>, grid: &HexGrid) -> Result<(String, usize, usize), String> {
    let within = if form.in_selection { grid.target_ranges() } else { Vec::new() };
    if form.in_selection && within.is_empty() {
        return Err("Nothing is selected.".into());
    }
    let (data, base) = (grid.image.data(), grid.image.baseline());
    let entries = changes_file::runs(data, base, &within);
    if entries.is_empty() {
        return Err(if form.in_selection { "Nothing inside the selection has changed." } else { "Nothing has changed." }.into());
    }
    let maps = MapBytes::of(project);
    let mut names: Vec<String> = Vec::new();
    for e in &entries {
        for n in maps.names(&e.range()) {
            if !names.iter().any(|have| have == n) {
                names.push(n.to_string());
            }
        }
    }
    let (runs, bytes) = (entries.len(), entries.iter().map(|e| e.patched.len()).sum());
    Ok((changes_file::write(&form.name, &form.note, &names, base, entries)?, runs, bytes))
}

/// Write the changes file to `path` (no dialog).
fn save_to(form: &SaveForm, project: Option<&Project>, grid: &HexGrid, path: &Path) -> Result<String, String> {
    let (text, runs, bytes) = saved_text(form, project, grid)?;
    atomic_write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!("Saved {} ({}) as {name}.", counted(runs, "run"), counted(bytes, "byte")))
}

struct Review {
    file_name: String,
    file: ChangesFile,
    ticked: Vec<bool>,
    /// Whether the file the changes were made from is the one this file's
    /// differences are shown against; `None` when the changes file does not say.
    same_source: Option<bool>,
    /// What the rest was worked out for: the document and the packs.
    basis: Option<(DocumentStamp, Option<u64>)>,
    fits: Vec<Fit>,
    /// The map names of each run, for display.
    maps: Vec<String>,
    refusal: Option<String>,
    said: Option<(String, bool)>,
}

impl Review {
    fn load(path: &Path, grid: &HexGrid) -> Result<Review, String> {
        let bytes = read_bounded(path, le_core::limits::MAX_DEFINITION_BYTES).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = changes_file::read(&bytes)?;
        let same_source = (!file.made_from_sha256.is_empty()).then(|| {
            let base = grid.image.baseline();
            base.len() as u64 == file.made_from_length && sha256_hex(base) == file.made_from_sha256
        });
        Ok(Review {
            file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            ticked: Vec::new(),
            file,
            same_source,
            basis: None,
            fits: Vec::new(),
            maps: Vec::new(),
            refusal: None,
            said: None,
        })
    }

    /// Judge every run again when the file or the packs changed. A run that
    /// fits is ticked the first time; later only ticks of runs that no longer fit are taken off.
    fn refresh(&mut self, project: Option<&Project>, grid: &HexGrid) {
        let generation = project.map(Project::pack_generation);
        if self.basis.as_ref().is_some_and(|(stamp, packs)| *packs == generation && stamp.matches(grid, project)) {
            return;
        }
        let first = self.basis.is_none();
        self.fits = self.file.fits(grid.image.data());
        self.refusal = self.file.refusal(grid.image.len(), &self.fits);
        if first {
            self.ticked = self.fits.iter().map(|f| *f == Fit::Fits && self.refusal.is_none()).collect();
        } else {
            for (on, fit) in self.ticked.iter_mut().zip(&self.fits) {
                *on &= *fit == Fit::Fits && self.refusal.is_none();
            }
        }
        let maps = MapBytes::of(project);
        self.maps = self
            .file
            .runs
            .iter()
            .map(|r| {
                let names = maps.names(&r.entry.range());
                match names.as_slice() {
                    [] => String::new(),
                    [one] => (*one).to_string(),
                    [one, rest @ ..] => format!("{one} +{}", rest.len()),
                }
            })
            .collect();
        self.basis = Some((DocumentStamp::capture(grid, project), generation));
    }

    fn count(&self, fit: Fit) -> usize {
        self.fits.iter().filter(|f| **f == fit).count()
    }

    /// Write the ticked runs as one undo step. Says what happened.
    fn apply(&mut self, project: Option<&Project>, grid: &mut HexGrid, registry: &Registry) -> Result<String, String> {
        self.refresh(project, grid);
        if let Some(p) = project {
            if !p.is_writable() || grid.element_index != p.active_index() {
                return Err("This project cannot be written to now. Nothing was written.".into());
            }
            let storage = Location::new(p, grid.element_index).read(registry)?;
            let ticked = self.file.runs.iter().zip(&self.ticked).filter(|(_, on)| **on);
            if let Some((run, _)) = ticked.into_iter().find(|(r, _)| protection::hit(&storage, r.entry.range())) {
                return Err(format!(
                    "The run at {:X} overlaps checksum storage. Untick it to apply the rest. Nothing was written.",
                    run.entry.address
                ));
            }
        }
        let change = self.file.propose(&grid.image, &self.ticked)?;
        if change.is_empty() {
            return Err("No ticked run needs writing.".into());
        }
        let (runs, bytes) = (change.patches.len(), change.patches.iter().map(|x| x.after.len()).sum());
        let before = grid.image.revision();
        grid.commit(change);
        if grid.image.revision() == before {
            return Err(grid.note.clone().unwrap_or_else(|| "Nothing was written.".into()));
        }
        Ok(format!("Wrote {} ({}) as one step. Ctrl+Z undoes it.", counted(runs, "run"), counted(bytes, "byte")))
    }
}

#[derive(Default)]
pub struct ChangesFileUi {
    save: Option<SaveForm>,
    review: Option<Review>,
    /// A file that could not be read, said in the differences list.
    pub(super) problem: Option<String>,
}

impl ChangesFileUi {
    /// Open the save form, named after nothing yet.
    pub(super) fn start_save(&mut self, grid: &HexGrid) {
        let in_selection = self.save.as_ref().is_some_and(|f| f.in_selection) && grid.has_selection();
        self.save = Some(SaveForm { name: String::new(), note: String::new(), in_selection, said: None });
    }

    /// Ask for a changes file and open its review.
    pub(super) fn pick(&mut self, grid: &HexGrid) {
        let picked = rfd::FileDialog::new()
            .set_title("Apply changes from a file")
            .add_filter("Saved changes (LlandowEditor definition)", &[le_core::ltdef::EXTENSION])
            .pick_file();
        if let Some(path) = picked {
            self.open_file(&path, grid);
        }
    }

    fn open_file(&mut self, path: &Path, grid: &HexGrid) {
        match Review::load(path, grid) {
            Ok(review) => {
                self.review = Some(review);
                self.problem = None;
            }
            Err(e) => self.problem = Some(format!("These changes cannot be read: {e}")),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, project: Option<&Project>, grid: &mut HexGrid, registry: &Registry) {
        self.save_window(ctx, project, grid);
        self.review_window(ctx, project, grid, registry);
    }

    fn save_window(&mut self, ctx: &egui::Context, project: Option<&Project>, grid: &mut HexGrid) {
        let Some(form) = &mut self.save else { return };
        let has_selection = grid.has_selection();
        let (count, bytes) = {
            let d = grid.diffs();
            (d.len(), d.bytes())
        };
        let (mut open, mut save, mut close) = (true, false, false);
        dialog::window(ctx, "Save changes as a file").open(&mut open).collapsible(false).default_width(440.0).show(ctx, |ui| {
            ui.label(format!("{} ({}) differ from {}.", counted(count, "run"), counted(bytes, "byte"), grid.image.baseline_label()));
            ui.horizontal(|ui| {
                let label = ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut form.name).hint_text("What these changes are").desired_width(300.0))
                    .labelled_by(label.id);
            });
            let label = ui.label("Note");
            ui.add(egui::TextEdit::multiline(&mut form.note).desired_rows(3).desired_width(f32::INFINITY)).labelled_by(label.id);
            ui.add_enabled(has_selection, egui::Checkbox::new(&mut form.in_selection, "Only inside the selection"))
                .on_hover_text("Only the changed bytes inside the hex view's selection");
            if !has_selection {
                form.in_selection = false;
            }
            ui.label(
                RichText::new(
                    "The file holds bytes of your ECU file: for every changed run its address, the bytes from before and the new bytes. \
                     It is saved on this computer only.",
                )
                .weak(),
            );
            match &form.said {
                Some((text, true)) => crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, text),
                Some((text, false)) => {
                    ui.label(text);
                }
                None => {}
            }
            dialog::actions(ui, |ui| {
                close = dialog::secondary(ui, "Close", true).clicked();
                save = dialog::primary(ui, "Save…", !form.name.trim().is_empty() && count > 0)
                    .on_hover_text("Choose where the file goes")
                    .clicked();
            });
        });
        if save {
            // Refuse before asking where when there is nothing to write.
            form.said = match saved_text(form, project, grid) {
                Err(e) => Some((e, true)),
                Ok(_) => rfd::FileDialog::new()
                    .set_title("Save changes as a file")
                    .add_filter("Saved changes (LlandowEditor definition)", &[le_core::ltdef::EXTENSION])
                    .set_file_name(le_core::ltdef::file_name(form.name.trim()))
                    .save_file()
                    .map(|path| match save_to(form, project, grid, &path) {
                        Ok(text) => (text, false),
                        Err(e) => (e, true),
                    }),
            };
        }
        if close || !open {
            self.save = None;
        }
    }

    fn review_window(&mut self, ctx: &egui::Context, project: Option<&Project>, grid: &mut HexGrid, registry: &Registry) {
        let Some(review) = &mut self.review else { return };
        review.refresh(project, grid);
        let (mut open, mut apply, mut close) = (true, false, false);
        let mut jump = None;
        dialog::window(ctx, "Apply changes from a file").open(&mut open).default_size([640.0, 460.0]).show(ctx, |ui| {
            dialog::heading(ui, &review.file.name);
            if !review.file.note.is_empty() {
                ui.label(&review.file.note);
            }
            for (_, description) in review.file.patches.iter().filter(|(_, d)| !d.is_empty()).take(3) {
                ui.label(RichText::new(description).weak())
                    .on_hover_text("As the file says. The Map column shows this project's own maps.");
            }
            let source = match review.same_source {
                Some(true) => format!("Made from the file this one is compared with ({}).", grid.image.baseline_label()),
                Some(false) => format!("Made from another file, of {} bytes.", review.file.made_from_length),
                None => format!("Made from a file of {} bytes.", review.file.made_from_length),
            };
            ui.label(RichText::new(format!("{}  ·  {source}", review.file_name)).weak());
            for note in &review.file.notes {
                ui.label(RichText::new(note).weak());
            }
            let mut summary = format!("{}: {} fit", counted(review.fits.len(), "run"), review.count(Fit::Fits));
            for fit in [Fit::Applied, Fit::Differs, Fit::Outside, Fit::Unchecked] {
                let n = review.count(fit);
                if n > 0 {
                    summary.push_str(&format!(", {n} {}", fit.label()));
                }
            }
            ui.label(summary);
            if let Some(why) = &review.refusal {
                crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, why);
            }
            let can_tick = review.refusal.is_none();
            ui.horizontal(|ui| {
                if ui.add_enabled(can_tick, egui::Button::new("Tick all that fit")).clicked() {
                    for (on, fit) in review.ticked.iter_mut().zip(&review.fits) {
                        *on = *fit == Fit::Fits;
                    }
                }
                if ui.button("Untick all").clicked() {
                    review.ticked.fill(false);
                }
            });
            ui.separator();
            let row_h = (ui.text_style_height(&egui::TextStyle::Monospace) + 4.0).max(ui.spacing().interact_size.y);
            let height = (ui.available_height() - 86.0).max(96.0);
            egui::ScrollArea::both().max_height(height).auto_shrink([false, false]).show_rows(
                ui,
                row_h,
                review.file.runs.len(),
                |ui, rows| {
                    for i in rows {
                        let (run, fit) = (&review.file.runs[i], review.fits[i]);
                        let e = &run.entry;
                        ui.horizontal(|ui| {
                            let tick = ui
                                .add_enabled(can_tick && fit == Fit::Fits, egui::Checkbox::without_text(&mut review.ticked[i]))
                                .on_disabled_hover_text("Only a run that fits can be applied");
                            let on = review.ticked[i];
                            tick.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("Apply the run at {:08X}", e.address))
                            });
                            let place = format!("{:08X}  {:>5} B", e.address, e.patched.len());
                            if ui
                                .add(egui::Button::new(RichText::new(place).monospace()).frame(false))
                                .on_hover_text("Show it in the hex view")
                                .clicked()
                            {
                                jump = Some(e.range());
                            }
                            let colour = match fit {
                                Fit::Fits => crate::theme::pal().success(),
                                Fit::Applied => ui.visuals().weak_text_color(),
                                _ => ui.visuals().warn_fg_color,
                            };
                            ui.colored_label(colour, fit.label());
                            let mut bytes = if e.original.is_empty() {
                                hex(&e.patched)
                            } else {
                                format!("{} → {}", hex(&e.original), hex(&e.patched))
                            };
                            if fit == Fit::Differs
                                && let Some(now) = grid.image.data().get(e.range())
                            {
                                bytes.push_str(&format!("   the file holds {}", hex(now)));
                            }
                            ui.monospace(bytes);
                            if !review.maps[i].is_empty() {
                                ui.label(&review.maps[i]);
                            }
                            if review.file.patches.len() > 1 {
                                ui.label(RichText::new(&review.file.patches[run.patch].0).weak());
                            }
                        });
                    }
                },
            );
            match &review.said {
                Some((text, true)) => crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, text),
                Some((text, false)) => {
                    ui.label(text);
                }
                None => {}
            }
            let ticked = review.ticked.iter().filter(|on| **on).count();
            dialog::actions(ui, |ui| {
                close = dialog::secondary(ui, "Close", true).clicked();
                apply = dialog::primary(ui, &format!("Apply {}", counted(ticked, "run")), ticked > 0)
                    .on_hover_text("Write the ticked runs as one step (Ctrl+Z undoes it). Runs that do not fit are never written.")
                    .clicked();
            });
        });
        if let Some(range) = jump
            && range.end <= grid.image.len()
        {
            grid.jump(range.start);
            grid.select_ranges(vec![range]);
        }
        if apply {
            review.said = Some(match review.apply(project, grid, registry) {
                Ok(text) => (text, false),
                Err(e) => (e, true),
            });
        }
        if close || !open {
            self.review = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_saved_from_one_project_are_reviewed_and_applied_to_another_as_one_step() {
        let dir = tempfile::tempdir().unwrap();
        let stock: Vec<u8> = (0u8..64).collect();
        let donor = Project::create(&dir.path().join("donor.ltproj"), "donor", stock.clone()).unwrap();
        let mut g = crate::app::session::project_grid(&donor, 1.);
        for (at, bytes) in [(4usize, &[0xA0u8, 0xA1][..]), (40, &[0xC0][..])] {
            let edit = le_core::edit::Proposal::bytes(&g.image, at, bytes, "type").unwrap();
            g.commit(edit);
        }
        let tuned = g.image.data().to_vec();
        let path = dir.path().join("stage.ltdef");
        let form = SaveForm { name: "Stage 1".into(), note: "a note".into(), in_selection: false, said: None };
        assert!(save_to(&form, Some(&donor), &g, &path).unwrap().starts_with("Saved 2 runs (3 bytes)"));

        // A second project of the same file, with the byte of the second run already different.
        let mut other = stock.clone();
        other[40] = 0x77;
        let p = Project::create(&dir.path().join("other.ltproj"), "other", other.clone()).unwrap();
        let mut g = crate::app::session::project_grid(&p, 1.);
        let mut review = Review::load(&path, &g).unwrap();
        review.refresh(Some(&p), &g);
        assert_eq!(review.fits, [Fit::Fits, Fit::Differs]);
        assert_eq!(review.ticked, [true, false], "only what fits is ticked");
        let registry = Registry::default();
        review.apply(Some(&p), &mut g, &registry).unwrap();
        assert_eq!(&g.image.data()[4..6], &tuned[4..6]);
        assert_eq!(g.image.data()[40], 0x77, "the run that does not fit is not written");
        review.refresh(Some(&p), &g);
        assert_eq!(review.fits, [Fit::Applied, Fit::Differs]);
        g.undo();
        assert_eq!(g.image.data(), other, "one undo takes the whole apply back");

        // Both windows draw, and the review names each state.
        use egui_kittest::kittest::Queryable;
        let form = SaveForm { name: String::new(), note: String::new(), in_selection: false, said: None };
        let ui = ChangesFileUi { save: Some(form), review: Some(review), problem: None };
        let mut h = egui_kittest::Harness::builder().with_size([1100., 800.]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (windows, p, g, registry): &mut (ChangesFileUi, Project, HexGrid, Registry)| windows.show(ui.ctx(), Some(p), g, registry),
            (ui, p, g, registry),
        );
        h.run_steps(3);
        h.get_by_label("does not fit");
        // The tick of the run that was applied and undone stays off until the user ticks it again.
        h.get_by_label("Apply 0 runs");
        h.get_by_label("Tick all that fit").click();
        h.run_steps(3);
        h.get_by_label("Apply 1 run");
        h.get_by_label("Only inside the selection");
    }
}
