use super::*;
use crate::grid::MapLabel;
use le_core::Image;
use le_core::edit::{Patch, Proposal};
use le_core::maps::{BitField, MapDef};

fn fixture_side(g: &HexGrid, maps: Vec<MapDef>) -> SideInput {
    SideInput {
        title: "Test".into(),
        pack_ids: Arc::new(Vec::new()),
        pack_names: Arc::default(),
        element_id: maps.first().map(|m| m.element_id.clone()).unwrap_or_default(),
        maps: Arc::new(maps),
        bytes: Arc::new(g.image.data().to_vec()),
        reference: Some(Arc::new(g.image.baseline().to_vec())),
        reference_name: "Original".into(),
        reference_is_other_side: false,
        read_only: false,
    }
}

/// File A with a 16-bit map of 32 cells at 0x100; file B with the same map
/// at 0x340, two cells tuned, under another name but the same ID.
fn files() -> (HexGrid, HexGrid) {
    let mut a: Vec<u8> = (0..0x800u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    let mut b: Vec<u8> = (0..0x800u32).map(|i| (i.wrapping_mul(40503).wrapping_add(7) >> 3) as u8).collect();
    for i in 0..32u16 {
        let v = (900 + i * 41).to_be_bytes();
        a[0x100 + i as usize * 2..][..2].copy_from_slice(&v);
        b[0x340 + i as usize * 2..][..2].copy_from_slice(&v);
    }
    b[0x344..0x346].copy_from_slice(&4000u16.to_be_bytes());
    b[0x350..0x352].copy_from_slice(&4100u16.to_be_bytes());
    let label = |at: usize, text: &str| MapLabel {
        layout: None,
        axes: Vec::new(),
        range: at..at + 64,
        text: text.into(),
        pack_id: "p".into(),
        map_id: "m1".into(),
        step: 2,
        potential: false,
    };
    let (mut ga, mut gb) = (HexGrid::new(Image::new(a)), HexGrid::new(Image::new(b)));
    for g in [&mut ga, &mut gb] {
        let mut v = g.view.clone();
        v.mode = le_core::DataMode::U16HiLo;
        g.set_view(v);
    }
    ga.map_labels = vec![label(0x100, "Boost limit")];
    gb.map_labels = vec![label(0x340, "LDRXN")];
    (ga, gb)
}

fn run(link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid, side: usize, cmd: Cmd) {
    if link.definitions.is_none() {
        let maps = |g: &HexGrid| {
            g.map_labels
                .iter()
                .map(|l| {
                    let mut m = MapDef::new(&l.text, "e", l.range.start as u64, 32, 1, le_core::DataMode::U16HiLo);
                    m.unit = "Nm".into();
                    m.map_id.clone_from(&l.map_id);
                    m
                })
                .collect()
        };
        link.definitions = Some([fixture_side(ga, maps(ga)), fixture_side(gb, maps(gb))]);
    }
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let panes = [
        Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: side == 0 },
        Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: side == 1 },
    ];
    let searching = matches!(cmd, Cmd::Search(..));
    link.command(side, cmd, panes, None);
    if searching {
        found(link, ga, gb);
    }
}

/// Let a click search finish, and take its answer.
fn found(link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid) {
    let started = Instant::now();
    while link.search.is_some() {
        assert!(started.elapsed() < Duration::from_secs(120), "the search never finished");
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        let mut panes = [
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ];
        if !link.take_search(CopyView::Editors, &mut panes) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn a_copy_carries_a_change_over_as_a_difference_or_a_percentage() {
    let cell = |g: &HexGrid, at: usize| u16::from_be_bytes([g.image.data()[at], g.image.data()[at + 1]]);
    let set = |g: &mut HexGrid, at: usize, v: u16| {
        let before = g.image.data()[at..at + 2].to_vec();
        g.commit(Proposal {
            label: "set".into(),
            patches: vec![Patch { offset: at, before, after: v.to_be_bytes().to_vec() }],
            cells: 1,
            clamped: 0,
            merge_key: None,
        });
    };
    for (how, expect) in [(Transfer::Difference, 4100), (Transfer::Percent, 4407)] {
        let (mut ga, mut gb) = files();
        let mut link = Link::new(0, 1);
        link.offset = 0x240;
        link.transfer = how;
        // A tunes one cell of its map: 982 -> 1082 (+100, x1.1018). B holds 4000 there.
        assert_eq!(cell(&ga, 0x104), 982);
        set(&mut ga, 0x104, 1082);
        assert_eq!(cell(&gb, 0x344), 4000);
        ga.jump(0x104);
        run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Map, 1));
        assert_eq!(cell(&gb, 0x344), expect, "{how:?}: {:?}", link.note);
        assert_eq!(gb.changes.len(), 1, "one undo step");
        // Cells A did not change stay as B has them.
        assert_eq!(cell(&gb, 0x350), 4100);
        assert!(
            link.note.as_deref().unwrap().contains(if how == Transfer::Difference { "as a difference" } else { "as a percentage" }),
            "{:?}",
            link.note
        );
    }
    // Raw selections still use current target bytes and disclose clipping.
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.offset = 0x240;
    link.transfer = Transfer::Difference;
    set(&mut gb, 0x344, 65500);
    set(&mut ga, 0x104, 1082);
    ga.move_cursor(0x104, false);
    ga.move_cursor(0x106, true);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Selection, 1));
    assert_eq!(cell(&gb, 0x344), 65500);
    assert!(link.note.as_deref().unwrap().contains("Repeat Copy"));
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Selection, 1));
    assert_eq!(cell(&gb, 0x344), 65535);
    assert!(link.note.as_deref().unwrap().contains("held at the limit"), "{:?}", link.note);
}

