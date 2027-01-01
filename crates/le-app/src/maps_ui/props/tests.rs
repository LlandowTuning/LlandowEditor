use super::*;
use le_core::Image;
use le_core::selection::Block;

#[test]
fn manual_size_uses_the_selection_without_recognition() {
    let mut grid = HexGrid::new(Image::new((0..4096u32).map(|i| (i % 200) as u8).collect()));
    grid.columns = 16;
    // A rectangle 4 cells wide and 3 rows tall, from 0x112.
    grid.sel.mode = Mode::Rectangle;
    grid.sel.blocks.push(Block { a: 0x112, b: 0x135 });
    let f = MapForm::from_grid(&grid, "e");
    assert_eq!((f.columns, f.rows, f.address.as_str()), (4, 3, "112"));
    // A ramp three hex rows long: no table in the data, so the hex view's 16 columns.
    grid.clear_selection();
    grid.sel.mode = Mode::Consecutive;
    grid.sel.add_cells(vec![0x200..0x230]);
    let f = MapForm::from_grid(&grid, "e");
    assert_eq!((f.columns, f.rows), (16, 3));
    // Records of four bytes (as in the screenshot of 10 Dec): 4 × 18.
    let mut bytes = vec![0u8; 4096];
    for i in 0..18 {
        bytes[0x22 + i * 4..0x26 + i * 4].copy_from_slice(&[0x80, 0xEA, 0x00, (0x30 + 4 * i) as u8]);
    }
    let mut grid = HexGrid::new(Image::new(bytes));
    grid.columns = 17;
    grid.sel.add_cells(vec![0x22..0x22 + 72]);
    let f = MapForm::from_grid(&grid, "e");
    assert_eq!((f.columns, f.rows), (72, 1));
    assert!(!f.recognise);
}

#[test]
fn index_axis_labels_survive_edits_only_on_the_same_axis_layout() {
    let mut map = MapDef::new("Modes", "e", 0, 2, 2, DataMode::U8);
    map.x_axis.source_metadata =
        Some(Box::new(maps::SourceMetadata { symbol: "mode".into(), labels: vec!["Cold".into(), "Hot".into()], ..Default::default() }));
    map.y_axis.source_metadata = map.x_axis.source_metadata.clone();
    let mut form = MapForm::edit(&map);
    form.name = "Test".into();
    let changed = form.map().unwrap();
    assert_eq!(changed.x_axis, map.x_axis);
    form.columns = 3;
    let resized = form.map().unwrap();
    let info = resized.x_axis.source_metadata.unwrap();
    assert!(info.labels.is_empty());
    assert_eq!(info.symbol, "mode");
    assert_eq!(resized.y_axis, map.y_axis);
    form.columns = 2;
    form.x.kind = AxisKind::Fixed;
    form.x.values = "10 20".into();
    let fixed = form.map().unwrap();
    assert!(fixed.x_axis.source_metadata.unwrap().labels.is_empty());
    assert_eq!(fixed.y_axis, map.y_axis);
}

#[test]
fn editing_keeps_the_id_and_reads_every_field() {
    let mut m = MapDef::new("Boost", "e", 0x100, 4, 2, DataMode::U16HiLo);
    m.symbol = "LDRXN".into();
    let mut f = MapForm::edit(&m);
    f.name = "Boost limit".into();
    f.symbol = " LDRXNZK ".into();
    f.description = "max boost".into();
    f.folder = "/Boost/Limits/".into();
    f.x.kind = AxisKind::Fixed;
    f.x.values = "800, 1200 1600;2000".into();
    f.y.kind = AxisKind::Memory;
    f.y.address = "0xF0".into();
    f.precision = Some(1);
    let out = f.map().unwrap();
    assert_eq!(out.map_id, m.map_id, "the stable ID never changes");
    assert_eq!((out.name.as_str(), out.symbol.as_str(), out.folder.as_str()), ("Boost limit", "LDRXNZK", "Boost/Limits"));
    assert_eq!(out.x_axis.source, AxisSource::Fixed { values: vec![800.0, 1200.0, 1600.0, 2000.0] });
    assert!(matches!(out.y_axis.source, AxisSource::Memory { address: 0xF0, .. }));
    f.x.values = "800 abc".into();
    assert!(f.map().unwrap_err().contains("X axis"));
}

