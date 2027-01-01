//! Checksum profiles in the Checksums window. "Save as profile…" keeps the
//! blocks of this memory under a name in a per-user file, "Apply profile…"
//! shows what a saved profile would set up in this file and adds the blocks
//! that fit, and the list renames, deletes, exports and imports profiles.
//!
//! What a profile holds, which blocks fit and the verdict are decided in
//! `le_core::checksum::profiles`. Applying adds blocks only, in the state a
//! block made by hand starts in: no byte of the file is written. The last
//! apply can be taken out again in one step, as settings are not in the byte
//! history.

use super::*;
use crate::app::document::DocumentStamp;
use checksum::profiles::{BlockSetup, Fit, Item, Likeness, MadeFor, Plan, PlanRow, Profile, Profiles, Target, Verdict};
use le_core::index::keys;
use std::path::Path;

#[derive(Default)]
pub(super) struct ProfileTools {
    /// The per-user file when it is not the one in the settings folder (tests).
    file: Option<PathBuf>,
    /// What was chosen in the Checksums window, done once that window is drawn.
    ask: Option<Ask>,
    screen: Option<Screen>,
    /// The blocks the last apply put in, so that it can be taken back.
    added: Vec<Block>,
}

#[derive(Clone, Copy)]
enum Ask {
    Save,
    Apply,
    List,
    Undo,
}

enum Screen {
    Save(SaveForm),
    Apply(Box<ApplyForm>),
    List(ProfileList),
}

fn blocks_word(n: usize) -> String {
    if n == 1 { "1 block".into() } else { format!("{n} blocks") }
}

/// What a profile saved from this file is for: the project's ECU fields and the file's size.
fn made_for(grid: &HexGrid, project: Option<&Project>) -> MadeFor {
    let field = |key: &str| project.and_then(|p| p.manifest().properties.get(key)).map(|v| v.trim().to_string()).unwrap_or_default();
    MadeFor { ecu_maker: field(keys::ECU_MAKER), ecu_model: field(keys::ECU_MODEL), file_size: grid.image.len() as u64 }
}

impl ProfileTools {
    /// The Checksums window was closed: these screens belong to it.
    pub(super) fn close(&mut self) {
        self.screen = None;
        self.ask = None;
    }

    /// The per-user file. Tests name their own: they never touch the user's
    /// settings folder.
    fn store(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.file {
            return Ok(path.clone());
        }
        if cfg!(test) {
            return Err("Tests keep their checksum profiles in a folder of their own.".into());
        }
        let dir = crate::app::settings::config_dir().ok_or("Cannot find the editor settings folder.")?;
        Ok(dir.join("checksum-profiles.json"))
    }

    /// How many blocks Undo would take out. None once any of them was edited or removed.
    fn can_undo(&self, file: &ChecksumsFile) -> Option<usize> {
        (!self.added.is_empty() && self.added.iter().all(|b| file.blocks.contains(b))).then_some(self.added.len())
    }

    /// The Profiles menu in the Checksums window's row of commands.
    pub(super) fn buttons(&mut self, ui: &mut egui::Ui, file: &ChecksumsFile, writable: bool, any_blocks: bool) {
        // As tall as the buttons beside it.
        let height = (ui.text_style_height(&egui::TextStyle::Button) + 10.).max(30.);
        let button = egui::Button::new(egui::RichText::new("Profiles").color(pal().ink)).min_size(egui::vec2(82., height));
        let (menu, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
            if ui
                .add_enabled(any_blocks, egui::Button::new("Save as profile…"))
                .on_hover_text("Keep these blocks under a name, to set up the next file of this ECU")
                .on_disabled_hover_text("There are no blocks to save.")
                .clicked()
            {
                self.ask = Some(Ask::Save);
            }
            if ui
                .add_enabled(writable, egui::Button::new("Apply profile…"))
                .on_hover_text("See which blocks of a saved profile fit this file, then add them")
                .on_disabled_hover_text("Read-only project")
                .clicked()
            {
                self.ask = Some(Ask::Apply);
            }
            if ui.button("Profile list…").on_hover_text("Rename, delete, export and import profiles").clicked() {
                self.ask = Some(Ask::List);
            }
        });
        menu.on_hover_text("Save the blocks of one ECU under a name and set them up in the next file");
        if let Some(n) = self.can_undo(file)
            && dialog::secondary(ui, "Undo applying the profile", writable)
                .on_hover_text(format!("Take out the {} the profile just added, all at once", blocks_word(n)))
                .clicked()
        {
            self.ask = Some(Ask::Undo);
        }
    }
}

