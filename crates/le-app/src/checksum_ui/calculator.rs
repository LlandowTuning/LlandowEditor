//! The checksum calculator: every built-in sum and CRC over a range, and where
//! the file already holds each result. A match fills in the new block form for
//! the user to review and add. Nothing is added or written here (CHK-4).
use super::*;
use crate::app::document::DocumentStamp;
use checksum::calculator::{self, Method, Outcome, Place};

/// Places listed for each algorithm.
const PLACES: usize = 5;
/// Separate ranges one calculation takes: more than any real checksum covers.
const MAX_RANGES: usize = 256;

type Answer = Result<Vec<Result<Outcome, String>>, String>;

#[derive(Default)]
pub(super) struct Calculator {
    open: bool,
    /// Inclusive hex ranges, as in the form.
    ranges: String,
    problem: Option<String>,
    job: Option<(Asked, Background<Answer>)>,
    done: Option<(Asked, Vec<Result<Outcome, String>>)>,
    /// The selection when it was last looked at, so that opening the window
    /// again keeps the results until something else is selected.
    selection: String,
    /// The form as a match last filled it in, so that another match may replace it.
    filled: Option<Form>,
}

/// What a result is for.
struct Asked {
    ranges: String,
    document: DocumentStamp,
}

/// The block form for one match.
pub(super) fn form_for(ranges: &str, preset: usize, place: &Place) -> Form {
    Form {
        typed: true,
        ranges: ranges.to_string(),
        preset,
        complement: place.complement,
        storage: format!("{:X}", place.offset),
        order: place.order,
        ..Form::default()
    }
}

fn methods() -> Vec<Method> {
    presets().into_iter().enumerate().map(|(i, (_, algorithm))| Method { algorithm, with_complement: i == MULTIPOINT_INDEX }).collect()
}

/// How a match is stored, in the words of the form.
fn stored_as(place: &Place, width: usize) -> String {
    let form = COMPLEMENTS.iter().find(|(c, _)| *c == place.complement).map_or("", |(_, t)| t);
    if width == 1 { form.to_string() } else { format!("{}, {form}", place.order.label()) }
}

/// The selection as text. Empty when it has more ranges than one calculation takes.
fn selection_text(grid: &HexGrid) -> String {
    let ranges = grid.selected_ranges();
    if ranges.len() > MAX_RANGES { String::new() } else { ranges_text(&ranges) }
}

impl Calculator {
    /// Another memory or project: the results are not about it.
    pub(super) fn forget(&mut self) {
        *self = Self { open: self.open, ..Self::default() };
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }

    #[cfg(test)]
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub(super) fn has_results(&self) -> bool {
        self.done.is_some()
    }

    #[cfg(test)]
    pub(super) fn typed(&self) -> &str {
        &self.ranges
    }

    #[cfg(test)]
    pub(super) fn type_ranges(&mut self, text: &str) {
        self.ranges = text.into();
    }

    #[cfg(test)]
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Open the window, on the selection when there is one.
    pub(super) fn start(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.open = true;
        // A calculation on its way is shown when it ends. It is not started again.
        if !grid.has_selection() || self.job.is_some() {
            return;
        }
        let seen = std::mem::take(&mut self.selection);
        let current = self.done.as_ref().is_some_and(|(asked, _)| asked.document.matches(grid, project));
        if current && seen == selection_text(grid) {
            self.selection = seen;
            return;
        }
        self.use_selection(ctx, grid, project);
    }

    fn use_selection(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        let ranges = grid.selected_ranges();
        if ranges.len() > MAX_RANGES {
            self.problem = Some(format!("The selection has {} separate ranges. Select {MAX_RANGES} or fewer.", ranges.len()));
            return;
        }
        self.ranges = ranges_text(&ranges);
        self.selection.clone_from(&self.ranges);
        self.calculate(ctx, grid, project);
    }

    fn calculate(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.job = None;
        self.done = None;
        let ranges = match selected::parse_ranges(&self.ranges, grid.image.len()) {
            Ok(ranges) if ranges.len() <= MAX_RANGES => ranges,
            Ok(ranges) => {
                self.problem = Some(format!("{} ranges is too many. Enter {MAX_RANGES} or fewer.", ranges.len()));
                return;
            }
            Err(why) => {
                self.problem = Some(why);
                return;
            }
        };
        self.problem = None;
        let image = grid.image.data().to_vec();
        let asked = Asked { ranges: self.ranges.clone(), document: DocumentStamp::capture(grid, project) };
        self.job = Some((asked, spawn(ctx, move || calculator::calculate(&image, &ranges, &methods(), PLACES))));
    }

    fn poll(&mut self) {
        let Some((asked, job)) = self.job.take() else { return };
        match job.answer("The calculation stopped after an internal error.") {
            None => self.job = Some((asked, job)),
            Some(Ok(outcomes)) => self.done = Some((asked, outcomes)),
            Some(Err(why)) => self.problem = Some(why),
        }
    }
}

