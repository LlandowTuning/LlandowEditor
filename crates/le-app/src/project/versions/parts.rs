//! A version built from a base and a list of parts: choosing them, reviewing
//! each part as it is added, and building the version again when a part has
//! changed. The rules are in `le_core`; this is the dialog, the card in the
//! details and the marks in the list.
use super::*;
use le_core::project::versions::{MAX_PARTS, MergeReview, PartsBuild, PartsStatus};

/// How each version built from parts stands against its parts, compared again
/// only when the version index changes.
#[derive(Default)]
pub(super) struct States {
    index: String,
    states: BTreeMap<String, PartsStatus>,
}

impl States {
    pub(super) fn update(&mut self, project: &Project) {
        let live = project.versions_fingerprint().unwrap_or_default();
        if self.index == live && !live.is_empty() {
            return;
        }
        self.index = live.to_owned();
        let built = project.versions().versions.iter().filter(|v| v.is_built_from_parts());
        self.states = built.filter_map(|v| Some((v.version_id.clone(), project.parts_status(&v.version_id)?))).collect();
    }

    pub(super) fn get(&self, id: &str) -> Option<&PartsStatus> {
        self.states.get(id)
    }
}

fn name_of(project: &Project, id: &str) -> String {
    project.version(id).map_or_else(|| "a deleted version".to_owned(), |v| v.name.clone())
}

/// The versions built from `id`, by name: without it they cannot be rebuilt.
pub(super) fn built_from(project: &Project, id: &str) -> Vec<String> {
    let uses = |v: &&Version| matches!(v.parts_recipe(), Some(Ok(list)) if std::iter::once(&list.base).chain(&list.parts).any(|source| source.version_id == id));
    project.versions().versions.iter().filter(uses).map(|v| format!("“{}”", v.name)).collect()
}

/// What to tell the user about a version that is not up to date with its parts.
fn out_of_date(status: &PartsStatus) -> Vec<String> {
    let names = |list: &[String]| list.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join(", ");
    let mut lines = Vec::new();
    if let Some(why) = &status.unreadable {
        lines.push(format!("This LlandowEditor cannot read the list of parts ({why}). A newer one may have written it."));
    }
    if !status.missing.is_empty() {
        lines.push(format!("Cannot be rebuilt: {} was deleted. The image is unchanged.", names(&status.missing)));
    }
    if !status.changed.is_empty() {
        lines.push(format!("Out of date: {} changed since the last rebuild.", names(&status.changed)));
    }
    if status.edited {
        lines.push(
            "The image was changed outside a rebuild, by a program that does not know the list of parts. A rebuild replaces it.".into(),
        );
    }
    lines
}

pub(super) struct FromParts {
    /// The version to build again. `None` makes a new one.
    target: Option<String>,
    base: String,
    /// In the order they are put together.
    parts: Vec<String>,
    /// The versions made from the base, in list order.
    candidates: Vec<String>,
    name: String,
    /// The name is still the proposed one, so it follows the chosen parts.
    proposed: bool,
    index: String,
    build: Option<PartsBuild>,
    pub(super) view: merge::Review,
}

impl FromParts {
    /// Propose the selected version as the first part of a new version.
    pub(super) fn new(project: &Project, selected: &str) -> Self {
        let parent = project.version(selected).and_then(|v| v.parent_id.clone());
        let mut form = Self {
            target: None,
            parts: parent.iter().map(|_| selected.to_owned()).collect(),
            base: parent.unwrap_or_else(|| selected.to_owned()),
            candidates: Vec::new(),
            name: String::new(),
            proposed: true,
            index: project.versions_fingerprint().unwrap_or_default().to_owned(),
            build: None,
            view: merge::Review::default(),
        };
        form.choose_base(project);
        form
    }

    /// Preview building `id` again. `Err` says why it cannot be rebuilt.
    pub(super) fn rebuild(project: &Project, id: &str) -> Result<Self, String> {
        let mut form = Self {
            target: Some(id.to_owned()),
            base: String::new(),
            parts: Vec::new(),
            candidates: Vec::new(),
            name: String::new(),
            proposed: false,
            index: project.versions_fingerprint().unwrap_or_default().to_owned(),
            build: None,
            view: merge::Review::default(),
        };
        form.preview(project);
        match form.view.problem.take() {
            Some(why) => Err(why),
            None => Ok(form),
        }
    }

