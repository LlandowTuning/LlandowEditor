use le_core::{
    Image,
    ltdef::{self, ElementInfo, Target},
    maps::{AxisDir, Memory},
};

#[test]
fn imported_layout_uses_only_the_breakpoint_bytes_and_roundtrips() {
    let json = serde_json::json!({
        "format":"ltdef","formatVersion":{"major":1,"minor":2},
        "requires":["axisLayout","sourceMetadata","formula"],
        "target":{"length":5}, "definition":{"name":"Fixture"},
        "maps":[{"mapId":"m","name":"Pressure","address":0,"columns":2,"rows":1,"storage":"u8",
             "reciprocal":true,"factor":1,"bounds":{"min":0,"max":10},
             "sourceMetadata":{"scales":[{"name":"Pressure","unit":"kPa","expression":"x/2"}]},
             "xAxis":{"backwards":true,"stride":1,
               "sourceMetadata":{"source":"Logger","channelId":"P08"},
               "source":{"kind":"memory","storage":"u8","address":2,"signed":false,"factor":1,"offset":0,
                    "formula":{"toShown":"1/x","toStored":"1/y"}}}}]
    });
    let image = Image::new(vec![4, 4, 2, 0xff, 4]);
    let here = [ElementInfo { element_id: "flash".into(), name: "Flash".into(), length: 5, sha256: String::new() }];
    let mut pack = ltdef::read(json.to_string().as_bytes(), &here, Some(image.data())).unwrap().imported.pack;
    let map = &pack.maps[0];
    assert_eq!(map.element_id, "flash");
    assert_eq!(map.value_at(&image, 0, 0), Some(0.25));
    assert!(!map.bounds.contains(11.0));
    assert_eq!(map.axis_values(AxisDir::X, &image), [0.25, 0.5]);
    assert_eq!(map.axis_ranges(AxisDir::X), [2..3, 4..5]);
    assert_eq!(map.axis_offset(AxisDir::X, 0), Some(4));
    assert_eq!(map.axis_offset(AxisDir::X, 1), Some(2));
    assert_eq!(map.axis_offset(AxisDir::X, 2), None);
    assert!(map.validate(4).is_err());
    assert_eq!(map.source_metadata.as_ref().unwrap().scales[0].name, "Pressure");
    assert_eq!(map.x_axis.source_metadata.as_ref().unwrap().channel_id, "P08");
    assert_eq!(pack.schema_version, le_core::maps::PACK_SCHEMA_VERSION);
    let out = ltdef::write(&pack, None, Target { length: 5, ..Target::default() }, Some(Memory::default()));
    let other = ltdef::read(out.as_bytes(), &here, Some(image.data())).unwrap();
    assert_eq!(other.imported.pack.maps, pack.maps);
    pack.maps[0].mirror_x = true;
    assert_eq!(pack.maps[0].axis_values(AxisDir::X, &image), [0.5, 0.25]);
    let mut invalid = json;
    invalid["requires"] = serde_json::json!(["formula", "sourceMetadata"]);
    assert!(ltdef::parse(invalid.to_string().as_bytes()).is_err());
}
