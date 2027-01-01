//! Project a map definition into the units chosen for one window. The normal
//! value, axis, graph, copy and edit paths then share the same conversion.

use super::{Axis, AxisSource, Bounds, Formula, MapDef};

/// A compatible unit and its conversion from the definition's engineering
/// values. Steps are differences, so only the scale applies to them.
#[derive(Clone, Copy)]
pub struct DisplayUnit<'a> {
    pub unit: &'a str,
    pub scale: f64,
    pub offset: f64,
}

impl DisplayUnit<'_> {
    fn value(self, n: f64) -> f64 {
        n * self.scale + self.offset
    }

    fn digits(self, old: usize) -> u8 {
        // A 1 kPa increment needs two places in bar. For non-decimal
        // ratios (e.g. PSI), keep at least three and distinguish each step.
        let step = self.scale * 10f64.powi(-(old as i32));
        let needed = (-step.log10()).ceil().clamp(0., 12.) as u8;
        (needed..=12)
            .find(|&d| {
                let integral = |n: f64| {
                    let v = n * 10f64.powi(i32::from(d));
                    (v - v.round()).abs() < 1e-9
                };
                integral(step) && integral(self.offset)
            })
            .filter(|&d| d <= needed.max(6))
            .unwrap_or(needed.max(3))
    }

    fn convert(self, factor: &mut f64, offset: &mut f64, formula: &mut Option<Formula>) -> Result<(), String> {
        *factor *= self.scale;
        *offset = self.value(*offset);
        if !factor.is_finite() || *factor == 0. || !offset.is_finite() {
            return Err("The display conversion is outside the numeric range.".into());
        }
        if let Some(f) = formula {
            // In the expression language the only identifier containing a
            // 'y' is the inverse's variable. Keep the expression parser's
            // normal length and nesting checks for the composed expression.
            let shown = format!("({}) * {} + ({})", f.to_shown(), self.scale, self.offset);
            let y = format!("((y - ({})) / {})", self.offset, self.scale);
            let inverse = f.to_stored().map(|s| s.replace('y', &y));
            let converted = Formula::new(shown, inverse);
            converted.check()?;
            *f = converted;
        }
        Ok(())
    }

    fn axis(self, axis: &mut Axis) -> Result<(), String> {
        axis.precision = Some(self.digits(axis.digits()));
        axis.unit = self.unit.into();
        match &mut axis.source {
            AxisSource::Index => return Err("An index has no engineering unit.".into()),
            AxisSource::Fixed { values } => {
                for v in values {
                    *v = self.value(*v);
                    if !v.is_finite() {
                        return Err("The converted breakpoint is outside the numeric range.".into());
                    }
                }
            }
            AxisSource::Memory { factor, offset, formula, .. } | AxisSource::EmbeddedInRow { factor, offset, formula, .. } => {
                self.convert(factor, offset, formula)?;
            }
        }
        Ok(())
    }
}