// ---- save -------------------------------------------------------------------------------

struct SaveForm {
    name: String,
    /// Keep a multipoint table as its place, to be read from each file.
    tables: bool,
    /// What would be saved, worked out again only when the file or the blocks change.
    draft: Option<Draft>,
    error: Option<String>,
}

struct Draft {
    document: DocumentStamp,
    blocks: Vec<Block>,
    /// With each multipoint table kept as its place.
    profile: Profile,
}

impl ChecksumWindow {
    /// Save the blocks of this memory as the profile `name`.
    fn save_profile(&self, name: &str, tables: bool, grid: &HexGrid, project: Option<&Project>) -> Result<String, String> {
        let profile = Profile::capture(name, made_for(grid, project), &self.blocks(), grid.image.data(), tables);
        let name = profile.name.clone();
        Profiles::update(&self.profiles.store()?, |all| all.add(profile))?;
        Ok(name)
    }

    fn show_save(&mut self, ctx: &egui::Context, form: &mut SaveForm, grid: &mut HexGrid, project: Option<&Project>) -> bool {
        let unchanged =
            |d: &Draft| d.document.matches(grid, project) && d.blocks.iter().eq(self.file.blocks_in(&self.element, &self.first));
        if !form.draft.as_ref().is_some_and(unchanged) {
            let blocks = self.blocks();
            let profile = Profile::capture("", made_for(grid, project), &blocks, grid.image.data(), true);
            form.draft = Some(Draft { document: DocumentStamp::capture(grid, project), blocks, profile });
        }
        let Some(draft) = &form.draft else { return false };
        let (mut open, mut save, mut cancel) = (true, false, false);
        dialog::window(ctx, "Save as profile").open(&mut open).default_width(470.).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Profile name");
                ui.add(egui::TextEdit::singleline(&mut form.name).desired_width(260.)).labelled_by(label.id);
            });
            ui.label(format!(
                "Saves the {} of this memory: each one's algorithm, the ranges it covers and where its checksum is stored. \
                 No byte of the file is saved.",
                blocks_word(draft.blocks.len())
            ));
            ui.weak(format!("Made for: {}. Profiles made for a file like the open one are listed first.", draft.profile.made_for.label()));
            if draft.profile.tables().next().is_some() {
                let at = draft.profile.tables().map(|t| format!("{:X}h", t.address)).collect::<Vec<_>>().join(", ");
                ui.checkbox(&mut form.tables, format!("Read the multipoint table at {at} from each file")).on_hover_text(
                    "Ticked: the profile keeps where the table is, and its blocks are read from the file the profile is applied to, \
                     so their ranges follow that file. Not ticked: the blocks keep the ranges they have here.",
                );
            }
            if let Some(error) = &form.error {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, error);
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let why = if draft.blocks.is_empty() { "There are no blocks to save." } else { "Enter a name first." };
                let ready = !form.name.trim().is_empty() && !draft.blocks.is_empty();
                save = dialog::primary(ui, "Save profile", ready).on_disabled_hover_text(why).clicked();
            });
        });
        if save {
            match self.save_profile(&form.name, form.tables, grid, project) {
                Ok(name) => {
                    grid.note = Some(format!("Saved the checksum profile “{name}”."));
                    return false;
                }
                Err(why) => form.error = Some(why),
            }
        }
        open && !cancel
    }
}

// ---- apply ------------------------------------------------------------------------------

struct ApplyForm {
    /// The saved profiles, those made for a file like this one first.
    profiles: Result<Vec<(Profile, Likeness)>, String>,
    selected: usize,
    /// Ticked to add the blocks of a profile of which no checksum is right here.
    anyway: bool,
    /// What the plan, or the job that works it out, is for.
    asked: Option<Asked>,
    job: Option<Background<Result<Plan, String>>>,
    checked: Option<Result<Checked, String>>,
}

