//! A frozen primary lane owns the visible samples. It never pins the live
//! log, changes subscriptions, pauses replay or enters the recording path.
use super::*;

pub(super) struct Frozen {
    data: Series,
    label: String,
    cursor: f64,
    start: f64,
    end: f64,
    // Preserve full-resolution hover, including expiry and invalid readings.
    values: Vec<(f64, Option<f64>)>,
    gaps: Vec<Gap>,
    age: f64,
}

impl Frozen {
    fn snapshot(c: &Channel, gaps: &[Gap], window: (f64, f64), cursor: f64) -> Result<Self, String> {
        let (start, end) = window;
        let samples = clip(c, start, end);
        if samples.len() > 250_000 {
            return Err("Zoom in to freeze this trace · maximum 250,000 samples per lane.".into());
        }
        let mut data = Series::default();
        data.update(c, gaps, start, end, 4096);
        if !data.lo.is_finite() {
            return Err("No valid samples in this lane.".into());
        }
        let values = samples.iter().map(|s| (s.t, s.number())).collect();
        let gaps = gaps
            .iter()
            .filter(|g| g.start <= end && g.end >= start)
            .map(|g| Gap { start: g.start, end: g.end, ..Default::default() })
            .collect();
        Ok(Self { data, label: format!("{} [{}]", c.name, c.unit), cursor, start, end, values, gaps, age: c.max_age() })
    }
    fn at(&self, t: f64) -> Option<f64> {
        let (stamp, v) = self.values[self.values.partition_point(|(time, _)| *time <= t).checked_sub(1)?];
        if t - stamp > self.age || intersects(&self.gaps, stamp, t) {
            return None;
        }
        v
    }
    pub(super) fn paint(&self, ui: &Ui, rect: Rect, color: Color32, mouse: Option<Pos2>) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0., ui.visuals().panel_fill);
        let x = |t: f64| rect.left() + ((t - self.start) / (self.end - self.start)) as f32 * rect.width();
        let top = rect.top() + if rect.height() >= 44. { 20. } else { 3. };
        let height = (rect.bottom() - top - 3.).max(1.);
        let y = |v: f64| {
            if self.data.lo == self.data.hi {
                top + height * 0.5
            } else {
                top + height * ((self.data.hi - v) / (self.data.hi - self.data.lo)) as f32
            }
        };
        for line in &self.data.lines {
            let pts: Vec<_> = line.iter().map(|(t, v)| pos2(x(*t), y(*v))).collect();
            if pts.len() == 1 {
                p.circle_filled(pts[0], 2., color);
            } else {
                p.add(egui::Shape::line(pts, Stroke::new(1.6, color)));
            }
        }
        let t = mouse
            .filter(|m| rect.contains(*m))
            .map_or(self.cursor, |m| self.start + ((m.x - rect.left()) / rect.width()) as f64 * (self.end - self.start));
        let value = self.at(t);
        if let Some(v) = value {
            p.circle_filled(pos2(x(t), y(v)), 3., warning());
        }
        p.vline(x(t), rect.y_range(), Stroke::new(1., warning()));
        let text =
            format!("Frozen   {:.3}–{:.3} s  ·  {}   {} @ {t:.3} s", self.start, self.end, self.label, value.map_or("—".into(), num));
        let pos = rect.min + vec2(4., 2.);
        let galley = p.layout_no_wrap(text, tick_font(ui), warning());
        p.rect_filled(Rect::from_min_size(pos, galley.size()), 0., ui.visuals().panel_fill);
        p.galley(pos, galley, warning());
    }
}

impl App {
    pub(super) fn freeze_menu(&mut self, ui: &mut Ui) {
        let window = self.range();
        let n = self.chart.frozen.len();
        let text = if n > 0 { format!("Frozen lanes · {n}") } else { "Freeze lane".to_owned() };
        ui.menu_button(text, |ui| {
            ui.weak("Inspect the current A trace. Recording continues.");
            for &id in self.visible.iter().take(10) {
                let c = &self.log.channels[id];
                let name = identity(c);
                if self.chart.frozen.contains_key(&id) {
                    if ui.button(format!("Resume {name}")).clicked() {
                        self.chart.frozen.remove(&id);
                        ui.close();
                    }
                } else if ui.add_enabled(n < 10, egui::Button::new(format!("Freeze {name}"))).clicked() {
                    match Frozen::snapshot(c, &self.log.gaps, window, self.cursor) {
                        Ok(snapshot) => {
                            self.chart.frozen.insert(id, snapshot);
                            self.chart.cache.remove(&(false, id));
                            self.chart.overlay = false;
                        }
                        Err(msg) => self.status = msg,
                    }
                    ui.close();
                }
            }
            if n > 0 && ui.button("Resume all lanes").clicked() {
                self.chart.frozen.clear();
                ui.close();
            }
        });
        if n > 0 && self.chart.overlay && self.visible.len() > 1 {
            ui.weak("Switch to Lanes to inspect frozen traces.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trimming_a_live_lane_does_not_change_a_frozen_value_or_gap() {
        let mut c = Channel {
            unit: "rpm".into(),
            samples: vec![numeric(10., 1000.), numeric(10.2, 1200.), numeric(10.4, 1300.)],
            ..Default::default()
        };
        let snap = Frozen::snapshot(&c, &[Gap { start: 10.05, end: 10.15, ..Default::default() }], (10., 10.5), 10.2).unwrap();
        c.samples.clear();
        c.samples.push(numeric(600., 2200.));
        assert_eq!(snap.at(10.2), Some(1200.));
        assert_eq!(snap.at(10.07), None);
        assert_eq!(snap.data.hi, 1300.);
        assert_eq!(c.at(600., &[]), Some(2200.));
    }
}
