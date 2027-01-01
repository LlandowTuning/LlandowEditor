//! A viewport owns a private pipe to its analyser. Only the visible maps'
//! decoded values and inputs leave the editor. No write or cursor API is exposed.

mod review;
use super::{MapWindow, MapsUi};
use crate::project::logs::LinkedRecording;
use crate::selection_look::mark_on;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, StrokeKind};
use le_core::{
    Image,
    maps::{AxisDir, AxisSource, MapDef, Pack},
    project::Project,
};
use le_telemetry::{Axis, ChannelHint, EditorLink, FromAnalyser, MapSnapshot, Overlay, Point, ToAnalyser, Transport};
use le_ui::dialog;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Session {
    link: Option<EditorLink>,
    recording: Option<LinkedRecording>,
    // The child clears old overlays only after the new recording loads.
    opening: Option<LinkedRecording>,
    review: Option<review::Review>,
    published: HashSet<String>,
    focused: Option<String>,
    position: Option<Position>,
    appearance: Option<(crate::theme::ThemeKind, f32)>,
    status: String,
    problem: Option<String>,
}

/// The analyser owns the clock, including pause, seeks and live following.
struct Position {
    seconds: f64,
    duration: f64,
    playing: bool,
    live: bool,
    following: bool,
    name: String,
}

impl Position {
    fn buttons(&self, ui: &mut egui::Ui) -> Option<Transport> {
        let mut command = None;
        let toggle = if self.playing || self.following { "Pause" } else { "Play" };
        if ui.small_button(toggle).clicked() {
            command = Some(Transport::Toggle);
        }
        if ui.small_button("Prev mark").on_hover_text("Jump to the previous log marker").clicked() {
            command = Some(Transport::Previous);
        }
        if ui.small_button("Next mark").on_hover_text("Jump to the next log marker").clicked() {
            command = Some(Transport::Next);
        }
        if self.live {
            if self.following {
                ui.strong("Live");
            } else if ui.small_button("Go live").on_hover_text("Follow the newest received sample").clicked() {
                command = Some(Transport::Live);
            }
        }
        command
    }

    fn controls(&self, ui: &mut egui::Ui) -> Option<Transport> {
        let time = format!("{:.3} / {:.2} s", self.seconds, self.duration);
        if ui.available_width() < 500.0 {
            let mut command = None;
            ui.menu_button("Playback", |ui| {
                ui.set_max_width(280.0);
                ui.add(egui::Label::new(&self.name).truncate()).on_hover_text(&self.name);
                ui.monospace(&time);
                ui.separator();
                command = self.buttons(ui);
                if command.is_some() {
                    ui.close();
                }
            })
            .response
            .on_hover_text(format!("{}\n{time}", self.name));
            return command;
        }
        let command = self.buttons(ui);
        ui.monospace(time);
        ui.add(egui::Label::new(&self.name).truncate()).on_hover_text(&self.name);
        command
    }
}

impl Session {
    pub(super) fn close_maps(&mut self) {
        if let Some(link) = self.link.as_ref() {
            for key in self.published.drain() {
                if link.send(ToAnalyser::CloseMap(key)).is_err() {
                    // Dropping both pipes also clears all child-side snapshots.
                    self.link = None;
                    break;
                }
            }
        }
        self.focused = None;
        self.review = None;
        self.status.clear();
    }

    fn send(&self, msg: ToAnalyser) -> Result<(), String> {
        self.link.as_ref().ok_or("No analyser connection")?.send(msg)
    }
}

/// Cached until the working image, definitions or base version changes.
#[derive(Default)]
pub(super) struct MapAnalysis {
    stamp: Option<(u64, u64, String)>,
    key: String,
    revision: String,
    problem: Option<&'static str>,
    overlay: Option<Trace>,
    evidence: Vec<Option<(usize, f64, Option<f64>)>>,
    hidden: bool,
    pub(super) follow: bool,
    pub(super) visit: bool,
    pub(super) open: bool,
}

