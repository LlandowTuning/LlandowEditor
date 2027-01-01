//! Check the expression once, while compiling it. Add conversion steps to
//! the evaluation tree so live and recorded samples use identical arithmetic.
use super::*;

struct Term {
    tree: Expr,
    // None means a dimensionless decimal literal. The empty string represents
    // an unsupported product, which may be plotted only as unverified.
    label: Option<String>,
    verified: bool,
}

fn family(label: &str) -> Option<&'static str> {
    unit(label).map(|u| u.0)
}

fn binary(op: u8, l: Expr, r: Expr) -> Expr {
    Expr::Binary(op, Box::new(l), Box::new(r))
}

impl Term {
    fn converted(mut self, to: &str) -> Result<Self, String> {
        let Some(ref from) = self.label else { return Ok(self) };
        let (mul, add) = conversion(from, to).ok_or_else(|| format!("Incompatible quantities · {from} and {to}"))?;
        if mul != 1. {
            self.tree = binary(b'*', self.tree, Expr::Constant(mul));
        }
        if add != 0. {
            self.tree = binary(b'+', self.tree, Expr::Constant(add));
        }
        self.label = Some(to.into());
        Ok(self)
    }

    fn join(mut self, op: u8, mut rhs: Self) -> Result<Self, String> {
        let mut verified = self.verified && rhs.verified;
        let a = self.label.clone();
        let b = rhs.label.clone();
        let left = a.as_deref().and_then(family);
        let right = b.as_deref().and_then(family);
        let label = match (op, a.as_deref(), b.as_deref()) {
            (b'+' | b'-', Some(x), Some(y)) => match (left, right) {
                (Some("temp"), Some("temp")) => {
                    if op != b'-' {
                        return Err("Subtract two absolute temperatures to obtain a difference.".into());
                    }
                    rhs = rhs.converted(x)?;
                    Some(difference_unit(x).to_string())
                }
                (Some("temp"), Some("difference")) => {
                    rhs = rhs.converted(difference_unit(x))?;
                    a
                }
                (Some("difference"), Some("temp")) if op == b'+' => {
                    self = self.converted(difference_unit(y))?;
                    b
                }
                _ => {
                    rhs = rhs.converted(x)?;
                    a
                }
            },
            (b'+' | b'-', _, _) => a.or(b),
            (_, x, y)
                if [x, y]
                    .iter()
                    .flatten()
                    .any(|u| family(u) == Some("temp") && !matches!(u.to_ascii_lowercase().as_str(), "k" | "kelvin")) =>
            {
                return Err("Multiplication and division need an absolute zero. Convert temperatures to Kelvin or use differences.".into());
            }
            (_, _, None) => a,
            (b'*', None, _) => b,
            (b'/', Some(x), Some(y)) if (left.is_some() && left == right) || x == y && !x.is_empty() => {
                rhs = rhs.converted(x)?;
                Some("ratio".into())
            }
            (_, _, _) if right == Some("percent") => {
                rhs = rhs.converted("ratio")?;
                a.or_else(|| Some("ratio".into()))
            }
            (b'*', _, _) if left == Some("percent") => {
                self = self.converted("ratio")?;
                b
            }
            _ => {
                verified = false;
                Some(String::new())
            }
        };
        Ok(Self { tree: binary(op, self.tree, rhs.tree), label, verified })
    }
}

impl Expr {
    fn checked(self, inputs: &[&str]) -> Result<Term, String> {
        Ok(match self {
            Expr::Constant(_) => Term { tree: self, label: None, verified: true },
            Expr::Input(i) => {
                let label = inputs[i];
                Term { tree: self, label: Some(label.to_string()), verified: unit(label).is_some() }
            }
            Expr::Neg(inner) => {
                let mut v = inner.checked(inputs)?;
                v.tree = Expr::Neg(Box::new(v.tree));
                v
            }
            Expr::Binary(op, l, r) => l.checked(inputs)?.join(op, r.checked(inputs)?)?,
        })
    }
}

