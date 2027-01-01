//! Check a provider's closed project against the accepted image and map
//! selection. The provider keeps ownership until the last verified copy.
use super::{Format, NativeProject, NativeSelection};
use le_core::ltdef;
use le_core::{
    maps::Pack,
    project::{self, Manifest, OpenReport, Project, ReadOnlyReason, VersionsFile, attachments, fsio},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub struct Delivered {
    package: Box<dyn NativeProject>,
    checked: Snapshot,
}

// Keep the checked IDs, version hashes, definitions and provenance. A
// subsequent open must independently rebuild each version from disk.
#[derive(PartialEq)]
struct Snapshot {
    manifest: Manifest,
    versions: VersionsFile,
    details: project::versions::VersionDetailsFile,
    pack: Option<Pack>,
    input: attachments::Attachment,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Snapshot {
    fn read(p: &Project, writable: bool) -> Result<Self, String> {
        let expected = OpenReport { read_only: (!writable).then_some(ReadOnlyReason::Requested), ..Default::default() };
        if p.report() != &expected || p.element_count() != 1 || p.working(0) != p.original(0) || p.has_unsaved_edits() {
            return Err("The delivered project has unexpected edits, memories or recovery issues.".into());
        }
        let tree = p.versions();
        if tree.working_base_version_id != tree.original_version_id
            || !tree.working_drafts.is_empty()
            || tree.versions.len() > 64
            || tree.versions.iter().enumerate().any(|(n, v)| {
                v.elements.len() != 1
                    || v.elements.values().any(|e| e.layout.is_some())
                    || (n == 0 && (v.version_id != tree.original_version_id || v.parent_id.is_some()))
            })
        {
            return Err("The delivered project has an unexpected version tree.".into());
        }
        let files = p.attachments().map_err(text)?;
        let [input] = files.as_slice() else { return Err("Expected one retained project source.".into()) };
        if input.kind != attachments::CONVERTED_FILE
            || input.version_id.as_ref() != Some(&tree.original_version_id)
            || input.pack_id.is_some()
            || input.log.is_some()
            || input.length > le_core::limits::MAX_OLS_BYTES
        {
            return Err("The project source is not linked to the Original.".into());
        }
        let path = p.attachment_path(input).map_err(text)?;
        let actual = fsio::fingerprint_confined(p.root(), &path, input.length).map_err(text)?;
        if actual.len != input.length || actual.sha256 != input.sha256 {
            return Err("The retained project source failed verification.".into());
        }
        let mut packs = p.pack_list();
        let pack = match (packs.next(), packs.next()) {
            (None, None) => None,
            (Some((pack, true)), None) => Some(pack.clone()),
            _ => return Err("Unexpected map packs in the delivered project.".into()),
        };
        let details = p.version_details().map_err(text)?;
        // At most one reviewed comment per version and one for the project.
        if !details.versions.is_empty() || !details.folders.is_empty() || details.comments.len() > tree.versions.len() + 1 {
            return Err("The project contains unreviewed version details.".into());
        }
        check_files(p, input, !details.comments.is_empty())?;
        p.verify_versions().map_err(text)?;
        Ok(Self { manifest: p.manifest().clone(), versions: tree.clone(), details, pack, input: input.clone() })
    }
}

// A native import includes only the files for its reviewed versions,
// definition and retained input. A provider cannot add unrelated files.
fn check_files(p: &Project, input: &attachments::Attachment, has_comments: bool) -> Result<(), String> {
    use project::{CACHE_DIR, COMMENTS, JOURNAL, MANIFEST, PACKS, SUMMARY, VERSIONS};
    let mut allowed: BTreeSet<PathBuf> =
        [MANIFEST, SUMMARY, COMMENTS, JOURNAL, VERSIONS, PACKS, attachments::ATTACHMENTS].into_iter().map(PathBuf::from).collect();
    if has_comments {
        allowed.insert(project::versions::VERSION_DETAILS.into());
    }
    // Project and version comments must not be injected as unrelated address annotations.
    let raw = fsio::read_confined(p.root(), &p.root().join(COMMENTS), le_core::limits::MAX_PROJECT_JSON_BYTES).map_err(text)?;
    let notes: project::CommentsFile = serde_json::from_slice(&raw).map_err(text)?;
    if !notes.comments.is_empty() || !notes.extra.is_empty() {
        return Err("The project contains unreviewed address notes.".into());
    }
    let id = &p.active_element().element_id;
    allowed.insert(format!("elements/{id}.bin").into());
    allowed.insert(input.relative_path()?.into());
    for v in p.versions().versions.iter().skip(1) {
        allowed.insert(project::blob_file(&v.version_id, id).into());
    }
    for (pack, _) in p.pack_list() {
        allowed.insert(project::pack_file(&pack.pack_id).into());
    }
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(p.root().join(&dir)).map_err(text)? {
            let entry = entry.map_err(text)?;
            let path = dir.join(entry.file_name());
            let kind = entry.file_type().map_err(text)?;
            if kind.is_dir() && path == Path::new(CACHE_DIR) {
                continue;
            }
            if kind.is_dir() && allowed.iter().any(|f| f.starts_with(&path) && f != &path) && fsio::is_inside(p.root(), &entry.path()) {
                dirs.push(path);
            } else if !kind.is_file() || !allowed.contains(&path) {
                return Err(format!("Unexpected file in the delivered project: {}", path.display()));
            }
        }
    }
    Ok(())
}

// Core verifies the version blobs and the graph independently. Also bind the
// reviewed source slots to the actual parent IDs, even for identical images.
fn check_versions(checked: &Snapshot, s: &NativeSelection<'_>, plan: &[(usize, Option<usize>)]) -> Result<(), String> {
    let tree = &checked.versions;
    let element = &checked.manifest.elements[0];
    if tree.versions.len() != plan.len() || element.sha256 != s.proposal.images[s.original].sha256 {
        return Err("The delivered versions differ from the selected images.".into());
    }
    let mut native_ids = vec![None; s.proposal.images.len()];
    let mut comments = BTreeMap::new();
    let mut comment_ids = BTreeSet::new();
    for c in &checked.details.comments {
        if !project::is_safe_id(&c.comment_id)
            || !comment_ids.insert(&c.comment_id)
            || c.author != "WinOLS"
            || c.text.is_empty()
            || comments.insert(c.version_id.as_deref(), c.text.as_str()).is_some()
        {
            return Err("Invalid or duplicate project or version comment.".into());
        }
    }
    if comments.remove(&None).unwrap_or_default() != s.proposal.project_comment {
        return Err("The project comment differs from the reviewed source.".into());
    }
    for (&(slot, parent), v) in plan.iter().zip(&tree.versions) {
        let expected_parent = parent.map(|i| native_ids[i].ok_or("Missing selected version parent.")).transpose()?;
        if v.parent_id.as_deref() != expected_parent || v.elements[&element.element_id].sha256 != s.proposal.images[slot].sha256 {
            return Err("The delivered versions or parents differ from the selection.".into());
        }
        native_ids[slot] = Some(v.version_id.as_str());
        if s.proposal.history.is_empty() && (v.extra.contains_key("displayRoot") || v.extra.contains_key("sourceChangedAt")) {
            return Err("The project contains unreviewed source version details.".into());
        }
        if let Some(record) = s.proposal.history.get(slot) {
            let top_level = parent.is_some() && record.parent.is_none();
            let dates = s.proposal.version_dates.get(slot);
            // A displayed sibling and a real child of Original may share
            // the same binary base. Verify both relationships separately.
            let display_parent = if top_level { None } else { expected_parent };
            if v.name != record.name
                || v.display_parent_id() != display_parent
                || v.extra.len() != usize::from(top_level) + usize::from(dates.is_some())
                || dates.is_some_and(|d| {
                    v.created_at != fsio::format_utc(d.created.into())
                        || v.source_changed_at() != Some(fsio::format_utc(d.changed.into()).as_str())
                })
                || !v.notes.is_empty()
                || !v.state.is_empty()
                || v.import_path.is_some()
                || v.elements.values().any(|e| !e.extra.is_empty())
                || comments.remove(&Some(v.version_id.as_str())).unwrap_or_default() != record.comment
            {
                return Err("The imported version details differ from the reviewed history.".into());
            }
        }
    }
    if !comments.is_empty() {
        return Err("The project includes unreviewed version comments.".into());
    }
    Ok(())
}

pub fn validate(package: Box<dyn NativeProject>, selection: &NativeSelection<'_>) -> Result<Delivered, String> {
    let s = selection;
    s.proposal.check(s.request)?;
    let input = &s.request.inputs[0];
    if input.format != Format::Ols
        || !project::is_safe_file_name(s.name)
        || !Path::new(s.name).extension().is_some_and(|e| e.eq_ignore_ascii_case("ols"))
    {
        return Err("Choose a WinOLS project for this import.".into());
    }
    let plan = s.version_plan()?;
    let checked = project::inspect_closed_project(package.root(), None, |p| Snapshot::read(p, false)).map_err(text)?;
    check_versions(&checked, s, &plan)?;
    let element = &checked.manifest.elements[0];
    if checked.input.source != s.name
        || checked.input.file_name != attachments::safe_file_name(s.name)
        || checked.input.sha256 != fsio::sha256_hex(&input.bytes)
        || checked.input.length != input.bytes.len() as u64
    {
        return Err("The project retained a different source file.".into());
    }
    let conversion = checked.input.conversion.as_ref().ok_or("The source has no conversion details.")?;
    let provider = &conversion.provider;
    if provider.id.trim().is_empty()
        || provider.name.trim().is_empty()
        || provider.version.trim().is_empty()
        || provider.contract == 0
        || !conversion.notes.starts_with(&s.proposal.notes)
    {
        return Err("The delivered project has incomplete conversion details.".into());
    }
    for (key, value) in &s.proposal.metadata {
        if !value.trim().is_empty() && checked.manifest.properties.get(&format!("source.{key}")).map(String::as_str) != Some(value.trim()) {
            return Err("The project is missing reviewed source metadata.".into());
        }
    }
    if s.include_maps {
        let bytes = s.proposal.definition.as_deref().filter(|_| s.original == 0).ok_or("No definition for the selected Original.")?;
        let actual = checked.pack.as_ref().ok_or("The selected map pack is missing.")?;
        let mut expected = read_maps(bytes, &element.element_id, &s.proposal.images[0].bytes)?.0.pack;
        // The reader may generate a new pack ID and timestamp when omitted.
        expected.pack_id.clone_from(&actual.pack_id);
        expected.created_at.clone_from(&actual.created_at);
        let source = expected.source.get_or_insert_with(Default::default);
        if source.format.trim().is_empty() {
            source.format = "WinOLS OLS".into();
        }
        source.file_name = s.name.into();
        source.converter = Some(provider.clone());
        if let (Some(to), Some(from)) = (&mut expected.source, &actual.source) {
            to.imported_at.clone_from(&from.imported_at);
        }
        expected.resolve_tables();
        if &expected != actual {
            return Err("The delivered definitions differ from the reviewed map pack.".into());
        }
    } else if checked.pack.is_some() {
        return Err("The project includes an unselected map pack.".into());
    }
    Ok(Delivered { package, checked })
}

impl Delivered {
    /// The source and provider that were verified with the returned project.
    pub fn conversion(&self) -> &le_core::provenance::Conversion {
        self.checked.input.conversion.as_ref().expect("validated native project")
    }

    fn verify(&self, p: &Project, writable: bool) -> Result<(), String> {
        if Snapshot::read(p, writable)? != self.checked {
            return Err("The delivered project changed after review.".into());
        }
        Ok(())
    }

    pub fn original(&self) -> Result<Vec<u8>, String> {
        project::inspect_closed_project(self.package.root(), None, |p| {
            self.verify(p, false)?;
            Ok(p.original(0).ok_or("Missing Original.")?.to_vec())
        })
        .map_err(text)
    }

    pub fn install(&self, folder: &Path, name: &str, properties: &BTreeMap<String, String>) -> Result<Project, String> {
        project::inspect_closed_project(self.package.root(), Some(folder), |p| self.verify(p, false)).map_err(text)?;
        let mut p = Project::open(folder).map_err(text)?;
        self.verify(&p, true)?;
        p.set_name(name).map_err(text)?;
        p.set_properties(properties).map_err(text)?;
        Ok(p)
    }
}

pub fn map_target(element: &str, image: &[u8]) -> ltdef::ElementInfo {
    ltdef::ElementInfo { element_id: element.into(), name: "Image".into(), length: image.len() as u64, sha256: fsio::sha256_hex(image) }
}

pub fn read_maps(bytes: &[u8], element: &str, image: &[u8]) -> Result<(ltdef::Imported, Vec<String>), String> {
    let got = ltdef::read_converted(bytes, &[map_target(element, image)], Some(image))?;
    if got.placement.fit != ltdef::Fit::Same
        || got.target.length != image.len() as u64
        || !got.imported.skipped.is_empty()
        || !got.imported.differing.is_empty()
    {
        return Err("The recovered map list does not match the baseline image.".into());
    }
    Ok((got.imported, got.notes))
}