fn snapshot(project: &Project, pack: &Pack, map: &MapDef, image: &Image) -> Result<MapSnapshot, &'static str> {
    let axis = |dir, symbol: &Option<String>, index: &str| {
        if map.axis_len(dir) == 1 {
            return Axis { values: vec![0.0], ..Axis::default() };
        }
        let a = map.axis(dir);
        let values = map.axis_values(dir, image);
        if matches!(a.source, AxisSource::Index) {
            // An index has no physical units, even if an axis caption names a measurement.
            return Axis { name: index.into(), values, unit: String::new() };
        }
        let input = symbol.as_deref().and_then(|id| pack.symbol(id));
        let name = if a.name.trim().is_empty() { input.map_or("", |s| s.name.as_str()) } else { &a.name };
        let unit = if a.unit.trim().is_empty() { input.map_or("", |s| s.unit.as_str()) } else { &a.unit };
        Axis { name: name.into(), unit: unit.into(), values }
    };
    let x = axis(AxisDir::X, &map.inputs.x, "Column index");
    let y = axis(AxisDir::Y, &map.inputs.y, "Row index");
    if !x.valid() || !y.valid() {
        return Err("The map needs finite, strictly rising or falling breakpoints.");
    }
    let mut values = Vec::with_capacity(map.cells());
    for row in 0..map.rows as usize {
        for col in 0..map.columns as usize {
            values.push(map.value_at(image, row, col).ok_or("Some map values cannot be decoded.")?);
        }
    }
    let project_id = &project.manifest().project_id;
    let version = &project.versions().working_base_version_id;
    let map_key = |version: &str| format!("{project_id}/{version}/{}/{}", pack.pack_id, map.map_id);
    let mut data = MapSnapshot {
        key: map_key(version),
        parent_key: project.version(version).and_then(|v| v.parent_id.as_deref()).map(map_key),
        quantity_ids: [map.inputs.x.clone(), map.inputs.y.clone(), map.inputs.output.clone()],
        hints: [&map.x_axis.source_metadata, &map.y_axis.source_metadata, &map.source_metadata].map(|info| {
            info.as_deref().map(|m| ChannelHint { source: m.source.clone(), channel_id: m.channel_id.clone(), symbol: m.symbol.clone() })
        }),
        project: project_id.clone(),
        version: version.clone(),
        name: map.name.clone(),
        revision: String::new(),
        x,
        y,
        values,
        unit: map.unit.clone(),
    };
    // Skip retransmission on unrelated byte changes. The hash includes axis
    // metadata and all shown values, including mirrors, formulas and strides.
    let mut hash = Sha256::new();
    // Also bind evidence to the definition. Equal decoded values can still
    // refer to a different byte layout, formula, lock or validation rule.
    hash.update(project.pack_generation().to_le_bytes());
    serde_json::to_writer(&mut hash, map).map_err(|_| "Could not encode map definition.")?;
    serde_json::to_writer(&mut hash, &data).map_err(|_| "Could not encode map values.")?;
    data.revision = format!("{:x}", hash.finalize());
    Ok(data)
}

impl MapAnalysis {
    pub(super) fn cell_evidence(&self, index: usize) -> Option<(usize, f64, Option<f64>)> {
        self.evidence.get(index).copied().flatten()
    }
    pub(super) fn display_units_changed(&mut self) {
        self.stamp = None;
        self.evidence.clear();
        self.overlay = None;
    }

