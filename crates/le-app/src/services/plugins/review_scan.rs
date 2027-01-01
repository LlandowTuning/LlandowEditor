//! Preview provider snapshots after applying this project's hidden maps.
use super::*;
use crate::services::ident::MapGroup;
pub(super) mod identification;
use le_ui::dialog;
/// Exclude mutable record identity, notes and detector attribution. Keep
/// quantity, layout, conversions, axes and names in the duplicate decision.
pub(crate) fn interpretation(m: &MapDef) -> String {
    let mut v = serde_json::to_value(m).expect("serialisable definition");
    if let Some(obj) = v.as_object_mut() {
        if m.evidence.is_none() {
            obj.remove("name");
        }
        for key in ["mapId", "potential", "evidence", "description", "comment", "folder"] {
            obj.remove(key);
        }
    }
    v.to_string()
}

fn axis_summary(axis: &le_core::maps::Axis) -> String {
    use le_core::maps::AxisSource;
    let mut text = match &axis.source {
        AxisSource::Index => "indices".to_owned(),
        AxisSource::Fixed { values } => {
            let mut shown = values.iter().take(8).map(f64::to_string).collect::<Vec<_>>().join(", ");
            if values.len() > 8 {
                shown.push_str(&format!(", … ({} values)", values.len()));
            }
            shown
        }
        AxisSource::Memory { storage, signed, factor, offset, formula, .. }
        | AxisSource::EmbeddedInRow { storage, signed, factor, offset, formula } => {
            let location =
                if let AxisSource::Memory { address, .. } = &axis.source { format!("@ {address:X}") } else { "in rows".to_owned() };
            let scale = if let Some(formula) = formula { format!("{formula:?}") } else { format!("×{factor} + {offset}") };
            format!("{location} {} {} {scale}", storage.label(), if *signed { "signed" } else { "unsigned" })
        }
    };
    if axis.stride != 0 {
        text.push_str(&format!(" · {} spare bytes", axis.stride));
    }
    if axis.backwards {
        text.push_str(" · reversed");
    }
    format!("{} {} {text}", axis.name, axis.unit)
}

pub(crate) fn summary(m: &MapDef) -> String {
    let evidence = m.evidence.as_ref();
    let confidence = evidence.and_then(|e| e.confidence).map_or_else(|| "unscored".to_owned(), |n| format!("{n}%"));
    let mut layout = if m.column_major { "column-major".to_owned() } else { "row-major".to_owned() };
    if m.rows_reversed {
        layout.push_str(", reversed rows");
    }
    if m.cell_stride != 0 || m.row_stride != 0 {
        layout.push_str(&format!(" · cell gap {} · row gap {}", m.cell_stride, m.row_stride));
    }
    let scale = m.formula_text();
    format!(
        "{} · {} · {} · {}×{} · {} {} · {} · {} {}\nX {}\nY {}\n{}",
        evidence.map_or("Saved", |e| e.detector.as_str()),
        confidence,
        m.name,
        m.columns,
        m.rows,
        m.storage.label(),
        if m.signed { "signed" } else { "unsigned" },
        layout,
        scale,
        m.unit,
        axis_summary(&m.x_axis),
        axis_summary(&m.y_axis),
        m.description
    )
}

pub(super) enum Decision {
    Wait,
    Cancel,
    Add,
    Retry,
}

#[derive(Default)]
pub(super) struct Review {
    packs: Vec<PackReview>,
    active: usize,
    pub(super) prepared: bool,
    table_save: Option<Result<(), String>>,
}

#[derive(Default)]
struct PackReview {
    source: String,
    group: Option<MapGroup>,
    proposals: Vec<MapDef>,
    hidden: usize,
    search: String,
    previous: Option<usize>,
}

impl PackReview {
    fn title(&self) -> &'static str {
        self.group.map_or("Detector results", MapGroup::title)
    }

    fn collect(changes: &[PackChange], project: &Project) -> Vec<Self> {
        let element = &project.active_element().element_id;
        let mut packs = Vec::new();
        for change in changes {
            let Some(pack) = &change.after else { continue };
            let mut proposals = pack.maps.iter().filter(|m| &m.element_id == element).cloned().collect::<Vec<_>>();
            proposals.sort_by_key(|m| m.address);
            let provider = pack.owner.as_deref().and_then(|key| key.split_once(':')).map(|(id, _)| id);
            let name = pack.display_name();
            let source = provider.map_or_else(|| name.to_string(), |id| format!("{name} · {id}"));
            let previous = change.before.as_ref().map(|p| p.maps.iter().filter(|m| &m.element_id == element).count());
            let hidden = pack.dismissed.iter().filter(|d| &d.map.element_id == element).count();
            packs.push(Self { source, group: MapGroup::group_of(pack), proposals, hidden, previous, search: String::new() });
        }
        packs.sort_by_key(|pack| (pack.group.is_none(), pack.group));
        packs
    }

    fn show(&mut self, ui: &mut egui::Ui, height: f32, combined: bool) {
        if self.proposals.is_empty() {
            ui.weak("No visible maps for this memory.");
        } else {
            let table_height = (height * if combined { 0.32 } else { 0.42 }).clamp(94., 430.);
            map_table::preview(ui, &self.proposals, &mut self.search, table_height);
        }
    }
}

