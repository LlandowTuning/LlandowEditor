//! The linked analyser sends observations only. Resolve the exact published
//! table here, derive candidates locally, and preview the representable values.
use super::*;
mod evidence;
use crate::{
    app::document::DocumentStamp,
    compare::protection::{Location, hit},
    grid::HexGrid,
};
use le_core::edit::Proposal;
use le_telemetry::Worksheet;
use std::ops::Range;

const STALE: &str = "The linked map, working image or definitions changed. Send a new worksheet from the analyser.";

pub(super) struct Review {
    sheet: Worksheet,
    model: Option<Model>,
    error: Option<String>,
}

struct Model {
    snapshot: MapSnapshot,
    source_pack: bool,
    map: MapDef,
    stamp: DocumentStamp,
    generation: u64,
    rows: Vec<Row>,
    rule: Rule,
    preview: Option<Proposal>,
    protected: std::collections::BTreeSet<usize>,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
struct Rule {
    samples: usize,
    gain: f64,
    limit_sd: bool,
    max_sd: f64,
    weight: bool,
    full_count: usize,
    full_seconds: f64,
    limit: f64,
}

struct Row {
    selected: bool,
    value: Result<(f64, f64), &'static str>, // requested, representable
}

impl Model {
    fn new(sheet: &Worksheet, p: &Project, pack: &Pack, map: &MapDef, g: &HexGrid) -> Result<Self, String> {
        if map.element_id != p.active_element().element_id {
            return Err(STALE.into());
        }
        map.validate(g.image.len())?;
        let data = snapshot(p, pack, map, &g.image)?;
        if sheet.key != data.key || sheet.revision != data.revision || sheet.evidence.len() != data.values.len() {
            return Err(STALE.into());
        }
        if data.unit.trim().is_empty()
            || sheet.evidence.iter().flatten().any(|(n, mean, sd)| *n == 0 || !mean.is_finite() || !sd.is_finite() || *sd < 0.)
        {
            return Err("Invalid worksheet or missing table units.".into());
        }
        evidence::validate(sheet)?;
        if map.value_table.is_some() || !map.value_texts.is_empty() {
            return Err("Named states cannot be adjusted from a measured error.".into());
        }
        let mut model = Self {
            snapshot: data,
            source_pack: pack.is_source(),
            map: pack.with_table(map),
            stamp: DocumentStamp::capture(g, Some(p)),
            generation: p.pack_generation(),
            rows: vec![],
            rule: Rule { samples: 3, gain: 100., limit_sd: false, max_sd: 1., weight: false, full_count: 12, full_seconds: 1., limit: 0. },
            protected: Default::default(),
            preview: None,
        };
        model.refresh(sheet);
        Ok(model)
    }

    fn refresh(&mut self, sheet: &Worksheet) {
        self.preview = None;
        self.rows = sheet
            .evidence
            .iter()
            .zip(&self.snapshot.values)
            .enumerate()
            .map(|(i, (&entry, &now))| {
                let value = entry.ok_or("No paired samples").and_then(|(n, mean, sd)| {
                    if n < self.rule.samples {
                        return Err("Too few samples");
                    }
                    if self.rule.limit_sd && sd > self.rule.max_sd {
                        return Err("High spread");
                    }
                    if self.protected.contains(&i) {
                        return Err("Protected");
                    }
                    let movement = self.rule.movement(sheet, i, n, mean, sd)?;
                    let request = now + movement;
                    if !request.is_finite() || !self.map.bounds.contains(request) {
                        return Err("Outside bounds");
                    }
                    if request == now {
                        return Err("Unchanged");
                    }
                    let (raw, clip) = self.map.try_raw_for(request).map_err(|_| "Cannot encode")?;
                    let shown = self.map.value_of(raw);
                    if clip || !shown.is_finite() || !self.map.bounds.contains(shown) {
                        return Err("Outside storage or bounds");
                    }
                    if self.rule.limit > 0. && (shown - now).abs() > self.rule.limit {
                        return Err("Rounding exceeds limit");
                    }
                    if shown == now {
                        return Err("Rounds to current");
                    }
                    Ok((request, shown))
                });
                Row { selected: false, value }
            })
            .collect();
    }

    fn current(&self, p: &Project, g: &HexGrid) -> bool {
        self.generation == p.pack_generation() && self.stamp.matches(g, Some(p))
    }

