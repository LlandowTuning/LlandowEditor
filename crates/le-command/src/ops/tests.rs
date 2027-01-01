use super::*;
use le_core::{
    DataMode,
    maps::{BitField, ValueText},
};

fn curve(n: u32) -> MapDef {
    MapDef::new("sample", "e", 0, n, 1, DataMode::U8)
}

fn run(m: &MapDef, image: &mut Image, base: &Image, step: Value) -> Value {
    let (p, summary) = propose(m, image, base, &step).unwrap();
    for patch in p.patches {
        assert_eq!(image.data()[patch.offset..patch.offset + patch.before.len()], patch.before);
        assert!(image.write(patch.offset, &patch.after));
    }
    summary
}

#[test]
fn set_then_blend_retains_the_staged_endpoint() {
    let mut m = curve(3);
    m.unit = "1".into();
    let original = Image::new(vec![0; 3]);
    let mut image = Image::new(vec![0; 3]);
    run(&m, &mut image, &original, json!({"op":"set","cell":[0,2],"value":"10","unit":"1"}));
    let summary = run(
        &m,
        &mut image,
        &original,
        json!({"op":"blend","rows":[0,0],"columns":[0,2],"along":"x","spacing":"index","curve":"linear","strength":"1"}),
    );
    assert_eq!(image.data(), [0, 5, 10]);
    assert_eq!(summary["changedCells"], 1);
    assert_eq!(summary["selection"]["columns"], json!([0, 2]));
}

#[test]
fn smoothing_a_difference_keeps_the_reference_peak() {
    let mut m = curve(5);
    m.factor = 0.5;
    let original = vec![20, 20, 60, 20, 20];
    let edited = vec![20, 24, 72, 24, 20];
    let base = Image::new(vec![10; 5]);
    for (reference, want) in [("absolute", [20, 35, 48, 35, 20]), ("original", [20, 25, 68, 25, 20]), ("base", [20, 35, 48, 35, 20])] {
        let mut image = Image::with_baseline(original.clone(), edited.clone()).unwrap();
        let summary = run(
            &m,
            &mut image,
            &base,
            json!({"op":"smooth","columns":[0,4],"along":"x","spacing":"index","reference":reference,"passes":1}),
        );
        assert_eq!(image.data(), want);
        if reference == "original" {
            let metric = &summary["smoothing"]["maxSlopeChange"]["x"];
            assert_eq!(metric["before"], 8.);
            assert_eq!(metric["after"], 3.);
            assert_eq!(metric["worstAfter"], json!([0, 2]));
        }
    }
}

