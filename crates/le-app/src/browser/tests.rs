use super::*;

mod deleted;
mod network;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::index::keys;
use le_core::project::Project;
use std::time::{Duration, Instant};

fn wait_for_details<S: 'static>(h: &mut Harness<'static, (Browser, S)>) {
    let start = Instant::now();
    while h.state().0.preview.facts().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(15), "preview did not finish");
        std::thread::sleep(Duration::from_millis(1));
        h.step();
    }
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn projects() -> Temp {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("lt-browser-test-{}-{n}", std::process::id()));
    let mut golf = Project::create(&root.join("Golf.ltproj"), "Golf GTD", vec![1; 32]).unwrap();
    golf.set_property(keys::MAKE, "Volkswagen").unwrap();
    golf.set_property(keys::LICENCE_PLATE, "CU12 ABC").unwrap();
    let mut a4 = Project::create(&root.join("customers/A4.ltproj"), "A4 Avant", vec![2; 32]).unwrap();
    a4.set_property(keys::MAKE, "Audi").unwrap();
    Temp(root)
}

fn harness(root: &Path) -> Harness<'static, (Browser, Option<PathBuf>)> {
    let mut b = Browser::new(Some(root.to_path_buf()), None, default_columns(), None, false);
    b.wait_for_refresh();
    // The theme brings the icon font the toolbar and the details draw with.
    crate::test_harness().with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, opened): &mut (Browser, Option<PathBuf>)| {
            if let Action::Open(p) = b.show(ui, false) {
                *opened = Some(p);
            }
        },
        (b, None),
    )
}

#[test]
fn delete_asks_first_and_properties_save_from_the_list() {
    let t = projects();
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    let mut h = crate::test_harness().with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, last): &mut (Browser, Vec<String>)| match b.show(ui, false) {
            Action::Delete(p) => last.push(format!("delete {}", p.display())),
            Action::SaveProperties(p, v) => last.push(format!("save {} {:?}", p.display(), v.get(keys::MAKE))),
            _ => {}
        },
        (b, Vec::new()),
    );
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    // Every property shows, the empty ones as a dash.
    assert!(h.get_all_by_label("CU12 ABC").count() >= 2, "in the list and the details");
    assert!(h.get_all_by_label("Engine code").count() >= 1);
    // Delete asks; Keep it does nothing.
    h.get_by_label("Delete…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label_contains("You can restore it from there");
    h.get_by_label("Keep it").click();
    crate::tests::settled(&mut h);
    assert!(h.state().1.is_empty());
    h.get_by_label("Delete…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Delete it").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [format!("delete {}", t.0.join("Golf.ltproj").display())]);
    // Properties opens the tabs filled in; Save hands them to the app.
    h.state_mut().1.clear();
    h.get_by_label("Properties…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Save").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [format!("save {} Some(\"Volkswagen\")", t.0.join("Golf.ltproj").display())]);
}

#[test]
fn deleted_project_instructions_survive_refresh_and_identify_both_folder_names() {
    let t = projects();
    let original = t.0.join("customers/A4.ltproj");
    let mut app = crate::tests::app(&egui::Context::default());
    app.settings.projects_root = Some(t.0.clone());
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    b.selected = Some("customers/A4.ltproj".into());
    b.at_version = Some("old version".into());
    app.browser = Some(b);
    app.delete_project(original.clone());
    let mut b = app.browser.take().unwrap();
    assert!(b.problem.is_none(), "{:?}", b.problem);
    assert!(b.selected.is_none() && b.at_version.is_none());
    b.wait_for_refresh();
    assert_eq!(names(&mut b), ["Golf GTD"]);
    let moved = std::fs::read_dir(t.0.join(le_core::project::DELETED_DIR)).unwrap().next().unwrap().unwrap().path();
    assert!(moved.file_name().unwrap().to_string_lossy().starts_with("A4.ltproj.deleted-"));
    let mut h = crate::test_harness().with_size([1200., 760.]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, b: &mut Browser| {
            b.show(ui, false);
        },
        b,
    );
    crate::tests::settled(&mut h);
    h.get_by_label_contains(&moved.display().to_string());
    h.get_by_label_contains(&original.display().to_string());
    h.get_by_label_contains("To bring it back, choose Deleted projects");
    h.get_by_label("Dismiss restore instructions").click();
    crate::tests::settled(&mut h);
    assert!(h.state().restore_hint.is_none());
}

