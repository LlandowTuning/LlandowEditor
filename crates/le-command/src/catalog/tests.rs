use super::*;
use le_core::{
    DataMode,
    maps::{Axis, BitField, DetectionEvidence, Origin},
};

fn entry(map: MapDef) -> Entry {
    Entry { pack: "p".into(), pack_name: "Calibrations".into(), origin: Origin::Scan, map }
}

fn workspace<'a>(image: &'a Image, maps: &'a [Entry]) -> Workspace<'a> {
    Workspace { history: None, project: "test", version: "v1", element: "flash", image, maps, writable: true, selection: None }
}

fn curve() -> MapDef {
    let mut map = MapDef::new("Example", "flash", 0, 3, 1, DataMode::U8);
    map.unit = "Nm".into();
    map.x_axis = Axis {
        name: "Speed".into(),
        unit: "rpm".into(),
        precision: None,
        source: AxisSource::Fixed { values: vec![4000., 2000., 1000.] },
        ..Axis::default()
    };
    map
}

#[test]
fn discovery_keeps_handles_across_filters_and_marks_candidates() {
    let image = Image::new(vec![1, 2, 3]);
    let mut unknown = curve();
    unknown.name = "Unclassified".into();
    unknown.potential = true;
    unknown.evidence = Some(DetectionEvidence {
        role: Some("test_role".into()),
        method: "structural".into(),
        bank: Some("B".into()),
        confidence: Some(60),
        ..Default::default()
    });
    let entries = [entry(curve()), entry(unknown)];
    let ws = workspace(&image, &entries);
    let first = context(&ws, &json!({"query":"RPM","limit":1})).unwrap();
    assert_eq!(first["matched"], 2);
    assert_eq!(first["nextOffset"], 1);
    let second = context(&ws, &json!({"offset":1})).unwrap();
    let filtered =
        context(&ws, &json!({"unit":"Nm","role":"test_role","potential":true,"pack":"p","minConfidence":60,"bank":"B"})).unwrap();
    assert_eq!(context(&ws, &json!({"minConfidence":61})).unwrap()["matched"], 0);
    assert_eq!(context(&ws, &json!({"minConfidence":0})).unwrap()["matched"], 1);
    assert_eq!(filtered["maps"], second["maps"]);
    assert_eq!(filtered["maps"][0]["handle"], "m2");
    assert_eq!(filtered["maps"][0]["canEdit"], false);
    assert_eq!(filtered["maps"][0]["detection"]["confidence"], 60);
    assert_eq!(filtered["maps"][0]["detection"]["sourceMatches"], "unknown");
    assert!(context(&ws, &json!({"limit":129})).is_err());
    assert!(context(&ws, &json!({"unrecognised":true})).is_err());
}

#[test]
fn detection_is_attributed_to_the_actual_scanned_image() {
    let image = Image::with_baseline(vec![1, 2, 3], vec![3, 2, 1]).unwrap();
    let entries = [image.baseline(), image.data(), &[9, 9, 9]].map(|data| {
        let mut map = curve();
        map.evidence = Some(DetectionEvidence { source_sha256: hash(data), ..Default::default() });
        entry(map)
    });
    let result = context(&workspace(&image, &entries), &json!({})).unwrap();
    assert_eq!(result["originalSha256"], hash(image.baseline()));
    assert_eq!(result["workingSha256"], hash(image.data()));
    for (i, expected) in ["original", "working", "neither"].iter().enumerate() {
        assert_eq!(result["maps"][i]["detection"]["sourceMatches"], *expected);
    }
}

#[test]
fn physical_selection_and_sampling_use_descending_nonuniform_axes() {
    let image = Image::with_baseline(vec![40, 20, 10], vec![40, 30, 10]).unwrap();
    let entries = [entry(curve())];
    let ws = workspace(&image, &entries);
    let selected = view(&ws, &json!({"map":"m1","detail":"changed","x":{"min":"1000","max":2000,"unit":"rpm"}})).unwrap();
    assert_eq!(selected["region"]["columns"], json!([1, 2]));
    assert_eq!(selected["stats"]["count"], 2);
    assert_eq!(selected["total"], 1);
    assert_eq!(selected["cells"][0]["column"], 1);
    assert_eq!(selected["cells"][0]["delta"], 10.0);
    let sampled = view(&ws, &json!({"map":"m1","detail":"sample","sample":{"x":"3000"}})).unwrap();
    assert_eq!(sampled["sample"]["current"], 35.0);
    assert_eq!(sampled["sample"]["original"], 30.0);
    let result = view(&ws, &json!({"map":"m1","detail":"analysis"})).unwrap();
    assert_eq!(result["analysis"]["x"]["spacing"], "axis");
    assert!((result["analysis"]["x"]["largestDeviation"]["value"].as_f64().unwrap() - 10.0).abs() < 1e-9);
    let result = view(&ws, &json!({"map":"m1","detail":"analysis","columns":[1,1]})).unwrap();
    let dx = &result["analysis"]["delta"]["x"];
    assert_eq!(dx["slopePer"], 1000.0);
    assert_eq!(dx["slopeChanges"][0]["column"], 1);
    assert_eq!(dx["slopeChanges"][0]["value"], 15.0);
}

