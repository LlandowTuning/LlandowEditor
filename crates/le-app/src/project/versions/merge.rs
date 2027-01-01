//! A review of saved snapshots only. Applying creates a child without retargeting an editor.
use super::*;
use le_core::project::versions::{MergeChoice, MergeKind, MergeOp, MergeReview, MergeScope, VersionMerge};

pub(super) struct Combine {
    a: String,
    b: String,
    bases: Vec<String>,
    base: usize,
    op: MergeOp,
    name: String,
    index: String,
    preview: Option<VersionMerge>,
    view: Review,
}

/// Where the reader is in one preview and what was found for it. A build from
/// parts shows each part it adds through the same review.
#[derive(Default)]
pub(super) struct Review {
    pub(super) preflight: Option<Result<MergeReview, String>>,
    scope: Option<(usize, MergeScope)>,
    pub(super) problem: Option<String>,
    conflicts_only: bool,
    row: usize,
    page: usize,
}

impl Combine {
    pub(super) fn new(project: &Project, selected: &str) -> Self {
        let versions = &project.versions().versions;
        let b = versions.iter().rev().find(|v| v.version_id != selected);
        let mut form = Self {
            a: selected.into(),
            b: b.map(|v| v.version_id.clone()).unwrap_or_default(),
            bases: Vec::new(),
            base: 0,
            op: MergeOp::Union,
            name: format!("Combined {}", versions.len() + 1),
            index: project.versions_fingerprint().unwrap_or_default().to_owned(),
            preview: None,
            view: Review::default(),
        };
        form.update_bases(project);
        form
    }

