//! Native file selection, import settings and background loading.
use crate::{App, Log, egui};
use le_log_import::{Layout, Options, Preview, TimeUnit};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
};

pub(crate) struct Picker {
    path: PathBuf,
    compare: bool,
    opts: Options,
    profile: String,
    preview: Result<Preview, String>,
    note: String,
}

fn ext(path: &Path, expected: &str) -> bool {
    path.extension().is_some_and(|s| s.eq_ignore_ascii_case(expected))
}

pub(crate) struct Recording {
    path: PathBuf,
    channels: usize,
    pub(crate) project: Option<String>,
}

pub(crate) enum Pending {
    Open { job: JoinHandle<Result<Log, String>>, path: PathBuf, compare: bool, project: Option<String> },
    Save(JoinHandle<Result<PathBuf, String>>),
}

impl Pending {
    fn finished(&self) -> bool {
        match self {
            Self::Open { job, .. } => job.is_finished(),
            Self::Save(job) => job.is_finished(),
        }
    }
}

impl App {
    pub(crate) fn open(&mut self, path: PathBuf, sidecars: Option<Vec<PathBuf>>, compare: bool, opts: Options) {
        self.read_file(path, compare, None, move |path| le_analyser::read_recording(path, sidecars.as_deref(), &opts));
    }

    pub(crate) fn open_project_log(&mut self, path: PathBuf, sha256: String, label: String) {
        self.read_file(path, false, Some(label), move |path| le_telemetry::native::load_verified(path, &sha256));
    }

    fn read_file(
        &mut self,
        path: PathBuf,
        compare: bool,
        project: Option<String>,
        load: impl FnOnce(&Path) -> Result<Log, String> + Send + 'static,
    ) {
        if self.pending.is_some() {
            self.status = "A recording is already being opened or saved".into();
            return;
        }
        if !compare && !self.live.sources.is_empty() {
            self.status = "Disconnect live sources before replacing this session".into();
            return;
        }
        let input = path.clone();
        match std::thread::Builder::new().name("recording-import".into()).spawn(move || load(&input)) {
            Ok(job) => {
                self.status = format!("Opening {}…", path.file_name().unwrap_or_default().to_string_lossy());
                self.pending = Some(Pending::Open { job, path, compare, project });
            }
            Err(err) => self.status = format!("Could not start import · {err}"),
        }
    }

    pub(crate) fn poll_files(&mut self) {
        if !self.pending.as_ref().is_some_and(Pending::finished) {
            return;
        }
        let (result, path, compare, project) = match self.pending.take().unwrap() {
            Pending::Save(job) => {
                self.status = match job.join().unwrap_or_else(|_| Err("The save worker stopped unexpectedly".into())) {
                    Ok(path) => format!("Saved native log · {}", path.display()),
                    Err(error) => format!("Save failed · {error}"),
                };
                return;
            }
            Pending::Open { job, path, compare, project } => {
                (job.join().unwrap_or_else(|_| Err("The import worker stopped unexpectedly".into())), path, compare, project)
            }
        };
        match result {
            Ok(log) if compare => {
                self.offset = 0.;
                self.status = format!("Comparing with {}  ·  {} channels", log.name, log.channels.len());
                if !log.warnings.is_empty() {
                    self.status.push_str(&format!("  ·  {}", log.warnings.join("  ·  ")))
                }
                self.clear_compare();
                self.compare = Some(log);
            }
            Ok(log) => {
                let channels = log.channels.len();
                self.replace(log);
                self.recording = Some(Recording { path, channels, project });
            }
            Err(error) => self.status = format!("Import failed · {error}"),
        }
    }

    pub(crate) fn can_save_native(&self) -> bool {
        self.pending.is_none() && self.recording.is_some() && self.live.sources.is_empty() && le_analyser::check_complete(&self.log).is_ok()
    }

    pub(crate) fn save_native(&mut self) {
        let Some(recording) = self.recording.as_ref().filter(|_| self.can_save_native()) else { return };
        let stem = recording.path.file_stem().unwrap_or_default().to_string_lossy();
        let suffix = if ext(&recording.path, "ltlog") { " copy" } else { "" };
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Save a new Llandow log")
            .add_filter("Llandow log", &["ltlog"])
            .set_file_name(format!("{stem}{suffix}.ltlog"))
            .save_file()
        else {
            return;
        };
        if !ext(&path, "ltlog") {
            path = path.with_added_extension("ltlog");
        }
        self.start_save(path);
    }

