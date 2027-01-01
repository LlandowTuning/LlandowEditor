//! New project from a .bin: the vehicle, engine, ECU and client details,
//! entered before the project exists. ECU identification starts as soon as
//! the file is chosen and fills the ECU tab when it answers. The project
//! folder is made in the projects folder, named from the details; there is
//! no save dialog and nothing to save afterwards.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui;
use le_core::index::keys;
use le_core::project::{InitialElement, folder_name, unique_project_dir};
use le_services::identify::Outcome;
use le_services::vin::VinLookup;
use le_ui::dialog;

use crate::project::details::{Details, field_row};
use crate::services::ident::{Poll, Running};

pub struct NewProjectDialog {
    element: InitialElement,
    pub bin: PathBuf,
    pub layout: Option<le_core::formats::Layout>,
    bytes: Vec<u8>,
    projects_root: PathBuf,
    name: String,
    name_edited: bool,
    pub details: Details,
    source_properties: BTreeMap<String, String>,
    ident: Option<Running>,
    waiting_for_session: bool,
    outcome: Option<Outcome>,
    /// What the file's name and folders say (VIN, make, plate, ECU).
    hints: Vec<(&'static str, String)>,
    /// The form is shown: identification answered, or the user chose not to wait.
    form: bool,
    /// The VIN from the file name, being looked up online.
    vin: Option<crate::app::background::Background<VinLookup>>,
    vin_answer: Option<VinLookup>,
    /// Set when a file converter made the binary: who, and what it said.
    pub conversion: Option<le_core::provenance::Conversion>,
    pub chips: Option<crate::project::chips::Source>,
    pub destination: Option<PathBuf>,
    pub(crate) creation_problem: Option<String>,
    /// Signs that the file was not read properly.
    read_check: crate::project::read_check::ReadCheck,
    pub rebuild: Option<crate::services::converting::Rebuild>,
}

/// The dialog keeps one size whatever the tab or state.
const SIZE: egui::Vec2 = egui::vec2(700.0, 550.0);

/// What Create hands to the app.
pub struct Request {
    pub element: InitialElement,
    pub folder: PathBuf,
    pub name: String,
    pub bytes: Vec<u8>,
    pub layout: Option<le_core::formats::Layout>,
    pub properties: BTreeMap<String, String>,
    /// Still running: the app applies it to the project when it answers.
    pub ident: Option<Running>,
    /// Already answered: saved to the project as soon as it exists.
    pub outcome: Option<Outcome>,
    /// The file the binary came from and who converted it, when a converter did.
    /// The file is kept with the project.
    pub original: Option<(PathBuf, le_core::provenance::Conversion)>,
}

pub enum Result {
    Open,
    Account,
    Cancel,
    Create,
}

impl NewProjectDialog {
    #[cfg(test)]
    pub fn new(bin: PathBuf, bytes: Vec<u8>, projects_root: PathBuf, ident: Option<Running>) -> Self {
        Self::with_element(bin, bytes, projects_root, ident, InitialElement::default())
    }

    fn with_element(bin: PathBuf, bytes: Vec<u8>, projects_root: PathBuf, ident: Option<Running>, element: InitialElement) -> Self {
        let hints = crate::project::file_hints::from_path(&bin);
        let form = ident.is_none();
        let mut d = Self {
            element,
            bin,
            layout: None,
            bytes,
            projects_root,
            name: String::new(),
            name_edited: false,
            details: Details::from_properties(&BTreeMap::new()),
            source_properties: BTreeMap::new(),
            ident,
            waiting_for_session: false,
            outcome: None,
            hints,
            form,
            vin: None,
            vin_answer: None,
            conversion: None,
            chips: None,
            destination: None,
            creation_problem: None,
            read_check: Default::default(),
            rebuild: None,
        };
        if form {
            d.details.prefill(d.hints.clone());
        }
        d.name = d.derived_name();
        d
    }

    pub fn from_file(
        bin: PathBuf,
        bytes: Vec<u8>,
        root: PathBuf,
        services: Option<le_services::Services>,
        online: bool,
        ctx: &egui::Context,
    ) -> Self {
        let ready = services.is_some() && online;
        let element = InitialElement::default();
        let running = ready.then(|| Running::start(services.clone(), element.id().to_owned(), bytes.clone(), ctx));
        let mut dialog = Self::with_element(bin, bytes, root, running, element);
        if ready {
            dialog.look_up_vin(services, ctx);
        } else {
            dialog.update_session(services, online, ctx);
        }
        dialog
    }