#[test]
fn a_project_open_in_a_window_does_not_open_again() {
    let t = projects();
    let golf = t.0.join("Golf.ltproj");
    let a4 = t.0.join("customers").join("A4.ltproj");
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    b.open_here = Some(golf.clone());
    b.open_elsewhere = vec![a4.clone()];
    let mut h = crate::test_harness().with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, seen): &mut (Browser, Vec<String>)| match b.show(ui, true) {
            Action::Nothing => {}
            Action::Open(p) => seen.push(format!("open {}", p.display())),
            Action::OpenNewWindow(p) => seen.push(format!("new {}", p.display())),
            Action::ShowWindow(p) => seen.push(format!("show {}", p.display())),
            Action::Close => seen.push("close".into()),
            _ => seen.push("other".into()),
        },
        (b, Vec::new()),
    );
    h.set_size(egui::vec2(1200.0, 600.0));
    crate::tests::settled(&mut h);
    // Open in another window: only "Show its window", and Enter shows it too.
    h.get_by_label("A4 Avant").click();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Open").is_none() && h.query_by_label("Open in a new window").is_none());
    h.get_by_label("Show its window").click();
    crate::tests::settled(&mut h);
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [format!("show {}", a4.display()), format!("show {}", a4.display())]);
    // Open in this window: back to it.
    h.state_mut().1.clear();
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Back to it").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, ["close".to_string()]);
    // Neither open: Open, or Open in a new window.
    h.state_mut().0.open_elsewhere.clear();
    h.state_mut().1.clear();
    h.get_by_label("A4 Avant").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Open in a new window").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [format!("new {}", a4.display())]);
}

#[test]
fn workspace_opens_a_second_version_and_targets_existing_windows_by_version() {
    let t = projects();
    let golf = t.0.join("Golf.ltproj");
    let (original, stage) = {
        let mut p = Project::open(&golf).unwrap();
        let root = p.root_version_id().to_owned();
        let stage = p.import_version(&root, 0, vec![2; 32], le_core::project::VersionProps::named("Stage 2")).unwrap();
        (root, stage)
    };
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    b.workspace = true;
    b.selected = Some("Golf.ltproj".into());
    let mut h = crate::test_harness().with_size(egui::vec2(1040., 750.)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, opened): &mut (Browser, Vec<(PathBuf, String)>)| {
            if let Action::OpenVersionWindow(path, id) = b.show(ui, false) {
                opened.push((path, id));
            }
        },
        (b, Vec::new()),
    );
    crate::tests::settled(&mut h);
    h.get_by_label("Original").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Open").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [(golf.clone(), original.clone())]);
    h.state_mut().1.clear();
    h.get_by_label("Open in new hex window").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, [(golf.clone(), original.clone())]);
    let b = &mut h.state_mut().0;
    b.open_elsewhere.push(golf.clone());
    b.open_editors.push(crate::workspace::OpenEditor {
        id: 3,
        root: golf.clone(),
        version_id: original.clone(),
        dirty: true,
        ..Default::default()
    });
    crate::tests::settled(&mut h);
    h.get_by_label("Go to window").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Stage 2").click();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Open at this version").is_none());
    h.get_by_label("Open in new hex window").click();
    crate::tests::settled(&mut h);
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert_eq!(&h.state().1[1..], [(golf.clone(), original), (golf.clone(), stage.clone()), (golf, stage)]);
}

#[test]
fn project_toolbar_routes_each_import_to_its_own_picker() {
    let b = Browser::new(None, None, default_columns(), None, false);
    let mut h = crate::test_harness().with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, actions): &mut (Browser, Vec<Action>)| {
            let action = b.show(ui, false);
            if !matches!(action, Action::Nothing) {
                actions.push(action);
            }
        },
        (b, Vec::new()),
    );
    crate::tests::settled(&mut h);
    h.get_by_label("New project…").click();
    crate::tests::settled(&mut h);
    for label in ["WinOLS projects (.ols)…", "WinOLS folder…", "Project folder (.ltproj)…", "LOW/HIGH chip files…"] {
        assert!(h.query_by_label(label).is_none());
        h.get_by_label("Import project…").click();
        crate::tests::settled(&mut h);
        h.get_by_label(label).click();
        crate::tests::settled(&mut h);
    }
    assert!(matches!(
        h.state().1.as_slice(),
        [Action::NewProject, Action::ImportOls, Action::ImportOlsFolder, Action::Import, Action::NewChips]
    ));
}

#[test]
fn narrow_project_toolbar_keeps_commands_and_search_on_screen() {
    let t = projects();
    let mut h = harness(&t.0);
    for (width, body) in [(640., 18.), (880., 24.), (1200., 14.)] {
        h.set_size(egui::vec2(width, 680.));
        crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Light, body);
        crate::tests::settled(&mut h);
        let mut controls = Vec::new();
        for label in ["Change folder…", "New project…", "Import project…", "Refresh", "Columns…", "Export list as CSV…"] {
            let rect = h.get_by_label(label).rect();
            assert!(h.ctx.content_rect().contains_rect(rect), "{label} outside screen at {rect:?} on {width}");
            assert!(controls.iter().all(|&other| !rect.intersects(other)), "{label} overlaps another command at {rect:?}");
            controls.push(rect);
        }
        let search = h.get_by_role(egui::accesskit::Role::TextInput).rect();
        assert!(h.ctx.content_rect().contains_rect(search));
        assert!(controls.iter().all(|&other| !search.intersects(other)));
    }
}

