//! A connection belongs to one document, never to the application or its settings.
//! Only this viewport thread reads the project or admits changes to its history.
use crate::{EditorWindow, HexGrid, Project, maps_ui::MapsUi};
use eframe::egui;
use le_command::{Entry, Outcome, Session, Workspace};
use le_core::{edit::Proposal, index::keys, project::fsio::sha256_hex};
use le_mcp::Server;
use serde_json::{Value, json};

mod review;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Agent {
    pub(crate) open: bool,
    link: Option<Link>,
    error: Option<String>,
}

struct Link {
    server: Server,
    session: Session,
    version: String,
    was_writable: bool,
    allow_edits: bool,
    note: String,
    draft_revision: Option<(u64, u64)>,
}

impl EditorWindow {
    /// After all local edits have entered the journal. At most one call per
    /// pass, so that the Stop button stays reachable while requests arrive.
    pub(crate) fn agent_frame(&mut self, ctx: &egui::Context) {
        let agent = &mut self.tools.agent;
        let Some(project) = &mut self.project else {
            agent.stop();
            return;
        };
        if agent.link.as_ref().is_some_and(|l| !l.matches(project)) || self.session.recovery.is_some() {
            agent.stop();
            self.grid.note = Some("MCP stopped after a change of version or project access.".into());
            return;
        }
        if let Some(link) = &mut agent.link
            && link.draft_revision.is_some_and(|r| r != (self.grid.image.revision(), project.pack_generation()))
        {
            link.discard("The image or maps changed. Request a fresh preview.");
        }
        if agent.open {
            agent.show(ctx, project, &self.grid.image);
        }
        let Some(link) = &mut agent.link else { return };
        let Some(call) = link.server.next_call() else { return };
        let before = link.token().map(str::to_owned);
        let result = link.run(project, &mut self.grid, &mut self.maps, &call.tool, &call.arguments);
        if link.token().is_some() && link.token() != before.as_deref() {
            agent.open = true;
            link.note.clear();
        }
        call.respond(result);
        ctx.request_repaint();
    }
}

/// Commands and the chart must agree on which definition each handle names.
fn definitions<'a>(project: &'a Project, element: &'a str) -> impl Iterator<Item = (&'a le_core::maps::Pack, &'a le_core::maps::MapDef)> {
    project
        .pack_list()
        .filter(|(_, enabled)| *enabled)
        .flat_map(move |(pack, _)| pack.maps.iter().filter(move |m| m.element_id == element).map(move |map| (pack, map)))
}

fn active_maps(project: &Project, element: &str) -> Vec<Entry> {
    // Project packs have already resolved their shared value tables.
    definitions(project, element)
        .map(|(pack, map)| Entry { pack: pack.pack_id.clone(), pack_name: pack.name.clone(), origin: pack.origin, map: map.clone() })
        .collect()
}

fn selection(project: &Project, maps: &MapsUi, entries: &[Entry]) -> Option<Value> {
    let mut selected = maps.agent_selection().and_then(|mut s| {
        let i = entries.iter().position(|e| s["pack"] == e.pack && s["map"] == e.map.map_id)?;
        s["handle"] = json!(le_command::handle(i));
        Some(s)
    });
    let properties = &project.manifest().properties;
    for key in [keys::ECU_MAKER, keys::ECU_MODEL, keys::ECU_HARDWARE, keys::ECU_SOFTWARE] {
        if let Some(text) = properties.get(key).filter(|s| !s.is_empty()) {
            selected.get_or_insert_with(|| json!({}))[key] = json!(text);
        }
    }
    selected
}

impl Link {
    fn start(ctx: &egui::Context, project: &Project) -> Result<Self, String> {
        let ctx = ctx.clone();
        let id = ctx.viewport_id();
        Ok(Self {
            server: Server::start(move || ctx.request_repaint_of(id))?,
            version: project.versions().working_base_version_id.clone(),
            was_writable: project.is_writable(),
            allow_edits: false,
            session: Session::default(),
            draft_revision: None,
            note: String::new(),
        })
    }

