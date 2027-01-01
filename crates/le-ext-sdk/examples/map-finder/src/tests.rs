//! The generator of made-up images and the two figures. No file is read:
//! every byte here comes from a seed.

use std::collections::BTreeSet;

use super::score::{Proposal, Score, Size, matches};
use super::synth::{Cells, Decoy, Layout, MIN_LEN, Noise, Spec, make};

const KIB: usize = 1024;

fn cells_at(bytes: &[u8], cells: Cells, at: u64, count: usize) -> Vec<u16> {
    (0..count).map(|i| cells.read(bytes, at as usize + i * cells.width())).collect()
}

fn rises(axis: &[u16]) -> bool {
    axis.windows(2).all(|pair| pair[0] < pair[1])
}

/// How many counts a layout starts with.
fn counts(layout: Layout) -> usize {
    match layout {
        Layout::Table => 2,
        Layout::Curve => 1,
        Layout::TableWithoutSizes => 0,
    }
}

/// Where the well-formed record that starts at `start` ends, read as `layout`
/// in `cells`: its counts, an axis for each that rises over exactly that many
/// values, then the values, all inside the file.
fn record_end(bytes: &[u8], layout: Layout, cells: Cells, start: u64) -> Option<u64> {
    let width = cells.width() as u64;
    let inside = |at: u64, count: u64| at + count * width <= bytes.len() as u64;
    if !inside(start, counts(layout) as u64) {
        return None;
    }
    let sizes = cells_at(bytes, cells, start, counts(layout));
    let mut at = start + sizes.len() as u64 * width;
    for n in &sizes {
        if *n < 2 || !inside(at, *n as u64) || !rises(&cells_at(bytes, cells, at, *n as usize)) {
            return None;
        }
        at += *n as u64 * width;
    }
    let values: u64 = sizes.iter().map(|n| *n as u64).product();
    inside(at, values).then_some(at + values * width)
}

#[test]
fn every_planted_map_reads_back_as_its_truth() {
    let specs = [
        Spec::mixed(1, 256 * KIB),
        Spec::mixed(2, 512 * KIB),
        Spec { odd_starts: true, without_sizes: true, ..Spec::mixed(3, 1024 * KIB) },
    ];
    let (mut kinds, mut noises, mut surfaces, mut orders, mut sizes, mut starts) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for spec in &specs {
        let made = make(spec);
        assert_eq!(made.bytes.len(), spec.len);
        assert!(made.truths.len() >= 50, "seed {}: only {} maps", spec.seed, made.truths.len());
        for (i, t) in made.truths.iter().enumerate() {
            let what = format!("seed {}, map {i} at {:X}", spec.seed, t.start);
            let (columns, rows) = (t.columns as usize, t.rows as usize);
            let width = t.cells.width() as u64;
            let read = |at: u64, count: usize| cells_at(&made.bytes, t.cells, at, count);

            // The parts lie one after another in the order of the layout.
            match t.layout {
                Layout::Table => assert_eq!(read(t.counts.unwrap(), 2), [t.columns as u16, t.rows as u16], "{what}"),
                Layout::Curve => assert_eq!(read(t.counts.unwrap(), 1), [t.columns as u16], "{what}"),
                Layout::TableWithoutSizes => assert_eq!(t.counts, None, "{what}"),
            }
            assert_eq!(t.counts.unwrap_or(t.start), t.start, "{what}");
            assert_eq!(t.x_axis, t.start + counts(t.layout) as u64 * width, "{what}");
            let after_x = t.x_axis + columns as u64 * width;
            if t.layout == Layout::Curve {
                assert_eq!((t.y_axis, t.rows, t.values), (None, 1, after_x), "{what}");
            } else {
                assert_eq!((t.y_axis, t.values), (Some(after_x), after_x + rows as u64 * width), "{what}");
            }
            assert_eq!(t.end, t.values + (columns * rows) as u64 * width, "{what}");

            // The bytes hold the truth's numbers, the values in its stored order.
            let (x, y) = (read(t.x_axis, columns), t.y_axis.map(|at| read(at, rows)).unwrap_or_default());
            assert_eq!((&x, &y), (&t.x, &t.y), "{what}");
            assert!(rises(&x) && rises(&y), "{what}: {x:?} {y:?}");
            let stored = read(t.values, columns * rows);
            let by_rows: Vec<u16> = (0..rows)
                .flat_map(|r| (0..columns).map(move |c| if t.column_major { c * rows + r } else { r * columns + c }))
                .map(|i| stored[i])
                .collect();
            assert_eq!(by_rows, t.z, "{what}");
            assert!(t.z.iter().min() < t.z.iter().max(), "{what}: a planted map is never one value");

            // What the design plants: tables of 4 by 4 to 24 by 20, curves of 4 to 32.
            match t.layout {
                Layout::Curve => assert!((4..=32).contains(&columns), "{what}"),
                _ => assert!((4..=24).contains(&columns) && (4..=20).contains(&rows), "{what}"),
            }
            if t.layout == Layout::TableWithoutSizes {
                // Each rising run starts and ends with its axis, or no size could be read from it.
                let before = t.start.checked_sub(width).map(|at| read(at, 1)[0]);
                assert!(before.is_none_or(|cell| cell >= t.x[0]), "{what}: {before:?} before {:?}", t.x);
                assert!(t.y[0] <= t.x[columns - 1] && stored[0] <= t.y[rows - 1], "{what}");
            }
            if t.cells.width() == 2 && !spec.odd_starts {
                assert_eq!(t.start % 2, 0, "{what}");
            }
            let touches = (i > 0 && made.truths[i - 1].end == t.start) || made.truths.get(i + 1).is_some_and(|next| next.start == t.end);
            assert_eq!(t.chained, touches, "{what}");

            kinds.insert((t.layout, t.cells));
            noises.insert(t.noise);
            surfaces.insert(t.surface);
            orders.insert((t.rows > 1 && t.column_major, t.chained));
            sizes.insert((t.rows > 1, Size::of(t)));
            starts.insert((width, t.start % 2));
        }
    }
    // Everything the finder is to be measured on is really in the images.
    assert_eq!(kinds.len(), 9, "three layouts in three cell kinds: {kinds:?}");
    assert_eq!((noises.len(), surfaces.len()), (3, 4), "{noises:?} {surfaces:?}");
    assert_eq!(orders.len(), 4, "row and column order, alone and in chains: {orders:?}");
    assert_eq!(sizes.len(), 6, "small, medium and large tables and curves: {sizes:?}");
    assert_eq!(starts.len(), 4, "even and odd starts in both widths: {starts:?}");
}

