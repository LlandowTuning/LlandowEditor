//! A version built from a base and a list of parts, and built again on request.
//!
//! The list is kept on the version in `versions/versions.json` under
//! `builtFromParts` (LTPROJ section 8), in the shapes the Combine record uses.
//! The parts are put together one after another with the Union of Combine: the
//! first two against the base, then each further part against the result so
//! far. A choice is kept with a digest of the bytes it was made between and is
//! used again only for exactly those bytes. Anything else stops and asks.
//!
//! Between builds the version takes no edits by hand ([`Project::edit_lock`]).
//! A build replaces its image through the same publication as an overwrite, so
//! an interrupted one is recovered the same way, by this editor or an older one.

use super::*;
use crate::edit::Patch;
use crate::project::ExtraFields;
use crate::project::fsio::hex;

/// The key of the list of parts on a version (LTPROJ section 8).
pub const BUILT_FROM_PARTS: &str = "builtFromParts";
/// The most parts one version is built from.
pub const MAX_PARTS: usize = 16;

const LOCKED: &str =
    "This version is rebuilt from its parts, so it cannot be edited by hand. Change a part and rebuild it, or detach it in Versions.";

/// The base or one part, as it was at the last build.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartSource {
    pub version_id: String,
    /// Its name then, shown when the version is gone.
    #[serde(default)]
    pub name: String,
    /// SHA-256 per element then.
    #[serde(default)]
    pub sha256: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// One choice that was not the automatic one, made while a part was added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedChoice {
    /// The index in `parts` of the part being added: 1 or more.
    pub part: usize,
    pub element_id: String,
    pub start: u64,
    /// Exclusive.
    pub end: u64,
    /// `A` is the parts before this one, `B` this part.
    pub take: MergeChoice,
    /// SHA-256 of the range's bytes in the base, in the parts before and in
    /// this part, one after another. The choice holds for these bytes only.
    pub seen: String,
    /// One hex byte per byte of the range when the choice covers only some bits.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mask: String,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// `builtFromParts`: what a version is built from, and how it went last time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PartsRecipe {
    pub base: PartSource,
    /// In the order they are put together.
    pub parts: Vec<PartSource>,
    /// SHA-256 per element of the image the last build stored.
    #[serde(default)]
    pub result: BTreeMap<String, String>,
    #[serde(default)]
    pub built_at: String,
    #[serde(default)]
    pub choices: Vec<SavedChoice>,
    #[serde(flatten)]
    pub extra: ExtraFields,
}

/// How a version built from parts stands against its parts now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartsStatus {
    /// The base or parts whose bytes are not the ones last built from, by name.
    pub changed: Vec<String>,
    /// The base or parts that no longer exist, by the name they had.
    pub missing: Vec<String>,
    /// The version's own bytes are not the ones the last build stored: a
    /// program that does not know the list changed them.
    pub edited: bool,
    /// The list is there but this build cannot read it.
    pub unreadable: Option<String>,
}

impl PartsStatus {
    pub fn up_to_date(&self) -> bool {
        self.changed.is_empty() && self.missing.is_empty() && !self.edited && self.unreadable.is_none()
    }
}

/// One image for each element, in manifest order.
type Images = Vec<Arc<Vec<u8>>>;

fn same_hashes(version: &Version, recorded: &BTreeMap<String, String>) -> bool {
    version.elements.len() == recorded.len() && version.elements.iter().all(|(id, h)| recorded.get(id) == Some(&h.sha256))
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error::VersionRefused(why.into()))
}

impl Version {
    /// True also for a list this build cannot read: the version still belongs
    /// to its parts and must not be edited by hand.
    pub fn is_built_from_parts(&self) -> bool {
        self.extra.get(BUILT_FROM_PARTS).is_some_and(|v| !v.is_null())
    }

    /// `None` for an ordinary version. `Err` says why a list cannot be read.
    pub fn parts_recipe(&self) -> Option<Result<PartsRecipe, String>> {
        let value = self.extra.get(BUILT_FROM_PARTS).filter(|v| !v.is_null())?;
        Some(PartsRecipe::deserialize(value).map_err(|e| e.to_string()))
    }
}

impl VersionMerge {
    /// What a choice for this range is made between.
    fn seen(&self, index: usize) -> String {
        let row = &self.ranges[index];
        let from = &self.sources[row.element];
        let mut bytes = Vec::with_capacity(3 * row.offsets.len());
        for image in [&from.base, &from.a, &from.b] {
            bytes.extend_from_slice(&image[row.offsets.clone()]);
        }
        sha256_hex(&bytes)
    }

