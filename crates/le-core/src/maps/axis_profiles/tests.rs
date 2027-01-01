use super::*;

const RUN: [u16; 4] = [500, 1000, 1500, 2000];

/// The same four breakpoints at 0x00 and 0x10, one of them different at 0x20,
/// and erased bytes at 0x30.
fn image() -> Image {
    let mut bytes = vec![0u8; 0x80];
    for (at, words) in [(0x00, RUN), (0x10, RUN), (0x20, [500, 1000, 1501, 2000]), (0x30, [0xFFFF; 4])] {
        for (i, w) in words.iter().enumerate() {
            bytes[at + 2 * i..at + 2 * i + 2].copy_from_slice(&w.to_be_bytes());
        }
    }
    Image::new(bytes)
}

fn map(axis_at: u64) -> MapDef {
    let mut m = MapDef::new("m", "e", 0x40, 4, 1, DataMode::U8);
    m.x_axis.source =
        AxisSource::Memory { address: axis_at, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
    m
}

fn speed(axis_at: u64) -> MapDef {
    let mut m = map(axis_at);
    (m.x_axis.name, m.x_axis.unit, m.x_axis.precision) = ("Speed".into(), "rpm".into(), Some(0));
    if let AxisSource::Memory { factor, offset, .. } = &mut m.x_axis.source {
        (*factor, *offset) = (0.25, 1.0);
    }
    m
}

fn learned(maps: &[MapDef]) -> (Vec<LearnedAxis>, Learned) {
    let mut axes = Vec::new();
    let got = learn(maps, "e", &image(), &mut axes);
    (axes, got)
}

#[test]
fn an_axis_learned_from_one_map_describes_another_with_the_same_breakpoints() {
    let image = image();
    let (mut axes, got) = learned(&[speed(0)]);
    assert_eq!(got, Learned { added: 1, known: 0, conflicts: 0 });
    assert_eq!(
        axes[0].key,
        AxisKey { storage: DataMode::U16HiLo, signed: false, encoding: AxisEncoding::Direct, words: vec![500, 1000, 1500, 2000] }
    );
    assert_eq!(learn(&[speed(0x10)], "e", &image, &mut axes), Learned { added: 0, known: 1, conflicts: 0 });
    let mut target = map(0x10);
    target.potential = true;
    let AxisVerdict::Described(d) = suggest(&axes, &target, AxisDir::X, &image) else { panic!("nothing suggested") };
    let after = described(&target, AxisDir::X, &d);
    assert_eq!(description(&after.x_axis), description(&speed(0).x_axis));
    assert_eq!(after.axis_values(AxisDir::X, &image), [126.0, 251.0, 376.0, 501.0]);
    assert_eq!(after.comment, "X axis described from learned axes.");
    assert!(after.potential);
    assert_eq!(suggest(&axes, &after, AxisDir::X, &image), AxisVerdict::Nothing, "described already");
}

#[test]
fn a_run_that_differs_by_one_point_in_size_sign_or_storage_is_another_axis() {
    let image = image();
    let (axes, _) = learned(&[speed(0)]);
    let nothing = |m: MapDef| suggest(&axes, &m, AxisDir::X, &image) == AxisVerdict::Nothing;
    assert!(!nothing(map(0x10)));
    assert!(nothing(map(0x20)), "one breakpoint differs");
    let mut shorter = map(0x10);
    shorter.columns = 3;
    assert!(nothing(shorter));
    for change in [0, 1, 2] {
        let mut m = map(0x10);
        if let AxisSource::Memory { storage, signed, .. } = &mut m.x_axis.source {
            match change {
                0 => *signed = true,
                1 => *storage = DataMode::U16LoHi,
                _ => m.x_axis.encoding = AxisEncoding::Add,
            }
        }
        assert!(nothing(m), "change {change}");
    }
    let mut counted = map(0x10);
    counted.x_axis = Axis::default();
    assert!(nothing(counted));
}

#[test]
fn only_confirmed_described_axes_of_the_element_are_learned() {
    let mut potential = speed(0);
    potential.potential = true;
    let mut elsewhere = speed(0);
    elsewhere.element_id = "other".into();
    for m in [potential, elsewhere, map(0), speed(0x30), speed(0x7F)] {
        assert_eq!(learned(std::slice::from_ref(&m)), (Vec::new(), Learned::default()));
    }
    let mut unit_only = map(0);
    unit_only.x_axis.unit = "rpm".into();
    assert_eq!(learned(&[unit_only]).1.added, 1);
}

#[test]
fn two_descriptions_of_one_run_are_a_conflict_that_is_never_applied() {
    let image = image();
    let mut load = speed(0x10);
    load.x_axis.name = "Load".into();
    let (axes, got) = learned(&[speed(0), load]);
    assert_eq!(got, Learned { added: 2, known: 0, conflicts: 1 });
    let AxisVerdict::Conflict(found) = suggest(&axes, &map(0x10), AxisDir::X, &image) else { panic!("no conflict") };
    assert_eq!(found.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Speed", "Load"]);
}

#[test]
fn a_read_only_map_is_refused_and_a_mirrored_one_reads_the_same_run() {
    let image = image();
    let (axes, _) = learned(&[speed(0)]);
    let mut m = map(0x10);
    m.mirror_x = true;
    assert!(matches!(suggest(&axes, &m, AxisDir::X, &image), AxisVerdict::Described(_)));
    m.read_only = true;
    assert_eq!(suggest(&axes, &m, AxisDir::X, &image), AxisVerdict::Refused("Read-only definition".into()));
}

#[test]
fn a_formula_is_learned_and_given_with_its_nearest_line() {
    let image = image();
    let mut source = speed(0);
    if let AxisSource::Memory { formula, .. } = &mut source.x_axis.source {
        *formula = Some(Formula::new("x * 2", None));
    }
    let (axes, _) = learned(&[source]);
    let AxisVerdict::Described(d) = suggest(&axes, &map(0x10), AxisDir::X, &image) else { panic!("nothing suggested") };
    assert_eq!(described(&map(0x10), AxisDir::X, &d).axis_values(AxisDir::X, &image), [1000.0, 2000.0, 3000.0, 4000.0]);
}

#[test]
fn a_stored_entry_is_checked() {
    let (axes, _) = learned(&[speed(0)]);
    let why = |change: fn(&mut LearnedAxis)| {
        let mut a = axes[0].clone();
        change(&mut a);
        a.validate().unwrap_err()
    };
    assert!(why(|a| a.key.words.truncate(1)).contains("breakpoints"));
    assert!(why(|a| a.description.factor = 0.0).contains("factor"));
    assert!(why(|a| a.description.unit = "x".repeat(MAX_NAME_BYTES + 1)).contains("longer"));
}
