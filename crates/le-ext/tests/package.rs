//! Packages use the same validation, grants and service contracts as folders.

use std::{fs, path::Path};

use le_ext::{Grants, Host, Limits, Status, compat, package, trust};

const SERVICE: &str = r#"# Keep this comment.
id = "meter"
name = "Meter"
version = "1"
interface = 1
wasm = "m.wasm"
capabilities = ["image.read"]

[[services]]
id = "identify"
kind = "identify"
title = "Identify"
"#;

// Instantiation would trap. Checking and installing must never execute it.
const MODULE: &str = r#"(module
    (func $start unreachable) (start $start)
    (memory (export "memory") 1)
    (func (export "lt_ext_version") (result i32) i32.const 1)
    (func (export "lt_alloc") (param i32) (result i32) i32.const 0)
    (func (export "lt_run") (param i32 i32) (result i32) i32.const 0))"#;

fn folder(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join("plugin.toml"), SERVICE.replace('\n', "\r\n")).unwrap();
    fs::write(path.join("m.wasm"), wat::parse_str(MODULE).unwrap()).unwrap();
    fs::write(path.join("private.txt"), "never include this").unwrap();
}

#[test]
fn deterministic_service_package_shares_raw_grant_hash_and_duplicate_rules() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    let loose = dir.path().join("dev");
    let path = dir.path().join("release.LTPLUGIN");
    folder(&loose);
    let found = trust::read_folder(&loose);
    let bytes = package::pack(&host, &loose).unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));
    assert_eq!(bytes, package::pack(&host, &loose).unwrap());
    assert!(!bytes.windows(11).any(|w| w == b"private.txt"));
    fs::write(&path, bytes).unwrap();
    let packaged = package::read(&path).unwrap();
    assert_eq!(packaged.hash, found.hash);
    assert_eq!(packaged.wasm, found.wasm);
    let loaded = host.load(&packaged).unwrap();
    assert!(loaded.manifest.commands.is_empty());
    assert_eq!(loaded.manifest.required_revision(), 3);
    assert!(compat::service(&loaded.manifest, &loaded.manifest.services[0]).is_runnable());
    let all = trust::discover(dir.path());
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|f| f.wasm.is_none()));
    assert!(all.iter().all(|f| host.load(f).unwrap_err().contains("also uses")));
    // An unsupported contract only affects that service.
    fs::write(loose.join("plugin.toml"), format!("{SERVICE}contract = 99\n")).unwrap();
    fs::write(&path, package::pack(&host, &loose).unwrap()).unwrap();
    let newer = host.load(&package::read(&path).unwrap()).unwrap().manifest;
    assert!(!compat::service(&newer, &newer.services[0]).is_runnable());
}

#[test]
fn a_packaged_ribbon_keeps_its_command_and_requires_a_new_grant_if_changed() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    let path = dir.path().join("meter.ltplugin");
    folder(dir.path());
    let text = format!(
        r#"{SERVICE}
[[commands]]
id = "find"
title = "Find runs"
[ribbon]
title = "Meter"
[[ribbon.groups]]
title = "Analysis"
commands = [{{ command = "find", icon = "find" }}]
"#
    );
    let build = |text: &str| {
        fs::write(dir.path().join("plugin.toml"), text).unwrap();
        fs::write(&path, package::pack(&host, dir.path())?).unwrap();
        host.load(&package::read(&path)?)
    };
    let loaded = build(&text).unwrap();
    let m = &loaded.manifest;
    assert_eq!(m.required_revision(), 6);
    let button = &m.ribbon.as_ref().unwrap().groups[0].commands[0];
    assert_eq!(m.command(&button.command).unwrap().title, "Find runs");
    let mut grants = Grants::default();
    grants.grant(m, &loaded.hash, &m.requested());
    let changed = build(&text.replace("Analysis", "Search")).unwrap();
    assert_eq!(grants.status(&m.id, &changed.hash), Status::Changed);
    assert!(build(&text.replace("command = \"find\"", "command = \"identify\"")).unwrap_err().contains("unknown command"));
}