#[test]
fn the_exported_list_is_the_one_shown() {
    let t = projects();
    let mut h = harness(&t.0);
    crate::tests::settled(&mut h);
    let rows = |h: &mut egui_kittest::Harness<'static, (Browser, Option<PathBuf>)>| {
        let text = h.state_mut().0.list_csv();
        text.split("\r\n").skip(1).filter(|l| !l.is_empty()).map(|l| l.split(',').next().unwrap().to_owned()).collect::<Vec<_>>()
    };
    h.state_mut().0.sort = le_core::index::Column::Name;
    h.state_mut().0.descending = false;
    h.state_mut().0.rows_stale = true;
    let all = rows(&mut h);
    assert!(all.len() > 1);
    h.state_mut().0.descending = true;
    h.state_mut().0.rows_stale = true;
    let reversed: Vec<_> = all.iter().rev().cloned().collect();
    assert_eq!(rows(&mut h), reversed);
    h.state_mut().0.query = "golf".into();
    h.state_mut().0.rows_stale = true;
    assert_eq!(rows(&mut h), ["\"Golf GTD\""]);
    h.state_mut().0.query = "nothing like this".into();
    h.state_mut().0.rows_stale = true;
    assert!(rows(&mut h).is_empty());
}

#[test]
fn lists_searches_and_opens() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1200.0, 600.0));
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD");
    h.get_by_label("A4 Avant");
    h.get_by_label("CU12 ABC");

    // Instant search: typing narrows the list.
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("audi");
    crate::tests::settled(&mut h);
    assert_eq!(h.state_mut().0.rows().len(), 1);
    assert!(h.query_by_label("Golf GTD").is_none());

    // Select, then open from the details pane.
    h.get_by_label("A4 Avant").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Open").click();
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1.as_deref(), Some(t.0.join("customers").join("A4.ltproj").as_path()));
}

#[test]
fn sorting_by_header_and_hiding_columns() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1200.0, 600.0));
    crate::tests::settled(&mut h);
    h.get_by_label("Name").click();
    crate::tests::settled(&mut h);
    let names = |b: &mut Browser| {
        let rows = b.rows().to_vec();
        rows.iter().map(|&i| b.entries()[i].name().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(names(&mut h.state_mut().0), ["A4 Avant", "Golf GTD"]);
    h.get_by_label("Name").click();
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0), ["Golf GTD", "A4 Avant"]);
    assert!(h.state().0.layout_changed);

    let b = &mut h.state_mut().0;
    b.columns.iter_mut().find(|(c, _)| *c == Column::LicencePlate).unwrap().1 = false;
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("CU12 ABC").is_none(), "a hidden column is not drawn");
}

#[test]
fn a_version_chosen_in_the_preview_opens_the_project_at_it() {
    let t = projects();
    let golf = t.0.join("Golf.ltproj");
    let (stage1, log) = {
        let mut p = Project::open(&golf).unwrap();
        let root = p.root_version_id().to_string();
        let v = p.import_version(&root, 0, vec![9; 32], le_core::project::VersionProps::named("Stage 1")).unwrap();
        p.set_property(crate::project::details::IMPORT_SOURCE, "C:\\reads\\golf-ori.bin").unwrap();
        p.set_property(crate::project::details::IMPORTED_BY, "alice").unwrap();
        let log = t.0.join("dyno.csv");
        std::fs::write(&log, b"x").unwrap();
        p.attach_file(Some(&v), &log).unwrap();
        (v, log)
    };
    let _ = log;
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    let mut h = crate::test_harness()
        .with_size(egui::vec2(1300.0, 700.0))
        .with_step_dt(1.0 / 60.)
        .with_context_setup(crate::theme::apply)
        .build_ui_state(
            |ui, (b, action): &mut (Browser, Option<Action>)| {
                let a = b.show(ui, false);
                if !matches!(a, Action::Nothing) {
                    *action = Some(a);
                }
            },
            (b, None),
        );
    crate::tests::settled(&mut h);
    let row = h.get_by_label("Golf GTD").rect().center();
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    wait_for_details(&mut h);
    // Import source, who, the checksum summary and linked files.
    h.get_by_label("golf-ori.bin");
    h.get_by_label("alice");
    h.get_by_label_contains("No checksum blocks defined");
    h.get_by_label("dyno.csv");
    // No version chosen: only plain Open.
    h.get_by_label("Open at this version").click();
    crate::tests::settled(&mut h);
    assert!(h.state().1.is_none());
    h.get_by_label("Open").click();
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::Open(path)) if path == &golf));
    h.state_mut().1 = None;
    // The version row (the linked file names it too).
    h.get_all_by_label("Stage 1").next().unwrap().click();
    crate::tests::settled(&mut h);
    h.get_by_label("Open").click();
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::OpenAt(path, id)) if path == &golf && id == &stage1));
    h.state_mut().1 = None;
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::OpenAt(path, id)) if path == &golf && id == &stage1));
    h.state_mut().1 = None;
    // Separate the double-click from the preceding button click.
    for _ in 0..30 {
        h.step();
    }
    h.hover_at(row);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: row,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
    }
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::OpenAt(path, id)) if path == &golf && id == &stage1));
    h.state_mut().1 = None;
    h.get_by_label("Open at this version").click();
    crate::tests::settled(&mut h);
    match &h.state().1 {
        Some(Action::OpenAt(path, v)) => {
            assert_eq!(path, &golf);
            assert_eq!(v, &stage1);
        }
        _ => panic!("expected OpenAt"),
    }
    // Choosing another project forgets the version.
    h.state_mut().1 = None;
    h.get_by_label("A4 Avant").click();
    crate::tests::settled(&mut h);
    assert!(h.state().0.at_version.is_none());
}

