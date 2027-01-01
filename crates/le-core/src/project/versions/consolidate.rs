//! Read-only review of native saved projects, followed by an explicit,
//! separate creation. Drafts, settings and project-specific evidence stay
//! in their source projects. Identities cover every memory in manifest order.

use super::*;
use crate::project::{Element, MANIFEST, remove_tree};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub name: String,
    pub project_id: String,
    fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub source: usize,
    pub version: String,
    pub name: String,
    pub created: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub name: String,
    pub origins: Vec<Origin>,
    pub hashes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Consolidation {
    sources: Vec<Source>,
    memories: Vec<String>,
    revisions: Vec<Revision>,
}

fn fingerprint<T: Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_vec(value).map(|bytes| sha256_hex(&bytes)).map_err(|e| e.to_string())
}

fn snapshot(p: &Project) -> Result<Source, String> {
    Ok(Source {
        path: p.root().canonicalize().map_err(|e| e.to_string())?,
        name: p.manifest.name.clone(),
        project_id: p.manifest.project_id.clone(),
        fingerprint: fingerprint(&(&p.manifest, &p.versions))?,
    })
}

fn original(p: &Project) -> Result<&Version, String> {
    p.version(&p.versions.original_version_id).ok_or_else(|| "The Original marker is missing.".into())
}

fn memory(p: &Project, index: usize) -> Result<Element, String> {
    let mut e = p.manifest.elements[index].clone();
    let hash = &original(p)?.elements[&e.element_id];
    // Each project assigns its own local IDs. Compare the layout itself.
    e.element_id.clear();
    for region in &mut e.regions {
        region.region_id.clear();
    }
    e.sha256 = hash.sha256.clone();
    e.length = hash.length;
    Ok(e)
}