#[test]
fn a_selection_is_copied_as_it_is_made_once_auto_copy_is_on() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.offset = 0x240;
    let after = |link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid| {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        link.after([
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ]);
    };
    // What was selected before it was switched on is left alone.
    ga.move_cursor(0x104, false);
    ga.move_cursor(0x106, true);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::AutoCopy);
    after(&mut link, &mut ga, &mut gb);
    assert!(gb.changes.is_empty());
    // A new block goes across, once.
    ga.move_cursor(0x110, false);
    ga.move_cursor(0x112, true);
    after(&mut link, &mut ga, &mut gb);
    after(&mut link, &mut ga, &mut gb);
    assert_eq!(gb.changes.len(), 1, "{:?}", link.note);
    assert_eq!(gb.image.data()[0x350..0x354], ga.image.data()[0x110..0x114]);
    // Off again: nothing more is copied.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::AutoCopy);
    ga.move_cursor(0x120, false);
    ga.move_cursor(0x122, true);
    after(&mut link, &mut ga, &mut gb);
    assert_eq!(gb.changes.len(), 1);
}

#[test]
fn map_commands_cannot_move_the_views_without_a_resolved_pair() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    ga.jump(0x110);
    for what in [What::Map, What::MapName] {
        run(&mut link, &mut ga, &mut gb, 0, Cmd::Search(what, 1));
        assert_eq!(link.offset, 0);
        assert!(link.note.as_deref().unwrap().contains("Compare maps"));
        assert!(link.candidates.is_empty());
    }
    ga.jump(0x10);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Search(What::Map, 1));
    assert!(link.note.as_deref().is_some_and(|n| n.contains("cursor in a map")));
}

#[test]
fn a_map_is_copied_one_way_and_each_side_steps_through_its_own_changes() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    ga.jump(0x110);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Offset(0x240));
    // Line the views up and work the differences out, as a frame does.
    {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        let colours = crate::theme::Colours::for_theme(Default::default());
        let panes = [
            Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: &mut gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ];
        link.before(panes, &colours);
    }
    // A's map into B: B's two tuned cells go back to A's values, as one undo step in B.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Map, 1));
    assert_eq!(gb.image.data()[0x340..0x380], ga.image.data()[0x100..0x140], "{:?}", link.note);
    assert!(gb.changes.can_undo());
    assert!(!ga.changes.can_undo(), "the source is untouched");
    // B's own changes are now stepped through from the bar.
    gb.jump(0);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Own(1, DiffStep::Next));
    assert_eq!(gb.cursor, 0x344);
    // And to the first and the last of them.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Own(1, DiffStep::Last));
    assert_eq!(gb.cursor, 0x350);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Own(1, DiffStep::First));
    assert_eq!(gb.cursor, 0x344);
}

#[test]
fn quick_copy_is_cell_based_preserves_bits_and_uses_originals_only_once() {
    let mut m = MapDef::new("Test", "e", 0, 2, 1, le_core::DataMode::U8);
    m.unit = "Nm".into();
    m.cell_stride = 1;
    let mut ga = HexGrid::new(Image::with_baseline(vec![100, 1, 40], vec![110, 1, 40]).unwrap());
    let mut gb = HexGrid::new(Image::with_baseline(vec![80, 42, 65], vec![84, 42, 69]).unwrap());
    let mut link = Link::new(0, 1);
    link.definitions = Some([fixture_side(&ga, vec![m.clone()]), fixture_side(&gb, vec![m.clone()])]);
    link.transfer = Transfer::Difference;
    for i in 0..2 {
        run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Map, 1));
        if i == 0 {
            assert!(link.note.as_deref().unwrap().contains("Original 80 · current 84 → 90"), "{:?}", link.note);
        }
        assert_eq!(gb.image.data(), &[90, 42, 69], "{:?}", link.note);
        assert_eq!(gb.changes.len(), 1);
    }
    m.bits = Some(BitField { offset: 0, width: 4 });
    link.transfer = Transfer::Absolute;
    link.definitions = Some([fixture_side(&ga, vec![m.clone()]), fixture_side(&gb, vec![m])]);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Map, 1));
    assert_eq!(gb.image.data(), &[0x5e, 42, 0x48], "{:?}", link.note);
    assert_eq!(gb.changes.len(), 2);
}

#[test]
fn auto_does_not_fall_back_to_raw_when_a_known_map_is_incompatible() {
    let mut m = MapDef::new("Test", "e", 0, 1, 1, le_core::DataMode::U8);
    m.unit = "rpm".into();
    let mut n = m.clone();
    n.unit = "kPa".into();
    let mut ga = HexGrid::new(Image::new(vec![1]));
    let mut gb = HexGrid::new(Image::new(vec![2]));
    let mut link = Link::new(0, 1);
    link.definitions = Some([fixture_side(&ga, vec![m]), fixture_side(&gb, vec![n])]);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Auto, 1));
    assert_eq!(gb.image.data(), &[2]);
    assert_eq!(gb.changes.len(), 0);
    assert!(link.note.unwrap().contains("Map copy stopped"));
}

