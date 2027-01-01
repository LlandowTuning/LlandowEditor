use std::fs;

use sha2::{Digest, Sha256};

use super::*;
use crate::package::{connection_bytes, read, zip};
use crate::{Grants, Limits, Status};

fn manifest(id: &str, version: &str) -> String {
    format!(
        r#"id = "{id}"
name = "Meter"
version = "{version}"
interface = 1
wasm = "m.wasm"
capabilities = ["image.read"]
[[services]]
id = "identify"
kind = "identify"
title = "Identify"
"#
    )
}

fn package(text: &str) -> Vec<u8> {
    // The start function would trap if the updater executed this module.
    let wasm = wat::parse_str(
        r#"(module
            (func $start unreachable) (start $start)
            (memory (export "memory") 1)
            (func (export "lt_ext_version") (result i32) i32.const 1)
            (func (export "lt_alloc") (param i32) (result i32) i32.const 0)
            (func (export "lt_run") (param i32 i32) (result i32) i32.const 0))"#,
    )
    .unwrap();
    zip::encode(text.as_bytes(), "m.wasm", &wasm)
}

fn connection() -> Vec<u8> {
    connection_bytes(
        br#"id = "meter"
connection = "meter"
name = "extension Meter"
version = "1.10.0"
interface = 1
wasm = "m.wasm"
"#,
    )
    .unwrap()
}

#[test]
fn updates_only_the_matched_archive_and_keeps_grants_bound_to_the_previous_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("user-chosen.LTPLUGIN");
    let original = package(&manifest("meter", "1.9.0"));
    fs::write(&path, &original).unwrap();
    let mut grants = Grants::default();
    let old = read(&path).unwrap();
    let m = old.manifest.unwrap();
    grants.grant(&m, &old.hash, &m.requested());

    let pkg = updates(dir.path()).unwrap().remove("meter").unwrap();
    assert_eq!(pkg.sha256(), le_core::project::fsio::hex(&Sha256::digest(&original)));
    for bad in ["1.8.0", "1.9.0", "1.9.0+2", "2.0.0-beta.1", "later"] {
        assert!(!pkg.is_older_than(bad));
    }
    assert!(pkg.is_older_than("1.10.0"));
    let host = Host::new(Limits::default());
    let new = package(&manifest("meter", "1.10.0"));
    assert_eq!(pkg.update(&host, "1.10.0", new.clone(), "1.0.0").unwrap(), path);
    assert_eq!(fs::read(&path).unwrap(), new);
    assert_eq!(grants.status("meter", &read(&path).unwrap().hash), Status::Changed);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn ignores_unknown_versions_connections_duplicates_and_development_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("a.ltplugin");
    fs::write(&path, connection()).unwrap();
    fs::write(root.join("legacy.ltplugin"), package(&manifest("legacy", "nightly"))).unwrap();
    assert!(updates(root).unwrap().is_empty());

    let text = manifest("meter", "1.0.0");
    let second = root.join("b.ltplugin");
    fs::write(&second, package(&text)).unwrap();
    assert!(updates(root).unwrap().is_empty());
    fs::write(&path, package(&text)).unwrap();
    assert!(updates(root).unwrap().is_empty());
    fs::remove_file(&path).unwrap();
    let dev = root.join("dev");
    fs::create_dir(&dev).unwrap();
    fs::write(dev.join("plugin.toml"), text).unwrap();
    assert!(updates(root).unwrap().is_empty());
}

#[test]
fn rejects_incompatible_mismatched_or_stale_updates_without_installing_new_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meter.ltplugin");
    let original = package(&manifest("meter", "1.9.0"));
    fs::write(&path, &original).unwrap();
    let pkg = updates(dir.path()).unwrap().remove("meter").unwrap();
    let host = Host::new(Limits::default());
    let text = manifest("meter", "1.10.0");
    let install = |bytes| pkg.update(&host, "1.10.0", bytes, "1.0.0");
    for bad in [
        original.clone(),
        package(&manifest("wrong", "1.10.0")),
        package(&text.replace("interface = 1", "interface = 2")),
        package(&format!("min_editor = \"1.1.0\"\n{text}")),
        package(&format!("{text}contract = 99\n")),
        connection(),
        vec![1, 2, 3],
    ] {
        assert!(install(bad).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    let changed = package(&manifest("meter", "1.9.1"));
    fs::write(&path, &changed).unwrap();
    assert!(install(package(&text)).is_err());
    assert_eq!(fs::read(&path).unwrap(), changed);
    fs::remove_file(&path).unwrap();
    assert!(install(package(&text)).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
