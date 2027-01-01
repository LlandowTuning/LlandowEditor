//! Event-aligned pulls. Pin a snapshot before replacing the secondary
//! recording. All times on disk, in the primary trace and marks stay intact.
use super::*;

struct Pull {
    label: String,
    version: String,
    event: Mark,
    data: Series,
    peak: (f64, f64),
    first: f64,
    last: f64,
}

impl Pull {
    fn new(log: &Log, ch: &Channel, event: &Mark, window: (f64, f64), version: &str, scale: (f64, f64)) -> Result<Self, String> {
        let (a, b) = (event.t - window.0, event.t + window.1);
        let samples = clip(ch, a, b);
        if samples.len() > 500_000 {
            return Err("Select a shorter section · 500,000 samples per pull.".into());
        }
        let mut data = Series::default();
        data.update(ch, &log.gaps, a, b, 4096);
        let mut times = data.lines.iter().flatten().map(|p| p.0);
        let first = times.next().ok_or("No valid measurements in the selected section.")?;
        let last = times.next_back().unwrap_or(first);
        let (mul, add) = scale;
        for (_, v) in data.lines.iter_mut().flatten() {
            *v = *v * mul + add;
        }
        data.lo = data.lo * mul + add;
        data.hi = data.hi * mul + add;
        if !data.lo.is_finite() || !data.hi.is_finite() {
            return Err("Converted measurement is outside numeric range.".into());
        }
        // Series preserves each pixel's extrema. The original peak timestamp
        // remains available even when several samples occupy the same pixel.
        let peak = *data.lines.iter().flatten().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        Ok(Self {
            label: format!("{} · {}", log.name, identity(ch)),
            version: version.into(),
            event: event.clone(),
            data,
            peak,
            first,
            last,
        })
    }
}

pub(super) struct Pulls {
    pub(super) open: bool,
    secondary: bool,
    mark: usize,
    channel: Option<usize>,
    before: f64,
    after: f64,
    version: String,
    traces: Vec<Pull>,
    error: String,
}
impl Default for Pulls {
    fn default() -> Self {
        Self {
            open: false,
            secondary: false,
            mark: 0,
            channel: None,
            before: 2.,
            after: 3.,
            version: String::new(),
            traces: vec![],
            error: String::new(),
        }
    }
}
impl Pulls {
    pub(super) fn replaced_b(&mut self) {
        self.mark = 0;
        self.version.clear();
    }

    fn graph(&self, ui: &mut Ui, unit: &str) {
        if self.traces.is_empty() {
            return;
        }
        let (frame, _) = ui.allocate_exact_size(vec2(ui.available_width().max(320.), 218.), Sense::hover());
        let graph = Rect::from_min_max(frame.min + vec2(12., 10.), frame.max - vec2(74., 26.));
        let pen = ui.painter_at(frame);
        let low = self.traces.iter().map(|p| p.data.lo).fold(f64::INFINITY, f64::min);
        let hi = self.traces.iter().map(|p| p.data.hi).fold(f64::NEG_INFINITY, f64::max);
        let x = |t: f64| graph.left() + graph.width() * ((t + self.before) / (self.before + self.after)) as f32;
        let y = |v: f64| if hi > low { graph.bottom() - graph.height() * ((v - low) / (hi - low)) as f32 } else { graph.center().y };
        let font = tick_font(ui);
        for j in 0..=4 {
            let value = low + (hi - low) * j as f64 / 4.;
            pen.hline(graph.x_range(), y(value), grid_stroke());
            pen.text(pos2(graph.right() + 7., y(value)), Align2::LEFT_CENTER, num(value), font.clone(), muted());
        }
        for (t, label, align) in [
            (-self.before, format!("−{} s", num(self.before)), Align2::LEFT_TOP),
            (0., "Event".to_owned(), Align2::CENTER_TOP),
            (self.after, format!("+{} s", num(self.after)), Align2::RIGHT_TOP),
        ] {
            pen.vline(x(t), graph.y_range(), Stroke::new(1., muted()));
            pen.text(pos2(x(t), graph.bottom() + 5.), align, label, font.clone(), muted());
        }
        for (i, trace) in self.traces.iter().enumerate() {
            for line in &trace.data.lines {
                let pts: Vec<_> = line.iter().map(|(t, v)| pos2(x(*t - trace.event.t), y(*v))).collect();
                if pts.len() == 1 {
                    pen.circle_filled(pts[0], 2., paint(i));
                } else {
                    pen.add(egui::Shape::line(pts, Stroke::new(1.6, paint(i))));
                }
            }
            pen.circle_filled(pos2(x(trace.peak.0 - trace.event.t), y(trace.peak.1)), 3., paint(i));
        }
        let spread = self.traces.iter().map(|p| p.peak.1).fold(f64::INFINITY, f64::min);
        ui.strong(format!("Peak spread · {} {} across {} pulls", num(hi - spread), difference_unit(unit), self.traces.len()));
    }
}