    fn refresh(&mut self, project: &Project, pack: &Pack, map: &MapDef, image: &Image, generation: u64) -> Option<MapSnapshot> {
        let version = &project.versions().working_base_version_id;
        if self.stamp.as_ref().is_some_and(|(bytes, defs, v)| *bytes == image.revision() && *defs == generation && v == version) {
            return None;
        }
        self.stamp = Some((image.revision(), generation, version.clone()));
        match snapshot(project, pack, map, image) {
            Ok(data) if data.revision != self.revision => {
                self.overlay = None;
                self.evidence.clear();
                self.problem = None;
                self.key.clone_from(&data.key);
                self.revision.clone_from(&data.revision);
                return Some(data);
            }
            Ok(_) => {}
            Err(problem) => {
                self.key.clear();
                self.evidence.clear();
                self.revision.clear();
                self.overlay = None;
                self.problem = Some(problem);
            }
        }
        None
    }

    pub(super) fn linked(&self) -> bool {
        !self.key.is_empty()
    }

    #[cfg(test)]
    pub(super) fn overlay_for_test(&mut self, dwell: Vec<f64>, (row, col): (f64, f64)) {
        self.overlay = Some(Trace::new(Overlay { dwell, point: Some(Point { row, col, ..Default::default() }), ..Default::default() }));
    }

    pub(super) fn visible(&self) -> Option<&Trace> {
        self.overlay.as_ref().filter(|_| !self.hidden)
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui, cursor: (usize, usize), cols: usize) -> bool {
        if let Some(problem) = self.problem {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        if !self.linked() {
            return false;
        }
        let mut took = false;
        ui.horizontal(|ui| {
            let mut show = !self.hidden;
            took |= ui
                .checkbox(&mut show, "Log overlay")
                .on_hover_text("The outline marks the operating point. Bars and circles show relative time spent per cell.")
                .changed();
            self.hidden = !show;
            if ui.small_button("Find visits").on_hover_text("Jump to recorded visits to the selected cell").clicked() {
                self.visit = true;
                took = true;
            }
            took |= ui.checkbox(&mut self.follow, "Follow cell").on_hover_text("Find visits when the selected cell changes").changed();
            if let Some(t) = &self.overlay {
                if let Some(seconds) = t.sample.dwell.get(cursor.0 * cols + cursor.1) {
                    ui.monospace(format!("{seconds:.2} s")).on_hover_text("Time spent at the selected cell");
                }
                let status = &t.sample.status;
                ui.add(egui::Label::new(status).truncate()).on_hover_text(status);
            } else {
                ui.weak("Choose inputs in Analyser");
            }
        });
        took
    }
}

impl MapsUi {
    pub(crate) fn open_analyser(&mut self, log: Option<&Path>, sidecars: Option<Vec<PathBuf>>) {
        if !self.analyser.link.as_ref().is_some_and(EditorLink::connected) {
            self.disconnect_analyser();
            match EditorLink::launch(None) {
                Ok(link) => self.analyser.link = Some(link),
                Err(error) => {
                    self.analyser.problem = Some(error);
                    return;
                }
            }
        }
        self.analyser.focused = None;
        if let Some(path) = log {
            // Even an empty attachment list confines lookup to checked paths.
            let msg = if let Some(sidecars) = sidecars {
                ToAnalyser::OpenBundle { path: path.to_owned(), sidecars }
            } else {
                ToAnalyser::Open(path.to_owned())
            };
            match self.analyser.send(msg) {
                Ok(()) => self.analyser.opening = None,
                Err(e) => self.link_error(e),
            }
        }
    }

    pub(crate) fn open_project_log(&mut self, path: PathBuf, recording: LinkedRecording, label: String) {
        self.open_analyser(None, None);
        if self.analyser.link.is_some() {
            let sha256 = recording.sha256().to_owned();
            match self.analyser.send(ToAnalyser::OpenProjectLog { path, sha256, label }) {
                Ok(()) => self.analyser.opening = Some(recording),
                Err(e) => self.link_error(e),
            }
        }
    }

