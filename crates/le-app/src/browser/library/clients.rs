//! Library-local client directory. A project's link is a stable UUID. Its
//! job name, number and historical receipts are never rewritten on rename.
use super::*;
use le_core::project::{Project, fsio};
use std::collections::BTreeMap;
use std::path::Path;

const FILE: &str = ".llandow-clients.json";
const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Directory {
    root: PathBuf,
    pub(super) names: BTreeMap<String, String>,
    pub(super) error: Option<String>,
    selected: String,
    name: String,
    replace: bool,
}

fn read(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let bytes = match fsio::read_confined(root, &root.join(FILE), LIMIT) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("Could not open the client directory. {e}")),
    };
    let names: BTreeMap<String, String> = serde_json::from_slice(&bytes).map_err(|e| format!("Invalid client directory. {e}"))?;
    if names.iter().any(|(id, name)| uuid::Uuid::parse_str(id).is_err() || name.trim().is_empty()) {
        return Err("The client directory contains an invalid ID or empty name.".into());
    }
    Ok(names)
}

impl Directory {
    pub(super) fn open(root: PathBuf) -> Self {
        let mut dir = Self { root, ..Default::default() };
        dir.refresh();
        dir
    }

    pub(super) fn refresh(&mut self) {
        if self.root.as_os_str().is_empty() {
            return;
        }
        match read(&self.root) {
            Ok(names) => {
                self.names = names;
                self.error = None;
                if !self.names.contains_key(&self.selected) {
                    self.selected.clear();
                }
            }
            Err(e) => {
                self.names.clear();
                self.error = Some(e);
            }
        }
        self.replace = false;
    }

    fn save(&mut self, new: bool) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().any(char::is_control) || name.chars().count() > 160 {
            return Err("Enter a client name of up to 160 characters.".into());
        }
        let lock = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(".llandow-clients.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|e| format!("The client directory is busy. {e}"))?;
        if read(&self.root)? != self.names {
            return Err("The directory changed. Refresh clients before continuing.".into());
        }
        let id = if new { uuid::Uuid::new_v4().to_string() } else { self.selected.clone() };
        if !new && !self.names.contains_key(&id) {
            return Err("Choose a client first.".into());
        }
        let mut names = self.names.clone();
        names.insert(id.clone(), name.to_owned());
        let bytes = serde_json::to_vec_pretty(&names).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("Client directory too large.".into());
        }
        fsio::atomic_write(&self.root.join(FILE), &bytes).map_err(|e| e.to_string())?;
        self.names = names;
        self.selected = id;
        self.name.clear();
        self.replace = false;
        Ok(())
    }
}

fn assign(projects: Vec<(PathBuf, String)>, id: Option<&str>, replace: bool, progress: &Progress) -> Result<Vec<String>, String> {
    let mut report = Vec::new();
    for (i, (path, expected)) in projects.into_iter().enumerate() {
        if progress.step(i).is_err() {
            report.push("Stopped. Remaining links were left unchanged.".into());
            break;
        }
        let update = || -> Result<&str, String> {
            let mut p = Project::open(&path).map_err(|e| e.to_string())?;
            if p.manifest().project_id != expected || !p.is_writable() {
                return Err("Project was replaced or is read-only.".into());
            }
            if p.client_record_id() == id {
                return Ok("Link unchanged");
            }
            if p.client_record_id().is_some() && !replace {
                return Err("A different client is linked.".into());
            }
            p.link_client_record(id).map_err(|e| e.to_string())?;
            Ok(if id.is_some() { "Client linked" } else { "Client unlinked" })
        };
        let status = update().map(str::to_owned).unwrap_or_else(|e| format!("Skipped · {e}"));
        report.push(format!("{} · {status}", path.display()));
    }
    Ok(report)
}

