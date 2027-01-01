//! Definition-only conversion. The origin metadata and alternative display
//! scales refer to raw storage and deliberately retain their own units.
use super::*;
use le_core::maps::{Axis, AxisSource};
use le_telemetry::conversion;

#[derive(Default)]
pub(super) struct Units {
    pub from: String,
    pub to: String,
    pub targets: [bool; 3],
}

impl Units {
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (label, text) in [("From", &mut self.from), ("To", &mut self.to)] {
                let id = ui.label(label).id;
                ui.add(egui::TextEdit::singleline(text).char_limit(64).desired_width(84.)).labelled_by(id);
            }
            for (name, on) in ["Values", "X", "Y"].into_iter().zip(&mut self.targets) {
                ui.checkbox(on, name);
            }
        });
        match self.scale() {
            Ok((a, b)) => {
                ui.label(format!("New value = old value × {a:.9} {b:+.9}"));
            }
            Err(e) => {
                ui.weak(e);
            }
        }
        ui.weak("Only matching units change. Storage, alternative scales and source metadata stay unchanged. A map is skipped if a requested conversion is unsupported.");
    }

    fn scale(&self) -> Result<(f64, f64), String> {
        let (from, to) = (self.from.trim(), self.to.trim());
        if from.is_empty() || to.is_empty() || from.eq_ignore_ascii_case(to) {
            return Err("Enter two different units, for example kPa and bar or °C and °F.".into());
        }
        if !self.targets.contains(&true) {
            return Err("Choose values or an axis.".into());
        }
        conversion(from, to)
            .filter(|(a, b)| a.is_finite() && *a > 0. && b.is_finite())
            .ok_or_else(|| "Unknown or incompatible unit pair.".into())
    }

    pub(super) fn apply(&self, m: &mut MapDef) -> Result<(), String> {
        let (a, b) = self.scale()?;
        let matches = |i: usize, u: &str| self.targets[i] && u.trim().eq_ignore_ascii_case(self.from.trim());
        let display = |v: f64| v * a + b;
        let precision = |dp: &mut Option<u8>| {
            if let Some(n) = dp {
                *n = n.saturating_add((-a.log10()).ceil().max(0.) as u8).min(8);
            }
        };
        let mut any = false;
        if matches(0, &m.unit) {
            if m.formula.is_some() || m.value_table.is_some() || !m.value_texts.is_empty() {
                return Err("Values use a formula or discrete labels. Review this map separately.".into());
            }
            m.factor *= a;
            m.offset = display(m.offset);
            m.bounds.min = m.bounds.min.map(display);
            m.bounds.max = m.bounds.max.map(display);
            m.step = m.step.map(|v| v * a);
            precision(&mut m.precision);
            m.unit = self.to.trim().into();
            any = true;
        }
        for (i, name, axis) in [(1, "X", &mut m.x_axis), (2, "Y", &mut m.y_axis)] {
            if !matches(i, &axis.unit) {
                continue;
            }
            match &mut axis.source {
                AxisSource::Index => return Err(format!("{name} is an index axis.")),
                AxisSource::Fixed { values } => values.iter_mut().for_each(|v| *v = display(*v)),
                AxisSource::Memory { factor, offset, formula, .. } | AxisSource::EmbeddedInRow { factor, offset, formula, .. } => {
                    if formula.is_some() {
                        return Err(format!("{name} uses a custom formula."));
                    }
                    *factor *= a;
                    *offset = display(*offset);
                }
            }
            axis.unit = self.to.trim().into();
            precision(&mut axis.precision);
            any = true;
        }
        if !any {
            return Err("No matching unit on the chosen fields.".into());
        }
        Ok(())
    }
}