    /// Called on attachment changes, including updates from sibling editors.
    /// Never read the attachment file or hash the live image on every frame.
    pub(crate) fn refresh_project_log(&mut self, project: &Project) {
        if self.analyser.recording.iter().chain(&self.analyser.opening).any(|r| !r.registered(project)) {
            self.link_error(
                "The recording association changed or is unavailable. Check the tested binary and reopen the recording to resume overlays."
                    .into(),
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn test_link_recording(&mut self, project: &Project, attachment: &le_core::project::attachments::Attachment) {
        self.analyser.opening = Some(LinkedRecording::new(project, attachment.clone()));
        self.receive(FromAnalyser::Clear);
    }

    #[cfg(test)]
    pub(crate) fn test_has_recording(&self) -> bool {
        self.analyser.recording.is_some()
    }

    pub(crate) fn disconnect_analyser(&mut self) {
        self.analyser = Session::default();
        for win in &mut self.windows {
            win.analysis = MapAnalysis::default();
        }
    }

    fn link_error(&mut self, e: String) {
        self.disconnect_analyser();
        self.analyser.problem = Some(format!("Analyser link closed. {e}"));
    }

    fn receive(&mut self, msg: FromAnalyser) {
        match msg {
            FromAnalyser::Worksheet(sheet) => {
                if self.analyser.review.is_some() {
                    self.analyser.problem = Some("Finish the open measurement review, then send the new worksheet again.".into());
                } else {
                    if let Some(w) = self
                        .windows
                        .iter_mut()
                        .find(|w| w.analysis.linked() && w.analysis.key == sheet.key && w.analysis.revision == sheet.revision)
                    {
                        // Clear the previous worksheet immediately. Only publish replacement
                        // overlay values after the review has verified this map and evidence.
                        w.analysis.evidence.clear();
                    }
                    self.analyser.review = Some(review::Review::new(sheet));
                }
            }
            FromAnalyser::Overlay(data) => {
                if let Some(win) = self
                    .windows
                    .iter_mut()
                    .find(|w| w.analysis.linked() && w.analysis.key == data.key && w.analysis.revision == data.revision)
                {
                    win.analysis.overlay = Some(Trace::new(data));
                }
            }
            FromAnalyser::Status(text) => self.analyser.status = text,
            FromAnalyser::Position { seconds, duration, playing, live, following, name } => {
                self.analyser.position =
                    (live || !name.is_empty()).then_some(Position { seconds, duration, playing, live, following, name });
            }
            FromAnalyser::Clear => {
                self.analyser.recording = self.analyser.opening.take();
                self.analyser.review = None;
                for win in &mut self.windows {
                    win.analysis.overlay = None;
                    win.analysis.evidence.clear();
                }
                self.analyser.status.clear();
                self.analyser.position = None;
            }
        }
    }

    pub(crate) fn poll_analyser(&mut self, ctx: &egui::Context, theme: crate::theme::ThemeKind, font_size: f32) {
        if self.analyser.link.is_some() {
            if self.analyser.appearance != Some((theme, font_size))
                && self.analyser.send(ToAnalyser::Appearance { theme: theme.label().into(), font_size }).is_ok()
            {
                self.analyser.appearance = Some((theme, font_size));
            }
            for _ in 0..64 {
                let Some(msg) = self.analyser.link.as_ref().and_then(EditorLink::poll) else { break };
                self.receive(msg);
            }
            if !self.analyser.link.as_ref().is_some_and(EditorLink::connected) {
                self.disconnect_analyser();
            } else {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
        if let Some(error) = &self.analyser.problem {
            let mut open = true;
            let mut dismiss = false;
            dialog::window(ctx, "Llandow Analyser").open(&mut open).collapsible(false).resizable(false).default_width(440.).show(
                ctx,
                |ui| {
                    let height = (ctx.content_rect().height() - 156.).max(96.);
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().error_fg_color, error);
                    });
                    dismiss = dialog::actions(ui, |ui| dialog::secondary(ui, "Close", true).clicked()).inner;
                },
            );
            if !open || dismiss {
                self.analyser.problem = None;
            }
        }
    }

    pub(crate) fn analyser_bar(&mut self, ui: &mut egui::Ui) {
        if self.analyser.link.is_none() {
            return;
        }
        egui::Panel::top("analyser-link").resizable(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                let width = ui.available_width();
                ui.strong(if width < 600.0 { "Analyser" } else { "Llandow Analyser" });
                if ui.small_button("Disconnect").on_hover_text("Remove map overlays and end this window's link").clicked() {
                    self.disconnect_analyser();
                    return;
                }
                let n = self.analyser.published.len();
                if width > 940.0 || (self.analyser.position.is_none() && width > 400.0) {
                    ui.weak(match n {
                        0 => "Open a map to link its axes".to_string(),
                        1 => "1 linked map".into(),
                        _ => format!("{n} linked maps"),
                    });
                }
                if let Some(position) = &self.analyser.position {
                    ui.separator();
                    if let Some(action) = position.controls(ui)
                        && let Err(e) = self.analyser.send(ToAnalyser::Transport(action))
                    {
                        self.link_error(e);
                    }
                }
                if !self.analyser.status.is_empty() {
                    ui.add(egui::Label::new(&self.analyser.status).truncate()).on_hover_text(&self.analyser.status);
                }
            });
        });
    }

