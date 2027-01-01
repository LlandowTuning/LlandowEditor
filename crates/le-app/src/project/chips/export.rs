use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::project::formats_io::Readback;
use eframe::egui;
use le_core::formats::chips::ChipLayout;
use le_core::project::Project;
use le_core::project::receipts::{ExportDone, checksum_summary};

use super::LAYOUT;

/// Derived exclusively from the user's chosen destination. Keep the review
/// bound to the exact layout, even if the project properties change later.
pub(crate) struct Split {
    pub enabled: bool,
    low: PathBuf,
    high: PathBuf,
    layout: Result<ChipLayout, String>,
}

impl Split {
    pub fn for_project(project: &Project) -> bool {
        project.active_index() == 0 && project.manifest().properties.contains_key(LAYOUT)
    }

    pub fn new(project: &Project, path: &Path, len: usize) -> Option<Self> {
        // The existing project-level chip layout describes only the initial element.
        if !Self::for_project(project) {
            return None;
        }
        let saved = project.manifest().properties.get(LAYOUT)?;
        let low = path.with_extension("LOW.bin");
        let high = path.with_extension("HIGH.bin");
        let layout = serde_json::from_str::<ChipLayout>(saved).map_err(|_| "The project has an invalid chip layout.".to_string()).and_then(
            |layout| {
                layout.check_image(len)?;
                check_destinations(&low, &high)?;
                Ok(layout)
            },
        );
        Some(Self { low, high, layout, enabled: true })
    }

    /// Whether it is safe to allow either Export or Fix and export.
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        use crate::{
            chrome::{icon, semibold},
            kit,
            theme::pal,
        };
        let p = pal();
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.enabled, egui::RichText::new("Split into LOW and HIGH files").font(semibold(14.)));
            if let Ok(layout) = self.layout.as_ref()
                && self.enabled
            {
                ui.weak(layout.order.label());
            }
        });
        if !self.enabled {
            return true;
        }
        match &self.layout {
            Ok(layout) => {
                let outputs = [("LOW", &self.low, layout.low_len), ("HIGH", &self.high, layout.high_len)];
                let columns = if ui.available_width() > 485. { 2 } else { 1 };
                ui.columns(columns, |cols| {
                    for (i, (label, path, len)) in outputs.into_iter().enumerate() {
                        let ui = &mut cols[i % columns];
                        egui::Frame::new().fill(p.face).corner_radius(5).inner_margin(8).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                kit::chip(ui, icon::CHIP, label, p.accent);
                                ui.label(egui::RichText::new(format!("{len} bytes")).small().color(p.muted));
                            });
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            ui.add(egui::Label::new(egui::RichText::new(name).font(semibold(14.))).truncate())
                                .on_hover_text(path.display().to_string());
                        });
                    }
                });
                ui.small("Only these two files will be written. Checks apply to the combined image.");
                true
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                false
            }
        }
    }

    pub fn validate(&self, project: &Project, len: usize) -> Result<(), String> {
        let layout = self.layout.as_ref().map_err(Clone::clone)?;
        let actual = project.manifest().properties.get(LAYOUT).and_then(|v| serde_json::from_str(v).ok());
        if project.active_index() != 0 || actual != Some(*layout) {
            return Err("The chip layout has changed. Open Export again.".into());
        }
        layout.check_image(len)?;
        check_destinations(&self.low, &self.high)
    }

    pub fn export(&self, project: &mut Project, bytes: &[u8], user: &str, checks: Readback<'_>) -> Result<String, String> {
        self.validate(project, bytes.len())?;
        let layout = self.layout.as_ref().map_err(Clone::clone)?;
        let (low, high) = layout.split(bytes)?;
        write_pair((&self.low, &low), (&self.high, &high))?;
        let read = |path: &Path, len: usize| {
            le_core::project::fsio::read_bounded(path, len as u64)
                .map_err(|e| format!("Cannot recheck written file {}. {e}", path.display()))
        };
        let low = read(&self.low, low.len())?;
        let high = read(&self.high, high.len())?;
        let combined = layout.combine(&low, &high, bytes.len())?;
        if combined != bytes {
            return Err("Written chip files differ from the reviewed image.".into());
        }
        let methods = checks.verify(&combined);
        // As with HEX, image_sha256 identifies the combined bytes before
        // formatting. file_sha256 identifies the actual chip file.
        let element = project.active_index();
        let record = |file, format| ExportDone {
            file,
            format,
            base_address: 0,
            element,
            image: &combined,
            confirmed: true,
            user,
            checksum_methods: &methods,
        };
        let saved = project.record_readbacks([(record(&self.low, "Binary (LOW)"), &low), (record(&self.high, "Binary (HIGH)"), &high)]);
        let mut note =
            format!("Exported {} and {}. Combined checksums {}.", self.low.display(), self.high.display(), checksum_summary(&methods));
        if let Err(e) = saved {
            note.push_str(&format!(" The export was not recorded. {e}"));
        }
        Ok(note)
    }
}

fn check_destinations(low: &Path, high: &Path) -> Result<(), String> {
    for path in [low, high] {
        if path.try_exists().map_err(|e| format!("Cannot check {}. {e}", path.display()))? {
            return Err(format!("{} already exists. Cancel and choose another base name.", path.display()));
        }
    }
    Ok(())
}

/// Reserve both destinations before writing either. A second writer can win
/// the race after the dialog check. Never truncate or remove its file.
fn write_pair(low: (&Path, &[u8]), high: (&Path, &[u8])) -> Result<(), String> {
    let mut created = Vec::new();
    let written = (|| {
        let mut files = Vec::new();
        for (path, bytes) in [low, high] {
            let f = File::create_new(path).map_err(|e| format!("Cannot create {}. {e}", path.display()))?;
            created.push(path);
            files.push((path, f, bytes));
        }
        for (path, mut file, bytes) in files {
            file.write_all(bytes).and_then(|()| file.sync_all()).map_err(|e| format!("Cannot write {}. {e}", path.display()))?;
        }
        Ok::<_, String>(())
    })();
    written.map_err(|mut error| {
        for path in created {
            if let Err(e) = fs::remove_file(path) {
                error.push_str(&format!(" Could not remove the incomplete file {}. {e}", path.display()));
            }
        }
        error
    })
}

#[test]
fn chip_reservation_failure_leaves_existing_files_untouched() {
    let dir = crate::services::extensions::tests::TempDir::new("chip-reserve");
    let low = dir.0.join("test.LOW.bin");
    let high = dir.0.join("test.HIGH.bin");
    fs::write(&high, b"already exists").unwrap();
    assert!(write_pair((&low, b"new"), (&high, b"new")).is_err());
    assert!(!low.exists());
    assert_eq!(fs::read(high).unwrap(), b"already exists");
}