impl Library {
    pub(super) fn client_tools(&mut self, ui: &mut egui::Ui, paths: &[PathBuf]) {
        // Open projects can span several libraries. There is no shared directory.
        if self.clients.root.as_os_str().is_empty() {
            return;
        }
        ui.collapsing("Client directory…", |ui| {
            let dir = &mut self.clients;
            if ui.small_button("Refresh clients").clicked() {
                dir.refresh();
            }
            if let Some(error) = &dir.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return;
            }
            let label = |id: &str, name: &str| format!("{name} · {id}");
            let choice = dir.names.get(&dir.selected).map_or_else(|| "Choose client".into(), |n| label(&dir.selected, n));
            egui::ComboBox::from_id_salt("library-client").selected_text(choice).show_ui(ui, |ui| {
                for (id, name) in &dir.names {
                    if ui.selectable_value(&mut dir.selected, id.clone(), label(id, name)).changed() {
                        dir.replace = false;
                    }
                }
            });
            let selected = dir.names.contains_key(&dir.selected);
            ui.horizontal_wrapped(|ui| {
                field(ui, "Name", &mut dir.name, 180.);
                let named = !dir.name.trim().is_empty();
                let new = dialog::secondary(ui, "Create client", named).clicked();
                let rename = dialog::secondary(ui, "Rename selected", named && selected).clicked();
                if (new || rename)
                    && let Err(e) = dir.save(new)
                {
                    self.problem = Some(e);
                }
            });
            ui.weak("Renaming applies to this library. Links leave project text, job numbers and previous exports unchanged.");
            ui.checkbox(&mut dir.replace, "Allow replacing or removing existing links");
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                if dialog::primary(ui, &format!("Link {} projects", paths.len()), !paths.is_empty() && selected).clicked() {
                    action = Some(Some(dir.selected.clone()));
                }
                if dialog::secondary(ui, "Unlink selected projects", !paths.is_empty() && dir.replace).clicked() {
                    action = Some(None);
                }
            });
            if let Some(id) = action {
                let projects: Vec<_> = paths
                    .iter()
                    .filter_map(|path| self.hits.iter().find(|h| h.path == *path).map(|h| (path.clone(), h.project_id.clone())))
                    .collect();
                let replace = std::mem::take(&mut dir.replace);
                let root = dir.root.clone();
                let names = dir.names.clone();
                self.start(ui.ctx(), "Saving client links", projects.len(), move |progress| {
                    if read(&root)? != names {
                        return Err("Client directory changed. Refresh before linking.".into());
                    }
                    assign(projects, id.as_deref(), replace, progress).map(Outcome::Updated)
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use le_core::index::keys;
    use le_core::project::receipts::ExportDone;

    #[test]
    fn linked_projects_follow_one_record_without_rewriting_historical_job_identity() {
        let dir = TempDir::new("linked-clients");
        let mut library = Directory::open(dir.0.clone());
        library.name = "Jones".into();
        library.save(true).unwrap();
        let other = library.selected.clone();
        library.name = "Jones".into();
        library.save(true).unwrap();
        let id = library.selected.clone();
        assert_ne!(other, id);
        let mut stale = Directory::open(dir.0.clone());
        let projects: Vec<_> = ["A", "B"]
            .into_iter()
            .map(|name| {
                let path = dir.0.join(format!("{name}.ltproj"));
                let p = Project::create(&path, name, vec![1; 16]).unwrap();
                (path, p.manifest().project_id.clone())
            })
            .collect();
        assign(projects.clone(), Some(&id), false, &Progress::default()).unwrap();
        let mut p = Project::open(&projects[0].0).unwrap();
        p.set_property(keys::CLIENT_NUMBER, "Job 22").unwrap();
        std::fs::write(dir.0.join("saved.bin"), [1; 16]).unwrap();
        let receipt = p
            .record_export(ExportDone {
                file: &dir.0.join("saved.bin"),
                format: "Binary",
                base_address: 0,
                element: 0,
                image: &[1; 16],
                confirmed: true,
                user: "Test",
                checksum_methods: &[],
            })
            .unwrap();
        p.set_property(keys::CLIENT_NUMBER, "Replacement").unwrap();
        library.name = "Renamed".into();
        library.save(false).unwrap();
        stale.name = "Overwrite".into();
        assert!(stale.save(true).is_err());
        let names = read(&dir.0).unwrap();
        assert_eq!(names[&other], "Jones");
        for (path, _) in &projects {
            let p = Project::open_read_only(path).unwrap();
            assert_eq!(names[p.client_record_id().unwrap()], "Renamed");
        }
        let job = receipt.job;
        assert_eq!(job.client_id, id);
        assert_eq!(job.number, "Job 22");
        assert_eq!(p.receipts().unwrap()[0].job, job);
    }
}
