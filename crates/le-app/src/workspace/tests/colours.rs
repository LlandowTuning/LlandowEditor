use super::*;
use crate::chrome::WindowColour;
use le_core::maps::{AxisSource, MapDef, Origin, Pack};
use le_core::project::{Project, VersionProps};

/// Draw each managed window on its own surface, keeping the same project and
/// map IDs so a colour keyed to the project or map would fail this test.
#[test]
fn render_workspace_editor_colours() {
    let Some(dir) = std::env::var_os("LT_RENDER_DIR").map(PathBuf::from) else { return };
    let temp = tempfile::tempdir().unwrap();
    let image = |peak: u16| {
        let mut bytes = le_core::synthetic_image(1 << 20, 42);
        for (row, pedal) in [10, 20, 30, 40, 50, 60, 80, 100].into_iter().enumerate() {
            for (column, drop) in [120, 60, 20, 0, 0, 0, 10, 35, 55, 80].into_iter().enumerate() {
                let at = 0x2000 + 2 * (10 * row + column);
                let torque = (peak - drop) * pedal / 100;
                bytes[at..at + 2].copy_from_slice(&torque.to_be_bytes());
            }
        }
        bytes
    };
    let mut project = Project::create(&temp.path().join("Golf GTI.ltproj"), "Golf GTI", image(350)).unwrap();
    let original = project.root_version_id().to_owned();
    let stage = project.import_version(&original, 0, image(410), VersionProps::named("Stage 1")).unwrap();
    let mut pack = Pack::new("Engine torque", Origin::User);
    let mut map = MapDef::new("Driver demand", &project.manifest().elements[0].element_id, 0x2000, 10, 8, le_core::DataMode::U16HiLo);
    map.unit = "Nm".into();
    map.x_axis.name = "Engine speed".into();
    map.x_axis.unit = "rpm".into();
    map.x_axis.source = AxisSource::Fixed { values: (1..=10).map(|i| f64::from(i * 500 + 500)).collect() };
    map.y_axis.name = "Pedal position".into();
    map.y_axis.unit = "%".into();
    map.y_axis.source = AxisSource::Fixed { values: vec![10., 20., 30., 40., 50., 60., 80., 100.] };
    let ids = (pack.pack_id.clone(), map.map_id.clone());
    pack.maps.push(map);
    project.save_pack(pack).unwrap();

    for (kind, theme) in [(theme::ThemeKind::Light, "light"), (theme::ThemeKind::Dark, "dark")] {
        for (slot, version, name) in [(0, &original, "original"), (1, &stage, "stage-1")] {
            project.activate_draft(version).unwrap();
            let mut editor = crate::tests::app(&egui::Context::default());
            editor.settings.theme = kind;
            editor.session.secondary = true;
            editor.session.managed = true;
            editor.session.can_sync = true;
            editor.install_project(project, std::time::Instant::now(), Some(0x2000), None);
            editor.set_window_colour(slot);
            editor.maps.window_pos = Some([370., 240.]);
            editor.maps.open_window(&ids.0, &ids.1);
            let mut h = crate::test_harness()
                .with_size([1400., 880.])
                .with_context_setup(move |ctx| {
                    theme::apply(ctx);
                    theme::apply_look(ctx, kind, theme::BODY_SIZE);
                })
                .build_ui_state(|ui, editor: &mut EditorWindow| editor.frame(ui, None), editor);
            h.run();
            h.run();
            let map_y = h.get_by_label("Close map").rect().center().y as usize;
            let rendered = h.render().unwrap();
            rendered.save(dir.join(format!("workspace-hex-{name}-{theme}.png"))).unwrap();
            let colour = WindowColour(slot);
            assert_ne!(colour.band(), WindowColour(1 - slot).band());
            for (header, top) in [("hex", 0), ("map", map_y.saturating_sub(22))] {
                // Allow for small colour rounding differences between graphics adapters.
                for expected in [colour.band(), colour.accent()] {
                    let pixels = rendered.rows().skip(top).take(40).flatten();
                    let matches = pixels.filter(|p| p.0.into_iter().zip(expected.to_array()).all(|(a, b)| a.abs_diff(b) <= 2)).count();
                    assert!(matches > 500, "{name} {theme} {header} header missing {expected:?}");
                }
            }
            project = h.state_mut().project.take().unwrap();
        }
    }
}