    fn proposal(&self, p: &Project, g: &HexGrid, protected: &[Range<usize>]) -> Result<Proposal, String> {
        if !self.current(p, g) {
            return Err(STALE.into());
        }
        if !p.is_writable() {
            return Err("The project is read-only.".into());
        }
        if self.source_pack {
            return Err("Source map · Read-only".into());
        }
        self.map.check_writable()?;
        if g.coverage_review.is_some() {
            return Err("Finish the pending checksum review first.".into());
        }
        let mut changes = vec![];
        let cols = self.snapshot.x.values.len();
        for (i, row) in self.rows.iter().enumerate().filter(|(_, r)| r.selected) {
            let (requested, _) = row.value?;
            let at = self.map.cell_offset(i / cols, i % cols);
            if hit(protected, at..at + self.map.width()) {
                return Err(format!("Row {}, column {} overlaps checksum storage. Deselect it to continue.", i / cols + 1, i % cols + 1));
            }
            changes.push((at, requested));
        }
        let proposal = self.map.propose_values(&g.image, &changes, format!("Measurement review · {}", self.map.name))?;
        if proposal.clamped > 0 || proposal.cells == 0 || proposal.cells != changes.len() {
            return Err("Select distinct representable changes without clipping.".into());
        }
        g.check_restrictions(&proposal)?;
        Ok(proposal)
    }