    fn start_save(&mut self, path: PathBuf) {
        let Some(recording) = self.recording.as_ref().filter(|_| self.can_save_native()) else { return };
        let log = Arc::clone(&self.log);
        let count = recording.channels;
        let worker = std::thread::Builder::new().name("native-log-save".into()).spawn(move || {
            write_native(&path, &log, count)?;
            Ok(path)
        });
        match worker {
            Ok(job) => {
                self.status = "Saving original channels and marks…".into();
                self.pending = Some(Pending::Save(job));
            }
            Err(error) => self.status = format!("Could not start save · {error}"),
        }
    }

    pub(crate) fn pick(&mut self, compare: bool, wizard: bool) {
        if self.pending.is_some() || (!compare && !self.live.sources.is_empty()) {
            self.status = "Finish importing or disconnect live sources first".into();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title(if compare { "Choose a comparison recording" } else { "Open a recording" })
            .add_filter(
                "Recordings",
                &["csv", "tsv", "log", "txt", "msl", "maxxlog", "MaxxECU-log", "ltlog", "ltcapture", "mlg", "mdf", "mf4"],
            )
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let opts = Options::default();
        if wizard && !["ltlog", "ltcapture", "mlg", "mdf", "mf4"].iter().any(|suffix| ext(&path, suffix)) {
            let preview = le_log_import::preview(&path, &opts);
            self.picker = Some(Picker { path, compare, opts, profile: String::new(), preview, note: String::new() });
        } else {
            self.open(path, None, compare, opts);
        }
    }

    pub(crate) fn import_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut p) = self.picker.take() else {
            return;
        };
        let mut show = true;
        let mut cancel = false;
        let mut apply = false;
        egui::Window::new("Import a delimited recording")
            .collapsible(false)
            .open(&mut show)
            .default_width(660.)
            .default_height(500.)
            .default_pos((ctx.content_rect().center() - egui::vec2(330., 240.)).max(egui::pos2(12., 12.)))
            .vscroll(true)
            .show(ctx, |ui| {
                // Keep the action visible even when the preview needs to scroll.
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(
                            p.preview.is_ok() && self.pending.is_none(),
                            egui::Button::new(if p.compare { "Compare" } else { "Import" }),
                        )
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                    ui.separator();
                    let name = p.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.add(egui::Label::new(egui::RichText::new(name.as_ref()).strong()).truncate()).on_hover_text(name);
                });
                ui.separator();
                let before = p.opts.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.menu_button("Load profile", |ui| {
                        let mut names: Vec<_> = self.prefs.profiles.keys().collect();
                        names.sort();
                        if names.is_empty() {
                            ui.weak("No saved profiles");
                        }
                        for name in names {
                            if ui.button(name).clicked() {
                                p.opts = self.prefs.profiles[name].clone();
                                p.profile = name.clone();
                                p.note.clear();
                                ui.close();
                            }
                        }
                    });
                    ui.add(egui::TextEdit::singleline(&mut p.profile).hint_text("Profile name").desired_width(190.).char_limit(128));
                    let name = p.profile.trim();
                    let label = if self.prefs.profiles.contains_key(name) { "Update profile" } else { "Save profile" };
                    if ui.add_enabled(!name.is_empty() && p.preview.is_ok(), egui::Button::new(label)).clicked() {
                        self.prefs.profiles.insert(name.into(), p.opts.clone());
                        p.note = match self.prefs.save() {
                            Ok(()) => format!("Saved {name}"),
                            Err(e) => format!("Could not save · {e}"),
                        };
                    }
                    if ui.button("Reset").clicked() {
                        p.opts = Options::default();
                        p.note.clear();
                        p.profile.clear()
                    }
                });
                if !p.note.is_empty() {
                    ui.weak(&p.note);
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    select(
                        ui,
                        "Separator",
                        &mut p.opts.delimiter,
                        &[(None, "Auto"), (Some(b','), "Comma"), (Some(b';'), "Semicolon"), (Some(b'\t'), "Tab"), (Some(b'|'), "Pipe")],
                    );
                    select(ui, "Decimal", &mut p.opts.decimal_comma, &[(None, "Auto"), (Some(false), "Point"), (Some(true), "Comma")]);
                    select(ui, "Rows", &mut p.opts.layout, &[(Layout::Auto, "Auto"), (Layout::Wide, "Wide"), (Layout::Long, "Long")]);
                });
                ui.horizontal_wrapped(|ui| {
                    index(ui, "Header row", &mut p.opts.header_row);
                    index(ui, "Time column", &mut p.opts.time_column);
                    select(
                        ui,
                        "Time unit",
                        &mut p.opts.time_unit,
                        &[
                            (TimeUnit::Auto, "Auto"),
                            (TimeUnit::Seconds, "Seconds"),
                            (TimeUnit::Milliseconds, "Milliseconds"),
                            (TimeUnit::Microseconds, "Microseconds"),
                            (TimeUnit::Nanoseconds, "Nanoseconds"),
                        ],
                    );
                });
                if p.opts.layout == Layout::Long
                    || p.opts.layout == Layout::Auto && p.preview.as_ref().is_ok_and(|v| v.layout == Layout::Long)
                {
                    ui.horizontal_wrapped(|ui| {
                        index(ui, "Channel ID", &mut p.opts.channel_column);
                        index(ui, "Value", &mut p.opts.value_column);
                        index(ui, "Unit", &mut p.opts.unit_column);
                    });
                }
                if p.opts != before {
                    p.preview = le_log_import::preview(&p.path, &p.opts);
                }
                ui.separator();
                match &p.preview {
                    Err(e) => {
                        ui.colored_label(ui.visuals().warn_fg_color, e);
                    }
                    Ok(v) => {
                        ui.strong(format!("{}  ·  {:?}  ·  {} columns", v.format, v.layout, v.headers.len()));
                        ui.label(format!(
                            "Header row {}   ·   Time in column {}   ·   {:?}   ·   {} decimal",
                            v.header_row + 1,
                            v.time_column + 1,
                            v.time_unit,
                            if v.decimal_comma { "Comma" } else { "Point" }
                        ));
                        egui::ScrollArea::both().max_height(175.).auto_shrink(false).show(ui, |ui| {
                            egui::Grid::new("data-preview").striped(true).spacing([18., 4.]).show(ui, |ui| {
                                for (i, h) in v.headers.iter().take(100).enumerate() {
                                    let label = format!("{}  {}", i + 1, short(h));
                                    if ui
                                        .selectable_label(i == v.time_column, label)
                                        .on_hover_text(format!("{h}\nUse this time column"))
                                        .clicked()
                                    {
                                        p.opts.time_column = Some(i)
                                    }
                                }
                                ui.end_row();
                                for row in &v.rows {
                                    for cell in row.iter().take(100) {
                                        ui.label(short(cell));
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        ui.weak(if v.headers.len() > 100 {
                            "Previewing the first 100 columns. Select a header to use it as time."
                        } else {
                            "Select a header to use it as the time column."
                        });
                    }
                }
                if p.preview.as_ref().is_ok_and(|v| p.opts.time_column.is_some_and(|i| v.time_column != i)) {
                    p.preview = le_log_import::preview(&p.path, &p.opts);
                }
            });
        if apply {
            self.open(p.path, None, p.compare, p.opts)
        } else if show && !cancel {
            self.picker = Some(p)
        }
    }

    pub(crate) fn export(&mut self) {
        if self.log.channels.is_empty() {
            self.status = "Open a recording before exporting".into();
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export original timestamped samples")
            .add_filter("CSV", &["csv"])
            .set_file_name("samples.csv")
            .save_file()
        else {
            return;
        };
        self.status = match export_samples(&path, &self.log) {
            Ok(()) => format!("Exported original samples to {}", path.display()),
            Err(e) => format!("Could not export · {e}"),
        }
    }
}

/// Calculated channels are appended to recorded ones. Keep annotations but
/// never reclassify a calculation as a measurement or save the live ring buffer.
fn write_native(path: &Path, log: &Log, channels: usize) -> Result<(), String> {
    use std::io::Write;
    let original;
    let log = if log.channels.len() == channels {
        log
    } else {
        let recorded = log.channels.get(..channels).ok_or("The recorded channels have changed. Reopen the recording.")?;
        original = Log {
            channels: recorded.to_vec(),
            name: log.name.clone(),
            marks: log.marks.clone(),
            gaps: log.gaps.clone(),
            start_utc: log.start_utc,
            warnings: log.warnings.clone(),
            format: log.format.clone(),
            dropped: log.dropped,
        };
        &original
    };
    le_analyser::check_complete(log)?;
    let bytes = le_telemetry::native::encode(log)?;
    let dir = path.parent().ok_or("Choose a destination for this log.")?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(&bytes).and_then(|()| file.as_file().sync_all()).map_err(|e| e.to_string())?;
    file.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            "The destination already exists. Choose a new filename.".to_owned()
        } else {
            e.error.to_string()
        }
    })?;
    Ok(())
}

