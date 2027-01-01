//! What the editor says about how differences are measured: the notice of a
//! paused reference, and the choice of what the difference steps stop at.

use crate::EditorWindow;

/// The status bar's chip while the reference is paused. A file without a
/// project has it too: an unseen pause would hide changes.
const PAUSED: &str = "reference paused";
pub(crate) const PAUSED_TIP: &str = "No differences are shown, because the reference is paused. Click to show them again.";

/// A compare window pane's title: what the side is measured against, and that it is paused.
pub(crate) fn against(reference: &str, paused: bool) -> String {
    if paused { format!("against {reference} (paused)") } else { format!("against {reference}") }
}

impl EditorWindow {
    /// What the status bar says of a pause, while there is one.
    pub(crate) fn pause_status(&self) -> Option<&'static str> {
        self.grid.image.reference_paused().then_some(PAUSED)
    }

    /// Choose what first, previous, next and last difference stop at, and keep it for next time.
    pub(crate) fn set_steps_original_only(&mut self, on: bool) {
        self.settings.diff_steps_original_only = on;
        self.grid.steps_original_only = on;
        self.settings.save();
        let stops = if on { "differences from the Original only" } else { "differences from the reference in use" };
        self.grid.note = Some(format!("difference steps stop at {stops}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::settings::Settings;
    use crate::chrome::Cmd;

    #[test]
    fn a_pause_shows_in_the_status_text_and_goes_with_the_command() {
        let ctx = eframe::egui::Context::default();
        let mut a = crate::tests::app(&ctx);
        a.grid.image.write(16, &[7]);
        assert_eq!(a.pause_status(), None);
        assert!(!a.chrome_state(true).reference_paused);

        a.run(&ctx, Cmd::PauseReference(true));
        assert_eq!(a.pause_status(), Some("reference paused"));
        assert!(a.chrome_state(true).reference_paused);
        assert_eq!(a.grid.note.as_deref(), Some("reference paused: no differences are shown"));
        assert!(a.grid.diffs().is_empty());
        assert_eq!(a.grid.image.changed_bytes(), 1, "a file without a project still counts as edited");
        assert_eq!(against("Stage 1", true), "against Stage 1 (paused)");

        a.run(&ctx, Cmd::PauseReference(false));
        assert_eq!(a.pause_status(), None);
        assert_eq!(a.grid.diffs().runs(), &[16..17]);
        assert_eq!(against("Stage 1", false), "against Stage 1");
    }

    #[test]
    fn the_choice_for_difference_steps_is_a_setting_that_survives_a_save() {
        let ctx = eframe::egui::Context::default();
        let mut a = crate::tests::app(&ctx);
        assert!(!a.settings.diff_steps_original_only && !a.grid.steps_original_only);
        a.run(&ctx, Cmd::StepsOriginalOnly(true));
        assert!(a.settings.diff_steps_original_only && a.grid.steps_original_only && a.chrome_state(true).steps_original_only);
        assert_eq!(a.grid.note.as_deref(), Some("difference steps stop at differences from the Original only"));

        let saved = serde_json::to_string(&a.settings).unwrap();
        assert!(saved.contains(r#""diffStepsOriginalOnly":true"#), "{saved}");
        assert!(serde_json::from_str::<Settings>(&saved).unwrap().diff_steps_original_only);
        // An older file has no such key, and a value that does not read costs only this choice.
        assert!(!serde_json::from_str::<Settings>(r#"{"descending":true}"#).unwrap().diff_steps_original_only);
        let odd: Settings = serde_json::from_str(r#"{"descending":true,"diffStepsOriginalOnly":"maybe"}"#).unwrap();
        assert!(odd.descending && !odd.diff_steps_original_only);
    }
}
