use super::*;
mod learned;
use crate::ui::{muted, warning};
use egui::Ui;
use le_ui::theme::{ThemeKind, kind, pal};

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bindings {
    x: String,
    y: String,
    measured: String,
    measured_unit: String,
    target_unit: String,
    hide_measured: bool,
    target: String,
    filter: String,
    low: f64,
    high: f64,
    step: f64,
    radius: f64,
    stable: f64,
    max_rate: f64,
    additional: Vec<FilterRow>,
    weighted: bool,
    delay: f64,
    /// Older preferences are still usable on the original version. Only
    /// verified identities can be suggested on another version.
    verified: Option<Verified>,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct FilterRow {
    channel: String,
    low: f64,
    high: f64,
    step: f64,
    radius: f64,
    stable: f64,
    max_rate: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Verified {
    #[serde(default)]
    quantity_ids: [Option<String>; 3],
    #[serde(default)]
    hints: [Option<ChannelHint>; 3],
    axes: [Option<(String, String)>; 2],
    output: (String, String),
    channels: Vec<(String, String, String, String)>,
}
fn signal_id(c: &Channel) -> String {
    format!("{}:{}", c.unit.len(), c.unit) + &c.key()
}
fn find<'a>(log: &'a Log, key: &str) -> Option<&'a Channel> {
    fn split(s: &str) -> Option<(&str, &str)> {
        let (len, rest) = s.split_once(':')?;
        rest.split_at_checked(len.parse().ok()?)
    }
    let (unit, key) = split(key)?;
    let (source, id) = split(key)?;
    let mut matches = log.channels.iter().filter(|c| c.id == id && c.source == source && c.unit == unit);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
fn signal<'a>(log: &'a Log, key: &str, unit: &'a str) -> Result<Option<Signal<'a>>, String> {
    if key.is_empty() {
        return Ok(None);
    }
    let ch = find(log, key).ok_or("A selected channel is unavailable or ambiguous in this session")?;
    // Axes can be unscaled indices. Conditions use their own channel units.
    if ch.unit.trim().is_empty() || unit.trim().is_empty() {
        return Ok(Some(Signal::raw(ch)));
    }
    let (scale, offset) = conversion(&ch.unit, unit).ok_or_else(|| format!("Incompatible units · {} to {unit}", ch.unit))?;
    Ok(Some(Signal { unit, scale, offset, ..Signal::raw(ch) }))
}
fn labelled<'a>(log: &'a Log, key: &str, declared: &'a str) -> Result<Option<Signal<'a>>, String> {
    let mut raw = signal(log, key, "")?;
    if let Some(s) = &mut raw
        && s.unit.trim().is_empty()
    {
        s.unit = declared.trim();
    }
    Ok(raw)
}
impl Bindings {
    fn channel_keys(&self) -> impl Iterator<Item = &String> {
        [&self.x, &self.y, &self.measured, &self.target, &self.filter].into_iter().chain(self.additional.iter().map(|r| &r.channel))
    }

    fn verify(&self, map: &MapSnapshot, log: &Log) -> Option<Verified> {
        self.inputs(map, log).ok()?;
        let axes = [&map.x, &map.y].map(|a| (a.values.len() > 1).then(|| (a.name.clone(), a.unit.clone())));
        for (i, axis) in axes.iter().enumerate() {
            if let Some((name, unit)) = axis {
                let identified = map.hints[i].as_ref().is_some_and(|h| !h.channel_id.trim().is_empty());
                if unit.trim().is_empty() || (name.trim().is_empty() && !identified) {
                    return None;
                }
            }
        }
        for (key, hint) in [&self.x, &self.y, &self.measured].into_iter().zip(&map.hints) {
            if let Some(hint) = hint
                && !key.is_empty()
            {
                let ch = find(log, key)?;
                if (!hint.source.is_empty() && hint.source != ch.source) || (!hint.channel_id.is_empty() && hint.channel_id != ch.id) {
                    return None;
                }
            }
        }
        let mut channels = Vec::new();
        for id in self.channel_keys().filter(|v| !v.is_empty()) {
            let c = find(log, id)?;
            if c.id.trim().is_empty() || c.unit.trim().is_empty() {
                return None;
            }
            channels.push((c.source.clone(), c.id.clone(), c.name.clone(), c.unit.clone()));
        }
        if channels.is_empty() || (!self.measured.is_empty() && map.unit.trim().is_empty()) {
            return None;
        }
        Some(Verified {
            quantity_ids: map.quantity_ids.clone(),
            hints: map.hints.clone(),
            axes,
            output: (map.name.clone(), map.unit.clone()),
            channels,
        })
    }

    fn parent<'a>(map: &MapSnapshot, prefs: &'a Preferences, log: &Log) -> Option<&'a Self> {
        let candidate = prefs.bindings.get(map.parent_key.as_ref()?)?;
        let verified = candidate.verified.as_ref()?;
        (candidate.verify(map, log).as_ref() == Some(verified)).then_some(candidate)
    }

    pub fn demo(&mut self, log: &Log) {
        self.x = signal_id(&log.channels[0]);
        self.y = signal_id(&log.channels[1]);
        self.measured = signal_id(&log.channels[2]);
        self.target = signal_id(&log.channels[3]);
    }
    pub fn required(&self) -> impl Iterator<Item = String> + '_ {
        self.channel_keys().filter_map(|s| {
            let (len, body) = s.split_once(':')?;
            Some(body.get(len.parse::<usize>().ok()?..)?.to_owned())
        })
    }
    fn inputs<'a>(&'a self, map: &'a MapSnapshot, log: &'a Log) -> Result<Inputs<'a>, String> {
        let x = signal(log, &self.x, &map.x.unit)?;
        let y = signal(log, &self.y, &map.y.unit)?;
        if (map.x.values.len() > 1 && x.is_none()) || (map.y.values.len() > 1 && y.is_none()) {
            return Err("Choose the axis inputs".into());
        }
        let mut measured = labelled(log, &self.measured, &self.measured_unit)?;
        if let Some(s) = &mut measured {
            s.delay = self.delay / 1000.;
        }
        let target = labelled(log, &self.target, &self.target_unit)?;
        if map.key == "grid" && target.is_none() {
            // Custom axes have no reference surface.
            measured = None;
        }
        let mut conditions = Vec::new();
        let primary = (&self.filter, self.low, self.high, self.step, self.radius, self.stable, self.max_rate);
        for (key, low, high, step, radius, stable, max_rate) in std::iter::once(primary)
            .chain(self.additional.iter().map(|r| (&r.channel, r.low, r.high, r.step, r.radius, r.stable, r.max_rate)))
        {
            if let Some(signal) = signal(log, key, "")? {
                if low > high {
                    return Err(format!("Check the range for {}", signal.ch.name));
                }
                conditions.push(Condition { signal, low, high, step, radius: radius / 1000., stable: stable / 1000., max_rate });
            }
        }
        Ok(Inputs { map, gaps: &log.gaps, x, y, measured, target, conditions })
    }
}

