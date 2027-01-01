//! Retain the reviewed proposal even if a later checksum prompt cancels it.
//! The history entry carries the same receipt ID only when the edit commits.
use super::*;
use le_core::project::fsio;

pub(super) fn validate(sheet: &Worksheet) -> Result<(), String> {
    let source = &sheet.review;
    let object = |s: &str| serde_json::from_str::<serde_json::Value>(s).is_ok_and(|v| v.is_object());
    if sheet.support.is_empty()
        || source.recording.len() != 64
        || !source.recording.bytes().all(|c| c.is_ascii_hexdigit())
        || !object(&source.settings)
        || (!source.setup.is_empty() && !object(&source.setup))
        || source.interval.is_some_and(|(a, b)| !a.is_finite() || !b.is_finite() || a >= b)
    {
        return Err("Missing recording or filter evidence. Send a fresh worksheet from the updated analyser.".into());
    }
    let len = sheet.evidence.len();
    if sheet.support.len() != len
        || sheet.support.iter().zip(&sheet.evidence).any(|(s, v)| match (s, v) {
            (Some(s), Some((n, ..))) => {
                !s.seconds.is_finite()
                    || s.seconds <= 0.
                    || s.raw < *n
                    || !s.measured.is_finite()
                    || s.weights.len() > 9
                    || s.weights.iter().any(|(i, w)| *i >= len || !w.is_finite() || *w <= 0.)
                    || (s.weights.iter().map(|w| w.1).sum::<f64>() - 1.).abs() > 1e-7
            }
            (None, None) => false,
            _ => true,
        })
    {
        return Err("Invalid interpolation evidence. Send a new worksheet.".into());
    }
    Ok(())
}

impl Rule {
    pub(super) fn movement(&self, sheet: &Worksheet, i: usize, n: usize, mean: f64, sd: f64) -> Result<f64, &'static str> {
        let mut gain = self.gain / 100.;
        if self.weight {
            let s = sheet.support.get(i).and_then(Option::as_ref).ok_or("No paired duration")?;
            let amount = (n as f64 / self.full_count as f64).min(s.seconds / self.full_seconds).min(1.);
            gain *= amount / (1. + sd / mean.abs().max(f64::EPSILON));
        }
        let change = mean * gain;
        Ok(if self.limit > 0. { change.clamp(-self.limit, self.limit) } else { change })
    }
}

impl Model {
    // Linearity of bilinear interpolation makes this the same signed mean
    // as replaying every paired interval, without shipping the full recording.
    pub(super) fn residuals(&self, sheet: &Worksheet) -> Vec<Option<f64>> {
        sheet
            .evidence
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let (_, mean, _) = (*v)?;
                let s = sheet.support.get(i)?.as_ref()?;
                let correction = s
                    .weights
                    .iter()
                    .filter_map(|&(j, w)| {
                        let row = &self.rows[j];
                        if !row.selected {
                            return None;
                        }
                        Some((row.value.ok()?.1 - self.snapshot.values[j]) * w)
                    })
                    .sum::<f64>();
                Some(mean - correction)
            })
            .collect()
    }

    pub(super) fn record(&self, sheet: &Worksheet, p: &Project, plan: &Proposal) -> Result<String, String> {
        let patches =
            plan.patches.iter().map(|p| serde_json::json!({"offset":p.offset,"before":p.before,"after":p.after})).collect::<Vec<_>>();
        let selected = self.rows.iter().enumerate().filter(|(_, r)| r.selected).map(|(i, _)| i).collect::<Vec<_>>();
        let record = serde_json::json!({
            "schema":1, "kind":"accepted proposal", "version":p.versions().working_base_version_id,
            "element":p.active_element().element_id, "snapshot":self.snapshot, "worksheet":sheet,
            "rule":self.rule, "protected":self.protected,"selected":selected, "patches":patches,
            "residuals":self.residuals(sheet)
        });
        let bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        let id = fsio::sha256_hex(&bytes);
        let dir = p.root().join("measurement-reviews");
        let path = dir.join(format!("{id}.json"));
        if !p.is_writable() || !fsio::is_inside(p.root(), &path) {
            return Err("Invalid review directory.".into());
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fsio::atomic_write(&path, &bytes).map_err(|e| e.to_string())?;
        Ok(id[..12].to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_telemetry::CellSupport;
    #[test]
    fn weighted_gain_respects_dwell_protection_and_replays_actual_bytes() {
        let dir = crate::services::extensions::tests::TempDir::new("review-residual");
        let (p, pack, image) = super::super::super::tests::fixture(&dir.0);
        let g = HexGrid::new(image);
        let map = &pack.maps[0];
        let snapshot = snapshot(&p, &pack, map, &g.image).unwrap();
        let mut sheet = Worksheet {
            key: snapshot.key,
            revision: snapshot.revision,
            evidence: vec![None; 6],
            support: vec![None; 6],
            review: le_telemetry::ReviewSource { recording: "1".repeat(64), settings: "{}".into(), ..Default::default() },
            ..Default::default()
        };
        for i in 0..2 {
            let n = if i == 0 { 3 } else { 12 };
            sheet.evidence[i] = Some((n, 8., 0.));
            sheet.support[i] = Some(CellSupport { raw: n, seconds: 2., measured: 9., weights: vec![(0, 0.5), (1, 0.5)] });
        }
        let mut m = Model::new(&sheet, &p, &pack, map, &g).unwrap();
        m.rule.weight = true;
        m.refresh(&sheet);
        assert_eq!(m.rows[0].value.unwrap().0 - m.snapshot.values[0], 2.);
        assert_eq!(m.rows[1].value.unwrap().0 - m.snapshot.values[1], 8.);
        m.rule.limit = 4.;
        m.protected.insert(0);
        m.refresh(&sheet);
        assert_eq!(m.rows[0].value, Err("Protected"));
        m.rows[1].selected = true;
        assert_eq!(m.residuals(&sheet)[0], Some(6.));
        let plan = m.proposal(&p, &g, &[]).unwrap();
        sheet.review.settings = r#"{"low":1}"#.into();
        let a = m.record(&sheet, &p, &plan).unwrap();
        sheet.review.settings = r#"{"low":2}"#.into();
        let b = m.record(&sheet, &p, &plan).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_dir(p.root().join("measurement-reviews")).unwrap().count(), 2);
        sheet.support[0].as_mut().unwrap().weights[0].0 = 9;
        assert!(validate(&sheet).is_err());
    }
}