#[test]
fn every_decoy_kind_is_present_and_none_is_a_whole_record() {
    for spec in [Spec::decoys_only(7, MIN_LEN), Spec::mixed(8, MIN_LEN), Spec { odd_starts: true, ..Spec::mixed(9, 300 * KIB + 1) }] {
        let made = make(&spec);
        assert_eq!(made.truths.is_empty(), !spec.maps, "seed {}", spec.seed);
        let kinds: BTreeSet<Decoy> = made.decoys.iter().map(|b| b.kind).collect();
        assert_eq!(kinds.len(), Decoy::ALL.len(), "seed {}: {kinds:?}", spec.seed);

        // The maps and the decoys cover every byte once.
        let mut spans: Vec<(u64, u64)> =
            made.truths.iter().map(|t| (t.start, t.end)).chain(made.decoys.iter().map(|b| (b.start, b.end))).collect();
        spans.sort();
        let mut at = 0;
        for (start, end) in spans {
            assert!(start == at && end > start, "seed {}: {start:X}..{end:X} after {at:X}", spec.seed);
            at = end;
        }
        assert_eq!(at, spec.len as u64);
        assert!(made.truths.iter().all(|t| made.decoy_at(t.start).is_none() && made.decoy_at(t.end - 1).is_none()));

        for b in &made.decoys {
            let what = format!("seed {}, {:?} at {:X}", spec.seed, b.kind, b.start);
            assert_eq!((made.decoy_at(b.start), made.decoy_at(b.end - 1)), (Some(b.kind), Some(b.kind)), "{what}");
            let bytes = &made.bytes[b.start as usize..b.end as usize];
            let whole = b.shape.and_then(|(layout, cells)| record_end(&made.bytes, layout, cells, b.start));
            match b.kind {
                Decoy::Erased => assert!(bytes.iter().all(|byte| *byte == 0xFF), "{what}"),
                Decoy::Zeros => assert!(bytes.iter().all(|byte| *byte == 0), "{what}"),
                // Read the way it was written, a near miss is not a record.
                Decoy::CountTooLarge | Decoy::EqualPair | Decoy::FallsOnce | Decoy::CutByEnd => {
                    assert!(b.shape.is_some() && whole.is_none(), "{what}: {whole:?}")
                }
                // This one is, down to its last byte: only its values give it away.
                Decoy::OverNoise => assert_eq!(whole, Some(b.end), "{what}"),
                _ => assert_eq!(b.shape, None, "{what}"),
            }
            if let Some((_, cells)) = b.shape
                && cells.width() == 2
                && !spec.odd_starts
            {
                assert_eq!(b.start % 2, 0, "{what}");
            }
        }
        let last = made.decoys[made.decoys.len() - 1];
        assert_eq!((last.kind, last.end), (Decoy::CutByEnd, spec.len as u64), "seed {}", spec.seed);
    }
}

