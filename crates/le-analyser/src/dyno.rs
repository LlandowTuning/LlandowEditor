//! Offline fixed-gear, level-road estimate. These are calculated curves, not
//! dynamometer observations. Never mix the two into the recording's channels.
use super::*;
use crate::ui::{muted, paint, warning};
use egui::{Align2, FontId, Stroke, Ui, pos2, vec2};

#[derive(PartialEq, Clone)]
struct Vehicle {
    mass: f64,
    ratio: f64,
    circumference: f64,
    loss: f64,
    rolling: f64,
    drag_area: f64,
    window: f64,
}

impl Default for Vehicle {
    fn default() -> Self {
        Self { mass: 1500., ratio: 4., circumference: 2., loss: 12., rolling: 0.012, drag_area: 0.65, window: 0.5 }
    }
}

#[derive(PartialEq, Clone)]
struct Run {
    speed: Option<usize>,
    rpm: Option<usize>,
    gear: Option<usize>,
    start: f64,
    end: f64,
}

fn unique(log: &Log, predicate: impl Fn(&Channel) -> bool) -> Option<usize> {
    let mut indices = log.channels.iter().enumerate().filter(|(_, c)| predicate(c));
    let (i, _) = indices.next()?;
    indices.next().is_none().then_some(i)
}

impl Run {
    fn new(log: &Log, (start, end): (f64, f64)) -> Self {
        Self {
            speed: unique(log, |c| conversion(&c.unit, "m/s").is_some()),
            rpm: unique(log, |c| conversion(&c.unit, "rpm").is_some()),
            gear: unique(log, |c| c.id.eq_ignore_ascii_case("gear") || c.name.eq_ignore_ascii_case("gear")),
            start,
            end,
        }
    }

