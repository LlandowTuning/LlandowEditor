//! The map finder example, built for wasm32 and run through the host under
//! the normal limits, on made-up images: it proposes what its search finds
//! natively, nothing the editor refuses, and the same list every time.
//!
//! The images come from the plugin's own generator, included here from its
//! sources. No file is read.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use le_core::{DataMode, Image};
use le_ext::{Ecu, Grants, Host, Limits, Loaded, RunError, RunInput, RunOutput, proposals, trust};

#[path = "../../le-ext-sdk/examples/map-finder/src/scan.rs"]
pub mod scan;
#[path = "../../le-ext-sdk/examples/map-finder/src/score.rs"]
pub mod score;
#[path = "../../le-ext-sdk/examples/map-finder/src/synth.rs"]
pub mod synth;

use scan::{Found, Kind, Options};
use synth::{Spec, hostile, make};

const KIB: usize = 1024;

fn load(test: &str, limits: Limits) -> (Host, Loaded, Grants) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join(test);
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, &["map-finder"]).unwrap();
    let host = Host::new(limits);
    let loaded = host.load(&trust::discover(&root)[0]).expect("the map finder loads");
    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());
    (host, loaded, grants)
}

struct Run<'a> {
    params: &'a [(&'a str, &'a str)],
    selection: Option<std::ops::Range<usize>>,
    order: Option<&'a str>,
}

const PLAIN: Run = Run { params: &[], selection: None, order: None };

fn run(host: &Host, loaded: &Loaded, grants: &Grants, image: &Arc<Image>, how: &Run) -> Result<RunOutput, RunError> {
    let input = RunInput {
        command: "find".into(),
        params: how.params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(),
        image: image.clone(),
        ranges: vec![how.selection.clone().unwrap_or(0..image.len())],
        selection: how.selection.is_some(),
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu: Ecu { byte_order: how.order.map(str::to_string), ..Ecu::default() },
        env: Default::default(),
    };
    host.run(loaded, grants, input, Arc::new(AtomicBool::new(false)))
}

/// Where the values are, columns, rows, cells, column order, confidence and the two axes.
type Said = (u64, u32, u32, DataMode, bool, Option<u8>, Option<u64>, Option<u64>);

/// What a proposal says, in the terms of the native search.
fn said(map: &le_ext::NewMap) -> Said {
    let axis = |a: &Option<le_ext::NewAxis>| a.as_ref().map(|a| a.address);
    (map.address, map.columns, map.rows, map.storage, map.column_major, map.confidence, axis(&map.x_axis), axis(&map.y_axis))
}

fn found(f: &Found) -> Said {
    let storage = match f.kind {
        Kind::U8 => DataMode::U8,
        Kind::U16HiLo => DataMode::U16HiLo,
        Kind::U16LoHi => DataMode::U16LoHi,
    };
    (f.values(), f.columns, f.rows, storage, f.column_major, Some(f.confidence), Some(f.x_axis()), f.y_axis())
}

#[test]
fn the_built_plugin_proposes_what_the_search_finds_and_the_same_list_twice() {
    let (host, loaded, grants) = load("map-finder", Limits::default());
    let made = make(&Spec::mixed(42, 256 * KIB));
    let image = Arc::new(Image::new(made.bytes.clone()));

    let first = run(&host, &loaded, &grants, &image, &PLAIN).unwrap();
    let second = run(&host, &loaded, &grants, &image, &PLAIN).unwrap();
    assert!(first.maps == second.maps && first.log == second.log, "a second run gave another list");
    assert!(first.bytes.is_empty() && first.values.is_empty(), "a detector proposes no edits");
    assert!(first.log.len() <= 3, "{:?}", first.log);

    // The same list as the search gives natively, in address order.
    let (native, more) = scan::find(&made.bytes, &Options::default()).unwrap();
    assert!(!more && native.len() > 50, "{} finds", native.len());
    assert_eq!(first.maps.iter().map(said).collect::<Vec<_>>(), native.iter().map(found).collect::<Vec<_>>());
    assert!(native.windows(2).all(|pair| pair[0].start < pair[1].start));

    // The editor refuses none of them, and nothing is named beyond shape and place.
    let (defs, refused) = proposals::definitions(&first, "el", made.bytes.len());
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(defs.len(), first.maps.len());
    for (map, f) in first.maps.iter().zip(&native) {
        let name = if f.table {
            format!("Table {}x{} at {:06X}", f.columns, f.rows, f.values())
        } else {
            format!("Curve {} at {:06X}", f.columns, f.values())
        };
        assert_eq!(map.name, name);
        assert!(map.folder.starts_with("With sizes/") && map.unit.is_empty() && map.symbol.is_empty());
        assert!((map.factor, map.offset, map.signed) == (1.0, 0.0, false) && map.confidence.is_some_and(|c| (50..=95).contains(&c)));
    }

    // Measured against what was planted: most maps found, few false proposals.
    let proposed: Vec<score::Proposal> = native
        .iter()
        .map(|f| score::Proposal {
            address: f.values(),
            columns: f.columns,
            rows: f.rows,
            cells: match f.kind {
                Kind::U8 => synth::Cells::U8,
                Kind::U16HiLo => synth::Cells::U16HiLo,
                Kind::U16LoHi => synth::Cells::U16LoHi,
            },
            column_major: f.column_major,
            x_axis: Some(f.x_axis()),
            y_axis: f.y_axis(),
        })
        .collect();
    let figures = score::Score::of(&made.truths, &proposed, made.bytes.len());
    assert!(figures.found(|_| true).unwrap() > 0.8 && figures.false_share() < 0.03, "{figures}");

    // A project that knows the byte order gets that order only.
    let big = run(&host, &loaded, &grants, &image, &Run { order: Some("big"), ..PLAIN }).unwrap();
    assert!(!big.maps.is_empty() && big.maps.iter().all(|m| m.storage != DataMode::U16LoHi));
    assert!(big.maps.iter().any(|m| m.storage == DataMode::U16HiLo) && big.maps.iter().any(|m| m.storage == DataMode::U8));

    // A selection is searched alone, and a typed lowest confidence holds for that run.
    let part = 0x8000..0x20000;
    let inside =
        run(&host, &loaded, &grants, &image, &Run { selection: Some(part.clone()), params: &[("min_confidence", "80")], ..PLAIN }).unwrap();
    assert!(!inside.maps.is_empty() && inside.maps.len() < first.maps.len());
    for map in &inside.maps {
        // At the edges a record that crosses them is seen in the whole file only.
        let edge = (map.address as usize) < part.start + 4096 || map.address as usize + 4096 > part.end;
        let whole = first.maps.iter().find(|m| m.address == map.address);
        assert!(edge || whole.is_some_and(|m| said(m) == said(map)), "{} is not in the whole-file list", map.name);
        assert!(part.contains(&(map.address as usize)) && map.confidence >= Some(80), "{}", map.name);
    }
    let wrong = run(&host, &loaded, &grants, &image, &Run { params: &[("min_confidence", "sure")], ..PLAIN });
    assert_eq!(wrong.unwrap_err(), RunError::Failed("Lowest confidence must be a whole number from 0 to 100.".into()));
}

