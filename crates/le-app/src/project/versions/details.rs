//! Actions, details and associated records for the selected version.
use super::*;
use egui::{Align, Label, Layout, RichText, Sense, vec2};

const SIDECARS: [&str; 4] = [".meta.json", ".manifest.csv", ".channels.csv", ".source.csv"];

pub(crate) fn is_log(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !SIDECARS.iter().any(|suffix| name.ends_with(suffix))
        && Path::new(&name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| crate::project::drop_in::LOG_EXTENSIONS.contains(&ext))
}

// Linked files each have their own directory. Only pair files attached at the
// same scope and resolve every path through the project's containment checks.
pub(crate) fn log_bundle(project: &Project, files: &[Attachment], log: &Attachment) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let path = project.attachment_path(log).map_err(|e| e.to_string())?;
    let mut sidecars = Vec::new();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        for suffix in SIDECARS {
            let name = format!("{stem}{suffix}");
            let mut matches =
                files.iter().filter(|a| !a.is_map_list() && a.version_id == log.version_id && a.file_name.eq_ignore_ascii_case(&name));
            if let Some(a) = matches.next() {
                if matches.next().is_some() {
                    return Err(format!("More than one {name} is attached here. Keep one copy to match this log."));
                }
                sidecars.push(project.attachment_path(a).map_err(|e| e.to_string())?);
            }
        }
    }
    Ok((path, sidecars))
}

#[test]
fn analyser_pairs_only_metadata_attached_to_the_same_version() {
    let dir = crate::services::extensions::tests::TempDir::new("log-attachments");
    let mut p = Project::create(&dir.0.join("Test.ltproj"), "Test", vec![0; 256]).unwrap();
    let version = p.versions().working_base_version_id.clone();
    let csv = dir.0.join("Run.CSV");
    let sidecar = dir.0.join("Run.channels.csv");
    std::fs::write(&csv, "Time,RPM\n0,500\n").unwrap();
    std::fs::write(&sidecar, "name,unit\nRPM,rpm\n").unwrap();
    let log = p.attach_file(Some(&version), &csv).unwrap();
    p.attach_file(None, &sidecar).unwrap();
    let matching = p.attach_file(Some(&version), &sidecar).unwrap();
    assert!(is_log(&log.file_name));
    assert!(!is_log(&matching.file_name));
    let (recording, extra) = log_bundle(&p, &p.attachments().unwrap(), &log).unwrap();
    assert_eq!(recording, p.attachment_path(&log).unwrap());
    assert_eq!(extra, [p.attachment_path(&matching).unwrap()]);
    p.attach_file(Some(&version), &sidecar).unwrap();
    assert!(log_bundle(&p, &p.attachments().unwrap(), &log).is_err());
}

fn card(ui: &mut egui::Ui, mark: char, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    crate::kit::detail_section(ui, Some(mark), title, body);
}

fn field(ui: &mut egui::Ui, label: &str, value: &str) -> egui::Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        ui.label(RichText::new(label).small().color(pal().muted));
        let label = Label::new(if value.is_empty() { "—" } else { value });
        ui.add(if ui.available_width() < ui.text_style_height(&egui::TextStyle::Body) * 6.5 { label.wrap() } else { label.truncate() })
    })
    .inner
}