    fn table(&mut self, ui: &mut egui::Ui, sheet: &Worksheet) {
        let frozen = self.preview.is_some();
        let data = &self.snapshot;
        ui.heading(format!("{} · {} · version {}", data.name, data.unit, data.version));
        ui.label(&sheet.source);
        ui.collapsing("Recording and filter details", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Recording SHA-256");
                ui.monospace(&sheet.review.recording);
                if ui.button("Copy ID").clicked() {
                    ui.ctx().copy_text(sheet.review.recording.clone());
                }
            });
            egui::ScrollArea::both().id_salt("worksheet details").max_height(120.).show(ui, |ui| {
                for (label, text) in [("Channel bindings and filters", &sheet.review.settings), ("Run setup", &sheet.review.setup)] {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
                        ui.strong(label);
                        ui.monospace(format!("{value:#}"));
                    }
                }
            });
        });
        ui.label(if sheet.review.weighted { "Interpolation-weighted evidence" } else { "Nearest-cell evidence" });
        if sheet.review.logged_target {
            ui.weak("The target is a separate channel. Residuals assume the encoded change offsets the measured error. Verify the response on a new run.");
        }
        ui.weak("Select cells to preview signed mean error after the encoded changes. Shared evidence alone cannot identify independent cell errors.");
        let old = self.rule;
        ui.add_enabled_ui(!frozen, |ui| {
            ui.horizontal_wrapped(|ui| {
                let min = ui.label("Minimum samples");
                ui.add(egui::DragValue::new(&mut self.rule.samples).range(1..=1_000_000)).labelled_by(min.id);
                let gain = ui.label("Signed percentage");
                ui.add(egui::DragValue::new(&mut self.rule.gain).range(-100.0..=100.0).suffix("%")).labelled_by(gain.id);
                let sd = ui.checkbox(&mut self.rule.limit_sd, "Maximum spread");
                ui.add_enabled(self.rule.limit_sd, egui::DragValue::new(&mut self.rule.max_sd).speed(0.01).range(0.0..=1e12))
                    .labelled_by(sd.id);
            });
        });
        ui.add_enabled_ui(!frozen, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.rule.weight, "Scale by evidence").on_hover_text(
                    "Use the smaller of sample and dwell fractions, then reduce the gain for spread relative to the mean error.",
                );
                if self.rule.weight {
                    let l = ui.label("Full gain at");
                    ui.add(egui::DragValue::new(&mut self.rule.full_count).range(1..=1_000_000).suffix(" readings")).labelled_by(l.id);
                    ui.add(egui::DragValue::new(&mut self.rule.full_seconds).range(0.001..=1e6).speed(0.01).suffix(" s")).labelled_by(l.id);
                }
                let l = ui.label("Max movement");
                ui.add(egui::DragValue::new(&mut self.rule.limit).range(0.0..=1e12).speed(0.01))
                    .labelled_by(l.id)
                    .on_hover_text("In displayed units, including rounding. Zero disables the cap.");
            });
        });
        if old != self.rule {
            self.refresh(sheet);
        }
        let eligible = self.rows.iter().filter(|row| row.value.is_ok()).count();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!frozen, egui::Button::new("Select eligible")).clicked() {
                for r in &mut self.rows {
                    r.selected = r.value.is_ok();
                }
            }
            if ui.add_enabled(!frozen, egui::Button::new("Clear selection")).clicked() {
                for r in &mut self.rows {
                    r.selected = false;
                }
            }
            ui.label(format!("{eligible} eligible · {} excluded", self.rows.len() - eligible));
        });
        let mut changed_locks = false;
        let replay = self.residuals(sheet);
        let data = &self.snapshot;
        let cols = data.x.values.len();
        egui::ScrollArea::both().max_height(340.).show_rows(ui, 24., self.rows.len(), |ui, range| {
            egui::Grid::new("measurement rows").striped(true).min_row_height(24.).show(ui, |ui| {
                ui.strong("Use");
                ui.strong("Lock");
                ui.strong(format!("X {}", data.x.unit));
                ui.strong(format!("Y {}", data.y.unit));
                for title in
                    ["Current", "Count / raw", "Paired s · share", "Mean error", "Spread", "Proposed", "Stored / exclusion", "Residual"]
                {
                    ui.strong(title);
                }
                ui.end_row();
                for i in range {
                    let row = &mut self.rows[i];
                    ui.push_id(i, |ui| {
                        ui.add_enabled(
                            !frozen && row.value.is_ok(),
                            egui::Checkbox::new(&mut row.selected, format!("{}, {}", i / cols + 1, i % cols + 1)),
                        )
                    });
                    let mut protected = self.protected.contains(&i);
                    if ui
                        .push_id(("exclude", i), |ui| {
                            ui.add_enabled(!frozen, egui::Checkbox::without_text(&mut protected))
                                .on_hover_text("Exclude this cell for the rest of this review, including Select eligible.")
                        })
                        .inner
                        .changed()
                    {
                        if protected {
                            self.protected.insert(i);
                        } else {
                            self.protected.remove(&i);
                        }
                        changed_locks = true;
                    }
                    for v in [data.x.values[i % cols], data.y.values[i / cols], data.values[i]] {
                        ui.monospace(v.to_string());
                    }
                    if let Some((n, mean, sd)) = sheet.evidence[i] {
                        if let Some(s) = sheet.support.get(i).and_then(Option::as_ref) {
                            ui.monospace(format!("{n} / {}", s.raw));
                            let share = s.weights.iter().find(|v| v.0 == i).map_or(0., |v| v.1);
                            let msg = s
                                .weights
                                .iter()
                                .map(|(j, w)| format!("R{} C{} · {:.2}%", j / cols + 1, j % cols + 1, 100. * w))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let tint = if share <= 0.5 { ui.visuals().warn_fg_color } else { ui.visuals().text_color() };
                            let caution = if share <= 0.5 { "Shared evidence. No majority contribution from this cell.\n" } else { "" };
                            ui.colored_label(tint, format!("{:.3} · {:.0}%", s.seconds, 100. * share))
                                .on_hover_text(format!("{caution}{msg}"));
                        } else {
                            ui.monospace(n.to_string());
                            ui.weak("—");
                        }
                        ui.monospace(format!("{mean:+.4}"));
                        ui.monospace(format!("{sd:.4}"));
                    } else {
                        for _ in 0..4 {
                            ui.weak("—");
                        }
                    }
                    match row.value {
                        Ok((proposed, stored)) => {
                            ui.monospace(format!("{proposed:.4}"));
                            ui.monospace(stored.to_string());
                        }
                        Err(why) => {
                            ui.weak("—");
                            ui.weak(why);
                        }
                    }
                    if let Some(v) = replay[i] {
                        ui.monospace(format!("{v:+.4}"));
                    } else {
                        ui.weak("—");
                    }
                    ui.end_row();
                }
            });
        });
        if changed_locks {
            self.refresh(sheet);
        }
    }
}

impl Review {
    pub(super) fn new(sheet: Worksheet) -> Self {
        Self { sheet, model: None, error: None }
    }

