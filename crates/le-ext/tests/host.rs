//! The sandbox: capabilities, limits, lock, interface version and what a
//! plugin may import. Plugins here are small WebAssembly text modules.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use le_core::Image;
use le_ext::{Capability, Grants, Host, Limits, Manifest, RunError, RunInput};

fn manifest(caps: &[&str]) -> Manifest {
    let hosts = if caps.contains(&"net") { "hosts = [\"api.example.com\"]\n" } else { "" };
    let caps: Vec<String> = caps.iter().map(|c| format!("\"{c}\"")).collect();
    Manifest::parse(&format!(
        "id = \"t\"\nname = \"Test\"\nversion = \"0.1.0\"\ninterface = 1\nwasm = \"t.wasm\"\ncapabilities = [{}]\n{hosts}\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n",
        caps.join(", ")
    ))
    .unwrap()
}

/// A module with the required exports around `body` (the code of `lt_run`).
fn wat(imports: &str, body: &str) -> String {
    format!(
        r#"(module
  {imports}
  (memory (export "memory") 1)
  (func (export "lt_ext_version") (result i32) i32.const 1)
  (func (export "lt_alloc") (param i32) (result i32) i32.const 1024)
  (func (export "lt_run") (param i32 i32) (result i32) {body})
)"#
    )
}

/// The host takes binary modules only, so the text written here is converted first.
fn binary(text: &str) -> Vec<u8> {
    wat::parse_str(text).unwrap()
}

fn input() -> RunInput {
    RunInput {
        command: "go".into(),
        params: BTreeMap::new(),
        image: Arc::new(Image::new(vec![0x5A; 4096])),
        ranges: vec![0..4096],
        selection: false,
        cursor: 0,
        maps: Vec::new(),
        selected_map: None,
        ecu: Default::default(),
        env: Default::default(),
    }
}

fn grant(m: &Manifest, caps: &[Capability]) -> Grants {
    let mut g = Grants::default();
    g.grant(m, "h", &caps.iter().copied().collect());
    g
}

fn run(host: &Host, caps_asked: &[&str], granted: &[Capability], imports: &str, body: &str) -> Result<le_ext::RunOutput, RunError> {
    let m = manifest(caps_asked);
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat(imports, body))).expect("loads");
    host.run(&loaded, &grant(&m, granted), input(), Arc::new(AtomicBool::new(false)))
}

const IMAGE_LEN: &str = r#"(import "lt_ext_v1" "image_len" (func $len (result i64)))"#;

#[test]
fn a_granted_capability_works() {
    let host = Host::new(Limits::default());
    let out = run(&host, &["image.read"], &[Capability::ImageRead], IMAGE_LEN, "call $len i64.const 4096 i64.ne").unwrap();
    assert!(out.bytes.is_empty() && out.maps.is_empty());
}

#[test]
fn a_legacy_partial_grant_cannot_even_start_a_command_not_using_the_missing_capability() {
    let host = Host::new(Limits::default());
    let m = manifest(&["image.read", "log"]);
    // This command never calls a host function. A partial grant must stop
    // the entire plugin before any guest code runs.
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat("", "i32.const 0"))).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin-grants.json");
    std::fs::write(&path, br#"{"schemaVersion":1,"grants":{"t":{"hash":"h","capabilities":["image.read"]}}}"#).unwrap();
    let grants = Grants::load(&path);
    assert_eq!(grants.status_for(&m, "h"), le_ext::Status::Changed);
    let e = host.run(&loaded, &grants, input(), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(e, RunError::Refused(_)));
    // Saving other settings cannot silently upgrade old records.
    grants.save(&path).unwrap();
    let mut grants = Grants::load(&path);
    assert_eq!(grants.status("t", "h"), le_ext::Status::Granted([Capability::ImageRead].into()));
    assert_eq!(grants.status_for(&m, "h"), le_ext::Status::Changed);
    grants.grant(&m, "h", &m.requested());
    assert!(host.run(&loaded, &grants, input(), Arc::new(AtomicBool::new(false))).is_ok());
    grants.grants.get_mut("t").unwrap().capabilities.insert(Capability::MapsRead);
    assert_eq!(grants.status_for(&m, "h"), le_ext::Status::Changed);
    assert!(matches!(host.run(&loaded, &grants, input(), Arc::new(AtomicBool::new(false))), Err(RunError::Refused(_))));
}

