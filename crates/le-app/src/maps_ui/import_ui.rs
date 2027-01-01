use super::*;
use le_ui::dialog;

use crate::services::hosted_import::{Output, Reply, Source};

/// Show the selected basename and the converter recorded by the editor.
/// A pack without a file name shows its title and source format.
pub(super) fn imported_label(pack: &Pack) -> String {
    let Some(source) = pack.source.as_ref() else { return pack.name.clone() };
    let file = source.file_name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let mut title = if file.is_empty() { pack.name.clone() } else { file.to_owned() };
    if (file.is_empty() || std::path::Path::new(file).extension().is_none()) && !source.format.trim().is_empty() {
        title.push_str(&format!(" · {}", source.format));
    }
    if let Some(provider) = source.converter.as_ref().filter(|p| !p.name.trim().is_empty()) {
        title.push_str(&format!(" · {}", provider.name));
    }
    title
}

/// A returned pack ID or title is never permission to replace a project pack.
/// Only a previous import of this source on this memory may be replaced.
fn imported_source<'a>(project: &'a Project, owner: &str) -> Result<Option<&'a Pack>, String> {
    let mut matches = project.pack_list().map(|(p, _)| p).filter(|p| p.owner.as_deref() == Some(owner));
    let target = matches.next();
    if matches.next().is_some() || target.is_some_and(|p| !p.is_source() || p.origin != Origin::Imported) {
        return Err("This file cannot be matched to a unique imported pack.".into());
    }
    Ok(target)
}

impl MapsUi {
    /// Recheck grants while choosing or reviewing a converter. Keep the
    /// registry out of ordinary editing frames when no import UI is active.
    pub(crate) fn refresh_map_converters(&mut self, registry: &le_services::ServiceRegistry) {
        self.map_registry =
            if self.definition_job.busy() || self.importing.is_some() || self.patches_open { registry.clone() } else { Default::default() };
    }

    pub(crate) fn import_file(&mut self, path: &std::path::Path, project: Option<&Project>, online: bool) {
        let Some(p) = project else {
            self.problem = Some("Open a writable project before importing maps.".into());
            return;
        };
        if self.importing.is_some() || self.merging.is_some() {
            self.problem = Some("Finish the current review first.".into());
            return;
        }
        match self.definition_job.choose(p, path, online, &self.map_registry) {
            Ok(Some(reply)) => self.review_result(p, reply),
            Ok(None) => self.problem = None,
            Err(e) => self.problem = Some(e),
        }
    }

    /// Review a definition that is already in memory, as [`MapsUi::import_file`]
    /// reviews a file. Returns whether the review began; when not, `problem` says why.
    pub(crate) fn import_held(&mut self, project: &Project, file_name: &str, key: &str, bytes: Vec<u8>) -> bool {
        if self.importing.is_some() || self.merging.is_some() {
            self.problem = Some("Finish the current review first.".into());
            return false;
        }
        let chosen = Source::held(project, file_name, key, bytes)
            .and_then(|source| self.definition_job.choose_source(source, project, false, &self.map_registry));
        match chosen {
            Ok(Some(reply)) => self.review_result(project, reply),
            Ok(None) => self.problem = None,
            Err(e) => self.problem = Some(e),
        }
        self.problem.is_none()
    }

    /// The review that is open: how many maps it holds and whether it may be accepted as it is.
    #[cfg(test)]
    pub(crate) fn reviewing(&self) -> Option<(usize, bool)> {
        self.importing.as_ref().map(|imp| (imp.got.pack.maps.len(), imp.reviewed))
    }

    pub(super) fn poll_conversion(&mut self, ctx: &egui::Context, p: &Project) {
        match self.definition_job.show(ctx, p, self.hosted.clone(), &self.map_registry) {
            Ok(Some(reply)) => self.review_result(p, reply),
            Ok(None) => {}
            Err(e) => self.problem = Some(e),
        }
    }

