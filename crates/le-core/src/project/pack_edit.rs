//! All the definitions in a history step cross the project boundary together.
//!
//! Stage new files before withdrawing the index. Renaming the old index
//! aside starts the recoverable interval, publishing the final index ends it.
//! An older reader cannot open a half-published group. Renaming old packs
//! aside lets rollback run without large writes on a full disk. Only the
//! writer may recover the group, before normal cleanup of temporary files.

use super::*;
use crate::maps::Pack;
use std::collections::{BTreeSet, HashSet};

const OLD_INDEX: &str = "packs/.packs.json.tmp-original";
const PLAN: &str = "packs/.packs.json.tmp-plan";
const NEW_INDEX: &str = "packs/.packs.json.tmp-publish";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    project_id: String,
    original_sha256: String,
    files: Vec<Change>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: String,
    before: Option<String>,
    after: Option<String>,
}

fn staged(root: &Path, i: usize, kind: &str) -> PathBuf {
    root.join(format!("packs/.pack-{i}.tmp-{kind}"))
}

fn valid_name(id: &str) -> bool {
    is_safe_id(id) && !id.eq_ignore_ascii_case("packs")
}

fn invalid(root: &Path, reason: impl Into<String>) -> Error {
    Error::Invalid { path: root.join(PACKS), reason: reason.into() }
}

fn content(root: &Path, path: &Path) -> Result<Option<Vec<u8>>, Error> {
    match fsio::read_confined(root, path, limits::MAX_DEFINITION_BYTES) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_at(path)(e)),
    }
}

fn verify(root: &Path, path: &Path, expected: Option<&str>) -> Result<(), Error> {
    let actual = content(root, path)?.map(|data| sha256_hex(&data));
    if actual.as_deref() != expected {
        return Err(Error::ExternalChange(path.to_owned()));
    }
    Ok(())
}

fn move_file(from: &Path, to: &Path) -> Result<(), Error> {
    if to.try_exists().map_err(io_at(to))? {
        return Err(Error::ExternalChange(to.to_owned()));
    }
    #[cfg(test)]
    tests::before_rename(to)?;
    fs::rename(from, to).map_err(io_at(to))?;
    let dir = to.parent().expect("a file in the packs directory");
    fsio::sync_dir(dir).map_err(io_at(dir))
}

impl Project {
    fn prepare_pack(&self, pack: &mut Pack) -> Result<(), Error> {
        let path = self.root.join(pack_file(&pack.pack_id));
        if pack.schema_version > crate::maps::PACK_SCHEMA_VERSION {
            return Err(Error::NewerSchema { path, found: pack.schema_version, supported: crate::maps::PACK_SCHEMA_VERSION });
        }
        let bad = |reason| Error::Invalid { path: path.clone(), reason };
        pack.schema_version = crate::maps::PACK_SCHEMA_VERSION;
        pack.validate().map_err(bad)?;
        let len = |id: &str| self.manifest.elements.iter().find(|e| e.element_id == id).map(|e| e.length as usize);
        for m in &pack.maps {
            let size = len(&m.element_id).ok_or_else(|| bad(format!("map \"{}\" names an unknown element", m.name)))?;
            m.validate(size).map_err(|r| bad(format!("map \"{}\": {r}", m.name)))?;
        }
        pack.validate_placement(len).map_err(bad)?;
        pack.sync_linear_fits();
        pack.resolve_tables();
        Ok(())
    }

