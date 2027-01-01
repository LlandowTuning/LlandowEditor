//! Approval lives on the document and is consumed once. Saving a form never
//! saves approval, selected files, image bytes, cursor or an account token.
use super::*;
use le_services::detect::{ParamInfo, ParamUi};
use le_ui::dialog;

type Parameters = BTreeMap<String, String>;
type Presets = BTreeMap<String, Parameters>;

pub(super) struct Approval {
    pub selection: bool,
    /// Which of the offered detectors the sheet shows and Scan runs.
    chosen: usize,
    /// What was typed for a detector the user has switched away from.
    set_aside: BTreeMap<usize, Parameters>,
    opened: u64,
    params: Parameters,
    cursor: usize,
    view: (le_core::DataMode, bool),
    ranges: Vec<std::ops::Range<usize>>,
    preset: String,
    message: String,
}

pub(super) enum Action {
    Wait,
    Cancel,
    Unavailable,
    /// Run the offered detector with this index, and no other.
    Start(usize),
}

/// What the sheet asks for: a native provider's own parameters, or the
/// `params` of a plugin's detector command.
enum Form<'a> {
    Native(Arc<dyn MapDetector>),
    Command(&'a Command),
}

/// What the sheet starts with for `source`: the defaults of its parameters.
pub(super) fn defaults(manager: &PluginManager, source: &DetectOption) -> Parameters {
    match &source.command {
        Some(key) => key
            .resolve(manager)
            .and_then(|(_, manifest)| manifest.command(&key.command))
            .map(|command| command.params.iter().map(|p| (p.id.clone(), p.default.clone())).collect())
            .unwrap_or_default(),
        None => {
            let ready = manager.services.ready_detectors().ready;
            ready.iter().find(|(info, _)| info.id == source.id).map(|(_, d)| default_params(&d.info())).unwrap_or_default()
        }
    }
}

impl Approval {
    pub(super) fn new(grid: &HexGrid, params: Parameters, selection: bool, opened: u64) -> Self {
        Self {
            selection,
            chosen: 0,
            set_aside: BTreeMap::new(),
            opened,
            params,
            cursor: grid.cursor,
            view: (grid.view.mode, grid.view.signed),
            ranges: grid.full_selection().ranges(&grid.layout()),
            preset: String::new(),
            message: String::new(),
        }
    }

    /// The values typed in the sheet, for a plugin detector command.
    pub(super) fn typed(&self) -> &Parameters {
        &self.params
    }

    /// Show another detector. What was typed for each is kept while the sheet is open.
    fn choose(&mut self, index: usize, defaults: Parameters) {
        let next = self.set_aside.remove(&index).unwrap_or(defaults);
        self.set_aside.insert(self.chosen, std::mem::replace(&mut self.params, next));
        self.chosen = index;
        self.preset.clear();
        self.message.clear();
    }

    pub(super) fn targeted(&self) -> bool {
        self.selection || self.params.get("mode").is_some_and(|m| m != "structure")
    }

    pub(super) fn unchanged(&self, grid: &HexGrid) -> bool {
        self.cursor == grid.cursor
            && self.view == (grid.view.mode, grid.view.signed)
            && (!self.selection || (grid.has_selection() && self.ranges == grid.full_selection().ranges(&grid.layout())))
    }

    fn presets(&mut self, ui: &mut egui::Ui, manager: &PluginManager) {
        let Some(file) = manager.settings_file.as_ref().map(|p| p.with_file_name("recognition-presets.json")) else { return };
        let mut saved: Presets = if file.exists() {
            let Ok(bytes) = le_core::project::fsio::read_bounded(&file, 1 << 20) else {
                ui.label("Cannot read saved settings.");
                return;
            };
            let Ok(values) = serde_json::from_slice(&bytes) else {
                ui.label("Invalid preset file.");
                return;
            };
            values
        } else {
            Default::default()
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Reusable settings");
            egui::ComboBox::from_id_salt("saved-scans").selected_text("Load…").show_ui(ui, |ui| {
                for (name, params) in &saved {
                    if ui.button(name).clicked() {
                        self.preset = name.clone();
                        for (k, v) in &mut self.params {
                            if let Some(value) = params.get(k) {
                                v.clone_from(value);
                            }
                        }
                        self.message.clear();
                        ui.close();
                    }
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.preset).desired_width(135.).hint_text("Name").char_limit(64));
            let key = self.preset.trim().to_owned();
            if ui
                .add_enabled(!key.is_empty(), egui::Button::new(if saved.contains_key(&key) { "Replace preset" } else { "Save preset" }))
                .clicked()
            {
                saved.insert(key, self.params.clone());
                self.message = match serde_json::to_vec_pretty(&saved) {
                    Ok(bytes) if bytes.len() <= 1 << 20 && le_core::project::fsio::atomic_write(&file, &bytes).is_ok() => {
                        "Saved on this computer.".into()
                    }
                    _ => "Cannot save these settings.".into(),
                };
            }
        });
        if !self.message.is_empty() {
            ui.small(&self.message);
        }
    }

