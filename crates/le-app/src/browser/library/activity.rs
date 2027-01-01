//! A local timeline, one record per saved version or export receipt.
//! Batch sidecars are optional and scoped to the filtered project IDs.
use super::*;
use le_core::csv_text::quoted;
use le_core::index::keys;
use le_core::project::{Project, fsio, receipts::Receipt};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Clone)]
struct JobInfo {
    id: String,
    name: String,
    client_id: String,
    client: String,
    number: String,
    path: PathBuf,
    elements: BTreeMap<String, String>,
}

impl JobInfo {
    fn read(p: &Project) -> Self {
        let m = p.manifest();
        Self {
            id: m.project_id.clone(),
            name: m.name.clone(),
            path: p.root().to_path_buf(),
            client_id: p.client_record_id().unwrap_or_default().to_owned(),
            client: m.properties.get(keys::CLIENT_NAME).cloned().unwrap_or_default(),
            number: m.properties.get(keys::CLIENT_NUMBER).cloned().unwrap_or_default(),
            elements: m.elements.iter().map(|e| (e.element_id.clone(), e.name.clone())).collect(),
        }
    }
}

#[derive(Clone)]
struct Entry {
    job: Arc<JobInfo>,
    date: String,
    version: String,
    version_id: String,
    receipt: Option<Arc<Receipt>>,
    selected: bool,
    current_client: String,
}

impl Entry {
    fn kind(&self) -> &'static str {
        if self.receipt.is_some() { "Export" } else { "Save" }
    }
    fn memory(&self) -> &str {
        let Some(r) = &self.receipt else { return "All memories" };
        self.job.elements.get(&r.element_id).map_or(r.element_id.as_str(), String::as_str)
    }
    fn summary(&self) -> String {
        let mut title =
            format!("{} · {} · {} · {} · {} · {}", self.date, self.kind(), self.job.client, self.job.number, self.job.name, self.version);
        if !self.job.client_id.is_empty() {
            title.push_str(&format!(" · {} [{}]", self.current_client, self.job.client_id));
        }
        if let Some(r) = &self.receipt {
            title.push_str(&format!(" · {} · {} · {}", self.memory(), r.checksums, r.file));
        }
        title
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    Both,
    Saves,
    Exports,
}

#[derive(Default)]
struct Filter {
    text: String,
    client: String,
    job: String,
    from: String,
    through: String,
    scope: Scope,
}

fn valid_date(date: &str) -> bool {
    if date.is_empty() {
        return true;
    }
    if date.len() != 10 || !date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) {
        return false;
    }
    let year = date[..4].parse::<u32>().unwrap_or(0);
    let month = date[5..7].parse::<u32>().unwrap_or(0);
    let day = date[8..].parse::<u32>().unwrap_or(0);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let end = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    year != 0 && day > 0 && day <= end
}

impl Filter {
    fn visible(&self, rows: &[Entry]) -> Result<Vec<usize>, String> {
        let (start, end) = (self.from.trim(), self.through.trim());
        if !valid_date(start) || !valid_date(end) || !end.is_empty() && start > end {
            return Err("Use a valid inclusive date range in YYYY-MM-DD format.".into());
        }
        let client = self.client.trim().to_lowercase();
        let job = self.job.trim().to_lowercase();
        let query = self.text.trim().to_lowercase();
        Ok(rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let date = row.date.get(..10).unwrap_or_default();
                let matches = (self.scope != Scope::Saves || row.receipt.is_none())
                    && (self.scope != Scope::Exports || row.receipt.is_some())
                    && (start.is_empty() || date >= start)
                    && (end.is_empty() || !date.is_empty() && date <= end)
                    && (client.is_empty()
                        || row.job.client.to_lowercase().contains(&client)
                        || row.current_client.to_lowercase().contains(&client)
                        || row.job.client_id.to_lowercase().contains(&client))
                    && (job.is_empty() || row.job.number.to_lowercase().contains(&job))
                    && (query.is_empty() || row.summary().to_lowercase().contains(&query));
                matches.then_some(i)
            })
            .collect())
    }
}

#[derive(Default)]
pub(super) struct Activity {
    rows: Vec<Entry>,
    warnings: Vec<String>,
    duplicates: usize,
    folder: Option<PathBuf>,
    filter: Filter,
    pub(super) output: Option<String>,
}