#[test]
fn changing_folder_drops_the_old_selection_facts_and_pending_actions() {
    let one = projects();
    let two = projects();
    let mut h = harness(&one.0);
    h.set_size(egui::vec2(1300.0, 700.0));
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Original").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Properties…").click();
    crate::tests::settled(&mut h);
    wait_for_details(&mut h);
    let browser = &mut h.state_mut().0;
    assert!(browser.editing.is_some() && browser.preview.facts().unwrap().is_some() && browser.at_version.is_some());
    // Both folders contain Golf.ltproj. No action should be retargeted to
    // the other Golf, including while the new index is still loading.
    browser.confirm_delete = browser.selected.clone();
    browser.set_root(Some(two.0.clone()), None);
    assert!(browser.preview.facts().unwrap().is_none() && browser.at_version.is_none() && browser.selected.is_none());
    assert!(browser.editing.is_none() && browser.confirm_delete.is_none());
    browser.wait_for_refresh();
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert!(h.state().1.is_none());
    h.get_by_label("No project selected");
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().1, Some(two.0.join("Golf.ltproj")));
}

/// The selected row's marks and text, over the fill it has in each theme.
#[test]
fn everything_in_the_selected_row_shows_in_every_theme() {
    use crate::selection_look::contrast;
    let t = projects();
    for kind in crate::theme::ThemeKind::ALL {
        let mut h = harness(&t.0);
        h.set_size(egui::vec2(1300., 700.));
        crate::theme::apply_look(&h.ctx, kind, crate::theme::BODY_SIZE);
        crate::tests::settled(&mut h);
        h.get_by_label("Golf GTD").click();
        crate::tests::settled(&mut h);
        for open in [false, true] {
            h.state_mut().0.open_here = open.then(|| t.0.join("Golf.ltproj"));
            crate::tests::settled(&mut h);
            let p = pal();
            let shapes = &h.output().shapes;
            let row: Vec<egui::Rect> = shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == p.select => Some(r.rect.intersect(s.clip_rect)),
                    _ => None,
                })
                .collect();
            let inside = |r: egui::Rect| row.iter().any(|row| row.contains(r.center()));
            let (mut names, mut icons) = (0, 0);
            for shape in shapes {
                // The icons are drawn as lines, the names as text.
                let (ink, least) = match &shape.shape {
                    egui::Shape::Text(t) if inside(t.visual_bounding_rect()) => {
                        names += 1;
                        let format = t.galley.job.sections[0].format.color;
                        (t.override_text_color.unwrap_or(if format == egui::Color32::PLACEHOLDER { t.fallback_color } else { format }), 4.5)
                    }
                    egui::Shape::Path(line) if inside(line.visual_bounding_rect()) => match line.stroke.color {
                        egui::epaint::ColorMode::Solid(ink) if !line.stroke.is_empty() => {
                            icons += 1;
                            (ink, 2.0)
                        }
                        _ => continue,
                    },
                    _ => continue,
                };
                let ratio = contrast(ink, p.select);
                assert!(ratio >= least, "{kind:?}, open {open}: {ink:?} has a contrast of {ratio}");
            }
            assert!(names > 1 && icons > 0, "{kind:?}: {names} names and {icons} icon lines");
        }
    }
}

/// Draws the project list with a project selected to a PNG in
/// `LT_RENDER_DIR` (the temp folder otherwise).
#[cfg(feature = "render-tests")]
#[test]
fn render_the_project_list() {
    let t = projects();
    {
        let mut p = Project::open(&t.0.join("Golf.ltproj")).unwrap();
        let root = p.root_version_id().to_string();
        let v = p.import_version(&root, 0, vec![9; 32], le_core::project::VersionProps::named("Stage 1")).unwrap();
        p.import_version(&v, 0, vec![8; 32], le_core::project::VersionProps::named("Stage 1, DPF off")).unwrap();
        for (k, v) in [
            (keys::MODEL, "Golf"),
            (keys::BUILD_YEAR, "2015"),
            (keys::ENGINE_CODE, "CUNA"),
            (keys::OUTPUT_PS, "184"),
            (keys::ECU_MAKER, "Bosch"),
            (keys::ECU_MODEL, "EDC17C64"),
            (keys::NOTES, "Customer wants economy over power."),
        ] {
            p.set_property(k, v).unwrap();
        }
    }
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    b.open_here = Some(t.0.join("customers").join("A4.ltproj"));
    let mut h = crate::test_harness().with_size(egui::vec2(1500.0, 1000.0)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, b: &mut Browser| {
            b.show(ui, true);
        },
        b,
    );
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Stage 1").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    let out = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    h.render().expect("a graphics adapter").save(out.join("project-list.png")).unwrap();
}

fn names(b: &mut Browser) -> Vec<String> {
    let rows = b.rows().to_vec();
    rows.iter().map(|&i| b.entries()[i].name().to_string()).collect()
}