impl VersionsUi {
    fn detail_actions(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, v: &Version) -> Option<Effect> {
        let mut effect = None;
        let writable = project.is_writable();
        let p = pal();
        let id = v.version_id.as_str();
        let working = id == project.versions().working_base_version_id;
        let original = id == project.versions().original_version_id;
        let editor = self.editor(project, id);
        let open = working || editor.is_some();
        let draft = !open && project.other_draft(id);
        let mut roles = Vec::new();
        if working {
            roles.push("Working copy");
        } else if let Some(editor) = editor {
            roles.push(if editor.dirty { "Open · modified" } else { "Open" });
        } else if draft {
            roles.push("Draft available");
        }
        if original {
            roles.push("Original");
        }
        if self.comparing.as_deref() == Some(id) {
            roles.push("Compared");
        }
        if v.is_built_from_parts() {
            roles.push("Built from parts");
        }
        if v.is_locked() {
            roles.push("Locked");
        }
        let status = if roles.is_empty() { "Saved version".to_owned() } else { roles.join(" · ") };
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(vec2(40., 40.), Sense::hover());
            ui.painter().rect_filled(tile, 8., p.checked);
            glyph(ui, tile.center(), icon::DOCUMENT, 18., p.accent);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("More", |ui| {
                    if let Some(action) = self.version_menu(ui, project, side, id, writable, false) {
                        effect = Some(action);
                    }
                });
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    ui.add(Label::new(RichText::new(&v.name).font(semibold(17.)).color(p.ink)).truncate()).on_hover_text(&v.name);
                    ui.add(Label::new(RichText::new(&status).color(p.muted)).truncate()).on_hover_text(&status);
                });
            });
        });
        ui.horizontal_wrapped(|ui| {
            let (label, tip) = editor_action(open);
            fit_editor_commands(ui, label, true);
            let tip = if draft { "Resume this version's draft, including any unsaved edits" } else { tip };
            if command(ui, icon::NEW_WINDOW, label, !working, true).on_hover_text(tip).clicked() {
                effect = Some(Effect::OpenWindow(id.to_owned()));
            }
            if command(ui, icon::DIFF, "Compare", false, true).on_hover_text("Compare the saved version with the working copy").clicked() {
                effect = self.compare(project, id);
            }
            let tip = if open || draft {
                "This version already has a working copy"
            } else if !writable {
                "This project is read-only"
            } else {
                "Switch this window's working copy to this version"
            };
            if command(ui, icon::SWITCH, "Work from this", false, writable && !open && !draft).on_hover_text(tip).clicked() {
                effect = self.work_from(project, id);
            }
        });
        let files = side.attachments.iter().filter(|a| a.is_map_list() || a.version_id.as_deref().is_none_or(|v| v == id)).count();
        let items = [
            TabItem::new(Pane::Details, "Details"),
            TabItem::new(Pane::Files, "Files").count(files),
            TabItem::new(Pane::Comments, "Comments").count(side.details.comments.len()),
        ];
        if let Some(pane) = tabs(ui, self.pane, &items) {
            self.pane = pane;
        }
        effect
    }

    pub(super) fn details(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, id: &str) -> (Option<Effect>, bool) {
        let mut effect = None;
        let mut changed = false;
        let writable = project.is_writable();
        let p = pal();
        let Some(v) = project.version(id).cloned() else { return (None, false) };
        // Keep the actions pinned unless they would leave too little
        // room to read the selected version at a large text size.
        let scroll_actions = ui.available_height() < 8. * ui.spacing().interact_size.y;
        if !scroll_actions {
            effect = self.detail_actions(ui, project, side, &v);
        }
        egui::ScrollArea::vertical().id_salt(("version-details", id, self.pane as u8, scroll_actions)).auto_shrink([false, false]).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width() - 8.);
                if scroll_actions {
                    effect = self.detail_actions(ui, project, side, &v);
                }
                match self.pane {
                    Pane::Details => {
                        let folder = side.details.folders.iter().find(|(_, ids)| ids.contains(id)).map(|(name, _)| name.as_str());
                        ui.collapsing(format!("Folder · {}", folder.unwrap_or("Unfiled")), |ui| {
                            let mut target = None;
                            ui.add_enabled_ui(writable, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    if folder.is_some() && ui.small_button("Move out").clicked() {
                                        target = Some(String::new());
                                    }
                                    for name in side.details.folders.keys() {
                                        if Some(name.as_str()) != folder && ui.small_button(format!("Move to {name}")).clicked() {
                                            target = Some(name.clone());
                                        }
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(egui::TextEdit::singleline(&mut self.new_folder).hint_text("Folder name").desired_width(136.));
                                    if ui.add_enabled(!self.new_folder.trim().is_empty(), egui::Button::new("Create and move")).clicked() {
                                        target = Some(self.new_folder.clone());
                                    }
                                });
                            });
                            if let Some(target) = target {
                                match project.move_to_version_folder(id, &target) {
                                    Ok(()) => {
                                        self.new_folder.clear();
                                        changed = true;
                                    }
                                    Err(e) => self.problem = Some(e.to_string()),
                                }
                            }
                        });
                        card(ui, icon::INFO, "Version details", |ui| {
                            if let Some(changed) = v.source_changed_at() {
                                for (label, at) in [("Created", v.created_at.as_str()), ("Changed", changed)] {
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.;
                                        ui.label(RichText::new(label).small().color(p.muted));
                                        ui.add(Label::new(full_time(at)).wrap());
                                    });
                                }
                                field(ui, "State", &v.state).on_hover_text(&v.state);
                            } else {
                                ui.columns(2, |cols| {
                                    field(&mut cols[0], "Created", &short_time(&v.created_at)).on_hover_text(full_time(&v.created_at));
                                    field(&mut cols[1], "State", &v.state).on_hover_text(&v.state);
                                });
                            }
                            let extras = side.extras(id);
                            let parent = v.display_parent_id().and_then(|id| project.version(id));
                            if let Some(parent) = parent.filter(|_| !extras.is_empty()) {
                                ui.columns(2, |cols| {
                                    field(&mut cols[0], "Output", &extras.text()).on_hover_text(extras.text());
                                    field(&mut cols[1], "Based on", &parent.name).on_hover_text(&parent.name);
                                });
                            } else if let Some(parent) = parent {
                                field(ui, "Based on", &parent.name).on_hover_text(&parent.name);
                            } else if !extras.is_empty() {
                                field(ui, "Output", &extras.text());
                            }
                            if let Some(path) = project.import_path_for(&v) {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Import path").small().color(p.muted));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Copy path").clicked() {
                                            ui.ctx().copy_text(path.to_owned());
                                        }
                                    });
                                });
                                ui.add(Label::new(path).wrap());
                            }
                            if !v.notes.trim().is_empty() {
                                ui.separator();
                                ui.label(RichText::new("Notes").small().color(p.muted));
                                ui.add(Label::new(&v.notes).wrap());
                            }
                        });
                        if let Some(status) = side.parts.get(id) {
                            self.parts_card(ui, project, &v, status);
                        }
                        // Project identity belongs to the primary file, independently of the memory being inspected.
                        let primary = &project.manifest().elements[0].element_id;
                        let pending = v.elements.get(primary).and_then(|h| self.evidence.pending(id, &h.sha256));
                        let saved = side.identities.get(id);
                        if saved.is_some() || pending.is_some() || project.import_path_for(&v).is_some() {
                            card(ui, icon::CHIP, "ECU identification", |ui| {
                                if let Some(answer) = saved {
                                    ui.add(Label::new(crate::services::ident::describe(&answer.outcome)).wrap());
                                    if let Some(warning) = &answer.different_ecu {
                                        crate::kit::notice(ui, icon::WARNING, p.warning(), warning);
                                    }
                                }
                                if let Some(status) = pending {
                                    ui.add(Label::new(RichText::new(status).color(p.warning())).wrap());
                                } else if saved.is_none() {
                                    ui.weak("No identification saved for this file.");
                                }
                            });
                        }
                        let memory = project.active_element();
                        let element = &memory.element_id;
                        let hash = v.elements.get(element).map(|h| h.sha256.as_str()).unwrap_or_default();
                        let live = self
                            .evidence
                            .verified_blocks(element, hash)
                            .map(|s| if s.all_ok() { format!("{} of {} verified", s.verified, s.blocks) } else { s.label() });
                        let receipt = side.recorded_checks(&v, element);
                        let comparison = self.comparison(project, id);
                        card(ui, icon::CALC, "Integrity", |ui| {
                            if project.element_count() > 1 {
                                ui.weak(format!("Memory · {}", memory.name));
                            }
                            ui.columns(2, |cols| {
                                field(&mut cols[0], "SHA-256", short_hash(hash)).on_hover_text(hash);
                                let check = live.as_deref().unwrap_or(if receipt.is_some() { "Export report" } else { "No results" });
                                field(&mut cols[1], "Checksum blocks", check).on_hover_text(
                                    "Only reports for these exact bytes are shown. A report covers the blocks checked by its provider.",
                                );
                            });
                            if let Some(r) = receipt {
                                egui::CollapsingHeader::new(format!("Checks at export · {}", short_time(&r.at)))
                                    .id_salt(("version-checks", &r.receipt_id))
                                    .show(ui, |ui| {
                                        for method in &r.checksum_methods {
                                            ui.add(Label::new(format!("{} · {}", method.block, method.state)).wrap())
                                                .on_hover_text(format!("{} {}", method.method_id, method.method_version));
                                        }
                                    });
                            }
                            match &comparison.sum {
                                Ok(s) => {
                                    ui.columns(2, |cols| {
                                        field(&mut cols[0], "8-bit sum", &format!("{:02X}", s.sum));
                                        field(
                                            &mut cols[1],
                                            "Original · difference",
                                            &format!("{:02X} ({:+})", s.original_sum, s.difference),
                                        );
                                    });
                                }
                                Err(why) => {
                                    ui.colored_label(ui.visuals().error_fg_color, why);
                                }
                            }
                        });
                        card(ui, icon::TABLE, "Map differences", |ui| {
                            let reference = project.version(&project.versions().original_version_id).map_or("Original", |v| &v.name);
                            match &comparison.result {
                                Ok(maps) if maps.is_empty() => {
                                    ui.weak(format!("No maps differ from {reference}."));
                                }
                                Ok(maps) => {
                                    let verb = if maps.len() == 1 { "map differs" } else { "maps differ" };
                                    let title = format!("{} {verb} from {reference}", maps.len());
                                    egui::CollapsingHeader::new(title).id_salt("maps-different").show(ui, |ui| {
                                        for m in maps.iter().take(500) {
                                            ui.label(format!("{}  ·  {:#X}", m.name, m.address));
                                        }
                                        if maps.len() > 500 {
                                            ui.weak(format!("and {} more", maps.len() - 500));
                                        }
                                    });
                                }
                                Err(e) => {
                                    ui.colored_label(ui.visuals().error_fg_color, e);
                                }
                            }
                        });
                    }
                    Pane::Files => {
                        card(ui, icon::ATTACH, "Version files", |ui| {
                            changed |= self.file_list(ui, project, side, Some(id), writable);
                        });
                        card(ui, icon::FOLDER, "Project files", |ui| {
                            changed |= self.project_files(ui, project, side, writable);
                        });
                        receipts(ui, project, side);
                    }
                    Pane::Comments => {
                        changed |= self.comments(ui, project, side, Some(id), writable);
                    }
                }
            },
        );
        (effect, changed)
    }

    fn project_files(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, writable: bool) -> bool {
        let changed = self.file_list(ui, project, side, None, writable);
        // The map list files whose maps were imported, kept as they were.
        ui.add_space(8.0);
        ui.strong("Map list files");
        let lists: Vec<&Attachment> = side.attachments.iter().filter(|a| a.is_map_list()).collect();
        if lists.is_empty() {
            ui.weak("No map lists imported.");
        }
        for a in lists {
            let pack = a
                .pack_id
                .as_deref()
                .and_then(|id| project.pack(id))
                .map_or_else(|| "a pack no longer in the project".to_string(), |p| format!("pack \"{}\"", p.name));
            ui.horizontal_wrapped(|ui| {
                ui.label(&a.file_name).on_hover_text(format!(
                    "Imported {} from {}\n{} bytes, SHA-256 {}",
                    short_time(&a.added_at),
                    a.source,
                    a.length,
                    a.sha256
                ));
                ui.weak(format!("into {pack}"));
                if ui.small_button("Export…").on_hover_text("Save a copy of the file as it was imported").clicked() {
                    self.export_file(project, a);
                }
                self.open_button(ui, project, a);
            });
        }
        changed
    }

    /// Save a copy of a file held in the project where the user chooses.
    fn export_file(&mut self, project: &Project, a: &Attachment) {
        let Some(dest) = rfd::FileDialog::new().set_title("Export file").set_file_name(&a.file_name).save_file() else { return };
        let copied = project
            .attachment_path(a)
            .map_err(|e| e.to_string())
            .and_then(|from| std::fs::copy(from, &dest).map(drop).map_err(|e| e.to_string()));
        if let Err(e) = copied {
            self.problem = Some(format!("Not exported: {e}"));
        }
    }

    /// The linked files of one version (or of the project with `None`),
    /// each with Open and Remove, and Attach.
    fn file_list(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, version: Option<&str>, writable: bool) -> bool {
        let mut changed = false;
        let files: Vec<&Attachment> = side.attachments.iter().filter(|a| a.version_id.as_deref() == version && !a.is_map_list()).collect();
        if files.is_empty() {
            ui.weak("No files attached.");
        }
        for a in files {
            ui.horizontal_wrapped(|ui| {
                ui.label(&a.file_name).on_hover_text(format!(
                    "Added {} from {}\n{} bytes, SHA-256 {}",
                    short_time(&a.added_at),
                    a.source,
                    a.length,
                    a.sha256
                ));
                ui.weak(format!("{} bytes", a.length));
                if let Some(log) = &a.log {
                    ui.weak(format!("{} · {} channels · {:.2} s", log.info.format, log.info.channels, log.info.duration_ms as f64 / 1000.));
                    ui.label(format!("Tested · {}", log.binary_sha256.get(..12).unwrap_or(&log.binary_sha256)))
                        .on_hover_text(&log.binary_sha256);
                    if ui.small_button("Analyse").clicked() {
                        self.recording = Some(crate::project::logs::Request::existing(project.root(), a, false));
                    }
                    if ui.add_enabled(writable, egui::Button::new("Change binary…").small()).clicked() {
                        self.recording = Some(crate::project::logs::Request::existing(project.root(), a, true));
                    }
                } else {
                    self.open_button(ui, project, a);
                }
                if a.kind.is_empty()
                    && is_log(&a.file_name)
                    && ui.add_enabled(writable, egui::Button::new("Convert to project log…").small()).clicked()
                {
                    self.recording = Some(crate::project::logs::Request::existing(project.root(), a, true));
                }
                if !a.is_project_log()
                    && is_log(&a.file_name)
                    && ui
                        .small_button("Analyse")
                        .on_hover_text("Open this recording locally against the open working maps. The active version stays the same.")
                        .clicked()
                {
                    match log_bundle(project, &side.attachments, a) {
                        Ok(bundle) => self.analyse = Some(bundle),
                        Err(e) => self.problem = Some(e),
                    }
                }
                if ui.small_button("Export…").on_hover_text("Save a copy of the file").clicked() {
                    self.export_file(project, a);
                }
                if ui.add_enabled(writable, egui::Button::new("Remove…").small()).clicked() {
                    self.confirm_remove_file = Some(a.clone());
                }
            });
        }
        if version.is_some()
            && command(ui, icon::CHART, "Add log…", false, writable)
                .on_hover_text("Convert a recording to a native log and review the tested binary.")
                .clicked()
        {
            self.recording = crate::project::logs::Request::pick(project.root(), version, Some(&project.active_element().element_id));
        }
        let what = if version.is_some() { "Attach to version…" } else { "Attach to project…" };
        if command(ui, icon::ATTACH, what, false, writable)
            .on_hover_text("Attach documents in their original format. Use Add log for a recording.")
            .clicked()
            && let Some(files) = rfd::FileDialog::new().set_title("Attach files · include any log metadata").pick_files()
        {
            for path in files {
                match project.attach_file(version, &path) {
                    Ok(_) => {
                        self.attachments_changed = true;
                        changed = true;
                    }
                    Err(e) => {
                        self.problem = Some(format!("Could not attach {}: {e}", path.display()));
                        break;
                    }
                }
            }
        }
        changed
    }

    /// Comments on this version, on all versions, or on the project.
    fn comments(&mut self, ui: &mut egui::Ui, project: &mut Project, side: &Side, sel: Option<&str>, writable: bool) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for s in CommentScope::ALL {
                if ui.selectable_label(self.scope == s, s.label()).clicked() {
                    self.scope = s;
                }
            }
        });
        let shown: Vec<_> = side
            .details
            .comments
            .iter()
            .filter(|c| match self.scope {
                CommentScope::ThisVersion => sel.is_some() && c.version_id.as_deref() == sel,
                CommentScope::All => true,
                CommentScope::Project => c.version_id.is_none(),
            })
            .collect();
        if shown.is_empty() {
            ui.weak("No comments.");
        }
        let mut remove = None;
        for c in shown {
            ui.horizontal_wrapped(|ui| {
                let on = match &c.version_id {
                    None => "project".to_string(),
                    Some(v) => project.version(v).map_or_else(|| "a deleted version".to_string(), |v| v.name.clone()),
                };
                let by = if c.author.is_empty() { String::new() } else { format!(" {}", c.author) };
                ui.weak(format!("{}{by} · {on}", short_time(&c.at)));
                ui.label(&c.text);
                if writable && ui.small_button("×").on_hover_text("Remove this comment").clicked() {
                    remove = Some(c.comment_id.clone());
                }
            });
        }
        if let Some(id) = remove {
            match project.remove_comment(&id) {
                Ok(()) => changed = true,
                Err(e) => self.problem = Some(e.to_string()),
            }
        }
        let target = match self.scope {
            CommentScope::ThisVersion => sel.map(Some),
            CommentScope::All => Some(sel),
            CommentScope::Project => Some(None),
        };
        ui.vertical(|ui| {
            let l = ui.label("Comment");
            ui.add(egui::TextEdit::multiline(&mut self.new_comment).desired_rows(2).desired_width(f32::INFINITY)).labelled_by(l.id);
            let ready = writable && target.is_some() && !self.new_comment.trim().is_empty();
            let hint = match target {
                Some(Some(_)) => "Add the comment to the selected version",
                Some(None) => "Add the comment to the project",
                None => "Select a version first",
            };
            if command(ui, icon::ADD, "Add comment", false, ready).on_hover_text(hint).clicked() {
                match project.add_comment(target.flatten(), &crate::project::details::os_user(), &self.new_comment) {
                    Ok(_) => {
                        self.new_comment.clear();
                        changed = true;
                    }
                    Err(e) => self.problem = Some(e.to_string()),
                }
            }
        });
        changed
    }
}