#[test]
fn a_hostile_image_ends_in_the_plugins_own_words_inside_the_limits() {
    let (host, loaded, grants) = load("map-finder-hostile", Limits::default());
    let dense =
        RunError::Failed("This file is too dense to search within the plugin limits. Select a part and use Structural scan.".into());
    // A whole-file result replaces the one before: all of it or an error, never a part.
    let image = Arc::new(Image::new(hostile(2048 * KIB, true)));
    assert_eq!(run(&host, &loaded, &grants, &image, &PLAIN).unwrap_err(), dense);
    let image = Arc::new(Image::new(hostile(4096 * KIB, false)));
    assert_eq!(run(&host, &loaded, &grants, &image, &PLAIN).unwrap_err(), dense);
    // A selection only adds to what is there: it keeps what it has and says so.
    let part = run(&host, &loaded, &grants, &image, &Run { selection: Some(0..image.len()), ..PLAIN }).unwrap();
    assert!(part.log.iter().any(|line| line.contains("too dense")), "{:?}", part.log);
    let (_, refused) = proposals::definitions(&part, "el", image.len());
    assert!(refused.is_empty(), "{refused:?}");
}

/// Not a test: prints what a search costs. Run it alone, in a release build
/// for the editor's own speed:
/// `cargo test --release -p le-ext --test map_finder -- --ignored --nocapture measure`
#[test]
#[ignore]
fn measure() {
    let (host, loaded, grants) = load("map-finder-measure", Limits::default());
    let report = |what: &str, result: Result<RunOutput, RunError>| match result {
        Ok(out) => {
            println!("{what}: {} maps, {:.2} s, {:.2} G fuel", out.maps.len(), out.elapsed.as_secs_f64(), out.fuel_used as f64 / 1e9)
        }
        Err(e) => println!("{what}: {e}"),
    };
    for mib in [8, 16, 32, 64] {
        let image = Arc::new(Image::new(make(&Spec::mixed(7, mib * 1024 * KIB)).bytes));
        report(&format!("{mib} MiB, maps and decoys"), run(&host, &loaded, &grants, &image, &PLAIN));
        report(
            &format!("{mib} MiB, maps and decoys, byte order known"),
            run(&host, &loaded, &grants, &image, &Run { order: Some("big"), ..PLAIN }),
        );
        let image = Arc::new(Image::new(make(&Spec::decoys_only(7, mib * 1024 * KIB)).bytes));
        report(&format!("{mib} MiB, decoys only"), run(&host, &loaded, &grants, &image, &PLAIN));
        for wide in [false, true] {
            let image = Arc::new(Image::new(hostile(mib * 1024 * KIB, wide)));
            report(&format!("{mib} MiB, hostile, {} bit", if wide { 16 } else { 8 }), run(&host, &loaded, &grants, &image, &PLAIN));
            let all = Run { selection: Some(0..image.len()), ..PLAIN };
            report(
                &format!("{mib} MiB, hostile, {} bit, as a selection", if wide { 16 } else { 8 }),
                run(&host, &loaded, &grants, &image, &all),
            );
        }
    }
    // Peak memory at 64 MiB: the smallest cap the run still fits under.
    let image = Arc::new(Image::new(make(&Spec::decoys_only(7, 64 * 1024 * KIB)).bytes));
    for cap in [70u64, 72] {
        let (host, loaded, grants) = load("map-finder-measure", Limits { memory: cap << 20, ..Limits::default() });
        report(&format!("64 MiB under a cap of {cap} MiB"), run(&host, &loaded, &grants, &image, &PLAIN));
    }
}