pub struct MapView {
    pub linked: bool,
    pub bind: Bindings,
    map: MapSnapshot,
    coverage: Option<Coverage>,
    work: Option<mpsc::Receiver<Coverage>>,
    pub window: Option<(f64, f64)>,
    updated: Option<Instant>,
    selected: Option<usize>,
    metric: Metric,
    dirty: bool,
    error: String,
    last: Option<f64>,
}
#[derive(PartialEq, Clone, Copy)]
enum Metric {
    Dwell,
    Visits,
    Samples,
    Spread,
    Delta,
    Reference,
}

impl MapView {
    pub fn new(map: MapSnapshot, linked: bool, prefs: &Preferences) -> Self {
        let bind = prefs.bindings.get(&map.key).cloned().unwrap_or_default();
        Self {
            map,
            linked,
            bind,
            coverage: None,
            work: None,
            window: None,
            updated: None,
            selected: None,
            metric: Metric::Dwell,
            dirty: true,
            error: String::new(),
            last: None,
        }
    }
    // A new snapshot of the same linked map invalidates the statistics, not
    // the selected pull. Replacing the recording clears the interval separately.
    fn refresh_snapshot(&mut self, map: MapSnapshot) {
        self.map = map;
        self.reset();
    }
    pub fn reset(&mut self) {
        self.error.clear();
        self.coverage = None;
        self.updated = None;
        self.work = None;
        self.dirty = true;
        self.selected = None;
        self.last = None;
    }
    pub fn busy(&self) -> bool {
        self.work.is_some() || self.dirty
    }
    fn visit(&mut self, i: usize, t: f64) -> Option<f64> {
        self.selected = Some(i);
        let cell = self.coverage.as_ref()?.cells.get(i)?;
        cell.visits.iter().find(|(start, _)| *start > t + 1e-6).or(cell.visits.first()).map(|(t, _)| *t)
    }
    fn compute(&mut self, log: &Arc<Log>, live: bool) {
        if let Some(rx) = &self.work {
            match rx.try_recv() {
                Ok(data) => {
                    self.coverage = Some(data);
                    self.work = None;
                    self.last = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => {
                    self.work = None;
                    self.error = "Coverage interrupted".into();
                }
            }
        }
        if !self.dirty && (!live || self.updated.is_some_and(|t| t.elapsed() < Duration::from_secs(1))) {
            return;
        }
        self.dirty = false;
        self.updated = Some(Instant::now());
        if let Err(msg) = self.bind.inputs(&self.map, log) {
            self.error = msg;
            return;
        }
        self.error.clear();
        let map = self.map.clone();
        let bind = self.bind.clone();
        let source = if live {
            let ids: HashSet<_> = bind.required().collect();
            Arc::new(Log {
                channels: log.channels.iter().filter(|c| ids.contains(&c.key())).cloned().collect(),
                gaps: log.gaps.clone(),
                ..Default::default()
            })
        } else {
            log.clone()
        };
        let (tx, rx) = mpsc::channel();
        let window = self.window;
        self.work = Some(rx);
        std::thread::spawn(move || {
            if let Ok(input) = bind.inputs(&map, &source) {
                let start = source.channels.iter().filter_map(|c| c.samples.first().map(|s| s.t)).reduce(f64::min).unwrap_or(0.);
                let (a, b) = window.unwrap_or((start, source.duration()));
                let _ = tx.send(input.coverage_mode(a, b, bind.weighted));
            }
        });
    }
    /// Actual height is in table units even when the mean-error grid uses
    /// the units of a separate logged target channel.
    fn sensor<'a>(&'a self, log: &'a Log) -> Option<Signal<'a>> {
        if self.bind.hide_measured || self.map.key == "grid" {
            return None;
        }
        let mut s = labelled(log, &self.bind.measured, &self.bind.measured_unit).ok()??;
        (s.scale, s.offset) = conversion(s.unit, &self.map.unit)?;
        s.unit = &self.map.unit;
        s.delay = self.bind.delay / 1000.;
        Some(s)
    }
    fn worksheet(&self, log: &Log, coverage: &Coverage) -> Result<Worksheet, &'static str> {
        if !self.linked || self.busy() || coverage.cells.len() != self.map.values.len() {
            return Err("Wait for the linked map to finish calculating.");
        }
        let inputs = self.bind.inputs(&self.map, log).map_err(|_| "Check the channel bindings.")?;
        for (axis, signal) in [(&self.map.x, inputs.x), (&self.map.y, inputs.y)] {
            if axis.values.len() > 1 && signal.is_none_or(|s| conversion(s.unit, &axis.unit).is_none()) {
                return Err("A measurement worksheet needs labelled physical axes and input channels.");
            }
        }
        if [inputs.x, inputs.y, inputs.measured, inputs.target]
            .into_iter()
            .flatten()
            .chain(inputs.conditions.iter().map(|c| c.signal))
            .any(|s| crate::derived::unverified(s.ch))
        {
            return Err("Review the output units of calculated inputs before using them for adjustments.");
        }
        let measured = inputs.measured.ok_or("Choose a measured channel.")?;
        let reference = inputs.target.map_or(self.map.unit.as_str(), |s| s.unit);
        let (scale, offset) = conversion(reference, &self.map.unit).ok_or("Match the logged target and table units.")?;
        conversion(measured.unit, reference).ok_or("Choose compatible measured and target units.")?;
        let evidence: Vec<_> = coverage
            .cells
            .iter()
            .map(|bin| {
                let mean = bin.mean()? * scale;
                let sd = bin.spread()? * scale.abs();
                (bin.observations > 0 && mean.is_finite() && sd.is_finite()).then_some((bin.observations, mean, sd))
            })
            .collect();
        if evidence.iter().all(Option::is_none) {
            return Err("No paired measurements in this interval.");
        }
        let label = |s: Signal<'_>| format!("{} / {} [{}]", s.ch.source, s.ch.id, s.unit);
        let target = inputs.target.map(label).unwrap_or_else(|| "interpolated table".into());
        let range = self.window.map_or_else(|| "whole log".into(), |(a, b)| format!("{a:.3}–{b:.3} s"));
        let source = format!(
            "{} · {range} · {} − {target} · delay {} ms · {} filters",
            log.name,
            label(measured),
            self.bind.delay,
            inputs.conditions.len()
        );
        let support = coverage
            .cells
            .iter()
            .zip(&evidence)
            .map(|(b, v)| {
                v.map(|_| CellSupport {
                    raw: b.raw_observations,
                    seconds: b.error_seconds,
                    measured: b.measured_mean * scale + offset,
                    weights: b.coefficients.iter().map(|(j, w)| (*j, *w / b.error_seconds)).collect(),
                })
            })
            .collect();
        let review = ReviewSource {
            recording: crate::derived::recording_key(log),
            interval: self.window,
            settings: serde_json::to_string(&self.bind).map_err(|_| "Cannot record review settings.")?,
            weighted: coverage.weighted,
            logged_target: inputs.target.is_some(),
            setup: String::new(),
        };
        Ok(Worksheet { key: self.map.key.clone(), revision: self.map.revision.clone(), source, evidence, support, review })
    }

