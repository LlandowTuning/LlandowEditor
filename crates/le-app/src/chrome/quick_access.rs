//! Frequently used commands on the title bar, independent of the selected ribbon tab.

use super::*;

/// Keep the same actions in the same order when a smaller window needs icons only.
pub(super) fn show(ui: &mut egui::Ui, st: &State, width: f32, title_width: f32, out: &mut Vec<Cmd>) {
    use crate::maps_ui::icons::Icon;

    enum Symbol {
        Glyph(char),
        Drawing(Icon),
    }
    let hint = key_hints(ui);
    let clipboard_tip = |text: &str, key| {
        let keys = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
        format!("{text}  ({})", ui.ctx().format_shortcut(&keys))
    };
    let buttons = [
        (
            Cmd::Undo,
            Symbol::Glyph(icon::UNDO),
            "Undo",
            st.undo.as_ref().map_or_else(|| "Nothing to undo".into(), |l| hint(Action::Undo, &format!("Undo {l}"))),
        ),
        (
            Cmd::Redo,
            Symbol::Glyph(icon::REDO),
            "Redo",
            st.redo.as_ref().map_or_else(|| "Nothing to redo".into(), |l| hint(Action::Redo, &format!("Redo {l}"))),
        ),
        (Cmd::Copy, Symbol::Drawing(Icon::Copy), "Copy", clipboard_tip("Copy selected cells or the current cell", egui::Key::C)),
        (Cmd::Paste, Symbol::Drawing(Icon::Paste), "Paste", clipboard_tip("Preview a paste at the cursor", egui::Key::V)),
        (Cmd::Find, Symbol::Glyph(icon::FIND), "Find", hint(Action::Find, "Find and replace")),
        (Cmd::GoTo, Symbol::Glyph(icon::GOTO), "Go to", hint(Action::GoTo, "Go to an address")),
        (Cmd::MapList, Symbol::Glyph(icon::MAP), "Map list", "Show or hide the map list".into()),
        (Cmd::DetectMaps, Symbol::Glyph(icon::FIND_MAPS), "Find maps", crate::maps_ui::DETECT_TIP.into()),
        (
            Cmd::SaveVersion,
            Symbol::Glyph(icon::SAVE),
            "Save version",
            hint(Action::SaveVersion, "Save the working copy as a named project version"),
        ),
    ];
    let k = k();
    let font = FontId::proportional(11.5 * k);
    let widths = buttons
        .each_ref()
        .map(|(_, _, label, _)| ui.painter().layout_no_wrap((*label).to_owned(), font.clone(), pal().ink).size().x + 30.0 * k);
    // Leave room for the project name and a draggable gap before it.
    let labelled = widths.iter().sum::<f32>() + 104.0 * k <= (width - title_width.min(280.0 * k)) / 2.0;
    for ((cmd, symbol, label, tip), w) in buttons.into_iter().zip(widths) {
        let enabled = st.availability.allows(&cmd);
        if matches!(cmd, Cmd::Copy | Cmd::Find | Cmd::MapList | Cmd::SaveVersion) {
            let (line, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0 * k), Sense::hover());
            ui.painter().vline(line.center().x, line.y_range(), Stroke::new(1.0, pal().border));
        }
        let name = format!("Quick {}", label.to_lowercase());
        let checked = cmd == Cmd::MapList && st.map_list;
        let (resp, rect) = flat(ui, Vec2::new(if labelled { w } else { 28.0 * k }, 26.0 * k), checked, enabled, &name);
        let at = if labelled { rect.left_center() + Vec2::new(13.0 * k, 0.0) } else { rect.center() };
        let colour = icon_colour(enabled);
        match symbol {
            Symbol::Glyph(c) => {
                let size = if matches!(c, icon::MAP | icon::FIND_MAPS) { 15.0 } else { 13.0 };
                ribbon::paint_icon(ui, at, c, size * k, colour);
            }
            Symbol::Drawing(icon) => {
                crate::maps_ui::icons::paint(ui.painter(), Rect::from_center_size(at, Vec2::splat(17.0 * k)), icon, colour)
            }
        }
        if labelled {
            ui.painter().text(rect.left_center() + Vec2::new(24.0 * k, 0.0), Align2::LEFT_CENTER, label, font.clone(), ink(enabled));
        }
        if resp.on_hover_text(tip).clicked() && enabled {
            out.push(cmd);
        }
    }
}