fn short(s: &str) -> String {
    s.chars().take(48).collect()
}

fn select<T: Copy + PartialEq>(ui: &mut egui::Ui, label: &str, current: &mut T, items: &[(T, &str)]) {
    let shown = items.iter().find(|(v, _)| v == current).map_or("Auto", |(_, text)| *text);
    let text = ui.label(label);
    egui::ComboBox::from_id_salt(label)
        .width(94.)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for &(value, text) in items {
                ui.selectable_value(current, value, text);
            }
        })
        .response
        .labelled_by(text.id);
}

fn index(ui: &mut egui::Ui, label: &str, value: &mut Option<usize>) {
    let text = ui.label(label);
    let mut n = value.map_or(0, |i| i.saturating_add(1));
    if ui
        .add(
            egui::DragValue::new(&mut n)
                .range(0..=4096)
                .custom_formatter(|n, _| if n == 0. { "Auto".into() } else { format!("{n:.0}") })
                .custom_parser(|s| if s == "Auto" { Some(0.) } else { s.parse().ok() }),
        )
        .labelled_by(text.id)
        .on_hover_text("Enter a number starting at 1, or 0 to detect automatically")
        .changed()
    {
        *value = n.checked_sub(1)
    }
}

fn export_samples(path: &Path, log: &Log) -> Result<(), csv::Error> {
    let mut out = csv::Writer::from_path(path)?;
    out.write_record(["ElapsedSeconds", "Source", "ChannelId", "Name", "Unit", "Value", "Raw", "Text", "Quality", "StartUtcUnix"])?;
    for channel in &log.channels {
        for s in &channel.samples {
            out.serialize((
                s.t,
                &channel.source,
                &channel.id,
                &channel.name,
                &channel.unit,
                s.value,
                s.raw,
                &s.text,
                s.quality,
                log.start_utc,
            ))?;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use le_telemetry::{Channel, Quality, Sample};

    #[test]
    fn preview_columns_import_into_the_same_workspace() {
        use egui_kittest::{Harness, kittest::Queryable};
        let path = std::env::temp_dir().join(format!(
            "le-preview-{}-{}.csv",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::write(&path, "Time [ms];RPM [rpm];Load [%]\n0;950;15\n250;1250;35\n").unwrap();
        let opts = Options { time_unit: TimeUnit::Milliseconds, ..Default::default() };
        let preview = le_log_import::preview(&path, &opts);
        assert_eq!(preview.as_ref().unwrap().headers.len(), 3);
        let mut app = App::isolated(None);
        app.picker = Some(Picker { path: path.clone(), compare: false, opts, profile: String::new(), preview, note: String::new() });
        let mut h = Harness::builder()
            .with_size([1150., 780.])
            .with_context_setup(crate::ui::style)
            .build_ui_state(|ui, a: &mut App| a.draw(ui), app);
        h.run();
        #[cfg(feature = "render-tests")]
        if let Some(dir) = std::env::var_os("LT_RENDER_DIR") {
            h.render().unwrap().save(PathBuf::from(dir).join("analyser-import.png")).unwrap();
        }
        h.get_by_label("Import").click();
        // The loading spinner will keep requesting frames until poll_files runs.
        h.run_steps(3);
        for _ in 0..500 {
            h.state_mut().poll_files();
            if h.state().pending.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::fs::remove_file(path).unwrap();
        assert!(h.state().picker.is_none());
        assert_eq!(h.state().log.channels.len(), 2, "{}", h.state().status);
        assert_eq!(h.state().log.duration(), 0.25);
    }

    fn wait(app: &mut App) {
        // The limit only ends a hang: a busy machine may take long.
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < limit {
            app.poll_files();
            if app.pending.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("File operation did not finish · {}", app.status)
    }

    #[test]
    fn native_save_preserves_profile_timing_and_annotations_without_overwriting_or_including_calculations() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("recorded.csv");
        let bytes = "Time [ms];RPM [rpm];Load [%]\n0;950;15\n250;1250;35\n";
        std::fs::write(&source, bytes).unwrap();
        let mut app = App::isolated(None);
        app.example();
        assert!(!app.can_save_native());
        app.open(source.clone(), None, false, Options { time_unit: TimeUnit::Milliseconds, ..Default::default() });
        wait(&mut app);
        assert!(app.can_save_native(), "{}", app.status);
        let identity = crate::derived::recording_key(&app.log);
        app.cursor = 0.125;
        app.mark();
        let expected = Arc::clone(&app.log);
        Arc::make_mut(&mut app.log).channels.push(Channel { source: "Calculated".into(), ..Default::default() });
        let native = dir.path().join("saved.LTLOG");
        app.start_save(native.clone());
        wait(&mut app);
        assert_eq!(std::fs::read(&source).unwrap(), bytes.as_bytes());
        let restored = le_analyser::read_default(&native, Some(&[])).unwrap();
        assert_eq!(&restored, expected.as_ref());
        assert_eq!(restored.duration(), 0.25);
        assert_eq!(crate::derived::recording_key(&restored), identity);
        app.mark();
        app.start_save(native.clone());
        wait(&mut app);
        assert!(app.status.contains("already exists"), "{}", app.status);
        assert_eq!(le_analyser::read_default(&native, None).unwrap(), restored);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn linked_project_context_follows_only_the_verified_primary_recording() {
        use egui_kittest::{Harness, kittest::Queryable};
        use le_telemetry::{ToAnalyser, test_links};
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("run.csv");
        std::fs::write(&csv, "Time [ms];RPM [rpm];Load [%]\n0;950;15\n250;1250;35\n").unwrap();
        let source = le_analyser::read_default(&csv, Some(&[])).unwrap();
        let bytes = le_telemetry::native::encode(&source).unwrap();
        let path = dir.path().join("run.ltlog");
        std::fs::write(&path, &bytes).unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let label = "Project · V2 · Flash · 1234";
        let (peer, child) = test_links().unwrap();
        let mut app = App::isolated(Some(child));
        peer.send(ToAnalyser::OpenProjectLog { path: path.clone(), sha256: hash, label: label.into() }).unwrap();
        for _ in 0..500 {
            app.editor();
            if app.pending.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        wait(&mut app);
        assert_eq!(app.log.as_ref(), &source, "{}", app.status);
        let mut h = Harness::builder()
            .with_size([1150., 780.])
            .with_context_setup(crate::ui::style)
            .build_ui_state(|ui, a: &mut App| a.draw(ui), app);
        h.run();
        h.get_by_label(&format!("Tested against · {label}"));
        let app = h.state_mut();
        app.open_project_log(path.clone(), "0".repeat(64), "Wrong version".into());
        wait(app);
        assert!(app.status.contains("differs"), "{}", app.status);
        assert_eq!(app.recording.as_ref().unwrap().project.as_deref(), Some(label));
        app.open(path.clone(), None, true, Default::default());
        wait(app);
        assert_eq!(app.compare.as_ref(), Some(&source));
        assert_eq!(app.recording.as_ref().unwrap().project.as_deref(), Some(label));
        app.open(path, None, false, Default::default());
        wait(app);
        assert!(app.recording.as_ref().unwrap().project.is_none());
    }

    #[test]
    fn samples_csv_preserves_source_identity_and_independent_clocks() {
        let original = Log {
            start_utc: Some(1780000000.5),
            channels: vec![
                Channel {
                    source: "ECU".into(),
                    id: "rpm".into(),
                    name: "Engine speed, calculated".into(),
                    unit: "rpm".into(),
                    samples: vec![
                        Sample { t: 0.25, value: Some(1234.5), raw: Some(2469), ..Default::default() },
                        Sample { t: 0.5, text: Some("sensor\nunavailable".into()), quality: Quality::Error, ..Default::default() },
                    ],
                    ..Default::default()
                },
                Channel {
                    source: "Dyno".into(),
                    id: "rpm".into(),
                    name: "Engine speed".into(),
                    unit: "rpm".into(),
                    samples: vec![
                        Sample { t: 0.375, value: Some(1229.), ..Default::default() },
                        Sample { t: 0.625, quality: Quality::Unavailable, ..Default::default() },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let tmp = std::env::temp_dir().join(format!("analyser-csv-test-{}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let path = tmp.join("samples.csv");
        export_samples(&path, &original).unwrap();
        let result = le_log_import::load_bundle(&path, &[], &Options::default());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(tmp).unwrap();
        let log = result.unwrap();
        assert_eq!(log.start_utc, original.start_utc);
        assert_eq!(log.channels.len(), original.channels.len());
        for (got, want) in log.channels.iter().zip(original.channels) {
            assert_eq!(got.key(), want.key());
            assert_eq!(got.name, want.name);
            assert_eq!(got.unit, want.unit);
            assert_eq!(got.samples, want.samples);
        }
    }
}
