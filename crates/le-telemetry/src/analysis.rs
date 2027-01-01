//! Coverage integrates intervals between changes. It never resamples a slow
//! channel at the screen's refresh rate, or holds the edge of a map.
use crate::{Channel, Gap, MapSnapshot, Point, Sample};

#[derive(Clone, Copy, Debug)]
pub struct Signal<'a> {
    pub ch: &'a Channel,
    /// Physical unit after the scale and offset are applied.
    pub unit: &'a str,
    pub scale: f64,
    pub offset: f64,
    pub delay: f64,
}
impl<'a> Signal<'a> {
    pub fn raw(ch: &'a Channel) -> Self {
        Self { ch, unit: &ch.unit, scale: 1., offset: 0., delay: 0. }
    }
    pub fn at(self, t: f64, gaps: &[Gap]) -> Option<f64> {
        let s = self.ch.sample_at(t + self.delay, gaps)?;
        if self.delay != 0. && crate::intersects(gaps, t.min(t + self.delay), t.max(t + self.delay)) {
            return None;
        }
        Some(self.transform(s.number()?))
    }
    fn observations_at(&self, t: f64) -> usize {
        let samples = &self.ch.samples;
        let i = samples.partition_point(|p| p.t - self.delay < t);
        samples[i..].iter().take_while(|p| p.t - self.delay == t).filter(|p| p.number().is_some()).count()
    }
    pub fn transform(&self, v: f64) -> f64 {
        v * self.scale + self.offset
    }
}
use le_units::norm;
pub use le_units::{choices, conversion, unit};

pub fn difference_unit(label: &str) -> &str {
    let key = norm(label);
    match unit(&key) {
        Some(("temp", ..)) if matches!(key.as_str(), "k" | "kelvin") => "ΔK",
        Some(("temp", scale, ..)) if scale != 1. => "Δ°F",
        Some(("temp", ..)) => "Δ°C",
        _ => label,
    }
}

/// A ratio of two absolute temperature readings is meaningful only when
/// both have an absolute zero. Equal labels alone cannot attest a scale.
pub fn ratio_scale(ch: &Channel) -> bool {
    if !ch.states.is_empty() {
        return false;
    }
    let key = norm(&ch.unit);
    match unit(&key) {
        None | Some(("angle" | "raw", ..)) => false,
        Some(("temp", ..)) => matches!(key.as_str(), "k" | "kelvin"),
        Some(_) => true,
    }
}