    fn readings(&self, point: Point, actual: Option<Point>) -> String {
        let mut text = format!("Table {:.3} {}", point.value, self.map.unit);
        if let Some(p) = actual {
            text.push_str(&format!(" · measured {:.3} · Δ {:+.3} {}", p.value, p.value - point.value, self.map.unit));
        } else if !self.bind.hide_measured && !self.bind.measured.is_empty() {
            text.push_str(" · measurement unavailable in table units");
        }
        text
    }
    fn overlay(&self, log: &Log, t: f64) -> Overlay {
        let inputs = self.bind.inputs(&self.map, log).ok();
        let point = inputs.as_ref().and_then(|v| v.point(t));
        let sensor = self.sensor(log);
        let measured = point.and_then(|p| measurement(sensor, p, t, &log.gaps));
        let mut trail = vec![];
        let mut measured_trail = vec![];
        let mut recording = measured.is_some();
        if let Some(v) = &inputs
            && point.is_some()
        {
            for i in 1..=24 {
                let before = t - i as f64 * 0.08;
                if intersects(v.gaps, before, t) {
                    break;
                }
                let Some(pt) = v.point(before) else { break };
                trail.push(pt);
                if recording {
                    if let Some(p) = measurement(sensor, pt, before, v.gaps) {
                        measured_trail.push(p);
                    } else {
                        recording = false;
                    }
                }
            }
            trail.reverse();
            measured_trail.reverse();
        }
        Overlay {
            key: self.map.key.clone(),
            revision: self.map.revision.clone(),
            point,
            trail,
            measured,
            measured_trail,
            dwell: self.coverage.as_ref().map(|c| c.cells.iter().map(|bin| bin.seconds).collect()).unwrap_or_default(),
            status: if !self.error.is_empty() {
                self.error.clone()
            } else if let Some(p) = point {
                format!("{t:.2} s · {}", self.readings(p, measured))
            } else {
                format!("{t:.2} s · unavailable, filtered or outside axes")
            },
        }
    }
}
fn measurement(sensor: Option<Signal>, p: Point, t: f64, gaps: &[Gap]) -> Option<Point> {
    let value = sensor?.at(t, gaps)?;
    (value.is_finite() && (value - p.value).is_finite()).then_some(Point { value, ..p })
}