#[test]
fn selectors_refuse_wrong_units_unordered_axes_unknown_coordinates_and_extrapolation() {
    let image = Image::new(vec![1, 2, 3]);
    let entries = [entry(curve())];
    let ws = workspace(&image, &entries);
    for bad in [
        json!({"map":"m1","x":{"min":100,"unit":"Hz"}}),
        json!({"map":"m1","y":{"min":0,"unit":""}}),
        json!({"map":"m1","columns":[0,1],"x":{"min":1000,"unit":"rpm"}}),
        json!({"map":"m1","x":{"min":3000,"max":3500,"unit":"rpm"}}),
        json!({"map":"m1","detail":"sample","sample":{"x":8000}}),
        json!({"map":"m1","rows":[0,2]}),
        json!({"map":"m1","detail":"grid","column":[0,2]}),
    ] {
        assert!(view(&ws, &bad).is_err(), "{bad}");
    }
    let mut folded = curve();
    folded.x_axis.source = AxisSource::Fixed { values: vec![1., 2., 2.] };
    assert!(select_axis(&folded, &image, AxisDir::X, Some(1.), None, "rpm").is_err());
}

#[test]
fn shared_breakpoints_are_distinct_from_value_collisions_and_bank_hints() {
    let image = Image::with_baseline(vec![1, 2, 3, 4, 5, 6, 1, 2, 3], vec![1, 2, 3, 4, 5, 6, 1, 2, 4]).unwrap();
    let mut first = curve();
    first.x_axis.source = AxisSource::Memory { address: 6, storage: DataMode::U8, signed: false, factor: 1000., offset: 0., formula: None };
    let mut second = first.clone();
    second.address = 3;
    let entries = [entry(first), entry(second)];
    let ws = workspace(&image, &entries);
    let summary = view(&ws, &json!({"map":"m1"})).unwrap();
    assert_eq!(summary["changed"], true);
    assert_eq!(summary["stats"]["changed"], 0);
    assert_eq!(summary["x"]["changed"], 1);
    assert_eq!(summary["permissions"]["resampleX"], true);
    assert!(view(&ws, &json!({"map":"m1","detail":"analysis"})).unwrap()["analysis"]["delta"]["unavailable"].is_string());
    let peer = &summary["relations"]["items"][0];
    assert_eq!(peer["axisStorage"][0]["sameSpans"], true);
    assert_eq!(peer["overlap"], false);
    assert!(peer["bankCandidateReason"].is_null());
    let page = view(&ws, &json!({"map":"m1","detail":"axes","offset":2,"limit":1})).unwrap();
    assert_eq!(page["points"][0]["original"], 3000.0);
    assert_eq!(page["points"][0]["current"], 4000.0);
    assert_eq!(page["nextOffset"], 3);
    let sampled = view(&ws, &json!({"map":"m1","detail":"sample","sample":{"x":3500}})).unwrap();
    assert_eq!(sampled["sample"]["current"], 2.75);
    assert!(sampled["sample"]["original"].is_null());
    assert!(sampled["sample"]["originalUnavailable"].is_string());
}

#[test]
fn logical_paging_ignores_padding_and_other_bits_and_uses_real_conversion() {
    let mut table = MapDef::new("fields", "flash", 0, 2, 2, DataMode::U8);
    table.bits = Some(BitField { offset: 4, width: 4 });
    table.rows_reversed = true;
    table.cell_stride = 1;
    table.reciprocal = true;
    table.factor = 60.;
    let image = Image::with_baseline(vec![0x11, 0, 0x22, 0, 0x33, 0, 0x44], vec![0x12, 1, 0x22, 0, 0x53, 0, 0x44]).unwrap();
    let entries = [entry(table)];
    let ws = workspace(&image, &entries);
    let page = view(&ws, &json!({"map":"m1","detail":"grid","limit":1})).unwrap();
    assert_eq!(page["stats"]["changed"], 1);
    assert_eq!(page["cells"][0]["stored"], 5.);
    assert_eq!(page["cells"][0]["current"], 12.);
    assert_eq!(page["cells"][0]["original"], 20.);
    assert_eq!(page["nextOffset"], 1);
    assert_eq!(page["total"], 4);
    assert_eq!(ws.image.data()[4], 0x53);
}

