use crate::{Channel, Gap, intersects};

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub slope: f64,
    pub intercept: f64,
    pub rms: f64,
    mean_x: f64,
    mean_y: f64,
}
impl Line {
    pub fn predict(&self, x: f64) -> f64 {
        self.slope.mul_add(x - self.mean_x, self.mean_y)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub line: Result<Line, &'static str>,
    pub paired: usize,
    pub excluded: usize,
}

/// Fit on every valid X observation, pairing Y by the same age, gap and
/// quality rules as the chart. Never use decimated display points.
pub fn linear_fit(x: &Channel, y: &Channel, gaps: &[Gap]) -> Fit {
    let (mut mx, mut my, mut xx, mut xy, mut yy) = (0., 0., 0., 0., 0.);
    let mut n = 0;
    for s in &x.samples {
        let Some(a) = s.number() else { continue };
        if intersects(gaps, s.t, s.t) {
            continue;
        }
        let Some(b) = y.at(s.t, gaps) else { continue };
        n += 1;
        let (dx, dy) = (a - mx, b - my);
        mx += dx / n as f64;
        my += dy / n as f64;
        xx += dx * (a - mx);
        xy += dx * (b - my);
        yy += dy * (b - my);
    }
    let line = if n < 2 {
        Err("Need two valid pairs")
    } else if xx <= 0. {
        Err("X is constant")
    } else {
        let slope = xy / xx;
        let intercept = (-slope).mul_add(mx, my);
        let error = (-slope).mul_add(xy, yy);
        if [xx, slope, intercept, error].iter().all(|v| v.is_finite()) {
            Ok(Line { slope, intercept, rms: (error.max(0.) / n as f64).sqrt(), mean_x: mx, mean_y: my })
        } else {
            Err("Values exceed the fit range")
        }
    };
    Fit { line, paired: n, excluded: x.samples.len() - n }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Quality, numeric};

    #[test]
    fn fit_uses_all_original_observations_and_excludes_gaps_and_stale_y() {
        let mut x = Channel {
            samples: (0..31000).map(|i| numeric(i as f64, if i % 2 == 0 { 0. } else { i as f64 })).collect(),
            ..Default::default()
        };
        let mut y =
            Channel { samples: x.samples.iter().map(|s| numeric(s.t, s.number().unwrap() * 2. + 3.)).collect(), ..Default::default() };
        x.samples[1].quality = Quality::Error;
        y.samples[10].quality = Quality::Unavailable;
        y.samples.truncate(30995);
        y.rate_hz = Some(100.);
        let gaps = [Gap { start: 23., end: 27., ..Default::default() }];
        let fit = linear_fit(&x, &y, &gaps);
        assert_eq!(fit.excluded, 11);
        let line = fit.line.unwrap();
        assert!((line.slope - 2.).abs() < 1e-10);
        assert!((line.intercept - 3.).abs() < 1e-8);
        assert!((line.predict(5.) - 13.).abs() < 1e-8);
        for sample in &mut x.samples {
            sample.value = Some(1.);
        }
        assert_eq!(linear_fit(&x, &y, &gaps).line.unwrap_err(), "X is constant");
    }

    #[test]
    fn residual_is_observed_minus_predicted() {
        let x = Channel { samples: vec![numeric(0., 0.), numeric(1., 1.), numeric(2., 2.)], ..Default::default() };
        let y = Channel { samples: vec![numeric(0., 4.), numeric(1., 3.), numeric(2., 8.)], ..Default::default() };
        let line = linear_fit(&x, &y, &[]).line.unwrap();
        assert_eq!(3. - line.predict(1.), -2.);
        assert!((line.rms - 2f64.sqrt()).abs() < 1e-10);
    }
}