fn compatible(first: &Project, p: &Project) -> Result<(), String> {
    if first.manifest.elements.len() != p.manifest.elements.len() || first.manifest.cpu_profile != p.manifest.cpu_profile {
        return Err(format!("{} has different memories or a different CPU profile.", p.manifest.name));
    }
    for (i, e) in first.manifest.elements.iter().enumerate() {
        let other = &p.manifest.elements[i];
        if memory(first, i)? != memory(p, i)?
            || original(first)?.elements[&e.element_id] != original(p)?.elements[&other.element_id]
            || first.original(i) != p.original(i)
        {
            return Err(format!(
                "{} · memory {} ({}) differs in Original bytes, name, order, regions or address layout.",
                p.manifest.name,
                i + 1,
                other.name
            ));
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<Project, String> {
    Project::open_read_only(path).map_err(|e| format!("{} · {e}", path.display()))
}

impl Consolidation {
    pub fn sources(&self) -> &[Source] {
        &self.sources
    }
    pub fn memories(&self) -> &[String] {
        &self.memories
    }
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// Review all saved revisions. The selected projects must share precisely
    /// the same marked Original, including CPU and file address layouts.
    pub fn preview(paths: &[PathBuf], mut progress: impl FnMut(usize) -> Result<(), String>) -> Result<Self, String> {
        if paths.len() < 2 {
            return Err("Select at least two distinct saved projects.".into());
        }
        let first = read(&paths[0])?;
        let mut result =
            Self { memories: first.manifest.elements.iter().map(|e| e.name.clone()).collect(), sources: Vec::new(), revisions: Vec::new() };
        let mut signatures = BTreeMap::<String, usize>::new();
        let mut names = BTreeSet::new();
        for (source, path) in paths.iter().enumerate() {
            progress(source)?;
            let p = read(path)?;
            compatible(&first, &p)?;
            let info = snapshot(&p)?;
            if result.sources.iter().any(|s| s.path == info.path) {
                return Err("The same project was selected twice.".into());
            }
            result.sources.push(info);
            let base = original(&p)?;
            for version in std::iter::once(base).chain(p.versions.versions.iter().filter(|v| v.version_id != base.version_id)) {
                progress(source)?;
                let mut hashes = Vec::new();
                for (i, element) in p.manifest.elements.iter().enumerate() {
                    // Never accept a manifest or disposable cache as byte evidence.
                    p.rebuild_version(&version.version_id, i).map_err(|e| e.to_string())?;
                    hashes.push(&version.elements[&element.element_id]);
                }
                let origin =
                    Origin { source, version: version.version_id.clone(), name: version.name.clone(), created: version.created_at.clone() };
                let key = fingerprint(&hashes)?;
                if let Some(&index) = signatures.get(&key) {
                    result.revisions[index].origins.push(origin);
                    continue;
                }
                let stem = if result.revisions.is_empty() {
                    "Original"
                } else if version.name.trim().is_empty() {
                    "Version"
                } else {
                    version.name.trim()
                };
                let mut name = stem.to_owned();
                let mut n = 2;
                while !names.insert(name.to_lowercase()) {
                    name = format!("{stem} ({n})");
                    n += 1;
                }
                signatures.insert(key, result.revisions.len());
                result.revisions.push(Revision { name, origins: vec![origin], hashes: hashes.iter().map(|h| h.sha256.clone()).collect() });
            }
        }
        Ok(result)
    }

    fn checked(&self, index: usize) -> Result<Project, String> {
        let source = &self.sources[index];
        let p = read(&source.path)?;
        if snapshot(&p)? != *source {
            return Err(format!("{} changed. Review the saved versions again.", source.name));
        }
        Ok(p)
    }

    /// A new, independently verifiable native project. No source is writable.
    /// Only an exclusively reserved new directory can be cleaned up on error.
    pub fn create(&self, path: &Path, mut progress: impl FnMut(usize) -> Result<(), String>) -> Result<(), String> {
        let name = path.file_stem().and_then(|n| n.to_str()).filter(|s| !s.trim().is_empty()).ok_or("Choose a new project name.")?;
        let parent = path.parent().ok_or("Choose a destination folder.")?.canonicalize().map_err(|e| e.to_string())?;
        if path.extension().is_none_or(|x| !x.eq_ignore_ascii_case("ltproj"))
            || parent.ancestors().any(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ltproj")))
        {
            return Err("Choose a new .ltproj folder outside all project folders.".into());
        }
        let target = parent.join(path.file_name().ok_or("Choose a project folder.")?);
        progress(0)?;
        for i in 0..self.sources.len() {
            self.checked(i)?;
        }
        fs::create_dir(&target).map_err(|e| format!("Choose an unused project name. {e}"))?;
        let result = self.write(&target, name, &mut progress);
        if let Err(why) = result {
            if let Err(e) = remove_tree(&target) {
                return Err(format!("{why} Could not remove the unfinished project {}. {e}", target.display()));
            }
            return Err(why);
        }
        Ok(())
    }

    fn metadata(
        &self,
        revision: &Revision,
        source: &Version,
        project: &Project,
        target: &Project,
        id: String,
        parent_id: Option<String>,
    ) -> Version {
        let provenance:Vec<_> = revision.origins.iter().map(|o| {
            let s=&self.sources[o.source];
            serde_json::json!({"project":s.name,"projectId":s.project_id,"path":s.path.to_string_lossy(),"version":o.name,"versionId":o.version,"savedAt":o.created})
        }).collect();
        let mut notes = source.notes.clone();
        for o in &revision.origins {
            if !notes.is_empty() {
                notes.push('\n');
            }
            notes.push_str(&format!("Saved in {} · {} · {} · {}", self.sources[o.source].name, o.name, o.created, o.version));
        }
        let elements = target
            .manifest
            .elements
            .iter()
            .zip(&project.manifest.elements)
            .map(|(to, from)| (to.element_id.clone(), source.elements[&from.element_id].clone()))
            .collect();
        Version {
            version_id: id,
            parent_id,
            import_path: None,
            name: revision.name.clone(),
            notes,
            state: source.state.clone(),
            created_at: now_utc(),
            elements,
            extra: BTreeMap::from([("consolidatedFrom".to_owned(), provenance.into())]),
        }
    }

    fn write(&self, path: &Path, name: &str, progress: &mut impl FnMut(usize) -> Result<(), String>) -> Result<(), String> {
        let first = self.checked(0)?;
        let base = original(&first)?;
        let initial = first.rebuild_version(&base.version_id, 0).map_err(|e| e.to_string())?;
        let mut target = Project::create(path, name, initial).map_err(|e| e.to_string())?;
        let root = target.root_version_id().to_string();
        target.manifest.cpu_profile = first.manifest.cpu_profile.clone();
        for i in 0..first.manifest.elements.len() {
            let mut e = memory(&first, i)?;
            for region in &mut e.regions {
                region.region_id = new_id();
            }
            if i == 0 {
                e.element_id = target.manifest.elements[0].element_id.clone();
                target.manifest.elements[0] = e;
            } else {
                e.element_id = new_id();
                let bytes = Arc::new(first.rebuild_version(&base.version_id, i).map_err(|e| e.to_string())?);
                let bin = path.join("elements").join(format!("{}.bin", e.element_id));
                atomic_write(&bin, &bytes).map_err(|e| e.to_string())?;
                let mut perms = fs::metadata(&bin).map_err(|e| e.to_string())?.permissions();
                perms.set_readonly(true);
                fs::set_permissions(&bin, perms).map_err(|e| e.to_string())?;
                target.elements.push(ElementBytes { working: bytes.to_vec(), base: bytes.clone(), original: bytes });
                target.manifest.elements.push(e);
            }
        }
        let mut versions = target.versions.clone();
        versions.versions[0] = self.metadata(&self.revisions[0], base, &first, &target, root.clone(), None);
        target.write_versions(versions).map_err(|e| e.to_string())?;
        target.write_json(MANIFEST, &target.manifest.clone()).map_err(|e| e.to_string())?;
        let parents = target.images_of(&root).map_err(|e| e.to_string())?;
        let mut current = 0;
        let mut source = first;
        for (i, revision) in self.revisions.iter().enumerate().skip(1) {
            progress(i)?;
            let origin = &revision.origins[0];
            if current != origin.source {
                current = origin.source;
                source = self.checked(current)?;
            }
            let version = source.version(&origin.version).ok_or("The source version disappeared.")?;
            let mut images = Vec::new();
            for index in 0..self.memories.len() {
                images.push(Arc::new(source.rebuild_version(&version.version_id, index).map_err(|e| e.to_string())?));
            }
            let mut versions = target.versions.clone();
            versions.versions.push(self.metadata(revision, version, &source, &target, new_id(), Some(root.clone())));
            target.publish_addition(versions, &images, &parents, false).map_err(|e| e.to_string())?;
        }
        drop(target);
        progress(self.revisions.len())?;
        let saved = read(path)?;
        saved.verify_versions().map_err(|e| e.to_string())?;
        if saved.versions.versions.len() != self.revisions.len() {
            return Err("Saved version count differs from the preview.".into());
        }
        for i in 0..self.sources.len() {
            self.checked(i)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