#[test]
fn strides_bit_fields_and_an_axis_inside_the_rows_round_trip() {
    let mut m = MapDef::new("Denso", "e", 0x11, 3, 2, DataMode::U8);
    m.row_stride = 1;
    m.y_axis.source = AxisSource::EmbeddedInRow { storage: DataMode::U8, signed: false, factor: 0.5, offset: 0.0, formula: None };
    let mut f = MapForm::edit(&m);
    assert_eq!((f.row_stride, f.y.kind, f.y.factor), (1, AxisKind::InRow, 0.5));
    assert_eq!(f.map().unwrap(), m, "nothing lost through the form");
    f.cell_stride = 2;
    f.bit_field = true;
    f.bit_offset = 1;
    f.bit_width = 3;
    let out = f.map().unwrap();
    assert_eq!(out.cell_stride, 2);
    assert_eq!(out.bits, Some(BitField { offset: 1, width: 3 }));
    assert_eq!(out.cell_offset(1, 0), 0x11 + 3 * 3 + 1);
    // The preview reads through the strides and the field.
    let mut bytes = vec![0u8; 0x40];
    bytes[0x11] = 0b1111_0101; // field bits 1–3: 0b010 = 2
    bytes[0x14] = 0b0000_1110; // 0b111 = 7
    let image = le_core::Image::new(bytes);
    assert_eq!((out.value_at(&image, 0, 0), out.value_at(&image, 0, 1)), (Some(2.0), Some(7.0)));
    // A float has no bit fields.
    f.storage = DataMode::F32LoHi;
    assert_eq!(f.map().unwrap().bits, None);
}

#[test]
fn read_only_and_step_sizes_go_through_the_form() {
    let mut m = MapDef::new("Ign", "e", 0x10, 2, 2, DataMode::U8);
    m.read_only = true;
    m.step = Some(0.75);
    m.coarse_steps = Some(4);
    let mut f = MapForm::edit(&m);
    assert_eq!((f.read_only, f.step.as_str(), f.coarse_steps.as_str()), (true, "0.75", "4"));
    assert_eq!(f.map().unwrap(), m, "nothing lost through the form");
    f.step = " 0,5 ".into();
    f.coarse_steps.clear();
    let out = f.map().unwrap();
    assert_eq!((out.step, out.coarse_steps), (Some(0.5), None));
    f.step = "-1".into();
    assert!(f.map().unwrap_err().contains("step"));
    f.step.clear();
    f.coarse_steps = "0".into();
    assert!(f.map().unwrap_err().contains("coarse"));
}

#[test]
fn conversion_bounds_texts_and_organisation_go_through_the_form() {
    let mut m = MapDef::new("All", "e", 0x10, 3, 2, DataMode::U16HiLo);
    m.pre_offset = 2.0;
    m.reciprocal = true;
    m.bounds = maps::Bounds { min: Some(0.5), max: None };
    m.value_texts = maps::parse_value_texts("0 = Off\n1 = On").unwrap();
    m.transpose = true;
    m.mirror_y = true;
    m.rows_reversed = true;
    let mut f = MapForm::edit(&m);
    assert_eq!((f.pre_offset, f.reciprocal, f.bound_min.as_str(), f.bound_max.as_str()), (2.0, true, "0.5", ""));
    assert_eq!(f.texts, "0 = Off\n1 = On");
    assert_eq!(f.map().unwrap(), m, "nothing lost through the form");
    f.bound_max = "9,5".into();
    f.texts.push_str("\n2 = Auto");
    f.mirror_x = true;
    f.transpose = false;
    f.rows_reversed = false;
    let out = f.map().unwrap();
    assert_eq!(out.bounds, maps::Bounds { min: Some(0.5), max: Some(9.5) });
    assert_eq!(out.value_texts.len(), 3);
    assert!(out.mirror_x && out.mirror_y && !out.transpose && !out.rows_reversed);
    f.bound_min = "low".into();
    assert!(f.map().unwrap_err().contains("lowest bound"));
    f.bound_min.clear();
    f.texts = "on".into();
    assert!(f.map().unwrap_err().starts_with("Texts"));
}

/// The dialog on a map, drawn once with the "more" section open.
fn form_harness(map: &MapDef, tweak: impl FnOnce(&mut MapForm)) -> egui_kittest::Harness<'static, MapForm> {
    let grid = HexGrid::new(Image::new(vec![0u8; 64]));
    let mut f = MapForm::edit(map);
    tweak(&mut f);
    let mut h = egui_kittest::Harness::builder().with_size([900.0, 900.0]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, f: &mut MapForm| {
            let _ = f.show(ui.ctx(), &grid, &[], &[], crate::maps_ui::DEFAULT_PACK_NAME, true);
        },
        f,
    );
    h.run();
    h.run();
    h
}

