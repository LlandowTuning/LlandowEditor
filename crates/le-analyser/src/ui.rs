use super::*;
use egui::{Color32, FontId, Frame, Margin, RichText, Ui, vec2};
use le_ui::theme::{self, pal};

pub fn accent() -> Color32 {
    pal().accent
}
pub fn warning() -> Color32 {
    pal().warning()
}
pub fn muted() -> Color32 {
    pal().muted
}
pub fn paint(i: usize) -> Color32 {
    let rgb = match theme::kind() {
        ThemeKind::Light => [
            [15, 108, 189],
            [5, 122, 89],
            [168, 78, 0],
            [119, 61, 167],
            [180, 28, 73],
            [66, 112, 19],
            [19, 106, 126],
            [135, 100, 0],
            [75, 78, 177],
            [63, 63, 63],
        ],
        ThemeKind::Dark => [
            [96, 205, 255],
            [99, 220, 171],
            [255, 189, 96],
            [219, 163, 255],
            [255, 139, 165],
            [186, 220, 117],
            [165, 206, 244],
            [251, 212, 113],
            [196, 166, 250],
            [235, 235, 235],
        ],
        ThemeKind::HighContrast => [
            [255, 255, 0],
            [26, 235, 255],
            [255, 172, 87],
            [255, 159, 255],
            [255, 138, 138],
            [135, 255, 128],
            [141, 193, 255],
            [255, 239, 146],
            [221, 199, 255],
            [255, 255, 255],
        ],
    }[i % 10];
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}
pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    if v.abs() >= 1e6 || v.abs() > 0. && v.abs() < 0.001 {
        return format!("{v:.2e}");
    }
    format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_owned()
}
pub fn style(ctx: &egui::Context) {
    // Tests get the built-in fonts alone, so they prove the same on every
    // system. The picture tests keep the Windows fonts, to show what a user sees.
    if cfg!(all(test, not(feature = "render-tests"))) {
        theme::apply_built_in_fonts(ctx);
    } else {
        theme::apply(ctx);
    }
}
fn primary(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).strong().color(pal().on_accent)).fill(accent()))
}
fn frame() -> Frame {
    Frame::new().fill(pal().face).inner_margin(Margin::symmetric(10, 6))
}
impl App {
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.apply_appearance(&ctx);
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf())) {
            self.open(path, None, false, Default::default());
        }
        if ctx.memory(|m| m.focused().is_none()) {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::O)) {
                self.pick(false, false);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
                self.apply_transport(Transport::Toggle);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F9)) {
                self.mark();
            }
        }
        if self.ribbon(ui) {
            return;
        }
        egui::Panel::bottom("status").frame(Frame::new().fill(pal().face).inner_margin(Margin::symmetric(14, 5))).resizable(false).show(
            ui,
            |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("Session details").clicked() {
                        self.details = true;
                    }
                    if self.pending.is_some() {
                        ui.spinner();
                    }
                    if self.live.rec.is_some() {
                        ui.colored_label(warning(), "● REC");
                    }
                    if self.log.dropped > 0 {
                        ui.colored_label(warning(), format!("{} dropped", self.log.dropped));
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(&self.status).color(if self.status.contains("failed") || self.status.contains("stopped") {
                                warning()
                            } else {
                                muted()
                            }),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.status);
                });
            },
        );
        let empty = self.log.channels.is_empty();
        if !empty {
            egui::Panel::bottom("transport").resizable(false).frame(frame()).show(ui, |ui| self.transport(ui));
            egui::Panel::left("channels")
                .default_size(273.)
                .min_size(215.)
                .max_size(430.)
                .resizable(true)
                .frame(frame())
                .show(ui, |ui| self.channels(ui));
        }
        egui::CentralPanel::default().frame(Frame::new().fill(pal().surface).inner_margin(9)).show(ui, |ui| {
            if empty {
                self.welcome(ui);
                return;
            }
            if let Some(label) = self.recording.as_ref().and_then(|r| r.project.as_deref()) {
                ui.add(egui::Label::new(egui::RichText::new(format!("Tested against · {label}")).color(accent())).truncate())
                    .on_hover_text(label);
            }
            if !self.live.sources.is_empty() {
                ui.colored_label(
                    if self.following { accent() } else { warning() },
                    if self.following { "LIVE" } else { "Reviewing buffer" },
                );
            }
            if let Some(c) = &self.compare {
                let mut remove = false;
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(muted(), format!("B  - - -   {}", c.name));
                    ui.label("Time offset");
                    ui.add(egui::DragValue::new(&mut self.offset).speed(0.01).suffix(" s"));
                    if ui.small_button("Align first marks").clicked() {
                        if let Some((a, b)) = self.log.marks.first().zip(c.marks.first()) {
                            self.offset = a.t - b.t
                        } else {
                            self.status = "Both sessions need a mark".into()
                        }
                    }
                    if ui.small_button("Remove B").clicked() {
                        remove = true
                    }
                });
                if remove {
                    self.clear_compare();
                }
            }
            match self.view {
                View::Timeline => self.timeline(ui, ui.available_height()),
                View::Map => {
                    if ui.available_height() > 355. {
                        self.timeline(ui, (ui.available_height() * 0.26).min(210.));
                        ui.separator();
                    }
                    self.map_view(ui);
                }
                View::Scatter => self.scatter(ui),
                View::Stats => self.stats(ui),
                View::Gauges => self.gauge_view(ui),
            }
        });
        self.network_ui(&ctx);
        self.import_dialog(&ctx);
        self.custom_grid(&ctx);
        self.math_dialog(&ctx);
        self.export_dialog(&ctx);
        self.dyno_dialog(&ctx);
        self.session_details(&ctx);
    }
    fn welcome(&mut self, ui: &mut Ui) {
        let live = !self.live.sources.is_empty();
        ui.add_space((ui.available_height() * 0.19).max(5.));
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(if live { "LTN   /   STREAMS" } else { "TELEMETRY   /   WORKSPACE" }).color(accent()).strong().size(13.),
            );
            ui.label(RichText::new(if live { "Waiting for measurements" } else { "Explore a recording or start live" }).strong().size(29.));
            ui.add_space(5.);
            if live {
                for s in &self.live.sources {
                    ui.label(format!("{}   ·   {}", s.endpoint, s.status));
                }
                if ui.button("Manage connections").clicked() {
                    self.network = true
                }
            } else {
                ui.colored_label(muted(), "Drop a log here, or connect to LT Nexus Datalog on a trusted network.");
                ui.add_space(26.);
                ui.allocate_ui_with_layout(vec2(510., 52.), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    for (i, label) in ["Open a recording", "Connect via LTN", "Try example data"].into_iter().enumerate() {
                        if ui
                            .add_sized(
                                [160., 46.],
                                egui::Button::new(RichText::new(label).size(14.).color(if i == 0 { pal().on_accent } else { pal().ink }))
                                    .fill(if i == 0 { accent() } else { pal().face }),
                            )
                            .clicked()
                        {
                            match i {
                                0 => self.pick(false, false),
                                1 => self.network = true,
                                _ => self.example(),
                            }
                        }
                    }
                });
                ui.add_space(20.);
                ui.colored_label(muted(), "Datalog  ·  CSV and TSV  ·  MSL and MLG  ·  MDF and MF4  ·  MaxxECU  ·  LTN capture");
                if !self.maps.is_empty() {
                    ui.colored_label(accent(), format!("{} editor maps ready for channel assignment", self.maps.len()));
                }
            }
        });
    }
    pub fn mark(&mut self) {
        if self.log.channels.is_empty() {
            return;
        }
        let t = self.cursor;
        let label = format!("{} {}", self.save_mark, self.log.marks.len() + 1);
        if let Some(rec) = &mut self.live.rec {
            rec.mark(t, &label);
        }
        let log = Arc::make_mut(&mut self.log);
        let i = log.marks.partition_point(|m| m.t <= t);
        log.marks.insert(i, Mark { t, label });
        self.status = "Mark added to this session".into();
    }
    fn transport(&mut self, ui: &mut Ui) {
        let end = self.end();
        let position = ui
            .horizontal_wrapped(|ui| {
                if primary(ui, if self.playing || self.following { "Pause" } else { "Play" }).on_hover_text("Space").clicked() {
                    self.apply_transport(Transport::Toggle);
                }
                if !self.live.sources.is_empty() && ui.button("Go live").clicked() {
                    self.apply_transport(Transport::Live);
                }
                if ui.button("|<").on_hover_text("Start").clicked() {
                    self.seek(0.);
                }
                let speed = ui.label("Speed");
                egui::ComboBox::from_id_salt("speed")
                    .width(57.)
                    .selected_text(format!("{}×", self.speed))
                    .show_ui(ui, |ui| {
                        for v in [0.25, 0.5, 1., 2., 4., 8.] {
                            ui.selectable_value(&mut self.speed, v, format!("{v}×"));
                        }
                    })
                    .response
                    .labelled_by(speed.id);
                let position = ui.monospace(format!("{:>8.3}  /  {:.2} s", self.cursor, end));
                ui.separator();
                if ui.button("−").on_hover_text("Zoom out").clicked() {
                    self.span = if self.span * 2. >= end { 0. } else { self.span * 2. }
                }
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    self.span = (if self.span == 0. { end } else { self.span } * 0.5).max(0.2);
                }
                if ui.button("Fit").clicked() {
                    self.span = 0.;
                }
                ui.separator();
                if ui.button("Mark  F9").clicked() {
                    self.mark();
                }
                if ui.button(format!("Marks ({})", self.log.marks.len())).clicked() {
                    self.show_marks = true;
                }
                if ui.button("Previous").clicked() {
                    self.apply_transport(Transport::Previous);
                }
                if ui.button("Next").clicked() {
                    self.apply_transport(Transport::Next);
                }
                position.id
            })
            .inner;
        let mut t = self.cursor;
        ui.spacing_mut().slider_width = ui.available_width();
        if ui
            .add(
                egui::Slider::new(&mut t, 0.0..=end)
                    .show_value(false)
                    // Rounding the clock on redraw would appear to be a user seek
                    // and immediately stop both playback and live following.
                    .clamping(egui::SliderClamping::Edits)
                    .max_decimals(4),
            )
            .labelled_by(position)
            .changed()
        {
            self.seek(t);
        }
    }
    fn channels(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(format!("Channels   {}", self.log.channels.len()));
            if ui.small_button("Clear").clicked() {
                self.visible.clear();
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(f32::INFINITY).hint_text("Find name, unit or source"));
        ui.collapsing("Saved layouts", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.layout).desired_width(156.).hint_text("Layout name"));
            if ui.button("Save visible channels").clicked() && !self.layout.trim().is_empty() {
                self.prefs
                    .layouts
                    .insert(self.layout.clone(), self.visible.iter().map(|&i| layouts::Trace::from(&self.log.channels[i])).collect());
                self.status = self.prefs.save().err().unwrap_or_else(|| "Layout saved".into());
            }
            for (label, ids) in &self.prefs.layouts {
                if ui.button(label).clicked() {
                    self.derived.restore(ids, &self.prefs, Arc::make_mut(&mut self.log));
                    self.pending_layout = Some(layouts::Resolve::new(label, ids, &self.log));
                }
            }
        });
        self.resolve_layout(ui.ctx());
        let search = self.filter.trim().to_lowercase();
        let rows: Vec<usize> = self
            .log
            .channels
            .iter()
            .enumerate()
            .filter(|(_, c)| search.is_empty() || [&c.id, &c.name, &c.source, &c.unit].iter().any(|s| s.to_lowercase().contains(&search)))
            .map(|(i, _)| i)
            .collect();
        ui.label(RichText::new(format!("{} selected  ·  first 10 plotted", self.visible.len())).size(12.).color(muted()));
        let mut toggle = None;
        let mut promote = None;
        let body = egui::TextStyle::Body.resolve(ui.style()).size;
        let line = (body * 1.45).max(20.);
        let height = 2. * line + 10.;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, height, rows.len(), |ui, range| {
            for &i in &rows[range] {
                let c = &self.log.channels[i];
                let order = self.visible.iter().position(|&j| j == i);
                let active = order.is_some();
                let color = order.map_or(muted(), paint);
                let val = c.sample_at(self.cursor, &self.log.gaps);
                let text = match val {
                    Some(s) if s.quality == Quality::Error => "Error".into(),
                    Some(s) if s.quality == Quality::Good => s
                        .number()
                        .map(|v| c.states.iter().find(|(k, _)| *k == v).map_or_else(|| num(v), |(_, s)| s.clone()))
                        .or_else(|| s.text.clone())
                        .unwrap_or_else(|| "—".into()),
                    _ => "—".into(),
                };
                let source = self.live.labels.get(&c.source).unwrap_or(&c.source);
                let tip = format!(
                    "{}\n{source}   {}\n{}   ·   {} observations\nClick to select. Right-click to plot first.",
                    c.name,
                    c.source,
                    c.id,
                    c.samples.len()
                );
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, active, format!("{} · {} · {} {}", c.name, source, text, c.unit))
                });
                let p = ui.painter_at(rect);
                if resp.hovered() || active {
                    p.rect_filled(rect, 4., if resp.hovered() { pal().hover_flat } else { pal().checked });
                }
                p.rect_filled(egui::Rect::from_min_size(rect.min, vec2(3., height)), 1., if active { color } else { pal().surface });
                p.text(
                    rect.min + vec2(10., 6.),
                    egui::Align2::LEFT_TOP,
                    format!("{}{}", if c.priority.is_some() { "* " } else { "" }, c.name),
                    FontId::proportional(body),
                    if active { pal().ink } else { muted() },
                );
                p.text(
                    rect.min + vec2(10., line + 6.),
                    egui::Align2::LEFT_TOP,
                    format!("{text}  {}", c.unit),
                    FontId::monospace(body * 0.96),
                    color,
                );
                if let Some(other) = &self.compare
                    && let Some(b) = self.chart.pair(i, c, other)
                    && let Some(v) = b.at(self.cursor - self.offset, &other.gaps)
                {
                    p.text(
                        rect.right_bottom() - vec2(6., 8.),
                        egui::Align2::RIGHT_BOTTOM,
                        format!("B {}", num(v)),
                        FontId::monospace(12.),
                        muted(),
                    );
                } else if let Some(n) = order {
                    p.text(
                        rect.right_bottom() - vec2(6., 8.),
                        egui::Align2::RIGHT_BOTTOM,
                        format!("#{}", n + 1),
                        FontId::monospace(11.),
                        muted(),
                    );
                }
                if resp.clicked() {
                    toggle = Some(i)
                }
                if resp.secondary_clicked() {
                    promote = Some(i)
                }
                resp.on_hover_text(tip);
            }
        });
        if let Some(i) = toggle {
            if self.visible.contains(&i) { self.visible.retain(|j| *j != i) } else { self.visible.push(i) }
        }
        if let Some(i) = promote {
            self.visible.retain(|j| *j != i);
            self.visible.insert(0, i);
        }
    }
    fn session_details(&mut self, ctx: &egui::Context) {
        egui::Window::new("Session details").open(&mut self.details).default_width(500.).show(ctx, |ui| {
            ui.heading(&self.log.name);
            if let Some(label) = self.recording.as_ref().and_then(|r| r.project.as_deref()) {
                ui.label(format!("Tested against · {label}"));
            }
            ui.label(&self.status);
            ui.label(format!(
                "{}  ·  {} readings  ·  {} dropped",
                self.log.format,
                self.log.channels.iter().map(|c| c.samples.len()).sum::<usize>(),
                self.log.dropped
            ));
            egui::ScrollArea::vertical().max_height(395.).show(ui, |ui| {
                for msg in &self.log.warnings {
                    ui.colored_label(warning(), msg);
                }
                for g in &self.log.gaps {
                    ui.label(format!("{:.3} – {:.3} s    {}", g.start, g.end, g.reason));
                }
                for c in &self.log.channels {
                    ui.label(format!("{}   ·   {}   ·   {}   ·   {}", c.source, c.id, c.name, c.unit));
                }
            });
        });
        let mut t = None;
        egui::Window::new("Session marks").open(&mut self.show_marks).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("New mark label");
                ui.text_edit_singleline(&mut self.save_mark);
            });
            egui::ScrollArea::vertical().max_height(380.).show(ui, |ui| {
                for m in &self.log.marks {
                    if ui.button(format!("{:8.3} s    {}", m.t, m.label)).clicked() {
                        t = Some(m.t);
                    }
                }
            });
        });
        if let Some(t) = t {
            self.seek(t);
        }
    }
}