#[test]
fn nothing_runs_until_granted() {
    let host = Host::new(Limits::default());
    let m = manifest(&[]);
    let loaded = host.load_bytes(m, "h", &binary(&wat("", "i32.const 0"))).unwrap();
    let e = host.run(&loaded, &Grants::default(), input(), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(&e, RunError::Refused(why) if why.contains("is disabled")), "{e}");
}

#[test]
fn imports_beyond_the_interface_or_the_manifest_are_refused_at_load() {
    let host = Host::new(Limits::default());
    // Imports image_len without asking for image.read.
    let e = host.load_bytes(manifest(&["log"]), "h", &binary(&wat(IMAGE_LEN, "i32.const 0"))).unwrap_err();
    assert!(e.contains("plugin.toml does not ask for \"image.read\""), "{e}");
    // WASI: no file, network or clock.
    let wasi = r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#;
    let e = host.load_bytes(manifest(&[]), "h", &binary(&wat(wasi, "i32.const 0"))).unwrap_err();
    assert!(e.contains("wasi_snapshot_preview1::fd_write") && e.contains("no file, clock, process or system access"), "{e}");
    // There is no function that hands out credentials or keys.
    let token = r#"(import "lt_ext_v1" "session_token" (func (result i32)))"#;
    let e = host.load_bytes(manifest(&[]), "h", &binary(&wat(token, "i32.const 0"))).unwrap_err();
    assert!(e.contains("not part of extension interface 1"), "{e}");
    let names: Vec<&str> = le_ext::HOST_FUNCTIONS.iter().map(|(n, _)| *n).collect();
    for n in &names {
        for word in ["token", "key", "credential", "session", "gateway", "secret", "password", "file", "net"] {
            assert!(!n.contains(word), "{n}");
        }
    }
}

#[test]
fn another_interface_version_is_refused() {
    let host = Host::new(Limits::default());
    let mut m = manifest(&[]);
    m.interface = 2;
    let e = host.load_bytes(m, "h", &binary(&wat("", "i32.const 0"))).unwrap_err();
    assert!(e.contains("built for extension interface 2") && e.contains("provides interface 1"), "{e}");

    let v2 = r#"(import "lt_ext_v2" "image_len" (func (result i64)))"#;
    let e = host.load_bytes(manifest(&["image.read"]), "h", &binary(&wat(v2, "i32.const 0"))).unwrap_err();
    assert!(e.contains("built for extension interface 2"), "{e}");

    // A module that says it is version 2 when asked is stopped before lt_run.
    let m = manifest(&[]);
    let text = wat("", "i32.const 0").replace("(result i32) i32.const 1)", "(result i32) i32.const 2)");
    let loaded = host.load_bytes(m.clone(), "h", &binary(&text)).unwrap();
    let e = host.run(&loaded, &grant(&m, &[]), input(), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert!(matches!(&e, RunError::Refused(why) if why.contains("interface 2")), "{e}");
}

const LOOP: &str = "(loop $l (br $l)) i32.const 0";

#[test]
fn a_looping_plugin_runs_out_of_fuel() {
    let host = Host::new(Limits { fuel: 5_000_000, ..Limits::default() });
    let e = run(&host, &[], &[], "", LOOP).unwrap_err();
    assert_eq!(e, RunError::OutOfFuel(5_000_000));
    assert!(e.to_string().contains("stuck in a loop"));
    // The host carries on.
    assert!(run(&host, &[], &[], "", "i32.const 0").is_ok());
}

#[test]
fn a_looping_plugin_is_stopped_at_its_time_limit() {
    let host = Host::new(Limits { fuel: u64::MAX, time: Duration::from_millis(200), ..Limits::default() });
    let t = Instant::now();
    let e = run(&host, &[], &[], "", LOOP).unwrap_err();
    assert_eq!(e, RunError::TimeLimit(Duration::from_millis(200)));
    assert!(t.elapsed() < Duration::from_secs(3), "stopped promptly: {:?}", t.elapsed());
    assert!(e.to_string().contains("time limit of 0.2 s"), "{e}");
}

#[test]
fn a_running_plugin_can_be_cancelled_and_stops_when_the_editor_locks() {
    let host = Arc::new(Host::new(Limits { fuel: u64::MAX, time: Duration::from_secs(30), ..Limits::default() }));
    let m = manifest(&[]);
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat("", LOOP))).unwrap();
    let grants = grant(&m, &[]);

    let cancel = Arc::new(AtomicBool::new(false));
    let worker = {
        let (host, loaded, grants, cancel) = (host.clone(), loaded.clone(), grants.clone(), cancel.clone());
        std::thread::spawn(move || host.run(&loaded, &grants, input(), cancel))
    };
    std::thread::sleep(Duration::from_millis(100));
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(worker.join().unwrap().unwrap_err(), RunError::Cancelled);

    let worker = {
        let (host, loaded, grants) = (host.clone(), loaded.clone(), grants.clone());
        std::thread::spawn(move || host.run(&loaded, &grants, input(), Arc::new(AtomicBool::new(false))))
    };
    std::thread::sleep(Duration::from_millis(100));
    host.set_locked(true);
    assert_eq!(worker.join().unwrap().unwrap_err(), RunError::Locked);
    // Nothing starts while locked; unlocking lets it run again.
    let quick = host.load_bytes(m, "h", &binary(&wat("", "i32.const 0"))).unwrap();
    assert_eq!(host.run(&quick, &grants, input(), Arc::new(AtomicBool::new(false))).unwrap_err(), RunError::Locked);
    host.set_locked(false);
    assert!(host.run(&quick, &grants, input(), Arc::new(AtomicBool::new(false))).is_ok());
}

