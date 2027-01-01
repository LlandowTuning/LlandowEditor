//! Read-only map placement proposals for the Compare workspace.
use le_core::{
    compare::{How, MapMatch, moved, same_structure},
    maps::MapDef,
};

pub struct Request<'a> {
    pub left: &'a [u8],
    pub right: &'a [u8],
    pub left_maps: &'a [MapDef],
    pub right_maps: &'a [MapDef],
    pub offset: i64,
    pub regional: bool,
    pub retain_inputs: bool,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub matches: Vec<MapMatch>,
    pub regions: usize,
}

impl Request<'_> {
    pub fn validate(&self, report: &Report) -> Result<(), String> {
        let invalid = || "Invalid or stale comparison result.".to_string();
        if !self.retain_inputs
            || report.matches.len() != self.left_maps.len()
            || report.regions > self.left.len() / 32
            || (!self.regional && report.regions != 0)
            || report.matches.iter().map(|m| m.alternatives.len()).sum::<usize>() > 100_000
        {
            return Err(invalid());
        }
        for (index, m) in report.matches.iter().enumerate() {
            let a = &self.left_maps[index];
            a.validate(self.left.len())?;
            if m.a != index
                || m.alternatives.len() > 4096
                || (m.how.is_found() && m.b.is_none())
                || (m.how == How::NotFound && (m.b.is_some() || !m.alternatives.is_empty() || m.same_structure))
                || (m.how == How::StructureDiffers && m.alternatives.is_empty())
                || (m.how != How::StructureDiffers && m.b.as_ref().is_some_and(|b| m.alternatives.contains(b)))
                || (m.how == How::Ambiguous && (m.b.is_some() || m.alternatives.len() < 2))
                || (m.how == How::StructureDiffers && m.same_structure)
            {
                return Err(invalid());
            }
            let mut alternatives = std::collections::HashSet::new();
            if !m.alternatives.iter().all(|p| alternatives.insert((p.map, p.address))) {
                return Err(invalid());
            }
            for place in m.b.iter().chain(&m.alternatives) {
                if place.address >= self.right.len() as u64 {
                    return Err(invalid());
                }
                let shifted;
                let b = match place.map {
                    Some(i) => self.right_maps.get(i).filter(|b| b.address == place.address).ok_or_else(invalid)?,
                    None => {
                        if !matches!(m.how, How::ByAxis | How::ByBytes | How::Ambiguous) {
                            return Err(invalid());
                        }
                        shifted = moved(a, place.address as i64 - a.address as i64).ok_or_else(invalid)?;
                        &shifted
                    }
                };
                b.validate(self.right.len())?;
                if m.same_structure && !same_structure(a, self.left, b, self.right) {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
}

/// A single selected definition and the active element's enabled definitions.
/// Only one image travels in this kind of request.
pub struct Banks<'a> {
    pub image: &'a [u8],
    pub source: &'a MapDef,
    pub candidates: &'a [MapDef],
    pub spacing: Option<u64>,
    pub retain_inputs: bool,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub index: usize,
    pub reason: String,
}

impl Banks<'_> {
    pub fn validate(&self, hits: &[Relation]) -> Result<(), String> {
        if !self.retain_inputs || self.spacing == Some(0) {
            return Err("Missing approval or invalid bank spacing.".into());
        }
        self.source.validate(self.image.len())?;
        let mut seen = std::collections::HashSet::new();
        for hit in hits {
            let other = self.candidates.get(hit.index).ok_or("Bank is missing.")?;
            if !seen.insert(hit.index)
                || self.source.address == other.address
                || self.source.element_id != other.element_id
                || self.source.rows != other.rows
                || self.source.columns != other.columns
                || self.spacing.is_some_and(|n| !self.source.address.abs_diff(other.address).is_multiple_of(n))
                || hit.reason.trim().is_empty()
                || hit.reason.len() > 128
                || hit.reason.chars().any(char::is_control)
            {
                return Err("Invalid related map result.".into());
            }
            other.validate(self.image.len())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_core::{DataMode, compare::BPlace};

    fn map(at: u64) -> MapDef {
        MapDef::new("Boost", "second", at, 4, 1, DataMode::U8)
    }

    #[test]
    fn ambiguous_matches_cannot_claim_a_winner_or_escape_the_requested_images() {
        let l = [map(8)];
        let r = [map(12), map(16)];
        let mut request =
            Request { left: &[0; 32], right: &[0; 32], left_maps: &l, right_maps: &r, offset: 0, regional: false, retain_inputs: true };
        let p = BPlace { map: Some(0), address: 12 };
        let q = BPlace { map: Some(1), address: 16 };
        let mut report = Report {
            regions: 0,
            matches: vec![MapMatch { a: 0, how: How::Ambiguous, b: None, alternatives: vec![p, q], same_structure: true }],
        };
        request.validate(&report).unwrap();
        report.matches[0].b = Some(p);
        assert!(request.validate(&report).is_err());
        report.matches[0].b = None;
        for bad in [p, BPlace { map: Some(2), address: 16 }, BPlace { map: None, address: 30 }, BPlace { map: Some(1), address: 17 }] {
            report.matches[0].alternatives[1] = bad;
            assert!(request.validate(&report).is_err());
        }
        report.matches[0].alternatives[1] = q;
        report.regions = 1;
        assert!(request.validate(&report).is_err());
        report.regions = 0;
        request.retain_inputs = false;
        assert!(request.validate(&report).is_err());
    }

    #[test]
    fn bank_results_must_identify_distinct_candidates_in_the_selected_memory() {
        let source = map(8);
        let mut other = map(24);
        other.element_id = "different".into();
        let candidates = [map(16), map(17), other, source.clone()];
        let request = Banks { image: &[0; 32], source: &source, candidates: &candidates, spacing: Some(8), retain_inputs: true };
        let hit = |index| Relation { index, reason: "bank spacing".into() };
        request.validate(&[hit(0)]).unwrap();
        for bad in 0..=4 {
            assert!(request.validate(&[hit(0), hit(bad)]).is_err());
        }
    }
}