struct Asked {
    profile: usize,
    document: DocumentStamp,
    existing: Vec<Block>,
}

/// A plan with what is shown of it every frame.
struct Checked {
    plan: Plan,
    verdict: Verdict,
    /// How many blocks would be added.
    fits: usize,
}

impl ApplyForm {
    fn open(store: &Result<PathBuf, String>, file: &MadeFor) -> Self {
        let read = store.as_ref().map_err(Clone::clone).and_then(|path| Profiles::read(path));
        let profiles = read.map(|all| all.ordered_for(file).into_iter().map(|(p, like)| (p.clone(), like)).collect());
        ApplyForm { profiles, selected: 0, anyway: false, asked: None, job: None, checked: None }
    }

    fn poll(&mut self) {
        let Some(job) = self.job.take() else { return };
        match job.answer("The check stopped after an internal error. Nothing was changed.") {
            None => self.job = Some(job),
            Some(answer) => {
                self.checked = Some(answer.map(|plan| Checked {
                    verdict: plan.verdict(),
                    fits: plan.rows.iter().filter(|row| row.fit == Fit::Fits).count(),
                    plan,
                }))
            }
        }
    }

    /// Whether the blocks may be added now, or why not.
    fn ready(&self, writable: bool) -> Result<usize, &'static str> {
        if !self.profiles.as_ref().is_ok_and(|profiles| !profiles.is_empty()) {
            return Err("There is no profile to apply.");
        }
        let checked = match (&self.checked, &self.job) {
            (Some(Ok(checked)), None) => checked,
            (Some(Err(_)), None) => return Err("The profile could not be checked."),
            _ => return Err("The profile is still being checked."),
        };
        if !writable {
            Err("Read-only project")
        } else if checked.fits == 0 {
            Err("No block of this profile can be added here.")
        } else if matches!(checked.verdict, Verdict::NoneCorrect { .. }) && !self.anyway {
            Err("Tick the box above first.")
        } else {
            Ok(checked.fits)
        }
    }
}

/// The verdict in words, with the icon and colour of its notice.
fn verdict_text(ui: &egui::Ui, checked: &Checked) -> (char, egui::Color32, String) {
    let place = if checked.plan.has_original { "in the Original" } else { "in this file" };
    let (error, amber) = (ui.visuals().error_fg_color, pal().warning());
    match checked.verdict {
        Verdict::Nothing => (icon::INFO, pal().ink, "Every block of this profile is already set up here. There is nothing to add.".into()),
        Verdict::AllCorrect { blocks } => {
            let all = if blocks == 1 { "The checksum is".to_string() } else { format!("All {blocks} checksums are") };
            (icon::CHECK, pal().success(), format!("{all} correct {place}. This is very likely the right profile for this file."))
        }
        Verdict::NoneCorrect { blocks } => {
            let none = if blocks == 1 { "The checksum is not".to_string() } else { format!("None of the {blocks} checksums is") };
            (icon::WARNING, error, format!("{none} correct {place}. This is very likely the wrong profile for this file."))
        }
        Verdict::Mixed { correct, wrong, unknown } => {
            let unchecked = if unknown == 0 { String::new() } else { format!(" {unknown} could not be checked.") };
            let text = format!(
                "{correct} of {} checksums are correct {place}.{unchecked} Look at the others before you rely on this profile: \
                 it may be for another version of this ECU.",
                correct + wrong + unknown
            );
            (icon::WARNING, amber, text)
        }
        Verdict::NotChecked { blocks } => {
            let none = if blocks == 1 { "The checksum".to_string() } else { format!("None of the {blocks} checksums") };
            (icon::WARNING, amber, format!("{none} could be checked here, so nothing is known about this profile and this file."))
        }
    }
}

