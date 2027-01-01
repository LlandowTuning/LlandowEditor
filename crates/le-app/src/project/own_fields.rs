//! Project fields of the user's own in the editor: where their list is kept,
//! the Preferences page that changes it, and the editor of one value.
//!
//! The list in use lives in the egui context, as the keys do, so that every
//! window sees a change at once and each test has its own.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use le_core::index::own::{Kind, NO, OwnFields, YES};
use le_ui::dialog;

/// The per-user file, in the settings folder.
pub(crate) const FILE: &str = "project-fields.json";

/// The list in use and, when the file could not be used, why.
#[derive(Clone, Default)]
struct Loaded {
    fields: Arc<OwnFields>,
    problem: Option<String>,
}

fn id() -> egui::Id {
    egui::Id::unique("lt-own-fields")
}

/// The file of the list. Tests have none: they never touch the user's
/// settings folder, and give a context its fields with [`install`].
fn file() -> Result<PathBuf, String> {
    if cfg!(test) {
        return Err("Tests keep their project fields in a folder of their own.".into());
    }
    Ok(crate::app::settings::config_dir().ok_or("Cannot find the editor settings folder.")?.join(FILE))
}

fn loaded(ctx: &egui::Context) -> Loaded {
    if let Some(known) = ctx.data(|d| d.get_temp::<Loaded>(id())) {
        return known;
    }
    // Read once. A file that cannot be used defines nothing: what projects
    // hold is then still shown, as text.
    let read = if cfg!(test) { Ok(OwnFields::default()) } else { file().and_then(|f| OwnFields::read(&f)) };
    let loaded = match read {
        Ok(fields) => Loaded { fields: Arc::new(fields), problem: None },
        Err(problem) => Loaded { fields: Arc::default(), problem: Some(problem) },
    };
    ctx.data_mut(|d| d.insert_temp(id(), loaded.clone()));
    loaded
}

/// The fields the user defined. Do not call from inside `ctx.data`.
pub(crate) fn get(ctx: &egui::Context) -> Arc<OwnFields> {
    loaded(ctx).fields
}

/// Make `fields` the list in use in this context.
pub(crate) fn install(ctx: &egui::Context, fields: OwnFields) {
    ctx.data_mut(|d| d.insert_temp(id(), Loaded { fields: Arc::new(fields), problem: None }));
}

/// The Preferences page: the list of fields, and one to add.
#[derive(Default)]
pub(crate) struct Page {
    name: String,
    kind: Kind,
    problem: Option<String>,
}

impl Page {
    fn change(&mut self, ctx: &egui::Context, change: impl FnOnce(&mut OwnFields) -> Result<(), String>) -> bool {
        match file().and_then(|file| OwnFields::update(&file, change)) {
            Ok(fields) => {
                install(ctx, fields);
                self.problem = None;
                true
            }
            Err(e) => {
                self.problem = Some(e);
                false
            }
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = loaded(&ctx);
        dialog::heading(ui, "Fields of your own");
        ui.weak(
            "Each field is on the Own fields tab of Project properties, can be a column of the project list, and is in the list's CSV file.",
        );
        if let Some(problem) = self.problem.as_ref().or(now.problem.as_ref()) {
            ui.add(egui::Label::new(RichText::new(problem).color(ui.visuals().error_fg_color)).wrap());
        }
        ui.add_space(4.0);
        let fields = &now.fields.fields;
        if fields.is_empty() {
            ui.weak("No fields yet.");
        }
        // One change a frame: the list is read again after each.
        let mut change: Option<Box<dyn FnOnce(&mut OwnFields) -> Result<(), String>>> = None;
        egui::Grid::new("own-fields").num_columns(5).spacing([10.0, 4.0]).striped(true).show(ui, |ui| {
            for (i, field) in fields.iter().enumerate() {
                ui.add(egui::Label::new(&field.name).wrap());
                let mut kind = field.kind;
                egui::ComboBox::from_id_salt(("own-field-kind", i)).selected_text(kind.label()).show_ui(ui, |ui| {
                    for choice in Kind::ALL {
                        ui.selectable_value(&mut kind, choice, choice.label());
                    }
                });
                let name = field.name.clone();
                if kind != field.kind {
                    let name = name.clone();
                    change = Some(Box::new(move |f| f.set_kind(&name, kind)));
                }
                for (label, up, enabled) in [("Move up", true, i > 0), ("Move down", false, i + 1 < fields.len())] {
                    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                        let name = name.clone();
                        change = Some(Box::new(move |f| f.move_by(&name, up)));
                    }
                }
                let tip = format!("Take “{name}” off the forms. Projects keep what was filled in, and show it as text.");
                if ui.button("Remove").on_hover_text(tip).clicked() {
                    change = Some(Box::new(move |f| f.remove(&name)));
                }
                ui.end_row();
            }
        });
        if let Some(change) = change {
            self.change(&ctx, change);
        }
        ui.add_space(8.0);
        dialog::heading(ui, "Add a field");
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Name");
            let typed = ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(200.0)).labelled_by(label.id);
            egui::ComboBox::from_id_salt("own-field-new-kind").selected_text(self.kind.label()).show_ui(ui, |ui| {
                for choice in Kind::ALL {
                    ui.selectable_value(&mut self.kind, choice, choice.label());
                }
            });
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.add_enabled(!self.name.trim().is_empty(), egui::Button::new("Add field")).clicked() || enter)
                && !self.name.trim().is_empty()
            {
                let (name, kind) = (self.name.clone(), self.kind);
                if self.change(&ctx, move |f| f.add(&name, kind)) {
                    self.name.clear();
                }
            }
        });
        ui.weak("A field keeps the name it is given: projects store what is filled in under that name.");
    }
}

/// The editor of one value of a field of `kind`. Returns the response to hang
/// focus and hints on.
pub(crate) fn value_editor(ui: &mut egui::Ui, kind: Kind, value: &mut String, label: egui::Id) -> egui::Response {
    match kind {
        Kind::YesNo => {
            ui.horizontal(|ui| {
                let mut r = ui.selectable_label(value == YES, YES).labelled_by(label);
                if r.clicked() {
                    *value = YES.into();
                    r.mark_changed();
                }
                let no = ui.selectable_label(value == NO, NO);
                if no.clicked() {
                    *value = NO.into();
                    r.mark_changed();
                }
                let unset = ui.selectable_label(value.trim().is_empty(), "Not set");
                if unset.clicked() {
                    value.clear();
                    r.mark_changed();
                }
                // What another computer stored when the field was of another kind there.
                if !value.trim().is_empty() && value != YES && value != NO {
                    ui.weak(value.as_str());
                }
                r
            })
            .inner
        }
        Kind::Text | Kind::Number | Kind::Date => {
            let hint = match kind {
                Kind::Number => "a number",
                Kind::Date => "year-month-day, such as 2026-03-09",
                _ => "",
            };
            ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY)).labelled_by(label)
        }
    }
}