    /// Verify the captured file or converter output once before a whole-pack preview.
    pub(super) fn review_result(&mut self, project: &Project, reply: Reply) {
        let Reply { source, output } = reply;
        let file = source.file();
        let review = || -> Result<Importing, String> {
            if !source.matches(project) || !source.available(self.hosted.is_some(), &self.map_registry) {
                return Err("Target or converter changed.".into());
            }
            let (mut got, definition, format, name) = match output {
                Output::Legacy(label, mut got) => {
                    source.stamp(&mut got.pack, true);
                    (got, None, Some(label), source.stem())
                }
                Output::Local | Output::Native(_) | Output::Project { .. } => {
                    let (r, format) = source.definition(project, &output)?;
                    let got = r.imported;
                    let name = got.pack.name.clone();
                    let accepted = matches!(r.placement.fit, le_core::ltdef::Fit::Same);
                    let d = DefinitionRead { placement: r.placement, notes: r.notes, accepted, checks: r.target.checks.len() };
                    (got, Some(d), Some(format), name)
                }
            };
            if got.pack.origin != Origin::Imported {
                return Err("The converted list has an invalid pack origin.".into());
            }
            if source.account() && source.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("btp")) && got.pack.patches.len() == 1 {
                got.pack.patches[0].name = source.stem();
            }
            let owner = source.owner();
            let existing = imported_source(project, &owner)?;
            let (initial, _) = source.project_source(project, &got.pack)?;
            if existing.is_some() && initial.is_some() {
                return Err("This file matches more than one imported pack.".into());
            }
            let update = initial.or_else(|| existing.map(|p| p.pack_id.clone()));
            got.pack.owner = Some(owner);
            let ids: std::collections::HashSet<&str> = project
                .pack_list()
                .filter(|(p, _)| Some(&p.pack_id) != update.as_ref())
                .flat_map(|(p, _)| p.maps.iter().chain(p.dismissed.iter().map(|d| &d.map)).map(|m| m.map_id.as_str()))
                .collect();
            le_core::ltdef::renew_ids(&mut got.pack, |id| update.is_none() && project.pack(id).is_some(), |id| ids.contains(id));
            if let Some(id) = &update {
                got.pack.pack_id = id.clone();
            }
            let name = if name.trim().is_empty() { file.clone() } else { name };
            got.pack.name = name.clone();
            let reviewed = got.skipped.is_empty()
                && got.losses.is_empty()
                && got.differing.is_empty()
                && definition.as_ref().is_some_and(|d| d.accepted && d.notes.is_empty());
            Ok(Importing { file: file.clone(), source, reviewed, name, format, got, update, definition })
        };
        match review() {
            Ok(imp) => {
                self.importing = Some(imp);
                self.problem = None;
            }
            Err(e) => self.problem = Some(format!("{file}: {e}")),
        }
    }

    pub(super) fn keep_list_file(&mut self, project: &mut Project, source: &Source, pack_id: &str) {
        if let Err(e) = project.keep_map_list_bytes(&source.path, pack_id, &source.bytes) {
            self.problem = Some(format!("Maps imported, but the source file could not be retained locally. {e}"));
        }
    }

    pub(super) fn import_window(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some(imp) = &mut self.importing else { return };
        if !imp.source.available(self.hosted.is_some(), &self.map_registry) || !imp.source.current(project) {
            self.importing = None;
            self.problem = Some("The project or converter changed. Import cancelled.".into());
            return;
        }
        let mut answer = None;
        dialog::window(ctx, "Import map list").collapsible(false).resizable(false).default_width(510.).show(ctx, |ui| {
            let height = (ctx.content_rect().height() - 148.).max(100.);
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                let got = &imp.got;
                dialog::heading(ui, &imp.file);
                if let Some(format) = &imp.format {
                    for line in format.lines() { ui.weak(line); }
                }
                let maps = got.pack.maps.len();
                ui.strong(format!("{maps} map{} read.", if maps == 1 { "" } else { "s" }));
                if let Some(text) = section_counts(&got.pack) {
                    ui.label(text);
                }
                if !got.skipped.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, format!("{} left out:", got.skipped.len()));
                    for (n, why) in got.skipped.iter().take(8) {
                        ui.label(format!("    {n}: {why}"));
                    }
                    if got.skipped.len() > 8 {
                        ui.collapsing(format!("Show {} more skipped maps", got.skipped.len() - 8), |ui| {
                            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                for (name, reason) in &got.skipped[8..] { ui.label(format!("{name}: {reason}")); }
                            });
                        });
                    }
                }
                for (what, n) in &got.losses {
                    ui.weak(format!("Not carried over: {what} ({n} maps)"));
                }
                if let Some(d) = &mut imp.definition {
                    for note in &d.notes {
                        ui.label(note);
                    }
                    let p = &got.pack;
                    let about: Vec<String> = [("by", &p.author), ("revision", &p.revision), ("licence", &p.licence)]
                        .into_iter()
                        .filter(|(_, v)| !v.is_empty())
                        .map(|(k, v)| format!("{k} {v}"))
                        .collect();
                    if !about.is_empty() {
                        ui.weak(about.join(" · "));
                    }
                    if !p.description.is_empty() {
                        ui.weak(&p.description);
                    }
                    let on = if d.placement.element_name.is_empty() { d.placement.element_id.clone() } else { d.placement.element_name.clone() };
                    match &d.placement.fit {
                        le_core::ltdef::Fit::Same => {
                            ui.label(format!("Same file: this definition was made on {on} as it is in this project."));
                        }
                        le_core::ltdef::Fit::Fits if d.checks == 0 => {
                            // Nothing was compared: say so, instead of claiming checked bytes.
                            crate::kit::notice(ui, crate::chrome::icon::WARNING, ui.visuals().warn_fg_color,
                                &format!("Fits {on} by length only. The definition names no bytes to check. Maps may be in the wrong place if the software differs."));
                        }
                        le_core::ltdef::Fit::Fits => {
                            ui.label(format!("Fits {on}: the same length, and the bytes the definition checks are there."));
                        }
                        le_core::ltdef::Fit::Different(_) => return,
                    }
                }
                for patch in &got.pack.patches {
                    ui.label(format!("{} · {} ranges · {}",patch.name,patch.entries.len(),patch.description));
                }
                if !got.skipped.is_empty() || !got.losses.is_empty() || !got.differing.is_empty() ||
                    imp.definition.as_ref().is_none_or(|d|!d.accepted || !d.notes.is_empty()) {
                    ui.checkbox(&mut imp.reviewed,"I reviewed the placement and conversion report");
                }
                if !got.differing.is_empty() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("{} maps hold other values in this file than the list says: the list may belong to another file.", got.differing.len()),
                    );
                }
                ui.separator();
                ui.strong(format!("Imported maps  ›  {}", imported_label(&imp.got.pack)));
                ui.weak(format!("Read-only pack · {}", imp.name));
                if let Some(previous) = imp.update.as_deref().and_then(|id| project.pack(id)) {
                    ui.label(format!("This replaces all definitions in “{}”.", previous.name));
                    if !previous.dismissed.is_empty() {
                        ui.weak("Hidden maps will stay hidden.");
                    }
                }
            });
            dialog::actions(ui, |ui| {
                let go = if imp.update.is_some() { "Update pack" } else { "Import" };
                let allowed = imp.reviewed;
                let something = !imp.got.pack.maps.is_empty() || !imp.got.pack.symbols.is_empty() || !imp.got.pack.fault_tables.is_empty() || !imp.got.pack.patches.is_empty() || !imp.got.pack.value_tables.is_empty();
                let cancel = dialog::secondary(ui, "Cancel", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
                if dialog::primary(ui, go, something && allowed).clicked() {
                    answer = Some(true);
                }
                if cancel {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => {
                let imp = self.importing.take().unwrap();
                if !imp.source.matches(project) {
                    self.problem = Some("The selected original changed.".into());
                    return;
                }
                let pack = imp.got.pack;
                let id = pack.pack_id.clone();
                match self.sync_import(project, &imp.source, pack, imp.update.as_deref()) {
                    Ok(false) => self.keep_list_file(project, &imp.source, &id),
                    Ok(true) => {}
                    Err(e) => self.problem = Some(e),
                }
            }
            Some(false) => self.importing = None,
            None => {}
        }
    }
}

/// The project's element (single-element projects for now).
/// Ask where, then save a pack as a definition file (`.ltdef`) or as CSV.
pub(super) fn export_pack(pack: &Pack, project: &Project, image: &le_core::Image, csv: bool) -> Result<(), String> {
    if csv {
        let text = le_core::pack_io::export_csv(pack, None, Some(image))?;
        let safe = le_core::ltdef::file_stem(&pack.name);
        let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("{safe}.csv")).save_file() else {
            return Ok(());
        };
        return le_core::project::fsio::atomic_write(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()));
    }
    // Refuse before asking where when it cannot be written (maps on several files).
    let text = definition_text(pack, project)?;
    let Some(path) = rfd::FileDialog::new()
        .add_filter("LlandowEditor definition", &[le_core::ltdef::EXTENSION])
        .set_file_name(le_core::ltdef::file_name(&pack.name))
        .save_file()
    else {
        return Ok(());
    };
    le_core::project::fsio::atomic_write(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The pack as a definition file for the project's file it is on: its target
/// is filled from what the project knows of that file.
pub(super) fn definition_text(pack: &Pack, project: &Project) -> Result<String, String> {
    le_core::ltdef::export(project.manifest(), project.identity().as_ref(), pack, None)
}

/// Write a pack's definition file to `path` (no dialog).
#[cfg(test)]
pub(super) fn write_definition(pack: &Pack, project: &Project, path: &std::path::Path) -> Result<(), String> {
    let text = definition_text(pack, project)?;
    le_core::project::fsio::atomic_write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}
