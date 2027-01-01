//! What the hex view's differences are measured against, beyond the choice of
//! a reference: difference steps that stop only at differences from the marked
//! Original, and a reference that is paused for a while.

use super::*;

impl HexGrid {
    /// The runs the difference steps walk. Against the Original only, a place
    /// that differs from a chosen reference alone is passed over. They are
    /// worked out when a step is made after the image changed, never on the frame.
    pub(super) fn step_diffs(&mut self) -> &Diffs {
        // The Original and the baseline are one buffer until a reference is chosen or paused.
        if !self.steps_original_only || std::ptr::eq(self.image.original(), self.image.baseline()) {
            return self.diffs();
        }
        let revision = self.image.revision();
        if self.original_diffs.1 != Some(revision) {
            self.original_diffs = (Diffs::compute(self.image.data(), self.image.original()), Some(revision));
        }
        &self.original_diffs.0
    }

    /// What a difference step is measured against, as the status line names it.
    pub(super) fn steps_against(&self) -> String {
        if self.steps_original_only {
            return "the Original only".into();
        }
        let label = self.image.baseline_label();
        if label.starts_with("Original") { format!("the {label}") } else { format!("the {}", label.to_ascii_lowercase()) }
    }

    /// Stop showing differences for a while, or show them again against the
    /// same reference. A filter on rows with differences follows, as it does
    /// for another reference.
    pub(crate) fn pause_reference(&mut self, paused: bool) {
        if self.image.pause_reference(paused) {
            self.refilter_differences();
        }
    }

    /// The same, asked for by the operator: the status line says what happened.
    pub(crate) fn ask_reference_pause(&mut self, paused: bool) {
        self.pause_reference(paused);
        self.note = Some(if paused { "reference paused: no differences are shown" } else { "reference shown again" }.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Original is all zero. The reference differs from it at 8, the working data at 32.
    fn compared() -> (HexGrid, Vec<u8>) {
        let mut g = HexGrid::new(le_core::Image::new(vec![0; 64]));
        g.image.write(32, &[9]);
        let mut reference = vec![0; 64];
        reference[8] = 5;
        g.set_sources(&[0; 64], reference.clone(), true);
        (g, reference)
    }

    #[test]
    fn steps_against_the_original_pass_over_what_differs_only_from_the_reference() {
        let (mut g, _) = compared();
        g.step_difference(DiffStep::Next);
        assert_eq!(g.cursor, 8, "against the reference, the place the reference differs is a stop");
        assert_eq!(g.note.as_deref(), Some("difference 1 of 2, 1 byte at 00000008, against the reference"));

        g.move_cursor(0, false);
        g.steps_original_only = true;
        g.step_difference(DiffStep::Next);
        assert_eq!(g.cursor, 32);
        assert_eq!(g.note.as_deref(), Some("difference 1 of 1, 1 byte at 00000020, against the Original only"));
        g.step_difference(DiffStep::Next);
        assert_eq!(g.note.as_deref(), Some("no later difference from the Original only"));
        g.step_difference(DiffStep::First);
        assert_eq!(g.cursor, 32);

        // An edit that puts the Original's value back leaves nothing to stop at.
        g.image.write(32, &[0]);
        g.step_difference(DiffStep::First);
        assert_eq!(g.note.as_deref(), Some("no differences from the Original only"));
    }

    #[test]
    fn a_pause_hides_the_differences_and_the_same_reference_comes_back() {
        let (mut g, reference) = compared();
        assert_eq!(g.diffs().runs(), &[8..9, 32..33]);
        g.show_difference_rows();
        assert!(g.difference_rows_only());

        g.ask_reference_pause(true);
        assert!(g.diffs().is_empty());
        assert!(!g.difference_rows_only(), "with nothing to show, every row is back");
        assert_eq!(g.note.as_deref(), Some("reference paused: no differences are shown"));
        g.step_difference(DiffStep::Next);
        assert_eq!(g.note.as_deref(), Some("no differences from the reference (paused)"));
        // The Original is not the reference: steps against it go on through a pause.
        g.steps_original_only = true;
        g.step_difference(DiffStep::First);
        assert_eq!(g.cursor, 32);
        g.steps_original_only = false;

        g.ask_reference_pause(false);
        assert_eq!(g.diffs().runs(), &[8..9, 32..33]);
        assert_eq!(g.image.reference(), Some(&reference[..]));
    }
}