#[test]
fn repeated_raw_deltas_need_a_fresh_review_on_edited_bytes() {
    let mut a = HexGrid::new(Image::with_baseline(vec![100, 1], vec![110, 1]).unwrap());
    let mut b = HexGrid::new(Image::with_baseline(vec![80, 1], vec![84, 1]).unwrap());
    a.view.mode = le_core::DataMode::U8;
    let mut link = Link::new(0, 1);
    link.transfer = Transfer::Difference;
    let copy = |l: &mut Link, a: &mut HexGrid, b: &mut HexGrid| run(l, a, b, 0, Cmd::Copy(CopyWhat::Difference, 1));
    copy(&mut link, &mut a, &mut b);
    assert_eq!(b.image.data()[0], 84);
    assert!(link.note.as_deref().unwrap().contains("baseline 80 · current 84 → 94"), "{:?}", link.note);
    b.commit(Proposal {
        label: "edit".into(),
        patches: vec![Patch { offset: 0, before: vec![84], after: vec![85] }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
    copy(&mut link, &mut a, &mut b);
    assert_eq!(b.image.data()[0], 85);
    copy(&mut link, &mut a, &mut b);
    assert_eq!(b.image.data()[0], 95);
    copy(&mut link, &mut a, &mut b);
    assert_eq!(b.image.data()[0], 95);
    assert!(link.note.as_deref().unwrap().contains("95 → 105"));
}

#[test]
fn quick_map_copy_never_takes_a_padding_byte_for_a_map_cell() {
    let mut m = MapDef::new("Test", "e", 0, 2, 1, le_core::DataMode::U8);
    m.unit = "Nm".into();
    m.cell_stride = 1;
    let mut a = HexGrid::new(Image::new(vec![100, 0xAA, 40]));
    let mut b = HexGrid::new(Image::new(vec![80, 0xBB, 65]));
    a.view.mode = le_core::DataMode::U8;
    a.jump(1);
    let mut link = Link::new(0, 1);
    link.definitions = Some([fixture_side(&a, vec![m.clone()]), fixture_side(&b, vec![m])]);
    for what in [CopyWhat::Map, CopyWhat::Auto] {
        run(&mut link, &mut a, &mut b, 0, Cmd::Copy(what, 1));
        assert_eq!(b.image.data(), &[80, 0xBB, 65]);
        assert!(link.note.as_deref().unwrap().contains("padding"));
    }
}

#[test]
fn quick_map_copy_resamples_the_recipient_original_and_requires_output_units() {
    let mut m = MapDef::new("Curve", "e", 0, 3, 1, le_core::DataMode::U8);
    m.x_axis.source = le_core::maps::AxisSource::Memory {
        address: 3,
        storage: le_core::DataMode::U8,
        signed: false,
        factor: 1.,
        offset: 0.,
        formula: None,
    };
    m.x_axis.unit = "kPa".into();
    let mut a = HexGrid::new(Image::with_baseline(vec![10, 25, 30, 0, 15, 20], vec![10, 27, 30, 0, 15, 20]).unwrap());
    let mut b = HexGrid::new(Image::with_baseline(vec![10, 20, 30, 0, 10, 20], vec![10, 25, 30, 0, 15, 20]).unwrap());
    let mut link = Link::new(0, 1);
    link.transfer = Transfer::Difference;
    link.definitions = Some([fixture_side(&a, vec![m.clone()]), fixture_side(&b, vec![m.clone()])]);
    run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Map, 1));
    assert_eq!(b.changes.len(), 0);
    m.unit = "Nm".into();
    link.definitions = Some([fixture_side(&a, vec![m.clone()]), fixture_side(&b, vec![m])]);
    run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Map, 1));
    assert_eq!(b.image.data(), &[10, 27, 30, 0, 15, 20]);
    assert!(link.note.unwrap().contains("breakpoints changed"));
}

fn settled(link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid) {
    for _ in 0..1000 {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        let panes = [
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ];
        link.read(&panes);
        link.availability(&panes, None);
        if !link.busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("Find never finished");
}

fn view_of(link: &Link, ga: &mut HexGrid, gb: &mut HexGrid) -> View {
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let panes = [
        Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
        Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
    ];
    link.view(0, &panes)
}

fn transfer(link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid, settings: &TransferSettings) {
    // Reads the definitions in, as any command does.
    run(link, ga, gb, 0, Cmd::Tolerance(0));
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let panes = [
        Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
        Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
    ];
    link.transfer_apply(0, settings, panes, None);
}

fn set_cell(g: &mut HexGrid, at: usize, v: u16) {
    let before = g.image.data()[at..at + 2].to_vec();
    g.commit(Proposal {
        label: "set".into(),
        patches: vec![Patch { offset: at, before, after: v.to_be_bytes().to_vec() }],
        cells: 1,
        clamped: 0,
        merge_key: None,
    });
}

fn cell(g: &HexGrid, at: usize) -> u16 {
    u16::from_be_bytes([g.image.data()[at], g.image.data()[at + 1]])
}

#[test]
fn find_colours_the_arrows_by_what_each_search_finds_and_whether_the_files_are_lined_up() {
    use crate::kit::Light;
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.debounce = Duration::ZERO;
    ga.move_cursor(0x100, false);
    ga.move_cursor(0x13e, true);
    // Find off: the arrows stay plain, and nothing is worked out.
    settled(&mut link, &mut ga, &mut gb);
    assert!(view_of(&link, &mut ga, &mut gb).found.iter().flatten().all(|f| *f == Found::default()));
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Auto);
    settled(&mut link, &mut ga, &mut gb);
    let view = view_of(&link, &mut ga, &mut gb);
    // A's selection is found in B (red); B has no selection, so nothing is found in A.
    let into_b = view.found[What::Selection.index()][1];
    assert_eq!(into_b.light, Light::Found, "{into_b:?}");
    assert!(into_b.places >= 1);
    assert_eq!(view.found[What::Selection.index()][0], Found::default());
    assert_eq!(link.offset, 0, "looking does not move the offset");
    // Lined up at the place found: green.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Offset(0x240));
    settled(&mut link, &mut ga, &mut gb);
    let view = view_of(&link, &mut ga, &mut gb);
    assert_eq!(view.found[What::Selection.index()][1].light, Light::Aligned);
    assert_eq!(link.offset, 0x240);
    // A move of the cursor is looked at again after it rests; the old answer is not kept for a selection that is gone.
    ga.move_cursor(0x100, false);
    settled(&mut link, &mut ga, &mut gb);
    assert_eq!(view_of(&link, &mut ga, &mut gb).found[What::Selection.index()][1], Found::default());
    // Find off again: plain.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Auto);
    assert!(view_of(&link, &mut ga, &mut gb).found.iter().flatten().all(|f| f.light == Light::Off));
}

#[test]
fn filtered_search_arrow_and_click_follow_target_maps_without_moving_the_cursor() {
    let (mut a, mut b) = files();
    b.map_labels.clear();
    a.move_cursor(0x100, false);
    a.move_cursor(0x13e, true);
    let mut link = Link::new(0, 1);
    link.debounce = Duration::ZERO;
    run(&mut link, &mut a, &mut b, 0, Cmd::InsideMaps);
    run(&mut link, &mut a, &mut b, 0, Cmd::Auto);
    let arrow = What::Selection.index();
    settled(&mut link, &mut a, &mut b);
    assert_eq!(view_of(&link, &mut a, &mut b).found[arrow][1], Found::default());
    run(&mut link, &mut a, &mut b, 0, Cmd::Search(What::Selection, 1));
    assert!(link.candidates.is_empty());
    assert!(link.note.as_deref().unwrap().contains("no maps to search"));
    assert_eq!(link.offset, 0);

    // Enabling and moving a map alone should refresh the preview.
    b.map_bands.push((0x340..0x380, false));
    settled(&mut link, &mut a, &mut b);
    assert_eq!(link.places[arrow][1], [0x240]);
    b.map_bands[0].0 = 0x500..0x540;
    settled(&mut link, &mut a, &mut b);
    assert_eq!(view_of(&link, &mut a, &mut b).found[arrow][1], Found::default());
    run(&mut link, &mut a, &mut b, 0, Cmd::Search(What::Selection, 1));
    assert!(link.candidates.is_empty());
}

