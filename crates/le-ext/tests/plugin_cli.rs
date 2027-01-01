//! Exercise the public CLI from outside the editor's workspace.
use std::{fs, path::Path, process::Command};

fn cli(root: &Path, args: &[&str], success: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_le-plugin"))
        .args(args)
        .current_dir(root)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TARGET_DIR", root.join("cargo output"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{args:?}\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn scaffold_build_package_and_run_an_external_plugin() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../le-ext-sdk");
    let sdk = root.join("standalone SDK");
    fs::create_dir_all(sdk.join("src")).unwrap();
    for path in ["Cargo.toml", "LICENSE", "src/lib.rs"] {
        fs::copy(source.join(path), sdk.join(path)).unwrap();
    }
    let new = ["new", "example plugin", "--id", "my.example", "--sdk-path", sdk.to_str().unwrap()];
    cli(root, &new, true);
    cli(root, &new, false);
    cli(root, &["check", "example plugin"], false);
    let module = root.join("example plugin/plugin.wasm");
    fs::write(&module, "(module)").unwrap();
    cli(root, &["build", "example plugin"], false);
    assert_eq!(fs::read_to_string(&module).unwrap(), "(module)");
    fs::remove_file(module).unwrap();
    cli(root, &["build", "example plugin"], true);
    cli(root, &["build", "example plugin"], true);
    let checked = cli(root, &["check", "example plugin"], true);
    let pack = ["pack", "example plugin", "--out", "demo.ltplugin"];
    cli(root, &pack, true);
    cli(root, &pack, false);
    cli(root, &["pack", "example plugin", "--out", "example plugin/plugin.toml"], false);
    cli(root, &["pack", "example plugin", "--out", "example plugin/plugin.wasm"], false);
    assert_eq!(checked, cli(root, &["check", "example plugin"], true));
    assert_eq!(checked, cli(root, &["validate", "demo.ltplugin"], true));
    assert!(cli(root, &["inspect", "demo.ltplugin"], true).contains("hello"));
    fs::write(root.join("fixture.bin"), [42; 7]).unwrap();
    let output = cli(root, &["test", "demo.ltplugin", "hello", "fixture.bin"], true);
    assert!(output.contains("7 bytes"), "{output}");
    assert_eq!(fs::read(root.join("fixture.bin")).unwrap(), [42; 7]);
    cli(root, &["test", "demo.ltplugin", "missing", "fixture.bin"], false);
    fs::write(root.join("demo.ltplugin"), b"broken").unwrap();
    cli(root, &["check", "demo.ltplugin"], false);
}

#[test]
fn service_only_packages_use_real_adapters_and_need_no_editor_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    le_ext::examples::install(root, &["hexdump-import"]).unwrap();
    cli(root, &["pack", "hexdump-import", "read.ltplugin"], true);
    fs::write(root.join("dump.hexdump"), b"DE AD BE EF").unwrap();
    let test = ["test", "read.ltplugin", "hexdump", "dump.hexdump"];
    assert!(cli(root, &test, true).contains("4 bytes"));
    fs::write(root.join("dump.hexdump"), b"ZZ").unwrap();
    cli(root, &test, false);
}

#[test]
fn offline_fixtures_refuse_restricted_capabilities_even_if_the_plugin_never_uses_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let wasm = wat::parse_str(
        r#"(module
        (memory (export "memory") 1)
        (func (export "lt_ext_version") (result i32) i32.const 1)
        (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
        (func (export "lt_run") (param i32 i32) (result i32) i32.const 0))"#,
    )
    .unwrap();
    fs::write(root.join("offline.wasm"), wasm).unwrap();
    for cap in ["net", "install.serial", "machine.id"] {
        let hosts = if cap == "net" { "hosts = [\"api.example.com\"]" } else { "" };
        fs::write(
            root.join("plugin.toml"),
            format!(
                r#"id = "offline"
name = "Offline"
version = "1"
interface = 1
wasm = "offline.wasm"
capabilities = ["log", "{cap}"]
{hosts}
[[commands]]
id = "run"
title = "Run"
"#
            ),
        )
        .unwrap();
        cli(root, &["check", "."], true);
        cli(root, &["test", ".", "run", "plugin.toml"], false);
    }
}

#[test]
fn a_fixture_never_grants_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("plugin.toml"),
        r#"id = "offline"
name = "Offline"
version = "1"
interface = 1
wasm = "offline.wasm"
capabilities = ["net"]
hosts = ["api.example.com"]
[[commands]]
id = "run"
title = "Run"
"#,
    )
    .unwrap();
    // A zero-length request would return a parse error if net were granted.
    // The guest ignores that return value and succeeds unless denied outright.
    let wasm = wat::parse_str(
        r#"(module
        (import "lt_ext_v1" "http_request" (func $request (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (func (export "lt_ext_version") (result i32) i32.const 1)
        (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
        (func (export "lt_run") (param i32 i32) (result i32)
            i32.const 0 i32.const 0 call $request drop i32.const 0))"#,
    )
    .unwrap();
    fs::write(root.join("offline.wasm"), wasm).unwrap();
    cli(root, &["check", "."], true);
    cli(root, &["test", ".", "run", "plugin.toml"], false);
}