    fn update_bases(&mut self, project: &Project) {
        self.preview = None;
        self.view.problem = None;
        self.bases.clear();
        match project.merge_bases(&self.a, &self.b) {
            Ok(ids) => self.bases = ids,
            Err(e) => self.view.problem = Some(e.to_string()),
        }
        // Prefer a base preceding both edits when one version descends from the other.
        self.base = self.bases.iter().position(|id| id != &self.a && id != &self.b).unwrap_or(0);
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, project: &mut Project, owner: &mut VersionsUi) -> bool {
        let live_index = project.versions_fingerprint().unwrap_or_default();
        if self.index != live_index || self.preview.as_ref().is_some_and(|p| !p.is_current(project)) {
            self.index = live_index.to_owned();
            self.update_bases(project);
            self.view.problem = Some("The saved versions changed or a definition was edited. Check the inputs and preview again.".into());
        }
        let mut close = false;
        let modal = dialog::modal(ctx, egui::Id::unique(("combine-versions", ctx.viewport_id()))).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 60.).clamp(260., 680.));
            dialog::heading(ui, "Combine versions");
            egui::ScrollArea::vertical().max_height((size.y - 165.).max(100.)).auto_shrink([false, true]).show(ui, |ui| {
                self.options(ui, project);
                if let Some(plan) = &mut self.preview {
                    ui.separator();
                    self.view.ranges(ui, project, plan);
                    self.view.checks(ui, project, plan);
                }
                if let Some(why) = &self.view.problem {
                    crate::kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why);
                }
                if !project.is_writable() {
                    ui.weak("The project is read-only.");
                }
            });
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    close = true;
                }
                if let Some(plan) = &self.preview {
                    let review = self.view.preflight.as_ref().and_then(|report| report.as_ref().ok());
                    let ready = project.is_writable() && review.is_some() && plan.unresolved() == 0 && !self.name.trim().is_empty();
                    let label = if review.is_some_and(MergeReview::needs_draft) { "Save as draft" } else { "Create version" };
                    if dialog::primary(ui, label, ready).clicked()
                        && let Some(report) = review
                    {
                        match project.save_reviewed_merge(plan, &self.name, report) {
                            Ok(id) => {
                                owner.refresh();
                                owner.select(&id);
                                owner.open = true;
                                owner.problem = None;
                                close = true;
                            }
                            Err(e) => {
                                self.view.preflight = None;
                                self.view.problem = Some(e.to_string());
                            }
                        }
                    }
                } else if dialog::primary(ui, "Preview changes", !self.bases.is_empty()).clicked() {
                    match project.preview_merge(&self.bases[self.base], &self.a, &self.b, self.op) {
                        Ok(plan) => {
                            self.view = Review::begin(&plan);
                            self.preview = Some(plan);
                            // The centered dialog grows to show the review.
                            ctx.request_repaint();
                        }
                        Err(e) => self.view.problem = Some(e.to_string()),
                    }
                }
            });
        });
        close || modal.should_close()
    }

    fn options(&mut self, ui: &mut egui::Ui, project: &Project) {
        ui.label("Compare saved versions in each memory. Enabled maps and stored axes use whole fields. Other data uses byte ranges. Drafts stay open.");
        let versions = &project.versions().versions;
        let label = |v: &Version| format!("{}  ·  {}  ·  {}", v.name, short_time(&v.created_at), short_hash(&v.version_id));
        let mut changed = false;
        let width = (ui.available_width() - 100.).clamp(125., 560.);
        egui::Grid::new("combine-options").num_columns(2).show(ui, |ui| {
            for (title, id) in [("A", &mut self.a), ("B", &mut self.b)] {
                let input = ui.label(title);
                let mut selected = versions.iter().position(|v| v.version_id == *id).unwrap_or(versions.len());
                let choice = egui::ComboBox::from_id_salt(("merge", title))
                    .width(width)
                    .show_index(ui, &mut selected, versions.len(), |i| {
                        versions.get(i).map(label).unwrap_or_else(|| "Choose a version".to_owned())
                    })
                    .labelled_by(input.id);
                if choice.changed()
                    && let Some(v) = versions.get(selected)
                {
                    *id = v.version_id.clone();
                    changed = true;
                }
                ui.end_row();
            }
            if changed {
                self.update_bases(project);
            }
            let base = ui.label("Shared base");
            if self.bases.is_empty() {
                ui.weak("Choose different versions.");
            } else {
                changed |= egui::ComboBox::from_id_salt("merge-base")
                    .width(width)
                    .show_index(ui, &mut self.base, self.bases.len(), |i| project.version(&self.bases[i]).map(label).unwrap_or_default())
                    .labelled_by(base.id)
                    .changed();
            }
            ui.end_row();
            ui.label("New child");
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(width).hint_text("Version name"));
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            for op in [MergeOp::Union, MergeOp::Subtract, MergeOp::Intersection] {
                changed |= ui.radio_value(&mut self.op, op, op.label()).changed();
            }
        });
        if changed {
            self.preview = None;
            if !self.bases.is_empty() {
                self.view.problem = None;
            }
        }
        ui.weak(match self.op {
            MergeOp::Union => "Keep the changes from either version. Choose each conflicting range.",
            MergeOp::Subtract => "Keep changes unique to A. Remove identical changes. For conflicts, keep the base to remove both edits.",
            MergeOp::Intersection => "Keep changes shared by both versions. Choose each conflicting range.",
        });
        ui.weak("The new version will be a child of the shared base and inherit its file layout.");
    }
}

impl Review {
    /// Start at the first range of a new preview, at its conflicts when it has any.
    pub(super) fn begin(plan: &VersionMerge) -> Self {
        Self { conflicts_only: plan.unresolved() > 0, ..Default::default() }
    }