#[test]
fn filtered_search_finds_a_late_match_and_uses_the_same_limit_as_the_arrow() {
    let pattern = [1, 2, 3, 4];
    let mut a = HexGrid::new(Image::new(pattern.to_vec()));
    let mut b = HexGrid::new(Image::new(pattern.repeat(compare::MAX_FOUND + 1)));
    let mut view = a.view.clone();
    view.mode = le_core::DataMode::U8;
    a.set_view(view);
    a.move_cursor(0, false);
    a.move_cursor(3, true);
    let mut link = Link::new(0, 1);
    link.debounce = Duration::ZERO;
    let arrow = What::Selection.index();
    run(&mut link, &mut a, &mut b, 0, Cmd::Auto);
    settled(&mut link, &mut a, &mut b);
    let count = view_of(&link, &mut a, &mut b).found[arrow][1].places;
    assert_eq!(count, compare::MAX_FOUND);
    run(&mut link, &mut a, &mut b, 0, Cmd::Search(What::Selection, 1));
    assert_eq!(link.candidates.len(), count);
    let last = b.image.len() - pattern.len();
    b.map_bands.push((last..b.image.len(), false));
    run(&mut link, &mut a, &mut b, 0, Cmd::InsideMaps);
    assert!(link.candidates.is_empty());
    settled(&mut link, &mut a, &mut b);
    assert_eq!(link.places[arrow][1], [last as i64]);
    run(&mut link, &mut a, &mut b, 0, Cmd::Search(What::Selection, 1));
    assert_eq!(link.candidates.len(), 1);
    assert_eq!(link.offset, last as i64);
    assert_eq!(view_of(&link, &mut a, &mut b).found[arrow][1].light, crate::kit::Light::Aligned);
}

#[test]
fn the_arrows_that_need_a_selection_or_a_map_say_so_when_they_cannot_apply() {
    let (mut ga, mut gb) = files();
    let link = Link::new(0, 1);
    let view = view_of(&link, &mut ga, &mut gb);
    assert!(view.lacks[0].selection && view.lacks[1].selection);
    assert!(view.lacks[0].map);
    ga.jump(0x110);
    ga.move_cursor(0x104, false);
    ga.move_cursor(0x106, true);
    let view = view_of(&link, &mut ga, &mut gb);
    assert!(!view.lacks[0].selection && !view.lacks[0].map && view.lacks[1].map);
}

#[test]
fn the_transfer_box_opens_for_a_map_copy_and_cancel_writes_nothing() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.offset = 0x240;
    ga.jump(0x110);
    // A selection and a difference copy go straight through.
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Difference, 1));
    assert!(link.dialog.is_none());
    ga.move_cursor(0x104, false);
    ga.move_cursor(0x106, true);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Copy(CopyWhat::Selection, 1));
    assert!(link.dialog.is_none());
    let (mut ga, mut gb) = files();
    link.offset = 0x240;
    ga.jump(0x110);
    run(&mut link, &mut ga, &mut gb, 0, Cmd::TransferValues(1));
    let open = link.dialog.clone().expect("the box is open");
    assert_eq!((open.into, open.maps.clone(), open.can_structure), (1, vec!["Boost limit".to_string()], true));
    let before = gb.image.data().to_vec();
    run(&mut link, &mut ga, &mut gb, 0, Cmd::TransferCancel);
    assert!(link.dialog.is_none());
    assert_eq!(gb.image.data(), &before[..]);
    assert!(gb.changes.is_empty());
    // Between versions of one project there is no structure to transfer.
    link.separate = false;
    run(&mut link, &mut ga, &mut gb, 0, Cmd::TransferEdit(TransferSettings { structure: true, ..Default::default() }));
    run(&mut link, &mut ga, &mut gb, 0, Cmd::TransferValues(1));
    let open = link.dialog.clone().unwrap();
    assert!(!open.can_structure && !open.settings.structure);
}

#[test]
fn the_box_choices_carry_over_as_values_only_changed_cells_or_in_one_direction() {
    let setup = || {
        let (mut ga, gb) = files();
        let mut link = Link::new(0, 1);
        link.offset = 0x240;
        // A tunes two cells of its map: 982 -> 1082 (B holds 4000 there), 1228 -> 3000 (B holds 4100).
        set_cell(&mut ga, 0x104, 1082);
        set_cell(&mut ga, 0x110, 3000);
        ga.jump(0x104);
        (ga, gb, link)
    };
    // Absolute, even unchanged: every cell is A's now.
    let (mut ga, mut gb, mut link) = setup();
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings::default());
    assert_eq!(gb.image.data()[0x340..0x380], ga.image.data()[0x100..0x140], "{:?}", link.note);
    assert_eq!(gb.changes.len(), 1, "one undo step");
    assert!(link.copied.is_some_and(|n| n > 0));
    // Absolute, only what A changed.
    let (mut ga, mut gb, mut link) = setup();
    set_cell(&mut gb, 0x348, 1);
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings { even_unchanged: false, ..Default::default() });
    assert_eq!((cell(&gb, 0x344), cell(&gb, 0x350), cell(&gb, 0x348)), (1082, 3000, 1), "{:?}", link.note);
    // Only where the source is above the target: 1082 is below 4000, 3000 is below 4100.
    let (mut ga, mut gb, mut link) = setup();
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings { even_unchanged: false, only_above: true, ..Default::default() });
    assert_eq!((cell(&gb, 0x344), cell(&gb, 0x350)), (4000, 4100), "{:?}", link.note);
    // Only where it is below: both.
    let (mut ga, mut gb, mut link) = setup();
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings { even_unchanged: false, only_below: true, ..Default::default() });
    assert_eq!((cell(&gb, 0x344), cell(&gb, 0x350)), (1082, 3000), "{:?}", link.note);
    // Difference: B's original plus A's change.
    let (mut ga, mut gb, mut link) = setup();
    link.transfer = Transfer::Difference;
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings::default());
    assert_eq!((cell(&gb, 0x344), cell(&gb, 0x350)), (4100, 4100 + 3000 - 1228), "{:?}", link.note);
    // Percent: B's original times A's ratio.
    let (mut ga, mut gb, mut link) = setup();
    link.transfer = Transfer::Percent;
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings::default());
    assert_eq!(cell(&gb, 0x344), 4407, "{:?}", link.note);
    // Transfer nothing: no values.
    let (mut ga, mut gb, mut link) = setup();
    transfer(&mut link, &mut ga, &mut gb, &TransferSettings { values: false, ..Default::default() });
    assert!(gb.changes.is_empty());
    // A read-only target is refused.
    let (mut ga, mut gb, mut link) = setup();
    run(&mut link, &mut ga, &mut gb, 0, Cmd::Tolerance(0));
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let panes = [
        Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
        Pane { grid: &mut gb, plot: &mut pb, writable: false, title: "Second".into(), hovered: false },
    ];
    link.transfer_apply(0, &TransferSettings::default(), panes, None);
    assert!(link.note.as_deref().unwrap().contains("read-only"), "{:?}", link.note);
    assert!(gb.changes.is_empty());
}

