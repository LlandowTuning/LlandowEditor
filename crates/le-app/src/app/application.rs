//! Process lifetime services, shared by every editor on the UI thread.
//! The native account never crosses a thread boundary. Workers only receive
//! its Services handle. The desktop polls the queue once after all viewports.

use crate::EditorWindow;
use crate::services::extensions::Guarded;
use eframe::egui;
use le_core::project::Project;
use le_services::queue::{Finished, Queue, Runner};
use std::cell::{OnceCell, Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

struct Account {
    extension: RefCell<Guarded>,
    runner: Runner,
}

pub(crate) struct Application {
    account: OnceCell<Account>,
    queue: RefCell<Queue>,
}

impl Application {
    pub(crate) fn new(queue_file: Option<PathBuf>) -> Rc<Self> {
        Rc::new(Self { account: OnceCell::new(), queue: RefCell::new(Queue::load(queue_file)) })
    }

    /// Startup and late acceptance install exactly the same account and runner.
    pub(crate) fn attach(&self, extension: Guarded, ctx: &egui::Context) {
        self.account.get_or_init(|| Account {
            runner: crate::services::ident::runner(extension.services(), ctx),
            extension: RefCell::new(extension),
        });
    }

    pub(crate) fn account(&self) -> Option<Ref<'_, Guarded>> {
        self.account.get().map(|a| a.extension.borrow())
    }

    pub(crate) fn account_mut(&self) -> Option<RefMut<'_, Guarded>> {
        self.account.get().map(|a| a.extension.borrow_mut())
    }

    pub(crate) fn has_account(&self) -> bool {
        self.account.get().is_some()
    }

    pub(crate) fn queue(&self) -> Ref<'_, Queue> {
        self.queue.borrow()
    }

    pub(crate) fn queue_mut(&self) -> RefMut<'_, Queue> {
        self.queue.borrow_mut()
    }

    /// Single-window harnesses have no Workspace project registry.
    #[cfg(test)]
    pub(crate) fn pump<'a>(&self, ctx: &egui::Context, editors: impl Iterator<Item = &'a mut EditorWindow>) {
        self.pump_with_projects(ctx, editors, &mut HashMap::new());
    }

    pub(crate) fn pump_with_projects<'a>(
        &self,
        ctx: &egui::Context,
        editors: impl Iterator<Item = &'a mut EditorWindow>,
        projects: &mut HashMap<PathBuf, Project>,
    ) {
        let Some(account) = self.account.get() else { return };
        let online = {
            let extension = account.extension.borrow();
            if extension.covers() {
                return;
            }
            extension.online()
        };
        let finished = self.queue_mut().pump(online, Some(&account.runner));
        if !finished.is_empty() {
            let mut editors: Vec<_> = editors.collect();
            for result in finished {
                self.deliver_identification(&mut editors, projects, result);
            }
            ctx.request_repaint();
        }
        if let Some(after) = self.queue().next_wake(online) {
            ctx.request_repaint_after(after);
        }
    }

    /// Between viewports a managed project's sole writer lives in Workspace.
    /// Apply each answer once without activating a draft, then notify every
    /// view of that project. Closed projects still use the queue's retry path.
    pub(crate) fn deliver_identification(
        &self,
        editors: &mut [&mut EditorWindow],
        projects: &mut HashMap<PathBuf, Project>,
        result: Finished,
    ) {
        let entry = &result.entry;
        let matching = |p: &Project| p.manifest().project_id == entry.project_id && p.root() == entry.project_root;
        let shared = projects.get_mut(&entry.project_root).filter(|p| matching(p));
        let shared_writer = shared.as_ref().is_some_and(|p| p.is_writable());
        let writer = shared
            .filter(|_| shared_writer)
            .or_else(|| editors.iter_mut().filter_map(|a| a.project.as_mut()).find(|p| matching(p) && p.is_writable()));
        let delivered = crate::services::ident::deliver(writer, &result);
        for editor in editors {
            if let Some(browser) = &mut editor.browser {
                browser.project_changed(&entry.project_root);
            }
            let managed = editor.session.document.as_ref().and_then(|d| projects.get(&d.root)).filter(|p| matching(p));
            if managed.is_none() && !editor.project.as_ref().is_some_and(matching) {
                continue;
            }
            editor.refresh_identity_views();
            if !managed.map_or_else(|| editor.project.as_ref().is_some_and(Project::is_writable), |_| shared_writer) {
                continue;
            }
            if delivered.saved
                && let Ok(outcome) = &result.result
            {
                // The review step checks the image hash before consuming the
                // single-use offer, so a different version cannot take it.
                editor.plugins.queue_identification_maps(outcome);
            }
            if let Some(note) = &delivered.note {
                editor.identity.note = Some(note.clone());
            }
            if delivered.cpu_changed {
                if let Some(p) = managed {
                    let mut view = editor.grid.view.clone();
                    if editor.identity.byte_order.profile_changed(p, &mut view) {
                        editor.grid.set_view(view);
                    }
                } else {
                    editor.follow_cpu_profile();
                }
            }
        }
        delivered.acknowledge(&mut self.queue_mut(), result);
    }
}

impl EditorWindow {
    pub(crate) fn refresh_identity_views(&mut self) {
        self.versions.refresh();
        self.tools.props.refresh_identities();
    }
}