/// One line of the preview and its colour.
fn row_text(ui: &egui::Ui, row: &PlanRow, changed: bool) -> (egui::Color32, String) {
    let mut what = row.name.clone();
    if let Some(b) = &row.block {
        let covers = b.ranges.iter().map(|s| format!("{:X}–{:X}", s.start, s.end.saturating_sub(1))).collect::<Vec<_>>().join(", ");
        what = format!("{what} · {} · {covers} · stored at {:X}", b.algorithm.label(), b.storage.offset);
    }
    if row.from_table {
        what.push_str(" · from this file's table");
    }
    let state = |status: Option<&Status>| status.map_or_else(|| "not checked".to_string(), Status::label);
    match &row.fit {
        Fit::Refused(why) => (pal().warning(), format!("{what} · not added: {why}")),
        Fit::Known => (pal().muted, format!("{what} · already set up")),
        Fit::Fits => {
            let ink = match row.judged() {
                Some(Status::Verified) => pal().success(),
                Some(Status::Invalid { .. }) => ui.visuals().error_fg_color,
                _ => pal().warning(),
            };
            let checks = if changed {
                format!("now {}, in the Original {}", state(row.now.as_ref()), state(row.untouched.as_ref()))
            } else {
                format!("checksum {}", state(row.now.as_ref()))
            };
            (ink, format!("{what} · fits · {checks}"))
        }
    }
}

/// The verdict and every block of a plan.
fn preview(ui: &mut egui::Ui, checked: &Checked, anyway: &mut bool) {
    let (mark, ink, text) = verdict_text(ui, checked);
    kit::notice(ui, mark, ink, &text);
    let plan = &checked.plan;
    if plan.changed {
        ui.weak("This file has been changed since its Original, so each block is checked in both.");
    }
    let line = ui.text_style_height(&egui::TextStyle::Monospace);
    let height = (ui.available_height() - ui.spacing().interact_size.y * 5.).max(line * 4.);
    egui::ScrollArea::both().id_salt("profile preview").max_height(height).auto_shrink([false, true]).show_rows(
        ui,
        line,
        plan.rows.len(),
        |ui, rows| {
            for row in &plan.rows[rows] {
                let (ink, line) = row_text(ui, row, plan.changed);
                ui.add(egui::Label::new(egui::RichText::new(line).monospace().color(ink)).extend());
            }
        },
    );
    if matches!(checked.verdict, Verdict::NoneCorrect { .. }) && checked.fits > 0 {
        ui.checkbox(anyway, "Add them anyway: I have checked that this profile belongs to this file");
    }
    ui.weak("Adding sets up the blocks only. No checksum is corrected and no byte of the file is written.");
}

impl ChecksumWindow {
    /// Work out, off the UI thread, what `profile` would do to the file as it
    /// is now: a routine of a provider may be slow, and a file is large.
    fn start_plan(
        &self,
        ctx: &egui::Context,
        profile: Profile,
        existing: Vec<Block>,
        grid: &HexGrid,
        project: Option<&Project>,
        providers: Providers,
    ) -> Background<Result<Plan, String>> {
        let registry = {
            let asked = profile.items.iter().filter_map(|item| match item {
                Item::Block(BlockSetup { algorithm: Algorithm::Routine { id, .. }, .. }) => Some(id.as_str()),
                _ => None,
            });
            providers.registry.checksum_registry_for(asked.chain(routine_ids(&existing)))
        };
        let bytes = grid.image.data().to_vec();
        let untouched = project.and_then(|p| p.original(p.active_index())).map(<[u8]>::to_vec);
        let evidence = self.file.evidence_in(&self.element, &self.first).cloned();
        spawn(ctx, move || {
            let original = Original { bytes: untouched.as_deref(), evidence: evidence.as_ref() };
            let target = Target { bytes: &bytes, untouched: untouched.as_deref(), original, existing: &existing };
            crate::services::extensions::inside(|| checksum::profiles::plan(&profile, &target, &registry)).map_err(|_| STOPPED.to_owned())
        })
    }

