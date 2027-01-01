//! The same installed items, identities and state indicators in both views.
//! Never read account secrets or run a plugin to populate a row.
use super::*;
use crate::chrome::{icon, semibold};
use crate::services::extensions::{Guarded, Status as ExtensionStatus};
use crate::{kit, theme::pal};
use le_services::ProviderState;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum PluginKey {
    Extension(&'static str),
    Connection(&'static str),
    Module(PathBuf),
    Native,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Indicator {
    Good,
    Attention,
    Neutral,
}

#[derive(Clone, Debug)]
pub(crate) struct PluginTile {
    pub key: PluginKey,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub mark: char,
    pub status: &'static str,
    pub indicator: Indicator,
}

impl PluginKey {
    pub fn source(&self) -> &'static str {
        match self {
            Self::Connection(_) => "Package",
            Self::Module(path) if le_ext::package::is_package(path) => "Package",
            Self::Module(_) => "Folder",
            _ => "Built-in",
        }
    }

    pub fn explanation(&self) -> &'static str {
        match self {
            Self::Connection(_) => "This package uses the editor’s sign-in service. You can disable or remove it.",
            Self::Module(path) if le_ext::package::is_package(path) => {
                "Installed from a .ltplugin package. Remove it from its plugin page."
            }
            Self::Module(_) => "Loaded from a development folder. Manage its files in the plugins folder.",
            _ => "Included with this editor. Enable or disable it in the plugin settings.",
        }
    }
}

impl PluginTile {
    pub fn ink(&self) -> egui::Color32 {
        match self.indicator {
            Indicator::Good => pal().success(),
            Indicator::Attention => pal().warning(),
            Indicator::Neutral => pal().muted,
        }
    }

    pub fn paint(&self, ui: &mut egui::Ui, width: f32, compact: bool, selected: bool) -> egui::Response {
        let p = pal();
        // Hand-painted text: follow the Text size setting, as the ribbon it sits on.
        let k = le_ui::ribbon::scale();
        let h = if compact { 40. } else { 50. } * k;
        let (r, response) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &self.name));
        let ink = if selected { p.selection_ink() } else { p.ink };
        let fill = if selected {
            p.select
        } else if response.hovered() {
            p.hover_flat
        } else {
            p.surface
        };
        let paint = ui.painter();
        paint.rect_filled(r, 5., fill);
        if compact || selected {
            paint.rect_stroke(r, 5., (1., if selected || response.hovered() { p.accent } else { p.line }), egui::StrokeKind::Inside);
        }
        let centre = r.left_center() + egui::vec2(21. * k, 0.);
        paint.rect_filled(
            egui::Rect::from_center_size(centre, egui::Vec2::splat(28. * k)),
            5.,
            if selected { p.accent } else { p.checked },
        );
        kit::glyph(ui, centre, self.mark, 15. * k, if selected { p.on_accent } else { p.accent });
        let x = r.left() + 42. * k;
        let mut text = egui::text::LayoutJob::simple_singleline(self.name.clone(), semibold(if compact { 12. } else { 13. } * k), ink);
        text.wrap.max_rows = 1;
        text.wrap.max_width = (r.right() - x - 6.).max(1.);
        text.wrap.break_anywhere = true;
        let title = paint.layout_job(text);
        paint.galley(egui::pos2(x, centre.y - 8. * k - title.size().y / 2.), title, ink);
        paint.circle_filled(egui::pos2(x + 3. * k, centre.y + 8. * k), 3. * k, self.ink());
        let source = format!("{}  ·  {}", self.key.source(), self.status);
        let font = egui::FontId::proportional(if compact { 10.5 } else { 11.5 } * k);
        let caption =
            if paint.layout_no_wrap(source.clone(), font.clone(), ink).size().x <= width - 59. * k { &source } else { self.status };
        paint.text(
            egui::pos2(x + 12. * k, centre.y + 8. * k),
            egui::Align2::LEFT_CENTER,
            caption,
            font,
            if selected { ink } else { p.muted },
        );
        kit::focus_ring(ui, &response);
        response.on_hover_text(format!("{} {}\n{}\n{}", self.name, self.version, self.status, self.key.explanation()))
    }
}

fn account_status(account: Option<&Guarded>) -> (&'static str, Indicator) {
    readiness(account.map_or(ProviderState::Ready, Guarded::state))
}

fn readiness(state: ProviderState) -> (&'static str, Indicator) {
    use Indicator::*;
    match state {
        ProviderState::NeedsSignIn { .. } => ("Sign in required", Attention),
        ProviderState::NeedsConfiguration { .. } => ("Setup required", Attention),
        ProviderState::Unavailable { .. } => ("Unavailable", Attention),
        ProviderState::Ready => ("Ready", Good),
    }
}

impl PluginsWindow {
    pub(super) fn extension_key(&self, id: &'static str) -> PluginKey {
        if self.manager.connections.known(id) { PluginKey::Connection(id) } else { PluginKey::Extension(id) }
    }