    fn matches(&self, project: &Project) -> bool {
        self.version == project.versions().working_base_version_id && self.was_writable == project.is_writable()
    }

    fn token(&self) -> Option<&str> {
        self.session.review()?["token"].as_str()
    }

    fn discard(&mut self, reason: &str) {
        self.session.discard();
        self.draft_revision = None;
        self.note = reason.into();
    }

    fn workspace<'a>(
        project: &'a Project,
        grid: &'a HexGrid,
        maps: &MapsUi,
        entries: &'a [Entry],
        version: &'a str,
        writable: bool,
    ) -> Workspace<'a> {
        Workspace {
            history: Some(project),
            project: &project.manifest().name,
            version,
            element: &project.active_element().element_id,
            image: &grid.image,
            maps: entries,
            writable,
            selection: selection(project, maps, entries),
        }
    }

    fn run(&mut self, project: &mut Project, grid: &mut HexGrid, maps: &mut MapsUi, tool: &str, args: &Value) -> Result<Value, String> {
        if !self.matches(project) || !grid.edits.is_empty() || project.working(grid.element_index) != Some(grid.image.data()) {
            self.discard("The working copy changed. Reconnect to the project.");
            return Err(self.note.clone());
        }
        let element = &project.active_element().element_id;
        let entries = active_maps(project, element);
        let writable = self.allow_edits && project.is_writable();
        let ws = Self::workspace(project, grid, maps, &entries, &self.version, writable);
        let outcome = self.session.call(&ws, tool, args);
        self.draft_revision = self.session.review().map(|_| (grid.image.revision(), project.pack_generation()));
        match outcome? {
            Outcome::Reply(value) => Ok(value),
            Outcome::Commit { proposal, mut receipt } => {
                if !writable {
                    return Err("Read-only agent connection.".into());
                }
                if let Err(e) = commit(project, grid, maps, proposal, &receipt) {
                    self.note = format!("Could not verify the edit. {e}");
                    grid.note = Some(self.note.clone());
                    return Err(self.note.clone());
                }
                receipt["verification"] = json!({
                    "workingImageSha256Matches": true,
                    "journalAcknowledged": project.acknowledged(),
                    "journalSubmitted": project.submitted(),
                    "savedVersion": false
                });
                let updated = Self::workspace(project, grid, maps, &entries, &self.version, writable);
                self.session.committed(&updated, &mut receipt);
                self.note =
                    format!("Applied {} changes to the working copy. Undo is available. Checksums are unchecked.", receipt["changedCells"]);
                grid.note = Some(self.note.clone());
                Ok(receipt)
            }
        }
    }
}

/// Stage as a single ordinary grid edit. A digest mismatch must be rejected
/// before journal admission, including restoration of any existing redo history.
fn commit(project: &mut Project, grid: &mut HexGrid, maps: &mut MapsUi, mut proposal: Proposal, receipt: &Value) -> Result<(), String> {
    proposal.merge_key = None;
    grid.check_restrictions(&proposal)?;
    // The agent's receipt requires synchronous verification and journal
    // admission. Never schedule a delayed write after refusing that receipt.
    if grid.coverage_review.is_some()
        || grid.checksum_guard.as_ref().is_some_and(|guard| guard.review(&proposal, grid.image.revision()).is_some())
    {
        return Err("Checksum coverage requires an interactive edit review. No agent changes were submitted.".into());
    }
    let edit = grid.changes.stage_apply(&mut grid.image, proposal)?.ok_or("The preview contained no changes.")?;
    if receipt["sha256"] != sha256_hex(grid.image.data()) {
        edit.reject(&mut grid.changes, &mut grid.image);
        return Err("The staged bytes differ from the preview. No edit was submitted.".into());
    }
    grid.edits.push(edit);
    grid.submit_edits(Some(project), maps)?;
    project.flush().map_err(|e| format!("The working copy changed but the journal did not confirm the write. {e}"))?;
    if project.acknowledged() < project.submitted() || project.working(grid.element_index) != Some(grid.image.data()) {
        return Err("The admitted edit differs from the grid. Check the working copy before continuing.".into());
    }
    Ok(())
}