    /// Add the blocks as one change to the settings, in the state a block made
    /// by hand starts in: unchecked, and nothing written to the file.
    fn add_profile_blocks(&mut self, mut blocks: Vec<Block>, project: Option<&Project>) -> bool {
        if blocks.is_empty() {
            return false;
        }
        for block in &mut blocks {
            block.element_id.clone_from(&self.element);
        }
        let previous = self.file.clone();
        self.file.blocks.extend(blocks.iter().cloned());
        if !self.save(previous, project) {
            return false;
        }
        self.job = None;
        self.checked = None;
        self.problem = None;
        self.profiles.added = blocks;
        true
    }

    /// Take out the blocks the last apply put in, in one change.
    fn undo_profile_blocks(&mut self, grid: &mut HexGrid, project: Option<&Project>) {
        let Some(n) = self.profiles.can_undo(&self.file) else { return };
        let previous = self.file.clone();
        let added = std::mem::take(&mut self.profiles.added);
        self.file.blocks.retain(|b| !added.contains(b));
        if self.save(previous, project) {
            self.job = None;
            self.checked = None;
            self.problem = None;
            self.reports.retain(|r| !added.iter().any(|b| b.id == r.block_id));
            grid.note = Some(format!("Took out the {} the profile added.", blocks_word(n)));
        } else {
            self.profiles.added = added;
        }
    }

    fn show_apply(
        &mut self,
        ctx: &egui::Context,
        form: &mut ApplyForm,
        grid: &mut HexGrid,
        project: Option<&Project>,
        providers: Providers,
    ) -> bool {
        form.poll();
        if let Ok(profiles) = &form.profiles
            && let Some((profile, _)) = profiles.get(form.selected)
        {
            let current = form.asked.as_ref().is_some_and(|a| {
                a.profile == form.selected
                    && a.document.matches(grid, project)
                    && a.existing.iter().eq(self.file.blocks_in(&self.element, &self.first))
            });
            if !current {
                let existing = self.blocks();
                form.job = Some(self.start_plan(ctx, profile.clone(), existing.clone(), grid, project, providers));
                form.asked = Some(Asked { profile: form.selected, document: DocumentStamp::capture(grid, project), existing });
                form.checked = None;
                form.anyway = false;
            }
        }
        let ready = form.ready(self.can_save(project));
        let problem = self.problem.as_deref();
        let (mut open, mut add, mut cancel) = (true, false, false);
        dialog::window(ctx, "Apply profile").open(&mut open).resizable(true).default_size([660., 520.]).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            match &form.profiles {
                Err(why) => kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why),
                Ok(profiles) if profiles.is_empty() => {
                    ui.label("No profiles yet. Set up the blocks of one file, then choose Profiles and Save as profile…");
                }
                Ok(profiles) => {
                    ui.label("A profile's offsets are fixed, so it suits one layout of file. Each one is checked against this file first.");
                    egui::ScrollArea::vertical().id_salt("saved profiles").max_height(132.).auto_shrink([false, true]).show(ui, |ui| {
                        for (i, (profile, like)) in profiles.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.radio(form.selected == i, &profile.name).clicked() {
                                    form.selected = i;
                                }
                                ui.weak(format!("{} · made for {}", blocks_word(profile.block_count()), profile.made_for.label()));
                                for (same, text) in [(like.ecu, "same ECU"), (like.size, "same file size")] {
                                    if same {
                                        ui.colored_label(pal().success(), text);
                                    }
                                }
                            });
                        }
                    });
                    ui.separator();
                    match (&form.checked, &form.job) {
                        (Some(Ok(checked)), None) => preview(ui, checked, &mut form.anyway),
                        (Some(Err(why)), None) => kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why),
                        _ => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Checking the profile against this file…");
                            });
                        }
                    }
                }
            }
            if let Some(problem) = problem {
                kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, problem);
            }
            dialog::actions(ui, |ui| {
                cancel = dialog::secondary(ui, "Cancel", true).clicked();
                let label = ready.map_or_else(|_| "Add blocks".to_string(), |n| format!("Add {}", blocks_word(n)));
                // A profile that is very likely wrong is not the main thing to do here.
                let button =
                    if form.anyway { dialog::danger(ui, &label, ready.is_ok()) } else { dialog::primary(ui, &label, ready.is_ok()) };
                add = button.on_disabled_hover_text(ready.err().unwrap_or_default()).clicked();
            });
        });
        if add
            && ready.is_ok()
            && let (Some(Ok(checked)), Ok(profiles)) = (&form.checked, &form.profiles)
        {
            let blocks = checked.plan.blocks();
            let n = blocks.len();
            if self.add_profile_blocks(blocks, project) {
                let name = profiles.get(form.selected).map(|(p, _)| p.name.as_str()).unwrap_or_default();
                grid.note = Some(format!(
                    "Added {} from the profile “{name}”. No checksum was corrected: choose Verify to check them.",
                    blocks_word(n)
                ));
                return false;
            }
        }
        open && !cancel
    }
}