#[test]
fn compact_properties_keep_the_tabs_and_save_controls_visible() {
    use egui_kittest::kittest::Queryable;
    let map = MapDef::new("Boost target", "e", 0, 8, 8, DataMode::U8);
    let mut h = form_harness(&map, |f| f.formula_shown = "x * 0.1".into());
    h.set_size(egui::vec2(540., 550.));
    crate::theme::apply_look(&h.ctx, crate::theme::ThemeKind::Dark, 16.);
    h.run();
    for label in ["Map", "X axis", "Tools", "Save", "Cancel"] {
        assert!(h.ctx.content_rect().contains_rect(h.get_by_label(label).rect()), "{label} is outside the window");
    }
    #[cfg(feature = "render-tests")]
    if let Some(out) = std::env::var_os("LT_RENDER_DIR") {
        h.render().unwrap().save(std::path::Path::new(&out).join("map-properties-small.png")).unwrap();
    }
    h.get_by_label("X axis").click();
    h.run();
    assert_eq!(h.state().tab, Tab::X);
}

#[test]
fn a_non_linear_formula_is_entered_with_its_error_and_its_editability_note() {
    use egui_kittest::kittest::Queryable;
    let map = MapDef::new("curve", "e", 0, 2, 1, DataMode::U8);
    // Dips at 100: read-only without a way back.
    let mut h = form_harness(&map, |f| f.formula_shown = "(x - 100) * (x - 100)".into());
    assert!(h.query_by_label_contains("read-only: the formula does not rise or fall steadily").is_some());
    let m = h.state().map().unwrap();
    assert_eq!(m.formula.as_ref().unwrap().to_shown(), "(x - 100) * (x - 100)");
    assert!(m.locked().is_some());
    // A way back makes it editable.
    h.state_mut().formula_stored = "100 + sqrt(y)".into();
    h.run();
    assert!(h.query_by_label_contains("editable: the \"to stored\" formula").is_some());
    assert_eq!(h.state().map().unwrap().formula.unwrap().to_stored(), Some("100 + sqrt(y)"));
    // A steady one is found by search.
    h.state_mut().formula_stored.clear();
    h.state_mut().formula_shown = "x * x / 10".into();
    h.run();
    assert!(h.query_by_label_contains("found by search (the formula rises steadily)").is_some());
    // The linear fit goes beside the formula, for a reader that has none.
    let m = h.state().map().unwrap();
    assert!(m.factor > 0.0 && m.formula.is_some() && !m.reciprocal && m.pre_offset == 0.0);
    // A formula that does not parse is shown inline and the map is not made.
    h.state_mut().formula_shown = "x +".into();
    h.run();
    assert!(h.query_all_by_label_contains("ends too soon").count() >= 1, "the parse error shows inline");
    assert!(h.state().map().unwrap_err().contains("Formula"));
    // A "to stored" with no "to shown" is a mistake it names.
    h.state_mut().formula_shown.clear();
    h.state_mut().formula_stored = "y".into();
    assert!(h.state().map().unwrap_err().contains("to shown"));
}