    /// Send snapshots only on change. Invalidate earlier replies before the
    /// affected map is drawn, even if its definition changed in this frame.
    pub(super) fn sync_analyser(&mut self, project: &Project, image: &Image) {
        if self.analyser.link.is_none() {
            return;
        }
        if self.analyser.recording.iter().chain(&self.analyser.opening).any(|r| !r.matches_document(project)) {
            self.link_error("The editor changed version or memory. Check the tested binary and reopen the recording.".into());
            return;
        }
        for win in &mut self.windows {
            let Some(pack) = project.pack(&win.pack_id) else { continue };
            let Some(map) = pack.map(&win.map_id) else { continue };
            if map.cells() == 1 || map.element_id != project.active_element().element_id {
                win.analysis = MapAnalysis::default();
                continue;
            }
            let generation = project.pack_generation();
            let display = super::units::view(win, map, generation);
            if let Some(data) = win.analysis.refresh(project, pack, display.as_deref().unwrap_or(map), image, generation) {
                if let Err(e) = self.analyser.send(ToAnalyser::Map(data)) {
                    self.link_error(e);
                    return;
                }
                self.analyser.published.insert(win.analysis.key.clone());
            }
        }
    }

    pub(super) fn analyser_actions(&mut self, ctx: &egui::Context) {
        if self.windows.iter().any(|w| w.analysis.open) {
            for win in &mut self.windows {
                win.analysis.open = false;
            }
            self.open_analyser(None, None);
            ctx.request_repaint();
        }
        if self.analyser.link.is_some()
            && let Err(e) = self.analyser.actions(&mut self.windows, self.focus)
        {
            self.link_error(e);
        }
    }
}

impl Session {
    fn focused_key(windows: &[MapWindow], focus: Option<u64>) -> Option<&String> {
        let serial = focus?;
        windows.iter().find(|w| w.serial == serial && w.analysis.linked()).map(|w| &w.analysis.key)
    }

    fn actions(&mut self, windows: &mut [MapWindow], focus: Option<u64>) -> Result<(), String> {
        let closed: Vec<_> = self.published.iter().filter(|k| !windows.iter().any(|w| &w.analysis.key == *k)).cloned().collect();
        for key in closed {
            self.published.remove(&key);
            self.send(ToAnalyser::CloseMap(key))?;
        }
        let key = Self::focused_key(windows, focus);
        if key != self.focused.as_ref() {
            if let Some(key) = key {
                self.send(ToAnalyser::Focus(key.clone()))?;
            }
            self.focused = key.cloned();
        }
        for w in windows {
            if std::mem::take(&mut w.analysis.visit) && w.analysis.linked() {
                let (row, col) = w.cursor;
                self.send(ToAnalyser::Visit { key: w.analysis.key.clone(), row, col })?;
            }
        }
        Ok(())
    }
}