    /// Called before the first frame. Reviewed metadata takes precedence over file name hints.
    pub(crate) fn reviewed_properties(&mut self, metadata: BTreeMap<String, String>, native: bool) {
        self.source_properties = metadata.into_iter().map(|(key, value)| (format!("source.{key}"), value)).collect();
        keys::apply_source_properties(&mut self.source_properties);
        for (&key, field) in &mut self.details.values {
            if let Some(value) = self.source_properties.get(key) {
                field.clone_from(value);
            }
        }
        if native {
            self.name = self.stem();
            self.name_edited = true;
        }
    }

    fn submitted_properties(&self) -> BTreeMap<String, String> {
        let mut properties = self.source_properties.clone();
        for (&key, value) in &self.details.values {
            // An empty imported field explicitly clears the default already in a native project.
            if !value.trim().is_empty() || properties.contains_key(key) {
                properties.insert(key.to_owned(), value.trim().to_owned());
            }
        }
        crate::project::details::add_import_note(&mut properties, &self.bin);
        if let Some(pair) = &self.chips {
            pair.record(&mut properties);
            crate::project::details::add_import_note(&mut properties, &pair.high);
        }
        properties
    }

    /// Keep the form usable during startup, sign-in or an outage. Once a
    /// session opens the first request belongs to this dialog, even before
    /// there is a project the identification queue could target.
    pub fn update_session(&mut self, services: Option<le_services::Services>, online: bool, ctx: &egui::Context) {
        if self.ident.is_some() || self.outcome.as_ref().is_some_and(|o| !matches!(o, Outcome::Unavailable { .. })) {
            return;
        }
        if services.is_none() {
            self.waiting_for_session = false;
            return;
        }
        if !online {
            self.waiting_for_session = true;
        } else if self.waiting_for_session || self.outcome.is_none() {
            self.waiting_for_session = false;
            self.outcome = None;
            self.ident = Some(Running::start(services.clone(), self.element.id().to_owned(), self.bytes.clone(), ctx));
            if self.vin.is_none() && self.vin_answer.is_none() {
                self.look_up_vin(services, ctx);
                // Do not take away a form the user has already started editing.
                self.form = true;
            }
        }
    }

    fn source_label(&self) -> String {
        match &self.chips {
            Some(pair) => format!("LOW {} · HIGH {} · {}", file_name(&self.bin), file_name(&pair.high), pair.layout.order.label()),
            None => file_name(&self.bin),
        }
    }

    fn stem(&self) -> String {
        self.bin.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Project".into())
    }

    /// Make, model, engine code and software number when given, else the file's name.
    fn derived_name(&self) -> String {
        folder_name(&self.details.properties(), &self.stem())
    }

    /// Where Create will put the project.
    pub fn folder(&self) -> PathBuf {
        if let Some(dest) = &self.destination {
            return dest.clone();
        }
        unique_project_dir(&self.projects_root, &folder_name(&BTreeMap::new(), self.name.trim()))
    }

    /// Change this attempt only. A destination supplied at launch must not
    /// override the folder the user has just chosen for the retry.
    pub(crate) fn choose_folder(&mut self, root: PathBuf) {
        self.projects_root = root;
        self.destination = None;
        self.creation_problem = None;
    }

    /// The project takes ownership of its image. Keep the reviewed image here
    /// until the entire write, including attachments and child versions, succeeds.
    pub(crate) fn request(&mut self, folder: PathBuf) -> Request {
        let mut properties = self.submitted_properties();
        for (key, value) in crate::project::details::import_record(&self.bin) {
            properties.entry(key.to_string()).or_insert(value);
        }
        Request {
            element: self.element.clone(),
            folder,
            name: self.name.trim().to_string(),
            bytes: self.bytes.clone(),
            layout: self.layout.clone(),
            properties,
            ident: self.ident.take(),
            outcome: self.outcome.take(),
            original: self.conversion.clone().map(|c| (self.bin.clone(), c)),
        }
    }

    pub(crate) fn restore_identification(&mut self, running: Option<Running>, outcome: Option<Outcome>) {
        self.ident = running;
        self.outcome = outcome;
    }