#[test]
fn filtering_out_a_project_clears_its_preview_and_enter_requires_a_visible_selection() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1300., 700.));
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    wait_for_details(&mut h);
    h.get_by_label("Original").click();
    crate::tests::settled(&mut h);
    assert!(h.state().0.recording_target().unwrap().1.is_some());

    h.get_by_label("Filter Make").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Audi (1)").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Close").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    let b = &h.state().0;
    assert!(b.selected.is_none() && b.at_version.is_none());
    assert!(b.preview.facts().unwrap().is_none());
    assert!(b.selected_path().is_none() && b.recording_target().is_none());
    assert!(h.query_by_label("Properties…").is_none());
    assert_eq!(names(&mut h.state_mut().0), ["A4 Avant"]);
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    assert!(h.state().1.is_none());

    h.get_by_label("A4 Avant").click();
    crate::tests::settled(&mut h);
    h.key_press(egui::Key::Enter);
    crate::tests::settled(&mut h);
    let a4 = t.0.join("customers").join("A4.ltproj");
    assert_eq!(h.state().1.as_ref(), Some(&a4));
    assert_eq!(h.state().0.recording_target(), Some((a4, None)));
}

#[test]
fn recording_target_checks_new_filters_before_the_next_paint() {
    let t = projects();
    let mut h = harness(&t.0);
    let b = &mut h.state_mut().0;
    b.selected = Some("Golf.ltproj".into());
    let mut make = ColumnFilter::new(Column::Make);
    make.contains = "Volkswagen".into();
    b.set_filters(vec![make.clone()]);
    assert_eq!(b.recording_target(), Some((t.0.join("Golf.ltproj"), None)));
    b.rows();
    make.contains = "Audi".into();
    b.set_filters(vec![make]);
    assert!(b.recording_target().is_none());
    b.rows();
    assert!(b.selected.is_none());
}

#[test]
fn filtering_by_make_from_the_column_header() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1300.0, 700.0));
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0).len(), 2);

    // The header's filter button lists the makes with their counts.
    h.get_by_label("Filter Make").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Audi (1)");
    h.get_by_label("Volkswagen (1)").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0), ["Golf GTD"]);
    assert!(h.query_by_label("A4 Avant").is_none(), "the Audi row is gone");
    assert!(h.state().0.layout_changed, "filters are saved");
    h.get_by_label("Close").click();
    crate::tests::settled(&mut h);

    // The active filter shows as a chip; removing it brings the row back.
    h.get_by_label("Make: Volkswagen ×").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0).len(), 2);

    // "Contains" filters too, and combines with another column's filter.
    h.get_by_label("Filter Licence plate").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Contains").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Contains").type_text("cu12");
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0), ["Golf GTD"]);
    h.get_by_label("Close").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Clear filters").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0).len(), 2);
    assert!(h.state().0.filters.is_empty());

    // Saved filters come back, without the empty ones.
    let mut f = ColumnFilter::new(Column::Make);
    f.values.insert("Audi".into());
    h.state_mut().0.set_filters(vec![f, ColumnFilter::new(Column::Model)]);
    crate::tests::settled(&mut h);
    assert_eq!(names(&mut h.state_mut().0), ["A4 Avant"]);
    assert_eq!(h.state().0.filters.len(), 1);
}