#[derive(Default, Debug, Clone)]
pub struct Bin {
    pub seconds: f64,
    /// Distinct sampled instants with positive, accepted dwell.
    pub observations: usize,
    /// Finite source rows including duplicates and a sample at the right endpoint.
    pub raw_observations: usize,
    pub visits: Vec<(f64, f64)>,
    pub error_seconds: f64,
    /// Sensor mean in the reference channel's units, same weighting as the error.
    pub measured_mean: f64,
    /// Integrated lookup coefficients. At most the nine neighbouring cells.
    /// Dividing by paired seconds gives a sufficient statistic for replaying
    /// the signed mean error with any set of encoded cell changes.
    pub coefficients: Vec<(usize, f64)>,
    mean: f64,
    squares: f64,
}
impl Bin {
    pub fn mean(&self) -> Option<f64> {
        (self.error_seconds > 0.).then_some(self.mean)
    }
    pub fn spread(&self) -> Option<f64> {
        (self.error_seconds > 0.).then(|| (self.squares / self.error_seconds).max(0.).sqrt())
    }
    fn add(&mut self, start: f64, end: f64, weight: f64, pair: Option<(f64, f64)>, support: &[(usize, f64)]) {
        let dt = (end - start) * weight;
        self.seconds += dt;
        if let Some(last) = self.visits.last_mut()
            && last.1 == start
        {
            last.1 = end
        } else {
            self.visits.push((start, end))
        }
        if let Some((measured, err)) = pair {
            for &(i, w) in support {
                if w <= 0. {
                    continue;
                }
                if let Some((_, total)) = self.coefficients.iter_mut().find(|(j, _)| *j == i) {
                    *total += dt * w;
                } else {
                    self.coefficients.push((i, dt * w));
                }
            }
            let delta = err - self.mean;
            self.error_seconds += dt;
            self.mean += delta * (dt / self.error_seconds);
            self.measured_mean += (measured - self.measured_mean) * (dt / self.error_seconds);
            self.squares += dt * delta * (err - self.mean);
        }
    }
}
#[derive(Default, Debug, Clone)]
pub struct Coverage {
    pub weighted: bool,
    pub unstable: f64,
    pub cells: Vec<Bin>,
    pub outside: f64,
    pub missing: f64,
    pub excluded: f64,
}
/// Inclusive condition in the channel's own units. A positive step
/// threshold excludes a symmetric interval around each abrupt change.
#[derive(Clone, Copy, Debug)]
pub struct Condition<'a> {
    pub signal: Signal<'a>,
    pub low: f64,
    pub high: f64,
    pub step: f64,
    pub radius: f64,
    /// Required continuous accepted interval either side, seconds.
    pub stable: f64,
    /// Optional absolute rate limit in channel units per second.
    pub max_rate: f64,
}
impl Condition<'_> {
    fn accepts(self, t: f64, gaps: &[Gap]) -> bool {
        self.signal.at(t, gaps).is_some_and(|v| (self.low..=self.high).contains(&v))
    }
    /// Expand each out-of-range, unobserved or changing interval on both
    /// sides. Requiring observed future data also keeps the live tail pending.
    fn unstable(self, start: f64, end: f64, gaps: &[Gap]) -> Vec<(f64, f64)> {
        let r = self.stable;
        if r <= 0. && self.max_rate <= 0. {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut exclude = |a: f64, b: f64| {
            if a - r <= end && b + r > start && b > a {
                out.push((a - r, b + r));
            }
        };
        let s = self.signal;
        let seq = &s.ch.samples;
        let (Some(first), Some(last)) = (seq.first(), seq.last()) else { return vec![(start, end + 1.)] };
        if r > 0. {
            exclude(start - r - 1., first.t - s.delay);
            exclude(last.t - s.delay, end + r + 1.);
            let begin = gaps.partition_point(|g| g.end - s.delay + r <= start);
            for gap in gaps[begin..].iter().take_while(|g| g.start - s.delay - r <= end) {
                exclude(gap.start - s.delay, gap.end - s.delay);
            }
        }
        let start_idx = seq.partition_point(|p| p.t - s.delay + r <= start).saturating_sub(1);
        for win in seq[start_idx..].windows(2) {
            let (a, b) = (win[0].t - s.delay, win[1].t - s.delay);
            if a - r > end {
                break;
            }
            if b <= a {
                continue;
            }
            let v = win[0].number().map(|x| s.transform(x));
            let rate_bad =
                self.max_rate > 0. && v.zip(win[1].number()).is_some_and(|(l, h)| (s.transform(h) - l).abs() > self.max_rate * (b - a));
            if rate_bad || (r > 0. && v.is_none_or(|v| !(self.low..=self.high).contains(&v))) {
                exclude(a, b);
            } else if r > 0. {
                exclude(a + s.ch.max_age(), b);
            }
        }
        out
    }
    fn windows<'a>(&'a self, start: f64, end: f64, gaps: &'a [Gap]) -> impl Iterator<Item = (f64, f64)> + 'a {
        let sig = self.signal;
        let samples = &sig.ch.samples;
        let radius = self.radius;
        let indices = if self.step > 0. && radius > 0. {
            let lo = samples.partition_point(|s| s.t - sig.delay + radius <= start);
            let hi = samples.partition_point(|s| s.t - sig.delay - radius <= end);
            lo.max(1)..hi
        } else {
            0..0
        };
        indices.filter_map(move |i| {
            let (prev, next) = (&samples[i - 1], &samples[i]);
            if next.t - prev.t > sig.ch.max_age() || crate::intersects(gaps, prev.t, next.t) {
                return None;
            }
            let delta = sig.transform(next.number()?) - sig.transform(prev.number()?);
            let t = next.t - sig.delay;
            (delta.abs() >= self.step).then_some((t - radius, t + radius))
        })
    }
}