impl Activity {
    fn collect(paths: Vec<PathBuf>, folder: Option<PathBuf>, progress: &Progress) -> Result<Self, String> {
        let mut page = Self { folder, ..Default::default() };
        let mut projects = BTreeMap::new();
        let mut versions = BTreeSet::new();
        let mut receipts = BTreeMap::new();
        let total = paths.len();
        for (i, path) in paths.into_iter().enumerate() {
            progress.step(i)?;
            let p = match Project::open_read_only(&path) {
                Ok(p) => p,
                Err(e) => {
                    page.warnings.push(format!("{} · {e}", path.display()));
                    continue;
                }
            };
            let job = Arc::new(JobInfo::read(&p));
            projects.entry(job.id.clone()).or_insert_with(|| job.clone());
            for version in &p.versions().versions {
                if !versions.insert((job.id.clone(), version.version_id.clone())) {
                    continue;
                }
                page.rows.push(Entry {
                    job: job.clone(),
                    date: version.created_at.clone(),
                    version_id: version.version_id.clone(),
                    version: version.name.clone(),
                    receipt: None,
                    selected: false,
                    current_client: String::new(),
                });
            }
            match p.receipts() {
                Ok(list) => {
                    for receipt in list {
                        page.receipt(&mut receipts, &job, receipt);
                    }
                }
                Err(e) => page.warnings.push(format!("{} · receipts · {e}", path.display())),
            }
        }
        if let Some(folder) = page.folder.clone() {
            for item in fs::read_dir(&folder).map_err(|e| e.to_string())? {
                progress.step(total)?;
                let item = item.map_err(|e| e.to_string())?;
                if !item.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".receipt.json")
                    || !item.file_type().is_ok_and(|f| f.is_file())
                {
                    continue;
                }
                let path = item.path();
                let load = || -> Result<(String, Receipt), String> {
                    let raw = fsio::read_confined(&folder, &path, 4 * 1024 * 1024).map_err(|e| e.to_string())?;
                    let doc: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
                    let id = doc["projectId"].as_str().ok_or("No project ID.")?.to_owned();
                    Ok((id, serde_json::from_value(doc).map_err(|e| format!("This editor cannot read the receipt. {e}"))?))
                };
                match load() {
                    Ok((id, receipt)) => {
                        if let Some(job) = projects.get(&id) {
                            page.receipt(&mut receipts, job, receipt);
                        }
                    }
                    Err(e) => page.warnings.push(format!("{} · {e}", path.display())),
                }
            }
        }
        page.rows.sort_by(|a, b| b.date.cmp(&a.date).then(a.job.name.cmp(&b.job.name)).then(a.kind().cmp(b.kind())));
        Ok(page)
    }

    fn receipt(&mut self, seen: &mut BTreeMap<String, Arc<Receipt>>, job: &Arc<JobInfo>, r: Receipt) {
        if r.receipt_id.trim().is_empty() {
            self.warnings.push(format!("{} · A receipt lacks an ID.", job.name));
            return;
        }
        if let Some(previous) = seen.get(&r.receipt_id) {
            self.duplicates += 1;
            if **previous != r {
                self.warnings.push(format!("Conflicting copies of receipt {} · first copy shown.", r.receipt_id));
            }
            return;
        }
        let r = Arc::new(r);
        seen.insert(r.receipt_id.clone(), r.clone());
        let job = Arc::new(JobInfo {
            name: r.job.project_name.clone(),
            client_id: r.job.client_id.clone(),
            client: r.job.client_name.clone(),
            number: r.job.number.clone(),
            ..(**job).clone()
        });
        self.rows.push(Entry {
            job,
            current_client: String::new(),
            date: r.at.clone(),
            version_id: r.version_id.clone(),
            version: r.version_name.clone(),
            receipt: Some(r),
            selected: false,
        });
    }
}

fn save_csv(rows: &[Entry], path: &Path, progress: &Progress) -> Result<String, String> {
    if rows.is_empty() {
        return Err("Select at least one visible activity row.".into());
    }
    let parent = path.parent().ok_or("Choose a CSV destination.")?.canonicalize().map_err(|e| e.to_string())?;
    if parent.ancestors().any(|d| d.extension().is_some_and(|x| x.eq_ignore_ascii_case("ltproj"))) {
        return Err("Choose an output folder outside project directories.".into());
    }
    let file = File::create_new(path).map_err(|e| format!("Choose an unused CSV name. {e}"))?;
    let write = move || -> Result<(), String> {
        let mut out = BufWriter::new(file);
        writeln!(out,"UTC,Activity,Client,Job,Project,Version,Memory,Format,Checksums,Output,User,Unsaved edits,Image SHA-256,File SHA-256,Project ID,Version ID,Receipt ID,Source project,Client ID,Current client,Job fields").map_err(|e|e.to_string())?;
        for (i, r) in rows.iter().enumerate() {
            progress.step(i)?;
            let mut cells = vec![r.date.as_str(), r.kind(), &r.job.client, &r.job.number, &r.job.name, &r.version, r.memory()];
            if let Some(e) = &r.receipt {
                cells.extend([
                    e.format.as_str(),
                    &e.checksums,
                    &e.file,
                    &e.user,
                    if e.unsaved_edits { "yes" } else { "no" },
                    &e.image_sha256,
                    &e.file_sha256,
                ]);
            } else {
                cells.extend([""; 7]);
            }
            let source = r.job.path.to_string_lossy();
            cells.extend([
                r.job.id.as_str(),
                r.version_id.as_str(),
                r.receipt.as_ref().map_or("", |e| e.receipt_id.as_str()),
                source.as_ref(),
                r.job.client_id.as_str(),
                r.current_client.as_str(),
                if r.receipt.is_some() { "at export" } else { "current" },
            ]);
            writeln!(out, "{}", cells.iter().map(|cell| quoted(cell)).collect::<Vec<_>>().join(",")).map_err(|e| e.to_string())?;
        }
        out.flush().and_then(|_| out.get_ref().sync_all()).map_err(|e| e.to_string())
    };
    if let Err(e) = write() {
        if let Err(why) = fs::remove_file(path) {
            return Err(format!("{e} Could not remove incomplete CSV. {why}"));
        }
        return Err(e);
    }
    Ok(format!("Saved {} rows · {}", rows.len(), path.display()))
}