#[test]
fn a_formula_that_is_only_a_line_or_a_reciprocal_is_kept_as_factor_and_offset() {
    let map = MapDef::new("line", "e", 0, 2, 1, DataMode::U8);
    let mut f = MapForm::edit(&map);
    f.formula_shown = "x * 0.75 - 48".into();
    let m = f.map().unwrap();
    assert!(m.formula.is_none(), "a straight line is not stored as a formula");
    assert_eq!((m.factor, m.offset, m.reciprocal), (0.75, -48.0, false));
    f.formula_shown = "6000000 / (x + 1)".into();
    let m = f.map().unwrap();
    assert!(m.formula.is_none() && m.reciprocal && m.pre_offset == 1.0 && (m.factor - 6e6).abs() < 1e-3);
    // With a way back given it is the user's formula and stays one.
    f.formula_shown = "x * 0.75 - 48".into();
    f.formula_stored = "(y + 48) / 0.75".into();
    assert!(f.map().unwrap().formula.is_some());
    // Taking the formula off puts the typed factor back in charge.
    let mut g = MapForm::edit(&f.map().unwrap());
    assert_eq!(g.formula_shown, "x * 0.75 - 48");
    (g.formula_shown, g.formula_stored) = (String::new(), String::new());
    g.factor = 2.0;
    g.offset = 1.0;
    let m = g.map().unwrap();
    assert!(m.formula.is_none() && m.factor == 2.0 && m.offset == 1.0);
    // The same on an axis.
    let mut axis_map = MapDef::new("axis", "e", 0, 2, 1, DataMode::U8);
    axis_map.x_axis.source =
        AxisSource::Memory { address: 0x10, storage: DataMode::U8, signed: false, factor: 1.0, offset: 0.0, formula: None };
    let mut f = MapForm::edit(&axis_map);
    f.x.formula_shown = "x * 25".into();
    let m = f.map().unwrap();
    assert!(matches!(m.x_axis.source, AxisSource::Memory { factor, formula: None, .. } if factor == 25.0));
    f.x.formula_shown = "x * x".into();
    let m = f.map().unwrap();
    assert!(matches!(&m.x_axis.source, AxisSource::Memory { formula: Some(_), .. }));
    f.x.formula_shown = "x *".into();
    assert!(f.map().unwrap_err().contains("X axis formula"));
}

#[test]
fn a_value_table_is_chosen_from_the_packs_tables_and_takes_the_place_of_the_maps_own_texts() {
    use egui_kittest::kittest::Queryable;
    let mut map = MapDef::new("gear", "e", 0, 1, 1, DataMode::U8);
    map.value_texts = maps::parse_value_texts("0 = Park").unwrap();
    let mut h = form_harness(&map, |f| f.tables = vec![("gear".into(), "Gears".into())]);
    h.state_mut().tab = Tab::Map;
    h.run();
    h.get_by_label("Conversion, bounds, display and editing").click();
    h.run();
    assert!(h.query_by_label("Texts from").is_some(), "the choice is offered when the pack has tables");
    assert_eq!(h.state().map().unwrap().value_texts.len(), 1);
    h.state_mut().value_table = Some("gear".into());
    let m = h.state().map().unwrap();
    assert_eq!(m.value_table.as_deref(), Some("gear"));
    assert!(m.value_texts.is_empty(), "a table and texts of its own are not both kept");
    h.state_mut().tab = Tab::Texts;
    h.run();
    assert!(h.query_by_label_contains("takes its texts from the shared table \"Gears\"").is_some());
    // No table to choose from: no choice is drawn.
    let mut h = form_harness(&map, |_| {});
    h.state_mut().tab = Tab::Map;
    h.run();
    h.get_by_label("Conversion, bounds, display and editing").click();
    h.run();
    assert!(h.query_by_label("Texts from").is_none());
}

#[test]
fn the_formula_tool_sets_the_conversion_after_showing_it() {
    use egui_kittest::kittest::Queryable;
    let grid = HexGrid::new(Image::new(vec![0u8; 64]));
    let mut f = MapForm::edit(&MapDef::new("rpm", "e", 0, 2, 1, DataMode::U16HiLo));
    f.tab = Tab::Tools;
    let mut h = egui_kittest::Harness::builder().with_size([900.0, 800.0]).with_context_setup(crate::theme::apply).build_ui_state(
        move |ui, f: &mut MapForm| {
            let _ = f.show(ui.ctx(), &grid, &[], &[], crate::maps_ui::DEFAULT_PACK_NAME, true);
        },
        f,
    );
    h.run();
    h.run();
    assert!(h.query_by_label("Use this conversion").is_none(), "nothing to use before a formula");
    h.state_mut().formula = "6000000 / (x + 1)".into();
    h.run();
    assert!(h.query_by_label_contains("value = 6000000 / (x + 1)").is_some());
    h.get_by_label("Use this conversion").scroll_to_me();
    h.run();
    h.get_by_label("Use this conversion").click();
    h.run();
    let f = h.state();
    assert!(f.reciprocal && f.pre_offset == 1.0 && (f.factor - 6e6).abs() < 1e-3 && f.offset.abs() < 1e-6);
    assert_eq!(f.tab, Tab::Map, "back to the map tab to see it");
}

#[test]
fn review_properties_preserves_a_formula_that_is_linear_only_at_the_sample_points() {
    let mut form = MapForm::edit(&MapDef::new("Cap", "e", 0, 1, 1, DataMode::U8));
    form.formula_shown = "min(x,100)".into();
    let map = form.map().unwrap();
    assert_eq!(map.value_of(150), 100.);
    let reopened = MapForm::edit(&map).map().unwrap();
    assert_eq!(reopened.value_of(150), 100.);
}

