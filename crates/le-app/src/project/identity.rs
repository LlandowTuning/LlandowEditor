//! Identification belongs to a project. Image switches keep it, closing or
//! replacing the project drops its local worker and its presentation state.
//! Online requests belong to Application and can outlive this window.

use crate::*;

#[derive(Default)]
pub(crate) struct ProjectIdentity {
    pub(crate) local: Option<LocalLookup>,
    pub(crate) note: Option<String>,
    pub(crate) byte_order: crate::services::ident::ByteOrderDefault,
    pub(crate) wait_for_plugins: bool,
}

pub(crate) struct LocalLookup {
    run: crate::services::ident::LocalRun,
    first_import: String,
    plugins: u64,
    prior: Option<serde_json::Value>,
}

impl EditorWindow {
    pub(crate) fn identify_on_open(&mut self) {
        if self.plugins.is_checking() {
            self.identity.wait_for_plugins = true;
            return;
        }
        let Some(project) = &self.project else { return };
        match self.identification_means() {
            crate::services::ident::Means::Online => {
                crate::services::ident::queue_project(&mut self.application.queue_mut(), project);
                if !self.online() && self.has_local_identifiers() {
                    self.start_local_identification(false);
                }
            }
            crate::services::ident::Means::Local => self.start_local_identification(false),
            crate::services::ident::Means::Nothing | crate::services::ident::Means::Blocked(_) => {}
        }
    }

    /// What can identify an ECU in this build: the online service through the
    /// account extension, identifiers of plugins and extensions, or nothing.
    pub(crate) fn identification_means(&self) -> crate::services::ident::Means {
        if self.application.has_account() {
            return crate::services::ident::Means::Online;
        }
        let ready = self.plugins.services().ready_identifiers();
        match (ready.ready.is_empty(), ready.skipped.first()) {
            (false, _) => crate::services::ident::Means::Local,
            (true, Some(s)) => crate::services::ident::Means::Blocked(s.message()),
            (true, None) => crate::services::ident::Means::Nothing,
        }
    }

    pub(crate) fn has_local_identifiers(&self) -> bool {
        !self.plugins.services().ready_identifiers().ready.is_empty()
    }

    /// Ask the identifiers of plugins and extensions about the open project's
    /// first import, off the UI thread. `asked`: the user chose it, so an answer
    /// of "nobody recognised it" is said too, and a project that is already
    /// identified is asked again.
    pub(crate) fn start_local_identification(&mut self, asked: bool) {
        let Some(project) = self.project.as_ref().filter(|p| p.is_writable()) else {
            if asked {
                self.identity.note = Some("Identification is saved with the project, which is open read-only.".into());
            }
            return;
        };
        let prior = project.identity();
        if self.identity.local.is_some() || (!asked && prior.is_some()) {
            return;
        }
        let ready = self.plugins.services().ready_identifiers();
        if ready.ready.is_empty() {
            if asked {
                let mut why = ready.skipped_messages();
                if why.is_empty() {
                    why.push("No plugin or extension that identifies ECUs is installed.".into());
                }
                self.identity.note = Some(why.join(" "));
            }
            return;
        }
        // Moving the Original marker changes the comparison baseline only.
        let bytes = match project.first_import(0) {
            Ok(image) => image.to_vec(),
            Err(e) => {
                self.identity.note = Some(format!("Cannot read the first import for identification: {e}"));
                return;
            }
        };
        let file_name = project
            .manifest()
            .properties
            .get("importSource")
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        self.identity.note = None;
        self.identity.local = Some(LocalLookup {
            run: crate::services::ident::LocalRun::start(
                self.plugins.services(),
                project.root().to_path_buf(),
                file_name,
                bytes,
                &self.ctx,
                asked,
            ),
            first_import: project.manifest().elements[0].sha256.clone(),
            plugins: self.plugins.generation(),
            prior,
        });
    }

    /// Take the answer of the identifiers of plugins and extensions: kept with
    /// the project, marked with who gave it, like the online answer.
    pub(crate) fn poll_local_identification(&mut self) {
        let lookup = &mut self.identity.local;
        let Some(found) = lookup.as_ref().and_then(|l| l.run.poll()) else { return };
        let LocalLookup { run, first_import, plugins, prior } = lookup.take().unwrap();
        let (root, asked, skipped) = (run.root, run.asked, run.skipped);
        let Some(project) = self.project.as_mut().filter(|p| p.root() == root && p.is_writable()) else { return };
        // A late offline answer must not replace an online result, or use
        // a grant that was withdrawn while the identifier was running.
        if project.manifest().elements[0].sha256 != first_import || project.identity() != prior {
            return;
        }
        if self.plugins.generation() != plugins
            || found
                .best
                .as_ref()
                .is_some_and(|(provider, _)| !self.plugins.services().ready_identifiers().ready.iter().any(|(p, _)| p == provider))
        {
            if asked {
                self.identity.note = Some("Identifier changed. Run local identification again.".into());
            }
            return;
        }
        let cpu = project.manifest().cpu_profile.clone();
        let mut lines = Vec::new();
        match &found.best {
            Some((provider, answer)) => {
                let outcome = le_services::identify::local_outcome(provider, answer);
                lines.push(match crate::services::ident::apply(project, &outcome) {
                    Ok(()) => crate::services::ident::describe(&outcome),
                    Err(e) => format!("ECU identification not saved: {e}"),
                });
                lines.extend(outcome.local_notes());
            }
            None if asked => lines.push("No identifier from a plugin or extension recognised this ECU file.".into()),
            None => {}
        }
        if asked || found.best.is_some() || !found.problems.is_empty() {
            lines.extend(found.problems.iter().cloned());
        }
        if asked {
            lines.extend(skipped);
        }
        if !lines.is_empty() {
            self.identity.note = Some(lines.join(" "));
        }
        if project.manifest().cpu_profile != cpu {
            self.follow_cpu_profile();
        }
        self.refresh_identity_views();
        if let Some(b) = &mut self.browser {
            b.project_changed(&root);
        }
    }

    /// Identification set the open project's CPU profile: new views and
    /// maps take its byte order unless the user has chosen one (ADR-4).
    pub(crate) fn follow_cpu_profile(&mut self) {
        let Some(project) = &self.project else { return };
        let mut view = self.grid.view.clone();
        if self.identity.byte_order.profile_changed(project, &mut view) {
            self.grid.set_view(view);
        }
    }
}