impl Library {
    pub(super) fn load_activity(&mut self, ctx: &egui::Context, folder: Option<PathBuf>) {
        let paths = self.paths.clone();
        self.clients.refresh();
        let names = self.clients.names.clone();
        let error = self.clients.error.clone();
        self.start(ctx, "Reading job activity", paths.len(), move |progress| {
            let mut page = Activity::collect(paths, folder, progress)?;
            if let Some(error) = error {
                page.warnings.push(error);
            }
            for row in &mut page.rows {
                if let Some(name) = names.get(&row.job.client_id) {
                    row.current_client = name.clone();
                }
            }
            Ok(Outcome::Activity(page))
        });
    }
    pub(super) fn activity_ui(&mut self, ui: &mut egui::Ui) {
        let mut back = false;
        let mut reload = None;
        ui.horizontal_wrapped(|ui| {
            back = dialog::secondary(ui, "Back", true).clicked();
            ui.heading("Job activity");
            if ui.button("Projects only").clicked() {
                reload = Some(None);
            }
            if ui.button("Include batch receipts…").clicked()
                && let Some(folder) = rfd::FileDialog::new().set_title("Select folder containing batch receipts").pick_folder()
            {
                reload = Some(Some(folder));
            }
        });
        if back {
            self.activity = None;
            self.problem = None;
            return;
        }
        if let Some(folder) = reload {
            self.load_activity(ui.ctx(), folder);
            return;
        }
        let Some(page) = self.activity.as_mut() else { return };
        ui.weak("Search by client name or stable ID. Exports retain job fields as recorded. Dates are UTC.");
        if let Some(path) = &page.folder {
            ui.label(format!("Additional receipts · {}", path.display()));
        }
        if !page.warnings.is_empty() {
            ui.collapsing(format!("{} warnings", page.warnings.len()), |ui| lines(ui, &page.warnings));
        }
        ui.horizontal_wrapped(|ui| {
            field(ui, "Client", &mut page.filter.client, 110.);
            field(ui, "Job", &mut page.filter.job, 95.);
            field(ui, "Search", &mut page.filter.text, 175.);
            for (scope, text) in [(Scope::Both, "All"), (Scope::Saves, "Saves"), (Scope::Exports, "Exports")] {
                ui.selectable_value(&mut page.filter.scope, scope, text);
            }
        });
        ui.horizontal_wrapped(|ui| {
            field(ui, "From", &mut page.filter.from, 100.);
            field(ui, "Through", &mut page.filter.through, 100.);
            ui.weak("YYYY-MM-DD");
            if ui.small_button("Clear filters").clicked() {
                page.filter = Filter::default();
            }
        });
        let visible = match page.filter.visible(&page.rows) {
            Ok(rows) => rows,
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return;
            }
        };
        let exports = visible.iter().filter(|&&i| page.rows[i].receipt.is_some()).count();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} saves · {exports} exports · {} duplicate receipts skipped", visible.len() - exports, page.duplicates));
            for (title, selected) in [("Select visible", true), ("Clear visible", false)] {
                if ui.small_button(title).clicked() {
                    for &i in &visible {
                        page.rows[i].selected = selected;
                    }
                }
            }
        });
        egui::ScrollArea::vertical().id_salt("activity-rows").max_height(340.).auto_shrink([false, true]).show_rows(
            ui,
            26.,
            visible.len(),
            |ui, range| {
                for j in range {
                    let i = visible[j];
                    let row = &mut page.rows[i];
                    let label = row.summary();
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut row.selected, "").on_hover_text(format!("Select {label}"));
                            ui.add(egui::Label::new(&label).truncate()).on_hover_text(format!("{label}\n{}", row.job.path.display()));
                        });
                    });
                }
            },
        );
        let selected = visible.into_iter().filter(|&i| page.rows[i].selected).collect::<Vec<_>>();
        if let Some(text) = &page.output {
            ui.label(text);
        }
        if dialog::primary(ui, &format!("Export {} visible selected rows…", selected.len()), !selected.is_empty()).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title("Save job activity")
                .add_filter("CSV", &["csv"])
                .set_file_name("Job activity.csv")
                .save_file()
        {
            let rows = selected.into_iter().map(|i| page.rows[i].clone()).collect::<Vec<_>>();
            self.start(ui.ctx(), "Writing selected activity", rows.len(), move |progress| {
                save_csv(&rows, &path, progress).map(Outcome::Csv)
            });
        }
    }
}

#[cfg(test)]
mod tests;
