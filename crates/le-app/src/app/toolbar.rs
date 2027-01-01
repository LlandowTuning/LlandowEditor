//! Ordered project shortcuts. Only recognised commands and exact saved
//! sequence fingerprints can be pinned. Every click goes through review.
use crate::{
    EditorWindow,
    app::document::DocumentStamp,
    chrome::{Availability, Cmd},
    maps_ui::{MapsUi, SavedSequence},
};
use eframe::egui;
use le_core::{
    preflight::{self, Review},
    project::{Project, fsio},
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const FILE: &str = "project-toolbar.json";
const LIMIT: u64 = 64 << 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum Pin {
    Compare,
    Mirrors,
    Preflight,
    Sequence { name: String, digest: String },
}

impl Pin {
    fn label(&self) -> &str {
        match self {
            Self::Compare => "Compare",
            Self::Mirrors => "Mirror review",
            Self::Preflight => "Preflight",
            Self::Sequence { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Layout {
    schema_version: u32,
    pins: Vec<Pin>,
}

impl Default for Layout {
    fn default() -> Self {
        Self { schema_version: 1, pins: vec![] }
    }
}

impl Layout {
    fn read(p: &Project) -> Result<Self, String> {
        let bytes = match fsio::read_confined(p.root(), &p.root().join(FILE), LIMIT) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let layout: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if layout.schema_version != 1
            || layout.pins.len() > 131
            || layout.pins.iter().enumerate().any(|(i, p)| layout.pins[..i].contains(p))
        {
            return Err("Invalid or unsupported project toolbar.".into());
        }
        Ok(layout)
    }
    fn save(&self, p: &Project, previous: &Self) -> Result<(), String> {
        if !p.is_writable() {
            return Err("This project is read-only.".into());
        }
        if Self::read(p)? != *previous {
            return Err("Toolbar changed in another window. Reopen the settings.".into());
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("The project toolbar is too large.".into());
        }
        fsio::atomic_write(&p.root().join(FILE), &bytes).map_err(|e| e.to_string())
    }
}

struct Snapshot {
    stamp: DocumentStamp,
    generation: u64,
    report: Review,
}

#[derive(Default)]
pub(super) struct Toolbar {
    layout: Layout,
    configuring: bool,
    cached: Option<(Instant, DocumentStamp, u64)>,
    choices: Vec<SavedSequence>,
    unavailable: Option<String>,
    problem: Option<String>,
    preview: Option<Snapshot>,
}

impl Toolbar {
    pub(super) fn configure(&mut self) {
        self.configuring = true;
        self.cached = None;
    }

    fn refresh(&mut self, p: &Project, g: &crate::grid::HexGrid) {
        let stamp = DocumentStamp::capture(g, Some(p));
        if self.cached.as_ref().is_some_and(|(time, last, generation)| {
            time.elapsed() < Duration::from_secs(2) && *last == stamp && *generation == p.pack_generation()
        }) {
            return;
        }
        // Read the small file only when opening or polling for other windows.
        if self.cached.as_ref().is_none_or(|(time, _, _)| time.elapsed() >= Duration::from_secs(2)) {
            match Layout::read(p) {
                Ok(layout) => self.layout = layout,
                Err(e) => {
                    self.layout = Layout::default();
                    self.problem = Some(e);
                }
            }
        }
        self.cached = Some((Instant::now(), stamp, p.pack_generation()));
        if self.configuring || self.layout.pins.iter().any(|x| matches!(x, Pin::Sequence { .. })) {
            self.choices.clear();
            self.unavailable = None;
            match MapsUi::saved_sequences(p, g) {
                Ok(choices) => self.choices = choices,
                Err(e) => self.unavailable = Some(e),
            }
        }
    }

    fn reason(&self, pin: &Pin, editor: &EditorWindow) -> Option<String> {
        match pin {
            Pin::Compare if !Availability::of(editor).allows(&Cmd::CompareWith) => Some("Comparison is unavailable here.".into()),
            Pin::Sequence { name, digest } => {
                if editor.maps.has_pending_map_operation() {
                    return Some("Finish the active map review first.".into());
                }
                if let Some(e) = &self.unavailable {
                    return Some(e.clone());
                }
                match self.choices.iter().find(|s| s.digest == *digest && s.name == *name) {
                    Some(option) => option.unavailable.clone(),
                    None => Some("Sequence removed or changed. Pin it again.".into()),
                }
            }
            _ => None,
        }
    }

    fn settings(&mut self, ctx: &egui::Context, editor: &EditorWindow, p: &Project) {
        if !self.configuring {
            return;
        }
        let mut open = true;
        let mut next = self.layout.clone();
        egui::Window::new("Project toolbar").open(&mut open).default_width(490.).resizable(true).show(ctx, |ui| {
            ui.weak("Pins are saved in this project. A sequence opens its simulation for review.");
            if !p.is_writable() {
                ui.label("Read-only project.");
            }
            ui.add_enabled_ui(p.is_writable(), |ui| {
                ui.label("Pinned in this order");
                if self.layout.pins.is_empty() {
                    ui.weak("No commands pinned yet.");
                }
                egui::ScrollArea::vertical().max_height(220.).id_salt("toolbar-order").show(ui, |ui| {
                    for (i, pin) in self.layout.pins.iter().enumerate() {
                        ui.push_id(i, |ui| {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(i > 0, egui::Button::new("Up")).clicked() {
                                    next.pins.swap(i, i - 1);
                                }
                                if ui.add_enabled(i + 1 < self.layout.pins.len(), egui::Button::new("Down")).clicked() {
                                    next.pins.swap(i, i + 1);
                                }
                                if ui.small_button("Unpin").clicked() {
                                    next.pins.remove(i);
                                }
                                ui.label(pin.label());
                            });
                            if let Some(why) = self.reason(pin, editor) {
                                ui.weak(why);
                            }
                        });
                    }
                });
                ui.separator();
                ui.label("Add a review");
                ui.horizontal_wrapped(|ui| {
                    for pin in [Pin::Compare, Pin::Mirrors, Pin::Preflight] {
                        if ui.add_enabled(!next.pins.contains(&pin), egui::Button::new(pin.label())).clicked() {
                            next.pins.push(pin);
                        }
                    }
                });
                ui.label("Saved sequences");
                if let Some(e) = &self.unavailable {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                } else if self.choices.is_empty() {
                    ui.weak("Save an edit sequence to pin it here.");
                }
                egui::ScrollArea::vertical().max_height(190.).id_salt("toolbar-sequences").show(ui, |ui| {
                    for s in &self.choices {
                        let pin = Pin::Sequence { name: s.name.clone(), digest: s.digest.clone() };
                        if ui.add_enabled(!next.pins.contains(&pin), egui::Button::new(format!("Pin {}", s.name))).clicked() {
                            next.pins.push(pin);
                        }
                        if let Some(why) = &s.unavailable {
                            ui.weak(why);
                        }
                    }
                });
            });
            if let Some(why) = &self.problem {
                ui.colored_label(ui.visuals().error_fg_color, why);
            }
        });
        self.configuring = open;
        if next != self.layout {
            match next.save(p, &self.layout) {
                Ok(()) => {
                    self.layout = next;
                    self.problem = None;
                }
                Err(e) => {
                    self.problem = Some(e);
                    self.cached = None;
                }
            }
        }
    }

    fn run(&mut self, ctx: &egui::Context, editor: &mut EditorWindow, pin: Pin) -> Result<(), String> {
        let p = editor.project.as_ref().ok_or("No active project.")?;
        if !Layout::read(p)?.pins.contains(&pin) {
            self.cached = None;
            return Err("Project toolbar changed. Review the current pins.".into());
        }
        match pin {
            Pin::Compare => editor.run(ctx, Cmd::CompareWith),
            Pin::Mirrors => editor.tools.memories.open_mirrors(p, &editor.grid),
            Pin::Preflight => self.inspect(ctx, editor)?,
            Pin::Sequence { digest, .. } => editor.maps.review_sequence(&digest, p, &editor.grid)?,
        }
        Ok(())
    }

    fn inspect(&mut self, ctx: &egui::Context, editor: &mut EditorWindow) -> Result<(), String> {
        self.preview = None;
        let p = editor.project.as_ref().ok_or("No active project.")?;
        let report = preflight::review_with_registry(p, editor.grid.image.data(), &editor.plugins.services().checksum_registry())?;
        editor.tools.checksums.verify(ctx, &editor.grid, Some(p), editor.plugins.providers());
        self.preview = Some(Snapshot { stamp: DocumentStamp::capture(&editor.grid, Some(p)), generation: p.pack_generation(), report });
        Ok(())
    }

    fn show(&mut self, ui: &mut egui::Ui, editor: &mut EditorWindow) {
        let Some(p) = editor.project.as_ref() else {
            return;
        };
        self.refresh(p, &editor.grid);
        let ctx = ui.ctx().clone();
        let mut action = None;
        if !self.layout.pins.is_empty() {
            egui::Panel::top("project-pins").show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("Project toolbar…").clicked() {
                        self.configure();
                    }
                    egui::ScrollArea::horizontal().id_salt("project-pins").auto_shrink([false, true]).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, pin) in self.layout.pins.iter().enumerate() {
                                let why = self.reason(pin, editor);
                                let button = ui.push_id(i, |ui| ui.add_enabled(why.is_none(), egui::Button::new(pin.label()))).inner;
                                if let Some(why) = why {
                                    button.on_disabled_hover_text(why);
                                } else if button.clicked() {
                                    action = Some(pin.clone());
                                }
                            }
                        });
                    });
                });
            });
        }
        self.settings(&ctx, editor, p);
        if let Some(snapshot) = &self.preview {
            let mut open = true;
            let mut inspect = None;
            let mut refresh = false;
            egui::Window::new("Working image preflight").default_width(635.).open(&mut open).show(&ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(editor.tools.checksums.status_text(&editor.grid));
                    refresh = ui.button("Refresh checks").clicked();
                });
                if snapshot.stamp.matches(&editor.grid, Some(p)) && snapshot.generation == p.pack_generation() {
                    egui::ScrollArea::vertical().max_height(420.).show(ui, |ui| {
                        crate::project::formats_io::show_review(ui, "Working image snapshot", &snapshot.report, &mut inspect);
                        if snapshot.report.changed_bytes == 0 {
                            for group in snapshot.report.findings.values() {
                                for (_, msg) in &group.examples {
                                    ui.label(msg);
                                }
                            }
                        }
                    });
                } else {
                    ui.label("The image or map definitions changed. Refresh checks.");
                }
            });
            if let Some(at) = inspect {
                editor.grid.jump(at);
            }
            if !open {
                self.preview = None;
            }
            if refresh && let Err(e) = self.inspect(&ctx, editor) {
                editor.report_problem(e);
            }
        }
        if let Some(pin) = action
            && let Err(e) = self.run(&ctx, editor, pin)
        {
            editor.report_problem(e);
        }
    }
}