    /// Submit one definitions edit, including its optional final order.
    /// An absent pack is deleted. Existing packs keep their enabled state,
    /// restored packs listed in disabled come back switched off.
    pub fn apply_pack_changes(
        &mut self,
        mut changes: Vec<(String, Option<Pack>)>,
        order: Option<&[String]>,
        disabled: &HashSet<String>,
    ) -> Result<(), Error> {
        if let Some(why) = &self.report.read_only {
            return Err(Error::ReadOnly(why.clone()));
        }
        if let Some(e) = self.journal_failure() {
            return Err(e);
        }
        let root = &self.root;
        let mut index = self.packs.clone();
        let mut ids = BTreeSet::new();
        for (id, state) in &mut changes {
            if !valid_name(id) || !ids.insert(id.to_ascii_lowercase()) {
                return Err(invalid(root, format!("invalid or repeated pack ID {id}")));
            }
            if let Some(pack) = state {
                if pack.pack_id != *id {
                    return Err(invalid(root, format!("pack ID does not match {id}")));
                }
                self.prepare_pack(pack)?;
                if self.pack(id).is_none() {
                    index.packs.push(PackEntry { pack_id: id.clone(), enabled: !disabled.contains(id) });
                }
            } else {
                index.packs.retain(|entry| entry.pack_id != *id);
            }
        }
        if index.packs.len() > limits::MAX_PACKS {
            return Err(invalid(root, "too many packs"));
        }
        if let Some(order) = order {
            let mut entries: BTreeMap<_, _> = index.packs.into_iter().map(|p| (p.pack_id.clone(), p)).collect();
            index.packs = order
                .iter()
                .map(|id| entries.remove(id).ok_or_else(|| invalid(root, "unknown or repeated pack in order")))
                .collect::<Result<_, _>>()?;
            if !entries.is_empty() {
                return Err(invalid(root, "incomplete pack order"));
            }
        }

        changes.retain(|(id, state)| state.is_some() || self.pack(id).is_some());
        if index == self.packs && changes.is_empty() {
            return Ok(());
        }
        check_layout(root)?;
        self.check_unchanged(PACKS)?;
        // The usual one-pack edit and an order-only change each need just
        // the normal atomic file replacement.
        if changes.is_empty() {
            self.write_json(PACKS, &index)?;
        } else if index == self.packs && changes.len() == 1 {
            let (id, state) = changes.pop().unwrap();
            let pack = state.expect("no index change");
            let name = pack_file(&id);
            self.check_unchanged(&name)?;
            self.write_json(&name, &pack)?;
            let slot = self.pack_data.iter_mut().find(|p| p.pack_id == id).unwrap();
            *slot = pack;
            self.pack_generation = self.pack_generation.wrapping_add(1);
            return Ok(());
        } else {
            self.publish_packs(&changes, &index)?;
        }

        let mut packs: BTreeMap<_, _> = self.pack_data.drain(..).map(|p| (p.pack_id.clone(), p)).collect();
        for (id, pack) in changes {
            if let Some(p) = pack {
                packs.insert(id, p);
            }
        }
        self.pack_data = index.packs.iter().map(|entry| packs.remove(&entry.pack_id).expect("validated pack order")).collect();
        self.packs = index;
        self.pack_generation = self.pack_generation.wrapping_add(1);
        Ok(())
    }

    fn publish_packs(&mut self, changes: &[(String, Option<Pack>)], index: &PacksFile) -> Result<(), Error> {
        let root = &self.root;
        let mut plan = Plan {
            project_id: self.manifest.project_id.clone(),
            original_sha256: self.known[PACKS].as_ref().unwrap().sha256.clone(),
            files: Vec::new(),
        };
        let mut hashes = Vec::new();
        for name in [OLD_INDEX, NEW_INDEX, PLAN] {
            verify(root, &root.join(name), None)?;
        }
        let stage = |path: &Path, data: &[u8]| atomic_write(path, data).map_err(io_at(path));
        let publish = (|| {
            for (i, (id, state)) in changes.iter().enumerate() {
                let name = pack_file(id);
                let before = self.known.get(&name).and_then(Option::as_ref).map(|h| h.sha256.clone());
                verify(root, &root.join(&name), before.as_deref())?;
                let after = if let Some(pack) = state {
                    let bytes = self.encode_json(&name, pack)?;
                    stage(&staged(root, i, "new"), &bytes)?;
                    Some(Fingerprint::of(&bytes))
                } else {
                    None
                };
                plan.files.push(Change { id: id.clone(), before, after: after.as_ref().map(|fp| fp.sha256.clone()) });
                hashes.push((name, after));
            }
            let bytes = self.encode_json(PACKS, index)?;
            stage(&root.join(NEW_INDEX), &bytes)?;
            stage(&root.join(PLAN), &self.encode_json(PLAN, &plan)?)?;
            self.check_unchanged(MANIFEST)?;
            self.check_unchanged(PACKS)?;
            move_file(&root.join(PACKS), &root.join(OLD_INDEX))?;
            for (i, change) in plan.files.iter().enumerate() {
                let path = root.join(pack_file(&change.id));
                verify(root, &path, change.before.as_deref())?;
                if change.before.is_some() {
                    move_file(&path, &staged(root, i, "old"))?;
                }
                if let Some(hash) = &change.after {
                    let new = staged(root, i, "new");
                    verify(root, &new, Some(hash))?;
                    move_file(&new, &path)?;
                }
            }
            let fingerprint = Fingerprint::of(&bytes);
            verify(root, &root.join(NEW_INDEX), Some(&fingerprint.sha256))?;
            move_file(&root.join(NEW_INDEX), &root.join(PACKS))?;
            hashes.push((PACKS.to_owned(), Some(fingerprint)));
            Ok(())
        })();

        if let Err(e) = publish {
            if root.join(OLD_INDEX).try_exists().unwrap_or(true)
                && let Err(recovery) = plan.rollback(root, &self.manifest)
            {
                self.report.read_only = Some(ReadOnlyReason::PackRecovery);
                return Err(invalid(root, format!("{e}. Could not restore the pack edit ({recovery}). Reopen the project to recover.")));
            }
            plan.cleanup(root);
            return Err(e);
        }
        plan.cleanup(root);
        for (name, fingerprint) in hashes {
            if let Some(hash) = fingerprint {
                self.known.insert(name, Some(hash));
            } else {
                self.known.remove(&name);
            }
        }
        Ok(())
    }
}

