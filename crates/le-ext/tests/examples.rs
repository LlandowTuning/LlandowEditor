//! Example plugins of le-ext-sdk, built for wasm32 and run end to
//! end: discovered in a plugins folder, granted, run, their proposals turned
//! into an edit or map definitions, applied as one undo step and undone. Also
//! the trust rule: a changed plugin asks for its grant again.
//!
//! The examples are built by `le_ext::examples` with cargo for wasm32-unknown-unknown.
//! That needs the target: `rustup target add wasm32-unknown-unknown`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use le_core::DataMode;
use le_core::Image;
use le_core::edit::{History, PackChange};
use le_core::maps::{AxisDir, MapDef, Origin};
use le_ext::{Capability, Grants, Host, Limits, MapRef, RunError, RunInput, Status, package, proposals, trust};

/// A fresh plugins folder with the named examples installed, as a user would.
fn plugins_folder(test: &str, examples: &[&str]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-folders").join(test);
    let _ = std::fs::remove_dir_all(&root);
    le_ext::examples::install(&root, examples).unwrap();
    root
}

fn input(command: &str, params: &[(&str, &str)], image: Arc<Image>, maps: Vec<MapRef>, selected_map: Option<usize>) -> RunInput {
    let len = image.len();
    RunInput {
        command: command.into(),
        params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(),
        image,
        ranges: vec![0..len],
        selection: false,
        cursor: 0,
        maps,
        selected_map,
        ecu: Default::default(),
        env: Default::default(),
    }
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[test]
fn packaged_detector_reverses_stored_rows_without_reordering_the_axis() {
    let root = plugins_folder("reversed-rows", &["reversed-rows"]);
    let host = Host::new(Limits::default());
    let source = root.join("reversed-rows");
    let archive = root.join("example.ltplugin");
    std::fs::write(&archive, package::pack(&host, &source).unwrap()).unwrap();
    let installed = root.join("installed");
    package::review(&host, &installed, &archive).unwrap().install(false).unwrap();
    let plugin = host.load(&trust::discover(&installed)[0]).unwrap();
    assert_eq!(plugin.manifest.required_revision(), 5);
    let run = |plugin: &le_ext::Loaded, bytes: &[u8]| {
        let mut grants = Grants::default();
        grants.grant(&plugin.manifest, &plugin.hash, &plugin.manifest.requested());
        let request = input("find", &[], Arc::new(Image::new(bytes.to_vec())), Vec::new(), None);
        host.run(plugin, &grants, request, no_cancel())
    };

    let mut bytes = [0u8; 64];
    bytes[0x10..0x16].copy_from_slice(&[3, 232, 7, 208, 11, 184]);
    bytes[0x20..0x2c].copy_from_slice(&[0, 50, 0, 51, 0, 30, 0, 31, 0, 10, 0, 11]);
    for at in [0x10, 0x15, 0x20, 0x2b] {
        let mut other = bytes;
        other[at] ^= 1;
        assert!(run(&plugin, &other).unwrap().maps.is_empty());
    }
    assert!(run(&plugin, &bytes[..0x2b]).unwrap().maps.is_empty());
    let out = run(&plugin, &bytes).unwrap();
    assert!(out.bytes.is_empty() && out.values.is_empty());
    let (defs, issues) = proposals::definitions(&out, "el", bytes.len());
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(defs.len(), 1);
    let map = &defs[0];
    assert!(map.rows_reversed && !map.column_major && !map.mirror_y);
    let mut image = Image::new(bytes.to_vec());
    assert_eq!(map.axis_values(AxisDir::Y, &image), [1000.0, 2000.0, 3000.0]);
    for (index, (offset, value)) in [(0x28, 10.), (0x2a, 11.), (0x24, 30.), (0x26, 31.), (0x20, 50.), (0x22, 51.)].into_iter().enumerate() {
        assert_eq!(map.cell_offset(index / 2, index % 2), offset);
        assert_eq!(map.value_at(&image, index / 2, index % 2), Some(value));
    }
    let mut history = History::default();
    let edit = map.propose_values(&image, &[(map.cell_offset(0, 1), 12.)], "Top right").unwrap();
    history.apply(&mut image, edit);
    let mut expected = bytes;
    expected[0x2b] = 12;
    assert_eq!(image.data(), expected);
    history.undo(&mut image).unwrap();
    assert_eq!(image.data(), bytes);

    // A plugin cannot silently use the new layout with an old manifest.
    let mut underdeclared = plugin.manifest.clone();
    underdeclared.revision = Some(4);
    let found = trust::read_folder(&source);
    let wrong = host.load_bytes(underdeclared, "changed", found.wasm.as_ref().unwrap()).unwrap();
    let error = run(&wrong, &bytes).unwrap_err();
    assert!(matches!(error, RunError::Failed(why) if why.contains("rows_reversed requires revision = 5")));
}

#[test]
fn ff_runs_proposes_maps_that_are_added_as_one_undo_step() {
    let root = plugins_folder("ff-runs", &["ff-runs"]);
    let found = trust::discover(&root);
    assert_eq!(found.len(), 1);
    let plugin = &found[0];
    let host = Host::new(Limits::default());
    let loaded = host.load(plugin).expect("loads");
    assert_eq!(loaded.manifest.requested(), [Capability::ImageRead, Capability::MapsPropose, Capability::Log].into());

    let mut bytes = vec![0x11u8; 0x30000];
    bytes[0x100..0x100 + 100].fill(0xFF); // 100: found
    bytes[0x1000..0x1000 + 64].fill(0xFF); // exactly 64: not longer than 64
    bytes[0xFFF0..0x10000 + 0x200].fill(0xFF); // crosses a 64 KiB read
    bytes[0x2FF00..].fill(0xFF); // runs to the end
    let image = Arc::new(Image::new(bytes));

    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());
    let out = host.run(&loaded, &grants, input("find", &[("min", "64")], image.clone(), Vec::new(), None), no_cancel()).unwrap();
    let found: Vec<(u64, u32)> = out.maps.iter().map(|m| (m.address, m.columns)).collect();
    assert!(out.maps.iter().all(|m| !m.rows_reversed), "older proposals default to ordinary row order");
    assert_eq!(found, vec![(0x100, 100), (0xFFF0, 0x210), (0x2FF00, 0x100)]);
    assert_eq!(out.log[0], "3 runs of 0xFF longer than 64 bytes");

    // The user accepts: the maps go in the plugin's own pack, one undo step.
    let (defs, bad) = proposals::definitions(&out, "el", image.len());
    assert!(bad.is_empty(), "{bad:?}");
    let command = loaded.manifest.command("find").unwrap();
    let mut pack = proposals::owned_pack(&loaded.manifest.id, &loaded.manifest.name, command, std::iter::empty());
    assert_eq!((pack.name.as_str(), pack.origin, pack.owner.as_deref()), ("Find 0xFF runs (plugin)", Origin::Scan, Some("ff-runs:")));
    let before = None;
    pack.maps.extend(defs);
    let mut history = History::default();
    let mut img = Image::new(vec![0; 4]);
    history.record_packs("Find 0xFF runs: 3 maps", vec![PackChange { pack_id: pack.pack_id.clone(), before, after: Some(pack.clone()) }]);
    assert_eq!(history.undo_label(), Some("Find 0xFF runs: 3 maps"));
    history.undo(&mut img).unwrap();
    assert_eq!(history.take_pack_writes(), vec![(pack.pack_id.clone(), None)], "undo removes the pack again");
    history.redo(&mut img).unwrap();
    assert_eq!(history.take_pack_writes()[0].1.as_ref().map(|p| p.maps.len()), Some(3));

    // The same plugin on a selection only looks there.
    let mut sel = input("find", &[("min", "10")], image.clone(), Vec::new(), None);
    sel.ranges = vec![0x80..0x120];
    sel.selection = true;
    let out = host.run(&loaded, &grants, sel, no_cancel()).unwrap();
    assert_eq!(out.maps.iter().map(|m| (m.address, m.columns)).collect::<Vec<_>>(), vec![(0x100, 0x20)]);
}