impl App {
    pub(super) fn pull_window(&mut self, ctx: &egui::Context) {
        let mut open = self.chart.pulls.open;
        if !open {
            return;
        }
        let mut pulls = std::mem::take(&mut self.chart.pulls);
        if self.compare.is_none() {
            pulls.secondary = false;
        }
        egui::Window::new("Overlay marked pulls").default_width(680.).open(&mut open).vscroll(true).show(ctx, |ui| {
            let has_pins = !pulls.traces.is_empty();
            if !has_pins && pulls.channel.is_none_or(|i| !self.visible.contains(&i)) {
                pulls.channel = self.visible.first().copied();
            }
            ui.horizontal_wrapped(|ui| {
                let was = pulls.secondary;
                ui.selectable_value(&mut pulls.secondary, false, "A");
                if self.compare.is_some() {
                    ui.selectable_value(&mut pulls.secondary, true, "B");
                }
                if was != pulls.secondary {
                    pulls.mark = 0;
                    pulls.version.clear();
                }
                ui.add_enabled_ui(!has_pins, |ui| {
                    let label = ui.label("Channel");
                    egui::ComboBox::from_id_salt("pull-channel")
                        .selected_text(
                            pulls.channel.map(|i| identity(&self.log.channels[i])).unwrap_or_else(|| "Show a trace first".into()),
                        )
                        .show_ui(ui, |ui| {
                            for &i in &self.visible {
                                ui.selectable_value(&mut pulls.channel, Some(i), identity(&self.log.channels[i]));
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
            });
            let Some(i) = pulls.channel else { return };
            let reference = &self.log.channels[i];
            let log = if pulls.secondary { self.compare.as_ref().unwrap() } else { &self.log };
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Align at");
                let mark_label = |m: &Mark| format!("{} · {:.3} s", m.label, m.t);
                egui::ComboBox::from_id_salt("pull-event")
                    .selected_text(log.marks.get(pulls.mark).map(mark_label).unwrap_or_else(|| "Choose mark…".into()))
                    .show_ui(ui, |ui| {
                        for (j, m) in log.marks.iter().enumerate() {
                            ui.selectable_value(&mut pulls.mark, j, mark_label(m));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.add_enabled_ui(!has_pins, |ui| {
                    ui.add(egui::DragValue::new(&mut pulls.before).range(0.01..=600.).speed(0.05).suffix(" s before"));
                    ui.add(egui::DragValue::new(&mut pulls.after).range(0.01..=600.).speed(0.05).suffix(" s after"));
                });
            });
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Calibration version");
                ui.add(egui::TextEdit::singleline(&mut pulls.version).char_limit(96).hint_text("Version label")).labelled_by(label.id);
                let can_pin = log.marks.get(pulls.mark).is_some() && pulls.traces.len() < 10;
                if ui.add_enabled(can_pin, egui::Button::new("Pin pull")).clicked() {
                    pulls.error.clear();
                    let anchor = &log.marks[pulls.mark];
                    let (channel, scale) = if pulls.secondary {
                        let Some(pair) = self.chart.pair(i, reference, log) else {
                            pulls.error = "Choose a compatible B source in the timeline first.".into();
                            return;
                        };
                        (pair.channel, (pair.mul, pair.add))
                    } else {
                        (reference, (1., 0.))
                    };
                    let version = if pulls.version.trim().is_empty() && !pulls.secondary {
                        self.recording.as_ref().and_then(|r| r.project.as_deref()).unwrap_or_else(|| self.derived.version())
                    } else {
                        pulls.version.trim()
                    };
                    match Pull::new(log, channel, anchor, (pulls.before, pulls.after), version, scale) {
                        Ok(trace) => pulls.traces.push(trace),
                        Err(e) => pulls.error = e,
                    }
                }
                if ui.small_button("Clear pulls").clicked() {
                    pulls.traces.clear();
                    pulls.error.clear();
                }
            });
            if log.marks.is_empty() {
                ui.weak("This recording has no marks. Mark an event with F9.");
            }
            if !pulls.error.is_empty() {
                ui.colored_label(warning(), &pulls.error);
            }
            ui.weak("Pin an event per pull. Choose Compare to add another recording. Clear pulls to change the section or channel.");
            pulls.graph(ui, &reference.unit);
            let mut remove = None;
            for (index, p) in pulls.traces.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(paint(index), format!("{} · {}", index + 1, p.label));
                    ui.label(if p.version.is_empty() { "Version unspecified" } else { &p.version });
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
                ui.monospace(format!(
                    "{} @ {:.3} s   ·   {:.3}–{:.3} s   ·   peak {} {} @ {:.3} s ({:+.3} s)",
                    p.event.label,
                    p.event.t,
                    p.first,
                    p.last,
                    num(p.peak.1),
                    reference.unit,
                    p.peak.0,
                    p.peak.0 - p.event.t
                ));
            }
            if let Some(index) = remove {
                pulls.traces.remove(index);
            }
        });
        pulls.open = open;
        self.chart.pulls = pulls;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_anchored_sections_keep_their_raw_times_and_exclude_gaps() {
        let mut pulls = Pulls::default();
        for (t, peak) in [(2., 3.), (6., 5.), (12., 4.)] {
            let log = Log { gaps: vec![Gap { start: t + 0.2, end: t + 0.5, ..Default::default() }], ..Default::default() };
            let c = Channel {
                samples: vec![numeric(t, 1.), numeric(t + 0.1, peak), numeric(t + 0.3, 200.), numeric(t + 0.6, 2.)],
                ..Default::default()
            };
            let mark = Mark { t, label: "Start".into() };
            let p = Pull::new(&log, &c, &mark, (0.5, 0.75), "setup", (100., 0.)).unwrap();
            assert_eq!(p.peak, (t + 0.1, peak * 100.));
            assert_eq!(p.data.lines.len(), 2);
            assert!((p.peak.0 - p.event.t - 0.1).abs() < 1e-10);
            assert_eq!(p.version, "setup");
            pulls.traces.push(p);
        }
        pulls.replaced_b();
        assert_eq!(pulls.traces.len(), 3);
        assert_eq!(pulls.traces[1].data.hi - pulls.traces[0].data.hi, 200.);
    }
}
