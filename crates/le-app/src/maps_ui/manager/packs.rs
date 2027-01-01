//! The manager and the map list share pack ordering, visibility and editing.
//! A selected pack can be inspected without changing which pack is the default.
use super::*;
use crate::maps_ui::DEFAULT_PACK_NAME;
use crate::{chrome::icon, kit, theme::pal};
use le_core::maps::Origin;

#[derive(Default)]
pub(super) struct Overview {
    source: Option<(String, u64)>,
    pub(super) choices: Vec<String>,
    selected: String,
    size: String,
    potential: usize,
    coverage: Vec<(String, usize)>,
}

pub(super) fn map_count(n: usize) -> String {
    format!("{n} map{}", if n == 1 { "" } else { "s" })
}

fn origin(p: &Pack) -> &'static str {
    match p.origin {
        Origin::User if p.owner.is_some() => "Provider",
        Origin::User => "Created",
        Origin::Imported => "Imported",
        Origin::Library => "Library",
        Origin::Scan => "Detected",
        Origin::Family => "Family detection",
    }
}

impl Overview {
    /// Project changes include edits made outside the manager and undo/redo.
    /// Never reread file metadata or walk every translation on an idle frame.
    pub(super) fn refresh(&mut self, project: &Project, pack: Option<&Pack>) {
        let stamp = (project.manifest().project_id.clone(), project.pack_generation());
        if self.source.as_ref() != Some(&stamp) {
            self.source = Some(stamp);
            self.choices = language_choices(project);
            self.selected.clear();
        }
        if let Some(p) = pack
            && self.selected != p.pack_id
        {
            self.selected.clone_from(&p.pack_id);
            self.size = file_size(project, &p.pack_id);
            self.potential = p.potential_count();
            self.coverage = p
                .languages()
                .into_iter()
                .map(|l| {
                    let count = p.coverage(&l);
                    (l, count)
                })
                .collect();
        }
    }