/// An overlay has its own position and coverage. It cannot select a cell,
/// call an edit command or use a project writer.
pub(crate) struct Trace {
    pub(crate) sample: Overlay,
    max: f64,
}

impl Trace {
    fn new(sample: Overlay) -> Self {
        let max = sample.dwell.iter().copied().fold(0.0, f64::max);
        Self { sample, max }
    }

    fn intensity(&self, index: usize) -> Option<f32> {
        let s = *self.sample.dwell.get(index)?;
        (s > 0.0 && self.max > 0.0).then(|| (s / self.max).sqrt() as f32)
    }

    pub(super) fn bounds(&self, range: (f64, f64)) -> (f64, f64) {
        self.sample.measured.iter().chain(&self.sample.measured_trail).fold(range, |(lo, hi), p| (lo.min(p.value), hi.max(p.value)))
    }

    /// The dwell bar along the top of `inner`, what the lines round the cell
    /// leave free, and the operating point's square at `square`. `selected` is
    /// the fill of a selected cell, which the bar has to stand out on.
    pub(super) fn cell(
        &self,
        painter: &Painter,
        inner: Rect,
        square: Rect,
        index: usize,
        place: (usize, usize),
        selected: Option<Color32>,
    ) {
        if let Some(t) = self.intensity(index) {
            let measured = crate::theme::pal().measurement();
            let colour = selected.map_or(measured, |fill| mark_on(measured, fill));
            // Over the digits, not through them: thinner beside a selection's lines, and zoomed out.
            let most: f32 = if selected.is_some() { 1.5 } else { 2.5 };
            let thick = (most * inner.height() / 18.0).clamp(1.0, most);
            painter.rect_filled(Rect::from_min_size(inner.min, egui::vec2(inner.width() * t, thick)), 0.0, colour);
        }
        if self.sample.point.is_some_and(|p| (p.row.round() as usize, p.col.round() as usize) == place) {
            painter.rect_stroke(square, 0.0, Stroke::new(2.0, crate::theme::pal().warning()), StrokeKind::Inside);
        }
    }

    pub(crate) fn plot(&self, painter: &Painter, position: impl Fn(Point) -> Option<Pos2>, cells: impl Iterator<Item = (usize, Pos2)>) {
        if self.max > 0.0 {
            for (index, pos) in cells {
                if let Some(t) = self.intensity(index) {
                    painter.circle_stroke(pos, 3.0 + 3.0 * t, Stroke::new(1.0 + t, crate::theme::pal().measurement()));
                }
            }
        }
        for (i, p) in self.sample.trail.iter().enumerate() {
            if let Some(at) = position(*p) {
                let t = (i + 1) as f32 / self.sample.trail.len() as f32;
                painter.circle_filled(at, 1.6 + t, crate::theme::pal().warning().gamma_multiply(0.2 + 0.6 * t));
            }
        }
        let sensor = crate::theme::pal().measurement();
        for p in &self.sample.measured_trail {
            if let Some(at) = position(*p) {
                painter.circle_filled(at, 2.5, sensor.gamma_multiply(0.75));
            }
        }
        if let Some(at) = self.sample.point.and_then(&position) {
            if let Some(actual) = self.sample.measured.and_then(&position) {
                painter.line_segment([at, actual], Stroke::new(2.0, sensor));
                painter.circle_stroke(actual, 8.0, Stroke::new(3.0, sensor));
                if let Some(delta) = self.sample.signed_error() {
                    let caption = format!("Δ {delta:+.3}");
                    painter.text(actual + egui::vec2(11., 0.), egui::Align2::LEFT_CENTER, caption, egui::FontId::monospace(12.), sensor);
                }
            }
            painter.circle(at, 6.0, crate::theme::pal().warning(), Stroke::new(2.0, Color32::BLACK));
            painter.circle_filled(at, 2.0, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests;