    pub(crate) fn installed(&self, account: Option<&Guarded>) -> Vec<PluginTile> {
        use Indicator::*;
        let mut items = Vec::new();
        let mut running = false;
        for (info, state) in self.extensions.entries() {
            let (status, indicator) = match state {
                ExtensionStatus::Running => {
                    running = true;
                    if self.extensions.stopped(info.id).is_some() { ("Stopped", Attention) } else { account_status(account) }
                }
                ExtensionStatus::Blocked => ("Disabled", Neutral),
                ExtensionStatus::Skipped | ExtensionStatus::NotNeeded => ("Inactive", Neutral),
                ExtensionStatus::NeedsAcceptance => ("Review access", Attention),
                ExtensionStatus::Failed(_) => ("Failed to start", Attention),
            };
            items.push(PluginTile {
                key: self.extension_key(info.id),
                name: info.name.into(),
                version: info.version.into(),
                publisher: info.publisher.into(),
                mark: icon::CHIP,
                status,
                indicator,
            });
        }
        if !running && (account.is_some() || self.detector.is_some()) {
            let (status, indicator) = account_status(account);
            items.push(PluginTile {
                key: PluginKey::Native,
                name: account.map_or("Map detection", Guarded::name).into(),
                version: String::new(),
                publisher: String::new(),
                mark: icon::CHIP,
                status,
                indicator,
            });
        }
        for f in &self.manager.found {
            let manifest = f.manifest.as_ref().ok();
            if self.manager.connections.matches(f) && self.extensions.entries().any(|(info, _)| manifest.is_some_and(|m| m.id == info.id)) {
                continue;
            }
            let (status, indicator) = match manifest {
                None => ("Invalid manifest", Attention),
                Some(_) if self.manager.checking.contains(&f.hash) => ("Checking…", Neutral),
                Some(_) if matches!(self.manager.loaded.get(&f.hash), Some(Err(_))) => ("Refused", Attention),
                Some(m) if m.connection.is_some() => {
                    if self.manager.connections.matches(f) {
                        ("Restart required", Neutral)
                    } else {
                        ("Unavailable", Attention)
                    }
                }
                Some(m) => match self.manager.grants.status_for(m, &f.hash) {
                    Status::Changed => ("Review changes", Attention),
                    Status::NotGranted => ("Disabled", Neutral),
                    Status::Granted(caps) => readiness(self.manager.env.state_of(m, &caps)),
                },
            };
            let mark = match manifest.and_then(|m| m.commands.first()) {
                Some(c) if c.kind == Kind::Detector => icon::FIND_MAPS,
                Some(_) => icon::EDIT,
                None => icon::GRID,
            };
            items.push(PluginTile {
                key: PluginKey::Module(f.folder.clone()),
                name: manifest.map_or_else(|| f.id(), |m| m.name.clone()),
                version: manifest.map(|m| m.version.clone()).unwrap_or_default(),
                publisher: manifest.map(|m| m.author.clone()).unwrap_or_default(),
                mark,
                status,
                indicator,
            });
        }
        items
    }
}

/// A plugin can arrange commands it already owns, never create host actions.
#[derive(Clone, Debug)]
pub(crate) struct ToolRibbon {
    pub key: PluginKey,
    pub name: String,
    pub id: String,
    pub hash: String,
    pub ribbon: le_ext::Ribbon,
    pub granted: bool,
}

impl PluginsWindow {
    fn with_ribbons(&self) -> impl Iterator<Item = (&Found, &le_ext::Manifest, &le_ext::Ribbon)> {
        self.manager.found.iter().filter_map(|f| {
            let m = f.manifest.as_ref().ok()?;
            let ribbon = m.ribbon.as_ref()?;
            matches!(self.manager.loaded.get(&f.hash), Some(Ok(_))).then_some((f, m, ribbon))
        })
    }

    pub(crate) fn has_tools(&self) -> bool {
        self.with_ribbons().next().is_some()
    }

    pub(crate) fn tools(&self) -> Vec<ToolRibbon> {
        self.with_ribbons().map(|(f, m, ribbon)| {
            let mut ribbon = ribbon.clone();
            for button in ribbon.groups.iter_mut().flat_map(|g| &mut g.commands) {
                if button.label.is_none() {
                    button.label = m.command(&button.command).map(|c| c.title.clone());
                }
            }
            ToolRibbon {
                key: PluginKey::Module(f.folder.clone()), name: m.name.clone(), id: m.id.clone(),
                hash: f.hash.clone(), ribbon,
                granted: matches!(self.manager.grants.status_for(m, &f.hash), Status::Granted(caps) if self.manager.env.state_of(m, &caps).is_ready()),
            }
        }).collect()
    }

    /// Re-resolve after a rescan or grant change. A click cannot grant access,
    /// silently replace a pending preview or guess at command parameters.
    pub(crate) fn invoke_tool(&mut self, ctx: &egui::Context, grid: &HexGrid, project: Option<&Project>, key: &CommandKey) {
        if self.locked || self.is_running() {
            return;
        }
        let Some((found, m)) = key.resolve(&self.manager) else { return };
        let Some(command) = m.command(&key.command) else { return };
        if !matches!(self.manager.loaded.get(&key.hash), Some(Ok(_)))
            || !m.ribbon.as_ref().is_some_and(|r| r.groups.iter().flat_map(|g| &g.commands).any(|b| b.command == key.command))
        {
            return;
        }
        let run = command.params.is_empty()
            && self.document.preview.is_none()
            && matches!(self.manager.grants.status_for(m, &key.hash), Status::Granted(caps) if self.manager.env.state_of(m, &caps).is_ready());
        self.open_item(PluginKey::Module(found.folder.clone()));
        self.select_command(key.command.clone());
        self.document.on_selection = grid.has_selection();
        if run {
            self.start(ctx, grid, project);
        }
    }
}
