//! Project and version import. Only explicitly selected bytes travel, never paths.
pub mod native;
use le_core::{
    formats::{FileFormat, Layout, chips::Order},
    limits::{MAX_ELEMENT_BYTES, MAX_OLS_BYTES, MAX_OLS_DEFINITION_BYTES},
    project::fsio::sha256_hex,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Bin,
    Hex,
    Srec,
    Hexdump,
    Ols,
    Low,
    High,
    Parent,
    Csv,
    Ltdef,
}

#[derive(Clone)]
pub struct Input {
    pub format: Format,
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Clone)]
pub struct Request {
    pub element: String,
    pub inputs: Vec<Input>,
    pub retain_inputs: bool,
    pub responsibility_accepted: bool,
    pub order: Option<Order>,
}

impl Request {
    pub fn check(&self) -> Result<(), String> {
        use Format::*;
        if !self.retain_inputs {
            return Err("Confirm storage of the selected inputs first.".into());
        }
        let kinds: Vec<_> = self.inputs.iter().map(|i| i.format).collect();
        // A version request can carry a separately bounded parent image.
        // Keep the larger source allowance exclusive to this pair or a single project.
        if matches!(kinds.as_slice(), [Ols] | [Ols, Parent]) {
            if !(1..=MAX_OLS_BYTES).contains(&(self.inputs[0].bytes.len() as u64)) {
                return Err(format!("Choose a non-empty WinOLS project up to {} MiB.", MAX_OLS_BYTES >> 20));
            }
            if self.inputs.get(1).is_some_and(|p| !(1..=MAX_ELEMENT_BYTES).contains(&p.bytes.len())) {
                return Err("The parent image must be non-empty and at most 64 MiB.".into());
            }
        } else if self.inputs.is_empty()
            || self.inputs.len() > 12
            || self.inputs.iter().any(|i| i.bytes.is_empty() || i.bytes.len() > MAX_ELEMENT_BYTES)
            || self.inputs.iter().map(|i| i.bytes.len()).sum::<usize>() > 128 << 20
        {
            return Err("Choose up to twelve non-empty files totalling at most 128 MiB, with 64 MiB per image.".into());
        }
        let valid = match kinds.as_slice() {
            [Low, High] => self.order.is_some(),
            _ if self.order.is_some() => false,
            [Ols] | [Ols, Parent] => self.responsibility_accepted,
            [Bin | Hex | Srec | Hexdump] | [Bin | Hex | Srec | Hexdump, Parent] => true,
            [prefix @ .., Bin | Csv | Ltdef] => !prefix.is_empty() && prefix.iter().all(|k| *k == Bin),
            _ => false,
        };
        if !valid {
            return Err("Check the file roles and permissions for this project import.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Debug)]
pub struct Placement {
    pub offset: i64,
    pub same: usize,
    pub compared: usize,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub index: usize,
    pub offset: Option<usize>,
    pub sha256: String,
    pub bytes: Vec<u8>,
    pub layout: Option<Layout>,
    pub placements: Vec<Placement>,
}

/// One source version in image order. The optional zero-based parent slot
/// describes the source's display tree and may follow its child in the file.
/// Source offsets distinguish equal images. Every slot carries its own bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryEntry {
    pub offset: usize,
    pub name: String,
    pub comment: String,
    pub parent: Option<usize>,
}

/// Original UTC times in Unix seconds. Offset binds the dates to a source
/// image even when the version tree and file use different orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionDates {
    pub offset: usize,
    pub created: u32,
    pub changed: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Proposal {
    pub element: String,
    pub images: Vec<Image>,
    /// Empty for older providers and files without verified version records.
    pub history: Vec<HistoryEntry>,
    /// Optional, complete and in the same order as history.
    pub version_dates: Vec<VersionDates>,
    /// Verbatim OLS project comment, independent of the selected versions.
    /// Empty if absent. Limited to 16 KiB of UTF-8, like a version comment.
    pub project_comment: String,
    pub definition: Option<Vec<u8>>,
    pub metadata: BTreeMap<String, String>,
    pub notes: Vec<String>,
}

/// A reviewed subset of a verified import. A native project provider can
/// deliver the complete project with its own metadata and map definitions.
pub struct NativeSelection<'a> {
    pub request: &'a Request,
    pub proposal: &'a Proposal,
    pub original: usize,
    pub children: &'a [usize],
    pub include_maps: bool,
    /// Selected input basename, never the user's local path.
    pub name: &'a str,
}

impl NativeSelection<'_> {
    /// Source slots and their selected parents in creation order. Slot order
    /// in the proposal stays unchanged, including the map target at slot zero.
    pub fn version_plan(&self) -> Result<Vec<(usize, Option<usize>)>, String> {
        let proposal = self.proposal;
        let images = &proposal.images;
        if images.len() > 64 || self.children.len() >= images.len() || self.original >= images.len() {
            return Err("Invalid image selection.".into());
        }
        proposal.check_history(self.request)?;
        if !proposal.history.is_empty() && self.original != 0 && !self.children.is_empty() {
            return Err("Choose the first image as Original to import the version history.".into());
        }
        let mut selected = vec![false; images.len()];
        selected[self.original] = true;
        let mut pending = Vec::new();
        for &slot in self.children {
            if slot >= images.len() || selected[slot] || images[slot].bytes.len() != images[self.original].bytes.len() {
                return Err("Invalid or mismatched child image.".into());
            }
            selected[slot] = true;
            let parent = proposal.history.get(slot).and_then(|entry| entry.parent).unwrap_or(self.original);
            pending.push((slot, parent));
        }
        let mut plan = vec![(self.original, None)];
        let mut included = vec![false; images.len()];
        included[self.original] = true;
        while !pending.is_empty() {
            // Take the earliest requested version whose parent has been created.
            let Some(next) = pending.iter().position(|&(_, parent)| included[parent]) else {
                return Err("Select the parent versions of every included image.".into());
            };
            let (slot, parent) = pending.remove(next);
            included[slot] = true;
            plan.push((slot, Some(parent)));
        }
        Ok(plan)
    }
}

/// A closed .ltproj owned by the provider until the editor has validated
/// and copied it. Dropping this handle releases the temporary project.
pub trait NativeProject: Send {
    fn root(&self) -> &std::path::Path;
}

impl Proposal {
    fn check_history(&self, request: &Request) -> Result<(), String> {
        fn valid_comment(text: &str) -> bool {
            text.len() <= 16_384 && !text.chars().any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        }
        let is_ols = request.inputs.first().map(|i| i.format) == Some(Format::Ols);
        if !self.project_comment.is_empty() && (!is_ols || !valid_comment(&self.project_comment)) {
            return Err("Invalid project comment for this source.".into());
        }
        let history = &self.history;
        if !self.version_dates.is_empty()
            && (self.version_dates.len() != history.len() || self.version_dates.iter().zip(history).any(|(d, h)| d.offset != h.offset))
        {
            return Err("The version dates do not match the source history.".into());
        }
        if history.is_empty() {
            return Ok(());
        }
        if !is_ols || history.len() > 64 || history.len() != self.images.len() || history[0].parent.is_some() {
            return Err("The version history does not match the source images.".into());
        }
        let mut total = 0;
        for (slot, entry) in history.iter().enumerate() {
            if self.images[slot].offset != Some(entry.offset) || (slot > 0 && entry.offset <= history[slot - 1].offset) {
                return Err("The version history does not match the source offsets.".into());
            }
            if entry.name.is_empty()
                || entry.name.len() > 512
                || entry.name.trim() != entry.name
                || entry.name.chars().any(char::is_control)
                || !valid_comment(&entry.comment)
            {
                return Err(format!("Invalid name or comment for version {}.", slot + 1));
            }
            total += entry.name.len() + entry.comment.len();
            if total > 65_536 {
                return Err("The version names and comments exceed 64 KiB.".into());
            }
            let mut parent = entry.parent;
            let mut depth = 0;
            while let Some(index) = parent {
                depth += 1;
                if index >= history.len() || depth >= history.len() {
                    return Err("The version history contains a missing parent or a cycle.".into());
                }
                parent = history[index].parent;
            }
        }
        Ok(())
    }

