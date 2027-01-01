//! The command palette (SPEC3 UX-3, `Ctrl+Shift+P`): every ribbon command in
//! one list, narrowed as you type, each with its key. Picking one hands its
//! [`Cmd`] back, and the app runs it exactly as the ribbon would.

use eframe::egui::{self, Key, RichText};
use le_ui::dialog;
mod catalog;
pub(super) use catalog::entries;

use crate::chrome::Cmd;
use crate::keymap::{Action, Keymap};

/// One command: where it lives in the ribbon, what it does, and the key
/// action that does the same, if there is one.
pub struct Entry {
    pub label: String,
    pub cmd: Cmd,
    pub action: Option<Action>,
}

impl Entry {
    fn shortcut(&self, keys: &Keymap) -> String {
        if let Some(action) = self.action {
            return keys.shortcut(action);
        }
        match self.cmd {
            Cmd::Map(false) => "Alt+↑",
            Cmd::Map(true) => "Alt+↓",
            Cmd::EditBytes => "Enter",
            Cmd::Copy => {
                if cfg!(target_os = "macos") {
                    "⌘C"
                } else {
                    "Ctrl+C"
                }
            }
            Cmd::Paste => {
                if cfg!(target_os = "macos") {
                    "⌘V"
                } else {
                    "Ctrl+V"
                }
            }
            Cmd::LogicalAddresses => "Ctrl+Shift+A",
            Cmd::Notes => "Ctrl+Shift+L",
            Cmd::AddNote => "Ctrl+Shift+N",
            Cmd::Bookmark => "Ctrl+F2",
            Cmd::Bookmarks => "Ctrl+Shift+B",
            Cmd::BookmarkStep(false) => "Alt+PageUp",
            Cmd::BookmarkStep(true) => "Alt+PageDown",
            Cmd::FollowPointer => "F12",
            Cmd::MapTable(crate::maps_ui::TableCommand::Invert) => "Ctrl+I",
            _ => "",
        }
        .into()
    }
}

/// How well `query` matches `label`: its characters in order, case ignored.
/// Higher is better; runs of adjacent characters and word starts count most.
pub fn score(query: &str, label: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let l: Vec<char> = label.to_lowercase().chars().collect();
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    for (i, c) in l.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            score += 1;
            if last == Some(i.wrapping_sub(1)) {
                score += 4;
            }
            if i == 0 || !l[i - 1].is_alphanumeric() {
                score += 3;
            }
            last = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then(|| score - l.len() as i32 / 8)
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    query: String,
    /// The highlighted row in the filtered list.
    selected: usize,
    /// Give the field the keyboard on the next frame.
    focus: bool,
}

