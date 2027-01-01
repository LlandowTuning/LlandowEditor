//! Shared disclosure rows for the initial consent dialog and the selected
//! native extension. Both read the same declarations used for acceptance.

use super::{Registry, Status};
use crate::chrome::{icon, semibold};
use crate::kit::{command, detail_section, glyph, notice};
use crate::theme::pal;
use eframe::egui::{self, Label, RichText, Sense, Ui, vec2};
use le_services::ui::{ExtensionInfo, ExtensionUse, UseKind};
use le_ui::dialog;

fn disclosures(ui: &mut Ui, uses: &[ExtensionUse], connection: bool) {
    let p = pal();
    let font = egui::TextStyle::Body.resolve(ui.style());
    if uses.is_empty() {
        ui.label("No permissions declared.");
    }
    for (index, usage) in uses.iter().enumerate() {
        if index > 0 {
            ui.add_space(3.);
            ui.separator();
            ui.add_space(3.);
        }
        let mark = match usage.kind {
            UseKind::Network => icon::SYNC,
            UseKind::SignIn => icon::PERSON,
            UseKind::CoversEditor => icon::WARNING,
            UseKind::InstallSerial => icon::DOCUMENT,
            UseKind::MachineIdent => icon::CHIP,
            UseKind::CredentialStore => icon::KEYBOARD,
            UseKind::Provides => icon::SETTINGS,
            UseKind::Other => icon::INFO,
        };
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(19., ui.text_style_height(&egui::TextStyle::Body)), Sense::hover());
            glyph(ui, rect.center(), mark, 14., p.accent);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                let title = match (connection, usage.kind) {
                    (true, UseKind::Network) => "Online services",
                    (true, UseKind::SignIn) => "Account",
                    (true, UseKind::CredentialStore) => "Saved sign-in",
                    (true, UseKind::Provides) => "Automatic services",
                    _ => usage.kind.describe(),
                };
                ui.add(Label::new(RichText::new(title).font(semibold(font.size)).color(p.ink)).wrap());
                if !usage.detail.is_empty() {
                    ui.add(Label::new(RichText::new(usage.detail).color(p.text)).wrap());
                }
            });
        });
    }
}

enum Decision {
    Enable,
    Disable,
    Defer,
}

impl Registry {
    pub(crate) fn awaiting_login(&self) -> bool {
        self.login.is_some()
    }