impl Review {
    pub(super) fn close_note(&self) -> &'static str {
        match &self.table_save {
            Some(Ok(())) => "DTC table saved with the project.",
            Some(Err(_)) => "DTC table could not be saved.",
            None if self.packs.is_empty() => "Identification review closed.",
            None => "Review cancelled. No maps added.",
        }
    }

    pub(super) fn retry(&mut self) {
        self.prepared = false;
        self.active = 0;
        self.table_save = None;
    }

    pub(super) fn prepare(
        &mut self,
        changes: &[PackChange],
        project: &mut Project,
        image: &[u8],
        identity: Option<&(String, le_services::identify::Outcome)>,
    ) {
        if self.prepared {
            return;
        }
        self.prepared = true;
        // A completed diagnostic report is project metadata, even when there
        // are no map proposals. A failed or unsupported set leaves it alone.
        if let Some((provider, answer)) = identity
            && let Some(raw) = crate::services::ident::reply(answer)
            && raw["tables"]["state"] == "ready"
            && (raw["mapSetStates"]["tables"].is_null() || raw["mapSetStates"]["tables"] == "ready")
        {
            self.table_save = Some(project.save_diagnostic_table_from(image, &raw["tables"], Some(provider)).map_err(|e| e.to_string()));
        }
        self.packs = PackReview::collect(changes, project);
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, report: &[String], identity: Option<&le_services::identify::Outcome>) -> Decision {
        let mut decision = Decision::Wait;
        let modal = dialog::modal(ctx, egui::Id::unique(("review-map-scan", ctx.viewport_id()))).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 72.).clamp(260., 900.));
            dialog::heading(ui, if identity.is_some() { "ECU identification and map review" } else { "Map packs" });
            let retry = identity.is_some_and(|answer| identification::show(ui, answer, size.y));
            match &self.table_save {
                Some(Ok(())) => {
                    ui.weak("DTC table saved with the project. Reopen it with Saved DTC table.");
                }
                Some(Err(reason)) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Could not save the DTC table. {reason}"));
                }
                None => {}
            }
            if !self.packs.is_empty() {
                ui.label("Use Map properties to save edits to your own map set. Hidden maps stay hidden after a rescan.");
            }
            if !report.is_empty() {
                ui.collapsing(format!("Scan report ({} messages)", report.len()), |ui| {
                    egui::ScrollArea::vertical().id_salt("scan-report").max_height(96.).show(ui, |ui| {
                        for line in report {
                            ui.label(line);
                        }
                    });
                });
            }
            let has_tables = identity.is_some_and(identification::has_tables);
            if self.packs.len() > 1 || has_tables {
                ui.horizontal_wrapped(|ui| {
                    for (i, pack) in self.packs.iter().enumerate() {
                        if i > 0 && self.packs[i - 1].group == pack.group {
                            continue;
                        }
                        let active = self.packs.get(self.active).is_some_and(|p| p.group == pack.group);
                        if ui.selectable_label(active, pack.title()).clicked() && !active {
                            self.active = i;
                        }
                    }
                    if has_tables {
                        ui.selectable_value(&mut self.active, self.packs.len(), "DTC table");
                    }
                });
            }
            if self.active < self.packs.len() {
                ui.horizontal_wrapped(|ui| {
                    let current = &self.packs[self.active];
                    let group = current.group;
                    let sources = self.packs.iter().enumerate().filter(|(_, pack)| pack.group == group);
                    let source_count = sources.clone().count();
                    if source_count > 1 {
                        ui.label(format!("{source_count} sources"));
                        egui::ComboBox::from_id_salt("review-source").selected_text(&current.source).show_ui(ui, |ui| {
                            for (index, pack) in sources {
                                let label = format!("{} · {} maps", pack.source, pack.proposals.len());
                                ui.selectable_value(&mut self.active, index, label);
                            }
                        });
                    } else {
                        ui.weak(&current.source);
                    }
                    if let Some(old) = current.previous {
                        ui.weak(format!("{old} → {} maps", current.proposals.len()));
                    }
                    if current.hidden > 0 {
                        ui.weak(format!("{} hidden", current.hidden));
                    }
                });
                let pack = &mut self.packs[self.active];
                ui.push_id(("map-pack", self.active), |ui| pack.show(ui, size.y, identity.is_some()));
            } else if let Some(answer) = identity {
                identification::table_rows(ui, answer, size.y);
            }
            let count = self.packs.iter().map(|pack| pack.proposals.len()).sum::<usize>();
            dialog::actions(ui, |ui| {
                let close = if self.packs.is_empty() { "Close" } else { "Cancel" };
                if dialog::secondary(ui, close, true).clicked() {
                    decision = Decision::Cancel;
                }
                if retry
                    && dialog::secondary(ui, "Retry identification…", true)
                        .on_hover_text("Repeat ECU identification and keep results from other providers.")
                        .clicked()
                {
                    decision = Decision::Retry;
                }
                if !self.packs.is_empty() {
                    if dialog::primary(ui, "Sync map packs", true).clicked() {
                        decision = Decision::Add;
                    }
                    let noun = if count == 1 { "map" } else { "maps" };
                    ui.weak(format!("{count} {noun}"));
                }
            });
        });
        if modal.should_close() { Decision::Cancel } else { decision }
    }
}

#[cfg(test)]
mod tests;