    fn resolve(&mut self, windows: &mut [MapWindow], p: &Project, g: &HexGrid) -> Result<(), String> {
        let win = windows
            .iter_mut()
            .find(|w| w.analysis.linked() && w.analysis.key == self.sheet.key && w.analysis.revision == self.sheet.revision)
            .ok_or(STALE)?;
        if let Some(model) = &self.model {
            if !model.current(p, g) || win.analysis.stamp.is_none() {
                return Err(STALE.into());
            }
        } else {
            let pack = p.pack(&win.pack_id).ok_or(STALE)?;
            let map = pack.map(&win.map_id).ok_or(STALE)?;
            let display = crate::maps_ui::units::view(win, map, p.pack_generation());
            self.model = Some(Model::new(&self.sheet, p, pack, display.as_deref().unwrap_or(map), g)?);
            win.analysis.evidence = self
                .sheet
                .evidence
                .iter()
                .zip(&self.sheet.support)
                .map(|(row, support)| row.map(|(n, mean, _)| (n, mean, support.as_ref().map(|s| s.measured))))
                .collect();
        }
        Ok(())
    }
}

impl MapsUi {
    pub(in crate::maps_ui) fn measurement_review(&mut self, ctx: &egui::Context, p: &Project, g: &mut HexGrid) {
        let Some(review) = self.analyser.review.as_mut() else { return };
        let mut open = true;
        let mut close = false;
        egui::Window::new("Measurement adjustment worksheet").open(&mut open).default_width(830.).show(ctx, |ui| {
            if let Err(reason) = review.resolve(&mut self.windows, p, g) {
                ui.colored_label(ui.visuals().warn_fg_color, reason);
                if ui.button("Dismiss").clicked() {
                    close = true;
                }
                return;
            }
            let Some(model) = &mut review.model else { return };
            model.table(ui, &review.sheet);
            if model.source_pack {
                if ui.button("Close").clicked() {
                    close = true;
                }
                return;
            }
            let count = model.rows.iter().filter(|r| r.selected).count();
            let locked = if p.is_writable() { model.map.locked() } else { Some("The project is read-only.".into()) };
            if let Some(reason) = &locked {
                ui.label(reason);
            }
            if let Some(reason) = &review.error {
                ui.colored_label(ui.visuals().warn_fg_color, reason);
            }
            if let Some(plan) = &model.preview {
                ui.strong(format!("{} · One undo step", plan.summary()));
                ui.weak(
                    "Acceptance saves the reviewed proposal in measurement-reviews. Any pending checksum review still controls the edit.",
                );
            } else {
                ui.weak("Read-only worksheet. No changes until you accept the reviewed edit.");
            }
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    close = true;
                }
                if model.preview.is_some() && dialog::secondary(ui, "Back", true).clicked() {
                    model.preview = None;
                }
                let label = if model.preview.is_some() { "Accept reviewed edit".to_owned() } else { format!("Review {count} changes") };
                if dialog::primary(ui, &label, count > 0 && locked.is_none()).clicked() {
                    review.error = None;
                    let verified = Location::new(p, g.element_index)
                        .read(&self.checksum_registry)
                        .and_then(|protected| model.proposal(p, g, &protected));
                    match verified {
                        Err(reason) => {
                            model.preview = None;
                            review.error = Some(reason);
                        }
                        Ok(mut proposal) if model.preview.as_ref() == Some(&proposal) => {
                            let proof = match model.record(&review.sheet, p, &proposal) {
                                Ok(id) => id,
                                Err(reason) => {
                                    review.error = Some(format!("Cannot save review evidence · {reason}"));
                                    return;
                                }
                            };
                            proposal.label.push_str(&format!(" · {proof}"));
                            g.changes.seal();
                            g.commit(proposal);
                            g.changes.seal();
                            close = true;
                        }
                        Ok(proposal) => model.preview = Some(proposal),
                    }
                }
            });
        });
        if !open || close {
            self.analyser.review = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn sheet(p: &Project, pack: &Pack, g: &HexGrid) -> Worksheet {
        let snapshot = snapshot(p, pack, &pack.maps[0], &g.image).unwrap();
        let evidence = vec![Some((4, 2., 1.)), Some((1, 7., 0.)), None, Some((5, 4., 1.5)), Some((6, 1e9, 1.)), Some((9, 0., 1.))];
        let support = evidence
            .iter()
            .enumerate()
            .map(|(i, v)| v.map(|(n, _, _)| le_telemetry::CellSupport { raw: n, seconds: 1., measured: 2., weights: vec![(i, 1.)] }))
            .collect();
        Worksheet {
            key: snapshot.key,
            revision: snapshot.revision,
            source: "Bench run".into(),
            evidence,
            support,
            review: le_telemetry::ReviewSource { recording: "1".repeat(64), settings: "{}".into(), ..Default::default() },
        }
    }

    #[test]
    fn worksheet_refuses_stale_definitions_locks_bad_evidence_and_checksum_storage() {
        let dir = crate::services::extensions::tests::TempDir::new("worksheet-guards");
        let (mut p, mut pack, image) = super::super::tests::fixture(&dir.0);
        let g = HexGrid::new(image);
        let evidence = sheet(&p, &pack, &g);
        let map = &pack.maps[0];
        let mut model = Model::new(&evidence, &p, &pack, map, &g).unwrap();
        assert_eq!(model.rows.iter().filter(|r| r.value.is_ok()).count(), 2);
        assert!(model.rows.iter().all(|row| !row.selected));
        model.rows[0].selected = true;
        assert!(model.proposal(&p, &g, &[3..4]).unwrap_err().contains("checksum"));
        model.rule.limit_sd = true;
        model.rule.max_sd = 1.;
        model.refresh(&evidence);
        assert_eq!(model.rows.iter().filter(|r| r.value.is_ok()).count(), 1);
        let mut legacy = evidence.clone();
        legacy.support.clear();
        assert!(Model::new(&legacy, &p, &pack, map, &g).is_err());
        let mut bad = evidence.clone();
        bad.evidence[0] = Some((4, f64::NAN, 1.));
        assert!(Model::new(&bad, &p, &pack, map, &g).is_err());
        let mut source = pack.clone();
        source.owner = Some("detector:maps".into());
        let mut source_model = Model::new(&sheet(&p, &source, &g), &p, &source, &source.maps[0], &g).unwrap();
        source_model.rows[0].selected = true;
        assert!(source_model.proposal(&p, &g, &[]).unwrap_err().contains("Source map"));
        pack.maps[0].read_only = true;
        assert!(Model::new(&evidence, &p, &pack, &pack.maps[0], &g).is_err());
        let mut locked = Model::new(&sheet(&p, &pack, &g), &p, &pack, &pack.maps[0], &g).unwrap();
        locked.rows[0].selected = true;
        assert!(locked.proposal(&p, &g, &[]).is_err());
        p.save_pack(pack).unwrap();
        assert!(!model.current(&p, &g));
        assert!(!g.changes.can_undo());
    }

    #[test]
    fn worksheet_is_read_only_until_accepted_and_one_undo_restores_reversed_rows() {
        let dir = crate::services::extensions::tests::TempDir::new("worksheet-accept");
        let (p, pack, image) = super::super::tests::fixture(&dir.0);
        let grid = HexGrid::new(image);
        let before = grid.image.data().to_vec();
        let map = &pack.maps[0];
        let mut maps = MapsUi::new();
        maps.open_window(&pack.pack_id, &map.map_id);
        maps.windows[0].analysis.refresh(&p, &pack, map, &grid.image, p.pack_generation()).unwrap();
        let mut legacy = sheet(&p, &pack, &grid);
        legacy.support.clear();
        maps.receive(FromAnalyser::Worksheet(legacy));
        assert!(maps.analyser.review.take().unwrap().resolve(&mut maps.windows, &p, &grid).is_err());
        assert_eq!(maps.windows[0].analysis.cell_evidence(0), None);
        maps.receive(FromAnalyser::Worksheet(sheet(&p, &pack, &grid)));
        assert_eq!(maps.windows[0].analysis.cell_evidence(0), None);
        let mut h = Harness::builder()
            .with_size([1200., 800.])
            .with_context_setup(crate::theme::apply)
            .build_ui_state(|ui, (maps, p, g): &mut (MapsUi, Project, HexGrid)| maps.measurement_review(ui.ctx(), p, g), (maps, p, grid));
        h.run();
        assert_eq!(h.state().0.windows[0].analysis.cell_evidence(0), Some((4, 2., Some(2.))));
        assert_eq!(h.state().0.windows[0].analysis.cell_evidence(2), None);
        h.get_by_label("Select eligible").click();
        h.run();
        h.get_by_label("Review 2 changes").click();
        h.run();
        assert_eq!(h.state().2.image.data(), before);
        assert!(!h.state().2.changes.can_undo());
        h.get_by_label("Accept reviewed edit").click();
        h.run();
        let g = &mut h.state_mut().2;
        assert_eq!(g.image.data()[3], 4);
        assert_eq!(g.image.data()[0], 2);
        g.undo();
        assert_eq!(g.image.data(), before);
        assert!(!g.changes.can_undo());
    }
}
