//! Optional, read-only identification of a tested binary. Matching a file
//! never adds a calibration to a project or modifies the selected file.
use super::{BinaryTarget, Memory};
use crate::app::background::Background;
use eframe::egui;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

pub(super) enum Check {
    Reading(Background<Result<String, String>>),
    Failed(String),
    Found { sha: String, count: usize },
}

impl Check {
    pub(super) fn matches(&self, m: &Memory) -> bool {
        matches!(self,Self::Found{sha,..} if sha==&m.sha)
    }
}

fn digest(path: &Path, lengths: &[u64]) -> Result<String, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || !lengths.contains(&meta.len()) {
        return Err("The file size does not match a saved memory.".into());
    }
    let mut read = f.take(meta.len().saturating_add(1));
    let mut hash = Sha256::new();
    let n = std::io::copy(&mut read, &mut hash).map_err(|e| e.to_string())?;
    if n != meta.len() {
        return Err("The file length changed while checking it.".into());
    }
    Ok(format!("{:x}", hash.finalize()))
}

impl BinaryTarget {
    fn match_result(&mut self, result: Result<String, String>) {
        self.version = None;
        self.element = None;
        self.check = Some(match result {
            Err(e) => Check::Failed(e),
            Ok(sha) => {
                let mut count = 0;
                for v in &self.choices {
                    for m in v.elements.iter().filter(|m| m.sha == sha) {
                        count += 1;
                        self.version = Some(v.id.clone());
                        self.element = Some(m.id.clone());
                    }
                }
                if count != 1 {
                    self.version = None;
                    self.element = None;
                }
                Check::Found { sha, count }
            }
        })
    }

    pub(super) fn can_associate(&self) -> bool {
        self.memory().is_some_and(|m| self.check.as_ref().is_none_or(|c| c.matches(m)))
    }

    pub(super) fn binary_check(&mut self, ui: &mut egui::Ui) {
        if let Some(Check::Reading(job)) = &self.check
            && let Some(result) = job.answer("File check failed.")
        {
            self.match_result(result);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!matches!(&self.check, Some(Check::Reading(_))), egui::Button::new("Match binary file…"))
                .on_hover_text("Optional. Match a raw file against the SHA-256 of saved memories. No copy is kept.")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Choose the raw binary tested").pick_file()
            {
                self.version = None;
                self.element = None;
                let sizes = self.choices.iter().flat_map(|v| v.elements.iter().map(|e| e.length)).collect::<Vec<_>>();
                self.check = Some(Check::Reading(Background::spawn(ui.ctx(), "match-tested-binary", move || digest(&path, &sizes))));
            }
            if self.check.is_some() && ui.small_button("Clear file check").clicked() {
                self.check = None;
            }
        });
        match &self.check {
            None => {}
            Some(Check::Reading(_)) => {
                ui.spinner();
            }
            Some(Check::Failed(e)) => {
                ui.colored_label(ui.visuals().warn_fg_color, e);
            }
            Some(Check::Found { count: 0, .. }) => {
                ui.colored_label(ui.visuals().warn_fg_color, "No saved binary matches the selected file.");
            }
            Some(Check::Found { count: 1, .. }) => {
                ui.label("One exact match. Confirm the selected version and memory.");
            }
            Some(Check::Found { count, .. }) => {
                ui.label(format!("{count} exact matches. Choose which version and memory were tested."));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::logs::{Ready, Request};
    use le_core::project::{Project, VersionProps};
    #[test]
    fn binary_file_match_is_exact_and_never_picks_between_identical_versions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Bench.ltproj");
        let mut project = Project::create(&root, "Test", vec![0; 32]).unwrap();
        let base = project.root_version_id().to_owned();
        let tuned = project.import_version(&base, 0, vec![1; 32], VersionProps::named("Test A")).unwrap();
        let path = dir.path().join("tested.bin");
        let csv = dir.path().join("pull.csv");
        std::fs::write(&csv, b"Time (sec),RPM (rpm)\n0,800\n0.1,1200\n").unwrap();
        let Ready::Review(review) = Request::file(&root, Some(&base), None, csv).prepare().unwrap() else { panic!() };
        let mut review = review.target;
        std::fs::write(&path, [2; 32]).unwrap();
        review.match_result(digest(&path, &[32]));
        assert!(!review.can_associate());
        std::fs::write(&path, [1; 32]).unwrap();
        review.match_result(digest(&path, &[32]));
        assert_eq!(review.version, Some(tuned.clone()));
        assert!(review.can_associate());
        let chosen = review.choices.iter().find(|v| v.id == tuned).unwrap();
        let same = chosen.elements[0].sha.clone();
        review.choices.iter_mut().find(|v| v.id == base).unwrap().elements[0].sha = same;
        review.match_result(digest(&path, &[32]));
        assert!(review.version.is_none());
        assert!(!review.can_associate());
        assert!(project.attachments().unwrap().is_empty());
    }
}
