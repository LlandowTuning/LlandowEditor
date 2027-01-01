//! Pinned measurements share the timeline clock and the existing LTN subscription.
use super::*;
use crate::ui::{accent, muted, warning};
use egui::{Align2, FontId, Stroke, Ui, vec2};

const MAX_GAUGES: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Gauge {
    source: String,
    id: String,
    unit: String,
    name: String,
    low: f64,
    high: f64,
}

#[derive(Default)]
pub(super) struct Dashboard {
    pins: Vec<Gauge>,
    name: String,
}

impl Gauge {
    fn new(ch: &Channel) -> Self {
        let (a, b) = ch.samples.iter().filter_map(Sample::number).fold((0_f64, 0_f64), |(a, b), v| (a.min(v), b.max(v)));
        let (low, high) = if a == b { (0., 100.) } else { (a, b) };
        Self { source: ch.source.clone(), id: ch.id.clone(), name: ch.name.clone(), unit: ch.unit.clone(), low, high }
    }
    fn matches(&self, ch: &Channel) -> bool {
        self.id == ch.id && self.source == ch.source && self.unit == ch.unit
    }
    fn channel<'a>(&self, log: &'a Log) -> Result<&'a Channel, &'static str> {
        let mut channels = log.channels.iter().filter(|c| self.matches(c));
        let ch = channels.next().ok_or("Channel unavailable")?;
        if channels.next().is_some() { Err("Ambiguous channel") } else { Ok(ch) }
    }
    fn reading(&self, log: &Log, t: f64) -> Result<f64, &'static str> {
        let ch = self.channel(log)?;
        let sample = &ch.samples[ch.index_at(t).ok_or("Waiting for samples")?];
        if intersects(&log.gaps, sample.t, t) {
            return Err("Signal gap");
        }
        if t - sample.t > ch.max_age() {
            return Err("Stale");
        }
        sample.number().ok_or("Invalid reading")
    }
    fn valid(&self) -> bool {
        self.low < self.high && (self.high - self.low).is_finite()
    }

    fn show(&mut self, ui: &mut Ui, log: &Log, t: f64) -> bool {
        let mut remove = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                remove = ui.small_button("Unpin").clicked();
                ui.add(egui::Label::new(egui::RichText::new(&self.name).strong()).truncate()).on_hover_text(&self.name);
            });
            ui.add(egui::Label::new(format!("{} / {}", self.source, self.id)).truncate());
            let reading = if self.valid() { self.reading(log, t) } else { Err("Check range") };
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 127.), egui::Sense::hover());
            let p = ui.painter_at(rect);
            let centre = rect.center_bottom() - vec2(0., 35.);
            let radius = 77_f32.min(rect.width() * 0.44);
            let at = |fraction: f32, radius: f32| {
                let a = std::f32::consts::PI * (1. + fraction);
                centre + vec2(a.cos(), a.sin()) * radius
            };
            let fraction = reading.ok().map(|v| ((v - self.low) / (self.high - self.low)) as f32);
            let colour = if fraction.is_some_and(|v| (0.0..=1.0).contains(&v)) { accent() } else { warning() };
            for i in 0..=50 {
                let f = i as f32 / 50.;
                let ink = if fraction.is_some_and(|v| f <= v) { colour } else { muted().gamma_multiply(0.48) };
                p.line_segment([at(f, radius), at(f, radius - if i % 5 == 0 { 12. } else { 7. })], Stroke::new(2., ink));
            }
            if let Some(f) = fraction {
                p.circle_filled(at(f.clamp(0., 1.), radius + 4.), 4., colour);
            }
            let value = reading.map_or_else(|reason| reason.to_string(), |v| format!("{v:.2}"));
            let size = if value.chars().count() > 9 { 14. } else { 22. };
            p.text(centre - vec2(0., 20.), Align2::CENTER_CENTER, &value, FontId::monospace(size), colour);
            let unit = if fraction.is_some_and(|f| !(0.0..=1.0).contains(&f)) {
                format!("{} · outside range", self.unit)
            } else {
                self.unit.clone()
            };
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{} · {value} {unit}", self.name)));
            p.text(centre + vec2(0., 9.), Align2::CENTER_CENTER, unit, FontId::proportional(14.), ui.visuals().text_color());
            ui.horizontal_wrapped(|ui| {
                let speed = ((self.high - self.low).abs() / 200.).max(0.001);
                let low = ui.label("Min");
                ui.add(egui::DragValue::new(&mut self.low).speed(speed)).labelled_by(low.id);
                let high = ui.label("Max");
                ui.add(egui::DragValue::new(&mut self.high).speed(speed)).labelled_by(high.id);
            });
        });
        remove
    }
}

impl Dashboard {
    pub(super) fn required(&self, log: &Log) -> impl Iterator<Item = String> {
        self.pins.iter().filter_map(move |g| g.channel(log).ok().map(Channel::key))
    }
    fn pin(&mut self, ch: &Channel) {
        if self.pins.len() < MAX_GAUGES && !self.pins.iter().any(|g| g.matches(ch)) {
            self.pins.push(Gauge::new(ch));
        }
    }
}