    fn controls(&mut self, ui: &mut Ui, log: &Log) {
        for (title, key, unit) in
            [("Road speed", &mut self.speed, "m/s"), ("Engine speed", &mut self.rpm, "rpm"), ("Gear", &mut self.gear, "")]
        {
            ui.horizontal(|ui| {
                let label = ui.label(title);
                let channel = |i: usize| {
                    let c = &log.channels[i];
                    format!("#{} {} / {} · {} [{}]", i + 1, c.source, c.id, c.name, c.unit)
                };
                let empty = if unit.is_empty() { "Check ratio only" } else { "Choose channel…" };
                egui::ComboBox::from_id_salt(title)
                    .width(210.)
                    .selected_text(key.map_or_else(|| empty.to_owned(), channel))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(key, None, empty);
                        for (i, ch) in log.channels.iter().enumerate() {
                            if unit.is_empty() || conversion(&ch.unit, unit).is_some() {
                                ui.selectable_value(key, Some(i), channel(i));
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
        }
        wide_export::interval(ui, log, &mut self.start, &mut self.end);
    }

    fn estimate(&self, log: &Log, v: &Vehicle) -> Result<Vec<PointEstimate>, &'static str> {
        let (start, end) = (self.start, self.end);
        if !start.is_finite() || !end.is_finite() || end <= start || intersects(&log.gaps, start, end) {
            return Err("Choose a continuous interval without recording gaps.");
        }
        if ![v.mass, v.ratio, v.circumference, v.window].iter().all(|n| n.is_finite() && *n > 0.)
            || !(0.0..100.).contains(&v.loss)
            || !(0.0..=1.).contains(&v.rolling)
            || !(0.0..=20.).contains(&v.drag_area)
        {
            return Err("Check mass, total gearing, tyres, losses and time window.");
        }
        let channel = |slot: Option<usize>| slot.and_then(|i| log.channels.get(i)).ok_or("Select road speed and engine RPM.");
        let speed = channel(self.speed)?;
        let rpm = channel(self.rpm)?;
        let gear = self.gear.map(|slot| channel(Some(slot))).transpose()?;
        let (scale, _) = conversion(&speed.unit, "m/s").ok_or("Road speed needs km/h, mph or m/s.")?;
        conversion(&rpm.unit, "rpm").ok_or("Select a labelled RPM channel.")?;
        let mut observations = Vec::new();
        let mut selected_gear = None;
        for ch in [Some(speed), Some(rpm), gear].into_iter().flatten() {
            let begin = ch.samples.partition_point(|s| s.t < start);
            let finish = ch.samples.partition_point(|s| s.t <= end);
            let samples = &ch.samples[begin..finish];
            if samples.len() < 2
                || samples.first().unwrap().t - start > ch.max_age()
                || end - samples.last().unwrap().t > ch.max_age()
                || samples.windows(2).any(|w| w[1].t - w[0].t > ch.max_age() || w[1].t <= w[0].t)
            {
                return Err("Incomplete interval. Check channel coverage and sample times.");
            }
            for s in samples {
                let value = s.number().ok_or("Invalid or missing observation in the interval.")?;
                if gear.is_some_and(|g| std::ptr::eq(g, ch)) && (value <= 0. || *selected_gear.get_or_insert(value) != value) {
                    return Err("Select a single forward gear without shifts.");
                }
                if std::ptr::eq(speed, ch) {
                    observations.push((s.t, value * scale));
                }
                if !std::ptr::eq(speed, ch) && !std::ptr::eq(rpm, ch) {
                    continue;
                }
                let mps = speed.at(s.t, &log.gaps).ok_or("Missing or stale road speed.")? * scale;
                let rev = rpm.at(s.t, &log.gaps).ok_or("Missing or stale engine speed.")?;
                // At each recorded speed or RPM observation check the fixed
                // overall ratio independently of any logged gear indicator.
                let expected = mps * 60. * v.ratio / v.circumference;
                if mps <= 0. || rev <= 0. || !(0.95..=1.05).contains(&(rev / expected)) {
                    return Err("RPM and road speed disagree by over 5%. Check gearing, tyre size, slip or a gear change.");
                }
            }
        }
        let mut points = Vec::new();
        let mut left = 0;
        for (i, &(t, speed)) in observations.iter().enumerate().skip(1) {
            let (t0, v0) = observations[left];
            if t - t0 + 1e-9 < v.window {
                continue;
            }
            let acceleration = (speed - v0) / (t - t0);
            if acceleration <= 0. {
                return Err("Select a continuous acceleration run.");
            }
            let velocity = (speed + v0) * 0.5;
            let rpm = velocity * 60. * v.ratio / v.circumference;
            let force = v.mass * (acceleration + 9.80665 * v.rolling) + 0.5 * 1.225 * v.drag_area * velocity.powi(2);
            let kw = force * velocity / (1. - v.loss / 100.) / 1000.;
            let nm = kw * 60000. / (std::f64::consts::TAU * rpm);
            if !kw.is_finite() || !nm.is_finite() {
                return Err("Cannot calculate a finite estimate.");
            }
            points.push(PointEstimate { rpm, kw, nm });
            left = i;
        }
        if points.len() < 3 {
            return Err("Use at least three complete acceleration windows.");
        }
        Ok(points)
    }
}

#[derive(Clone, Copy)]
struct PointEstimate {
    rpm: f64,
    kw: f64,
    nm: f64,
}

pub struct Panel {
    vehicle: Vehicle,
    runs: Vec<Run>,
    results: Vec<Result<Vec<PointEstimate>, &'static str>>,
    torque: bool,
}

impl Panel {
    pub fn new(log: &Log, other: Option<&Log>, range: (f64, f64)) -> Self {
        let mut runs = vec![Run::new(log, range)];
        if let Some(b) = other {
            runs.push(Run::new(b, (0., b.duration())));
        }
        Self { vehicle: Vehicle::default(), runs, results: vec![], torque: false }
    }

    fn show(&mut self, ui: &mut Ui, logs: &[&Log]) {
        ui.strong("Estimated engine output from recorded acceleration");
        ui.weak("Calculated only. Assumes level road, still air, air density 1.225 kg/m³ and constant drivetrain loss. Verify the example inputs.");
        let prior = (self.vehicle.clone(), self.runs.clone());
        let v = &mut self.vehicle;
        ui.horizontal_wrapped(|ui| {
            for (label, value, speed, range) in [
                ("Mass kg", &mut v.mass, 1., 1.0..=100000.),
                ("Total ratio", &mut v.ratio, 0.01, 0.1..=100.),
                ("Tyre roll m", &mut v.circumference, 0.005, 0.1..=10.),
                ("Loss %", &mut v.loss, 0.1, 0.0..=90.),
                ("Rolling Crr", &mut v.rolling, 0.001, 0.0..=1.),
                ("Drag CdA m²", &mut v.drag_area, 0.01, 0.0..=20.),
                ("Window s", &mut v.window, 0.05, 0.05..=10.),
            ] {
                let id = ui.label(label);
                ui.add(egui::DragValue::new(value).speed(speed).range(range)).labelled_by(id.id);
            }
        });
        ui.weak("Use the same vehicle and gear in both runs. Ratio includes final drive. The speed/RPM tolerance is ±5%.");
        ui.columns(self.runs.len(), |cols| {
            for (i, ((run, log), ui)) in self.runs.iter_mut().zip(logs).zip(cols).enumerate() {
                ui.colored_label(paint(i), format!("{} · {}", if i == 0 { "A" } else { "B" }, log.name));
                ui.push_id(i, |ui| run.controls(ui, log));
            }
        });
        if prior.0 != self.vehicle || prior.1 != self.runs {
            self.results.clear();
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Estimate curves").clicked() {
                self.results = self.runs.iter().zip(logs).map(|(r, l)| r.estimate(l, &self.vehicle)).collect();
            }
            ui.selectable_value(&mut self.torque, false, "Power · kW");
            ui.selectable_value(&mut self.torque, true, "Torque · N·m");
        });
        let mut valid = vec![];
        for (i, result) in self.results.iter().enumerate() {
            let id = if i == 0 { "A" } else { "B" };
            match result {
                Err(e) => {
                    ui.colored_label(warning(), format!("{id} unavailable · {e}"));
                }
                Ok(points) => {
                    let power = points.iter().max_by(|a, b| a.kw.total_cmp(&b.kw)).unwrap();
                    let torque = points.iter().max_by(|a, b| a.nm.total_cmp(&b.nm)).unwrap();
                    ui.colored_label(
                        paint(i),
                        format!(
                            "{id} estimates · {:.1} kW at {:.0} rpm · {:.1} N·m at {:.0} rpm",
                            power.kw, power.rpm, torque.nm, torque.rpm
                        ),
                    );
                    valid.push((i, points));
                }
            }
        }
        if valid.is_empty() {
            return;
        }
        let y = |p: &PointEstimate| if self.torque { p.nm } else { p.kw };
        let (xmin, xmax, ymax) = valid
            .iter()
            .flat_map(|(_, p)| p.iter())
            .fold((f64::INFINITY, 0_f64, 0_f64), |(lo, hi, max), p| (lo.min(p.rpm), hi.max(p.rpm), max.max(y(p))));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 206.), egui::Sense::hover());
        let graph = rect.shrink2(vec2(51., 22.));
        if !graph.is_positive() || xmin >= xmax || ymax <= 0. {
            return;
        }
        let painter = ui.painter_at(rect);
        for n in 0..=4 {
            let f = n as f32 / 4.;
            let x = graph.left() + graph.width() * f;
            let py = graph.bottom() - graph.height() * f;
            painter.hline(graph.x_range(), py, Stroke::new(1., muted().gamma_multiply(0.25)));
            painter.text(
                pos2(x, graph.bottom() + 3.),
                Align2::CENTER_TOP,
                format!("{:.0} rpm", xmin + (xmax - xmin) * f64::from(f)),
                FontId::monospace(11.),
                muted(),
            );
            painter.text(
                pos2(graph.left() - 4., py),
                Align2::RIGHT_CENTER,
                format!("{:.1}", ymax * f64::from(f)),
                FontId::monospace(11.),
                muted(),
            );
        }
        for (i, points) in valid {
            let line = points
                .iter()
                .map(|p| {
                    pos2(
                        graph.left() + graph.width() * ((p.rpm - xmin) / (xmax - xmin)) as f32,
                        graph.bottom() - graph.height() * (y(p) / ymax) as f32,
                    )
                })
                .collect();
            painter.add(egui::Shape::line(line, Stroke::new(2., paint(i))));
        }
    }
}

