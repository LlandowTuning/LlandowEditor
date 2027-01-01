use super::*;
use crate::services::plugins::review_scan::interpretation;

impl MapsUi {
    /// Another editor committed definitions. Keep open tables and their views
    /// where the map still exists, but never submit an old definition over it.
    pub(crate) fn shared_packs_changed(&mut self, project: &Project) {
        self.generation += 1;
        self.bands_for = None;
        self.forget_missing(project);
        let preview = self.form.take().is_some()
            | self.merging.take().is_some()
            | self.renaming.take().is_some()
            | self.confirm_pack_delete.take().is_some()
            | self.confirm_delete.take().is_some();
        self.manager = Default::default();
        self.batch = Default::default();
        self.pending.clear();
        if preview {
            self.problem = Some("Another editor changed the map definitions. Reopen the map to review the latest changes.".into());
        }
    }

    /// Apply the full group before exposing any of it to Undo.
    pub(super) fn change_packs(&mut self, project: &mut Project, label: &str, changes: Vec<(String, Option<Pack>)>) -> bool {
        if changes.iter().any(|(id, pack)| {
            pack.as_ref().is_some_and(|after| project.pack(id).is_some_and(|before| before.is_source() || after.is_source()))
        }) {
            self.problem = Some("Use Map properties to save your changes in a personal map set.".into());
            return false;
        }
        self.commit_packs(project, label, changes)
    }

    /// Only move original records between the visible and hidden lists. Never
    /// accept edited source definitions through the regular pack edit path.
    pub(super) fn set_source_hidden(&mut self, project: &mut Project, id: &str, ids: &[String], hidden: bool) {
        let Some(pack) = project.pack(id).filter(|p| project.is_writable() && p.is_source()) else { return };
        let Some(after) = (if hidden { pack.with_dismissed(ids) } else { pack.with_restored(ids) }) else { return };
        let verb = if hidden { "hide" } else { "restore" };
        let label = match ids {
            [id] => format!("{verb} {}", pack.map(id).or_else(|| after.map(id)).map_or("map", |m| m.name.as_str())),
            _ => format!("{verb} {} maps", ids.len()),
        };
        if self.commit_packs(project, &label, vec![(id.to_owned(), Some(after))])
            && hidden
            && self.form.as_ref().is_some_and(|f| f.pack.as_deref() == Some(id) && ids.contains(&f.base.map_id))
        {
            self.form = None;
        }
    }

    /// Save the edited definition and hide the exact source row in one
    /// project transaction. Undo must bring both packs back together.
    pub(super) fn save_source_edit(&mut self, project: &mut Project, map: MapDef) -> Result<(), String> {
        let stale = "The source map changed. Reopen its properties.";
        let form = self.form.as_ref().ok_or(stale)?;
        let edit = form.source.as_ref().filter(|e| e.reviewed() && project.is_writable()).ok_or(stale)?;
        let source = project
            .pack(form.pack.as_deref().ok_or(stale)?)
            .filter(|p| p.is_source() && p.map(&map.map_id) == Some(&edit.original))
            .ok_or(stale)?;
        let mut target = match &edit.destination {
            Some(id) => personal_packs(project).find(|p| p.pack_id == *id).cloned().ok_or("Choose an available personal map set.")?,
            None => save_destination(project).cloned().unwrap_or_else(|| Pack::new(DEFAULT_PACK_NAME, Origin::User)),
        };
        let item = manager::copy::personal_map(source, &mut target, map, &edit.reason);
        let key = interpretation(&item);
        if let Some(existing) =
            target.maps.iter().find(|m| m.element_id == item.element_id && m.address == item.address && interpretation(m) == key)
        {
            return Err(format!(
                "“{}” already contains “{}” at {:08X}. Choose another map set or edit that map.",
                target.name, existing.name, item.address
            ));
        }
        let hidden = source.with_dismissed(std::slice::from_ref(&edit.original.map_id)).ok_or(stale)?;
        let label = format!("save {} to {}", item.name, target.name);
        let (pack_id, map_id) = (target.pack_id.clone(), item.map_id.clone());
        target.maps.push(item);
        let changes = vec![(pack_id.clone(), Some(target)), (source.pack_id.clone(), Some(hidden))];
        if !self.commit_packs(project, &label, changes) {
            return Err(self.problem.take().unwrap_or_else(|| "Could not save the map.".into()));
        }
        self.form = None;
        self.pick(project, &pack_id, &map_id);
        self.open_window(&pack_id, &map_id);
        Ok(())
    }

