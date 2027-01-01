//! Scaling from examples: the straight line that comes closest to pairs of a
//! stored number and the value it stands for.

use super::two_point;

/// The most example pairs a fit takes.
pub const MAX_EXAMPLES: usize = 1000;

/// A straight line fitted to examples, and how far it is from each of them.
#[derive(Clone, Debug, PartialEq)]
pub struct LineFit {
    pub factor: f64,
    pub offset: f64,
    /// For each pair, in the order given: what the line shows less the value wanted.
    pub errors: Vec<f64>,
}

impl LineFit {
    pub fn value(&self, stored: f64) -> f64 {
        stored * self.factor + self.offset
    }

    /// The pair furthest from the line: its place in the list and its error.
    pub fn largest(&self) -> Option<(usize, f64)> {
        self.errors.iter().copied().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
    }
}

/// Fit `value = stored × factor + offset` to `(stored, value)` pairs by least
/// squares. Two pairs give the line through them ([`two_point`]).
pub fn fit_line(pairs: &[(f64, f64)]) -> Result<LineFit, String> {
    if pairs.len() < 2 {
        return Err("at least two pairs are needed".into());
    }
    if pairs.len() > MAX_EXAMPLES {
        return Err(format!("at most {MAX_EXAMPLES} pairs can be used"));
    }
    if pairs.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err("every pair must be two numbers".into());
    }
    if pairs.iter().all(|(x, _)| *x == pairs[0].0) {
        return Err("the stored numbers must differ".into());
    }
    // The line turns about a point it passes through: the first pair, or the means.
    let (factor, through) =
        if let [(xa, ya), (xb, yb)] = *pairs { (two_point(xa, ya, xb, yb)?.0, (xa, ya)) } else { least_squares(pairs)? };
    if !factor.is_finite() || !(through.1 - factor * through.0).is_finite() {
        return Err("the numbers are too large to fit".into());
    }
    Ok(tidied(pairs, factor, through))
}

/// The slope, and the means the fitted line passes through.
fn least_squares(pairs: &[(f64, f64)]) -> Result<(f64, (f64, f64)), String> {
    let n = pairs.len() as f64;
    let mean_x = pairs.iter().map(|p| p.0 / n).sum::<f64>();
    let mean_y = pairs.iter().map(|p| p.1 / n).sum::<f64>();
    // Measured from the means, so large stored numbers keep their digits.
    let (mut xx, mut xy) = (0.0, 0.0);
    for (x, y) in pairs {
        xx += (x - mean_x) * (x - mean_x);
        xy += (x - mean_x) * (y - mean_y);
    }
    let slope = xy / xx;
    let most_x = pairs.iter().map(|p| p.0.abs()).fold(0.0, f64::max);
    if (slope * most_x).abs() <= noise(pairs) {
        return Err("the values do not change with the stored numbers, so the factor would be 0".into());
    }
    Ok((slope, (mean_x, mean_y)))
}

/// Below this a number is what is left of rounding, not part of the scaling.
fn noise(pairs: &[(f64, f64)]) -> f64 {
    1e-12 * pairs.iter().map(|p| p.1.abs()).fold(0.0, f64::max)
}