#[test]
fn malformed_archives_do_not_get_a_hash_or_an_install() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    folder(dir.path());
    let path = dir.path().join("invalid.ltplugin");
    let root = dir.path().join("plugins");
    let bytes = package::pack(&host, dir.path()).unwrap();
    let second = 30 + "plugin.toml".len() + fs::read(dir.path().join("plugin.toml")).unwrap().len();
    let central = second + 30 + "m.wasm".len() + fs::read(dir.path().join("m.wasm")).unwrap().len();
    let reject = |changed: &[u8]| {
        fs::write(&path, changed).unwrap();
        let found = trust::read_source(&path);
        assert!(found.hash.is_empty() && found.manifest.is_err());
        assert!(package::review(&host, &root, &path).is_err());
        assert!(!root.exists());
    };
    for n in [0, 29, second, central, bytes.len() - 1] {
        reject(&bytes[..n]);
    }
    // Magic, encryption, compression, CRC, names, payload, central
    // attributes, offsets, counts, lengths, trailing and extra entries.
    for offset in [0, 6, 8, 14, 30, second + 30, second + 40, central + 38, central + 42, bytes.len() - 14] {
        let mut bad = bytes.clone();
        bad[offset] ^= 1;
        reject(&bad);
    }
    for offset in [18, second + 18] {
        let mut bad = bytes.clone();
        bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        reject(&bad);
    }
    let mut traversal = bytes.clone();
    traversal[second + 30..second + 36].copy_from_slice(b"../bad");
    reject(&traversal);
    reject(&[&bytes[..central], &bytes[second..]].concat());
    reject(&[&bytes[..], b"x"].concat());
    fs::File::create(&path).unwrap().set_len(33 << 20).unwrap();
    assert!(package::read(&path).is_err());
}