#[test]
fn the_columns_window_adds_orders_and_restores_columns() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1400.0, 800.0));
    crate::tests::settled(&mut h);
    let header_count = |h: &Harness<'static, (Browser, Option<PathBuf>)>| h.query_all_by_label("Transmission").count();
    assert_eq!(header_count(&h), 0);

    // Tick Transmission: it is shown at the right, after OK.
    h.get_by_label("Columns…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_role_and_label(egui::Role::CheckBox, "Transmission").click();
    crate::tests::settled(&mut h);
    // Move it one place left, and show sizes in decimal.
    h.get_by_label("Move up").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Show sizes as decimal (otherwise hex)").click();
    crate::tests::settled(&mut h);
    h.get_by_label("OK").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    let b = &h.state().0;
    assert!(b.layout_changed);
    assert!(b.options.decimal_sizes);
    let shown: Vec<Column> = b.columns.iter().filter(|(_, s)| *s).map(|(c, _)| *c).collect();
    assert_eq!(shown[shown.len() - 2..], [Column::Transmission, Column::Modified]);
    assert!(header_count(&h) >= 1, "the new column's header is drawn");
    h.get_by_label("Filter Transmission");

    // Cancel throws changes away.
    h.get_by_label("Columns…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_role_and_label(egui::Role::CheckBox, "VIN").click();
    crate::tests::settled(&mut h);
    h.get_by_label("Cancel").click();
    crate::tests::settled(&mut h);
    assert!(!h.state().0.columns.contains(&(Column::Vin, true)));

    // Default puts the standard layout back.
    h.get_by_label("Columns…").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    h.get_by_label("Default").click();
    crate::tests::settled(&mut h);
    h.get_by_label("OK").click();
    crate::tests::settled(&mut h);
    crate::tests::settled(&mut h);
    assert_eq!(h.state().0.columns, default_columns());
    assert_eq!(h.state().0.options, ListOptions::default());
    assert!(h.query_by_label("Filter Transmission").is_none());
}

#[test]
fn saved_columns_are_tidied() {
    // Repeats dropped, the name always shown, new columns added hidden.
    let cols = tidy_columns(vec![(Column::Make, true), (Column::Name, false), (Column::Make, false)]);
    assert_eq!(cols[..2], [(Column::Make, true), (Column::Name, true)]);
    assert_eq!(cols.len(), Column::ALL.len());
    assert_eq!(cols.iter().filter(|(_, s)| *s).count(), 2);
    assert_eq!(tidy_columns(Vec::new()), default_columns());
    // Moving stays among the shown columns.
    let mut cols = default_columns();
    assert!(move_column(&mut cols, Column::Make, true));
    assert_eq!(cols[1].0, Column::Make);
    assert!(!move_column(&mut cols, Column::Name, true));
    assert!(!move_column(&mut cols, Column::Modified, false), "already last shown");
    show_column(&mut cols, Column::Vin);
    let shown: Vec<Column> = cols.iter().filter(|(_, s)| *s).map(|(c, _)| *c).collect();
    assert_eq!(shown.last(), Some(&Column::Vin));
}

#[test]
fn completed_import_reveals_the_last_saved_project_and_can_restore_filters() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1560., 720.));
    let paths = ["First.ltproj", "Last.ltproj"].map(|name| t.0.join(name));
    for path in &paths {
        Project::create(path, path.file_stem().unwrap().to_str().unwrap(), vec![1; 32]).unwrap();
    }
    let b = &mut h.state_mut().0;
    let mut filter = ColumnFilter::new(Column::Make);
    filter.contains = "Volkswagen".into();
    b.set_filters(vec![filter]);
    b.tab = Tab::Problems;
    b.query = "old search".into();
    b.at_version = Some("old version".into());
    b.import_finished(&paths, None);
    b.rows(); // A frame can run before the asynchronous import is indexed.
    assert_eq!(b.selected.as_deref(), Some("Last.ltproj"));
    b.wait_for_refresh();
    assert!(b.at_version.is_none() && !b.layout_changed);
    assert_eq!(b.selected_path().as_ref(), paths.last());
    assert_eq!(b.rows().len(), 4);
    crate::tests::settled(&mut h);
    h.get_by_label(&format!("Imported 2 projects into {}", t.0.display()));
    assert!(!h.state().0.import_result.as_ref().unwrap().reveal);
    h.get_by_label("Restore filters").click();
    crate::tests::settled(&mut h);
    let b = &mut h.state_mut().0;
    assert_eq!(b.tab, Tab::Problems);
    assert_eq!(b.query, "old search");
    assert_eq!(b.filters[0].contains, "Volkswagen");
    b.problem = Some("A separate error".into());
    b.refresh();
    b.wait_for_refresh();
    crate::tests::settled(&mut h);
    h.get_by_label("A separate error");
    h.get_by_label("Dismiss import result").click();
    crate::tests::settled(&mut h);
    h.get_by_label("A separate error");
    assert!(h.state().0.import_result.is_none());
}

#[test]
fn unsuccessful_imports_keep_per_file_errors_above_the_list_and_do_not_reset_search() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1150., 620.));
    let b = &mut h.state_mut().0;
    let saved = t.0.join("customers/A4.ltproj");
    let partial = "1 of 2 projects imported. Broken.ols — Invalid archive";
    b.import_finished(std::slice::from_ref(&saved), Some(partial.into()));
    b.wait_for_refresh();
    crate::tests::settled(&mut h);
    h.get_by_label(partial);
    assert_eq!(h.state().0.selected_path(), Some(saved));
    let b = &mut h.state_mut().0;
    b.query = "Golf".into();
    b.rows_stale = true;
    let errors = (0..200).map(|i| format!("Broken {i}.ols — Invalid archive")).collect::<Vec<_>>().join("\n");
    b.import_finished(&[], Some(errors));
    crate::tests::settled(&mut h);
    h.get_by_label("No projects imported");
    assert_eq!(h.state().0.query, "Golf");
    assert!(h.ctx.content_rect().contains_rect(h.get_by_label("Columns…").rect()));
    h.state_mut().0.clear_import_result();
    crate::tests::settled(&mut h);
    assert!(h.query_by_label("Dismiss import result").is_none());
}

#[test]
fn a_changed_project_updates_its_row_without_a_refresh() {
    let t = projects();
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    let golf = t.0.join("Golf.ltproj");
    let mut p = Project::open(&golf).unwrap();
    p.set_property(keys::ENGINE_CODE, "CUNA").unwrap();
    drop(p);
    b.project_changed(&golf);
    b.wait_for_refresh();
    let e = b.entries().iter().find(|e| e.name() == "Golf GTD").unwrap();
    assert_eq!(e.property(keys::ENGINE_CODE), "CUNA");
}