impl Recipe {
    /// Supported dimensions are checked strictly. Unknown products retain
    /// the selected input scales and require a separate operator review.
    pub(super) fn compile(&self) -> Result<(Expr, bool), String> {
        if self.inputs.is_empty() {
            return Err("Choose at least one measured channel.".into());
        }
        let labels: Vec<_> = self.inputs.iter().map(|i| i.unit.as_str()).chain(self.parameters.iter().map(|p| p.unit.as_str())).collect();
        let term = Expr::parse(&self.expression, labels.len())?.checked(&labels)?;
        if !term.verified {
            return Ok((term.tree, false));
        }
        let result = term.converted(self.unit.trim())?;
        Ok((result.tree, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn recipe(units: &[&str], expr: &str, out: &str) -> Recipe {
        Recipe {
            inputs: units.iter().map(|v| Input::from(&Channel { unit: v.to_string(), ..Default::default() })).collect(),
            expression: expr.into(),
            unit: out.into(),
            ..Default::default()
        }
    }
    fn calculate(recipe: Recipe, values: [f64; 2]) -> f64 {
        let (expr, verified) = recipe.compile().unwrap();
        assert!(verified);
        let mut x = [0.; MAX_INPUTS];
        x[..2].copy_from_slice(&values);
        expr.eval(&x).unwrap()
    }
    #[test]
    fn valid_units_are_converted_for_operands_and_result() {
        assert!((calculate(recipe(&["°F", "°C"], "A-B", "Δ°C"), [86., 20.]) - 10.).abs() < 1e-8);
        assert!((calculate(recipe(&["°C", "Δ°F"], "A+B", "°C"), [20., 18.]) - 30.).abs() < 1e-8);
        assert_eq!(calculate(recipe(&["kPa", "bar"], "(A+B)/2", "bar"), [100., 2.]), 1.5);
        assert_eq!(calculate(recipe(&["kPa", "bar"], "A/B", "%"), [50., 1.]), 50.);
        assert_eq!(calculate(recipe(&["%", "kPa"], "A*B", "kPa"), [50., 30.]), 15.);
    }
    #[test]
    fn invalid_known_units_cannot_be_overridden_as_custom() {
        for mut v in [
            recipe(&["rpm", "kPa"], "A+B", "kPa"),
            recipe(&["°F", "°C"], "A-B", "°C"),
            recipe(&["°F", "°C"], "A/B", "%"),
            recipe(&["bar"], "A", "rpm"),
        ] {
            v.reviewed = true;
            assert!(v.compile().is_err());
        }
        assert!(!recipe(&["kPa", "s"], "A/B", "kPa/s").compile().unwrap().1);
    }

    #[test]
    fn legacy_manual_conversions_require_review_and_unknown_products_are_visibly_unverified() {
        let mut log = Log {
            channels: vec![
                Channel { id: "pressure".into(), unit: "bar".into(), samples: vec![numeric(0., 1.)], ..Default::default() },
                Channel { id: "time".into(), unit: "s".into(), samples: vec![numeric(0., 2.)], ..Default::default() },
            ],
            ..Default::default()
        };
        let mut panel = Panel::default();
        let mut old = recipe(&["bar"], "100*A", "kPa");
        old.inputs[0] = Input::from(&log.channels[0]);
        assert!(panel.activate("Old", &old, &mut log).unwrap_err().contains("Review"));
        let mut product = recipe(&["bar", "s"], "A/B", "bar/s");
        product.inputs = log.channels.iter().map(Input::from).collect();
        let out = panel.activate("Custom", &product, &mut log).unwrap();
        assert!(unverified(&log.channels[out]));
        product.reviewed = true;
        let reviewed = panel.activate("Reviewed", &product, &mut log).unwrap();
        assert!(!unverified(&log.channels[reviewed]));
        assert_eq!(log.channels[reviewed].at(0., &[]), Some(0.5));
    }
}
