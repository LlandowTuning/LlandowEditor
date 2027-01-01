//! Offline package review. Compilation runs on a worker and never enables a plugin.

use super::*;
use crate::chrome::{icon, semibold};
use crate::kit::{detail_section, glyph, notice};
use crate::theme::pal;
use le_ext::package::{self, Review};
use le_ui::dialog;
use std::sync::{Weak, atomic::AtomicBool};

pub(super) enum Action {
    Reviewing(Background<Result<Review, String>>),
    Install(Box<Review>),
    /// This modal is valid only for the session that requested the package.
    Delivered(Box<Review>, Weak<AtomicBool>),
    Remove(Box<Found>),
    Message(String),
    Problem(String),
}

impl PluginsWindow {
    pub(crate) fn choose_package(&mut self) {
        if let Some(path) = rfd::FileDialog::new().add_filter("LlandowEditor plugin", &["ltplugin"]).pick_file() {
            self.review_package(&path);
        }
    }

    pub(crate) fn review_package(&mut self, path: &Path) {
        if self.package.is_some() {
            return;
        }
        let root = self.manager.folder.clone();
        let path = path.to_path_buf();
        let host = self.manager.host().clone();
        self.package = Some(Action::Reviewing(Background::start(self.manager.repaint.clone(), "plugin-review", move || {
            package::review(&host, &root, &path)
        })));
        if let Some(ctx) = &self.manager.repaint {
            ctx.request_repaint();
        }
    }

    fn install_package(&mut self, review: &Review, replace: bool) -> Result<String, String> {
        if review.destination.parent() != Some(self.manager.folder.as_path()) {
            return Err("The plugins folder changed. Review the package again.".into());
        }
        self.manager.connections.accepts(review)?;
        review.install(replace)?;
        self.rescan();
        self.select_after_scan = Some((self.manager.generation, review.hash.clone()));
        self.open = true;
        let next = if review.manifest.connection.is_some() {
            "Restart the editor to review this provider's permissions before it starts."
        } else if matches!(self.manager.grants.status_for(&review.manifest, &review.hash), Status::Granted(_)) {
            "The plugin remains enabled."
        } else {
            "Review its permissions in Plugins and choose Enable to use it."
        };
        Ok(format!("Installed {} {}. {next}", review.manifest.name, review.manifest.version))
    }

    fn remove_package(&mut self, found: &Found) -> Result<String, String> {
        package::remove(&self.manager.folder, found)?;
        let id = found.id();
        let mut message = format!("Removed {id}.");
        if found.manifest.as_ref().is_ok_and(|m| m.connection.is_some()) {
            self.extensions.forget_connection(&id);
            message.push_str(" Restart the editor to finish disconnecting the provider.");
        }
        self.manager.grants.revoke(&id);
        self.save_grants(message.clone());
        self.rescan();
        if let Some((false, reason)) = &self.note {
            return Err(format!("{message} {reason}"));
        }
        Ok(message)
    }