    fn choose_base(&mut self, project: &Project) {
        let made_from = |id: &String| project.descends_from(id, &self.base);
        self.candidates = project.versions().versions.iter().map(|v| v.version_id.clone()).filter(made_from).collect();
        self.parts.retain(|id| self.candidates.contains(id));
        self.changed(project);
    }

    fn changed(&mut self, project: &Project) {
        self.build = None;
        self.view = merge::Review::default();
        if self.proposed {
            let names: Vec<&str> = self.parts.iter().filter_map(|id| project.version(id)).map(|v| v.name.as_str()).collect();
            self.name = names.join(" + ");
        }
    }

    /// Add parts until one needs an answer.
    fn preview(&mut self, project: &Project) {
        let started = match &self.target {
            Some(id) => project.preview_rebuild(id),
            None => project.preview_parts(&self.base, &self.parts),
        };
        self.build = None;
        self.view = merge::Review::default();
        match started.and_then(|mut build| build.advance(project).map(|_| build)) {
            Ok(build) => {
                self.view = merge::Review::begin(build.current().expect("a build has two parts or more"));
                self.build = Some(build);
            }
            Err(e) => self.view.problem = Some(e.to_string()),
        }
    }

    /// True when the dialog is finished, with what the window must do then.
    pub(super) fn show(&mut self, ctx: &egui::Context, project: &mut Project, owner: &mut VersionsUi) -> (bool, Option<Effect>) {
        let live_index = project.versions_fingerprint().unwrap_or_default();
        if self.index != live_index || self.build.as_ref().is_some_and(|b| !b.is_current(project)) {
            self.index = live_index.to_owned();
            if self.target.is_none() {
                self.choose_base(project);
            }
            self.build = None;
            self.view = merge::Review::default();
            self.view.problem = Some("The saved versions changed or a definition was edited. Preview again.".into());
        }
        let title = match &self.target {
            Some(id) => format!("Rebuild “{}”", name_of(project, id)),
            None => "New version from parts".to_owned(),
        };
        let mut close = false;
        let mut effect = None;
        let modal = dialog::modal(ctx, egui::Id::unique(("version-from-parts", ctx.viewport_id()))).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 60.).clamp(260., 680.));
            dialog::heading(ui, &title);
            egui::ScrollArea::vertical().max_height((size.y - 165.).max(100.)).auto_shrink([false, true]).show(ui, |ui| {
                if self.target.is_none() {
                    self.options(ui, project);
                } else {
                    ui.label("Build the image again from the base and the parts as they are now. The version keeps its name, notes and linked files.");
                }
                if let Some(build) = &mut self.build {
                    ui.separator();
                    let parts = build.parts();
                    let adding = build.adding().unwrap_or(1);
                    let part = name_of(project, &parts[adding]);
                    ui.strong(format!("Part {} of {} · {part}", adding + 1, parts.len()));
                    let before =
                        if adding == 1 { format!("“{}”", name_of(project, &parts[0])) } else { "the parts before it, put together".into() };
                    ui.weak(format!("Changes from “{}”. A is {before}. B is “{part}”.", name_of(project, build.base())));
                    if build.reused() > 0 {
                        let choices = if build.reused() == 1 { "choice" } else { "choices" };
                        ui.weak(format!("{} earlier {choices} used again.", build.reused()));
                    }
                    let plan = build.current_mut().expect("a preview has a step");
                    if self.target.is_some() && plan.unresolved() > 0 {
                        let why = "The parts now differ where no choice fits. Choose for each of these ranges. Nothing is guessed.";
                        crate::kit::notice(ui, icon::WARNING, pal().warning(), why);
                    }
                    self.view.ranges(ui, project, plan);
                    if build.is_complete() {
                        self.view.checks(ui, project, build.current().expect("a preview has a step"));
                    }
                }
                if let Some(why) = &self.view.problem {
                    crate::kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why);
                }
                if !project.is_writable() {
                    ui.weak("The project is read-only.");
                }
            });
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Cancel", true).clicked() {
                    close = true;
                }
                let Some(build) = &mut self.build else {
                    if dialog::primary(ui, "Preview changes", self.target.is_some() || self.parts.len() >= 2).clicked() {
                        self.preview(project);
                        // The centered dialog grows to show the review.
                        ctx.request_repaint();
                    }
                    return;
                };
                if !build.is_complete() {
                    let settled = build.current().is_some_and(|plan| plan.unresolved() == 0);
                    if dialog::primary(ui, "Add the next part", settled).clicked() {
                        match build.advance(project) {
                            Ok(_) => self.view = merge::Review::begin(build.current().expect("a preview has a step")),
                            Err(e) => {
                                self.build = None;
                                self.view = merge::Review::default();
                                self.view.problem = Some(e.to_string());
                            }
                        }
                    }
                    return;
                }
                let review = self.view.preflight.as_ref().and_then(|report| report.as_ref().ok());
                let ready = project.is_writable() && review.is_some();
                let saved = match (&self.target, review) {
                    (None, report) => {
                        let label = if report.is_some_and(MergeReview::needs_draft) { "Save as draft" } else { "Create version" };
                        let clicked = dialog::primary(ui, label, ready && !self.name.trim().is_empty()).clicked();
                        report.filter(|_| clicked).map(|report| project.save_parts_version(build, &self.name, report).map_err(|e| e.to_string()))
                    }
                    (Some(id), report) => {
                        let clicked = dialog::primary(ui, "Rebuild", ready).clicked();
                        report.filter(|_| clicked).and_then(|report| {
                            let here = project.versions().working_base_version_id == *id;
                            if here && !owner.allow_reload() {
                                close = true;
                                return None;
                            }
                            if !here && owner.editor(project, id).is_some() {
                                return Some(Err("This version is open in another window. Close that window, then rebuild.".into()));
                            }
                            let rebuilt = project.rebuild_from_parts(build, report).map(|()| id.clone()).map_err(|e| e.to_string());
                            if here && rebuilt.is_ok() {
                                effect = Some(Effect::Reload);
                            }
                            Some(rebuilt)
                        })
                    }
                };
                match saved {
                    Some(Ok(id)) => {
                        owner.refresh();
                        owner.select(&id);
                        owner.open = true;
                        owner.problem = None;
                        close = true;
                    }
                    Some(Err(why)) => {
                        self.view.preflight = None;
                        self.view.problem = Some(why);
                    }
                    None => {}
                }
            });
        });
        (close || modal.should_close(), effect)
    }

    fn options(&mut self, ui: &mut egui::Ui, project: &Project) {
        ui.label(
            "Choose a base and the versions made from it to put together. The new version keeps this list: when a part changes, rebuild it from its details.",
        );
        let versions = &project.versions().versions;
        let label = |v: &Version| format!("{}  ·  {}  ·  {}", v.name, short_time(&v.created_at), short_hash(&v.version_id));
        let width = (ui.available_width() - 100.).clamp(125., 560.);
        let mut rebase = false;
        egui::Grid::new("parts-options").num_columns(2).show(ui, |ui| {
            let input = ui.label("Base");
            let mut selected = versions.iter().position(|v| v.version_id == self.base).unwrap_or(versions.len());
            let choice = egui::ComboBox::from_id_salt("parts-base")
                .width(width)
                .show_index(ui, &mut selected, versions.len(), |i| {
                    versions.get(i).map(label).unwrap_or_else(|| "Choose a version".to_owned())
                })
                .labelled_by(input.id);
            if choice.changed()
                && let Some(v) = versions.get(selected)
            {
                self.base = v.version_id.clone();
                rebase = true;
            }
            ui.end_row();
            ui.label("New version");
            if ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(width).hint_text("Version name")).changed() {
                self.proposed = false;
            }
            ui.end_row();
        });
        if rebase {
            self.choose_base(project);
        }
        ui.strong("Parts");
        if self.candidates.is_empty() {
            ui.weak("No version was made from this base. Choose a base above the versions to put together.");
        }
        let mut changed = false;
        egui::ScrollArea::vertical().id_salt("parts-list").max_height(150.).auto_shrink([false, true]).show(ui, |ui| {
            for id in &self.candidates {
                let Some(v) = project.version(id) else { continue };
                let at = self.parts.iter().position(|part| part == id);
                let mut on = at.is_some();
                let text = at.map_or_else(|| v.name.clone(), |i| format!("{}. {}", i + 1, v.name));
                if !ui.add_enabled(on || self.parts.len() < MAX_PARTS, egui::Checkbox::new(&mut on, text)).changed() {
                    continue;
                }
                match at {
                    Some(i) => drop(self.parts.remove(i)),
                    None => self.parts.push(id.clone()),
                }
                changed = true;
            }
        });
        if changed {
            self.changed(project);
        }
        ui.weak("Parts are put together in the order you tick them. Where two parts change the same bytes, you choose which to keep.");
        ui.weak("The new version will be a child of the base. It cannot be edited by hand until you detach it.");
    }
}