mod suggestions;
#[cfg(test)]
mod tests;
impl App {
    /// Count surviving predecessors so the same view stays selected, even
    /// when several local grids share the key "grid". If the selection goes
    /// away, prefer the next view, then the previous one.
    pub(super) fn retain_maps(&mut self, keep: impl Fn(&MapView) -> bool) {
        let before = self.maps.iter().take(self.active).filter(|m| keep(m)).count();
        self.maps.retain(keep);
        self.active = before.min(self.maps.len().saturating_sub(1));
    }

    pub fn editor(&mut self) {
        if self.link.as_ref().is_some_and(|l| !l.connected()) {
            self.link = None;
            self.retain_maps(|m| !m.linked);
            self.status = "Editor disconnected · local session remains open".into();
        }
        while let Some(msg) = self.link.as_ref().and_then(|l| l.poll()) {
            match msg {
                ToAnalyser::Appearance { theme, font_size } => self.editor_appearance(&theme, font_size),
                ToAnalyser::Transport(action) => self.apply_transport(action),
                ToAnalyser::Map(map) => {
                    if !map.valid() || map.values.len() > 262144 {
                        self.status = "Invalid or oversized map".into();
                        continue;
                    }
                    if let Some(old) = self.maps.iter_mut().find(|m| m.map.key == map.key && m.linked) {
                        old.refresh_snapshot(map);
                    } else if self.maps.len() < 32 {
                        self.active = self.maps.len();
                        self.maps.push(MapView::new(map, true, &self.prefs));
                        if !self.log.channels.is_empty() {
                            self.view = View::Map
                        }
                    } else {
                        self.status = "Close a map to link another (32 maximum)".into()
                    }
                }
                ToAnalyser::Focus(key) => {
                    if let Some(i) = self.maps.iter().position(|m| m.map.key == key) {
                        self.active = i;
                    }
                }
                ToAnalyser::CloseMap(key) => self.retain_maps(|m| !m.linked || m.map.key != key),
                ToAnalyser::Open(path) => self.open(path, None, false, Default::default()),
                ToAnalyser::OpenProjectLog { path, sha256, label } => self.open_project_log(path, sha256, label),
                ToAnalyser::OpenBundle { path, sidecars } => self.open(path, Some(sidecars), false, Default::default()),
                ToAnalyser::Visit { key, row, col } => {
                    if let Some(i) = self.maps.iter().position(|m| m.map.key == key) {
                        self.view = View::Map;
                        self.active = i;
                        let m = &mut self.maps[i];
                        if row >= m.map.y.values.len() || col >= m.map.x.values.len() {
                            continue;
                        }
                        if let Some(t) = m.visit(row * m.map.x.values.len() + col, self.cursor) {
                            self.seek(t);
                        } else {
                            self.status = "No visits to that cell for these inputs".into();
                        }
                    }
                }
            }
        }
    }
    pub fn update_maps(&mut self, live: bool) {
        if let Some(link) = &self.link {
            let _ = link.send(FromAnalyser::Position {
                seconds: self.cursor,
                duration: self.end(),
                playing: self.playing,
                live,
                following: self.following,
                name: self.log.name.clone(),
            });
        }
        for m in &mut self.maps {
            m.compute(&self.log, live);
            if let Some(link) = &self.link
                && m.linked
                && m.last != Some(self.cursor)
                && link.send(FromAnalyser::Overlay(m.overlay(&self.log, self.cursor))).is_ok()
            {
                m.last = Some(self.cursor)
            }
        }
    }
    pub fn map_view(&mut self, ui: &mut Ui) {
        let mut add = false;
        ui.horizontal_wrapped(|ui| {
            if !self.maps.is_empty() {
                let label = ui.label("Map");
                egui::ComboBox::from_id_salt("active-map")
                    .width(240.)
                    .truncate()
                    .selected_text(&self.maps[self.active].map.name)
                    .show_ui(ui, |ui| {
                        for (i, m) in self.maps.iter().enumerate() {
                            ui.selectable_value(&mut self.active, i, &m.map.name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
            }
            if ui.button("New grid…").clicked() {
                self.custom.open = true;
            }
            if self.maps.get(self.active).is_some_and(|m| !m.linked) && ui.button("Remove grid").clicked() {
                self.maps.remove(self.active);
                self.active = self.active.min(self.maps.len().saturating_sub(1));
            }
            add = self.maps.is_empty();
        });
        if add {
            ui.add_space(16.);
            ui.label("Open a map in Llandow Editor, or build a grid from two measured channels.");
            return;
        }
        let visible = self.range();
        let m = &mut self.maps[self.active];
        let custom_grid = !m.linked && m.map.key == "grid";
        let mut jump = None;
        egui::ScrollArea::both().id_salt("coverage").show(ui, |ui| {
            if m.linked
                && m.bind == Bindings::default()
                && let Some(parent) = Bindings::parent(&m.map, &self.prefs, &self.log)
            {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Use parent version bindings").clicked() {
                        m.bind = parent.clone();
                        m.reset();
                    }
                    for (label, key) in [
                        ("X", &parent.x),
                        ("Y", &parent.y),
                        ("Measured", &parent.measured),
                        ("Target", &parent.target),
                        ("Filter", &parent.filter),
                    ] {
                        if let Some(ch) = find(&self.log, key) {
                            ui.label(format!("{label} · {} / {} ({})", ch.source, ch.id, ch.unit));
                        }
                    }
                });
            }
            if m.linked && self.live.sources.is_empty() {
                ui.collapsing("Learned values · compare snapshots", |ui| learned::panel(ui,m,&self.log));
            }
            if settings(ui, m, &self.log, custom_grid) {
                let mut saved = m.bind.clone();
                saved.verified = saved.verify(&m.map, &self.log);
                self.prefs.bindings.insert(m.map.key.clone(), saved);
                self.status = self.prefs.save().err().unwrap_or_else(|| "Map bindings saved".into());
            }
            if self.live.sources.is_empty() && (self.span > 0. || m.window.is_some()) {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Use visible time").clicked() {
                        m.window = Some(visible);
                        m.reset();
                    }
                    if let Some((a, b)) = m.window {
                        ui.label(format!("Coverage {a:.2}–{b:.2} s"));
                        if ui.button("Use whole log").clicked() {
                            m.window = None;
                            m.reset();
                        }
                    }
                });
            }
            if !m.error.is_empty() {
                ui.colored_label(warning(), &m.error);
            }
            if m.busy() && m.coverage.is_none() {
                ui.label("Calculating coverage…");
            }
            if let Some(stats) = &m.coverage {
                let unit = labelled(&self.log, &m.bind.target, &m.bind.target_unit)
                    .ok()
                    .flatten()
                    .map_or(m.map.unit.as_str(), |s| s.unit)
                    .to_owned();
                ui.horizontal_wrapped(|ui| {
                    for (label, metric) in [
                        ("Dwell (s)", Metric::Dwell),
                        ("Visits", Metric::Visits),
                        ("Samples", Metric::Samples),
                        ("Error SD", Metric::Spread),
                        ("Mean error", Metric::Delta),
                        ("Table", Metric::Reference),
                    ] {
                        if custom_grid && metric == Metric::Reference {
                            continue;
                        }
                        ui.selectable_value(&mut m.metric, metric, label);
                    }
                    if matches!(m.metric, Metric::Delta | Metric::Spread) {
                        ui.strong(difference_unit(&unit));
                    }
                    if m.metric == Metric::Samples {
                        ui.weak("Distinct observations with accepted dwell. Duplicate times and zero-duration endpoints do not increase the count.");
                    }
                    ui.weak(format!("{} uncovered", stats.cells.iter().filter(|b| b.seconds == 0. && b.observations == 0).count()));
                    ui.colored_label(
                        muted(),
                        format!(
                            "Outside {:.2} s   ·   missing {:.2} s   ·   excluded {:.2} s   ·   stability or pending {:.2} s",
                            stats.outside, stats.missing, stats.excluded,stats.unstable
                        ),
                    );
                });
                if m.linked
                    && let Some(link) = &self.link
                {
                    ui.horizontal_wrapped(|ui| {
                        let issue = if !self.live.sources.is_empty() {
                            Some("Open a recorded run to review adjustments.")
                        } else if m.busy() {
                            Some("Waiting for coverage…")
                        } else {
                            None
                        };
                        if ui.add_enabled(issue.is_none(), egui::Button::new("Review adjustments in editor…")).clicked() {
                            self.status = match m.worksheet(&self.log, stats) {
                                Err(reason) => reason.into(),
                                Ok(mut sheet) => {
                                    if let Some(label) = self.recording.as_ref().and_then(|r| r.project.as_deref()) {
                                        sheet.source.push_str(&format!(" · Tested against {label}"));
                                    }
                                    sheet.review.setup = self.derived.review_setup();
                                    link.send_worksheet(sheet).err().unwrap_or_else(|| "Worksheet sent. Review and accept changes in the editor.".into())
                                }
                            };
                        }
                        ui.weak(issue.unwrap_or("Sends read-only evidence for the current coverage interval."));
                    });
                }
                let point = m.bind.inputs(&m.map, &self.log).ok().and_then(|v| v.point(self.cursor));
                if !custom_grid && let Some(p) = point {
                    let actual = measurement(m.sensor(&self.log), p, self.cursor, &self.log.gaps);
                    ui.monospace(m.readings(p, actual));
                }
                if let Some(i) = matrix(ui, m, stats, point) {
                    jump = m.visit(i, self.cursor);
                }
                if let Some(i) = m.selected
                    && let Some(bin) = m.coverage.as_ref().and_then(|c| c.cells.get(i))
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{:.3} s   ·   {} visits   ·   {} contributing / {} raw", bin.seconds, bin.visits.len(), bin.observations, bin.raw_observations));
                        if let Some(mean) = bin.mean() {
                            ui.label(format!(
                                "Mean error {mean:+.3} {unit}   ·   SD {:.3}   ·   {:.2} s paired",
                                bin.spread().unwrap_or_default(),
                                bin.error_seconds
                            ));
                        }
                        for (a, b) in bin.visits.iter().take(30) {
                            if ui.small_button(format!("{a:.2}–{b:.2} s")).clicked() {
                                jump = Some(*a);
                            }
                        }
                    });
                }
            }
        });
        if let Some(t) = jump {
            self.seek(t);
        }
    }
}
fn settings(ui: &mut Ui, m: &mut MapView, log: &Log, custom_grid: bool) -> bool {
    let old = m.bind.clone();
    if m.linked {
        suggestions::show(ui, m, log);
    }
    let save = ui
        .horizontal_wrapped(|ui| {
            for (name, axis, key) in [("X", &m.map.x, &mut m.bind.x), ("Y", &m.map.y, &mut m.bind.y)] {
                if axis.values.len() > 1 {
                    choose(ui, &format!("{name}  {}", axis.name), log, key);
                }
            }
            m.linked
                && ui
                    .button("Save bindings")
                    .on_hover_text("Remember these settings for this project, version and map on this computer.")
                    .clicked()
        })
        .inner;
    ui.collapsing("Error and filter settings", |ui| {
        ui.horizontal_wrapped(|ui| {
            choose(ui, "Measured", log, &mut m.bind.measured);
            choose(ui, "Target", log, &mut m.bind.target);
            for (label, key, previous, unit) in [
                ("Measured unit", &m.bind.measured, &old.measured, &mut m.bind.measured_unit),
                ("Target unit", &m.bind.target, &old.target, &mut m.bind.target_unit),
            ] {
                if key != previous {
                    unit.clear();
                }
                if find(log, key).is_some_and(|ch| ch.unit.trim().is_empty()) {
                    let title = ui.label(label);
                    ui.add(egui::TextEdit::singleline(unit).desired_width(64.).hint_text("Unit")).labelled_by(title.id);
                }
            }
            let delay = ui.label("Delay");
            ui.add(egui::DragValue::new(&mut m.bind.delay).range(-5000.0..=5000.0).suffix(" ms"))
                .labelled_by(delay.id)
                .on_hover_text("A positive delay uses a later measurement at the current operating point.");
        });
        ui.weak("All conditions must hold. Use equal bounds for a state. Set a step and time on each side to exclude transients.");
        let b = &mut m.bind;
        ui.checkbox(&mut b.weighted, "Distribute evidence by interpolation weight")
            .on_hover_text("Use all lookup neighbours for dwell and mean errors. Leave clear for nearest-cell coverage.");
        filter_row(ui, log, &mut b.filter, [&mut b.low, &mut b.high, &mut b.step, &mut b.radius, &mut b.stable, &mut b.max_rate]);
        let mut remove = None;
        for (i, row) in b.additional.iter_mut().enumerate() {
            ui.push_id(("filter", i), |ui| {
                filter_row(
                    ui,
                    log,
                    &mut row.channel,
                    [&mut row.low, &mut row.high, &mut row.step, &mut row.radius, &mut row.stable, &mut row.max_rate],
                );
                if ui.small_button("Remove condition").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            b.additional.remove(i);
        }
        if ui.button("Add condition").clicked() {
            b.additional.push(FilterRow::default());
        }
        let hint = if custom_grid {
            "Choose measured and target channels to calculate error on a custom grid."
        } else {
            "Without a logged target, error uses the estimated table value. Confirm axis meaning, units and pressure basis."
        };
        ui.colored_label(muted(), hint);
    });
    if let Ok(inputs) = m.bind.inputs(&m.map, log)
        && let Some(measured) = inputs.measured
        && conversion(measured.unit, inputs.target.map_or(m.map.unit.as_str(), |s| s.unit)).is_none()
    {
        ui.colored_label(
            warning(),
            "Error unavailable. Set compatible measured and target units in Error and filter settings or label the map in the editor.",
        );
    }
    if custom_grid && !m.bind.measured.is_empty() && m.bind.target.is_empty() {
        ui.colored_label(warning(), "Select a target for mean error.");
    }
    if [(find(log, &m.bind.x), &m.map.x), (find(log, &m.bind.y), &m.map.y)]
        .iter()
        .any(|(ch, axis)| ch.is_some_and(|s| s.unit.is_empty() || axis.unit.is_empty()))
    {
        ui.colored_label(warning(), "Missing axis or channel units · using unscaled numbers. Check the channel and axis definition.");
    }
    if m.linked {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(muted(), format!("Editor · version {}", m.map.version));
            if !m.bind.measured.is_empty() {
                let mut show = !m.bind.hide_measured;
                ui.checkbox(&mut show, "Measured height and signed error").on_hover_text(
                    "The ring marks measured Z. Δ is measured minus the table at this operating point, in the table’s units.",
                );
                m.bind.hide_measured = !show;
            }
        });
    }
    if old != m.bind {
        m.reset();
    }
    save
}

