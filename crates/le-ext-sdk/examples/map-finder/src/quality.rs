//! The quality bars of the search, on made-up images from fixed seeds.

use super::scan::{Found, Kind, Options, Search, TooDense, find};
use super::score::{Proposal, Score, Size};
use super::synth::{Cells, Layout, Noise, Spec, hostile, make};

const KIB: usize = 1024;

pub fn proposal(found: &Found) -> Proposal {
    Proposal {
        address: found.values(),
        columns: found.columns,
        rows: found.rows,
        cells: match found.kind {
            Kind::U8 => Cells::U8,
            Kind::U16HiLo => Cells::U16HiLo,
            Kind::U16LoHi => Cells::U16LoHi,
        },
        column_major: found.column_major,
        x_axis: Some(found.x_axis()),
        y_axis: found.y_axis(),
    }
}

/// The made-up images hold more maps than a real file, so the cap on the
/// number of maps is lifted for measuring.
fn measure(specs: &[Spec]) -> Score {
    let options = Options { max_maps: 100_000, ..Options::default() };
    let mut sum = Score::default();
    for spec in specs {
        let made = make(spec);
        let (found, more) = find(&made.bytes, &options).expect("a made-up image is not too dense");
        assert!(!more);
        let proposals: Vec<Proposal> = found.iter().map(proposal).collect();
        sum.add(&Score::of(&made.truths, &proposals, made.bytes.len()));
    }
    sum
}

fn mixed(seeds: std::ops::Range<u64>) -> Vec<Spec> {
    let sizes = [256 * KIB, 512 * KIB, 1024 * KIB, 2048 * KIB, 4096 * KIB, 8192 * KIB];
    seeds.zip(sizes.into_iter().cycle()).map(|(seed, len)| Spec::mixed(seed, len)).collect()
}

fn decoys(seeds: std::ops::Range<u64>) -> Vec<Spec> {
    let sizes = [256 * KIB, 1024 * KIB, 4096 * KIB];
    seeds.zip(sizes.into_iter().cycle()).map(|(seed, len)| Spec::decoys_only(seed, len)).collect()
}

/// The figures the design sets bars for, in percent, from twelve images:
/// six with maps and decoys, six with decoys only.
#[derive(Debug)]
struct Figures {
    /// Tables, 16 bit, from 4x4, noise up to 1 %. The bar is 98.
    tables_16_clean: f64,
    /// The same at 5 % noise. The bar is 90.
    tables_16_noisy: f64,
    /// Tables, 8 bit, from 6x6. The bar is 90.
    tables_8: f64,
    /// Curves, 16 bit, from 6 points. The bar is 90.
    curves_16: f64,
    /// Proposals that match no planted map, of all proposals. The bar is 2.
    false_share: f64,
    /// Proposals on the images with decoys only. The bar is none.
    on_decoys: usize,
}

fn figures(first_seed: u64) -> Figures {
    let score = measure(&mixed(first_seed..first_seed + 6));
    let percent = |pick: &dyn Fn(&super::score::Class) -> bool| 100.0 * score.found(pick).expect("the class was planted");
    Figures {
        tables_16_clean: percent(&|c| c.layout == Layout::Table && c.cells != Cells::U8 && c.noise != Noise::FivePercent),
        tables_16_noisy: percent(&|c| c.layout == Layout::Table && c.cells != Cells::U8 && c.noise == Noise::FivePercent),
        tables_8: percent(&|c| c.layout == Layout::Table && c.cells == Cells::U8 && c.size != Size::Small),
        curves_16: percent(&|c| c.layout == Layout::Curve && c.cells != Cells::U8 && c.size != Size::Small),
        false_share: 100.0 * score.false_share(),
        on_decoys: measure(&decoys(first_seed + 50..first_seed + 56)).false_proposals,
    }
}

/// What the search reaches on the seeds it was tuned on, pinned with a small
/// margin so that a change that makes it worse is seen. Three of the design's
/// bars are not reached, and the limits here say so instead of hiding it:
/// 16-bit tables at up to 1 % noise (bar 98), 16-bit curves from 6 points
/// (bar 90) and no proposal at all on decoys (met on these seeds, not on
/// every seed). A square table stored a column at a time cannot be told from
/// one stored a row at a time, and a short curve alone cannot be told from
/// chance.
#[test]
fn the_figures_on_the_tuning_seeds_hold() {
    let f = figures(1000);
    assert!(f.tables_16_clean >= PINNED.tables_16_clean, "{f:?}");
    assert!(f.tables_16_noisy >= PINNED.tables_16_noisy, "{f:?}");
    assert!(f.tables_8 >= PINNED.tables_8, "{f:?}");
    assert!(f.curves_16 >= PINNED.curves_16, "{f:?}");
    assert!(f.false_share <= PINNED.false_share, "{f:?}");
    assert!(f.on_decoys == PINNED.on_decoys, "{f:?}");
}

const PINNED: Figures =
    Figures { tables_16_clean: 96.5, tables_16_noisy: 96.0, tables_8: 94.0, curves_16: 92.0, false_share: 2.0, on_decoys: 0 };

/// Not a test: prints the figures for any seeds, to judge a change on images
/// nobody tuned against. `MAP_FINDER_SEED` is the first seed (default 1000).
#[test]
#[ignore]
fn print_the_figures() {
    let first: u64 = std::env::var("MAP_FINDER_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1000);
    println!("seeds from {first}: {:?}", figures(first));
}

#[test]
fn the_same_image_gives_the_same_list_twice() {
    let made = make(&Spec::mixed(42, 512 * KIB));
    let first = find(&made.bytes, &Options::default()).unwrap();
    assert!(first.0.len() > 100 && first == find(&made.bytes, &Options::default()).unwrap());
    // In pieces, as the plugin reads separate ranges, a find is the same find.
    let cut = made.truths[made.truths.len() / 2].start as usize;
    let options = Options::default();
    let mut search = Search::new(&options, made.bytes.len() as u64);
    search.add(&made.bytes[..cut], 0).unwrap();
    search.add(&made.bytes[cut..], cut as u64).unwrap();
    let pieces = search.finish().0;
    assert!(pieces.iter().all(|f| first.0.contains(f)) && pieces.len() + 4 >= first.0.len());
}

#[test]
fn a_hostile_image_is_refused_whole_and_never_overruns_the_brake() {
    for wide in [false, true] {
        let bytes = hostile(1024 * KIB, wide);
        assert_eq!(find(&bytes, &Options::default()), Err(TooDense));
        // Cut short anywhere, it neither panics nor reads past the end.
        for len in [0, 1, 2, 3, 65, 66, 67, 131, 1000, 4099] {
            let _ = find(&bytes[..len], &Options { odd_starts: true, ..Options::default() });
        }
        let options = Options::default();
        let mut search = Search::new(&options, bytes.len() as u64);
        assert!(search.add(&bytes, 0).is_err());
        // The brake stops within one record of its limit.
        assert!(search.work() < 24_000_000 + 2 * bytes.len() as u64 + 4096);
    }
}