    /// A whole-file import can bind a verified project pack to a path on its
    /// first refresh. Return whether the exact file is already in the project.
    pub(super) fn sync_import(
        &mut self,
        project: &mut Project,
        source: &crate::services::hosted_import::Source,
        mut pack: Pack,
        update: Option<&str>,
    ) -> Result<bool, String> {
        let (initial, retained) = source.project_source(project, &pack)?;
        let previous = project.pack(&pack.pack_id);
        if pack.origin != Origin::Imported
            || pack.owner.as_deref() != Some(source.owner().as_str())
            || previous.map(|old| old.pack_id.as_str()) != update
            || initial.as_deref().is_some_and(|id| Some(id) != update)
            || previous
                .is_some_and(|old| old.origin != Origin::Imported || (old.owner != pack.owner && initial.as_ref() != Some(&old.pack_id)))
        {
            return Err("The imported pack changed. Choose the file again.".into());
        }
        if let Some(previous) = previous {
            pack.preserve_hidden(previous);
        }
        let label = if previous.is_some() { format!("update {}", pack.name) } else { format!("import {}", pack.name) };
        if !self.commit_packs(project, &label, vec![(pack.pack_id.clone(), Some(pack))]) {
            return Err(self.problem.take().unwrap_or_else(|| "Could not update the imported pack.".into()));
        }
        Ok(retained)
    }

    /// A sync may only replace an unchanged snapshot belonging to the same source.
    /// Validate every target before handing the atomic group to project storage.
    pub(crate) fn sync_sources(&mut self, project: &mut Project, label: String, changes: Vec<PackChange>) -> bool {
        if changes.iter().any(|change| {
            let saved = project.pack(&change.pack_id);
            saved != change.before.as_ref()
                || !change.after.as_ref().is_some_and(|next| {
                    next.is_source()
                        && saved.is_none_or(|old| {
                            old.is_source() && old.origin == next.origin && old.owner.is_some() && old.owner == next.owner
                        })
                })
        }) {
            self.problem = Some("The source pack changed. Refresh it again.".into());
            return false;
        }
        // Normal scans reconcile before preview. A raw source snapshot must
        // also respect local choices when submitted directly.
        let writes = changes
            .into_iter()
            .map(|mut change| {
                if let (Some(old), Some(next)) = (&change.before, &mut change.after)
                    && !old.dismissed.is_empty()
                    && next.dismissed.is_empty()
                {
                    next.preserve_hidden(old);
                }
                (change.pack_id, change.after)
            })
            .collect();
        self.commit_packs(project, &label, writes)
    }

    fn commit_packs(&mut self, project: &mut Project, label: &str, changes: Vec<(String, Option<Pack>)>) -> bool {
        let order_before = pack_order(project);
        let before: Vec<_> = changes.iter().map(|(id, _)| (id.clone(), project.pack(id).cloned())).collect();
        let off: std::collections::HashSet<_> = project.pack_list().filter(|(_, on)| !on).map(|(p, _)| p.pack_id.clone()).collect();
        if let Err(e) = project.apply_pack_changes(changes, None, &Default::default()) {
            self.problem = Some(format!("Not saved: {e}"));
            return false;
        }
        let mut done = Vec::new();
        for (id, before) in before {
            let after = project.pack(&id).cloned();
            if after.is_none() {
                if off.contains(&id) {
                    self.deleted_off.borrow_mut().insert(id.clone());
                } else {
                    self.deleted_off.borrow_mut().remove(&id);
                }
            }
            done.push(PackChange { pack_id: id, before, after });
        }
        let order_after = pack_order(project);
        let order = (order_before != order_after).then_some((order_before, order_after));
        if !done.is_empty() || order.is_some() {
            self.undo_steps.push((label.to_string(), done, order));
        }
        self.generation += 1;
        self.problem = None;
        self.forget_missing(project);
        true
    }

    /// Close windows and drop the pick for maps that no longer exist.
    fn forget_missing(&mut self, project: &Project) {
        let exists = |p: &str, m: &str| project.pack(p).and_then(|x| x.map(m)).is_some();
        self.windows.retain(|w| exists(&w.pack_id, &w.map_id));
        if self.picked.as_ref().is_some_and(|(p, m)| !exists(p, m)) {
            self.picked = None;
        }
        if self.focus.is_some_and(|f| !self.windows.iter().any(|w| w.serial == f)) {
            self.focus = None;
        }
    }

    /// Note a saved definition change for the undo history.
    pub(super) fn record(&mut self, label: String, before: Option<Pack>, after: &Pack) {
        let change = PackChange { pack_id: after.pack_id.clone(), before, after: Some(after.clone()) };
        self.undo_steps.push((label, vec![change], None));
    }

    /// Save the definitions undo or redo put back (`None`: remove the pack), then
    /// close what no longer exists. Return true only if every write succeeded.
    pub fn put_back(&mut self, project: &mut Project, writes: Vec<(String, Option<Pack>)>, order: Option<Vec<String>>) -> bool {
        if let Err(e) = project.apply_pack_changes(writes, order.as_deref(), &self.deleted_off.borrow()) {
            self.problem = Some(format!("map definitions not put back: {e}"));
            return false;
        }
        self.problem = None;
        self.generation += 1;
        self.forget_missing(project);
        true
    }

    pub(super) fn report(&mut self, result: Result<(), le_core::project::Error>) {
        match result {
            Ok(()) => {
                self.generation += 1;
                self.problem = None;
            }
            Err(e) => self.problem = Some(format!("Not saved: {e}")),
        }
    }
}