fn filter_row(ui: &mut Ui, log: &Log, key: &mut String, [low, high, step, radius, stable, max_rate]: [&mut f64; 6]) {
    ui.horizontal_wrapped(|ui| {
        choose(ui, "Include", log, key);
        if let Some(ch) = find(log, key) {
            let from = ui.label("From");
            ui.add(egui::DragValue::new(low).speed(0.1)).labelled_by(from.id);
            let to = ui.label("To");
            ui.add(egui::DragValue::new(high).speed(0.1)).labelled_by(to.id);
            ui.colored_label(muted(), &ch.unit);
            let jump = ui.label("Step ≥");
            ui.add(egui::DragValue::new(step).range(0.0..=f64::MAX).speed(0.1))
                .labelled_by(jump.id)
                .on_hover_text("Minimum absolute change between adjacent samples. Zero disables exclusion.");
            let time = ui.label("±");
            ui.add(egui::DragValue::new(radius).range(0.0..=60000.).suffix(" ms")).labelled_by(time.id);
            let dwell = ui.label("Stable ±");
            ui.add(egui::DragValue::new(stable).range(0.0..=60000.).suffix(" ms")).labelled_by(dwell.id).on_hover_text(
                "Require the range and rate for the entire interval before and after. Future readings stay pending during live monitoring.",
            );
            let rate = ui.label("Max rate");
            ui.add(egui::DragValue::new(max_rate).range(0.0..=1e12).speed(0.1).suffix(format!(" {}/s", ch.unit)))
                .labelled_by(rate.id)
                .on_hover_text("Maximum absolute rate between consecutive readings. Zero disables this test.");
        }
    });
}