// ---- the list ---------------------------------------------------------------------------

/// The saved profiles, to rename, delete, export and import.
struct ProfileList {
    path: Result<PathBuf, String>,
    profiles: Result<Vec<Profile>, String>,
    /// The profile being renamed, and the new name as typed.
    renaming: Option<(String, String)>,
    /// The profile waiting for "Delete" to be confirmed.
    deleting: Option<String>,
    message: String,
}

enum Act {
    Rename,
    Delete(String),
    Export(Box<Profile>),
    Import,
}

/// Write one profile to `file`, in the layout the profiles are stored in.
fn export(profile: &Profile, file: &Path) -> Result<String, String> {
    let bytes = Profiles { profiles: vec![profile.clone()] }.to_bytes()?;
    le_core::project::fsio::atomic_write(file, &bytes).map_err(|e| format!("Could not export the profile. {e}"))?;
    Ok(format!("Exported to {}.", file.display()))
}

/// Add the profiles of `file` to the ones at `store`.
fn import(store: &Path, file: &Path) -> Result<(Vec<Profile>, String), String> {
    let from = Profiles::read(file)?;
    let (saved, got) = Profiles::update(store, |all| Ok(all.import(&from.profiles)))?;
    let mut text = format!("Imported {} {}.", got.added, if got.added == 1 { "profile" } else { "profiles" });
    if got.renamed > 0 {
        text.push_str(&format!(" {} had a name already in use and got a number.", got.renamed));
    }
    if got.known > 0 {
        text.push_str(&format!(" {} already there.", got.known));
    }
    Ok((saved.profiles, text))
}

impl ProfileList {
    fn open(store: &Result<PathBuf, String>) -> Self {
        let profiles = store.as_ref().map_err(Clone::clone).and_then(|path| Profiles::read(path)).map(|all| all.profiles);
        ProfileList { path: store.clone(), profiles, renaming: None, deleting: None, message: String::new() }
    }

    /// Change the file and show it as saved.
    fn change(&mut self, change: impl FnOnce(&mut Profiles) -> Result<(), String>) -> bool {
        let saved = self.path.as_ref().map_err(Clone::clone).and_then(|path| Profiles::update(path, change));
        match saved {
            Ok((saved, ())) => {
                self.profiles = Ok(saved.profiles);
                self.message.clear();
                true
            }
            Err(why) => {
                self.message = why;
                false
            }
        }
    }