impl Palette {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
        self.focus = true;
    }

    /// The entries that match what is typed, best first.
    fn matches(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        // Offer the ribbon's full numeric range without filling the initial
        // list with 64 variations of one layout command.
        if self.query.to_ascii_lowercase().contains("column") || self.query.bytes().any(|c| c.is_ascii_digit()) {
            for n in (1..=64).filter(|&n| n != crate::grid::DEFAULT_COLUMNS) {
                let label = format!("Hex view: {n} column{}", if n == 1 { "" } else { "s" });
                entries.push(Entry { label, cmd: Cmd::Columns(n), action: None });
            }
        }
        let mut found: Vec<(i32, usize, Entry)> =
            entries.into_iter().enumerate().filter_map(|(i, e)| score(&self.query, &e.label).map(|s| (s, i, e))).collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        found.into_iter().map(|(_, _, e)| e).collect()
    }

    /// Show the palette if it is open. Returns the command picked.
    pub fn show(&mut self, ctx: &egui::Context, keys: &Keymap, entries: Vec<Entry>) -> Option<Cmd> {
        if !self.open {
            return None;
        }
        let (up, down, enter, escape) = ctx
            .input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let mut picked = None;
        let mut open = true;
        let width = (ctx.content_rect().width() - 24.).clamp(240., 560.);
        let top = crate::app::placing::tool_top(ctx);
        let height = (ctx.content_rect().height() - top - 138.).clamp(90., 365.);
        dialog::window(ctx, "Command palette")
            .open(&mut open)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .default_width(width)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top))
            .show(ctx, |ui| {
                ui.set_width(ui.available_width());
                let label = dialog::heading(ui, "Command");
                let field = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.query)
                            .desired_width(f32::INFINITY)
                            .margin(egui::Margin::symmetric(9, 6))
                            .hint_text("Type to find a command"),
                    )
                    .labelled_by(label.id);
                if self.focus {
                    field.request_focus();
                    self.focus = false;
                }
                if field.changed() {
                    self.selected = 0;
                }
                // Filter after text input so typing and pressing Enter in
                // the same frame cannot run the previous query's command.
                let found = self.matches(entries);
                if down {
                    self.selected += 1;
                }
                if up {
                    self.selected = self.selected.saturating_sub(1);
                }
                self.selected = self.selected.min(found.len().saturating_sub(1));
                if enter {
                    picked = found.get(self.selected).map(|e| e.cmd.clone());
                }
                ui.add_space(3.);
                egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
                    if found.is_empty() {
                        ui.weak("No command matches. Try a shorter name or clear the search.");
                    }
                    ui.spacing_mut().item_spacing.y = 2.;
                    for (i, entry) in found.iter().enumerate() {
                        let key = entry.shortcut(keys);
                        let selected = i == self.selected;
                        let p = crate::theme::pal();
                        let r = ui
                            .horizontal(|ui| {
                                let shortcut = RichText::new(&key).monospace().color(p.muted);
                                let font = egui::TextStyle::Monospace.resolve(ui.style());
                                let width = if key.is_empty() {
                                    0.
                                } else {
                                    ui.painter().layout_no_wrap(key.clone(), font, p.muted).size().x + 16.
                                };
                                let size = egui::vec2((ui.available_width() - width).max(70.), ui.spacing().interact_size.y + 5.);
                                let text = RichText::new(&entry.label).color(if selected { p.selection_ink() } else { p.ink });
                                let r = ui.add(egui::Button::selectable(selected, (text, egui::Atom::grow())).min_size(size).truncate());
                                if !key.is_empty() {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(shortcut);
                                    });
                                }
                                r
                            })
                            .inner;
                        if i == self.selected && (field.changed() || up || down) {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() {
                            picked = Some(entry.cmd.clone());
                        }
                    }
                });
                ui.separator();
                ui.weak("↑ ↓  Navigate      Enter  Run command      Esc  Close");
            });
        if enter {
            // The Enter that picked is not also for the hex view.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Enter, .. })));
        }
        if picked.is_some() || escape || !open {
            self.open = false;
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::DiffStep;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn fuzzy_matching_finds_and_ranks() {
        assert!(score("zin", "Hex view: Zoom in").is_some());
        assert!(score("xyz", "Hex view: Zoom in").is_none());
        let best = |q: &str| {
            let p = Palette { query: q.into(), ..Palette::default() };
            p.matches(catalog::commands()).into_iter().next().map(|e| e.cmd)
        };
        assert_eq!(best("next diff"), Some(Cmd::Diff(DiffStep::Next)));
        assert_eq!(best("undo"), Some(Cmd::Undo));
        assert_eq!(best("prefs"), Some(Cmd::Preferences));
        assert_eq!(best("32 columns"), Some(Cmd::Columns(32)));
        assert_eq!(best("65 columns"), None);
        assert_eq!(Palette::default().matches(catalog::commands()).len(), catalog::commands().len());
    }

    #[test]
    fn palette_uses_the_current_project_and_version_ids() {
        use le_core::project::{Project, VersionProps};
        let dir = crate::services::extensions::tests::TempDir::new("palette");
        let path = dir.0.join("current.ltproj");
        let other = dir.0.join("other.ltproj");
        let mut app = crate::tests::app(&egui::Context::default());
        app.settings.recent = vec![other.clone(), path.clone()];
        let has = |app: &crate::EditorWindow, cmd: Cmd| entries(app).iter().any(|e| e.cmd == cmd);
        assert!(has(&app, Cmd::Plugins));
        assert!(has(&app, Cmd::LogicalAddresses));
        assert!(has(&app, Cmd::Notes));
        assert!(!has(&app, Cmd::Checksums));
        assert!(!has(&app, Cmd::CompareWindow));
        assert!(!has(&app, Cmd::Undo));
        assert!(!has(&app, Cmd::FollowPointer));
        app.grid.set_mode(le_core::DataMode::U16HiLo);
        assert!(has(&app, Cmd::FollowPointer));
        assert!(!has(&app, Cmd::EditBytes));
        assert!(!has(&app, Cmd::HiLo(true)));
        assert!(has(&app, Cmd::HiLo(false)));
        app.grid.view.show = le_core::view::Show::Original;
        let current = entries(&app).into_iter().find(|e| e.cmd == Cmd::Show(le_core::view::Show::Current)).unwrap();
        assert_eq!(current.action, Some(Action::ShowOriginal));

        let mut project = Project::create(&path, "test", vec![0; 4096]).unwrap();
        let first = project.versions().working_base_version_id.clone();
        project.write(0, 1, &[1]).unwrap();
        let second = project.save_version(VersionProps::named("Updated")).unwrap();
        app.project = Some(project);
        assert!(has(&app, Cmd::OpenRecent(other)));
        assert!(!has(&app, Cmd::OpenRecent(path.clone())));
        assert!(has(&app, Cmd::CloseProject));
        assert!(has(&app, Cmd::Checksums));
        assert!(!has(&app, Cmd::DtcTables));
        assert!(has(&app, Cmd::ImportMapList));
        assert!(!has(&app, Cmd::OpenContainer));
        assert!(has(&app, Cmd::WorkFromVersion(first.clone())));
        assert!(!has(&app, Cmd::WorkFromVersion(second.clone())));
        assert!(has(&app, Cmd::CompareVersion(second.clone())));
        let query = Palette { query: "compare updated".into(), ..Palette::default() };
        assert_eq!(query.matches(entries(&app))[0].cmd, Cmd::CompareVersion(second.clone()));
        app.project = Some(Project::open_read_only(&path).unwrap());
        assert!(!has(&app, Cmd::WorkFromVersion(first)));
        assert!(has(&app, Cmd::CompareVersion(second)));
        assert!(!has(&app, Cmd::SaveVersion));
        assert!(!has(&app, Cmd::AddNote));
    }

    #[test]
    fn catalog_covers_the_toolbar_and_has_no_duplicate_commands() {
        let all = catalog::commands();
        for (i, entry) in all.iter().enumerate() {
            assert!(!entry.label.starts_with("Home:"));
            assert!(!all[..i].iter().any(|other| other.cmd == entry.cmd || other.label == entry.label), "{}", entry.label);
        }
        for (cmd, key) in [
            (Cmd::Map(false), "Alt+↑"),
            (Cmd::Map(true), "Alt+↓"),
            (Cmd::FollowPointer, "F12"),
            (Cmd::AddNote, "Ctrl+Shift+N"),
            (Cmd::Notes, "Ctrl+Shift+L"),
            (Cmd::LogicalAddresses, "Ctrl+Shift+A"),
        ] {
            let entry = all.iter().find(|entry| entry.cmd == cmd).unwrap();
            assert_eq!(entry.shortcut(&Keymap::default()), key);
        }
    }

    #[test]
    fn typing_and_enter_pick_a_command_and_show_its_key() {
        let mut h = Harness::builder().with_size([800.0, 600.0]).with_context_setup(crate::theme::apply).build_ui_state(
            |ui, (p, got): &mut (Palette, Vec<Cmd>)| {
                let keys = crate::keymap::get(ui.ctx());
                got.extend(p.show(ui.ctx(), &keys, catalog::commands()));
            },
            (Palette::default(), Vec::new()),
        );
        h.state_mut().0.open();
        h.run();
        h.run();
        // Every command is listed, with its key.
        assert!(h.query_by_label("Hex view: Find and replace").is_some());
        assert!(h.query_by_label("Ctrl+F").is_some());
        // The default palette must show more than the first two rows without scrolling.
        let prefs = h.get_by_label("File: Preferences").rect();
        assert!(h.output().shapes.iter().any(|paint| matches!(&paint.shape, egui::Shape::Text(t)
            if t.galley.text() == "File: Preferences" && paint.clip_rect.contains_rect(prefs))));
        h.get_by_label("Command").type_text("zoom out");
        h.run();
        assert!(h.query_by_label("Hex view: Undo").is_none(), "the list narrows");
        h.key_press(Key::ArrowDown);
        h.run();
        h.key_press(Key::Enter);
        h.run();
        assert_eq!(h.state().1, vec![Cmd::PlotZoomOut]);
        assert!(!h.state().0.open);
    }
}