    /// Take back a decision, also an automatic one, so that it is asked.
    fn reopen(&mut self, index: usize) {
        let row = &mut self.ranges[index];
        if row.choice.is_none() {
            return;
        }
        row.choice = Some(MergeChoice::Base);
        row.apply(&self.sources[row.element], &mut self.output[row.element], &mut self.changed);
        row.choice = None;
        self.unresolved += 1;
        if let Err(at) = self.conflicts.binary_search(&index) {
            self.conflicts.insert(at, index);
        }
    }
}

/// A build in progress: one Combine preview for each part after the first.
/// Only the newest preview takes decisions; the ones before it are settled.
pub struct PartsBuild {
    base: String,
    parts: Vec<String>,
    /// The version to build again. `None` builds a new one.
    target: Option<String>,
    saved: Vec<SavedChoice>,
    kept: ExtraFields,
    steps: Vec<VersionMerge>,
    reused: usize,
}

impl PartsBuild {
    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    /// The index in [`Self::parts`] of the part being added, once a preview exists.
    pub fn adding(&self) -> Option<usize> {
        (!self.steps.is_empty()).then_some(self.steps.len())
    }

    /// The preview of the part being added.
    pub fn current(&self) -> Option<&VersionMerge> {
        self.steps.last()
    }

    pub fn current_mut(&mut self) -> Option<&mut VersionMerge> {
        self.steps.last_mut()
    }

    /// Earlier choices that were used again as they were.
    pub fn reused(&self) -> usize {
        self.reused
    }

    /// Every part is in and nothing waits for an answer.
    pub fn is_complete(&self) -> bool {
        self.steps.len() + 1 == self.parts.len() && self.steps.iter().all(|s| s.unresolved == 0)
    }

    pub fn is_current(&self, project: &Project) -> bool {
        self.steps.iter().all(|s| s.is_current(project))
    }

    /// The built image of element `i`, once complete.
    pub fn output(&self, i: usize) -> Option<&[u8]> {
        self.steps.last().filter(|_| self.is_complete())?.output.get(i).map(|bytes| bytes.as_slice())
    }

    /// Bytes of the built image that differ from the base.
    pub fn changed_bytes(&self) -> usize {
        self.steps.last().map_or(0, |s| s.changed)
    }

    /// Add parts until one needs an answer. `Ok(true)` once every part is in.
    pub fn advance(&mut self, project: &Project) -> Result<bool, Error> {
        loop {
            if !self.is_current(project) {
                return refuse("Saved versions changed. Preview again.");
            }
            if self.steps.last().is_some_and(|s| s.unresolved != 0) {
                return Ok(false);
            }
            let part = self.steps.len() + 1;
            if part == self.parts.len() {
                return Ok(true);
            }
            let mut plan = match self.steps.last() {
                None => project.preview_merge(&self.base, &self.parts[0], &self.parts[1], MergeOp::Union)?,
                Some(so_far) => project.preview_onto(&self.base, &self.parts[0], &so_far.output, &self.parts[part])?,
            };
            self.reuse(project, part, &mut plan);
            self.steps.push(plan);
        }
    }

    /// Use each earlier choice again where the range, the bits and all three
    /// sources are what they were. Where they are not, ask about every range
    /// the choice touched, also one that would now be decided automatically.
    fn reuse(&mut self, project: &Project, part: usize, plan: &mut VersionMerge) {
        let mut keep = Vec::new();
        let mut stale = Vec::new();
        for saved in self.saved.iter().filter(|c| c.part == part) {
            let Some(element) = project.manifest.elements.iter().position(|e| e.element_id == saved.element_id) else { continue };
            let (Ok(start), Ok(end)) = (usize::try_from(saved.start), usize::try_from(saved.end)) else { continue };
            // Ranges are in manifest order, then by where they start.
            let first = plan.ranges.partition_point(|r| (r.element, r.offsets.start) < (element, start));
            let exact = plan.ranges[first..]
                .iter()
                .take_while(|r| r.element == element && r.offsets.start == start)
                .position(|r| r.offsets.end == end && r.masks().map(hex).unwrap_or_default() == saved.mask)
                .map(|i| first + i);
            match exact {
                Some(i) if plan.seen(i) == saved.seen => keep.push((i, saved.take)),
                _ => stale.push((element, start..end)),
            }
        }
        if !stale.is_empty() {
            for i in 0..plan.ranges.len() {
                let row = &plan.ranges[i];
                let touched =
                    stale.iter().any(|(e, span)| *e == row.element && span.start < row.offsets.end && row.offsets.start < span.end);
                if touched && keep.iter().all(|(kept, _)| *kept != i) {
                    plan.reopen(i);
                }
            }
        }
        for (i, take) in keep {
            if plan.resolve(i, take).is_ok() {
                self.reused += 1;
            }
        }
    }