impl Plan {
    fn rollback(&self, root: &Path, manifest: &Manifest) -> Result<(), Error> {
        let previous = root.join(OLD_INDEX);
        // A replacement index means somebody else wrote into the folder
        // during the edit. Never overwrite that index or its packs.
        verify(root, &root.join(PACKS), None)?;
        let bytes = fsio::read_confined(root, &previous, limits::MAX_PROJECT_JSON_BYTES).map_err(io_at(&previous))?;
        if self.project_id != manifest.project_id || self.original_sha256 != sha256_hex(&bytes) || self.files.len() > 2 * limits::MAX_PACKS
        {
            return Err(invalid(root, "pack transaction does not match this project"));
        }
        let index: PacksFile = serde_json::from_slice(&bytes).map_err(|e| invalid(root, e.to_string()))?;
        if index.schema_version != SCHEMA_VERSION || index.packs.len() > limits::MAX_PACKS {
            return Err(invalid(root, "unrecognised original pack index"));
        }
        let ids: BTreeSet<_> = index.packs.iter().map(|p| &p.pack_id).collect();
        let mut touched = BTreeSet::new();
        for change in &self.files {
            if !valid_name(&change.id)
                || !touched.insert(change.id.to_ascii_lowercase())
                || ids.contains(&change.id) != change.before.is_some()
            {
                return Err(invalid(root, "invalid pack transaction"));
            }
        }
        // Reversing each rename is itself restartable. Only move a file
        // whose content still matches the corresponding transaction side.
        for (i, change) in self.files.iter().enumerate().rev() {
            let path = root.join(pack_file(&change.id));
            let old = staged(root, i, "old");
            if let Some(hash) = &change.before {
                if !old.try_exists().map_err(io_at(&old))? {
                    verify(root, &path, Some(hash))?;
                    continue;
                }
                verify(root, &old, Some(hash))?;
            }
            if path.try_exists().map_err(io_at(&path))? {
                verify(root, &path, change.after.as_deref())?;
                move_file(&path, &staged(root, i, "new"))?;
            }
            if change.before.is_some() {
                move_file(&old, &path)?;
            }
        }
        move_file(&previous, &root.join(PACKS))
    }

    fn cleanup(&self, root: &Path) {
        for name in [OLD_INDEX, NEW_INDEX, PLAN] {
            let _ = fs::remove_file(root.join(name));
        }
        for i in 0..self.files.len() {
            for kind in ["new", "old"] {
                let _ = fs::remove_file(staged(root, i, kind));
            }
        }
    }
}

pub(super) fn recover_if_needed(root: &Path, manifest: &Manifest, writer: Option<&File>) -> Result<(), Error> {
    let index = root.join(PACKS);
    if !root.join(OLD_INDEX).exists() {
        return Ok(());
    }
    if index.try_exists().map_err(io_at(&index))? {
        let staged = root.join(NEW_INDEX);
        if staged.try_exists().map_err(io_at(&staged))? {
            return Err(Error::ExternalChange(index));
        }
        return Ok(()); // The new index was published, cleanup was interrupted.
    }
    if writer.is_none() {
        return Err(invalid(root, "an interrupted pack edit requires a writer to recover it"));
    }
    let path = root.join(PLAN);
    let bytes = fsio::read_confined(root, &path, limits::MAX_PROJECT_JSON_BYTES).map_err(io_at(&path))?;
    let plan: Plan = serde_json::from_slice(&bytes).map_err(|e| invalid(root, e.to_string()))?;
    plan.rollback(root, manifest)?;
    plan.cleanup(root);
    Ok(())
}

#[cfg(test)]
mod tests;