    /// The login screen is modal until the account is ready or the user opts out.
    /// Keep the opt-out outside the scrolling account and registration controls.
    pub(crate) fn show_startup_login(&mut self, ctx: &egui::Context) -> bool {
        let Some((index, account)) = &mut self.login else { return false };
        let i = *index;
        let info = self.items[i].info;
        account.begin_frame();
        if account.online() && account.state().is_ready() {
            self.login_title = false;
            let (_, mut account) = self.login.take().unwrap();
            account.startup_account_check = false;
            self.items[i].factory = None;
            self.started = Some(account);
            if !self.choices.has_accepted(&info) {
                self.choices.accept(&info);
                self.save_choices(i, None);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("LlandowEditor".into()));
            return false;
        }

        let p = pal();
        let id = egui::Id::unique(("startup-sign-in", info.id));
        if !self.login_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("LlandowEditor — Sign in".into()));
            self.login_title = true;
        }
        let shortcut = ctx.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::D));
        let disable = dialog::modal(ctx, id)
            .show(ctx, |ui| {
                let area = ctx.content_rect().size();
                ui.set_width((area.x - 56.).clamp(180., 510.));
                ui.spacing_mut().item_spacing.y = 8.;
                ui.horizontal_wrapped(|ui| {
                    let (tile, _) = ui.allocate_exact_size(vec2(28., 28.), Sense::hover());
                    ui.painter().rect_filled(tile, 6., p.accent);
                    glyph(ui, tile.center(), icon::PERSON, 15., p.on_accent);
                    ui.label(RichText::new("Sign in").font(semibold(19.)).color(p.ink));
                });
                egui::ScrollArea::vertical().id_salt(id).max_height((area.y - 194.).clamp(60., 520.)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(info.name).strong());
                    if !account.show_account(ui) {
                        ui.label("Sign-in is unavailable. Disable this extension to continue offline.");
                    }
                    permission_details(ui, &info, true);
                });
                ui.separator();
                ui.label("To use the editor offline, disable this extension. You can turn it back on in Plugins.");
                ui.horizontal_wrapped(|ui| {
                    let clicked = dialog::secondary(ui, "Disable extension", true).clicked();
                    ui.weak("Alt+D");
                    clicked
                })
                .inner
            })
            .inner;
        if disable || shortcut {
            self.disable(i);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("LlandowEditor".into()));
            ctx.request_repaint();
        }
        true
    }

    /// Only one decision at a time. A long declaration scrolls independently
    /// of the buttons, including at the largest supported text size.
    pub fn show_acceptance(&mut self, ctx: &egui::Context) {
        let Some(i) = self.items.iter().position(|it| it.status == Status::NeedsAcceptance && !it.deferred) else { return };
        let info = self.items[i].info;
        let changed = self.choices.accepted_of(info.id).is_some();
        let p = pal();
        let id = egui::Id::unique(("extension-consent", ctx.viewport_id(), info.id));
        let modal = dialog::modal(ctx, id).show(ctx, |ui| {
            let area = ctx.content_rect().size();
            let width = (area.x - 56.).clamp(200., 580.);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.;
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(vec2(28., 28.), Sense::hover());
                ui.painter().rect_filled(tile, 6., p.accent);
                glyph(ui, tile.center(), icon::APP, 15., p.on_accent);
                ui.add(Label::new(RichText::new("Review extension").font(semibold(18.)).color(p.ink)).wrap());
            });

            let font = egui::TextStyle::Button.resolve(ui.style());
            let text_width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), p.ink).size().x;
            let action_width = text_width("Enable") + text_width("Disable") + text_width("Not now") + 118.;
            let extra_row = if action_width > width { ui.text_style_height(&egui::TextStyle::Button).max(20.) + 16. } else { 0. };
            let height = (area.y - 178. - extra_row).clamp(50., 550.);
            egui::ScrollArea::vertical().id_salt(id).max_height(height).min_scrolled_height(height).show(ui, |ui| {
                ui.set_width(ui.available_width());
                review(ui, &info, changed, self.items[i].connection);
            });

            let mut choice = None;
            dialog::actions(ui, |ui| {
                if dialog::secondary(ui, "Not now", true).on_hover_text("Ask again the next time LlandowEditor starts.").clicked() {
                    choice = Some(Decision::Defer);
                }
                if dialog::secondary(ui, "Disable", true).on_hover_text("Keep this extension off until you enable it in Plugins.").clicked()
                {
                    choice = Some(Decision::Disable);
                }
                if dialog::primary(ui, "Enable", true).clicked() {
                    choice = Some(Decision::Enable);
                }
            });
            choice
        });
        match modal.inner {
            Some(Decision::Enable) => self.enable(i),
            Some(Decision::Disable) => self.disable(i),
            Some(Decision::Defer) => self.items[i].deferred = true,
            None if modal.should_close() => self.items[i].deferred = true,
            None => {}
        }
    }

    /// Per-extension controls only. The manager draws the identity, live
    /// account and services above these less frequent decisions.
    pub(crate) fn show_controls(&mut self, ui: &mut Ui, index: usize) {
        let Some(item) = self.items.get(index) else { return };
        let p = pal();
        let info = item.info;
        let enabled = !self.choices.is_blocked(info.id) && self.choices.has_accepted(&info);
        let mut change = false;
        ui.push_id(info.id, |ui| {
            let title = if enabled || item.removed { "Permissions" } else { "Required permissions" };
            detail_section(ui, Some(icon::CHECK), title, |ui| {
                if let Some((ok, text)) = &item.note {
                    if *ok {
                        notice(ui, icon::INFO, p.ink, text);
                    } else {
                        notice(ui, icon::WARNING, p.warning(), text);
                    }
                }
                if item.removed {
                    return;
                }
                if let Some(note) = self.stopped(info.id) {
                    notice(ui, icon::WARNING, p.warning(), &note);
                }
                match &item.status {
                    Status::Skipped => {
                        ui.weak("This session skips extensions. Restart normally to use enabled extensions.");
                    }
                    Status::NotNeeded => {
                        ui.weak("Another extension is using the account. Disable it and restart to switch.");
                    }
                    Status::Failed(e) => notice(ui, icon::WARNING, p.warning(), &format!("Could not start: {e}")),
                    Status::NeedsAcceptance if self.choices.accepted_of(info.id).is_some() => {
                        notice(
                            ui,
                            icon::WARNING,
                            p.warning(),
                            "This extension's permissions have changed. Review them before enabling it again.",
                        );
                    }
                    _ => {}
                }
                if enabled {
                    ui.horizontal_wrapped(|ui| {
                        change = command(ui, icon::CLOSE, "Disable", false, true)
                            .on_hover_text("Withdraw approval for all permissions. Restart to stop a running extension.")
                            .clicked();
                        if let Some(a) = self.choices.accepted_of(info.id) {
                            ui.label(RichText::new(format!("Enabled at version {}", a.version)).small().color(p.muted));
                        }
                    });
                    permission_details(ui, &info, item.connection);
                } else {
                    // The complete declaration remains accessible before re-enabling.
                    ui.label("Enabling this extension allows all listed permissions.");
                    if item.connection {
                        permission_details(ui, &info, true);
                    } else {
                        disclosures(ui, info.uses, false);
                    }
                    ui.add_space(4.);
                    change = command(ui, icon::CHECK, "Enable", true, true).clicked();
                }
                // What the editor itself hands to an extension, whatever this one declares.
                crate::outgoing_ui::link(ui);
            });
        });
        if change {
            if enabled {
                self.disable(index);
            } else {
                self.enable(index);
            }
        }
    }
}

fn permission_details(ui: &mut Ui, info: &ExtensionInfo, connection: bool) {
    egui::CollapsingHeader::new("Permissions & data use")
        .id_salt(("connection-permissions", info.id))
        .show(ui, |ui| disclosures(ui, info.uses, connection));
}

fn review(ui: &mut Ui, info: &ExtensionInfo, changed: bool, connection: bool) {
    let p = pal();
    ui.horizontal_wrapped(|ui| {
        let size = egui::TextStyle::Body.resolve(ui.style()).size.max(16.);
        ui.label(RichText::new(format!("{} {}", info.name, info.version)).font(semibold(size)).color(p.ink));
        if !info.publisher.is_empty() {
            ui.label(RichText::new(format!("by {}", info.publisher)).small().color(p.muted));
        }
    });
    if !info.description.is_empty() {
        ui.add(Label::new(info.description).wrap());
    }
    if changed {
        notice(ui, icon::WARNING, p.warning(), "This extension’s permissions have changed since you last enabled it.");
    }
    notice(ui, icon::INFO, p.ink, "Enabling allows all listed permissions. You can change your choice in Plugins.");
    if connection {
        permission_details(ui, info, true);
    } else {
        detail_section(ui, Some(icon::CHECK), "Permissions & data use", |ui| disclosures(ui, info.uses, false));
    }
}