impl MapDef {
    /// Derive a temporary definition from the native one, in value, X, Y
    /// order. Do not write this copy back to the pack or use it for identity.
    pub fn in_display_units(&self, units: [Option<DisplayUnit<'_>>; 3]) -> Result<Self, String> {
        if units.iter().flatten().any(|u| !u.scale.is_finite() || u.scale <= 0.0 || !u.offset.is_finite() || u.unit.trim().is_empty()) {
            return Err("Invalid display unit conversion.".into());
        }
        let mut map = self.clone();
        if let Some(u) = units[0] {
            map.precision = Some(u.digits(self.digits()));
            map.unit = u.unit.into();
            u.convert(&mut map.factor, &mut map.offset, &mut map.formula)?;
            map.step = self.step.map(|s| s * u.scale);
            let bound = |v: f64| {
                // A representable limit must still compare equal after
                // composing floating point factors in a different order.
                if let Ok((raw, false)) = self.try_raw_for(v)
                    && self.value_of(raw) == v
                {
                    map.value_of(raw)
                } else {
                    u.value(v)
                }
            };
            map.bounds = Bounds { min: self.bounds.min.map(bound), max: self.bounds.max.map(bound) };
            if [map.bounds.min, map.bounds.max, map.step].into_iter().flatten().any(|v| !v.is_finite()) {
                return Err("A converted limit or step is outside the numeric range.".into());
            }
        }
        if let Some(x) = units[1] {
            x.axis(&mut map.x_axis)?;
        }
        if let Some(y) = units[2] {
            y.axis(&mut map.y_axis)?;
        }
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataMode, Image, edit::Op, maps::AxisDir};

    const KPA: DisplayUnit<'static> = DisplayUnit { unit: "kPa", scale: 100., offset: 0. };

    #[test]
    fn pressure_entry_limits_and_steps_are_in_the_chosen_unit() {
        let mut source = MapDef::new("Pressure", "e", 0, 1, 1, DataMode::U8);
        source.unit = "bar".into();
        source.factor = 0.01;
        source.offset = 0.5;
        source.step = Some(0.1);
        source.bounds = Bounds { min: Some(1.), max: Some(2.) };
        let map = source.in_display_units([Some(KPA), None, None]).unwrap();
        assert_eq!(map.format_number(100), "150");
        assert_eq!(map.raw_for(150.), (100, false));
        let image = Image::new(vec![100]);
        let edit = |op| map.propose(&image, [(0, 0)], &op);
        assert_eq!(edit(Op::Step(1)).unwrap().patches[0].after, [110]);
        assert_eq!(edit(Op::Set(200.)).unwrap().patches[0].after, [150]);
        assert!(edit(Op::Set(201.)).is_err());
        assert_eq!(source.unit, "bar");
        assert_eq!(source.value_of(100), 1.5);
        assert_eq!(image.changed_bytes(), 0);
    }

    #[test]
    fn fixed_and_stored_axes_use_separate_units_and_round_trip() {
        let mut source = MapDef::new("Example", "e", 2, 2, 2, DataMode::U8);
        source.x_axis.source =
            AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 0.01, offset: 0., formula: None };
        source.y_axis.source = AxisSource::Fixed { values: vec![0., 100.] };
        let fahrenheit = DisplayUnit { unit: "°F", scale: 1.8, offset: 32. };
        let map = source.in_display_units([None, Some(KPA), Some(fahrenheit)]).unwrap();
        let image = Image::new(vec![100, 125, 0, 0, 0, 0]);
        assert_eq!(map.axis_values(AxisDir::X, &image), [100., 125.]);
        assert_eq!(map.axis_values(AxisDir::Y, &image), [32., 212.]);
        assert_eq!(map.x_axis.raw_for(176.).unwrap(), (176, false));
        assert_eq!(map.value_of(100), 100.);
        assert_eq!(source.axis_values(AxisDir::X, &image), [1., 1.25]);
    }

    #[test]
    fn nonlinear_and_reciprocal_maps_keep_their_inverse_and_locks() {
        let mut m = MapDef::new("Example", "e", 0, 1, 1, DataMode::U8);
        let unit = DisplayUnit { unit: "°F", scale: 1.8, offset: 32. };
        m.set_formula(Some(Formula::new("x*x", Some("sqrt(y)".into()))));
        let view = m.in_display_units([Some(unit), None, None]).unwrap();
        assert_eq!(view.value_of(10), 212.);
        assert_eq!(view.try_raw_for(212.).unwrap(), (10, false));
        m.set_formula(Some(Formula::new("(x-10)^2", None)));
        assert!(m.in_display_units([Some(unit), None, None]).unwrap().locked().is_some());
        m.formula = None;
        m.factor = 4.;
        m.offset = 1.;
        m.pre_offset = 1.;
        m.reciprocal = true;
        let view = m.in_display_units([Some(KPA), None, None]).unwrap();
        assert_eq!(view.value_of(3), 200.);
        assert_eq!(view.try_raw_for(200.).unwrap(), (3, false));
    }
}