#[test]
fn reference_base_means_pre_draft_not_original() {
    let m = curve(3);
    let mut image = Image::with_baseline(vec![0; 3], vec![10, 60, 10]).unwrap();
    let base = Image::with_baseline(vec![0; 3], vec![10, 50, 10]).unwrap();
    run(&m, &mut image, &base, json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index","reference":"base"}));
    assert_eq!(image.data(), [10, 55, 10]);
    run(&m, &mut image, &base, json!({"op":"restore","cell":[0,1],"reference":"base"}));
    assert_eq!(image.data(), [10, 50, 10]);
    run(&m, &mut image, &base, json!({"op":"restore","cell":[0,1]}));
    assert_eq!(image.data(), [10, 0, 10]);
}

#[test]
fn smooth_on_descending_irregular_axis_leaves_a_physical_ramp_unchanged() {
    let mut m = curve(5);
    m.x_axis.source = AxisSource::Fixed { values: vec![100., 70., 40., 25., 0.] };
    m.x_axis.unit = "rpm".into();
    let image = Image::new(vec![210, 150, 90, 60, 10]);
    let step = json!({"op":"smooth","x":{"min":"20","max":90,"unit":"rpm"},"along":"x","passes":3});
    let (p, summary) = propose(&m, &image, &image, &step).unwrap();
    assert!(p.is_empty());
    assert_eq!(summary["selection"]["columns"], json!([1, 3]));
    assert_eq!(summary["selection"]["x"]["breakpoints"], json!([70., 40., 25.]));
    let mut invalid = step.clone();
    invalid["x"]["unit"] = json!("RPM");
    assert!(propose(&m, &image, &image, &invalid).is_err());
    m.x_axis.source = AxisSource::Fixed { values: vec![100., 70., 70., 30., 0.] };
    let mut indexed = json!({"op":"smooth","columns":[0,4],"along":"x"});
    assert!(propose(&m, &image, &image, &indexed).is_err());
    indexed["spacing"] = json!("index");
    assert!(!propose(&m, &image, &image, &indexed).unwrap().0.is_empty());
}

#[test]
fn locked_smoothing_never_writes_the_anchor_or_its_halo() {
    let m = curve(7);
    let base = Image::new(vec![200, 0, 80, 100, 80, 0, 200]);
    let mut image = Image::new(base.data().to_vec());
    let s = json!({"op":"smooth","columns":[1,5],"spacing":"index","along":"x","locked":[[0,3]],"passes":2});
    run(&m, &mut image, &base, s);
    assert_eq!(image.data(), [200, 0, 58, 100, 58, 0, 200]);
}

#[test]
fn surface_modes_fix_distinct_anchors_and_read_the_same_starting_grid() {
    let m = MapDef::new("sample", "e", 0, 3, 3, DataMode::U8);
    let base = Image::new(vec![0, 10, 0, 10, 100, 10, 0, 10, 0]);
    for (op, middle, edge) in [("blend", 20, 10), ("bilinear", 0, 0), ("smooth", 30, 10)] {
        let mut image = Image::new(base.data().to_vec());
        let mut step = json!({"op":op,"rows":[0,2],"columns":[0,2],"spacing":"index"});
        if op != "bilinear" {
            step["along"] = json!("both");
        }
        run(&m, &mut image, &base, step);
        assert_eq!(image.data(), [0, edge, 0, edge, middle, edge, 0, edge, 0]);
    }
    let mut image = Image::new(base.data().to_vec());
    run(&m, &mut image, &base, json!({"op":"smooth","cell":[1,1],"spacing":"index","along":"both","lockEdges":false}));
    assert_eq!(image.data(), [0, 10, 0, 10, 30, 10, 0, 10, 0]);
}

#[test]
fn mathematical_targets_are_checked_after_storage_rounding() {
    let m = curve(3);
    let image = Image::new(vec![0, 1, 5]);
    let (p, summary) = propose(&m, &image, &image, &json!({"op":"interpolate","columns":[0,2],"along":"x","spacing":"index"})).unwrap();
    assert_eq!(p.patches[0].after, [2]);
    assert_eq!(summary["examples"][0]["requested"], 2.5);
    assert_eq!(summary["maxRoundingError"], 0.5);
    assert_eq!(summary["roundedCells"], 1);
    for invalid in [
        json!({"op":"set","cell":[0,1],"value":1.6,"maxMovement":"0.75"}),
        json!({"op":"clamp","cell":[0,1],"min":"1.3"}),
        json!({"op":"set","cell":[0,2],"value":256}),
    ] {
        assert!(propose(&m, &image, &image, &invalid).is_err());
    }
}

#[test]
fn staged_scalar_ops_handle_signed_mirrored_fields_and_padding() {
    let mut m = curve(2);
    m.mirror_x = true;
    m.signed = true;
    m.cell_stride = 1;
    m.bits = Some(BitField { offset: 0, width: 4 });
    let base = Image::new(vec![0xa4, 0xff, 0xbe]);
    let mut image = Image::new(base.data().to_vec());
    for (step, want) in [
        (json!({"op":"percent","cell":[0,0],"value":"50"}), 0xbd),
        (json!({"op":"add","cell":[0,0],"value":4}), 0xb1),
        (json!({"op":"clamp","cell":[0,0],"max":0}), 0xb0),
        (json!({"op":"restore","cell":[0,0]}), 0xbe),
    ] {
        run(&m, &mut image, &base, step);
        assert_eq!(image.data(), [0xa4, 0xff, want]);
    }
}

#[test]
fn reporting_includes_reversed_and_new_extrema_at_the_selection_boundary() {
    let m = curve(4);
    let image = Image::new(vec![0, 2, 4, 6]);
    let (_, summary) = propose(&m, &image, &image, &json!({"op":"set","cell":[0,1],"value":7})).unwrap();
    assert_eq!(summary["checks"]["reversals"]["pairs"], 1);
    assert_eq!(summary["checks"]["newExtrema"]["count"], 2);
    assert_eq!(summary["checks"]["boundarySteps"]["increased"], 2);
}

#[test]
fn resample_requires_an_explicit_axis_and_checks_reference_identity() {
    let mut m = curve(3);
    m.x_axis.source = AxisSource::Memory { address: 3, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let base = Image::new(vec![0, 10, 20, 0, 10, 20]);
    let mut image = Image::new(base.data().to_vec());
    let r = run(&m, &mut image, &base, json!({"op":"resample","xValues":[0,"5",20]}));
    assert_eq!(image.data(), [0, 5, 20, 0, 5, 20]);
    assert_eq!(r["axisChanges"]["x"], 1);
    assert_eq!(r["changedCells"], 1);
    for step in [
        json!({"op":"smooth","columns":[0,2],"along":"x","reference":"original"}),
        json!({"op":"resample","xValues":[0,0.2,20]}),
        json!({"op":"resample","xValues":[0,12,20],"cell":[0,0]}),
    ] {
        assert!(propose(&m, &image, &base, &step).is_err());
    }
}

#[test]
fn malformed_or_ambiguous_operations_fail_closed() {
    let mut m = curve(3);
    let image = Image::new(vec![5, 6, 7]);
    for step in [
        json!({"op":"set","cell":[0,0],"value":"NaN"}),
        json!({"op":"set","cell":[0,0],"value":"7","max":9}),
        json!({"op":"set","cell":[0,0],"value":2,"unit":"wrong"}),
        json!({"op":"add","row":[0,0],"value":2}),
        json!({"op":"add","value":2}),
        json!({"op":"set","rows":[0,0],"cell":[0,0],"value":2}),
        json!({"op":"restore","columns":[2,1]}),
        json!({"op":"restore","cell":[0,3]}),
        json!({"op":"blend","columns":[0,2],"along":"x"}),
        json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index","locked":[[0,3]]}),
        json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index","passes":0}),
        json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index","strength":1.1}),
        json!({"op":"set","cell":[0,1],"value":2,"address":0}),
    ] {
        assert!(propose(&m, &image, &image, &step).is_err(), "{step}");
    }
    m.value_texts = vec![ValueText { stored: 5, text: "on".into() }];
    let smooth = json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index"});
    assert!(propose(&m, &image, &image, &smooth).is_err());
    m.value_texts.clear();
    m.read_only = true;
    assert!(propose(&m, &image, &image, &json!({"op":"restore","cell":[0,0]})).is_err());
    assert_eq!(schema()["additionalProperties"], false);
}

#[test]
fn axes_cannot_alias_value_writes() {
    let mut m = curve(3);
    m.x_axis.source = AxisSource::Memory { address: 0, storage: DataMode::U8, signed: false, factor: 1., offset: 0., formula: None };
    let image = Image::new(vec![0, 5, 10]);
    for step in [json!({"op":"set","cell":[0,1],"value":6}), json!({"op":"resample","xValues":[0,6,10]})] {
        assert!(propose(&m, &image, &image, &step).is_err());
    }
}

#[test]
fn y_selection_and_blend_follow_the_displayed_grid() {
    let mut m = MapDef::new("sample", "e", 0, 2, 4, DataMode::U8);
    m.rows_reversed = true;
    m.y_axis.source = AxisSource::Fixed { values: vec![2000., 2500., 3000., 4000.] };
    m.y_axis.unit = "rpm".into();
    let base = Image::new(vec![9, 64, 9, 0, 9, 0, 9, 0]);
    let mut image = Image::new(base.data().to_vec());
    let summary = run(
        &m,
        &mut image,
        &base,
        json!({"op":"blend","along":"y","columns":[1,1],
        "y":{"min":2000,"unit":"rpm"},"curve":"smoothstep","strength":0.5}),
    );
    assert_eq!(image.data(), [9, 64, 9, 16, 9, 5, 9, 0]);
    assert_eq!(summary["selection"]["rows"], json!([0, 3]));
}

#[test]
fn nonlinear_rounding_and_invalid_smoothing_neighbours_are_blocked() {
    let mut m = curve(3);
    m.reciprocal = true;
    m.factor = 100.;
    let image = Image::new(vec![0, 2, 5]);
    let invalid = json!({"op":"smooth","columns":[0,2],"along":"x","spacing":"index"});
    assert!(propose(&m, &image, &image, &invalid).is_err());
    assert!(propose(&m, &image, &image, &json!({"op":"set","cell":[0,1],"value":250})).is_err());
    let (_, report) = propose(&m, &image, &image, &json!({"op":"set","cell":[0,1],"value":24})).unwrap();
    assert_eq!(report["examples"][0]["stored"], 25.);
    assert_eq!(report["checks"]["reversals"]["status"], "unavailable");
}
