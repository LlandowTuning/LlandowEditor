//! Shared Llandow native window controls and appearance.
#![forbid(unsafe_code)]
pub mod dialog;
pub mod ribbon;
pub mod theme;

/// UI tests stop on the first settled frame. Allow extra repaints when a busy
/// machine needs more than the four frames egui_kittest gives by default.
#[cfg(test)]
fn test_harness<S>() -> egui_kittest::HarnessBuilder<S> {
    egui_kittest::Harness::builder().with_max_steps(32)
}