#[test]
fn bilinear_sample_and_invalid_cell_are_distinguished() {
    let mut table = MapDef::new("surface", "flash", 0, 2, 2, DataMode::U8);
    table.x_axis =
        Axis { name: "x".into(), unit: "s".into(), source: AxisSource::Fixed { values: vec![1., 3.] }, precision: None, ..Axis::default() };
    table.y_axis =
        Axis { name: "y".into(), unit: "m".into(), source: AxisSource::Fixed { values: vec![2., 6.] }, precision: None, ..Axis::default() };
    table.reciprocal = true;
    table.factor = 8.;
    let entries = [entry(table)];
    let image = Image::new(vec![1, 2, 4, 8]);
    let args = json!({"map":"m1","detail":"sample","sample":{"x":2,"y":4}});
    let sample = view(&workspace(&image, &entries), &args).unwrap();
    assert_eq!(sample["sample"]["current"], 3.75);
    let image = Image::new(vec![1, 2, 0, 8]);
    let ws = workspace(&image, &entries);
    let grid = view(&ws, &json!({"map":"m1","detail":"grid"})).unwrap();
    assert_eq!(grid["stats"]["invalid"], 1);
    assert!(grid["cells"][2]["current"].is_null());
    assert!(view(&ws, &args).is_err());
}

#[test]
fn long_curves_and_relations_are_bounded() {
    let size = le_core::maps::MAX_CELLS;
    let image = Image::new(vec![1; size]);
    let large = MapDef::new("long", "flash", 0, size as u32, 1, DataMode::U8);
    let mut entries = vec![entry(large)];
    entries.extend((0..40).map(|_| entry(curve())));
    let ws = workspace(&image, &entries);
    let summary = view(&ws, &json!({"map":"m1"})).unwrap();
    assert_eq!(summary["stats"]["count"], size);
    assert_eq!(summary["relations"]["complete"], false);
    assert!(summary["x"]["values"].is_null());
    assert!(summary.to_string().len() < 12_000);
    let axes = view(&ws, &json!({"map":"m1","detail":"axes","offset":size-1})).unwrap();
    assert_eq!(axes["points"][0]["current"], (size - 1) as f64);
    assert_eq!(axes["points"][1]["axis"], "y");
    assert!(axes["nextOffset"].is_null());
}

#[test]
fn conflicts_and_discrete_labels_are_visible_without_guessing_a_role() {
    let mut map = MapDef::new("Flag", "flash", 0, 2, 1, DataMode::U8);
    map.evidence = Some(DetectionEvidence { conflict: true, note: Some("Inconsistent units".into()), ..Default::default() });
    map.value_texts.push(le_core::maps::ValueText { stored: 1, text: "On".into() });
    let entries = [entry(map)];
    let image = Image::new(vec![1, 0]);
    let ws = workspace(&image, &entries);
    let summary = view(&ws, &json!({"map":"m1"})).unwrap();
    assert_eq!(summary["canEdit"], false);
    assert_eq!(summary["definition"]["evidence"]["note"], "Inconsistent units");
    assert!(summary["definition"]["evidence"]["role"].is_null());
    assert_eq!(summary["permissions"]["continuousSurface"], false);
    assert_eq!(view(&ws, &json!({"map":"m1","detail":"grid"})).unwrap()["cells"][0]["label"], "On");
    assert!(view(&ws, &json!({"map":"m1","detail":"analysis"})).unwrap()["analysis"]["unavailable"].is_string());
}

#[test]
fn candidate_search_only_lists_stored_proposals_even_when_a_header_is_present() {
    let words = [3u16, 2, 10, 20, 30, 5, 15, 0xffff, 2, 3, 4, 5, 6];
    let image = Image::new(words.into_iter().flat_map(u16::to_be_bytes).collect());
    let args = json!({"detail":"candidates","offset":15,"storage":"u16HiLo","signed":true});
    assert_eq!(view(&workspace(&image, &[]), &args).unwrap()["candidates"], json!([]));
    let mut map = MapDef::new("Curve", "flash", 14, 3, 2, DataMode::U16HiLo);
    map.potential = true;
    map.signed = true;
    let entries = [entry(map)];
    let result = view(&workspace(&image, &entries), &args).unwrap();
    assert_eq!(result["method"], "storedProposals");
    assert_eq!(result["candidates"][0]["canEdit"], false);
    assert_eq!(result["candidates"][0]["handle"], "m1");
}

#[test]
fn candidate_search_has_no_arbitrary_layout_or_raw_read_fallback() {
    let image = Image::new(vec![0; 128]);
    let ws = workspace(&image, &[]);
    for storage in view_schema()["properties"]["storage"]["enum"].as_array().unwrap() {
        let result = view(&ws, &json!({"detail":"candidates","offset":127,"storage":storage})).unwrap();
        assert_eq!(result["candidates"], json!([]));
    }
    for args in [
        json!({"detail":"candidates","offset":0,"storage":"u8","rows":[0,2]}),
        json!({"detail":"candidates","offset":0,"storage":"u8","map":"m1"}),
        json!({"detail":"candidates","offset":0,"storage":"f32HiLo"}),
        json!({"detail":"candidates","offset":128,"storage":"u8"}),
        json!({"detail":"candidates","storage":"u8"}),
    ] {
        assert!(view(&ws, &args).is_err(), "{args}");
    }
}
