//! Controls for what the differences are measured against: the reference
//! pause, and difference steps that stop at the Original only.

use super::{Action, Cmd, Ico, State, flat, group, icon_colour, k, key_hints, semibold, small, stack};
use eframe::egui::{self, Align2, Vec2};

const PAUSE_TIP: &str = "Hide the differences for a moment: the hex view, the 2D view and the maps show the data as if it were compared with nothing. Click again for the same reference";
const PAUSE: &str = "Pause reference";
const ORIGINAL_ONLY: &str = "Steps against the Original only";
const ORIGINAL_ONLY_TIP: &str = "First, previous, next and last difference stop only where the data differs from the Original. A place that differs only from a chosen reference is passed over";

/// The last group of the editor's Hex view tab. It is last because the tab is
/// as wide as a small window: a group put before the others would push them
/// out of sight there.
pub(super) fn controls(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    group(ui, "Reference", |ui| {
        stack(ui, |ui| {
            pause(ui, st.reference_paused, out);
            if small(ui, Ico::Badge("O"), ORIGINAL_ONLY, ORIGINAL_ONLY_TIP, st.steps_original_only, true) {
                out.push(Cmd::StepsOriginalOnly(!st.steps_original_only));
            }
        });
    });
}

/// The pause switch, on the editor's ribbon and the compare window's.
pub(crate) fn pause(ui: &mut egui::Ui, paused: bool, out: &mut Vec<Cmd>) {
    let tip = key_hints(ui)(Action::PauseReference, PAUSE_TIP);
    if small(ui, Ico::Badge("II"), PAUSE, &tip, paused, true) {
        out.push(Cmd::PauseReference(!paused));
    }
}

/// On the toolbar under the hex view, beside the switch between current and
/// original values: there it shows on every ribbon tab, in the warning colour
/// while the reference is paused.
pub(super) fn pause_tool(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let k = k();
    let (resp, rect) = flat(ui, Vec2::new(26.0, 22.0) * k, st.reference_paused, true, PAUSE);
    let colour = if st.reference_paused { crate::theme::pal().warning() } else { icon_colour(true) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "II", semibold(12.0 * k), colour);
    if resp.on_hover_text(key_hints(ui)(Action::PauseReference, PAUSE_TIP)).clicked() {
        out.push(Cmd::PauseReference(!st.reference_paused));
    }
}

/// On the toolbar under the hex view, beside the difference arrows it changes.
pub(super) fn steps_tool(ui: &mut egui::Ui, st: &State, out: &mut Vec<Cmd>) {
    let k = k();
    let (resp, rect) = flat(ui, Vec2::new(26.0, 22.0) * k, st.steps_original_only, true, ORIGINAL_ONLY);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "O", semibold(12.0 * k), icon_colour(true));
    if resp.on_hover_text(ORIGINAL_ONLY_TIP).clicked() {
        out.push(Cmd::StepsOriginalOnly(!st.steps_original_only));
    }
}
