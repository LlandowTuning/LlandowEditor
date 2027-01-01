//! The map list's multi-selection and the two ways to preview a batch of writes.

use std::collections::BTreeSet;

use super::*;
use crate::app::background::Background;
use crate::app::document::DocumentStamp;
use crate::maps_ui::list::{MapIndex, Row};
use le_core::maps::batch::Preview;
use le_services::matching::{Banks, Relation};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

struct Search {
    cancel: Arc<AtomicBool>,
    rx: Background<Result<Vec<Relation>, String>>,
    keys: Vec<MapIndex>,
    stamp: DocumentStamp,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
use le_ui::dialog;

mod recipes;

type Packs<'a> = &'a [(&'a Pack, bool)];

/// Map indices are valid for one generation only. Reordering packs, disabling
/// them or changing a definition discards both the selection and any preview.
#[derive(Default)]
pub(super) struct Batch {
    generation: u64,
    anchor: Option<MapIndex>,
    selected: BTreeSet<MapIndex>,
    dialog: Option<Dialog>,
}

fn visible(row: &Row) -> Option<MapIndex> {
    match row {
        Row::Map { pi, mi, enabled: true, .. } => Some((*pi, *mi)),
        _ => None,
    }
}

impl Batch {
    pub(super) fn cancel_search(&mut self) {
        if let Some(dialog) = self.dialog.as_mut()
            && matches!(dialog.task, Task::Banks { .. })
            && dialog.members.is_none()
        {
            dialog.clear();
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    pub(super) fn keys(&self) -> &BTreeSet<MapIndex> {
        &self.selected
    }

    pub(super) fn sync_group(&mut self, source: MapIndex, members: Vec<MapIndex>, project: &Project, grid: &HexGrid) {
        let mut dialog = Dialog::new(Task::Banks { source });
        dialog.members = Some(members);
        dialog.preview(&project.pack_list().collect::<Vec<_>>(), project, grid);
        self.dialog = Some(dialog);
    }

    pub fn open(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn selected(&self, key: MapIndex, picked: bool) -> bool {
        if self.selected.is_empty() { picked } else { self.selected.contains(&key) }
    }

    pub fn click(&mut self, ui: &Ui, key: MapIndex, rows: &[Row], writable: bool) -> bool {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command || i.modifiers.ctrl, i.modifiers.shift));
        if !writable || (!ctrl && !shift) {
            self.selected.clear();
            self.anchor = writable.then_some(key);
            return false;
        }
        if shift {
            let at = |k| rows.iter().position(|row| visible(row) == Some(k));
            if let (Some(a), Some(b)) = (self.anchor.and_then(at), at(key)) {
                if !ctrl {
                    self.selected.clear();
                }
                self.selected.extend(rows[a.min(b)..=a.max(b)].iter().filter_map(visible));
                return true;
            }
        }
        if self.selected.is_empty() {
            self.selected.extend(self.anchor);
        }
        self.toggle(key);
        true
    }

    fn toggle(&mut self, key: MapIndex) {
        if !self.selected.remove(&key) {
            self.selected.insert(key);
        }
        self.anchor = self.selected.contains(&key).then_some(key);
    }

    fn edit(&mut self) {
        self.dialog = Some(Dialog::new(Task::Edit { targets: self.selected.clone(), op: EntryOp::Add }));
    }

    pub fn toolbar(&mut self, ui: &mut Ui, project: &Project) {
        if self.generation != project.pack_generation() {
            *self = Self { generation: project.pack_generation(), ..Self::default() };
        }
        if !self.selected.is_empty() && project.is_writable() {
            // Range selection may cross an expanded source pack. Keep it
            // out of edit tools even when the endpoints are both editable.
            let editable: Vec<_> = project.pack_list().map(|(p, enabled)| enabled && !p.is_source()).collect();
            self.selected.retain(|&(pi, _)| editable.get(pi) == Some(&true));
            if self.selected.is_empty() {
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button(format!("Edit selected maps ({})…", self.selected.len())).clicked() {
                    self.edit();
                }
                if ui.button("Clear selection").clicked() {
                    self.selected.clear();
                    self.anchor = None;
                }
            });
        }
    }

    pub fn menu(&mut self, ui: &mut Ui, key: MapIndex, rows: &[Row], project: &Project, _grid: &HexGrid) {
        if project.pack_list().nth(key.0).is_none_or(|(pack, _)| pack.is_source()) {
            return;
        }
        if project.is_writable() {
            let selected = self.selected.contains(&key);
            if ui.button(if selected { "Remove from selection" } else { "Select for multi-map edit" }).clicked() {
                self.toggle(key);
            }
            if ui.button("Select all visible maps").on_hover_text("Select visible maps in enabled, editable packs").clicked() {
                self.selected = rows.iter().filter_map(visible).collect();
                self.anchor = Some(key);
            }
            if selected && ui.button("Edit selected maps…").clicked() {
                self.edit();
            }
        }
        if ui.button("Saved edits…").on_hover_text("Preview a reviewed numeric edit on matching definitions in this project").clicked() {
            self.dialog = Some(recipes::open());
        }
        if ui
            .button("Compare code banks…")
            .on_hover_text("Use this map as the source and choose which differences to synchronise")
            .clicked()
        {
            self.dialog = Some(Dialog::new(Task::Banks { source: key }));
        }
        ui.separator();
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        project: &Project,
        grid: &mut HexGrid,
        registry: &le_core::checksum::Registry,
        service: Option<&le_services::Services>,
    ) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if self.generation != project.pack_generation() || dialog.show(ctx, project, grid, registry, service) {
            self.dialog = None;
        }
    }
}

enum Task {
    Edit { targets: BTreeSet<MapIndex>, op: EntryOp },
    Replay(recipes::Library),
    Banks { source: MapIndex },
}

struct Target {
    key: MapIndex,
    reason: String,
    preview: Result<Preview, String>,
    checked: bool,
    omitted: HashSet<usize>,
    edited: HashSet<usize>,
}

impl Target {
    fn new(key: MapIndex, reason: &str, preview: Result<Preview, String>, checked: bool) -> Self {
        Self { key, reason: reason.into(), preview, checked, omitted: HashSet::new(), edited: HashSet::new() }
    }

    fn locked(&self, packs: Packs<'_>) -> Option<String> {
        if packs[self.key.0].0.is_source() { Some("Source map · Read-only".into()) } else { get(packs, self.key).locked() }
    }

    fn count(&self) -> usize {
        self.preview.as_ref().map_or(0, |p| p.changes.len() - self.omitted.len())
    }
}

fn get<'a>(packs: Packs<'a>, (pi, mi): MapIndex) -> &'a MapDef {
    &packs[pi].0.maps[mi]
}

