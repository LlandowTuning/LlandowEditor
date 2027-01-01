use super::*;
use crate::theme::{self, ThemeKind};

const SOURCE: &str =
    r"C:\Projects\Workshop\Customer projects\December 2026\Diagnostic imports\Golf-test-drive-file-with-a-long-name-0123456789-run-04.bin";

pub(super) fn mismatch(s: &mut State) {
    let id = s.ui.selected.clone().unwrap();
    crate::services::ident::apply(&mut s.project, &evidence::matched("AA123")).unwrap();
    crate::services::ident::apply_version(&mut s.project, &id, &evidence::matched("BB987")).unwrap();
    s.ui.refresh();
}

#[test]
fn scaled_desktops_keep_actions_and_selected_import_details_accessible() {
    // Physical desktop sizes. Run the same layout checks without a GPU
    // in the normal test suite, and save the frames in render-tests.
    for (width, height, scale, theme, body) in [
        (1440., 900., 1.25, ThemeKind::Light, theme::BODY_SIZE),
        (1366., 768., 1.5, ThemeKind::Dark, 18.),
        (1280., 960., 2., ThemeKind::HighContrast, 24.),
    ] {
        let mut h = with_path(scaled(egui::vec2(width, height) / scale, scale), Path::new(SOURCE));
        mismatch(h.state_mut());
        theme::apply_look(&h.ctx, theme, body);
        h.run();
        h.run();
        assert_toolbar(&h);
        #[cfg(feature = "render-tests")]
        let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        for (label, file) in [("Save version…", "main"), (SOURCE, "path"), ("different ECU", "ecu"), ("Checksum blocks", "integrity")] {
            if file != "main" {
                h.get_by_label_contains(label).scroll_to_me();
                h.run();
                h.run();
                assert_wrapped(&h, label);
            }
            #[cfg(feature = "render-tests")]
            h.render().unwrap().save(out.join(format!("versions-{}-{file}.png", scale * 100.))).unwrap();
        }
        h.get_by_label("Copy path").scroll_to_me();
        h.run();
        h.run();
        assert_wrapped(&h, "Copy path");
        h.get_by_label("Copy path").click_accesskit();
        h.step();
        assert!(h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s.ends_with(SOURCE))));
    }
}

fn assert_toolbar(h: &egui_kittest::Harness<'_, State>) {
    let screen = h.ctx.content_rect();
    let mut rects = Vec::new();
    for label in ["Unsaved edits", "Golf · Workshop project"] {
        if let Some(node) = h.query_by_label(label) {
            rects.push((label, node.rect()));
        }
    }
    for label in [
        "With notes",
        "Search",
        "As tree",
        "Discard edits…",
        "Close versions",
        "Save version…",
        "Import file…",
        "More",
        "Open in new hex window",
        "Compare",
        "Work from this",
        "Comments",
    ] {
        let mut rect = h.get_by_label(label).rect();
        // AccessKit reports the text field alone. Include the search icon,
        // clear button and margins on either side of it.
        if label == "Search" {
            rect = rect.expand2(egui::vec2(27., 0.));
        }
        assert!(screen.contains_rect(rect), "{label} outside {screen:?} at {rect:?}");
        for (other, area) in &rects {
            assert!(!rect.intersects(*area), "{label} at {rect:?} overlaps {other} at {area:?}");
        }
        rects.push((label, rect));
    }
}

// egui's AccessKit labels retain the full text even when it is cut
// off. Check the rendered glyph bounds as well as the accessible label.
fn assert_wrapped(h: &egui_kittest::Harness<'_, State>, needle: &str) {
    let (text, clip) = h
        .output()
        .shapes
        .iter()
        .find_map(|paint| match &paint.shape {
            egui::Shape::Text(t) if t.galley.text().contains(needle) => Some((t, paint.clip_rect.intersect(h.ctx.content_rect()))),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {needle:?} after scrolling"));
    let bounds = text.visual_bounding_rect();
    assert!(clip.intersects(bounds), "{needle:?} should be visible in {clip:?} after scrolling");
    assert!(
        !text.galley.elided && bounds.left() >= clip.left() - 1. && bounds.right() <= clip.right() + 1.,
        "{needle:?} should wrap, got {bounds:?} in {clip:?}"
    );
}
