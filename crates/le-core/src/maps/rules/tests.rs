use super::*;

/// A 4×2 16-bit signed map at 0x100 with stored values -10..=60, an X axis of
/// 500, 1000, 1500, 2000 at 0x80 and a Y axis of 10, 20 at 0x90; a twin of it
/// at 0x200 with its own axes at 0x180 and 0x190.
fn fixture() -> (Image, MapDef, MapDef) {
    let mut bytes = vec![0u8; 0x400];
    let mut put = |at: usize, words: &[i16]| {
        for (i, w) in words.iter().enumerate() {
            bytes[at + 2 * i..at + 2 * i + 2].copy_from_slice(&w.to_be_bytes());
        }
    };
    put(0x100, &[-10, 0, 10, 20, 30, 40, 50, 60]);
    put(0x200, &[-9, 1, 11, 21, 31, 41, 51, 59]);
    for (x, y) in [(0x80, 0x90), (0x180, 0x190)] {
        put(x, &[500, 1000, 1500, 2000]);
        put(y, &[10, 20]);
    }
    let map = |name: &str, address, x, y| {
        let mut m = MapDef::new(name, "e", address, 4, 2, DataMode::U16HiLo);
        m.signed = true;
        let axis =
            |address| AxisSource::Memory { address, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
        (m.x_axis.source, m.y_axis.source) = (axis(x), axis(y));
        m
    };
    let mut source = map("Boost target", 0x100, 0x80, 0x90);
    (source.factor, source.offset, source.unit, source.folder) = (0.1, -5.0, "mbar".into(), "Boost".into());
    let mut twin = map("Map at 200", 0x200, 0x180, 0x190);
    (twin.potential, twin.comment) = (true, "seen".into());
    (Image::new(bytes), source, twin)
}

fn rule() -> NamingRule {
    let (image, source, _) = fixture();
    NamingRule::capture(&source, &image).unwrap()
}

#[test]
fn a_rule_captures_the_map_with_a_margin_on_its_range() {
    let r = rule();
    assert_eq!((r.columns, r.rows, r.storage, r.signed), (4, 2, DataMode::U16HiLo, true));
    // -10..60 is 70 wide: a tenth of it on each side.
    assert_eq!((r.low, r.high), (-17.0, 67.0));
    assert_eq!(r.x_ends, Some(AxisEnds { first: 500.0, last: 2000.0 }));
    assert_eq!(r.y_ends, Some(AxisEnds { first: 10.0, last: 20.0 }));
    assert_eq!(
        (r.name.as_str(), r.map_name.as_str(), r.unit.as_str(), r.folder.as_str()),
        ("Boost target", "Boost target", "mbar", "Boost")
    );
    assert_eq!(r.scaling, Some(RuleScaling { factor: 0.1, offset: -5.0 }));
    r.validate().unwrap();
}

#[test]
fn it_matches_the_map_and_its_twin_and_not_one_that_differs_in_one_property() {
    let (image, source, twin) = fixture();
    let r = rule();
    assert!(r.matches(&source, &image) && r.matches(&twin, &image));
    let differs = |change: fn(&mut MapDef)| {
        let mut m = twin.clone();
        change(&mut m);
        !r.matches(&m, &image)
    };
    assert!(differs(|m| m.columns = 3), "columns");
    assert!(differs(|m| m.rows = 1), "rows");
    assert!(differs(|m| m.storage = DataMode::U16LoHi), "byte order");
    assert!(differs(|m| m.signed = false), "sign");
    assert!(differs(|m| m.bits = Some(BitField { offset: 0, width: 8 })), "bits");
    assert!(differs(|m| m.x_axis = Axis::default()), "X axis not read from the file");
    assert!(differs(|m| m.y_axis = Axis::default()), "Y axis not read from the file");
    // A rule that does not look at an axis takes any axis.
    let loose = NamingRule { x_ends: None, y_ends: None, ..r.clone() };
    let mut counted = twin.clone();
    (counted.x_axis, counted.y_axis) = (Axis::default(), Axis::default());
    assert!(loose.matches(&counted, &image));
    for end in [0, 1, 2, 3] {
        let mut other = r.clone();
        let (x, y) = (other.x_ends.as_mut().unwrap(), other.y_ends.as_mut().unwrap());
        *[&mut x.first, &mut x.last, &mut y.first, &mut y.last][end] += 1.0;
        assert!(!other.matches(&twin, &image), "axis end {end}");
    }
}

#[test]
fn the_range_is_inclusive_at_the_margin_and_no_further() {
    let (image, source, _) = fixture();
    let r = rule();
    let with = |first: i16, last: i16| {
        let mut bytes = image.data().to_vec();
        bytes[0x100..0x102].copy_from_slice(&first.to_be_bytes());
        bytes[0x10E..0x110].copy_from_slice(&last.to_be_bytes());
        r.matches(&source, &Image::new(bytes))
    };
    assert!(with(-17, 67));
    assert!(!with(-18, 67));
    assert!(!with(-17, 68));
}

#[test]
fn a_flat_map_gets_one_count_and_the_margin_stays_inside_the_storage() {
    let image = Image::new(vec![0, 0, 0, 0, 255, 255]);
    let flat = |address| {
        let r = NamingRule::capture(&MapDef::new("m", "e", address, 2, 1, DataMode::U8), &image).unwrap();
        (r.low, r.high)
    };
    assert_eq!(flat(0), (0.0, 1.0));
    assert_eq!(flat(4), (254.0, 255.0));
    let float = Image::new([2.0f32, 2.0].iter().flat_map(|v| v.to_be_bytes()).collect());
    let r = NamingRule::capture(&MapDef::new("m", "e", 0, 2, 1, DataMode::F32HiLo), &float).unwrap();
    assert!((r.low - 1.8).abs() < 1e-9 && (r.high - 2.2).abs() < 1e-9);
}

#[test]
fn a_map_that_cannot_be_read_makes_no_rule_and_matches_none() {
    let (image, mut source, _) = fixture();
    source.address = 0x3FC;
    assert!(NamingRule::capture(&source, &image).unwrap_err().contains("values cannot be read"));
    assert!(!rule().matches(&source, &image));
    let (_, mut source, _) = fixture();
    if let AxisSource::Memory { address, .. } = &mut source.x_axis.source {
        *address = 0x3FE;
    }
    assert!(NamingRule::capture(&source, &image).unwrap_err().contains("X axis cannot be read"));
}

#[test]
fn a_formula_is_not_carried_and_a_leading_offset_is_folded_in() {
    let (image, mut source, _) = fixture();
    source.pre_offset = 10.0;
    assert_eq!(NamingRule::capture(&source, &image).unwrap().scaling, Some(RuleScaling { factor: 0.1, offset: -4.0 }));
    source.set_formula(Some(Formula::new("x * x", None)));
    assert_eq!(NamingRule::capture(&source, &image).unwrap().scaling, None);
    let plain = MapDef::new("m", "e", 0x100, 4, 2, DataMode::U8);
    assert_eq!(NamingRule::capture(&plain, &image).unwrap().scaling, None, "no conversion to give");
}

#[test]
fn naming_keeps_a_map_potential_and_records_the_rule() {
    let (image, _, twin) = fixture();
    let Verdict::Named { rule: by, after } = name_map(&[rule()], &twin, &image) else { panic!("not named") };
    assert_eq!(by, "Boost target");
    let mut expected = twin.clone();
    (expected.name, expected.unit, expected.folder) = ("Boost target".into(), "mbar".into(), "Boost".into());
    (expected.factor, expected.offset) = (0.1, -5.0);
    expected.comment = "seen\nNamed by rule “Boost target”.".into();
    assert_eq!(*after, expected);
    assert!(after.potential);
    assert_eq!(name_map(&[rule()], &after, &image), Verdict::Unchanged("Boost target".into()));
}

#[test]
fn an_empty_unit_folder_or_scaling_leaves_the_maps_own() {
    let (image, _, mut twin) = fixture();
    (twin.unit, twin.folder, twin.factor) = ("kPa".into(), "Mine".into(), 2.0);
    let r = NamingRule { unit: String::new(), folder: String::new(), scaling: None, ..rule() };
    let Verdict::Named { after, .. } = name_map(&[r], &twin, &image) else { panic!("not named") };
    assert_eq!((after.unit.as_str(), after.folder.as_str(), after.factor), ("kPa", "Mine", 2.0));
}

#[test]
fn two_rules_that_fit_change_nothing() {
    let (image, _, twin) = fixture();
    let other = NamingRule { name: "Other".into(), map_name: "Other".into(), ..rule() };
    assert_eq!(name_map(&[rule(), other.clone()], &twin, &image), Verdict::Ambiguous(vec!["Boost target".into(), "Other".into()]));
    assert_eq!(name_map(&[], &twin, &image), Verdict::NoRule);
    assert_eq!(name_map(&[NamingRule { columns: 9, ..other }], &twin, &image), Verdict::NoRule);
}

#[test]
fn a_read_only_map_is_refused() {
    let (image, _, mut twin) = fixture();
    twin.read_only = true;
    assert_eq!(name_map(&[rule()], &twin, &image), Verdict::Refused("Boost target".into(), "Read-only definition".into()));
}

#[test]
fn a_rule_is_refused_with_words() {
    let why = |change: fn(&mut NamingRule)| {
        let mut r = rule();
        change(&mut r);
        r.validate().unwrap_err()
    };
    assert!(why(|r| r.name = " ".into()).contains("rule needs a name"));
    assert!(why(|r| r.map_name.clear()).contains("name to give"));
    assert!(why(|r| r.columns = 0).contains("columns × rows"));
    assert!(why(|r| r.low = 100.0).contains("lowest stored number"));
    assert!(why(|r| r.scaling = Some(RuleScaling { factor: 0.0, offset: 0.0 })).contains("factor"));
    assert!(why(|r| r.x_ends = Some(AxisEnds { first: f64::NAN, last: 1.0 })).contains("axis ends"));
}

#[test]
fn a_mirrored_map_keeps_the_axis_order_of_the_file() {
    let (image, _, mut twin) = fixture();
    let r = rule();
    (twin.mirror_x, twin.mirror_y) = (true, true);
    assert!(r.matches(&twin, &image), "mirroring only changes how it is shown");
}