#[test]
fn signed_abs_and_axis_caps_survive_opening_properties_and_saving_again() {
    let mut f = MapForm::edit(&MapDef::new("Signed", "e", 0, 2, 1, DataMode::U8));
    f.signed = true;
    f.formula_shown = "abs(x)".into();
    f.x.kind = AxisKind::Memory;
    f.x.address = "20".into();
    f.x.storage = DataMode::U8;
    f.x.formula_shown = "min(x,100)".into();
    let map = MapForm::edit(&f.map().unwrap()).map().unwrap();
    assert_eq!(map.value_of(236), 20.);
    assert_eq!(map.x_axis.shown(150), 100.);
    assert!(map.locked().is_some());
    assert!(map.x_axis.check_writable().is_err());
}

#[test]
fn axis_feedback_tracks_domain_and_inverse_independently_of_map_feedback() {
    let map = MapDef::new("Curve", "e", 0, 2, 1, DataMode::U8);
    let mut h = form_harness(&map, |f| {
        f.tab = Tab::X;
        f.x.kind = AxisKind::Memory;
        f.x.address = "20".into();
        f.x.storage = DataMode::U8;
        f.x.formula_shown = "x*x".into();
    });
    let note = |f: &MapForm| f.x.note.as_ref().unwrap().result.clone().unwrap();
    assert!(note(h.state()).contains("rises steadily"));
    h.state_mut().x.signed = true;
    h.run();
    assert!(note(h.state()).contains("read-only"));
    h.state_mut().x.formula_stored = "sqrt(y)".into();
    h.run();
    assert!(note(h.state()).contains("to stored"));
    assert!(h.state().y.note.is_none());
    assert!(h.state().note.is_none());
}

#[test]
fn examples_are_fitted_with_their_errors_and_fill_in_the_scaling() {
    use egui_kittest::kittest::Queryable;
    let mut map = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U16HiLo);
    (map.unit, map.pre_offset, map.reciprocal) = ("mbar".into(), 5.0, true);
    let mut h = form_harness(&map, |f| f.tab = Tab::Tools);
    h.get_by_label("Factor and offset from examples").click();
    h.run();
    assert!(h.query_by_label("Apply factor and offset").is_none(), "nothing to apply before the pairs");
    h.state_mut().examples.rows = vec![["0".into(), "1".into()], ["1".into(), "1,0".into()], ["2".into(), "4".into()], Default::default()];
    h.run();
    h.get_by_label("value = stored × 1.5 + 0.5");
    h.get_by_label("Largest error +1 mbar at pair 2");
    assert_eq!(h.query_all_by_label("-0.5").count(), 2, "each pair shows its own error");
    // A half-filled pair is named, not left out.
    h.state_mut().examples.rows[3][0] = "7".into();
    h.run();
    h.get_by_label("Pair 4 needs two numbers.");
    assert!(h.query_by_label("Apply factor and offset").is_none());
    h.state_mut().examples.rows[3][0].clear();
    h.run();
    h.get_by_label("Apply factor and offset").scroll_to_me();
    h.run();
    h.get_by_label("Apply factor and offset").click();
    h.run();
    let f = h.state();
    assert_eq!((f.factor, f.offset, f.pre_offset, f.reciprocal), (1.5, 0.5, 0.0, false));
    assert_eq!(f.tab, Tab::Map, "back to the map tab to see it");
}

#[test]
fn examples_that_share_a_stored_number_or_are_too_few_give_no_scaling() {
    use egui_kittest::kittest::Queryable;
    let map = MapDef::new("Pressure", "e", 0, 2, 1, DataMode::U8);
    let mut h = form_harness(&map, |f| {
        f.tab = Tab::Tools;
        f.examples.rows[0] = ["5".into(), "1".into()];
    });
    h.get_by_label("Factor and offset from examples").click();
    h.run();
    h.get_by_label("Fill in two or more pairs.");
    h.state_mut().examples.rows[1] = ["5".into(), "2".into()];
    h.run();
    h.get_by_label_contains("the stored numbers must differ");
    h.get_by_label("Add a pair").scroll_to_me();
    h.run();
    h.get_by_label("Add a pair").click();
    h.run();
    assert_eq!(h.state().examples.rows.len(), 4);
}