    /// Once the form is visible even an empty VIN is a user decision.
    fn vin_matches(&self, vin: &str) -> bool {
        let current = self.details.values.get(keys::VIN).map_or("", |v| v.trim());
        (!self.form && current.is_empty()) || current.eq_ignore_ascii_case(vin)
    }

    /// Look up the VIN the file name gives, through the service, while the
    /// ECU is identified. Nothing is sent without a VIN or a session.
    pub fn look_up_vin(&mut self, hosted: Option<le_services::Services>, ctx: &egui::Context) {
        let Some(vin) = self.hints.iter().find(|(k, _)| *k == keys::VIN).map(|(_, v)| v.clone()) else { return };
        // During sign-in the form is already editable. A changed or cleared
        // VIN withdraws the filename hint before it leaves this machine.
        if !self.vin_matches(&vin) {
            return;
        }
        let Some(hosted) = hosted else { return };
        self.vin = Some(crate::app::background::Background::spawn(ctx, "lt-vin", move || hosted.lookup_vin(&vin)));
        self.form = false;
    }

    #[cfg(test)]
    pub fn vin_pending(&mut self) -> crate::app::background::Reply<VinLookup> {
        let (job, reply) = crate::app::background::Background::waiting();
        self.vin = Some(job);
        self.form = false;
        reply
    }

    /// Take an identification answer if one has arrived.
    fn poll(&mut self) {
        if let Some(rx) = &self.vin {
            let answer =
                rx.poll().map(|a| a.unwrap_or_else(|failed| VinLookup::Unavailable { detail: failed.message("the VIN lookup stopped") }));
            if let Some(mut answer) = answer {
                self.vin = None;
                if let VinLookup::Found(car) = &answer {
                    if !self.vin_matches(&car.vin) {
                        answer = VinLookup::Unavailable { detail: "the VIN on the form has changed".into() };
                    } else {
                        self.details.prefill(vin_fields(car));
                    }
                }
                self.vin_answer = Some(answer);
                if self.ident.is_none() {
                    self.show_form();
                }
            }
        }
        if let Some(Poll::Done(outcome)) = self.ident.as_ref().map(Running::poll) {
            self.ident = None;
            // Identification first: it read the file itself. The name fills what is left.
            self.details.prefill(crate::services::ident::fields(&outcome));
            self.outcome = Some(outcome);
            if self.vin.is_none() {
                self.show_form();
            }
        }
    }

    fn show_form(&mut self) {
        if !self.form {
            self.form = true;
            self.details.prefill(self.hints.clone());
        }
    }

