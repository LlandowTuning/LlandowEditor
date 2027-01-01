//! The operator's declaration is local and bound to the exact Original.
//! Only the server can supply ServerVerified evidence.
use super::*;
use le_core::checksum::EvidenceSource;
use le_core::project::fsio::{now_utc, sha256_hex};

const DECLARATION: &str = "I read this stock file directly from the ECU before any changes";
const RECORD: &str = "Compare and record ECU read";

#[derive(Default)]
pub(super) struct Form {
    original_id: String,
    path: String,
    confirmed: bool,
    problem: Option<String>,
}

impl ChecksumWindow {
    pub(super) fn stock_evidence(&mut self, ui: &mut egui::Ui, project: &Project) {
        let Some(v) = project.version(&project.versions().original_version_id) else { return };
        let Some(element) = v.elements.get(&self.element) else { return };
        if self.evidence.original_id != v.version_id {
            self.evidence = Form { original_id: v.version_id.clone(), ..Form::default() };
        }
        let current = self
            .file
            .evidence_in(&self.element, &self.first)
            .filter(|e| e.sha256 == element.sha256 && e.source.is_stock_evidence())
            .cloned();
        let title = if current.is_some() { "Original · stock evidence recorded" } else { "Original · record stock evidence" };
        egui::CollapsingHeader::new(title).id_salt("stock-evidence").show(ui, |ui| {
            ui.label(format!("Original · {} · {}", v.name,project.active_element().name));
            ui.add(egui::Label::new(egui::RichText::new(&element.sha256).monospace()).wrap()).on_hover_text("SHA-256 of the Original");
            let writable = project.is_writable() && self.root.as_deref() == Some(project.root()) && self.job.is_none();
            if let Some(e) = current {
                ui.label(format!("{} · {}", e.source.label(), e.recorded_at));
                ui.label(&e.note);
                if e.source == EvidenceSource::ReadFromEcu && dialog::secondary(ui, "Withdraw ECU read declaration", writable).clicked() {
                    self.evidence.problem = self.record_evidence(project, true).err();
                }
            } else {
                if self.file.evidence_in(&self.element, &self.first).is_some() {
                    ui.colored_label(pal().warning(), "The existing evidence does not qualify this Original.");
                }
                ui.label("Select the unmodified ECU read to compare it with the Original. This records your declaration and the matching SHA-256 locally. It does not certify factory status or upload files.");
                ui.add_enabled_ui(writable, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Browse…").clicked()
                            && let Some(path) = rfd::FileDialog::new().set_title("Choose the original ECU read").pick_file() {
                            self.evidence.path = path.to_string_lossy().into_owned();
                            self.evidence.confirmed = false;
                        }
                        let label = ui.label("ECU read");
                        if ui.add(egui::TextEdit::singleline(&mut self.evidence.path).desired_width(ui.available_width())).labelled_by(label.id).changed() {
                            self.evidence.confirmed = false;
                        }
                    });
                    ui.checkbox(&mut self.evidence.confirmed, DECLARATION);
                    if dialog::primary(ui, RECORD, self.evidence.confirmed && !self.evidence.path.trim().is_empty()).clicked() {
                        self.evidence.problem = self.record_evidence(project, false).err();
                    }
                });
            }
            if !project.is_writable() {
                ui.weak("A writable project is needed to record or withdraw evidence.");
            }
            if let Some(why) = &self.evidence.problem {
                ui.colored_label(ui.visuals().error_fg_color, why);
            }
        });
        ui.separator();
    }

    fn record_evidence(&mut self, project: &Project, withdraw: bool) -> Result<(), String> {
        let id = &project.versions().original_version_id;
        if !project.is_writable()
            || self.root.as_deref() != Some(project.root())
            || self.job.is_some()
            || self.evidence.original_id != *id
            || self.element != project.active_element().element_id
        {
            return Err("Check the project, Original and write access again.".into());
        }
        let mut file = project::checksums::load(project.root()).map_err(|e| e.to_string())?;
        if file != self.file {
            return Err("Checksum settings have changed. Reopen the project before continuing.".into());
        }
        let original = project.original(project.active_index()).ok_or("No Original is available.")?;
        let hash = sha256_hex(original);
        if !project.version(id).and_then(|v| v.elements.get(&self.element)).is_some_and(|e| e.sha256 == hash) {
            return Err("The Original does not match its recorded hash.".into());
        }
        if withdraw {
            if !file.evidence_in(&self.element, &self.first).is_some_and(|e| e.source == EvidenceSource::ReadFromEcu && e.sha256 == hash) {
                return Err("No matching ECU read declaration.".into());
            }
            file.set_evidence_in(&self.element, &self.first, None);
        } else {
            if !self.evidence.confirmed {
                return Err("Confirm how you obtained the ECU read.".into());
            }
            let path = std::path::Path::new(self.evidence.path.trim());
            let image = Project::read_image_file(path).map_err(|e| e.to_string())?;
            if image.bytes != original {
                return Err("The selected ECU read differs from the Original. No evidence was recorded.".into());
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            file.set_evidence_in(
                &self.element,
                &self.first,
                Some(OriginalEvidence {
                    sha256: hash,
                    source: EvidenceSource::ReadFromEcu,
                    recorded_at: now_utc(),
                    note: format!("Operator declaration by {} · matching ECU read {name}", crate::project::details::os_user()),
                }),
            );
        }
        project::checksums::save(project.root(), &file).map_err(|e| e.to_string())?;
        self.file = file;
        self.blocks_saved = true;
        self.checked = None;
        self.evidence = Form::default();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn declare_read_in_ui(project: &Project, read: &std::path::Path, expect_match: bool) {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut window = ChecksumWindow { open: true, ..Default::default() };
    window.load(Some(project));
    let mut grid = HexGrid::new(le_core::Image::new(project.working(project.active_index()).unwrap().to_vec()));
    let registry = le_services::ServiceRegistry::new();
    let names = Default::default();
    let mut h =
        egui_kittest::Harness::builder().with_size([1040., 920.]).with_max_steps(64).with_context_setup(crate::theme::apply).build_ui(
            |ui| {
                window.show(ui.ctx(), &mut grid, Some(project), Providers::new(&registry, &names));
            },
        );
    h.run();
    h.get_by_label("Original · record stock evidence").click();
    h.run();
    h.get_by_label("ECU read").click();
    h.run();
    h.get_by_label("ECU read").type_text(&read.to_string_lossy());
    h.run();
    assert!(h.get_by_label(RECORD).accesskit_node().is_disabled());
    h.get_by_label(DECLARATION).click();
    h.run();
    h.get_by_label(RECORD).click();
    h.run();
    if expect_match {
        h.get_by_label("Original · stock evidence recorded");
    } else {
        h.get_by_label_contains("The selected ECU read differs");
    }
}

#[cfg(test)]
#[test]
fn stock_evidence_matches_exact_bytes_and_never_follows_a_changed_original() {
    use crate::services::online::stock_original;
    use le_core::project::VersionProps;
    let dir = crate::services::extensions::tests::TempDir::new("stock-declaration");
    let root = dir.0.join("test.ltproj");
    let source = dir.0.join("original.bin");
    let mut project = Project::create(&root, "p", vec![1; 64]).unwrap();
    assert!(stock_original(&project).is_err());
    std::fs::write(&source, [9; 64]).unwrap();
    declare_read_in_ui(&project, &source, false);
    assert!(stock_original(&project).is_err());
    std::fs::write(&source, [1; 64]).unwrap();
    declare_read_in_ui(&project, &source, true);
    assert_eq!(stock_original(&project).unwrap(), &[1; 64]);
    let base = project.root_version_id().to_string();
    let second = project.import_version(&base, 0, vec![2; 64], VersionProps::named("Alternate")).unwrap();
    project.set_original(&second).unwrap();
    assert!(stock_original(&project).is_err());
    project.set_original(&base).unwrap();
    drop(project);
    let project = Project::open(&root).unwrap();
    assert_eq!(stock_original(&project).unwrap(), &[1; 64]);
    let mut win = ChecksumWindow::default();
    win.load(Some(&project));
    win.evidence.original_id = base;
    win.record_evidence(&project, true).unwrap();
    assert!(stock_original(&project).is_err());
}