    /// The ranges of a preview, one at a time, with the choice for each.
    pub(super) fn ranges(&mut self, ui: &mut egui::Ui, project: &Project, plan: &mut VersionMerge) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} changed bytes", plan.changed_bytes()));
            ui.label(format!("{} ranges reviewed or proposed", plan.ranges().len()));
            if !plan.conflicts().is_empty() {
                let count = format!("{} of {} conflicts unresolved", plan.unresolved(), plan.conflicts().len());
                if plan.unresolved() > 0 {
                    ui.colored_label(pal().warning(), count);
                } else {
                    ui.label(count);
                }
            }
        });
        if plan.ranges().is_empty() {
            ui.weak("Both versions match the base.");
            return;
        }
        if plan.unresolved() == 0 && plan.changed_bytes() == 0 {
            ui.weak("The result is identical to the base.");
        }
        ui.horizontal_wrapped(|ui| {
            if !plan.conflicts().is_empty() && ui.checkbox(&mut self.conflicts_only, "Conflicts only").changed() {
                self.row = 0;
                self.page = 0;
            }
            let n = if self.conflicts_only { plan.conflicts().len() } else { plan.ranges().len() };
            if navigator(ui, "Range", &mut self.row, n) {
                self.page = 0;
            }
            if self.conflicts_only && plan.unresolved() > 0 && ui.button("Next unresolved").clicked() {
                for k in 1..=n {
                    let i = (self.row + k) % n;
                    if plan.ranges()[plan.conflicts()[i]].choice.is_none() {
                        self.row = i;
                        self.page = 0;
                        break;
                    }
                }
            }
        });
        let index = if self.conflicts_only { plan.conflicts()[self.row] } else { self.row };
        let range = &plan.ranges()[index];
        let element = &project.manifest().elements[range.element];
        let kind = match range.kind {
            MergeKind::OnlyA => "A only",
            MergeKind::OnlyB => "B only",
            MergeKind::Identical => "Identical changes",
            MergeKind::Conflict => "Conflicting changes",
        };
        ui.label(format!(
            "{} · 0x{:08X}–0x{:08X} · {} bytes · {kind}",
            element.name,
            range.offsets.start,
            range.offsets.end - 1,
            range.offsets.len()
        ));
        let width = 16;
        let pages = range.offsets.len().div_ceil(width);
        // Keep the decision buttons at the same height between short and long ranges.
        ui.horizontal_wrapped(|ui| {
            navigator(ui, "Page", &mut self.page, pages);
        });
        let offset = width * self.page;
        let choice = range.choice;
        let conflict = range.kind == MergeKind::Conflict;
        let mut select = None;
        if let Some(mask) = range.masks() {
            let mask = mask[offset..].iter().take(width).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
            ui.monospace(format!("Field mask · {mask}"));
            ui.weak("Your choice affects only the selected bits. Other fields in this word are resolved separately.");
        }
        egui::ScrollArea::horizontal().id_salt("merge-sources").show(ui, |ui| {
            egui::Grid::new("merge-values").num_columns(2).show(ui, |ui| {
                ui.weak("Source");
                ui.weak(format!("Hex bytes from 0x{:08X}", range.offsets.start + offset));
                ui.end_row();
                for (from, title) in [(MergeChoice::Base, "Keep base"), (MergeChoice::A, "Take A"), (MergeChoice::B, "Take B")] {
                    let bytes = plan.bytes(index, from).unwrap();
                    let hex = bytes[offset..].iter().take(width).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
                    let redundant = matches!((range.kind, from), (MergeKind::OnlyA, MergeChoice::B) | (MergeKind::OnlyB, MergeChoice::A));
                    if redundant {
                        ui.weak(if from == MergeChoice::A { "A equals base" } else { "B equals base" });
                    } else if ui.radio(choice == Some(from), title).clicked() {
                        select = Some(from);
                    }
                    ui.monospace(hex);
                    ui.end_row();
                }
                ui.strong("Proposed");
                if choice.is_some() {
                    let bytes = plan.proposed_bytes(index).unwrap();
                    ui.monospace(bytes[offset..].iter().take(width).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
                } else {
                    ui.weak("Choose a source");
                }
                ui.end_row();
            });
        });
        if self.scope.as_ref().is_some_and(|(i, _)| *i != index) {
            self.scope = None;
        }
        let mut fields = plan.field_values(project, index).peekable();
        if fields.peek().is_some() {
            egui::ScrollArea::both().max_height(108.).id_salt("merge-fields").show(ui, |ui| {
                egui::Grid::new("merge-values-decoded").num_columns(5).striped(true).show(ui, |ui| {
                    for label in ["Field", "Base", "A", "B", "Proposed value"] {
                        ui.strong(label);
                    }
                    ui.end_row();
                    for [label, base, a, b, output] in fields.by_ref() {
                        ui.label(label);
                        for value in [base, a, b, output] {
                            ui.monospace(value);
                        }
                        ui.end_row();
                    }
                });
            });
        }
        drop(fields);
        if plan.has_map(index) {
            if self.scope.is_none() && ui.button("Review whole map…").clicked() {
                self.scope = plan.map_scope(project, index).map(|scope| (index, scope));
            }
            if let Some((_, scope)) = &self.scope {
                ui.label(format!("{} · {} decisions including changed axes and any conflicts", scope.name, scope.len()));
                if !scope.related.is_empty() {
                    ui.colored_label(pal().warning(), format!("Shared fields also affect {}", scope.related.join(", ")));
                }
                let mut apply = None;
                ui.horizontal_wrapped(|ui| {
                    for (from, label) in
                        [(MergeChoice::Base, "Keep map at base"), (MergeChoice::A, "Use map from A"), (MergeChoice::B, "Use map from B")]
                    {
                        if ui.button(label).clicked() {
                            apply = Some(from);
                        }
                    }
                });
                if let Some(from) = apply {
                    self.problem = plan.resolve_map(project, index, from).err().map(|e| e.to_string());
                    self.preflight = None;
                    self.scope = None;
                }
            }
        }
        if let Some(from) = select {
            self.problem = plan.resolve(index, from).err().map(|e| e.to_string());
            self.preflight = None;
        }
        if conflict {
            ui.weak("Choose a source for this entire field or range, including other pages. Unresolved fields retain their base bits until chosen.");
        }
    }

    /// The checks of the image a resolved preview gives.
    pub(super) fn checks(&mut self, ui: &mut egui::Ui, project: &Project, plan: &VersionMerge) {
        if plan.unresolved() > 0 {
            return;
        }
        ui.separator();
        ui.strong("Merged image preflight");
        let review = self.preflight.get_or_insert_with(|| plan.preflight(project).map_err(|e| e.to_string()));
        match review {
            Err(why) => {
                ui.colored_label(ui.visuals().error_fg_color, why.as_str());
                if ui.button("Retry preflight").clicked() {
                    self.preflight = None;
                }
            }
            Ok(result) => {
                for (index, memory) in result.memories.iter().enumerate() {
                    let name = &project.manifest().elements[index].name;
                    let checks = le_core::checksum::Summary::of(&memory.checksums);
                    ui.label(format!(
                        "{name} · {} bytes changed from Original · Checksums · {}",
                        memory.report.changed_bytes,
                        checks.label()
                    ));
                    for report in memory.checksums.iter().filter(|r| r.status != le_core::checksum::Status::Verified) {
                        ui.colored_label(pal().warning(), format!("{} · {}", report.name, report.status.label()));
                    }
                    for (&kind, group) in &memory.report.findings {
                        let label = crate::project::formats_io::finding_label(kind);
                        ui.push_id((index, kind), |ui| {
                            ui.collapsing(format!("{label} · {}", group.count), |ui| {
                                for (at, detail) in &group.examples {
                                    let address = at.map_or_else(String::new, |n| format!("0x{n:X} · "));
                                    ui.label(format!("{address}{detail}"));
                                }
                            });
                        });
                    }
                }
                if result.needs_draft() {
                    ui.colored_label(pal().warning(), "Findings remain. Saving marks this child as Draft. No bytes will be corrected.");
                }
                ui.weak("Built-in checks only. Verify provider checks separately before export.");
            }
        }
    }
}

fn navigator(ui: &mut egui::Ui, title: &str, position: &mut usize, total: usize) -> bool {
    let before = *position;
    if ui.add_enabled(*position > 0, egui::Button::new("‹")).on_hover_text(format!("Previous {}", title.to_lowercase())).clicked() {
        *position -= 1;
    }
    let l = ui.label(title);
    let mut number = *position + 1;
    if ui.add(egui::DragValue::new(&mut number).range(1..=total)).labelled_by(l.id).changed() {
        *position = number - 1;
    }
    ui.label(format!("of {total}"));
    if ui.add_enabled(*position + 1 < total, egui::Button::new("›")).on_hover_text(format!("Next {}", title.to_lowercase())).clicked() {
        *position += 1;
    }
    *position != before
}
