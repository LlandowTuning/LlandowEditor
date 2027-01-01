//! "Finished (locked)": the menu commands, the question before unlocking and
//! the padlock. What a lock refuses is decided by `le_core::project`.
use super::*;
use egui::{Pos2, Rect, Sense, Shape, Stroke, vec2};

/// A small closed padlock. Drawn, so that it does not depend on an icon font.
pub(super) fn padlock(ui: &mut egui::Ui, colour: egui::Color32) -> egui::Response {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, response) = ui.allocate_exact_size(vec2(height * 0.72, height), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Locked"));
    let body = Rect::from_min_max(
        Pos2::new(rect.left() + 1., rect.center().y - height * 0.06),
        Pos2::new(rect.right() - 1., rect.bottom() - height * 0.16),
    );
    let painter = ui.painter();
    painter.rect_filled(body, 1.5, colour);
    // The shackle: an arch that stands on the body.
    let radius = body.width() * 0.3;
    let arch = (0..=8).map(|i| {
        let angle = std::f32::consts::PI * i as f32 / 8.;
        Pos2::new(body.center().x - radius * angle.cos(), body.top() - radius * 1.3 * angle.sin())
    });
    painter.add(Shape::line(arch.collect(), Stroke::new((height * 0.09).max(1.2), colour)));
    response
}

impl VersionsUi {
    /// "Mark as finished (locked)" on a free version, "Unlock…" on a locked one.
    pub(super) fn lock_command(&mut self, ui: &mut egui::Ui, project: &mut Project, id: &str, writable: bool) {
        if project.version(id).is_some_and(Version::is_locked) {
            if ui
                .add_enabled(writable, egui::Button::new("Unlock…"))
                .on_hover_text("Allow this version to be saved over or deleted again")
                .clicked()
            {
                self.confirm_unlock = Some(id.to_owned());
                ui.close();
            }
        } else if ui
            .add_enabled(writable, egui::Button::new("Mark as finished (locked)"))
            .on_hover_text("Protect this version. It cannot be saved over or deleted until you unlock it")
            .clicked()
        {
            if let Err(e) = project.lock_version(id) {
                self.problem = Some(e.to_string());
            }
            ui.close();
        }
    }

    /// Unlocking takes away a protection, so it asks first.
    pub(super) fn unlock_form(&mut self, ctx: &egui::Context, project: &mut Project) {
        let Some(id) = self.confirm_unlock.clone() else { return };
        let Some(name) = project.version(&id).filter(|v| v.is_locked()).map(|v| v.name.clone()) else {
            // Deleted or unlocked from another window while the question was open.
            self.confirm_unlock = None;
            return;
        };
        let answer = Self::confirm(
            ctx,
            "Unlock version",
            &format!("Unlock \"{name}\"?"),
            "It is marked Finished (locked). Unlocked, it can be saved over or deleted again, and its state is cleared.",
            "Unlock",
        );
        if let Some(yes) = answer {
            if yes && let Err(e) = project.unlock_version(&id) {
                self.problem = Some(e.to_string());
            }
            self.confirm_unlock = None;
        }
    }
}
