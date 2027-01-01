//! Descriptive diagnostics only. An intentional discontinuity can be the
//! largest local deviation on an otherwise smooth surface.
use super::*;

#[derive(Default)]
struct Numbers {
    count: usize,
    min: Option<f64>,
    max: Option<f64>,
    mean: f64,
}

impl Numbers {
    fn add(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        self.count += 1;
        let n = self.count as f64;
        self.mean = self.mean * ((n - 1.0) / n) + value / n;
        self.min = Some(self.min.map_or(value, |v| v.min(value)));
        self.max = Some(self.max.map_or(value, |v| v.max(value)));
    }
}

#[derive(Default)]
pub(super) struct Stats {
    current: Numbers,
    original: Numbers,
    count: usize,
    changed: usize,
    outside: usize,
    max_delta: Option<f64>,
}

impl Stats {
    pub(super) fn add(&mut self, map: &MapDef, raw: u32, before: u32) {
        let current = map.value_of(raw);
        let original = map.value_of(before);
        self.current.add(current);
        self.original.add(original);
        self.count += 1;
        self.changed += usize::from(raw != before);
        self.outside += usize::from(current.is_finite() && !map.bounds.contains(current));
        let delta = (current - original).abs();
        if delta.is_finite() {
            self.max_delta = Some(self.max_delta.unwrap_or(0.0).max(delta));
        }
    }

    pub(super) fn report(&self) -> Value {
        json!({
            "count":self.count,"changed":self.changed,"invalid":self.count-self.current.count,
            "min":self.current.min,"max":self.current.max,"mean":(self.current.count>0).then_some(self.current.mean),
            "outsideBounds":self.outside,"maxAbsDelta":self.max_delta,
            "original":{"min":self.original.min,"max":self.original.max,"invalid":self.count-self.original.count}
        })
    }
}

#[derive(Default)]
struct Peak(Option<(usize, usize, f64)>);

impl Peak {
    fn add(&mut self, r: usize, c: usize, value: f64) {
        if value.is_finite() && self.0.is_none_or(|(_, _, prev)| value.abs() > prev.abs()) {
            self.0 = Some((r, c, value));
        }
    }
    fn report(&self) -> Value {
        self.0.map_or(Value::Null, |(r, c, v)| json!({"row":r,"column":c,"value":v}))
    }
}

#[derive(Default)]
struct Ranked(Vec<(usize, usize, f64)>);

impl Ranked {
    fn add(&mut self, r: usize, c: usize, slope_change: f64) {
        if !slope_change.is_finite() {
            return;
        }
        let index = self.0.partition_point(|(_, _, v)| v.abs() >= slope_change.abs());
        if index < 3 {
            self.0.insert(index, (r, c, slope_change));
            self.0.truncate(3);
        }
    }
    fn report(&self) -> Vec<Value> {
        self.0.iter().map(|(r, c, v)| json!({"row":r,"column":c,"value":v})).collect()
    }
}

fn direction(map: &MapDef, image: &Image, region: &Region, dir: AxisDir, delta: bool) -> Value {
    let (points, [first, last], [start, end]) = match dir {
        AxisDir::X => (&region.x.current, region.columns, region.rows),
        AxisDir::Y => (&region.y.current, region.rows, region.columns),
    };
    if points.len() < 2 {
        return Value::Null;
    }
    // Include the adjacent cell just outside either edge when measuring
    // jumps and slope changes. Only centres inside the selection are ranked.
    let begin = first.saturating_sub(1);
    let end_index = (last + 1).min(points.len() - 1);
    let segment = &points[begin..=end_index];
    let by_axis = !matches!(map.axis(dir).source, AxisSource::Index)
        && segment.iter().all(|x| x.is_finite())
        && (points[end_index] - points[begin]).is_finite()
        && (segment.windows(2).all(|w| w[1] > w[0]) || segment.windows(2).all(|w| w[1] < w[0]));
    let mut step = Peak::default();
    let mut deviation = Peak::default();
    let mut slope_changes = Ranked::default();
    let step_scale = if by_axis && map.axis(dir).unit.eq_ignore_ascii_case("rpm") { 1000.0 } else { 1.0 };
    let mut abs = Numbers::default();
    let mut extrema = 0usize;
    let mut skipped = 0usize;
    for line in start..=end {
        let coord = |i| match dir {
            AxisDir::X => (line, i),
            AxisDir::Y => (i, line),
        };
        let read = |i| {
            let (r, c) = coord(i);
            let current = map.value_at(image, r, c)?;
            if delta {
                let value = current - map.value_of(map.original_raw_at(image, r, c)?);
                value.is_finite().then_some(value)
            } else {
                Some(current)
            }
        };
        let mut prev = read(begin);
        let mut here = read(begin + 1);
        for i in begin + 1..=end_index {
            let next = if i < end_index { read(i + 1) } else { None };
            let (r, c) = coord(i);
            if let (Some(a), Some(b)) = (prev, here) {
                step.add(r, c, b - a);
            }
            if i < end_index {
                if let (Some(a), Some(b), Some(d)) = (prev, here, next) {
                    let (left, right) = if by_axis { (points[i] - points[i - 1], points[i + 1] - points[i]) } else { (1.0, 1.0) };
                    let w = left / (left + right);
                    slope_changes.add(r, c, ((d - b) / right - (b - a) / left) * step_scale);
                    let error = b - (a * (1.0 - w) + d * w);
                    deviation.add(r, c, error);
                    abs.add(error.abs());
                    extrema += usize::from((a < b && b > d) || (a > b && b < d));
                } else {
                    skipped += 1;
                }
            }
            prev = here;
            here = next;
        }
    }
    json!({
        "spacing":if by_axis { "axis" } else { "index" },
        "slopeChanges":slope_changes.report(),"slopePer":step_scale,
        "largestStep":step.report(),"largestDeviation":deviation.report(),
        "meanAbsDeviation":(abs.count>0).then_some(abs.mean),"localExtrema":extrema,"skippedTriples":skipped
    })
}

pub(super) fn analyse(map: &MapDef, image: &Image, region: &Region) -> Value {
    if map.bits.is_some() || map.value_table.is_some() || !map.value_texts.is_empty() || map.cells() == 1 {
        return json!({"unavailable":"Surface diagnostics require a continuous numeric curve or table."});
    }
    let delta = if map.axis_changed(AxisDir::X, image) || map.axis_changed(AxisDir::Y, image) {
        json!({"unavailable":"Breakpoints differ from Original."})
    } else {
        json!({"x":direction(map,image,region,AxisDir::X,true),"y":direction(map,image,region,AxisDir::Y,true)})
    };
    json!({
        "x":direction(map,image,region,AxisDir::X,false),"y":direction(map,image,region,AxisDir::Y,false),
        "delta":delta,
        "meaning":"X and Y analyse current values. Delta analyses changes from Original. Includes one neighbour beyond each selected edge. Step is the change from the preceding cell. Deviation is the value minus linear interpolation between neighbours. Slope changes are ranked by magnitude. The slopePer field gives the interval in axis units or indices."
    })
}
