//! Named Workspace layouts. Only project, version and definition identities
//! and view state are stored. The normal project opener owns draft recovery.
use super::*;
use crate::app::settings::WindowPlace;
use crate::compare::side::{CompareSide, Source};
use le_core::{limits::MAX_SMALL_FILE_BYTES, project::fsio};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Placement {
    current: Option<WindowPlace>,
    pending: Option<WindowPlace>,
}

impl Placement {
    pub(super) fn update(&mut self, ctx: &egui::Context) {
        if let Some(place) = self.pending.take() {
            if let Some([x, y]) = place.pos.filter(|_| place.title_bar_px().is_some_and(crate::app::graphics::on_a_screen)) {
                let scale = place.scale.clamp(0.5, 8.0) / ctx.pixels_per_point();
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(egui::pos2(x * scale, y * scale)));
            }
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(place.open_size().into()));
            ctx.send_viewport_cmd(ViewportCommand::Maximized(place.maximized));
            self.current = Some(place);
        } else if let Some(place) = crate::app::placing::window_place(ctx, self.current) {
            self.current = Some(place);
        }
    }
}

type Key = (String, String);

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Editor {
    root: PathBuf,
    project_id: String,
    version_id: String,
    label: String,
    element_id: String,
    placement: Option<WindowPlace>,
    cursor: usize,
    top: usize,
    sync: bool,
    sync_offset: i64,
    list: bool,
    picked: Option<Key>,
    maps: Vec<Key>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
enum OtherSide {
    Editor(usize),
    Saved {
        external: Option<PathBuf>,
        project_id: String,
        version: String,
        #[serde(default)]
        element: Option<String>,
        first: bool,
    },
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Comparison {
    owner: usize,
    other: OtherSide,
    offset: i64,
    connect: bool,
    visible: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Session {
    editors: Vec<Editor>,
    focused: Option<usize>,
    comparison: Option<Comparison>,
}

impl Session {
    fn capture(w: &Windows) -> Result<Self, String> {
        let (ids, editors): (Vec<_>, Vec<_>) = w
            .others
            .iter()
            .filter(|o| !o.closing)
            .filter_map(|o| {
                let app = &o.app;
                let d = app.session.document.as_ref()?;
                let p = w.projects.get(&d.root)?;
                Some((
                    o.id,
                    Editor {
                        root: d.root.clone(),
                        project_id: p.manifest().project_id.clone(),
                        version_id: d.version_id.clone(),
                        label: format!("{} · {}", d.project, d.version),
                        element_id: p.manifest().elements.get(app.grid.element_index)?.element_id.clone(),
                        placement: o.placement.pending.or(o.placement.current),
                        cursor: app.grid.cursor,
                        top: app.grid.top_offset(),
                        sync: app.session.sync_position,
                        sync_offset: app.session.sync_offset,
                        list: app.maps.show_list,
                        picked: app.maps.picked().map(|(p, m)| (p.to_owned(), m.to_owned())),
                        maps: app.maps.open_map_ids(),
                    },
                ))
            })
            .unzip();
        if editors.is_empty() {
            return Err("Open a project version first.".into());
        }
        let index = |id| ids.iter().position(|v| *v == id);
        let comparison = w.link.as_ref().and_then(|link| {
            let [a, b] = link.windows;
            let (owner, other) = if let Some(shadow) = w.shadow.as_ref() {
                let app = &w.others.iter().find(|o| o.id == shadow.owner)?.app;
                let side = app.compare.side_b.as_ref()?;
                let external = match &side.source {
                    Source::ThisProject => None,
                    Source::Other(path) => Some(path.clone()),
                };
                let p = side.project(app.session_project(&w.projects)?);
                (
                    index(shadow.owner)?,
                    OtherSide::Saved {
                        external,
                        project_id: p.manifest().project_id.clone(),
                        version: side.version_id.clone()?,
                        element: Some(p.manifest().elements.get(shadow.grid.element_index)?.element_id.clone()),
                        first: a == SHADOW,
                    },
                )
            } else {
                (index(a)?, OtherSide::Editor(index(b)?))
            };
            Some(Comparison {
                owner,
                other,
                offset: link.offset,
                connect: link.connect,
                visible: w.compare_window.as_ref().is_some_and(|c| c.open),
            })
        });
        Ok(Self { editors, focused: w.last_active.and_then(index), comparison })
    }
}

impl Comparison {
    fn restore(&self, w: &mut Windows, ids: &[Option<u64>]) -> Result<(), String> {
        let id = |i: usize| ids.get(i).copied().flatten().ok_or("One of the compared versions is unavailable.");
        let a = id(self.owner)?;
        if self.offset.unsigned_abs() > i64::MAX as u64 / 2 {
            return Err("Saved comparison offset is out of range.".into());
        }
        match &self.other {
            OtherSide::Editor(i) => {
                let b = id(*i)?;
                if a == b {
                    return Err("This comparison needs two different editors.".into());
                }
                w.link_editors(a, b);
            }
            OtherSide::Saved { external, project_id, version, element, first } => {
                if !w.acquire(a) {
                    return Err("Missing owner.".into());
                }
                let side = (|| {
                    let p = w.app(a).and_then(|app| app.project.as_ref()).ok_or("Missing owner.")?;
                    let side = match external {
                        Some(path) => {
                            CompareSide::other_memory(path, version, element.as_deref()).map_err(|e| format!("{} · {e}", path.display()))?
                        }
                        None => CompareSide::this_version(p, version).map_err(|e| e.to_string())?,
                    };
                    if &side.project(p).manifest().project_id != project_id {
                        return Err("The donor folder now contains a different project.".to_string());
                    }
                    Ok(side)
                })();
                w.park(a);
                let side = side?;
                // Keep the current comparison intact unless both sides opened successfully.
                w.unlink();
                let app = w.app(a).ok_or("Missing editor.")?;
                app.compare.set_side_b(side, app.grid.image.len());
                w.link_shadow(a);
                if *first && let Some(link) = &mut w.link {
                    link.windows.swap(0, 1);
                }
            }
        }
        let link = w.link.as_mut().ok_or("Unable to activate the comparison.")?;
        link.offset = self.offset;
        link.connect = self.connect;
        if let Some(window) = &mut w.compare_window {
            window.open = self.visible;
        }
        Ok(())
    }
}

impl Editor {
    fn restore(&self, o: &mut Other, report: &mut Vec<String>) -> bool {
        let app = &mut o.app;
        // Moving the cursor during an edit can split the two digits of a
        // single hex byte between addresses. Leave this whole window alone.
        if positions::position_busy(app) {
            report.push(format!("{} · finish the current edit or drag before restoring this window.", self.label));
            return false;
        }
        let index = app.project.as_ref().and_then(|p| p.manifest().elements.iter().position(|e| e.element_id == self.element_id));
        if index == Some(app.grid.element_index) && !app.grid.row_shown(self.cursor) {
            report.push(format!("{} · saved position 0x{:X} is hidden. Clear the row filter and restore again.", self.label, self.cursor));
            return false;
        }
        if !index.is_some_and(|i| app.switch_element(i)) {
            report.push(format!("{} · cannot activate the saved memory. Skipped the layout.", self.label));
            return false;
        }
        let p = app.project.as_ref().unwrap();
        o.placement.pending = self.placement;
        if self.sync && app.grid.row_filter_active() {
            report.push(format!("{} · sync will resume when the row filter is cleared.", self.label));
        }
        app.session.sync_position = self.sync;
        app.session.sync_offset = self.sync_offset;
        app.grid.follow_position(self.cursor, self.top, false);
        app.maps.show_list = self.list;
        let mut available = |(pack, map): &Key| {
            let ok =
                p.pack_list().any(|(def, on)| on && def.pack_id == *pack && def.map(map).is_some_and(|m| m.element_id == self.element_id));
            if !ok {
                report.push(format!("{} · unavailable map {map}", self.label));
            }
            ok
        };
        for (pack, map) in self.maps.iter().filter(|k| available(k)) {
            app.maps.open_window(pack, map);
        }
        if let Some((pack, map)) = self.picked.as_ref().filter(|k| available(k)) {
            app.maps.restore_pick(p, pack, map);
        }
        true
    }
}

// A project or version that cannot be opened is skipped, with no fallback to a
// different version.
struct Restore {
    layout: Session,
    ids: Vec<Option<u64>>,
}

impl Restore {
    fn new(layout: Session) -> Self {
        Self { layout, ids: Vec::new() }
    }

    fn advance(&mut self, w: &mut Windows, ctx: &egui::Context, report: &mut Vec<String>) -> bool {
        for editor in &self.layout.editors[self.ids.len()..] {
            let id = if !editor.root.is_dir() {
                None
            } else {
                let id = w.open_expected(ctx, editor.root.clone(), Some(editor.version_id.clone()), Some(&editor.project_id));
                (id != 0).then_some(id)
            };
            if let Some(id) = id.filter(|id| w.acquire(*id)) {
                let restored = w.others.iter_mut().find(|o| o.id == id).is_some_and(|o| editor.restore(o, report));
                w.park(id);
                self.ids.push(restored.then_some(id));
            } else {
                report.push(format!("{} · missing, changed or skipped project/version at {}", editor.label, editor.root.display()));
                self.ids.push(None);
            }
        }
        w.end_stale_link();
        if let Some(comparison) = &self.layout.comparison
            && let Err(e) = comparison.restore(w, &self.ids)
        {
            report.push(format!("Comparison unavailable. {e}"));
        }
        if let Some(Some(id)) = self.layout.focused.and_then(|i| self.ids.get(i)) {
            w.focus_editor(ctx, *id);
        }
        let count = self.ids.iter().flatten().count();
        report.insert(0, format!("Restored {count} of {} project windows.", self.ids.len()));
        true
    }
}

type Layouts = BTreeMap<String, Session>;

fn read(path: &Path) -> Result<Layouts, String> {
    match fsio::read_bounded(path, MAX_SMALL_FILE_BYTES) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Cannot read sessions. {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Layouts::default()),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LibraryEdit {
    Replace,
    Delete,
    Rename,
}

pub(super) struct Manager {
    confirm: Option<LibraryEdit>,
    path: PathBuf,
    layouts: Layouts,
    selected: String,
    name: String,
    report: Vec<String>,
    pending: Option<Restore>,
}

impl Manager {
    fn load(path: PathBuf) -> Result<Self, String> {
        let layouts = read(&path)?;
        let selected = layouts.keys().next().cloned().unwrap_or_default();
        Ok(Self { confirm: None, path, layouts, selected, name: String::new(), report: Vec::new(), pending: None })
    }

    fn save(&mut self, w: &Windows) -> Result<(), String> {
        let name = self.name.trim();
        let mut layouts = read(&self.path)?;
        if name.is_empty() || layouts.contains_key(name) {
            return Err("Choose a unique session name.".into());
        }
        layouts.insert(name.into(), Session::capture(w)?);
        self.store(layouts, name.into())?;
        self.name.clear();
        Ok(())
    }

    fn change(&mut self, edit: LibraryEdit, w: &Windows) -> Result<String, String> {
        let mut layouts = read(&self.path)?;
        let key = &self.selected;
        let Some(old) = layouts.remove(key).filter(|old| Some(old) == self.layouts.get(key)) else {
            return Err("This session changed. Reopen Saved sessions to refresh the list.".into());
        };
        let (selected, message) = match edit {
            LibraryEdit::Replace => {
                layouts.insert(key.clone(), Session::capture(w)?);
                (key.clone(), format!("Replaced “{key}”."))
            }
            LibraryEdit::Delete => (layouts.keys().next().cloned().unwrap_or_default(), format!("Deleted “{key}”.")),
            LibraryEdit::Rename => {
                let name = self.name.trim();
                if name.is_empty() || layouts.contains_key(name) || name == key {
                    return Err("Choose a unique session name.".into());
                }
                layouts.insert(name.into(), old);
                (name.into(), format!("Renamed “{key}” to “{name}”."))
            }
        };
        self.store(layouts, selected)?;
        if edit == LibraryEdit::Rename {
            self.name.clear();
        }
        Ok(message)
    }

    fn store(&mut self, layouts: Layouts, selected: String) -> Result<(), String> {
        let bytes = serde_json::to_vec(&layouts).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
            return Err("The session library exceeds the settings file size limit.".into());
        }
        std::fs::create_dir_all(self.path.parent().ok_or("Missing settings folder.")?).map_err(|e| e.to_string())?;
        fsio::atomic_write(&self.path, &bytes).map_err(|e| e.to_string())?;
        self.layouts = layouts;
        self.selected = selected;
        self.confirm = None;
        Ok(())
    }

    fn draw(&mut self, w: &Windows, ctx: &egui::Context) -> bool {
        let mut open = true;
        egui::Window::new("Saved sessions").open(&mut open).default_width(520.).collapsible(false).show(ctx, |ui| {
            ui.label(
                "Save project windows, map selections and comparison offsets. Drafts recover separately. Standalone files are excluded.",
            );
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("New session name"));
                if ui.add_enabled(!self.name.trim().is_empty(), egui::Button::new("Save session")).clicked() {
                    self.report = vec![self.save(w).err().unwrap_or_else(|| format!("Saved “{}”.", self.selected))];
                }
            });
            ui.separator();
            if self.layouts.is_empty() {
                ui.weak("No saved sessions yet.");
            } else {
                egui::ComboBox::from_label("Session").selected_text(&self.selected).show_ui(ui, |ui| {
                    for key in self.layouts.keys() {
                        if ui.selectable_value(&mut self.selected, key.clone(), key).changed() {
                            self.confirm = None;
                            self.report.clear();
                        }
                    }
                });
                if let Some(layout) = self.layouts.get(&self.selected) {
                    egui::ScrollArea::vertical().id_salt("layout-contents").max_height(180.).show(ui, |ui| {
                        for e in &layout.editors {
                            ui.label(format!("{} · {} map windows", e.label, e.maps.len())).on_hover_text(e.root.display().to_string());
                        }
                        if let Some(c) = &layout.comparison {
                            ui.label(format!("Comparison offset {:+} bytes", c.offset));
                            if let OtherSide::Saved { external: Some(path), .. } = &c.other {
                                ui.label(format!("Read-only donor · {}", path.display()));
                            }
                        }
                    });
                    ui.weak("Reuses open editors and keeps other windows open. A saved comparison replaces the active one.");
                    if let Some(edit) = self.confirm {
                        let label = if edit == LibraryEdit::Replace { "Replace" } else { "Delete" };
                        let target = if edit == LibraryEdit::Replace { " with the current layout" } else { "" };
                        ui.label(format!("{label} “{}”{target}? Saved projects and drafts stay unchanged.", self.selected));
                        ui.horizontal(|ui| {
                            if ui.button(format!("Confirm {}", label.to_lowercase())).clicked() {
                                self.confirm = None;
                                self.report = vec![self.change(edit, w).unwrap_or_else(|why| why)];
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm = None;
                            }
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Restore session").clicked() {
                                self.report.clear();
                                self.pending = Some(Restore::new(layout.clone()));
                            }
                            if ui.button("Replace…").clicked() {
                                self.confirm = Some(LibraryEdit::Replace);
                            }
                            if ui.button("Delete…").clicked() {
                                self.confirm = Some(LibraryEdit::Delete);
                            }
                        });
                        if ui
                            .add_enabled(!self.name.trim().is_empty(), egui::Button::new("Rename selected"))
                            .on_hover_text("Use the new session name above")
                            .clicked()
                        {
                            self.report = vec![self.change(LibraryEdit::Rename, w).unwrap_or_else(|why| why)];
                        }
                    }
                }
            }
            egui::ScrollArea::vertical().id_salt("layout-report").max_height(135.).show(ui, |ui| {
                for line in &self.report {
                    ui.label(line);
                }
            });
        });
        open
    }
}

impl Windows {
    pub(super) fn open_sessions(&mut self) {
        let Some(dir) = crate::app::settings::config_dir() else {
            self.first.report_problem("Missing settings folder.".into());
            return;
        };
        match Manager::load(dir.join("sessions.json")) {
            Ok(manager) => self.sessions = Some(manager),
            Err(e) => self.first.report_problem(e),
        }
    }

    pub(super) fn show_sessions(&mut self, ctx: &egui::Context) {
        if self.closing.is_some() || self.exit_requested {
            return;
        }
        let Some(mut manager) = self.sessions.take() else {
            return;
        };
        if !manager.draw(self, ctx) {
            return;
        }
        if let Some(pending) = &mut manager.pending
            && pending.advance(self, ctx, &mut manager.report)
        {
            manager.pending = None;
            ctx.request_repaint();
        }
        self.sessions = Some(manager);
    }
}

#[cfg(test)]
mod tests;