pub struct Inputs<'a> {
    pub map: &'a MapSnapshot,
    pub gaps: &'a [Gap],
    pub x: Option<Signal<'a>>,
    pub y: Option<Signal<'a>>,
    pub measured: Option<Signal<'a>>,
    pub target: Option<Signal<'a>>,
    pub conditions: Vec<Condition<'a>>,
}
impl Inputs<'_> {
    fn axes(&self, t: f64) -> Option<(f64, f64)> {
        let get = |s: Option<Signal>, v: &[f64]| {
            if v.len() == 1 { Some(v[0]) } else { s?.at(t, self.gaps) }
        };
        Some((get(self.x, &self.map.x.values)?, get(self.y, &self.map.y.values)?))
    }
    pub fn point(&self, t: f64) -> Option<Point> {
        if !t.is_finite() || crate::intersects(self.gaps, t, t) {
            return None;
        }
        if self
            .conditions
            .iter()
            .any(|c| !c.accepts(t, self.gaps) || c.windows(t, t, self.gaps).next().is_some() || !c.unstable(t, t, self.gaps).is_empty())
        {
            return None;
        }
        let (x, y) = self.axes(t)?;
        self.map.locate_validated(x, y)
    }
    pub fn coverage(&self, start: f64, end: f64) -> Coverage {
        self.coverage_mode(start, end, false)
    }
    pub fn coverage_mode(&self, start: f64, end: f64, weighted: bool) -> Coverage {
        let mut out = Coverage { weighted, cells: vec![Bin::default(); self.map.values.len()], ..Default::default() };
        if !self.map.valid() || end < start {
            return out;
        }
        let signals: Vec<_> =
            [self.x, self.y, self.measured, self.target].into_iter().flatten().chain(self.conditions.iter().map(|c| c.signal)).collect();
        let mut windows: Vec<_> = self.conditions.iter().flat_map(|c| c.windows(start, end, self.gaps)).collect();
        let mut unstable: Vec<_> = self.conditions.iter().flat_map(|c| c.unstable(start, end, self.gaps)).collect();
        unstable.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut pending_stable = unstable.as_slice();
        windows.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        windows.dedup_by(|b, a| {
            if b.0 > a.1 {
                return false;
            }
            a.1 = a.1.max(b.1);
            true
        });
        let mut pending = windows.as_slice();
        // Missing units suppress the entire paired statistic, including the final
        // observation. Axis-based dwell and visits are independent of this pair.
        let reference_unit = self.target.map_or(self.map.unit.as_str(), |s| s.unit);
        let transform = self.measured.and_then(|s| conversion(s.unit, reference_unit));
        let observations = self.measured.or(self.x).or(self.y);
        let mut t = start;
        while t < end {
            let mut next = end;
            while pending.first().is_some_and(|w| w.1 <= t) {
                pending = &pending[1..];
            }
            if let Some(&(a, b)) = pending.first() {
                next = next.min(if a > t { a } else { b });
            }
            while pending_stable.first().is_some_and(|w| w.1 <= t) {
                pending_stable = &pending_stable[1..];
            }
            if let Some(&(a, b)) = pending_stable.first() {
                next = next.min(if a > t { a } else { b });
            }
            for channel in &signals {
                let source_t = t + channel.delay;
                let samples = &channel.ch.samples;
                let index = samples.partition_point(|s| s.t - channel.delay <= t);
                if let Some(s) = samples.get(index) {
                    next = next.min(s.t - channel.delay)
                }
                if index > 0 {
                    let expiry = samples[index - 1].t + channel.ch.max_age();
                    if expiry > source_t && expiry - channel.delay > t {
                        next = next.min(expiry - channel.delay)
                    }
                }
            }
            for delay in [0., self.measured.map_or(0., |s| s.delay)] {
                let gi = self.gaps.partition_point(|g| g.end - delay <= t);
                if let Some(g) = self.gaps.get(gi) {
                    next = next.min(if g.start - delay > t { g.start - delay } else { g.end - delay });
                }
            }
            if next <= t {
                break;
            }
            let mid = t + (next - t) * 0.5;
            if crate::intersects(self.gaps, mid, mid) {
                out.missing += next - t;
            } else if pending_stable.first().is_some_and(|w| w.0 <= mid) {
                out.unstable += next - t;
                out.excluded += next - t;
            } else if pending.first().is_some_and(|w| w.0 <= mid) || self.conditions.iter().any(|c| !c.accepts(mid, self.gaps)) {
                out.excluded += next - t;
            } else if let Some((x, y)) = self.axes(mid) {
                if let Some(point) = self.map.locate_validated(x, y) {
                    let cols = self.map.x.values.len();
                    let nearest = point.row.round() as usize * cols + point.col.round() as usize;
                    let i = point.row.floor() as usize * cols + point.col.floor() as usize;
                    let (x, y) = (point.col.fract(), point.row.fract());
                    let support = [(i, (1. - x) * (1. - y)), (i + 1, x * (1. - y)), (i + cols, (1. - x) * y), (i + cols + 1, x * y)];
                    let reference = match self.target {
                        Some(s) => s.at(mid, self.gaps),
                        None => Some(point.value),
                    };
                    let pair = transform.and_then(|(scale, offset)| {
                        let measured = self.measured?.at(mid, self.gaps)? * scale + offset;
                        let err = measured - reference?;
                        err.is_finite().then_some((measured, err))
                    });
                    let n = observations.filter(|_| self.measured.is_none() || pair.is_some()).map_or(0, |s| s.observations_at(t));
                    let mut assign = |index, weight| {
                        let bin: &mut Bin = &mut out.cells[index];
                        bin.raw_observations += n;
                        bin.observations += usize::from(n > 0);
                        bin.add(t, next, weight, pair, &support);
                    };
                    if weighted {
                        for (index, w) in support {
                            if w > 0. {
                                assign(index, w);
                            }
                        }
                    } else {
                        assign(nearest, 1.);
                    }
                } else {
                    out.outside += next - t;
                }
            } else {
                out.missing += next - t;
            }
            t = next;
        }
        // The inclusive endpoint is visible as a raw reading only. It carries no weight.
        if let Some(signal) = observations
            && let Some(point) = self.point(end)
            && (self.measured.is_none() || (transform.is_some() && self.target.is_none_or(|target| target.at(end, self.gaps).is_some())))
            && signal.at(end, self.gaps).is_some()
        {
            let index = point.row.round() as usize * self.map.x.values.len() + point.col.round() as usize;
            out.cells[index].raw_observations += signal.observations_at(end);
        }
        out
    }
}