#[test]
fn several_maps_are_transferred_as_one_undo_step_and_skipped_ones_are_counted() {
    let mut m1 = MapDef::new("One", "e", 0x100, 32, 1, le_core::DataMode::U16HiLo);
    m1.unit = "Nm".into();
    let mut m2 = MapDef::new("Two", "e", 0x180, 8, 1, le_core::DataMode::U16HiLo);
    m2.unit = "Nm".into();
    let mut ga = HexGrid::new(Image::new((0..0x400u32).map(|i| (i % 251) as u8).collect()));
    let mut gb = HexGrid::new(Image::new((0..0x400u32).map(|i| (i % 241) as u8).collect()));
    let mut recipients = Vec::new();
    for m in [&m1, &m2] {
        let mut r = m.clone();
        r.address += 0x200;
        recipients.push(r);
    }
    let mut link = Link::new(0, 1);
    link.definitions = Some([fixture_side(&ga, vec![m1.clone(), m2.clone()]), fixture_side(&gb, recipients.clone())]);
    // A third pair whose maps do not fit each other is left out and counted.
    let mut odd = recipients[1].clone();
    odd.columns = 3;
    let pairs = [
        MapPair { donor: m1.clone(), recipient: recipients[0].clone() },
        MapPair { donor: m2.clone(), recipient: recipients[1].clone() },
        MapPair { donor: m2.clone(), recipient: odd },
    ];
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let mut panes = [
        Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
        Pane { grid: &mut gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
    ];
    link.offset = 0x200;
    let done = link.transfer_maps(0, &pairs, &[], &TransferSettings::default(), &mut panes, None);
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(gb.changes.len(), 1, "both maps in one undo step");
    assert_eq!(gb.image.data()[0x300..0x340], ga.image.data()[0x100..0x140]);
    assert_eq!(gb.image.data()[0x380..0x390], ga.image.data()[0x180..0x190]);
    let note = link.note.clone().unwrap();
    assert!(note.contains("2 maps") && note.contains("1 skipped"), "{note}");
}

#[test]
fn the_box_choices_make_the_options_and_say_when_an_original_is_needed() {
    use super::transfer::plan_options;
    use le_core::transfer::Mode;
    let all = TransferSettings::default();
    let (options, needs) = plan_options(Transfer::Absolute, &all);
    assert!(options.all_cells && !needs && options.mode == Mode::Absolute, "every cell, no Original needed");
    let changed = TransferSettings { even_unchanged: false, only_above: true, ..all.clone() };
    let (options, needs) = plan_options(Transfer::Absolute, &changed);
    assert!(!options.all_cells && needs && options.only_above && !options.only_below, "only changed cells are told apart by the Original");
    for (how, mode) in [(Transfer::Difference, Mode::Difference), (Transfer::Percent, Mode::Percent)] {
        let (options, needs) = plan_options(how, &all);
        assert!(needs && !options.all_cells && options.mode == mode, "relative modes always use the Originals");
    }
}

#[test]
fn an_arrow_is_green_only_when_the_offset_is_one_of_the_places_and_plain_with_find_off() {
    use crate::kit::Light;
    let places = [0x240, 0x500];
    assert_eq!(Found::of(&places, 0, true), Found { places: 2, light: Light::Found });
    assert_eq!(Found::of(&places, 0x500, true), Found { places: 2, light: Light::Aligned });
    assert_eq!(Found::of(&[], 0x240, true), Found::default());
    assert_eq!(Found::of(&places, 0x240, false), Found::default());
}

// --- which maps the other project has, and whether they agree ---------------------------------

fn map_at(name: &str, address: u64, cells: &[u8]) -> (MapDef, Vec<u8>) {
    // A four-cell, one-byte map; the bytes of the file it is in are returned with it.
    let m = MapDef::new(name, "e", address, 4, 1, le_core::DataMode::U8);
    let mut file = vec![0x55; 0x400];
    file[address as usize..address as usize + 4].copy_from_slice(cells);
    (m, file)
}

#[test]
fn a_map_is_missing_differs_or_the_same_by_its_shifted_address_in_both_directions() {
    use super::map_state::{MapState::*, Side, states};
    // A's maps at 0x100, 0x120 and 0x140; B has the same places 0x200 further on,
    // with other bytes under the second, and a map of its own at 0x380.
    let mut a_bytes = vec![0x55; 0x400];
    let mut b_bytes = vec![0x55; 0x400];
    let a_maps: Vec<MapDef> = [("one", 0x100u64, [1u8, 2, 3, 4]), ("two", 0x120, [5, 6, 7, 8]), ("three", 0x140, [9, 9, 9, 9])]
        .into_iter()
        .map(|(n, at, cells)| {
            a_bytes[at as usize..at as usize + 4].copy_from_slice(&cells);
            MapDef::new(n, "e", at, 4, 1, le_core::DataMode::U8)
        })
        .collect();
    let b_maps: Vec<MapDef> = [("one", 0x300u64, [1u8, 2, 3, 4]), ("two", 0x320, [5, 6, 7, 9]), ("extra", 0x380, [0, 0, 0, 0])]
        .into_iter()
        .map(|(n, at, cells)| {
            b_bytes[at as usize..at as usize + 4].copy_from_slice(&cells);
            MapDef::new(n, "e", at, 4, 1, le_core::DataMode::U8)
        })
        .collect();
    let (a, b) = (Side { maps: &a_maps, bytes: &a_bytes }, Side { maps: &b_maps, bytes: &b_bytes });
    let of = |maps: &[MapDef], marks: &std::collections::HashMap<String, super::map_state::MapState>| {
        maps.iter().map(|m| marks[&m.map_id]).collect::<Vec<_>>()
    };
    // From A, the other file is 0x200 further; from B, 0x200 back.
    assert_eq!(of(&a_maps, &states(a, b, 0x200)), [Same, Differs, Missing]);
    assert_eq!(of(&b_maps, &states(b, a, -0x200)), [Same, Differs, Missing]);
    // At another offset nothing lines up.
    assert_eq!(of(&a_maps, &states(a, b, 0x100)), [Missing, Missing, Missing]);
    // An address before the start of the file is simply missing.
    assert_eq!(of(&a_maps, &states(a, b, -0x1000)), [Missing, Missing, Missing]);
}

#[test]
fn maps_of_another_size_or_with_several_partners_differ_and_padding_is_ignored() {
    use super::map_state::{MapState::*, Side, pair_up, same_values, states};
    let (one, a_bytes) = map_at("one", 0x100, &[1, 2, 3, 4]);
    let (mut wider, b_bytes) = map_at("one", 0x100, &[1, 2, 3, 4]);
    wider.columns = 3;
    assert!(same_values(&one, &a_bytes, &one, &b_bytes));
    assert!(!same_values(&one, &a_bytes, &wider, &b_bytes), "another size cannot be the same");
    // Two definitions at the partner's address: none can be chosen, so it differs and cannot be paired.
    let twins = vec![one.clone(), {
        let mut t = one.clone();
        t.name = "twin".into();
        t
    }];
    let marks = states(Side { maps: std::slice::from_ref(&one), bytes: &a_bytes }, Side { maps: &twins, bytes: &b_bytes }, 0);
    assert_eq!(marks[&one.map_id], Differs);
    let pairing = pair_up(std::slice::from_ref(&one), &twins, 0);
    assert!(pairing.pairs.is_empty());
    assert_eq!(pairing.unpaired[0].why, super::map_state::Why::Several);
    // Bytes between the cells are not the map's: a stride with other padding is still the same.
    let mut strided = MapDef::new("s", "e", 0x10, 2, 1, le_core::DataMode::U8);
    strided.cell_stride = 1;
    let (mut x, mut y) = (vec![0u8; 0x40], vec![0u8; 0x40]);
    x[0x10] = 7;
    y[0x10] = 7;
    x[0x11] = 0xAA;
    y[0x11] = 0xBB;
    x[0x12] = 8;
    y[0x12] = 8;
    assert!(same_values(&strided, &x, &strided, &y));
    y[0x12] = 9;
    assert!(!same_values(&strided, &x, &strided, &y));
}

#[test]
fn selected_maps_are_paired_by_address_and_the_unpaired_say_why_and_are_named_in_the_note() {
    use super::map_state::{Why, describe_skipped, pair_up};
    let donors: Vec<MapDef> = [("Boost", 0x100u64), ("Torque", 0x120), ("Rev", 0x140)]
        .into_iter()
        .map(|(n, at)| MapDef::new(n, "e", at, 4, 1, le_core::DataMode::U8))
        .collect();
    let target = vec![
        MapDef::new("T-boost", "e", 0x300, 4, 1, le_core::DataMode::U8),
        MapDef::new("T-rev", "e", 0x340, 4, 1, le_core::DataMode::U8),
    ];
    let pairing = pair_up(&donors, &target, 0x200);
    let names: Vec<_> = pairing.pairs.iter().map(|p| (p.donor.name.as_str(), p.recipient.name.as_str())).collect();
    assert_eq!(names, [("Boost", "T-boost"), ("Rev", "T-rev")], "in the order the maps were selected");
    assert_eq!(pairing.unpaired.len(), 1);
    assert_eq!((pairing.unpaired[0].name.as_str(), pairing.unpaired[0].why), ("Torque", Why::NoMapThere));
    assert_eq!(Why::NoMapThere.text(false), "no map there; tick Transfer map structure");
    assert_ne!(Why::NoMapThere.text(true), Why::NoMapThere.text(false));
    let skipped: Vec<(String, String)> = (1..=5).map(|i| (format!("Map {i}"), "no map there".to_string())).collect();
    assert_eq!(describe_skipped(&skipped), "Skipped 5: Map 1 (no map there), Map 2 (no map there), Map 3 (no map there) and 2 more");
    assert_eq!(describe_skipped(&skipped[..1]), "Skipped 1: Map 1 (no map there)");
    assert_eq!(describe_skipped(&[]), "");
}

#[test]
fn skipped_maps_are_named_with_their_reasons_in_the_transfer_note() {
    // Two maps carry over; a third has no partner, which the caller says in `left_out`.
    let mut m1 = MapDef::new("One", "e", 0x100, 4, 1, le_core::DataMode::U8);
    m1.unit = "Nm".into();
    let mut r1 = m1.clone();
    r1.address += 0x200;
    let (mut ga, mut gb) = (HexGrid::new(Image::new(vec![7; 0x400])), HexGrid::new(Image::new(vec![9; 0x400])));
    let mut link = Link::new(0, 1);
    link.offset = 0x200;
    link.definitions = Some([fixture_side(&ga, vec![m1.clone()]), fixture_side(&gb, vec![r1.clone()])]);
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    let mut panes = [
        Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
        Pane { grid: &mut gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
    ];
    let left_out = [("Rev limit".to_string(), "no map there; tick Transfer map structure".to_string())];
    let pairs = [MapPair { donor: m1, recipient: r1 }];
    let note = link.transfer_maps(0, &pairs, &left_out, &TransferSettings::default(), &mut panes, None).unwrap();
    assert!(note.contains("1 skipped") && note.contains("Skipped 1: Rev limit (no map there; tick Transfer map structure)"), "{note}");
    assert_eq!(gb.image.data()[0x300..0x304], [7; 4]);
    assert_eq!(gb.changes.len(), 1);
}

#[test]
fn review_misaligned_relative() {
    // Bytes 1..3 differ. Taken as one LE word their ratio is 260 / 2,
    // which would turn B's first displayed word from 256 into 33,280.
    let mut a = HexGrid::new(Image::with_baseline(vec![0, 2, 0, 0], vec![0, 4, 1, 0]).unwrap());
    let mut b = HexGrid::new(Image::new(vec![0, 1, 0, 0]));
    for g in [&mut a, &mut b] {
        g.set_mode(le_core::DataMode::U16LoHi);
    }
    let mut link = Link::new(0, 1);
    for how in [Transfer::Percent, Transfer::Difference] {
        link.transfer = how;
        for _ in 0..2 {
            run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Difference, 1));
            assert_eq!(b.image.data(), &[0, 1, 0, 0]);
            assert!(b.changes.is_empty() && link.raw_review.is_none());
            assert!(link.note.as_deref().unwrap().contains("whole cells"), "{:?}", link.note);
        }
    }
    link.transfer = Transfer::Absolute;
    run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Difference, 1));
    assert_eq!(b.image.data(), &[0, 4, 1, 0]);
    assert_eq!(b.changes.len(), 1);
}

