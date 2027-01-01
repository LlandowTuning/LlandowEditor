mod comparison;
mod freeze;
mod pulls;
use crate::{
    ui::{accent, muted, num, paint, warning},
    *,
};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use le_ui::theme::{ThemeKind, kind, pal};

// Leave solid white for the cursor in high contrast. The two other themes
// already provide a subtle separator colour.
fn grid_stroke() -> Stroke {
    let colour = match kind() {
        ThemeKind::HighContrast => pal().line.gamma_multiply(0.42),
        _ => pal().line,
    };
    Stroke::new(1., colour)
}

fn data_fill() -> Color32 {
    match kind() {
        // Accent and warning are both yellow. Use cyan for ordinary samples.
        ThemeKind::HighContrast => pal().select,
        ThemeKind::Light => accent().gamma_multiply(0.88),
        ThemeKind::Dark => accent().gamma_multiply(0.78),
    }
}

fn tick_font(ui: &Ui) -> FontId {
    FontId::monospace(egui::TextStyle::Small.resolve(ui.style()).size.clamp(10., 14.))
}

fn calculation(a: &Channel, b: &Channel, op: usize) -> Result<(f64, f64, String), &'static str> {
    if derived::unverified(a) || derived::unverified(b) {
        return Err("Review the saved calculation units before reusing its result.");
    }
    if op >= 2 && (!ratio_scale(a) || !ratio_scale(b)) {
        return Err("Division and error % require known ratio scales. Use subtraction for °C and °F.");
    }
    if a.unit.trim().is_empty() != b.unit.trim().is_empty() {
        return Err("Select compatible units");
    }
    let (scale, offset) = conversion(&b.unit, &a.unit).ok_or("Select compatible units")?;
    let unit = match op {
        0 => difference_unit(&a.unit),
        1 if difference_unit(&a.unit) != a.unit => return Err("Use subtraction to find the temperature difference"),
        2 => "ratio",
        3 => "%",
        _ => &a.unit,
    };
    Ok((scale, offset, unit.to_owned()))
}

#[derive(Default)]
pub struct Charts {
    pulls: pulls::Pulls,
    frozen: HashMap<usize, freeze::Frozen>,
    cache: HashMap<(bool, usize), Series>,
    fit: bool,
    overlay: bool,
    comparisons: HashMap<usize, usize>,
    pending_pairs: HashMap<usize, usize>,
    residuals: bool,
    fitted: Option<(usize, usize, Fit)>,
    left: usize,
    right: usize,
    op: usize,
    delay: f64,
    name: String,
    err: String,
}
type Segment = Vec<(f64, f64)>;
#[derive(Default)]
struct Series {
    window: (f64, f64, usize, usize),
    lines: Vec<Segment>,
    lo: f64,
    hi: f64,
}
fn clip(ch: &Channel, a: f64, b: f64) -> &[Sample] {
    let first = ch.samples.partition_point(|s| s.t < a);
    let end = ch.samples.partition_point(|s| s.t <= b);
    &ch.samples[first..end.max(first)]
}
impl Series {
    /// Preserve both extrema in every display pixel, in time order. Invalid
    /// observations and discontinuities start new paths.
    fn update(&mut self, ch: &Channel, gaps: &[Gap], a: f64, b: f64, width: usize) {
        let key = (a, b, width, ch.samples.len());
        if self.window == key {
            return;
        }
        self.window = key;
        self.lo = f64::INFINITY;
        self.hi = f64::NEG_INFINITY;
        self.lines.clear();
        let mut line = Vec::new();
        let mut prev = None;
        let age = ch.max_age();
        let mut bucket = usize::MAX;
        let mut min = (0., 0.);
        let mut max = (0., 0.);
        let flush = |line: &mut Segment, min: (f64, f64), max: (f64, f64)| {
            if min.0 < max.0 {
                line.extend([min, max]);
            } else if min != max {
                line.extend([max, min]);
            } else {
                line.push(min);
            }
        };
        for sample in clip(ch, a, b) {
            let t = sample.t;
            let valid = sample.number().filter(|_| !intersects(gaps, t, t));
            if valid.is_none() || prev.is_some_and(|p| t - p > age || intersects(gaps, p, t)) {
                if bucket != usize::MAX {
                    flush(&mut line, min, max);
                    bucket = usize::MAX;
                    self.lines.push(std::mem::take(&mut line));
                }
                prev = None;
            }
            let Some(v) = valid else { continue };
            self.lo = self.lo.min(v);
            self.hi = self.hi.max(v);
            let pixel = ((t - a) / (b - a) * width as f64) as usize;
            if pixel != bucket {
                if bucket != usize::MAX {
                    flush(&mut line, min, max)
                }
                bucket = pixel;
                min = (t, v);
                max = (t, v);
            } else {
                if v < min.1 {
                    min = (t, v)
                }
                if v > max.1 {
                    max = (t, v)
                }
            }
            prev = Some(t);
        }
        if bucket != usize::MAX {
            flush(&mut line, min, max);
            self.lines.push(line);
        }
    }
}
fn identity(c: &Channel) -> String {
    format!("{} / {} · {} [{}]", c.source, c.id, c.name, c.unit)
}

