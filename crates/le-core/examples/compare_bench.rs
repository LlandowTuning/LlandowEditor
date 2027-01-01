//! Timings for the compare core on 8 MiB files.
//!
//!     cargo run --release -p le-core --example compare_bench [-- <a.bin> <b.bin> [<a.csv> [<b.csv>]]]
//!
//! With no arguments: A is an 8 MiB synthetic image, B is A moved by 0x1234
//! with another 0x80 bytes inserted half-way and a few hundred bytes changed,
//! and A's maps are 2000 tables, curves and values laid over A. With files,
//! those are timed instead (CSV map lists are WinOLS exports).

use std::time::Instant;

use le_core::compare;
use le_core::maps::{AxisSource, MapDef};
use le_core::{DataMode, synthetic_image};

fn time<T>(label: &str, runs: u32, mut f: impl FnMut() -> T) -> T {
    let mut out = f();
    let start = Instant::now();
    for _ in 0..runs {
        out = f();
    }
    println!("{label:<44} {:>9.2} ms", start.elapsed().as_secs_f64() * 1000.0 / runs as f64);
    out
}

fn synthetic() -> (Vec<u8>, Vec<u8>, Vec<MapDef>, Vec<MapDef>) {
    let a = synthetic_image(8 << 20, 11);
    let half = a.len() / 2;
    let mut b = synthetic_image(0x1234, 12);
    b.extend_from_slice(&a[..half]);
    b.extend_from_slice(&synthetic_image(0x80, 13));
    b.extend_from_slice(&a[half..]);
    for i in 0..300 {
        let at = 0x1234 + i * 27_961 % (b.len() - 0x2000);
        b[at] ^= 0x5A;
    }
    let mut maps = Vec::new();
    for i in 0..2000u64 {
        let at = 0x1000 + i * 4111 % ((8 << 20) - 0x2000);
        let mut m = match i % 3 {
            0 => MapDef::new(&format!("Table {i}"), "e", at + 32, 16, 12, DataMode::U16HiLo),
            1 => MapDef::new(&format!("Curve {i}"), "e", at, 16, 1, DataMode::U8),
            _ => MapDef::new(&format!("Value {i}"), "e", at, 1, 1, DataMode::U16HiLo),
        };
        if i % 3 == 0 {
            m.x_axis.source =
                AxisSource::Memory { address: at, storage: DataMode::U16HiLo, signed: false, factor: 1.0, offset: 0.0, formula: None };
        }
        m.symbol = format!("S{i}");
        maps.push(m);
    }
    // B's own list: the same maps under new IDs where the offsets put them, half of them renamed.
    let b_maps = maps
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let off = if (m.address as usize) < half { 0x1234 } else { 0x12B4 };
            let mut x = compare::moved(m, off).unwrap();
            x.map_id = le_core::maps::new_id();
            if i % 2 == 0 {
                x.symbol.clear();
            }
            x
        })
        .collect();
    (a, b, maps, b_maps)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (a, b, a_maps, b_maps) = if args.len() >= 2 {
        let a = std::fs::read(&args[0]).expect("A");
        let b = std::fs::read(&args[1]).expect("B");
        let pack = |i: usize, img: &[u8]| {
            args.get(i).map_or_else(Vec::new, |p| {
                le_core::ltdef::read(
                    &std::fs::read(p).expect("LTDef"),
                    &[le_core::ltdef::ElementInfo {
                        element_id: "e".into(),
                        name: "".into(),
                        length: img.len() as u64,
                        sha256: le_core::project::fsio::sha256_hex(img),
                    }],
                    Some(img),
                )
                .expect("LTDef")
                .imported
                .pack
                .maps
            })
        };
        let (am, bm) = (pack(2, &a), pack(3, &b));
        (a, b, am, bm)
    } else {
        synthetic()
    };
    println!("A {} bytes, {} maps; B {} bytes, {} maps", a.len(), a_maps.len(), b.len(), b_maps.len());

    let around = a_maps.get(a_maps.len() / 3).map_or(a.len() / 3, |m| m.address as usize);
    let c = time("best_offset, 1 KiB window, whole file", 20, || compare::best_offset(&a, &b, around, 1024, b.len() as u64));
    println!("    {:?}", &c[..c.len().min(3)]);
    time("best_offset, 1 KiB window, ±64 KiB", 50, || compare::best_offset(&a, &b, around, 1024, 1 << 16));
    // A long selection, as the compare window looks for one: in a file of 8 MiB at least.
    let big = b.repeat((8usize << 20).div_ceil(b.len()));
    let cells = around..(around + 1000).min(a.len());
    for percent in [0, 20, 50] {
        time(&format!("find_cells, 500 cells, 8 MiB, ±{percent} %"), 3, || {
            compare::find_cells(&a, &big, cells.clone(), le_core::DataMode::U16HiLo, false, f64::from(percent) / 100.0, 0)
        });
    }
    let r = time("region_offsets", 5, || compare::region_offsets(&a, &b));
    println!("    {} regions; largest {:?}", r.len(), r.iter().max_by_key(|r| r.anchors));
    // The largest region's offset: a window inside a repeating table may fit several places.
    let off = r.iter().max_by_key(|r| r.anchors).map_or(c.first().map_or(0, |c| c.offset), |r| r.offset);
    let d = time("diff_runs", 10, || compare::diff_runs(&a, &b, off));
    println!("    {} runs, {} bytes", d.diffs.len(), d.diffs.bytes());
    let per_map = |m: &MapDef| compare::offset_at(&r, m.address as usize).unwrap_or(off);
    let tally = |ms: &[compare::MapMatch]| {
        let mut h = std::collections::BTreeMap::new();
        for m in ms {
            *h.entry(m.how.label()).or_insert(0) += 1;
        }
        h
    };
    let ms = time("match_maps, B's map list", 5, || compare::match_maps_with(&a_maps, &b_maps, &a, &b, per_map));
    println!("    {:?}", tally(&ms));
    let ms = time("match_maps, no map list in B (bytes only)", 5, || compare::match_maps_with(&a_maps, &[], &a, &b, per_map));
    println!("    {:?}", tally(&ms));
    let rows = time("donor_changes", 5, || compare::donor_changes(&a_maps, &ms, &a, Some(&a), &b, Some(&b)));
    println!("    {} rows", rows.len());
}