#[test]
fn relative_copy_rejects_the_entire_selection_when_a_later_range_is_partial_or_clipped() {
    let mut a = HexGrid::new(Image::with_baseline(vec![1; 8], vec![2; 8]).unwrap());
    let mut b = HexGrid::new(Image::new(vec![3; 6]));
    for g in [&mut a, &mut b] {
        g.set_mode(le_core::DataMode::U16HiLo);
    }
    let mut link = Link::new(0, 1);
    link.transfer = Transfer::Difference;
    for (end, why) in [(5, "source range"), (8, "outside the target")] {
        a.select_ranges(vec![0..2, 4..end]);
        run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
        assert!(link.note.as_deref().unwrap().contains(why), "{:?}", link.note);
        assert_eq!(b.image.data(), &[3; 6]);
        assert!(b.changes.is_empty());
    }
}

#[test]
fn relative_copy_checks_both_origins_and_the_numeric_format_before_writing() {
    use le_core::DataMode::{U8, U16HiLo, U16LoHi};
    let mut a = HexGrid::new(Image::with_baseline(vec![1, 0, 2, 0], vec![2, 0, 4, 0]).unwrap());
    let mut b = HexGrid::new(Image::new(vec![9, 10, 0, 20, 0]));
    a.set_mode(U16LoHi);
    a.move_cursor(2, true);
    let mut link = Link::new(0, 1);
    link.transfer = Transfer::Percent;
    link.offset = 1;
    for (mode, signed) in [(U8, false), (U16HiLo, false), (U16LoHi, true)] {
        b.set_mode(mode);
        b.view.signed = signed;
        run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
        assert!(link.note.as_deref().unwrap().contains("both views"), "{:?}", link.note);
    }
    b.view.signed = false;
    run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
    assert!(link.note.as_deref().unwrap().contains("target range"), "{:?}", link.note);
    assert_eq!(b.image.data(), &[9, 10, 0, 20, 0]);
    assert!(b.changes.is_empty());

    // An odd offset is correct when it lines up the two views' cell boundaries.
    b.set_origin(1);
    run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
    assert_eq!(b.image.data(), &[9, 20, 0, 40, 0], "{:?}", link.note);
    assert_eq!(b.changes.len(), 1);
}