#[test]
fn map_percent_adds_one_percent_as_one_undo_step_and_undo_restores() {
    let root = plugins_folder("map-percent", &["map-percent"]);
    let plugin = &trust::discover(&root)[0];
    let host = Host::new(Limits::default());
    let loaded = host.load(plugin).unwrap();

    // A 4 × 2 map of 16-bit Motorola values at 0x200, factor 0.5.
    let mut bytes = vec![0u8; 0x1000];
    let raw: [u16; 8] = [1000, 2000, 3000, 4000, 100, 200, 65000, 0];
    for (i, v) in raw.iter().enumerate() {
        bytes[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    let start = bytes.clone();
    let mut def = MapDef::new("Torque limit", "el", 0x200, 4, 2, DataMode::U16HiLo);
    def.factor = 0.5;
    let maps = vec![
        MapRef { pack_id: "p".into(), pack_name: "Stock".into(), def: MapDef::new("Other", "el", 0x10, 2, 1, DataMode::U8) },
        MapRef { pack_id: "p".into(), pack_name: "Stock".into(), def },
    ];
    let mut grants = Grants::default();
    grants.grant(&loaded.manifest, &loaded.hash, &loaded.manifest.requested());

    // No map under the cursor: the plugin says so.
    let image = Arc::new(Image::new(bytes.clone()));
    let e = host.run(&loaded, &grants, input("add", &[], image.clone(), maps.clone(), None), no_cancel()).unwrap_err();
    assert_eq!(e, RunError::Failed("put the cursor in a map first".into()));

    let out = host.run(&loaded, &grants, input("add", &[("percent", "1")], image.clone(), maps.clone(), Some(1)), no_cancel()).unwrap();
    assert_eq!(out.log, vec!["Torque limit: 8 cells by 1%".to_string()]);
    let mut img = Image::new(bytes);
    let p = proposals::edit_proposal(&out, &img, &maps, "Map percentage: add").unwrap();
    // 0 stays 0; 65000 × 1.01 is past 65535 and is held there.
    assert_eq!((p.cells, p.clamped), (7, 1), "{}", p.summary());

    let mut history = History::default();
    history.apply(&mut img, p);
    assert_eq!(history.len(), 1, "one undo step");
    let read = |img: &Image, i: usize| u16::from_be_bytes([img.data()[0x200 + i * 2], img.data()[0x201 + i * 2]]);
    assert_eq!((0..8).map(|i| read(&img, i)).collect::<Vec<_>>(), vec![1010, 2020, 3030, 4040, 101, 202, 65535, 0]);
    history.undo(&mut img).unwrap();
    assert_eq!(img.data(), &start[..], "undo restores every byte");
}

#[test]
fn a_changed_plugin_asks_for_its_grant_again() {
    let root = plugins_folder("changed", &["map-percent"]);
    let grants_file = root.join("grants.json");
    let plugin = trust::discover(&root).remove(0);
    let manifest = plugin.manifest.clone().unwrap();
    assert_eq!(Grants::load(&grants_file).status(&manifest.id, &plugin.hash), Status::NotGranted);

    let mut grants = Grants::default();
    grants.grant(&manifest, &plugin.hash, &manifest.requested());
    grants.save(&grants_file).unwrap();
    let grants = Grants::load(&grants_file);
    assert_eq!(grants.status_for(&manifest, &plugin.hash), Status::Granted(manifest.requested()));

    // The .wasm is replaced by another build: the grant no longer applies.
    let wasm = root.join("map-percent/map_percent.wasm");
    let mut bytes = std::fs::read(&wasm).unwrap();
    bytes.extend_from_slice(&[0, 5, 3, b'l', b't', b'x', 0]); // a custom section "ltx"
    std::fs::write(&wasm, &bytes).unwrap();
    let changed = trust::discover(&root).remove(0);
    assert_ne!(changed.hash, plugin.hash);
    assert_eq!(grants.status(&manifest.id, &changed.hash), Status::Changed);
    let host = Host::new(Limits::default());
    let loaded = host.load(&changed).unwrap();
    let image = Arc::new(Image::new(vec![0; 16]));
    let e = host.run(&loaded, &grants, input("add", &[], image.clone(), Vec::new(), None), no_cancel()).unwrap_err();
    assert!(matches!(&e, RunError::Refused(why) if why.contains("changed or has incomplete approval")), "{e}");

    // So does a change to plugin.toml alone, such as asking for more.
    let toml = root.join("map-percent/plugin.toml");
    let text = std::fs::read_to_string(&toml).unwrap().replace("\"maps.read\"", "\"maps.read\", \"image.read\"");
    std::fs::write(&toml, text).unwrap();
    let asks_more = trust::discover(&root).remove(0);
    assert_eq!(grants.status(&manifest.id, &asks_more.hash), Status::Changed);

    // Granting again lets it run.
    let mut grants = grants;
    let m = asks_more.manifest.clone().unwrap();
    grants.grant(&m, &asks_more.hash, &m.requested());
    let loaded = host.load(&asks_more).unwrap();
    let e = host.run(&loaded, &grants, input("add", &[], image, Vec::new(), None), no_cancel()).unwrap_err();
    assert_eq!(e, RunError::Failed("put the cursor in a map first".into()), "it ran");
}

#[test]
fn the_entire_installed_plugin_needs_approval() {
    let root = plugins_folder("denied", &["map-percent"]);
    let plugin = &trust::discover(&root)[0];
    let host = Host::new(Limits::default());
    let loaded = host.load(plugin).unwrap();
    let mut grants = Grants::default();
    // maps.read and log, but not edits.propose.
    grants.grant(&loaded.manifest, &loaded.hash, &[Capability::MapsRead, Capability::Log].into());
    let mut bytes = vec![0u8; 64];
    bytes[0] = 10;
    let maps = vec![MapRef { pack_id: "p".into(), pack_name: "P".into(), def: MapDef::new("M", "el", 0, 2, 1, DataMode::U8) }];
    let e = host.run(&loaded, &grants, input("add", &[], Arc::new(Image::new(bytes)), maps, Some(0)), no_cancel()).unwrap_err();
    assert!(matches!(e, RunError::Refused(_)));
}