impl VersionsUi {
    /// What a version is built from, how it stands against its parts, and
    /// the two things to do about it.
    pub(super) fn parts_card(&mut self, ui: &mut egui::Ui, project: &Project, v: &Version, status: &PartsStatus) {
        let p = pal();
        let id = v.version_id.as_str();
        let writable = project.is_writable();
        crate::kit::detail_section(ui, Some(icon::VERSIONS), "Built from parts", |ui| {
            if let Some(Ok(recipe)) = v.parts_recipe() {
                let shown = |source: &le_core::project::versions::PartSource| match project.version(&source.version_id) {
                    Some(now) if status.changed.contains(&now.name) => format!("{} · changed", now.name),
                    Some(now) => now.name.clone(),
                    None => format!("{} · deleted", source.name),
                };
                ui.label(egui::RichText::new("Base").small().color(p.muted));
                ui.add(egui::Label::new(shown(&recipe.base)).wrap());
                ui.label(egui::RichText::new("Parts, in order").small().color(p.muted));
                for (i, part) in recipe.parts.iter().enumerate() {
                    ui.add(egui::Label::new(format!("{}. {}", i + 1, shown(part))).wrap());
                }
                if !recipe.built_at.is_empty() {
                    ui.label(egui::RichText::new("Last rebuilt").small().color(p.muted));
                    ui.label(short_time(&recipe.built_at)).on_hover_text(full_time(&recipe.built_at));
                }
            }
            if status.up_to_date() {
                ui.label("Up to date with its parts.");
            }
            for line in out_of_date(status) {
                crate::kit::notice(ui, icon::WARNING, p.warning(), &line);
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Rebuilt from its parts on request, so it cannot be edited by hand. Detach it to edit it.")
                        .color(p.muted),
                )
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                let can_rebuild = writable && status.unreadable.is_none() && status.missing.is_empty();
                let tip = "Build the image again from the base and the parts as they are now. Earlier choices are used again where they still fit.";
                if command(ui, icon::REFRESH, "Rebuild…", !status.up_to_date(), can_rebuild).on_hover_text(tip).clicked() {
                    match FromParts::rebuild(project, id) {
                        Ok(form) => self.building = Some(form),
                        Err(why) => self.problem = Some(why),
                    }
                }
                let tip = "Make this an ordinary version that can be edited. It keeps its image and can no longer be rebuilt.";
                if command(ui, icon::REMOVE, "Detach…", false, writable).on_hover_text(tip).clicked() {
                    self.confirm_detach = Some(id.to_owned());
                }
            });
        });
    }

    /// The question before a version stops belonging to its parts.
    pub(super) fn detach_form(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some(id) = self.confirm_detach.clone() else { return };
        let name = project.version(&id).map(|v| v.name.clone()).unwrap_or_default();
        let answer = Self::confirm(
            ctx,
            "Detach from parts",
            &format!("Make “{name}” an ordinary version?"),
            "It keeps its image and can be edited. The list of its parts is removed, so it can no longer be rebuilt from them.",
            "Detach",
        );
        if answer == Some(true)
            && let Err(e) = project.detach_from_parts(&id)
        {
            self.problem = Some(e.to_string());
        }
        if answer.is_some() {
            self.confirm_detach = None;
        }
    }
}
