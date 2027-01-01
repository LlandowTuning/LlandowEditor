use super::*;
use crate::services::converting::OlsImport;
use crate::windows::workspace_tests::harness;
use egui_kittest::kittest::Queryable;
use std::time::{Duration, Instant};

const QUESTION: &str = "An import is running: 2 files are not yet imported. Stop it and close?";

#[test]
fn closing_asks_first_only_while_an_import_is_under_way() {
    let mut h = harness();
    let (job, release) = OlsImport::held_for_test(["a.ols", "b.ols"]);
    h.state_mut().first.tools.ols_import = Some(job);

    // The Exit command is held. Cancel leaves the import alone.
    h.state_mut().first.asks.push(Ask::Exit);
    h.run_steps(3);
    h.get_by_label(QUESTION);
    assert!(!h.state().exit_requested);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label(QUESTION).is_none());
    assert_eq!(h.state().first.tools.ols_import.as_ref().unwrap().unfinished(), Some(2));

    // The window's own close button is held too.
    h.input_mut().viewports.get_mut(&ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
    h.step();
    assert!(h.output().viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::CancelClose));
    h.run_steps(2);
    h.get_by_label(QUESTION);

    // Stop and close: the program waits for the file that is under way.
    h.get_by_label("Stop and close").click();
    h.run_steps(3);
    h.get_by_label("Stopping the import");
    assert!(!h.state().exit_requested);
    drop(release);
    let start = Instant::now();
    while !h.state().exit_requested {
        assert!(start.elapsed() < Duration::from_secs(20), "the import never stopped");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }

    // The run has ended and its results are still there: nothing more is asked.
    h.run_steps(3);
    assert!(h.state().first.tools.ols_import.as_ref().is_some_and(|job| !job.running()));
    assert_eq!(h.state().leaving, Leaving::No);
    assert!(h.query_by_label(QUESTION).is_none() && h.query_by_label("Stopping the import").is_none());
    assert!(h.state().exit_requested, "closing goes on, and is not held a second time");
}