fn axis_description(axis: &Axis) -> String {
    let source = match &axis.source {
        AxisSource::Fixed { values } => {
            format!("{} points, first {} to last {}", values.len(), values.first().unwrap_or(&0.), values.last().unwrap_or(&0.))
        }
        AxisSource::Memory { factor, offset, .. } | AxisSource::EmbeddedInRow { factor, offset, .. } => format!("× {factor} {offset:+}"),
        AxisSource::Index => "index".into(),
    };
    format!("{source} {}", axis.unit)
}

pub(super) fn details(ui: &mut egui::Ui, old: &MapDef, m: &MapDef) {
    let values = |m: &MapDef| {
        format!(
            "× {} {:+} {} · limits {} · step {}",
            m.factor,
            m.offset,
            m.unit,
            m.bounds.label(),
            m.step.map_or("raw".into(), |s| s.to_string())
        )
    };
    if old.unit != m.unit {
        ui.label(format!("Values   {} → {}", values(old), values(m)));
    }
    for (name, a, b) in [("X", &old.x_axis, &m.x_axis), ("Y", &old.y_axis, &m.y_axis)] {
        if a != b {
            ui.label(format!("{name}   {} → {}", axis_description(a), axis_description(b)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, Image, maps::AxisDir};
    #[test]
    fn conversions_preserve_bytes_scale_bounds_steps_and_skip_unrelated_or_locked_definitions() {
        let mut pack = Pack::new("test", Origin::User);
        let mut m = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U8);
        m.unit = "kPa".into();
        m.precision = Some(0);
        m.bounds.min = Some(0.);
        m.bounds.max = Some(200.);
        m.step = Some(2.);
        m.x_axis.unit = "kPa".into();
        m.x_axis.source = AxisSource::Memory { address: 2, storage: DataMode::U8, signed: false, factor: 2., offset: 10., formula: None };
        let mut unrelated = m.clone();
        unrelated.unit = "rpm".into();
        unrelated.x_axis = Axis::default();
        let mut locked = m.clone();
        locked.read_only = true;
        pack.maps = vec![m, unrelated.clone(), locked.clone()];
        let mut editor = Editor::new(vec![(0, 0), (0, 1), (0, 2)]);
        editor.convert = true;
        editor.units = Units { from: "kPa".into(), to: "bar".into(), targets: [true; 3] };
        let changes = editor.changes(&[(&pack, true)], "e", 4);
        let after = &changes[0].1.as_ref().unwrap().maps;
        let image = Image::new(vec![100, 110, 45, 95]);
        assert_eq!(after[0].value_at(&image, 0, 0), Some(1.));
        assert_eq!(after[0].axis_values(AxisDir::X, &image), [1., 2.]);
        assert_eq!(after[0].bounds.max, Some(2.));
        assert_eq!(after[0].step, Some(0.02));
        assert_eq!(after[0].precision, Some(2));
        assert_eq!(after[0].stored_for(1.), 100.);
        assert_eq!(after[1], unrelated);
        assert_eq!(after[2], locked);
        assert_eq!(pack.maps[0].value_at(&image, 0, 0), Some(100.));
        assert_eq!(image.data(), [100, 110, 45, 95]);
    }
    #[test]
    fn affine_conversion_preserves_zero_and_fixed_axis() {
        let mut m = MapDef::new("Temp", "e", 0, 2, 1, DataMode::U8);
        m.unit = "°C".into();
        m.offset = -40.;
        m.x_axis.unit = m.unit.clone();
        m.x_axis.source = AxisSource::Fixed { values: vec![0., 100.] };
        let mut op = Units { from: m.unit.clone(), to: "°F".into(), targets: [true; 3] };
        op.apply(&mut m).unwrap();
        assert!((m.value_of(40) - 32.).abs() < 1e-9);
        assert!((m.stored_for(32.) - 40.).abs() < 1e-9);
        let AxisSource::Fixed { values } = &m.x_axis.source else { panic!() };
        assert!((values[1] - 212.).abs() < 1e-9);
        op.to = "bar".into();
        assert!(op.scale().is_err());
    }
}
