//! Analyser commands hosted by the editor's shared desktop controls.
use super::*;
use egui::Ui;
use le_ui::{
    ribbon::{self, group, icon, large, quick},
    theme,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
enum Tab {
    #[default]
    Recording,
    Live,
    Analysis,
    View,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Open,
    Import,
    SaveNative,
    Export,
    Example,
    Compare,
    Calculate,
    Power,
    Sources,
    Record,
    Live,
    Mark,
    Marks,
    Details,
    Display(View),
    Fit,
    Preferences,
    Exit,
}

#[derive(Default)]
pub struct Chrome {
    tab: Tab,
    collapsed: bool,
    file: bool,
    settings: bool,
    editor: Appearance,
    applied: Option<Appearance>,
    save_pending: bool,
}

/// The editor's saved look, found beside the Analyser's preferences file.
fn editor_defaults(prefs_file: Option<&Path>) -> Appearance {
    let read = || {
        let path = prefs_file?;
        let dir = if cfg!(any(windows, target_os = "macos")) { "LlandowEditor" } else { "llandoweditor" };
        let path = path.parent()?.parent()?.join(dir).join("settings.json");
        // Deserialise only the two appearance fields. The editor owns this file.
        let file = std::fs::File::open(path).ok()?;
        if file.metadata().ok()?.len() > 8 * 1024 * 1024 {
            return None;
        }
        serde_json::from_reader::<_, Appearance>(std::io::BufReader::new(file)).ok()
    };
    read().unwrap_or_default()
}

impl Chrome {
    pub fn new(prefs_file: Option<&Path>) -> Self {
        Self { editor: editor_defaults(prefs_file), ..Default::default() }
    }
}

impl App {
    pub fn editor_appearance(&mut self, label: &str, font_size: f32) {
        if let Some(theme) = ThemeKind::ALL.into_iter().find(|v| v.label() == label)
            && (9.0..=24.0).contains(&font_size)
        {
            self.chrome.editor = Appearance { theme, font_size };
        }
    }

    pub fn apply_appearance(&mut self, ctx: &egui::Context) {
        let look = if self.link.is_some() { self.chrome.editor } else { self.prefs.appearance.unwrap_or(self.chrome.editor) };
        if self.chrome.applied != Some(look) {
            look.apply(ctx);
            self.chrome.applied = Some(look);
            ctx.request_repaint();
        }
    }

    fn appearance_window(&mut self, ctx: &egui::Context) {
        let mut show = self.chrome.settings;
        egui::Window::new("Preferences").open(&mut show).collapsible(false).resizable(false).default_width(354.).show(ctx, |ui| {
            let linked = self.link.is_some();
            let mut follow = linked || self.prefs.appearance.is_none();
            let mut changed = ui.add_enabled(!linked, egui::Checkbox::new(&mut follow, "Use Llandow Editor appearance")).changed();
            if linked {
                ui.weak("The linked window follows the editor’s theme and text size. Change them in the editor’s Preferences.");
            } else if follow {
                ui.weak("Uses the editor’s saved settings at startup.");
            }
            if changed && follow {
                self.chrome.editor = editor_defaults(self.prefs.file.as_deref());
            }
            let mut look = if follow { self.chrome.editor } else { self.prefs.appearance.unwrap_or(self.chrome.editor) };
            ui.separator();
            ui.add_enabled_ui(!linked, |ui| {
                let theme_changed = theme::theme_picker(ui, &mut look.theme);
                let size_changed = ui.horizontal(|ui| theme::text_size(ui, &mut look.font_size)).inner;
                if theme_changed || size_changed {
                    follow = false;
                    changed = true;
                }
            });
            if changed && !linked {
                self.prefs.appearance = (!follow).then_some(look);
                self.chrome.save_pending = true;
                self.apply_appearance(ctx);
            }
        });
        self.chrome.settings = show;
        if self.chrome.save_pending && !ctx.input(|i| i.pointer.any_down()) {
            self.chrome.save_pending = false;
            if let Err(e) = self.prefs.save() {
                self.status = e;
            }
        }
    }

    fn allowed(&self, c: Command) -> bool {
        let has_data = !self.log.channels.is_empty();
        let streaming = !self.live.sources.is_empty();
        match c {
            Command::Open | Command::Import | Command::Example => !streaming && self.pending.is_none(),
            Command::SaveNative => self.can_save_native(),
            Command::Compare => has_data && self.pending.is_none(),
            Command::Calculate => has_data,
            Command::Power => has_data && !streaming,
            Command::Record => {
                self.live.rec.is_some()
                    || self.live.armed()
                    || self.live.sources.iter().any(|s| !s.run.is_empty() && s.selected.iter().any(|id| id != "user.mark"))
            }
            Command::Live => streaming,
            Command::Mark | Command::Marks | Command::Fit | Command::Display(_) | Command::Export => has_data,
            _ => true,
        }
    }
    fn execute(&mut self, ctx: &egui::Context, c: Command) {
        if !self.allowed(c) {
            return;
        }
        use Command::*;
        match c {
            Open => self.pick(false, false),
            Import => self.pick(false, true),
            SaveNative => self.save_native(),
            Export => self.csv_options = Some(wide_export::Options::visible(self.range())),
            Example => self.example(),
            Compare => self.pick(true, false),
            Calculate => self.tools = true,
            Power => self.dyno = Some(dyno::Panel::new(&self.log, self.compare.as_ref(), self.range())),
            Sources => self.network = true,
            Record if self.live.rec.is_some() => self.status = self.live.finish().err().unwrap_or_else(|| "Recording saved".into()),
            Record if self.live.armed() => self.status = self.live.finish().err().unwrap_or_else(|| "Trigger disarmed".into()),
            Record => self.record_dialog(),
            Live => self.apply_transport(Transport::Live),
            Mark => self.mark(),
            Marks => self.show_marks = true,
            Details => self.details = true,
            Display(view) => self.view = view,
            Fit => self.span = 0.,
            Preferences => self.chrome.settings = true,
            Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn commands(&self, ui: &mut Ui, tab: Tab, action: &mut Option<Command>) {
        use Command::*;
        let mut button = |ui: &mut Ui, c, glyph, label: &str, tip: &str| {
            let active = matches!(c,Display(v) if self.view==v && !self.log.channels.is_empty())
                || (c == Record && self.live.rec.is_some())
                || (c == Live && self.following);
            let allowed = self.allowed(c);
            // Say why a command that needs a recording is greyed out.
            let needs_data = matches!(c, Mark | Marks | Fit | Display(_) | Export | Compare | Calculate | Power);
            let why = if !allowed && needs_data && self.log.channels.is_empty() {
                format!("{tip}\nOpen a recording first.")
            } else {
                tip.to_owned()
            };
            if large(ui, glyph, label, &why, active, allowed) {
                *action = Some(c);
            }
        };
        if tab == Tab::Recording {
            group(ui, "Files", |ui| {
                button(ui, Open, icon::OPEN, "Open log", "Open a recording (Ctrl+O)");
                button(ui, Import, icon::IMPORT, "Import settings…", "Preview a text recording and configure its columns");
                button(
                    ui,
                    SaveNative,
                    icon::SAVE,
                    "Save as .ltlog…",
                    "Save a complete file’s recorded channels and marks in a new .ltlog. Finish live recording and reopen the capture first.",
                );
                button(ui, Export, icon::SAVE, "Export CSV…", "Save timestamped samples");
            });
        }
        if matches!(tab, Tab::Recording | Tab::Live) {
            group(ui, "Live data", |ui| {
                button(
                    ui,
                    Sources,
                    icon::SYNC,
                    &format!("Live sources  ({})", self.live.sources.len()),
                    "Connect or disconnect LTN publishers",
                );
                button(
                    ui,
                    Record,
                    icon::SAVE,
                    if self.live.rec.is_some() {
                        "Stop recording"
                    } else if self.live.armed() {
                        "Disarm trigger"
                    } else {
                        "Record…"
                    },
                    "Capture selected channels in a new file",
                );
                if tab == Tab::Live {
                    button(ui, Live, icon::REFRESH, "Follow live", "Follow the latest measurements");
                }
            });
        }
        if matches!(tab, Tab::Recording | Tab::Analysis) {
            group(ui, "Analysis", |ui| {
                button(ui, Compare, icon::DIFF, "Compare…", "Overlay another recording");
                button(ui, Calculate, icon::CALC, "Calculate…", "Calculate recorded and live channels");
                if tab == Tab::Analysis {
                    button(ui, Power, icon::CHART, "Power estimate…", "Estimate power and torque from a fixed-gear recording");
                }
            });
        }
        group(ui, "Views", |ui| {
            button(ui, Display(View::Timeline), icon::CHART, "Timeline", "See signals over time");
            button(ui, Display(View::Map), icon::GRID, "Map coverage", "See time and error by map cell");
            button(ui, Display(View::Scatter), icon::TABLE, "XY scatter", "Plot the first two selected channels");
            button(ui, Display(View::Stats), icon::LIST, "Statistics", "Inspect values and time distributions");
            button(ui, Display(View::Gauges), icon::HISTORY, "Gauges", "Pin live or replay measurements and save gauge layouts");
        });
        if tab != Tab::Recording {
            group(ui, "Navigation", |ui| {
                button(ui, Fit, icon::ZOOM_OUT, "Fit time", "Fit the recording");
                button(ui, Mark, icon::ADD, "Add mark", "Mark the current time (F9)");
                button(ui, Marks, icon::HISTORY, "Show marks", "Navigate by events");
                button(ui, Details, icon::INFO, "Details", "View session information and import notes");
            });
        }
        if matches!(tab, Tab::View | Tab::Recording) {
            group(ui, "Settings", |ui| {
                button(ui, Preferences, icon::SETTINGS, "Preferences", "Theme and text size");
            });
        }
    }

    pub fn ribbon(&mut self, ui: &mut Ui) -> bool {
        let ctx = ui.ctx().clone();
        let title = if self.log.name.is_empty() { "Llandow Analyser".into() } else { format!("{}  —  Llandow Analyser", self.log.name) };
        let mut notes = vec![];
        if self.link.is_some() {
            notes.push(("Editor linked".to_string(), false));
        }
        if self.live.rec.is_some() {
            notes.push(("Recording".to_string(), true));
        } else if self.live.armed() {
            notes.push(("Trigger armed".to_string(), true));
        }
        let mut action = None;
        let mut tab = self.chrome.tab;
        let mut collapsed = self.chrome.collapsed;
        let mut file = self.chrome.file;
        ribbon::chrome(ui, |ui| {
            ribbon::title_bar(ui, &title, &notes, |ui, _, _| {
                if !file {
                    for (cmd, ico, name, tip) in [
                        (Command::Open, icon::OPEN, "Quick open", "Open a recording (Ctrl+O)"),
                        (Command::Sources, icon::SYNC, "Quick connect", "Manage LTN sources"),
                        (Command::Mark, icon::ADD, "Quick mark", "Add a mark (F9)"),
                        (Command::Preferences, icon::SETTINGS, "Quick preferences", "Theme and text size"),
                    ] {
                        if quick(ui, ico, name, tip, self.allowed(cmd)) {
                            action = Some(cmd);
                        }
                    }
                }
            });
            if !file {
                file = ribbon::show(
                    ui,
                    &mut tab,
                    &mut collapsed,
                    &[(Tab::Recording, "Recording"), (Tab::Live, "Live data"), (Tab::Analysis, "Analysis"), (Tab::View, "View")],
                    true,
                    |ui, selected| self.commands(ui, selected, &mut action),
                );
            }
        });
        self.chrome.tab = tab;
        self.chrome.collapsed = collapsed;
        let file_drawn = file;
        if file {
            use Command::*;
            action = ribbon::backstage(
                ui,
                &mut file,
                [
                    (icon::BACK, "Back", None),
                    (icon::OPEN, "Open log…", Some(Open)),
                    (icon::IMPORT, "Import settings…", Some(Import)),
                    (icon::SAVE, "Save as .ltlog…", Some(SaveNative)),
                    (icon::SAVE, "Export CSV…", Some(Export)),
                    (icon::SYNC, "Live sources…", Some(Sources)),
                    (icon::CHART, "Try example data", Some(Example)),
                    (icon::SETTINGS, "Preferences", Some(Preferences)),
                    (icon::EXIT, "Exit", Some(Exit)),
                ],
                |c| self.allowed(*c),
                |ui| {
                    ribbon::backstage_info(ui, &title, &notes);
                    ui.label(&self.status);
                    if !self.log.channels.is_empty() {
                        ui.label(format!(
                            "{} channels   ·   {} marks   ·   {:.2} s",
                            self.log.channels.len(),
                            self.log.marks.len(),
                            self.end()
                        ));
                        if ui.button("Session details").clicked() {
                            return Some(Details);
                        }
                    }
                    None
                },
            );
        }
        self.chrome.file = file;
        if let Some(c) = action {
            self.execute(&ctx, c);
        }
        self.appearance_window(&ctx);
        file_drawn
    }
}