    pub(super) fn toolbar(
        &self,
        ui: &mut egui::Ui,
        packs: &[(&Pack, bool)],
        language: &mut Option<String>,
        writable: bool,
        scan: Option<&str>,
        act: &mut Option<Act>,
    ) {
        let personal = usize::from(
            !packs
                .iter()
                .any(|(p, enabled)| *enabled && !p.is_source() && matches!(p.name.as_str(), DEFAULT_PACK_NAME | crate::maps_ui::MY_MAPS)),
        );
        let active = personal + packs.iter().filter(|(_, enabled)| *enabled).count();
        let maps: usize = packs.iter().map(|(p, _)| p.maps.len()).sum();
        ui.horizontal_wrapped(|ui| {
            if kit::command(ui, icon::ADD, "New map set", true, writable).clicked() {
                *act = Some(Act::List(ListAction::NewPack));
            }
            let tip = if !writable {
                "The project is open read-only."
            } else if scan.is_none() {
                "No detector is available right now. Check Plugins for sign-in or a running scan."
            } else {
                crate::maps_ui::DETECT_TIP
            };
            if kit::command(ui, icon::FIND_MAPS, scan.unwrap_or("Find maps"), false, writable && scan.is_some())
                .on_hover_text(tip)
                .clicked()
            {
                *act = Some(Act::Detect);
            }
            let total = packs.len() + personal;
            ui.strong(format!("{active} of {total} pack{} enabled", if total == 1 { "" } else { "s" }))
                .on_hover_text("New maps default to Project maps.");
            ui.weak(map_count(maps));
            if !writable {
                kit::chip(ui, icon::INFO, "Read only", pal().muted);
            } else if packs.iter().any(|(p, _)| !p.is_source()) {
                ui.separator();
                ui.label("Show maps in");
                language_combo(ui, "mm-show-in", "Show maps in", language, &self.choices, None);
                if ui
                    .add_enabled(language.is_some(), egui::Button::new("Switch"))
                    .on_hover_text("Switch editable packs with a known language. Untranslated names stay as they are. Undo switches back.")
                    .clicked()
                {
                    *act = language.clone().map(Act::ShowIn);
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn list(
        ui: &mut egui::Ui,
        packs: &[(&Pack, bool)],
        providers: &[le_services::ui::MapProvider],
        chosen: Option<usize>,
        default: Option<usize>,
        writable: bool,
        compact: bool,
        act: &mut Option<Act>,
    ) {
        let max_height = if compact { (ui.available_height() * 0.28).clamp(56., 166.) } else { (ui.available_height() * 0.47).max(92.) };
        if !compact {
            ui.strong("Map packs");
        }
        egui::ScrollArea::vertical().id_salt("mm-pack-list").max_height(max_height).auto_shrink([false, true]).show(ui, |ui| {
            if default.is_none() {
                egui::Frame::new()
                    .corner_radius(5.)
                    .inner_margin(6)
                    .fill(if chosen.is_none() { pal().checked } else { pal().surface })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if ui.selectable_label(chosen.is_none(), RichText::new(DEFAULT_PACK_NAME).strong()).clicked() {
                                *act = Some(Act::PickPack(String::new()));
                            }
                            kit::chip(ui, icon::CHECK, "Default", pal().accent);
                        });
                        ui.small("Personal  ·  0 maps");
                    });
            }
            for (i, &(p, enabled)) in packs.iter().enumerate() {
                if p.is_source() && (i == 0 || !packs[i - 1].0.is_source()) {
                    ui.separator();
                }
                let selected = chosen == Some(i);
                let is_default = default == Some(i);
                ui.push_id(&p.pack_id, |ui| {
                    let colours = pal();
                    let fill = if selected { colours.checked } else { colours.surface };
                    egui::Frame::new().corner_radius(5.).inner_margin(5).fill(fill).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let mut on = enabled;
                            let check = ui.add_enabled(writable, egui::Checkbox::new(&mut on, ""));
                            let verb = if enabled { "Disable" } else { "Enable" };
                            let display_name = pack_label(p, is_default, providers);
                            let label = format!("{verb} {display_name}");
                            check.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, writable, on, &label));
                            if check.on_hover_text(&label).changed() {
                                *act = Some(Act::List(ListAction::Toggle(p.pack_id.clone(), on)));
                            }
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.;
                                let response = ui
                                    .horizontal(|ui| {
                                        let badge = is_default || !enabled;
                                        let w = (ui.available_width() - if badge { 78. } else { 0. }).max(44.);
                                        let name = RichText::new(display_name.as_ref()).strong().color(if enabled {
                                            colours.ink
                                        } else {
                                            colours.muted
                                        });
                                        let r = cell(ui, w, egui::Button::selectable(selected, name).frame(false).truncate());
                                        if is_default {
                                            kit::chip(ui, icon::CHECK, "Default", colours.accent);
                                        } else if !enabled {
                                            kit::chip(ui, icon::REMOVE, "Off", colours.muted);
                                        }
                                        r
                                    })
                                    .inner;
                                let mut text = format!("{}  ·  {}", origin(p), map_count(p.maps.len()));
                                if p.is_source() {
                                    text.push_str("  ·  Read only");
                                }
                                if let Some(lang) = &p.language {
                                    text.push_str(&format!("  ·  {}", languages::label(lang)));
                                }
                                let line = ui.add(
                                    egui::Label::new(RichText::new(text).small().color(colours.muted))
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                );
                                if response.on_hover_text(display_name.as_ref()).clicked() || line.clicked() {
                                    *act = Some(Act::PickPack(p.pack_id.clone()));
                                }
                            });
                        });
                    });
                });
            }
        });
    }

    pub(super) fn details(&self, ui: &mut egui::Ui, project: &Project, p: &Pack, act: &mut Option<Act>) {
        let writable = project.is_writable() && !p.is_source();
        egui::ScrollArea::vertical().id_salt(("mm-facts", &p.pack_id)).auto_shrink([false, true]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Export definition…")
                    .on_hover_text("Save the pack as a definition file (.ltdef) with every language")
                    .clicked()
                {
                    *act = Some(Act::Export(p.pack_id.clone(), false));
                }
                if ui.button("CSV…").on_hover_text("Save the pack as a CSV list").clicked() {
                    *act = Some(Act::Export(p.pack_id.clone(), true));
                }
            });
            let path = le_core::project::pack_file(&p.pack_id);
            ui.add(egui::Label::new(RichText::new(&path).monospace().small()).wrap())
                .on_hover_text(project.root().join(&path).display().to_string());
            ui.weak(format!("{}  ·  {}", self.size, kit::plain_time(&p.created_at)));
            if !p.patches.is_empty() || self.potential > 0 {
                ui.small(format!("{} patches, {} potential maps", p.patches.len(), self.potential));
            }
            for (what, text) in [("Description", &p.description), ("Author", &p.author), ("Licence", &p.licence), ("Revision", &p.revision)]
            {
                if !text.is_empty() {
                    ui.strong(what);
                    ui.add(egui::Label::new(text).wrap());
                }
            }
            if let Some(s) = p.source.as_ref().filter(|s| !s.format.is_empty() || !s.file_name.is_empty()) {
                ui.strong("Imported from");
                if let Some(converter) = &s.converter {
                    ui.label(converter.label());
                }
                let at = if s.imported_at.is_empty() { String::new() } else { format!(" on {}", kit::plain_time(&s.imported_at)) };
                ui.add(egui::Label::new(format!("{} {}{at}", s.format, s.file_name).trim()).wrap());
            }
            if let Some(s) = p.source.as_ref().filter(|s| !s.losses.is_empty() || !s.skipped.is_empty()) {
                ui.collapsing(format!("Import report ({} left out, {} not carried over)", s.skipped.len(), s.losses.len()), |ui| {
                    for l in &s.losses {
                        ui.small(format!("Not carried over · {} ({} maps)", l.what, l.count));
                    }
                    for k in &s.skipped {
                        ui.small(format!("Left out · {} · {}", k.name, k.reason));
                    }
                });
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label("Written in");
                let mut lang = p.language.clone();
                if !writable {
                    ui.label(lang_text(lang.as_deref()));
                } else if language_combo(ui, "mm-written-in", "Language the pack is written in", &mut lang, &self.choices, Some("not set"))
                {
                    *act = Some(Act::WrittenIn(p.pack_id.clone(), lang));
                }
            });
            for (lang, count) in &self.coverage {
                ui.horizontal_wrapped(|ui| {
                    ui.small(format!("{} · {count} of {} names", languages::label(lang), p.maps.len()));
                    if writable
                        && p.language.as_ref().is_some_and(|l| l != lang)
                        && ui.small_button("Show").on_hover_text("Show this pack’s maps in this language").clicked()
                    {
                        *act = Some(Act::ShowPackIn(p.pack_id.clone(), lang.clone()));
                    }
                });
            }
        });
    }
}

