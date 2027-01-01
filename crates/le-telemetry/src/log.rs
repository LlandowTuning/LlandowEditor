use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Log {
    pub name: String,
    pub channels: Vec<Channel>,
    pub marks: Vec<Mark>,
    pub gaps: Vec<Gap>,
    /// Unix seconds for t=0, if the logger provides a wall clock.
    pub start_utc: Option<f64>,
    pub warnings: Vec<String>,
    pub format: String,
    pub dropped: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub source: String,
    pub id: String,
    pub name: String,
    pub unit: String,
    pub samples: Vec<Sample>,
    pub priority: Option<u16>,
    pub rate_hz: Option<f64>,
    pub states: Vec<(f64, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub t: f64,
    pub value: Option<f64>,
    pub text: Option<String>,
    pub raw: Option<i64>,
    pub quality: Quality,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    #[default]
    Good,
    Unavailable,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub t: f64,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub start: f64,
    pub end: f64,
    pub reason: String,
}

impl Sample {
    pub fn number(&self) -> Option<f64> {
        self.value.filter(|v| self.quality == Quality::Good && v.is_finite())
    }
}
impl Channel {
    pub fn key(&self) -> String {
        // Length-prefix the source so IDs containing separators cannot alias.
        format!("{}:{}{}", self.source.len(), self.source, self.id)
    }
    pub fn index_at(&self, t: f64) -> Option<usize> {
        self.samples.partition_point(|s| s.t <= t).checked_sub(1)
    }
    pub fn max_age(&self) -> f64 {
        self.rate_hz.filter(|hz| hz.is_finite() && *hz > 0.).map_or(1., |hz| (3. / hz).clamp(0.15, 15.))
    }
    pub fn sample_at(&self, t: f64, gaps: &[Gap]) -> Option<&Sample> {
        let s = &self.samples[self.index_at(t)?];
        if t - s.t > self.max_age() || intersects(gaps, s.t, t) {
            return None;
        }
        Some(s)
    }
    pub fn at(&self, t: f64, gaps: &[Gap]) -> Option<f64> {
        self.sample_at(t, gaps)?.number()
    }
    pub fn estimate_rate(&mut self) {
        if self.rate_hz.is_some() {
            return;
        }
        let mut dt: Vec<_> = self.samples.windows(2).take(1024).map(|s| s[1].t - s[0].t).filter(|dt| *dt > 0.0).collect();
        if !dt.is_empty() {
            let i = dt.len() / 2;
            dt.select_nth_unstable_by(i, f64::total_cmp);
            self.rate_hz = Some(1. / dt[i]);
        }
    }
}

/// Gaps are sorted and non-overlapping after normalisation.
pub fn intersects(gaps: &[Gap], start: f64, end: f64) -> bool {
    gaps.get(gaps.partition_point(|g| g.end <= start)).is_some_and(|g| g.start <= end)
}

impl Log {
    pub fn duration(&self) -> f64 {
        self.channels
            .iter()
            .filter_map(|c| c.samples.last().map(|s| s.t))
            .chain(self.marks.last().map(|m| m.t))
            .chain(self.gaps.last().map(|g| g.end))
            .fold(0., f64::max)
    }
    pub fn normalize(&mut self) {
        for ch in &mut self.channels {
            ch.samples.retain(|s| s.t.is_finite());
            if !ch.samples.is_sorted_by(|a, b| a.t <= b.t) {
                ch.samples.sort_by(|a, b| a.t.total_cmp(&b.t));
            }
            ch.estimate_rate();
        }
        self.marks.retain(|m| m.t.is_finite());
        self.marks.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.gaps.retain(|g| g.start.is_finite() && g.end.is_finite() && g.start < g.end);
        self.gaps.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.gaps.dedup_by(|next, prev| {
            if next.start > prev.end {
                return false;
            }
            prev.end = prev.end.max(next.end);
            if prev.reason != next.reason {
                prev.reason = "Recording interrupted".into();
            }
            true
        });
    }
}