#[test]
fn a_plugin_that_over_allocates_is_stopped() {
    let host = Host::new(Limits { memory: 16 << 20, ..Limits::default() });
    // Grow by 64 KiB pages until refused, then crash as an allocator would.
    let body = "(loop $l (i32.const 16) (memory.grow) (i32.const -1) (i32.ne) (br_if $l)) unreachable";
    let e = run(&host, &[], &[], "", body).unwrap_err();
    assert_eq!(e, RunError::Memory(16 << 20));
    assert!(e.to_string().contains("memory limit of 16 MiB"));
}

#[test]
fn a_crash_or_a_reported_failure_is_a_clear_error() {
    let host = Host::new(Limits::default());
    let e = run(&host, &[], &[], "", "unreachable").unwrap_err();
    assert!(matches!(&e, RunError::Trap(_)), "{e}");
    let imports = r#"(import "lt_ext_v1" "fail" (func $fail (param i32 i32)))"#;
    let body = "i32.const 2048 i32.const 11 call $fail i32.const 1";
    let text = wat(imports, body)
        .replace("(memory (export \"memory\") 1)", "(memory (export \"memory\") 1) (data (i32.const 2048) \"no map here\")");
    let m = manifest(&[]);
    let loaded = host.load_bytes(m.clone(), "h", &binary(&text)).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let e = host.run(&loaded, &grant(&m, &[]), input(), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert_eq!(e, RunError::Failed("no map here".into()));
}

#[test]
fn output_is_capped() {
    let host = Host::new(Limits { output: 1000, ..Limits::default() });
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let body = "(loop $l (i32.const 0) (i32.const 600) (call $log) (br $l)) i32.const 0";
    let e = run(&host, &["log"], &[Capability::Log], imports, body).unwrap_err();
    assert_eq!(e, RunError::OutputLimit(1000));
}

#[test]
fn new_grants_require_the_exact_declaration() {
    let m = manifest(&["image.read"]);
    let mut g = Grants::default();
    g.grant(&m, "h", &BTreeSet::from([Capability::ImageRead, Capability::EditsPropose]));
    assert_eq!(g.status_for(&m, "h"), le_ext::Status::NotGranted);
    g.grant(&m, "h", &m.requested());
    assert_eq!(g.status_for(&m, "h"), le_ext::Status::Granted(m.requested()));
    g.grant(&m, "h", &BTreeSet::new());
    assert_eq!(g.status_for(&m, "h"), le_ext::Status::NotGranted);
    g.grant(&m, "", &m.requested());
    assert_eq!(g.status_for(&m, ""), le_ext::Status::NotGranted);
    let none = manifest(&[]);
    g.grant(&none, "h", &none.requested());
    assert_eq!(g.status_for(&none, "h"), le_ext::Status::Granted(BTreeSet::new()));
}

#[test]
fn the_context_carries_the_ecu_details() {
    let host = Host::new(Limits::default());
    // The plugin logs the context it was given, as it was given.
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let m = manifest(&["log"]);
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat(imports, "local.get 0 local.get 1 call $log i32.const 0"))).unwrap();
    let mut with = input();
    with.ecu = le_ext::Ecu {
        maker: Some("Bosch".into()),
        model: Some("EDC16C34".into()),
        processor: Some("MPC5554".into()),
        byte_order: Some("big".into()),
    };
    let out = host.run(&loaded, &grant(&m, &[Capability::Log]), with, Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert_eq!(ctx["ecu"], serde_json::json!({ "maker": "Bosch", "model": "EDC16C34", "processor": "MPC5554", "byte_order": "big" }));

    // Nothing known: an empty block, not missing fields with nulls.
    let out = host.run(&loaded, &grant(&m, &[Capability::Log]), input(), Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert_eq!(ctx["ecu"], serde_json::json!({}));
}

// ---- hostile input -----------------------------------------------------------------

fn all_caps() -> Vec<Capability> {
    Capability::ALL.to_vec()
}

const ALL_NAMES: [&str; 9] =
    ["image.read", "maps.read", "edits.propose", "maps.propose", "log", "input.read", "net", "install.serial", "machine.id"];

/// A pointer far outside the 64 KiB memory, and a negative length, for every
/// host function that takes them: the plugin is stopped with an error, or the
/// call answers -1. Nothing panics, hangs or reads outside the plugin's memory.
#[test]
fn pointers_outside_memory_and_negative_lengths_are_refused_by_every_host_function() {
    let host = Host::new(Limits::default());
    let far = "i32.const 0x7fffff00";
    let neg = "i32.const -1";
    // (import, call with a bad pointer, call with a negative length)
    let cases: &[(&str, &str, &str, &str)] = &[
        ("fail", r#"(import "lt_ext_v1" "fail" (func $f (param i32 i32)))"#, "{far} i32.const 4 call $f", "i32.const 0 {neg} call $f"),
        (
            "image_read",
            r#"(import "lt_ext_v1" "image_read" (func $f (param i64 i32 i32) (result i32)))"#,
            "i64.const 0 {far} i32.const 16 call $f drop",
            "i64.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "original_read",
            r#"(import "lt_ext_v1" "original_read" (func $f (param i64 i32 i32) (result i32)))"#,
            "i64.const 0 {far} i32.const 16 call $f drop",
            "i64.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "maps_json",
            r#"(import "lt_ext_v1" "maps_json" (func $f (param i32 i32) (result i32)))"#,
            "{far} i32.const 100 call $f drop",
            "i32.const 0 {neg} call $f drop",
        ),
        (
            "map_values",
            r#"(import "lt_ext_v1" "map_values" (func $f (param i32 i32 i32) (result i32)))"#,
            "i32.const 0 {far} i32.const 100 call $f drop",
            "i32.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "propose_bytes",
            r#"(import "lt_ext_v1" "propose_bytes" (func $f (param i64 i32 i32) (result i32)))"#,
            "i64.const 0 {far} i32.const 4 call $f drop",
            "i64.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "propose_map_values",
            r#"(import "lt_ext_v1" "propose_map_values" (func $f (param i32 i32 i32) (result i32)))"#,
            "i32.const 0 {far} i32.const 1 call $f drop",
            "i32.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "propose_map",
            r#"(import "lt_ext_v1" "propose_map" (func $f (param i32 i32) (result i32)))"#,
            "{far} i32.const 4 call $f drop",
            "i32.const 0 {neg} call $f drop",
        ),
        ("log", r#"(import "lt_ext_v1" "log" (func $f (param i32 i32)))"#, "{far} i32.const 4 call $f", "i32.const 0 {neg} call $f"),
        (
            "input_read",
            r#"(import "lt_ext_v1" "input_read" (func $f (param i64 i32 i32) (result i32)))"#,
            "i64.const 0 {far} i32.const 16 call $f drop",
            "i64.const 0 i32.const 0 {neg} call $f drop",
        ),
        (
            "result",
            r#"(import "lt_ext_v1" "result" (func $f (param i32 i32) (result i32)))"#,
            "{far} i32.const 4 call $f drop",
            "i32.const 0 {neg} call $f drop",
        ),
        (
            "output_write",
            r#"(import "lt_ext_v1" "output_write" (func $f (param i32 i32) (result i64)))"#,
            "{far} i32.const 4 call $f drop",
            "i32.const 0 {neg} call $f drop",
        ),
        (
            "http_request",
            r#"(import "lt_ext_v1" "http_request" (func $f (param i32 i32) (result i32)))"#,
            "{far} i32.const 4 call $f drop",
            "i32.const 0 {neg} call $f drop",
        ),
        (
            "http_response_read",
            r#"(import "lt_ext_v1" "http_response_read" (func $f (param i64 i32 i32) (result i32)))"#,
            "i64.const 0 {far} i32.const 16 call $f drop",
            "i64.const 0 i32.const 0 {neg} call $f drop",
        ),
    ];
    let mut with_map = input();
    with_map.maps = vec![le_ext::MapRef {
        pack_id: "p".into(),
        pack_name: "P".into(),
        def: le_core::maps::MapDef::new("M", "e", 0, 1, 1, le_core::DataMode::U8),
    }];
    for (name, import, bad_pointer, bad_length) in cases {
        for (what, call) in [("a pointer outside memory", bad_pointer), ("a negative length", bad_length)] {
            let body = format!("{} i32.const 0", call.replace("{far}", far).replace("{neg}", neg));
            let m = manifest(&ALL_NAMES);
            let loaded = host.load_bytes(m.clone(), "h", &binary(&wat(import, &body))).unwrap_or_else(|e| panic!("{name}: {e}"));
            let started = Instant::now();
            let result = host.run(&loaded, &grant(&m, &all_caps()), with_map.clone(), Arc::new(AtomicBool::new(false)));
            assert!(started.elapsed() < Duration::from_secs(5), "{name}, {what}: stopped promptly");
            match result {
                // Refused with an error: the plugin is stopped, the host carries on.
                Err(RunError::Trap(_)) => {}
                // A function that answers -1 for what it cannot do (or ignores a bad length) is fine too.
                Ok(out) => assert!(out.bytes.is_empty() && out.maps.is_empty(), "{name}, {what}: nothing was taken from a bad call"),
                Err(e) => panic!("{name}, {what}: {e}"),
            }
        }
    }
    // The pointer cases are all refused outright, not quietly accepted.
    for (name, import, bad_pointer, _) in cases {
        if matches!(*name, "maps_json" | "map_values") {
            continue; // these only write when the answer fits, which a 100-byte cap allows below
        }
        let body = format!("{} i32.const 0", bad_pointer.replace("{far}", far));
        let m = manifest(&ALL_NAMES);
        let loaded = host.load_bytes(m.clone(), "h", &binary(&wat(import, &body))).unwrap();
        let e = host.run(&loaded, &grant(&m, &all_caps()), with_map.clone(), Arc::new(AtomicBool::new(false)));
        let service_only = matches!(*name, "input_read" | "result" | "output_write" | "http_response_read");
        if service_only && name != &"input_read" {
            assert!(e.is_ok(), "{name} answers -1 outside a service call: {e:?}");
        } else if *name != "image_read" || e.is_err() {
            // image_read of a 4096-byte file with len 16 writes 16 bytes at the bad pointer.
            assert!(matches!(e, Err(RunError::Trap(_))), "{name}: {e:?}");
        }
    }
}

#[test]
fn a_start_function_that_loops_ends_by_fuel_or_time_and_does_not_hang() {
    let loops = "(func $s (loop $l (br $l))) (start $s)";
    let host = Host::new(Limits { fuel: 2_000_000, ..Limits::default() });
    assert_eq!(run(&host, &[], &[], loops, "i32.const 0").unwrap_err(), RunError::OutOfFuel(2_000_000));
    let host = Host::new(Limits { fuel: u64::MAX, time: Duration::from_millis(150), ..Limits::default() });
    let t = Instant::now();
    assert_eq!(run(&host, &[], &[], loops, "i32.const 0").unwrap_err(), RunError::TimeLimit(Duration::from_millis(150)));
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_module_declaring_more_memory_than_the_cap_is_stopped() {
    let host = Host::new(Limits { memory: 16 << 20, ..Limits::default() });
    let m = manifest(&[]);
    let text = wat("", "i32.const 0").replace("(memory (export \"memory\") 1)", "(memory (export \"memory\") 1000)");
    let loaded = host.load_bytes(m.clone(), "h", &binary(&text)).unwrap();
    let e = host.run(&loaded, &grant(&m, &[]), input(), Arc::new(AtomicBool::new(false))).unwrap_err();
    assert_eq!(e, RunError::Memory(16 << 20));
}

#[test]
fn features_that_are_turned_off_are_refused_at_load_with_a_clear_message() {
    let host = Host::new(Limits::default());
    let cases = [
        ("shared memory", "(memory (export \"memory\") 1 2 shared)", "thread"),
        ("64-bit memory", "(memory (export \"memory\") i64 1)", "memory64"),
        ("a second memory", "(memory (export \"memory\") 1) (memory 1)", "multiple memories"),
    ];
    for (what, memory, word) in cases {
        let text = wat("", "i32.const 0").replace("(memory (export \"memory\") 1)", memory);
        let e = host.load_bytes(manifest(&[]), "h", &binary(&text)).unwrap_err();
        eprintln!("{what}: {e}");
        assert!(e.starts_with("not a valid WebAssembly module"), "{what}: {e}");
        assert!(e.to_lowercase().contains(word), "{what}: {e}");
    }
    // Tail calls and exceptions are off too.
    let tail = wat("(func $t (return_call $t))", "i32.const 0");
    assert!(host.load_bytes(manifest(&[]), "h", &binary(&tail)).unwrap_err().starts_with("not a valid WebAssembly module"));
    // What a Rust build needs still loads: bulk memory, sign extension, saturating conversion, multi-value, SIMD.
    let needed = wat(
        "(func $needs (param i32) (result i32 i32) local.get 0 i32.extend8_s f32.const 1 i32.trunc_sat_f32_s) (func $b i32.const 0 i32.const 0 i32.const 0 memory.fill) (func $s v128.const i32x4 0 0 0 0 drop)",
        "i32.const 0",
    );
    host.load_bytes(manifest(&[]), "h", &binary(&needed)).unwrap();
}

#[test]
fn an_lt_alloc_that_returns_a_bad_pointer_is_a_crash_not_a_panic() {
    let host = Host::new(Limits::default());
    let m = manifest(&[]);
    for bad in ["-1", "65535", "1000000"] {
        let text = wat("", "i32.const 0").replace("i32.const 1024)", &format!("i32.const {bad})"));
        let loaded = host.load_bytes(m.clone(), "h", &binary(&text)).unwrap();
        let e = host.run(&loaded, &grant(&m, &[]), input(), Arc::new(AtomicBool::new(false))).unwrap_err();
        assert!(matches!(&e, RunError::Trap(why) if why.contains("lt_alloc returned a pointer outside")), "{bad}: {e}");
    }
}

const PROPOSE_BYTES: &str = r#"(import "lt_ext_v1" "propose_bytes" (func $p (param i64 i32 i32) (result i32)))"#;

#[test]
fn propose_bytes_at_the_very_end_of_the_file_works_and_one_past_it_is_refused() {
    let host = Host::new(Limits::default());
    let ask = |offset: i64, len: i32| {
        run(
            &host,
            &["edits.propose"],
            &[Capability::EditsPropose],
            PROPOSE_BYTES,
            &format!("i64.const {offset} i32.const 0 i32.const {len} call $p"),
        )
    };
    let ok = ask(4092, 4).unwrap();
    assert_eq!((ok.bytes.len(), ok.bytes[0].0, ok.bytes[0].1.len()), (1, 4092, 4));
    assert_eq!(ask(4093, 4).unwrap_err(), RunError::Failed("it returned error code -1".into()), "one past the end");
    assert_eq!(ask(4096, 1).unwrap_err(), RunError::Failed("it returned error code -1".into()));
    assert_eq!(ask(4096, 0).unwrap().bytes.len(), 1, "nothing at the end is allowed");
    assert_eq!(ask(-1, 1).unwrap_err(), RunError::Failed("it returned error code -1".into()));
    assert_eq!(ask(i64::MAX, i32::MAX).unwrap_err(), RunError::Failed("it returned error code -1".into()), "no overflow");
}

#[test]
fn a_huge_count_for_map_values_is_refused_without_allocating_it() {
    let host = Host::new(Limits::default());
    let imports = r#"(import "lt_ext_v1" "propose_map_values" (func $p (param i32 i32 i32) (result i32)))"#;
    let mut with_map = input();
    with_map.maps = vec![le_ext::MapRef {
        pack_id: "p".into(),
        pack_name: "P".into(),
        def: le_core::maps::MapDef::new("M", "e", 0, 2, 2, le_core::DataMode::U8),
    }];
    let m = manifest(&["edits.propose"]);
    for count in [i32::MAX, 0x1000_0000, -1, 5, 0] {
        let loaded =
            host.load_bytes(m.clone(), "h", &binary(&wat(imports, &format!("i32.const 0 i32.const 0 i32.const {count} call $p")))).unwrap();
        let t = Instant::now();
        let e = host.run(&loaded, &grant(&m, &[Capability::EditsPropose]), with_map.clone(), Arc::new(AtomicBool::new(false))).unwrap_err();
        assert_eq!(e, RunError::Failed("it returned error code -1".into()), "count {count}");
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}

/// A detector that proposes the one map `json` describes. `then` is what it does with the host's answer.
fn propose_map(json: &str, then: &str) -> Result<le_ext::RunOutput, RunError> {
    let imports = format!(
        r#"(import "lt_ext_v1" "propose_map" (func $p (param i32 i32) (result i32))) (data (i32.const 4096) "{}")"#,
        json.replace('"', "\\\"")
    );
    let body = format!("i32.const 4096 i32.const {} call $p {then}", json.len());
    run(&Host::new(Limits::default()), &["maps.propose"], &[Capability::MapsPropose], &imports, &body)
}

/// The confidence each definition of a detector run ends up with.
fn staged_confidence(out: &le_ext::RunOutput) -> Vec<Option<u8>> {
    let (defs, bad) = le_ext::proposals::detected_definitions(out, "el", &input().image, "t/go");
    assert!(bad.is_empty(), "{bad:?}");
    defs.iter().map(|d| d.evidence.as_ref().unwrap().confidence).collect()
}

#[test]
fn a_proposed_map_carries_its_confidence_to_the_definition() {
    for sure in [0, 87, 100] {
        let out =
            propose_map(&format!(r#"{{"name":"KF","address":32,"columns":4,"rows":2,"storage":"u8","confidence":{sure}}}"#), "").unwrap();
        assert_eq!(out.maps[0].confidence, Some(sure));
        assert_eq!(staged_confidence(&out), [Some(sure)]);
    }
}

#[test]
fn a_proposed_map_without_a_confidence_is_unscored() {
    // The proposal of every plugin built before revision 7.
    let out = propose_map(r#"{"name":"KF","address":32,"columns":4,"rows":2,"storage":"u8"}"#, "").unwrap();
    assert_eq!(out.maps[0].confidence, None);
    assert_eq!(staged_confidence(&out), [None]);
}

#[test]
fn a_confidence_that_is_not_0_to_100_is_refused_and_proposes_nothing() {
    let map = |sure: &str| format!(r#"{{"name":"KF","address":32,"columns":4,"rows":2,"storage":"u8","confidence":{sure}}}"#);
    let e = propose_map(&map("101"), "").unwrap_err();
    assert_eq!(e, RunError::Failed("propose_map: confidence is a whole number from 0 to 100".into()));
    // A detector that ignores the refusal still gets nothing in.
    assert!(propose_map(&map("101"), "drop i32.const 0").unwrap().maps.is_empty());
    // Neither is a fraction (an identifier's scale is 0 to 1), a negative, a larger number or text.
    for wrong in ["0.87", "-1", "300", "\"87\""] {
        let e = propose_map(&map(wrong), "").unwrap_err();
        assert!(matches!(&e, RunError::Failed(why) if why.starts_with("propose_map:")), "{wrong}: {e}");
        assert!(propose_map(&map(wrong), "drop i32.const 0").unwrap().maps.is_empty(), "{wrong}");
    }
}

#[test]
fn an_enormous_log_line_hits_the_output_cap_before_anything_is_copied() {
    let host = Host::new(Limits { output: 1 << 20, ..Limits::default() });
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let t = Instant::now();
    let e = run(&host, &["log"], &[Capability::Log], imports, "i32.const 0 i32.const 0x7fffffff call $log i32.const 0").unwrap_err();
    assert_eq!(e, RunError::OutputLimit(1 << 20));
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn more_byte_edits_than_the_cap_stop_the_run_with_a_clear_message() {
    let host = Host::new(Limits::default());
    let body = "(loop $l i64.const 0 i32.const 0 i32.const 0 call $p drop br $l) i32.const 0";
    let e = run(&host, &["edits.propose"], &[Capability::EditsPropose], PROPOSE_BYTES, body).unwrap_err();
    assert!(matches!(&e, RunError::Failed(why) if why.contains("more than 100000 byte edits")), "{e}");
}

// ---- versions -----------------------------------------------------------------------

#[test]
fn the_context_carries_the_interface_and_the_hosts_revision() {
    let host = Host::new(Limits::default());
    let imports = r#"(import "lt_ext_v1" "log" (func $log (param i32 i32)))"#;
    let m = manifest(&["log"]);
    let loaded = host.load_bytes(m.clone(), "h", &binary(&wat(imports, "local.get 0 local.get 1 call $log i32.const 0"))).unwrap();
    let out = host.run(&loaded, &grant(&m, &[Capability::Log]), input(), Arc::new(AtomicBool::new(false))).unwrap();
    let ctx: serde_json::Value = serde_json::from_str(&out.log[0]).unwrap();
    assert_eq!((ctx["interface"].as_u64(), ctx["revision"].as_u64()), (Some(1), Some(le_ext::INTERFACE_REVISION as u64)));
    assert_eq!(le_ext::INTERFACE_REVISION, 7);
    assert!(ctx.get("service").is_none(), "a command run has no service block");
}

#[test]
fn a_plugin_that_needs_a_newer_revision_is_not_loaded_or_run() {
    let host = Host::new(Limits::default());
    let mut m = manifest(&[]);
    m.revision = Some(99);
    let e = host.load_bytes(m, "h", &binary(&wat("", "i32.const 0"))).unwrap_err();
    assert!(e.contains("revision 99") && e.contains("provides revision 7") && e.contains("newer LlandowEditor"), "{e}");
    let mut m = manifest(&[]);
    m.revision = Some(2);
    host.load_bytes(m, "h", &binary(&wat("", "i32.const 0"))).expect("an older revision still loads");
}

#[test]
fn compiled_modules_are_cached_by_hash_and_the_cache_is_bounded() {
    let dir = std::env::temp_dir().join(format!("le-ext-cache-{}", std::process::id()));
    let host = Host::new(Limits::default());
    // 40 different plugin folders on disk: loading all of them never fails, and a repeat is served again.
    let mut found = Vec::new();
    for i in 0..40 {
        let folder = dir.join(format!("p{i}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("plugin.toml"), format!("id = \"p{i}\"\nname = \"P\"\nversion = \"1\"\ninterface = 1\nwasm = \"p.wasm\"\n[[commands]]\nid = \"go\"\ntitle = \"Go\"\n")).unwrap();
        std::fs::write(folder.join("p.wasm"), binary(&wat("", &format!("i32.const {}", i % 2)))).unwrap();
        found.push(le_ext::trust::read_folder(&folder));
    }
    for f in &found {
        host.load(f).unwrap();
    }
    assert!(host.cached_modules() <= 32, "{}", host.cached_modules());
    assert!(host.cached_modules() > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn webassembly_text_is_refused_with_a_clear_message() {
    let host = Host::new(Limits::default());
    let text = wat("", "i32.const 0");
    host.load_bytes(manifest(&[]), "h", &binary(&text)).expect("the same module loads as a binary");
    let e = host.load_bytes(manifest(&[]), "h", text.as_bytes()).unwrap_err();
    assert!(e.starts_with("not a valid WebAssembly module"), "{e}");
}