fn cells(count: usize) -> &'static str {
    if count == 1 { "cell" } else { "cells" }
}

struct Dialog {
    search: Option<Search>,
    task: Task,
    members: Option<Vec<MapIndex>>,
    relative: bool,
    focus_value: bool,
    text: String,
    rows: Vec<Target>,
    detail: usize,
    stamp: Option<DocumentStamp>,
    error: Option<String>,
    save_name: String,
    saved: Option<String>,
    blocked: Vec<String>,
}

impl Dialog {
    fn new(task: Task) -> Self {
        Self {
            task,
            members: None,
            relative: false,
            search: None,
            focus_value: true,
            text: String::new(),
            rows: Vec::new(),
            detail: 0,
            stamp: None,
            error: None,
            save_name: String::new(),
            saved: None,
            blocked: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.search = None;
        self.rows.clear();
        self.stamp = None;
        self.detail = 0;
        self.error = None;
        self.saved = None;
        self.blocked.clear();
    }

    fn preview(&mut self, packs: Packs<'_>, project: &Project, grid: &HexGrid) {
        self.clear();
        let image = &grid.image;
        match &self.task {
            Task::Edit { targets, op } => {
                let op = match entry_op(*op, &self.text) {
                    Ok(op) => op,
                    Err(e) => {
                        self.error = Some(e);
                        return;
                    }
                };
                for &key in targets {
                    let preview = Preview::edit(get(packs, key), image, &op);
                    self.rows.push(Target::new(key, "", preview, !packs[key.0].0.is_source()));
                }
            }
            Task::Replay(library) => {
                (self.rows, self.blocked) = library.review(packs, project, image);
            }
            Task::Banks { source } => {
                if let Some(members) = &self.members {
                    let src = packs[source.0].0.with_table(get(packs, *source));
                    for &key in members {
                        let target = packs[key.0].0.with_table(get(packs, key));
                        let preview =
                            if self.relative { Preview::bank_delta(&src, &target, image) } else { Preview::compare(&src, &target, image) };
                        let mut row = Target::new(key, "Saved group", preview, false);
                        if self.relative
                            && let Ok(p) = &row.preview
                        {
                            for (i, cell) in p.changes.iter().enumerate() {
                                let original = le_core::decode(image.original(), target.cell_offset(cell.row, cell.col), target.storage)
                                    .map(|v| target.field(v));
                                if original != Some(cell.before) {
                                    row.edited.insert(i);
                                }
                            }
                            row.omitted.clone_from(&row.edited);
                            if !row.edited.is_empty() {
                                row.reason = format!("{} edited cells · review overrides", row.edited.len());
                            }
                        }
                        self.rows.push(row);
                    }
                    self.stamp = Some(DocumentStamp::capture(grid, Some(project)));
                    return;
                }
                return;
            }
        }
        self.stamp = Some(DocumentStamp::capture(grid, Some(project)));
    }

    fn find_banks(
        &mut self,
        ctx: &egui::Context,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
        services: le_services::Services,
    ) -> Result<(), String> {
        let Task::Banks { source } = self.task else { return Err("Select a source.".into()) };
        self.clear();
        let text = self.text.trim();
        let spacing = if text.is_empty() {
            None
        } else {
            let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).or_else(|| text.strip_prefix('$')).unwrap_or(text);
            Some(u64::from_str_radix(hex, 16).ok().filter(|n| *n > 0).ok_or("Enter a positive hexadecimal bank spacing.")?)
        };
        let image = project.original(grid.element_index).ok_or("Missing original.")?.to_vec();
        let src = get(packs, source).clone();
        if src.element_id != project.manifest().elements[grid.element_index].element_id {
            return Err("Select the source memory.".into());
        }
        let mut keys = Vec::new();
        let mut maps = Vec::new();
        for (pi, (pack, enabled)) in packs.iter().enumerate() {
            if !enabled {
                continue;
            }
            for (mi, m) in pack.maps.iter().enumerate() {
                if m.element_id == src.element_id && (pi, mi) != source {
                    keys.push((pi, mi));
                    maps.push(m.clone());
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        // A cancelled search is dropped with its job, so nobody reads its answer.
        let rx = Background::spawn(ctx, "lt-related", move || {
            let request = Banks { image: &image, source: &src, candidates: &maps, spacing, retain_inputs: true };
            services.related_maps(&request, stop).and_then(|hits| request.validate(&hits).map(|_| hits))
        });
        self.search = Some(Search { cancel, rx, keys, stamp: DocumentStamp::capture(grid, Some(project)) });
        Ok(())
    }

    fn poll_banks(&mut self, packs: Packs<'_>, project: &Project, grid: &HexGrid, online: bool) {
        let Task::Banks { source } = self.task else { return };
        if self.members.is_some() {
            return;
        }
        if !online {
            self.clear();
            self.error = Some("Sign in to find related maps.".into());
            return;
        }
        let Some(job) = self.search.as_ref() else { return };
        if !job.stamp.matches(grid, Some(project)) {
            self.clear();
            self.error = Some("Source changed. Review the maps again.".into());
            return;
        }
        match job.rx.answer("Map search stopped.") {
            Some(Ok(hits)) => {
                let src = packs[source.0].0.with_table(get(packs, source));
                for hit in hits {
                    let key = job.keys[hit.index];
                    let target = packs[key.0].0.with_table(get(packs, key));
                    self.rows.push(Target::new(key, &hit.reason, Preview::compare(&src, &target, &grid.image), false));
                }
                self.rows.sort_by_key(|r| get(packs, r.key).address);
                self.stamp = Some(DocumentStamp::capture(grid, Some(project)));
            }
            Some(Err(message)) => self.error = Some(message),
            None => return,
        }
        self.search = None;
    }

    fn proposal(
        &self,
        packs: Packs<'_>,
        project: &Project,
        grid: &HexGrid,
        registry: &le_core::checksum::Registry,
    ) -> Result<Proposal, String> {
        if !self.blocked.is_empty() {
            return Err("Some saved edits cannot be verified.".into());
        }
        if !project.is_writable() || !self.stamp.as_ref().is_some_and(|s| s.matches(grid, Some(project))) {
            return Err("The file changed or is read-only. Preview again.".into());
        }
        use crate::compare::protection::{Location, hit};
        let protected = Location::new(project, grid.element_index).read(registry)?;
        let mut parts = Vec::new();
        for row in self.rows.iter().filter(|row| row.checked) {
            if packs[row.key.0].0.is_source() {
                return Err("Copy source maps to an editable pack before editing.".into());
            }
            let map = get(packs, row.key);
            let preview = row.preview.as_ref().map_err(|e| format!("{} · {e}", map.name))?;
            if row.count() > 0 {
                if map.element_id != project.active_element().element_id {
                    return Err("The selected map belongs to another memory.".into());
                }
                for (index, cell) in preview.changes.iter().enumerate().filter(|(i, _)| !row.omitted.contains(i)) {
                    let intersects = |m: &MapDef| {
                        let start = m.cell_offset(cell.row, cell.col);
                        hit(&protected, start..start + m.width())
                    };
                    if intersects(map) || matches!(self.task, Task::Banks { source } if intersects(get(packs,source))) {
                        return Err(format!("{} · cell {} overlaps configured checksum storage.", map.name, index + 1));
                    }
                }
                let part = preview.proposal(map, &grid.image, |i| !row.omitted.contains(&i)).map_err(|e| format!("{} · {e}", map.name))?;
                parts.push(part);
            }
        }
        let action = match self.task {
            Task::Edit { .. } => "Edit selected maps",
            Task::Replay(_) => "Apply saved edits",
            Task::Banks { .. } => "Synchronise code banks",
        };
        let combined = le_core::edit::join(action, parts)
            .map_err(|_| "The selected maps write overlapping bytes. Select only one of the overlapping maps.")?;
        if combined.is_empty() {
            return Err("Choose at least one change.".into());
        }
        // An imported definition may describe the same bytes as another map's
        // breakpoints. Axis edits require their own shared-axis review (MAP-8).
        let element = &project.active_element().element_id;
        for map in packs.iter().flat_map(|(p, _)| &p.maps).filter(|m| &m.element_id == element) {
            for dir in [maps::AxisDir::X, maps::AxisDir::Y] {
                for range in map.axis_ranges(dir) {
                    let n = combined.patches.partition_point(|p| p.offset + p.after.len() <= range.start);
                    if combined.patches.get(n).is_some_and(|p| p.offset < range.end) {
                        return Err(format!(
                            "Selected cells overlap the {} axis of {}. Review that axis separately.",
                            dir.label(),
                            map.name
                        ));
                    }
                }
            }
        }
        Ok(combined)
    }

    fn show(
        &mut self,
        ctx: &egui::Context,
        project: &Project,
        grid: &mut HexGrid,
        registry: &le_core::checksum::Registry,
        service: Option<&le_services::Services>,
    ) -> bool {
        let packs: Vec<_> = project.pack_list().collect();
        let banks = matches!(self.task, Task::Banks { .. });
        self.poll_banks(&packs, project, grid, service.is_some());
        let title = match self.task {
            Task::Replay(_) => "Saved edits",
            Task::Banks { .. } => "Compare code banks",
            Task::Edit { .. } => "Edit selected maps",
        };
        let mut open = true;
        let mut close = false;
        dialog::window(ctx, title).default_width(680.0).collapsible(false).open(&mut open).show(ctx, |ui| {
            if self.stamp.as_ref().is_some_and(|s| !s.matches(grid, Some(project))) {
                self.clear();
                self.error = Some("The working file changed. Preview again.".into());
            }
            let mut changed = false;
            let mut run = false;
            let mut upload = None;
            match &mut self.task {
                Task::Edit { targets, op } => {
                    use crate::kit::{TabItem, tabs};
                    dialog::heading(ui, &format!("{} maps selected", targets.len()));
                    ui.weak("Changes use each map’s own units and leave the axes unchanged.");
                    let operations = [
                        TabItem::new(EntryOp::Add, "Add"),
                        TabItem::new(EntryOp::Set, "Set"),
                        TabItem::new(EntryOp::Multiply, "Multiply"),
                        TabItem::new(EntryOp::Percent, "Percent"),
                        TabItem::new(EntryOp::Round, "Round"),
                        TabItem::new(EntryOp::Limit, "Limit"),
                    ];
                    if let Some(next) = tabs(ui, *op, &operations) {
                        *op = next;
                        changed = true;
                    }
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label(match op {
                            EntryOp::Percent => "Change by %",
                            EntryOp::Limit => "Range",
                            EntryOp::Round => "Decimals",
                            EntryOp::Multiply => "Factor",
                            _ => "Value",
                        });
                        let entry = ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(144.0).hint_text(op.hint())).labelled_by(label.id);
                        if std::mem::take(&mut self.focus_value) {
                            entry.request_focus();
                        }
                        changed |= entry.changed();
                        run = dialog::secondary(ui, "Preview changes", true).clicked() || (entry.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    });
                }
                Task::Replay(library) => {
                    (changed,run)=library.controls(ui);
                }
                Task::Banks { source } => {
                    let map = get(&packs, *source);
                    dialog::heading(ui, &format!("Source  ·  {}  ·  {}", packs[source.0].0.name, map.name));
                    ui.monospace(format!("0x{:08X}  ·  {}", map.address, map.size_text()));
                    ui.label("Check targets to copy source cells. Verify each match. Axes stay unchanged.");
                    if self.members.is_some() {
                        run=ui.checkbox(&mut self.relative, "Apply difference from each bank’s Original").changed();
                        if self.relative {
                            ui.weak("Each target starts from its own Original. Only source changes are proposed. Previously edited targets are unchecked.");
                        }
                        run |= dialog::secondary(ui, "Refresh group comparison", true).clicked();
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            let label = ui.label("Bank spacing (hex)");
                            let entry = ui
                                .add(egui::TextEdit::singleline(&mut self.text).font(egui::TextStyle::Monospace).hint_text("Automatic").desired_width(115.0))
                                .labelled_by(label.id);
                            changed |= entry.changed();
                            if self.search.is_some() {
                                changed |= ui.button("Cancel search").clicked();
                            } else if dialog::secondary(ui, "Find related maps", service.is_some())
                                .on_hover_text("Send this memory’s Original and enabled map definitions to your online service.")
                                .clicked()
                            {
                                upload = service.cloned();
                            }
                        });
                        ui.weak("Automatic uses map names, IDs and Original cells. Enter a spacing to find equal-size maps at multiples of that offset in either direction.");
                    }
                }
            }
            if changed {
                self.clear();
            }
            if let Some(service) = upload {
                if let Err(e) = self.find_banks(ctx, &packs, project, grid, service) {
                    self.error = Some(e);
                }
            } else if run {
                self.preview(&packs, project, grid);
            }
            if !self.rows.is_empty() {
                ui.separator();
                self.table(ui, &packs, project.is_writable());
                if matches!(self.task,Task::Edit{..}) {
                    self.save_controls(ui, &packs, project, grid, registry);
                }
            } else if self.stamp.is_some() && banks {
                ui.label("No related maps found in enabled packs. Try a bank spacing.");
            }
            if !self.blocked.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color,"Cannot apply this set. Resolve the following items and preview again.");
                egui::ScrollArea::vertical().id_salt("saved-edit-errors").max_height(90.).show(ui,|ui| {
                    for why in &self.blocked {ui.label(why);}
                });
            }
            if let Some(why) = &self.error {
                crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, why);
            }
            if !project.is_writable() {
                ui.weak("This project is read-only.");
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    close = true;
                }
                let count: usize = self.rows.iter().filter(|r| r.checked).map(Target::count).sum();
                let valid = self.blocked.is_empty() && self.rows.iter().filter(|r| r.checked).all(|r| r.preview.is_ok());
                let caption = if banks { "Synchronise selected" } else { "Apply selected" };
                if dialog::primary(ui, caption, project.is_writable() && valid && count > 0).clicked() {
                    match self.proposal(&packs, project, grid, registry) {
                        Ok(p) => {
                            grid.note = Some(p.summary());
                            grid.commit(p);
                            close = true;
                        }
                        Err(why) => self.error = Some(why),
                    }
                }
                if !valid && self.blocked.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, "Resolve or uncheck blocked maps.");
                } else if !self.rows.is_empty() {
                    let selected = self.rows.iter().filter(|r| r.checked && r.count() > 0).count();
                    let total = self.rows.len();
                    let maps = if total == 1 { "map" } else { "maps" };
                    ui.weak(format!("{selected} of {total} {maps}  ·  {count} {} selected  ·  one undo", cells(count)));
                }
            });
        });
        close || !open
    }

    fn table(&mut self, ui: &mut Ui, packs: Packs<'_>, writable: bool) {
        let height = ((ui.ctx().content_rect().height() - 390.) * 0.5).clamp(64., 188.);
        let source = match self.task {
            Task::Banks { source } => Some(get(packs, source)),
            _ => None,
        };
        let line = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt("targets").max_height(height).show_rows(ui, line, self.rows.len(), |ui, range| {
            for i in range {
                let row = &mut self.rows[i];
                let map = get(packs, row.key);
                let offset = source.map_or_else(String::new, |s| {
                    let sign = if map.address >= s.address { '+' } else { '-' };
                    format!("  ({sign}0x{:X})", map.address.abs_diff(s.address))
                });
                let reason = if row.reason.is_empty() { String::new() } else { format!("  ·  {}", row.reason) };
                let flag = if map.potential { "  ·  potential" } else { "" };
                let name = format!("{}  ·  {}  ·  0x{:X}{offset}{reason}{flag}", packs[row.key.0].0.name, map.name, map.address);
                let locked = row.locked(packs);
                let status = match &row.preview {
                    Err(_) => "Blocked".to_string(),
                    Ok(_) if locked.is_some() => "Read-only".to_string(),
                    Ok(p) if p.changes.is_empty() => "No differences".to_string(),
                    Ok(p) => format!("{} / {} {}", row.count(), p.changes.len(), cells(p.changes.len())),
                };
                ui.horizontal(|ui| {
                    let editable = !packs[row.key.0].0.is_source() && (source.is_none() || (locked.is_none() && row.preview.is_ok()));
                    let toggle = ui.add_enabled(writable && editable, egui::Checkbox::without_text(&mut row.checked));
                    let label = format!("Include {} at 0x{:X}", map.name, map.address);
                    toggle.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, writable && editable, row.checked, &label));
                    if toggle.on_hover_text(label).changed() {
                        self.error = None;
                        self.detail = i;
                    }
                    let ink = match &row.preview {
                        Err(_) => ui.visuals().error_fg_color,
                        Ok(_) if locked.is_some() || row.count() == 0 => crate::theme::pal().muted,
                        Ok(_) => crate::theme::pal().accent,
                    };
                    ui.add_sized([108.0, line], egui::Label::new(egui::RichText::new(status).color(ink)).truncate());
                    if ui.add(egui::Button::selectable(self.detail == i, &name).truncate()).on_hover_text(&name).clicked() {
                        self.detail = i;
                    }
                });
            }
        });
        ui.separator();
        let row = &mut self.rows[self.detail];
        let map = get(packs, row.key);
        ui.strong(format!("{}  ·  0x{:X}  ·  {}  ·  {} {}", map.name, map.address, map.size_text(), map.storage.label(), map.unit));
        let preview = match &row.preview {
            Ok(p) => p,
            Err(why) => {
                ui.colored_label(ui.visuals().error_fg_color, why);
                return;
            }
        };
        if preview.changes.is_empty() {
            ui.weak("No cells would change.");
            return;
        }
        let locked = row.locked(packs);
        if let Some(why) = &locked {
            ui.weak(why);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(if self.relative {
                "Current → Original + source change"
            } else if source.is_some() {
                "Current → From source"
            } else {
                "Current → Proposed"
            });
            if locked.is_some() {
                return;
            }
            if ui.small_button("All cells").clicked() {
                row.omitted.clear();
                self.error = None;
            }
            if ui.small_button("No cells").clicked() {
                row.omitted = (0..preview.changes.len()).collect();
                self.error = None;
            }
            if !row.checked {
                ui.weak("Map unchecked");
            }
        });
        egui::ScrollArea::vertical().id_salt(("cell-differences", row.key)).max_height(height).show_rows(
            ui,
            line,
            preview.changes.len(),
            |ui, range| {
                for i in range {
                    let cell = &preview.changes[i];
                    let mut selected = !row.omitted.contains(&i);
                    let at = map.cell_offset(cell.row, cell.col);
                    let value = |raw| format!("{}  [0x{raw:X}]", map.format_value(raw));
                    let mut label =
                        format!("R{} C{}  ·  0x{at:X}  ·  {} → {}", cell.row + 1, cell.col + 1, value(cell.before), value(cell.after));
                    if row.edited.contains(&i) {
                        label.push_str("  ·  overrides an existing edit");
                    }
                    if ui
                        .add_enabled(
                            writable && locked.is_none(),
                            egui::Checkbox::new(&mut selected, egui::RichText::new(label).monospace()),
                        )
                        .changed()
                    {
                        if selected {
                            row.omitted.remove(&i);
                        } else {
                            row.omitted.insert(i);
                        }
                        self.error = None;
                    }
                }
            },
        );
    }
}

#[test]
fn a_restored_pick_clears_the_newer_batch_even_when_the_pick_is_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let mut project = Project::create(&d.path().join("Pick.ltproj"), "Pick", vec![0; 32]).unwrap();
    let mut pack = Pack::new("Test", le_core::maps::Origin::User);
    for address in 0..3 {
        pack.maps.push(MapDef::new(&format!("Map {address}"), &element_of(&project), address, 1, 1, le_core::DataMode::U8));
    }
    let mut ui = MapsUi::new();
    let key = (&pack.pack_id, &pack.maps[0].map_id);
    project.save_pack(pack.clone()).unwrap();
    ui.pick(&project, key.0, key.1);
    ui.batch.selected.extend([(0, 1), (0, 2)]);
    ui.batch.anchor = Some((0, 1));
    ui.restore_pick(&project, key.0, key.1);
    assert!(ui.batch.keys().is_empty() && ui.batch.anchor.is_none());
    assert_eq!(ui.picked(), Some((key.0.as_str(), key.1.as_str())));
}