    pub(super) fn package_ui(&mut self, ctx: &egui::Context) {
        let Some(mut action) = self.package.take() else { return };
        if let Action::Delivered(_, ticket) = &action
            && !self.delivery_current(ticket)
        {
            return;
        }
        if let Action::Reviewing(rx) = &action {
            match rx.answer("The package check stopped. No changes made.") {
                Some(Ok(review)) => action = Action::Install(Box::new(review)),
                Some(Err(reason)) => action = Action::Problem(reason),
                None => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            }
        }
        let busy = self.is_running();
        let mut result = None;
        let mut close = false;
        let id = egui::Id::unique(("plugin-package", ctx.viewport_id(), std::mem::discriminant(&action)));
        let modal = dialog::modal(ctx, id).show(ctx, |ui| {
            let area = ctx.content_rect().size();
            let review = matches!(action, Action::Install(_) | Action::Delivered(..));
            let width = (area.x - 56.).clamp(160., if review { 580. } else { 420. });
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.;
            let (mark, title, confirm) = match &action {
                Action::Reviewing(_) => (icon::SYNC, "Checking the package…", None),
                Action::Message(_) => (icon::CHECK, "Plugin package", None),
                Action::Problem(_) => (icon::WARNING, "Plugin package", None),
                Action::Install(r) => (icon::IMPORT, "Review plugin", Some(if r.previous.is_some() { "Replace" } else { "Install" })),
                Action::Delivered(..) => (icon::IMPORT, "Review plugin", Some("Install")),
                Action::Remove(_) => (icon::DELETE, "Remove plugin", Some("Remove")),
            };
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(egui::vec2(28., 28.), egui::Sense::hover());
                ui.painter().rect_filled(tile, 6., pal().accent);
                glyph(ui, tile.center(), mark, 15., pal().on_accent);
                ui.add(egui::Label::new(RichText::new(title).font(semibold(18.)).color(pal().ink)).wrap());
            });

            // Only the body scrolls. An unusually long description, permission
            // list or destination must never move Cancel off a short display.
            let extra_row =
                if width < 240. && confirm.is_some() { ui.text_style_height(&egui::TextStyle::Button).max(20.) + 16. } else { 0. };
            let height = (area.y - 178. - extra_row).clamp(50., 742.);
            // Set both bounds so switching from the much shorter "Checking"
            // dialog does not move the controls under the pointer on the next frame.
            egui::ScrollArea::vertical().id_salt(id).max_height(height).min_scrolled_height(height).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if busy && confirm.is_some() {
                    notice(ui, icon::INFO, pal().ink, "Wait for the running command to finish before changing packages.");
                }
                match &action {
                    Action::Reviewing(_) => {
                        ui.label("Checking the manifest and WebAssembly module. No plugin code is running.");
                    }
                    Action::Message(message) => notice(ui, icon::CHECK, pal().success(), message),
                    Action::Problem(message) => notice(ui, icon::WARNING, pal().warning(), message),
                    Action::Install(review) | Action::Delivered(review, _) => review_ui(ui, review),
                    Action::Remove(found) => {
                        let label = found.manifest.as_ref().map_or_else(|_| found.id(), |m| format!("{}  ·  {}", m.name, m.id));
                        ui.add(egui::Label::new(RichText::new(label).strong()).wrap());
                        if found.manifest.as_ref().is_ok_and(|m| m.connection.is_some()) {
                            notice(
                                ui,
                                icon::WARNING,
                                pal().warning(),
                                "Remove this connection and withdraw consent? Restart the editor to finish disconnecting the provider.",
                            );
                        } else {
                            ui.label("Disable and remove this plugin? Settings and account information will be kept.");
                        }
                        file_detail(ui, "Package file", &found.folder.display().to_string(), "Copy path");
                    }
                }
            });

            dialog::actions(ui, |ui| {
                close = if matches!(action, Action::Message(_) | Action::Problem(_)) {
                    dialog::primary(ui, "OK", true).clicked()
                } else {
                    dialog::secondary(ui, "Cancel", true).clicked()
                };
                let Some(label) = confirm else { return };
                let button = if review { dialog::primary(ui, label, !busy) } else { dialog::danger(ui, label, !busy) };
                if button.clicked() {
                    result = match &action {
                        Action::Install(review) => Some(self.install_package(review, review.previous.is_some())),
                        Action::Delivered(review, ticket) if self.delivery_current(ticket) => Some(self.install_package(review, false)),
                        Action::Remove(found) => Some(self.remove_package(found)),
                        _ => None,
                    };
                }
            });
        });
        self.package = if let Some(result) = result {
            Some(match result {
                Ok(message) => Action::Message(message),
                Err(reason) => Action::Problem(reason),
            })
        } else if close || modal.should_close() {
            None
        } else {
            Some(action)
        };
    }
}

fn review_ui(ui: &mut egui::Ui, review: &Review) {
    let m = &review.manifest;
    let size = egui::TextStyle::Body.resolve(ui.style()).size.max(15.);
    ui.add(egui::Label::new(RichText::new(format!("{}  {}", m.name, m.version)).font(semibold(size)).color(pal().ink)).wrap());
    ui.add(egui::Label::new(RichText::new(format!("{}  ·  Interface {}", m.id, m.interface)).small().color(pal().muted)).wrap());
    if !m.author.is_empty() {
        ui.add(egui::Label::new(format!("Author listed in package — {}", m.author)).wrap());
    }
    if !m.description.is_empty() {
        ui.add(egui::Label::new(&m.description).wrap());
    }
    if let Some(provider) = &m.connection {
        notice(
            ui,
            icon::INFO,
            pal().ink,
            &format!(
                "This connection requires an editor build that includes the {provider} provider. Restart the editor after installation. You review the provider's host permissions separately at startup."
            ),
        );
    }
    if let Some(old) = &review.previous {
        let version = old.manifest.as_ref().map_or("unknown", |m| m.version.as_str());
        let next = if m.connection.is_none() && old.hash != review.hash {
            " Review the permissions and enable the new version before use."
        } else {
            ""
        };
        notice(ui, icon::WARNING, pal().warning(), &format!("This will replace version {version}.{next}"));
    } else if m.connection.is_none() {
        notice(ui, icon::INFO, pal().ink, "Installation adds this plugin to your library. You choose whether to enable it.");
    }
    if m.connection.is_none() {
        permissions_ui(ui, m);
    }
    detail_section(ui, Some(icon::DOCUMENT), "Package details", |ui| {
        file_detail(ui, "Install location", &review.destination.display().to_string(), "Copy path");
        ui.add_space(4.);
        file_detail(ui, "Plugin SHA-256", &review.hash, "Copy hash");
    });
}