impl Agent {
    pub(crate) fn stop(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn status(&mut self, ui: &mut egui::Ui) {
        let Some(link) = &self.link else { return };
        let label = match link.session.review() {
            Some(d) if d["approved"] == true => "MCP · approved",
            Some(_) => "MCP · review",
            None if link.allow_edits => "MCP · edits",
            None => "MCP · read-only",
        };
        if ui.button(label).on_hover_text("Review agent access or stop sharing this project").clicked() {
            self.open = true;
        }
        ui.separator();
    }

    fn show(&mut self, ctx: &egui::Context, project: &Project, image: &le_core::Image) {
        use le_ui::dialog;
        dialog::window(ctx, "Agent (MCP)")
            .open(&mut self.open)
            .default_width(580.)
            .default_height(620.)
            .min_width(350.)
            .max_height((ctx.content_rect().height() - 90.).max(220.))
            .collapsible(false)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                dialog::heading(ui, &project.manifest().name);
                ui.label("A local MCP client can read this working copy’s maps, ECU details and selection. Your client may send this information to an AI provider.");
                if let Some(link) = &mut self.link {
                    if link.controls(ui, project, image) {
                        self.link = None;
                    }
                } else {
                    ui.label("Access is off. Changing versions, closing the project or locking the editor ends the connection.");
                    if let Some(error) = &self.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if dialog::primary(ui, "Start read-only", true).clicked() {
                        match Link::start(ctx, project) {
                            Ok(link) => {
                                self.link = Some(link);
                                self.error = None;
                            }
                            Err(reason) => self.error = Some(reason),
                        }
                    }
                }
            });
    }
}

impl Link {
    fn config(&self) -> String {
        let executable = format!("llandoweditor-mcp{}", std::env::consts::EXE_SUFFIX);
        let command = std::env::current_exe()
            .ok()
            .map(|path| path.with_file_name(&executable))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| executable.into());
        json!({"mcpServers": {"llandoweditor": {
            "command":command.to_string_lossy(),
            "env":{"LE_MCP_PORT":self.server.port().to_string(), "LE_MCP_TOKEN":self.server.token()}
        }}})
        .to_string()
    }

    fn controls(&mut self, ui: &mut egui::Ui, project: &Project, image: &le_core::Image) -> bool {
        use le_ui::dialog;
        let stop = ui
            .horizontal_wrapped(|ui| {
                ui.monospace(format!("127.0.0.1:{}", self.server.port()));
                if ui
                    .button("Copy MCP config")
                    .on_hover_text("Copies a temporary access token. Use only in your trusted local MCP client.")
                    .clicked()
                {
                    ui.ctx().copy_text(self.config());
                    self.note = "Copied connection settings, including the session token.".into();
                }
                dialog::secondary(ui, "Stop", true).clicked()
            })
            .inner;
        if stop {
            return true;
        }
        ui.label("Use the copied settings with llandoweditor-mcp over stdio. Keep the token private. Closing this panel leaves access on.");
        ui.add_enabled_ui(self.was_writable, |ui| {
            if ui.checkbox(&mut self.allow_edits, "Allow reviewed edits").changed() {
                self.discard("Access changed. Request a fresh context.");
            }
        });
        if !self.note.is_empty() {
            ui.label(&self.note);
        }
        if self.session.review().is_some() {
            ui.separator();
            self.review(ui, project, image);
        } else if self.allow_edits {
            ui.label("Each edit requires your approval here. No pending preview.");
        }
        false
    }
}