fn choose(ui: &mut Ui, label: &str, log: &Log, key: &mut String) {
    let text = ui.label(label);
    let selection = match find(log, key) {
        Some(c) => format!("{} · {} / {} ({})", c.name, c.source, c.id, c.unit),
        None if key.is_empty() => "None".to_owned(),
        None => "Unavailable or ambiguous".to_owned(),
    };
    egui::ComboBox::from_id_salt(label)
        .width(168.)
        .truncate()
        .selected_text(&selection)
        .show_ui(ui, |ui| {
            ui.selectable_value(key, String::new(), "None");
            for c in &log.channels {
                ui.selectable_value(key, signal_id(c), format!("{}   {}   ·   {} / {}", c.name, c.unit, c.source, c.id));
            }
        })
        .response
        .on_hover_text(selection)
        .labelled_by(text.id);
}
fn matrix(ui: &mut Ui, m: &MapView, c: &Coverage, pt: Option<Point>) -> Option<usize> {
    let cols = m.map.x.values.len();
    let peak = c.cells.iter().map(|b| b.seconds).fold(0., f64::max).max(0.0001);
    let active = pt.map(|p| p.row.round() as usize * cols + p.col.round() as usize);
    let palette = pal();
    // Keep the digits readable at peak dwell. In high contrast the regular
    // accent is yellow, so use cyan to distinguish it from positive error.
    let normal = palette.measurement();
    let depth = match kind() {
        ThemeKind::Light => 0.39,
        ThemeKind::Dark => 0.31,
        ThemeKind::HighContrast => 0.24,
    };
    let font_size = (egui::TextStyle::Small.resolve(ui.style()).size + 1.).clamp(11., 16.);
    let mut cell = None;
    ui.push_id("map-matrix", |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2., 2.);
        let w = (ui.clip_rect().width() / (cols + 1) as f32).clamp(66., 100.);
        let h = 24.;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(w * (cols + 1) as f32, h * (m.map.y.values.len() + 1) as f32), egui::Sense::hover());
        let clip = ui.clip_rect().intersect(rect);
        if !clip.is_positive() {
            return;
        }
        for row in (((clip.top() - rect.top()) / h) as usize)..=(((clip.bottom() - rect.top()) / h) as usize).min(m.map.y.values.len()) {
            for col in (((clip.left() - rect.left()) / w) as usize)..=(((clip.right() - rect.left()) / w) as usize).min(cols) {
                let area = egui::Rect::from_min_size(rect.min + egui::vec2(col as f32 * w, row as f32 * h), egui::vec2(w - 2., h - 2.));
                let painter = ui.painter_at(area);
                let font = egui::FontId::monospace(font_size);
                if row == 0 || col == 0 {
                    let text = if row == 0 && col == 0 {
                        format!("{} / {}", m.map.y.unit, m.map.x.unit)
                    } else if row == 0 {
                        crate::ui::num(m.map.x.values[col - 1])
                    } else {
                        crate::ui::num(m.map.y.values[row - 1])
                    };
                    painter.text(area.center(), egui::Align2::CENTER_CENTER, text, font, muted());
                    continue;
                }
                let i = (row - 1) * cols + col - 1;
                let b = &c.cells[i];
                let heat = (b.seconds / peak).sqrt() as f32;
                let v = match m.metric {
                    Metric::Dwell => (b.seconds > 0.).then(|| format!("{:.2}", b.seconds)),
                    Metric::Visits => (b.seconds > 0.).then(|| b.visits.len().to_string()),
                    Metric::Samples => (b.seconds > 0. || b.observations > 0).then(|| b.observations.to_string()),
                    Metric::Spread => b.spread().map(|v| format!("{v:.2}")),
                    Metric::Delta => b.mean().map(|v| format!("{v:+.2}")),
                    Metric::Reference => Some(crate::ui::num(m.map.values[i])),
                };
                let base = if m.metric == Metric::Delta && b.mean().unwrap_or(0.) > 0. { warning() } else { normal };
                painter.rect_filled(area, 3., base.gamma_multiply(0.05 + heat * depth));
                let clicked = ui.interact(area, ui.scope_id().with(i), egui::Sense::click());
                let x = m.map.x.values[col - 1];
                let y = m.map.y.values[row - 1];
                clicked.widget_info(|| {
                    let metric = match m.metric {
                        Metric::Dwell => "Dwell in seconds",
                        Metric::Visits => "Visits",
                        Metric::Samples => "Samples",
                        Metric::Spread => "Error standard deviation",
                        Metric::Delta => "Mean error",
                        Metric::Reference => "Table",
                    };
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        ui.is_enabled(),
                        m.selected == Some(i),
                        format!("X {x} {}, Y {y} {}, {metric} {}", m.map.x.unit, m.map.y.unit, v.as_deref().unwrap_or("unavailable")),
                    )
                });
                if clicked.clicked() {
                    cell = Some(i)
                }
                if active == Some(i) || m.selected == Some(i) || clicked.hovered() || clicked.has_focus() {
                    let stroke = if active == Some(i) {
                        egui::Stroke::new(2.5, palette.text)
                    } else if clicked.has_focus() || m.selected == Some(i) {
                        egui::Stroke::new(2., warning())
                    } else {
                        egui::Stroke::new(1.5, normal)
                    };
                    painter.rect_stroke(area, 3., stroke, egui::StrokeKind::Inside);
                }
                painter.text(
                    area.center(),
                    egui::Align2::CENTER_CENTER,
                    v.as_deref().unwrap_or("·"),
                    font,
                    if v.is_some() { palette.text } else { muted() },
                );
                clicked.on_hover_ui(|ui| {
                    ui.label(format!("X  {x} {}   ·   Y  {y} {}", m.map.x.unit, m.map.y.unit));
                    if b.seconds == 0. && b.observations == 0 {
                        ui.label("Uncovered");
                    } else {
                        ui.label(format!(
                            "{} contributing / {} raw · {} visits · {:.3} s",
                            b.observations,
                            b.raw_observations,
                            b.visits.len(),
                            b.seconds
                        ));
                        if let Some(sd) = b.spread() {
                            ui.label(format!("Error SD {sd:.3}"));
                        }
                    }
                    if m.linked || m.map.key != "grid" {
                        ui.label(format!("Table {:.3} {}", m.map.values[i], m.map.unit));
                    }
                });
            }
        }
    });
    cell
}