/// Gate the first disk read, then let later requests pass through normally.
fn hold_first_read(b: &mut Browser) -> (std::sync::mpsc::Receiver<PathBuf>, std::sync::mpsc::Sender<()>) {
    use std::sync::{Mutex, mpsc};
    let (started, reads) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let gate = Mutex::new(Some(wait));
    let ui = std::thread::current().id();
    b.preview.before_read = Some(Arc::new(move |project| {
        assert_ne!(std::thread::current().id(), ui);
        let first = gate.lock().unwrap().take();
        let _ = started.send(project.to_owned());
        if let Some(wait) = first {
            wait.recv_timeout(Duration::from_secs(15)).unwrap();
        }
    }));
    (reads, release)
}

#[test]
fn a_blocked_preview_does_not_delay_enter_or_queue_intermediate_selections() {
    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1300.0, 700.0));
    crate::tests::settled(&mut h);
    let (reads, release) = hold_first_read(&mut h.state_mut().0);
    let first = t.0.join("Golf.ltproj");
    let last = t.0.join("customers/A4.ltproj");
    h.state_mut().0.selected = Some("Golf.ltproj".into());
    h.step();
    assert_eq!(reads.recv_timeout(Duration::from_secs(5)).unwrap(), first);
    h.get_by_label("Original");
    h.key_press(egui::Key::Enter);
    h.step();
    assert_eq!(h.state().1.as_ref(), Some(&first));

    for i in 0..11 {
        let rel = if i % 2 == 0 { "customers/A4.ltproj" } else { "Golf.ltproj" };
        h.state_mut().0.selected = Some(rel.into());
        h.step();
        assert!(h.state().0.preview.facts().unwrap().is_none());
    }
    assert!(reads.try_recv().is_err());
    release.send(()).unwrap();
    wait_for_details(&mut h);
    let completed: Vec<_> = reads.try_iter().collect();
    assert_eq!(completed, vec![last; 4]);
    for _ in 0..10 {
        h.step();
    }
    assert!(reads.try_recv().is_err());
}

#[test]
fn new_folder_with_the_same_relative_name_can_finish_before_the_old_reader() {
    let first = projects();
    let next = projects();
    let mut h = harness(&first.0);
    let (reads, release) = hold_first_read(&mut h.state_mut().0);
    h.state_mut().0.selected = Some("Golf.ltproj".into());
    h.step();
    assert_eq!(reads.recv_timeout(Duration::from_secs(5)).unwrap(), first.0.join("Golf.ltproj"));

    let b = &mut h.state_mut().0;
    b.set_root(Some(next.0.clone()), None);
    b.wait_for_refresh();
    b.selected = Some("Golf.ltproj".into());
    wait_for_details(&mut h);
    assert!(h.state().0.preview.facts().unwrap().unwrap().checksum_blocks.is_ok());
    release.send(()).unwrap();
    // The old worker dropped its reply and stopped before doing more reads.
    assert!(matches!(reads.recv_timeout(Duration::from_secs(5)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)));
    h.step();
    assert!(h.state().0.preview.facts().unwrap().unwrap().checksum_blocks.is_ok());
}

#[test]
fn a_changed_window_list_rechecks_aliases_without_reading_paths_on_repaint() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let t = projects();
    let mut h = harness(&t.0);
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let b = &mut h.state_mut().0;
    b.selected = Some("Golf.ltproj".into());
    b.open_elsewhere = vec![t.0.join("customers/../Golf.ltproj")];
    b.preview.before_read = Some(Arc::new(move |_| {
        calls.fetch_add(1, Relaxed);
    }));
    wait_for_details(&mut h);
    h.get_by_label("Show its window");
    assert_eq!(count.load(Relaxed), 6);
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(count.load(Relaxed), 6);
    h.state_mut().0.open_elsewhere.clear();
    h.step();
    h.get_by_label("Open");
    assert!(h.query_by_label("Show its window").is_none());
    wait_for_details(&mut h);
}

#[test]
fn distinct_indexed_projects_skip_alias_lookups_and_unlisted_aliases_still_route() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let t = projects();
    let mut h = harness(&t.0);
    let golf = t.0.join("Golf.ltproj");
    let audi = t.0.join("customers/A4.ltproj");
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    let b = &mut h.state_mut().0;
    b.selected = Some("Golf.ltproj".into());
    b.open_elsewhere = vec![audi];
    b.preview.before_read = Some(Arc::new(move |_| {
        counter.fetch_add(1, Relaxed);
    }));
    wait_for_details(&mut h);
    let ctx = h.ctx.clone();
    let b = &mut h.state_mut().0;
    assert_eq!(reads.load(Relaxed), 4, "only the four preview reads");
    assert!(matches!(b.indexed_location(&golf), Some(Location::Closed)));
    assert!(matches!(b.route_action(&ctx, Action::OpenAt(golf.clone(), "v".into())), Action::OpenAt(_, _)));
    // A window can open under a different spelling after the preview completes.
    b.open_elsewhere.push(t.0.join("customers/../Golf.ltproj"));
    assert!(b.indexed_location(&golf).is_none());
    assert!(matches!(b.route_action(&ctx, Action::Open(golf.clone())), Action::ShowWindow(_)));
    b.open_elsewhere.clear();
    b.open_here = Some(t.0.join("customers/../Golf.ltproj"));
    assert!(matches!(b.route_action(&ctx, Action::OpenNewWindow(golf)), Action::Close));
}