    /// Check the final image as Combine checks its child.
    pub fn preflight(&self, project: &Project) -> Result<MergeReview, Error> {
        match self.steps.last().filter(|_| self.is_complete()) {
            Some(last) => last.preflight(project),
            None => refuse("Resolve all changes of every part before checking the built image."),
        }
    }

    fn recipe(&self, project: &Project, images: &[Arc<Vec<u8>>]) -> PartsRecipe {
        let source = |id: &String| {
            let v = project.version(id).expect("an unchanged preview");
            PartSource {
                version_id: id.clone(),
                name: v.name.clone(),
                sha256: v.elements.iter().map(|(k, h)| (k.clone(), h.sha256.clone())).collect(),
                extra: Default::default(),
            }
        };
        let elements = &project.manifest.elements;
        let mut choices = Vec::new();
        for (step, plan) in self.steps.iter().enumerate() {
            for (i, row) in plan.ranges.iter().enumerate() {
                let Some(take) = row.choice.filter(|_| row.kind.automatic(plan.op) != row.choice) else { continue };
                choices.push(SavedChoice {
                    part: step + 1,
                    element_id: elements[row.element].element_id.clone(),
                    start: row.offsets.start as u64,
                    end: row.offsets.end as u64,
                    take,
                    seen: plan.seen(i),
                    mask: row.masks().map(hex).unwrap_or_default(),
                    extra: Default::default(),
                });
            }
        }
        PartsRecipe {
            base: source(&self.base),
            parts: self.parts.iter().map(source).collect(),
            result: elements.iter().zip(images).map(|(e, image)| (e.element_id.clone(), sha256_hex(image))).collect(),
            built_at: now_utc(),
            choices,
            extra: self.kept.clone(),
        }
    }
}