impl App {
    pub(super) fn gauge_view(&mut self, ui: &mut Ui) {
        // Age live values even if all publishers stop updating together.
        let t = if self.following && !self.live.sources.is_empty() { self.live.now().max(self.cursor) } else { self.cursor };
        let dash = &mut self.gauges;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(dash.pins.len() < MAX_GAUGES, |ui| {
                ui.menu_button("Pin channel", |ui| {
                    egui::ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                        for ch in &self.log.channels {
                            let label = format!("{}   {}   ·   {} / {}", ch.name, ch.unit, ch.source, ch.id);
                            if ui.add_enabled(!dash.pins.iter().any(|g| g.matches(ch)), egui::Button::new(label)).clicked() {
                                dash.pin(ch);
                                ui.close();
                            }
                        }
                    });
                });
                if ui.button("Pin selected").clicked() {
                    for &i in &self.visible {
                        if let Some(c) = self.log.channels.get(i) {
                            dash.pin(c);
                        }
                    }
                }
            });
            ui.add(egui::TextEdit::singleline(&mut dash.name).hint_text("Gauge layout name").desired_width(140.));
            let name = dash.name.trim();
            let can_save = !name.is_empty() && !dash.pins.is_empty() && dash.pins.iter().all(Gauge::valid);
            let label = if self.prefs.gauge_layouts.contains_key(name) { "Update layout" } else { "Save layout" };
            if ui.add_enabled(can_save, egui::Button::new(label)).clicked() {
                self.prefs.gauge_layouts.insert(name.to_owned(), dash.pins.clone());
                self.status = self.prefs.save().err().unwrap_or_else(|| format!("Saved gauge layout {name}"));
            }
            ui.menu_button("Load layout", |ui| {
                if self.prefs.gauge_layouts.is_empty() {
                    ui.weak("No saved gauge layouts");
                }
                for (name, pins) in &self.prefs.gauge_layouts {
                    if ui.button(name).clicked() {
                        dash.name = name.clone();
                        dash.pins = pins.iter().take(MAX_GAUGES).cloned().collect();
                        ui.close();
                    }
                }
            });
        });
        if dash.pins.is_empty() {
            ui.label(format!("Pin up to {MAX_GAUGES} channels. Adjust each range with Min and Max."));
        }
        let count = ((ui.available_width() / 250.) as usize).clamp(1, 4);
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut remove = None;
            for (row, gauges) in dash.pins.chunks_mut(count).enumerate() {
                ui.columns(count, |columns| {
                    for (col, (g, ui)) in gauges.iter_mut().zip(columns).enumerate() {
                        if g.show(ui, &self.log, t) {
                            remove = Some(row * count + col);
                        }
                    }
                });
                ui.add_space(6.);
            }
            if let Some(i) = remove {
                dash.pins.remove(i);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn a_saved_layout_tracks_source_and_unit_and_never_holds_stale_values() {
        let (mut log, _) = demo::example();
        let mut dash = Dashboard::default();
        let c = &log.channels[0];
        dash.pin(c);
        dash.pin(c);
        assert_eq!(dash.pins.len(), 1);
        dash.pins[0].high = 6000.;
        let mut prefs = Preferences::default();
        prefs.gauge_layouts.insert("Run".into(), dash.pins.clone());
        let prefs: Preferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        let pins = &prefs.gauge_layouts["Run"];
        assert_eq!(pins, &dash.pins);
        assert_eq!(dash.required(&log).collect::<Vec<_>>(), [c.key()]);
        let g = &pins[0];
        assert_eq!(g.reading(&log, 6.), Ok(c.at(6., &log.gaps).unwrap()));
        assert_eq!(g.reading(&log, 10.), Err("Signal gap"));
        assert_eq!(g.reading(&log, 26.), Err("Stale"));
        log.channels[0].source = "Another source".into();
        assert_eq!(g.reading(&log, 6.), Err("Channel unavailable"));
        log.channels[0].source = g.source.clone();
        log.channels[0].unit = "%".into();
        assert!(dash.required(&log).next().is_none());
    }

    #[test]
    fn pinning_a_replay_channel_preserves_the_playhead() {
        let mut app = App::isolated(None);
        app.example();
        app.visible = vec![0];
        let mut h = crate::test_harness()
            .with_size([1340., 835.])
            .with_context_setup(ui::style)
            .build_ui_state(|ui, app: &mut App| app.draw(ui), app);
        h.run();
        h.get_by_label("Gauges").click();
        h.run();
        h.get_by_label("Pin selected").click();
        h.run();
        assert_eq!(h.state().gauges.pins.len(), 1);
        assert_eq!(h.state().cursor, 6.);
        h.state_mut().seek(10.);
        h.run();
        h.get_by_label("Engine speed · Signal gap rpm");
        h.get_by_label("Unpin").click();
        h.run();
        assert!(h.state().gauges.pins.is_empty());
        assert_eq!(h.state().cursor, 10.);
    }
}
