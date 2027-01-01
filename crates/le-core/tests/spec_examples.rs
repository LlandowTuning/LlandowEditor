//! The examples under `spec/` against the real readers: every valid example is
//! read, every invalid one is refused or left out exactly as its manifest says,
//! and the two files made by the stand-alone scripts of `spec/tools/` (which
//! follow the specifications and nothing else) are read as well.

use std::fs;
use std::path::PathBuf;

use le_core::ltdef::{self, ElementInfo, Fit};
use le_core::project::Project;
use serde_json::Value;

fn spec() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec")
}

fn flash_1024() -> Vec<ElementInfo> {
    vec![ElementInfo { element_id: "main".into(), name: "Flash".into(), length: 1024, sha256: "00".repeat(32) }]
}

#[test]
fn every_valid_definition_example_is_read() {
    let dir = spec().join("ltdef/examples");
    let mut seen = 0;
    for entry in fs::read_dir(&dir).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "ltdef") {
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let parsed = ltdef::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let t = &parsed.file.target;
        let here = vec![ElementInfo { element_id: "main".into(), name: "File".into(), length: t.length, sha256: t.sha256.clone() }];
        let read = ltdef::read(&bytes, &here, None).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(read.imported.skipped.is_empty(), "{}: {:?}", path.display(), read.imported.skipped);
        assert!(read.notes.is_empty(), "{}: {:?}", path.display(), read.notes);
        seen += 1;
    }
    assert!(seen >= 3, "the examples folder should hold at least three valid files, found {seen}");
}

#[test]
fn every_invalid_definition_example_is_refused_or_left_out_as_its_manifest_says() {
    let dir = spec().join("ltdef/examples/invalid");
    let manifest: Vec<Value> = serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest.len() >= 20);
    let on_disk = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "ltdef")).count();
    assert_eq!(on_disk, manifest.len(), "every invalid file is in the manifest and the other way round");
    let readme = fs::read_to_string(dir.join("README.md")).unwrap();
    for m in &manifest {
        let file = m["file"].as_str().unwrap();
        assert!(readme.contains(file), "{file} is not in README.md");
        let fragment = m["message"].as_str().unwrap_or("");
        let bytes = fs::read(dir.join(file)).unwrap();
        let result = ltdef::read(&bytes, &flash_1024(), None);
        let text = match (m["outcome"].as_str().unwrap(), result) {
            ("refused", Err(e)) => e,
            ("refused", Ok(r)) => panic!("{file}: read, but the manifest says refused ({:?})", r.imported.skipped),
            ("left-out", Ok(r)) => {
                assert!(!r.imported.skipped.is_empty(), "{file}: nothing was left out");
                assert!(r.imported.pack.maps.is_empty() && r.imported.pack.patches.is_empty(), "{file}: the item was kept");
                r.imported.skipped.iter().map(|(n, why)| format!("{n}: {why}")).collect::<Vec<_>>().join("; ")
            }
            ("left-out", Err(e)) => panic!("{file}: refused ({e}), but the manifest says left-out"),
            (other, _) => panic!("{file}: unknown outcome {other}"),
        };
        assert!(text.contains(fragment), "{file}: {text:?} does not contain {fragment:?}");
    }
}

#[test]
fn the_minimal_definition_has_no_maps_and_matches_any_file_of_its_length() {
    let bytes = fs::read(spec().join("ltdef/examples/minimal.ltdef")).unwrap();
    let read = ltdef::read(&bytes, &flash_1024(), None).unwrap();
    assert!(read.imported.pack.maps.is_empty());
    assert_eq!(read.imported.pack.name, "Minimal");
    assert!(matches!(read.placement.fit, Fit::Fits | Fit::Different(_)));
}

#[test]
fn the_definition_made_by_the_script_reads_and_matches_its_binary() {
    let image = fs::read(spec().join("tools/sample.bin")).unwrap();
    let bytes = fs::read(spec().join("ltdef/examples/minimal-by-script.ltdef")).unwrap();
    let here = vec![ElementInfo {
        element_id: "main".into(),
        name: "sample.bin".into(),
        length: image.len() as u64,
        sha256: le_core::project::fsio::sha256_hex(&image),
    }];
    let read = ltdef::read(&bytes, &here, Some(&image)).unwrap();
    assert_eq!(read.placement.fit, Fit::Same, "the hash is the binary's");
    assert!(read.imported.skipped.is_empty());
    let maps = &read.imported.pack.maps;
    assert_eq!(maps.len(), 2);
    assert_eq!((maps[0].columns, maps[0].rows, maps[0].address, maps[0].factor), (4, 2, 0x20, 0.5));
    assert_eq!(maps[0].unit, "rpm");
    // A different file of the same length fits, and one of another length does not.
    let other = vec![ElementInfo { sha256: "11".repeat(32), ..here[0].clone() }];
    let r = ltdef::read(&bytes, &other, Some(&image)).unwrap();
    assert_eq!(r.placement.fit, Fit::Fits);
}

#[test]
fn the_project_made_by_the_script_opens_with_the_binary_a_version_and_an_unsaved_edit() {
    let root = spec().join("ltproj/examples/minimal-by-script.ltproj");
    let image = fs::read(spec().join("tools/sample.bin")).unwrap();
    let before: Vec<_> = walk(&root);
    let p = Project::open_read_only(&root).unwrap();
    assert_eq!(p.manifest().project_id, "minimal-by-script");
    assert_eq!(p.manifest().elements[0].length, image.len() as u64);
    assert_eq!(p.original(0).unwrap(), &image[..], "the first import is the binary, byte for byte");
    assert_eq!(p.verify_versions().unwrap(), 2);

    let mut edited = image.clone();
    edited[0x10..0x12].copy_from_slice(&[0xCA, 0xFE]);
    assert_eq!(&p.rebuild_version("edited", 0).unwrap()[..], &edited[..], "the delta version rebuilds");
    assert_eq!(p.report().recovered_edits, 1, "the journal holds one unsaved edit");
    let mut working = edited.clone();
    working[0x40..0x42].copy_from_slice(&[1, 2]);
    assert_eq!(p.working(0).unwrap(), &working[..]);
    drop(p);
    assert_eq!(walk(&root), before, "opening read-only changed nothing");
}

fn walk(root: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    fn go(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                go(root, &e.path(), out);
            } else {
                out.push((e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), fs::read(e.path()).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    go(root, root, &mut out);
    out.sort();
    out
}