fn permissions_ui(ui: &mut egui::Ui, m: &le_ext::Manifest) {
    detail_section(ui, Some(icon::CHECK), "Permissions when enabled", |ui| {
        let caps = m.requested();
        if caps.is_empty() {
            ui.label("None");
        }
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let keys = caps.iter().map(|c| ui.painter().layout_no_wrap(c.key().into(), font.clone(), pal().ink).size().x).fold(0., f32::max);
        let wide = ui.available_width() >= keys + 290.;
        for cap in caps {
            let key = egui::Label::new(RichText::new(cap.key()).monospace().color(pal().accent)).wrap();
            let explanation = egui::Label::new(cap.describe()).wrap();
            if wide {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(keys + 6.);
                        ui.add(key);
                    });
                    ui.add(explanation);
                });
            } else {
                ui.add(key);
                ui.add(explanation);
                ui.add_space(3.);
            }
        }
    });
    detail_section(ui, Some(icon::INFO), "What the plugin can do", |ui| account::disclosures(ui, m));
}

fn file_detail(ui: &mut egui::Ui, title: &str, value: &str, copy: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(title).small().color(pal().muted));
        if ui.small_button(copy).clicked() {
            ui.ctx().copy_text(value.to_owned());
        }
    });
    ui.add(egui::Label::new(RichText::new(value).monospace()).wrap());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::extensions::tests::TempDir;
    use crate::theme::{self, ThemeKind};
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn review_keeps_actions_visible_and_copies_the_full_hash_and_path() {
        let temp = TempDir::new("review-controls");
        let plugins = temp.0.join("plugins");
        let installed = temp.0.join("Workshop test install").join("Plugin library").join("Approved plugins");
        le_ext::examples::install(&plugins, &["account-demo"]).unwrap();
        let mut window = PluginsWindow::with_paths(installed.clone(), None, None, Limits::default());
        let host = window.manager.host();
        let path = temp.0.join("example.ltplugin");
        std::fs::write(&path, package::pack(host, &plugins.join("account-demo")).unwrap()).unwrap();
        let review = package::review(host, &installed, &path).unwrap();
        let location = review.destination.display().to_string();
        let hash = review.hash.clone();
        window.package = Some(Action::Install(Box::new(review)));
        let mut h = Harness::builder()
            .with_size([420., 360.])
            .with_pixels_per_point(1.5)
            .with_context_setup(theme::apply)
            .build_ui_state(|ui, window: &mut PluginsWindow| window.package_ui(ui.ctx()), window);
        theme::apply_look(&h.ctx, ThemeKind::Dark, 18.);
        h.run();
        h.run();
        let buttons = || [h.get_by_label("Install").rect(), h.get_by_label("Cancel").rect()];
        let [install, cancel] = buttons();
        assert!(!install.intersects(cancel));
        assert!(h.ctx.content_rect().contains_rect(install.union(cancel)));
        #[cfg(feature = "render-tests")]
        let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        #[cfg(feature = "render-tests")]
        h.render().unwrap().save(out.join("plugin-review-narrow.png")).unwrap();
        for (text, label) in [(&location, "Copy path"), (&hash, "Copy hash")] {
            h.get_by_label(text.as_str()).scroll_to_me();
            h.run();
            h.run();
            let (paint, clip) = h
                .output()
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => Some((t, s.clip_rect.intersect(h.ctx.content_rect()))),
                    _ => None,
                })
                .expect("the field must be reachable by scrolling");
            let bounds = paint.visual_bounding_rect();
            assert!(
                clip.intersects(bounds) && bounds.left() >= clip.left() - 1. && bounds.right() <= clip.right() + 1. && !paint.galley.elided,
                "{label} should wrap, {bounds:?} in {clip:?}"
            );
            assert_eq!(install, h.get_by_label("Install").rect());
            assert_eq!(cancel, h.get_by_label("Cancel").rect());
            h.get_by_label(label).click_accesskit();
            h.step();
            assert!(h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == text)));
        }
        #[cfg(feature = "render-tests")]
        h.render().unwrap().save(out.join("plugin-review-details.png")).unwrap();
        h.get_by_label("Cancel").click();
        h.run();
        assert!(h.state().package.is_none());
        assert!(!installed.join("account-demo.ltplugin").exists());
    }
}
