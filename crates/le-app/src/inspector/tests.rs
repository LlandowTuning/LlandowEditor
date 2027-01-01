use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use le_core::Image;
use le_core::view::Base;

use super::*;
use crate::chrome::Cmd;

fn row<'a>(rows: &'a [Row], name: &str) -> &'a Row {
    rows.iter().find(|r| r.name == name).unwrap()
}

fn pair(a: &str, b: &str) -> [Option<String>; 2] {
    [Some(a.into()), Some(b.into())]
}

#[test]
fn the_first_column_is_the_views_byte_order() {
    let data = [0x12, 0x34, 0, 0, 0, 0, 0, 0];
    let hi = rows(&data, &data, 0, true, Base::Hex);
    assert_eq!(row(&hi, "Unsigned 16").now, pair("1234", "3412"));
    let lo = rows(&data, &data, 0, false, Base::Hex);
    assert_eq!(row(&lo, "Unsigned 16").now, pair("3412", "1234"));
    // No byte order to choose for one byte.
    assert_eq!(row(&hi, "Unsigned 8").now, [Some("12".into()), None]);
    let names: Vec<&str> = hi.iter().map(|r| r.name).collect();
    assert_eq!(names.len(), 12);
    assert_eq!((names[0], names[9], names[10], names[11]), ("Unsigned 8", "Float 64", "Binary", "Text"));
}

#[test]
fn the_baseline_is_given_only_where_the_reading_differs() {
    let base = *b"AB\0\0\0\0\0\0";
    let data = *b"AC\0\0\0\0\0\0";
    let rows = rows(&data, &base, 0, true, Base::Decimal);
    assert_eq!(row(&rows, "Unsigned 8").was, [None, None]);
    assert_eq!(row(&rows, "Unsigned 16").now, pair("16707", "17217"));
    assert_eq!(row(&rows, "Unsigned 16").was, pair("16706", "16961"));
    assert_eq!(row(&rows, "Text").was, [Some("AB".into()), None]);
    // A baseline byte that does not print where the current one does is a dash.
    let rows = super::rows(b"A", b"\0", 0, true, Base::Hex);
    assert_eq!(row(&rows, "Text").was, [Some("—".into()), None]);
}

#[test]
fn past_the_end_of_the_file_there_is_no_value() {
    let data = [1, 2, 3];
    let rows = rows(&data, &data, 2, true, Base::Hex);
    assert_eq!(row(&rows, "Unsigned 8").now, [Some("03".into()), None]);
    assert_eq!(row(&rows, "Unsigned 16").now, [None, None]);
    assert_eq!(row(&rows, "Float 64").now, [None, None]);
    assert_eq!(row(&rows, "Text").now, [None, None]);
}

fn panel(grid: HexGrid) -> Harness<'static, HexGrid> {
    crate::test_harness().with_size([900.0, 700.0]).with_context_setup(crate::theme::apply).build_ui_state(
        |ui, grid: &mut HexGrid| {
            show(ui, grid);
        },
        grid,
    )
}

#[test]
fn the_panel_follows_the_cursor_and_a_click_copies() {
    let mut bytes = vec![0u8; 64];
    bytes[0..2].copy_from_slice(&[0x12, 0x34]);
    bytes[40..42].copy_from_slice(&[0xAB, 0xCD]);
    let mut h = panel(HexGrid::new(Image::new(bytes)));
    h.run_steps(3);
    h.get_by_label("offset 00000000");
    h.get_by_label("Unsigned 16 HiLo: 1234");
    h.state_mut().jump(40);
    h.run_steps(3);
    h.get_by_label("offset 00000028");
    assert!(h.query_by_label("Unsigned 16 HiLo: 1234").is_none());
    h.get_by_label("Unsigned 16 LoHi: CDAB").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == "CDAB")));
    // An edit shows at once, with what was there before.
    assert!(h.query_by_label("Original Unsigned 8: AB").is_none());
    h.state_mut().image.set_byte(40, 0x01);
    h.run_steps(3);
    h.get_by_label("Unsigned 8: 01");
    h.get_by_label("Original Unsigned 8: AB");
}

#[test]
fn the_command_shows_and_hides_the_panel_and_it_is_remembered() {
    let ctx = egui::Context::default();
    let app = crate::tests::app(&ctx);
    let mut h = crate::test_harness()
        .with_size([1400.0, 900.0])
        .with_context_setup(crate::theme::apply)
        .build_ui_state(|ui, app: &mut EditorWindow| app.frame(ui, None), app);
    h.run_steps(3);
    assert!(h.query_by_label("offset 00000000").is_some(), "the status bar");
    assert!(h.query_by_label("Unsigned 8: 00").is_none(), "off until asked for");
    h.state_mut().run(&ctx, Cmd::DataInspector);
    h.run_steps(3);
    assert!(h.state().settings.data_inspector_open);
    assert!(h.state().chrome_state(true).data_inspector, "the ribbon button shows it as on");
    h.get_by_label("Unsigned 8: 00");
    h.get_by_label("Close data inspector").click();
    h.run_steps(3);
    assert!(!h.state().settings.data_inspector_open);
    assert!(h.query_by_label("Unsigned 8: 00").is_none());
}