#[test]
fn one_seed_gives_the_same_bytes_twice() {
    let spec = Spec::mixed(42, 256 * KIB);
    let first = make(&spec);
    assert!(first == make(&spec), "the same seed gave another image");
    assert!(first.bytes != make(&Spec::mixed(43, 256 * KIB)).bytes, "another seed gave the same image");

    // The same bytes on every machine and in every later build too. Figures
    // measured on these images hold only while this does: after a change to
    // the generator, measure again before putting the new number here.
    let fingerprint = first.bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x0100_0000_01B3));
    assert_eq!(fingerprint, 3_130_412_627_770_515_091, "seed 42, 256 KiB");
}

#[test]
fn the_two_figures_count_exact_proposals_as_found_and_all_others_as_false() {
    let made = make(&Spec::mixed(5, 256 * KIB));
    let truths = &made.truths;
    let len = made.bytes.len();

    let exact: Vec<Proposal> = truths.iter().map(Proposal::exact).collect();
    let perfect = Score::of(truths, &exact, len);
    assert_eq!((perfect.found(|_| true), perfect.false_proposals, perfect.false_share()), (Some(1.0), 0, 0.0));

    // Every other map exactly, then six proposals that are not a planted map.
    let mut proposals: Vec<Proposal> = exact.iter().copied().step_by(2).collect();
    let found = proposals.len();
    let table = truths.iter().skip(1).step_by(2).find(|t| t.layout == Layout::Table).expect("a table that is not proposed");
    let right = Proposal::exact(table);
    proposals.extend([
        Proposal { columns: right.columns + 1, ..right },
        Proposal { cells: if right.cells == Cells::U8 { Cells::U16HiLo } else { Cells::U8 }, ..right },
        Proposal { column_major: !right.column_major, ..right },
        Proposal { y_axis: None, ..right },
        Proposal { address: made.decoys[0].start, ..right },
        // A map counts once: the second proposal of it is false.
        exact[0],
    ]);
    let score = Score::of(truths, &proposals, len);
    let all = score.tally(|_| true);
    assert_eq!((all.planted, all.found), (truths.len(), found));
    assert_eq!((score.proposals, score.false_proposals), (found + 6, 6));
    let hits = matches(truths, &proposals);
    assert_eq!((hits[1], &hits[found..]), (Some(2), &[None; 6][..]), "which map each proposal is, and the false ones last");
    assert_eq!(score.found(|_| true), Some(found as f64 / truths.len() as f64));
    assert_eq!(score.false_share(), 6.0 / (found + 6) as f64);
    assert_eq!(score.false_per_8_mib(), 6.0 * 32.0, "256 KiB is a 32nd of 8 MiB");

    // By class: the curves alone, counted here the plain way.
    let curves: Vec<usize> = (0..truths.len()).filter(|i| truths[*i].layout == Layout::Curve).collect();
    let curves_found = curves.iter().filter(|i| *i % 2 == 0).count();
    assert_eq!(score.found(|c| c.layout == Layout::Curve), Some(curves_found as f64 / curves.len() as f64));
    assert_eq!(score.found(|c| c.layout == Layout::TableWithoutSizes), None, "no such map was planted");
    assert_eq!(score.tally(|c| c.noise <= Noise::OnePercent).planted, truths.iter().filter(|t| t.noise != Noise::FivePercent).count());

    // A curve has one line of values, so its stored order cannot be wrong.
    let curve = Proposal::exact(&truths[curves[0]]);
    assert_eq!(Score::of(truths, &[Proposal { column_major: true, ..curve }], len).false_proposals, 0);

    // The size class is the smaller side; a curve's is its length.
    let mut sized = table.clone();
    for (columns, rows, size) in [
        (5, 1, Size::Small),
        (6, 1, Size::Medium),
        (11, 1, Size::Medium),
        (12, 1, Size::Large),
        (24, 5, Size::Small),
        (12, 20, Size::Large),
    ] {
        (sized.columns, sized.rows) = (columns, rows);
        assert_eq!(Size::of(&sized), size, "{columns} by {rows}");
    }

    // Several images add up before the figures are worked out.
    let mut sum = score.clone();
    sum.add(&perfect);
    assert_eq!(sum.found(|_| true), Some((found + truths.len()) as f64 / (2 * truths.len()) as f64));
    assert_eq!((sum.false_per_8_mib(), sum.false_share()), (6.0 * 16.0, 6.0 / (found + 6 + truths.len()) as f64));
}