    fn rows(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        let Ok(profiles) = &self.profiles else { return };
        for profile in profiles {
            ui.push_id(&profile.name, |ui| {
                ui.horizontal_wrapped(|ui| match &mut self.renaming {
                    Some((old, typed)) if *old == profile.name => {
                        let label = ui.label("New name");
                        ui.add(egui::TextEdit::singleline(typed).desired_width(220.)).labelled_by(label.id);
                        if ui.button("Save name").clicked() {
                            *act = Some(Act::Rename);
                        }
                        if ui.button("Keep name").clicked() {
                            self.renaming = None;
                        }
                    }
                    _ => {
                        ui.label(&profile.name);
                        if ui.button("Rename").clicked() {
                            self.renaming = Some((profile.name.clone(), profile.name.clone()));
                        }
                        if ui.button("Export…").on_hover_text("Write this profile to a file, to pass on or keep").clicked() {
                            *act = Some(Act::Export(Box::new(profile.clone())));
                        }
                        if self.deleting.as_deref() != Some(&profile.name) {
                            if ui.button("Delete").clicked() {
                                self.deleting = Some(profile.name.clone());
                            }
                        } else {
                            if ui.button("Delete this profile").clicked() {
                                *act = Some(Act::Delete(profile.name.clone()));
                            }
                            if ui.button("Keep").clicked() {
                                self.deleting = None;
                            }
                        }
                    }
                });
                ui.weak(format!("{} · made for {}", blocks_word(profile.block_count()), profile.made_for.label()));
            });
        }
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Rename => {
                let Some((old, typed)) = self.renaming.clone() else { return };
                if self.change(|all| all.rename(&old, &typed)) {
                    self.renaming = None;
                }
            }
            Act::Delete(name) => {
                self.change(|all| all.remove(&name));
                self.deleting = None;
            }
            Act::Export(profile) => {
                let name = le_core::project::attachments::safe_file_name(&format!("{} checksum profile.json", profile.name));
                if let Some(file) = rfd::FileDialog::new().add_filter("Checksum profile", &["json"]).set_file_name(name).save_file() {
                    self.message = export(&profile, &file).unwrap_or_else(|why| why);
                }
            }
            Act::Import => {
                let Ok(store) = &self.path else { return };
                if let Some(file) = rfd::FileDialog::new().add_filter("Checksum profile", &["json"]).pick_file() {
                    match import(store, &file) {
                        Ok((profiles, text)) => (self.profiles, self.message) = (Ok(profiles), text),
                        Err(why) => self.message = why,
                    }
                }
            }
        }
    }

    fn show(&mut self, ctx: &egui::Context) -> bool {
        let (mut open, mut close, mut act) = (true, false, None);
        dialog::window(ctx, "Checksum profiles").open(&mut open).default_width(560.).show(ctx, |ui| {
            match &self.profiles {
                Err(why) => kit::notice(ui, icon::WARNING, ui.visuals().error_fg_color, why),
                Ok(profiles) if profiles.is_empty() => {
                    ui.label("No profiles yet. Set up the blocks of one file, then choose Profiles and Save as profile…");
                }
                Ok(_) => {}
            }
            egui::ScrollArea::vertical().max_height(360.).show(ui, |ui| self.rows(ui, &mut act));
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            dialog::actions(ui, |ui| {
                close = dialog::secondary(ui, "Close", true).clicked();
                if dialog::secondary(ui, "Import…", self.profiles.is_ok())
                    .on_hover_text("Add the profiles of a file. A profile that is here already is never changed")
                    .clicked()
                {
                    act = Some(Act::Import);
                }
            });
        });
        if let Some(act) = act {
            self.act(act);
        }
        open && !close
    }
}

impl ChecksumWindow {
    /// Do what the Profiles menu asked for, and draw the screen that is open.
    pub(super) fn show_profiles(&mut self, ctx: &egui::Context, grid: &mut HexGrid, project: Option<&Project>, providers: Providers) {
        match self.profiles.ask.take() {
            Some(Ask::Save) => {
                self.profiles.screen = Some(Screen::Save(SaveForm { name: String::new(), tables: true, draft: None, error: None }));
            }
            Some(Ask::Apply) => {
                // A refused save says why in the screen, so an older problem must not be taken for one.
                self.problem = None;
                let form = ApplyForm::open(&self.profiles.store(), &made_for(grid, project));
                self.profiles.screen = Some(Screen::Apply(Box::new(form)));
            }
            Some(Ask::List) => self.profiles.screen = Some(Screen::List(ProfileList::open(&self.profiles.store()))),
            Some(Ask::Undo) => self.undo_profile_blocks(grid, project),
            None => {}
        }
        let Some(mut screen) = self.profiles.screen.take() else { return };
        let keep = match &mut screen {
            Screen::Save(form) => self.show_save(ctx, form, grid, project),
            Screen::Apply(form) => self.show_apply(ctx, form, grid, project, providers),
            Screen::List(list) => list.show(ctx),
        };
        if keep {
            self.profiles.screen = Some(screen);
        }
    }
}

#[cfg(test)]
mod tests;