/// The fit written with the fewest digits that fit as well: a computed
/// 0.7500000000000001 is 0.75 and 0.09999999999999999 is 0.1, while a factor
/// such as 1/65535 keeps the digits it needs to meet its examples.
fn tidied(pairs: &[(f64, f64)], factor: f64, through: (f64, f64)) -> LineFit {
    let noise = noise(pairs);
    let line = |digits: Option<usize>| {
        let round = |v: f64| digits.map_or(v, |d| format!("{v:.*e}", d - 1).parse().unwrap_or(v));
        let factor = round(factor);
        let offset = through.1 - factor * through.0;
        let mut fit = LineFit { factor, offset: if offset.abs() <= noise { 0.0 } else { round(offset) }, errors: Vec::new() };
        fit.errors = pairs.iter().map(|(x, y)| fit.value(*x) - y).collect();
        fit
    };
    let worst = |fit: &LineFit| fit.largest().map_or(0.0, |(_, e)| e.abs());
    let exact = line(None);
    // A tenth of the noise: rounding may not cost what an example can show.
    let allowed = worst(&exact) + noise / 10.0;
    [12, 15].into_iter().map(|digits| line(Some(digits))).find(|fit| fit.factor != 0.0 && worst(fit) <= allowed).unwrap_or(exact)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pairs_give_the_line_through_them() {
        let fit = fit_line(&[(0.0, -40.0), (200.0, 60.0)]).unwrap();
        assert_eq!((fit.factor, fit.offset), (0.5, -40.0));
        assert_eq!(fit.errors, [0.0, 0.0]);
        assert_eq!(fit.value(100.0), 10.0);
    }

    #[test]
    fn more_pairs_on_a_line_find_it_and_leave_no_rounding_dust() {
        let pairs: Vec<_> = [0.0, 100.0, 1000.0, 65535.0].map(|x| (x, x * 0.75 - 48.0)).to_vec();
        let fit = fit_line(&pairs).unwrap();
        assert_eq!((fit.factor, fit.offset), (0.75, -48.0));
        let through_zero = fit_line(&[(10.0, 1.0), (20.0, 2.0), (30.0, 3.0)]).unwrap();
        assert_eq!((through_zero.factor, through_zero.offset), (0.1, 0.0));
        let small = fit_line(&[(0.0, 0.0), (1.0, 2e-10), (3.0, 6e-10)]).unwrap();
        assert_eq!(small.factor, 2e-10, "a small factor is kept");
    }

    #[test]
    fn a_factor_keeps_the_digits_its_examples_need_and_no_more() {
        // 1/65535 has no short form: cut to 12 digits it would miss its own examples.
        let pairs: Vec<_> = [0.0, 1.0, 32768.0, 65535.0].map(|x| (x, x / 65535.0)).to_vec();
        let fit = fit_line(&pairs).unwrap();
        assert!((fit.factor - 1.0 / 65535.0).abs() < 1e-19, "{}", fit.factor);
        assert!(fit.largest().unwrap().1.abs() < 1e-14, "{:?}", fit.largest());
        assert_eq!(fit.offset, 0.0);
        // Two pairs are tidied as more are.
        let two = fit_line(&[(1.0, 0.1), (3.0, 0.3)]).unwrap();
        assert_eq!((0.3 - 0.1) / 2.0, 0.09999999999999999, "what the division gives");
        assert_eq!((two.factor, two.offset), (0.1, 0.0));
        let exact = fit_line(&[(0.0, 0.0), (65535.0, 1.0)]).unwrap();
        assert!(exact.errors.iter().all(|e| e.abs() < 1e-14), "{:?}", exact.errors);
    }

    #[test]
    fn pairs_off_the_line_are_fitted_with_the_least_squared_error() {
        // By hand: means 1 and 2, slope 3/2, offset 1/2.
        let fit = fit_line(&[(0.0, 1.0), (1.0, 1.0), (2.0, 4.0)]).unwrap();
        assert_eq!((fit.factor, fit.offset), (1.5, 0.5));
        assert_eq!(fit.errors, [-0.5, 1.0, -0.5]);
        assert_eq!(fit.largest(), Some((1, 1.0)));
        // The same stored number twice is fine as long as another differs.
        let repeated = fit_line(&[(0.0, 1.0), (0.0, 3.0), (2.0, 6.0)]).unwrap();
        assert_eq!((repeated.factor, repeated.offset), (2.0, 2.0));
    }

    #[test]
    fn examples_that_say_nothing_about_the_scaling_are_refused() {
        assert!(fit_line(&[]).unwrap_err().contains("two pairs"));
        assert!(fit_line(&[(1.0, 2.0)]).unwrap_err().contains("two pairs"));
        assert!(fit_line(&[(5.0, 1.0), (5.0, 2.0)]).unwrap_err().contains("must differ"));
        assert!(fit_line(&[(5.0, 1.0), (5.0, 2.0), (5.0, 3.0)]).unwrap_err().contains("must differ"));
        assert!(fit_line(&[(1.0, 3.0), (2.0, 3.0)]).unwrap_err().contains("would be 0"));
        assert!(fit_line(&[(1.0, 3.3), (2.0, 3.3), (4.0, 3.3)]).unwrap_err().contains("would be 0"));
        assert!(fit_line(&[(1.0, f64::NAN), (2.0, 3.0)]).unwrap_err().contains("numbers"));
        assert!(fit_line(&[(-f64::MAX, 1.0), (f64::MAX, 2.0), (0.0, 1.0)]).is_err());
        assert!(fit_line(&vec![(1.0, 1.0); MAX_EXAMPLES + 1]).unwrap_err().contains("at most"));
    }
}
