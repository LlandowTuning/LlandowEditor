//! Value conversions selectable without changing a stored definition.
use super::*;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NamedScale {
    pub name: String,
    #[serde(default)]
    pub unit: String,
    pub formula: Formula,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub precision: Option<u8>,
    #[serde(default, skip_serializing_if = "Bounds::is_none")]
    pub bounds: Bounds,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
}

impl MapDef {
    pub(super) fn validate_scales(&self) -> Result<(), String> {
        if self.scales.len() > 128 {
            return Err("More than 128 named scales".into());
        }
        let mut names = std::collections::BTreeSet::new();
        for s in &self.scales {
            let name = s.name.trim();
            if name.is_empty()
                || name.len() > 256
                || s.unit.len() > 256
                || name != s.name
                || name.eq_ignore_ascii_case("Raw")
                || name.eq_ignore_ascii_case("Definition")
                || !names.insert(name.to_lowercase())
            {
                return Err(format!("Invalid or duplicate scale name or unit on {name}"));
            }
            if s.precision.is_some_and(|d| d > 8)
                || [s.bounds.min, s.bounds.max].into_iter().flatten().any(|n| !n.is_finite())
                || matches!((s.bounds.min,s.bounds.max),(Some(min),Some(max)) if min>max)
            {
                return Err(format!("Invalid precision or limits on {name}"));
            }
            s.formula.check().map_err(|e| format!("Invalid scale {name} · {e}"))?;
        }
        Ok(())
    }

    /// Project directly from the stored definition. Raw values keep the
    /// storage's signedness and bit mask. A native bound or locked conversion
    /// must never be bypassed by changing the displayed quantity.
    pub fn in_scale(&self, name: &str) -> Result<Self, String> {
        if name.is_empty() {
            return Ok(self.clone());
        }
        self.validate_scales()?;
        let mut m = self.clone();
        m.read_only |= !self.bounds.is_none() || self.locked().is_some();
        m.step = None;
        m.coarse_steps = None;
        m.value_texts.clear();
        m.value_table = None;
        m.table = Default::default();
        if name == "Raw" {
            m.factor = 1.;
            m.offset = 0.;
            m.pre_offset = 0.;
            m.reciprocal = false;
            m.formula = None;
            m.precision = (!m.storage.is_float()).then_some(0);
            m.unit = "raw".into();
            m.bounds = Bounds::default();
        } else {
            let scale = self.scales.iter().find(|s| s.name == name).ok_or_else(|| format!("Scale {name} no longer exists."))?;
            m.set_formula(Some(scale.formula.clone()));
            m.unit.clone_from(&scale.unit);
            m.bounds = scale.bounds;
            m.precision = scale.precision;
            m.read_only |= scale.read_only || matches!(m.formula_editing(), Some(Editing::ReadOnly(_)));
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scales_are_separate_views_with_an_inverse_and_limits() {
        let mut m = MapDef::new("pressure", "e", 0, 1, 1, DataMode::U8);
        m.factor = 10.;
        m.unit = "kPa".into();
        m.scales.push(NamedScale {
            name: "Bar".into(),
            unit: "bar".into(),
            formula: Formula::new("x / 10", Some("y * 10".into())),
            precision: Some(2),
            bounds: Bounds { min: None, max: Some(5.) },
            read_only: false,
        });
        let stored = serde_json::to_vec(&m).unwrap();
        let m: MapDef = serde_json::from_slice(&stored).unwrap();
        let raw = m.in_scale("Raw").unwrap();
        let bar = m.in_scale("Bar").unwrap();
        assert_eq!((raw.value_of(20), bar.value_of(20), m.value_of(20)), (20., 2., 200.));
        let image = Image::new(vec![20]);
        assert_eq!(bar.propose_values(&image, &[(0, 3.)], "edit").unwrap().patches[0].after, vec![30]);
        assert!(bar.propose_values(&image, &[(0, 9.)], "edit").is_err());
        assert_eq!(serde_json::to_vec(&m).unwrap(), stored);
        let mut m = m;
        m.bounds.max = Some(40.);
        assert!(m.in_scale("Raw").unwrap().locked().is_some());
        m.bounds = Bounds::default();
        m.scales[0].formula = Formula::new("(x-10)*(x-10)", None);
        assert!(m.in_scale("Bar").unwrap().locked().is_some());
        for reserved in ["raw", "Definition"] {
            m.scales[0].name = reserved.into();
            assert!(m.validate(1).is_err());
        }
        m.scales[0].name = "Bar".into();
        m.scales.push(m.scales[0].clone());
        assert!(m.validate(1).is_err());
    }
}