#[test]
fn bad_binaries_and_wrong_signatures_are_refused_before_install() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    folder(dir.path());
    for bad in [
        MODULE.as_bytes().to_vec(),
        wat::parse_str(MODULE.replace("(param i32 i32)", "(param i32 i64)")).unwrap(),
        wat::parse_str(MODULE.replace("(module", r#"(module (import "lt_ext_v1" "image_len" (func (result i32)))"#)).unwrap(),
        wat::parse_str(MODULE.replace("(module", r#"(module (import "lt_ext_v1" "log" (func (param i32 i32)))"#)).unwrap(),
    ] {
        fs::write(dir.path().join("m.wasm"), bad).unwrap();
        assert!(package::pack(&host, dir.path()).is_err());
    }
}

#[test]
fn install_uses_reviewed_bytes_rechecks_the_destination_and_never_grants() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    let root = dir.path().join("plugins");
    let path = dir.path().join("download.ltplugin");
    folder(dir.path());
    let original = package::pack(&host, dir.path()).unwrap();
    fs::write(&path, &original).unwrap();
    let first = package::review(&host, &root, &path).unwrap();
    assert!(first.previous.is_none() && !root.exists());
    fs::write(dir.path().join("plugin.toml"), SERVICE.replace("Meter", "New meter")).unwrap();
    let update = package::pack(&host, dir.path()).unwrap();
    fs::write(&path, &update).unwrap();
    let installed = first.install(false).unwrap();
    assert_eq!(fs::read(&installed).unwrap(), original);
    assert!(first.install(true).is_err());
    let mut grants = Grants::default();
    assert_eq!(grants.status("meter", &first.hash), Status::NotGranted);
    grants.grant(&first.manifest, &first.hash, &first.manifest.requested());
    let review = package::review(&host, &root, &path).unwrap();
    let previous = review.previous.as_ref().unwrap();
    assert!(previous.wasm.is_none(), "replacement keeps only the old metadata");
    assert_eq!(previous.hash, first.hash);
    assert!(review.install(false).is_err());
    fs::write(&installed, b"unrelated file").unwrap();
    assert!(review.install(true).is_err());
    assert!(package::remove(&root, previous).is_err());
    assert_eq!(fs::read(&installed).unwrap(), b"unrelated file");
    fs::write(&installed, original).unwrap();
    review.install(true).unwrap();
    let current = &trust::discover(&root)[0];
    assert_eq!(grants.status("meter", &current.hash), Status::Changed);
    assert!(package::remove(&root, previous).is_err());
    assert!(package::remove(dir.path(), current).is_err());
    assert_eq!(fs::read(&installed).unwrap(), update);
    package::remove(&root, current).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn folders_and_duplicates_block_replacement_including_after_review() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    let root = dir.path().join("plugins");
    folder(dir.path());
    let path = dir.path().join("meter.ltplugin");
    let bytes = package::pack(&host, dir.path()).unwrap();
    fs::write(&path, &bytes).unwrap();
    let proposal = package::review(&host, &root, &path).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("old.ltplugin"), &bytes).unwrap();
    assert!(proposal.install(true).is_err());
    let replace = package::review(&host, &root, &path).unwrap();
    fs::write(root.join("other.ltplugin"), &bytes).unwrap();
    assert!(package::review(&host, &root, &path).is_err());
    fs::remove_file(root.join("other.ltplugin")).unwrap();
    folder(&root.join("dev"));
    assert!(package::remove(&root, &trust::read_folder(&root.join("dev"))).is_err());
    fs::remove_file(root.join("dev/m.wasm")).unwrap();
    assert!(replace.install(true).is_err());
    assert!(package::review(&host, &root, &path).is_err());
    assert_eq!(fs::read(root.join("old.ltplugin")).unwrap(), bytes);
}

/// Time discovery separately from compilation and fixture creation. Use the
/// real ZIP, manifest, hash and duplicate checks. No module is executed.
#[test]
#[ignore = "local timing probe, run with --release --ignored --nocapture"]
fn measure_package_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::new(Limits::default());
    let loose = dir.path().join("dev");
    let root = dir.path().join("installed");
    fs::create_dir_all(&root).unwrap();
    folder(&loose);
    let module = MODULE.replacen("(module", &format!(r#"(module (data "{}")"#, "A".repeat(256 * 1024)), 1);
    fs::write(loose.join("m.wasm"), wat::parse_str(&module).unwrap()).unwrap();
    let mut installed = 0;
    for count in [0, 10, 100] {
        for i in installed..count {
            let id = format!("meter-{i:03}");
            fs::write(loose.join("plugin.toml"), SERVICE.replace("meter", &id)).unwrap();
            fs::write(root.join(format!("{id}.ltplugin")), package::pack(&host, &loose).unwrap()).unwrap();
        }
        installed = count;
        let mut samples = Vec::new();
        for _ in 0..6 {
            let start = std::time::Instant::now();
            let found = trust::discover(&root);
            samples.push(start.elapsed());
            assert_eq!(found.len(), count);
            assert!(found.iter().all(|f| f.manifest.is_ok() && f.wasm.is_some()));
        }
        let first = samples.remove(0);
        samples.sort();
        println!("{count} packages of 256 KiB, first {first:.2?}, repeat median {:.2?}", samples[2]);
    }
}

#[test]
fn cancelled_discovery_never_returns_a_partial_plugin_list() {
    let dir = tempfile::tempdir().unwrap();
    folder(&dir.path().join("one"));
    folder(&dir.path().join("two"));
    let checks = std::cell::Cell::new(0);
    let error = trust::discover_while(dir.path(), || {
        checks.set(checks.get() + 1);
        checks.get() < 4
    })
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    assert!(trust::discover(dir.path()).iter().all(|plugin| plugin.manifest.is_err()));
}