impl Project {
    /// Why the working copy takes no edits although the project is writable:
    /// it sits on a version that is built from parts.
    pub fn edit_lock(&self) -> Option<&'static str> {
        self.version(&self.versions.working_base_version_id).filter(|v| v.is_built_from_parts()).map(|_| LOCKED)
    }

    /// Whether `ancestor` is above `id` in the version tree.
    pub fn descends_from(&self, id: &str, ancestor: &str) -> bool {
        let mut at = self.version(id).and_then(|v| v.parent_id.as_deref());
        for _ in 0..self.versions.versions.len() {
            match at {
                Some(parent) if parent == ancestor => return true,
                Some(parent) => at = self.version(parent).and_then(|v| v.parent_id.as_deref()),
                None => return false,
            }
        }
        false
    }

    /// `None` for an ordinary version. Compares recorded hashes only: no disk access.
    pub fn parts_status(&self, id: &str) -> Option<PartsStatus> {
        let version = self.version(id)?;
        let recipe = match version.parts_recipe()? {
            Ok(recipe) => recipe,
            Err(why) => return Some(PartsStatus { unreadable: Some(why), ..Default::default() }),
        };
        let mut status = PartsStatus { edited: !same_hashes(version, &recipe.result), ..Default::default() };
        for source in std::iter::once(&recipe.base).chain(&recipe.parts) {
            match self.version(&source.version_id) {
                None => status.missing.push(source.name.clone()),
                Some(now) if !same_hashes(now, &source.sha256) => status.changed.push(now.name.clone()),
                Some(_) => {}
            }
        }
        Some(status)
    }

    fn check_parts(&self, base: &str, parts: &[String]) -> Result<(), Error> {
        if parts.len() < 2 {
            return refuse("Choose at least two parts.");
        }
        if parts.len() > MAX_PARTS {
            return refuse(format!("Choose at most {MAX_PARTS} parts."));
        }
        if parts.iter().any(|p| p == base) {
            return refuse("The base cannot also be a part.");
        }
        if parts.iter().collect::<BTreeSet<_>>().len() != parts.len() {
            return refuse("Choose each part once.");
        }
        for id in parts.iter().map(String::as_str).chain([base]) {
            if self.version(id).is_none() {
                return Err(Error::UnknownVersion(id.to_owned()));
            }
        }
        if parts.iter().any(|p| !self.descends_from(p, base)) {
            return refuse("Every part must have been made from the base: choose a base above all the parts.");
        }
        Ok(())
    }

    /// Start building a new version from `base` and `parts`, in that order.
    /// Call [`PartsBuild::advance`] next.
    pub fn preview_parts(&self, base: &str, parts: &[String]) -> Result<PartsBuild, Error> {
        self.check_parts(base, parts)?;
        Ok(PartsBuild {
            base: base.into(),
            parts: parts.to_vec(),
            target: None,
            saved: Vec::new(),
            kept: Default::default(),
            steps: Vec::new(),
            reused: 0,
        })
    }

    /// Start building `id` again from its parts as they are now, with the
    /// choices of its last build. Nothing is written.
    pub fn preview_rebuild(&self, id: &str) -> Result<PartsBuild, Error> {
        let version = self.version(id).ok_or_else(|| Error::UnknownVersion(id.to_owned()))?;
        let recipe = match version.parts_recipe() {
            None => return refuse("This version is not built from parts."),
            Some(Err(why)) => {
                return refuse(format!(
                    "The list of parts of this version cannot be read ({why}). A newer LlandowEditor may have written it."
                ));
            }
            Some(Ok(recipe)) => recipe,
        };
        for (what, source) in std::iter::once(("base", &recipe.base)).chain(recipe.parts.iter().map(|p| ("part", p))) {
            if self.version(&source.version_id).is_none() {
                return refuse(format!(
                    "The {what} “{}” was deleted, so “{}” cannot be rebuilt. Its image is unchanged. Detach it to keep it as an ordinary version.",
                    source.name, version.name
                ));
            }
        }
        if id == self.versions.original_version_id {
            return refuse("This version is marked Original, so its image is protected. Mark another version Original before rebuilding.");
        }
        let parts: Vec<String> = recipe.parts.iter().map(|p| p.version_id.clone()).collect();
        self.check_parts(&recipe.base.version_id, &parts)?;
        Ok(PartsBuild {
            base: recipe.base.version_id,
            parts,
            target: Some(id.to_owned()),
            saved: recipe.choices,
            kept: recipe.extra,
            steps: Vec::new(),
            reused: 0,
        })
    }

    /// A Combine preview whose side A is the image built so far, not a saved version.
    fn preview_onto(&self, base: &str, first: &str, so_far: &[Arc<Vec<u8>>], part: &str) -> Result<VersionMerge, Error> {
        let mut plan = self.empty_merge(base, first, part, MergeOp::Union)?;
        for (i, built) in so_far.iter().enumerate() {
            self.check_merge_layouts(i, &[base, part])?;
            let images = Sources { base: self.version_bytes(base, i)?, a: built.clone(), b: self.version_bytes(part, i)? };
            plan.scan(self, i, images)?;
        }
        Ok(plan)
    }

    /// What every build checks before it writes: a complete and current
    /// preview, inputs that still rebuild to the previewed bytes from storage
    /// alone, and the findings the operator has seen.
    fn checked_build(&self, build: &PartsBuild, reviewed: &MergeReview) -> Result<(Images, PartsRecipe), Error> {
        let Some(last) = build.steps.last().filter(|_| build.is_complete()) else {
            return refuse("Resolve every conflict first.");
        };
        if !build.is_current(self) {
            return refuse("Saved versions changed. Preview again.");
        }
        self.check_unchanged(crate::project::PACKS)?;
        for (pack, _) in self.pack_list().filter(|(_, on)| *on) {
            self.check_unchanged(&crate::project::pack_file(&pack.pack_id))?;
        }
        for i in 0..self.manifest.elements.len() {
            let first = &build.steps[0].sources[i];
            let mut inputs = vec![(&build.base, &first.base), (&build.parts[0], &first.a)];
            inputs.extend(build.steps.iter().zip(&build.parts[1..]).map(|(step, part)| (part, &step.sources[i].b)));
            for (id, seen) in inputs {
                if &self.rebuild_version(id, i)? != seen.as_ref() {
                    return refuse("A saved part differs from the preview.");
                }
            }
        }
        if last.preflight(self)? != *reviewed {
            return refuse("The built image or its checks changed. Review it again.");
        }
        let images = last.output.clone();
        let recipe = build.recipe(self, &images);
        Ok((images, recipe))
    }

    /// Save a complete build as a new version under its base. It is marked
    /// Draft when the findings the operator has seen need one.
    pub fn save_parts_version(&mut self, build: &PartsBuild, name: &str, reviewed: &MergeReview) -> Result<String, Error> {
        self.ensure_writable()?;
        if build.target.is_some() || name.trim().is_empty() {
            return refuse("Name the new version first.");
        }
        let (images, recipe) = self.checked_build(build, reviewed)?;
        let record = serde_json::to_value(&recipe).map_err(|e| Error::VersionRefused(e.to_string()))?;
        let mut props = VersionProps::named(name);
        if reviewed.needs_draft() {
            props.state = "Draft".into();
            props.notes = "Draft · Review outstanding checksums, axes, bounds or mirror findings before export.".into();
        }
        self.add_version(&build.base, images, props, VersionSource::Parts(record))
    }

    /// Replace the image of a version built from parts with a complete build
    /// of [`Project::preview_rebuild`], and record what it was built from.
    /// The version keeps its ID, name, notes and links. On an error the old
    /// image stands.
    pub fn rebuild_from_parts(&mut self, build: &PartsBuild, reviewed: &MergeReview) -> Result<(), Error> {
        self.ensure_writable()?;
        let Some(id) = build.target.clone() else {
            return refuse("This build is for a new version.");
        };
        let (images, recipe) = self.checked_build(build, reviewed)?;
        let record = serde_json::to_value(&recipe).map_err(|e| Error::VersionRefused(e.to_string()))?;
        let draft = reviewed.needs_draft();
        let amend = move |v: &mut Version| {
            v.extra.insert(BUILT_FROM_PARTS.into(), record);
            if draft {
                v.state = "Draft".into();
            }
        };
        let version = self.version(&id).ok_or_else(|| Error::UnknownVersion(id.clone()))?;
        if version.is_locked() {
            return refuse("This version is finished and locked. Unlock it in Versions, then rebuild.");
        }
        if same_hashes(version, &recipe.result) {
            // The same image again: only what it was built from is new.
            let mut file = self.versions.clone();
            amend(file.versions.iter_mut().find(|v| v.version_id == id).expect("found above"));
            return self.write_versions(file);
        }
        if self.has_draft_changes(&id) {
            return refuse("This version has unsaved edits in a working copy. Save them as a new version or discard them, then rebuild.");
        }
        // The image is replaced as an overwrite replaces one: on the version's
        // own working copy. Another working copy stays as it is meanwhile.
        let previous = self.versions.working_base_version_id.clone();
        let had_draft = self.other_draft(&id);
        if previous != id {
            self.activate_draft(&id)?;
        }
        let mut result = self.replace_image(&images, amend);
        if result.is_err() && self.has_unsaved_edits() {
            // Bytes of a failed build must not stay behind as unsaved edits.
            let _ = self.discard_unsaved_edits();
        }
        if previous != id {
            match self.activate_draft(&previous) {
                Ok(()) if !had_draft => self.release_draft(&id),
                Ok(()) => {}
                Err(e) => result = result.and(Err(e)),
            }
        }
        result
    }

    fn replace_image(&mut self, images: &[Arc<Vec<u8>>], amend: impl FnOnce(&mut Version)) -> Result<(), Error> {
        if let Some(why) = self.replace_unavailable() {
            return refuse(why);
        }
        for (i, image) in images.iter().enumerate() {
            let working = &self.elements[i].working;
            let patches: Vec<Patch> = changed_ranges(working, image)
                .into_iter()
                .map(|r| (r.start as usize, r.end as usize))
                .map(|(s, e)| Patch { offset: s, before: working[s..e].to_vec(), after: image[s..e].to_vec() })
                .collect();
            if !patches.is_empty() {
                self.write_patches(i, &patches)?;
            }
        }
        self.replace_working_version(amend)
    }

    /// Make a version built from parts an ordinary one: it keeps its image and
    /// can be edited, and can no longer be rebuilt.
    pub fn detach_from_parts(&mut self, id: &str) -> Result<(), Error> {
        self.ensure_writable()?;
        let mut file = self.versions.clone();
        let version = file.versions.iter_mut().find(|v| v.version_id == id).ok_or_else(|| Error::UnknownVersion(id.to_owned()))?;
        let Some(record) = version.extra.remove(BUILT_FROM_PARTS).filter(|v| !v.is_null()) else {
            return refuse("This version is not built from parts.");
        };
        // Keep where the image came from in words, now that the list is gone.
        if let Ok(recipe) = PartsRecipe::deserialize(&record) {
            let parts: Vec<&str> = recipe.parts.iter().map(|p| p.name.as_str()).collect();
            if !version.notes.is_empty() {
                version.notes.push('\n');
            }
            version.notes.push_str(&format!("Detached from its parts: {} on {}.", parts.join(" + "), recipe.base.name));
        }
        self.write_versions(file)
    }
}

#[cfg(test)]
mod tests;
