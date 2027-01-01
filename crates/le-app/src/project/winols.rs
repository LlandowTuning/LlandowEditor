//! Importing WinOLS projects: choosing a folder, the screen that asks before
//! anything is sent, starting the queue once the user says so, and following
//! the run while the user works on other things.
use crate::services::converting::{Answer, Confirm, OlsImport, Rights, What, Wish, ols_service};
use crate::*;
use le_services::ProviderState;
use std::path::{Path, PathBuf};

const SIGN_IN: &str = "Sign in to import WinOLS projects.";
const ONE_AT_A_TIME: &str = "A WinOLS import is running. Wait for it to end, or stop it, before starting another.";

/// A folder that is not itself a project: the one to look for `.ols` files in.
pub(crate) fn is_winols_folder(path: &Path) -> bool {
    path.is_dir() && matches!(crate::project::drop_in::classify(path), crate::project::drop_in::Kind::Unknown(_))
}

impl EditorWindow {
    /// The folder command. Choosing only reads the folder.
    pub(crate) fn choose_winols_folder(&mut self) {
        if let Err(why) = self.winols_service() {
            self.report_drop(why.into());
            return;
        }
        if let Some(folder) = rfd::FileDialog::new().set_title("Import WinOLS folder").pick_folder() {
            self.import_ols_projects(vec![folder]);
        }
    }

    /// The service that would receive the files, or why there is none.
    fn winols_service(&self) -> Result<le_services::Services, &'static str> {
        let state = self.application.account().map(|a| a.state());
        if matches!(state, Some(ProviderState::NeedsSignIn { .. })) {
            return Err(SIGN_IN);
        }
        ols_service(self.services().filter(|_| self.online()))
    }

    /// One run at a time: with files still under way, show that run's window
    /// and say so, instead of asking about another.
    pub(crate) fn winols_in_the_way(&mut self) -> bool {
        let Some(job) = self.tools.ols_import.as_mut().filter(|job| job.running()) else { return false };
        job.reopen();
        self.report_drop(ONE_AT_A_TIME.into());
        true
    }

    /// Show what would be sent. Nothing goes before the Start button, and
    /// without a service the folder is not even read.
    pub(crate) fn confirm_winols(&mut self, paths: Vec<PathBuf>, root: PathBuf) {
        if self.winols_in_the_way() {
            return;
        }
        if let Err(why) = self.winols_service() {
            self.report_drop(why.into());
            return;
        }
        if let Some(browser) = &mut self.browser {
            browser.problem = None;
        }
        self.tools.ols_confirm = Some(match paths.as_slice() {
            [folder] if folder.is_dir() => Confirm::folder(folder.clone(), root, &self.ctx),
            _ => Confirm::files(paths, root),
        });
    }

    /// Draw the confirmation, if one is open, and start what it allows.
    pub(crate) fn drive_winols_confirm(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut confirm) = self.tools.ols_confirm.take() else { return false };
        if let Err(why) = self.winols_service() {
            self.report_drop(why.into());
            return true;
        }
        match confirm.show(ctx, &crate::services::converting::provider_name()) {
            Answer::Open => self.tools.ols_confirm = Some(confirm),
            Answer::Cancel => {}
            Answer::Failed(e) => self.report_drop(e),
            Answer::Start(what, rights) => {
                if let Err(e) = self.start_winols(what, rights, ctx) {
                    self.report_drop(e);
                }
            }
        }
        ctx.request_repaint();
        true
    }

    fn start_winols(&mut self, what: What, rights: Rights, ctx: &egui::Context) -> Result<(), String> {
        if self.winols_in_the_way() {
            return Ok(());
        }
        let service = self.winols_service()?;
        self.import_browser().clear_import_result();
        let job = match what {
            What::Files(paths, root) => OlsImport::start(paths, root, rights, service, ctx)?,
            What::Folder(plan) => OlsImport::start_folder(plan, rights, service, ctx)?,
        };
        self.tools.ols_import = Some(job);
        Ok(())
    }

    /// Follow the run, if there is one, and draw its window. Nothing here
    /// takes the user to the project list: the run is worked beside.
    pub(crate) fn drive_winols_import(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.tools.ols_import.take() else { return };
        job.pump();
        let created = job.take_created();
        let ended = job.take_ended();
        if let Some(browser) = &mut self.browser {
            // The list shows each project as soon as it is made.
            for path in &created {
                browser.project_changed(path);
            }
            if let Some(outcome) = ended {
                browser.import_finished(job.saved(), outcome.err());
                if let Some(run) = job.run_folder() {
                    browser.import_went_to(run, job.saved().len());
                }
            }
        }
        match job.show(ctx) {
            Wish::Nothing => {}
            // The run has ended and its results were closed.
            Wish::Dismiss => return,
            Wish::OpenFolder(folder) => {
                if let Err(why) = open_folder(&folder) {
                    job.tell(why);
                }
            }
            Wish::Retry => {
                // The same test as before the first file was sent: signed
                // out or without the conversion, nothing goes.
                match self.winols_service().map_err(str::to_owned).and_then(|service| job.retry(service, ctx)) {
                    Ok(()) => {
                        if let Some(browser) = &mut self.browser {
                            browser.clear_import_result();
                        }
                    }
                    Err(why) => job.tell(why),
                }
            }
        }
        self.tools.ols_import = Some(job);
    }
}

/// Show a folder in the system's file manager.
fn open_folder(folder: &Path) -> Result<(), String> {
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let opener = "xdg-open";
    std::process::Command::new(opener).arg(folder).spawn().map(|_| ()).map_err(|e| format!("Could not open {}: {e}", folder.display()))
}

#[cfg(test)]
mod tests;