impl Charts {
    pub fn reset_traces(&mut self) {
        self.cache.clear();
        self.fitted = None;
    }
}

impl App {
    fn legend(&mut self, ui: &mut Ui, combined: bool) {
        let unit = &self.log.channels[self.visible[0]].unit;
        egui::ScrollArea::vertical().id_salt("plot-legend").max_height(120.).show(ui, |ui| {
            for (idx, &id) in self.visible.iter().take(10).enumerate() {
                let c = &self.log.channels[id];
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(paint(idx), identity(c));
                    if combined {
                        if let Some((mul, add)) = conversion(&c.unit, unit) {
                            let value = c.at(self.cursor, &self.log.gaps).map_or("—".into(), |v| num(v * mul + add));
                            ui.monospace(format!("{value} {unit}"));
                        } else {
                            ui.weak("Outside shared scale");
                            return;
                        }
                    }
                    if let Some(other) = &self.compare {
                        self.chart.choose_comparison(
                            ui,
                            id,
                            c,
                            other,
                            (self.cursor - self.offset, c.at(self.cursor, &self.log.gaps)),
                            if combined { unit } else { &c.unit },
                        );
                    }
                });
            }
        });
    }

    pub fn timeline(&mut self, ui: &mut Ui, height: f32) {
        let top = ui.cursor().top();
        let timeline = self.view == View::Timeline;
        if timeline && !self.visible.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Overlay pulls…").clicked() {
                    self.chart.pulls.open = true;
                }
                self.freeze_menu(ui);
                if self.visible.len() < 2 {
                    return;
                }
                ui.selectable_value(&mut self.chart.overlay, false, "Lanes");
                ui.selectable_value(&mut self.chart.overlay, true, "Shared scale");
                if self.chart.overlay {
                    ui.weak("Uses the first channel’s unit. Toggle channels at left or right-click to plot first.");
                }
            });
        }
        if timeline {
            self.pull_window(ui.ctx());
        }
        let combined = timeline && self.chart.overlay && self.visible.len() > 1;
        if (combined || (timeline && self.compare.is_some())) && !self.visible.is_empty() {
            self.legend(ui, combined);
        }
        let height = height - (ui.cursor().top() - top);
        let (r, event) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(90.)), Sense::click_and_drag());
        let compact = matches!(self.view, View::Map) && r.width() > 510.;
        let scale = tick_font(ui).size / 11.;
        let graph =
            Rect::from_min_max(r.min + vec2(if compact { 149. * scale } else { 6. }, 18. * scale), r.max - vec2(60. * scale, 23. * scale));
        if !graph.is_positive() {
            return;
        }
        let painter = ui.painter_at(r);
        let (start, end) = self.range();
        let x = |t: f64| graph.left() + ((t - start) / (end - start)) as f32 * graph.width();
        let ticks = (graph.width() / 95.).clamp(3., 10.) as usize;
        let label = tick_font(ui);
        let grid = grid_stroke();
        let high = kind() == ThemeKind::HighContrast;
        for k in 0..=ticks {
            let t = start + (end - start) * k as f64 / ticks as f64;
            let px = x(t);
            painter.vline(px, graph.y_range(), grid);
            painter.text(
                pos2(px, graph.bottom() + 6.),
                if k == 0 { Align2::LEFT_TOP } else { Align2::CENTER_TOP },
                format!("{t:.2}s"),
                label.clone(),
                muted(),
            );
        }
        for gap in &self.log.gaps {
            if gap.start >= end || gap.end <= start {
                continue;
            }
            let zone = Rect::from_x_y_ranges(x(gap.start.max(start))..=x(gap.end.min(end)), graph.y_range());
            painter.rect_filled(zone, 0., warning().gamma_multiply(if high { 0.19 } else { 0.1 }));
            if zone.width() > 30. {
                painter.text(zone.center(), Align2::CENTER_CENTER, "Gap", label.clone(), warning());
            }
        }
        for mark in &self.log.marks {
            if mark.t < start || mark.t > end {
                continue;
            }
            painter.vline(x(mark.t), graph.y_range(), Stroke::new(if high { 1.7 } else { 1. }, warning()));
            painter.text(pos2(x(mark.t), graph.top() - 3.), Align2::CENTER_BOTTOM, &mark.label, label.clone(), warning());
        }
        if self.visible.is_empty() {
            painter.text(
                graph.center(),
                Align2::CENTER_CENTER,
                "Select channels in the left panel",
                egui::TextStyle::Body.resolve(ui.style()),
                muted(),
            );
        }
        let rows = self.visible.len().min(10);
        let band = graph.height() / if combined { 1. } else { rows.max(1) as f32 };
        let mut lanes = Vec::with_capacity(rows);
        let (mut low, mut high_bound) = (f64::INFINITY, f64::NEG_INFINITY);
        let offset = self.offset;
        for (idx, &id) in self.visible.iter().take(rows).enumerate() {
            if timeline && !combined && self.chart.frozen.contains_key(&id) {
                continue;
            }
            let c = &self.log.channels[id];
            let (mul, add) = if combined {
                let Some(scale) = conversion(&c.unit, &self.log.channels[self.visible[0]].unit) else { continue };
                scale
            } else {
                (1., 0.)
            };
            let cmp = self.compare.as_ref().and_then(|other| self.chart.pair(id, c, other).map(|ch| (other, ch)));
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for (b, ch, gaps, shift, factor, bias) in std::iter::once((false, c, &self.log.gaps, 0., 1., 0.))
                .chain(cmp.map(|(l, pair)| (true, pair.channel, &l.gaps, offset, pair.mul, pair.add)))
            {
                let series = self.chart.cache.entry((b, id)).or_default();
                series.update(ch, gaps, start - shift, end - shift, graph.width() as usize);
                lo = lo.min((series.lo * factor + bias) * mul + add);
                hi = hi.max((series.hi * factor + bias) * mul + add);
            }
            low = low.min(lo);
            high_bound = high_bound.max(hi);
            lanes.push((idx, id, mul, add, cmp.map(|(_, pair)| (pair.mul, pair.add)), lo, hi));
        }
        for (idx, id, mul, add, paired, lo, hi) in lanes {
            let c = &self.log.channels[id];
            let (lo, hi) = if combined { (low, high_bound) } else { (lo, hi) };
            let top = graph.top() + if combined { 0. } else { idx as f32 * band };
            let bottom = top + band;
            painter.hline(graph.x_range(), bottom, grid);
            let color = paint(idx);
            if compact && band >= 14. {
                let clip = Rect::from_min_max(pos2(r.left(), top), pos2(graph.left() - 7., bottom));
                painter.with_clip_rect(clip).text(
                    clip.left_center(),
                    Align2::LEFT_CENTER,
                    format!("{}   {}", c.name, c.unit),
                    FontId::proportional((label.size + 1.).min(band - 2.)),
                    color,
                );
            } else if !combined && band >= 55. {
                painter.text(
                    pos2(graph.left() + 5., top + 3.),
                    Align2::LEFT_TOP,
                    format!("{}   {}", c.name, c.unit),
                    FontId::proportional(label.size + 1.),
                    color,
                );
            }
            if !lo.is_finite() {
                continue;
            }
            let upper = top + if band >= 55. && !compact && !combined { 19. } else { 2. };
            let lower = bottom - 5.;
            let y = |v: f64| {
                if hi > lo { lower - ((v - lo) / (hi - lo)) as f32 * (lower - upper) } else { (upper + lower) * 0.5 }
            };
            if compact && band >= 14. {
                painter.text(
                    pos2(graph.right() + 6., (top + bottom) * 0.5),
                    Align2::LEFT_CENTER,
                    c.at(self.cursor, &self.log.gaps).map_or("—".into(), num),
                    label.clone(),
                    color,
                );
            } else if band >= 34. && (!combined || idx == 0) {
                painter.text(pos2(graph.right() + 6., top + 3.), Align2::LEFT_TOP, num(hi), label.clone(), muted());
                if lo < hi {
                    painter.text(pos2(graph.right() + 6., bottom - 3.), Align2::LEFT_BOTTOM, num(lo), label.clone(), muted());
                }
            }
            for b in [true, false] {
                let (factor, bias) = if b {
                    let Some(pair) = paired else { continue };
                    pair
                } else {
                    (1., 0.)
                };
                let series = &self.chart.cache[&(b, id)];
                let shift = if b { offset } else { 0. };
                for line in &series.lines {
                    let pts: Vec<Pos2> = line.iter().map(|&(t, v)| pos2(x(t + shift), y((v * factor + bias) * mul + add))).collect();
                    if pts.len() == 1 {
                        painter.circle_filled(pts[0], 2., color);
                    } else if b {
                        painter.extend(egui::Shape::dashed_line(
                            &pts,
                            Stroke::new(if high { 1.9 } else { 1.4 }, if high { color } else { color.gamma_multiply(0.82) }),
                            5.,
                            4.,
                        ));
                    } else {
                        painter.add(egui::Shape::line(pts, Stroke::new(if high { 2.2 } else { 1.65 }, color)));
                    }
                }
            }
            if let Some(v) = c.at(self.cursor, &self.log.gaps) {
                painter.circle_filled(pos2(x(self.cursor), y(v * mul + add)), 3.8, color);
            }
        }
        painter.vline(x(self.cursor), graph.y_range(), Stroke::new(if high { 2. } else { 1.4 }, pal().text));
        if timeline && !combined {
            let mouse = ui.input(|i| i.pointer.hover_pos());
            let mut inspecting = false;
            for (idx, id) in self.visible.iter().take(rows).enumerate() {
                if let Some(snap) = self.chart.frozen.get(id) {
                    let top = graph.top() + idx as f32 * band;
                    let lane = Rect::from_min_size(pos2(graph.left(), top), vec2(graph.width(), band));
                    snap.paint(ui, lane, paint(idx), mouse);
                    inspecting |= mouse.is_some_and(|m| lane.contains(m));
                }
            }
            if inspecting {
                return;
            }
        }
        if (event.clicked() || event.dragged())
            && let Some(p) = event.interact_pointer_pos()
        {
            self.seek(start + ((p.x - graph.left()) / graph.width()).clamp(0., 1.) as f64 * (end - start));
        }
        if event.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                self.span = ((end - start) * (-f64::from(scroll) * 0.005).exp()).clamp(0.2, self.end().max(0.2));
            }
        }
    }
    pub fn scatter(&mut self, ui: &mut Ui) {
        let (a, b) = self.range();
        let Some((&i, &j)) = self.visible.first().zip(self.visible.get(1)) else {
            ui.label("Select two numeric channels");
            return;
        };
        let (cx, cy) = (&self.log.channels[i], &self.log.channels[j]);
        ui.label(format!("X   {} ({})      Y   {} ({})    ·    first two selected channels", cx.name, cx.unit, cy.name, cy.unit));
        let mut line = None;
        if self.live.sources.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.chart.fit, "Linear fit · full log");
                if self.chart.fit {
                    let fit = match self.chart.fitted {
                        Some((x, y, fit)) if (x, y) == (i, j) => fit,
                        _ => {
                            let fit = linear_fit(cx, cy, &self.log.gaps);
                            self.chart.fitted = Some((i, j, fit));
                            fit
                        }
                    };
                    ui.label(format!("{} pairs · {} excluded", fit.paired, fit.excluded));
                    match fit.line {
                        Ok(model) => {
                            line = Some(model);
                            ui.monospace(format!(
                                "Y = {:.7} X {:+.7} · RMS {:.5} {}",
                                model.slope,
                                model.intercept,
                                model.rms,
                                difference_unit(&cy.unit)
                            ));
                            ui.checkbox(&mut self.chart.residuals, "Residuals (Y − fit)");
                        }
                        Err(reason) => {
                            ui.colored_label(warning(), reason);
                        }
                    }
                }
            });
        } else {
            self.chart.fitted = None;
            ui.weak("Open a saved log to fit a line.");
        }
        let display = |x, y| match line {
            Some(l) if self.chart.residuals => y - l.predict(x),
            _ => y,
        };
        let raw = clip(cx, a, b);
        let data: Vec<_> = raw
            .iter()
            .step_by((raw.len() / 15000).max(1))
            .filter_map(|s| {
                let x = s.number()?;
                let y = display(x, cy.at(s.t, &self.log.gaps)?);
                y.is_finite().then_some((x, y, s.t))
            })
            .collect();
        if data.is_empty() {
            ui.label("No coincident numeric samples in view");
            return;
        }
        let limits = |v: f64, min: f64, max: f64| {
            if max == min { 0.5 } else { ((v - min) / (max - min)) as f32 }
        };
        let (mut xl, mut xh, mut yl, mut yh) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for &(x, y, _) in &data {
            xl = xl.min(x);
            xh = xh.max(x);
            yl = yl.min(y);
            yh = yh.max(y);
        }
        let trend = line
            .map(|l| if self.chart.residuals { [0., 0.] } else { [l.predict(xl), l.predict(xh)] })
            .filter(|ends| ends.iter().all(|y| y.is_finite()));
        if let Some([a, b]) = trend {
            yl = yl.min(a).min(b);
            yh = yh.max(a).max(b);
        }
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let r = rect.shrink2(vec2(50., 22.));
        let p = ui.painter_at(rect);
        let stroke = grid_stroke();
        let label = tick_font(ui);
        for i in 0..=5 {
            let t = i as f32 / 5.;
            let x = r.left() + t * r.width();
            let y = r.bottom() - t * r.height();
            p.vline(x, r.y_range(), stroke);
            p.hline(r.x_range(), y, stroke);
            p.text(pos2(x, r.bottom() + 5.), Align2::CENTER_TOP, num(xl + f64::from(t) * (xh - xl)), label.clone(), muted());
            p.text(pos2(r.left() - 4., y), Align2::RIGHT_CENTER, num(yl + f64::from(t) * (yh - yl)), label.clone(), muted());
        }
        let point = |x, y| pos2(r.left() + limits(x, xl, xh) * r.width(), r.bottom() - limits(y, yl, yh) * r.height());
        let mut closest = (f32::INFINITY, 0.);
        let fill = data_fill();
        for (x, y, t) in data {
            let pos = point(x, y);
            p.circle_filled(pos, 2.1, fill);
            if let Some(mouse) = response.interact_pointer_pos()
                && mouse.distance(pos) < closest.0
            {
                closest = (mouse.distance(pos), t);
            }
        }
        if let Some([a, b]) = trend {
            p.line_segment([point(xl, a), point(xh, b)], Stroke::new(2., warning()));
        }
        if let (Some(x), Some(y)) = (cx.at(self.cursor, &self.log.gaps), cy.at(self.cursor, &self.log.gaps)) {
            p.circle_stroke(point(x, display(x, y)), 6., Stroke::new(2., warning()));
        }
        if response.clicked() {
            self.seek(closest.1);
        }
    }
    pub fn stats(&mut self, ui: &mut Ui) {
        let (a, b) = self.range();
        ui.label(format!("Visible time range   {a:.3} – {b:.3} s    ·    valid numeric observations"));
        egui::ScrollArea::both().max_height(ui.available_height() * 0.48).show(ui, |ui| {
            egui::Grid::new("stats").striped(true).spacing(vec2(20., 10.)).show(ui, |ui| {
                for s in ["Channel", "Unit", "Count", "Min", "Sample mean", "Max", "Unusable"] {
                    ui.strong(s);
                }
                ui.end_row();
                for &i in &self.visible {
                    let c = &self.log.channels[i];
                    let samples = clip(c, a, b);
                    let (mut n, mut lo, mut hi, mut sum) = (0, f64::INFINITY, f64::NEG_INFINITY, 0.);
                    for v in samples.iter().filter(|s| !intersects(&self.log.gaps, s.t, s.t)).filter_map(Sample::number) {
                        n += 1;
                        lo = lo.min(v);
                        hi = hi.max(v);
                        sum += v;
                    }
                    ui.label(&c.name);
                    ui.label(&c.unit);
                    ui.monospace(n.to_string());
                    for v in [lo, sum / n as f64, hi] {
                        ui.monospace(num(v));
                    }
                    ui.monospace((samples.len() - n).to_string());
                    ui.end_row();
                }
            });
        });
        ui.separator();
        let Some(&i) = self.visible.first() else {
            ui.label("Select a channel to see its distribution.");
            return;
        };
        let ch = &self.log.channels[i];
        let Some(h) = histogram(ch, &self.log.gaps, a, b) else {
            ui.label("No valid duration for this channel.");
            return;
        };
        let total = h.seconds.iter().sum::<f64>();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{}   ·   time distribution", ch.name));
            ui.colored_label(accent(), format!("Time-weighted mean   {} {}   ·   {:.2} s", num(h.mean), ch.unit, total));
        });
        ui.colored_label(muted(), "Right-click a channel to put it first. Click a bar to visit the first matching time.");
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        if rect.height() < 60. {
            return;
        }
        let p = ui.painter_at(rect);
        let frame = rect.shrink2(vec2(40., 22.));
        let peak = h.seconds.iter().copied().fold(0., f64::max);
        let n = if h.high == h.low { 1 } else { 24 };
        let w = frame.width() / n as f32;
        let boundary = |j: usize| h.low + (h.high - h.low) * j as f64 / n as f64;
        let stroke = grid_stroke();
        let label = tick_font(ui);
        let fill = data_fill();
        for k in 0..=4 {
            let y = frame.bottom() - frame.height() * k as f32 / 4.;
            p.hline(frame.x_range(), y, stroke);
            p.text(pos2(frame.left() - 4., y), Align2::RIGHT_CENTER, format!("{:.1}s", peak * k as f64 / 4.), label.clone(), muted());
        }
        let mut jump = None;
        for j in 0..n {
            let x = frame.left() + w * j as f32;
            let top = frame.bottom() - frame.height() * (h.seconds[j] / peak) as f32;
            let bar = Rect::from_min_max(pos2(x + 1., top), pos2(x + w - 1., frame.bottom()));
            let hot = response.hover_pos().is_some_and(|p| bar.contains(p));
            p.rect_filled(bar, 2., if hot { warning() } else { fill });
            if hot {
                response.clone().on_hover_text(format!(
                    "{} – {} {}\n{:.3} s   ·   {:.1}%",
                    num(boundary(j)),
                    num(boundary(j + 1)),
                    ch.unit,
                    h.seconds[j],
                    100. * h.seconds[j] / total
                ));
                if response.clicked() {
                    jump = h.first_visit[j];
                }
            }
        }
        for k in 0..=if n == 1 { 0 } else { 6 } {
            let x = if n == 1 { frame.center().x } else { frame.left() + w * (k * 4) as f32 };
            p.text(pos2(x, frame.bottom() + 5.), Align2::CENTER_TOP, num(boundary(k * 4)), label.clone(), muted());
        }
        if let Some(t) = jump {
            self.seek(t);
        }
    }
    pub fn math_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.tools;
        egui::Window::new("Calculated channel").open(&mut open).collapsible(false).vscroll(true).show(ctx, |ui| {
            self.saved_calculations(ui);
            if !self.live.sources.is_empty() {
                return;
            }
            let chart = &mut self.chart;
            ui.separator();
            ui.strong("Quick calculation · recorded data");
            if self.log.channels.is_empty() {
                return;
            }
            ui.label("Resample B at A’s timestamps. Gaps remain unavailable.");
            for (name, idx) in [("A", &mut chart.left), ("B", &mut chart.right)] {
                ui.horizontal(|ui| {
                    let text = ui.label(name);
                    egui::ComboBox::from_id_salt(name)
                        .width(295.)
                        .selected_text(&self.log.channels[*idx].name)
                        .show_ui(ui, |ui| {
                            for (i, c) in self.log.channels.iter().enumerate() {
                                ui.selectable_value(idx, i, format!("{} · {} ({})", c.name, c.unit, c.source));
                            }
                        })
                        .response
                        .labelled_by(text.id);
                });
            }
            ui.horizontal(|ui| {
                for (i, l) in ["A − B", "A + B", "A / B", "Error %"].iter().enumerate() {
                    ui.selectable_value(&mut chart.op, i, *l);
                }
            });
            ui.horizontal(|ui| {
                let delay = ui.label("B delay");
                ui.add(egui::DragValue::new(&mut chart.delay).range(-5000.0..=5000.0).suffix(" ms"))
                    .labelled_by(delay.id)
                    .on_hover_text("A positive delay reads B after A.");
            });
            ui.horizontal(|ui| {
                let label = ui.label("Channel name");
                ui.add(egui::TextEdit::singleline(&mut chart.name).hint_text("Optional")).labelled_by(label.id);
            });
            if ui.button("Calculate").clicked() {
                let log = Arc::make_mut(&mut self.log);
                let (a, b) = (&log.channels[chart.left], &log.channels[chart.right]);
                let (scale, offset, unit) = match calculation(a, b, chart.op) {
                    Ok(rule) => rule,
                    Err(reason) => {
                        chart.err = reason.into();
                        return;
                    }
                };
                let s = Signal { unit: &a.unit, scale, offset, delay: chart.delay / 1000., ..Signal::raw(b) };
                let samples = a
                    .samples
                    .iter()
                    .map(|v| {
                        let value = v
                            .number()
                            .zip(s.at(v.t, &log.gaps))
                            .and_then(|(x, y)| match chart.op {
                                0 => Some(x - y),
                                1 => Some(x + y),
                                _ if y == 0. => None,
                                2 => Some(x / y),
                                _ => Some((x - y) / y * 100.),
                            })
                            .filter(|v| v.is_finite());
                        Sample {
                            t: v.t,
                            value,
                            quality: if value.is_some() { Quality::Good } else { Quality::Unavailable },
                            ..Default::default()
                        }
                    })
                    .collect();
                let name =
                    if chart.name.trim().is_empty() { format!("Calculation {}", log.channels.len() + 1) } else { chart.name.clone() };
                let i = log.channels.len();
                log.channels.push(Channel {
                    source: "Calculated".into(),
                    id: format!("math-{i}"),
                    rate_hz: a.rate_hz,
                    name,
                    unit,
                    samples,
                    ..Default::default()
                });
                self.derived.track_quick(i, [chart.left, chart.right]);
                self.visible.insert(0, i);
                self.tools = false;
                chart.err.clear();
                for m in &mut self.maps {
                    m.reset()
                }
            }
            if !chart.err.is_empty() {
                ui.colored_label(warning(), &chart.err);
            }
        });
        self.tools &= open;
    }
    pub fn clear_compare(&mut self) {
        self.compare = None;
        self.dyno = None;
        self.chart.comparisons.clear();
        self.chart.pending_pairs.clear();
        self.chart.pulls.replaced_b();
        self.chart.cache.retain(|(b, _), _| !*b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_requires_unique_source_or_explicit_session_choice() {
        let a = Channel { source: "ECU".into(), id: "rpm".into(), unit: "rpm".into(), ..Default::default() };
        let mut b = Log { channels: vec![Channel { source: "Dyno".into(), ..a.clone() }], ..Default::default() };
        let mut charts = Charts::default();
        assert!(charts.pair(3, &a, &b).is_none());
        b.channels.push(a.clone());
        assert_eq!(charts.selected(3, &a, &b), Some(1));
        b.channels.push(a.clone());
        assert!(charts.pair(3, &a, &b).is_none());
        charts.comparisons.insert(3, 2);
        assert_eq!(charts.selected(3, &a, &b), Some(2));
        assert!(charts.selected(1, &a, &b).is_none());
    }

    #[test]
    fn shared_scale_retains_trace_breaks_and_converts_extrema() {
        let ch =
            Channel { unit: "kPa".into(), samples: vec![numeric(0., 100.), numeric(0.3, 130.), numeric(0.5, 120.)], ..Default::default() };
        let mut series = Series::default();
        series.update(&ch, &[Gap { start: 0.1, end: 0.2, ..Default::default() }], 0., 1., 80);
        let (m, b) = conversion(&ch.unit, "bar").unwrap();
        assert_eq!((series.lo * m + b, series.hi * m + b), (1., 1.3));
        assert_eq!(series.lines.len(), 2);
        assert!(conversion(&ch.unit, "rpm").is_none());
    }

    #[test]
    fn percentage_and_division_require_verified_ratio_scales() {
        let ch = |unit: &str| Channel { unit: unit.into(), ..Default::default() };
        for label in ["°C", "°F", "deg C", "", "unknown"] {
            for op in [2, 3] {
                assert!(calculation(&ch(label), &ch(label), op).is_err());
            }
        }
        let (scale, offset, out) = calculation(&ch("°C"), &ch("°F"), 0).unwrap();
        assert_eq!(out, "Δ°C");
        let delta = 30. - (68. * scale + offset);
        let (scale, offset) = conversion(&out, "Δ°F").unwrap();
        assert!((delta * scale + offset - 18.).abs() < 1e-10);
        assert!(conversion(&out, "°F").is_none());
        assert!(calculation(&ch("°C"), &ch("°F"), 1).is_err());
        assert_eq!(calculation(&ch("K"), &ch("kelvin"), 2).unwrap().2, "ratio");
        let mut a = ch("bar");
        assert_eq!(calculation(&a, &ch("kPa"), 3).unwrap(), (0.01, 0., "%".into()));
        a.states.push((0., "off".into()));
        assert!(calculation(&a, &ch("kPa"), 3).is_err());
    }
}