#[test]
fn clipped_selection_needs_an_explicit_repeat_and_zero_overlap_is_distinct() {
    for size in [3, 2] {
        let mut a = HexGrid::new(Image::new(vec![1, 2, 3, 4]));
        let mut b = HexGrid::new(Image::new(vec![9; size]));
        for g in [&mut a, &mut b] {
            g.set_mode(le_core::DataMode::U16HiLo);
        }
        a.select_ranges(vec![2..4]);
        let mut link = Link::new(0, 1);
        link.transfer = Transfer::Absolute;
        run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
        assert!(b.changes.is_empty());
        if size == 2 {
            assert!(link.note.unwrap().contains("do not overlap"));
        } else {
            assert!(link.note.as_deref().unwrap().contains("1 of 2"));
            run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
            assert_eq!(b.image.data(), &[9, 9, 3]);
            b.undo();
            assert_eq!(b.image.data(), &[9, 9, 9]);
        }
    }
}

#[test]
fn a_non_finite_float_refuses_the_whole_relative_copy() {
    let bin = |v: f32| [1f32.to_le_bytes(), v.to_le_bytes()].concat();
    for v in [2e38, f32::NAN, f32::INFINITY] {
        let mut a = HexGrid::new(Image::with_baseline(bin(1.), [2f32.to_le_bytes(); 2].concat()).unwrap());
        let mut b = HexGrid::new(Image::new(bin(v)));
        for g in [&mut a, &mut b] {
            g.set_mode(le_core::DataMode::F32LoHi);
        }
        a.select_ranges(vec![0..8]);
        let mut link = Link::new(0, 1);
        link.transfer = Transfer::Percent;
        run(&mut link, &mut a, &mut b, 0, Cmd::Copy(CopyWhat::Selection, 1));
        assert_eq!(b.image.data(), bin(v));
        assert!(link.note.unwrap().contains("target 0x4"));
    }
}