    pub fn check(&self, request: &Request) -> Result<(), String> {
        use Format::*;
        request.check()?;
        self.check_history(request)?;
        let invalid = "The project result does not match the selected inputs.";
        let first = &request.inputs[0];
        if first.format == Ols && self.definition.as_ref().is_some_and(|d| d.len() as u64 > MAX_OLS_DEFINITION_BYTES) {
            return Err(format!("WinOLS map definitions exceed {} MiB.", MAX_OLS_DEFINITION_BYTES >> 20));
        }
        let count = request.inputs.iter().filter(|i| i.format == Bin).count();
        if self.element != request.element
            || self.images.len() > 64
            || (match first.format {
                Ols => self.images.is_empty(),
                Bin => self.images.len() != count,
                _ => self.images.len() != 1,
            })
            || self.images.iter().map(|i| i.bytes.len() as u64).sum::<u64>() > 256 << 20
            || self.definition.is_some() && !(first.format == Ols || request.inputs.last().is_some_and(|i| matches!(i.format, Csv | Ltdef)))
            || request.inputs.last().is_some_and(|i| i.format == Ltdef && self.definition.as_deref() != Some(i.bytes.as_slice()))
        {
            return Err(invalid.into());
        }
        let mut end = 0;
        for (n, img) in self.images.iter().enumerate() {
            if img.index != if first.format == Bin { n } else { 0 }
                || img.bytes.is_empty()
                || img.bytes.len() > MAX_ELEMENT_BYTES
                || img.sha256 != sha256_hex(&img.bytes)
                || img.placements.len() > 5
                || img.offset.is_some() != (first.format == Ols)
            {
                return Err(invalid.into());
            }
            if let Some(start) = img.offset {
                if start < end {
                    return Err(invalid.into());
                }
                end = start.checked_add(img.bytes.len()).ok_or(invalid)?;
                if first.bytes.get(start..end) != Some(img.bytes.as_slice()) {
                    return Err(invalid.into());
                }
            }
            if first.format == Bin && request.inputs[n].bytes.as_slice() != img.bytes.as_slice() {
                return Err(invalid.into());
            }
            if let Some(order) = request.order {
                let low = &first.bytes;
                let high = &request.inputs[1].bytes;
                let pair = le_core::formats::chips::ChipLayout { order, low_len: low.len(), high_len: high.len() };
                let (a, b) = pair.split(&img.bytes)?;
                if &a != low.as_ref() || &b != high.as_ref() {
                    return Err(invalid.into());
                }
            }
            if let Some(layout) = &img.layout {
                layout.check(&img.bytes).map_err(|e| e.to_string())?;
                if layout.record_size == 0
                    || layout.fill != 255
                    || layout.gaps().iter().any(|gap| {
                        let start = (gap.start - layout.base_address) as usize;
                        img.bytes[start..start + gap.len as usize].iter().any(|b| *b != layout.fill)
                    })
                {
                    return Err(invalid.into());
                }
            }
            if img.layout.as_ref().map(Layout::format)
                != match first.format {
                    Hex => Some(FileFormat::IntelHex),
                    Srec => Some(FileFormat::SRecord),
                    _ => None,
                }
            {
                return Err(invalid.into());
            }
            for place in &img.placements {
                let parent = request.inputs.last().filter(|i| i.format == Parent).ok_or(invalid)?;
                let p = place.offset.max(0) as usize;
                let f = place.offset.min(0).unsigned_abs() as usize;
                if p >= parent.bytes.len()
                    || f >= img.bytes.len()
                    || place.compared != (parent.bytes.len() - p).min(img.bytes.len() - f)
                    || place.same != parent.bytes[p..].iter().zip(&img.bytes[f..]).filter(|(a, b)| a == b).count()
                {
                    return Err(invalid.into());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history() -> (Request, Proposal) {
        let mut result = Proposal { element: "image".into(), ..Default::default() };
        let mut file = vec![0x77; 16];
        for (index, parent) in [None, Some(3), None, Some(0)].into_iter().enumerate() {
            let offset = file.len();
            // Distinct versions may have identical contents.
            let bytes = vec![0x34; 16];
            file.extend(&bytes);
            result.images.push(Image {
                index: 0,
                offset: Some(offset),
                sha256: sha256_hex(&bytes),
                bytes,
                layout: None,
                placements: vec![],
            });
            result.history.push(HistoryEntry { offset, name: format!("Slot {index}"), comment: "\tFirst\r\nLast \n".into(), parent });
        }
        let request = Request {
            element: "image".into(),
            inputs: vec![Input { format: Format::Ols, bytes: Arc::new(file) }],
            order: None,
            retain_inputs: true,
            responsibility_accepted: true,
        };
        (request, result)
    }

    #[test]
    fn ols_source_and_parent_budgets_are_independent_of_normal_image_limits() {
        let (mut request, _) = history();
        let mut archive = vec![0; MAX_OLS_BYTES as usize + 1];
        archive.pop();
        request.inputs[0].bytes = Arc::new(archive);
        request.check().unwrap();
        let mut parent = vec![0; MAX_ELEMENT_BYTES + 1];
        parent.pop();
        request.inputs.push(Input { format: Format::Parent, bytes: Arc::new(parent) });
        request.check().unwrap();
        Arc::get_mut(&mut request.inputs[1].bytes).unwrap().push(0);
        assert!(request.check().is_err());
        request.inputs.pop();
        request.inputs[0].format = Format::Bin;
        assert!(request.check().is_err());
        request.inputs[0].format = Format::Ols;
        Arc::get_mut(&mut request.inputs[0].bytes).unwrap().push(0);
        assert!(request.check().is_err());
    }

    #[test]
    fn ols_definition_budget_is_checked_before_decoding() {
        let (request, mut proposal) = history();
        let mut definition = vec![0; MAX_OLS_DEFINITION_BYTES as usize + 1];
        definition.pop();
        proposal.definition = Some(definition);
        proposal.check(&request).unwrap();
        proposal.definition.as_mut().unwrap().push(0);
        assert!(proposal.check(&request).is_err());
    }

    #[test]
    fn dates_must_cover_the_exact_source_slots_even_for_identical_images() {
        let (request, mut proposal) = history();
        proposal.version_dates =
            proposal.history.iter().map(|h| VersionDates { offset: h.offset, created: 0, changed: u32::MAX }).collect();
        proposal.check(&request).unwrap();
        proposal.version_dates.swap(0, 1);
        assert!(proposal.check(&request).is_err());
        proposal.version_dates.swap(0, 1);
        proposal.version_dates.pop();
        assert!(proposal.check(&request).is_err());
        proposal.history.clear();
        assert!(proposal.check(&request).is_err());
    }

    #[test]
    fn plans_only_selected_ancestry_including_forward_references() {
        let (request, mut proposal) = history();
        proposal.check(&request).unwrap();
        let plan = |proposal: &Proposal, original, children: &[usize]| {
            NativeSelection { request: &request, proposal, original, children, include_maps: false, name: "example.ols" }.version_plan()
        };
        assert_eq!(plan(&proposal, 0, &[1, 2, 3]).unwrap(), [(0, None), (2, Some(0)), (3, Some(0)), (1, Some(3))]);
        assert_eq!(plan(&proposal, 1, &[]).unwrap(), [(1, None)]);
        for (base, slots) in [(0, &[1, 2]), (0, &[0, 3]), (0, &[2, 2]), (3, &[1, 2]), (0, &[3, 4])] {
            assert!(plan(&proposal, base, slots).is_err());
        }
        proposal.history.clear();
        assert_eq!(plan(&proposal, 3, &[2, 1]).unwrap(), [(3, None), (2, Some(3)), (1, Some(3))]);
    }

    #[test]
    fn history_must_be_bound_to_verified_ols_offsets_with_valid_parents() {
        let (mut request, proposal) = history();
        for (i, parent) in [(0, 2), (1, 1), (3, 1), (2, 4)] {
            let mut copy = proposal.clone();
            copy.history[i].parent = Some(parent);
            assert!(copy.check(&request).is_err());
        }
        let mut copy = proposal.clone();
        copy.history.pop();
        assert!(copy.check(&request).is_err());
        let mut copy = proposal.clone();
        copy.history.swap(1, 2);
        assert!(copy.check(&request).is_err());
        let mut copy = proposal.clone();
        copy.history[1].offset = copy.history[0].offset;
        copy.images[1].offset = copy.images[0].offset;
        assert!(copy.check(&request).is_err());
        request.inputs[0].format = Format::Bin;
        assert!(proposal.check_history(&request).is_err());
    }

    #[test]
    fn project_comment_is_independent_of_version_history_and_limited_to_ols() {
        let (mut request, mut proposal) = history();
        proposal.history.clear();
        proposal.project_comment = "\tFirst\r\nLast \n".into();
        proposal.check(&request).unwrap();
        proposal.project_comment = "é".repeat(8192);
        proposal.check(&request).unwrap();
        proposal.project_comment.push('x');
        assert!(proposal.check(&request).is_err());
        proposal.project_comment = "invalid\0comment".into();
        assert!(proposal.check(&request).is_err());
        proposal.project_comment = "source".into();
        request.inputs[0].format = Format::Bin;
        assert!(proposal.check_history(&request).is_err());
        proposal.project_comment.clear();
        proposal.check_history(&request).unwrap();
    }

    #[test]
    fn names_and_verbatim_comments_have_bounded_utf8_lengths() {
        let (request, mut proposal) = history();
        for invalid in ["", "Start ", " End", "line\nbreak", "bad\tname", &"a".repeat(513)] {
            proposal.history[0].name = invalid.into();
            assert!(proposal.check(&request).is_err());
        }
        proposal.history[0].name = "a".repeat(512);
        proposal.history[0].comment = "x".repeat(16_384);
        proposal.check(&request).unwrap();
        proposal.history[0].comment.push('x');
        assert!(proposal.check(&request).is_err());
        proposal.history[0].comment = "x\0y".into();
        assert!(proposal.check(&request).is_err());
        for entry in &mut proposal.history {
            entry.comment = "x".repeat(16_384 - entry.name.len());
        }
        proposal.check(&request).unwrap();
        proposal.history[1].comment.push('x');
        assert!(proposal.check(&request).is_err());
    }
}