    fn project_fields(&mut self, ui: &mut egui::Ui, result: &mut Result) {
        field_row(ui, "File", |ui, _| {
            ui.add(egui::Label::new(format!("{}  ({} bytes)", self.source_label(), self.bytes.len())).wrap());
        });
        self.read_check.show(ui, &self.bytes);
        if let Some(c) = &self.conversion {
            field_row(ui, "Converted by", |ui, _| {
                ui.add(egui::Label::new(format!("{} (binary \"{}\")", c.provider.label(), c.element)).wrap());
            });
        }
        field_row(ui, "Project name", |ui, id| {
            if ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY)).labelled_by(id).changed() {
                self.name_edited = !self.name.trim().is_empty();
            }
        });
        field_row(ui, "Saved as", |ui, _| {
            let path = self.folder().display().to_string();
            ui.add(egui::Label::new(egui::RichText::new(&path).weak()).truncate()).on_hover_text(path);
        });
        ui.add_space(4.0);
        match (&self.ident, &self.outcome) {
            (Some(_), _) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Processing file…");
                });
            }
            (None, _) if self.waiting_for_session => {
                ui.horizontal_wrapped(|ui| {
                    ui.label("ECU identification will start when connected. You can continue offline.");
                    if ui.button("Account…").clicked() {
                        *result = Result::Account;
                    }
                });
            }
            (None, Some(o)) => {
                let colour =
                    if matches!(o, Outcome::Matched { .. }) { crate::theme::pal().success() } else { crate::theme::pal().warning() };
                ui.colored_label(colour, crate::services::ident::describe(o));
                if let Some(cpu) = o.processor() {
                    // ADR-4: the project's CPU profile and default byte order come from this.
                    let order = match le_services::identify::cpu_hint(cpu) {
                        Some(h) if h.big_endian => format!("{}, Motorola (HiLo) byte order", h.family),
                        Some(h) => format!("{}, Intel (LoHi) byte order", h.family),
                        None => "byte order not known for this processor".into(),
                    };
                    ui.weak(format!("Processor {cpu}: {order}"));
                }
            }
            (None, None) => {}
        }
        match &self.vin_answer {
            Some(VinLookup::Found(car)) => {
                let year = car.model_year.map(|y| format!(" {y}")).unwrap_or_default();
                ui.colored_label(
                    crate::theme::pal().success(),
                    format!("Vehicle from the VIN: {} {} {}{year}", car.make, car.model, car.model_series).trim().to_string(),
                );
            }
            Some(VinLookup::Unknown { .. }) => {
                ui.weak("The VIN lookup did not recognise this VIN.");
            }
            Some(VinLookup::Unavailable { detail }) => {
                ui.weak(format!("VIN lookup: {detail}."));
            }
            None => {}
        }
        if !self.hints.is_empty() {
            ui.weak(format!("From the file name: {}", crate::project::file_hints::describe(&self.hints)));
        }
        ui.add_space(8.0);
        self.details.show(ui, "newproj", true);
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Result {
        self.poll();
        if !self.name_edited {
            self.name = self.derived_name();
        }
        let mut result = Result::Open;
        let mut open = true;
        dialog::window(ctx, "New project")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .fixed_size(SIZE.min(ctx.content_rect().size() - egui::vec2(24.0, 24.0)))
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                if !self.form {
                    // Identify before asking anything, so the form starts filled.
                    ui.label(format!("File  {}  ({} bytes)", self.source_label(), self.bytes.len()));
                    ui.add_space((ui.available_height() - 220.0).max(0.0) / 2.0);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        if self.ident.is_some() {
                            ui.label("Processing file…");
                        }
                        if self.vin.is_some() {
                            let vin = self.hints.iter().find(|(k, _)| *k == keys::VIN).map(|(_, v)| v.as_str()).unwrap_or_default();
                            ui.label(format!("Looking up VIN {vin}…"));
                        }
                        ui.weak("The details form opens, filled in, when it answers.");
                        ui.add_space(12.0);
                        if dialog::primary(ui, "Don't wait: fill in by hand", true).clicked() {
                            self.show_form();
                        }
                        if dialog::secondary(ui, "Cancel", true).clicked() {
                            result = Result::Cancel;
                        }
                    });
                    return;
                }
                // Scroll all metadata together so long paths and identification replies never hide Create.
                if let Some(problem) = &self.creation_problem {
                    ui.add(egui::Label::new(egui::RichText::new(problem).color(ui.visuals().error_fg_color)).truncate())
                        .on_hover_text(problem);
                }
                let height = (ui.available_height() - ui.spacing().interact_size.y - 34.0).max(60.0);
                egui::ScrollArea::vertical()
                    .id_salt("newproj-details")
                    .min_scrolled_height(height)
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.project_fields(ui, &mut result));
                dialog::actions(ui, |ui| {
                    if dialog::secondary(ui, "Cancel", true).clicked() {
                        result = Result::Cancel;
                    }
                    let own = self.details.problem();
                    let can = !self.name.trim().is_empty() && own.is_none();
                    if dialog::primary(ui, "Create", can).on_disabled_hover_text(own.unwrap_or("Enter a project name.")).clicked() {
                        result = Result::Create;
                    }
                    if self.creation_problem.is_some()
                        && dialog::secondary(ui, "Choose folder…", true).clicked()
                        && let Some(root) = rfd::FileDialog::new().set_title("Choose a folder for this project").pick_folder()
                    {
                        self.choose_folder(root);
                    }
                });
            });
        if !open {
            return Result::Cancel;
        }
        result
    }
}

/// The Vehicle tab fields a VIN lookup fills.
fn vin_fields(car: &le_services::vin::VinVehicle) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (key, value) in
        [(keys::MAKE, &car.make), (keys::MODEL, &car.model), (keys::SERIES, &car.model_series), (keys::VEHICLE_TYPE, &car.vehicle_type)]
    {
        if !value.trim().is_empty() {
            out.push((key, value.trim().to_string()));
        }
    }
    if let Some(y) = car.model_year {
        out.push((keys::BUILD_YEAR, y.to_string()));
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