impl ChecksumWindow {
    /// Draw the calculator, and take a match the user chose into the form.
    pub(super) fn show_calculator(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>) {
        self.calculator.poll();
        if !self.calculator.open {
            return;
        }
        // Edit is refused over a draft for the same reason. A form an earlier match filled in may go.
        let refused = if !self.can_save(project) {
            Some("Read-only project")
        } else if self.has_pending_changes() && self.calculator.filled.as_ref() != Some(&self.form) || self.form.editing.is_some() {
            Some("Save or cancel the current changes first.")
        } else {
            None
        };
        let mut open = true;
        let mut chosen = None;
        let calc = &mut self.calculator;
        dialog::window(ctx, "Checksum calculator").open(&mut open).resizable(true).default_size([740., 460.]).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            let mut go = false;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Ranges (hex, inclusive)");
                let edit = egui::TextEdit::singleline(&mut calc.ranges).hint_text("10-1F, 40-55").font(egui::TextStyle::Monospace);
                let edit = ui.add(edit.desired_width(200.)).labelled_by(label.id);
                go = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                go |= dialog::primary(ui, "Calculate", calc.job.is_none()).clicked();
                let wait = if calc.job.is_some() { "A calculation is running." } else { "Select bytes in the hex view first." };
                if dialog::secondary(ui, "Calculate selection", grid.has_selection() && calc.job.is_none())
                    .on_disabled_hover_text(wait)
                    .clicked()
                {
                    calc.use_selection(ctx, grid, project);
                }
                if calc.job.is_some() {
                    ui.spinner();
                }
            });
            if go && calc.job.is_none() {
                calc.calculate(ctx, grid, project);
            }
            if let Some(problem) = &calc.problem {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
            }
            let Some((asked, outcomes)) = &calc.done else {
                if calc.job.is_none() && calc.problem.is_none() {
                    ui.weak("Enter the bytes a checksum covers. Leave out the bytes that store it.");
                }
                return;
            };
            let stale = !asked.document.matches(grid, project);
            if stale {
                kit::notice(ui, icon::WARNING, pal().warning(), "The file changed after this calculation. Calculate again.");
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Results over");
                ui.monospace(&asked.ranges);
            });
            let refused = if stale { Some("Calculate again first.") } else { refused };
            egui::ScrollArea::both().id_salt("checksum-calculator").auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("checksum calculator").num_columns(3).striped(true).spacing([14., 6.]).show(ui, |ui| {
                    for h in ["Algorithm", "Result", "Stored at"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for (preset, ((name, algorithm), outcome)) in presets().iter().zip(outcomes).enumerate() {
                        ui.label(name);
                        match outcome {
                            Ok(o) => {
                                ui.monospace(format!("{:0w$X}", o.value, w = o.width * 2));
                                if let Some(place) = places(ui, name, algorithm, o, refused) {
                                    chosen = Some(form_for(&asked.ranges, preset, &place));
                                }
                            }
                            Err(why) => {
                                ui.weak("none");
                                ui.weak(why);
                            }
                        }
                        ui.end_row();
                    }
                });
            });
        });
        calc.open = open;
        if let Some(form) = chosen {
            // Out of the way: the user reviews the form in the Checksums window.
            calc.open = false;
            calc.filled = Some(form.clone());
            self.form = form;
            self.show_form = true;
            self.problem = None;
        }
    }
}

/// The places of one result. Returns the one whose button was pressed.
fn places(ui: &mut egui::Ui, name: &str, algorithm: &Algorithm, outcome: &Outcome, refused: Option<&str>) -> Option<Place> {
    if outcome.too_common {
        ui.weak("too common to search").on_hover_text("A result of only 00 and FF bytes is found all over a file by chance.");
        return None;
    }
    if outcome.places.is_empty() {
        ui.weak("not found");
        return None;
    }
    let mut chosen = None;
    ui.vertical(|ui| {
        for place in &outcome.places {
            ui.horizontal(|ui| {
                // The form complements sums only: a CRC has its own final inversion.
                let refused = if place.complement != Complement::None && !matches!(algorithm, Algorithm::Sum(_)) {
                    Some("A block stores a CRC as is. This inverted or negated copy cannot be made into a block.")
                } else {
                    refused
                };
                // The button first: the text after it is long enough to run off a narrow window.
                let button = ui.add_enabled(refused.is_none(), egui::Button::new("Use…").small());
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, refused.is_none(), format!("Use {name} at {:X}", place.offset))
                });
                let button = button.on_hover_text("Fill in the new block form with this match, to review and add");
                if button.on_disabled_hover_text(refused.unwrap_or_default()).clicked() {
                    chosen = Some(*place);
                }
                ui.monospace(format!("{:X}", place.offset));
                ui.label(stored_as(place, outcome.width));
                if place.in_range {
                    ui.colored_label(pal().warning(), "inside the range").on_hover_text(
                        "A block leaves out the bytes that store its checksum, so over this range it will usually give another result.",
                    );
                }
            });
        }
        if outcome.more {
            ui.weak("and more places")
                .on_hover_text("Places next to the range are listed first, then the others from the start of the file.");
        }
    });
    chosen
}