#[test]
fn a_click_on_a_search_arrow_does_not_wait_and_a_newer_search_stops_the_older() {
    let (mut ga, mut gb) = files();
    ga.move_cursor(0x100, false);
    ga.move_cursor(0x13e, true);
    let mut link = Link::new(0, 1);
    let click = |link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid, cmd: Cmd| {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        let panes = [
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ];
        link.command(0, cmd, panes, None);
    };
    let stops = |link: &Link| link.search.as_ref().map(|s| s.looking.stop.clone());
    let stopped = |stop: &Arc<std::sync::atomic::AtomicBool>| stop.load(std::sync::atomic::Ordering::Relaxed);
    // The click comes back before there is an answer, and the bar says so.
    click(&mut link, &mut ga, &mut gb, Cmd::Search(What::Selection, 1));
    let first = stops(&link).expect("the search runs in the background");
    assert_eq!(link.offset, 0);
    assert!(link.busy() && !stopped(&first));
    assert!(view_of(&link, &mut ga, &mut gb).searching);
    assert_eq!(link.note.as_deref(), Some("Searching Second for the selection…"));
    // A newer one stops it.
    click(&mut link, &mut ga, &mut gb, Cmd::Search(What::Cursor, 1));
    let second = stops(&link).unwrap();
    assert!(stopped(&first) && !stopped(&second));
    // So does a choice it was not made with, and nothing is said to be running then.
    click(&mut link, &mut ga, &mut gb, Cmd::Tolerance(5));
    assert!(stopped(&second) && !link.busy());
    assert_eq!(link.note, None);
    click(&mut link, &mut ga, &mut gb, Cmd::Search(What::Selection, 1));
    let third = stops(&link).unwrap();
    click(&mut link, &mut ga, &mut gb, Cmd::Offset(4));
    assert!(stopped(&third));
    assert_eq!(link.offset, 4);
    // Left alone, it lines the files up as it always did.
    click(&mut link, &mut ga, &mut gb, Cmd::Search(What::Selection, 1));
    found(&mut link, &mut ga, &mut gb);
    assert_eq!(link.offset, 0x240);
    assert!(link.note.as_deref().unwrap().contains("at 00000340"), "{:?}", link.note);
}

#[test]
fn a_file_that_changes_during_a_search_ends_it() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
    macro_rules! panes {
        () => {
            [
                Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
                Pane { grid: &mut gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
            ]
        };
    }
    link.command(0, Cmd::Search(What::Cursor, 1), panes!(), None);
    set_cell(&mut gb, 0x10, 77);
    link.before(panes!(), &Colours::LIGHT);
    link.after(panes!());
    assert!(link.search.is_none());
    assert_eq!(link.offset, 0);
    assert!(link.note.as_deref().unwrap().contains("changed during the search"), "{:?}", link.note);
}

#[test]
fn a_look_that_find_no_longer_needs_is_stopped() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.debounce = Duration::ZERO;
    link.auto = true;
    let mut look = |cursor: usize| {
        ga.jump(cursor);
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        let panes = [
            Pane { grid: &mut ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: &mut gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ];
        link.read(&panes);
        link.availability(&panes, None);
        link.avail.job.as_ref().map(|job| job.stop.clone())
    };
    let first = look(0x100).expect("a look runs");
    let second = look(0x200).expect("another one");
    assert!(first.load(std::sync::atomic::Ordering::Relaxed), "the cursor moved on");
    assert!(!second.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn a_map_reached_while_a_search_runs_does_not_end_it() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.connect = false;
    link.auto = true;
    link.debounce = Duration::from_secs(1 << 20);
    ga.jump(0x110);
    gb.jump(0x350);
    let after = |link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid, hovered: usize| {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        link.after([
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: hovered == 0 },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: hovered == 1 },
        ]);
    };
    after(&mut link, &mut ga, &mut gb, 0);
    assert_eq!(link.auto_at.as_ref().map(|at| at.0), Some(0));
    let reply = link.search_waiting(CopyView::Editors);
    let stop = link.search.as_ref().unwrap().looking.stop.clone();
    // The mouse goes over the other window, whose cursor is in a map too.
    after(&mut link, &mut ga, &mut gb, 1);
    assert_eq!(link.auto_at.as_ref().map(|at| at.0), Some(1), "Find looked for that map");
    // Then the cursor leaves the map and comes to another one.
    ga.map_labels.push(MapLabel { range: 0x200..0x240, map_id: "m2".into(), ..ga.map_labels[0].clone() });
    ga.jump(0x210);
    after(&mut link, &mut ga, &mut gb, 0);
    assert_eq!(link.auto_at.as_ref().map(|at| at.1.start), Some(0x200));
    assert!(link.search.is_some() && !stop.load(std::sync::atomic::Ordering::Relaxed), "the search goes on");
    reply.send(Some(vec![Candidate { offset: 0x240, score: 1.0 }])).unwrap();
    after(&mut link, &mut ga, &mut gb, 0);
    assert_eq!(link.offset, 0x240);
    assert!(link.search.is_none());
}

#[test]
fn a_search_answered_while_a_selection_is_drawn_does_not_move_its_copy() {
    let (mut ga, mut gb) = files();
    let mut link = Link::new(0, 1);
    link.offset = 0x240;
    let after = |link: &mut Link, ga: &mut HexGrid, gb: &mut HexGrid| {
        let (mut pa, mut pb) = (Plot2D::default(), Plot2D::default());
        link.after([
            Pane { grid: ga, plot: &mut pa, writable: true, title: "First".into(), hovered: true },
            Pane { grid: gb, plot: &mut pb, writable: true, title: "Second".into(), hovered: false },
        ]);
    };
    run(&mut link, &mut ga, &mut gb, 0, Cmd::AutoCopy);
    after(&mut link, &mut ga, &mut gb);
    settled(&mut link, &mut ga, &mut gb);
    let reply = link.search_waiting(CopyView::Editors);
    ga.move_cursor(0x110, false);
    ga.set_selecting(true);
    ga.move_cursor(0x112, true);
    reply.send(Some(vec![Candidate { offset: 0x20, score: 1.0 }])).unwrap();
    after(&mut link, &mut ga, &mut gb);
    assert_eq!(link.offset, 0x240, "the answer waits for the mouse");
    assert!(link.busy() && gb.changes.is_empty());
    let before = gb.image.data().to_vec();
    ga.set_selecting(false);
    after(&mut link, &mut ga, &mut gb);
    assert_eq!(gb.changes.len(), 1, "{:?}", link.note);
    assert_eq!(gb.image.data()[0x350..0x354], ga.image.data()[0x110..0x114]);
    assert_eq!(gb.image.data()[0x130..0x134], before[0x130..0x134], "nothing at the place found");
    assert_eq!(link.offset, 0x20, "the answer is used after the copy");
}