/// Measure complete egui steps on real temporary projects. The delay is per
/// path resolution or group of related metadata reads, not per system call.
/// Run with cargo test -p le-app --lib browser::tests::profile_project_browser -- --ignored --nocapture
#[test]
#[ignore = "local browser timings with simulated folder latency"]
fn profile_project_browser() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    fn report(name: &str, mut times: Vec<Duration>) {
        times.sort();
        let ms = |t: Duration| t.as_secs_f64() * 1000.0;
        println!("{name}: min {:.3} median {:.3} max {:.3} ms", ms(times[0]), ms(times[times.len() / 2]), ms(*times.last().unwrap()));
    }

    let t = projects();
    let mut h = harness(&t.0);
    h.set_size(egui::vec2(1300.0, 700.0));
    crate::tests::settled(&mut h);
    let other: Vec<_> = (0..4)
        .map(|i| {
            let p = t.0.join(format!("open{i}"));
            std::fs::create_dir(&p).unwrap();
            p
        })
        .collect();
    for (ms, count) in [(0, 0), (0, 4), (10, 0), (10, 4)] {
        let reads = Arc::new(AtomicUsize::new(0));
        let counter = reads.clone();
        let ui = std::thread::current().id();
        h.state_mut().0.open_elsewhere = other[..count].to_vec();
        h.state_mut().0.preview.before_read = Some(Arc::new(move |_| {
            assert_ne!(std::thread::current().id(), ui, "disk read on the UI thread");
            counter.fetch_add(1, Relaxed);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
        }));
        let (mut first, mut cached, mut ready, mut changed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for i in 0..13 {
            let rel = if i % 2 == 0 { "Golf.ltproj" } else { "customers/A4.ltproj" };
            let path = t.0.join(rel);
            let b = &mut h.state_mut().0;
            b.selected = Some(rel.into());
            b.forget_facts();
            reads.store(0, Relaxed);
            let start = Instant::now();
            h.step();
            let a = start.elapsed();
            wait_for_details(&mut h);
            let r = start.elapsed();
            assert_eq!(reads.swap(0, Relaxed), if count == 0 { 4 } else { 9 });
            let start = Instant::now();
            h.step();
            let b = start.elapsed();
            assert_eq!(reads.load(Relaxed), 0);
            let start = Instant::now();
            h.state_mut().0.project_changed(&path);
            let c = start.elapsed();
            h.state_mut().0.wait_for_refresh();
            if i >= 2 {
                first.push(a);
                cached.push(b);
                ready.push(r);
                changed.push(c);
            }
        }
        println!("delay {ms} ms open {count}");
        report("first", first);
        report("cached", cached);
        report("ready (including poll)", ready);
        report("submit row change", changed);
    }
}

#[test]
fn project_preview_lists_the_tested_binary_and_opens_a_log_without_opening_hex() {
    let t = projects();
    let root = t.0.join("Golf.ltproj");
    let mut p = Project::open(&root).unwrap();
    let original = p.root_version_id().to_owned();
    let version = p.import_version(&original, 0, vec![8; 32], le_core::project::VersionProps::named("Test stage")).unwrap();
    let file = t.0.join("Stage pull.csv");
    std::fs::write(&file, b"Time (sec),RPM (rpm)\n0,800\n0.1,1600\n").unwrap();
    let info = le_core::project::attachments::LogInfo {
        original_name: "Stage pull.csv".to_owned(),
        format: "CSV".to_owned(),
        duration_ms: 100,
        channels: 1,
        start_utc_ms: None,
    };
    let bytes = le_telemetry::native::encode(&le_analyser::read_default(&file, None).unwrap()).unwrap();
    let memory = p.active_element().element_id.clone();
    let sha = le_core::project::fsio::sha256_hex(&[8; 32]);
    p.attach_log_checked(&version, &memory, &sha, info, &bytes).unwrap();
    drop(p);
    let mut b = Browser::new(Some(t.0.clone()), None, default_columns(), None, false);
    b.wait_for_refresh();
    let mut h = crate::test_harness().with_size(egui::vec2(1300., 890.)).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, (b, action): &mut (Browser, Option<Action>)| {
            let a = b.show(ui, false);
            if !matches!(a, Action::Nothing) {
                *action = Some(a);
            }
        },
        (b, None),
    );
    crate::tests::settled(&mut h);
    h.get_by_label("Golf GTD").click();
    crate::tests::settled(&mut h);
    wait_for_details(&mut h);
    h.get_by_label("Data logs");
    h.get_by_label("Stage pull.csv");
    h.get_by_label_contains("Test stage ·");
    h.get_by_label("Analyse").click();
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::ProjectLog(request)) if request.root==root));
    h.get_by_label("Change binary…").click();
    crate::tests::settled(&mut h);
    assert!(matches!(&h.state().1, Some(Action::ProjectLog(request)) if request.root==root));
}