impl EditorWindow {
    pub(super) fn project_toolbar(&mut self, ui: &mut egui::Ui) {
        let mut tools = std::mem::take(&mut self.tools.toolbar);
        tools.show(ui, self);
        self.tools.toolbar = tools;
    }

    /// The preflight review, asked for from the ribbon or the palette.
    pub(super) fn open_preflight(&mut self, ctx: &egui::Context) {
        let mut tools = std::mem::take(&mut self.tools.toolbar);
        if let Err(e) = tools.inspect(ctx, self) {
            self.report_problem(e);
        }
        self.tools.toolbar = tools;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn ordered_pins_survive_reopen_route_to_the_right_reviews_and_refuse_removed_commands() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Toolbar.ltproj");
        let p = Project::create(&root, "Toolbar", vec![0; 32]).unwrap();
        let pins = vec![Pin::Compare, Pin::Mirrors, Pin::Sequence { name: "Absent".into(), digest: "stale".into() }, Pin::Preflight];
        let layout = Layout { schema_version: 1, pins };
        layout.save(&p, &Layout::default()).unwrap();
        assert!(Layout::default().save(&p, &Layout::default()).is_err());
        drop(p);
        let ctx = egui::Context::default();
        let mut app = crate::tests::app(&ctx);
        assert!(app.load_project(crate::ProjectTarget::Open(root)));
        assert_eq!(Layout::read(app.project.as_ref().unwrap()).unwrap(), layout);
        let mut h = Harness::builder()
            .with_size([1200., 850.])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, app: &mut EditorWindow| app.project_toolbar(ui), app);
        h.run();
        h.get_by_label("Compare").click();
        h.run();
        assert!(h.state().compare.open);
        h.get_by_label("Mirror review").click();
        h.run();
        assert!(h.state().tools.memories.open);
        assert!(h.state().tools.toolbar.reason(&layout.pins[2], h.state()).is_some());
        h.get_by_label("Preflight").click();
        h.run();
        h.run();
        assert!(h.state().tools.toolbar.preview.is_some());
        Layout::default().save(h.state().project.as_ref().unwrap(), &layout).unwrap();
        assert!(Toolbar::default().run(&ctx, h.state_mut(), Pin::Compare).is_err());
        assert!(!h.state().grid.changes.can_undo());
    }
}