pub fn numeric(t: f64, value: f64) -> Sample {
    Sample { t, value: Some(value), ..Default::default() }
}

/// Histogram of valid time held at each value, bounded by next sample, first
/// gap, expiry and viewport. The final bin includes the upper bound.
pub struct Histogram {
    pub low: f64,
    pub high: f64,
    pub seconds: [f64; 24],
    pub first_visit: [Option<f64>; 24],
    pub mean: f64,
}
pub fn histogram(ch: &Channel, gaps: &[Gap], start: f64, end: f64) -> Option<Histogram> {
    let i = ch.index_at(start).unwrap_or(0);
    let age = ch.max_age();
    let values = || {
        ch.samples[i..].iter().take_while(|s| s.t < end).enumerate().filter_map(|(j, s)| {
            let value = s.number()?;
            let t = start.max(s.t);
            let next = ch.samples.get(i + j + 1).map_or(end, |s| s.t);
            let gap = gaps.get(gaps.partition_point(|g| g.end <= s.t)).map_or(end, |g| g.start);
            let dt = end.min(s.t + age).min(next).min(gap) - t;
            (dt > 0.).then_some((value, t, dt))
        })
    };
    let (low, high) = values().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (v, _, _)| (a.min(v), b.max(v)));
    if !low.is_finite() {
        return None;
    }
    let mut out = Histogram { low, high, seconds: [0.; 24], first_visit: [None; 24], mean: 0. };
    for (v, t, dt) in values() {
        let bin = if low == high { 0 } else { (((v - low) / (high - low) * 24.) as usize).min(23) };
        out.seconds[bin] += dt;
        out.first_visit[bin].get_or_insert(t);
        out.mean += v * dt;
    }
    out.mean /= out.seconds.iter().sum::<f64>();
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Axis;
    #[test]
    fn histogram_clips_before_first_visible_sample_and_excludes_gaps() {
        let ch = Channel { samples: vec![numeric(0., 1.), numeric(0.8, 3.), numeric(0.81, 3.)], ..Default::default() };
        let gaps = [Gap { start: 0.4, end: 0.7, ..Default::default() }];
        let h = histogram(&ch, &gaps, 0.2, 1.2).unwrap();
        assert_eq!(h.first_visit[0], Some(0.2));
        assert!((h.seconds[23] - 0.4).abs() < 1e-8);
        assert!((h.seconds.iter().sum::<f64>() - 0.6).abs() < 1e-8);
        assert!((h.mean - 7. / 3.).abs() < 1e-8);
    }
    fn map() -> MapSnapshot {
        MapSnapshot {
            x: Axis { values: vec![1000., 2000., 4000.], ..Default::default() },
            y: Axis { values: vec![80., 40.], ..Default::default() },
            values: vec![10., 20., 40., 20., 30., 50.],
            ..Default::default()
        }
    }
    #[test]
    fn duplicate_times_and_final_readings_cannot_unlock_a_review() {
        let m = MapSnapshot {
            x: Axis { values: vec![0.], ..Default::default() },
            y: Axis { values: vec![0.], ..Default::default() },
            unit: "kPa".into(),
            values: vec![100.],
            ..Default::default()
        };
        let sensor = Channel {
            unit: "kPa".into(),
            samples: vec![numeric(0., 200.), numeric(0., 50.), numeric(0., 110.), numeric(0.1, 900.)],
            ..Default::default()
        };
        let inputs =
            Inputs { map: &m, x: None, y: None, gaps: &[], target: None, measured: Some(Signal::raw(&sensor)), conditions: vec![] };
        let c = inputs.coverage(0., 0.1);
        let b = &c.cells[0];
        assert_eq!((b.raw_observations, b.observations), (4, 1));
        assert_eq!((b.mean(), b.spread(), b.error_seconds), (Some(10.), Some(0.), 0.1));
    }

    #[test]
    fn replay_interpolates_and_stability_excludes_a_slow_ramp_and_live_tail() {
        let m = MapSnapshot {
            x: Axis { values: vec![0., 100.], ..Default::default() },
            y: Axis { values: vec![0.], ..Default::default() },
            values: vec![100., 100.],
            unit: "kPa".into(),
            ..Default::default()
        };
        let series = |f: fn(f64) -> f64| Channel {
            unit: "kPa".into(),
            samples: (0..=40)
                .map(|i| {
                    let t = i as f64 / 10.;
                    numeric(t, f(t))
                })
                .collect(),
            ..Default::default()
        };
        let ramp = series(|t| t.min(2.));
        let sensor = series(|_| 110.);
        for at in [49.999, 50.001] {
            let mut x = series(|_| 0.);
            for p in &mut x.samples {
                p.value = Some(at);
            }
            let rule = Condition { signal: Signal::raw(&ramp), low: 0., high: 3., step: 1., radius: 0.2, stable: 0.5, max_rate: 0.2 };
            let inputs = Inputs {
                map: &m,
                x: Some(Signal::raw(&x)),
                y: None,
                measured: Some(Signal::raw(&sensor)),
                target: None,
                conditions: vec![rule],
                gaps: &[],
            };
            assert!(inputs.point(1.).is_none() && inputs.point(3.).is_some() && inputs.point(3.9).is_none());
            let c = inputs.coverage_mode(0., 4., true);
            assert!((c.unstable - 3.).abs() < 1e-8);
            for b in c.cells {
                assert!((b.error_seconds - 0.5).abs() < 0.001);
                assert!((b.mean().unwrap() - 10.).abs() < 1e-8);
                assert_eq!(b.observations, 10);
                assert!((b.coefficients[0].1 / b.error_seconds - 0.5).abs() < 0.001);
                assert!((b.coefficients.iter().map(|v| v.1).sum::<f64>() - b.error_seconds).abs() < 1e-8);
            }
        }
    }
    #[test]
    fn uneven_and_falling_axes() {
        let m = map();
        assert_eq!(m.locate(2500., 60.), Some(Point { col: 1.25, row: 0.5, value: 30. }));
        assert_eq!(m.locate(4000., 40.).unwrap().value, 50.);
        assert!(m.locate(4001., 40.).is_none());
        assert!(m.locate(1000., 39.).is_none());
        assert!(m.locate(1000., f64::NAN).is_none());
    }
    #[test]
    fn counts_elapsed_time_and_excludes_gaps() {
        let x = Channel { samples: vec![numeric(0., 1000.), numeric(1., 2000.), numeric(2., 4050.)], ..Default::default() };
        let y = Channel { samples: (0..=300).map(|v| numeric(v as f64 / 100., 80.)).collect(), ..Default::default() };
        let gaps = [Gap { start: 0.5, end: 0.7, reason: String::new() }];
        let m = map();
        let input = Inputs {
            map: &m,
            x: Some(Signal::raw(&x)),
            y: Some(Signal::raw(&y)),
            measured: None,
            target: None,
            gaps: &gaps,
            conditions: vec![],
        };
        let c = input.coverage(0., 3.);
        assert_eq!(c.missing, 0.5); // X has no fresh observation until 1 s.
        assert_eq!(c.cells[0].seconds, 0.5);
        assert_eq!(c.cells[1].seconds, 1.);
        assert_eq!(c.cells[1].visits.len(), 1);
        assert_eq!(c.outside, 1.);
        assert_eq!(conversion("bar", "kPa"), Some((100., 0.)));
        assert!(conversion("lambda", "AFR").is_none());
    }

    #[test]
    fn conjunctive_filters_exclude_gaps_and_both_sides_of_steps_without_inventing_samples() {
        let values =
            |a: &[f64]| Channel { samples: a.iter().enumerate().map(|(i, v)| numeric(i as f64, *v)).collect(), ..Default::default() };
        let speed = values(&[1000., 1000., 1000., 1000., 1000., 1000.]);
        let temp = values(&[75., 85., 85., 85., 85., 85.]);
        let state = values(&[1., 1., 1., 1., 0., 1.]);
        let load = values(&[80., 80., 40., 40., 40., 40.]);
        let actual = Channel { unit: "kPa".into(), ..values(&[10., 11., 22., 23., 24., 25.]) };
        let gaps = [Gap { start: 3.5, end: 3.7, ..Default::default() }];
        let m = MapSnapshot { unit: "kPa".into(), ..map() };
        let cond = |signal, low, high| Condition { signal, low, high, step: 0., radius: 0., stable: 0., max_rate: 0. };
        let input = Inputs {
            map: &m,
            x: Some(Signal::raw(&speed)),
            y: Some(Signal::raw(&load)),
            measured: Some(Signal::raw(&actual)),
            target: None,
            gaps: &gaps,
            conditions: vec![
                cond(Signal::raw(&speed), 900., 1100.),
                cond(Signal::raw(&temp), 80., 90.),
                cond(Signal::raw(&state), 1., 1.),
                Condition { step: 30., radius: 0.25, ..cond(Signal::raw(&load), 0., 100.) },
            ],
        };
        for t in [0.1, 1.75, 2., 2.24, 3.6, 3.9, 4.1] {
            assert!(input.point(t).is_none(), "{t}");
        }
        for t in [1., 1.74, 2.25, 3., 5.] {
            assert!(input.point(t).is_some(), "{t}");
        }
        let c = input.coverage(0., 6.);
        let final_sample = input.coverage(5., 5.);
        assert_eq!(final_sample.cells[3].raw_observations, 1);
        assert_eq!(final_sample.cells[3].observations, 0);
        assert_eq!(final_sample.cells[3].seconds, 0.);
        assert_eq!(c.cells[0].seconds, 0.75);
        assert_eq!(c.cells[0].observations, 1);
        assert_eq!(c.cells[3].seconds, 2.25);
        assert_eq!(c.cells[3].observations, 2);
        assert!(c.cells[3].spread().unwrap() > 0.);
        assert_eq!(c.cells[2].observations, 0);
        assert!((c.missing + c.excluded - 3.).abs() < 1e-12);
    }
}