impl App {
    pub fn dyno_dialog(&mut self, ctx: &egui::Context) {
        let Some(panel) = &mut self.dyno else { return };
        let mut logs = vec![self.log.as_ref()];
        if let Some(other) = &self.compare {
            logs.push(other);
        }
        let mut open = true;
        egui::Window::new("Power estimate · recorded runs")
            .open(&mut open)
            .vscroll(true)
            .default_width(760.)
            .show(ctx, |ui| panel.show(ui, &logs));
        if !open {
            self.dyno = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn synthetic(accel: f64) -> Log {
        let mut channels = vec![];
        for (id, unit) in [("speed", "km/h"), ("rpm", "rpm"), ("gear", "")] {
            let samples = (0..=40)
                .map(|i| {
                    let t = f64::from(i) / 10.;
                    let v = 10. + accel * t;
                    numeric(
                        t,
                        match id {
                            "rpm" => v * 120.,
                            "speed" => v * 3.6,
                            _ => 3.,
                        },
                    )
                })
                .collect();
            channels.push(Channel { id: id.into(), unit: unit.into(), rate_hz: Some(10.), samples, ..Default::default() });
        }
        Log { channels, ..Default::default() }
    }

    #[test]
    fn two_runs_have_distinct_estimates_and_invalid_intervals_are_refused() {
        let a = synthetic(1.);
        let mut b = synthetic(2.);
        let mut v = Vehicle { mass: 1000., loss: 0., rolling: 0., drag_area: 0., ..Default::default() };
        let panel = Panel::new(&a, Some(&b), (0., 4.));
        let run = &panel.runs[1];
        let one = panel.runs[0].estimate(&a, &v).unwrap();
        let two = run.estimate(&b, &v).unwrap();
        assert_eq!((one.len(), two.len()), (8, 8));
        assert!((one.last().unwrap().kw - 13.75).abs() < 1e-8);
        assert!((two.last().unwrap().kw - 35.).abs() < 1e-8);
        assert!((two.last().unwrap().nm - 2. * one.last().unwrap().nm).abs() < 1e-8);
        v.loss = 20.;
        assert!((run.estimate(&b, &v).unwrap().last().unwrap().kw - 43.75).abs() < 1e-8);
        b.channels[2].samples[10].value = Some(4.);
        assert!(run.estimate(&b, &v).is_err());
        b.channels[2].samples[10].value = Some(3.);
        b.channels[1].samples[11].value = Some(900.);
        assert!(run.estimate(&b, &v).is_err());
        b = synthetic(2.);
        b.gaps.push(Gap { start: 1., end: 1.1, ..Default::default() });
        assert!(run.estimate(&b, &v).is_err());
        b.gaps.clear();
        b.channels[1].samples.truncate(10);
        assert!(run.estimate(&b, &v).is_err());
        b = synthetic(2.);
        b.channels[0].unit.clear();
        assert!(run.estimate(&b, &v).is_err());
    }
}