#[derive(Default)]
pub struct Custom {
    open: bool,
    x: String,
    y: String,
    xvals: String,
    yvals: String,
    error: String,
}
impl App {
    pub fn custom_grid(&mut self, ctx: &egui::Context) {
        let c = &mut self.custom;
        let mut open = c.open;
        egui::Window::new("New measurement grid").open(&mut open).collapsible(false).show(ctx, |ui| {
            for (name, sel, axis) in [("X", &mut c.x, &mut c.xvals), ("Y", &mut c.y, &mut c.yvals)] {
                let old = sel.clone();
                ui.horizontal(|ui| choose(ui, name, &self.log, sel));
                if old != *sel
                    && let Some(ch) = find(&self.log, sel)
                {
                    let (a, b) = ch
                        .samples
                        .iter()
                        .filter_map(Sample::number)
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
                    *axis = if a.is_finite() && a < b {
                        (0..=8).map(|i| (a + (b - a) * i as f64 / 8.).to_string()).collect::<Vec<_>>().join(", ")
                    } else {
                        String::new()
                    };
                }
                let label = ui.label(format!("{name} breakpoints"));
                ui.add(egui::TextEdit::singleline(axis).hint_text("Breakpoints separated by commas").desired_width(445.))
                    .labelled_by(label.id);
            }
            if ui.button("Create grid").clicked() {
                let parse = |s: &str, key: &str| -> Option<Axis> {
                    let ch = find(&self.log, key)?;
                    let axis = Axis {
                        name: ch.name.clone(),
                        unit: ch.unit.clone(),
                        values: s.split(',').map(|v| v.trim().parse()).collect::<Result<Vec<_>, _>>().ok()?,
                    };
                    (axis.valid() && (2..=128).contains(&axis.values.len())).then_some(axis)
                };
                if let (Some(x), Some(y)) = (parse(&c.xvals, &c.x), parse(&c.yvals, &c.y)) {
                    let map = MapSnapshot {
                        key: "grid".into(),
                        name: format!("{} × {}", x.name, y.name),
                        values: vec![0.; x.values.len() * y.values.len()],
                        x,
                        y,
                        ..Default::default()
                    };
                    let mut v = MapView::new(map, false, &self.prefs);
                    v.bind.x = c.x.clone();
                    v.bind.y = c.y.clone();
                    self.maps.push(v);
                    self.active = self.maps.len() - 1;
                    c.open = false;
                    c.error.clear();
                } else {
                    c.error = "Each axis needs 2–128 distinct ascending or descending breakpoints.".into();
                }
            }
            if !c.error.is_empty() {
                ui.colored_label(warning(), &c.error);
            }
        });
        c.open &= open;
    }
}