fn pack_label<'a>(pack: &'a Pack, default: bool, providers: &[le_services::ui::MapProvider]) -> std::borrow::Cow<'a, str> {
    if default {
        DEFAULT_PACK_NAME.into()
    } else if pack.is_source() {
        crate::maps_ui::map_tree::label(pack, providers).into()
    } else {
        pack.display_name()
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn header(
    ui: &mut egui::Ui,
    st: &mut ManagerState,
    p: &Pack,
    providers: &[le_services::ui::MapProvider],
    enabled: bool,
    default: bool,
    writable: bool,
    act: &mut Option<Act>,
) {
    let display_name = pack_label(p, default, providers);
    ui.horizontal_wrapped(|ui| {
        if default || p.is_source() || !writable {
            ui.add(egui::Label::new(RichText::new(display_name.as_ref()).heading()).truncate());
            if p.is_source() {
                kit::chip(ui, icon::INFO, "Read only", pal().muted);
            }
        } else {
            if st.rename.0 != p.pack_id {
                st.rename = (p.pack_id.clone(), display_name.to_string());
            }
            let width = (ui.available_width() * 0.43).clamp(140., 314.);
            let field =
                egui::TextEdit::singleline(&mut st.rename.1).hint_text("Pack name").font(egui::TextStyle::Heading).desired_width(width);
            let r = ui.add(field).on_hover_text("Press Enter to rename the selected pack");
            if std::mem::take(&mut st.focus_rename) {
                r.request_focus();
            } else if r.lost_focus() {
                let typed = st.rename.1.trim();
                if !typed.is_empty() && typed != display_name.as_ref() && act.is_none() {
                    *act = Some(Act::Rename(p.pack_id.clone(), typed.into()));
                } else {
                    display_name.as_ref().clone_into(&mut st.rename.1);
                }
            } else if !r.has_focus() {
                display_name.as_ref().clone_into(&mut st.rename.1);
            }
        }
        if !default
            && kit::command(ui, icon::IMPORT, "Copy to…", p.is_source(), writable && !p.maps.is_empty())
                .on_hover_text("Choose maps to copy into Project maps or another editable pack.")
                .clicked()
        {
            *act = Some(Act::CopyMaps);
        }
        if writable
            && p.origin == Origin::Scan
            && p.owner.is_some()
            && kit::command(ui, icon::SYNC, "Resync from provider", false, true).clicked()
        {
            *act = Some(Act::Resync);
        }
        if !p.is_source() && kit::command(ui, icon::NEW_WINDOW, "Duplicate", false, writable).clicked() {
            *act = Some(Act::List(ListAction::DuplicatePack(p.pack_id.clone())));
        }
        if kit::icon_button(ui, icon::DELETE, "Delete pack", writable, true).on_hover_text("Delete the selected pack…").clicked() {
            *act = Some(Act::List(ListAction::DeletePack(p.pack_id.clone())));
        }
    });
    ui.add(
        egui::Label::new(
            RichText::new(format!(
                "{}  ·  {}  ·  {}",
                origin(p),
                map_count(p.maps.len()),
                if default {
                    "Default pack"
                } else if enabled {
                    "Enabled"
                } else {
                    "Disabled"
                }
            ))
            .weak(),
        )
        .truncate(),
    );
}
