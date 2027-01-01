//! Combine saved images by element and file offset. Never use the mutable
//! working bytes, the movable Original marker or a delta's storage parent.
use super::*;
use std::collections::BTreeSet;
mod fields;
mod parts;
mod review;
use fields::Field;
pub use fields::MergeScope;
pub use parts::{BUILT_FROM_PARTS, MAX_PARTS, PartSource, PartsBuild, PartsRecipe, PartsStatus, SavedChoice};
pub use review::{MergeMemory, MergeReview};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MergeOp {
    Union,
    Subtract,
    Intersection,
}

impl MergeOp {
    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "Union",
            Self::Subtract => "Subtract B from A",
            Self::Intersection => "Intersection",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeChoice {
    A,
    B,
    Base,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeKind {
    OnlyA,
    OnlyB,
    Identical,
    Conflict,
}

impl MergeKind {
    fn classify(base: u8, a: u8, b: u8) -> Option<Self> {
        Self::classify_edits(a != base, b != base, a == b)
    }

    fn classify_edits(a_changed: bool, b_changed: bool, same: bool) -> Option<Self> {
        match (a_changed, b_changed) {
            (false, false) => None,
            (true, false) => Some(Self::OnlyA),
            (false, true) => Some(Self::OnlyB),
            (true, true) if same => Some(Self::Identical),
            (true, true) => Some(Self::Conflict),
        }
    }

    // Every disagreement needs review, including subtraction. For a disagreement
    // choose Base to remove it, A to subtract only identical edits, or B to keep B.
    fn automatic(self, op: MergeOp) -> Option<MergeChoice> {
        match (self, op) {
            (Self::Conflict, _) => None,
            (Self::OnlyA, MergeOp::Union | MergeOp::Subtract) | (Self::Identical, MergeOp::Union | MergeOp::Intersection) => {
                Some(MergeChoice::A)
            }
            (Self::OnlyB, MergeOp::Union) => Some(MergeChoice::B),
            _ => Some(MergeChoice::Base),
        }
    }
}

#[derive(Debug)]
pub struct MergeRange {
    pub element: usize,
    /// Half-open range of byte offsets in this element.
    pub offsets: Range<usize>,
    pub kind: MergeKind,
    pub choice: Option<MergeChoice>,
    field: Option<Box<Field>>,
}

impl MergeRange {
    /// File-order mask when part of the word belongs to another decision.
    pub fn masks(&self) -> Option<&[u8]> {
        self.field.as_ref().map(|f| f.mask.as_slice()).filter(|m| m.iter().any(|&b| b != 0xff))
    }

    fn apply(&self, sources: &Sources, output: &mut Arc<Vec<u8>>, changed: &mut usize) {
        let Some(choice) = self.choice else { return };
        let mask = self.masks();
        let selected = sources.bytes(choice);
        let dest = Arc::make_mut(output);
        for (i, at) in self.offsets.clone().enumerate() {
            let bits = mask.map_or(0xff, |m| m[i]);
            *changed -= usize::from(dest[at] != sources.base[at]);
            dest[at] = (dest[at] & !bits) | (selected[at] & bits);
            *changed += usize::from(dest[at] != sources.base[at]);
        }
    }
}

struct Sources {
    base: Arc<Vec<u8>>,
    a: Arc<Vec<u8>>,
    b: Arc<Vec<u8>>,
}

impl Sources {
    fn bytes(&self, choice: MergeChoice) -> &[u8] {
        match choice {
            MergeChoice::Base => &self.base,
            MergeChoice::A => &self.a,
            MergeChoice::B => &self.b,
        }
    }
}

/// A frozen preview. Only per-conflict decisions can be changed by a caller.
pub struct VersionMerge {
    project: String,
    root: PathBuf,
    fingerprint: String,
    base: String,
    a: String,
    b: String,
    op: MergeOp,
    sources: Vec<Sources>,
    output: Vec<Arc<Vec<u8>>>,
    generation: u64,
    definition_hashes: Vec<String>,
    ranges: Vec<MergeRange>,
    conflicts: Vec<usize>,
    unresolved: usize,
    changed: usize,
}

impl VersionMerge {
    pub fn ranges(&self) -> &[MergeRange] {
        &self.ranges
    }

    /// Indices into `ranges`, in manifest order then file offset.
    pub fn conflicts(&self) -> &[usize] {
        &self.conflicts
    }

    pub fn unresolved(&self) -> usize {
        self.unresolved
    }

    /// Number of bytes selected for the child that differ from the base.
    pub fn changed_bytes(&self) -> usize {
        self.changed
    }

    pub fn bytes(&self, index: usize, from: MergeChoice) -> Option<&[u8]> {
        let row = self.ranges.get(index)?;
        Some(&self.sources[row.element].bytes(from)[row.offsets.clone()])
    }

    /// The exact output, including the neighbouring fields sharing this word.
    /// Unresolved decisions still have the base's bits.
    pub fn proposed_bytes(&self, index: usize) -> Option<&[u8]> {
        let row = self.ranges.get(index)?;
        Some(&self.output[row.element][row.offsets.clone()])
    }

    pub fn resolve(&mut self, index: usize, choice: MergeChoice) -> Result<(), Error> {
        let row = self.ranges.get_mut(index).ok_or_else(|| Error::VersionRefused("Choose a range from this preview.".into()))?;
        if row.choice.is_none() {
            self.unresolved -= 1;
        }
        row.choice = Some(match (row.kind, choice) {
            (MergeKind::OnlyA, MergeChoice::B) | (MergeKind::OnlyB, MergeChoice::A) => MergeChoice::Base,
            _ => choice,
        });
        row.apply(&self.sources[row.element], &mut self.output[row.element], &mut self.changed);
        Ok(())
    }

    pub fn is_current(&self, project: &Project) -> bool {
        self.project == project.manifest.project_id
            && self.root == project.root
            && project.versions_fingerprint() == Some(&self.fingerprint)
            && self.generation == project.pack_generation()
            && self.definition_hashes.iter().map(String::as_str).eq(definition_hashes(project))
    }

    fn scan(&mut self, project: &Project, element: usize, images: Sources) -> Result<(), Error> {
        let first = self.ranges.len();
        let covered = fields::collect(project, element, &images, &mut self.ranges, self.op)?;
        let raw = |i: usize| {
            let mask = !covered[i];
            MergeKind::classify(images.base[i] & mask, images.a[i] & mask, images.b[i] & mask)
        };
        let mut i = 0;
        while i < images.base.len() {
            let start = i;
            let next = raw(i);
            i += 1;
            let Some(kind) = next else { continue };
            // Preserve contiguous raw runs. The unclaimed bits of a shared byte
            // are their own decision, independent of each named field.
            let field = if covered[start] != 0 {
                Some(Box::new(Field::remainder(!covered[start])))
            } else {
                while i < images.base.len() && covered[i] == 0 && raw(i) == next {
                    i += 1;
                }
                None
            };
            check_limit(self.ranges.len())?;
            self.ranges.push(MergeRange { element, offsets: start..i, kind, choice: kind.automatic(self.op), field });
        }
        self.ranges[first..].sort_by_key(|r| r.offsets.start);
        let mut out = images.base.clone();
        for (i, row) in self.ranges.iter().enumerate().skip(first) {
            if row.choice.is_none() {
                self.conflicts.push(i);
                self.unresolved += 1;
            } else if row.choice != Some(MergeChoice::Base) {
                row.apply(&images, &mut out, &mut self.changed);
            }
        }
        self.output.push(out);
        self.sources.push(images);
        Ok(())
    }
}

fn check_limit(count: usize) -> Result<(), Error> {
    if count >= crate::limits::MAX_PROJECT_JSON_BYTES as usize / std::mem::size_of::<MergeRange>() {
        return Err(Error::VersionRefused("Too many separate ranges for a merge preview. Check that the versions are aligned.".into()));
    }
    Ok(())
}

fn definition_hashes(project: &Project) -> impl Iterator<Item = &str> {
    std::iter::once(crate::project::PACKS.to_owned())
        .chain(project.pack_list().filter(|(_, on)| *on).map(|(p, _)| crate::project::pack_file(&p.pack_id)))
        .map(|name| project.known.get(&name).and_then(Option::as_ref).map_or("", |v| v.sha256.as_str()))
}

impl Project {
    /// Shared ancestors, nearest first. Either saved input may itself be a base.
    pub fn merge_bases(&self, a: &str, b: &str) -> Result<Vec<String>, Error> {
        if a == b {
            return Err(Error::VersionRefused("Choose two different saved versions.".into()));
        }
        let tree: BTreeMap<_, _> = self.versions.versions.iter().map(|v| (v.version_id.as_str(), v.parent_id.as_deref())).collect();
        let ancestry = |id: &str| -> Result<Vec<&str>, Error> {
            let mut path = Vec::new();
            let mut next = Some(id);
            while let Some(at) = next {
                let (&key, &parent) = tree.get_key_value(at).ok_or_else(|| Error::UnknownVersion(at.into()))?;
                if path.len() >= tree.len() {
                    return Err(Error::VersionRefused("The version tree contains a loop.".into()));
                }
                path.push(key);
                next = parent;
            }
            Ok(path)
        };
        let left = ancestry(a)?.into_iter().collect::<BTreeSet<_>>();
        Ok(ancestry(b)?.into_iter().filter(|id| left.contains(id)).map(str::to_owned).collect())
    }

    pub fn preview_merge(&self, base: &str, a: &str, b: &str, op: MergeOp) -> Result<VersionMerge, Error> {
        if !self.merge_bases(a, b)?.iter().any(|id| id == base) {
            return Err(Error::VersionRefused("The base must be a shared ancestor of A and B.".into()));
        }
        let mut plan = self.empty_merge(base, a, b, op)?;
        for i in 0..self.manifest.elements.len() {
            self.check_merge_layouts(i, &[base, a, b])?;
            let images = Sources { base: self.version_bytes(base, i)?, a: self.version_bytes(a, i)?, b: self.version_bytes(b, i)? };
            plan.scan(self, i, images)?;
        }
        Ok(plan)
    }

    /// A preview of this project as it is now, before any memory is compared.
    fn empty_merge(&self, base: &str, a: &str, b: &str, op: MergeOp) -> Result<VersionMerge, Error> {
        Ok(VersionMerge {
            project: self.manifest.project_id.clone(),
            root: self.root.clone(),
            fingerprint: self.versions_fingerprint().ok_or_else(|| Error::VersionRefused("No version index.".into()))?.to_owned(),
            base: base.into(),
            a: a.into(),
            b: b.into(),
            op,
            sources: Vec::new(),
            output: Vec::new(),
            generation: self.pack_generation(),
            definition_hashes: definition_hashes(self).map(str::to_owned).collect(),
            ranges: Vec::new(),
            conflicts: Vec::new(),
            unresolved: 0,
            changed: 0,
        })
    }

    /// Offsets mean the same address only when the text-format layouts agree.
    fn check_merge_layouts(&self, element: usize, versions: &[&str]) -> Result<(), Error> {
        let element = &self.manifest.elements[element];
        let mut layouts = versions.iter().filter_map(|id| self.version(id)?.elements.get(&element.element_id)?.layout.as_ref());
        if let Some(first) = layouts.next()
            && layouts.any(|l| l.base_address != first.base_address || l.blocks != first.blocks)
        {
            return Err(Error::VersionRefused(format!("{} has different file address ranges across the versions.", element.name)));
        }
        Ok(())
    }

    /// Commit one child under the chosen base, with all decisions and each
    /// source's saved hashes in the same publication as the version itself.
    pub fn save_merge(&mut self, plan: &VersionMerge, name: &str) -> Result<String, Error> {
        self.publish_merge(plan, name, None)
    }

    /// Save after the operator has seen these exact findings. A problematic
    /// child is marked Draft, with the findings retained in its merge record.
    pub fn save_reviewed_merge(&mut self, plan: &VersionMerge, name: &str, review: &MergeReview) -> Result<String, Error> {
        self.publish_merge(plan, name, Some(review))
    }

    fn publish_merge(&mut self, plan: &VersionMerge, name: &str, reviewed: Option<&MergeReview>) -> Result<String, Error> {
        self.ensure_writable()?;
        if !plan.is_current(self) {
            return Err(Error::VersionRefused("Saved versions changed. Preview the combination again.".into()));
        }
        if plan.unresolved != 0 || name.trim().is_empty() {
            return Err(Error::VersionRefused("Name the new version and resolve every conflict first.".into()));
        }
        self.check_unchanged(crate::project::PACKS)?;
        for (pack, _) in self.pack_list().filter(|(_, on)| *on) {
            self.check_unchanged(&crate::project::pack_file(&pack.pack_id))?;
        }
        // Bypass both caches on commit, including the active working base.
        for (i, images) in plan.sources.iter().enumerate() {
            for (id, input) in [(&plan.base, &images.base), (&plan.a, &images.a), (&plan.b, &images.b)] {
                if &self.rebuild_version(id, i)? != input.as_ref() {
                    return Err(Error::VersionRefused("The saved input differs from the preview.".into()));
                }
            }
        }
        let review = plan.preflight(self)?;
        if reviewed.is_some_and(|seen| *seen != review) {
            return Err(Error::VersionRefused("The merged image or its checks changed. Review the candidate again.".into()));
        }
        if reviewed.is_none() && review.needs_draft() {
            return Err(Error::VersionRefused("Review the merge findings and explicitly save a draft.".into()));
        }
        let images = plan.output.clone();
        let mut decisions = Vec::with_capacity(plan.conflicts.len());
        let mut masks = BTreeMap::new();
        let mut overrides = Vec::new();
        for r in &plan.ranges {
            if r.kind.automatic(plan.op) == r.choice {
                continue;
            }
            let choice = r.choice.expect("checked all conflicts");
            if r.kind != MergeKind::Conflict {
                overrides.push(decisions.len());
            }
            if let Some(bits) = r.masks() {
                masks.insert(decisions.len(), bits);
            }
            decisions.push((r.element, r.offsets.start, r.offsets.end, choice));
        }
        let source = |id: &str| {
            let v = self.version(id).expect("unchanged preview");
            let hashes: BTreeMap<_, _> = v.elements.iter().map(|(k, h)| (k, &h.sha256)).collect();
            serde_json::json!({"versionId":id, "name":v.name, "sha256":hashes})
        };
        let record = serde_json::json!({
            "operation":plan.op, "base":source(&plan.base), "a":source(&plan.a), "b":source(&plan.b),
            "elementIds":self.manifest.elements.iter().map(|e| &e.element_id).collect::<Vec<_>>(),
            "choicesByElementStartEndExclusive":decisions, "changedBytes":plan.changed,
            "maskBytesByChoice":masks, "definitionHashes":plan.definition_hashes,
            "overrideChoices":overrides, "mapDecisions":plan.map_decisions(self), "preflight":review.record(),
        });
        let mut props = VersionProps::named(name);
        props.notes = format!(
            "{} · A = {} · B = {} · Base = {}\n{} changed bytes · {} conflicts resolved",
            plan.op.label(),
            self.version(&plan.a).unwrap().name,
            self.version(&plan.b).unwrap().name,
            self.version(&plan.base).unwrap().name,
            plan.changed,
            plan.conflicts.len()
        );
        if review.needs_draft() {
            props.state = "Draft".into();
            props.notes.push_str("\nDraft · Review outstanding checksums, axes, bounds or mirror findings before export.");
        }
        self.add_version(&plan.base, images, props, VersionSource::Merge(record))
    }
}

#[cfg(test)]
mod tests;