    fn field(&mut self, ui: &mut egui::Ui, field: &ParamInfo, spec: ParamUi) {
        if !visible(&spec, &self.params) {
            return;
        }
        let value = self.params.entry(field.id.into()).or_insert_with(|| field.default.into());
        let title = spec.label.unwrap_or(field.label);
        ui.push_id(field.id, |ui| {
            row(ui, title, spec.multiline, |ui, label| {
                label.clone().on_hover_text(field.label);
                if spec.choices.is_empty() {
                    let edit = if spec.multiline {
                        egui::TextEdit::multiline(value).desired_rows(3).font(egui::TextStyle::Monospace)
                    } else {
                        egui::TextEdit::singleline(value)
                    };
                    ui.add(edit.desired_width(f32::INFINITY).char_limit(16384)).labelled_by(label.id);
                } else {
                    let selected = spec.choices.iter().find(|(id, _)| *id == value).map_or(value.as_str(), |(_, name)| *name);
                    egui::ComboBox::from_id_salt("choice")
                        .width(ui.available_width())
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for &(wire, name) in spec.choices {
                                ui.selectable_value(value, wire.to_owned(), name);
                            }
                        })
                        .response
                        .labelled_by(label.id);
                }
            });
        });
    }

    /// Which detector runs, and whether the bytes stay on this computer. A list
    /// when there is a choice. Returns the entry the user picked.
    fn source_row(&self, ui: &mut egui::Ui, sources: &[DetectOption]) -> Option<usize> {
        let text = |s: &DetectOption| format!("{}  ·  {}", s.label, if s.online { "Online" } else { "Local" });
        let shown = text(&sources[self.chosen]);
        if sources.len() == 1 {
            ui.add(egui::Label::new(egui::RichText::new(&shown).weak()).truncate()).on_hover_text(shown);
            return None;
        }
        let mut picked = None;
        row(ui, "Detector", false, |ui, label| {
            egui::ComboBox::from_id_salt("detector")
                .width(ui.available_width())
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (i, source) in sources.iter().enumerate() {
                        if ui.selectable_label(i == self.chosen, text(source)).clicked() {
                            picked = Some(i);
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
        picked.filter(|i| *i != self.chosen)
    }

    /// A plugin detector command: its `params` for this run, on the selection.
    /// Its whole-file search is Find maps, so the sheet offers none.
    fn command(&mut self, ui: &mut egui::Ui, command: &Command) -> bool {
        for param in &command.params {
            let value = self.params.entry(param.id.clone()).or_insert_with(|| param.default.clone());
            ui.push_id(&param.id, |ui| {
                row(ui, &param.label, false, |ui, label| {
                    ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY).char_limit(16384)).labelled_by(label.id);
                });
            });
        }
        self.selection = !self.ranges.is_empty();
        if self.selection {
            let bytes: usize = self.ranges.iter().map(|r| r.len()).sum();
            let (b, r) = (if bytes == 1 { "" } else { "s" }, if self.ranges.len() == 1 { "" } else { "s" });
            ui.label(format!("Searches the selection only: {bytes} byte{b} in {} range{r}.", self.ranges.len()));
        } else {
            ui.colored_label(ui.visuals().warn_fg_color, "Select the bytes to search in the hex view.");
        }
        ui.weak(format!("Cursor 0x{:X}", self.cursor));
        self.selection
    }

    fn options(&mut self, ui: &mut egui::Ui, manager: &PluginManager, detector: &dyn MapDetector) {
        let info = detector.info();
        for field in info.params {
            let spec = detector.parameter_ui(field.id);
            if spec.main {
                self.field(ui, field, spec);
            }
        }
        if !info.params.is_empty() {
            egui::CollapsingHeader::new("Advanced settings").id_salt("advanced").show(ui, |ui| {
                for field in info.params {
                    let spec = detector.parameter_ui(field.id);
                    if !spec.main {
                        self.field(ui, field, spec);
                    }
                }
                if let Some(example) = detector.profile_example() {
                    ui.collapsing("Profile example", |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(example).monospace()).selectable(true).wrap());
                    });
                }
                self.presets(ui, manager);
            });
        }
    }

    fn structural(&mut self, ui: &mut egui::Ui, manager: &PluginManager, detector: &dyn MapDetector) -> bool {
        self.options(ui, manager, detector);
        let required = detector.needs_selection(&self.params);
        let mut ready = detector.info().params.iter().all(|field| {
            let spec = detector.parameter_ui(field.id);
            !visible(&spec, &self.params) || !spec.required || self.params.get(field.id).is_some_and(|v| !v.trim().is_empty())
        });
        if required {
            self.selection = !self.ranges.is_empty();
            if self.ranges.len() != 1 {
                ui.colored_label(ui.visuals().warn_fg_color, "Select a single range in the hex view for this search.");
                ready = false;
            }
        }
        if !self.ranges.is_empty() {
            ui.add_enabled(!required, egui::Checkbox::new(&mut self.selection, "Analyse the selected ranges"));
        } else if !required {
            self.selection = false;
        }
        ui.weak(format!("Cursor 0x{:X}  ·  {}  ·  {}", self.cursor, self.view.0.label(), if self.view.1 { "Signed" } else { "Unsigned" }));
        ready
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        grid: &HexGrid,
        project: &Project,
        manager: &PluginManager,
        sources: &[DetectOption],
    ) -> Action {
        let Some(source) = sources.get(self.chosen) else { return Action::Unavailable };
        let form = if let Some(key) = &source.command {
            let command = key.resolve(manager).and_then(|(_, manifest)| manifest.command(&key.command));
            let Some(command) = command.filter(|_| manager.scan_command_valid(key)) else { return Action::Unavailable };
            Form::Command(command)
        } else {
            let Some((_, detector)) = manager
                .services
                .ready_detectors()
                .ready
                .into_iter()
                .find(|(info, d)| info.id == source.id && d.supports_selection() && !d.requires_identification())
            else {
                return Action::Unavailable;
            };
            Form::Native(detector)
        };
        let (opened, chosen) = (self.opened, self.chosen);
        let mut action = Action::Wait;
        let mut picked = None;
        let size = ctx.content_rect().size();
        let modal = dialog::modal(ctx, egui::Id::unique(("approve-map-scan", ctx.viewport_id()))).show(ctx, |ui| {
            ui.set_width((size.x - 56.).clamp(248., 480.));
            let memory = project.active_element();
            ui.horizontal(|ui| {
                dialog::heading(ui, "Structural scan");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let name = if memory.name.trim().is_empty() { "Memory" } else { memory.name.as_str() };
                    let summary = format!("{name}  ·  {}", file_size(grid.image.len()));
                    ui.add(egui::Label::new(egui::RichText::new(summary).weak()).truncate()).on_hover_text(format!(
                        "{} bytes · {}",
                        grid.image.len(),
                        memory.element_id
                    ));
                });
            });
            ui.add_space(6.);
            picked = self.source_row(ui, sources);
            ui.add_space(3.);
            let mut ready = egui::ScrollArea::vertical()
                .id_salt(("structure", opened))
                .auto_shrink([false, true])
                .max_height((size.y - 205.).max(65.))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 7.;
                    ui.push_id((opened, chosen), |ui| match &form {
                        Form::Native(detector) => self.structural(ui, manager, detector.as_ref()),
                        Form::Command(command) => self.command(ui, command),
                    })
                    .inner
                })
                .inner;
            if !self.unchanged(grid) {
                ready = false;
                ui.colored_label(ui.visuals().warn_fg_color, "The selection or cursor changed. Reopen Structural scan.");
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    action = Action::Cancel;
                }
                let label = "Scan";
                if dialog::primary(ui, label, ready && !memory.element_id.is_empty()).on_hover_text(&source.label).clicked() {
                    action = Action::Start(chosen);
                }
            });
        });
        if let Some(index) = picked.filter(|i| *i < sources.len()) {
            self.choose(index, defaults(manager, &sources[index]));
            ctx.request_repaint();
        }
        if modal.should_close() { Action::Cancel } else { action }
    }

    pub(super) fn scan_settings(&self, detector: &dyn MapDetector) -> Parameters {
        let mut settings = self.params.clone();
        for field in detector.info().params {
            if !visible(&detector.parameter_ui(field.id), &self.params) {
                settings.remove(field.id);
            }
        }
        settings
    }
}

/// A label beside its control, or above it when the control is tall or the sheet narrow.
fn row(ui: &mut egui::Ui, title: &str, above: bool, draw: impl FnOnce(&mut egui::Ui, egui::Response)) {
    if above || ui.available_width() < 390. {
        let label = ui.label(title);
        draw(ui, label);
    } else {
        ui.horizontal(|ui| {
            let label = ui.add_sized([188., 25.], egui::Label::new(title).halign(egui::Align::Min).wrap());
            draw(ui, label);
        });
    }
}

fn visible(spec: &ParamUi, params: &Parameters) -> bool {
    spec.visible_when.is_none_or(|(key, allowed)| params.get(key).is_some_and(|v| allowed.contains(&v.as_str())))
}

fn file_size(len: usize) -> String {
    if len.is_multiple_of(1 << 20) {
        format!("{} MiB", len >> 20)
    } else if len.is_multiple_of(1024) {
        format!("{} KiB", len >> 10)
    } else {
        format!("{len} bytes")
    }
}
